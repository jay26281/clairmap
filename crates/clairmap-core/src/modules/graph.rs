//! 关系与覆盖状态的只读接口（ADR-0045 D154）。不消费待办或从共现推断关系。

use crate::infra::db::{Migration, ModuleMigrations, TableClass, TableSpec};

mod read;
mod store;
#[cfg(test)]
mod tests;
pub(crate) use read::{
    RelationFilter, incident_relations, relation_detail, relation_page, relations_at_mention,
    relations_for_documents, with_snapshot,
};

#[allow(unused_imports, reason = "D154 读接口，由升级测试及 10b 消费")]
pub(crate) use read::{IdentityPredicate, projection_status};

pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "grf",
    tables: &[
        TableSpec::table("grf_relation", TableClass::D),
        TableSpec::table("grf_relation_evidence", TableClass::D),
        TableSpec::table("grf_doc_projection", TableClass::L),
        TableSpec::table("grf_projection_state", TableClass::L).initialize_at(1, store::initialize),
    ],
    steps: &[Migration {
        version: 1,
        name: "projection",
        sql: include_str!("graph/migrations/0001_grf.sql"),
    }],
};
