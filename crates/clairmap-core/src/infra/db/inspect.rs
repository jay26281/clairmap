//! 只读检查（`doctor`，PLT-011）：以只读方式打开已有的库，看它能不能打开、迁移到了哪一版。
//!
//! 与 [`Db::open`](super::Db::open) 的区别：不新建库文件、不执行迁移、不备份、不做长操作的启动恢复、
//! 不写任何审计事件。连接以 `SQLITE_OPEN_READ_ONLY` 打开并设 `query_only`，所以即使调用方写错也写不进去。
//! 打开序列与写连接的前几步相同（内存安全、raw key、`temp_store`、验证密钥、引擎检查），密钥不对与文件损坏同样不区分。
//!
//! 注意：WAL 模式的库即使只读打开，SQLite 也可能在库旁创建 `-wal` 与 `-shm` 辅助文件；它们不改变库的内容。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::Connection;

use super::engine::Core;
use super::error::{DbError, SqlError, sanitize_for_error};
use super::migrate::{ModuleMigrations, SYS};
use super::open::{DbKind, open_reader};
use super::sql::Query;

/// 等待其他连接释放锁的最长时间。检查是临时的，不必像写连接那样久等。
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);

/// 给只读快照内的一段扫描单独计时。查询准备和事务收尾时中断回调不生效。
#[derive(Default)]
pub(crate) struct ScanDeadline(Mutex<Option<ActiveScan>>);

struct ActiveScan {
    deadline: Instant,
    interrupted: bool,
}

impl ScanDeadline {
    fn interrupt(&self) -> bool {
        let mut active = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(scan) = active.as_mut() else {
            return false;
        };
        scan.interrupted = Instant::now() >= scan.deadline;
        scan.interrupted
    }

    /// 为真表示 SQLite 因扫描期限中断，调用方可交付已校验的部分结果。
    pub(crate) fn run(
        &self,
        deadline: Instant,
        scan: impl FnOnce() -> Result<(), SqlError>,
    ) -> Result<bool, SqlError> {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(ActiveScan {
            deadline,
            interrupted: false,
        });
        let result = scan();
        let active = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        if active.is_some_and(|scan| scan.interrupted) {
            Ok(true)
        } else {
            result.map(|()| false)
        }
    }
}

/// 一个模块在库里的版本与程序所知的版本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModuleVersion {
    /// 模块键。
    pub(crate) module: String,
    /// 库里已应用到的版本；还没有任何迁移记录时为 0。
    pub(crate) db_version: u32,
    /// 程序内嵌的最高版本。
    pub(crate) known_version: u32,
}

/// 库的迁移状况：只描述，不处理。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MigrationStatus {
    /// 库里的版本低于程序内嵌的版本，下次以读写方式打开时会迁移。
    pub(crate) pending: Vec<ModuleVersion>,
    /// 库里的版本高于程序所知的版本：需要升级程序。
    pub(crate) too_new: Vec<ModuleVersion>,
    /// 库里有本程序不认识的模块（名称已净化）。
    pub(crate) unknown_modules: Vec<String>,
    /// 已应用的迁移与程序内嵌的内容不一致（模块键，版本）。
    pub(crate) checksum_mismatch: Vec<(String, u32)>,
    /// 有表却没有对应的版本记录，或没有库的身份：记录丢了，不是旧库，更不是新库。
    pub(crate) incomplete: bool,
}

impl MigrationStatus {
    /// 没有任何需要处理的事项。`key import` 据此只读判断全局库能否立即记下导入（不迁移它，SEC-014）。
    pub(crate) fn is_clean(&self) -> bool {
        self.pending.is_empty()
            && self.too_new.is_empty()
            && self.unknown_modules.is_empty()
            && !self.damaged()
    }

    /// 只差升级：旧程序留下的库，以读写方式打开一次就好。版本更新的、内容对不上的不算。
    pub(crate) fn only_behind(&self) -> bool {
        !self.pending.is_empty()
            && self.too_new.is_empty()
            && self.unknown_modules.is_empty()
            && !self.damaged()
    }

    /// 版本记录缺了或被改动：不能照着它升级，也不能当作版本新旧的问题。
    pub(crate) fn damaged(&self) -> bool {
        self.incomplete || !self.checksum_mismatch.is_empty()
    }
}

/// 以只读方式打开的库。
pub(crate) struct ReadOnlyDb {
    conn: Connection,
    path: PathBuf,
    kind: DbKind,
    /// 测试：同时打开着的项目库计数（`live.rs`），连接关闭之后才减去。
    #[cfg(test)]
    _live: super::live::LiveHandle,
}

impl std::fmt::Debug for ReadOnlyDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadOnlyDb")
            .field("path", &self.path)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl ReadOnlyDb {
    /// 仅列出正式备份的文件名。存在完整且版本已知的备份时才查询回滚起点。
    pub(crate) fn migration_backups(
        path: &Path,
        rollback_version: impl FnOnce() -> Option<String>,
    ) -> Vec<super::backups::MigrationBackup> {
        super::backups::list_migration_backups(path, rollback_version)
    }

    pub(crate) fn migration_rollback_version(
        &self,
        modules: &[&ModuleMigrations],
    ) -> Result<Option<String>, DbError> {
        self.read(|view| Ok(super::migrate::rollback_version(view, modules)))?
    }

    /// 只读打开已有的库并核对它的身份（类别与项目）。
    ///
    /// - 库文件不存在、或不是 WAL 模式的加密库：[`DbError::CannotOpen`] / [`DbError::Integrity`]（后者不区分密钥错与文件坏）；
    /// - 库的类别或项目与 `kind` 不符：[`DbError::WrongDatabase`]。
    pub(crate) fn open(path: &Path, key: &[u8; 32], kind: DbKind) -> Result<Self, DbError> {
        #[cfg(test)]
        let live = super::live::LiveHandle::enter(&kind);
        super::open::choose_memory_protection(path, &kind);
        let wait = super::upgrade_lock::OpenWait::new(BUSY_TIMEOUT);
        let conn = if matches!(kind, DbKind::Project { .. }) {
            wait.open_initial(path, BUSY_TIMEOUT, |timeout| {
                let conn = open_reader(path, key, timeout)?;
                if timeout != BUSY_TIMEOUT {
                    conn.busy_timeout(BUSY_TIMEOUT).map_err(SqlError::from)?;
                }
                Ok(conn)
            })?
        } else {
            open_reader(path, key, BUSY_TIMEOUT)?
        };
        let db = Self {
            conn,
            path: path.to_path_buf(),
            kind,
            #[cfg(test)]
            _live: live,
        };
        db.check_identity()?;
        Ok(db)
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// 只读查询：整个闭包在同一个快照里。
    /// 在只读连接上装查询工作期限。回调也能在单条 SQLite 语句内让出。
    pub(crate) fn deadline(
        &mut self,
        deadline: std::time::Instant,
        budget: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<(), DbError> {
        self.conn
            .progress_handler(
                1000,
                Some(move || {
                    if Instant::now() < deadline {
                        return false;
                    }
                    budget.store(true, std::sync::atomic::Ordering::Relaxed);
                    true
                }),
            )
            .map_err(SqlError::from)?;
        Ok(())
    }

    /// 调用专属取消标记与截止时间都可以中断 SQLite 的当前读语句。
    pub(crate) fn interruptible_read(
        &mut self,
        deadline: Option<std::time::Instant>,
        cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<(), DbError> {
        self.conn
            .progress_handler(
                1000,
                Some(move || {
                    cancelled.load(std::sync::atomic::Ordering::Relaxed)
                        || deadline.is_some_and(|at| std::time::Instant::now() >= at)
                }),
            )
            .map_err(SqlError::from)?;
        Ok(())
    }

    /// `wanted` 置起就中断当前读语句，并在 `cut` 记下：`wanted` 可能随后又放下，断过没有以 `cut` 为准。
    pub(crate) fn give_way_when(
        &mut self,
        wanted: Arc<std::sync::atomic::AtomicBool>,
        cut: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<(), DbError> {
        use std::sync::atomic::Ordering::Relaxed;
        self.conn
            .progress_handler(
                1000,
                Some(move || {
                    let now = wanted.load(Relaxed);
                    if now {
                        cut.store(true, Relaxed);
                    }
                    now
                }),
            )
            .map_err(SqlError::from)?;
        Ok(())
    }

    /// 收尾与读事务的其他使用恢复正常。
    pub(crate) fn clear_deadline(&mut self) -> Result<(), DbError> {
        self.conn
            .progress_handler(0, None::<fn() -> bool>)
            .map_err(SqlError::from)?;
        Ok(())
    }

    pub(crate) fn read<R>(
        &self,
        f: impl FnOnce(&Query<'_>) -> Result<R, SqlError>,
    ) -> Result<R, DbError> {
        Ok(Core::read_snapshot(&self.conn, f)?)
    }

    pub(crate) fn read_with_scan_deadline<R>(
        &mut self,
        f: impl FnOnce(&Query<'_>, &ScanDeadline) -> Result<R, SqlError>,
    ) -> Result<R, DbError> {
        let scan = Arc::new(ScanDeadline::default());
        let progress = Arc::clone(&scan);
        self.conn
            .progress_handler(1000, Some(move || progress.interrupt()))
            .map_err(SqlError::from)?;
        let result = self.read(|view| f(view, &scan));
        self.clear_deadline()?;
        result
    }

    /// 逐页核对整个库文件，库越大越久（几百 MB 要几秒），只给自检用。
    pub(crate) fn check_pages(&self) -> Result<(), DbError> {
        super::migrate::check_pages(&self.path, || {
            super::open::pragma_rows(&self.conn, super::migrate::CHECK_PAGES)
                .map_err(|error| SqlError::from(error).into())
        })
    }

    fn check_identity(&self) -> Result<(), DbError> {
        let meta = self.read(|view| {
            let exists = view
                .query_opt(
                    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'sys_meta'",
                    &[],
                    |row| row.get_i64(0),
                )?
                .is_some();
            if !exists {
                return Ok(None);
            }
            let kind = view.query_opt(
                "SELECT value FROM sys_meta WHERE key = 'kind'",
                &[],
                |row| row.get_text(0),
            )?;
            let project = view.query_opt(
                "SELECT value FROM sys_meta WHERE key = 'project_id'",
                &[],
                |row| row.get_text(0),
            )?;
            Ok(Some((kind, project)))
        })?;
        // 没有 sys_meta：迁移尚未开始，还没有身份可核对。
        let Some((kind, project)) = meta else {
            return Ok(());
        };
        if kind.as_deref() != Some(self.kind.name()) || project.as_deref() != self.kind.project_id()
        {
            return Err(DbError::WrongDatabase {
                path: self.path.clone(),
            });
        }
        Ok(())
    }

    /// 与程序内嵌的迁移对照：哪些模块有待迁移的版本、库是否比程序新、有没有不认识的模块、校验和是否一致。
    /// `modules` 不含 `sys`，它自动加入。
    pub(crate) fn migration_status(
        &self,
        modules: &[&ModuleMigrations],
    ) -> Result<MigrationStatus, DbError> {
        let (applied, tables) = self.read(|view| {
            let tables = view.query_all(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT GLOB 'sqlite_*'",
                &[],
                |row| row.get_text(0),
            )?;
            let exists = view
                .query_opt(
                    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'sys_migration'",
                    &[],
                    |row| row.get_i64(0),
                )?
                .is_some();
            let mut rows: Vec<(String, u32, String)> = Vec::new();
            if exists {
                view.for_each(
                    "SELECT module, version, checksum FROM sys_migration ORDER BY module, version",
                    &[],
                    |row| {
                        rows.push((
                            row.get_text(0)?,
                            u32::try_from(row.get_i64(1)?).unwrap_or(u32::MAX),
                            row.get_text(2)?,
                        ));
                        Ok(true)
                    },
                )?;
            }
            Ok((rows, tables))
        })?;

        let known: Vec<&ModuleMigrations> = std::iter::once(&SYS)
            .chain(modules.iter().copied())
            .collect();
        let recorded = |module: &str| applied.iter().any(|(name, _, _)| name == module);
        let mut status = MigrationStatus {
            // 建库的头一步同时写下表、版本记录与身份，不会只有一样。建好以后才会有人来读项目库，一张表都没有的是坏了；
            // 全局库可能正在初始化。
            incomplete: (tables.is_empty() && matches!(self.kind, DbKind::Project { .. }))
                || (!tables.is_empty() && !tables.iter().any(|name| name == "sys_meta"))
                || known.iter().any(|module| {
                    let prefix = format!("{}_", module.module);
                    !recorded(module.module) && tables.iter().any(|name| name.starts_with(&prefix))
                }),
            ..MigrationStatus::default()
        };
        for module in &known {
            let known_version = u32::try_from(module.steps.len()).unwrap_or(u32::MAX);
            let db_version = applied
                .iter()
                .filter(|(name, _, _)| name == module.module)
                .map(|(_, version, _)| *version)
                .max()
                .unwrap_or(0);
            let entry = ModuleVersion {
                module: module.module.to_string(),
                db_version,
                known_version,
            };
            match db_version.cmp(&known_version) {
                std::cmp::Ordering::Less => status.pending.push(entry),
                std::cmp::Ordering::Greater => status.too_new.push(entry),
                std::cmp::Ordering::Equal => {}
            }
            for step in module.steps {
                let recorded = applied
                    .iter()
                    .find(|(name, version, _)| name == module.module && *version == step.version);
                if let Some((_, _, checksum)) = recorded
                    && *checksum != step.checksum()
                {
                    status
                        .checksum_mismatch
                        .push((module.module.to_string(), step.version));
                }
            }
        }
        for (name, _, _) in &applied {
            let unknown = !known.iter().any(|module| module.module == name);
            let text = sanitize_for_error(name);
            if unknown && !status.unknown_modules.contains(&text) {
                status.unknown_modules.push(text);
            }
        }
        Ok(status)
    }
}
