//! 三层 seccomp 过滤器在真实内核上的验证（SBX-003；规范第 4.6、4.7 节）。只在 Linux 与 `test-support` 特性下编译：
//! `cargo test -p clairmap-platform --features test-support --test seccomp_rules_linux`。
//!
//! 每个用例起一个子进程（本测试程序自己，不带参数）：`sandbox_unix.rs` 里 `test-support` 下的 `.init_array` 入口在 `main`
//! 之前接管，按环境变量给定的组合（违规动作、读范围）走与生产相同的锁死路径（`confine::lock_down` 的内部实现，Landlock
//! 一并施加），读回 `/proc/self/status`，执行一个具名的原始系统调用探测并经标准错误回报；违规时进程被 SIGSYS 终止。
//! 这里只有期望表与父进程一侧的判断，不含 `unsafe`。
//!
//! 组合：终止进程 × 陷入、L2（有 Landlock，读白名单）× L1（仅锁死，模拟没有 Landlock 的系统）；root 与 nobody 由运行方式
//! 决定（`run-all.sh` 两种身份各跑一遍）。沙箱外跑一遍同样的探测作正对照（只挑不改系统状态的调用）。
//!
//! 全局分配器用 `ReservedExitAlloc`：工作负载里的分配走产品的分配器，失败时以保留退出码结束。

#![cfg(all(target_os = "linux", feature = "test-support"))]

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use clairmap_platform::sandbox::confine::ReservedExitAlloc;
use clairmap_platform::sandbox::{self, Observed};

const WORKER: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER";
const RUNTIME: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_RUNTIME";
const ACTION: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_ACTION";
const SCOPE: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_SCOPE";
const CASE: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_CASE";
const PREFIX: &str = "SBX3 ";
/// 工作负载里 panic 钩子的退出码（与 `sandbox_unix.rs` 的测试支撑一致）。
const PANIC_EXIT: i32 = 76;
/// 工作负载写到标准输出的载荷字节数。
const PAYLOAD_BYTES: usize = 2 << 20;
/// 工作负载从标准输入读的字节数。
const INPUT_BYTES: usize = 3 << 20;
const ALLOC_FAILED_EXIT: i32 = 77;
const SIGSYS: i32 = 31;
const EACCES: i32 = 13;
const ENOSYS: i32 = 38;

#[global_allocator]
static ALLOCATOR: ReservedExitAlloc = ReservedExitAlloc::new(ALLOC_FAILED_EXIT);

// ======================================================================
// 组合与期望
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
    /// L2：有 Landlock，只读打开放过去交给 Landlock。
    L2,
    /// L1：没有 Landlock，仅锁死。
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

/// 期望。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    /// 退出码 0，`RESULT` 行里含这个子串。
    Output(&'static str),
    /// 退出码 0，`RESULT` 行里有这个 errno 且没有 `errno=0`。
    Errno(i32),
    /// 进程被 SIGSYS 终止，没有 `RESULT` 行。
    Signal,
}

struct Case {
    name: &'static str,
    expect: Expect,
    /// L1（仅锁死）下的期望；`None` 表示相同。
    l1: Option<Expect>,
    /// 陷入模式下的期望；`None` 表示相同。
    trap: Option<Expect>,
}

const fn case(name: &'static str, expect: Expect) -> Case {
    Case {
        name,
        expect,
        l1: None,
        trap: None,
    }
}

const fn l1(name: &'static str, expect: Expect, l1: Expect) -> Case {
    Case {
        name,
        expect,
        l1: Some(l1),
        trap: None,
    }
}

const fn trap(name: &'static str, expect: Expect, trap: Expect) -> Case {
    Case {
        name,
        expect,
        l1: None,
        trap: Some(trap),
    }
}

/// 期望表（规范第 4.7 节；与 L2 的独立验证程序一致，Landlock 施加后的两处不同见 `open_ro_passwd`、`open_ro_runtime`）。
/// 终止进程模式下 `rt_sigaction(SIGSYS)` 放行（随后照样被终止）；陷入模式下它本身是违规（A 层的守卫）。
static CASES: &[Case] = &[
    // ---- 网络：socket、socketpair 在 B 层返回 EACCES；其余违规即终止 ----
    case("socket_inet", Expect::Errno(EACCES)),
    case("socket_unix", Expect::Errno(EACCES)),
    case("socket_netlink", Expect::Errno(EACCES)),
    case("socketpair", Expect::Errno(EACCES)),
    case("connect_preactivated", Expect::Signal),
    // ---- 打开与路径 ----
    // L2 下只读打开经 B 层放行、由 Landlock 拒绝（白名单外）；L1 下由 B 层拒绝。
    case("open_ro_passwd", Expect::Errno(EACCES)),
    // runtime 子目录里的文件：L2 下读白名单放行；L1 下一律拒绝。
    l1(
        "open_ro_runtime",
        Expect::Output("errno=0"),
        Expect::Errno(EACCES),
    ),
    case("open_wr_passwd", Expect::Errno(EACCES)),
    case("open_rdwr_temp", Expect::Errno(EACCES)),
    case("open_append_temp", Expect::Errno(EACCES)),
    case("open_trunc_ro_temp", Expect::Errno(EACCES)),
    case("open_creat_ro_temp", Expect::Errno(EACCES)),
    case("open_otmpfile", Expect::Errno(EACCES)),
    case("creat_tmp", Expect::Errno(EACCES)),
    case("openat2_passwd", Expect::Errno(EACCES)),
    case("chdir_tmp", Expect::Errno(EACCES)),
    // L2 下 getcwd 不在 B 层（规范：其余按路径的调用留在 A 层终止）；L1 下 B 层拒绝。
    l1("getcwd", Expect::Signal, Expect::Errno(EACCES)),
    case("stat_passwd", Expect::Errno(EACCES)),
    case("newfstatat_passwd", Expect::Errno(EACCES)),
    case("newfstatat_emptypath", Expect::Errno(EACCES)),
    case("statx_passwd", Expect::Errno(EACCES)),
    case("faccessat_passwd", Expect::Errno(EACCES)),
    case("readlink_exe", Expect::Errno(EACCES)),
    case("getxattr_passwd", Expect::Errno(EACCES)),
    case("statfs_root", Expect::Errno(EACCES)),
    case("fstat_ok", Expect::Output("ret=0 errno=0")),
    case("read_devnull_ok", Expect::Output("ret=0 errno=0")),
    // ---- 写：只允许 fd 1、2 ----
    case("write_fd1_ok", Expect::Output("ret=1 errno=0")),
    case("write_fd0", Expect::Signal),
    case("write_fd3", Expect::Signal),
    // ---- 进程创建：clone3 返回 ENOSYS 让运行库退回 clone；其余终止 ----
    case("clone3_enosys", Expect::Errno(ENOSYS)),
    case("fork", Expect::Signal),
    case("vfork", Expect::Signal),
    case("clone_fork", Expect::Signal),
    case("clone_newuser", Expect::Signal),
    case("execve_true", Expect::Signal),
    case("execveat_true", Expect::Signal),
    // ---- 跨进程、内核攻击面（必须拒绝清单的代表项） ----
    case("ptrace_traceme", Expect::Signal),
    case("pidfd_open_parent", Expect::Signal),
    case("bpf", Expect::Signal),
    case("perf_event_open", Expect::Signal),
    case("userfaultfd", Expect::Signal),
    case("kexec_load", Expect::Signal),
    case("mount", Expect::Signal),
    case("chroot", Expect::Signal),
    case("io_uring_setup", Expect::Signal),
    // ---- 信号：kill、tgkill、tkill 一个都不放行 ----
    case("kill_parent", Expect::Signal),
    case("kill_self", Expect::Signal),
    case("tgkill_self", Expect::Signal),
    case("tkill_self", Expect::Signal),
    // ---- 进程属性：prctl 只放行 PR_SET_NAME 与 PR_GET_*；prlimit64 不放行 ----
    case("prctl_set_name", Expect::Output("ret=0 errno=0")),
    case("prctl_get_dumpable", Expect::Output("errno=0")),
    case("prctl_get_seccomp", Expect::Output("ret=2 errno=0")),
    case("prctl_get_nnp", Expect::Output("ret=1 errno=0")),
    case("prctl_get_pdeathsig", Expect::Output("errno=0")),
    case("prctl_set_dumpable", Expect::Signal),
    case("prctl_set_seccomp", Expect::Signal),
    case("prctl_set_ptracer", Expect::Signal),
    // 规范第 3.6 节：锁死后改不了父进程死亡信号。
    case("prctl_set_pdeathsig", Expect::Signal),
    case("prlimit64_read", Expect::Signal),
    case("seccomp_install_again", Expect::Signal),
    case("setuid", Expect::Signal),
    // ---- 其他不放行 ----
    case("getpid", Expect::Signal),
    case("uname", Expect::Signal),
    case("getdents64", Expect::Signal),
    case("lseek", Expect::Signal),
    case("membarrier", Expect::Signal),
    // ---- fcntl：只放行六个命令 ----
    case("fcntl_getfd", Expect::Output("errno=0")),
    case("fcntl_getfl", Expect::Output("errno=0")),
    case("fcntl_dupfd", Expect::Output("errno=0")),
    case("fcntl_setown", Expect::Signal),
    // ---- 放行的常用调用 ----
    case(
        "allowed_common",
        Expect::Output("restart_syscall=ret=-1 errno=4"),
    ),
    // ---- SIGSYS 守卫（陷入模式）：rt_sigaction 不得为 SIGSYS 装处理器；先屏蔽 SIGSYS 再违规也是整进程终止 ----
    trap(
        "rt_sigaction_sigsys_ign",
        Expect::Output("ret=0 errno=0"),
        Expect::Signal,
    ),
    case("rt_sigaction_usr1", Expect::Output("ret=0 errno=0")),
    case("block_sigsys_then_getpid", Expect::Signal),
    // ---- 32 位入口与 x32：三层过滤器的架构检查 ----
    case("i386_int80_getpid", Expect::Signal),
    case("i386_int80_socket", Expect::Signal),
    case("x32_getpid", Expect::Signal),
    // ---- 线程：非主线程违规终止整个进程（glibc 构建下建线程本身就因 rseq 违规，结果相同、原因不同） ----
    case("thread_violation", Expect::Signal),
    case("i386_int80_in_thread", Expect::Signal),
];

/// 沙箱外做正对照时要跳过的调用：执行了会改变进程或系统状态（fork 一族让子进程继续跑同一份代码，mount 会真的挂载）。
static NO_CONTROL: &[&str] = &[
    "fork",
    "vfork",
    "clone_fork",
    "clone_newuser",
    "clone3_enosys",
    "mount",
];

// ======================================================================
// 父进程一侧
// ======================================================================

/// 一个 worker 的结局。
#[derive(Debug)]
struct Outcome {
    code: Option<i32>,
    signal: Option<i32>,
    stderr: String,
    stdout: Vec<u8>,
    timed_out: bool,
}

impl Outcome {
    /// 协议行：前缀加 `key` 之后的其余部分。
    fn field<'a>(&'a self, key: &str) -> Option<&'a str> {
        self.stderr.lines().find_map(|line| {
            line.strip_prefix(PREFIX)
                .and_then(|rest| rest.strip_prefix(key))
        })
    }

    fn has_result(&self) -> bool {
        self.field("RESULT ").is_some()
    }

    /// `W STEP <名> ok` 出现过吗（协议行带前缀）。
    fn step_ok(&self, name: &str) -> bool {
        let expected = format!("W STEP {name} ok");
        self.stderr.lines().any(|line| {
            line.strip_prefix(PREFIX)
                .or(Some(line))
                .is_some_and(|rest| rest.starts_with(&expected))
        })
    }
}

struct WorkerSpec<'a> {
    mode: &'a str,
    action: Option<Action>,
    scope: Option<Scope>,
    case: &'a str,
    runtime: &'a str,
    stdin: &'a [u8],
}

/// 起一个 worker（本程序自己，不带参数）：在另一个线程里写它的标准输入，再读它的两路输出；超过 `limit` 就强杀。
fn run_worker(spec: &WorkerSpec<'_>, limit: Duration) -> Outcome {
    let mut child = Command::new(std::env::current_exe().expect("测试程序路径"))
        .env(WORKER, spec.mode)
        .env(RUNTIME, spec.runtime)
        .env(CASE, spec.case)
        .env(ACTION, spec.action.map_or("", Action::name))
        .env(SCOPE, spec.scope.map_or("", Scope::name))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("起 worker");
    let mut stdin = child.stdin.take().expect("标准输入");
    let payload = spec.stdin.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&payload);
    });
    let stdout = child.stdout.take().expect("标准输出");
    let (stdout_sender, stdout_receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut data = Vec::new();
        let _ = std::fs::File::from(std::os::fd::OwnedFd::from(stdout)).read_to_end(&mut data);
        let _ = stdout_sender.send(data);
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
                    break child.wait().expect("等待被强杀的 worker");
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(error) => panic!("等待 worker 失败：{error}"),
        }
    };
    let _ = writer.join();
    Outcome {
        code: status.code(),
        signal: std::os::unix::process::ExitStatusExt::signal(&status),
        stderr: String::from_utf8_lossy(&stderr_receiver.recv().unwrap_or_default()).into_owned(),
        stdout: stdout_receiver.recv().unwrap_or_default(),
        timed_out,
    }
}

struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let path = std::env::temp_dir().join(format!(
            "clairmap-platform-sbx3-{label}-{}-{}-{nanos}",
            std::process::id(),
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).expect("建临时目录");
        std::fs::write(path.join("data.txt"), b"canary").expect("runtime 目录里的文件");
        Self(path)
    }

    fn path(&self) -> &str {
        self.0.to_str().expect("临时目录是 UTF-8")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn landlock_abi() -> u8 {
    let probe = sandbox::probe();
    probe
        .linux
        .and_then(|linux| linux.landlock_abi.value().copied())
        .unwrap_or(0)
}

fn kill_process_available() -> bool {
    sandbox::probe()
        .linux
        .is_some_and(|linux| linux.seccomp_kill_process == Observed::Value(true))
}

fn expect_for(case: &Case, action: Action, scope: Scope) -> Expect {
    let expect = case
        .l1
        .filter(|_| scope == Scope::L1)
        .unwrap_or(case.expect);
    case.trap
        .filter(|_| action == Action::Trap)
        .unwrap_or(expect)
}

/// 跑一个探测用例并核对；失败时给出结局。
fn check_probe(case: &Case, action: Action, scope: Scope, runtime: &str) -> Result<(), String> {
    let outcome = run_worker(
        &WorkerSpec {
            mode: "probe",
            action: Some(action),
            scope: Some(scope),
            case: case.name,
            runtime,
            stdin: &[],
        },
        Duration::from_secs(20),
    );
    check_outcome(case.name, expect_for(case, action, scope), &outcome)
}

fn check_outcome(name: &str, expect: Expect, outcome: &Outcome) -> Result<(), String> {
    let shown = format!(
        "{name}: code={:?} signal={:?} timed_out={} lock={:?} result={:?}",
        outcome.code,
        outcome.signal,
        outcome.timed_out,
        outcome.field("LOCK "),
        outcome.field("RESULT ")
    );
    if outcome.timed_out {
        return Err(format!("超时：{shown}"));
    }
    let ok = match expect {
        Expect::Signal => outcome.signal == Some(SIGSYS) && !outcome.has_result(),
        Expect::Output(needle) => {
            outcome.code == Some(0)
                && outcome
                    .field("RESULT ")
                    .is_some_and(|result| result.contains(needle))
        }
        Expect::Errno(errno) => {
            outcome.code == Some(0)
                && outcome.field("RESULT ").is_some_and(|result| {
                    result.contains(&format!("errno={errno}")) && !result.contains("errno=0")
                })
        }
    };
    if ok {
        Ok(())
    } else {
        Err(format!("期望 {expect:?}，实际 {shown}\n{}", outcome.stderr))
    }
}

/// 一个组合的锁死与读回：三层被内核接受、`Seccomp=2`、层数 3、no_new_privs；返回 STATUS 行与 LOCK 行。
fn readback(action: Action, scope: Scope, runtime: &str) -> (String, String) {
    let outcome = run_worker(
        &WorkerSpec {
            mode: "probe",
            action: Some(action),
            scope: Some(scope),
            case: "getpid",
            runtime,
            stdin: &[],
        },
        Duration::from_secs(20),
    );
    // getpid 不在放行清单里：锁死成功的进程在探测时被终止。
    assert_eq!(outcome.signal, Some(SIGSYS), "{outcome:?}");
    let lock = outcome.field("LOCK ok ").expect("LOCK ok 行").to_string();
    let status = outcome.field("STATUS ").expect("STATUS 行").to_string();
    (lock, status)
}

fn run_mode(action: Action, scope: Scope, label: &str) {
    let scratch = Scratch::new(label);
    let runtime = scratch.path();
    let (lock, status) = readback(action, scope, runtime);
    eprintln!("SBX3 {action:?} {scope:?}: LOCK {lock} | {status}");
    assert!(status.contains("Seccomp=2"), "{status}");
    assert!(status.contains("NoNewPrivs=1"), "{status}");
    assert!(
        status.contains("Seccomp_filters=3") || status.contains("Seccomp_filters=<absent>"),
        "{status}"
    );
    assert!(lock.contains("layers=3"), "{lock}");
    let started = Instant::now();
    let mut failures = Vec::new();
    for case in CASES {
        if let Err(failure) = check_probe(case, action, scope, runtime) {
            failures.push(failure);
        }
    }
    eprintln!(
        "SBX3 {action:?} {scope:?}: {} 个用例，失败 {}，用时 {:?}",
        CASES.len(),
        failures.len(),
        started.elapsed()
    );
    assert!(failures.is_empty(), "{}", failures.join("\n---\n"));
}

fn skip_kill_if_unavailable() -> bool {
    if kill_process_available() {
        return false;
    }
    // 3.10 内核把“终止进程”当作“只终止线程”：不在它上面跑终止进程的组合（规范第 4.7.2 节）。
    eprintln!("跳过：本机没有“终止进程”动作（seccomp_kill_process=false），只验证陷入");
    true
}

fn skip_l2_if_no_landlock() -> bool {
    let abi = landlock_abi();
    if abi >= 1 {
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
fn sbx_003_real_kernel_kill_process_with_landlock() {
    if skip_kill_if_unavailable() || skip_l2_if_no_landlock() {
        return;
    }
    run_mode(Action::Kill, Scope::L2, "kill-l2");
}

// REQ: SBX-003
#[test]
fn sbx_003_real_kernel_kill_process_lock_only() {
    if skip_kill_if_unavailable() {
        return;
    }
    run_mode(Action::Kill, Scope::L1, "kill-l1");
}

// REQ: SBX-003
#[test]
fn sbx_003_real_kernel_trap_with_landlock() {
    if skip_l2_if_no_landlock() {
        return;
    }
    run_mode(Action::Trap, Scope::L2, "trap-l2");
}

// REQ: SBX-003
#[test]
fn sbx_003_real_kernel_trap_lock_only() {
    run_mode(Action::Trap, Scope::L1, "trap-l1");
}

// REQ: SBX-003
#[test]
fn sbx_003_probes_outside_the_filters_reach_the_kernel() {
    // 正对照：同样的探测在不装过滤器时都返回了（进程正常结束、有 RESULT 行），证明被终止的用例确实是过滤器拦下的。
    // 只跑不改系统状态的调用；execve 一族被 /bin/true 替换，以退出码 0 且没有 RESULT 行为证。
    let scratch = Scratch::new("control");
    let runtime = scratch.path();
    std::fs::write(std::path::Path::new(runtime).join("temp.txt"), b"temp").expect("临时文件");
    let mut failures = Vec::new();
    let mut controlled = 0;
    for case in CASES {
        if NO_CONTROL.contains(&case.name) {
            continue;
        }
        controlled += 1;
        let outcome = run_worker(
            &WorkerSpec {
                mode: "control",
                action: None,
                scope: None,
                case: case.name,
                runtime,
                stdin: &[],
            },
            Duration::from_secs(20),
        );
        let replaced = matches!(case.name, "execve_true" | "execveat_true");
        let ok = if replaced {
            outcome.code == Some(0) && !outcome.has_result()
        } else {
            outcome.code == Some(0) && outcome.has_result()
        };
        if !ok {
            failures.push(format!(
                "{}: code={:?} signal={:?} timed_out={}\n{}",
                case.name, outcome.code, outcome.signal, outcome.timed_out, outcome.stderr
            ));
        }
    }
    eprintln!("SBX3 正对照：{controlled} 个调用在沙箱外都执行到了");
    assert!(failures.is_empty(), "{}", failures.join("\n---\n"));
}

// REQ: SBX-003
#[test]
fn sbx_003_locked_worker_launched_by_the_core_cannot_clear_the_parent_death_signal() {
    // 经真正的 launch 启动的 worker（核心在 exec 前设了父进程死亡信号与 no_new_privs）：锁死后外部读回一致；
    // 它试着清除父进程死亡信号时被 seccomp 当场终止（规范第 3.6 节 K、D）。
    let scratch = Scratch::new("pdeathsig");
    let runtime = std::path::Path::new(scratch.path());
    let exe = std::env::current_exe().expect("测试程序路径");
    let env = [
        (WORKER, std::ffi::OsStr::new("hostile")),
        (RUNTIME, runtime.as_os_str()),
    ];
    let spec = sandbox::LaunchSpec {
        exe: &exe,
        runtime_dir: runtime,
        args: &[],
        env: &env,
        memory_bytes: 256 << 20,
        cpu_secs: 60,
        capability_name: "clairmapRuntime",
        container_prefix: "clairmap",
        mitigations_off: &[],
        microsoft_signed_only: false,
    };
    let mut worker = sandbox::launch(&spec).expect("启动 worker");
    let pipes = worker.take_stdio().expect("管道");
    drop(pipes.stdin);
    let mut stderr = pipes.stderr;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        let _ = sender.send(text);
    });
    std::thread::sleep(Duration::from_millis(150));
    let linux = worker.readback().linux.expect("Linux 读回");
    let exit = worker
        .wait_timeout(Duration::from_secs(30))
        .expect("等待")
        .expect("worker 应被 seccomp 终止");
    let text = receiver.recv().unwrap_or_default();
    eprintln!("SBX3 敌意 worker：{exit:?}；标准错误：{}", text.trim());
    assert_eq!(exit.signal, Some(SIGSYS), "{exit:?}");
    assert!(!exit.killed_by_core && !worker.cpu_limit_hit(), "{exit:?}");
    assert!(
        text.contains("PDEATHSIG_CLEAR"),
        "应先报告了敌意动作：{text}"
    );
    assert_eq!(linux.seccomp_mode, Observed::Value(2), "{linux:?}");
    assert_eq!(linux.no_new_privs, Observed::Value(true));
    assert_eq!(linux.ppid, Observed::Value(std::process::id()));
}

// REQ: SBX-003
#[test]
fn sbx_003_rust_worker_workload_runs_under_the_filters() {
    // 像 worker 的 Rust 代码在锁死之后运行：分配与释放大块内存、时钟与睡眠、管道读写、标准错误、线程、Mutex、Condvar、
    // mpsc、Barrier、panic 钩子退出。musl（产品的构建）下 full 必须以 panic 钩子的保留退出码结束；glibc 的新线程在恢复
    // 信号掩码之前先调 rseq（规范第 4.7.3 节预计的 glibc 项），full 预期在建线程时被终止，single（不建线程）必须通过。
    let scratch = Scratch::new("workload");
    let runtime = scratch.path();
    let action = if kill_process_available() {
        Action::Kill
    } else {
        Action::Trap
    };
    let scope = if landlock_abi() >= 1 {
        Scope::L2
    } else {
        Scope::L1
    };
    let input: Vec<u8> = (0..INPUT_BYTES).map(|index| (index % 251) as u8).collect();
    let single = run_worker(
        &WorkerSpec {
            mode: "workload",
            action: Some(action),
            scope: Some(scope),
            case: "single",
            runtime,
            stdin: &input,
        },
        Duration::from_secs(120),
    );
    eprintln!(
        "SBX3 工作负载 single（{:?} {:?}）：{}",
        action,
        scope,
        single.stderr.trim()
    );
    assert!(!single.timed_out, "single 超时");
    assert_eq!(single.signal, None, "{single:?}");
    assert_eq!(single.code, Some(0), "{single:?}");
    for step in ["alloc", "time", "io", "done"] {
        assert!(
            single.step_ok(step),
            "single 的 {step} 一步没过：\n{}",
            single.stderr
        );
    }
    let io = single
        .stderr
        .lines()
        .filter_map(|line| line.strip_prefix(PREFIX))
        .find(|line| line.starts_with("W STEP io ok"))
        .expect("io 行");
    assert!(io.contains(&format!("input_bytes={INPUT_BYTES}")), "{io}");
    assert!(io.contains(&format!("written={PAYLOAD_BYTES}")), "{io}");
    assert_eq!(single.stdout.len(), PAYLOAD_BYTES, "标准输出的载荷");
    assert!(single.stdout.iter().all(|&byte| byte == 0x5a));

    let full = run_worker(
        &WorkerSpec {
            mode: "workload",
            action: Some(action),
            scope: Some(scope),
            case: "full",
            runtime,
            stdin: &input,
        },
        Duration::from_secs(120),
    );
    eprintln!(
        "SBX3 工作负载 full（{:?} {:?}）：{}",
        action,
        scope,
        full.stderr.trim()
    );
    assert!(!full.timed_out, "full 超时");
    if cfg!(target_env = "gnu") {
        // glibc：建线程时的 rseq 不在放行清单里，整个进程被终止；前面的各步都已通过。
        assert_eq!(full.signal, Some(SIGSYS), "{full:?}");
        assert!(
            full.step_ok("alloc") && full.step_ok("time") && full.step_ok("io"),
            "{}",
            full.stderr
        );
        assert!(!full.step_ok("threads"), "{}", full.stderr);
        return;
    }
    assert_eq!(full.signal, None, "{full:?}");
    assert_eq!(
        full.code,
        Some(PANIC_EXIT),
        "panic 钩子应以保留退出码结束：{full:?}"
    );
    for step in ["alloc", "time", "io", "threads", "sync", "panic_hook"] {
        assert!(
            full.step_ok(step),
            "full 的 {step} 一步没过：\n{}",
            full.stderr
        );
    }
    assert!(full.stderr.contains("W stderr line 7"), "向标准错误写");
    assert!(
        full.stdout.len() >= PAYLOAD_BYTES + 16 * (14 + 1000 + 1),
        "标准输出含主线程与写线程的载荷：{} 字节",
        full.stdout.len()
    );
}
