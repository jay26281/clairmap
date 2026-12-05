//! 读取审计事件（只读）：命令层的日志查看（`log query` 的输出行就是 [`EventSummary`]）与一致性测试用它，
//! 不必也不能直接读 `aud_` 表（ARC-005）。

use clairmap_contracts::audit::AuditAction;
use serde_json::Value;

use super::store;
use crate::infra::db::{Db, DbError, Query, SqlError, enum_text};

/// 一条审计事件的常用字段（不含哈希）。`action`、`outcome`、`via` 保持为文本，较新的程序写入的新取值也能列出。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EventSummary {
    /// 链内序号，从 1 起。
    pub(crate) seq: u64,
    /// 事件时间（RFC 3339，UTC）。
    pub(crate) time: String,
    /// 产生事件的客户端。
    pub(crate) client_id: String,
    /// 所属项目；全局事件为 `None`。
    pub(crate) project_id: Option<String>,
    /// 入口。
    pub(crate) via: String,
    /// 动作。
    pub(crate) action: String,
    /// 结果。
    pub(crate) outcome: String,
    /// 操作对象的 ID。
    pub(crate) target: Option<String>,
    /// 补充信息。
    pub(crate) detail: Option<Value>,
}

// 只有测试使用：`clairmap log query` 走带筛选与分页的 `query::page_events`，这里留给一致性测试一次读出整条链
#[cfg_attr(not(test), allow(dead_code))]
/// 按序号升序列出 `db` 自己的审计链上的全部事件（全局库列全局链，项目库列该项目的链）。
/// 无法还原为事件的畸形行被跳过：它们由 [`verify_chain`](super::verify_chain) 报告。
pub(crate) fn list_events(db: &Db) -> Result<Vec<EventSummary>, DbError> {
    let mut out = Vec::new();
    db.read(|view| {
        store::for_each_event(view, |stored| {
            if let Some(fields) = stored.fields {
                out.push(EventSummary {
                    seq: fields.seq,
                    time: fields.time,
                    client_id: fields.client_id,
                    project_id: fields.project_id,
                    via: fields.via,
                    action: fields.action,
                    outcome: fields.outcome,
                    target: fields.target,
                    detail: fields.detail,
                });
            }
            true
        })
    })?;
    Ok(out)
}

/// 某个动作、某个对象（`target`）的事件，按序号升序，在调用方给的视图上读：写事务里查重时传 `Tx::query_view()`，
/// 判断与随后的追加在同一个写锁内（`key import` 的延后补记，SEC-014）。畸形行被跳过。
pub(crate) fn events_of(
    view: &Query<'_>,
    action: AuditAction,
    target: &str,
) -> Result<Vec<EventSummary>, SqlError> {
    let Some(action) = enum_text(&action) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    store::for_each_event_of(view, &action, target, |stored| {
        if let Some(fields) = stored.fields {
            out.push(EventSummary {
                seq: fields.seq,
                time: fields.time,
                client_id: fields.client_id,
                project_id: fields.project_id,
                via: fields.via,
                action: fields.action,
                outcome: fields.outcome,
                target: fields.target,
                detail: fields.detail,
            });
        }
        true
    })?;
    Ok(out)
}
