//! 库元信息 `sys_meta` 的读写（业务模块经这里访问，不直接引用 `sys_` 表；xtask R1）。
//!
//! `sys_meta` 是基础设施的表：库的类别、身份与格式版本由数据库层在迁移时写入；业务模块只经这里读写自己登记的键
//! （切片 8 起：项目库的 `canon_v` 与 `ontology_revision`，抽取模块在第一次提交时写入，ADR-0039 D94 第 6 点）。

use super::error::SqlError;
use super::sql::{Param, Query};
use super::tx::Tx;

/// 读一个键；没有这个键时为 `None`。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) fn meta_get(view: &Query<'_>, key: &str) -> Result<Option<String>, SqlError> {
    view.query_opt(
        "SELECT value FROM sys_meta WHERE key = ?1",
        &[Param::from(key)],
        |row| row.get_text(0),
    )
}

/// 按前缀分页列键，不读值。`after` 是上一页最后一个键，从头列时给前缀本身。前缀以 `:` 结尾。
pub(crate) fn meta_keys(
    view: &Query<'_>,
    prefix: &str,
    after: &str,
    limit: u32,
) -> Result<Vec<String>, SqlError> {
    // `;` 是 `:` 的下一个字符，这样范围两头都走主键。
    let end = format!("{};", prefix.trim_end_matches(':'));
    view.query_all(
        "SELECT key FROM sys_meta WHERE key > ?1 AND key < ?2 ORDER BY key LIMIT ?3",
        &[
            Param::from(after),
            Param::from(end.as_str()),
            Param::from(i64::from(limit)),
        ],
        |row| row.get_text(0),
    )
}

/// 写一个键：已有且值相同则什么也不写（返回 `false`）；否则写入并返回 `true`。
/// `key` 与 `value` 由调用方给出，值只应是版本号之类的短文本（不是资料内容）。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) fn meta_set(tx: &mut Tx<'_>, key: &str, value: &str) -> Result<bool, SqlError> {
    if meta_get(&tx.query_view(), key)?.as_deref() == Some(value) {
        return Ok(false);
    }
    let updated = tx.execute(
        "UPDATE sys_meta SET value = ?2 WHERE key = ?1",
        &[Param::from(key), Param::from(value)],
    )?;
    if updated == 0 {
        tx.execute(
            "INSERT INTO sys_meta (key, value) VALUES (?1, ?2)",
            &[Param::from(key), Param::from(value)],
        )?;
    }
    Ok(true)
}
