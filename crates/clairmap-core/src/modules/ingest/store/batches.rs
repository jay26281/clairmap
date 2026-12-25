//! `ing_batch`（批次身份，S 类）与 `ing_batch_run`（本机运行结果，L 类）的 SQL。
//!
//! 运行状态在库里只有 `running` 与 `done`；“中断”是派生状态（`running` 而批次 ID 不在存活的长操作里），不落库。

use super::{to_i64, to_u64};
use crate::infra::db::{Param, Query, Row, SqlError, Tx};

/// 批次的各项计数。既是库里的累计值，也用作 [`add_counts`] 的增量。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    /// 扫描到的文件数。
    pub(crate) files_seen: u64,
    pub(crate) imported: u64,
    pub(crate) duplicate: u64,
    /// `duplicate` 里把查不到的资料重新登记了的份数。
    pub(crate) restored: u64,
    /// 有旧版程序记下的重复项，分不出 `restored`（库里存 `NULL`）。
    pub(crate) restored_unknown: bool,
    pub(crate) skipped: u64,
    pub(crate) failed: u64,
    /// 被跳过的目录数。
    pub(crate) dirs_skipped: u64,
    /// 其中因为没有加 `--recursive` 而没有进入的子目录数（`not_recursive`），含没有逐条记录的。
    pub(crate) dirs_not_recursive: u64,
    /// 新增内容的字节数。
    pub(crate) bytes_new: u64,
    /// 重复内容的字节数（没有重复存储）。
    pub(crate) bytes_dup: u64,
    /// 被重写的缺失或损坏对象数。
    pub(crate) repaired: u64,
    /// 因条目持久化上限而没有逐条记录的被跳过文件数。
    pub(crate) omitted_skipped: u64,
    /// 读到内容并登记的备用数据流个数（新增与重复都算；ADR-0036 D67）。条目表不区分文件与流，只能由导入过程累计。
    pub(crate) streams: u64,
}

impl Counts {
    /// `restored` 列的值：分不出来时是 `NULL`。
    fn restored_param(&self) -> Param<'static> {
        Param::from((!self.restored_unknown).then(|| to_i64(self.restored)))
    }
}

/// 新批次的身份。
pub(crate) struct NewBatch<'a> {
    pub(crate) batch_id: &'a str,
    /// `import`、`note` 或 `expand`（解析时展开容器，切片 5 起）。
    pub(crate) kind: &'a str,
    /// 来源；`None` 表示没有填。
    pub(crate) source: Option<&'a str>,
    /// `append` 或 `remind`。
    pub(crate) on_duplicate: &'a str,
}

/// 新批次的运行记录。
pub(crate) struct NewRun<'a> {
    pub(crate) batch_id: &'a str,
    /// `running` 或 `done`。
    pub(crate) state: &'a str,
    /// 规范化请求 JSON（含绝对路径）；笔记批次为空。
    pub(crate) request: Option<&'a str>,
    /// 请求的 HMAC；笔记批次为空。
    pub(crate) request_key: Option<&'a str>,
    pub(crate) started_ms: i64,
    pub(crate) finished_ms: Option<i64>,
    pub(crate) counts: Counts,
}

/// `ing_batch_run` 的一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunRow {
    pub(crate) state: String,
    pub(crate) request: Option<String>,
    pub(crate) request_key: Option<String>,
    pub(crate) runs: u32,
    pub(crate) started_ms: i64,
    pub(crate) finished_ms: Option<i64>,
    pub(crate) counts: Counts,
}

/// 一个批次：身份加（本机上的）运行记录。运行记录是 L 类，别的客户端同步来的批次没有它，所以是 `Option`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchRow {
    pub(crate) batch_id: String,
    pub(crate) kind: String,
    pub(crate) source: Option<String>,
    pub(crate) on_duplicate: String,
    pub(crate) created_by: String,
    /// 打包的 HLC（墙钟毫秒在高位）。
    pub(crate) created_hlc: i64,
    pub(crate) run: Option<RunRow>,
}

/// 同一请求的一个正在运行（或已中断）的批次。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunningBatch {
    pub(crate) batch_id: String,
    pub(crate) runs: u32,
}

/// 写入批次身份。
pub(crate) fn insert_batch(tx: &mut Tx<'_>, new: &NewBatch<'_>) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute(
        "INSERT INTO ing_batch (batch_id, kind, source, on_duplicate, created_by, created_hlc) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        &[
            Param::from(new.batch_id),
            Param::from(new.kind),
            Param::from(new.source),
            Param::from(new.on_duplicate),
            Param::from(&client),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

/// 写入运行记录（`runs` 从 1 起）。
pub(crate) fn insert_run(tx: &mut Tx<'_>, new: &NewRun<'_>) -> Result<(), SqlError> {
    let counts = &new.counts;
    tx.execute(
        "INSERT INTO ing_batch_run (batch_id, state, request, request_key, runs, started_ms, finished_ms, \
         files_seen, imported, duplicate, skipped, failed, dirs_skipped, bytes_new, bytes_dup, repaired, \
         omitted_skipped, dirs_not_recursive, streams, restored) \
         VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
        &[
            Param::from(new.batch_id),
            Param::from(new.state),
            Param::from(new.request),
            Param::from(new.request_key),
            Param::from(new.started_ms),
            Param::from(new.finished_ms),
            Param::from(to_i64(counts.files_seen)),
            Param::from(to_i64(counts.imported)),
            Param::from(to_i64(counts.duplicate)),
            Param::from(to_i64(counts.skipped)),
            Param::from(to_i64(counts.failed)),
            Param::from(to_i64(counts.dirs_skipped)),
            Param::from(to_i64(counts.bytes_new)),
            Param::from(to_i64(counts.bytes_dup)),
            Param::from(to_i64(counts.repaired)),
            Param::from(to_i64(counts.omitted_skipped)),
            Param::from(to_i64(counts.dirs_not_recursive)),
            Param::from(to_i64(counts.streams)),
            counts.restored_param(),
        ],
    )?;
    Ok(())
}

/// 把增量加到批次的累计计数上（每个组事务调用一次）。批次的运行记录不存在返回 `false`。
/// `restored` 已是 `NULL`（续导旧版留下的批次）时加了仍是 `NULL`。
pub(crate) fn add_counts(
    tx: &mut Tx<'_>,
    batch_id: &str,
    delta: &Counts,
) -> Result<bool, SqlError> {
    let changed = tx.execute(
        "UPDATE ing_batch_run SET files_seen = files_seen + ?2, imported = imported + ?3, \
         duplicate = duplicate + ?4, skipped = skipped + ?5, failed = failed + ?6, \
         dirs_skipped = dirs_skipped + ?7, bytes_new = bytes_new + ?8, bytes_dup = bytes_dup + ?9, \
         repaired = repaired + ?10, omitted_skipped = omitted_skipped + ?11, \
         dirs_not_recursive = dirs_not_recursive + ?12, streams = streams + ?13, \
         restored = restored + ?14 \
         WHERE batch_id = ?1",
        &[
            Param::from(batch_id),
            Param::from(to_i64(delta.files_seen)),
            Param::from(to_i64(delta.imported)),
            Param::from(to_i64(delta.duplicate)),
            Param::from(to_i64(delta.skipped)),
            Param::from(to_i64(delta.failed)),
            Param::from(to_i64(delta.dirs_skipped)),
            Param::from(to_i64(delta.bytes_new)),
            Param::from(to_i64(delta.bytes_dup)),
            Param::from(to_i64(delta.repaired)),
            Param::from(to_i64(delta.omitted_skipped)),
            Param::from(to_i64(delta.dirs_not_recursive)),
            Param::from(to_i64(delta.streams)),
            Param::from(to_i64(delta.restored)),
        ],
    )?;
    Ok(changed == 1)
}

/// 续导开始：运行次数加一。只有仍是 `running` 的批次才会变；返回是否更新到了行
/// （没有则状态已被别的进程改变，调用方应放弃并重选批次）。
pub(crate) fn bump_runs(tx: &mut Tx<'_>, batch_id: &str) -> Result<bool, SqlError> {
    let changed = tx.execute(
        "UPDATE ing_batch_run SET runs = runs + 1 WHERE batch_id = ?1 AND state = 'running'",
        &[Param::from(batch_id)],
    )?;
    Ok(changed == 1)
}

/// 收尾：置 `done`，记完成时间，并用 `totals` **覆盖**全部计数（收尾以从条目聚合的重算为准；`repaired` 与 `streams`
/// 不能由条目推出，调用方把库里已累计的值放进 `totals`）。
/// 只有仍是 `running` 的批次才会变；返回是否更新到了行。
pub(crate) fn finish_run(
    tx: &mut Tx<'_>,
    batch_id: &str,
    finished_ms: i64,
    totals: &Counts,
) -> Result<bool, SqlError> {
    let changed = tx.execute(
        "UPDATE ing_batch_run SET state = 'done', finished_ms = ?2, files_seen = ?3, imported = ?4, \
         duplicate = ?5, skipped = ?6, failed = ?7, dirs_skipped = ?8, bytes_new = ?9, bytes_dup = ?10, \
         repaired = ?11, omitted_skipped = ?12, dirs_not_recursive = ?13, streams = ?14, \
         restored = ?15 \
         WHERE batch_id = ?1 AND state = 'running'",
        &[
            Param::from(batch_id),
            Param::from(finished_ms),
            Param::from(to_i64(totals.files_seen)),
            Param::from(to_i64(totals.imported)),
            Param::from(to_i64(totals.duplicate)),
            Param::from(to_i64(totals.skipped)),
            Param::from(to_i64(totals.failed)),
            Param::from(to_i64(totals.dirs_skipped)),
            Param::from(to_i64(totals.bytes_new)),
            Param::from(to_i64(totals.bytes_dup)),
            Param::from(to_i64(totals.repaired)),
            Param::from(to_i64(totals.omitted_skipped)),
            Param::from(to_i64(totals.dirs_not_recursive)),
            Param::from(to_i64(totals.streams)),
            totals.restored_param(),
        ],
    )?;
    Ok(changed == 1)
}

/// 批次与运行记录的联合查询列。第 6 列是运行记录是否存在的标志，其余运行列用 `coalesce` 保证非空。
const COLUMNS: &str = "b.batch_id, b.kind, b.source, b.on_duplicate, b.created_by, b.created_hlc, \
     r.batch_id IS NOT NULL, coalesce(r.state, ''), r.request, r.request_key, coalesce(r.runs, 0), \
     coalesce(r.started_ms, 0), r.finished_ms, coalesce(r.files_seen, 0), coalesce(r.imported, 0), \
     coalesce(r.duplicate, 0), coalesce(r.skipped, 0), coalesce(r.failed, 0), \
     coalesce(r.dirs_skipped, 0), coalesce(r.bytes_new, 0), coalesce(r.bytes_dup, 0), \
     coalesce(r.repaired, 0), coalesce(r.omitted_skipped, 0), coalesce(r.dirs_not_recursive, 0), \
     coalesce(r.streams, 0), r.restored";

const FROM: &str = "FROM ing_batch b LEFT JOIN ing_batch_run r ON r.batch_id = b.batch_id";

fn batch_from_row(row: &Row<'_>) -> Result<BatchRow, SqlError> {
    let run = if row.get_i64(6)? == 1 {
        let restored = row.get_opt_i64(25)?;
        Some(RunRow {
            state: row.get_text(7)?,
            request: row.get_opt_text(8)?,
            request_key: row.get_opt_text(9)?,
            runs: u32::try_from(row.get_i64(10)?).unwrap_or(u32::MAX),
            started_ms: row.get_i64(11)?,
            finished_ms: row.get_opt_i64(12)?,
            counts: Counts {
                files_seen: to_u64(row.get_i64(13)?),
                imported: to_u64(row.get_i64(14)?),
                duplicate: to_u64(row.get_i64(15)?),
                restored: restored.map_or(0, to_u64),
                restored_unknown: restored.is_none(),
                skipped: to_u64(row.get_i64(16)?),
                failed: to_u64(row.get_i64(17)?),
                dirs_skipped: to_u64(row.get_i64(18)?),
                bytes_new: to_u64(row.get_i64(19)?),
                bytes_dup: to_u64(row.get_i64(20)?),
                repaired: to_u64(row.get_i64(21)?),
                omitted_skipped: to_u64(row.get_i64(22)?),
                dirs_not_recursive: to_u64(row.get_i64(23)?),
                streams: to_u64(row.get_i64(24)?),
            },
        })
    } else {
        None
    };
    Ok(BatchRow {
        batch_id: row.get_text(0)?,
        kind: row.get_text(1)?,
        source: row.get_opt_text(2)?,
        on_duplicate: row.get_text(3)?,
        created_by: row.get_text(4)?,
        created_hlc: row.get_i64(5)?,
        run,
    })
}

/// 按批次 ID 找批次。
pub(crate) fn find_batch(view: &Query<'_>, batch_id: &str) -> Result<Option<BatchRow>, SqlError> {
    let sql = format!("SELECT {COLUMNS} {FROM} WHERE b.batch_id = ?1 AND b.deleted = 0");
    view.query_opt(&sql, &[Param::from(batch_id)], batch_from_row)
}

/// 只读已选定的批次时间，避免分面加载导入请求及计数。
pub(crate) fn batch_timestamps(
    view: &Query<'_>,
    batch_ids_json: &str,
) -> Result<Vec<(String, Option<i64>, i64)>, SqlError> {
    view.query_all(
        "SELECT b.batch_id, r.started_ms, b.created_hlc
         FROM json_each(?1) selected
         CROSS JOIN ing_batch b ON b.batch_id=selected.value
         LEFT JOIN ing_batch_run r ON r.batch_id=b.batch_id
         WHERE b.deleted=0",
        &[batch_ids_json.into()],
        |row| Ok((row.get_text(0)?, row.get_opt_i64(1)?, row.get_i64(2)?)),
    )
}

/// 批次列表，最近的在前（登记时间，批次 ID 降序）。`kind` 为空列全部种类。
pub(crate) fn list_batches(
    view: &Query<'_>,
    kind: Option<&str>,
    limit: u32,
    offset: u32,
) -> Result<Vec<BatchRow>, SqlError> {
    let sql = format!(
        "SELECT {COLUMNS} {FROM} WHERE b.deleted = 0 AND (?1 IS NULL OR b.kind = ?1) \
         ORDER BY b.created_hlc DESC, b.batch_id DESC LIMIT ?2 OFFSET ?3"
    );
    view.query_all(
        &sql,
        &[Param::from(kind), Param::from(limit), Param::from(offset)],
        batch_from_row,
    )
}

/// 批次总数。`kind` 为空数全部种类。
pub(crate) fn count_batches(view: &Query<'_>, kind: Option<&str>) -> Result<u64, SqlError> {
    Ok(to_u64(view.query_i64(
        "SELECT count(*) FROM ing_batch WHERE deleted = 0 AND (?1 IS NULL OR kind = ?1)",
        &[Param::from(kind)],
    )?))
}

/// 全部批次 ID，最早的在前（批次 ID 的前缀、后缀与 `@last` 解析用：批次数量很少，在内存里匹配即可）。
pub(crate) fn batch_ids(view: &Query<'_>, kind: Option<&str>) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT batch_id FROM ing_batch WHERE deleted = 0 AND (?1 IS NULL OR kind = ?1) \
         ORDER BY created_hlc, batch_id",
        &[Param::from(kind)],
        |row| row.get_text(0),
    )
}

/// 同一请求（`request_key`）下仍是 `running` 的批次，最近开始的在前。调用方再用存活的长操作判断哪些是中断的。
pub(crate) fn running_by_request(
    view: &Query<'_>,
    request_key: &str,
) -> Result<Vec<RunningBatch>, SqlError> {
    view.query_all(
        "SELECT batch_id, runs FROM ing_batch_run WHERE request_key = ?1 AND state = 'running' \
         ORDER BY started_ms DESC, batch_id DESC",
        &[Param::from(request_key)],
        |row| {
            Ok(RunningBatch {
                batch_id: row.get_text(0)?,
                runs: u32::try_from(row.get_i64(1)?).unwrap_or(u32::MAX),
            })
        },
    )
}
