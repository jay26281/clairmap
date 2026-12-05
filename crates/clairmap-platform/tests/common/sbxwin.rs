//! Windows 沙箱进程级测试共用的工具（轨道 E：`escape_win.rs`、`crash_matrix.rs`）。只用平台层的公开门面。
//!
//! 做法同 `sandbox_win.rs`：把测试程序自己复制进一个授了权的临时 runtime 目录（文件名每次不同，WER 报告与事件日志
//! 也能对应到用例），以 `child_mode` 一项作子进程入口，环境变量 `SBXE_CHILD` 选角色；子进程把结果写成 `SBXE 名=值` 行。
#![allow(dead_code)]

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use clairmap_platform::sandbox::{self, ExitInfo, LaunchError, LaunchSpec, Mitigation, Sandboxed};

/// 子进程角色的环境变量。
pub const ROLE_VAR: &str = "SBXE_CHILD";
/// 子进程结果行的前缀。
pub const PREFIX: &str = "SBXE ";
pub const CAPABILITY: &str = "clairmapSbxeItRuntime";
pub const CONTAINER_PREFIX: &str = "clairmap-sbxe-it";
pub const MEMORY: u64 = 256 * 1024 * 1024;
pub const CPU_SECS: u64 = 60;

/// 子进程一侧：写一行结果。
pub fn report(name: &str, value: impl std::fmt::Display) {
    println!("{PREFIX}{name}={value}");
    let _ = std::io::stdout().flush();
}

/// 子进程一侧：第 `index` 个参数（环境变量 `SBXE_ARG<index>`）。
pub fn arg(index: u32) -> OsString {
    std::env::var_os(format!("SBXE_ARG{index}")).unwrap_or_default()
}

pub fn arg_text(index: u32) -> String {
    arg(index).to_string_lossy().into_owned()
}

/// 每次不同的短标记（进程号、计数、纳秒）。
pub fn unique(label: &str) -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or_default();
    format!(
        "{label}-{}-{}-{nanos:x}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// 授了权的临时 runtime 目录，里面是本测试程序的副本。
pub struct Runtime {
    pub dir: PathBuf,
    pub exe: PathBuf,
    pub exe_name: String,
}

impl Runtime {
    /// `exe_stem` 给出时用它作副本的文件名（崩溃矩阵要先为它做排除登记），否则自动取一个唯一的名字。
    pub fn new(label: &str, exe_stem: Option<&str>) -> Self {
        let tag = unique(label);
        let dir = std::env::temp_dir().join(format!("clairmap-sbxe-{tag}"));
        std::fs::create_dir_all(&dir).expect("建 runtime 目录");
        sandbox::grant_runtime_dir(&dir, CAPABILITY).expect("授权 runtime 目录");
        let exe_name = match exe_stem {
            Some(stem) => format!("{stem}.exe"),
            None => format!("sbxe-{tag}.exe"),
        };
        let exe = dir.join(&exe_name);
        std::fs::copy(std::env::current_exe().expect("测试程序路径"), &exe).expect("复制测试程序");
        Self { dir, exe, exe_name }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // 子进程刚结束时映像可能还被占用：重试一会儿。
        for _ in 0..60 {
            if std::fs::remove_dir_all(&self.dir).is_ok() || !self.dir.exists() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

pub fn system_root() -> OsString {
    std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"))
}

/// 启动参数。
pub struct Options<'a> {
    pub role: &'a str,
    pub extra: Vec<(&'static str, OsString)>,
    pub memory: u64,
    pub cpu: u64,
    pub off: &'a [Mitigation],
}

impl<'a> Options<'a> {
    pub fn role(role: &'a str) -> Self {
        Self {
            role,
            extra: Vec::new(),
            memory: MEMORY,
            cpu: CPU_SECS,
            off: &[],
        }
    }
}

/// 一个运行中的沙箱子进程：标准输出逐行进通道，标准错误读掉丢弃。
pub struct Child {
    pub worker: Sandboxed,
    pub stdin: Option<File>,
    pub lines: Receiver<String>,
    /// 等某一行时已经读到的结果行（去掉前缀），[`Child::finish`] 一并返回。
    pub seen: Vec<String>,
}

impl Child {
    /// 等一行 `SBXE 名=值`，返回值；超时返回 `None`。
    pub fn wait_line(&mut self, name: &str, within: Duration) -> Option<String> {
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = self.lines.recv_timeout(left).ok()?;
            let Some(rest) = line.strip_prefix(PREFIX) else {
                continue;
            };
            self.seen.push(rest.to_string());
            if let Some(value) = rest
                .strip_prefix(name)
                .and_then(|rest| rest.strip_prefix('='))
            {
                return Some(value.to_string());
            }
        }
    }

    pub fn expect_line(&mut self, name: &str, within: Duration) -> String {
        self.wait_line(name, within)
            .unwrap_or_else(|| panic!("子进程没有报告 {name}"))
    }

    /// 往标准输入写一行。
    pub fn send_line(&mut self, text: &str) {
        if let Some(stdin) = self.stdin.as_mut() {
            let _ = writeln!(stdin, "{text}");
            let _ = stdin.flush();
        }
    }

    /// 关闭标准输入，等进程结束（超时则强杀），收集其余的结果行。
    pub fn finish(mut self, within: Duration) -> (Vec<String>, ExitInfo, Sandboxed) {
        drop(self.stdin.take());
        let exit = match self.worker.wait_timeout(within).expect("等待子进程") {
            Some(exit) => exit,
            None => {
                self.worker.kill();
                panic!("子进程没有在 {within:?} 内结束（已强杀）");
            }
        };
        let mut lines = std::mem::take(&mut self.seen);
        while let Ok(line) = self.lines.recv_timeout(Duration::from_secs(5)) {
            if let Some(rest) = line.strip_prefix(PREFIX) {
                lines.push(rest.to_string());
            }
        }
        (lines, exit, self.worker)
    }
}

/// 子进程的命令行参数：只跑 `child_mode` 这一项。
pub const CHILD_ARGS: [&str; 5] = [
    "child_mode",
    "--exact",
    "--nocapture",
    "--test-threads=1",
    "-q",
];

/// 用给定的启动函数启动（`sandbox::launch`，或测试构建的故障注入入口）。环境只有规范第 3.4 节的白名单加角色与参数。
pub fn start_with(
    runtime: &Runtime,
    options: &Options<'_>,
    launch: impl FnOnce(&LaunchSpec<'_>) -> Result<Sandboxed, LaunchError>,
) -> Child {
    let root = system_root();
    let role = OsString::from(options.role);
    let temp = runtime.dir.join("no-temp");
    let mut env: Vec<(&str, &OsStr)> = vec![
        ("SystemRoot", root.as_os_str()),
        ("PATH", runtime.dir.as_os_str()),
        ("TEMP", temp.as_os_str()),
        ("TMP", temp.as_os_str()),
        ("OMP_NUM_THREADS", OsStr::new("1")),
        (ROLE_VAR, role.as_os_str()),
    ];
    for (name, value) in &options.extra {
        env.push((*name, value.as_os_str()));
    }
    let spec = LaunchSpec {
        exe: &runtime.exe,
        runtime_dir: &runtime.dir,
        args: &CHILD_ARGS,
        env: &env,
        memory_bytes: options.memory,
        cpu_secs: options.cpu,
        capability_name: CAPABILITY,
        container_prefix: CONTAINER_PREFIX,
        mitigations_off: options.off,
        microsoft_signed_only: false,
    };
    let mut worker = launch(&spec).expect("沙箱启动");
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
        seen: Vec::new(),
    }
}

pub fn start(runtime: &Runtime, options: &Options<'_>) -> Child {
    start_with(runtime, options, sandbox::launch)
}

/// 结果行里 `name` 的值。
pub fn field<'a>(lines: &'a [String], name: &str) -> &'a str {
    lines
        .iter()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("子进程没有报告 {name}：{lines:?}"))
}

// ---------------------------------------------------------------------
// WER 会落盘的位置（规范第 16.3、16.5 节）
// ---------------------------------------------------------------------

pub fn program_data() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
}

/// 系统 WER 的三个目录（`ProgramData\Microsoft\Windows\WER` 下的 `Temp`、`ReportQueue`、`ReportArchive`）。
pub fn system_wer_dirs() -> Vec<PathBuf> {
    let base = program_data().join(r"Microsoft\Windows\WER");
    ["Temp", "ReportQueue", "ReportArchive"]
        .iter()
        .map(|sub| base.join(sub))
        .collect()
}

/// 系统与用户 WER 的三个目录，加 `%LOCALAPPDATA%\CrashDumps`。
pub fn wer_dirs() -> Vec<PathBuf> {
    let mut dirs = system_wer_dirs();
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        dirs.push(local.join("CrashDumps"));
        for sub in ["Temp", "ReportQueue", "ReportArchive"] {
            dirs.push(local.join(r"Microsoft\Windows\WER").join(sub));
        }
    }
    dirs
}

/// 这些目录里（深度 2）的全部条目（小写路径）。
pub fn entries_under(dirs: &[PathBuf]) -> HashSet<String> {
    fn walk(dir: &Path, depth: usize, out: &mut HashSet<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            out.insert(path.to_string_lossy().to_lowercase());
            if depth > 0 && path.is_dir() {
                walk(&path, depth - 1, out);
            }
        }
    }
    let mut out = HashSet::new();
    for dir in dirs {
        walk(dir, 2, &mut out);
    }
    out
}

// ---------------------------------------------------------------------
// WER 排除登记（只登记测试专用的文件名，结束时恢复；规范第 15.1 节）
// ---------------------------------------------------------------------

const EXCLUDED_KEY: &str =
    r"HKCU\Software\Microsoft\Windows\Windows Error Reporting\ExcludedApplications";

pub fn excluded_key_exists() -> bool {
    let _guard = sandbox::spawn_guard();
    std::process::Command::new("reg")
        .args(["query", EXCLUDED_KEY])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// 登记测试专用的文件名；离开作用域时（含 panic）撤销，并把键的有无恢复成开始时的样子。
pub struct Exclusion {
    names: Vec<String>,
    key_existed: bool,
}

impl Exclusion {
    pub fn register(names: &[String]) -> Self {
        let key_existed = excluded_key_exists();
        let guard = Self {
            names: names.to_vec(),
            key_existed,
        };
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        sandbox::register_wer_exclusion(&refs).expect("登记测试专用的 WER 排除");
        let status = sandbox::wer_exclusion_status(&refs).expect("读回登记");
        assert!(status.iter().all(|(_, present)| *present), "{status:?}");
        guard
    }
}

impl Drop for Exclusion {
    fn drop(&mut self) {
        let names: Vec<&str> = self.names.iter().map(String::as_str).collect();
        let _ = sandbox::unregister_wer_exclusion(&names);
        if self.key_existed && !excluded_key_exists() {
            let _guard = sandbox::spawn_guard();
            let _ = std::process::Command::new("reg")
                .args(["add", EXCLUDED_KEY, "/f"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
}

/// 只能在一次性运行器上跑的用例的第二道闸：没有 `CLAIRMAP_DISPOSABLE_RUNNER=1` 时立即返回 `false` 并打印原因。
pub fn disposable_runner(case: &str) -> bool {
    if std::env::var("CLAIRMAP_DISPOSABLE_RUNNER").as_deref() == Ok("1") {
        return true;
    }
    eprintln!(
        "跳过 {case}：它改机器或用户级设置，只能在一次性运行器上跑（设 CLAIRMAP_DISPOSABLE_RUNNER=1）"
    );
    false
}
