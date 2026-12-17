use clairmap_contracts::{
    audit::AuditAction, cli::ErrorCode, common::Severity, extract_cmd::ConfidenceBand, finding::*,
};
use clairmap_rules::risk::FindingDraft;
use serde_json::json;

use super::*;
use crate::{
    infra::{db::OpSpec, ids::HmacIds},
    modules::project,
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
                store::complete(tx, Some("old"), Some(0), &Default::default())?;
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
