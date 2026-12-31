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

/// 前缀下是否有记录含任一指定的 JSON 字段。
pub(crate) fn meta_has_json_fields(
    view: &Query<'_>,
    prefix: &str,
    first: &str,
    second: &str,
) -> Result<bool, SqlError> {
    let end = format!("{};", prefix.trim_end_matches(':'));
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM sys_meta WHERE key>?1 AND key<?2
         AND (json_type(value,?3) IS NOT NULL OR json_type(value,?4) IS NOT NULL))",
        &[
            prefix.into(),
            end.as_str().into(),
            first.into(),
            second.into(),
        ],
    )? != 0)
}

/// 前缀接上 `ids` 里各个编号的键，有的列出编号与值，一条语句读完。
pub(crate) fn meta_get_each(
    view: &Query<'_>,
    prefix: &str,
    ids: &[String],
) -> Result<Vec<(String, String)>, SqlError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        "SELECT j.value, m.value FROM json_each(?2) j CROSS JOIN sys_meta m ON m.key = ?1||j.value",
        &[Param::from(prefix), Param::from(ids.as_str())],
        |row| Ok((row.get_text(0)?, row.get_text(1)?)),
    )
}

/// 按键的顺序看前缀下的每个键，列出 `pick` 对值给出结果的那些。值逐个看过就放掉，不一起留在内存里。
/// 前缀以 `:` 结尾。
pub(crate) fn meta_scan<T>(
    view: &Query<'_>,
    prefix: &str,
    pick: impl Fn(&str) -> Result<Option<T>, SqlError>,
) -> Result<Vec<(String, T)>, SqlError> {
    // `;` 是 `:` 的下一个字符，这样范围两头都走主键。
    let end = format!("{};", prefix.trim_end_matches(':'));
    let rows = view.query_all(
        "SELECT key, value FROM sys_meta WHERE key > ?1 AND key < ?2 ORDER BY key",
        &[Param::from(prefix), Param::from(end.as_str())],
        |row| match pick(&row.get_text(1)?)? {
            Some(found) => Ok(Some((row.get_text(0)?, found))),
            None => Ok(None),
        },
    )?;
    Ok(rows.into_iter().flatten().collect())
}

/// 前缀下有没有一个键值满足 `found`。按键的顺序分批看，找到就停。前缀以 `:` 结尾。
pub(crate) fn meta_any(
    view: &Query<'_>,
    prefix: &str,
    found: impl Fn(&str, &str) -> Result<bool, SqlError>,
) -> Result<bool, SqlError> {
    const BATCH: usize = 32;
    let end = format!("{};", prefix.trim_end_matches(':'));
    let mut after = prefix.to_owned();
    loop {
        let rows = view.query_all(
            &format!(
                "SELECT key, value FROM sys_meta WHERE key > ?1 AND key < ?2 ORDER BY key LIMIT {BATCH}"
            ),
            &[Param::from(after.as_str()), Param::from(end.as_str())],
            |row| Ok((row.get_text(0)?, row.get_text(1)?)),
        )?;
        for (key, value) in &rows {
            if found(key, value)? {
                return Ok(true);
            }
        }
        match rows.into_iter().nth(BATCH - 1) {
            Some((last, _)) => after = last,
            None => return Ok(false),
        }
    }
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
