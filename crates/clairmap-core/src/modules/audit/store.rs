//! 审计链的存储：`aud_event` 与 `aud_head` 的 SQL。本模块私有（ARC-005），只经 [`SqlAuditor`](super::SqlAuditor)、
//! [`verify_chain`](super::verify_chain)、检查点与查询使用。
//!
//! 写入只在调用方已开启的写事务里进行（`Tx`）；这里不开事务、不提交。

use serde_json::Value;

use super::event::EventFields;
use super::list::EventSummary;
use super::query::{EventFilter, PageSpec};
use crate::infra::db::{AuditError, Param, Query, Row, SqlError, Tx};

/// 链头。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Head {
    pub(super) last_seq: u64,
    pub(super) last_hash: String,
    pub(super) last_checkpoint_seq: u64,
}

fn head_from_row(row: &Row<'_>) -> Result<Head, SqlError> {
    Ok(Head {
        last_seq: u64::try_from(row.get_i64(0)?).unwrap_or(u64::MAX),
        last_hash: row.get_text(1)?,
        last_checkpoint_seq: u64::try_from(row.get_i64(2)?).unwrap_or(u64::MAX),
    })
}

const HEAD_SQL: &str =
    "SELECT last_seq, last_hash, last_checkpoint_seq FROM aud_head WHERE name = 'main'";

/// 事务内读取链头（含本事务已追加的事件）。
pub(super) fn read_head(tx: &Tx<'_>) -> Result<Head, AuditError> {
    tx.query_opt(HEAD_SQL, &[], head_from_row)?
        .ok_or(AuditError::Unavailable("链头缺失"))
}

/// 写检查点的事务里读取链头（含本事务已追加的事件）；链头缺失是 `SqlError`（没有行）。
pub(super) fn read_head_in_tx(tx: &Tx<'_>) -> Result<Head, SqlError> {
    tx.query_view().query_row(HEAD_SQL, &[], head_from_row)
}

/// 自上一个有效检查点（结果为 `success` 的检查点事件）以来的事件数；还没有检查点时是全部事件数。
///
/// 不看链头的 `last_checkpoint_seq`：它也会被失败的检查点尝试推进，而失败的尝试不算检查点（log-events.md 第 4.5 节）。
/// 只读两个索引查找：链头与 `aud_event_action (action, seq)`。
pub(super) fn events_since_checkpoint(view: &Query<'_>) -> Result<u64, SqlError> {
    let Some(head) = read_head_view(view)? else {
        return Ok(0);
    };
    let last = view.query_i64(
        "SELECT coalesce(max(seq), 0) FROM aud_event WHERE action = 'checkpoint' AND outcome = 'success'",
        &[],
    )?;
    let last = u64::try_from(last).unwrap_or(0);
    Ok(head.last_seq.saturating_sub(last))
}

/// 筛选条件的 `WHERE` 子句与参数（`log query`，LOG-007）。全部条件取“与”，动作之间取“或”；没有条件时是 `1`。
fn filter_clause<'a>(filter: &'a EventFilter<'a>) -> (String, Vec<Param<'a>>) {
    let mut conditions: Vec<String> = Vec::new();
    let mut params: Vec<Param<'a>> = Vec::new();
    if !filter.actions.is_empty() {
        let marks: Vec<String> = filter
            .actions
            .iter()
            .map(|action| {
                params.push(Param::from(action.as_str()));
                format!("?{}", params.len())
            })
            .collect();
        conditions.push(format!("action IN ({})", marks.join(", ")));
    }
    for (column, value) in [("via", filter.via), ("outcome", filter.outcome)] {
        if let Some(value) = value {
            params.push(Param::from(value));
            conditions.push(format!("{column} = ?{}", params.len()));
        }
    }
    if let Some(since) = filter.since {
        params.push(Param::from(since));
        conditions.push(format!("time >= ?{}", params.len()));
    }
    if let Some(until) = filter.until {
        params.push(Param::from(until));
        conditions.push(format!("time < ?{}", params.len()));
    }
    let clause = if conditions.is_empty() {
        "1".to_string()
    } else {
        conditions.join(" AND ")
    };
    (clause, params)
}

/// 问答的查询与发放许可会推进审计链，但不改变可检索的资料事实。
pub(super) fn qa_data_revision(view: &Query<'_>) -> Result<u64, SqlError> {
    let revision = view.query_i64(
        "SELECT COALESCE(MAX(seq), 0) FROM aud_event
         WHERE action NOT IN (
             'qa_conversation_change', 'qa_turn', 'qa_cancel', 'qa_tool', 'qa_send', 'llm_dispatch'
         ) AND (action <> 'llm_call' OR json_extract(detail, '$.exchange_id') IS NULL)",
        &[],
    )?;
    u64::try_from(revision).map_err(|_| SqlError::row_shape(0))
}

/// 图谱游标只关心可能触及图谱、证据和规则配置的事件。检索、风险和问答的派生事件不改变这些输入。
pub(super) fn graph_data_revision(view: &Query<'_>) -> Result<u64, SqlError> {
    let revision = view.query_i64(
        "SELECT COALESCE(MAX(seq), 0) FROM aud_event
         WHERE action NOT IN (
             'search_index', 'risk_analyze', 'finding_decision',
             'qa_conversation_change', 'qa_turn', 'qa_cancel', 'qa_tool', 'qa_send', 'llm_dispatch'
         ) AND (action <> 'llm_call' OR (CASE WHEN json_valid(detail) THEN json_extract(detail, '$.exchange_id') END) IS NULL)
           AND (action <> 'graph_project' OR (CASE WHEN json_valid(detail) THEN json_extract(detail, '$.op') END) IS NOT 'overview_summary')",
        &[],
    )?;
    u64::try_from(revision).map_err(|_| SqlError::row_shape(0))
}

pub(super) fn changed_within(
    view: &Query<'_>,
    seq: u64,
    time: std::time::Duration,
) -> Result<bool, SqlError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let text = |at: std::time::Duration| {
        crate::infra::db::rfc3339_utc_ms(u64::try_from(at.as_millis()).unwrap_or(u64::MAX))
    };
    // 事件时刻的文本按字典序就是先后。
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM aud_event WHERE seq = ?1 AND time > ?2 AND time <= ?3)",
        &[
            i64::try_from(seq)
                .map_err(|_| SqlError::row_shape(0))?
                .into(),
            text(now.saturating_sub(time)).as_str().into(),
            text(now).as_str().into(),
        ],
    )? == 1)
}

/// 符合条件的事件数。
pub(super) fn count_events(view: &Query<'_>, filter: &EventFilter<'_>) -> Result<u64, SqlError> {
    let (clause, params) = filter_clause(filter);
    let count = view.query_i64(
        &format!("SELECT count(*) FROM aud_event WHERE {clause}"),
        &params,
    )?;
    Ok(u64::try_from(count).unwrap_or(0))
}

/// 一页事件：按 `(time, seq)` 排序（`newest_first` 时降序），`after` 是键集分页的起点（不含）。
///
/// 排序可以直接走 `aud_event_time` 索引：索引条目按 `(time, rowid)` 排列，`seq` 就是 rowid。
pub(super) fn page_events(
    view: &Query<'_>,
    filter: &EventFilter<'_>,
    page: &PageSpec<'_>,
) -> Result<Vec<EventSummary>, SqlError> {
    let (clause, mut params) = filter_clause(filter);
    let (direction, beyond) = if page.newest_first {
        ("DESC", "<")
    } else {
        ("ASC", ">")
    };
    let mut keyset = String::new();
    if let Some((time, seq)) = page.after {
        params.push(Param::from(time));
        let time_mark = params.len();
        params.push(Param::from(i64::try_from(seq).unwrap_or(i64::MAX)));
        keyset = format!(
            " AND (time, seq) {beyond} (?{time_mark}, ?{})",
            params.len()
        );
    }
    params.push(Param::from(i64::from(page.limit)));
    let limit_mark = params.len();
    params.push(Param::from(i64::try_from(page.offset).unwrap_or(i64::MAX)));
    let offset_mark = params.len();
    let sql = format!(
        "SELECT seq, time, client_id, project_id, via, action, outcome, target, detail FROM aud_event \
         WHERE ({clause}){keyset} ORDER BY time {direction}, seq {direction} \
         LIMIT ?{limit_mark} OFFSET ?{offset_mark}"
    );
    view.query_all(&sql, &params, |row| {
        Ok(EventSummary {
            seq: u64::try_from(row.get_i64(0)?).unwrap_or(0),
            time: row.get_text(1)?,
            client_id: row.get_text(2)?,
            project_id: row.get_opt_text(3)?,
            via: row.get_text(4)?,
            action: row.get_text(5)?,
            outcome: row.get_text(6)?,
            target: row.get_opt_text(7)?,
            // 被改坏的 detail（不是合法 JSON）列为空：`log verify` 报告它
            detail: row
                .get_opt_text(8)?
                .and_then(|text| serde_json::from_str::<Value>(&text).ok()),
        })
    })
}

const MODEL_EVIDENCE_PAGE: &str = "SELECT seq, time, client_id, project_id, via, action, outcome, target, detail \
     FROM aud_event INDEXED BY aud_event_action \
     WHERE action = ?1 AND seq >= ?2 ORDER BY seq LIMIT 256";

/// 两种动作各自按序号扫描。升级只会合并证据，无需归并两个动作的顺序。
pub(super) fn for_each_model_evidence(
    view: &Query<'_>,
    mut visit: impl FnMut(i64, Option<&str>, Option<&Value>),
) -> Result<(), SqlError> {
    // xtask-allow(R1): llm_call 用作 aud_event.action 的筛选值。
    for action in ["llm_call", "llm_queue_change"] {
        let mut start = i64::MIN;
        loop {
            let mut last = None;
            view.for_each(MODEL_EVIDENCE_PAGE, &[action.into(), start.into()], |row| {
                let seq = row.get_i64(0)?;
                // 与按时间的查询校验相同的列，即使升级只用 target 和 detail。
                row.get_text(1)?;
                row.get_text(2)?;
                row.get_opt_text(3)?;
                row.get_text(4)?;
                row.get_text(5)?;
                row.get_text(6)?;
                let target = row.get_opt_text(7)?;
                let detail = row
                    .get_opt_text(8)?
                    .and_then(|text| serde_json::from_str(&text).ok());
                visit(seq, target.as_deref(), detail.as_ref());
                last = Some(seq);
                Ok(true)
            })?;
            let Some(next) = last.and_then(|seq| seq.checked_add(1)) else {
                break;
            };
            start = next;
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn log_007_model_evidence_pages_seek_the_action_sequence_index() {
    let db = super::tests::Env::new().open_project();
    for start in [i64::MIN, 257] {
        let plan = db
            .read(|view| {
                view.query_all(
                    &format!("EXPLAIN QUERY PLAN {MODEL_EVIDENCE_PAGE}"),
                    // xtask-allow(R1): llm_call 用作执行计划夹具的动作参数。
                    &["llm_call".into(), start.into()],
                    |row| row.get_text(3),
                )
            })
            .unwrap();
        println!("起点 {start}：{plan:?}");
        assert_eq!(plan.len(), 1);
        assert!(plan[0].starts_with("SEARCH aud_event USING INDEX aud_event_action"));
        assert!(plan[0].contains("action=? AND seq>?"));
    }
}

/// 只读视图读取链头；表不存在或链头缺失时返回 `None`。
pub(super) fn read_head_view(view: &Query<'_>) -> Result<Option<Head>, SqlError> {
    if !tables_exist(view)? {
        return Ok(None);
    }
    view.query_opt(HEAD_SQL, &[], head_from_row)
}

/// 两张审计表是否都已建好。
pub(super) fn tables_exist(view: &Query<'_>) -> Result<bool, SqlError> {
    let count = view.query_i64(
        "SELECT count(*) FROM sqlite_master \
         WHERE type = 'table' AND name IN ('aud_event', 'aud_head')",
        &[],
    )?;
    Ok(count == 2)
}

/// 追加一行。触发器负责校验序号与前一条哈希，违反时整个事务失败。
pub(super) fn insert_event(
    tx: &mut Tx<'_>,
    fields: &EventFields,
    detail_text: Option<&str>,
    hash: &str,
) -> Result<(), AuditError> {
    let seq = i64::try_from(fields.seq).map_err(|_| AuditError::Encode("序号超出范围"))?;
    tx.execute(
        "INSERT INTO aud_event \
         (seq, id, schema_version, time, client_id, project_id, via, action, outcome, target, detail, prev_hash, hash) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        &[
            Param::from(seq),
            Param::from(&fields.id),
            Param::from(fields.schema_version),
            Param::from(&fields.time),
            Param::from(&fields.client_id),
            Param::from(fields.project_id.as_ref()),
            Param::from(&fields.via),
            Param::from(&fields.action),
            Param::from(&fields.outcome),
            Param::from(fields.target.as_ref()),
            Param::from(detail_text),
            Param::from(&fields.prev_hash),
            Param::from(hash),
        ],
    )?;
    Ok(())
}

/// 校验用的行：事件字段加上库里存的哈希。
pub(super) struct StoredEvent {
    pub(super) fields: Option<EventFields>,
    pub(super) seq: Option<u64>,
    pub(super) stored_hash: String,
}

/// 逐行读取全部事件（按 `seq` 升序），回调返回 `false` 时提前结束。
///
/// 行无法还原为事件（列类型不对、`detail` 不是合法 JSON 等）时 `fields` 为 `None`，由校验报告为畸形行。
pub(super) fn for_each_event(
    view: &Query<'_>,
    mut visit: impl FnMut(StoredEvent) -> bool,
) -> Result<(), SqlError> {
    view.for_each(
        "SELECT seq, id, schema_version, time, client_id, project_id, via, action, outcome, target, detail, prev_hash, hash \
         FROM aud_event ORDER BY seq",
        &[],
        |row| Ok(visit(read_event(row))),
    )
}

/// 同 [`for_each_event`]，只读某个动作、某个 `target` 的事件（筛选在 SQL 里做）。
pub(super) fn for_each_event_of(
    view: &Query<'_>,
    action: &str,
    target: &str,
    mut visit: impl FnMut(StoredEvent) -> bool,
) -> Result<(), SqlError> {
    view.for_each(
        "SELECT seq, id, schema_version, time, client_id, project_id, via, action, outcome, target, detail, prev_hash, hash \
         FROM aud_event WHERE action = ?1 AND target = ?2 ORDER BY seq",
        &[Param::from(action), Param::from(target)],
        |row| Ok(visit(read_event(row))),
    )
}

fn read_event(row: &Row<'_>) -> StoredEvent {
    let seq = row.get_i64(0).ok().and_then(|seq| u64::try_from(seq).ok());
    let stored_hash = row.get_text(12).unwrap_or_default();
    let fields = (|| -> Result<Option<EventFields>, SqlError> {
        let Some(seq) = seq else { return Ok(None) };
        let detail = match row.get_opt_text(10)? {
            Some(text) => match serde_json::from_str::<Value>(&text) {
                Ok(value) => Some(value),
                Err(_) => return Ok(None),
            },
            None => None,
        };
        Ok(Some(EventFields {
            schema_version: u32::try_from(row.get_i64(2)?).unwrap_or(u32::MAX),
            id: row.get_text(1)?,
            seq,
            time: row.get_text(3)?,
            client_id: row.get_text(4)?,
            project_id: row.get_opt_text(5)?,
            via: row.get_text(6)?,
            action: row.get_text(7)?,
            outcome: row.get_text(8)?,
            target: row.get_opt_text(9)?,
            detail,
            prev_hash: row.get_text(11)?,
        }))
    })()
    .unwrap_or(None);
    StoredEvent {
        fields,
        seq,
        stored_hash,
    }
}
