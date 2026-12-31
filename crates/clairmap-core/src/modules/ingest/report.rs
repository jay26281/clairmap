//! 批次与文档的只读查询：批次列表、导入报告、文档列表、文档详情与出处（设计第 9 节；ING-004、005、006、007、008）。
//!
//! 全部只读，不写库、不记审计（只读命令不记事件）。名称、路径、来源、URL 都是资料里的文本（不可信），原样放进契约类型，
//! 契约的 Schema 里已标注 `untrusted`，终端呈现与转义由适配层负责（`clairmap_core::text::safe_display`）。
//!
//! # 批次状态
//!
//! 库里只有 `running` 与 `done`；`interrupted` 是派生状态：`running` 而批次 ID 不在存活的长操作里
//! （[`Db::live_op_targets_lenient`](crate::infra::db::Db::live_op_targets_lenient)：登记存在且操作锁仍被持有才算存活）。
//! 读不了某个操作锁文件（权限、被占用）时无法判断那个批次是仍在运行还是已经中断：只把**那个**批次显示为 `unknown`，
//! 不猜，其余批次与整条命令照常（要据此做决定的续导仍用严格版本，读不了就报错）。
//!
//! # 批次与文档的指定方式
//!
//! - 批次：完整 ID、ID 前缀、随机后缀（至少 8 个字符），或 `@last`（本项目最近一次导入）；能匹配多个时返回候选，
//!   请用更长的文本指定（[`IngestError::Ambiguous`]，命令层映射为 `CONFLICT`）；
//! - 文档：完整 ID，或含 `doc_` 至少 8 个字符的前缀。
//!
//! # 重复项的“与谁重复”
//!
//! 重复项的 `duplicate_of` 取这份内容首次出现的出处（`(created_hlc, created_by, ordinal, provenance_id)` 最小者，
//! 排除这个条目自己的出处），所以报告里能看到首次导入时间、原文件名、批次与来源（ING-004）。

use std::collections::HashMap;

use base64::prelude::{BASE64_STANDARD, Engine as _};
use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::ingest::codes::{self, status};
use clairmap_contracts::ingest::{
    BatchCounts, BatchInfo, BatchKindFilter, BatchList, BatchListParams, BatchShowParams,
    BatchSummary, DocKindFilter, DocListParams, DocProvenanceParams, DocShowParams, DocSort,
    DocumentDetail, DocumentList, DocumentProvenance, DocumentSummary, ImportItem, ImportPlaces,
    ImportReport, ObjectInfo, PageInfo, ProvenanceEntry,
};

use super::content::{duplicate_of_row, effective_source, hlc_wall_ms};
use super::error::IngestError;
use super::store::{self, BatchRow, Counts, DocumentRow, ItemRow, ProvenanceRow};
use super::{DEFAULT_MAX_ITEMS, MAX_ITEMS_CAP};
use crate::infra::db::{LiveTargets, Query, SqlError, rfc3339_utc_ms};
use crate::infra::ids::HmacIds;
use crate::modules::note;
use crate::modules::project::ProjectSession;

/// `batch list` 缺省列出的批次数。
const DEFAULT_BATCH_LIMIT: u32 = 50;
/// 含糊时最多列出的候选个数。
const MAX_CANDIDATES: usize = 10;
/// 文档 ID 前缀的最短长度（含 `doc_`）。
const MIN_DOCUMENT_PREFIX: usize = 8;
/// 批次随机后缀的最短长度。
const MIN_BATCH_SUFFIX: usize = 8;

// ---------------------------------------------------------------------------------------------
// 小工具
// ---------------------------------------------------------------------------------------------

/// 打包 HLC 的墙钟时间（RFC 3339，UTC）。
/// 打包的 HLC → RFC 3339（UTC，毫秒）。解析模块的处理链（`modules::parse`）也用它把 `job_attempt` 的时间写成文本。
pub(crate) fn rfc3339_hlc(packed: i64) -> String {
    rfc3339_utc_ms(hlc_wall_ms(packed))
}

/// 毫秒时间戳（可能为负或不存在）转 RFC 3339。
fn rfc3339_ms(ms: i64) -> Option<String> {
    u64::try_from(ms).ok().map(rfc3339_utc_ms)
}

/// 分面使用首次开始时间；同步而来的批次没有本机运行记录时，沿用批次的创建时间。
pub(crate) fn navigation_batch_starts(
    view: &Query<'_>,
    ids: &[&str],
) -> Result<HashMap<String, String>, SqlError> {
    let ids = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    Ok(store::batch_timestamps(view, &ids)?
        .into_iter()
        .map(|(id, started, created)| {
            let time = started
                .and_then(rfc3339_ms)
                .unwrap_or_else(|| rfc3339_hlc(created));
            (id, time)
        })
        .collect())
}

/// 分页的条数：缺省取 `default`，0 与超过上限是 `USAGE`。
pub(super) fn page_limit(limit: Option<u32>, default: u32) -> Result<u32, IngestError> {
    match limit {
        None => Ok(default),
        Some(0) => Err(IngestError::Usage {
            reason: "条数必须大于 0",
        }),
        Some(count) if count > MAX_ITEMS_CAP => Err(IngestError::Usage {
            reason: "条数超过上限 10000",
        }),
        Some(count) => Ok(count),
    }
}

fn base64_of(bytes: &[u8]) -> String {
    BASE64_STANDARD.encode(bytes)
}

/// 存库的计数转契约的计数。
fn counts_of(counts: &Counts) -> BatchCounts {
    BatchCounts {
        files_seen: counts.files_seen,
        imported: counts.imported,
        duplicate: counts.duplicate,
        restored: counts.restored,
        restored_unknown: counts.restored_unknown && counts.duplicate > 0,
        skipped: counts.skipped,
        failed: counts.failed,
        dirs_skipped: counts.dirs_skipped,
        dirs_not_recursive: counts.dirs_not_recursive,
        bytes_new: counts.bytes_new,
        bytes_dup: counts.bytes_dup,
        repaired: counts.repaired,
        omitted_skipped: counts.omitted_skipped,
        streams: counts.streams,
    }
}

/// 批次的展示状态：`running` 而没有存活的长操作是 `interrupted`，`running` 而读不了它的操作锁文件、无法判断是否存活是 `unknown`；
/// 本机没有运行记录（别的客户端同步来的批次）按 `done`。
fn state_of(row: &BatchRow, live: &LiveTargets) -> String {
    match &row.run {
        None => codes::state::DONE.to_string(),
        Some(run) if run.state == codes::state::RUNNING && !live.live.contains(&row.batch_id) => {
            if live.unknown.contains(&row.batch_id) {
                codes::state::UNKNOWN.to_string()
            } else {
                codes::state::INTERRUPTED.to_string()
            }
        }
        Some(run) => run.state.clone(),
    }
}

/// 规范化请求 JSON 里的导入根（展示文本，按给定顺序）。读不出来就没有。
fn roots_of(request: Option<&str>) -> Vec<String> {
    let Some(text) = request else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    value
        .get("roots")
        .and_then(|roots| roots.as_array())
        .map(|roots| {
            roots
                .iter()
                .filter_map(|root| root.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// 批次信息。`roots` 缺省取请求里记的导入根（`import` 的结果传入给定根的展示文本）。
fn batch_info(
    view: &Query<'_>,
    row: &BatchRow,
    state: String,
    roots: Option<Vec<String>>,
) -> Result<BatchInfo, SqlError> {
    let retired = store::lifecycle::batch_has_retired_origin(view, &row.batch_id)?;
    let run = row.run.as_ref();
    Ok(BatchInfo {
        batch_id: row.batch_id.clone(),
        kind: row.kind.clone(),
        state,
        source: (!retired).then(|| row.source.clone()).flatten(),
        on_duplicate: row.on_duplicate.clone(),
        created_at: rfc3339_hlc(row.created_hlc),
        finished_at: run.and_then(|run| run.finished_ms).and_then(rfc3339_ms),
        runs: run.map_or(0, |run| run.runs),
        client_id: row.created_by.clone(),
        roots: if retired {
            Vec::new()
        } else {
            roots.unwrap_or_else(|| roots_of(run.and_then(|run| run.request.as_deref())))
        },
    })
}

// ---------------------------------------------------------------------------------------------
// 批次与文档 ID 的解析
// ---------------------------------------------------------------------------------------------

/// 把用户给的批次文本解析成完整的批次 ID：完整 ID、前缀、随机后缀（至少 8 个字符）或 `@last`。
pub(super) fn resolve_batch(view: &Query<'_>, text: &str) -> Result<String, IngestError> {
    let text = text.trim().to_ascii_lowercase();
    if text.is_empty() {
        return Err(IngestError::Usage {
            reason: "批次不能为空",
        });
    }
    if text == "@last" {
        return store::batch_ids(view, Some(codes::kind::IMPORT))?
            .pop()
            .ok_or(IngestError::NotFound { what: "批次" });
    }
    let ids = store::batch_ids(view, None)?;
    if ids.contains(&text) {
        return Ok(text);
    }
    let mut matched: Vec<String> = ids
        .into_iter()
        .filter(|id| {
            id.starts_with(&text) || (text.len() >= MIN_BATCH_SUFFIX && id.ends_with(&text))
        })
        .collect();
    match matched.len() {
        0 => Err(IngestError::NotFound { what: "批次" }),
        1 => Ok(matched.remove(0)),
        _ => {
            let total = matched.len();
            matched.truncate(MAX_CANDIDATES);
            Err(IngestError::Ambiguous {
                ids: matched,
                total,
            })
        }
    }
}

/// 把用户给的文档文本解析成完整的文档 ID：完整 ID，或含 `doc_` 至少 8 个字符的前缀。
fn resolve_document(view: &Query<'_>, text: &str) -> Result<DocumentRow, IngestError> {
    let text = text.trim().to_ascii_lowercase();
    if text.len() < MIN_DOCUMENT_PREFIX {
        return Err(IngestError::Usage {
            reason: "文档 ID 至少 8 个字符（含 doc_）",
        });
    }
    // 完整 ID 与前缀同查活文档；明确的历史 ID 也不会泄漏给普通列表和详情。
    let mut matched = store::current_documents_with_prefix(view, &text, MAX_CANDIDATES as u32 + 1)?;
    match matched.len() {
        0 => Err(IngestError::NotFound { what: "文档" }),
        1 => store::find_document(view, &matched.remove(0))?
            .ok_or(IngestError::NotFound { what: "文档" }),
        found => {
            // 超出候选上限时只知道“至少多一个”，总数另数一次，报告里写真实的个数。
            let total = if found > MAX_CANDIDATES {
                usize::try_from(store::count_documents_with_prefix(view, &text)?)
                    .unwrap_or(usize::MAX)
            } else {
                found
            };
            matched.truncate(MAX_CANDIDATES);
            Err(IngestError::Ambiguous {
                ids: matched,
                total,
            })
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 条目、出处与文档的转换
// ---------------------------------------------------------------------------------------------

/// 一个条目转成契约类型；重复项补上“与谁重复”。
fn import_item(view: &Query<'_>, row: &ItemRow) -> Result<ImportItem, IngestError> {
    let retired = if let Some(doc) = row.document_id.as_deref() {
        !super::search_document(view, doc)?
            || match row.provenance_id.as_deref() {
                Some(origin) => super::search_provenance(view, doc, origin)?.is_none(),
                None => store::lifecycle::document_has_retired_origin(view, doc)?,
            }
    } else {
        false
    };
    let duplicate_of = match (row.status.as_str(), row.document_id.as_deref()) {
        (status::DUPLICATE, Some(document_id)) if !retired => {
            store::first_provenance(view, document_id, row.provenance_id.as_deref())?
                .map(|first| duplicate_of_row(document_id, &first))
        }
        _ => None,
    };
    Ok(ImportItem {
        status: row.status.clone(),
        entry: row.entry.clone(),
        reason: row.reason.clone(),
        path: if retired {
            String::new()
        } else {
            row.path.clone()
        },
        path_lossy: !retired && row.path_raw.is_some(),
        path_raw_b64: if retired {
            None
        } else {
            row.path_raw.as_deref().map(base64_of)
        },
        size: row.size,
        document_id: row.document_id.clone(),
        provenance_id: row.provenance_id.clone(),
        restored: row.restored == Some(true),
        duplicate_of,
        read_as: None,
        kept_category: None,
    })
}

/// 一条出处转成契约类型。`appended_duplicate`：这条出处是内容重复时追加的（不是该文档的首次出现）。
fn provenance_entry(row: &ProvenanceRow, appended_duplicate: bool) -> ProvenanceEntry {
    // 用户没填来源时，取下载地址（`Zone.Identifier` 的 `HostUrl`）作为“自动来源”（ING-008，D31）；库里的 `source` 仍是 NULL。
    let (source, source_auto) = effective_source(row.source.as_deref(), row.origin_url.as_deref());
    ProvenanceEntry {
        provenance_id: row.provenance_id.clone(),
        batch_id: row.batch_id.clone(),
        method: row.method.clone(),
        parent_document_id: row.parent_document_id.clone(),
        relation: row.relation.clone(),
        path: row.abs_path.clone(),
        path_lossy: row.path_raw.is_some() && display_is_lossy(row),
        path_raw_b64: row.path_raw.as_deref().map(base64_of),
        rel_path: row.rel_path.clone(),
        file_name: row.file_name.clone(),
        size: row.size,
        file_modified_at: row.file_modified_ms.and_then(rfc3339_ms),
        file_created_at: row.file_created_ms.and_then(rfc3339_ms),
        source,
        source_auto,
        origin_url: row.origin_url.clone(),
        referrer_url: row.referrer_url.clone(),
        zone_id: row.zone_id,
        zone_raw_b64: row.zone_raw.as_deref().map(base64_of),
        client_id: row.created_by.clone(),
        imported_at: rfc3339_hlc(row.created_hlc),
        appended_duplicate,
    }
}

/// 展示形式是否有损（含替换字符 U+FFFD）。磁盘上的路径只有在展示有损时才带原始字节；成员名的原始字节只要名称不是严格合法的
/// UTF-8 就有（ADR-0036 D61 第 6 点），按 GB18030 等解出来的展示可以是无损的——所以“有损”看展示形式本身，不看有没有原始字节。
fn display_is_lossy(row: &ProvenanceRow) -> bool {
    row.rel_path
        .as_deref()
        .or(row.abs_path.as_deref())
        .is_some_and(|text| text.contains('\u{FFFD}'))
}

/// 文档摘要：首次出处与出处条数。
fn document_summary(view: &Query<'_>, row: &DocumentRow) -> Result<DocumentSummary, IngestError> {
    let first = store::first_provenance(view, &row.document_id, None)?;
    // 首次出处没有用户填的来源而有下载地址时取下载地址并标记自动（与出处条目同一规则，K5）。
    let (first_source, first_source_auto) = first.as_ref().map_or((None, false), |first| {
        effective_source(first.source.as_deref(), first.origin_url.as_deref())
    });
    let mut summary = DocumentSummary {
        document_id: row.document_id.clone(),
        sha256: row.sha256.clone(),
        size: row.size,
        created_at: rfc3339_hlc(row.created_hlc),
        provenance_count: store::count_provenance(view, &row.document_id)?,
        first_batch_id: first.as_ref().map(|first| first.batch_id.clone()),
        first_imported_at: first.as_ref().map(|first| rfc3339_hlc(first.created_hlc)),
        first_file_name: first.as_ref().and_then(|first| first.file_name.clone()),
        first_source,
        first_source_auto,
        first_method: first.as_ref().map(|first| first.method.clone()),
        // 解析状态由命令层经 `modules::parse::document_parse_states` 填（D55 第 6 点）；这里不读 `prs_` / `job_` 表。
        parse_status: None,
        category: None,
        sensitivity: None,
        tags: Vec::new(),
        reparse_waiting: None,
    };
    crate::modules::classify::fill(view, &mut summary)?;
    Ok(summary)
}

// ---------------------------------------------------------------------------------------------
// 导入报告
// ---------------------------------------------------------------------------------------------

/// `import` 的结果才有的几项（`batch show` 没有）。
pub(super) struct RunExtras {
    /// 本次运行续接了上次中断的批次。
    pub(super) resumed: bool,
    /// 本次运行里重写的已有对象数。
    pub(super) repaired_objects: u64,
    /// 本次运行命中的限额。
    pub(super) limits_hit: Vec<String>,
    /// 给定的导入根（展示文本）；缺省取请求里记的。
    pub(super) roots: Vec<String>,
}

/// 刚结束的导入的报告：每种状态最多列 `max_items` 条（按遍历序），其余计入 `omitted`。
pub(super) fn import_report(
    session: &ProjectSession,
    batch_id: &str,
    max_items: u32,
    extras: RunExtras,
) -> Result<ImportReport, IngestError> {
    let live = session.db.live_op_targets_lenient(AuditAction::Import)?;
    session.db.read(|view| {
        let row = store::find_batch(view, batch_id)?;
        let Some(row) = row else {
            return Ok(Err(IngestError::NotFound { what: "批次" }));
        };
        let mut items = Vec::new();
        for &state in status::ALL {
            for item in store::list_items(view, batch_id, Some(state), max_items, 0)? {
                match import_item(view, &item) {
                    Ok(item) => items.push(item),
                    Err(error) => return Ok(Err(error)),
                }
            }
        }
        let total = store::count_items(view, batch_id, None)?;
        let counts = row.run.as_ref().map(|run| counts_of(&run.counts));
        Ok(Ok(ImportReport {
            batch: batch_info(view, &row, state_of(&row, &live), Some(extras.roots))?,
            counts: counts.unwrap_or_default(),
            omitted: total.saturating_sub(items.len() as u64),
            page: PageInfo {
                offset: 0,
                limit: max_items,
                total,
            },
            items,
            resumed: extras.resumed,
            repaired_objects: extras.repaired_objects,
            limits_hit: extras.limits_hit,
            // 自动消费的结果由命令层（轨道 C）填；导入模块自己不解析
            parse: None,
            pipeline: None,
            read_as: None,
            registered_loss: None,
            category: None,
        }))
    })?
}

/// `batch show`：一个批次的报告，按状态筛选与分页（按遍历序 `(seq, item_key)`）。
pub(super) fn batch_report(
    session: &ProjectSession,
    params: &BatchShowParams,
) -> Result<ImportReport, IngestError> {
    let limit = page_limit(params.limit, DEFAULT_MAX_ITEMS)?;
    let offset = params.offset.unwrap_or(0);
    let filter = params.status.map(|status| status.as_str());
    let live = session.db.live_op_targets_lenient(AuditAction::Import)?;
    session.db.read(|view| {
        let batch_id = match resolve_batch(view, &params.batch) {
            Ok(id) => id,
            Err(error) => return Ok(Err(error)),
        };
        let Some(row) = store::find_batch(view, &batch_id)? else {
            return Ok(Err(IngestError::NotFound { what: "批次" }));
        };
        let mut items = Vec::new();
        for item in store::list_items(view, &batch_id, filter, limit, offset)? {
            match import_item(view, &item) {
                Ok(item) => items.push(item),
                Err(error) => return Ok(Err(error)),
            }
        }
        let total = store::count_items(view, &batch_id, filter)?;
        Ok(Ok(ImportReport {
            batch: batch_info(view, &row, state_of(&row, &live), None)?,
            counts: row
                .run
                .as_ref()
                .map(|run| counts_of(&run.counts))
                .unwrap_or_default(),
            omitted: total.saturating_sub(items.len() as u64),
            page: PageInfo {
                offset,
                limit,
                total,
            },
            items,
            resumed: false,
            repaired_objects: 0,
            limits_hit: Vec::new(),
            parse: None,
            pipeline: None,
            read_as: None,
            registered_loss: None,
            category: None,
        }))
    })?
}

/// `batch list`：缺省只列文件与文件夹导入，最近的在前。
pub(super) fn batch_list(
    session: &ProjectSession,
    params: &BatchListParams,
) -> Result<BatchList, IngestError> {
    let limit = page_limit(params.limit, DEFAULT_BATCH_LIMIT)?;
    let kind = match params.kind.unwrap_or_default() {
        BatchKindFilter::Import => Some(codes::kind::IMPORT),
        BatchKindFilter::Note => Some(codes::kind::NOTE),
        BatchKindFilter::Expand => Some(codes::kind::EXPAND),
        BatchKindFilter::All => None,
    };
    let live = session.db.live_op_targets_lenient(AuditAction::Import)?;
    let (batches, total) = session.db.read(|view| {
        let rows = store::list_batches(view, kind, limit, 0)?;
        let batches = rows
            .iter()
            .map(|row| {
                Ok(BatchSummary {
                    batch: batch_info(view, row, state_of(row, &live), None)?,
                    counts: row
                        .run
                        .as_ref()
                        .map(|run| counts_of(&run.counts))
                        .unwrap_or_default(),
                })
            })
            .collect::<Result<Vec<_>, SqlError>>()?;
        Ok((batches, store::count_batches(view, kind)?))
    })?;

    Ok(BatchList { batches, total })
}

// ---------------------------------------------------------------------------------------------
// 文档
// ---------------------------------------------------------------------------------------------

/// 子文件查询（`children`）的失败转成读事务的错误：SQL 失败原样，其余（库里的记录自相矛盾）按行形状不符。
fn children_sql_error(error: IngestError) -> SqlError {
    match error {
        IngestError::Sql(error) => error,
        _ => SqlError::row_shape(0),
    }
}

/// `doc list`：缺省按首次入库时间排列，可只列某个批次出现过的文档；ADR-0043 D136 起可按种类、文件类型、来源、名称筛选，
/// 按名称、大小、类型排序。`keep` 是命令层按别的模块的数据（解析状态）给的额外条件：给了它就先取全部匹配的 ID、
/// 按它过滤、再分页（`page.total` 是过滤后的数）。
pub(super) fn document_list(
    session: &ProjectSession,
    params: &DocListParams,
) -> Result<DocumentList, IngestError> {
    session
        .db
        .read(|view| Ok(document_list_with(view, params, None)))?
}

/// 同 [`document_list`]，另带命令层给的额外条件 `keep`。
pub(super) fn document_list_with(
    view: &Query<'_>,
    params: &DocListParams,
    keep: Option<&dyn Fn(&str) -> bool>,
) -> Result<DocumentList, IngestError> {
    let PageInfo { limit, offset, .. } = super::document_page_info(params)?;
    let filtered = params.kind.is_some()
        || !params.status.is_empty()
        || !params.r#type.is_empty()
        || params.source.is_some()
        || params.name.is_some()
        || params.sort.is_some()
        || params.desc;
    if params.parent.is_some() && filtered {
        return Err(IngestError::Usage {
            reason: "--parent 列的是容器的直接子文件，不能与筛选或排序选项同时使用",
        });
    }
    let types: Vec<String> = params
        .r#type
        .iter()
        .map(|text| {
            let text = text.trim().trim_start_matches('.');
            if text == "-" {
                String::new()
            } else {
                text.to_lowercase()
            }
        })
        .collect();
    let non_empty = |text: &Option<String>| -> Option<String> {
        text.as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let (source, name) = (non_empty(&params.source), non_empty(&params.name));
    // `--parent`（某个容器的直接子文件，D61 第 7 点）：出处指向它的文档，按各自最早一条这种出处的先后。
    if let Some(parent) = params.parent.as_deref() {
        let row = resolve_document(view, parent)?;
        let (rows, total) = super::children::list_children(view, &row.document_id, limit, offset)
            .map_err(children_sql_error)?;
        let mut documents = Vec::with_capacity(rows.len());
        for row in &rows {
            documents.push(document_summary(view, row)?);
        }
        return Ok(DocumentList {
            documents,
            page: PageInfo {
                offset,
                limit,
                total,
            },
        });
    }
    let batch = params
        .batch
        .as_deref()
        .map(|text| resolve_batch(view, text))
        .transpose()?;
    let query = store::DocQuery {
        batch: batch.as_deref(),
        notes: params.kind.map(|kind| kind == DocKindFilter::Note),
        types: &types,
        source: source.as_deref(),
        name: name.as_deref(),
        sort: match params.sort.unwrap_or_default() {
            DocSort::Imported => store::DocOrder::Imported,
            DocSort::Name => store::DocOrder::Name,
            DocSort::Size => store::DocOrder::Size,
            DocSort::Type => store::DocOrder::Type,
        },
        desc: params.desc,
    };
    let (rows, total) = match keep {
        None => (
            store::query_documents(view, &query, limit, offset)?,
            store::count_query_documents(view, &query)?,
        ),
        Some(keep) => {
            let ids: Vec<String> = store::query_document_ids(view, &query)?
                .into_iter()
                .filter(|id| keep(id))
                .collect();
            let mut rows = Vec::new();
            for id in ids.iter().skip(offset as usize).take(limit as usize) {
                if let Some(row) = store::find_document(view, id)? {
                    rows.push(row);
                }
            }
            (rows, ids.len() as u64)
        }
    };
    let mut documents = Vec::with_capacity(rows.len());
    for row in &rows {
        documents.push(document_summary(view, row)?);
    }
    Ok(DocumentList {
        documents,
        page: PageInfo {
            offset,
            limit,
            total,
        },
    })
}

pub(super) fn document_list_page(
    view: &Query<'_>,
    states: Vec<(String, Option<String>)>,
    page: PageInfo,
) -> Result<DocumentList, IngestError> {
    let mut documents = Vec::with_capacity(states.len());
    for (id, status) in states {
        if let Some(row) = store::find_document(view, &id)? {
            let mut summary = document_summary(view, &row)?;
            summary.parse_status = status;
            documents.push(summary);
        }
    }
    Ok(DocumentList { documents, page })
}

/// 项目统计里导入一侧的数（ADR-0043 D136）：文件数、随手记数、明文大小之和、导入批次数（同 `batch list` 的缺省口径）。
pub(super) fn document_totals(view: &Query<'_>) -> Result<super::DocumentTotals, SqlError> {
    let (files, notes, total_size) = store::document_totals(view)?;
    let batches = store::count_batches(view, Some(codes::kind::IMPORT))?;
    Ok(super::DocumentTotals {
        files,
        notes,
        total_size,
        batches,
    })
}

/// `doc show`：摘要、加密对象信息、首次出处与可见笔记版本。
pub(super) fn document_detail(
    session: &ProjectSession,
    params: &DocShowParams,
    place_offset: Option<u64>,
) -> Result<DocumentDetail, IngestError> {
    session.db.read(|view| {
        let row = match resolve_document(view, &params.document) {
            Ok(row) => row,
            Err(error) => return Ok(Err(error)),
        };
        let document = match document_summary(view, &row) {
            Ok(summary) => summary,
            Err(error) => return Ok(Err(error)),
        };
        let object = store::find_object(view, &row.object_id)?.map(|object| ObjectInfo {
            stored_size: object.stored_size,
            key_id: object.key_id,
        });
        let first_provenance = store::first_provenance(view, &row.document_id, None)?
            .map(|first| provenance_entry(&first, false));
        // “所在位置”（D61 第 7 点）：从最早一条成员出处往上回溯到磁盘上的文件；磁盘上导入的文件与随手记没有。
        // 提示（等待口令、已暂缓）由命令层经 `modules::parse::document_hints` 填（它读任务表，不读 `prs_` 以外的表）。
        let location = super::children::document_location(view, &row.document_id)
            .map_err(children_sql_error)?;
        let import_places = if let Some(offset) = place_offset {
            let id = row.document_id.as_str();
            let index = super::ImportPlaceIndex::load(view, [id], true)?;
            let (place_count, places_incomplete) = index.count(id);
            let places = index.paths(id, offset, 1000);
            let next = offset.saturating_add(places.len() as u64);
            Some(ImportPlaces {
                place_count,
                places_incomplete,
                places,
                next_offset: (next < place_count).then_some(next),
            })
        } else {
            None
        };
        let ids = HmacIds::new(session.keys.id_key());
        let notes = note::document_notes(view, &ids, &row.document_id)?;
        let hints = None;
        Ok(Ok(DocumentDetail {
            document,
            object,
            first_provenance,
            // 解析摘要、处理链与内容页由命令层经 `modules::parse::detail_parts` 填（轨道 V）
            parse: None,
            chain: None,
            content: None,
            location,
            import_places,
            hints,
            // 抽取一节由命令层经 `modules::extract::document_extraction` 填（s8-a4）。
            extraction: None,
            notes: (!notes.is_empty()).then_some(notes),
            read_as: None,
        }))
    })?
}

/// `doc provenance`：一个文档的全部出处，首次出现在前。
pub(super) fn document_provenance(
    session: &ProjectSession,
    params: &DocProvenanceParams,
) -> Result<DocumentProvenance, IngestError> {
    let limit = page_limit(params.limit, DEFAULT_MAX_ITEMS)?;
    let offset = params.offset.unwrap_or(0);
    session.db.read(|view| {
        let row = match resolve_document(view, &params.document) {
            Ok(row) => row,
            Err(error) => return Ok(Err(error)),
        };
        let provenance = store::list_provenance(view, &row.document_id, limit, offset)?
            .iter()
            .enumerate()
            // 排在第 0 位的是首次出现，其余都是内容重复时追加的。
            .map(|(index, entry)| provenance_entry(entry, u64::from(offset) + index as u64 > 0))
            .collect();
        Ok(Ok(DocumentProvenance {
            document_id: row.document_id.clone(),
            provenance,
            page: PageInfo {
                offset,
                limit,
                total: store::count_provenance(view, &row.document_id)?,
            },
        }))
    })?
}

pub(super) fn resolve_document_id(view: &Query<'_>, selector: &str) -> Result<String, IngestError> {
    resolve_document(view, selector).map(|row| row.document_id)
}
