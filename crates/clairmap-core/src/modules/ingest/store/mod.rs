//! 导入模块的存储：`ing_` 表的 SQL。本模块私有（ARC-005），只放 SQL：不开事务、不提交、不做业务判断。
//!
//! 写入只在调用方已开启的写事务里进行（`Tx`，带审计的写入口或长操作的写事务）；读取用 `Query`，事务里的读取用 `Tx::query_view()`
//! （看得到本事务尚未提交的写入）。S 类表（文档、批次、出处）的元数据列由这里用事务的 HLC 与客户端 ID 写入；
//! L 类表（对象事实、运行结果、条目）没有元数据列。读取 S 类表时一律只看 `deleted = 0` 的行。
//!
//! 表与列的含义见 `migrations/0001_ingest.sql`；设计见 docs/specs/ingest.md 与 ADR-0032。
//! 数值在库里是 `INTEGER`（有符号 64 位），在这里的接口上是 `u64`：[`to_i64`] 与 [`to_u64`] 做饱和转换。

mod batches;
mod documents;
mod items;
mod provenance;

#[allow(unused_imports)]
pub(super) use self::batches::{
    BatchRow, Counts, NewBatch, NewRun, RunRow, RunningBatch, add_counts, batch_ids,
    batch_timestamps, bump_runs, count_batches, find_batch, finish_run, insert_batch, insert_run,
    list_batches, running_by_request,
};
#[allow(unused_imports)]
pub(super) use self::documents::{
    CheckRow, DocOrder, DocQuery, DocumentRow, NewDocument, ObjectRow, count_documents_with_prefix,
    count_query_documents, current_documents_with_prefix, document_totals, documents_after,
    find_document, find_document_including_deleted, find_object, insert_document,
    query_document_ids, query_documents, upsert_object,
};
#[cfg(test)]
pub(super) use self::documents::{count_documents, list_documents};
#[allow(unused_imports)]
pub(super) use self::items::{
    ItemRow, NewItem, RecheckRow, StatusTotal, count_items, count_with_reason, failed_seqs,
    find_item, for_each_completed_key, list_items, recent_completed, status_totals, upsert_item,
};
#[allow(unused_imports)]
pub(super) use self::provenance::{
    Arrival, NewProvenance, PlaceOrigin, ProvenanceRow, batch_arrivals, child_documents,
    count_children, count_container_provenance, count_provenance, document_tree,
    earliest_container_provenance, find_provenance, first_file_names, first_provenance,
    insert_import_provenance, insert_provenance, list_provenance, place_origins,
    reminded_documents,
};

use crate::infra::db::Param;

/// `u64` 存进 `INTEGER` 列（超出有符号 64 位时饱和）。
pub(crate) fn to_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// 从 `INTEGER` 列读出 `u64`（负数视为 0：库里的计数与大小不会是负的，由 CHECK 保证）。
pub(crate) fn to_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// 可空的无符号数作为参数。
pub(super) fn opt_u64(value: Option<u64>) -> Param<'static> {
    Param::from(value.map(to_i64))
}

/// 可空的字节串作为参数。
pub(super) fn opt_blob(value: Option<&[u8]>) -> Param<'_> {
    value.map_or(Param::Absent, Param::Blob)
}

pub(super) mod lifecycle;
pub(super) mod read_as;
pub(super) use self::read_as::Disposition;
