//! broker 的测试（SBX-002、SBX-003、SBX-004、SBX-005、SBX-007、NFR-005）。
//!
//! - 纯函数与预算：不起进程。
//! - 起真进程的测试用 `clairmap-worker` 的测试种类：它是另一个 crate 的二进制，cargo 不给本 crate 的测试它的路径，所以按规范第
//!   16.4 节由环境变量 `CLAIRMAP_TEST_WORKER_EXE` 给出（`cargo build -p clairmap-worker --features test-kinds` 的产物）。没有设置时
//!   这些测试打印一行说明后直接通过，不拖慢全量测试。两组：`launch_unconfined`（不施加沙箱）与真实的 `launch`（Windows 与
//!   Linux；真实组在本机未提升的普通用户下即可运行）。
//! - 每个起进程的测试都在 [`within`] 里跑：超过总时限即失败，不挂住。测试不改注册表（关掉 WER 排除登记的自动补登记）、
//!   结束时删掉临时目录。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread;
use std::time::{Duration, Instant};

use clairmap_contracts::config::{SandboxConfig, SandboxLevel};
use clairmap_contracts::system::{MinLevelSource, ProductLocation};
use clairmap_contracts::worker::{
    AttemptResult, MAX_FRAME_BYTES, MAX_READ_BYTES, MagicFamily, Missing, Reason, RootAccess,
    TaskLimits, TestKind, WorkerKind,
};
use sha2::{Digest, Sha256};

use super::*;
use crate::infra::crypto::object::ObjectId;
use crate::infra::jobs::{self, JobKind};
use crate::infra::sandbox::volumes::PlannedRoot;
use crate::infra::sandbox::{ExitKind, TrialError};
use crate::infra::vault::Mode;
use crate::modules::ingest::test_support::{TestProject, ids_of, vault_of, write_tx};
use crate::modules::parse::{
    InputSpec, Inputs, ParseError, ParseFault, ParseOutcome, ParseRequest, Trigger, run_parse,
};

pub(super) const MIB: u64 = 1024 * 1024;
pub(super) const WORKER_ENV: &str = "CLAIRMAP_TEST_WORKER_EXE";

// ----------------------------------------------------------------------
// 纯函数与预算
// ----------------------------------------------------------------------

/// 规范第 6.1 节：逻辑核数的一半、4、可用物理内存除以（memory_mb × 1.5）三者取小，至少 1。
// REQ: SBX-002
#[test]
fn sbx_002_auto_workers_follow_cores_cap_and_memory() {
    let gib = 1024 * MIB;
    let cases = [
        (16, Some(64 * gib), 2048, 4),
        (8, Some(64 * gib), 2048, 4),
        (6, Some(64 * gib), 2048, 3),
        (1, Some(64 * gib), 2048, 1),
        (16, Some(6 * gib), 2048, 2),
        (16, Some(gib), 2048, 1),
        (16, Some(0), 2048, 1),
        (16, None, 2048, 4),
        (2, None, 256, 1),
    ];
    for (cores, memory, memory_mb, expected) in cases {
        assert_eq!(
            auto_workers(cores, memory, memory_mb),
            expected,
            "{cores} 核，{memory:?}，{memory_mb} MiB"
        );
    }
    let meminfo = "MemTotal:       16303428 kB\nMemFree:  1 kB\nMemAvailable:    8000000 kB\n";
    assert_eq!(parse_mem_available(meminfo), Some(8_000_000 * 1024));
    assert_eq!(parse_mem_available("MemTotal: 1 kB\n"), None);
    assert_eq!(parse_mem_available("MemAvailable: x kB\n"), None);
}

/// OCR 的线程数与时间预算（ADR-0037 D74 第 2 点、D75 第 3 点）：线程数自动时按“逻辑核数 ÷ worker 数”、至少 1、至多 4，
/// 显式设置时照用；预算是墙钟时限减去余量（十分之一，10–60 秒；时限不到 20 秒取一半）。
// REQ: PRS-009
#[test]
fn prs_009_ocr_threads_and_budget_follow_the_adr() {
    use clairmap_contracts::config::OcrConfig;
    let auto = OcrConfig::default();
    for (cores, workers, expected) in [
        (16, 4, 4),
        (16, 2, 4),
        (8, 4, 2),
        (6, 4, 1),
        (1, 1, 1),
        (4, 0, 4),
    ] {
        assert_eq!(
            auto.effective_threads(cores, workers),
            expected,
            "{cores} 核 {workers} 个 worker"
        );
    }
    let fixed = OcrConfig {
        enabled: true,
        threads: 12,
    };
    assert_eq!(fixed.effective_threads(2, 4), 12);
    assert_eq!(ocr_budget_ms(Duration::from_secs(300)), 270_000);
    assert_eq!(ocr_budget_ms(Duration::from_secs(5)), 2_500);
    assert_eq!(
        ocr_budget_ms(Duration::from_secs(4 * 3600)),
        4 * 3_600_000 - 60_000
    );
    assert_eq!(ocr_budget_ms(Duration::from_secs(60)), 50_000);
    assert_eq!(ocr_budget_ms(Duration::ZERO), 1);
}

/// 待处理输出总预算（规范第 8.8 节）：超出时等，结果被取走后放行；没有别人在前进时不互相等死。
// REQ: SBX-005
#[test]
fn sbx_005_the_pending_output_budget_pauses_and_never_deadlocks() {
    let budget = Arc::new(OutputBudget::new(100));
    let killed = AtomicBool::new(false);
    // 只有一个会话：超出也放行（它就是最后一个在前进的）。
    budget.begin_task();
    budget.acquire(80, &killed);
    budget.acquire(80, &killed);
    assert_eq!(budget.used(), 160);
    budget.end_task(160, true);
    // 一个成功的结果等着被取走：新的会话超出预算时等，取走即放行。
    let waiter = {
        let budget = Arc::clone(&budget);
        thread::spawn(move || {
            let killed = AtomicBool::new(false);
            budget.begin_task();
            budget.acquire(50, &killed);
            budget.end_task(50, false);
        })
    };
    thread::sleep(Duration::from_millis(300));
    assert!(!waiter.is_finished(), "超出预算时等");
    budget.release_held(160);
    waiter.join().unwrap();
    assert_eq!(budget.used(), 0);
    // 收尾时放开全部等待。
    budget.begin_task();
    budget.begin_task();
    budget.acquire(100, &killed);
    let waiter = {
        let budget = Arc::clone(&budget);
        thread::spawn(move || budget.acquire(10, &AtomicBool::new(false)))
    };
    thread::sleep(Duration::from_millis(200));
    assert!(!waiter.is_finished());
    budget.close();
    waiter.join().unwrap();
}

/// 白名单与数据目录等互不包含（规范第 3.3 节）。
// REQ: SBX-003
#[test]
fn sbx_003_the_whitelist_must_not_overlap_product_data() {
    let root = tempfile::tempdir().unwrap();
    let runtime = root.path().join("app").join("runtime");
    let data = root.path().join("data");
    std::fs::create_dir_all(&runtime).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    assert!(whitelist_ok(&runtime, &[&data]));
    assert!(
        !whitelist_ok(&runtime, &[root.path()]),
        "数据目录包含白名单"
    );
    let inner = runtime.join("data");
    std::fs::create_dir_all(&inner).unwrap();
    assert!(!whitelist_ok(&runtime, &[&inner]), "白名单包含数据目录");
    assert!(
        whitelist_ok(&runtime, &[&root.path().join("missing")]),
        "还不存在的位置不参与比较"
    );
    assert!(!whitelist_ok(&root.path().join("nope"), &[&data]));
}

/// 接线之后的等级：探测不到 LPAC 时核心不请求它，读回没有 LPAC 不算读回不一致，只记 `n` 缺失（规范第 4.10、5.4 节）。
// REQ: SBX-004
#[test]
fn sbx_004_a_missing_lpac_is_not_a_readback_mismatch() {
    use clairmap_platform::sandbox::{
        AeDebug, CapabilityProbe, HardeningCheck, MachineDumpConfig, Mitigation, MitigationForm,
        Observed, Platform, Readback, WindowsProbe, WindowsReadback,
    };
    let name = super::super::worker_file_name();
    let applied = HardeningCheck {
        applied: true,
        observed: Observed::Value(true),
    };
    let setup = WorkerSetup {
        exe: PathBuf::from("w"),
        runtime: PathBuf::from("r"),
        env: Vec::new(),
        memory_bytes: 1,
        mode: LaunchMode::Confined,
        platform: Platform::Windows,
        min_level: SandboxLevel::L1,
        probe: CapabilityProbe {
            platform: Platform::Windows,
            windows: Some(WindowsProbe {
                lowbox_api: Observed::Value(true),
                lpac: Observed::Value(false),
                derive_capability_api: Observed::Value(true),
                mitigation_form: Observed::Value(MitigationForm::Double),
                admin_enabled: Observed::Value(false),
            }),
            linux: None,
        },
        machine_dump: MachineDumpConfig {
            local_dumps_global: Observed::Value(false),
            local_dumps_per_exe: vec![(name.clone(), Observed::Value(false))],
            aedebug_64: Observed::Value(AeDebug::default()),
            aedebug_32: Observed::Value(AeDebug::default()),
            wer_policy_present: Observed::Value(false),
        },
        wer: Observed::Value(vec![(name, true)]),
        timing: Timing::default(),
        fault: None,
    };
    let readback = Readback {
        windows: Some(WindowsReadback {
            app_container: Observed::Value(true),
            container_sid_matches: Observed::Value(true),
            capabilities_exact: Observed::Value(true),
            lpac: Observed::Value(false),
            restricted_sids_exact: Observed::Value(true),
            admin_deny_only: Observed::Absent,
            privileges_minimal: Observed::Absent,
            in_job: Observed::Value(true),
            job_kill_on_close: Observed::Value(true),
            job_breakaway_allowed: Observed::Value(false),
            job_active_process_limit: Observed::Value(1),
            job_ui_restrictions: Observed::Value(platform::JOB_UI_LIMITS_ALL),
            job_process_memory_limit: Observed::Value(512 * MIB),
            job_process_time_limit_100ns: Observed::Value(1),
            child_process_blocked: Observed::Value(true),
            mitigations: Mitigation::ALL
                .iter()
                .map(|item| (*item, applied))
                .collect(),
            proc_dacl: applied,
            job_die: applied,
            error_mode: applied,
        }),
        linux: None,
    };
    let hello = clairmap_contracts::worker::Hello {
        protocol: clairmap_contracts::worker::WORKER_PROTOCOL_VERSION,
        worker_kind: WorkerKind::Selfcheck,
        worker_version: worker::WORKER_VERSION.to_owned(),
        locked: true,
        self_applied: Vec::new(),
        landlock_abi: 0,
        net_check: clairmap_contracts::worker::NetCheck::AfdConnectDenied,
    };
    let spec = worker::kind_spec(&WorkerKind::Selfcheck).unwrap();
    let level = setup.actual_level(&spec, &readback, &hello);
    assert!(level.readback_consistent, "{level:?}");
    assert_eq!(level.level, SandboxLevel::L0);
    assert!(level.missing.contains(&Missing::N));
    assert!(level.below_minimum);
    // 对照：探测到 LPAC（核心请求了它）而读回没有，才是读回不一致。
    let mut with_lpac = setup;
    if let Some(windows) = with_lpac.probe.windows.as_mut() {
        windows.lpac = Observed::Value(true);
    }
    let level = with_lpac.actual_level(&spec, &readback, &hello);
    assert!(!level.readback_consistent);
}

// ----------------------------------------------------------------------
// 起真进程的测试：环境
// ----------------------------------------------------------------------

pub(super) fn test_worker() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os(WORKER_ENV)?);
    path.is_file().then_some(path)
}

macro_rules! need_worker {
    () => {
        match test_worker() {
            Some(path) => path,
            None => {
                eprintln!("跳过：没有设置 {WORKER_ENV}（clairmap-worker 带 test-kinds 构建的可执行文件）");
                return;
            }
        }
    };
}
pub(super) use need_worker;

/// 在总时限内跑完，否则失败（测试不挂住）。
pub(super) fn within<T: Send + 'static>(
    limit: Duration,
    body: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let _ = tx.send(body());
    });
    match rx.recv_timeout(limit) {
        Ok(value) => {
            let _ = handle.join();
            value
        }
        Err(RecvTimeoutError::Disconnected) => match handle.join() {
            Err(panic) => std::panic::resume_unwind(panic),
            Ok(()) => panic!("测试体没有返回结果"),
        },
        Err(RecvTimeoutError::Timeout) => panic!("超过总时限 {limit:?}"),
    }
}

pub(super) fn test_kind(name: &str) -> WorkerKind {
    WorkerKind::Test(TestKind::new(name).expect("测试种类"))
}

/// 临时的安装：程序目录与它下面的运行时目录（`runtime` 子目录，worker 的副本在里面；规范第 3.3 节的布局），另带一个
/// 密钥目录。真实启动时只给运行时目录授权（只改这个临时目录的 ACL）。
pub(super) struct Install {
    pub(super) dir: tempfile::TempDir,
    pub(super) runtime: PathBuf,
    pub(super) keys: tempfile::TempDir,
}

impl Install {
    pub(super) fn new(exe: &Path, confined: bool) -> Self {
        let dir = tempfile::tempdir().expect("程序目录");
        let keys = tempfile::tempdir().expect("密钥目录");
        let runtime = dir.path().join(super::super::RUNTIME_SUBDIR);
        std::fs::create_dir(&runtime).expect("运行时目录");
        std::fs::copy(exe, super::super::worker_exe(&runtime)).expect("复制 worker");
        if confined {
            platform::grant_runtime_dir(&runtime, super::super::RUNTIME_CAPABILITY)
                .expect("授权运行时目录");
        }
        Self { dir, runtime, keys }
    }

    pub(super) fn paths<'a>(&'a self, data_dir: &'a Path) -> ProductPaths<'a> {
        ProductPaths {
            program_dir: self.dir.path(),
            runtime_dir: &self.runtime,
            data_dir,
            key_dir: self.keys.path(),
        }
    }
}

impl Drop for Install {
    fn drop(&mut self) {
        // 进程刚结束时映像可能还被占用：重试一会儿。
        for _ in 0..60 {
            if std::fs::remove_dir_all(self.dir.path()).is_ok() || !self.dir.path().exists() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

pub(super) fn options(confined: bool) -> BrokerOptions {
    BrokerOptions {
        mode: if confined {
            LaunchMode::Confined
        } else {
            LaunchMode::Unconfined
        },
        auto_register_wer: false,
        selfcheck_kind: if confined {
            WorkerKind::Selfcheck
        } else {
            test_kind("test_probe")
        },
        timing: Timing {
            hello: Duration::from_secs(10),
            closing: Duration::from_secs(2),
            probe: Duration::from_secs(5),
        },
        fault: None,
    }
}

pub(super) fn config(workers: u32, timeout_secs: u32) -> SandboxConfig {
    // 这组用例不依赖本机有没有 WER 排除登记（测试自己不登记，没有时 D 缺失）：最低等级放到 L0。
    SandboxConfig {
        min_level: SandboxLevel::L0,
        workers,
        memory_mb: 512,
        timeout_secs,
        max_output_mb: 16,
    }
}

/// 一个输入对象。
#[derive(Clone)]
pub(super) struct Stored {
    pub(super) id: ObjectId,
    pub(super) sha256: [u8; 32],
    pub(super) len: u64,
}

pub(super) fn store(vault: &Vault, ids: &HmacIds, bytes: &[u8]) -> Stored {
    let sha256: [u8; 32] = Sha256::digest(bytes).into();
    let id = ids.object_id(&sha256);
    vault
        .store_bytes(&id, bytes, Mode::Normal)
        .expect("写入对象");
    Stored {
        id,
        sha256,
        len: bytes.len() as u64,
    }
}

pub(super) const TEXT: &[u8] = b"first line\nsecond line\nthird line with more words\n";

pub(super) fn limits(container: bool) -> TaskLimits {
    TaskLimits {
        max_blocks: 10_000,
        max_block_text: 1024 * 1024,
        max_depth: 64,
        max_string: 4096,
        max_child_refs: if container { 10 } else { 0 },
        max_external_refs: 1000,
        max_output: 16 * MIB,
        output_stop: 16 * MIB / 10 * 9,
        max_frame: MAX_FRAME_BYTES,
        max_read: MAX_READ_BYTES,
        read_quota: 64 * MIB,
        max_children: if container { 10 } else { 0 },
        max_child_bytes: if container { MIB } else { 0 },
    }
}

pub(super) fn dispatch<'v>(
    vault: &'v Vault,
    ids: &'v HmacIds,
    input: &Stored,
    kind: &str,
    wall_clock: Duration,
) -> Dispatch<'v> {
    let spec = worker::kind_spec(&test_kind(kind)).expect("登记");
    Dispatch {
        task_id: format!("task-{kind}"),
        worker_kind: test_kind(kind),
        input: vault.open_ranged(&input.id, input.len).expect("按范围打开"),
        input_sha256: input.sha256,
        input_len: input.len,
        format_hint: Some("txt".into()),
        declared_extension: Some("txt".into()),
        limits: limits(spec.container),
        wall_clock,
        depth: 0,
        vault,
        ids,
        passwords: Vec::new(),
        ocr_cache: crate::infra::sandbox::OcrCacheSet::default(),
        ocr_store: None,
        yara: None,
    }
}

/// 一个准备好的 broker 运行：项目、对象存储、运行时目录。
pub(super) struct Bench {
    pub(super) project: TestProject,
    pub(super) install: Install,
    pub(super) data_dir: PathBuf,
    pub(super) config: SandboxConfig,
}

impl Bench {
    pub(super) fn new(exe: &Path, confined: bool, workers: u32, timeout_secs: u32) -> Self {
        let project = TestProject::new();
        let data_dir = project.env.data_dir();
        Self {
            install: Install::new(exe, confined),
            project,
            data_dir,
            config: config(workers, timeout_secs),
        }
    }

    pub(super) fn run_context(&self) -> RunContext<'_> {
        RunContext {
            paths: self.install.paths(&self.data_dir),
            project_dir: &self.project.session.dir,
            config: &self.config,
            ocr: Default::default(),
        }
    }
}

/// 交一个任务并取回它的结果（`Busy` 时先取一个再重交）。
pub(super) fn run_one<'v>(broker: &mut Broker<'_, 'v>, job: Dispatch<'v>) -> Completion<'v> {
    match broker.submit(job) {
        Ok(()) => broker.next().expect("有进行中的任务"),
        Err(_) => panic!("没有空位"),
    }
}

// ----------------------------------------------------------------------
// broker 一级：直接调用 Dispatcher
// ----------------------------------------------------------------------

/// 预启动与生命周期（规范第 7.3、7.4 节）：派发后按需补一个预启动的 worker；一文一进程，结束即弃；收尾时全部回收。
// REQ: SBX-002
#[test]
fn sbx_002_the_pool_prestarts_reuses_nothing_and_reaps_everything() {
    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        let bench = Bench::new(&exe, false, 2, 30);
        let session = &bench.project.session;
        let vault = vault_of(session);
        let ids = ids_of(session);
        let input = store(&vault, &ids, TEXT);
        thread::scope(|scope| {
            let mut broker = Broker::with_options(scope, options(false));
            let prepared = broker.prepare(&bench.run_context()).expect("prepare");
            assert_eq!(prepared.workers, 2);
            assert!(prepared.exposed_volumes.is_empty());

            broker
                .submit(dispatch(
                    &vault,
                    &ids,
                    &input,
                    "test_echo",
                    Duration::from_secs(30),
                ))
                .map_err(|_| "busy")
                .unwrap();
            assert_eq!(broker.slots.len(), 2, "一个在忙，一个预启动");
            let done = broker.next().expect("结果");
            assert_eq!(done.task_id, "task-test_echo");
            assert_eq!(
                done.outcome.result,
                AttemptResult::Done,
                "{:?}",
                done.outcome
            );
            let outcome = &done.outcome;
            assert_eq!(outcome.worker_kind, Some(test_kind("test_echo")));
            assert_eq!(
                outcome.worker_version.as_deref(),
                Some(worker::WORKER_VERSION)
            );
            assert_eq!(
                outcome.parser.as_ref().unwrap().id,
                "clairmap.placeholder.text"
            );
            assert_eq!(outcome.bytes_read, TEXT.len() as u64);
            assert!(outcome.output_bytes > 0);
            assert_eq!(outcome.exit.unwrap().kind, ExitKind::Exited);
            assert_eq!(outcome.exit.unwrap().code, Some(0));
            assert!(outcome.duration_ms.is_some());
            // 不施加沙箱：读回为空，判 L0。
            assert_eq!(outcome.level.as_ref().unwrap().level, SandboxLevel::L0);
            let ir = done.staged.ir.as_ref().expect("IR");
            assert_eq!(ir.head.size, TEXT.len() as u64);
            assert!(!ir.blocks.is_empty());
            assert!(broker.next().is_none(), "没有进行中的任务时立即返回");

            // 第二个任务用上预启动的那个；之后仍补到上限。
            broker
                .submit(dispatch(
                    &vault,
                    &ids,
                    &input,
                    "test_echo",
                    Duration::from_secs(30),
                ))
                .map_err(|_| "busy")
                .unwrap();
            let second = broker.next().expect("结果");
            assert_eq!(second.outcome.result, AttemptResult::Done);
            drop((done, second));
            broker.shutdown();
            assert!(broker.slots.is_empty() && broker.retired.is_empty());
            assert_eq!(vault.sweep_child_staging().expect("清扫"), 0, "不留暂存");
            broker.shutdown();
        });
    });
}

/// 墙钟时限（规范第 6.3 节）：看门狗强杀，解开阻塞的读（worker 不输出也不退出）与阻塞的写（worker 不读标准输入）。
// REQ: SBX-005
#[test]
fn sbx_005_the_watchdog_ends_hung_workers_with_timeout() {
    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        let bench = Bench::new(&exe, false, 1, 30);
        let session = &bench.project.session;
        let vault = vault_of(session);
        let ids = ids_of(session);
        // 2 MiB 的输入：取数答复（1 MiB）塞满管道，核心的写阻塞。
        let big: Vec<u8> = (0..2 * MIB).map(|n| b'a' + (n % 26) as u8).collect();
        let input = store(&vault, &ids, &big);
        thread::scope(|scope| {
            let mut broker = Broker::with_options(scope, options(false));
            broker.prepare(&bench.run_context()).expect("prepare");
            for kind in ["test_hang", "test_read_no_consume"] {
                let started = Instant::now();
                let done = run_one(
                    &mut broker,
                    dispatch(&vault, &ids, &input, kind, Duration::from_secs(2)),
                );
                let elapsed = started.elapsed();
                assert_eq!(done.outcome.result, AttemptResult::Failed, "{kind}");
                assert_eq!(done.outcome.reason, Some(Reason::Timeout), "{kind}");
                assert_eq!(done.outcome.exit.unwrap().kind, ExitKind::Killed, "{kind}");
                assert!(elapsed >= Duration::from_secs(2), "{kind}: {elapsed:?}");
                assert!(elapsed < Duration::from_secs(20), "{kind}: {elapsed:?}");
                assert!(done.staged.ir.is_none() && done.staged.children.is_empty());
            }
            broker.shutdown();
        });
    });
}

/// 结束方式（规范第 6.4、7.6 节）：保留退出码 panic → crashed、alloc_failed → memory_limit；标准错误洪水只计字节数；
/// `done` 之后不退出的 worker 5 秒（这里调成 2 秒）后被强杀，结果不变；协议违规立即终止。
// REQ: SBX-005
#[test]
fn sbx_005_exits_map_to_reasons_and_stderr_is_only_counted() {
    let exe = need_worker!();
    within(Duration::from_secs(180), move || {
        let bench = Bench::new(&exe, false, 1, 30);
        let session = &bench.project.session;
        let vault = vault_of(session);
        let ids = ids_of(session);
        let input = store(&vault, &ids, TEXT);
        thread::scope(|scope| {
            let mut broker = Broker::with_options(scope, options(false));
            broker.prepare(&bench.run_context()).expect("prepare");
            let wall = Duration::from_secs(30);
            let cases: [(&str, AttemptResult, Option<Reason>); 7] = [
                ("test_panic", AttemptResult::Failed, Some(Reason::Crashed)),
                (
                    "test_exit_after_task_98",
                    AttemptResult::Failed,
                    Some(Reason::Crashed),
                ),
                (
                    "test_alloc_fail",
                    AttemptResult::Failed,
                    Some(Reason::MemoryLimit),
                ),
                (
                    "test_exit_after_task_0",
                    AttemptResult::Failed,
                    Some(Reason::ProtocolViolation),
                ),
                (
                    "test_frame_4gib",
                    AttemptResult::Failed,
                    Some(Reason::ProtocolViolation),
                ),
                (
                    "test_frame_after_done",
                    AttemptResult::Failed,
                    Some(Reason::ProtocolViolation),
                ),
                ("test_stderr_flood", AttemptResult::Done, None),
            ];
            for (kind, result, reason) in cases {
                let done = run_one(&mut broker, dispatch(&vault, &ids, &input, kind, wall));
                assert_eq!(done.outcome.result, result, "{kind}: {:?}", done.outcome);
                assert_eq!(done.outcome.reason, reason, "{kind}");
                if kind == "test_stderr_flood" {
                    assert!(done.outcome.stderr_bytes >= 32 * MIB, "{kind}");
                }
                if kind == "test_exit_after_task_98" {
                    assert_eq!(done.outcome.exit.unwrap().code, Some(98));
                }
            }
            // 子文件暂存（容器类）：真的 `stage_stream`，结果里按到达顺序带着核对过的哈希与长度；丢弃即删除暂存。
            let children = run_one(
                &mut broker,
                dispatch(&vault, &ids, &input, "test_children", wall),
            );
            assert_eq!(children.outcome.result, AttemptResult::Done);
            assert_eq!(children.outcome.children, 3);
            let staged = &children.staged.children;
            assert_eq!(staged.len(), 3);
            for (index, child) in staged.iter().enumerate() {
                let content = format!("clairmap test child {index}\n").repeat(index + 1);
                assert_eq!(child.size, content.len() as u64);
                assert_eq!(
                    child.sha256,
                    <[u8; 32]>::from(Sha256::digest(content.as_bytes()))
                );
            }
            assert_eq!(children.staged.ir.as_ref().unwrap().children.len(), 3);
            drop(children);
            assert_eq!(
                vault.sweep_child_staging().expect("清扫"),
                0,
                "丢弃即删除暂存"
            );
            // 登记为非容器的种类发 `child`（限额给了子文件额度）：协议违规，已暂存的一并删除。
            let mut job = dispatch(&vault, &ids, &input, "test_child_from_noncontainer", wall);
            job.limits = limits(true);
            let violation = run_one(&mut broker, job);
            assert_eq!(violation.outcome.reason, Some(Reason::ProtocolViolation));
            assert!(violation.staged.children.is_empty());
            drop(violation);
            assert_eq!(vault.sweep_child_staging().expect("清扫"), 0);

            let started = Instant::now();
            let linger = run_one(
                &mut broker,
                dispatch(&vault, &ids, &input, "test_linger_after_done", wall),
            );
            assert_eq!(linger.outcome.result, AttemptResult::Done);
            assert_eq!(linger.outcome.exit.unwrap().kind, ExitKind::Killed);
            assert!(started.elapsed() >= Duration::from_secs(2));
            broker.shutdown();
        });
    });
}

/// 运行级原因（规范第 8.9、14.2 节）：`hello` 前网络自检失败 → `sandbox_unavailable`；`hello` 重复、`hello` 超时 →
/// `worker_unavailable`；之后交来的任务一律以该原因立即结束。
// REQ: SBX-002
#[test]
fn sbx_002_start_failures_end_the_task_with_a_run_level_reason() {
    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        let bench = Bench::new(&exe, false, 1, 30);
        let session = &bench.project.session;
        let vault = vault_of(session);
        let ids = ids_of(session);
        let input = store(&vault, &ids, TEXT);
        let wall = Duration::from_secs(30);
        // `test_hello_twice` 的第二个 `hello` 有两种合乎规范的归宿，取决于竞态：`hello` 之后、进入空闲之前核心查一次
        // “有没有不请自来的字节”，查得到就是空闲状态下的违规（运行级 `worker_unavailable`，规范第 8.9 节）；查不到时
        // 紧接着派下来的任务会话读到它，这是 `working` 状态下的违规（任务级 `protocol_violation`，规范第 13 节）。
        // 哪一种出现取决于读线程把那帧转过来的时刻与 broker 派发任务的先后（glibc 构建下单独重跑 5 次里 3 次是后者，
        // musl 构建下 6/6 是前者）。产品不改（每个文档一个进程，为它加静默期不值），这里对这一个情形接受两种分类；
        // 两种情形下运行都不再取新任务：前者之后交来的任务立即以同一原因结束，后者记为一次失败的尝试。
        let cases = [
            ("test_exit_before_hello_90", Reason::SandboxUnavailable),
            ("test_exit_before_hello_83", Reason::WorkerUnavailable),
            ("test_frame_before_hello", Reason::WorkerUnavailable),
            ("test_hang_before_hello", Reason::WorkerUnavailable),
        ];
        for (kind, reason) in cases {
            let mut opts = options(false);
            opts.timing.hello = Duration::from_secs(2);
            thread::scope(|scope| {
                let mut broker = Broker::with_options(scope, opts);
                broker.prepare(&bench.run_context()).expect("prepare");
                let done = run_one(&mut broker, dispatch(&vault, &ids, &input, kind, wall));
                assert_eq!(done.outcome.reason, Some(reason), "{kind}");
                assert!(reason.is_run_level());
                // 之后交来的任务立即以同一原因结束，不再起 worker。
                let after = run_one(
                    &mut broker,
                    dispatch(&vault, &ids, &input, "test_echo", wall),
                );
                assert_eq!(after.outcome.reason, Some(reason), "{kind}");
                broker.shutdown();
            });
        }
        thread::scope(|scope| {
            let mut opts = options(false);
            opts.timing.hello = Duration::from_secs(2);
            let mut broker = Broker::with_options(scope, opts);
            broker.prepare(&bench.run_context()).expect("prepare");
            let done = run_one(
                &mut broker,
                dispatch(&vault, &ids, &input, "test_hello_twice", wall),
            );
            assert!(
                matches!(
                    done.outcome.reason,
                    Some(Reason::WorkerUnavailable) | Some(Reason::ProtocolViolation)
                ),
                "test_hello_twice：{:?}",
                done.outcome.reason
            );
            broker.shutdown();
        });
    });
}

/// 卷自检的两次（规范第 3.8 节）：按构造的计划，第一次的产品位置打得开 → `location_unprotected`；`probe-result` 少一项 →
/// 卷自检失败；第二次只出提醒，失败只算没有答复。不施加沙箱时什么都打得开。
// REQ: SBX-003
#[test]
fn sbx_003_volume_checks_follow_the_plan_in_two_passes() {
    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        let bench = Bench::new(&exe, false, 1, 30);
        let mut setup = WorkerSetup::new(
            &bench.install.paths(&bench.data_dir),
            &bench.config,
            LaunchMode::Unconfined,
            platform::probe(),
            platform::MachineDumpConfig::default(),
            Observed::Absent,
        );
        setup.timing = options(false).timing;
        let shared = Arc::new(RunShared {
            setup,
            budget: OutputBudget::new(OUTPUT_BUDGET),
            space: SpaceGauge::new(&bench.data_dir),
        });
        let launcher = Launcher::start().expect("启动线程");
        let root = |path: &Path, locations: Vec<(ProductLocation, PathBuf)>| PlannedRoot {
            root: path.to_path_buf(),
            file_system: Some("TEST".into()),
            persistent_acls: None,
            locations,
        };
        let data = bench.data_dir.clone();
        let other = bench.install.keys.path().to_path_buf();
        let plan = RootPlan {
            product: vec![root(&data, vec![(ProductLocation::Data, data.clone())])],
            others: vec![
                root(&other, Vec::new()),
                root(&data.join("does-not-exist"), Vec::new()),
            ],
            truncated: false,
        };
        let probe = test_kind("test_probe");
        let reminder = RootPlan {
            product: Vec::new(),
            ..plan.clone()
        };
        if cfg!(windows) {
            match check_volumes(&shared, &launcher, &probe, &plan) {
                Err(VolumeFailure::Unprotected(found)) => {
                    assert_eq!(found.len(), 1);
                    assert_eq!(found[0].location, ProductLocation::Data);
                    let abort =
                        VolumeFailure::Unprotected(found).into_abort(shared.setup.expected_level());
                    assert_eq!(abort.reason, Reason::LocationUnprotected);
                    assert_eq!(abort.unprotected.len(), 1);
                }
                other => panic!("不施加沙箱时数据目录打得开：{other:?}"),
            }
            // 只有另插着的卷：只提醒。
            let report = check_volumes(&shared, &launcher, &probe, &reminder).expect("只提醒");
            assert_eq!(report.exposed.len(), 1);
            assert_eq!(report.unchecked, 0);
        } else {
            // 卷自检是 Windows 的机制（规范第 3.8 节）：别的平台上生产的计划是空的，worker 对每个根都答 `error`。
            // 这里仍按构造的计划走一遍：`error` 不算打得开，产品位置不因此被拒绝，其余的根都计入“未能检查”。
            for plan in [&plan, &reminder] {
                let report = check_volumes(&shared, &launcher, &probe, plan).expect("只算未能检查");
                assert!(report.exposed.is_empty());
                assert_eq!(report.unchecked, 2);
            }
        }
        // 答复项数不符：第一次是卷自检失败，第二次只算没有答复。
        let short = test_kind("test_probe_short");
        assert_eq!(
            check_volumes(&shared, &launcher, &short, &plan),
            Err(VolumeFailure::Probe)
        );
        let report = check_volumes(&shared, &launcher, &short, &reminder).expect("只提醒");
        assert!(report.exposed.is_empty());
        assert_eq!(report.unchecked, 2);
        // 自检起不来：查产品位置时按卷自检失败。
        let broken = check_volumes(
            &shared,
            &launcher,
            &test_kind("test_exit_before_hello_83"),
            &plan,
        )
        .unwrap_err();
        let abort = broken.into_abort(shared.setup.expected_level());
        assert_eq!(abort.reason, Reason::SandboxUnavailable);
        assert_eq!(abort.cause, AbortCause::VolumeCheckFailed);
        drop(launcher);
    });
}

// ----------------------------------------------------------------------
// 消费循环端到端：run_parse + 真实的 broker
// ----------------------------------------------------------------------

/// 按文档 ID 给输入：文档 ID 的 `#` 之前是种类名；`bad-sha:` 开头的给错的 SHA-256（worker 自查不过，报 `failed`）。
pub(super) struct KindInputs {
    pub(super) input: Stored,
}

/// 种类名作主体的任务的输入规格（[`KindInputs::input`]）：读 `input` 这个对象，种类取自主体里的种类名。
fn kind_input(input: &Stored, subject_id: &str) -> Result<Option<InputSpec>, Reason> {
    let (bad, rest) = match subject_id.strip_prefix("bad-sha:") {
        Some(rest) => (true, rest),
        None => (false, subject_id),
    };
    let kind = rest.split('#').next().unwrap_or(rest);
    let spec = worker::kind_spec(&test_kind(kind)).ok_or(Reason::Internal)?;
    let mut sha256 = input.sha256;
    if bad {
        sha256[0] ^= 0xff;
    }
    Ok(Some(InputSpec {
        object_id: input.id,
        plain_len: input.len,
        sha256,
        format_hint: Some("txt".into()),
        declared_extension: Some("txt".into()),
        read_as_table: false,
        worker_kind: test_kind(kind),
        container: spec.container,
    }))
}

impl Inputs for KindInputs {
    fn input_in(
        &self,
        _view: &crate::infra::db::Query<'_>,
        subject_id: &str,
    ) -> Result<Option<InputSpec>, Reason> {
        self.input(subject_id)
    }

    fn input(&self, subject_id: &str) -> Result<Option<InputSpec>, Reason> {
        kind_input(&self.input, subject_id)
    }

    fn kind_for(&self, family: MagicFamily) -> Option<(WorkerKind, bool)> {
        (family == MagicFamily::Text).then(|| (test_kind("test_echo"), false))
    }
}

/// 同 [`KindInputs`]，另外认得两种文档（切片 5 的消费循环端到端）：`roots` 里登记的根文档（按导入模块的记录取对象、按登记的
/// 种类派发）与展开出来的子文件（`doc_` 开头，按导入模块的记录取各自的对象，种类一律是 `test_echo`）。种类名作主体的任务
/// 与 [`KindInputs`] 相同，读 `input`。
pub(super) struct TreeInputs<'a> {
    pub(super) input: Stored,
    pub(super) db: &'a crate::infra::db::Db,
    /// 作为根的文档：文档 ID → 派给它的测试种类。
    pub(super) roots: HashMap<String, WorkerKind>,
}

impl TreeInputs<'_> {
    /// 文档的输入规格（与生产的 `SessionInputs` 同一来源），种类由调用方指定。
    fn document_input(
        &self,
        view: Option<&crate::infra::db::Query<'_>>,
        subject_id: &str,
        kind: WorkerKind,
    ) -> Result<Option<InputSpec>, Reason> {
        let input = match view {
            Some(view) => {
                crate::modules::ingest::parse_input(view, subject_id).map_err(|_| Reason::Internal)
            }
            None => self
                .db
                .read(|view| crate::modules::ingest::parse_input(view, subject_id))
                .map_err(|_| Reason::Internal),
        };
        let Some(input) = input? else {
            return Ok(None);
        };
        let spec = worker::kind_spec(&kind).ok_or(Reason::Internal)?;
        Ok(Some(InputSpec {
            object_id: input.object_id,
            plain_len: input.plain_len,
            sha256: input.sha256,
            format_hint: input.format_hint.clone(),
            declared_extension: input.format_hint,
            read_as_table: false,
            worker_kind: kind,
            container: spec.container,
        }))
    }
}

impl TreeInputs<'_> {
    fn lookup(
        &self,
        view: Option<&crate::infra::db::Query<'_>>,
        subject_id: &str,
    ) -> Result<Option<InputSpec>, Reason> {
        if let Some(kind) = self.roots.get(subject_id) {
            return self.document_input(view, subject_id, kind.clone());
        }
        if subject_id.starts_with(crate::modules::ingest::DOCUMENT_ID_PREFIX) {
            return self.document_input(view, subject_id, test_kind("test_echo"));
        }
        kind_input(&self.input, subject_id)
    }
}

impl Inputs for TreeInputs<'_> {
    fn input(&self, subject_id: &str) -> Result<Option<InputSpec>, Reason> {
        self.lookup(None, subject_id)
    }

    fn input_in(
        &self,
        view: &crate::infra::db::Query<'_>,
        subject_id: &str,
    ) -> Result<Option<InputSpec>, Reason> {
        self.lookup(Some(view), subject_id)
    }

    fn kind_for(&self, family: MagicFamily) -> Option<(WorkerKind, bool)> {
        (family == MagicFamily::Text).then(|| (test_kind("test_echo"), false))
    }
}

pub(super) fn enqueue(session: &crate::modules::project::ProjectSession, subjects: &[&str]) {
    for subject in subjects {
        assert!(write_tx(session, |tx| jobs::enqueue_once(
            tx,
            JobKind::Parse,
            subject,
            0
        )));
    }
}

pub(super) fn states(
    session: &crate::modules::project::ProjectSession,
) -> HashMap<String, (String, i64, Option<String>)> {
    session
        .db
        .read(|view| jobs::tasks_for_tests(view, jobs::JobKind::Parse))
        .unwrap()
        .into_iter()
        .map(|(subject, state, attempts, class, _)| (subject, (state, attempts, class)))
        .collect()
}

pub(super) fn request<'a>(bench: &'a Bench, fault: Option<Arc<ParseFault>>) -> ParseRequest<'a> {
    ParseRequest {
        trigger: Trigger::Manual,
        limit: None,
        batch_time: None,
        run: bench.run_context(),
        min_level_source: MinLevelSource::Default,
        state_probe: None,
        progress: None,
        prompts: Arc::new(crate::commands::NonInteractivePrompts::new(
            Default::default(),
        )),
        confirm_minutes: 0,
        fault,
    }
}

/// 一次完整的消费运行（规范第 14.2 节）：成功、解析失败、崩溃（可重试，满 2 次）、分配失败、墙钟超时、子文件暂存后发布、
/// 协议违规、改派，各一个任务，并发 2 个 worker。
fn full_run(exe: &Path, confined: bool) {
    let bench = Bench::new(exe, confined, 2, 3);
    let session = &bench.project.session;
    let vault = vault_of(session);
    let ids = ids_of(session);
    let input = store(&vault, &ids, TEXT);
    let objects_before = vault.scan_ids().count();
    let subjects = [
        "test_echo",
        "bad-sha:test_echo",
        "test_panic",
        "test_alloc_fail",
        "test_hang",
        "test_children",
        "test_frame_4gib",
        "test_redirect",
        "test_child_from_noncontainer",
    ];
    enqueue(session, &subjects);
    // `test_children` 展开出的子文件成为文档后各有自己的解析任务（文档 ID 作主体）：这个查询认得它们。
    let inputs = TreeInputs {
        input,
        db: &session.db,
        roots: HashMap::new(),
    };
    thread::scope(|scope| {
        let mut broker = Broker::with_options(scope, options(confined));
        let outcome = run_parse(
            session,
            &request(&bench, None),
            &vault,
            &ids,
            &inputs,
            &mut broker,
        )
        .expect("运行");
        let rows = states(session);
        let expect = |subject: &str, state: &str, class: Option<&str>| {
            let row = rows.get(subject).unwrap_or_else(|| panic!("{subject}"));
            assert_eq!(row.0, state, "{subject}: {row:?}");
            assert_eq!(row.2.as_deref(), class, "{subject}: {row:?}");
            row.1
        };
        expect("test_echo", "done", None);
        expect("bad-sha:test_echo", "failed", Some("parse_error"));
        assert_eq!(
            expect("test_panic", "failed", Some("crashed")),
            2,
            "可重试，满 2 次"
        );
        expect("test_alloc_fail", "failed", Some("memory_limit"));
        expect("test_hang", "failed", Some("timeout"));
        expect("test_children", "done", None);
        expect("test_frame_4gib", "failed", Some("protocol_violation"));
        expect("test_redirect", "done", None);
        // 非容器类的限额里 `max_children` 为 0：这个测试种类守限额，子文件全部计入略去，不发 `child`，所以成功。
        // 非容器类真的发 `child` 时的协议违规在 broker 一级测（`sbx_005_exits_map_to_reasons_and_stderr_is_only_counted`）。
        expect("test_child_from_noncontainer", "done", None);
        // `test_children` 的 3 个子文件成为文档，各有自己的解析任务（按各自的对象解析，以 `test_echo` 成功）。
        let children = children_of(session, "test_children");
        assert_eq!(children.len(), 3);
        for (document_id, _, _) in &children {
            expect(document_id, "done", None);
        }
        assert_eq!(outcome.counts.taken, subjects.len() as u64 + 3);
        // 子文件发布为对象（3 个），暂存不留。
        assert_eq!(vault.scan_ids().count(), objects_before + 3);
        assert_eq!(vault.sweep_child_staging().expect("清扫"), 0);
        if confined {
            assert!(outcome.net_basis.is_some());
        }
        assert!(broker.closed, "shutdown 恰好一次");
    });
}

// REQ: SBX-007
#[test]
fn sbx_007_a_full_parse_run_with_the_real_broker_unconfined() {
    let exe = need_worker!();
    within(Duration::from_secs(240), move || full_run(&exe, false));
}

/// 运行级原因中止（规范第 14.2 节末条）：中途某次启动遇到 `sandbox_unavailable`，已完成的保留，该任务回到队列、不算尝试，
/// 不再取新任务。
// REQ: SBX-007
#[test]
fn sbx_007_a_run_level_reason_stops_the_run_and_requeues_the_task() {
    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        run_level_stop(&exe, false)
    });
}

/// 同上，真实的沙箱启动。
// REQ: SBX-007
#[test]
fn sbx_007_a_run_level_reason_stops_a_confined_run() {
    if !cfg!(any(windows, target_os = "linux")) {
        return;
    }
    let exe = need_worker!();
    within(Duration::from_secs(120), move || run_level_stop(&exe, true));
}

fn run_level_stop(exe: &Path, confined: bool) {
    {
        let bench = Bench::new(exe, confined, 1, 10);
        let session = &bench.project.session;
        let vault = vault_of(session);
        let ids = ids_of(session);
        let input = store(&vault, &ids, TEXT);
        enqueue(
            session,
            &["test_echo", "test_exit_before_hello_90", "test_echo#2"],
        );
        let inputs = KindInputs { input };
        thread::scope(|scope| {
            let mut broker = Broker::with_options(scope, options(confined));
            let error = run_parse(
                session,
                &request(&bench, None),
                &vault,
                &ids,
                &inputs,
                &mut broker,
            )
            .expect_err("中止");
            match error {
                ParseError::Stopped { reason, partial } => {
                    assert_eq!(reason, Reason::SandboxUnavailable);
                    assert_eq!(partial.counts.done, 1);
                }
                other => panic!("{other:?}"),
            }
            let rows = states(session);
            assert_eq!(rows["test_echo"].0, "done");
            assert_eq!(
                rows["test_exit_before_hello_90"],
                ("queued".to_string(), 0, None)
            );
            assert_eq!(rows["test_echo#2"].0, "queued");
        });
    }
}

/// 强杀恢复（NFR-005 的 broker 一侧）：运行中途进程“被杀”（不调用 shutdown，消费循环直接返回），丢掉 broker 时仍终止并
/// 回收全部 worker，不挂住。任务的恢复由启动恢复完成（轨道 C 的测试）。
// REQ: NFR-005
#[test]
fn nfr_005_dropping_the_broker_without_shutdown_reaps_every_worker() {
    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        let bench = Bench::new(&exe, false, 2, 60);
        let session = &bench.project.session;
        let vault = vault_of(session);
        let ids = ids_of(session);
        let input = store(&vault, &ids, TEXT);
        enqueue(session, &["test_echo", "test_hang", "test_hang#2"]);
        let inputs = KindInputs { input };
        let mut fault = ParseFault::new();
        fault.crash_after = Some(1);
        thread::scope(|scope| {
            let mut broker = Broker::with_options(scope, options(false));
            let error = run_parse(
                session,
                &request(&bench, Some(Arc::new(fault))),
                &vault,
                &ids,
                &inputs,
                &mut broker,
            )
            .expect_err("模拟崩溃");
            assert!(matches!(error, ParseError::Crashed));
            assert!(!broker.closed, "崩溃路径不调用 shutdown");
            assert!(!broker.slots.is_empty(), "还有 worker 活着");
            let started = Instant::now();
            drop(broker);
            assert!(started.elapsed() < Duration::from_secs(30));
        });
    });
}

// ----------------------------------------------------------------------
// 消费循环的线程不等 worker；会话线程的收尾保证（注入故障见 `worker::SessionFault`）
// ----------------------------------------------------------------------

/// 等到条件成立，超过时限即失败。
fn wait_until(limit: Duration, mut ready: impl FnMut() -> bool) {
    let started = Instant::now();
    while !ready() {
        assert!(started.elapsed() < limit, "等不到条件成立");
        thread::sleep(Duration::from_millis(10));
    }
}

fn faulty(kind: &str, fault: worker::SessionFault) -> BrokerOptions {
    let mut opts = options(false);
    opts.fault = Some((test_kind(kind), fault));
    opts
}

/// 规范第 6.4 节：完整的 `done` 已通过校验，即使任务看门狗随后强杀，仍报成功并交付结果。
// REQ: SBX-007
#[test]
fn sbx_007_a_validated_done_survives_the_task_watchdog() {
    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        let bench = Bench::new(&exe, false, 1, 30);
        let session = &bench.project.session;
        let vault = vault_of(session);
        let ids = ids_of(session);
        let input = store(&vault, &ids, TEXT);
        // linger 保证进程还活着，才能断言实际被强杀；容器种类发完即可能自行退出，另用它核对暂存交付。
        for kind in ["test_linger_after_done", "test_password_index"] {
            let opts = faulty(kind, worker::SessionFault::ExpireTaskAfterDone);
            thread::scope(|scope| {
                let mut broker = Broker::with_options(scope, opts);
                broker.prepare(&bench.run_context()).expect("prepare");
                let mut job = dispatch(&vault, &ids, &input, kind, Duration::from_secs(60));
                if kind == "test_password_index" {
                    job.passwords
                        .push(zeroize::Zeroizing::new("synthetic".into()));
                }
                let done = run_one(&mut broker, job);
                assert_eq!(done.outcome.result, AttemptResult::Done, "{kind}");
                assert_eq!(done.outcome.reason, None, "{kind}");
                let ir = done.staged.ir.as_ref().expect("交付已校验的 IR");
                if kind == "test_linger_after_done" {
                    assert_eq!(done.outcome.exit.unwrap().kind, ExitKind::Killed);
                    assert!(ir.block_count() > 0);
                } else {
                    assert_eq!(done.outcome.children, 1);
                    assert_eq!(done.password_index, Some(0));
                    assert_eq!(ir.children.len(), 1);
                    assert_eq!(done.staged.children.len(), 1);
                    assert_eq!(done.staged.children[0].size, ir.children[0].size);
                }
                drop(done);
                assert_eq!(vault.sweep_child_staging().expect("清扫"), 0, "暂存已删除");
                broker.shutdown();
            });
        }

        // 重试由消费循环决定；经真实 broker 跑一次，确认成功只记一次尝试。
        let kind = "test_linger_after_done";
        enqueue(session, &[kind]);
        thread::scope(|scope| {
            let opts = faulty(kind, worker::SessionFault::ExpireTaskAfterDone);
            let mut broker = Broker::with_options(scope, opts);
            let outcome = run_parse(
                session,
                &request(&bench, None),
                &vault,
                &ids,
                &KindInputs { input },
                &mut broker,
            )
            .expect("运行");
            assert_eq!(outcome.counts.retried, 0);
            assert_eq!(states(session)[kind], ("done".into(), 1, None));
        });
    });
}

/// 一个 worker 发了子文件暂存请求后停住（不发数据）：另一个 worker 的任务照常完成，`next()` 不被卡住；停住的那个到墙钟被
/// 强杀、记 `timeout`，已写的暂存删除。
// REQ: SBX-007
#[test]
fn sbx_007_a_stalled_child_does_not_block_other_workers() {
    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        let bench = Bench::new(&exe, false, 2, 30);
        let session = &bench.project.session;
        let vault = vault_of(session);
        let ids = ids_of(session);
        let input = store(&vault, &ids, TEXT);
        let opts = faulty("test_hang", worker::SessionFault::StallChild);
        thread::scope(|scope| {
            let mut broker = Broker::with_options(scope, opts);
            broker.prepare(&bench.run_context()).expect("prepare");
            let stalled = dispatch(&vault, &ids, &input, "test_hang", Duration::from_secs(6));
            broker.submit(stalled).map_err(|_| "busy").unwrap();
            // 停住的暂存已经开始（暂存线程在等块）。
            wait_until(Duration::from_secs(30), || {
                broker.pump_events();
                broker.staging > 0
            });
            let started = Instant::now();
            let echo = dispatch(&vault, &ids, &input, "test_echo", Duration::from_secs(30));
            broker.submit(echo).map_err(|_| "busy").unwrap();
            let first = broker.next().expect("结果");
            assert_eq!(first.task_id, "task-test_echo", "另一个 worker 先完成");
            assert_eq!(
                first.outcome.result,
                AttemptResult::Done,
                "{:?}",
                first.outcome
            );
            assert!(
                started.elapsed() < Duration::from_secs(6),
                "{:?}",
                started.elapsed()
            );
            assert_eq!(broker.staging, 1, "停住的暂存还在等块");
            let second = broker.next().expect("结果");
            assert_eq!(second.task_id, "task-test_hang");
            assert_eq!(second.outcome.result, AttemptResult::Failed);
            assert_eq!(
                second.outcome.reason,
                Some(Reason::Timeout),
                "{:?}",
                second.outcome
            );
            assert!(second.staged.children.is_empty());
            drop((first, second));
            assert_eq!(broker.staging, 0);
            assert_eq!(vault.sweep_child_staging().expect("清扫"), 0, "暂存已删除");
            broker.shutdown();
        });
    });
}

/// 正常的大子文件（慢慢送来）暂存期间，另一个 worker 的取数照常答复、任务先完成；大子文件随后暂存成功。
// REQ: SBX-007
#[test]
fn sbx_007_a_large_child_streams_while_another_worker_reads() {
    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        let bench = Bench::new(&exe, false, 2, 30);
        let session = &bench.project.session;
        let vault = vault_of(session);
        let ids = ids_of(session);
        let input = store(&vault, &ids, TEXT);
        let staged = Arc::new(AtomicBool::new(false));
        let opts = faulty(
            "test_children",
            worker::SessionFault::SlowChild {
                bytes: 4 * MIB,
                pause: Duration::from_millis(80),
                staged: Arc::clone(&staged),
            },
        );
        thread::scope(|scope| {
            let mut broker = Broker::with_options(scope, opts);
            broker.prepare(&bench.run_context()).expect("prepare");
            let wall = Duration::from_secs(60);
            let big = dispatch(&vault, &ids, &input, "test_children", wall);
            broker.submit(big).map_err(|_| "busy").unwrap();
            wait_until(Duration::from_secs(30), || {
                broker.pump_events();
                broker.staging > 0
            });
            let echo = dispatch(&vault, &ids, &input, "test_echo", wall);
            broker.submit(echo).map_err(|_| "busy").unwrap();
            let first = broker.next().expect("结果");
            assert_eq!(first.task_id, "task-test_echo");
            assert_eq!(
                first.outcome.result,
                AttemptResult::Done,
                "{:?}",
                first.outcome
            );
            assert_eq!(first.outcome.bytes_read, TEXT.len() as u64, "取数照常答复");
            assert!(
                !staged.load(std::sync::atomic::Ordering::SeqCst),
                "大子文件还在暂存"
            );
            let second = broker.next().expect("结果");
            assert_eq!(second.task_id, "task-test_children");
            assert_eq!(
                second.outcome.result,
                AttemptResult::Done,
                "{:?}",
                second.outcome
            );
            assert!(
                staged.load(std::sync::atomic::Ordering::SeqCst),
                "大子文件暂存成功"
            );
            // 真 worker 回传的 3 个照常带出；注入的那个不在 `done` 的清单里，随任务丢弃。
            assert_eq!(second.staged.children.len(), 3);
            drop((first, second));
            assert_eq!(vault.sweep_child_staging().expect("清扫"), 0);
            broker.shutdown();
        });
    });
}

/// 暂存结果按槽位与任务标识认领：对不上（任务已结束、槽位不是忙的）就丢弃，暂存删除，不回编号；对上了才记到任务上。
// REQ: SBX-007
#[test]
fn sbx_007_a_stage_result_for_another_task_is_discarded() {
    let project = TestProject::new();
    let vault = vault_of(&project.session);
    let ids = ids_of(&project.session);
    let input = store(&vault, &ids, TEXT);
    let child = b"child bytes";
    let sha256: [u8; 32] = Sha256::digest(child).into();
    let stage = || {
        vault
            .stage_stream(
                &ids.object_id(&sha256),
                &child[..],
                Expect {
                    sha256,
                    len: child.len() as u64,
                },
            )
            .expect("暂存")
    };
    let done = |ticket: u64| {
        let (reply, answer) = mpsc::sync_channel(1);
        (
            StageDone {
                slot: 1,
                ticket,
                result: Ok(stage()),
                sha256,
                reply,
            },
            answer,
        )
    };
    let mut state = SlotState::Busy(Box::new(Assigned {
        task_id: "t".into(),
        ticket: 1,
        order: None,
        input: vault.open_ranged(&input.id, input.len).expect("打开"),
        vault: &vault,
        ids: &ids,
        staged: Vec::new(),
        ir_spill: None,
    }));
    // 上一个任务的结果（标识对不上）。
    let (stale, answer) = done(2);
    assert!(!claim_staged(Some(&mut state), stale));
    assert!(answer.recv().is_err(), "不回编号");
    assert_eq!(vault.sweep_child_staging().expect("清扫"), 0, "丢弃即删除");
    // 槽位已不在。
    let (orphan, answer) = done(1);
    assert!(!claim_staged(None, orphan));
    assert!(answer.recv().is_err());
    assert_eq!(vault.sweep_child_staging().expect("清扫"), 0);
    // 对上了：记到任务上，回编号。
    let (mine, answer) = done(1);
    assert!(claim_staged(Some(&mut state), mine));
    assert_eq!(answer.recv().unwrap().expect("编号"), (0, sha256));
    match &state {
        SlotState::Busy(assigned) => assert_eq!(assigned.staged.len(), 1),
        _ => unreachable!(),
    }
    drop(state);
    assert_eq!(vault.sweep_child_staging().expect("清扫"), 0);
}

/// 会话线程 panic：守卫强杀回收进程、发 `internal` 的结束事件，预算的计数撤销；会话线程不发结束事件就结束：`next()`
/// 看到线程已结束，补一个 `internal` 结果。两种情形 `next()` 都不挂住，收尾后没有遗留的线程。
// REQ: SBX-005
#[test]
fn sbx_005_a_session_that_dies_never_hangs_next() {
    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        let bench = Bench::new(&exe, false, 1, 30);
        let session = &bench.project.session;
        let vault = vault_of(session);
        let ids = ids_of(session);
        let input = store(&vault, &ids, TEXT);
        for fault in [worker::SessionFault::Panic, worker::SessionFault::Silent] {
            let name = format!("{fault:?}");
            thread::scope(|scope| {
                let mut broker = Broker::with_options(scope, faulty("test_echo", fault));
                broker.prepare(&bench.run_context()).expect("prepare");
                let job = dispatch(&vault, &ids, &input, "test_echo", Duration::from_secs(30));
                let done = run_one(&mut broker, job);
                assert_eq!(done.outcome.result, AttemptResult::Failed, "{name}");
                assert_eq!(done.outcome.reason, Some(Reason::Internal), "{name}");
                assert_eq!(done.outcome.worker_kind, Some(test_kind("test_echo")));
                assert!(done.staged.ir.is_none());
                let shared = broker.shared.clone().expect("已准备");
                assert_eq!(shared.budget.used(), 0, "{name}：预算撤销");
                // 之后的任务照常（不是运行级原因）。
                assert!(broker.broken.is_none(), "{name}");
                broker.shutdown();
                assert!(
                    broker.slots.is_empty() && broker.retired.is_empty(),
                    "{name}"
                );
            });
        }
    });
}

/// 证伪一条可疑时序（`workers = 2`、`hello` 偏慢）：同种类正在预启动的槽位不会占满并发数，`submit` 只在有进行中的任务时
/// 才交还（消费循环把“没有进行中的任务仍然 Busy”当成运行级的 `worker_unavailable`）。
// REQ: SBX-002
#[test]
fn sbx_002_slow_prestarts_never_make_submit_busy_without_work() {
    let exe = need_worker!();
    within(Duration::from_secs(180), move || {
        let bench = Bench::new(&exe, false, 2, 30);
        let session = &bench.project.session;
        let vault = vault_of(session);
        let ids = ids_of(session);
        let input = store(&vault, &ids, TEXT);
        let opts = faulty(
            "test_echo",
            worker::SessionFault::SlowHello(Duration::from_millis(1500)),
        );
        thread::scope(|scope| {
            let mut broker = Broker::with_options(scope, opts);
            broker.prepare(&bench.run_context()).expect("prepare");
            let wall = Duration::from_secs(30);
            let mut left = 6;
            let mut inflight = 0;
            let mut held: Option<Dispatch<'_>> = None;
            let mut busy = 0;
            while left > 0 || inflight > 0 {
                if left > 0 {
                    let job = held
                        .take()
                        .unwrap_or_else(|| dispatch(&vault, &ids, &input, "test_echo", wall));
                    match broker.submit(job) {
                        Ok(()) => {
                            left -= 1;
                            inflight += 1;
                            continue;
                        }
                        Err(Busy(job)) => {
                            assert!(inflight > 0, "没有进行中的任务时不许交还");
                            assert!(broker.has_work());
                            busy += 1;
                            held = Some(*job);
                        }
                    }
                }
                let done = broker.next().expect("有进行中的任务");
                assert_eq!(
                    done.outcome.result,
                    AttemptResult::Done,
                    "{:?}",
                    done.outcome
                );
                inflight -= 1;
            }
            assert!(broker.next().is_none());
            eprintln!("交还 {busy} 次");
            broker.shutdown();
        });
    });
}

// ----------------------------------------------------------------------
// 真实的沙箱启动
// ----------------------------------------------------------------------

/// 真实启动的完整消费运行（Windows：受限令牌派生的 LPAC、作业、缓解策略；Linux：Landlock 与 seccomp）。本机没有 WER 排除
/// 登记，`d` 缺失，等级 L0，所以最低等级设为 L0。
// REQ: SBX-007
#[test]
fn sbx_007_a_full_parse_run_with_the_real_broker_confined() {
    if !cfg!(any(windows, target_os = "linux")) {
        return;
    }
    let exe = need_worker!();
    within(Duration::from_secs(240), move || full_run(&exe, true));
}

/// 真实启动的试启动（`doctor`，规范第 15.2 节）：`hello`、外部读回一致、等级与缺失项、N 的依据；卷自检对临时目录（NTFS）
/// 报拒绝。
// REQ: SBX-004
#[test]
fn sbx_004_trial_launch_reads_back_a_consistent_level() {
    if !cfg!(any(windows, target_os = "linux")) {
        return;
    }
    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        let install = Install::new(&exe, true);
        let data = tempfile::tempdir().unwrap();
        let config = config(1, 30);
        let roots = if cfg!(windows) {
            vec![data.path().to_path_buf()]
        } else {
            Vec::new()
        };
        let trial = worker::trial(
            &install.paths(data.path()),
            &config,
            &roots,
            LaunchMode::Confined,
            &WorkerKind::Selfcheck,
            options(true).timing,
        )
        .expect("试启动");
        assert!(trial.level.readback_consistent, "{trial:?}");
        assert!(!trial.level.missing.contains(&Missing::W), "{trial:?}");
        assert!(!trial.level.missing.contains(&Missing::N), "{trial:?}");
        if cfg!(windows) {
            assert_eq!(trial.roots, vec![RootAccess::Denied], "{trial:?}");
        }
        eprintln!(
            "试启动：{:?}，缺失 {:?}，N {:?}",
            trial.level.level, trial.level.missing, trial.net_basis
        );
        // 只读：没有 worker 可执行文件时报缺失。
        let empty = tempfile::tempdir().unwrap();
        let paths = ProductPaths {
            program_dir: empty.path(),
            runtime_dir: empty.path(),
            data_dir: empty.path(),
            key_dir: empty.path(),
        };
        assert_eq!(
            super::super::trial_launch(&paths, &config, &[]),
            Err(TrialError::WorkerMissing)
        );
    });
}

// ----------------------------------------------------------------------
// 切片 5：子文件成为文档、不带哈希的子文件、重复成员、`password_required` 带结果、候选口令（端到端，真实的 worker）
// ----------------------------------------------------------------------

/// 端到端的根：`kinds` 里每个测试种类一个容器文档，按“磁盘上导入的文件 `<种类>.zip`”登记（内容互不相同），返回文档 ID
/// （顺序同 `kinds`）。这些根是真正的文档，所以子文件的“所在位置”能一路回溯到它们。
fn import_roots(session: &crate::modules::project::ProjectSession, kinds: &[&str]) -> Vec<String> {
    use crate::modules::ingest::{
        ContentContext, FileOrigin, ProvenanceKind, file_item_ids, prepare_bytes, record_content,
    };
    use clairmap_contracts::ingest::{DuplicatePolicy, codes};
    // 批次 ID 是固定的：这里只看文档与出处，不建批次行。
    const BATCH: &str = "0190aaaa-0000-7000-8000-0000000000e1";
    kinds
        .iter()
        .map(|kind| {
            let name = format!("{kind}.zip");
            let bytes = format!("clairmap container for {kind}\n");
            let prepared = prepare_bytes(session, bytes.as_bytes()).expect("准备");
            let ids = ids_of(session);
            let abs = format!("/资料/{name}");
            let item = file_item_ids(&ids, BATCH, abs.as_bytes()).expect("ID");
            write_tx(session, |tx| {
                record_content(
                    tx,
                    &prepared,
                    &ContentContext {
                        on_duplicate: DuplicatePolicy::Append,
                        source: None,
                        kind: ProvenanceKind::File {
                            batch_id: BATCH,
                            ordinal: 0,
                            origin: FileOrigin {
                                provenance_id: &item.provenance_id,
                                method: codes::method::FILE,
                                parent_document_id: None,
                                relation: None,
                                abs_path: &abs,
                                path_raw: None,
                                rel_path: None,
                                file_name: &name,
                                size: Some(prepared.size),
                                modified_ms: None,
                                created_ms: None,
                                zone_raw: None,
                                origin_url: None,
                                referrer_url: None,
                                zone_id: None,
                            },
                        },
                    },
                )
            });
            prepared.document_id
        })
        .collect()
}

/// 跑一次消费运行（不施加沙箱、2 个 worker）：根文档 `roots` 各按 `kinds` 里对应的测试种类解析。根的解析任务由登记
/// 文档的那一步入队（与导入相同），这里不再入队。
fn run_tree(bench: &Bench, roots: &[String], kinds: &[&str]) -> ParseOutcome {
    let session = &bench.project.session;
    let vault = vault_of(session);
    let ids = ids_of(session);
    // 这里的主体全是文档 ID：`input`（种类名作主体的任务才读）给一个不落盘的占位。
    let inputs = TreeInputs {
        input: Stored {
            id: ids.object_id(&[0_u8; 32]),
            sha256: [0_u8; 32],
            len: 0,
        },
        db: &session.db,
        roots: roots
            .iter()
            .zip(kinds)
            .map(|(root, kind)| (root.clone(), test_kind(kind)))
            .collect(),
    };
    thread::scope(|scope| {
        let mut broker = Broker::with_options(scope, options(false));
        let outcome = run_parse(
            session,
            &request(bench, None),
            &vault,
            &ids,
            &inputs,
            &mut broker,
        )
        .expect("运行");
        assert!(broker.closed, "shutdown 恰好一次");
        outcome
    })
}

/// 容器 `parent` 的直接子文件：`(文档 ID, SHA-256, 字节数)`。经导入模块的公开接口查（它的失败是 `IngestError`，
/// 读事务只认 `SqlError`）。
fn children_of(
    session: &crate::modules::project::ProjectSession,
    parent: &str,
) -> Vec<(String, String, u64)> {
    session
        .db
        .read(|view| {
            crate::modules::ingest::list_children(view, parent, 100, 0).map_err(ingest_sql)
        })
        .expect("读")
        .0
        .into_iter()
        .map(|row| (row.document_id, row.sha256, row.size))
        .collect()
}

fn ingest_sql(error: crate::modules::ingest::IngestError) -> crate::infra::db::SqlError {
    match error {
        crate::modules::ingest::IngestError::Sql(error) => error,
        _ => crate::infra::db::SqlError::row_shape(0),
    }
}

/// 文档的“所在位置”（导入模块的公开接口，`doc show` 用）。
fn location_of(
    session: &crate::modules::project::ProjectSession,
    document_id: &str,
) -> clairmap_contracts::ingest::DocumentLocation {
    session
        .db
        .read(|view| {
            crate::modules::ingest::document_location(view, document_id).map_err(ingest_sql)
        })
        .expect("读")
        .expect("子文件有所在位置")
}

/// 本项目审计链上 `parse` 事件里 `children_published` 的最大值（消费运行的 done 事件里带的）。
fn published_in_audit(session: &crate::modules::project::ProjectSession) -> Option<u64> {
    let parse = serde_json::to_value(clairmap_contracts::audit::AuditAction::Parse).ok();
    crate::modules::audit::list_events(&session.db)
        .expect("审计")
        .into_iter()
        .filter(|event| Some(serde_json::Value::String(event.action.clone())) == parse)
        .filter_map(|event| {
            event.detail.and_then(|detail| {
                detail
                    .get("children_published")
                    .and_then(serde_json::Value::as_u64)
            })
        })
        .max()
}

/// 文档最新一代的解析摘要（`doc show` 用的那一份）。
fn parse_of(
    session: &crate::modules::project::ProjectSession,
    document_id: &str,
) -> Option<clairmap_contracts::parse_cmd::DocDetailParse> {
    session
        .db
        .read(|view| crate::modules::parse::detail_parts(view, document_id, None, None))
        .expect("读")
        .parse
}

fn assert_state(
    rows: &HashMap<String, (String, i64, Option<String>)>,
    subject: &str,
    state: &str,
    class: Option<&str>,
) {
    let row = rows
        .get(subject)
        .unwrap_or_else(|| panic!("没有 {subject} 的任务"));
    assert_eq!(row.0, state, "{subject}: {row:?}");
    assert_eq!(row.2.as_deref(), class, "{subject}: {row:?}");
}

/// 一个端到端用例的准备：项目、对象存储、根文档与已有的对象数。
struct E2e {
    bench: Bench,
    roots: Vec<String>,
    objects_before: usize,
}

fn e2e(exe: &Path, kinds: &[&str]) -> E2e {
    let bench = Bench::new(exe, false, 2, 30);
    let session = &bench.project.session;
    let roots = import_roots(session, kinds);
    let objects_before = vault_of(session).scan_ids().count();
    E2e {
        bench,
        roots,
        objects_before,
    }
}

impl E2e {
    fn session(&self) -> &crate::modules::project::ProjectSession {
        &self.bench.project.session
    }
}

// REQ: ING-009（端到端：容器展开出的子文件成为文档，各有自己的解析任务并被解析；`expand` 批次收尾；ADR-0036 D61）
#[test]
fn ing_009_children_become_documents_with_their_own_parse_tasks_end_to_end() {
    let exe = need_worker!();
    within(Duration::from_secs(240), move || {
        let setup = e2e(&exe, &["test_children"]);
        let session = setup.session();
        let vault = vault_of(session);
        let root = &setup.roots[0];
        let outcome = run_tree(&setup.bench, &setup.roots, &["test_children"]);
        let rows = states(session);
        assert_state(&rows, root, "done", None);
        let children = children_of(session, root);
        assert_eq!(children.len(), 3);
        let names: Vec<String> = children
            .iter()
            .map(|(document_id, _, _)| {
                assert_state(&rows, document_id, "done", None);
                // “所在位置”：从子文件回溯到磁盘上的文件（`doc show`）。
                let location = location_of(session, document_id);
                assert_eq!(location.other_occurrences, 0, "每个子文件一条成员出处");
                assert_eq!(location.containers.len(), 1);
                assert_eq!(location.containers[0].document_id, *root);
                assert_eq!(location.containers[0].name, "test_children.zip");
                assert_eq!(location.containers[0].method, "file");
                assert_eq!(location.containers[0].relation, None);
                location.member_name
            })
            .collect();
        assert_eq!(names, ["child-0.txt", "child-1.txt", "child-2.txt"]);
        // 子文件自己的解析结果：按各自的对象读到了内容。
        for (document_id, _, _) in &children {
            let parse = parse_of(session, document_id).expect("子文件有解析结果");
            assert_eq!(parse.state, "current");
            assert!(parse.blocks > 0, "{parse:?}");
        }
        assert_eq!(outcome.counts.taken, 4, "1 个容器加 3 个子文件");
        assert_eq!(outcome.children_published, 3);
        assert_eq!(vault.scan_ids().count(), setup.objects_before + 3);
        assert_eq!(vault.sweep_child_staging().expect("清扫"), 0);
        // `expand` 批次在运行结束的同一个写事务里收尾（D61 第 4 点）：done 事件带 `children_published`。
        assert_eq!(published_in_audit(session), Some(3));
    });
}

// REQ: ING-009（端到端：不带哈希的子文件由核心边收边算并照常发布；引用里谎报的哈希被拒收，什么都不留下；D61 第 4 点）
#[test]
fn ing_009_hashless_children_are_published_and_a_lying_reference_is_rejected_end_to_end() {
    let exe = need_worker!();
    within(Duration::from_secs(240), move || {
        let setup = e2e(
            &exe,
            &["test_children_unhashed", "test_children_unhashed_lie"],
        );
        let session = setup.session();
        let vault = vault_of(session);
        let (good, liar) = (setup.roots[0].as_str(), setup.roots[1].as_str());
        run_tree(
            &setup.bench,
            &setup.roots,
            &["test_children_unhashed", "test_children_unhashed_lie"],
        );
        let rows = states(session);
        assert_state(&rows, good, "done", None);
        assert_state(&rows, liar, "failed", Some("schema_invalid"));
        // 两种测试种类的子文件内容相同：只有通过的那一次发布了 3 个文档，谎报的那一次一个都没有。
        let children = children_of(session, good);
        assert_eq!(children.len(), 3);
        for (document_id, _, _) in &children {
            assert_state(&rows, document_id, "done", None);
            assert!(parse_of(session, document_id).expect("有解析结果").blocks > 0);
        }
        assert!(children_of(session, liar).is_empty());
        assert_eq!(vault.scan_ids().count(), setup.objects_before + 3);
        assert_eq!(
            vault.sweep_child_staging().expect("清扫"),
            0,
            "被拒收的暂存已删除"
        );
        assert_eq!(published_in_audit(session), Some(3));
    });
}

// REQ: ING-009、ING-010（端到端：同名同内容的成员只有一个文档、两条出处；GBK 的成员名保留原始字节；D61 第 1、3 点）
#[test]
fn ing_009_duplicate_members_share_a_document_and_keep_raw_name_bytes_end_to_end() {
    let exe = need_worker!();
    within(Duration::from_secs(240), move || {
        let setup = e2e(&exe, &["test_children_duplicate"]);
        let session = setup.session();
        let vault = vault_of(session);
        let root = setup.roots[0].as_str();
        run_tree(&setup.bench, &setup.roots, &["test_children_duplicate"]);
        let rows = states(session);
        assert_state(&rows, root, "done", None);
        let children = children_of(session, root);
        assert_eq!(children.len(), 2, "重复内容只算一个文档");
        let sha = |text: &str| {
            let digest: [u8; 32] = Sha256::digest(text.as_bytes()).into();
            crate::modules::ingest::sha256_hex(&digest)
        };
        let find = |text: &str| {
            children
                .iter()
                .find(|(_, sha256, _)| *sha256 == sha(text))
                .unwrap_or_else(|| panic!("没有内容为 {text:?} 的子文件"))
        };
        let dup = find("clairmap duplicate member\n");
        let gbk_named = find("clairmap gbk named member\n");
        assert_state(&rows, &dup.0, "done", None);
        assert_state(&rows, &gbk_named.0, "done", None);
        // 同名同内容的两个成员：同一个文档、两条成员出处（“另有几处”为 1；出处 ID 的不同在 `children` 的单元测试里验）。
        let dup_location = location_of(session, &dup.0);
        assert_eq!(dup_location.member_name, "dup.bin");
        assert_eq!(dup_location.other_occurrences, 1);
        // GBK 的成员名：展示形式是解码后的名字（原始字节另存，见 `children` 的单元测试）。
        let named = location_of(session, &gbk_named.0);
        assert_eq!(named.member_name, "报告.txt");
        assert_eq!(named.other_occurrences, 0);
        assert_eq!(vault.scan_ids().count(), setup.objects_before + 2);
        assert_eq!(vault.sweep_child_staging().expect("清扫"), 0);
        assert_eq!(
            published_in_audit(session),
            Some(3),
            "3 个成员都发布了（1 个只是追加了出处）"
        );
    });
}

// REQ: PRS-007、ING-009（端到端：`password_required` 带结果——IR 与子文件落库发布、任务记 `blocked`、质量标记含
// `password_required`；没有 `ir-head` 仍是协议违规；D63 第 3 点）
#[test]
fn ing_009_password_required_keeps_ir_and_children_and_blocks_the_task_end_to_end() {
    let exe = need_worker!();
    within(Duration::from_secs(240), move || {
        let kinds = [
            "test_password_required",
            "test_password_required_head_only",
            "test_password_required_no_flag",
            "test_password_required_no_head",
        ];
        let setup = e2e(&exe, &kinds);
        let session = setup.session();
        let vault = vault_of(session);
        let roots = &setup.roots;
        run_tree(&setup.bench, roots, &kinds);
        let rows = states(session);
        assert_state(&rows, &roots[0], "blocked", None);
        assert_state(&rows, &roots[1], "blocked", None);
        assert_state(&rows, &roots[2], "blocked", None);
        assert_state(&rows, &roots[3], "failed", Some("protocol_violation"));
        // 带子文件的那种：结果行是当前的一代，质量标记含 `password_required`；子文件成为文档并被解析。
        let parse = parse_of(session, &roots[0]).expect("有结果行");
        assert_eq!(parse.state, "current");
        assert_eq!(parse.task_state, "blocked");
        assert!(
            parse
                .quality
                .contains(&clairmap_contracts::ir::QualityFlag::PasswordRequired)
        );
        let children = children_of(session, &roots[0]);
        assert_eq!(children.len(), 1);
        assert_state(&rows, &children[0].0, "done", None);
        // 头部加密的容器：只有 `ir-head`，没有块，也没有子文件。
        let head_only = parse_of(session, &roots[1]).expect("有结果行");
        assert_eq!(head_only.blocks, 0);
        assert!(
            head_only
                .quality
                .contains(&clairmap_contracts::ir::QualityFlag::PasswordRequired)
        );
        assert!(children_of(session, &roots[1]).is_empty());
        // worker 没带质量标记时核心补上（结果行里一定有）。
        let no_flag = parse_of(session, &roots[2]).expect("有结果行");
        assert!(
            no_flag
                .quality
                .contains(&clairmap_contracts::ir::QualityFlag::PasswordRequired)
        );
        // 没有 `ir-head`：协议违规，不留结果行。
        assert!(parse_of(session, &roots[3]).is_none());
        // `doc show` 的提示：本文档的任务在等口令。
        let hints = session
            .db
            .read(|view| crate::modules::parse::document_hints(view, &roots[0]))
            .expect("读")
            .expect("有提示");
        assert_eq!(hints.awaiting_credentials, Some(1));
        assert_eq!(vault.scan_ids().count(), setup.objects_before + 1);
        assert_eq!(vault.sweep_child_staging().expect("清扫"), 0);
    });
}

// REQ: ING-009、LOG-004（端到端：候选口令随任务下发，`done.password_index` 换成条目 ID 记成功；越界的下标是协议违规；
// 口令不进审计事件；D63 第 1 点）
#[test]
fn ing_009_password_index_notes_success_on_the_entry_and_a_lying_index_is_a_protocol_violation_end_to_end()
 {
    let exe = need_worker!();
    within(Duration::from_secs(240), move || {
        let kinds = [
            "test_password_index",
            "test_password_index_blocked",
            "test_password_index_lie",
        ];
        let setup = e2e(&exe, &kinds);
        let session = setup.session();
        let ids = ids_of(session);
        // 口令本：先加 alpha、再加 beta → 快照顺序是 [beta, alpha]；worker 报“最后一个”可用（下标 1）→ 记在 alpha 上。
        for secret in ["s3cret-alpha-7Q", "s3cret-beta-9Z"] {
            let secret = zeroize::Zeroizing::new(secret.to_string());
            write_tx(session, |tx| {
                crate::modules::parse::add_password(tx, &ids, &secret)
            });
        }
        let values = |masked: bool| {
            session
                .db
                .read(|view| crate::modules::parse::list_passwords(view, masked))
                .expect("列出")
                .entries
                .into_iter()
                .map(|entry| (entry.value, entry.success_count))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            values(false),
            [
                ("s3cret-beta-9Z".to_string(), 0),
                ("s3cret-alpha-7Q".to_string(), 0)
            ]
        );
        run_tree(&setup.bench, &setup.roots, &kinds);
        let rows = states(session);
        assert_state(&rows, &setup.roots[0], "done", None);
        assert_state(&rows, &setup.roots[1], "blocked", None);
        assert_state(&rows, &setup.roots[2], "failed", Some("protocol_violation"));
        // 两次成功都记在 alpha 上（`ok` 与 `blocked` 都带下标）；越界的下标什么都不记。
        assert_eq!(
            values(false),
            [
                ("s3cret-alpha-7Q".to_string(), 2),
                ("s3cret-beta-9Z".to_string(), 0)
            ],
            "刚成功的排到最前"
        );
        // 审计事件里没有口令；遮挡模式下核心给出的就是固定的遮挡串。
        let events = crate::modules::audit::list_events(&session.db).expect("审计");
        let text = format!("{events:?}");
        for secret in ["s3cret-alpha-7Q", "s3cret-beta-9Z"] {
            assert!(!text.contains(secret), "审计事件里出现了口令");
            assert!(
                !values(true).iter().any(|(value, _)| value.contains(secret)),
                "遮挡模式下不出口令"
            );
        }
    });
}

// ----------------------------------------------------------------------
// 切片 5 第二轮：生产构建的 worker 的端到端（样本生成与用例各一个文件）
// ----------------------------------------------------------------------

#[path = "e2e_production.rs"]
mod production;
#[path = "e2e_samples.rs"]
mod samples;
