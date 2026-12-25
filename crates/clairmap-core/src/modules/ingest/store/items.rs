//! `ing_item`（批内条目结果，L 类）的 SQL。
//!
//! 条目的排序键是 `(seq, item_key)`：`seq` 是遍历序号，`item_key` 是出处 ID 去掉前缀的 32 位十六进制，
//! 两者合起来让分页与排序在任何情况下都确定。

use super::{opt_blob, opt_u64, to_i64, to_u64};
use crate::infra::db::{Param, Query, Row, SqlError, Tx};

/// 一个条目的结果。路径是资料里的文本（不可信）。
pub(crate) struct NewItem<'a> {
    pub(crate) batch_id: &'a str,
    pub(crate) item_key: &'a str,
    /// 遍历序号。
    pub(crate) seq: u64,
    /// `file`、`dir` 或 `link`。
    pub(crate) entry: &'a str,
    /// `imported`、`duplicate`、`skipped` 或 `failed`。
    pub(crate) status: &'a str,
    pub(crate) reason: Option<&'a str>,
    pub(crate) provenance_id: Option<&'a str>,
    pub(crate) document_id: Option<&'a str>,
    /// 路径的展示形式；笔记批次为空串。
    pub(crate) path: &'a str,
    /// 路径有损时的无损字节。
    pub(crate) path_raw: Option<&'a [u8]>,
    pub(crate) size: Option<u64>,
    pub(crate) finished_ms: i64,
    /// 重复项是不是把查不到的资料重新登记了；不是重复项，或由旧版记下、分不出来时为空。
    pub(crate) restored: Option<bool>,
}

/// `ing_item` 的一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ItemRow {
    pub(crate) item_key: String,
    pub(crate) seq: u64,
    pub(crate) entry: String,
    pub(crate) status: String,
    pub(crate) reason: Option<String>,
    pub(crate) provenance_id: Option<String>,
    pub(crate) document_id: Option<String>,
    pub(crate) path: String,
    pub(crate) path_raw: Option<Vec<u8>>,
    pub(crate) size: Option<u64>,
    pub(crate) finished_ms: i64,
    /// 重复项是不是把查不到的资料重新登记了；不是重复项，或由旧版记下、分不出来时为空。
    pub(crate) restored: Option<bool>,
}

/// 按（种类，状态）分组的合计。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StatusTotal {
    pub(crate) entry: String,
    pub(crate) status: String,
    pub(crate) count: u64,
    /// 条目大小之和（没有大小的按 0 计）。
    pub(crate) bytes: u64,
    /// 其中重新登记的条目数。
    pub(crate) restored: u64,
    /// 其中没有记下是不是重新登记的条目数。
    pub(crate) unmarked: u64,
}

/// 续导时要复核对象的条目：已完成（新增或重复）、最近提交的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecheckRow {
    pub(crate) item_key: String,
    /// 遍历序号（备用数据流的条目与宿主文件同号：复核不通过时据此重试宿主的流，ADR-0036 D67）。
    pub(crate) seq: u64,
    pub(crate) document_id: String,
    /// 对象 ID（64 位十六进制）。
    pub(crate) object_id: String,
    /// 文档的明文大小。
    pub(crate) size: u64,
}

/// 查询的列。末列是 `path_raw` 是否非空的标志（`Row` 没有可空二进制列的读取方法，非空才读取）。
const COLUMNS: &str = "item_key, seq, entry, status, reason, provenance_id, document_id, path, \
     path_raw, size, finished_ms, path_raw IS NOT NULL, restored";

fn from_row(row: &Row<'_>) -> Result<ItemRow, SqlError> {
    Ok(ItemRow {
        item_key: row.get_text(0)?,
        seq: to_u64(row.get_i64(1)?),
        entry: row.get_text(2)?,
        status: row.get_text(3)?,
        reason: row.get_opt_text(4)?,
        provenance_id: row.get_opt_text(5)?,
        document_id: row.get_opt_text(6)?,
        path: row.get_text(7)?,
        path_raw: if row.get_i64(11)? == 1 {
            Some(row.get_blob(8)?)
        } else {
            None
        },
        size: row.get_opt_i64(9)?.map(to_u64),
        finished_ms: row.get_i64(10)?,
        restored: row.get_opt_i64(12)?.map(|value| value != 0),
    })
}

/// 写入或覆盖一个条目（续导时重试的失败项覆盖旧行）。
pub(crate) fn upsert_item(tx: &mut Tx<'_>, item: &NewItem<'_>) -> Result<(), SqlError> {
    tx.execute(
        "INSERT INTO ing_item (batch_id, item_key, seq, entry, status, reason, provenance_id, \
         document_id, path, path_raw, size, finished_ms, restored) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
         ON CONFLICT(batch_id, item_key) DO UPDATE SET seq = excluded.seq, entry = excluded.entry, \
         status = excluded.status, reason = excluded.reason, provenance_id = excluded.provenance_id, \
         document_id = excluded.document_id, path = excluded.path, path_raw = excluded.path_raw, \
         size = excluded.size, finished_ms = excluded.finished_ms, \
         restored = excluded.restored, \
         read_as_outcome = CASE WHEN document_id IS excluded.document_id THEN read_as_outcome END, \
         read_as_task_id = CASE WHEN document_id IS excluded.document_id THEN read_as_task_id END",
        &[
            Param::from(item.batch_id),
            Param::from(item.item_key),
            Param::from(to_i64(item.seq)),
            Param::from(item.entry),
            Param::from(item.status),
            Param::from(item.reason),
            Param::from(item.provenance_id),
            Param::from(item.document_id),
            Param::from(item.path),
            opt_blob(item.path_raw),
            opt_u64(item.size),
            Param::from(item.finished_ms),
            Param::from(item.restored.map(i64::from)),
        ],
    )?;
    Ok(())
}

/// 按条目键找一个条目。
pub(crate) fn find_item(
    view: &Query<'_>,
    batch_id: &str,
    item_key: &str,
) -> Result<Option<ItemRow>, SqlError> {
    let sql = format!("SELECT {COLUMNS} FROM ing_item WHERE batch_id = ?1 AND item_key = ?2");
    view.query_opt(
        &sql,
        &[Param::from(batch_id), Param::from(item_key)],
        from_row,
    )
}

/// 批内条目，按 `(seq, item_key)` 升序分页。`status` 为空列全部状态。
pub(crate) fn list_items(
    view: &Query<'_>,
    batch_id: &str,
    status: Option<&str>,
    limit: u32,
    offset: u32,
) -> Result<Vec<ItemRow>, SqlError> {
    let sql = format!(
        "SELECT {COLUMNS} FROM ing_item WHERE batch_id = ?1 AND (?2 IS NULL OR status = ?2) \
         ORDER BY seq, item_key LIMIT ?3 OFFSET ?4"
    );
    view.query_all(
        &sql,
        &[
            Param::from(batch_id),
            Param::from(status),
            Param::from(limit),
            Param::from(offset),
        ],
        from_row,
    )
}

/// 批内某种类、某状态、某原因码的条目数（收尾时数“因为没有加 `--recursive` 而没有进入的子目录”用）。
pub(crate) fn count_with_reason(
    view: &Query<'_>,
    batch_id: &str,
    entry: &str,
    status: &str,
    reason: &str,
) -> Result<u64, SqlError> {
    Ok(to_u64(view.query_i64(
        "SELECT count(*) FROM ing_item WHERE batch_id = ?1 AND entry = ?2 AND status = ?3 AND reason = ?4",
        &[
            Param::from(batch_id),
            Param::from(entry),
            Param::from(status),
            Param::from(reason),
        ],
    )?))
}

/// 批内条目数。`status` 为空数全部状态。
pub(crate) fn count_items(
    view: &Query<'_>,
    batch_id: &str,
    status: Option<&str>,
) -> Result<u64, SqlError> {
    Ok(to_u64(view.query_i64(
        "SELECT count(*) FROM ing_item WHERE batch_id = ?1 AND (?2 IS NULL OR status = ?2)",
        &[Param::from(batch_id), Param::from(status)],
    )?))
}

/// 按（种类，状态）分组的条目数与大小之和：收尾时据此重算批次的全部计数。
pub(crate) fn status_totals(
    view: &Query<'_>,
    batch_id: &str,
) -> Result<Vec<StatusTotal>, SqlError> {
    view.query_all(
        "SELECT entry, status, count(*), coalesce(sum(size), 0), coalesce(sum(restored), 0), \
         count(*) - count(restored) FROM ing_item WHERE batch_id = ?1 \
         GROUP BY entry, status ORDER BY entry, status",
        &[Param::from(batch_id)],
        |row| {
            Ok(StatusTotal {
                entry: row.get_text(0)?,
                status: row.get_text(1)?,
                count: to_u64(row.get_i64(2)?),
                bytes: to_u64(row.get_i64(3)?),
                restored: to_u64(row.get_i64(4)?),
                unmarked: to_u64(row.get_i64(5)?),
            })
        },
    )
}

/// 逐个访问已完成（`imported`、`duplicate`）条目的键，供续导预取“已完成集合”；回调返回 `false` 提前结束。
/// 流式读取，不把全部键先装进内存。
pub(crate) fn for_each_completed_key(
    view: &Query<'_>,
    batch_id: &str,
    mut visit: impl FnMut(&str) -> bool,
) -> Result<(), SqlError> {
    view.for_each(
        "SELECT item_key FROM ing_item WHERE batch_id = ?1 AND status IN ('imported', 'duplicate')",
        &[Param::from(batch_id)],
        |row| Ok(visit(&row.get_text(0)?)),
    )
}

/// 最近完成（`finished_ms` 最大，同刻按 `seq` 大者优先）的 `limit` 个新增或重复条目，连同它们的对象 ID 与大小：
/// 续导时复核这些对象（掉电可能丢掉最近一组的对象文件）。
pub(crate) fn recent_completed(
    view: &Query<'_>,
    batch_id: &str,
    limit: u32,
) -> Result<Vec<RecheckRow>, SqlError> {
    view.query_all(
        "SELECT i.item_key, i.seq, d.document_id, d.object_id, d.size \
         FROM ing_item i JOIN ing_document d ON d.document_id = i.document_id \
         WHERE i.batch_id = ?1 AND i.status IN ('imported', 'duplicate') AND d.deleted = 0 \
         ORDER BY i.finished_ms DESC, i.seq DESC LIMIT ?2",
        &[Param::from(batch_id), Param::from(limit)],
        |row| {
            Ok(RecheckRow {
                item_key: row.get_text(0)?,
                seq: to_u64(row.get_i64(1)?),
                document_id: row.get_text(2)?,
                object_id: row.get_text(3)?,
                size: to_u64(row.get_i64(4)?),
            })
        },
    )
}

/// 批内有失败条目的遍历序号（去重）：续导时宿主文件已完成、而它的某条备用数据流失败的，按这个序号重新枚举并重试它的流
/// （流的条目与宿主同号，ADR-0036 D67）。失败的普通文件、目录也在里面，它们本来就会重新处理，多出来的只是无害的序号。
pub(crate) fn failed_seqs(view: &Query<'_>, batch_id: &str) -> Result<Vec<u64>, SqlError> {
    view.query_all(
        "SELECT DISTINCT seq FROM ing_item WHERE batch_id = ?1 AND status = 'failed'",
        &[Param::from(batch_id)],
        |row| Ok(to_u64(row.get_i64(0)?)),
    )
}
