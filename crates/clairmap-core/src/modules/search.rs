//! 项目内加密字面检索（SCH-001，ADR-0044）。派生索引不替代资料、出处或解析事实。

use crate::infra::db::{Migration, ModuleMigrations, TableClass, TableSpec};

pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "sch",
    tables: &[
        TableSpec::table("sch_state", TableClass::X),
        TableSpec::table("sch_doc_state", TableClass::X),
        TableSpec::table("sch_block_map", TableClass::X),
        TableSpec::table("sch_retired", TableClass::X),
        TableSpec::virtual_table("sch_fts", TableClass::X),
    ],
    steps: &[Migration {
        version: 1,
        name: "literal",
        sql: include_str!("search/migrations/0001_literal.sql"),
    }],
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
