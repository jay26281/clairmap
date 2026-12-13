//! `ing_document`（内容身份，S 类）与 `ing_object`（本机对象文件事实，L 类）的 SQL。

use super::{to_i64, to_u64};
use crate::infra::db::{Param, Query, Row, SqlError, Tx};

/// 新文档（内容身份）。
pub(crate) struct NewDocument<'a> {
    /// `doc_` + 对象 ID 十六进制的前 32 位。
    pub(crate) document_id: &'a str,
    /// 对象 ID（64 位十六进制小写）。
    pub(crate) object_id: &'a str,
    /// 明文 SHA-256（64 位十六进制小写）。
    pub(crate) sha256: &'a str,
    /// 明文字节数。
    pub(crate) size: u64,
}

/// `ing_document` 的一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DocumentRow {
    pub(crate) document_id: String,
    pub(crate) object_id: String,
    pub(crate) sha256: String,
    pub(crate) size: u64,
    pub(crate) created_by: String,
    /// 打包的 HLC（墙钟毫秒在高位，见 `clairmap_contracts::common::Hlc`）。
    pub(crate) created_hlc: i64,
}

/// `ing_object` 的一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObjectRow {
    pub(crate) object_id: String,
    pub(crate) document_id: String,
    /// 对象头部里的密钥 ID（16 位十六进制）。
    pub(crate) key_id: String,
    pub(crate) stored_size: u64,
}

/// 对账用的一行：文档与它的对象 ID。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckRow {
    pub(crate) document_id: String,
    pub(crate) object_id: String,
    pub(crate) sha256: String,
    pub(crate) size: u64,
}

const DOCUMENT_COLUMNS: &str = "document_id, object_id, sha256, size, created_by, created_hlc";

fn document_from_row(row: &Row<'_>) -> Result<DocumentRow, SqlError> {
    Ok(DocumentRow {
        document_id: row.get_text(0)?,
        object_id: row.get_text(1)?,
        sha256: row.get_text(2)?,
        size: to_u64(row.get_i64(3)?),
        created_by: row.get_text(4)?,
        created_hlc: row.get_i64(5)?,
    })
}

/// 登记一个新文档。`document_id` 或 `object_id` 已存在则什么也不做，返回是否新建（数据库的唯一约束是判重的最终裁决，
/// 另一个进程同时导入同内容也安全）。
pub(crate) fn insert_document(tx: &mut Tx<'_>, doc: &NewDocument<'_>) -> Result<bool, SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    let inserted = tx.execute(
        "INSERT INTO ing_document (document_id, object_id, sha256, size, created_by, created_hlc) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT DO NOTHING",
        &[
            Param::from(doc.document_id),
            Param::from(doc.object_id),
            Param::from(doc.sha256),
            Param::from(to_i64(doc.size)),
            Param::from(&client),
            Param::from(hlc),
        ],
    )?;
    Ok(inserted == 1)
}

/// 登记本机的对象文件事实。`replace` 为真（对象缺失或损坏后被重写）时覆盖已有行的密钥 ID 与大小，否则已有行原样保留。
pub(crate) fn upsert_object(
    tx: &mut Tx<'_>,
    object_id: &str,
    document_id: &str,
    key_id: &str,
    stored_size: u64,
    replace: bool,
) -> Result<(), SqlError> {
    let sql = if replace {
        "INSERT INTO ing_object (object_id, document_id, key_id, stored_size) \
         VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(object_id) DO UPDATE SET \
         document_id = excluded.document_id, key_id = excluded.key_id, stored_size = excluded.stored_size"
    } else {
        "INSERT INTO ing_object (object_id, document_id, key_id, stored_size) \
         VALUES (?1, ?2, ?3, ?4) ON CONFLICT(object_id) DO NOTHING"
    };
    tx.execute(
        sql,
        &[
            Param::from(object_id),
            Param::from(document_id),
            Param::from(key_id),
            Param::from(to_i64(stored_size)),
        ],
    )?;
    Ok(())
}

/// 按文档 ID 找文档。
pub(crate) fn find_document(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<DocumentRow>, SqlError> {
    let sql = format!(
        "SELECT {DOCUMENT_COLUMNS} FROM ing_document WHERE document_id = ?1 AND deleted = 0"
    );
    view.query_opt(&sql, &[Param::from(document_id)], document_from_row)
}

pub(crate) fn find_document_including_deleted(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<DocumentRow>, SqlError> {
    let sql = format!("SELECT {DOCUMENT_COLUMNS} FROM ing_document WHERE document_id = ?1");
    view.query_opt(&sql, &[Param::from(document_id)], document_from_row)
}

/// 按对象 ID 找本机对象事实。
pub(crate) fn find_object(
    view: &Query<'_>,
    object_id: &str,
) -> Result<Option<ObjectRow>, SqlError> {
    view.query_opt(
        "SELECT object_id, document_id, key_id, stored_size FROM ing_object WHERE object_id = ?1",
        &[Param::from(object_id)],
        |row| {
            Ok(ObjectRow {
                object_id: row.get_text(0)?,
                document_id: row.get_text(1)?,
                key_id: row.get_text(2)?,
                stored_size: to_u64(row.get_i64(3)?),
            })
        },
    )
}

/// `doc list` 的筛选与排序（ADR-0043 D136）。筛选都按文档的首次出处（与摘要里的文件名、来源、方式同一行）判断。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct DocQuery<'a> {
    /// 调用方在同一快照中选出的资料 ID，编码为 JSON 数组。未给出时不限制。
    pub(crate) candidates: Option<&'a str>,
    /// 只看在这个批次里有出处的文档。
    pub(crate) batch: Option<&'a str>,
    /// `Some(true)` 只看随手记，`Some(false)` 只看文件。
    pub(crate) notes: Option<bool>,
    /// 扩展名（小写、不带点；空串表示没有扩展名），取并集；空表示不限。
    pub(crate) types: &'a [String],
    /// 首次来源（用户填的，没有时取下载地址）包含这段文字，不分大小写。
    pub(crate) source: Option<&'a str>,
    /// 首次文件名包含这段文字，不分大小写。
    pub(crate) name: Option<&'a str>,
    /// 排序键。
    pub(crate) sort: DocOrder,
    /// 倒序。
    pub(crate) desc: bool,
}

/// `doc list` 的排序键。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum DocOrder {
    #[default]
    Imported,
    Name,
    Size,
    Type,
}

/// 首次出处的扩展名（小写，不带点；没有文件名或文件名里没有点时为空串）。`rtrim(名, 去掉点的名)` 从右边削掉不是点的字符，
/// 剩下到最后一个点为止的前缀，它后面就是扩展名。
const EXT_SQL: &str = "CASE WHEN p.file_name IS NULL OR instr(p.file_name, '.') = 0 THEN '' \
     ELSE lower(substr(p.file_name, length(rtrim(p.file_name, replace(p.file_name, '.', ''))) + 1)) END";

/// 每份文档的首次出处（顺序同 `provenance::first_provenance`），左连接：没有出处的文档也列出（这时按“文件”算）。
const FIRST_JOIN: &str = "LEFT JOIN ing_provenance p ON p.provenance_id = \
     (SELECT q.provenance_id FROM ing_provenance q WHERE q.document_id = d.document_id AND q.deleted = 0 \
      ORDER BY q.created_hlc, q.created_by, q.ordinal, q.provenance_id LIMIT 1)";

/// 追加一个参数，返回它的占位符（`?n`）。
fn push<'a>(params: &mut Vec<Param<'a>>, value: Param<'a>) -> String {
    params.push(value);
    format!("?{}", params.len())
}

/// 拼出 `FROM … WHERE …` 与参数。参数都按位置绑定，筛选文字不进 SQL 文本。
fn query_clause<'a>(
    view: &Query<'_>,
    query: &DocQuery<'a>,
    ordered: bool,
) -> Result<(String, Vec<Param<'a>>), SqlError> {
    let current = super::super::lifecycle::current_clause(view)?;
    let needs_origin = query.notes.is_some()
        || !query.types.is_empty()
        || query.source.is_some()
        || query.name.is_some()
        || (ordered && matches!(query.sort, DocOrder::Name | DocOrder::Type));
    let origin = if needs_origin { FIRST_JOIN } else { "" };
    let mut sql = format!("FROM ing_document d {origin} WHERE d.deleted = 0 {current}");
    let mut params: Vec<Param<'a>> = Vec::new();
    if let Some(candidates) = query.candidates {
        let at = push(&mut params, candidates.into());
        sql.push_str(&format!(
            " AND d.document_id IN (SELECT value FROM json_each({at}))"
        ));
    }
    if let Some(batch) = query.batch {
        let at = push(&mut params, Param::from(batch));
        sql.push_str(&format!(
            " AND EXISTS (SELECT 1 FROM ing_provenance b WHERE b.document_id = d.document_id \
             AND b.batch_id = {at} AND b.deleted = 0)"
        ));
    }
    match query.notes {
        Some(true) => sql.push_str(" AND p.method = 'note'"),
        Some(false) => sql.push_str(" AND (p.method IS NULL OR p.method <> 'note')"),
        None => {}
    }
    if !query.types.is_empty() {
        let places: Vec<String> = query
            .types
            .iter()
            .map(|ext| push(&mut params, Param::from(ext)))
            .collect();
        sql.push_str(&format!(" AND ({EXT_SQL}) IN ({})", places.join(", ")));
    }
    if let Some(source) = query.source {
        let at = push(&mut params, Param::from(source));
        sql.push_str(&format!(
            " AND instr(lower(COALESCE(p.source, p.origin_url)), lower({at})) > 0"
        ));
    }
    if let Some(name) = query.name {
        let at = push(&mut params, Param::from(name));
        sql.push_str(&format!(" AND instr(lower(p.file_name), lower({at})) > 0"));
    }
    Ok((sql, params))
}

/// 排序子句：先按键，键相同的按首次入库时间与文档 ID（翻页稳定），方向一致。
fn order_clause(query: &DocQuery<'_>) -> String {
    let dir = if query.desc { "DESC" } else { "ASC" };
    let key = match query.sort {
        DocOrder::Imported => String::new(),
        DocOrder::Name => format!("lower(p.file_name) {dir}, "),
        DocOrder::Size => format!("d.size {dir}, "),
        DocOrder::Type => format!("({EXT_SQL}) {dir}, lower(p.file_name) {dir}, "),
    };
    format!("ORDER BY {key}d.created_hlc {dir}, d.document_id {dir}")
}

/// 按筛选与排序列出一页文档（ADR-0043 D136）。
pub(crate) fn query_documents(
    view: &Query<'_>,
    query: &DocQuery<'_>,
    limit: u32,
    offset: u32,
) -> Result<Vec<DocumentRow>, SqlError> {
    let (from, mut params) = query_clause(view, query, true)?;
    params.push(Param::from(limit));
    let at_limit = params.len();
    params.push(Param::from(offset));
    let at_offset = params.len();
    let sql = format!(
        "SELECT d.document_id, d.object_id, d.sha256, d.size, d.created_by, d.created_hlc {from} {} \
         LIMIT ?{at_limit} OFFSET ?{at_offset}",
        order_clause(query)
    );
    view.query_all(&sql, &params, document_from_row)
}

/// 按筛选与排序列出全部匹配文档的 ID（不分页）：命令层再按别的模块给的条件（解析状态）过滤后自己分页。
pub(crate) fn query_document_ids(
    view: &Query<'_>,
    query: &DocQuery<'_>,
) -> Result<Vec<String>, SqlError> {
    let (from, params) = query_clause(view, query, true)?;
    let sql = format!("SELECT d.document_id {from} {}", order_clause(query));
    view.query_all(&sql, &params, |row| row.get_text(0))
}

/// 符合筛选的文档数。
pub(crate) fn count_query_documents(
    view: &Query<'_>,
    query: &DocQuery<'_>,
) -> Result<u64, SqlError> {
    let (from, params) = query_clause(view, query, false)?;
    Ok(to_u64(
        view.query_i64(&format!("SELECT count(*) {from}"), &params)?,
    ))
}

/// 项目统计用（D136）：文件数、随手记数与明文大小之和。随手记按首次出处的方式判断，同 [`DocQuery::notes`]。
pub(crate) fn document_totals(view: &Query<'_>) -> Result<(u64, u64, u64), SqlError> {
    let current = super::super::lifecycle::current_clause(view)?;
    view.query_row(
        &format!(
            "SELECT count(*), COALESCE(sum(p.method = 'note'), 0), COALESCE(sum(d.size), 0) \
             FROM ing_document d {FIRST_JOIN} WHERE d.deleted = 0 {current}"
        ),
        &[],
        |row| {
            let total = to_u64(row.get_i64(0)?);
            let notes = to_u64(row.get_i64(1)?);
            Ok((total.saturating_sub(notes), notes, to_u64(row.get_i64(2)?)))
        },
    )
}

/// 文档列表，按（登记时间，文档 ID）升序。给了 `batch` 就只列在这个批次里有出处的文档。
#[cfg(test)]
pub(crate) fn list_documents(
    view: &Query<'_>,
    batch: Option<&str>,
    limit: u32,
    offset: u32,
) -> Result<Vec<DocumentRow>, SqlError> {
    let (limit, offset) = (Param::from(limit), Param::from(offset));
    match batch {
        None => {
            let sql = format!(
                "SELECT {DOCUMENT_COLUMNS} FROM ing_document WHERE deleted = 0 \
                 ORDER BY created_hlc, document_id LIMIT ?1 OFFSET ?2"
            );
            view.query_all(&sql, &[limit, offset], document_from_row)
        }
        Some(batch) => view.query_all(
            "SELECT d.document_id, d.object_id, d.sha256, d.size, d.created_by, d.created_hlc \
             FROM ing_document d WHERE d.deleted = 0 AND EXISTS \
             (SELECT 1 FROM ing_provenance p WHERE p.document_id = d.document_id \
              AND p.batch_id = ?1 AND p.deleted = 0) \
             ORDER BY d.created_hlc, d.document_id LIMIT ?2 OFFSET ?3",
            &[Param::from(batch), limit, offset],
            document_from_row,
        ),
    }
}

/// 文档总数；给了 `batch` 就只数在这个批次里有出处的文档。
#[cfg(test)]
pub(crate) fn count_documents(view: &Query<'_>, batch: Option<&str>) -> Result<u64, SqlError> {
    let count = match batch {
        None => view.query_i64("SELECT count(*) FROM ing_document WHERE deleted = 0", &[])?,
        Some(batch) => view.query_i64(
            "SELECT count(*) FROM ing_document d WHERE d.deleted = 0 AND EXISTS \
             (SELECT 1 FROM ing_provenance p WHERE p.document_id = d.document_id \
              AND p.batch_id = ?1 AND p.deleted = 0)",
            &[Param::from(batch)],
        )?,
    };
    Ok(to_u64(count))
}

/// 活文档 ID 以此前缀开头的总数；不把 `doc_` 中的下划线当通配符。
pub(crate) fn count_documents_with_prefix(view: &Query<'_>, prefix: &str) -> Result<u64, SqlError> {
    let current = super::super::lifecycle::current_clause(view)?;
    Ok(to_u64(view.query_i64(
        &format!("SELECT count(*) FROM ing_document d WHERE d.deleted = 0 {current} AND d.document_id >= ?1 AND d.document_id < ?1 || 'g'"),
        &[Param::from(prefix)],
    )?))
}

/// 页内只包含活文档；历史或墓碑不会耗尽前缀歧义的候选名额。
pub(crate) fn current_documents_with_prefix(
    view: &Query<'_>,
    prefix: &str,
    limit: u32,
) -> Result<Vec<String>, SqlError> {
    let current = super::super::lifecycle::current_clause(view)?;
    view.query_all(
        &format!("SELECT d.document_id FROM ing_document d WHERE d.deleted = 0 {current} AND d.document_id >= ?1 AND d.document_id < ?1 || 'g' ORDER BY d.document_id LIMIT ?2"),
        &[prefix.into(), limit.into()], |row| row.get_text(0),
    )
}

/// 按文档 ID 升序分页取全部文档（键集分页：`after` 是上一页最后一个文档 ID）。一致性检查逐页扫描用，内存与文档总数无关。
pub(crate) fn documents_after(
    view: &Query<'_>,
    after: Option<&str>,
    limit: u32,
) -> Result<Vec<CheckRow>, SqlError> {
    view.query_all(
        "SELECT document_id, object_id, sha256, size FROM ing_document \
         WHERE deleted = 0 AND (?1 IS NULL OR document_id > ?1) ORDER BY document_id LIMIT ?2",
        &[Param::from(after), Param::from(limit)],
        |row| {
            Ok(CheckRow {
                document_id: row.get_text(0)?,
                object_id: row.get_text(1)?,
                sha256: row.get_text(2)?,
                size: to_u64(row.get_i64(3)?),
            })
        },
    )
}
