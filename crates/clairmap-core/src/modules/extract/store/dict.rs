//! 词典的 SQL（`ext_dictionary` 全局库、`ext_project_dict` 项目库；ADR-0039 D97 第 2 点）。
//!
//! 与同目录的其他文件一样：只放 SQL，不开事务、不做业务判断。写入在调用方已开启的写事务里进行，
//! 读取用 `Query` 或事务里的 `Tx::query_view()`。两张表列相同，用 [`DictTable`] 选表：同一句 SQL 对每张表
//! 是一段固定的文本，语句缓存照常起作用。词典原文（项目词典常含客户的系统名与人名、弱口令表的词条是口令）
//! 只存在加密库里，不进审计、日志与错误信息（LOG-004）。

use crate::infra::db::{Param, Query, Row, SqlError, Tx};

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
    let mut rows = Vec::new();
    visit_dictionaries(view, table, |row| {
        rows.push(row_of(row)?);
        Ok(true)
    })?;
    Ok(rows)
}

/// 逐行核对与完整装配读取相同的词典字段。
pub(crate) fn visit_dictionaries(
    view: &Query<'_>,
    table: DictTable,
    visit: impl FnMut(&Row<'_>) -> Result<bool, SqlError>,
) -> Result<(), SqlError> {
    view.for_each(
        &format!(
            "SELECT {COLUMNS} FROM {} WHERE deleted = 0 ORDER BY dict_id",
            table.name()
        ),
        &[],
        visit,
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

/// 同一词条可以在多份资料中收录。空的资料 ID 只表示升级前的来源未知。
pub(crate) fn upsert_model_source(
    tx: &mut Tx<'_>,
    dictionary: &str,
    key: &str,
    text: &str,
    document: &str,
    source_deleted: bool,
) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute(
        "INSERT INTO ext_model_dict_source (dict_id, term_key, term_text, document_id,
                                            created_by, created_hlc, deleted, source_deleted)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
         ON CONFLICT(dict_id, term_key, document_id) DO UPDATE SET
             term_text=excluded.term_text, deleted=excluded.deleted, source_deleted=excluded.source_deleted,
             updated_by=?5, updated_hlc=?6
         WHERE deleted<>excluded.deleted OR source_deleted<>excluded.source_deleted
               OR term_text<>excluded.term_text",
        &[dictionary.into(), key.into(), text.into(), document.into(), client.as_str().into(), hlc.into(), source_deleted.into()],
    )?;
    Ok(())
}

pub(crate) struct ModelTermRemoval {
    pub(crate) dictionary: String,
    pub(crate) key: String,
    pub(crate) has_other_source: bool,
}

/// 已排序的注销范围。来源未知的旧词条没有资料 ID，不会被任何资料的注销选中。
pub(crate) fn model_term_removals(
    view: &Query<'_>,
    documents: &str,
) -> Result<Vec<ModelTermRemoval>, SqlError> {
    view.query_all(
        "WITH targets(id) AS (SELECT value FROM json_each(?1))
         SELECT s.dict_id, s.term_key,
                EXISTS (SELECT 1 FROM ext_model_dict_source a
                        WHERE a.dict_id=s.dict_id AND a.term_key=s.term_key AND a.deleted=0
                          AND a.document_id NOT IN (SELECT id FROM targets))
         FROM ext_model_dict_source s WHERE s.deleted=0 AND s.document_id IN (SELECT id FROM targets)
         GROUP BY s.dict_id, s.term_key ORDER BY s.dict_id, s.term_key",
        &[documents.into()],
        |row| Ok(ModelTermRemoval {
            dictionary: row.get_text(0)?,
            key: row.get_text(1)?,
            has_other_source: row.get_i64(2)? != 0,
        }),
    )
}

pub(crate) fn unknown_model_term_count(view: &Query<'_>) -> Result<u64, SqlError> {
    let count = view.query_i64(
        "SELECT count(*) FROM ext_model_dict_source WHERE document_id='' AND deleted=0",
        &[],
    )?;
    u64::try_from(count).map_err(|_| SqlError::row_shape(0))
}

/// 有未知来源登记且没有其他在用来源的匹配键。
pub(crate) fn unknown_model_terms_to_stop(
    view: &Query<'_>,
    dictionary: &str,
) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT old.term_key FROM ext_model_dict_source old
         WHERE old.dict_id=?1 AND old.document_id='' AND old.deleted=0
           AND NOT EXISTS (
               SELECT 1 FROM ext_model_dict_source live WHERE live.dict_id=old.dict_id
                 AND live.term_key=old.term_key AND live.document_id<>'' AND live.deleted=0
           ) ORDER BY old.term_key",
        &[dictionary.into()],
        |row| row.get_text(0),
    )
}

/// 只对未知来源登记打普通墓碑。已证实的来源与因资料注销停用的记录不变。
pub(crate) fn discard_unknown_model_sources(tx: &mut Tx<'_>) -> Result<u64, SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    let discarded = tx.execute(
        "UPDATE ext_model_dict_source SET deleted=1, updated_by=?1, updated_hlc=?2
         WHERE document_id='' AND deleted=0",
        &[client.as_str().into(), hlc.into()],
    )?;
    u64::try_from(discarded).map_err(|_| SqlError::row_shape(0))
}

pub(crate) fn retire_model_sources(tx: &mut Tx<'_>, documents: &str) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute(
        "UPDATE ext_model_dict_source SET deleted=1, source_deleted=1, updated_by=?2, updated_hlc=?3
         WHERE deleted=0 AND document_id IN (SELECT value FROM json_each(?1))",
        &[documents.into(), client.as_str().into(), hlc.into()],
    )?;
    Ok(())
}

/// 整层撤销或超限挤出的词条走普通墓碑，不标成因来源注销而停用。
pub(crate) fn discard_model_sources(
    tx: &mut Tx<'_>,
    dictionary: Option<&str>,
    key: Option<&str>,
) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute(
        "UPDATE ext_model_dict_source SET deleted=1, source_deleted=0, updated_by=?3, updated_hlc=?4
         WHERE (?1 IS NULL OR dict_id=?1) AND (?2 IS NULL OR term_key=?2)
           AND (deleted=0 OR source_deleted=1)",
        &[dictionary.into(), key.into(), client.as_str().into(), hlc.into()],
    )?;
    Ok(())
}

/// 列出仍有登记的词条，附上已停用词条的写法和旧词条的来源未知状态。
pub(crate) fn model_term_statuses(
    view: &Query<'_>,
    dictionary: &str,
) -> Result<Vec<(String, String, bool)>, SqlError> {
    view.query_all(
        "SELECT term_key, min(term_text), max(document_id='' AND deleted=0)
         FROM ext_model_dict_source WHERE dict_id=?1 AND (deleted=0 OR source_deleted=1)
         GROUP BY term_key ORDER BY term_key",
        &[dictionary.into()],
        |row| Ok((row.get_text(0)?, row.get_text(1)?, row.get_i64(2)? != 0)),
    )
}

/// 只有仍保留升级事务原样墓碑的词条可以撤回，之后收录、停用或手工撤销的记录都排除。
pub(crate) fn upgrade_stopped_model_terms(
    view: &Query<'_>,
    dictionary: &str,
    revision: i64,
    client: &str,
    limit: usize,
) -> Result<Vec<(String, String)>, SqlError> {
    view.query_all(
        "SELECT term_key, min(term_text) FROM ext_model_dict_source WHERE dict_id=?1
         GROUP BY term_key
         HAVING min(created_hlc=?2 AND created_by=?3 AND updated_hlc IS NULL
                    AND deleted=1 AND source_deleted=1)=1
         ORDER BY term_key LIMIT ?4",
        &[
            dictionary.into(),
            revision.into(),
            client.into(),
            (limit as i64).into(),
        ],
        |row| Ok((row.get_text(0)?, row.get_text(1)?)),
    )
}

/// 仅供提示统计。可恢复数量受词表容量等条件限制，不能据此判断是否仍有停用词条。
pub(crate) fn upgrade_stop_notice_keys(
    view: &Query<'_>,
    dictionary: &str,
    revision: i64,
    client: &str,
) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT DISTINCT term_key FROM ext_model_dict_source WHERE dict_id=?1
         AND created_hlc=?2 AND created_by=?3 AND updated_hlc IS NULL
         AND deleted=1 AND source_deleted=1",
        &[dictionary.into(), revision.into(), client.into()],
        |row| row.get_text(0),
    )
}

pub(crate) struct LegacyDictionaryRevision {
    pub(crate) created_hlc: i64,
    pub(crate) created_by: String,
    pub(crate) written_hlc: i64,
    pub(crate) written_by: String,
}

/// 旧版合并词典保存的两次写入修订。这里只读旧列，供 ext@3 迁移使用。
pub(crate) fn legacy_dictionary_revision(
    view: &Query<'_>,
    dictionary: &str,
) -> Result<Option<LegacyDictionaryRevision>, SqlError> {
    view.query_opt(
        "SELECT created_hlc, created_by,
                COALESCE(updated_hlc, created_hlc), COALESCE(updated_by, created_by)
         FROM ext_project_dict WHERE dict_id=?1 AND deleted=0 AND enabled=1",
        &[dictionary.into()],
        |row| {
            Ok(LegacyDictionaryRevision {
                created_hlc: row.get_i64(0)?,
                created_by: row.get_text(1)?,
                written_hlc: row.get_i64(2)?,
                written_by: row.get_text(3)?,
            })
        },
    )
}

pub(crate) fn legacy_dictionary_reset(
    view: &Query<'_>,
    sentinel: &str,
) -> Result<Option<(i64, Option<String>)>, SqlError> {
    view.query_opt(
        "SELECT COALESCE(updated_hlc, created_hlc),
                CASE WHEN updated_hlc IS NULL THEN created_by ELSE updated_by END
         FROM ext_project_dict WHERE dict_id=?1",
        &[sentinel.into()],
        |row| Ok((row.get_i64(0)?, row.get_opt_text(1)?)),
    )
}

/// 实际发布的模型提及。只有表头发布能用作精确的旧库收词证据。
pub(crate) struct LegacyModelPublication {
    pub(crate) id: String,
    pub(crate) document: String,
    pub(crate) raw: String,
    pub(crate) created_hlc: i64,
    pub(crate) created_by: String,
    pub(crate) from_header: bool,
    pub(crate) updated_hlc: Option<i64>,
    pub(crate) updated_by: Option<String>,
    pub(crate) deleted: bool,
}

/// 只在分区明确为表头时按表头处理。丢失或冲突的模型分区也算正文痕迹。
pub(crate) fn legacy_model_publication_paths(
    view: &Query<'_>,
) -> Result<Vec<(String, bool)>, SqlError> {
    view.query_all(
        "SELECT m.document_id, MAX(NOT (
            SELECT COUNT(*)=1 AND COALESCE(MAX(a.value->>'value')='header_map', 0)
            FROM json_each(CASE WHEN json_valid(m.attributes) THEN m.attributes ELSE '[]' END) a
            WHERE a.type='object' AND a.value->>'name'='source_partition'
         )) FROM ext_mention m WHERE m.extractor_id='clairmap.llm' GROUP BY m.document_id",
        &[],
        |row| Ok((row.get_text(0)?, row.get_i64(1)? != 0)),
    )
}

/// 指向实际资料的来源登记也是表头痕迹，包含曾登记后撤下的来源。
pub(crate) fn legacy_dictionary_source_documents(
    view: &Query<'_>,
) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT DISTINCT document_id FROM ext_model_dict_source WHERE document_id<>''",
        &[],
        |row| row.get_text(0),
    )
}

pub(crate) fn legacy_model_publications(
    view: &Query<'_>,
    kind: &str,
    after: &str,
) -> Result<Vec<LegacyModelPublication>, SqlError> {
    view.query_all(
        "SELECT m.mention_id, m.document_id, m.raw, m.created_hlc, m.created_by,
                EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(m.attributes)
                                                    THEN m.attributes ELSE '[]' END) a
                        WHERE a.type='object' AND a.value->>'name'='source_partition'
                          AND a.value->>'value'='header_map')
                AND EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(m.attributes)
                                                        THEN m.attributes ELSE '[]' END) a
                            WHERE a.type='object' AND a.value->>'name'='model_column'),
                m.updated_hlc, m.updated_by, m.deleted
         FROM ext_mention m
         WHERE m.mention_id>?2 AND m.entity_type=?1 AND m.extractor_id='clairmap.llm'
           AND m.extractor_version='1' AND m.parts IS NULL
         ORDER BY m.mention_id LIMIT 256",
        &[kind.into(), after.into()],
        |row| {
            Ok(LegacyModelPublication {
                id: row.get_text(0)?,
                document: row.get_text(1)?,
                raw: row.get_text(2)?,
                created_hlc: row.get_i64(3)?,
                created_by: row.get_text(4)?,
                from_header: row.get_i64(5)? != 0,
                updated_hlc: row.get_opt_i64(6)?,
                updated_by: row.get_opt_text(7)?,
                deleted: row.get_i64(8)? != 0,
            })
        },
    )
}
