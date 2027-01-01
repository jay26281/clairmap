//! 数据库：SQLCipher 连接、唯一写入口、各模块的迁移版本管理（SEC-005、ARC-005、ARC-009、LOG-003；ADR-0027、ADR-0028、ADR-0029）。
//!
//! # 结构
//!
//! - [`Db`]：一个库文件（`global.db` 或某个 `project.db`）的句柄，持有一个写连接和一个只读连接。
//! - 写：只有 [`Db::write`]（单事务操作）与 [`Db::begin_op`]（长操作）。业务闭包拿到 [`Tx`]，
//!   `Tx` 没有公开构造、没有提交与回滚；业务写入与审计事件在同一个事务里提交，审计失败即操作失败（LOG-003）。
//! - 读：[`Db::read`]，闭包拿到 [`Query`]，连接是 `query_only` 且以只读方式打开。
//! - 审计由 [`Auditor`] 实现提供，`Db::open` 必须传入，没有默认值、没有空实现。实现在 `modules::audit`。
//! - 迁移：[`ModuleMigrations`] 描述一个模块在这个库文件里的表与迁移步骤；`sys` 模块（迁移记录、HLC 状态、库元信息、
//!   未收尾操作）由本层自己提供，`Db::open` 自动加入。基础设施的任务队列表（`job` 模块，[`JOB`]，L 类）与 `sys` 并列，
//!   由项目库的模块聚合带上；读写接口在 `infra::jobs`。
//! - 长操作：[`Db::begin_op`] 之外，[`OpSpec::exclusive`] 让同一动作、同一对象同时只有一个存活的长操作（`DbError::OpConflict`），
//!   [`Db::live_op_targets`] 列出存活的对象，[`project_has_live_ops`] 在不打开加密库的情况下探测库文件旁有没有存活的长操作；
//!   “存活”以操作锁文件是否仍被持有为准（`ops.rs`）。
//! - 表类别登记与结构检查：[`TableSpec`]、[`lint_schema`]。
//! - 语句把关两道：文本检查（`sql.rs`）与连接上的授权回调（`authorizer.rs`）；后者由 SQLite 在编译时按解析后的动作授权，
//!   写连接只放行查询与 `INSERT` / `UPDATE` / `DELETE`，读连接只放行查询与白名单内的只读 `PRAGMA`。
//! - 关闭：读连接先关、写连接后关，写连接关闭时检查点并截断 WAL；删除敏感数据之后用 [`Db::checkpoint_truncate`]
//!   立即清掉 WAL 里的旧页。
//!
//! 适配层不得依赖本模块（PLT-001）；`rusqlite` 的类型不出这个目录，业务模块只见到本层的 [`Param`]、[`Row`]、[`Query`]、[`Tx`]。
//! 存储格式见 docs/specs/storage.md，审计链格式见 docs/specs/log-events.md。

mod audit_api;
mod authorizer;
mod backups;
mod detail;
mod engine;
mod error;
mod inspect;
#[cfg(test)]
pub(crate) mod live;
mod meta;
mod migrate;
mod open;
mod ops;
mod registry;
mod sql;
mod time;
mod tx;
mod upgrade_lock;

pub(crate) use upgrade_lock::OpenWaitScope;

#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use rusqlite::Connection;

#[allow(unused_imports)]
pub(crate) use audit_api::{AuditDraft, Auditor, OpSpec};
#[cfg(test)]
pub(crate) use authorizer::compiled_queries;
#[allow(unused_imports)]
pub(crate) use backups::remove_migration_backups;
#[allow(unused_imports)]
pub(crate) use detail::{
    AuditDetail, DetailError, MAX_SAFE_INTEGER, check_target, enum_text, is_safe_token, parse_enum,
};
#[cfg(test)]
pub(crate) use error::failures_for_tests;
#[allow(unused_imports)]
pub(crate) use error::{
    AuditError, DbError, DbWarning, DbWarningKind, MigrationError, OpError, SqlError, SqlErrorKind,
    WriteError,
};
#[allow(unused_imports)]
pub(crate) use inspect::{MigrationStatus, ModuleVersion, ReadOnlyDb, ScanDeadline};
#[allow(unused_imports)]
pub(crate) use meta::{meta_any, meta_get, meta_get_each, meta_scan, meta_set};
#[allow(unused_imports)]
pub(crate) use migrate::{JOB, Migration, ModuleMigrations, SYS};
#[allow(unused_imports)]
pub(crate) use open::{DbKind, OpenOptions};
#[allow(unused_imports)]
pub(crate) use ops::{
    GraphReservation, IndexReservation, LiveTargets, OpHandle, project_has_live_ops,
};
#[allow(unused_imports)]
pub(crate) use registry::{META_COLUMNS, TableClass, TableSpec, lint_schema};
#[allow(unused_imports)]
pub(crate) use sql::{Param, Query, ReadBudget, Row};
#[cfg(test)]
pub(crate) use tests::migration_backup::{PausePoint, pause_at};
#[allow(unused_imports)]
pub(crate) use time::{now_unix_ms, rfc3339_utc_ms};
#[allow(unused_imports)]
pub(crate) use tx::Tx;

use self::engine::{Core, Writer};
use crate::infra::hlc::HlcClock;

/// 小写十六进制。
pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

/// 一个已打开、已迁移、已做完启动恢复的库。线程安全：写入串行，读取串行，读写互不阻塞（WAL）。
///
/// 字段的声明顺序就是关闭顺序，不要调整：读连接必须先于写连接关闭。读连接还开着时，写连接拿不到独占锁，
/// 关闭时不会检查点，`-wal` 与 `-shm` 原样留在磁盘上（DB-01）；写连接是最后一个连接时才会检查点并删除 `-wal`
/// （`Core` 的 `Drop` 还会显式截断一次）。
pub(crate) struct Db {
    reader: Mutex<Connection>,
    core: Core,
    warnings: Vec<DbWarning>,
    migrations_applied: Vec<migrate::AppliedMigration>,
    /// 测试：同时打开着的项目库计数（`live.rs`），在两个连接都关闭之后才减去。
    #[cfg(test)]
    _live: live::LiveHandle,
}

impl std::fmt::Debug for Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Db")
            .field("path", &self.core.path)
            .field("kind", &self.core.kind)
            .finish_non_exhaustive()
    }
}

impl Db {
    /// 打开（不存在则新建）并迁移一个加密库。
    ///
    /// - `key`：32 字节的 SQLCipher raw key（全局库密钥 `HKDF(MK, "clairmap/v1/global-db")`，项目库密钥 `HKDF(DEK, "clairmap/v1/project-db")`）。
    /// - `auditor`：审计实现，必须提供。
    /// - `migrations`：本库文件里各业务模块的迁移（不含 `sys`，它自动加入）。顺序即执行顺序，审计模块应排在最前。
    ///
    /// 步骤：固定的打开序列（见 `open`）→ 校验库的身份 → 迁移 → 打开只读连接 → 启动恢复。
    /// 任何一步失败都拒绝打开；密钥错误与文件损坏返回同一个 [`DbError::Integrity`]。
    pub(crate) fn open(
        path: &Path,
        key: &[u8; 32],
        opts: OpenOptions,
        auditor: Arc<dyn Auditor>,
        migrations: &[&ModuleMigrations],
    ) -> Result<Db, DbError> {
        validate_options(&opts)?;
        open::choose_memory_protection(path, &opts.kind);
        // 打开空文件就会写进文件头，所以要在打开之前看。没有权限看的不算空，留给打开那一步报。
        let empty = match std::fs::metadata(path) {
            // 文件夹的长度也可能是 0。
            Ok(meta) => meta.is_file() && meta.len() == 0,
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
        };
        if opts.existing && empty {
            return Err(MigrationError::Empty.into());
        }
        // 测试：从写连接打开的那一刻起计数（迁移与启动恢复期间也算开着），打开失败时随之减去。
        #[cfg(test)]
        let live = live::LiveHandle::enter(&opts.kind);
        let wait = upgrade_lock::OpenWait::new(opts.busy_timeout);
        let open_writer = |timeout, existing, exclusive| {
            let conn =
                open::open_writer(path, key, opts.secure_delete, timeout, existing, exclusive)?;
            if timeout != opts.busy_timeout {
                conn.busy_timeout(opts.busy_timeout)
                    .map_err(SqlError::from)?;
            }
            Ok::<_, DbError>(conn)
        };
        let initial =
            |timeout| open_writer(timeout, opts.search_maintenance || opts.existing, false);
        let search_fence = migrations.iter().any(|module| module.module == "sch");
        let writer_conn = if search_fence {
            wait.open_initial(path, opts.busy_timeout, initial)?
        } else {
            initial(opts.busy_timeout)?
        };
        #[cfg(test)]
        let clock = match opts.wall_clock {
            Some(wall) => HlcClock::new(open::BoxedClock(wall)),
            None => HlcClock::system(),
        };
        #[cfg(not(test))]
        let clock = HlcClock::system();
        let mut core = Core {
            path: path.to_path_buf(),
            kind: opts.kind,
            client_id: opts.client_id,
            via: opts.via,
            auditor,
            backup_dir: opts.backup_dir,
            busy_timeout: opts.busy_timeout,
            statement_cache: engine::DEFAULT_STATEMENT_CACHE.into(),
            keep_files: false.into(),
            existing: opts.existing,
            writer: Mutex::new(Writer {
                conn: writer_conn,
                clock,
            }),
        };

        core.keep_files(true)?;

        // 仍打开的旧程序不认检索标脏义务，由 SQLite 的主文件独占锁挡住。
        let migrations_applied = if search_fence && core.inspect(migrate::needs_search_fence)? {
            let set_connection = |core: &mut Core, conn| {
                core.writer
                    .get_mut()
                    .unwrap_or_else(PoisonError::into_inner)
                    .conn = conn;
            };
            let close_connection = |core: &mut Core| -> Result<(), SqlError> {
                // 替位连接从不接触库文件或业务数据。
                set_connection(core, rusqlite::Connection::open_in_memory()?);
                Ok(())
            };
            let open_existing =
                |exclusive| open_writer(wait.remaining(opts.busy_timeout), true, exclusive);
            close_connection(&mut core)?;
            let _upgrade = wait.lock_search_fence(path)?;
            #[cfg(test)]
            tests::migration_backup::pause_at(
                tests::migration_backup::PausePoint::SearchFenceAcquired,
            );
            // 等锁期间另一个打开者可能已经升级。读完版本即关闭读连接，免得自己挡住独占锁。
            let reader = open::open_reader(path, key, wait.remaining(opts.busy_timeout))?;
            let exclusive = Core::read_snapshot(&reader, migrate::needs_search_fence)
                .map_err(|error| core.db_error(error))?;
            drop(reader);
            set_connection(&mut core, open_existing(exclusive)?);
            core.keep_files(true)?;
            #[cfg(test)]
            if exclusive {
                tests::migration_backup::pause_at(
                    tests::migration_backup::PausePoint::SearchFenceExclusive,
                );
            }
            let applied = migrate::run(&core, migrations)?;
            if exclusive {
                close_connection(&mut core)?;
                set_connection(&mut core, open_existing(false)?);
            }
            applied
        } else {
            migrate::run(&core, migrations)?
        };
        core.keep_files(false)?;
        let ready = {
            let guard = core.lock_writer();
            core.auditor.ready(&Query::on_writer(&guard.conn))?
        };
        if !ready {
            return Err(MigrationError::AuditNotInitialized.into());
        }

        let reader = open::open_reader(path, key, opts.busy_timeout)?;
        let mut db = Db {
            reader: Mutex::new(reader),
            core,
            warnings: Vec::new(),
            migrations_applied,
            #[cfg(test)]
            _live: live,
        };
        db.warnings = db.recover_open_ops(opts.search_maintenance)?.warnings;
        Ok(db)
    }

    /// 只报告本次打开实际提交的步骤，其他连接先完成的迁移不重复报回执。
    pub(crate) fn applied_migration(&self, module: &str, version: u32) -> bool {
        self.migrations_applied.contains(&(module, version))
    }

    /// 本次打开升级了一个原来就有的库；新建的库从头建表，不算。
    pub(crate) fn upgraded(&self) -> bool {
        !self.migrations_applied.is_empty() && !self.applied_migration(SYS.module, 1)
    }

    /// 这次升级之前的那份完整备份，退回旧版程序用它。备份目录里可能还有别的版本留下的，不能只取最新的一份。
    pub(crate) fn rollback_backup(&self, modules: &[&ModuleMigrations]) -> Option<PathBuf> {
        let start = self
            .read(
                |view| match migrate::rollback_version(view, modules).ok().flatten() {
                    Some(start) => Ok(start),
                    // 起点没有记录（旧版程序不记），按这次动手之前的版本找。
                    None => migrate::version_before(view, &self.migrations_applied),
                },
            )
            .ok()?;
        let backups = backups::list_migration_backups(self.path(), || None);
        let complete = || backups.iter().filter(|backup| !backup.partial);
        complete()
            .find(|backup| backup.version.as_deref() == Some(start.as_str()))
            // 上次升级断在半路、这次接着做完的：最初那份就是最新的完整备份。
            .or_else(|| complete().next())
            .map(|backup| backup.path.clone())
    }

    /// 唯一的单事务写入口：业务写入与审计事件在同一个事务里提交，或一起回滚（ADR-0028 第 2 条）。
    ///
    /// 闭包成功：事件按 `spec` 记 `success`，`detail` 取闭包用 [`Tx::set_detail`] 设置的，没有则取 `spec.detail`。
    /// 闭包失败：业务写入回滚，另开事务记 `failure`（错误的 [`OpError::outcome`] 为 `denied` 则记 `denied`），原错误经 [`WriteError::Op`] 返回。
    /// 审计写入失败：整个事务回滚，返回 [`WriteError::Audit`]。
    pub(crate) fn write<R, E: OpError>(
        &self,
        spec: OpSpec,
        f: impl FnOnce(&mut Tx<'_>) -> Result<R, E>,
    ) -> Result<R, WriteError<E>> {
        let plan = engine::EventPlan::success(&spec);
        self.core.run_tx(Some(&plan), false, f)
    }

    /// 同 [`Db::write`]，但事件记为 `failure`：业务写入照常提交，审计事件的结果是失败。
    ///
    /// 用于“收拾一个失败操作留下的残局”：例如启动恢复回滚中断的项目创建，删除半成品的注册表行（业务写入），
    /// 同时记一条该创建动作的 `failure` 事件，两者在同一个事务里，不会出现“行删了但没记”或“记了但行还在”。
    /// 闭包自己返回错误时与 [`Db::write`] 一样：回滚，另开事务按错误自称的结果记账。
    pub(crate) fn write_recording_failure<R, E: OpError>(
        &self,
        spec: OpSpec,
        f: impl FnOnce(&mut Tx<'_>) -> Result<R, E>,
    ) -> Result<R, WriteError<E>> {
        let mut plan = engine::EventPlan::success(&spec);
        plan.outcome = clairmap_contracts::audit::Outcome::Failure;
        self.core.run_tx(Some(&plan), false, f)
    }

    /// 追加已有结果的事件。只记录审计，不接受业务写入闭包。
    pub(crate) fn record_event(
        &self,
        spec: OpSpec,
        outcome: clairmap_contracts::audit::Outcome,
    ) -> Result<(), DbError> {
        let mut plan = engine::EventPlan::success(&spec);
        plan.outcome = outcome;
        self.core
            .run_tx(Some(&plan), false, |_| {
                Ok::<(), std::convert::Infallible>(())
            })
            .map_err(DbError::from)
    }

    /// 幂等补记：在一个写事务里先用 `recorded` 判断这条事件是否已经在链上，已在就什么也不写、返回 `false`；
    /// 不在就按 `spec` 追加一条 `success` 事件、返回 `true`。判断在写锁内进行，两个进程同时补记也只有一条。
    ///
    /// 用于“效果已经发生、只差补记”的事件（`key import` 的延后补记，SEC-014、ADR-0033 第 5 节第 5 条）。
    /// 没有业务写入，`recorded` 只能读；这不是跳过审计的路径：结束时链上一定有这条事件（LOG-003）。
    /// `recorded` 出错时什么也不写，原样返回 [`WriteError::Op`]；审计写入失败返回 [`WriteError::Audit`]。
    pub(crate) fn append_once(
        &self,
        spec: OpSpec,
        recorded: impl FnOnce(&Query<'_>) -> Result<bool, SqlError>,
    ) -> Result<bool, WriteError<SqlError>> {
        /// 闭包里的两种失败：查重的 SQL 错误、追加事件的审计错误。
        enum Once {
            Sql(SqlError),
            Audit(AuditError),
        }
        impl OpError for Once {
            fn error_class(&self) -> &'static str {
                match self {
                    Self::Sql(error) => error.error_class(),
                    Self::Audit(error) => error.error_class(),
                }
            }
        }
        let result = self.core.run_tx(None, false, |tx| {
            if recorded(&tx.query_view()).map_err(Once::Sql)? {
                return Ok(false);
            }
            self.core
                .append_event(
                    tx,
                    &spec,
                    clairmap_contracts::audit::Outcome::Success,
                    spec.detail.clone(),
                )
                .map_err(Once::Audit)?;
            Ok(true)
        });
        match result {
            Ok(appended) => Ok(appended),
            Err(WriteError::Op(Once::Sql(error))) => Err(WriteError::Op(error)),
            Err(WriteError::Op(Once::Audit(error))) => Err(WriteError::Audit(error)),
            Err(WriteError::OpAndAudit { audit, .. } | WriteError::Audit(audit)) => {
                Err(WriteError::Audit(audit))
            }
            Err(WriteError::Db(error)) => Err(WriteError::Db(error)),
        }
    }

    /// 只读查询：连接以只读方式打开且 `query_only = ON`，整个闭包在同一个快照里。
    pub(crate) fn read<R>(
        &self,
        f: impl FnOnce(&Query<'_>) -> Result<R, SqlError>,
    ) -> Result<R, DbError> {
        let conn = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
        Core::read_snapshot(&conn, f).map_err(|err| self.core.db_error(err))
    }

    /// 同 [`Db::read`]，供一次要把同几句 SQL 跑成千上万遍的读取用：期间语句编译一次就重复用，
    /// 不因为换了绑定值重新编译。只作用于本读连接，读完还原。
    pub(crate) fn read_repeating<R>(
        &self,
        f: impl FnOnce(&Query<'_>) -> Result<R, SqlError>,
    ) -> Result<R, DbError> {
        let conn = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
        let _repeating = engine::RepeatingStatements::on(&conn, self.core.statement_cache());
        Core::read_snapshot(&conn, f).map_err(|err| self.core.db_error(err))
    }

    /// 批量操作可给一轮反复执行的语句留出足够位置。归还语句到缓存时，rusqlite 会清空绑定值。
    pub(crate) fn set_statement_cache_capacity(&self, capacity: usize) {
        self.core
            .statement_cache
            .store(capacity, std::sync::atomic::Ordering::Relaxed);
        self.core
            .lock_writer()
            .conn
            .set_prepared_statement_cache_capacity(capacity);
        self.reader
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_prepared_statement_cache_capacity(capacity);
    }

    /// 批量读取可保留更多库页，减少重复读入。大小仅作用于本读连接。
    pub(crate) fn set_reader_page_cache_kib(&self, kib: u32) {
        let conn = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = authorizer::internal(|| conn.pragma_update(None, "cache_size", -i64::from(kib)));
    }

    /// 批量更新可在提交前保留更多加密库页，减少中途反复写回。大小仅作用于本连接。
    pub(crate) fn set_writer_page_cache_kib(&self, kib: u32) {
        let writer = self.core.lock_writer();
        let _ = authorizer::internal(|| {
            writer
                .conn
                .pragma_update(None, "cache_size", -i64::from(kib))
        });
    }

    /// 把 WAL 并入主库文件并截断 `-wal` 文件。
    ///
    /// 用在删除敏感数据（销毁项目等）的事务提交之后：删除前的旧页还留在 WAL 的旧帧里，`secure_delete` 只清零当前页，
    /// 不处理 WAL 历史；截断之后旧帧才真正从磁盘上消失，只复制主库文件也得到完整的库。
    ///
    /// 返回 `Ok(())` 表示已截断；[`DbError::Busy`] 表示别的连接（另一个进程里的读事务等）占着，重试到 `busy_timeout`
    /// 仍没做完，旧帧可能还在 WAL 里，调用方决定提示用户稍后重试或再调用一次。关闭库时也会尽力做同样的检查点。
    pub(crate) fn checkpoint_truncate(&self) -> Result<(), DbError> {
        let guard = self.core.lock_writer();
        let deadline = Instant::now() + self.core.busy_timeout;
        match open::checkpoint_truncate_until(&guard.conn, deadline) {
            Ok(done) if done.is_complete() => Ok(()),
            Ok(_) => Err(DbError::Busy {
                path: self.core.path.clone(),
            }),
            Err(err) => Err(match SqlError::from(err) {
                busy if busy.kind() == SqlErrorKind::Busy => DbError::Busy {
                    path: self.core.path.clone(),
                },
                other => DbError::Sql(other),
            }),
        }
    }

    /// 打开时遇到的、不影响使用的问题（例如读不了的操作锁文件）；没有问题时为空。调用方可以向用户报告。
    // 只有测试读；命令层与 doctor 把打开时的警告报告给用户时使用（切片 11）
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn warnings(&self) -> &[DbWarning] {
        &self.warnings
    }

    /// 库文件路径。
    pub(crate) fn path(&self) -> &Path {
        &self.core.path
    }

    /// 库的类别。
    // 只有测试使用
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn kind(&self) -> &DbKind {
        &self.core.kind
    }

    /// 审计链的作用域文本：`global` 或 `project:<项目 ID>`。检查点的签名消息里用它（LOG-002）。
    pub(crate) fn scope(&self) -> String {
        self.core.kind.scope()
    }

    /// 测试：在写连接上直接执行 SQL，不经审计、不开事务。用来模拟“攻击者”删触发器、改行（LOG-002 的篡改检测测试）。
    #[cfg(test)]
    pub(crate) fn tamper_for_tests(&self, sql: &str) -> Result<(), SqlError> {
        let guard = self.core.lock_writer();
        authorizer::internal(|| guard.conn.execute_batch(sql))?;
        Ok(())
    }

    /// 测试：把版本记录改成比程序新。
    #[cfg(test)]
    pub(crate) fn pretend_newer_for_tests(&self) {
        self.tamper_for_tests(
            "UPDATE sys_migration SET version=99 WHERE module='aud'
             AND version=(SELECT max(version) FROM sys_migration WHERE module='aud')",
        )
        .unwrap();
    }

    /// 测试：把第一条版本记录的校验和改得对不上。
    #[cfg(test)]
    pub(crate) fn break_version_record_for_tests(&self) {
        self.tamper_for_tests(
            "UPDATE sys_migration SET checksum=printf('%064d', 0) WHERE module='aud' AND version=1",
        )
        .unwrap();
    }

    /// 测试：在读连接上绕过授权回调执行 SQL，验证只读连接自己（`READ_ONLY` 与 `query_only`）也拒绝写入。
    #[cfg(test)]
    pub(crate) fn reader_raw_execute_for_tests(&self, sql: &str) -> Result<usize, SqlError> {
        let conn = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(authorizer::internal(|| conn.execute(sql, []))?)
    }

    /// 测试：在写连接上执行 SQL，只经连接上的授权回调把关（绕过文本守卫），用来验证授权回调自己挡得住
    /// 文本守卫可能漏掉的写法（多语句、前导分号等）。不开事务、不记审计：只用于应当被拒绝的语句。
    #[cfg(test)]
    pub(crate) fn writer_authorized_for_tests(&self, sql: &str) -> Result<(), SqlError> {
        let guard = self.core.lock_writer();
        guard.conn.execute_batch(sql)?;
        Ok(())
    }

    /// 测试：在读连接上执行 SQL，只经授权回调把关（绕过文本守卫）。
    #[cfg(test)]
    pub(crate) fn reader_authorized_for_tests(&self, sql: &str) -> Result<(), SqlError> {
        let conn = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
        conn.execute_batch(sql)?;
        Ok(())
    }

    /// 测试：把 WAL 并入主文件。
    #[cfg(test)]
    pub(crate) fn checkpoint_for_tests(&self) {
        let guard = self.core.lock_writer();
        let _ = open::pragma_rows(&guard.conn, "PRAGMA wal_checkpoint(TRUNCATE)");
    }

    /// 测试：读取写连接上某个 PRAGMA 的值（`temp_store`、`journal_mode`、`secure_delete` 等）。
    #[cfg(test)]
    pub(crate) fn writer_pragma_for_tests(&self, name: &str) -> String {
        let guard = self.core.lock_writer();
        open::pragma_rows(&guard.conn, &format!("PRAGMA {name}"))
            .ok()
            .and_then(|rows| rows.into_iter().next())
            .unwrap_or_default()
    }

    /// 测试：读取读连接上某个 PRAGMA 的值。
    #[cfg(test)]
    pub(crate) fn reader_pragma_for_tests(&self, name: &str) -> String {
        let conn = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
        open::pragma_rows(&conn, &format!("PRAGMA {name}"))
            .ok()
            .and_then(|rows| rows.into_iter().next())
            .unwrap_or_default()
    }
}

impl SqlError {
    /// 基础设施在事务里生成记录 ID 时系统随机数不可用（`infra::jobs`）。归为被拒绝的用法，文字写死。
    pub(crate) fn id_unavailable() -> Self {
        Self::misuse("系统随机数不可用，无法生成记录 ID")
    }
}

fn validate_options(opts: &OpenOptions) -> Result<(), DbError> {
    if !is_safe_token(&opts.client_id) {
        return Err(DbError::InvalidOptions("客户端 ID 不是合规的 ID"));
    }
    if let DbKind::Project { project_id } = &opts.kind
        && !is_safe_token(project_id)
    {
        return Err(DbError::InvalidOptions("项目 ID 不是合规的 ID"));
    }
    Ok(())
}

/// 备份目录的默认位置：库文件所在目录下的 `backups`。
pub(crate) fn default_backup_dir(db_path: &Path) -> PathBuf {
    db_path
        .parent()
        .map_or_else(|| PathBuf::from("backups"), |parent| parent.join("backups"))
}

#[cfg(test)]
pub(crate) use open::REAL_CHOICE_VAR;
pub(crate) use open::{
    memory_protection_active, memory_protection_fell_back, memory_protection_requested,
    prepare_memory_protection, probe_memory_protection,
};

thread_local! {
    static DATABASE_ACCESSED: Cell<Option<bool>> = const { Cell::new(None) };
}

/// 把数据库访问归到本次调用。此前的调用或别的线程用过库，不算本次用过。
pub(crate) fn capture_database_access<R>(run: impl FnOnce() -> R) -> (R, bool) {
    struct Restore<'a>(&'a Cell<Option<bool>>, Option<bool>);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            self.0
                .set(self.1.map(|outer| outer || self.0.get() == Some(true)));
        }
    }
    DATABASE_ACCESSED.with(|accessed| {
        let _restore = Restore(accessed, accessed.replace(Some(false)));
        let result = run();
        (result, accessed.get() == Some(true))
    })
}

fn note_database_access() {
    if memory_protection_fell_back() {
        DATABASE_ACCESSED.with(|accessed| {
            if accessed.get().is_some() {
                accessed.set(Some(true));
            }
        });
    }
}

/// 在现有快照核对某一步迁移，既不运行迁移，也不要求连接支持检查类 PRAGMA。
pub(crate) fn has_migration(
    view: &Query<'_>,
    module: &str,
    version: u32,
) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM sys_migration WHERE module=?1 AND version=?2)",
        &[module.into(), version.into()],
    )? != 0)
}
