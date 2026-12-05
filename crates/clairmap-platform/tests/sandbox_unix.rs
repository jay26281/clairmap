//! Linux 沙箱启动的集成测试（SBX-001、SBX-003、SBX-004、SBX-005；规范第 4.5、4.6、4.10、4.11、6.3、6.4 节）。
//!
//! # 以测试程序自身再执行作为 worker
//!
//! 父测试用 `current_exe --exact child_entry --nocapture` 再启动本程序并设置环境变量
//! `CLAIRMAP_PLATFORM_SANDBOX_CHILD_MODE`，`child_entry` 据此扮演 worker（与 `harden.rs` 的做法相同）。
//! 测试框架为每个测试都起一个线程（`--test-threads=1` 也一样），所以经它再执行的 worker 线程数为 2：锁死要求线程数为 1
//! （规范第 4.6 节第 3 步），锁死的顺利路径因此放在 `sandbox_unix.rs` 的单元测试里（那里有一个只在 `cfg(test)` 下
//! 存在、在 `main` 之前运行的入口）；这里用它证明“锁死前建了线程就不发 hello”的反面。
//!
//! # 全局分配器
//!
//! 测试程序用 [`ReservedExitAlloc`] 作全局分配器：分配失败以 `alloc_failed` 保留退出码结束（规范第 6.4 节），
//! worker 模式里的内存超限据此自报（本文件用 77 这个编号，正式编号由契约登记）。
//!
//! # 静态构建与老内核
//!
//! 可以按 `--target x86_64-unknown-linux-musl` 构建成静态程序单独运行：不依赖仓库路径，worker 都是本程序自己。
//! 内核不支持的特性经 [`sandbox::probe`] 探测后走退路并如实打印，不当作失败；只在 `build_filters` 仍返回
//! “不支持”（L2 轨道尚未并入）时跳过的测试会打印原因。
#![cfg(target_os = "linux")]

mod common;

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use clairmap_platform::sandbox::confine::{self, ConfineError, LockSpec, ReservedExitAlloc};
use clairmap_platform::sandbox::{self, LaunchError, LaunchSpec, Observed, Sandboxed, WorkerPipes};
use common::Scratch;

const CHILD_MODE: &str = "CLAIRMAP_PLATFORM_SANDBOX_CHILD_MODE";
const RUNTIME_DIR_VAR: &str = "CLAIRMAP_PLATFORM_SANDBOX_RUNTIME_DIR";
const ALLOC_FAILED_EXIT: i32 = 77;
const RESERVED_EXIT: i32 = 73;
const PREFIX: &str = "SBX ";
const NET_CHECK_TARGET: &str = "192.0.2.1:9";
/// 再执行本程序时给测试框架的固定参数：只跑 `child_entry`、单线程模式、不捕获输出。
const HARNESS_ARGS: [&str; 4] = ["--exact", "child_entry", "--test-threads=1", "--nocapture"];

#[global_allocator]
static ALLOCATOR: ReservedExitAlloc = ReservedExitAlloc::new(ALLOC_FAILED_EXIT);

// ======================================================================
// worker 一侧：本程序的再执行实例
// ======================================================================

/// worker 入口：没有环境变量时什么也不做（正常的测试运行里它是个空测试）。
#[test]
fn child_entry() {
    let Ok(mode) = std::env::var(CHILD_MODE) else {
        return;
    };
    let runtime = std::env::var_os(RUNTIME_DIR_VAR).unwrap_or_default();
    // 测试框架在 `--nocapture` 下会先输出 `test child_entry ... ` 而不换行，先换行才能让后面的行独立成行。
    println!();
    let code = match mode.as_str() {
        "exit0" => worker_exit0(),
        "info" => worker_info(),
        "sleep" => worker_sleep(),
        "abort" => worker_abort(),
        "exit_reserved" => worker_exit_reserved(),
        "alloc_hog" => worker_alloc_hog(),
        "cpu_hog" => worker_cpu_hog(),
        "liar" => worker_liar(runtime),
        "lockdown" => worker_lockdown(runtime),
        "fdleak" => worker_fdleak(),
        "kcore" => worker_kcore(runtime),
        other => panic!("未知的 worker 模式 {other}"),
    };
    std::process::exit(code)
}

/// 从 `/proc/self/environ` 读环境变量（含模式与目录两项），字节原样给出。
fn proc_environ() -> Vec<(Vec<u8>, Vec<u8>)> {
    fs::read("/proc/self/environ")
        .unwrap_or_default()
        .split(|&byte| byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| match entry.iter().position(|&byte| byte == b'=') {
            Some(equal) => (entry[..equal].to_vec(), entry[equal + 1..].to_vec()),
            None => (entry.to_vec(), Vec::new()),
        })
        .collect()
}

fn proc_self(name: &str) -> Vec<u8> {
    fs::read(format!("/proc/self/{name}")).unwrap_or_default()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn emit(line: impl AsRef<str>) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{PREFIX}{}", line.as_ref());
    let _ = stdout.flush();
}

fn errno_text<T>(result: &std::io::Result<T>) -> String {
    match result {
        Ok(_) => "ok".to_string(),
        Err(error) => format!("errno={}", error.raw_os_error().unwrap_or(-1)),
    }
}

fn self_stat_fields() -> (String, String, String, String) {
    // `/proc/self/stat`：pid (comm) state ppid pgrp session tty_nr …；comm 里可能有空格与括号，从最后一个 ')' 之后算。
    let stat = String::from_utf8_lossy(&proc_self("stat")).into_owned();
    let rest = stat
        .rsplit_once(')')
        .map(|(_, rest)| rest)
        .unwrap_or_default();
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let field = |index: usize| fields.get(index).copied().unwrap_or("?").to_string();
    (field(1), field(2), field(3), field(4))
}

fn self_pid() -> u32 {
    String::from_utf8_lossy(&proc_self("stat"))
        .split('(')
        .next()
        .unwrap_or_default()
        .trim()
        .parse()
        .unwrap_or(0)
}

fn emit_limits() {
    for line in String::from_utf8_lossy(&proc_self("limits")).lines() {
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
        emit(format!("LIMIT {key} {value}"));
    }
}

fn worker_exit0() -> i32 {
    emit("READY");
    0
}

/// 把 worker 看到的启动卫生（H）读出来：fd、环境、参数、工作目录、会话、限额、状态字段。
fn worker_info() -> i32 {
    match confine::list_fds() {
        Ok(list) => emit(format!(
            "FDS {}",
            list.fds
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(",")
        )),
        Err(error) => emit(format!("FDS error {error:?}")),
    }
    for (name, value) in proc_environ() {
        emit(format!("ENV {}:{}", hex(&name), hex(&value)));
    }
    for arg in proc_self("cmdline")
        .split(|&byte| byte == 0)
        .filter(|arg| !arg.is_empty())
    {
        emit(format!("ARGV {}", hex(arg)));
    }
    match std::env::current_dir() {
        Ok(cwd) => emit(format!("CWD {}", hex(cwd.as_os_str().as_bytes()))),
        Err(error) => emit(format!("CWD error {error:?}")),
    }
    let (ppid, pgrp, session, tty) = self_stat_fields();
    emit(format!("PID {}", self_pid()));
    emit(format!("PPID {ppid}"));
    emit(format!("PGID {pgrp}"));
    emit(format!("SID {session}"));
    emit(format!("TTY {tty}"));
    // fd 数限额：一直打开 /dev/null 直到失败，数成功个数（0、1、2 已占用）。
    let mut opened = 0;
    let mut holders = Vec::new();
    while let Ok(file) = File::open("/dev/null") {
        holders.push(file);
        opened += 1;
        if opened > 10_000 {
            break;
        }
    }
    emit(format!("NOFILE {opened}"));
    drop(holders);
    emit_limits();
    for line in String::from_utf8_lossy(&proc_self("status")).lines() {
        if line.starts_with("Seccomp")
            || line.starts_with("NoNewPrivs")
            || line.starts_with("Threads")
        {
            emit(format!("STATUS {line}"));
        }
    }
    0
}

fn worker_sleep() -> i32 {
    let _ = confine::first_line();
    emit("READY");
    std::thread::sleep(Duration::from_secs(60));
    0
}

fn worker_abort() -> i32 {
    let _ = confine::first_line();
    emit("READY");
    std::process::abort()
}

fn worker_exit_reserved() -> i32 {
    let _ = confine::first_line();
    emit("READY");
    confine::exit_reserved(RESERVED_EXIT)
}

/// 逐块分配 32 MiB（不触碰页面）共 2 GiB：限额低于它就在某一块上分配失败，分配器以保留退出码结束。
fn worker_alloc_hog() -> i32 {
    let _ = confine::first_line();
    emit("READY");
    let mut chunks: Vec<Vec<u8>> = Vec::new();
    for _ in 0..64 {
        chunks.push(vec![0u8; 32 << 20]);
    }
    emit(format!("HOG done {}", chunks.len()));
    0
}

fn worker_cpu_hog() -> i32 {
    let _ = confine::first_line();
    emit("READY");
    loop {
        std::hint::spin_loop();
    }
}

/// 谎报“已锁死”：实际什么都没施加。
fn worker_liar(_runtime: OsString) -> i32 {
    let _ = confine::first_line();
    emit("HELLO self_applied=landlock,seccomp landlock_abi=4 net_check=socket_denied");
    std::thread::sleep(Duration::from_secs(60));
    0
}

/// 规范第 4.6 节的完整序列：第一行加固、列 fd、锁死、三项自检，再逐项试探沙箱边界，然后停留（核心在外部读回）。
fn worker_lockdown(runtime: OsString) -> i32 {
    let runtime = PathBuf::from(runtime);
    let hardening = confine::first_line();
    emit(format!("FIRST_LINE {hardening:?}"));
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
            emit(format!("SKIP list_fds failed: {error:?}"));
            return 0;
        }
    };
    let spec = LockSpec {
        runtime_dir: &runtime,
        read_files: &[Path::new("/dev/null"), Path::new("/dev/urandom")],
        lockable: true,
    };
    let locked = match confine::lock_down(&spec) {
        Ok(locked) => locked,
        // 测试框架的线程还在：锁死前线程数为 2，不发 hello（规范第 4.6 节第 3 步）。
        Err(error @ ConfineError::MultiThreaded { .. }) => {
            emit(format!("MULTITHREADED {error:?}"));
            return 0;
        }
        Err(error) => {
            emit(format!("LOCK error {error:?}"));
            return 0;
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
    emit(format!("FDCHECK {:?}", confine::fd_self_check(&fds)));
    emit(format!("PATHCHECK {:?}", confine::path_self_check(&spec)));
    let target: std::net::SocketAddr = NET_CHECK_TARGET.parse().expect("固定地址");
    emit(format!(
        "NET {:?}",
        confine::net_self_check(target, Duration::from_secs(1))
    ));
    // 逐项试探：每个断言都有一条沙箱外的正对照（见 sbx_003_self_checks_outside_a_sandbox_are_positive_controls）。
    emit(format!(
        "OPEN_OUTSIDE {}",
        errno_text(&File::open("/etc/passwd"))
    ));
    emit(format!(
        "WRITE_DEV {}",
        errno_text(&fs::OpenOptions::new().write(true).open("/dev/null"))
    ));
    emit(format!(
        "WRITE_RUNTIME {}",
        errno_text(
            &fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(runtime.join("probe.txt"))
        )
    ));
    emit(format!(
        "SOCK_UNIX {:?}",
        std::os::unix::net::UnixStream::pair()
            .err()
            .map(|error| error.raw_os_error())
    ));
    emit(format!(
        "SOCK_INET {:?}",
        std::net::TcpListener::bind("127.0.0.1:0")
            .err()
            .map(|error| error.raw_os_error())
    ));
    std::thread::sleep(Duration::from_secs(60));
    0
}

/// 故意让 fd 200（套接字）与 1023（可写文件）留着，再加一个目录 fd：自检必须逐个发现。
fn worker_fdleak() -> i32 {
    // 先记下一进来就开着的编号（0、1、2 之外的）：那是从上级继承来的，不是这里故意留的。GitHub 的托管运行器
    // 会把自己的描述符漏给它起的进程（实测是 fd 142，测试进程用标准库起这个子进程时原样带了过来）；自检按升序报第一个，
    // 不滤掉的话报的就是它。产品的启动路径不受影响：worker 由 `clairmap-platform` 的启动模块起，只留 0、1、2。
    let inherited: Vec<i32> = confine::list_fds()
        .expect("列 fd")
        .fds
        .into_iter()
        .filter(|fd| *fd > 2)
        .collect();
    emit(format!("INHERITED {inherited:?}"));
    if inherited.iter().any(|fd| *fd >= 200) {
        emit(format!(
            "SKIP 继承来的描述符占了 200 及以上的编号，排不出 200 与 1023：{inherited:?}"
        ));
        return 0;
    }
    let exe = fs::read_link("/proc/self/exe").expect("自身路径");
    let mut holders: Vec<File> = Vec::new();
    // 占住编号直到 `target`：描述符按最低空闲编号分配。
    let mut occupy = |target: i32| -> Result<(), std::io::Error> {
        loop {
            use std::os::fd::AsRawFd;
            let file = File::open(&exe)?;
            let fd = file.as_raw_fd();
            holders.push(file);
            if fd >= target {
                return Ok(());
            }
        }
    };
    if let Err(error) = occupy(199) {
        emit(format!("SKIP 软限额太低，占不到 fd 199：{error:?}"));
        return 0;
    }
    let pair = match std::os::unix::net::UnixStream::pair() {
        Ok(pair) => pair,
        Err(error) => {
            emit(format!("SKIP 建套接字失败：{error:?}"));
            return 0;
        }
    };
    let scratch = PathBuf::from(
        proc_environ()
            .iter()
            .find(|(name, _)| name == RUNTIME_DIR_VAR.as_bytes())
            .map(|(_, value)| String::from_utf8_lossy(value).into_owned())
            .unwrap_or_else(|| "/tmp".to_string()),
    );
    let _ = occupy(1022);
    let writable = match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(scratch.join("leak.txt"))
    {
        Ok(file) => file,
        Err(error) => {
            emit(format!("SKIP 占不到 fd 1023：{error:?}"));
            return 0;
        }
    };
    // 给列 fd 留出一个编号：软限额恰为 1024 时 0–1023 已经占满，`list_fds` 打开 `/proc/self/fd` 会得到 EMFILE
    // （Ubuntu 24.04、Debian 13 的缺省限额下实测）。放掉最后占的那个（编号在 200 之上），不影响后面按最低空闲编号复用 200。
    drop(holders.pop());
    let mut list = confine::list_fds().expect("列 fd");
    list.fds.retain(|fd| !inherited.contains(fd));
    let has = |fd: i32| list.fds.contains(&fd);
    emit(format!(
        "FDS has200={} has1023={} count={}",
        has(200),
        has(1023),
        list.fds.len()
    ));
    emit(format!(
        "CHECK socket200 {:?}",
        confine::fd_self_check(&list)
    ));
    drop(pair);
    emit(format!(
        "CHECK writable1023 {:?}",
        confine::fd_self_check(&list)
    ));
    drop(writable);
    let directory = File::open("/").expect("目录 fd");
    emit(format!(
        "CHECK dir_reusing_a_closed_number {:?}",
        confine::fd_self_check(&list)
    ));
    drop(directory);
    drop(holders);
    emit(format!("CHECK clean {:?}", confine::fd_self_check(&list)));
    let _ = fs::remove_file(scratch.join("leak.txt"));
    0
}

/// 扮演“核心”：启动一个守规矩的 worker，报告它的进程号，然后停留等着被强杀。
fn worker_kcore(runtime: OsString) -> i32 {
    let exe = fs::read_link("/proc/self/exe").expect("自身路径");
    let runtime = PathBuf::from(runtime);
    let env = [
        (CHILD_MODE, OsStr::new("sleep")),
        (RUNTIME_DIR_VAR, runtime.as_os_str()),
    ];
    let spec = LaunchSpec {
        exe: &exe,
        runtime_dir: &runtime,
        args: &HARNESS_ARGS,
        env: &env,
        memory_bytes: 256 << 20,
        cpu_secs: 60,
        capability_name: "clairmapRuntime",
        container_prefix: "clairmap",
        mitigations_off: &[],
        microsoft_signed_only: false,
    };
    match sandbox::launch(&spec) {
        Ok(worker) => {
            emit(format!("KCORE worker={}", worker.pid()));
            // 留住 worker（`Drop` 会强杀并回收），等监督者强杀本进程：worker 只能靠父进程死亡信号跟着走。
            std::thread::sleep(Duration::from_secs(120));
            drop(worker);
            0
        }
        Err(error) => {
            emit(format!("KCORE error {error:?}"));
            1
        }
    }
}

// ======================================================================
// 核心一侧：小工具
// ======================================================================

fn current_exe() -> PathBuf {
    std::env::current_exe().expect("测试程序路径")
}

/// 经真正的 `launch` 启动本程序的一个 worker 模式：参数是 [`HARNESS_ARGS`]，环境只有这里给出的变量加模式与目录两项。
fn launch(
    mode: &str,
    runtime: &Path,
    mut env: Vec<(String, OsString)>,
    memory_bytes: u64,
    cpu_secs: u64,
) -> Sandboxed {
    env.push((CHILD_MODE.to_string(), OsString::from(mode)));
    if !env.iter().any(|(name, _)| name == RUNTIME_DIR_VAR) {
        env.push((
            RUNTIME_DIR_VAR.to_string(),
            runtime.as_os_str().to_os_string(),
        ));
    }
    let env: Vec<(&str, &OsStr)> = env
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_os_str()))
        .collect();
    let exe = current_exe();
    let spec = LaunchSpec {
        exe: &exe,
        runtime_dir: runtime,
        args: &HARNESS_ARGS,
        env: &env,
        memory_bytes,
        cpu_secs,
        capability_name: "clairmapRuntime",
        container_prefix: "clairmap",
        mitigations_off: &[],
        microsoft_signed_only: false,
    };
    sandbox::launch(&spec).unwrap_or_else(|error| panic!("启动 worker（{mode}）：{error}"))
}

/// 在另一个线程里逐行读一根管道，按前序取行（带超时）。
struct Lines {
    receiver: Receiver<String>,
}

impl Lines {
    fn spawn(file: File) -> Self {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(file).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Self { receiver }
    }

    fn wait_prefix(&self, prefix: &str, timeout: Duration) -> Option<String> {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            match self.receiver.recv_timeout(remaining) {
                Ok(line) => {
                    if let Some(rest) = line.strip_prefix(prefix) {
                        return Some(rest.to_string());
                    }
                }
                Err(_) => return None,
            }
        }
    }
}

/// 把一根管道读到结束（在另一个线程里），返回接收全部行的通道。
fn collect_stdout(file: File) -> Receiver<Vec<String>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let lines: Vec<String> = BufReader::new(file).lines().map_while(Result::ok).collect();
        let _ = sender.send(lines);
    });
    receiver
}

/// 始终读取并丢弃标准错误（红线 1：标准错误只计字节数）。
fn drain_stderr(stderr: File) -> JoinHandle<usize> {
    thread::spawn(move || {
        let mut stderr = stderr;
        let mut total = 0;
        let mut buffer = [0u8; 4096];
        while let Ok(read) = std::io::Read::read(&mut stderr, &mut buffer) {
            if read == 0 {
                break;
            }
            total += read;
        }
        total
    })
}

/// 进程是否已消失：`/proc/<pid>` 不在了，或已是僵尸（不能再运行，等 init 回收）。返回（是否消失，用时）。
fn wait_gone(pid: u32, limit: Duration) -> (bool, Duration) {
    let started = Instant::now();
    loop {
        let path = format!("/proc/{pid}/status");
        match fs::read_to_string(&path) {
            Err(_) => return (true, started.elapsed()),
            Ok(status) => {
                if status.lines().any(|line| line.starts_with("State:\tZ")) {
                    return (true, started.elapsed());
                }
            }
        }
        if started.elapsed() >= limit {
            return (false, started.elapsed());
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn proc_state(pid: u32) -> String {
    fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find(|line| line.starts_with("State:") || line.starts_with("PPid:"))
                .map(str::to_string)
        })
        .unwrap_or_else(|| "<gone>".to_string())
}

/// `info` 模式的 worker 打印出来的启动卫生。
#[derive(Debug, Default)]
struct Info {
    fds: Vec<i32>,
    env: BTreeMap<Vec<u8>, Vec<u8>>,
    argv: Vec<Vec<u8>>,
    cwd: Vec<u8>,
    pid: u32,
    ppid: u32,
    pgid: u32,
    sid: u32,
    tty: u32,
    nofile: usize,
    limits: BTreeMap<String, String>,
    status: BTreeMap<String, String>,
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap_or(0))
        .collect()
}

impl Info {
    fn parse(lines: &[String]) -> Self {
        let mut info = Self::default();
        for line in lines {
            let Some(rest) = line.strip_prefix(PREFIX) else {
                continue;
            };
            let Some((key, value)) = rest.split_once(' ') else {
                continue;
            };
            match key {
                "FDS" => {
                    info.fds = value
                        .split(',')
                        .map(|fd| fd.parse().unwrap_or(-1))
                        .collect()
                }
                "ENV" => {
                    let (name, value) = value.split_once(':').unwrap_or_default();
                    info.env.insert(unhex(name), unhex(value));
                }
                "ARGV" => info.argv.push(unhex(value)),
                "CWD" => info.cwd = unhex(value),
                "PID" => info.pid = value.parse().unwrap_or(0),
                "PPID" => info.ppid = value.parse().unwrap_or(0),
                "PGID" => info.pgid = value.parse().unwrap_or(0),
                "SID" => info.sid = value.parse().unwrap_or(0),
                "TTY" => info.tty = value.parse().unwrap_or(0),
                "NOFILE" => info.nofile = value.parse().unwrap_or(0),
                "LIMIT" => {
                    let (name, value) = value.split_once(' ').unwrap_or_default();
                    info.limits.insert(name.to_string(), value.to_string());
                }
                "STATUS" => {
                    let (name, value) = value.split_once(':').unwrap_or_default();
                    info.status
                        .insert(name.to_string(), value.trim().to_string());
                }
                _ => {}
            }
        }
        info
    }
}

/// 一次 `launch` 加上它读标准输出的线程；取出的标准输入立即关掉（worker 读到结束），标准错误始终排空。
struct Running {
    sandboxed: Sandboxed,
    lines: Lines,
    stderr: JoinHandle<usize>,
    pid: u32,
}

fn start(mode: &str, runtime: &Path, memory_bytes: u64, cpu_secs: u64) -> Running {
    let mut sandboxed = launch(mode, runtime, vec![], memory_bytes, cpu_secs);
    let WorkerPipes {
        stdin,
        stdout,
        stderr,
    } = sandboxed.take_stdio().expect("第一次取到管道");
    drop(stdin);
    let pid = sandboxed.pid();
    Running {
        sandboxed,
        lines: Lines::spawn(stdout),
        stderr: drain_stderr(stderr),
        pid,
    }
}

impl Running {
    fn wait_end(&mut self, timeout: Duration) -> clairmap_platform::sandbox::ExitInfo {
        self.sandboxed
            .wait_timeout(timeout)
            .expect("等待 worker")
            .unwrap_or_else(|| panic!("worker 应在 {timeout:?} 内结束"))
    }

    fn kill_and_wait(&mut self) -> clairmap_platform::sandbox::ExitInfo {
        self.sandboxed.kill();
        self.wait_end(Duration::from_secs(20))
    }
}

// ======================================================================
// 核心一侧：测试
// ======================================================================

// REQ: SBX-003
#[test]
fn sbx_003_launch_hands_the_worker_three_pipes_a_clean_environment_fixed_args_and_limits() {
    let scratch = Scratch::new("sandbox-unix-info");
    let runtime = scratch.path();
    let exe = current_exe();
    // 非 UTF-8 的环境变量值（Linux 上路径不一定合法 UTF-8）必须原样到达。
    let canary = OsString::from_vec(vec![0xff, 0xfe, b'x']);
    let env = vec![
        ("PATH".to_string(), runtime.as_os_str().to_os_string()),
        ("LC_ALL".to_string(), OsString::from("C.UTF-8")),
        ("CLAIRMAP_CANARY".to_string(), canary.clone()),
    ];
    let mut worker = launch("info", runtime, env, 256 << 20, 17);
    assert!(worker.pid() > 0);
    let WorkerPipes {
        stdin,
        stdout,
        stderr,
    } = worker.take_stdio().expect("管道");
    assert!(worker.take_stdio().is_none(), "管道只能取一次");
    drop(stdin);
    let drain = drain_stderr(stderr);
    let lines = collect_stdout(stdout);
    let exit = worker
        .wait_timeout(Duration::from_secs(20))
        .expect("等待")
        .expect("已结束");
    assert_eq!(exit.code, Some(0), "{exit:?}");
    assert!(exit.signal.is_none() && !exit.killed_by_core, "{exit:?}");
    assert!(
        exit.peak_memory.is_some_and(|peak| peak > 0),
        "wait4 的 ru_maxrss 应取到：{exit:?}"
    );
    let raw_lines = lines.recv().expect("标准输出读到结束");
    let info = Info::parse(&raw_lines);
    assert_eq!(
        info.fds,
        vec![0, 1, 2],
        "只有三根管道；原始输出：{raw_lines:?}"
    );
    assert!(drain.join().is_ok());
    // 环境：只有给出的三个变量加模式与目录两项，核心环境里的变量（PATH、HOME 等）一个都不在。
    let expected_env = BTreeMap::from([
        (b"PATH".to_vec(), runtime.as_os_str().as_bytes().to_vec()),
        (b"LC_ALL".to_vec(), b"C.UTF-8".to_vec()),
        (
            b"CLAIRMAP_CANARY".to_vec(),
            canary.as_os_str().as_bytes().to_vec(),
        ),
        (CHILD_MODE.as_bytes().to_vec(), b"info".to_vec()),
        (
            RUNTIME_DIR_VAR.as_bytes().to_vec(),
            runtime.as_os_str().as_bytes().to_vec(),
        ),
    ]);
    assert_eq!(info.env, expected_env, "环境块只含给定的变量");
    // 参数：argv[0] 是可执行文件路径，后面只有固定参数。
    let expected_argv: Vec<Vec<u8>> = std::iter::once(exe.as_os_str().as_bytes().to_vec())
        .chain(HARNESS_ARGS.iter().map(|arg| arg.as_bytes().to_vec()))
        .collect();
    assert_eq!(
        info.argv, expected_argv,
        "命令行只有可执行文件路径与固定参数"
    );
    assert_eq!(
        info.cwd,
        runtime.as_os_str().as_bytes(),
        "工作目录是 runtime 子目录"
    );
    // 会话：setsid 之后自己是会话首进程与进程组组长，没有控制终端；父进程是核心。
    assert_eq!(info.sid, info.pid);
    assert_eq!(info.pgid, info.pid);
    assert_eq!(info.tty, 0);
    assert_eq!(info.ppid, std::process::id());
    // 限额：fd 数 64（已占用 0、1、2，所以还能打开 61 个）、核心转储 0、文件大小 0、CPU 等于给定值、
    // 内存按能力探测选数据段或地址空间限额。
    assert_eq!(info.nofile, 61);
    assert_eq!(info.limits["nofile"], "64 64");
    assert_eq!(info.limits["core"], "0 0");
    assert_eq!(info.limits["fsize"], "0 0");
    assert_eq!(info.limits["cpu"], "17 17");
    let probe = sandbox::probe();
    let covers = probe.linux.expect("Linux 部分").data_rlimit_covers_mmap;
    match covers {
        Observed::Value(true) => assert_eq!(info.limits["data"], "268435456 268435456"),
        Observed::Value(false) => assert_eq!(info.limits["as"], "268435456 268435456"),
        other => panic!("数据段限额是否管 mmap 没测出来：{other:?}"),
    }
    // 状态字段：no_new_privs 由核心在 exec 前设好；worker 还没锁死，所以过滤模式是 0（线程数是测试框架的 2）。
    assert_eq!(info.status["Seccomp"], "0");
    assert_eq!(info.status["NoNewPrivs"], "1");
    eprintln!("SBX 测试框架下 worker 的线程数：{}", info.status["Threads"]);
}

// REQ: SBX-003
#[test]
fn sbx_003_exit_code_and_signal_are_reported() {
    let scratch = Scratch::new("sandbox-unix-exit");
    let mut worker = launch("exit0", scratch.path(), vec![], 256 << 20, 60);
    let exit = worker
        .wait_timeout(Duration::from_secs(20))
        .expect("等待")
        .expect("已结束");
    assert_eq!(exit.code, Some(0));
    assert_eq!(exit.signal, None);
    assert!(!exit.killed_by_core && !worker.cpu_limit_hit());
    // 结束之后再等返回同一个结果；强杀是空操作。
    assert_eq!(
        worker.wait_timeout(Duration::ZERO).expect("再查"),
        Some(exit)
    );
    worker.kill();

    let mut worker = launch("abort", scratch.path(), vec![], 256 << 20, 60);
    let exit = worker
        .wait_timeout(Duration::from_secs(20))
        .expect("等待")
        .expect("已结束");
    assert_eq!(exit.signal, Some(6), "SIGABRT：{exit:?}");
    assert_eq!(exit.code, None);
    assert!(!exit.killed_by_core && !worker.cpu_limit_hit());
}

// REQ: SBX-005
#[test]
fn sbx_005_wait_timeout_then_kill_reports_sigkill_by_the_core() {
    let scratch = Scratch::new("sandbox-unix-kill");
    let mut running = start("sleep", scratch.path(), 256 << 20, 60);
    assert_eq!(
        running
            .sandboxed
            .wait_timeout(Duration::ZERO)
            .expect("只查一次"),
        None
    );
    let started = Instant::now();
    assert_eq!(
        running
            .sandboxed
            .wait_timeout(Duration::from_millis(200))
            .expect("等待"),
        None,
        "还在运行时应超时"
    );
    assert!(started.elapsed() >= Duration::from_millis(200));
    running.sandboxed.kill();
    running.sandboxed.kill();
    let exit = running.wait_end(Duration::from_secs(20));
    assert_eq!(exit.signal, Some(9), "{exit:?}");
    assert!(exit.killed_by_core);
    assert!(!running.sandboxed.cpu_limit_hit(), "核心强杀不算 CPU 超限");
    // 排空标准错误的线程在 worker 结束后读到结束。
    running.stderr.join().expect("排空标准错误的线程");
}

// REQ: SBX-005
#[test]
fn sbx_005_kill_handle_ends_the_worker_from_another_thread() {
    let scratch = Scratch::new("sandbox-unix-handle");
    let mut running = start("sleep", scratch.path(), 256 << 20, 60);
    let handle = running.sandboxed.kill_handle();
    let killer = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        handle.kill();
        handle
    });
    let exit = running.wait_end(Duration::from_secs(20));
    assert!(exit.killed_by_core && exit.signal == Some(9), "{exit:?}");
    let handle = killer.join().expect("强杀线程");
    drop(handle);
    drop(running);
}

// REQ: SBX-005
#[test]
fn sbx_005_drop_kills_and_reaps_the_worker() {
    let scratch = Scratch::new("sandbox-unix-drop");
    let running = start("sleep", scratch.path(), 256 << 20, 60);
    let pid = running.pid;
    drop(running);
    let (gone, _) = wait_gone(pid, Duration::from_secs(5));
    assert!(gone, "Drop 之后进程应消失：{}", proc_state(pid));
}

// REQ: SBX-003
#[test]
fn sbx_003_pdeathsig_binds_to_the_creating_thread() {
    // 规范第 3.6 节：创建线程一退出 worker 就被误杀，所以 launch 必须在生命期覆盖整个消费运行的专用线程里调用。
    // 这里反过来用它证明绑定的是线程而不是进程：创建线程退出、核心进程还在，worker 仍被 SIGKILL。
    let scratch = Scratch::new("sandbox-unix-thread");
    let runtime = scratch.path().to_path_buf();
    let (sender, receiver) = mpsc::channel();
    let creator = thread::spawn(move || {
        let worker = launch("sleep", &runtime, vec![], 256 << 20, 60);
        let _ = sender.send(worker);
    });
    let mut worker = receiver.recv().expect("创建线程交出 worker");
    creator.join().expect("创建线程退出");
    let exit = worker
        .wait_timeout(Duration::from_secs(20))
        .expect("等待")
        .expect("创建线程退出后 worker 应被结束");
    assert_eq!(exit.signal, Some(9), "{exit:?}");
    assert!(!exit.killed_by_core);
    eprintln!(
        "SBX 创建线程退出后 worker 以 {exit:?} 结束（门面的规则把这种 SIGKILL 记作 cpu_limit_hit={}）",
        worker.cpu_limit_hit()
    );
}

// REQ: SBX-003
#[test]
fn sbx_003_killing_the_core_takes_the_worker_down_within_the_limit() {
    let scratch = Scratch::new("sandbox-unix-kcore");
    let mut core = Command::new(current_exe())
        .args(HARNESS_ARGS)
        .env(CHILD_MODE, "kcore")
        .env(RUNTIME_DIR_VAR, scratch.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("起一个假的“核心”");
    let core_pid = core.id();
    let stdout = core.stdout.take().expect("标准输出");
    let lines = Lines::spawn(File::from(std::os::fd::OwnedFd::from(stdout)));
    let line = lines
        .wait_prefix(&format!("{PREFIX}KCORE "), Duration::from_secs(20))
        .unwrap_or_else(|| panic!("假的“核心”没有报告 worker"));
    let worker_pid: u32 = line
        .strip_prefix("worker=")
        .and_then(|pid| pid.parse().ok())
        .unwrap_or_else(|| panic!("坏的 KCORE 行：{line}"));
    // worker 活着，父进程是假的“核心”。
    let status = fs::read_to_string(format!("/proc/{worker_pid}/status")).expect("worker 的状态");
    assert!(
        status.contains(&format!("PPid:\t{core_pid}")),
        "worker 的父进程应是假核心"
    );
    core.kill().expect("强杀假核心");
    core.wait().expect("回收假核心");
    let (gone, elapsed) = wait_gone(worker_pid, Duration::from_secs(3));
    assert!(
        gone,
        "强杀核心后 3 秒内 worker 仍存活：{}",
        proc_state(worker_pid)
    );
    eprintln!("SBX 强杀核心后 worker 消失用时 {elapsed:?}（含轮询间隔 1 毫秒）");
}

// REQ: SBX-003
#[test]
fn sbx_003_four_hundred_concurrent_launches_succeed() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    let scratch = Scratch::new("sandbox-unix-stress");
    let runtime = scratch.path().to_path_buf();
    let stop = Arc::new(AtomicBool::new(false));
    // 两个干扰线程：不停分配释放内存、抢同一把进程创建锁（规范第 4.5 节的并发压力）。
    let churn: Vec<JoinHandle<()>> = (0..2)
        .map(|index| {
            let stop = Arc::clone(&stop);
            thread::spawn(move || {
                let mut keep: Vec<Vec<u8>> = Vec::new();
                let mut round = 0usize;
                while !stop.load(Ordering::Relaxed) {
                    keep.push(vec![index as u8; 1 + (round * 7919) % 200_000]);
                    if keep.len() > 32 {
                        keep.clear();
                    }
                    drop(spawn_guard_for_churn());
                    round += 1;
                }
            })
        })
        .collect();
    let failures = Arc::new(Mutex::new(Vec::new()));
    let spawners: Vec<JoinHandle<()>> = (0..8)
        .map(|_| {
            let failures = Arc::clone(&failures);
            let runtime = runtime.clone();
            thread::spawn(move || {
                for _ in 0..50 {
                    let outcome = (|| -> Result<(), String> {
                        let mut worker = launch("exit0", &runtime, vec![], 256 << 20, 60);
                        // 管道留到 worker 结束：提前关掉标准输出会让它的打印遇到 EPIPE 而失败。
                        let pipes = worker.take_stdio();
                        let exit = worker
                            .wait_timeout(Duration::from_secs(30))
                            .map_err(|error| format!("等待失败：{error}"))?
                            .ok_or_else(|| "30 秒内没有结束".to_string())?;
                        drop(pipes);
                        (exit.code == Some(0) && exit.signal.is_none())
                            .then_some(())
                            .ok_or_else(|| format!("结束情况异常：{exit:?}"))
                    })();
                    if let Err(failure) = outcome {
                        failures
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .push(failure);
                    }
                }
            })
        })
        .collect();
    let started = Instant::now();
    for spawner in spawners {
        spawner.join().expect("创建线程");
    }
    stop.store(true, Ordering::Relaxed);
    for churner in churn {
        churner.join().expect("干扰线程");
    }
    let failures = Arc::try_unwrap(failures)
        .unwrap_or_else(|_| unreachable!("创建线程都已结束"))
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    eprintln!(
        "SBX 400 次并发创建用时 {:?}，失败 {}",
        started.elapsed(),
        failures.len()
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn spawn_guard_for_churn() -> sandbox::SpawnGuard {
    sandbox::spawn_guard()
}

// REQ: SBX-003
#[test]
fn sbx_003_readback_exposes_a_worker_that_lies_about_being_locked_down() {
    let scratch = Scratch::new("sandbox-unix-liar");
    let mut running = start("liar", scratch.path(), 256 << 20, 60);
    let hello = running
        .lines
        .wait_prefix(&format!("{PREFIX}HELLO "), Duration::from_secs(20))
        .unwrap_or_else(|| panic!("谎报的 hello 没有来"));
    assert!(hello.contains("self_applied=landlock,seccomp"), "{hello}");
    let readback = running.sandboxed.readback();
    assert!(readback.windows.is_none());
    let linux = readback.linux.expect("Linux 读回");
    // 它声称已锁死，实际没装过滤器：读回 Seccomp=0，核心据此判读回不一致（规范第 4.10 节）。
    assert_eq!(linux.seccomp_mode, Observed::Value(0), "{linux:?}");
    // 其余几项是核心一侧与第一行加固做到的，照常读得到。
    assert_eq!(linux.no_new_privs, Observed::Value(true));
    assert_eq!(linux.ppid, Observed::Value(std::process::id()));
    assert_eq!(
        linux.status_owner_uid,
        Observed::Value(0),
        "worker 做过第一行加固，状态文件属主为 0"
    );
    assert!(
        !matches!(linux.seccomp_filters, Observed::Value(count) if count >= 3),
        "{linux:?}"
    );
    let exit = running.kill_and_wait();
    assert!(exit.killed_by_core && exit.signal == Some(9), "{exit:?}");
}

// REQ: SBX-003
#[test]
fn sbx_003_readback_of_a_confined_worker_shows_the_core_side_measures() {
    let scratch = Scratch::new("sandbox-unix-readback");
    let mut running = start("sleep", scratch.path(), 256 << 20, 60);
    running
        .lines
        .wait_prefix(&format!("{PREFIX}READY"), Duration::from_secs(20))
        .expect("worker 就绪");
    let started = Instant::now();
    let readback = running.sandboxed.readback();
    eprintln!("SBX 一次读回用时 {:?}", started.elapsed());
    let linux = readback.linux.expect("Linux 读回");
    assert_eq!(linux.no_new_privs, Observed::Value(true));
    assert_eq!(linux.ppid, Observed::Value(std::process::id()));
    assert_eq!(
        linux.status_owner_uid,
        Observed::Value(0),
        "不可转储的外部表现"
    );
    // L2 的过滤器尚未并入，worker 没有锁死：过滤模式是 0；层数字段存在时是 0、不存在时 Absent。
    assert_eq!(linux.seccomp_mode, Observed::Value(0));
    assert!(
        matches!(linux.seccomp_filters, Observed::Value(0) | Observed::Absent),
        "{linux:?}"
    );
    // 读回是只读的：worker 还在运行。
    assert_eq!(
        running
            .sandboxed
            .wait_timeout(Duration::ZERO)
            .expect("只查一次"),
        None
    );
    let exit = running.kill_and_wait();
    assert!(exit.killed_by_core && exit.signal == Some(9), "{exit:?}");
}

// REQ: SBX-003
#[test]
fn sbx_003_lock_down_refuses_when_a_thread_exists_before_lock() {
    // 测试框架为 child_entry 起了一个线程：锁死前线程数为 2，必须以 MultiThreaded 失败、不发 hello
    // （规范第 4.6 节第 3 步）。线程数为 1 时锁死的顺利路径在 sandbox_unix.rs 的单元测试里（那里有一个在 main 之前
    // 运行、只在 cfg(test) 下存在的 worker 入口）。
    let scratch = Scratch::new("sandbox-unix-lock");
    let mut running = start("lockdown", scratch.path(), 256 << 20, 60);
    let first = running
        .lines
        .wait_prefix(PREFIX, Duration::from_secs(30))
        .unwrap_or_else(|| panic!("worker 没有输出"));
    assert!(first.starts_with("FIRST_LINE Ok"), "{first}");
    let fds = running
        .lines
        .wait_prefix(&format!("{PREFIX}FDS "), Duration::from_secs(10));
    assert_eq!(fds.as_deref(), Some("0,1,2"));
    let outcome = running
        .lines
        .wait_prefix(&format!("{PREFIX}MULTITHREADED "), Duration::from_secs(10))
        .unwrap_or_else(|| panic!("锁死应因线程数不为 1 而失败"));
    assert_eq!(outcome, "MultiThreaded { threads: 2 }");
    // 没有锁死的 worker 不发 hello 就退出。
    let exit = running.wait_end(Duration::from_secs(20));
    assert_eq!(exit.code, Some(0), "{exit:?}");
}

// REQ: SBX-003
#[test]
fn sbx_003_leaked_fds_200_and_1023_are_caught_by_the_self_check() {
    let scratch = Scratch::new("sandbox-unix-fdleak");
    // 在一个干净的子进程里做：测试进程自己还开着别的文件，干扰逐个编号的断言。
    let output = Command::new(current_exe())
        .args(HARNESS_ARGS)
        .env(CHILD_MODE, "fdleak")
        .env(RUNTIME_DIR_VAR, scratch.path())
        .output()
        .expect("起 fd 泄露的子进程");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let status = output.status;
    assert!(status.success(), "{status}\n{stdout}");
    let field = |key: &str| -> Option<String> {
        stdout
            .lines()
            .filter_map(|line| line.strip_prefix(PREFIX))
            .find(|line| line.starts_with(key))
            .map(|line| line[key.len()..].trim().to_string())
    };
    if let Some(inherited) = field("INHERITED") {
        eprintln!("子进程继承来的描述符（不计入断言）：{inherited}");
    }
    if let Some(reason) = field("SKIP") {
        eprintln!("跳过：{reason}");
        return;
    }
    let fds = field("FDS").expect("FDS 行");
    assert!(fds.starts_with("has200=true has1023=true"), "{fds}");
    // fd 200 是套接字、1023 是可写文件：自检按升序逐个发现；编号高于 fd 数限额也查得到（规范第 4.6 节第 7 步）。
    assert_eq!(
        field("CHECK socket200").as_deref(),
        Some("Err(FdLeak { fd: 200 })")
    );
    assert_eq!(
        field("CHECK writable1023").as_deref(),
        Some("Err(FdLeak { fd: 1023 })")
    );
    // 关掉的编号被复用成目录 fd：同样算泄露；全部关掉之后只读普通文件也放行。
    assert_eq!(
        field("CHECK dir_reusing_a_closed_number").as_deref(),
        Some("Err(FdLeak { fd: 200 })")
    );
    assert_eq!(field("CHECK clean").as_deref(), Some("Ok(())"));
}

// REQ: SBX-005
#[test]
fn sbx_005_memory_limit_ends_the_worker_with_alloc_failed() {
    let scratch = Scratch::new("sandbox-unix-memory");
    // 正对照：限额 4 GiB 时 2 GiB 的分配成功，worker 正常结束。
    let mut control = launch("alloc_hog", scratch.path(), vec![], 4 << 30, 60);
    let exit = control
        .wait_timeout(Duration::from_secs(60))
        .expect("等待")
        .expect("正对照应结束");
    assert_eq!(exit.code, Some(0), "{exit:?}");
    assert!(!control.memory_limit_hit() && !control.cpu_limit_hit());
    // 限额 128 MiB：第 4 块起分配失败，分配器以保留退出码结束；Linux 没有内核通知，memory_limit_hit 恒为 false。
    let mut limited = launch("alloc_hog", scratch.path(), vec![], 128 << 20, 60);
    let exit = limited
        .wait_timeout(Duration::from_secs(60))
        .expect("等待")
        .expect("受限的 worker 应结束");
    assert_eq!(exit.code, Some(ALLOC_FAILED_EXIT), "{exit:?}");
    assert_eq!(exit.signal, None, "{exit:?}");
    assert!(!exit.killed_by_core);
    assert!(!limited.memory_limit_hit());
    assert!(!limited.cpu_limit_hit());
}

// REQ: SBX-005
#[test]
fn sbx_005_cpu_limit_is_detected_from_the_exit_signal() {
    let scratch = Scratch::new("sandbox-unix-cpu");
    let mut worker = launch("cpu_hog", scratch.path(), vec![], 256 << 20, 1);
    let started = Instant::now();
    let exit = worker
        .wait_timeout(Duration::from_secs(30))
        .expect("等待")
        .expect("空转的 worker 应被 CPU 限额结束");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    assert!(
        matches!(exit.signal, Some(24 | 9)),
        "SIGXCPU（24）或越过硬限额后的 SIGKILL（9）：{exit:?}"
    );
    assert!(!exit.killed_by_core);
    assert!(worker.cpu_limit_hit());
    assert!(!worker.memory_limit_hit());
}

// REQ: SBX-005
#[test]
fn sbx_005_exit_reserved_code_arrives_without_a_signal_or_core_file() {
    let scratch = Scratch::new("sandbox-unix-reserved");
    let mut worker = launch("exit_reserved", scratch.path(), vec![], 256 << 20, 60);
    let exit = worker
        .wait_timeout(Duration::from_secs(20))
        .expect("等待")
        .expect("已结束");
    assert_eq!(exit.code, Some(RESERVED_EXIT), "{exit:?}");
    assert_eq!(exit.signal, None, "exit_group 不是信号终止");
    let core_pattern = sandbox::probe().linux.expect("Linux 部分").core_pattern;
    match core_pattern {
        Observed::Value(clairmap_platform::sandbox::CorePattern::File) => {
            let leftover: Vec<String> = std::fs::read_dir(scratch.path())
                .expect("列 runtime 目录")
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().starts_with("core"))
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            assert!(
                leftover.is_empty(),
                "文件式 core_pattern 下不应有 core 文件：{leftover:?}"
            );
        }
        other => eprintln!("SBX core_pattern 为 {other:?}：只验证不是信号终止"),
    }
}

// REQ: SBX-004
#[test]
fn sbx_004_probe_reports_kernel_capabilities_consistently() {
    let probe = sandbox::probe();
    eprintln!("SBX probe:\n{probe:#?}");
    assert_eq!(probe.platform, sandbox::Platform::Linux);
    assert!(probe.windows.is_none());
    let linux = probe.linux.expect("Linux 部分");
    assert_eq!(
        linux.seccomp,
        Observed::Value(true),
        "seccomp 过滤模式是必备项"
    );
    eprintln!(
        "SBX seccomp_tsync={:?} seccomp_kill_process={:?} landlock_abi={:?} close_range={:?} data_rlimit_covers_mmap={:?}",
        linux.seccomp_tsync,
        linux.seccomp_kill_process,
        linux.landlock_abi,
        linux.close_range,
        linux.data_rlimit_covers_mmap
    );
    for (name, observed) in [
        ("seccomp_tsync", linux.seccomp_tsync),
        ("seccomp_kill_process", linux.seccomp_kill_process),
        ("close_range", linux.close_range),
        ("data_rlimit_covers_mmap", linux.data_rlimit_covers_mmap),
    ] {
        assert!(
            !matches!(observed, Observed::Unreadable),
            "{name} 应测得出来"
        );
    }
    assert!(!matches!(linux.landlock_abi, Observed::Unreadable));
    let abi = linux.landlock_abi.value().copied().unwrap_or(0);
    assert_eq!(linux.landlock_all_threads, Observed::Value(abi >= 8));
    assert_eq!(linux.landlock_net, Observed::Value(abi >= 4));
    assert_eq!(linux.landlock_scope, Observed::Value(abi >= 6));
    assert_eq!(linux.status_no_new_privs_field, Observed::Value(true));
    assert!(!matches!(
        linux.status_seccomp_filters_field,
        Observed::Unreadable
    ));
    assert!(matches!(linux.core_pattern, Observed::Value(_)));
    assert!(matches!(linux.suid_dumpable, Observed::Value(_)));
    assert!(matches!(linux.pidfd, Observed::Value(_)));
    assert!(matches!(
        linux.ping_group_range,
        Observed::Value(_) | Observed::Unreadable
    ));
    assert!(!matches!(linux.core_nondumpable, Observed::Absent));
    // 只读：探测不改核心的可转储状态。
    let before = linux.core_nondumpable;
    assert_eq!(
        sandbox::probe().linux.expect("Linux 部分").core_nondumpable,
        before
    );
}

// REQ: SBX-004
#[test]
fn sbx_004_core_nondumpable_and_runtime_dir_status() {
    use std::os::unix::fs::MetadataExt;
    sandbox::make_core_nondumpable().expect("把核心设为不可转储");
    let probe = sandbox::probe();
    assert_eq!(
        probe.linux.expect("Linux 部分").core_nondumpable,
        Observed::Value(true)
    );
    assert_eq!(
        fs::metadata("/proc/self/status").expect("状态文件").uid(),
        0
    );
    // 再调一次幂等。
    sandbox::make_core_nondumpable().expect("幂等");

    let scratch = Scratch::new("sandbox-unix-runtime");
    let dir = scratch.path();
    // Unix 上没有要读回的授权：三项都不适用，目录在不在、谁能写都一样（别的本机主体能不能改写不查，规范第 2.3 节）。
    for path in [dir.to_path_buf(), dir.join("no-such-dir")] {
        let status = sandbox::runtime_dir_status(&path, "clairmapRuntime");
        assert_eq!(status.capability_read, Observed::Absent);
        assert_eq!(status.restricted_read, Observed::Absent);
        assert_eq!(status.granted_on_ancestor, Observed::Absent);
    }
    assert!(sandbox::grant_runtime_dir(dir, "clairmapRuntime").is_ok());
}

// REQ: SBX-003
#[test]
fn sbx_003_self_checks_outside_a_sandbox_are_positive_controls() {
    let scratch = Scratch::new("sandbox-unix-control");
    let runtime = scratch.path();
    let spec = LockSpec {
        runtime_dir: runtime,
        read_files: &[],
        lockable: true,
    };
    let target: std::net::SocketAddr = NET_CHECK_TARGET.parse().expect("固定地址");
    // 沙箱外：套接字建得出来，网络自检不通过；白名单外打开成功，路径自检不通过。这证明两项自检不是空转。
    assert_eq!(
        confine::net_self_check(target, Duration::from_secs(1)),
        Err(ConfineError::NetCheckFailed { os_error: None })
    );
    assert_eq!(
        confine::path_self_check(&spec),
        Err(ConfineError::PathCheck { step: "outside" })
    );
    assert!(std::os::unix::net::UnixStream::pair().is_ok());
    assert!(std::net::TcpListener::bind("127.0.0.1:0").is_ok());
    assert!(File::open("/etc/passwd").is_ok());
    assert!(fs::OpenOptions::new().write(true).open("/dev/null").is_ok());
    assert!(!runtime.join(".clairmap-selfcheck-write").exists());
    assert_eq!(
        ConfineError::NetCheckFailed { os_error: Some(5) }.to_string(),
        "网络自检失败（系统错误码 5）"
    );
}

// REQ: SBX-001
#[test]
fn sbx_001_launch_failures_before_exec_name_the_step_without_the_path() {
    let scratch = Scratch::new("sandbox-unix-spawn");
    let runtime = scratch.path();
    let exe = current_exe();
    let mut spec = LaunchSpec {
        exe: &exe,
        runtime_dir: runtime,
        args: &[],
        env: &[],
        memory_bytes: 256 << 20,
        cpu_secs: 60,
        capability_name: "clairmapRuntime",
        container_prefix: "clairmap",
        mitigations_off: &[],
        microsoft_signed_only: false,
    };
    // 可执行文件不存在：execve 步骤、ENOENT；错误文字里没有路径。
    let missing = runtime.join("clairmap-no-such-worker-0xdeadbeef");
    spec.exe = &missing;
    let error = sandbox::launch(&spec).expect_err("不存在");
    assert_eq!(
        error,
        LaunchError::Spawn {
            step: "execve",
            os_error: Some(2)
        }
    );
    assert!(!error.to_string().contains("deadbeef"), "{error}");
    // 工作目录不存在：chdir 步骤。
    let missing_dir = runtime.join("clairmap-no-such-dir-0xdeadbeef");
    spec.exe = &exe;
    spec.runtime_dir = &missing_dir;
    let error = sandbox::launch(&spec).expect_err("目录不存在");
    assert_eq!(
        error,
        LaunchError::Spawn {
            step: "chdir",
            os_error: Some(2)
        }
    );
    assert!(!error.to_string().contains("deadbeef"), "{error}");
    // 不是可执行文件：execve 步骤、EACCES。
    let text = runtime.join("not-executable");
    fs::write(&text, b"x").expect("写文件");
    spec.runtime_dir = runtime;
    spec.exe = &text;
    let error = sandbox::launch(&spec).expect_err("不可执行");
    assert_eq!(
        error,
        LaunchError::Spawn {
            step: "execve",
            os_error: Some(13)
        }
    );
}
