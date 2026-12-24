//! 基础实体、等价类、证据及签名决定（ADR-0045）。

use crate::infra::db::{Migration, ModuleMigrations, TableClass, TableSpec};

mod alias_write;
mod decision;
mod intent;
mod manual;
mod publish;
mod read;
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
pub(crate) use intent::{DecisionLimit, EntityDecisionError, EntityIntent};
#[cfg(test)]
pub(super) use manual::with_test_max_refs;
pub(super) use manual::{load_replay, prepare, selection, with_manual_selections};
pub(super) use publish::{
    Assignment, DocProjectionInput, VerifiedAnchor, current_identities, project_document,
    projection_budget_exceeded, refresh_replay,
};
pub(crate) use read::entity_stats_page;
pub(crate) use read::{
    EntityFilter, EntityPredicate, EntityRanking, EvidenceFilter, LiveEntityFilter,
    MAX_PLAIN_EDGES, Page, PageBudget, Position, ReadError, ReadResult, RiskAccountSupport,
    Snapshot, canonical_id, entity_detail, entity_page_with, fold_entity_query, live_entity_page,
    prime_risk_labels, ranked_entity_page, risk_account_supports, risk_assignments,
    risk_documents_with, risk_edited_accounts, risk_label, risk_members, risk_shared_entities,
};
pub(in crate::modules) use read::{LocationGroup, LocationGroupKind, entities_at_mention};
pub(super) use read::{
    MAX_SCAN, MAX_SUMMARY_SCAN, PublishedDocument, Support, collect_page, endpoint, full_id,
    inspect_supports, live_relation_endpoint, prime_live_relation_endpoints, sources,
    unique_normalized, valid_role,
};
#[allow(unused_imports, reason = "D154 读接口，10b 接续")]
pub(crate) use read::{TimeRange, evidence_page};
#[allow(unused_imports, reason = "D154 的同快照读入口")]
pub(crate) use read::{entities_for_documents, entity_page};
#[cfg(test)]
pub(crate) use read::{with_test_check_time, with_test_counting, with_test_proof_time};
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
        DecisionError::Full(full) => EntityDecisionError::ProjectFull(full),
        DecisionError::Storage | DecisionError::RandomUnavailable => {
            EntityDecisionError::Sql(crate::infra::db::SqlError::row_shape(0))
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
    if docs.len() > intent::MAX_DECISION_DOCUMENTS {
        return Err(EntityDecisionError::OverLimit(DecisionLimit::Documents(
            docs.len(),
        )));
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
