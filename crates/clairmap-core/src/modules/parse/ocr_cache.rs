//! OCR 缓存（ADR-0038 D86 第 3–5 点，切片 7）：派发时按文档读出，会话边收边交的识别结果由消费循环写入。
//!
//! 缓存的范围限定在同一份文档内（D86 第 3 点）：键是（文档、图片键、OCR 配置标识）。写入来自 worker 的输出（不可信），
//! 所以一份文档的缓存只用于这份文档自己的下一次解析。从 IR 里凑缓存项的逻辑在会话一侧（`infra::sandbox::ocr`）。
//! `parse clear-cache` 清空本项目的缓存；`doctor` 报项数、行数与大小。

use clairmap_contracts::worker::OCR_CACHE_MAX_LINES;
use zeroize::Zeroize;

use crate::infra::db::{Query, SqlError, Tx};
use crate::infra::sandbox::{OcrCacheEntry, OcrCacheSet};

use super::store;

/// 读出一份文档在当前 OCR 配置下的缓存（派发任务时调用）。解不出的行跳过（按未命中处理，D86 第 5 点）。
pub(crate) fn load(view: &Query<'_>, document_id: &str) -> Result<OcrCacheSet, SqlError> {
    let mut set = OcrCacheSet::default();
    for row in store::document_cache(view, document_id, clairmap_contracts::ocr::PROFILE)? {
        if let Some(lines) = row.lines
            && lines.len() <= OCR_CACHE_MAX_LINES
        {
            set.insert(row.key, lines);
        }
    }
    Ok(set)
}

/// 清空本项目的缓存（`parse clear-cache`），返回删除的项数。
pub(crate) fn clear(tx: &mut Tx<'_>) -> Result<u64, SqlError> {
    store::clear_cache(tx).map(|rows| rows as u64)
}

/// 缓存的统计：（项数，行数，字节数）。
pub(crate) fn stats(view: &Query<'_>) -> Result<(u64, u64, u64), SqlError> {
    store::cache_stats(view)
}

/// 写入一项（会话交来的识别结果，D86 第 4 点）。同一键再写覆盖旧的。
pub(crate) fn store(tx: &mut Tx<'_>, entry: &OcrCacheEntry) -> Result<(), SqlError> {
    let mut json = serde_json::to_string(&entry.lines).unwrap_or_else(|_| "[]".to_string());
    let written = store::upsert_cache(
        tx,
        &entry.document_id,
        &entry.key,
        clairmap_contracts::ocr::PROFILE,
        &json,
        entry.lines.len() as u64,
    );
    json.zeroize();
    written.map(|_| ())
}
