//! 源文件的无链接跟随访问（ADR-0032，ING-002、ING-007、ING-008、ING-010；设计 6.1、6.2、6.3、6.7）。
//!
//! 导入（`clairmap-core` 的 ingest 模块）读取的是不可信的、已落盘的资料：本模块只做“读字节之前”的事情——
//! 校验根路径、枚举目录、分类条目、安全地打开普通文件、读取 `Zone.Identifier` 的原始字节、枚举并打开 NTFS 备用数据流
//! （ADR-0036 D67：按已打开的句柄枚举，打开每条流后核对与宿主是同一个文件）、给出展示形式与可用空间。
//! 它不识别、不解析、不展开任何文件内容（红线 2）。
//!
//! # 约束
//!
//! - 本文件不含 `unsafe`，也不引用任何网络相关的标准库模块或第三方 crate（xtask R12）：`Zone.Identifier`
//!   里的 URL 只当字符串，从不打开、拼接或访问（红线 3）。系统调用封装在 `win.rs` / `unix.rs`。
//! - **不跟随链接**：符号链接、联接点、WSL 链接等名称代理类重解析点一律只报告，不进入、不读取；
//!   云占位文件（读取会触发联网下载）、未知重解析点同样只报告。
//! - **不信任路径**：打开之后再复核句柄（不是链接、是磁盘文件、`(dev, ino)` 与 lstat 一致、最终路径等于
//!   期望路径），堵住“检查之后被换成链接”与中间目录被换成链接的竞态。没有 `openat` 式逐级保护，
//!   残余风险见设计 6.3：对其他本地用户可写的投递目录不安全。
//! - **错误与 Debug 不含路径**：本模块的错误类型与 `Debug` 实现不输出路径、文件名、URL（红线 1）。
//! - Windows 上所有路径转 `\\?\` 形式，保留设备名（`CON`、`NUL`）与末尾的点或空格都是普通文件名，
//!   也没有 260 字符限制；用户给的根路径则要先经 [`validate_root_text`] 校验（绝对化会改写这些名字）。
//!
//! # `Zone.Identifier`（D31，红线 2 的唯一例外）
//!
//! 用户 2026-11-30 批准：核心进程可以读取并解析 Windows 的 `Zone.Identifier` 下载来源流，边界如下。
//!
//! - 只在 Windows 上、只对 [`open_regular`] 已成功的普通文件，由 [`zone_identifier_raw`] 只读打开 `<路径>:Zone.Identifier`，
//!   至多读 [`ZONE_STREAM_MAX`] 字节**原始字节**，原样保存（作为证据）；
//! - 解析只有 [`parse_zone_identifier`]：纯字符串函数，只取 `ZoneId`、`ReferrerUrl`、`HostUrl`，值经 [`sanitize_zone_value`]
//!   限长并剔除控制、双向控制与零宽字符；格式异常整体忽略（具体口径见它的文档）；**不打开、不解析、不拼接、不访问**任何 URL；
//! - xtask R11 规定 `parse_zone_identifier` 只能在 `clairmap-core/src/modules/ingest/file.rs` 的非测试代码里调用（唯一调用点），
//!   [`zone_identifier`]（读取加解析）与 [`sanitize_zone_value`] 在导入与随手记的非测试代码里仍然禁止；
//! - URL 常带签名参数，按可能含令牌的敏感值处理：调用方只把它存进加密库与命令结果，不进审计、日志、错误信息与 panic
//!   （本模块的 `Debug` 与错误类型不输出 URL）。
//!
//! # 平台
//!
//! 分类规则（重解析标签、属性位、伪文件系统魔数）都做成纯函数，在所有平台上可测。Unix 分支按平台规则编写，
//! 在 Windows 开发机上无法编译，由 CI 的 Linux 任务首次编译与运行（设计 15 节第 12 条）。

use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use zeroize::Zeroizing;

/// `Zone.Identifier` 数据流最多读取的字节数（设计 6.7，D31）。
pub const ZONE_STREAM_MAX: usize = 4096;
/// `ZoneInfo` 里每个值最多保留的字符数（D31）。
pub const ZONE_VALUE_MAX: usize = 2048;

// ---------- 类型 ----------

/// 条目的种类（`lstat` 语义，不跟随链接）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EntryKind {
    /// 普通文件（含透明重解析点：已在本地的云文件、WOF、重复数据删除）。
    File,
    /// 目录。
    Dir,
    /// 符号链接、联接点、WSL 链接等名称代理类链接。
    Symlink,
    /// 其他重解析点（未知标签，或读不到标签）：只报告，不读取。
    ReparsePoint,
    /// Windows 云占位或离线文件：读取会触发联网下载，只报告，不读取。
    CloudPlaceholder,
    /// 既不是普通文件也不是目录（FIFO、套接字、设备等）。
    Special,
}

/// 条目的元数据（不含名称与路径）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceMeta {
    pub kind: EntryKind,
    /// 文件字节数；非 `File` 一律为 0。
    pub len: u64,
    /// 修改时间，Unix 纪元起的毫秒数；取不到为 `None`。
    pub modified_ms: Option<i64>,
    /// 创建时间；取不到（如 Linux 文件系统不记出生时间）为 `None`。
    pub created_ms: Option<i64>,
    /// Windows 的 `HIDDEN` 属性，或 Unix 的点文件。
    pub hidden: bool,
    /// Windows 的 `SYSTEM` 属性（Unix 恒为假）。
    pub system: bool,
    /// 透明重解析点（已完整在本地的云文件、WOF 压缩、重复数据删除）：按普通文件读取，
    /// 打开时不能带 `OPEN_REPARSE_POINT`，否则读到的是存根。
    pub transparent: bool,
}

/// 一条备用数据流（NTFS 的 `文件名:流名`；ADR-0036 D67、PRS-004 的隐藏内容）。其它文件系统没有。
///
/// 流名是**不可信文本**（来自磁盘上的文件名，可能不是合法 Unicode）：只用于展示与作为**同一个文件**的流名打开，
/// 从不当作路径、不参与路径拼接、不进日志与错误信息（红线 1）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlternateStream {
    /// 流名（不含冒号与 `:$DATA` 后缀；原始编码）。
    pub name: OsString,
    /// 流的大小（字节）。
    pub size: u64,
}

/// 文件或目录的标识：Unix 为 `(st_dev, st_ino)`，Windows 为（卷序列号，文件索引）。硬链接得到相同的标识。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId {
    volume: u64,
    index: u128,
}

impl FileId {
    /// 由卷（设备）号与文件索引构造。
    pub const fn new(volume: u64, index: u128) -> Self {
        Self { volume, index }
    }

    /// 卷（设备）号。
    pub const fn volume(&self) -> u64 {
        self.volume
    }

    /// 文件索引（inode 号、文件 ID）。
    pub const fn index(&self) -> u128 {
        self.index
    }
}

/// 目录里的一个条目。
pub struct DirEntryInfo {
    /// 文件名（原始编码，可能不是合法 Unicode）。来自资料的字符串都是不可信文本。
    pub name: OsString,
    pub meta: SourceMeta,
    /// 读取这个条目的元数据失败时的错误种类：此时 `meta.kind` 为 `Special`，其余字段为空，
    /// 调用者应记为读取失败而不是特殊文件。
    pub meta_error: Option<io::ErrorKind>,
}

impl fmt::Debug for DirEntryInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 不输出文件名（红线 1）。
        f.debug_struct("DirEntryInfo")
            .field("name_bytes", &self.name.as_encoded_bytes().len())
            .field("meta", &self.meta)
            .field("meta_error", &self.meta_error)
            .finish()
    }
}

/// [`resolve_root`] 的结果。
pub struct ResolvedRoot {
    /// 规范路径：已解析全部链接；Windows 上是 `\\?\` 形式。遍历在它之上进行。
    pub path: PathBuf,
    /// 根自身（解析之后）的标识。
    pub id: FileId,
    /// 根的种类，等于 `meta.kind`：`File` 或 `Dir` 才可导入，其余由调用者记为跳过。
    pub kind: EntryKind,
    pub meta: SourceMeta,
}

impl fmt::Debug for ResolvedRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 不输出路径（红线 1）。
        f.debug_struct("ResolvedRoot")
            .field(
                "path_bytes",
                &self.path.as_os_str().as_encoded_bytes().len(),
            )
            .field("id", &self.id)
            .field("kind", &self.kind)
            .finish()
    }
}

/// [`open_regular`] 的结果：已复核的只读句柄。
pub struct Opened {
    pub file: File,
    /// 从句柄读到的元数据（`len` 是打开时的长度）。
    pub meta: SourceMeta,
    /// 句柄的文件标识。
    pub id: FileId,
}

impl fmt::Debug for Opened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // `File` 的 Debug 在部分平台会输出路径，这里不用它（红线 1）。
        f.debug_struct("Opened")
            .field("meta", &self.meta)
            .field("id", &self.id)
            .finish()
    }
}

/// 文件系统的类别。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsKind {
    Regular,
    /// 伪文件系统（procfs、sysfs 等）：内容不是静态资料，且可能无限大或有副作用，一律不遍历。
    Pseudo,
}

/// [`open_regular`] 的错误。不含路径。
#[derive(Debug)]
pub enum OpenError {
    /// 系统调用失败（含 `NotFound`、`PermissionDenied`、Windows 共享冲突等）。
    Io(io::Error),
    /// 不是普通文件：目标是链接、目录或特殊文件（枚举之后被换掉，或调用者传错）。
    NotRegular(EntryKind),
    /// 云占位或离线文件：打开会触发联网下载，没有打开。
    CloudPlaceholder,
    /// 打开之后的复核不通过：路径在检查与打开之间被换掉（链接、中间目录被换、标识或最终路径不符）。
    PathChanged,
}

impl OpenError {
    /// 底层 I/O 错误，如果有。
    pub fn io_error(&self) -> Option<&io::Error> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "打开源文件失败：{error}"),
            Self::NotRegular(kind) => write!(f, "不是普通文件（{kind:?}）"),
            Self::CloudPlaceholder => f.write_str("云占位文件，读取会触发联网下载"),
            Self::PathChanged => f.write_str("路径在检查与打开之间发生了变化"),
        }
    }
}

impl std::error::Error for OpenError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

/// [`validate_root_text`] 拒绝根路径的原因（Windows 规则，设计 6.1）。不含路径文本。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootError {
    /// 以设备命名空间（`\\.\`、`\??\`、斜杠写法的 `\\?\`）或 `\\?\GLOBALROOT` 开头。
    DeviceNamespace,
    /// 除盘符与 `\\?\` 前缀之外含冒号：会把备用数据流（`::$DATA`、`:Zone.Identifier`）当成文件。
    AlternateStream,
    /// 非 `\\?\` 形式下末级以点或空格结尾：系统会悄悄去掉它们，指向另一个名字。
    TrailingDotOrSpace,
    /// 非 `\\?\` 形式下末级是保留设备名（CON、PRN、AUX、NUL、COM1–9、LPT1–9，含扩展名形式）。
    ReservedName,
    /// 含 NUL。
    Nul,
}

impl RootError {
    /// 稳定的原因码。
    pub const fn code(self) -> &'static str {
        match self {
            Self::DeviceNamespace => "device_namespace",
            Self::AlternateStream => "alternate_stream",
            Self::TrailingDotOrSpace => "trailing_dot_or_space",
            Self::ReservedName => "reserved_name",
            Self::Nul => "nul",
        }
    }
}

impl fmt::Display for RootError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::DeviceNamespace => "不接受设备命名空间的路径，请改用 \\\\?\\ 形式的普通路径",
            Self::AlternateStream => "路径含冒号（备用数据流），请改用 \\\\?\\ 形式或去掉冒号部分",
            Self::TrailingDotOrSpace => "路径末级以点或空格结尾，请改用 \\\\?\\ 形式",
            Self::ReservedName => "路径末级是保留设备名，请改用 \\\\?\\ 形式",
            Self::Nul => "路径含 NUL 字符",
        })
    }
}

impl std::error::Error for RootError {}

/// `Zone.Identifier` 里取出的三个键（[`parse_zone_identifier`] 的结果）。URL 常带签名参数，按可能含令牌的敏感值对待：
/// `Debug` 只输出字符数，不输出内容。两个 `String` 字段是公开的普通字符串（调用方会把缓冲整个移走，不能给本类型加 `Drop`），
/// 所以调用方要立刻把它们移进 `Zeroizing`（导入侧的 `ZoneMeta::from` 就是这样做的）。
#[derive(Clone, PartialEq, Eq, Default)]
pub struct ZoneInfo {
    /// `ZoneId`（3 表示来自互联网）。存在时一定是合法的非负整数（见 [`parse_zone_identifier`]）。
    pub zone_id: Option<u32>,
    /// `ReferrerUrl`：已剔除控制字符、双向控制字符与零宽字符，至多 [`ZONE_VALUE_MAX`] 个字符。只当字符串。
    pub referrer_url: Option<String>,
    /// `HostUrl`：处理同上。只当字符串。
    pub host_url: Option<String>,
}

impl fmt::Debug for ZoneInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // URL 可能带令牌，不输出内容（红线 1）。
        let chars = |value: &Option<String>| value.as_ref().map(|text| text.chars().count());
        f.debug_struct("ZoneInfo")
            .field("zone_id", &self.zone_id)
            .field("referrer_url_chars", &chars(&self.referrer_url))
            .field("host_url_chars", &chars(&self.host_url))
            .finish()
    }
}

// ---------- 纯函数：Windows 属性与重解析标签分类 ----------

/// Windows 文件属性位（与 `FILE_ATTRIBUTE_*` 一致；`win.rs` 的测试逐项核对）。
pub mod attr {
    pub const HIDDEN: u32 = 0x0000_0002;
    pub const SYSTEM: u32 = 0x0000_0004;
    pub const DIRECTORY: u32 = 0x0000_0010;
    pub const REPARSE_POINT: u32 = 0x0000_0400;
    pub const OFFLINE: u32 = 0x0000_1000;
    pub const RECALL_ON_OPEN: u32 = 0x0004_0000;
    pub const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
}

/// Windows 重解析标签（与 `IO_REPARSE_TAG_*` 一致；`win.rs` 的测试逐项核对）。
pub mod reparse {
    /// 标签第 29 位：名称代理（指向另一个命名实体的链接）。
    pub const NAME_SURROGATE_BIT: u32 = 0x2000_0000;
    pub const SYMLINK: u32 = 0xA000_000C;
    pub const MOUNT_POINT: u32 = 0xA000_0003;
    pub const LX_SYMLINK: u32 = 0xA000_001D;
    pub const APPEXECLINK: u32 = 0x8000_001B;
    /// 云文件提供方（OneDrive 等）：`CLOUD` 与 `CLOUD_1`..`CLOUD_F`（第 12–15 位是子类型）。
    pub const CLOUD: u32 = 0x9000_001A;
    pub const CLOUD_MASK: u32 = 0x0000_F000;
    /// Windows 覆盖文件系统（WOF，Compact OS 压缩）。
    pub const WOF: u32 = 0x8000_0017;
    /// 重复数据删除。
    pub const DEDUP: u32 = 0x8000_0013;

    /// 标签的类别。
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum TagClass {
        /// 名称代理类：符号链接、联接点、WSL 链接等。
        NameSurrogate,
        /// 云文件（本地状态由属性位决定，见 [`super::is_cloud_placeholder`]）。
        Cloud,
        Wof,
        Dedup,
        /// 其他：不放行。
        Unknown,
    }

    /// 标签是否是名称代理类（`IsReparseTagNameSurrogate`）。
    pub const fn is_name_surrogate(tag: u32) -> bool {
        tag & NAME_SURROGATE_BIT != 0
    }

    /// 重解析标签分类。
    pub const fn classify_tag(tag: u32) -> TagClass {
        if is_name_surrogate(tag) {
            TagClass::NameSurrogate
        } else if tag & !CLOUD_MASK == CLOUD {
            TagClass::Cloud
        } else if tag == WOF {
            TagClass::Wof
        } else if tag == DEDUP {
            TagClass::Dedup
        } else {
            TagClass::Unknown
        }
    }
}

/// 属性位是否表示云占位或离线文件：读取内容会触发（联网）召回。
/// `OFFLINE`、`RECALL_ON_OPEN`、`RECALL_ON_DATA_ACCESS` 任一置位即是，不论有没有重解析点
/// （HSM 离线文件没有云标签，同样会召回）。
pub const fn is_cloud_placeholder(attributes: u32) -> bool {
    attributes & (attr::OFFLINE | attr::RECALL_ON_OPEN | attr::RECALL_ON_DATA_ACCESS) != 0
}

/// [`classify_windows`] 的结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Classified {
    pub kind: EntryKind,
    pub transparent: bool,
}

/// 由 Windows 属性与（读到的）重解析标签得出条目种类（设计 6.2 第 3–5 行）。
///
/// 自上而下：名称代理类标签 → `Symlink`；离线 / 召回属性 → `CloudPlaceholder`；无重解析点 → 目录或文件；
/// 云标签（已在本地）、WOF、DEDUP → 当普通文件 / 目录并标 `transparent`；其余（含读不到标签）→ `ReparsePoint`。
pub const fn classify_windows(attributes: u32, tag: Option<u32>) -> Classified {
    let plain = if attributes & attr::DIRECTORY != 0 {
        EntryKind::Dir
    } else {
        EntryKind::File
    };
    let is_reparse = attributes & attr::REPARSE_POINT != 0;
    if is_reparse
        && let Some(tag) = tag
        && reparse::is_name_surrogate(tag)
    {
        return Classified {
            kind: EntryKind::Symlink,
            transparent: false,
        };
    }
    if is_cloud_placeholder(attributes) {
        return Classified {
            kind: EntryKind::CloudPlaceholder,
            transparent: false,
        };
    }
    if !is_reparse {
        return Classified {
            kind: plain,
            transparent: false,
        };
    }
    match tag {
        Some(tag) => match reparse::classify_tag(tag) {
            reparse::TagClass::Cloud | reparse::TagClass::Wof | reparse::TagClass::Dedup => {
                Classified {
                    kind: plain,
                    transparent: true,
                }
            }
            _ => Classified {
                kind: EntryKind::ReparsePoint,
                transparent: false,
            },
        },
        None => Classified {
            kind: EntryKind::ReparsePoint,
            transparent: false,
        },
    }
}

// ---------- 纯函数：Linux 伪文件系统 ----------

/// Linux `statfs` 的 `f_type` 魔数（`linux/magic.h`）。
pub mod fs_magic {
    pub const PROC: u64 = 0x9fa0;
    pub const SYSFS: u64 = 0x6265_6572;
    pub const DEVPTS: u64 = 0x1cd1;
    pub const CGROUP: u64 = 0x0027_e0eb;
    pub const CGROUP2: u64 = 0x6367_7270;
    pub const DEBUGFS: u64 = 0x6462_6720;
    pub const TRACEFS: u64 = 0x7472_6163;
    pub const SECURITYFS: u64 = 0x7363_6673;
    pub const CONFIGFS: u64 = 0x6265_6570;
    pub const BPF: u64 = 0xcafe_4a11;
    pub const BINFMT_MISC: u64 = 0x4249_4e4d;
    pub const FUSECTL: u64 = 0x6573_5543;
    pub const PSTORE: u64 = 0x6165_676c;
    pub const EFIVARFS: u64 = 0xde5e_81e4;
    pub const SELINUX: u64 = 0xf97c_ff8c;
    pub const NSFS: u64 = 0x6e73_6673;
    pub const MQUEUE: u64 = 0x1980_0202;
    pub const RPC_PIPEFS: u64 = 0x6759_6969;
    /// devtmpfs 与 tmpfs 的魔数相同，只能靠挂载表区分（[`super::mountinfo_is_devtmpfs`]）。
    pub const TMPFS: u64 = 0x0102_1994;

    /// 必为伪文件系统的魔数（不含 `TMPFS`）。
    pub const PSEUDO: &[u64] = &[
        PROC,
        SYSFS,
        DEVPTS,
        CGROUP,
        CGROUP2,
        DEBUGFS,
        TRACEFS,
        SECURITYFS,
        CONFIGFS,
        BPF,
        BINFMT_MISC,
        FUSECTL,
        PSTORE,
        EFIVARFS,
        SELINUX,
        NSFS,
        MQUEUE,
        RPC_PIPEFS,
    ];
}

/// `statfs` 的 `f_type` 是否是伪文件系统（procfs、sysfs、devpts、cgroup、cgroup2、debugfs、tracefs、
/// securityfs、configfs、bpf 等）。只看低 32 位：个别 32 位平台上魔数以有符号数返回。
pub fn is_pseudo_fs_magic(f_type: u64) -> bool {
    fs_magic::PSEUDO.contains(&(f_type & 0xFFFF_FFFF))
}

/// Linux 设备号拆成（主设备号，次设备号），与 glibc 的 `gnu_dev_major` / `gnu_dev_minor` 一致。
pub const fn linux_dev_major_minor(dev: u64) -> (u32, u32) {
    let major = ((dev >> 32) & 0xffff_f000) | ((dev >> 8) & 0x0000_0fff);
    let minor = ((dev >> 12) & 0xffff_ff00) | (dev & 0x0000_00ff);
    (major as u32, minor as u32)
}

/// `/proc/self/mountinfo` 的文本里，设备号为 `major:minor` 的挂载是否是 devtmpfs。
/// 行格式：`id parent major:minor root mount-point options [可选字段…] - fstype source super-options`。
pub fn mountinfo_is_devtmpfs(mountinfo: &str, major: u32, minor: u32) -> bool {
    let wanted = format!("{major}:{minor}");
    mountinfo.lines().any(|line| {
        let Some((left, right)) = line.split_once(" - ") else {
            return false;
        };
        left.split_whitespace().nth(2) == Some(wanted.as_str())
            && right.split_whitespace().next() == Some("devtmpfs")
    })
}

// ---------- 纯函数：路径比较与展示 ----------

/// 折叠一个 UTF-16 单元的大小写（NTFS 不区分大小写）：只处理能映射到单个 BMP 字符的情形。
fn fold_unit(unit: u16) -> u16 {
    let Some(character) = char::from_u32(u32::from(unit)) else {
        return unit; // 孤立代理项等：原样
    };
    let mut lower = character.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(single), None) => u16::try_from(u32::from(single)).unwrap_or(unit),
        _ => unit,
    }
}

/// 去掉 `\\?\` 前缀（`\\?\UNC\server\share` 还原成 `\\server\share`）、统一分隔符、去掉尾部分隔符、折叠大小写。
fn normalize_windows_path(units: &[u16]) -> Vec<u16> {
    let backslash = u16::from(b'\\');
    let mut text: Vec<u16> = if units_start_with_ci(units, r"\\?\UNC\") {
        let mut unc = vec![backslash, backslash];
        unc.extend_from_slice(&units[8..]);
        unc
    } else if units_start_with_ci(units, r"\\?\") {
        units[4..].to_vec()
    } else {
        units.to_vec()
    };
    for unit in &mut text {
        if *unit == u16::from(b'/') {
            *unit = backslash;
        }
        *unit = fold_unit(*unit);
    }
    while text.last() == Some(&backslash) {
        text.pop();
    }
    text
}

/// Windows 的最终路径（`GetFinalPathNameByHandle` 的结果）是否等于期望路径：忽略 `\\?\` 前缀、
/// 分隔符写法、尾部分隔符与大小写。
pub fn final_path_matches(actual: &[u16], expected: &[u16]) -> bool {
    normalize_windows_path(actual) == normalize_windows_path(expected)
}

/// Unix 路径（字节）是否相同：按 `/` 切分，忽略空段与 `.`；`..` 原样保留，所以含 `..` 的路径只与自己相等。
pub fn unix_paths_equal(actual: &[u8], expected: &[u8]) -> bool {
    fn segments(path: &[u8]) -> Vec<&[u8]> {
        path.split(|byte| *byte == b'/')
            .filter(|segment| !segment.is_empty() && *segment != b".")
            .collect()
    }
    segments(actual) == segments(expected)
}

/// 去掉 Windows 的 `\\?\` 前缀：`\\?\C:\x` 变 `C:\x`，`\\?\UNC\srv\share` 变 `\\srv\share`；
/// 其他形式（含 `\\?\Volume{…}`）原样。纯函数，在所有平台可测，只有 Windows 的 [`display`] 会调用它。
pub fn strip_verbatim_prefix(bytes: &[u8]) -> Cow<'_, [u8]> {
    if let Some(rest) = bytes.strip_prefix(br"\\?\UNC\") {
        let mut out = br"\\".to_vec();
        out.extend_from_slice(rest);
        return Cow::Owned(out);
    }
    if let Some(rest) = bytes.strip_prefix(br"\\?\")
        && rest.len() >= 2
        && rest[0].is_ascii_alphabetic()
        && rest[1] == b':'
    {
        return Cow::Borrowed(rest);
    }
    Cow::Borrowed(bytes)
}

/// 展示形式：UTF-8 有损转换（Windows 先去掉 `\\?\` 前缀）；有损时同时返回无损字节
/// （Unix 为原始字节，Windows 为 WTF-8），供 `path_raw` 存放。
pub fn display(path: &Path) -> (String, Option<Vec<u8>>) {
    let raw = path.as_os_str().as_encoded_bytes();
    #[cfg(windows)]
    let shown = strip_verbatim_prefix(raw);
    #[cfg(not(windows))]
    let shown = Cow::Borrowed(raw);
    match String::from_utf8_lossy(&shown) {
        Cow::Borrowed(text) => (text.to_owned(), None),
        Cow::Owned(text) => (text, Some(shown.into_owned())),
    }
}

// ---------- 纯函数：根路径文本校验 ----------

const BACKSLASH: u16 = b'\\' as u16;

fn units_start_with(units: &[u16], prefix: &str) -> bool {
    let prefix: Vec<u16> = prefix.encode_utf16().collect();
    units.len() >= prefix.len() && units[..prefix.len()] == prefix[..]
}

fn units_start_with_ci(units: &[u16], prefix: &str) -> bool {
    let prefix: Vec<u16> = prefix.encode_utf16().collect();
    units.len() >= prefix.len()
        && units
            .iter()
            .zip(&prefix)
            .all(|(a, b)| fold_unit(*a) == fold_unit(*b))
}

/// 末级名称是否是保留设备名：取第一个点之前的主干，去掉尾部空格后不区分大小写比较
/// （`CON`、`con.txt`、`NUL .x` 都是）。含 `COM¹²³`、`LPT¹²³` 与 `CONIN$`、`CONOUT$`。
pub fn is_reserved_device_name(name: &[u16]) -> bool {
    let stem_end = name
        .iter()
        .position(|unit| *unit == u16::from(b'.'))
        .unwrap_or(name.len());
    let mut stem = &name[..stem_end];
    while stem.last() == Some(&u16::from(b' ')) {
        stem = &stem[..stem.len() - 1];
    }
    let upper: String = char::decode_utf16(stem.iter().copied())
        .map(|unit| {
            unit.unwrap_or(char::REPLACEMENT_CHARACTER)
                .to_ascii_uppercase()
        })
        .collect();
    match upper.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        _ => {
            let digit = |c: char| matches!(c, '1'..='9' | '\u{00B9}' | '\u{00B2}' | '\u{00B3}');
            let mut chars = upper.chars();
            matches!(
                (chars.next(), chars.next(), chars.next(), chars.next(), chars.next()),
                (Some('C'), Some('O'), Some('M'), Some(d), None)
                    | (Some('L'), Some('P'), Some('T'), Some(d), None) if digit(d)
            )
        }
    }
}

/// Windows 根路径文本规则（设计 6.1），对 UTF-16 单元操作，所有平台可测。规则见 [`RootError`]。
///
/// `\\?\` 形式的保留名、点与空格是普通文件名，允许；`\\?\GLOBALROOT` 一律拒绝。
/// `.` 与 `..` 作为末级是相对路径写法（绝对化会规整），不算以点结尾。
pub fn validate_windows_root_units(units: &[u16]) -> Result<(), RootError> {
    if units.contains(&0) {
        return Err(RootError::Nul);
    }
    // 以反斜杠写成的 \\?\ 才是 verbatim 前缀；斜杠写法在 Win32 里的含义不确定，按设备命名空间拒绝。
    let verbatim = units_start_with(units, r"\\?\");
    let normalized: Vec<u16> = units
        .iter()
        .map(|unit| {
            if *unit == u16::from(b'/') {
                BACKSLASH
            } else {
                *unit
            }
        })
        .collect();
    let rest: &[u16] = if verbatim {
        if units_start_with_ci(&units[4..], "GLOBALROOT")
            && matches!(units.get(14), None | Some(&BACKSLASH))
        {
            return Err(RootError::DeviceNamespace);
        }
        &units[4..]
    } else {
        if units_start_with(&normalized, r"\\.\")
            || units_start_with(&normalized, r"\\?\")
            || units_start_with(&normalized, r"\??\")
            || normalized == [BACKSLASH, BACKSLASH, u16::from(b'.')]
            || normalized == [BACKSLASH, BACKSLASH, u16::from(b'?')]
        {
            return Err(RootError::DeviceNamespace);
        }
        &normalized
    };
    // 冒号只允许出现在开头的盘符里。
    let after_drive = match rest {
        [letter, colon, tail @ ..]
            if *colon == u16::from(b':')
                && u8::try_from(*letter).is_ok_and(|byte| byte.is_ascii_alphabetic()) =>
        {
            tail
        }
        _ => rest,
    };
    if after_drive.contains(&u16::from(b':')) {
        return Err(RootError::AlternateStream);
    }
    if verbatim {
        return Ok(());
    }
    // 末级（去掉尾部分隔符、盘符之后的最后一段）。
    let mut body = after_drive;
    while body.last() == Some(&BACKSLASH) {
        body = &body[..body.len() - 1];
    }
    let last = match body.iter().rposition(|unit| *unit == BACKSLASH) {
        Some(index) => &body[index + 1..],
        None => body,
    };
    let dot = u16::from(b'.');
    if last.is_empty() || last == [dot] || last == [dot, dot] {
        return Ok(());
    }
    if matches!(last.last(), Some(unit) if *unit == dot || *unit == u16::from(b' ')) {
        return Err(RootError::TrailingDotOrSpace);
    }
    if is_reserved_device_name(last) {
        return Err(RootError::ReservedName);
    }
    Ok(())
}

/// 校验用户给的根路径文本（**在 `absolute` 之前**，因为绝对化会把 `CON` 改写成 `\\.\CON`、
/// 把 `file.` 改成 `file`）。Windows 按 [`validate_windows_root_units`]；Unix 恒 `Ok`。
pub fn validate_root_text(text: &OsStr) -> Result<(), RootError> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let units: Vec<u16> = text.encode_wide().collect();
        validate_windows_root_units(&units)
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        Ok(())
    }
}

// ---------- 纯函数：Zone.Identifier ----------

/// 值里要剔除的字符：C0 / C1 控制字符（含 ESC、DEL）、双向控制字符、零宽与其他不可见格式字符、行 / 段分隔符。
pub fn is_hostile_char(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{00AD}'
                | '\u{034F}'
                | '\u{061C}'
                | '\u{115F}'
                | '\u{1160}'
                | '\u{17B4}'
                | '\u{17B5}'
                | '\u{180B}'..='\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{3164}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{E0000}'..='\u{E007F}'
        )
}

/// 清洗 `Zone.Identifier` 里的一个值：剔除 [`is_hostile_char`]、去首尾空白、至多 [`ZONE_VALUE_MAX`] 个字符；
/// 清洗后为空返回 `None`。纯字符串处理：不解析、不打开、不访问任何 URL。
///
/// 值可能是带令牌的 URL：清洗用的中间缓冲在返回前清零；返回的 `String` 交给调用方，由调用方按敏感值保管。
pub fn sanitize_zone_value(value: &str) -> Option<String> {
    sanitize_zone_value_zeroizing(value).map(take_string)
}

/// [`sanitize_zone_value`] 的内部形式：结果放在 `Zeroizing` 里，所以解析途中因格式异常而提前丢弃时也会清零。
fn sanitize_zone_value_zeroizing(value: &str) -> Option<Zeroizing<String>> {
    // 容量一次给足（保留下来的每个字符的 UTF-8 长度不超过原字符），增长会把旧缓冲里的明文留在堆上
    let mut cleaned = Zeroizing::new(String::with_capacity(value.len()));
    cleaned.extend(
        value
            .chars()
            .filter(|character| !is_hostile_char(*character))
            .take(ZONE_VALUE_MAX),
    );
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| {
        let mut result = Zeroizing::new(String::with_capacity(trimmed.len()));
        result.push_str(trimmed);
        result
    })
}

/// 取出 `Zeroizing<String>` 里的字符串（移动缓冲，不产生副本；留下的是空字符串）。
fn take_string(mut value: Zeroizing<String>) -> String {
    std::mem::take(&mut *value)
}

/// 把 UTF-8 字节解码成文本，严格：无效序列是解码失败（`None`）。唯一的宽容：末尾**不完整**的序列
/// （数据流被 [`ZONE_STREAM_MAX`] 的上限截在多字节字符中间）丢掉那半个字符，其余照常。
fn decode_utf8_strict(bytes: &[u8]) -> Option<Zeroizing<String>> {
    let copy = |text: &str| {
        let mut owned = Zeroizing::new(String::with_capacity(text.len()));
        owned.push_str(text);
        owned
    };
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(copy(text)),
        Err(error) if error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()])
                .ok()
                .map(copy)
        }
        Err(_) => None,
    }
}

/// 把 UTF-16LE 字节（不含 BOM）解码成文本，严格：奇数长度、孤立的代理项是解码失败（`None`）。
/// 唯一的宽容：末尾半个代理对（被上限截断）丢掉。
fn decode_utf16le_strict(bytes: &[u8]) -> Option<Zeroizing<String>> {
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let (pairs, _) = bytes.as_chunks::<2>();
    // 两个中间缓冲（UTF-16 单元与解码结果）都放进 `Zeroizing`；容量一次给足，不因增长留下旧缓冲。
    // 每个 UTF-16 单元解码成至多 3 个 UTF-8 字节（代理对是 2 个单元 4 个字节）。
    let mut units: Zeroizing<Vec<u16>> = Zeroizing::new(Vec::with_capacity(pairs.len()));
    units.extend(pairs.iter().map(|pair| u16::from_le_bytes(*pair)));
    if matches!(units.last(), Some(0xD800..=0xDBFF)) {
        units.pop();
    }
    let mut text = Zeroizing::new(String::with_capacity(units.len().saturating_mul(3)));
    for decoded in char::decode_utf16(units.iter().copied()) {
        text.push(decoded.ok()?);
    }
    Some(text)
}

/// 把数据流字节解码成文本：UTF-8 BOM、UTF-16LE BOM、无 BOM（按 UTF-8）三种。UTF-16BE BOM、奇数长度的
/// UTF-16LE、无效的 UTF-8 或 UTF-16 都是解码失败（`None`）。
fn decode_zone_text(bytes: &[u8]) -> Option<Zeroizing<String>> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return decode_utf8_strict(rest);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16le_strict(rest);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return None;
    }
    decode_utf8_strict(bytes)
}

/// `ZoneId` 的值：只接受 1–10 位 ASCII 十进制数字且不超过 `u32::MAX`（非负整数）；空、带符号、带空白、
/// 非 ASCII 数字、溢出都不接受。
fn parse_zone_number(value: &str) -> Option<u32> {
    if value.is_empty() || value.len() > 10 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

/// 解析 `Zone.Identifier`（Mark-of-the-Web）数据流（D31）：只取 `[ZoneTransfer]` 小节里的 `ZoneId`、`ReferrerUrl`、
/// `HostUrl`（键与小节名不区分大小写，两端空白忽略，空行忽略，`;` 开头的行是注释）；其他小节与其他键（如
/// `LastWriterPackageFamilyName`）一概忽略。`ReferrerUrl`、`HostUrl` 的值经 [`sanitize_zone_value`] 清洗；
/// 清洗后为空的值当作没有这个键。
///
/// # 格式异常整体忽略（返回 `None`，不留半截结果）
///
/// 数据流的内容任何程序都能写，所以下列任一情形都认为它不是可信的下载来源记录，**整体**忽略：
///
/// 1. 解码失败：UTF-16BE BOM；UTF-16LE BOM 之后字节数为奇数，或含孤立的代理项；无效的 UTF-8
///    （有 BOM 与无 BOM 一样）。无 BOM 的 UTF-16 会含 NUL，归入第 2 条。末尾被 [`ZONE_STREAM_MAX`] 截断的不完整
///    字符不算失败，丢掉那半个字符后照常解析；
/// 2. 解码后的文本含 NUL（U+0000）；
/// 3. 没有 `[ZoneTransfer]` 段头，或这个小节里三个键都没有可用的值（没有信息可记）；
/// 4. `[ZoneTransfer]` 小节里有既不是空行、`;` 注释，也不是 `键=值` 的行；
/// 5. `ZoneId`、`ReferrerUrl`、`HostUrl` 中任何一个重复出现（无论在同一个还是不同的 `[ZoneTransfer]` 小节里；
///    重复的值可能互相矛盾，不挑“第一个”）；
/// 6. `ZoneId` 的值不是合法的非负整数：空、带符号或空白、非 ASCII 数字、超过 `u32::MAX`，见 `parse_zone_number`。
///
/// 值本身（URL）的内容不做语义检查：`about:internet` 之类照常保留，只清洗与限长。
///
/// 纯字符串函数：**不打开、不解析、不拼接、不访问**任何 URL，也不做 I/O；返回的 URL 可能含令牌，调用方按敏感值处理
/// （把 [`ZoneInfo`] 里的 `String` 移进 `Zeroizing`）。函数内部的中间副本（整段解码后的文本、UTF-16 单元、清洗缓冲）
/// 放在 `Zeroizing` 里，返回前或提前返回时都会清零；容量一次给足，不因增长把明文留在被释放的旧缓冲里。
/// xtask R11 规定导入代码里只有 `clairmap-core/src/modules/ingest/file.rs` 可以调用本函数。
pub fn parse_zone_identifier(bytes: &[u8]) -> Option<ZoneInfo> {
    let text = decode_zone_text(bytes)?;
    if text.contains('\0') {
        return None;
    }
    let mut in_section = false;
    let (mut seen_zone, mut seen_referrer, mut seen_host) = (false, false, false);
    // 两个 URL 先放在 `Zeroizing` 里：解析途中遇到格式异常提前返回 `None` 时，已取到的值也会清零
    let mut zone_id: Option<u32> = None;
    let mut referrer_url: Option<Zeroizing<String>> = None;
    let mut host_url: Option<Zeroizing<String>> = None;
    for line in text.split(['\r', '\n']) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            in_section = line.eq_ignore_ascii_case("[ZoneTransfer]");
            continue;
        }
        if !in_section || line.starts_with(';') {
            continue;
        }
        let (key, value) = line.split_once('=')?;
        let (key, value) = (key.trim(), value.trim());
        if key.eq_ignore_ascii_case("ZoneId") {
            if std::mem::replace(&mut seen_zone, true) {
                return None;
            }
            zone_id = Some(parse_zone_number(value)?);
        } else if key.eq_ignore_ascii_case("ReferrerUrl") {
            if std::mem::replace(&mut seen_referrer, true) {
                return None;
            }
            referrer_url = sanitize_zone_value_zeroizing(value);
        } else if key.eq_ignore_ascii_case("HostUrl") {
            if std::mem::replace(&mut seen_host, true) {
                return None;
            }
            host_url = sanitize_zone_value_zeroizing(value);
        }
    }
    let empty = zone_id.is_none() && referrer_url.is_none() && host_url.is_none();
    (!empty).then(|| ZoneInfo {
        zone_id,
        referrer_url: referrer_url.map(take_string),
        host_url: host_url.map(take_string),
    })
}

// ---------- 元数据构造 ----------

/// `SystemTime` 转 Unix 纪元起的毫秒数（纪元之前为负）。
fn system_time_ms(time: io::Result<SystemTime>) -> Option<i64> {
    let time = time.ok()?;
    Some(match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_millis()).unwrap_or(i64::MAX),
        Err(before) => i64::try_from(before.duration().as_millis()).map_or(i64::MIN, |ms| -ms),
    })
}

/// 路径自身（不跟随）的重解析标签；只在 Windows 上有意义。
#[cfg(windows)]
fn reparse_tag_at(native: &Path) -> Option<u32> {
    crate::win::reparse_tag(native).ok().flatten()
}

#[cfg(not(windows))]
fn reparse_tag_at(_native: &Path) -> Option<u32> {
    None
}

/// 由标准库的元数据构造 [`SourceMeta`]。`tag` 只在 Windows 且带 `REPARSE_POINT` 属性时才会被调用。
fn build_meta(meta: &Metadata, name: &OsStr, tag: impl FnOnce() -> Option<u32>) -> SourceMeta {
    let modified_ms = system_time_ms(meta.modified());
    let created_ms = system_time_ms(meta.created());
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let _ = name;
        let attributes = meta.file_attributes();
        let tag = if attributes & attr::REPARSE_POINT != 0 {
            tag()
        } else {
            None
        };
        let class = classify_windows(attributes, tag);
        SourceMeta {
            kind: class.kind,
            len: if class.kind == EntryKind::File {
                meta.len()
            } else {
                0
            },
            modified_ms,
            created_ms,
            hidden: attributes & attr::HIDDEN != 0,
            system: attributes & attr::SYSTEM != 0,
            transparent: class.transparent,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = tag;
        let file_type = meta.file_type();
        let kind = if file_type.is_symlink() {
            EntryKind::Symlink
        } else if file_type.is_dir() {
            EntryKind::Dir
        } else if file_type.is_file() {
            EntryKind::File
        } else {
            EntryKind::Special
        };
        SourceMeta {
            kind,
            len: if kind == EntryKind::File {
                meta.len()
            } else {
                0
            },
            modified_ms,
            created_ms,
            hidden: name.as_encoded_bytes().first() == Some(&b'.'),
            system: false,
            transparent: false,
        }
    }
}

/// 元数据读取失败的条目：`Special`、其余为空（并由 `DirEntryInfo::meta_error` 记下原因）。
const fn unreadable_meta() -> SourceMeta {
    SourceMeta {
        kind: EntryKind::Special,
        len: 0,
        modified_ms: None,
        created_ms: None,
        hidden: false,
        system: false,
        transparent: false,
    }
}

/// 传给系统调用的路径：Windows 转 `\\?\` 形式，Unix 原样。
fn native_path(path: &Path) -> io::Result<Cow<'_, Path>> {
    #[cfg(windows)]
    {
        crate::win::verbatim_path(path).map(Cow::Owned)
    }
    #[cfg(not(windows))]
    {
        Ok(Cow::Borrowed(path))
    }
}

// ---------- 对外函数：路径、目录与元数据 ----------

/// 解析一个根路径：绝对化、解析全部链接（根本身可以是符号链接或联接点，只解析这一次）、取标识与种类。
/// 之后的遍历都在返回的规范路径上进行，后代一律不跟随。路径不存在或不可读返回对应的 I/O 错误。
///
/// 调用前须先用 [`validate_root_text`] 校验用户给的原始文本。
pub fn resolve_root(path: &Path) -> io::Result<ResolvedRoot> {
    let absolute = std::path::absolute(path)?;
    let canonical = fs::canonicalize(&absolute)?;
    let id = path_identity(&canonical)?;
    let meta = stat(&canonical)?;
    Ok(ResolvedRoot {
        path: canonical,
        id,
        kind: meta.kind,
        meta,
    })
}

/// 枚举目录，条目数超过 `max_entries` 时返回 `Ok(None)`（提前停止，不再取元数据）。
///
/// 返回的条目已按文件名的 `as_encoded_bytes()` 排序（两个有损相同的非 UTF-8 名字顺序也确定）。
/// Windows 上元数据来自枚举本身（不额外 lstat）；带 `REPARSE_POINT` 属性的条目才用 `OPEN_REPARSE_POINT`
/// 另开一次读取标签，该次打开只请求读属性权限，不触发云文件下载。
/// 目录打不开返回错误；个别条目的元数据读不到记在 [`DirEntryInfo::meta_error`]，不影响其他条目。
pub fn list_dir_capped(dir: &Path, max_entries: usize) -> io::Result<Option<Vec<DirEntryInfo>>> {
    let native = native_path(dir)?;
    let mut entries = Vec::new();
    for entry in fs::read_dir(&native)? {
        let entry = entry?;
        if entries.len() >= max_entries {
            return Ok(None);
        }
        let name = entry.file_name();
        let (meta, meta_error) = match entry.metadata() {
            Ok(found) => (
                build_meta(&found, &name, || reparse_tag_at(&native.join(&name))),
                None,
            ),
            Err(error) => (unreadable_meta(), Some(error.kind())),
        };
        entries.push(DirEntryInfo {
            name,
            meta,
            meta_error,
        });
    }
    entries.sort_by(|a, b| a.name.as_encoded_bytes().cmp(b.name.as_encoded_bytes()));
    Ok(Some(entries))
}

/// 枚举目录（不限条目数），见 [`list_dir_capped`]。
pub fn list_dir(dir: &Path) -> io::Result<Vec<DirEntryInfo>> {
    Ok(list_dir_capped(dir, usize::MAX)?.unwrap_or_default())
}

/// 条目自身的元数据：`lstat` 语义，不跟随链接。
pub fn stat(path: &Path) -> io::Result<SourceMeta> {
    let native = native_path(path)?;
    let meta = fs::symlink_metadata(&native)?;
    Ok(build_meta(
        &meta,
        path.file_name().unwrap_or_default(),
        || reparse_tag_at(&native),
    ))
}

/// 文件或目录自身（不跟随）的标识。
pub fn path_identity(path: &Path) -> io::Result<FileId> {
    let native = native_path(path)?;
    #[cfg(windows)]
    {
        let file = crate::win::open_attributes(&native)?;
        crate::win::file_identity(&file)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::symlink_metadata(&native)?;
        Ok(FileId::new(meta.dev(), u128::from(meta.ino())))
    }
}

/// 目录自身（不跟随）的标识；对文件同样可用。
pub fn dir_identity(path: &Path) -> io::Result<FileId> {
    path_identity(path)
}

/// 路径所在位置的文件系统类别（Unix 用 `statfs` 的类型识别伪文件系统；Windows 恒 `Regular`）。
pub fn fs_kind(path: &Path) -> io::Result<FsKind> {
    #[cfg(target_os = "linux")]
    {
        fs_kind_linux(path)
    }
    #[cfg(target_os = "macos")]
    {
        // devfs 是设备节点；autofs 的目录一进入就会触发（可能联网的）挂载。
        let name = crate::unix::statfs_type_name(path)?;
        Ok(if matches!(name.as_str(), "devfs" | "autofs") {
            FsKind::Pseudo
        } else {
            FsKind::Regular
        })
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = path;
        Ok(FsKind::Regular)
    }
}

#[cfg(target_os = "linux")]
fn fs_kind_linux(path: &Path) -> io::Result<FsKind> {
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;
    let magic = crate::unix::statfs_type(path)?;
    if is_pseudo_fs_magic(magic) {
        return Ok(FsKind::Pseudo);
    }
    if magic & 0xFFFF_FFFF == fs_magic::TMPFS {
        // devtmpfs 报告的魔数与 tmpfs 相同：按设备号在挂载表里找。挂载表读不到就当普通文件系统
        // （设备节点本身仍会被分类成 Special）。
        let (major, minor) = linux_dev_major_minor(fs::metadata(path)?.dev());
        let mut table = String::new();
        if let Ok(file) = File::open("/proc/self/mountinfo")
            && file.take(4 << 20).read_to_string(&mut table).is_ok()
            && mountinfo_is_devtmpfs(&table, major, minor)
        {
            return Ok(FsKind::Pseudo);
        }
    }
    Ok(FsKind::Regular)
}

/// 路径所在卷对当前用户的可用字节数（Windows 计入配额；Unix 为非特权用户可用的块数）。
/// 开始写新对象之前的预检用。
pub fn free_space(path: &Path) -> io::Result<u64> {
    #[cfg(windows)]
    {
        crate::win::free_space(path)
    }
    #[cfg(unix)]
    {
        crate::unix::free_space(path)
    }
}

// ---------- 对外函数：安全打开 ----------

/// 安全地以只读方式打开一个普通文件，并复核句柄（设计 6.3）。
///
/// - Windows：所有路径转 `\\?\`；先 `lstat` 分类——云占位直接拒绝（打开内容会触发下载），目录、链接、特殊文件
///   拒绝；普通文件用 `FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN` 且只请求读权限，透明重解析文件
///   去掉 `OPEN_REPARSE_POINT`（否则读到存根）。打开后复核：句柄是磁盘文件；按带 `OPEN_REPARSE_POINT`
///   打开的句柄不得带重解析标志，透明文件的标签须在白名单内；最终路径（`GetFinalPathNameByHandle`，
///   去前缀、不区分大小写）等于 `expected`。
/// - Unix：`O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC | O_NOCTTY`，尽力 `O_NOATIME`（非属主得到 `EPERM` 时降级重试），
///   避免改动证据的访问时间。打开后复核：`fstat` 是普通文件；`(dev, ino)` 与 `lstat` 一致；Linux 上
///   `/proc/self/fd/N` 的链接等于 `expected`（`/proc` 不可用时跳过这一项）；macOS 的 `F_GETPATH` 随 M2。
///
/// `expected` 是调用者按“规范根 + 相对路径”算出的路径。复核不通过的返回 [`OpenError::PathChanged`]，
/// 此时句柄已关闭、没有读取任何内容。
pub fn open_regular(path: &Path, expected: &Path) -> Result<Opened, OpenError> {
    #[cfg(windows)]
    {
        open_regular_windows(path, expected, false)
    }
    #[cfg(unix)]
    {
        open_regular_unix(path, expected, false)
    }
}

/// 已授权的规范路径，打开时再次防止祖先链接改变读取范围。
pub fn open_scoped_regular(path: &Path) -> Result<Opened, OpenError> {
    #[cfg(windows)]
    {
        open_regular_windows(path, path, true)
    }
    #[cfg(unix)]
    {
        open_regular_unix(path, path, true)
    }
}

#[cfg(windows)]
fn open_regular_windows(path: &Path, expected: &Path, scoped: bool) -> Result<Opened, OpenError> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::MetadataExt;
    let native = native_path(path).map_err(OpenError::Io)?;
    // 先在不请求读权限的前提下分类：打开云占位文件的内容会触发联网下载。
    let before = stat(&native).map_err(OpenError::Io)?;
    match before.kind {
        EntryKind::File => {}
        EntryKind::CloudPlaceholder => return Err(OpenError::CloudPlaceholder),
        other => return Err(OpenError::NotRegular(other)),
    }
    let raw = !before.transparent;
    let file = crate::win::open_for_read(&native, raw).map_err(OpenError::Io)?;
    if !crate::win::file_type_is_disk(&file) {
        return Err(OpenError::NotRegular(EntryKind::Special));
    }
    let (attributes, tag) = crate::win::attribute_tag(&file).map_err(OpenError::Io)?;
    let is_reparse = attributes & attr::REPARSE_POINT != 0;
    let after = classify_windows(attributes, is_reparse.then_some(tag));
    match after.kind {
        EntryKind::File => {}
        EntryKind::CloudPlaceholder => return Err(OpenError::CloudPlaceholder),
        other => return Err(OpenError::NotRegular(other)),
    }
    if raw && is_reparse {
        // 按“不是重解析点”打开了一个重解析点：读到的会是存根，说明路径在分类之后被换了。
        return Err(OpenError::PathChanged);
    }
    let expected = native_path(expected).map_err(OpenError::Io)?;
    let actual = crate::win::final_path(&file).map_err(OpenError::Io)?;
    let actual: Vec<u16> = actual.encode_wide().collect();
    let expected: Vec<u16> = expected.as_os_str().encode_wide().collect();
    let same_path = if scoped {
        actual == expected
    } else {
        final_path_matches(&actual, &expected)
    };
    if !same_path {
        return Err(OpenError::PathChanged);
    }
    let metadata = file.metadata().map_err(OpenError::Io)?;
    let id = crate::win::file_identity(&file).map_err(OpenError::Io)?;
    let handle_attributes = metadata.file_attributes();
    let meta = SourceMeta {
        kind: EntryKind::File,
        len: metadata.len(),
        modified_ms: system_time_ms(metadata.modified()),
        created_ms: system_time_ms(metadata.created()),
        hidden: handle_attributes & attr::HIDDEN != 0,
        system: handle_attributes & attr::SYSTEM != 0,
        transparent: after.transparent,
    };
    Ok(Opened { file, meta, id })
}

#[cfg(unix)]
fn open_regular_unix(path: &Path, expected: &Path, scoped: bool) -> Result<Opened, OpenError> {
    use std::os::unix::fs::MetadataExt;
    let opened = if scoped {
        crate::unix::open_scoped_read(path)
    } else {
        crate::unix::open_read_nofollow(path)
    };
    let file = match opened {
        Ok(file) => file,
        Err(error) if crate::unix::is_nofollow_refusal(&error) => {
            return Err(OpenError::NotRegular(EntryKind::Symlink));
        }
        Err(error) if crate::unix::is_special_refusal(&error) => {
            return Err(OpenError::NotRegular(EntryKind::Special));
        }
        Err(error) => return Err(OpenError::Io(error)),
    };
    let metadata = file.metadata().map_err(OpenError::Io)?;
    if !metadata.is_file() {
        return Err(OpenError::NotRegular(if metadata.is_dir() {
            EntryKind::Dir
        } else {
            EntryKind::Special
        }));
    }
    let current = fs::symlink_metadata(path).map_err(OpenError::Io)?;
    if current.file_type().is_symlink()
        || current.dev() != metadata.dev()
        || current.ino() != metadata.ino()
    {
        return Err(OpenError::PathChanged);
    }
    #[cfg(target_os = "linux")]
    {
        // /proc 不可用（极少见）时无法复核，跳过这一项；其他错误照常返回。
        match crate::unix::proc_fd_path(&file) {
            Ok(actual) => {
                let expected = std::path::absolute(expected).map_err(OpenError::Io)?;
                if !unix_paths_equal(
                    actual.as_os_str().as_encoded_bytes(),
                    expected.as_os_str().as_encoded_bytes(),
                ) {
                    return Err(OpenError::PathChanged);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(OpenError::Io(error)),
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = expected;
    let meta = SourceMeta {
        kind: EntryKind::File,
        len: metadata.len(),
        modified_ms: system_time_ms(metadata.modified()),
        created_ms: system_time_ms(metadata.created()),
        hidden: path
            .file_name()
            .and_then(|name| name.as_encoded_bytes().first())
            == Some(&b'.'),
        system: false,
        transparent: false,
    };
    let id = FileId::new(metadata.dev(), u128::from(metadata.ino()));
    Ok(Opened { file, meta, id })
}

// ---------- 纯函数：备用数据流（NTFS） ----------

/// 一个文件最多枚举的数据流条数（ADR-0036 D67）：超出按枚举失败处理（正常文件只有几条，几万条只可能是刻意构造的）。
pub const MAX_STREAMS: usize = 10_000;
/// 按句柄枚举时缓冲的上限（字节）：每条至多 24 字节头加 `:255 个字符:$DATA` 的名称，[`MAX_STREAMS`] 条放得下。
/// 只在 Windows 上用得到（其它平台的 [`alternate_streams_of`] 恒为空）。
#[cfg(windows)]
const STREAM_INFO_MAX_BYTES: usize = 8 * 1024 * 1024;

/// 枚举到的一条数据流（系统给出的名称形如 `:名称:类型`）的分类，见 [`classify_stream_entry`]。
#[derive(Clone, PartialEq, Eq)]
pub enum StreamEntryKind {
    /// 无名的主数据流 `::$DATA`（文件内容本身）。
    Main,
    /// `Zone.Identifier`（不区分大小写）：导入按 D31 单独处理，不作为流文档。
    ZoneIdentifier,
    /// 不是 `$DATA` 类型的流（`$LOGGED_UTILITY_STREAM` 等系统流），或系统给出的名称格式不对：不收。
    Other,
    /// 有名的 `$DATA` 流：名称（UTF-16 单元，不含冒号与类型后缀）。**不可信文本**，尚未经 [`is_valid_stream_name`] 校验。
    Named(Vec<u16>),
}

impl fmt::Debug for StreamEntryKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 不输出流名（红线 1）。
        match self {
            Self::Main => f.write_str("Main"),
            Self::ZoneIdentifier => f.write_str("ZoneIdentifier"),
            Self::Other => f.write_str("Other"),
            Self::Named(units) => write!(f, "Named({} units)", units.len()),
        }
    }
}

/// 把系统给出的流名（`FILE_STREAM_INFO.StreamName` 或 `WIN32_FIND_STREAM_DATA.cStreamName`，形如 `:名称:类型`）分类。
/// 类型取最后一个冒号之后（NTFS 的流名里不会有冒号）；类型不是 `$DATA`（不区分 ASCII 大小写）、不以冒号开头、
/// 缺少第二个冒号的都是 [`StreamEntryKind::Other`]。纯函数，所有平台可测。
pub fn classify_stream_entry(units: &[u16]) -> StreamEntryKind {
    const COLON: u16 = b':' as u16;
    let Some(rest) = units.strip_prefix(&[COLON]) else {
        return StreamEntryKind::Other;
    };
    let Some(split) = rest.iter().rposition(|unit| *unit == COLON) else {
        return StreamEntryKind::Other;
    };
    let (name, kind) = (&rest[..split], &rest[split + 1..]);
    if !ascii_units_eq_ignore_case(kind, "$DATA") {
        return StreamEntryKind::Other;
    }
    if name.is_empty() {
        StreamEntryKind::Main
    } else if ascii_units_eq_ignore_case(name, "Zone.Identifier") {
        StreamEntryKind::ZoneIdentifier
    } else {
        StreamEntryKind::Named(name.to_vec())
    }
}

/// UTF-16 单元与一个 ASCII 文本是否相等（不区分 ASCII 大小写）。
fn ascii_units_eq_ignore_case(units: &[u16], text: &str) -> bool {
    units.len() == text.len()
        && units.iter().zip(text.bytes()).all(|(unit, byte)| {
            u8::try_from(*unit).is_ok_and(|unit| unit.eq_ignore_ascii_case(&byte))
        })
}

/// 解析 `GetFileInformationByHandleEx(FileStreamInfo)` 的缓冲：一串 `FILE_STREAM_INFO`（`NextEntryOffset` u32、
/// `StreamNameLength` u32（字节）、`StreamSize` i64、`StreamAllocationSize` i64、`StreamName` UTF-16），返回每条的
/// 原始名称与大小。空缓冲是没有流。
///
/// 缓冲来自系统调用，但仍按不可信输入设界：每条的头与名称必须落在缓冲之内、名称长度是偶数、`NextEntryOffset` 至少跨过
/// 本条的头（不会原地打转），条数至多 [`MAX_STREAMS`]；任何一项不满足返回 `None`（调用方按枚举失败处理）。纯函数。
pub fn parse_stream_info(buffer: &[u8]) -> Option<Vec<(Vec<u16>, u64)>> {
    const HEADER: usize = 24;
    let read_u32 = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(buffer.get(at..at + 4)?.try_into().ok()?))
    };
    let read_i64 = |at: usize| -> Option<i64> {
        Some(i64::from_le_bytes(buffer.get(at..at + 8)?.try_into().ok()?))
    };
    let mut entries = Vec::new();
    if buffer.is_empty() {
        return Some(entries);
    }
    let mut offset = 0usize;
    loop {
        if entries.len() >= MAX_STREAMS {
            return None;
        }
        let next = read_u32(offset)? as usize;
        let name_len = read_u32(offset + 4)? as usize;
        let size = read_i64(offset + 8)?;
        let start = offset.checked_add(HEADER)?;
        let end = start.checked_add(name_len)?;
        if !name_len.is_multiple_of(2) {
            return None;
        }
        let name: Vec<u16> = buffer
            .get(start..end)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        entries.push((name, u64::try_from(size).unwrap_or(0)));
        if next == 0 {
            return Some(entries);
        }
        if next < HEADER {
            return None;
        }
        offset = offset.checked_add(next)?;
    }
}

/// 流名是否可以作为文档收入、作为**同一个文件**的 `:流名` 打开（ADR-0036 D67、D61 第 6 点“名称不可信”）：
/// 非空、至多 255 个单元（Windows 是 UTF-16 单元，其它平台按字节）、不含冒号、两种路径分隔符、NUL 与 C0 控制字符。
/// 不合格的流由导入记为跳过（`invalid_name`），不打开。纯函数。
pub fn is_valid_stream_name(name: &OsStr) -> bool {
    alternate_stream_name_ok(name)
}

// ---------- 对外函数：备用数据流（NTFS） ----------

/// 系统给出的原始流名转成 [`AlternateStream`]：只保留有名的 `$DATA` 流（主数据流、`Zone.Identifier`、其它类型都不要）。
#[cfg(windows)]
fn named_streams(raw: Vec<(Vec<u16>, u64)>) -> Vec<AlternateStream> {
    use std::os::windows::ffi::OsStringExt;
    raw.into_iter()
        .filter_map(|(units, size)| match classify_stream_entry(&units) {
            StreamEntryKind::Named(name) => Some(AlternateStream {
                name: OsString::from_wide(&name),
                size,
            }),
            _ => None,
        })
        .collect()
}

/// 枚举一个普通文件的备用数据流（ADR-0036 D67、PRS-004）：Windows NTFS 上的 `文件名:流名`。**按路径**查询
/// （`FindFirstStreamW`）；导入用基于已打开句柄的 [`alternate_streams_of`]，这里留给只有路径的调用方。
///
/// - 只应对已经由 [`open_regular`] 成功打开的普通文件调用（与 [`zone_identifier_raw`] 相同的约定）：不跟随链接，
///   不对目录、链接或特殊文件枚举；
/// - 不列出主数据流（`::$DATA`）、`Zone.Identifier`（由导入按 D31 单独处理）与非 `$DATA` 类型的系统流；
///   流名按原始编码返回，**不可信**，可能不满足 [`is_valid_stream_name`]（由调用方判断并记原因）；
/// - 非 NTFS 卷、其它平台、没有备用数据流都返回空列表；读取失败（权限、共享冲突、流的个数超过 [`MAX_STREAMS`]）原样返回。
pub fn alternate_streams(path: &Path) -> io::Result<Vec<AlternateStream>> {
    #[cfg(windows)]
    {
        let native = native_path(path)?;
        Ok(named_streams(crate::win::find_streams(
            &native,
            MAX_STREAMS,
        )?))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(Vec::new())
    }
}

/// 枚举一个**已打开**的普通文件的备用数据流（ADR-0036 D67），规则同 [`alternate_streams`]。
///
/// 枚举基于 [`open_regular`] 打开并复核过的那个句柄（`GetFileInformationByHandleEx(FileStreamInfo)`），所以列出的就是
/// 打开的那个文件的流，不会因为打开之后路径被换掉而列出另一个文件的流。文件系统或过滤驱动不支持按句柄查询时（FAT、
/// 部分网络文件系统）退回按 `path` 查询（`FindFirstStreamW`）：那一步与打开之间有窗口，但每条流打开之后还要经
/// [`open_alternate_stream_checked`] 核对与宿主是同一个文件，内容不会张冠李戴，最坏是列出的名字对不上、打开失败。
/// `path` 是打开宿主时用的路径。其它平台恒为空。
pub fn alternate_streams_of(opened: &Opened, path: &Path) -> io::Result<Vec<AlternateStream>> {
    #[cfg(windows)]
    {
        match crate::win::stream_info(&opened.file, STREAM_INFO_MAX_BYTES)? {
            Some(buffer) => {
                let raw = parse_stream_info(&buffer).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "数据流信息的格式不对")
                })?;
                Ok(named_streams(raw))
            }
            None => alternate_streams(path),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (opened, path);
        Ok(Vec::new())
    }
}

/// 打开宿主文件的一条备用数据流并核对（ADR-0036 D67）：`path` 是打开宿主时用的路径，`host` 是宿主句柄的标识
/// （[`Opened::id`]），`name` 是 [`AlternateStream::name`]（不可信）。
///
/// - 名称先经 [`is_valid_stream_name`] 校验，不合格返回 `OpenError::Io(InvalidInput)`，不打开；
/// - 只读打开 `<路径>:<流名>`，带 `OPEN_REPARSE_POINT`（不跟随链接，同 [`zone_identifier_raw`]）；
/// - 打开后核对：句柄是磁盘文件，**卷序列号与文件 ID 等于 `host`**——宿主在枚举之后被换成链接、别的文件，或中间目录被换，
///   打开的就不是同一个文件，返回 [`OpenError::PathChanged`]（句柄已关闭，没有读取任何内容）；
/// - 返回的 `meta.len` 是这条流的长度（句柄上的大小按流计），时间与属性是宿主文件的。
///
/// 其它平台返回 `OpenError::Io(Unsupported)`。
pub fn open_alternate_stream_checked(
    path: &Path,
    name: &OsStr,
    host: FileId,
) -> Result<Opened, OpenError> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let file = open_alternate_stream(path, name).map_err(OpenError::Io)?;
        if !crate::win::file_type_is_disk(&file) {
            return Err(OpenError::NotRegular(EntryKind::Special));
        }
        let id = crate::win::file_identity(&file).map_err(OpenError::Io)?;
        if id != host {
            return Err(OpenError::PathChanged);
        }
        let metadata = file.metadata().map_err(OpenError::Io)?;
        let attributes = metadata.file_attributes();
        let meta = SourceMeta {
            kind: EntryKind::File,
            len: metadata.len(),
            modified_ms: system_time_ms(metadata.modified()),
            created_ms: system_time_ms(metadata.created()),
            hidden: attributes & attr::HIDDEN != 0,
            system: attributes & attr::SYSTEM != 0,
            transparent: false,
        };
        Ok(Opened { file, meta, id })
    }
    #[cfg(not(windows))]
    {
        let _ = (path, name, host);
        Err(OpenError::Io(io::Error::new(
            io::ErrorKind::Unsupported,
            "alternate data streams are only available on Windows",
        )))
    }
}

/// 打开一个备用数据流，只读（ADR-0036 D67）。`path` 的约定同 [`alternate_streams`]：已经 [`open_regular`] 成功打开并
/// 复核过的普通文件；`name` 是 [`AlternateStream::name`]，**不可信**：这里先校验它不含冒号、路径分隔符、NUL 与控制字符
/// （长度 1–255），不合格返回 `InvalidInput`，合格后只作为**同一个文件**的 `:流名` 打开，不当作路径。
///
/// 非 Windows 返回 `io::ErrorKind::Unsupported`。只打开、不核对：导入用 [`open_alternate_stream_checked`]
/// （核对与宿主是同一个文件）。
///
/// Windows 的实现复用 `win.rs` 的按流打开（与 [`zone_identifier_raw`] 同一条路）。
pub fn open_alternate_stream(path: &Path, name: &OsStr) -> io::Result<File> {
    if !alternate_stream_name_ok(name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid alternate stream name",
        ));
    }
    #[cfg(windows)]
    {
        // 与 `zone_identifier_raw` 同一条路：先转 `\\?\` 形式，再把流名接在同一个文件的冒号之后。
        let mut stream = native_path(path)?.into_owned().into_os_string();
        stream.push(":");
        stream.push(name);
        crate::win::open_stream_for_read(Path::new(&stream))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "alternate data streams are only available on Windows",
        ))
    }
}

/// 流名是否可接受：非空、至多 255 个单元、不含冒号（`:`, 0x3A）、两种路径分隔符（`\`, `/`）、NUL 与控制字符。
/// 纯函数；其它平台上按同一规则对 `OsStr` 的字节检查（见实现）。
fn alternate_stream_name_ok(name: &OsStr) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let units: Vec<u16> = name.encode_wide().collect();
        !units.is_empty()
            && units.len() <= 255
            && units
                .iter()
                .all(|unit| !matches!(*unit, 0x0000 | 0x002F | 0x003A | 0x005C) && *unit >= 0x0020)
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::ffi::OsStrExt;
        let bytes = name.as_bytes();
        !bytes.is_empty()
            && bytes.len() <= 255
            && bytes
                .iter()
                .all(|byte| !matches!(*byte, 0x00 | b'/' | b':' | b'\\') && *byte >= 0x20)
    }
}

// ---------- 对外函数：Zone.Identifier ----------

/// 读取文件的 `Zone.Identifier` 备用数据流的**原始字节**（至多 [`ZONE_STREAM_MAX`]），不解析（D31）；
/// 解析是另一步（[`parse_zone_identifier`]），原始字节作为证据原样保存。
///
/// 只应对已经由 [`open_regular`] 成功打开的普通文件调用。仅 Windows：用 `\\?\` 路径加 `OPEN_REPARSE_POINT`
/// 只读打开 `<路径>:Zone.Identifier`；没有该数据流、非 NTFS 卷（不支持备用数据流）、数据流为空都返回
/// `Ok(None)`；其他错误（权限、共享冲突）原样返回，调用者可以当作“没有来源信息”。其他平台恒 `Ok(None)`。
/// 内容可能含令牌，放在 `Zeroizing` 里，调用者按敏感值保存。
pub fn zone_identifier_raw(path: &Path) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    #[cfg(windows)]
    {
        use std::io::Read;
        // ERROR_FILE_NOT_FOUND、ERROR_PATH_NOT_FOUND、ERROR_NOT_SUPPORTED、ERROR_INVALID_NAME、ERROR_INVALID_PARAMETER
        const NO_STREAM: [i32; 5] = [2, 3, 50, 123, 87];
        let mut stream = native_path(path)?.into_owned().into_os_string();
        stream.push(":Zone.Identifier");
        let file = match crate::win::open_stream_for_read(Path::new(&stream)) {
            Ok(file) => file,
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    || error
                        .raw_os_error()
                        .is_some_and(|code| NO_STREAM.contains(&code)) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let mut raw = Zeroizing::new(Vec::with_capacity(ZONE_STREAM_MAX));
        file.take(ZONE_STREAM_MAX as u64).read_to_end(&mut raw)?;
        Ok((!raw.is_empty()).then_some(raw))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(None)
    }
}

/// 读取并解析 `Zone.Identifier`：[`zone_identifier_raw`] 加 [`parse_zone_identifier`]（不保留原始字节）。
///
/// **导入与随手记不得调用本函数**（xtask R11）：导入要同时保存原始字节作为证据，所以在 `ingest/file.rs` 里分两步做
/// （先 [`zone_identifier_raw`]，再唯一的 [`parse_zone_identifier`] 调用点）。这里保留它，让设计第 17 节的接口与测试完整。
pub fn zone_identifier(path: &Path) -> io::Result<Option<ZoneInfo>> {
    Ok(zone_identifier_raw(path)?.and_then(|raw| parse_zone_identifier(&raw)))
}
