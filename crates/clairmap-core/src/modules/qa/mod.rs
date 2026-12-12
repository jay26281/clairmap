//! 本机项目问答（ADR-0050 D167）。历史、调用和预算都由本模块持有。
mod store;

use crate::infra::db::{Migration, ModuleMigrations, Query, SqlError, TableClass, TableSpec, Tx};
use clairmap_contracts::{llm_cmd::LlmKind, qa_cmd::*};
use serde_json::Value;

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

/// 已授权从项目库读出的历史轮及其内部版本证明。
pub(crate) struct StoredTurn {
    pub(crate) turn: QaTurn,
    pub(crate) revision: i64,
    pub(crate) context: Vec<String>,
    pub(crate) sources: Vec<Value>,
}

/// 工具的会话配额预留。结算前即使崩溃，也按预留量扣除。
pub(crate) struct Reservation {
    pub(crate) id: String,
    pub(crate) bytes: usize,
    pub(crate) ms: u64,
}

pub(crate) fn conversation(
    view: &Query<'_>,
    project: &str,
    id: &str,
) -> Result<Option<QaConversation>, SqlError> {
    store::conversation(view, project, id)
}

pub(crate) fn conversations(
    view: &Query<'_>,
    project: &str,
    before: (i64, &str),
    limit: u32,
) -> Result<Vec<(i64, QaConversation)>, SqlError> {
    store::conversations(view, project, before, limit)
}

pub(crate) fn create(tx: &mut Tx<'_>, id: &str, title: &str) -> Result<(), SqlError> {
    store::create(tx, id, title)
}

pub(crate) fn rename(tx: &mut Tx<'_>, id: &str, title: &str) -> Result<bool, SqlError> {
    store::rename(tx, id, title)
}

pub(crate) fn running(view: &Query<'_>, conversation: &str) -> Result<bool, SqlError> {
    store::running(view, conversation)
}

pub(crate) fn delete(tx: &mut Tx<'_>, id: &str) -> Result<bool, SqlError> {
    store::delete(tx, id)
}

pub(crate) fn turn_page(
    view: &Query<'_>,
    conversation: &str,
    before: (i64, &str),
    limit: u32,
) -> Result<Vec<(i64, String)>, SqlError> {
    store::turn_page(view, conversation, before, limit)
}

pub(crate) fn turn(
    view: &Query<'_>,
    project: &str,
    id: &str,
) -> Result<Option<StoredTurn>, SqlError> {
    store::turn(view, project, id)
}

pub(crate) fn completed_context(
    view: &Query<'_>,
    conversation: &str,
    limit: u32,
) -> Result<Vec<String>, SqlError> {
    store::completed_context(view, conversation, limit)
}

pub(crate) fn start(
    tx: &mut Tx<'_>,
    op: &str,
    turn: &QaTurn,
    revision: i64,
    context: &[String],
) -> Result<(), SqlError> {
    store::start(tx, op, turn, revision, context)
}

pub(crate) fn cancel_state(view: &Query<'_>, id: &str) -> Result<Option<QaCancelState>, SqlError> {
    store::cancel_state(view, id)
}

pub(crate) fn cancel(tx: &mut Tx<'_>, id: &str) -> Result<(), SqlError> {
    store::cancel(tx, id)
}

pub(crate) fn finish(
    tx: &mut Tx<'_>,
    turn: &mut QaTurn,
    sources: &[Value],
    new_id: fn() -> Result<String, SqlError>,
) -> Result<(), SqlError> {
    store::finish(tx, turn, sources, new_id)
}

pub(crate) fn admit(
    tx: &mut Tx<'_>,
    turn: &QaTurn,
    exchange: &str,
    revision: i64,
    payload: &str,
    digest: &str,
    sources: &[Value],
) -> Result<bool, SqlError> {
    store::admit(tx, turn, exchange, revision, payload, digest, sources)
}

pub(crate) fn reject(
    tx: &mut Tx<'_>,
    turn: &QaTurn,
    exchange: &str,
    revision: i64,
) -> Result<(), SqlError> {
    store::reject(tx, turn, exchange, revision)
}

pub(crate) struct ExchangeFinish<'a> {
    pub(crate) status: &'a str,
    pub(crate) reason: Option<&'a str>,
    pub(crate) output: Option<&'a str>,
    pub(crate) elapsed_ms: u64,
    pub(crate) input_tokens: Option<u64>,
    pub(crate) output_tokens: Option<u64>,
}

pub(crate) fn close_exchange(
    tx: &mut Tx<'_>,
    id: &str,
    finish: ExchangeFinish<'_>,
) -> Result<(), SqlError> {
    store::close_exchange(tx, id, finish)
}

pub(crate) fn reserve(
    tx: &mut Tx<'_>,
    turn: &str,
    conversation: &str,
    id: String,
    ordinal: u32,
    bytes: usize,
    ms: u64,
) -> Result<Option<Reservation>, SqlError> {
    store::reserve(tx, turn, conversation, id, ordinal, bytes, ms)
}

pub(crate) fn settle(
    tx: &mut Tx<'_>,
    reservation: &Reservation,
    conversation: &str,
    bytes: usize,
    ms: u64,
    admitted: usize,
) -> Result<(), SqlError> {
    store::settle(tx, reservation, conversation, bytes, ms, admitted)
}
