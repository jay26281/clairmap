//! 真 worker 程序在真实沙箱里的进程级测试（轨道 E；规范第 3.6、4.10、6.4、7.2、7.6、8 节，第 16.1 节“worker 的结束方式”）。
//!
//! 把 `clairmap-worker.exe` 以测试专用的文件名复制进一个授了权的临时 runtime 目录（不动产品真名 `clairmap-worker.exe` 的
//! 排除登记），用平台层真实的 `sandbox::launch` 启动，环境只有规范第 3.4 节的白名单；这里扮演核心：校验 `hello`、
//! 做外部读回、发 `task`、按范围答复取数。会改的机器状态只有测试专用文件名的 HKCU 排除登记，结束时（含失败路径）撤销。
#![cfg(all(windows, feature = "test-kinds"))]

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use clairmap_contracts::worker::{
    Done, DoneStatus, FrameHeader, FrameKind, Hello, IrBlocks, IrHead, MAX_FRAME_BYTES,
    MAX_READ_BYTES, NetCheck, ReadRequest, Task, TaskKind, TaskLimits, WORKER_PROTOCOL_VERSION,
    exit_code,
};
use clairmap_platform::sandbox::{
    self, HardeningCheck, LaunchSpec, Mitigation, MitigationForm, Observed, Sandboxed,
};
use sha2::{Digest, Sha256};

const CAPABILITY: &str = "clairmapWorkerEItRuntime";
const CONTAINER_PREFIX: &str = "clairmap-wke-it";
const MEMORY: u64 = 256 * 1024 * 1024;
const CPU_SECS: u64 = 60;
const DEADLINE: Duration = Duration::from_secs(60);

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

// ======================================================================
// 测试专用的 runtime 目录与排除登记
// ======================================================================

/// 授了权的临时 runtime 目录，里面是 `clairmap-worker.exe` 的副本（测试专用的文件名），并为这个文件名做了 HKCU 排除登记。
struct Runtime {
    dir: PathBuf,
    exe: PathBuf,
    stem: String,
}

impl Runtime {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let stem = format!(
            "clairmap-worker-e-{label}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(&stem);
        std::fs::create_dir_all(&dir).expect("建 runtime 目录");
        sandbox::grant_runtime_dir(&dir, CAPABILITY).expect("授权 runtime 目录");
        let exe = dir.join(format!("{stem}.exe"));
        // worker 的可执行文件：验证包里用 CLAIRMAP_TEST_WORKER 指定（测试程序与 worker 拷到别的机器上时构建路径不存在）。
        let source = std::env::var_os("CLAIRMAP_TEST_WORKER")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_clairmap-worker")));
        std::fs::copy(&source, &exe).expect("复制 clairmap-worker.exe");
        let name = format!("{stem}.exe");
        sandbox::register_wer_exclusion(&[&name]).expect("登记测试专用的 WER 排除");
        Self { dir, exe, stem }
    }

    fn exe_name(&self) -> String {
        format!("{}.exe", self.stem)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = sandbox::unregister_wer_exclusion(&[&self.exe_name()]);
        for _ in 0..60 {
            if std::fs::remove_dir_all(&self.dir).is_ok() || !self.dir.exists() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

/// WER 会落盘的位置：系统与用户 WER 的三个目录，加 `%LOCALAPPDATA%\CrashDumps`。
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

// ======================================================================
// 扮演核心
// ======================================================================

/// 一个在真沙箱里运行的 worker：核心一侧的三根管道（标准错误由后台线程读掉，只计字节数）。
struct Worker {
    worker: Sandboxed,
    stdin: Option<File>,
    stdout: File,
    stderr: Receiver<usize>,
}

impl Worker {
    fn launch(runtime: &Runtime, kind: &str) -> Worker {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
        let temp = runtime.dir.join("no-temp");
        let env: Vec<(&str, &OsStr)> = vec![
            ("SystemRoot", root.as_os_str()),
            ("PATH", runtime.dir.as_os_str()),
            ("TEMP", temp.as_os_str()),
            ("TMP", temp.as_os_str()),
            ("OMP_NUM_THREADS", OsStr::new("1")),
            ("OPENBLAS_NUM_THREADS", OsStr::new("1")),
            ("MKL_NUM_THREADS", OsStr::new("1")),
        ];
        let version = WORKER_PROTOCOL_VERSION.to_string();
        let args = [kind, version.as_str()];
        let spec = LaunchSpec {
            exe: &runtime.exe,
            runtime_dir: &runtime.dir,
            args: &args,
            env: &env,
            memory_bytes: MEMORY,
            cpu_secs: CPU_SECS,
            capability_name: CAPABILITY,
            container_prefix: CONTAINER_PREFIX,
            mitigations_off: &[],
            microsoft_signed_only: false,
        };
        let mut worker = sandbox::launch(&spec).expect("沙箱启动 clairmap-worker");
        let pipes = worker.take_stdio().expect("管道");
        let mut stderr = pipes.stderr;
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let mut sink = [0u8; 64 * 1024];
            let mut total = 0usize;
            while let Ok(read) = stderr.read(&mut sink) {
                if read == 0 {
                    break;
                }
                total += read;
            }
            let _ = sender.send(total);
        });
        // 看门狗：超时强杀，测试不会挂住。
        let kill = worker.kill_handle();
        thread::spawn(move || {
            thread::sleep(DEADLINE + Duration::from_secs(30));
            kill.kill();
        });
        Worker {
            worker,
            stdin: Some(pipes.stdin),
            stdout: pipes.stdout,
            stderr: receiver,
        }
    }

    fn send(&mut self, kind: FrameKind, payload: &[u8]) {
        let header = FrameHeader {
            kind,
            len: u32::try_from(payload.len()).expect("长度"),
        };
        let stdin = self.stdin.as_mut().expect("标准输入未关闭");
        stdin.write_all(&header.encode()).expect("写帧头");
        stdin.write_all(payload).expect("写载荷");
        stdin.flush().expect("冲刷");
    }

    fn send_json<T: serde::Serialize>(&mut self, kind: FrameKind, value: &T) {
        self.send(kind, &serde_json::to_vec(value).expect("JSON"));
    }

    /// 读一帧；标准输出在帧边界结束时返回 `None`。
    fn recv(&mut self) -> Option<(FrameKind, Vec<u8>)> {
        let mut raw = [0_u8; FrameHeader::LEN];
        let mut got = 0;
        while got < raw.len() {
            match self.stdout.read(&mut raw[got..]) {
                Ok(0) | Err(_) if got == 0 => return None,
                Ok(0) | Err(_) => panic!("帧头不完整"),
                Ok(n) => got += n,
            }
        }
        let header = FrameHeader::decode(raw, MAX_FRAME_BYTES).expect("合格的帧头");
        let mut payload = vec![0_u8; header.len as usize];
        self.stdout.read_exact(&mut payload).expect("读载荷");
        Some((header.kind, payload))
    }

    /// 关闭标准输入，等进程结束；返回结束情况、标准错误的字节数与 worker（供读回与 WerFault 查询）。
    fn finish(mut self) -> (sandbox::ExitInfo, usize, Sandboxed) {
        drop(self.stdin.take());
        let exit = self
            .worker
            .wait_timeout(DEADLINE)
            .expect("等待 worker")
            .unwrap_or_else(|| panic!("worker 没有在 {DEADLINE:?} 内结束"));
        let stderr = self
            .stderr
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or(usize::MAX);
        (exit, stderr, self.worker)
    }
}

/// 校验 `hello`（规范第 7.2、8.5 节）与外部读回（第 4.10 节）：锁死，`self_applied` 与读回一致。
fn expect_confined_hello(worker: &mut Worker, kind: &str) -> Hello {
    let (frame, payload) = worker.recv().expect("hello");
    assert_eq!(frame, FrameKind::Hello);
    let hello: Hello = serde_json::from_slice(&payload).expect("按契约严格解析 hello");
    assert_eq!(hello.protocol, WORKER_PROTOCOL_VERSION);
    assert_eq!(hello.worker_kind.as_str(), kind);
    assert!(hello.locked, "真沙箱里必须报告已锁死");
    assert_eq!(hello.landlock_abi, 0);
    assert!(
        matches!(
            hello.net_check,
            NetCheck::AfdEndpointDenied | NetCheck::AfdConnectDenied
        ),
        "{hello:?}"
    );
    // Windows 的限制全在创建时由核心施加：worker 不自施加任何措施，读回逐项看到核心施加的全部措施。
    assert!(hello.self_applied.is_empty(), "{hello:?}");
    let readback = worker.worker.readback();
    assert!(readback.linux.is_none());
    let windows = readback.windows.expect("Windows 读回");
    for (name, item) in [
        ("app_container", windows.app_container),
        ("container_sid_matches", windows.container_sid_matches),
        ("capabilities_exact", windows.capabilities_exact),
        ("lpac", windows.lpac),
        ("restricted_sids_exact", windows.restricted_sids_exact),
        ("in_job", windows.in_job),
        ("job_kill_on_close", windows.job_kill_on_close),
    ] {
        assert_eq!(item, Observed::Value(true), "{name}");
    }
    // 子进程策略的查询从 Windows 10 1709 起才有；更早的系统（Server 2016，缓解策略用单值形式的那些）读回为 `Absent`。
    let single_form = sandbox::probe()
        .windows
        .is_some_and(|probe| probe.mitigation_form == Observed::Value(MitigationForm::Single));
    assert_eq!(
        windows.child_process_blocked,
        if single_form {
            Observed::Absent
        } else {
            Observed::Value(true)
        }
    );
    assert_eq!(windows.job_breakaway_allowed, Observed::Value(false));
    assert_eq!(windows.job_active_process_limit, Observed::Value(1));
    assert_eq!(
        windows.job_ui_restrictions,
        Observed::Value(sandbox::JOB_UI_LIMITS_ALL)
    );
    assert_eq!(windows.job_process_memory_limit, Observed::Value(MEMORY));
    for (item, check) in &windows.mitigations {
        if single_form {
            // Server 2016：系统不接受“lowbox 令牌 + 缓解策略属性”，核心按设计不带缓解策略启动，各项记为未施加（L2）。
            assert!(!check.applied, "{item:?}");
            continue;
        }
        assert!(check.applied, "{item:?}");
        if *item == Mitigation::Cet {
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
    assert_eq!(windows.proc_dacl, applied);
    assert_eq!(windows.job_die, applied);
    assert_eq!(windows.error_mode, applied);
    hello
}

fn limits() -> TaskLimits {
    TaskLimits {
        max_blocks: 5_000_000,
        max_block_text: 1 << 20,
        max_depth: 64,
        max_string: 4096,
        max_child_refs: 10,
        max_external_refs: 100_000,
        max_output: 256 << 20,
        output_stop: (256 << 20) / 10 * 9,
        max_frame: MAX_FRAME_BYTES,
        max_read: MAX_READ_BYTES,
        read_quota: 64 << 20,
        max_children: 10,
        max_child_bytes: 1 << 30,
    }
}

fn task_for(input: &[u8]) -> Task {
    Task {
        task_id: "01900000-0000-7000-8000-0000000000e1".into(),
        task_kind: TaskKind::Parse,
        input_len: input.len() as u64,
        input_sha256: sha256_hex(input),
        format_hint: Some("txt".into()),
        read_block: 65_536,
        limits: limits(),
        passwords: None,
        yara: None,
        ocr: None,
    }
}

/// 走完一个任务：按范围答复取数（检查越界与配额），收集 IR，直到 `done`。返回 `done`、IR 头、块与取数次数。
fn serve(worker: &mut Worker, task: &Task, input: &[u8]) -> (Done, Option<IrHead>, String, usize) {
    worker.send_json(FrameKind::Task, task);
    let mut head = None;
    let mut text = String::new();
    let mut reads = 0usize;
    let mut charged = 0u64;
    loop {
        let (kind, payload) = worker.recv().expect("done 之前标准输出不得结束");
        match kind {
            FrameKind::Read => {
                let read: ReadRequest = serde_json::from_slice(&payload).expect("read");
                let end = read
                    .offset
                    .checked_add(u64::from(read.len))
                    .expect("不溢出");
                assert!(read.len >= 1 && read.len <= task.limits.max_read);
                assert!(end <= task.input_len, "越界取数");
                let block = u64::from(task.read_block);
                charged += ((end - 1) / block - read.offset / block + 1) * block;
                assert!(charged <= task.limits.read_quota, "超配额");
                reads += 1;
                worker.send(FrameKind::Data, &input[read.offset as usize..end as usize]);
            }
            FrameKind::IrHead => head = Some(serde_json::from_slice(&payload).expect("ir-head")),
            FrameKind::IrBlocks => {
                let batch: IrBlocks = serde_json::from_slice(&payload).expect("ir-blocks");
                for block in batch.blocks {
                    text.push_str(&block.text);
                }
            }
            FrameKind::IrRefs => {}
            FrameKind::Done => {
                let done: Done = serde_json::from_slice(&payload).expect("done");
                return (done, head, text, reads);
            }
            other => panic!("不该出现的帧 {other:?}"),
        }
    }
}

/// 发 `task` 后等进程以崩溃或保留码结束；期间每 20 毫秒看一次有没有它的 WerFault。返回结束情况、是否见过 WerFault、
/// 遗留并被结束的 WerFault 个数、新出现的 WER 条目（含它的文件名或像转储的）。
fn crash_after_task(
    runtime: &Runtime,
    kind: &str,
) -> (sandbox::ExitInfo, bool, usize, Vec<String>, Sandboxed) {
    let before = wer_entries();
    let mut worker = Worker::launch(runtime, kind);
    expect_confined_hello(&mut worker, kind);
    worker.send_json(FrameKind::Task, &task_for(b"x"));
    let started = Instant::now();
    let mut seen = false;
    let exit = loop {
        if let Some(exit) = worker
            .worker
            .wait_timeout(Duration::from_millis(20))
            .expect("等待")
        {
            break exit;
        }
        seen |= sandbox::hung_wer_fault(&worker.worker, Duration::ZERO);
        assert!(started.elapsed() < DEADLINE, "{kind} 没有结束");
    };
    // 结束后再看 3 秒。
    let mut new_entries = HashSet::new();
    let settle = Instant::now();
    while settle.elapsed() < Duration::from_secs(3) {
        seen |= sandbox::hung_wer_fault(&worker.worker, Duration::ZERO);
        new_entries.extend(wer_entries().difference(&before).cloned());
        thread::sleep(Duration::from_millis(50));
    }
    let left = sandbox::reap_wer_fault(&worker.worker);
    let stem = runtime.stem.to_lowercase();
    let ours: Vec<String> = new_entries
        .into_iter()
        .filter(|entry| {
            entry.contains(&stem)
                || [".dmp", ".mdmp", ".hdmp"]
                    .iter()
                    .any(|extension| entry.ends_with(extension))
        })
        .collect();
    let (_, _, sandboxed) = worker.finish();
    (exit, seen, left, ours, sandboxed)
}

// ======================================================================
// 用例
// ======================================================================

// REQ: SBX-001
#[test]
fn sbx_001_real_worker_runs_an_echo_task_with_ranged_reads_in_the_real_sandbox() {
    let runtime = Runtime::new("echo");
    let mut input = Vec::new();
    // 约 3.5 MiB：超过单次取数上限（1 MiB），worker 必须按范围多次取。
    for i in 0..100_000 {
        input.extend_from_slice(format!("第 {i} 行：line ✓ 填充 padding\n").as_bytes());
    }
    let task = task_for(&input);
    let mut worker = Worker::launch(&runtime, "test_echo");
    expect_confined_hello(&mut worker, "test_echo");
    let (done, head, text, reads) = serve(&mut worker, &task, &input);
    assert_eq!(done.status, DoneStatus::Ok, "{done:?}");
    let head = head.expect("ir-head");
    assert_eq!(head.sha256, task.input_sha256);
    assert_eq!(head.size, task.input_len);
    assert_eq!(text, String::from_utf8_lossy(&input));
    assert!(reads >= 2, "输入跨多块，应按范围多次取数：{reads}");
    assert!(worker.recv().is_none(), "done 之后标准输出结束");
    let (exit, stderr, sandboxed) = worker.finish();
    assert_eq!(exit.code, Some(0));
    assert!(!exit.killed_by_core);
    assert_eq!(stderr, 0);
    assert!(!sandboxed.memory_limit_hit() && !sandboxed.cpu_limit_hit());
}

// REQ: SBX-005
#[test]
fn sbx_005_real_worker_panic_exits_with_the_reserved_code() {
    let runtime = Runtime::new("panic");
    let (exit, seen, left, entries, _) = crash_after_task(&runtime, "test_panic");
    assert_eq!(exit.code, Some(exit_code::PANIC), "{exit:?}");
    assert!(!exit.killed_by_core);
    assert!(!seen && left == 0, "普通 panic 不得拉起 WerFault");
    assert!(entries.is_empty(), "{entries:?}");
}

// REQ: SBX-005
#[test]
fn sbx_005_real_worker_allocation_failure_exits_with_the_reserved_code() {
    let runtime = Runtime::new("alloc");
    let (exit, seen, left, entries, sandboxed) = crash_after_task(&runtime, "test_alloc_fail");
    assert_eq!(exit.code, Some(exit_code::ALLOC_FAILED), "{exit:?}");
    assert!(!exit.killed_by_core);
    assert!(!seen && left == 0, "分配失败不得拉起 WerFault");
    assert!(entries.is_empty(), "{entries:?}");
    // 16 TiB 的提交超过作业的进程提交上限：作业发出带该进程号的内存超限通知（核心据此记 memory_limit，规范第 6.4 节）。
    assert!(sandboxed.memory_limit_hit(), "作业应发出内存超限通知");
}

// REQ: SEC-008
#[test]
fn sec_008_real_worker_stack_overflow_and_access_violation_crash_without_wer() {
    for (kind, code) in [
        ("test_stack_overflow", 0xC000_00FD_u32),
        ("test_access_violation", 0xC000_0005_u32),
    ] {
        let runtime = Runtime::new(kind.trim_start_matches("test_"));
        let (exit, seen, left, entries, _) = crash_after_task(&runtime, kind);
        assert_eq!(
            exit.code.map(|value| value as u32),
            Some(code),
            "{kind}：{exit:?}"
        );
        assert!(!exit.killed_by_core, "{kind}");
        // 作业“未处理异常即终止”直接结束它：不拉起 WerFault，不留报告与转储（规范第 3.6 节第三层）。
        assert!(!seen, "{kind}：拉起了 WerFault");
        assert_eq!(left, 0, "{kind}");
        assert!(entries.is_empty(), "{kind}：{entries:?}");
    }
}

// REQ: SBX-005
#[test]
fn sbx_005_real_worker_stderr_flood_neither_blocks_nor_gets_killed() {
    let runtime = Runtime::new("flood");
    let input = b"after the flood\n".to_vec();
    let task = task_for(&input);
    let mut worker = Worker::launch(&runtime, "test_stderr_flood");
    expect_confined_hello(&mut worker, "test_stderr_flood");
    let started = Instant::now();
    let (done, _, text, _) = serve(&mut worker, &task, &input);
    assert_eq!(done.status, DoneStatus::Ok);
    assert_eq!(text, "after the flood\n");
    let (exit, stderr, _) = worker.finish();
    assert_eq!(exit.code, Some(0));
    assert!(!exit.killed_by_core);
    assert!(stderr >= 32 << 20, "标准错误 {stderr} 字节");
    assert!(started.elapsed() < DEADLINE);
}
