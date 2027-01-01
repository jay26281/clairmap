//! Linux / macOS 实现：模式位、属主、进程加固，以及源文件访问（不跟随链接地打开、可用空间、文件系统类型、
//! 最终路径）与子进程峰值内存的安全封装（ADR-0032）。
//!
//! 全部 `unsafe` 都集中在本文件（只有几次 libc 系统调用），对外是安全的 Rust 函数。
//! 权限位的设置与读取用标准库的 Unix 扩展接口，不需要 unsafe。
//!
//! 本 crate 没有 C 依赖：Windows 开发机上可以交叉编译成 `x86_64-unknown-linux-musl` 静态程序，拿到 Linux 机器上运行测试；
//! macOS 目标只能做类型检查（`cargo clippy --target x86_64-apple-darwin`）。判定逻辑本身在 `eval.rs`，已在所有平台做过单元测试。
#![allow(unsafe_code)]

use std::fs::{DirBuilder, File, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::{Child, ExitStatus};

use crate::eval::{ModeSnapshot, UnixHardeningState};
use crate::finding::Finding;
use crate::harden::Step;

/// 在标准输入上无回显读一行（口令；见 [`crate::terminal::read_secret_line`]）。`stdin` 是终端时用 `termios` 关掉回显，
/// 读完（含出错与 panic 展开）恢复原设置；不是终端时照常读。提示写到标准错误。
pub fn read_secret_line(prompt: &str) -> io::Result<Option<zeroize::Zeroizing<String>>> {
    use std::io::{BufRead, Write};
    use std::mem::MaybeUninit;

    let fd = libc::STDIN_FILENO;
    // SAFETY: `termios` 是普通值类型，`tcgetattr` 只往里写一个完整的 `termios`；返回 0 表示已填好。
    let original = unsafe {
        let mut termios = MaybeUninit::<libc::termios>::uninit();
        if libc::tcgetattr(fd, termios.as_mut_ptr()) == 0 {
            Some(termios.assume_init())
        } else {
            None
        }
    };
    if let Some(mut quiet) = original {
        quiet.c_lflag &= !libc::ECHO;
        // SAFETY: `quiet` 是完整的 `termios`，`fd` 是标准输入；失败时按系统错误返回，此时没有改过任何设置。
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &quiet) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let _restore = TermiosRestore { fd, original };
    let mut stderr = io::stderr();
    let _ = write!(stderr, "{prompt}");
    let _ = stderr.flush();
    let mut line = zeroize::Zeroizing::new(String::new());
    let read = io::stdin().lock().read_line(&mut line);
    if original.is_some() {
        // 回车没有回显：补一个换行，后面的输出另起一行。
        let _ = writeln!(stderr);
        let _ = stderr.flush();
    }
    match read {
        Ok(0) => Ok(None),
        Ok(_) => {
            if line.ends_with('\n') {
                line.pop();
                if line.ends_with('\r') {
                    line.pop();
                }
            }
            Ok(Some(line))
        }
        Err(error) => Err(error),
    }
}

/// 恢复标准输入的 `termios`（[`read_secret_line`] 用；离开作用域时恢复，含出错与 panic 展开）。
struct TermiosRestore {
    fd: libc::c_int,
    original: Option<libc::termios>,
}

impl Drop for TermiosRestore {
    fn drop(&mut self) {
        if let Some(original) = &self.original {
            // SAFETY: `original` 是 `tcgetattr` 读出的完整设置，`fd` 是标准输入；恢复失败没有可用的补救，记不记日志都不改变结果。
            unsafe {
                libc::tcsetattr(self.fd, libc::TCSANOW, original);
            }
        }
    }
}

// ---------- Ctrl-C 与终止信号（见 crate::interrupt） ----------

/// `SIGINT` 与 `SIGTERM` 的处理函数：第一次只置中断标志；第二次（两个信号合计）立即 `_exit(128 + 信号编号)`。
/// 只做原子操作与 `_exit`，都是异步信号安全的；不分配、不加锁、不写输出，也不碰 `errno`。
extern "C" fn interrupt_signal_handler(signal: libc::c_int) {
    let code = u8::try_from(128 + signal).unwrap_or(crate::interrupt::EXIT_CODE_INTERRUPT);
    if let Some(code) = crate::interrupt::on_signal(code) {
        // SAFETY: `_exit` 是异步信号安全的，不跑 atexit 与析构；强制退出就是崩溃路径，由下次启动的恢复收拾。
        unsafe { libc::_exit(libc::c_int::from(code)) }
    }
}

/// 安装 `SIGINT` 与 `SIGTERM` 的处理函数（[`crate::interrupt::install`] 调用，只调用一次）。
///
/// - 也接 `SIGTERM`：它是“请结束”（`kill`、服务管理器），与 Ctrl-C 一样值得优雅收尾；再来一次就强制退出。
/// - 不接 `SIGHUP`（终端关闭）与 `SIGQUIT`：终端没了，收尾的输出也没处去，按缺省结束进程，下次启动时恢复。
/// - 启动时就被忽略（`SIG_IGN`）的信号保持忽略：`nohup` 与非交互 shell 的后台作业靠它不被终端的 Ctrl-C 打断。
/// - `SA_RESTART`：被打断的系统调用自动重启，其余代码不会因为一次 Ctrl-C 看到 `EINTR`。
pub(crate) fn install_interrupt_handler() -> io::Result<()> {
    use std::mem::MaybeUninit;

    // 已经换成我们处理的信号与它原来的处置：后面哪一个装不上时按它恢复。
    let mut changed: Vec<(libc::c_int, libc::sigaction)> = Vec::new();
    for signal in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: 只读当前设置：`sigaction` 往 `previous` 里写一个完整的结构，返回 0 表示已填好。
        let previous = unsafe {
            let mut previous = MaybeUninit::<libc::sigaction>::uninit();
            if libc::sigaction(signal, std::ptr::null(), previous.as_mut_ptr()) != 0 {
                return Err(io::Error::last_os_error());
            }
            previous.assume_init()
        };
        if previous.sa_sigaction == libc::SIG_IGN {
            continue;
        }
        // SAFETY: `sigaction` 是普通值类型，全零是合法的初值；`sigemptyset` 初始化掩码；处理函数是 `'static` 的
        // `extern "C" fn(c_int)`，没有设 `SA_SIGINFO`，所以按一个参数的形式调用。
        let installed = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction =
                interrupt_signal_handler as extern "C" fn(libc::c_int) as libc::sighandler_t;
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(signal, &action, std::ptr::null_mut())
        };
        if installed != 0 {
            let error = io::Error::last_os_error();
            // 部分装上（例如 `SIGINT` 换好了、`SIGTERM` 换不上）：前面已经换上的恢复成原来的处置再报错，
            // 否则第一次 Ctrl-C 只置标志、没人收尾，被吞掉；进程保持系统缺省的行为。
            // SAFETY: `changed` 里都是 `sigaction` 刚读出的完整结构，恢复它不会失败。
            for (signal, previous) in &changed {
                unsafe {
                    libc::sigaction(*signal, previous, std::ptr::null_mut());
                }
            }
            return Err(error);
        }
        changed.push((signal, previous));
    }
    Ok(())
}

/// 当前有效用户 ID。
pub fn euid() -> u32 {
    // SAFETY: geteuid 无参数、不会失败。
    unsafe { libc::geteuid() }
}

/// 以给定模式新建目录（父目录须已存在；umask 只会进一步收紧）。收紧、读回与失败时的清理由
/// [`crate::private_dir`] 负责。
pub fn make_dir(path: &Path, mode: u32) -> io::Result<()> {
    DirBuilder::new().mode(mode).create(path)
}

/// 打开一个目录供读回（`O_DIRECTORY | O_NOFOLLOW`：最后一级是符号链接或不是目录时失败）。
pub fn open_dir_nofollow(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

/// 以给定模式新建文件（已存在则失败，最后一级不跟随符号链接），只写打开。收紧、读回与失败时的清理由
/// [`crate::private_dir`] 负责。
pub fn create_new_file(path: &Path, mode: u32) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
}

/// 递归收紧：目录 0700、文件 0600；遇到符号链接拒绝（chmod 会跟随链接，可能改到别处）。
///
/// 目录里的条目在遍历期间被别的进程删掉（如另一个进程的临时文件）不算失败。
pub fn tighten(path: &Path) -> io::Result<()> {
    let metadata = std::fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "拒绝对符号链接设置权限",
        ));
    }
    if metadata.is_dir() {
        std::fs::set_permissions(path, Permissions::from_mode(0o700))?;
        for entry in std::fs::read_dir(path)? {
            match tighten(&entry?.path()) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                other => other?,
            }
        }
    } else {
        std::fs::set_permissions(path, Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// 读取模式位与属主，不跟随符号链接。
pub fn snapshot(path: &Path) -> io::Result<ModeSnapshot> {
    let metadata = std::fs::symlink_metadata(path)?;
    Ok(ModeSnapshot {
        mode: metadata.mode() & 0o7777,
        uid: metadata.uid(),
        is_symlink: metadata.file_type().is_symlink(),
    })
}

/// prctl 的变参必须按 `unsigned long` 传：写成无后缀的整数字面量会被当作 `int`，高位未定义。
#[cfg(any(target_os = "linux", target_os = "android"))]
const UNUSED_ARG: libc::c_ulong = 0;

/// 读 PR_GET_DUMPABLE。
#[cfg(any(target_os = "linux", target_os = "android"))]
fn get_dumpable() -> libc::c_int {
    // SAFETY: PR_GET_DUMPABLE 只读，不使用后续参数；变参按 c_ulong 传。
    unsafe {
        libc::prctl(
            libc::PR_GET_DUMPABLE,
            UNUSED_ARG,
            UNUSED_ARG,
            UNUSED_ARG,
            UNUSED_ARG,
        )
    }
}

/// 进程加固：核心转储大小清零；Linux 另设不可转储（同时阻止同用户进程 ptrace 与读取 /proc/<pid>/mem）。
///
/// 注意：dumpable 标志在 execve 时会被重置为 1，所以每个可执行文件（含沙箱 worker）都要各自调用；
/// RLIMIT_CORE 则会被子进程继承。
pub fn harden() -> Vec<Step> {
    let mut steps = Vec::new();
    let limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: limit 是有效的 rlimit 结构，调用期间不会被修改。
    let result = unsafe { libc::setrlimit(libc::RLIMIT_CORE, &limit) };
    steps.push(Step {
        name: "rlimit_core",
        ok: result == 0,
        detail: if result == 0 {
            "RLIMIT_CORE = 0".into()
        } else {
            format!("setrlimit 失败：{}", io::Error::last_os_error())
        },
    });
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        // SAFETY: prctl(PR_SET_DUMPABLE, 0) 只改本进程属性；变参按 c_ulong 传。
        let result = unsafe {
            libc::prctl(
                libc::PR_SET_DUMPABLE,
                UNUSED_ARG,
                UNUSED_ARG,
                UNUSED_ARG,
                UNUSED_ARG,
            )
        };
        steps.push(Step {
            name: "dumpable",
            ok: result == 0,
            detail: if result == 0 {
                "PR_SET_DUMPABLE = 0".into()
            } else {
                format!("prctl 失败：{}", io::Error::last_os_error())
            },
        });
    }
    steps
}

/// 当前进程的加固状态快照。
pub fn hardening_state() -> UnixHardeningState {
    let mut limit = libc::rlimit {
        rlim_cur: 1,
        rlim_max: 1,
    };
    // SAFETY: limit 是有效的可写 rlimit 结构。
    let result = unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut limit) };
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let dumpable = Some(get_dumpable() != 0);
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let dumpable = None;
    UnixHardeningState {
        core_limit_is_zero: result == 0 && limit.rlim_cur == 0,
        dumpable,
    }
}

/// 读回加固状态，缺什么就报什么。
pub fn verify() -> Vec<Finding> {
    crate::eval::evaluate_unix_hardening(&hardening_state())
}

// ---------- 源文件访问（ADR-0032，设计 6.3） ----------

/// 打开锁文件时不跟随符号链接，也不在 FIFO 或设备上阻塞。
pub fn open_lock_file(path: &Path, write: bool) -> io::Result<File> {
    std::fs::OpenOptions::new()
        .read(!write)
        .write(write)
        .create(write)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

/// 只读打开普通文件内容，不跟随最后一级符号链接，也不会因为 FIFO 等特殊文件而阻塞：
/// `O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC | O_NOCTTY`，Linux 上尽力加 `O_NOATIME`（避免改动证据的访问时间；
/// 非属主且无权限时得到 `EPERM`，降级成不带它再试一次）。打开后的复核（类型、标识、最终路径）由调用者做。
pub fn open_read_nofollow(path: &Path) -> io::Result<File> {
    let base = libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOCTTY;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        match OpenOptions::new()
            .read(true)
            .custom_flags(base | libc::O_NOATIME)
            .open(path)
        {
            Err(error) if error.raw_os_error() == Some(libc::EPERM) => {}
            other => return other,
        }
    }
    OpenOptions::new().read(true).custom_flags(base).open(path)
}

/// 从根目录逐级按句柄打开，任何一级替换成链接都无法改变后续打开的目标。
pub fn open_scoped_read(path: &Path) -> io::Result<File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Component;

    let mut components = path.components().peekable();
    if components.next() != Some(Component::RootDir) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut file = open_dir_nofollow(Path::new("/"))?;
    while let Some(Component::Normal(name)) = components.next() {
        let name = CString::new(name.as_bytes()).map_err(|_| io::ErrorKind::InvalidInput)?;
        let mut flags =
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK | libc::O_NOCTTY;
        if components.peek().is_some() {
            flags |= libc::O_DIRECTORY;
        }
        // SAFETY: 父目录句柄仍由 file 持有；name 是以 NUL 结尾的单个路径分量。
        let fd = unsafe { libc::openat(file.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: openat 成功返回新的、由此处独占的描述符。
        file = unsafe { File::from_raw_fd(fd) };
        if components.peek().is_none() {
            return Ok(file);
        }
    }
    Err(io::ErrorKind::InvalidInput.into())
}

/// 打开失败是否因为最后一级是符号链接（`O_NOFOLLOW` 在 Linux、macOS 上返回 `ELOOP`，部分 BSD 返回 `EMLINK`）。
pub fn is_nofollow_refusal(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(code) if code == libc::ELOOP || code == libc::EMLINK
    )
}

/// 打开失败是否因为目标是打不开的特殊文件（套接字等返回 `ENXIO`，无后端的设备节点返回 `ENODEV`）。
pub fn is_special_refusal(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(code) if code == libc::ENXIO || code == libc::ENODEV
    )
}

/// 句柄在本进程文件系统视图里的当前路径（读 `/proc/self/fd/N` 的链接）：已解析全部符号链接。
/// 文件被删除后带 ` (deleted)` 后缀。`/proc` 不可用时返回 `NotFound`。
#[cfg(target_os = "linux")]
pub fn proc_fd_path(file: &File) -> io::Result<std::path::PathBuf> {
    use std::os::fd::AsRawFd;
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

fn c_path(path: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "路径含 NUL 字符"))
}

/// 路径所在文件系统对非特权用户的可用字节数（`statvfs`：可用块数乘以基本块大小）。
// 字段类型随平台不同（u32 / u64 / c_ulong），统一转 u64。
#[allow(clippy::unnecessary_cast)]
pub fn free_space(path: &Path) -> io::Result<u64> {
    let c_path = c_path(path)?;
    // SAFETY: statvfs 是没有引用的 C 结构，全零是有效的初始值。
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: c_path 以 NUL 结尾；stat 是有效的可写结构。
    let result = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    let block = if stat.f_frsize != 0 {
        stat.f_frsize
    } else {
        stat.f_bsize
    };
    Ok((stat.f_bavail as u64).saturating_mul(block as u64))
}

/// `statfs` 的文件系统类型魔数（`f_type` 的低 32 位），用于识别伪文件系统（`source::is_pseudo_fs_magic`）
/// 与没有访问控制的文件系统（`volume::classify_linux_magic`）。
#[cfg(target_os = "linux")]
#[allow(clippy::unnecessary_cast)]
pub fn statfs_type(path: &Path) -> io::Result<u64> {
    let c_path = c_path(path)?;
    // SAFETY: statfs 是没有引用的 C 结构，全零是有效的初始值。
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: c_path 以 NUL 结尾；stat 是有效的可写结构。
    let result = unsafe { libc::statfs(c_path.as_ptr(), &mut stat) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((stat.f_type as u64) & 0xFFFF_FFFF)
}

/// 同 [`statfs_type`]，但按已打开的句柄取（`fstatfs`）：判定的是句柄真正指向的对象所在的文件系统。
#[cfg(target_os = "linux")]
#[allow(clippy::unnecessary_cast)]
pub fn fstatfs_type(file: &File) -> io::Result<u64> {
    use std::os::fd::AsRawFd;
    // SAFETY: statfs 是没有引用的 C 结构，全零是有效的初始值。
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: 描述符在 file 存活期间有效；stat 是有效的可写结构。
    let result = unsafe { libc::fstatfs(file.as_raw_fd(), &mut stat) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((stat.f_type as u64) & 0xFFFF_FFFF)
}

/// `statfs` 的文件系统类型名（如 `apfs`、`devfs`）。
#[cfg(target_os = "macos")]
pub fn statfs_type_name(path: &Path) -> io::Result<String> {
    Ok(statfs_name_and_flags(path)?.0)
}

/// `statfs` 的文件系统类型名与挂载标志（`f_flags`，如 `MNT_IGNORE_OWNERSHIP`）。
#[cfg(target_os = "macos")]
pub fn statfs_name_and_flags(path: &Path) -> io::Result<(String, u32)> {
    let c_path = c_path(path)?;
    // SAFETY: statfs 是没有引用的 C 结构，全零是有效的初始值。
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: c_path 以 NUL 结尾；stat 是有效的可写结构。
    let result = unsafe { libc::statfs(c_path.as_ptr(), &mut stat) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(name_and_flags(&stat))
}

/// 同 [`statfs_name_and_flags`]，但按已打开的句柄取（`fstatfs`）。
#[cfg(target_os = "macos")]
pub fn fstatfs_name_and_flags(file: &File) -> io::Result<(String, u32)> {
    use std::os::fd::AsRawFd;
    // SAFETY: statfs 是没有引用的 C 结构，全零是有效的初始值。
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: 描述符在 file 存活期间有效；stat 是有效的可写结构。
    let result = unsafe { libc::fstatfs(file.as_raw_fd(), &mut stat) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(name_and_flags(&stat))
}

#[cfg(target_os = "macos")]
fn name_and_flags(stat: &libc::statfs) -> (String, u32) {
    let name: Vec<u8> = stat
        .f_fstypename
        .iter()
        .take_while(|&&unit| unit != 0)
        .map(|&unit| unit as u8)
        .collect();
    (String::from_utf8_lossy(&name).into_owned(), stat.f_flags)
}

// ---------- 子进程峰值内存 ----------

/// `ru_maxrss` 的单位：macOS 为字节，Linux 与其他系统为 KiB。
const MAXRSS_UNIT: u64 = if cfg!(target_os = "macos") { 1 } else { 1024 };

/// 等待子进程退出并取它的峰值常驻内存（`wait4` 的 `rusage.ru_maxrss`），返回（退出状态，峰值字节数）。
///
/// 先关闭子进程的标准输入（与 `Child::wait` 一致，避免子进程等输入而不退出）。`wait4` 会回收子进程，
/// 之后再对同一个 `Child` 调用 `wait` 或 `try_wait` 会得到 `ECHILD` 错误，调用者不要再等它。
pub fn wait_with_peak_memory(child: &mut Child) -> io::Result<(ExitStatus, Option<u64>)> {
    use std::os::unix::process::ExitStatusExt;
    drop(child.stdin.take());
    let pid = libc::pid_t::try_from(child.id())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "进程号超出范围"))?;
    let mut status: libc::c_int = 0;
    // SAFETY: rusage 是没有引用的 C 结构，全零是有效的初始值。
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: status 与 usage 是有效的可写变量；pid 是本进程的子进程。
        let result = unsafe { libc::wait4(pid, &mut status, 0, &mut usage) };
        if result == pid {
            break;
        }
        if result == -1 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        return Err(io::Error::other("wait4 返回了意外的进程号"));
    }
    let peak = u64::try_from(usage.ru_maxrss)
        .ok()
        .map(|units| units.saturating_mul(MAXRSS_UNIT));
    Ok((ExitStatus::from_raw(status), peak))
}

/// 制造崩溃与读取转储相关状态的辅助函数，只供崩溃探针与测试使用（ADR-0026 第 7 条 c）。
#[cfg(feature = "crash-probe")]
pub mod probe {
    use std::os::unix::fs::MetadataExt;

    /// 向空指针写入：SIGSEGV。
    pub fn access_violation() -> ! {
        // SAFETY: 故意制造崩溃。
        unsafe { std::ptr::null_mut::<u8>().write_volatile(1) };
        std::process::abort()
    }

    /// 一行状态：DUMPABLE（Linux）、RLIMIT_CORE、/proc/self 的属主（非 root 且不可转储时应为 0）。
    pub fn info() -> String {
        let mut limit = libc::rlimit {
            rlim_cur: 1,
            rlim_max: 1,
        };
        // SAFETY: limit 是有效的可写 rlimit 结构。
        let result = unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut limit) };
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let dumpable = i64::from(super::get_dumpable());
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let dumpable = -1i64;
        let proc_uid = std::fs::metadata("/proc/self")
            .map(|metadata| i64::from(metadata.uid()))
            .unwrap_or(-1);
        format!(
            "DUMPABLE={dumpable} RLIMIT_CORE={}/{} (rc={result}) PROC_SELF_UID={proc_uid} EUID={}",
            limit.rlim_cur,
            limit.rlim_max,
            super::euid()
        )
    }
}

/// macOS 的 `sysctlbyname` 读一个整数（`hw.memsize`、`hw.physicalcpu`；LLM-008）。读不到为 `None`。
#[cfg(target_os = "macos")]
pub fn sysctl_u64(name: &str) -> Option<u64> {
    let name = std::ffi::CString::new(name).ok()?;
    let mut value: u64 = 0;
    let mut size = std::mem::size_of::<u64>();
    // SAFETY：`name` 是以 NUL 结尾的 C 字符串；输出缓冲是一个 u64，`size` 传入它的大小，内核按 `size` 写入并回写实际长度。
    let status = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&raw mut value).cast(),
            &raw mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if status != 0 {
        return None;
    }
    // hw.physicalcpu 是 32 位整数：按回写的长度取。
    match size {
        8 => Some(value),
        4 => Some(value & 0xffff_ffff),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    /// 真实的信号：装上处理函数后，向本进程发一次 `SIGINT` 只置标志、进程照常运行，退出码记为 130。
    /// 只发一次：第二次会按设计结束测试进程；本进程里也没有别的测试碰进程级的中断状态。
    /// 测试进程启动时 `SIGINT` 就被忽略（`nohup` 等）时处理函数按设计不接管，这时跳过。
    // REQ: NFR-005
    #[test]
    fn nfr_005_the_first_sigint_sets_the_flag_without_exiting() {
        // SAFETY: 只读当前设置，见 `install_interrupt_handler`。
        let ignored = unsafe {
            let mut previous = std::mem::MaybeUninit::<libc::sigaction>::uninit();
            assert_eq!(
                libc::sigaction(libc::SIGINT, std::ptr::null(), previous.as_mut_ptr()),
                0
            );
            previous.assume_init().sa_sigaction == libc::SIG_IGN
        };
        if ignored {
            eprintln!("SIGINT 在测试进程里被忽略，跳过");
            return;
        }
        let interrupt = crate::interrupt::install().expect("安装处理函数");
        let again = crate::interrupt::install().expect("重复安装是幂等的");
        assert!(!interrupt.requested());
        // SAFETY: 向本线程发信号；处理函数已装好，第一次不会结束进程。`raise` 在处理函数返回后才返回。
        assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
        assert!(interrupt.requested() && again.requested(), "同一个标志");
        assert_eq!(
            interrupt.exit_code(),
            Some(crate::interrupt::EXIT_CODE_INTERRUPT)
        );
    }
}
