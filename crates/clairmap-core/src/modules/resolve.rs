//! 基础实体、等价类、证据及签名决定（ADR-0045）。

use crate::infra::db::{Migration, ModuleMigrations, TableClass, TableSpec};

mod alias_write;
mod decision;
mod intent;
mod manual;
mod publish;
mod read;
mod registered;
mod replay;
#[cfg(test)]
mod same_payload_tests;
mod split_successor;
#[cfg(test)]
mod split_successor_tests;
mod store;
#[cfg(test)]
mod test_support;
pub(super) use alias_write::project_aliases;
pub(super) use decision::{DecisionError, append_local};
pub(crate) use intent::{EntityDecisionError, EntityIntent, Recovery};
pub(super) use manual::{load_replay, prepare, selection, with_manual_selections};
pub(super) use publish::{
    Assignment, DocProjectionInput, VerifiedAnchor, current_identities, project_document,
    projection_budget_exceeded, refresh_replay, value_budget_exceeded,
};
pub(crate) use read::entity_stats_page;
pub(super) use read::{
    CheckedDocuments, DocumentPass, MAX_SCAN, MAX_SUMMARY_SCAN, MAX_SUPPORTS, PublishedDocument,
    Support, collect_page, endpoint, full_id, inspect_supports, live_relation_endpoint,
    prime_live_relation_endpoints, sources, unique_normalized, valid_role,
};
pub(crate) use read::{
    EntityFilter, EntityPredicate, EntityRanking, EvidenceFilter, LiveEntityFilter, Page,
    PageBudget, Position, ReadError, ReadResult, RiskAccountSupport, Snapshot, canonical_id,
    entity_detail, entity_page_with, fold_entity_query, live_entity_page, prime_risk_labels,
    ranked_entity_page, risk_account_supports, risk_assignments, risk_edited_accounts, risk_label,
    risk_members,
};
pub(in crate::modules) use read::{LocationGroup, LocationGroupKind, entities_at_mention};
#[allow(unused_imports, reason = "D154 读接口，10b 接续")]
pub(crate) use read::{TimeRange, evidence_page};
#[allow(unused_imports, reason = "D154 的同快照读入口")]
pub(crate) use read::{entities_for_documents, entity_page};
pub(crate) use registered::{
    Current, Impact, Loose, Losses, People, Redo, Standing, clear_reparse_receipts, described,
    recoveries, reparse_affects, retired_recoveries, stranded,
};
pub(super) use replay::{Outcome as ReplayOutcome, Replay};
#[cfg(test)]
pub(crate) use same_payload_tests::people_restored_after_column_revoke;
pub(crate) use split_successor::{REASSIGNED_ID_ADVICE, SplitId, check_split_id};
#[cfg(test)]
pub(crate) use split_successor_tests::{split_ip_pair, split_pair, split_pair_losing_successor};
#[cfg(test)]
pub(crate) fn set_risk_support_fixture(
    tx: &mut crate::infra::db::Tx<'_>,
    document: &str,
    retired: bool,
    generation: u32,
    revision_delta: i64,
) -> Result<(), crate::infra::db::SqlError> {
    store::set_risk_support_fixture(tx, document, retired, generation, revision_delta)
}
#[cfg(test)]
pub(crate) use test_support::{FIXTURE_LEGACY, seed_named_peer, seed_read_fixture, seed_read_peer};

pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "ers",
    tables: &[
        TableSpec::table("ers_decision", TableClass::O),
        TableSpec::table("ers_entity", TableClass::D),
        TableSpec::table("ers_entity_mention", TableClass::D),
        TableSpec::table("ers_alias", TableClass::D),
        TableSpec::table("ers_arbitration", TableClass::D),
    ],
    steps: &[Migration {
        version: 1,
        name: "entities",
        sql: include_str!("resolve/migrations/0001_ers.sql"),
    }],
};

pub(super) fn decision_error(error: DecisionError) -> EntityDecisionError {
    match error {
        DecisionError::Budget => EntityDecisionError::Budget,
        DecisionError::Storage(error) => EntityDecisionError::Sql(error),
        DecisionError::RandomUnavailable => {
            EntityDecisionError::Sql(crate::infra::db::SqlError::id_unavailable())
        }
        _ => EntityDecisionError::Integrity,
    }
}

/// 先从已验签的重放结果核实选择器，再用派生索引限定待复核的文档。
pub(super) fn decision_documents(
    view: &crate::infra::db::Query<'_>,
    ids: &crate::infra::ids::HmacIds,
    intent: &EntityIntent,
    replay: &Replay,
    current: bool,
) -> Result<Vec<String>, EntityDecisionError> {
    let requested = match intent {
        EntityIntent::Merge { a, b } | EntityIntent::CannotLink { a, b } => {
            vec![a.as_str(), b.as_str()]
        }
        EntityIntent::Split { id, .. }
        | EntityIntent::Confirm { id }
        | EntityIntent::Reject { id }
        | EntityIntent::AliasAdd { id, .. }
        | EntityIntent::AliasRemove { id, .. } => vec![id.as_str()],
        EntityIntent::Create { .. } | EntityIntent::SelectMention { .. } => Vec::new(),
    };
    // 在展开文档前拒绝已迁出或尚未获准的存疑编号。获准的操作仍受预算和写入复核约束。
    if !replay.split_history.is_empty() {
        for &id in &requested {
            let basis = store::lookup(view, id)?;
            if let Some(split) = split_successor::classify(view, ids, replay, id, basis.as_ref())?
                && !split.permits(current)
            {
                return Err(EntityDecisionError::SplitId(split));
            }
        }
    }
    let docs = store::decision_documents(view, &requested)?;
    if docs.len() > 64 {
        return Err(EntityDecisionError::Budget);
    }
    Ok(docs)
}

#[cfg(test)]
pub(crate) fn signed_decision_for_test(
    view: &crate::infra::db::Query<'_>,
    operation: &str,
) -> Result<Vec<u8>, crate::infra::db::SqlError> {
    view.query_row(
        "SELECT envelope_jcs FROM ers_decision WHERE id=?1",
        &[operation.into()],
        |row| row.get_blob(0),
    )
}

/// 导航只排除已有明确人工驳回的提及。图谱还没有发布时，其余活提及仍可导航。
pub(crate) fn rejected_mentions(
    view: &crate::infra::db::Query<'_>,
    doc: &str,
) -> Result<std::collections::BTreeSet<String>, crate::infra::db::SqlError> {
    if !crate::infra::db::has_migration(view, "ers", 1)? {
        return Ok(Default::default());
    }
    Ok(view
        .query_all(
            "SELECT DISTINCT m.mention_id FROM ers_entity_mention m
        JOIN ers_entity e ON e.id=coalesce(m.effective_entity_id,m.basis_entity_id)
        WHERE m.document_id=?1 AND m.deleted=0 AND e.state='rejected'
        UNION SELECT mention_id FROM ers_arbitration
        WHERE document_id=?1 AND deleted=0 AND won=0 AND decision_id IS NOT NULL",
            &[doc.into()],
            |r| r.get_text(0),
        )?
        .into_iter()
        .collect())
}

/// 一处提及的位置，用来查它是不是被用户撤下的。
pub(crate) struct MentionPlace<'a> {
    pub(crate) id: &'a str,
    pub(crate) document: &'a str,
    pub(crate) block: &'a str,
    pub(crate) span: clairmap_contracts::common::Span,
    /// 只看这一时刻之后的决定。
    pub(crate) since: i64,
}

/// 这一时刻之后“拆出证据”动过的提及，以及“选定解释”动过的（资料，块）。是否真撤下由
/// [`withdrawn_mentions`] 判断。
#[allow(clippy::type_complexity)]
pub(crate) fn touched_mentions(
    view: &crate::infra::db::Query<'_>,
    since: i64,
) -> Result<
    (
        std::collections::BTreeSet<String>,
        std::collections::BTreeSet<(String, String)>,
    ),
    crate::infra::db::SqlError,
> {
    use crate::infra::db::SqlError;
    use clairmap_contracts::entity::{DecisionEnvelope, DecisionPayload};

    let mut mentions = std::collections::BTreeSet::new();
    let mut blocks = std::collections::BTreeSet::new();
    if !crate::infra::db::has_migration(view, "ers", 1)? {
        return Ok((mentions, blocks));
    }
    for body in view.query_all(
        "SELECT envelope_jcs FROM ers_decision WHERE hlc>?1 AND kind IN ('split','select_candidate')",
        &[since.into()],
        |row| row.get_blob(0),
    )? {
        let envelope: DecisionEnvelope =
            serde_json::from_slice(&body).map_err(|_| SqlError::row_shape(0))?;
        match envelope.payload {
            DecisionPayload::Split { moves, .. } => {
                mentions.extend(moves.into_iter().map(|item| item.evidence.mention_id));
            }
            DecisionPayload::SelectCandidate { key, .. } => {
                blocks.insert((key.document_id, key.block_id));
            }
            _ => {}
        }
    }
    Ok((mentions, blocks))
}

/// 用户用“拆出证据”或“选定同处的另一种解释”撤下的提及。同一处后来又清除选择的不算撤下。
/// 整个实体被驳回时发现本身不再成立，不在这里判断。
/// 决定的签名与连续性由图谱重放核对；这里只缩小能沿用时间的范围。
pub(crate) fn withdrawn_mentions(
    view: &crate::infra::db::Query<'_>,
    places: &[MentionPlace<'_>],
) -> Result<std::collections::BTreeSet<String>, crate::infra::db::SqlError> {
    use crate::infra::db::SqlError;
    use clairmap_contracts::entity::{DecisionEnvelope, DecisionPayload};
    use std::collections::{BTreeMap, BTreeSet};

    let Some(since) = places.iter().map(|place| place.since).min() else {
        return Ok(BTreeSet::new());
    };
    if !crate::infra::db::has_migration(view, "ers", 1)? {
        return Ok(BTreeSet::new());
    }
    let decisions = view.query_all(
        "SELECT hlc,envelope_jcs FROM ers_decision WHERE hlc>?1
         AND kind IN ('split','select_candidate','clear_candidate_selection')
         ORDER BY hlc,client_id,id",
        &[since.into()],
        |row| Ok((row.get_i64(0)?, row.get_blob(1)?)),
    )?;
    let by_id: BTreeMap<_, _> = places.iter().map(|place| (place.id, place)).collect();
    let mut by_block: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for place in places {
        by_block
            .entry((place.document, place.block))
            .or_default()
            .push(place);
    }
    let mut output = BTreeSet::new();
    let mut selected = BTreeMap::new();
    for (hlc, body) in decisions {
        let envelope: DecisionEnvelope =
            serde_json::from_slice(&body).map_err(|_| SqlError::row_shape(1))?;
        match envelope.payload {
            DecisionPayload::Split { moves, .. } => {
                output.extend(
                    moves
                        .iter()
                        .filter_map(|item| by_id.get(item.evidence.mention_id.as_str()))
                        .filter(|place| hlc > place.since)
                        .map(|place| place.id.to_owned()),
                );
            }
            DecisionPayload::SelectCandidate {
                key,
                interpretation,
            } => {
                let nearby = by_block.get(&(key.document_id.as_str(), key.block_id.as_str()));
                for place in nearby.into_iter().flatten().filter(|place| {
                    hlc > place.since
                        && place.span.start < key.span.end
                        && key.span.start < place.span.end
                }) {
                    let kept = interpretation.evidence.mention_id == place.id;
                    selected.insert(place.id, (!kept).then(|| key.clone()));
                }
            }
            DecisionPayload::ClearCandidateSelection { key, .. } => {
                selected.retain(|_, selection| selection.as_ref() != Some(&key));
            }
            _ => {}
        }
    }
    output.extend(
        selected
            .into_iter()
            .filter(|(_, selection)| selection.is_some())
            .map(|(id, _)| id.to_owned()),
    );
    Ok(output)
}

/// 补登完成以后，回执中同一处旧登记不再等补登。
pub(crate) fn replacement_registered(
    view: &crate::infra::db::Query<'_>,
    retired: &str,
    mention: &str,
) -> Result<bool, crate::infra::db::SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM ers_entity_mention s JOIN ers_entity e ON e.id=s.basis_entity_id
         WHERE s.mention_id=?1 AND s.deleted=0 AND e.identity_kind='manual_soft' AND e.id<>?2)",
        &[mention.into(), retired.into()],
    )? != 0)
}
