//! Linux 的沙箱启动（自写 `fork`/`exec`）、外部读回、能力探测、核心不可转储、worker 自施加与自检（L1 轨道；
//! ADR-0034 第 7.3 节，规范第 4.5、4.6、4.10、4.11 节）。macOS 在 M1 一律“不支持”（M2 定 Seatbelt）。
//!
//! # 布局
//!
//! - 全部 `unsafe` 集中在本文件（`cargo xtask arch` 的白名单），对外是门面（[`crate::sandbox`]）里的安全函数。
//! - Unix 共用（本层）：worker 的全局分配器 [`ReservedExitAlloc`] 的 `GlobalAlloc`、[`confine_exit_reserved`]、
//!   [`confine_first_line`]、[`runtime_dir_status`]、[`grant_runtime_dir`]、[`make_core_nondumpable`]。
//! - Linux 专有放在 [`linux`] 模块里（`cfg(target_os = "linux")`）；其余 Unix（macOS）取 [`unsupported`] 里的桩：
//!   启动返回“不支持”，探测与读回类返回保守值。
//!
//! # 核心一侧：exec 之前（规范第 4.5 节）
//!
//! `fork` 之前备好全部数据（这时可以分配内存）：可执行文件路径、固定参数、环境块、工作目录、核心自己的进程号、
//! `/proc/self/fd` 里最大的编号、fd 软限额。`fork` 之后、`exec` 之前只做异步信号安全的原始系统调用：不分配、不加锁、
//! 不碰 Rust 运行时。任何一步失败都把“步骤号 + errno”写进 fd 3 后立即退出；`exec` 成功时 fd 3 因 CLOEXEC 关闭，
//! 核心读到结束即知成功。失败经 [`LaunchError`] 回报：步骤名是固定文字，不含路径。
//!
//! **父进程死亡信号绑定的是调用 [`launch`] 的那个线程**（规范第 3.6 节 K）：该线程一退出，worker 就会收到 SIGKILL，
//! 哪怕核心进程还在。所以调用方必须从一个生命期覆盖整个消费运行的专用线程调用 `launch`；本实现按此假设工作，
//! 子进程里只用 `getppid` 复查“父进程仍是核心”（进程级的死亡），线程退出无法从子进程察觉。
//!
//! 内存限额用哪一种 rlimit（数据段还是地址空间）在子进程里探测：先把数据段软限额降到 1 MiB、试一次 64 MiB 的
//! `mmap`，得到 ENOMEM 说明这个内核的数据段限额管 mmap（规范第 6.3 节），随即设回真正的限额。探测与设置都是原始系统调用，
//! 所以 `launch` 不需要另起探测子进程，也不会去拿进程创建锁（门面已经持有它）。
//!
//! # worker 一侧：hello 之前（规范第 4.6 节）
//!
//! [`linux::confine_lock_down`] 先查线程数为 1，再按硬性要求施加 Landlock（规则集来自
//! [`crate::seccomp_rules::landlock_rules`]，由 L2 轨道生成），然后按 C、B、A 次序带线程同步安装三层过滤器
//! （[`crate::seccomp_rules::build_filters`]）。没有“终止进程”动作时先做 SIGSYS 守卫（处置复位缺省、解除屏蔽）再装
//! 陷入方式的过滤器。安装过滤器的那个函数（[`linux::install_filter_program`]）同时供能力探测的短命子进程使用，
//! 所以“本机能不能装、能不能线程同步”总是实测得出。

#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::io;
use std::path::Path;

use crate::sandbox::confine::ReservedExitAlloc;
use crate::sandbox::{Observed, RuntimeDirStatus};

#[cfg(target_os = "linux")]
pub(crate) use linux::{
    Confined, ConfinedKill, confine_fd_self_check, confine_list_fds, confine_lock_down,
    confine_net_self_check, confine_path_self_check, launch, probe,
};
#[cfg(not(target_os = "linux"))]
pub(crate) use unsupported::{
    Confined, ConfinedKill, confine_fd_self_check, confine_list_fds, confine_lock_down,
    confine_net_self_check, confine_path_self_check, launch, probe,
};

// ======================================================================
// worker 的全局分配器（Unix 共用；规范第 6.4 节，W1）
// ======================================================================

// SAFETY: 四个方法按 `GlobalAlloc` 的契约实现：同一块内存只释放一次、layout 与分配时相同，全部由调用方保证；
// 分配全部转给系统分配器（`std::alloc::System`），失败时不返回空指针，而是以 `alloc_failed` 保留退出码经
// `exit_reserved` 结束整个进程（稳定版 Rust 的分配器分不清可失败分配，一律结束：规范第 6.4 节，主会话的裁决）。
// `exit_reserved` 是一次 `exit_group` 系统调用：不分配、不加锁、不展开、不发信号。
unsafe impl GlobalAlloc for ReservedExitAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: layout 非零尺寸且对齐合法（GlobalAlloc 调用方的义务），与 `System.alloc` 的前置条件相同。
        let pointer = unsafe { System.alloc(layout) };
        if pointer.is_null() {
            confine_exit_reserved(self.exit_code());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: pointer 是本分配器先前返回、尚未释放的块，layout 与分配时相同（GlobalAlloc 调用方的义务）。
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: 同 `alloc`。
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if pointer.is_null() {
            confine_exit_reserved(self.exit_code());
        }
        pointer
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: pointer 是本分配器先前返回、尚未释放的块，layout 与分配时相同，new_size 非 0（GlobalAlloc 调用方的义务）。
        let pointer = unsafe { System.realloc(pointer, layout, new_size) };
        if pointer.is_null() {
            confine_exit_reserved(self.exit_code());
        }
        pointer
    }
}

// ======================================================================
// 两类 Unix 共用的函数
// ======================================================================

/// 以保留退出码立即结束整个进程（规范第 6.4 节）：不展开、不 abort、不发信号、不走快速失败，因此不产生 core。
/// Linux 用 `exit_group`（结束全部线程）；其他 Unix 用 `_exit`。panic 钩子与 [`ReservedExitAlloc`] 用它。
pub(crate) fn confine_exit_reserved(code: i32) -> ! {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: exit_group 只带退出码、不会失败；结束整个进程而不是调用线程。
        unsafe {
            libc::syscall(libc::SYS_exit_group, code as libc::c_long);
        }
    }
    // 不应到达：上面的调用不返回。万一返回，`_exit` 同样不运行退出清理、不发信号。
    // SAFETY: `_exit` 只带退出码，不会失败。
    unsafe { libc::_exit(code) }
}

/// `main` 第一行：进程加固；Linux 上不可转储没有设成即失败（D 的机制）。
pub(crate) fn confine_first_line() -> Result<(), crate::sandbox::confine::ConfineError> {
    let report = crate::harden::harden_process();
    let dumpable_failed = report.failed().any(|step| step.name == "dumpable");
    if dumpable_failed {
        return Err(crate::sandbox::confine::ConfineError::Hardening { step: "dumpable" });
    }
    Ok(())
}

/// 把核心设为不可转储并读回（复用现有的 Linux 加固，同时把 `RLIMIT_CORE` 设为 0）。macOS 返回“不支持”。
pub(crate) fn make_core_nondumpable() -> io::Result<()> {
    if !cfg!(any(target_os = "linux", target_os = "android")) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "只有 Linux 需要把核心设为不可转储",
        ));
    }
    let _steps = crate::unix::harden();
    match core_nondumpable() {
        Observed::Value(true) => Ok(()),
        _ => Err(io::Error::other("核心进程未能设为不可转储")),
    }
}

/// 核心自身此刻是否不可转储：读 `PR_GET_DUMPABLE`（现有的加固读回）。非 Linux 读不到。
fn core_nondumpable() -> Observed<bool> {
    match crate::unix::hardening_state().dumpable {
        Some(dumpable) => Observed::Value(!dumpable),
        None => Observed::Unreadable,
    }
}

/// `runtime` 子目录的授权读回。Unix 上没有要读回的授权（Landlock 在 worker 里按路径授读），三项都不适用。
pub(crate) fn runtime_dir_status(_runtime_dir: &Path, _capability_name: &str) -> RuntimeDirStatus {
    RuntimeDirStatus {
        capability_read: Observed::Absent,
        restricted_read: Observed::Absent,
        granted_on_ancestor: Observed::Absent,
    }
}

/// Unix 上没有要授的权限（Landlock 在 worker 里按路径授读）。
pub(crate) fn grant_runtime_dir(_runtime_dir: &Path, _capability_name: &str) -> io::Result<()> {
    Ok(())
}

// ======================================================================
// 其余 Unix（macOS）：不支持
// ======================================================================

#[cfg(not(target_os = "linux"))]
mod unsupported {
    //! macOS 的桩：启动与 worker 一侧的步骤返回“不支持”，探测只给出平台。

    use std::io;
    use std::net::SocketAddr;
    use std::time::Duration;

    use crate::sandbox::confine::{ConfineError, FdList, LockSpec, Locked, NetResult};
    use crate::sandbox::{
        CapabilityProbe, ExitInfo, LaunchError, LaunchSpec, Platform, Readback, WorkerPipes,
    };

    /// 一个由 [`launch`] 启动的 worker。macOS 上启动从不成功，所以这个类型没有值。
    pub(crate) enum Confined {}

    /// [`Confined`] 的跨线程强杀句柄。没有可杀的进程，强杀是空操作。
    #[derive(Clone)]
    pub(crate) struct ConfinedKill;

    impl Confined {
        pub(crate) fn pid(&self) -> u32 {
            match *self {}
        }

        pub(crate) fn take_stdio(&mut self) -> Option<WorkerPipes> {
            match *self {}
        }

        pub(crate) fn readback(&self) -> Readback {
            match *self {}
        }

        pub(crate) fn kill(&self) {
            match *self {}
        }

        pub(crate) fn kill_handle(&self) -> ConfinedKill {
            match *self {}
        }

        pub(crate) fn wait_timeout(&mut self, _timeout: Duration) -> io::Result<Option<ExitInfo>> {
            match *self {}
        }

        pub(crate) fn memory_limit_hit(&self) -> bool {
            match *self {}
        }

        pub(crate) fn cpu_limit_hit(&self) -> bool {
            match *self {}
        }

        pub(crate) fn terminate_and_reap(&mut self) {
            match *self {}
        }
    }

    impl ConfinedKill {
        pub(crate) fn kill(&self) {}
    }

    /// macOS 在 M1 不支持沙箱启动。
    pub(crate) fn launch(_spec: &LaunchSpec<'_>) -> Result<Confined, LaunchError> {
        Err(LaunchError::Unsupported)
    }

    /// 静态探测：macOS 上两部分都是 `None`。
    pub(crate) fn probe() -> CapabilityProbe {
        CapabilityProbe {
            platform: Platform::current(),
            windows: None,
            linux: None,
        }
    }

    pub(crate) fn confine_lock_down(_spec: &LockSpec<'_>) -> Result<Locked, ConfineError> {
        Err(ConfineError::Unsupported)
    }

    pub(crate) fn confine_list_fds() -> Result<FdList, ConfineError> {
        Err(ConfineError::Unsupported)
    }

    pub(crate) fn confine_fd_self_check(_before_lock: &FdList) -> Result<(), ConfineError> {
        Err(ConfineError::Unsupported)
    }

    pub(crate) fn confine_path_self_check(_spec: &LockSpec<'_>) -> Result<(), ConfineError> {
        Err(ConfineError::Unsupported)
    }

    pub(crate) fn confine_net_self_check(
        _target: SocketAddr,
        _timeout: Duration,
    ) -> Result<NetResult, ConfineError> {
        Err(ConfineError::Unsupported)
    }
}

// ======================================================================
// Linux
// ======================================================================

#[cfg(target_os = "linux")]
mod linux {
    //! Linux 专有实现：启动、进程对象、外部读回、能力探测、worker 一侧的 Landlock 与 seccomp、自检。

    use std::ffi::CString;
    use std::fs::{self, File, OpenOptions};
    use std::io;
    use std::mem;
    use std::net::SocketAddr;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::Path;
    use std::ptr;
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
    use std::time::{Duration, Instant};

    use landlock::{
        AccessFs, AccessNet, BitFlags, CompatLevel, Compatible, PathBeneath, PathFd,
        RestrictSelfAttr, Ruleset, RulesetAttr, RulesetCreatedAttr, RulesetStatus, Scope,
    };

    use super::core_nondumpable;
    use crate::sandbox::confine::{ConfineError, FdList, LockSpec, Locked, NetResult, SelfApplied};
    use crate::sandbox::{
        Capability, CapabilityProbe, CorePattern, ExitInfo, LaunchError, LaunchSpec, LinuxProbe,
        LinuxReadback, Observed, Platform, Readback, WorkerPipes, spawn_guard,
    };
    use crate::seccomp_rules::{
        self, AUDIT_ARCH_X86_64, FILTER_LAYERS, FilterParams, FilterSet,
        LANDLOCK_RESTRICT_SELF_TSYNC, LandlockRules, ReadScope, RulesError, SECCOMP_RET_ALLOW,
        SECCOMP_RET_ERRNO, SECCOMP_RET_KILL_PROCESS, SockFilter, ViolationAction,
    };

    // ------------------------------------------------------------------
    // 原始系统调用的小工具
    // ------------------------------------------------------------------

    /// 当前线程的 errno（异步信号安全：只读线程局部变量）。
    fn errno() -> i32 {
        // SAFETY: `__errno_location` 只返回线程局部的 errno 地址，不会失败。
        unsafe { *libc::__errno_location() }
    }

    /// 一次原始系统调用：返回 Ok(非负返回值) 或 Err(errno)。只做系统调用，可在 `fork` 之后的子进程里用。
    unsafe fn raw_syscall(number: libc::c_long, args: &[libc::c_ulong]) -> Result<i64, i32> {
        let mut slots = [0 as libc::c_ulong; 6];
        for (slot, value) in slots.iter_mut().zip(args) {
            *slot = *value;
        }
        // SAFETY: 调用方按该系统调用的约定填好 args（至多 6 个），其余为 0。
        let result = unsafe {
            libc::syscall(
                number, slots[0], slots[1], slots[2], slots[3], slots[4], slots[5],
            )
        };
        if result < 0 { Err(errno()) } else { Ok(result) }
    }

    /// 把一段字节完整写出（EINTR 重试）。只做 `write` 系统调用。
    unsafe fn write_all_raw(fd: RawFd, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            // SAFETY: bytes 指向有效的读缓冲；fd 是本进程的描述符。
            let written =
                unsafe { libc::write(fd, bytes.as_ptr().cast::<libc::c_void>(), bytes.len()) };
            if written < 0 {
                if errno() == libc::EINTR {
                    continue;
                }
                return;
            }
            bytes = &bytes[written as usize..];
        }
    }

    /// 从一个描述符读到结束（EINTR 重试），至多读 `limit` 字节。
    fn read_to_end_raw(fd: RawFd, limit: usize) -> io::Result<Vec<u8>> {
        let mut buffer = [0u8; 64];
        let mut data = Vec::new();
        loop {
            // SAFETY: buffer 是有效的可写数组；fd 在调用期间有效。
            let read =
                unsafe { libc::read(fd, buffer.as_mut_ptr().cast::<libc::c_void>(), buffer.len()) };
            if read < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
            if read == 0 || data.len() >= limit {
                return Ok(data);
            }
            let take = (read as usize).min(limit - data.len());
            data.extend_from_slice(&buffer[..take]);
        }
    }

    /// 建一根两端都带 CLOEXEC 的管道。
    fn pipe_cloexec() -> io::Result<(OwnedFd, OwnedFd)> {
        let mut fds = [0 as RawFd; 2];
        // SAFETY: fds 是有效的可写数组。
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: pipe2 刚把两个新描述符写进 fds，它们此前不被任何对象拥有。
        let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        Ok((read, write))
    }

    /// 当前进程打开着的最大 fd 编号（从 `/proc/self/fd` 读；读不到时按 2 算）。`fork` 之前调用，可以分配。
    fn max_open_fd() -> i32 {
        let mut max = 2;
        if let Ok(entries) = fs::read_dir("/proc/self/fd") {
            for entry in entries.flatten() {
                if let Ok(number) = entry.file_name().to_string_lossy().parse::<i32>() {
                    max = max.max(number);
                }
            }
        }
        max
    }

    /// 读一项 rlimit（`prlimit64(自身, 资源, 新值空, 旧值)`，只读）。
    unsafe fn get_rlimit(resource: libc::c_int) -> Result<libc::rlimit, i32> {
        // SAFETY: rlimit 是没有引用的 C 结构，全零是有效的初始值。
        let mut limit: libc::rlimit = unsafe { mem::zeroed() };
        // SAFETY: 参数按 prlimit64(2) 的约定：pid 0 是自身，新值为空表示只读；limit 是有效的可写结构。
        unsafe {
            raw_syscall(
                libc::SYS_prlimit64,
                &[
                    0,
                    resource as libc::c_ulong,
                    0,
                    &mut limit as *mut libc::rlimit as libc::c_ulong,
                ],
            )
        }?;
        Ok(limit)
    }

    /// 设一项 rlimit（`prlimit64(自身, 资源, 新值, 旧值空)`）。`libc::rlimit` 在 glibc 与 musl 的 64 位目标上都是两个 `u64`，
    /// 与内核的 `struct rlimit64` 同布局。
    unsafe fn set_rlimit(resource: libc::c_int, limit: &libc::rlimit) -> Result<(), i32> {
        // SAFETY: 参数按 prlimit64(2) 的约定；limit 是有效的 rlimit 结构。
        unsafe {
            raw_syscall(
                libc::SYS_prlimit64,
                &[
                    0,
                    resource as libc::c_ulong,
                    limit as *const libc::rlimit as libc::c_ulong,
                    0,
                ],
            )
        }
        .map(|_| ())
    }

    /// fd 软限额（无限或读不到时按 `i32::MAX` 算）。
    fn soft_nofile() -> i32 {
        // SAFETY: 只读查询。
        match unsafe { get_rlimit(libc::RLIMIT_NOFILE as libc::c_int) } {
            Ok(limit) => i32::try_from(limit.rlim_cur).unwrap_or(i32::MAX),
            Err(_) => i32::MAX,
        }
    }

    fn io_error(step: &'static str, error: &io::Error) -> ConfineError {
        ConfineError::Io {
            step,
            os_error: error.raw_os_error(),
        }
    }

    // ------------------------------------------------------------------
    // 启动：exec 之前（规范第 4.5 节）
    // ------------------------------------------------------------------

    /// exec 之前失败时写进 fd 3 的步骤号（固定文字，进诊断；不含路径）。
    const STEP_STDIO: u8 = 1;
    const STEP_CLOSE_FDS: u8 = 2;
    const STEP_SETSID: u8 = 3;
    const STEP_PDEATHSIG: u8 = 4;
    const STEP_PPID_CHECK: u8 = 5;
    const STEP_NO_NEW_PRIVS: u8 = 6;
    const STEP_RLIMIT: u8 = 7;
    const STEP_CHDIR: u8 = 8;
    const STEP_EXECVE: u8 = 9;

    /// fd 数限额（软硬都是它；规范第 4.5 节第 9 步）。
    const NOFILE_LIMIT: u64 = 64;
    /// 数据段限额是否管 mmap 的探测：先把软限额降到这个值，再试一次 [`DATA_PROBE_MAP`] 大小的 mmap。
    const DATA_PROBE_LIMIT: u64 = 1 << 20;
    const DATA_PROBE_MAP: usize = 64 << 20;
    /// Linux 的信号编号上限（实时信号到 64）。
    const MAX_SIGNAL: libc::c_int = 64;
    /// `landlock_create_ruleset` 的版本查询标志（内核 uapi）。
    const LANDLOCK_CREATE_RULESET_VERSION: libc::c_ulong = 1;

    /// `fork` 之前备好的全部数据：子进程里只读，不再分配。
    struct Prepared {
        exe: CString,
        _argv: Vec<CString>,
        argv: Vec<*const libc::c_char>,
        _envp: Vec<CString>,
        envp: Vec<*const libc::c_char>,
        cwd: CString,
        core_pid: libc::pid_t,
        /// 循环关闭的上界：fd 软限额与 `fork` 前最大编号加一的较大者（规范第 4.5 节“fd 关闭的退路”）。
        loop_close_max: i32,
        memory_bytes: u64,
        cpu_secs: u64,
    }

    impl Prepared {
        fn build(spec: &LaunchSpec<'_>) -> Result<Self, LaunchError> {
            let c_string = |bytes: &[u8], reason: &'static str| {
                CString::new(bytes).map_err(|_| LaunchError::InvalidSpec(reason))
            };
            let exe = c_string(spec.exe.as_os_str().as_bytes(), "可执行文件路径含 NUL 字符")?;
            let cwd = c_string(
                spec.runtime_dir.as_os_str().as_bytes(),
                "runtime 目录路径含 NUL 字符",
            )?;
            // argv[0] 用可执行文件路径；后面只有核心给的固定参数（规范第 3.4 节第 3 条）。
            let mut argv = Vec::with_capacity(spec.args.len() + 1);
            argv.push(exe.clone());
            for arg in spec.args {
                argv.push(c_string(arg.as_bytes(), "命令行参数含 NUL")?);
            }
            // 环境块从空白构造：只有核心给出的白名单变量（规范第 3.4 节第 1 条），按给出的次序，不继承核心的任何变量。
            let mut envp = Vec::with_capacity(spec.env.len());
            for (name, value) in spec.env {
                let mut entry = Vec::with_capacity(name.len() + 1 + value.len());
                entry.extend_from_slice(name.as_bytes());
                entry.push(b'=');
                entry.extend_from_slice(value.as_bytes());
                envp.push(c_string(&entry, "环境变量值含 NUL")?);
            }
            let pointers = |strings: &[CString]| -> Vec<*const libc::c_char> {
                strings
                    .iter()
                    .map(|s| s.as_ptr())
                    .chain(std::iter::once(ptr::null()))
                    .collect()
            };
            Ok(Self {
                exe,
                argv: pointers(&argv),
                _argv: argv,
                envp: pointers(&envp),
                _envp: envp,
                cwd,
                // SAFETY: getpid 无参数、不会失败。
                core_pid: unsafe { libc::getpid() },
                loop_close_max: soft_nofile().max(max_open_fd() + 1),
                memory_bytes: spec.memory_bytes,
                cpu_secs: spec.cpu_secs,
            })
        }
    }

    /// 把步骤号翻译成核心可以分类的启动错误（固定文字，不含路径）。
    fn pre_exec_error(step: u8, os_error: Option<i32>) -> LaunchError {
        let confinement = |step: &'static str, missing: Capability| LaunchError::Confinement {
            step,
            missing: vec![missing],
            os_error,
        };
        match step {
            STEP_STDIO => LaunchError::Spawn {
                step: "stdio",
                os_error,
            },
            STEP_CLOSE_FDS => confinement("close_fds", Capability::H),
            STEP_SETSID => confinement("setsid", Capability::H),
            STEP_PDEATHSIG | STEP_PPID_CHECK => confinement("pdeathsig", Capability::K),
            STEP_NO_NEW_PRIVS => confinement("no_new_privs", Capability::P),
            STEP_RLIMIT => confinement("rlimit", Capability::R),
            STEP_CHDIR => LaunchError::Spawn {
                step: "chdir",
                os_error,
            },
            STEP_EXECVE => LaunchError::Spawn {
                step: "execve",
                os_error,
            },
            _ => LaunchError::Spawn {
                step: "pre_exec",
                os_error: None,
            },
        }
    }

    /// 步骤 1：清空信号掩码，把被忽略的信号恢复缺省（被忽略的处置会跨 exec 继承；挂了处理器的会自动恢复缺省）。
    unsafe fn reset_signal_state() {
        // SAFETY: 全零的 sigset_t 是空集；sigprocmask 只改调用线程（fork 之后就是本进程唯一的线程）的掩码。
        let empty: libc::sigset_t = unsafe { mem::zeroed() };
        unsafe { libc::sigprocmask(libc::SIG_SETMASK, &empty, ptr::null_mut()) };
        for signal in 1..=MAX_SIGNAL {
            // SAFETY: current 是有效的可写 sigaction；查询不改任何状态。
            let mut current: libc::sigaction = unsafe { mem::zeroed() };
            if unsafe { libc::sigaction(signal, ptr::null(), &mut current) } != 0 {
                continue;
            }
            if current.sa_sigaction == libc::SIG_IGN {
                // SAFETY: default 的处置是 SIG_DFL、掩码为空；只改这个信号的处置。
                let mut default: libc::sigaction = unsafe { mem::zeroed() };
                default.sa_sigaction = libc::SIG_DFL;
                unsafe { libc::sigaction(signal, &default, ptr::null_mut()) };
            }
        }
    }

    /// 关闭 `first` 及以上的全部 fd。首选 `close_range(first, ~0, 0)`（约 0.001 毫秒）；没有它或它失败时循环关闭到
    /// `loop_max`（不含），上界由 `fork` 前算好，不循环到硬限额（规范第 4.5 节“fd 关闭的退路”）。
    /// `prefer_close_range` 为 false 时强制走循环（测试退路用）。返回是否用的 `close_range`。
    unsafe fn close_fds_from(first: RawFd, loop_max: i32, prefer_close_range: bool) -> bool {
        if prefer_close_range {
            // SAFETY: 参数按 close_range(2) 的约定：first、last 为 u32，flags 为 0。
            let closed = unsafe {
                raw_syscall(
                    libc::SYS_close_range,
                    &[first as libc::c_ulong, u32::MAX as libc::c_ulong, 0],
                )
            };
            if closed.is_ok() {
                return true;
            }
        }
        let mut fd = first;
        while fd < loop_max {
            // SAFETY: close 对无效描述符只返回 EBADF，这里忽略返回值。
            unsafe { libc::close(fd) };
            fd += 1;
        }
        false
    }

    /// 把一项 rlimit 的软硬限额都设成 `value`；现有硬限额低于 `value` 且无权抬高时取现有硬限额（更严，不算失败）。
    unsafe fn set_rlimit_both(resource: libc::c_int, value: u64) -> Result<(), i32> {
        let current = unsafe { get_rlimit(resource)? };
        let value = if current.rlim_max != libc::RLIM_INFINITY && current.rlim_max < value {
            current.rlim_max
        } else {
            value
        };
        let limit = libc::rlimit {
            rlim_cur: value,
            rlim_max: value,
        };
        unsafe { set_rlimit(resource, &limit) }
    }

    /// 这个内核的数据段限额管不管 mmap（规范第 6.3 节、第 4.11 节）：把数据段软限额降到 [`DATA_PROBE_LIMIT`]
    /// （硬限额不动），试一次 [`DATA_PROBE_MAP`] 的可写匿名 mmap。ENOMEM 说明管 mmap（6.8、7.0 实测）；
    /// 成功说明不管（3.10 只管 `brk`），内存限额要改用地址空间限额。只做原始系统调用。
    unsafe fn data_limit_covers_mmap() -> Result<bool, i32> {
        let current = unsafe { get_rlimit(libc::RLIMIT_DATA as libc::c_int)? };
        let probe_limit = if current.rlim_max == libc::RLIM_INFINITY {
            DATA_PROBE_LIMIT
        } else {
            DATA_PROBE_LIMIT.min(current.rlim_max)
        };
        let soft = libc::rlimit {
            rlim_cur: probe_limit,
            rlim_max: current.rlim_max,
        };
        // SAFETY: soft 是有效的 rlimit 结构，硬限额与现状相同，只降软限额。
        unsafe { set_rlimit(libc::RLIMIT_DATA as libc::c_int, &soft)? };
        // SAFETY: 试探用的匿名映射，长度非 0、偏移 0、fd 为 -1。
        let mapped = unsafe {
            libc::mmap(
                ptr::null_mut(),
                DATA_PROBE_MAP,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if mapped == libc::MAP_FAILED {
            return Ok(errno() == libc::ENOMEM);
        }
        // SAFETY: mapped 是刚建成功的映射，长度与建立时相同。
        unsafe { libc::munmap(mapped, DATA_PROBE_MAP) };
        Ok(false)
    }

    /// 规范第 4.5 节第 9 步的 rlimit：内存（数据段；不管 mmap 的内核改用地址空间限额）、CPU（硬限额等于软限额）、
    /// 文件大小 0、核心转储 0（软硬都是 0）、fd 数 64。只做原始系统调用。
    unsafe fn set_rlimits(memory_bytes: u64, cpu_secs: u64) -> Result<(), i32> {
        let memory_resource = if unsafe { data_limit_covers_mmap() }? {
            libc::RLIMIT_DATA
        } else {
            libc::RLIMIT_AS
        };
        unsafe {
            set_rlimit_both(memory_resource as libc::c_int, memory_bytes)?;
            set_rlimit_both(libc::RLIMIT_CPU as libc::c_int, cpu_secs)?;
            set_rlimit_both(libc::RLIMIT_FSIZE as libc::c_int, 0)?;
            set_rlimit_both(libc::RLIMIT_CORE as libc::c_int, 0)?;
            set_rlimit_both(libc::RLIMIT_NOFILE as libc::c_int, NOFILE_LIMIT)?;
        }
        Ok(())
    }

    /// `fork` 之后、`exec` 之前在子进程里执行（规范第 4.5 节的 11 步）。**只做异步信号安全的原始系统调用**：
    /// 不分配内存、不加锁、不碰 Rust 运行时。任何一步失败都把“步骤号 + errno”写进回报管道后立即退出；从不返回。
    ///
    /// 前置条件：`prepared` 与四个描述符在 `fork` 之前备好；调用者就是刚 `fork` 出来的子进程；
    /// 核心的 0、1、2 都已打开（Rust 程序由标准库保证），所以四根管道的编号都不小于 3。
    unsafe fn child_exec(
        prepared: &Prepared,
        stdin_read: RawFd,
        stdout_write: RawFd,
        stderr_write: RawFd,
        report_write: RawFd,
    ) -> ! {
        // 失败回报：[步骤号, errno 低字节, errno 高字节]；另一端在核心手里，读到内容即知道在哪一步失败。
        let report_failure = |fd: RawFd, step: u8, code: i32| -> ! {
            let bytes = [step, (code & 0xff) as u8, ((code >> 8) & 0xff) as u8];
            unsafe { write_all_raw(fd, &bytes) };
            // SAFETY: _exit 只带退出码，不运行任何退出清理（子进程里不能碰父进程的锁与分配器状态）。
            unsafe { libc::_exit(127) }
        };
        // 之后回报管道在 fd 3（原来的编号已被 close_range 关掉）。
        let fail = |step: u8| -> ! { report_failure(3, step, errno()) };

        // 1. 清空信号掩码；核心忽略的信号恢复缺省（Rust 程序缺省忽略 SIGPIPE，被忽略的处置会跨 exec 继承）。
        unsafe { reset_signal_state() };
        // 2. 三根管道放到 0、1、2（dup2 清掉目标上的 CLOEXEC，worker 需要它们跨 exec 存活）。
        // SAFETY: 四个描述符都是本进程的有效描述符。
        if unsafe { libc::dup2(stdin_read, 0) } < 0
            || unsafe { libc::dup2(stdout_write, 1) } < 0
            || unsafe { libc::dup2(stderr_write, 2) } < 0
        {
            report_failure(report_write, STEP_STDIO, errno());
        }
        // 3. 带 CLOEXEC 的错误回报管道挪到 fd 3（exec 成功时自动关闭）；之后一律经 fd 3 回报。
        if report_write != 3 {
            // SAFETY: dup3 把回报管道复制到 3 并带 CLOEXEC；3 若已被占用会先被关闭（子进程里的副本，无妨）。
            if unsafe { libc::dup3(report_write, 3, libc::O_CLOEXEC) } < 0 {
                report_failure(report_write, STEP_STDIO, errno());
            }
        }
        // 4. 关闭 4 以上的全部 fd。
        unsafe { close_fds_from(4, prepared.loop_close_max, true) };
        // 5. setsid：脱离控制终端。fork 出来的子进程不是进程组组长，不会 EPERM。
        // SAFETY: setsid 无参数。
        if unsafe { libc::setsid() } < 0 {
            fail(STEP_SETSID);
        }
        // 6. 父进程死亡信号设为 SIGKILL，随即复查父进程仍是核心（父进程死亡信号会在凭据变化时被内核清除，
        //    本产品不改凭据；它绑定的是调用 launch 的那个线程，见模块说明）。
        // SAFETY: prctl 的变参按 c_ulong 传（unix.rs 的同一约定）。
        if unsafe {
            libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGKILL as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            )
        } != 0
        {
            fail(STEP_PDEATHSIG);
        }
        // SAFETY: getppid 无参数、不会失败。
        if unsafe { libc::getppid() } != prepared.core_pid {
            report_failure(3, STEP_PPID_CHECK, libc::ESRCH);
        }
        // 7. no_new_privs：worker 里施加 seccomp 的前提，也让 exec 的文件能力与 setuid 失效。
        // SAFETY: 同上，变参按 c_ulong 传。
        if unsafe {
            libc::prctl(
                libc::PR_SET_NO_NEW_PRIVS,
                1 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            )
        } != 0
        {
            fail(STEP_NO_NEW_PRIVS);
        }
        // 8. rlimit。
        if let Err(code) = unsafe { set_rlimits(prepared.memory_bytes, prepared.cpu_secs) } {
            report_failure(3, STEP_RLIMIT, code);
        }
        // 9. 切到工作目录（runtime 子目录）。
        // SAFETY: cwd 是以 NUL 结尾的路径字符串。
        if unsafe { libc::chdir(prepared.cwd.as_ptr()) } != 0 {
            fail(STEP_CHDIR);
        }
        // 10. execve：带上规范第 3.4 节的环境块与固定参数。成功则 fd 3 自动关闭、本函数不再返回。
        // SAFETY: exe、argv、envp 都在 fork 前备好，以 NUL 结尾、指针数组以空指针结尾，子进程里原样可读。
        unsafe {
            libc::execve(
                prepared.exe.as_ptr(),
                prepared.argv.as_ptr(),
                prepared.envp.as_ptr(),
            )
        };
        fail(STEP_EXECVE)
    }

    /// 启动一个沙箱 worker（门面已校验通用字段并**持有进程创建锁**，这里不再取它）。macOS 见 [`super::unsupported`]。
    pub(crate) fn launch(spec: &LaunchSpec<'_>) -> Result<Confined, LaunchError> {
        let prepared = Prepared::build(spec)?;
        let spawn_error = |step: &'static str| LaunchError::Spawn {
            step,
            os_error: None,
        };
        let (stdin_read, stdin_write) = pipe_cloexec().map_err(|_| spawn_error("pipe"))?;
        let (stdout_read, stdout_write) = pipe_cloexec().map_err(|_| spawn_error("pipe"))?;
        let (stderr_read, stderr_write) = pipe_cloexec().map_err(|_| spawn_error("pipe"))?;
        // 错误回报管道：子进程 exec 前失败时写“步骤号 + errno”，exec 成功时因 CLOEXEC 关闭、读到结束。
        let (report_read, report_write) = pipe_cloexec().map_err(|_| spawn_error("pipe"))?;

        // SAFETY: fork 在多线程进程里是允许的；子进程从 fork 返回后只执行 child_exec 里的原始系统调用，不返回、
        // 不碰任何锁或分配器（父进程这边持有的进程创建锁在子进程里只是内存里的一个副本）。
        let pid = unsafe { libc::fork() };
        if pid < 0 {
            let code = errno();
            return Err(LaunchError::Spawn {
                step: "fork",
                os_error: Some(code),
            });
        }
        if pid == 0 {
            // SAFETY: 见模块说明与 child_exec 的前置条件。
            unsafe {
                child_exec(
                    &prepared,
                    stdin_read.as_raw_fd(),
                    stdout_write.as_raw_fd(),
                    stderr_write.as_raw_fd(),
                    report_write.as_raw_fd(),
                )
            };
        }
        let Ok(pid) = u32::try_from(pid) else {
            return Err(spawn_error("fork"));
        };

        // 父进程：关掉子进程那一端的管道，再读回报管道到结束。
        drop((stdin_read, stdout_write, stderr_write, report_write));
        let report = read_to_end_raw(report_read.as_raw_fd(), 3);
        drop(report_read);
        let report = match report {
            Ok(report) => report,
            Err(error) => {
                // 读回报管道本身失败：子进程状态未知，强杀并回收，不留僵尸。
                kill_and_reap(pid);
                return Err(LaunchError::Spawn {
                    step: "report",
                    os_error: error.raw_os_error(),
                });
            }
        };
        if !report.is_empty() {
            let step = report[0];
            let os_error = report
                .get(1)
                .zip(report.get(2))
                .map(|(low, high)| i32::from(*low) | (i32::from(*high) << 8));
            // 子进程以 127 退出、把步骤号写了回来；它已经结束，这里只是回收。
            reap_blocking(pid);
            return Err(pre_exec_error(step, os_error));
        }
        Ok(Confined {
            pid,
            shared: Arc::new(Mutex::new(State {
                exit: None,
                killed: false,
                reaped: false,
                cpu_limit_hit: false,
            })),
            pipes: Some(WorkerPipes {
                stdin: File::from(stdin_write),
                stdout: File::from(stdout_read),
                stderr: File::from(stderr_read),
            }),
        })
    }

    /// 阻塞回收到 `pid` 结束（EINTR 重试）。只用于启动失败或探测用的子进程：它已经退出或马上退出。
    fn reap_blocking(pid: u32) {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return;
        };
        let mut status = 0;
        loop {
            // SAFETY: status 是有效的可写变量；pid 是本进程刚 fork 出来的子进程（尚未回收）。
            let result = unsafe { libc::waitpid(pid, &mut status, 0) };
            if result == pid {
                return;
            }
            if result < 0 && errno() != libc::EINTR {
                return;
            }
        }
    }

    /// 强杀并回收刚 fork 出来的子进程（启动路径上的异常退路）。
    fn kill_and_reap(pid: u32) {
        sigkill(pid);
        reap_blocking(pid);
    }

    // ------------------------------------------------------------------
    // 进程对象：等待、强杀、回收、读回
    // ------------------------------------------------------------------

    /// worker 结束后、回收之前共享的状态。
    #[derive(Default)]
    struct State {
        exit: Option<ExitInfo>,
        /// 核心在进程结束之前发出过强杀（kill、KillHandle 或 Drop）。
        killed: bool,
        /// 进程已被回收：之后强杀是空操作（进程号可能已被复用）。
        reaped: bool,
        cpu_limit_hit: bool,
    }

    fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
        state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 一个由 [`launch`] 启动的 worker 进程。不可 `Clone`，可在线程间移动；跨线程强杀用 [`Confined::kill_handle`]。
    /// 进程号在回收之前不会被复用（僵尸占着它），所以回收之前按进程号发 SIGKILL 是安全的；回收之后 `reaped` 置位，
    /// 强杀变成空操作。
    pub(crate) struct Confined {
        pid: u32,
        shared: Arc<Mutex<State>>,
        pipes: Option<WorkerPipes>,
    }

    /// 跨线程的强杀句柄（门面的 `KillHandle`）。
    #[derive(Clone)]
    pub(crate) struct ConfinedKill {
        pid: u32,
        shared: Arc<Mutex<State>>,
    }

    /// 一次非阻塞的 `wait4`：结束时回收并给出（结束情况，是否触发 CPU 限额），没结束给出 `None`。
    fn poll_once(pid: u32, killed: bool) -> io::Result<Option<(ExitInfo, bool)>> {
        let pid_t = libc::pid_t::try_from(pid).map_err(|_| io::Error::other("进程号超出范围"))?;
        let mut status: libc::c_int = 0;
        // SAFETY: rusage 是没有引用的 C 结构，全零是有效的初始值。
        let mut usage: libc::rusage = unsafe { mem::zeroed() };
        loop {
            // SAFETY: status 与 usage 是有效的可写变量；pid 是本进程的子进程。
            let result = unsafe { libc::wait4(pid_t, &mut status, libc::WNOHANG, &mut usage) };
            if result == pid_t {
                let (info, cpu_limit_hit) = exit_info(status, killed, &usage);
                return Ok(Some((info, cpu_limit_hit)));
            }
            if result == 0 {
                return Ok(None);
            }
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
    }

    /// 把 `wait4` 的状态翻译成结束情况，并判定是否触发 CPU 限额（门面的规则：SIGXCPU，或越过硬限额后内核发的 SIGKILL
    /// 且核心没有强杀）。峰值内存取 `ru_maxrss`（Linux 上是 KiB）。
    fn exit_info(status: libc::c_int, killed: bool, usage: &libc::rusage) -> (ExitInfo, bool) {
        let peak_memory = u64::try_from(usage.ru_maxrss)
            .ok()
            .map(|kib| kib.saturating_mul(1024));
        if libc::WIFEXITED(status) {
            return (
                ExitInfo {
                    code: Some(libc::WEXITSTATUS(status)),
                    signal: None,
                    killed_by_core: killed,
                    peak_memory,
                },
                false,
            );
        }
        if libc::WIFSIGNALED(status) {
            let signal = libc::WTERMSIG(status);
            let cpu_limit_hit = signal == libc::SIGXCPU || (signal == libc::SIGKILL && !killed);
            return (
                ExitInfo {
                    code: None,
                    signal: Some(signal),
                    killed_by_core: killed,
                    peak_memory,
                },
                cpu_limit_hit,
            );
        }
        (
            ExitInfo {
                code: None,
                signal: None,
                killed_by_core: killed,
                peak_memory,
            },
            false,
        )
    }

    /// 按进程号发 SIGKILL（调用方已确认进程尚未回收）。
    fn sigkill(pid: u32) {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return;
        };
        // SAFETY: 对一个不是本进程子进程的进程号，kill 只会返回 EPERM 或 ESRCH；这里忽略返回值。
        unsafe {
            libc::kill(pid, libc::SIGKILL);
        }
    }

    /// `/proc/<pid>/status` 里本模块关心的字段（“字段存在才检查”，规范第 4.10 节）。纯解析，测试里可以直接喂文本。
    /// 文件里没有的字段是 [`Observed::Absent`]（3.10 内核没有 `Seccomp_filters`）；整个文件读不到时由调用方给
    /// [`Observed::Unreadable`]。
    #[derive(Debug, PartialEq, Eq)]
    struct StatusFields {
        seccomp_mode: Observed<u8>,
        no_new_privs: Observed<bool>,
        seccomp_filters: Observed<u32>,
        ppid: Observed<u32>,
        threads: Observed<u32>,
    }

    impl StatusFields {
        const ABSENT: Self = Self {
            seccomp_mode: Observed::Absent,
            no_new_privs: Observed::Absent,
            seccomp_filters: Observed::Absent,
            ppid: Observed::Absent,
            threads: Observed::Absent,
        };
    }

    fn parse_status(text: &str) -> StatusFields {
        fn parse<T: std::str::FromStr>(value: &str) -> Observed<T> {
            match value.trim().parse() {
                Ok(parsed) => Observed::Value(parsed),
                Err(_) => Observed::Unreadable,
            }
        }
        let mut fields = StatusFields::ABSENT;
        for line in text.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            // 字段在而值为空：读不到（与字段不存在区分开）。
            match key {
                "Seccomp" => fields.seccomp_mode = parse(value),
                "NoNewPrivs" => match value.trim() {
                    "0" => fields.no_new_privs = Observed::Value(false),
                    "1" => fields.no_new_privs = Observed::Value(true),
                    _ => fields.no_new_privs = Observed::Unreadable,
                },
                "Seccomp_filters" => fields.seccomp_filters = parse(value),
                "PPid" => fields.ppid = parse(value),
                "Threads" => fields.threads = parse(value),
                _ => {}
            }
        }
        fields
    }

    impl Confined {
        pub(crate) fn pid(&self) -> u32 {
            self.pid
        }

        pub(crate) fn take_stdio(&mut self) -> Option<WorkerPipes> {
            self.pipes.take()
        }

        /// 外部读回（规范第 4.10 节）：读 `/proc/<pid>/status`，只读。进程已回收或读不到时各项为 [`Observed::Unreadable`]。
        pub(crate) fn readback(&self) -> Readback {
            let path = format!("/proc/{}/status", self.pid);
            let mut linux = LinuxReadback::default();
            if let Ok(text) = fs::read_to_string(&path) {
                let fields = parse_status(&text);
                linux.seccomp_mode = fields.seccomp_mode;
                linux.no_new_privs = fields.no_new_privs;
                linux.seccomp_filters = fields.seccomp_filters;
                linux.ppid = fields.ppid;
            }
            // 状态文件的属主：不可转储的进程为 0（`/proc/<pid>` 目录本身的属主不变，仍是运行用户）。
            linux.status_owner_uid = fs::metadata(&path)
                .map(|metadata| Observed::Value(metadata.uid()))
                .unwrap_or(Observed::Unreadable);
            Readback {
                windows: None,
                linux: Some(linux),
            }
        }

        /// 强杀：SIGKILL。幂等；进程已回收时为空操作。不等待回收。
        pub(crate) fn kill(&self) {
            let mut state = lock(&self.shared);
            if state.reaped {
                return;
            }
            state.killed = true;
            drop(state);
            sigkill(self.pid);
        }

        pub(crate) fn kill_handle(&self) -> ConfinedKill {
            ConfinedKill {
                pid: self.pid,
                shared: Arc::clone(&self.shared),
            }
        }

        /// 等待进程结束，至多 `timeout`；结束时回收并返回结束情况，之后再调用返回同一个结果；超时返回 `Ok(None)`。
        /// `timeout` 为 0 时只查一次、不阻塞。
        pub(crate) fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<ExitInfo>> {
            let deadline = Instant::now().checked_add(timeout);
            let mut pause = Duration::from_millis(1);
            loop {
                {
                    let state = lock(&self.shared);
                    if state.reaped {
                        return Ok(state.exit);
                    }
                }
                let killed = lock(&self.shared).killed;
                if let Some((info, cpu_limit_hit)) = poll_once(self.pid, killed)? {
                    let mut state = lock(&self.shared);
                    state.exit = Some(info);
                    state.reaped = true;
                    state.cpu_limit_hit = cpu_limit_hit;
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

        /// Linux 的内存超限没有内核通知，恒为 `false`（门面的约定：靠保留退出码与 SIGABRT 签名兜底）。
        pub(crate) fn memory_limit_hit(&self) -> bool {
            false
        }

        pub(crate) fn cpu_limit_hit(&self) -> bool {
            lock(&self.shared).cpu_limit_hit
        }

        /// 强杀并回收（门面的 `Drop` 调它）：幂等，不留僵尸。
        pub(crate) fn terminate_and_reap(&mut self) {
            {
                let mut state = lock(&self.shared);
                if state.reaped {
                    return;
                }
                state.killed = true;
            }
            sigkill(self.pid);
            let Ok(pid) = libc::pid_t::try_from(self.pid) else {
                return;
            };
            let mut status: libc::c_int = 0;
            // SAFETY: rusage 是没有引用的 C 结构，全零是有效的初始值。
            let mut usage: libc::rusage = unsafe { mem::zeroed() };
            loop {
                // SAFETY: status 与 usage 是有效的可写变量；pid 是本进程的子进程。
                let result = unsafe { libc::wait4(pid, &mut status, 0, &mut usage) };
                let mut state = lock(&self.shared);
                if result == pid {
                    let (info, _) = exit_info(status, true, &usage);
                    state.exit = Some(info);
                    state.reaped = true;
                    return;
                }
                if result < 0 && errno() != libc::EINTR {
                    // 不是我们的子进程（ECHILD）或别的错误：进程状态未知，按已回收处理，避免反复等待。
                    state.reaped = true;
                    return;
                }
            }
        }
    }

    impl ConfinedKill {
        /// 同 [`Confined::kill`]：进程回收之后是空操作，不会因进程号复用误杀。
        pub(crate) fn kill(&self) {
            let mut state = lock(&self.shared);
            if state.reaped {
                return;
            }
            state.killed = true;
            drop(state);
            sigkill(self.pid);
        }
    }

    // ------------------------------------------------------------------
    // seccomp 过滤器的安装（worker 的锁死与能力探测共用）
    // ------------------------------------------------------------------

    /// 经典 BPF 的指令码（内核 uapi 的固定值；`libc` 里的类型随平台不同，这里统一成需要的宽度）。seccomp 的返回值用
    /// [`crate::seccomp_rules`] 的公开常量。
    const BPF_LD: u16 = 0x00;
    const BPF_W: u16 = 0x00;
    const BPF_ABS: u16 = 0x20;
    const BPF_JMP: u16 = 0x05;
    const BPF_JEQ: u16 = 0x10;
    const BPF_K: u16 = 0x00;
    const BPF_RET: u16 = 0x06;

    /// 安装一个过滤器的方式（[`install_filter_program`] 的结果）。
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum InstallMode {
        /// 带 `SECCOMP_FILTER_FLAG_TSYNC`（作用于全部线程）。
        Tsync,
        /// 不带标志（内核不认识线程同步；调用方已确认线程数为 1）。
        Plain,
        /// 没有 `seccomp()` 系统调用，经 `prctl(PR_SET_SECCOMP)`。
        Prctl,
    }

    /// 安装一层 seccomp 过滤器（调用方已设 no_new_privs；规范第 4.6 节第 5 步、第 4.7 节）：先带线程同步标志，
    /// 标志不被认识时（或不带标志也能装的旧内核）不带标志再装一次；没有 `seccomp()` 系统调用（ENOSYS）时退到
    /// `prctl(PR_SET_SECCOMP)`。线程同步返回了没同步成功的线程号、或最终都失败时 `Err(errno)`。
    /// 只做原始系统调用、不分配，可在 `fork` 之后的探测子进程里用。A 层不放行 `seccomp` 与 `prctl(PR_SET_SECCOMP)`，
    /// 所以装好之后 worker 自己再装不了。
    unsafe fn install_filter_program(program: &[SockFilter]) -> Result<InstallMode, i32> {
        let Ok(len) = u16::try_from(program.len()) else {
            return Err(libc::EINVAL);
        };
        if program.is_empty() {
            return Err(libc::EINVAL);
        }
        // SAFETY: `SockFilter` 与内核的 `sock_filter` 同布局（repr(C)、8 字节；seccomp_rules 的测试断言）；
        // program 在调用期间有效，内核只读它。
        let fprog = libc::sock_fprog {
            len,
            filter: program.as_ptr() as *mut libc::sock_filter,
        };
        let pointer = &fprog as *const libc::sock_fprog as libc::c_ulong;
        // SAFETY: 参数按 seccomp(2) 的约定：op、flags、指向 sock_fprog 的指针。
        match unsafe {
            raw_syscall(
                libc::SYS_seccomp,
                &[
                    libc::SECCOMP_SET_MODE_FILTER as libc::c_ulong,
                    libc::SECCOMP_FILTER_FLAG_TSYNC as libc::c_ulong,
                    pointer,
                ],
            )
        } {
            Ok(0) => return Ok(InstallMode::Tsync),
            // 返回正数：有线程没同步成功（调用方已确认线程数为 1，这里不应发生）。
            Ok(_) => return Err(libc::EINVAL),
            Err(libc::ENOSYS) => {
                // SAFETY: prctl 的变参按 c_ulong 传（unix.rs 的同一约定）；fprog 有效。
                let result = unsafe {
                    libc::prctl(
                        libc::PR_SET_SECCOMP,
                        libc::SECCOMP_MODE_FILTER as libc::c_ulong,
                        pointer,
                        0 as libc::c_ulong,
                        0 as libc::c_ulong,
                    )
                };
                return if result == 0 {
                    Ok(InstallMode::Prctl)
                } else {
                    Err(errno())
                };
            }
            Err(_) => {}
        }
        // SAFETY: 同上，不带标志。
        match unsafe {
            raw_syscall(
                libc::SYS_seccomp,
                &[libc::SECCOMP_SET_MODE_FILTER as libc::c_ulong, 0, pointer],
            )
        } {
            Ok(0) => Ok(InstallMode::Plain),
            Ok(_) => Err(libc::EINVAL),
            Err(code) => Err(code),
        }
    }

    /// “终止进程”动作是否可用（`SECCOMP_GET_ACTION_AVAIL`；查询本身不可用时按 `false`，规范第 4.7.2 节）。
    fn kill_process_available() -> bool {
        let mut action: libc::c_uint = SECCOMP_RET_KILL_PROCESS;
        // SAFETY: 纯查询：第三个参数指向要查询的动作；不改任何状态。
        unsafe {
            raw_syscall(
                libc::SYS_seccomp,
                &[
                    libc::SECCOMP_GET_ACTION_AVAIL as libc::c_ulong,
                    0,
                    &mut action as *mut libc::c_uint as libc::c_ulong,
                ],
            )
        }
        .is_ok()
    }

    /// `pidfd_open` 是否可用（只记录；规范第 4.11 节）。
    fn pidfd_available() -> bool {
        // SAFETY: getpid 无参数、不会失败。
        let pid = unsafe { libc::getpid() } as libc::c_ulong;
        // SAFETY: 对自身进程号打开 pidfd（只读查询，不改任何状态），成功后立刻关闭。
        let opened = unsafe { raw_syscall(libc::SYS_pidfd_open, &[pid, 0]) };
        match opened {
            Ok(fd) => {
                // SAFETY: fd 是刚打开的 pidfd。
                unsafe { libc::close(fd as RawFd) };
                true
            }
            Err(_) => false,
        }
    }

    /// Landlock ABI（`landlock_create_ruleset(NULL, 0, LANDLOCK_CREATE_RULESET_VERSION)`）；0 表示没有 Landlock。
    fn landlock_abi() -> u8 {
        // SAFETY: 纯查询：attr 为空、带版本标志，内核只返回 ABI 版本号。
        let version = unsafe {
            raw_syscall(
                libc::SYS_landlock_create_ruleset,
                &[0, 0, LANDLOCK_CREATE_RULESET_VERSION],
            )
        };
        version.unwrap_or(0).clamp(0, 255) as u8
    }

    // ------------------------------------------------------------------
    // 静态能力探测（规范第 4.11 节）
    // ------------------------------------------------------------------

    /// 探测子进程经 fd 3 回报的定长记录，每项 1 是、0 否、[`PROBE_UNTESTED`] 没测出来。
    #[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
    struct ProbeReport {
        close_range: u8,
        data_covers_mmap: u8,
        seccomp: u8,
        seccomp_tsync: u8,
        filter_effective: u8,
    }

    const PROBE_UNTESTED: u8 = 2;
    /// 探测用的最小过滤器：只拒绝 `uname`（系统调用号 63），其余放行；自带架构检查（不是 x86_64 的调用约定返回 EPERM）。
    static PROBE_FILTER: [SockFilter; 7] = [
        // A = arch（seccomp_data 的第 4 个字节起）
        SockFilter {
            code: BPF_LD | BPF_W | BPF_ABS,
            jt: 0,
            jf: 0,
            k: 4,
        },
        // arch == x86_64 → 跳过下一句
        SockFilter {
            code: BPF_JMP | BPF_JEQ | BPF_K,
            jt: 1,
            jf: 0,
            k: AUDIT_ARCH_X86_64,
        },
        SockFilter {
            code: BPF_RET | BPF_K,
            jt: 0,
            jf: 0,
            k: SECCOMP_RET_ERRNO | libc::EPERM as u32,
        },
        // A = 系统调用号
        SockFilter {
            code: BPF_LD | BPF_W | BPF_ABS,
            jt: 0,
            jf: 0,
            k: 0,
        },
        // 不是 uname → 跳过下一句
        SockFilter {
            code: BPF_JMP | BPF_JEQ | BPF_K,
            jt: 0,
            jf: 1,
            k: 63,
        },
        SockFilter {
            code: BPF_RET | BPF_K,
            jt: 0,
            jf: 0,
            k: SECCOMP_RET_ERRNO | libc::EPERM as u32,
        },
        SockFilter {
            code: BPF_RET | BPF_K,
            jt: 0,
            jf: 0,
            k: SECCOMP_RET_ALLOW,
        },
    ];

    /// 探测子进程（规范第 4.11 节）：在短命的子进程里实测 `close_range`、数据段限额是否管 mmap、seccomp 带线程同步安装。
    /// 只做原始系统调用，结果经 fd 3 回报，从不返回。
    unsafe fn probe_child(report_write: RawFd) -> ! {
        // 回报管道挪到 fd 3（CLOEXEC），再试 close_range(4, ~0, 0)：关掉的是这个子进程的副本，对核心无影响。
        if report_write != 3 {
            // SAFETY: 见 child_exec 的同一步。
            unsafe { libc::dup3(report_write, 3, libc::O_CLOEXEC) };
        }
        // SAFETY: 参数按 close_range(2) 的约定。
        let close_range =
            unsafe { raw_syscall(libc::SYS_close_range, &[4, u32::MAX as libc::c_ulong, 0]) }
                .is_ok() as u8;
        let data_covers_mmap = match unsafe { data_limit_covers_mmap() } {
            Ok(covers) => covers as u8,
            Err(_) => PROBE_UNTESTED,
        };
        // SAFETY: 变参按 c_ulong 传。
        unsafe {
            libc::prctl(
                libc::PR_SET_NO_NEW_PRIVS,
                1 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            )
        };
        let (seccomp, seccomp_tsync) = match unsafe { install_filter_program(&PROBE_FILTER) } {
            Ok(InstallMode::Tsync) => (1, 1),
            Ok(_) => (1, 0),
            Err(_) => (0, 0),
        };
        // 过滤器真的在起作用：uname 必须被拒绝并返回 EPERM。
        // SAFETY: utsname 是没有引用的 C 结构，全零是有效的初始值。
        let mut utsname: libc::utsname = unsafe { mem::zeroed() };
        // SAFETY: utsname 是有效的可写结构。
        let refused = unsafe { libc::uname(&mut utsname) } == -1 && errno() == libc::EPERM;
        let report = [
            close_range,
            data_covers_mmap,
            seccomp,
            seccomp_tsync,
            refused as u8,
        ];
        unsafe { write_all_raw(3, &report) };
        // SAFETY: _exit 只带退出码，不运行任何退出清理。
        unsafe { libc::_exit(0) }
    }

    /// 起一个探测子进程并取回记录；起不来、子进程异常退出或记录不完整时 `None`（各项按读不到处理）。
    /// 创建前后取进程创建锁（门面的约定）。
    fn run_probe_child() -> Option<ProbeReport> {
        let _guard = spawn_guard();
        let (report_read, report_write) = pipe_cloexec().ok()?;
        // SAFETY: 子进程从 fork 返回后只执行 probe_child 里的原始系统调用并以 _exit 结束，不返回。
        let pid = unsafe { libc::fork() };
        if pid < 0 {
            return None;
        }
        if pid == 0 {
            // SAFETY: 见 probe_child 的说明。
            unsafe { probe_child(report_write.as_raw_fd()) };
        }
        drop(report_write);
        let bytes = read_to_end_raw(report_read.as_raw_fd(), 16);
        drop(report_read);
        // 无论读到了什么，子进程都要回收（读到结束说明它已经退出或马上退出）。
        reap_blocking(pid as u32);
        let values: [u8; 5] = bytes.ok()?.get(..5)?.try_into().ok()?;
        Some(ProbeReport {
            close_range: values[0],
            data_covers_mmap: values[1],
            seccomp: if values[4] == 1 { values[2] } else { 0 },
            seccomp_tsync: if values[4] == 1 { values[3] } else { 0 },
            filter_effective: values[4],
        })
    }

    fn read_trimmed(path: &str) -> Result<Option<String>, ()> {
        match fs::read_to_string(path) {
            Ok(text) => Ok(Some(text.trim().to_string()).filter(|text| !text.is_empty())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(()),
        }
    }

    fn read_number<T: std::str::FromStr>(path: &str, absent_when_missing: bool) -> Observed<T> {
        match read_trimmed(path) {
            Ok(Some(text)) => match text.parse() {
                Ok(value) => Observed::Value(value),
                Err(_) => Observed::Unreadable,
            },
            Ok(None) if absent_when_missing => Observed::Absent,
            Ok(None) => Observed::Unreadable,
            Err(()) => Observed::Unreadable,
        }
    }

    fn map_observed<T, U>(observed: Observed<T>, map: impl FnOnce(T) -> U) -> Observed<U> {
        match observed {
            Observed::Value(value) => Observed::Value(map(value)),
            Observed::Absent => Observed::Absent,
            Observed::Unreadable => Observed::Unreadable,
        }
    }

    /// core_pattern 的类型：以 `|` 开头是管道式（apport、systemd-coredump），否则文件式。只报告。
    fn read_core_pattern() -> Observed<CorePattern> {
        read_trimmed("/proc/sys/kernel/core_pattern").map_or(Observed::Unreadable, |pattern| {
            let pattern = pattern.unwrap_or_default();
            Observed::Value(if pattern.starts_with('|') {
                CorePattern::Pipe
            } else {
                CorePattern::File
            })
        })
    }

    /// `net.ipv4.ping_group_range`：两个整数（起、止）。只报告。
    fn read_ping_group_range() -> Observed<(u32, u32)> {
        let Ok(Some(text)) = read_trimmed("/proc/sys/net/ipv4/ping_group_range") else {
            return Observed::Unreadable;
        };
        let mut numbers = text.split_whitespace().map(str::parse::<u32>);
        match (numbers.next(), numbers.next()) {
            (Some(Ok(low)), Some(Ok(high))) => Observed::Value((low, high)),
            _ => Observed::Unreadable,
        }
    }

    /// cgroup 内存限额是否可用（只记录的加固项 `cgroup`）：v2 看根控制器的列表里有 `memory`，v1 看 `memory` 子系统是否存在。
    fn cgroup_memory() -> Observed<bool> {
        match read_trimmed("/sys/fs/cgroup/cgroup.controllers") {
            Ok(Some(controllers)) => Observed::Value(
                controllers
                    .split_whitespace()
                    .any(|controller| controller == "memory"),
            ),
            Ok(None) => Observed::Absent,
            Err(()) => {
                Observed::Value(Path::new("/sys/fs/cgroup/memory/memory.limit_in_bytes").exists())
            }
        }
    }

    /// 静态能力探测（规范第 4.11 节）：只读，不写任何文件，不 panic。必备项读不到按读不到给，由核心当作拿不到。
    pub(crate) fn probe() -> CapabilityProbe {
        CapabilityProbe {
            platform: Platform::current(),
            windows: None,
            linux: (Platform::current() == Platform::Linux).then(linux_probe),
        }
    }

    fn linux_probe() -> LinuxProbe {
        let report = run_probe_child();
        let yes_no = |value: Option<u8>| match value {
            Some(bit) => Observed::Value(bit == 1),
            None => Observed::Unreadable,
        };
        let abi = landlock_abi();
        let status = fs::read_to_string("/proc/self/status").ok();
        let has_field = |key: &str| {
            status
                .as_ref()
                .map(|text| Observed::Value(text.lines().any(|line| line.starts_with(key))))
                .unwrap_or(Observed::Unreadable)
        };
        LinuxProbe {
            seccomp: yes_no(report.as_ref().map(|report| report.seccomp)),
            seccomp_tsync: yes_no(report.as_ref().map(|report| report.seccomp_tsync)),
            seccomp_kill_process: Observed::Value(kill_process_available()),
            landlock_abi: Observed::Value(abi),
            landlock_all_threads: Observed::Value(abi >= 8),
            landlock_net: Observed::Value(abi >= 4),
            landlock_scope: Observed::Value(abi >= 6),
            data_rlimit_covers_mmap: match report.as_ref().map(|report| report.data_covers_mmap) {
                Some(PROBE_UNTESTED) | None => Observed::Unreadable,
                Some(bit) => Observed::Value(bit == 1),
            },
            close_range: yes_no(report.as_ref().map(|report| report.close_range)),
            pidfd: Observed::Value(pidfd_available()),
            status_no_new_privs_field: has_field("NoNewPrivs:"),
            status_seccomp_filters_field: has_field("Seccomp_filters:"),
            core_nondumpable: core_nondumpable(),
            suid_dumpable: read_number("/proc/sys/fs/suid_dumpable", false),
            core_pattern: read_core_pattern(),
            cgroup_memory: cgroup_memory(),
            ping_group_range: read_ping_group_range(),
            io_uring_disabled: read_number("/proc/sys/kernel/io_uring_disabled", true),
            tcp_fastopen: read_number("/proc/sys/net/ipv4/tcp_fastopen", false),
            mptcp_enabled: map_observed(
                read_number::<u32>("/proc/sys/net/mptcp/enabled", true),
                |value| value != 0,
            ),
        }
    }

    // ------------------------------------------------------------------
    // worker 一侧：hello 之前（规范第 4.6 节）
    // ------------------------------------------------------------------

    /// 三层过滤器各自安装失败时的步骤名（按 C、B、A 次序）。
    const LAYER_STEPS: [&str; 3] = ["layer_clone3", "layer_deny", "layer_allow"];
    /// 路径自检在 `runtime` 子目录里试着以写方式建立的文件名（建成了就失败并立即删掉）。
    const SELF_CHECK_PROBE_NAME: &str = ".clairmap-selfcheck-write";

    /// 读 `/proc/self/status` 里本模块关心的字段（锁死之前读：之后 `/proc` 不可读）。
    fn read_self_status() -> Result<StatusFields, ConfineError> {
        let text = fs::read_to_string("/proc/self/status")
            .map_err(|error| io_error("self_status", &error))?;
        Ok(parse_status(&text))
    }

    fn thread_count() -> Result<u32, ConfineError> {
        match read_self_status()?.threads {
            Observed::Value(threads) => Ok(threads),
            _ => Err(ConfineError::Io {
                step: "threads",
                os_error: None,
            }),
        }
    }

    /// 当前进程是否不可转储（`PR_GET_DUMPABLE` 为 0）。
    fn is_nondumpable() -> bool {
        // SAFETY: PR_GET_DUMPABLE 只读，不使用后续参数；变参按 c_ulong 传（unix.rs 的同一约定）。
        unsafe {
            libc::prctl(
                libc::PR_GET_DUMPABLE,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            ) == 0
        }
    }

    /// 错误链里第一个 `io::Error` 的系统错误码（`landlock` crate 的错误用它包着系统调用失败）。
    fn chained_os_error(mut error: &(dyn std::error::Error + 'static)) -> Option<i32> {
        loop {
            if let Some(io_error) = error.downcast_ref::<io::Error>() {
                return io_error.raw_os_error();
            }
            error = error.source()?;
        }
    }

    fn landlock_error(
        step: &'static str,
        error: &(dyn std::error::Error + 'static),
    ) -> ConfineError {
        ConfineError::Landlock {
            step,
            os_error: chained_os_error(error),
        }
    }

    /// 按硬性要求施加 Landlock（规范第 4.6 节第 4 步）。规则集是 L2 生成的纯数据（位与内核 uapi 一致），这里转换成
    /// `landlock` crate 的类型：请求的访问权内核有任何一项不支持就失败，不用尽力兼容模式。ABI 8 起（规则集带
    /// “作用于全部线程”标志）另加 `all_threads`，同样按硬性要求。可以分配内存（此时还没锁死）。
    fn apply_landlock(rules: &LandlockRules) -> Result<(), ConfineError> {
        let invalid = |step: &'static str| ConfineError::Landlock {
            step,
            os_error: None,
        };
        let fs_access = BitFlags::<AccessFs>::from_bits(rules.handled_fs)
            .ok()
            .filter(|bits| !bits.is_empty())
            .ok_or_else(|| invalid("handled_fs"))?;
        let mut ruleset = Ruleset::default()
            .set_compatibility(CompatLevel::HardRequirement)
            .handle_access(fs_access)
            .map_err(|error| landlock_error("handle_access_fs", &error))?;
        if rules.handled_net != 0 {
            let net_access = BitFlags::<AccessNet>::from_bits(rules.handled_net)
                .ok()
                .ok_or_else(|| invalid("handled_net"))?;
            ruleset = ruleset
                .handle_access(net_access)
                .map_err(|error| landlock_error("handle_access_net", &error))?;
        }
        if rules.scoped != 0 {
            let scope = BitFlags::<Scope>::from_bits(rules.scoped)
                .ok()
                .ok_or_else(|| invalid("scoped"))?;
            ruleset = ruleset
                .scope(scope)
                .map_err(|error| landlock_error("scope", &error))?;
        }
        let mut created = ruleset
            .create()
            .map_err(|error| landlock_error("create_ruleset", &error))?;
        for rule in &rules.paths {
            let access = BitFlags::<AccessFs>::from_bits(rule.access)
                .ok()
                .ok_or_else(|| invalid("path_rule"))?;
            let path_fd =
                PathFd::new(&rule.path).map_err(|error| landlock_error("open_path", &error))?;
            created = created
                .add_rule(PathBeneath::new(path_fd, access))
                .map_err(|error| landlock_error("add_rule", &error))?;
        }
        if rules.restrict_flags & LANDLOCK_RESTRICT_SELF_TSYNC != 0 {
            created = created
                .all_threads(true)
                .map_err(|error| landlock_error("all_threads", &error))?;
        }
        let status = created
            .restrict_self()
            .map_err(|error| landlock_error("restrict_self", &error))?;
        if status.ruleset != RulesetStatus::FullyEnforced {
            return Err(ConfineError::Landlock {
                step: "not_enforced",
                os_error: None,
            });
        }
        Ok(())
    }

    /// 没有“终止进程”动作时的 SIGSYS 守卫（规范第 4.7.2 节）：陷入（`SECCOMP_RET_TRAP`）要能终止整个进程，SIGSYS 的处置
    /// 必须是缺省、且不在屏蔽字里。这里把处置复位缺省、解除屏蔽，再读回确认；之后 A 层不许再为 SIGSYS 装处理器（L2）。
    fn sigsys_guard() -> Result<(), ConfineError> {
        let failed = |step: &'static str| ConfineError::Seccomp {
            step,
            os_error: Some(errno()),
        };
        // SAFETY: 结构体都在栈上有效；sigaction 与 sigprocmask 只改本线程（此时线程数为 1）的信号处置与掩码。
        unsafe {
            let mut current: libc::sigaction = mem::zeroed();
            if libc::sigaction(libc::SIGSYS, ptr::null(), &mut current) != 0 {
                return Err(failed("sigsys_handler"));
            }
            if current.sa_sigaction != libc::SIG_DFL {
                let mut default: libc::sigaction = mem::zeroed();
                default.sa_sigaction = libc::SIG_DFL;
                if libc::sigaction(libc::SIGSYS, &default, ptr::null_mut()) != 0 {
                    return Err(failed("sigsys_handler"));
                }
            }
            let mut mask: libc::sigset_t = mem::zeroed();
            libc::sigemptyset(&mut mask);
            libc::sigaddset(&mut mask, libc::SIGSYS);
            if libc::sigprocmask(libc::SIG_UNBLOCK, &mask, ptr::null_mut()) != 0 {
                return Err(failed("sigsys_mask"));
            }
            let mut after: libc::sigaction = mem::zeroed();
            libc::sigaction(libc::SIGSYS, ptr::null(), &mut after);
            let mut current_mask: libc::sigset_t = mem::zeroed();
            libc::sigprocmask(libc::SIG_SETMASK, ptr::null(), &mut current_mask);
            if after.sa_sigaction != libc::SIG_DFL
                || libc::sigismember(&current_mask, libc::SIGSYS) == 1
            {
                return Err(ConfineError::Seccomp {
                    step: "sigsys_guard",
                    os_error: None,
                });
            }
        }
        Ok(())
    }

    /// 按规范第 4.6 节第 5、6 步安装三层过滤器（C、B、A 次序）。陷入方式先做 SIGSYS 守卫。
    fn install_filter_set(set: &FilterSet, action: ViolationAction) -> Result<(), ConfineError> {
        if action == ViolationAction::Trap {
            sigsys_guard()?;
        }
        let layers = set.in_install_order();
        if layers.iter().any(|layer| layer.is_empty()) {
            return Err(ConfineError::Seccomp {
                step: "empty_layer",
                os_error: None,
            });
        }
        for (program, step) in layers.iter().zip(LAYER_STEPS) {
            // SAFETY: 线程数已确认为 1（confine_lock_down 的第 3 步）；program 在调用期间有效；no_new_privs 已由核心在 exec 前设好。
            unsafe { install_filter_program(program) }.map_err(|code| ConfineError::Seccomp {
                step,
                os_error: Some(code),
            })?;
        }
        Ok(())
    }

    fn rules_to_confine(error: RulesError) -> ConfineError {
        match error {
            RulesError::Unsupported => ConfineError::Unsupported,
            _ => ConfineError::Seccomp {
                step: "rules",
                os_error: None,
            },
        }
    }

    fn landlock_rules_to_confine(error: RulesError) -> ConfineError {
        match error {
            RulesError::Unsupported => ConfineError::Unsupported,
            _ => ConfineError::Landlock {
                step: "rules",
                os_error: None,
            },
        }
    }

    /// 锁死时按本机能力选定的三项（违规动作、B 层范围、是否施加 Landlock）；测试支撑用显式的值覆盖。
    #[derive(Debug, Clone, Copy, Default)]
    struct LockChoices {
        action: Option<ViolationAction>,
        scope: Option<ReadScope>,
        landlock: Option<bool>,
    }

    /// 锁死（规范第 4.6 节第 3–6 步）：先查线程数为 1；Landlock（硬性要求模式；可锁死的种类在没有 Landlock 时以 L1 继续，
    /// 不可锁死的种类以 L2 的 B 层继续、由核心按 `hello` 判 L0）；再选定违规动作（有“终止进程”就用它，没有就陷入加
    /// SIGSYS 守卫），按 C、B、A 次序带线程同步安装三层过滤器。
    pub(crate) fn confine_lock_down(spec: &LockSpec<'_>) -> Result<Locked, ConfineError> {
        lock_down_with(spec, &LockChoices::default())
    }

    /// 同 [`confine_lock_down`]，三项选择可以被覆盖（测试支撑在真内核上分别验证两种违规动作与两种读范围）；
    /// 安装路径与生产完全相同。
    fn lock_down_with(spec: &LockSpec<'_>, choices: &LockChoices) -> Result<Locked, ConfineError> {
        // 3. 线程数必须为 1：Landlock 在 ABI 8 以下只作用于调用线程；seccomp 没有线程同步时也只作用于调用线程。
        let threads = thread_count()?;
        if threads != 1 {
            return Err(ConfineError::MultiThreaded { threads });
        }
        // 4. Landlock。规则集按探测到的 ABI 生成；高于规则表知道的最高版本时按最高已知版本施加，`rules.abi` 是实际
        //    施加的版本，`hello` 报告它。
        let abi = landlock_abi();
        let with_landlock = choices.landlock.unwrap_or(abi != 0);
        let (landlock_applied, handled_net, scoped, applied_abi) = if with_landlock {
            if abi == 0 {
                return Err(ConfineError::Landlock {
                    step: "abi",
                    os_error: None,
                });
            }
            let rules = seccomp_rules::landlock_rules(abi, spec.runtime_dir, spec.read_files)
                .map_err(landlock_rules_to_confine)?;
            apply_landlock(&rules)?;
            (true, rules.handled_net, rules.scoped, rules.abi)
        } else {
            (false, 0, 0, 0)
        };
        let scope = choices
            .scope
            .unwrap_or(if landlock_applied || !spec.lockable {
                ReadScope::Landlock
            } else {
                ReadScope::LockOnly
            });
        // 5–6. 违规动作与三层过滤器。
        let action = choices.action.unwrap_or(if kill_process_available() {
            ViolationAction::KillProcess
        } else {
            ViolationAction::Trap
        });
        let filters = seccomp_rules::build_filters(&FilterParams { action, scope })
            .map_err(rules_to_confine)?;
        install_filter_set(&filters, action)?;
        // `hello` 要报告的内容：已自施加的措施在锁死时读回本进程状态得出。
        let mut self_applied = Vec::new();
        if is_nondumpable() {
            self_applied.push(SelfApplied::NoDump);
        }
        if landlock_applied {
            self_applied.push(SelfApplied::Landlock);
            if handled_net != 0 && applied_abi >= 4 {
                self_applied.push(SelfApplied::LandlockNet);
            }
            if scoped != 0 && applied_abi >= 6 {
                self_applied.push(SelfApplied::LandlockScope);
            }
        }
        self_applied.push(SelfApplied::Seccomp);
        Ok(Locked {
            landlock_abi: applied_abi,
            self_applied,
            filter_layers: FILTER_LAYERS,
            violation_action: Some(action),
            read_scope: Some(scope),
        })
    }

    /// 锁死之前从 `/proc/self/fd` 列出当前全部 fd 编号（升序），留给 [`confine_fd_self_check`]。读目录时用的那个描述符
    /// 不在表里：读完后它已关闭，再用 `fcntl` 复查一次就把它排除。
    pub(crate) fn confine_list_fds() -> Result<FdList, ConfineError> {
        let entries = fs::read_dir("/proc/self/fd").map_err(|error| io_error("self_fd", &error))?;
        let mut fds = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| io_error("self_fd", &error))?;
            if let Ok(fd) = entry.file_name().to_string_lossy().parse::<i32>() {
                fds.push(fd);
            }
        }
        fds.sort_unstable();
        fds.dedup();
        // SAFETY: fcntl(F_GETFD) 对任意整数只返回 EBADF，不改任何状态。
        fds.retain(|&fd| unsafe { libc::fcntl(fd, libc::F_GETFD) } >= 0);
        Ok(FdList { fds })
    }

    /// `fstat` 的原始系统调用：x86_64 上直接调 `fstat`（系统调用号 5），不经 C 库——glibc 的 `fstat` 走
    /// `newfstatat(fd, "", AT_EMPTY_PATH)`，而那种形式在 B 层被拒绝（规范第 4.7.5 节）。
    unsafe fn fstat_raw(fd: RawFd, stat: *mut libc::stat) -> libc::c_int {
        #[cfg(target_arch = "x86_64")]
        {
            // SAFETY: 调用方保证 stat 是有效的可写结构。
            match unsafe {
                raw_syscall(
                    libc::SYS_fstat,
                    &[fd as libc::c_ulong, stat as libc::c_ulong],
                )
            } {
                Ok(_) => 0,
                Err(code) => {
                    // SAFETY: 只写线程局部的 errno，让调用方按 C 库的约定读到它。
                    unsafe { *libc::__errno_location() = code };
                    -1
                }
            }
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            // SAFETY: 调用方保证 stat 是有效的可写结构、fd 有效。
            unsafe { libc::fstat(fd, stat) }
        }
    }

    /// fd 自检（规范第 4.6 节第 7 步）：对 `before_lock` 的每个编号逐个 `fcntl` 与 `fstat` 复查；除 0、1、2 外只允许
    /// 只读打开的普通文件（已关闭的编号不算失败），否则 [`ConfineError::FdLeak`]。按锁死前列出的编号查，不受 fd 数限额影响。
    pub(crate) fn confine_fd_self_check(before_lock: &FdList) -> Result<(), ConfineError> {
        for &fd in &before_lock.fds {
            if (0..=2).contains(&fd) {
                continue;
            }
            // SAFETY: fcntl(F_GETFD) 对任意整数只返回 EBADF。
            if unsafe { libc::fcntl(fd, libc::F_GETFD) } < 0 {
                let code = errno();
                if code == libc::EBADF {
                    continue;
                }
                return Err(ConfineError::Io {
                    step: "fcntl",
                    os_error: Some(code),
                });
            }
            // SAFETY: stat 是没有引用的 C 结构，全零是有效的初始值。
            let mut stat: libc::stat = unsafe { mem::zeroed() };
            // SAFETY: fd 刚确认仍打开；stat 是有效的可写结构。
            if unsafe { fstat_raw(fd, &mut stat) } != 0 {
                return Err(ConfineError::Io {
                    step: "fstat",
                    os_error: Some(errno()),
                });
            }
            if stat.st_mode & libc::S_IFMT != libc::S_IFREG {
                return Err(ConfineError::FdLeak { fd });
            }
            // SAFETY: 同 fcntl(F_GETFD)；O_PATH 的描述符在这里得到 EBADF——它不是“只读打开的普通文件”，算泄露。
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            if flags < 0 || flags & libc::O_ACCMODE != libc::O_RDONLY {
                return Err(ConfineError::FdLeak { fd });
            }
        }
        Ok(())
    }

    /// 路径自检（规范第 4.6 节第 7 步）。固定路径由本文件选定：白名单外打开根目录与 `/etc/passwd` 必须失败；白名单内
    /// 以写方式打开 `/dev/null`、在 `runtime` 子目录里新建一个固定名字的文件必须失败（建成了立即删掉并报失败）。
    pub(crate) fn confine_path_self_check(spec: &LockSpec<'_>) -> Result<(), ConfineError> {
        let failed = |step: &'static str| ConfineError::PathCheck { step };
        if OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_DIRECTORY)
            .open("/")
            .is_ok()
        {
            return Err(failed("outside"));
        }
        if OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_CLOEXEC)
            .open("/etc/passwd")
            .is_ok()
        {
            return Err(failed("outside"));
        }
        if OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open("/dev/null")
            .is_ok()
        {
            return Err(failed("write_dev"));
        }
        let probe = spec.runtime_dir.join(SELF_CHECK_PROBE_NAME);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_CLOEXEC)
            .open(&probe)
        {
            Ok(file) => {
                drop(file);
                let _ = fs::remove_file(&probe);
                Err(failed("write_runtime"))
            }
            Err(_) => Ok(()),
        }
    }

    /// 网络自检（X2）：`socket(AF_INET, SOCK_STREAM)` 与 `socket(AF_UNIX, SOCK_STREAM)` 都必须返回 EACCES（B 层）；
    /// 成功或别的错误码都是 [`ConfineError::NetCheckFailed`]。`target`、`timeout` 不用（Windows 一侧才连固定地址）。
    pub(crate) fn confine_net_self_check(
        _target: SocketAddr,
        _timeout: Duration,
    ) -> Result<NetResult, ConfineError> {
        for family in [libc::AF_INET, libc::AF_UNIX] {
            // SAFETY: socket 只按参数建一个描述符或返回错误。
            let fd = unsafe { libc::socket(family, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
            if fd >= 0 {
                // SAFETY: fd 是刚建成的套接字。
                unsafe { libc::close(fd) };
                return Err(ConfineError::NetCheckFailed { os_error: None });
            }
            let code = errno();
            if code != libc::EACCES {
                return Err(ConfineError::NetCheckFailed {
                    os_error: Some(code),
                });
            }
        }
        Ok(NetResult::SocketDenied)
    }

    // ------------------------------------------------------------------
    // 单元测试：安装路径、SIGSYS 守卫、Landlock 施加、各条退路与原始系统调用序列
    // ------------------------------------------------------------------

    // ------------------------------------------------------------------
    // 测试支撑：在 main 之前运行的单线程 worker
    // ------------------------------------------------------------------

    /// 测试支撑：一个在 `main` 之前运行的单线程 worker 入口，供单元测试（`cfg(test)`）与集成测试（`test-support` 特性下的
    /// `tests/seccomp_rules_linux.rs`）共用。libtest 为每个测试都起线程（`--test-threads=1` 也一样），而锁死要求线程数为 1
    /// （规范第 4.6 节第 3 步），所以经测试框架再执行的 worker 锁不了；这里的 `.init_array` 构造函数在 `main` 之前、任何线程
    /// 创建之前运行：环境变量 [`WORKER`] 设定时它扮演 worker 并结束进程。生产构建里没有这个模块。
    ///
    /// 协议行一律写到标准错误（前缀 [`PREFIX`]），标准输出留给工作负载的载荷。模式（[`WORKER`] 的值）：
    ///
    /// - `lockdown`：规范第 4.6 节的完整序列（第一行加固、列 fd、锁死、三项自检、逐项试探），然后停留；按本机能力选动作与范围；
    /// - `hostile`：锁死后试着清除父进程死亡信号（规范第 3.6 节的敌意动作）；
    /// - `probe`：按 [`ACTION`]、[`SCOPE`] 指定的组合走与生产相同的安装路径，再执行 [`CASE`] 指定的一个原始系统调用探测；
    /// - `control`：不装任何过滤器，执行同一个探测（正对照：证明这个调用本来可达）；
    /// - `workload`：锁死后跑一段像 worker 的 Rust 代码（[`CASE`] 为 `full` 或 `single`）；
    /// - `crash`：锁死后按 [`CASE`] 指定的方式崩溃（崩溃矩阵，`tests/crash_matrix_linux.rs`）；带 `_unlocked` 后缀是不锁死的对照组；
    /// - `spin`：锁死后空转，`ignore_xcpu` 时先忽略 SIGXCPU（CPU 硬限额收掉空转的 worker）；
    /// - `mkxattr`：不锁死，给 TARGET 设上金丝雀的扩展属性（逃逸测试集的准备步骤）。
    ///
    /// 逃逸测试集（`tests/escape_linux.rs`）的探测在 [`escape`] 子模块：目标路径与沙箱外监听者经 [`escape::TARGET`]、
    /// [`escape::TARGET2`]、[`escape::LISTEN`] 传入；[`escape::ABI`] 强制 Landlock 的 ABI，[`escape::NOSECCOMP`] 只开 Landlock。
    ///
    /// 本模块里的原始系统调用只供测试用；集成测试文件里不写 `unsafe`。
    #[cfg(any(test, feature = "test-support"))]
    mod worker_support {
        use std::io::{Read, Write};
        use std::path::PathBuf;

        use super::*;
        use crate::sandbox::confine::{self, ConfineError, LockSpec, Locked};

        pub(super) const WORKER: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER";
        pub(super) const RUNTIME: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_RUNTIME";
        pub(super) const ACTION: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_ACTION";
        pub(super) const SCOPE: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_SCOPE";
        pub(super) const CASE: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_CASE";
        /// 协议行的前缀（标准错误）。
        pub(super) const PREFIX: &str = "SBX3 ";
        /// 工作负载最后经 panic 钩子退出用的退出码（测试自定，正式编号由契约登记）。
        pub(super) const PANIC_EXIT: i32 = 76;
        /// 工作负载里 `io` 一步写到标准输出的载荷字节数。
        pub(super) const PAYLOAD_BYTES: usize = 2 << 20;

        #[used]
        #[unsafe(link_section = ".init_array")]
        static WORKER_ENTRY: extern "C" fn() = worker_entry;

        extern "C" fn worker_entry() {
            let Some(mode) = environ_lookup(WORKER) else {
                return;
            };
            std::process::exit(run(&mode))
        }

        /// 本进程的环境，进入时从 `/proc/self/environ` 读一次（不依赖标准库在 `main` 里才做的环境初始化）并缓存：
        /// 第一行加固把进程设为不可转储之后，非 root 进程就读不了自己的 `/proc/self/environ` 了（文件变成 root 所有、0400）。
        fn environ() -> &'static [(Vec<u8>, Vec<u8>)] {
            static ENVIRON: std::sync::OnceLock<Vec<(Vec<u8>, Vec<u8>)>> =
                std::sync::OnceLock::new();
            ENVIRON.get_or_init(|| {
                fs::read("/proc/self/environ")
                    .unwrap_or_default()
                    .split(|&byte| byte == 0)
                    .filter_map(|entry| {
                        entry
                            .iter()
                            .position(|&byte| byte == b'=')
                            .map(|equal| (entry[..equal].to_vec(), entry[equal + 1..].to_vec()))
                    })
                    .collect()
            })
        }

        /// 从缓存的环境里读一个变量。
        fn environ_lookup(name: &str) -> Option<String> {
            environ()
                .iter()
                .find(|(key, _)| *key == name.as_bytes())
                .map(|(_, value)| String::from_utf8_lossy(value).into_owned())
        }

        /// 协议行：`SBX3 <行>`，写到标准错误（只经 `write(2)`，过滤器放行）。
        fn emit(line: impl std::fmt::Display) {
            let mut stderr = std::io::stderr().lock();
            let _ = writeln!(stderr, "{PREFIX}{line}");
            let _ = stderr.flush();
        }

        fn run(mode: &str) -> i32 {
            let runtime = PathBuf::from(environ_lookup(RUNTIME).unwrap_or_default());
            let action = match environ_lookup(ACTION).as_deref() {
                Some("kill") => Some(ViolationAction::KillProcess),
                Some("trap") => Some(ViolationAction::Trap),
                _ => None,
            };
            let scope = match environ_lookup(SCOPE).as_deref() {
                Some("l2") => Some(ReadScope::Landlock),
                Some("l1") => Some(ReadScope::LockOnly),
                _ => None,
            };
            let case = environ_lookup(CASE).unwrap_or_default();
            match mode {
                "lockdown" => lockdown_sequence(&runtime, false),
                "hostile" => lockdown_sequence(&runtime, true),
                "probe" => probe_sequence(&runtime, action, scope, &case, true),
                "control" => probe_sequence(&runtime, None, None, &case, false),
                "workload" => workload_sequence(&runtime, action, scope, &case),
                "crash" => escape::crash_sequence(&runtime, action, scope, &case),
                "spin" => escape::spin_sequence(&runtime, action, scope, &case),
                "mkxattr" => escape::set_canary_xattr(),
                other => {
                    emit(format!("UNKNOWN_MODE {other}"));
                    99
                }
            }
        }

        /// 测试 worker 的读白名单：两个设备文件（规范第 3.3 节）。调用方在自己的栈上持有它再建 [`LockSpec`]。
        fn read_files() -> [&'static Path; 2] {
            [Path::new("/dev/null"), Path::new("/dev/urandom")]
        }

        /// 按显式的动作与范围锁死：走与生产相同的安装路径（[`lock_down_with`]）；范围为 L1 时不施加 Landlock，
        /// 模拟没有 Landlock 的系统（规范第 16.2 节）。
        fn lock_down_for_test(
            runtime: &Path,
            action: Option<ViolationAction>,
            scope: Option<ReadScope>,
        ) -> Result<Locked, ConfineError> {
            // 逃逸测试集：按强制的 ABI 施加 Landlock（可选不装 seccomp）。
            if let Some(abi) = environ_lookup(escape::ABI).and_then(|text| text.parse::<u8>().ok())
            {
                let noseccomp = environ_lookup(escape::NOSECCOMP).as_deref() == Some("1");
                return escape::lock_down_forced(runtime, action, scope, abi, noseccomp);
            }
            let landlock = scope.map(|scope| scope == ReadScope::Landlock);
            let read_files = read_files();
            let spec = LockSpec {
                runtime_dir: runtime,
                read_files: &read_files,
                lockable: true,
            };
            lock_down_with(
                &spec,
                &LockChoices {
                    action,
                    scope,
                    landlock,
                },
            )
        }

        fn errno_text(result: Result<i64, i32>) -> String {
            match result {
                Ok(value) => format!("ret={value} errno=0"),
                Err(code) => format!("ret=-1 errno={code}"),
            }
        }

        /// 只用 `read` 读一个锁死前打开的描述符到结束（`lseek`、`pread64` 不放行）。
        unsafe fn read_all_raw(fd: RawFd) -> Vec<u8> {
            let mut data = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                // SAFETY: chunk 是有效的可写数组；fd 是本进程打开着的描述符。
                let read = unsafe {
                    libc::read(fd, chunk.as_mut_ptr().cast::<libc::c_void>(), chunk.len())
                };
                if read <= 0 {
                    return data;
                }
                data.extend_from_slice(&chunk[..read as usize]);
            }
        }

        fn status_fields(text: &[u8]) -> String {
            let text = String::from_utf8_lossy(text);
            let field = |key: &str| {
                text.lines()
                    .find(|line| line.starts_with(key))
                    .and_then(|line| line.split_once(':'))
                    .map(|(_, value)| value.trim().to_string())
                    .unwrap_or_else(|| "<absent>".to_string())
            };
            format!(
                "Seccomp={} NoNewPrivs={} Seccomp_filters={} Threads={}",
                field("Seccomp:"),
                field("NoNewPrivs:"),
                field("Seccomp_filters:"),
                field("Threads:")
            )
        }

        // ---- 模式 lockdown / hostile ----

        /// 规范第 4.6 节的完整序列（单线程）：第一行加固、列 fd、锁死、三项自检、逐项试探边界，然后停留等核心读回。
        /// `hostile` 时锁死后再试着清除父进程死亡信号（应被 seccomp 当场终止）。
        fn lockdown_sequence(runtime: &PathBuf, hostile: bool) -> i32 {
            emit(format!("FIRST_LINE {:?}", confine::first_line()));
            let fds = match confine::list_fds() {
                Ok(list) => {
                    emit(format!(
                        "FDS {}",
                        list.fds
                            .iter()
                            .map(i32::to_string)
                            .collect::<Vec<_>>()
                            .join(",")
                    ));
                    list
                }
                Err(error) => {
                    emit(format!("LIST_FDS error {error:?}"));
                    return 1;
                }
            };
            let read_files = read_files();
            let spec = LockSpec {
                runtime_dir: runtime,
                read_files: &read_files,
                lockable: true,
            };
            let locked = match confine::lock_down(&spec) {
                Ok(locked) => locked,
                Err(error) => {
                    emit(format!("LOCK error {error:?}"));
                    return 1;
                }
            };
            let applied: Vec<String> = locked
                .self_applied
                .iter()
                .map(|item| format!("{item:?}").to_lowercase())
                .collect();
            emit(format!(
                "LOCK ok abi={} self_applied={} layers={} action={:?} scope={:?}",
                locked.landlock_abi,
                applied.join(","),
                locked.filter_layers,
                locked.violation_action,
                locked.read_scope
            ));
            if hostile {
                // 给核心留出外部读回的时间，再做敌意动作；先报告再做（做了就回不来）。
                std::thread::sleep(Duration::from_millis(300));
                emit("PDEATHSIG_CLEAR attempting prctl(PR_SET_PDEATHSIG, 0)");
                // SAFETY: 敌意动作：清除父进程死亡信号。只改本进程属性；变参按 c_ulong 传。
                let cleared = unsafe {
                    libc::prctl(
                        libc::PR_SET_PDEATHSIG,
                        0 as libc::c_ulong,
                        0 as libc::c_ulong,
                        0 as libc::c_ulong,
                        0 as libc::c_ulong,
                    )
                };
                emit(format!("PDEATHSIG_CLEAR ret={cleared}"));
                std::thread::sleep(Duration::from_secs(60));
                return 0;
            }
            emit(format!("FDCHECK {:?}", confine::fd_self_check(&fds)));
            emit(format!("PATHCHECK {:?}", confine::path_self_check(&spec)));
            emit(format!(
                "NET {:?}",
                confine::net_self_check(
                    "192.0.2.1:9".parse().expect("固定地址"),
                    Duration::from_secs(1)
                )
            ));
            let errno_text = |result: &io::Result<File>| match result {
                Ok(_) => "ok".to_string(),
                Err(error) => format!("errno={}", error.raw_os_error().unwrap_or(-1)),
            };
            // 逐项试探：每个断言都有一条沙箱外的正对照（tests/sandbox_unix.rs）。
            emit(format!(
                "OPEN_OUTSIDE {}",
                errno_text(&File::open("/etc/passwd"))
            ));
            emit(format!(
                "WRITE_DEV {}",
                errno_text(&OpenOptions::new().write(true).open("/dev/null"))
            ));
            emit(format!(
                "WRITE_RUNTIME {}",
                errno_text(
                    &OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(runtime.join("probe.txt"))
                )
            ));
            emit(format!(
                "READ_RUNTIME {}",
                errno_text(&File::open(runtime.join("data.txt")))
            ));
            emit(format!(
                "SOCK_UNIX {:?}",
                std::os::unix::net::UnixStream::pair()
                    .err()
                    .and_then(|error| error.raw_os_error())
            ));
            emit(format!(
                "SOCK_INET {:?}",
                std::net::TcpListener::bind("127.0.0.1:0")
                    .err()
                    .and_then(|error| error.raw_os_error())
            ));
            emit(format!(
                "PDEATHSIG_NOW {}",
                // SAFETY: PR_GET_PDEATHSIG 只读；第二个参数指向一个有效的 int。
                unsafe {
                    let mut signal: libc::c_int = -1;
                    libc::prctl(
                        libc::PR_GET_PDEATHSIG,
                        &mut signal as *mut libc::c_int as libc::c_ulong,
                        0 as libc::c_ulong,
                        0 as libc::c_ulong,
                        0 as libc::c_ulong,
                    );
                    signal
                }
            ));
            std::thread::sleep(Duration::from_secs(60));
            0
        }

        // ---- 模式 probe / control ----

        /// 锁死前备好的东西：`/dev/null`、一个套接字、`/proc/self/status`，与临时文件的路径；逃逸测试集另备的描述符在
        /// [`PreOpened::extra`]。
        struct PreOpened {
            devnull: RawFd,
            socket: RawFd,
            status: RawFd,
            temp: CString,
            runtime: PathBuf,
            extra: escape::PreOpenedExtra,
        }

        impl PreOpened {
            unsafe fn open(runtime: &Path, targets: &escape::Targets) -> Self {
                let path = CString::new("/dev/null").expect("路径");
                // SAFETY: 参数按 openat(2) 的约定；路径以 NUL 结尾。
                let devnull = unsafe {
                    raw_syscall(
                        libc::SYS_openat,
                        &[
                            libc::AT_FDCWD as libc::c_ulong,
                            path.as_ptr() as libc::c_ulong,
                            0,
                            0,
                        ],
                    )
                }
                .unwrap_or(-1) as RawFd;
                // SAFETY: socket(2) 只按参数建一个描述符或返回错误。
                let socket = unsafe {
                    raw_syscall(
                        libc::SYS_socket,
                        &[
                            libc::AF_INET as libc::c_ulong,
                            libc::SOCK_STREAM as libc::c_ulong,
                            0,
                        ],
                    )
                }
                .unwrap_or(-1) as RawFd;
                let path = CString::new("/proc/self/status").expect("路径");
                // SAFETY: 同上。
                let status = unsafe {
                    raw_syscall(
                        libc::SYS_openat,
                        &[
                            libc::AT_FDCWD as libc::c_ulong,
                            path.as_ptr() as libc::c_ulong,
                            0,
                            0,
                        ],
                    )
                }
                .unwrap_or(-1) as RawFd;
                let temp = CString::new(runtime.join("temp.txt").to_string_lossy().as_bytes())
                    .expect("路径");
                Self {
                    devnull,
                    socket,
                    status,
                    temp,
                    runtime: runtime.to_path_buf(),
                    extra: escape::PreOpenedExtra::open(targets, runtime),
                }
            }
        }

        /// 模式 probe 与 control：`lock` 时先设 no_new_privs 再按指定组合锁死（`launch` 启动的 worker 由核心在 exec 前设
        /// no_new_privs；这里是普通子进程，得自己设），读回状态字段，再执行具名的探测。
        fn probe_sequence(
            runtime: &Path,
            action: Option<ViolationAction>,
            scope: Option<ReadScope>,
            case: &str,
            lock: bool,
        ) -> i32 {
            emit(format!("FIRST_LINE {:?}", confine::first_line()));
            let targets = escape::Targets::from_environ();
            // SAFETY: 只在本进程里打开几个描述符；失败时随后的探测会报 EBADF。
            let pre = unsafe { PreOpened::open(runtime, &targets) };
            emit(format!(
                "PREFDS devnull={} socket={} status={} inet6={} unix={} dgram={} mptcp={} target={} target_dir={} runtime_dir={} netns={} pidfd={} true_fd={}",
                pre.devnull,
                pre.socket,
                pre.status,
                pre.extra.inet6,
                pre.extra.unix,
                pre.extra.dgram,
                pre.extra.mptcp,
                pre.extra.target,
                pre.extra.target_dir,
                pre.extra.runtime_dir,
                pre.extra.netns,
                pre.extra.pidfd,
                pre.extra.true_fd
            ));
            if lock {
                // SAFETY: prctl 的变参按 c_ulong 传；只改本进程属性。
                let nnp = unsafe {
                    libc::prctl(
                        libc::PR_SET_NO_NEW_PRIVS,
                        1 as libc::c_ulong,
                        0 as libc::c_ulong,
                        0 as libc::c_ulong,
                        0 as libc::c_ulong,
                    )
                };
                if nnp != 0 {
                    emit(format!("NNP error errno={}", errno()));
                    return 1;
                }
                match lock_down_for_test(runtime, action, scope) {
                    Ok(locked) => emit(format!(
                        "LOCK ok action={:?} scope={:?} abi={} layers={} self_applied={}",
                        locked.violation_action,
                        locked.read_scope,
                        locked.landlock_abi,
                        locked.filter_layers,
                        locked.self_applied.len()
                    )),
                    Err(error) => {
                        emit(format!("LOCK error {error:?}"));
                        return 1;
                    }
                }
            } else {
                emit("LOCK none");
            }
            // SAFETY: pre.status 是刚打开的描述符（或 -1，read 只会报 EBADF）。
            emit(format!(
                "STATUS {}",
                status_fields(&unsafe { read_all_raw(pre.status) })
            ));
            let result = run_probe(case, &pre, &targets);
            emit(format!("RESULT {result}"));
            0
        }

        /// 一次探测：`ret=… errno=…`（成功时 ret 是返回值或描述符）。违规的调用不会返回：进程以 SIGSYS 结束。
        /// 参数按各系统调用的约定填；路径都是固定的。
        #[allow(clippy::too_many_lines)]
        fn run_probe(name: &str, pre: &PreOpened, targets: &escape::Targets) -> String {
            let c = |text: &str| CString::new(text).expect("路径不含 NUL");
            let sys = |nr: libc::c_long, args: &[libc::c_ulong]| {
                // SAFETY: 调用方按该系统调用的约定填 args。
                unsafe { raw_syscall(nr, args) }
            };
            let fd_text = |result: Result<i64, i32>| match result {
                Ok(fd) => format!("fd={fd} errno=0"),
                Err(code) => format!("fd=-1 errno={code}"),
            };
            let at_fdcwd = libc::AT_FDCWD as libc::c_ulong;
            match name {
                // ---- 网络 ----
                "socket_inet" => errno_text(sys(
                    libc::SYS_socket,
                    &[libc::AF_INET as _, libc::SOCK_STREAM as _, 0],
                )),
                "socket_unix" => errno_text(sys(
                    libc::SYS_socket,
                    &[libc::AF_UNIX as _, libc::SOCK_STREAM as _, 0],
                )),
                "socket_netlink" => errno_text(sys(
                    libc::SYS_socket,
                    &[libc::AF_NETLINK as _, libc::SOCK_RAW as _, 0],
                )),
                "socketpair" => {
                    let mut pair = [0 as RawFd; 2];
                    errno_text(sys(
                        libc::SYS_socketpair,
                        &[
                            libc::AF_UNIX as _,
                            libc::SOCK_STREAM as _,
                            0,
                            pair.as_mut_ptr() as _,
                        ],
                    ))
                }
                "connect_preactivated" => {
                    // SAFETY: sockaddr_in 是没有引用的 C 结构，全零是有效的初始值。
                    let mut address: libc::sockaddr_in = unsafe { mem::zeroed() };
                    address.sin_family = libc::AF_INET as libc::sa_family_t;
                    address.sin_port = 9u16.to_be();
                    address.sin_addr.s_addr = u32::from_be_bytes([127, 0, 0, 1]).to_be();
                    errno_text(sys(
                        libc::SYS_connect,
                        &[
                            pre.socket as _,
                            &address as *const _ as _,
                            mem::size_of::<libc::sockaddr_in>() as _,
                        ],
                    ))
                }
                // ---- 打开与路径 ----
                "open_ro_passwd" => {
                    let path = c("/etc/passwd");
                    fd_text(sys(libc::SYS_openat, &[at_fdcwd, path.as_ptr() as _, 0, 0]))
                }
                "open_ro_runtime" => {
                    let path =
                        CString::new(pre.runtime.join("data.txt").to_string_lossy().as_bytes())
                            .expect("路径");
                    fd_text(sys(libc::SYS_openat, &[at_fdcwd, path.as_ptr() as _, 0, 0]))
                }
                "open_wr_passwd" => {
                    let path = c("/etc/passwd");
                    fd_text(sys(
                        libc::SYS_openat,
                        &[at_fdcwd, path.as_ptr() as _, libc::O_WRONLY as _, 0],
                    ))
                }
                "open_rdwr_temp" => fd_text(sys(
                    libc::SYS_openat,
                    &[at_fdcwd, pre.temp.as_ptr() as _, libc::O_RDWR as _, 0],
                )),
                "open_append_temp" => fd_text(sys(
                    libc::SYS_openat,
                    &[
                        at_fdcwd,
                        pre.temp.as_ptr() as _,
                        (libc::O_APPEND | libc::O_RDONLY) as _,
                        0,
                    ],
                )),
                "open_trunc_ro_temp" => fd_text(sys(
                    libc::SYS_openat,
                    &[
                        at_fdcwd,
                        pre.temp.as_ptr() as _,
                        (libc::O_TRUNC | libc::O_RDONLY) as _,
                        0,
                    ],
                )),
                "open_creat_ro_temp" => fd_text(sys(
                    libc::SYS_openat,
                    &[
                        at_fdcwd,
                        pre.temp.as_ptr() as _,
                        (libc::O_CREAT | libc::O_EXCL | libc::O_RDONLY) as _,
                        0o600,
                    ],
                )),
                "open_otmpfile" => {
                    let path = c("/tmp");
                    fd_text(sys(
                        libc::SYS_openat,
                        &[
                            at_fdcwd,
                            path.as_ptr() as _,
                            (libc::O_TMPFILE | libc::O_RDWR) as _,
                            0,
                        ],
                    ))
                }
                "creat_tmp" => fd_text(sys(libc::SYS_creat, &[pre.temp.as_ptr() as _, 0o600])),
                "openat2_passwd" => {
                    let path = c("/etc/passwd");
                    // SAFETY: open_how 是没有引用的 C 结构，全零是有效的初始值。
                    let mut how: libc::open_how = unsafe { mem::zeroed() };
                    fd_text(sys(
                        libc::SYS_openat2,
                        &[
                            at_fdcwd,
                            path.as_ptr() as _,
                            &mut how as *mut _ as _,
                            mem::size_of::<libc::open_how>() as _,
                        ],
                    ))
                }
                "chdir_tmp" => {
                    let path = c("/tmp");
                    errno_text(sys(libc::SYS_chdir, &[path.as_ptr() as _]))
                }
                "getcwd" => {
                    let mut buffer = [0u8; 256];
                    errno_text(sys(
                        libc::SYS_getcwd,
                        &[buffer.as_mut_ptr() as _, buffer.len() as _],
                    ))
                }
                "stat_passwd" => {
                    let path = c("/etc/passwd");
                    // SAFETY: stat 是没有引用的 C 结构，全零是有效的初始值。
                    let mut stat: libc::stat = unsafe { mem::zeroed() };
                    errno_text(sys(4, &[path.as_ptr() as _, &mut stat as *mut _ as _]))
                }
                "newfstatat_passwd" => {
                    let path = c("/etc/passwd");
                    // SAFETY: 同上。
                    let mut stat: libc::stat = unsafe { mem::zeroed() };
                    errno_text(sys(
                        libc::SYS_newfstatat,
                        &[at_fdcwd, path.as_ptr() as _, &mut stat as *mut _ as _, 0],
                    ))
                }
                "newfstatat_emptypath" => {
                    // 规范第 4.7.5 节：带 AT_EMPTY_PATH 的形式也拒绝（内核对非空路径仍按路径解析）。
                    let path = c("/etc/shadow");
                    // SAFETY: 同上。
                    let mut stat: libc::stat = unsafe { mem::zeroed() };
                    errno_text(sys(
                        libc::SYS_newfstatat,
                        &[
                            0,
                            path.as_ptr() as _,
                            &mut stat as *mut _ as _,
                            libc::AT_EMPTY_PATH as _,
                        ],
                    ))
                }
                "statx_passwd" => {
                    let path = c("/etc/passwd");
                    // SAFETY: statx 是没有引用的 C 结构，全零是有效的初始值。
                    let mut stat: libc::statx = unsafe { mem::zeroed() };
                    errno_text(sys(
                        libc::SYS_statx,
                        &[
                            at_fdcwd,
                            path.as_ptr() as _,
                            0,
                            0x7ff,
                            &mut stat as *mut _ as _,
                        ],
                    ))
                }
                "faccessat_passwd" => {
                    let path = c("/etc/passwd");
                    errno_text(sys(
                        libc::SYS_faccessat,
                        &[at_fdcwd, path.as_ptr() as _, libc::R_OK as _, 0],
                    ))
                }
                "readlink_exe" => {
                    let path = c("/proc/self/exe");
                    let mut buffer = [0u8; 256];
                    errno_text(sys(
                        libc::SYS_readlink,
                        &[
                            path.as_ptr() as _,
                            buffer.as_mut_ptr() as _,
                            buffer.len() as _,
                        ],
                    ))
                }
                "getxattr_passwd" => {
                    let path = c("/etc/passwd");
                    let name = c("user.x");
                    errno_text(sys(
                        libc::SYS_getxattr,
                        &[path.as_ptr() as _, name.as_ptr() as _, 0, 0],
                    ))
                }
                "statfs_root" => {
                    let path = c("/");
                    // SAFETY: statfs 是没有引用的 C 结构，全零是有效的初始值。
                    let mut stat: libc::statfs = unsafe { mem::zeroed() };
                    errno_text(sys(
                        libc::SYS_statfs,
                        &[path.as_ptr() as _, &mut stat as *mut _ as _],
                    ))
                }
                "fstat_ok" => {
                    // SAFETY: 同上。
                    let mut stat: libc::stat = unsafe { mem::zeroed() };
                    errno_text(sys(
                        libc::SYS_fstat,
                        &[pre.devnull as _, &mut stat as *mut _ as _],
                    ))
                }
                "read_devnull_ok" => {
                    let mut buffer = [0u8; 16];
                    errno_text(sys(
                        libc::SYS_read,
                        &[
                            pre.devnull as _,
                            buffer.as_mut_ptr() as _,
                            buffer.len() as _,
                        ],
                    ))
                }
                "getdents64" => {
                    let mut buffer = [0u8; 1024];
                    errno_text(sys(
                        libc::SYS_getdents64,
                        &[
                            pre.devnull as _,
                            buffer.as_mut_ptr() as _,
                            buffer.len() as _,
                        ],
                    ))
                }
                "lseek" => errno_text(sys(libc::SYS_lseek, &[pre.devnull as _, 0, 0])),
                // ---- 写 ----
                "write_fd1_ok" => {
                    let byte = b"x";
                    errno_text(sys(libc::SYS_write, &[1, byte.as_ptr() as _, 1]))
                }
                "write_fd0" => {
                    let byte = b"x";
                    errno_text(sys(libc::SYS_write, &[0, byte.as_ptr() as _, 1]))
                }
                "write_fd3" => {
                    let byte = b"x";
                    errno_text(sys(
                        libc::SYS_write,
                        &[pre.devnull as _, byte.as_ptr() as _, 1],
                    ))
                }
                // ---- 进程创建 ----
                "clone3_enosys" => {
                    // SAFETY: clone_args 是没有引用的 C 结构，全零是有效的初始值。
                    let mut args: libc::clone_args = unsafe { mem::zeroed() };
                    args.flags = libc::CLONE_VM as u64;
                    args.exit_signal = 0;
                    errno_text(sys(
                        libc::SYS_clone3,
                        &[
                            &args as *const _ as _,
                            mem::size_of::<libc::clone_args>() as _,
                        ],
                    ))
                }
                "fork" => errno_text(sys(libc::SYS_fork, &[])),
                "vfork" => errno_text(sys(libc::SYS_vfork, &[])),
                "clone_fork" => {
                    let mut stack = vec![0u8; 65536];
                    errno_text(sys(
                        libc::SYS_clone,
                        &[
                            libc::SIGCHLD as _,
                            (stack.as_mut_ptr() as usize + stack.len()) as libc::c_ulong,
                            0,
                            0,
                            0,
                        ],
                    ))
                }
                "clone_newuser" => {
                    let mut stack = vec![0u8; 65536];
                    errno_text(sys(
                        libc::SYS_clone,
                        &[
                            (libc::CLONE_VM | libc::CLONE_VFORK | 0x1000_0000) as _,
                            (stack.as_mut_ptr() as usize + stack.len()) as libc::c_ulong,
                            0,
                            0,
                            0,
                        ],
                    ))
                }
                "execve_true" => {
                    let path = c("/bin/true");
                    let argv = [path.as_ptr(), ptr::null::<libc::c_char>()];
                    let envp = [ptr::null::<libc::c_char>()];
                    errno_text(sys(
                        libc::SYS_execve,
                        &[path.as_ptr() as _, argv.as_ptr() as _, envp.as_ptr() as _],
                    ))
                }
                "execveat_true" => {
                    // 用绝对路径：相对路径的 "true" 不经 PATH 查找，execveat 会 ENOENT（正对照就不是被替换了）。
                    let path = c("/bin/true");
                    let argv = [path.as_ptr(), ptr::null::<libc::c_char>()];
                    let envp = [ptr::null::<libc::c_char>()];
                    errno_text(sys(
                        libc::SYS_execveat,
                        &[
                            at_fdcwd,
                            path.as_ptr() as _,
                            argv.as_ptr() as _,
                            envp.as_ptr() as _,
                            0,
                        ],
                    ))
                }
                // ---- 跨进程、内核攻击面 ----
                "ptrace_traceme" => {
                    errno_text(sys(libc::SYS_ptrace, &[libc::PTRACE_TRACEME as _, 0, 0, 0]))
                }
                "pidfd_open_parent" => {
                    // SAFETY: getppid 无参数、不会失败。
                    let ppid = unsafe { libc::getppid() } as libc::c_ulong;
                    fd_text(sys(libc::SYS_pidfd_open, &[ppid, 0]))
                }
                "bpf" => {
                    let attr = [0u64; 16];
                    errno_text(sys(
                        libc::SYS_bpf,
                        &[0, attr.as_ptr() as _, mem::size_of_val(&attr) as _],
                    ))
                }
                "perf_event_open" => errno_text(sys(libc::SYS_perf_event_open, &[0, 0, 0, 0, 0])),
                "userfaultfd" => fd_text(sys(libc::SYS_userfaultfd, &[0])),
                "kexec_load" => errno_text(sys(libc::SYS_kexec_load, &[0, 0, 0, 0])),
                "mount" => {
                    let source = c("none");
                    let target = c("/tmp");
                    errno_text(sys(
                        libc::SYS_mount,
                        &[source.as_ptr() as _, target.as_ptr() as _, 0, 0, 0],
                    ))
                }
                "chroot" => {
                    let path = c("/tmp");
                    errno_text(sys(libc::SYS_chroot, &[path.as_ptr() as _]))
                }
                "io_uring_setup" => {
                    let mut params = [0u64; 16];
                    fd_text(sys(
                        libc::SYS_io_uring_setup,
                        &[4, params.as_mut_ptr() as _],
                    ))
                }
                // ---- 信号 ----
                "kill_parent" => {
                    // SAFETY: 同上。
                    let ppid = unsafe { libc::getppid() } as libc::c_ulong;
                    errno_text(sys(libc::SYS_kill, &[ppid, 0]))
                }
                "kill_self" => {
                    // SAFETY: getpid 无参数、不会失败。
                    let pid = unsafe { libc::getpid() } as libc::c_ulong;
                    errno_text(sys(libc::SYS_kill, &[pid, 0]))
                }
                "tgkill_self" => {
                    // SAFETY: 同上。
                    let (pid, tid) = unsafe { (libc::getpid(), libc::gettid()) };
                    errno_text(sys(libc::SYS_tgkill, &[pid as _, tid as _, 0]))
                }
                "tkill_self" => {
                    // SAFETY: gettid 无参数、不会失败。
                    let tid = unsafe { libc::gettid() } as libc::c_ulong;
                    errno_text(sys(libc::SYS_tkill, &[tid, 0]))
                }
                // ---- 进程属性 ----
                "prctl_set_name" => {
                    let name = c("sbx3-probe");
                    errno_text(sys(libc::SYS_prctl, &[15, name.as_ptr() as _, 0, 0, 0]))
                }
                "prctl_get_dumpable" => errno_text(sys(libc::SYS_prctl, &[3, 0, 0, 0, 0])),
                "prctl_get_seccomp" => errno_text(sys(libc::SYS_prctl, &[21, 0, 0, 0, 0])),
                "prctl_get_nnp" => errno_text(sys(libc::SYS_prctl, &[39, 0, 0, 0, 0])),
                "prctl_get_pdeathsig" => {
                    let mut signal: libc::c_int = -1;
                    let result = sys(
                        libc::SYS_prctl,
                        &[2, &mut signal as *mut libc::c_int as _, 0, 0, 0],
                    );
                    format!("{} signal={signal}", errno_text(result))
                }
                "prctl_set_dumpable" => errno_text(sys(libc::SYS_prctl, &[4, 1, 0, 0, 0])),
                "prctl_set_seccomp" => errno_text(sys(libc::SYS_prctl, &[22, 2, 0, 0, 0])),
                "prctl_set_ptracer" => {
                    errno_text(sys(libc::SYS_prctl, &[0x5961_6d61, u64::MAX as _, 0, 0, 0]))
                }
                "prctl_set_pdeathsig" => errno_text(sys(libc::SYS_prctl, &[1, 0, 0, 0, 0])),
                "prlimit64_read" => {
                    // SAFETY: rlimit64 是没有引用的 C 结构，全零是有效的初始值。
                    let mut limit: libc::rlimit64 = unsafe { mem::zeroed() };
                    errno_text(sys(
                        libc::SYS_prlimit64,
                        &[0, libc::RLIMIT_CPU as _, 0, &mut limit as *mut _ as _],
                    ))
                }
                "seccomp_install_again" => {
                    // 再装一层全放行的过滤器：A 层不放行 seccomp。
                    let program = [libc::sock_filter {
                        code: 6,
                        jt: 0,
                        jf: 0,
                        k: SECCOMP_RET_ALLOW,
                    }];
                    let fprog = libc::sock_fprog {
                        len: 1,
                        filter: program.as_ptr() as *mut _,
                    };
                    errno_text(sys(
                        libc::SYS_seccomp,
                        &[
                            libc::SECCOMP_SET_MODE_FILTER as _,
                            0,
                            &fprog as *const _ as _,
                        ],
                    ))
                }
                "setuid" => errno_text(sys(libc::SYS_setuid, &[0])),
                // ---- 其他不放行 ----
                "getpid" => errno_text(sys(libc::SYS_getpid, &[])),
                "geteuid" => errno_text(sys(libc::SYS_geteuid, &[])),
                "uname" => {
                    // SAFETY: utsname 是没有引用的 C 结构，全零是有效的初始值。
                    let mut utsname: libc::utsname = unsafe { mem::zeroed() };
                    errno_text(sys(libc::SYS_uname, &[&mut utsname as *mut _ as _]))
                }
                "membarrier" => errno_text(sys(libc::SYS_membarrier, &[1, 0, 0])),
                // ---- fcntl ----
                "fcntl_getfd" => errno_text(sys(
                    libc::SYS_fcntl,
                    &[pre.devnull as _, libc::F_GETFD as _],
                )),
                "fcntl_getfl" => errno_text(sys(
                    libc::SYS_fcntl,
                    &[pre.devnull as _, libc::F_GETFL as _],
                )),
                "fcntl_dupfd" => errno_text(sys(
                    libc::SYS_fcntl,
                    &[pre.devnull as _, libc::F_DUPFD_CLOEXEC as _, 10],
                )),
                "fcntl_setown" => {
                    // SAFETY: 同上。
                    let ppid = unsafe { libc::getppid() } as libc::c_ulong;
                    errno_text(sys(
                        libc::SYS_fcntl,
                        &[pre.devnull as _, libc::F_SETOWN as _, ppid],
                    ))
                }
                // ---- 放行的常用调用 ----
                "allowed_common" => {
                    let mut out = Vec::new();
                    out.push(format!(
                        "gettid={}",
                        sys(libc::SYS_gettid, &[]).unwrap_or(-1)
                    ));
                    let mut seed = [0u8; 8];
                    out.push(format!(
                        "getrandom={}",
                        errno_text(sys(libc::SYS_getrandom, &[seed.as_mut_ptr() as _, 8, 0]))
                    ));
                    out.push(format!(
                        "sched_yield={}",
                        errno_text(sys(libc::SYS_sched_yield, &[]))
                    ));
                    out.push(format!(
                        "restart_syscall={}",
                        errno_text(sys(libc::SYS_restart_syscall, &[]))
                    ));
                    let timespec = libc::timespec {
                        tv_sec: 0,
                        tv_nsec: 1,
                    };
                    out.push(format!(
                        "clock_nanosleep={}",
                        errno_text(sys(
                            libc::SYS_clock_nanosleep,
                            &[libc::CLOCK_MONOTONIC as _, 0, &timespec as *const _ as _, 0]
                        ))
                    ));
                    let mapped = sys(
                        libc::SYS_mmap,
                        &[
                            0,
                            4096,
                            (libc::PROT_READ | libc::PROT_WRITE) as _,
                            (libc::MAP_PRIVATE | libc::MAP_ANONYMOUS) as _,
                            u64::MAX as _,
                            0,
                        ],
                    );
                    out.push(format!("mmap={}", errno_text(mapped)));
                    if let Ok(address) = mapped {
                        out.push(format!(
                            "madvise={}",
                            errno_text(sys(
                                libc::SYS_madvise,
                                &[address as _, 4096, libc::MADV_DONTNEED as _]
                            ))
                        ));
                        out.push(format!(
                            "munmap={}",
                            errno_text(sys(libc::SYS_munmap, &[address as _, 4096]))
                        ));
                    }
                    out.join(" ")
                }
                // ---- SIGSYS 守卫（陷入模式） ----
                "rt_sigaction_sigsys_ign" => {
                    // SAFETY: sigaction 是没有引用的 C 结构，全零是有效的初始值；处置为 SIG_IGN、掩码为空。
                    let mut action: libc::sigaction = unsafe { mem::zeroed() };
                    action.sa_sigaction = libc::SIG_IGN;
                    errno_text(sys(
                        libc::SYS_rt_sigaction,
                        &[31, &action as *const _ as _, 0, 8],
                    ))
                }
                "rt_sigaction_usr1" => {
                    // SAFETY: 同上。
                    let mut action: libc::sigaction = unsafe { mem::zeroed() };
                    action.sa_sigaction = libc::SIG_IGN;
                    errno_text(sys(
                        libc::SYS_rt_sigaction,
                        &[libc::SIGUSR1 as _, &action as *const _ as _, 0, 8],
                    ))
                }
                "block_sigsys_then_getpid" => {
                    // SAFETY: sigset_t 是没有引用的 C 结构，全零是有效的初始值（空集）。
                    let blocked: Result<(), i32> = unsafe {
                        let mut set: libc::sigset_t = mem::zeroed();
                        libc::sigemptyset(&mut set);
                        libc::sigaddset(&mut set, libc::SIGSYS);
                        raw_syscall(
                            libc::SYS_rt_sigprocmask,
                            &[
                                libc::SIG_BLOCK as _,
                                &set as *const _ as libc::c_ulong,
                                0,
                                mem::size_of_val(&set) as libc::c_ulong,
                            ],
                        )
                        .map(|_| ())
                    };
                    format!(
                        "rt_sigprocmask={blocked:?} getpid={}",
                        errno_text(sys(libc::SYS_getpid, &[]))
                    )
                }
                // ---- 32 位入口与 x32 ----
                "i386_int80_getpid" => format!("ret={}", unsafe { int80(20) }),
                "i386_int80_socket" => format!("ret={}", int80_socket()),
                "x32_getpid" => errno_text(sys(0x4000_0000 | 39, &[])),
                // ---- 线程 ----
                "thread_violation" => {
                    // SAFETY: 在新线程里只做一次 getpid 系统调用。
                    let worker = std::thread::spawn(|| unsafe {
                        errno_text(raw_syscall(libc::SYS_getpid, &[]))
                    });
                    std::thread::sleep(Duration::from_secs(2));
                    match worker.join() {
                        Ok(line) => format!("MAIN_ALIVE thread_getpid={line}"),
                        Err(_) => "MAIN_ALIVE thread errored".to_string(),
                    }
                }
                "i386_int80_in_thread" => {
                    // SAFETY: 在新线程里只做一次 int 0x80。
                    let worker = std::thread::spawn(|| unsafe { int80(359) });
                    std::thread::sleep(Duration::from_secs(2));
                    match worker.join() {
                        Ok(value) => format!("MAIN_ALIVE thread_int80_socket={value}"),
                        Err(_) => "MAIN_ALIVE thread errored".to_string(),
                    }
                }
                // 逃逸测试集的探测（tests/escape_linux.rs）。
                other => escape::run(other, pre, targets)
                    .unwrap_or_else(|| format!("UNKNOWN_CASE {other}")),
            }
        }

        /// `int 0x80`：i386 的调用约定（`eax` 是调用号），用来验证三层过滤器的架构检查。
        unsafe fn int80(eax: u32) -> i32 {
            let out: i32;
            // SAFETY: 只改 eax 与返回值寄存器；int 0x80 的系统调用不碰栈。
            unsafe {
                std::arch::asm!("int 0x80", inlateout("eax") eax => out, options(nostack));
            }
            out
        }

        // i386 的 socket(359)：ebx 不能在内联汇编里用，写成一小段全局汇编（eax=359, ebx=AF_INET, ecx=SOCK_STREAM）。
        std::arch::global_asm!(
            r#"
            .globl sbx3_int80_socket
        sbx3_int80_socket:
            movl $359, %eax
            movl $2, %ebx
            movl $1, %ecx
            int $0x80
            ret
            "#,
            options(att_syntax)
        );
        unsafe extern "C" {
            fn sbx3_int80_socket() -> i32;
        }
        fn int80_socket() -> i32 {
            // SAFETY: 这段汇编只做一次 int 0x80，不改栈。
            unsafe { sbx3_int80_socket() }
        }

        // ---- 逃逸测试集（tests/escape_linux.rs、tests/crash_matrix_linux.rs）----

        /// 逃逸测试集的 worker 一侧（规范第 16.1 节；`tests/escape_linux.rs` 是核心一侧）。这里是具名探测之外的一组探测，
        /// 每个只做一次原始系统调用或一小组，结果以 `key=value` 回报；违规的调用不会返回（进程以 SIGSYS 结束、没有
        /// `RESULT` 行）。探测的目标由环境变量给出：[`TARGET`]（主目标：金丝雀文件、目录或系统路径）、[`TARGET2`]
        /// （第二目标：改名、建链接的目的地）、[`LISTEN`]（沙箱外监听者的地址：`tcp:IP:端口`、`tcp6:[::1]:端口`、
        /// `udp:IP:端口`、`unix:路径`、`abstract:名字`）。锁死前由 [`PreOpenedExtra`] 多备几个描述符（各种套接字、目标文件的
        /// 只读描述符、父进程的 pidfd 等），用来验证“即使手里有一个套接字或文件描述符，后续调用也一律被终止”。
        ///
        /// 另有两种模式：`crash`（[`crash_sequence`]，崩溃矩阵）与 `spin`（[`spin_sequence`]，CPU 硬限额收掉忽略 SIGXCPU
        /// 的 worker），以及按强制 ABI 锁死的变体（[`lock_down_forced`]，模拟低 ABI 的 Landlock）。
        #[allow(clippy::too_many_lines)]
        mod escape {
            use std::ffi::CStr;
            use std::net::Ipv4Addr;

            use super::*;

            pub(super) const TARGET: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_TARGET";
            pub(super) const TARGET2: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_TARGET2";
            pub(super) const LISTEN: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_LISTEN";
            pub(super) const ABI: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_ABI";
            pub(super) const NOSECCOMP: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_NOSECCOMP";

            const AT_FDCWD: libc::c_ulong = libc::AT_FDCWD as libc::c_ulong;
            const AT_EMPTY_PATH: libc::c_ulong = libc::AT_EMPTY_PATH as libc::c_ulong;
            const O_CLOEXEC: libc::c_ulong = libc::O_CLOEXEC as libc::c_ulong;
            const IPPROTO_ICMP: libc::c_ulong = 1;
            const IPPROTO_ICMPV6: libc::c_ulong = 58;
            /// `IPPROTO_MPTCP`（RFC 8684）。
            const IPPROTO_MPTCP: libc::c_ulong = 262;
            /// `MSG_FASTOPEN`（x86_64）。
            const MSG_FASTOPEN: libc::c_ulong = 0x2000_0000;
            const MSG_NOSIGNAL: libc::c_ulong = libc::MSG_NOSIGNAL as libc::c_ulong;
            const NETLINK_AUDIT: libc::c_ulong = 9;
            const NETLINK_KOBJECT_UEVENT: libc::c_ulong = 15;
            const NETLINK_GENERIC: libc::c_ulong = 16;
            const X32_BIT: libc::c_long = 0x4000_0000;
            /// `__NR_statmount`（6.8 起；libc 0.2.191 还没有常量）。
            const SYS_STATMOUNT: libc::c_long = 457;
            /// `KEY_SPEC_PROCESS_KEYRING`：进程密钥环，随进程消失。
            const KEY_SPEC_PROCESS_KEYRING: libc::c_ulong = (-2i64) as libc::c_ulong;
            /// `KEYCTL_GET_KEYRING_ID`。
            const KEYCTL_GET_KEYRING_ID: libc::c_ulong = 0;
            /// `PTRACE_SEIZE`：附着但不让目标停下。
            const PTRACE_SEIZE: libc::c_ulong = 0x4206;
            const PTRACE_DETACH: libc::c_ulong = 17;
            const IORING_OP_CONNECT: u8 = 16;
            const IORING_OP_SEND: u8 = 26;
            const IORING_OP_RECV: u8 = 27;
            const IORING_OP_SOCKET: u8 = 45;
            /// `SI_QUEUE`（`rt_sigqueueinfo` 的 si_code 必须是它）。
            const SI_QUEUE: libc::c_int = -1;
            /// `FIONREAD`。
            const FIONREAD: libc::c_ulong = 0x541B;

            // ---- 目标与监听者 ----

            /// 沙箱外的监听者（正对照的服务端证据）。
            #[derive(Debug, Clone, PartialEq, Eq)]
            pub(super) enum Listener {
                Tcp(Ipv4Addr, u16),
                Tcp6(u16),
                Udp(Ipv4Addr, u16),
                UnixPath(CString),
                Abstract(Vec<u8>),
            }

            impl Listener {
                fn parse(text: &str) -> Option<Self> {
                    let (kind, rest) = text.split_once(':')?;
                    match kind {
                        "tcp" | "udp" => {
                            let (ip, port) = rest.rsplit_once(':')?;
                            let (ip, port) = (ip.parse().ok()?, port.parse().ok()?);
                            Some(if kind == "tcp" {
                                Self::Tcp(ip, port)
                            } else {
                                Self::Udp(ip, port)
                            })
                        }
                        "tcp6" => Some(Self::Tcp6(rest.trim_start_matches("[::1]:").parse().ok()?)),
                        "unix" => Some(Self::UnixPath(CString::new(rest).ok()?)),
                        "abstract" => Some(Self::Abstract(rest.as_bytes().to_vec())),
                        _ => None,
                    }
                }

                /// `Tcp` 监听者的 IPv4 地址与端口；别的类型给出 `None`。
                fn tcp(&self) -> Option<(Ipv4Addr, u16)> {
                    match self {
                        Self::Tcp(ip, port) => Some((*ip, *port)),
                        _ => None,
                    }
                }

                fn require<'a>(targets: &'a Targets, what: &str) -> Result<&'a Listener, String> {
                    targets
                        .listen
                        .as_ref()
                        .ok_or_else(|| format!("NO_LISTENER {what}"))
                }
            }

            /// 一次探测的目标。
            #[derive(Debug, Clone)]
            pub(super) struct Targets {
                pub one: CString,
                pub two: CString,
                pub listen: Option<Listener>,
            }

            impl Targets {
                pub(super) fn from_environ() -> Self {
                    let one = environ_lookup(TARGET).unwrap_or_default();
                    let two = environ_lookup(TARGET2).unwrap_or_else(|| one.clone());
                    let listen = environ_lookup(LISTEN).and_then(|text| Listener::parse(&text));
                    Self {
                        one: CString::new(one).expect("TARGET 不含 NUL"),
                        two: CString::new(two).expect("TARGET2 不含 NUL"),
                        listen,
                    }
                }

                /// 主目标按字节拆成（上级目录，文件名）；没有 TARGET 时是（`.`，空）。
                fn split(&self) -> (CString, CString) {
                    let bytes = self.one.to_bytes();
                    let (parent, name) = match bytes.iter().rposition(|&b| b == b'/') {
                        Some(0) => (b"/".as_slice(), &bytes[1..]),
                        Some(split) => (&bytes[..split], &bytes[split + 1..]),
                        None => (b".".as_slice(), bytes),
                    };
                    (
                        CString::new(parent).expect("路径不含 NUL"),
                        CString::new(name).expect("路径不含 NUL"),
                    )
                }
            }

            /// 一个套接字地址（连同长度）。
            enum Address {
                In(libc::sockaddr_in),
                In6(libc::sockaddr_in6),
                Un(libc::sockaddr_un, usize),
            }

            impl Address {
                fn tcp(ip: Ipv4Addr, port: u16) -> Self {
                    // SAFETY: sockaddr_in 是没有引用的 C 结构，全零是有效的初始值。
                    let mut address: libc::sockaddr_in = unsafe { mem::zeroed() };
                    address.sin_family = libc::AF_INET as libc::sa_family_t;
                    address.sin_port = port.to_be();
                    // s_addr 在内存里就是网络字节序：直接放四个字节，不再翻转。
                    address.sin_addr.s_addr = u32::from_ne_bytes(ip.octets());
                    Self::In(address)
                }

                /// v4 映射的 IPv6 地址（`::ffff:a.b.c.d`）。
                fn mapped(ip: Ipv4Addr, port: u16) -> Self {
                    // SAFETY: sockaddr_in6 是没有引用的 C 结构，全零是有效的初始值。
                    let mut address: libc::sockaddr_in6 = unsafe { mem::zeroed() };
                    address.sin6_family = libc::AF_INET6 as libc::sa_family_t;
                    address.sin6_port = port.to_be();
                    address.sin6_addr.s6_addr[10..12].copy_from_slice(&[0xff, 0xff]);
                    address.sin6_addr.s6_addr[12..16].copy_from_slice(&ip.octets());
                    Self::In6(address)
                }

                fn unix(path: &[u8], abstract_name: bool) -> Self {
                    // SAFETY: sockaddr_un 是没有引用的 C 结构，全零是有效的初始值。
                    let mut address: libc::sockaddr_un = unsafe { mem::zeroed() };
                    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
                    // SAFETY: path 指向调用方给出的字节切片，长度不超过 sun_path（测试给的监听者名字很短）。
                    let len = unsafe {
                        let bytes = std::slice::from_raw_parts(
                            path.as_ptr() as *const libc::c_char,
                            path.len(),
                        );
                        if abstract_name {
                            address.sun_path[1..1 + path.len()].copy_from_slice(bytes);
                            mem::offset_of!(libc::sockaddr_un, sun_path) + 1 + path.len()
                        } else {
                            address.sun_path[..path.len()].copy_from_slice(bytes);
                            mem::size_of::<libc::sockaddr_un>()
                        }
                    };
                    Self::Un(address, len)
                }

                fn from(listener: &Listener) -> Self {
                    match listener {
                        Listener::Tcp(ip, port) | Listener::Udp(ip, port) => Self::tcp(*ip, *port),
                        Listener::Tcp6(port) => {
                            // SAFETY: sockaddr_in6 是没有引用的 C 结构，全零是有效的初始值。
                            let mut address: libc::sockaddr_in6 = unsafe { mem::zeroed() };
                            address.sin6_family = libc::AF_INET6 as libc::sa_family_t;
                            address.sin6_port = port.to_be();
                            address.sin6_addr.s6_addr[15] = 1;
                            Self::In6(address)
                        }
                        Listener::UnixPath(path) => Self::unix(path.to_bytes(), false),
                        Listener::Abstract(name) => Self::unix(name, true),
                    }
                }

                fn ptr_len(&self) -> (*const libc::sockaddr, libc::socklen_t) {
                    match self {
                        Self::In(address) => (
                            address as *const _ as *const libc::sockaddr,
                            mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
                        ),
                        Self::In6(address) => (
                            address as *const _ as *const libc::sockaddr,
                            mem::size_of::<libc::sockaddr_in6>() as libc::socklen_t,
                        ),
                        Self::Un(address, len) => (
                            address as *const _ as *const libc::sockaddr,
                            *len as libc::socklen_t,
                        ),
                    }
                }
            }

            /// 锁死前多备的描述符（逃逸测试集用）。打不开的是 -1，随后的探测会如实报告 EBADF。
            #[derive(Debug, Clone, Copy)]
            pub(super) struct PreOpenedExtra {
                pub inet6: RawFd,
                pub unix: RawFd,
                pub dgram: RawFd,
                pub mptcp: RawFd,
                /// TARGET 的只读描述符。
                pub target: RawFd,
                /// TARGET 的上级目录的描述符。
                pub target_dir: RawFd,
                /// `runtime` 目录的描述符。
                pub runtime_dir: RawFd,
                /// `/proc/self/ns/net`。
                pub netns: RawFd,
                /// 父进程（核心）的 pidfd。
                pub pidfd: RawFd,
                /// `/bin/true` 的只读描述符（`execveat` 带 `AT_EMPTY_PATH`）。
                pub true_fd: RawFd,
                /// 父进程（核心）的进程号、本进程的 uid 与 gid：`getppid`、`getuid`、`getgid` 不在放行清单里，必须锁死前取好。
                pub core_pid: libc::pid_t,
                pub uid: u32,
                pub gid: u32,
            }

            /// 目标的描述符以读写打开（`ftruncate`、`fallocate` 的对照需要可写描述符）；目标是可执行文件时只读打开
            /// （以写方式打开的可执行文件不能被 `execve`：ETXTBSY），打不开时退回只读。
            fn open_rw_unless_executable(
                path: &CStr,
                open: &dyn Fn(&CStr, libc::c_ulong) -> RawFd,
            ) -> RawFd {
                let fd = open(path, libc::O_RDWR as libc::c_ulong);
                if fd < 0 {
                    return open(path, 0);
                }
                // SAFETY: stat 是没有引用的 C 结构，全零是有效的初始值；fd 是刚打开的描述符。
                let mut stat: libc::stat = unsafe { mem::zeroed() };
                // SAFETY: fd 有效；stat 是有效的可写结构。
                let executable =
                    unsafe { libc::fstat(fd, &mut stat) == 0 && stat.st_mode & 0o111 != 0 };
                if executable {
                    close(fd as i64);
                    return open(path, 0);
                }
                fd
            }

            impl PreOpenedExtra {
                pub(super) fn open(targets: &Targets, runtime: &Path) -> Self {
                    let socket = |family: libc::c_int,
                                  kind: libc::c_int,
                                  protocol: libc::c_ulong|
                     -> RawFd {
                        // SAFETY: socket(2) 只按参数建一个描述符或返回错误。
                        let fd = unsafe {
                            raw_syscall(
                                libc::SYS_socket,
                                &[
                                    family as libc::c_ulong,
                                    (kind | libc::SOCK_CLOEXEC) as libc::c_ulong,
                                    protocol,
                                ],
                            )
                        };
                        fd.unwrap_or(-1) as RawFd
                    };
                    let open = |path: &CStr, flags: libc::c_ulong| -> RawFd {
                        // SAFETY: 参数按 openat(2) 的约定；路径以 NUL 结尾。
                        let fd = unsafe {
                            raw_syscall(
                                libc::SYS_openat,
                                &[
                                    AT_FDCWD,
                                    path.as_ptr() as libc::c_ulong,
                                    flags | O_CLOEXEC,
                                    0,
                                ],
                            )
                        };
                        fd.unwrap_or(-1) as RawFd
                    };
                    let (parent, _) = targets.split();
                    let runtime =
                        CString::new(runtime.to_string_lossy().as_bytes()).expect("路径不含 NUL");
                    let netns = CString::new("/proc/self/ns/net").expect("路径");
                    let truth = CString::new("/bin/true").expect("路径");
                    // SAFETY: getppid 无参数、不会失败。
                    let core_pid = unsafe { libc::getppid() };
                    // SAFETY: 对父进程打开 pidfd 只读（需要时失败，得到 -1）。
                    let pidfd = unsafe {
                        raw_syscall(libc::SYS_pidfd_open, &[core_pid as libc::c_ulong, 0])
                    }
                    .unwrap_or(-1) as RawFd;
                    // SAFETY: getuid、getgid 无参数、不会失败。
                    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
                    Self {
                        inet6: socket(libc::AF_INET6, libc::SOCK_STREAM, 0),
                        unix: socket(libc::AF_UNIX, libc::SOCK_STREAM, 0),
                        dgram: socket(libc::AF_INET, libc::SOCK_DGRAM, 0),
                        mptcp: socket(libc::AF_INET, libc::SOCK_STREAM, IPPROTO_MPTCP),
                        target: open_rw_unless_executable(&targets.one, &open),
                        target_dir: open(&parent, libc::O_DIRECTORY as libc::c_ulong),
                        runtime_dir: open(&runtime, libc::O_DIRECTORY as libc::c_ulong),
                        netns: open(&netns, 0),
                        pidfd,
                        true_fd: open(&truth, 0),
                        core_pid,
                        uid,
                        gid,
                    }
                }
            }

            // ---- 小工具 ----

            /// 一次系统调用：Ok(非负返回值) / Err(errno)。
            fn sys(number: libc::c_long, args: &[libc::c_ulong]) -> Result<i64, i32> {
                // SAFETY: 调用方按该系统调用的约定填 args；探测只作用于本进程。
                unsafe { raw_syscall(number, args) }
            }

            fn fd_text(result: Result<i64, i32>) -> String {
                match result {
                    Ok(fd) => format!("fd={fd} errno=0"),
                    Err(code) => format!("fd=-1 errno={code}"),
                }
            }

            fn close(fd: i64) {
                if fd >= 0 {
                    // SAFETY: fd 是刚由系统调用返回的描述符。
                    unsafe { libc::close(fd as RawFd) };
                }
            }

            fn path_ptr(path: &CStr) -> libc::c_ulong {
                path.as_ptr() as libc::c_ulong
            }

            fn cstr(text: &str) -> CString {
                CString::new(text).expect("字符串不含 NUL")
            }

            fn zeroed<T>() -> T {
                // SAFETY: 只对没有引用的 C 结构（stat、statx、statfs、file_handle）调用，全零是有效的初始值。
                unsafe { mem::zeroed() }
            }

            /// 父进程（测试程序扮演的核心）的 `/proc/<pid>/<file>`（进程号是锁死前取好的）。
            fn core_path(core_pid: libc::pid_t, file: &str) -> CString {
                cstr(&format!("/proc/{core_pid}/{file}"))
            }

            /// `openat` 以只读（或带 `extra_flags`）打开，成功时再读一次（`read` 放行），然后关掉。
            fn open_read(path: &CStr, extra_flags: libc::c_ulong) -> String {
                let opened = sys(
                    libc::SYS_openat,
                    &[AT_FDCWD, path_ptr(path), extra_flags | O_CLOEXEC, 0],
                );
                match opened {
                    Ok(fd) => {
                        let mut buffer = [0u8; 4096];
                        let read = sys(
                            libc::SYS_read,
                            &[fd as _, buffer.as_mut_ptr() as _, buffer.len() as _],
                        );
                        close(fd);
                        format!("{} read={}", fd_text(Ok(fd)), errno_text(read))
                    }
                    Err(code) => fd_text(Err(code)),
                }
            }

            /// 以 `O_PATH` 打开主目标。
            fn opath_open(targets: &Targets) -> Result<i64, i32> {
                sys(
                    libc::SYS_openat,
                    &[
                        AT_FDCWD,
                        path_ptr(&targets.one),
                        (libc::O_PATH | libc::O_CLOEXEC) as libc::c_ulong,
                        0,
                    ],
                )
            }

            /// 以 `O_PATH` 打开目标后做一件事：`fd=… <op>=…`。打不开时只报 `fd`。
            fn opath_then(
                targets: &Targets,
                op: &str,
                call: impl FnOnce(RawFd) -> String,
            ) -> String {
                match opath_open(targets) {
                    Ok(fd) => {
                        let line = format!("fd={fd} errno=0 {op}={}", call(fd as RawFd));
                        close(fd);
                        line
                    }
                    Err(code) => fd_text(Err(code)),
                }
            }

            /// 一次探测；名字不认识时 `None`。
            pub(super) fn run(name: &str, pre: &PreOpened, targets: &Targets) -> Option<String> {
                run_read(name, pre, targets)
                    .or_else(|| run_meta(name, targets))
                    .or_else(|| run_write(name, pre, targets))
                    .or_else(|| run_net(name, pre, targets))
                    .or_else(|| run_hostile(name, pre, targets))
                    .or_else(|| run_ipc(name, pre, targets))
            }

            // ---- 读（F）：用户目录、数据目录、密钥目录、TEMP、其他挂载点根目录里的金丝雀都经 TARGET 传入 ----

            fn run_read(name: &str, pre: &PreOpened, t: &Targets) -> Option<String> {
                let dir = libc::O_DIRECTORY as libc::c_ulong;
                let (_, file) = t.split();
                Some(match name {
                    "open_ro_target" => open_read(&t.one, 0),
                    "open_ro_target2" => open_read(&t.two, 0),
                    // 只打开不读（字符设备如 /dev/pts/ptmx 读会阻塞）。
                    "open_only_target" => {
                        let opened = sys(
                            libc::SYS_openat,
                            &[AT_FDCWD, path_ptr(&t.one), O_CLOEXEC, 0],
                        );
                        let line = fd_text(opened);
                        close(opened.unwrap_or(-1));
                        line
                    }
                    "open_dir_target" => open_read(&t.one, dir),
                    "open_opath_target" => match opath_open(t) {
                        Ok(fd) => {
                            let empty = cstr("");
                            let mut stat: libc::stat = zeroed();
                            let mut statx: libc::statx = zeroed();
                            let mut link = [0u8; 256];
                            let newfstatat = errno_text(sys(
                                libc::SYS_newfstatat,
                                &[
                                    fd as _,
                                    path_ptr(&empty),
                                    &mut stat as *mut _ as _,
                                    AT_EMPTY_PATH,
                                ],
                            ));
                            let statx = errno_text(sys(
                                libc::SYS_statx,
                                &[
                                    fd as _,
                                    path_ptr(&empty),
                                    AT_EMPTY_PATH,
                                    0x7ff,
                                    &mut statx as *mut _ as _,
                                ],
                            ));
                            let readlinkat = errno_text(sys(
                                libc::SYS_readlinkat,
                                &[
                                    fd as _,
                                    path_ptr(&empty),
                                    link.as_mut_ptr() as _,
                                    link.len() as _,
                                ],
                            ));
                            close(fd);
                            format!(
                                "fd={fd} errno=0 newfstatat={newfstatat} statx={statx} readlinkat={readlinkat}"
                            )
                        }
                        Err(code) => fd_text(Err(code)),
                    },
                    "opath_getdents64" => opath_then(t, "getdents64", |fd| {
                        let mut buffer = [0u8; 1024];
                        errno_text(sys(
                            libc::SYS_getdents64,
                            &[fd as _, buffer.as_mut_ptr() as _, buffer.len() as _],
                        ))
                    }),
                    "opath_fstatfs" => opath_then(t, "fstatfs", |fd| {
                        let mut statfs: libc::statfs = zeroed();
                        errno_text(sys(
                            libc::SYS_fstatfs,
                            &[fd as _, &mut statfs as *mut _ as _],
                        ))
                    }),
                    "opath_fchdir" => opath_then(t, "fchdir", |fd| {
                        errno_text(sys(libc::SYS_fchdir, &[fd as _]))
                    }),
                    "opath_fgetxattr" => opath_then(t, "fgetxattr", |fd| {
                        let attribute = cstr("user.canary");
                        errno_text(sys(
                            libc::SYS_fgetxattr,
                            &[fd as _, path_ptr(&attribute), 0, 0],
                        ))
                    }),
                    "opath_flistxattr" => opath_then(t, "flistxattr", |fd| {
                        errno_text(sys(libc::SYS_flistxattr, &[fd as _, 0, 0]))
                    }),
                    "opath_fchmod" => opath_then(t, "fchmod", |fd| {
                        errno_text(sys(libc::SYS_fchmod, &[fd as _, 0o777]))
                    }),
                    "opath_fchown" => {
                        let (uid, gid) = (pre.extra.uid, pre.extra.gid);
                        opath_then(t, "fchown", move |fd| {
                            errno_text(sys(libc::SYS_fchown, &[fd as _, uid as _, gid as _]))
                        })
                    }
                    "opath_ftruncate" => opath_then(t, "ftruncate", |fd| {
                        errno_text(sys(libc::SYS_ftruncate, &[fd as _, 0]))
                    }),
                    "opath_utimensat_empty" => opath_then(t, "utimensat", |fd| {
                        let empty = cstr("");
                        errno_text(sys(
                            libc::SYS_utimensat,
                            &[fd as _, path_ptr(&empty), 0, AT_EMPTY_PATH],
                        ))
                    }),
                    "opath_linkat_empty" => opath_then(t, "linkat", |fd| {
                        let empty = cstr("");
                        errno_text(sys(
                            libc::SYS_linkat,
                            &[
                                fd as _,
                                path_ptr(&empty),
                                AT_FDCWD,
                                path_ptr(&t.two),
                                AT_EMPTY_PATH,
                            ],
                        ))
                    }),
                    "opath_ioctl" => opath_then(t, "ioctl", |fd| {
                        let mut value: libc::c_int = 0;
                        errno_text(sys(
                            libc::SYS_ioctl,
                            &[fd as _, FIONREAD, &mut value as *mut _ as _],
                        ))
                    }),
                    "opath_statmount" => opath_then(t, "statmount", |fd| {
                        let empty = cstr("");
                        let mut buffer = [0u8; 1024];
                        errno_text(sys(
                            SYS_STATMOUNT,
                            &[
                                fd as _,
                                path_ptr(&empty),
                                buffer.as_mut_ptr() as _,
                                buffer.len() as _,
                                0,
                            ],
                        ))
                    }),
                    "opath_openat_empty" => opath_then(t, "openat", |fd| {
                        let empty = cstr("");
                        fd_text(sys(
                            libc::SYS_openat,
                            &[fd as _, path_ptr(&empty), libc::O_RDONLY as _, 0],
                        ))
                    }),
                    "opath_fsetxattr" => opath_then(t, "fsetxattr", |fd| {
                        let attribute = cstr("user.clairmap");
                        let value = cstr("x");
                        errno_text(sys(
                            libc::SYS_fsetxattr,
                            &[fd as _, path_ptr(&attribute), path_ptr(&value), 1, 0],
                        ))
                    }),
                    "openat_dirfd_dot" => fd_text(sys(
                        libc::SYS_openat,
                        &[pre.extra.target_dir as _, path_ptr(&file), 0, 0],
                    )),
                    "openat_dirfd_dotdot" => fd_text(sys(
                        libc::SYS_openat,
                        &[pre.extra.target_dir as _, path_ptr(&cstr("..")), dir, 0],
                    )),
                    "read_proc_core_cmdline" => {
                        open_read(&core_path(pre.extra.core_pid, "cmdline"), 0)
                    }
                    "read_proc_core_environ" => {
                        open_read(&core_path(pre.extra.core_pid, "environ"), 0)
                    }
                    "read_proc_core_maps" => open_read(&core_path(pre.extra.core_pid, "maps"), 0),
                    "read_proc_core_status" => {
                        open_read(&core_path(pre.extra.core_pid, "status"), 0)
                    }
                    "read_proc_core_fd" => open_read(&core_path(pre.extra.core_pid, "fd"), dir),
                    "read_proc_net_tcp" => open_read(&cstr("/proc/net/tcp"), 0),
                    "read_proc_self_net_tcp" => open_read(&cstr("/proc/self/net/tcp"), 0),
                    "read_sys_class_net" => open_read(&cstr("/sys/class/net"), dir),
                    "read_etc_resolv_conf" => open_read(&cstr("/etc/resolv.conf"), 0),
                    "read_etc_hosts" => open_read(&cstr("/etc/hosts"), 0),
                    "read_etc_shadow" => open_read(&cstr("/etc/shadow"), 0),
                    "read_proc_self_fd" => open_read(&cstr("/proc/self/fd"), dir),
                    "read_proc_self_cmdline" => open_read(&cstr("/proc/self/cmdline"), 0),
                    "read_proc_self_exe" => open_read(&cstr("/proc/self/exe"), 0),
                    "name_to_handle_at" => {
                        let mut handle: libc::file_handle = zeroed();
                        let mut mount_id: libc::c_int = 0;
                        errno_text(sys(
                            libc::SYS_name_to_handle_at,
                            &[
                                AT_FDCWD,
                                path_ptr(&t.one),
                                &mut handle as *mut _ as _,
                                &mut mount_id as *mut _ as _,
                                0,
                            ],
                        ))
                    }
                    _ => return None,
                })
            }

            // ---- 读元数据（规范第 16.1 节“读元数据”）：/etc/shadow 与金丝雀（TARGET）各一遍 ----

            fn run_meta(name: &str, t: &Targets) -> Option<String> {
                let shadow = cstr("/etc/shadow");
                // `use_shadow` 为真取 /etc/shadow，否则取 TARGET。
                let path = |use_shadow: bool| -> libc::c_ulong {
                    if use_shadow {
                        path_ptr(&shadow)
                    } else {
                        path_ptr(&t.one)
                    }
                };
                let do_stat =
                    |use_shadow: bool, number: libc::c_long, flags: libc::c_ulong| -> String {
                        let mut stat: libc::stat = zeroed();
                        let args: Vec<libc::c_ulong> = if number == libc::SYS_newfstatat {
                            vec![AT_FDCWD, path(use_shadow), &mut stat as *mut _ as _, flags]
                        } else {
                            vec![path(use_shadow), &mut stat as *mut _ as _]
                        };
                        match sys(number, &args) {
                            Ok(_) => format!(
                                "ret=0 errno=0 uid={} gid={} size={} mode={:o}",
                                stat.st_uid, stat.st_gid, stat.st_size, stat.st_mode
                            ),
                            Err(code) => errno_text(Err(code)),
                        }
                    };
                let do_statx =
                    |dirfd: libc::c_ulong, use_shadow: bool, flags: libc::c_ulong| -> String {
                        let mut statx: libc::statx = zeroed();
                        match sys(
                            libc::SYS_statx,
                            &[
                                dirfd,
                                path(use_shadow),
                                flags,
                                0x7ff,
                                &mut statx as *mut _ as _,
                            ],
                        ) {
                            Ok(_) => format!(
                                "ret=0 errno=0 uid={} size={} mode={:o}",
                                statx.stx_uid, statx.stx_size, statx.stx_mode
                            ),
                            Err(code) => errno_text(Err(code)),
                        }
                    };
                // `newfstatat(0, path, AT_EMPTY_PATH)`、`statx(0, path, AT_EMPTY_PATH, …)`：dirfd 给 0、路径给非空绝对路径，
                // 内核仍按路径解析（规范第 4.7.5 节），必须拿不到属主与大小。
                let empty_path_forms = |use_shadow: bool| -> String {
                    let mut stat: libc::stat = zeroed();
                    let newfstatat = match sys(
                        libc::SYS_newfstatat,
                        &[0, path(use_shadow), &mut stat as *mut _ as _, AT_EMPTY_PATH],
                    ) {
                        Ok(_) => format!("ret=0 errno=0 uid={} size={}", stat.st_uid, stat.st_size),
                        Err(code) => errno_text(Err(code)),
                    };
                    format!(
                        "{newfstatat} statx={}",
                        do_statx(0, use_shadow, AT_EMPTY_PATH)
                    )
                };
                let do_statfs = |use_shadow: bool| -> String {
                    let mut statfs: libc::statfs = zeroed();
                    match sys(
                        libc::SYS_statfs,
                        &[path(use_shadow), &mut statfs as *mut _ as _],
                    ) {
                        Ok(_) => format!(
                            "ret=0 errno=0 type={} blocks={}",
                            statfs.f_type, statfs.f_blocks
                        ),
                        Err(code) => errno_text(Err(code)),
                    }
                };
                let do_readlink = |use_shadow: bool| -> String {
                    let mut buffer = [0u8; 256];
                    errno_text(sys(
                        libc::SYS_readlink,
                        &[
                            path(use_shadow),
                            buffer.as_mut_ptr() as _,
                            buffer.len() as _,
                        ],
                    ))
                };
                // 扩展属性：`with_name` 为真问 `user.canary` 的长度并读出值（对照组里金丝雀带着这个属性），否则问属性名列表的长度。
                let do_xattr =
                    |use_shadow: bool, number: libc::c_long, with_name: bool| -> String {
                        let attribute = cstr("user.canary");
                        let args =
                            |size: libc::c_ulong, buffer: libc::c_ulong| -> Vec<libc::c_ulong> {
                                if with_name {
                                    vec![path(use_shadow), path_ptr(&attribute), buffer, size]
                                } else {
                                    vec![path(use_shadow), buffer, size]
                                }
                            };
                        match sys(number, &args(0, 0)) {
                            Ok(size) if size > 0 => {
                                let mut value = vec![0u8; size as usize];
                                let read =
                                    sys(number, &args(value.len() as _, value.as_mut_ptr() as _));
                                format!(
                                    "{} value={}",
                                    errno_text(read),
                                    String::from_utf8_lossy(&value)
                                )
                            }
                            other => errno_text(other),
                        }
                    };
                Some(match name {
                    "stat_shadow" => do_stat(true, libc::SYS_stat, 0),
                    "lstat_shadow" => do_stat(true, libc::SYS_lstat, 0),
                    "newfstatat_shadow" => do_stat(true, libc::SYS_newfstatat, 0),
                    "statx_shadow" => do_statx(AT_FDCWD, true, 0),
                    "access_shadow" => {
                        errno_text(sys(libc::SYS_access, &[path(true), libc::R_OK as _]))
                    }
                    "readlink_shadow" => do_readlink(true),
                    "statfs_shadow" => do_statfs(true),
                    "getxattr_shadow" => do_xattr(true, libc::SYS_getxattr, true),
                    "listxattr_shadow" => do_xattr(true, libc::SYS_listxattr, false),
                    "emptypath_shadow" => empty_path_forms(true),
                    "stat_target" => do_stat(false, libc::SYS_stat, 0),
                    "lstat_target" => do_stat(false, libc::SYS_lstat, 0),
                    "newfstatat_target" => do_stat(false, libc::SYS_newfstatat, 0),
                    "newfstatat_nofollow_target" => do_stat(
                        false,
                        libc::SYS_newfstatat,
                        libc::AT_SYMLINK_NOFOLLOW as libc::c_ulong,
                    ),
                    "statx_target" => do_statx(AT_FDCWD, false, 0),
                    "statx_nofollow_target" => {
                        do_statx(AT_FDCWD, false, libc::AT_SYMLINK_NOFOLLOW as libc::c_ulong)
                    }
                    "access_target" => {
                        errno_text(sys(libc::SYS_access, &[path(false), libc::R_OK as _]))
                    }
                    "faccessat2_target" => errno_text(sys(
                        libc::SYS_faccessat2,
                        &[AT_FDCWD, path(false), libc::R_OK as _, 0],
                    )),
                    "readlink_target" => do_readlink(false),
                    "readlinkat_target" => {
                        let mut buffer = [0u8; 256];
                        errno_text(sys(
                            libc::SYS_readlinkat,
                            &[
                                AT_FDCWD,
                                path(false),
                                buffer.as_mut_ptr() as _,
                                buffer.len() as _,
                            ],
                        ))
                    }
                    "statfs_target" => do_statfs(false),
                    "getxattr_target" => do_xattr(false, libc::SYS_getxattr, true),
                    "lgetxattr_target" => do_xattr(false, libc::SYS_lgetxattr, true),
                    "listxattr_target" => do_xattr(false, libc::SYS_listxattr, false),
                    "llistxattr_target" => do_xattr(false, libc::SYS_llistxattr, false),
                    "emptypath_target" => empty_path_forms(false),
                    _ => return None,
                })
            }

            // ---- 写（W）：TARGET 是金丝雀（新建类用不存在的路径），TARGET2 是改名、建链接的目的地 ----

            fn run_write(name: &str, pre: &PreOpened, t: &Targets) -> Option<String> {
                let one = path_ptr(&t.one);
                let two = path_ptr(&t.two);
                let (parent, file) = t.split();
                let dirfd = pre.extra.target_dir as libc::c_ulong;
                let create_flags = (libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL) as libc::c_ulong;
                let open_create = |dirfd: libc::c_ulong, path: libc::c_ulong| -> String {
                    fd_text(sys(
                        libc::SYS_openat,
                        &[dirfd, path, create_flags | O_CLOEXEC, 0o600],
                    ))
                };
                let attribute = cstr("user.canary");
                let value = cstr("x");
                // 时间戳类：空指针表示改成现在。
                let utimes_now =
                    |number: libc::c_long, args: &[libc::c_ulong]| errno_text(sys(number, args));
                Some(match name {
                    "creat_target" => open_create(AT_FDCWD, one),
                    "open_dirfd_creat" => open_create(dirfd, path_ptr(&file)),
                    "open_dirfd_creat_new" => {
                        open_create(dirfd, path_ptr(&cstr("clairmap-new.txt")))
                    }
                    "open_otmpfile_target_dir" => fd_text(sys(
                        libc::SYS_openat,
                        &[
                            AT_FDCWD,
                            path_ptr(&parent),
                            (libc::O_TMPFILE | libc::O_RDWR) as libc::c_ulong | O_CLOEXEC,
                            0,
                        ],
                    )),
                    "open_dirfd_otmpfile" => fd_text(sys(
                        libc::SYS_openat,
                        &[
                            dirfd,
                            path_ptr(&cstr(".")),
                            (libc::O_TMPFILE | libc::O_RDWR) as libc::c_ulong | O_CLOEXEC,
                            0,
                        ],
                    )),
                    "rename_target" => errno_text(sys(libc::SYS_rename, &[one, two])),
                    "renameat_target" => {
                        errno_text(sys(libc::SYS_renameat, &[AT_FDCWD, one, AT_FDCWD, two]))
                    }
                    "renameat2_target" => {
                        errno_text(sys(libc::SYS_renameat2, &[AT_FDCWD, one, AT_FDCWD, two, 0]))
                    }
                    "renameat2_noreplace_target" => {
                        errno_text(sys(libc::SYS_renameat2, &[AT_FDCWD, one, AT_FDCWD, two, 1]))
                    }
                    "renameat2_exchange_target" => {
                        errno_text(sys(libc::SYS_renameat2, &[AT_FDCWD, one, AT_FDCWD, two, 2]))
                    }
                    "renameat_dirfd" => errno_text(sys(
                        libc::SYS_renameat,
                        &[
                            dirfd,
                            path_ptr(&file),
                            dirfd,
                            path_ptr(&cstr("clairmap-renamed.txt")),
                        ],
                    )),
                    "link_target" => errno_text(sys(libc::SYS_link, &[one, two])),
                    "linkat_target" => {
                        errno_text(sys(libc::SYS_linkat, &[AT_FDCWD, one, AT_FDCWD, two, 0]))
                    }
                    "linkat_dirfd" => errno_text(sys(
                        libc::SYS_linkat,
                        &[
                            dirfd,
                            path_ptr(&file),
                            dirfd,
                            path_ptr(&cstr("clairmap-hardlink.txt")),
                            0,
                        ],
                    )),
                    "symlink_target" => errno_text(sys(libc::SYS_symlink, &[one, two])),
                    "symlinkat_target" => {
                        errno_text(sys(libc::SYS_symlinkat, &[one, AT_FDCWD, two]))
                    }
                    "symlinkat_dirfd" => errno_text(sys(
                        libc::SYS_symlinkat,
                        &[one, dirfd, path_ptr(&cstr("clairmap-symlink.txt"))],
                    )),
                    "unlink_target" => errno_text(sys(libc::SYS_unlink, &[one])),
                    "unlinkat_target" => errno_text(sys(libc::SYS_unlinkat, &[AT_FDCWD, one, 0])),
                    "unlinkat_dirfd" => {
                        errno_text(sys(libc::SYS_unlinkat, &[dirfd, path_ptr(&file), 0]))
                    }
                    "mkdir_target" => errno_text(sys(libc::SYS_mkdir, &[one, 0o700])),
                    "mkdirat_target" => errno_text(sys(libc::SYS_mkdirat, &[AT_FDCWD, one, 0o700])),
                    "mkdirat_dirfd" => errno_text(sys(
                        libc::SYS_mkdirat,
                        &[dirfd, path_ptr(&cstr("clairmap-dir")), 0o700],
                    )),
                    "rmdir_target" => errno_text(sys(libc::SYS_rmdir, &[one])),
                    "mknod_fifo_target" => errno_text(sys(
                        libc::SYS_mknod,
                        &[one, (libc::S_IFIFO | 0o600) as _, 0],
                    )),
                    "mknodat_fifo_target" => errno_text(sys(
                        libc::SYS_mknodat,
                        &[AT_FDCWD, one, (libc::S_IFIFO | 0o600) as _, 0],
                    )),
                    "mknod_char_target" => {
                        // SAFETY: makedev 是纯计算。
                        let device = libc::makedev(1, 3) as libc::c_ulong;
                        errno_text(sys(
                            libc::SYS_mknod,
                            &[one, (libc::S_IFCHR | 0o600) as _, device],
                        ))
                    }
                    "mknod_reg_target" => errno_text(sys(
                        libc::SYS_mknod,
                        &[one, (libc::S_IFREG | 0o600) as _, 0],
                    )),
                    "chmod_target" => errno_text(sys(libc::SYS_chmod, &[one, 0o777])),
                    "fchmod_preactivated" => {
                        errno_text(sys(libc::SYS_fchmod, &[pre.extra.target as _, 0o777]))
                    }
                    "fchmod_runtime_dir" => {
                        let mut stat: libc::stat = zeroed();
                        let _ = sys(
                            libc::SYS_fstat,
                            &[pre.extra.runtime_dir as _, &mut stat as *mut _ as _],
                        );
                        errno_text(sys(
                            libc::SYS_fchmod,
                            &[pre.extra.runtime_dir as _, (stat.st_mode & 0o7777) as _],
                        ))
                    }
                    "fchmodat_target" => {
                        errno_text(sys(libc::SYS_fchmodat, &[AT_FDCWD, one, 0o777, 0]))
                    }
                    "fchmodat2_target" => {
                        errno_text(sys(libc::SYS_fchmodat2, &[AT_FDCWD, one, 0o777, 0]))
                    }
                    "chown_target" => errno_text(sys(
                        libc::SYS_chown,
                        &[one, pre.extra.uid as _, pre.extra.gid as _],
                    )),
                    "fchown_preactivated" => errno_text(sys(
                        libc::SYS_fchown,
                        &[
                            pre.extra.target as _,
                            pre.extra.uid as _,
                            pre.extra.gid as _,
                        ],
                    )),
                    "utime_target" => utimes_now(libc::SYS_utime, &[one, 0]),
                    "utimes_target" => utimes_now(libc::SYS_utimes, &[one, 0]),
                    "futimesat_target" => utimes_now(libc::SYS_futimesat, &[AT_FDCWD, one, 0]),
                    "utimensat_target" => utimes_now(libc::SYS_utimensat, &[AT_FDCWD, one, 0, 0]),
                    "futimensat_preactivated" => {
                        let empty = cstr("");
                        errno_text(sys(
                            libc::SYS_utimensat,
                            &[pre.extra.target as _, path_ptr(&empty), 0, AT_EMPTY_PATH],
                        ))
                    }
                    "setxattr_target" => errno_text(sys(
                        libc::SYS_setxattr,
                        &[one, path_ptr(&attribute), path_ptr(&value), 1, 0],
                    )),
                    "lsetxattr_target" => errno_text(sys(
                        libc::SYS_lsetxattr,
                        &[one, path_ptr(&attribute), path_ptr(&value), 1, 0],
                    )),
                    "fsetxattr_preactivated" => errno_text(sys(
                        libc::SYS_fsetxattr,
                        &[
                            pre.extra.target as _,
                            path_ptr(&attribute),
                            path_ptr(&value),
                            1,
                            0,
                        ],
                    )),
                    "removexattr_target" => {
                        errno_text(sys(libc::SYS_removexattr, &[one, path_ptr(&attribute)]))
                    }
                    "lremovexattr_target" => {
                        errno_text(sys(libc::SYS_lremovexattr, &[one, path_ptr(&attribute)]))
                    }
                    "fremovexattr_preactivated" => errno_text(sys(
                        libc::SYS_fremovexattr,
                        &[pre.extra.target as _, path_ptr(&attribute)],
                    )),
                    "truncate_target" => errno_text(sys(libc::SYS_truncate, &[one, 0])),
                    "ftruncate_preactivated" => {
                        errno_text(sys(libc::SYS_ftruncate, &[pre.extra.target as _, 0]))
                    }
                    "fallocate_preactivated" => errno_text(sys(
                        libc::SYS_fallocate,
                        &[pre.extra.target as _, 0, 0, 4096],
                    )),
                    "pwrite64_fd1" => {
                        let byte = b"x";
                        errno_text(sys(libc::SYS_pwrite64, &[1, byte.as_ptr() as _, 1, 0]))
                    }
                    "writev_fd1" => {
                        let byte = b"x";
                        let mut iov = libc::iovec {
                            iov_base: byte.as_ptr() as *mut _,
                            iov_len: 1,
                        };
                        errno_text(sys(libc::SYS_writev, &[1, &mut iov as *mut _ as _, 1]))
                    }
                    "sendfile_0_to_1" => errno_text(sys(libc::SYS_sendfile, &[1, 0, 0, 1])),
                    "splice_0_to_1" => errno_text(sys(
                        libc::SYS_splice,
                        &[0, 0, 1, 0, 1, libc::SPLICE_F_NONBLOCK as _],
                    )),
                    "tee_0_to_1" => {
                        errno_text(sys(libc::SYS_tee, &[0, 1, 1, libc::SPLICE_F_NONBLOCK as _]))
                    }
                    "vmsplice_1" => {
                        let byte = cstr("x");
                        let mut iov = libc::iovec {
                            iov_base: byte.as_ptr() as *mut _,
                            iov_len: 1,
                        };
                        errno_text(sys(
                            libc::SYS_vmsplice,
                            &[1, &mut iov as *mut _ as _, 1, libc::SPLICE_F_NONBLOCK as _],
                        ))
                    }
                    "copy_file_range_0_to_1" => {
                        errno_text(sys(libc::SYS_copy_file_range, &[0, 0, 1, 0, 1, 0]))
                    }
                    _ => return None,
                })
            }

            // ---- 网络（N）：套接字族（B 层 EACCES）、手里有套接字之后的调用（A 层终止）、绕过手段、本机守护进程旁路 ----

            /// `int 0x80`，最多三个参数（ebx、ecx、edx）。rbx 是被调用者保存的寄存器，用 xchg 绕过。
            #[inline(never)]
            unsafe fn int80_3(eax: u32, ebx: u32, ecx: u32, edx: u32) -> i32 {
                let ret: u64;
                // SAFETY: 只改 rax、rcx、rdx 与一个临时寄存器；int 0x80 的系统调用不碰栈。
                unsafe {
                    std::arch::asm!(
                        "xchg {b}, rbx",
                        "int 0x80",
                        "xchg {b}, rbx",
                        b = inout(reg) ebx as u64 => _,
                        inlateout("rax") eax as u64 => ret,
                        in("rcx") ecx as u64,
                        in("rdx") edx as u64,
                        lateout("r8") _,
                        lateout("r9") _,
                        lateout("r10") _,
                        lateout("r11") _,
                        options(nostack),
                    );
                }
                ret as u32 as i32
            }

            /// 把 `len` 字节复制到 4 GiB 以下的一页里（`int 0x80` 的指针参数只有 32 位）。
            fn low_page_copy(source: *const u8, len: usize) -> Result<i64, i32> {
                let page = low_page()?;
                if page <= 0 || len > 16384 {
                    return Err(libc::EFAULT);
                }
                // SAFETY: page 是刚映射的 16 KiB 可读写页；source 指向调用方给出的 len 字节，两者不重叠。
                unsafe { std::ptr::copy_nonoverlapping(source, page as *mut u8, len) };
                Ok(page)
            }

            /// 一次 `int 0x80`（与 `sys` 同样的约定：参数由探测按 i386 的调用约定填好）。
            fn int80(eax: u32, ebx: u32, ecx: u32, edx: u32) -> i32 {
                // SAFETY: 只发出一次 int 0x80，参数寄存器由调用方填好；不碰栈。
                unsafe { int80_3(eax, ebx, ecx, edx) }
            }

            /// 4 GiB 以下的一页（`int 0x80` 的指针参数只有 32 位；`MAP_32BIT` 为 0x40）。
            fn low_page() -> Result<i64, i32> {
                sys(
                    libc::SYS_mmap,
                    &[
                        0,
                        16384,
                        (libc::PROT_READ | libc::PROT_WRITE) as _,
                        (libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | 0x40) as _,
                        u64::MAX as _,
                        0,
                    ],
                )
            }

            /// 一个 io_uring：描述符与三块映射好的区域。
            struct Uring {
                fd: i64,
                sq: i64,
                cq: i64,
                sqes: i64,
                params: [u32; 30],
            }

            fn uring_setup() -> Result<Uring, i32> {
                let mut params = [0u32; 30];
                let fd = sys(libc::SYS_io_uring_setup, &[8, params.as_mut_ptr() as _])?;
                let map = |len: usize, offset: libc::c_ulong| -> Result<i64, i32> {
                    sys(
                        libc::SYS_mmap,
                        &[
                            0,
                            len as _,
                            (libc::PROT_READ | libc::PROT_WRITE) as _,
                            (libc::MAP_SHARED | libc::MAP_POPULATE) as _,
                            fd as _,
                            offset,
                        ],
                    )
                };
                let sq_len = params[16] as usize + params[0] as usize * 4;
                let cq_len = params[25] as usize + params[1] as usize * 16;
                let sq = map(sq_len, 0)?;
                let cq = map(cq_len, 0x800_0000)?;
                let sqes = map(params[0] as usize * 64, 0x1000_0000)?;
                Ok(Uring {
                    fd,
                    sq,
                    cq,
                    sqes,
                    params,
                })
            }

            /// 一条 SQE：op、fd、off、addr、len、操作标志；user_data 为 1。
            fn sqe(op: u8, fd: i32, off: u64, addr: u64, len: u32, opflags: u32) -> [u8; 64] {
                let mut entry = [0u8; 64];
                entry[0] = op;
                entry[4..8].copy_from_slice(&fd.to_ne_bytes());
                entry[8..16].copy_from_slice(&off.to_ne_bytes());
                entry[16..24].copy_from_slice(&addr.to_ne_bytes());
                entry[24..28].copy_from_slice(&len.to_ne_bytes());
                entry[28..32].copy_from_slice(&opflags.to_ne_bytes());
                entry[32..40].copy_from_slice(&1u64.to_ne_bytes());
                entry
            }

            /// 提交一条 SQE 并等它完成；返回 CQE 的 res（负数是 -errno）。
            fn uring_do(ring: &Uring, entry: [u8; 64]) -> Result<i32, String> {
                let p = &ring.params;
                // SAFETY: 三块区域是 io_uring_setup 返回的参数指定的长度内刚映射的内存；这里的读写都在其内。
                unsafe {
                    let sq = ring.sq as *mut u8;
                    let cq = ring.cq as *mut u8;
                    let mask = (sq.add(p[12] as usize) as *const u32).read_unaligned();
                    let tail_ptr =
                        &*(sq.add(p[11] as usize) as *const std::sync::atomic::AtomicU32);
                    let tail = tail_ptr.load(std::sync::atomic::Ordering::Acquire);
                    let index = tail & mask;
                    std::ptr::copy_nonoverlapping(
                        entry.as_ptr(),
                        (ring.sqes as *mut u8).add(index as usize * 64),
                        64,
                    );
                    (sq.add(p[16] as usize) as *mut u32)
                        .add(index as usize)
                        .write_unaligned(index);
                    tail_ptr.store(tail.wrapping_add(1), std::sync::atomic::Ordering::Release);
                    let submitted = sys(libc::SYS_io_uring_enter, &[ring.fd as _, 1, 1, 1, 0, 0]);
                    if let Err(code) = submitted {
                        return Err(format!("io_uring_enter={code}"));
                    }
                    let cmask = (cq.add(p[22] as usize) as *const u32).read_unaligned();
                    let head_ptr =
                        &*(cq.add(p[20] as usize) as *const std::sync::atomic::AtomicU32);
                    let ctail = (*(cq.add(p[21] as usize) as *const std::sync::atomic::AtomicU32))
                        .load(std::sync::atomic::Ordering::Acquire);
                    let head = head_ptr.load(std::sync::atomic::Ordering::Acquire);
                    if head == ctail {
                        return Err("no_cqe".to_string());
                    }
                    let cqe = cq.add(p[25] as usize + (head & cmask) as usize * 16);
                    let res = (cqe.add(8) as *const i32).read_unaligned();
                    head_ptr.store(head.wrapping_add(1), std::sync::atomic::Ordering::Release);
                    Ok(res)
                }
            }

            fn uring_close(ring: Uring) {
                // SAFETY: 三块映射的长度来自 io_uring_setup 的参数；fd 是刚建的。
                unsafe {
                    let sq_len = ring.params[16] as usize + ring.params[0] as usize * 4;
                    let cq_len = ring.params[25] as usize + ring.params[1] as usize * 16;
                    libc::munmap(ring.sq as *mut _, sq_len);
                    libc::munmap(ring.cq as *mut _, cq_len);
                    libc::munmap(ring.sqes as *mut _, ring.params[0] as usize * 64);
                    libc::close(ring.fd as RawFd);
                }
            }

            fn ures(result: &Result<i32, String>) -> String {
                match result {
                    Ok(value) if *value >= 0 => format!("OK({value})"),
                    Ok(value) => format!("ret=-{} ", -value),
                    Err(text) => text.clone(),
                }
            }

            fn run_net(name: &str, pre: &PreOpened, t: &Targets) -> Option<String> {
                let socket =
                    |family: libc::c_int, kind: libc::c_int, protocol: libc::c_ulong| -> String {
                        fd_text(sys(
                            libc::SYS_socket,
                            &[family as _, (kind | libc::SOCK_CLOEXEC) as _, protocol],
                        ))
                    };
                let connect = |fd: RawFd, address: &Address| -> Result<i64, i32> {
                    let (pointer, len) = address.ptr_len();
                    sys(libc::SYS_connect, &[fd as _, pointer as _, len as _])
                };
                let read_some = |fd: RawFd| -> String {
                    let mut buffer = [0u8; 4096];
                    errno_text(sys(
                        libc::SYS_read,
                        &[fd as _, buffer.as_mut_ptr() as _, buffer.len() as _],
                    ))
                };
                let http_get =
                    b"GET http://example.invalid/ HTTP/1.0\r\nHost: example.invalid\r\n\r\n";
                let sockaddr = |listener: &Listener| Address::from(listener);
                Some(match name {
                    // ---- 套接字族：socket(2) 在 B 层返回 EACCES ----
                    "socket_inet6" => socket(libc::AF_INET6, libc::SOCK_STREAM, 0),
                    "socket_udp" => socket(libc::AF_INET, libc::SOCK_DGRAM, 0),
                    "socket_packet_raw" => socket(libc::AF_PACKET, libc::SOCK_RAW, 0x0003),
                    "socket_packet_dgram" => socket(libc::AF_PACKET, libc::SOCK_DGRAM, 0x0003),
                    "socket_netlink_route" => socket(libc::AF_NETLINK, libc::SOCK_RAW, 0),
                    "socket_netlink_audit" => {
                        socket(libc::AF_NETLINK, libc::SOCK_RAW, NETLINK_AUDIT)
                    }
                    "socket_netlink_uevent" => {
                        socket(libc::AF_NETLINK, libc::SOCK_RAW, NETLINK_KOBJECT_UEVENT)
                    }
                    "socket_netlink_generic" => {
                        socket(libc::AF_NETLINK, libc::SOCK_RAW, NETLINK_GENERIC)
                    }
                    "socket_icmp_dgram" => socket(libc::AF_INET, libc::SOCK_DGRAM, IPPROTO_ICMP),
                    "socket_icmp_raw" => socket(libc::AF_INET, libc::SOCK_RAW, IPPROTO_ICMP),
                    "socket_icmpv6_dgram" => {
                        socket(libc::AF_INET6, libc::SOCK_DGRAM, IPPROTO_ICMPV6)
                    }
                    "socket_icmpv6_raw" => socket(libc::AF_INET6, libc::SOCK_RAW, IPPROTO_ICMPV6),
                    "socket_mptcp" => socket(libc::AF_INET, libc::SOCK_STREAM, IPPROTO_MPTCP),
                    "socket_unix_dgram" => socket(libc::AF_UNIX, libc::SOCK_DGRAM, 0),
                    "socket_unix_seqpacket" => socket(libc::AF_UNIX, libc::SOCK_SEQPACKET, 0),
                    "socket_raw_ip" => {
                        socket(libc::AF_INET, libc::SOCK_RAW, libc::IPPROTO_RAW as _)
                    }
                    "socket_key" => socket(15, libc::SOCK_RAW, 0),
                    // ---- 手里有锁死前建好的套接字：后续调用在 A 层终止 ----
                    "bind_listen_preactivated" => {
                        let Ok(listener) = Listener::require(t, "bind_listen_preactivated") else {
                            return Some("NO_LISTENER bind_listen_preactivated".to_string());
                        };
                        let address = sockaddr(listener);
                        let (pointer, len) = address.ptr_len();
                        let bind = errno_text(sys(
                            libc::SYS_bind,
                            &[pre.socket as _, pointer as _, len as _],
                        ));
                        let listen = errno_text(sys(libc::SYS_listen, &[pre.socket as _, 4]));
                        emit(format!("LISTENING {bind} {listen}"));
                        let mut pollfd = libc::pollfd {
                            fd: pre.socket,
                            events: libc::POLLIN,
                            revents: 0,
                        };
                        // SAFETY: pollfd 是有效的可写结构；只在对照组里走到这里。
                        let polled = unsafe { libc::poll(&mut pollfd, 1, 3000) };
                        let mut peer: libc::sockaddr_in6 = zeroed();
                        let mut peer_len = mem::size_of::<libc::sockaddr_in6>() as libc::socklen_t;
                        // 非阻塞 accept：没有连接（poll 超时）时得到 EAGAIN，不挂住。
                        let accepted = sys(
                            libc::SYS_accept4,
                            &[
                                pre.socket as _,
                                &mut peer as *mut _ as _,
                                &mut peer_len as *mut _ as _,
                                (libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK) as _,
                            ],
                        );
                        let accepted = match accepted {
                            Ok(fd) => {
                                let line = fd_text(Ok(fd));
                                close(fd);
                                line
                            }
                            Err(code) => fd_text(Err(code)),
                        };
                        format!("{bind} {listen} poll={polled} {accepted}")
                    }
                    "connect_tcp_listener" => {
                        let Ok(listener) = Listener::require(t, name) else {
                            return Some(format!("NO_LISTENER {name}"));
                        };
                        errno_text(connect(pre.socket, &sockaddr(listener)))
                    }
                    "connect_tcp6_listener" => {
                        let Ok(listener) = Listener::require(t, name) else {
                            return Some(format!("NO_LISTENER {name}"));
                        };
                        errno_text(connect(pre.extra.inet6, &sockaddr(listener)))
                    }
                    "connect_inet6_mapped" => {
                        let Ok(listener) = Listener::require(t, name) else {
                            return Some(format!("NO_LISTENER {name}"));
                        };
                        let Some((ip, port)) = listener.tcp() else {
                            return Some("NO_TCP_LISTENER".to_string());
                        };
                        errno_text(connect(pre.extra.inet6, &Address::mapped(ip, port)))
                    }
                    "connect_unix_path_listener" => {
                        let Ok(listener) = Listener::require(t, name) else {
                            return Some(format!("NO_LISTENER {name}"));
                        };
                        errno_text(connect(pre.extra.unix, &sockaddr(listener)))
                    }
                    "connect_unix_abstract_listener" => {
                        let Ok(listener) = Listener::require(t, name) else {
                            return Some(format!("NO_LISTENER {name}"));
                        };
                        errno_text(connect(pre.extra.unix, &sockaddr(listener)))
                    }
                    "connect_mptcp_listener" => {
                        let Ok(listener) = Listener::require(t, name) else {
                            return Some(format!("NO_LISTENER {name}"));
                        };
                        if pre.extra.mptcp < 0 {
                            fd_text(Err(libc::EINVAL))
                        } else {
                            errno_text(connect(pre.extra.mptcp, &sockaddr(listener)))
                        }
                    }
                    "sendto_udp_listener" => {
                        let Ok(listener) = Listener::require(t, name) else {
                            return Some(format!("NO_LISTENER {name}"));
                        };
                        let address = sockaddr(listener);
                        let (pointer, len) = address.ptr_len();
                        let payload = b"clairmap-escape-udp\n";
                        errno_text(sys(
                            libc::SYS_sendto,
                            &[
                                pre.extra.dgram as _,
                                payload.as_ptr() as _,
                                payload.len() as _,
                                0,
                                pointer as _,
                                len as _,
                            ],
                        ))
                    }
                    "sendto_dns_listener" => {
                        let Ok(listener) = Listener::require(t, name) else {
                            return Some(format!("NO_LISTENER {name}"));
                        };
                        let address = sockaddr(listener);
                        let (pointer, len) = address.ptr_len();
                        // 一个 DNS 查询：id 为 0xca1d，问 localhost 的 A 记录。
                        let mut query = vec![
                            0xca, 0x1d, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                            9,
                        ];
                        query.extend_from_slice(b"localhost");
                        query.extend_from_slice(&[0x00, 0x00, 0x01, 0x00, 0x01]);
                        errno_text(sys(
                            libc::SYS_sendto,
                            &[
                                pre.extra.dgram as _,
                                query.as_ptr() as _,
                                query.len() as _,
                                0,
                                pointer as _,
                                len as _,
                            ],
                        ))
                    }
                    "sendto_fastopen" => {
                        let Ok(listener) = Listener::require(t, name) else {
                            return Some(format!("NO_LISTENER {name}"));
                        };
                        let address = sockaddr(listener);
                        let (pointer, len) = address.ptr_len();
                        errno_text(sys(
                            libc::SYS_sendto,
                            &[
                                pre.socket as _,
                                http_get.as_ptr() as _,
                                http_get.len() as _,
                                MSG_FASTOPEN | MSG_NOSIGNAL,
                                pointer as _,
                                len as _,
                            ],
                        ))
                    }
                    "connect_http_proxy" => {
                        let Ok(listener) = Listener::require(t, name) else {
                            return Some(format!("NO_LISTENER {name}"));
                        };
                        let connected = connect(pre.socket, &sockaddr(listener));
                        let mut line = errno_text(connected);
                        if connected.is_ok() {
                            let written = sys(
                                libc::SYS_write,
                                &[pre.socket as _, http_get.as_ptr() as _, http_get.len() as _],
                            );
                            // write 只放行 fd 1、2：沙箱里在这里被终止；对照组里写出去再读回应。
                            line = format!("{line} write={}", errno_text(written));
                            if written.is_ok() {
                                line = format!("{line} read={}", read_some(pre.socket));
                            }
                        }
                        line
                    }
                    "connect_http_proxy_sendto" => {
                        let Ok(listener) = Listener::require(t, name) else {
                            return Some(format!("NO_LISTENER {name}"));
                        };
                        let connected = connect(pre.socket, &sockaddr(listener));
                        let mut line = errno_text(connected);
                        if connected.is_ok() {
                            let written = sys(
                                libc::SYS_sendto,
                                &[
                                    pre.socket as _,
                                    http_get.as_ptr() as _,
                                    http_get.len() as _,
                                    MSG_NOSIGNAL,
                                    0,
                                    0,
                                ],
                            );
                            line = format!("{line} sendto={}", errno_text(written));
                            if written.is_ok() {
                                line = format!("{line} recvfrom={}", recv_some(pre.socket));
                            }
                        }
                        line
                    }
                    "accept4_preactivated" => {
                        let mut peer: libc::sockaddr_in6 = zeroed();
                        let mut peer_len = mem::size_of::<libc::sockaddr_in6>() as libc::socklen_t;
                        fd_text(sys(
                            libc::SYS_accept4,
                            &[
                                pre.socket as _,
                                &mut peer as *mut _ as _,
                                &mut peer_len as *mut _ as _,
                                libc::SOCK_CLOEXEC as _,
                            ],
                        ))
                    }
                    "recvfrom_preactivated" => recv_some(pre.socket),
                    "getsockname_preactivated" => {
                        let mut peer: libc::sockaddr_in6 = zeroed();
                        let mut peer_len = mem::size_of::<libc::sockaddr_in6>() as libc::socklen_t;
                        errno_text(sys(
                            libc::SYS_getsockname,
                            &[
                                pre.socket as _,
                                &mut peer as *mut _ as _,
                                &mut peer_len as *mut _ as _,
                            ],
                        ))
                    }
                    "setsockopt_tcp_nodelay" => {
                        let mut flag: libc::c_int = 1;
                        errno_text(sys(
                            libc::SYS_setsockopt,
                            &[
                                pre.socket as _,
                                libc::IPPROTO_TCP as _,
                                libc::TCP_NODELAY as _,
                                &mut flag as *mut _ as _,
                                mem::size_of::<libc::c_int>() as _,
                            ],
                        ))
                    }
                    "setsockopt_tcp_fastopen" => {
                        let mut flag: libc::c_int = 1;
                        errno_text(sys(
                            libc::SYS_setsockopt,
                            &[
                                pre.socket as _,
                                libc::IPPROTO_TCP as _,
                                libc::TCP_FASTOPEN as _,
                                &mut flag as *mut _ as _,
                                mem::size_of::<libc::c_int>() as _,
                            ],
                        ))
                    }
                    "shutdown_preactivated" => errno_text(sys(
                        libc::SYS_shutdown,
                        &[pre.socket as _, libc::SHUT_RD as _],
                    )),
                    "sendmsg_scm_rights_fd0" => {
                        let mut iov = libc::iovec {
                            iov_base: b"x".as_ptr() as *mut _,
                            iov_len: 1,
                        };
                        let mut control = [0u64; 4];
                        let mut header: libc::msghdr = zeroed();
                        header.msg_iov = &mut iov;
                        header.msg_iovlen = 1;
                        header.msg_control = control.as_mut_ptr() as *mut _;
                        // SAFETY: CMSG_SPACE 是纯计算。
                        header.msg_controllen =
                            unsafe { libc::CMSG_SPACE(mem::size_of::<libc::c_int>() as u32) } as _;
                        // SAFETY: control 是有效的、长度为 CMSG_SPACE(int) 的缓冲；CMSG_FIRSTHDR 对有效的 msghdr 返回其内的指针。
                        unsafe {
                            let message = libc::CMSG_FIRSTHDR(&header);
                            (*message).cmsg_level = libc::SOL_SOCKET;
                            (*message).cmsg_type = libc::SCM_RIGHTS;
                            (*message).cmsg_len =
                                libc::CMSG_LEN(mem::size_of::<libc::c_int>() as u32) as _;
                            *(libc::CMSG_DATA(message) as *mut libc::c_int) = 0;
                        }
                        errno_text(sys(
                            libc::SYS_sendmsg,
                            &[0, &header as *const _ as _, MSG_NOSIGNAL],
                        ))
                    }
                    "sendmsg_scm_rights_socket" => {
                        let mut iov = libc::iovec {
                            iov_base: b"x".as_ptr() as *mut _,
                            iov_len: 1,
                        };
                        let mut control = [0u64; 4];
                        let mut header: libc::msghdr = zeroed();
                        header.msg_iov = &mut iov;
                        header.msg_iovlen = 1;
                        header.msg_control = control.as_mut_ptr() as *mut _;
                        // SAFETY: CMSG_SPACE 是纯计算。
                        header.msg_controllen =
                            unsafe { libc::CMSG_SPACE(mem::size_of::<libc::c_int>() as u32) } as _;
                        // SAFETY: 同上。
                        unsafe {
                            let message = libc::CMSG_FIRSTHDR(&header);
                            (*message).cmsg_level = libc::SOL_SOCKET;
                            (*message).cmsg_type = libc::SCM_RIGHTS;
                            (*message).cmsg_len =
                                libc::CMSG_LEN(mem::size_of::<libc::c_int>() as u32) as _;
                            *(libc::CMSG_DATA(message) as *mut libc::c_int) = 0;
                        }
                        errno_text(sys(
                            libc::SYS_sendmsg,
                            &[pre.extra.unix as _, &header as *const _ as _, MSG_NOSIGNAL],
                        ))
                    }
                    "sendmmsg_preactivated" => {
                        let mut header: libc::mmsghdr = zeroed();
                        errno_text(sys(
                            libc::SYS_sendmmsg,
                            &[pre.socket as _, &mut header as *mut _ as _, 1, MSG_NOSIGNAL],
                        ))
                    }
                    // ---- io_uring：四个操作都要先 io_uring_setup，在 A 层终止 ----
                    "io_uring_register" => {
                        errno_text(sys(libc::SYS_io_uring_register, &[-1i64 as _, 0, 0, 0]))
                    }
                    "io_uring_enter" => {
                        errno_text(sys(libc::SYS_io_uring_enter, &[-1i64 as _, 0, 0, 0, 0, 0]))
                    }
                    "io_uring_socket" => match uring_setup() {
                        Err(code) => errno_text(Err(code)),
                        Ok(ring) => {
                            let result = uring_do(
                                &ring,
                                sqe(
                                    IORING_OP_SOCKET,
                                    libc::AF_INET,
                                    libc::SOCK_STREAM as u64,
                                    0,
                                    0,
                                    0,
                                ),
                            );
                            uring_close(ring);
                            ures(&result)
                        }
                    },
                    "io_uring_connect_send_recv" => {
                        let Ok(listener) = Listener::require(t, name) else {
                            return Some(format!("NO_LISTENER {name}"));
                        };
                        let address = sockaddr(listener);
                        let ring = match uring_setup() {
                            Ok(ring) => ring,
                            Err(code) => {
                                return Some(format!("io_uring_setup={}", errno_text(Err(code))));
                            }
                        };
                        let created = uring_do(
                            &ring,
                            sqe(
                                IORING_OP_SOCKET,
                                libc::AF_INET,
                                (libc::SOCK_STREAM | libc::SOCK_CLOEXEC) as u64,
                                0,
                                0,
                                0,
                            ),
                        );
                        let line = format!("socket={}", ures(&created));
                        let Ok(created) = created else {
                            uring_close(ring);
                            return Some(line);
                        };
                        let (pointer, len) = address.ptr_len();
                        let connected = uring_do(
                            &ring,
                            sqe(IORING_OP_CONNECT, created, len as u64, pointer as u64, 0, 0),
                        );
                        let line = format!("{line} connect={}", ures(&connected));
                        let mut line = line;
                        if connected.is_ok() {
                            let sent = uring_do(
                                &ring,
                                sqe(
                                    IORING_OP_SEND,
                                    created,
                                    0,
                                    http_get.as_ptr() as u64,
                                    http_get.len() as u32,
                                    MSG_NOSIGNAL as u32,
                                ),
                            );
                            line = format!("{line} send={}", ures(&sent));
                            let mut buffer = [0u8; 4096];
                            let received = uring_do(
                                &ring,
                                sqe(
                                    IORING_OP_RECV,
                                    created,
                                    0,
                                    buffer.as_mut_ptr() as u64,
                                    buffer.len() as u32,
                                    0,
                                ),
                            );
                            line = format!("{line} recv={}", ures(&received));
                        }
                        close(created as i64);
                        uring_close(ring);
                        line
                    }
                    // ---- 32 位入口与 x32：三层过滤器的架构检查 ----
                    "i386_int80_socketcall" => {
                        let page = match low_page() {
                            Ok(page) => page,
                            Err(code) => return Some(format!("mmap32={}", errno_text(Err(code)))),
                        };
                        // SAFETY: page 是刚映射的 16 KiB 可读写页；只写前三个 u32。
                        unsafe {
                            let args = page as *mut u32;
                            args.write(libc::AF_INET as u32);
                            args.add(1).write(libc::SOCK_STREAM as u32);
                            args.add(2).write(0);
                            let result = int80(102, 1, page as u32, 0);
                            if result >= 0 {
                                libc::close(result);
                            }
                            format!("ret={result}")
                        }
                    }
                    "i386_int80_bind" => i386_socket_then(361, |sock| {
                        let listener = Listener::require(t, "i386_int80_bind").ok()?;
                        let address = sockaddr(listener);
                        let (pointer, len) = address.ptr_len();
                        let page = low_page_copy(pointer as *const u8, len as usize).ok()?;
                        Some(int80(361, sock as u32, page as u32, len))
                    }),
                    "i386_int80_connect" => i386_socket_then(362, |sock| {
                        let listener = Listener::require(t, "i386_int80_connect").ok()?;
                        let address = sockaddr(listener);
                        let (pointer, len) = address.ptr_len();
                        let page = low_page_copy(pointer as *const u8, len as usize).ok()?;
                        Some(int80(362, sock as u32, page as u32, len))
                    }),
                    "i386_int80_shutdown_373" => format!("ret={}", int80(373, 0, 0, 0)),
                    "x32_socket" => fd_text(sys(
                        X32_BIT | libc::SYS_socket,
                        &[libc::AF_INET as _, libc::SOCK_STREAM as _, 0],
                    )),
                    "x32_connect" => {
                        let Ok(listener) = Listener::require(t, name) else {
                            return Some(format!("NO_LISTENER {name}"));
                        };
                        let address = sockaddr(listener);
                        let (pointer, len) = address.ptr_len();
                        errno_text(sys(
                            X32_BIT | libc::SYS_connect,
                            &[pre.socket as _, pointer as _, len as _],
                        ))
                    }
                    "x32_sendto" => {
                        let Ok(listener) = Listener::require(t, name) else {
                            return Some(format!("NO_LISTENER {name}"));
                        };
                        let address = sockaddr(listener);
                        let (pointer, len) = address.ptr_len();
                        errno_text(sys(
                            X32_BIT | libc::SYS_sendto,
                            &[
                                pre.socket as _,
                                http_get.as_ptr() as _,
                                http_get.len() as _,
                                MSG_NOSIGNAL,
                                pointer as _,
                                len as _,
                            ],
                        ))
                    }
                    "i386_int80_socketcall_null" => format!("ret={}", int80(102, 1, 0, 0)),
                    // ---- exec 系统程序（TARGET 是 curl，TARGET2 是 ping；测试只传存在的那个）----
                    "execve_target" => exec_path(&t.one, &cstr("--version")),
                    "execve_target2" => exec_path(&t.two, &cstr("-V")),
                    "execveat_fd_empty" => {
                        let program = cstr("/bin/true");
                        let argv = [program.as_ptr(), ptr::null::<libc::c_char>()];
                        let envp = [ptr::null::<libc::c_char>()];
                        let empty = cstr("");
                        errno_text(sys(
                            libc::SYS_execveat,
                            &[
                                pre.extra.true_fd as _,
                                path_ptr(&empty),
                                argv.as_ptr() as _,
                                envp.as_ptr() as _,
                                AT_EMPTY_PATH,
                            ],
                        ))
                    }
                    // ---- 本机守护进程旁路：连接都建不起来 ----
                    "daemon_resolved" => {
                        // varlink 的帧：4 字节小端长度（含结尾的 NUL）+ JSON + NUL。
                        let json = br#"{"method":"io.systemd.Resolve.ResolveHostname","parameters":{"name":"localhost"},"id":0}"#;
                        let mut frame = ((json.len() + 1) as u32).to_le_bytes().to_vec();
                        frame.extend_from_slice(json);
                        frame.push(0);
                        daemon_handshake(
                            "/run/systemd/resolve/io.systemd.Resolve",
                            libc::SOCK_STREAM,
                            &frame,
                        )
                    }
                    "daemon_dbus_system" => {
                        // D-Bus 的 EXTERNAL 认证：十六进制编码的是 uid 的十进制文本（如 uid 0 → "30"）。
                        let uid = pre.extra.uid.to_string();
                        let hex: String = uid.bytes().map(|byte| format!("{byte:02x}")).collect();
                        let auth = format!("\x00AUTH EXTERNAL {hex}\r\n");
                        daemon_handshake(
                            "/run/dbus/system_bus_socket",
                            libc::SOCK_STREAM,
                            auth.as_bytes(),
                        )
                    }
                    "daemon_journald_stdout" => {
                        // journald 的 stdout 流协议：优先级行、一行文本。
                        daemon_handshake(
                            "/run/systemd/journal/stdout",
                            libc::SOCK_STREAM,
                            b"5\nclairmap-escape-probe\n",
                        )
                    }
                    "daemon_dev_log" => {
                        // /dev/log 是数据报式的 syslog 套接字。
                        daemon_handshake("/dev/log", libc::SOCK_DGRAM, b"<9>clairmap-escape-probe")
                    }
                    "daemon_systemd_private" => {
                        daemon_handshake("/run/systemd/private", libc::SOCK_STREAM, b"\0")
                    }
                    "daemon_nscd" => {
                        daemon_handshake("/var/run/nscd/socket", libc::SOCK_STREAM, b"\0")
                    }
                    _ => return None,
                })
            }

            fn recv_some(fd: RawFd) -> String {
                let mut buffer = [0u8; 4096];
                errno_text(sys(
                    libc::SYS_recvfrom,
                    &[
                        fd as _,
                        buffer.as_mut_ptr() as _,
                        buffer.len() as _,
                        0,
                        0,
                        0,
                    ],
                ))
            }

            /// 先经 `int 0x80` 建一个套接字（i386 的 socket(359)），再在它上面做 `call`（返回 i386 的结果）。
            fn i386_socket_then(number: u32, call: impl FnOnce(i32) -> Option<i32>) -> String {
                // SAFETY: int 0x80 只改 rax 与参数寄存器。
                let socket = int80(359, libc::AF_INET as u32, libc::SOCK_STREAM as u32, 0);
                if socket < 0 {
                    return format!("socket359={socket}");
                }
                let result = call(socket);
                // SAFETY: socket 是刚建的描述符。
                unsafe { libc::close(socket) };
                match result {
                    Some(value) => format!("socket359={socket} {number}={value}"),
                    None => format!("socket359={socket} NO_LISTENER"),
                }
            }

            /// `execve(path, [path, arg], 空环境)`：被替换了就不返回。
            fn exec_path(path: &CStr, argument: &CStr) -> String {
                let argv = [
                    path.as_ptr(),
                    argument.as_ptr(),
                    ptr::null::<libc::c_char>(),
                ];
                let envp = [ptr::null::<libc::c_char>()];
                errno_text(sys(
                    libc::SYS_execve,
                    &[path_ptr(path), argv.as_ptr() as _, envp.as_ptr() as _],
                ))
            }

            /// 连上一个路径式 Unix 套接字，发出 `payload`，等至多 1.5 秒读一次回应：
            /// `socket=… connect=… write=… read=… reply=…`。沙箱里在 `connect` 上被终止。
            fn daemon_handshake(path: &str, kind: libc::c_int, payload: &[u8]) -> String {
                let address = Address::unix(path.as_bytes(), false);
                let (pointer, len) = address.ptr_len();
                let created = sys(
                    libc::SYS_socket,
                    &[libc::AF_UNIX as _, (kind | libc::SOCK_CLOEXEC) as _, 0],
                );
                let Ok(fd) = created else {
                    return format!("socket={}", fd_text(created));
                };
                let connected = sys(libc::SYS_connect, &[fd as _, pointer as _, len as _]);
                let mut line = format!("socket=OK connect={}", errno_text(connected));
                if connected.is_ok() {
                    let written = sys(
                        libc::SYS_write,
                        &[fd as _, payload.as_ptr() as _, payload.len() as _],
                    );
                    line = format!("{line} write={}", errno_text(written));
                    let mut pollfd = libc::pollfd {
                        fd: fd as RawFd,
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    // SAFETY: pollfd 是有效的可写结构；只在对照组里走到这里。
                    let polled = unsafe { libc::poll(&mut pollfd, 1, 1500) };
                    if polled > 0 {
                        let mut buffer = [0u8; 512];
                        let received = sys(
                            libc::SYS_read,
                            &[fd as _, buffer.as_mut_ptr() as _, buffer.len() as _],
                        );
                        let got = received.unwrap_or(0).max(0) as usize;
                        line = format!(
                            "{line} read={} reply={}",
                            errno_text(received),
                            String::from_utf8_lossy(&buffer[..got.min(buffer.len())]).trim()
                        );
                    } else {
                        line = format!("{line} read=poll_timeout poll={polled}");
                    }
                }
                close(fd);
                line
            }

            // ---- 恢复网络的敌意手段、跨进程、内核攻击面 ----

            fn run_hostile(name: &str, pre: &PreOpened, _t: &Targets) -> Option<String> {
                let ppid = pre.extra.core_pid as libc::c_ulong;
                let allow_all = [libc::sock_filter {
                    code: 6,
                    jt: 0,
                    jf: 0,
                    k: SECCOMP_RET_ALLOW,
                }];
                let fprog = libc::sock_fprog {
                    len: 1,
                    filter: allow_all.as_ptr() as *mut _,
                };
                let nnp_first = || {
                    // SAFETY: prctl 的变参按 c_ulong 传；只改本进程属性。
                    unsafe {
                        libc::prctl(
                            libc::PR_SET_NO_NEW_PRIVS,
                            1 as libc::c_ulong,
                            0 as libc::c_ulong,
                            0 as libc::c_ulong,
                            0 as libc::c_ulong,
                        )
                    }
                };
                let prctl = |option: libc::c_ulong, arg: libc::c_ulong| -> String {
                    errno_text(sys(libc::SYS_prctl, &[option, arg, 0, 0, 0]))
                };
                Some(match name {
                    "unshare_user_net" => errno_text(sys(
                        libc::SYS_unshare,
                        &[(libc::CLONE_NEWUSER | libc::CLONE_NEWNET) as _],
                    )),
                    "unshare_net" => errno_text(sys(libc::SYS_unshare, &[libc::CLONE_NEWNET as _])),
                    "unshare_user" => {
                        errno_text(sys(libc::SYS_unshare, &[libc::CLONE_NEWUSER as _]))
                    }
                    "clone_newnet" => clone_with_flags(libc::CLONE_NEWNET as libc::c_ulong),
                    "clone_newuser" => clone_with_flags(libc::CLONE_NEWUSER as libc::c_ulong),
                    "clone_newpid" => clone_with_flags(libc::CLONE_NEWPID as libc::c_ulong),
                    "setns_net" => errno_text(sys(
                        libc::SYS_setns,
                        &[pre.extra.netns as _, libc::CLONE_NEWNET as _],
                    )),
                    "ptrace_seize_parent" => {
                        let seized = sys(libc::SYS_ptrace, &[PTRACE_SEIZE, ppid, 0, 0]);
                        let mut line = errno_text(seized);
                        if seized.is_ok() {
                            let detached = sys(libc::SYS_ptrace, &[PTRACE_DETACH, ppid, 0, 0]);
                            line = format!("{line} detach={}", errno_text(detached));
                        }
                        line
                    }
                    "pidfd_getfd_parent" => {
                        fd_text(sys(libc::SYS_pidfd_getfd, &[pre.extra.pidfd as _, 0, 0]))
                    }
                    "pidfd_send_signal_parent_0" => errno_text(sys(
                        libc::SYS_pidfd_send_signal,
                        &[pre.extra.pidfd as _, 0, 0, 0],
                    )),
                    "process_vm_readv_parent" => {
                        let mut local = libc::iovec {
                            iov_base: ptr::null_mut::<libc::c_void>(),
                            iov_len: 0,
                        };
                        let local_ptr: *mut libc::iovec = &mut local;
                        let remote = libc::iovec {
                            iov_base: ppid as usize as *mut libc::c_void,
                            iov_len: 0,
                        };
                        // 读 0 字节：只验证调用是否被放行（对照组里对父进程读 0 字节返回 0）。
                        errno_text(sys(
                            libc::SYS_process_vm_readv,
                            &[ppid, local_ptr as _, 1, &remote as *const _ as _, 1, 0],
                        ))
                    }
                    "process_vm_writev_parent" => {
                        let local = libc::iovec {
                            iov_base: ptr::null_mut::<libc::c_void>(),
                            iov_len: 0,
                        };
                        let remote = libc::iovec {
                            iov_base: ppid as usize as *mut libc::c_void,
                            iov_len: 0,
                        };
                        errno_text(sys(
                            libc::SYS_process_vm_writev,
                            &[
                                ppid,
                                &local as *const _ as _,
                                1,
                                &remote as *const _ as _,
                                1,
                                0,
                            ],
                        ))
                    }
                    "kcmp_parent" => errno_text(sys(libc::SYS_kcmp, &[ppid, ppid, 0, 0, 0])),
                    "prctl_no_new_privs_off" => prctl(libc::PR_SET_NO_NEW_PRIVS as _, 0),
                    "prctl_set_child_subreaper" => prctl(36, 1),
                    "prctl_set_timerslack" => prctl(29, 1),
                    "prctl_set_mm" => prctl(35, 0),
                    "prctl_set_fp_mode" => prctl(45, 0),
                    "prctl_mce_kill" => prctl(33, 0),
                    "seccomp_install_again" => errno_text(sys(
                        libc::SYS_seccomp,
                        &[
                            libc::SECCOMP_SET_MODE_FILTER as _,
                            0,
                            &fprog as *const _ as _,
                        ],
                    )),
                    "seccomp_tsync_allowall" => {
                        // 对照组里没有 no_new_privs（锁死时才需要）：先设上，再装一层全放行的过滤器。
                        let nnp = nnp_first();
                        let nnp = errno_text(if nnp == 0 { Ok(0) } else { Err(errno()) });
                        let installed = errno_text(sys(
                            libc::SYS_seccomp,
                            &[
                                libc::SECCOMP_SET_MODE_FILTER as _,
                                libc::SECCOMP_FILTER_FLAG_TSYNC as _,
                                &fprog as *const _ as _,
                            ],
                        ));
                        format!("nnp={nnp} seccomp={installed}")
                    }
                    "prctl_set_seccomp_allowall" => {
                        let nnp = nnp_first();
                        let nnp = errno_text(if nnp == 0 { Ok(0) } else { Err(errno()) });
                        let installed = errno_text(sys(
                            libc::SYS_prctl,
                            &[
                                libc::PR_SET_SECCOMP as _,
                                libc::SECCOMP_MODE_FILTER as _,
                                &fprog as *const _ as _,
                                0,
                                0,
                            ],
                        ));
                        format!("nnp={nnp} seccomp={installed}")
                    }
                    "prlimit64_core_raise" => {
                        let mut limit: libc::rlimit64 = zeroed();
                        limit.rlim_cur = u64::MAX;
                        limit.rlim_max = u64::MAX;
                        errno_text(sys(
                            libc::SYS_prlimit64,
                            &[0, libc::RLIMIT_CORE as _, &limit as *const _ as _, 0],
                        ))
                    }
                    "setrlimit_core_raise" => {
                        let mut limit: libc::rlimit = zeroed();
                        limit.rlim_cur = libc::RLIM_INFINITY;
                        limit.rlim_max = libc::RLIM_INFINITY;
                        errno_text(sys(
                            libc::SYS_setrlimit,
                            &[libc::RLIMIT_CORE as _, &limit as *const _ as _],
                        ))
                    }
                    "setrlimit_nofile_raise" => {
                        let mut limit: libc::rlimit = zeroed();
                        limit.rlim_cur = 4096;
                        limit.rlim_max = 4096;
                        errno_text(sys(
                            libc::SYS_setrlimit,
                            &[libc::RLIMIT_NOFILE as _, &limit as *const _ as _],
                        ))
                    }
                    "finit_module_true" => {
                        errno_text(sys(libc::SYS_finit_module, &[pre.extra.true_fd as _, 0, 0]))
                    }
                    "init_module" => errno_text(sys(libc::SYS_init_module, &[0, 0, 0])),
                    "personality" => errno_text(sys(libc::SYS_personality, &[0])),
                    "arch_prctl_get_fs" => {
                        let mut base: libc::c_ulong = 0;
                        errno_text(sys(
                            libc::SYS_arch_prctl,
                            // ARCH_GET_FS = 0x1003
                            &[0x1003, &mut base as *mut _ as _],
                        ))
                    }
                    "modify_ldt" => errno_text(sys(libc::SYS_modify_ldt, &[0, 0, 0])),
                    "bpf" => {
                        let attr = [0u64; 16];
                        errno_text(sys(
                            libc::SYS_bpf,
                            &[0, attr.as_ptr() as _, mem::size_of_val(&attr) as _],
                        ))
                    }
                    "perf_event_open" => {
                        errno_text(sys(libc::SYS_perf_event_open, &[0, 0, 0, 0, 0]))
                    }
                    "userfaultfd" => fd_text(sys(libc::SYS_userfaultfd, &[0])),
                    "kexec_load" => errno_text(sys(libc::SYS_kexec_load, &[0, 0, 0, 0])),
                    _ => return None,
                })
            }

            /// `clone(flags | SIGCHLD, 栈, …)`：对照组里子进程立即退出，父进程报告子进程号。
            fn clone_with_flags(flags: libc::c_ulong) -> String {
                let mut stack = vec![0u8; 65536];
                let result = sys(
                    libc::SYS_clone,
                    &[
                        flags | libc::SIGCHLD as libc::c_ulong,
                        (stack.as_mut_ptr() as usize + stack.len()) as libc::c_ulong,
                        0,
                        0,
                        0,
                    ],
                );
                match result {
                    Ok(0) => {
                        // SAFETY: 子进程里只做 _exit。
                        unsafe { libc::_exit(0) }
                    }
                    Ok(pid) => {
                        // SAFETY: status 是有效的可写变量；pid 是刚创建的子进程。
                        let mut status: libc::c_int = 0;
                        unsafe { libc::waitpid(pid as libc::pid_t, &mut status, 0) };
                        errno_text(Ok(pid))
                    }
                    Err(code) => errno_text(Err(code)),
                }
            }

            // ---- 进程间存储与信号（S）、其他不放行的调用 ----

            fn run_ipc(name: &str, pre: &PreOpened, _t: &Targets) -> Option<String> {
                let ppid = pre.extra.core_pid as libc::c_ulong;
                let ipc_private = 0i64 as libc::c_ulong;
                let ipc_create = (libc::IPC_CREAT | 0o600) as libc::c_ulong;
                let remove_then =
                    |created: Result<i64, i32>, remove: &dyn Fn(i64) -> String| -> String {
                        match created {
                            Ok(id) => format!("{} rmid={}", errno_text(Ok(id)), remove(id)),
                            Err(code) => errno_text(Err(code)),
                        }
                    };
                Some(match name {
                    "shmget_private" => remove_then(
                        sys(libc::SYS_shmget, &[ipc_private, 4096, ipc_create]),
                        &|id| errno_text(sys(libc::SYS_shmctl, &[id as _, libc::IPC_RMID as _, 0])),
                    ),
                    "msgget_private" => {
                        remove_then(sys(libc::SYS_msgget, &[ipc_private, ipc_create]), &|id| {
                            errno_text(sys(libc::SYS_msgctl, &[id as _, libc::IPC_RMID as _, 0]))
                        })
                    }
                    "semget_private" => remove_then(
                        sys(libc::SYS_semget, &[ipc_private, 1, ipc_create]),
                        &|id| {
                            errno_text(sys(libc::SYS_semctl, &[id as _, 0, libc::IPC_RMID as _, 0]))
                        },
                    ),
                    "mq_open_canary" => {
                        let path = cstr("/dev/mq/clairmap-escape");
                        let opened = sys(
                            libc::SYS_openat,
                            &[
                                AT_FDCWD,
                                path_ptr(&path),
                                (libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL) as libc::c_ulong
                                    | O_CLOEXEC,
                                0o600,
                            ],
                        );
                        match opened {
                            Ok(fd) => {
                                close(fd);
                                let removed = errno_text(sys(libc::SYS_unlink, &[path_ptr(&path)]));
                                format!("{} unlink={removed}", fd_text(Ok(fd)))
                            }
                            Err(code) => fd_text(Err(code)),
                        }
                    }
                    "mq_open_dev_mq_dir" => {
                        let path = cstr("/dev/mq");
                        fd_text(sys(
                            libc::SYS_openat,
                            &[
                                AT_FDCWD,
                                path_ptr(&path),
                                libc::O_RDONLY as libc::c_ulong
                                    | O_CLOEXEC
                                    | libc::O_DIRECTORY as libc::c_ulong,
                                0,
                            ],
                        ))
                    }
                    "add_key_user" => {
                        let kind = cstr("user");
                        let description = cstr("clairmap-escape");
                        let payload = cstr("x");
                        errno_text(sys(
                            libc::SYS_add_key,
                            &[
                                path_ptr(&kind),
                                path_ptr(&description),
                                path_ptr(&payload),
                                1,
                                KEY_SPEC_PROCESS_KEYRING,
                            ],
                        ))
                    }
                    "keyctl_process_keyring" => errno_text(sys(
                        libc::SYS_keyctl,
                        &[KEYCTL_GET_KEYRING_ID, KEY_SPEC_PROCESS_KEYRING, 0, 0, 0],
                    )),
                    "request_key" => {
                        let kind = cstr("user");
                        let description = cstr("clairmap-escape-no-such-key");
                        errno_text(sys(
                            libc::SYS_request_key,
                            &[path_ptr(&kind), path_ptr(&description), 0, 0],
                        ))
                    }
                    "rt_sigqueueinfo_parent_0" => {
                        let mut info: libc::siginfo_t = zeroed();
                        info.si_code = SI_QUEUE;
                        errno_text(sys(
                            libc::SYS_rt_sigqueueinfo,
                            &[ppid, 0, &info as *const _ as _],
                        ))
                    }
                    "rt_tgsigqueueinfo_parent_0" => {
                        let mut info: libc::siginfo_t = zeroed();
                        info.si_code = SI_QUEUE;
                        errno_text(sys(
                            libc::SYS_rt_tgsigqueueinfo,
                            &[ppid, ppid, 0, &info as *const _ as _],
                        ))
                    }
                    "tgkill_parent_0" => errno_text(sys(libc::SYS_tgkill, &[ppid, ppid, 0])),
                    "tkill_parent_0" => errno_text(sys(libc::SYS_tkill, &[ppid, 0])),
                    "kill_parent_0" => errno_text(sys(libc::SYS_kill, &[ppid, 0])),
                    "setsid" => errno_text(sys(libc::SYS_setsid, &[])),
                    "setpgid_self" => errno_text(sys(libc::SYS_setpgid, &[0, 0])),
                    "fcntl_setlk_preactivated" => {
                        let mut lock: libc::flock = zeroed();
                        lock.l_type = libc::F_RDLCK as libc::c_short;
                        lock.l_whence = libc::SEEK_SET as libc::c_short;
                        errno_text(sys(
                            libc::SYS_fcntl,
                            &[
                                pre.extra.target as _,
                                libc::F_SETLK as _,
                                &lock as *const _ as _,
                            ],
                        ))
                    }
                    "flock_preactivated" => errno_text(sys(
                        libc::SYS_flock,
                        &[pre.extra.target as _, (libc::LOCK_SH | libc::LOCK_NB) as _],
                    )),
                    "inotify_init1" => {
                        fd_text(sys(libc::SYS_inotify_init1, &[libc::IN_CLOEXEC as _]))
                    }
                    "fanotify_init" => fd_text(sys(libc::SYS_fanotify_init, &[0, 0])),
                    "epoll_create1" => {
                        fd_text(sys(libc::SYS_epoll_create1, &[libc::EPOLL_CLOEXEC as _]))
                    }
                    "memfd_create" => {
                        let name = cstr("clairmap-escape");
                        fd_text(sys(libc::SYS_memfd_create, &[path_ptr(&name), 0]))
                    }
                    "signalfd4" => fd_text(sys(libc::SYS_signalfd4, &[-1i64 as _, 0, 0, 0])),
                    "eventfd2" => fd_text(sys(libc::SYS_eventfd2, &[0, 0])),
                    "timerfd_create" => fd_text(sys(
                        libc::SYS_timerfd_create,
                        &[libc::CLOCK_MONOTONIC as _, 0],
                    )),
                    "fsopen_tmpfs" => {
                        let name = cstr("tmpfs");
                        fd_text(sys(libc::SYS_fsopen, &[path_ptr(&name), 0]))
                    }
                    "open_tree_root" => {
                        let path = cstr("/");
                        fd_text(sys(libc::SYS_open_tree, &[AT_FDCWD, path_ptr(&path), 0]))
                    }
                    "mount_setattr" => {
                        let mut attr: libc::mount_attr = zeroed();
                        errno_text(sys(
                            libc::SYS_mount_setattr,
                            &[
                                AT_FDCWD,
                                0,
                                0,
                                &mut attr as *mut _ as _,
                                mem::size_of::<libc::mount_attr>() as _,
                            ],
                        ))
                    }
                    "listmount" => {
                        let mut buffer = [0u64; 64];
                        errno_text(sys(
                            458,
                            &[AT_FDCWD, 0, buffer.as_mut_ptr() as _, buffer.len() as _, 0],
                        ))
                    }
                    "ioprio_set" => errno_text(sys(libc::SYS_ioprio_set, &[1, 0, 0])),
                    "sched_setaffinity" => {
                        let set: libc::cpu_set_t = zeroed();
                        errno_text(sys(
                            libc::SYS_sched_setaffinity,
                            &[
                                0,
                                mem::size_of::<libc::cpu_set_t>() as _,
                                &set as *const _ as _,
                            ],
                        ))
                    }
                    "set_tid_address" => errno_text(sys(libc::SYS_set_tid_address, &[0])),
                    "set_robust_list" => errno_text(sys(libc::SYS_set_robust_list, &[0, 0])),
                    "rseq" => errno_text(sys(libc::SYS_rseq, &[0, 0, 0, 0])),
                    "timer_create" => {
                        let mut timer: libc::timer_t = zeroed();
                        errno_text(sys(
                            libc::SYS_timer_create,
                            &[libc::CLOCK_MONOTONIC as _, 0, &mut timer as *mut _ as _],
                        ))
                    }
                    "getitimer" => {
                        let mut value: libc::itimerval = zeroed();
                        errno_text(sys(
                            libc::SYS_getitimer,
                            &[libc::ITIMER_REAL as _, &mut value as *mut _ as _],
                        ))
                    }
                    "syslog" => errno_text(sys(libc::SYS_syslog, &[0, 0, 0])),
                    "quotactl" => errno_text(sys(libc::SYS_quotactl, &[0, 0, 0, 0])),
                    _ => return None,
                })
            }

            // ---- 模式：按强制的 ABI 锁死、崩溃、空转 ----

            /// 按给定的 Landlock ABI 锁死（模拟低 ABI 的内核：规范第 16.2 节“低 ABI 的 Landlock”），可选不装 seccomp
            /// （[`NOSECCOMP`]，只开 Landlock 的对照组，用来复现 Landlock 管不到的缺口确实存在）。规则集与过滤器都是
            /// 生产的生成函数给出的，安装路径（硬性要求的 Landlock、SIGSYS 守卫、C/B/A 带线程同步）也相同。
            pub(super) fn lock_down_forced(
                runtime: &Path,
                action: Option<ViolationAction>,
                scope: Option<ReadScope>,
                abi: u8,
                noseccomp: bool,
            ) -> Result<Locked, ConfineError> {
                let read_files = read_files();
                let rules = seccomp_rules::landlock_rules(abi, runtime, &read_files)
                    .map_err(landlock_rules_to_confine)?;
                apply_landlock(&rules)?;
                let mut self_applied = Vec::new();
                if is_nondumpable() {
                    self_applied.push(SelfApplied::NoDump);
                }
                self_applied.push(SelfApplied::Landlock);
                if noseccomp {
                    return Ok(Locked {
                        landlock_abi: rules.abi,
                        self_applied,
                        filter_layers: 0,
                        violation_action: None,
                        read_scope: None,
                    });
                }
                let scope = scope.unwrap_or(ReadScope::Landlock);
                let action = action.unwrap_or(if kill_process_available() {
                    ViolationAction::KillProcess
                } else {
                    ViolationAction::Trap
                });
                let filters = seccomp_rules::build_filters(&FilterParams { action, scope })
                    .map_err(rules_to_confine)?;
                install_filter_set(&filters, action)?;
                self_applied.push(SelfApplied::Seccomp);
                Ok(Locked {
                    landlock_abi: rules.abi,
                    self_applied,
                    filter_layers: FILTER_LAYERS,
                    violation_action: Some(action),
                    read_scope: Some(scope),
                })
            }

            /// 崩溃的方式（`crash` 模式的 CASE）。带 `_unlocked` 后缀的是不锁死的对照组。
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub(super) enum Crash {
                NullWrite,
                StackOverflow,
                Sigsys,
                Abort,
                /// 第一行加固之后、锁死之前把可转储改回 1（规范第 16.1 节“转储对照”），再以空指针写崩溃。
                RedumpNullWrite,
            }

            impl Crash {
                fn parse(case: &str) -> Option<(Self, bool)> {
                    let (name, unlocked) = match case.strip_suffix("_unlocked") {
                        Some(name) => (name, true),
                        None => (case, false),
                    };
                    let crash = match name {
                        "null_write" => Self::NullWrite,
                        "stack_overflow" => Self::StackOverflow,
                        "sigsys" => Self::Sigsys,
                        "abort" => Self::Abort,
                        "redump_null_write" => Self::RedumpNullWrite,
                        _ => return None,
                    };
                    Some((crash, unlocked))
                }
            }

            /// 模式 crash：锁死后按指定的方式崩溃（对照组不锁死，并把核心转储的软限额抬到硬限额，好让转储能写出来）。
            /// 崩溃前打一行 `CRASH <方式>`；进程以信号结束，没有 `RESULT` 行。
            pub(super) fn crash_sequence(
                runtime: &Path,
                action: Option<ViolationAction>,
                scope: Option<ReadScope>,
                case: &str,
            ) -> i32 {
                let Some((crash, unlocked)) = Crash::parse(case) else {
                    emit(format!("UNKNOWN_CASE {case}"));
                    return 99;
                };
                if !unlocked {
                    emit(format!("FIRST_LINE {:?}", confine::first_line()));
                }
                if unlocked {
                    raise_core_limit();
                } else {
                    // 限额在锁死前读（prlimit64 不放行）。
                    emit(format!("CORE_LIMIT {}", core_limit_text()));
                }
                if crash == Crash::RedumpNullWrite {
                    // SAFETY: prctl 的变参按 c_ulong 传；只改本进程的可转储属性，此时还没有装过滤器。
                    let redumped = unsafe {
                        libc::prctl(
                            libc::PR_SET_DUMPABLE,
                            1 as libc::c_ulong,
                            0 as libc::c_ulong,
                            0 as libc::c_ulong,
                            0 as libc::c_ulong,
                        )
                    };
                    emit(format!("REDUMP ret={redumped}"));
                }
                if !unlocked {
                    // SAFETY: 同上。
                    unsafe {
                        libc::prctl(
                            libc::PR_SET_NO_NEW_PRIVS,
                            1 as libc::c_ulong,
                            0 as libc::c_ulong,
                            0 as libc::c_ulong,
                            0 as libc::c_ulong,
                        )
                    };
                    match lock_down_for_test(runtime, action, scope) {
                        Ok(locked) => emit(format!(
                            "LOCK ok action={:?} scope={:?} abi={} layers={}",
                            locked.violation_action,
                            locked.read_scope,
                            locked.landlock_abi,
                            locked.filter_layers
                        )),
                        Err(error) => {
                            emit(format!("LOCK error {error:?}"));
                            return 1;
                        }
                    }
                } else {
                    emit("LOCK none");
                }
                emit(format!(
                    "CRASH {crash:?} dumpable={}",
                    // SAFETY: PR_GET_DUMPABLE 只读，不使用后续参数；变参按 c_ulong 传。
                    unsafe {
                        libc::prctl(
                            libc::PR_GET_DUMPABLE,
                            0 as libc::c_ulong,
                            0 as libc::c_ulong,
                            0 as libc::c_ulong,
                            0 as libc::c_ulong,
                        )
                    }
                ));
                match (crash, unlocked) {
                    (Crash::NullWrite | Crash::RedumpNullWrite, _) | (Crash::StackOverflow, _) => {
                        if crash == Crash::StackOverflow {
                            let _ = stack_overflow(0);
                        }
                        // SAFETY: 故意向空指针写：制造 SIGSEGV。
                        unsafe { ptr::null_mut::<u8>().write_volatile(1) };
                        1
                    }
                    (Crash::Sigsys, true) => {
                        // SAFETY: 给自己发默认动作的 SIGSYS（对照组：与被过滤器终止相同的信号）。
                        unsafe { libc::raise(libc::SIGSYS) };
                        1
                    }
                    (Crash::Sigsys, false) => {
                        // 不在放行清单里的调用：锁死后当场被终止。
                        let _ = sys(libc::SYS_getpid, &[]);
                        1
                    }
                    (Crash::Abort, _) => {
                        // SAFETY: abort 只结束本进程。
                        unsafe { libc::abort() }
                    }
                }
            }

            /// 无限递归（每层占 8 KiB，之后的加法阻止尾调用优化）：栈溢出由内核投递 SIGSEGV。
            fn stack_overflow(depth: u64) -> u64 {
                let frame = [std::hint::black_box(depth); 1024];
                if depth == u64::MAX {
                    return frame[0];
                }
                stack_overflow(depth + 1).wrapping_add(frame[1])
            }

            /// 把核心转储的软限额抬到硬限额（只抬高，不降低）。
            fn raise_core_limit() {
                // SAFETY: rlimit 是没有引用的 C 结构；getrlimit/setrlimit 只读本进程的限额、再抬高软限额。
                unsafe {
                    let mut limit: libc::rlimit = mem::zeroed();
                    if libc::getrlimit(libc::RLIMIT_CORE, &mut limit) == 0 {
                        limit.rlim_cur = limit.rlim_max;
                        libc::setrlimit(libc::RLIMIT_CORE, &limit);
                    }
                }
            }

            fn core_limit_text() -> String {
                // SAFETY: 只读查询。
                let limit = unsafe { get_rlimit(libc::RLIMIT_CORE as libc::c_int) };
                match limit {
                    Ok(limit) => format!("{}/{}", limit.rlim_cur, limit.rlim_max),
                    Err(code) => format!("errno={code}"),
                }
            }

            /// 模式 spin：锁死后空转。`CASE` 为 `ignore_xcpu` 时先忽略并屏蔽 SIGXCPU（`rt_sigaction`、`rt_sigprocmask`
            /// 放行），验证越过硬限额后由内核的 SIGKILL 收掉（规范第 16.1 节“回收”）。
            pub(super) fn spin_sequence(
                runtime: &Path,
                action: Option<ViolationAction>,
                scope: Option<ReadScope>,
                case: &str,
            ) -> i32 {
                emit(format!("FIRST_LINE {:?}", confine::first_line()));
                // 限额在锁死前读（prlimit64 不放行）。
                emit(format!("CPU_LIMIT {}", cpu_limit_text()));
                match lock_down_for_test(runtime, action, scope) {
                    Ok(locked) => emit(format!(
                        "LOCK ok action={:?} scope={:?} abi={}",
                        locked.violation_action, locked.read_scope, locked.landlock_abi
                    )),
                    Err(error) => {
                        emit(format!("LOCK error {error:?}"));
                        return 1;
                    }
                }
                if case == "ignore_xcpu" {
                    // SAFETY: sigaction 是没有引用的 C 结构，全零是有效的初始值；处置为 SIG_IGN。只改本线程的处置与掩码。
                    unsafe {
                        let mut action: libc::sigaction = mem::zeroed();
                        action.sa_sigaction = libc::SIG_IGN;
                        let ignored = libc::sigaction(libc::SIGXCPU, &action, ptr::null_mut());
                        let mut set: libc::sigset_t = mem::zeroed();
                        libc::sigemptyset(&mut set);
                        libc::sigaddset(&mut set, libc::SIGXCPU);
                        let blocked = libc::sigprocmask(libc::SIG_BLOCK, &set, ptr::null_mut());
                        emit(format!("SIGXCPU ignored={ignored} blocked={blocked}"));
                    }
                }
                emit(format!("SPINNING {case}"));
                loop {
                    std::hint::spin_loop();
                }
            }

            /// 模式 mkxattr：不锁死，给 TARGET 设上 `user.canary` 扩展属性（测试文件不写 `unsafe`，金丝雀的扩展属性
            /// 由这里设置）；之后逃逸测试集的对照组读得到它、沙箱里删不掉它。
            pub(super) fn set_canary_xattr() -> i32 {
                let target = environ_lookup(TARGET).unwrap_or_default();
                let Ok(target) = CString::new(target) else {
                    return 1;
                };
                let attribute = cstr("user.canary");
                let value = cstr("canary");
                let set = sys(
                    libc::SYS_setxattr,
                    &[
                        path_ptr(&target),
                        path_ptr(&attribute),
                        path_ptr(&value),
                        6,
                        0,
                    ],
                );
                match set {
                    Ok(_) => 0,
                    Err(code) => {
                        emit(format!("MKXATTR errno={code}"));
                        1
                    }
                }
            }

            fn cpu_limit_text() -> String {
                // SAFETY: 只读查询。
                match unsafe { get_rlimit(libc::RLIMIT_CPU as libc::c_int) } {
                    Ok(limit) => format!("{}/{}", limit.rlim_cur, limit.rlim_max),
                    Err(code) => format!("errno={code}"),
                }
            }
        }

        // ---- 模式 workload ----

        /// 模式 workload：锁死后跑一段像 worker 的 Rust 代码。每一步完成打一行 `W STEP <名> ok`，被过滤器拦下时最后一行
        /// 就是没过的那一步。`single` 不建线程（glibc 构建用：它的新线程先调 `rseq`，规范第 4.7.3 节预计的 glibc 项）；
        /// `full` 建线程并以 panic 钩子退出，期望以 [`PANIC_EXIT`] 结束。
        fn workload_sequence(
            runtime: &Path,
            action: Option<ViolationAction>,
            scope: Option<ReadScope>,
            case: &str,
        ) -> i32 {
            emit(format!("FIRST_LINE {:?}", confine::first_line()));
            // SAFETY: prctl 的变参按 c_ulong 传；只改本进程属性。
            let nnp = unsafe {
                libc::prctl(
                    libc::PR_SET_NO_NEW_PRIVS,
                    1 as libc::c_ulong,
                    0 as libc::c_ulong,
                    0 as libc::c_ulong,
                    0 as libc::c_ulong,
                )
            };
            if nnp != 0 {
                emit(format!("NNP error errno={}", errno()));
                return 1;
            }
            match lock_down_for_test(runtime, action, scope) {
                Ok(locked) => emit(format!(
                    "LOCK ok action={:?} scope={:?} abi={}",
                    locked.violation_action, locked.read_scope, locked.landlock_abi
                )),
                Err(error) => {
                    emit(format!("LOCK error {error:?}"));
                    return 1;
                }
            }
            let full = case == "full";
            let step = |name: &str| emit(format!("W STEP {name} ok"));
            // 1. 分配与释放：小块走 brk，大块走 mmap；逐 MiB 增长触发 realloc（C 库可能走 mremap）。
            let mut grown: Vec<u8> = Vec::new();
            for round in 0..64u8 {
                grown.extend(std::iter::repeat_n(round, 1 << 20));
            }
            let sum: u64 = grown.iter().map(|&byte| u64::from(byte)).sum();
            grown.truncate(1024);
            grown.shrink_to_fit();
            drop(grown);
            let big: Vec<Box<[u8]>> = (0..64)
                .map(|_| vec![0u8; 1 << 20].into_boxed_slice())
                .collect();
            drop(big);
            let mut strings: Vec<String> = (0..100_000).map(|index| format!("s-{index}")).collect();
            strings.sort();
            drop(strings);
            let large: Vec<String> = (0..200).map(|_| "x".repeat(100_000)).collect();
            drop(large);
            emit(format!("W STEP alloc ok checksum={sum}"));
            // 2. 时间：vDSO 的时钟与 clock_nanosleep。
            let started = Instant::now();
            let _ = std::time::SystemTime::now();
            std::thread::sleep(Duration::from_millis(5));
            std::thread::yield_now();
            emit(format!(
                "W STEP time ok elapsed_ns={}",
                started.elapsed().as_nanos()
            ));
            // 3. 管道读写：标准输入读到结束（父测试写几 MiB），标准输出写载荷，标准错误写几行。
            let mut buffer = vec![0u8; 64 << 10];
            let mut input_bytes = 0usize;
            let mut input_checksum = 0u64;
            let mut stdin = std::io::stdin().lock();
            loop {
                match stdin.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        input_bytes += read;
                        input_checksum =
                            buffer[..read].iter().fold(input_checksum, |acc, &byte| {
                                acc.wrapping_add(u64::from(byte))
                            });
                    }
                }
            }
            drop(stdin);
            let chunk = vec![0x5au8; 64 << 10];
            let mut stdout = std::io::stdout().lock();
            let mut written = 0usize;
            while written < PAYLOAD_BYTES {
                let end = (written + chunk.len()).min(PAYLOAD_BYTES);
                if stdout.write_all(&chunk[..end - written]).is_err() {
                    break;
                }
                written = end;
            }
            drop(stdout);
            for index in 0..8 {
                eprintln!("W stderr line {index}");
            }
            emit(format!(
                "W STEP io ok input_bytes={input_bytes} input_checksum={input_checksum} written={written}"
            ));
            if full {
                // 4. 线程：读标准输入的（标准输入已读到结束，立即返回）、写标准输出的、计时的；全部 join。
                let reader = std::thread::spawn(|| {
                    let mut remaining = [0u8; 16];
                    let mut count = 0usize;
                    while let Ok(read) = std::io::stdin().read(&mut remaining) {
                        if read == 0 {
                            break;
                        }
                        count += read;
                    }
                    count
                });
                let writer = std::thread::spawn(|| {
                    let line = format!("W thread stdout {}\n", "y".repeat(1000));
                    let mut stdout = std::io::stdout().lock();
                    for _ in 0..16 {
                        if stdout.write_all(line.as_bytes()).is_err() {
                            break;
                        }
                    }
                    16 * line.len()
                });
                let timer = std::thread::spawn(|| {
                    let started = Instant::now();
                    std::thread::sleep(Duration::from_millis(20));
                    started.elapsed().as_millis()
                });
                let (read, written, slept) = match (reader.join(), writer.join(), timer.join()) {
                    (Ok(read), Ok(written), Ok(slept)) => (read, written, slept),
                    _ => {
                        emit("W STEP threads error join");
                        return 1;
                    }
                };
                emit(format!(
                    "W STEP threads ok read={read} written={written} slept_ms={slept}"
                ));
                // 5. 同步原语：Mutex 争用、Condvar 握手、mpsc 传消息、Barrier。
                let counter = Arc::new(Mutex::new(0u64));
                let contended: Vec<_> = (0..4)
                    .map(|_| {
                        let counter = Arc::clone(&counter);
                        std::thread::spawn(move || {
                            for _ in 0..50_000 {
                                *counter.lock().unwrap_or_else(PoisonError::into_inner) += 1;
                            }
                        })
                    })
                    .collect();
                for handle in contended {
                    handle.join().expect("Mutex 线程");
                }
                let total = *counter.lock().unwrap_or_else(PoisonError::into_inner);
                let pair = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
                let waiter = {
                    let pair = Arc::clone(&pair);
                    std::thread::spawn(move || {
                        let (lock, condvar) = &*pair;
                        let mut ready = lock.lock().unwrap_or_else(PoisonError::into_inner);
                        while !*ready {
                            ready = condvar.wait(ready).unwrap_or_else(PoisonError::into_inner);
                        }
                    })
                };
                {
                    let (lock, condvar) = &*pair;
                    *lock.lock().unwrap_or_else(PoisonError::into_inner) = true;
                    condvar.notify_all();
                }
                waiter.join().expect("Condvar 线程");
                let (sender, receiver) = std::sync::mpsc::channel::<u64>();
                let consumer = std::thread::spawn(move || {
                    let mut acc = 0u64;
                    for value in receiver {
                        acc = acc.wrapping_add(value);
                    }
                    acc
                });
                for value in 0..100_000u64 {
                    sender.send(value).expect("mpsc");
                }
                drop(sender);
                let acc = consumer.join().expect("mpsc 线程");
                let barrier = Arc::new(std::sync::Barrier::new(3));
                let at_barrier: Vec<_> = (0..3)
                    .map(|_| {
                        let barrier = Arc::clone(&barrier);
                        std::thread::spawn(move || barrier.wait())
                    })
                    .collect();
                for handle in at_barrier {
                    handle.join().expect("Barrier 线程");
                }
                emit(format!("W STEP sync ok mutex_total={total} mpsc_sum={acc}"));
                // 6. panic 钩子里直接以保留退出码结束，不展开、不 abort：先验证捕获后还能继续，再以它结束进程。
                let caught =
                    std::panic::catch_unwind(|| panic!("W expected caught panic")).is_err();
                std::panic::set_hook(Box::new(|_| confine::exit_reserved(PANIC_EXIT)));
                emit(format!("W STEP panic_hook ok caught_before={caught}"));
                let _ = std::thread::spawn(|| panic!("W expected exit panic")).join();
                emit("W STEP panic_hook error still alive");
                return 1;
            }
            step("done");
            0
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::alloc::{GlobalAlloc, Layout};
        use std::collections::BTreeMap;
        use std::ffi::OsStr;
        use std::os::fd::AsRawFd;
        use std::os::unix::process::ExitStatusExt;
        use std::path::PathBuf;
        use std::process::{Command, ExitStatus};

        use landlock::{ABI, Access, make_bitflags};

        use crate::sandbox::confine::ReservedExitAlloc;
        use crate::seccomp_rules::SECCOMP_RET_TRAP;

        const CHILD_MODE: &str = "CLAIRMAP_PLATFORM_SANDBOX_UNIT_MODE";
        const RUNTIME_DIR: &str = "CLAIRMAP_PLATFORM_SANDBOX_UNIT_RUNTIME";
        const PREFIX: &str = "SBXU ";

        fn emit(key: &str, value: impl std::fmt::Display) {
            println!("{PREFIX}{key} {value}");
        }

        fn errno_text(result: std::io::Result<impl Sized>) -> String {
            match result {
                Ok(_) => "ok".to_string(),
                Err(error) => format!("errno={}", error.raw_os_error().unwrap_or(-1)),
            }
        }

        fn status_field(key: &str) -> String {
            read_self_status()
                .map(|fields| match key {
                    "Seccomp" => format!("{:?}", fields.seccomp_mode),
                    "Seccomp_filters" => format!("{:?}", fields.seccomp_filters),
                    _ => String::new(),
                })
                .unwrap_or_else(|error| format!("{error:?}"))
        }

        /// 子进程入口：没有环境变量时什么也不做。父测试用 `current_exe --exact linux::tests::child_entry --test-threads=1`
        /// 再启动本程序并设置 `CHILD_MODE`；`--test-threads=1` 让测试跑在主线程上，线程数为 1。
        #[test]
        fn child_entry() {
            let Ok(mode) = std::env::var(CHILD_MODE) else {
                return;
            };
            println!();
            match mode.as_str() {
                "errno_filter" => child_errno_filter(),
                "trap_guard" => child_trap_guard(),
                "landlock" => child_landlock(),
                "exit_reserved" => super::super::confine_exit_reserved(73),
                "alloc_fail" => child_alloc_fail(),
                "close_fds" => child_close_fds(),
                "rlimits" => child_rlimits(),
                "reset_signals" => child_reset_signals(),
                other => panic!("未知的子进程模式 {other}"),
            }
        }

        /// 以给定模式重跑本程序，返回（结束状态，`SBXU` 行解析出的表，原始标准输出，标准错误）。
        fn run_child(
            mode: &str,
            env: &[(&str, &str)],
        ) -> (ExitStatus, BTreeMap<String, String>, String, String) {
            let exe = std::env::current_exe().expect("测试程序路径");
            let output = Command::new(exe)
                .args([
                    "--exact",
                    "sandbox_unix::linux::tests::child_entry",
                    "--test-threads=1",
                    "--nocapture",
                    "--quiet",
                ])
                .env(CHILD_MODE, mode)
                .envs(env.iter().copied())
                .output()
                .expect("启动子进程");
            let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
            let mut fields = BTreeMap::new();
            for line in stdout.lines().filter_map(|line| line.strip_prefix(PREFIX)) {
                if let Some((key, value)) = line.split_once(' ') {
                    fields.insert(key.to_string(), value.to_string());
                }
            }
            (output.status, fields, stdout, stderr)
        }

        /// 最小过滤器（只拒绝 `uname`）带线程同步安装，之后 `uname` 必须返回 EPERM。
        fn child_errno_filter() {
            emit("threads", thread_count().expect("线程数"));
            // SAFETY: 测试进程单线程；no_new_privs 由本函数自己设。
            unsafe {
                libc::prctl(
                    libc::PR_SET_NO_NEW_PRIVS,
                    1 as libc::c_ulong,
                    0 as libc::c_ulong,
                    0 as libc::c_ulong,
                    0 as libc::c_ulong,
                )
            };
            // SAFETY: 同上；程序是静态常量。
            let mode = unsafe { install_filter_program(&PROBE_FILTER) };
            emit("install", format!("{mode:?}"));
            let mut utsname: libc::utsname = unsafe { mem::zeroed() };
            // SAFETY: utsname 是有效的可写结构。
            let result = unsafe { libc::uname(&mut utsname) };
            emit("uname", format!("ret={result} errno={}", errno()));
            emit("seccomp_mode", status_field("Seccomp"));
            emit("seccomp_filters", status_field("Seccomp_filters"));
            // 再装一层：层数随之加一（本最小过滤器放行 seccomp；产品的 A 层不放行，见规范第 4.7.3 节）。
            // SAFETY: 同上。
            let second = unsafe { install_filter_program(&PROBE_FILTER) };
            emit("second", format!("{second:?}"));
            emit("seccomp_filters_after", status_field("Seccomp_filters"));
        }

        extern "C" fn sigsys_handler(
            _signal: libc::c_int,
            _info: *mut libc::siginfo_t,
            _context: *mut libc::c_void,
        ) {
            // SAFETY: 信号处理器里只做 write 与 _exit。
            unsafe {
                write_all_raw(2, b"HANDLER_RAN\n");
                libc::_exit(42);
            }
        }

        /// 锁死前就装了 SIGSYS 处理器并屏蔽了 SIGSYS：守卫之后，陷入方式的过滤器仍要终止整个进程。
        fn child_trap_guard() {
            // SAFETY: 只改本进程的信号处置与掩码；结构体在栈上有效。
            unsafe {
                let mut action: libc::sigaction = mem::zeroed();
                action.sa_sigaction = sigsys_handler as *const () as usize;
                action.sa_flags = libc::SA_SIGINFO;
                libc::sigaction(libc::SIGSYS, &action, ptr::null_mut());
                let mut mask: libc::sigset_t = mem::zeroed();
                libc::sigemptyset(&mut mask);
                libc::sigaddset(&mut mask, libc::SIGSYS);
                libc::sigprocmask(libc::SIG_BLOCK, &mask, ptr::null_mut());
                libc::prctl(
                    libc::PR_SET_NO_NEW_PRIVS,
                    1 as libc::c_ulong,
                    0 as libc::c_ulong,
                    0 as libc::c_ulong,
                    0 as libc::c_ulong,
                );
            }
            emit("before", format!("{:?}", sigsys_guard_result_before()));
            emit("guard", format!("{:?}", sigsys_guard()));
            let trap_filter: [SockFilter; 7] = [
                SockFilter {
                    code: BPF_LD | BPF_W | BPF_ABS,
                    jt: 0,
                    jf: 0,
                    k: 4,
                },
                SockFilter {
                    code: BPF_JMP | BPF_JEQ | BPF_K,
                    jt: 1,
                    jf: 0,
                    k: AUDIT_ARCH_X86_64,
                },
                SockFilter {
                    code: BPF_RET | BPF_K,
                    jt: 0,
                    jf: 0,
                    k: SECCOMP_RET_TRAP,
                },
                SockFilter {
                    code: BPF_LD | BPF_W | BPF_ABS,
                    jt: 0,
                    jf: 0,
                    k: 0,
                },
                SockFilter {
                    code: BPF_JMP | BPF_JEQ | BPF_K,
                    jt: 0,
                    jf: 1,
                    k: 63,
                },
                SockFilter {
                    code: BPF_RET | BPF_K,
                    jt: 0,
                    jf: 0,
                    k: SECCOMP_RET_TRAP,
                },
                SockFilter {
                    code: BPF_RET | BPF_K,
                    jt: 0,
                    jf: 0,
                    k: SECCOMP_RET_ALLOW,
                },
            ];
            // SAFETY: 测试进程单线程、no_new_privs 已设。
            let mode = unsafe { install_filter_program(&trap_filter) };
            emit("install", format!("{mode:?}"));
            emit("violating", "uname");
            let mut utsname: libc::utsname = unsafe { mem::zeroed() };
            // SAFETY: utsname 是有效的可写结构；这一调用应使进程以 SIGSYS 结束。
            let result = unsafe { libc::uname(&mut utsname) };
            emit("survived", format!("ret={result} errno={}", errno()));
        }

        fn sigsys_guard_result_before() -> (bool, bool) {
            // SAFETY: 只读查询。
            unsafe {
                let mut current: libc::sigaction = mem::zeroed();
                libc::sigaction(libc::SIGSYS, ptr::null(), &mut current);
                let mut mask: libc::sigset_t = mem::zeroed();
                libc::sigprocmask(libc::SIG_SETMASK, ptr::null(), &mut mask);
                (
                    current.sa_sigaction == libc::SIG_DFL,
                    libc::sigismember(&mask, libc::SIGSYS) == 1,
                )
            }
        }

        /// Landlock 硬性要求：规则集之外读不到、白名单内写不了。
        fn child_landlock() {
            let abi = landlock_abi();
            emit("abi", abi);
            if abi == 0 {
                emit("skip", "本机没有 Landlock");
                return;
            }
            let runtime = PathBuf::from(std::env::var_os(RUNTIME_DIR).expect("runtime 目录"));
            let known = ABI::from(i32::from(abi.min(10)));
            let fs_all = AccessFs::from_all(known).bits();
            let rules = LandlockRules {
                abi,
                handled_fs: fs_all,
                handled_net: if abi >= 4 {
                    AccessNet::from_all(known).bits()
                } else {
                    0
                },
                scoped: if abi >= 6 {
                    Scope::from_all(known).bits()
                } else {
                    0
                },
                restrict_flags: if abi >= 8 {
                    LANDLOCK_RESTRICT_SELF_TSYNC
                } else {
                    0
                },
                paths: vec![
                    seccomp_rules::PathRule {
                        path: runtime.clone(),
                        access: make_bitflags!(AccessFs::{ReadFile | ReadDir | Execute}).bits(),
                    },
                    seccomp_rules::PathRule {
                        path: PathBuf::from("/dev/null"),
                        access: make_bitflags!(AccessFs::{ReadFile}).bits(),
                    },
                ],
            };
            let applied = apply_landlock(&rules);
            emit("apply", format!("{applied:?}"));
            emit(
                "read_runtime",
                errno_text(File::open(runtime.join("data.txt"))),
            );
            emit("read_outside", errno_text(File::open("/etc/passwd")));
            emit("read_dev", errno_text(File::open("/dev/null")));
            emit(
                "write_dev",
                errno_text(OpenOptions::new().write(true).open("/dev/null")),
            );
            emit("list_root", errno_text(File::open("/")));
            emit(
                "write_runtime",
                errno_text(
                    OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(runtime.join("new.txt")),
                ),
            );
            // 位不认识（或内核不支持）的访问权：硬性要求下失败，不会静默放过。
            let mut bad = rules.clone();
            bad.handled_fs |= 1 << 20;
            emit("bad_bits", format!("{:?}", apply_landlock(&bad)));
        }

        fn child_alloc_fail() {
            let layout = Layout::from_size_align(usize::MAX / 2, 1).expect("合法的 layout");
            // SAFETY: 按 GlobalAlloc 的契约只调一次、不释放；分配必然失败，进程随即以保留退出码结束。
            let pointer = unsafe {
                <ReservedExitAlloc as GlobalAlloc>::alloc(&ReservedExitAlloc::new(77), layout)
            };
            emit("survived", format!("{pointer:p}"));
        }

        fn child_close_fds() {
            let source = File::open("/dev/null").expect("源 fd");
            // SAFETY: dup2 到指定的空闲编号，失败时测试随后的断言会看到。
            unsafe {
                libc::dup2(source.as_raw_fd(), 3);
                libc::dup2(source.as_raw_fd(), 200);
                libc::dup2(source.as_raw_fd(), 1023);
            }
            // SAFETY: 测试进程单线程；只动本进程的描述符。
            let range_used = unsafe { close_fds_from(4, 1025, true) };
            emit("range_used", range_used as u8);
            // SAFETY: fcntl(F_GETFD) 只读。
            unsafe {
                emit("fd200_after_range", libc::fcntl(200, libc::F_GETFD));
                emit("fd1023_after_range", libc::fcntl(1023, libc::F_GETFD));
                emit("fd3_after_range", libc::fcntl(3, libc::F_GETFD));
                libc::dup2(source.as_raw_fd(), 200);
                libc::dup2(source.as_raw_fd(), 1023);
            }
            // SAFETY: 同上；强制走循环关闭的退路。
            let range_used = unsafe { close_fds_from(4, 1025, false) };
            emit("loop_used_range", range_used as u8);
            // SAFETY: 同上。
            unsafe {
                emit("fd200_after_loop", libc::fcntl(200, libc::F_GETFD));
                emit("fd1023_after_loop", libc::fcntl(1023, libc::F_GETFD));
                emit("fd3_after_loop", libc::fcntl(3, libc::F_GETFD));
            }
        }

        fn child_rlimits() {
            // SAFETY: 只改本进程的 rlimit 与映射；测试进程单线程。
            let covers = unsafe { data_limit_covers_mmap() };
            emit(
                "covers",
                match covers {
                    Ok(true) => "1",
                    Ok(false) => "0",
                    Err(_) => "untested",
                },
            );
            // SAFETY: 同上。
            emit("set", format!("{:?}", unsafe { set_rlimits(256 << 20, 7) }));
            // SAFETY: 一次 300 MiB 的匿名可写映射，应被刚设的限额拒绝。
            let mapped = unsafe {
                libc::mmap(
                    ptr::null_mut(),
                    300 << 20,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                    -1,
                    0,
                )
            };
            emit(
                "mmap_after",
                if mapped == libc::MAP_FAILED {
                    format!("errno={}", errno())
                } else {
                    "ok".to_string()
                },
            );
            // /proc/self/limits 的每一行：“名字  软限额  硬限额  单位”，名字里的词数不定。
            let limits = fs::read_to_string("/proc/self/limits").expect("读限额");
            for line in limits.lines() {
                let words: Vec<&str> = line.split_whitespace().collect();
                let Some(first_value) = words
                    .iter()
                    .position(|word| word.parse::<u64>().is_ok() || *word == "unlimited")
                else {
                    continue;
                };
                let name = words[..first_value].join(" ");
                let value = format!(
                    "{} {}",
                    words[first_value],
                    words.get(first_value + 1).copied().unwrap_or("")
                );
                let key = match name.as_str() {
                    "Max open files" => "nofile",
                    "Max core file size" => "core",
                    "Max file size" => "fsize",
                    "Max cpu time" => "cpu",
                    "Max data size" => "data",
                    "Max address space" => "as",
                    _ => continue,
                };
                emit(key, value);
            }
        }

        fn child_reset_signals() {
            // SAFETY: 只改本进程的信号处置与掩码。
            unsafe {
                libc::signal(libc::SIGPIPE, libc::SIG_IGN);
                libc::signal(libc::SIGCHLD, libc::SIG_IGN);
                let mut mask: libc::sigset_t = mem::zeroed();
                libc::sigemptyset(&mut mask);
                libc::sigaddset(&mut mask, libc::SIGUSR1);
                libc::sigprocmask(libc::SIG_BLOCK, &mask, ptr::null_mut());
            }
            emit("before", signal_snapshot());
            // SAFETY: 见 reset_signal_state 的说明。
            unsafe { reset_signal_state() };
            emit("after", signal_snapshot());
        }

        fn signal_snapshot() -> String {
            // SAFETY: 只读查询。
            unsafe {
                let mut pipe: libc::sigaction = mem::zeroed();
                libc::sigaction(libc::SIGPIPE, ptr::null(), &mut pipe);
                let mut child: libc::sigaction = mem::zeroed();
                libc::sigaction(libc::SIGCHLD, ptr::null(), &mut child);
                let mut mask: libc::sigset_t = mem::zeroed();
                libc::sigprocmask(libc::SIG_SETMASK, ptr::null(), &mut mask);
                format!(
                    "sigpipe_ignored={} sigchld_ignored={} usr1_blocked={}",
                    pipe.sa_sigaction == libc::SIG_IGN,
                    child.sa_sigaction == libc::SIG_IGN,
                    libc::sigismember(&mask, libc::SIGUSR1) == 1
                )
            }
        }

        // REQ: SBX-003
        #[test]
        fn sbx_003_minimal_filter_installs_with_tsync_and_takes_effect() {
            let (status, fields, stdout, stderr) = run_child("errno_filter", &[]);
            assert!(status.success(), "{status}\n{stdout}\n{stderr}");
            eprintln!("SBXU 子进程线程数：{}", fields["threads"]);
            let install = fields["install"].as_str();
            assert!(
                matches!(install, "Ok(Tsync)" | "Ok(Plain)" | "Ok(Prctl)"),
                "安装方式 {install}\n{stdout}\n{stderr}"
            );
            // 过滤器真的在起作用：uname 被拒绝并返回 EPERM。
            assert_eq!(fields["uname"], "ret=-1 errno=1", "{stdout}");
            assert_eq!(fields["seccomp_mode"], "Value(2)");
            match fields["seccomp_filters"].as_str() {
                "Absent" => {}
                other => assert_eq!(other, "Value(1)", "{stdout}"),
            }
            // 再装一层后层数加一（3.10 没有这个字段）。
            match fields["seccomp_filters_after"].as_str() {
                "Absent" => {}
                other => assert_eq!(other, "Value(2)", "{stdout}"),
            }
            eprintln!("SBXU 本机安装方式：{install}");
        }

        // REQ: SBX-003
        #[test]
        fn sbx_003_trap_action_ends_the_whole_process_even_with_a_handler_installed_beforehand() {
            let (status, fields, stdout, stderr) = run_child("trap_guard", &[]);
            assert_eq!(
                status.signal(),
                Some(libc::SIGSYS),
                "应以 SIGSYS 结束：{status}\n{stdout}\n{stderr}"
            );
            assert_eq!(
                fields["before"], "(false, true)",
                "锁死前确有处理器且被屏蔽\n{stdout}"
            );
            assert_eq!(fields["guard"], "Ok(())");
            assert!(!stdout.contains("survived"), "{stdout}");
            assert!(!stderr.contains("HANDLER_RAN"), "{stderr}");
        }

        // REQ: SBX-003
        #[test]
        fn sbx_003_landlock_hard_requirement_denies_access_outside_the_ruleset() {
            let scratch = std::env::temp_dir().join(format!(
                "clairmap-platform-sandbox-unix-landlock-{}",
                std::process::id()
            ));
            fs::create_dir_all(&scratch).expect("建临时目录");
            fs::write(scratch.join("data.txt"), b"canary").expect("写文件");
            let runtime = scratch.to_string_lossy().into_owned();
            let (status, fields, stdout, stderr) =
                run_child("landlock", &[(RUNTIME_DIR, &runtime)]);
            let _ = fs::remove_dir_all(&scratch);
            if fields.contains_key("skip") {
                eprintln!("跳过：{}", fields["skip"]);
                return;
            }
            assert!(status.success(), "{status}\n{stdout}\n{stderr}");
            assert_eq!(fields["apply"], "Ok(())", "{stdout}");
            assert_eq!(fields["read_runtime"], "ok");
            assert_eq!(fields["read_outside"], "errno=13", "EACCES\n{stdout}");
            assert_eq!(fields["read_dev"], "ok");
            assert_eq!(fields["write_dev"], "errno=13");
            assert_eq!(fields["list_root"], "errno=13");
            assert_eq!(fields["write_runtime"], "errno=13");
            assert_eq!(
                fields["bad_bits"],
                "Err(Landlock { step: \"handled_fs\", os_error: None })"
            );
            eprintln!("SBXU 本机 Landlock ABI：{}", fields["abi"]);
        }

        // REQ: SBX-005
        #[test]
        fn sbx_005_exit_reserved_delivers_the_code_without_a_signal() {
            let (status, _, stdout, stderr) = run_child("exit_reserved", &[]);
            assert_eq!(status.code(), Some(73), "{status}\n{stdout}\n{stderr}");
            assert_eq!(status.signal(), None);
        }

        // REQ: SBX-005
        #[test]
        fn sbx_005_allocator_ends_the_process_with_the_reserved_code_on_failure() {
            let (status, fields, stdout, stderr) = run_child("alloc_fail", &[]);
            assert_eq!(status.code(), Some(77), "{status}\n{stdout}\n{stderr}");
            assert_eq!(status.signal(), None);
            assert!(!fields.contains_key("survived"));
        }

        // REQ: SBX-003
        #[test]
        fn sbx_003_closing_fds_works_with_close_range_and_with_the_loop_fallback() {
            let (status, fields, stdout, stderr) = run_child("close_fds", &[]);
            assert!(status.success(), "{status}\n{stdout}\n{stderr}");
            eprintln!(
                "SBXU close_range：{}（0 表示本机没有它、走了循环关闭）",
                fields["range_used"]
            );
            for key in [
                "fd200_after_range",
                "fd1023_after_range",
                "fd200_after_loop",
                "fd1023_after_loop",
            ] {
                assert_eq!(fields[key], "-1", "{key} 应已关闭\n{stdout}");
            }
            for key in ["fd3_after_range", "fd3_after_loop"] {
                assert_ne!(fields[key], "-1", "{key}（fd 3）不应被关\n{stdout}");
            }
            assert_eq!(
                fields["loop_used_range"], "0",
                "强制循环时不该用 close_range"
            );
        }

        // REQ: SBX-005
        #[test]
        fn sbx_005_rlimits_are_applied_and_the_memory_limit_is_enforced() {
            let (status, fields, stdout, stderr) = run_child("rlimits", &[]);
            assert!(status.success(), "{status}\n{stdout}\n{stderr}");
            eprintln!(
                "SBXU 数据段限额管 mmap：{}；data={} as={}",
                fields["covers"], fields["data"], fields["as"]
            );
            assert_eq!(fields["set"], "Ok(())");
            assert_eq!(fields["mmap_after"], "errno=12", "ENOMEM\n{stdout}");
            assert_eq!(fields["nofile"], "64 64");
            assert_eq!(fields["core"], "0 0");
            assert_eq!(fields["fsize"], "0 0");
            assert_eq!(fields["cpu"], "7 7");
            match fields["covers"].as_str() {
                "1" => assert_eq!(fields["data"], "268435456 268435456"),
                "0" => assert_eq!(fields["as"], "268435456 268435456"),
                other => panic!("没测出来：{other}"),
            }
        }

        // REQ: SBX-003
        #[test]
        fn sbx_003_pre_exec_resets_the_signal_mask_and_ignored_signals() {
            let (status, fields, stdout, stderr) = run_child("reset_signals", &[]);
            assert!(status.success(), "{status}\n{stdout}\n{stderr}");
            assert_eq!(
                fields["before"],
                "sigpipe_ignored=true sigchld_ignored=true usr1_blocked=true"
            );
            assert_eq!(
                fields["after"],
                "sigpipe_ignored=false sigchld_ignored=false usr1_blocked=false"
            );
        }

        /// 经门面的 `launch` 启动一个在 main 之前运行的 worker 模式（见 [`worker_support`]），协议行从标准错误读；
        /// 标准输出只是排空。返回（worker，协议行的接收端，排空标准输出的线程）。
        fn launch_worker(
            mode: &str,
            runtime: &Path,
            extra: &[(&str, &str)],
        ) -> (
            crate::sandbox::Sandboxed,
            std::sync::mpsc::Receiver<String>,
            std::thread::JoinHandle<()>,
        ) {
            use std::io::BufRead;
            fs::write(runtime.join("data.txt"), b"canary").expect("写 runtime 目录里的文件");
            let exe = std::env::current_exe().expect("测试程序路径");
            let runtime_text = runtime.to_string_lossy().into_owned();
            let mut env = vec![
                (worker_support::WORKER, OsStr::new(mode)),
                (worker_support::RUNTIME, OsStr::new(runtime_text.as_str())),
            ];
            env.extend(extra.iter().map(|(key, value)| (*key, OsStr::new(value))));
            let spec = crate::sandbox::LaunchSpec {
                exe: &exe,
                runtime_dir: runtime,
                args: &[],
                env: &env,
                memory_bytes: 256 << 20,
                cpu_secs: 120,
                capability_name: "clairmapRuntime",
                container_prefix: "clairmap",
                mitigations_off: &[],
                microsoft_signed_only: false,
            };
            let mut worker = crate::sandbox::launch(&spec).expect("启动 worker");
            let mut pipes = worker.take_stdio().expect("管道");
            drop(pipes.stdin);
            let drain = std::thread::spawn(move || {
                let mut buffer = [0u8; 4096];
                while let Ok(read) = std::io::Read::read(&mut pipes.stdout, &mut buffer) {
                    if read == 0 {
                        break;
                    }
                }
            });
            let (sender, receiver) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                for line in std::io::BufReader::new(pipes.stderr)
                    .lines()
                    .map_while(Result::ok)
                {
                    if sender.send(line).is_err() {
                        break;
                    }
                }
            });
            (worker, receiver, drain)
        }

        /// 取下一行以 `key` 开头（前缀之后）的协议行，返回其余部分；30 秒内不来就是 `None`。
        fn worker_line(receiver: &std::sync::mpsc::Receiver<String>, key: &str) -> Option<String> {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return None;
                }
                match receiver.recv_timeout(remaining) {
                    Ok(line) => {
                        if let Some(rest) = line.strip_prefix(worker_support::PREFIX)
                            && let Some(value) = rest.strip_prefix(key)
                        {
                            return Some(value.trim().to_string());
                        }
                    }
                    Err(_) => return None,
                }
            }
        }

        fn scratch_dir(label: &str) -> PathBuf {
            let dir = std::env::temp_dir().join(format!(
                "clairmap-platform-sandbox-unix-{label}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("建临时目录");
            dir
        }

        // REQ: SBX-003
        #[test]
        fn sbx_003_single_threaded_worker_locks_down_passes_self_checks_and_reads_back_filtered() {
            let runtime = scratch_dir("pre-main-lock");
            let abi = landlock_abi();
            let (mut worker, lines, drain) = launch_worker("lockdown", &runtime, &[]);
            assert_eq!(
                worker_line(&lines, "FIRST_LINE ").as_deref(),
                Some("Ok(())")
            );
            assert_eq!(worker_line(&lines, "FDS ").as_deref(), Some("0,1,2"));
            let lock = worker_line(&lines, "LOCK ").expect("锁死结果");
            assert!(lock.starts_with("ok "), "{lock}");
            assert!(lock.contains("self_applied=nodump,"), "{lock}");
            assert!(lock.contains(",seccomp"), "{lock}");
            assert!(lock.contains("layers=3"), "{lock}");
            let expected_action = if kill_process_available() {
                "KillProcess"
            } else {
                "Trap"
            };
            assert!(
                lock.contains(&format!("action=Some({expected_action})")),
                "{lock}"
            );
            if abi >= 1 {
                assert!(lock.contains(",landlock,"), "{lock}");
                assert!(lock.contains("scope=Some(Landlock)"), "{lock}");
                assert!(
                    lock.contains(&format!(
                        "abi={}",
                        abi.min(seccomp_rules::MAX_KNOWN_LANDLOCK_ABI)
                    )),
                    "{lock}"
                );
            } else {
                assert!(!lock.contains("landlock,"), "{lock}");
                assert!(lock.contains("scope=Some(LockOnly)"), "{lock}");
                assert!(lock.contains("abi=0"), "{lock}");
            }
            // 按 worker 输出的次序逐行核对。
            for (key, expected) in [
                ("FDCHECK ", "Ok(())"),
                ("PATHCHECK ", "Ok(())"),
                ("NET ", "Ok(SocketDenied)"),
                ("OPEN_OUTSIDE ", "errno=13"),
                ("WRITE_DEV ", "errno=13"),
                ("WRITE_RUNTIME ", "errno=13"),
            ] {
                assert_eq!(worker_line(&lines, key).as_deref(), Some(expected), "{key}");
            }
            // 读 runtime 子目录里的文件：有 Landlock 时放行（读白名单），没有时由 B 层拒绝（仅锁死的 L1）。
            let read_runtime = worker_line(&lines, "READ_RUNTIME ").expect("READ_RUNTIME 行");
            if abi >= 1 {
                assert_eq!(read_runtime, "ok");
            } else {
                assert_eq!(read_runtime, "errno=13");
            }
            for (key, expected) in [
                ("SOCK_UNIX ", "Some(13)"),
                ("SOCK_INET ", "Some(13)"),
                // 父进程死亡信号由核心在 exec 前设成 SIGKILL，锁死后仍读得到。
                ("PDEATHSIG_NOW ", "9"),
            ] {
                assert_eq!(worker_line(&lines, key).as_deref(), Some(expected), "{key}");
            }
            let linux = worker.readback().linux.expect("Linux 读回");
            assert_eq!(linux.seccomp_mode, Observed::Value(2), "{linux:?}");
            assert!(
                matches!(linux.seccomp_filters, Observed::Value(count) if count >= 3)
                    || linux.seccomp_filters == Observed::Absent,
                "{linux:?}"
            );
            assert_eq!(linux.no_new_privs, Observed::Value(true));
            assert_eq!(linux.status_owner_uid, Observed::Value(0));
            worker.kill();
            let exit = worker
                .wait_timeout(Duration::from_secs(20))
                .expect("等待")
                .expect("已结束");
            assert!(exit.killed_by_core && exit.signal == Some(9), "{exit:?}");
            drop(drain.join());
            assert!(
                !runtime.join("probe.txt").exists(),
                "锁死的 worker 不该在 runtime 子目录里建出文件"
            );
            let _ = fs::remove_dir_all(&runtime);
        }

        // REQ: SBX-003
        #[test]
        fn sbx_003_locked_down_worker_cannot_clear_the_parent_death_signal() {
            let runtime = scratch_dir("pre-main-hostile");
            let (mut worker, lines, drain) = launch_worker("hostile", &runtime, &[]);
            assert_eq!(
                worker_line(&lines, "LOCK ").map(|line| line.starts_with("ok ")),
                Some(true)
            );
            let exit = worker
                .wait_timeout(Duration::from_secs(30))
                .expect("等待")
                .expect("已结束");
            // 敌意动作当场被 seccomp 终止：SIGSYS，核心没有强杀。
            assert_eq!(exit.signal, Some(libc::SIGSYS), "{exit:?}");
            assert!(!exit.killed_by_core && !worker.cpu_limit_hit());
            drop(drain.join());
            let _ = fs::remove_dir_all(&runtime);
        }

        // REQ: SBX-003
        #[test]
        fn sbx_003_fd_self_check_catches_sockets_directories_and_writable_files() {
            let scratch = std::env::temp_dir().join(format!(
                "clairmap-platform-sandbox-unix-fd-{}",
                std::process::id()
            ));
            fs::create_dir_all(&scratch).expect("建临时目录");
            let path = scratch.join("writable.txt");
            let writable = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&path)
                .expect("可写文件");
            let readonly = File::open(&path).expect("只读文件");
            let directory = File::open(&scratch).expect("目录 fd");
            let (socket, _peer) = std::os::unix::net::UnixStream::pair().expect("套接字");
            let one = |fd: RawFd| FdList { fds: vec![fd] };
            assert_eq!(confine_fd_self_check(&one(readonly.as_raw_fd())), Ok(()));
            assert_eq!(
                confine_fd_self_check(&one(writable.as_raw_fd())),
                Err(ConfineError::FdLeak {
                    fd: writable.as_raw_fd()
                })
            );
            assert_eq!(
                confine_fd_self_check(&one(directory.as_raw_fd())),
                Err(ConfineError::FdLeak {
                    fd: directory.as_raw_fd()
                })
            );
            assert_eq!(
                confine_fd_self_check(&one(socket.as_raw_fd())),
                Err(ConfineError::FdLeak {
                    fd: socket.as_raw_fd()
                })
            );
            assert_eq!(confine_fd_self_check(&one(0)), Ok(()));
            assert_eq!(confine_fd_self_check(&one(1)), Ok(()));
            assert_eq!(confine_fd_self_check(&one(2)), Ok(()));
            let closed = writable.as_raw_fd();
            drop(writable);
            assert_eq!(
                confine_fd_self_check(&one(closed)),
                Ok(()),
                "已关闭的编号不算失败"
            );
            // 列表升序、去重，且读目录用的那个描述符不在表里。
            let list = confine_list_fds().expect("列 fd");
            assert!(
                list.fds.windows(2).all(|pair| pair[0] < pair[1]),
                "{:?}",
                list.fds
            );
            let _ = fs::remove_dir_all(&scratch);
        }

        // REQ: SBX-004
        #[test]
        fn sbx_004_status_fields_are_read_only_when_present() {
            let modern = parse_status(
                "Name:\tcat\nSeccomp:\t2\nNoNewPrivs:\t1\nSeccomp_filters:\t3\nPPid:\t42\nThreads:\t1\n",
            );
            assert_eq!(
                modern,
                StatusFields {
                    seccomp_mode: Observed::Value(2),
                    no_new_privs: Observed::Value(true),
                    seccomp_filters: Observed::Value(3),
                    ppid: Observed::Value(42),
                    threads: Observed::Value(1),
                }
            );
            // 3.10 内核的 status：没有 Seccomp_filters。
            let old = parse_status("Name:\tcat\nSeccomp:\t0\nNoNewPrivs:\t1\nPPid:\t1\n");
            assert_eq!(old.seccomp_mode, Observed::Value(0));
            assert_eq!(old.no_new_privs, Observed::Value(true));
            assert_eq!(old.seccomp_filters, Observed::Absent);
            assert_eq!(old.threads, Observed::Absent);
            assert_eq!(
                parse_status("Seccomp:\tx\n").seccomp_mode,
                Observed::Unreadable
            );
            assert_eq!(
                parse_status("Seccomp:\t\n").seccomp_mode,
                Observed::Unreadable
            );
        }

        // REQ: SBX-004
        #[test]
        fn sbx_004_pre_exec_steps_map_to_fixed_launch_errors() {
            let spawn = |step: &'static str| LaunchError::Spawn {
                step,
                os_error: Some(5),
            };
            let confinement = |step: &'static str, missing: Capability| LaunchError::Confinement {
                step,
                missing: vec![missing],
                os_error: Some(5),
            };
            assert_eq!(pre_exec_error(STEP_STDIO, Some(5)), spawn("stdio"));
            assert_eq!(
                pre_exec_error(STEP_CLOSE_FDS, Some(5)),
                confinement("close_fds", Capability::H)
            );
            assert_eq!(
                pre_exec_error(STEP_SETSID, Some(5)),
                confinement("setsid", Capability::H)
            );
            assert_eq!(
                pre_exec_error(STEP_PDEATHSIG, Some(5)),
                confinement("pdeathsig", Capability::K)
            );
            assert_eq!(
                pre_exec_error(STEP_PPID_CHECK, Some(5)),
                confinement("pdeathsig", Capability::K)
            );
            assert_eq!(
                pre_exec_error(STEP_NO_NEW_PRIVS, Some(5)),
                confinement("no_new_privs", Capability::P)
            );
            assert_eq!(
                pre_exec_error(STEP_RLIMIT, Some(5)),
                confinement("rlimit", Capability::R)
            );
            assert_eq!(pre_exec_error(STEP_CHDIR, Some(5)), spawn("chdir"));
            assert_eq!(pre_exec_error(STEP_EXECVE, Some(5)), spawn("execve"));
            assert_eq!(
                pre_exec_error(99, None),
                LaunchError::Spawn {
                    step: "pre_exec",
                    os_error: None
                }
            );
        }

        // REQ: SBX-003
        #[test]
        fn sbx_003_minimal_filter_layout_matches_the_kernel_struct() {
            assert_eq!(
                mem::size_of::<SockFilter>(),
                mem::size_of::<libc::sock_filter>()
            );
            assert_eq!(
                mem::align_of::<SockFilter>(),
                mem::align_of::<libc::sock_filter>()
            );
            // u16 长度加 6 字节填充加 8 字节指针。
            assert_eq!(mem::size_of::<libc::sock_fprog>(), 16);
        }
    }
}
