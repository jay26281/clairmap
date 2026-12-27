//! 业务模块执行 SQL 的受限接口：参数、行、只读查询句柄，以及对语句种类的把关。
//!
//! `rusqlite` 的类型不出 `infra/db`（ADR-0027 第 8 条）：模块的 store 代码只见到这里的 [`Param`]、[`Row`]、
//! [`Query`] 与 [`Tx`](super::Tx)。语句经过两道把关：
//!
//! 1. [`check_statement`] 看语句文本：跳过空白、注释与前导分号取第一个关键字，并拒绝多于一条语句的文本。
//!    它在交给 SQLite 之前拒绝，所以被拒绝的文本不会被编译（多语句的后半段也不会）。
//! 2. 连接上的授权回调（`authorizer.rs`）由 SQLite 在编译时按解析后的动作授权，与文本怎么写无关，是真正的保证；
//!    文本检查只是第一层、也是更好懂的错误信息。
//!
//! - 写事务（[`Tx`](super::Tx)）不允许事务控制、`ATTACH`、`PRAGMA`、`VACUUM` 与 DDL。事务只能由 `Db::write` 开始与结束，
//!   表结构只能经迁移改变（ADR-0027 第 9 条），业务代码没有别的路径。
//! - 只读查询只允许白名单内的只读 `PRAGMA`（读取 `table_info` 等，不带赋值），不允许事务控制与 `ATTACH`。

use std::cell::Cell;

use rusqlite::types::{ToSql, ToSqlOutput, Value, ValueRef};
use rusqlite::{CachedStatement, Connection};

use super::error::SqlError;

/// 绑定到 SQL 占位符的参数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Param<'a> {
    /// SQL 的 NULL。
    Absent,
    Int(i64),
    /// 实数（REAL 列，如提及的置信度）。
    Real(f64),
    Text(&'a str),
    Blob(&'a [u8]),
}

impl ToSql for Param<'_> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(match self {
            Self::Absent => ToSqlOutput::Owned(Value::Null),
            Self::Int(value) => ToSqlOutput::Owned(Value::Integer(*value)),
            Self::Real(value) => ToSqlOutput::Owned(Value::Real(*value)),
            Self::Text(text) => ToSqlOutput::Borrowed(ValueRef::Text(text.as_bytes())),
            Self::Blob(bytes) => ToSqlOutput::Borrowed(ValueRef::Blob(bytes)),
        })
    }
}

impl From<i64> for Param<'_> {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<f64> for Param<'_> {
    fn from(value: f64) -> Self {
        Self::Real(value)
    }
}

impl From<u32> for Param<'_> {
    fn from(value: u32) -> Self {
        Self::Int(i64::from(value))
    }
}

impl From<bool> for Param<'_> {
    fn from(value: bool) -> Self {
        Self::Int(i64::from(value))
    }
}

impl<'a> From<&'a str> for Param<'a> {
    fn from(value: &'a str) -> Self {
        Self::Text(value)
    }
}

impl<'a> From<&'a String> for Param<'a> {
    fn from(value: &'a String) -> Self {
        Self::Text(value.as_str())
    }
}

impl<'a> From<&'a [u8]> for Param<'a> {
    fn from(value: &'a [u8]) -> Self {
        Self::Blob(value)
    }
}

impl<'a> From<Option<&'a str>> for Param<'a> {
    fn from(value: Option<&'a str>) -> Self {
        value.map_or(Self::Absent, Self::Text)
    }
}

impl<'a> From<Option<&'a String>> for Param<'a> {
    fn from(value: Option<&'a String>) -> Self {
        value.map_or(Self::Absent, |text| Self::Text(text.as_str()))
    }
}

impl From<Option<i64>> for Param<'_> {
    fn from(value: Option<i64>) -> Self {
        value.map_or(Self::Absent, Self::Int)
    }
}

/// 一行查询结果。列按位置（从 0 起）读取。
pub(crate) struct Row<'a> {
    inner: &'a rusqlite::Row<'a>,
}

impl Row<'_> {
    /// 整数列。
    pub(crate) fn get_i64(&self, index: usize) -> Result<i64, SqlError> {
        Ok(self.inner.get(index)?)
    }

    /// 可空整数列。
    pub(crate) fn get_opt_i64(&self, index: usize) -> Result<Option<i64>, SqlError> {
        Ok(self.inner.get(index)?)
    }

    /// 实数列（REAL 列；库里存的是整数时 SQLite 也按实数读回）。
    #[allow(
        dead_code,
        reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
    )]
    pub(crate) fn get_f64(&self, index: usize) -> Result<f64, SqlError> {
        Ok(self.inner.get(index)?)
    }

    /// 文本列。
    pub(crate) fn get_text(&self, index: usize) -> Result<String, SqlError> {
        Ok(self.inner.get(index)?)
    }

    /// 借用本行的文本，供逐行统计在查找已有键时复用缓冲区。
    pub(crate) fn get_str(&self, index: usize) -> Result<&str, SqlError> {
        self.inner
            .get_ref(index)?
            .as_str()
            .map_err(|_| SqlError::row_shape(index))
    }

    /// 可空文本列。
    pub(crate) fn get_opt_text(&self, index: usize) -> Result<Option<String>, SqlError> {
        Ok(self.inner.get(index)?)
    }

    /// 二进制列。
    pub(crate) fn get_blob(&self, index: usize) -> Result<Vec<u8>, SqlError> {
        Ok(self.inner.get(index)?)
    }
}

/// 允许的语句种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Guard {
    /// 写事务里的业务语句。
    Write,
    /// 只读连接上的查询。
    Read,
}

/// 对语句文本的词法扫描结果。
#[derive(Debug, PartialEq, Eq)]
struct Scan {
    /// 第一个关键字（大写）；跳过空白、SQL 注释与前导的空语句 `;`。
    keyword: String,
    /// 第一条语句之后是否还有内容（多条语句）。
    extra_statement: bool,
}

/// 跳过空白与 SQL 注释；`semicolons` 为真时一并跳过 `;`（空语句）。未结束的块注释吃到末尾。
fn skip_trivia(bytes: &[u8], mut i: usize, semicolons: bool) -> usize {
    loop {
        match bytes.get(i) {
            Some(b) if b.is_ascii_whitespace() => i += 1,
            Some(b';') if semicolons => i += 1,
            Some(b'-') if bytes.get(i + 1) == Some(&b'-') => {
                while bytes.get(i).is_some_and(|b| *b != b'\n') {
                    i += 1;
                }
            }
            Some(b'/') if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
            }
            _ => return i,
        }
    }
}

/// 从第一条语句的开头扫到它的结束（不在引号、方括号与注释里的第一个 `;`），返回结束之后的位置。
fn skip_statement(bytes: &[u8], mut i: usize) -> usize {
    while let Some(&byte) = bytes.get(i) {
        match byte {
            b';' => return i + 1,
            b'\'' | b'"' | b'`' => {
                // 引号字符串或标识符；两个连续的引号是转义，等于结束后立刻又开始，同一个循环处理。
                i += 1;
                while bytes.get(i).is_some_and(|b| *b != byte) {
                    i += 1;
                }
                i += 1;
            }
            b'[' => {
                while bytes.get(i).is_some_and(|b| *b != b']') {
                    i += 1;
                }
                i += 1;
            }
            b'-' if bytes.get(i + 1) == Some(&b'-') => i = skip_trivia(bytes, i, false),
            b'/' if bytes.get(i + 1) == Some(&b'*') => i = skip_trivia(bytes, i, false),
            _ => i += 1,
        }
    }
    bytes.len()
}

fn scan(sql: &str) -> Scan {
    let bytes = sql.as_bytes();
    let start = skip_trivia(bytes, 0, true).min(bytes.len());
    let keyword = bytes[start..]
        .iter()
        .take_while(|b| b.is_ascii_alphabetic())
        .map(|b| char::from(b.to_ascii_uppercase()))
        .collect();
    let end = skip_statement(bytes, start);
    let rest = skip_trivia(bytes, end.min(bytes.len()), true);
    Scan {
        keyword,
        extra_statement: rest < bytes.len(),
    }
}

/// 语句的第一个关键字（大写），跳过空白、SQL 注释与前导分号。
// 只有测试使用
#[cfg_attr(not(test), allow(dead_code))]
fn first_keyword(sql: &str) -> String {
    scan(sql).keyword
}

/// 检查语句种类；不允许的返回 [`SqlError`]（分类为 `Misuse`）。
pub(super) fn check_statement(sql: &str, guard: Guard) -> Result<(), SqlError> {
    let Scan {
        keyword,
        extra_statement,
    } = scan(sql);
    if extra_statement {
        return Err(SqlError::misuse("一次只能执行一条语句"));
    }
    let control = matches!(
        keyword.as_str(),
        "BEGIN"
            | "COMMIT"
            | "END"
            | "ROLLBACK"
            | "SAVEPOINT"
            | "RELEASE"
            | "ATTACH"
            | "DETACH"
            | "VACUUM"
    );
    if control {
        return Err(SqlError::misuse(
            "事务控制、ATTACH 与 VACUUM 只能由数据库层执行",
        ));
    }
    if guard == Guard::Write
        && matches!(
            keyword.as_str(),
            "PRAGMA" | "CREATE" | "DROP" | "ALTER" | "REINDEX" | "ANALYZE"
        )
    {
        return Err(SqlError::misuse(
            "写事务里不允许 PRAGMA 与 DDL，表结构只能经迁移改变",
        ));
    }
    Ok(())
}

fn bind<'p>(params: &'p [Param<'p>]) -> impl Iterator<Item = &'p dyn ToSql> + 'p {
    params.iter().map(|param| param as &dyn ToSql)
}

/// 取（或编译）语句。语句文本是业务代码里的常量，不含数据，可以放进语句缓存。
fn prepare<'c>(conn: &'c Connection, sql: &str) -> Result<CachedStatement<'c>, SqlError> {
    conn.prepare_cached(sql)
        .map_err(|error| SqlError::on(conn, error))
}

/// 执行一条不返回行的语句，返回受影响的行数。
pub(super) fn execute(
    conn: &Connection,
    sql: &str,
    params: &[Param<'_>],
    guard: Guard,
) -> Result<usize, SqlError> {
    check_statement(sql, guard)?;
    let mut statement = prepare(conn, sql)?;
    statement
        .execute(rusqlite::params_from_iter(bind(params)))
        .map_err(|error| SqlError::on(conn, error))
}

/// 恰好一行。
pub(super) fn query_row<T>(
    conn: &Connection,
    sql: &str,
    params: &[Param<'_>],
    guard: Guard,
    map: impl FnOnce(&Row<'_>) -> Result<T, SqlError>,
) -> Result<T, SqlError> {
    query_opt(conn, sql, params, guard, map)?
        .ok_or_else(|| rusqlite::Error::QueryReturnedNoRows.into())
}

/// 零行或一行（多于一行时取第一行）。
pub(super) fn query_opt<T>(
    conn: &Connection,
    sql: &str,
    params: &[Param<'_>],
    guard: Guard,
    map: impl FnOnce(&Row<'_>) -> Result<T, SqlError>,
) -> Result<Option<T>, SqlError> {
    check_statement(sql, guard)?;
    let mut statement = prepare(conn, sql)?;
    let failed = |error| SqlError::on(conn, error);
    let mut rows = statement
        .query(rusqlite::params_from_iter(bind(params)))
        .map_err(failed)?;
    match rows.next().map_err(failed)? {
        Some(row) => Ok(Some(map(&Row { inner: row })?)),
        None => Ok(None),
    }
}

/// 逐行处理；回调返回 `false` 时提前结束。不把整个结果集读进内存。
pub(super) fn for_each(
    conn: &Connection,
    sql: &str,
    params: &[Param<'_>],
    guard: Guard,
    mut visit: impl FnMut(&Row<'_>) -> Result<bool, SqlError>,
) -> Result<(), SqlError> {
    check_statement(sql, guard)?;
    let mut statement = prepare(conn, sql)?;
    let failed = |error| SqlError::on(conn, error);
    let mut rows = statement
        .query(rusqlite::params_from_iter(bind(params)))
        .map_err(failed)?;
    while let Some(row) = rows.next().map_err(failed)? {
        if !visit(&Row { inner: row })? {
            break;
        }
    }
    Ok(())
}

/// 全部行。
pub(super) fn query_all<T>(
    conn: &Connection,
    sql: &str,
    params: &[Param<'_>],
    guard: Guard,
    mut map: impl FnMut(&Row<'_>) -> Result<T, SqlError>,
) -> Result<Vec<T>, SqlError> {
    let mut out = Vec::new();
    for_each(conn, sql, params, guard, |row| {
        out.push(map(row)?);
        Ok(true)
    })?;
    Ok(out)
}

/// 单次受限快照在复制字段前扣除行数和原始字节，包含稍后被过滤的行。
pub(crate) struct ReadBudget {
    rows: Cell<usize>,
    bytes: Cell<usize>,
    exhausted: Cell<bool>,
}

impl ReadBudget {
    pub(crate) fn new(rows: usize, bytes: usize) -> Self {
        Self {
            rows: Cell::new(rows),
            bytes: Cell::new(bytes),
            exhausted: Cell::new(false),
        }
    }

    pub(crate) fn exhausted(&self) -> bool {
        self.exhausted.get()
    }

    fn stop(&self) -> SqlError {
        self.exhausted.set(true);
        SqlError::invalid_input("读取超出工作预算")
    }

    fn charge_bytes(&self, bytes: usize) -> Result<(), SqlError> {
        if self.exhausted() {
            return Err(self.stop());
        }
        let Some(remaining) = self.bytes.get().checked_sub(bytes) else {
            self.bytes.set(0);
            return Err(self.stop());
        };
        self.bytes.set(remaining);
        Ok(())
    }

    fn charge_row(&self, row: &Row<'_>) -> Result<(), SqlError> {
        let rows = self.rows.get().checked_sub(1).ok_or_else(|| self.stop())?;
        self.rows.set(rows);
        for index in 0..row.inner.as_ref().column_count() {
            let size = match row.inner.get_ref(index)? {
                ValueRef::Text(text) | ValueRef::Blob(text) => text.len(),
                ValueRef::Integer(_) | ValueRef::Real(_) => 8,
                ValueRef::Null => 0,
            };
            self.charge_bytes(size)?;
        }
        Ok(())
    }
}

/// 只读查询句柄：`Db::read` 的闭包拿到它，`Tx::query_view` 也能取得（看得到本事务尚未提交的写入）。
pub(crate) struct Query<'c> {
    conn: &'c Connection,
    guard: Guard,
    budget: Option<&'c ReadBudget>,
}

impl<'c> Query<'c> {
    /// 只读连接上的查询，允许 `PRAGMA`（读取 `table_info` 等）。
    pub(super) fn read_only(conn: &'c Connection) -> Self {
        Self {
            conn,
            guard: Guard::Read,
            budget: None,
        }
    }

    /// 写连接上的视图：按写事务的规则把关，不允许 `PRAGMA`。
    pub(super) fn on_writer(conn: &'c Connection) -> Self {
        Self {
            conn,
            guard: Guard::Write,
            budget: None,
        }
    }

    /// 本快照最近一次已提交写事务的 HLC。长操作的中间事务也推进它。
    pub(crate) fn write_revision(&self) -> Result<u64, SqlError> {
        let revision =
            self.query_i64("SELECT last_hlc FROM sys_hlc_state WHERE name='main'", &[])?;
        u64::try_from(revision).map_err(|_| SqlError::row_shape(0))
    }

    pub(crate) fn bounded<'a>(&'a self, budget: &'a ReadBudget) -> Query<'a> {
        Query {
            conn: self.conn,
            guard: self.guard,
            budget: Some(budget),
        }
    }

    /// 外部密文对象在解包前按权威字节长度预扣，普通查询保留原行为。
    pub(crate) fn charge_object(&self, bytes: u64) -> Result<(), SqlError> {
        self.budget.map_or(Ok(()), |budget| {
            budget.charge_bytes(usize::try_from(bytes).unwrap_or(usize::MAX))
        })
    }

    pub(crate) fn is_bounded(&self) -> bool {
        self.budget.is_some()
    }

    fn charge(&self, row: &Row<'_>) -> Result<(), SqlError> {
        self.budget.map_or(Ok(()), |budget| budget.charge_row(row))
    }

    /// 恰好一行；没有结果时返回分类为 `NoRows` 的错误。
    pub(crate) fn query_row<T>(
        &self,
        sql: &str,
        params: &[Param<'_>],
        map: impl FnOnce(&Row<'_>) -> Result<T, SqlError>,
    ) -> Result<T, SqlError> {
        query_row(self.conn, sql, params, self.guard, |row| {
            self.charge(row)?;
            map(row)
        })
    }

    /// 零行或一行。
    pub(crate) fn query_opt<T>(
        &self,
        sql: &str,
        params: &[Param<'_>],
        map: impl FnOnce(&Row<'_>) -> Result<T, SqlError>,
    ) -> Result<Option<T>, SqlError> {
        query_opt(self.conn, sql, params, self.guard, |row| {
            self.charge(row)?;
            map(row)
        })
    }

    /// 全部行。
    pub(crate) fn query_all<T>(
        &self,
        sql: &str,
        params: &[Param<'_>],
        mut map: impl FnMut(&Row<'_>) -> Result<T, SqlError>,
    ) -> Result<Vec<T>, SqlError> {
        query_all(self.conn, sql, params, self.guard, |row| {
            self.charge(row)?;
            map(row)
        })
    }

    /// 逐行处理，回调返回 `false` 时提前结束。
    pub(crate) fn for_each(
        &self,
        sql: &str,
        params: &[Param<'_>],
        mut visit: impl FnMut(&Row<'_>) -> Result<bool, SqlError>,
    ) -> Result<(), SqlError> {
        for_each(self.conn, sql, params, self.guard, |row| {
            self.charge(row)?;
            visit(row)
        })
    }

    /// 一个整数结果的查询（`SELECT COUNT(*) ...`）。
    pub(crate) fn query_i64(&self, sql: &str, params: &[Param<'_>]) -> Result<i64, SqlError> {
        self.query_row(sql, params, |row| row.get_i64(0))
    }

    /// 一个文本结果的查询。
    // 只有测试使用
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn query_text(&self, sql: &str, params: &[Param<'_>]) -> Result<String, SqlError> {
        self.query_row(sql, params, |row| row.get_text(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_005_first_keyword_skips_whitespace_comments_and_empty_statements() {
        assert_eq!(first_keyword("  select 1"), "SELECT");
        assert_eq!(first_keyword("-- 注释\nBegin immediate"), "BEGIN");
        assert_eq!(first_keyword("/* a */ /* b */ commit"), "COMMIT");
        assert_eq!(first_keyword("\n\t-- x\n  -- y\n pragma x"), "PRAGMA");
        assert_eq!(first_keyword("/* 未结束"), "");
        assert_eq!(first_keyword(""), "");
        // 前导分号是空语句，SQLite 照常编译后面的真正语句（DB-02）
        assert_eq!(first_keyword("; DROP TRIGGER x"), "DROP");
        assert_eq!(first_keyword(";;BEGIN"), "BEGIN");
        assert_eq!(
            first_keyword("/*c*/;-- c\n attach database ':memory:' as z"),
            "ATTACH"
        );
    }

    #[test]
    fn arc_005_scan_finds_a_second_statement_only_outside_quotes_and_comments() {
        let extra = |sql: &str| scan(sql).extra_statement;
        // 多条语句
        assert!(extra("SELECT 1; SELECT 2"));
        assert!(extra("SELECT 1; PRAGMA writable_schema = 1"));
        assert!(extra("SELECT 1;/* x */ DELETE FROM a"));
        assert!(extra("SELECT 1; -- 注释\n COMMIT"));
        assert!(extra("; ; SELECT 1; SELECT 2"));
        // 一条语句：末尾分号、注释、引号与方括号里的分号都不算
        assert!(!extra("SELECT 1"));
        assert!(!extra("SELECT 1;"));
        assert!(!extra("SELECT 1 ;; "));
        assert!(!extra("SELECT 1; -- 之后只有注释"));
        assert!(!extra("SELECT 1; /* 之后只有注释 */"));
        assert!(!extra("SELECT 'a;b', \"c;d\", `e;f`, [g;h] FROM t"));
        assert!(!extra("SELECT 'it''s; fine' FROM t"));
        assert!(!extra("SELECT 1 -- 注释里的; 分号\n FROM t"));
        assert!(!extra("SELECT 1 /* 块注释里的; 分号 */ FROM t"));
        assert!(!extra("SELECT 'a"), "未结束的字符串吃到末尾");
        assert!(!extra(""));
    }

    #[test]
    fn arc_005_write_guard_rejects_control_ddl_and_pragma() {
        for sql in [
            "BEGIN",
            "begin immediate",
            "COMMIT",
            "END",
            "ROLLBACK",
            "SAVEPOINT a",
            "RELEASE a",
            "ATTACH DATABASE 'x' AS y",
            "DETACH y",
            "VACUUM",
            "PRAGMA query_only = OFF",
            "/* 伪装 */ PRAGMA writable_schema = ON",
            "CREATE TABLE x_y (a TEXT) STRICT",
            "DROP TRIGGER aud_event_no_update",
            "ALTER TABLE a ADD COLUMN b TEXT",
            "ANALYZE",
            // 前导分号与注释（DB-02）
            "; DROP TRIGGER aud_event_no_update",
            ";BEGIN",
            "; COMMIT",
            ";PRAGMA writable_schema = ON",
            "/*x*/ ; ATTACH DATABASE 'x.db' AS x",
            "-- c\n;;\n VACUUM",
            // 多条语句：即使第一条合法
            "SELECT 1; PRAGMA writable_schema = ON",
            "SELECT 1; COMMIT",
            "DELETE FROM a; DROP TABLE a",
        ] {
            let err = check_statement(sql, Guard::Write).expect_err(sql);
            assert_eq!(
                err.kind(),
                super::super::error::SqlErrorKind::Misuse,
                "{sql}"
            );
        }
        for sql in [
            "SELECT 1",
            "SELECT 1;",
            "INSERT INTO a (b) VALUES (?1)",
            "update a set b = 1",
            "DELETE FROM a",
            "WITH t AS (SELECT 1) SELECT * FROM t",
            "REPLACE INTO a (b) VALUES (1)",
            "INSERT INTO a (b) VALUES ('x;y')",
        ] {
            assert!(check_statement(sql, Guard::Write).is_ok(), "{sql}");
        }
    }

    #[test]
    fn arc_005_read_guard_allows_pragma_text_but_not_control_or_extra_statements() {
        // 文本守卫放行 PRAGMA：是否真能执行由连接上的授权回调按白名单决定（见 tests/write_path.rs）
        assert!(check_statement("PRAGMA table_info(sys_meta)", Guard::Read).is_ok());
        assert!(check_statement("SELECT 1", Guard::Read).is_ok());
        assert!(check_statement("ATTACH 'x' AS y", Guard::Read).is_err());
        assert!(check_statement("; ATTACH 'x' AS y", Guard::Read).is_err());
        assert!(check_statement("BEGIN", Guard::Read).is_err());
        assert!(check_statement(";BEGIN", Guard::Read).is_err());
        assert!(check_statement("VACUUM", Guard::Read).is_err());
        assert!(check_statement("SELECT 1; SELECT 2", Guard::Read).is_err());
    }

    #[test]
    fn arc_005_param_conversions() {
        assert_eq!(Param::from(5_i64), Param::Int(5));
        assert_eq!(Param::from(true), Param::Int(1));
        assert_eq!(Param::from(7_u32), Param::Int(7));
        assert_eq!(Param::from(0.5_f64), Param::Real(0.5));
        assert_eq!(Param::from("x"), Param::Text("x"));
        let owned = String::from("y");
        assert_eq!(Param::from(&owned), Param::Text("y"));
        assert_eq!(Param::from(None::<&str>), Param::Absent);
        assert_eq!(Param::from(Some("z")), Param::Text("z"));
        assert_eq!(Param::from(None::<i64>), Param::Absent);
        assert_eq!(Param::from(&[1_u8, 2][..]), Param::Blob(&[1, 2]));
    }
}
