//! 基础实体、等价类与证据的只读接口（ADR-0045 D154）。决定与投影写入在下一段接入。

use crate::infra::db::{Migration, ModuleMigrations, TableClass, TableSpec};

mod read;
mod store;
#[cfg(test)]
mod test_support;
pub(crate) use read::entities_at_mention;
pub(crate) use read::{
    EntityFilter, EntityPredicate, EvidenceFilter, LiveEntityFilter, Page, Position, ReadError,
    ReadResult, Snapshot, canonical_id, entities_for_documents, entity_detail, entity_page,
    live_entity_page,
};
pub(super) use read::{
    MAX_SCAN, MAX_SUPPORTS, Support, collect_page, endpoint, full_id, inspect_supports, sources,
    valid_role,
};
#[allow(unused_imports, reason = "D154 读接口，10b 接续")]
pub(crate) use read::{TimeRange, evidence_page};
#[cfg(test)]
pub(crate) use test_support::{FIXTURE_LEGACY, seed_read_fixture};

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
