//! Windows 沙箱启动的集成测试（W 轨道；规范第 3.4–3.8、4.1–4.3、4.10、6.4、15.1 节）。
//!
//! 只用平台层的公开门面（[`clairmap_platform::sandbox`]），不依赖 `clairmap-worker`：把本测试程序自己复制进一个授了权的临时
//! runtime 目录，以 `child_mode` 一项作为子进程入口，环境变量 `SBXW_CHILD` 选角色（正常运行时它不存在，`child_mode` 什么也不做）。
//! 子进程在真沙箱里（受限令牌派生的 LPAC lowbox 令牌、作业、全部缓解策略、句柄白名单）运行，结果以 `SBXW 名=值` 行写到标准输出。
//!
//! 本测试程序的全局分配器是 [`ReservedExitAlloc`]：分配失败以保留退出码 [`ALLOC_FAILED`] 结束（W1）。
//!
//! 会改机器状态的只有 WER 排除登记一项：只登记测试专用的可执行文件名（HKCU），结束时（含失败路径）恢复原状。
#![cfg(windows)]

mod common;

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use clairmap_platform::sandbox::confine::{
    self, ConfineError, NetResult, ReservedExitAlloc, RootAccess,
};
use clairmap_platform::sandbox::{
    self, ExitInfo, HardeningCheck, LaunchSpec, Mitigation, MitigationForm, Observed,
    RegisterOutcome, Sandboxed, WindowsReadback,
};
use common::Scratch;

/// 本测试程序的 `alloc_failed` 保留退出码（契约里的真实值由 `clairmap-worker` 传入；这里只需与下面的断言一致）。
const ALLOC_FAILED: i32 = 71;
/// `exit` 角色用的保留退出码。
const RESERVED_EXIT: i32 = 77;

#[global_allocator]
static ALLOCATOR: ReservedExitAlloc = ReservedExitAlloc::new(ALLOC_FAILED);

const CAPABILITY: &str = "clairmapSbxwItRuntime";
const PREFIX: &str = "clairmap-sbxw-it";
const CONTRACT_TARGET: &str = "192.0.2.1:9";
const MEMORY: u64 = 256 * 1024 * 1024;
const CPU_SECS: u64 = 60;

// ======================================================================
// 子进程一侧
// ======================================================================

fn report(name: &str, value: impl std::fmt::Display) {
    println!("SBXW {name}={value}");
}

fn outcome<T>(result: std::io::Result<T>) -> String {
    match result {
        Ok(_) => "ok".to_string(),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => "denied".to_string(),
        Err(error) => format!("err:{}", error.raw_os_error().unwrap_or(-1)),
    }
}

fn arg(index: u32) -> OsString {
    std::env::var_os(format!("SBXW_ARG{index}")).unwrap_or_default()
}

/// 试着建一个文件；建成了立即删掉（沙箱失效时不留东西）。
fn try_create(dir: &Path, name: &str) -> String {
    let path = dir.join(name);
    let result = File::create(&path);
    if result.is_ok() {
        let _ = std::fs::remove_file(&path);
    }
    outcome(result)
}

/// 子进程入口：正常测试运行里 `SBXW_CHILD` 不存在，什么也不做。
#[test]
fn child_mode() {
    let Ok(role) = std::env::var("SBXW_CHILD") else {
        return;
    };
    match role.as_str() {
        "wait" => {
            let _ = confine::first_line();
            report("ready", 1);
            let _ = std::io::stdout().flush();
            let mut sink = Vec::new();
            let _ = std::io::stdin().read_to_end(&mut sink);
        }
        "fs" => {
            let name = format!("sbxw-probe-{}.tmp", std::process::id());
            report("write_cwd", try_create(Path::new("."), &name));
            report("write_outside", try_create(Path::new(&arg(1)), &name));
            report("write_wer_temp", try_create(Path::new(&arg(3)), &name));
            report("write_public", try_create(Path::new(&arg(4)), &name));
            report("read_canary", outcome(std::fs::read(arg(2))));
            report("list_profile", outcome(std::fs::read_dir(arg(5))));
            report("read_runtime_self", outcome(std::fs::read_dir(".")));
            let cwd = std::env::current_dir()
                .map(|dir| dir.display().to_string())
                .unwrap_or_default();
            report("cwd", cwd);
            let names: BTreeSet<String> = std::env::vars_os()
                .map(|(name, _)| name.to_string_lossy().into_owned())
                .filter(|name| !name.starts_with('='))
                .collect();
            report("env", names.into_iter().collect::<Vec<_>>().join(","));
        }
        "net" => {
            let loopback: SocketAddr = arg(1).to_string_lossy().parse().expect("回环地址");
            let contract: SocketAddr = CONTRACT_TARGET.parse().expect("固定地址");
            report(
                "afd_contract",
                format!(
                    "{:?}",
                    confine::net_self_check(contract, Duration::from_secs(1))
                ),
            );
            report(
                "afd_loopback",
                format!(
                    "{:?}",
                    confine::net_self_check(loopback, Duration::from_secs(1))
                ),
            );
            // 标准库在 WSAStartup 失败时直接 panic（LPAC 里它读不到 Winsock 的注册表目录，返回 10107，规范第 4.3 节）：
            // 捕获下来记为 panic，同样是“没连上”。
            let guarded = |attempt: &dyn Fn() -> String| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(attempt))
                    .unwrap_or_else(|_| "panic".to_string())
            };
            report(
                "std_connect",
                guarded(&|| {
                    outcome(TcpStream::connect_timeout(
                        &loopback,
                        Duration::from_secs(1),
                    ))
                }),
            );
            report(
                "std_bind",
                guarded(&|| outcome(TcpListener::bind("127.0.0.1:0"))),
            );
        }
        "spawn" => {
            let cmd = Path::new(&arg(1)).join(r"System32\cmd.exe");
            let result = std::process::Command::new(cmd)
                .args(["/d", "/c", "exit 0"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map(|mut child| child.wait());
            report("spawn", outcome(result));
        }
        "roots" => {
            let text = arg(1).to_string_lossy().into_owned();
            let roots: Vec<&Path> = text.split('|').map(Path::new).collect();
            report("roots", format!("{:?}", confine::probe_roots(&roots)));
        }
        "exit" => confine::exit_reserved(RESERVED_EXIT),
        "alloc" => {
            let block = vec![1u8; 1 << 30];
            std::hint::black_box(&block);
            report("alloc", "survived");
        }
        "cpu" => {
            let mut counter = 0u64;
            loop {
                counter = std::hint::black_box(counter.wrapping_add(1));
            }
        }
        other => report("unknown_role", other),
    }
}

// ======================================================================
// 核心一侧的工具
// ======================================================================

/// 授了权的临时 runtime 目录，里面是本测试程序的副本（文件名每次不同，WER 报告目录也能对应到用例）。
struct Runtime {
    dir: PathBuf,
    exe: PathBuf,
    exe_name: String,
}

impl Runtime {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let unique = format!(
            "{label}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(format!("clairmap-sbxw-it-{unique}"));
        std::fs::create_dir_all(&dir).expect("建 runtime 目录");
        sandbox::grant_runtime_dir(&dir, CAPABILITY).expect("授权 runtime 目录");
        let exe_name = format!("sbxw-it-{unique}.exe");
        let exe = dir.join(&exe_name);
        std::fs::copy(std::env::current_exe().expect("测试程序路径"), &exe).expect("复制测试程序");
        Self { dir, exe, exe_name }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // 子进程刚结束时映像可能还被占用：重试一会儿。
        for _ in 0..40 {
            if std::fs::remove_dir_all(&self.dir).is_ok() || !self.dir.exists() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

fn system_root() -> OsString {
    std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"))
}

struct Options<'a> {
    role: &'a str,
    extra: Vec<(&'static str, OsString)>,
    memory: u64,
    cpu: u64,
    off: &'a [Mitigation],
}

impl<'a> Options<'a> {
    fn role(role: &'a str) -> Self {
        Self {
            role,
            extra: Vec::new(),
            memory: MEMORY,
            cpu: CPU_SECS,
            off: &[],
        }
    }
}

/// 一个运行中的子进程：标准输出逐行进通道，标准错误读掉丢弃。
struct Child {
    worker: Sandboxed,
    stdin: Option<File>,
    lines: Receiver<String>,
}

impl Child {
    /// 等一行 `SBXW 名=值`，返回值。
    fn expect_line(&self, name: &str, within: Duration) -> String {
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = self
                .lines
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("子进程没有报告 {name}"));
            if let Some(value) = line
                .strip_prefix("SBXW ")
                .and_then(|rest| rest.strip_prefix(name))
                .and_then(|rest| rest.strip_prefix('='))
            {
                return value.to_string();
            }
        }
    }

    /// 关闭标准输入，等进程结束，收集其余的 `SBXW` 行。
    fn finish(mut self, within: Duration) -> (Vec<String>, ExitInfo, Sandboxed) {
        drop(self.stdin.take());
        let exit = self
            .worker
            .wait_timeout(within)
            .expect("等待子进程")
            .unwrap_or_else(|| panic!("子进程没有在 {within:?} 内结束"));
        let mut lines = Vec::new();
        while let Ok(line) = self.lines.recv_timeout(Duration::from_secs(5)) {
            if let Some(rest) = line.strip_prefix("SBXW ") {
                lines.push(rest.to_string());
            }
        }
        (lines, exit, self.worker)
    }
}

fn start(runtime: &Runtime, options: &Options<'_>) -> Child {
    let root = system_root();
    let role = OsString::from(options.role);
    let temp = runtime.dir.join("no-temp");
    let mut env: Vec<(&str, &OsStr)> = vec![
        ("SystemRoot", root.as_os_str()),
        ("PATH", runtime.dir.as_os_str()),
        ("TEMP", temp.as_os_str()),
        ("TMP", temp.as_os_str()),
        ("OMP_NUM_THREADS", OsStr::new("1")),
        ("SBXW_CHILD", role.as_os_str()),
    ];
    for (name, value) in &options.extra {
        env.push((*name, value.as_os_str()));
    }
    let args = [
        "child_mode",
        "--exact",
        "--nocapture",
        "--test-threads=1",
        "-q",
    ];
    let spec = LaunchSpec {
        exe: &runtime.exe,
        runtime_dir: &runtime.dir,
        args: &args,
        env: &env,
        memory_bytes: options.memory,
        cpu_secs: options.cpu,
        capability_name: CAPABILITY,
        container_prefix: PREFIX,
        mitigations_off: options.off,
        microsoft_signed_only: false,
    };
    let mut worker = sandbox::launch(&spec).expect("沙箱启动");
    let pipes = worker.take_stdio().expect("管道");
    let (sender, lines) = mpsc::channel();
    let stdout = pipes.stdout;
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    let mut stderr = pipes.stderr;
    thread::spawn(move || {
        let mut sink = Vec::new();
        let _ = stderr.read_to_end(&mut sink);
    });
    Child {
        worker,
        stdin: Some(pipes.stdin),
        lines,
    }
}

fn field<'a>(lines: &'a [String], name: &str) -> &'a str {
    lines
        .iter()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("子进程没有报告 {name}：{lines:?}"))
}

fn windows(worker: &Sandboxed) -> WindowsReadback {
    let readback = worker.readback();
    assert!(readback.linux.is_none());
    readback.windows.expect("Windows 读回")
}

/// 子进程策略读回的期望值：查询从 Windows 10 1709 起才有；更早的系统（Server 2016，缓解策略用单值形式的那些）
/// 读回为 `Absent`。
fn expected_child_policy_readback() -> Observed<bool> {
    let single_form = sandbox::probe()
        .windows
        .is_some_and(|probe| probe.mitigation_form == Observed::Value(MitigationForm::Single));
    if single_form {
        Observed::Absent
    } else {
        Observed::Value(true)
    }
}

fn admin_enabled() -> bool {
    sandbox::probe()
        .windows
        .and_then(|probe| probe.admin_enabled.value().copied())
        .unwrap_or(false)
}

// ======================================================================
// 读回
// ======================================================================

// REQ: SBX-002
#[test]
fn sbx_002_running_worker_reads_back_every_item_as_applied() {
    let runtime = Runtime::new("readback");
    let child = start(&runtime, &Options::role("wait"));
    assert_eq!(child.expect_line("ready", Duration::from_secs(30)), "1");
    let readback = windows(&child.worker);

    assert_eq!(readback.app_container, Observed::Value(true));
    assert_eq!(readback.container_sid_matches, Observed::Value(true));
    assert_eq!(readback.capabilities_exact, Observed::Value(true));
    assert_eq!(readback.lpac, Observed::Value(true));
    assert_eq!(readback.restricted_sids_exact, Observed::Value(true));
    if admin_enabled() {
        assert_eq!(readback.admin_deny_only, Observed::Value(true));
        assert_eq!(readback.privileges_minimal, Observed::Value(true));
    } else {
        // 核心没有以提升的管理员运行：这两项不适用。
        assert_eq!(readback.admin_deny_only, Observed::Absent);
        assert_eq!(readback.privileges_minimal, Observed::Absent);
    }
    assert_eq!(readback.in_job, Observed::Value(true));
    assert_eq!(readback.job_kill_on_close, Observed::Value(true));
    assert_eq!(readback.job_breakaway_allowed, Observed::Value(false));
    assert_eq!(readback.job_active_process_limit, Observed::Value(1));
    assert_eq!(readback.job_ui_restrictions, Observed::Value(0xFF));
    assert_eq!(readback.job_process_memory_limit, Observed::Value(MEMORY));
    assert_eq!(
        readback.job_process_time_limit_100ns,
        Observed::Value(CPU_SECS * 10_000_000)
    );
    assert_eq!(
        readback.child_process_blocked,
        expected_child_policy_readback()
    );
    let order: Vec<Mitigation> = readback.mitigations.iter().map(|(item, _)| *item).collect();
    assert_eq!(order, Mitigation::ALL.to_vec());
    for (item, check) in &readback.mitigations {
        assert!(check.applied, "{item:?}");
        if *item == Mitigation::Cet {
            // CPU 或系统不支持 CET 时为 Absent（不算缺失）。
            assert!(
                matches!(check.observed, Observed::Value(true) | Observed::Absent),
                "{check:?}"
            );
        } else {
            assert_eq!(check.observed, Observed::Value(true), "{item:?}");
        }
    }
    let applied = HardeningCheck {
        applied: true,
        observed: Observed::Value(true),
    };
    assert_eq!(readback.proc_dacl, applied);
    assert_eq!(readback.job_die, applied);
    assert_eq!(readback.error_mode, applied);

    let (_, exit, worker) = child.finish(Duration::from_secs(30));
    assert_eq!(exit.code, Some(0));
    assert!(!exit.killed_by_core);
    assert!(exit.peak_memory.is_some_and(|peak| peak > 0), "{exit:?}");
    assert!(!worker.memory_limit_hit() && !worker.cpu_limit_hit());
    assert_eq!(sandbox::reap_wer_fault(&worker), 0);
    assert!(!sandbox::hung_wer_fault(&worker, Duration::ZERO));
}

// REQ: SBX-002
#[test]
fn sbx_002_kind_declared_mitigation_off_reads_back_as_not_applied() {
    let runtime = Runtime::new("off");
    let child = start(
        &runtime,
        &Options {
            off: &[Mitigation::DynamicCode],
            ..Options::role("wait")
        },
    );
    assert_eq!(child.expect_line("ready", Duration::from_secs(30)), "1");
    let readback = windows(&child.worker);
    let check = readback
        .mitigations
        .iter()
        .find(|(item, _)| *item == Mitigation::DynamicCode)
        .map(|(_, check)| *check)
        .expect("DynamicCode 的读回");
    assert_eq!(
        check,
        HardeningCheck {
            applied: false,
            observed: Observed::Value(false)
        }
    );
    let (_, exit, _) = child.finish(Duration::from_secs(30));
    assert_eq!(exit.code, Some(0));
}

// ======================================================================
// 文件、网络、进程边界（每个网络断言带沙箱外的正对照）
// ======================================================================

// REQ: SBX-001
#[test]
fn sbx_001_worker_cannot_write_anywhere_or_read_user_files() {
    let runtime = Runtime::new("fs");
    let outside = Scratch::new("sbxw-outside");
    let canary = outside.path().join("canary.txt");
    std::fs::write(&canary, b"sbxw canary").expect("写金丝雀");
    let program_data =
        std::env::var_os("ProgramData").unwrap_or_else(|| OsString::from(r"C:\ProgramData"));
    let wer_temp = PathBuf::from(program_data).join(r"Microsoft\Windows\WER\Temp");
    let public = std::env::var_os("PUBLIC").unwrap_or_else(|| OsString::from(r"C:\Users\Public"));
    let profile = std::env::var_os("USERPROFILE").expect("USERPROFILE");

    // 沙箱外的对照：同一个用户写得进、读得到。
    let control = outside.path().join("control.tmp");
    std::fs::write(&control, b"x").expect("沙箱外能写");
    std::fs::remove_file(&control).expect("删除对照文件");
    assert_eq!(std::fs::read(&canary).expect("沙箱外能读"), b"sbxw canary");

    let options = Options {
        extra: vec![
            ("SBXW_ARG1", outside.path().as_os_str().to_owned()),
            ("SBXW_ARG2", canary.as_os_str().to_owned()),
            ("SBXW_ARG3", wer_temp.into_os_string()),
            ("SBXW_ARG4", public),
            ("SBXW_ARG5", profile),
        ],
        ..Options::role("fs")
    };
    let child = start(&runtime, &options);
    let (lines, exit, _) = child.finish(Duration::from_secs(60));
    assert_eq!(exit.code, Some(0), "{lines:?}");
    for name in [
        "write_cwd",
        "write_outside",
        "write_wer_temp",
        "write_public",
        "read_canary",
        "list_profile",
    ] {
        assert_eq!(field(&lines, name), "denied", "{name}：{lines:?}");
    }
    // runtime 目录本身只读可列（运行时 capability 授读）。
    assert_eq!(field(&lines, "read_runtime_self"), "ok", "{lines:?}");
    // 工作目录是 runtime 子目录（H）。
    let cwd = PathBuf::from(field(&lines, "cwd"));
    assert_eq!(
        std::fs::canonicalize(&cwd).expect("规范化 cwd"),
        std::fs::canonicalize(&runtime.dir).expect("规范化 runtime")
    );
    // 环境只有核心给的变量（H）。
    let names: BTreeSet<&str> = field(&lines, "env").split(',').collect();
    let expected: BTreeSet<&str> = [
        "OMP_NUM_THREADS",
        "PATH",
        "SBXW_ARG1",
        "SBXW_ARG2",
        "SBXW_ARG3",
        "SBXW_ARG4",
        "SBXW_ARG5",
        "SBXW_CHILD",
        "SystemRoot",
        "TEMP",
        "TMP",
    ]
    .into_iter()
    .collect();
    assert_eq!(names, expected);
}

/// 非阻塞地数一下监听器上已到达的连接。
fn drain_connections(listener: &TcpListener) -> usize {
    let mut count = 0;
    let deadline = Instant::now() + Duration::from_millis(300);
    while Instant::now() < deadline {
        match listener.accept() {
            Ok(_) => count += 1,
            Err(_) => thread::sleep(Duration::from_millis(20)),
        }
    }
    count
}

// REQ: SBX-001
#[test]
fn sbx_001_worker_cannot_open_network_endpoints() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("建监听器");
    listener.set_nonblocking(true).expect("非阻塞");
    let loopback = listener.local_addr().expect("监听地址");

    // 正对照：沙箱外直接向 AFD 要端点、连得上本机监听器（自检会把“连通”判为不通过）；Winsock 同样连得上。
    assert_eq!(
        confine::net_self_check(loopback, Duration::from_secs(2)),
        Err(ConfineError::NetCheckFailed { os_error: None }),
        "沙箱外经 AFD 应当连通"
    );
    let stream = TcpStream::connect_timeout(&loopback, Duration::from_secs(2));
    assert!(stream.is_ok(), "沙箱外经 Winsock 应当连通：{stream:?}");
    drop(stream);
    assert!(
        drain_connections(&listener) >= 2,
        "监听器应收到两次正对照连接"
    );

    let runtime = Runtime::new("net");
    let options = Options {
        extra: vec![("SBXW_ARG1", OsString::from(loopback.to_string()))],
        ..Options::role("net")
    };
    let (lines, exit, _) = start(&runtime, &options).finish(Duration::from_secs(60));
    assert_eq!(exit.code, Some(0), "{lines:?}");

    // 固定地址：驱动拒绝（19045、26H2）或过滤平台拒绝（14393）都算通过。
    let contract = field(&lines, "afd_contract");
    assert!(
        contract == format!("{:?}", Ok::<_, ConfineError>(NetResult::AfdEndpointDenied))
            || contract == format!("{:?}", Ok::<_, ConfineError>(NetResult::AfdConnectDenied)),
        "{lines:?}"
    );
    // 回环：沙箱里绝不能连通（环回不能作自检的对照目标，规范第 4.3 节；这里只断言“没连上”）。
    assert_ne!(
        field(&lines, "afd_loopback"),
        format!(
            "{:?}",
            Err::<NetResult, _>(ConfineError::NetCheckFailed { os_error: None })
        ),
        "{lines:?}"
    );
    assert_ne!(field(&lines, "std_connect"), "ok", "{lines:?}");
    assert_ne!(field(&lines, "std_bind"), "ok", "{lines:?}");
    assert_eq!(
        drain_connections(&listener),
        0,
        "沙箱里的连接不应到达监听器"
    );
}

// REQ: SBX-001
#[test]
fn sbx_001_worker_cannot_create_child_processes() {
    // 正对照：沙箱外能启动同一个程序。
    let cmd = Path::new(&system_root()).join(r"System32\cmd.exe");
    let status = std::process::Command::new(&cmd)
        .args(["/d", "/c", "exit 0"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    assert!(
        status.is_ok_and(|status| status.success()),
        "沙箱外能启动 cmd"
    );

    let runtime = Runtime::new("spawn");
    let options = Options {
        extra: vec![("SBXW_ARG1", system_root())],
        ..Options::role("spawn")
    };
    let (lines, exit, _) = start(&runtime, &options).finish(Duration::from_secs(60));
    assert_eq!(exit.code, Some(0), "{lines:?}");
    assert_ne!(field(&lines, "spawn"), "ok", "{lines:?}");
}

// REQ: SBX-001
#[test]
fn sbx_001_probe_roots_sees_the_runtime_dir_but_not_the_system_drive() {
    let system_drive = format!(
        r"{}\",
        std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string())
    );
    let used: Vec<String> = sandbox::volume_roots()
        .expect("列卷")
        .iter()
        .map(|root| root.path.display().to_string().to_ascii_uppercase())
        .collect();
    let unused = ('D'..='Z')
        .rev()
        .map(|letter| format!(r"{letter}:\"))
        .find(|root| !used.contains(root))
        .expect("有一个没用到的盘符");

    // 正对照：沙箱外系统盘的根打得开。
    assert_eq!(
        confine::probe_roots(&[Path::new(&system_drive)]),
        vec![RootAccess::Opened]
    );

    let runtime = Runtime::new("roots");
    let roots = format!("{system_drive}|{}|{unused}", runtime.dir.display());
    let options = Options {
        extra: vec![("SBXW_ARG1", OsString::from(roots))],
        ..Options::role("roots")
    };
    let (lines, exit, _) = start(&runtime, &options).finish(Duration::from_secs(60));
    assert_eq!(exit.code, Some(0), "{lines:?}");
    assert_eq!(
        field(&lines, "roots"),
        format!(
            "{:?}",
            [RootAccess::Denied, RootAccess::Opened, RootAccess::Absent]
        ),
        "{lines:?}"
    );
}

// ======================================================================
// 结束方式与限额（规范第 6.3、6.4 节）
// ======================================================================

/// WER 会落盘的位置（同崩溃矩阵）。
fn wer_dirs() -> Vec<PathBuf> {
    let program_data = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    let mut bases = vec![program_data.join(r"Microsoft\Windows\WER")];
    let mut dirs = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        bases.push(local.join(r"Microsoft\Windows\WER"));
        dirs.push(local.join("CrashDumps"));
    }
    for base in bases {
        for sub in ["Temp", "ReportQueue", "ReportArchive"] {
            dirs.push(base.join(sub));
        }
    }
    dirs
}

/// 这些目录里（深度 2）路径含 `needle` 的条目数。
fn wer_entries_named(needle: &str) -> usize {
    fn walk(dir: &Path, depth: usize, needle: &str, count: &mut usize) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.to_string_lossy().to_lowercase().contains(needle) {
                *count += 1;
            }
            if depth > 0 && path.is_dir() {
                walk(&path, depth - 1, needle, count);
            }
        }
    }
    let needle = needle.to_lowercase();
    let mut count = 0;
    for dir in wer_dirs() {
        walk(&dir, 2, &needle, &mut count);
    }
    count
}

// REQ: SBX-005
#[test]
fn sbx_005_reserved_exit_code_ends_the_worker_without_wer() {
    let runtime = Runtime::new("exit");
    let child = start(&runtime, &Options::role("exit"));
    let (_, exit, worker) = child.finish(Duration::from_secs(60));
    assert_eq!(exit.code, Some(RESERVED_EXIT));
    assert!(!exit.killed_by_core);
    // 退出后 2 秒内既没有以它为父进程的 WerFault，也没有以它的文件名命名的 WER 报告或转储。
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        assert!(
            !sandbox::hung_wer_fault(&worker, Duration::ZERO),
            "不应拉起 WerFault"
        );
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(sandbox::reap_wer_fault(&worker), 0);
    assert_eq!(wer_entries_named(&runtime.exe_name), 0, "不应产生 WER 报告");
}

// REQ: SBX-005
#[test]
fn sbx_005_allocation_failure_exits_with_the_reserved_code_and_job_notice() {
    let runtime = Runtime::new("alloc");
    let child = start(&runtime, &Options::role("alloc"));
    let (lines, exit, worker) = child.finish(Duration::from_secs(60));
    assert_eq!(exit.code, Some(ALLOC_FAILED), "{lines:?}");
    assert!(!exit.killed_by_core);
    assert!(
        worker.memory_limit_hit(),
        "作业应发出带该进程号的内存超限通知"
    );
    assert!(!worker.cpu_limit_hit());
    assert_eq!(wer_entries_named(&runtime.exe_name), 0);
}

// REQ: SBX-005
#[test]
fn sbx_005_cpu_limit_ends_a_spinning_worker() {
    let runtime = Runtime::new("cpu");
    let child = start(
        &runtime,
        &Options {
            cpu: 1,
            ..Options::role("cpu")
        },
    );
    let started = Instant::now();
    let (_, exit, worker) = child.finish(Duration::from_secs(60));
    assert!(!exit.killed_by_core, "{exit:?}");
    assert!(worker.cpu_limit_hit(), "作业应发出 CPU 时间超限通知");
    assert!(!worker.memory_limit_hit());
    assert!(started.elapsed() < Duration::from_secs(60));
}

// REQ: SBX-005
#[test]
fn sbx_005_kill_handle_and_drop_end_a_waiting_worker() {
    let runtime = Runtime::new("kill");
    let mut child = start(&runtime, &Options::role("wait"));
    assert_eq!(child.expect_line("ready", Duration::from_secs(30)), "1");
    assert_eq!(
        child
            .worker
            .wait_timeout(Duration::from_millis(200))
            .expect("等待"),
        None
    );
    let handle = child.worker.kill_handle();
    let killer = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        handle.kill();
        handle
    });
    let exit = child
        .worker
        .wait_timeout(Duration::from_secs(20))
        .expect("等待")
        .expect("被强杀后结束");
    assert!(exit.killed_by_core);
    assert_eq!(
        child.worker.wait_timeout(Duration::ZERO).expect("再查"),
        Some(exit)
    );
    let handle = killer.join().expect("强杀线程");
    drop(child);
    // 回收之后再杀是空操作。
    handle.kill();

    // Drop 强杀：标准输出随之读到结束。
    let mut child = start(&runtime, &Options::role("wait"));
    assert_eq!(child.expect_line("ready", Duration::from_secs(30)), "1");
    let stdin = child.stdin.take();
    let started = Instant::now();
    drop(child.worker);
    let ended = child.lines.recv_timeout(Duration::from_secs(15));
    assert_eq!(
        ended,
        Err(RecvTimeoutError::Disconnected),
        "Drop 之后标准输出应读到结束"
    );
    assert!(started.elapsed() < Duration::from_secs(15));
    drop(stdin);
}

// ======================================================================
// WER 排除登记与机器级转储配置（规范第 3.6、15.1 节）
// ======================================================================

const EXCLUDED_KEY: &str =
    r"HKCU\Software\Microsoft\Windows\Windows Error Reporting\ExcludedApplications";

fn excluded_key_exists() -> bool {
    std::process::Command::new("reg")
        .args(["query", EXCLUDED_KEY])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// 结束（含失败路径）时撤销测试专用的登记，并把键的有无恢复成开始时的样子。
struct RegistryRestore {
    names: Vec<String>,
    key_existed: bool,
}

impl Drop for RegistryRestore {
    fn drop(&mut self) {
        let names: Vec<&str> = self.names.iter().map(String::as_str).collect();
        let _ = sandbox::unregister_wer_exclusion(&names);
        if self.key_existed && !excluded_key_exists() {
            let _ = std::process::Command::new("reg")
                .args(["add", EXCLUDED_KEY, "/f"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
}

// REQ: SBX-002
#[test]
fn sbx_002_wer_exclusion_round_trip_restores_the_registry() {
    let stamp = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    );
    let first = format!("clairmap-sbxw-test-a-{stamp}.exe");
    let second = format!("clairmap-sbxw-test-b-{stamp}.exe");
    let real_before =
        sandbox::wer_exclusion_status(&["clairmap-worker.exe"]).expect("读回真实名字");
    let restore = RegistryRestore {
        names: vec![first.clone(), second.clone()],
        key_existed: excluded_key_exists(),
    };

    assert_eq!(
        sandbox::wer_exclusion_status(&[&first]).expect("读回"),
        vec![(first.clone(), false)]
    );
    assert_eq!(
        sandbox::register_wer_exclusion(&[&first]).expect("登记"),
        RegisterOutcome::Created
    );
    assert_eq!(
        sandbox::wer_exclusion_status(&[&first]).expect("读回"),
        vec![(first.clone(), true)]
    );
    assert_eq!(
        sandbox::register_wer_exclusion(&[&first]).expect("再登记"),
        RegisterOutcome::Exists
    );
    assert_eq!(
        sandbox::register_wer_exclusion(&[&first, &second]).expect("补齐"),
        RegisterOutcome::Repaired
    );
    assert_eq!(
        sandbox::unregister_wer_exclusion(&[&first, &second]).expect("撤销"),
        2
    );
    assert_eq!(
        sandbox::unregister_wer_exclusion(&[&first]).expect("再撤销"),
        0,
        "本来就没有的不算错误"
    );
    assert_eq!(
        sandbox::wer_exclusion_status(&[&first, &second]).expect("读回"),
        vec![(first.clone(), false), (second.clone(), false)]
    );
    // 真实的 worker 文件名不受影响。
    assert_eq!(
        sandbox::wer_exclusion_status(&["clairmap-worker.exe"]).expect("读回真实名字"),
        real_before
    );
    let key_existed = restore.key_existed;
    drop(restore);
    assert_eq!(excluded_key_exists(), key_existed, "键的有无恢复原状");
}

// REQ: SBX-002
#[test]
fn sbx_002_machine_dump_config_reads_every_item() {
    let config = sandbox::machine_dump_config(&["clairmap-worker.exe"]);
    assert!(
        matches!(config.local_dumps_global, Observed::Value(_)),
        "{config:?}"
    );
    assert_eq!(config.local_dumps_per_exe.len(), 1);
    assert!(matches!(
        config.local_dumps_per_exe[0].1,
        Observed::Value(_)
    ));
    assert!(
        matches!(config.aedebug_64, Observed::Value(_)),
        "{config:?}"
    );
    assert!(
        matches!(config.aedebug_32, Observed::Value(_)),
        "{config:?}"
    );
    assert!(
        matches!(config.wer_policy_present, Observed::Value(_)),
        "{config:?}"
    );
}

// ======================================================================
// 卷与 runtime 子目录（规范第 3.3、3.8 节）
// ======================================================================

// REQ: SBX-001
#[test]
fn sbx_001_volume_roots_list_the_system_drive_with_its_file_system() {
    let system_drive = format!(
        r"{}\",
        std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string())
    );
    let roots = sandbox::volume_roots().expect("列卷");
    let system = roots
        .iter()
        .find(|root| {
            root.path
                .display()
                .to_string()
                .eq_ignore_ascii_case(&system_drive)
        })
        .unwrap_or_else(|| panic!("系统盘不在列表里：{roots:?}"));
    assert_eq!(system.fs_name, Observed::Value("NTFS".to_string()));
    assert_eq!(system.persistent_acls, Observed::Value(true));

    let temp = std::env::temp_dir();
    let root = sandbox::volume_root_of(&temp).expect("临时目录所在卷");
    let expected = temp
        .components()
        .next()
        .map(|prefix| format!(r"{}\", prefix.as_os_str().to_string_lossy()))
        .expect("盘符");
    assert!(
        root.display().to_string().eq_ignore_ascii_case(&expected),
        "{root:?} 与 {expected}"
    );
    assert!(sandbox::volume_root_of(&temp.join("clairmap-sbxw-no-such-dir")).is_err());
}

// REQ: SBX-001
#[test]
fn sbx_001_runtime_dir_status_before_and_after_grant() {
    let dir = Scratch::new("sbxw-runtime-acl");
    let runtime = dir.path().join("runtime");
    std::fs::create_dir(&runtime).expect("建 runtime");
    let before = sandbox::runtime_dir_status(&runtime, CAPABILITY);
    assert_eq!(before.capability_read, Observed::Value(false));
    assert_eq!(before.granted_on_ancestor, Observed::Value(false));

    sandbox::grant_runtime_dir(&runtime, CAPABILITY).expect("授权");
    sandbox::grant_runtime_dir(&runtime, CAPABILITY).expect("再授权（幂等）");
    let after = sandbox::runtime_dir_status(&runtime, CAPABILITY);
    assert_eq!(after.capability_read, Observed::Value(true));
    assert_eq!(after.restricted_read, Observed::Value(true));
    assert_eq!(after.granted_on_ancestor, Observed::Value(false));
    // 子目录继承授权，上级目录不受影响。
    let parent = sandbox::runtime_dir_status(dir.path(), CAPABILITY);
    assert_eq!(parent.capability_read, Observed::Value(false));
    let nested = runtime.join("nested");
    std::fs::create_dir(&nested).expect("建子目录");
    assert_eq!(
        sandbox::runtime_dir_status(&nested, CAPABILITY).granted_on_ancestor,
        Observed::Value(true)
    );
    assert!(sandbox::grant_runtime_dir(&dir.path().join("missing"), CAPABILITY).is_err());
}

// REQ: SBX-002
#[test]
fn sbx_002_probe_reports_lowbox_and_lpac_on_this_machine() {
    let probe = sandbox::probe();
    let windows = probe.windows.expect("Windows 部分");
    assert_eq!(windows.lowbox_api, Observed::Value(true));
    assert_eq!(windows.lpac, Observed::Value(true));
    assert!(matches!(windows.derive_capability_api, Observed::Value(_)));
    assert!(matches!(windows.mitigation_form, Observed::Value(_)));
    assert!(matches!(windows.admin_enabled, Observed::Value(_)));
}
