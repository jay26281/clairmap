//! 写入协议的实现：文件系统操作的抽象（便于注入故障与记录顺序）、暂存文件、分片目录、硬链接发布、哈希读取器。
//! 协议本身与各步骤的理由见 `vault` 模块文档。

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::PoisonError;
use std::time::Duration;

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::{Expect, Mode, STAGING_SUFFIX, Stored, Vault, VaultError};
use crate::infra::crypto::keystore::derive::hex_encode;
use crate::infra::crypto::object::{self, KeyId, ObjectId};
// “硬链接不被支持”的判定与密钥文件的发布共用（`keystore/files.rs`），放在 `infra::fsutil`。
use crate::infra::fsutil::hard_link_unsupported;
use crate::infra::ids::uuid_v7;

/// Windows 共享冲突与拒绝访问的重试间隔（毫秒）。杀毒软件与搜索索引扫描新文件时会短暂占用它。
const RETRY_DELAYS_MS: [u64; 5] = [20, 50, 100, 250, 500];

/// 第一遍哈希读取用的缓冲大小。
const HASH_BUF: usize = 256 * 1024;

/// 对象存储用到的全部文件系统操作。生产用 [`RealFs`]；测试换成记录调用顺序、注入故障的实现，验证 fsync 顺序、
/// 重试间隔、磁盘写满与硬链接不可用时的降级。默认实现就是真实操作，测试实现只覆盖要注入的几个。
pub(super) trait FsOps: Send + Sync {
    /// 在 `staging/` 里新建暂存文件（已存在则失败）。Unix 上只授当前用户（密文本身不敏感，但没有理由放宽）。
    fn create_staging(&self, path: &Path) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path)
    }

    /// 以只读方式打开对象文件。
    fn open_read(&self, path: &Path) -> io::Result<File> {
        File::open(path)
    }

    /// 非递归建目录：父目录不存在就失败，不会重建被删掉的项目目录。
    fn create_dir(&self, path: &Path) -> io::Result<()> {
        fs::create_dir(path)
    }

    /// 把文件内容与元数据同步到磁盘。
    fn sync_file(&self, file: &File) -> io::Result<()> {
        file.sync_all()
    }

    /// 同步目录项（Unix）。Windows 不支持同步目录，依赖 NTFS / ReFS 的元数据日志，这里什么也不做。
    fn sync_dir(&self, path: &Path) -> io::Result<()> {
        sync_dir_impl(path)
    }

    /// 硬链接：目标已存在则失败（`AlreadyExists`），所以永不覆盖。
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::hard_link(from, to)
    }

    /// 改名（只用于文件系统不支持硬链接时的降级）。
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    /// 删文件。
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }

    /// 重试前的等待。
    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// 真实的文件系统操作。
pub(super) struct RealFs;

impl FsOps for RealFs {}

#[cfg(unix)]
fn sync_dir_impl(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

#[cfg(not(unix))]
fn sync_dir_impl(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// 这个错误是否是 Windows 上杀毒软件、搜索索引、备份程序造成的瞬时占用：共享冲突（32）、锁冲突（33）、拒绝访问（5）。
/// 其他平台恒为 `false`（Unix 没有强制的共享模式）。
pub(super) fn is_sharing_conflict(error: &io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

/// 这个错误是否是 Windows 上文件被别的程序占用（共享冲突 32、锁冲突 33）。比 [`is_sharing_conflict`] 窄：拒绝访问（5）
/// 也可能是真正的权限问题，不算占用。其他平台恒为 `false`。重试用尽后仍为真的错误归为 [`VaultError::Locked`]。
pub(super) fn is_lock_conflict(error: &io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33))
}

/// 执行 `op`，遇到 [`is_sharing_conflict`] 按 20 / 50 / 100 / 250 / 500 ms 退避重试（最多 5 次），其余错误立即返回。
pub(super) fn retrying<T>(fs: &dyn FsOps, mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut delays = RETRY_DELAYS_MS.iter();
    loop {
        match op() {
            Err(error) if is_sharing_conflict(&error) => match delays.next() {
                Some(millis) => fs.sleep(Duration::from_millis(*millis)),
                None => return Err(error),
            },
            other => return other,
        }
    }
}

/// 非递归地建一个目录。返回本次是否新建了它；已存在（必须是目录）返回 `false`；父目录不存在是 [`VaultError::ProjectGone`]。
pub(super) fn create_dir_once(fs: &dyn FsOps, path: &Path) -> Result<bool, VaultError> {
    match fs.create_dir(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if path.is_dir() {
                Ok(false)
            } else {
                Err(VaultError::from_io(&error))
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(VaultError::ProjectGone),
        Err(error) => Err(VaultError::from_io(&error)),
    }
}

/// 已经建好（或确认存在）的分片目录。只增不减；目录被外部删除时靠发布时的 `NotFound` 清空重来。
#[derive(Default)]
pub(super) struct DirCache {
    top: HashSet<u8>,
    leaf: HashSet<(u8, u8)>,
}

/// 同步计算 SHA-256 与字节数的读取器：包在输入流外面，经过它的每个字节都被哈希与计数。
///
/// 它没有自己的缓冲：数据直接落在调用方（`encrypt_stream`）的 `Zeroizing` 缓冲里，不产生第二份明文副本。
/// 读取出错（`Interrupted` 除外）时记下错误种类，让调用方区分“源文件读不了”与“暂存文件写不了”。
pub(crate) struct HashingReader<R> {
    inner: R,
    hasher: Sha256,
    count: u64,
    error: Option<(io::ErrorKind, Option<i32>)>,
}

impl<R: Read> HashingReader<R> {
    pub(crate) fn new(inner: R) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
            count: 0,
            error: None,
        }
    }

    /// 读取过程中记下的错误（种类与系统错误码）。
    pub(crate) fn error(&self) -> Option<(io::ErrorKind, Option<i32>)> {
        self.error
    }

    /// 结束：返回已读部分的 SHA-256 与字节数。
    pub(crate) fn finish(self) -> ([u8; 32], u64) {
        (self.hasher.finalize().into(), self.count)
    }
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.inner.read(buf) {
            Ok(read) => {
                self.hasher.update(&buf[..read]);
                self.count += read as u64;
                Ok(read)
            }
            Err(error) => {
                if error.kind() != io::ErrorKind::Interrupted {
                    self.error = Some((error.kind(), error.raw_os_error()));
                }
                Err(error)
            }
        }
    }
}

/// [`hash_stream`] 的结果。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct HashOutcome {
    pub(crate) sha256: [u8; 32],
    /// 实际读到的字节数；比 `max_len` 大（恰为 `max_len + 1`）说明输入比预期长。
    pub(crate) len: u64,
}

impl std::fmt::Debug for HashOutcome {
    /// 不输出哈希。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HashOutcome")
            .field("len", &self.len)
            .finish_non_exhaustive()
    }
}

/// 第一遍读取：流式计算 SHA-256 与长度，缓冲是 256 KiB 的 `Zeroizing<Box<[u8]>>`，读完（或出错）即清零。
///
/// 最多读 `max_len + 1` 个字节（调用方传 `lstat 长度`）：多读到一个字节就知道源文件变长了，而不会无界读取。
/// 读输入失败返回 [`VaultError::SourceRead`]。
pub(crate) fn hash_stream<R: Read>(reader: R, max_len: u64) -> Result<HashOutcome, VaultError> {
    let mut limited = reader.take(max_len.saturating_add(1));
    let mut buffer: Zeroizing<Box<[u8]>> = Zeroizing::new(vec![0u8; HASH_BUF].into_boxed_slice());
    let mut hasher = Sha256::new();
    let mut len = 0u64;
    loop {
        match limited.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                hasher.update(&buffer[..read]);
                len += read as u64;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(VaultError::source_read(&error)),
        }
    }
    Ok(HashOutcome {
        sha256: hasher.finalize().into(),
        len,
    })
}

/// 暂存文件：写入期间持有独占锁，离开作用域（含失败与 panic）时尽力删除临时名。
/// 子文件的暂存（[`super::StagedObject`]）在写完之后仍持有它（已关闭、已解锁），发布或丢弃时才处理临时名。
pub(super) struct Staged<'v> {
    vault: &'v Vault,
    path: PathBuf,
    file: Option<File>,
    armed: bool,
}

impl<'v> Staged<'v> {
    /// 在 `staging/` 新建 `<前缀><UUIDv7>.tmp` 并取得独占锁。`staging/` 不存在是 [`VaultError::ProjectGone`]，不会重建。
    /// 导入用空前缀；子文件用 [`CHILD_STAGING_PREFIX`](super::CHILD_STAGING_PREFIX)（导入的清扫不碰它们）。
    fn create(vault: &'v Vault, prefix: &str) -> Result<Self, VaultError> {
        for _ in 0..4 {
            let id = uuid_v7().map_err(|_| VaultError::Io {
                kind: io::ErrorKind::Other,
                os_code: None,
            })?;
            let path = vault.staging.join(format!("{prefix}{id}{STAGING_SUFFIX}"));
            match vault.fs.create_staging(&path) {
                Ok(file) => {
                    let locked = file.try_lock();
                    // 无论成败，文件已经建出来了：交给 Drop 兜底删除
                    let staged = Staged {
                        vault,
                        path,
                        file: Some(file),
                        armed: true,
                    };
                    match locked {
                        Ok(()) => return Ok(staged),
                        // 刚建的文件拿不到锁：不可能发生；丢弃（Drop 删除它）后换个名字再来
                        Err(fs::TryLockError::WouldBlock) => {}
                        Err(fs::TryLockError::Error(error)) => {
                            return Err(VaultError::from_io(&error));
                        }
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    return Err(VaultError::ProjectGone);
                }
                Err(error) => return Err(VaultError::from_io(&error)),
            }
        }
        Err(VaultError::Io {
            kind: io::ErrorKind::AlreadyExists,
            os_code: None,
        })
    }

    fn file(&mut self) -> &mut File {
        self.file.as_mut().expect("暂存文件在发布前一直打开")
    }

    /// 释放锁并关闭文件（发布前）。
    fn close(&mut self) {
        if let Some(file) = self.file.take() {
            let _ = file.unlock();
        }
    }

    /// 发布之后删除临时名（它只是同一份内容的另一个名字）。删不掉只是留下一个会被清扫的残留，不影响结果。
    fn discard(&mut self) {
        self.close();
        self.remove_name();
    }

    fn remove_name(&mut self) {
        if self.armed {
            self.armed = false;
            let fs = &*self.vault.fs;
            let _ = retrying(fs, || fs.remove_file(&self.path));
        }
    }
}

impl Drop for Staged<'_> {
    fn drop(&mut self) {
        self.close();
        self.remove_name();
    }
}

/// 把加密过程的错误归类。`source_error` 是输入流在读取时记下的错误。
fn map_encrypt_error(
    error: object::Error,
    source_error: Option<(io::ErrorKind, Option<i32>)>,
) -> VaultError {
    match error {
        object::Error::Io(error) => match source_error {
            Some((kind, os_code)) => VaultError::SourceRead { kind, os_code },
            None => VaultError::from_io(&error),
        },
        object::Error::Format(_) | object::Error::Integrity | object::Error::KeyUnavailable => {
            VaultError::Integrity
        }
    }
}

impl Vault {
    /// 写入协议的实现（步骤见 `vault` 模块文档）。
    pub(super) fn store_impl<R: Read>(
        &self,
        id: &ObjectId,
        input: R,
        expect: Expect,
        mode: Mode,
    ) -> Result<Stored, VaultError> {
        let (mut staged, stored_len, key_id) = self.stage_impl(id, input, expect, "")?;
        self.publish_staged(&mut staged, id, mode, stored_len, key_id)
    }

    /// 写入协议的第 1–4 步：暂存（持锁）、边读边加密并重算 SHA-256 与字节数、与 `expect` 比对、`sync_all`，之后释放锁并关闭。
    /// 返回（暂存文件，密文长度，密钥 ID）；暂存文件仍在 `staging/`，丢弃返回的 [`Staged`] 即删除它。
    /// 任何失败都已删除暂存文件。`prefix` 是暂存文件名的前缀：导入为空，子文件为 [`CHILD_STAGING_PREFIX`](super::CHILD_STAGING_PREFIX)。
    pub(super) fn stage_impl<R: Read>(
        &self,
        id: &ObjectId,
        input: R,
        expect: Expect,
        prefix: &str,
    ) -> Result<(Staged<'_>, u64, KeyId), VaultError> {
        // 1. 暂存文件，持锁
        let mut staged = Staged::create(self, prefix)?;

        // 2. 边读边加密，同时重算 SHA-256 与字节数；最多读 expect.len + 1 个字节
        let (key_id, key) = self.current_key();
        let mut reader = HashingReader::new(input.take(expect.len.saturating_add(1)));
        let encrypted = object::encrypt_stream(&mut reader, staged.file(), &key, key_id, id);
        drop(key);
        let source_error = reader.error();
        let (digest, counted) = reader.finish();
        let plaintext_len = encrypted.map_err(|error| map_encrypt_error(error, source_error))?;

        // 3. 与第一遍比对
        if plaintext_len != expect.len || counted != expect.len || digest != expect.sha256 {
            return Err(VaultError::SourceChanged);
        }

        // 4. sync_all
        self.fs
            .sync_file(staged.file())
            .map_err(|error| VaultError::from_io(&error))?;
        let stored_len = staged
            .file()
            .metadata()
            .map_err(|error| VaultError::from_io(&error))?
            .len();
        staged.close();
        Ok((staged, stored_len, key_id))
    }

    /// 写入协议的第 5–7 步：建分片目录、硬链接发布（判重：[`Mode::Normal`] 下目标已存在即 `existed = true`）、删临时名、
    /// 对最终父目录 fsync。暂存文件必须已由 [`Vault::stage_impl`] 写好并关闭。失败时临时名留给 `staged` 的 `Drop` 删除。
    pub(super) fn publish_staged(
        &self,
        staged: &mut Staged<'_>,
        id: &ObjectId,
        mode: Mode,
        stored_len: u64,
        key_id: KeyId,
    ) -> Result<Stored, VaultError> {
        // 5、6. 建分片目录并发布
        let (existed, dir) = self.publish(&staged.path, id, mode)?;
        staged.discard();

        // 7. Unix 对最终父目录 fsync（目标已存在时没有新增目录项，不必）
        if !existed {
            self.fs
                .sync_dir(&dir)
                .map_err(|error| VaultError::from_io(&error))?;
        }
        Ok(Stored {
            stored_len,
            existed,
            key_id,
        })
    }

    /// 建分片目录（`objects/ab/cd`，非递归，已建的缓存）。新建的目录自下而上 fsync 其父目录。
    /// `objects/` 不存在是 [`VaultError::ProjectGone`]，不会重建。
    ///
    /// 缓存里有一级目录 `ab` 却没有 `ab/cd` 时，只建 `cd`；若 `ab` 在这之间被外部删了（清理工具、杀毒隔离），建 `cd` 会得到
    /// `NotFound`：这时清掉缓存，从一级目录起重建一次（与 [`Vault::publish`] 里链接时才发现目录不见的自愈同一个做法）。
    /// 重建时 `objects/` 也不在，仍是 `ProjectGone`。
    fn ensure_shard(&self, id: &ObjectId) -> Result<PathBuf, VaultError> {
        let (first, second) = (id.0[0], id.0[1]);
        let top = self.objects.join(hex_encode(&[first]));
        let leaf = top.join(hex_encode(&[second]));
        let (have_top, have_leaf) = {
            let cache = self.dirs.lock().unwrap_or_else(PoisonError::into_inner);
            (
                cache.top.contains(&first),
                cache.leaf.contains(&(first, second)),
            )
        };
        if have_leaf {
            return Ok(leaf);
        }
        match self.create_shard(&top, &leaf, !have_top) {
            Err(VaultError::ProjectGone) if have_top => {
                self.forget_dirs();
                self.create_shard(&top, &leaf, true)?;
            }
            other => other?,
        }
        let mut cache = self.dirs.lock().unwrap_or_else(PoisonError::into_inner);
        cache.top.insert(first);
        cache.leaf.insert((first, second));
        Ok(leaf)
    }

    /// 建 `top`（`create_top` 为真时）与 `leaf`，并自下而上同步新建目录的父目录。不碰缓存。
    fn create_shard(&self, top: &Path, leaf: &Path, create_top: bool) -> Result<(), VaultError> {
        let created_top = create_top && create_dir_once(&*self.fs, top)?;
        let created_leaf = create_dir_once(&*self.fs, leaf)?;
        // 自下而上：先同步 `ab`（含新建的 `cd`），再同步 `objects`（含新建的 `ab`）
        if created_leaf {
            self.fs
                .sync_dir(top)
                .map_err(|error| VaultError::from_io(&error))?;
        }
        if created_top {
            self.fs
                .sync_dir(&self.objects)
                .map_err(|error| VaultError::from_io(&error))?;
        }
        Ok(())
    }

    /// 目录被外部删除时让缓存作废。
    fn forget_dirs(&self) {
        let mut cache = self.dirs.lock().unwrap_or_else(PoisonError::into_inner);
        cache.top.clear();
        cache.leaf.clear();
    }

    /// 发布：硬链接 `tmp` 到最终路径。返回（目标是否本来就存在，最终父目录）。
    fn publish(
        &self,
        tmp: &Path,
        id: &ObjectId,
        mode: Mode,
    ) -> Result<(bool, PathBuf), VaultError> {
        let name = hex_encode(&id.0);
        let mut dir = self.ensure_shard(id)?;
        for attempt in 0..2 {
            let target = dir.join(&name);
            if mode == Mode::Replace {
                match retrying(&*self.fs, || self.fs.remove_file(&target)) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(VaultError::from_io(&error)),
                }
            }
            match retrying(&*self.fs, || self.fs.hard_link(tmp, &target)) {
                Ok(()) => return Ok((false, dir)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    return Ok((true, dir));
                }
                Err(error) if hard_link_unsupported(&error) => {
                    let existed = self.publish_by_rename(tmp, &target, mode)?;
                    return Ok((existed, dir));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    // 项目被删了（不重建），或分片目录被外部删了（清掉缓存重建一次），或暂存文件没了
                    self.forget_dirs();
                    self.check_alive()?;
                    if fs::symlink_metadata(tmp).is_err() || attempt == 1 {
                        return Err(VaultError::from_io(&error));
                    }
                    dir = self.ensure_shard(id)?;
                }
                Err(error) => return Err(VaultError::from_io(&error)),
            }
        }
        Err(VaultError::Io {
            kind: io::ErrorKind::NotFound,
            os_code: None,
        })
    }

    /// 文件系统不支持硬链接时的降级：检查目标不存在后改名。这一步不原子（检查与改名之间别人可能发布了同一个对象，
    /// 改名会覆盖它；两者内容等价，只影响恰好在读它的并发读者），所以只在确认“不支持硬链接”时才走到这里。
    fn publish_by_rename(&self, tmp: &Path, target: &Path, mode: Mode) -> Result<bool, VaultError> {
        if mode == Mode::Normal && fs::symlink_metadata(target).is_ok() {
            return Ok(true);
        }
        retrying(&*self.fs, || self.fs.rename(tmp, target))
            .map_err(|error| VaultError::from_io(&error))?;
        Ok(false)
    }
}
