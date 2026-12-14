//! 风险模块的私有 SQL，只访问 rsk 表。

mod query;
pub(super) use query::{
    Boundary, Count, Finding, affected, counts, envelopes, evidence, finding, marks, page, related,
    since, stale, stale_documents,
};

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::finding::*;
use clairmap_rules::risk::{Detection, ExclusionCounts, FindingDraft};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::Error;
use crate::infra::db::{Query, SqlError, Tx};

pub(super) fn encode(value: &impl Serialize) -> Result<String, SqlError> {
    let mut value = serde_json::to_value(value).map_err(|_| SqlError::row_shape(0))?;
    value.sort_all_objects();
    serde_json::to_string(&value).map_err(|_| SqlError::row_shape(0))
}

pub(super) fn decode<T: DeserializeOwned>(value: &str) -> Result<T, SqlError> {
    serde_json::from_str(value).map_err(|_| SqlError::row_shape(0))
}

#[derive(Serialize, Deserialize)]
pub(super) struct Payload {
    pub subkind: String,
    pub title: String,
    pub remediation: String,
    pub severity: SeverityDetails,
    pub confidence: FindingConfidence,
    pub score: RiskScore,
    pub impact: Vec<ImpactRef>,
    pub evidence_counts: Vec<EvidenceCount>,
    pub evidence_count: u64,
    pub document_count: u64,
    pub impact_count: u64,
    pub truncated: bool,
    #[serde(default)]
    pub example_only: bool,
}

impl From<&FindingDraft> for Payload {
    fn from(draft: &FindingDraft) -> Self {
        Self {
            subkind: draft.subkind.clone(),
            title: draft.title.clone(),
            remediation: draft.remediation.clone(),
            severity: draft.severity.clone(),
            confidence: draft.confidence.clone(),
            score: draft.score.clone(),
            impact: draft.impact.clone(),
            evidence_counts: draft.evidence_counts.clone(),
            evidence_count: draft.evidence_count,
            document_count: draft.document_count,
            impact_count: draft.impact_count,
            truncated: draft.truncated,
            example_only: draft.example_only,
        }
    }
}

pub(super) struct Pending {
    pub kind: String,
    pub id: String,
    pub stale: bool,
    pub stamp: i64,
}

// 授权的重算计划随规则指纹失效。上游提交登记的工作始终可以推进。
const ELIGIBLE: &str = "(reason NOT IN ('all','stale') OR ?1)";

pub(super) fn enqueue(tx: &mut Tx<'_>, kind: &str, id: &str, reason: &str) -> Result<(), SqlError> {
    tx.execute(
        "INSERT INTO rsk_pending(kind,scope_id,reason,queued_hlc) VALUES (?1,?2,?3,?4)
         ON CONFLICT(kind,scope_id) DO UPDATE SET reason=excluded.reason,
           queued_hlc=excluded.queued_hlc,error_class=NULL",
        &[
            kind.into(),
            id.into(),
            reason.into(),
            tx.hlc_packed().into(),
        ],
    )?;
    Ok(())
}

pub(super) fn enqueue_plan(tx: &mut Tx<'_>, doc: &str, reason: &str) -> Result<(), SqlError> {
    tx.execute(
        "INSERT INTO rsk_pending(kind,scope_id,reason,queued_hlc) VALUES ('document',?1,?2,?3)
         ON CONFLICT(kind,scope_id) DO UPDATE SET reason=excluded.reason,queued_hlc=excluded.queued_hlc,error_class=NULL
         WHERE rsk_pending.reason IN ('all','stale') AND (rsk_pending.reason<>'all' OR excluded.reason='all')",
        &[doc.into(), reason.into(), tx.hlc_packed().into()],
    )?;
    Ok(())
}

pub(super) fn pending(
    view: &Query<'_>,
    approved: bool,
    limit: u32,
) -> Result<Vec<Pending>, SqlError> {
    view.query_all(
        &format!(
            "SELECT kind,scope_id,reason='stale',queued_hlc FROM rsk_pending
          WHERE {ELIGIBLE} AND error_class IS NULL ORDER BY queued_hlc,kind,scope_id LIMIT ?2"
        ),
        &[approved.into(), limit.into()],
        |row| {
            Ok(Pending {
                kind: row.get_text(0)?,
                id: row.get_text(1)?,
                stale: row.get_i64(2)? != 0,
                stamp: row.get_i64(3)?,
            })
        },
    )
}

pub(super) fn due(view: &Query<'_>, approved: bool) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM rsk_pending WHERE {ELIGIBLE} AND error_class IS NULL)"
        ),
        &[approved.into()],
    )? != 0)
}

pub(super) fn discard_plan(tx: &mut Tx<'_>, reason: &str) -> Result<(), SqlError> {
    tx.execute("DELETE FROM rsk_pending WHERE reason=?1", &[reason.into()])?;
    Ok(())
}

pub(super) fn has_plan(view: &Query<'_>, mode: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM rsk_pending WHERE reason=?1)",
        &[mode.into()],
    )? != 0)
}

pub(super) fn remove_pending(tx: &mut Tx<'_>, pending: &Pending) -> Result<(), SqlError> {
    tx.execute(
        "DELETE FROM rsk_pending WHERE kind=?1 AND scope_id=?2 AND queued_hlc=?3",
        &[
            pending.kind.as_str().into(),
            pending.id.as_str().into(),
            pending.stamp.into(),
        ],
    )?;
    Ok(())
}

pub(super) fn pending_counts(view: &Query<'_>) -> Result<(u64, u64), SqlError> {
    view.query_row(
        "SELECT count(*) FILTER(WHERE error_class IS NULL),
        count(*) FILTER(WHERE error_class IS NOT NULL) FROM rsk_pending",
        &[],
        |row| Ok((row.get_i64(0)? as u64, row.get_i64(1)? as u64)),
    )
}

pub(super) struct State {
    pub fingerprint: Option<String>,
    pub mode: Option<String>,
    pub target_fingerprint: Option<String>,
}

impl State {
    pub(super) fn approved(&self, fingerprint: &str) -> bool {
        self.target_fingerprint.as_deref() == Some(fingerprint)
    }
}

pub(super) fn state(view: &Query<'_>) -> Result<State, SqlError> {
    view.query_row(
        "SELECT fingerprint,mode,target_fingerprint FROM rsk_state WHERE key='project'",
        &[],
        |row| {
            Ok(State {
                fingerprint: row.get_opt_text(0)?,
                mode: row.get_opt_text(1)?,
                target_fingerprint: row.get_opt_text(2)?,
            })
        },
    )
}

pub(super) fn set_mode(
    tx: &mut Tx<'_>,
    mode: RiskRunMode,
    fingerprint: &str,
    graph_generation: i64,
) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE rsk_state SET mode=?1,target_fingerprint=?2,target_graph_generation=?3 WHERE key='project'",
        &[mode.as_str().into(), fingerprint.into(), graph_generation.into()],
    )?;
    Ok(())
}

pub(super) fn finish_batch(
    tx: &mut Tx<'_>,
    fingerprint: Option<&str>,
    generation: Option<i64>,
    detection: &Detection,
    clear_plan: bool,
) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE rsk_state SET fingerprint=coalesce(?1,fingerprint),
        mode=CASE WHEN ?5 THEN NULL ELSE mode END,
        target_fingerprint=CASE WHEN ?5 THEN NULL ELSE target_fingerprint END,
        target_graph_generation=CASE WHEN ?5 THEN NULL ELSE target_graph_generation END,
        graph_generation=coalesce(?2,graph_generation),
        exclusions=?3, entity_exclusions=?4, generation=generation+1 WHERE key='project'",
        &[
            fingerprint.into(),
            generation.into(),
            encode(&detection.exclusions)?.as_str().into(),
            encode(&detection.entity_exclusions)?.as_str().into(),
            clear_plan.into(),
        ],
    )?;
    Ok(())
}

pub(super) struct QueueEntry {
    pub document: String,
    pub error: Option<String>,
    pub stamp: i64,
    pub authorized: bool,
}

pub(super) fn document_queue(
    view: &Query<'_>,
    approved: bool,
) -> Result<Vec<QueueEntry>, SqlError> {
    view.query_all(
        &format!("SELECT scope_id,error_class,queued_hlc,{ELIGIBLE} FROM rsk_pending WHERE kind='document'"),
        &[approved.into()],
        |row| Ok(QueueEntry {
            document: row.get_text(0)?,
            error: row.get_opt_text(1)?,
            stamp: row.get_i64(2)?,
            authorized: row.get_i64(3)? != 0,
        }),
    )
}

pub(super) fn retry_document(tx: &mut Tx<'_>, doc: &str) -> Result<bool, SqlError> {
    Ok(tx.execute(
        "UPDATE rsk_pending SET error_class=NULL WHERE kind='document' AND scope_id=?1 AND error_class IS NOT NULL",
        &[doc.into()],
    )? != 0)
}

pub(super) fn exclusions(
    view: &Query<'_>,
    doc: Option<&str>,
    entity: Option<&str>,
) -> Result<ExclusionCounts, SqlError> {
    match (doc, entity) {
        (Some(doc), _) => Ok(view.query_opt("SELECT exclusions FROM rsk_doc_profile WHERE document_id=?1",
            &[doc.into()], |r| decode(&r.get_text(0)?))?.unwrap_or_default()),
        (_, Some(entity)) => view.query_row(
            "SELECT coalesce(json_extract(entity_exclusions, ?1),'{}') FROM rsk_state WHERE key='project'",
            &[format!("$.{entity}").as_str().into()], |r| decode(&r.get_text(0)?)),
        _ => view.query_row("SELECT exclusions FROM rsk_state WHERE key='project'",
            &[], |r| decode(&r.get_text(0)?)),
    }
}

pub(super) fn retry(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE rsk_pending SET error_class=NULL WHERE error_class IS NOT NULL",
        &[],
    )?;
    Ok(())
}

pub(super) fn fail(tx: &mut Tx<'_>, ready: &[Pending], class: &str) -> Result<(), SqlError> {
    for item in ready {
        tx.execute(
            "UPDATE rsk_pending SET error_class=?3,queued_hlc=?4 WHERE kind=?1 AND scope_id=?2 AND queued_hlc=?5 AND error_class IS NULL",
            &[item.kind.as_str().into(), item.id.as_str().into(), class.into(), tx.hlc_packed().into(), item.stamp.into()],
        )?;
    }
    Ok(())
}

pub(super) fn profiles(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT document_id FROM rsk_doc_profile ORDER BY document_id",
        &[],
        |r| r.get_text(0),
    )
}

pub(super) struct Profile {
    pub revision: String,
    pub counts: BTreeMap<String, u64>,
    pub pii: BTreeMap<String, &'static str>,
}

pub(super) fn update_profile(
    tx: &mut Tx<'_>,
    doc: &str,
    profile: Option<&Profile>,
    exclusions: Option<&ExclusionCounts>,
) -> Result<(), SqlError> {
    let prior = tx.query_all(
        "SELECT entity_id FROM rsk_value_ref WHERE document_id=?1",
        &[doc.into()],
        |r| r.get_text(0),
    )?;
    tx.execute(
        "DELETE FROM rsk_value_ref WHERE document_id=?1",
        &[doc.into()],
    )?;
    let mut delta = 0i64;
    for id in prior {
        if tx
            .query_opt(
                "SELECT 1 FROM rsk_value_ref WHERE entity_id=?1 LIMIT 1",
                &[id.as_str().into()],
                |r| r.get_i64(0),
            )?
            .is_none()
        {
            delta -= 1;
        }
    }
    if let Some(profile) = profile {
        let counters = encode(&profile.counts)?;
        let exclusions = exclusions.map(encode).transpose()?;
        tx.execute("INSERT INTO rsk_doc_profile(document_id,input_revision,counters,exclusions) VALUES (?1,?2,?3,?4)
            ON CONFLICT(document_id) DO UPDATE SET input_revision=excluded.input_revision,
                counters=excluded.counters,exclusions=excluded.exclusions",
            &[doc.into(), profile.revision.as_str().into(), counters.as_str().into(),
              exclusions.as_deref().unwrap_or("{}").into()])?;
        for (id, category) in &profile.pii {
            if tx
                .query_opt(
                    "SELECT 1 FROM rsk_value_ref WHERE entity_id=?1 LIMIT 1",
                    &[id.as_str().into()],
                    |r| r.get_i64(0),
                )?
                .is_none()
            {
                delta += 1;
            }
            tx.execute(
                "INSERT INTO rsk_value_ref(entity_id,document_id,category) VALUES (?1,?2,?3)",
                &[id.as_str().into(), doc.into(), (*category).into()],
            )?;
        }
    } else {
        tx.execute(
            "DELETE FROM rsk_doc_profile WHERE document_id=?1",
            &[doc.into()],
        )?;
    }
    if delta != 0 {
        tx.execute(
            "UPDATE rsk_state SET project_pii=project_pii+?1 WHERE key='project'",
            &[delta.into()],
        )?;
    }
    Ok(())
}

pub(super) fn evidence_document(reference: &EvidenceRef) -> Option<&str> {
    match reference {
        EvidenceRef::Mention { document_id, .. }
        | EvidenceRef::ExternalReference { document_id, .. }
        | EvidenceRef::Document { document_id } => Some(document_id),
        EvidenceRef::Relation { .. } => None,
    }
}

fn evidence_key(evidence: &FindingEvidence) -> Result<String, SqlError> {
    let reference = match &evidence.reference {
        EvidenceRef::Mention { mention_id, .. } => format!("mention:{mention_id}"),
        EvidenceRef::Relation { relation_id } => format!("relation:{relation_id}"),
        other => encode(other)?,
    };
    Ok(format!("{}:{reference}", evidence.role.as_str()))
}

pub(super) fn retire(tx: &mut Tx<'_>, id: &str) -> Result<bool, Error> {
    let now = tx.hlc_packed();
    let client = tx.client_id().to_owned();
    let changed = tx.execute(
        "UPDATE rsk_finding SET active=0,
           display_state=CASE WHEN display_state IN ('fixed','recurred') THEN 'fixed' ELSE 'gone' END,
           updated_by=?2,updated_hlc=?3 WHERE canonical_id=?1 AND active=1",
        &[id.into(), client.as_str().into(), now.into()],
    )? > 0;
    tx.execute(
        "UPDATE rsk_finding_evidence SET deleted=1,updated_by=?2,updated_hlc=?3
        WHERE finding_id=?1 AND deleted=0",
        &[id.into(), client.as_str().into(), now.into()],
    )?;
    tx.execute(
        "UPDATE rsk_finding_subject SET deleted=1,updated_by=?2,updated_hlc=?3
        WHERE finding_id=?1 AND deleted=0",
        &[id.into(), client.as_str().into(), now.into()],
    )?;
    Ok(changed)
}

pub(super) fn persist(
    tx: &mut Tx<'_>,
    draft: &FindingDraft,
    fingerprint: &str,
) -> Result<(bool, bool), Error> {
    let now = tx.hlc_packed();
    let client = tx.client_id().to_owned();
    let payload = encode(&Payload::from(draft))?;
    let prior = finding(&tx.query_view(), &draft.id)?;
    let changed = prior
        .as_ref()
        .is_some_and(|row| !row.active || row.fingerprint != fingerprint || row.raw != payload);
    let aliases: BTreeSet<_> = std::iter::once(draft.id.as_str())
        .chain(draft.aliases.iter().map(String::as_str))
        .collect();
    let group = encode(&aliases)?;
    let old_keys: BTreeSet<_> = tx.query_all(
        "SELECT reference_key,payload FROM rsk_finding_evidence WHERE finding_id=?1 AND deleted=0",
        &[draft.id.as_str().into()], |row| Ok((row.get_text(0)?, row.get_text(1)?)),
    )?.into_iter().collect();
    let mut current_keys = BTreeSet::new();
    let mut current_subjects = BTreeSet::new();
    let detached = tx.query_all(
        "SELECT id FROM rsk_finding WHERE canonical_id=?1
        AND id NOT IN (SELECT value FROM json_each(?2))",
        &[draft.id.as_str().into(), group.as_str().into()],
        |r| r.get_text(0),
    )?;
    for id in detached {
        tx.execute(
            "UPDATE rsk_finding SET canonical_id=id WHERE id=?1",
            &[id.as_str().into()],
        )?;
        retire(tx, &id)?;
    }
    for id in &aliases {
        let anchor = draft.alias_anchors.get(*id).unwrap_or(&draft.anchor.key);
        tx.execute("INSERT INTO rsk_finding(id,canonical_id,anchor_kind,anchor_key,finding_type,rule,severity,score,band,
            display_state,active,model_only,fingerprint,payload,last_seen,created_by,created_hlc)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'new',1,?10,?11,?12,?13,?14,?13)
            ON CONFLICT(id) DO UPDATE SET canonical_id=excluded.canonical_id,anchor_kind=excluded.anchor_kind,
            anchor_key=excluded.anchor_key,finding_type=excluded.finding_type,rule=excluded.rule,severity=excluded.severity,
            score=excluded.score,band=excluded.band,active=1,model_only=excluded.model_only,
            fingerprint=excluded.fingerprint,payload=excluded.payload,last_seen=excluded.last_seen,
            updated_by=excluded.created_by,updated_hlc=excluded.created_hlc",
            &[(*id).into(), draft.id.as_str().into(), draft.anchor.kind.as_str().into(), anchor.as_str().into(),
              draft.finding_type.as_str().into(), draft.rule.as_str().into(), (draft.severity.level as i64).into(),
              f64::from(draft.score.score).into(), enum_code(&draft.confidence.band)?.as_str().into(),
              draft.model_only.into(), fingerprint.into(), payload.as_str().into(), now.into(), client.as_str().into()])?;
    }
    for evidence in &draft.evidence {
        let key = evidence_key(evidence)?;
        let document = evidence_document(&evidence.reference);
        let data = encode(evidence)?;
        let first = tx
            .query_opt(
                "SELECT min(created_hlc) FROM rsk_finding_evidence WHERE reference_key=?1 AND
             finding_id IN (SELECT value FROM json_each(?2))",
                &[key.as_str().into(), group.as_str().into()],
                |r| r.get_opt_i64(0),
            )?
            .flatten()
            .unwrap_or(now);
        tx.execute("INSERT INTO rsk_finding_evidence(finding_id,reference_key,document_id,payload,last_seen,created_by,created_hlc)
            VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(finding_id,reference_key) DO UPDATE SET
            payload=excluded.payload,document_id=excluded.document_id,last_seen=excluded.last_seen,
            updated_by=excluded.created_by,updated_hlc=excluded.last_seen,deleted=0",
            &[draft.id.as_str().into(), key.as_str().into(), document.into(), data.as_str().into(),
              now.into(), client.as_str().into(), first.into()])?;
        current_keys.insert((key, data));
    }
    let live_keys = encode(&current_keys.iter().map(|(k, _)| k).collect::<BTreeSet<_>>())?;
    tx.execute("UPDATE rsk_finding_evidence SET deleted=1,updated_by=?2,updated_hlc=?3
        WHERE finding_id=?1 AND deleted=0 AND reference_key NOT IN (SELECT value FROM json_each(?4))",
        &[draft.id.as_str().into(), client.as_str().into(), now.into(), live_keys.as_str().into()])?;
    for item in &draft.impact {
        if item.entity_type.is_some() {
            let id = &item.id;
            current_subjects.insert((id.as_str(), item.role.as_str(), item.client_asset));
        }
    }
    if let Some(id) = draft.canonical_entity.as_deref() {
        current_subjects.insert((id, "subject", true));
    }
    let subject_keys = encode(&current_subjects)?;
    tx.execute(
        "UPDATE rsk_finding_subject SET deleted=1,updated_by=?2,updated_hlc=?3
        WHERE finding_id=?1 AND deleted=0 AND NOT EXISTS (SELECT 1 FROM json_each(?4) j
            WHERE json_extract(j.value,'$[0]')=entity_id AND json_extract(j.value,'$[1]')=role)",
        &[
            draft.id.as_str().into(),
            client.as_str().into(),
            now.into(),
            subject_keys.as_str().into(),
        ],
    )?;
    for (id, role, client_asset) in current_subjects {
        tx.execute("INSERT INTO rsk_finding_subject(finding_id,entity_id,role,client_asset,created_by,created_hlc)
            VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(finding_id,entity_id,role) DO UPDATE SET
            client_asset=excluded.client_asset,updated_by=excluded.created_by,updated_hlc=excluded.created_hlc,deleted=0",
            &[draft.id.as_str().into(), id.into(), role.into(), client_asset.into(), client.as_str().into(), now.into()])?;
    }
    Ok((
        prior.is_none(),
        changed || prior.is_some() && old_keys != current_keys,
    ))
}

pub(super) fn enum_code(value: &impl Serialize) -> Result<String, SqlError> {
    crate::infra::db::enum_text(value).ok_or_else(|| SqlError::row_shape(0))
}

pub(super) fn set_display(
    tx: &mut Tx<'_>,
    id: &str,
    state: FindingState,
    until: Option<&str>,
) -> Result<(), SqlError> {
    let client = tx.client_id().to_owned();
    tx.execute(
        "UPDATE rsk_finding SET display_state=?2,accepted_until=?3,updated_by=?4,updated_hlc=?5
        WHERE canonical_id=?1 AND (display_state<>?2 OR accepted_until IS NOT ?3)",
        &[
            id.into(),
            state.as_str().into(),
            until.into(),
            client.as_str().into(),
            tx.hlc_packed().into(),
        ],
    )?;
    Ok(())
}

pub(super) fn sequence(view: &Query<'_>, client: &str) -> Result<u64, SqlError> {
    let (count, max) = view.query_row(
        "SELECT count(*),coalesce(max(seq),0) FROM rsk_decision WHERE client_id=?1",
        &[client.into()],
        |r| Ok((r.get_i64(0)?, r.get_i64(1)?)),
    )?;
    if count != max {
        return Err(SqlError::row_shape(0));
    }
    Ok(max as u64)
}

pub(super) fn append_decision(
    tx: &mut Tx<'_>,
    decision: &FindingDecisionEnvelope,
    target: &str,
) -> Result<(), SqlError> {
    let envelope = encode(decision)?;
    tx.execute("INSERT INTO rsk_decision(id,finding_id,client_id,seq,hlc,envelope) VALUES (?1,?2,?3,?4,?5,?6)",
        &[decision.id.as_str().into(), target.into(), decision.client_id.as_str().into(),
          (decision.seq as i64).into(), tx.hlc_packed().into(), envelope.as_str().into()])?;
    Ok(())
}
