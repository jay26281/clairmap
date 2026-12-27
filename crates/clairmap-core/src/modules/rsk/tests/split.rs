use serde_json::{Value, json};

use super::{command, queue_risk_document, risk_row};
use crate::{
    infra::db::{OpSpec, SqlError},
    modules::{graph, project, rsk::store},
    runtime::test_support::Env,
};
use clairmap_contracts::audit::AuditAction;

fn fixture() -> (Env, crate::Engine, project::ProjectSession, Vec<String>) {
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let docs = (1..=8)
        .map(|n| queue_risk_document(&engine, &session, n))
        .collect::<Vec<_>>();
    graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
        command(
            &engine,
            "pipeline.run",
            json!({"segment":["extract","graph"]}),
        );
    });
    (env, engine, session, docs)
}

fn enqueue_again(session: &project::ProjectSession, docs: &[String]) {
    session
        .db
        .write(
            OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
            |tx| {
                for doc in docs {
                    store::enqueue_plan(tx, doc, "all")?;
                }
                Ok::<_, SqlError>(())
            },
        )
        .unwrap();
}

fn snapshot(session: &project::ProjectSession) -> Value {
    session
        .db
        .read(|view| {
            let findings = view.query_all(
                "SELECT id,anchor_kind,anchor_key,finding_type,severity,active,display_state,fingerprint,payload
                 FROM rsk_finding ORDER BY id",
                &[],
                |row| {
                    Ok(json!([
                        row.get_text(0)?,
                        row.get_text(1)?,
                        row.get_text(2)?,
                        row.get_text(3)?,
                        row.get_i64(4)?,
                        row.get_i64(5)?,
                        row.get_text(6)?,
                        row.get_text(7)?,
                        row.get_text(8)?,
                    ]))
                },
            )?;
            let bodies = view.query_all(
                "SELECT finding_id,payload,deleted FROM rsk_finding_body ORDER BY finding_id",
                &[],
                |row| Ok(json!([row.get_text(0)?, row.get_text(1)?, row.get_i64(2)?])),
            )?;
            let evidence = view.query_all(
                "SELECT finding_id,reference_key,document_id,payload,deleted,absent
                 FROM rsk_finding_evidence ORDER BY finding_id,reference_key",
                &[],
                |row| {
                    Ok(json!([
                        row.get_text(0)?,
                        row.get_text(1)?,
                        row.get_opt_text(2)?,
                        row.get_text(3)?,
                        row.get_i64(4)?,
                        row.get_opt_i64(5)?,
                    ]))
                },
            )?;
            let counted = view.query_all(
                "SELECT document_id,category,entity_id,deleted
                 FROM rsk_counted_value ORDER BY document_id,category,entity_id",
                &[],
                |row| {
                    Ok(json!([
                        row.get_text(0)?,
                        row.get_text(1)?,
                        row.get_text(2)?,
                        row.get_i64(3)?,
                    ]))
                },
            )?;
            let decisions = view.query_all(
                "SELECT finding_id,envelope FROM rsk_decision ORDER BY finding_id,hlc,client_id,seq",
                &[],
                |row| Ok(json!([row.get_text(0)?, row.get_text(1)?])),
            )?;
            Ok::<_, SqlError>(json!({
                "findings": findings,
                "bodies": bodies,
                "evidence": evidence,
                "counted": counted,
                "decisions": decisions,
            }))
        })
        .unwrap()
}

fn assert_resume_after_segment(stop_after: usize) {
    let (_env, engine, session, docs) = fixture();
    crate::modules::rsk::run::with_test_evidence_segment_limit(usize::MAX, || {
        command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    });
    let expected = snapshot(&session);
    enqueue_again(&session, &docs);
    crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
        crate::modules::rsk::run::with_test_segment_stop_after(stop_after, || {
            command(&engine, "finding.run", json!({"all":true}))
        })
    });
    assert!(risk_row(&engine)["pending"].as_u64().unwrap_or(0) > 0);
    crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
        command(&engine, "finding.run", json!({"all":true}));
    });
    assert_eq!(snapshot(&session), expected, "分段续算结果必须逐行相同");
}

#[test]
fn grf_008_split_killed_after_first_segment_resumes_without_difference() {
    assert_resume_after_segment(1);
}

#[test]
fn grf_008_split_killed_in_the_middle_resumes_without_difference() {
    assert_resume_after_segment(2);
}

#[test]
fn grf_008_split_killed_before_last_segment_resumes_without_difference() {
    assert_resume_after_segment(3);
}

fn assert_disposition_between_segments(stop_after: usize) {
    let (_env, engine, session, docs) = fixture();
    crate::modules::rsk::run::with_test_evidence_segment_limit(usize::MAX, || {
        command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    });
    enqueue_again(&session, &docs);
    crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
        crate::modules::rsk::run::with_test_segment_stop_after(stop_after, || {
            command(&engine, "finding.run", json!({"all":true}))
        })
    });
    let id = command(&engine, "finding.list", json!({"limit":1}))["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    command(
        &engine,
        "finding.decide",
        json!({"id":[id],"as":"fixed","reason":"access_restricted"}),
    );
    crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
        command(&engine, "finding.run", json!({"all":true}));
    });
    let item = command(&engine, "finding.show", json!({"id":id}))["finding"].clone();
    assert_eq!(item["state"], "fixed", "中段处置必须保留");
    assert_ne!(item["state"], "recurred");
}

#[test]
fn grf_008_split_disposition_after_first_segment_is_preserved() {
    assert_disposition_between_segments(1);
}

#[test]
fn grf_008_split_disposition_in_the_middle_is_preserved() {
    assert_disposition_between_segments(2);
}

#[test]
fn grf_008_split_disposition_before_last_segment_is_preserved() {
    assert_disposition_between_segments(3);
}

#[test]
fn grf_008_split_partial_views_report_pending_until_the_last_segment() {
    let (_env, engine, session, docs) = fixture();
    crate::modules::rsk::run::with_test_evidence_segment_limit(usize::MAX, || {
        command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    });
    enqueue_again(&session, &docs);
    crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
        crate::modules::rsk::run::with_test_segment_stop_after(1, || {
            command(&engine, "finding.run", json!({"all":true}))
        })
    });
    let list = command(&engine, "finding.list", json!({}));
    let stats = command(&engine, "finding.stats", json!({}));
    let status = command(&engine, "pipeline.status", json!({}));
    assert_ne!(list["coverage"]["risk"], "current");
    assert_ne!(stats["coverage"]["risk"], "current");
    assert_eq!(status["caught_up"], false);
    assert!(risk_row(&engine)["pending"].as_u64().unwrap_or(0) > 0);
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("partial.json");
    command(
        &engine,
        "finding.export",
        json!({"out":out,"format":"json","rows":"finding","without_values":true}),
    );
    assert!(std::fs::read(&out).unwrap().len() > 2);
}

#[test]
fn grf_008_split_rechecks_rules_between_segments() {
    let (_env, engine, session, docs) = fixture();
    crate::modules::rsk::run::with_test_evidence_segment_limit(usize::MAX, || {
        command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    });
    enqueue_again(&session, &docs);
    let other_engine = _env.engine();
    let other = other_engine.runtime().unwrap();
    let other_session =
        project::open_session_for_read(&other.project_env(), &other.default_project_id).unwrap();
    let result = crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
        crate::modules::rsk::run::with_test_segment_action(
            move || super::change_risk_dictionary(&other_session),
            || command(&engine, "finding.run", json!({"all":true})),
        )
    });
    assert_eq!(result["yielded"], true, "第二段核对变化后应让行：{result}");
}
