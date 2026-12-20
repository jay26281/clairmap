//! 回执、暂停恢复与估时的端到端回归测试。

use clairmap_contracts::audit::Via;
use clairmap_contracts::extract_cmd::ExtractSummary;
use clairmap_contracts::llm_cmd::{LlmRunReport, LlmTask, StructuredMode};
use serde_json::json;

use super::run::{self, Models};
use super::store::global::TestOutcome;
use super::tests::{
    FakeServer, add_config, calls, env_and_engine, note_with_text, ok, openai_stream,
    project_events, seed_text,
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
    blocks.resize(
        super::template_mapping::BLOCK_LIMIT as usize + 1,
        ("paragraph", None, "", None),
    );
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

#[test]
fn llm_009_hit_judge_fits_budget_at_actual_output_cap() {
    let server = FakeServer::start(|_, _| openai_stream(r#"{"j":"t"}"#));
    let (_env, engine) = env_and_engine();
    add_config(&engine, "budget", &server.base_url(), json!({"tier":"1A"}));
    let rt = engine.runtime().expect("状态");
    let cfg = super::config::find(&rt.global, Some("budget")).expect("配置");
    super::config::record_test(
        &rt.global,
        Via::Cli,
        &cfg,
        &TestOutcome {
            structured: Some(StructuredMode::JsonSchema),
            prompt_mtps: Some(1_000_000),
            generate_mtps: Some(1_000),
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
