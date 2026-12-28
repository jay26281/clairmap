use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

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

fn comparable_snapshot(session: &project::ProjectSession) -> Value {
    fn normalize(value: &mut Value) {
        match value {
            Value::Object(object) => {
                for (key, value) in object.iter_mut() {
                    if key == "wall_ms" {
                        *value = Value::from(0);
                    } else {
                        normalize(value);
                    }
                }
            }
            Value::Array(array) => {
                for value in array.iter_mut() {
                    normalize(value);
                }
                array.sort_by_key(|value| value.to_string());
            }
            Value::String(text) => {
                let prefixes = ["fnd_", "ent_", "doc_", "men_", "blk_", "rel_"];
                if let Ok(mut nested) = serde_json::from_str::<Value>(text) {
                    normalize(&mut nested);
                    *text = nested.to_string();
                } else {
                    for prefix in prefixes {
                        while let Some(start) = text.find(prefix) {
                            let end = start + prefix.len() + 32;
                            if end > text.len() {
                                break;
                            }
                            text.replace_range(start..end, "<id>");
                        }
                    }
                    if text.len() == 36 && text.matches('-').count() == 4 {
                        *text = "<id>".into();
                    }
                }
            }
            _ => {}
        }
    }
    let mut value = snapshot(session);
    normalize(&mut value);
    value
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
fn grf_008_split_pipeline_run_finishes_segments_after_budget() {
    let (_env, engine, session, _docs) = fixture();
    let _new_docs = (9..=16)
        .map(|n| super::stage_risk_document(&engine, &session, n))
        .collect::<Vec<_>>();
    let result = crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
        crate::modules::rsk::run::with_test_pipeline_attempts(1, || {
            command(&engine, "pipeline.run", json!({"segment":["risk"]}))
        })
    });
    assert_eq!(
        result["segments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|segment| segment["segment"] == "risk")
            .unwrap()["remaining"],
        0,
        "写入开始后应完成这一批的所有分段：{result}"
    );
    assert_eq!(risk_row(&engine)["pending"], 0);
}

#[test]
fn grf_008_split_pipeline_resumes_after_each_segment_without_difference() {
    let (_expected_env, expected_engine, expected_session, _docs) = fixture();
    for n in 9..=9 {
        super::stage_risk_document(&expected_engine, &expected_session, n);
    }
    let segments_finished = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&segments_finished);
    crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
        crate::modules::rsk::run::with_test_segment_action(
            move || {
                counter.fetch_add(1, Ordering::Relaxed);
            },
            || {
                crate::modules::rsk::run::with_test_pipeline_attempts(32, || {
                    command(
                        &expected_engine,
                        "pipeline.run",
                        json!({"segment":["risk"]}),
                    )
                });
            },
        )
    });
    let expected = comparable_snapshot(&expected_session);

    let (_actual_env, actual_engine, actual_session, _docs) = fixture();
    for n in 9..=9 {
        super::stage_risk_document(&actual_engine, &actual_session, n);
    }
    let mut runs = 0;
    let observed_segments = Arc::new(AtomicUsize::new(0));
    let observed_segments_for_hook = Arc::clone(&observed_segments);
    crate::modules::rsk::run::with_test_segment_count(
        move |count| {
            observed_segments_for_hook.fetch_max(count, Ordering::Relaxed);
        },
        || {
            while risk_row(&actual_engine)["pending"].as_u64().unwrap_or(0) > 0 {
                runs += 1;
                let run = || {
                    crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
                        crate::modules::rsk::run::with_test_pipeline_attempts(1, || {
                            command(&actual_engine, "pipeline.run", json!({"segment":["risk"]}))
                        })
                    })
                };
                if runs == 1 {
                    crate::modules::rsk::run::with_test_segment_stop_after(1, run);
                } else {
                    run();
                }
            }
        },
    );
    let observed_segments = observed_segments.load(Ordering::Relaxed);
    assert!(
        runs <= observed_segments + 2,
        "分段续算次数过多：{runs}/{observed_segments}"
    );
    let actual = comparable_snapshot(&actual_session);
    assert_eq!(actual, expected, "逐段续算必须逐条相同");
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

fn finding_hlc(session: &project::ProjectSession, id: &str) -> i64 {
    session
        .db
        .read(|view| {
            view.query_i64(
                "SELECT coalesce(updated_hlc,0) FROM rsk_finding WHERE id=?1",
                &[id.into()],
            )
        })
        .unwrap()
}

fn assert_split_disposition_action(action: &str, reason: Option<&str>, until: Option<&str>) {
    let (_env, engine, session, docs) = fixture();
    crate::modules::rsk::run::with_test_evidence_segment_limit(usize::MAX, || {
        command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    });
    enqueue_again(&session, &docs);
    let ids: Vec<_> = snapshot(&session)["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item[0].as_str().unwrap().to_owned())
        .collect();
    assert!(!ids.is_empty());
    let before: BTreeMap<_, _> = ids
        .iter()
        .map(|id| (id.clone(), finding_hlc(&session, id)))
        .collect();
    crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
        crate::modules::rsk::run::with_test_segment_stop_after(1, || {
            command(&engine, "finding.run", json!({"all":true}));
        })
    });
    let written = ids
        .iter()
        .find(|id| finding_hlc(&session, id) != before[*id])
        .cloned()
        .unwrap_or_else(|| ids[0].clone());
    let unwritten = ids
        .iter()
        .find(|id| finding_hlc(&session, id) == before[*id])
        .cloned()
        .unwrap_or_else(|| ids[ids.len() - 1].clone());
    let mut args = json!({
        "id":[written, unwritten],
        "as":action,
        "note":"段间处置备注",
    });
    if let Some(reason) = reason {
        args["reason"] = reason.into();
    }
    if let Some(until) = until {
        args["until"] = until.into();
    }
    command(&engine, "finding.decide", args);
    let expected: Vec<_> = [written.clone(), unwritten.clone()]
        .into_iter()
        .map(|id| {
            let shown = command(&engine, "finding.show", json!({"id":id}));
            (
                shown["decisions"].clone(),
                shown["finding"]["disposition"].clone(),
            )
        })
        .collect();
    crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
        command(&engine, "finding.run", json!({"all":true}));
    });
    for (id, (decisions, disposition)) in [written, unwritten].into_iter().zip(expected) {
        let shown = command(&engine, "finding.show", json!({"id":id}));
        assert_eq!(shown["decisions"], decisions, "处置历史必须保留");
        assert_eq!(
            shown["finding"]["disposition"], disposition,
            "处置字段必须保留"
        );
        assert_eq!(shown["finding"]["state"], action, "状态不得变成复现");
    }
}

#[test]
fn grf_008_split_confirmed_disposition_preserves_fields() {
    assert_split_disposition_action("confirmed", None, None);
}

#[test]
fn grf_008_split_false_positive_disposition_preserves_fields() {
    assert_split_disposition_action("false_positive", Some("not_secret"), None);
}

#[test]
fn grf_008_split_fixed_disposition_preserves_fields() {
    assert_split_disposition_action("fixed", Some("access_restricted"), None);
}

#[test]
fn grf_008_split_accepted_disposition_preserves_fields() {
    assert_split_disposition_action("accepted", Some("business_need"), Some("2027-12-31"));
}

#[test]
fn grf_008_split_releases_lock_for_waiter_between_segments() {
    let (env, engine, session, _docs) = fixture();
    for n in 9..=16 {
        super::stage_risk_document(&engine, &session, n);
    }
    let other_engine = env.engine();
    let other_runtime = other_engine.runtime().unwrap();
    let other_session = project::open_session_for_read(
        &other_runtime.project_env(),
        &other_runtime.default_project_id,
    )
    .unwrap();
    let (released, wait) = std::sync::mpsc::channel();
    let acquired = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let acquired_by_waiter = std::sync::Arc::clone(&acquired);
    let waiter = std::thread::spawn(move || {
        wait.recv().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        other_session
            .db
            .write(
                OpSpec::new(AuditAction::RiskAnalyze, other_session.via).target(&other_session.id),
                |_tx| Ok::<_, SqlError>(()),
            )
            .unwrap();
        acquired_by_waiter.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let segment_number = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let segment_number_for_hook = std::sync::Arc::clone(&segment_number);
    let acquired_for_hook = std::sync::Arc::clone(&acquired);
    crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
        crate::modules::rsk::run::with_test_segment_begin(
            move || {
                if segment_number_for_hook.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 1 {
                    assert!(acquired_for_hook.load(std::sync::atomic::Ordering::Relaxed));
                }
            },
            || {
                crate::modules::rsk::run::with_test_segment_released(
                    move || {
                        let _ = released.send(());
                    },
                    || command(&engine, "finding.run", json!({"all":true})),
                )
            },
        )
    });
    waiter.join().unwrap();
    assert!(acquired.load(std::sync::atomic::Ordering::Relaxed));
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
    let export = command(
        &engine,
        "finding.export",
        json!({"out":out,"format":"json","rows":"finding","without_values":true}),
    );
    assert_ne!(export["risk"], "current");
    assert!(export["unfinished"].as_u64().unwrap_or(0) > 0);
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
