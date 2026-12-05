//! 按范围读取对象与子文件的“只暂存、成功时发布”（docs/specs/sandbox.md 第 9、10 节；切片 3 轨道 B 实现）。
//!
//! 只供沙箱的 broker 使用（`infra::sandbox`）：
//!
//! - [`Vault::open_ranged`]：每个任务开始时打开输入对象一次、持有到结束；worker 经 `read` 帧按需取数，
//!   [`RangedObject::read_at`] 只交出已通过认证的块的字节，并按“解密的块数 × 块大小”计费（[`ReadCharge`]）。
//!   这就是 ADR-0025 留给切片 3 的“带结束确认的读取”：截断由打开时的长度与末块检查发现。
//! - [`Vault::stage_stream`]：worker 回传的子文件边收边加密进 `staging/`，**不发布**；任务成功提交时才
//!   [`StagedObject::publish`]，任务失败、结果被放弃时丢弃 [`StagedObject`] 即删除暂存（`Drop`）。
//!
//! 解密的密码学部分在 `crypto::object` 的 [`object::open_ranged`] 与 [`RangedReader`]：按位置解密用 `aead-stream` 的
//! `StreamPrimitive::decrypt_in_place`（块序号与末块标志由库编入 nonce）；这里只负责打开文件、取密钥、归类错误与计费。
//! 错误一律不含路径、名称、密钥与明文（SEC-006、LOG-004）。
//!
//! # 暂存与清扫
//!
//! 子文件写入暂存期间持有独占锁（与导入相同）；写完、`sync_all` 之后释放锁并关闭文件，[`StagedObject`] 只记住临时名，
//! 不持有句柄（一个任务至多上万个子文件，不能各占一个句柄）。子文件暂存的名称是 `child-<UUIDv7>.tmp`
//! （[`CHILD_STAGING_PREFIX`]），导入开始时的清扫（[`Vault::sweep_staging`]）只认
//! `<UUIDv7>.tmp`，不论多旧都不碰它们；崩溃遗留的子文件暂存由解析的消费运行在开始时用 [`Vault::sweep_child_staging`]
//! 全部清掉（一个项目同时只有一个消费运行）。暂存文件若仍被外部删除，[`StagedObject::publish`] 返回
//! `Io { kind: NotFound }`，任务失败，不会发布不完整的对象。

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;

use zeroize::{Zeroize, Zeroizing};

use super::publish::{HashingReader, Staged, retrying};
use super::{
    CHILD_STAGING_PREFIX, Expect, Mode, STAGING_SUFFIX, Stored, Vault, VaultError, object_key_from,
};
use crate::infra::crypto::keystore::Secret32;
use crate::infra::crypto::object::{self, KeyId, ObjectId, RangedReader};
use crate::infra::ids::{HmacIds, uuid_v7};

// 冻结的约定：broker 在每个 worker 自己的线程里使用这两个类型，实现时要保持 `Send`。
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<RangedObject<'static>>();
    assert_send::<StagedObject<'static>>();
};

/// 一次 [`RangedObject::read_at`] 的计费（规范第 6.2 节“取数配额”、第 13 节的 `bytes_read`、`read_charged`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ReadCharge {
    /// 本次交出的明文字节数，恰为调用方给的 `out.len()`（尝试记录的 `bytes_read` 按它累计）。
    pub(crate) bytes: u64,
    /// 本次实际解密并认证的块数；命中最近一两块的缓存时不再解密，不计入。
    pub(crate) blocks: u32,
    /// 计入取数配额的字节数：`blocks × block_size`（尝试记录的 `read_charged` 按它累计；配额 `task.limits.read_quota` 也按它扣）。
    pub(crate) charged: u64,
}

/// 已打开、可按范围读取的对象（规范第 9 节）。不可 `Clone`；`Send`，broker 在该 worker 的写线程里使用。
///
/// 打开时已校验：头部合法（块大小取头部的值，范围按 crypto.md）；文件长度等于由库里记录的明文长度与块大小推出的密文长度；
/// 末块（按库里的长度算出序号、带末块标志）认证通过。明文只在内存里：缓存最近的两块，缓冲区用后清零，不写临时文件。
/// 打开时为认证末块解出的明文随即清零，不进缓存，所以第一次读末块也要计费。
pub(crate) struct RangedObject<'v> {
    /// 所属对象存储：密钥在打开时已交给解密器，这里只保留借用关系（对象存储不得先于它释放）。
    vault: PhantomData<&'v Vault>,
    /// 已打开的对象文件（Windows 上共享冲突按退避重试后打开）与末块已认证的解密器：持有打开时读到的头部、
    /// 库里记录的明文长度（越界检查与末块序号都以它为准，不以文件长度为准）、块大小（取自对象头部，crypto.md：12–20，
    /// v1 写入的是 16 即 64 KiB）与最近两块的明文缓存。
    reader: RangedReader<File>,
}

impl fmt::Debug for RangedObject<'_> {
    /// 只输出长度与块大小，不输出密钥、明文、对象 ID 与路径。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RangedObject")
            .field("plain_len", &self.plain_len())
            .field("block_size", &self.block_size())
            .finish_non_exhaustive()
    }
}

impl RangedObject<'_> {
    /// 块大小（字节），即取数的计费单位；作为 `worker.task.read_block` 交给 worker。
    pub(crate) fn block_size(&self) -> u32 {
        1u32 << self.reader.chunk_log2()
    }

    /// 库里记录的明文长度（字节）。
    pub(crate) fn plain_len(&self) -> u64 {
        self.reader.plain_len()
    }

    /// 从明文偏移 `offset` 起读满 `out`：解密覆盖所需范围的块（用加密库的按位置解密接口，不自行拼接 nonce），
    /// 只交出已认证的字节。返回本次计费。
    ///
    /// - `out.len()` 由调用方限制在单次取数上限（1 MiB）以内；为 0 时不读，计费为 0（偏移仍须不超过 `plain_len`）。
    /// - `offset + out.len()` 用不溢出的加法检查，溢出或超过 `plain_len`：[`VaultError::Io`]（`InvalidInput`，调用方的错误，
    ///   broker 在调用前已按 `task.input_len` 判过协议违规，这里只是兜底）。
    /// - 任何块认证失败（含打开之后文件被改动、截短）：[`VaultError::Integrity`]（任务失败、不可重试，原因 `integrity`）；
    ///   `out` 的内容此时作废（已清零），调用方不得交出；之后对这个对象的读取一律返回 `Integrity`。
    /// - 被别的程序占用：[`VaultError::Locked`]（原因 `locked`，可重试）。
    /// - 计费：在最近两块的缓存里的块不再解密、不计费；一次读取跨几块就按其中新解密的块数计，与请求的字节数无关
    ///   （读 1 字节也按整块计；同一块紧接着再读不计）。
    pub(crate) fn read_at(
        &mut self,
        offset: u64,
        out: &mut [u8],
    ) -> Result<ReadCharge, VaultError> {
        let blocks = self.reader.read_at(offset, out).map_err(map_ranged_error)?;
        Ok(ReadCharge {
            bytes: out.len() as u64,
            blocks,
            charged: u64::from(blocks) * u64::from(self.block_size()),
        })
    }
}

/// 已暂存、尚未发布的子文件（规范第 10 节）：密文在 `staging/<UUIDv7>.tmp`，内容的长度与 SHA-256 已与声明核对。
///
/// - 成功提交时 [`StagedObject::publish`]：与 [`Vault::store_stream`] 相同的发布协议（建分片目录、硬链接发布、目录 fsync）。
/// - 丢弃（任务失败、条件提交落空、运行中止、panic 展开）即删除暂存文件（字段 `staged` 的 `Drop`，尽力而为，
///   Windows 上共享冲突按退避重试）；崩溃遗留的由消费运行开始时的 [`Vault::sweep_child_staging`] 清理。
pub(crate) struct StagedObject<'v> {
    /// 所属对象存储。
    vault: &'v Vault,
    /// 发布用的对象 ID：`HMAC(项目 ID 密钥, 子文件明文的 SHA-256)`，由调用方算好传入。
    id: ObjectId,
    /// 暂存文件（`staging/<UUIDv7>.tmp`，已 `sync_all`、已关闭）。发布成功后临时名已删；未发布就丢弃时由它的 `Drop` 删除。
    staged: Staged<'v>,
    /// 密文文件长度。
    stored_len: u64,
    /// 加密用的密钥 ID。
    key_id: KeyId,
}

impl fmt::Debug for StagedObject<'_> {
    /// 不输出路径与对象 ID。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StagedObject")
            .field("stored_len", &self.stored_len)
            .finish_non_exhaustive()
    }
}

impl StagedObject<'_> {
    /// 发布为最终对象，返回与 [`Vault::store_stream`] 相同的 [`Stored`]。`mode` 的含义同 [`Mode`]（子文件用 [`Mode::Normal`]：
    /// 已有同 ID 的对象就沿用，`existed = true`，暂存文件丢弃——判重）。磁盘空间不足为 [`VaultError::StorageFull`]（原因
    /// `insufficient_space`，可重试）。发布是把已完整写好、已 `sync_all` 的暂存文件硬链接到最终路径，所以失败时不会留下
    /// 不完整的对象；暂存文件随 `self` 一起删除。
    pub(crate) fn publish(mut self, mode: Mode) -> Result<Stored, VaultError> {
        let (vault, id, stored_len, key_id) = (self.vault, self.id, self.stored_len, self.key_id);
        vault.publish_staged(&mut self.staged, &id, mode, stored_len, key_id)
    }
}

/// 不带哈希的 `child` 帧的匿名暂存（规范第 8.7 节，切片 5 起；ADR-0036 D65 第 2 点）：流式解出的大成员发送前算不出 SHA-256，
/// 对象 ID（`HMAC(项目 ID 密钥, SHA-256)`）也就派生不出来。核心先把它**匿名**暂存：每个暂存一把只在内存里的一次性随机密钥
/// （与 IR 暂存同一做法），加密的关联数据用暂存专用的标识（随机 32 字节），不是对象 ID；边收边算 SHA-256 与长度。收完后
/// [`AnonymousStaged::restore`] 转存成真正的子文件暂存对象。丢弃即删除暂存（同 [`StagedObject`]）。
pub(crate) struct AnonymousStaged<'v> {
    /// 所属对象存储。
    vault: &'v Vault,
    /// 暂存文件（`staging/child-<UUIDv7>.tmp`，已 `sync_all`、已关闭）。
    staged: AnonFile<'v>,
    /// 暂存专用的标识（加密时的关联数据）。
    staging_id: ObjectId,
    /// 密文文件长度。
    stored_len: u64,
    /// 加密用的密钥 ID（随机值）与密钥（随机值，只在内存里）。
    key_id: KeyId,
    key: Secret32,
    /// 收完之后核心重算的 SHA-256 与字节数：`ir-refs` 里的引用按它核对，对象 ID 由它派生。
    sha256: [u8; 32],
    size: u64,
}

// 冻结的约定：broker 在 worker 线程里使用它，实现时要保持 `Send`。
const _: () = {
    const fn assert_send<T: Send>() {}
    assert_send::<AnonymousStaged<'static>>();
};

impl fmt::Debug for AnonymousStaged<'_> {
    /// 不输出路径、标识与哈希。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnonymousStaged")
            .field("size", &self.size)
            .field("stored_len", &self.stored_len)
            .finish_non_exhaustive()
    }
}

impl<'v> AnonymousStaged<'v> {
    /// 核心重算的 SHA-256（`ir-refs.children[i].sha256` 必须等于它）。
    pub(crate) fn digest(&self) -> [u8; 32] {
        self.sha256
    }

    /// 转存：解密匿名暂存的内容，按 `HMAC(项目 ID 密钥, 重算的 SHA-256)` 派生对象 ID，用 [`Vault::stage_impl`] 重新加密成
    /// **正式的子文件暂存对象**（`Expect` 是重算的哈希与长度），返回 [`StagedObject`]——它与带哈希的子文件走同一条路：
    /// 任务提交的那个写事务里才发布，任务失败、被改派或 `ir-refs` 的哈希对不上时丢弃即删除。成功后匿名暂存删除；
    /// 失败（空间不足、暂存认证失败）同样删除，不留下半个对象。
    ///
    /// 规范第 8.7 节写的是“把暂存解密再加密写成真正的对象（转存）……删除暂存与转存”：这里转存的结果仍是暂存对象，
    /// 还没有发布，所以“删除转存”不需要去删一个已发布的对象。
    ///
    /// 解密在一个作用域线程里进行（`object::decrypt_stream` 是推着写的），明文经有界通道（至多 4 块）流给本线程的重新加密，
    /// 内存占用与子文件大小无关；明文块用后清零。
    pub(crate) fn restore(self, ids: &HmacIds) -> Result<StagedObject<'v>, VaultError> {
        let vault = self.vault;
        let AnonymousStaged {
            mut staged,
            staging_id,
            key_id,
            key,
            sha256,
            size,
            ..
        } = self;
        let id = ids.object_id(&sha256);
        let file = retrying(&*vault.fs, || vault.fs.open_read(&staged.path)).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                VaultError::Missing
            } else {
                VaultError::from_io(&error)
            }
        })?;
        let (tx, rx) = mpsc::sync_channel::<Zeroizing<Vec<u8>>>(RESTORE_CHANNEL_DEPTH);
        let expect = Expect { sha256, len: size };
        let transcoded = thread::scope(|scope| {
            let producer = thread::Builder::new()
                .name("clairmap-child-restore".into())
                .spawn_scoped(scope, move || {
                    let mut sink = ChannelSink { tx };
                    let decrypted = object::decrypt_stream(
                        file,
                        &mut sink,
                        // 头部所指的密钥 ID 必须是自己写进去的那个：别的暂存文件、被换过的头部都解不开。
                        |header: &object::Header| {
                            (header.key_id() == key_id).then(|| object_key_from(&key))
                        },
                        &staging_id,
                    );
                    decrypted.map_err(|_| ())
                })
                .map_err(|_| io_other())?;
            let written = vault.stage_impl(
                &id,
                ChannelSource { rx, pending: None },
                expect,
                CHILD_STAGING_PREFIX,
            );
            let produced = producer.join();
            match (written, produced) {
                (Ok(ok), Ok(Ok(len))) if len == size => Ok(ok),
                // 重新加密写失败（空间不足、对象存储的读写错误）：原样交出。
                (Err(error), Ok(Ok(_))) => Err(error),
                // 匿名暂存读不回来（认证失败、被截断、长度不符）：暂存写不完整或对不上。
                _ => Err(VaultError::Integrity),
            }
        });
        // 作用域线程已结束、读端已关闭：现在删匿名暂存（成功与失败都删；删不掉时留给下次运行的子文件暂存清扫）。
        staged.remove_now();
        let (staged_object, stored_len, new_key_id) = transcoded?;
        Ok(StagedObject {
            vault,
            id,
            staged: staged_object,
            stored_len,
            key_id: new_key_id,
        })
    }
}

/// 转存时明文块的有界通道深度（块至多 64 KiB）。
const RESTORE_CHANNEL_DEPTH: usize = 4;

/// 匿名暂存文件：`staging/child-<UUIDv7>.tmp`。写入期间持有独占锁；丢弃即删除（`Drop`，尽力而为，Windows 共享冲突按退避重试）。
/// 与 `publish::Staged` 同一套做法；这里另起一个是因为 [`AnonymousStaged`] 要记住路径以便转存时重新打开。
struct AnonFile<'v> {
    vault: &'v Vault,
    path: PathBuf,
    file: Option<File>,
    /// 仍由本结构负责删除（转存开始后文件已重新打开，交给 [`Staged`] 之外的 `Drop` 删除）。
    armed: bool,
}

impl<'v> AnonFile<'v> {
    /// 新建 `staging/child-<UUIDv7>.tmp` 并取得独占锁。`staging/` 不存在是 [`VaultError::ProjectGone`]，不会重建。
    fn create(vault: &'v Vault) -> Result<Self, VaultError> {
        for _ in 0..4 {
            let id = uuid_v7().map_err(|_| io_other())?;
            let path = vault
                .staging
                .join(format!("{CHILD_STAGING_PREFIX}{id}{STAGING_SUFFIX}"));
            match vault.fs.create_staging(&path) {
                Ok(file) => {
                    // 无论成败，文件已经建出来了：交给 Drop 兜底删除
                    let mut staged = AnonFile {
                        vault,
                        path,
                        file: Some(file),
                        armed: true,
                    };
                    match staged.file().try_lock() {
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
        self.file.as_mut().expect("暂存文件在写完前一直打开")
    }

    /// 释放锁并关闭文件。
    fn close(&mut self) {
        if let Some(file) = self.file.take() {
            let _ = file.unlock();
        }
    }

    /// 立即删除暂存文件（之后 `Drop` 不再删）。
    fn remove_now(&mut self) {
        self.close();
        if self.armed {
            self.armed = false;
            let fs = &*self.vault.fs;
            let _ = retrying(fs, || fs.remove_file(&self.path));
        }
    }
}

impl Drop for AnonFile<'_> {
    fn drop(&mut self) {
        self.close();
        if self.armed {
            let fs = &*self.vault.fs;
            let _ = retrying(fs, || fs.remove_file(&self.path));
        }
    }
}

/// 解密线程的写端：每块明文拷进 `Zeroizing` 缓冲后经有界通道交给重新加密的一侧。
struct ChannelSink {
    tx: mpsc::SyncSender<Zeroizing<Vec<u8>>>,
}

impl Write for ChannelSink {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut chunk = Zeroizing::new(Vec::new());
        chunk
            .try_reserve_exact(data.len())
            .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        chunk.extend_from_slice(data);
        self.tx.send(chunk).map_err(|_| broken_pipe())?;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 重新加密一侧的读端：通道断开（解密结束或失败）即 EOF。
///
/// 一次读可以只取走一块的一部分：重新加密一侧按自己的块大小读（凑满一块再读 1 字节判断有没有更多），给的缓冲常常比解出来的
/// 块小；剩下的留在 `pending` 里下一次再给（随本结构一起清零）。切片 5 第四轮之前这里把“放不下”当成错误，大于 64 KiB + 1 字节的
/// 不带哈希的子文件转存一律失败（`broken_pipe`），容器任务随之以 `internal` 失败。
struct ChannelSource {
    rx: mpsc::Receiver<Zeroizing<Vec<u8>>>,
    /// 收到但还没读完的块与读到的位置。
    pending: Option<(Zeroizing<Vec<u8>>, usize)>,
}

impl Read for ChannelSource {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            if let Some((chunk, pos)) = &mut self.pending {
                let n = out.len().min(chunk.len() - *pos);
                out[..n].copy_from_slice(&chunk[*pos..*pos + n]);
                *pos += n;
                if *pos == chunk.len() {
                    self.pending = None;
                }
                return Ok(n);
            }
            match self.rx.recv() {
                Ok(chunk) => self.pending = Some((chunk, 0)),
                Err(_) => return Ok(0),
            }
        }
    }
}

fn broken_pipe() -> io::Error {
    io::Error::from(io::ErrorKind::BrokenPipe)
}

fn io_other() -> VaultError {
    VaultError::Io {
        kind: io::ErrorKind::Other,
        os_code: None,
    }
}

/// 加密过程的错误归类（同 `publish` 里的那一份）：输入流读失败是 `SourceRead`，其余读写错误按对象存储自己的归类，
/// 格式、认证与缺密钥是完整性失败。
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

/// 一个新的随机身份：密钥（32 字节）、密钥 ID（8 字节）、暂存专用的标识（32 字节），一次取自系统随机数；
/// 取不到就失败（不降级），栈上的缓冲用后清零。
fn random_identity() -> Result<(Secret32, KeyId, ObjectId), VaultError> {
    let mut bytes = [0u8; 32 + object::KEY_ID_LEN + object::OBJECT_ID_LEN];
    let filled = getrandom::fill(&mut bytes).map_err(|_| io_other());
    let identity = filled.map(|()| {
        let mut key_id = [0u8; object::KEY_ID_LEN];
        key_id.copy_from_slice(&bytes[32..32 + object::KEY_ID_LEN]);
        let mut staging_id = [0u8; object::OBJECT_ID_LEN];
        staging_id.copy_from_slice(&bytes[32 + object::KEY_ID_LEN..]);
        (
            Secret32::new(bytes[..32].try_into().expect("前 32 字节")),
            KeyId(key_id),
            ObjectId(staging_id),
        )
    });
    bytes.zeroize();
    identity
}

impl super::Vault {
    /// 不带哈希地暂存一个子文件（[`AnonymousStaged`]）：最多读 `size + 1` 字节，读到的字节数必须恰好是 `size`
    /// （不等是 [`VaultError::SourceChanged`]，broker 映射为 `protocol_violation`），读 `input` 失败为 [`VaultError::SourceRead`]，
    /// 写满为 [`VaultError::StorageFull`]，随机数不可用为 `Io`。任何失败都已删除暂存文件。
    ///
    /// 密钥、密钥 ID 与关联数据都是这个暂存专用的随机值（见 [`AnonymousStaged`]），所以这份密文既不是任何对象，
    /// 也解不开别的暂存或对象；边收边算 SHA-256 与长度，收完后由 [`AnonymousStaged::restore`] 转存。
    pub(crate) fn stage_anonymous<R: Read>(
        &self,
        input: R,
        size: u64,
    ) -> Result<AnonymousStaged<'_>, VaultError> {
        // 先取随机数再建文件：取不到时不会留下没有密钥的空文件
        let (key, key_id, staging_id) = random_identity()?;
        let mut staged = AnonFile::create(self)?;
        let mut reader = HashingReader::new(input.take(size.saturating_add(1)));
        let encrypted = object::encrypt_stream(
            &mut reader,
            staged.file(),
            &object_key_from(&key),
            key_id,
            &staging_id,
        );
        let source_error = reader.error();
        let (digest, counted) = reader.finish();
        let plaintext_len = encrypted.map_err(|error| map_encrypt_error(error, source_error))?;
        if plaintext_len != size || counted != size {
            return Err(VaultError::SourceChanged);
        }
        self.fs
            .sync_file(staged.file())
            .map_err(|error| VaultError::from_io(&error))?;
        let stored_len = staged
            .file()
            .metadata()
            .map_err(|error| VaultError::from_io(&error))?
            .len();
        staged.close();
        Ok(AnonymousStaged {
            vault: self,
            staged,
            staging_id,
            stored_len,
            key_id,
            key,
            sha256: digest,
            size,
        })
    }

    /// 打开对象供按范围读取（规范第 9 节）。`plain_len` 是库里记录的明文长度。
    ///
    /// 打开时校验头部、文件长度与末块，任一不过为 [`VaultError::Integrity`]；文件不存在为 [`VaultError::Missing`]
    /// （两者都按 `integrity` 处理）；被占用为 [`VaultError::Locked`]。
    pub(crate) fn open_ranged(
        &self,
        id: &ObjectId,
        plain_len: u64,
    ) -> Result<RangedObject<'_>, VaultError> {
        let file = self.open_object(id)?;
        let meta = file
            .metadata()
            .map_err(|error| VaultError::from_io(&error))?;
        if !meta.is_file() {
            return Err(VaultError::Integrity);
        }
        let reader = object::open_ranged(
            file,
            meta.len(),
            plain_len,
            |header| self.key_for(header),
            id,
        )
        .map_err(map_ranged_error)?;
        Ok(RangedObject {
            vault: PhantomData,
            reader,
        })
    }

    /// 把子文件边读边加密进暂存区，**不发布**（规范第 10 节）。
    ///
    /// - `input` 是 worker 回传的数据帧拼成的流（不可信）；最多读 `expect.len + 1` 字节。
    /// - 读完重算的长度与 SHA-256 必须等于 `expect`（`child` 帧声明的 `size` 与 `sha256`），否则删除暂存、返回
    ///   [`VaultError::SourceChanged`]（broker 映射为 `protocol_violation`）。读 `input` 失败为 [`VaultError::SourceRead`]。
    /// - `id` 必须是 `HMAC(项目 ID 密钥, expect.sha256)`，这里无法验证。它由声明的哈希派生、在加密前已知（ADR-0025 第 3 节），
    ///   所以一遍完成：与导入第二遍（[`Vault::store_stream`]）的第 1–4 步是同一段代码（暂存持锁、边读边加密边重算、比对、
    ///   `sync_all`）。
    /// - 可用空间在 broker 收到 `child` 帧时已按声明的 `size` 预检；写入中途写满为 [`VaultError::StorageFull`]。
    /// - 任何失败都已删除暂存文件。成功返回的 [`StagedObject`] 不持有句柄与锁（见模块文档“暂存与清扫”）。
    pub(crate) fn stage_stream<R: Read>(
        &self,
        id: &ObjectId,
        input: R,
        expect: Expect,
    ) -> Result<StagedObject<'_>, VaultError> {
        let (staged, stored_len, key_id) =
            self.stage_impl(id, input, expect, CHILD_STAGING_PREFIX)?;
        Ok(StagedObject {
            vault: self,
            id: *id,
            staged,
            stored_len,
            key_id,
        })
    }
}

/// 按范围读取的错误归类：格式、认证、缺密钥都是完整性失败；读写错误按对象存储自己的读写错误归类
/// （共享冲突、锁冲突为 [`VaultError::Locked`]；越界请求为 `Io { kind: InvalidInput }`）。
fn map_ranged_error(error: object::Error) -> VaultError {
    match error {
        object::Error::Io(error) => VaultError::from_io(&error),
        object::Error::Format(_) | object::Error::Integrity | object::Error::KeyUnavailable => {
            VaultError::Integrity
        }
    }
}
