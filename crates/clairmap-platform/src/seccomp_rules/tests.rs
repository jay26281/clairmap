//! 单元测试（SBX-003，规范第 4.6、4.7 节）：用 [`interp`] 里的解释器执行生成的程序，表驱动地断言每个调用号在每层的动作；
//! 另核对规则表的结构、参数条件、架构检查、两种违规动作的差别、程序本身的合法性，以及 Landlock 的位表。
//!
//! 期望值由这里的“规范模型”给出：按规范第 4.7 节的文字、用调用号的名字直接写出来的判定函数（[`model_layer`]），
//! 与规则表的编译互不相干。

mod interp;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::bpf;
use super::rules;
use super::x86_64::{self as syscalls, nr_of as lookup_nr};
use super::{
    AUDIT_ARCH_X86_64, FilterParams, FilterSet, PathRule, ReadScope, RulesError, SECCOMP_RET_ALLOW,
    SECCOMP_RET_ERRNO, SECCOMP_RET_KILL_PROCESS, SECCOMP_RET_KILL_THREAD, SECCOMP_RET_TRAP,
    SockFilter, ViolationAction, X32_SYSCALL_BIT, build_filters, landlock_rules,
};
use interp::SeccompData;

const ALLOW: u32 = SECCOMP_RET_ALLOW;
const KILL_PROCESS: u32 = SECCOMP_RET_KILL_PROCESS;
const TRAP: u32 = SECCOMP_RET_TRAP;

/// `SECCOMP_RET_ERRNO | errno`。
const fn errno(code: u32) -> u32 {
    SECCOMP_RET_ERRNO | code
}

const EACCES: u32 = errno(13);
const ENOSYS: u32 = errno(38);
/// `AUDIT_ARCH_I386`：`int 0x80` 进入内核时 `seccomp_data.arch` 的值。
const AUDIT_ARCH_I386: u32 = 0x4000_0003;
/// `AUDIT_ARCH_AARCH64`。
const AUDIT_ARCH_AARCH64: u32 = 0xC000_00B7;
const SIGSYS: u32 = 31;

// 规范模型用的常量（按内核头文件直接写，不从 rules 模块拿，这样规则表里的常量拼错会被发现）。
const O_WRITE_FLAGS: u32 = 0o1 | 0o2 | 0o100 | 0o1000 | 0o2000 | 0o2000_0000;
const CLONE_THREAD: u64 = 0x0001_0000;
const CLONE_NS_BITS: u32 = 0x80
    | 0x0002_0000
    | 0x0200_0000
    | 0x0400_0000
    | 0x0800_0000
    | 0x1000_0000
    | 0x2000_0000
    | 0x4000_0000;
const PR_SET_NAME: u32 = 15;
const FCNTL_OK: &[u32] = &[0, 1, 2, 3, 4, 1030];

// ---------- 规范里的清单（按名字） ----------

/// 规范第 4.7.3 节：V2 实测的最小放行清单，21 项。
const SPEC_MINIMAL: &[&str] = &[
    "mmap",
    "mprotect",
    "munmap",
    "read",
    "write",
    "rt_sigaction",
    "rt_sigprocmask",
    "rt_sigreturn",
    "sigaltstack",
    "gettid",
    "futex",
    "clock_nanosleep",
    "clone",
    "exit",
    "exit_group",
    "fstat",
    "fcntl",
    "open",
    "getrandom",
    "tkill",
    "prctl",
];

/// 规范第 4.7.3 节：稳妥项；另加 L1 在真内核上跑工作负载后认定必需的 `mremap`（C 库的 `realloc` 扩大 mmap 分配的大块时
/// 走它，见 `rules::layer_a`）。
const SPEC_SAFE: &[&str] = &[
    "close",
    "restart_syscall",
    "madvise",
    "brk",
    "sched_yield",
    "tgkill",
    "kill",
    "mremap",
];

/// 规范第 4.7.3 节：明确不放行的。
const SPEC_NOT_ALLOWED: &[&str] = &[
    "lseek",
    "pread64",
    "readv",
    "writev",
    "nanosleep",
    "getpid",
    "set_tid_address",
    "clock_gettime",
    "rseq",
    "set_robust_list",
    "poll",
    "uname",
    "getdents64",
];

/// 规范第 4.7.1 节：B 层在 L2 下匹配的调用（含带写类标志的 `open`、`openat`）。
const SPEC_B_L2: &[&str] = &[
    "creat",
    "openat2",
    "chdir",
    "open",
    "openat",
    "stat",
    "lstat",
    "newfstatat",
    "statx",
    "access",
    "faccessat",
    "faccessat2",
    "readlink",
    "readlinkat",
    "statfs",
    "getxattr",
    "lgetxattr",
    "listxattr",
    "llistxattr",
    "socket",
    "socketpair",
];

/// L1 下 B 层另匹配的调用：规范点名 `getcwd`、`inotify_add_watch`、`uselib`，“等其余按路径的调用”取只读的那几个。
const SPEC_B_L1_EXTRA: &[&str] = &[
    "getcwd",
    "inotify_add_watch",
    "uselib",
    "statmount",
    "listmount",
    "fanotify_mark",
];

/// 本实现相对规范第 4.7.3 节的取舍：这三个不放行（签名里没有自身进程号，“目标等于自身”写不进过滤器）。
const DROPPED: &[&str] = &["tkill", "tgkill", "kill"];

/// 规范第 4.7.4 节的必须拒绝清单（加任务说明点名的 `kexec_*`、`uname`，原型 deny 清单里的几项），按规范里的类别排。
/// 每项都“任何参数都不放行”；第二列是它实际得到的动作。
const MUST_DENY: &[(&str, Deny)] = &[
    // 网络：`socket`、`socketpair` 由 B 层返回 EACCES，其余违规即终止
    ("socket", Deny::Eacces),
    ("socketpair", Deny::Eacces),
    ("connect", Deny::Violation),
    ("bind", Deny::Violation),
    ("listen", Deny::Violation),
    ("accept", Deny::Violation),
    ("accept4", Deny::Violation),
    ("sendto", Deny::Violation),
    ("sendmsg", Deny::Violation),
    ("sendmmsg", Deny::Violation),
    ("recvfrom", Deny::Violation),
    ("recvmsg", Deny::Violation),
    ("recvmmsg", Deny::Violation),
    ("setsockopt", Deny::Violation),
    ("getsockopt", Deny::Violation),
    ("shutdown", Deny::Violation),
    ("getsockname", Deny::Violation),
    ("getpeername", Deny::Violation),
    // 异步 I/O
    ("io_uring_setup", Deny::Violation),
    ("io_uring_enter", Deny::Violation),
    ("io_uring_register", Deny::Violation),
    // 进程创建：`clone3` 由 C 层返回 ENOSYS
    ("fork", Deny::Violation),
    ("vfork", Deny::Violation),
    ("execve", Deny::Violation),
    ("execveat", Deny::Violation),
    ("clone3", Deny::Enosys),
    // 跨进程
    ("ptrace", Deny::Violation),
    ("process_vm_readv", Deny::Violation),
    ("process_vm_writev", Deny::Violation),
    ("pidfd_open", Deny::Violation),
    ("pidfd_getfd", Deny::Violation),
    ("kcmp", Deny::Violation),
    ("process_madvise", Deny::Violation),
    ("process_mrelease", Deny::Violation),
    // 改属性
    ("chmod", Deny::Violation),
    ("fchmod", Deny::Violation),
    ("fchmodat", Deny::Violation),
    ("fchmodat2", Deny::Violation),
    ("chown", Deny::Violation),
    ("fchown", Deny::Violation),
    ("lchown", Deny::Violation),
    ("fchownat", Deny::Violation),
    ("utime", Deny::Violation),
    ("utimes", Deny::Violation),
    ("futimesat", Deny::Violation),
    ("utimensat", Deny::Violation),
    ("setxattr", Deny::Violation),
    ("lsetxattr", Deny::Violation),
    ("fsetxattr", Deny::Violation),
    ("removexattr", Deny::Violation),
    ("lremovexattr", Deny::Violation),
    ("fremovexattr", Deny::Violation),
    ("setxattrat", Deny::Violation),
    ("getxattrat", Deny::Violation),
    ("listxattrat", Deny::Violation),
    ("removexattrat", Deny::Violation),
    ("file_setattr", Deny::Violation),
    ("file_getattr", Deny::Violation),
    ("open_tree_attr", Deny::Violation),
    // 截断与预分配
    ("truncate", Deny::Violation),
    ("ftruncate", Deny::Violation),
    ("fallocate", Deny::Violation),
    // 改名、删除、建链接与目录
    ("unlink", Deny::Violation),
    ("unlinkat", Deny::Violation),
    ("rename", Deny::Violation),
    ("renameat", Deny::Violation),
    ("renameat2", Deny::Violation),
    ("link", Deny::Violation),
    ("linkat", Deny::Violation),
    ("symlink", Deny::Violation),
    ("symlinkat", Deny::Violation),
    ("mkdir", Deny::Violation),
    ("mkdirat", Deny::Violation),
    ("rmdir", Deny::Violation),
    ("mknod", Deny::Violation),
    ("mknodat", Deny::Violation),
    // 写方式打开：`creat`、`openat2` 由 B 层返回 EACCES（`open`、`openat` 见专门的测试）
    ("creat", Deny::Eacces),
    ("openat2", Deny::Eacces),
    // 写入目标
    ("writev", Deny::Violation),
    ("pwrite64", Deny::Violation),
    ("pwritev", Deny::Violation),
    ("pwritev2", Deny::Violation),
    // 进程间存储
    ("shmget", Deny::Violation),
    ("shmat", Deny::Violation),
    ("shmdt", Deny::Violation),
    ("shmctl", Deny::Violation),
    ("msgget", Deny::Violation),
    ("msgsnd", Deny::Violation),
    ("msgrcv", Deny::Violation),
    ("msgctl", Deny::Violation),
    ("semget", Deny::Violation),
    ("semop", Deny::Violation),
    ("semtimedop", Deny::Violation),
    ("semctl", Deny::Violation),
    ("mq_open", Deny::Violation),
    ("mq_unlink", Deny::Violation),
    ("mq_timedsend", Deny::Violation),
    ("mq_timedreceive", Deny::Violation),
    ("mq_notify", Deny::Violation),
    ("mq_getsetattr", Deny::Violation),
    // 密钥环
    ("add_key", Deny::Violation),
    ("keyctl", Deny::Violation),
    ("request_key", Deny::Violation),
    // 信号：向自身发信号的三个在本实现里也不放行
    ("kill", Deny::Violation),
    ("tgkill", Deny::Violation),
    ("tkill", Deny::Violation),
    ("rt_sigqueueinfo", Deny::Violation),
    ("rt_tgsigqueueinfo", Deny::Violation),
    ("pidfd_send_signal", Deny::Violation),
    // 命名空间与挂载
    ("unshare", Deny::Violation),
    ("setns", Deny::Violation),
    ("mount", Deny::Violation),
    ("umount2", Deny::Violation),
    ("pivot_root", Deny::Violation),
    ("chroot", Deny::Violation),
    ("open_tree", Deny::Violation),
    ("move_mount", Deny::Violation),
    ("fsopen", Deny::Violation),
    ("fsconfig", Deny::Violation),
    ("fsmount", Deny::Violation),
    ("fspick", Deny::Violation),
    ("mount_setattr", Deny::Violation),
    ("listns", Deny::Violation),
    // 内核攻击面
    ("bpf", Deny::Violation),
    ("perf_event_open", Deny::Violation),
    ("userfaultfd", Deny::Violation),
    ("personality", Deny::Violation),
    ("kexec_load", Deny::Violation),
    ("kexec_file_load", Deny::Violation),
    ("init_module", Deny::Violation),
    ("finit_module", Deny::Violation),
    ("delete_module", Deny::Violation),
    ("acct", Deny::Violation),
    ("syslog", Deny::Violation),
    ("quotactl", Deny::Violation),
    ("quotactl_fd", Deny::Violation),
    ("uprobe", Deny::Violation),
    ("uretprobe", Deny::Violation),
    ("lsm_set_self_attr", Deny::Violation),
    ("lsm_get_self_attr", Deny::Violation),
    ("lsm_list_modules", Deny::Violation),
    // 句柄方式打开
    ("name_to_handle_at", Deny::Violation),
    ("open_by_handle_at", Deny::Violation),
    // 终端与设备：`ioctl` 在本实现里一律不放行
    ("ioctl", Deny::Violation),
    // 进程属性：`prctl` 的放行形式见专门的测试；`prlimit64`、`setrlimit`、`getrlimit` 一律不放行
    ("prlimit64", Deny::Violation),
    ("setrlimit", Deny::Violation),
    ("getrlimit", Deny::Violation),
    // 其他
    ("memfd_create", Deny::Violation),
    ("memfd_secret", Deny::Violation),
    ("mseal", Deny::Violation),
    ("map_shadow_stack", Deny::Violation),
    // 任务说明点名的
    ("uname", Deny::Violation),
    ("seccomp", Deny::Violation),
    ("landlock_create_ruleset", Deny::Violation),
    ("landlock_add_rule", Deny::Violation),
    ("landlock_restrict_self", Deny::Violation),
    // 原型 deny 清单里的其余项
    ("setuid", Deny::Violation),
    ("setgid", Deny::Violation),
    ("capset", Deny::Violation),
    ("capget", Deny::Violation),
    ("membarrier", Deny::Violation),
    ("sysinfo", Deny::Violation),
    ("fchdir", Deny::Violation),
    ("settimeofday", Deny::Violation),
    ("sethostname", Deny::Violation),
    ("setdomainname", Deny::Violation),
    ("reboot", Deny::Violation),
    ("swapon", Deny::Violation),
    ("swapoff", Deny::Violation),
    ("iopl", Deny::Violation),
    ("ioperm", Deny::Violation),
    ("vhangup", Deny::Violation),
    ("modify_ldt", Deny::Violation),
    ("arch_prctl", Deny::Violation),
    ("create_module", Deny::Violation),
    ("query_module", Deny::Violation),
    ("close_range", Deny::Violation),
    ("dup", Deny::Violation),
    ("dup2", Deny::Violation),
    ("dup3", Deny::Violation),
    ("pipe", Deny::Violation),
    ("pipe2", Deny::Violation),
    ("sendfile", Deny::Violation),
    ("splice", Deny::Violation),
    ("tee", Deny::Violation),
    ("vmsplice", Deny::Violation),
    ("copy_file_range", Deny::Violation),
    ("futex_waitv", Deny::Violation),
    ("futex_wait", Deny::Violation),
    ("futex_wake", Deny::Violation),
    ("futex_requeue", Deny::Violation),
    ("rseq_slice_yield", Deny::Violation),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Deny {
    /// 三层叠加后是违规动作。
    Violation,
    /// B 层返回 EACCES。
    Eacces,
    /// C 层返回 ENOSYS。
    Enosys,
}

// ---------- 规范模型 ----------

/// 名字（小写）→ 号。模型按名字写，解析一次后查表。
static NR: LazyLock<HashMap<&'static str, u32>> = LazyLock::new(|| {
    let mut table = HashMap::new();
    for &(name, n) in syscalls::NAMES {
        let lowered: &'static mut str = name.to_ascii_lowercase().leak();
        table.insert(&*lowered, n);
    }
    assert_eq!(table.len(), syscalls::NAMES.len());
    table
});

fn nr(name: &str) -> u32 {
    *NR.get(name)
        .unwrap_or_else(|| panic!("x86_64 系统调用表里没有 {name}"))
}

/// 号表自带的按名查找（不分大小写）与上面的表一致。
#[test]
fn sbx_003_name_lookup_helpers_agree() {
    for &(name, n) in syscalls::NAMES {
        assert_eq!(lookup_nr(&name.to_ascii_lowercase()), n);
        assert_eq!(syscalls::name(n), Some(name));
    }
    assert_eq!(syscalls::name(472), None);
}

/// 几张清单的调用号，解析一次。
static B_META_L2: LazyLock<Vec<u32>> = LazyLock::new(|| {
    [
        "stat",
        "lstat",
        "newfstatat",
        "statx",
        "access",
        "faccessat",
        "faccessat2",
        "readlink",
        "readlinkat",
        "statfs",
        "getxattr",
        "lgetxattr",
        "listxattr",
        "llistxattr",
    ]
    .iter()
    .map(|name| nr(name))
    .collect()
});
static B_L1_EXTRA: LazyLock<Vec<u32>> =
    LazyLock::new(|| SPEC_B_L1_EXTRA.iter().map(|name| nr(name)).collect());
static A_PLAIN: LazyLock<Vec<u32>> = LazyLock::new(|| {
    let conditional = ["write", "clone", "fcntl", "prctl", "rt_sigaction"];
    SPEC_MINIMAL
        .iter()
        .chain(SPEC_SAFE)
        .chain(SPEC_B_L2)
        .chain(["clone3"].iter())
        .filter(|name| !conditional.contains(name) && !DROPPED.contains(name))
        .map(|name| nr(name))
        .collect()
});

/// 规范第 4.7.1 节：B 层在这个范围下匹配 `n` 吗。
fn model_b(n: u32, scope: ReadScope, args: &[u64; 6]) -> bool {
    if n == nr("creat")
        || n == nr("openat2")
        || n == nr("chdir")
        || n == nr("socket")
        || n == nr("socketpair")
        || B_META_L2.contains(&n)
    {
        return true;
    }
    // `open(pathname, flags, mode)` 的标志在 args[1]，`openat(dirfd, pathname, flags, mode)` 的在 args[2]。
    if n == nr("open") {
        return scope == ReadScope::LockOnly || args[1] as u32 & O_WRITE_FLAGS != 0;
    }
    if n == nr("openat") {
        return scope == ReadScope::LockOnly || args[2] as u32 & O_WRITE_FLAGS != 0;
    }
    scope == ReadScope::LockOnly && B_L1_EXTRA.contains(&n)
}

/// 规范第 4.7.3 节：A 层放行 `n` 吗。产品的清单 = 最小清单 + 稳妥项 + C、B 两层管到的调用，`tkill`、`tgkill`、`kill` 除外。
fn model_a(n: u32, args: &[u64; 6], params: &FilterParams) -> bool {
    let lo = |arg: usize| args[arg] as u32;
    let hi = |arg: usize| (args[arg] >> 32) as u32;
    if A_PLAIN.contains(&n) || (params.scope == ReadScope::LockOnly && B_L1_EXTRA.contains(&n)) {
        return true;
    }
    let is_trap = params.action == ViolationAction::Trap;
    if n == nr("write") {
        lo(0) == 1 || lo(0) == 2
    } else if n == nr("fcntl") {
        FCNTL_OK.contains(&lo(1))
    } else if n == nr("clone") {
        hi(0) == 0 && lo(0) & CLONE_NS_BITS == 0 && lo(0) & CLONE_THREAD as u32 != 0
    } else if n == nr("prctl") {
        lo(0) == PR_SET_NAME || rules::PR_GET_ALL.contains(&lo(0))
    } else if n == nr("rt_sigaction") {
        !is_trap || lo(0) != SIGSYS
    } else {
        false
    }
}

fn violation(params: &FilterParams) -> u32 {
    match params.action {
        ViolationAction::KillProcess => KILL_PROCESS,
        ViolationAction::Trap => TRAP,
    }
}

/// 规范模型：某一层对这次调用的动作（规范第 4.7.1、4.7.2 节）。
fn model_layer(layer: usize, data: &SeccompData, params: &FilterParams) -> u32 {
    if data.arch != AUDIT_ARCH_X86_64 || data.nr & X32_SYSCALL_BIT != 0 {
        return violation(params);
    }
    match layer {
        0 if data.nr == nr("clone3") => ENOSYS,
        0 => ALLOW,
        1 if model_b(data.nr, params.scope, &data.args) => EACCES,
        1 => ALLOW,
        _ if model_a(data.nr, &data.args, params) => ALLOW,
        _ => violation(params),
    }
}

fn model_final(data: &SeccompData, params: &FilterParams) -> u32 {
    strictest(&[0, 1, 2].map(|layer| model_layer(layer, data, params)))
}

// ---------- 执行与比较的辅助 ----------

/// 内核对一个调用取各层里最严格的动作：终止进程 > 只终止线程 > 陷入 > 返回错误码 > 通知 > 跟踪 > 记录 > 放行。
fn rank(action: u32) -> u8 {
    match action & 0xFFFF_0000 {
        SECCOMP_RET_KILL_PROCESS => 8,
        SECCOMP_RET_KILL_THREAD => 7,
        SECCOMP_RET_TRAP => 6,
        SECCOMP_RET_ERRNO => 5,
        0x7FC0_0000 => 4,
        0x7FF0_0000 => 3,
        0x7FFC_0000 => 2,
        SECCOMP_RET_ALLOW => 1,
        other => panic!("未知的 seccomp 动作 {other:#x}"),
    }
}

fn strictest(actions: &[u32; 3]) -> u32 {
    *actions
        .iter()
        .max_by_key(|action| rank(**action))
        .expect("三层")
}

fn all_params() -> [FilterParams; 4] {
    [
        FilterParams {
            action: ViolationAction::KillProcess,
            scope: ReadScope::Landlock,
        },
        FilterParams {
            action: ViolationAction::KillProcess,
            scope: ReadScope::LockOnly,
        },
        FilterParams {
            action: ViolationAction::Trap,
            scope: ReadScope::Landlock,
        },
        FilterParams {
            action: ViolationAction::Trap,
            scope: ReadScope::LockOnly,
        },
    ]
}

fn build(params: &FilterParams) -> FilterSet {
    build_filters(params).expect("在 x86_64 上生成过滤器")
}

/// 三层各自对这次调用的动作，按安装次序。
fn run_stack(set: &FilterSet, data: &SeccompData) -> [u32; 3] {
    let bytes = data.bytes();
    let mut actions = [0; 3];
    for (layer, program) in set.in_install_order().into_iter().enumerate() {
        actions[layer] = interp::run(program, &bytes);
    }
    actions
}

fn final_action(set: &FilterSet, data: &SeccompData) -> u32 {
    strictest(&run_stack(set, data))
}

fn name(n: u32) -> &'static str {
    syscalls::name(n).unwrap_or("?")
}

fn insn(code: u16, jt: u8, jf: u8, k: u32) -> SockFilter {
    SockFilter { code, jt, jf, k }
}

/// 简单的可重复伪随机数（xorshift64），让随机参数可复现。
struct Random(u64);

impl Random {
    fn word(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn args(&mut self) -> [u64; 6] {
        let mut args = [0; 6];
        for arg in &mut args {
            *arg = self.word();
        }
        args
    }
}

/// 常用参数向量：全零、全一、有代表性的几个值，加 32 个伪随机向量。对没有参数条件的调用，这些已经够多。
fn common_vectors() -> Vec<[u64; 6]> {
    let mut vectors = vec![[0; 6], [u64::MAX; 6]];
    for first in [
        1u64,
        2,
        3,
        4,
        0x40,
        0x8000,
        0x1_0000,
        0x4000_0000,
        0x1_0000_0000,
        1 << 63,
    ] {
        vectors.push([first, 0, 0, 0, 0, 0]);
        vectors.push([0, first, 0, 0, 0, 0]);
    }
    let mut random = Random(0x5EED_1234_ABCD_0001);
    for _ in 0..32 {
        vectors.push(random.args());
    }
    vectors
}

/// 穷举参数向量：常用向量，加前三个参数每一位单独置位（条件只看前两个参数的低 32 位与第一个参数的高 32 位），
/// 再加 64 个伪随机向量。
fn exhaustive_vectors() -> Vec<[u64; 6]> {
    let mut vectors = common_vectors();
    for arg in 0..3 {
        for bit in 0..64 {
            let mut args = [0; 6];
            args[arg] = 1 << bit;
            vectors.push(args);
        }
    }
    let mut random = Random(0x5EED_1234_ABCD_0002);
    for _ in 0..64 {
        vectors.push(random.args());
    }
    vectors
}

/// 规则里带参数条件的调用：对这些调用用穷举的参数向量。
fn is_conditional(n: u32) -> bool {
    [
        "write",
        "fcntl",
        "clone",
        "prctl",
        "rt_sigaction",
        "open",
        "openat",
    ]
    .iter()
    .any(|name| nr(name) == n)
}

// ---------- 表驱动 ----------

// REQ: SBX-003
#[test]
fn sbx_003_table_driven_every_syscall_in_every_layer() {
    let common = common_vectors();
    let exhaustive = exhaustive_vectors();
    let mut checked = 0usize;
    for params in all_params() {
        let set = build(&params);
        let tables = rules::tables(&params);
        let table_actions = [ENOSYS, EACCES, ALLOW];
        let table_defaults = [ALLOW, ALLOW, violation(&params)];
        for n in 0..=600u32 {
            let vectors = if is_conditional(n) {
                &exhaustive
            } else {
                &common
            };
            for args in vectors {
                let data = SeccompData::new(n, *args);
                let got = run_stack(&set, &data);
                let layers = [&tables.clone3, &tables.deny, &tables.allow];
                for layer in 0..3 {
                    let want = model_layer(layer, &data, &params);
                    assert_eq!(
                        got[layer],
                        want,
                        "nr={n} ({}) {} 层，args={args:#x?}，params={params:?}",
                        name(n),
                        ["C", "B", "A"][layer]
                    );
                    // 规则表按条件匹配的语义与解释器执行的结果一致。
                    let matched = layers[layer].iter().any(|entry| entry.matches(n, args));
                    assert_eq!(
                        got[layer],
                        if matched {
                            table_actions[layer]
                        } else {
                            table_defaults[layer]
                        },
                        "nr={n} ({}) {} 层的规则表与程序不一致，args={args:#x?}",
                        name(n),
                        ["C", "B", "A"][layer]
                    );
                }
                assert_eq!(
                    final_action(&set, &data),
                    model_final(&data, &params),
                    "nr={n} ({}) 叠加后的动作，args={args:#x?}，params={params:?}",
                    name(n)
                );
                checked += 1;
            }
        }
        // 越界与特殊的调用号：表外的、带符号位的，C、B 两层不管，A 层按违规动作处理，哪怕低位是放行的调用。
        for n in [
            601u32,
            1000,
            0x8000_0000,
            0x8000_0001,
            0xBFFF_FFFF,
            0x8000_01B3,
        ] {
            let data = SeccompData::new(n, [0; 6]);
            assert_eq!(
                run_stack(&set, &data),
                [ALLOW, ALLOW, violation(&params)],
                "nr={n:#x}"
            );
            assert_eq!(final_action(&set, &data), violation(&params), "nr={n:#x}");
            assert_eq!(model_final(&data, &params), violation(&params), "nr={n:#x}");
        }
        // 带 x32 位的调用号：三层的架构检查都按违规动作处理，哪怕低位是放行的调用或是 clone3。
        for n in [
            X32_SYSCALL_BIT,
            X32_SYSCALL_BIT | 1,
            X32_SYSCALL_BIT | nr("read"),
            X32_SYSCALL_BIT | nr("write"),
            X32_SYSCALL_BIT | nr("clone3"),
            X32_SYSCALL_BIT | nr("socket"),
            0xC000_0000 | nr("read"),
            0xC000_0000 | nr("clone3"),
            0x7FFF_FFFF,
            0xFFFF_FFFE,
            0xFFFF_FFFF,
        ] {
            let data = SeccompData::new(n, [0; 6]);
            assert_eq!(run_stack(&set, &data), [violation(&params); 3], "nr={n:#x}");
            assert_eq!(final_action(&set, &data), violation(&params), "nr={n:#x}");
            assert_eq!(model_final(&data, &params), violation(&params), "nr={n:#x}");
        }
    }
    assert!(checked > 601 * 4);
}

// REQ: SBX-003
#[test]
fn sbx_003_must_deny_list_is_never_allowed() {
    let vectors = exhaustive_vectors();
    let mut names = BTreeSet::new();
    for &(syscall, deny) in MUST_DENY {
        assert!(names.insert(syscall), "必须拒绝清单里重复的 {syscall}");
        let n = nr(syscall);
        for params in all_params() {
            let set = build(&params);
            for args in &vectors {
                let actions = run_stack(&set, &SeccompData::new(n, *args));
                assert_ne!(
                    strictest(&actions),
                    ALLOW,
                    "{syscall} 被放行了：args={args:#x?}，params={params:?}，三层={actions:#x?}"
                );
                let (want, layer) = match deny {
                    Deny::Violation => (violation(&params), 2),
                    Deny::Eacces => (EACCES, 1),
                    Deny::Enosys => (ENOSYS, 0),
                };
                assert_eq!(
                    actions[layer],
                    want,
                    "{syscall} 在 {} 层的动作，args={args:#x?}",
                    ["C", "B", "A"][layer]
                );
                assert_eq!(
                    strictest(&actions),
                    want,
                    "{syscall} 叠加后的动作，params={params:?}"
                );
            }
        }
        assert!(syscalls::name(n).is_some(), "{syscall} 不在调用号表里");
    }
}

// REQ: SBX-003
#[test]
fn sbx_003_allow_list_matches_the_specification() {
    // 带条件的调用各给一组能放行的参数：A 层只要有一组参数放行就算在清单里。
    let probes = [
        [0u64; 6],
        [1, 0, 0, 0, 0, 0],
        [CLONE_THREAD, 0, 0, 0, 0, 0],
        [u64::from(PR_SET_NAME), 0, 0, 0, 0, 0],
    ];
    for params in all_params() {
        let set = build(&params);
        let mut allowed = BTreeSet::new();
        for n in 0..=600u32 {
            if probes
                .iter()
                .any(|args| run_stack(&set, &SeccompData::new(n, *args))[2] == ALLOW)
            {
                allowed.insert(
                    syscalls::name(n)
                        .expect("放行的调用都在号表里")
                        .to_ascii_lowercase(),
                );
            }
        }
        let mut expected: BTreeSet<String> = SPEC_MINIMAL
            .iter()
            .chain(SPEC_SAFE)
            .chain(SPEC_B_L2)
            .chain(["clone3"].iter())
            .filter(|name| !DROPPED.contains(name))
            .map(|name| (*name).to_owned())
            .collect();
        if params.scope == ReadScope::LockOnly {
            expected.extend(SPEC_B_L1_EXTRA.iter().map(|name| (*name).to_owned()));
        }
        assert_eq!(allowed, expected, "params={params:?}");
        // 规范明确不放行的一个都不放行。
        for not_allowed in SPEC_NOT_ALLOWED {
            assert!(
                !allowed.contains(*not_allowed),
                "{not_allowed} 在 params={params:?} 下被放行"
            );
        }
        for dropped in DROPPED {
            assert!(!allowed.contains(*dropped), "{dropped} 被放行");
        }
    }
    // 三张表里没有重复的调用号。
    for params in all_params() {
        let tables = rules::tables(&params);
        for table in [&tables.clone3, &tables.deny, &tables.allow] {
            let mut seen = BTreeSet::new();
            for entry in table {
                assert!(
                    seen.insert(entry.nr()),
                    "params={params:?} 的规则表里 {} 出现两次",
                    name(entry.nr())
                );
            }
        }
    }
}

// ---------- 参数条件 ----------

// REQ: SBX-003
#[test]
fn sbx_003_open_flags_decide_between_landlock_and_eacces() {
    const O_LARGEFILE: u32 = 0o100000;
    const O_PATH: u32 = 0o10000000;
    const O_DIRECTORY: u32 = 0o200000;
    const O_CLOEXEC: u32 = 0o2000000;
    let read_only = [
        0u32,
        O_LARGEFILE,
        O_DIRECTORY | O_PATH,
        O_CLOEXEC,
        0o400 | O_LARGEFILE,
    ];
    let writing = [
        0o1u32,
        0o2,
        0o100,
        0o1000,
        0o2000,
        0o2000_0000,
        0o100 | 0o2000,
        0o2000_0000 | O_DIRECTORY,
    ];
    for params in all_params() {
        let set = build(&params);
        let eacces = params.scope == ReadScope::LockOnly;
        // 真实内核验证抓到过这个错：标志的位置写成了 args[0]、args[1]（那是路径指针与 dirfd）。
        for (syscall, flag_arg) in [("open", 1usize), ("openat", 2)] {
            let n = nr(syscall);
            let with_flags = |flags: u32, high: u32| {
                let mut args = [0u64; 6];
                args[flag_arg] = u64::from(high) << 32 | u64::from(flags);
                args
            };
            // 路径指针（与 dirfd）的位不受影响：指针的值恰好含全部写类位也只看标志参数。
            let pointer = 0x7f12_0400_0643u64;
            let mut args = [0u64; 6];
            args[0] = pointer;
            args[flag_arg] = 0;
            assert_eq!(
                final_action(&set, &SeccompData::new(n, args)),
                if eacces { EACCES } else { ALLOW },
                "{syscall} 指针像写类标志"
            );
            let mut args = [0u64; 6];
            args[0] = u64::MAX;
            args[flag_arg] = 0;
            assert_eq!(
                final_action(&set, &SeccompData::new(n, args)),
                if eacces { EACCES } else { ALLOW },
                "{syscall} dirfd 为 -1"
            );
            args[flag_arg] = 0o1u64;
            assert_eq!(
                final_action(&set, &SeccompData::new(n, args)),
                EACCES,
                "{syscall} 只看标志参数"
            );
            for flags in read_only {
                let want = if eacces { EACCES } else { ALLOW };
                assert_eq!(
                    final_action(&set, &SeccompData::new(n, with_flags(flags, 0))),
                    want,
                    "{syscall} 只读标志 {flags:#o}"
                );
                // 内核按 int 读标志，高 32 位是垃圾不影响。
                assert_eq!(
                    final_action(&set, &SeccompData::new(n, with_flags(flags, 0xFFFF_FFFF))),
                    want,
                    "{syscall} 只读标志带高位垃圾 {flags:#o}"
                );
            }
            for flags in writing {
                assert_eq!(
                    final_action(&set, &SeccompData::new(n, with_flags(flags, 0))),
                    EACCES,
                    "{syscall} 写类标志 {flags:#o}"
                );
                for ro in read_only {
                    assert_eq!(
                        final_action(&set, &SeccompData::new(n, with_flags(flags | ro, 0))),
                        EACCES,
                        "{syscall} {:#o}",
                        flags | ro
                    );
                }
            }
            // 写类位只看低 32 位：高 32 位带 O_WRONLY 不算。
            assert_eq!(
                final_action(&set, &SeccompData::new(n, with_flags(0, 0o1))),
                if eacces { EACCES } else { ALLOW }
            );
            // 每一位单独置位：带写类位的 EACCES，其余只在 L1 下 EACCES。
            for bit in 0..32 {
                let flags = 1u32 << bit;
                let want = if eacces || flags & O_WRITE_FLAGS != 0 {
                    EACCES
                } else {
                    ALLOW
                };
                assert_eq!(
                    final_action(&set, &SeccompData::new(n, with_flags(flags, 0))),
                    want,
                    "{syscall} 标志位 {bit}"
                );
            }
        }
    }
}

// REQ: SBX-003
#[test]
fn sbx_003_socket_calls_return_eacces_for_any_arguments() {
    // 常见协议族、类型与未知值。
    let mut vectors = exhaustive_vectors();
    for domain in [0u64, 1, 2, 3, 10, 16, 17, 26, 40, u64::MAX] {
        for kind in [0u64, 1, 2, 3, 0o40000000 | 1, u64::MAX] {
            vectors.push([domain, kind, 0, 0, 0, 0]);
            vectors.push([domain, kind, u64::MAX, 0, 0, 0]);
        }
    }
    for params in all_params() {
        let set = build(&params);
        for syscall in ["socket", "socketpair"] {
            let n = nr(syscall);
            for args in &vectors {
                let actions = run_stack(&set, &SeccompData::new(n, *args));
                assert_eq!(actions, [ALLOW, EACCES, ALLOW], "{syscall} args={args:#x?}");
            }
        }
    }
}

// REQ: SBX-003
#[test]
fn sbx_003_clone_requires_thread_and_no_namespace_bits() {
    const CLONE_VM: u64 = 0x100;
    const CLONE_FS: u64 = 0x200;
    const CLONE_FILES: u64 = 0x400;
    const CLONE_SIGHAND: u64 = 0x800;
    const CLONE_VFORK: u64 = 0x4000;
    const CLONE_SYSVSEM: u64 = 0x40000;
    const CLONE_SETTLS: u64 = 0x80000;
    const CLONE_PARENT_SETTID: u64 = 0x10_0000;
    const CLONE_CHILD_CLEARTID: u64 = 0x20_0000;
    // musl 的 pthread_create 用的标志。
    let thread = CLONE_THREAD
        | CLONE_VM
        | CLONE_FS
        | CLONE_FILES
        | CLONE_SIGHAND
        | CLONE_SYSVSEM
        | CLONE_SETTLS
        | CLONE_PARENT_SETTID
        | CLONE_CHILD_CLEARTID;
    for params in all_params() {
        let set = build(&params);
        let n = nr("clone");
        let action =
            |flags: u64| final_action(&set, &SeccompData::new(n, [flags, 0x1000, 0, 0, 0, 0]));
        assert_eq!(action(thread), ALLOW, "建线程");
        assert_eq!(action(CLONE_THREAD), ALLOW, "只带 CLONE_THREAD");
        // 不建线程：fork、vfork 一类
        assert_eq!(action(0), violation(&params), "flags = 0");
        assert_eq!(action(17), violation(&params), "SIGCHLD");
        assert_eq!(action(CLONE_VM), violation(&params), "CLONE_VM");
        assert_eq!(action(CLONE_VM | CLONE_VFORK), violation(&params), "vfork");
        // 带命名空间位
        for bit in [
            0x80u64,
            0x2_0000,
            0x200_0000,
            0x400_0000,
            0x800_0000,
            0x1000_0000,
            0x2000_0000,
            0x4000_0000,
        ] {
            assert_eq!(
                action(thread | bit),
                violation(&params),
                "thread | {bit:#x}"
            );
            assert_eq!(action(bit), violation(&params), "{bit:#x}");
        }
        // 高 32 位：CLONE_CLEAR_SIGHAND、CLONE_INTO_CGROUP、垃圾
        assert_eq!(
            action(thread | 1 << 32),
            violation(&params),
            "CLONE_CLEAR_SIGHAND"
        );
        assert_eq!(
            action(thread | 2 << 32),
            violation(&params),
            "CLONE_INTO_CGROUP"
        );
        assert_eq!(
            action(thread | u64::MAX << 32),
            violation(&params),
            "高位垃圾"
        );
        // 逐位：建线程的标志再加一位，命名空间位与高 32 位拒绝，其余放行。
        for bit in 0..64 {
            let want = if u64::from(CLONE_NS_BITS) & (1 << bit) != 0 || bit >= 32 {
                violation(&params)
            } else {
                ALLOW
            };
            assert_eq!(action(thread | 1 << bit), want, "thread | 1 << {bit}");
        }
    }
}

// REQ: SBX-003
#[test]
fn sbx_003_write_only_to_stdout_and_stderr() {
    for params in all_params() {
        let set = build(&params);
        let n = nr("write");
        let action = |fd: u64| final_action(&set, &SeccompData::new(n, [fd, 0x1000, 16, 0, 0, 0]));
        assert_eq!(action(1), ALLOW);
        assert_eq!(action(2), ALLOW);
        for fd in [
            0u64,
            3,
            4,
            10,
            1023,
            1024,
            u64::MAX,
            u64::MAX - 1,
            0x1_0000_0000,
        ] {
            assert_eq!(action(fd), violation(&params), "fd = {fd:#x}");
        }
        // 高 32 位不看：fd 按 unsigned int 读。
        assert_eq!(action(1 | u64::MAX << 32), ALLOW);
        // 其他写入调用一律不放行，哪怕目标是 fd 1、2。
        for syscall in [
            "writev",
            "pwrite64",
            "pwritev",
            "pwritev2",
            "sendfile",
            "splice",
            "vmsplice",
            "tee",
            "copy_file_range",
            "io_uring_enter",
        ] {
            let n = nr(syscall);
            assert_eq!(
                final_action(&set, &SeccompData::new(n, [1, 2, 3, 4, 5, 6])),
                violation(&params),
                "{syscall}"
            );
        }
    }
}

// REQ: SBX-003
#[test]
fn sbx_003_prctl_only_set_name_and_get_options() {
    // 规范第 4.7.4 节点名要拒绝的设置类选项，外加几个读类但不叫 PR_GET_* 的。
    const DENIED: &[u32] = &[
        1,          // PR_SET_PDEATHSIG
        4,          // PR_SET_DUMPABLE
        22,         // PR_SET_SECCOMP
        0x59616d61, // PR_SET_PTRACER
        35,         // PR_SET_MM
        36,         // PR_SET_CHILD_SUBREAPER
        8,          // PR_SET_KEEPCAPS
        28,         // PR_SET_SECUREBITS
        24,         // PR_CAPBSET_DROP
        38,         // PR_SET_NO_NEW_PRIVS
        47,         // PR_CAP_AMBIENT
        53,         // PR_SET_SPECULATION_CTRL
        23,         // PR_CAPBSET_READ
        62,         // PR_SCHED_CORE
        78,         // PR_FUTEX_HASH
        79,         // PR_RSEQ_SLICE_EXTENSION
        59,         // PR_SET_SYSCALL_USER_DISPATCH
    ];
    for params in all_params() {
        let set = build(&params);
        let n = nr("prctl");
        let action = |option: u32| {
            final_action(
                &set,
                &SeccompData::new(n, [u64::from(option), 0x1000, 0, 0, 0, 0]),
            )
        };
        assert_eq!(action(15), ALLOW, "PR_SET_NAME");
        for option in rules::PR_GET_ALL {
            assert_eq!(action(*option), ALLOW, "PR_GET_* {option}");
        }
        for option in DENIED {
            assert_eq!(action(*option), violation(&params), "prctl({option})");
        }
        // 0 到 255 之间，除 PR_SET_NAME 与 PR_GET_* 之外都拒绝。
        for option in 0..=255u32 {
            let want = if option == 15 || rules::PR_GET_ALL.contains(&option) {
                ALLOW
            } else {
                violation(&params)
            };
            assert_eq!(action(option), want, "prctl({option})");
        }
        // 高 32 位不看；选项读的是 args[0]，别的参数位置上的值不影响。
        assert_eq!(
            final_action(
                &set,
                &SeccompData::new(n, [15 | u64::MAX << 32, 4, 0, 0, 0, 0])
            ),
            ALLOW
        );
        assert_eq!(
            final_action(&set, &SeccompData::new(n, [4, 15, 0, 0, 0, 0])),
            violation(&params)
        );
    }
}

// REQ: SBX-003
#[test]
fn sbx_003_fcntl_only_descriptor_and_flag_commands() {
    // 会把 SIGIO 定向到其他进程、改管道容量、加封印、租约、通知、按 fd 改属性的命令都拒绝。
    const DENIED: &[u32] = &[
        5,
        6,
        7,
        8,
        9,
        10,
        11,
        15,
        16,
        36,
        37,
        38,
        1024,
        1025,
        1026,
        1027,
        1028,
        1029,
        1031,
        1032,
        1033,
        1034,
        1035,
        1036,
        1037,
        1038,
        u32::MAX,
    ];
    for params in all_params() {
        let set = build(&params);
        let n = nr("fcntl");
        let action = |cmd: u32, arg: u64| {
            final_action(
                &set,
                &SeccompData::new(n, [1, u64::from(cmd), arg, 0, 0, 0]),
            )
        };
        for cmd in FCNTL_OK {
            assert_eq!(action(*cmd, 0), ALLOW, "fcntl({cmd})");
            assert_eq!(action(*cmd, u64::MAX), ALLOW, "fcntl({cmd}, …)");
        }
        for cmd in DENIED {
            assert_eq!(action(*cmd, 0), violation(&params), "fcntl({cmd})");
            // F_SETOWN 指向 1 号进程也不行：过滤器里没有自身进程号，而且管道的属主本来是核心。
            assert_eq!(action(*cmd, 1), violation(&params), "fcntl({cmd}, 1)");
        }
        for cmd in 0..=2048u32 {
            let want = if FCNTL_OK.contains(&cmd) {
                ALLOW
            } else {
                violation(&params)
            };
            assert_eq!(action(cmd, 0), want, "fcntl({cmd})");
        }
        // 命令读的是 args[1]；args[0]（fd）与 args[2] 不影响。
        assert_eq!(
            final_action(&set, &SeccompData::new(n, [0, 1, 8, 0, 0, 0])),
            ALLOW
        );
        assert_eq!(
            final_action(&set, &SeccompData::new(n, [8, 1, 0, 0, 0, 0])),
            ALLOW
        );
    }
}

// ---------- 架构检查 ----------

// REQ: SBX-003
#[test]
fn sbx_003_arch_check_rejects_i386_x32_and_unknown_architectures() {
    // i386 的 getpid（20）、socketcall（102）、socket（359）、write（4）；x86_64 的 read（0）、write（1）、clone3（435）。
    let cases: &[(&str, u32, u32)] = &[
        ("i386 getpid", AUDIT_ARCH_I386, 20),
        ("i386 socketcall", AUDIT_ARCH_I386, 102),
        ("i386 socket", AUDIT_ARCH_I386, 359),
        ("i386 write", AUDIT_ARCH_I386, 4),
        ("aarch64 getpid", AUDIT_ARCH_AARCH64, 172),
        ("arch 0", 0, 0),
        ("arch 全一", u32::MAX, 0),
        ("x32 getpid", AUDIT_ARCH_X86_64, X32_SYSCALL_BIT | 39),
        ("x32 read", AUDIT_ARCH_X86_64, X32_SYSCALL_BIT | nr("read")),
        (
            "x32 write",
            AUDIT_ARCH_X86_64,
            X32_SYSCALL_BIT | nr("write"),
        ),
        (
            "x32 clone3",
            AUDIT_ARCH_X86_64,
            X32_SYSCALL_BIT | nr("clone3"),
        ),
        (
            "x32 socket",
            AUDIT_ARCH_X86_64,
            X32_SYSCALL_BIT | nr("socket"),
        ),
        (
            "x32 位加符号位",
            AUDIT_ARCH_X86_64,
            0xC000_0000 | nr("read"),
        ),
    ];
    for params in all_params() {
        let set = build(&params);
        for &(what, arch, n) in cases {
            let mut data = SeccompData::new(n, [0; 6]);
            data.arch = arch;
            let actions = run_stack(&set, &data);
            assert_eq!(
                actions,
                [violation(&params); 3],
                "{what}：params={params:?}"
            );
            assert_eq!(strictest(&actions), violation(&params), "{what}");
        }
        // 对照：同样的调用号在 x86_64 约定下得到各自正常的动作（write 放行，socket 是 EACCES，clone3 是 ENOSYS）。
        let with_fd_1 = SeccompData::new(nr("write"), [1, 0, 0, 0, 0, 0]);
        assert_eq!(run_stack(&set, &with_fd_1), [ALLOW, ALLOW, ALLOW]);
        assert_eq!(
            run_stack(&set, &SeccompData::new(nr("socket"), [0; 6])),
            [ALLOW, EACCES, ALLOW]
        );
        assert_eq!(
            run_stack(&set, &SeccompData::new(nr("clone3"), [0; 6])),
            [ENOSYS, ALLOW, ALLOW]
        );
        // 每个放行的调用在 i386 约定与 x32 调用号下都是违规。
        for syscall in SPEC_MINIMAL.iter().chain(SPEC_SAFE) {
            let mut data = SeccompData::new(nr(syscall), [0; 6]);
            data.arch = AUDIT_ARCH_I386;
            assert_eq!(
                final_action(&set, &data),
                violation(&params),
                "i386 的 {syscall}"
            );
            data.arch = AUDIT_ARCH_X86_64;
            data.nr |= X32_SYSCALL_BIT;
            assert_eq!(
                final_action(&set, &data),
                violation(&params),
                "x32 的 {syscall}"
            );
        }
    }
}

// REQ: SBX-003
#[test]
fn sbx_003_program_starts_with_architecture_check_in_every_layer() {
    for params in all_params() {
        let set = build(&params);
        let violation_value = violation(&params);
        for (layer, program) in set.in_install_order().into_iter().enumerate() {
            let prefix = &program[..rules::ARCH_CHECK_INSNS];
            let expected = [
                insn(bpf::LD_W_ABS, 0, 0, 4),
                insn(bpf::JMP_JEQ_K, 1, 0, AUDIT_ARCH_X86_64),
                insn(bpf::RET_K, 0, 0, violation_value),
                insn(bpf::LD_W_ABS, 0, 0, 0),
                insn(bpf::JMP_JSET_K, 0, 1, X32_SYSCALL_BIT),
                insn(bpf::RET_K, 0, 0, violation_value),
            ];
            assert_eq!(
                prefix.to_vec(),
                expected.to_vec(),
                "{} 层的开头，params={params:?}",
                ["C", "B", "A"][layer]
            );
            // 架构检查之外，C、B 两层不再出现违规动作；A 层只在末尾出现一次。
            let rest = &program[rules::ARCH_CHECK_INSNS..];
            let violations = rest
                .iter()
                .filter(|i| i.code == bpf::RET_K && i.k == violation_value)
                .count();
            assert_eq!(
                violations,
                usize::from(layer == 2),
                "{} 层，params={params:?}",
                ["C", "B", "A"][layer]
            );
        }
    }
}

// ---------- 两种违规动作 ----------

// REQ: SBX-003
#[test]
fn sbx_003_trap_mode_adds_the_sigsys_guard_and_never_kills() {
    for scope in [ReadScope::Landlock, ReadScope::LockOnly] {
        let trap = build(&FilterParams {
            action: ViolationAction::Trap,
            scope,
        });
        let kill = build(&FilterParams {
            action: ViolationAction::KillProcess,
            scope,
        });
        for program in trap.in_install_order() {
            for i in program.iter().filter(|i| i.code == bpf::RET_K) {
                assert_ne!(
                    i.k, KILL_PROCESS,
                    "陷入模式里不得出现“终止进程”：3.10 内核把它当作“只终止线程”"
                );
                assert_ne!(i.k, 0, "任何模式下都不得出现“只终止线程”");
            }
        }
        for program in kill.in_install_order() {
            for i in program.iter().filter(|i| i.code == bpf::RET_K) {
                assert_ne!(i.k, TRAP, "终止进程模式里不得出现陷入");
                assert_ne!(i.k, 0, "任何模式下都不得出现“只终止线程”");
            }
        }
        // SIGSYS 守卫：陷入模式下 rt_sigaction(SIGSYS, …) 是违规，其他信号放行；终止进程模式下都放行。
        let n = nr("rt_sigaction");
        let action = |set: &FilterSet, sig: u64| {
            final_action(set, &SeccompData::new(n, [sig, 0x1000, 0, 8, 0, 0]))
        };
        assert_eq!(action(&trap, 31), TRAP);
        assert_eq!(action(&trap, 31 | 1 << 32), TRAP, "高 32 位不看");
        assert_eq!(action(&kill, 31), ALLOW);
        for sig in [0u64, 1, 2, 11, 12, 15, 30, 32, 64, 65, u64::MAX] {
            assert_eq!(action(&trap, sig), ALLOW, "sig {sig}");
            assert_eq!(action(&kill, sig), ALLOW, "sig {sig}");
        }
        // 守卫只管 rt_sigaction：屏蔽 SIGSYS（rt_sigprocmask）本身放行，内核对陷入的 SIGSYS 强制投递。
        assert_eq!(
            final_action(
                &trap,
                &SeccompData::new(nr("rt_sigprocmask"), [31, 0x1000, 0, 0, 0, 0])
            ),
            ALLOW
        );
    }
}

// REQ: SBX-003
#[test]
fn sbx_003_trap_and_kill_process_differ_only_in_action_and_guard() {
    for scope in [ReadScope::Landlock, ReadScope::LockOnly] {
        let trap = build(&FilterParams {
            action: ViolationAction::Trap,
            scope,
        });
        let kill = build(&FilterParams {
            action: ViolationAction::KillProcess,
            scope,
        });
        // C、B 两层逐条相同，只差违规动作的值。
        for (t, k) in [(&trap.clone3, &kill.clone3), (&trap.deny, &kill.deny)] {
            assert_eq!(t.len(), k.len());
            for (t, k) in t.iter().zip(k) {
                assert_eq!((t.code, t.jt, t.jf), (k.code, k.jt, k.jf));
                assert!(
                    t.k == k.k || (t.k == TRAP && k.k == KILL_PROCESS),
                    "{t:?} 对 {k:?}"
                );
            }
        }
        // A 层多出 SIGSYS 守卫：rt_sigaction 从无条件匹配（2 条）变成条件匹配（5 条）。
        assert_eq!(trap.allow.len(), kill.allow.len() + 3);
        for (set, value) in [(&trap, TRAP), (&kill, KILL_PROCESS)] {
            let count = set
                .allow
                .iter()
                .filter(|i| i.code == bpf::RET_K && i.k == value)
                .count();
            assert_eq!(count, 3, "架构检查两条加末尾一条");
        }
        // 除 rt_sigaction(SIGSYS) 之外，两种模式对每个调用的判定相同。
        let vectors = common_vectors();
        for n in 0..=600u32 {
            if n == nr("rt_sigaction") {
                continue;
            }
            for args in &vectors {
                let t = run_stack(&trap, &SeccompData::new(n, *args));
                let k = run_stack(&kill, &SeccompData::new(n, *args));
                for layer in 0..3 {
                    assert!(
                        t[layer] == k[layer] || (t[layer] == TRAP && k[layer] == KILL_PROCESS),
                        "nr={n} ({}) {} 层：params 不同，args={args:#x?}，{t:#x?} 对 {k:#x?}",
                        name(n),
                        ["C", "B", "A"][layer]
                    );
                }
            }
        }
        for sig in [0u64, 1, 30, 32] {
            let data = SeccompData::new(nr("rt_sigaction"), [sig, 0, 0, 0, 0, 0]);
            assert_eq!(run_stack(&trap, &data), run_stack(&kill, &data));
        }
    }
}

// ---------- 两种范围 ----------

// REQ: SBX-003
#[test]
fn sbx_003_lock_only_scope_denies_every_path_based_call_with_eacces() {
    let l2 = build(&FilterParams {
        action: ViolationAction::KillProcess,
        scope: ReadScope::Landlock,
    });
    let l1 = build(&FilterParams {
        action: ViolationAction::KillProcess,
        scope: ReadScope::LockOnly,
    });
    let action =
        |set: &FilterSet, syscall: &str| final_action(set, &SeccompData::new(nr(syscall), [0; 6]));
    // L2 下只读打开放行（交给 Landlock），L1 下 EACCES。
    for syscall in ["open", "openat"] {
        assert_eq!(action(&l2, syscall), ALLOW);
        assert_eq!(action(&l1, syscall), EACCES);
    }
    for extra in SPEC_B_L1_EXTRA {
        assert_eq!(action(&l1, extra), EACCES, "L1 的 {extra}");
        assert_eq!(action(&l2, extra), KILL_PROCESS, "L2 的 {extra}");
    }
    // 写类的按路径调用在两种范围下都是违规，不进 B 层。
    for syscall in [
        "mkdir",
        "unlink",
        "rename",
        "chmod",
        "setxattr",
        "truncate",
        "execve",
        "execveat",
        "mount",
        "chroot",
        "swapon",
        "ustat",
        "getxattrat",
    ] {
        assert_eq!(action(&l1, syscall), KILL_PROCESS, "L1 的 {syscall}");
        assert_eq!(action(&l2, syscall), KILL_PROCESS, "L2 的 {syscall}");
    }
    // L1 的 B 层比 L2 的长；A 层也长（多放行那几个调用）。
    assert!(l1.deny.len() > l2.deny.len());
    assert!(l1.allow.len() > l2.allow.len());
    // 两层 B 的差别只在 open、openat 与那几个额外的调用上。
    for n in 0..=600u32 {
        let a = run_stack(&l1, &SeccompData::new(n, [0; 6]))[1];
        let b = run_stack(&l2, &SeccompData::new(n, [0; 6]))[1];
        let differs = a != b;
        let expected = n == nr("open")
            || n == nr("openat")
            || SPEC_B_L1_EXTRA.iter().any(|name| nr(name) == n);
        assert_eq!(differs, expected, "nr={n} ({}) 的 B 层", name(n));
    }
}

// ---------- 程序本身 ----------

// REQ: SBX-003
#[test]
fn sbx_003_programs_are_valid_bpf() {
    for params in all_params() {
        let set = build(&params);
        for (layer, program) in set.in_install_order().into_iter().enumerate() {
            let what = format!("{} 层，params={params:?}", ["C", "B", "A"][layer]);
            assert!(bpf::validate(program).is_ok(), "{what}：校验");
            assert!(program.len() <= 4096, "{what}：指令数 {}", program.len());
            // 最后一条是返回指令，返回本层的缺省动作。
            let last = program.last().expect("非空");
            assert_eq!(last.code, bpf::RET_K, "{what}");
            let default = [ALLOW, ALLOW, violation(&params)][layer];
            assert_eq!(last.k, default, "{what}");
            // 每条跳转的目标都在程序里、在后面（没有回跳），非跳转指令的 jt、jf 为 0。
            for (index, i) in program.iter().enumerate() {
                match i.code {
                    bpf::JMP_JEQ_K | bpf::JMP_JSET_K => {
                        for offset in [i.jt, i.jf] {
                            let target = index + 1 + usize::from(offset);
                            assert!(target < program.len(), "{what}：第 {index} 条跳到 {target}");
                        }
                    }
                    bpf::RET_K | bpf::LD_W_ABS => {
                        assert_eq!((i.jt, i.jf), (0, 0), "{what}：第 {index} 条");
                    }
                    other => panic!("{what}：不认识的指令 {other:#x}"),
                }
            }
            // 缺省动作只在末尾返回；A 层另有架构检查的两条违规动作。
            let defaults = program[..program.len() - 1]
                .iter()
                .filter(|i| i.code == bpf::RET_K && i.k == default)
                .count();
            assert_eq!(defaults, if layer == 2 { 2 } else { 0 }, "{what}");
        }
    }
}

// REQ: SBX-003
#[test]
fn sbx_003_invalid_programs_are_rejected_by_validate() {
    let ret = |k| insn(bpf::RET_K, 0, 0, k);
    let ld = |k| insn(bpf::LD_W_ABS, 0, 0, k);
    let jeq = |k, jt, jf| insn(bpf::JMP_JEQ_K, jt, jf, k);
    let invalid = |program: &[SockFilter], what: &str| {
        assert_eq!(bpf::validate(program), Err(RulesError::TooLong), "{what}");
    };
    invalid(&[], "空程序");
    invalid(&[ld(0)], "不以返回指令结尾");
    invalid(&[ld(0), jeq(0, 0, 5), ret(ALLOW)], "跳过末尾");
    invalid(&[ld(0), jeq(0, 2, 0), ret(ALLOW), ret(TRAP)], "跳过末尾");
    invalid(&[ld(64), ret(ALLOW)], "读取越过 seccomp_data");
    invalid(&[ld(61), ret(ALLOW)], "读取越过 seccomp_data");
    invalid(
        &[ld(0), jeq(0, 0, 1), ret(TRAP), ret(TRAP), ret(ALLOW)],
        "返回后面紧跟着另一条返回，后者不可达",
    );
}

// REQ: SBX-003
#[test]
fn sbx_003_validate_accepts_edge_cases() {
    let program = [insn(bpf::LD_W_ABS, 0, 0, 60), insn(bpf::RET_K, 0, 0, ALLOW)];
    assert_eq!(bpf::validate(&program), Ok(()));
    // 跳到最后一条是允许的；落到的下一条与跳转目标重合也允许。
    let program = [
        insn(bpf::LD_W_ABS, 0, 0, 4),
        insn(bpf::JMP_JEQ_K, 1, 1, AUDIT_ARCH_X86_64),
        insn(bpf::RET_K, 0, 0, TRAP),
        insn(bpf::RET_K, 0, 0, ALLOW),
    ];
    assert_eq!(bpf::validate(&program), Ok(()));
    let program = [
        insn(bpf::LD_W_ABS, 0, 0, 0),
        insn(bpf::JMP_JEQ_K, 1, 0, 1),
        insn(bpf::RET_K, 0, 0, TRAP),
        insn(bpf::RET_K, 0, 0, ALLOW),
    ];
    assert_eq!(bpf::validate(&program), Ok(()));
    // 带数据的动作值不影响校验。
    let program = [ret_eacces()];
    assert_eq!(bpf::validate(&program), Ok(()));
}

fn ret_eacces() -> SockFilter {
    insn(bpf::RET_K, 0, 0, EACCES)
}

// REQ: SBX-003
#[test]
fn sbx_003_interpreter_follows_kernel_semantics() {
    let program = [
        insn(bpf::LD_W_ABS, 0, 0, 0),
        insn(bpf::JMP_JEQ_K, 2, 0, 0x1122_3344),
        insn(bpf::LD_W_ABS, 0, 0, 20),
        insn(bpf::JMP_JSET_K, 1, 0, 0x8000_0000),
        insn(bpf::RET_K, 0, 0, TRAP),
        insn(bpf::RET_K, 0, 0, KILL_PROCESS),
    ];
    // 号相等：直接陷入。
    let data = SeccompData::new(0x1122_3344, [u64::MAX; 6]).bytes();
    assert_eq!(interp::run(&program, &data), TRAP);
    // 号不等且 args[0] 的高 32 位（偏移 20）最高位为 1：终止进程。
    let data = SeccompData::new(1, [0xAAAA_BBBB_CCCC_DDDD; 6]).bytes();
    assert_eq!(interp::run(&program, &data), KILL_PROCESS);
    // 号不等且 args[0] 高位为 0：陷入。
    let data = SeccompData::new(1, [0; 6]).bytes();
    assert_eq!(interp::run(&program, &data), TRAP);
    // 内核让程序返回 0 的几种情形，解释器如实报告。
    let data = SeccompData::new(1, [0; 6]).bytes();
    assert_eq!(
        interp::run_checked(&[insn(bpf::LD_W_ABS, 0, 0, 64)], &data),
        Err(interp::Abort::OutOfBoundsLoad)
    );
    assert_eq!(
        interp::run_checked(&[insn(bpf::LD_W_ABS, 0, 0, 0)], &data),
        Err(interp::Abort::FellOffTheEnd)
    );
    assert_eq!(
        interp::run_checked(&[], &data),
        Err(interp::Abort::FellOffTheEnd)
    );
    let div_by_zero = insn(0x34, 0, 0, 0); // BPF_ALU | BPF_DIV | BPF_K，k = 0
    assert_eq!(
        interp::run_checked(
            &[insn(bpf::LD_W_ABS, 0, 0, 0), div_by_zero, ret_eacces()],
            &data
        ),
        Err(interp::Abort::DivisionByZero)
    );
    assert_eq!(
        interp::run_checked(&[insn(0x17, 0, 0, 0)], &data),
        Err(interp::Abort::UnknownInstruction)
    );
    // 数据布局：nr、arch、指令指针、六个参数各就各位。
    let bytes = SeccompData::new(0xDEAD_BEEF, [1, 2, 3, 4, 5, 6]).bytes();
    assert_eq!(&bytes[0..4], &0xDEAD_BEEFu32.to_le_bytes());
    assert_eq!(&bytes[4..8], &AUDIT_ARCH_X86_64.to_le_bytes());
    assert_eq!(&bytes[16..24], &1u64.to_le_bytes());
    assert_eq!(&bytes[56..64], &6u64.to_le_bytes());
}

// ---------- Landlock ----------

// REQ: SBX-003
#[test]
fn sbx_003_landlock_rules_per_abi() {
    const FS_V1: u64 = (1 << 13) - 1;
    const FS_V2: u64 = FS_V1 | 1 << 13;
    const FS_V3: u64 = FS_V2 | 1 << 14;
    const FS_V5: u64 = FS_V3 | 1 << 15;
    const FS_V9: u64 = FS_V5 | 1 << 16;
    const NET_TCP: u64 = 0b11;
    const NET_V10: u64 = 0b1111;
    const SCOPE: u64 = 0b11;
    let expected: &[(u8, u64, u64, u64, u32)] = &[
        (1, FS_V1, 0, 0, 0),
        (2, FS_V2, 0, 0, 0),
        (3, FS_V3, 0, 0, 0),
        (4, FS_V3, NET_TCP, 0, 0),
        (5, FS_V5, NET_TCP, 0, 0),
        (6, FS_V5, NET_TCP, SCOPE, 0),
        (7, FS_V5, NET_TCP, SCOPE, 0),
        (8, FS_V5, NET_TCP, SCOPE, 8),
        (9, FS_V9, NET_TCP, SCOPE, 8),
        (10, FS_V9, NET_V10, SCOPE, 8),
    ];
    let runtime = Path::new("/opt/clairmap/runtime");
    let devices = [Path::new("/dev/null"), Path::new("/dev/urandom")];
    let read_only = super::LANDLOCK_ACCESS_FS_READ_FILE
        | super::LANDLOCK_ACCESS_FS_READ_DIR
        | super::LANDLOCK_ACCESS_FS_EXECUTE;
    for &(abi, fs, net, scoped, flags) in expected {
        let rules = landlock_rules(abi, runtime, &devices).expect("ABI 1 以上都生成");
        assert_eq!(rules.abi, abi);
        assert_eq!(rules.handled_fs, fs, "ABI {abi}");
        assert_eq!(rules.handled_net, net, "ABI {abi}");
        assert_eq!(rules.scoped, scoped, "ABI {abi}");
        assert_eq!(rules.restrict_flags, flags, "ABI {abi}");
        assert_eq!(
            rules.paths,
            vec![
                PathRule {
                    path: runtime.to_path_buf(),
                    access: read_only,
                },
                PathRule {
                    path: PathBuf::from("/dev/null"),
                    access: super::LANDLOCK_ACCESS_FS_READ_FILE,
                },
                PathRule {
                    path: PathBuf::from("/dev/urandom"),
                    access: super::LANDLOCK_ACCESS_FS_READ_FILE,
                },
            ],
            "ABI {abi}"
        );
        // 规则里只授读文件、读目录、执行，没有任何写类权限。
        for rule in &rules.paths {
            assert_eq!(
                rule.access & !read_only,
                0,
                "{} 授了写类权限",
                rule.path.display()
            );
        }
    }
    // 空的设备文件清单也可以；路径原样写入（相对路径不在这里判断）。
    let rules = landlock_rules(4, Path::new("runtime"), &[]).expect("ABI 4");
    assert_eq!(rules.paths.len(), 1);
    assert_eq!(rules.paths[0].path, PathBuf::from("runtime"));
    // 0 是没有 Landlock：不支持。高于已知最高版本按最高版本生成，abi 字段是实际用的版本。
    assert_eq!(
        landlock_rules(0, runtime, &devices),
        Err(RulesError::Unsupported)
    );
    for abi in [11u8, 12, 100, 255] {
        let rules = landlock_rules(abi, runtime, &[]).expect("按最高已知版本");
        assert_eq!(rules.abi, super::MAX_KNOWN_LANDLOCK_ABI);
        assert_eq!(rules.handled_fs, FS_V9);
        assert_eq!(rules.handled_net, NET_V10);
        assert_eq!(rules.restrict_flags, 8);
    }
}

// REQ: SBX-003
#[test]
fn sbx_003_landlock_bits_match_the_kernel_uapi_values() {
    assert_eq!(super::LANDLOCK_ACCESS_FS_EXECUTE, 1 << 0);
    assert_eq!(super::LANDLOCK_ACCESS_FS_MAKE_SYM, 1 << 12);
    assert_eq!(super::LANDLOCK_ACCESS_FS_IOCTL_DEV, 1 << 15);
    assert_eq!(super::LANDLOCK_ACCESS_FS_RESOLVE_UNIX, 1 << 16);
    assert_eq!(super::LANDLOCK_ACCESS_NET_CONNECT_SEND_UDP, 1 << 3);
    assert_eq!(super::LANDLOCK_SCOPE_SIGNAL, 1 << 1);
    assert_eq!(super::LANDLOCK_RESTRICT_SELF_TSYNC, 1 << 3);
    assert_eq!(super::MAX_KNOWN_LANDLOCK_ABI, 10);
}

/// `landlock` crate 只在 Linux 上是依赖：逐个 ABI 核对位值与 crate 的 `from_all` 一致（L1 按 crate 的类型施加）。
#[cfg(target_os = "linux")]
#[test]
fn sbx_003_landlock_bits_match_the_landlock_crate() {
    use landlock::{ABI, Access, AccessFs, AccessNet, Scope};
    for abi in 1..=super::MAX_KNOWN_LANDLOCK_ABI {
        let abi_value = ABI::from(i32::from(abi));
        let rules = landlock_rules(abi, Path::new("/runtime"), &[]).expect("生成");
        assert_eq!(
            rules.handled_fs,
            AccessFs::from_all(abi_value).bits(),
            "ABI {abi}"
        );
        assert_eq!(
            rules.handled_net,
            AccessNet::from_all(abi_value).bits(),
            "ABI {abi}"
        );
        assert_eq!(rules.scoped, Scope::from_all(abi_value).bits(), "ABI {abi}");
    }
    // 路径规则里用的三项在 crate 里也是这几个值。
    assert_eq!(
        AccessFs::ReadFile as u64,
        super::LANDLOCK_ACCESS_FS_READ_FILE
    );
    assert_eq!(AccessFs::ReadDir as u64, super::LANDLOCK_ACCESS_FS_READ_DIR);
    assert_eq!(AccessFs::Execute as u64, super::LANDLOCK_ACCESS_FS_EXECUTE);
}

/// 规则表里的 uapi 常量与 `libc` 的一致（Linux）：`prctl` 放行的 `PR_GET_*` 每一个都是 libc 认识的 `PR_GET_*`
/// （libc 0.2.191 还没收录的 74、80 按内核 7.0 的头文件单列），打开标志、`clone` 位、`fcntl` 命令、错误码同理。
#[cfg(target_os = "linux")]
#[test]
fn sbx_003_rule_constants_match_libc() {
    // libc 0.2.191 的 x86_64 部分没有的：别的架构的查询号与内核 7.0 新加的，按 `linux/prctl.h` 的值。
    let header_only = [
        51u32,       // PR_SVE_GET_VL
        52,          // PR_GET_SPECULATION_CTRL（libc 只在 gnu 目标上有）
        56,          // PR_GET_TAGGED_ADDR_CTRL
        58,          // PR_GET_IO_FLUSHER
        61,          // PR_PAC_GET_ENABLED_KEYS
        68,          // PR_GET_MEMORY_MERGE
        70,          // PR_RISCV_V_GET_CONTROL
        72,          // PR_PPC_GET_DEXCR
        74,          // PR_GET_SHADOW_STACK_STATUS
        80,          // PR_GET_CFI
        0x4155_5856, // PR_GET_AUXV
    ];
    let known = libc_pr_get_all();
    for option in rules::PR_GET_ALL {
        assert!(
            known.contains(option) || header_only.contains(option),
            "PR_GET_* {option} 不是 PR_GET_* 的值"
        );
    }
    // 反过来，libc 认识的 PR_GET_* 都在放行清单里（规范：PR_GET_* 全放行）。
    for option in known {
        assert!(
            rules::PR_GET_ALL.contains(&option),
            "libc 的 PR_GET_* {option} 没有放行"
        );
    }
    assert_eq!(rules::PR_SET_NAME, libc::PR_SET_NAME as u32);
    assert_eq!(rules::SIGSYS, libc::SIGSYS as u32);
    assert_eq!(rules::EACCES, libc::EACCES as u32);
    assert_eq!(rules::ENOSYS, libc::ENOSYS as u32);
    let o_tmpfile = libc::O_TMPFILE as u32 & !(libc::O_DIRECTORY as u32);
    assert_eq!(o_tmpfile, 0o2000_0000);
    assert_eq!(
        rules::WRITE_FLAGS,
        libc::O_WRONLY as u32
            | libc::O_RDWR as u32
            | libc::O_CREAT as u32
            | libc::O_TRUNC as u32
            | libc::O_APPEND as u32
            | o_tmpfile
    );
    assert_eq!(rules::CLONE_THREAD, libc::CLONE_THREAD as u32);
    assert_eq!(
        rules::CLONE_NS_BITS,
        libc::CLONE_NEWTIME as u32
            | libc::CLONE_NEWNS as u32
            | libc::CLONE_NEWCGROUP as u32
            | libc::CLONE_NEWUTS as u32
            | libc::CLONE_NEWIPC as u32
            | libc::CLONE_NEWUSER as u32
            | libc::CLONE_NEWPID as u32
            | libc::CLONE_NEWNET as u32
    );
    // 命名空间位之外没有任何一位被当成命名空间位：CLONE_INTO_CGROUP 在高 32 位，由高 32 位为零挡住。
    assert_eq!(rules::CLONE_NS_BITS & libc::CLONE_THREAD as u32, 0);
    let cmds: &[u32] = &[
        libc::F_DUPFD as u32,
        libc::F_GETFD as u32,
        libc::F_SETFD as u32,
        libc::F_GETFL as u32,
        libc::F_SETFL as u32,
        libc::F_DUPFD_CLOEXEC as u32,
    ];
    assert_eq!(rules::FCNTL_CMDS, cmds);
}

/// libc 认识的 `PR_GET_*`（x86_64 Linux 的 `libc` 0.2.191），用来核对 [`rules::PR_GET_ALL`] 没有拼错；
/// libc 还没收录的与别的架构的查询号在测试里按内核头文件的值单列。
#[cfg(target_os = "linux")]
fn libc_pr_get_all() -> Vec<u32> {
    [
        libc::PR_GET_PDEATHSIG,
        libc::PR_GET_DUMPABLE,
        libc::PR_GET_UNALIGN,
        libc::PR_GET_KEEPCAPS,
        libc::PR_GET_FPEMU,
        libc::PR_GET_FPEXC,
        libc::PR_GET_TIMING,
        libc::PR_GET_NAME,
        libc::PR_GET_ENDIAN,
        libc::PR_GET_SECCOMP,
        libc::PR_GET_TSC,
        libc::PR_GET_SECUREBITS,
        libc::PR_GET_TIMERSLACK,
        libc::PR_GET_CHILD_SUBREAPER,
        libc::PR_GET_NO_NEW_PRIVS,
        libc::PR_GET_TID_ADDRESS,
        libc::PR_GET_THP_DISABLE,
        libc::PR_GET_FP_MODE,
        libc::PR_GET_MDWE,
    ]
    .iter()
    .map(|&option| option as u32)
    .collect()
}

/// `libc` 只在 Unix 上是依赖：调用号表与 `libc::SYS_*` 逐项核对（名字按 `SYS_<name>` 对应，libc 0.2.191 收录的 360 个）。
#[cfg(target_os = "linux")]
#[test]
fn sbx_003_syscall_numbers_match_libc() {
    let cases: &[(&str, i64)] = &[
        ("_sysctl", libc::SYS__sysctl),
        ("accept", libc::SYS_accept),
        ("accept4", libc::SYS_accept4),
        ("access", libc::SYS_access),
        ("acct", libc::SYS_acct),
        ("add_key", libc::SYS_add_key),
        ("adjtimex", libc::SYS_adjtimex),
        ("afs_syscall", libc::SYS_afs_syscall),
        ("alarm", libc::SYS_alarm),
        ("arch_prctl", libc::SYS_arch_prctl),
        ("bind", libc::SYS_bind),
        ("bpf", libc::SYS_bpf),
        ("brk", libc::SYS_brk),
        ("capget", libc::SYS_capget),
        ("capset", libc::SYS_capset),
        ("chdir", libc::SYS_chdir),
        ("chmod", libc::SYS_chmod),
        ("chown", libc::SYS_chown),
        ("chroot", libc::SYS_chroot),
        ("clock_adjtime", libc::SYS_clock_adjtime),
        ("clock_getres", libc::SYS_clock_getres),
        ("clock_gettime", libc::SYS_clock_gettime),
        ("clock_nanosleep", libc::SYS_clock_nanosleep),
        ("clock_settime", libc::SYS_clock_settime),
        ("clone", libc::SYS_clone),
        ("clone3", libc::SYS_clone3),
        ("close", libc::SYS_close),
        ("close_range", libc::SYS_close_range),
        ("connect", libc::SYS_connect),
        ("copy_file_range", libc::SYS_copy_file_range),
        ("creat", libc::SYS_creat),
        ("delete_module", libc::SYS_delete_module),
        ("dup", libc::SYS_dup),
        ("dup2", libc::SYS_dup2),
        ("dup3", libc::SYS_dup3),
        ("epoll_create", libc::SYS_epoll_create),
        ("epoll_create1", libc::SYS_epoll_create1),
        ("epoll_ctl", libc::SYS_epoll_ctl),
        ("epoll_ctl_old", libc::SYS_epoll_ctl_old),
        ("epoll_pwait", libc::SYS_epoll_pwait),
        ("epoll_pwait2", libc::SYS_epoll_pwait2),
        ("epoll_wait", libc::SYS_epoll_wait),
        ("epoll_wait_old", libc::SYS_epoll_wait_old),
        ("eventfd", libc::SYS_eventfd),
        ("eventfd2", libc::SYS_eventfd2),
        ("execve", libc::SYS_execve),
        ("execveat", libc::SYS_execveat),
        ("exit", libc::SYS_exit),
        ("exit_group", libc::SYS_exit_group),
        ("faccessat", libc::SYS_faccessat),
        ("faccessat2", libc::SYS_faccessat2),
        ("fadvise64", libc::SYS_fadvise64),
        ("fallocate", libc::SYS_fallocate),
        ("fanotify_init", libc::SYS_fanotify_init),
        ("fanotify_mark", libc::SYS_fanotify_mark),
        ("fchdir", libc::SYS_fchdir),
        ("fchmod", libc::SYS_fchmod),
        ("fchmodat", libc::SYS_fchmodat),
        ("fchmodat2", libc::SYS_fchmodat2),
        ("fchown", libc::SYS_fchown),
        ("fchownat", libc::SYS_fchownat),
        ("fcntl", libc::SYS_fcntl),
        ("fdatasync", libc::SYS_fdatasync),
        ("fgetxattr", libc::SYS_fgetxattr),
        ("finit_module", libc::SYS_finit_module),
        ("flistxattr", libc::SYS_flistxattr),
        ("flock", libc::SYS_flock),
        ("fork", libc::SYS_fork),
        ("fremovexattr", libc::SYS_fremovexattr),
        ("fsconfig", libc::SYS_fsconfig),
        ("fsetxattr", libc::SYS_fsetxattr),
        ("fsmount", libc::SYS_fsmount),
        ("fsopen", libc::SYS_fsopen),
        ("fspick", libc::SYS_fspick),
        ("fstat", libc::SYS_fstat),
        ("fstatfs", libc::SYS_fstatfs),
        ("fsync", libc::SYS_fsync),
        ("ftruncate", libc::SYS_ftruncate),
        ("futex", libc::SYS_futex),
        ("futex_waitv", libc::SYS_futex_waitv),
        ("futimesat", libc::SYS_futimesat),
        ("get_mempolicy", libc::SYS_get_mempolicy),
        ("get_robust_list", libc::SYS_get_robust_list),
        ("get_thread_area", libc::SYS_get_thread_area),
        ("getcpu", libc::SYS_getcpu),
        ("getcwd", libc::SYS_getcwd),
        ("getdents", libc::SYS_getdents),
        ("getdents64", libc::SYS_getdents64),
        ("getegid", libc::SYS_getegid),
        ("geteuid", libc::SYS_geteuid),
        ("getgid", libc::SYS_getgid),
        ("getgroups", libc::SYS_getgroups),
        ("getitimer", libc::SYS_getitimer),
        ("getpeername", libc::SYS_getpeername),
        ("getpgid", libc::SYS_getpgid),
        ("getpgrp", libc::SYS_getpgrp),
        ("getpid", libc::SYS_getpid),
        ("getpmsg", libc::SYS_getpmsg),
        ("getppid", libc::SYS_getppid),
        ("getpriority", libc::SYS_getpriority),
        ("getrandom", libc::SYS_getrandom),
        ("getresgid", libc::SYS_getresgid),
        ("getresuid", libc::SYS_getresuid),
        ("getrlimit", libc::SYS_getrlimit),
        ("getrusage", libc::SYS_getrusage),
        ("getsid", libc::SYS_getsid),
        ("getsockname", libc::SYS_getsockname),
        ("getsockopt", libc::SYS_getsockopt),
        ("gettid", libc::SYS_gettid),
        ("gettimeofday", libc::SYS_gettimeofday),
        ("getuid", libc::SYS_getuid),
        ("getxattr", libc::SYS_getxattr),
        ("init_module", libc::SYS_init_module),
        ("inotify_add_watch", libc::SYS_inotify_add_watch),
        ("inotify_init", libc::SYS_inotify_init),
        ("inotify_init1", libc::SYS_inotify_init1),
        ("inotify_rm_watch", libc::SYS_inotify_rm_watch),
        ("io_cancel", libc::SYS_io_cancel),
        ("io_destroy", libc::SYS_io_destroy),
        ("io_getevents", libc::SYS_io_getevents),
        ("io_setup", libc::SYS_io_setup),
        ("io_submit", libc::SYS_io_submit),
        ("io_uring_enter", libc::SYS_io_uring_enter),
        ("io_uring_register", libc::SYS_io_uring_register),
        ("io_uring_setup", libc::SYS_io_uring_setup),
        ("ioctl", libc::SYS_ioctl),
        ("ioperm", libc::SYS_ioperm),
        ("iopl", libc::SYS_iopl),
        ("ioprio_get", libc::SYS_ioprio_get),
        ("ioprio_set", libc::SYS_ioprio_set),
        ("kcmp", libc::SYS_kcmp),
        ("kexec_file_load", libc::SYS_kexec_file_load),
        ("kexec_load", libc::SYS_kexec_load),
        ("keyctl", libc::SYS_keyctl),
        ("kill", libc::SYS_kill),
        ("landlock_add_rule", libc::SYS_landlock_add_rule),
        ("landlock_create_ruleset", libc::SYS_landlock_create_ruleset),
        ("landlock_restrict_self", libc::SYS_landlock_restrict_self),
        ("lchown", libc::SYS_lchown),
        ("lgetxattr", libc::SYS_lgetxattr),
        ("link", libc::SYS_link),
        ("linkat", libc::SYS_linkat),
        ("listen", libc::SYS_listen),
        ("listxattr", libc::SYS_listxattr),
        ("llistxattr", libc::SYS_llistxattr),
        ("lookup_dcookie", libc::SYS_lookup_dcookie),
        ("lremovexattr", libc::SYS_lremovexattr),
        ("lseek", libc::SYS_lseek),
        ("lsetxattr", libc::SYS_lsetxattr),
        ("lstat", libc::SYS_lstat),
        ("madvise", libc::SYS_madvise),
        ("mbind", libc::SYS_mbind),
        ("membarrier", libc::SYS_membarrier),
        ("memfd_create", libc::SYS_memfd_create),
        ("memfd_secret", libc::SYS_memfd_secret),
        ("migrate_pages", libc::SYS_migrate_pages),
        ("mincore", libc::SYS_mincore),
        ("mkdir", libc::SYS_mkdir),
        ("mkdirat", libc::SYS_mkdirat),
        ("mknod", libc::SYS_mknod),
        ("mknodat", libc::SYS_mknodat),
        ("mlock", libc::SYS_mlock),
        ("mlock2", libc::SYS_mlock2),
        ("mlockall", libc::SYS_mlockall),
        ("mmap", libc::SYS_mmap),
        ("modify_ldt", libc::SYS_modify_ldt),
        ("mount", libc::SYS_mount),
        ("mount_setattr", libc::SYS_mount_setattr),
        ("move_mount", libc::SYS_move_mount),
        ("move_pages", libc::SYS_move_pages),
        ("mprotect", libc::SYS_mprotect),
        ("mq_getsetattr", libc::SYS_mq_getsetattr),
        ("mq_notify", libc::SYS_mq_notify),
        ("mq_open", libc::SYS_mq_open),
        ("mq_timedreceive", libc::SYS_mq_timedreceive),
        ("mq_timedsend", libc::SYS_mq_timedsend),
        ("mq_unlink", libc::SYS_mq_unlink),
        ("mremap", libc::SYS_mremap),
        ("mseal", libc::SYS_mseal),
        ("msgctl", libc::SYS_msgctl),
        ("msgget", libc::SYS_msgget),
        ("msgrcv", libc::SYS_msgrcv),
        ("msgsnd", libc::SYS_msgsnd),
        ("msync", libc::SYS_msync),
        ("munlock", libc::SYS_munlock),
        ("munlockall", libc::SYS_munlockall),
        ("munmap", libc::SYS_munmap),
        ("name_to_handle_at", libc::SYS_name_to_handle_at),
        ("nanosleep", libc::SYS_nanosleep),
        ("newfstatat", libc::SYS_newfstatat),
        ("nfsservctl", libc::SYS_nfsservctl),
        ("open", libc::SYS_open),
        ("open_by_handle_at", libc::SYS_open_by_handle_at),
        ("open_tree", libc::SYS_open_tree),
        ("openat", libc::SYS_openat),
        ("openat2", libc::SYS_openat2),
        ("pause", libc::SYS_pause),
        ("perf_event_open", libc::SYS_perf_event_open),
        ("personality", libc::SYS_personality),
        ("pidfd_getfd", libc::SYS_pidfd_getfd),
        ("pidfd_open", libc::SYS_pidfd_open),
        ("pidfd_send_signal", libc::SYS_pidfd_send_signal),
        ("pipe", libc::SYS_pipe),
        ("pipe2", libc::SYS_pipe2),
        ("pivot_root", libc::SYS_pivot_root),
        ("pkey_alloc", libc::SYS_pkey_alloc),
        ("pkey_free", libc::SYS_pkey_free),
        ("pkey_mprotect", libc::SYS_pkey_mprotect),
        ("poll", libc::SYS_poll),
        ("ppoll", libc::SYS_ppoll),
        ("prctl", libc::SYS_prctl),
        ("pread64", libc::SYS_pread64),
        ("preadv", libc::SYS_preadv),
        ("preadv2", libc::SYS_preadv2),
        ("prlimit64", libc::SYS_prlimit64),
        ("process_madvise", libc::SYS_process_madvise),
        ("process_mrelease", libc::SYS_process_mrelease),
        ("process_vm_readv", libc::SYS_process_vm_readv),
        ("process_vm_writev", libc::SYS_process_vm_writev),
        ("pselect6", libc::SYS_pselect6),
        ("ptrace", libc::SYS_ptrace),
        ("putpmsg", libc::SYS_putpmsg),
        ("pwrite64", libc::SYS_pwrite64),
        ("pwritev", libc::SYS_pwritev),
        ("pwritev2", libc::SYS_pwritev2),
        ("quotactl", libc::SYS_quotactl),
        ("quotactl_fd", libc::SYS_quotactl_fd),
        ("read", libc::SYS_read),
        ("readahead", libc::SYS_readahead),
        ("readlink", libc::SYS_readlink),
        ("readlinkat", libc::SYS_readlinkat),
        ("readv", libc::SYS_readv),
        ("reboot", libc::SYS_reboot),
        ("recvfrom", libc::SYS_recvfrom),
        ("recvmmsg", libc::SYS_recvmmsg),
        ("recvmsg", libc::SYS_recvmsg),
        ("remap_file_pages", libc::SYS_remap_file_pages),
        ("removexattr", libc::SYS_removexattr),
        ("rename", libc::SYS_rename),
        ("renameat", libc::SYS_renameat),
        ("renameat2", libc::SYS_renameat2),
        ("request_key", libc::SYS_request_key),
        ("restart_syscall", libc::SYS_restart_syscall),
        ("rmdir", libc::SYS_rmdir),
        ("rseq", libc::SYS_rseq),
        ("rt_sigaction", libc::SYS_rt_sigaction),
        ("rt_sigpending", libc::SYS_rt_sigpending),
        ("rt_sigprocmask", libc::SYS_rt_sigprocmask),
        ("rt_sigqueueinfo", libc::SYS_rt_sigqueueinfo),
        ("rt_sigreturn", libc::SYS_rt_sigreturn),
        ("rt_sigsuspend", libc::SYS_rt_sigsuspend),
        ("rt_sigtimedwait", libc::SYS_rt_sigtimedwait),
        ("rt_tgsigqueueinfo", libc::SYS_rt_tgsigqueueinfo),
        ("sched_get_priority_max", libc::SYS_sched_get_priority_max),
        ("sched_get_priority_min", libc::SYS_sched_get_priority_min),
        ("sched_getaffinity", libc::SYS_sched_getaffinity),
        ("sched_getattr", libc::SYS_sched_getattr),
        ("sched_getparam", libc::SYS_sched_getparam),
        ("sched_getscheduler", libc::SYS_sched_getscheduler),
        ("sched_rr_get_interval", libc::SYS_sched_rr_get_interval),
        ("sched_setaffinity", libc::SYS_sched_setaffinity),
        ("sched_setattr", libc::SYS_sched_setattr),
        ("sched_setparam", libc::SYS_sched_setparam),
        ("sched_setscheduler", libc::SYS_sched_setscheduler),
        ("sched_yield", libc::SYS_sched_yield),
        ("seccomp", libc::SYS_seccomp),
        ("security", libc::SYS_security),
        ("select", libc::SYS_select),
        ("semctl", libc::SYS_semctl),
        ("semget", libc::SYS_semget),
        ("semop", libc::SYS_semop),
        ("semtimedop", libc::SYS_semtimedop),
        ("sendfile", libc::SYS_sendfile),
        ("sendmmsg", libc::SYS_sendmmsg),
        ("sendmsg", libc::SYS_sendmsg),
        ("sendto", libc::SYS_sendto),
        ("set_mempolicy", libc::SYS_set_mempolicy),
        ("set_mempolicy_home_node", libc::SYS_set_mempolicy_home_node),
        ("set_robust_list", libc::SYS_set_robust_list),
        ("set_thread_area", libc::SYS_set_thread_area),
        ("set_tid_address", libc::SYS_set_tid_address),
        ("setdomainname", libc::SYS_setdomainname),
        ("setfsgid", libc::SYS_setfsgid),
        ("setfsuid", libc::SYS_setfsuid),
        ("setgid", libc::SYS_setgid),
        ("setgroups", libc::SYS_setgroups),
        ("sethostname", libc::SYS_sethostname),
        ("setitimer", libc::SYS_setitimer),
        ("setns", libc::SYS_setns),
        ("setpgid", libc::SYS_setpgid),
        ("setpriority", libc::SYS_setpriority),
        ("setregid", libc::SYS_setregid),
        ("setresgid", libc::SYS_setresgid),
        ("setresuid", libc::SYS_setresuid),
        ("setreuid", libc::SYS_setreuid),
        ("setrlimit", libc::SYS_setrlimit),
        ("setsid", libc::SYS_setsid),
        ("setsockopt", libc::SYS_setsockopt),
        ("settimeofday", libc::SYS_settimeofday),
        ("setuid", libc::SYS_setuid),
        ("setxattr", libc::SYS_setxattr),
        ("shmat", libc::SYS_shmat),
        ("shmctl", libc::SYS_shmctl),
        ("shmdt", libc::SYS_shmdt),
        ("shmget", libc::SYS_shmget),
        ("shutdown", libc::SYS_shutdown),
        ("sigaltstack", libc::SYS_sigaltstack),
        ("signalfd", libc::SYS_signalfd),
        ("signalfd4", libc::SYS_signalfd4),
        ("socket", libc::SYS_socket),
        ("socketpair", libc::SYS_socketpair),
        ("splice", libc::SYS_splice),
        ("stat", libc::SYS_stat),
        ("statfs", libc::SYS_statfs),
        ("statx", libc::SYS_statx),
        ("swapoff", libc::SYS_swapoff),
        ("swapon", libc::SYS_swapon),
        ("symlink", libc::SYS_symlink),
        ("symlinkat", libc::SYS_symlinkat),
        ("sync", libc::SYS_sync),
        ("sync_file_range", libc::SYS_sync_file_range),
        ("syncfs", libc::SYS_syncfs),
        ("sysfs", libc::SYS_sysfs),
        ("sysinfo", libc::SYS_sysinfo),
        ("syslog", libc::SYS_syslog),
        ("tee", libc::SYS_tee),
        ("tgkill", libc::SYS_tgkill),
        ("time", libc::SYS_time),
        ("timer_create", libc::SYS_timer_create),
        ("timer_delete", libc::SYS_timer_delete),
        ("timer_getoverrun", libc::SYS_timer_getoverrun),
        ("timer_gettime", libc::SYS_timer_gettime),
        ("timer_settime", libc::SYS_timer_settime),
        ("timerfd_create", libc::SYS_timerfd_create),
        ("timerfd_gettime", libc::SYS_timerfd_gettime),
        ("timerfd_settime", libc::SYS_timerfd_settime),
        ("times", libc::SYS_times),
        ("tkill", libc::SYS_tkill),
        ("truncate", libc::SYS_truncate),
        ("tuxcall", libc::SYS_tuxcall),
        ("umask", libc::SYS_umask),
        ("umount2", libc::SYS_umount2),
        ("uname", libc::SYS_uname),
        ("unlink", libc::SYS_unlink),
        ("unlinkat", libc::SYS_unlinkat),
        ("unshare", libc::SYS_unshare),
        ("uselib", libc::SYS_uselib),
        ("userfaultfd", libc::SYS_userfaultfd),
        ("ustat", libc::SYS_ustat),
        ("utime", libc::SYS_utime),
        ("utimensat", libc::SYS_utimensat),
        ("utimes", libc::SYS_utimes),
        ("vfork", libc::SYS_vfork),
        ("vhangup", libc::SYS_vhangup),
        ("vmsplice", libc::SYS_vmsplice),
        ("vserver", libc::SYS_vserver),
        ("wait4", libc::SYS_wait4),
        ("waitid", libc::SYS_waitid),
        ("write", libc::SYS_write),
        ("writev", libc::SYS_writev),
    ];
    for &(name, value) in cases {
        assert_eq!(i64::from(nr(name)), value, "{name}");
    }
    // libc 没收录的（内核 6.x、7.0 新加的与几个废弃调用）也要在表里，号按头文件。
    for syscall in [
        "cachestat",
        "create_module",
        "file_getattr",
        "file_setattr",
        "futex_requeue",
        "futex_wait",
        "futex_wake",
        "get_kernel_syms",
        "getxattrat",
        "io_pgetevents",
        "listmount",
        "listns",
        "listxattrat",
        "lsm_get_self_attr",
        "lsm_list_modules",
        "lsm_set_self_attr",
        "map_shadow_stack",
        "open_tree_attr",
        "query_module",
        "removexattrat",
        "rseq_slice_yield",
        "setxattrat",
        "statmount",
        "uprobe",
        "uretprobe",
    ] {
        assert!(syscalls::name(nr(syscall)).is_some(), "{syscall}");
    }
}

// ---------- 其他 ----------

// REQ: SBX-003
#[test]
fn sbx_003_sock_filter_matches_the_kernel_layout() {
    assert_eq!(std::mem::size_of::<SockFilter>(), 8);
    assert_eq!(std::mem::align_of::<SockFilter>(), 4);
    assert_eq!(super::FILTER_LAYERS, 3);
    assert_eq!(AUDIT_ARCH_X86_64, 0xC000_003E);
    assert_eq!(X32_SYSCALL_BIT, 0x4000_0000);
    assert_eq!(SECCOMP_RET_KILL_PROCESS, 0x8000_0000);
    assert_eq!(SECCOMP_RET_KILL_THREAD, 0);
    assert_eq!(SECCOMP_RET_TRAP, 0x0003_0000);
    assert_eq!(SECCOMP_RET_ERRNO, 0x0005_0000);
    assert_eq!(SECCOMP_RET_ALLOW, 0x7FFF_0000);
}

// REQ: SBX-003
#[test]
fn sbx_003_syscall_table_is_sorted_and_complete_up_to_471() {
    let mut previous = None;
    let mut names = BTreeSet::new();
    for &(name, n) in syscalls::NAMES {
        assert!(
            previous.is_none_or(|previous| previous < n),
            "{name} 的次序"
        );
        assert!(names.insert(name), "{name} 出现两次");
        previous = Some(n);
    }
    assert_eq!(syscalls::NAMES.len(), 385);
    assert_eq!(syscalls::NAMES.last().map(|&(_, n)| n), Some(471));
    assert_eq!(syscalls::name(nr("clone3")), Some("CLONE3"));
    assert_eq!(syscalls::name(472), None);
    assert_eq!(syscalls::name(337), None, "337–423 未分配");
    // 几个关键调用号的值，防止表整体错位。
    assert_eq!(nr("read"), 0);
    assert_eq!(nr("clone"), 56);
    assert_eq!(nr("execve"), 59);
    assert_eq!(nr("prctl"), 157);
    assert_eq!(nr("seccomp"), 317);
    assert_eq!(nr("clone3"), 435);
    assert_eq!(nr("openat2"), 437);
}

// REQ: SBX-003
#[test]
fn sbx_003_clone3_returns_enosys_for_any_arguments() {
    for params in all_params() {
        let set = build(&params);
        let n = nr("clone3");
        for args in exhaustive_vectors() {
            assert_eq!(
                run_stack(&set, &SeccompData::new(n, args)),
                [ENOSYS, ALLOW, ALLOW],
                "args={args:#x?}"
            );
        }
    }
}

// REQ: SBX-003
#[test]
fn sbx_003_rules_error_display_is_safe_to_show() {
    assert!(!RulesError::Unsupported.to_string().is_empty());
    assert!(RulesError::UnknownAbi(9).to_string().contains('9'));
    assert!(RulesError::TooLong.to_string().contains("上限"));
    assert_eq!(
        build_filters(&all_params()[2]).map(|set| set.in_install_order().len()),
        Ok(3)
    );
}
