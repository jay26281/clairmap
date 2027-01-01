//! 风险模块的私有 SQL，只访问 rsk 表。

mod bulk;
mod carry;
mod counted;
mod query;
pub(super) use bulk::{
    Encoded, Updated, encode_drafts, inline_payloads_left, move_inline_payloads, persist_many,
    retire_many, unchanged_ids,
};
pub(super) use carry::{
    History, augment_mention_aliases, mark_absent, retain_password_note_account_ids,
};
pub(super) use counted::{CountPlan, apply_count, count_project, forget_document, prepare_count};
pub(super) use query::{
    Boundary, Count, Finding, affected, counts, envelopes, evidence, finding, finding_dependencies,
    identities, marks, page, related, since, stale, stale_documents, unplaced, with_new_evidence,
};

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::finding::*;
use clairmap_rules::risk::{
    CountedValue, ExclusionCounts, FindingDraft, PiiMembers, PiiSummary, PiiTotals, ScopedExclusion,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::Error;
use crate::infra::db::{Query, SqlError, Tx, meta_get, meta_set};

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

#[derive(Clone)]
pub(super) struct Pending {
    pub kind: String,
    pub id: String,
    pub stale: bool,
    pub planned: bool,
    pub stamp: i64,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct QueuePosition {
    stamp: i64,
    kind: String,
    id: String,
}

impl Pending {
    pub(super) fn position(&self) -> QueuePosition {
        QueuePosition {
            stamp: self.stamp,
            kind: self.kind.clone(),
            id: self.id.clone(),
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ScanCheckpoint {
    pub after: Option<QueuePosition>,
    pub single_next: bool,
}

/// 后台算完、用户还没看到的“只核了处数”的发现，编号到记下的时刻。
const COUNT_ONLY: &str = "rsk_count_only_v1";

/// 之后又处置过的，说明用户已经看过，不再提。
pub(super) fn count_only_notice(view: &Query<'_>) -> Result<BTreeMap<String, i64>, SqlError> {
    let Some(text) = meta_get(view, COUNT_ONLY)?.filter(|text| !text.is_empty()) else {
        return Ok(BTreeMap::new());
    };
    let mut output: BTreeMap<String, i64> = decode(&text)?;
    let decided = view.query_all(
        "SELECT j.key FROM json_each(?1) j WHERE EXISTS(
           SELECT 1 FROM rsk_decision d WHERE d.finding_id=j.key AND d.hlc>j.value)",
        &[text.as_str().into()],
        |row| row.get_text(0),
    )?;
    for id in decided {
        output.remove(&id);
    }
    Ok(output)
}

pub(super) fn add_count_only_notice(
    tx: &mut Tx<'_>,
    ids: &BTreeSet<String>,
) -> Result<(), SqlError> {
    if ids.is_empty() {
        return Ok(());
    }
    let now = tx.hlc_packed();
    let mut notice = count_only_notice(&tx.query_view())?;
    notice.extend(ids.iter().map(|id| (id.clone(), now)));
    meta_set(tx, COUNT_ONLY, &encode(&notice)?)?;
    Ok(())
}

/// 手动重算的回执接过去，之后不再提。
pub(super) fn take_count_only_notice(tx: &mut Tx<'_>) -> Result<Vec<String>, SqlError> {
    let notice = count_only_notice(&tx.query_view())?;
    meta_set(tx, COUNT_ONLY, "")?;
    Ok(notice.into_keys().collect())
}

const SCAN_CHECKPOINT: &str = "rsk_pipeline_scan_v1";

pub(super) fn scan_checkpoint(view: &Query<'_>) -> Result<ScanCheckpoint, SqlError> {
    Ok(meta_get(view, SCAN_CHECKPOINT)?
        .as_deref()
        .map(decode)
        .transpose()?
        .unwrap_or_default())
}

pub(super) fn save_scan_checkpoint(
    tx: &mut Tx<'_>,
    checkpoint: &ScanCheckpoint,
) -> Result<(), SqlError> {
    meta_set(tx, SCAN_CHECKPOINT, &encode(checkpoint)?)?;
    Ok(())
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
    after: Option<&QueuePosition>,
    waiting: Option<&str>,
) -> Result<Vec<Pending>, SqlError> {
    view.query_all(
        &format!(
            "SELECT kind,scope_id,reason,queued_hlc FROM rsk_pending
          WHERE {ELIGIBLE} AND error_class IS NULL
            AND (queued_hlc,kind,scope_id)>(?3,?4,?5)
            AND (?6 IS NULL OR (kind,scope_id) NOT IN (
                SELECT json_extract(value,'$[0]'),json_extract(value,'$[1]') FROM json_each(?6)
            ))
          ORDER BY queued_hlc,kind,scope_id LIMIT ?2"
        ),
        &[
            approved.into(),
            limit.into(),
            after.map_or(i64::MIN, |item| item.stamp).into(),
            after.map_or("", |item| item.kind.as_str()).into(),
            after.map_or("", |item| item.id.as_str()).into(),
            waiting.into(),
        ],
        |row| {
            let reason = row.get_text(2)?;
            Ok(Pending {
                kind: row.get_text(0)?,
                id: row.get_text(1)?,
                stale: reason == "stale",
                planned: matches!(reason.as_str(), "all" | "stale"),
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
    )? != 0
        || project_pii_due(view)?)
}

pub(super) fn pending_entities(view: &Query<'_>) -> Result<u64, SqlError> {
    Ok(view.query_i64(
        "SELECT count(*) FROM rsk_pending WHERE kind='entity' AND error_class IS NULL",
        &[],
    )? as u64)
}

pub(super) fn documents_due(view: &Query<'_>, approved: bool) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM rsk_pending
                       WHERE kind='document' AND error_class IS NULL AND {ELIGIBLE})"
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

pub(super) fn remove_pending(tx: &mut Tx<'_>, pending: &[Pending]) -> Result<(), SqlError> {
    let keys = pending_keys(pending)?;
    tx.execute(
        "DELETE FROM rsk_pending WHERE (kind,scope_id,queued_hlc) IN (
            SELECT json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]'),
                json_extract(j.value,'$[2]') FROM json_each(?1) j)",
        &[keys.as_str().into()],
    )?;
    Ok(())
}

fn pending_keys(items: &[Pending]) -> Result<String, SqlError> {
    encode(
        &items
            .iter()
            .map(|item| (&item.kind, &item.id, item.stamp))
            .collect::<Vec<_>>(),
    )
}

pub(super) fn pending_unchanged(view: &Query<'_>, items: &[Pending]) -> Result<bool, SqlError> {
    let keys = pending_keys(items)?;
    let count = view.query_i64(
        "SELECT count(*) FROM json_each(?1) j CROSS JOIN rsk_pending p
         ON p.kind=json_extract(j.value,'$[0]') AND p.scope_id=json_extract(j.value,'$[1]')
         AND p.queued_hlc=json_extract(j.value,'$[2]') WHERE p.error_class IS NULL",
        &[keys.as_str().into()],
    )?;
    Ok(count as usize == items.len())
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
    pub project_pii_recheck: bool,
}

impl State {
    pub(super) fn approved(&self, fingerprint: &str) -> bool {
        self.target_fingerprint.as_deref() == Some(fingerprint)
    }
}

pub(super) fn state(view: &Query<'_>) -> Result<State, SqlError> {
    view.query_row(
        if crate::infra::db::has_migration(view, "rsk", 7)? {
            "SELECT fingerprint,mode,target_fingerprint,project_pii_recheck FROM rsk_state WHERE key='project'"
        } else {
            "SELECT fingerprint,mode,target_fingerprint,0 FROM rsk_state WHERE key='project'"
        },
        &[],
        |row| {
            Ok(State {
                fingerprint: row.get_opt_text(0)?,
                mode: row.get_opt_text(1)?,
                target_fingerprint: row.get_opt_text(2)?,
                project_pii_recheck: row.get_i64(3)? != 0,
            })
        },
    )
}

pub(super) fn project_pii_due(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(state(view)?.project_pii_recheck && legacy_profiles_complete(view)?)
}

pub(super) fn legacy_profiles_complete(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT NOT EXISTS(SELECT 1 FROM rsk_doc_profile WHERE indexed=0)
            AND NOT EXISTS(SELECT 1 FROM rsk_value_ref WHERE indexed=0)",
        &[],
    )? != 0)
}

pub(super) fn set_project_pii_recheck(tx: &mut Tx<'_>, pending: bool) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE rsk_state SET project_pii_recheck=?1 WHERE key='project' AND project_pii_recheck<>?1",
        &[pending.into()],
    )?;
    Ok(())
}

pub(super) fn project_pii_documents(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT document_id FROM rsk_input_scope WHERE scope_key='project_pii'",
        &[],
        |row| row.get_text(0),
    )
}

pub(super) fn has_active_project_pii(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM rsk_finding WHERE id=canonical_id AND active=1
          AND anchor_kind='project' AND finding_type='bulk_pii_exposure')",
        &[],
    )? != 0)
}

fn totals_ready(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT totals_ready FROM rsk_state WHERE key='project'",
        &[],
    )? != 0)
}

pub(super) fn initialize_totals(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    if totals_ready(&tx.query_view())? {
        return Ok(());
    }
    // 更新旧库时只登记计数表。首次风险重算沿已有派生索引装入计数。
    tx.execute(
        "INSERT INTO rsk_finding_totals(finding_type,severity,band,display_state,expiry,total)
         SELECT finding_type,severity,band,display_state,coalesce(accepted_until,''),count(*)
         FROM rsk_finding WHERE id=canonical_id AND deleted=0
         GROUP BY finding_type,severity,band,display_state,coalesce(accepted_until,'')",
        &[],
    )?;
    tx.execute(
        "INSERT INTO rsk_project_exclusion_totals(reason,total)
         SELECT reason,sum(count) FROM rsk_exclusion_scope WHERE subject_kind='project' AND subject_id=''
         GROUP BY reason",
        &[],
    )?;
    tx.execute(
        "UPDATE rsk_state SET totals_ready=1 WHERE key='project'",
        &[],
    )?;
    Ok(())
}

/// 清掉旧版留在项目状态里的整份排除统计，现在另有明细表，没有代码再读它们。
/// 计数触发器每写一行都要读一次项目状态，这两列在旧项目里能有上万个对象，几千行就要整段读上几千遍。
pub(super) fn clear_legacy_exclusions(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE rsk_state SET exclusions='{}',entity_exclusions='{}'
         WHERE key='project' AND (exclusions<>'{}' OR entity_exclusions<>'{}')",
        &[],
    )?;
    Ok(())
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
    clear_plan: bool,
) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE rsk_state SET fingerprint=coalesce(?1,fingerprint),
        mode=CASE WHEN ?3 THEN NULL ELSE mode END,
        target_fingerprint=CASE WHEN ?3 THEN NULL ELSE target_fingerprint END,
        target_graph_generation=CASE WHEN ?3 THEN NULL ELSE target_graph_generation END,
        graph_generation=coalesce(?2,graph_generation),
        generation=generation+1 WHERE key='project'",
        &[fingerprint.into(), generation.into(), clear_plan.into()],
    )?;
    Ok(())
}

pub(super) struct QueueEntry {
    pub document: String,
    pub error: Option<String>,
    pub authorized: bool,
}

pub(super) fn document_queue(
    view: &Query<'_>,
    approved: bool,
) -> Result<Vec<QueueEntry>, SqlError> {
    view.query_all(
        &format!("SELECT scope_id,error_class,{ELIGIBLE} FROM rsk_pending WHERE kind='document'"),
        &[approved.into()],
        |row| {
            Ok(QueueEntry {
                document: row.get_text(0)?,
                error: row.get_opt_text(1)?,
                authorized: row.get_i64(2)? != 0,
            })
        },
    )
}

pub(super) struct UpstreamWait {
    pub document: String,
    pub generation: u64,
    pub account_support: bool,
}

pub(super) fn record_upstream_wait(
    tx: &mut Tx<'_>,
    item: &Pending,
    fingerprint: &str,
    wait: &UpstreamWait,
) -> Result<(), SqlError> {
    if !crate::infra::db::has_migration(&tx.query_view(), "rsk", 8)? {
        return Ok(());
    }
    let value = encode(&serde_json::json!({
        "document": wait.document,
        "generation": wait.generation,
        "account_support": wait.account_support,
        "fingerprint": fingerprint,
        "stamp": item.stamp,
    }))?;
    tx.execute(
        "UPDATE rsk_pending SET upstream_wait=?3
         WHERE kind=?4 AND scope_id=?1 AND queued_hlc=?2 AND error_class IS NULL
           AND upstream_wait IS NOT ?3",
        &[
            item.id.as_str().into(),
            item.stamp.into(),
            value.as_str().into(),
            item.kind.as_str().into(),
        ],
    )?;
    Ok(())
}

pub(super) struct RecordedWait {
    pub(super) kind: String,
    pub(super) id: String,
    pub(super) document: String,
    pub(super) account_support: bool,
}

pub(super) fn upstream_waits(
    view: &Query<'_>,
    approved: bool,
    fingerprint: &str,
    generation: i64,
) -> Result<Vec<RecordedWait>, SqlError> {
    if !crate::infra::db::has_migration(view, "rsk", 8)? {
        return Ok(Vec::new());
    }
    // 资料沿 0008 的部分索引读，实体沿以 kind 开头的主键读。
    let select = |kind| {
        format!(
            "SELECT kind,scope_id,json_extract(upstream_wait,'$.document'),
                    coalesce(json_extract(upstream_wait,'$.account_support'),0) FROM rsk_pending
             WHERE kind='{kind}' AND error_class IS NULL AND upstream_wait IS NOT NULL
               AND {ELIGIBLE} AND queued_hlc=json_extract(upstream_wait,'$.stamp')
               AND json_extract(upstream_wait,'$.fingerprint')=?2
               AND json_extract(upstream_wait,'$.generation')=?3"
        )
    };
    view.query_all(
        &format!("{} UNION ALL {}", select("document"), select("entity")),
        &[approved.into(), fingerprint.into(), generation.into()],
        |row| {
            Ok(RecordedWait {
                kind: row.get_text(0)?,
                id: row.get_text(1)?,
                document: row.get_text(2)?,
                account_support: row.get_i64(3)? != 0,
            })
        },
    )
}

/// 记录着在等这些资料发布的待分析资料。新来的资料还没登记风险输入，只在这里查得到。
pub(super) fn documents_waiting_on(
    view: &Query<'_>,
    documents: &[String],
) -> Result<Vec<String>, SqlError> {
    if !crate::infra::db::has_migration(view, "rsk", 8)? {
        return Ok(Vec::new());
    }
    let documents = encode(&documents)?;
    view.query_all(
        "SELECT scope_id FROM rsk_pending
         WHERE kind='document' AND error_class IS NULL AND upstream_wait IS NOT NULL
           AND json_extract(upstream_wait,'$.document') IN (SELECT value FROM json_each(?1))",
        &[documents.as_str().into()],
        |row| row.get_text(0),
    )
}

pub(super) fn failed_queue(
    view: &Query<'_>,
) -> Result<Vec<crate::infra::jobs::FailureRow>, SqlError> {
    view.query_all(
        "SELECT kind,scope_id,error_class,queued_hlc FROM rsk_pending WHERE error_class IS NOT NULL",
        &[],
        |row| {
            let id = row.get_text(1)?;
            let document = if row.get_text(0)? == "document" { id.clone() } else { String::new() };
            Ok(crate::infra::jobs::FailureRow {
                id, document, reason: row.get_text(2)?, stamp: row.get_i64(3)?, attempts: 0, channel: None,
            })
        },
    )
}

pub(super) fn retry_scope(tx: &mut Tx<'_>, kind: &str, id: &str) -> Result<bool, SqlError> {
    Ok(tx.execute(
        "UPDATE rsk_pending SET error_class=NULL WHERE kind=?1 AND scope_id=?2 AND error_class IS NOT NULL",
        &[kind.into(), id.into()],
    )? != 0)
}

pub(super) fn exclusions(
    view: &Query<'_>,
    doc: Option<&str>,
    entity: Option<&str>,
) -> Result<ExclusionCounts, SqlError> {
    let (kind, id) = match (doc, entity) {
        (Some(doc), _) => ("document", doc),
        (_, Some(entity)) => ("entity", entity),
        _ => ("project", ""),
    };
    let parse = |r: &crate::infra::db::Row<'_>| {
        let reason =
            crate::infra::db::parse_enum(&r.get_text(0)?).ok_or_else(|| SqlError::row_shape(0))?;
        Ok((reason, r.get_i64(1)? as u64))
    };
    let rows = if kind == "project" && totals_ready(view)? {
        view.query_all(
            "SELECT reason,total FROM rsk_project_exclusion_totals",
            &[],
            parse,
        )?
    } else {
        view.query_all(
            "SELECT reason,sum(count) FROM rsk_exclusion_scope WHERE subject_kind=?1 AND subject_id=?2 GROUP BY reason",
            &[kind.into(), id.into()],
            parse,
        )?
    };
    Ok(rows.into_iter().collect())
}

pub(super) fn update_exclusions(
    tx: &mut Tx<'_>,
    scopes: &BTreeSet<String>,
    exclusions: &BTreeMap<String, Vec<ScopedExclusion>>,
) -> Result<(), SqlError> {
    let mut rows = BTreeMap::new();
    for scope in scopes {
        for exclusion in exclusions.get(scope).into_iter().flatten() {
            *rows
                .entry((scope.as_str(), "project", "", exclusion.reason))
                .or_insert(0u64) += 1;
            for (kind, ids) in [
                ("document", &exclusion.documents),
                ("entity", &exclusion.entities),
            ] {
                for id in ids {
                    *rows
                        .entry((scope.as_str(), kind, id.as_str(), exclusion.reason))
                        .or_default() += 1;
                }
            }
        }
    }
    // 一份资料能牵连几千个对象，它们的排除多半没变，只写有出入的行。
    let scope_ids = encode(scopes)?;
    let mut current = BTreeMap::new();
    for ((scope, kind, id, reason), count) in rows {
        current.insert(
            (
                scope.to_owned(),
                kind.to_owned(),
                id.to_owned(),
                enum_code(&reason)?,
            ),
            i64::try_from(count).map_err(|_| SqlError::row_shape(4))?,
        );
    }
    let mut gone = Vec::new();
    for (key, count) in tx.query_all(
        "SELECT x.scope_key,x.subject_kind,x.subject_id,x.reason,x.count
         FROM json_each(?1) j CROSS JOIN rsk_exclusion_scope x ON x.scope_key=j.value",
        &[scope_ids.as_str().into()],
        |row| {
            Ok((
                (
                    row.get_text(0)?,
                    row.get_text(1)?,
                    row.get_text(2)?,
                    row.get_text(3)?,
                ),
                row.get_i64(4)?,
            ))
        },
    )? {
        if current.get(&key) == Some(&count) {
            current.remove(&key);
        } else {
            gone.push(key);
        }
    }
    if !gone.is_empty() {
        let gone = encode(&gone)?;
        tx.execute(
            "DELETE FROM rsk_exclusion_scope WHERE (scope_key,subject_kind,subject_id,reason) IN (
               SELECT json_extract(value,'$[0]'),json_extract(value,'$[1]'),json_extract(value,'$[2]'),
                      json_extract(value,'$[3]') FROM json_each(?1))",
            &[gone.as_str().into()],
        )?;
    }
    if !current.is_empty() {
        let data = encode(
            &current
                .into_iter()
                .map(|((scope, kind, id, reason), count)| (scope, kind, id, reason, count))
                .collect::<Vec<_>>(),
        )?;
        tx.execute(
            "INSERT INTO rsk_exclusion_scope(scope_key,subject_kind,subject_id,reason,count)
             SELECT json_extract(value,'$[0]'),json_extract(value,'$[1]'),json_extract(value,'$[2]'),
                    json_extract(value,'$[3]'),json_extract(value,'$[4]') FROM json_each(?1)",
            &[data.as_str().into()],
        )?;
    }
    Ok(())
}

pub(super) fn retry(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE rsk_pending SET error_class=NULL WHERE error_class IS NOT NULL",
        &[],
    )?;
    Ok(())
}

pub(super) fn fail(tx: &mut Tx<'_>, ready: &[Pending], class: &str) -> Result<u64, SqlError> {
    let mut failed = 0;
    for item in ready {
        failed += tx.execute(
            "UPDATE rsk_pending SET error_class=?3,queued_hlc=?4 WHERE kind=?1 AND scope_id=?2 AND queued_hlc=?5 AND error_class IS NULL",
            &[item.kind.as_str().into(), item.id.as_str().into(), class.into(), tx.hlc_packed().into(), item.stamp.into()],
        )? as u64;
    }
    Ok(failed)
}

pub(super) fn profiles(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT document_id FROM rsk_doc_profile
         UNION SELECT document_id FROM rsk_value_ref WHERE indexed=0 ORDER BY document_id",
        &[],
        |r| r.get_text(0),
    )
}

pub(super) fn save_publication(
    tx: &mut Tx<'_>,
    doc: &str,
    winners: &[String],
) -> Result<(), SqlError> {
    let winners = encode(&winners)?;
    tx.execute(
        "INSERT INTO rsk_doc_profile(document_id,input_revision,counters,exclusions,published_winners)
         VALUES (?1,'','{}','{}',?2) ON CONFLICT(document_id) DO UPDATE
         SET published_winners=excluded.published_winners",
        &[doc.into(), winners.as_str().into()],
    )?;
    Ok(())
}

pub(super) fn publication_winners(
    view: &Query<'_>,
    doc: &str,
) -> Result<Option<BTreeSet<String>>, SqlError> {
    view.query_opt(
        "SELECT published_winners FROM rsk_doc_profile WHERE document_id=?1 AND published_winners IS NOT NULL",
        &[doc.into()],
        |r| decode(&r.get_text(0)?),
    )
}

pub(super) fn indexed_profiles(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    // 命令先核项目库的版本，旧库到不了这里；直接调用时没有这一列就当还没有结果。
    if !crate::infra::db::has_migration(view, "rsk", 2)? {
        return Ok(Vec::new());
    }
    view.query_all(
        "SELECT document_id FROM rsk_doc_profile WHERE indexed=1 ORDER BY document_id",
        &[],
        |r| r.get_text(0),
    )
}

pub(super) fn indexed_count(view: &Query<'_>) -> Result<u64, SqlError> {
    Ok(view.query_i64("SELECT count(*) FROM rsk_doc_profile WHERE indexed=1", &[])? as u64)
}

/// 要指定索引，理由同 [`PII_BY_THESE_RULES`]。
const INDEXED_AMONG: &str = "SELECT count(*) FROM json_each(?1) j
     CROSS JOIN rsk_doc_profile p INDEXED BY rsk_doc_profile_indexed
     ON p.document_id=j.value AND p.indexed=1";

/// 里面有分析记录的份数。
pub(super) fn indexed_among(view: &Query<'_>, docs: &[String]) -> Result<u64, SqlError> {
    let docs = encode(&docs)?;
    Ok(view.query_i64(INDEXED_AMONG, &[docs.as_str().into()])? as u64)
}

/// 分三段按索引查：都是现在这一版时，三段都是空的，不用逐份翻资料。
const DOCUMENTS_BY_OTHER_RULES: &str =
    "SELECT document_id FROM rsk_doc_profile WHERE indexed=1 AND rules_fingerprint IS NULL
     UNION ALL SELECT document_id FROM rsk_doc_profile WHERE indexed=1 AND rules_fingerprint<?1
     UNION ALL SELECT document_id FROM rsk_doc_profile WHERE indexed=1 AND rules_fingerprint>?1";

/// 贡献个人信息的资料都按这一版算过。要指定索引：不指定会按主键取整行，翻过资料的长字段。
const PII_BY_THESE_RULES: &str =
    "SELECT EXISTS(SELECT 1 FROM rsk_input_scope WHERE scope_key='project_pii')
        AND NOT EXISTS(SELECT 1 FROM rsk_input_scope s WHERE s.scope_key='project_pii'
          AND NOT EXISTS(SELECT 1 FROM rsk_doc_profile p INDEXED BY rsk_doc_profile_rules
            WHERE p.indexed=1 AND p.rules_fingerprint=?1 AND p.document_id=s.document_id))";

/// 分析过的资料里，现在的结果不是按这一版规则算的。`stale_findings` 是旧规则的发现数（[`stale`]）。
pub(super) fn documents_by_other_rules(
    view: &Query<'_>,
    fingerprint: &str,
    stale_findings: u64,
) -> Result<BTreeSet<String>, SqlError> {
    // 命令先核项目库的版本，旧库到不了这里；直接调用时没有这一列，都算旧结果。
    if !crate::infra::db::has_migration(view, "rsk", 9)? {
        return Ok(indexed_profiles(view)?.into_iter().collect());
    }
    let mut documents: BTreeSet<_> = view
        .query_all(DOCUMENTS_BY_OTHER_RULES, &[fingerprint.into()], |r| {
            r.get_text(0)
        })?
        .into_iter()
        .collect();
    // 大量个人信息没按这一版算过，又没有排着的复核时，要由贡献它的资料带着重算。
    if project_pii_by_other_rules(view, fingerprint)? && !state(view)?.project_pii_recheck {
        documents.extend(project_pii_documents(view)?);
    }
    // 资料算过而发现还是旧的，也要重算。项目级的发现看上面那一列。
    if stale_findings != 0 {
        documents.extend(query::stale_current_documents(view, fingerprint)?);
    }
    Ok(documents)
}

/// 哪几份还留着旧记录或旧规则的发现。?1 是现在的规则，?2 是要看的资料，?3 是贡献个人信息的要不要带上。
///
/// 每一样都按资料从索引命中：发现与证据的行里有长字段，从旧发现找起会把整个项目的都从盘上翻一遍。
/// 旧发现用过的规则版本只有几种，先跳着查出来，再拿“版本加编号”逐条命中。
const LEFT_BEHIND: &str = "WITH RECURSIVE step(fp) AS (
       SELECT min(fingerprint) FROM rsk_finding WHERE id=canonical_id AND active=1
       UNION ALL SELECT (SELECT min(n.fingerprint) FROM rsk_finding n WHERE n.id=n.canonical_id AND n.active=1 AND n.fingerprint>step.fp)
         FROM step WHERE step.fp IS NOT NULL),
     old(fp) AS MATERIALIZED (SELECT fp FROM step WHERE fp<>?1)
     SELECT gone.value FROM json_each(?2) gone
      WHERE NOT EXISTS(SELECT 1 FROM rsk_pending q WHERE q.kind='document' AND q.scope_id=gone.value AND q.error_class IS NULL)
        AND (EXISTS(SELECT 1 FROM rsk_doc_profile p INDEXED BY rsk_doc_profile_unindexed
               WHERE p.indexed=0 AND p.document_id=gone.value)
          OR (EXISTS(SELECT 1 FROM rsk_doc_profile p INDEXED BY rsk_doc_profile_indexed
                WHERE p.indexed=1 AND p.document_id=gone.value)
              AND NOT EXISTS(SELECT 1 FROM rsk_doc_profile p INDEXED BY rsk_doc_profile_rules
                WHERE p.indexed=1 AND p.rules_fingerprint=?1 AND p.document_id=gone.value))
          OR EXISTS(SELECT 1 FROM rsk_value_ref v INDEXED BY rsk_value_ref_unindexed
               WHERE v.indexed=0 AND v.document_id=gone.value)
          OR EXISTS(SELECT 1 FROM rsk_finding_evidence e INDEXED BY rsk_finding_evidence_document
               CROSS JOIN old CROSS JOIN rsk_finding f INDEXED BY rsk_finding_fingerprint
                 ON f.fingerprint=old.fp AND f.id=e.finding_id AND f.id=f.canonical_id AND f.active=1
               WHERE e.document_id=gone.value AND e.deleted=0)
          OR EXISTS(SELECT 1 FROM rsk_finding a INDEXED BY rsk_finding_anchor
               CROSS JOIN old CROSS JOIN rsk_finding f INDEXED BY rsk_finding_fingerprint
                 ON f.fingerprint=old.fp AND f.id=a.id AND f.id=f.canonical_id AND f.active=1
               WHERE a.anchor_kind='document' AND a.anchor_key=gone.value)
          OR (?3 AND EXISTS(SELECT 1 FROM rsk_input_scope s
               WHERE s.scope_key='project_pii' AND s.document_id=gone.value)))";

/// 已不在用、却还留着旧版记录或旧规则发现的资料，已在排队的除外。上次没算成的算在内，再点一次就重来。
///
/// 先找不在用的，通常一份也没有，马上结束。只在写库的命令里用，表都已经迁移到最新。
pub(super) fn left_behind(view: &Query<'_>, fingerprint: &str) -> Result<Vec<String>, SqlError> {
    left_behind_of(
        view,
        fingerprint,
        &crate::modules::ingest::gone_documents(view)?,
    )
}

/// 之前找到的那几份再核一遍：这期间又导回来的、已经登记的、已经算好的都不算。
pub(super) fn still_left_behind(
    view: &Query<'_>,
    fingerprint: &str,
    found: &[String],
) -> Result<Vec<String>, SqlError> {
    left_behind_of(
        view,
        fingerprint,
        &crate::modules::ingest::gone_among(view, found)?,
    )
}

fn left_behind_of(
    view: &Query<'_>,
    fingerprint: &str,
    gone: &[String],
) -> Result<Vec<String>, SqlError> {
    if gone.is_empty() {
        return Ok(Vec::new());
    }
    let pii = project_pii_by_other_rules(view, fingerprint)? && !state(view)?.project_pii_recheck;
    let gone = serde_json::to_string(gone).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        LEFT_BEHIND,
        &[fingerprint.into(), gone.as_str().into(), pii.into()],
        |row| row.get_text(0),
    )
}

/// 贡献个人信息的资料都按这一版规则算过，项目级的大量个人信息却没有。
///
/// 还有资料没算时不算这一种：算到最后一份时会一并重算项目级的。
pub(super) fn project_pii_by_other_rules(
    view: &Query<'_>,
    fingerprint: &str,
) -> Result<bool, SqlError> {
    if !crate::infra::db::has_migration(view, "rsk", 9)?
        || view.query_i64(
            "SELECT project_rules_fingerprint IS ?1 FROM rsk_state WHERE key='project'",
            &[fingerprint.into()],
        )? != 0
    {
        return Ok(false);
    }
    Ok(view.query_i64(PII_BY_THESE_RULES, &[fingerprint.into()])? != 0)
}

/// 大量个人信息刚按这一版规则算完。还有资料没按这一版算时不记，留给最后一份。
pub(super) fn record_project_pii_rules(tx: &mut Tx<'_>, fingerprint: &str) -> Result<(), SqlError> {
    if project_pii_by_other_rules(&tx.query_view(), fingerprint)? {
        tx.execute(
            "UPDATE rsk_state SET project_rules_fingerprint=?1 WHERE key='project'",
            &[fingerprint.into()],
        )?;
    }
    Ok(())
}

pub(super) fn input_keys(view: &Query<'_>, docs: &[String]) -> Result<BTreeSet<String>, SqlError> {
    if docs.is_empty() {
        return Ok(BTreeSet::new());
    }
    let keys = encode(&docs)?;
    Ok(view
        .query_all(
            "SELECT DISTINCT s.scope_key FROM json_each(?1) j
         CROSS JOIN rsk_input_scope s ON s.document_id=j.value",
            &[keys.as_str().into()],
            |r| r.get_text(0),
        )?
        .into_iter()
        .collect())
}

pub(super) fn input_documents(
    view: &Query<'_>,
    keys: &BTreeSet<String>,
) -> Result<BTreeSet<String>, SqlError> {
    if keys.is_empty() {
        return Ok(BTreeSet::new());
    }
    let keys = encode(keys)?;
    Ok(view
        .query_all(
            "SELECT DISTINCT s.document_id FROM json_each(?1) j
         CROSS JOIN rsk_input_scope s INDEXED BY rsk_input_scope_key ON s.scope_key=j.value",
            &[keys.as_str().into()],
            |r| r.get_text(0),
        )?
        .into_iter()
        .collect())
}

#[derive(Default)]
pub(super) struct AccountDependencies {
    pub(super) documents: Vec<String>,
    pub(super) entities: Vec<String>,
}

pub(super) fn account_dependencies(
    view: &Query<'_>,
    accounts: &[String],
) -> Result<AccountDependencies, SqlError> {
    let mut dependencies = AccountDependencies::default();
    if accounts.is_empty() {
        return Ok(dependencies);
    }
    let keys = encode(
        &accounts
            .iter()
            .map(|id| format!("e:{id}"))
            .collect::<Vec<_>>(),
    )?;
    let rows = view.query_all(
        "WITH account_docs AS (
            SELECT DISTINCT s.document_id FROM json_each(?1) j
            CROSS JOIN rsk_input_scope s INDEXED BY rsk_input_scope_key ON s.scope_key=j.value
         ) SELECT 0,document_id FROM account_docs
         UNION ALL SELECT DISTINCT 1,s.scope_key FROM account_docs d
         CROSS JOIN rsk_input_scope s ON s.document_id=d.document_id
         WHERE s.scope_key LIKE 'e:%'",
        &[keys.as_str().into()],
        |row| Ok((row.get_i64(0)? != 0, row.get_text(1)?)),
    )?;
    for (entity, key) in rows {
        if entity {
            dependencies.entities.push(key);
        } else {
            dependencies.documents.push(key);
        }
    }
    Ok(dependencies)
}

pub(super) fn update_input_keys(
    tx: &mut Tx<'_>,
    doc: &str,
    keys: Option<&BTreeSet<String>>,
) -> Result<(), SqlError> {
    let empty = keys.is_none_or(BTreeSet::is_empty);
    let keys = encode(&keys)?;
    tx.execute(
        "DELETE FROM rsk_input_scope WHERE document_id=?1 AND scope_key NOT IN (SELECT value FROM json_each(?2) WHERE type='text')",
        &[doc.into(), keys.as_str().into()],
    )?;
    if !empty {
        tx.execute(
            "INSERT OR IGNORE INTO rsk_input_scope(document_id,scope_key)
         SELECT ?1,value FROM json_each(?2) WHERE type='text'",
            &[doc.into(), keys.as_str().into()],
        )?;
    }
    Ok(())
}

pub(super) struct Profile {
    pub revision: String,
    pub counts: BTreeMap<String, u64>,
    pub pii: Option<(PiiSummary, PiiMembers)>,
    pub counted: Vec<CountedValue>,
}

fn pii_value(view: &Query<'_>, id: &str) -> Result<[i64; 3], SqlError> {
    view.query_row(
        "SELECT count(*)>0,coalesce(max(category='sensitive_pii'),0),coalesce(max(high_confidence),0)
         FROM rsk_value_ref WHERE entity_id=?1 AND indexed=1",
        &[id.into()],
        |r| Ok([r.get_i64(0)?, r.get_i64(1)?, r.get_i64(2)?]),
    )
}

pub(super) fn pii_totals(view: &Query<'_>) -> Result<PiiTotals, SqlError> {
    view.query_row(
        "SELECT pii_values,pii_sensitive,pii_high,pii_triples,pii_rule_documents FROM rsk_state WHERE key='project'",
        &[],
        |r| {
            let n = |col| usize::try_from(r.get_i64(col)?).map_err(|_| SqlError::row_shape(col));
            Ok(PiiTotals { values: n(0)?, sensitive: n(1)?, high: n(2)?, triples: n(3)?, rule_documents: n(4)? })
        },
    )
}

pub(super) fn pii_summaries(view: &Query<'_>) -> Result<Vec<PiiSummary>, SqlError> {
    view.query_all(
        "SELECT pii_summary FROM rsk_doc_profile WHERE pii_summary IS NOT NULL ORDER BY document_id",
        &[],
        |r| decode(&r.get_text(0)?),
    )
}

/// `rules` 是这次计算所用的规则。只补旧发现的计算不找资料的新发现，不给，保留原来的记录。
pub(super) fn update_profile(
    tx: &mut Tx<'_>,
    doc: &str,
    profile: Option<&Profile>,
    exclusions: Option<&ExclusionCounts>,
    rules: Option<&str>,
) -> Result<(), SqlError> {
    let summary = profile
        .and_then(|profile| profile.pii.as_ref())
        .map(|(summary, _)| summary);
    let new = summary.map(encode).transpose()?;
    let old = tx
        .query_opt(
            "SELECT pii_summary FROM rsk_doc_profile WHERE document_id=?1",
            &[doc.into()],
            |r| r.get_opt_text(0),
        )?
        .flatten();
    let prior = tx.query_all(
        "SELECT entity_id FROM rsk_value_ref WHERE document_id=?1",
        &[doc.into()],
        |r| r.get_text(0),
    )?;
    let members = profile
        .and_then(|profile| profile.pii.as_ref())
        .map_or(&[][..], |(_, members)| members.as_slice());
    let ids: BTreeSet<_> = prior
        .iter()
        .chain(members.iter().map(|(id, _, _)| id))
        .collect();
    let before = ids
        .iter()
        .map(|id| pii_value(&tx.query_view(), id))
        .collect::<Result<Vec<_>, _>>()?;
    if !prior.is_empty() {
        tx.execute(
            "DELETE FROM rsk_value_ref WHERE document_id=?1",
            &[doc.into()],
        )?;
    }
    for (id, category, high) in members {
        let category = enum_code(category)?;
        tx.execute(
            "INSERT INTO rsk_value_ref(entity_id,document_id,category,high_confidence,indexed) VALUES (?1,?2,?3,?4,1)",
            &[id.as_str().into(), doc.into(), category.as_str().into(), (*high).into()],
        )?;
    }
    let mut delta = [0i64; 3];
    for (id, before) in ids.into_iter().zip(before) {
        let after = pii_value(&tx.query_view(), id)?;
        for i in 0..delta.len() {
            delta[i] += after[i] - before[i];
        }
    }
    if let Some(profile) = profile {
        let counters = encode(&profile.counts)?;
        let exclusions = exclusions.map(encode).transpose()?;
        tx.execute("INSERT INTO rsk_doc_profile(document_id,input_revision,counters,exclusions,indexed,pii_summary,rules_fingerprint) VALUES (?1,?2,?3,?4,1,?5,?6)
            ON CONFLICT(document_id) DO UPDATE SET input_revision=excluded.input_revision,
                counters=excluded.counters,exclusions=excluded.exclusions,indexed=1,pii_summary=excluded.pii_summary,
                rules_fingerprint=coalesce(excluded.rules_fingerprint,rsk_doc_profile.rules_fingerprint)",
            &[doc.into(), profile.revision.as_str().into(), counters.as_str().into(),
              exclusions.as_deref().unwrap_or("{}").into(), new.as_deref().into(), rules.into()])?;
    } else {
        tx.execute(
            "DELETE FROM rsk_doc_profile WHERE document_id=?1",
            &[doc.into()],
        )?;
    }
    let old: Option<PiiSummary> = old.as_deref().map(decode).transpose()?;
    let triple_delta =
        summary.map_or(0, |s| s.triples as i64) - old.as_ref().map_or(0, |s| s.triples as i64);
    let rule_delta = i64::from(summary.is_some_and(|s| s.rule_support))
        - i64::from(old.is_some_and(|s| s.rule_support));
    if delta != [0; 3] || triple_delta != 0 || rule_delta != 0 {
        tx.execute(
            "UPDATE rsk_state SET pii_values=pii_values+?1,pii_sensitive=pii_sensitive+?2,
             pii_high=pii_high+?3,pii_triples=pii_triples+?4,pii_rule_documents=pii_rule_documents+?5 WHERE key='project'",
            &[delta[0].into(),delta[1].into(),delta[2].into(),triple_delta.into(),rule_delta.into()],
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
    let live = tx.query_view().query_i64(
        "SELECT EXISTS(SELECT 1 FROM rsk_finding_evidence WHERE finding_id=?1 AND deleted=0 AND absent IS NULL)",
        &[id.into()],
    )? != 0;
    if live {
        carry::restore(tx, id)?;
    }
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

// 只为没有旧记录和别名的发现走批量插入。已有发现的证据首见时间与别名由 persist 保留。
pub(super) fn fresh_ids<'a>(
    view: &Query<'_>,
    drafts: &[&'a FindingDraft],
) -> Result<BTreeSet<&'a str>, SqlError> {
    let mut ids: BTreeSet<_> = drafts
        .iter()
        .filter(|draft| {
            draft.aliases.is_empty() && draft.evidence.len() <= 256 && draft.impact.len() <= 256
        })
        .map(|draft| draft.id.as_str())
        .collect();
    if ids.len() != drafts.len() || ids.len() < 2 {
        return Ok(BTreeSet::new());
    }
    let json = encode(&ids)?;
    let present = view.query_all(
        "SELECT f.id FROM json_each(?1) j CROSS JOIN rsk_finding f ON f.id=j.value",
        &[json.as_str().into()],
        |row| row.get_text(0),
    )?;
    for id in present {
        ids.remove(id.as_str());
    }
    Ok(ids)
}

fn subjects(draft: &FindingDraft) -> BTreeSet<(&str, &str, bool)> {
    let mut subjects: BTreeSet<_> = draft
        .impact
        .iter()
        .filter(|item| item.entity_type.is_some())
        .map(|item| (item.id.as_str(), item.role.as_str(), item.client_asset))
        .collect();
    if let Some(id) = draft.canonical_entity.as_deref() {
        subjects.insert((id, "subject", true));
    }
    subjects
}

/// 同一对象同一角色出现两次时以后一项为准，与按次序写入相同。
fn latest_subjects(draft: &FindingDraft) -> BTreeMap<(String, String), bool> {
    subjects(draft)
        .into_iter()
        .map(|(entity, role, asset)| ((entity.to_owned(), role.to_owned()), asset))
        .collect()
}

pub(super) fn persist_fresh(
    tx: &mut Tx<'_>,
    drafts: &[&FindingDraft],
    fingerprint: &str,
) -> Result<(), Error> {
    let now = tx.hlc_packed();
    let client = tx.client_id().to_owned();
    for page in drafts.chunks(64) {
        let mut findings = Vec::with_capacity(page.len());
        let mut evidence_rows = Vec::new();
        let mut subject_rows = Vec::new();
        for draft in page {
            let id = draft.id.as_str();
            findings.push((
                id,
                draft.anchor.kind.as_str(),
                draft.anchor.key.as_str(),
                draft.finding_type.as_str(),
                draft.rule.as_str(),
                draft.severity.level as i64,
                f64::from(draft.score.score),
                enum_code(&draft.confidence.band)?,
                draft.model_only,
                encode(&Payload::from(*draft))?,
            ));
            for evidence in &draft.evidence {
                evidence_rows.push((
                    id,
                    evidence_key(evidence)?,
                    evidence_document(&evidence.reference),
                    encode(evidence)?,
                ));
            }
            subject_rows.extend(
                subjects(draft)
                    .into_iter()
                    .map(|(entity, role, asset)| (id, entity, role, asset)),
            );
        }
        let body = serde_json::to_string(&findings).map_err(|_| Error::Integrity)?;
        tx.execute(
            "INSERT INTO rsk_finding(id,canonical_id,anchor_kind,anchor_key,finding_type,rule,severity,score,band,
             display_state,active,model_only,fingerprint,payload,last_seen,created_by,created_hlc)
             SELECT json_extract(j.value,'$[0]'),json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]'),
               json_extract(j.value,'$[2]'),json_extract(j.value,'$[3]'),json_extract(j.value,'$[4]'),
               json_extract(j.value,'$[5]'),json_extract(j.value,'$[6]'),json_extract(j.value,'$[7]'),
               'new',1,json_extract(j.value,'$[8]'),?1,'{}',?2,?3,?2
             FROM json_each(?4) j",
            &[fingerprint.into(), now.into(), client.as_str().into(), body.as_str().into()],
        )?;
        tx.execute(
            "INSERT INTO rsk_finding_body(finding_id,payload,created_by,created_hlc)
             SELECT json_extract(j.value,'$[0]'),json_extract(j.value,'$[9]'),?1,?2 FROM json_each(?3) j",
            &[client.as_str().into(), now.into(), body.as_str().into()],
        )?;
        for references in evidence_rows.chunks(256) {
            let rows = serde_json::to_string(references).map_err(|_| Error::Integrity)?;
            tx.execute(
                "INSERT INTO rsk_finding_evidence(finding_id,reference_key,document_id,payload,last_seen,created_by,created_hlc,absent)
                 SELECT json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]'),json_extract(j.value,'$[2]'),
                   json_extract(j.value,'$[3]'),?1,?2,?1,0 FROM json_each(?3) j WHERE 1
                 ON CONFLICT(finding_id,reference_key) DO UPDATE SET payload=excluded.payload,
                   document_id=excluded.document_id,last_seen=excluded.last_seen,
                   updated_by=excluded.created_by,updated_hlc=excluded.last_seen,deleted=0,absent=0",
                &[now.into(), client.as_str().into(), rows.as_str().into()],
            )?;
        }
        for references in subject_rows.chunks(256) {
            let rows = serde_json::to_string(references).map_err(|_| Error::Integrity)?;
            tx.execute(
                "INSERT INTO rsk_finding_subject(finding_id,entity_id,role,client_asset,created_by,created_hlc)
                 SELECT json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]'),json_extract(j.value,'$[2]'),
                   json_extract(j.value,'$[3]'),?1,?2 FROM json_each(?3) j WHERE 1
                 ON CONFLICT(finding_id,entity_id,role) DO UPDATE SET client_asset=excluded.client_asset,
                    updated_by=excluded.created_by,updated_hlc=excluded.created_hlc,deleted=0",
                &[client.as_str().into(), now.into(), rows.as_str().into()],
            )?;
        }
    }
    Ok(())
}

pub(super) fn persist(
    tx: &mut Tx<'_>,
    draft: &FindingDraft,
    fingerprint: &str,
) -> Result<(bool, bool), Error> {
    let ids = std::iter::once(&draft.id).chain(&draft.aliases);
    let history = History::load(&tx.query_view(), &ids.map(String::as_str).collect())?;
    persist_known(tx, draft, fingerprint, &history)
}

/// `history` 要在写这一批之前取，并包含这条发现与它的别名。
pub(super) fn persist_known(
    tx: &mut Tx<'_>,
    draft: &FindingDraft,
    fingerprint: &str,
    history: &History,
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
    let mut current = Vec::with_capacity(draft.evidence.len());
    for evidence in &draft.evidence {
        current.push((evidence_key(evidence)?, evidence));
    }
    // 按计算前的发现与证据行判断，须在改动它们之前。
    // 旧版写的行只认回一次：认回并写过以后就不再是旧版的行。
    let mut upgraded = false;
    for id in aliases.iter().filter(|id| history.has_legacy(id)) {
        upgraded |= carry::restore(tx, id)?;
    }
    let old_rows: BTreeMap<_, _> = if prior.is_some() {
        tx.query_all(
            "SELECT reference_key,payload,created_hlc FROM rsk_finding_evidence
             WHERE finding_id=?1 AND deleted=0",
            &[draft.id.as_str().into()],
            |row| Ok((row.get_text(0)?, (row.get_text(1)?, row.get_i64(2)?))),
        )?
        .into_iter()
        .collect()
    } else {
        BTreeMap::new()
    };
    let same = aliases.len() == 1
        && !upgraded
        && old_rows.len() == current.len()
        && current.iter().all(|(key, _)| old_rows.contains_key(key))
        && !(history.has_retired(&draft.id) && carry::has_waiting(&tx.query_view(), &draft.id)?);
    let mut plan = if same {
        let mut plan = carry::Plan::default();
        for (key, (payload, _)) in &old_rows {
            if carry::is_unplaced(payload)? {
                plan.unplaced.insert(key.clone());
            }
        }
        plan
    } else {
        carry::plan(&tx.query_view(), draft, &aliases, now)?
    };
    if !same {
        let listed: Vec<_> = current
            .iter()
            .filter(|(key, _)| !plan.first.contains_key(key))
            .filter_map(|(key, evidence)| match &evidence.reference {
                EvidenceRef::Mention {
                    mention_id,
                    document_id,
                    ..
                } => Some((key, (document_id.as_str(), mention_id.as_str()))),
                _ => None,
            })
            .collect();
        let samples: Vec<_> = listed.iter().map(|(_, sample)| *sample).collect();
        let times = counted::sample_times(&tx.query_view(), draft, &samples)?;
        for (key, (document, mention)) in listed {
            if let Some(time) = times.get(&(document.to_owned(), mention.to_owned())) {
                plan.first.insert(key.clone(), *time);
            }
        }
    }
    if prior.is_some() {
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
    }
    for id in &aliases {
        let anchor = draft.alias_anchors.get(*id).unwrap_or(&draft.anchor.key);
        tx.execute("INSERT INTO rsk_finding(id,canonical_id,anchor_kind,anchor_key,finding_type,rule,severity,score,band,
            display_state,active,model_only,fingerprint,payload,last_seen,created_by,created_hlc)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'new',1,?10,?11,'{}',?12,?13,?12)
            ON CONFLICT(id) DO UPDATE SET canonical_id=excluded.canonical_id,anchor_kind=excluded.anchor_kind,
            anchor_key=excluded.anchor_key,finding_type=excluded.finding_type,rule=excluded.rule,severity=excluded.severity,
            score=excluded.score,band=excluded.band,active=1,model_only=excluded.model_only,
            fingerprint=excluded.fingerprint,payload=excluded.payload,last_seen=excluded.last_seen,
            updated_by=excluded.created_by,updated_hlc=excluded.created_hlc",
            &[(*id).into(), draft.id.as_str().into(), draft.anchor.kind.as_str().into(), anchor.as_str().into(),
              draft.finding_type.as_str().into(), draft.rule.as_str().into(), (draft.severity.level as i64).into(),
              f64::from(draft.score.score).into(), enum_code(&draft.confidence.band)?.as_str().into(),
              draft.model_only.into(), fingerprint.into(), now.into(), client.as_str().into()])?;
    }
    tx.execute(
        "INSERT INTO rsk_finding_body(finding_id,payload,created_by,created_hlc)
         SELECT j.value,?1,?2,?3 FROM json_each(?4) j WHERE 1
         ON CONFLICT(finding_id) DO UPDATE SET payload=excluded.payload,
           updated_by=excluded.created_by,updated_hlc=excluded.created_hlc,deleted=0
         WHERE rsk_finding_body.payload<>excluded.payload OR rsk_finding_body.deleted<>0",
        &[
            payload.as_str().into(),
            client.as_str().into(),
            now.into(),
            group.as_str().into(),
        ],
    )?;
    // 先撤下没有了的，它们的最近时间停在上一次；仍在用的都往前推，再只写有出入的行。
    // 一条发现可能有几万条证据，每次计算多半只变几条。
    let current_keys: BTreeSet<_> = current.iter().map(|(key, _)| key.as_str()).collect();
    let gone: Vec<_> = old_rows
        .keys()
        .filter(|key| !current_keys.contains(key.as_str()))
        .collect();
    let unique = current_keys.len() == current.len();
    let mut evidence_changed = !gone.is_empty();
    if !gone.is_empty() {
        tx.execute(
            "UPDATE rsk_finding_evidence SET deleted=1,updated_by=?2,updated_hlc=?3
             WHERE finding_id=?1 AND deleted=0 AND reference_key IN (SELECT value FROM json_each(?4))",
            &[
                draft.id.as_str().into(),
                client.as_str().into(),
                now.into(),
                encode(&gone)?.as_str().into(),
            ],
        )?;
    }
    if old_rows.len() != gone.len() {
        tx.execute(
            "UPDATE rsk_finding_evidence SET last_seen=?3,updated_by=?2,updated_hlc=?3,absent=0
             WHERE finding_id=?1 AND deleted=0",
            &[draft.id.as_str().into(), client.as_str().into(), now.into()],
        )?;
    }
    let mut rows = Vec::new();
    for (key, evidence) in &current {
        let data = if plan.unplaced.contains(key) {
            let mut evidence = (*evidence).clone();
            evidence.unplaced = true;
            encode(&evidence)?
        } else {
            encode(evidence)?
        };
        let first = plan.first.get(key).copied().unwrap_or(now);
        if let Some((payload, created)) = old_rows.get(key) {
            // 编号重复的以后一项为准，要按次序全写。
            if unique && *payload == data && (same || *created == first) {
                continue;
            }
            evidence_changed |= *payload != data;
        } else {
            evidence_changed = true;
        }
        rows.push((key, evidence_document(&evidence.reference), data, first));
    }
    for page in rows.chunks(256) {
        let rows_data = serde_json::to_string(page).map_err(|_| Error::Integrity)?;
        tx.execute(
            "INSERT INTO rsk_finding_evidence(finding_id,reference_key,document_id,payload,last_seen,created_by,created_hlc,absent)
             SELECT ?1,json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]'),json_extract(j.value,'$[2]'),?2,?3,
               json_extract(j.value,'$[3]'),0
             FROM json_each(?4) j WHERE 1
             ON CONFLICT(finding_id,reference_key) DO UPDATE SET
               payload=excluded.payload,document_id=excluded.document_id,last_seen=excluded.last_seen,
               created_hlc=CASE WHEN ?5 THEN created_hlc ELSE excluded.created_hlc END,
               updated_by=excluded.created_by,updated_hlc=excluded.last_seen,deleted=0,absent=0",
            &[draft.id.as_str().into(), now.into(), client.as_str().into(), rows_data.as_str().into(), same.into()],
        )?;
    }
    carry::settle(tx, &draft.id, &plan, now)?;
    write_subjects(tx, draft, prior.is_some())?;
    Ok((
        prior.is_none(),
        changed || prior.is_some() && evidence_changed,
    ))
}

/// 一条发现可能牵连几千个对象，先读旧的比出差别，只写有出入的行。
fn write_subjects(tx: &mut Tx<'_>, draft: &FindingDraft, known: bool) -> Result<(), Error> {
    let now = tx.hlc_packed();
    let client = tx.client_id().to_owned();
    let old: BTreeMap<_, _> = if known {
        tx.query_all(
            "SELECT entity_id,role,client_asset FROM rsk_finding_subject WHERE finding_id=?1 AND deleted=0",
            &[draft.id.as_str().into()],
            |row| Ok(((row.get_text(0)?, row.get_text(1)?), row.get_i64(2)? != 0)),
        )?
        .into_iter()
        .collect()
    } else {
        BTreeMap::new()
    };
    let current = latest_subjects(draft);
    let gone: Vec<_> = old
        .keys()
        .filter(|key| !current.contains_key(*key))
        .collect();
    if !gone.is_empty() {
        tx.execute(
            "UPDATE rsk_finding_subject SET deleted=1,updated_by=?2,updated_hlc=?3
             WHERE finding_id=?1 AND deleted=0 AND (entity_id,role) IN (
               SELECT json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]') FROM json_each(?4) j)",
            &[
                draft.id.as_str().into(),
                client.as_str().into(),
                now.into(),
                encode(&gone)?.as_str().into(),
            ],
        )?;
    }
    let rows: Vec<_> = current
        .iter()
        .filter(|(key, asset)| old.get(*key) != Some(asset))
        .map(|((entity, role), asset)| (entity, role, asset))
        .collect();
    if !rows.is_empty() {
        tx.execute(
            "INSERT INTO rsk_finding_subject(finding_id,entity_id,role,client_asset,created_by,created_hlc)
             SELECT ?1,json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]'),json_extract(j.value,'$[2]'),?2,?3
             FROM json_each(?4) j WHERE 1
             ON CONFLICT(finding_id,entity_id,role) DO UPDATE SET client_asset=excluded.client_asset,
               updated_by=excluded.created_by,updated_hlc=excluded.created_hlc,deleted=0",
            &[
                draft.id.as_str().into(),
                client.as_str().into(),
                now.into(),
                encode(&rows)?.as_str().into(),
            ],
        )?;
    }
    Ok(())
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

pub(super) fn set_displays(
    tx: &mut Tx<'_>,
    states: &BTreeMap<&str, FindingState>,
    until: Option<&str>,
) -> Result<(), SqlError> {
    let states: Vec<_> = states
        .iter()
        .map(|(id, state)| (id, state.as_str()))
        .collect();
    let json = encode(&states)?;
    let client = tx.client_id().to_owned();
    tx.execute(
        "UPDATE rsk_finding AS f SET display_state=json_extract(j.value,'$[1]'),
        accepted_until=?2,updated_by=?3,updated_hlc=?4 FROM json_each(?1) j
        WHERE f.canonical_id=json_extract(j.value,'$[0]')
        AND (f.display_state<>json_extract(j.value,'$[1]') OR f.accepted_until IS NOT ?2)",
        &[
            json.as_str().into(),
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

pub(super) fn append_decisions(
    tx: &mut Tx<'_>,
    client: &str,
    decisions: &[FindingDecisionEnvelope],
) -> Result<(), SqlError> {
    // 按发现键靠拢索引写入，请求顺序仍由签名信封中的序号保存。
    let mut decisions: Vec<_> = decisions.iter().collect();
    decisions.sort_unstable_by_key(|envelope| {
        (super::decision::target(&envelope.payload), envelope.seq)
    });
    for decisions in decisions.chunks(128) {
        let rows: Vec<_> = decisions
            .iter()
            .map(|envelope| {
                (
                    &envelope.id,
                    super::decision::target(&envelope.payload),
                    envelope.seq,
                    *envelope,
                )
            })
            .collect();
        // 信封验签使用规范化正文。入库时直接按类型序列化。
        let json = serde_json::to_string(&rows).map_err(|_| SqlError::row_shape(0))?;
        tx.execute(
            "INSERT INTO rsk_decision(id,finding_id,client_id,seq,hlc,envelope)
            SELECT json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]'),?1,
              json_extract(j.value,'$[2]'),?2,json_extract(j.value,'$[3]') FROM json_each(?3) j",
            &[client.into(), tx.hlc_packed().into(), json.as_str().into()],
        )?;
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn rules_query_plans(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    let mut plans = Vec::new();
    for sql in [
        DOCUMENTS_BY_OTHER_RULES,
        PII_BY_THESE_RULES,
        query::STALE,
        query::STALE_CURRENT_DOCUMENTS,
        INDEXED_AMONG,
    ] {
        plans.extend(view.query_all(
            &format!("EXPLAIN QUERY PLAN {sql}"),
            &["fingerprint".into()],
            |row| row.get_text(3),
        )?);
    }
    Ok(plans)
}

#[cfg(test)]
pub(super) fn left_behind_plan(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    view.query_all(
        &format!("EXPLAIN QUERY PLAN {LEFT_BEHIND}"),
        &["fingerprint".into(), "[]".into(), true.into()],
        |row| row.get_text(3),
    )
}
