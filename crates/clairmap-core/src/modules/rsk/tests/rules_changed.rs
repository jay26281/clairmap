//! 风险规则换版后的提示：旧结果要重算时，状态、覆盖与回执说法一致，照提示做完才消失。
// REQ: GRF-008

use std::sync::{Arc, atomic::AtomicBool};

use serde_json::{Value, json};

use super::{command, risk_row, stage_risk_document};
use crate::{
    infra::db::{OpSpec, SqlError},
    modules::{
        extract, ingest, project,
        rsk::{RunOptions, store},
    },
    runtime::test_support::Env,
};
use clairmap_contracts::{audit::AuditAction, finding::RiskRunMode};

fn session(engine: &crate::Engine) -> project::ProjectSession {
    let runtime = engine.runtime().unwrap();
    project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id).unwrap()
}

fn sql(session: &project::ProjectSession, statements: &[&str]) {
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            for statement in statements {
                tx.execute(statement, &[])?;
            }
            Ok::<_, SqlError>(())
        })
        .unwrap();
}

/// 把项目改成由旧规则算完的样子。
fn computed_by_old_rules(session: &project::ProjectSession) {
    sql(
        session,
        &[
            "UPDATE rsk_doc_profile SET rules_fingerprint='old'",
            "UPDATE rsk_state SET project_rules_fingerprint='old'",
            "UPDATE rsk_finding SET fingerprint='old'",
        ],
    );
}

/// 无风险的资料：风险分析过，没有发现。
fn stage_quiet_document(
    engine: &crate::Engine,
    session: &project::ProjectSession,
    n: u32,
) -> String {
    let body = format!("测试样本·虚拟数据 {n}\nusername=quiet-{n}");
    let note = command(engine, "note.add", json!({"text":body, "no_parse":true}));
    let doc = note["document_id"].as_str().unwrap().to_owned();
    crate::modules::graph::stage_paragraphs(session, &doc, 1, false, &[&body]);
    crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
        command(
            engine,
            "pipeline.run",
            json!({"segment":["extract","graph"]}),
        )
    });
    doc
}

fn coverage(engine: &crate::Engine) -> Value {
    command(engine, "finding.list", json!({}))["coverage"].clone()
}

/// 各份资料记下的规则，去重。
fn recorded(session: &project::ProjectSession) -> std::collections::BTreeSet<Option<String>> {
    session
        .db
        .read(|view| {
            view.query_all(
                "SELECT DISTINCT rules_fingerprint FROM rsk_doc_profile WHERE indexed=1",
                &[],
                |row| row.get_opt_text(0),
            )
        })
        .unwrap()
        .into_iter()
        .collect()
}

fn interrupted(env: &Env) -> crate::Engine {
    env.engine().with_interrupt(Arc::new(AtomicBool::new(true)))
}

/// 三处都提示，还没开始重算。
fn assert_prompted(engine: &crate::Engine, documents: u64) {
    let risk = risk_row(engine);
    assert_eq!(risk["state"], "waiting");
    assert_eq!(
        risk["waiting"],
        json!([{"condition":"rules_changed","count":documents}])
    );
    let coverage = coverage(engine);
    assert_eq!(coverage["risk"], "rules_changed");
    let expected = json!({"recalculating":false,"documents":documents});
    assert_eq!(coverage["rules_changed"], expected);
    let run = command(engine, "finding.run", json!({}));
    assert_eq!(run["caught_up"], false);
    assert_eq!(run["rules_changed"], expected);
}

fn assert_quiet(engine: &crate::Engine) {
    let risk = risk_row(engine);
    assert_eq!(risk["state"], "idle");
    assert!(risk["waiting"].is_null(), "{risk}");
    let coverage = coverage(engine);
    assert_eq!(coverage["risk"], "current");
    assert!(coverage.get("rules_changed").is_none(), "{coverage}");
    let run = command(engine, "finding.run", json!({}));
    assert_eq!(run["caught_up"], true);
    assert!(run.get("rules_changed").is_none(), "{run}");
}

#[test]
fn grf_008_changed_rules_prompt_when_every_finding_is_gone() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    stage_risk_document(&engine, &session, 1);
    command(&engine, "finding.run", json!({"all":true}));
    let before = command(&engine, "finding.list", json!({}))["items"].clone();
    assert!(!before.as_array().unwrap().is_empty());
    computed_by_old_rules(&session);
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            for item in before.as_array().unwrap() {
                assert!(store::retire(tx, item["id"].as_str().unwrap())?);
            }
            Ok::<_, crate::modules::rsk::Error>(())
        })
        .unwrap();
    assert_eq!(coverage(&engine)["stale_findings"], 0);
    assert_prompted(&engine, 1);

    // 只补还在的旧发现补不全，提示不得跟着消失。
    let stale = command(&engine, "finding.run", json!({"stale":true}));
    assert_eq!(stale["documents"], 0);
    assert_prompted(&engine, 1);

    let all = command(&engine, "finding.run", json!({"all":true}));
    assert_eq!(all["caught_up"], true);
    assert_quiet(&engine);
    let after = command(&engine, "finding.list", json!({}))["items"].clone();
    let ids = |items: &Value| -> std::collections::BTreeSet<String> {
        items
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(ids(&after), ids(&before), "发现按原编号回来");
}

#[test]
fn grf_008_changed_rules_prompt_without_any_finding_and_survive_incremental_work() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    stage_quiet_document(&engine, &session, 1);
    command(&engine, "finding.run", json!({}));
    let list = command(&engine, "finding.list", json!({"include_gone":true}));
    assert!(list["items"].as_array().unwrap().is_empty());
    assert_quiet(&engine);

    computed_by_old_rules(&session);
    assert_prompted(&engine, 1);
    // 新资料按新规则算，旧资料仍要重算。
    stage_quiet_document(&engine, &session, 2);
    command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    assert_eq!(risk_row(&engine)["done"], 1);
    assert_prompted(&engine, 1);

    command(&engine, "finding.run", json!({"all":true}));
    assert_quiet(&engine);
}

#[test]
fn grf_008_finished_stale_run_keeps_the_prompt_until_everything_is_recalculated() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    stage_risk_document(&engine, &session, 1);
    stage_quiet_document(&engine, &session, 2);
    command(&engine, "finding.run", json!({"all":true}));
    computed_by_old_rules(&session);
    assert_prompted(&engine, 2);

    let stale = command(&engine, "finding.run", json!({"stale":true}));
    assert_eq!(stale["documents"], 1);
    assert_eq!(coverage(&engine)["stale_findings"], 0);
    assert_prompted(&engine, 2);
    command(&engine, "finding.run", json!({"all":true}));
    assert_quiet(&engine);
}

#[test]
fn grf_008_interrupted_recalculation_keeps_the_prompt_and_resumes_either_way() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    stage_quiet_document(&engine, &session, 1);
    stage_quiet_document(&engine, &session, 2);
    command(&engine, "finding.run", json!({}));
    for resume in ["finding.run", "pipeline.run"] {
        computed_by_old_rules(&session);
        let stopped = command(&interrupted(&env), "finding.run", json!({"all":true}));
        assert_eq!(stopped["interrupted"], true);
        let started = json!({"recalculating":true,"documents":0});
        assert_eq!(stopped["rules_changed"], started);
        let shown = coverage(&engine);
        assert_eq!(shown["risk"], "pending");
        assert_eq!(shown["pending_documents"], 2);
        assert_eq!(shown["rules_changed"], started);
        let risk = risk_row(&engine);
        assert_eq!(risk["pending"], 2);
        assert_eq!(risk["total"], 2);
        assert_eq!(
            risk["waiting"],
            json!([{"condition":"rules_changed","count":0}])
        );
        let params = if resume == "finding.run" {
            json!({"all":true})
        } else {
            json!({"segment":["risk"]})
        };
        command(&engine, resume, params);
        assert_quiet(&engine);
    }
}

/// 已分析的资料换了内容，图谱重新发布又一直失败：风险一直等它。
fn block_upstream(
    engine: &crate::Engine,
    session: &project::ProjectSession,
    doc: &str,
    generation: u32,
) {
    let body = format!("测试样本·虚拟数据\nusername=quiet-again-{generation}");
    crate::modules::graph::stage_paragraphs(session, doc, generation, false, &[&body]);
    crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
        command(engine, "pipeline.run", json!({"segment":["extract"]}))
    });
    crate::modules::graph::stage_republication_budget_failure(session, doc);
}

#[test]
fn grf_008_full_recalculation_finishes_while_a_document_waits_upstream() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    let blocked = stage_quiet_document(&engine, &session, 1);
    stage_risk_document(&engine, &session, 2);
    command(&engine, "finding.run", json!({}));
    let current = recorded(&session);
    for (generation, old) in [
        (2, "UPDATE rsk_doc_profile SET rules_fingerprint='old'"),
        (3, "UPDATE rsk_doc_profile SET rules_fingerprint=NULL"),
    ] {
        sql(&session, &[old, "UPDATE rsk_finding SET fingerprint='old'"]);
        block_upstream(&engine, &session, &blocked, generation);
        let stale = command(&engine, "finding.run", json!({"stale":true}));
        let all = command(&engine, "finding.run", json!({"all":true}));
        assert!(recorded(&session).is_superset(&current));
        // 还在等的另外写，不混进规则变了。
        assert_eq!(all["waiting_upstream"], 1);
        assert_eq!(all["caught_up"], false);
        assert!(all.get("rules_changed").is_none(), "{all}");
        // 图谱放不下的和规则变了的各写各的，谁也不盖住谁。
        assert_eq!(stale["rules_changed"]["recalculating"], false);
        assert_eq!(stale["unpublished"]["total"], 1);
        assert_eq!(all["unpublished"]["total"], 1);
        let shown = coverage(&engine);
        assert_eq!(shown["unpublished"]["total"], 1);
        assert_eq!(shown["waiting_upstream"], 1);
        assert!(shown.get("rules_changed").is_none(), "{shown}");
        assert_eq!(
            risk_row(&engine)["waiting"],
            json!([{"condition":"upstream_publication","count":1}])
        );
        // 发布以后不用再授权，按现在的规则算完。
        command(
            &engine,
            "pipeline.retry",
            json!({"segment":"graph","reason":["budget_exceeded"]}),
        );
        crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
            command(
                &engine,
                "pipeline.run",
                json!({"segment":["extract","graph","risk"]}),
            )
        });
        assert_quiet(&engine);
    }
}

#[test]
fn grf_008_failed_documents_are_reported_apart_from_changed_rules() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    // 失败的那份原来就有发现：它的旧发现还在，也不能让提示一直留着。
    let failing = stage_risk_document(&engine, &session, 1);
    stage_quiet_document(&engine, &session, 2);
    command(&engine, "finding.run", json!({}));
    computed_by_old_rules(&session);
    command(&interrupted(&env), "finding.run", json!({"all":true}));
    let fail_first = || {
        session
            .db
            .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
                let mut queued = store::pending(&tx.query_view(), true, 10, None, None)?;
                queued.retain(|item| item.id == failing);
                store::fail(tx, &queued, "relation_limit")
            })
            .unwrap()
    };
    assert_eq!(fail_first(), 1);
    let run = command(&engine, "finding.run", json!({"all":true}));
    assert_eq!(run["documents"], 1);
    assert_eq!(run["failed"], 1);
    assert_eq!(run["caught_up"], false);
    assert!(run.get("rules_changed").is_none(), "{run}");
    let shown = coverage(&engine);
    assert_eq!(shown["risk"], "pending");
    assert_eq!(shown["stale_findings"].as_u64().map(|n| n > 0), Some(true));
    assert!(shown.get("rules_changed").is_none(), "{shown}");
    let risk = risk_row(&engine);
    assert_eq!(risk["failed"], 1);
    assert!(risk["waiting"].is_null(), "{risk}");

    // 失败期间规则又变，仍要提示。
    sql(
        &session,
        &[
            "UPDATE rsk_doc_profile SET rules_fingerprint='old'",
            "UPDATE rsk_state SET target_fingerprint='old'",
        ],
    );
    assert_eq!(
        coverage(&engine)["rules_changed"],
        json!({"recalculating":false,"documents":1})
    );
    // 失败的那份只计入失败，不再算进旧结果。
    let risk = risk_row(&engine);
    assert_eq!(risk["total"], 2);
    assert_eq!(
        risk["waiting"],
        json!([{"condition":"rules_changed","count":1}])
    );
    command(&interrupted(&env), "finding.run", json!({"all":true}));
    assert_eq!(fail_first(), 1);
    command(&engine, "finding.run", json!({"all":true}));

    let retried = command(&engine, "finding.run", json!({"retry_failed":true}));
    assert_eq!(retried["caught_up"], true);
    assert_quiet(&engine);
}

#[test]
fn grf_008_empty_and_retired_projects_do_not_prompt() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    assert_quiet(&engine);
    computed_by_old_rules(&session);
    assert_quiet(&engine);

    // 资料全退役以后没有可重算的；再加的新资料从头就按新规则算。
    let doc = stage_quiet_document(&engine, &session, 1);
    command(&engine, "finding.run", json!({}));
    computed_by_old_rules(&session);
    assert_prompted(&engine, 1);
    session
        .db
        .write(
            OpSpec::new(AuditAction::DocumentDelete, session.via),
            |tx| {
                ingest::retire_visibility(tx, &doc, ingest::DocumentVisibility::Deleted)?;
                crate::modules::graph::invalidate_removed_document(tx, &doc)
            },
        )
        .unwrap();
    command(&engine, "pipeline.run", json!({}));
    assert_quiet(&engine);
    stage_quiet_document(&engine, &session, 2);
    command(&engine, "finding.run", json!({}));
    assert_quiet(&engine);
}

#[test]
fn grf_008_first_analysis_never_prompts_but_a_later_rule_change_does() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    stage_quiet_document(&engine, &session, 1);
    stage_quiet_document(&engine, &session, 2);
    let stopped = command(&interrupted(&env), "finding.run", json!({}));
    assert!(stopped.get("rules_changed").is_none());
    assert!(recorded(&session).is_empty());
    assert!(coverage(&engine).get("rules_changed").is_none());

    // 只做完一份就停下：另一份暂时标成失败。
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            let queued = store::pending(&tx.query_view(), true, 1, None, None)?;
            store::fail(tx, &queued, "input_unreadable")
        })
        .unwrap();
    let partial = command(&engine, "finding.run", json!({}));
    assert_eq!(partial["documents"], 1);
    assert!(partial.get("rules_changed").is_none());
    assert!(coverage(&engine).get("rules_changed").is_none());

    super::change_risk_dictionary(&session);
    assert_eq!(
        coverage(&engine)["rules_changed"],
        json!({"recalculating":false,"documents":1})
    );
}

#[test]
fn grf_008_unrecorded_rules_prompt_only_when_documents_were_analyzed() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    stage_quiet_document(&engine, &session, 1);
    command(&engine, "finding.run", json!({}));
    // 旧版没有逐份记，升级后留空。
    sql(
        &session,
        &["UPDATE rsk_doc_profile SET rules_fingerprint=NULL"],
    );
    assert_prompted(&engine, 1);
    stage_quiet_document(&engine, &session, 2);
    command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    assert_eq!(recorded(&session).len(), 2, "普通增量只记自己算过的");
    assert_prompted(&engine, 1);
    command(&engine, "finding.run", json!({"all":true}));
    assert_quiet(&engine);
}

/// 按流水线的分批方式跑，算完一批就停。
fn one_batch(
    env: &Env,
    session: &project::ProjectSession,
    mode: RiskRunMode,
) -> clairmap_contracts::finding::FindingRun {
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let project_env = runtime.project_env();
    let lock =
        project::LifecycleLock::acquire(project_env.data_dir, std::time::Duration::from_secs(30))
            .unwrap();
    crate::modules::rsk::run::with_test_pipeline_attempts(1, || {
        crate::modules::rsk::run(
            session,
            &runtime.global,
            &runtime.client,
            RunOptions {
                mode,
                budget: None,
                interrupt: None,
                yield_now: &|| false,
                pipeline_batch_size: Some(1),
                loaded: None,
            },
            lock,
        )
        .unwrap()
        .summary
    })
}

#[test]
fn grf_008_recalculation_stopped_after_a_batch_keeps_the_old_record() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    stage_quiet_document(&engine, &session, 1);
    stage_quiet_document(&engine, &session, 2);
    command(&engine, "finding.run", json!({}));
    computed_by_old_rules(&session);
    let first = one_batch(&env, &session, RiskRunMode::All);
    assert_eq!(first.documents, 1);
    assert!(first.budget_reached);
    let old = std::collections::BTreeSet::from([Some("old".to_owned())]);
    assert_eq!(recorded(&session).len(), 2);
    assert!(recorded(&session).is_superset(&old));
    let shown = coverage(&engine);
    assert_eq!(shown["pending_documents"], 1);
    assert_eq!(
        shown["rules_changed"],
        json!({"recalculating":true,"documents":0})
    );
    let risk = risk_row(&engine);
    assert_eq!(risk["done"], 1);
    assert_eq!(risk["total"], 2);
    command(&engine, "finding.run", json!({}));
    assert_quiet(&engine);
}

#[test]
fn grf_008_recalculation_stopped_before_the_graph_check_is_not_finished() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    stage_quiet_document(&engine, &session, 1);
    command(&engine, "finding.run", json!({}));
    computed_by_old_rules(&session);
    // 换了内置规则包的版本第一次打开时，图谱的规则证明要先刷新，所有资料都暂时算作等上游。
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            assert!(crate::infra::db::meta_set(tx, "grf_rule_proof_v1", "")?);
            Ok::<_, crate::infra::db::SqlError>(())
        })
        .unwrap();
    let stopped = command(&interrupted(&env), "finding.run", json!({"all":true}));
    assert_eq!(stopped["interrupted"], true);
    assert_eq!(stopped["documents"], 0);
    assert_eq!(
        recorded(&session),
        [Some("old".to_owned())].into(),
        "一份都没算，不能记成按新规则算过"
    );
    assert_eq!(stopped["caught_up"], false);
    assert_eq!(stopped["waiting_upstream"], 1);
    command(&engine, "finding.run", json!({"all":true}));
    assert_quiet(&engine);
}

#[test]
fn grf_008_recalculation_finishes_when_its_last_document_fails() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    let broken = stage_risk_document(&engine, &session, 1);
    command(&engine, "finding.run", json!({}));
    let id = command(&engine, "finding.list", json!({"doc":broken}))["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    command(
        &engine,
        "finding.decide",
        json!({"id":[id],"as":"confirmed"}),
    );
    computed_by_old_rules(&session);
    sql(
        &session,
        &["UPDATE rsk_decision SET envelope=json_set(envelope,'$.signature','invalid')"],
    );
    assert!(
        engine
            .run_command("finding.run", json!({"all":true}))
            .is_err()
    );
    // 清单要核对处置的签名，这里读统计。
    let shown = command(&engine, "finding.stats", json!({}))["coverage"].clone();
    assert_eq!(shown["failed"], 1);
    assert!(shown.get("rules_changed").is_none(), "{shown}");
}

#[test]
fn grf_008_archived_projects_are_not_told_to_recalculate() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    stage_quiet_document(&engine, &session, 1);
    command(&engine, "finding.run", json!({}));
    computed_by_old_rules(&session);
    assert_prompted(&engine, 1);
    drop(session);
    command(&engine, "project.archive", json!({}));
    let shown = coverage(&engine);
    assert_eq!(shown["risk"], "rules_changed", "状态照实给");
    assert!(shown.get("rules_changed").is_none(), "{shown}");
    command(&engine, "project.unarchive", json!({}));
    assert_prompted(&engine, 1);
}

/// 项目级的大量个人信息按哪版规则算的。
fn project_rules(session: &project::ProjectSession) -> Option<String> {
    session
        .db
        .read(|view| {
            view.query_row(
                "SELECT project_rules_fingerprint FROM rsk_state",
                &[],
                |row| row.get_opt_text(0),
            )
        })
        .unwrap()
}

/// 两份资料，合起来才够大量个人信息。
fn stage_split_pii(
    engine: &crate::Engine,
    session: &project::ProjectSession,
) -> Vec<(String, Vec<String>)> {
    (0..2)
        .map(|half| {
            let samples: Vec<_> = (0..60)
                .map(|n| format!("联系电话：1587513{:04}", half * 60 + n))
                .collect();
            let note = command(
                engine,
                "note.add",
                json!({"text":format!("个人信息资料 {half}"),"no_parse":true}),
            );
            let doc = note["document_id"].as_str().unwrap().to_owned();
            stage_texts(session, &doc, 1, &samples);
            (doc, samples)
        })
        .collect()
}

fn stage_texts(session: &project::ProjectSession, doc: &str, generation: u32, texts: &[String]) {
    let paragraphs: Vec<_> = texts.iter().map(String::as_str).collect();
    crate::modules::graph::stage_paragraphs(session, doc, generation, false, &paragraphs);
}

fn pipeline(engine: &crate::Engine, args: Value) -> Value {
    crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(120), || {
        crate::modules::rsk::run::with_test_pipeline_attempts(128, || {
            command(engine, "pipeline.run", args)
        })
    })
}

/// 发现、状态、严重度、处置与证据的全部存储内容。
fn stored(session: &project::ProjectSession) -> Vec<(String, i64, i64, String, String)> {
    session
        .db
        .read(|view| {
            view.query_all(
                "SELECT id,active,severity,display_state FROM rsk_finding ORDER BY id",
                &[],
                |row| {
                    Ok((
                        row.get_text(0)?,
                        row.get_i64(1)?,
                        row.get_i64(2)?,
                        row.get_text(3)?,
                    ))
                },
            )?
            .into_iter()
            .map(|(id, active, severity, state)| {
                let evidence = store::evidence(view, &id, "", 1000, active != 0)?;
                let evidence: Vec<_> = evidence.into_iter().map(|row| (row.0, row.1)).collect();
                Ok((id, active, severity, state, store::encode(&evidence)?))
            })
            .collect::<Result<Vec<_>, SqlError>>()
        })
        .unwrap()
}

#[test]
fn grf_008_extraction_after_a_rule_change_clears_the_prompt_like_a_full_recalculation() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    // 第 10 与 13 份的虚构口令相同，另两份合起来才够大量个人信息。
    stage_risk_document(&engine, &session, 10);
    stage_risk_document(&engine, &session, 13);
    stage_quiet_document(&engine, &session, 1);
    stage_split_pii(&engine, &session);
    pipeline(&engine, json!({"segment":["extract","graph"]}));
    command(&engine, "finding.run", json!({"all":true}));
    let list = command(&engine, "finding.list", json!({}));
    let of = |kind: &str| {
        let items = list["items"].as_array().unwrap();
        let item = items.iter().find(|item| item["type"] == kind);
        item.unwrap_or_else(|| panic!("{kind} {items:?}"))["id"].clone()
    };
    of("bulk_pii_exposure");
    command(
        &engine,
        "finding.decide",
        json!({"id":[of("password_reuse")],"as":"fixed","reason":"access_restricted"}),
    );
    let expected = stored(&session);

    // 旧规则漏掉的跨资料发现已消失，资料没有逐份记录。
    computed_by_old_rules(&session);
    sql(
        &session,
        &[
            "UPDATE rsk_doc_profile SET rules_fingerprint=NULL",
            "UPDATE rsk_state SET project_rules_fingerprint=NULL",
        ],
    );
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            let reuse = tx.query_view().query_all(
                "SELECT id FROM rsk_finding WHERE active=1 AND finding_type='password_reuse'",
                &[],
                |row| row.get_text(0),
            )?;
            for id in reuse {
                assert!(store::retire(tx, &id)?);
            }
            Ok::<_, crate::modules::rsk::Error>(())
        })
        .unwrap();
    super::change_risk_dictionary(&session);
    assert_eq!(
        coverage(&engine)["rules_changed"],
        json!({"recalculating":false,"documents":5})
    );

    crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(120), || {
        command(&engine, "extract.run", json!({"stale":true}))
    });
    pipeline(&engine, json!({}));
    assert_quiet(&engine);
    let extracted = stored(&session);
    assert_eq!(extracted, expected, "漏掉的按原编号回来，其余不变");
    command(&engine, "finding.run", json!({"all":true}));
    assert_eq!(stored(&session), extracted, "和全部重算逐条相同");
}

#[test]
fn grf_008_restored_rules_still_recalculate_documents_computed_in_between() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    let blocked = stage_quiet_document(&engine, &session, 1);
    stage_quiet_document(&engine, &session, 2);
    command(&engine, "finding.run", json!({}));
    computed_by_old_rules(&session);
    block_upstream(&engine, &session, &blocked, 2);
    command(&engine, "finding.run", json!({"all":true}));
    assert!(coverage(&engine).get("rules_changed").is_none());
    // 计划里只剩等上游的一份；另一份期间按别的规则算过，规则又改了回来。
    sql(
        &session,
        &["UPDATE rsk_doc_profile SET rules_fingerprint='between'"],
    );
    assert_eq!(
        coverage(&engine)["rules_changed"],
        json!({"recalculating":false,"documents":1})
    );
    command(&engine, "finding.run", json!({"all":true}));
    assert!(coverage(&engine).get("rules_changed").is_none());
}

#[test]
fn grf_008_documents_untouched_by_extraction_keep_the_prompt() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    stage_quiet_document(&engine, &session, 1);
    stage_risk_document(&engine, &session, 10);
    command(&engine, "finding.run", json!({"all":true}));
    super::change_risk_dictionary(&session);
    // 这一份已按现在的抽取规则抽过，重抽轮不到它；风险结果却是旧规则的。
    stage_risk_document(&engine, &session, 11);
    pipeline(&engine, json!({}));
    computed_by_old_rules(&session);
    assert_prompted(&engine, 3);

    crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(120), || {
        command(&engine, "extract.run", json!({"stale":true}))
    });
    pipeline(&engine, json!({}));
    assert_prompted(&engine, 1);
    command(&engine, "finding.run", json!({"all":true}));
    assert_quiet(&engine);
}

/// 旧版里注销过几份资料、没给风险登记待办，然后升级：旧记录都还在，等着复核。
fn deleted_by_an_old_version(
    engine: &crate::Engine,
    session: &project::ProjectSession,
    notes: &[String],
) {
    for note in notes {
        command(engine, "note.delete", json!({"note":note,"yes":true}));
    }
    computed_by_old_rules(session);
    sql(
        session,
        &[
            "DELETE FROM rsk_pending",
            "UPDATE rsk_doc_profile SET indexed=0,rules_fingerprint=NULL",
            "UPDATE rsk_value_ref SET indexed=0",
            "UPDATE rsk_state SET project_pii_recheck=1,project_rules_fingerprint=NULL",
        ],
    );
}

fn pending(session: &project::ProjectSession) -> Vec<String> {
    session
        .db
        .read(|view| {
            view.query_all(
                "SELECT scope_id FROM rsk_pending WHERE kind='document' ORDER BY scope_id",
                &[],
                |row| row.get_text(0),
            )
        })
        .unwrap()
}

/// 四份资料，前三份随后注销：一份单独有发现，两份合起来才够大量个人信息。返回注销用的笔记编号。
fn stage_upgraded(engine: &crate::Engine, session: &project::ProjectSession) -> Vec<String> {
    stage_risk_document(engine, session, 10);
    let gone = std::iter::once(stage_risk_document(engine, session, 13))
        .chain(
            stage_split_pii(engine, session)
                .into_iter()
                .map(|(doc, _)| doc),
        )
        .collect::<Vec<_>>();
    pipeline(engine, json!({"segment":["extract","graph"]}));
    command(engine, "finding.run", json!({"all":true}));
    session
        .db
        .read(|view| {
            gone.iter()
                .map(|doc| {
                    let version = crate::modules::note::search_version(view, doc, None)?;
                    Ok(version.expect("资料来自随手记").note_id)
                })
                .collect()
        })
        .unwrap()
}

#[test]
fn grf_008_one_reextraction_also_settles_documents_deleted_before_the_upgrade() {
    for args in [json!({"stale":true}), json!({"all":true})] {
        let env = Env::new();
        let engine = env.engine();
        let session = session(&engine);
        let notes = stage_upgraded(&engine, &session);
        deleted_by_an_old_version(&engine, &session, &notes);
        super::change_risk_dictionary(&session);
        assert_ne!(coverage(&engine)["risk"], "current");
        assert!(pending(&session).is_empty(), "升级和查看都不替用户开始");

        // 用户点一次，后台接着跑流水线，不再要第二次。
        crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(120), || {
            command(&engine, "extract.run", args.clone())
        });
        pipeline(&engine, json!({}));
        assert_quiet(&engine);
        assert_eq!(coverage(&engine)["stale_findings"], 0, "{args}");
        let once = stored(&session);
        command(&engine, "finding.run", json!({"all":true}));
        assert_eq!(stored(&session), once, "和全部重算逐条相同：{args}");
    }
}

/// 导入一个文件，返回资料编号。
fn import(env: &Env, engine: &crate::Engine, name: &str, content: &str) -> String {
    let path = env.root().join(name);
    std::fs::write(&path, content).unwrap();
    let args = json!({"paths":[path],"no_parse":true});
    let batch = command(engine, "import", args)["batch"]["batch_id"].clone();
    command(engine, "batch.show", json!({"batch":batch}))["items"][0]["document_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// 把一个环境的内容原样搬到另一个。先初始化一次，目录与密钥文件的访问权限照新环境的。
fn copied(from: &Env) -> Env {
    fn copy(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    let to = Env::new();
    drop(to.engine().runtime().unwrap());
    copy(&from.key_dir(), &to.key_dir());
    copy(&from.data_dir(), &to.data_dir());
    to
}

/// 每条发现的状态、全部证据（撤下的也算）与处置历史。`since` 以前就有的证据另比首次出现时间。
fn everything(
    engine: &crate::Engine,
    session: &project::ProjectSession,
    since: i64,
) -> Vec<(String, Value)> {
    stored(session)
        .into_iter()
        .map(|(id, active, severity, state, _)| {
            let evidence: Vec<_> = session
                .db
                .read(|view| store::evidence(view, &id, "", 1000, false))
                .unwrap()
                .into_iter()
                .map(|(key, item, first)| {
                    let first = (first <= since).then_some(first);
                    (key, serde_json::to_value(item).unwrap(), first)
                })
                .collect();
            let shown = command(engine, "finding.show", json!({"id":id}));
            let all = json!({
                "active":active,"severity":severity,"state":state,"evidence":evidence,
                "decisions":shown["decisions"],"disposition":shown["finding"]["disposition"],
            });
            (id, all)
        })
        .collect()
}

/// 旧版里删随手记、注销单个文件、注销整个压缩包、几份里只注销一部分，四种处置各有，然后升级。
/// 返回升级前最晚的证据时刻，与注销的那份文件。
fn upgraded_with_every_way_of_deleting() -> (Env, i64, String) {
    let env = Env::new();
    let (note, file, archive);
    let since;
    {
        let engine = env.engine();
        let session = session(&engine);
        let text = |n: u32| {
            format!("测试样本·虚拟数据 {n}\nusername=left-{n}\npassword=Synthetic-Left-{n}-u73!")
        };
        let stage = |doc: &str, n: u32| {
            crate::modules::graph::stage_paragraphs(&session, doc, 1, false, &[&text(n)]);
        };
        note = stage_risk_document(&engine, &session, 10);
        file = import(&env, &engine, "单个文件.txt", &text(1));
        stage(&file, 1);
        archive = import(&env, &engine, "资料.zip", "synthetic archive");
        for n in [2, 3] {
            let body = text(n);
            let member = ingest::test_support::expand_member(
                &session,
                &archive,
                &format!("目录/{n}.txt"),
                body.as_bytes(),
            );
            stage(&member, n);
        }
        let kept = import(&env, &engine, "留着的.txt", &text(4));
        stage(&kept, 4);
        pipeline(&engine, json!({"segment":["extract","graph"]}));
        command(&engine, "finding.run", json!({"all":true}));
        let list = command(
            &engine,
            "finding.list",
            json!({"type":["plaintext_credential"]}),
        );
        let items = list["items"].as_array().unwrap();
        assert_eq!(items.len(), 5, "每份资料各一条：{list}");
        for (item, decision) in items.iter().zip([
            json!({"as":"fixed","reason":"access_restricted"}),
            json!({"as":"false_positive","reason":"not_secret"}),
            json!({"as":"accepted","reason":"business_need"}),
            json!({"as":"confirmed"}),
        ]) {
            let mut args = decision;
            args["id"] = json!([item["id"]]);
            command(&engine, "finding.decide", args);
        }
        for doc in [&file, &archive] {
            command(&engine, "doc.delete", json!({"document":doc,"yes":true}));
        }
        let version = session
            .db
            .read(|view| crate::modules::note::search_version(view, &note, None))
            .unwrap()
            .unwrap();
        deleted_by_an_old_version(&engine, &session, &[version.note_id]);
        super::change_risk_dictionary(&session);
        since = session
            .db
            .read(|view| view.query_i64("SELECT max(created_hlc) FROM rsk_finding_evidence", &[]))
            .unwrap();
    }
    (env, since, file)
}

/// 用户点一次重抽。
fn click(engine: &crate::Engine) {
    crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(120), || {
        command(engine, "extract.run", json!({"stale":true}))
    });
}

#[test]
fn grf_008_one_reextraction_equals_a_full_recalculation_for_every_way_of_deleting() {
    // 同一份旧项目搬成两份：一份点一次重抽，一份重抽后全部重算，逐条比。
    let (env, since, _) = upgraded_with_every_way_of_deleting();
    let twin = copied(&env);
    let [once, full] = [(&env, false), (&twin, true)].map(|(env, full)| {
        let engine = env.engine();
        let session = session(&engine);
        click(&engine);
        if full {
            command(&engine, "finding.run", json!({"all":true}));
        } else {
            pipeline(&engine, json!({}));
        }
        assert_quiet(&engine);
        everything(&engine, &session, since)
    });
    assert_eq!(once.len(), full.len());
    for (once, full) in once.iter().zip(&full) {
        assert_eq!(once, full);
    }
    let gone = once.iter().filter(|(_, item)| item["active"] == 0).count();
    assert_eq!(gone, 4, "注销的四份各撤下一条");
    let decided = once
        .iter()
        .filter(|(_, item)| item["decisions"] != json!([]));
    assert_eq!(decided.count(), 4, "四种处置都还在");
}

/// 已注销、还排着没算的资料数。
fn gone_and_queued(session: &project::ProjectSession) -> usize {
    let queued = pending(session);
    session
        .db
        .read(|view| {
            let mut gone = 0;
            for doc in &queued {
                gone += usize::from(!ingest::search_document(view, doc)?);
            }
            Ok(gone)
        })
        .unwrap()
}

/// 抽取任务里最后没做成的有几个。
fn failed_extractions(session: &project::ProjectSession) -> usize {
    let tasks = session
        .db
        .read(|view| {
            crate::infra::jobs::tasks_for_tests(view, crate::infra::jobs::JobKind::Extract)
        })
        .unwrap();
    tasks.iter().filter(|task| task.1 == "failed").count()
}

const KILLED_ROOT: &str = "CLAIRMAP_TEST_REEXTRACTION_ROOT";

/// 子进程入口，没有环境变量时什么也不做：点一次重抽，抽取做到一半就停住，等父进程来杀。
#[test]
fn grf_008_child_reextraction_waits_to_be_killed() {
    let Some(root) = std::env::var_os(KILLED_ROOT).map(std::path::PathBuf::from) else {
        return;
    };
    let reached = root.join("reached");
    let engine = crate::Engine::with_overrides(crate::paths::PathOverrides {
        key_dir: Some(root.join("keys")),
        data_dir: Some(root.join("data")),
    })
    .with_env(crate::config::EnvSource::fixed(std::iter::empty::<(
        &str,
        &str,
    )>()))
    .with_progress(move |event| {
        if matches!(event.phase, crate::ProgressPhase::Extracting { .. }) {
            std::fs::write(&reached, "").unwrap();
            loop {
                std::thread::park();
            }
        }
    });
    click(&engine);
    panic!("抽取做完了也没有被杀");
}

/// 另起一个进程点重抽，抽取做到一半把它杀掉。
fn kill_halfway(env: &Env) {
    use std::{
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "modules::rsk::tests::rules_changed::grf_008_child_reextraction_waits_to_be_killed",
            "--test-threads=1",
        ])
        .env(KILLED_ROOT, env.root())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(300);
    let mut ended = None;
    while !env.root().join("reached").exists() && ended.is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        ended = child.try_wait().unwrap();
    }
    let _ = child.kill();
    child.wait().unwrap();
    assert!(ended.is_none(), "还没杀就自己结束了：{ended:?}");
    assert!(env.root().join("reached").exists(), "一直没做到抽取");
}

/// 升级后的旧项目搬一份，按 `stop` 走完，返回全部结果。
fn after_stop(env: &Env, since: i64, stop: impl FnOnce(&Env)) -> Vec<(String, Value)> {
    let env = copied(env);
    stop(&env);
    // 换一个进程接着看。
    let engine = env.engine();
    let session = session(&engine);
    pipeline(&engine, json!({}));
    assert_quiet(&engine);
    everything(&engine, &session, since)
}

fn assert_same(actual: &[(String, Value)], expected: &[(String, Value)]) {
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!(actual, expected);
    }
}

#[test]
fn grf_008_reextraction_killed_halfway_ends_the_same() {
    let (env, since, _) = upgraded_with_every_way_of_deleting();
    let expected = after_stop(&env, since, |env| click(&env.engine()));
    // 杀掉以后不再点，后台接着做完。
    let killed = after_stop(&env, since, |env| {
        kill_halfway(env);
        assert_eq!(
            gone_and_queued(&session(&env.engine())),
            4,
            "已登记，还没算"
        );
    });
    assert_same(&killed, &expected);
    // 刚登记完、一份都没排进抽取就取消：再点一次。
    let cancelled = after_stop(&env, since, |env| {
        command(&interrupted(env), "extract.run", json!({"stale":true}));
        assert_eq!(
            gone_and_queued(&session(&env.engine())),
            4,
            "已登记，还没算"
        );
        click(&env.engine());
    });
    assert_same(&cancelled, &expected);
}

#[test]
fn grf_008_reextraction_that_failed_to_extract_ends_the_same() {
    let (env, since, _) = upgraded_with_every_way_of_deleting();
    let expected = after_stop(&env, since, |env| click(&env.engine()));
    let failed = after_stop(&env, since, |env| {
        let engine = env.engine();
        let session = session(&engine);
        assert_eq!(failed_extractions(&session), 0);
        // 抽取照常开始、匹配，结果写不进库；重试一次还是不行，记成失败。
        extract::fail_commits_for_tests(&session.db, true);
        click(&engine);
        extract::fail_commits_for_tests(&session.db, false);
        assert_eq!(failed_extractions(&session), 1, "在用的那份抽取失败");
        assert_eq!(gone_and_queued(&session), 4, "已登记，还没算");
        // 再点一次。
        click(&engine);
    });
    assert_same(&failed, &expected);
}

#[test]
fn grf_008_reextraction_with_risk_paused_ends_the_same() {
    let (env, since, _) = upgraded_with_every_way_of_deleting();
    let expected = after_stop(&env, since, |env| click(&env.engine()));
    let paused = after_stop(&env, since, |env| {
        let engine = env.engine();
        let session = session(&engine);
        click(&engine);
        // 桌面暂停了风险段：后台只推进没暂停的几段，跑几轮都不碰风险。
        for _ in 0..2 {
            pipeline(&engine, json!({"segment":["extract","graph","index"]}));
            assert_eq!(gone_and_queued(&session), 4, "暂停着，一份都不算");
            assert_eq!(coverage(&engine)["risk"], "pending");
        }
        // 恢复以后不用再点，后台接着做完。
    });
    assert_same(&paused, &expected);
}

#[test]
fn grf_008_documents_that_failed_before_are_tried_again_by_reextraction() {
    let (env, _, file) = upgraded_with_every_way_of_deleting();
    // 登记以后，其中一份没算成。
    let fail = |env: &Env, engine: &crate::Engine| {
        command(&interrupted(env), "extract.run", json!({"stale":true}));
        let session = session(engine);
        let failed = session
            .db
            .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
                let mut queued = store::pending(&tx.query_view(), true, 10, None, None)?;
                queued.retain(|item| item.id == file);
                store::fail(tx, &queued, "relation_limit")
            })
            .unwrap();
        assert_eq!(failed, 1);
    };
    let retry = copied(&env);
    let engine = retry.engine();
    // 上次没算成的，点一次就重来、算成。
    fail(&retry, &engine);
    click(&engine);
    pipeline(&engine, json!({}));
    assert_quiet(&engine);

    let engine = env.engine();
    fail(&env, &engine);
    click(&engine);
    fail(&env, &engine);
    // 又失败了：写有几份没算成、可以重试，不再叫人重抽或全部重算。
    pipeline(&engine, json!({}));
    let shown = coverage(&engine);
    assert_eq!(shown["risk"], "pending", "{shown}");
    assert_eq!(shown["failed"], 1, "{shown}");
    for other in ["rules_changed", "reextract_first", "reextracting"] {
        assert!(shown.get(other).is_none(), "{other}：{shown}");
    }
    command(&engine, "finding.run", json!({"retry_failed":true}));
    assert_quiet(&engine);
}

fn risk_fingerprint(engine: &crate::Engine, session: &project::ProjectSession) -> String {
    let runtime = engine.runtime().unwrap();
    runtime
        .global
        .read(|global| {
            Ok(session
                .db
                .read(|view| crate::risk_read::RiskRules::fingerprint(global, view)))
        })
        .unwrap()
        .unwrap()
}

/// 漏登记的名单：现在的查法，与从旧发现找起、逐份看还在不在用的老查法。老查法慢，结果是对的，留着对照。
fn left_behind_both_ways(engine: &crate::Engine, session: &project::ProjectSession) -> Vec<String> {
    let fingerprint = risk_fingerprint(engine, session);
    let (new, old) = session
        .db
        .read(|view| {
            let mut documents = store::documents_by_other_rules(view, &fingerprint, 0)?;
            documents.extend(view.query_all(
                "SELECT document_id FROM rsk_doc_profile WHERE indexed=0
                 UNION SELECT document_id FROM rsk_value_ref WHERE indexed=0",
                &[],
                |row| row.get_text(0),
            )?);
            documents.extend(store::stale_documents(view, &fingerprint)?);
            let mut old = Vec::new();
            for document in documents {
                let queued = view.query_i64(
                    "SELECT EXISTS(SELECT 1 FROM rsk_pending
                       WHERE kind='document' AND scope_id=?1 AND error_class IS NULL)",
                    &[document.as_str().into()],
                )? != 0;
                if !queued && !ingest::search_document(view, &document)? {
                    old.push(document);
                }
            }
            let mut new = crate::modules::rsk::left_behind(view, &fingerprint)?;
            new.sort();
            Ok((new, old))
        })
        .unwrap();
    assert_eq!(new, old, "两种查法名单相同");
    new
}

fn register(engine: &crate::Engine, session: &project::ProjectSession, found: &[String]) -> u64 {
    let fingerprint = risk_fingerprint(engine, session);
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            crate::modules::rsk::enqueue_left_behind(tx, &fingerprint, found)
        })
        .unwrap()
}

#[test]
fn grf_008_reextraction_registers_only_what_was_left_behind() {
    // 没注销过的旧项目，点重抽不许因此多登记、多算。
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    stage_upgraded(&engine, &session);
    deleted_by_an_old_version(&engine, &session, &[]);
    assert!(left_behind_both_ways(&engine, &session).is_empty());
    assert!(pending(&session).is_empty());
}

#[test]
fn grf_008_the_list_of_left_behind_documents_is_complete_for_every_way_of_deleting() {
    let (env, _, file) = upgraded_with_every_way_of_deleting();
    let engine = env.engine();
    let session = session(&engine);
    let found = left_behind_both_ways(&engine, &session);
    assert_eq!(found.len(), 4, "四种删法各一份");

    // 登记以前又原样导回来的，不登记。
    let back = copied(&env);
    {
        let engine = back.engine();
        let session = self::session(&engine);
        std::fs::remove_file(back.root().join("单个文件.txt")).ok();
        let again = import(
            &back,
            &engine,
            "单个文件.txt",
            "测试样本·虚拟数据 1\nusername=left-1\npassword=Synthetic-Left-1-u73!",
        );
        assert_eq!(again, file, "同一份资料");
        assert_eq!(register(&engine, &session, &found), 3);
        assert_eq!(gone_and_queued(&session), 3);
        assert!(left_behind_both_ways(&engine, &session).is_empty());
    }

    // 登记过的不再登记；没算成的再点一次还要登记。
    assert_eq!(register(&engine, &session, &found), 4);
    assert!(left_behind_both_ways(&engine, &session).is_empty());
    assert_eq!(register(&engine, &session, &found), 0, "已经登记过");
    let failed = session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            let mut queued = store::pending(&tx.query_view(), true, 10, None, None)?;
            queued.retain(|item| item.id == file);
            store::fail(tx, &queued, "relation_limit")
        })
        .unwrap();
    assert_eq!(failed, 1);
    assert_eq!(left_behind_both_ways(&engine, &session), [file]);
    assert_eq!(register(&engine, &session, &found), 1, "上次没算成的");
}

/// 六种来源各只留一样，拿掉查询里的哪一种都会少一份。
#[test]
fn grf_008_each_source_of_a_left_behind_document_is_found_alone() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    stage_risk_document(&engine, &session, 10);
    let docs: Vec<String> = (0..9)
        .map(|n| {
            let args = json!({"text":format!("虚拟 {n}"),"no_parse":true});
            let note = command(&engine, "note.add", args);
            let doc = note["document_id"].as_str().unwrap().to_owned();
            command(
                &engine,
                "note.delete",
                json!({"note":note["note_id"],"yes":true}),
            );
            doc
        })
        .collect();
    pipeline(&engine, json!({}));
    command(&engine, "finding.run", json!({"all":true}));
    assert!(
        left_behind_both_ways(&engine, &session).is_empty(),
        "都算好了"
    );

    let now = risk_fingerprint(&engine, &session);
    let profile = |doc: &str, indexed: u8, rules: &str| {
        format!(
            "INSERT INTO rsk_doc_profile(document_id,input_revision,counters,exclusions,indexed,rules_fingerprint)
             VALUES('{doc}','r','{{}}','{{}}',{indexed},{rules})"
        )
    };
    let finding = |id: &str, kind: &str, key: &str| {
        format!(
            "INSERT INTO rsk_finding(id,canonical_id,anchor_kind,anchor_key,finding_type,rule,severity,score,band,
               display_state,active,model_only,fingerprint,payload,last_seen,created_by,created_hlc)
             VALUES('{id}','{id}','{kind}','{key}','plaintext_credential','r',1,1.0,'high','new',1,0,'old','{{}}',1,'t',1)"
        )
    };
    let evidence = |id: &str, doc: &str| {
        format!(
            "INSERT INTO rsk_finding_evidence(finding_id,reference_key,document_id,payload,last_seen,created_by,created_hlc)
             VALUES('{id}','k','{doc}','{{}}',1,'t',1)"
        )
    };
    let rows = [
        // 只剩旧记录：没补完索引的、按别的规则算的、没记规则的、只剩值引用的
        profile(&docs[0], 0, "NULL"),
        profile(&docs[1], 1, "'old'"),
        profile(&docs[2], 1, "NULL"),
        format!(
            "INSERT INTO rsk_value_ref(entity_id,document_id,category,indexed) VALUES('e','{}','c',0)",
            docs[3]
        ),
        // 只剩旧发现：证据指着它的、以它为主体的；记录是按现在的规则算的
        profile(&docs[4], 1, &format!("'{now}'")),
        finding("fnd_evidence", "entity", "e"),
        evidence("fnd_evidence", &docs[4]),
        finding("fnd_anchor", "document", &docs[5]),
        // 两样都有
        profile(&docs[6], 1, "'old'"),
        finding("fnd_both", "document", &docs[6]),
        evidence("fnd_both", &docs[6]),
        // 贡献过大量个人信息，项目级的没按现在的规则算过
        profile(&docs[7], 1, &format!("'{now}'")),
        format!(
            "INSERT INTO rsk_input_scope(document_id,scope_key) VALUES('{}','project_pii')",
            docs[7]
        ),
        "UPDATE rsk_state SET project_rules_fingerprint='old',project_pii_recheck=0".into(),
        // 什么旧的都没留下
        profile(&docs[8], 1, &format!("'{now}'")),
    ];
    let rows: Vec<_> = rows.iter().map(String::as_str).collect();
    sql(&session, &rows);
    let mut expected = docs[..8].to_vec();
    expected.sort();
    assert_eq!(left_behind_both_ways(&engine, &session), expected);
}

#[test]
fn grf_008_nfr_002_left_behind_documents_are_found_from_indexes_alone() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    let plans = session.db.read(store::left_behind_plan).unwrap();
    let long = plans.iter().filter(|plan| {
        plan.starts_with("SEARCH") && !plan.contains(" q ") && !plan.contains(" s ")
    });
    // 发现、证据、分析记录与值引用的行里有长字段，只走索引，不回到整行。
    assert!(long.clone().count() >= 8, "{plans:?}");
    for plan in long {
        assert!(plan.contains("USING COVERING INDEX"), "{plan}");
    }
    let scans: Vec<_> = plans
        .iter()
        .filter(|plan| plan.starts_with("SCAN"))
        .collect();
    for plan in scans {
        assert!(
            plan.contains("CONSTANT ROW")
                || plan.starts_with("SCAN gone")
                || ["SCAN old", "SCAN step"].contains(&plan.as_str()),
            "{plan}"
        );
    }
}

#[test]
fn grf_008_project_pii_is_recalculated_before_the_prompt_clears() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    let docs = stage_split_pii(&engine, &session);
    pipeline(&engine, json!({"segment":["extract","graph"]}));
    command(&engine, "finding.run", json!({"all":true}));
    let current = project_rules(&session);
    assert!(current.is_some());
    let expected = stored(&session);
    computed_by_old_rules(&session);

    // 只算完一份：项目级的还混着旧结果，不能记成算过。
    one_batch(&env, &session, RiskRunMode::All);
    assert_eq!(recorded(&session).len(), 2);
    assert_eq!(project_rules(&session).as_deref(), Some("old"));

    // 算完的那份又换版：另一份算完时项目级的只能推后。
    let done = session
        .db
        .read(|view| {
            view.query_row(
                "SELECT document_id FROM rsk_doc_profile WHERE rules_fingerprint IS NOT 'old'",
                &[],
                |row| row.get_text(0),
            )
        })
        .unwrap();
    let (doc, texts) = docs.iter().find(|(doc, _)| *doc == done).unwrap();
    stage_texts(&session, doc, 2, texts);
    pipeline(&engine, json!({"segment":["extract"]}));
    let waiting = command(&engine, "finding.run", json!({}));
    assert_eq!(recorded(&session).len(), 1, "两份都记成新规则了");
    assert_eq!(project_rules(&session).as_deref(), Some("old"));
    assert_eq!(waiting["caught_up"], false);
    assert_eq!(waiting["waiting_upstream"], 1);

    pipeline(&engine, json!({}));
    command(&engine, "finding.run", json!({}));
    assert_eq!(project_rules(&session), current);
    assert_quiet(&engine);
    assert_eq!(stored(&session), expected);

    // 项目级的还排着复核时提示在；没有排着的复核时由贡献它的资料带着重算。
    sql(
        &session,
        &["UPDATE rsk_state SET project_rules_fingerprint='old',project_pii_recheck=1"],
    );
    assert_eq!(
        coverage(&engine)["rules_changed"],
        json!({"recalculating":true,"documents":0})
    );
    assert_eq!(
        risk_row(&engine)["waiting"],
        json!([{"condition":"rules_changed","count":0}])
    );
    command(&engine, "finding.run", json!({}));
    assert_quiet(&engine);
    sql(
        &session,
        &["UPDATE rsk_state SET project_rules_fingerprint='old'"],
    );
    assert_prompted(&engine, 2);
    command(&engine, "finding.run", json!({"all":true}));
    assert_quiet(&engine);
}

/// 三份资料共用一个虚构口令。
fn stage_shared_password(
    engine: &crate::Engine,
    session: &project::ProjectSession,
) -> Vec<(String, String)> {
    (0..3)
        .map(|n| {
            let body = format!(
                "测试样本·虚拟数据 {n}\nusername=shared-{n}\npassword=Synthetic-Shared-u73!"
            );
            let note = command(engine, "note.add", json!({"text":body,"no_parse":true}));
            let doc = note["document_id"].as_str().unwrap().to_owned();
            stage_texts(session, &doc, 1, std::slice::from_ref(&body));
            pipeline(engine, json!({"segment":["extract","graph"]}));
            (doc, body)
        })
        .collect()
}

/// 按发现类型取编号与它记下的规则。
fn finding_rules(session: &project::ProjectSession, kind: &str) -> Vec<(String, String)> {
    session
        .db
        .read(|view| {
            view.query_all(
                "SELECT id,fingerprint FROM rsk_finding WHERE active=1 AND finding_type=?1",
                &[kind.into()],
                |row| Ok((row.get_text(0)?, row.get_text(1)?)),
            )
        })
        .unwrap()
}

/// 整个项目的大量个人信息，不含单份资料的。
fn project_pii(session: &project::ProjectSession) -> Vec<String> {
    session
        .db
        .read(|view| {
            view.query_all(
                "SELECT id FROM rsk_finding WHERE active=1 AND anchor_kind='project'",
                &[],
                |row| row.get_text(0),
            )
        })
        .unwrap()
}

fn retire(session: &project::ProjectSession, id: &str) {
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            assert!(store::retire(tx, id)?);
            Ok::<_, crate::modules::rsk::Error>(())
        })
        .unwrap();
}

#[test]
fn grf_008_shared_password_recalculated_in_batches_matches_a_full_run() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    let docs = stage_shared_password(&engine, &session);
    command(&engine, "finding.run", json!({"all":true}));
    let expected = stored(&session);
    let reuse = finding_rules(&session, "password_reuse");
    assert_eq!(reuse.len(), 1);

    // 旧规则漏掉了复用。一批一份，算完一份停一次。
    computed_by_old_rules(&session);
    retire(&session, &reuse[0].0);
    for left in [2, 1] {
        one_batch(&env, &session, RiskRunMode::All);
        let shown = coverage(&engine);
        assert_eq!(shown["pending_documents"], left);
        assert_eq!(
            shown["rules_changed"],
            json!({"recalculating":true,"documents":0})
        );
    }
    one_batch(&env, &session, RiskRunMode::All);
    assert_quiet(&engine);
    assert_eq!(stored(&session), expected);

    // 有一份等上游：共用口令的都等它，复用仍是旧的，不写已追平。
    computed_by_old_rules(&session);
    let (doc, body) = &docs[1];
    stage_texts(&session, doc, 2, std::slice::from_ref(body));
    pipeline(&engine, json!({"segment":["extract"]}));
    let waiting = command(&engine, "finding.run", json!({"all":true}));
    assert_eq!(waiting["caught_up"], false);
    assert_eq!(waiting["waiting_upstream"], 3);
    assert_eq!(finding_rules(&session, "password_reuse")[0].1, "old");
    assert_eq!(recorded(&session), [Some("old".to_owned())].into());
    pipeline(&engine, json!({}));
    assert_quiet(&engine);
    assert_eq!(stored(&session), expected);

    // 有一份失败：一直报失败、不写已追平；重试成功以后和全部重算相同。
    computed_by_old_rules(&session);
    command(&interrupted(&env), "finding.run", json!({"all":true}));
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            let mut queued = store::pending(&tx.query_view(), true, 10, None, None)?;
            queued.retain(|item| item.id == *doc);
            store::fail(tx, &queued, "relation_limit")
        })
        .unwrap();
    let failed = command(&engine, "finding.run", json!({}));
    assert_eq!(failed["caught_up"], false);
    assert_eq!(failed["failed"], 1);
    let shown = coverage(&engine);
    assert_eq!(shown["failed"], 1);
    assert_eq!(shown["risk"], "pending");
    assert!(recorded(&session).contains(&Some("old".to_owned())));
    command(&engine, "finding.run", json!({"retry_failed":true}));
    assert_quiet(&engine);
    assert_eq!(stored(&session), expected);
    command(&engine, "finding.run", json!({"all":true}));
    assert_eq!(stored(&session), expected);
}

#[test]
fn grf_008_rules_changed_again_midway_leave_no_current_record() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    stage_split_pii(&engine, &session);
    pipeline(&engine, json!({"segment":["extract","graph"]}));
    command(&engine, "finding.run", json!({"all":true}));
    let first = project_rules(&session);
    computed_by_old_rules(&session);
    one_batch(&env, &session, RiskRunMode::All);
    super::change_risk_dictionary(&session);
    // 算过的那份是上一版的，两份都要再算。
    assert_eq!(
        coverage(&engine)["rules_changed"],
        json!({"recalculating":false,"documents":2})
    );
    assert_eq!(project_rules(&session).as_deref(), Some("old"));
    crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(120), || {
        command(&engine, "extract.run", json!({"stale":true}))
    });
    one_batch(&env, &session, RiskRunMode::All);
    assert_eq!(project_rules(&session).as_deref(), Some("old"));
    assert_eq!(
        coverage(&engine)["rules_changed"],
        json!({"recalculating":true,"documents":0})
    );
    command(&engine, "finding.run", json!({"all":true}));
    assert!(coverage(&engine).get("rules_changed").is_none());
    let last = project_rules(&session);
    assert!(last.is_some() && last != first);
    assert_eq!(recorded(&session), [last].into());
}

#[test]
fn grf_008_little_pii_and_removed_contributors_do_not_hold_the_prompt() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    let docs = stage_split_pii(&engine, &session);
    pipeline(&engine, json!({"segment":["extract","graph"]}));
    command(&engine, "finding.run", json!({"all":true}));
    let current = project_rules(&session);
    assert_eq!(project_pii(&session).len(), 1);
    let remove = |doc: &str| {
        session
            .db
            .write(
                OpSpec::new(AuditAction::DocumentDelete, session.via),
                |tx| {
                    ingest::retire_visibility(tx, doc, ingest::DocumentVisibility::Deleted)?;
                    crate::modules::graph::invalidate_removed_document(tx, doc)
                },
            )
            .unwrap();
        pipeline(&engine, json!({}));
    };

    // 旧结果里注销一份：另一份还没算，项目级的不能记成算过。
    computed_by_old_rules(&session);
    remove(&docs[0].0);
    assert_eq!(project_rules(&session).as_deref(), Some("old"));
    assert!(project_pii(&session).is_empty());
    assert_prompted(&engine, 1);

    // 剩下的不够大量，照样算过就消失。
    command(&engine, "finding.run", json!({"all":true}));
    assert_eq!(project_rules(&session), current);
    assert_quiet(&engine);

    // 算完一份、注销没算的那份以后，剩下的都是新规则的。
    let texts: Vec<_> = (0..60)
        .map(|n| format!("联系电话：1587514{n:04}"))
        .collect();
    let note = command(
        &engine,
        "note.add",
        json!({"text":"个人信息资料丙","no_parse":true}),
    );
    let extra = note["document_id"].as_str().unwrap().to_owned();
    stage_texts(&session, &extra, 1, &texts);
    pipeline(&engine, json!({}));
    assert_quiet(&engine);
    sql(
        &session,
        &[
            &format!(
                "UPDATE rsk_doc_profile SET rules_fingerprint='old' WHERE document_id='{extra}'"
            ),
            "UPDATE rsk_state SET project_rules_fingerprint='old'",
        ],
    );
    assert_prompted(&engine, 1);
    remove(&extra);
    assert_eq!(project_rules(&session), current);
    assert_quiet(&engine);

    // 贡献个人信息的全注销以后没有可算的。
    computed_by_old_rules(&session);
    remove(&docs[1].0);
    assert_quiet(&engine);
}

#[test]
fn grf_008_project_pii_blocked_by_an_unrelated_document_waits_upstream() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    let docs = stage_split_pii(&engine, &session);
    let unrelated = stage_quiet_document(&engine, &session, 1);
    pipeline(&engine, json!({"segment":["extract","graph"]}));
    command(&engine, "finding.run", json!({"all":true}));
    assert_eq!(project_pii(&session).len(), 1);

    // 重算后不再够大量，旧的项目级发现要撤下；不相干的一份却一直等上游。
    stage_texts(&session, &docs[0].0, 2, &docs[0].1[..5]);
    pipeline(&engine, json!({"segment":["extract","graph"]}));
    computed_by_old_rules(&session);
    block_upstream(&engine, &session, &unrelated, 2);
    let run = command(&engine, "finding.run", json!({"all":true}));
    assert_eq!(project_rules(&session).as_deref(), Some("old"));
    assert_eq!(project_pii(&session).len(), 1, "还有资料没算，不判消失");
    // 现在没有命令能让复核往前走：写等上游，不写“接着做”，也不写已追平。
    for shown in [run.clone(), coverage(&engine)] {
        assert_eq!(shown["waiting_upstream"], 1, "{shown}");
        assert!(shown.get("rules_changed").is_none(), "{shown}");
    }
    assert_eq!(run["caught_up"], false);
    assert_eq!(
        risk_row(&engine)["waiting"],
        json!([{"condition":"upstream_publication","count":1}])
    );

    command(
        &engine,
        "pipeline.retry",
        json!({"segment":"graph","reason":["budget_exceeded"]}),
    );
    pipeline(&engine, json!({}));
    assert_quiet(&engine);
    assert!(project_pii(&session).is_empty());
    assert_eq!(recorded(&session), [project_rules(&session)].into());
}

#[test]
fn grf_008_a_real_failure_inside_a_batch_keeps_only_its_own_old_record() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    let broken = stage_risk_document(&engine, &session, 4);
    for n in 5..8 {
        stage_risk_document(&engine, &session, n);
    }
    stage_quiet_document(&engine, &session, 1);
    command(&engine, "finding.run", json!({"all":true}));
    let rows = command(&engine, "finding.list", json!({"doc":broken}));
    let id = rows["items"][0]["id"].as_str().unwrap().to_owned();
    command(
        &engine,
        "finding.decide",
        json!({"id":[id],"as":"fixed","reason":"access_restricted"}),
    );
    let expected = stored(&session);
    let current = recorded(&session);
    let envelope = session
        .db
        .read(|view| {
            view.query_row(
                "SELECT envelope FROM rsk_decision WHERE finding_id=?1",
                &[id.as_str().into()],
                |row| row.get_text(0),
            )
        })
        .unwrap();
    let set_envelope = |value: &str| {
        session
            .db
            .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
                tx.execute(
                    "UPDATE rsk_decision SET envelope=?2 WHERE finding_id=?1",
                    &[id.as_str().into(), value.into()],
                )
            })
            .unwrap();
    };

    // 处置的签名坏了，这一份真的算不成；五份在同一批里。
    let mut invalid: Value = serde_json::from_str(&envelope).unwrap();
    invalid["signature"] = json!("invalid");
    set_envelope(&invalid.to_string());
    computed_by_old_rules(&session);
    command(&interrupted(&env), "finding.run", json!({"all":true}));
    pipeline(&engine, json!({"segment":["risk"]}));
    let failures = command(&engine, "pipeline.failures", json!({"segment":"risk"}));
    assert_eq!(failures["items"].as_array().unwrap().len(), 1);
    assert_eq!(failures["items"][0]["document_id"], broken);
    assert_eq!(failures["items"][0]["reason"], "integrity");
    let old = session
        .db
        .read(|view| {
            view.query_all(
                "SELECT document_id FROM rsk_doc_profile WHERE rules_fingerprint='old'",
                &[],
                |row| row.get_text(0),
            )
        })
        .unwrap();
    assert_eq!(old, [broken], "失败的仍是旧记录，同批其余的记新");
    let shown = command(&engine, "finding.stats", json!({}))["coverage"].clone();
    assert_eq!(shown["failed"], 1);
    assert_eq!(shown["risk"], "pending");
    assert!(shown.get("rules_changed").is_none(), "{shown}");

    set_envelope(&envelope);
    command(&engine, "finding.run", json!({"retry_failed":true}));
    assert_quiet(&engine);
    assert_eq!(recorded(&session), current);
    assert_eq!(stored(&session), expected);
}

/// 资料的胜出提及很长，逐份翻过去才读得到规则记录；状态每几秒查一次，只能走索引。
#[test]
fn grf_008_nfr_002_rule_records_are_read_from_the_index_alone() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    let plans = session.db.read(store::rules_query_plans).unwrap();
    // 每一步读表都只走索引：按主键取整行，或者走了索引又回到表里，都会翻过长字段。
    let reads: Vec<_> = plans
        .iter()
        .filter(|plan| plan.starts_with("SEARCH") || plan.starts_with("SCAN"))
        .filter(|plan| {
            // 常量行、传进来的编号，与只有几种版本的中间结果
            !plan.contains("CONSTANT ROW")
                && !plan.contains("SCAN j VIRTUAL TABLE")
                && !["SCAN old", "SCAN step"].contains(&plan.as_str())
        })
        .collect();
    assert!(reads.len() >= 12, "{plans:?}");
    for plan in reads {
        assert!(plan.contains("USING COVERING INDEX"), "{plan}");
    }
    // 证据只按资料找；旧发现按“版本加编号”命中，不先列出全部。
    assert!(
        !plans.iter().any(|plan| plan.contains("AND finding_id=?")),
        "{plans:?}"
    );
    assert!(
        plans
            .iter()
            .any(|plan| plan.contains("(fingerprint=? AND id=?")),
        "{plans:?}"
    );
}
