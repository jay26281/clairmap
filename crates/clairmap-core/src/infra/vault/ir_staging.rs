//! IR 的加密暂存（ADR-0035 D54 第 3 点）：落库接口在 broker 的会话线程上收到的块，小文档留在内存，超过内存上限就写进
//! 对象存储暂存区里的一个**加密**暂存文件（红线 1：明文不落盘）。
//!
//! # 约定（冻结的签名）
//!
//! - 文件名 `ir-<UUIDv7>.tmp`（前缀 [`IR_STAGING_PREFIX`]）：导入的清扫（`sweep_staging`）与子文件的清扫（`sweep_child_staging`）
//!   都不碰它；它由消费运行开始时（登记长操作之后、取第一个任务之前）的 [`Vault::sweep_ir_staging`] 全部清掉——
//!   一个项目同时只有一个消费运行（规范第 14.1 节），此刻残留的一定是上次运行崩溃留下的，没有任何活着的 [`IrStaging`] 指向它们。
//! - 密钥：每个暂存文件一把只在内存里的随机 32 字节密钥（`getrandom`），用 crypto.md 已列的分块 AEAD（STREAM-BE32 +
//!   XChaCha20-Poly1305，与对象文件同一构造 `crypto::object`）；密钥 ID 与对象 ID 也各取随机值，只作关联数据，不进任何文件名。
//!   进程被杀时密钥随之消失，残留的密文读不回来。
//! - 写入：边写边加密（每块一行 JSON，行以 `\n` 结束，`append` 一次一行）；写入期间持有独占锁（与导入、子文件相同）。
//! - `seal`：`sync_all`、释放锁、关闭文件；之后只读。`open` 从头解密读回，逐行交出（行的上限 [`IR_STAGING_LINE_MAX`]），
//!   认证失败为 [`VaultError::Integrity`]。
//! - 丢弃（任务失败、改派、提交落空、运行中止、panic 展开）即删除暂存文件（`Drop`，尽力而为，Windows 共享冲突按退避重试）。
//!
//! # 文件格式
//!
//! 暂存文件是**一串首尾相接的完整对象文件**：每攒够一批明文（[`BATCH_BYTES`]，与对象的块大小相同）就用 `crypto::object::encrypt_stream`
//! 写出一个对象（39 字节头部 + 64 KiB 块，与 `objects/` 下的对象同一格式、同一构造），读回用 `crypto::object::decrypt_stream`
//! 逐批解密——一批的认证全部通过才交出这一批的明文（crypto.md 第 6.1 节“出错即丢弃输出”）。这里没有任何密码学代码，
//! 只组合对象存储已有的实现（红线 4）：
//!
//! - 长行（一行可以超过一批）直接从切片读入加密器，不复制；不足一批的明文留在内存里（用后清零），`seal` 时封成最后一个对象。
//! - 每个对象的密钥 ID 都是那把随机的密钥 ID，对象 ID 是 `SHA-256(随机基值 ‖ 批次序号)`：只作关联数据、不进文件名。
//!   所以批次被重排、拼接、截断、挪到别的运行，都会在认证时失败，而不是被当成另一份 IR。
//! - 各批次的（密文长度，明文长度）只在内存里（[`IrStaging`] 的索引）：进程被杀后没有人知道怎么切分这个文件，密钥也随进程消失，
//!   残留的文件由 [`Vault::sweep_ir_staging`] 删掉。
//!
//! 错误一律不含路径、密钥与明文（SEC-006、LOG-004）。

use std::collections::VecDeque;
use std::fmt;
use std::fs::{File, TryLockError};
use std::io::{self, BufReader, Read, Seek};
use std::path::PathBuf;

use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use super::publish::{FsOps, retrying};
use super::scan::sweep_staging;
use super::{IR_STAGING_PREFIX, STAGING_SUFFIX, Vault, VaultError, object_key_from};
use crate::infra::crypto::keystore::Secret32;
use crate::infra::crypto::object::{self, KeyId, ObjectId};
use crate::infra::ids::uuid_v7;
use crate::infra::sandbox::{IrSpillBackend, IrSpillReader};

#[cfg(test)]
mod tests;

/// 一行的上限（字节）：块文本至多 1 MiB，加定位与类型的字符串。
pub(crate) const IR_STAGING_LINE_MAX: usize = 2 * 1024 * 1024;

/// 攒够这么多明文就封成一个对象：与对象的块大小相同（[`object::CHUNK_LOG2_V1`]），所以大多数对象恰好一到两块。
const BATCH_BYTES: usize = 1usize << object::CHUNK_LOG2_V1;

/// 读回时的缓冲：解密后的明文先经过它，再按行切开。
const READ_BUFFER: usize = 64 * 1024;

/// 每次往行缓冲里追加的字节数（读到行尾为止；至多比一行的上限多读这么多）。
const LINE_READ: usize = 16 * 1024;

// 冻结的约定：broker 在会话线程的代理与消费循环的线程之间交接 `IrStaging`，实现时要保持 `Send`。
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<IrStaging<'static>>();
};

/// 一个 IR 暂存文件（已建、可追加）。实现 [`IrSpillBackend`]；丢弃即删除。
///
/// 不实现 `Debug`（含密钥）。
pub(crate) struct IrStaging<'v> {
    /// 所属对象存储：只保留借用关系（对象存储不得先于它释放）。
    vault: &'v Vault,
    /// 内部状态：暂存文件句柄、密钥、各批次的索引。
    inner: StagingInner,
}

/// [`IrStaging`] 的内部状态。
struct StagingInner {
    /// 暂存文件 `staging/ir-<UUIDv7>.tmp`。
    path: PathBuf,
    /// 写端（写入期间持有独占锁）；`seal` 之后为 `None`。
    file: Option<File>,
    /// 这个暂存文件的随机密钥（只在内存里；释放时清零）。
    key: Secret32,
    /// 写进每个对象头部的密钥 ID（随机值；读回时核对，把文件和这把密钥绑在一起）。
    key_id: KeyId,
    /// 对象 ID 的随机基值：第 `i` 个对象的对象 ID 是 `SHA-256(基值 ‖ i)`（[`batch_object_id`]）。
    base_id: ObjectId,
    /// 各批次的（密文字节数，明文字节数），按写入顺序。
    objects: Vec<(u64, u64)>,
    /// 还没凑满一批的明文（不足 [`BATCH_BYTES`]；容量一次给足，不再分配；用后清零）。
    pending: Zeroizing<Vec<u8>>,
    /// `seal` 过。
    sealed: bool,
}

impl fmt::Debug for IrStaging<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IrStaging(<redacted>)")
    }
}

impl IrSpillBackend for IrStaging<'_> {
    /// 追加一行（一块的序列化形态，以 `\n` 结束，不超过 [`IR_STAGING_LINE_MAX`]）。写满为 [`VaultError::StorageFull`]，
    /// 项目目录不见为 [`VaultError::ProjectGone`]，被占用为 [`VaultError::Locked`]，其余读写错误为 `Io`。
    fn append(&mut self, line: &[u8]) -> Result<(), VaultError> {
        if self.inner.sealed {
            return Err(VaultError::Integrity);
        }
        let Some(file) = self.inner.file.as_mut() else {
            return Err(VaultError::Integrity);
        };
        if self.inner.pending.len() + line.len() >= BATCH_BYTES {
            // 凑满一批：已有的明文与这一行一起封成一个对象（长行直接从切片读入，不复制）
            let plain = (self.inner.pending.len() + line.len()) as u64;
            let object_id = batch_object_id(&self.inner.base_id, self.inner.objects.len());
            let input = io::Cursor::new(&self.inner.pending[..]).chain(io::Cursor::new(line));
            let stored = seal_batch(file, input, &self.inner.key, self.inner.key_id, &object_id)?;
            self.inner.objects.push((stored, plain));
            self.inner.pending.clear();
        } else {
            self.inner.pending.extend_from_slice(line);
        }
        Ok(())
    }

    /// 写完：`sync_all`、释放锁、关闭写端。之后只能读。
    fn seal(&mut self) -> Result<(), VaultError> {
        if self.inner.sealed {
            return Ok(());
        }
        let Some(file) = self.inner.file.as_mut() else {
            return Err(VaultError::Integrity);
        };
        if !self.inner.pending.is_empty() {
            let plain = self.inner.pending.len() as u64;
            let object_id = batch_object_id(&self.inner.base_id, self.inner.objects.len());
            let input = io::Cursor::new(&self.inner.pending[..]);
            let stored = seal_batch(file, input, &self.inner.key, self.inner.key_id, &object_id)?;
            self.inner.objects.push((stored, plain));
            self.inner.pending.clear();
        }
        self.vault
            .fs
            .sync_file(file)
            .map_err(|error| VaultError::from_io(&error))?;
        if let Some(file) = self.inner.file.take() {
            let _ = file.unlock();
        }
        self.inner.sealed = true;
        Ok(())
    }

    /// 打开读端：按写入顺序逐行读出解密后的行。没有 `seal` 过为 [`VaultError::Integrity`]（用法错误）。
    fn open(&mut self) -> Result<Box<dyn IrSpillReader + '_>, VaultError> {
        if !self.inner.sealed {
            return Err(VaultError::Integrity);
        }
        let file = retrying(&*self.vault.fs, || {
            self.vault.fs.open_read(&self.inner.path)
        })
        .map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                VaultError::Missing
            } else {
                VaultError::from_io(&error)
            }
        })?;
        let stream = PlainStream {
            file,
            key: &self.inner.key,
            key_id: self.inner.key_id,
            base_id: self.inner.base_id,
            objects: self.inner.objects.iter().copied().collect(),
            plain: Zeroizing::new(Vec::new()),
            offset: 0,
            next: 0,
        };
        Ok(Box::new(IrStagingReader {
            reader: BufReader::with_capacity(READ_BUFFER, stream),
            buffer: Vec::new(),
        }))
    }
}

/// IR 暂存文件的读端：逐行解密。实现 [`IrSpillReader`]。`R` 是解密后的明文流（`Send`：落库在消费循环的线程上）。
pub(crate) struct IrStagingReader<R> {
    reader: R,
    /// 已读出、还没交出的字节（上一行之后多读的部分留在下一次）。
    buffer: Vec<u8>,
}

impl<R: Read + Send> IrSpillReader for IrStagingReader<R> {
    /// 下一行（不含 `\n`）；读完返回 `None`。认证失败、行超长、读写错误为 [`VaultError::Integrity`]。
    fn next_line(&mut self) -> Result<Option<Vec<u8>>, VaultError> {
        loop {
            if let Some(end) = self.buffer.iter().position(|&byte| byte == b'\n') {
                if end > IR_STAGING_LINE_MAX {
                    return Err(VaultError::Integrity);
                }
                let line: Vec<u8> = self.buffer.drain(..end).collect();
                self.buffer.remove(0);
                return Ok(Some(line));
            }
            if self.buffer.len() > IR_STAGING_LINE_MAX {
                return Err(VaultError::Integrity);
            }
            let start = self.buffer.len();
            self.buffer.resize(start + LINE_READ, 0);
            match self.reader.read(&mut self.buffer[start..]) {
                Ok(0) => {
                    self.buffer.truncate(start);
                    return if start == 0 {
                        Ok(None)
                    } else {
                        Ok(Some(std::mem::take(&mut self.buffer)))
                    };
                }
                Ok(read) => self.buffer.truncate(start + read),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                    self.buffer.truncate(start)
                }
                Err(_) => return Err(VaultError::Integrity),
            }
        }
    }
}

/// 解密后的明文流：逐批解密 [`IrStaging`] 的暂存文件，一批的认证全部通过才把这一批的明文交给读端。
/// 内存里只有一批明文（通常 64 KiB；一行更长时是那一行），用后清零。
struct PlainStream<'a> {
    /// 只读打开的暂存文件（顺序读）。
    file: File,
    /// 密钥（借用 [`IrStaging`] 的那一份）。
    key: &'a Secret32,
    key_id: KeyId,
    base_id: ObjectId,
    /// 还没读的批次（密文字节数，明文字节数），按写入顺序。
    objects: VecDeque<(u64, u64)>,
    /// 当前这一批已认证的明文与已交出的偏移。
    plain: Zeroizing<Vec<u8>>,
    offset: usize,
    /// 下一个批次的序号（决定它的对象 ID）。
    next: usize,
}

impl Read for PlainStream<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.offset == self.plain.len() {
            let Some((stored, plain)) = self.objects.pop_front() else {
                return Ok(0);
            };
            let object_id = batch_object_id(&self.base_id, self.next);
            self.next += 1;
            let mut plain_buffer = Zeroizing::new(Vec::new());
            // 批次的明文长度是自己记下的，不会大得离谱；预分配到它，解密中途不再扩容（明文不留副本）
            plain_buffer
                .try_reserve_exact(usize::try_from(plain).unwrap_or(usize::MAX))
                .map_err(|_| memory_error())?;
            let mut sink = PlainSink {
                buffer: &mut plain_buffer,
                limit: usize::try_from(plain).unwrap_or(usize::MAX),
            };
            let key_id = self.key_id;
            let key = &self.key;
            let decrypted = object::decrypt_stream(
                (&mut self.file).take(stored),
                &mut sink,
                // 头部所指的密钥 ID 必须是自己写进去的那个：别的运行的文件、被换过的头部都解不开
                |header: &object::Header| (header.key_id() == key_id).then(|| object_key_from(key)),
                &object_id,
            );
            decrypted.map_err(|_| plaintext_error())?;
            if plain_buffer.len() as u64 != plain {
                return Err(plaintext_error());
            }
            self.plain = plain_buffer;
            self.offset = 0;
        }
        let available = self.plain.len() - self.offset;
        let copied = available.min(out.len());
        out[..copied].copy_from_slice(&self.plain[self.offset..self.offset + copied]);
        self.offset += copied;
        Ok(copied)
    }
}

/// 解密一批明文的接收端：按预期的明文长度预分配，超出预期长度即失败（不会把明文解到预期之外）。
struct PlainSink<'a> {
    buffer: &'a mut Zeroizing<Vec<u8>>,
    limit: usize,
}

impl io::Write for PlainSink<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > self.limit.saturating_sub(self.buffer.len()) {
            return Err(plaintext_error());
        }
        self.buffer.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 第 `index` 个对象的对象 ID：`SHA-256(基值 ‖ 序号)`，只作关联数据。
fn batch_object_id(base: &ObjectId, index: usize) -> ObjectId {
    let mut hasher = Sha256::new();
    hasher.update(base.0);
    hasher.update(u32::try_from(index).unwrap_or(u32::MAX).to_be_bytes());
    ObjectId(hasher.finalize().into())
}

/// 把一批明文封成一个对象追加到文件末尾（与对象文件同一构造），返回密文字节数。
fn seal_batch(
    file: &mut File,
    input: impl Read,
    key: &Secret32,
    key_id: KeyId,
    object_id: &ObjectId,
) -> Result<u64, VaultError> {
    let before = file
        .stream_position()
        .map_err(|error| VaultError::from_io(&error))?;
    let key = object_key_from(key);
    object::encrypt_stream(input, &mut *file, &key, key_id, object_id).map_err(
        |error| match error {
            object::Error::Io(error) => VaultError::from_io(&error),
            object::Error::Format(_) | object::Error::Integrity | object::Error::KeyUnavailable => {
                VaultError::Integrity
            }
        },
    )?;
    let after = file
        .stream_position()
        .map_err(|error| VaultError::from_io(&error))?;
    Ok(after - before)
}

/// 暂存文件的明文读不回来（认证失败、被截断、长度不符）：读端只给出固定文字，调用方归为 [`VaultError::Integrity`]。
fn plaintext_error() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "IR 暂存文件读不回来")
}

fn memory_error() -> io::Error {
    io::Error::new(io::ErrorKind::OutOfMemory, "IR 暂存批次分配失败")
}

fn io_other() -> VaultError {
    VaultError::Io {
        kind: io::ErrorKind::Other,
        os_code: None,
    }
}

/// 一个新的随机身份：密钥（32 字节）、密钥 ID（8 字节）、对象 ID 的基值（32 字节），一次取自系统随机数；
/// 取不到就失败（不降级），栈上的缓冲用后清零。
fn random_identity() -> Result<(Secret32, KeyId, ObjectId), VaultError> {
    let mut bytes = [0u8; 32 + object::KEY_ID_LEN + object::OBJECT_ID_LEN];
    let filled = getrandom::fill(&mut bytes).map_err(|_| io_other());
    let identity = filled.map(|()| {
        let mut key_id = [0u8; object::KEY_ID_LEN];
        key_id.copy_from_slice(&bytes[32..32 + object::KEY_ID_LEN]);
        let mut base = [0u8; object::OBJECT_ID_LEN];
        base.copy_from_slice(&bytes[32 + object::KEY_ID_LEN..]);
        (
            Secret32::new(bytes[..32].try_into().expect("前 32 字节")),
            KeyId(key_id),
            ObjectId(base),
        )
    });
    bytes.zeroize();
    identity
}

impl Drop for IrStaging<'_> {
    fn drop(&mut self) {
        if let Some(file) = self.inner.file.take() {
            let _ = file.unlock();
        }
        let fs: &dyn FsOps = &*self.vault.fs;
        let _ = retrying(fs, || fs.remove_file(&self.inner.path));
    }
}

impl Vault {
    /// 新建一个 IR 暂存文件（`staging/ir-<UUIDv7>.tmp`，持独占锁），生成只在内存里的随机密钥。
    /// `staging/` 不存在为 [`VaultError::ProjectGone`]（不重建目录）；建不了文件、取不到锁、随机数不可用为 `Io`。
    /// 返回的 [`IrStaging`] 丢弃即删除文件。
    pub(crate) fn open_ir_staging(&self) -> Result<IrStaging<'_>, VaultError> {
        for _ in 0..4 {
            // 先取随机数再建文件：取不到时不会留下没有密钥的空文件
            let (key, key_id, base_id) = random_identity()?;
            let id = uuid_v7().map_err(|_| io_other())?;
            let path = self
                .staging
                .join(format!("{IR_STAGING_PREFIX}{id}{STAGING_SUFFIX}"));
            let file = match self.fs.create_staging(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    return Err(VaultError::ProjectGone);
                }
                Err(error) => return Err(VaultError::from_io(&error)),
            };
            let mut staging = IrStaging {
                vault: self,
                inner: StagingInner {
                    path,
                    file: Some(file),
                    key,
                    key_id,
                    base_id,
                    objects: Vec::new(),
                    pending: Zeroizing::new(Vec::with_capacity(BATCH_BYTES)),
                    sealed: false,
                },
            };
            // 文件已经建出来了：无论成败，都交给 Drop 兜底删除
            match staging.inner.file.as_mut().expect("刚建").try_lock() {
                Ok(()) => return Ok(staging),
                // 刚建的文件拿不到锁：不可能发生；换个名字再来（丢弃时删除）
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(error)) => return Err(VaultError::from_io(&error)),
            }
        }
        Err(VaultError::Io {
            kind: io::ErrorKind::AlreadyExists,
            os_code: None,
        })
    }

    /// 清掉 `staging/` 里全部 IR 暂存（名称为 `ir-<UUIDv7>.tmp` 的普通文件，不看修改时间；不递归、不跟随链接；
    /// 别的程序正持锁写入的跳过），返回删除的个数。**只能在持有本项目的 `parse` 长操作时调用**（见 [`Vault::sweep_child_staging`]）。
    pub(crate) fn sweep_ir_staging(&self) -> std::io::Result<u64> {
        sweep_staging(&self.staging, IR_STAGING_PREFIX, None)
    }
}
