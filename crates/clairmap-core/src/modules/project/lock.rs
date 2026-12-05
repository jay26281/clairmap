//! 项目生命周期锁：数据目录里的 `.lifecycle.lock`，同一时刻只有一个进程在创建、删除项目或做初始化。
//!
//! 用途有两个：
//!
//! 1. 串行化：两个进程同时首次运行时，只有一个真正去建主密钥、客户端记录与默认项目，另一个等它做完再核对；
//! 2. 区分“崩溃”与“仍在运行”：注册表里处于 `creating` / `deleting` 的项目，只有拿得到这把锁才说明没有进程在处理它，
//!    启动恢复才可以回滚或收尾。进程崩溃时操作系统释放锁，所以不会留下死锁。
//!
//! 锁文件只含锁、没有内容，也不删除（删除会让两个进程各锁一个文件）。它不是数据：`doctor` 的“数据目录里已有数据”判断不看它。

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::error::ProjectError;

/// 锁文件名。
pub(crate) const LIFECYCLE_LOCK_FILE: &str = ".lifecycle.lock";

/// 等待锁时的轮询间隔。
const POLL: Duration = Duration::from_millis(25);

/// 持有期间独占生命周期锁；离开作用域时释放。
#[derive(Debug)]
pub(crate) struct LifecycleLock {
    // 只靠句柄存活持有锁。
    _file: File,
}

fn open(data_dir: &Path) -> Result<(File, PathBuf), ProjectError> {
    let path = data_dir.join(LIFECYCLE_LOCK_FILE);
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|source| ProjectError::Io {
            path: path.clone(),
            source,
        })?;
    Ok((file, path))
}

impl LifecycleLock {
    /// 不等待地尝试取锁；锁被另一个进程持有时返回 `None`。`data_dir` 必须已存在。
    // 只有测试使用（锁被占用时不等待的行为）
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn try_acquire(data_dir: &Path) -> Result<Option<Self>, ProjectError> {
        let (file, path) = open(data_dir)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(source)) => Err(ProjectError::Io { path, source }),
        }
    }

    /// 取锁，最多等 `timeout`；超时返回 [`ProjectError::LockTimeout`]。`data_dir` 必须已存在。
    pub(crate) fn acquire(data_dir: &Path, timeout: Duration) -> Result<Self, ProjectError> {
        let (file, path) = open(data_dir)?;
        let deadline = Instant::now() + timeout;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self { _file: file }),
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(POLL);
                }
                Err(TryLockError::WouldBlock) => return Err(ProjectError::LockTimeout { path }),
                Err(TryLockError::Error(source)) => {
                    return Err(ProjectError::Io { path, source });
                }
            }
        }
    }
}
