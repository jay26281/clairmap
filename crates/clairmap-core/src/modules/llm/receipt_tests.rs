//! 回执、暂停恢复与估时的端到端回归测试。

use clairmap_contracts::audit::Via;
use clairmap_contracts::extract_cmd::ExtractSummary;
use clairmap_contracts::llm_cmd::{LlmRunReport, LlmTask, StructuredMode};
use serde_json::{Value, json};

use super::run::{self, Models};
use super::store::global::TestOutcome;
use super::store::project as store;
use super::template_mapping::BLOCK_LIMIT;
use super::test_http::FakeServer;
use super::tests::{
    add_config, calls, env_and_engine, note_with_text, ok, openai_stream, project_events, seed_text,
};
use crate::Engine;
use crate::modules::project;

#[test]
fn llm_009_block_limit_fails_before_any_model_call() {
    let server = FakeServer::start(|request, _| {
        if request.task() == "header_map" {
            let columns: Vec<_> = (0..7)
                .map(|index| json!({"index":index,"type":"person"}))
                .collect();
            openai_stream(&json!({"columns":columns}).to_string())
        } else {
            openai_stream(r#"{"entities":[{"type":"person","text":"张三"}]}"#)
        }
    });
    let (_env, engine) = env_and_engine();
    add_config(&engine, "limits", &server.base_url(), json!({"tier":"1A"}));
    let doc = note_with_text(&engine, "块数上限夹具");
    let cells: Vec<_> = (0..2)
        .flat_map(|row| {
            (0..7).map(move |column| {
                let attrs = json!({"row":row,"column":column,"row_span":1,"col_span":1});
                let text = if row == 0 { "姓名" } else { "赵小明" };
                (attrs.to_string(), text)
            })
        })
        .collect();
    let mut blocks = vec![("table", Some(r#"{"rows":2,"columns":7}"#), "", None)];
    blocks.extend(
        cells
            .iter()
            .map(|(attrs, text)| ("table_cell", Some(attrs.as_str()), *text, Some(0))),
    );
    blocks.push(("paragraph", None, "张三负责运维。", None));
    let complete = blocks.len();
    blocks.resize(BLOCK_LIMIT as usize + 1, ("paragraph", None, "", None));
    seed_text(&engine, &doc, &blocks);
    let run =
        |task| -> LlmRunReport { ok(&engine, "llm.run", json!({"document":doc,"task":task})) };
    let reports = [run(LlmTask::HeaderMap), run(LlmTask::BlockExtract)];
    let observed: Vec<_> = reports
        .iter()
        .map(|report| {
            let result = &report.results[0];
            assert_eq!(result.job.state, "failed");
            assert_eq!(result.job.error.as_deref(), Some("document_block_limit"));
            (result.calls, result.accepted, result.candidates.len())
        })
        .collect();
    assert_eq!(
        (
            server.seen().len(),
            calls(&project_events(&engine)).len(),
            observed
        ),
        (0, 0, vec![(0, 0, 0), (0, 0, 0)]),
        "超限后假服务调用数、审计数、各任务的调用/通过/候选数"
    );

    seed_text(&engine, &doc, &blocks[..complete]);
    let header = run(LlmTask::HeaderMap);
    let extract = run(LlmTask::BlockExtract);
    assert_eq!(header.results[0].accepted, 7);
    assert_eq!(extract.results[0].accepted, 1);
    assert_eq!(server.seen().len(), 2);
}

#[test]
fn llm_009_restart_replaces_candidates_but_keeps_both_rounds_of_calls() {
    let server = FakeServer::start(|_, _| {
        openai_stream(r#"{"entities":[{"type":"person","text":"张三"}]}"#)
    });
    let (_env, engine) = env_and_engine();
    add_config(&engine, "restart", &server.base_url(), json!({"tier":"1A"}));
    let doc = note_with_text(&engine, "暂停夹具");
    let paragraph = format!("张三负责运维。{}", "示例".repeat(500));
    let blocks = vec![("paragraph", None, paragraph.as_str(), None); 5];
    seed_text(&engine, &doc, &blocks);
    let params = json!({"document":doc,"task":"block_extract"});
    let baseline: LlmRunReport = ok(&engine, "llm.run", params.clone());
    assert_eq!(baseline.results[0].accepted, 5);
    let before = calls(&project_events(&engine)).len();

    let rt = engine.runtime().expect("状态");
    let session = project::open_session_for_write(&rt.project_env(), &rt.default_project_id)
        .expect("项目会话");
    let live_candidates = |job: &str| -> Vec<String> {
        session
            .db
            .read(|view| store::candidates_of_job(view, job))
            .expect("候选")
            .into_iter()
            .map(|row| row.candidate_id)
            .collect()
    };
    let first_job = &baseline.results[0].job.job_id;
    let first_candidates = live_candidates(first_job);
    assert_eq!(first_candidates.len(), 5);
    let models = Models::load(&rt.global).expect("模型配置");
    let paused = run::run(
        &session,
        &models,
        &serde_json::from_value(params).unwrap(),
        &|progress| {
            if progress.done == 3 {
                run::set_paused(&session, true).expect("暂停");
            }
        },
    )
    .expect("运行至第三块");
    assert!(paused.paused);
    assert_eq!(paused.results[0].job.chunks_total, 5);
    assert_eq!(paused.results[0].accepted, 3);
    assert_eq!(calls(&project_events(&engine)).len() - before, 3);

    run::set_paused(&session, false).expect("恢复");
    let resumed = run::consume(&session, &models, None, &|_| {}).expect("恢复后消费");
    let result = &resumed.results[0];
    assert_eq!(result.job.job_id, paused.results[0].job.job_id);
    assert_eq!(result.job.state, "done");
    assert_eq!(result.calls, 8);
    assert_eq!(calls(&project_events(&engine)).len() - before, 8);
    assert_eq!(
        (result.accepted, result.candidates.len()),
        (baseline.results[0].accepted, 5),
        "同一任务恢复后通过数和未删候选数"
    );
    assert_ne!(&result.job.job_id, first_job);
    assert_eq!(live_candidates(&result.job.job_id).len(), 5);
    assert_eq!(
        live_candidates(first_job),
        first_candidates,
        "重做只清本次任务的候选，同一资料先前完成的任务不受影响"
    );
}

fn seed_judge_document(engine: &Engine, label: &str) -> String {
    let doc = note_with_text(engine, "判断夹具");
    seed_text(
        engine,
        &doc,
        &[("key_value", Some(r#"{"key":"department"}"#), label, None)],
    );
    ok::<ExtractSummary>(engine, "extract.run", json!({"doc":doc}));
    doc
}

fn record_speed(engine: &Engine, name: &str, generate_mtps: i64) {
    let rt = engine.runtime().expect("状态");
    let cfg = super::config::find(&rt.global, Some(name)).expect("配置");
    super::config::record_test(
        &rt.global,
        Via::Cli,
        &cfg,
        &TestOutcome {
            structured: Some(StructuredMode::JsonSchema),
            prompt_mtps: Some(1_000_000),
            generate_mtps: Some(generate_mtps),
            context_tokens: None,
            tier: None,
            resource_level: None,
            thinking: super::protocol::Thinking::Omit,
            relations_admitted: None,
            access_columns_admitted: None,
            concurrency: None,
            prefix_cache: None,
        },
    )
    .expect("写入固定探针结果");
}

#[test]
fn llm_009_hit_judge_fits_budget_at_actual_output_cap() {
    let server = FakeServer::start(|_, _| openai_stream(r#"{"j":"t"}"#));
    let (_env, engine) = env_and_engine();
    add_config(&engine, "budget", &server.base_url(), json!({"tier":"1A"}));
    record_speed(&engine, "budget", 1_000);
    seed_judge_document(&engine, "网络运维部");
    let report: LlmRunReport = ok(
        &engine,
        "llm.run",
        json!({"all":true,"task":"hit_judge","budget":"60s"}),
    );
    assert_eq!(
        (report.budget_exhausted, server.seen().len()),
        (false, 1),
        "按每块 8 个输出 token 估时应能启动判断"
    );
    assert_eq!(report.results[0].job.state, "done");
}

#[test]
fn llm_004_llm_009_strict_judgement_receipt_counts_all_verdicts() {
    let server = FakeServer::start(|request, _| {
        let user = request.user();
        openai_stream(if user.contains("网络运维部") {
            r#"{"j":"t"}"#
        } else if user.contains("信息技术部") {
            r#"{"j":"f"}"#
        } else {
            r#"{"j":"u"}"#
        })
    });
    let (_env, engine) = env_and_engine();
    add_config(&engine, "judge", &server.base_url(), json!({"tier":"1A"}));
    for (label, expected) in [
        ("网络运维部", (1, 0, 0)),
        ("信息技术部", (0, 1, 0)),
        ("信息中心", (0, 0, 1)),
    ] {
        let doc = seed_judge_document(&engine, label);
        let report: Value = ok(
            &engine,
            "llm.run",
            json!({"document":doc,"task":"hit_judge"}),
        );
        let result = &report["results"][0];
        let accepted = result["accepted"].as_u64().expect("通过数");
        let rejected = result["rejected"].as_u64().expect("拒绝数");
        let uncertain = result["uncertain"].as_u64().unwrap_or_default();
        let candidates = result["candidates"].as_array().expect("判断候选");
        assert_eq!(candidates.len(), 1);
        assert_eq!(accepted + rejected + uncertain, 1, "三态回执计数之和");
        assert_eq!((accepted, rejected, uncertain), expected);
        let mut old_json = report;
        old_json["results"][0]
            .as_object_mut()
            .unwrap()
            .remove("uncertain");
        let old: LlmRunReport = serde_json::from_value(old_json).expect("旧回执");
        assert_eq!(old.results[0].uncertain, 0);
    }
}

#[test]
fn llm_004_llm_009_relaxed_judgement_records_uncertain_alongside_other_verdicts() {
    use crate::modules::extract::{self, ExtractRequest, ExtractScope, RulesetOptions};
    use crate::modules::graph;
    use clairmap_contracts::extract_cmd::ExtractTrigger;
    use clairmap_contracts::rulepack::RelaxLevel;
    use std::time::Duration;

    let server = FakeServer::start(|_, index| {
        openai_stream([r#"{"j":"t"}"#, r#"{"j":"f"}"#, r#"{"j":"u"}"#][index % 3])
    });
    let (_env, engine) = env_and_engine();
    add_config(&engine, "relaxed", &server.base_url(), json!({"tier":"1B"}));
    let added: Value = ok(
        &engine,
        "note.add",
        json!({"text":"放宽判断夹具","no_parse":true}),
    );
    let doc = added["document_id"].as_str().expect("文档 ID").to_owned();
    let rt = engine.runtime().expect("状态");
    let session = project::open_session_for_write(&rt.project_env(), &rt.default_project_id)
        .expect("项目会话");
    graph::stage_paragraphs(
        &session,
        &doc,
        0,
        false,
        &[
            "password -> FictionOne4",
            "password -> FictionTwo6",
            "password -> FictionThree7",
        ],
    );
    let request = ExtractRequest {
        trigger: ExtractTrigger::Manual,
        scope: ExtractScope::Document(doc.clone()),
        threads: 1,
        doc_timeout: Duration::from_secs(30),
        max_mentions: 1000,
        interrupt: None,
        yara_max_mb: 32,
        sandbox: None,
    };
    let scanned = extract::run_extract_configured(
        &session,
        &rt.global,
        &request,
        None,
        Some(&graph::invalidate_document),
        RulesetOptions {
            relax_level: RelaxLevel::L1,
            ..Default::default()
        },
    )
    .expect("抽取");
    assert_eq!(scanned.done, 1);
    let mut models = Models::load(&rt.global).expect("模型配置");
    models.admit_relaxation_for_test();
    let params = serde_json::from_value(json!({"document":doc,"task":"hit_judge"})).unwrap();
    let report = run::run(&session, &models, &params, &|_| {}).expect("判断");
    let result = &report.results[0];
    assert_eq!(result.calls, 3);
    assert_eq!(
        (result.accepted, result.rejected, result.uncertain),
        (1, 1, 1)
    );
    assert_eq!(result.candidates.len(), 3);
    assert!(
        result
            .candidates
            .iter()
            .any(|c| c.label == "uncertain" && c.state == "accepted")
    );
}

#[test]
fn llm_009_paused_receipt_retains_progress_but_queue_eta_and_budget_cover_the_whole_job() {
    use std::sync::Mutex;
    use std::time::Duration;

    let server = FakeServer::start(|_, _| {
        openai_stream(r#"{"entities":[{"type":"person","text":"张三"}]}"#)
    });
    let (_env, engine) = env_and_engine();
    add_config(
        &engine,
        "pause-eta",
        &server.base_url(),
        json!({"tier":"1A"}),
    );
    record_speed(&engine, "pause-eta", 100_000);
    let doc = note_with_text(&engine, "暂停估时夹具");
    let paragraph = format!("张三负责运维。{}", "示例".repeat(500));
    seed_text(
        &engine,
        &doc,
        &[("paragraph", None, paragraph.as_str(), None); 3],
    );
    let enqueued: LlmRunReport = ok(
        &engine,
        "llm.run",
        json!({"document":doc,"task":"block_extract","enqueue_only":true}),
    );
    assert_eq!(enqueued.enqueued, 1);
    let queue = || -> Value { ok(&engine, "llm.queue", json!({})) };
    let initial = queue()["eta_seconds"].as_u64().expect("入队估时");
    let rt = engine.runtime().expect("状态");
    let session = project::open_session_for_write(&rt.project_env(), &rt.default_project_id)
        .expect("项目会话");
    let models = Models::load(&rt.global).expect("模型配置");
    let paused = run::consume(&session, &models, None, &|progress| {
        if progress.done == 2 {
            run::set_paused(&session, true).expect("暂停");
        }
    })
    .expect("运行至第二块");
    let job = &paused.results[0].job;
    assert_eq!((job.chunks_done, job.chunks_total), (2, 3));
    let queued = queue();
    assert_eq!(queued["jobs"][0]["chunks_done"], 2);
    assert_eq!(queued["jobs"][0]["eta_seconds"], initial);
    assert_eq!(queued["eta_seconds"], initial);

    run::set_paused(&session, false).expect("恢复");
    let budget = Duration::from_secs(8);
    assert!(initial > budget.as_secs());
    let deferred = run::consume(&session, &models, Some(budget), &|_| {}).expect("预算准入");
    assert!(deferred.budget_exhausted);
    assert!(deferred.results.is_empty());
    assert_eq!(server.seen().len(), 2);
    let observed = Mutex::new(Vec::new());
    let resumed = run::consume(&session, &models, None, &|progress| {
        observed
            .lock()
            .unwrap()
            .push((progress.done, progress.total));
    })
    .expect("完成恢复");
    assert_eq!(resumed.results[0].job.job_id, job.job_id);
    assert_eq!(*observed.lock().unwrap(), [(0, 3), (1, 3), (2, 3), (3, 3)]);
    assert_eq!(server.seen().len(), 5);
}

#[test]
fn llm_009_reparsed_input_hides_old_candidates_until_rerun() {
    let server = FakeServer::start(|_, _| {
        openai_stream(r#"{"entities":[{"type":"person","text":"张三"}]}"#)
    });
    let (_env, engine) = env_and_engine();
    add_config(&engine, "reparse", &server.base_url(), json!({"tier":"1A"}));
    let doc = note_with_text(&engine, "张三负责运维。");
    let params = json!({"document":doc,"task":"note_extract"});
    let report: LlmRunReport = ok(&engine, "llm.run", params.clone());
    assert_eq!(report.results[0].accepted, 1);

    seed_text(
        &engine,
        &doc,
        &[("paragraph", None, "张三负责复核。", None)],
    );
    let candidates: Value = ok(&engine, "llm.candidates", json!({"document":doc}));
    assert_eq!(candidates["candidates"], json!([]));
    let rerun: LlmRunReport = ok(&engine, "llm.run", params);
    assert_eq!(rerun.results[0].accepted, 1);
    let candidates: Value = ok(&engine, "llm.candidates", json!({"document":doc}));
    assert_eq!(candidates["candidates"].as_array().map(Vec::len), Some(1));
}

/// 前面是给定的块，后面用空段落补到 `total` 块。
fn padded<'a>(
    blocks: &[(&'a str, Option<&'a str>, &'a str, Option<u32>)],
    total: usize,
) -> Vec<(&'a str, Option<&'a str>, &'a str, Option<u32>)> {
    let mut blocks = blocks.to_vec();
    blocks.resize(total, ("paragraph", None, "", None));
    blocks
}

#[test]
fn llm_009_document_at_exactly_the_block_limit_is_processed() {
    let server = FakeServer::start(|_, _| {
        openai_stream(r#"{"entities":[{"type":"person","text":"张三"}]}"#)
    });
    let (_env, engine) = env_and_engine();
    add_config(
        &engine,
        "boundary",
        &server.base_url(),
        json!({"tier":"1A"}),
    );
    let doc = note_with_text(&engine, "块数边界夹具");
    let text = [("paragraph", None, "张三负责运维。", None)];
    seed_text(&engine, &doc, &padded(&text, BLOCK_LIMIT as usize));
    let report: LlmRunReport = ok(
        &engine,
        "llm.run",
        json!({"document":doc,"task":"block_extract"}),
    );
    assert_eq!(report.results[0].job.state, "done");
    assert_eq!(
        (report.results[0].calls, report.results[0].accepted),
        (1, 1)
    );
}

#[test]
fn llm_009_over_limit_documents_skip_unsuitable_tasks_and_fail_once_per_input() {
    let server = FakeServer::start(|_, _| {
        openai_stream(r#"{"category":"configuration","signals":[],"sensitivity":"internal"}"#)
    });
    let (_env, engine) = env_and_engine();
    // 批量块抽取还看资源级。
    add_config(&engine, "limits", &server.base_url(), json!({"tier":"2B"}));
    let over = BLOCK_LIMIT as usize + 1;
    let text = [("paragraph", None, "张三负责运维。", None)];
    let run = |params: Value| -> LlmRunReport { ok(&engine, "llm.run", params) };
    let all = |task: &str| run(json!({"all":true,"task":task}));
    let limit_skip = |report: &LlmRunReport, phrase: &str| {
        assert_eq!(
            (report.enqueued, report.results.len(), report.skipped.len()),
            (0, 0, 1)
        );
        let skip = &report.skipped[0];
        assert_eq!(skip.code, "not_applicable");
        let advice = skip.advice.as_ref().expect("跳过说明");
        assert_eq!(advice.code, "llm.block_limit");
        assert!(advice.message.contains(phrase), "{}", advice.message);
    };

    // 分类为配置的资料本来就不做块抽取，没有表格的不做表头映射：超限也只是跳过。
    let doc = note_with_text(&engine, "超限配置夹具");
    seed_text(&engine, &doc, &padded(&text, over));
    let classified = run(json!({"document":doc,"task":"classify"}));
    assert_eq!(classified.results[0].job.state, "done");
    for _ in 0..2 {
        limit_skip(&all("block_extract"), "没有可用于模型抽取的文字");
        limit_skip(&all("header_map"), "没有可映射的表头");
    }

    // 重新解析后分类失效，块抽取变为适用：同一输入只失败一次，指定资料重跑也一样。
    seed_text(&engine, &doc, &padded(&text, over));
    let calls_before = server.seen().len();
    for _ in 0..2 {
        let failed = all("block_extract");
        assert_eq!((failed.enqueued, failed.results.len()), (1, 1));
        assert_eq!(
            failed.results[0].job.error.as_deref(),
            Some("document_block_limit")
        );
        limit_skip(&all("block_extract"), "已因此失败过");
        limit_skip(
            &run(json!({"document":doc,"task":"block_extract"})),
            "已因此失败过",
        );
        // 又一次解析是新的输入，可以再报一次。
        seed_text(&engine, &doc, &padded(&text, over));
    }
    assert_eq!(server.seen().len(), calls_before);
}
