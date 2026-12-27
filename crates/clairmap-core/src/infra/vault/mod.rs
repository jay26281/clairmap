//! 加密对象存储（ADR-0025、ADR-0032；docs/specs/crypto.md 第 5、6 节；SEC-004、SEC-006、SEC-011，ING-003）。
//!
//! # 布局
//!
//! ```text
//! <项目目录>/
//!   objects/ab/cd/<64 位十六进制对象 ID>   最终对象（ADR-0025 v1：39 字节头部 + 64 KiB 块）
//!   staging/<UUIDv7>.tmp                   暂存（只含密文），写入期间持有独占锁
//! ```
//!
//! 对象 ID = HMAC-SHA256(项目 ID 密钥, SHA-256(明文))（[`HmacIds::object_id`](crate::infra::ids::HmacIds::object_id)）：
//! 目录与文件名里没有明文哈希、没有原文件名。暂存在 `objects/` 之外，项目大小与销毁清单只统计 `objects/`。
//!
//! # 写入协议（[`Vault::store_stream`]）
//!
//! 1. 在 `staging/` 新建临时文件（`create_new`）并 `try_lock` 独占，写入期间持有；
//! 2. 边读边加密，同时用 [`HashingReader`] 重算 SHA-256 与字节数；
//! 3. 它们必须等于调用方给的 [`Expect`]，否则删临时文件、返回 [`VaultError::SourceChanged`]（源文件在两遍读取之间变了）；
//! 4. `sync_all`；
//! 5. 建分片目录（非递归；已建目录缓存）：新建的目录自下而上 fsync 其父目录，之后才发布；
//! 6. 发布用**硬链接**（与 `keystore/files.rs` 的 `publish_with` 同一机制）：成功后删临时名；目标已存在则 [`Mode::Normal`]
//!    返回 `existed = true`（永不覆盖），[`Mode::Replace`] 先删（坏的）对象再链接。文件系统不支持硬链接（FAT、exFAT、部分 FUSE）才降级为
//!    检查后 `rename`，此时发布不原子（内容等价，只影响并发读者）。Windows 共享冲突与拒绝访问（杀毒软件扫描新文件是常见原因）
//!    按 20 / 50 / 100 / 250 / 500 ms 重试；
//! 7. Unix 对最终父目录 fsync。Windows 没有目录 fsync，依赖 NTFS / ReFS 的元数据日志；FAT 类卷不保证；
//! 8. 任何失败都尽力删除临时文件。
//!
//! 调用方（导入流水线）的数据库提交一定在这之后，所以崩溃或断电最多留下暂存文件与孤儿对象（库里没有行的完整对象）。
//! “库里有行则对象在盘上”靠调用方的续导复核与 `check` 保证，不靠这里。
//!
//! 暂存文件的锁在发布前释放（Windows 的锁是强制的，持锁期间读者读不了发布后的同一个文件）；释放到链接之间只有几毫秒，
//! 而清扫只处理修改时间早于阈值的文件，所以不会误删。
//!
//! # 读取
//!
//! 只提供“成功才交出明文”的 [`Vault::read_to_vec`] 与不保留明文的 [`Vault::verify`]；流式读取只在测试里存在
//! （ADR-0025 要求出错时丢弃已输出内容，不能只靠文档约束）。沙箱 broker 用的“带结束确认的读取”是按范围读取
//! [`Vault::open_ranged`]，子文件用“只暂存、成功时发布”的 [`Vault::stage_stream`]（`ranged.rs`，切片 3）。
//!
//! # 错误
//!
//! [`VaultError`] 的变体不含路径、名称与密钥；`Display` 同样不含。`StorageFull`、`ProjectGone` 与 `Locked` 单独分类：
//! 第一个提示用户腾空间后重跑，第二个说明项目目录或 `project.key` 已不在（此时**不重建目录**），
//! 第三个是对象文件被别的程序占用（Windows 的共享冲突、锁冲突，重试后仍冲突）：既不是损坏也不是缺失，稍后重跑即可。

mod ir_staging;
mod publish;
mod ranged;
mod scan;
#[cfg(test)]
mod tests;

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use self::publish::{DirCache, FsOps, RealFs, create_dir_once, is_lock_conflict, retrying};
use crate::infra::crypto::keystore::derive::hex_encode;
use crate::infra::crypto::keystore::{PROJECT_KEY_FILE, ProjectKeys, Secret32};
use crate::infra::crypto::object::{self, Header, KeyId, ObjectId, ObjectKey};

pub(crate) use self::ir_staging::IrStaging;
#[allow(unused_imports)]
pub(crate) use self::publish::{HashOutcome, HashingReader, hash_stream};
#[allow(unused_imports)]
pub(crate) use self::ranged::{RangedObject, ReadCharge, StagedObject};

/// 项目目录下存放最终对象的目录名。
pub(crate) const OBJECTS_DIR: &str = "objects";
/// 项目目录下存放暂存文件的目录名。
pub(crate) const STAGING_DIR: &str = "staging";
/// 暂存文件的扩展名（含点）；名称是 `<UUIDv7>.tmp`。
pub(crate) const STAGING_SUFFIX: &str = ".tmp";
/// 子文件暂存（[`Vault::stage_stream`]）的名称前缀：`child-<UUIDv7>.tmp`。导入的清扫（[`Vault::sweep_staging`]）只认
/// `<UUIDv7>.tmp`，所以一律不碰它们；它们只由 [`Vault::sweep_child_staging`] 清理。
pub(crate) const CHILD_STAGING_PREFIX: &str = "child-";
/// IR 暂存（`Vault::open_ir_staging`，ADR-0035 D54 第 3 点）的名称前缀：`ir-<UUIDv7>.tmp`；由 `Vault::sweep_ir_staging` 清理。
pub(crate) const IR_STAGING_PREFIX: &str = "ir-";

/// 对象存储的错误。变体不含路径、名称与密钥，`Display` 也不含（SEC-006、LOG-004）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VaultError {
    /// 项目目录、`project.key`、`objects/` 或 `staging/` 已不存在：项目被删除或目录被破坏。**不会重建目录。**
    ProjectGone,
    /// 磁盘空间或配额不足。腾出空间后重跑即可，已写入的内容不受影响。
    StorageFull,
    /// 对象存储自己的文件读写失败（暂存、发布、读取对象）。`os_code` 是系统错误码（Windows 的 `GetLastError`、Unix 的 errno）。
    /// 被别的程序占用（Windows 共享冲突 32、锁冲突 33）不在这里，见 [`VaultError::Locked`]。
    Io {
        kind: io::ErrorKind,
        os_code: Option<i32>,
    },
    /// 读取调用方给的输入流失败（源文件读不了）。与 [`VaultError::Io`] 分开，因为它是条目级失败，而不是存储故障；
    /// `os_code` 用来区分 Windows 的共享冲突（32、33）。
    SourceRead {
        kind: io::ErrorKind,
        os_code: Option<i32>,
    },
    /// 输入的长度或 SHA-256 与第一遍不一致：源文件在两遍读取之间被改动。没有对象被发布，暂存文件已删除。
    SourceChanged,
    /// 完整性检查失败：对象损坏、被截断、被改名（对象 ID 不符）、被篡改，或头部不合法、密钥不认识。
    Integrity,
    /// 对象文件不存在。
    Missing,
    /// 对象明文超过调用方给定的上限（[`Vault::read_to_vec`]）。
    TooLarge,
    /// 文件被别的程序占用：Windows 的共享冲突（32）与锁冲突（33），已按退避重试仍然冲突（杀毒软件、搜索索引、备份程序扫描
    /// 文件时常见）。**不是损坏，也不是缺失**，所以调用方不得据此重写或删除对象，按条目级失败处理，之后重跑即可。
    /// 只在 Windows 上出现（Unix 没有强制的共享模式）。
    Locked,
}

/// 查询途中要读对象的原文。
impl From<VaultError> for super::db::SqlError {
    fn from(error: VaultError) -> Self {
        Self::reading_file(match error {
            // 坏了、不见了：和库里的记录对不上。
            VaultError::Integrity | VaultError::Missing => return Self::row_shape(0),
            VaultError::TooLarge => io::ErrorKind::FileTooLarge,
            VaultError::Locked => io::ErrorKind::ResourceBusy,
            VaultError::StorageFull => io::ErrorKind::StorageFull,
            VaultError::ProjectGone => io::ErrorKind::NotFound,
            VaultError::Io { kind, .. } | VaultError::SourceRead { kind, .. } => kind,
            VaultError::SourceChanged => io::ErrorKind::Other,
        })
    }
}

impl VaultError {
    /// 把对象存储自己的读写错误归类：磁盘与配额不足、被别的程序占用（Windows 共享冲突、锁冲突）各单独一类。
    pub(crate) fn from_io(error: &io::Error) -> Self {
        if is_lock_conflict(error) {
            return Self::Locked;
        }
        match error.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::StorageFull,
            kind => Self::Io {
                kind,
                os_code: error.raw_os_error(),
            },
        }
    }

    /// 把读取输入流的错误归类。
    pub(crate) fn source_read(error: &io::Error) -> Self {
        Self::SourceRead {
            kind: error.kind(),
            os_code: error.raw_os_error(),
        }
    }
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProjectGone => f.write_str("项目目录或密钥文件已不存在（项目可能已被删除）"),
            Self::StorageFull => f.write_str("磁盘空间不足，无法写入对象"),
            Self::Io { kind, os_code } => {
                write!(f, "对象存储读写失败（{kind}")?;
                match os_code {
                    Some(code) => write!(f, "，系统错误码 {code}）"),
                    None => f.write_str("）"),
                }
            }
            Self::SourceRead { kind, os_code } => {
                write!(f, "读取源数据失败（{kind}")?;
                match os_code {
                    Some(code) => write!(f, "，系统错误码 {code}）"),
                    None => f.write_str("）"),
                }
            }
            Self::SourceChanged => f.write_str("源数据在读取过程中发生了变化"),
            Self::Integrity => f.write_str("对象完整性检查失败（损坏、被篡改或与 ID 不符）"),
            Self::Missing => f.write_str("对象文件不存在"),
            Self::TooLarge => f.write_str("对象明文超过调用方给定的上限"),
            Self::Locked => f.write_str("对象文件被其他程序占用（共享冲突），稍后重试"),
        }
    }
}

impl std::error::Error for VaultError {}

/// 发布时遇到同名对象怎么办。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// 已存在就不动它，返回 `existed = true`。永不覆盖。
    Normal,
    /// 先删掉已有的（坏的）对象再发布。只用于调用方已确认已有对象缺失或损坏的情形。
    Replace,
}

/// 调用方第一遍读取得到的明文哈希与长度；写入时重算并比对。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Expect {
    pub(crate) sha256: [u8; 32],
    pub(crate) len: u64,
}

impl fmt::Debug for Expect {
    /// 不输出哈希：明文哈希只存在于加密库里。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Expect")
            .field("len", &self.len)
            .finish_non_exhaustive()
    }
}

/// 一次写入的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stored {
    /// 本次写入的密文文件长度（同一明文长度的密文长度固定）。
    pub(crate) stored_len: u64,
    /// 为真表示目标已经存在（别的线程或进程先发布了），本次的暂存文件已丢弃，没有覆盖任何东西。
    pub(crate) existed: bool,
    /// 本次写入使用的密钥 ID（`existed` 时已有对象的头部可能不同，用 [`Vault::check_cheap`] 取实际值）。
    pub(crate) key_id: KeyId,
}

/// [`Vault::check_cheap`] 的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Health {
    /// 文件存在、头部合法、长度与大小吻合；`KeyId` 取自对象头部。不保证内容未被篡改（那要 [`Vault::verify`]）。
    Ok(KeyId),
    /// 对象文件不存在。
    Missing,
    /// 文件在，但不是合法的对象（头部不对、长度与大小不符、不是普通文件、读不了）。
    Damaged,
    /// 文件被别的程序占用（Windows 共享冲突、锁冲突，重试后仍冲突）：既不能说它健康，也不能说它损坏。
    /// 调用方不得为此重写对象；导入按条目级失败（`locked`）处理，之后重跑即可。
    Locked,
}

/// 一个项目的对象存储。线程安全：多个线程可以共用一个 `&Vault` 并发写入与读取。
pub(crate) struct Vault {
    project_dir: PathBuf,
    objects: PathBuf,
    staging: PathBuf,
    /// 密钥 ID → 对象密钥。现在只有一把（第一项是写入用的当前密钥）；DEK 轮换（SEC-010）时扩展。
    keys: Vec<(KeyId, Secret32)>,
    /// 已经建好的分片目录。
    dirs: Mutex<DirCache>,
    fs: Arc<dyn FsOps>,
}

impl fmt::Debug for Vault {
    /// 不输出路径与密钥。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vault").finish_non_exhaustive()
    }
}

impl Vault {
    /// 打开项目的对象存储。项目目录与 `project.key` 必须存在（否则 [`VaultError::ProjectGone`]，**不会创建项目目录**）；
    /// 用**非递归**的 `create_dir` 补建 `objects/` 与 `staging/`。
    pub(crate) fn open(project_dir: &Path, keys: &ProjectKeys) -> Result<Vault, VaultError> {
        Self::open_with(project_dir, keys, Arc::new(RealFs))
    }

    /// 在不建目录的情况下读取经认证的已存对象。仅供已持有项目密钥的窄读入口调用。
    pub(crate) fn read_existing(
        project_dir: &Path,
        keys: &ProjectKeys,
        id: &ObjectId,
        max_len: usize,
    ) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        Self {
            project_dir: project_dir.to_path_buf(),
            objects: project_dir.join(OBJECTS_DIR),
            staging: project_dir.join(STAGING_DIR),
            keys: vec![(KeyId(keys.dek_id_bytes()), keys.object_key())],
            dirs: Mutex::new(DirCache::default()),
            fs: Arc::new(RealFs),
        }
        .read_to_vec(id, max_len)
    }

    /// 同 [`Vault::open`]，可以换文件系统操作（测试注入故障与记录调用顺序）。
    fn open_with(
        project_dir: &Path,
        keys: &ProjectKeys,
        fs: Arc<dyn FsOps>,
    ) -> Result<Vault, VaultError> {
        let key_path = project_dir.join(PROJECT_KEY_FILE);
        match fs::metadata(&key_path) {
            Ok(meta) if meta.is_file() => {}
            Ok(_) => {
                return Err(VaultError::Io {
                    kind: io::ErrorKind::Other,
                    os_code: None,
                });
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(VaultError::ProjectGone);
            }
            Err(error) => return Err(VaultError::from_io(&error)),
        }
        let objects = project_dir.join(OBJECTS_DIR);
        let staging = project_dir.join(STAGING_DIR);
        let created_objects = create_dir_once(&*fs, &objects)?;
        let created_staging = create_dir_once(&*fs, &staging)?;
        if created_objects || created_staging {
            fs.sync_dir(project_dir)
                .map_err(|error| VaultError::from_io(&error))?;
        }
        Ok(Vault {
            project_dir: project_dir.to_path_buf(),
            objects,
            staging,
            keys: vec![(KeyId(keys.dek_id_bytes()), keys.object_key())],
            dirs: Mutex::new(DirCache::default()),
            fs,
        })
    }

    /// 流式写入：从 `input` 读出明文，加密成对象并发布为 `id`（协议见模块文档）。
    ///
    /// `expect` 是调用方第一遍读取算出的 SHA-256 与长度；最多读取 `expect.len + 1` 个字节（源文件变长时多出的一个字节会让
    /// 比对失败，而不会无界读取）。`id` 必须是 `HMAC(项目 ID 密钥, expect.sha256)`，这里无法验证，错的 ID 只会得到一个读不出来的对象。
    pub(crate) fn store_stream<R: Read>(
        &self,
        id: &ObjectId,
        input: R,
        expect: Expect,
        mode: Mode,
    ) -> Result<Stored, VaultError> {
        self.store_impl(id, input, expect, mode)
    }

    /// 写入内存里的明文（笔记等小对象）。哈希与长度由这里按 `bytes` 重算，其余同 [`Vault::store_stream`]。
    pub(crate) fn store_bytes(
        &self,
        id: &ObjectId,
        bytes: &[u8],
        mode: Mode,
    ) -> Result<Stored, VaultError> {
        let expect = Expect {
            sha256: Sha256::digest(bytes).into(),
            len: bytes.len() as u64,
        };
        self.store_impl(id, bytes, expect, mode)
    }

    /// 便宜的健康检查：对象文件存在、头部合法、由密文长度推出的明文长度等于 `size`。只读 39 字节头部与一次元数据。
    ///
    /// 不解密，所以发现不了改了内容而长度不变的篡改（那要 [`Vault::verify`]）。`key_id` 取自对象头部。
    /// 被别的程序占用（Windows 共享冲突、锁冲突，重试后仍冲突）是 [`Health::Locked`]，**不当作损坏**；
    /// 其余读不了的情形（权限等）按 [`Health::Damaged`] 处理：调用方会重写，重写失败会得到明确的错误。
    pub(crate) fn check_cheap(&self, id: &ObjectId, size: u64) -> Health {
        let mut file = match self.open_object(id) {
            Ok(file) => file,
            Err(VaultError::Missing) => return Health::Missing,
            Err(VaultError::Locked) => return Health::Locked,
            Err(_) => return Health::Damaged,
        };
        let Ok(meta) = file.metadata() else {
            return Health::Damaged;
        };
        if !meta.is_file() {
            return Health::Damaged;
        }
        let header = match object::read_header(&mut file) {
            Ok(header) => header,
            // 读头部时遇到别的进程加的字节范围锁（锁冲突 33）：同样是占用，不是损坏
            Err(object::Error::Io(error)) if is_lock_conflict(&error) => return Health::Locked,
            Err(_) => return Health::Damaged,
        };
        if object::plaintext_len_hint(meta.len(), header.chunk_log2()) == Some(size) {
            Health::Ok(header.key_id())
        } else {
            Health::Damaged
        }
    }

    /// 解密整个对象到内存。认证全部通过才交出明文（出错时已解出的部分在丢弃时清零）；明文超过 `max_len` 返回
    /// [`VaultError::TooLarge`]（此时尚未校验完整个对象）。只用于小对象（笔记、元数据）；大对象不要整个读进内存。
    // 暂无非测试调用方：切片 3（解析）读取小对象时接入；`crypto::object::decrypt_to_vec` 随它放行
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn read_to_vec(
        &self,
        id: &ObjectId,
        max_len: usize,
    ) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        let file = self.open_object(id)?;
        object::decrypt_to_vec(file, |header| self.key_for(header), id, max_len)
            .map_err(map_decrypt_error)
    }

    /// 完整校验一个对象（解密并认证每个块，不保留明文），返回明文字节数。损坏、截断、改名（对象 ID 不符）都返回
    /// [`VaultError::Integrity`]，文件不存在返回 [`VaultError::Missing`]。
    pub(crate) fn verify(&self, id: &ObjectId) -> Result<u64, VaultError> {
        let file = self.open_object(id)?;
        object::verify_stream(file, |header| self.key_for(header), id).map_err(map_decrypt_error)
    }

    /// 完整校验一个对象（同 [`Vault::verify`]），同时流式算出明文的 SHA-256（不保留明文），返回（明文字节数，SHA-256）。
    /// 一致性检查的深度模式用它核对库里记录的哈希与大小；错误分类同 [`Vault::verify`]。
    pub(crate) fn verify_digest(&self, id: &ObjectId) -> Result<(u64, [u8; 32]), VaultError> {
        let file = self.open_object(id)?;
        let mut sink = Sha256Sink(Sha256::new());
        let len = object::decrypt_stream(file, &mut sink, |header| self.key_for(header), id)
            .map_err(map_decrypt_error)?;
        Ok((len, sink.0.finalize().into()))
    }

    /// 清扫 `staging/` 里崩溃遗留的暂存文件：只处理名称为 `<UUID>.tmp`、修改时间不晚于 `older_than` 之前的普通文件
    /// （不递归、不跟随链接），先 `try_lock` 成功才删（别的进程仍在写的暂存文件拿不到锁）。返回删除的个数。
    /// 导入开始时做一次（`STAGING_STALE = 60 秒`：拿得到锁已经证明没有写入者，修改时间门槛只是第二道防线）。
    /// 子文件暂存（`child-<UUIDv7>.tmp`）不在清扫范围内，不论多旧（见 [`Vault::sweep_child_staging`]）。
    pub(crate) fn sweep_staging(&self, older_than: Duration) -> io::Result<u64> {
        scan::sweep_staging(&self.staging, "", Some(older_than))
    }

    /// 清掉 `staging/` 里全部子文件暂存（名称为 `child-<UUIDv7>.tmp` 的普通文件，不看修改时间；不递归、不跟随链接；
    /// 别的程序正持锁写入的跳过），返回删除的个数。`staging/` 读不了返回错误（`io::Error` 不含路径）。
    ///
    /// **前提：只能在持有本项目的 `parse` 长操作时调用**，即由解析的消费运行在开始时调用一次。规范第 14.1 节规定一个项目
    /// 同时只有一个消费运行（`parse` 长操作独占），所以此刻残留的子文件暂存一定是上次运行中断（崩溃、断电、被杀）留下的，
    /// 没有任何活着的 [`StagedObject`] 指向它们，可以全清。在别的时机调用会删掉正在等待提交的子文件，让那些任务的发布失败
    /// （发布返回 `Io { kind: NotFound }`，不会产生不完整的对象）。
    pub(crate) fn sweep_child_staging(&self) -> io::Result<u64> {
        scan::sweep_staging(&self.staging, CHILD_STAGING_PREFIX, None)
    }

    /// 惰性遍历 `objects/` 下的全部对象 ID（名称与分片目录吻合的普通文件；其余条目忽略）。
    /// 读不了某个目录时产出一个 `Err` 后继续；`objects/` 读不了则产出一个 `Err` 就结束。
    pub(crate) fn scan_ids(&self) -> impl Iterator<Item = io::Result<ObjectId>> + '_ {
        scan::IdScan::new(&self.objects)
    }

    /// 项目是否还在：`project.key`、`objects/`、`staging/` 都存在。导入每组提交前调用，缺失即 [`VaultError::ProjectGone`]
    /// （导入进程内存里还有密钥，Unix 上项目目录被删之后库文件仍可写，所以不能只靠数据库写入失败来发现）。
    pub(crate) fn check_alive(&self) -> Result<(), VaultError> {
        let key_path = self.project_dir.join(PROJECT_KEY_FILE);
        for (path, want_dir) in [
            (&key_path, false),
            (&self.objects, true),
            (&self.staging, true),
        ] {
            match fs::metadata(path) {
                Ok(meta) if meta.is_dir() == want_dir => {}
                Ok(_) => {
                    return Err(VaultError::Io {
                        kind: io::ErrorKind::Other,
                        os_code: None,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    return Err(VaultError::ProjectGone);
                }
                Err(error) => return Err(VaultError::from_io(&error)),
            }
        }
        Ok(())
    }

    /// 对象文件的路径 `objects/ab/cd/<64 位十六进制>`。
    fn object_path(&self, id: &ObjectId) -> PathBuf {
        self.objects
            .join(hex_encode(&id.0[0..1]))
            .join(hex_encode(&id.0[1..2]))
            .join(hex_encode(&id.0))
    }

    /// 测试：对象文件的路径（篡改、删除对象以模拟损坏与掉电）。
    #[cfg(test)]
    pub(crate) fn object_path_for_tests(&self, id: &ObjectId) -> PathBuf {
        self.object_path(id)
    }

    /// 测试：流式解密到 `out`。出错时 `out` 里已有的内容必须丢弃（见 `object::decrypt_stream`）；生产代码没有这个接口。
    #[cfg(test)]
    pub(crate) fn read_stream_for_tests<W: io::Write>(
        &self,
        id: &ObjectId,
        out: W,
    ) -> Result<u64, VaultError> {
        let file = self.open_object(id)?;
        object::decrypt_stream(file, out, |header| self.key_for(header), id)
            .map_err(map_decrypt_error)
    }

    /// 打开对象文件读取（Windows 上共享冲突与拒绝访问按退避重试）。不存在返回 [`VaultError::Missing`]。
    fn open_object(&self, id: &ObjectId) -> Result<File, VaultError> {
        let path = self.object_path(id);
        retrying(&*self.fs, || self.fs.open_read(&path)).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                VaultError::Missing
            } else {
                VaultError::from_io(&error)
            }
        })
    }

    /// 头部所指密钥 ID 对应的对象密钥；不认识的密钥 ID 返回 `None`（解密报“缺少密钥”，归为完整性失败）。
    fn key_for(&self, header: &Header) -> Option<ObjectKey> {
        let wanted = header.key_id();
        self.keys
            .iter()
            .find(|(key_id, _)| *key_id == wanted)
            .map(|(_, secret)| object_key_from(secret))
    }

    /// 写入用的当前密钥。
    fn current_key(&self) -> (KeyId, ObjectKey) {
        let (key_id, secret) = &self.keys[0];
        (*key_id, object_key_from(secret))
    }
}

/// 把收到的明文喂给 SHA-256 的输出端，自己不保留明文（[`Vault::verify_digest`]）。
struct Sha256Sink(Sha256);

impl io::Write for Sha256Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 由 32 字节秘密构造对象密钥；栈上的临时副本用完清零。
fn object_key_from(secret: &Secret32) -> ObjectKey {
    let mut raw: [u8; 32] = **secret;
    let key = ObjectKey::from_bytes(raw);
    raw.zeroize();
    key
}

/// 解密侧的错误归类：超过明文上限是 `TooLarge`，其余格式、认证与缺密钥都是完整性失败。
fn map_decrypt_error(error: object::Error) -> VaultError {
    match error {
        object::Error::Io(error) if error.kind() == io::ErrorKind::FileTooLarge => {
            VaultError::TooLarge
        }
        object::Error::Io(error) => VaultError::from_io(&error),
        object::Error::Format(_) | object::Error::Integrity | object::Error::KeyUnavailable => {
            VaultError::Integrity
        }
    }
}
