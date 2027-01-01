//! 独占升级的排队锁与开库等待预算。

use std::cell::RefCell;
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::DbError;

#[derive(Clone, Default)]
struct Scope {
    deadline: Option<Instant>,
    cancelled: Option<Arc<AtomicBool>>,
}

thread_local! {
    static SCOPE: RefCell<Scope> = RefCell::new(Scope::default());
}

/// 命令的取消信号和调用方已有的开库截止时间，离开范围时恢复上层设置。
pub(crate) struct OpenWaitScope(Scope);

impl OpenWaitScope {
    pub(crate) fn command(cancelled: Option<Arc<AtomicBool>>) -> Self {
        Self(SCOPE.replace(Scope {
            cancelled,
            deadline: SCOPE.with_borrow(|scope| scope.deadline),
        }))
    }

    pub(crate) fn until(deadline: Instant) -> Self {
        let mut scope = SCOPE.with_borrow(Clone::clone);
        scope.deadline = Some(scope.deadline.map_or(deadline, |old| old.min(deadline)));
        Self(SCOPE.replace(scope))
    }
}

impl Drop for OpenWaitScope {
    fn drop(&mut self) {
        SCOPE.replace(std::mem::take(&mut self.0));
    }
}

pub(super) struct OpenWait {
    deadline: Instant,
    shared_deadline: bool,
    cancelled: Option<Arc<AtomicBool>>,
}

impl OpenWait {
    pub(super) fn new(timeout: Duration) -> Self {
        SCOPE.with_borrow(|scope| Self {
            deadline: scope.deadline.unwrap_or_else(|| Instant::now() + timeout),
            shared_deadline: scope.deadline.is_some(),
            cancelled: scope.cancelled.clone(),
        })
    }

    pub(super) fn remaining(&self, limit: Duration) -> Duration {
        self.deadline
            .saturating_duration_since(Instant::now())
            .min(limit)
    }

    fn cancelled(&self) -> bool {
        self.cancelled
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    }

    fn wait_for_lock(
        &self,
        mut attempt: impl FnMut() -> Result<(), TryLockError>,
        path: &Path,
    ) -> Result<(), DbError> {
        const INTERVAL: Duration = Duration::from_millis(25);
        loop {
            let cancelled = self.cancelled();
            let delay = self.remaining(INTERVAL);
            if cancelled || delay.is_zero() {
                return Err(DbError::UpgradeWait { cancelled });
            }
            match attempt() {
                Ok(()) => return Ok(()),
                Err(TryLockError::WouldBlock) => std::thread::sleep(delay),
                Err(TryLockError::Error(source)) => return Err(storage(path, source)),
            }
        }
    }

    /// 初次开库被挡时，确认是不是另一进程正在独占升级。这里只打开已有的锁文件。
    /// 调用方没有打开的库连接，也没有持有升级锁。
    pub(super) fn open_initial<T>(
        &self,
        path: &Path,
        timeout: Duration,
        open: impl Fn(Duration) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        let first = if self.shared_deadline {
            self.remaining(timeout)
        } else {
            timeout
        };
        let result = open(first);
        if !matches!(result, Err(DbError::Busy { .. })) {
            return result;
        }
        let lock = lock_path(path);
        let file = match open_upgrade_lock(&lock, false) {
            Ok(file) => file,
            Err(DbError::UpgradeLockStorage { source, .. })
                if source.kind() == io::ErrorKind::NotFound =>
            {
                return result;
            }
            Err(error) => return Err(error),
        };
        match file.try_lock_shared() {
            Ok(()) if self.remaining(timeout).is_zero() => return result,
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => self.wait_for_lock(
                || {
                    let result = file.try_lock_shared();
                    #[cfg(test)]
                    if matches!(result, Err(TryLockError::WouldBlock)) {
                        super::tests::migration_backup::pause_at(
                            super::tests::migration_backup::PausePoint::BeforeInitialOpenWait,
                        );
                    }
                    result
                },
                &lock,
            )?,
            Err(TryLockError::Error(source)) => return Err(storage(&lock, source)),
        }
        // 重开时仍占着共享锁，避免另一轮独占升级插进来。
        let remaining = self.remaining(timeout);
        let cancelled = self.cancelled();
        if remaining.is_zero() || cancelled {
            return Err(DbError::UpgradeWait { cancelled });
        }
        open(remaining)
    }

    /// 普通连接已经关闭。锁文件保留，以免排队者锁到不同的文件。
    pub(super) fn lock_search_fence(&self, path: &Path) -> Result<File, DbError> {
        let path = lock_path(path);
        let file = open_upgrade_lock(&path, true)?;
        self.wait_for_lock(
            || {
                let result = file.try_lock();
                #[cfg(test)]
                if matches!(result, Err(TryLockError::WouldBlock)) {
                    super::tests::migration_backup::pause_at(
                        super::tests::migration_backup::PausePoint::SearchFenceWaiting,
                    );
                }
                result
            },
            &path,
        )?;
        Ok(file)
    }
}

fn regular(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    return clairmap_platform::win::is_regular_lock_metadata(meta);
    #[cfg(unix)]
    meta.is_file()
}

fn open_upgrade_lock(path: &Path, write: bool) -> Result<File, DbError> {
    let invalid = || DbError::InvalidUpgradeLock {
        path: path.to_path_buf(),
    };
    #[cfg(windows)]
    if clairmap_platform::win::is_named_pipe_path(path) {
        return Err(invalid());
    }

    let is_special = || fs::symlink_metadata(path).is_ok_and(|meta| !regular(&meta));
    if is_special() {
        return Err(invalid());
    }
    #[cfg(test)]
    if write && let Some(error) = TEST_LOCK_OPEN_ERROR.take() {
        return Err(storage(path, error.into()));
    }
    #[cfg(unix)]
    let opened = clairmap_platform::unix::open_lock_file(path, write);
    #[cfg(windows)]
    let opened = clairmap_platform::win::open_lock_file(path, write);
    let file = match opened {
        Ok(file) => file,
        #[cfg(unix)]
        Err(ref error) if clairmap_platform::unix::is_nofollow_refusal(error) => {
            return Err(invalid());
        }
        Err(_) if is_special() => return Err(invalid()),
        Err(source) => return Err(storage(path, source)),
    };
    #[cfg(windows)]
    if !clairmap_platform::win::file_type_is_disk(&file) {
        return Err(invalid());
    }
    let meta = file.metadata().map_err(|source| storage(path, source))?;
    if !regular(&meta) {
        return Err(invalid());
    }
    Ok(file)
}

#[cfg(test)]
thread_local! {
    pub(in crate::infra::db) static TEST_LOCK_OPEN_ERROR: std::cell::Cell<Option<io::ErrorKind>> = const { std::cell::Cell::new(None) };
}

pub(super) fn lock_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".upgrade.lock");
    PathBuf::from(name)
}

fn storage(path: &Path, source: io::Error) -> DbError {
    DbError::UpgradeLockStorage {
        path: path.to_path_buf(),
        source,
    }
}
