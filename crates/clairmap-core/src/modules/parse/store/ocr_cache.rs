//! `prs_ocr_cache`（OCR 缓存，L 类，切片 7）的 SQL（ADR-0038 D86 第 3–5 点；表结构见 `migrations/0003_ocr_cache.sql`）。
//!
//! 只放 SQL：不开事务、不提交、不做业务判断（取哪些块写缓存在 `modules::parse::ocr_cache`）。缓存的 OCR 行是资料里的文本：
//! 行类型不实现 `Debug`，不进审计、日志与错误信息。

use clairmap_contracts::worker::OcrCacheLine;

use super::to_u64;
use crate::infra::db::{Param, Query, Row, SqlError, Tx};

/// 缓存里的一项：图片键与它的 OCR 行。行解不出（库被改过）时 `lines` 为 `None`，调用方按未命中处理（D86 第 5 点）。
pub(crate) struct CacheRow {
    /// 图片键（32 字节）。
    pub(crate) key: [u8; 32],
    /// OCR 行。
    pub(crate) lines: Option<Vec<OcrCacheLine>>,
}

fn cache_row(row: &Row<'_>) -> Result<CacheRow, SqlError> {
    let key: [u8; 32] = row
        .get_blob(0)?
        .try_into()
        .map_err(|_| SqlError::row_shape(0))?;
    let lines = serde_json::from_str::<Vec<OcrCacheLine>>(&row.get_text(1)?).ok();
    Ok(CacheRow { key, lines })
}

/// 一份文档在 OCR 配置标识 `profile` 下的全部缓存项（派发任务时一次读出，D86 第 3 点）。
pub(crate) fn document_cache(
    view: &Query<'_>,
    document_id: &str,
    profile: &str,
) -> Result<Vec<CacheRow>, SqlError> {
    view.query_all(
        "SELECT ocr_key, lines FROM prs_ocr_cache WHERE document_id = ?1 AND profile = ?2 \
         ORDER BY ocr_key",
        &[Param::from(document_id), Param::from(profile)],
        cache_row,
    )
}

/// 写入（或替换）一项。`lines` 是 [`OcrCacheLine`] 数组的 JSON。
pub(crate) fn upsert_cache(
    tx: &mut Tx<'_>,
    document_id: &str,
    key: &[u8; 32],
    profile: &str,
    lines: &str,
    line_count: u64,
) -> Result<usize, SqlError> {
    let hlc = tx.hlc_packed();
    tx.execute(
        "INSERT INTO prs_ocr_cache (document_id, ocr_key, profile, lines, line_count, created_hlc) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT (document_id, ocr_key, profile) DO UPDATE SET \
         lines = excluded.lines, line_count = excluded.line_count, created_hlc = excluded.created_hlc",
        &[
            Param::from(document_id),
            Param::Blob(key),
            Param::from(profile),
            Param::from(lines),
            Param::from(super::to_i64(line_count)),
            Param::from(hlc),
        ],
    )
}

/// 缓存的统计：（项数，行数，`lines` 列的字节数）。`doctor` 用。字节数按 UTF-8 计（`length` 对文本数的是字符，
/// 所以先转成 BLOB）。
pub(crate) fn cache_stats(view: &Query<'_>) -> Result<(u64, u64, u64), SqlError> {
    view.query_opt(
        "SELECT count(*), coalesce(sum(line_count), 0), \
         coalesce(sum(length(CAST(lines AS BLOB))), 0) \
         FROM prs_ocr_cache",
        &[],
        |row| {
            Ok((
                to_u64(row.get_i64(0)?),
                to_u64(row.get_i64(1)?),
                to_u64(row.get_i64(2)?),
            ))
        },
    )
    .map(|stats| stats.unwrap_or((0, 0, 0)))
}

/// 清空本项目的缓存（`parse clear-cache`），返回删除的项数。
pub(crate) fn clear_cache(tx: &mut Tx<'_>) -> Result<usize, SqlError> {
    tx.execute("DELETE FROM prs_ocr_cache", &[])
}
