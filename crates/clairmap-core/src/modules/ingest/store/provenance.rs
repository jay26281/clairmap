//! `ing_provenance`（出处，S 类）的 SQL。
//!
//! “首次出现”的排序键是 `(created_hlc, created_by, ordinal, provenance_id)` 最小者：同一组事务里的行共用同一个 HLC，
//! 由批内遍历序号 `ordinal` 决定先后，与线程调度无关（ING-005）。
//!
//! 切片 5 起出处可以指向容器（迁移 0002）：`parent_document_id`（成员出处是所在容器的文档，备用数据流出处是宿主文件的文档）
//! 与 `relation`。按容器找子文档、按文档回溯容器的查询在文件末尾。

use std::fmt;

use super::{opt_blob, opt_u64, to_i64, to_u64};
use crate::infra::db::{Param, Query, Row, SqlError, Tx};

/// 新出处。名称、路径、来源、URL 都是资料里的文本（不可信），只存在加密库里。
pub(crate) struct NewProvenance<'a> {
    /// `prv_` + 32 位十六进制。
    pub(crate) provenance_id: &'a str,
    pub(crate) batch_id: &'a str,
    pub(crate) document_id: &'a str,
    /// `file`、`folder`、`note`、`member`（容器内展开出来的子文件）或 `stream`（NTFS 备用数据流）
    /// （`clairmap_contracts::ingest::codes::method`）。
    pub(crate) method: &'a str,
    /// 所在容器的文档（`member`）或宿主文件的文档（`stream`）；`member` 与 `stream` 必填，其余为空。
    pub(crate) parent_document_id: Option<&'a str>,
    /// 与容器的关系（`clairmap_contracts::ingest::codes::relation`）；`member` 与 `stream` 必填（`stream` 恒为 `stream`），其余为空。
    pub(crate) relation: Option<&'a str>,
    /// 批内遍历序号。
    pub(crate) ordinal: u64,
    /// 相对导入根的路径（`/` 分隔）；笔记为空。
    pub(crate) rel_path: Option<&'a str>,
    /// 绝对路径的展示形式（有损转换）；笔记为空。
    pub(crate) abs_path: Option<&'a str>,
    /// 路径有损时的无损字节。
    pub(crate) path_raw: Option<&'a [u8]>,
    pub(crate) file_name: Option<&'a str>,
    /// 读取到的字节数。
    pub(crate) size: Option<u64>,
    pub(crate) file_modified_ms: Option<i64>,
    pub(crate) file_created_ms: Option<i64>,
    pub(crate) source: Option<&'a str>,
    pub(crate) origin_url: Option<&'a str>,
    pub(crate) referrer_url: Option<&'a str>,
    pub(crate) zone_id: Option<u32>,
    /// `Zone.Identifier` 流的原始字节（至多 4096 字节）。
    pub(crate) zone_raw: Option<&'a [u8]>,
}

/// `ing_provenance` 的一行。
///
/// `Debug` 手写：只输出 ID、序号、方法码、数值与各字段的长度或有无，**不输出路径、名称、来源、URL、原始字节**
/// （红线 1、ADR-0032 第 2 条；`assert_eq!` 失败信息与 `{:?}` 都会带出 `Debug`）。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ProvenanceRow {
    pub(crate) provenance_id: String,
    pub(crate) batch_id: String,
    pub(crate) document_id: String,
    pub(crate) method: String,
    pub(crate) parent_document_id: Option<String>,
    pub(crate) relation: Option<String>,
    pub(crate) ordinal: u64,
    pub(crate) rel_path: Option<String>,
    pub(crate) abs_path: Option<String>,
    pub(crate) path_raw: Option<Vec<u8>>,
    pub(crate) file_name: Option<String>,
    pub(crate) size: Option<u64>,
    pub(crate) file_modified_ms: Option<i64>,
    pub(crate) file_created_ms: Option<i64>,
    pub(crate) source: Option<String>,
    pub(crate) origin_url: Option<String>,
    pub(crate) referrer_url: Option<String>,
    pub(crate) zone_id: Option<u32>,
    pub(crate) zone_raw: Option<Vec<u8>>,
    pub(crate) created_by: String,
    /// 打包的 HLC（墙钟毫秒在高位）。
    pub(crate) created_hlc: i64,
}

impl fmt::Debug for ProvenanceRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let chars = |text: &Option<String>| text.as_ref().map(|text| text.chars().count());
        f.debug_struct("ProvenanceRow")
            .field("provenance_id", &self.provenance_id)
            .field("batch_id", &self.batch_id)
            .field("document_id", &self.document_id)
            .field("method", &self.method)
            .field("parent_document_id", &self.parent_document_id)
            .field("relation", &self.relation)
            .field("ordinal", &self.ordinal)
            .field("rel_path_chars", &chars(&self.rel_path))
            .field("abs_path_chars", &chars(&self.abs_path))
            .field(
                "path_raw_bytes",
                &self.path_raw.as_ref().map(|bytes| bytes.len()),
            )
            .field("file_name_chars", &chars(&self.file_name))
            .field("size", &self.size)
            .field("file_modified_ms", &self.file_modified_ms)
            .field("file_created_ms", &self.file_created_ms)
            .field("source_chars", &chars(&self.source))
            .field("origin_url_chars", &chars(&self.origin_url))
            .field("referrer_url_chars", &chars(&self.referrer_url))
            .field("zone_id", &self.zone_id)
            .field(
                "zone_raw_bytes",
                &self.zone_raw.as_ref().map(|bytes| bytes.len()),
            )
            .field("created_by", &self.created_by)
            .field("created_hlc", &self.created_hlc)
            .finish()
    }
}

/// 查询的列。末两列是 `path_raw`、`zone_raw` 是否非空的标志：`Row` 没有可空二进制列的读取方法，非空才读取。
const COLUMNS: &str = "provenance_id, batch_id, document_id, method, ordinal, rel_path, abs_path, \
     path_raw, file_name, size, file_modified_ms, file_created_ms, source, origin_url, \
     referrer_url, zone_id, zone_raw, created_by, created_hlc, \
     path_raw IS NOT NULL, zone_raw IS NOT NULL, parent_document_id, relation";

/// “首次出现”的排序。
const FIRST_ORDER: &str = "ORDER BY created_hlc, created_by, ordinal, provenance_id";

/// 可空二进制列：`present` 是该列是否非空的标志。
fn blob_of(row: &Row<'_>, index: usize, present: bool) -> Result<Option<Vec<u8>>, SqlError> {
    if present {
        Ok(Some(row.get_blob(index)?))
    } else {
        Ok(None)
    }
}

fn from_row(row: &Row<'_>) -> Result<ProvenanceRow, SqlError> {
    Ok(ProvenanceRow {
        provenance_id: row.get_text(0)?,
        batch_id: row.get_text(1)?,
        document_id: row.get_text(2)?,
        method: row.get_text(3)?,
        ordinal: to_u64(row.get_i64(4)?),
        rel_path: row.get_opt_text(5)?,
        abs_path: row.get_opt_text(6)?,
        path_raw: blob_of(row, 7, row.get_i64(19)? == 1)?,
        file_name: row.get_opt_text(8)?,
        size: row.get_opt_i64(9)?.map(to_u64),
        file_modified_ms: row.get_opt_i64(10)?,
        file_created_ms: row.get_opt_i64(11)?,
        source: row.get_opt_text(12)?,
        origin_url: row.get_opt_text(13)?,
        referrer_url: row.get_opt_text(14)?,
        zone_id: row
            .get_opt_i64(15)?
            .and_then(|value| u32::try_from(value).ok()),
        zone_raw: blob_of(row, 16, row.get_i64(20)? == 1)?,
        created_by: row.get_text(17)?,
        created_hlc: row.get_i64(18)?,
        parent_document_id: row.get_opt_text(21)?,
        relation: row.get_opt_text(22)?,
    })
}

/// 写一条出处。`provenance_id` 已存在（续导重做同一个条目）则什么也不做。
/// 返回是否新写，以及是否让注销过或只剩历史版本的资料重新登记了。
pub(crate) fn insert_provenance(
    tx: &mut Tx<'_>,
    new: &NewProvenance<'_>,
) -> Result<(bool, bool), SqlError> {
    insert(tx, new, None)
}

/// 同 [`insert_provenance`]；文件导入在组结束时更新摘要。
pub(in crate::modules::ingest) fn insert_import_provenance(
    tx: &mut Tx<'_>,
    new: &NewProvenance<'_>,
    classified_batch: bool,
    parse: &mut crate::infra::jobs::ParseEnqueue,
) -> Result<(bool, bool), SqlError> {
    insert(tx, new, Some((classified_batch, parse)))
}

fn insert(
    tx: &mut Tx<'_>,
    new: &NewProvenance<'_>,
    mut deferred: Option<(bool, &mut crate::infra::jobs::ParseEnqueue)>,
) -> Result<(bool, bool), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    let inserted = tx.execute(
        "INSERT INTO ing_provenance (provenance_id, batch_id, document_id, method, ordinal, \
         rel_path, abs_path, path_raw, file_name, size, file_modified_ms, file_created_ms, source, \
         origin_url, referrer_url, zone_id, zone_raw, created_by, created_hlc, parent_document_id, relation) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21) \
         ON CONFLICT(provenance_id) DO UPDATE SET deleted=0, updated_by=excluded.created_by, updated_hlc=excluded.created_hlc \
           WHERE ing_provenance.deleted=1 AND excluded.method='member' \
           AND ing_provenance.document_id=excluded.document_id",
        &[
            Param::from(new.provenance_id),
            Param::from(new.batch_id),
            Param::from(new.document_id),
            Param::from(new.method),
            Param::from(to_i64(new.ordinal)),
            Param::from(new.rel_path),
            Param::from(new.abs_path),
            opt_blob(new.path_raw),
            Param::from(new.file_name),
            opt_u64(new.size),
            Param::from(new.file_modified_ms),
            Param::from(new.file_created_ms),
            Param::from(new.source),
            Param::from(new.origin_url),
            Param::from(new.referrer_url),
            Param::from(new.zone_id.map(i64::from)),
            opt_blob(new.zone_raw),
            Param::from(&client),
            Param::from(hlc),
            Param::from(new.parent_document_id),
            Param::from(new.relation),
        ],
    )?;
    let mut restored = false;
    if inserted == 1 {
        restored = super::super::deletion::restore_on_new_origin(tx, new.document_id)?;
        if restored && new.method != "member" {
            // 恢复会重排代次，需要先让本组已登记的任务可见。
            if let Some((_, parse)) = &mut deferred {
                parse.flush(tx)?;
            }
            crate::modules::parse::requeue_document(tx, new.document_id)?;
        }

        use crate::modules::search::{self, Channel};
        search::invalidate(tx, new.document_id, &[Channel::Metadata])?;
        if deferred.as_ref().is_none_or(|(classified, _)| *classified)
            || new.parent_document_id.is_some()
        {
            crate::modules::classify::apply_batch(
                tx,
                new.document_id,
                new.batch_id,
                new.parent_document_id,
            )?;
        }
        if deferred.is_none() {
            crate::modules::navigation::refresh(tx, new.document_id, false)?;
        }
        if new.method == "member"
            && let Some(parent) = new.parent_document_id
        {
            search::invalidate(tx, parent, &[Channel::Ir])?;
        }
    }
    Ok((inserted == 1, restored))
}

/// 一批带来的一份资料。
pub(crate) struct Arrival {
    pub(crate) document: String,
    /// 带来它的出处的 HLC：直接导入的取这一批的出处；只作为子文件来的，取容器与它自己的出处里较晚的。
    /// 几个容器里都有时，`first` 是最早一次，`last` 是最晚一次。
    pub(crate) first: i64,
    pub(crate) last: i64,
    /// 只作为容器里的子文件来的。
    pub(crate) member: bool,
}

/// 这一批带来的当前资料，含容器里逐层的子文件，按文档 ID。
pub(crate) fn batch_arrivals(view: &Query<'_>, batch: &str) -> Result<Vec<Arrival>, SqlError> {
    let current = super::super::lifecycle::current_clause(view)?;
    view.query_all(
        &format!(
            "WITH RECURSIVE tree(document_id, at, member) AS (
               SELECT document_id, min(created_hlc), 0 FROM ing_provenance
               WHERE batch_id=?1 AND deleted=0 AND method<>'member' GROUP BY document_id
               UNION
               SELECT p.document_id, max(t.at, p.created_hlc), 1
               FROM tree t JOIN ing_provenance p ON p.parent_document_id=t.document_id
               WHERE p.deleted=0 AND p.method='member'
             ), arrived AS (
               SELECT document_id, min(member) AS member,
                      coalesce(min(at) FILTER (WHERE member=0), min(at)) AS first,
                      coalesce(max(at) FILTER (WHERE member=0), max(at)) AS last
               FROM tree GROUP BY document_id
             )
             SELECT d.document_id, a.first, a.last, a.member FROM arrived a JOIN ing_document d USING(document_id)
             WHERE d.deleted=0 {current} ORDER BY d.document_id"
        ),
        &[batch.into()],
        |row| {
            Ok(Arrival {
                document: row.get_text(0)?,
                first: row.get_i64(1)?,
                last: row.get_i64(2)?,
                member: row.get_i64(3)? != 0,
            })
        },
    )
}

/// 这一批里只提醒、没有登记出处的重复资料，按文档 ID。
pub(crate) fn reminded_documents(view: &Query<'_>, batch: &str) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT DISTINCT i.document_id FROM ing_item i
         WHERE i.batch_id=?1 AND i.status='duplicate' AND i.provenance_id IS NULL
           AND i.document_id IS NOT NULL
           AND NOT EXISTS(SELECT 1 FROM ing_provenance p
                          WHERE p.document_id=i.document_id AND p.batch_id=i.batch_id)
         ORDER BY i.document_id",
        &[batch.into()],
        |row| row.get_text(0),
    )
}

/// 一份文档的首次出处；`exclude` 是要排除的出处 ID（判断“与谁重复”时排除刚写的自己）。
pub(crate) fn first_provenance(
    view: &Query<'_>,
    document_id: &str,
    exclude: Option<&str>,
) -> Result<Option<ProvenanceRow>, SqlError> {
    let sql = format!(
        "SELECT {COLUMNS} FROM ing_provenance WHERE document_id = ?1 AND deleted = 0 \
         AND (?2 IS NULL OR provenance_id <> ?2) {FIRST_ORDER} LIMIT 1"
    );
    view.query_opt(
        &sql,
        &[Param::from(document_id), Param::from(exclude)],
        from_row,
    )
}

/// 多份文档各自首条出处的文件名（与 [`first_provenance`] 同一条）：（文档，文件名）。没有出处、首条没有文件名的不在结果里。
pub(crate) fn first_file_names(
    view: &Query<'_>,
    documents: &[String],
) -> Result<Vec<(String, String)>, SqlError> {
    let mut out = Vec::new();
    for chunk in documents.chunks(500) {
        let keys = serde_json::to_string(chunk).map_err(|_| SqlError::row_shape(0))?;
        out.extend(view.query_all(
            &format!(
                "SELECT document_id, file_name FROM (\
                   SELECT p.document_id, p.file_name, row_number() OVER (\
                     PARTITION BY p.document_id {FIRST_ORDER}) AS nth \
                   FROM json_each(?1) j CROSS JOIN ing_provenance p ON p.document_id = j.value \
                   WHERE p.deleted = 0) \
                 WHERE nth = 1 AND file_name IS NOT NULL"
            ),
            &[keys.as_str().into()],
            |row| Ok((row.get_text(0)?, row.get_text(1)?)),
        )?);
    }
    Ok(out)
}

/// 一份文档的全部出处，按“首次出现”的顺序分页。
pub(crate) fn list_provenance(
    view: &Query<'_>,
    document_id: &str,
    limit: u32,
    offset: u32,
) -> Result<Vec<ProvenanceRow>, SqlError> {
    let sql = format!(
        "SELECT {COLUMNS} FROM ing_provenance WHERE document_id = ?1 AND deleted = 0 \
         {FIRST_ORDER} LIMIT ?2 OFFSET ?3"
    );
    view.query_all(
        &sql,
        &[
            Param::from(document_id),
            Param::from(limit),
            Param::from(offset),
        ],
        from_row,
    )
}

/// 一份文档的出处条数。
pub(crate) fn count_provenance(view: &Query<'_>, document_id: &str) -> Result<u64, SqlError> {
    Ok(to_u64(view.query_i64(
        "SELECT count(*) FROM ing_provenance WHERE document_id = ?1 AND deleted = 0",
        &[Param::from(document_id)],
    )?))
}

/// 按出处 ID 找一条出处。
#[cfg_attr(not(test), allow(dead_code))] // 只有测试使用：切片 3 起实体与证据引用出处时接入
pub(crate) fn find_provenance(
    view: &Query<'_>,
    provenance_id: &str,
) -> Result<Option<ProvenanceRow>, SqlError> {
    let sql =
        format!("SELECT {COLUMNS} FROM ing_provenance WHERE provenance_id = ?1 AND deleted = 0");
    view.query_opt(&sql, &[Param::from(provenance_id)], from_row)
}

/// 由容器产生出处的两种方式（成员与备用数据流），SQL 片段。写成 `<别名>.{FROM_CONTAINER}` 可带表别名。
const FROM_CONTAINER: &str = "method IN ('member', 'stream')";

pub(crate) struct PlaceOrigin {
    pub(crate) filename: Option<String>,
    pub(crate) path: Option<String>,
    pub(crate) parent: Option<String>,
    pub(crate) at_root: bool,
}

/// 批量取得资料和所有活容器链上的出处。先对容器编号去重，再由调用者组合各层位置。
pub(crate) fn place_origins(
    view: &Query<'_>,
    documents: &[&str],
    with_paths: bool,
    limited: &std::collections::HashMap<String, Option<u64>>,
    walk_limit: usize,
) -> Result<Vec<(String, Option<PlaceOrigin>)>, SqlError> {
    let ids = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    let known = serde_json::to_string(&limited.keys().collect::<Vec<_>>())
        .map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        &format!(
            "WITH RECURSIVE requested(id) AS (SELECT value FROM json_each(?1)),
            limited(id) AS (SELECT value FROM json_each(?3)),
            docs(id) AS (
                SELECT id FROM requested
                UNION
                SELECT p.parent_document_id
                FROM docs d CROSS JOIN ing_provenance p ON p.document_id=d.id
                WHERE p.deleted=0 AND p.method='member' AND p.parent_document_id IS NOT NULL
                  AND d.id NOT IN (SELECT id FROM limited)
            ), skipped(id) AS MATERIALIZED (
                SELECT d.id FROM docs d
                WHERE d.id NOT IN (SELECT id FROM requested)
                  AND (d.id IN (SELECT id FROM limited) OR EXISTS (
                    SELECT 1 FROM ing_provenance p WHERE p.document_id=d.id AND p.deleted=0
                    LIMIT 1 OFFSET ?4
                  ))
            ), retained(id) AS MATERIALIZED (
                SELECT id FROM docs WHERE id NOT IN (SELECT id FROM skipped)
            )
            SELECT p.document_id, p.file_name,
                   CASE WHEN ?2 AND p.method='member' THEN coalesce(p.rel_path,p.file_name,'')
                        WHEN ?2 AND p.method='stream' THEN p.abs_path
                        WHEN ?2 AND p.method<>'note' THEN coalesce(p.abs_path,p.rel_path,p.file_name) END,
                   CASE WHEN p.method='member' THEN p.parent_document_id END,
                   CASE p.method
                       WHEN 'member' THEN 0
                       WHEN 'note' THEN 0
                       WHEN 'stream' THEN p.abs_path IS NOT NULL
                       ELSE coalesce(p.abs_path,p.rel_path,p.file_name) IS NOT NULL
                   END, 0, p.created_hlc, p.created_by, p.ordinal, p.provenance_id
            FROM retained d CROSS JOIN ing_provenance p ON p.document_id=d.id
            WHERE p.deleted=0
            UNION ALL SELECT id, NULL, NULL, NULL, 0, 1, NULL, NULL, NULL, NULL FROM skipped
            {FIRST_ORDER}"
        ),
        &[ids.as_str().into(), with_paths.into(), known.as_str().into(), (walk_limit as i64).into()],
        |row| {
            let id = row.get_text(0)?;
            if row.get_i64(5)? != 0 {
                Ok((id, None))
            } else {
                Ok((id, Some(PlaceOrigin {
                    filename: row.get_opt_text(1)?,
                    path: row.get_opt_text(2)?,
                    parent: row.get_opt_text(3)?,
                    at_root: row.get_i64(4)? != 0,
                })))
            }
        },
    )
}

/// 一份文档最早一条由容器产生的出处（成员出处，或备用数据流出处）：`doc show` 的“所在位置”从这里往上回溯
/// （ADR-0036 D61 第 7 点）。磁盘上导入的文件与随手记没有，返回 `None`。
pub(crate) fn earliest_container_provenance(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<ProvenanceRow>, SqlError> {
    let sql = format!(
        "SELECT {COLUMNS} FROM ing_provenance WHERE document_id = ?1 AND deleted = 0 \
         AND {FROM_CONTAINER} {FIRST_ORDER} LIMIT 1"
    );
    view.query_opt(&sql, &[Param::from(document_id)], from_row)
}

/// 一份文档由容器产生的出处条数（成员出处与备用数据流出处都算；“所在位置”的“另有几处”用它减一）。
pub(crate) fn count_container_provenance(
    view: &Query<'_>,
    document_id: &str,
) -> Result<u64, SqlError> {
    let sql = format!(
        "SELECT count(*) FROM ing_provenance WHERE document_id = ?1 AND deleted = 0 AND {FROM_CONTAINER}"
    );
    Ok(to_u64(view.query_i64(&sql, &[Param::from(document_id)])?))
}

/// 一个容器的直接子文件（`doc list --parent`，ADR-0036 D61 第 7 点）：出处指向它的文档（去重），按各自最早一条
/// 这种出处的先后排列，分页。`exclude_streams` 为真时不把备用数据流算作子文件（“已展开数”只数成员）。
///
/// 先后按（`created_hlc`，`ordinal`）：一次提交写进来的多条出处 `created_hlc` 相同（一个事务一个 HLC），先后靠批内序号
/// （成员出处按展开的顺序编号）。所以先按最早的 HLC，再取 HLC 相同的那几条里最小的序号；最后按文档 ID 定序，结果确定。
pub(crate) fn child_documents(
    view: &Query<'_>,
    parent_document_id: &str,
    exclude_streams: bool,
    limit: u32,
    offset: u32,
) -> Result<Vec<String>, SqlError> {
    let current = super::super::lifecycle::current_clause(view)?;
    let sql = format!(
        "SELECT p.document_id FROM ing_provenance p \
         JOIN ing_document d ON d.document_id = p.document_id AND d.deleted = 0 \
         WHERE p.parent_document_id = ?1 AND p.deleted = 0 AND {FROM_CONTAINER} {current} \
         AND (?2 = 0 OR p.relation <> 'stream') \
         GROUP BY p.document_id \
         ORDER BY min(p.created_hlc), \
         (SELECT min(q.ordinal) FROM ing_provenance q \
          WHERE q.document_id = p.document_id AND q.parent_document_id = ?1 AND q.deleted = 0 \
          AND q.created_hlc = min(p.created_hlc) AND q.{FROM_CONTAINER} \
          AND (?2 = 0 OR q.relation <> 'stream')), \
         p.document_id LIMIT ?3 OFFSET ?4"
    );
    view.query_all(
        &sql,
        &[
            Param::from(parent_document_id),
            Param::from(i64::from(exclude_streams)),
            Param::from(limit),
            Param::from(offset),
        ],
        |row| row.get_text(0),
    )
}

/// 根资料及其当前子件；用 UNION 对共享子件去重，也让环路终止。
pub(crate) fn document_tree(view: &Query<'_>, root: &str) -> Result<Vec<String>, SqlError> {
    let current = super::super::lifecycle::current_clause(view)?;
    view.query_all(
        &format!(
            "WITH RECURSIVE tree(id) AS (
                VALUES (?1)
                UNION
                SELECT p.document_id FROM tree
                JOIN ing_provenance p ON p.parent_document_id = tree.id
                JOIN ing_document d ON d.document_id = p.document_id AND d.deleted = 0
                WHERE p.deleted = 0 AND p.{FROM_CONTAINER} {current}
            ) SELECT id FROM tree ORDER BY id"
        ),
        &[root.into()],
        |row| row.get_text(0),
    )
}

/// [`child_documents`] 的总数。
pub(crate) fn count_children(
    view: &Query<'_>,
    parent_document_id: &str,
    exclude_streams: bool,
) -> Result<u64, SqlError> {
    let current = super::super::lifecycle::current_clause(view)?;
    let sql = format!(
        "SELECT count(DISTINCT p.document_id) FROM ing_provenance p \
         JOIN ing_document d ON d.document_id = p.document_id AND d.deleted = 0 \
         WHERE p.parent_document_id = ?1 AND p.deleted = 0 AND {FROM_CONTAINER} {current} \
         AND (?2 = 0 OR p.relation <> 'stream')"
    );
    Ok(to_u64(view.query_i64(
        &sql,
        &[
            Param::from(parent_document_id),
            Param::from(i64::from(exclude_streams)),
        ],
    )?))
}
