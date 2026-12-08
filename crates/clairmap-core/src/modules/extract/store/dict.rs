//! 词典的 SQL（`ext_dictionary` 全局库、`ext_project_dict` 项目库；ADR-0039 D97 第 2 点）。
//!
//! 与同目录的其他文件一样：只放 SQL，不开事务、不做业务判断。写入在调用方已开启的写事务里进行，
//! 读取用 `Query` 或事务里的 `Tx::query_view()`。两张表列相同，用 [`DictTable`] 选表：同一句 SQL 对每张表
//! 是一段固定的文本，语句缓存照常起作用。词典原文（项目词典常含客户的系统名与人名、弱口令表的词条是口令）
//! 只存在加密库里，不进审计、日志与错误信息（LOG-004）。

use crate::infra::db::{Param, Query, SqlError, Tx};

/// 两张词典表。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DictTable {
    /// 全局库的 `ext_dictionary`（R 类）。
    Global,
    /// 项目库的 `ext_project_dict`（S 类）。
    Project,
}

impl DictTable {
    fn name(self) -> &'static str {
        match self {
            Self::Global => "ext_dictionary",
            Self::Project => "ext_project_dict",
        }
    }
}

/// 一行词典（`deleted = 0` 的行才会被读出）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DictRow {
    pub(crate) dict_id: String,
    pub(crate) version: String,
    /// 用途（`DictionaryKind` 的序列化文本）。
    pub(crate) kind: String,
    /// 词典文本的 SHA-256（64 位小写十六进制）。
    pub(crate) digest: String,
    /// 导入时的 TOML 原文。
    pub(crate) source: String,
    pub(crate) signed: bool,
    pub(crate) enabled: bool,
}

const COLUMNS: &str = "dict_id, version, kind, digest, source, signed, enabled";

/// 未墓碑的词典，按词典 ID 升序。
pub(crate) fn dictionaries(view: &Query<'_>, table: DictTable) -> Result<Vec<DictRow>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {COLUMNS} FROM {} WHERE deleted = 0 ORDER BY dict_id",
            table.name()
        ),
        &[],
        row_of,
    )
}

/// 一个词典；没有（或已墓碑）时为 `None`。
pub(crate) fn dictionary(
    view: &Query<'_>,
    table: DictTable,
    dict_id: &str,
) -> Result<Option<DictRow>, SqlError> {
    view.query_opt(
        &format!(
            "SELECT {COLUMNS} FROM {} WHERE dict_id = ?1 AND deleted = 0",
            table.name()
        ),
        &[Param::from(dict_id)],
        row_of,
    )
}

/// 写入或覆盖一个词典（同 ID 覆盖；已墓碑的行复活）。
pub(crate) fn upsert_dict(
    tx: &mut Tx<'_>,
    table: DictTable,
    row: &DictRow,
    client_id: &str,
    hlc: i64,
) -> Result<(), SqlError> {
    tx.execute(
        &format!(
            "INSERT INTO {} (dict_id, version, kind, digest, source, signed, enabled, \
                 created_by, created_hlc) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
             ON CONFLICT(dict_id) DO UPDATE SET \
                 version = excluded.version, kind = excluded.kind, digest = excluded.digest, \
                 source = excluded.source, signed = excluded.signed, enabled = excluded.enabled, \
                 updated_by = ?8, updated_hlc = ?9, deleted = 0",
            table.name()
        ),
        &[
            Param::from(row.dict_id.as_str()),
            Param::from(row.version.as_str()),
            Param::from(row.kind.as_str()),
            Param::from(row.digest.as_str()),
            Param::from(row.source.as_str()),
            Param::from(row.signed),
            Param::from(row.enabled),
            Param::from(client_id),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

/// 测试用：改一个词典的原文（模拟导入之后被改坏，或引擎升级后不再接受：装配时跳过，doctor 的 `RULE_PACK_INVALID`）。
#[cfg(test)]
pub(crate) fn set_dict_source(
    tx: &mut Tx<'_>,
    table: DictTable,
    dict_id: &str,
    source: &str,
) -> Result<(), SqlError> {
    tx.execute(
        &format!("UPDATE {} SET source = ?2 WHERE dict_id = ?1", table.name()),
        &[Param::from(dict_id), Param::from(source)],
    )?;
    Ok(())
}

/// 删除一个词典（墓碑）。返回改动的行数：本来就没有或已墓碑时为 0。
pub(crate) fn dict_tombstone(
    tx: &mut Tx<'_>,
    table: DictTable,
    dict_id: &str,
    client_id: &str,
    hlc: i64,
) -> Result<usize, SqlError> {
    tx.execute(
        &format!(
            "UPDATE {} SET deleted = 1, updated_by = ?2, updated_hlc = ?3 \
             WHERE dict_id = ?1 AND deleted = 0",
            table.name()
        ),
        &[
            Param::from(dict_id),
            Param::from(client_id),
            Param::from(hlc),
        ],
    )
}

fn row_of(row: &crate::infra::db::Row<'_>) -> Result<DictRow, SqlError> {
    Ok(DictRow {
        dict_id: row.get_text(0)?,
        version: row.get_text(1)?,
        kind: row.get_text(2)?,
        digest: row.get_text(3)?,
        source: row.get_text(4)?,
        signed: row.get_i64(5)? != 0,
        enabled: row.get_i64(6)? != 0,
    })
}
