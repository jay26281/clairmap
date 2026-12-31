mod bench;
mod counted;
mod reparse;
mod rules_changed;
mod split;
mod unfinished;
mod unread;

use reparse::World;

use clairmap_contracts::{
    audit::AuditAction, cli::ErrorCode, common::Severity, extract_cmd::ConfidenceBand, finding::*,
};
use clairmap_rules::risk::FindingDraft;
use serde_json::json;

use super::*;
use crate::{
    infra::{db::OpSpec, ids::HmacIds},
    modules::{graph, project},
    runtime::test_support::Env,
};

fn draft() -> FindingDraft {
    FindingDraft {
        id: "fnd_f0000000000000000000000000000000".into(),
        aliases: Vec::new(),
        alias_anchors: Default::default(),
        canonical_entity: None,
        anchor: FindingAnchor {
            kind: AnchorKind::Project,
            key: "pii".into(),
        },
        finding_type: FindingType::BulkPiiExposure,
        subkind: "low".into(),
        rule: "clairmap.risk/bulk-pii-exposure".into(),
        severity: SeverityDetails {
            base: Severity::Low,
            level: Severity::Low,
            factors: Vec::new(),
        },
        confidence: FindingConfidence {
            version: "finding-confidence-v1".into(),
            prior: 0.9,
            score: 0.9,
            band: ConfidenceBand::High,
            signals: Vec::new(),
        },
        score: RiskScore {
            version: "risk-score-v1".into(),
            score: 2.25,
            severity_weight: 2.5,
            confidence: 0.9,
            importance: 3,
            importance_factor: 1.0,
            importance_source: ImportanceSource::Default,
        },
        title: "大量个人信息暴露".into(),
        remediation: "限制访问".into(),
        impact: Vec::new(),
        evidence: Vec::new(),
        evidence_counts: Vec::new(),
        documents: Default::default(),
        evidence_count: 0,
        document_count: 0,
        impact_count: 0,
        truncated: false,
        model_only: false,
        example_only: false,
    }
}

fn evidence(document: &str) -> FindingEvidence {
    FindingEvidence {
        role: EvidenceRole::Location,
        reference: EvidenceRef::Document {
            document_id: document.into(),
        },
        hidden: None,
        block_kind: None,
        subkind: None,
        source: None,
        origin: None,
        band: None,
        first_seen: None,
        retired: false,
        unavailable: false,
        unplaced: false,
    }
}

pub(super) fn cursor_findings(session: &project::ProjectSession) -> Vec<String> {
    let ids: Vec<_> = (0..33).rev().map(|i| format!("fnd_{i:032x}")).collect();
    session
        .db
        .write(
            OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
            |tx| {
                for (index, id) in ids.iter().enumerate() {
                    let mut finding = draft();
                    finding.id.clone_from(id);
                    finding.severity.level = Severity::Critical;
                    finding.score.score = if index < 17 { 9.6 } else { 9.4 };
                    store::persist(tx, &finding, "test")?;
                }
                Ok::<_, Error>(())
            },
        )
        .unwrap();
    ids
}

#[test]
fn grf_002_finding_list_cursor_score_round_trips_by_bits() {
    for tenths in 0..=100 {
        let score = tenths as f32 / 10.0;
        let cursor = store::Boundary {
            severity: Severity::Critical as i64,
            score_bits: score.to_bits(),
            last: 0,
            id: "fnd_00000000000000000000000000000000".into(),
        };
        let encoded = store::encode(&cursor).unwrap();
        let json: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(
            json["score_bits"].as_u64(),
            Some(u64::from(score.to_bits()))
        );
        let decoded: store::Boundary = store::decode(&encoded).unwrap();
        assert_eq!(
            f32::from_bits(decoded.score_bits).to_bits(),
            score.to_bits()
        );
    }
}

#[test]
fn grf_002_finding_list_rejects_legacy_cursor_with_restart_message() {
    use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine as _};

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let ids = HmacIds::new(session.keys.id_key());
    let scope = store::encode(&("finding.list", Filter::default(), FindingSort::Severity)).unwrap();
    let mut body = store::encode(&json!({
        "severity": Severity::Critical as i64,
        "score": f64::from(9.4_f32),
        "last": 0,
        "id": "fnd_00000000000000000000000000000000"
    }))
    .unwrap()
    .into_bytes();
    let tag = ids
        .labelled(
            "finding",
            &[b"cursor-v1", session.id.as_bytes(), scope.as_bytes(), &body],
        )
        .unwrap();
    body.extend(tag);
    let cursor = BASE64_URL_SAFE_NO_PAD.encode(body);
    let error = engine
        .run_command("finding.list", json!({ "cursor": cursor }))
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Usage);
    assert!(error.message.contains("从第一页重新翻"));
}

#[test]
fn grf_002_finding_list_rejects_a_cursor_that_does_not_advance() {
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    cursor_findings(&session);
    let first = engine
        .run_command("finding.list", json!({ "limit": 1 }))
        .unwrap();
    let cursor = first.data["next_cursor"].as_str().expect("列表有下一页");
    // 只降低 SQL 排序分数，让下一页选回原边界，JSON 负载仍会生成同一个游标。
    session
        .db
        .tamper_for_tests("UPDATE rsk_finding SET score=9.5 WHERE score>9.5")
        .unwrap();
    let error = engine
        .run_command("finding.list", json!({ "limit": 1, "cursor": cursor }))
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Internal);
    assert_eq!(error.message, "风险发现列表翻页未前进，请从第一页重新翻");
}

fn params(
    id: &str,
    action: FindingDecisionAction,
    reason: Option<DispositionReason>,
) -> FindingDecideParams {
    FindingDecideParams {
        project: None,
        id: vec![id.into()],
        action,
        note: None,
        reason,
        until: None,
    }
}

#[test]
fn grf_007_acceptance_expires_when_the_local_date_advances() {
    #[cfg(unix)]
    {
        const CHILD: &str = "CLAIRMAP_TEST_ACCEPTANCE_LOCAL_DAY";
        if std::env::var_os(CHILD).is_none() {
            // 子进程单独设置东八区，避免并行测试共享的时区被修改。
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "modules::rsk::tests::grf_007_acceptance_expires_when_the_local_date_advances",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .env("TZ", "CST-8")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
            return;
        }
    }

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let mut finding = draft();
    finding.evidence.push(evidence("doc_001"));
    let until = "2026-12-18";
    let spec = || OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id);
    session
        .db
        .write(spec(), |tx| {
            store::persist(tx, &finding, "test")?;
            let latest = FindingDecisionHistory {
                operation_id: "operation".into(),
                client_id: runtime.client.client_id().into(),
                time: decision::time(tx.hlc_packed())?,
                payload: FindingDecisionPayload::SetDisposition {
                    finding_id: finding.id.clone(),
                    disposition: Disposition::Accepted,
                    reason: Some(DispositionReason::BusinessNeed),
                    note: None,
                    until: Some(until.into()),
                },
            };
            // 东八区 12 月 19 日零点对应 UTC 12 月 18 日 16:00。
            #[cfg(unix)]
            let midnight = 1_797_609_600;
            #[cfg(not(unix))]
            let midnight = u64::try_from(
                tx.query_view()
                    .query_i64("SELECT unixepoch('2026-12-19 00:00:00','utc')", &[])?,
            )
            .unwrap();
            let cases = [
                (midnight - 1, until, FindingState::Accepted),
                (midnight, "2026-12-19", FindingState::New),
            ];

            for materialized in [false, true] {
                if materialized {
                    store::initialize_totals(tx)?;
                }
                // 旧版可能已经按 UTC 把这条接受风险的派生状态置为 new。
                for projected in [FindingState::Accepted, FindingState::New] {
                    store::set_display(tx, &finding.id, projected, Some(until))?;
                    let view = tx.query_view();
                    for (unix_seconds, expected_date, state) in cases {
                        let today = decision::local_date(&view, unix_seconds * 1_000)?;
                        assert_eq!(today, expected_date);
                        let display =
                            decision::display(&view, &finding.id, true, Some(&latest), &today)?;
                        assert_eq!(display.state, state, "期限当日最后一秒仍应接受风险");
                        assert_eq!(display.expired, state == FindingState::New);

                        let filter = Filter {
                            state: vec![state],
                            ..Filter::default()
                        };
                        let items =
                            store::page(&view, &filter, &today, FindingSort::Severity, None, 1)?;
                        assert_eq!(items.len(), 1, "列表筛选须与详情使用同一到期边界");
                        let counts = store::counts(&view, &Filter::default(), &today)?;
                        assert_eq!(counts.len(), 1);
                        assert_eq!(counts[0].state, state, "统计须与详情使用同一到期边界");
                        assert_eq!(counts[0].count, 1);
                    }
                }
            }
            Ok::<_, Error>(())
        })
        .unwrap();
}

#[test]
fn grf_007_acceptance_rejects_past_until_and_accepts_today() {
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let mut finding = draft();
    finding.evidence.push(evidence("doc_001"));
    session
        .db
        .write(
            OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
            |tx| store::persist(tx, &finding, "test"),
        )
        .unwrap();

    let mut request = serde_json::json!({
        "id": [finding.id], "as": "accepted", "reason": "business_need", "until": "2000-01-01"
    });
    let rejected = engine.run_command("finding.decide", request.clone());
    assert_eq!(
        rejected.err().map(|error| error.code),
        Some(clairmap_contracts::cli::ErrorCode::Usage),
        "过去的接受风险期限应返回用法错误"
    );
    let unix_seconds = 1_797_609_599_i64;
    let today = session
        .db
        .read(|view| {
            view.query_text(
                "SELECT date(?1,'unixepoch','localtime')",
                &[unix_seconds.into()],
            )
        })
        .unwrap();
    request["until"] = today.into();
    let accepted = decision::decide_with_clock(
        &session,
        &runtime.client,
        serde_json::from_value(request).unwrap(),
        || u64::try_from(unix_seconds).unwrap() * 1_000,
    )
    .unwrap();
    assert_eq!(accepted.items[0].state, FindingState::Accepted);
    let show = engine
        .run_command("finding.show", serde_json::json!({"id": finding.id}))
        .unwrap();
    assert_eq!(show.data["decisions"].as_array().unwrap().len(), 1);
}

#[test]
fn grf_007_signed_disposition_survives_recalculation_and_merge_and_detects_tampering() {
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let spec = || OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id);
    let mut finding = draft();
    finding.evidence.push(evidence("doc_001"));
    session
        .db
        .write(spec(), |tx| store::persist(tx, &finding, "old"))
        .unwrap();
    decide(
        &session,
        &runtime.client,
        params(
            &finding.id,
            FindingDecisionAction::Fixed,
            Some(DispositionReason::Rotated),
        ),
    )
    .unwrap();
    session
        .db
        .write(spec(), |tx| {
            store::persist(tx, &finding, "new")?;
            assert_eq!(
                decision::refresh(tx, &session.id, &finding.id, &runtime.client)?,
                FindingState::Fixed
            );
            Ok::<_, Error>(())
        })
        .unwrap();

    let old = std::mem::replace(
        &mut finding.id,
        "fnd_00000000000000000000000000000000".into(),
    );
    finding.aliases.push(old.clone());
    session
        .db
        .write(spec(), |tx| {
            store::persist(tx, &finding, "new")?;
            assert_eq!(
                decision::refresh(tx, &session.id, &finding.id, &runtime.client)?,
                FindingState::Fixed
            );
            Ok::<_, Error>(())
        })
        .unwrap();
    finding.evidence.push(evidence("doc_002"));
    session
        .db
        .write(spec(), |tx| {
            store::persist(tx, &finding, "new")?;
            assert_eq!(
                decision::refresh(tx, &session.id, &finding.id, &runtime.client)?,
                FindingState::Recurred
            );
            Ok::<_, Error>(())
        })
        .unwrap();

    let project = &session.id;
    let signer = &runtime.client;
    let count = session
        .db
        .read(|view| {
            Ok(decision::history(view, project, &finding.id, signer)
                .unwrap()
                .len())
        })
        .unwrap();
    assert_eq!(count, 1);
    session
        .db
        .tamper_for_tests(
            "UPDATE rsk_decision SET envelope=json_set(envelope,'$.payload.reason','removed')",
        )
        .unwrap();
    let invalid = session
        .db
        .read(|view| Ok(decision::history(view, project, &finding.id, signer)))
        .unwrap();
    assert!(matches!(invalid, Err(Error::Integrity)));
}

#[test]
fn grf_007_bulk_disposition_preserves_signed_order_and_canonical_ids() {
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let mut finding = draft();
    let alias = "fnd_f0000000000000000000000000000001";
    finding.aliases.push(alias.into());
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            store::persist(tx, &finding, "current")
        })
        .unwrap();

    let mut request = params(alias, FindingDecisionAction::Confirmed, None);
    request.id.resize(128, alias.into());
    request.id.push(finding.id.clone());
    let result = decide(&session, &runtime.client, request).unwrap();
    assert_eq!(result.items.len(), 129);
    assert!(
        result
            .items
            .iter()
            .all(|item| { item.id == finding.id && item.state == FindingState::Confirmed })
    );
    let history = session
        .db
        .read(|view| {
            Ok(decision::history(view, &session.id, &finding.id, &runtime.client).unwrap())
        })
        .unwrap();
    assert_eq!(
        history
            .iter()
            .map(|item| &item.operation_id)
            .collect::<Vec<_>>(),
        result
            .items
            .iter()
            .rev()
            .map(|item| &item.operation_id)
            .collect::<Vec<_>>()
    );
}

#[test]
fn grf_003_indexed_detail_marks_and_stats_preserve_scope_and_expiry() {
    let env = Env::new();
    let runtime = env.engine().runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let mut first = draft();
    first.anchor = FindingAnchor {
        kind: AnchorKind::Document,
        key: "doc_001".into(),
    };
    first.evidence.push(evidence("doc_001"));
    let mut same_anchor = draft();
    same_anchor.id = "fnd_f0000000000000000000000000000001".into();
    same_anchor.anchor = first.anchor.clone();
    same_anchor.evidence.push(evidence("doc_001"));
    let mut other_anchor = draft();
    other_anchor.id = "fnd_f0000000000000000000000000000002".into();
    other_anchor.anchor = FindingAnchor {
        kind: AnchorKind::Document,
        key: "doc_002".into(),
    };
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            for finding in [&first, &same_anchor, &other_anchor] {
                store::persist(tx, finding, "current")?;
            }
            store::set_display(tx, &first.id, FindingState::Accepted, Some("2026-12-15"))?;
            store::set_display(tx, &same_anchor.id, FindingState::FalsePositive, None)?;
            Ok::<_, Error>(())
        })
        .unwrap();
    session
        .db
        .read(|view| {
            let row = store::finding(view, &first.id)?.unwrap();
            let related = store::related(view, &row)?;
            assert_eq!(related.len(), 1);
            assert_eq!(related[0].id, same_anchor.id);
            let days = [("2026-12-14", 1), ("2026-12-15", 1), ("2026-12-16", 2)];
            for (date, new_count) in days {
                let counts = store::counts(view, &Default::default(), date)?;
                assert_eq!(
                    counts
                        .iter()
                        .filter(|r| r.state == FindingState::New)
                        .map(|r| r.count)
                        .sum::<u64>(),
                    new_count,
                );
            }
            assert_eq!(
                store::marks(view, &[first.anchor.key.clone()], true)?,
                [(first.anchor.key.clone(), Severity::Low as i64, 1)],
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn grf_003_legacy_statistics_initialize_and_follow_findings_and_exclusions() {
    let env = Env::new();
    let runtime = env.engine().runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let mut finding = draft();
    let old_id = finding.id.clone();
    let action = || OpSpec::new(AuditAction::RiskAnalyze, session.via);
    session
        .db
        .write(action(), |tx| {
            tx.execute("UPDATE rsk_state SET totals_ready=0", &[])?;
            store::persist(tx, &finding, "current")?;
            tx.execute(
                "INSERT INTO rsk_exclusion_scope VALUES ('e:one','project','','below_threshold',3)",
                &[],
            )?;
            let view = tx.query_view();
            assert_eq!(
                store::counts(&view, &Filter::default(), "2026-12-15")?[0].count,
                1
            );
            assert_eq!(
                store::exclusions(&view, None, None)?[&ExclusionReason::BelowThreshold],
                3
            );
            store::initialize_totals(tx)?;
            store::initialize_totals(tx)?;
            Ok::<_, Error>(())
        })
        .unwrap();

    finding.id = "fnd_f0000000000000000000000000000001".into();
    finding.aliases.push(old_id);
    session
        .db
        .write(action(), |tx| {
            store::persist(tx, &finding, "current")?;
            store::set_display(tx, &finding.id, FindingState::Accepted, Some("2026-12-15"))?;
            tx.execute(
                "DELETE FROM rsk_exclusion_scope WHERE scope_key='e:one'",
                &[],
            )?;
            tx.execute(
                "INSERT INTO rsk_exclusion_scope VALUES ('e:two','project','','below_threshold',2)",
                &[],
            )?;
            let view = tx.query_view();
            for (date, state) in [
                ("2026-12-15", FindingState::Accepted),
                ("2026-12-16", FindingState::New),
            ] {
                let rows = store::counts(&view, &Filter::default(), date)?;
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].count, 1);
                assert_eq!(rows[0].state, state);
            }
            assert_eq!(
                store::exclusions(&view, None, None)?[&ExclusionReason::BelowThreshold],
                2
            );
            store::retire(tx, &finding.id)?;
            let view = tx.query_view();
            assert!(store::counts(&view, &Filter::default(), "2026-12-15")?.is_empty());
            let all = Filter {
                include_gone: true,
                ..Filter::default()
            };
            let rows = store::counts(&view, &all, "2026-12-15")?;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].count, 1);
            assert_eq!(rows[0].state, FindingState::Gone);
            Ok::<_, Error>(())
        })
        .unwrap();
}

#[test]
fn grf_003_grf_008_migration_profiles_and_stale_counts_use_derived_metadata() {
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    session
        .db
        .read(|view| {
            let problems = crate::infra::db::lint_schema(
                view,
                &crate::modules::project_db_modules(session.db.kind()),
            )?;
            assert!(problems.is_empty(), "{problems:?}");
            assert_eq!(store::pending_counts(view)?, (0, 0));
            Ok(())
        })
        .unwrap();
    session
        .db
        .write(
            OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
            |tx| {
                let mut finding = draft();
                finding.evidence.push(evidence("doc_001"));
                assert_eq!(store::persist(tx, &finding, "old")?, (true, false));
                let view = tx.query_view();
                assert_eq!(store::stale(&view, "new")?, 1);
                let score = store::finding(&view, &finding.id)?
                    .unwrap()
                    .payload()?
                    .score;
                assert_eq!(score.score, 2.25);
                assert_eq!(store::stale_documents(&view, "new")?, ["doc_001"]);
                assert_eq!(store::persist(tx, &finding, "new")?, (false, true));
                assert_eq!(store::stale(&tx.query_view(), "new")?, 0);
                Ok::<_, Error>(())
            },
        )
        .unwrap();
}

#[test]
fn grf_008_interrupted_work_keeps_the_explicit_plan_for_resume() {
    use std::sync::{Arc, atomic::AtomicBool};

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    seed_sample(&session).unwrap();
    let interrupted = env
        .engine()
        .with_interrupt(Arc::new(AtomicBool::new(true)))
        .run_command("finding.run", serde_json::json!({"all":true}))
        .unwrap();
    assert_eq!(interrupted.data["interrupted"], true);
    assert_eq!(interrupted.data["pending"], 1);
    let resumed = env
        .engine()
        .run_command("finding.run", serde_json::json!({}))
        .unwrap();
    assert_eq!(resumed.data["caught_up"], true);
    assert_eq!(resumed.data["pending"], 0);
}

#[test]
fn grf_008_rules_changed_still_consumes_changed_documents_without_recalculating_other_findings() {
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let untouched = {
        let mut untouched = draft();
        untouched.anchor = FindingAnchor {
            kind: AnchorKind::Document,
            key: "doc_002".into(),
        };
        untouched.evidence.push(evidence("doc_002"));
        untouched
    };
    let changed = seed_sample(&session).unwrap();
    session
        .db
        .write(
            OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
            |tx| {
                store::persist(tx, &untouched, "old")?;
                store::finish_batch(tx, Some("old"), Some(0), true)?;
                Ok::<_, Error>(())
            },
        )
        .unwrap();

    let incremental = engine
        .run_command("finding.run", serde_json::json!({}))
        .unwrap();
    assert_eq!(incremental.data["documents"], 1);
    session
        .db
        .read(|view| {
            assert!(!store::finding(view, &changed)?.unwrap().active);
            assert!(store::finding(view, &untouched.id)?.unwrap().active);
            assert_eq!(store::state(view)?.fingerprint.as_deref(), Some("old"));
            Ok(())
        })
        .unwrap();

    let stale = engine
        .run_command("finding.run", serde_json::json!({"stale":true}))
        .unwrap();
    assert_eq!(stale.data["findings_gone"], 1);
}

fn command(engine: &crate::Engine, name: &str, args: serde_json::Value) -> serde_json::Value {
    let reply = engine
        .run_command(name, args)
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    assert!(reply.error.is_none(), "{name}");
    reply.data
}

fn risk_row(engine: &crate::Engine) -> serde_json::Value {
    command(engine, "pipeline.status", serde_json::json!({}))["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["segment"] == "risk")
        .unwrap()
        .clone()
}

fn queue_risk_document(
    engine: &crate::Engine,
    session: &project::ProjectSession,
    n: u32,
) -> String {
    use serde_json::json;
    let value_key = if n >= 10 { n % 3 } else { n };
    let body = format!(
        "测试样本·虚拟数据 {n}\nusername=review-{n}\npassword=Synthetic-Review-{value_key}-u73!"
    );
    let note = command(engine, "note.add", json!({"text":body, "no_parse":true}));
    let doc = note["document_id"].as_str().unwrap().to_owned();
    crate::modules::graph::stage_paragraphs(session, &doc, 1, false, &[&body]);
    doc
}

fn stage_risk_document(
    engine: &crate::Engine,
    session: &project::ProjectSession,
    n: u32,
) -> String {
    let doc = queue_risk_document(engine, session, n);
    crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
        command(
            engine,
            "pipeline.run",
            serde_json::json!({"segment":["extract","graph"]}),
        )
    });
    doc
}

#[test]
fn plt_019_grf_008_merged_account_waits_after_parse() {
    assert_merged_account_waits_for_support(false, false);
}

#[test]
fn plt_019_grf_008_merged_account_waits_after_extraction() {
    assert_merged_account_waits_for_support(true, false);
}

#[test]
fn plt_019_grf_008_merged_account_waits_after_publication_failure() {
    assert_merged_account_waits_for_support(true, true);
}

fn assert_merged_account_waits_for_support(extracted: bool, failed: bool) {
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let pipeline = |segments: &[&str]| {
        graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
            command(&engine, "pipeline.run", json!({"segment":segments}))
        })
    };
    let bodies = ["admin", "fictviewer", "fictreviewer"]
        .map(|user| format!("测试样本·虚拟数据\nusername={user}\npassword=Synthetic-Review-u73!"));
    let docs = bodies.each_ref().map(|body| {
        let note = command(&engine, "note.add", json!({"text":body,"no_parse":true}));
        let doc = note["document_id"].as_str().unwrap().to_owned();
        graph::stage_paragraphs(&session, &doc, 1, false, &[body]);
        doc
    });
    pipeline(&["extract", "graph"]);
    let account = |doc: &str| {
        command(&engine, "entity.list", json!({"type":"account","doc":doc}))["items"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    command(
        &engine,
        "entity.merge",
        json!({"a":account(&docs[0]),"b":account(&docs[1])}),
    );
    command(&engine, "finding.run", json!({"all":true}));
    let stored = || {
        session
            .db
            .read(|view| {
                let ids = view.query_all(
                    "SELECT id, active, severity FROM rsk_finding ORDER BY id",
                    &[],
                    |row| Ok((row.get_text(0)?, row.get_i64(1)?, row.get_i64(2)?)),
                )?;
                ids.into_iter()
                    .map(|(id, active, severity)| {
                        let evidence = store::evidence(view, &id, "", 100, active != 0)?;
                        Ok((id, active, severity, store::encode(&evidence)?))
                    })
                    .collect::<Result<Vec<_>, SqlError>>()
            })
            .unwrap()
    };
    let before = stored();
    assert!(before.iter().filter(|row| row.1 == 1).count() >= 3);
    graph::stage_paragraphs(&session, &docs[1], 2, false, &[&bodies[1]]);
    pipeline(&["extract", "graph"]);
    let replace_parse = || graph::stage_paragraphs(&session, &docs[0], 2, false, &[&bodies[0]]);
    if extracted {
        replace_parse();
    } else {
        super::run::check_account_support_write_fence(
            &session,
            &runtime.global,
            &docs[0],
            replace_parse,
        );
    }
    if extracted {
        // 直接消费抽取，保留尚未入图的状态。
        pipeline(&["extract"]);
    }
    if failed {
        graph::stage_republication_budget_failure(&session, &docs[0]);
    }
    let result = command(&engine, "finding.run", json!({}));
    assert_eq!(result["caught_up"], false, "账号支持待发布时应等待");
    assert_eq!(result["waiting_upstream"], 1);
    assert!(stored() == before, "等待时必须保留发现、严重度和证据引用");
    if failed {
        // 超限的重来还是超，全部重试不带它；点名的照办。
        for (params, requeued) in [
            (json!({"segment":"graph","all":true}), 0),
            (json!({"segment":"graph","reason":["budget_exceeded"]}), 1),
        ] {
            assert_eq!(
                command(&engine, "pipeline.retry", params)["requeued"],
                requeued
            );
        }
    }
    pipeline(&["extract", "graph"]);
    assert_eq!(
        command(&engine, "finding.run", json!({}))["caught_up"],
        true
    );
    let incremental = stored();
    assert_eq!(
        command(&engine, "finding.run", json!({"all":true}))["caught_up"],
        true
    );
    assert!(stored() == incremental, "追平后增量和全量结果应一致");
}

#[test]
fn grf_002_grf_008_account_change_refreshes_its_hidden_document_finding() {
    use clairmap_contracts::ir::BlockKind;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let add = |text, kind| {
        let note = command(&engine, "note.add", json!({"text":text,"no_parse":true}));
        let doc = note["document_id"].as_str().unwrap().to_owned();
        graph::stage_model_blocks(&session, &doc, 1, false, &[(None, kind, text)]);
        doc
    };
    let first = add("username=admin", BlockKind::Paragraph);
    let hidden = add(
        "username=fictviewer",
        BlockKind::Metadata {
            name: "account".into(),
        },
    );
    let publish = || {
        graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
            command(
                &engine,
                "pipeline.run",
                json!({"segment":["extract","graph"]}),
            );
        });
    };
    publish();
    let account = |doc| {
        command(&engine, "entity.list", json!({"type":"account","doc":doc}))["items"][0]["id"]
            .clone()
    };
    command(
        &engine,
        "entity.merge",
        json!({"a":account(&first),"b":account(&hidden)}),
    );
    let finding = || {
        command(
            &engine,
            "finding.list",
            json!({"type":["sensitive_hidden_content"],"include_gone":true}),
        )["items"][0]
            .clone()
    };
    command(&engine, "finding.run", json!({"all":true}));
    let active = finding();
    assert_eq!(active["subkind"], "hidden_pii_general");
    assert_eq!(active["state"], "new");

    graph::stage_paragraphs(&session, &first, 2, false, &["测试样本·虚拟数据已更新"]);
    publish();
    assert_eq!(
        command(&engine, "finding.run", json!({}))["caught_up"],
        true
    );
    let incremental = finding();
    assert_eq!(
        command(&engine, "finding.run", json!({"all":true}))["caught_up"],
        true
    );
    let full = finding();
    assert_eq!(full["state"], "gone");
    for key in ["id", "state", "severity", "confidence", "evidence_count"] {
        assert_eq!(incremental[key], full[key], "隐藏内容发现的字段 {key}");
    }

    graph::stage_paragraphs(&session, &first, 3, false, &["username=admin"]);
    publish();
    assert_eq!(
        command(&engine, "finding.run", json!({}))["caught_up"],
        true
    );
    let revived = finding();
    assert_eq!(revived["id"], active["id"]);
    assert_eq!(revived["state"], "new");
    assert_eq!(
        command(&engine, "finding.run", json!({"all":true}))["caught_up"],
        true
    );
    let full = finding();
    for key in ["id", "state", "severity", "confidence", "evidence_count"] {
        assert_eq!(revived[key], full[key], "复现后的隐藏内容发现字段 {key}");
    }
}

#[test]
fn plt_019_grf_008_parallel_relation_limit_does_not_stall_risk_queue() {
    use serde_json::json;
    use std::time::Duration;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let mut first = String::new();
    for n in 0..257 {
        let body = format!("store-01 的 operator 口令是 Qf8#Fiction29。虚构资料 {n}");
        let note = command(&engine, "note.add", json!({"text":body,"no_parse":true}));
        let doc = note["document_id"].as_str().unwrap();
        if n == 0 {
            first = doc.to_owned();
        }
        graph::stage_paragraphs(&session, doc, 1, false, &[&body]);
    }
    let later = queue_risk_document(&engine, &session, 1);
    graph::with_test_run_budget(Duration::from_secs(600), || {
        command(
            &engine,
            "pipeline.run",
            json!({"segment":["extract","graph"]}),
        );
    });
    assert_eq!(risk_row(&engine)["pending"], 258, "夹具须先完整发布");
    assert_eq!(
        graph::stage_parallel_credential_relations(&session, &first, &later),
        257,
        "风险快照须读到同一对端点之间的 257 条平行边"
    );
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            // 其余资料只提供平行边证据。用两个待办核对超限项失败后仍能推进独立资料。
            let already_analyzed: Vec<_> = store::pending(&tx.query_view(), true, 258, None, None)?
                .into_iter()
                .filter(|item| item.id != first && item.id != later)
                .collect();
            assert_eq!(already_analyzed.len(), 256);
            store::remove_pending(tx, &already_analyzed)
        })
        .unwrap();

    let run = super::run::with_test_pipeline_attempts(32, || {
        command(&engine, "pipeline.run", json!({"segment":["risk"]}))
    });
    let risk = run["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["segment"] == "risk")
        .unwrap();
    assert_eq!(risk["remaining"], 0, "平行边超限不能卡住后面的资料");
    assert_eq!(risk["processed"], 2, "流水线的处理数包含标记失败的待办");
    assert_eq!(risk["failed"], 1);
    let failures = command(
        &engine,
        "pipeline.failures",
        json!({"segment":"risk","limit":500}),
    );
    assert!(
        failures["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| { item["document_id"] == first && item["reason"] == "relation_limit" })
    );
    assert!(
        !command(&engine, "finding.list", json!({"doc":later}))["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        command(
            &engine,
            "pipeline.retry",
            json!({"segment":"risk","doc":[first]})
        )["requeued"],
        1
    );
    let independent = stage_risk_document(&engine, &session, 2);
    let manual = command(&engine, "finding.run", json!({}));
    assert_eq!(manual["documents"], 1);
    assert_eq!(manual["pending"], 0);
    assert!(
        !command(&engine, "finding.list", json!({"doc":independent}))["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn grf_008_restoring_project_pii_preserves_evidence_first_seen() {
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let doc = stage_risk_document(&engine, &session, 1);
    let mut old = draft();
    old.evidence.push(evidence(&doc));
    old.documents.insert(doc.clone());
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            store::persist(tx, &old, "test")?;
            Ok::<_, Error>(())
        })
        .unwrap();
    command(
        &engine,
        "finding.decide",
        json!({"id":[old.id],"as":"fixed","reason":"access_restricted"}),
    );
    let first_seen = || {
        session
            .db
            .read(|view| Ok(store::evidence(view, &old.id, "", 10, true)?[0].2))
            .unwrap()
    };
    let before = first_seen();
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            assert!(store::retire(tx, &old.id)?);
            Ok::<_, Error>(())
        })
        .unwrap();
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            store::persist(tx, &old, "test")?;
            assert_eq!(
                decision::refresh(tx, &session.id, &old.id, &runtime.client)?,
                FindingState::Fixed
            );
            Ok::<_, Error>(())
        })
        .unwrap();
    assert_eq!(first_seen(), before);
}

#[test]
fn grf_008_project_pii_keeps_fixed_finding_between_risk_batches() {
    use serde_json::json;
    use std::time::Duration;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let samples = (0..105)
        .map(|n| format!("联系电话：1587513{n:04}"))
        .collect::<Vec<_>>();
    let paragraphs: Vec<_> = samples.iter().map(String::as_str).collect();
    let note = |text| {
        command(&engine, "note.add", json!({"text":text,"no_parse":true}))["document_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let a = note("项目个人信息资料甲");
    let publish = || {
        graph::with_test_run_budget(Duration::from_secs(120), || {
            command(
                &engine,
                "pipeline.run",
                json!({"segment":["extract","graph"]}),
            );
        });
    };
    graph::stage_paragraphs(&session, &a, 1, false, &paragraphs);
    publish();
    let initial_run = command(&engine, "finding.run", json!({}));
    let list = command(&engine, "finding.list", json!({}));
    let finding = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "bulk_pii_exposure" && item["subject"]["kind"] == "project")
        .expect("已生成项目级个人信息发现");
    let id = finding["id"].as_str().unwrap();
    assert!(
        initial_run["risk_changes"]
            .as_array()
            .is_some_and(|changes| changes
                .iter()
                .any(|change| { change["id"] == id && change["from"] == "新增" })),
        "项目级发现新增时应进入风险变化回执：{initial_run}"
    );
    command(
        &engine,
        "finding.decide",
        json!({"id":[id],"as":"fixed","reason":"access_restricted"}),
    );

    // 原资料的新版与替代资料都先发布，风险段随后分批更新摘要。
    graph::stage_paragraphs(&session, &a, 2, false, &["虚构资料"]);
    publish();
    let b = note("项目个人信息资料乙");
    let mut replacement = vec!["项目资料乙"];
    replacement.extend(&paragraphs);
    graph::stage_paragraphs(&session, &b, 1, false, &replacement);
    publish();
    session
        .db
        .read(|view| {
            assert_eq!(graph::risk_input(view, &a)?, Some(2));
            assert_eq!(graph::risk_input(view, &b)?, Some(1));
            let queued = store::pending(view, true, 3, None, None)?;
            assert_eq!(queued.len(), 2);
            assert!(queued[0].id == a && queued[1].id == b);
            Ok(())
        })
        .unwrap();
    let one_batch = || {
        let env = runtime.project_env();
        let lock = project::LifecycleLock::acquire(env.data_dir, Duration::from_secs(30)).unwrap();
        super::run::with_test_pipeline_attempts(1, || {
            super::run(
                &session,
                &runtime.global,
                &runtime.client,
                RunOptions {
                    mode: RiskRunMode::Incremental,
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
    };
    let partial = one_batch();
    assert_eq!(partial.documents, 1);
    assert!(partial.budget_reached);
    assert_eq!(partial.findings_gone, 1, "只可撤下已核对的资料级发现");
    assert!(
        session
            .db
            .read(|view| Ok(store::finding(view, id)?.unwrap().active))
            .unwrap()
    );
    super::run::with_test_pipeline_attempts(32, || {
        command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    });
    assert!(
        session
            .db
            .read(|view| Ok(store::finding(view, id)?.unwrap().active))
            .unwrap()
    );
    let finding = command(&engine, "finding.show", json!({"id":id}));
    assert_eq!(finding["finding"]["disposition"]["disposition"], "fixed");
}

fn change_risk_dictionary(session: &project::ProjectSession) {
    crate::modules::extract::import_dict(
        &session.db,
        session.via,
        r#"
format_version = 1
id = "example.risk-regression"
name = "虚构平台的自有域名"
version = "1.0.0"
kind = "platform_owned"

[[entries]]
key = "risk-regression.example"
value = "risk-regression"
"#,
        true,
    )
    .unwrap();
}

#[test]
fn plt_019_pipeline_status_reuses_rule_fingerprints_until_dictionary_changes() {
    use crate::modules::extract;
    use serde_json::json;
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    stage_risk_document(&engine, &session, 1);

    let lookup_status = || {
        command(&engine, "pipeline.status", json!({}))["segments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["segment"] == "extract")
            .unwrap()["waiting"]
            .clone()
    };
    let lookup_risk = || {
        runtime
            .global
            .read(|global| {
                Ok(session
                    .db
                    .read(|project| crate::risk_read::RiskRules::fingerprint(global, project)))
            })
            .unwrap()
            .unwrap()
    };
    let previous_risk = lookup_risk();
    change_risk_dictionary(&session);
    let previous_assemblies = extract::assembly_count();
    let started = std::time::Instant::now();
    assert_eq!(
        lookup_status(),
        json!([{"condition":"rules_changed","count":1}])
    );
    let cold_ms = started.elapsed().as_millis();
    let changed_risk = lookup_risk();
    assert_ne!(changed_risk, previous_risk);
    let assembled = extract::assembly_count();
    assert!(assembled > previous_assemblies);
    let mut warm_ms = [0; 5];
    for ms in &mut warm_ms {
        let started = std::time::Instant::now();
        assert_eq!(
            lookup_status(),
            json!([{"condition":"rules_changed","count":1}])
        );
        *ms = started.elapsed().as_millis();
    }
    warm_ms.sort_unstable();
    eprintln!(
        "同一进程 pipeline status：首查 {cold_ms} ms，热查询中位 {} ms",
        warm_ms[2]
    );
    assert_eq!(lookup_risk(), changed_risk);
    assert_eq!(extract::assembly_count(), assembled);

    extract::remove_dict(&session.db, session.via, "example.risk-regression", true).unwrap();
    assert!(lookup_status().is_null());
    assert_eq!(lookup_risk(), previous_risk);
}

#[test]
fn grf_008_risk_audit_records_rules_and_first_nonempty_batch_timings() {
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let audit = || {
        crate::modules::audit::list_events(&session.db)
            .unwrap()
            .into_iter()
            .filter(|event| event.action == "risk_analyze")
            .filter_map(|event| event.detail)
            .collect::<Vec<_>>()
    };

    change_risk_dictionary(&session);
    stage_risk_document(&engine, &session, 1);
    super::run::with_test_pipeline_attempts(0, || {
        command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    });
    let early = audit();
    assert_eq!(early.len(), 2);
    assert_eq!(early[0]["phase"], "begin");
    assert!(early[0].get("rules_load_ms").is_none());
    assert_eq!(early[1]["phase"], "done");
    assert!(early[1]["rules_load_ms"].is_u64());
    assert!(early[1].get("first_batch_fetch_ms").is_none());
    assert_eq!(early[1]["budget_reached"], true);
    assert_eq!(early[1]["documents"], 0);

    command(&engine, "finding.run", json!({}));
    let complete = audit();
    assert_eq!(complete.len(), 4);
    assert_eq!(complete[3]["phase"], "done");
    let load = complete[3]["rules_load_ms"].as_u64().unwrap();
    let fetch = complete[3]["first_batch_fetch_ms"].as_u64().unwrap();
    assert!(fetch >= load);
    assert!(complete[3].get("budget_reached").is_none());
    assert_eq!(complete[3]["documents"], 1);
    for detail in complete {
        serde_json::from_value::<clairmap_contracts::audit::RiskAnalyzeDetail>(detail).unwrap();
    }
    command(&engine, "finding.run", json!({}));
    assert_eq!(audit().len(), 4, "空队列没有要计时的审计操作");

    stage_risk_document(&engine, &session, 2);
    super::run::with_test_pipeline_attempts(1, || {
        command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    });
    let drained = audit();
    assert_eq!(drained.len(), 6);
    assert_eq!(drained[5]["documents"], 1);
    assert!(
        drained[5].get("budget_reached").is_none(),
        "完成最后一批无需因预算退出"
    );
}

#[test]
fn grf_008_stale_run_preserves_findings_until_extraction_catches_up() {
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    stage_risk_document(&engine, &session, 1);
    let initial = command(&engine, "finding.run", json!({"all":true}));
    assert!(initial["findings_new"].as_u64().unwrap() > 0);
    assert_eq!(
        initial["risk_changes_total"].as_u64(),
        initial["findings_new"].as_u64(),
        "新增发现也必须进入风险变化回执"
    );

    change_risk_dictionary(&session);
    let status = command(&engine, "pipeline.status", json!({}));
    let extract = status["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["segment"] == "extract")
        .unwrap();
    assert_eq!(
        extract["waiting"],
        json!([{"condition":"rules_changed","count":1}])
    );
    assert_eq!(
        risk_row(&engine)["waiting"],
        json!([{"condition":"rules_changed","count":1}])
    );

    let stale = command(&engine, "finding.run", json!({"stale":true}));
    assert_eq!(stale["findings_gone"], 0, "抽取待重做时不得判发现消失");
    assert_eq!(stale["caught_up"], false);
    assert_eq!(stale["pending"], 0);
    assert_eq!(stale["waiting_upstream"], 1);
    let waiting = command(&engine, "finding.run", json!({}));
    assert_eq!(waiting["documents"], 0);
    assert_eq!(waiting["pending"], 0);
    assert_eq!(waiting["waiting_upstream"], 1);

    crate::modules::graph::with_test_run_budget(std::time::Duration::ZERO, || {
        command(&engine, "extract.run", json!({"stale":true}));
    });
    let extracted = command(&engine, "extract.status", json!({}));
    assert_eq!(extracted["documents_stale"], 0);
    session
        .db
        .read(|view| {
            assert_eq!(
                crate::modules::graph::projection_status(view)?.state,
                clairmap_contracts::entity::ProjectionState::Pending
            );
            Ok(())
        })
        .unwrap();
    let unpublished = command(&engine, "finding.run", json!({}));
    assert_eq!(unpublished["findings_gone"], 0);
    assert_eq!(unpublished["pending"], 0);
    assert_eq!(unpublished["waiting_upstream"], 1);

    crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
        command(&engine, "pipeline.run", json!({"segment":["graph"]}));
    });
    let resumed = command(&engine, "finding.run", json!({}));
    assert_eq!(resumed["caught_up"], true);
    assert_eq!(resumed["findings_gone"], 0);
    assert_eq!(resumed["findings_new"], 0);
}

#[test]
fn grf_008_partial_publication_keeps_shared_findings_until_evidence_is_ready() {
    use crate::modules::graph;
    use serde_json::json;
    use std::time::{Duration, Instant};

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let first = stage_risk_document(&engine, &session, 10);
    let second = stage_risk_document(&engine, &session, 13);
    command(&engine, "finding.run", json!({"all": true}));
    let active_ids = || {
        command(&engine, "finding.list", json!({}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap().to_owned())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let exported = || {
        let file = env.data_dir().join("partial-publication.json");
        if file.is_file() {
            std::fs::remove_file(&file).unwrap();
        }
        command(
            &engine,
            "finding.export",
            json!({
                "out":file, "format":"json", "without_values":true,
            }),
        );
        let rows: Vec<serde_json::Value> =
            serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        rows.into_iter()
            .map(|row| row["id"].as_str().unwrap().to_owned())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let before = active_ids();
    assert!(!before.is_empty());

    change_risk_dictionary(&session);
    command(&engine, "finding.run", json!({"stale": true}));
    graph::with_test_run_budget(Duration::ZERO, || {
        command(&engine, "extract.run", json!({"stale": true}));
    });
    graph::stage_partial_publication(&session, &runtime, &first, &second);
    session
        .db
        .read(|view| {
            assert!(graph::risk_input(view, &first)?.is_some());
            assert!(graph::risk_input(view, &second)?.is_none());
            assert_eq!(graph::projection_status(view)?.pending, Some(1));
            Ok(())
        })
        .unwrap();

    let partial = command(&engine, "finding.run", json!({}));
    assert_eq!(partial["findings_gone"], 0, "半程发布不得判发现消失");
    assert_eq!(partial["caught_up"], false);
    assert_eq!(active_ids(), before);
    assert_eq!(exported(), before);

    graph::maintain_batch(
        &session,
        &runtime,
        Instant::now() + Duration::from_secs(60),
        || false,
    )
    .unwrap();
    let resumed = command(&engine, "finding.run", json!({}));
    assert_eq!(resumed["caught_up"], true);
    assert_eq!(active_ids(), before);
    assert_eq!(exported(), before);

    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            use crate::modules::ingest::{self, DocumentVisibility};
            ingest::retire_visibility(tx, &first, DocumentVisibility::Deleted)?;
            graph::invalidate_removed_document(tx, &first)?;
            Ok::<_, SqlError>(())
        })
        .unwrap();
    command(&engine, "pipeline.run", json!({}));
    assert!(
        active_ids().len() < before.len(),
        "真正撤掉证据后应更新发现"
    );
    assert_eq!(exported(), active_ids());
}

#[test]
fn plt_019_grf_008_half_published_queue_reports_shared_upstream_waits() {
    use serde_json::json;
    use std::collections::BTreeSet;
    use std::time::Duration;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let docs: Vec<_> = (0..41)
        .map(|n| queue_risk_document(&engine, &session, 10 + n * 3))
        .collect();
    graph::with_test_run_budget(Duration::from_secs(120), || {
        command(
            &engine,
            "pipeline.run",
            json!({"segment":["extract","graph"]}),
        );
    });
    assert_eq!(command(&engine, "finding.run", json!({}))["documents"], 41);
    let live_findings = || {
        command(&engine, "finding.list", json!({"limit":200}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect::<BTreeSet<_>>()
    };
    let before = live_findings();
    assert!(!before.is_empty());

    change_risk_dictionary(&session);
    graph::with_test_run_budget(Duration::ZERO, || {
        command(&engine, "extract.run", json!({"stale":true}));
    });
    graph::stage_partial_publication(&session, &runtime, &docs[1], &docs[0]);
    session
        .db
        .read(|view| {
            assert!(graph::risk_input(view, &docs[0])?.is_none());
            assert_eq!(graph::published_risk_count(view)?, 40);
            assert_eq!(store::document_queue(view, true)?.len(), 40);
            Ok(())
        })
        .unwrap();
    let audits = || {
        crate::modules::audit::list_events(&session.db)
            .unwrap()
            .iter()
            .filter(|event| event.action == "risk_analyze")
            .count()
    };
    let before_audits = audits();
    let run = super::run::with_test_pipeline_attempts(1, || {
        command(&engine, "pipeline.run", json!({"segment":["risk"]}))
    });
    let risk = run["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["segment"] == "risk")
        .unwrap();
    assert_eq!(risk["processed"], 0);
    assert_eq!(
        risk["remaining"], 0,
        "已知共用证据在等发布，不能报成可做待办"
    );
    assert_eq!(
        risk["waiting"],
        json!([
            {"condition":"upstream_publication","count":40},
            {"condition":"rules_changed","count":1}
        ])
    );
    assert_eq!(run["caught_up"], false);
    assert_eq!(risk_row(&engine)["waiting"], risk["waiting"]);
    assert_eq!(audits(), before_audits);
    assert_eq!(live_findings(), before);

    graph::with_test_run_budget(Duration::from_secs(120), || {
        super::run::with_test_pipeline_attempts(128, || command(&engine, "pipeline.run", json!({})))
    });
    let risk = risk_row(&engine);
    assert_eq!(risk["done"], 41);
    assert_eq!(risk["pending"], 0);
    assert!(risk["waiting"].is_null());
    assert_eq!(live_findings(), before);
}

#[test]
fn plt_019_grf_008_project_pii_recheck_waits_without_empty_risk_audit() {
    use crate::infra::ids::HmacIds;
    use clairmap_rules::risk::stable_finding_id;
    use serde_json::json;
    use std::{collections::BTreeSet, time::Duration};

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let doc = stage_risk_document(&engine, &session, 1);
    command(&engine, "finding.run", json!({}));
    let ids = HmacIds::new(session.keys.id_key());
    let mut prior = draft();
    prior.id = stable_finding_id(
        &|label, parts| ids.labelled(label, parts),
        FindingType::BulkPiiExposure,
        AnchorKind::Project,
        "pii",
    )
    .unwrap();
    prior.documents.insert(doc.clone());
    prior.evidence.push(evidence(&doc));
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            let state = store::state(&tx.query_view())?;
            store::persist(tx, &prior, state.fingerprint.as_ref().unwrap())?;
            store::update_input_keys(tx, &doc, Some(&BTreeSet::from(["project_pii".into()])))?;
            store::set_project_pii_recheck(tx, true)?;
            Ok::<_, Error>(())
        })
        .unwrap();

    change_risk_dictionary(&session);
    graph::with_test_run_budget(Duration::ZERO, || {
        command(&engine, "extract.run", json!({"stale":true}));
    });
    session
        .db
        .read(|view| {
            assert!(graph::risk_input(view, &doc)?.is_none());
            assert!(store::project_pii_due(view)?);
            assert!(store::document_queue(view, true)?.is_empty());
            Ok(())
        })
        .unwrap();
    let audits = || {
        crate::modules::audit::list_events(&session.db)
            .unwrap()
            .iter()
            .filter(|event| event.action == "risk_analyze")
            .count()
    };
    let before = audits();
    let run = command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    assert_eq!(run["caught_up"], false);
    let status = risk_row(&engine);
    assert_eq!(status["pending"], 0);
    assert_eq!(status["state"], "waiting", "等上游的项目级复核不能报排队");
    assert!(
        status["waiting"]
            .as_array()
            .unwrap()
            .contains(&json!({"condition":"upstream_publication","count":1}))
    );
    assert_eq!(audits(), before, "只剩受阻的项目级复核时不登记风险分析");
    let state =
        || command(&engine, "finding.show", json!({"id":prior.id}))["finding"]["state"].clone();
    assert_eq!(state(), "new");

    graph::with_test_run_budget(Duration::from_secs(60), || {
        command(&engine, "pipeline.run", json!({}));
    });
    assert_eq!(risk_row(&engine)["state"], "idle");
    assert_eq!(state(), "gone");
}

#[test]
fn grf_008_new_publication_advances_while_old_extraction_waits() {
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    stage_risk_document(&engine, &session, 1);
    command(&engine, "finding.run", json!({"all": true}));
    change_risk_dictionary(&session);
    command(&engine, "finding.run", json!({"stale": true}));

    let new = stage_risk_document(&engine, &session, 2);
    let incremental = command(&engine, "finding.run", json!({}));
    assert_eq!(incremental["documents"], 1, "待重抽的队首不得挡住新发布");
    assert_eq!(incremental["findings_gone"], 0);
    assert_eq!(incremental["pending"], 0);
    assert_eq!(incremental["waiting_upstream"], 1);
    assert_eq!(incremental["caught_up"], false);
    let row = risk_row(&engine);
    assert_eq!(row["state"], "waiting");
    assert_eq!(
        row["waiting"][0],
        json!({"condition":"upstream_publication","count":1})
    );
    assert!(
        !command(&engine, "finding.list", json!({"doc":new}))["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn plt_019_grf_008_shared_credential_waits_for_related_publication() {
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let active_ids = || {
        command(&engine, "finding.list", json!({}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let analyses = || {
        crate::modules::audit::list_events(&session.db)
            .unwrap()
            .iter()
            .filter(|event| event.action == "risk_analyze")
            .count()
    };
    let pipeline = || {
        graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
            super::run::with_test_pipeline_attempts(32, || {
                command(&engine, "pipeline.run", json!({}))
            })
        })
    };

    let previous_docs: Vec<_> = (2..=11)
        .map(|n| queue_risk_document(&engine, &session, n))
        .collect();
    pipeline();
    assert_eq!(risk_row(&engine)["done"], 10);
    let previous = active_ids();
    assert!(!previous.is_empty());

    change_risk_dictionary(&session);
    // 第 10 份与第 13 份的虚构口令相同。第 13 份先发布，前面的旧资料等批准重抽。
    let new = stage_risk_document(&engine, &session, 13);
    pipeline();
    let risk = risk_row(&engine);
    assert_eq!(risk["pending"], 0, "依赖未发布的资料不能报为可做待办");
    assert_eq!(risk["state"], "waiting");
    assert_eq!(
        risk["waiting"],
        json!([
            {"condition":"upstream_publication","count":1},
            {"condition":"rules_changed","count":10}
        ])
    );
    let audit_count = analyses();
    pipeline();
    assert_eq!(analyses(), audit_count, "只剩等待项时不应登记空分析");
    assert_eq!(active_ids(), previous);
    let manual = command(&engine, "finding.run", json!({}));
    assert_eq!(manual["pending"], 0);
    assert_eq!(manual["waiting_upstream"], 1);
    assert_eq!(manual["caught_up"], false);
    let coverage = command(&engine, "finding.list", json!({}))["coverage"].clone();
    assert_eq!(coverage["risk"], "pending");
    assert_eq!(coverage["pending_documents"], 0);
    assert_eq!(coverage["waiting_upstream"], 1);
    assert_eq!(analyses(), audit_count);

    let old = &previous_docs[8];
    graph::stage_republication_budget_failure(&session, old);
    let failures = command(&engine, "pipeline.failures", json!({"segment":"graph"}));
    assert!(failures["items"].as_array().unwrap().iter().any(|item| {
        item["document_id"] == old.as_str() && item["reason"] == "budget_exceeded"
    }));
    pipeline();
    let risk = risk_row(&engine);
    assert_eq!(risk["pending"], 0);
    assert_eq!(
        risk["waiting"],
        json!([
            {"condition":"upstream_publication","count":1},
            {"condition":"rules_changed","count":10}
        ])
    );
    let after_failure = analyses();
    pipeline();
    assert_eq!(analyses(), after_failure);
    assert_eq!(active_ids(), previous, "重新发布终态失败时也须保留旧发现");

    graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
        assert_eq!(
            command(
                &engine,
                "pipeline.retry",
                json!({"segment":"graph","reason":["budget_exceeded"]})
            )["requeued"],
            1
        );
        command(&engine, "extract.run", json!({"stale":true}));
    });
    pipeline();
    let risk = risk_row(&engine);
    assert_eq!(risk["done"], 11);
    assert!(risk["waiting"].is_null());
    assert!(
        !command(&engine, "finding.list", json!({"doc":new}))["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn plt_019_grf_008_deleted_blocker_unblocks_related_risk_document() {
    use crate::modules::ingest::{self, DocumentVisibility};
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let blocker = stage_risk_document(&engine, &session, 10);
    command(&engine, "finding.run", json!({}));
    change_risk_dictionary(&session);
    let new = stage_risk_document(&engine, &session, 13);
    let risk = || {
        super::run::with_test_pipeline_attempts(32, || {
            command(&engine, "pipeline.run", json!({"segment":["risk"]}))
        })
    };
    risk();
    assert_eq!(risk_row(&engine)["pending"], 0);
    assert_eq!(
        command(&engine, "finding.list", json!({"doc":new}))["items"],
        json!([])
    );
    session
        .db
        .write(
            OpSpec::new(AuditAction::DocumentDelete, session.via),
            |tx| {
                ingest::retire_visibility(tx, &blocker, DocumentVisibility::Deleted)?;
                graph::invalidate_removed_document(tx, &blocker)
            },
        )
        .unwrap();
    risk();
    assert_eq!(risk_row(&engine)["pending"], 0);
    assert!(risk_row(&engine)["waiting"].is_null());
    assert!(
        !command(&engine, "finding.list", json!({"doc":new}))["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn plt_019_grf_008_entity_work_waits_for_its_document_publication() {
    use serde_json::json;
    use std::time::Duration;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let doc = stage_risk_document(&engine, &session, 10);
    command(&engine, "finding.run", json!({}));
    let entity = session
        .db
        .read(|view| {
            let keys = store::input_keys(view, std::slice::from_ref(&doc))?;
            Ok(keys
                .iter()
                .find_map(|key| key.strip_prefix("e:"))
                .unwrap()
                .to_owned())
        })
        .unwrap();
    change_risk_dictionary(&session);
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            store::enqueue(tx, "entity", &entity, "entity_decision")
        })
        .unwrap();
    let run = || {
        super::run::with_test_pipeline_attempts(32, || {
            command(&engine, "pipeline.run", json!({"segment":["risk"]}))
        })
    };
    run();
    let risk = risk_row(&engine);
    assert_eq!(risk["pending"], 0);
    assert_eq!(risk["state"], "waiting");
    assert!(
        risk["waiting"]
            .as_array()
            .unwrap()
            .contains(&json!({"condition":"upstream_publication","count":1}))
    );
    let audits = || {
        crate::modules::audit::list_events(&session.db)
            .unwrap()
            .iter()
            .filter(|event| event.action == "risk_analyze")
            .count()
    };
    let before = audits();
    assert_eq!(run()["caught_up"], false);
    assert_eq!(audits(), before, "实体待办的阻塞没有解除，不应登记分析");
    graph::with_test_run_budget(Duration::from_secs(60), || {
        command(&engine, "extract.run", json!({"stale":true}));
        command(&engine, "pipeline.run", json!({"segment":["graph"]}));
    });
    run();
    assert!(risk_row(&engine)["waiting"].is_null());
    assert_eq!(session.db.read(store::pending_entities).unwrap(), 0);
}

/// 没有资料待办、只剩实体的：份数是 0，但接着算有用，要另外说得出来。
#[test]
fn grf_008_shared_work_without_documents_is_reported() {
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let doc = stage_risk_document(&engine, &session, 10);
    command(&engine, "finding.run", json!({}));
    let coverage = || command(&engine, "finding.list", json!({}))["coverage"].clone();
    assert!(coverage()["shared_pending"].is_null());
    let entity = session
        .db
        .read(|view| {
            let keys = store::input_keys(view, std::slice::from_ref(&doc))?;
            Ok(keys
                .iter()
                .find_map(|key| key.strip_prefix("e:"))
                .unwrap()
                .to_owned())
        })
        .unwrap();
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            store::enqueue(tx, "entity", &entity, "entity_decision")
        })
        .unwrap();
    let waiting = coverage();
    assert_eq!(waiting["pending_documents"], 0, "{waiting}");
    assert_eq!(waiting["risk"], "pending", "{waiting}");
    assert_eq!(waiting["shared_pending"], true, "{waiting}");
    let done = command(&engine, "finding.run", json!({}));
    assert!(done["shared_pending"].is_null(), "{done}");
    assert!(coverage()["shared_pending"].is_null());
}

#[test]
fn plt_019_grf_008_risk_slice_wraps_to_queue_head_only_once() {
    use serde_json::json;
    use std::time::Duration;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    stage_risk_document(&engine, &session, 10);
    command(&engine, "finding.run", json!({}));
    change_risk_dictionary(&session);
    let tail = stage_risk_document(&engine, &session, 13);
    assert_eq!(
        risk_row(&engine)["pending"],
        1,
        "须在准备阶段才发现新的依赖"
    );
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            let items = store::pending(&tx.query_view(), false, 2, None, None)?;
            assert_eq!(items.len(), 1);
            assert!(items[0].id == tail);
            store::save_scan_checkpoint(
                tx,
                &store::ScanCheckpoint {
                    after: Some(items[0].position()),
                    single_next: false,
                },
            )
        })
        .unwrap();

    let project_env = runtime.project_env();
    let lock =
        project::LifecycleLock::acquire(project_env.data_dir, Duration::from_secs(30)).unwrap();
    let result = super::run::with_test_pipeline_attempts(2, || {
        super::run(
            &session,
            &runtime.global,
            &runtime.client,
            RunOptions {
                mode: RiskRunMode::Incremental,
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
    });
    assert_eq!(result.documents, 0);
    assert_eq!(result.waiting_upstream, Some(1));
    assert!(
        !result.budget_reached,
        "回到队首发现阻塞后应收尾，不能重复回绕耗尽预算"
    );
}

#[test]
fn plt_019_grf_008_one_run_catches_up_when_every_slice_is_already_over() {
    use crate::commands::pipeline::with_expired_slices;
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    // 有自定义词典时，风险规则每一片都要重新装。
    change_risk_dictionary(&session);
    for n in 1..=10 {
        queue_risk_document(&engine, &session, n);
    }
    // 夹具直接发布了解析结果，第 0 代任务没人消费。不结束它，概览的总数会一直不算。
    session
        .db
        .write(OpSpec::new(AuditAction::Parse, session.via), |tx| {
            use crate::infra::{jobs, sandbox::AttemptOutcome};
            use clairmap_contracts::worker::AttemptResult;
            while let Some(job) =
                jobs::claim_next(tx, "fixture-old-parse", &std::collections::BTreeSet::new())?
            {
                assert_eq!(job.generation, 0);
                let outcome = AttemptOutcome::bare(AttemptResult::Unsupported, None);
                jobs::finish(tx, &job, &outcome)?;
            }
            Ok::<_, SqlError>(())
        })
        .unwrap();

    let result = with_expired_slices(|| command(&engine, "pipeline.run", json!({})));
    assert_eq!(result["caught_up"], true, "{result}");
    let risk = risk_row(&engine);
    assert_eq!(risk["done"], 10);
    assert_eq!(risk["pending"], 0);
    let (due, totals) = runtime
        .global
        .read(|global| {
            Ok(session.db.read(|view| {
                let totals = crate::infra::db::meta_get(view, "grf_overview_totals_v1")?;
                assert!(!graph::summary_due(view, global)?, "概览的总数应算完");
                Ok((graph::pipeline_due(view)?, totals))
            }))
        })
        .unwrap()
        .unwrap();
    assert!(!due, "发布与跨文件关系都应做完");
    assert!(totals.is_some(), "确实算过总数，不是不用算");

    let again = command(&engine, "finding.run", json!({"all":true}));
    for key in ["findings_new", "findings_changed", "findings_gone"] {
        assert_eq!(again[key], 0, "一片一步与一次算完应得到同样的发现：{key}");
    }
}

#[test]
fn plt_019_grf_008_run_stops_and_reports_the_rest_when_risk_cannot_write() {
    use crate::commands::pipeline::with_expired_slices;
    use crate::infra::db::OpSpec;
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    change_risk_dictionary(&session);
    for n in 1..=2 {
        queue_risk_document(&engine, &session, n);
    }
    let run = || with_expired_slices(|| command(&engine, "pipeline.run", json!({})));

    // 别处一直占着风险段的长操作：写不进去，应当停下并报出剩几份，不空转。
    let held = session
        .db
        .begin_op(
            OpSpec::new(AuditAction::RiskAnalyze, session.via)
                .target(&session.id)
                .exclusive(),
        )
        .unwrap();
    let result = run();
    let risk = &result["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["segment"] == "risk")
        .unwrap();
    assert_eq!(risk["processed"], 0);
    assert_eq!(risk["remaining"], 2);
    assert_eq!(risk["state"], "waiting_lock");
    assert_eq!(result["caught_up"], false);

    held.abort("interrupted").unwrap();
    assert_eq!(run()["caught_up"], true);
    assert_eq!(risk_row(&engine)["done"], 2);
}

/// 只有一个词的弱口令词典。
fn weak_password_dictionary(version: &str, word: &str) -> String {
    format!(
        "format_version = 1\nid = \"example.weak-regression\"\nname = \"虚构弱口令\"\n\
         version = \"{version}\"\nkind = \"weak_password\"\n\n[[entries]]\nkey = \"{word}\"\n"
    )
}

#[test]
fn grf_008_loaded_rules_are_reused_only_while_nothing_changed() {
    use crate::modules::extract;
    use crate::risk_read::{LoadedRiskRules, RiskRules};
    use serde_json::json;
    use std::sync::Arc;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let loaded = LoadedRiskRules::default();
    let load = || {
        runtime
            .global
            .read(|global| {
                Ok(session.db.read(|view| {
                    let rules = RiskRules::load_again(global, view, &loaded)?;
                    assert_eq!(rules.fingerprint, RiskRules::fingerprint(global, view)?);
                    Ok(rules)
                }))
            })
            .unwrap()
            .unwrap()
    };
    // 改动都由另一个引擎做，等于别的进程。
    let other = env.engine();
    let builtin = load();
    let import = |to_project: bool, version: &str, word: &str| {
        let db = if to_project {
            &session.db
        } else {
            &runtime.global
        };
        let text = weak_password_dictionary(version, word);
        extract::import_dict(db, session.via, &text, to_project).unwrap();
    };
    let mut seen = vec![builtin.fingerprint.clone()];
    let mut last = builtin;
    let mut changed = |what: &str| {
        let rules = load();
        assert!(!Arc::ptr_eq(&last, &rules), "{what}以后要重新装");
        assert!(Arc::ptr_eq(&rules, &load()), "没再变就接着用");
        last = rules;
        last.fingerprint.clone()
    };
    import(true, "1.0.0", "Fictional-One-u73");
    seen.push(changed("装上项目词典"));
    import(true, "1.0.1", "Fictional-Two-u73");
    seen.push(changed("换了词典内容"));
    command(
        &other,
        "dict.remove",
        json!({"id":"example.weak-regression","from_project":true}),
    );
    assert_eq!(changed("撤掉项目词典"), seen[0]);
    import(false, "1.0.0", "Fictional-One-u73");
    seen.push(changed("装上全局词典"));
    command(
        &other,
        "dict.remove",
        json!({"id":"example.weak-regression"}),
    );
    assert_eq!(changed("撤掉全局词典"), seen[0]);
    assert_eq!(seen[1], seen[3], "同一份词典放在哪一层，算出来都一样");
    seen.truncate(3);
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 3);
}

#[test]
fn grf_008_dictionary_removed_halfway_stops_later_slices_from_using_it() {
    use crate::commands::ProgressPhase;
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    let env = Env::new();
    let other = env.engine();
    let removed = std::sync::Arc::new(AtomicBool::new(false));
    let engine = {
        let removed = removed.clone();
        let other = env.engine();
        env.engine().with_progress(move |event| {
            // 风险算完第一片，另一个引擎撤掉词典。
            if matches!(event.phase, ProgressPhase::AssessingRisk { .. })
                && event.completed != 0
                && !removed.swap(true, Ordering::Relaxed)
            {
                command(
                    &other,
                    "dict.remove",
                    json!({"id":"example.weak-regression","from_project":true}),
                );
            }
        })
    };
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    crate::modules::extract::import_dict(
        &session.db,
        session.via,
        &weak_password_dictionary("1.0.0", "Synthetic-Review-1-u73!"),
        true,
    )
    .unwrap();
    let old = risk_fingerprint(&runtime, &session);
    for n in 1..=6 {
        queue_risk_document(&engine, &session, n);
    }
    graph::with_test_run_budget(Duration::from_secs(60), || {
        command(
            &engine,
            "pipeline.run",
            json!({"segment":["extract","graph"]}),
        )
    });
    crate::commands::pipeline::with_risk_batch(1, || {
        command(&engine, "pipeline.run", json!({"segment":["risk"]}))
    });
    assert!(removed.load(Ordering::Relaxed));
    assert_ne!(risk_fingerprint(&runtime, &session), old);
    let with_old = || {
        session
            .db
            .read(|view| {
                view.query_i64(
                    "SELECT count(DISTINCT anchor_key) FROM rsk_finding
                     WHERE active=1 AND anchor_kind='document' AND fingerprint=?1",
                    &[old.as_str().into()],
                )
            })
            .unwrap()
    };
    let first = with_old();
    assert!(
        first <= 1,
        "只有撤词典以前那一片可以按旧规则算，实际 {first} 份"
    );

    // 重抽以后全部按新规则算，和从头全算一样。
    graph::with_test_run_budget(Duration::from_secs(60), || {
        command(&other, "extract.run", json!({"stale":true}));
        command(&other, "pipeline.run", json!({}));
    });
    command(&other, "finding.run", json!({"stale":true}));
    assert_eq!(with_old(), 0);
    let again = command(&other, "finding.run", json!({"all":true}));
    for key in ["findings_new", "findings_changed", "findings_gone"] {
        assert_eq!(again[key], 0, "{key}");
    }
}

fn risk_fingerprint(
    runtime: &crate::runtime::Runtime,
    session: &project::ProjectSession,
) -> String {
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

#[test]
fn plt_019_grf_008_one_waiting_document_does_not_reduce_every_slice_to_one() {
    use crate::commands::pipeline::with_expired_slices;
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    queue_risk_document(&engine, &session, 10);
    with_expired_slices(|| command(&engine, "pipeline.run", json!({})));
    change_risk_dictionary(&session);
    // 第 13 份与还没重抽的第 10 份口令相同，要等它。它排在最后，前面 7 份都做得了。
    for n in (1..=7).map(|n| n + 1).chain([13]) {
        queue_risk_document(&engine, &session, n);
    }
    with_expired_slices(|| {
        command(
            &engine,
            "pipeline.run",
            json!({"segment":["extract","graph"]}),
        )
    });
    let slices = || {
        crate::modules::audit::list_events(&session.db)
            .unwrap()
            .into_iter()
            .filter(|event| event.action == "risk_analyze")
            .filter(|event| event.detail.as_ref().is_some_and(|d| d["phase"] == "begin"))
            .count()
    };
    let before = slices();
    with_expired_slices(|| command(&engine, "pipeline.run", json!({"segment":["risk"]})));
    let risk = risk_row(&engine);
    assert_eq!(risk["done"], 7, "{risk}");
    assert_eq!(risk["pending"], 0);
    // 8 份对半拆：4、2、1，再加单独核对等待的那一份。一片只做一份的话要十几片。
    let used = slices() - before;
    assert!(used <= 5, "用了 {used} 片");
}

#[test]
fn plt_019_grf_008_run_out_of_budget_keeps_finished_batches_and_goes_on_next_time() {
    use crate::commands::{ProgressPhase, pipeline};
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine().with_progress(|event| {
        // 风险做完一批，总预算就到点。
        if matches!(event.phase, ProgressPhase::AssessingRisk { .. }) && event.completed != 0 {
            pipeline::end_test_budget();
        }
    });
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    change_risk_dictionary(&session);
    for n in 1..=10 {
        queue_risk_document(&engine, &session, n);
    }
    graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
        command(
            &engine,
            "pipeline.run",
            json!({"segment":["extract","graph"]}),
        )
    });
    let run = || {
        // 每片只做一批，机器再快也不会在到点之前做完两批。
        let result = pipeline::with_test_budget(|| {
            pipeline::with_risk_batch(8, || {
                command(
                    &engine,
                    "pipeline.run",
                    json!({"segment":["risk"],"budget_secs":3600}),
                )
            })
        });
        let row = result["segments"].as_array().unwrap().iter();
        let row = row.clone().find(|row| row["segment"] == "risk").unwrap();
        let counts = (row["processed"].clone(), row["remaining"].clone());
        (result["budget_reached"].clone(), counts)
    };
    assert_eq!(run(), (json!(true), (json!(8), json!(2))));
    assert_eq!(risk_row(&engine)["done"], 8, "做完的一批留着");
    assert_eq!(run().1, (json!(2), json!(0)), "下次只做剩下的");
    let again = command(&engine, "finding.run", json!({"all":true}));
    for key in ["findings_new", "findings_changed", "findings_gone"] {
        assert_eq!(again[key], 0, "{key}");
    }
}

#[test]
fn plt_019_grf_008_expired_slices_pass_waiting_documents_and_stop() {
    use crate::commands::pipeline::with_expired_slices;
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    for n in 1..=3 {
        queue_risk_document(&engine, &session, n);
    }
    with_expired_slices(|| command(&engine, "pipeline.run", json!({})));
    change_risk_dictionary(&session);
    command(&engine, "finding.run", json!({"stale":true}));
    let tail = queue_risk_document(&engine, &session, 4);

    let result = with_expired_slices(|| command(&engine, "pipeline.run", json!({})));
    assert_eq!(result["caught_up"], false, "旧资料还在等重抽");
    assert!(
        !command(&engine, "finding.list", json!({"doc":tail}))["items"]
            .as_array()
            .unwrap()
            .is_empty(),
        "一次运行应越过等待的资料，处理后来的一份"
    );
    assert_eq!(
        risk_row(&engine)["waiting"],
        json!([{"condition":"upstream_publication","count":3}])
    );
}

#[test]
fn plt_019_grf_008_risk_slices_resume_past_waiting_prefix() {
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    for n in 1..=3 {
        stage_risk_document(&engine, &session, n);
    }
    command(&engine, "finding.run", json!({}));
    change_risk_dictionary(&session);
    command(&engine, "finding.run", json!({"stale":true}));
    let tail = stage_risk_document(&engine, &session, 4);

    let mut processed = 0;
    for _ in 0..10 {
        let slice = super::run::with_test_pipeline_attempts(1, || {
            command(&engine, "pipeline.run", json!({"segment":["risk"]}))
        });
        let risk = slice["segments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["segment"] == "risk")
            .unwrap();
        processed += risk["processed"].as_u64().unwrap();
        if processed != 0 {
            break;
        }
    }
    assert_eq!(processed, 1, "续跑必须越过等待前缀并处理独立队尾");
    assert!(
        !command(&engine, "finding.list", json!({"doc": tail}))["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        risk_row(&engine)["waiting"],
        json!([{"condition":"upstream_publication","count":3}])
    );

    graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
        command(&engine, "extract.run", json!({"stale":true}));
    });
    command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    let risk = risk_row(&engine);
    assert_eq!(risk["done"], 4);
    assert_eq!(risk["pending"], 0);
    assert!(risk["waiting"].is_null());
}

#[test]
fn grf_008_pipeline_refreshes_proof_after_dictionary_is_restored() {
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let body = "测试样本·虚拟数据\ninitial_password = Synthetic-Review-u7!";
    let note = command(&engine, "note.add", json!({"text":body,"no_parse":true}));
    let doc = note["document_id"].as_str().unwrap();
    graph::stage_paragraphs(&session, doc, 1, false, &[body]);
    command(
        &engine,
        "pipeline.run",
        json!({"segment":["extract","graph"]}),
    );
    change_risk_dictionary(&session);
    let removed = command(
        &engine,
        "dict.remove",
        json!({"id":"example.risk-regression","from_project":true}),
    );
    assert_eq!(removed["removed"], true);
    assert_eq!(
        command(&engine, "extract.status", json!({}))["documents_stale"],
        0
    );
    let before = command(&engine, "pipeline.status", json!({}));
    let projected = before["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["segment"] == "graph")
        .unwrap();
    assert_eq!(projected["pending"], 0);
    assert_eq!(projected["done"], 1);
    assert_eq!(
        command(&engine, "finding.list", json!({}))["items"],
        json!([])
    );

    let result = command(&engine, "pipeline.run", json!({}));
    let findings = command(&engine, "finding.list", json!({"doc":doc}));
    assert_eq!(
        findings["items"].as_array().unwrap().len(),
        2,
        "有效词典恢复后仅跑流水线应产出发现"
    );
    assert_eq!(result["caught_up"], true);
    assert_eq!(risk_row(&engine)["done"], 1);
}

#[test]
fn grf_008_pipeline_refreshes_independent_proof_while_extraction_waits() {
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let publish = |label: &str| {
        let body = format!("测试样本·虚拟数据 {label}\ninitial_password = Synthetic-{label}-u7!");
        let note = command(&engine, "note.add", json!({"text":body,"no_parse":true}));
        let doc = note["document_id"].as_str().unwrap();
        graph::stage_paragraphs(&session, doc, 1, false, &[&body]);
        command(
            &engine,
            "pipeline.run",
            json!({"segment":["extract","graph"]}),
        );
        doc.to_owned()
    };
    let remove_dictionary = || {
        let result = command(
            &engine,
            "dict.remove",
            json!({"id":"example.risk-regression","from_project":true}),
        );
        assert_eq!(result["removed"], true);
    };
    let finding_ids = |doc: &str| {
        command(&engine, "finding.list", json!({"doc":doc}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect::<std::collections::BTreeSet<_>>()
    };

    change_risk_dictionary(&session);
    let old = publish("old");
    command(&engine, "pipeline.run", json!({}));
    let old_ids = finding_ids(&old);
    assert_eq!(old_ids.len(), 2);

    remove_dictionary();
    let current = publish("current");
    command(
        &engine,
        "pipeline.run",
        json!({"segment":["index","graph"]}),
    );
    assert_eq!(risk_row(&engine)["pending"], 1);
    assert!(finding_ids(&current).is_empty());

    change_risk_dictionary(&session);
    remove_dictionary();
    let status = command(&engine, "pipeline.status", json!({}));
    let segments = status["segments"].as_array().unwrap();
    let row = |segment: &str| {
        segments
            .iter()
            .find(|row| row["segment"] == segment)
            .unwrap()
    };
    assert_eq!(row("extract")["done"], 1);
    assert_eq!(row("extract")["pending"], 0);
    let awaiting_reextract = json!([{"condition":"rules_changed","count":1}]);
    assert_eq!(row("extract")["waiting"], awaiting_reextract);
    assert_eq!(row("graph")["done"], 2);
    assert_eq!(row("graph")["pending"], 0);
    assert_eq!(row("index")["state"], "idle");
    assert_eq!(row("risk")["state"], "waiting");

    let result = command(&engine, "pipeline.run", json!({}));
    assert_eq!(
        finding_ids(&current).len(),
        2,
        "旧资料仍等重抽时，普通流水线也应恢复独立资料的两条发现"
    );
    assert_eq!(finding_ids(&old), old_ids);
    assert_eq!(
        command(&engine, "finding.list", json!({"state":["gone"]}))["items"],
        json!([])
    );
    assert_eq!(
        command(&engine, "extract.status", json!({}))["documents_stale"],
        1
    );
    let segments = result["segments"].as_array().unwrap();
    let segment = |name: &str| segments.iter().find(|row| row["segment"] == name).unwrap();
    assert_eq!(segment("extract")["waiting"], awaiting_reextract);
    assert_eq!(segment("risk")["processed"], 1);
}

#[test]
fn grf_008_entity_failure_is_visible_and_retryable_in_pipeline() {
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let entity = "ent_00000000000000000000000000000001";
    let spec = || OpSpec::new(AuditAction::RiskAnalyze, session.via);
    session
        .db
        .write(spec(), |tx| {
            store::enqueue(tx, "entity", entity, "entity_decision")?;
            let queued = store::pending(&tx.query_view(), true, 32, None, None)?;
            store::fail(tx, &queued, "integrity")
        })
        .unwrap();

    let run = command(&engine, "finding.run", json!({}));
    assert_eq!(run["caught_up"], false, "失败的实体决定仍有未完成的工作");
    assert_eq!(run["failed"], 1);
    assert_eq!(risk_row(&engine)["failed"], 1);
    assert_eq!(risk_row(&engine)["state"], "waiting");
    assert_eq!(
        command(&engine, "pipeline.status", json!({}))["caught_up"],
        false
    );
    assert_eq!(
        command(&engine, "pipeline.run", json!({"segment":["risk"]}))["caught_up"],
        false
    );
    assert_eq!(
        command(&engine, "finding.stats", json!({}))["coverage"]["risk"],
        "pending"
    );
    let failures = command(&engine, "pipeline.failures", json!({"segment":"risk"}));
    assert_eq!(failures["items"][0]["reason"], "integrity");
    assert_eq!(failures["items"][0]["job_id"], entity);
    assert_eq!(failures["items"][0]["retryable"], true);
    assert_eq!(
        command(
            &engine,
            "pipeline.retry",
            json!({"segment":"risk","reason":["integrity"]})
        )["requeued"],
        1
    );
    command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    assert_eq!(
        command(&engine, "finding.run", json!({}))["caught_up"],
        true
    );
}

#[test]
fn grf_008_pipeline_isolates_failed_decision_and_audits_partial_batch() {
    // 坏的那份排在前、排在后都要对；机器慢时一片一开始就到点，也一样。
    for (broken_at, slow) in [(0, false), (0, true), (1, true)] {
        isolates_failed_decision(broken_at, slow);
    }
}

fn isolates_failed_decision(broken_at: usize, slow: bool) {
    use crate::commands::pipeline::with_expired_slices;
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let mut documents = [4, 5].map(|n| stage_risk_document(&engine, &session, n));
    // 队列先看登记时刻，再看资料编号：照编号从小到大登记，两样都对得上。
    documents.sort();
    let broken = &documents[broken_at];
    command(&engine, "finding.run", json!({"all":true}));
    let rows = command(&engine, "finding.list", json!({"doc":broken}));
    let id = rows["items"][0]["id"].as_str().unwrap();
    decide(
        &session,
        &runtime.client,
        params(id, FindingDecisionAction::Confirmed, None),
    )
    .unwrap();
    session.db.write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
        tx.execute(
            "UPDATE rsk_decision SET envelope=json_set(envelope,'$.signature','invalid') WHERE finding_id=?1",
            &[id.into()],
        )?;
        for document in &documents {
            store::enqueue(tx, "document", document, "graph_project")?;
        }
        Ok::<_, SqlError>(())
    }).unwrap();

    let earlier = crate::modules::audit::list_events(&session.db)
        .unwrap()
        .len();
    let run = || command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    if slow {
        with_expired_slices(run);
    } else {
        run();
    }
    let failures = command(&engine, "pipeline.failures", json!({"segment":"risk"}));
    assert_eq!(failures["items"].as_array().unwrap().len(), 1);
    assert_eq!(failures["items"][0]["document_id"], broken.as_str());
    assert_eq!(failures["items"][0]["reason"], "integrity");
    assert_eq!(risk_row(&engine)["done"], 1);
    // 机器慢时好的先做成、坏的留给下一片，审计就分成两笔：看这次运行的各笔加起来。
    let mut audited = (0, 0);
    for event in crate::modules::audit::list_events(&session.db)
        .unwrap()
        .into_iter()
        .skip(earlier)
        .filter(|event| event.action == "risk_analyze")
    {
        let Some(detail) = event.detail.filter(|detail| detail["phase"] == "done") else {
            continue;
        };
        if let clairmap_contracts::audit::RiskAnalyzeDetail::Done {
            documents, failed, ..
        } = serde_json::from_value(detail).unwrap()
        {
            audited.0 += documents;
            audited.1 += failed.unwrap_or(0);
        }
    }
    assert_eq!(audited, (1, 1), "坏的在第 {broken_at} 位，慢：{slow}");
}

#[test]
fn grf_008_fresh_batch_matches_individual_finding_writes() {
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let mut first = draft();
    first.evidence.push(evidence("doc_001"));
    let mut second = draft();
    second.id = "fnd_f0000000000000000000000000000001".into();
    second.evidence.push(evidence("doc_002"));
    second.canonical_entity = Some("ent_00000000000000000000000000000001".into());
    let drafts = [&first, &second];
    session
        .db
        .write(
            OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
            |tx| {
                assert_eq!(store::fresh_ids(&tx.query_view(), &drafts)?.len(), 2);
                store::persist_fresh(tx, &drafts, "current")?;
                assert!(store::fresh_ids(&tx.query_view(), &drafts)?.is_empty());
                // 模拟升级前的行内明细，核对重算前后的读取结果。
                tx.execute(
                    "UPDATE rsk_finding SET payload=(SELECT payload FROM rsk_finding_body
                     WHERE finding_id=?1) WHERE id=?1",
                    &[first.id.as_str().into()],
                )?;
                tx.execute(
                    "DELETE FROM rsk_finding_body WHERE finding_id=?1",
                    &[first.id.as_str().into()],
                )?;
                for draft in drafts {
                    assert_eq!(store::persist(tx, draft, "current")?, (false, false));
                }
                let payload = tx
                    .query_view()
                    .query_i64("SELECT count(*) FROM rsk_finding_body", &[])?;
                assert_eq!(payload, 2);
                Ok::<_, Error>(())
            },
        )
        .unwrap();
}

/// 旧版写在主表行里的明细分页搬到明细表：每页之后读到的都不变，搬完不再搬，早有明细的不被盖掉。
#[test]
fn grf_008_inline_payloads_move_page_by_page_without_changing_reads() {
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let spec = || OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id);
    let ids: Vec<_> = (0..300).map(|n| format!("fnd_{n:032x}")).collect();
    session
        .db
        .write(spec(), |tx| {
            for (n, id) in ids.iter().enumerate() {
                let mut finding = draft();
                finding.id.clone_from(id);
                finding.title = format!("第 {n} 条");
                store::persist(tx, &finding, "old")?;
            }
            // 其中一条明细表里已有新的，主表留着旧的；一条明细行已作废。
            tx.execute(
                "UPDATE rsk_finding SET payload=(SELECT payload FROM rsk_finding_body WHERE finding_id=id)",
                &[],
            )?;
            tx.execute(
                "DELETE FROM rsk_finding_body WHERE finding_id NOT IN (?1,?2)",
                &[ids[7].as_str().into(), ids[8].as_str().into()],
            )?;
            tx.execute(
                "UPDATE rsk_finding_body SET payload=json_set(payload,'$.title','已更新') WHERE finding_id=?1",
                &[ids[7].as_str().into()],
            )?;
            tx.execute(
                "UPDATE rsk_finding_body SET payload='{\"作废\":1}',deleted=1 WHERE finding_id=?1",
                &[ids[8].as_str().into()],
            )?;
            Ok::<_, Error>(())
        })
        .unwrap();
    let read = || {
        session
            .db
            .read(|view| {
                ids.iter()
                    .map(|id| {
                        let row = store::finding(view, id)?.unwrap();
                        Ok((row.raw, row.fingerprint, row.active, row.first, row.last))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap()
    };
    let before = read();
    assert!(before[7].0.contains("已更新") && before[8].0.contains("第 8 条"));
    let mut pages = 0;
    while session
        .db
        .write(spec(), store::move_inline_payloads)
        .unwrap()
    {
        pages += 1;
        assert_eq!(read(), before);
        assert!(session.db.read(store::inline_payloads_left).unwrap());
    }
    assert_eq!(pages, 3);
    assert!(!session.db.read(store::inline_payloads_left).unwrap());
    let inline = session
        .db
        .read(|view| view.query_i64("SELECT count(*) FROM rsk_finding WHERE payload<>'{}'", &[]))
        .unwrap();
    assert_eq!((inline, read()), (0, before));
}

/// 旧版把整份排除统计存在项目状态里。第一次写风险时清掉，发现、排除明细与读到的排除数都不变；
/// 没写成的那次，旧统计原样还在。
#[test]
fn grf_008_first_write_clears_legacy_exclusions_and_changes_nothing_else() {
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let docs: Vec<_> = (1..4)
        .map(|index| stage_risk_document(&engine, &session, index))
        .collect();
    // 只有示例账号口令的一份，要记进排除。
    let body = "示例：username=example password=example";
    let note = command(&engine, "note.add", json!({"text":body,"no_parse":true}));
    let example = note["document_id"].as_str().unwrap().to_owned();
    graph::stage_paragraphs(&session, &example, 1, false, &[body]);
    command(
        &engine,
        "pipeline.run",
        json!({"segment":["extract","graph"]}),
    );
    let spec = || OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id);
    let snapshot = || {
        let mut rows = session
            .db
            .write(spec(), |tx| {
                let mut rows = finding_rows(tx, 0);
                // 首次出现时间留着，主表的“这次写的”在两轮里都为假。
                rows.extend(tx.query_view().query_all(
                    "SELECT json_array(scope_key,subject_kind,subject_id,reason,count) FROM rsk_exclusion_scope
                     UNION ALL SELECT json_array(reason,total) FROM rsk_project_exclusion_totals ORDER BY 1",
                    &[],
                    |row| row.get_text(0),
                )?);
                Ok::<_, Error>(rows)
            })
            .unwrap();
        let mut shown = vec![
            command(&engine, "finding.stats", json!({})),
            command(&engine, "finding.list", json!({})),
        ];
        for doc in docs.iter().chain([&example]) {
            shown.push(command(&engine, "finding.stats", json!({"doc":doc})));
        }
        // 每次重算都会刷新最近时间，其余要一样。
        for row in rows.iter_mut().filter(|row| row.starts_with("[\"e\"")) {
            let mut value: serde_json::Value = serde_json::from_str(row).unwrap();
            value[6].take();
            *row = value.to_string();
        }
        for value in &mut shown {
            for item in value["items"].as_array_mut().into_iter().flatten() {
                item.as_object_mut().unwrap().remove("last_seen");
            }
        }
        (rows, shown)
    };
    command(&engine, "finding.run", json!({"all":true}));
    let before = snapshot();
    assert!(
        before.0.iter().any(|row| row.contains("example")),
        "{:?}",
        before.0
    );
    assert!(before.0.iter().any(|row| row.starts_with("[\"f\"")));

    let legacy: std::collections::BTreeMap<_, _> = (0..5_000)
        .map(|n| (format!("ent_{n:032x}"), json!({"rejected":n + 1})))
        .collect();
    let legacy = serde_json::to_string(&legacy).unwrap();
    let kept = |text: &str| {
        session
            .db
            .read(|view| {
                view.query_i64(
                    "SELECT count(*) FROM rsk_state WHERE entity_exclusions=?1 AND exclusions<>'{}'",
                    &[text.into()],
                )
            })
            .unwrap()
            == 1
    };
    session
        .db
        .write(spec(), |tx| {
            tx.execute(
                "UPDATE rsk_state SET exclusions='{\"below_threshold\":7}',entity_exclusions=?1",
                &[legacy.as_str().into()],
            )?;
            Ok::<_, Error>(())
        })
        .unwrap();
    let stopped = session.db.write(spec(), |tx| {
        store::clear_legacy_exclusions(tx)?;
        Err::<(), _>(Error::Busy)
    });
    assert!(stopped.is_err());
    assert!(kept(&legacy), "没写成时旧统计要原样留着");

    command(&engine, "finding.run", json!({"all":true}));
    let cleared = session
        .db
        .read(|view| {
            view.query_i64(
                "SELECT count(*) FROM rsk_state WHERE exclusions='{}' AND entity_exclusions='{}'",
                &[],
            )
        })
        .unwrap();
    assert_eq!(cleared, 1);
    let after = snapshot();
    assert_eq!(after.0, before.0);
    assert_eq!(after.1, before.1);
}

/// 只写有出入的排除行，留下的行与项目合计要和整批重写相同。
#[test]
fn grf_008_exclusions_keep_unchanged_rows_and_totals() {
    use clairmap_rules::risk::ScopedExclusion;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let scope = |n: usize| format!("e:ent_{n:032x}");
    let item = |reason, entity: usize| ScopedExclusion {
        reason,
        documents: ["doc_1".to_owned()].into(),
        entities: [format!("ent_{entity:032x}")].into(),
    };
    let scopes: std::collections::BTreeSet<_> = (0..6).map(scope).collect();
    let mut exclusions: std::collections::BTreeMap<_, _> = (0..5)
        .map(|n| (scope(n), vec![item(ExclusionReason::ExampleOnly, n)]))
        .collect();
    let write = |exclusions: &std::collections::BTreeMap<_, _>, clear: bool| {
        session
            .db
            .write(
                OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
                |tx| {
                    store::initialize_totals(tx)?;
                    if clear {
                        tx.execute("DELETE FROM rsk_exclusion_scope", &[])?;
                    }
                    store::update_exclusions(tx, &scopes, exclusions)?;
                    let rows = tx.query_view().query_all(
                        "SELECT json_array(scope_key,subject_kind,subject_id,reason,count) FROM rsk_exclusion_scope
                         UNION ALL SELECT json_array(reason,total) FROM rsk_project_exclusion_totals ORDER BY 1",
                        &[],
                        |row| row.get_text(0),
                    )?;
                    Ok::<_, Error>(rows)
                },
            )
            .unwrap()
    };
    assert!(!write(&exclusions, false).is_empty());
    // 一处少了、一处加倍、一处换了对象、一处新增，其余没变。
    exclusions.remove(&scope(0));
    exclusions
        .get_mut(&scope(1))
        .unwrap()
        .push(item(ExclusionReason::ExampleOnly, 1));
    exclusions.insert(scope(2), vec![item(ExclusionReason::ExampleOnly, 7)]);
    exclusions.insert(scope(5), vec![item(ExclusionReason::ExampleOnly, 5)]);
    let kept = write(&exclusions, false);
    assert_eq!(kept, write(&exclusions, true));
}

/// 库里所有发现的内容。时间只留“首次出现”与“是不是这次写的”，两次写入才好比。
fn finding_rows(tx: &crate::infra::db::Tx<'_>, now: i64) -> Vec<String> {
    let mut rows = Vec::new();
    for sql in [
        "SELECT json_array('f',id,canonical_id,anchor_kind,anchor_key,finding_type,rule,severity,score,band,
           display_state,accepted_until,active,model_only,fingerprint,payload,last_seen=?1,
           CASE WHEN created_hlc=?1 THEN 'now' ELSE created_hlc END,deleted) FROM rsk_finding ORDER BY id",
        "SELECT json_array('b',finding_id,payload,CASE WHEN created_hlc=?1 THEN 'now' ELSE created_hlc END,deleted)
         FROM rsk_finding_body ORDER BY finding_id",
        "SELECT json_array('e',finding_id,reference_key,document_id,payload,
           CASE WHEN created_hlc=?1 THEN 'now' ELSE created_hlc END,
           CASE WHEN last_seen=?1 THEN 'now' ELSE last_seen END,absent,deleted)
         FROM rsk_finding_evidence ORDER BY finding_id,reference_key",
        "SELECT json_array('s',finding_id,entity_id,role,client_asset,
           CASE WHEN created_hlc=?1 THEN 'now' ELSE created_hlc END,deleted)
         FROM rsk_finding_subject ORDER BY finding_id,entity_id,role",
        "SELECT json_array('t',finding_type,severity,band,display_state,expiry,total)
         FROM rsk_finding_totals WHERE ?1=?1 ORDER BY finding_type,severity,band,display_state,expiry",
    ] {
        rows.extend(
            tx.query_view()
                .query_all(sql, &[now.into()], |row| row.get_text(0))
                .unwrap(),
        );
    }
    rows
}

/// 成批更新旧发现与逐条更新，写出的库内容、计数与首次出现时间都要相同；中途出错整批不留。
#[test]
fn grf_008_known_findings_written_in_bulk_match_one_by_one() {
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let spec = || OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id);
    let id = |n: usize| format!("fnd_{n:032x}");
    let subject = |n: usize, role, client_asset| ImpactRef {
        id: format!("ent_{n:032x}"),
        entity_type: Some(clairmap_contracts::ontology::EntityType::Account),
        role,
        client_asset,
    };
    let base = |n: usize| {
        let mut finding = draft();
        finding.id = id(n);
        finding.evidence = (0..n % 5 + 1)
            .map(|k| evidence(&format!("doc_{k}")))
            .collect();
        finding.impact = (0..n % 4)
            .map(|k| subject(k, ImpactRole::Account, k % 2 == 0))
            .collect();
        finding
    };
    // 150 条跨过一页。
    let old: Vec<_> = (0..150).map(base).collect();
    session
        .db
        .write(spec(), |tx| {
            store::initialize_totals(tx)?;
            for finding in &old {
                store::persist(tx, finding, "old")?;
            }
            // 已撤下的、明细还在主表行内的、归到别的发现名下的旧行。
            for n in (0..150).step_by(13) {
                store::retire(tx, &id(n))?;
            }
            for n in (1..150).step_by(17) {
                tx.execute(
                    "UPDATE rsk_finding SET payload=(SELECT payload FROM rsk_finding_body WHERE finding_id=?1)
                     WHERE id=?1",
                    &[id(n).as_str().into()],
                )?;
                tx.execute(
                    "DELETE FROM rsk_finding_body WHERE finding_id=?1",
                    &[id(n).as_str().into()],
                )?;
            }
            // 旧版写的证据行没有离开标记；其中几条还有早先撤下的、等着读回来的。
            for n in (0..150).step_by(3) {
                tx.execute(
                    "UPDATE rsk_finding_evidence SET absent=NULL WHERE finding_id=?1",
                    &[id(n).as_str().into()],
                )?;
            }
            for n in (0..150).step_by(8) {
                tx.execute(
                    "INSERT OR IGNORE INTO rsk_finding_evidence(finding_id,reference_key,document_id,payload,
                       last_seen,created_by,created_hlc,updated_by,updated_hlc,deleted,absent)
                     SELECT finding_id,'location:gone','doc_gone',?3,
                       last_seen-(?2%3),created_by,created_hlc,created_by,created_hlc,1,absent
                     FROM rsk_finding_evidence WHERE finding_id=?1 LIMIT 1",
                    &[
                        id(n).as_str().into(),
                        (n as i64).into(),
                        store::encode(&evidence("doc_gone"))?.as_str().into(),
                    ],
                )?;
            }
            for (from, to) in [(20, 21), (40, 200)] {
                tx.execute(
                    "UPDATE rsk_finding SET canonical_id=?2 WHERE id=?1",
                    &[id(from).as_str().into(), id(to).as_str().into()],
                )?;
            }
            Ok::<_, Error>(())
        })
        .unwrap();
    for (n, action, reason) in [
        (30, "fixed", Some("rotated")),
        (31, "fixed", Some("rotated")),
        (32, "false_positive", Some("test_data")),
        (33, "confirmed", None),
    ] {
        let mut params = json!({"id":[id(n)],"as":action});
        if let Some(reason) = reason {
            params["reason"] = reason.into();
        }
        let params = serde_json::from_value(params).unwrap();
        decision::decide(&session, &runtime.client, params).unwrap();
    }

    let mut new: Vec<_> = (0..160).map(base).collect();
    for (n, finding) in new.iter_mut().enumerate() {
        if n % 2 == 0 {
            finding.title = format!("改过的标题 {n}");
        }
        if n % 3 == 0 {
            finding.severity.level = Severity::High;
            finding.score.score = 7.3 + n as f32 / 100.0;
        }
        if n % 4 == 0 {
            finding.evidence.remove(0);
        }
        // 31 号没有新证据，30 号有：前者仍是已修复，后者变成复发。
        if n % 5 == 0 {
            finding.evidence.push(evidence("doc_new"));
        }
        if n % 7 == 0 {
            finding.impact.reverse();
            finding.impact.truncate(1);
            finding.impact.push(subject(9, ImpactRole::Target, true));
            finding.impact.push(subject(9, ImpactRole::Target, false));
        }
        if n % 11 == 0 {
            finding.canonical_entity = Some(format!("ent_{n:032x}"));
        }
    }
    // 带别名的与证据重复的留给逐条写。
    new[50].aliases.push(id(300));
    let repeated = new[51].evidence[0].clone();
    new[51].evidence.push(repeated);
    let drafts: Vec<_> = new.iter().collect();

    let run = |bulk: bool| {
        let mut seen = None;
        let stopped = session.db.write(spec(), |tx| {
            let mut counts = (0, 0);
            let updated = if bulk {
                super::run::update_known(
                    tx,
                    &session.id,
                    &runtime.client,
                    &drafts,
                    store::encode_drafts(&drafts)?,
                    "new",
                )?
            } else {
                Default::default()
            };
            for finding in &drafts {
                let (created, changed) = match updated.get(finding.id.as_str()) {
                    Some(row) => (false, row.changed),
                    None => {
                        let result = store::persist(tx, finding, "new")?;
                        if !result.0 || !finding.aliases.is_empty() {
                            decision::refresh(tx, &session.id, &finding.id, &runtime.client)?;
                        }
                        result
                    }
                };
                counts.0 += u32::from(created);
                counts.1 += u32::from(changed);
            }
            let kept = finding_rows(tx, tx.hlc_packed());
            // 接着撤下一批：在用的、早已撤下的、归到别的发现名下的、有处置的和不存在的。
            let gone: std::collections::BTreeSet<_> = (18..45).chain([200, 999]).map(id).collect();
            let retired = if bulk {
                store::retire_many(tx, &gone)?
            } else {
                let mut count = 0;
                for id in &gone {
                    count += u64::from(store::retire(tx, id)?);
                }
                count
            };
            seen = Some((
                (counts, retired),
                updated.len(),
                kept,
                finding_rows(tx, tx.hlc_packed()),
            ));
            Err::<(), _>(Error::Busy)
        });
        assert!(seen.is_some(), "{bulk} {stopped:?}");
        seen.unwrap()
    };
    let before = session
        .db
        .write(spec(), |tx| Ok::<_, Error>(finding_rows(tx, 0)))
        .unwrap();
    let (counts, _, single, single_gone) = run(false);
    let (bulk_counts, bulk_len, bulk, bulk_gone) = run(true);
    // 证据编号变了的与旧版要认回的走逐条。
    assert!(bulk_len > 50, "{bulk_len} 条走了成批");
    assert_eq!(bulk_counts, counts);
    assert!(counts.1 > 20, "撤下 {} 条", counts.1);
    assert_eq!(bulk_gone, single_gone);
    assert_eq!(bulk.len(), single.len());
    for (bulk, single) in bulk.iter().zip(&single) {
        assert_eq!(bulk, single);
    }
    for (n, state) in [(30, "recurred"), (31, "fixed"), (32, "false_positive")] {
        let row = bulk
            .iter()
            .find(|row| row.starts_with(&format!("[\"f\",\"{}\"", id(n))));
        assert!(row.unwrap().contains(state), "{n} {row:?}");
    }
    // 两次都在最后一步放弃，库里一点没动。
    let after = session
        .db
        .write(spec(), |tx| Ok::<_, Error>(finding_rows(tx, 0)))
        .unwrap();
    assert_eq!(after, before);
}

#[test]
fn grf_008_asset_only_document_advances_risk_coverage() {
    use crate::{
        infra::ids::HmacIds,
        modules::graph,
        risk_read::{RiskRules, RiskSnapshot},
    };
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let body = "测试样本·虚拟数据。巡检地址 192.0.2.40:8443/tcp。";
    let note = command(&engine, "note.add", json!({"text":body,"no_parse":true}));
    let id = note["document_id"].as_str().unwrap().to_owned();
    graph::stage_paragraphs(&session, &id, 1, false, &[body]);
    command(
        &engine,
        "pipeline.run",
        json!({"segment":["extract","graph"]}),
    );
    assert_eq!(risk_row(&engine)["pending"], 1);
    runtime
        .global
        .read(|global| {
            Ok(session.db.read(|view| {
                assert!(!crate::modules::extract::graph_mentions(view, &id, 100)?.is_empty());
                let rules = RiskRules::load(global, view)?;
                let ids = HmacIds::new(session.keys.id_key());
                let snapshot =
                    RiskSnapshot::load(view, global, &ids, std::slice::from_ref(&id), || false)
                        .unwrap();
                snapshot.with_facts(rules.dictionaries(), |reader| {
                    assert_eq!(reader.facts().documents.len(), 1);
                    assert!(reader.facts().mentions.is_empty());
                });
                Ok(())
            }))
        })
        .unwrap()
        .unwrap();
    command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    let risk = risk_row(&engine);
    assert_eq!(risk["done"], 1);
    assert_eq!(risk["pending"], 0);
    assert_eq!(
        command(&engine, "finding.list", json!({}))["items"],
        json!([])
    );
}

#[test]
fn grf_008_pipeline_waits_for_backfill_and_stale_approval_but_processes_new_documents() {
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let old = stage_risk_document(&engine, &session, 1);
    assert_eq!(risk_row(&engine)["pending"], 1);

    // 模拟升级时图谱已发布、风险队列与资料摘要尚未建立。
    let spec = || OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id);
    session
        .db
        .write(spec(), |tx| {
            tx.execute("DELETE FROM rsk_pending", &[])?;
            Ok::<_, SqlError>(())
        })
        .unwrap();
    assert_eq!(
        risk_row(&engine)["waiting"],
        json!([{"condition":"backfill_required","count":1}])
    );
    session
        .db
        .write(spec(), |tx| {
            store::enqueue_plan(tx, &old, "all")?;
            store::set_mode(tx, RiskRunMode::All, "previous", 0)
        })
        .unwrap();

    stage_risk_document(&engine, &session, 2);
    let progress = command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    assert_eq!(progress["segments"][3]["processed"], 1);
    assert_eq!(
        risk_row(&engine)["waiting"],
        json!([{"condition":"backfill_required","count":1}])
    );

    // 显式授权后，即使当次中断，普通后台调用也能续跑。
    let stopped =
        env.engine()
            .with_interrupt(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                true,
            )));
    assert_eq!(
        command(&stopped, "finding.run", json!({"all":true}))["interrupted"],
        true
    );
    command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    assert_eq!(risk_row(&engine)["done"], 2);

    session
        .db
        .write(spec(), |tx| {
            tx.execute(
                "UPDATE rsk_finding SET fingerprint='old' WHERE anchor_kind='entity' AND id IN
            (SELECT finding_id FROM rsk_finding_evidence WHERE document_id=?1)",
                &[old.as_str().into()],
            )?;
            Ok::<_, SqlError>(())
        })
        .unwrap();
    assert_eq!(
        risk_row(&engine)["waiting"],
        json!([{"condition":"rules_changed","count":1}])
    );
    stage_risk_document(&engine, &session, 3);
    command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    assert_eq!(
        risk_row(&engine)["waiting"],
        json!([{"condition":"rules_changed","count":1}])
    );
    assert_eq!(
        command(&stopped, "finding.run", json!({"stale":true}))["interrupted"],
        true
    );
    command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    assert_eq!(risk_row(&engine)["done"], 3);
    assert!(risk_row(&engine)["waiting"].is_null());
}

#[test]
fn grf_008_pipeline_retries_a_risk_failure_with_no_file_name() {
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let doc = stage_risk_document(&engine, &session, 4);
    session
        .db
        .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            let queued = store::pending(&tx.query_view(), true, 32, None, None)?;
            store::fail(tx, &queued, "input_unreadable")
        })
        .unwrap();
    let failures = command(&engine, "pipeline.failures", json!({"segment":"risk"}));
    assert_eq!(failures["items"][0]["document_id"], doc);
    assert_eq!(failures["items"][0]["reason"], "input_unreadable");
    assert!(failures["items"][0]["file_name"].is_null());
    assert_eq!(risk_row(&engine)["failed"], 1);
    assert_eq!(
        command(
            &engine,
            "pipeline.retry",
            json!({"segment":"risk","doc":[doc]})
        )["requeued"],
        1
    );
    assert_eq!(risk_row(&engine)["pending"], 1);
    command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    assert_eq!(risk_row(&engine)["failed"], 0);
    assert_eq!(risk_row(&engine)["done"], 1);
}

#[test]
fn grf_008_shuffled_pipeline_incremental_matches_full_findings_and_evidence() {
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    // 固定种子打乱顺序，让 CI 可重复；每份资料单独发布并消费待办。
    let mut order: Vec<_> = (10..18).collect();
    let mut seed = 0x0423_01adu32;
    for n in (1..order.len()).rev() {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        order.swap(n, seed as usize % (n + 1));
    }
    for n in order {
        stage_risk_document(&engine, &session, n);
        command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    }
    let list = || {
        command(&engine, "finding.list", json!({}))["items"]
            .as_array()
            .unwrap()
            .clone()
    };
    let details = || {
        list()
            .iter()
            .map(|finding| {
                let mut details = command(&engine, "finding.show", json!({"id":finding["id"]}));
                // 重算时间不是检测结果的一部分。
                details["finding"]
                    .as_object_mut()
                    .unwrap()
                    .remove("last_seen");
                for related in details["related"].as_array_mut().unwrap() {
                    related.as_object_mut().unwrap().remove("last_seen");
                }
                (finding["id"].as_str().unwrap().to_owned(), details)
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let incremental = details();
    assert!(incremental.len() >= 3);
    let recomputed = command(&engine, "finding.run", json!({"all":true}));
    assert_eq!(recomputed["documents"], 8);
    assert_eq!(recomputed["findings_changed"], 0);
    assert!(incremental == details(), "发现或证据存在差异");
}

#[test]
fn grf_008_interleaved_publication_deletion_and_history_match_full_detection() {
    use crate::modules::ingest::{self, DocumentVisibility};
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    let run = || command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    let deleted = stage_risk_document(&engine, &session, 10);
    assert!(
        session
            .db
            .read(|view| super::publication_winners(view, &deleted))
            .unwrap()
            .is_some_and(|winners| !winners.is_empty())
    );
    run();
    let history = stage_risk_document(&engine, &session, 13);
    run();
    stage_risk_document(&engine, &session, 16);
    session
        .db
        .write(
            OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
            |tx| {
                ingest::retire_visibility(tx, &deleted, DocumentVisibility::Deleted)?;
                crate::modules::graph::invalidate_removed_document(tx, &deleted)?;
                Ok::<_, SqlError>(())
            },
        )
        .unwrap();
    run();
    session
        .db
        .write(
            OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
            |tx| {
                ingest::retire_visibility(tx, &history, DocumentVisibility::History)?;
                crate::modules::graph::invalidate_historical_document(tx, &history)?;
                Ok::<_, SqlError>(())
            },
        )
        .unwrap();
    stage_risk_document(&engine, &session, 19);
    run();
    runtime
        .global
        .read(|global| {
            session
                .db
                .read(|view| {
                    use crate::infra::ids::HmacIds;
                    use crate::risk_read::{RiskRules, RiskSnapshot};
                    use clairmap_rules::risk::detect;
                    let documents = crate::modules::graph::published_risk_inputs(view)?
                        .into_iter()
                        .map(|(id, _)| id)
                        .collect::<Vec<_>>();
                    let rules = RiskRules::load(global, view)?;
                    let ids = HmacIds::new(session.keys.id_key());
                    let snapshot =
                        RiskSnapshot::load(view, global, &ids, &documents, || false).unwrap();
                    let full = snapshot.with_facts(rules.dictionaries(), |facts| {
                        detect(
                            &rules.pack,
                            facts.facts(),
                            &rules.disabled,
                            &|label, parts| ids.labelled(label, parts),
                        )
                        .unwrap()
                    });
                    assert!(!full.findings.is_empty());
                    for draft in &full.findings {
                        let row = store::finding(view, &draft.id)?.expect("应有对应的增量发现");
                        assert!(row.active);
                        let payload = store::encode(&store::Payload::from(draft))?;
                        assert!(row.raw == payload, "发现内容有差异");
                        let evidence = store::evidence(view, &draft.id, "", 100, true)?;
                        let (mut incremental, mut full) = (Vec::new(), Vec::new());
                        for (_, item, _) in evidence {
                            incremental.push(store::encode(&item)?);
                        }
                        for item in &draft.evidence {
                            full.push(store::encode(item)?);
                        }
                        incremental.sort_unstable();
                        full.sort_unstable();
                        assert!(incremental == full, "证据引用有差异");
                    }
                    let list = store::page(
                        view,
                        &super::Filter::default(),
                        "2026-12-14",
                        clairmap_contracts::finding::FindingSort::Severity,
                        None,
                        100,
                    )?;
                    assert_eq!(list.len(), full.findings.len());
                    Ok(())
                })
                .unwrap();
            Ok(())
        })
        .unwrap();
    let full = command(&engine, "finding.run", json!({"all":true}));
    assert_eq!(full["findings_changed"], 0);
    assert_eq!(full["caught_up"], true);
}

#[test]
fn grf_008_risk_and_disposition_keep_graph_totals_current() {
    use serde_json::json;

    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let session =
        project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
            .unwrap();
    stage_risk_document(&engine, &session, 8);
    let due = || {
        runtime
            .global
            .read(|global| {
                Ok(session
                    .db
                    .read(|view| crate::modules::graph::summary_due(view, global))
                    .unwrap())
            })
            .unwrap()
    };
    assert!(!due());
    command(&engine, "pipeline.run", json!({"segment":["risk"]}));
    assert!(!due());
    let items = command(&engine, "finding.list", json!({}));
    command(
        &engine,
        "finding.decide",
        json!({"id":[items["items"][0]["id"]],"as":"confirmed"}),
    );
    assert!(!due());
}

#[test]
fn grf_008_confirmed_phones_keep_pii_risk_after_model_false_recalculation() {
    let world = World::new();
    let doc = world.add("已确认手机号重算");
    let lines: Vec<_> = (0..10)
        .map(|n| format!("手机：139{:04}{:04}", 2100 + n * 7, 3101 + n * 13))
        .collect();
    world.parse(
        &doc,
        1,
        &lines.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    world.settle();

    let phones = command(
        &world.engine,
        "entity.list",
        json!({"doc":doc,"type":["phone"],"limit":100}),
    );
    let ids: Vec<_> = phones["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids.len(), 10);
    for id in &ids {
        command(&world.engine, "entity.confirm", json!({"id":id}));
    }
    // xtask-allow(R1): 风险门槛测试夹具直接调整 extract 提及置信度。
    world.tamper(&format!(
        // xtask-allow(R1): 风险门槛测试夹具直接调整 extract 提及置信度。
        "UPDATE ext_mention SET confidence=0.10 WHERE document_id='{}' AND entity_type='phone' AND deleted=0",
        doc
    ));
    world.settle();
    let finding = world.id(&doc, "bulk_pii_exposure");
    let before = world.show(&finding)["finding"]["severity"].clone();
    command(&world.engine, "finding.run", json!({"all":true}));
    let after = world.show(&finding)["finding"].clone();
    assert_eq!(after["severity"], before);
    assert_eq!(after["state"], "new");
}
