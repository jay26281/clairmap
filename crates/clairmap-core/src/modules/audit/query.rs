//! 审计查询（LOG-007，ADR-0033 第 3 节）：按动作、入口、结果、时间筛选一条链上的事件，筛选与分页都下推到 SQL。
//!
//! 一次只查一条链（一个库文件）；跨链（`log query --all`）由命令层把各链按同一个排序键归并，每条链只按需取若干页
//! （键集分页，[`PageSpec::after`]），不把整条链读进内存。
//!
//! 只读：调用方在读连接（[`Db::read`](crate::infra::db::Db::read) 或只读打开的库）的快照里调用，不记任何事件。
//! 时间条件是已经规范化的存储形式（UTC、三位毫秒、`Z` 结尾），按文本比较即按时间比较。

use super::list::EventSummary;
use super::store;
use crate::infra::db::{Query, SqlError};

/// 筛选条件：全部取“与”；`actions` 内部取“或”，为空表示不限动作。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct EventFilter<'a> {
    /// 动作名（如 `import`）；为空不限。
    pub(crate) actions: &'a [String],
    /// 入口（如 `cli`）。
    pub(crate) via: Option<&'a str>,
    /// 结果（`success`、`failure`、`denied`）。
    pub(crate) outcome: Option<&'a str>,
    /// 起点（含），存储形式的时间文本。
    pub(crate) since: Option<&'a str>,
    /// 终点（不含），存储形式的时间文本。
    pub(crate) until: Option<&'a str>,
}

/// 一页的取法。
#[derive(Debug, Clone, Copy)]
pub(crate) struct PageSpec<'a> {
    /// 最新的在前（按 `(time, seq)` 降序）；否则升序。
    pub(crate) newest_first: bool,
    /// 键集分页的起点（不含）：上一页最后一条的 `(time, seq)`。
    pub(crate) after: Option<(&'a str, u64)>,
    /// 最多几条。
    pub(crate) limit: u32,
    /// 先跳过几条。
    pub(crate) offset: u64,
}

pub(crate) fn graph_data_revision(view: &Query<'_>) -> Result<u64, SqlError> {
    store::graph_data_revision(view)
}

/// 这条事件是不是刚发生。时钟往回调过、事件落在将来时不算，不会一直等下去。
pub(crate) fn changed_within(
    view: &Query<'_>,
    seq: u64,
    time: std::time::Duration,
) -> Result<bool, SqlError> {
    store::changed_within(view, seq, time)
}

/// 符合条件的事件数。
pub(crate) fn count_events(view: &Query<'_>, filter: &EventFilter<'_>) -> Result<u64, SqlError> {
    store::count_events(view, filter)
}

/// 问答读游标只因可能改变资料或授权的事件失效。
pub(crate) fn qa_data_revision(view: &Query<'_>) -> Result<u64, SqlError> {
    store::qa_data_revision(view)
}

/// 一页符合条件的事件，按 `(time, seq)` 排序。被改坏、无法解析的 `detail` 列为空（`log verify` 负责报告）。
pub(crate) fn page_events(
    view: &Query<'_>,
    filter: &EventFilter<'_>,
    page: &PageSpec<'_>,
) -> Result<Vec<EventSummary>, SqlError> {
    store::page_events(view, filter, page)
}

/// 迁移使用的模型证据事件。每个动作按 `seq` 分页，动作之间不保证顺序。
pub(crate) fn for_each_model_evidence(
    view: &Query<'_>,
    visit: impl FnMut(i64, Option<&str>, Option<&serde_json::Value>),
) -> Result<(), SqlError> {
    store::for_each_model_evidence(view, visit)
}
