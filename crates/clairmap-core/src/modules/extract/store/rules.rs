//! 规则包与启停的 SQL（`ext_rule_pack`、`ext_rule_override`；ADR-0039 D96）。
//!
//! 与同目录的其他文件一样：只放 SQL，不开事务、不做业务判断。写入在调用方已开启的写事务里进行，
//! 读取用 `Query` 或事务里的 `Tx::query_view()`。规则包的原文只存在加密的全局库里，不进审计、日志与错误信息（LOG-004）。

use std::collections::BTreeMap;

use crate::infra::db::{Param, Query, SqlError, Tx};

/// 全局库里一行导入的规则包（`deleted = 0` 的行才会被读出）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ImportedPackRow {
    pub(crate) pack_id: String,
    pub(crate) version: String,
    /// 包文本的 SHA-256（64 位小写十六进制）。
    pub(crate) digest: String,
    /// 导入时的 TOML 原文。
    pub(crate) source: String,
    pub(crate) signed: bool,
    /// 签名密钥的标识；没有签名或签名无效时为空。
    pub(crate) key_id: Option<String>,
    pub(crate) enabled: bool,
    pub(crate) rules: u32,
}

/// 导入的规则包，按包 ID 升序。
pub(crate) fn imported_packs(view: &Query<'_>) -> Result<Vec<ImportedPackRow>, SqlError> {
    view.query_all(
        "SELECT pack_id, version, digest, source, signed, key_id, enabled, rules \
         FROM ext_rule_pack WHERE deleted = 0 ORDER BY pack_id",
        &[],
        row_of,
    )
}

/// 一个导入的规则包；没有（或已墓碑）时为 `None`。
pub(crate) fn imported_pack(
    view: &Query<'_>,
    pack_id: &str,
) -> Result<Option<ImportedPackRow>, SqlError> {
    view.query_opt(
        "SELECT pack_id, version, digest, source, signed, key_id, enabled, rules \
         FROM ext_rule_pack WHERE pack_id = ?1 AND deleted = 0",
        &[Param::from(pack_id)],
        row_of,
    )
}

/// 一个包是否在库里（含已墓碑的行）；导入同 ID 覆盖时用。
pub(crate) fn pack_exists(view: &Query<'_>, pack_id: &str) -> Result<bool, SqlError> {
    view.query_opt(
        "SELECT 1 FROM ext_rule_pack WHERE pack_id = ?1",
        &[Param::from(pack_id)],
        |row| row.get_i64(0),
    )
    .map(|found| found.is_some())
}

/// 未墓碑的导入包数（上限 64，D96 第 4 点）。
pub(crate) fn imported_pack_count(view: &Query<'_>) -> Result<u64, SqlError> {
    view.query_opt(
        "SELECT COUNT(*) FROM ext_rule_pack WHERE deleted = 0",
        &[],
        |row| row.get_i64(0),
    )
    .map(|count| count.unwrap_or(0).max(0) as u64)
}

/// 生效的启停覆盖：`<包 ID>` 或 `<包 ID>/<规则 ID>` → 是否启用；只取未墓碑的行。
pub(crate) fn overrides(view: &Query<'_>) -> Result<BTreeMap<String, bool>, SqlError> {
    Ok(view
        .query_all(
            "SELECT rule_ref, enabled FROM ext_rule_override WHERE deleted = 0",
            &[],
            |row| Ok((row.get_text(0)?, row.get_i64(1)? != 0)),
        )?
        .into_iter()
        .collect())
}

/// 写入或覆盖一个导入的规则包（同 ID 覆盖；已墓碑的行复活）。
pub(crate) fn upsert_pack(
    tx: &mut Tx<'_>,
    pack: &ImportedPackRow,
    client_id: &str,
    hlc: i64,
) -> Result<(), SqlError> {
    tx.execute(
        "INSERT INTO ext_rule_pack (pack_id, version, digest, source, signed, key_id, enabled, rules, \
             created_by, created_hlc) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
         ON CONFLICT(pack_id) DO UPDATE SET \
             version = excluded.version, digest = excluded.digest, source = excluded.source, \
             signed = excluded.signed, key_id = excluded.key_id, enabled = excluded.enabled, \
             rules = excluded.rules, updated_by = ?9, updated_hlc = ?10, deleted = 0",
        &[
            Param::from(pack.pack_id.as_str()),
            Param::from(pack.version.as_str()),
            Param::from(pack.digest.as_str()),
            Param::from(pack.source.as_str()),
            Param::from(pack.signed),
            Param::from(pack.key_id.as_deref()),
            Param::from(pack.enabled),
            Param::from(pack.rules),
            Param::from(client_id),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

/// 整包启停（导入的包改 `ext_rule_pack.enabled`，D96）。
pub(crate) fn set_pack_enabled(
    tx: &mut Tx<'_>,
    pack_id: &str,
    enabled: bool,
    client_id: &str,
    hlc: i64,
) -> Result<usize, SqlError> {
    tx.execute(
        "UPDATE ext_rule_pack SET enabled = ?2, updated_by = ?3, updated_hlc = ?4 \
         WHERE pack_id = ?1 AND deleted = 0",
        &[
            Param::from(pack_id),
            Param::from(enabled),
            Param::from(client_id),
            Param::from(hlc),
        ],
    )
}

/// 整包或单条规则的启停覆盖（内置包与单条规则走这里）。
pub(crate) fn upsert_override(
    tx: &mut Tx<'_>,
    rule_ref: &str,
    enabled: bool,
    client_id: &str,
    hlc: i64,
) -> Result<(), SqlError> {
    tx.execute(
        "INSERT INTO ext_rule_override (rule_ref, enabled, created_by, created_hlc) \
         VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(rule_ref) DO UPDATE SET \
             enabled = excluded.enabled, updated_by = ?3, updated_hlc = ?4, deleted = 0",
        &[
            Param::from(rule_ref),
            Param::from(enabled),
            Param::from(client_id),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

fn row_of(row: &crate::infra::db::Row<'_>) -> Result<ImportedPackRow, SqlError> {
    let rules = row.get_i64(7)?;
    Ok(ImportedPackRow {
        pack_id: row.get_text(0)?,
        version: row.get_text(1)?,
        digest: row.get_text(2)?,
        source: row.get_text(3)?,
        signed: row.get_i64(4)? != 0,
        key_id: row.get_opt_text(5)?,
        enabled: row.get_i64(6)? != 0,
        rules: u32::try_from(rules).unwrap_or(u32::MAX),
    })
}
