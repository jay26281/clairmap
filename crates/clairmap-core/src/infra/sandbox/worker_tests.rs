//! worker 一侧的单元测试（不起进程）：结束方式的归类、看门狗解开阻塞的读写、写端在对端不读时不死锁、标准错误洪水、
//! 读端与命令（SBX-002、SBX-005、SBX-007）。起真进程的测试在 `pool_tests.rs`。

use std::io::{PipeReader, PipeWriter};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::*;

const MIB: usize = 1024 * 1024;

fn exited(code: i32) -> Option<ExitInfo> {
    Some(ExitInfo {
        code: Some(code),
        signal: None,
        killed_by_core: false,
        peak_memory: None,
    })
}

fn signaled(signal: i32) -> Option<ExitInfo> {
    Some(ExitInfo {
        code: None,
        signal: Some(signal),
        killed_by_core: false,
        peak_memory: None,
    })
}

fn killed(code: Option<i32>, signal: Option<i32>) -> Option<ExitInfo> {
    Some(ExitInfo {
        code,
        signal,
        killed_by_core: true,
        peak_memory: Some(4096),
    })
}

fn facts(exit: Option<ExitInfo>) -> ExitFacts {
    ExitFacts {
        exit,
        ..ExitFacts::default()
    }
}

/// 规范第 6.4、8.9 节：标准输出在 `done` 之前结束时按结束方式改判。表驱动，一行一格。
// REQ: SBX-005
#[test]
fn sbx_005_exit_reason_follows_the_spec_table() {
    let cases: Vec<(&str, ExitFacts, Reason)> = vec![
        (
            "保留码 panic",
            facts(exited(exit_code::PANIC)),
            Reason::Crashed,
        ),
        (
            "保留码 alloc_failed",
            facts(exited(exit_code::ALLOC_FAILED)),
            Reason::MemoryLimit,
        ),
        (
            "正常退出没有 done",
            facts(exited(0)),
            Reason::ProtocolViolation,
        ),
        ("其他退出码", facts(exited(3)), Reason::Crashed),
        (
            "Windows 访问冲突",
            facts(exited(0xC000_0005_u32 as i32)),
            Reason::Crashed,
        ),
        ("SIGSYS", facts(signaled(SIGSYS)), Reason::SandboxViolation),
        ("SIGSEGV", facts(signaled(11)), Reason::Crashed),
        (
            "SIGABRT 没有签名",
            facts(signaled(SIGABRT)),
            Reason::Crashed,
        ),
        (
            "SIGABRT 带分配失败签名",
            ExitFacts {
                abort_signature: true,
                ..facts(signaled(SIGABRT))
            },
            Reason::MemoryLimit,
        ),
        (
            "签名只对 SIGABRT 有用",
            ExitFacts {
                abort_signature: true,
                ..facts(exited(3))
            },
            Reason::Crashed,
        ),
        (
            "作业内存通知优先于退出码",
            ExitFacts {
                memory_hit: true,
                ..facts(exited(0xC000_0409_u32 as i32))
            },
            Reason::MemoryLimit,
        ),
        (
            "CPU 上限",
            ExitFacts {
                cpu_hit: true,
                ..facts(signaled(9))
            },
            Reason::Timeout,
        ),
        (
            "看门狗的墙钟",
            ExitFacts {
                fired: Some(Fired::Task),
                ..facts(killed(Some(1), None))
            },
            Reason::Timeout,
        ),
        (
            "挂住的 WerFault",
            ExitFacts {
                fired: Some(Fired::WerFault),
                ..facts(killed(Some(1), None))
            },
            Reason::Crashed,
        ),
        (
            "SIGSYS 优先于一切",
            ExitFacts {
                memory_hit: true,
                cpu_hit: true,
                ..facts(signaled(SIGSYS))
            },
            Reason::SandboxViolation,
        ),
        ("没回收到", facts(None), Reason::Crashed),
    ];
    for (name, case, expected) in cases {
        assert_eq!(exit_reason(&case), expected, "{name}");
    }
}

// REQ: SBX-005
#[test]
fn sbx_005_attempt_exit_records_how_the_worker_ended() {
    assert_eq!(
        attempt_exit(exited(98)),
        AttemptExit {
            kind: ExitKind::Exited,
            code: Some(98)
        }
    );
    assert_eq!(
        attempt_exit(signaled(31)),
        AttemptExit {
            kind: ExitKind::Signaled,
            code: Some(31)
        }
    );
    assert_eq!(
        attempt_exit(killed(None, Some(9))),
        AttemptExit {
            kind: ExitKind::Killed,
            code: Some(9)
        }
    );
    assert_eq!(
        attempt_exit(killed(Some(1), None)),
        AttemptExit {
            kind: ExitKind::Killed,
            code: Some(1)
        }
    );
    assert_eq!(
        attempt_exit(None),
        AttemptExit {
            kind: ExitKind::Killed,
            code: None
        }
    );
}

/// `hello` 之前结束：网络自检失败 → `sandbox_unavailable`（`n`）；其他自检码与别的结束方式 → `worker_unavailable`。
// REQ: SBX-002
#[test]
fn sbx_002_hello_failures_are_attributed_by_the_reserved_exit_code() {
    let closed = HelloFailure::Closed;
    assert_eq!(
        hello_problem(closed, exited(exit_code::NET_CHECK_FAILED)),
        HelloProblem::NetCheck
    );
    assert_eq!(
        hello_problem(closed, exited(exit_code::FD_CHECK_FAILED)),
        HelloProblem::SelfCheck(exit_code::FD_CHECK_FAILED)
    );
    assert_eq!(hello_problem(closed, exited(0)), HelloProblem::Other);
    assert_eq!(hello_problem(closed, None), HelloProblem::Other);
    assert_eq!(
        hello_problem(
            HelloFailure::Io(io::ErrorKind::BrokenPipe),
            exited(exit_code::NET_CHECK_FAILED)
        ),
        HelloProblem::Other,
        "超时被强杀不看退出码"
    );
    let net = StartFailure::Hello(HelloProblem::NetCheck);
    assert_eq!(net.reason(), Reason::SandboxUnavailable);
    assert_eq!(net.cause(), AbortCause::NetCheckFailed);
    assert_eq!(net.trial_error(), TrialError::NetCheckFailed);
    let code = StartFailure::Hello(HelloProblem::SelfCheck(83));
    assert_eq!(code.reason(), Reason::WorkerUnavailable);
    assert_eq!(code.cause(), AbortCause::WorkerFailed);
    assert_eq!(
        code.trial_error(),
        TrialError::WorkerFailed {
            self_check_code: Some(83)
        }
    );
    let confinement = StartFailure::Launch(LaunchError::Confinement {
        step: "lowbox",
        missing: vec![Capability::W, Capability::N, Capability::S],
        os_error: None,
    });
    assert_eq!(confinement.reason(), Reason::SandboxUnavailable);
    assert_eq!(
        confinement.trial_error(),
        TrialError::Confinement {
            missing: vec![Missing::W, Missing::N, Missing::S]
        }
    );
    assert_eq!(StartFailure::Missing.cause(), AbortCause::WorkerMissing);
    assert_eq!(
        StartFailure::Missing.trial_error(),
        TrialError::WorkerMissing
    );
    assert_eq!(
        StartFailure::Launch(LaunchError::Unsupported).trial_error(),
        TrialError::Unsupported
    );
    assert_eq!(
        StartFailure::IdleViolation.reason(),
        Reason::WorkerUnavailable
    );
}

// REQ: SBX-005
#[test]
fn sbx_005_the_stderr_signature_and_space_check_are_bounded_pure_functions() {
    assert!(abort_signature(
        b"memory allocation of 419430400 bytes failed\n"
    ));
    assert!(!abort_signature(b"thread 'main' panicked"));
    assert!(!abort_signature(b"memory allocation of "));
    assert!(!abort_signature(b""));
    let reserve = SPACE_RESERVE;
    assert!(fits(reserve + 100, 0, 100));
    assert!(!fits(reserve + 100, 0, 101));
    assert!(!fits(reserve + 100, 50, 100), "在途字节计入保留量");
    assert!(!fits(0, 0, 1));
    assert!(fits(u64::MAX, u64::MAX, 0));
}

/// 种类登记：生产只有 `selfcheck`（不接任务）；测试种类在测试构建里登记，容器类按名字。
// REQ: SBX-002
#[test]
fn sbx_002_the_kind_registry_marks_containers_and_task_kinds() {
    let test =
        |name: &str| WorkerKind::Test(clairmap_contracts::worker::TestKind::new(name).unwrap());
    let selfcheck = kind_spec(&WorkerKind::Selfcheck).expect("selfcheck");
    assert!(!selfcheck.tasks && !selfcheck.container && selfcheck.lockable);
    let echo = kind_spec(&test("test_echo")).expect("登记");
    assert!(echo.tasks && !echo.container);
    assert_eq!(echo.parsers[0].id, "clairmap.placeholder.text");
    assert_eq!(echo.parsers[0].version, WORKER_VERSION);
    assert!(kind_spec(&test("test_children")).unwrap().container);
    assert!(
        kind_spec(&test("test_child_over_budget"))
            .unwrap()
            .container
    );
    assert!(
        !kind_spec(&test("test_child_from_noncontainer"))
            .unwrap()
            .container
    );
    assert!(!kind_spec(&test("test_probe")).unwrap().tasks);
    // 切片 7：pdf 种类是容器类（附件回传子文件）、可锁死，只登记 clairmap.pdf（ADR-0038 D81 第 3 点）
    let pdf = kind_spec(&WorkerKind::Pdf).expect("pdf");
    assert!(pdf.tasks && pdf.container && pdf.lockable && pdf.mitigations_off.is_empty());
    assert_eq!(
        pdf.parsers
            .iter()
            .map(|parser| (parser.id.as_str(), parser.version.as_str()))
            .collect::<Vec<_>>(),
        [("clairmap.pdf", "1")]
    );
}

/// 环境块只有规范第 3.4 节的白名单，不传 `CLAIRMAP_*` 与用户变量。
// REQ: SBX-002
#[test]
fn sbx_002_the_environment_block_is_built_from_the_whitelist_only() {
    let runtime = Path::new("rt");
    let env = env_block(runtime);
    let names: Vec<&str> = env.iter().map(|(name, _)| *name).collect();
    let expected: &[&str] = if cfg!(windows) {
        &[
            "SystemRoot",
            "PATH",
            "TEMP",
            "TMP",
            "OMP_NUM_THREADS",
            "OPENBLAS_NUM_THREADS",
            "MKL_NUM_THREADS",
        ]
    } else {
        &[
            "PATH",
            "TMPDIR",
            "LC_ALL",
            "TZ",
            "MALLOC_ARENA_MAX",
            "OMP_NUM_THREADS",
            "OPENBLAS_NUM_THREADS",
            "MKL_NUM_THREADS",
        ]
    };
    assert_eq!(names, expected);
    let path = env.iter().find(|(name, _)| *name == "PATH").unwrap();
    assert_eq!(path.1, runtime.as_os_str());
}

// ----------------------------------------------------------------------
// 看门狗
// ----------------------------------------------------------------------

/// 一根管道：读端给“worker 的输出”，写端由“强杀”丢掉。
fn pipe() -> (PipeReader, PipeWriter) {
    std::io::pipe().expect("管道")
}

/// 看门狗到时强杀，解开阻塞在读上的会话（这里用丢掉管道的写端模拟进程被杀）。
// REQ: SBX-005
#[test]
fn sbx_005_the_watchdog_unblocks_a_blocked_read_when_the_deadline_passes() {
    let (mut reader, writer) = pipe();
    let writer = Arc::new(Mutex::new(Some(writer)));
    let watch = Arc::new(Watch::new());
    let dog = {
        let watch = Arc::clone(&watch);
        let writer = Arc::clone(&writer);
        thread::spawn(move || {
            watch.run(&|| drop(writer.lock().unwrap().take()), None);
        })
    };
    let started = Instant::now();
    watch.arm(Fired::Task, Duration::from_millis(150));
    let mut buf = [0u8; 16];
    let got = reader.read(&mut buf).expect("读");
    assert_eq!(got, 0, "写端被强杀丢掉后读到结束");
    assert!(started.elapsed() >= Duration::from_millis(140));
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(watch.disarm(), Some(Fired::Task));
    assert!(watch.killed().load(Ordering::SeqCst));
    // 撤下之后不再强杀；再布置一次，提前撤下就没有记录。
    watch.arm(Fired::Closing, Duration::from_secs(60));
    assert_eq!(watch.disarm(), None);
    watch.stop();
    dog.join().unwrap();
}

/// 任务期间每秒查一次挂住的 WerFault：查到即强杀、记 `WerFault`，并立即结束 WerFault（在强杀之后）；不在任务期间不查。
// REQ: SBX-005
#[test]
fn sbx_005_the_watchdog_kills_a_worker_whose_wer_fault_hangs() {
    let watch = Arc::new(Watch::new());
    let checks = Arc::new(AtomicU64::new(0));
    let kills = Arc::new(AtomicU64::new(0));
    // 结束 WerFault 时已强杀过几次。
    let ended_after = Arc::new(Mutex::new(Vec::new()));
    let dog = {
        let watch = Arc::clone(&watch);
        let checks = Arc::clone(&checks);
        let kills = Arc::clone(&kills);
        let ended_after = Arc::clone(&ended_after);
        thread::spawn(move || {
            let hung = || checks.fetch_add(1, Ordering::SeqCst) >= 1;
            let end = || {
                ended_after
                    .lock()
                    .unwrap()
                    .push(kills.load(Ordering::SeqCst));
            };
            watch.run(
                &|| {
                    kills.fetch_add(1, Ordering::SeqCst);
                },
                Some(WerHooks {
                    hung: &hung,
                    end: &end,
                }),
            );
        })
    };
    // 不在任务期间：不查。
    watch.arm(Fired::Closing, Duration::from_secs(60));
    thread::sleep(Duration::from_millis(1300));
    assert_eq!(checks.load(Ordering::SeqCst), 0);
    assert_eq!(watch.disarm(), None);
    // 任务期间：第二次查到挂住。
    let started = Instant::now();
    watch.arm(Fired::Task, Duration::from_secs(60));
    while kills.load(Ordering::SeqCst) == 0 && started.elapsed() < Duration::from_secs(10) {
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(kills.load(Ordering::SeqCst), 1);
    assert_eq!(watch.disarm(), Some(Fired::WerFault));
    assert!(started.elapsed() >= Duration::from_millis(1900));
    watch.stop();
    dog.join().unwrap();
    assert_eq!(
        *ended_after.lock().unwrap(),
        vec![1],
        "判定挂住即结束 WerFault 一次，在强杀之后"
    );
}

/// 子文件空间检查与在途登记一步完成（规范第 10 节）：两个 worker 同时声明大子文件，只有一个通过；登记丢弃即撤销。
// REQ: SBX-007
#[test]
fn sbx_007_space_check_and_in_flight_registration_are_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let gauge = SpaceGauge::new(dir.path());
    let free = SPACE_RESERVE + 100 * MIB as u64;
    let size = 80 * MIB as u64;
    let barrier = std::sync::Barrier::new(2);
    let passed = AtomicU64::new(0);
    thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                barrier.wait();
                // 查可用空间时停一下，放大两者交错的窗口。
                let claim = gauge.reserve_with(size, || {
                    thread::sleep(Duration::from_millis(50));
                    Some(free)
                });
                if claim.is_some() {
                    passed.fetch_add(1, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(100));
                }
            });
        }
    });
    assert_eq!(passed.load(Ordering::SeqCst), 1, "只有一个放得下");
    assert_eq!(gauge.in_flight(), 0, "登记随丢弃撤销");
    let first = gauge.reserve_with(size, || Some(free)).expect("放得下");
    assert_eq!(gauge.in_flight(), size);
    assert!(gauge.reserve_with(size, || Some(free)).is_none());
    // 查不到可用空间时放行，仍然登记。
    let blind = gauge.reserve_with(size, || None).expect("放行");
    assert_eq!(gauge.in_flight(), 2 * size);
    drop((first, blind));
    assert_eq!(gauge.in_flight(), 0);
}

/// 运行收尾时暂存线程不再等块：置位后以错误结束（暂存随之删除），不挂住。
// REQ: SBX-007
#[test]
fn sbx_007_a_cancelled_chunk_reader_stops_waiting() {
    let (tx, rx) = mpsc::sync_channel(CHUNK_DEPTH);
    tx.send(Chunk::Data(b"ab".to_vec())).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut reader = ChunkReader::cancellable(rx, Arc::clone(&cancel));
    let mut buf = [0u8; 8];
    assert_eq!(reader.read(&mut buf).unwrap(), 2);
    let flip = {
        let cancel = Arc::clone(&cancel);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            cancel.store(true, Ordering::SeqCst);
        })
    };
    let started = Instant::now();
    let error = reader.read(&mut buf).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::ConnectionAborted);
    assert!(started.elapsed() < Duration::from_secs(5));
    flip.join().unwrap();
    drop(tx);
    // 不带标志：通道断开即结束。
    let (tx, rx) = mpsc::sync_channel::<Chunk>(CHUNK_DEPTH);
    drop(tx);
    assert_eq!(ChunkReader::new(rx).read(&mut buf).unwrap(), 0);
}

// ----------------------------------------------------------------------
// 管道
// ----------------------------------------------------------------------

/// worker 不读标准输入时核心继续写：写阻塞只卡住写线程，会话线程的写在排队满之后才阻塞；强杀（丢掉对端）之后写线程失败
/// 退出，会话线程的写随即得到 `BrokenPipe`，没有死锁。
// REQ: SBX-005
#[test]
fn sbx_005_writing_to_a_worker_that_never_reads_does_not_deadlock() {
    let (stdin_of_worker, core_end) = pipe();
    let stdin_of_worker = Arc::new(Mutex::new(Some(stdin_of_worker)));
    let (tx, rx) = mpsc::sync_channel(WRITE_DEPTH);
    let writer_thread = thread::spawn(move || write_loop(core_end, rx));
    let session = thread::spawn(move || {
        let mut writer = FrameWriter::new(ChannelWriter::new(Some(tx)));
        let reply = vec![0x5a_u8; MIB];
        let mut results = Vec::new();
        for _ in 0..6 {
            results.push(writer.write_frame(clairmap_contracts::worker::FrameKind::Data, &reply));
        }
        results
    });
    // 让写线程卡在管道上、会话线程卡在满的队列上。
    thread::sleep(Duration::from_millis(300));
    assert!(!session.is_finished(), "对端不读时写会阻塞");
    // 强杀：worker 的读端随进程消失。
    drop(stdin_of_worker.lock().unwrap().take());
    let started = Instant::now();
    while !session.is_finished() && started.elapsed() < Duration::from_secs(10) {
        thread::sleep(Duration::from_millis(10));
    }
    let results = session.join().unwrap();
    assert!(results.iter().any(Result::is_err), "强杀之后写失败");
    writer_thread.join().unwrap();
}

/// 标准错误洪水：只计字节数，不保留内容；签名只看开头。
// REQ: SBX-005
#[test]
fn sbx_005_a_stderr_flood_is_counted_and_discarded() {
    let (reader, mut writer) = pipe();
    let flood = thread::spawn(move || {
        let block = vec![b'x'; MIB];
        for _ in 0..32 {
            writer.write_all(&block).unwrap();
        }
    });
    let tally = StderrTally::default();
    drain_stderr(reader, &tally);
    flood.join().unwrap();
    assert_eq!(tally.bytes(), 32 * MIB as u64);
    assert!(!tally.abort_signature());

    let (reader, mut writer) = pipe();
    writer
        .write_all(b"memory allocation of 1048576 bytes failed\n")
        .unwrap();
    drop(writer);
    let tally = StderrTally::default();
    drain_stderr(reader, &tally);
    assert!(tally.abort_signature());
}

/// 输出泵把字节原样搬进通道，读端按任意大小读回；空闲状态下到来的字节、输出结束都不是命令。
// REQ: SBX-002
#[test]
fn sbx_002_the_output_pump_and_channel_reader_deliver_bytes_and_commands() {
    let (reader, mut writer) = pipe();
    let (tx, rx) = mpsc::sync_channel(PUMP_DEPTH);
    let pump_tx = tx.clone();
    let pumping = thread::spawn(move || pump(reader, pump_tx));
    let payload: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
    let expected = payload.clone();
    let feeding = thread::spawn(move || {
        writer.write_all(&payload).unwrap();
    });
    let mut channel = ChannelReader::new(rx);
    let mut got = Vec::new();
    let mut small = [0u8; 777];
    loop {
        let n = channel.read(&mut small).unwrap();
        if n == 0 {
            break;
        }
        got.extend_from_slice(&small[..n]);
    }
    feeding.join().unwrap();
    pumping.join().unwrap();
    assert_eq!(got, expected);
    assert!(channel.has_pending(), "输出已结束");
    assert!(channel.next_command().is_none());

    // 空闲：命令照常收到；之后来的字节是违规。
    let (tx, rx) = mpsc::sync_channel(PUMP_DEPTH);
    let mut channel = ChannelReader::new(rx);
    assert!(!channel.has_pending());
    tx.send(Input::Cmd(Command::Stop)).unwrap();
    assert!(matches!(channel.next_command(), Some(Command::Stop)));
    tx.send(Input::Bytes(vec![1, 2, 3])).unwrap();
    assert!(channel.next_command().is_none());
    assert!(channel.has_pending());
}

/// 子文件的字节经专用通道流到消费循环一侧；读失败原样传过去。
// REQ: SBX-007
#[test]
fn sbx_007_child_bytes_stream_through_the_chunk_channel() {
    let (tx, rx) = mpsc::sync_channel(4);
    let feeding = thread::spawn(move || {
        for part in [&b"abc"[..], &b"defg"[..]] {
            tx.send(Chunk::Data(part.to_vec())).unwrap();
        }
    });
    let mut reader = ChunkReader::new(rx);
    let mut got = Vec::new();
    reader.read_to_end(&mut got).unwrap();
    feeding.join().unwrap();
    assert_eq!(got, b"abcdefg");

    let (tx, rx) = mpsc::sync_channel(4);
    tx.send(Chunk::Data(b"x".to_vec())).unwrap();
    tx.send(Chunk::Failed(io::ErrorKind::BrokenPipe)).unwrap();
    let mut reader = ChunkReader::new(rx);
    let mut got = Vec::new();
    assert_eq!(
        reader.read_to_end(&mut got).unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
}
