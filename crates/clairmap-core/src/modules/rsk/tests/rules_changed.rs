//! 风险规则换版后的提示：旧结果要重算时，状态、覆盖与回执说法一致，照提示做完才消失。
// REQ: GRF-008

use std::sync::{Arc, atomic::AtomicBool};

use serde_json::{Value, json};

use super::{command, risk_row, stage_risk_document};
use crate::{
    infra::db::{OpSpec, SqlError},
    modules::{project, rsk::store},
    runtime::test_support::Env,
};
use clairmap_contracts::audit::AuditAction;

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
            "UPDATE rsk_state SET fingerprint='old'",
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

fn recorded(session: &project::ProjectSession) -> Option<String> {
    session
        .db
        .read(|view| Ok(store::state(view)?.fingerprint))
        .unwrap()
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
    assert_eq!(coverage["rules_changed"], json!({"recalculating":false}));
    let run = command(engine, "finding.run", json!({}));
    assert_eq!(run["caught_up"], false);
    assert_eq!(run["rules_changed"], json!({"recalculating":false}));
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
    assert_prompted(&engine, 2);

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
        let started = json!({"recalculating":true});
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
        (2, "UPDATE rsk_state SET fingerprint='old'"),
        (3, "UPDATE rsk_state SET fingerprint=NULL"),
    ] {
        sql(&session, &[old, "UPDATE rsk_finding SET fingerprint='old'"]);
        block_upstream(&engine, &session, &blocked, generation);
        let stale = command(&engine, "finding.run", json!({"stale":true}));
        let all = command(&engine, "finding.run", json!({"all":true}));
        assert_eq!(recorded(&session), current, "能算的都算完就算做完");
        // 还在等的另外写，不混进规则变了。
        assert_eq!(all["waiting_upstream"], 1);
        assert_eq!(all["caught_up"], false);
        assert!(all.get("rules_changed").is_none(), "{all}");
        assert_eq!(stale["rules_changed"], json!({"recalculating":false}));
        let shown = coverage(&engine);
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
            json!({"segment":"graph","all":true}),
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
    stage_risk_document(&engine, &session, 1);
    stage_quiet_document(&engine, &session, 2);
    command(&engine, "finding.run", json!({}));
    computed_by_old_rules(&session);
    command(&interrupted(&env), "finding.run", json!({"all":true}));
    let fail_first = || {
        session
            .db
            .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
                let queued = store::pending(&tx.query_view(), true, 1, None, None)?;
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
        &["UPDATE rsk_state SET fingerprint='old',target_fingerprint='old'"],
    );
    assert_eq!(
        coverage(&engine)["rules_changed"],
        json!({"recalculating":false})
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
    command(&engine, "doc.delete", json!({"document":doc,"yes":true}));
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
    assert!(recorded(&session).is_none());
    assert!(coverage(&engine).get("rules_changed").is_none());

    // 只做完第一批就停下：另一份暂时标成失败，模拟这一轮没有收尾。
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
    assert!(recorded(&session).is_some(), "第一批就记下按哪版规则算");
    assert!(coverage(&engine).get("rules_changed").is_none());

    super::change_risk_dictionary(&session);
    assert_eq!(
        coverage(&engine)["rules_changed"],
        json!({"recalculating":false})
    );
}

#[test]
fn grf_008_unrecorded_rules_prompt_only_when_documents_were_analyzed() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    stage_quiet_document(&engine, &session, 1);
    command(&engine, "finding.run", json!({}));
    // 旧版只在一轮全部做完时记规则，一直有资料在等上游的项目留着空值。
    sql(&session, &["UPDATE rsk_state SET fingerprint=NULL"]);
    assert_prompted(&engine, 1);
    stage_quiet_document(&engine, &session, 2);
    command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    assert!(recorded(&session).is_none(), "普通增量不得冒充整个项目");
    assert_prompted(&engine, 2);
    command(&engine, "finding.run", json!({"all":true}));
    assert_quiet(&engine);
}

#[test]
fn grf_008_remaining_old_findings_prompt_even_if_the_project_record_is_current() {
    // 旧发现还在、项目记录却已是新规则的，照旧按发现提示。
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    stage_risk_document(&engine, &session, 1);
    stage_quiet_document(&engine, &session, 2);
    command(&engine, "finding.run", json!({"all":true}));
    sql(&session, &["UPDATE rsk_finding SET fingerprint='old'"]);
    assert_prompted(&engine, 1);
}
