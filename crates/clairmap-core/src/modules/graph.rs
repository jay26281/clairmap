//! 有证关系、覆盖查询与原子发布（ADR-0045 D154/D155）。不从共现推断关系。

use crate::infra::db::{Migration, ModuleMigrations, TableClass, TableSpec};

mod derive;
mod limit;
mod maintenance;
mod overview;
mod read;
mod rule_version;
#[cfg(any(test, feature = "test-support"))]
mod sample;
mod store;
mod summary_cache;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use maintenance::{stage_republication_budget_failure, with_test_run_budget};
#[cfg(test)]
pub(crate) use tests::{
    stage_model_blocks, stage_paragraphs, stage_parallel_credential_relations,
    stage_partial_publication, stage_sourced_blocks, stage_unsupported,
};
mod write;
mod xref;
pub(crate) use crate::modules::resolve::{EntityDecisionError, EntityIntent};
#[cfg(test)]
pub(crate) use limit::set_failure_for_tests;
pub(crate) use limit::{
    EXTRACT_FAILED, LimitCause, OVER_LIMIT, Unpublished, limit_cause, limit_causes, may_exceed,
    over_limit, unpublished,
};
pub(crate) use maintenance::{
    invalidate_document, pipeline_counts, pipeline_due, pipeline_failures, publication_generation,
    published_generation, published_generations, published_risk_count, published_risk_inputs,
    queued_documents, refresh_rule_proof, refresh_rule_proof_step, retry_pipeline_document,
    risk_input, risk_inputs_among, risk_republishing_documents, risk_waiting_account_documents,
    risk_waiting_documents, rule_proof_due, settled_among, waiting_publications,
};
#[allow(unused_imports, reason = "供 10b 在资料事务内登记失效")]
pub(crate) use maintenance::{
    invalidate_historical_document, invalidate_removed_document, invalidate_source_change,
    restore_historical_document,
};
pub(crate) use overview::{neighbors, relation_counts};
pub(crate) use read::{
    DegreePagePlan, corrected_page_degrees, degree_page_metric, degree_page_types,
    ranked_page_may_be_stale, relation_documents,
};
pub(crate) use read::{
    RelationFilter, RelationIdentity, RiskReadError, degree, enrich_entity_list,
    incident_relations, list_degrees, relation_detail, relation_identities, relation_page,
    relations_at_mention, relations_for_documents, risk_relations, with_page_budget,
};
#[cfg(any(test, feature = "test-support"))]
pub(crate) use sample::{sample_graph_command, stage_fixture_note};
pub(crate) use summary_cache::{
    SummaryTiming, Totals, summarize_batch, summary_due, summary_timing, totals,
};
#[cfg(test)]
pub(crate) use summary_cache::{
    counting_position, forget_counting, set_counting_digest, with_test_save_every_stop,
};
pub(crate) use write::{
    GraphMaintenance, apply_entity_decision, entity_selection, maintain_batch, maintain_session,
};
pub(crate) use xref::pipeline_status as xref_pipeline_status;

#[allow(unused_imports, reason = "D154 读接口，由升级测试及 10b 消费")]
pub(crate) use read::{
    IdentityPredicate, computed_fingerprints, projection_status, risk_projection_current,
    rule_input_valid, valid_fingerprints, with_risk_snapshot, with_snapshot,
};

pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "grf",
    tables: &[
        TableSpec::table("grf_relation", TableClass::D),
        TableSpec::table("grf_relation_evidence", TableClass::D),
        TableSpec::table("grf_doc_projection", TableClass::L),
        TableSpec::table("grf_projection_state", TableClass::L).initialize_at(1, store::initialize),
        TableSpec::table("grf_xref_profile", TableClass::D),
        TableSpec::table("grf_xref_descriptor", TableClass::D),
        TableSpec::table("grf_xref_edge", TableClass::D),
        TableSpec::table("grf_xref_bucket", TableClass::L),
    ],
    steps: &[
        Migration {
            version: 1,
            name: "projection",
            sql: include_str!("graph/migrations/0001_grf.sql"),
        },
        Migration {
            version: 2,
            name: "attempt",
            sql: include_str!("graph/migrations/0002_attempt.sql"),
        },
        Migration {
            version: 3,
            name: "xref",
            sql: include_str!("graph/migrations/0003_xref.sql"),
        },
        Migration {
            version: 4,
            name: "page_keys",
            sql: include_str!("graph/migrations/0004_page_keys.sql"),
        },
    ],
};

#[cfg(test)]
pub(crate) fn backfill_pipeline_fixture(
    tx: &mut crate::infra::db::Tx<'_>,
) -> Result<usize, crate::infra::db::SqlError> {
    tx.execute(
        "UPDATE grf_projection_state SET phase='backfill_required', scan_complete=0 WHERE key='project'",
        &[],
    )
}
