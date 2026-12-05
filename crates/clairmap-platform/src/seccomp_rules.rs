//! Linux 沙箱的规则表：seccomp 的三层过滤器与 Landlock 规则集（L2 轨道；规范第 4.6、4.7 节，ADR-0034 第 7.3 节）。
//!
//! **纯数据**：调用号、常量与 BPF 指令都由本文件及其子模块自带，不依赖只在 Linux 上编译的 crate，不写 `unsafe`，
//! 全平台编译，在 Windows 开发机上也能单测（表驱动地断言每个调用号在每层的动作）。安装在 `sandbox_unix.rs`（L1 轨道）：
//! [`build_filters`] 的三段程序按 C、B、A 次序带线程同步安装；[`landlock_rules`] 交给 `landlock` crate 施加。
//!
//! # 三层过滤器（规范第 4.7.1 节）
//!
//! | 层 | [`FilterSet`] 的字段 | 内容 | 命中时 |
//! |---|---|---|---|
//! | C | `clone3` | `clone3` | 返回 ENOSYS，让运行库退回 `clone` |
//! | B | `deny` | 写方式打开、按路径的调用、`socket` 与 `socketpair` | 返回 EACCES，让自检与预期内的失败可以观察到 |
//! | A | `allow` | 缺省拒绝的白名单 | 放行；名单外按违规动作处理 |
//!
//! - C、B 两层管到的调用在 A 层放行（内核对一个调用取各层里最严格的动作：终止 > 陷入 > 返回错误码 > 放行）。
//! - 三层**都**以架构检查开头：非 x86_64 的调用约定（`int 0x80` 的 i386 调用）、带 x32 位的调用号，动作与 A 层的违规动作一致
//!   （X3、W6）。三层里都不出现“只终止线程”（`SECCOMP_RET_KILL_THREAD`）。
//! - 违规动作（规范第 4.7.2 节）：有“终止进程”（[`ViolationAction::KillProcess`]）就用它；没有时（3.10 内核）用
//!   [`ViolationAction::Trap`]，A 层同时把 `rt_sigaction` 限制为“信号编号不是 SIGSYS”，处理器由调用方保证不存在。
//! - A 层不放行 `seccomp`、`prctl(PR_SET_SECCOMP)`、`io_uring_*`、`execve`、`uname`；`write` 只允许 fd 1、2。
//!
//! # 与规范第 4.7 节的取舍（报告里逐条列了）
//!
//! - `tkill`、`tgkill`、`kill` 一个都不放行：[`FilterParams`] 里没有自身进程号，“目标必须等于自身”写不进过滤器；
//!   worker 不再用 abort 结束，实测的最小清单也不需要它们。
//! - `fcntl` 只放行复制描述符与读改标志的六个命令：规范写的是整个 `fcntl`，但 `F_SETOWN` 一类能把 `SIGIO` 定向到别的进程。
//! - `prlimit64`、`ioctl` 不放行（规范第 4.7.3 节的产品清单里没有它们，第 4.7.4 节的条件放行因此不出现）。
//! - L1 的 B 层另拒绝的是只读的按路径调用；写类的按路径调用留在 A 层终止。
//!
//! 子模块（都是私有的）：`x86_64` 是调用号表，`bpf` 是指令常量、组装与校验，`rules` 是三层规则表与编译，
//! `landlock` 是 Landlock 的位表，`tests` 是单元测试（含测试用的 BPF 解释器）。

use std::fmt;
use std::path::{Path, PathBuf};

mod bpf;
mod landlock;
mod rules;
mod x86_64;

#[cfg(test)]
mod tests;

/// 过滤器层数：外部读回 `Seccomp_filters` 的期望下限（规范第 4.10 节）。
pub const FILTER_LAYERS: u8 = 3;

/// `AUDIT_ARCH_X86_64`：`seccomp_data.arch` 的期望值。
pub const AUDIT_ARCH_X86_64: u32 = 0xC000_003E;

/// x32 调用号的标志位（带它的调用号按违规处理）。
pub const X32_SYSCALL_BIT: u32 = 0x4000_0000;

/// `SECCOMP_RET_KILL_PROCESS`：终止整个进程（内核 4.14 起；3.10 把这个值当作“只终止线程”，所以要先探测）。
pub const SECCOMP_RET_KILL_PROCESS: u32 = 0x8000_0000;
/// `SECCOMP_RET_KILL_THREAD`：只终止线程。三层过滤器里都不得出现这个值。
pub const SECCOMP_RET_KILL_THREAD: u32 = 0x0000_0000;
/// `SECCOMP_RET_TRAP`：不执行调用，向调用线程发 SIGSYS（`si_code` 为 `SYS_SECCOMP`）。
pub const SECCOMP_RET_TRAP: u32 = 0x0003_0000;
/// `SECCOMP_RET_ERRNO`：不执行调用，返回低 16 位的错误码。
pub const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;
/// `SECCOMP_RET_ALLOW`：放行。
pub const SECCOMP_RET_ALLOW: u32 = 0x7FFF_0000;

/// `LANDLOCK_ACCESS_FS_EXECUTE`：执行文件（ABI 1）。
pub const LANDLOCK_ACCESS_FS_EXECUTE: u64 = 1 << 0;
/// `LANDLOCK_ACCESS_FS_WRITE_FILE`：以写方式打开（ABI 1）。
pub const LANDLOCK_ACCESS_FS_WRITE_FILE: u64 = 1 << 1;
/// `LANDLOCK_ACCESS_FS_READ_FILE`：以读方式打开（ABI 1）。
pub const LANDLOCK_ACCESS_FS_READ_FILE: u64 = 1 << 2;
/// `LANDLOCK_ACCESS_FS_READ_DIR`：打开或列出目录（ABI 1）。
pub const LANDLOCK_ACCESS_FS_READ_DIR: u64 = 1 << 3;
/// `LANDLOCK_ACCESS_FS_REMOVE_DIR`（ABI 1）。
pub const LANDLOCK_ACCESS_FS_REMOVE_DIR: u64 = 1 << 4;
/// `LANDLOCK_ACCESS_FS_REMOVE_FILE`（ABI 1）。
pub const LANDLOCK_ACCESS_FS_REMOVE_FILE: u64 = 1 << 5;
/// `LANDLOCK_ACCESS_FS_MAKE_CHAR`（ABI 1）。
pub const LANDLOCK_ACCESS_FS_MAKE_CHAR: u64 = 1 << 6;
/// `LANDLOCK_ACCESS_FS_MAKE_DIR`（ABI 1）。
pub const LANDLOCK_ACCESS_FS_MAKE_DIR: u64 = 1 << 7;
/// `LANDLOCK_ACCESS_FS_MAKE_REG`（ABI 1）。
pub const LANDLOCK_ACCESS_FS_MAKE_REG: u64 = 1 << 8;
/// `LANDLOCK_ACCESS_FS_MAKE_SOCK`（ABI 1）。
pub const LANDLOCK_ACCESS_FS_MAKE_SOCK: u64 = 1 << 9;
/// `LANDLOCK_ACCESS_FS_MAKE_FIFO`（ABI 1）。
pub const LANDLOCK_ACCESS_FS_MAKE_FIFO: u64 = 1 << 10;
/// `LANDLOCK_ACCESS_FS_MAKE_BLOCK`（ABI 1）。
pub const LANDLOCK_ACCESS_FS_MAKE_BLOCK: u64 = 1 << 11;
/// `LANDLOCK_ACCESS_FS_MAKE_SYM`（ABI 1）。
pub const LANDLOCK_ACCESS_FS_MAKE_SYM: u64 = 1 << 12;
/// `LANDLOCK_ACCESS_FS_REFER`：跨目录链接或改名（ABI 2）。
pub const LANDLOCK_ACCESS_FS_REFER: u64 = 1 << 13;
/// `LANDLOCK_ACCESS_FS_TRUNCATE`：截断（ABI 3）。
pub const LANDLOCK_ACCESS_FS_TRUNCATE: u64 = 1 << 14;
/// `LANDLOCK_ACCESS_FS_IOCTL_DEV`：对设备文件 `ioctl`（ABI 5）。
pub const LANDLOCK_ACCESS_FS_IOCTL_DEV: u64 = 1 << 15;
/// `LANDLOCK_ACCESS_FS_RESOLVE_UNIX`：按路径连接 Unix 域套接字（ABI 9）。
pub const LANDLOCK_ACCESS_FS_RESOLVE_UNIX: u64 = 1 << 16;

/// `LANDLOCK_ACCESS_NET_BIND_TCP`（ABI 4）。
pub const LANDLOCK_ACCESS_NET_BIND_TCP: u64 = 1 << 0;
/// `LANDLOCK_ACCESS_NET_CONNECT_TCP`（ABI 4）。
pub const LANDLOCK_ACCESS_NET_CONNECT_TCP: u64 = 1 << 1;
/// `LANDLOCK_ACCESS_NET_BIND_UDP`（ABI 10）。
pub const LANDLOCK_ACCESS_NET_BIND_UDP: u64 = 1 << 2;
/// `LANDLOCK_ACCESS_NET_CONNECT_SEND_UDP`（ABI 10）。
pub const LANDLOCK_ACCESS_NET_CONNECT_SEND_UDP: u64 = 1 << 3;

/// `LANDLOCK_SCOPE_ABSTRACT_UNIX_SOCKET`：连接抽象 Unix 套接字（ABI 6）。
pub const LANDLOCK_SCOPE_ABSTRACT_UNIX_SOCKET: u64 = 1 << 0;
/// `LANDLOCK_SCOPE_SIGNAL`：向其他进程发信号（ABI 6）。
pub const LANDLOCK_SCOPE_SIGNAL: u64 = 1 << 1;

/// `LANDLOCK_RESTRICT_SELF_LOG_SAME_EXEC_OFF`（ABI 7）。
pub const LANDLOCK_RESTRICT_SELF_LOG_SAME_EXEC_OFF: u32 = 1 << 0;
/// `LANDLOCK_RESTRICT_SELF_LOG_NEW_EXEC_ON`（ABI 7）。
pub const LANDLOCK_RESTRICT_SELF_LOG_NEW_EXEC_ON: u32 = 1 << 1;
/// `LANDLOCK_RESTRICT_SELF_LOG_SUBDOMAINS_OFF`（ABI 7）。
pub const LANDLOCK_RESTRICT_SELF_LOG_SUBDOMAINS_OFF: u32 = 1 << 2;
/// `LANDLOCK_RESTRICT_SELF_TSYNC`：作用于全部线程（ABI 8）。
pub const LANDLOCK_RESTRICT_SELF_TSYNC: u32 = 1 << 3;

/// 本文件知道的最高 Landlock ABI；更高的 ABI 按它生成（见 [`landlock_rules`]）。
pub const MAX_KNOWN_LANDLOCK_ABI: u8 = landlock::MAX_KNOWN_ABI;

/// 一条经典 BPF 指令，与内核的 `struct sock_filter` 同布局（8 字节）。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SockFilter {
    pub code: u16,
    pub jt: u8,
    pub jf: u8,
    pub k: u32,
}

/// 违规动作（规范第 4.7.2 节）。没有“只终止线程”这一选项：禁止退到它。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViolationAction {
    /// `SECCOMP_RET_KILL_PROCESS`：能力探测确认可用时用它。
    KillProcess,
    /// `SECCOMP_RET_TRAP` 且 worker 不为 SIGSYS 装处理器（3.10 内核等没有“终止进程”时）；A 层同时限制 `rt_sigaction`。
    Trap,
}

/// B 层的范围（规范第 4.7.1 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReadScope {
    /// L2：有 Landlock 管读；B 层拒绝写方式打开、按路径查元数据、`creat`、`openat2`、`chdir`、`socket`、`socketpair`。
    Landlock,
    /// L1：没有 Landlock，仅锁死；B 层在 L2 的基础上另拒绝任何标志的 `open`、`openat` 与其余按路径的调用。
    LockOnly,
}

/// [`build_filters`] 的输入。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FilterParams {
    pub action: ViolationAction,
    pub scope: ReadScope,
}

/// 三层过滤器的 BPF 程序（规范第 4.7.1 节）。每段都是完整的程序（含本产品生成的架构检查），可直接交给内核。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilterSet {
    /// C 层（第一个安装）：`clone3` 返回 ENOSYS。
    pub clone3: Vec<SockFilter>,
    /// B 层（第二个安装）：返回 EACCES 的那一组。
    pub deny: Vec<SockFilter>,
    /// A 层（最后安装）：缺省拒绝的白名单。
    pub allow: Vec<SockFilter>,
}

impl FilterSet {
    /// 按安装次序（C、B、A）给出三段程序。
    pub fn in_install_order(&self) -> [&[SockFilter]; 3] {
        [&self.clone3, &self.deny, &self.allow]
    }
}

/// 生成三层过滤器（规范第 4.7 节）。纯函数：不打开任何路径，不做系统调用。
///
/// - 每段程序都已按内核校验器的规则检查过（指令数上限、跳转目标、以返回指令结尾、读取不越界）；
///   生成的程序无效时返回 [`RulesError::TooLong`]，不会把装不上的程序交出去。
/// - 只支持 x86_64：别的架构返回 [`RulesError::Unsupported`]（调用号表与架构检查都是 x86_64 的）。
///   与操作系统无关，Windows 开发机上同样能生成、单测。
/// - 安装要求（次序、线程同步、SIGSYS 守卫）见 ADR-0034 第 7.3 节与规范第 4.6 节；函数本身不施加任何东西。
pub fn build_filters(params: &FilterParams) -> Result<FilterSet, RulesError> {
    if !cfg!(target_arch = "x86_64") {
        return Err(RulesError::Unsupported);
    }
    rules::build(params)
}

/// Landlock 的一条路径规则：`path` 之下允许的文件访问权（`LANDLOCK_ACCESS_FS_*` 位）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathRule {
    pub path: PathBuf,
    pub access: u64,
}

/// Landlock 规则集定义（规范第 4.6 节第 4 步）。位的取值与内核 uapi 一致；由 L1 转换成 `landlock` crate 的类型施加。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LandlockRules {
    /// 按这个 ABI 生成（探测到的 ABI 高于 [`MAX_KNOWN_LANDLOCK_ABI`] 时是后者）。
    pub abi: u8,
    /// 管控的全部文件访问权（该 ABI 的全集）。
    pub handled_fs: u64,
    /// 管控的网络访问权（ABI 4 起全集、不加任何端口规则；只记录的加固项，不计入 N）；更低的 ABI 为 0。
    pub handled_net: u64,
    /// 作用域限制（ABI 6 起；只记录的加固项）；更低的 ABI 为 0。
    pub scoped: u64,
    /// `landlock_restrict_self` 的标志（ABI 8 起含“作用于全部线程”，硬性要求）。
    pub restrict_flags: u32,
    /// 路径规则：`runtime` 子目录授读文件、读目录、执行；设备文件授读文件。
    pub paths: Vec<PathRule>,
}

/// 生成 Landlock 规则集（规范第 4.6 节第 4 步）。纯函数，不打开任何路径。
///
/// - `abi` 为 0（本机没有 Landlock）返回 [`RulesError::Unsupported`]；高于 [`MAX_KNOWN_LANDLOCK_ABI`] 时按最高已知版本
///   生成，[`LandlockRules::abi`] 是实际使用的版本，调用方比对后可以提醒。
/// - `runtime_dir` 授读文件、读目录、执行；`read_files` 的每一项授读文件。路径原样写入，由施加的一方打开。
pub fn landlock_rules(
    abi: u8,
    runtime_dir: &Path,
    read_files: &[&Path],
) -> Result<LandlockRules, RulesError> {
    landlock::build(abi, runtime_dir, read_files)
}

/// 规则生成失败。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RulesError {
    /// 本产品不支持该目标架构（x86_64 之外），或本机没有 Landlock（ABI 0）。
    Unsupported,
    /// 不认识的 Landlock ABI（高于本文件知道的最高版本时，L2 定按最高已知版本处理还是拒绝）。
    /// 现在的选择是按最高已知版本处理，所以不会返回这个值；留给改判时用。
    UnknownAbi(u8),
    /// 生成的程序无效：超过内核的指令数上限（`BPF_MAXINSNS`）、跳转越界、读取越过 `seccomp_data` 或没有以返回指令结尾。
    TooLong,
}

impl fmt::Display for RulesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("沙箱规则不支持本架构，或本机没有 Landlock"),
            Self::UnknownAbi(abi) => write!(f, "不认识的 Landlock ABI {abi}"),
            Self::TooLong => f.write_str("生成的过滤器无效：超过指令数上限或跳转越界"),
        }
    }
}

impl std::error::Error for RulesError {}
