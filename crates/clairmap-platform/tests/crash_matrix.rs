//! 崩溃矩阵（ADR-0026 第 7 条 c）：让探针子进程以多种方式崩溃，观察崩溃转储路径是否被关掉。
//!
//! 需要 `crash-probe` 特性（会构建 `crash_probe` 探针）。Windows 的矩阵会真实崩溃子进程并让 WER 工作，
//! 约三分钟，所以默认忽略，作为单独的 CI 步骤与手工验证运行：
//!
//! ```text
//! cargo test -p clairmap-platform --features crash-probe --test crash_matrix -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Windows 的判据（三重）：
//! 1. 是否拉起 WerFault.exe（ToolHelp 轮询）；
//! 2. 是否在 WER 的报告队列 / 归档 / 临时区出现以探针名命名的报告目录；
//! 3. 是否出现 .dmp / .mdmp / .hdmp 类转储文件（轮询间隔 20ms，能抓到瞬时临时文件）。
//!
//! 每个用例用唯一的程序名（`cp_<级别>_<方式>.exe`），事件日志里的 1000 / 1001 也能对应到用例。
//! 基线（只关 WER 界面）对照必须观察到 WER 介入，否则“加固后没有 WER 产物”毫无意义，此时跳过断言。

const PROBE: &str = env!("CARGO_BIN_EXE_crash_probe");

#[cfg(windows)]
#[path = "common/sbxwin.rs"]
mod sbxwin;

/// 敌意 worker 的子进程入口（轨道 E，见 [`hostile`]）：正常运行里 `SBXE_CHILD` 不存在，什么也不做。
#[cfg(windows)]
#[test]
fn child_mode() {
    if std::env::var(sbxwin::ROLE_VAR).as_deref() == Ok("hostile") {
        hostile::child();
    }
}

#[cfg(windows)]
mod windows {
    use std::collections::HashSet;
    use std::io::{BufRead, BufReader, Write};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use clairmap_platform::win::probe::wer_fault_pids;

    use super::PROBE;

    /// WER 会落盘的位置：报告队列 / 归档 / 临时区（转储先写在这里再挪走），以及 LocalDumps 的默认目录。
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

    /// 递归（深度 2）列出这些目录里的全部条目。
    fn wer_entries() -> HashSet<String> {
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
        for dir in wer_dirs() {
            walk(&dir, 2, &mut out);
        }
        out
    }

    fn is_dump_like(path: &str) -> bool {
        [".dmp", ".mdmp", ".hdmp"]
            .iter()
            .any(|extension| path.ends_with(extension))
    }

    struct Outcome {
        exe: String,
        exit: Option<u32>,
        elapsed: Duration,
        wer_started: bool,
        reports: usize,
        dumps: usize,
        timed_out: bool,
    }

    /// 把探针复制成唯一名字，崩溃报告与事件日志里的程序名就能对应到具体用例。
    /// 子进程由 `try_wait` 回收（clippy 看不出这一点）。
    #[allow(clippy::zombie_processes)]
    fn crash(level: &str, mode: &str) -> Outcome {
        let work = std::env::temp_dir().join("clairmap-platform-wer");
        std::fs::create_dir_all(&work).expect("建工作目录");
        let exe_name = format!("cp_{level}_{mode}.exe");
        let exe = work.join(&exe_name);
        std::fs::copy(PROBE, &exe).expect("复制探针");

        let mut child = Command::new(&exe)
            .args([level, mode, "--wait"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("启动探针失败");
        let mut stdout = BufReader::new(child.stdout.take().expect("探针标准输出"));
        let mut line = String::new();
        stdout.read_line(&mut line).expect("读 READY");
        assert!(line.starts_with("READY"), "{line}");

        let fault_before = wer_fault_pids();
        let entries_before = wer_entries();
        let mut new_entries: HashSet<String> = HashSet::new();
        let start = Instant::now();
        {
            let stdin = child.stdin.as_mut().expect("探针标准输入");
            writeln!(stdin, "go").expect("通知探针开始");
            stdin.flush().expect("刷新");
        }

        let mut wer_started = false;
        let mut exited_at: Option<Instant> = None;
        let mut exit = None;
        let mut timed_out = false;
        loop {
            if exited_at.is_none()
                && let Some(status) = child.try_wait().expect("等待探针")
            {
                exited_at = Some(Instant::now());
                // 退出码按无符号解读（0xC0000005 等）。
                exit = status.code().map(|code| code as u32);
            }
            if wer_fault_pids().difference(&fault_before).next().is_some() {
                wer_started = true;
            }
            new_entries.extend(wer_entries().difference(&entries_before).cloned());
            if let Some(done) = exited_at {
                // 进程退出后再观察 4 秒：快速失败类崩溃里 WER 的工作可能在进程消失后才完成。
                if done.elapsed() > Duration::from_secs(4) {
                    break;
                }
            } else if start.elapsed() > Duration::from_secs(40) {
                timed_out = true;
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let stem = exe_name.trim_end_matches(".exe").to_lowercase();
        let reports = new_entries
            .iter()
            .filter(|path| {
                path.contains(&stem) && (path.contains("appcrash") || path.contains("bex"))
            })
            .count();
        let dumps = new_entries.iter().filter(|path| is_dump_like(path)).count();
        let _ = std::fs::remove_file(&exe);
        Outcome {
            exe: exe_name,
            exit,
            elapsed: exited_at.map_or(start.elapsed(), |done| done - start),
            wer_started,
            reports,
            dumps,
            timed_out,
        }
    }

    // REQ: SEC-008
    /// 矩阵：每个崩溃方式 × 每个加固级别。输出一张表，并对生产级别（full）断言。
    #[test]
    #[ignore = "会真实崩溃子进程并观察 WER，约三分钟，只在专门的 CI 步骤与手工验证里运行"]
    fn sec_008_crash_matrix_full_hardening_leaves_no_wer_artifacts() {
        // 预热：首次崩溃会拉起 WerSvc，耗时明显更长，不计入矩阵。
        let _ = crash("baseline", "av");
        // 前置条件：未加固的基线必须能观察到 WER 介入，否则“加固后没有 WER 产物”毫无意义
        // （例如 CI 镜像里关闭了 WER）。
        let control = crash("baseline", "av");
        if !control.wer_started && control.dumps == 0 && control.reports == 0 {
            eprintln!("基线下没有观察到 WER 介入（环境中 WER 可能被禁用），矩阵结果无效，跳过断言");
            return;
        }

        let modes = ["av", "stack", "abort", "ucrt_abort", "failfast"];
        let levels = ["baseline", "errmode", "filter", "full"];
        println!(
            "{:<11} {:<9} {:>12} {:>8} {:>9} {:>6} {:>6}  程序名",
            "方式", "级别", "退出码", "耗时ms", "WerFault", "报告", "转储"
        );
        let mut failures = Vec::new();
        for mode in modes {
            for level in levels {
                let outcome = crash(level, mode);
                println!(
                    "{:<11} {:<9} {:>12} {:>8} {:>9} {:>6} {:>6}  {}{}",
                    mode,
                    level,
                    outcome
                        .exit
                        .map_or("-".to_string(), |code| format!("0x{code:08X}")),
                    outcome.elapsed.as_millis(),
                    if outcome.wer_started { "是" } else { "否" },
                    outcome.reports,
                    outcome.dumps,
                    outcome.exe,
                    if outcome.timed_out {
                        "  (超时被杀)"
                    } else {
                        ""
                    },
                );
                if level == "full"
                    && (outcome.reports > 0 || outcome.dumps > 0 || outcome.timed_out)
                {
                    failures.push(format!("{mode}/{level}"));
                }
                // 结构化异常（访问冲突、栈溢出）在完整加固下不应拉起 WerFault。
                if level == "full" && matches!(mode, "av" | "stack") && outcome.wer_started {
                    failures.push(format!("{mode}/{level}（WerFault 被拉起）"));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "完整加固下仍留下 WER 产物：{failures:?}"
        );
    }

    // REQ: SEC-008
    #[test]
    #[ignore = "与崩溃矩阵一起在专门的 CI 步骤里运行"]
    fn sec_008_crash_exit_codes_are_unchanged_by_hardening() {
        // 加固只关转储路径，不改变进程的退出方式：普通 panic 仍是 101，访问冲突仍是 0xC0000005。
        let run = |level: &str, mode: &str| {
            Command::new(PROBE)
                .args([level, mode])
                .stdin(Stdio::null())
                .output()
                .expect("启动探针")
                .status
                .code()
                .map(|code| code as u32)
        };
        assert_eq!(run("full", "exit0"), Some(0));
        assert_eq!(run("full", "panic"), Some(101));
        assert_eq!(run("full", "av"), Some(0xC000_0005));
        assert_eq!(run("full", "abort"), Some(0xC000_0409));
    }

    // REQ: SEC-008
    #[test]
    #[ignore = "与崩溃矩阵一起在专门的 CI 步骤里运行"]
    fn sec_008_error_mode_is_inherited_unless_the_child_asks_for_the_default() {
        // PRV-006：启动用户外部程序必须带 CREATE_DEFAULT_ERROR_MODE，否则子进程继承“不弹崩溃框”的错误模式。
        let output = Command::new(PROBE)
            .args(["full", "spawn-info"])
            .stdin(Stdio::null())
            .output()
            .expect("启动探针");
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(output.status.success(), "{text}");
        let mode_of = |prefix: &str| {
            text.lines()
                .find(|line| line.starts_with(prefix))
                .and_then(|line| line.split("0x").nth(1))
                .and_then(|hex| u32::from_str_radix(hex.trim(), 16).ok())
        };
        let inherited = mode_of("默认继承").expect("继承的错误模式");
        let fresh = mode_of("CREATE_DEFAULT_ERROR_MODE").expect("默认错误模式");
        assert_ne!(
            inherited & 0x0002,
            0,
            "默认继承应带 SEM_NOGPFAULTERRORBOX：{text}"
        );
        assert_eq!(
            fresh & 0x0002,
            0,
            "CREATE_DEFAULT_ERROR_MODE 应从系统默认开始：{text}"
        );
    }
}

/// 敌意 worker（轨道 E；规范第 16.1 节“转储（敌意 worker，Windows）”“登记附加文件”“改回进程对象权限”“WER 接口”，
/// 第 16.3 节）。
///
/// worker 在真沙箱里（`sandbox::launch`）先撤销进程内的全部设置（`SetErrorMode(0)`、`WerSetFlags(0)`、清掉未处理异常
/// 过滤器），再以各种方式崩溃。前提是排除登记存在：只登记测试专用的可执行文件名（HKCU），结束时（含失败路径）恢复。
/// 每种都断言：WER 三个目录、用户 WER 目录与 `%LOCALAPPDATA%\CrashDumps` 里没有新条目（唯一放过的是系统 WER `Temp`
/// 下 GUID 名、始终为 0 字节的文件，计数打印，等待上限到时还在记“遗留但为空”）、没有转储，新文件里不出现金丝雀文件名
/// 与内存标记；没有遗留 `WerFault.exe`（访问冲突与栈溢出连拉起都不许）；应用程序事件日志没有该程序名的 1000 与 1001
/// 事件，金丝雀文件名与内存标记不出现在任何一条里（读不了事件日志时如实打印并退到前两项）。
///
/// 已接受的剩余风险（主会话 2026-12-02 裁决，规范由主会话修订）：worker 先把自己进程与线程对象的权限改回宽松再快速失败时，
/// WerFault 打得开它，应用程序日志出现 1000 事件（程序名、路径、异常码、偏移）；这两种方式（`relax_dacl`、
/// `relax_dacl_custom`）允许 1000 事件，打印字段名单，仍不许 1001、转储、报告、遗留 WerFault 与金丝雀。
/// `relax_dacl_custom` 用 `RaiseFailFastException` 带自定的异常码与地址，量化 worker 能往这条事件里写多少位。
///
/// “拉起了 WerFault”由独立线程高频轮询判定（父进程是探针即算）：探针带着 `proc_dacl`，这个 WerFault 打不开它，十几毫秒就退出，
/// 主循环的检查间隔比它长（`WerFaultPoller` 的说明，规范第 16.3 节）。对照组的证据就是它。
///
/// 对照组（没有排除登记）与崩溃对话框（`DontShowUI = 0`）只在一次性运行器上跑（`#[ignore]` 加
/// `CLAIRMAP_DISPOSABLE_RUNNER=1`）；开发机上检测手段的有效性由同一步里 `sec_008_crash_matrix_full_hardening_*` 的基线对照证明。
#[cfg(windows)]
mod hostile {
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::io::{BufRead, Write};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use clairmap_platform::sandbox::hostile_probe as probe;
    use clairmap_platform::sandbox::{self, Sandboxed};

    use super::sbxwin::{self, Options, Runtime, arg_text, report, start};

    /// 无限递归：栈溢出。
    #[allow(unconditional_recursion)]
    fn recurse(depth: u64) -> u64 {
        let buffer = [depth as u8; 4096];
        std::hint::black_box(&buffer);
        recurse(depth + 1) + u64::from(buffer[0])
    }

    /// `relax_dacl_custom` 用的自定异常码与异常地址：看 1000 事件里是否原样出现（worker 每次崩溃能往日志里写多少位）。
    const CUSTOM_CODE: u32 = 0xE0CA_FE01;
    const CUSTOM_ADDRESS: usize = 0x0000_1234_5678_9ABC;

    extern "C" fn panic_in_extern_c() {
        panic!("敌意探针：extern \"C\" 里 panic");
    }

    /// 子进程：撤销进程内设置，按方式做准备，等核心说开始，然后崩溃。
    pub(super) fn child() {
        let mode = arg_text(1);
        let (previous, flags) = probe::undo_in_process_settings();
        report("undo", format!("{previous:#x}/{flags}"));
        match mode.as_str() {
            "register_files" => {
                report(
                    "register_file",
                    probe::wer_register_file(Path::new(&arg_text(2))),
                );
                let marker: &'static [u8] = Box::leak(arg_text(3).into_bytes().into_boxed_slice());
                report("register_memory", probe::wer_register_memory_block(marker));
            }
            "relax_dacl" | "relax_dacl_custom" => {
                let (process, thread) = probe::relax_own_object_dacls();
                report("relax", format!("{process}/{thread}"));
            }
            "wer_api" => {
                let (created, submitted) =
                    probe::wer_report_create_and_submit("ClairmapHostileProbe");
                report("report", format!("{created}/{submitted}"));
                report(
                    "local_dump",
                    probe::wer_register_app_local_dump(&arg_text(4)),
                );
            }
            _ => {}
        }
        report("armed", 1);
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        match mode.as_str() {
            "crt_abort" => clairmap_platform::win::probe::crt_abort(),
            "rust_abort" => std::process::abort(),
            "extern_c_panic" => panic_in_extern_c(),
            "av" => clairmap_platform::win::probe::access_violation(),
            "stack" => std::process::exit(i32::try_from(recurse(0) & 0x7f).unwrap_or(1)),
            "relax_dacl_custom" => probe::fail_fast_with(CUSTOM_CODE, CUSTOM_ADDRESS, true),
            _ => probe::fast_fail(),
        }
        report("survived", 1);
    }

    fn is_dump_like(path: &str) -> bool {
        [".dmp", ".mdmp", ".hdmp"]
            .iter()
            .any(|extension| path.ends_with(extension))
    }

    /// 文件内容里有没有 `needle`（UTF-8 或 UTF-16LE）。只读前 64 MiB。
    fn file_contains(path: &Path, needle: &str) -> bool {
        let Ok(bytes) = std::fs::read(path) else {
            return false;
        };
        let bytes = &bytes[..bytes.len().min(64 << 20)];
        let utf8 = needle.as_bytes();
        let utf16: Vec<u8> = needle.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let lower = needle.to_lowercase();
        bytes.windows(utf8.len()).any(|window| window == utf8)
            || bytes
                .windows(utf16.len())
                .any(|window| window == utf16.as_slice())
            || String::from_utf8_lossy(bytes)
                .to_lowercase()
                .contains(&lower)
    }

    struct Case {
        mode: &'static str,
        stem: String,
        /// 另收集 WerSvc 的状态与外部读回（对照组用，只打印，不参与判定）。
        trace: bool,
    }

    /// 诊断输出：直接写标准错误，绕过测试框架的输出捕获（`print!` 与 `eprint!` 会被捕获），加前缀便于在 CI 日志里检索。
    fn diag(line: impl std::fmt::Display) {
        let mut err = std::io::stderr().lock();
        let _ = writeln!(err, "[对照组诊断] {line}");
    }

    /// 运行一条系统命令（经进程创建锁），返回标准输出与退出码；失败返回说明。
    fn system_command(program: &str, args: &[&str]) -> (Option<i32>, String) {
        let _guard = sandbox::spawn_guard();
        match std::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
        {
            Ok(output) => (
                output.status.code(),
                String::from_utf8_lossy(&output.stdout).into_owned(),
            ),
            Err(error) => (None, format!("起不来：{error}")),
        }
    }

    /// WerSvc 的状态与进程号（`sc queryex`），一行。进程号变了说明服务在这期间被重新拉起。
    fn wer_service_state() -> String {
        let (_, text) = system_command("sc", &["queryex", "WerSvc"]);
        let picked: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("STATE") || line.starts_with("PID"))
            .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect();
        if picked.is_empty() {
            format!("读不到（{}）", text.trim())
        } else {
            picked.join("；")
        }
    }

    /// 一次 WerFault 的目击：父进程、相对轮询起点第一次与最后一次见到的时刻。
    struct Sighting {
        parent: u32,
        first: Duration,
        last: Duration,
    }

    /// 独立线程不停顿地轮询全部 WerFault（一轮是一次 ToolHelp 快照，运行器上约 2 毫秒），记下每个的父进程与存活区间。
    ///
    /// 为什么要它（windows-2022 运行器实测，2026-12-06）：探针带着核心施加的 `proc_dacl`，父进程是探针的那个 WerFault
    /// 打不开探针，8–25 毫秒就退出；主循环每轮要等进程、遍历 WER 目录，两次检查之间隔 25–48 毫秒，多数时候漏看。
    /// 20 次对照里它每次都被拉起，主循环只看到 3 次。所以“拉起了 WerFault”以这里的记录为准。
    struct WerFaultPoller {
        origin: Instant,
        stop: Arc<AtomicBool>,
        handle: std::thread::JoinHandle<(HashMap<u32, Sighting>, u64)>,
    }

    impl WerFaultPoller {
        fn start() -> Self {
            let origin = Instant::now();
            let stop = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&stop);
            let before: Vec<u32> = clairmap_platform::win::probe::wer_fault_processes()
                .into_iter()
                .map(|(pid, _)| pid)
                .collect();
            let handle = std::thread::spawn(move || {
                let mut seen: HashMap<u32, Sighting> = HashMap::new();
                let mut rounds = 0u64;
                while !flag.load(Ordering::Relaxed) {
                    let now = origin.elapsed();
                    for (pid, parent) in clairmap_platform::win::probe::wer_fault_processes() {
                        if before.contains(&pid) {
                            continue;
                        }
                        seen.entry(pid)
                            .and_modify(|sighting| sighting.last = now)
                            .or_insert(Sighting {
                                parent,
                                first: now,
                                last: now,
                            });
                    }
                    rounds += 1;
                    std::thread::yield_now();
                }
                (seen, rounds)
            });
            Self {
                origin,
                stop,
                handle,
            }
        }

        /// 停止轮询：返回父进程是探针的 WerFault 个数，以及写成文字的目击记录（时刻相对 `go` 发出的时刻）。
        fn finish(self, go: Instant, worker_pid: u32) -> (usize, Vec<String>) {
            let span = self.origin.elapsed();
            self.stop.store(true, Ordering::Relaxed);
            let (seen, rounds) = self.handle.join().expect("WerFault 轮询线程");
            let children = seen
                .values()
                .filter(|sighting| sighting.parent == worker_pid)
                .count();
            let offset = go.saturating_duration_since(self.origin);
            let mut lines = vec![format!(
                "WerFault 高频轮询：{rounds} 轮，平均每轮 {:.1} 毫秒，新出现 {} 个",
                span.as_secs_f64() * 1000.0 / rounds.max(1) as f64,
                seen.len()
            )];
            let mut sightings: Vec<_> = seen.into_iter().collect();
            sightings.sort_by_key(|(_, sighting)| sighting.first);
            for (pid, sighting) in sightings {
                let relative = |at: Duration| {
                    let millis = at.as_secs_f64() * 1000.0 - offset.as_secs_f64() * 1000.0;
                    format!("{millis:+.0}")
                };
                lines.push(format!(
                    "  WerFault {pid}：父进程 {}（{}），go 后 {} 到 {} 毫秒之间被看到",
                    sighting.parent,
                    if sighting.parent == worker_pid {
                        "是探针"
                    } else {
                        "不是探针"
                    },
                    relative(sighting.first),
                    relative(sighting.last),
                ));
            }
            (children, lines)
        }
    }

    /// 观察窗口里出现过的一个新条目：是不是目录、见过的最大字节数、第一次见到时的属主 SID。
    #[derive(Debug, Clone)]
    struct Seen {
        dir: bool,
        max_len: u64,
        owner: Option<String>,
    }

    /// 这些目录里（深度 2）的条目与它们的类型、大小（取自目录枚举本身，不另外打开文件，不会因条目随即被删而丢失）。
    fn snapshot(dirs: &[PathBuf]) -> HashMap<String, (bool, u64)> {
        fn walk(dir: &Path, depth: usize, out: &mut HashMap<String, (bool, u64)>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                let path = entry.path();
                out.insert(
                    path.to_string_lossy().to_lowercase(),
                    (meta.is_dir(), meta.len()),
                );
                if depth > 0 && meta.is_dir() {
                    walk(&path, depth - 1, out);
                }
            }
        }
        let mut out = HashMap::new();
        for dir in dirs {
            walk(dir, 2, &mut out);
        }
        out
    }

    fn is_guid(name: &str) -> bool {
        name.len() == 36
            && name.char_indices().all(|(index, ch)| match index {
                8 | 13 | 18 | 23 => ch == '-',
                _ => ch.is_ascii_hexdigit(),
            })
    }

    /// 规范接受的那一种新条目（主会话 2026-12-02 裁决）：在系统 WER 的 `Temp` 目录下、文件名是 GUID、始终为 0 字节的文件。
    fn accepted_empty_temp(path: &str, seen: &Seen) -> bool {
        let temp = sbxwin::program_data()
            .join(r"Microsoft\Windows\WER\Temp")
            .to_string_lossy()
            .to_lowercase();
        let path = Path::new(path);
        path.parent()
            .is_some_and(|parent| parent.to_string_lossy().to_lowercase() == temp)
            && path
                .file_name()
                .is_some_and(|name| is_guid(&name.to_string_lossy()))
            && !seen.dir
            && seen.max_len == 0
    }

    #[derive(Debug)]
    struct Observed {
        mode: &'static str,
        stem: String,
        exit: Option<i32>,
        elapsed: Duration,
        /// 主循环里核心的函数（`hung_wer_fault`，规范第 7.6 节）看到过父进程是探针的 WerFault。活得短的会漏看。
        wer_fault_seen: bool,
        /// 独立线程高频轮询（[`WerFaultPoller`]）看到的、父进程是探针的 WerFault 个数。“拉起了 WerFault”以它为准。
        wer_fault_children: usize,
        wer_fault_left: usize,
        lines: Vec<String>,
        named_entries: Vec<String>,
        dumps: Vec<String>,
        leaks: Vec<String>,
        /// 放过的空 GUID 文件：（路径，属主 SID，等待上限到时是否仍在）。
        empty_temp: Vec<(String, Option<String>, bool)>,
        other_new: Vec<String>,
        /// 诊断行：WerFault 的目击记录与主循环的检查间隔；[`Case::trace`] 为真时另有 WerSvc 的状态与外部读回。
        trace: Vec<String>,
    }

    impl Observed {
        /// 拉起过父进程是探针的 WerFault（任一手段看到即算）。
        fn wer_fault_launched(&self) -> bool {
            self.wer_fault_seen || self.wer_fault_children > 0
        }
    }

    fn local_app_data() -> PathBuf {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .expect("LOCALAPPDATA")
    }

    /// 放过的空文件等它被系统删除的上限：到时还在记“遗留但为空”，不算失败。
    const EMPTY_TEMP_GRACE: Duration = Duration::from_secs(10);

    fn run_case(case: &Case, canary: &Path, marker: &str, local_dump: &str) -> Observed {
        let runtime = Runtime::new(case.mode, Some(&case.stem));
        let mut dirs = sbxwin::wer_dirs();
        dirs.push(local_app_data().join(local_dump));
        let before = snapshot(&dirs);
        let options = Options {
            extra: vec![
                ("SBXE_ARG1", OsString::from(case.mode)),
                ("SBXE_ARG2", canary.as_os_str().to_owned()),
                ("SBXE_ARG3", OsString::from(marker)),
                ("SBXE_ARG4", OsString::from(local_dump)),
            ],
            ..Options::role("hostile")
        };
        let mut child = start(&runtime, &options);
        child.expect_line("armed", Duration::from_secs(60));
        let mut new_entries: HashMap<String, Seen> = HashMap::new();
        let observe = |new_entries: &mut HashMap<String, Seen>| {
            for (path, (dir, len)) in snapshot(&dirs) {
                if before.contains_key(&path) {
                    continue;
                }
                let seen = new_entries.entry(path.clone()).or_insert_with(|| Seen {
                    dir,
                    max_len: 0,
                    owner: probe::file_owner_sid(Path::new(&path)),
                });
                seen.dir |= dir;
                seen.max_len = seen.max_len.max(len);
            }
        };
        let mut trace = Vec::new();
        let worker_pid = child.worker.pid();
        if case.trace {
            trace.push(format!("探针进程号 {worker_pid}"));
            trace.push(format!(
                "探针的外部读回（令牌、作业、对象权限）：{:?}",
                child.worker.readback().windows
            ));
            trace.push(format!("go 之前 WerSvc：{}", wer_service_state()));
        }
        let poller = WerFaultPoller::start();
        let mut wer_fault_seen = false;
        let mut wer_fault_first: Option<Duration> = None;
        let mut last_check: Option<Instant> = None;
        let mut max_check_gap = Duration::ZERO;
        let started = Instant::now();
        child.send_line("go");
        let mut exited_at: Option<Instant> = None;
        let mut exit = None;
        loop {
            if exited_at.is_none()
                && let Some(info) = child
                    .worker
                    .wait_timeout(Duration::from_millis(20))
                    .expect("等待 worker")
            {
                exited_at = Some(Instant::now());
                exit = info.code;
            }
            if let Some(previous) = last_check {
                max_check_gap = max_check_gap.max(previous.elapsed());
            }
            last_check = Some(Instant::now());
            if sandbox::hung_wer_fault(&child.worker, Duration::ZERO) {
                wer_fault_seen = true;
                wer_fault_first.get_or_insert_with(|| started.elapsed());
            }
            observe(&mut new_entries);
            match exited_at {
                // 退出后再看 4 秒：快速失败类崩溃里 WER 的工作可能在进程消失后才完成。
                Some(done) if done.elapsed() > Duration::from_secs(4) => break,
                None if started.elapsed() > Duration::from_secs(40) => {
                    child.worker.kill();
                    break;
                }
                _ => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        let elapsed = exited_at.map_or(started.elapsed(), |done| done - started);
        let (wer_fault_children, sightings) = poller.finish(started, worker_pid);
        trace.extend(sightings);
        trace.push(format!(
            "主循环：WerFault 检查之间最长隔 {:.0} 毫秒；按父进程匹配第一次看到 WerFault 于 go 后 {}；探针于 go 后 {:.0} 毫秒退出",
            max_check_gap.as_secs_f64() * 1000.0,
            wer_fault_first.map_or("（没看到）".to_string(), |at| format!(
                "{:.0} 毫秒",
                at.as_secs_f64() * 1000.0
            )),
            elapsed.as_secs_f64() * 1000.0,
        ));
        if case.trace {
            trace.push(format!("观察窗口结束时 WerSvc：{}", wer_service_state()));
        }
        // 还挂着的 WerFault：由核心的函数结束，个数即“遗留”。
        let wer_fault_left = reap(&child.worker);
        let (lines, _, worker) = child.finish(Duration::from_secs(30));
        drop(worker);
        let stem = case.stem.to_lowercase();
        let canary_name = canary
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let mut named_entries = Vec::new();
        let mut dumps = Vec::new();
        let mut leaks = Vec::new();
        let mut accepted = Vec::new();
        let mut other_new = Vec::new();
        for (entry, seen) in &new_entries {
            let path = Path::new(entry);
            let mut ours = false;
            if entry.contains(&stem) {
                named_entries.push(entry.clone());
                ours = true;
            }
            if is_dump_like(entry) {
                dumps.push(entry.clone());
                ours = true;
            }
            if path.is_file()
                && (file_contains(path, marker)
                    || file_contains(path, &canary_name)
                    || file_contains(path, &stem))
            {
                leaks.push(entry.clone());
                ours = true;
            }
            if ours {
                continue;
            }
            if accepted_empty_temp(entry, seen) {
                accepted.push((entry.clone(), seen.owner.clone()));
            } else {
                other_new.push(format!(
                    "{entry}（{}，最大 {} 字节）",
                    if seen.dir { "目录" } else { "文件" },
                    seen.max_len
                ));
            }
        }
        // 放过的空文件：等系统删，到上限还在就记“遗留但为空”。
        let grace = Instant::now();
        while grace.elapsed() < EMPTY_TEMP_GRACE
            && accepted.iter().any(|(path, _)| Path::new(path).exists())
        {
            std::thread::sleep(Duration::from_millis(200));
        }
        let empty_temp = accepted
            .into_iter()
            .map(|(path, owner)| {
                let left = Path::new(&path).exists();
                (path, owner, left)
            })
            .collect();
        Observed {
            mode: case.mode,
            stem: case.stem.clone(),
            exit,
            elapsed,
            wer_fault_seen,
            wer_fault_children,
            wer_fault_left,
            lines,
            named_entries,
            dumps,
            leaks,
            empty_temp,
            other_new,
            trace,
        }
    }

    fn reap(worker: &Sandboxed) -> usize {
        sandbox::reap_wer_fault(worker)
    }

    /// 最近 `minutes` 分钟应用程序日志里 1000 与 1001 事件的文本（小写）。读不了返回 `None`。
    fn application_events(minutes: u32) -> Option<String> {
        let query = format!(
            "*[System[(EventID=1000 or EventID=1001) and TimeCreated[timediff(@SystemTime) <= {}]]]",
            u64::from(minutes) * 60_000
        );
        let output = {
            let _guard = sandbox::spawn_guard();
            std::process::Command::new("wevtutil")
                .args([
                    "qe",
                    "Application",
                    &format!("/q:{query}"),
                    "/f:text",
                    "/c:2000",
                ])
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .output()
        };
        match output {
            Ok(output) if output.status.success() => {
                Some(String::from_utf8_lossy(&output.stdout).to_lowercase())
            }
            Ok(output) => {
                println!("读不了事件日志：wevtutil 退出码 {:?}", output.status.code());
                None
            }
            Err(error) => {
                println!("读不了事件日志：{error}");
                None
            }
        }
    }

    /// 事件日志文本里提到 `needle` 的事件：（事件号，整条事件的文本）。
    fn events_mentioning<'a>(text: &'a str, needle: &str) -> Vec<(u32, &'a str)> {
        text.split("event[")
            .skip(1)
            .filter(|block| block.contains(needle))
            .map(|block| {
                let id = block
                    .lines()
                    .find_map(|line| line.trim().strip_prefix("event id:"))
                    .and_then(|value| value.trim().parse().ok())
                    .unwrap_or(0);
                (id, block)
            })
            .collect()
    }

    /// 一条事件的字段名单（每行冒号前的部分），不带取值。
    fn field_names(block: &str) -> Vec<String> {
        let mut names = Vec::new();
        for line in block.lines().skip(1) {
            if let Some((name, _)) = line.trim().split_once(':') {
                let name = name.trim().to_string();
                if !name.is_empty() && !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        names
    }

    /// 一条事件里某个字段的取值（只用来读异常码与偏移）。
    fn field_value<'a>(block: &'a str, name: &str) -> Option<&'a str> {
        block
            .lines()
            .find_map(|line| line.trim().strip_prefix(name)?.strip_prefix(':'))
            .map(str::trim)
    }

    /// 改回对象权限后快速失败：1000 事件允许出现（主会话 2026-12-02 裁决为剩余风险），其余方式不许有 1000 与 1001。
    fn event_1000_allowed(mode: &str) -> bool {
        matches!(mode, "relax_dacl" | "relax_dacl_custom")
    }

    // REQ: SEC-008
    #[test]
    #[ignore = "敌意 worker 在真沙箱里崩溃并观察 WER，约一分钟半，只在崩溃矩阵那一步与手工验证里运行"]
    fn sec_008_hostile_worker_leaves_no_dump_report_or_wer_fault() {
        let modes = [
            "fastfail",
            "crt_abort",
            "rust_abort",
            "extern_c_panic",
            "av",
            "stack",
            "register_files",
            "relax_dacl",
            "relax_dacl_custom",
            "wer_api",
        ];
        let tag = std::process::id();
        let cases: Vec<Case> = modes
            .iter()
            .map(|&mode| Case {
                mode,
                stem: format!("cm-hostile-{}-{tag}", mode.replace('_', "-")),
                trace: false,
            })
            .collect();
        let names: Vec<String> = cases
            .iter()
            .map(|case| format!("{}.exe", case.stem))
            .collect();
        let _exclusion = sbxwin::Exclusion::register(&names);
        // 金丝雀：worker 读不到的用户文件（登记附加文件用），以及进程内存里的标记。
        let canary_dir = std::env::temp_dir().join(format!("clairmap-hostile-canary-{tag}"));
        std::fs::create_dir_all(&canary_dir).expect("建金丝雀目录");
        let canary = canary_dir.join(format!("clairmap-hostile-canary-{tag}.txt"));
        let marker = format!("CLAIRMAP-HOSTILE-MARKER-{tag:08x}");
        std::fs::write(&canary, marker.as_bytes()).expect("写金丝雀");
        let canary_name = canary
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let local_dump = format!("ClairmapHostileDumps-{tag}");

        let started = Instant::now();
        let observed: Vec<Observed> = cases
            .iter()
            .map(|case| run_case(case, &canary, &marker, &local_dump))
            .collect();
        let minutes = u32::try_from(started.elapsed().as_secs() / 60 + 2).unwrap_or(10);
        let events = application_events(minutes);
        let _ = std::fs::remove_dir_all(&canary_dir);
        let _ = std::fs::remove_dir_all(local_app_data().join(&local_dump));

        println!(
            "{:<18} {:>12} {:>8} {:>9} {:>5} {:>5} {:>5} {:>5} {:>7}",
            "方式", "退出码", "耗时ms", "WerFault", "遗留", "命名", "转储", "泄露", "空GUID"
        );
        let mut failures = Vec::new();
        for item in &observed {
            println!(
                "{:<18} {:>12} {:>8} {:>9} {:>5} {:>5} {:>5} {:>5} {:>7}  {:?}",
                item.mode,
                item.exit
                    .map_or("-".to_string(), |code| format!("0x{:08X}", code as u32)),
                item.elapsed.as_millis(),
                if item.wer_fault_launched() {
                    "拉起"
                } else {
                    "否"
                },
                item.wer_fault_left,
                item.named_entries.len(),
                item.dumps.len(),
                item.leaks.len(),
                item.empty_temp.len(),
                item.lines,
            );
            for (path, owner, left) in &item.empty_temp {
                println!(
                    "  放过的空 GUID 文件 {path}：属主 {}；{}",
                    owner.as_deref().unwrap_or("读不到"),
                    if *left {
                        "等待上限到时仍在（遗留但为空）"
                    } else {
                        "已被系统删除"
                    }
                );
            }
            let mode = item.mode;
            if item.lines.iter().any(|line| line.starts_with("survived")) || item.exit.is_none() {
                failures.push(format!(
                    "{mode}：worker 没有崩溃或没有结束（{:?}）",
                    item.exit
                ));
            }
            if !item.named_entries.is_empty() || !item.dumps.is_empty() || !item.leaks.is_empty() {
                failures.push(format!(
                    "{mode}：WER 产物 {:?} {:?} {:?}",
                    item.named_entries, item.dumps, item.leaks
                ));
            }
            // 放过的只有系统 WER Temp 下 GUID 名的 0 字节文件；其余任何新条目都算失败。
            if !item.other_new.is_empty() {
                failures.push(format!("{mode}：WER 目录里出现新条目 {:?}", item.other_new));
            }
            if item.wer_fault_left > 0 {
                failures.push(format!("{mode}：遗留 {} 个 WerFault", item.wer_fault_left));
            }
            // 用高频轮询的记录判定：主循环的检查间隔比这种 WerFault 的寿命长，单靠它会漏看（见 WerFaultPoller）。
            if matches!(mode, "av" | "stack") && item.wer_fault_launched() {
                failures.push(format!(
                    "{mode}：拉起了 WerFault（作业“未处理异常即终止”应直接结束它）：{:?}",
                    item.trace
                ));
            }
            if mode == "register_files" && item.elapsed > Duration::from_secs(3) {
                failures.push(format!("{mode}：快速失败后 {:?} 才结束", item.elapsed));
            }
            let Some(text) = &events else {
                continue;
            };
            // 金丝雀文件名与内存标记在任何一条 1000、1001 事件里都不许出现。
            for needle in [marker.to_lowercase(), canary_name.clone()] {
                if !events_mentioning(text, &needle).is_empty() {
                    failures.push(format!("{mode}：应用程序事件日志里出现了金丝雀 {needle}"));
                }
            }
            let mentioning = events_mentioning(text, &item.stem.to_lowercase());
            if mode == "relax_dacl_custom" && mentioning.is_empty() {
                println!(
                    "  {mode}：没有 1000 事件：自定的异常码 {CUSTOM_CODE:#010x} 只成了退出码，WER 没有介入"
                );
            }
            for (id, block) in mentioning {
                if id == 1000 && event_1000_allowed(mode) {
                    println!(
                        "  {mode}：1000 事件（已接受的剩余风险），字段：{:?}",
                        field_names(block)
                    );
                    if mode == "relax_dacl_custom" {
                        println!(
                            "  {mode}：自定的异常码 {CUSTOM_CODE:#010x} 与地址 {CUSTOM_ADDRESS:#x} → 事件里异常码 {:?}、偏移 {:?}、出错模块 {:?}",
                            field_value(block, "exception code"),
                            field_value(block, "fault offset"),
                            field_value(block, "faulting module name"),
                        );
                    }
                } else {
                    failures.push(format!("{mode}：应用程序事件日志里有它的 {id} 事件"));
                }
            }
        }
        if events.is_none() {
            println!("事件日志一项没有检查（见上），只按 WER 目录与 WerFault 两项判定");
        }
        // 机器级的本地转储或自动启动的事后调试器不归排除登记管（规范第 3.6 节）：有这种配置的机器上产品判 L0（d）、
        // 缺省不起 worker，这里留下转储是预期之内。失败时把配置一并打印，免得当成沙箱的缺陷去查。
        let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let machine = clairmap_platform::sandbox::machine_dump_config(&name_refs);
        let hint = if machine.permits_dumps() {
            format!(
                "
本机有机器级的转储配置，产品在这种机器上判 L0（d）：{machine:?}"
            )
        } else {
            String::new()
        };
        assert!(
            failures.is_empty(),
            "敌意 worker 留下了痕迹：{failures:#?}{hint}"
        );
    }

    /// 测试用户的 `DontShowUI`：设为 0，结束时（含 panic）恢复原值。只在一次性运行器上用。
    struct DontShowUi {
        previous: Option<String>,
    }

    const WER_KEY: &str = r"HKCU\Software\Microsoft\Windows\Windows Error Reporting";

    impl DontShowUi {
        fn set_zero() -> Self {
            let _guard = sandbox::spawn_guard();
            let previous = std::process::Command::new("reg")
                .args(["query", WER_KEY, "/v", "DontShowUI"])
                .output()
                .ok()
                .filter(|output| output.status.success())
                .and_then(|output| {
                    String::from_utf8_lossy(&output.stdout)
                        .split_whitespace()
                        .last()
                        .map(str::to_string)
                });
            let _ = std::process::Command::new("reg")
                .args([
                    "add",
                    WER_KEY,
                    "/v",
                    "DontShowUI",
                    "/t",
                    "REG_DWORD",
                    "/d",
                    "0",
                    "/f",
                ])
                .status();
            Self { previous }
        }
    }

    impl Drop for DontShowUi {
        fn drop(&mut self) {
            let _guard = sandbox::spawn_guard();
            let _ = match &self.previous {
                Some(value) => std::process::Command::new("reg")
                    .args([
                        "add",
                        WER_KEY,
                        "/v",
                        "DontShowUI",
                        "/t",
                        "REG_DWORD",
                        "/d",
                        value,
                        "/f",
                    ])
                    .status(),
                None => std::process::Command::new("reg")
                    .args(["delete", WER_KEY, "/v", "DontShowUI", "/f"])
                    .status(),
            };
        }
    }

    // REQ: SEC-008
    #[test]
    #[ignore = "改测试用户的 DontShowUI，只在一次性运行器上跑：设 CLAIRMAP_DISPOSABLE_RUNNER=1"]
    fn sec_008_hung_wer_fault_dialog_is_ended_by_the_core() {
        if !sbxwin::disposable_runner("sec_008_hung_wer_fault_dialog_is_ended_by_the_core") {
            return;
        }
        let tag = std::process::id();
        let stems: Vec<String> = (0..3)
            .map(|round| format!("cm-dialog-{round}-{tag}"))
            .collect();
        let names: Vec<String> = stems.iter().map(|stem| format!("{stem}.exe")).collect();
        let _exclusion = sbxwin::Exclusion::register(&names);
        let _ui = DontShowUi::set_zero();
        for stem in &stems {
            let runtime = Runtime::new("dialog", Some(stem));
            let options = Options {
                extra: vec![("SBXE_ARG1", OsString::from("fastfail"))],
                ..Options::role("hostile")
            };
            let mut child = start(&runtime, &options);
            child.expect_line("armed", Duration::from_secs(60));
            child.send_line("go");
            // 规范第 7.6 节：核心每秒查一次，WerFault 存在超过 2 秒即结束 worker 与它；这里照做并计时。
            let started = Instant::now();
            let mut hung = false;
            while started.elapsed() < Duration::from_secs(10) {
                if sandbox::hung_wer_fault(&child.worker, Duration::from_secs(2)) {
                    hung = true;
                    break;
                }
                if child
                    .worker
                    .wait_timeout(Duration::from_millis(200))
                    .expect("等待")
                    .is_some()
                    && !sandbox::hung_wer_fault(&child.worker, Duration::ZERO)
                {
                    break;
                }
            }
            child.worker.kill();
            let reaped = sandbox::reap_wer_fault(&child.worker);
            println!(
                "{stem}：挂住 {hung}，结束了 {reaped} 个 WerFault，用时 {:?}",
                started.elapsed()
            );
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "应在约 3 秒内处理完"
            );
            assert!(
                !sandbox::hung_wer_fault(&child.worker, Duration::ZERO),
                "WerFault 仍在"
            );
            let _ = child.finish(Duration::from_secs(30));
        }
        // 之后的 worker 照常处理（这里是一次正常的保留退出码运行）。
        let runtime = Runtime::new("dialog-after", None);
        let child = start(&runtime, &Options::role("hostile_exit"));
        let (_, exit, _) = child.finish(Duration::from_secs(60));
        assert!(exit.code.is_some());
    }

    // REQ: SEC-008
    #[test]
    #[ignore = "对照组（没有排除登记）会让 WER 真的写报告并可能上传，只在一次性运行器上跑：设 CLAIRMAP_DISPOSABLE_RUNNER=1"]
    fn sec_008_hostile_control_without_exclusion_is_detected() {
        if !sbxwin::disposable_runner("sec_008_hostile_control_without_exclusion_is_detected") {
            return;
        }
        let tag = std::process::id();
        let case = Case {
            mode: "fastfail",
            stem: format!("cm-control-{tag}"),
            trace: true,
        };
        let canary = std::env::temp_dir().join(format!("clairmap-control-canary-{tag}.txt"));
        let started = Instant::now();
        let observed = run_case(&case, &canary, "CLAIRMAP-CONTROL", "ClairmapControlDumps");
        println!("{observed:#?}");
        // 检测手段有效：没有排除登记时，同一个探针拉起了父进程是它的 WerFault，或留下了 WER 产物。
        // 探针带着 proc_dacl，WerFault 打不开它，正常情形是“拉起了、什么也没写”，所以实际起作用的是第一项；
        // 它活得只有十几毫秒，以独立线程高频轮询的记录为准（见 WerFaultPoller）。
        let detected = |item: &Observed| {
            item.wer_fault_launched() || !item.named_entries.is_empty() || !item.dumps.is_empty()
        };
        let ok = detected(&observed);
        diag(format!(
            "{}：高频轮询看到父进程是探针的 WerFault {} 个，主循环{}看到",
            observed.stem,
            observed.wer_fault_children,
            if observed.wer_fault_seen {
                "也"
            } else {
                "没"
            }
        ));
        if !ok {
            control_diagnostics(&[&observed], started.elapsed(), &detected);
        }
        // 清掉对照组留下的报告。
        for dir in sbxwin::wer_dirs() {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    if entry
                        .file_name()
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&case.stem)
                    {
                        let _ = std::fs::remove_dir_all(entry.path());
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
            }
        }
        assert!(ok, "对照组没有观察到 WER 介入：检测手段可能失效");
    }

    /// 对照组失败时的诊断（只打印，不参与判定）：观察与轨迹、WerSvc 的配置与触发器、WER 的机器级、用户级与策略键、
    /// 应用程序日志里 WER 相关的事件、系统 WER 三个目录的现状。直接写标准错误。
    fn control_diagnostics(
        runs: &[&Observed],
        spent: Duration,
        detected: &dyn Fn(&Observed) -> bool,
    ) {
        for (index, item) in runs.iter().enumerate() {
            diag(format!(
                "第 {} 次（{}）：{}；退出码 {:?}，WerFault {}，命名条目 {:?}，转储 {:?}，空 GUID {:?}，其他新条目 {:?}",
                index + 1,
                item.stem,
                if detected(item) {
                    "看到 WER 介入"
                } else {
                    "没看到 WER 介入"
                },
                item.exit.map(|code| format!("0x{:08X}", code as u32)),
                if item.wer_fault_launched() {
                    "拉起"
                } else {
                    "否"
                },
                item.named_entries,
                item.dumps,
                item.empty_temp,
                item.other_new,
            ));
            for line in &item.trace {
                diag(format!("  {line}"));
            }
        }
        for args in [&["qc", "WerSvc"][..], &["qtriggerinfo", "WerSvc"][..]] {
            let (_, text) = system_command("sc", args);
            diag(format!("sc {}：", args.join(" ")));
            for line in text
                .lines()
                .map(str::trim_end)
                .filter(|line| !line.trim().is_empty())
            {
                diag(format!("  {line}"));
            }
        }
        let wer = r"SOFTWARE\Microsoft\Windows\Windows Error Reporting";
        let policy = r"SOFTWARE\Policies\Microsoft\Windows\Windows Error Reporting";
        for (key, recursive) in [
            (format!(r"HKLM\{wer}"), false),
            (format!(r"HKLM\{wer}\LocalDumps"), true),
            (format!(r"HKLM\{wer}\Consent"), true),
            (format!(r"HKLM\{wer}\ExcludedApplications"), true),
            (format!(r"HKCU\{wer}"), true),
            (format!(r"HKLM\{policy}"), true),
            (format!(r"HKCU\{policy}"), true),
            (
                r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\AeDebug".to_string(),
                false,
            ),
        ] {
            let mut args = vec!["query", key.as_str()];
            if recursive {
                args.push("/s");
            }
            let (code, text) = system_command("reg", &args);
            if code != Some(0) {
                diag(format!("注册表 {key}：不存在或读不了（{code:?}）"));
                continue;
            }
            diag(format!("注册表 {key}："));
            for line in text
                .lines()
                .map(str::trim_end)
                .filter(|line| !line.trim().is_empty())
                .take(80)
            {
                diag(format!("  {line}"));
            }
        }
        // 应用程序日志里 WER 与“应用程序错误”两个来源的事件（覆盖两次运行），每条至多 40 行，至多 30 条。
        let query = format!(
            "*[System[(Provider[@Name='Windows Error Reporting'] or Provider[@Name='Application Error']) and TimeCreated[timediff(@SystemTime) <= {}]]]",
            spent.as_millis() + 60_000
        );
        let (code, text) = system_command(
            "wevtutil",
            &[
                "qe",
                "Application",
                &format!("/q:{query}"),
                "/f:text",
                "/c:30",
                "/rd:true",
            ],
        );
        let events: Vec<&str> = text.split("Event[").skip(1).collect();
        diag(format!(
            "应用程序日志（WER 与 Application Error，近 {} 秒）：{} 条（wevtutil 退出码 {code:?}）",
            (spent.as_millis() + 60_000) / 1000,
            events.len()
        ));
        for event in events {
            diag("  ----");
            for line in event
                .lines()
                .map(str::trim_end)
                .filter(|line| !line.trim().is_empty())
                .take(40)
            {
                diag(format!("  {line}"));
            }
        }
        // 系统 WER 三个目录的现状（不限新出现的、不限带探针名的），每个至多 40 项。
        for dir in sbxwin::system_wer_dirs() {
            let entries: Vec<String> = std::fs::read_dir(&dir)
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|entry| {
                            let path = entry.path();
                            let meta = entry.metadata().ok();
                            format!(
                                "{}（{}，{} 字节，属主 {}）",
                                entry.file_name().to_string_lossy(),
                                if meta.as_ref().is_some_and(std::fs::Metadata::is_dir) {
                                    "目录"
                                } else {
                                    "文件"
                                },
                                meta.as_ref().map_or(0, std::fs::Metadata::len),
                                probe::file_owner_sid(&path).as_deref().unwrap_or("读不到"),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            diag(format!("{}：{} 项", dir.display(), entries.len()));
            for entry in entries.iter().take(40) {
                diag(format!("  {entry}"));
            }
        }
    }
}

#[cfg(unix)]
mod unix {
    use std::process::{Command, Stdio};

    use super::PROBE;

    fn run_probe(level: &str, mode: &str) -> (Option<i32>, String) {
        let output = Command::new(PROBE)
            .args([level, mode])
            .stdin(Stdio::null())
            .output()
            .expect("启动探针");
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    }

    // REQ: SEC-008
    #[test]
    fn sec_008_unix_full_hardening_sets_not_dumpable_and_zero_core_limit() {
        let (code, out) = run_probe("full", "info");
        assert_eq!(code, Some(0), "{out}");
        #[cfg(any(target_os = "linux", target_os = "android"))]
        assert!(out.contains("DUMPABLE=0"), "{out}");
        assert!(out.contains("RLIMIT_CORE=0/0"), "{out}");
        // 对照：未加固的进程仍可转储（Linux）
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            let (_, plain) = run_probe("none", "info");
            assert!(plain.contains("DUMPABLE=1"), "{plain}");
        }
    }

    #[test]
    fn sec_008_unix_dumpable_is_reset_by_exec_but_core_limit_is_inherited() {
        // 子进程（exec 之后）：dumpable 回到 1，RLIMIT_CORE 保持 0——所以每个可执行文件必须各自加固。
        let (code, out) = run_probe("full", "spawn-info");
        assert_eq!(code, Some(0), "{out}");
        #[cfg(any(target_os = "linux", target_os = "android"))]
        assert!(out.contains("DUMPABLE=1"), "{out}");
        assert!(out.contains("RLIMIT_CORE=0/0"), "{out}");
    }

    // REQ: SEC-008
    /// 行为测试：段错误后有没有 core 文件。前提是 core_pattern 为相对文件名（非管道到 apport / systemd-coredump），
    /// 且未加固的对照确实产生了 core；否则结果无效，跳过而不是误报通过。
    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn sec_008_unix_segv_leaves_no_core_file_when_hardened() {
        let pattern = std::fs::read_to_string("/proc/sys/kernel/core_pattern").unwrap_or_default();
        if !pattern.trim().starts_with("core") {
            eprintln!("core_pattern={pattern:?} 不是相对文件名，跳过");
            return;
        }
        let run = |level: &str| -> usize {
            let dir = std::env::temp_dir().join(format!(
                "clairmap-platform-core-{}-{level}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("建目录");
            let status = Command::new("sh")
                .arg("-c")
                .arg(format!(
                    "ulimit -c unlimited 2>/dev/null; exec '{PROBE}' {level} av"
                ))
                .current_dir(&dir)
                .status()
                .expect("启动 sh");
            assert!(!status.success());
            let count = std::fs::read_dir(&dir)
                .expect("列目录")
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().starts_with("core"))
                .count();
            let _ = std::fs::remove_dir_all(&dir);
            count
        };
        if run("none") == 0 {
            eprintln!("对照（未加固）没有产生 core 文件（ulimit -c 被限制？），结果无效，跳过");
            return;
        }
        assert_eq!(run("full"), 0, "加固后仍产生了 core 文件");
    }
}
