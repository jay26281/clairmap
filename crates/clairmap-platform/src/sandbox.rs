//! 沙箱启动与 worker 自施加的安全门面（ADR-0034 第 5、7 节；sandbox 规范第 3、4、7 节）。
//!
//! 切片 3 第 0 步冻结本文件的公开类型与函数签名：之后 W（Windows 启动）、L1（Linux 启动与施加）、
//! L2（seccomp 与 Landlock 规则）、K（`clairmap-worker`）、BR-2（broker 的进程管理与等级）各轨道照它并行开发，
//! **不再改本文件**；确需改动交主会话合并。本文件不写 `unsafe`，按 `cfg` 转到平台文件：
//!
//! - `sandbox_win.rs`：Windows 的启动、读回、WER 相关、worker 自施加与自检（W 轨道）；
//! - `sandbox_unix.rs`：Linux 的 `fork`/`exec`、读回、核心不可转储、worker 自施加与自检（L1 轨道）；macOS 在 M1 一律“不支持”；
//! - `seccomp_rules.rs`：三层过滤器与 Landlock 规则集，纯数据，全平台编译（L2 轨道）。
//!
//! 风格同 [`crate::harden`]、[`crate::private_dir`]、[`crate::volume`]：自由函数加纯数据结果。等级判定不在这里：
//! 本模块只给出“施加了什么、读回看到什么”，由核心的纯函数（BR-2 的 `level.rs`，规范第 5.2 节）算等级。
//!
//! # 分两侧
//!
//! - **核心一侧**（只由 `clairmap-core` 的 `infra/sandbox/` 调用，`cargo xtask arch` 检查；测试代码豁免）：
//!   [`launch`] 与 [`Sandboxed`]、[`probe`]、[`spawn_guard`]、Windows 的 WER 排除登记与机器级转储配置、
//!   挂住的 WerFault、卷根目录与 `runtime` 子目录的授权，Linux 的 [`make_core_nondumpable`]。
//! - **worker 一侧**（只由 `clairmap-worker` 调用）：[`confine`]。
//!
//! # 读回值的三种状态
//!
//! 读回与探测的每一项都是 [`Observed`]：读到的值、“本机没有这一项”（如 3.10 内核的 `/proc/<pid>/status`
//! 没有 `Seccomp_filters` 字段，规范第 4.10 节“字段存在才检查”）、“读不到”。读不到一律按保守处理：
//! 核心把它当作对应能力拿不到或读回不一致，不当作通过。
//!
//! # 子进程创建的锁
//!
//! 进程内全部子进程创建共用 [`spawn_guard`] 这一把锁（规范第 4.3 节“句柄”、第 4.11 节）：Windows 上 worker 的管道端
//! 只在持锁期间设为可继承，持锁期间别的子进程创建（标准库的 `Command` 在 Windows 上继承全部可继承句柄）
//! 就拿不到它们。本 crate 的剪贴板工具调用也经这把锁。
//!
//! # 平台文件要提供的内部接口（W、L1 实现时对照）
//!
//! `imp` 是 `sandbox_win`（Windows）或 `sandbox_unix`（Linux 与 macOS）：
//!
//! - `Confined`（不可 `Clone`，`Send`）：`pid(&self) -> u32`、`take_stdio(&mut self) -> Option<WorkerPipes>`、
//!   `readback(&self) -> Readback`、`kill(&self)`、`kill_handle(&self) -> ConfinedKill`、
//!   `wait_timeout(&mut self, Duration) -> io::Result<Option<ExitInfo>>`、`memory_limit_hit(&self) -> bool`、
//!   `cpu_limit_hit(&self) -> bool`、`terminate_and_reap(&mut self)`（[`Sandboxed`] 的 `Drop` 调它，须幂等）；
//! - `ConfinedKill`（`Clone + Send + Sync`）：`kill(&self)`，进程已回收后为空操作，不得因进程号复用误杀；
//! - `launch(&LaunchSpec) -> Result<Confined, LaunchError>`：门面已校验通用字段并**持有 [`spawn_guard`]**，平台实现不得再取这把锁；
//! - `probe() -> CapabilityProbe`：若要创建探测子进程，自己在创建前后取 [`spawn_guard`]；
//! - Windows 另有 `wer_exclusion_status`、`register_wer_exclusion`、`unregister_wer_exclusion`、`machine_dump_config`、
//!   `reap_wer_fault(&Confined)`、`hung_wer_fault(&Confined, Duration)`、`volume_roots`、`volume_root_of`；
//!   Unix 另有 `make_core_nondumpable`、`confine_lock_down`、`confine_list_fds`、`confine_fd_self_check`、`confine_path_self_check`；
//! - 两边都有 `runtime_dir_status`、`grant_runtime_dir`、`confine_first_line`、`confine_net_self_check`、`confine_exit_reserved`；
//!   Windows 另有 `confine_probe_roots`。
//! - [`confine::ReservedExitAlloc`] 的 `unsafe impl GlobalAlloc` 由 W、L1 各写在自己的平台文件里（unsafe 白名单下一步才放开）。

use std::ffi::OsStr;
use std::fmt;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

#[cfg(unix)]
use crate::sandbox_unix as imp;
#[cfg(windows)]
use crate::sandbox_win as imp;

// ======================================================================
// 通用的数据类型
// ======================================================================

/// 一项读回或探测的结果（见模块说明“读回值的三种状态”）。缺省是 [`Observed::Unreadable`]：没读到就按保守处理。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Observed<T> {
    /// 读到的值。
    Value(T),
    /// 本机没有这一项：字段不存在、系统不支持（如 1703 之前没有第二个缓解策略值里的 CET），或这一项按设计不适用
    /// （如核心没有以提升的管理员运行时，“管理员组仅拒绝”一项）。不是失败，也不算缺失；具体含义见各字段的说明。
    Absent,
    /// 读不到：系统调用失败、权限不足、解析失败，或该项在本平台读不出来。核心按“拿不到”或“读回不一致”处理。
    #[default]
    Unreadable,
}

impl<T> Observed<T> {
    /// 读到的值；“没有这一项”与“读不到”都是 `None`。
    pub fn value(&self) -> Option<&T> {
        match self {
            Self::Value(value) => Some(value),
            Self::Absent | Self::Unreadable => None,
        }
    }

    /// 读到了且等于 `expected`。
    pub fn is(&self, expected: &T) -> bool
    where
        T: PartialEq,
    {
        self.value() == Some(expected)
    }
}

/// 本进程所在的平台（等级判定的输入 `platform`，规范第 5.2 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    Windows,
    Linux,
    MacOs,
    /// 其他 Unix：没有任何沙箱机制，等级恒为 L0。
    Other,
}

impl Platform {
    /// 编译目标对应的平台。
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Other
        }
    }
}

/// 必备能力（规范第 3.1 节）。平台层的一份，核心映射到契约的缺失项代号。F 分档，不在这里。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Capability {
    /// W 写。
    W,
    /// N 网络。
    N,
    /// P 进程。
    P,
    /// K 回收。
    K,
    /// D 转储。
    D,
    /// H 启动卫生。
    H,
    /// S 无共享可写状态。
    S,
    /// R 资源。
    R,
}

impl Capability {
    /// 缺失项代号（规范第 5.2 节，小写）。
    pub const fn code(self) -> &'static str {
        match self {
            Self::W => "w",
            Self::N => "n",
            Self::P => "p",
            Self::K => "k",
            Self::D => "d",
            Self::H => "h",
            Self::S => "s",
            Self::R => "r",
        }
    }
}

/// Windows 的进程缓解策略（规范第 3.7 节加固项表的前 11 项）。
///
/// [`LaunchSpec::mitigations_off`] 按 worker 种类关闭其中几项；关闭的项记为缺失（L3 → L2）。
/// 子进程策略不在这里：它是 P 的必备机制，不能关闭。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Mitigation {
    /// 禁用 win32k 系统调用。与导入 `user32`、`gdi32` 的模块不兼容（xtask 查导入表）。
    Win32k,
    /// 禁止动态代码。
    DynamicCode,
    /// 严格句柄检查。
    StrictHandle,
    /// 禁扩展点。
    ExtensionPoint,
    /// 禁非系统字体。
    Font,
    /// 禁远程映像。
    ImageRemote,
    /// 禁低完整性映像。
    ImageLowIl,
    /// 强制 ASLR（含自底向上、高熵）。
    Aslr,
    /// 堆损坏即终止。
    HeapTerminate,
    /// CFG。
    Cfg,
    /// CET 影子栈：在缓解策略的第二个 64 位值里；系统或 CPU 不支持时读回为 [`Observed::Absent`]，不算缺失。
    Cet,
}

impl Mitigation {
    /// 全部 11 项，按规范第 3.7 节的次序。
    pub const ALL: [Self; 11] = [
        Self::Win32k,
        Self::DynamicCode,
        Self::StrictHandle,
        Self::ExtensionPoint,
        Self::Font,
        Self::ImageRemote,
        Self::ImageLowIl,
        Self::Aslr,
        Self::HeapTerminate,
        Self::Cfg,
        Self::Cet,
    ];

    /// 加固项代号（规范第 3.7 节）。
    pub const fn code(self) -> &'static str {
        match self {
            Self::Win32k => "win32k",
            Self::DynamicCode => "dynamic_code",
            Self::StrictHandle => "strict_handle",
            Self::ExtensionPoint => "extension_point",
            Self::Font => "font",
            Self::ImageRemote => "image_remote",
            Self::ImageLowIl => "image_low_il",
            Self::Aslr => "aslr",
            Self::HeapTerminate => "heap_terminate",
            Self::Cfg => "cfg",
            Self::Cet => "cet",
        }
    }
}

// ======================================================================
// 子进程创建的锁
// ======================================================================

/// 进程内全部子进程创建共用的锁（见 [`spawn_guard`]）。
static SPAWN_LOCK: Mutex<()> = Mutex::new(());

/// [`spawn_guard`] 的持有凭证：在作用域结束时释放。不可跨线程移动（它是线程持有的互斥锁）。
#[must_use = "锁在凭证被丢弃时立即释放，要在创建子进程的整个过程中持有它"]
pub struct SpawnGuard {
    _guard: MutexGuard<'static, ()>,
}

impl fmt::Debug for SpawnGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SpawnGuard")
    }
}

/// 取得进程内子进程创建的锁（规范第 4.3 节“句柄”、第 4.11 节；R3.5、S8）。**已实现。**
///
/// - 本 crate 里每一处创建子进程的代码（[`launch`]、测试用的不施加沙箱的启动函数、剪贴板工具调用、Linux 的能力探测子进程）
///   都在创建前取它、创建后放开；Windows 上 worker 的管道端只在持锁期间设为可继承。
/// - 只在“创建”这一步持有，不要跨越等待子进程、读写管道。
/// - **不可重入**：持锁的线程再调用本函数或任何会创建子进程的本 crate 函数会死锁。
/// - 持锁的线程 panic 时锁不会因“中毒”失效：下一次照常取得（这把锁不保护任何数据，只做互斥）。
pub fn spawn_guard() -> SpawnGuard {
    SpawnGuard {
        _guard: SPAWN_LOCK.lock().unwrap_or_else(PoisonError::into_inner),
    }
}

// ======================================================================
// 启动
// ======================================================================

/// 启动一个沙箱 worker 的参数（规范第 3.4、4.2、4.3、4.5 节）。全部由核心构造，不含任务信息。
#[derive(Debug, Clone, Copy)]
pub struct LaunchSpec<'a> {
    /// worker 可执行文件的绝对路径（`runtime` 子目录里的 `clairmap-worker.exe` 等）。不查 `PATH`。
    pub exe: &'a Path,
    /// `runtime` 子目录的绝对路径：worker 的工作目录（规范第 3.4 节第 2 条）。
    pub runtime_dir: &'a Path,
    /// 固定参数（H）：worker 种类标识、协议版本。不含 argv\[0\]（平台层用 `exe` 补上），不含项目 ID、文档 ID、路径。
    pub args: &'a [&'a str],
    /// 环境块（H）：核心从空白构造的白名单（规范第 3.4 节环境白名单），按给出的次序原样传入，不继承核心的任何变量。
    /// 变量名须是非空 ASCII 且不含 `=`；值可以是路径（Linux 上不一定是 UTF-8），不得含 NUL。
    pub env: &'a [(&'a str, &'a OsStr)],
    /// 单个 worker 的提交内存上限（字节，`sandbox.memory_mb`）。Windows：作业的进程提交内存上限；
    /// Linux：数据段 rlimit（内核的数据段限额不管 mmap 时改用地址空间 rlimit，由 L1 按能力探测选择）。
    pub memory_bytes: u64,
    /// CPU 时间硬上限（秒），取墙钟总上限（规范第 6.2 节）。Windows：作业的进程 CPU 时间；Linux：`RLIMIT_CPU`。
    pub cpu_secs: u64,
    /// （仅 Windows）运行时 capability 的名字：由它推导 capability SID，`runtime` 子目录的授权与 lowbox 令牌用同一个推导函数。
    pub capability_name: &'a str,
    /// （仅 Windows）容器名的产品前缀：平台层在后面加 128 位随机数，每个 worker 一个独立的容器 SID。
    pub container_prefix: &'a str,
    /// （仅 Windows）按 worker 种类关闭的缓解策略；关闭的项在读回里记为“未施加”，等级降为 L2。
    pub mitigations_off: &'a [Mitigation],
    /// （仅 Windows）“只允许微软签名的映像”：按种类可选，不计入等级（规范第 3.7 节）。加载随包 DLL 的种类不能开。
    pub microsoft_signed_only: bool,
}

/// 启动失败。不含路径与任何不可信字节；`step` 是平台层的固定步骤名，`os_error` 是原始系统错误码，只进诊断。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchError {
    /// 本平台或本构建没有沙箱启动：macOS（M1）与不是 Windows、Linux 的其余平台；Windows 与 Linux 已实现，不返回它。核心按 `sandbox_unavailable` 处理。
    Unsupported,
    /// 参数不合法（相对路径、环境变量名含 `=`、含 NUL 等）。这是核心自身的错误（`internal`），说明是固定文字。
    InvalidSpec(&'static str),
    /// 某项必备机制施加不了：建不出受限令牌或 lowbox 令牌、作业、进程属性，Linux 子进程在 `exec` 前的某一步失败等。
    /// `missing` 是因此拿不到的必备能力（如取不到 `NtCreateLowBoxToken` 时为 W、N、S，规范第 4.1 节）。
    /// 核心记缺失项，按 `sandbox_unavailable` 处理。
    Confinement {
        step: &'static str,
        missing: Vec<Capability>,
        os_error: Option<i32>,
    },
    /// 进程本身起不来：可执行文件或工作目录不存在、`exec` 失败、管道建不出等。核心按 `worker_unavailable` 处理。
    Spawn {
        step: &'static str,
        os_error: Option<i32>,
    },
}

impl fmt::Display for LaunchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = |os_error: &Option<i32>| match os_error {
            Some(code) => format!("（系统错误码 {code}）"),
            None => String::new(),
        };
        match self {
            Self::Unsupported => f.write_str("本平台或本构建不支持沙箱启动"),
            Self::InvalidSpec(reason) => write!(f, "沙箱启动参数不合法：{reason}"),
            Self::Confinement {
                step,
                missing,
                os_error,
            } => {
                let codes: Vec<&str> = missing.iter().map(|item| item.code()).collect();
                write!(
                    f,
                    "沙箱机制施加失败：步骤 {step}，缺失 {}{}",
                    codes.join("、"),
                    code(os_error)
                )
            }
            Self::Spawn { step, os_error } => {
                write!(f, "worker 进程启动失败：步骤 {step}{}", code(os_error))
            }
        }
    }
}

impl std::error::Error for LaunchError {}

/// 门面对通用字段的校验（各平台的启动与测试用的启动函数共用）。只给固定文字，不回显参数。
fn validate(spec: &LaunchSpec<'_>) -> Result<(), LaunchError> {
    if !spec.exe.is_absolute() {
        return Err(LaunchError::InvalidSpec("可执行文件路径必须是绝对路径"));
    }
    if !spec.runtime_dir.is_absolute() {
        return Err(LaunchError::InvalidSpec("runtime 目录必须是绝对路径"));
    }
    if spec.args.iter().any(|arg| arg.contains('\0')) {
        return Err(LaunchError::InvalidSpec("命令行参数含 NUL"));
    }
    for (name, value) in spec.env {
        let name_ok = !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && byte != b'=');
        if !name_ok {
            return Err(LaunchError::InvalidSpec(
                "环境变量名必须是非空 ASCII 且不含等号",
            ));
        }
        if value.as_encoded_bytes().contains(&0) {
            return Err(LaunchError::InvalidSpec("环境变量值含 NUL"));
        }
    }
    if spec.memory_bytes == 0 || spec.cpu_secs == 0 {
        return Err(LaunchError::InvalidSpec("内存与 CPU 上限必须大于 0"));
    }
    Ok(())
}

/// 启动一个沙箱 worker：全部限制在创建进程时一次施加（规范第 4.3、4.5 节），进程一出生就在沙箱里。
///
/// - 由 W（Windows：受限令牌 → lowbox 令牌 → `CreateProcessAsUserW`，作业、缓解策略、句柄白名单、`DETACHED_PROCESS`）
///   与 L1（Linux：自写 `fork`/`exec`，`exec` 前的原始系统调用序列）实现；macOS 返回 [`LaunchError::Unsupported`]。**已实现**（`sandbox_win.rs`、`sandbox_unix.rs`）。
/// - 门面先校验通用字段，再在持有 [`spawn_guard`] 的情况下调用平台实现。
/// - Linux：父进程死亡信号绑定的是**调用本函数的线程**（规范第 3.6 节 K），调用方必须从一个生命期覆盖整个消费运行的专用线程调用。
/// - 返回之后、发 `task` 之前，核心先校验 `hello`，再做一次 [`Sandboxed::readback`]（规范第 7.2 节）。
pub fn launch(spec: &LaunchSpec<'_>) -> Result<Sandboxed, LaunchError> {
    validate(spec)?;
    let confined = {
        let _guard = spawn_guard();
        imp::launch(spec)?
    };
    Ok(Sandboxed {
        inner: Inner::Confined(confined),
    })
}

/// 只供测试与 broker 联调：**不施加任何沙箱**、只建三根管道的启动函数（规范第 16.4 节；实施计划第 2.2 节）。**已实现。**
///
/// - 用标准库的 `Command`：`exe` 加 `args`、清空环境后只放 `env`、工作目录 `runtime_dir`，标准输入、输出、错误各一根管道；
///   创建时持有 [`spawn_guard`]。`memory_bytes`、`cpu_secs` 与 Windows 专用字段被忽略。
/// - 返回与 [`launch`] 相同的 [`Sandboxed`]：[`Sandboxed::kill`]、[`Sandboxed::wait_timeout`]、[`Sandboxed::take_stdio`]、
///   `Drop` 都真实生效；[`Sandboxed::readback`] 的 Windows 与 Linux 两部分都是 `None`（核心据此判 L0），
///   两个“超限”查询恒为 `false`，WerFault 相关函数恒为 0 与 `false`。
/// - 只在本 crate 的单元测试与 `test-support` 特性下存在，生产构建里没有它（`cargo xtask arch` 检查特性只在开发依赖里启用）。
#[cfg(any(test, feature = "test-support"))]
pub fn launch_unconfined(spec: &LaunchSpec<'_>) -> Result<Sandboxed, LaunchError> {
    validate(spec)?;
    Ok(Sandboxed {
        inner: Inner::Unconfined(unconfined::spawn(spec)?),
    })
}

/// 只供逃逸测试（`test-support`，Windows；轨道 E，规范第 16.1 节）：故意少施加或多给某一项再启动。
///
/// 每个开关只在本特性下存在（类型、字段、分支都由 `cfg` 包住）；不开特性时产品代码没有任何“可在运行时放宽”的参数。
/// 用途是给读回与网络自检提供反面证据：去掉一项保护，读回必须报不一致；令牌多带网络 capability，网络自检必须不过、
/// 同一探针必须走得通（网络断言的正对照）。
#[cfg(all(windows, feature = "test-support"))]
pub mod test_faults {
    use super::{Inner, LaunchError, LaunchSpec, Mitigation, Sandboxed, spawn_guard, validate};

    /// 测试构建的开关；缺省全关（与 [`super::launch`] 相同）。
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct LaunchFaults {
        /// 不设“不属于全部应用包”的进程属性：令牌不带 LPAC 标记（普通 AppContainer）。
        pub no_lpac: bool,
        /// 不建受限令牌，直接从核心令牌派生 lowbox 令牌。
        pub no_restricted_token: bool,
        /// 不设句柄白名单：子进程继承核心里全部可继承的句柄。
        pub no_handle_list: bool,
        /// 声称施加、实际不传这一项缓解策略。
        pub drop_mitigation: Option<Mitigation>,
        /// lowbox 令牌另带 internetClient、internetClientServer、privateNetworkClientServer 三个网络类 capability。
        pub net_caps: bool,
    }

    /// 同 [`super::launch`]，但按 `faults` 注入。持有进程创建锁。
    pub fn launch_with_faults(
        spec: &LaunchSpec<'_>,
        faults: &LaunchFaults,
    ) -> Result<Sandboxed, LaunchError> {
        validate(spec)?;
        let confined = {
            let _guard = spawn_guard();
            crate::sandbox_win::launch_faulty(spec, faults)?
        };
        Ok(Sandboxed {
            inner: Inner::Confined(confined),
        })
    }
}

/// 只供逃逸测试（`test-support`，Windows）：子进程角色调用的原始探测（AFD、ICMP、ALPC、命名对象、原子、剪贴板、窗口、
/// 注册表、进程、句柄、控制台）。全部 `unsafe` 在 `sandbox_win.rs`；结果是简单的枚举，判定在测试里做。
#[cfg(all(windows, feature = "test-support"))]
pub mod escape_probe {
    pub use crate::sandbox_win::escape::*;
}

/// 只供崩溃矩阵（`crash-probe`，Windows）：“敌意 worker”撤销进程内设置、登记附加文件与内存块、改回对象权限、
/// 调用 WER 接口、以 `__fastfail` 结束。
#[cfg(all(windows, feature = "crash-probe"))]
pub mod hostile_probe {
    pub use crate::sandbox_win::hostile::*;
}

/// 交给 worker 的三根管道在核心一侧的端（规范第 8.1 节）。
#[derive(Debug)]
pub struct WorkerPipes {
    /// 核心 → worker（worker 的标准输入）。关闭它即通知 worker 读到结束。
    pub stdin: File,
    /// worker → 核心（worker 的标准输出）：协议帧。
    pub stdout: File,
    /// worker 的标准错误：始终读取并丢弃，只计字节数（红线 1）。
    pub stderr: File,
}

/// worker 的结束情况。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitInfo {
    /// 退出码。Windows 是 `GetExitCodeProcess` 的 32 位值按位转成 `i32`（如 `0xC0000005` 为负数）；Linux 被信号终止时为 `None`。
    pub code: Option<i32>,
    /// （仅 Unix）终止它的信号编号，如 SIGSYS（31，seccomp 违规）、SIGKILL（9）。
    pub signal: Option<i32>,
    /// 核心在进程结束之前发出过强杀（[`Sandboxed::kill`]、[`KillHandle::kill`] 或 `Drop`）。
    pub killed_by_core: bool,
    /// 峰值内存（字节；尝试记录的 `peak_memory`）：Windows 取作业的 `PeakProcessMemoryUsed`（W 实现），
    /// Linux 取 `wait4` 的 `ru_maxrss`（L1 实现）。取不到为 `None`，不算错误。
    pub peak_memory: Option<u64>,
}

/// 作业的界面限制的期望值：读写剪贴板、全局原子、用户句柄、系统参数、桌面、显示设置、退出系统共 8 位（规范第 3.5 节）。
/// 不含较新系统才有的输入法一位。启动时施加的与读回后核对的是同一个值。
pub const JOB_UI_LIMITS_ALL: u32 = 0xFF;

/// 一个由核心启动的 worker 进程（规范第 7 节）。
///
/// - 不可 `Clone`，可在线程间移动（`Send`）；跨线程强杀用 [`Sandboxed::kill_handle`]。
/// - `Drop` 时强杀并回收进程（Windows 终止作业并关闭全部句柄；Linux SIGKILL 后 `waitpid`），不留僵尸、不留作业。
pub struct Sandboxed {
    inner: Inner,
}

enum Inner {
    Confined(imp::Confined),
    #[cfg(any(test, feature = "test-support"))]
    Unconfined(unconfined::Plain),
}

impl fmt::Debug for Sandboxed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sandboxed")
            .field("pid", &self.pid())
            .finish_non_exhaustive()
    }
}

impl Sandboxed {
    /// 进程号。只用于诊断、WerFault 匹配与 Linux 的读回；核心不按进程号重新打开或强杀 worker（规范第 4.3 节）。
    pub fn pid(&self) -> u32 {
        match &self.inner {
            Inner::Confined(confined) => confined.pid(),
            #[cfg(any(test, feature = "test-support"))]
            Inner::Unconfined(plain) => plain.pid(),
        }
    }

    /// 取出三根管道在核心一侧的端。只能取一次，之后返回 `None`。
    pub fn take_stdio(&mut self) -> Option<WorkerPipes> {
        match &mut self.inner {
            Inner::Confined(confined) => confined.take_stdio(),
            #[cfg(any(test, feature = "test-support"))]
            Inner::Unconfined(plain) => plain.take_stdio(),
        }
    }

    /// 外部读回（规范第 4.10 节）：只读，不改变 worker，结果是纯数据。每个 worker 在校验 `hello` 之后、发 `task` 之前读一次。
    /// W（令牌、作业、缓解策略、对象权限）与 L1（`/proc/<pid>/status`）实现；读不到的项为 [`Observed::Unreadable`]。
    pub fn readback(&self) -> Readback {
        match &self.inner {
            Inner::Confined(confined) => confined.readback(),
            #[cfg(any(test, feature = "test-support"))]
            Inner::Unconfined(_) => Readback::default(),
        }
    }

    /// 强杀：Windows 终止作业，Linux 发 SIGKILL。幂等；进程已结束时为空操作。不等待回收（回收见 [`Sandboxed::wait_timeout`] 与 `Drop`）。
    pub fn kill(&self) {
        match &self.inner {
            Inner::Confined(confined) => confined.kill(),
            #[cfg(any(test, feature = "test-support"))]
            Inner::Unconfined(plain) => plain.kill(),
        }
    }

    /// 可交给看门狗等其他线程的强杀句柄（规范第 8.1 节：看门狗到时终止 worker，解开阻塞的读写）。
    /// 进程回收之后调用它是空操作，不会因进程号复用误杀别的进程。
    pub fn kill_handle(&self) -> KillHandle {
        KillHandle {
            inner: match &self.inner {
                Inner::Confined(confined) => KillInner::Confined(confined.kill_handle()),
                #[cfg(any(test, feature = "test-support"))]
                Inner::Unconfined(plain) => KillInner::Unconfined(plain.kill_handle()),
            },
        }
    }

    /// 等待进程结束，至多 `timeout`。结束时回收进程并返回结束情况，之后再调用返回同一个结果；超时返回 `Ok(None)`。
    /// `timeout` 为 0 时只查一次、不阻塞。`Err` 只表示等待本身的系统调用失败（这时进程状态未知，核心应强杀并按 `internal` 处理）。
    pub fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<ExitInfo>> {
        match &mut self.inner {
            Inner::Confined(confined) => confined.wait_timeout(timeout),
            #[cfg(any(test, feature = "test-support"))]
            Inner::Unconfined(plain) => plain.wait_timeout(timeout),
        }
    }

    /// 是否触发过内存上限（规范第 6.4 节）：Windows 是作业完成端口上带该进程号的 `JOB_OBJECT_MSG_PROCESS_MEMORY_LIMIT`
    /// 通知（W 实现）；Linux 恒为 `false`（Linux 靠保留退出码与 SIGABRT 签名兜底）。通知可能晚于进程结束到达，
    /// 应在 [`Sandboxed::wait_timeout`] 返回结束之后再查。
    pub fn memory_limit_hit(&self) -> bool {
        match &self.inner {
            Inner::Confined(confined) => confined.memory_limit_hit(),
            #[cfg(any(test, feature = "test-support"))]
            Inner::Unconfined(_) => false,
        }
    }

    /// 是否触发过 CPU 时间上限（规范第 6.3 节，原因记 `timeout`）：Windows 是作业的 `JOB_OBJECT_MSG_END_OF_PROCESS_TIME`
    /// 通知（W 实现）；Linux 由 L1 按结束信号（SIGXCPU，或越过硬限额后内核发的 SIGKILL 且核心没有强杀）判断。
    /// 同样应在进程结束之后再查。
    pub fn cpu_limit_hit(&self) -> bool {
        match &self.inner {
            Inner::Confined(confined) => confined.cpu_limit_hit(),
            #[cfg(any(test, feature = "test-support"))]
            Inner::Unconfined(_) => false,
        }
    }
}

impl Drop for Sandboxed {
    fn drop(&mut self) {
        match &mut self.inner {
            Inner::Confined(confined) => confined.terminate_and_reap(),
            #[cfg(any(test, feature = "test-support"))]
            Inner::Unconfined(plain) => plain.terminate_and_reap(),
        }
    }
}

/// 跨线程的强杀句柄（见 [`Sandboxed::kill_handle`]）。`Clone + Send + Sync`。
#[derive(Clone)]
pub struct KillHandle {
    inner: KillInner,
}

#[derive(Clone)]
enum KillInner {
    Confined(imp::ConfinedKill),
    #[cfg(any(test, feature = "test-support"))]
    Unconfined(unconfined::PlainKill),
}

impl fmt::Debug for KillHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("KillHandle")
    }
}

impl KillHandle {
    /// 同 [`Sandboxed::kill`]。
    pub fn kill(&self) {
        match &self.inner {
            KillInner::Confined(kill) => kill.kill(),
            #[cfg(any(test, feature = "test-support"))]
            KillInner::Unconfined(kill) => kill.kill(),
        }
    }
}

// 冻结的约定：平台实现必须保持这些自动特性（W、L1 持有原始句柄时要自己保证）。
const _: () = {
    const fn assert_send<T: Send>() {}
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send::<Sandboxed>();
    assert_send_sync::<KillHandle>();
};

// ======================================================================
// 外部读回
// ======================================================================

/// 外部读回（规范第 4.10 节）：每项必备能力与加固项的读回值。纯数据，全平台同一个类型，
/// 核心的等级判定（规范第 5.2 节）与它的表驱动测试在任何平台上都能构造它。
///
/// - 只有本平台的那一部分是 `Some`；两部分都是 `None` 表示没有施加任何沙箱（测试用的启动函数），核心判 L0。
/// - Landlock 与网络自检没有外部读回（规范第 4.10 节），由 `hello` 报告；Windows 的 D 与 Linux 核心自身不可转储
///   是机器与用户级的设置，每次消费运行开始时读一次（[`machine_dump_config`]、[`wer_exclusion_status`]、[`probe`]），不在这里。
/// - 核心的判定规则：必备项读不到或不符 → 读回不一致（`sandbox_unavailable`）；加固项见 [`HardeningCheck`]。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Readback {
    pub windows: Option<WindowsReadback>,
    pub linux: Option<LinuxReadback>,
}

/// 一个加固项：核心有没有施加它，读回看到它有没有生效。
///
/// - `applied = false`：按种类关闭，或核心施加失败（不是读回不一致）→ 记缺失项，L3 → L2，照常运行（规范第 4.10 节末两条）；
/// - `applied = true` 且读回为 `Value(true)` → 生效；
/// - `applied = true` 且读回为 `Value(false)` 或 [`Observed::Unreadable`] → 读回不一致，终止该 worker；
/// - 读回为 [`Observed::Absent`]：系统不支持这一项（如旧系统上的 CET）→ 不算缺失。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HardeningCheck {
    pub applied: bool,
    pub observed: Observed<bool>,
}

/// Windows 的外部读回（规范第 4.10 节；W 实现）。只用创建时拿到的进程、线程、作业句柄读，不按进程号重新打开。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowsReadback {
    // —— 令牌（W、N、S，F 严格）——
    /// 令牌是 AppContainer 令牌。
    pub app_container: Observed<bool>,
    /// 容器 SID 等于本次派生的值。
    pub container_sid_matches: Observed<bool>,
    /// capability 恰为运行时 capability 一个，没有任何网络类 capability。
    pub capabilities_exact: Observed<bool>,
    /// 令牌带 LPAC 标记（`WIN://NOALLAPPPKG`）。
    pub lpac: Observed<bool>,
    /// 限制 SID 恰为 Everyone 与 BUILTIN\Users（规范第 4.2 节第 2 步，T2）。
    pub restricted_sids_exact: Observed<bool>,
    /// 核心以提升的管理员运行时：Administrators 为仅拒绝（X6）。核心未提升时为 [`Observed::Absent`]。
    pub admin_deny_only: Observed<bool>,
    /// 核心以提升的管理员运行时：除 `SeChangeNotifyPrivilege` 外没有特权（X6）。核心未提升时为 [`Observed::Absent`]。
    pub privileges_minimal: Observed<bool>,
    // —— 作业（K、P、S、R）——
    /// 进程属于本 worker 的作业。
    pub in_job: Observed<bool>,
    /// 作业“关闭即杀”。
    pub job_kill_on_close: Observed<bool>,
    /// 作业允许脱离（含静默脱离）。期望 `false`。
    pub job_breakaway_allowed: Observed<bool>,
    /// 作业的活动进程数上限。期望 1。
    pub job_active_process_limit: Observed<u32>,
    /// 作业的界面限制位掩码（`JOB_OBJECT_UILIMIT_*`）。期望等于 [`JOB_UI_LIMITS_ALL`]（规范第 3.5 节，S 的必备项）。
    pub job_ui_restrictions: Observed<u32>,
    /// 作业的进程提交内存上限（字节）。
    pub job_process_memory_limit: Observed<u64>,
    /// 作业的进程 CPU 时间上限（100 纳秒为单位）。
    pub job_process_time_limit_100ns: Observed<u64>,
    // —— 进程（P 与加固项）——
    /// 子进程策略禁止创建子进程（P）。Windows 10 1709 之前的系统（Server 2016）没有这项查询，为 [`Observed::Absent`]：
    /// 属性在创建时已被系统接受，P 改以 `job_active_process_limit` 判定（规范第 4.10 节）。
    pub child_process_blocked: Observed<bool>,
    /// 各项缓解策略，按 [`Mitigation::ALL`] 的次序每项一条。
    pub mitigations: Vec<(Mitigation, HardeningCheck)>,
    /// 加固项 `proc_dacl`：进程与主线程对象只给 SYSTEM 的权限，lowbox 令牌缺省权限收紧。
    pub proc_dacl: HardeningCheck,
    /// 加固项 `job_die`：作业“未处理异常即终止”。
    pub job_die: HardeningCheck,
    /// 加固项 `error_mode`：继承核心的错误模式，不带“缺省错误模式”标志。
    pub error_mode: HardeningCheck,
}

/// Linux 的外部读回：`/proc/<pid>/status`（规范第 4.10 节；L1 实现）。规则是“字段存在才检查”：字段不存在为 [`Observed::Absent`]。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinuxReadback {
    /// `Seccomp` 字段。必须存在且为 2（过滤模式）。
    pub seccomp_mode: Observed<u8>,
    /// `NoNewPrivs` 字段。存在时必须为 1。
    pub no_new_privs: Observed<bool>,
    /// `Seccomp_filters` 字段（3.10 内核没有）。存在时必须不少于 3（[`crate::seccomp_rules::FILTER_LAYERS`]）。
    pub seccomp_filters: Observed<u32>,
    /// `PPid` 字段。必须等于核心的进程号。
    pub ppid: Observed<u32>,
    /// `/proc/<pid>/status` 这个文件的属主。必须为 0：不可转储的外部表现（D）。
    pub status_owner_uid: Observed<u32>,
}

// ======================================================================
// 静态能力探测
// ======================================================================

/// 静态能力探测的结果（规范第 4.11 节；`doctor` 与每次消费运行开始时各一次）。只读，不写任何文件。
///
/// 网络自检（`net_check`）与卷自检来自试启动，不在这里。Windows 的 WER 排除登记、本地转储、事后调试器与组策略
/// 要用到 worker 的文件名，见 [`wer_exclusion_status`] 与 [`machine_dump_config`]。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityProbe {
    pub platform: Platform,
    pub windows: Option<WindowsProbe>,
    pub linux: Option<LinuxProbe>,
}

/// Windows 的静态探测项（W 实现）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowsProbe {
    /// ntdll 的 `NtCreateLowBoxToken` 可动态解析（必备：取不到即 W、N、S 缺失）。
    pub lowbox_api: Observed<bool>,
    /// 系统支持 LPAC 的进程属性（`ALL_APPLICATION_PACKAGES_POLICY`）。最终以试启动的令牌读回为准。
    pub lpac: Observed<bool>,
    /// `DeriveCapabilitySidsFromName` 可动态解析；`false` 时 capability SID 走手工推导（规范第 4.2 节）。
    pub derive_capability_api: Observed<bool>,
    /// 缓解策略传一个还是两个 64 位值（按系统版本选，不影响等级，规范第 4.3 节）。
    pub mitigation_form: Observed<MitigationForm>,
    /// 核心令牌里 BUILTIN\Administrators 是启用状态（从提升的管理员启动），决定是否做第 4.2 节第 2 步的降权。
    pub admin_enabled: Observed<bool>,
}

/// 缓解策略的形式（规范第 4.3 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MitigationForm {
    /// 只传一个 64 位值（1703 之前，含 Server 2016 的 14393）；第二个值里的项（CET）按系统不支持处理。
    Single,
    /// 传两个 64 位值（Windows 10 1703 起）。
    Double,
}

/// Linux 的静态探测项（规范第 4.11 节、第 15.2 节；L1 实现）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinuxProbe {
    /// seccomp 过滤模式可用（必备）。
    pub seccomp: Observed<bool>,
    /// seccomp 线程同步安装可用（必备）。
    pub seccomp_tsync: Observed<bool>,
    /// “终止进程”动作可用（`SECCOMP_GET_ACTION_AVAIL`；查询本身不可用时按 `false`）。`false` 时用陷入，不算缺失。
    pub seccomp_kill_process: Observed<bool>,
    /// Landlock ABI；`Value(0)` 表示没有 Landlock（可锁死的种类降为 L1）。
    pub landlock_abi: Observed<u8>,
    /// Landlock 支持“作用于全部线程”（ABI 8 起）。
    pub landlock_all_threads: Observed<bool>,
    /// Landlock 网络规则可用（ABI 4 起；只记录的加固项 `landlock_net`，可被 MPTCP 绕过，不计入 N）。
    pub landlock_net: Observed<bool>,
    /// Landlock 作用域限制可用（ABI 6 起；只记录的加固项 `landlock_scope`）。
    pub landlock_scope: Observed<bool>,
    /// 数据段限额管 mmap（在短命的探测子进程里实测）；`false` 时改用地址空间限额，不算缺失。
    pub data_rlimit_covers_mmap: Observed<bool>,
    /// `close_range` 可用；`false` 时循环关闭，不算缺失。
    pub close_range: Observed<bool>,
    /// `pidfd` 可用（只记录）。
    pub pidfd: Observed<bool>,
    /// `/proc/<pid>/status` 有 `NoNewPrivs` 字段。
    pub status_no_new_privs_field: Observed<bool>,
    /// `/proc/<pid>/status` 有 `Seccomp_filters` 字段。
    pub status_seccomp_filters_field: Observed<bool>,
    /// 核心自身此刻不可转储（H 的必备项，规范第 3.4 节第 8 条）。
    pub core_nondumpable: Observed<bool>,
    /// `fs.suid_dumpable`（只报告）。
    pub suid_dumpable: Observed<u8>,
    /// core_pattern 的类型（只报告）。
    pub core_pattern: Observed<CorePattern>,
    /// cgroup 内存限额可用（只记录的加固项 `cgroup`）。
    pub cgroup_memory: Observed<bool>,
    /// `net.ipv4.ping_group_range`（只报告）。
    pub ping_group_range: Observed<(u32, u32)>,
    /// `kernel.io_uring_disabled`（只报告；没有这个开关的内核为 [`Observed::Absent`]）。
    pub io_uring_disabled: Observed<u8>,
    /// `net.ipv4.tcp_fastopen`（只报告）。
    pub tcp_fastopen: Observed<u32>,
    /// `net.mptcp.enabled`（只报告）。
    pub mptcp_enabled: Observed<bool>,
}

/// core_pattern 的类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CorePattern {
    /// 文件式（如 Debian 13 缺省的 `core`）：core 写到工作目录。
    File,
    /// 管道式（如 apport、systemd-coredump）。
    Pipe,
}

/// 静态能力探测（规范第 4.11 节）。只读，不写任何文件，不 panic。W、L1 已实现；macOS 与其他 Unix 两部分都是 `None`。
pub fn probe() -> CapabilityProbe {
    imp::probe()
}

// ======================================================================
// Windows：WER 排除登记与机器级转储配置（规范第 3.6、15.1 节）
// ======================================================================

/// 校验 WER 排除登记与 LocalDumps 用的可执行文件名：非空、不含路径分隔符与 NUL。
fn validate_exe_names(names: &[&str]) -> io::Result<()> {
    if names
        .iter()
        .any(|name| name.is_empty() || name.contains(['\\', '/', '\0']))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "可执行文件名必须非空且不含路径分隔符",
        ));
    }
    Ok(())
}

/// 读回当前用户的 WER 排除登记（`HKCU\Software\Microsoft\Windows\Windows Error Reporting\ExcludedApplications`
/// 下以文件名命名、值为 1 的 DWORD）。每个文件名一项：登记存在为 `true`。
///
/// - 每次消费运行开始时与 `doctor` 调用；任一缺失即 D 拿不到（规范第 3.6 节）。W 实现。
/// - `Err`：读取失败（核心按 D 拿不到处理）；非 Windows 返回 `Unsupported`。
pub fn wer_exclusion_status(names: &[&str]) -> io::Result<Vec<(String, bool)>> {
    validate_exe_names(names)?;
    #[cfg(windows)]
    {
        imp::wer_exclusion_status(names)
    }
    #[cfg(not(windows))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "WER 排除登记只在 Windows 上存在",
        ))
    }
}

/// [`register_wer_exclusion`] 的结果（规范第 15.1 节，`cli.init-report` 的 `wer_exclusion` 一步）。失败是 `Err`，记 `failed`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RegisterOutcome {
    /// 全部文件名都是新写的。
    Created,
    /// 全部文件名都已登记。
    Exists,
    /// 补齐了缺的文件名（一部分已存在）。
    Repaired,
    /// 非 Windows：没有这一步。
    Skipped,
}

/// 为当前用户登记 WER 排除（`WerAddExcludedApplication(名字, 只限当前用户)`，只写 `HKCU`，不需要管理员）。幂等。W 实现。
///
/// - 调用方：`clairmap init`（显式与首次运行的自动初始化），以及**解析命令开始时发现缺失时的自动补登记**
///   （第七轮裁决 P4：补不上才拒绝并说明）。`doctor` 不调用（只读）。
/// - 非 Windows 返回 `Ok(Skipped)`。
pub fn register_wer_exclusion(names: &[&str]) -> io::Result<RegisterOutcome> {
    validate_exe_names(names)?;
    #[cfg(windows)]
    {
        imp::register_wer_exclusion(names)
    }
    #[cfg(not(windows))]
    {
        Ok(RegisterOutcome::Skipped)
    }
}

/// 撤销当前用户的 WER 排除登记（卸载步骤，规范第 15.1 节）：对每个文件名调用 `WerRemoveExcludedApplication`；
/// `ExcludedApplications` 键为空时一并删除，非空时保留。返回实际撤销的个数；本来就没有的不算错误。W 实现。
///
/// 非 Windows 返回 `Ok(0)`。
pub fn unregister_wer_exclusion(names: &[&str]) -> io::Result<usize> {
    validate_exe_names(names)?;
    #[cfg(windows)]
    {
        imp::unregister_wer_exclusion(names)
    }
    #[cfg(not(windows))]
    {
        Ok(0)
    }
}

/// 事后调试器的登记（`AeDebug` 键）。键不存在时两项都是 `false`。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct AeDebug {
    /// `Debugger` 非空。
    pub debugger_set: bool,
    /// `Auto` 为 1。与 `debugger_set` 同时为真时 D 拿不到；只有 `debugger_set` 时只报告（规范第 3.6 节）。
    pub auto: bool,
}

/// 机器级的转储配置（规范第 3.6 节“机器级配置的检测”）。非 Windows 全部为 [`Observed::Absent`]。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MachineDumpConfig {
    /// `HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps` 存在（现有发现 `WER_LOCAL_DUMPS`）。
    pub local_dumps_global: Observed<bool>,
    /// 其下以各 worker 文件名命名的子键存在；与调用时给的文件名一一对应、同序。
    pub local_dumps_per_exe: Vec<(String, Observed<bool>)>,
    /// 64 位的 `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\AeDebug`。
    pub aedebug_64: Observed<AeDebug>,
    /// 32 位的 `HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows NT\CurrentVersion\AeDebug`。
    pub aedebug_32: Observed<AeDebug>,
    /// WER 的组策略键（`HKLM\SOFTWARE\Policies\Microsoft\Windows\Windows Error Reporting`）存在：只报告，不改变等级（W4）。
    pub wer_policy_present: Observed<bool>,
}

impl MachineDumpConfig {
    /// 机器级配置会不会让 worker 崩溃时留下转储或拉起调试器（规范第 3.6 节）：有全局或按文件名的本地转储，或者 64 位、
    /// 32 位任一处有自动启动的事后调试器（`Debugger` 非空且 `Auto` 为 1）。读不到的项按“会”算；WER 组策略不看。
    ///
    /// 为真时 D 拿不到，核心判 L0（d）。测试也用它分辨“本机不是没有机器级转储配置的机器”。
    pub fn permits_dumps(&self) -> bool {
        let local_dump = |observed: &Observed<bool>| {
            !matches!(observed, Observed::Value(false) | Observed::Absent)
        };
        let auto_debugger = |observed: &Observed<AeDebug>| match observed {
            Observed::Value(aedebug) => aedebug.debugger_set && aedebug.auto,
            Observed::Absent => false,
            Observed::Unreadable => true,
        };
        local_dump(&self.local_dumps_global)
            || self
                .local_dumps_per_exe
                .iter()
                .any(|(_, present)| local_dump(present))
            || auto_debugger(&self.aedebug_64)
            || auto_debugger(&self.aedebug_32)
    }
}

/// 读机器级的转储配置（规范第 3.6 节；每次消费运行开始时一次，`doctor` 同样读）。只读，不 panic。W 实现。
///
/// `worker_exe_names` 是各 worker 的可执行文件名（不含路径，如 `clairmap-worker.exe`）。
/// 文件名不合法（空、含路径分隔符）时对应项为 [`Observed::Unreadable`]。
pub fn machine_dump_config(worker_exe_names: &[&str]) -> MachineDumpConfig {
    #[cfg(windows)]
    {
        imp::machine_dump_config(worker_exe_names)
    }
    #[cfg(not(windows))]
    {
        MachineDumpConfig {
            local_dumps_global: Observed::Absent,
            local_dumps_per_exe: worker_exe_names
                .iter()
                .map(|name| ((*name).to_string(), Observed::Absent))
                .collect(),
            aedebug_64: Observed::Absent,
            aedebug_32: Observed::Absent,
            wer_policy_present: Observed::Absent,
        }
    }
}

/// worker 结束或被杀之后，结束它的 WerFault（规范第 7.6 节，T10）。匹配条件：映像名 `WerFault.exe`、父进程号等于该 worker、
/// 创建时间不早于该 worker（三条都满足，防进程号复用误杀）。返回结束的个数；失败只进诊断，不报错。W 实现。
///
/// 非 Windows 恒为 0。
pub fn reap_wer_fault(worker: &Sandboxed) -> usize {
    match &worker.inner {
        #[cfg(windows)]
        Inner::Confined(confined) => imp::reap_wer_fault(confined),
        #[cfg(not(windows))]
        Inner::Confined(_) => 0,
        #[cfg(any(test, feature = "test-support"))]
        Inner::Unconfined(_) => 0,
    }
}

/// 该 worker 的 WerFault（匹配条件同 [`reap_wer_fault`]）已存在超过 `older_than`（规范第 7.6 节 W3：核心每秒查一次，超过 2 秒
/// 即把任务记 `crashed` 并结束 worker 与 WerFault）。只查不杀。W 实现。
///
/// 非 Windows 恒为 `false`（挂住时由墙钟兜底）。
pub fn hung_wer_fault(worker: &Sandboxed, older_than: Duration) -> bool {
    match &worker.inner {
        #[cfg(windows)]
        Inner::Confined(confined) => imp::hung_wer_fault(confined, older_than),
        #[cfg(not(windows))]
        Inner::Confined(_) => {
            let _ = older_than;
            false
        }
        #[cfg(any(test, feature = "test-support"))]
        Inner::Unconfined(_) => false,
    }
}

// ======================================================================
// Windows：卷自检要用的根目录（规范第 3.8 节）
// ======================================================================

/// 一个要检查的根目录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeRoot {
    /// 盘符的根（`E:\`）、卷的其他挂载路径，或没有挂载路径的卷的卷 GUID 路径（`\\?\Volume{…}\`）。
    pub path: PathBuf,
    /// 文件系统名（`GetVolumeInformationW`），只作辅助信息写进 `doctor` 报告。
    pub fs_name: Observed<String>,
    /// 卷有“支持持久访问控制”的标志，同样只作辅助信息，不参与判定。
    pub persistent_acls: Observed<bool>,
}

/// 列出本机全部卷的根目录（规范第 3.8 节判定步骤 1 的前两项：`GetLogicalDriveStringsW` 的每个盘符，含可移动盘、光驱与映射的
/// 网络驱动器；`FindFirstVolumeW` 与 `GetVolumePathNamesForVolumeNameW` 的其他挂载路径；没有挂载路径的卷用卷 GUID 路径）。
/// 只列出，不打开根目录；去重、排序与 256 项的截断由核心做。不应等待断开的网络驱动器。W 实现。
///
/// 非 Windows 返回空表（Linux 不做卷自检，规范第 3.8 节规则 6）。
pub fn volume_roots() -> io::Result<Vec<VolumeRoot>> {
    #[cfg(windows)]
    {
        imp::volume_roots()
    }
    #[cfg(not(windows))]
    {
        Ok(Vec::new())
    }
}

/// 产品位置所在卷的根（规范第 3.8 节判定步骤 1 第三项）：先解析到最终路径，再取 `GetVolumePathNameW`；在网络共享上时是共享的根
/// （`\\服务器\共享\`）。路径须存在。W 实现。
///
/// 非 Windows 返回 `Unsupported` 错误。
pub fn volume_root_of(path: &Path) -> io::Result<PathBuf> {
    #[cfg(windows)]
    {
        imp::volume_root_of(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "卷自检只在 Windows 上进行",
        ))
    }
}

// ======================================================================
// runtime 子目录的授权（规范第 3.3 节；doctor 的 SANDBOX_RUNTIME_ACL）
// ======================================================================

/// `runtime` 子目录的授权读回。不适用于本平台的项为 [`Observed::Absent`]。
///
/// 只读回沙箱自己要用的授权。“别的本机主体能不能改写这个目录”不查（规范第 2.3 节，用户 2026-12-02 决定）：
/// 那是机器已经从别处被攻破的情形，不归本程序防。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuntimeDirStatus {
    /// （Windows）运行时 capability SID 有读、列目录与执行权限。
    pub capability_read: Observed<bool>,
    /// （Windows）限制 SID 之一（Users 或 Everyone）可读：受限令牌的第二重访问检查。
    pub restricted_read: Observed<bool>,
    /// （Windows）这些权限授在了 `runtime` 的上级目录上（应为 `false`：只授在 `runtime` 子目录上）。
    pub granted_on_ancestor: Observed<bool>,
}

/// 读回 `runtime` 子目录的授权（规范第 3.3 节：除 `clairmap init` 的 `runtime_acl` 一步外，核心运行时只读回验证，不自行添加）。只读。W 与 L1 已实现（不适用于本平台的项为 [`Observed::Absent`]）。
pub fn runtime_dir_status(runtime_dir: &Path, capability_name: &str) -> RuntimeDirStatus {
    imp::runtime_dir_status(runtime_dir, capability_name)
}

/// 授予 `runtime` 子目录的读权限（规范第 3.3、15.1 节：由 `clairmap init` 的 `runtime_acl` 一步调用，产品里只有这一个调用点；
/// 以后有了安装器，按机器安装时由安装器授予）。Windows：授给运行时 capability SID 读、列目录、执行，并确保 Users 可读；不授在上级目录。
/// 非 Windows 没有要授的权限，返回 `Ok(())`。W 已实现。
pub fn grant_runtime_dir(runtime_dir: &Path, capability_name: &str) -> io::Result<()> {
    imp::grant_runtime_dir(runtime_dir, capability_name)
}

// ======================================================================
// Linux：核心自身不可转储
// ======================================================================

/// 把核心进程自己设为不可转储（`PR_SET_DUMPABLE(0)`，规范第 3.4 节第 8 条：H 的必备项），并读回确认。
///
/// - 调用点：核心启动时、任何秘密值进入内存之前（BR-2 在 `clairmap-core` 里加这一处）；每次消费运行开始时由 [`probe`] 的
///   `core_nondumpable` 读回。
/// - **已实现**（复用 [`crate::harden`] 的 Linux 加固：同时把 `RLIMIT_CORE` 设为 0，ADR-0026 本来就要求核心这样做）。
/// - 只在 Linux 上有意义；Windows、macOS 返回 `Unsupported` 错误（调用方按 `cfg(target_os = "linux")` 调用）。
pub fn make_core_nondumpable() -> io::Result<()> {
    #[cfg(unix)]
    {
        imp::make_core_nondumpable()
    }
    #[cfg(not(unix))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "只有 Linux 需要把核心设为不可转储",
        ))
    }
}

// ======================================================================
// worker 一侧
// ======================================================================

/// worker 一侧的自施加与自检（规范第 4.3、4.6、7.2 节；只由 `clairmap-worker` 调用，`cargo xtask arch` 检查调用点）。
///
/// 启动序列（规范第 4.6、7.2 节）：
///
/// 1. `main` 第一行 [`first_line`]；
/// 2. 预加载（期间不得创建任何线程）；
/// 3. [`list_fds`]（必须在锁死之前：之后 `/proc` 不可读）；
/// 4. [`lock_down`]：Linux 施加 Landlock 与三层 seccomp（内部先查线程数为 1）；Windows 是空操作（限制都在创建时施加）；
/// 5. 自检：[`fd_self_check`]、[`path_self_check`]，最后 [`net_self_check`]；
/// 6. 发 `hello`（`self_applied`、`landlock_abi` 取自 [`Locked`]，`net_check` 取自 [`NetResult`]）。
///
/// 任一步失败：不发 `hello`，以契约里登记的保留退出码经 [`exit_reserved`] 结束（`clairmap-worker` 把 [`ConfineError`] 映射到退出码；
/// [`ConfineError::NetCheckFailed`] 对应“网络自检失败”，核心据此记 `n` 缺失）。
///
/// 这里的枚举是平台层自己的一份（平台层不依赖契约），`clairmap-worker` 负责映射到契约的枚举。
pub mod confine {
    use std::fmt;
    use std::net::SocketAddr;
    use std::path::Path;
    use std::time::Duration;

    #[cfg(unix)]
    use crate::sandbox_unix as imp;
    #[cfg(windows)]
    use crate::sandbox_win as imp;
    use crate::seccomp_rules::{ReadScope, ViolationAction};

    /// worker 自施加的措施（`hello.self_applied`，规范第 8.5 节）。
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum SelfApplied {
        Landlock,
        LandlockNet,
        LandlockScope,
        Seccomp,
        NoDump,
        Seatbelt,
    }

    /// 网络自检的结果（`hello.net_check`，规范第 4.3、4.6、8.5 节）。只有“通过”的取值；不通过是 [`ConfineError::NetCheckFailed`]。
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum NetResult {
        /// Windows：直接向 AFD 要 TCP 端点即被拒（核心记 `net_basis = driver`）。
        AfdEndpointDenied,
        /// Windows：端点建成，连接固定地址时被过滤平台拒绝访问（核心记 `net_basis = filter`）。
        AfdConnectDenied,
        /// Linux：`socket(AF_INET)` 与 `socket(AF_UNIX)` 都返回 EACCES（B 层，核心记 `net_basis = seccomp`）。
        SocketDenied,
    }

    /// 卷根目录的探测结果（`probe-result` 的每一项，规范第 3.8、8.5 节）。
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum RootAccess {
        /// 以列目录权限打开成功：沙箱挡不住这个卷。
        Opened,
        /// 被拒绝。
        Denied,
        /// 不存在或设备未就绪。
        Absent,
        /// 其他错误，或没有答复。
        Error,
    }

    /// worker 自施加与自检的失败。不含路径与任何不可信字节；`step` 是平台层的固定步骤名，`os_error` 是原始错误码。
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum ConfineError {
        /// 本平台没有这一步（macOS 的锁死等）。
        Unsupported,
        /// `main` 第一行的进程加固没有做到必需的部分（Linux 的不可转储）。
        Hardening { step: &'static str },
        /// 锁死前线程数不为 1（规范第 4.6 节第 3 步）。
        MultiThreaded { threads: u32 },
        /// Landlock 施加失败（硬性要求模式下内核不支持某项权限也在这里）。
        Landlock {
            step: &'static str,
            os_error: Option<i32>,
        },
        /// seccomp 过滤器生成或安装失败（含线程同步不可用且线程数大于 1）。
        Seccomp {
            step: &'static str,
            os_error: Option<i32>,
        },
        /// fd 自检：0、1、2 之外有不是只读普通文件的 fd（套接字、可写 fd、目录 fd）。fd 编号不敏感。
        FdLeak { fd: i32 },
        /// 路径自检：白名单外的固定路径打开成功，或白名单内的固定路径以写方式打开成功。
        PathCheck { step: &'static str },
        /// 网络自检不通过（连通、超时、不可达、别的错误码，规范第 4.3、4.6 节）：以“网络自检失败”的保留退出码结束。
        NetCheckFailed { os_error: Option<i32> },
        /// 其他系统调用失败（读 `/proc/self/status`、`/proc/self/fd` 等）。
        Io {
            step: &'static str,
            os_error: Option<i32>,
        },
    }

    impl ConfineError {
        /// 是网络自检不通过（对应契约的 `NET_CHECK_FAILED` 退出码，核心记 `n` 缺失）。
        pub fn is_net_check_failure(&self) -> bool {
            matches!(self, Self::NetCheckFailed { .. })
        }
    }

    impl fmt::Display for ConfineError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            let code = |os_error: &Option<i32>| match os_error {
                Some(code) => format!("（系统错误码 {code}）"),
                None => String::new(),
            };
            match self {
                Self::Unsupported => f.write_str("本平台或本构建不支持这一步"),
                Self::Hardening { step } => write!(f, "进程加固失败：{step}"),
                Self::MultiThreaded { threads } => {
                    write!(f, "锁死前线程数为 {threads}，必须为 1")
                }
                Self::Landlock { step, os_error } => {
                    write!(f, "Landlock 施加失败：{step}{}", code(os_error))
                }
                Self::Seccomp { step, os_error } => {
                    write!(f, "seccomp 施加失败：{step}{}", code(os_error))
                }
                Self::FdLeak { fd } => write!(f, "fd 自检失败：fd {fd} 不允许保留"),
                Self::PathCheck { step } => write!(f, "路径自检失败：{step}"),
                Self::NetCheckFailed { os_error } => {
                    write!(f, "网络自检失败{}", code(os_error))
                }
                Self::Io { step, os_error } => {
                    write!(f, "系统调用失败：{step}{}", code(os_error))
                }
            }
        }
    }

    impl std::error::Error for ConfineError {}

    /// `main` 第一行（规范第 4.6 节第 1 步、ADR-0026 第 6 条）：进程加固（[`crate::harden::harden_process`]），Linux 上设不可转储
    /// （D 的机制）。**已实现**（复用现有加固）：Linux 上不可转储没有设成即 [`ConfineError::Hardening`]；Windows 与 macOS 的加固步骤
    /// 失败不致命（Windows 的 D 靠 WER 排除登记，错误模式继承自核心），只返回 `Ok`。W1 的 panic 钩子由 `clairmap-worker` 自己装。
    pub fn first_line() -> Result<(), ConfineError> {
        imp::confine_first_line()
    }

    /// [`lock_down`] 的参数。
    #[derive(Debug, Clone, Copy)]
    pub struct LockSpec<'a> {
        /// `runtime` 子目录：Landlock 只对它授读文件、读目录、执行。
        pub runtime_dir: &'a Path,
        /// 另外只读授权的文件（`/dev/null`、`/dev/urandom`，规范第 3.3 节；逐项删减确认后可能为空）。
        pub read_files: &'a [&'a Path],
        /// 该种类声明了“可预加载后锁死”：没有 Landlock 时以 L1 的 B 层（拒绝一切按路径的调用）继续；
        /// 不可锁死的种类遇到没有 Landlock 时用 L2 的 B 层继续（读不受限，核心按读回与 `hello` 判 L0）。
        pub lockable: bool,
    }

    /// [`lock_down`] 的结果：`hello` 要报告的内容。
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Locked {
        /// 施加的 Landlock ABI；不是 Linux 或在 L1 时为 0。
        pub landlock_abi: u8,
        /// 已自施加的措施（含 [`first_line`] 设的 [`SelfApplied::NoDump`]：锁死时读回本进程状态得出）。
        pub self_applied: Vec<SelfApplied>,
        /// 安装的 seccomp 过滤器层数：Linux 为 3（[`crate::seccomp_rules::FILTER_LAYERS`]），Windows 为 0。
        pub filter_layers: u8,
        /// 选定的违规动作（Linux）。
        pub violation_action: Option<ViolationAction>,
        /// B 层的范围：L2（有 Landlock）或 L1（仅锁死）（Linux）。
        pub read_scope: Option<ReadScope>,
    }

    /// 锁死（规范第 4.6 节第 3–6 步）：先查线程数为 1；Landlock（硬性要求模式；按探测到的 ABI 另加网络规则、作用域、
    /// “作用于全部线程”）；再按 C、B、A 次序带线程同步安装 [`crate::seccomp_rules::build_filters`] 生成的三层过滤器。L1 实现。
    ///
    /// Windows 是空操作，返回空的 [`Locked`]（限制都在创建进程时施加）；macOS 返回 [`ConfineError::Unsupported`]。
    pub fn lock_down(spec: &LockSpec<'_>) -> Result<Locked, ConfineError> {
        #[cfg(windows)]
        {
            let _ = spec;
            Ok(Locked::default())
        }
        #[cfg(unix)]
        {
            imp::confine_lock_down(spec)
        }
    }

    /// 网络自检（W2、X2、X4；发 `hello` 之前的最后一步）。
    ///
    /// - Windows（W 实现）：绕过 Winsock，直接向 AFD 要一个 TCP 端点；被拒即 [`NetResult::AfdEndpointDenied`]；建成则绑定后连接
    ///   `target`，在 `timeout` 内得到“拒绝访问”即 [`NetResult::AfdConnectDenied`]；其他任何结果（连通、超时、不可达、别的错误码）
    ///   都是 [`ConfineError::NetCheckFailed`]。最后关闭端点。
    /// - Linux（L1 实现）：`socket(AF_INET, SOCK_STREAM)` 与 `socket(AF_UNIX, SOCK_STREAM)` 都必须返回 EACCES，即
    ///   [`NetResult::SocketDenied`]；别的错误码或成功都是 [`ConfineError::NetCheckFailed`]。`target`、`timeout` 不用。
    /// - `target` 与 `timeout` 取契约常量（`192.0.2.1:9`、1 秒，第七轮裁决 P3），不由任务决定。
    /// - macOS 返回 [`ConfineError::Unsupported`]（不是 `NetCheckFailed`：没有这一步不能让核心误记 `n` 缺失）。
    pub fn net_self_check(
        target: SocketAddr,
        timeout: Duration,
    ) -> Result<NetResult, ConfineError> {
        imp::confine_net_self_check(target, timeout)
    }

    /// 锁死前列出的 fd 编号（规范第 4.6 节第 3 步）。纯数据，测试里可以直接构造。
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct FdList {
        /// 从 `/proc/self/fd` 读到的全部编号（不含读目录时用的那一个），升序。
        pub fds: Vec<i32>,
    }

    /// 锁死之前从 `/proc/self/fd` 列出当前全部 fd 编号，留给 [`fd_self_check`]（锁死后 `/proc` 不可读）。L1 实现。
    ///
    /// Windows 返回空表（没有这一步：句柄白名单在创建时施加）；macOS 返回 [`ConfineError::Unsupported`]。
    pub fn list_fds() -> Result<FdList, ConfineError> {
        #[cfg(windows)]
        {
            Ok(FdList::default())
        }
        #[cfg(unix)]
        {
            imp::confine_list_fds()
        }
    }

    /// fd 自检（规范第 4.6 节第 7 步）：对 `before_lock` 的每个编号逐个 `fcntl` 与 `fstat` 复查；除 0、1、2 外只允许只读打开的
    /// 普通文件（已关闭的编号不算失败），否则 [`ConfineError::FdLeak`]。不得只扫到 fd 数限额。L1 实现。
    ///
    /// Windows 上是句柄自检（规范第 4.3 节句柄白名单在 worker 一侧的复核）：本进程里带“可继承”属性的句柄只能是三根标准句柄，
    /// 否则 [`ConfineError::FdLeak`]（`before_lock` 不用）；macOS 返回 [`ConfineError::Unsupported`]。
    pub fn fd_self_check(before_lock: &FdList) -> Result<(), ConfineError> {
        #[cfg(windows)]
        {
            let _ = before_lock;
            imp::confine_handle_self_check()
        }
        #[cfg(unix)]
        {
            imp::confine_fd_self_check(before_lock)
        }
    }

    /// 路径自检（规范第 4.6 节第 7 步）：打开一个白名单外的固定路径必须失败；以写方式打开白名单内的固定路径（`spec.runtime_dir`
    /// 里的一项）必须失败；否则 [`ConfineError::PathCheck`]。固定路径由 L1 选定，写在平台文件里。L1 实现。
    ///
    /// Windows 返回 `Ok(())`（没有这一步：文件边界由令牌保证、外部读回核对）；macOS 返回 [`ConfineError::Unsupported`]。
    pub fn path_self_check(spec: &LockSpec<'_>) -> Result<(), ConfineError> {
        #[cfg(windows)]
        {
            let _ = spec;
            Ok(())
        }
        #[cfg(unix)]
        {
            imp::confine_path_self_check(spec)
        }
    }

    /// `selfcheck` 种类的卷自检（规范第 3.8 节判定步骤 3、4）：对每个根目录以列目录权限（`FILE_LIST_DIRECTORY`）打开再关闭，
    /// 不列出内容、不读任何文件；结果与 `roots` 等长、同序。W 实现。
    ///
    /// 非 Windows 每项都是 [`RootAccess::Error`]（Linux 不做卷自检）。
    pub fn probe_roots(roots: &[&Path]) -> Vec<RootAccess> {
        #[cfg(windows)]
        {
            imp::confine_probe_roots(roots)
        }
        #[cfg(not(windows))]
        {
            vec![RootAccess::Error; roots.len()]
        }
    }

    /// 以保留退出码立即结束整个进程（W1，规范第 6.4 节）：不展开、不 abort、不发信号、不走快速失败。
    /// Windows 用 `TerminateProcess` 作用于自身（W 实现），Linux 用 `exit_group`（L1 实现）。panic 钩子与 [`ReservedExitAlloc`] 用它。
    ///
    pub fn exit_reserved(code: i32) -> ! {
        imp::confine_exit_reserved(code)
    }

    /// worker 的全局分配器（W1，规范第 6.4 节）：不可失败的分配失败时以 `alloc_failed` 保留退出码经 [`exit_reserved`] 结束。
    ///
    /// - 退出码由 `clairmap-worker` 从契约传入：`#[global_allocator] static A: ReservedExitAlloc = ReservedExitAlloc::new(ALLOC_FAILED);`
    /// - `unsafe impl GlobalAlloc` 在平台文件里（`sandbox_win.rs`、`sandbox_unix.rs`）：转给系统分配器。
    /// - **任何一次**分配失败都结束进程，`try_reserve` 一类可失败分配也一样：稳定版 Rust 的分配器看不出一次分配是否可失败
    ///   （`set_alloc_error_hook` 未稳定）。worker 里因此不要靠可失败分配来探测内存是否够用（规范第 6.4 节）。
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ReservedExitAlloc {
        alloc_failed_code: i32,
    }

    impl ReservedExitAlloc {
        /// `alloc_failed_code` 是契约里登记的 `alloc_failed` 保留退出码。
        pub const fn new(alloc_failed_code: i32) -> Self {
            Self { alloc_failed_code }
        }

        /// 分配失败时用的退出码。
        pub const fn exit_code(&self) -> i32 {
            self.alloc_failed_code
        }
    }
}

// ======================================================================
// 只供测试：不施加沙箱的启动
// ======================================================================

#[cfg(any(test, feature = "test-support"))]
mod unconfined {
    //! [`super::launch_unconfined`] 的实现：标准库的 `Command`，不施加任何沙箱。

    use std::fs::File;
    use std::io;
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
    use std::time::{Duration, Instant};

    use super::{ExitInfo, LaunchError, LaunchSpec, WorkerPipes, spawn_guard};

    struct State {
        child: Child,
        exit: Option<ExitInfo>,
        killed: bool,
    }

    pub(super) struct Plain {
        state: Arc<Mutex<State>>,
        pid: u32,
        pipes: Option<WorkerPipes>,
    }

    #[derive(Clone)]
    pub(super) struct PlainKill {
        state: Arc<Mutex<State>>,
    }

    fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
        state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 结束情况。峰值内存：Windows 用仍然打开的进程句柄读峰值工作集（现有的 [`crate::metrics`] 同一接口）；
    /// Unix 上标准库回收进程时不给 rusage，取不到。
    fn exit_info(child: &Child, status: ExitStatus, killed: bool) -> ExitInfo {
        #[cfg(unix)]
        let (signal, peak_memory) = {
            let _ = child;
            (std::os::unix::process::ExitStatusExt::signal(&status), None)
        };
        #[cfg(windows)]
        let (signal, peak_memory) = (None, crate::win::process_peak_working_set(child).ok());
        ExitInfo {
            code: status.code(),
            signal,
            killed_by_core: killed,
            peak_memory,
        }
    }

    /// 查一次是否已结束；结束时记下结果（标准库在 `try_wait` 返回结束时已回收进程）。
    fn poll(state: &mut State) -> io::Result<Option<ExitInfo>> {
        if let Some(info) = state.exit {
            return Ok(Some(info));
        }
        Ok(state.child.try_wait()?.map(|status| {
            let info = exit_info(&state.child, status, state.killed);
            state.exit = Some(info);
            info
        }))
    }

    fn kill(state: &Mutex<State>) {
        let mut state = lock(state);
        if matches!(poll(&mut state), Ok(Some(_))) {
            return;
        }
        state.killed = true;
        let _ = state.child.kill();
    }

    fn to_file<T>(pipe: T) -> File
    where
        File: From<OwnedPipe>,
        OwnedPipe: From<T>,
    {
        File::from(OwnedPipe::from(pipe))
    }

    #[cfg(windows)]
    type OwnedPipe = std::os::windows::io::OwnedHandle;
    #[cfg(unix)]
    type OwnedPipe = std::os::fd::OwnedFd;

    pub(super) fn spawn(spec: &LaunchSpec<'_>) -> Result<Plain, LaunchError> {
        let mut command = Command::new(spec.exe);
        command
            .args(spec.args)
            .env_clear()
            .current_dir(spec.runtime_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (name, value) in spec.env {
            command.env(name, value);
        }
        let spawned = {
            let _guard = spawn_guard();
            command.spawn()
        };
        let mut child = spawned.map_err(|error| LaunchError::Spawn {
            step: "spawn",
            os_error: error.raw_os_error(),
        })?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(LaunchError::Spawn {
                step: "stdio",
                os_error: None,
            });
        };
        let pid = child.id();
        Ok(Plain {
            state: Arc::new(Mutex::new(State {
                child,
                exit: None,
                killed: false,
            })),
            pid,
            pipes: Some(WorkerPipes {
                stdin: to_file(stdin),
                stdout: to_file(stdout),
                stderr: to_file(stderr),
            }),
        })
    }

    impl Plain {
        pub(super) fn pid(&self) -> u32 {
            self.pid
        }

        pub(super) fn take_stdio(&mut self) -> Option<WorkerPipes> {
            self.pipes.take()
        }

        pub(super) fn kill(&self) {
            kill(&self.state);
        }

        pub(super) fn kill_handle(&self) -> PlainKill {
            PlainKill {
                state: Arc::clone(&self.state),
            }
        }

        pub(super) fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<ExitInfo>> {
            let deadline = Instant::now().checked_add(timeout);
            let mut pause = Duration::from_millis(1);
            loop {
                if let Some(info) = poll(&mut lock(&self.state))? {
                    return Ok(Some(info));
                }
                let remaining = match deadline {
                    Some(deadline) => deadline.saturating_duration_since(Instant::now()),
                    None => pause,
                };
                if remaining.is_zero() {
                    return Ok(None);
                }
                std::thread::sleep(pause.min(remaining));
                pause = (pause * 2).min(Duration::from_millis(20));
            }
        }

        pub(super) fn terminate_and_reap(&mut self) {
            let mut state = lock(&self.state);
            if matches!(poll(&mut state), Ok(Some(_))) {
                return;
            }
            state.killed = true;
            let _ = state.child.kill();
            if let Ok(status) = state.child.wait() {
                state.exit = Some(exit_info(&state.child, status, true));
            }
        }
    }

    impl PlainKill {
        pub(super) fn kill(&self) {
            kill(&self.state);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::thread;
    use std::time::Instant;

    use super::confine::{self, ConfineError, LockSpec, RootAccess};
    use super::*;

    /// 测试用的启动参数：`exe` 加参数，环境只放系统需要的 `SystemRoot`（Windows）。
    struct Program {
        exe: PathBuf,
        args: Vec<&'static str>,
        env: Vec<(&'static str, OsString)>,
        runtime: PathBuf,
    }

    impl Program {
        fn new(exe: PathBuf, args: &[&'static str]) -> Self {
            let mut env = Vec::new();
            if let Some(root) = std::env::var_os("SystemRoot") {
                env.push(("SystemRoot", root));
            }
            Self {
                exe,
                args: args.to_vec(),
                env,
                runtime: std::env::temp_dir(),
            }
        }

        fn launch(&self) -> Sandboxed {
            let env: Vec<(&str, &OsStr)> = self
                .env
                .iter()
                .map(|(name, value)| (*name, value.as_os_str()))
                .collect();
            let spec = LaunchSpec {
                env: &env,
                ..base_spec(&self.exe, &self.runtime, &self.args)
            };
            launch_unconfined(&spec).expect("启动测试子进程")
        }
    }

    fn base_spec<'a>(exe: &'a Path, runtime: &'a Path, args: &'a [&'a str]) -> LaunchSpec<'a> {
        LaunchSpec {
            exe,
            runtime_dir: runtime,
            args,
            env: &[],
            memory_bytes: 256 * 1024 * 1024,
            cpu_secs: 60,
            capability_name: "clairmapRuntime",
            container_prefix: "clairmap",
            mitigations_off: &[],
            microsoft_signed_only: false,
        }
    }

    #[cfg(windows)]
    fn system32(name: &str) -> PathBuf {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
        PathBuf::from(root).join("System32").join(name)
    }

    /// 把标准输入原样（或排序后）写到标准输出的程序。
    fn echo_program() -> Program {
        #[cfg(windows)]
        {
            Program::new(system32("sort.exe"), &[])
        }
        #[cfg(unix)]
        {
            Program::new(PathBuf::from("/bin/cat"), &[])
        }
    }

    /// 往标准错误写一行的程序。
    fn stderr_program() -> Program {
        #[cfg(windows)]
        {
            Program::new(system32("cmd.exe"), &["/d", "/c", "echo err 1>&2"])
        }
        #[cfg(unix)]
        {
            Program::new(PathBuf::from("/bin/sh"), &["-c", "echo err >&2"])
        }
    }

    /// 以退出码 3 结束的程序。
    fn exit3_program() -> Program {
        #[cfg(windows)]
        {
            Program::new(system32("cmd.exe"), &["/d", "/c", "exit 3"])
        }
        #[cfg(unix)]
        {
            Program::new(PathBuf::from("/bin/sh"), &["-c", "exit 3"])
        }
    }

    /// 运行约 30 秒、不派生孙进程的程序（孙进程会占着管道，干扰“被杀后读到结束”的判断）。
    fn sleeper_program() -> Program {
        #[cfg(windows)]
        {
            Program::new(system32("PING.EXE"), &["-n", "30", "127.0.0.1"])
        }
        #[cfg(unix)]
        {
            Program::new(PathBuf::from("/bin/sleep"), &["30"])
        }
    }

    /// 在另一个线程里把管道读到结束，至多等 `limit`；超时返回 `None`。
    fn read_to_end_within(mut pipe: File, limit: Duration) -> Option<Vec<u8>> {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let mut data = Vec::new();
            let outcome = match pipe.read_to_end(&mut data) {
                Ok(_) => Some(data),
                Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Some(data),
                Err(_) => None,
            };
            let _ = sender.send(outcome);
        });
        receiver.recv_timeout(limit).ok().flatten()
    }

    // ---------- spawn_guard ----------

    // REQ: SBX-001
    #[test]
    fn sbx_001_spawn_guard_never_lets_two_holders_overlap() {
        let inside = Arc::new(AtomicUsize::new(0));
        let overlaps = Arc::new(AtomicUsize::new(0));
        let workers: Vec<_> = (0..4)
            .map(|_| {
                let inside = Arc::clone(&inside);
                let overlaps = Arc::clone(&overlaps);
                thread::spawn(move || {
                    for _ in 0..50 {
                        let _guard = spawn_guard();
                        if inside.fetch_add(1, Ordering::SeqCst) != 0 {
                            overlaps.fetch_add(1, Ordering::SeqCst);
                        }
                        thread::sleep(Duration::from_micros(200));
                        inside.fetch_sub(1, Ordering::SeqCst);
                    }
                })
            })
            .collect();
        for worker in workers {
            worker.join().expect("线程正常结束");
        }
        assert_eq!(overlaps.load(Ordering::SeqCst), 0, "两个线程同时持有了锁");
    }

    // REQ: SBX-001
    #[test]
    fn sbx_001_spawn_guard_blocks_a_second_holder_until_released() {
        let held = spawn_guard();
        let acquired = Arc::new(AtomicBool::new(false));
        let waiter = {
            let acquired = Arc::clone(&acquired);
            thread::spawn(move || {
                let _guard = spawn_guard();
                acquired.store(true, Ordering::SeqCst);
            })
        };
        thread::sleep(Duration::from_millis(150));
        assert!(
            !acquired.load(Ordering::SeqCst),
            "持锁期间别的线程不应取得锁"
        );
        drop(held);
        waiter.join().expect("等待者取得锁后结束");
        assert!(acquired.load(Ordering::SeqCst));
    }

    #[test]
    fn sbx_001_spawn_guard_survives_a_panicking_holder() {
        let outcome = thread::spawn(|| {
            let _guard = spawn_guard();
            panic!("持锁时 panic");
        })
        .join();
        assert!(outcome.is_err());
        // 锁不保护数据，中毒后照常取得。
        drop(spawn_guard());
    }

    // ---------- 不施加沙箱的启动 ----------

    // REQ: SBX-001
    #[test]
    fn sbx_001_unconfined_launch_round_trips_through_the_three_pipes() {
        let mut worker = echo_program().launch();
        assert!(worker.pid() > 0);
        let pipes = worker.take_stdio().expect("第一次取到管道");
        assert!(worker.take_stdio().is_none(), "管道只能取一次");
        let WorkerPipes {
            mut stdin,
            stdout,
            stderr,
        } = pipes;
        stdin.write_all(b"ping\n").expect("写标准输入");
        drop(stdin);
        let output = read_to_end_within(stdout, Duration::from_secs(20)).expect("标准输出读到结束");
        assert!(
            String::from_utf8_lossy(&output).contains("ping"),
            "{:?}",
            String::from_utf8_lossy(&output)
        );
        let errors = read_to_end_within(stderr, Duration::from_secs(20)).expect("标准错误读到结束");
        assert!(errors.is_empty());
        let exit = worker
            .wait_timeout(Duration::from_secs(20))
            .expect("等待")
            .expect("已结束");
        assert_eq!(exit.code, Some(0));
        assert!(!exit.killed_by_core);
        // 结束之后再等返回同一个结果。
        assert_eq!(
            worker.wait_timeout(Duration::ZERO).expect("再查"),
            Some(exit)
        );
        // 不施加沙箱的进程：读回两部分都是 None，两个“超限”查询为 false，WerFault 相关为 0 与 false。
        assert_eq!(worker.readback(), Readback::default());
        assert!(!worker.memory_limit_hit() && !worker.cpu_limit_hit());
        assert_eq!(reap_wer_fault(&worker), 0);
        assert!(!hung_wer_fault(&worker, Duration::ZERO));
    }

    // REQ: SBX-001
    #[test]
    fn sbx_001_unconfined_launch_delivers_stderr_on_its_own_pipe() {
        let mut worker = stderr_program().launch();
        let pipes = worker.take_stdio().expect("管道");
        drop(pipes.stdin);
        let errors = read_to_end_within(pipes.stderr, Duration::from_secs(20)).expect("标准错误");
        assert!(String::from_utf8_lossy(&errors).contains("err"));
        let output = read_to_end_within(pipes.stdout, Duration::from_secs(20)).expect("标准输出");
        assert!(output.is_empty());
        let exit = worker
            .wait_timeout(Duration::from_secs(20))
            .expect("等待")
            .expect("已结束");
        assert_eq!(exit.code, Some(0));
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_wait_timeout_reports_a_normal_exit_code() {
        let mut worker = exit3_program().launch();
        let exit = worker
            .wait_timeout(Duration::from_secs(20))
            .expect("等待")
            .expect("已结束");
        assert_eq!(exit.code, Some(3));
        assert_eq!(exit.signal, None);
        assert!(!exit.killed_by_core);
        // Windows 上读得到峰值内存（不施加沙箱的进程用进程句柄读峰值工作集）；Unix 上标准库不给 rusage。
        assert_eq!(exit.peak_memory.is_some(), cfg!(windows), "{exit:?}");
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_wait_timeout_times_out_then_kill_ends_the_process() {
        let mut worker = sleeper_program().launch();
        let started = Instant::now();
        assert_eq!(
            worker
                .wait_timeout(Duration::from_millis(200))
                .expect("等待"),
            None,
            "还在运行时应超时返回 None"
        );
        assert!(started.elapsed() >= Duration::from_millis(200));
        assert_eq!(worker.wait_timeout(Duration::ZERO).expect("只查一次"), None);
        worker.kill();
        worker.kill(); // 幂等
        let exit = worker
            .wait_timeout(Duration::from_secs(20))
            .expect("等待")
            .expect("强杀后结束");
        assert!(exit.killed_by_core);
        #[cfg(unix)]
        assert_eq!(exit.signal, Some(9), "{exit:?}");
        #[cfg(windows)]
        assert!(exit.code.is_some(), "{exit:?}");
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_kill_handle_ends_the_process_from_another_thread() {
        let mut worker = sleeper_program().launch();
        let handle = worker.kill_handle();
        let killer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            handle.kill();
            handle
        });
        let exit = worker
            .wait_timeout(Duration::from_secs(20))
            .expect("等待")
            .expect("被另一个线程强杀后结束");
        assert!(exit.killed_by_core);
        let handle = killer.join().expect("强杀线程");
        drop(worker);
        // 回收之后再杀是空操作。
        handle.kill();
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_drop_kills_and_reaps_the_process() {
        let mut worker = sleeper_program().launch();
        let pipes = worker.take_stdio().expect("管道");
        let handle = worker.kill_handle();
        let started = Instant::now();
        drop(worker);
        // 进程被杀，写端随之关闭：标准输出很快读到结束（不会等满 30 秒）。
        assert!(
            read_to_end_within(pipes.stdout, Duration::from_secs(15)).is_some(),
            "Drop 之后标准输出应读到结束"
        );
        assert!(started.elapsed() < Duration::from_secs(15));
        handle.kill();
    }

    // REQ: SBX-001
    #[test]
    fn sbx_001_launch_rejects_invalid_specs_with_fixed_messages() {
        let runtime = std::env::temp_dir();
        let absolute = echo_program().exe;
        let relative = Path::new("relative-worker");
        let error = launch_unconfined(&base_spec(relative, &runtime, &[])).expect_err("相对路径");
        assert!(matches!(error, LaunchError::InvalidSpec(_)));
        assert!(!error.to_string().contains("relative-worker"), "{error}");
        let value = OsStr::new("x");
        for name in ["", "A=B", "名字"] {
            let env = [(name, value)];
            let spec = LaunchSpec {
                env: &env,
                ..base_spec(&absolute, &runtime, &[])
            };
            assert!(matches!(
                launch_unconfined(&spec),
                Err(LaunchError::InvalidSpec(_))
            ));
            assert!(matches!(launch(&spec), Err(LaunchError::InvalidSpec(_))));
        }
        let spec = LaunchSpec {
            memory_bytes: 0,
            ..base_spec(&absolute, &runtime, &[])
        };
        assert!(matches!(launch(&spec), Err(LaunchError::InvalidSpec(_))));
    }

    #[test]
    fn sbx_001_unconfined_launch_of_a_missing_program_is_a_spawn_error() {
        let runtime = std::env::temp_dir();
        let missing = runtime.join("clairmap-no-such-worker-0xdeadbeef");
        let error = launch_unconfined(&base_spec(&missing, &runtime, &[])).expect_err("不存在");
        assert!(matches!(error, LaunchError::Spawn { .. }), "{error:?}");
        assert!(!error.to_string().contains("deadbeef"), "{error}");
    }

    // ---------- 各平台的真实行为（不在沙箱里时） ----------

    // REQ: SBX-001
    #[test]
    fn sbx_001_launch_follows_the_platform() {
        let runtime = std::env::temp_dir();
        let exe = echo_program().exe;
        let result = launch(&base_spec(&exe, &runtime, &[]));
        if cfg!(any(windows, target_os = "linux")) {
            // 有沙箱启动的平台：不再是占位。系统自带的程序在沙箱里能否跑起来不在这里断言（启动成功，或如实报告施加失败）。
            match result {
                Ok(mut child) => {
                    child.kill();
                    let exit = child
                        .wait_timeout(Duration::from_secs(30))
                        .expect("等待被强杀的子进程");
                    assert!(exit.is_some(), "强杀之后应在限定时间内回收");
                }
                Err(error) => {
                    assert_ne!(error, LaunchError::Unsupported);
                    assert!(!error.to_string().is_empty());
                }
            }
        } else {
            let error = result.expect_err("这个平台没有沙箱启动");
            assert_eq!(error, LaunchError::Unsupported);
            assert!(!error.to_string().is_empty());
        }
    }

    // REQ: SBX-004
    #[test]
    fn sbx_004_probe_follows_the_platform() {
        let probe = probe();
        assert_eq!(probe.platform, Platform::current());
        if cfg!(windows) {
            let windows = probe.windows.expect("Windows 部分");
            assert!(probe.linux.is_none());
            assert!(matches!(windows.lowbox_api, Observed::Value(_)));
            assert!(matches!(windows.lpac, Observed::Value(_)));
            assert!(matches!(windows.derive_capability_api, Observed::Value(_)));
            assert!(matches!(windows.mitigation_form, Observed::Value(_)));
            assert!(matches!(windows.admin_enabled, Observed::Value(_)));
        } else if cfg!(target_os = "linux") {
            let linux = probe.linux.expect("Linux 部分");
            assert!(probe.windows.is_none());
            // 测试机的内核都有 seccomp 过滤器；Landlock 可以没有（ABI 0），但必须探测得出来。
            assert_eq!(linux.seccomp, Observed::Value(true));
            assert!(matches!(linux.seccomp_tsync, Observed::Value(_)));
            assert!(matches!(linux.landlock_abi, Observed::Value(_)));
            assert!(!matches!(linux.core_nondumpable, Observed::Absent));
        } else {
            assert!(probe.windows.is_none() && probe.linux.is_none());
        }
    }

    // REQ: SBX-004
    #[test]
    fn sbx_004_wer_functions_follow_the_platform() {
        assert!(wer_exclusion_status(&["dir\\clairmap-worker.exe"]).is_err());
        assert!(register_wer_exclusion(&[""]).is_err());
        assert!(unregister_wer_exclusion(&["a/b.exe"]).is_err());
        let names = ["clairmap-worker.exe"];
        let config = machine_dump_config(&names);
        assert_eq!(config.local_dumps_per_exe.len(), 1);
        assert_eq!(config.local_dumps_per_exe[0].0, "clairmap-worker.exe");
        if cfg!(windows) {
            // 这里只读：登记与撤销会改当前用户的注册表，由 `tests/sandbox_win.rs` 用专门的文件名测。
            assert_ne!(config.local_dumps_global, Observed::Absent);
            assert!(matches!(config.aedebug_64, Observed::Value(_)));
            let status = wer_exclusion_status(&names).expect("读回登记");
            assert_eq!(status.len(), 1);
            assert_eq!(status[0].0, "clairmap-worker.exe");
        } else {
            assert_eq!(config.local_dumps_global, Observed::Absent);
            assert_eq!(
                register_wer_exclusion(&names).expect("非 Windows"),
                RegisterOutcome::Skipped
            );
            assert_eq!(unregister_wer_exclusion(&names).expect("非 Windows"), 0);
            assert!(volume_roots().expect("非 Windows").is_empty());
        }
    }

    // REQ: SBX-001
    #[test]
    fn sbx_001_confine_steps_outside_a_sandbox_fail_closed() {
        let runtime = std::env::temp_dir();
        let spec = LockSpec {
            runtime_dir: &runtime,
            read_files: &[],
            lockable: true,
        };
        let roots = [runtime.as_path()];
        let target = "192.0.2.1:9".parse().expect("地址");
        let net = confine::net_self_check(target, Duration::from_secs(1));
        if cfg!(windows) {
            // 不在沙箱里：临时目录打得开；网络没有被拦，自检必须失败（超时、不可达、连通都算）。
            assert_eq!(confine::probe_roots(&roots), vec![RootAccess::Opened]);
            assert!(
                matches!(net, Err(ref error) if error.is_net_check_failure()),
                "{net:?}"
            );
            assert_eq!(confine::lock_down(&spec), Ok(confine::Locked::default()));
            assert_eq!(confine::list_fds(), Ok(confine::FdList::default()));
            // 测试进程里别的测试会临时建可继承的句柄，这里只要求不 panic、失败时如实报泄露。
            match confine::fd_self_check(&confine::FdList::default()) {
                Ok(()) | Err(ConfineError::FdLeak { .. }) => {}
                Err(other) => panic!("句柄自检：{other:?}"),
            }
            assert_eq!(confine::path_self_check(&spec), Ok(()));
        } else if cfg!(target_os = "linux") {
            assert_eq!(confine::probe_roots(&roots), vec![RootAccess::Error]);
            // 不在沙箱里：socket 建得成，自检必须失败。
            assert!(
                matches!(net, Err(ref error) if error.is_net_check_failure()),
                "{net:?}"
            );
            // 测试进程是多线程的：锁死在做任何不可逆的事之前就拒绝。
            assert!(matches!(
                confine::lock_down(&spec),
                Err(ConfineError::MultiThreaded { threads }) if threads > 1
            ));
            let fds = confine::list_fds().expect("列出 fd");
            assert!(fds.fds.contains(&0) && fds.fds.contains(&2));
        } else {
            assert_eq!(confine::probe_roots(&roots), vec![RootAccess::Error]);
            assert_eq!(net, Err(ConfineError::Unsupported));
            assert_eq!(confine::lock_down(&spec), Err(ConfineError::Unsupported));
            assert_eq!(confine::list_fds(), Err(ConfineError::Unsupported));
        }
        let error = ConfineError::NetCheckFailed { os_error: Some(5) };
        assert!(error.is_net_check_failure());
        assert!(error.to_string().contains('5'));
        assert_eq!(confine::ReservedExitAlloc::new(71).exit_code(), 71);
    }

    #[test]
    fn sbx_004_codes_are_stable() {
        assert_eq!(Mitigation::ALL.len(), 11);
        let codes: Vec<&str> = Mitigation::ALL.iter().map(|item| item.code()).collect();
        assert_eq!(codes[0], "win32k");
        assert_eq!(codes[10], "cet");
        assert_eq!(Capability::D.code(), "d");
        assert!(Observed::Value(3u32).is(&3));
        assert!(!Observed::<u32>::Absent.is(&3));
        assert_eq!(Observed::<u32>::default(), Observed::Unreadable);
    }
}
