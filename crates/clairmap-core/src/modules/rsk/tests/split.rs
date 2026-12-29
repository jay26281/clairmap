use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use serde_json::{Value, json};

use super::{command, queue_risk_document, reparse::World, risk_row};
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
            let subjects = view.query_all(
                "SELECT finding_id,entity_id,role,client_asset,deleted
                 FROM rsk_finding_subject ORDER BY finding_id,entity_id,role",
                &[],
                |row| {
                    Ok(json!([
                        row.get_text(0)?,
                        row.get_text(1)?,
                        row.get_text(2)?,
                        row.get_i64(3)?,
                        row.get_i64(4)?,
                    ]))
                },
            )?;
            let profiles = view.query_all(
                "SELECT document_id,input_revision,counters,exclusions,indexed,pii_summary,rules_fingerprint,
                        published_winners
                 FROM rsk_doc_profile ORDER BY document_id",
                &[],
                |row| {
                    Ok(json!([
                        row.get_text(0)?,
                        row.get_text(1)?,
                        row.get_text(2)?,
                        row.get_text(3)?,
                        row.get_i64(4)?,
                        row.get_opt_text(5)?,
                        row.get_opt_text(6)?,
                        row.get_opt_text(7)?,
                    ]))
                },
            )?;
            let input_scope = view.query_all(
                "SELECT document_id,scope_key FROM rsk_input_scope ORDER BY document_id,scope_key",
                &[],
                |row| Ok(json!([row.get_text(0)?, row.get_text(1)?])),
            )?;
            Ok::<_, SqlError>(json!({
                "findings": findings,
                "bodies": bodies,
                "evidence": evidence,
                "counted": counted,
                "decisions": decisions,
                "subjects": subjects,
                "profiles": profiles,
                "input_scope": input_scope,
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
                    for prefix in ["o:", "e:", "d:", "t:"] {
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
                    if text.len() >= 15 && text.bytes().all(|byte| byte.is_ascii_digit()) {
                        *text = "<hlc>".into();
                    }
                }
            }
            _ => {}
        }
    }
    let mut value = snapshot(session);
    normalize(&mut value);
    for key in [
        "findings",
        "bodies",
        "evidence",
        "counted",
        "decisions",
        "subjects",
        "profiles",
        "input_scope",
    ] {
        if let Some(array) = value[key].as_array_mut() {
            array.sort_by_key(|item| item.to_string());
        }
    }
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
    let written = Arc::new(Mutex::new(Vec::<String>::new()));
    let written_for_hook = Arc::clone(&written);
    crate::modules::rsk::run::with_test_segment_count(
        move |count| {
            observed_segments_for_hook.fetch_max(count, Ordering::Relaxed);
        },
        || {
            crate::modules::rsk::run::with_test_segment_written(
                move |ids| {
                    written_for_hook.lock().unwrap().extend(ids.iter().cloned());
                },
                || {
                    while risk_row(&actual_engine)["pending"].as_u64().unwrap_or(0) > 0 {
                        runs += 1;
                        let run = || {
                            crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
                                crate::modules::rsk::run::with_test_pipeline_attempts(1, || {
                                    command(
                                        &actual_engine,
                                        "pipeline.run",
                                        json!({"segment":["risk"]}),
                                    )
                                })
                            })
                        };
                        crate::modules::rsk::run::with_test_segment_stop_after(1, run);
                    }
                },
            )
        },
    );
    let observed_segments = observed_segments.load(Ordering::Relaxed);
    assert!(
        runs <= observed_segments + 2,
        "分段续算次数过多：{runs}/{observed_segments}"
    );
    let mut write_counts = BTreeMap::<String, usize>::new();
    for id in written.lock().unwrap().iter() {
        *write_counts.entry(id.clone()).or_default() += 1;
    }
    assert!(!write_counts.is_empty(), "至少应有一段真正写入发现");
    assert!(
        write_counts.values().all(|count| *count == 1),
        "续算不应重复写入同一发现：{write_counts:?}"
    );
    let actual = comparable_snapshot(&actual_session);
    assert_eq!(actual, expected, "逐段续算必须逐条相同");
}

#[test]
fn grf_008_split_pipeline_rewrites_middle_segment_when_later_pending_is_newer() {
    let (env, engine, session, docs) = fixture();
    crate::modules::rsk::run::with_test_evidence_segment_limit(usize::MAX, || {
        command(&engine, "finding.run", json!({"all":true}));
    });
    let rows = session
        .db
        .read(|view| {
            view.query_all(
                "SELECT f.id,e.document_id,f.last_seen
                   FROM rsk_finding f
                   JOIN rsk_finding_evidence e ON e.finding_id=f.id
                  WHERE e.deleted=0 AND e.document_id IS NOT NULL
                  ORDER BY f.id,e.document_id",
                &[],
                |row| Ok((row.get_text(0)?, row.get_text(1)?, row.get_i64(2)?)),
            )
        })
        .unwrap();
    let (_target_id, old_doc, target_last_seen) = rows.first().cloned().unwrap();
    let high_doc = rows
        .iter()
        .find(|(id, doc, _)| id != &_target_id && doc != &old_doc)
        .map(|(_, doc, _)| doc.clone())
        .expect("夹具应有第二份资料");
    let late_doc = docs
        .iter()
        .find(|doc| *doc != &old_doc && *doc != &high_doc)
        .cloned()
        .expect("夹具应有可在中段加入的资料");
    session
        .db
        .write(
            OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
            |tx| {
                tx.execute("DELETE FROM rsk_pending", &[])?;
                store::enqueue_plan(tx, &old_doc, "incremental")?;
                store::enqueue_plan(tx, &high_doc, "incremental")?;
                tx.execute(
                    "UPDATE rsk_pending SET queued_hlc=?1 WHERE scope_id=?2",
                    &[(target_last_seen - 1).into(), old_doc.as_str().into()],
                )?;
                tx.execute(
                    "UPDATE rsk_pending SET queued_hlc=?1 WHERE scope_id=?2",
                    &[(target_last_seen + 1).into(), high_doc.as_str().into()],
                )?;
                Ok::<_, SqlError>(())
            },
        )
        .unwrap();
    crate::modules::rsk::run::reset_test_pipeline_checkpoint(&session);
    let queued = session
        .db
        .read(|view| {
            view.query_all(
                "SELECT kind,scope_id,reason,queued_hlc FROM rsk_pending ORDER BY queued_hlc",
                &[],
                |row| {
                    Ok((
                        row.get_text(0)?,
                        row.get_text(1)?,
                        row.get_text(2)?,
                        row.get_i64(3)?,
                    ))
                },
            )
        })
        .unwrap();
    assert_eq!(queued.len(), 2, "待办没有按预期留下：{queued:?}");
    let late_engine = env.engine();
    let late_runtime = late_engine.runtime().unwrap();
    let late_session = project::open_session_for_read(
        &late_runtime.project_env(),
        &late_runtime.default_project_id,
    )
    .unwrap();
    let materialized = Arc::new(Mutex::new(Vec::<String>::new()));
    let materialized_for_hook = Arc::clone(&materialized);
    let segment_count = Arc::new(AtomicUsize::new(0));
    let segment_count_for_hook = Arc::clone(&segment_count);
    let action_called = Arc::new(AtomicUsize::new(0));
    let action_called_for_hook = Arc::clone(&action_called);
    let mut runs = 0;
    let first_run = || {
        crate::modules::rsk::run::with_test_segment_action(
            move || {
                action_called_for_hook.fetch_add(1, Ordering::Relaxed);
                late_session
                    .db
                    .write(
                        OpSpec::new(AuditAction::RiskAnalyze, late_session.via)
                            .target(&late_session.id),
                        |tx| {
                            store::enqueue_plan(tx, &late_doc, "incremental")?;
                            Ok::<_, SqlError>(())
                        },
                    )
                    .unwrap();
            },
            || {
                crate::modules::rsk::run::with_test_segment_count(
                    move |count| {
                        segment_count_for_hook.fetch_max(count, Ordering::Relaxed);
                    },
                    || {
                        crate::modules::rsk::run::with_test_segment_written(
                            {
                                let materialized_for_hook = Arc::clone(&materialized_for_hook);
                                move |ids| {
                                    materialized_for_hook
                                        .lock()
                                        .unwrap()
                                        .extend(ids.iter().cloned());
                                }
                            },
                            || {
                                crate::modules::rsk::run::with_test_evidence_segment_limit(
                                    0,
                                    || {
                                        crate::modules::rsk::run::with_test_segment_stop_after(
                                            1,
                                            || {
                                                crate::modules::rsk::run::with_test_pipeline_attempts(1, || {
                                                    command(
                                                        &engine,
                                                        "pipeline.run",
                                                        json!({"segment":["risk"]}),
                                                    )
                                                })
                                            },
                                        )
                                    },
                                )
                            },
                        )
                    },
                )
            },
        )
    };
    first_run();
    let materialized_for_resume = Arc::clone(&materialized);
    crate::modules::rsk::run::with_test_segment_written(
        move |ids| {
            materialized_for_resume
                .lock()
                .unwrap()
                .extend(ids.iter().cloned());
        },
        || {
            while risk_row(&engine)["pending"].as_u64().unwrap_or(0) > 0 {
                runs += 1;
                crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
                    crate::modules::rsk::run::with_test_segment_stop_after(1, || {
                        crate::modules::rsk::run::with_test_pipeline_attempts(1, || {
                            command(&engine, "pipeline.run", json!({"segment":["risk"]}))
                        })
                    })
                });
                assert!(runs < 128, "混合待办续算没有收敛");
            }
        },
    );
    let mut counts = BTreeMap::<String, usize>::new();
    for id in materialized.lock().unwrap().iter() {
        *counts.entry(id.clone()).or_default() += 1;
    }
    assert!(
        counts.values().any(|count| *count > 1),
        "后来加入的较晚待办应使中间段发现重写：segments={}, actions={}, counts={counts:?}",
        segment_count.load(Ordering::Relaxed),
        action_called.load(Ordering::Relaxed)
    );
    assert!(segment_count.load(Ordering::Relaxed) >= 2);
    assert!(action_called.load(Ordering::Relaxed) >= 1);
}

#[test]
fn grf_008_split_pipeline_writes_existing_retired_and_disposed_findings_once() {
    let (_env, engine, session, docs) = fixture();
    crate::modules::rsk::run::with_test_evidence_segment_limit(usize::MAX, || {
        command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    });
    let baseline: Vec<_> = snapshot(&session)["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item[0].as_str().unwrap().to_owned())
        .collect();
    assert!(baseline.len() >= 3, "夹具应有早就存在的发现");
    let (retired_id, _) = session
        .db
        .read(|view| {
            view.query_opt(
                "SELECT finding_id,reference_key FROM rsk_finding_evidence
                 GROUP BY finding_id HAVING count(*)>=2 LIMIT 1",
                &[],
                |row| Ok((row.get_text(0)?, row.get_text(1)?)),
            )
        })
        .unwrap()
        .expect("夹具应有可保留旧证据历史的发现");
    for id in &baseline {
        session
            .db
            .tamper_for_tests(&format!(
                "INSERT INTO rsk_finding_evidence(
                    finding_id,reference_key,document_id,payload,last_seen,created_by,created_hlc,deleted,absent
                 )
                 SELECT finding_id,'retired:'||finding_id,document_id,payload,last_seen,created_by,created_hlc,1,absent
                   FROM rsk_finding_evidence
                  WHERE finding_id='{}' AND deleted=0 LIMIT 1",
                id
            ))
            .unwrap();
    }
    let disposed_id = baseline
        .iter()
        .find(|id| **id != retired_id)
        .unwrap()
        .clone();
    command(
        &engine,
        "finding.decide",
        json!({"id":[disposed_id],"as":"fixed","reason":"access_restricted"}),
    );
    let new_doc = super::stage_risk_document(&engine, &session, 9);
    session
        .db
        .write(
            OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
            |tx| {
                tx.execute("DELETE FROM rsk_pending", &[])?;
                for doc in docs.iter().chain(std::iter::once(&new_doc)) {
                    store::enqueue_plan(tx, doc, "incremental")?;
                }
                Ok::<_, SqlError>(())
            },
        )
        .unwrap();
    crate::modules::rsk::run::reset_test_pipeline_checkpoint(&session);
    let materialized = Arc::new(Mutex::new(Vec::<String>::new()));
    let materialized_for_hook = Arc::clone(&materialized);
    crate::modules::rsk::run::with_test_segment_written(
        move |ids| {
            materialized_for_hook
                .lock()
                .unwrap()
                .extend(ids.iter().cloned());
        },
        || {
            let mut runs = 0;
            while risk_row(&engine)["pending"].as_u64().unwrap_or(0) > 0 {
                runs += 1;
                crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
                    crate::modules::rsk::run::with_test_segment_stop_after(1, || {
                        crate::modules::rsk::run::with_test_pipeline_attempts(1, || {
                            command(&engine, "pipeline.run", json!({"segment":["risk"]}))
                        })
                    })
                });
                assert!(runs < 128, "含旧发现的分段续算没有收敛");
            }
        },
    );
    let mut counts = BTreeMap::<String, usize>::new();
    for id in materialized.lock().unwrap().iter() {
        *counts.entry(id.clone()).or_default() += 1;
    }
    let new_ids: Vec<_> = command(&engine, "finding.list", json!({"doc":new_doc}))["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["id"].as_str())
        .map(str::to_owned)
        .collect();
    for id in baseline.iter().chain(new_ids.iter()) {
        assert_eq!(
            counts.get(id).copied(),
            Some(1),
            "既有和新发现都应恰好写一次：id={id}, counts={counts:?}"
        );
    }
    assert!(!new_ids.is_empty(), "新资料应产生风险发现");
    let shown = command(&engine, "finding.show", json!({"id":disposed_id}));
    assert_eq!(shown["finding"]["state"], "fixed");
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
fn grf_008_split_private_key_alias_survives_resume_and_full_recheck() {
    let w = World::new();
    let bodies: Vec<_> = (1..=3).map(private_key_variant).collect();
    let first_generation: Vec<_> = bodies.iter().map(String::as_str).collect();
    let doc = w.add("分段续算的私钥资料");
    w.parse(&doc, 1, &first_generation);
    w.settle();
    let items = command(&w.engine, "finding.list", json!({"doc":doc,"limit":10}))["items"]
        .as_array()
        .unwrap()
        .clone();
    let private_keys: Vec<_> = items
        .iter()
        .filter_map(|item| {
            let id = item["id"].as_str().unwrap().to_owned();
            let subkind = w.show(&id)["finding"]["subkind"]
                .as_str()
                .unwrap()
                .to_owned();
            (subkind == "private_key").then_some(id)
        })
        .collect();
    assert_eq!(private_keys.len(), 3, "应有三把不同的私钥发现");
    for id in &private_keys {
        w.fix(id);
    }
    let before: BTreeMap<_, _> = private_keys
        .iter()
        .map(|id| {
            let finding = w.show(id)["finding"].clone();
            (
                id.clone(),
                (
                    finding["decisions"].clone(),
                    finding["first_seen"].clone(),
                    finding["evidence_count"].clone(),
                ),
            )
        })
        .collect();

    let second_generation: Vec<_> = std::iter::once("前置段")
        .chain(first_generation.iter().copied())
        .collect();
    w.parse(&doc, 2, &second_generation);
    w.publish();
    crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
        crate::modules::rsk::run::with_test_segment_stop_after(1, || {
            command(&w.engine, "finding.run", json!({"all":true}));
        })
    });
    assert!(
        risk_row(&w.engine)["pending"].as_u64().unwrap_or(0) > 0,
        "第一段完成后应留下续算待办"
    );
    crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
        command(&w.engine, "finding.run", json!({"all":true}));
    });

    for id in &private_keys {
        let after = w.show(id)["finding"].clone();
        let (history, first_seen, evidence_count) = &before[id];
        assert_eq!(after["state"], "fixed", "续算接回后处置状态应保留");
        assert_eq!(after["decisions"], *history, "续算接回后处置历史应保留");
        assert_eq!(after["first_seen"], *first_seen, "首次出现时间应保留");
        assert_eq!(after["evidence_count"], *evidence_count, "证据数应保留");
    }
    let rerun = command(&w.engine, "finding.run", json!({"all":true}));
    assert_eq!(
        rerun["findings_changed"], 0,
        "接回后再次全量重算不应改变发现"
    );
    for id in &private_keys {
        let shown = w.show(id)["finding"].clone();
        let (history, first_seen, _) = &before[id];
        assert_eq!(shown["state"], "fixed");
        assert_eq!(shown["decisions"], *history);
        assert_eq!(shown["first_seen"], *first_seen);
    }
    let listed_ids: BTreeSet<_> = command(&w.engine, "finding.list", json!({"doc":doc,"limit":10}))
        ["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| {
            let id = item["id"].as_str()?.to_owned();
            (w.show(&id)["finding"]["subkind"] == "private_key").then_some(id)
        })
        .collect();
    assert_eq!(listed_ids.len(), 3, "续算后私钥发现应仍恰好三条");
    let shown_ids: BTreeSet<_> = private_keys
        .iter()
        .map(|id| {
            let shown = w.show(id)["finding"].clone();
            assert_eq!(shown["state"], "fixed");
            shown["id"].as_str().unwrap().to_owned()
        })
        .collect();
    println!("show_old_ids={shown_ids:?} list_ids={listed_ids:?}");
    assert_eq!(
        shown_ids, listed_ids,
        "三个旧编号应一一对应列表中的三条发现"
    );
}

fn private_key_variant(n: usize) -> String {
    format!(
        "-----BEGIN RSA PRIVATE KEY-----\nMIIBOgIBAAJBAKj34GkxFhD90vcNLYLInFEX6Ppy1tPf9Cnzj4p4WGeKLs1Pt{n:08x}\n-----END RSA PRIVATE KEY-----\npassphrase=Synthetic-{n}-u73!"
    )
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

fn finding_last_seen(session: &project::ProjectSession, id: &str) -> i64 {
    session
        .db
        .read(|view| {
            view.query_i64(
                "SELECT last_seen FROM rsk_finding WHERE id=?1",
                &[id.into()],
            )
        })
        .unwrap()
}

fn finding_evidence_last_seen(session: &project::ProjectSession, id: &str) -> i64 {
    session
        .db
        .read(|view| {
            view.query_i64(
                "SELECT coalesce(max(last_seen),0) FROM rsk_finding_evidence
                 WHERE finding_id=?1 AND deleted=0",
                &[id.into()],
            )
        })
        .unwrap()
}

fn persisted_shortcut_draft(
    session: &project::ProjectSession,
) -> clairmap_rules::risk::FindingDraft {
    let mut finding = super::draft();
    finding.id = "fnd_f0000000000000000000000000000010".into();
    finding.evidence.push(super::evidence("doc_001"));
    finding.documents.insert("doc_001".into());
    finding.evidence_count = 1;
    finding.document_count = 1;
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            store::persist(tx, &finding, "test-fingerprint")
        })
        .unwrap();
    finding
}

#[test]
fn grf_008_split_disposition_on_unwritten_finding_is_preserved_and_seen() {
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
    let before: BTreeMap<_, _> = ids
        .iter()
        .map(|id| (id.clone(), finding_last_seen(&session, id)))
        .collect();
    crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
        crate::modules::rsk::run::with_test_segment_stop_after(1, || {
            command(&engine, "finding.run", json!({"all":true}));
        })
    });
    let unwritten = ids
        .iter()
        .find(|id| finding_last_seen(&session, id) == before[*id])
        .expect("第一段后应有尚未写入的发现")
        .clone();
    let evidence_before = finding_evidence_last_seen(&session, &unwritten);
    command(
        &engine,
        "finding.decide",
        json!({"id":[unwritten],"as":"fixed","reason":"access_restricted","note":"段间处置"}),
    );
    let decisions = command(&engine, "finding.show", json!({"id":unwritten}))["decisions"].clone();
    crate::modules::rsk::run::with_test_evidence_segment_limit(0, || {
        command(&engine, "finding.run", json!({"all":true}));
    });
    let shown = command(&engine, "finding.show", json!({"id":unwritten}));
    assert!(finding_last_seen(&session, &unwritten) > before[&unwritten]);
    assert!(finding_evidence_last_seen(&session, &unwritten) > evidence_before);
    assert_eq!(shown["decisions"], decisions);
    assert_eq!(shown["finding"]["state"], "fixed");
}

#[test]
fn grf_008_split_old_alias_blocks_unchanged_shortcut() {
    let env = Env::new();
    let runtime = env.engine().runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let mut finding = persisted_shortcut_draft(&session);
    finding
        .aliases
        .push("fnd_f0000000000000000000000000000011".into());
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            store::persist(tx, &finding, "test-fingerprint")
        })
        .unwrap();
    finding.aliases.clear();
    let encoded = store::encode_drafts(&[&finding]).unwrap();
    let unchanged = session
        .db
        .read(|view| store::unchanged_ids(view, &[&finding], &encoded, "test-fingerprint", 0))
        .unwrap();
    assert!(!unchanged.contains(&finding.id));
}

#[test]
fn grf_008_split_mixed_pending_timestamps_use_latest_gate() {
    let env = Env::new();
    let runtime = env.engine().runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let finding = persisted_shortcut_draft(&session);
    let encoded = store::encode_drafts(&[&finding]).unwrap();
    let last_seen = finding_last_seen(&session, &finding.id);
    let old_batch = session
        .db
        .read(|view| {
            store::unchanged_ids(
                view,
                &[&finding],
                &encoded,
                "test-fingerprint",
                last_seen - 1,
            )
        })
        .unwrap();
    assert!(old_batch.contains(&finding.id));
    let mixed_batch = session
        .db
        .read(|view| {
            store::unchanged_ids(
                view,
                &[&finding],
                &encoded,
                "test-fingerprint",
                last_seen + 1,
            )
        })
        .unwrap();
    assert!(!mixed_batch.contains(&finding.id));
}

#[test]
fn grf_008_split_changed_content_is_not_skipped() {
    let env = Env::new();
    let runtime = env.engine().runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let mut finding = persisted_shortcut_draft(&session);
    finding.title.push_str(" changed");
    let encoded = store::encode_drafts(&[&finding]).unwrap();
    let unchanged = session
        .db
        .read(|view| store::unchanged_ids(view, &[&finding], &encoded, "test-fingerprint", 0))
        .unwrap();
    assert!(!unchanged.contains(&finding.id));
}

#[test]
fn grf_008_split_retired_evidence_is_ignored_by_unchanged_shortcut() {
    let env = Env::new();
    let runtime = env.engine().runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let mut finding = persisted_shortcut_draft(&session);
    finding.evidence.push(super::evidence("doc_002"));
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            store::persist(tx, &finding, "test-fingerprint")
        })
        .unwrap();
    let retired_key = session
        .db
        .read(|view| {
            view.query_text(
                "SELECT reference_key FROM rsk_finding_evidence WHERE finding_id=?1 ORDER BY reference_key DESC LIMIT 1",
                &[finding.id.as_str().into()],
            )
        })
        .unwrap();
    session
        .db
        .tamper_for_tests(&format!(
            "UPDATE rsk_finding_evidence SET deleted=1 WHERE finding_id='{}' AND reference_key='{}'",
            finding.id, retired_key
        ))
        .unwrap();
    finding.evidence.pop();
    let encoded = store::encode_drafts(&[&finding]).unwrap();
    let unchanged = session
        .db
        .read(|view| store::unchanged_ids(view, &[&finding], &encoded, "test-fingerprint", 0))
        .unwrap();
    assert!(unchanged.contains(&finding.id));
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
                |_tx| {
                    acquired_by_waiter.store(true, std::sync::atomic::Ordering::Relaxed);
                    Ok::<_, SqlError>(())
                },
            )
            .unwrap();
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
