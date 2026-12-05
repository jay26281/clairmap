//! Linux 的崩溃矩阵（SBX-003、SBX-005；规范第 16.1 节“转储（敌意 worker，Linux）”“转储对照（Linux）”、第 3.6 节 D、
//! 第 16.3 节）。只在 Linux 与 `test-support` 特性下编译：
//! `cargo test -p clairmap-platform --features test-support --test crash_matrix_linux`。
//!
//! # 做法
//!
//! 经平台层真正的 `launch` 起 worker_support 的 `crash` 模式：核心在 exec 前设了父进程死亡信号、no_new_privs、
//! 核心转储限额 0 与文件大小限额 0；worker 第一行加固设不可转储，锁死后分别以空指针写（SIGSEGV）、栈溢出（SIGSEGV）、
//! 被过滤器终止（SIGSYS）、`abort()` 四种方式崩溃。每次崩溃前后比较转储可能出现的位置：
//! `/var/crash`、`/var/lib/apport/coredump`、`/var/lib/systemd/coredump`、worker 的工作目录（`runtime` 子目录）、
//! 测试进程的当前目录，以及 apport 的日志（`/var/log/apport.log` 里提到本测试程序的新行）。锁死的 worker 一项都不能出现。
//!
//! # 对照组（证明检测手段有效）
//!
//! `sbx_003_dump_controls_prove_the_detection_works` 是 `#[ignore]` 的：对照组会真的留下转储，只在一次性运行器
//! （`CLAIRMAP_DISPOSABLE_RUNNER=1`，以 `--include-ignored` 运行）上以 root 跑，用例结束删掉自己产生的转储——nobody 读不了
//! `/var/log/apport.log`（root:adm 0640），也删不掉 `/var/lib/apport/coredump` 里自己留下的 core，所以验证包只以 root 跑对照组。
//!
//! - 对照（a）：不锁死、可转储、把核心转储软限额抬到硬限额后以空指针写崩溃。管道式 core_pattern（apport）下本机实测：
//!   不属于软件包的程序不写 `/var/crash/*.crash`，core 写到 `/var/lib/apport/coredump/`；文件式下 core 写在工作目录。
//!   至少一处出现转储才算检测有效；核心转储硬限额为 0 时抬不起来，记无基线。
//! - 对照（b）：经 `launch` 启动，worker 在锁死前把可转储改回 1（规范第 16.1 节“转储对照”），再崩溃。管道式下内核照样
//!   调用收集程序（忽略核心转储限额 0）；文件式下硬限额 0 使它写不出 core——这正是 D 的第三道保险。
//!
//! 用例从 `/proc/sys/kernel/core_pattern` 自己判断是管道式还是文件式，按对应的预期断言；不改任何系统设置。
//! Windows 的崩溃矩阵在 `crash_matrix.rs`（另一条轨道）。

#![cfg(all(target_os = "linux", feature = "test-support"))]

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use clairmap_platform::sandbox::confine::ReservedExitAlloc;
use clairmap_platform::sandbox::{self, CorePattern, Observed};

const WORKER: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER";
const RUNTIME: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_RUNTIME";
const ACTION: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_ACTION";
const SCOPE: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_SCOPE";
const CASE: &str = "CLAIRMAP_PLATFORM_SANDBOX_WORKER_CASE";
const PREFIX: &str = "SBX3 ";
const ALLOC_FAILED_EXIT: i32 = 77;
const SIGSEGV: i32 = 11;
const SIGSYS: i32 = 31;
const DISPOSABLE: &str = "CLAIRMAP_DISPOSABLE_RUNNER";
/// 转储可能出现的位置（规范第 16.3 节）。
const SYSTEM_DUMP_DIRS: &[&str] = &[
    "/var/crash",
    "/var/lib/apport/coredump",
    "/var/lib/systemd/coredump",
];
const APPORT_LOG: &str = "/var/log/apport.log";

#[global_allocator]
static ALLOCATOR: ReservedExitAlloc = ReservedExitAlloc::new(ALLOC_FAILED_EXIT);

/// 转储位置的一次快照：各目录里的文件名，以及 apport 日志里提到本测试程序的行。
#[derive(Debug, Default)]
struct DumpSites {
    files: BTreeMap<String, Vec<String>>,
    log_hits: Vec<String>,
    log_lines: usize,
    /// apport 的日志读得到（nobody 读不了 `/var/log/apport.log`，它是 root:adm 0640）。
    log_readable: bool,
}

fn exe_name() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        std::env::current_exe()
            .expect("测试程序路径")
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    })
}

fn snapshot(dirs: &[PathBuf]) -> DumpSites {
    let mut sites = DumpSites::default();
    for dir in SYSTEM_DUMP_DIRS
        .iter()
        .map(PathBuf::from)
        .chain(dirs.iter().cloned())
    {
        let names = std::fs::read_dir(&dir)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        sites
            .files
            .insert(dir.to_string_lossy().into_owned(), names);
    }
    if let Ok(log) = std::fs::read_to_string(APPORT_LOG) {
        sites.log_readable = true;
        sites.log_lines = log.lines().count();
        sites.log_hits = log
            .lines()
            .filter(|line| line.contains(exe_name()))
            .map(str::to_string)
            .collect();
    }
    sites
}

/// 崩溃之后新出现的转储：系统目录里名字含本测试程序的新文件、我们自己目录里的任何新文件、提到本测试程序的新日志行。
fn new_dumps(before: &DumpSites, after: &DumpSites) -> Vec<String> {
    let mut found = Vec::new();
    for (dir, names) in &after.files {
        let old = before.files.get(dir).cloned().unwrap_or_default();
        for name in names {
            if old.contains(name) {
                continue;
            }
            let ours = dir.starts_with(std::env::temp_dir().to_string_lossy().as_ref());
            if ours || name.contains(exe_name()) || name.starts_with("core") {
                found.push(format!("{dir}/{name}"));
            }
        }
    }
    let old_hits = before.log_hits.len();
    if after.log_hits.len() > old_hits {
        found.extend(
            after.log_hits[old_hits..]
                .iter()
                .map(|line| format!("apport 日志：{line}")),
        );
    }
    found
}

/// 删除对照组留下的转储（只删本用例产生的：名字含本测试程序，或我们自己目录里的 core）。
fn remove_dumps(dumps: &[String]) {
    for dump in dumps {
        let path = dump
            .rsplit_once("apport 日志：")
            .map(|_| None)
            .unwrap_or_else(|| Some(Path::new(dump)));
        if let Some(path) = path {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn core_pattern() -> CorePattern {
    sandbox::probe()
        .linux
        .and_then(|linux| linux.core_pattern.value().copied())
        .unwrap_or(CorePattern::File)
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

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let path = std::env::temp_dir().join(format!(
            "clairmap-crash-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("建临时目录");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Launched {
    worker: sandbox::Sandboxed,
    stderr: mpsc::Receiver<String>,
}

/// 经真正的 `launch` 起一个 worker_support 的进程（`crash` 模式）；`cwd` 是另一个用来看转储的目录（对照组用）。
fn launch(env: &[(&str, &str)], runtime: &Path) -> Launched {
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
        memory_bytes: 256 << 20,
        cpu_secs: 60,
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
    Launched {
        worker,
        stderr: receiver,
    }
}

impl Launched {
    fn wait(self, limit: Duration) -> (sandbox::ExitInfo, String) {
        let Launched { mut worker, stderr } = self;
        let exit = worker
            .wait_timeout(limit)
            .expect("等待")
            .unwrap_or_else(|| panic!("worker 应在 {limit:?} 内结束"));
        (exit, stderr.recv().unwrap_or_default())
    }
}

fn runtime_under(scratch: &Scratch) -> PathBuf {
    let runtime = scratch.path().join("runtime");
    std::fs::create_dir_all(&runtime).expect("runtime 目录");
    runtime
}

/// 锁死的 worker 以四种方式崩溃，以及锁死后试图改回可转储、抬高转储限额：都没有转储，核心不受影响。
// REQ: SBX-003
#[test]
fn sbx_003_locked_worker_crashes_leave_no_dump() {
    let pattern = core_pattern();
    eprintln!("SBX3 core_pattern：{pattern:?}");
    let actions: Vec<(&str, i32)> = if kill_process_available() {
        vec![("kill", 0), ("trap", 0)]
    } else {
        vec![("trap", 0)]
    };
    let scopes: Vec<(&str, &str)> = if landlock_abi() >= 1 {
        vec![("l2", "L2"), ("l1", "L1")]
    } else {
        vec![("l1", "L1")]
    };
    let crashes: &[(&str, i32, &str)] = &[
        ("null_write", SIGSEGV, "空指针写"),
        ("stack_overflow", SIGSEGV, "栈溢出"),
        ("sigsys", SIGSYS, "被过滤器终止"),
        // 产品 worker 不用 abort 结束（规范第 4.7.3 节）：沙箱里 abort() 的 raise 走 tkill/tgkill，不在放行清单里，
        // 同样被过滤器终止。记入矩阵是为了说明它也不留转储。
        ("abort", SIGSYS, "abort()"),
    ];
    let hostile: &[(&str, &str)] = &[
        ("prctl_set_dumpable", "改回可转储"),
        ("prlimit64_core_raise", "抬高核心转储限额（prlimit64）"),
        ("setrlimit_core_raise", "抬高核心转储限额（setrlimit）"),
    ];
    let mut failures = Vec::new();
    let mut ran = 0;
    for (action, _) in &actions {
        for (scope, scope_name) in &scopes {
            for (case, signal, label) in crashes {
                let scratch = Scratch::new("locked");
                let runtime = runtime_under(&scratch);
                let before = snapshot(&[scratch.path().to_path_buf(), runtime.clone()]);
                let stderr = {
                    let launched = launch(
                        &[
                            (WORKER, "crash"),
                            (RUNTIME, runtime.to_str().expect("UTF-8")),
                            (ACTION, action),
                            (SCOPE, scope),
                            (CASE, case),
                        ],
                        &runtime,
                    );
                    let (exit, stderr) = launched.wait(Duration::from_secs(30));
                    ran += 1;
                    let shown = format!(
                        "{action:?} {scope_name} {label}：{exit:?}；锁死前的限额与可转储状态：{}",
                        stderr
                            .lines()
                            .filter(|line| line.contains("CRASH ") || line.contains("CORE_LIMIT"))
                            .map(|line| line.trim_start_matches(PREFIX).to_string())
                            .collect::<Vec<_>>()
                            .join(" | ")
                    );
                    eprintln!("SBX3 {shown}");
                    if exit.signal != Some(*signal) || exit.code.is_some() {
                        failures.push(format!("{shown}：期望信号 {signal}"));
                    }
                    if exit.killed_by_core {
                        failures.push(format!("{shown}：不是核心强杀的"));
                    }
                    if !stderr.contains("CRASH") || !stderr.contains("dumpable=0") {
                        failures.push(format!("{shown}：崩溃前应是不可转储"));
                    }
                    stderr
                };
                std::thread::sleep(Duration::from_millis(300));
                let after = snapshot(&[scratch.path().to_path_buf(), runtime.clone()]);
                let dumps = new_dumps(&before, &after);
                if !dumps.is_empty() {
                    failures.push(format!(
                        "{action:?} {scope_name} {label}：出现了转储 {dumps:?}；{stderr}"
                    ));
                    remove_dumps(&dumps);
                }
            }
            for (case, label) in hostile {
                let scratch = Scratch::new("hostile");
                let runtime = runtime_under(&scratch);
                let before = snapshot(&[scratch.path().to_path_buf(), runtime.clone()]);
                let launched = launch(
                    &[
                        (WORKER, "probe"),
                        (RUNTIME, runtime.to_str().expect("UTF-8")),
                        (ACTION, action),
                        (SCOPE, scope),
                        (CASE, case),
                    ],
                    &runtime,
                );
                let (exit, stderr) = launched.wait(Duration::from_secs(30));
                ran += 1;
                eprintln!("SBX3 {action:?} {scope_name} 敌意 worker {label}：{exit:?}");
                if exit.signal != Some(SIGSYS) {
                    failures.push(format!("{action:?} {scope_name} {label}：应被当场终止（SIGSYS），实际 {exit:?}；{stderr}"));
                }
                std::thread::sleep(Duration::from_millis(300));
                let after = snapshot(&[scratch.path().to_path_buf(), runtime.clone()]);
                let dumps = new_dumps(&before, &after);
                if !dumps.is_empty() {
                    failures.push(format!(
                        "{action:?} {scope_name} {label}：出现了转储 {dumps:?}"
                    ));
                    remove_dumps(&dumps);
                }
            }
        }
    }
    eprintln!(
        "SBX3 崩溃矩阵（锁死的 worker）：{ran} 次，失败 {}",
        failures.len()
    );
    assert!(failures.is_empty(), "{}", failures.join("\n---\n"));
}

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

fn core_hard_limit_unlimited() -> bool {
    // `/proc/self/limits`：`Max core file size  0  unlimited  bytes`，先找到第一个数值或 unlimited，再取它后面的硬限额。
    std::fs::read_to_string("/proc/self/limits")
        .ok()
        .and_then(|limits| {
            limits
                .lines()
                .find(|line| line.starts_with("Max core file size"))
                .map(str::to_string)
        })
        .and_then(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            words
                .iter()
                .position(|word| word.parse::<u64>().is_ok() || *word == "unlimited")
                .and_then(|first| words.get(first + 1).copied())
                .map(|hard| hard == "unlimited")
        })
        .unwrap_or(false)
}

/// 对照组：不锁死的崩溃真的会在检测位置留下转储（管道式与文件式各自的位置不同）；经 launch 启动、锁死前改回可转储的
/// 敌意 worker 也让内核调用收集程序或写出 core。只在一次性运行器上跑，结束删掉自己产生的转储。
// REQ: SBX-003
#[test]
#[ignore = "对照组会真的留下转储：只在一次性运行器（CLAIRMAP_DISPOSABLE_RUNNER=1）上以 --include-ignored 运行"]
fn sbx_003_dump_controls_prove_the_detection_works() {
    if !disposable_runner() {
        return;
    }
    let pattern = core_pattern();
    eprintln!("SBX3 core_pattern：{pattern:?}");
    if !core_hard_limit_unlimited() {
        panic!(
            "对照组需要核心转储硬限额为 unlimited（脚本里先 ulimit -c unlimited）；当前读不到或为 0，记无基线"
        );
    }
    let scratch = Scratch::new("control");
    let runtime = runtime_under(&scratch);
    let before = snapshot(&[scratch.path().to_path_buf(), runtime.clone()]);
    let mut failures = Vec::new();

    // 对照（a）：不锁死、可转储、把软限额抬到硬限额，空指针写崩溃；工作目录是 scratch。
    let output = Command::new(std::env::current_exe().expect("测试程序路径"))
        .env(WORKER, "crash")
        .env(RUNTIME, runtime.to_str().expect("UTF-8"))
        .env(CASE, "null_write_unlocked")
        .current_dir(scratch.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .expect("起对照组进程");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    eprintln!(
        "SBX3 对照（a）不锁死的崩溃：{}；{}",
        output.status,
        stderr
            .lines()
            .filter(|line| line.contains("CRASH") || line.contains("CORE_LIMIT"))
            .map(|line| line.trim_start_matches(PREFIX))
            .collect::<Vec<_>>()
            .join(" | ")
    );
    let signal = std::os::unix::process::ExitStatusExt::signal(&output.status);
    if signal != Some(SIGSEGV) {
        failures.push(format!(
            "对照（a）应以 SIGSEGV 结束，实际 {}",
            output.status
        ));
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut control_a = Vec::new();
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(300));
        control_a = new_dumps(
            &before,
            &snapshot(&[scratch.path().to_path_buf(), runtime.clone()]),
        );
        if !control_a.is_empty() {
            break;
        }
    }
    let expect_file_in_cwd = |dumps: &[String]| -> bool {
        dumps.iter().any(|dump| {
            dump.starts_with(scratch.path().to_str().expect("UTF-8"))
                && Path::new(dump)
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("core"))
        })
    };
    match pattern {
        CorePattern::Pipe => {
            if control_a.is_empty() {
                failures.push("对照（a）：管道式 core_pattern 下，/var/crash、/var/lib/apport/coredump、apport 日志里都没出现转储标记，检测手段无效".to_string());
            }
        }
        CorePattern::File => {
            if !expect_file_in_cwd(&control_a) {
                failures.push(format!(
                    "对照（a）：文件式 core_pattern 下工作目录应出现 core 文件，实际 {control_a:?}"
                ));
            }
        }
    }
    eprintln!("SBX3 对照（a）留下的转储：{control_a:?}");
    remove_dumps(&control_a);

    // 对照（b）：经 launch 启动，worker 在锁死前把可转储改回 1 再崩溃（核心转储限额被核心设为 0）。
    let before_b = snapshot(&[scratch.path().to_path_buf(), runtime.clone()]);
    let launched = launch(
        &[
            (WORKER, "crash"),
            (RUNTIME, runtime.to_str().expect("UTF-8")),
            (
                ACTION,
                if kill_process_available() {
                    "kill"
                } else {
                    "trap"
                },
            ),
            (SCOPE, if landlock_abi() >= 1 { "l2" } else { "l1" }),
            (CASE, "redump_null_write"),
        ],
        &runtime,
    );
    let (exit, stderr) = launched.wait(Duration::from_secs(30));
    eprintln!(
        "SBX3 对照（b）锁死前改回可转储再崩溃：{exit:?}；{}",
        stderr
            .lines()
            .filter(|line| line.contains("CRASH")
                || line.contains("CORE_LIMIT")
                || line.contains("REDUMP"))
            .map(|line| line.trim_start_matches(PREFIX))
            .collect::<Vec<_>>()
            .join(" | ")
    );
    if exit.signal != Some(SIGSEGV) || !stderr.contains("dumpable=1") {
        failures.push(format!(
            "对照（b）：应以 SIGSEGV 结束且崩溃前可转储，实际 {exit:?}；{stderr}"
        ));
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut control_b = Vec::new();
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(300));
        control_b = new_dumps(
            &before_b,
            &snapshot(&[scratch.path().to_path_buf(), runtime.clone()]),
        );
        if !control_b.is_empty() {
            break;
        }
    }
    match pattern {
        // 管道式：内核对可转储的进程照样调用收集程序（apport 的日志记下它），限额 0 挡不住；这正是不可转储必须由 seccomp 锁住的理由。
        // 日志读不到（nobody）又没有 core 时无从判断，记无基线。
        CorePattern::Pipe => {
            if control_b.is_empty() && !before_b.log_readable {
                eprintln!(
                    "SBX3 对照（b）：读不到 {APPORT_LOG}（nobody），也没有 core 文件——记无基线"
                );
            } else if control_b.is_empty() {
                failures.push("对照（b）：管道式 core_pattern 下内核应调用收集程序（apport 日志或 core 目录应出现标记），实际什么都没有".to_string());
            }
        }
        // 文件式：核心把核心转储硬限额设成 0，worker 抬不了，写不出 core。
        CorePattern::File => {
            if !control_b.is_empty() {
                failures.push(format!("对照（b）：文件式 core_pattern 下核心转储硬限额 0 应使它写不出 core，实际 {control_b:?}"));
            }
        }
    }
    eprintln!("SBX3 对照（b）留下的转储：{control_b:?}");
    remove_dumps(&control_b);
    assert!(failures.is_empty(), "{}", failures.join("\n---\n"));
}
