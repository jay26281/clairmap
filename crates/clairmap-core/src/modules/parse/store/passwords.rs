//! `prs_password`（项目的口令本，L 类，切片 5）的 SQL（ADR-0036 D63 第 4 点；表结构见 `migrations/0002_password.sql`）。
//!
//! 只放 SQL：不开事务、不提交、不做业务判断（容量、判重、遮挡、重新入队在 `modules::parse::passwords`）。
//! 口令本身（`secret` 列）只在本文件与 `modules::parse::passwords` 之间以 [`Zeroizing`] 转手：行类型的 `Debug` 不输出口令，
//! 读出的字节立刻放进 `Zeroizing`。

use std::fmt;

use zeroize::Zeroizing;

use super::to_u64;
use crate::infra::db::{Param, Query, Row, SqlError, Tx};

/// 查询的列：末尾两列是 `secret` 与 `last_success_hlc` 是否非空的标志（`Row` 没有可空二进制列的读取方法，非空才读取）。
const COLUMNS: &str = "password_id, created_hlc, success_count, \
     secret IS NOT NULL, last_success_hlc IS NOT NULL, secret, last_success_hlc";

/// 列表顺序：最近一次成功的在前，没用过的按加入时间在后。
const ORDER: &str =
    "ORDER BY last_success_hlc IS NULL, last_success_hlc DESC, created_hlc DESC, password_id";

/// 口令本里的一行。`Debug` 手写：不输出口令（只输出长度）。
pub(crate) struct PasswordRow {
    /// 条目 ID（UUIDv7）。
    pub(crate) id: String,
    /// 口令的 UTF-8 字节。
    pub(crate) secret: Zeroizing<Vec<u8>>,
    /// 加入时间（打包的 HLC）。
    pub(crate) created_hlc: i64,
    /// 最近一次解开文件的时间（打包的 HLC）；没用过为空。
    pub(crate) last_success_hlc: Option<i64>,
    /// 用它解开过多少个任务。
    pub(crate) success_count: u64,
}

impl fmt::Debug for PasswordRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasswordRow")
            .field("id", &self.id)
            .field("secret_bytes", &self.secret.len())
            .field("created_hlc", &self.created_hlc)
            .field("last_success_hlc", &self.last_success_hlc)
            .field("success_count", &self.success_count)
            .finish()
    }
}

fn from_row(row: &Row<'_>) -> Result<PasswordRow, SqlError> {
    Ok(PasswordRow {
        id: row.get_text(0)?,
        created_hlc: row.get_i64(1)?,
        success_count: to_u64(row.get_i64(2)?),
        secret: Zeroizing::new(if row.get_i64(3)? == 1 {
            row.get_blob(5)?
        } else {
            Vec::new()
        }),
        last_success_hlc: (row.get_i64(4)? == 1).then(|| row.get_i64(6)).transpose()?,
    })
}

/// 口令本的条数。
pub(crate) fn count_passwords(view: &Query<'_>) -> Result<u64, SqlError> {
    view.query_i64("SELECT count(*) FROM prs_password", &[])
        .map(to_u64)
}

/// 全部条目，按列表顺序（见 [`ORDER`]）。
pub(crate) fn list_passwords(view: &Query<'_>) -> Result<Vec<PasswordRow>, SqlError> {
    let sql = format!("SELECT {COLUMNS} FROM prs_password {ORDER}");
    view.query_all(&sql, &[], from_row)
}

/// 按口令本身找条目（加入时判重用）：字节完全相同的第一个。
pub(crate) fn find_password_by_secret(
    view: &Query<'_>,
    secret: &[u8],
) -> Result<Option<PasswordRow>, SqlError> {
    let sql = format!("SELECT {COLUMNS} FROM prs_password WHERE secret = ?1 {ORDER} LIMIT 1");
    view.query_opt(&sql, &[Param::Blob(secret)], from_row)
}

/// 按条目 ID 找一条。
#[allow(
    dead_code,
    reason = "第 0 步冻结的接口；删除按前缀查（find_passwords_by_prefix）"
)]
pub(crate) fn find_password(
    view: &Query<'_>,
    password_id: &str,
) -> Result<Option<PasswordRow>, SqlError> {
    let sql = format!("SELECT {COLUMNS} FROM prs_password WHERE password_id = ?1");
    view.query_opt(&sql, &[Param::from(password_id)], from_row)
}

/// 条目 ID 以 `prefix` 开头的条目（`password remove <ID 前缀>`）：按列表顺序。口令本至多 32 条，取全部在内存里筛即可。
pub(crate) fn find_passwords_by_prefix(
    view: &Query<'_>,
    prefix: &str,
) -> Result<Vec<PasswordRow>, SqlError> {
    Ok(list_passwords(view)?
        .into_iter()
        .filter(|row| row.id.starts_with(prefix))
        .collect())
}

/// 加一条。`password_id` 已存在时违反约束（调用方保证 ID 是新的 UUIDv7）。
pub(crate) fn insert_password(
    tx: &mut Tx<'_>,
    password_id: &str,
    secret: &[u8],
) -> Result<(), SqlError> {
    tx.execute(
        "INSERT INTO prs_password (password_id, secret, created_hlc, last_success_hlc, success_count) \
         VALUES (?1, ?2, ?3, NULL, 0)",
        &[
            Param::from(password_id),
            Param::Blob(secret),
            Param::from(tx.hlc_packed()),
        ],
    )?;
    Ok(())
}

/// 按条目 ID 删一条；返回是否删到了。
pub(crate) fn delete_password(tx: &mut Tx<'_>, password_id: &str) -> Result<bool, SqlError> {
    let changed = tx.execute(
        "DELETE FROM prs_password WHERE password_id = ?1",
        &[Param::from(password_id)],
    )?;
    Ok(changed == 1)
}

/// 删全部；返回删掉的条数。
pub(crate) fn delete_all_passwords(tx: &mut Tx<'_>) -> Result<u64, SqlError> {
    tx.execute("DELETE FROM prs_password", &[])
        .map(|changed| changed as u64)
}

/// 记一次成功：`success_count` 加一，最近一次成功的时间置为事务的 HLC（列表顺序随之提前）。
/// 返回是否更新到了行。
pub(crate) fn mark_password_success(tx: &mut Tx<'_>, password_id: &str) -> Result<bool, SqlError> {
    let changed = tx.execute(
        "UPDATE prs_password SET success_count = success_count + 1, last_success_hlc = ?2 \
         WHERE password_id = ?1",
        &[Param::from(password_id), Param::from(tx.hlc_packed())],
    )?;
    Ok(changed == 1)
}

/// 只把最近一次成功的时间置为事务的 HLC（列表顺序随之提前），不累计成功次数：`password add` 发现口令本里已有同一个口令时
/// 把它“当作刚用过”（契约 `PasswordAddResult::added` 的说明），但并没有多解开一个文件。返回是否更新到了行。
pub(crate) fn touch_password(tx: &mut Tx<'_>, password_id: &str) -> Result<bool, SqlError> {
    let changed = tx.execute(
        "UPDATE prs_password SET last_success_hlc = ?2 WHERE password_id = ?1",
        &[Param::from(password_id), Param::from(tx.hlc_packed())],
    )?;
    Ok(changed == 1)
}

/// 候选口令的字节数上限（同 `clairmap_contracts::worker::PASSWORD_MAX_BYTES`；表约束里的 CHECK 用同一个数）。
pub(crate) const SECRET_MAX_BYTES: usize = 256;
/// 口令本的容量（同 `clairmap_contracts::worker::PASSWORD_CANDIDATES_MAX`）：应用层限制，表约束只管单条的长度。
pub(crate) const CAPACITY: u64 = 32;
