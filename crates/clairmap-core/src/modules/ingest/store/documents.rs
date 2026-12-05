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

/// 文档列表，按（登记时间，文档 ID）升序。给了 `batch` 就只列在这个批次里有出处的文档。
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

/// 文档 ID 以 `prefix` 开头的文档数（文档 ID 是 `doc_` 加小写十六进制，所以 `[prefix, prefix + 'g')` 恰好是以它开头的全部 ID；
/// 不用 `LIKE`，免得 `doc_` 里的下划线被当成通配符）。含糊匹配时报告总数用。
pub(crate) fn count_documents_with_prefix(view: &Query<'_>, prefix: &str) -> Result<u64, SqlError> {
    Ok(to_u64(view.query_i64(
        "SELECT count(*) FROM ing_document WHERE deleted = 0 AND document_id >= ?1 AND document_id < ?1 || 'g'",
        &[Param::from(prefix)],
    )?))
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
