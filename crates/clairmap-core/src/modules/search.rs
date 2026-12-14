//! 项目内加密字面检索（SCH-001，ADR-0044）。派生索引不替代资料、出处或解析事实。

use crate::infra::db::{Migration, ModuleMigrations, Query, SqlError, TableClass, TableSpec, Tx};
use crate::infra::jobs::FailureRow;

mod literal;
#[cfg(test)]
mod tests;

pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "sch",
    tables: &[
        TableSpec::table("sch_state", TableClass::X),
        TableSpec::table("sch_doc_state", TableClass::X),
        TableSpec::table("sch_block_map", TableClass::X),
        TableSpec::table("sch_retired", TableClass::X),
        TableSpec::virtual_table("sch_fts", TableClass::X),
    ],
    steps: &[
        Migration {
            version: 1,
            name: "literal",
            sql: include_str!("search/migrations/0001_literal.sql"),
        },
        Migration {
            version: 2,
            name: "failure",
            sql: include_str!("search/migrations/0002_failure.sql"),
        },
    ],
};

#[cfg(test)]
pub(crate) fn is_unbuilt(
    view: &crate::infra::db::Query<'_>,
) -> Result<bool, crate::infra::db::SqlError> {
    Ok(view.query_i64(
        "SELECT count(*) FROM sch_state WHERE phase = 'unbuilt'",
        &[],
    )? == 1)
}

/// 新项目在创建审计事务里初始化为空且可用的索引。
pub(crate) fn init(tx: &mut crate::infra::db::Tx<'_>) -> Result<(), crate::infra::db::SqlError> {
    if tx.execute(
        "UPDATE sch_state SET phase = 'ready' WHERE key = 'index' AND phase = 'unbuilt'",
        &[],
    )? != 1
    {
        return Err(crate::infra::db::SqlError::row_shape(0));
    }
    Ok(())
}

mod store;
/// 相互独立的发布通道；解析成功不使来源或笔记目标失效。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Channel {
    Metadata,
    Note,
    Ir,
}

impl Channel {
    pub(crate) const ALL: [Self; 3] = [Self::Metadata, Self::Note, Self::Ir];
}

/// 权威资料的提交与索引唤醒共享同一事务。
pub(crate) fn invalidate(
    tx: &mut crate::infra::db::Tx<'_>,
    document: &str,
    channels: &[Channel],
) -> Result<(), crate::infra::db::SqlError> {
    let state =
        store::state(&tx.query_view())?.ok_or_else(|| crate::infra::db::SqlError::row_shape(0))?;
    if state.version == store::VERSION {
        store::mark(tx, &state.epoch, document, channels, false)?;
    }
    Ok(())
}

mod all;
mod build;
pub(crate) mod filter;
pub(crate) mod location;
pub(crate) mod project_text;
mod query;
mod source;
pub(crate) mod structured;
pub(crate) use all::{filter_all, run as search_all};
pub(crate) use build::{pipeline_batch as index_pipeline_batch, run as index_run};
pub(crate) use literal::valid as valid_query;
pub(crate) use query::{Request, ResultPage, WorkBudget, run as search_snapshot};

pub(crate) fn status(
    view: &crate::infra::db::Query<'_>,
) -> Result<clairmap_contracts::search::IndexStatus, crate::infra::db::SqlError> {
    store::status(view)
}

pub(crate) fn pipeline_counts(view: &Query<'_>) -> Result<(u64, u64, u64), SqlError> {
    store::pipeline_counts(view)
}

pub(crate) fn pipeline_due(
    view: &Query<'_>,
) -> Result<Option<clairmap_contracts::search::IndexState>, SqlError> {
    store::pipeline_due(view)
}

pub(crate) fn pipeline_failures(view: &Query<'_>) -> Result<Vec<FailureRow>, SqlError> {
    store::pipeline_failures(view)
}

pub(crate) fn retry_target(tx: &mut Tx<'_>, target: &FailureRow) -> Result<bool, SqlError> {
    store::retry_target(tx, target)
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn fail_pipeline_fixture(tx: &mut Tx<'_>, document: &str) -> Result<usize, SqlError> {
    tx.execute(
        "UPDATE sch_doc_state SET status='failed', failure_reason='source_unavailable' WHERE document_id=?1",
        &[document.into()],
    )
}

#[cfg(test)]
pub(crate) fn begin_empty_index_scan(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    store::start_epoch(tx)
}
