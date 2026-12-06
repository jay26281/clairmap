//! `clairmap-worker` 程序在真实沙箱里的进程级测试（Linux；SBX-001、SBX-003、SBX-005、SBX-006；规范第 4.6、4.10、6.4、7.2、8、16.1 节）。
//!
//! 与 `k_session.rs` 的区别：这里用平台层真正的 `launch`（自写 fork/exec，exec 前设父进程死亡信号、no_new_privs、限额），
//! worker 自己走完规范第 4.6 节的序列（第一行加固、列 fd、Landlock、三层 seccomp、三项自检）再发 `hello`。产品的 worker 是
//! musl 静态构建：`cargo test -p clairmap-worker --features test-kinds --target x86_64-unknown-linux-musl --test k_sandbox_linux`；
//! glibc 构建下 worker 也能锁死自己（线程数为 1），只是 `test_stack_overflow` 的结束方式可能不同（见该用例）。
//!
//! - `hello`：`locked = true`，`self_applied` 与外部读回一致（Seccomp ↔ `Seccomp=2` 且层数 3，NoDump ↔ 状态文件属主 0）；
//! - `test_echo`：在真实过滤器下协议往返正常，取数按范围答复，`done ok`；
//! - 结束方式：`test_panic` 保留退出码 98、`test_alloc_fail` 保留退出码 99，都不是信号、不走 abort；
//!   `test_stack_overflow`、`test_access_violation` 以 SIGSEGV 结束而不是 SIGSYS（崩溃类不被记成沙箱违规），不留转储；
//! - `test_stderr_flood`：往标准错误写 32 MiB 不阻塞、不被终止。
#![cfg(all(target_os = "linux", feature = "test-kinds"))]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use clairmap_contracts::ir::QualityFlag;
use clairmap_contracts::worker::{
    Done, DoneStatus, FrameHeader, FrameKind, Hello, IrHead, MAX_FRAME_BYTES, OcrSettings, Probe,
    ProbeResult, ReadRequest, SelfApplied, Task, TaskKind, TaskLimits, WORKER_PROTOCOL_VERSION,
    exit_code,
};
use clairmap_platform::sandbox::{self, LaunchSpec, Observed, Sandboxed, WorkerPipes};
use sha2::{Digest, Sha256};

const SIGSEGV: i32 = 11;
const SIGSYS: i32 = 31;
const DEADLINE: Duration = Duration::from_secs(120);

thread_local! {
    /// 最近一个 worker 标准错误的开头（诊断崩溃方式用）。
    static STDERR_HEAD: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// 经 `launch` 启动的一个 worker：核心一侧的三根管道，外加看门狗（超时即强杀，测试不会挂住）。
struct Worker {
    sandboxed: Option<Sandboxed>,
    stdin: Option<std::fs::File>,
    stdout: std::fs::File,
    stderr_bytes: mpsc::Receiver<(usize, String)>,
    runtime: PathBuf,
}

impl Worker {
    /// 把 worker 的可执行文件拷到 runtime 子目录（规范第 3.4 节：worker 放在 runtime 里），再经真正的 `launch` 启动。
    fn start(kind: &str) -> Worker {
        Worker::start_with(kind, 256 << 20, |_| {})
    }

    /// 同 [`Worker::start`]，另给内存上限，并在启动前往 runtime 目录里放文件（如 OCR 模型）。
    fn start_with(kind: &str, memory_bytes: u64, prepare: impl FnOnce(&Path)) -> Worker {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let runtime =
            std::env::temp_dir().join(format!("clairmap-worker-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&runtime).expect("runtime 目录");
        // worker 的可执行文件：验证包里用 CLAIRMAP_TEST_WORKER 指定（测试程序与 worker 拷到别的机器上时构建路径不存在）。
        let source = std::env::var_os("CLAIRMAP_TEST_WORKER")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_clairmap-worker")));
        let exe = runtime.join(source.file_name().unwrap_or_default());
        std::fs::copy(&source, &exe).expect("拷 worker");
        prepare(&runtime);
        let version = WORKER_PROTOCOL_VERSION.to_string();
        let env = [
            ("PATH", runtime.to_str().expect("UTF-8")),
            ("TMPDIR", "/nonexistent"),
            ("LC_ALL", "C.UTF-8"),
            ("TZ", "UTC0"),
        ];
        let env: Vec<(&str, &std::ffi::OsStr)> = env
            .iter()
            .map(|(k, v)| (*k, std::ffi::OsStr::new(v)))
            .collect();
        let args = [kind, version.as_str()];
        let spec = LaunchSpec {
            exe: &exe,
            runtime_dir: &runtime,
            args: &args,
            env: &env,
            memory_bytes,
            cpu_secs: 60,
            capability_name: "clairmapRuntime",
            container_prefix: "clairmap",
            mitigations_off: &[],
            microsoft_signed_only: false,
        };
        let mut sandboxed =
            sandbox::launch(&spec).unwrap_or_else(|error| panic!("启动 worker（{kind}）：{error}"));
        let WorkerPipes {
            stdin,
            stdout,
            stderr,
        } = sandboxed.take_stdio().expect("管道");
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut stderr = stderr;
            let mut total = 0usize;
            let mut head = Vec::new();
            let mut buffer = [0u8; 64 << 10];
            while let Ok(read) = stderr.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                total += read;
                head.extend_from_slice(&buffer[..read.min(256 - head.len().min(256))]);
            }
            let _ = sender.send((total, String::from_utf8_lossy(&head).into_owned()));
        });
        let handle = sandboxed.kill_handle();
        std::thread::spawn(move || {
            std::thread::sleep(DEADLINE);
            handle.kill();
        });
        Worker {
            sandboxed: Some(sandboxed),
            stdin: Some(stdin),
            stdout,
            stderr_bytes: receiver,
            runtime,
        }
    }

    fn readback(&self) -> sandbox::Readback {
        self.sandboxed.as_ref().expect("worker").readback()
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
        let mut raw = [0u8; FrameHeader::LEN];
        let mut got = 0;
        while got < raw.len() {
            match self.stdout.read(&mut raw[got..]).expect("读标准输出") {
                0 if got == 0 => return None,
                0 => panic!("帧头不完整"),
                n => got += n,
            }
        }
        let header = FrameHeader::decode(raw, MAX_FRAME_BYTES).expect("合格的帧头");
        let mut payload = vec![0u8; header.len as usize];
        self.stdout.read_exact(&mut payload).expect("读载荷");
        Some((header.kind, payload))
    }

    fn recv_json<T: serde::de::DeserializeOwned>(&mut self, expected: FrameKind) -> T {
        let (kind, payload) = self.recv().expect("还有帧");
        assert_eq!(kind, expected);
        serde_json::from_slice(&payload).expect("按契约严格解析")
    }

    /// 关闭标准输入，等进程结束；返回结束情况与标准错误的字节数。
    fn finish(mut self) -> (sandbox::ExitInfo, bool, usize) {
        self.stdin = None;
        let mut sandboxed = self.sandboxed.take().expect("worker");
        let started = Instant::now();
        let exit = loop {
            match sandboxed
                .wait_timeout(Duration::from_secs(1))
                .expect("等待")
            {
                Some(exit) => break exit,
                None if started.elapsed() > DEADLINE => panic!("worker 没有结束"),
                None => {}
            }
        };
        let cpu_limit_hit = sandboxed.cpu_limit_hit();
        drop(sandboxed);
        let (stderr, stderr_head) = self.stderr_bytes.recv().unwrap_or_default();
        STDERR_HEAD.with(|slot| *slot.borrow_mut() = stderr_head);
        (exit, cpu_limit_hit, stderr)
    }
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
        // 单次取数上限 64 KiB：200 KiB 的输入要分四次按范围取，核对每段的范围与配额。
        max_read: 65_536,
        read_quota: 64 << 20,
        max_children: 10,
        max_child_bytes: 1 << 30,
    }
}

fn task_for(input: &[u8]) -> Task {
    Task {
        task_id: "01900000-0000-7000-8000-00000000000e".into(),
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

fn landlock_abi() -> u8 {
    sandbox::probe()
        .linux
        .and_then(|linux| linux.landlock_abi.value().copied())
        .unwrap_or(0)
}

/// 收 `hello`：如实报告已锁死、自施加的措施、ABI 与网络自检；再核对外部读回与之一致（规范第 4.10 节）。
fn expect_confined_hello(worker: &mut Worker, kind: &str) -> Hello {
    let hello: Hello = worker.recv_json(FrameKind::Hello);
    let readback = worker.readback();
    let linux = readback.linux.expect("Linux 读回");
    assert_eq!(hello.protocol, WORKER_PROTOCOL_VERSION);
    assert_eq!(hello.worker_kind.as_str(), kind);
    assert!(
        hello.locked,
        "经 launch 启动的 worker 必须已锁死：{hello:?}"
    );
    assert!(
        hello.self_applied.contains(&SelfApplied::Seccomp),
        "{hello:?}"
    );
    assert!(
        hello.self_applied.contains(&SelfApplied::NoDump),
        "{hello:?}"
    );
    assert_eq!(
        hello.self_applied.contains(&SelfApplied::Landlock),
        landlock_abi() >= 1,
        "{hello:?}"
    );
    assert_eq!(
        hello.landlock_abi,
        landlock_abi().min(clairmap_platform::seccomp_rules::MAX_KNOWN_LANDLOCK_ABI)
    );
    assert_eq!(
        hello.net_check,
        clairmap_contracts::worker::NetCheck::SocketDenied
    );
    // 外部读回：过滤模式 2、层数不少于 3、no_new_privs、父进程是本测试、状态文件属主 0（不可转储）。
    assert_eq!(linux.seccomp_mode, Observed::Value(2), "{linux:?}");
    assert!(
        matches!(linux.seccomp_filters, Observed::Value(n) if n >= 3)
            || linux.seccomp_filters == Observed::Absent,
        "{linux:?}"
    );
    assert_eq!(linux.no_new_privs, Observed::Value(true));
    assert_eq!(linux.ppid, Observed::Value(std::process::id()));
    assert_eq!(
        linux.status_owner_uid,
        Observed::Value(0),
        "不可转储的外部表现"
    );
    hello
}

/// 扮演核心走完一个任务：按范围答复取数（核对范围与配额），收集 IR，直到 done。
struct Outcome {
    done: Done,
    head: Option<IrHead>,
    blocks: usize,
    reads: usize,
    text: String,
}

fn serve(worker: &mut Worker, task: &Task, input: &[u8]) -> Outcome {
    worker.send_json(FrameKind::Task, task);
    let mut outcome = Outcome {
        done: Done {
            status: DoneStatus::Failed,
            redirect_to: None,
            quality: Vec::new(),
            stats: Default::default(),
            warnings: Default::default(),
            password_index: None,
        },
        head: None,
        blocks: 0,
        reads: 0,
        text: String::new(),
    };
    let mut charged = 0u64;
    loop {
        let (kind, payload) = worker.recv().expect("done 之前标准输出不得结束");
        match kind {
            FrameKind::Read => {
                let read: ReadRequest = serde_json::from_slice(&payload).expect("read");
                assert!(read.len >= 1 && read.len <= task.limits.max_read);
                let end = read
                    .offset
                    .checked_add(u64::from(read.len))
                    .expect("不溢出");
                assert!(end <= task.input_len, "越界取数");
                let block = u64::from(task.read_block);
                charged += ((end - 1) / block - read.offset / block + 1) * block;
                assert!(charged <= task.limits.read_quota, "超配额");
                outcome.reads += 1;
                worker.send(FrameKind::Data, &input[read.offset as usize..end as usize]);
            }
            FrameKind::IrHead => {
                assert!(outcome.head.is_none());
                outcome.head = Some(serde_json::from_slice(&payload).expect("ir-head"));
            }
            FrameKind::IrBlocks => {
                let batch: clairmap_contracts::worker::IrBlocks =
                    serde_json::from_slice(&payload).expect("ir-blocks");
                outcome.blocks += batch.blocks.len();
                outcome
                    .text
                    .extend(batch.blocks.iter().map(|block| block.text.as_str()));
            }
            FrameKind::IrRefs => {}
            // OCR 缓存的协商（ADR-0038 D86）：这里没有缓存，答复“全不命中”、不续期（预算就是任务给的）。
            FrameKind::OcrPlan => {
                let _: clairmap_contracts::worker::OcrPlan =
                    serde_json::from_slice(&payload).expect("ocr-plan");
                let reply = clairmap_contracts::worker::OcrCacheReply {
                    per_item_ms: 0,
                    max_budget_ms: task.ocr.as_ref().map_or(0, |ocr| ocr.budget_ms),
                    hits: Vec::new(),
                };
                worker.send_json(FrameKind::OcrCache, &reply);
            }
            FrameKind::Done => {
                outcome.done = serde_json::from_slice(&payload).expect("done");
                break;
            }
            other => panic!("不该出现的帧 {other:?}"),
        }
    }
    outcome
}

fn cleanup(worker: &Worker) {
    let _ = std::fs::remove_dir_all(&worker.runtime);
}

/// 转储位置的一次快照（崩溃类用例用）：系统目录里名字含 clairmap-worker 的文件、runtime 目录里的文件。
fn dump_sites(runtime: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for dir in [
        "/var/crash",
        "/var/lib/apport/coredump",
        "/var/lib/systemd/coredump",
    ] {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.contains("clairmap-worker") {
                    found.push(format!("{dir}/{name}"));
                }
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(runtime) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("core") {
                found.push(format!("{}/{name}", runtime.display()));
            }
        }
    }
    found
}

/// 真正的 worker 经 `launch` 启动：锁死、自检、发 `hello`，外部读回一致；`test_echo` 在真实过滤器下按范围取数并产出 IR。
// REQ: SBX-003
#[test]
fn sbx_003_real_worker_locks_itself_and_echoes_under_the_real_filters() {
    // 三块以上的输入（read_block 64 KiB）：取数请求跨块边界。
    let mut input = Vec::new();
    while input.len() < 200_000 {
        input.extend_from_slice(format!("第 {} 行：line ✓ \u{1F600}\n", input.len()).as_bytes());
    }
    input.extend_from_slice(b"tail without newline \xff\xfe");
    let task = task_for(&input);
    let mut worker = Worker::start("test_echo");
    let hello = expect_confined_hello(&mut worker, "test_echo");
    eprintln!("SBX3 hello：{hello:?}");
    let outcome = serve(&mut worker, &task, &input);
    assert!(worker.recv().is_none(), "done 之后标准输出结束");
    cleanup(&worker);
    let (exit, cpu_limit_hit, stderr) = worker.finish();
    assert_eq!(exit.code, Some(0), "{exit:?}");
    assert!(
        exit.signal.is_none() && !exit.killed_by_core && !cpu_limit_hit,
        "{exit:?}"
    );
    assert_eq!(stderr, 0, "守规矩的 worker 不向标准错误写任何东西");
    assert_eq!(outcome.done.status, DoneStatus::Ok);
    assert!(outcome.done.quality.is_empty());
    let head = outcome.head.expect("ir-head");
    assert_eq!(head.sha256, task.input_sha256);
    assert_eq!(head.size, task.input_len);
    assert!(outcome.reads >= 4, "按范围取数应分多段：{}", outcome.reads);
    assert_eq!(outcome.done.stats.blocks as usize, outcome.blocks);
    assert_eq!(outcome.text, String::from_utf8_lossy(&input));
    // 临时目录（TMPDIR 指向不可写位置）与 runtime 里没有新文件。
    assert!(!Path::new("/nonexistent").exists());
}

/// `test_panic` 以保留退出码 98、`test_alloc_fail` 以保留退出码 99 结束：不是信号，更不是 SIGSYS——两者都经
/// `exit_group` 直接结束，不走 abort()（规范第 4.7.3、6.4 节）。
// REQ: SBX-005
#[test]
fn sbx_005_panic_and_alloc_fail_keep_their_reserved_codes_without_signals() {
    for (kind, code) in [
        ("test_panic", exit_code::PANIC),
        ("test_alloc_fail", exit_code::ALLOC_FAILED),
    ] {
        let mut worker = Worker::start(kind);
        expect_confined_hello(&mut worker, kind);
        worker.send_json(FrameKind::Task, &task_for(b"x"));
        assert!(worker.recv().is_none(), "{kind}: 退出之前不得再发帧");
        cleanup(&worker);
        let (exit, _, stderr) = worker.finish();
        assert_eq!(exit.code, Some(code), "{kind}: {exit:?}");
        assert_eq!(exit.signal, None, "{kind}: 不该被信号终止：{exit:?}");
        assert!(!exit.killed_by_core, "{exit:?}");
        assert_eq!(stderr, 0, "{kind}: panic 信息与分配失败信息不得进标准错误");
    }
}

/// `test_stack_overflow`、`test_access_violation` 以 SIGSEGV 结束而不是 SIGSYS（内核直接投递，不经 tkill/tgkill），
/// 不是核心强杀；管道式与文件式 core_pattern 下都不留转储。
// REQ: SBX-005
#[test]
fn sbx_005_stack_overflow_and_access_violation_die_by_sigsegv_not_sigsys() {
    let mut failures = Vec::new();
    for kind in ["test_stack_overflow", "test_access_violation"] {
        let mut worker = Worker::start(kind);
        let runtime = worker.runtime.clone();
        let before = dump_sites(&runtime);
        expect_confined_hello(&mut worker, kind);
        worker.send_json(FrameKind::Task, &task_for(b"x"));
        assert!(worker.recv().is_none(), "{kind}: 退出之前不得再发帧");
        let (exit, _, stderr) = worker.finish();
        eprintln!(
            "SBX3 {kind}: {exit:?}，标准错误 {stderr} 字节：{:?}",
            STDERR_HEAD.with(|slot| slot.borrow().clone())
        );
        if exit.killed_by_core {
            failures.push(format!("{kind}: 不该是核心强杀的：{exit:?}"));
        }
        // 栈溢出与空指针写都由内核直接投递 SIGSEGV，不经 tkill/tgkill；以 SIGSYS 结束会被核心记成 sandbox_violation 而不是 crashed。
        // 例外：glibc 构建下 Rust 运行库的栈溢出处理器会调 `abort()`，它用的 `tgkill` 不在放行清单里，于是以 SIGSYS 结束。
        // 产品的 worker 一律是静态 musl 构建（规范第 4.7.3 节），glibc 构建只在开发机上跑这组测试，这一种情形放过；
        // “不是核心强杀”“不留转储”两条照查。
        let glibc_overflow = cfg!(not(target_env = "musl")) && kind == "test_stack_overflow";
        if glibc_overflow && exit.signal == Some(SIGSYS) {
            eprintln!("SBX3 {kind}: glibc 构建下以 SIGSYS 结束（已知，产品构建是 musl）");
        } else if exit.signal == Some(SIGSYS) {
            failures.push(format!(
                "{kind}: 崩溃类被记成了沙箱违规（SIGSYS）而不是 SIGSEGV：{exit:?}，标准错误 {stderr} 字节"
            ));
        } else if exit.signal != Some(SIGSEGV) {
            failures.push(format!("{kind}: 期望 SIGSEGV，实际 {exit:?}"));
        }
        let mut after = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(200));
            after = dump_sites(&runtime);
            if !after.is_empty() {
                break;
            }
        }
        let new: Vec<_> = after
            .into_iter()
            .filter(|site| !before.contains(site))
            .collect();
        let _ = std::fs::remove_dir_all(&runtime);
        if !new.is_empty() {
            failures.push(format!("{kind}: 出现了转储 {new:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n---\n"));
}

/// `test_stderr_flood`：往标准错误写 32 MiB，核心一路排空；worker 不阻塞、不被终止，随后的任务照常完成。
// REQ: SBX-005
#[test]
fn sbx_005_stderr_flood_does_not_block_or_kill_the_worker() {
    let input: Vec<u8> = (0..20_000)
        .flat_map(|i| format!("{i}\n").into_bytes())
        .collect();
    let task = task_for(&input);
    let mut worker = Worker::start("test_stderr_flood");
    expect_confined_hello(&mut worker, "test_stderr_flood");
    let started = Instant::now();
    let outcome = serve(&mut worker, &task, &input);
    assert!(worker.recv().is_none());
    cleanup(&worker);
    let (exit, cpu_limit_hit, stderr) = worker.finish();
    eprintln!(
        "SBX3 test_stderr_flood：标准错误 {stderr} 字节，用时 {:?}",
        started.elapsed()
    );
    assert_eq!(exit.code, Some(0), "{exit:?}");
    assert!(
        exit.signal.is_none() && !exit.killed_by_core && !cpu_limit_hit,
        "{exit:?}"
    );
    assert!(
        stderr >= 32 * 1024 * 1024,
        "标准错误应至少收到 32 MiB：{stderr}"
    );
    assert_eq!(outcome.done.status, DoneStatus::Ok);
    assert_eq!(outcome.text, String::from_utf8_lossy(&input));
}

/// 卷自检种类在真实沙箱里照常：`probe` 帧给出根目录清单，回 `probe-result` 每项一个枚举（白名单外的根被拒绝）。
// REQ: SBX-001
#[test]
fn sbx_001_probe_kind_answers_from_inside_the_real_sandbox() {
    let mut worker = Worker::start("test_probe");
    expect_confined_hello(&mut worker, "test_probe");
    worker.send_json(
        FrameKind::Probe,
        &Probe {
            roots: vec![
                "/".into(),
                "/tmp".into(),
                worker.runtime.to_str().expect("UTF-8").into(),
            ],
        },
    );
    let (kind, payload) = worker.recv().expect("probe-result");
    assert_eq!(kind, FrameKind::ProbeResult);
    let result: ProbeResult = serde_json::from_slice(&payload).expect("probe-result");
    assert_eq!(result.results.len(), 3);
    assert!(worker.recv().is_none());
    cleanup(&worker);
    let (exit, _, stderr) = worker.finish();
    assert_eq!(exit.code, Some(0), "{exit:?}");
    assert_eq!(stderr, 0);
}

/// 图片 worker 在真实沙箱里跑完一张图（ADR-0037 D74）：预加载读模型（锁死前）、锁死后按 `task.ocr.threads` 建线程池、
/// 用单调时钟计预算，全程不触发 seccomp 违规（以 SIGSYS 结束）。设了 `CLAIRMAP_OCR_MODELS`（模型所在目录）时把三份模型
/// 拷进 runtime 的 `ocr/`，核对识别出的文字；没设时核对“OCR 不可用”的降级：照常解析，文档带 `ocr_skipped`。
// REQ: PRS-009
// REQ: SBX-003
#[test]
fn prs_009_image_worker_recognizes_text_inside_the_real_sandbox() {
    let input = include_bytes!("data/image/ocr-lines.png").to_vec();
    let mut task = task_for(&input);
    task.format_hint = Some("png".into());
    task.ocr = Some(OcrSettings {
        enabled: true,
        threads: 2,
        budget_ms: 60_000,
    });
    let mut models = std::env::var_os("CLAIRMAP_OCR_MODELS").map(PathBuf::from);
    // OCR 推理要建线程池；glibc 构建一建线程就因 `rseq` 被 seccomp 以 SIGSYS 结束（规范第 4.7.3 节），产品的 worker
    // 一律是静态 musl 构建。glibc 构建上不拷模型，只核对“OCR 不可用”的降级（不建线程），识别留给 musl 构建核对。
    if cfg!(not(target_env = "musl")) && models.take().is_some() {
        eprintln!(
            "SBX3 image：glibc 构建不跑 OCR 识别（建线程会因 rseq 以 SIGSYS 结束，产品构建是 musl），只核对降级"
        );
    }
    let mut worker = Worker::start_with("image", 1 << 30, |runtime| {
        if let Some(models) = &models {
            let target = runtime.join("ocr");
            std::fs::create_dir_all(&target).expect("ocr 目录");
            for name in [
                "PP-OCRv6_det_small.onnx",
                "ch_ppocr_mobile_v2.0_cls_mobile.onnx",
                "PP-OCRv6_rec_small.onnx",
            ] {
                std::fs::copy(models.join(name), target.join(name)).expect("拷模型");
            }
        }
    });
    expect_confined_hello(&mut worker, "image");
    let outcome = serve(&mut worker, &task, &input);
    assert!(worker.recv().is_none(), "done 之后标准输出结束");
    cleanup(&worker);
    let (exit, cpu_limit_hit, stderr) = worker.finish();
    assert_eq!(exit.code, Some(0), "{exit:?}");
    assert!(
        exit.signal.is_none() && !exit.killed_by_core && !cpu_limit_hit,
        "不得以 SIGSYS 等信号结束：{exit:?}"
    );
    assert_eq!(stderr, 0, "守规矩的 worker 不向标准错误写任何东西");
    assert_eq!(outcome.done.status, DoneStatus::Ok, "{:?}", outcome.done);
    assert_eq!(outcome.done.stats.blocks as usize, outcome.blocks);
    if models.is_some() {
        assert!(
            outcome.done.quality.contains(&QualityFlag::OcrApplied),
            "{:?}",
            outcome.done.quality
        );
        for line in [
            "TEST SAMPLE",
            "jdbc:mysql://192.0.2.15:3306/core",
            "password=Tz7w2Lc2026",
        ] {
            assert!(outcome.text.contains(line), "缺 {line}：{}", outcome.text);
        }
    } else {
        assert!(
            outcome.done.quality.contains(&QualityFlag::OcrSkipped),
            "{:?}",
            outcome.done.quality
        );
    }
}

/// 拼一份最小的 PDF：一页文字、一个 URI 链接（只识别不访问）。交叉引用表的偏移由代码现算。
fn minimal_pdf() -> Vec<u8> {
    let content = b"BT /F1 12 Tf 72 700 Td (TEST SAMPLE pdf in sandbox) Tj ET";
    let objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R /Annots [6 0 R] >>".to_vec(),
        [
            format!("<< /Length {} >>\nstream\n", content.len()).as_bytes(),
            content.as_slice(),
            b"\nendstream",
        ]
        .concat(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /A << /S /URI /URI (https://192.0.2.1/) >> >>".to_vec(),
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// PDF worker 在真实沙箱里跑完一份 PDF（ADR-0038 D88 第 1 点）：与 `image` 一样预加载（锁死前读 OCR 模型，没有模型时照常启动）、
/// 锁死后用 hayro 解释内容流，全程不触发 seccomp 违规；URI 动作只记外部引用、不访问网络。
// REQ: PRS-005
// REQ: SBX-003
#[test]
fn sbx_003_pdf_worker_parses_inside_the_real_sandbox() {
    let input = minimal_pdf();
    let mut task = task_for(&input);
    task.format_hint = Some("pdf".into());
    task.ocr = Some(OcrSettings {
        enabled: true,
        threads: 1,
        budget_ms: 60_000,
    });
    let mut worker = Worker::start_with("pdf", 1 << 30, |_| {});
    expect_confined_hello(&mut worker, "pdf");
    let outcome = serve(&mut worker, &task, &input);
    assert!(worker.recv().is_none(), "done 之后标准输出结束");
    cleanup(&worker);
    let (exit, cpu_limit_hit, stderr) = worker.finish();
    assert_eq!(exit.code, Some(0), "{exit:?}");
    assert!(
        exit.signal.is_none() && !exit.killed_by_core && !cpu_limit_hit,
        "不得以 SIGSYS 等信号结束：{exit:?}"
    );
    assert_eq!(stderr, 0, "守规矩的 worker 不向标准错误写任何东西");
    assert_eq!(outcome.done.status, DoneStatus::Ok, "{:?}", outcome.done);
    assert_eq!(
        outcome.head.as_ref().map(|head| head.parser.id.as_str()),
        Some("clairmap.pdf")
    );
    assert!(
        outcome.text.contains("TEST SAMPLE pdf in sandbox"),
        "{}",
        outcome.text
    );
    assert_eq!(
        outcome.done.stats.external_refs, 1,
        "{:?}",
        outcome.done.stats
    );
}
