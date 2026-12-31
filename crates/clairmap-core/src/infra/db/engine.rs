//! 写通道：唯一开启、提交与回滚写事务的地方（ADR-0028 第 1–3 条）。
//!
//! 一个写事务的流程（[`Core::run_tx`]）：
//!
//! 1. `BEGIN IMMEDIATE` 取写锁；
//! 2. 从 `sys_hlc_state` 读已发出的最大 HLC 并入内存时钟，`tick` 取得本事务的 HLC；
//! 3. 执行业务闭包，闭包只拿到 [`Tx`]；
//! 4. 闭包成功：在同一事务里调用 [`Auditor`] 追加事件，再把 HLC 写回 `sys_hlc_state`，`COMMIT`；
//! 5. 闭包失败：回滚，另开事务记 `failure` 事件（错误自称被策略拒绝则记 `denied`），再把原错误交给调用方；
//! 6. 审计写入失败：整个事务回滚，操作失败（LOG-003）。
//!
//! 事务里发生 panic 时，[`TxGuard`] 在展开过程中回滚，互斥锁的中毒被忽略（连接已回到一致状态）。
//!
//! # 数据库忙
//!
//! `BEGIN IMMEDIATE` 等写锁、`COMMIT` 提交，等待超过 `busy_timeout` 仍被别的连接（多半在另一个进程里）占着时，
//! SQLite 返回 `SQLITE_BUSY`。写通道把这种失败统一映射为 [`DbError::Busy`]（与打开库、迁移前备份、检查点同一个变体），
//! 调用方据此区分“暂时的、稍后重试”与真正的数据库故障（[`Core::busy_aware`]）。

use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use clairmap_contracts::audit::{Outcome, Via};
use clairmap_contracts::common::Hlc;
use rusqlite::Connection;
use rusqlite::config::DbConfig;

use super::audit_api::{AuditDraft, Auditor, OpSpec};
use super::authorizer;
use super::detail::AuditDetail;
use super::error::{AuditError, DbError, OpError, SqlError, SqlErrorKind, WriteError};
use super::open::{self, DbKind};
use super::sql::Query;
use super::tx::Tx;
use crate::infra::hlc::{HlcClock, HlcError};

/// 写连接与它的时钟。
pub(super) struct Writer {
    pub(super) conn: Connection,
    pub(super) clock: HlcClock,
}

/// 写通道的全部状态：写连接、审计实现、身份信息。
///
/// 丢弃时在写连接上做一次尽力而为的检查点并截断 WAL（见 [`Drop`] 实现）。
pub(super) struct Core {
    pub(super) path: PathBuf,
    pub(super) kind: DbKind,
    pub(super) client_id: String,
    /// 系统事件（迁移、启动恢复）的入口。
    pub(super) via: Via,
    pub(super) auditor: Arc<dyn Auditor>,
    pub(super) backup_dir: Option<PathBuf>,
    /// 等待别的连接放手的最长时间（与连接上的 `busy_timeout` 相同）：检查点不受 SQLite 忙处理器照顾，
    /// 由 [`open::checkpoint_truncate_until`] 按它自己重试。
    pub(super) busy_timeout: Duration,
    /// 两个连接现在各留多少条编译好的语句。
    pub(super) statement_cache: std::sync::atomic::AtomicUsize,
    pub(super) writer: Mutex<Writer>,
    /// 关闭时不动库文件，见 [`Core::keep_files`]。
    pub(super) keep_files: std::sync::atomic::AtomicBool,
    /// 见 [`OpenOptions::existing`](super::OpenOptions::existing)。
    pub(super) existing: bool,
}

/// 事务提交时要追加的事件。
pub(super) struct EventPlan<'a> {
    pub(super) spec: &'a OpSpec,
    /// 业务闭包成功时事件的结果。
    pub(super) outcome: Outcome,
    /// 事件的 detail；业务闭包用 `Tx::set_detail` 设置的优先。
    pub(super) detail: Option<AuditDetail>,
    /// 业务闭包失败时失败事件 detail 的公共部分（如长操作的 `op_id`）。
    pub(super) failure_base: AuditDetail,
}

impl<'a> EventPlan<'a> {
    /// 普通写操作：成功时按 `spec` 记 `success`。
    pub(super) fn success(spec: &'a OpSpec) -> Self {
        Self {
            spec,
            outcome: Outcome::Success,
            detail: spec.detail.clone(),
            failure_base: AuditDetail::new(),
        }
    }
}

/// 一次事务尝试的失败。
enum TxFailure<E> {
    /// 业务闭包的错误，事务已回滚。
    Op(E),
    /// 追加审计事件失败，事务已回滚。
    Audit(AuditError),
    /// 数据库层失败。
    Db(DbError),
}

/// 事务守卫：没有显式提交或回滚就离开作用域（含 panic）时回滚。
struct TxGuard<'a> {
    conn: &'a Connection,
    open: bool,
}

impl<'a> TxGuard<'a> {
    fn begin_immediate(conn: &'a Connection) -> Result<Self, SqlError> {
        control(conn, "BEGIN IMMEDIATE")?;
        Ok(Self { conn, open: true })
    }

    fn begin_read(conn: &'a Connection) -> Result<Self, SqlError> {
        control(conn, "BEGIN")?;
        Ok(Self { conn, open: true })
    }

    /// 提交。失败时事务仍然打开，由 `Drop` 回滚。
    fn commit(mut self) -> Result<(), SqlError> {
        control(self.conn, "COMMIT")?;
        self.open = false;
        Ok(())
    }

    fn rollback(mut self) {
        let _ = control(self.conn, "ROLLBACK");
        self.open = false;
    }
}

impl Drop for TxGuard<'_> {
    fn drop(&mut self) {
        if self.open {
            let _ = control(self.conn, "ROLLBACK");
        }
    }
}

/// 事务控制语句：连接上的授权回调拒绝一切事务控制，只有数据库层自己在特权范围里执行。
fn control(conn: &Connection, sql: &str) -> Result<(), SqlError> {
    authorizer::internal(|| conn.execute_batch(sql)).map_err(|error| SqlError::on(conn, error))
}

/// 持有写锁（`BEGIN IMMEDIATE`，等待时间受 `busy_timeout` 限制）期间执行 `f`，随后回滚——期间没有写入，
/// 只用来在复制库文件时挡住其他写者与它们触发的检查点。`f` 里不得再开事务。
pub(super) fn while_holding_write_lock<R>(
    conn: &Connection,
    f: impl FnOnce() -> R,
) -> Result<R, SqlError> {
    let guard = TxGuard::begin_immediate(conn)?;
    let result = f();
    guard.rollback();
    Ok(result)
}

fn table_exists(conn: &Connection, name: &str) -> Result<bool, SqlError> {
    let mut statement =
        conn.prepare_cached("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1")?;
    Ok(statement.exists([name])?)
}

/// 取本事务的 HLC。`bootstrap` 为真时允许 `sys_hlc_state` 尚不存在（迁移的第一个事务）。
fn next_hlc(
    conn: &Connection,
    clock: &mut HlcClock,
    bootstrap: bool,
) -> Result<(Hlc, i64), DbError> {
    if !(bootstrap && !table_exists(conn, "sys_hlc_state")?) {
        let mut statement = conn
            .prepare_cached("SELECT last_hlc FROM sys_hlc_state WHERE name = 'main'")
            .map_err(SqlError::from)?;
        let persisted: i64 = statement
            .query_row([], |row| row.get(0))
            .map_err(SqlError::from)?;
        clock.load_persisted(persisted)?;
    }
    let hlc = clock.tick()?;
    let packed = hlc.pack().map_err(HlcError::from)?;
    Ok((hlc, packed))
}

/// 把已发出的最大 HLC 写回；只升不降。
fn persist_hlc(conn: &Connection, packed: i64, bootstrap: bool) -> Result<(), SqlError> {
    if bootstrap && !table_exists(conn, "sys_hlc_state")? {
        return Ok(());
    }
    let mut statement = conn.prepare_cached(
        "UPDATE sys_hlc_state SET last_hlc = ?1 WHERE name = 'main' AND last_hlc < ?1",
    )?;
    statement
        .execute([packed])
        .map_err(|error| SqlError::on(conn, error))?;
    Ok(())
}

/// 关闭时的检查点最多等多久：只是尽力而为，不能让进程退出被另一个连接拖住。
const CLOSE_CHECKPOINT_WAIT: Duration = Duration::from_millis(100);

impl Drop for Core {
    /// 关闭库时把 WAL 并入主库文件并截断（DB-01）。
    ///
    /// `Db` 先关读连接、后关写连接（字段顺序），写连接是最后一个连接时 SQLite 本来也会检查点并删除 `-wal`；
    /// 这里显式做一次，别的连接还开着时也尽量截断。这样 `-wal` 里不会留下已删除内容的旧页，
    /// 只复制主库文件也得到完整的库。失败（有别的连接占用）不是错误：不 panic，不报告，也不含任何内容。
    fn drop(&mut self) {
        if self.keep_files.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let writer = self
            .writer
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        let _ = writer.conn.busy_timeout(CLOSE_CHECKPOINT_WAIT);
        let _ = open::checkpoint_truncate(&writer.conn);
    }
}

/// 有效期间，这个连接上的语句编译一次就重复用，不因为换了绑定值重新编译。
/// 缺省时 SQLite 会按绑定值挑计划，同一句跑成千上万遍时，时间大半花在重新编译上。
pub(super) struct RepeatingStatements<'c> {
    conn: &'c Connection,
    cache: usize,
}

/// `rusqlite` 缺省留多少条编译好的语句。
pub(super) const DEFAULT_STATEMENT_CACHE: usize = 16;

impl<'c> RepeatingStatements<'c> {
    /// `cache` 是用完要还原的语句缓存条数。
    pub(super) fn on(conn: &'c Connection, cache: usize) -> Self {
        // 先前按绑定值编译过的语句会一直带着“换了值要重编”的标记，留着就等于没开。
        conn.flush_prepared_statement_cache();
        conn.set_prepared_statement_cache_capacity(cache.max(96));
        let _ = conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG, true);
        Self { conn, cache }
    }
}

impl Drop for RepeatingStatements<'_> {
    fn drop(&mut self) {
        let _ = self
            .conn
            .set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG, false);
        self.conn.set_prepared_statement_cache_capacity(self.cache);
    }
}

impl Core {
    pub(super) fn statement_cache(&self) -> usize {
        self.statement_cache
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// 打开一个已有的库，在确认升级做得成之前，主库文件与日志都原样留着：升不成时旧版程序照样能用。
    /// 最后一个连接关闭时 SQLite 自己也会把日志并进主库，所以要在连接上关掉。确认之后再放开。
    pub(super) fn keep_files(&self, keep: bool) -> Result<(), DbError> {
        self.lock_writer()
            .conn
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, keep)
            .map_err(SqlError::from)?;
        self.keep_files
            .store(keep, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    pub(super) fn lock_writer(&self) -> MutexGuard<'_, Writer> {
        self.writer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 把写路径与读路径上 SQLite 的“忙”（等待超过 `busy_timeout`）统一成 [`DbError::Busy`]；其他错误原样返回。
    pub(super) fn busy_aware(&self, err: DbError) -> DbError {
        match err {
            DbError::Sql(sql) if sql.kind() == SqlErrorKind::Busy => DbError::Busy {
                path: self.path.clone(),
            },
            other => other,
        }
    }

    /// SQL 层的失败转成 [`DbError`]，“忙”映射为 [`DbError::Busy`]。
    pub(super) fn db_error(&self, err: SqlError) -> DbError {
        self.busy_aware(DbError::Sql(err))
    }

    /// 在 `tx` 所在的事务里追加一条审计事件。业务闭包之外的收尾与启动恢复用它自己组装事件；
    /// 失败时调用方让整个事务回滚（LOG-003）。
    pub(super) fn append_event(
        &self,
        tx: &mut Tx<'_>,
        spec: &OpSpec,
        outcome: Outcome,
        detail: Option<AuditDetail>,
    ) -> Result<(), AuditError> {
        let draft = AuditDraft {
            action: spec.action,
            via: spec.via,
            outcome,
            target: spec.target.as_deref(),
            detail,
            client_id: &self.client_id,
            project_id: self.kind.project_id(),
        };
        self.auditor.append(tx, draft)
    }

    /// 在写连接上做只读检查（迁移前读取已应用的版本等）。
    pub(super) fn inspect<R>(
        &self,
        f: impl FnOnce(&Query<'_>) -> Result<R, SqlError>,
    ) -> Result<R, DbError> {
        let guard = self.lock_writer();
        f(&Query::on_writer(&guard.conn)).map_err(|err| self.db_error(err))
    }

    /// 同 [`Core::inspect`]，但几条查询在同一个快照里：别的进程正在迁移时，版本记录与表结构不会一前一后。
    pub(super) fn inspect_snapshot<R>(
        &self,
        f: impl FnOnce(&Query<'_>) -> Result<R, SqlError>,
    ) -> Result<R, DbError> {
        let guard = self.lock_writer();
        let snapshot = TxGuard::begin_read(&guard.conn).map_err(|err| self.db_error(err))?;
        let result = f(&Query::on_writer(&guard.conn));
        snapshot.rollback();
        result.map_err(|err| self.db_error(err))
    }

    /// 执行一个写事务；失败且带事件计划时另开事务记失败事件。
    ///
    /// 不要在 `f` 里再次进入同一个 `Db` 的写入口（会死锁）；闭包拿不到 `Db`，正常使用不会遇到。
    pub(super) fn run_tx<R, E: OpError>(
        &self,
        plan: Option<&EventPlan<'_>>,
        bootstrap: bool,
        f: impl FnOnce(&mut Tx<'_>) -> Result<R, E>,
    ) -> Result<R, WriteError<E>> {
        super::note_database_access();
        let mut guard = self.lock_writer();
        let writer = &mut *guard;
        match self.tx_once(writer, plan, bootstrap, f) {
            Ok(value) => Ok(value),
            Err(TxFailure::Audit(err)) => Err(WriteError::Audit(err)),
            Err(TxFailure::Db(err)) => Err(WriteError::Db(err)),
            Err(TxFailure::Op(op)) => {
                let Some(plan) = plan else {
                    return Err(WriteError::Op(op));
                };
                // 业务写入已回滚；另开事务记失败事件。
                let failure_detail = plan
                    .failure_base
                    .clone()
                    .label("error_class", op.error_class());
                let failure = EventPlan {
                    spec: plan.spec,
                    outcome: op.outcome(),
                    detail: Some(failure_detail),
                    failure_base: AuditDetail::new(),
                };
                match self.tx_once(
                    writer,
                    Some(&failure),
                    false,
                    |_tx| Ok::<(), Infallible>(()),
                ) {
                    Ok(()) => Err(WriteError::Op(op)),
                    Err(TxFailure::Audit(audit)) => Err(WriteError::OpAndAudit { op, audit }),
                    Err(TxFailure::Db(_)) => Err(WriteError::OpAndAudit {
                        op,
                        audit: AuditError::Unavailable("记录失败事件时数据库出错"),
                    }),
                    Err(TxFailure::Op(never)) => match never {},
                }
            }
        }
    }

    fn tx_once<R, E>(
        &self,
        writer: &mut Writer,
        plan: Option<&EventPlan<'_>>,
        bootstrap: bool,
        f: impl FnOnce(&mut Tx<'_>) -> Result<R, E>,
    ) -> Result<R, TxFailure<E>> {
        let Writer { conn, clock } = writer;
        let conn: &Connection = conn;
        let guard =
            TxGuard::begin_immediate(conn).map_err(|err| TxFailure::Db(self.db_error(err)))?;
        let (hlc, packed) =
            next_hlc(conn, clock, bootstrap).map_err(|err| TxFailure::Db(self.busy_aware(err)))?;

        let mut tx = Tx::new(conn, hlc, packed, &self.client_id, self.kind.project_id());
        let value = match f(&mut tx) {
            Ok(value) => value,
            Err(err) => {
                drop(tx);
                guard.rollback();
                return Err(TxFailure::Op(err));
            }
        };

        if let Some(plan) = plan {
            let detail = tx.take_detail().or_else(|| plan.detail.clone());
            if let Err(err) = self.append_event(&mut tx, plan.spec, plan.outcome, detail) {
                drop(tx);
                guard.rollback();
                return Err(TxFailure::Audit(err));
            }
        }
        drop(tx);

        persist_hlc(conn, packed, bootstrap).map_err(|err| TxFailure::Db(self.db_error(err)))?;
        guard
            .commit()
            .map_err(|err| TxFailure::Db(self.db_error(err)))?;
        Ok(value)
    }

    /// 在读连接上执行只读查询：整个闭包在同一个读事务里，看到的是同一个快照。
    pub(super) fn read_snapshot<R>(
        conn: &Connection,
        f: impl FnOnce(&Query<'_>) -> Result<R, SqlError>,
    ) -> Result<R, SqlError> {
        let guard = TxGuard::begin_read(conn)?;
        super::note_database_access();
        let result = f(&Query::read_only(conn));
        guard.rollback();
        result
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::StatementStatus;

    use super::*;

    /// 先前按绑定值编译过的语句，进来以后也不再因为换了绑定值重新编译；用完还原。
    #[test]
    fn grf_005_repeating_statements_do_not_reprepare_warm_ones() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE t(a INTEGER, b INTEGER);
             CREATE INDEX t_big ON t(b) WHERE a > 5;
             INSERT INTO t VALUES (1, 1), (9, 9);",
        )
        .unwrap();
        let run = |from: i64| {
            let mut statement = conn
                .prepare_cached("SELECT count(*) FROM t WHERE a > ?1 AND b > 0")
                .unwrap();
            for value in from..from + 10 {
                let _: i64 = statement.query_row([value], |row| row.get(0)).unwrap();
            }
            statement.reset_status(StatementStatus::RePrepare)
        };
        assert!(run(0) > 0, "缺省时换了绑定值要重新编译");
        {
            let _repeating = RepeatingStatements::on(&conn, DEFAULT_STATEMENT_CACHE);
            run(20);
            assert_eq!(run(30), 0);
        }
        assert!(run(40) > 0, "用完还原");
    }
}
