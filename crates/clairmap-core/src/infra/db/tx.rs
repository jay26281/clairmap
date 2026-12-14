//! 写事务句柄 [`Tx`]：业务模块的 store 代码拿到的唯一写入手段（ADR-0028 第 1 条）。
//!
//! `Tx` 的字段私有，构造函数只对 `infra::db` 内部可见，没有提交、回滚、开新事务的方法；
//! 它只在 [`Db::write`](super::Db::write) 或长操作的写事务里存在，闭包返回后即失效。
//! 因此业务模块写不出绕过审计的代码：要写库只能拿到 `Tx`，而 `Tx` 只来自带审计的写入口。

use clairmap_contracts::common::Hlc;
use rusqlite::Connection;

use super::detail::AuditDetail;
use super::error::SqlError;
use super::sql::{self, Guard, Param, Query, Row};

/// 一个写事务。事务内所有行共用同一个 HLC（ADR-0027 第 3 条）。
pub(crate) struct Tx<'c> {
    conn: &'c Connection,
    hlc: Hlc,
    hlc_packed: i64,
    client_id: &'c str,
    project_id: Option<&'c str>,
    detail: Option<AuditDetail>,
}

impl<'c> Tx<'c> {
    /// 只有 `infra::db` 内部能构造。
    pub(super) fn new(
        conn: &'c Connection,
        hlc: Hlc,
        hlc_packed: i64,
        client_id: &'c str,
        project_id: Option<&'c str>,
    ) -> Self {
        Self {
            conn,
            hlc,
            hlc_packed,
            client_id,
            project_id,
            detail: None,
        }
    }

    /// 取出业务闭包设置的成功事件 detail。
    pub(super) fn take_detail(&mut self) -> Option<AuditDetail> {
        self.detail.take()
    }

    /// 迁移执行器与审计实现需要的原始连接；业务模块拿不到（`pub(super)`）。
    pub(super) fn conn(&self) -> &Connection {
        self.conn
    }

    /// 本事务的 HLC 时间戳。
    pub(crate) fn hlc(&self) -> Hlc {
        self.hlc
    }

    /// 打包成 `i64` 的 HLC，写入 `created_hlc` / `updated_hlc` 列（ADR-0027 第 2 条）。
    pub(crate) fn hlc_packed(&self) -> i64 {
        self.hlc_packed
    }

    /// 写入本事务的客户端 ID，写入 `created_by` / `updated_by` 列。
    pub(crate) fn client_id(&self) -> &str {
        self.client_id
    }

    /// 本库所属的项目 ID；全局库为 `None`。
    pub(crate) fn project_id(&self) -> Option<&str> {
        self.project_id
    }

    /// 设置成功事件的 `detail`（计数、ID、枚举、哈希）。没有设置时用 [`OpSpec`](super::OpSpec) 里的。
    pub(crate) fn set_detail(&mut self, detail: AuditDetail) {
        self.detail = Some(detail);
    }

    /// 在同一事务的成功事件里追加一个模块的安全细节。
    pub(crate) fn merge_detail(&mut self, detail: AuditDetail) {
        self.detail = Some(self.detail.take().unwrap_or_default().merge(detail));
    }

    /// 执行一条不返回行的语句，返回受影响的行数。不允许事务控制、PRAGMA 与 DDL。
    pub(crate) fn execute(&mut self, sql: &str, params: &[Param<'_>]) -> Result<usize, SqlError> {
        sql::execute(self.conn, sql, params, Guard::Write)
    }

    /// 零行或一行。
    pub(crate) fn query_opt<T>(
        &self,
        sql: &str,
        params: &[Param<'_>],
        map: impl FnOnce(&Row<'_>) -> Result<T, SqlError>,
    ) -> Result<Option<T>, SqlError> {
        sql::query_opt(self.conn, sql, params, Guard::Write, map)
    }

    /// 全部行。
    pub(crate) fn query_all<T>(
        &self,
        sql: &str,
        params: &[Param<'_>],
        map: impl FnMut(&Row<'_>) -> Result<T, SqlError>,
    ) -> Result<Vec<T>, SqlError> {
        sql::query_all(self.conn, sql, params, Guard::Write, map)
    }

    /// 本事务连接上的只读视图：能看到本事务尚未提交的写入。
    pub(crate) fn query_view(&self) -> Query<'_> {
        Query::on_writer(self.conn)
    }
}
