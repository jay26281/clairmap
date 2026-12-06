//! 起真进程跑 `clairmap-worker` 的测试种类，经三根管道走完整的会话（规范第 7.2、8 节）。
//!
//! 这里扮演核心：用标准库启动 worker（不施加沙箱，测试种类带第三个固定参数 `unconfined`），按协议答复取数，
//! 按契约严格解析 worker 的每一帧。真正的核心一侧校验由轨道 BR-1 实现；这里只验证 worker 一侧的义务。
#![cfg(feature = "test-kinds")]

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use clairmap_contracts::ir::QualityFlag;
use clairmap_contracts::worker::{
    ChildHeader, Done, DoneStatus, FrameHeader, FrameKind, Hello, IrBlocks, IrHead, IrRefs,
    MAX_FRAME_BYTES, MAX_READ_BYTES, MagicFamily, Probe, ProbeResult, ReadRequest, Task, TaskKind,
    TaskLimits, WORKER_PROTOCOL_VERSION, exit_code,
};
use sha2::{Digest, Sha256};

const DEADLINE: Duration = Duration::from_secs(60);

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// 一个运行中的 worker：核心一侧的两端，外加看门狗（超时即强杀，测试不会挂住）。
struct Worker {
    child: Arc<Mutex<Child>>,
    stdin: Option<ChildStdin>,
    stdout: ChildStdout,
    stderr: std::thread::JoinHandle<usize>,
}

impl Worker {
    fn start(args: &[&str]) -> Worker {
        let mut child = Command::new(env!("CARGO_BIN_EXE_clairmap-worker"))
            .args(args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("启动 clairmap-worker");
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("标准输出");
        let mut stderr = child.stderr.take().expect("标准错误");
        // 标准错误始终读取并丢弃，只计字节数（规范第 8.1 节）
        let stderr = std::thread::spawn(move || {
            let mut sink = Vec::new();
            stderr.read_to_end(&mut sink).unwrap_or(0)
        });
        let child = Arc::new(Mutex::new(child));
        let watched = Arc::clone(&child);
        std::thread::spawn(move || {
            let start = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(50));
                let mut child = watched.lock().expect("锁");
                if child.try_wait().ok().flatten().is_some() {
                    return;
                }
                if start.elapsed() > DEADLINE {
                    let _ = child.kill();
                    return;
                }
            }
        });
        Worker {
            child,
            stdin,
            stdout,
            stderr,
        }
    }

    fn unconfined(kind: &str) -> Worker {
        let version = WORKER_PROTOCOL_VERSION.to_string();
        Worker::start(&[kind, &version, "unconfined"])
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
            match self.stdout.read(&mut raw[got..]).expect("读标准输出") {
                0 if got == 0 => return None,
                0 => panic!("帧头不完整"),
                n => got += n,
            }
        }
        let header = FrameHeader::decode(raw, MAX_FRAME_BYTES).expect("合格的帧头");
        let mut payload = vec![0_u8; header.len as usize];
        self.stdout.read_exact(&mut payload).expect("读载荷");
        Some((header.kind, payload))
    }

    fn recv_json<T: serde::de::DeserializeOwned>(&mut self, expected: FrameKind) -> T {
        let (kind, payload) = self.recv().expect("还有帧");
        assert_eq!(kind, expected);
        serde_json::from_slice(&payload).expect("按契约严格解析")
    }

    /// 读到标准输出结束为止的全部原始字节。
    fn rest(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        self.stdout.read_to_end(&mut out).expect("读标准输出");
        out
    }

    fn close_stdin(&mut self) {
        self.stdin = None;
    }

    /// 关闭标准输入，等进程结束；返回退出码与标准错误的字节数。
    fn finish(mut self) -> (Option<i32>, usize) {
        self.close_stdin();
        let start = Instant::now();
        let status = loop {
            if let Some(status) = self.child.lock().expect("锁").try_wait().expect("等待") {
                break status;
            }
            assert!(
                start.elapsed() < DEADLINE + Duration::from_secs(5),
                "worker 没有结束"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        let stderr = self.stderr.join().expect("标准错误线程");
        (status.code(), stderr)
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
        max_read: MAX_READ_BYTES,
        read_quota: 64 << 20,
        max_children: 10,
        max_child_bytes: 1 << 30,
    }
}

fn task_for(input: &[u8]) -> Task {
    Task {
        task_id: "01900000-0000-7000-8000-000000000001".into(),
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

/// 收 hello 并检查它如实报告“未施加沙箱”。
fn expect_unconfined_hello(worker: &mut Worker, kind: &str) -> Hello {
    let hello: Hello = worker.recv_json(FrameKind::Hello);
    assert_eq!(hello.protocol, WORKER_PROTOCOL_VERSION);
    assert_eq!(hello.worker_kind.as_str(), kind);
    assert_eq!(hello.worker_version, env!("CARGO_PKG_VERSION"));
    assert!(!hello.locked, "不施加沙箱时必须如实报告未锁死");
    assert!(hello.self_applied.is_empty());
    assert_eq!(hello.landlock_abi, 0);
    hello
}

/// 扮演核心走完一个任务：答复取数（检查范围与配额），收集 IR，直到 done。
struct Outcome {
    done: Done,
    head: Option<IrHead>,
    blocks: Vec<clairmap_contracts::worker::WireBlock>,
    refs: Vec<IrRefs>,
    children: Vec<(ChildHeader, Vec<u8>)>,
    output_bytes: u64,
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
        blocks: Vec::new(),
        refs: Vec::new(),
        children: Vec::new(),
        output_bytes: 0,
    };
    let mut charged = 0_u64;
    loop {
        let (kind, payload) = worker.recv().expect("done 之前标准输出不得结束");
        if kind != FrameKind::Data {
            outcome.output_bytes += payload.len() as u64;
        }
        assert!(payload.len() <= task.limits.max_frame as usize);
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
                worker.send(FrameKind::Data, &input[read.offset as usize..end as usize]);
            }
            FrameKind::Child => {
                let header: ChildHeader = serde_json::from_slice(&payload).expect("child");
                let mut data = Vec::new();
                while (data.len() as u64) < header.size {
                    let (kind, piece) = worker.recv().expect("子文件数据");
                    assert_eq!(kind, FrameKind::Data);
                    data.extend(piece);
                }
                assert_eq!(data.len() as u64, header.size);
                outcome.children.push((header, data));
            }
            FrameKind::IrHead => {
                assert!(outcome.head.is_none());
                outcome.head = Some(serde_json::from_slice(&payload).expect("ir-head"));
            }
            FrameKind::IrBlocks => {
                assert!(outcome.head.is_some() && outcome.refs.is_empty(), "帧序");
                let batch: IrBlocks = serde_json::from_slice(&payload).expect("ir-blocks");
                assert_eq!(batch.first as usize, outcome.blocks.len());
                outcome.blocks.extend(batch.blocks);
            }
            FrameKind::IrRefs => {
                assert!(outcome.head.is_some());
                outcome
                    .refs
                    .push(serde_json::from_slice(&payload).expect("ir-refs"));
            }
            FrameKind::Done => {
                outcome.done = serde_json::from_slice(&payload).expect("done");
                break;
            }
            other => panic!("不该出现的帧 {other:?}"),
        }
    }
    assert!(outcome.output_bytes <= task.limits.max_output);
    outcome
}

#[test]
fn sbx_001_echo_worker_runs_a_full_session_over_pipes() {
    // REQ: SBX-006
    let mut input = Vec::new();
    for i in 0..60_000 {
        input.extend_from_slice(format!("第 {i} 行：line ✓ \u{1F600}\n").as_bytes());
    }
    input.extend_from_slice(b"tail without newline \xff\xfe");
    let task = task_for(&input);
    let mut worker = Worker::unconfined("test_echo");
    expect_unconfined_hello(&mut worker, "test_echo");
    let outcome = serve(&mut worker, &task, &input);
    // done 之后标准输出结束，进程正常退出，标准错误一个字节也没有
    assert!(worker.recv().is_none());
    let (code, stderr) = worker.finish();
    assert_eq!(code, Some(0));
    assert_eq!(stderr, 0);

    assert_eq!(outcome.done.status, DoneStatus::Ok);
    let head = outcome.head.expect("ir-head");
    assert_eq!(head.sha256, task.input_sha256);
    assert_eq!(head.size, task.input_len);
    assert_eq!(outcome.done.stats.blocks as usize, outcome.blocks.len());
    assert!(outcome.done.quality.is_empty());
    let text: String = outcome
        .blocks
        .iter()
        .map(|block| block.text.as_str())
        .collect();
    assert_eq!(text, String::from_utf8_lossy(&input));
    assert!(
        outcome
            .blocks
            .iter()
            .all(|block| block.text.len() <= (1 << 20))
    );
}

#[test]
fn sbx_005_echo_worker_stops_at_the_content_stop_line() {
    let input: Vec<u8> = (0..400_000)
        .flat_map(|i| format!("{i}\n").into_bytes())
        .collect();
    let mut task = task_for(&input);
    task.limits.max_output = 128 * 1024;
    task.limits.output_stop = task.limits.max_output / 10 * 9;
    let mut worker = Worker::unconfined("test_echo");
    expect_unconfined_hello(&mut worker, "test_echo");
    let outcome = serve(&mut worker, &task, &input);
    let (code, stderr) = worker.finish();
    assert_eq!((code, stderr), (Some(0), 0));
    assert_eq!(outcome.done.status, DoneStatus::Ok);
    assert!(outcome.done.quality.contains(&QualityFlag::Truncated));
    assert!(outcome.done.stats.omitted_bytes > 0);
    assert!(outcome.output_bytes <= task.limits.max_output);
}

#[test]
fn sbx_005_children_worker_sends_children_matching_its_refs() {
    let task = task_for(b"");
    let mut worker = Worker::unconfined("test_children");
    expect_unconfined_hello(&mut worker, "test_children");
    let outcome = serve(&mut worker, &task, b"");
    let (code, _) = worker.finish();
    assert_eq!(code, Some(0));
    assert_eq!(outcome.done.status, DoneStatus::Ok);
    assert_eq!(outcome.children.len(), 3);
    let refs: Vec<_> = outcome
        .refs
        .iter()
        .flat_map(|batch| batch.children.iter())
        .collect();
    assert_eq!(refs.len(), 3);
    for (index, ((header, data), reference)) in outcome.children.iter().zip(&refs).enumerate() {
        assert_eq!(header.index as usize, index);
        assert_eq!(header.sha256.as_deref(), Some(sha256_hex(data).as_str()));
        assert_eq!(reference.sha256, sha256_hex(data));
        assert_eq!(reference.size, header.size);
    }
    assert_eq!(outcome.done.stats.children, 3);
}

#[test]
fn sbx_001_redirect_worker_asks_for_reassignment_before_any_output() {
    let input = b"PK\x03\x04rest of a zip";
    let task = task_for(input);
    let mut worker = Worker::unconfined("test_redirect");
    expect_unconfined_hello(&mut worker, "test_redirect");
    let outcome = serve(&mut worker, &task, input);
    let (code, _) = worker.finish();
    assert_eq!(code, Some(0));
    assert_eq!(outcome.done.status, DoneStatus::Redirect);
    assert_eq!(outcome.done.redirect_to, Some(MagicFamily::Zip));
    assert!(outcome.head.is_none() && outcome.children.is_empty());
}

#[test]
fn sbx_001_probe_worker_answers_one_enum_per_root() {
    let mut worker = Worker::unconfined("test_probe");
    expect_unconfined_hello(&mut worker, "test_probe");
    let probe = Probe {
        roots: vec!["C:\\".into(), "/".into(), "Z:\\no-such-root\\".into()],
    };
    worker.send_json(FrameKind::Probe, &probe);
    let (kind, payload) = worker.recv().expect("probe-result");
    assert_eq!(kind, FrameKind::ProbeResult);
    let result: ProbeResult = serde_json::from_slice(&payload).expect("probe-result");
    assert_eq!(result.results.len(), 3);
    // 只回枚举，不回传路径
    assert!(!String::from_utf8_lossy(&payload).contains("no-such-root"));
    assert!(worker.recv().is_none());
    let (code, stderr) = worker.finish();
    assert_eq!((code, stderr), (Some(0), 0));
}

#[test]
fn sbx_001_a_thread_created_before_lock_down_means_no_hello() {
    let version = WORKER_PROTOCOL_VERSION.to_string();
    for args in [
        vec!["test_thread_before_lock", version.as_str()],
        vec!["test_thread_before_lock", version.as_str(), "unconfined"],
    ] {
        let mut worker = Worker::start(&args);
        let out = worker.rest();
        assert!(out.is_empty(), "{args:?}：不得发出任何字节（含 hello）");
        let (code, stderr) = worker.finish();
        assert_eq!(code, Some(exit_code::THREAD_COUNT_FAILED), "{args:?}");
        assert_eq!(stderr, 0);
    }
}

#[test]
fn sbx_001_panic_exits_with_the_reserved_code_and_writes_nothing_to_stderr() {
    let mut worker = Worker::unconfined("test_panic");
    expect_unconfined_hello(&mut worker, "test_panic");
    worker.send_json(FrameKind::Task, &task_for(b"x"));
    assert!(worker.recv().is_none());
    let (code, stderr) = worker.finish();
    assert_eq!(code, Some(exit_code::PANIC));
    assert_eq!(stderr, 0, "panic 信息不得进标准错误");
}

#[test]
fn sbx_001_reserved_exit_codes_before_hello_and_after_task() {
    let version = WORKER_PROTOCOL_VERSION.to_string();
    for code in [
        exit_code::NET_CHECK_FAILED,
        exit_code::SELF_CHECK_FIRST,
        exit_code::ALLOC_FAILED,
    ] {
        let kind = format!("test_exit_before_hello_{code}");
        let mut worker = Worker::start(&[kind.as_str(), version.as_str(), "unconfined"]);
        assert!(worker.rest().is_empty(), "{kind}");
        assert_eq!(worker.finish(), (Some(code), 0), "{kind}");
    }
    for code in [exit_code::PANIC, exit_code::ALLOC_FAILED] {
        let kind = format!("test_exit_after_task_{code}");
        let mut worker = Worker::unconfined(&kind);
        expect_unconfined_hello(&mut worker, &kind);
        worker.send_json(FrameKind::Task, &task_for(b"x"));
        assert!(worker.recv().is_none());
        assert_eq!(worker.finish(), (Some(code), 0), "{kind}");
    }
}

#[test]
fn sbx_006_hostile_kinds_put_their_violation_on_the_wire() {
    // 未知类型的帧：hello 之后紧跟类型字节 0x7F 的帧头
    let mut worker = Worker::unconfined("test_frame_unknown_kind");
    expect_unconfined_hello(&mut worker, "test_frame_unknown_kind");
    worker.send_json(FrameKind::Task, &task_for(b"abc"));
    // worker 写完违规的帧后一直读标准输入，核心关闭它之后才退出
    let mut header = [0_u8; 5];
    worker.stdout.read_exact(&mut header).expect("帧头");
    assert_eq!(header[4], 0x7F);
    worker.close_stdin();
    let rest = worker.rest();
    assert_eq!(rest, b"{}");
    assert_eq!(worker.finish(), (Some(0), 0));

    // 越界取数
    let mut worker = Worker::unconfined("test_read_out_of_range");
    expect_unconfined_hello(&mut worker, "test_read_out_of_range");
    let task = task_for(b"abc");
    worker.send_json(FrameKind::Task, &task);
    let read: ReadRequest = worker.recv_json(FrameKind::Read);
    assert_eq!((read.offset, read.len), (task.input_len, 1));
    assert_eq!(worker.finish(), (Some(0), 0));
}

#[test]
fn sbx_001_production_kinds_never_accept_the_unconfined_argument() {
    let version = WORKER_PROTOCOL_VERSION.to_string();
    let mut worker = Worker::start(&["selfcheck", version.as_str(), "unconfined"]);
    assert!(worker.rest().is_empty());
    assert_eq!(worker.finish(), (Some(exit_code::ARGS_INVALID), 0));
}
