//! 本机项目问答（ADR-0050 D167）。历史、调用和预算都由本模块持有。
mod store;

use crate::infra::db::{Migration, ModuleMigrations, SqlError, TableClass, TableSpec, Tx};
use clairmap_contracts::llm_cmd::LlmKind;

pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "qa",
    tables: &[
        TableSpec::table("qa_conversation", TableClass::R),
        TableSpec::table("qa_turn", TableClass::R),
        TableSpec::table("qa_segment", TableClass::R),
        TableSpec::table("qa_citation", TableClass::R),
        TableSpec::table("qa_exchange", TableClass::R),
        TableSpec::table("qa_budget", TableClass::R),
    ],
    steps: &[Migration {
        version: 1,
        name: "qa",
        sql: include_str!("migrations/project_0001_qa.sql"),
    }],
};

/// 恢复只返回可入审计的 ID 与去向。
pub(crate) struct InterruptedTurn {
    pub(crate) turn_id: String,
    pub(crate) calls: Vec<InterruptedCall>,
}

pub(crate) struct InterruptedCall {
    pub(crate) exchange_id: String,
    pub(crate) config_id: String,
    pub(crate) destination: LlmKind,
}

/// 长操作的收尾事务中封口。题目还没写入或轮次已终结时无事可做。
pub(crate) fn interrupt_turn(
    tx: &mut Tx<'_>,
    op_id: &str,
) -> Result<Option<InterruptedTurn>, SqlError> {
    store::interrupt_turn(tx, op_id)
}
