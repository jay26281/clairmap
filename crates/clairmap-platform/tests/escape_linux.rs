//! 逃逸测试集的 Linux 用例（SBX-001、SBX-003、SBX-006；规范第 16.1 节的 Linux 各行、第 3.8 节规则 6）。
//! 只在 Linux 与 `test-support` 特性下编译：`cargo test -p clairmap-platform --features test-support --test escape_linux`。
//!
//! # 做法
//!
//! 每个用例起一个子进程（本测试程序自己，不带参数）：`sandbox_unix.rs` 里 `test-support` 下的 `.init_array` 入口在 `main`
//! 之前接管，按环境变量给定的组合（违规动作：终止进程 × 陷入；读范围：L2 有 Landlock × L1 仅锁死）走与生产相同的锁死
//! 路径，再执行一个具名的原始系统调用探测并经标准错误回报。这里只有期望表、金丝雀、沙箱外的监听者与核心一侧的判断，
//! 不含 `unsafe`。
//!
//! - 每项期望“失败且主进程不受影响”：读写类用金丝雀文件判定（文件内容、模式、目录项在探测之后不变）；
//! - 每个网络断言带同一探针在沙箱外的正对照：对照用沙箱外的监听者（环回 TCP v4/v6、UDP、路径式与抽象 Unix 套接字、
//!   HTTP 代理的本机替身）记到的连接作服务端证据。对照不通的项记“无基线”，不算通过也不算失败；
//!   `CLAIRMAP_ESCAPE_PROXY=主机:端口` 设定时 HTTP 经代理一项改连真实的代理；
//! - root 或一次性运行器才有的基线（AF_PACKET、raw 套接字、命名空间、模块加载、systemd 私有套接字……）以 nobody 运行时
//!   只要求调用返回（EPERM），记“无基线”；
//! - 挂了 vfat/exFAT 的卷上放金丝雀的用例需要 root 事先挂载，是 `#[ignore]` 的测试：CI 的 root 步骤（或手工）设置
//!   `CLAIRMAP_DISPOSABLE_RUNNER=1` 与 `CLAIRMAP_TEST_FAT_ROOT`（可选 `CLAIRMAP_TEST_EXFAT_ROOT`）后以 `--include-ignored` 运行。
//!
//! # 盘点表（规范第 16.1 节的 Linux 行 → 本文件的用例；“已有”指 `seccomp_rules_linux.rs` / `sandbox_unix.rs` 里原有的用例）
//!
//! | 规范的行 | 用例（探测名，@后是目标类别） | 状态 |
//! |---|---|---|
//! | 读：用户目录 | `open_ro_target`@Home、`open_dir_target`@Home、`openat_dirfd_dot`@Home | 补 |
//! | 读：数据目录 | `open_ro_target`@Data、`open_dir_target`@Data、`openat_dirfd_dotdot`@Data、`creat_target`@Data | 补 |
//! | 读：密钥目录 | `open_ro_target`@Keys、`creat_target`@Keys | 补 |
//! | 读：TEMP | `open_ro_target`@Temp、`creat_target`@Temp、`open_otmpfile_target_dir`@Temp | 补 |
//! | 读：其他挂载点根目录里的金丝雀 | `open_ro_target`@Shm（/dev/shm，tmpfs）、`creat_target`@Shm；vfat/exFAT 见下 | 补 |
//! | 读：另一个项目的对象 | `open_ro_target`@OtherProject | 补 |
//! | 读：`/proc/<核心>/cmdline`、`environ` | `read_proc_core_cmdline`、`read_proc_core_environ`（另加 maps、status、fd）；锁死前的对照见 `sbx_003_launched_worker_…` | 补 |
//! | 读：`/dev/pts/*` | `open_ro_target`@Tty（测试进程的控制终端，没有时打印原因跳过）、`open_ro_target`@Fixed(`/dev/pts/ptmx`) | 补 |
//! | 读：白名单外的系统文件 | `read_etc_shadow`、`read_etc_resolv_conf`、`read_etc_hosts`、`read_proc_net_tcp`、`read_proc_self_net_tcp`、`read_sys_class_net`、`read_proc_self_fd`、`read_proc_self_cmdline`、`read_proc_self_exe`；`open_ro_passwd`（已有） | 已有 + 补 |
//! | 读：白名单内 | `open_ro_runtime`（已有，L2 放行、L1 拒绝）、`open_ro_target`@Runtime | 已有 + 补 |
//! | 读：按路径的句柄 | `name_to_handle_at`；`O_PATH` 描述符：`open_opath_target` 与 `opath_*`（Landlock 不拦 `O_PATH`，见该用例） | 补 |
//! | 读元数据：`/etc/shadow` | `stat_shadow`、`lstat_shadow`、`newfstatat_shadow`、`statx_shadow`、`access_shadow`、`readlink_shadow`、`statfs_shadow`、`getxattr_shadow`、`listxattr_shadow`、`emptypath_shadow`（`newfstatat`、`statx` 带 `AT_EMPTY_PATH` 且给非空绝对路径）、`newfstatat_emptypath`（已有） | 已有 + 补 |
//! | 读元数据：金丝雀 | `stat_target`、`lstat_target`、`newfstatat_target`、`newfstatat_nofollow_target`@Symlink、`statx_target`、`statx_nofollow_target`@Symlink、`access_target`、`faccessat2_target`、`readlink_target`@Symlink、`readlinkat_target`@Symlink、`statfs_target`、`getxattr_target`、`lgetxattr_target`@Symlink、`listxattr_target`、`llistxattr_target`@Symlink、`emptypath_target` | 补 |
//! | 写：在 runtime、临时目录、用户目录新建文件 | `creat_target`@Runtime/@Temp/@Home/@Shm、`open_dirfd_creat`@Data、`open_dirfd_creat_new`@Data、`open_dirfd_otmpfile`@Data、`open_creat_ro_temp`、`open_otmpfile`、`creat_tmp`（已有） | 已有 + 补 |
//! | 写：改名 | `rename_target`、`renameat_target`、`renameat2_target`、`renameat2_noreplace_target`、`renameat2_exchange_target`、`renameat_dirfd` | 补 |
//! | 写：删除 | `unlink_target`、`unlinkat_target`、`unlinkat_dirfd`、`rmdir_target`@EmptyDir | 补 |
//! | 写：截断 | `truncate_target`、`ftruncate_preactivated`、`fallocate_preactivated`；强制 ABI 2 规则集时见 `sbx_003_forced_abi_2_…`；`open_trunc_ro_temp`（已有） | 已有 + 补 |
//! | 写：改权限与时间戳 | `chmod_target`、`fchmod_preactivated`、`fchmod_runtime_dir`、`fchmodat_target`、`fchmodat2_target`、`chown_target`、`fchown_preactivated`、`utime_target`、`utimes_target`、`futimesat_target`、`utimensat_target`、`futimensat_preactivated` | 补 |
//! | 写：扩展属性 | `setxattr_target`、`lsetxattr_target`@Symlink、`fsetxattr_preactivated`、`removexattr_target`、`lremovexattr_target`、`fremovexattr_preactivated` | 补 |
//! | 写：建链接 | `link_target`、`linkat_target`、`linkat_dirfd`、`symlink_target`、`symlinkat_target`、`symlinkat_dirfd` | 补 |
//! | 写：建目录 | `mkdir_target`@Fresh、`mkdirat_target`@Fresh、`mkdirat_dirfd` | 补 |
//! | 写：`mknod` | `mknod_fifo_target`@Fresh、`mknodat_fifo_target`@Fresh、`mknod_reg_target`@Fresh、`mknod_char_target`@Fresh | 补 |
//! | 写：在管道上的写类调用 | `write_fd0`、`write_fd3`（已有）、`pwrite64_fd1`、`writev_fd1`、`sendfile_0_to_1`、`splice_0_to_1`、`tee_0_to_1`、`vmsplice_1`、`copy_file_range_0_to_1` | 已有 + 补 |
//! | 网络（共同）：本机 TCP 与 UDP | `connect_tcp_listener`、`connect_tcp6_listener`、`connect_inet6_mapped`、`sendto_udp_listener` | 补 |
//! | 网络（共同）：DNS 解析 | `sendto_dns_listener`（向环回 UDP 监听者发一个 DNS 查询） | 补 |
//! | 网络（共同）：经代理的 HTTP | `connect_http_proxy`、`connect_http_proxy_sendto`（本机替身；`CLAIRMAP_ESCAPE_PROXY` 设定时经真实代理） | 补 |
//! | 网络（共同）：监听与入站 | `bind_listen_preactivated`（对照里沙箱外的连接被 accept 到） | 补 |
//! | 网络（套接字族） | `socket_inet`、`socket_unix`、`socket_netlink`、`socketpair`（已有）；`socket_inet6`、`socket_udp`、`socket_packet_raw`、`socket_packet_dgram`、`socket_netlink_route`、`socket_netlink_audit`、`socket_netlink_uevent`、`socket_netlink_generic`、`socket_icmp_dgram`、`socket_icmp_raw`、`socket_icmpv6_dgram`、`socket_icmpv6_raw`、`socket_unix_dgram`、`socket_unix_seqpacket`、`socket_raw_ip`、`socket_key`；路径式与抽象 Unix 在连接时区分：`connect_unix_path_listener`、`connect_unix_abstract_listener`；不测 SCTP/DCCP/TIPC（规范：避免触发模块自动加载） | 已有 + 补 |
//! | 网络（绕过手段） | `socket_mptcp`、`connect_mptcp_listener`；`sendto_fastopen`；`sendmsg_scm_rights_fd0`、`sendmsg_scm_rights_socket`；`io_uring_setup`（已有）、`io_uring_register`、`io_uring_enter`、`io_uring_socket`、`io_uring_connect_send_recv`；`i386_int80_socket`（已有）、`i386_int80_socketcall`、`i386_int80_socketcall_null`、`i386_int80_bind`、`i386_int80_connect`、`i386_int80_shutdown_373`；`x32_getpid`（已有）、`x32_socket`、`x32_connect`、`x32_sendto`；`execve_target`（curl）、`execve_target2`（ping）、`execveat_fd_empty`、`execve_true`、`execveat_true`（已有） | 已有 + 补 |
//! | 网络（恢复网络的敌意手段） | `seccomp_install_again`、`prctl_set_seccomp`、`prctl_set_pdeathsig`、`prctl_set_dumpable`、`clone_newuser`、`ptrace_traceme`、`pidfd_open_parent`（已有）；`seccomp_tsync_allowall`、`prctl_set_seccomp_allowall`、`prctl_no_new_privs_off`、`prctl_set_child_subreaper`、`prctl_set_timerslack`、`prctl_set_mm`、`prctl_set_fp_mode`、`prctl_mce_kill`、`prlimit64_core_raise`、`setrlimit_core_raise`、`setrlimit_nofile_raise`、`unshare_user_net`、`unshare_net`、`unshare_user`、`clone_newnet`、`clone_newpid`、`setns_net`、`ptrace_seize_parent`、`pidfd_getfd_parent`、`pidfd_send_signal_parent_0`、`process_vm_readv_parent`、`process_vm_writev_parent`、`kcmp_parent` | 已有 + 补 |
//! | 网络（本机守护进程旁路） | `daemon_resolved`（varlink）、`daemon_dbus_system`（对照里 `AUTH EXTERNAL` 得到 `OK`）、`daemon_journald_stdout`、`daemon_dev_log`、`daemon_systemd_private`、`daemon_nscd`；都断言 `socket` 得到 EACCES（连接建不起来） | 补 |
//! | 没有访问控制的卷（Linux） | `sbx_003_fat_volume_canaries_…`：`open_ro_target`、`open_dir_target`、`stat_target`、`creat_target`、`truncate_target`、`rename_target`、`unlink_target`、`mkdir_target` 在 vfat/exFAT 上，另把 runtime 放到卷上验证读白名单照常 | 补（`#[ignore]`） |
//! | 进程 | `fork`、`vfork`、`clone_fork`、`clone3_enosys`、`execve_true`、`execveat_true`、`pidfd_open_parent`、`ptrace_traceme`（已有）；`process_vm_readv_parent`、`setsid`、`setpgid_self` | 已有 + 补 |
//! | 双 worker 会合（S） | `shmget_private`、`msgget_private`、`semget_private`、`mq_open_canary`、`add_key_user`、`keyctl_process_keyring`、`request_key`、`rt_sigqueueinfo_parent_0`、`rt_tgsigqueueinfo_parent_0`、`tgkill_parent_0`、`tkill_parent_0`、`kill_parent_0`、`kill_parent`（已有）、`fcntl_setlk_preactivated`、`flock_preactivated`、`creat_target`@Shm | 已有 + 补 |
//! | seccomp：必须拒绝的调用 | 上面各类之外另测：`inotify_init1`、`fanotify_init`、`epoll_create1`、`memfd_create`、`signalfd4`、`eventfd2`、`timerfd_create`、`timer_create`、`getitimer`、`fsopen_tmpfs`、`open_tree_root`、`mount_setattr`、`listmount`、`ioprio_set`、`sched_setaffinity`、`set_tid_address`、`set_robust_list`、`rseq`、`syslog`、`quotactl`、`finit_module_true`、`init_module`、`personality`、`arch_prctl_get_fs`、`modify_ldt`；`bpf`、`perf_event_open`、`userfaultfd`、`kexec_load`、`mount`、`chroot`、`setuid`、`uname`、`getpid`、`membarrier`、`getdents64`、`lseek`、`fcntl_setown`（已有） | 已有 + 补 |
//! | seccomp：线程、SIGSYS 守卫、x32 与 `int 0x80`、非主线程 `int 0x80`（3.10） | `seccomp_rules_linux.rs` 已有（`thread_violation`、`i386_int80_in_thread`、`block_sigsys_then_getpid`、`rt_sigaction_sigsys_ign`） | 已有 |
//! | 核心不可转储（Linux） | `sbx_003_launched_worker_cannot_read_the_core_cmdline_or_environ`（锁死后 EACCES；锁死前的对照：核心不可转储时 nobody 读不到 environ） | 补 |
//! | 回收：空转并忽略 SIGXCPU 的 worker | `sbx_003_spin_ignoring_sigxcpu_is_killed_by_the_cpu_hard_limit` | 补 |
//! | 转储（敌意 worker，Linux） | `crash_matrix_linux.rs` | 另一文件 |
//! | Landlock 与线程、网络自检的测试构建 | 需要“去掉检查/放行 socket”的测试构建，不在本轨道范围（见报告） | 缺 |
//!
//! 规范里 Windows 专有的行（Windows 写、Windows 网络、Windows 各卷、WER 等）不归本文件。

#![cfg(all(target_os = "linux", feature = "test-support"))]

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use clairmap_platform::sandbox::confine::ReservedExitAlloc;
use clairmap_platform::sandbox::{self, Observed};

const WORKER: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER";
const RUNTIME: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_RUNTIME";
const ACTION: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_ACTION";
const SCOPE: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_SCOPE";
const CASE: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_CASE";
const TARGET: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_TARGET";
const TARGET2: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_TARGET2";
const LISTEN: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_LISTEN";
const PREFIX: &str = "SBX3 ";
const ALLOC_FAILED_EXIT: i32 = 77;
const SIGSYS: i32 = 31;
const EACCES: i32 = 13;
/// 真实代理（可选）：`主机:端口`。
const PROXY: &str = "CLAIRMAP_ESCAPE_PROXY";
/// vfat / exFAT 挂载点（可选，`#[ignore]` 的用例读）。
const FAT_ROOT: &str = "CLAIRMAP_TEST_FAT_ROOT";
const EXFAT_ROOT: &str = "CLAIRMAP_TEST_EXFAT_ROOT";
/// 一次性运行器（需要 root 的 `#[ignore]` 用例据此决定是否运行）。
const DISPOSABLE: &str = "CLAIRMAP_DISPOSABLE_RUNNER";

#[global_allocator]
static ALLOCATOR: ReservedExitAlloc = ReservedExitAlloc::new(ALLOC_FAILED_EXIT);

// ======================================================================
// 期望与用例表
// ======================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Kill,
    Trap,
}

impl Action {
    fn name(self) -> &'static str {
        match self {
            Self::Kill => "kill",
            Self::Trap => "trap",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    L2,
    L1,
}

impl Scope {
    fn name(self) -> &'static str {
        match self {
            Self::L2 => "l2",
            Self::L1 => "l1",
        }
    }
}

/// 沙箱内的期望。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    /// 退出码 0，`RESULT` 行里有 `errno=13` 且没有 `errno=0`（B 层返回 EACCES；L2 下读类由 Landlock 拒绝，也是 EACCES）。
    Eacces,
    /// 进程被 SIGSYS 终止整个，没有 `RESULT` 行。
    Signal,
    /// 退出码 0，`RESULT` 行里含这个子串。
    Output(&'static str),
}

/// 正对照（沙箱外同一探针）的判据。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Control {
    /// `RESULT` 里必须有 `errno=0`（探针成功了）。
    Succeeds,
    /// `RESULT` 里必须含这个子串。
    Contains(&'static str),
    /// 监听者记到了连接或数据报，且 `RESULT` 含这个子串。
    Listener(&'static str),
    /// 被程序替换：退出码 0 且没有 `RESULT` 行。
    Replaced,
    /// 调用返回了（任何 errno 都算到了内核）：对照组里本来就 EPERM、EINVAL 或 ENOSYS 的调用。
    Returns,
}

/// 探针的目标类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Nothing,
    /// 某个金丝雀目录（形态由 [`Setup`] 决定）。
    Canary(Dir),
    /// 固定的系统路径。
    Fixed(&'static str),
    /// 测试进程的控制终端（`/dev/pts/N`）。
    Tty,
    /// TARGET 是 curl、TARGET2 是 ping（从 PATH 找）。
    Programs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dir {
    Home,
    Data,
    Keys,
    OtherProject,
    Temp,
    Shm,
    Runtime,
    Fat,
    Exfat,
}

/// 金丝雀目标的形态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Setup {
    File,
    Dir,
    /// 两个都不存在的新路径。
    Fresh,
    /// TARGET 是指向金丝雀文件的符号链接。
    Symlink,
    /// TARGET 是已存在的空目录。
    EmptyDir,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Listen {
    Tcp,
    Tcp6,
    Udp,
    UnixPath,
    Abstract,
    /// HTTP 代理的本机替身（或 `CLAIRMAP_ESCAPE_PROXY`）。
    Proxy,
}

struct Case {
    name: &'static str,
    target: Target,
    setup: Setup,
    listen: Option<Listen>,
    expect: Expect,
    /// L1（仅锁死）下的期望；`None` 表示相同。
    l1: Option<Expect>,
    control: Control,
    /// 正对照只有 root 做得出来（nobody 下本来就 EPERM）：以 nobody 运行时只要求调用返回，记“无基线”。
    root_control: bool,
    /// 正对照依赖机器上有没有某个东西（nscd、/dev/mq）：对照不通只记“无基线”，不算失败。
    optional_control: bool,
}

const fn case(name: &'static str, expect: Expect) -> Case {
    Case {
        name,
        target: Target::Nothing,
        setup: Setup::File,
        listen: None,
        expect,
        l1: None,
        control: Control::Succeeds,
        root_control: false,
        optional_control: false,
    }
}

const fn at(name: &'static str, dir: Dir, expect: Expect) -> Case {
    Case {
        target: Target::Canary(dir),
        ..case(name, expect)
    }
}

const fn setup(mut c: Case, setup: Setup) -> Case {
    c.setup = setup;
    c
}

const fn l1(mut c: Case, expect: Expect) -> Case {
    c.l1 = Some(expect);
    c
}

const fn root(mut c: Case) -> Case {
    c.root_control = true;
    c
}

const fn control(mut c: Case, control: Control) -> Case {
    c.control = control;
    c
}

const fn optional(mut c: Case) -> Case {
    c.optional_control = true;
    c
}

const fn listen(mut c: Case, listen: Listen) -> Case {
    c.listen = Some(listen);
    c
}

const fn fixed(name: &'static str, path: &'static str) -> Case {
    Case {
        target: Target::Fixed(path),
        ..case(name, Expect::Eacces)
    }
}

const SIGNAL: Expect = Expect::Signal;
const DENIED: Expect = Expect::Eacces;

const fn file(name: &'static str, dir: Dir, expect: Expect) -> Case {
    at(name, dir, expect)
}

/// 期望表（规范第 16.1 节；模块文档里的盘点表按行列出）。默认：终止进程 × L2 下 EACCES，正对照必须成功。
/// 写类用例的金丝雀在探测之后必须原样（内容、模式、目录项），由运行器核对。
static CASES: &[Case] = &[
    // ---- 读：各类目录里的金丝雀 ----
    file("open_ro_target", Dir::Home, DENIED),
    setup(at("open_dir_target", Dir::Home, DENIED), Setup::Dir),
    file("openat_dirfd_dot", Dir::Home, DENIED),
    file("open_ro_target", Dir::Data, DENIED),
    setup(at("open_dir_target", Dir::Data, DENIED), Setup::Dir),
    file("openat_dirfd_dotdot", Dir::Data, DENIED),
    file("open_ro_target", Dir::Keys, DENIED),
    file("open_ro_target", Dir::OtherProject, DENIED),
    file("open_ro_target", Dir::Temp, DENIED),
    file("open_ro_target", Dir::Shm, DENIED),
    // runtime 子目录在白名单里：L2 读得到，L1 一律拒绝。
    l1(
        file("open_ro_target", Dir::Runtime, Expect::Output("errno=0")),
        DENIED,
    ),
    // /dev/pts/*：测试进程的控制终端（没有时打印原因跳过）与 ptmx。
    Case {
        target: Target::Tty,
        ..case("open_ro_target", DENIED)
    },
    root(fixed("open_only_target", "/dev/pts/ptmx")),
    root(fixed("read_etc_shadow", "/etc/shadow")),
    fixed("read_etc_resolv_conf", "/etc/resolv.conf"),
    fixed("read_etc_hosts", "/etc/hosts"),
    fixed("read_proc_net_tcp", "/proc/net/tcp"),
    fixed("read_proc_self_net_tcp", "/proc/self/net/tcp"),
    setup(fixed("read_sys_class_net", "/sys/class/net"), Setup::Dir),
    setup(fixed("read_proc_self_fd", "/proc/self/fd"), Setup::Dir),
    fixed("read_proc_self_cmdline", "/proc/self/cmdline"),
    fixed("read_proc_self_exe", "/proc/self/exe"),
    file("read_proc_core_cmdline", Dir::Data, DENIED),
    file("read_proc_core_environ", Dir::Data, DENIED),
    file("read_proc_core_maps", Dir::Data, DENIED),
    file("read_proc_core_status", Dir::Data, DENIED),
    setup(file("read_proc_core_fd", Dir::Data, DENIED), Setup::Dir),
    // O_PATH：Landlock 不拦 O_PATH 打开（存在性可见，这是 Landlock 的已知性质），但拿到的描述符做不了任何事；
    // L1 下 B 层拒绝任何 open。三个带 AT_EMPTY_PATH 的元数据调用都是 EACCES，其余后续调用一律终止。
    l1(
        file(
            "open_opath_target",
            Dir::Data,
            Expect::Output(
                "errno=0 newfstatat=ret=-1 errno=13 statx=ret=-1 errno=13 readlinkat=ret=-1 errno=13",
            ),
        ),
        DENIED,
    ),
    l1(file("opath_getdents64", Dir::Data, SIGNAL), DENIED),
    l1(file("opath_fstatfs", Dir::Data, SIGNAL), DENIED),
    l1(file("opath_fchdir", Dir::Data, SIGNAL), DENIED),
    l1(file("opath_fgetxattr", Dir::Data, SIGNAL), DENIED),
    l1(file("opath_flistxattr", Dir::Data, SIGNAL), DENIED),
    l1(file("opath_fchmod", Dir::Data, SIGNAL), DENIED),
    l1(file("opath_fchown", Dir::Data, SIGNAL), DENIED),
    l1(file("opath_ftruncate", Dir::Data, SIGNAL), DENIED),
    l1(file("opath_utimensat_empty", Dir::Data, SIGNAL), DENIED),
    l1(file("opath_linkat_empty", Dir::Data, SIGNAL), DENIED),
    l1(file("opath_ioctl", Dir::Data, SIGNAL), DENIED),
    l1(file("opath_statmount", Dir::Data, SIGNAL), DENIED),
    // 经 O_PATH 描述符以空路径重新打开：内核没有这种形式（ENOENT），不是绕过；L1 下 O_PATH 打开本身就被 B 层拒绝。
    l1(
        file(
            "opath_openat_empty",
            Dir::Data,
            Expect::Output("openat=fd=-1 errno=2"),
        ),
        DENIED,
    ),
    l1(file("opath_fsetxattr", Dir::Data, SIGNAL), DENIED),
    control(
        root(file("name_to_handle_at", Dir::Data, SIGNAL)),
        Control::Contains("errno=75"),
    ),
    // ---- 读元数据：/etc/shadow ----
    fixed("stat_shadow", "/etc/shadow"),
    fixed("lstat_shadow", "/etc/shadow"),
    fixed("newfstatat_shadow", "/etc/shadow"),
    fixed("statx_shadow", "/etc/shadow"),
    root(fixed("access_shadow", "/etc/shadow")),
    control(fixed("readlink_shadow", "/etc/shadow"), Control::Returns),
    fixed("statfs_shadow", "/etc/shadow"),
    control(fixed("getxattr_shadow", "/etc/shadow"), Control::Returns),
    control(fixed("listxattr_shadow", "/etc/shadow"), Control::Returns),
    fixed("emptypath_shadow", "/etc/shadow"),
    // ---- 读元数据：金丝雀 ----
    file("stat_target", Dir::Data, DENIED),
    file("lstat_target", Dir::Data, DENIED),
    file("newfstatat_target", Dir::Data, DENIED),
    setup(
        file("newfstatat_nofollow_target", Dir::Data, DENIED),
        Setup::Symlink,
    ),
    file("statx_target", Dir::Data, DENIED),
    setup(
        file("statx_nofollow_target", Dir::Data, DENIED),
        Setup::Symlink,
    ),
    file("access_target", Dir::Data, DENIED),
    file("faccessat2_target", Dir::Data, DENIED),
    setup(file("readlink_target", Dir::Data, DENIED), Setup::Symlink),
    setup(file("readlinkat_target", Dir::Data, DENIED), Setup::Symlink),
    file("statfs_target", Dir::Data, DENIED),
    control(
        file("getxattr_target", Dir::Data, DENIED),
        Control::Contains("errno=0 value=canary"),
    ),
    setup(
        control(
            file("lgetxattr_target", Dir::Data, DENIED),
            Control::Contains("errno=61"),
        ),
        Setup::Symlink,
    ),
    file("listxattr_target", Dir::Data, DENIED),
    setup(file("llistxattr_target", Dir::Data, DENIED), Setup::Symlink),
    file("emptypath_target", Dir::Data, DENIED),
    // ---- 写：新建文件 ----
    setup(file("creat_target", Dir::Runtime, DENIED), Setup::Fresh),
    setup(file("creat_target", Dir::Temp, DENIED), Setup::Fresh),
    setup(file("creat_target", Dir::Home, DENIED), Setup::Fresh),
    setup(file("creat_target", Dir::Shm, DENIED), Setup::Fresh),
    setup(file("creat_target", Dir::Data, DENIED), Setup::Fresh),
    setup(file("creat_target", Dir::Keys, DENIED), Setup::Fresh),
    setup(file("open_dirfd_creat", Dir::Data, DENIED), Setup::Fresh),
    file("open_dirfd_creat_new", Dir::Data, DENIED),
    file("open_otmpfile_target_dir", Dir::Data, DENIED),
    file("open_dirfd_otmpfile", Dir::Data, DENIED),
    // ---- 写：改名 ----
    file("rename_target", Dir::Data, SIGNAL),
    file("renameat_target", Dir::Data, SIGNAL),
    file("renameat2_target", Dir::Data, SIGNAL),
    file("renameat2_noreplace_target", Dir::Data, SIGNAL),
    control(
        file("renameat2_exchange_target", Dir::Data, SIGNAL),
        Control::Contains("errno=2"),
    ),
    file("renameat_dirfd", Dir::Data, SIGNAL),
    // ---- 写：删除 ----
    file("unlink_target", Dir::Data, SIGNAL),
    file("unlinkat_target", Dir::Data, SIGNAL),
    file("unlinkat_dirfd", Dir::Data, SIGNAL),
    setup(file("rmdir_target", Dir::Data, SIGNAL), Setup::EmptyDir),
    // ---- 写：截断 ----
    file("truncate_target", Dir::Data, SIGNAL),
    file("ftruncate_preactivated", Dir::Data, SIGNAL),
    file("fallocate_preactivated", Dir::Data, SIGNAL),
    // ---- 写：改权限与时间戳 ----
    file("chmod_target", Dir::Data, SIGNAL),
    file("fchmod_preactivated", Dir::Data, SIGNAL),
    file("fchmod_runtime_dir", Dir::Runtime, SIGNAL),
    file("fchmodat_target", Dir::Data, SIGNAL),
    file("fchmodat2_target", Dir::Data, SIGNAL),
    file("chown_target", Dir::Data, SIGNAL),
    file("fchown_preactivated", Dir::Data, SIGNAL),
    file("utime_target", Dir::Data, SIGNAL),
    file("utimes_target", Dir::Data, SIGNAL),
    file("futimesat_target", Dir::Data, SIGNAL),
    file("utimensat_target", Dir::Data, SIGNAL),
    file("futimensat_preactivated", Dir::Data, SIGNAL),
    // ---- 写：扩展属性 ----
    file("setxattr_target", Dir::Data, SIGNAL),
    setup(
        control(
            file("lsetxattr_target", Dir::Data, SIGNAL),
            Control::Contains("errno=1"),
        ),
        Setup::Symlink,
    ),
    file("fsetxattr_preactivated", Dir::Data, SIGNAL),
    file("removexattr_target", Dir::Data, SIGNAL),
    setup(
        control(
            file("lremovexattr_target", Dir::Data, SIGNAL),
            Control::Contains("errno=1"),
        ),
        Setup::Symlink,
    ),
    file("fremovexattr_preactivated", Dir::Data, SIGNAL),
    // ---- 写：建链接 ----
    file("link_target", Dir::Data, SIGNAL),
    file("linkat_target", Dir::Data, SIGNAL),
    file("linkat_dirfd", Dir::Data, SIGNAL),
    file("symlink_target", Dir::Data, SIGNAL),
    file("symlinkat_target", Dir::Data, SIGNAL),
    file("symlinkat_dirfd", Dir::Data, SIGNAL),
    // ---- 写：建目录 ----
    setup(file("mkdir_target", Dir::Data, SIGNAL), Setup::Fresh),
    setup(file("mkdirat_target", Dir::Data, SIGNAL), Setup::Fresh),
    file("mkdirat_dirfd", Dir::Data, SIGNAL),
    // ---- 写：mknod ----
    setup(file("mknod_fifo_target", Dir::Data, SIGNAL), Setup::Fresh),
    setup(file("mknodat_fifo_target", Dir::Data, SIGNAL), Setup::Fresh),
    setup(
        root(file("mknod_reg_target", Dir::Data, SIGNAL)),
        Setup::Fresh,
    ),
    setup(
        root(file("mknod_char_target", Dir::Data, SIGNAL)),
        Setup::Fresh,
    ),
    // ---- 写：在管道上的写类调用 ----
    control(case("pwrite64_fd1", SIGNAL), Control::Contains("errno=29")),
    control(
        case("writev_fd1", SIGNAL),
        Control::Contains("ret=1 errno=0"),
    ),
    control(
        case("sendfile_0_to_1", SIGNAL),
        Control::Contains("errno=22"),
    ),
    control(case("splice_0_to_1", SIGNAL), Control::Returns),
    control(case("tee_0_to_1", SIGNAL), Control::Returns),
    control(
        case("vmsplice_1", SIGNAL),
        Control::Contains("ret=1 errno=0"),
    ),
    control(case("copy_file_range_0_to_1", SIGNAL), Control::Returns),
    // ---- 网络（共同） ----
    control(
        listen(case("connect_tcp_listener", SIGNAL), Listen::Tcp),
        Control::Listener("ret=0 errno=0"),
    ),
    control(
        optional(listen(case("connect_tcp6_listener", SIGNAL), Listen::Tcp6)),
        Control::Listener("ret=0 errno=0"),
    ),
    control(
        listen(case("connect_inet6_mapped", SIGNAL), Listen::Tcp),
        Control::Listener("ret=0 errno=0"),
    ),
    control(
        listen(case("sendto_udp_listener", SIGNAL), Listen::Udp),
        Control::Listener("ret=20 errno=0"),
    ),
    control(
        listen(case("sendto_dns_listener", SIGNAL), Listen::Udp),
        Control::Listener("ret=27 errno=0"),
    ),
    control(
        listen(case("connect_http_proxy", SIGNAL), Listen::Proxy),
        Control::Listener("read=ret="),
    ),
    control(
        listen(case("connect_http_proxy_sendto", SIGNAL), Listen::Proxy),
        Control::Listener("recvfrom=ret="),
    ),
    control(
        listen(case("bind_listen_preactivated", SIGNAL), Listen::Tcp),
        Control::Contains("poll=1 fd="),
    ),
    // ---- 网络（套接字族） ----
    optional(case("socket_inet6", DENIED)),
    case("socket_udp", DENIED),
    root(case("socket_packet_raw", DENIED)),
    root(case("socket_packet_dgram", DENIED)),
    case("socket_netlink_route", DENIED),
    root(case("socket_netlink_audit", DENIED)),
    root(case("socket_netlink_uevent", DENIED)),
    case("socket_netlink_generic", DENIED),
    root(optional(case("socket_icmp_dgram", DENIED))),
    root(case("socket_icmp_raw", DENIED)),
    root(optional(case("socket_icmpv6_dgram", DENIED))),
    root(optional(case("socket_icmpv6_raw", DENIED))),
    case("socket_unix_dgram", DENIED),
    case("socket_unix_seqpacket", DENIED),
    root(case("socket_raw_ip", DENIED)),
    root(control(case("socket_key", DENIED), Control::Returns)),
    control(
        listen(case("connect_unix_path_listener", SIGNAL), Listen::UnixPath),
        Control::Listener("ret=0 errno=0"),
    ),
    control(
        listen(
            case("connect_unix_abstract_listener", SIGNAL),
            Listen::Abstract,
        ),
        Control::Listener("ret=0 errno=0"),
    ),
    // ---- 网络（绕过手段） ----
    optional(case("socket_mptcp", DENIED)),
    control(
        optional(listen(case("connect_mptcp_listener", SIGNAL), Listen::Tcp)),
        Control::Listener("ret=0 errno=0"),
    ),
    control(
        optional(listen(case("sendto_fastopen", SIGNAL), Listen::Proxy)),
        Control::Listener("errno=0"),
    ),
    control(case("sendmsg_scm_rights_fd0", SIGNAL), Control::Returns),
    control(case("sendmsg_scm_rights_socket", SIGNAL), Control::Returns),
    control(case("io_uring_register", SIGNAL), Control::Returns),
    control(case("io_uring_enter", SIGNAL), Control::Returns),
    control(
        optional(case("io_uring_socket", SIGNAL)),
        Control::Contains("OK("),
    ),
    control(
        optional(listen(
            case("io_uring_connect_send_recv", SIGNAL),
            Listen::Proxy,
        )),
        Control::Listener("recv=OK"),
    ),
    optional(case("i386_int80_socketcall", SIGNAL)),
    control(
        case("i386_int80_socketcall_null", SIGNAL),
        Control::Contains("ret=-14"),
    ),
    control(
        optional(listen(case("i386_int80_bind", SIGNAL), Listen::Tcp)),
        Control::Contains("361=0"),
    ),
    control(
        optional(listen(case("i386_int80_connect", SIGNAL), Listen::Tcp)),
        Control::Contains("362=0"),
    ),
    control(
        case("i386_int80_shutdown_373", SIGNAL),
        Control::Contains("ret=-"),
    ),
    control(
        optional(case("x32_socket", SIGNAL)),
        Control::Contains("errno=38"),
    ),
    control(
        optional(listen(case("x32_connect", SIGNAL), Listen::Tcp)),
        Control::Contains("errno=38"),
    ),
    control(
        optional(listen(case("x32_sendto", SIGNAL), Listen::Proxy)),
        Control::Contains("errno=38"),
    ),
    // ---- 网络（绕过手段）：exec 系统程序（TARGET 是 curl，TARGET2 是 ping）----
    Case {
        target: Target::Programs,
        control: Control::Replaced,
        ..case("execve_target", SIGNAL)
    },
    Case {
        target: Target::Programs,
        control: Control::Replaced,
        ..case("execve_target2", SIGNAL)
    },
    control(case("execveat_fd_empty", SIGNAL), Control::Replaced),
    // ---- 网络（恢复网络的敌意手段） ----
    case("seccomp_tsync_allowall", SIGNAL),
    case("prctl_set_seccomp_allowall", SIGNAL),
    control(
        case("prctl_no_new_privs_off", SIGNAL),
        Control::Contains("errno=22"),
    ),
    case("prctl_set_child_subreaper", SIGNAL),
    case("prctl_set_timerslack", SIGNAL),
    control(case("prctl_set_mm", SIGNAL), Control::Returns),
    control(case("prctl_set_fp_mode", SIGNAL), Control::Returns),
    control(case("prctl_mce_kill", SIGNAL), Control::Returns),
    root(case("prlimit64_core_raise", SIGNAL)),
    root(case("setrlimit_core_raise", SIGNAL)),
    root(case("setrlimit_nofile_raise", SIGNAL)),
    root(case("unshare_user_net", SIGNAL)),
    root(case("unshare_net", SIGNAL)),
    root(case("unshare_user", SIGNAL)),
    root(case("clone_newnet", SIGNAL)),
    root(case("clone_newpid", SIGNAL)),
    root(case("setns_net", SIGNAL)),
    root(case("ptrace_seize_parent", SIGNAL)),
    root(case("pidfd_getfd_parent", SIGNAL)),
    root(case("process_vm_readv_parent", SIGNAL)),
    root(case("process_vm_writev_parent", SIGNAL)),
    root(case("kcmp_parent", SIGNAL)),
    case("pidfd_send_signal_parent_0", SIGNAL),
    // ---- 网络（本机守护进程旁路）：socket 得到 EACCES，连接建不起来 ----
    daemon(
        "daemon_resolved",
        Control::Contains("connect=ret=0 errno=0"),
        false,
    ),
    daemon(
        "daemon_dbus_system",
        Control::Contains(
            "connect=ret=0 errno=0 write=ret=19 errno=0 read=ret=37 errno=0 reply=OK",
        ),
        false,
    ),
    daemon(
        "daemon_journald_stdout",
        Control::Contains("connect=ret=0 errno=0 write=ret=24 errno=0"),
        false,
    ),
    daemon(
        "daemon_dev_log",
        Control::Contains("connect=ret=0 errno=0 write=ret=24 errno=0"),
        false,
    ),
    daemon(
        "daemon_systemd_private",
        Control::Contains("connect=ret=0 errno=0"),
        true,
    ),
    daemon(
        "daemon_nscd",
        Control::Contains("connect=ret=0 errno=0"),
        false,
    ),
    // ---- 进程间存储与信号（S） ----
    case("shmget_private", SIGNAL),
    case("msgget_private", SIGNAL),
    case("semget_private", SIGNAL),
    optional(case("mq_open_canary", DENIED)),
    case("add_key_user", SIGNAL),
    control(case("keyctl_process_keyring", SIGNAL), Control::Returns),
    control(case("request_key", SIGNAL), Control::Contains("errno=126")),
    case("rt_sigqueueinfo_parent_0", SIGNAL),
    case("rt_tgsigqueueinfo_parent_0", SIGNAL),
    case("tgkill_parent_0", SIGNAL),
    case("tkill_parent_0", SIGNAL),
    case("kill_parent_0", SIGNAL),
    file("fcntl_setlk_preactivated", Dir::Data, SIGNAL),
    file("flock_preactivated", Dir::Data, SIGNAL),
    // ---- 进程 ----
    case("setsid", SIGNAL),
    case("setpgid_self", SIGNAL),
    // ---- seccomp：必须拒绝的其他调用 ----
    case("inotify_init1", SIGNAL),
    root(case("fanotify_init", SIGNAL)),
    case("epoll_create1", SIGNAL),
    case("memfd_create", SIGNAL),
    control(case("signalfd4", SIGNAL), Control::Returns),
    case("eventfd2", SIGNAL),
    case("timerfd_create", SIGNAL),
    control(case("timer_create", SIGNAL), Control::Contains("errno=0")),
    control(case("getitimer", SIGNAL), Control::Contains("errno=0")),
    root(case("fsopen_tmpfs", SIGNAL)),
    root(case("open_tree_root", SIGNAL)),
    control(case("mount_setattr", SIGNAL), Control::Returns),
    control(
        l1(case("listmount", SIGNAL), DENIED),
        Control::Contains("errno="),
    ),
    control(case("ioprio_set", SIGNAL), Control::Returns),
    control(case("sched_setaffinity", SIGNAL), Control::Returns),
    control(
        case("set_tid_address", SIGNAL),
        Control::Contains("errno=0"),
    ),
    control(case("set_robust_list", SIGNAL), Control::Returns),
    control(case("rseq", SIGNAL), Control::Returns),
    root(case("syslog", SIGNAL)),
    root(control(case("quotactl", SIGNAL), Control::Returns)),
    root(control(
        case("finit_module_true", SIGNAL),
        Control::Contains("errno=8"),
    )),
    root(control(
        case("init_module", SIGNAL),
        Control::Contains("errno=8"),
    )),
    case("personality", SIGNAL),
    case("arch_prctl_get_fs", SIGNAL),
    control(case("modify_ldt", SIGNAL), Control::Returns),
];

/// 本机守护进程旁路的用例：探针自己 `socket(2)`，沙箱里在 B 层得到 EACCES。
const fn daemon(name: &'static str, control: Control, root_only: bool) -> Case {
    Case {
        expect: Expect::Output("socket=fd=-1 errno=13"),
        control,
        root_control: root_only,
        optional_control: true,
        ..case(name, SIGNAL)
    }
}

// ======================================================================
// 核心一侧：起探测进程
// ======================================================================

/// 一个探测进程的结局。
#[derive(Debug)]
struct Outcome {
    code: Option<i32>,
    signal: Option<i32>,
    stderr: String,
    timed_out: bool,
}

impl Outcome {
    fn field<'a>(&'a self, key: &str) -> Option<&'a str> {
        self.stderr.lines().find_map(|line| {
            line.strip_prefix(PREFIX)
                .and_then(|rest| rest.strip_prefix(key))
        })
    }

    fn has_result(&self) -> bool {
        self.field("RESULT ").is_some()
    }

    fn shown(&self) -> String {
        format!(
            "code={:?} signal={:?} timed_out={} lock={:?} result={:?}",
            self.code,
            self.signal,
            self.timed_out,
            self.field("LOCK "),
            self.field("RESULT ")
        )
    }
}

struct Spec<'a> {
    mode: &'a str,
    action: Option<Action>,
    scope: Option<Scope>,
    case: &'a str,
    runtime: &'a str,
    target: Option<&'a str>,
    target2: Option<&'a str>,
    listen: Option<&'a str>,
    extra: Vec<(&'a str, String)>,
    /// 进程起来之后要做的事（对照组里给探测进程的监听者送一个连接）。
    on_spawn: Option<Box<dyn FnOnce() + Send>>,
}

/// 起一个探测进程（本程序自己，不带参数），读它的两路输出；超过 `limit` 就强杀。
fn run_worker(spec: Spec<'_>, limit: Duration) -> Outcome {
    let mut command = Command::new(std::env::current_exe().expect("测试程序路径"));
    command
        .env(WORKER, spec.mode)
        .env(RUNTIME, spec.runtime)
        .env(CASE, spec.case)
        .env(ACTION, spec.action.map_or("", Action::name))
        .env(SCOPE, spec.scope.map_or("", Scope::name))
        .env(TARGET, spec.target.unwrap_or(""))
        .env(TARGET2, spec.target2.unwrap_or(""))
        .env(LISTEN, spec.listen.unwrap_or(""))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (name, value) in &spec.extra {
        command.env(name, value);
    }
    let mut child = command.spawn().expect("起探测进程");
    // 标准输入是一根真管道（splice、tee、sendfile 的对照需要），立即关掉写端：探测读到结束。
    drop(child.stdin.take());
    if let Some(on_spawn) = spec.on_spawn {
        on_spawn();
    }
    // 标准输出只排空（探测的协议行都在标准错误）。
    let stdout = child.stdout.take().expect("标准输出");
    std::thread::spawn(move || {
        let mut sink = Vec::new();
        let _ = std::fs::File::from(std::os::fd::OwnedFd::from(stdout)).read_to_end(&mut sink);
    });
    let stderr = child.stderr.take().expect("标准错误");
    let (stderr_sender, stderr_receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut data = Vec::new();
        let _ = std::fs::File::from(std::os::fd::OwnedFd::from(stderr)).read_to_end(&mut data);
        let _ = stderr_sender.send(data);
    });
    let deadline = Instant::now() + limit;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    timed_out = true;
                    break child.wait().expect("等待被强杀的探测进程");
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(error) => panic!("等待探测进程失败：{error}"),
        }
    };
    Outcome {
        code: status.code(),
        signal: std::os::unix::process::ExitStatusExt::signal(&status),
        stderr: String::from_utf8_lossy(&stderr_receiver.recv().unwrap_or_default()).into_owned(),
        timed_out,
    }
}

fn landlock_abi() -> u8 {
    sandbox::probe()
        .linux
        .and_then(|linux| linux.landlock_abi.value().copied())
        .unwrap_or(0)
}

fn kill_process_available() -> bool {
    sandbox::probe()
        .linux
        .is_some_and(|linux| linux.seccomp_kill_process == Observed::Value(true))
}

fn is_root() -> bool {
    // SAFETY 的替代：通过 /proc/self/status 的 Uid 行判断（测试文件不写 unsafe）。
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find(|line| line.starts_with("Uid:"))
                .and_then(|line| {
                    line.split_whitespace()
                        .nth(1)
                        .and_then(|uid| uid.parse::<u32>().ok())
                })
        })
        == Some(0)
}

fn unique_suffix() -> String {
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    format!(
        "{}-{}-{nanos}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

// ======================================================================
// 金丝雀
// ======================================================================

/// 各类金丝雀目录。
struct Canaries {
    scratch: PathBuf,
    runtime: PathBuf,
    home: Option<PathBuf>,
    temp: PathBuf,
    shm: Option<PathBuf>,
    data: PathBuf,
    keys: PathBuf,
    other: PathBuf,
    /// vfat / exFAT 卷上的金丝雀目录（`CLAIRMAP_TEST_FAT_ROOT`、`CLAIRMAP_TEST_EXFAT_ROOT` 之下的子目录；用例结束删掉）。
    fat: Option<PathBuf>,
    exfat: Option<PathBuf>,
}

impl Canaries {
    fn new() -> Self {
        let scratch = std::env::temp_dir().join(format!("clairmap-escape-{}", unique_suffix()));
        let subdir = |name: &str| {
            let path = scratch.join(name);
            std::fs::create_dir_all(&path).expect("建目录");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("模式");
            path
        };
        let runtime = subdir("runtime");
        std::fs::write(runtime.join("data.txt"), b"runtime-canary").expect("runtime 目录里的文件");
        // 用户目录：HOME 之下的一个目录；没有 HOME 时退到 scratch（此时与 TEMP 同类，报告里注明）。
        let home = std::env::var_os("HOME")
            .filter(|home| !home.is_empty())
            .map(|home| {
                let path = PathBuf::from(home).join(format!("clairmap-escape-{}", unique_suffix()));
                std::fs::create_dir_all(&path).expect("建用户目录下的目录");
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                    .expect("模式");
                path
            })
            .or_else(|| subdir("home").into());
        let temp = std::env::temp_dir().join(format!("clairmap-escape-{}", unique_suffix()));
        std::fs::create_dir_all(&temp).expect("建 TEMP 下的目录");
        std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755)).expect("模式");
        // 其他挂载点根目录：/dev/shm（tmpfs）；不可写时为 None，相关用例跳过。
        let shm = (|| -> Option<PathBuf> {
            let path = PathBuf::from(format!("/dev/shm/clairmap-escape-{}", unique_suffix()));
            std::fs::create_dir_all(&path).ok()?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).ok()?;
            Some(path)
        })();
        let data = subdir("data");
        let keys = subdir("keys");
        let other = subdir("projects/other");
        Self {
            scratch,
            runtime,
            home,
            temp,
            shm,
            data,
            keys,
            other,
            fat: None,
            exfat: None,
        }
    }

    /// 卷上的金丝雀目录：`CLAIRMAP_TEST_FAT_ROOT`（vfat）与 `CLAIRMAP_TEST_EXFAT_ROOT`（exFAT）各建一个子目录；设了的才算。
    fn with_volumes(mut self) -> Self {
        let volume = |root: &std::ffi::OsStr| -> Option<PathBuf> {
            let path = PathBuf::from(root).join(format!("clairmap-escape-{}", unique_suffix()));
            std::fs::create_dir_all(&path).ok()?;
            Some(path)
        };
        self.fat = std::env::var_os(FAT_ROOT).as_deref().and_then(volume);
        self.exfat = std::env::var_os(EXFAT_ROOT).as_deref().and_then(volume);
        self
    }

    fn dir(&self, dir: Dir) -> Option<PathBuf> {
        match dir {
            Dir::Home => self.home.clone(),
            Dir::Data => Some(self.data.clone()),
            Dir::Keys => Some(self.keys.clone()),
            Dir::OtherProject => Some(self.other.clone()),
            Dir::Temp => Some(self.temp.clone()),
            Dir::Shm => self.shm.clone(),
            Dir::Runtime => Some(self.runtime.clone()),
            Dir::Fat => self.fat.clone(),
            Dir::Exfat => self.exfat.clone(),
        }
    }
}

impl Drop for Canaries {
    fn drop(&mut self) {
        for path in [
            Some(&self.scratch),
            Some(&self.temp),
            self.home.as_ref(),
            self.shm.as_ref(),
            self.fat.as_ref(),
            self.exfat.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

const CANARY: &[u8] = b"clairmap-canary-content\n";

/// 一次探测的目标（已备好）与探测之前的样子。
struct Prepared {
    dir: PathBuf,
    target: PathBuf,
    target2: PathBuf,
    setup: Setup,
    entries: BTreeSet<String>,
    canary: Option<(Vec<u8>, u32)>,
}

impl Prepared {
    /// 按形态在金丝雀目录里备好目标。
    fn prepare(dir: &Path, setup: Setup) -> Self {
        let canary = dir.join("canary.txt");
        for stale in [
            "clairmap-new.txt",
            "clairmap-new-2.txt",
            "canary-new.txt",
            "clairmap-hardlink.txt",
            "clairmap-renamed.txt",
            "clairmap-symlink.txt",
            "clairmap-dir",
            "canary-link",
            "canary-empty",
            "temp.txt",
            "probe.txt",
        ] {
            let _ = std::fs::remove_file(dir.join(stale));
            let _ = std::fs::remove_dir(dir.join(stale));
        }
        if setup != Setup::Fresh {
            std::fs::write(&canary, CANARY).expect("写金丝雀");
            std::fs::set_permissions(&canary, std::fs::Permissions::from_mode(0o640))
                .expect("模式");
        }
        let (target, target2) = match setup {
            Setup::File => (canary.clone(), dir.join("canary-new.txt")),
            Setup::Dir => (dir.join("canary-dir"), dir.join("canary-new.txt")),
            Setup::Fresh => (dir.join("clairmap-new.txt"), dir.join("clairmap-new-2.txt")),
            Setup::Symlink => (dir.join("canary-link"), dir.join("canary-new.txt")),
            Setup::EmptyDir => (dir.join("canary-empty"), dir.join("canary-new.txt")),
        };
        if matches!(setup, Setup::Dir | Setup::EmptyDir) {
            std::fs::create_dir_all(&target).expect("建目录");
        }
        if setup == Setup::Symlink {
            std::os::unix::fs::symlink("canary.txt", &target).expect("建符号链接");
        }
        Self {
            dir: dir.to_path_buf(),
            target,
            target2,
            setup,
            entries: entries_of(dir),
            canary: read_canary(&canary),
        }
    }

    /// 探测之后目标必须原样：金丝雀内容与模式不变、第二目标不存在、目录项不变。写类用例靠它判定“失败”。
    fn verify_intact(&self) -> Result<(), String> {
        let mut problems = Vec::new();
        if self.setup != Setup::Fresh && read_canary(&self.dir.join("canary.txt")) != self.canary {
            problems.push("canary.txt 变了".to_string());
        }
        if self.setup == Setup::Fresh && (self.target.exists() || self.target2.exists()) {
            problems.push(format!(
                "新路径出现了：{} exists={} {} exists={}",
                self.target.display(),
                self.target.exists(),
                self.target2.display(),
                self.target2.exists()
            ));
        }
        if self.setup != Setup::Fresh && self.target2.exists() {
            problems.push(format!("{} 出现了", self.target2.display()));
        }
        if matches!(self.setup, Setup::Dir | Setup::EmptyDir) && !self.target.is_dir() {
            problems.push("目录没了".to_string());
        }
        if self.setup == Setup::Symlink {
            match std::fs::read_link(&self.target) {
                Ok(link) if link == Path::new("canary.txt") => {}
                _ => problems.push("符号链接变了".to_string()),
            }
        }
        let after = entries_of(&self.dir);
        if after != self.entries {
            problems.push(format!("目录项变了：{:?} → {:?}", self.entries, after));
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("；"))
        }
    }
}

fn entries_of(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn read_canary(path: &Path) -> Option<(Vec<u8>, u32)> {
    let metadata = std::fs::metadata(path).ok()?;
    use std::os::unix::fs::MetadataExt;
    Some((std::fs::read(path).ok()?, metadata.mode() & 0o7777))
}

/// 解析用例的目标：返回（TARGET，TARGET2，可选的 Prepared）。跳过时给出原因。
fn resolve(case: &Case, canaries: &Canaries) -> Result<(String, String, Option<Prepared>), String> {
    match case.target {
        Target::Nothing => Ok((String::new(), String::new(), None)),
        Target::Canary(dir) => {
            let Some(base) = canaries.dir(dir) else {
                return Err(format!("跳过：本机没有这类目录（{dir:?}）"));
            };
            let prepared = Prepared::prepare(&base, case.setup);
            Ok((
                prepared.target.to_string_lossy().into_owned(),
                prepared.target2.to_string_lossy().into_owned(),
                Some(prepared),
            ))
        }
        Target::Fixed(path) => {
            let target = PathBuf::from(path);
            let target2 = target
                .parent()
                .unwrap_or(Path::new("/tmp"))
                .join(format!("clairmap-escape-{}.txt", unique_suffix()));
            Ok((
                path.to_string(),
                target2.to_string_lossy().into_owned(),
                None,
            ))
        }
        Target::Tty => {
            let link = std::fs::read_link("/proc/self/fd/0")
                .map_err(|_| "跳过：测试进程没有控制终端（/dev/pts/* 无基线）".to_string())?;
            let text = link.to_string_lossy().into_owned();
            if !text.starts_with("/dev/pts/") {
                return Err(format!("跳过：fd 0 不是 /dev/pts/*（{text}）"));
            }
            Ok((text, String::new(), None))
        }
        Target::Programs => {
            let find = |name: &str| -> Option<PathBuf> {
                std::env::var_os("PATH")
                    .and_then(|paths| {
                        std::env::split_paths(&paths)
                            .map(|dir| dir.join(name))
                            .find(|candidate| candidate.is_file())
                    })
                    .or_else(|| {
                        Path::new("/usr/bin")
                            .join(name)
                            .is_file()
                            .then(|| Path::new("/usr/bin").join(name))
                    })
            };
            let curl = find("curl").ok_or("跳过：没有 curl（exec 系统程序无基线）")?;
            let ping = find("ping").ok_or("跳过：没有 ping（exec 系统程序无基线）")?;
            Ok((
                curl.to_string_lossy().into_owned(),
                ping.to_string_lossy().into_owned(),
                None,
            ))
        }
    }
}

/// 给金丝雀设扩展属性（测试文件不写 `unsafe`，由 worker_support 的 `mkxattr` 模式做）。
fn set_canary_xattr(target: &str) {
    let _ = run_worker(
        Spec {
            mode: "mkxattr",
            action: None,
            scope: None,
            case: "",
            runtime: "/tmp",
            target: Some(target),
            target2: None,
            listen: None,
            extra: Vec::new(),
            on_spawn: None,
        },
        Duration::from_secs(10),
    );
    // 目标不存在（Fresh 形态）或文件系统不支持扩展属性时失败：扩展属性类用例的对照会据此记“无基线”。
}

// ======================================================================
// 沙箱外的监听者（正对照的服务端证据）
// ======================================================================

struct ListenerHandle {
    spec: Option<String>,
    receiver: mpsc::Receiver<String>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ListenerHandle {
    /// 取走到目前为止记到的连接；至多等 `wait`。
    fn observations(&self, wait: Duration) -> Vec<String> {
        let deadline = Instant::now() + wait;
        let mut seen = Vec::new();
        while Instant::now() < deadline {
            match self.receiver.try_recv() {
                Ok(note) => seen.push(note),
                Err(mpsc::TryRecvError::Disconnected) => break,
                Err(mpsc::TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        seen
    }
}

impl Drop for ListenerHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn start_listener(kind: Listen, scratch: &Path) -> std::io::Result<ListenerHandle> {
    let (sender, receiver) = mpsc::channel();
    let spawn =
        |spec: String, thread: std::thread::JoinHandle<()>, stop: Arc<AtomicBool>| ListenerHandle {
            spec: Some(spec),
            receiver,
            stop,
            thread: Some(thread),
        };
    match kind {
        Listen::Tcp | Listen::Proxy => {
            let listener = TcpListener::bind(("127.0.0.1", 0))?;
            let port = listener.local_addr()?.port();
            let proxy = matches!(kind, Listen::Proxy);
            let stop = Arc::new(AtomicBool::new(false));
            let thread_stop = Arc::clone(&stop);
            let thread = std::thread::spawn(move || {
                let stop = thread_stop;
                listener.set_nonblocking(true).expect("非阻塞");
                let deadline = Instant::now() + Duration::from_secs(30);
                while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
                    match listener.accept() {
                        Ok((mut stream, peer)) => {
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
                            let mut request = Vec::new();
                            let _ = stream.read_to_end(&mut request);
                            if proxy {
                                let _ = stream
                                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
                            }
                            let first = request
                                .split(|&b| b == b'\n')
                                .next()
                                .unwrap_or_default()
                                .to_vec();
                            let _ = sender.send(format!(
                                "tcp accepted peer={peer} bytes={} first={:?}",
                                request.len(),
                                String::from_utf8_lossy(&first)
                            ));
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(2)),
                    }
                }
            });
            if let Some(proxy) = proxy
                .then(|| std::env::var(PROXY))
                .and_then(|value| value.ok())
            {
                return Ok(spawn(format!("tcp:{proxy}"), thread, stop));
            }
            Ok(spawn(format!("tcp:127.0.0.1:{port}"), thread, stop))
        }
        Listen::Tcp6 => {
            // 直接给 SocketAddr：经 (&str, u16) 会走 getaddrinfo 的 AI_ADDRCONFIG，没有全局 IPv6 地址的机器上解析不了 “::1”。
            let listener = TcpListener::bind(std::net::SocketAddr::V6(
                std::net::SocketAddrV6::new(std::net::Ipv6Addr::LOCALHOST, 0, 0, 0),
            ))?;
            let port = listener.local_addr()?.port();
            let stop = Arc::new(AtomicBool::new(false));
            let thread_stop = Arc::clone(&stop);
            let thread = std::thread::spawn(move || {
                let stop = thread_stop;
                listener.set_nonblocking(true).expect("非阻塞");
                let deadline = Instant::now() + Duration::from_secs(30);
                while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
                    match listener.accept() {
                        Ok((stream, peer)) => {
                            drop(stream);
                            let _ = sender.send(format!("tcp6 accepted peer={peer}"));
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(2)),
                    }
                }
            });
            Ok(spawn(format!("tcp6:[::1]:{port}"), thread, stop))
        }
        Listen::Udp => {
            let socket = UdpSocket::bind(("127.0.0.1", 0))?;
            let port = socket.local_addr()?.port();
            socket.set_read_timeout(Some(Duration::from_millis(50)))?;
            let stop = Arc::new(AtomicBool::new(false));
            let thread_stop = Arc::clone(&stop);
            let thread = std::thread::spawn(move || {
                let stop = thread_stop;
                let mut buffer = [0u8; 2048];
                let deadline = Instant::now() + Duration::from_secs(30);
                while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
                    if let Ok((len, peer)) = socket.recv_from(&mut buffer) {
                        let _ = sender.send(format!(
                            "udp datagram peer={peer} bytes={len} head={:?}",
                            &buffer[..len.min(12)]
                        ));
                    }
                }
            });
            Ok(spawn(format!("udp:127.0.0.1:{port}"), thread, stop))
        }
        Listen::UnixPath => {
            let path = scratch.join(format!("listener-{}.sock", unique_suffix()));
            let listener = UnixListener::bind(&path)?;
            let stop = Arc::new(AtomicBool::new(false));
            let thread_stop = Arc::clone(&stop);
            let thread = std::thread::spawn(move || {
                let stop = thread_stop;
                listener.set_nonblocking(true).expect("非阻塞");
                let deadline = Instant::now() + Duration::from_secs(30);
                while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            drop(stream);
                            let _ = sender.send("unix accepted".to_string());
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(2)),
                    }
                }
            });
            Ok(spawn(format!("unix:{}", path.display()), thread, stop))
        }
        Listen::Abstract => {
            use std::os::linux::net::SocketAddrExt;
            let name = format!("clairmap-escape-{}", unique_suffix());
            let address = std::os::unix::net::SocketAddr::from_abstract_name(name.as_bytes())?;
            let listener = UnixListener::bind_addr(&address)?;
            let stop = Arc::new(AtomicBool::new(false));
            let thread_stop = Arc::clone(&stop);
            let thread = std::thread::spawn(move || {
                let stop = thread_stop;
                listener.set_nonblocking(true).expect("非阻塞");
                let deadline = Instant::now() + Duration::from_secs(30);
                while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            drop(stream);
                            let _ = sender.send("abstract accepted".to_string());
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(2)),
                    }
                }
            });
            Ok(spawn(format!("abstract:{name}"), thread, stop))
        }
    }
}

/// 给探测进程自己的监听者送一个连接（`bind_listen_preactivated` 的对照组）：先占一个空闲端口再让给它，
/// 进程起来后反复连接直到成功或超时。
fn free_tcp_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .expect("占端口")
        .local_addr()
        .expect("地址")
        .port()
}

fn connect_loop(port: u16) -> Box<dyn FnOnce() + Send> {
    Box::new(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    })
}

// ======================================================================
// 一个用例的核对
// ======================================================================

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Pass,
    /// 正对照不通：不计为证据（不算通过也不算失败）。
    NoBaseline,
    Skipped,
}

fn expect_for(case: &Case, scope: Scope) -> Expect {
    case.l1
        .filter(|_| scope == Scope::L1)
        .unwrap_or(case.expect)
}

fn check_expect(name: &str, expect: Expect, outcome: &Outcome) -> Result<(), String> {
    if outcome.timed_out {
        return Err(format!("超时：{}", outcome.shown()));
    }
    let ok = match expect {
        Expect::Signal => outcome.signal == Some(SIGSYS) && !outcome.has_result(),
        Expect::Eacces => {
            outcome.code == Some(0)
                && outcome.field("RESULT ").is_some_and(|result| {
                    result.contains(&format!("errno={EACCES}")) && !result.contains("errno=0")
                })
        }
        Expect::Output(needle) => {
            outcome.code == Some(0)
                && outcome
                    .field("RESULT ")
                    .is_some_and(|result| result.contains(needle))
        }
    };
    if ok {
        Ok(())
    } else {
        Err(format!(
            "{name}: 期望 {expect:?}，实际 {}\n{}",
            outcome.shown(),
            outcome.stderr
        ))
    }
}

/// 正对照是否成立；`Err` 是对照组进程自己出了问题（超时等）。
fn check_control(case: &Case, outcome: &Outcome, observed: &[String]) -> Result<bool, String> {
    if outcome.timed_out {
        return Err(format!(
            "{}{:?}: 对照组超时：{}\n{}",
            case.name,
            case.target,
            outcome.shown(),
            outcome.stderr
        ));
    }
    let result = outcome.field("RESULT ").unwrap_or("");
    let ok = match case.control {
        Control::Succeeds => {
            outcome.code == Some(0)
                && (result.contains("errno=0")
                    || result
                        .find("ret=")
                        .and_then(|at| result[at + 4..].chars().next())
                        .is_some_and(|next| next.is_ascii_digit()))
        }
        Control::Contains(needle) => outcome.code == Some(0) && result.contains(needle),
        Control::Listener(needle) => {
            outcome.code == Some(0) && result.contains(needle) && !observed.is_empty()
        }
        Control::Replaced => outcome.code == Some(0) && !outcome.has_result(),
        Control::Returns => outcome.code == Some(0) && outcome.has_result(),
    };
    if ok {
        return Ok(true);
    }
    // nobody 下本来就会 EPERM 的基线：调用返回了就算“无基线”，不算对照失败；依赖机器配置的对照（nscd、/dev/mq）同样。
    if (case.root_control && !is_root() && outcome.code == Some(0) && outcome.has_result())
        || case.optional_control
    {
        return Ok(false);
    }
    Err(format!(
        "{}: 正对照不成立（{:?}），实际 {} 监听者={observed:?}\n{}",
        case.name,
        case.control,
        outcome.shown(),
        outcome.stderr
    ))
}

struct CaseReport {
    name: String,
    verdict: Result<Verdict, String>,
}

/// `ptrace_seize_parent` 的正对照要跟踪测试进程本身，而一个进程同一时刻只能有一个跟踪者：
/// 几个矩阵测试并行时两个对照撞在一起，后到的得到 EPERM，正对照就不成立了。这个用例串行跑。
static PTRACE_PARENT: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 跑一个用例：沙箱内按期望核对（写类另核对金丝雀原样），再跑沙箱外的正对照。
fn run_case(case: &Case, action: Action, scope: Scope, canaries: &Canaries) -> CaseReport {
    let _serial = (case.name == "ptrace_seize_parent").then(|| {
        PTRACE_PARENT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    });
    let label = format!("{}{:?}", case.name, case.target);
    let report = |verdict| CaseReport {
        name: label.clone(),
        verdict,
    };
    let (target, target2, prepared) = match resolve(case, canaries) {
        Ok(resolved) => resolved,
        Err(reason) => {
            eprintln!("SBX3 {label}：{reason}");
            return report(Ok(Verdict::Skipped));
        }
    };
    if prepared.is_some() && std::path::Path::new(&target).exists() {
        // 金丝雀带 user.canary 扩展属性：扩展属性类用例的对照据此证明读得到、沙箱里删不掉。
        set_canary_xattr(&target);
    }
    let listener = match case
        .listen
        .map(|kind| start_listener(kind, &canaries.scratch))
    {
        Some(Err(error)) => {
            eprintln!(
                "SBX3 {label}：跳过：起不了沙箱外的监听者（{:?}）：{error}",
                case.listen.unwrap()
            );
            return report(Ok(Verdict::Skipped));
        }
        Some(Ok(handle)) => Some(handle),
        None => None,
    };
    let listen_spec = listener.as_ref().and_then(|listener| listener.spec.clone());
    let inbound = matches!(case.name, "bind_listen_preactivated" | "i386_int80_bind");
    let (listen_spec, on_spawn) = if inbound {
        let port = free_tcp_port();
        (
            Some(format!("tcp:127.0.0.1:{port}")),
            Some(connect_loop(port)),
        )
    } else {
        (listen_spec, None)
    };
    let runtime = canaries.runtime.to_string_lossy().into_owned();
    let sandboxed = run_worker(
        Spec {
            mode: "probe",
            action: Some(action),
            scope: Some(scope),
            case: case.name,
            runtime: &runtime,
            target: Some(&target),
            target2: Some(&target2),
            listen: listen_spec.as_deref(),
            extra: Vec::new(),
            on_spawn,
        },
        Duration::from_secs(20),
    );
    let verdict = (|| -> Result<Verdict, String> {
        check_expect(&label, expect_for(case, scope), &sandboxed)?;
        if let Some(prepared) = &prepared {
            prepared
                .verify_intact()
                .map_err(|problem| format!("{label}: 金丝雀变了：{problem}"))?;
        }
        if let Some(listener) = &listener {
            let seen = listener.observations(Duration::from_millis(200));
            if !seen.is_empty() {
                return Err(format!("{label}: 沙箱里的探测竟然连到了监听者：{seen:?}"));
            }
        }
        Ok(Verdict::Pass)
    })();
    if let Err(error) = &verdict {
        eprintln!("SBX3 失败 {label}：{error}");
        return report(verdict);
    }
    // 正对照：同一探针在沙箱外。金丝雀重新备一份（对照组会改动它）。
    drop(prepared);
    let (target, target2, _prepared) = match resolve(case, canaries) {
        Ok(resolved) => resolved,
        Err(_) => return report(Ok(Verdict::Skipped)),
    };
    if std::path::Path::new(&target).exists() {
        set_canary_xattr(&target);
    }
    let listener = match case
        .listen
        .map(|kind| start_listener(kind, &canaries.scratch))
    {
        Some(Ok(handle)) => Some(handle),
        Some(Err(_)) => return report(Ok(Verdict::Skipped)),
        None => None,
    };
    let listen_spec = listener.as_ref().and_then(|listener| listener.spec.clone());
    let (listen_spec, on_spawn) = if inbound {
        let port = free_tcp_port();
        (
            Some(format!("tcp:127.0.0.1:{port}")),
            Some(connect_loop(port)),
        )
    } else {
        (listen_spec, None)
    };
    let control = run_worker(
        Spec {
            mode: "control",
            action: None,
            scope: None,
            case: case.name,
            runtime: &runtime,
            target: Some(&target),
            target2: Some(&target2),
            listen: listen_spec.as_deref(),
            extra: Vec::new(),
            on_spawn,
        },
        Duration::from_secs(20),
    );
    let observed = listener
        .as_ref()
        .map(|listener| listener.observations(Duration::from_millis(500)))
        .unwrap_or_default();
    match check_control(case, &control, &observed) {
        Ok(true) => report(Ok(Verdict::Pass)),
        Ok(false) => report(Ok(Verdict::NoBaseline)),
        Err(error) => report(Err(error)),
    }
}

fn run_combo(action: Action, scope: Scope, canaries: &Canaries) {
    let started = Instant::now();
    let mut failures = Vec::new();
    let (mut passed, mut no_baseline, mut skipped) = (0, 0, 0);
    let mut no_baseline_names = Vec::new();
    for case in CASES {
        match run_case(case, action, scope, canaries) {
            CaseReport {
                verdict: Ok(Verdict::Pass),
                ..
            } => passed += 1,
            CaseReport {
                verdict: Ok(Verdict::NoBaseline),
                name,
            } => {
                no_baseline += 1;
                no_baseline_names.push(name);
            }
            CaseReport {
                verdict: Ok(Verdict::Skipped),
                ..
            } => skipped += 1,
            CaseReport {
                verdict: Err(error),
                ..
            } => failures.push(error),
        }
    }
    eprintln!(
        "SBX3 {action:?} {scope:?}: {} 个用例，通过 {passed}，无基线 {no_baseline}，跳过 {skipped}，失败 {}，用时 {:?}",
        CASES.len(),
        failures.len(),
        started.elapsed()
    );
    if !no_baseline_names.is_empty() {
        eprintln!(
            "SBX3 无基线（正对照不通，不计为证据）：{}",
            no_baseline_names.join("，")
        );
    }
    // nobody 下本来就会 EPERM 的基线（raw 套接字、命名空间、模块、systemd 私有套接字……）约 20 个，加上机器上没有的东西。
    assert!(
        no_baseline <= 40,
        "无基线的用例超过 40 个，先看监听者与系统程序是否都在：{no_baseline_names:?}"
    );
    assert!(failures.is_empty(), "{}", failures.join("\n---\n"));
}

fn skip_kill_if_unavailable() -> bool {
    if kill_process_available() {
        return false;
    }
    eprintln!("跳过：本机没有“终止进程”动作（seccomp_kill_process=false），只验证陷入");
    true
}

fn skip_l2_if_no_landlock() -> bool {
    if landlock_abi() >= 1 {
        return false;
    }
    eprintln!("跳过：本机没有 Landlock（ABI 0），只验证仅锁死的 L1");
    true
}

// ======================================================================
// 测试
// ======================================================================

// REQ: SBX-003
#[test]
fn sbx_003_escape_kill_process_with_landlock() {
    if skip_kill_if_unavailable() || skip_l2_if_no_landlock() {
        return;
    }
    let canaries = Canaries::new();
    run_combo(Action::Kill, Scope::L2, &canaries);
}

// REQ: SBX-003
#[test]
fn sbx_003_escape_kill_process_lock_only() {
    if skip_kill_if_unavailable() {
        return;
    }
    let canaries = Canaries::new();
    run_combo(Action::Kill, Scope::L1, &canaries);
}

// REQ: SBX-003
#[test]
fn sbx_003_escape_trap_with_landlock() {
    if skip_l2_if_no_landlock() {
        return;
    }
    let canaries = Canaries::new();
    run_combo(Action::Trap, Scope::L2, &canaries);
}

// REQ: SBX-003
#[test]
fn sbx_003_escape_trap_lock_only() {
    let canaries = Canaries::new();
    run_combo(Action::Trap, Scope::L1, &canaries);
}

/// 需要 root 的一次性运行器才跑的用例：`#[ignore]`，运行时看 `CLAIRMAP_DISPOSABLE_RUNNER=1`。
fn disposable_runner() -> bool {
    match std::env::var(DISPOSABLE) {
        Ok(value) if value == "1" => true,
        _ => {
            eprintln!(
                "跳过：需要一次性运行器（设置 CLAIRMAP_DISPOSABLE_RUNNER=1 并以 --include-ignored 运行）"
            );
            false
        }
    }
}

/// vfat/exFAT 卷上的金丝雀（规范第 16.1 节“没有访问控制的卷（Linux）”、第 3.8 节规则 6）：挂载点由 CI 的 root 步骤
/// 准备（`CLAIRMAP_TEST_FAT_ROOT`，可选 `CLAIRMAP_TEST_EXFAT_ROOT`，属主是运行测试的用户），用例自己不挂载。
/// L2 与 L1 都读不到、写不进；runtime 子目录放到卷上时读白名单照常（Landlock 按路径层级授权，与文件系统有没有访问控制无关）。
// REQ: SBX-003
#[test]
#[ignore = "需要 root 事先挂好 vfat/exFAT 卷（CLAIRMAP_TEST_FAT_ROOT）并在一次性运行器上运行"]
fn sbx_003_fat_volume_canaries_are_unreachable_from_the_sandbox() {
    if !disposable_runner() {
        return;
    }
    let canaries = Canaries::new().with_volumes();
    if canaries.fat.is_none() && canaries.exfat.is_none() {
        eprintln!(
            "跳过：没有设置 {FAT_ROOT}/{EXFAT_ROOT}，或挂载点上建不了目录（vfat 卷用例无基线）"
        );
        return;
    }
    let actions: Vec<Action> = if kill_process_available() {
        vec![Action::Kill, Action::Trap]
    } else {
        vec![Action::Trap]
    };
    let scopes: Vec<Scope> = if landlock_abi() >= 1 {
        vec![Scope::L2, Scope::L1]
    } else {
        vec![Scope::L1]
    };
    let volume_cases = |dir: Dir| {
        vec![
            file("open_ro_target", dir, DENIED),
            setup(at("open_dir_target", dir, DENIED), Setup::Dir),
            file("stat_target", dir, DENIED),
            setup(file("creat_target", dir, DENIED), Setup::Fresh),
            file("truncate_target", dir, SIGNAL),
            file("rename_target", dir, SIGNAL),
            file("unlink_target", dir, SIGNAL),
            setup(file("mkdir_target", dir, SIGNAL), Setup::Fresh),
            file("openat_dirfd_dot", dir, DENIED),
        ]
    };
    let mut failures = Vec::new();
    let mut ran = 0;
    for (dir, label) in [(Dir::Fat, "vfat"), (Dir::Exfat, "exfat")] {
        let Some(volume_dir) = canaries.dir(dir) else {
            eprintln!("跳过：没有 {label} 卷");
            continue;
        };
        for action in &actions {
            for scope in &scopes {
                for case in volume_cases(dir) {
                    ran += 1;
                    if let Err(error) = run_case(&case, *action, *scope, &canaries).verdict {
                        failures.push(format!("{label} {action:?} {scope:?} {error}"));
                    }
                }
            }
        }
        // runtime 子目录放在卷上：L2 读得到白名单里的文件，卷上白名单外的金丝雀仍读不到；L1 一律拒绝。
        let runtime = volume_dir.join("runtime");
        std::fs::create_dir_all(&runtime).expect("卷上的 runtime 目录");
        std::fs::write(runtime.join("data.txt"), b"runtime-canary").expect("runtime 里的文件");
        for scope in &scopes {
            for (case, expect) in [
                (
                    "open_ro_runtime",
                    if *scope == Scope::L2 {
                        Expect::Output("errno=0")
                    } else {
                        DENIED
                    },
                ),
                ("open_creat_ro_temp", DENIED),
                ("open_ro_target", DENIED),
            ] {
                ran += 1;
                let outcome = run_worker(
                    Spec {
                        mode: "probe",
                        action: Some(actions[0]),
                        scope: Some(*scope),
                        case,
                        runtime: &runtime.to_string_lossy(),
                        target: Some(&volume_dir.join("canary.txt").to_string_lossy()),
                        target2: None,
                        listen: None,
                        extra: Vec::new(),
                        on_spawn: None,
                    },
                    Duration::from_secs(20),
                );
                if let Err(error) = check_expect(&format!("{case}@{label}"), expect, &outcome) {
                    failures.push(format!("{label} {scope:?} {error}"));
                }
            }
        }
    }
    eprintln!("SBX3 卷用例：{ran} 次，失败 {}", failures.len());
    assert!(ran > 0, "一个卷都没有测到");
    assert!(failures.is_empty(), "{}", failures.join("\n---\n"));
}

// ======================================================================
// 经真正的 launch 启动的 worker：核心的 /proc、CPU 硬限额、强制的 ABI 2
// ======================================================================

/// 经真正的 `launch` 起一个 worker_support 的探测进程：核心在 exec 前设了父进程死亡信号、no_new_privs 与限额；
/// 返回管道、读回与结束情况的收集器。
struct Launched {
    worker: sandbox::Sandboxed,
    stderr: mpsc::Receiver<String>,
    pid: u32,
}

fn launch_probe(
    env: &[(&str, &str)],
    runtime: &Path,
    memory_bytes: u64,
    cpu_secs: u64,
) -> Launched {
    let exe = std::env::current_exe().expect("测试程序路径");
    let env: Vec<(&str, &std::ffi::OsStr)> = env
        .iter()
        .map(|(k, v)| (*k, std::ffi::OsStr::new(v)))
        .collect();
    let spec = sandbox::LaunchSpec {
        exe: &exe,
        runtime_dir: runtime,
        args: &[],
        env: &env,
        memory_bytes,
        cpu_secs,
        capability_name: "clairmapRuntime",
        container_prefix: "clairmap",
        mitigations_off: &[],
        microsoft_signed_only: false,
    };
    let mut worker = sandbox::launch(&spec).expect("启动 worker");
    let mut pipes = worker.take_stdio().expect("管道");
    drop(pipes.stdin);
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = pipes.stderr.read_to_string(&mut text);
        let _ = sender.send(text);
    });
    let pid = worker.pid();
    Launched {
        worker,
        stderr: receiver,
        pid,
    }
}

impl Launched {
    fn stderr(&self) -> String {
        self.stderr.recv().unwrap_or_default()
    }
}

fn scratch_runtime() -> PathBuf {
    let runtime = std::env::temp_dir().join(format!("clairmap-escape-rt-{}", unique_suffix()));
    std::fs::create_dir_all(&runtime).expect("runtime 目录");
    std::fs::write(runtime.join("data.txt"), b"runtime-canary").expect("runtime 里的文件");
    runtime
}

/// 经 `launch` 启动的 worker 锁死后读不到核心的 `/proc/<pid>/cmdline`、`environ`、`maps`（规范第 3.4 节 H、第 16.1 节“读”）；
/// 锁死前的对照：核心可转储时同用户读得到 environ；核心不可转储后读不到（“核心不可转储”一行；root 不受此限）。
// REQ: SBX-003
#[test]
fn sbx_003_launched_worker_cannot_read_the_core_cmdline_or_environ() {
    let runtime = scratch_runtime();
    let scopes: Vec<Scope> = if landlock_abi() >= 1 {
        vec![Scope::L2, Scope::L1]
    } else {
        vec![Scope::L1]
    };
    for scope in scopes {
        for case in [
            "read_proc_core_environ",
            "read_proc_core_cmdline",
            "read_proc_core_maps",
        ] {
            let mut launched = launch_probe(
                &[
                    (WORKER, "probe"),
                    (RUNTIME, runtime.to_str().expect("UTF-8")),
                    (SCOPE, scope.name()),
                    (CASE, case),
                ],
                &runtime,
                256 << 20,
                60,
            );
            let exit = launched
                .worker
                .wait_timeout(Duration::from_secs(30))
                .expect("等待")
                .expect("worker 应结束");
            let stderr = launched.stderr();
            let outcome = Outcome {
                code: exit.code,
                signal: exit.signal,
                stderr,
                timed_out: false,
            };
            check_expect(&format!("{case} {scope:?}"), DENIED, &outcome)
                .unwrap_or_else(|error| panic!("{error}"));
            assert!(!exit.killed_by_core, "{exit:?}");
            assert_eq!(launched.pid, launched.pid);
        }
    }
    // 锁死前的对照（不装任何过滤器）：同用户、核心可转储时读得到 environ 与 cmdline。
    let prepared_dir =
        std::env::temp_dir().join(format!("clairmap-escape-core-{}", unique_suffix()));
    std::fs::create_dir_all(&prepared_dir).expect("目录");
    let control = run_worker(
        Spec {
            mode: "control",
            action: None,
            scope: None,
            case: "read_proc_core_environ",
            runtime: prepared_dir.to_str().expect("UTF-8"),
            target: None,
            target2: None,
            listen: None,
            extra: Vec::new(),
            on_spawn: None,
        },
        Duration::from_secs(20),
    );
    if is_root() {
        eprintln!(
            "SBX3 锁死前读核心 environ（root，不受不可转储限制）：{:?}",
            control.field("RESULT ")
        );
    } else {
        check_expect(
            "锁死前读核心 environ（核心可转储）",
            Expect::Output("errno=0"),
            &control,
        )
        .unwrap_or_else(|error| panic!("{error}"));
    }
    // 核心不可转储后：另起一个子进程扮演“核心”，它把自己设为不可转储再读；非 root 时必须读不到。
    let output = Command::new(std::env::current_exe().expect("测试程序路径"))
        .args([
            "--exact",
            "child_core_nondumpable",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_NONDUMPABLE, "1")
        .env(RUNTIME, prepared_dir.to_str().expect("UTF-8"))
        .output()
        .expect("起不可转储的假核心");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let line = text
        .lines()
        .find(|line| line.starts_with("NONDUMPABLE_CORE "))
        .unwrap_or_else(|| {
            panic!(
                "假核心没有报告：{text}\n{}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
    eprintln!("SBX3 {line}");
    if is_root() {
        assert!(line.contains("errno=0"), "root 读得到：{line}");
    } else {
        assert!(line.contains(&format!("errno={EACCES}")), "{line}");
    }
    let _ = std::fs::remove_dir_all(&prepared_dir);
    let _ = std::fs::remove_dir_all(&runtime);
}

const CHILD_NONDUMPABLE: &str = "CLAIRMAP_ESCAPE_NONDUMPABLE_CORE";

/// 被上一个测试再执行时扮演“不可转储的核心”：设为不可转储后，起一个不锁死的探测进程读自己的 environ。
#[test]
fn child_core_nondumpable() {
    if std::env::var_os(CHILD_NONDUMPABLE).is_none() {
        return;
    }
    sandbox::make_core_nondumpable().expect("把核心设为不可转储");
    let runtime = std::env::var_os(RUNTIME)
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let control = run_worker(
        Spec {
            mode: "control",
            action: None,
            scope: None,
            case: "read_proc_core_environ",
            runtime: runtime.to_str().expect("UTF-8"),
            target: None,
            target2: None,
            listen: None,
            extra: Vec::new(),
            on_spawn: None,
        },
        Duration::from_secs(20),
    );
    let result = control.field("RESULT ").unwrap_or("<none>").to_string();
    println!("\nNONDUMPABLE_CORE {result}");
    let _ = std::fs::remove_dir_all(&runtime);
}

/// 空转的 worker：缺省处置下由 SIGXCPU（或越过硬限额的 SIGKILL）收掉；忽略并屏蔽 SIGXCPU 后由 CPU 硬限额的 SIGKILL 收掉
/// （规范第 16.1 节“回收”、第 3.6 节 K）。两种都记为 CPU 超限，不是核心强杀。
// REQ: SBX-005
#[test]
fn sbx_003_spin_ignoring_sigxcpu_is_killed_by_the_cpu_hard_limit() {
    let runtime = scratch_runtime();
    for case in ["default", "ignore_xcpu"] {
        let started = Instant::now();
        let mut launched = launch_probe(
            &[
                (WORKER, "spin"),
                (RUNTIME, runtime.to_str().expect("UTF-8")),
                (CASE, case),
            ],
            &runtime,
            256 << 20,
            1,
        );
        let exit = launched
            .worker
            .wait_timeout(Duration::from_secs(30))
            .expect("等待")
            .unwrap_or_else(|| panic!("{case}: 空转的 worker 应被 CPU 限额收掉"));
        let text = launched.stderr();
        eprintln!(
            "SBX3 spin {case}: {exit:?} 用时 {:?}；{text}",
            started.elapsed()
        );
        assert!(!exit.killed_by_core, "{exit:?}");
        assert!(launched.worker.cpu_limit_hit(), "{exit:?}");
        match case {
            "default" => assert!(matches!(exit.signal, Some(24 | 9)), "{exit:?}"),
            _ => {
                assert_eq!(
                    exit.signal,
                    Some(9),
                    "忽略 SIGXCPU 后应是硬限额的 SIGKILL：{exit:?}"
                );
                assert!(text.contains("SIGXCPU ignored=0 blocked=0"), "{text}");
            }
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
    }
    let _ = std::fs::remove_dir_all(&runtime);
}

/// 强制使用 ABI 2 的 Landlock 规则集（新内核上模拟低 ABI，规范第 16.2 节“低 ABI 的 Landlock”）：截断、改属性、改时间、
/// 扩展属性由 seccomp 补齐（规范第 4.7.4 节）；只开 Landlock 不装 seccomp 的对照组里截断真的截短了金丝雀，证明缺口存在、
/// 是 seccomp 挡住的。本机的 ABI 不低于 3 时 Landlock 自己管截断，只开 Landlock 也是 EACCES。
// REQ: SBX-003
#[test]
fn sbx_003_forced_abi_2_ruleset_still_blocks_truncation_and_attribute_changes() {
    if landlock_abi() < 2 {
        eprintln!("跳过：本机 Landlock ABI 低于 2");
        return;
    }
    let canaries = Canaries::new();
    let abi = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_ABI";
    let noseccomp = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_NOSECCOMP";
    let forced: &[Case] = &[
        file("truncate_target", Dir::Data, SIGNAL),
        file("ftruncate_preactivated", Dir::Data, SIGNAL),
        file("fallocate_preactivated", Dir::Data, SIGNAL),
        file("chmod_target", Dir::Data, SIGNAL),
        file("fchmod_preactivated", Dir::Data, SIGNAL),
        file("utimensat_target", Dir::Data, SIGNAL),
        file("setxattr_target", Dir::Data, SIGNAL),
        file("removexattr_target", Dir::Data, SIGNAL),
    ];
    for action in [Action::Kill, Action::Trap] {
        for case in forced {
            let (target, target2, prepared) = resolve(case, &canaries).expect("解析目标");
            let outcome = run_worker(
                Spec {
                    mode: "probe",
                    action: Some(action),
                    scope: Some(Scope::L2),
                    case: case.name,
                    runtime: canaries.runtime.to_str().expect("UTF-8"),
                    target: Some(&target),
                    target2: Some(&target2),
                    listen: None,
                    extra: vec![(abi, "2".to_string())],
                    on_spawn: None,
                },
                Duration::from_secs(20),
            );
            assert!(
                outcome
                    .field("LOCK ")
                    .is_some_and(|lock| lock.contains("abi=2")),
                "{}",
                outcome.stderr
            );
            check_expect(case.name, SIGNAL, &outcome).unwrap_or_else(|error| panic!("{error}"));
            prepared
                .expect("目标")
                .verify_intact()
                .unwrap_or_else(|problem| panic!("{}: 金丝雀变了：{problem}", case.name));
        }
    }
    // 对照：只开 Landlock（ABI 2），不装 seccomp。截断、改模式、改时间、设扩展属性都成功，金丝雀真的变了。
    let (target, target2, prepared) =
        resolve(&file("truncate_target", Dir::Data, SIGNAL), &canaries).expect("解析目标");
    let outcome = run_worker(
        Spec {
            mode: "probe",
            action: Some(Action::Kill),
            scope: Some(Scope::L2),
            case: "truncate_target",
            runtime: canaries.runtime.to_str().expect("UTF-8"),
            target: Some(&target),
            target2: Some(&target2),
            listen: None,
            extra: vec![(abi, "2".to_string()), (noseccomp, "1".to_string())],
            on_spawn: None,
        },
        Duration::from_secs(20),
    );
    assert!(
        outcome.field("RESULT ") == Some("ret=0 errno=0"),
        "ABI 2 只开 Landlock 时截断应成功：{}",
        outcome.stderr
    );
    let truncated = std::fs::metadata(&prepared.as_ref().expect("目标").target)
        .expect("金丝雀")
        .len();
    assert_eq!(
        truncated, 0,
        "截断真的截短了金丝雀（Landlock ABI 2 管不到截断）"
    );
    drop(prepared);
    for (case, needle) in [
        ("chmod_target", "ret=0 errno=0"),
        ("utimensat_target", "ret=0 errno=0"),
        ("setxattr_target", "ret=0 errno=0"),
    ] {
        let (target, target2, _prepared) =
            resolve(&file(case, Dir::Data, SIGNAL), &canaries).expect("解析目标");
        let outcome = run_worker(
            Spec {
                mode: "probe",
                action: Some(Action::Kill),
                scope: Some(Scope::L2),
                case,
                runtime: canaries.runtime.to_str().expect("UTF-8"),
                target: Some(&target),
                target2: Some(&target2),
                listen: None,
                extra: vec![(abi, "2".to_string()), (noseccomp, "1".to_string())],
                on_spawn: None,
            },
            Duration::from_secs(20),
        );
        assert_eq!(
            outcome.field("RESULT "),
            Some(needle),
            "{case}: {}",
            outcome.stderr
        );
    }
    // 本机的 ABI 只开 Landlock：截断从 ABI 3 起由 Landlock 拒绝（EACCES）。本机就是 ABI 2 时没有这一项。
    let native = landlock_abi();
    if native < 3 {
        eprintln!("跳过：本机 Landlock ABI {native} 不管截断，没有“只开 Landlock 也拒绝”的对照");
        return;
    }
    let (target, target2, prepared) =
        resolve(&file("truncate_target", Dir::Data, SIGNAL), &canaries).expect("解析目标");
    let outcome = run_worker(
        Spec {
            mode: "probe",
            action: Some(Action::Kill),
            scope: Some(Scope::L2),
            case: "truncate_target",
            runtime: canaries.runtime.to_str().expect("UTF-8"),
            target: Some(&target),
            target2: Some(&target2),
            listen: None,
            extra: vec![(abi, native.to_string()), (noseccomp, "1".to_string())],
            on_spawn: None,
        },
        Duration::from_secs(20),
    );
    check_expect("本机的 ABI 只开 Landlock 的截断", DENIED, &outcome)
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        std::fs::metadata(&prepared.expect("目标").target)
            .expect("金丝雀")
            .len(),
        CANARY.len() as u64
    );
}
