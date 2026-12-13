//! 降级环境矩阵（docs/specs/sandbox.md 第 16.2 节）与第 16.5 节的补缺：核心层用真实 worker 进程跑的端到端用例
//! （切片 3 轨道 E 第二段）。
//!
//! - `cargo xtask sandbox-matrix` 的 core 组跑 `cargo test -p clairmap-core --lib --tests -- matrix_ --include-ignored`，所以矩阵
//!   用例的函数名一律以 `matrix_` 开头，需求编号放在后面。
//! - 起真进程的用例要 `CLAIRMAP_TEST_WORKER_EXE`（`clairmap-worker` 带 `test-kinds` 构建的产物，规范第 16.4 节）；没有设置时打印
//!   一行后直接通过（夹具与 `pool_tests.rs` 共用）。
//! - 每行断言三件事：自动判到的实际等级与缺失项；最低等级为 L2、L1（缺省）、L0 时的结论（运行 / 拒绝 / 运行并提示）；
//!   拒绝时确实没有发出任何 `task`——任务留在 `queued`、尝试数为 0，worker 没有收到文档数据。
//! - 只在 Windows 上成立的行用 `#[cfg(windows)]` 包住；Linux 的行由 Linux 轨道另写。
//! - 只在一次性运行器上跑的行标 `#[ignore]`，函数开头再查 `CLAIRMAP_DISPOSABLE_RUNNER=1`：它们依赖工作流事先改好的机器
//!   状态（注册表、挂载的 FAT 卷），用例自己不改任何机器级设置。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use clairmap_contracts::config::{SandboxConfig, SandboxLevel};
use clairmap_contracts::system::MinLevelSource;
use clairmap_contracts::worker::{AttemptResult, Reason};
#[cfg(windows)]
use clairmap_contracts::worker::{Missing, RootAccess};

use super::tests::{
    Bench, KindInputs, MIB, Stored, TEXT, WORKER_ENV, dispatch, enqueue, need_worker, options,
    states, store, test_worker, within,
};
use super::*;
use crate::modules::ingest::test_support::{ids_of, vault_of};
use crate::modules::parse::{ParseError, ParseOutcome, ParseRequest, Trigger, run_parse};

/// 三种最低等级，从严到宽。
const MINIMUMS: [SandboxLevel; 3] = [SandboxLevel::L2, SandboxLevel::L1, SandboxLevel::L0];

// ----------------------------------------------------------------------
// 夹具
// ----------------------------------------------------------------------

/// 这一组用例的前提是“WER 排除登记已在”（等于产品在本机运行过一次）。缺了就照产品的做法补上：当前用户的登记，
/// 只有 worker 的文件名。这样用例不依赖别的测试先跑过 `clairmap init`（干净的机器上单独跑这一组也能过）。
/// 补不上时不在这里报错，由各行自己的断言说明；一次性运行器上“登记不可写”的那一行正是靠这一点。
fn ensure_wer_exclusion() {
    let _ = read_wer(true);
}

/// 一次完整的消费运行（`run_parse` 配上真实的 broker）。`paths` 为 `None` 时用 bench 自己的产品位置。
fn parse_run(
    bench: &Bench,
    opts: BrokerOptions,
    config: &SandboxConfig,
    input: &Stored,
    paths: Option<ProductPaths<'_>>,
) -> Result<ParseOutcome, ParseError> {
    ensure_wer_exclusion();
    let session = &bench.project.session;
    let vault = vault_of(session);
    let ids = ids_of(session);
    let inputs = KindInputs {
        input: input.clone(),
    };
    let request = ParseRequest {
        trigger: Trigger::Manual,
        limit: None,
        batch_time: None,
        run: RunContext {
            paths: paths.unwrap_or_else(|| bench.install.paths(&bench.data_dir)),
            project_dir: &session.dir,
            config,
            ocr: Default::default(),
        },
        min_level_source: MinLevelSource::File,
        state_probe: None,
        progress: None,
        prompts: Arc::new(crate::commands::NonInteractivePrompts::new(
            Default::default(),
        )),
        confirm_minutes: 0,
        fault: None,
    };
    thread::scope(|scope| {
        let mut broker = Broker::with_options(scope, opts);
        run_parse(session, &request, &vault, &ids, &inputs, &mut broker)
    })
}

/// 最低等级换成 `min` 的配置。
fn with_min(bench: &Bench, min: SandboxLevel) -> SandboxConfig {
    let mut config = bench.config.clone();
    config.min_level = min;
    config
}

/// 断言运行在 `prepare` 就被拒绝：没有取任何任务（`subject` 留在 `queued`、尝试数 0），返回中止的原因。
fn refused(result: Result<ParseOutcome, ParseError>, bench: &Bench, subject: &str) -> RunAbort {
    let abort = match result {
        Err(ParseError::Unavailable { abort }) => abort,
        Err(other) => panic!("应在 prepare 拒绝：{other:?}"),
        Ok(outcome) => panic!("应拒绝，却运行了：{outcome:?}"),
    };
    let rows = states(&bench.project.session);
    assert_eq!(
        rows.get(subject),
        Some(&("queued".to_string(), 0, None)),
        "拒绝时不取任务、不发 task：{rows:?}"
    );
    abort
}

/// 断言运行完成且 `subject` 成功处理。
fn ran(result: Result<ParseOutcome, ParseError>, bench: &Bench, subject: &str) -> ParseOutcome {
    let outcome = match result {
        Ok(outcome) => outcome,
        Err(error) => panic!("应运行：{error:?}"),
    };
    let rows = states(&bench.project.session);
    assert_eq!(
        rows.get(subject).map(|row| row.0.as_str()),
        Some("done"),
        "{rows:?}"
    );
    outcome
}

/// 一次性运行器上才跑的用例：没有 `CLAIRMAP_DISPOSABLE_RUNNER=1` 时打印一行并返回假。
#[cfg(windows)]
fn disposable_runner() -> bool {
    if std::env::var_os("CLAIRMAP_DISPOSABLE_RUNNER").is_some_and(|value| value == "1") {
        return true;
    }
    eprintln!("跳过：只在一次性运行器上跑（设 CLAIRMAP_DISPOSABLE_RUNNER=1）");
    false
}

/// “正常机器”的各行还有一个前提：没有机器级的转储配置（全局或按 worker 文件名的本地转储、自动启动的事后调试器）。
/// 有的话核心照规范判 L0（d），这些行的期望都对不上；在这里先说清楚，免得读到的是一串对不上的等级。
/// GitHub 的 windows-2022 托管运行器镜像就带着这种配置，工作流在跑测试之前先把它清掉（`.github/workflows/ci.yml`）。
#[cfg(windows)]
fn require_no_machine_dump_config() {
    let names = [super::super::worker_file_name()];
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let dumps = platform::machine_dump_config(&names);
    assert!(
        !dumps.permits_dumps(),
        "本机有机器级的转储配置（本地转储或自动启动的事后调试器），核心会判 L0（d）；这一行要求没有：{dumps:?}"
    );
}

/// 这块卷的根在沙箱里实际打不打得开：起一个真实沙箱里的 `selfcheck`，只探这一个根——产品做卷自检走的同一条路
/// （规范第 3.8 节“判定以沙箱里实际打得开为准”）。FAT 卷的两行据此分辨前提成立与否。
#[cfg(windows)]
fn sandbox_opens(exe: &Path, root: &Path) -> RootAccess {
    let install = super::tests::Install::new(exe, true);
    let data = tempfile::tempdir().expect("数据目录");
    let names = [super::super::worker_file_name()];
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    // 最低等级 L0：这里只要探测的答复，不让等级挡住。
    let config = super::tests::config(1, 30);
    ensure_wer_exclusion();
    let (wer, _) = read_wer(false);
    let mut setup = WorkerSetup::new(
        &install.paths(data.path()),
        &config,
        LaunchMode::Confined,
        platform::probe(),
        platform::machine_dump_config(&names),
        wer,
    );
    setup.timing = options(true).timing;
    let shared = Arc::new(RunShared {
        setup,
        budget: OutputBudget::new(OUTPUT_BUDGET),
        space: SpaceGauge::new(data.path()),
    });
    let launcher = Launcher::start().expect("启动线程");
    let outcome = worker::run_selfcheck(
        &shared,
        &launcher,
        &WorkerKind::Selfcheck,
        &[root.to_path_buf()],
        false,
    )
    .unwrap_or_else(|failure| panic!("探 {} 的自检没有成功：{failure:?}", root.display()));
    drop(launcher);
    assert_eq!(outcome.roots.len(), 1, "{outcome:?}");
    outcome.roots[0]
}

/// 带故障启动的 broker 选项（Windows，真实的沙箱少施加或多给一项）。
#[cfg(windows)]
fn faulted(faults: platform::test_faults::LaunchFaults) -> BrokerOptions {
    BrokerOptions {
        mode: LaunchMode::Faulted(faults),
        ..options(true)
    }
}

// ----------------------------------------------------------------------
// 第 16.2 节：本机能跑的行
// ----------------------------------------------------------------------

/// `yara` 种类的试启动（ADR-0039 D92，落点 B：与其他种类同一套缓解策略，`mitigations_off = &[]`，不加系统调用）：
/// 在任何环境里它的结果都应与 `selfcheck` 的试启动（[`trial_launch`]）一致——都成功，或因同一个原因失败。
/// 三种最低等级各试一次；降级环境的各行在断言完自己的那一行之后也可以调它。
fn assert_yara_kind_matches_selfcheck(paths: &ProductPaths<'_>, config: &SandboxConfig) {
    let selfcheck = crate::infra::sandbox::trial_launch(paths, config, &[]);
    let yara = crate::infra::sandbox::trial_yara_kind(paths, config);
    match (selfcheck, yara) {
        (Ok(_), Ok(())) => {}
        (Err(expected), Err(actual)) => {
            assert_eq!(
                std::mem::discriminant(&expected),
                std::mem::discriminant(&actual),
                "yara 种类与 selfcheck 的试启动失败原因不同：{expected:?} 对 {actual:?}"
            );
        }
        (expected, actual) => {
            panic!("yara 种类与 selfcheck 的试启动结果不一致：{expected:?} 对 {actual:?}")
        }
    }
}

/// `yara` 种类的试启动在三种最低等级下都与 `selfcheck` 一致（矩阵的 core 组在哪个环境里跑，这一行就在那个环境里成立）。
#[test]
fn matrix_sbx_004_yara_kind_trial_matches_selfcheck_at_every_minimum() {
    // REQ: SBX-004、EXT-003
    let exe = need_worker!();
    within(Duration::from_secs(240), move || {
        let install = super::tests::Install::new(&exe, true);
        let data = tempfile::tempdir().expect("数据目录");
        for min in MINIMUMS {
            let mut config = super::tests::config(1, 30);
            config.min_level = min;
            assert_yara_kind_matches_selfcheck(&install.paths(data.path()), &config);
        }
    });
}

/// Windows，正常（排除登记已在、没有机器级转储配置）：L3，三种最低等级都运行，不降级、不提示。
///
/// 例外是缓解策略用单值形式的旧系统（Server 2016，14393）：那里用 lowbox 令牌创建进程时系统不接受缓解策略属性，
/// 核心按设计不带缓解策略启动（规范第 5.8 节），正常情况就是 L2——缺失项恰为十项缓解策略，三种最低等级照样都运行，并提示。
#[cfg(windows)]
#[test]
fn matrix_sbx_004_windows_normal_is_l3_and_runs_at_every_minimum() {
    // REQ: SBX-004
    use clairmap_platform::sandbox::MitigationForm;

    let exe = need_worker!();
    within(Duration::from_secs(240), move || {
        let started = Instant::now();
        let old_system = platform::probe()
            .windows
            .is_some_and(|probe| probe.mitigation_form == Observed::Value(MitigationForm::Single));
        ensure_wer_exclusion();
        let (wer, _) = read_wer(false);
        assert!(
            wer_complete(&wer),
            "本机缺 WER 排除登记，而且补不上：这一行要求登记已在"
        );
        require_no_machine_dump_config();
        let bench = Bench::new(&exe, true, 1, 30);
        let session = &bench.project.session;
        let input = store(&vault_of(session), &ids_of(session), TEXT);
        for min in MINIMUMS {
            let subject = format!("test_echo#{min:?}");
            enqueue(session, &[&subject]);
            let config = with_min(&bench, min);
            let outcome = ran(
                parse_run(&bench, options(true), &config, &input, None),
                &bench,
                &subject,
            );
            if old_system {
                assert_eq!(
                    outcome.sandbox_level,
                    SandboxLevel::L2,
                    "{min:?}: {outcome:?}"
                );
                assert!(outcome.degraded, "L2 要提示：{outcome:?}");
                let missing: Vec<Missing> = outcome
                    .missing
                    .iter()
                    .copied()
                    .filter(|item| !item.is_record_only())
                    .collect();
                assert_eq!(
                    missing,
                    [
                        Missing::Win32k,
                        Missing::DynamicCode,
                        Missing::StrictHandle,
                        Missing::ExtensionPoint,
                        Missing::Font,
                        Missing::ImageRemote,
                        Missing::ImageLowIl,
                        Missing::Aslr,
                        Missing::HeapTerminate,
                        Missing::Cfg,
                    ],
                    "{outcome:?}"
                );
            } else {
                assert_eq!(
                    outcome.sandbox_level,
                    SandboxLevel::L3,
                    "{min:?}: {outcome:?}"
                );
                assert!(!outcome.degraded, "L3 不提示：{outcome:?}");
                assert!(
                    outcome.missing.iter().all(|item| item.is_record_only()),
                    "{outcome:?}"
                );
            }
            assert!(outcome.net_basis.is_some(), "{outcome:?}");
            assert_eq!(outcome.counts.done, 1);
        }
        eprintln!("耗时 {:?}", started.elapsed());
    });
}

/// 运行时目录没有授权（规范第 3.3 节）：真实沙箱下 `prepare` 以 `sandbox_unavailable`（授权不对）拒绝，不取任务。
/// 授权不对时核心仍做一次只查产品位置的卷自检，用来分辨“运行时目录在没有访问控制的卷上”（那种情形报
/// `location_unprotected`，在一次性运行器上验证）；NTFS 上不是那种情形，结论必须仍是授权不对。
#[cfg(windows)]
#[test]
fn sbx_001_runtime_dir_without_the_grant_is_refused_as_runtime_acl() {
    // REQ: SBX-001
    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        // `confined = false` 的安装不给运行时目录授权；启动方式仍是真实的沙箱。
        let bench = Bench::new(&exe, false, 1, 30);
        let session = &bench.project.session;
        let input = store(&vault_of(session), &ids_of(session), TEXT);
        enqueue(session, &["test_echo"]);
        let abort = refused(
            parse_run(&bench, options(true), &bench.config, &input, None),
            &bench,
            "test_echo",
        );
        assert_eq!(abort.reason, Reason::SandboxUnavailable, "{abort:?}");
        assert_eq!(abort.cause, AbortCause::RuntimeAcl, "{abort:?}");
        assert!(abort.unprotected.is_empty(), "{abort:?}");
    });
}

/// 有访问控制的卷在沙箱里打不开（规范第 3.8 节）：系统盘的根由真实沙箱里的 `selfcheck` 去探，答复必须是拒绝。
/// 同时是 [`sandbox_opens`] 的对照——FAT 卷的两行靠它分辨前提，它在每台机器上都得先证明自己探得出“打不开”。
#[cfg(windows)]
#[test]
fn sbx_001_system_volume_root_is_denied_to_the_selfcheck_probe() {
    // REQ: SBX-001
    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        let drive = std::env::var_os("SystemDrive").expect("SystemDrive");
        let root = PathBuf::from(format!("{}\\", drive.to_string_lossy()));
        assert_eq!(sandbox_opens(&exe, &root), RootAccess::Denied, "{root:?}");
    });
}

/// Windows，LPAC 不可用（规范第 5.4、5.7 节）：探测不到 LPAC 时核心不请求它，于是 `n` 缺失、F 只到“宽”，实际 L0；
/// 最低等级 L2、L1 拒绝（预计等级就已低于最低等级，broker 在 `prepare` 里不起 worker；worker 一级同样以低于最低等级终止，
/// 不进入空闲）；最低等级 L0 时网络自检通过才运行，不过则不发 `hello`、照样拒绝。
///
/// 构造：broker 的 `prepare` 直接调用平台层的探测，测试换不了，所以在 worker 一级做——把探测结果的 `lpac` 改成拿不到，
/// 再用 `LaunchFaults { no_lpac }` 真的不设 LPAC 属性启动，二者合起来才是“这台机器没有 LPAC”。单用 `no_lpac`
/// （探测说有、实际没设）是“核心施加了却读回不符”，属于读回不一致那一行
/// （[`matrix_sbx_002_windows_readback_mismatch_is_refused_at_every_minimum`]）。
#[cfg(windows)]
#[test]
fn matrix_sbx_004_windows_without_lpac_is_l0_n_and_runs_only_at_l0() {
    // REQ: SBX-004
    use clairmap_platform::sandbox::test_faults::LaunchFaults;
    use std::sync::mpsc;

    use super::worker::{Event, HelloProblem, SpawnArgs, StartFailure};

    let exe = need_worker!();
    within(Duration::from_secs(240), move || {
        let started = Instant::now();
        let install = super::tests::Install::new(&exe, true);
        let data = tempfile::tempdir().expect("数据目录");
        let names = [super::super::worker_file_name()];
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut probe = platform::probe();
        probe.windows.as_mut().expect("Windows 的探测").lpac = Observed::Value(false);
        let faults = LaunchFaults {
            no_lpac: true,
            ..LaunchFaults::default()
        };
        let mut l0_outcome = None;
        for min in MINIMUMS {
            let mut config = super::tests::config(1, 30);
            config.min_level = min;
            ensure_wer_exclusion();
            let (wer, _) = read_wer(false);
            let mut setup = WorkerSetup::new(
                &install.paths(data.path()),
                &config,
                LaunchMode::Faulted(faults),
                probe.clone(),
                platform::machine_dump_config(&names),
                wer,
            );
            setup.timing = options(true).timing;
            // 预计等级：broker 的 `prepare` 据此决定拒绝与否。
            let expected = setup.expected_level();
            assert_eq!(expected.level, SandboxLevel::L0, "{expected:?}");
            assert!(expected.missing.contains(&Missing::N), "{expected:?}");
            assert_eq!(expected.below_minimum, min > SandboxLevel::L0, "{min:?}");
            let shared = Arc::new(RunShared {
                setup,
                budget: OutputBudget::new(OUTPUT_BUDGET),
                space: SpaceGauge::new(data.path()),
            });
            let launcher = Launcher::start().expect("启动线程");
            let (events, received) = mpsc::channel();
            let kind = super::tests::test_kind("test_echo");
            let handle = worker::spawn_worker(
                &shared,
                &launcher,
                SpawnArgs {
                    slot: 1,
                    kind: &kind,
                    events,
                    structure: false,
                    reject_below_minimum: true,
                },
            )
            .unwrap_or_else(|failure| panic!("起不来：{failure:?}"));
            match received.recv_timeout(Duration::from_secs(90)) {
                Ok(Event::Ready { level, .. }) => {
                    // 进入空闲：可以派任务，即“运行”。
                    assert_eq!(min, SandboxLevel::L0, "{level:?}");
                    assert!(
                        level.readback_consistent,
                        "没有请求 LPAC 不算读回不一致：{level:?}"
                    );
                    assert_eq!(level.level, SandboxLevel::L0);
                    assert!(level.missing.contains(&Missing::N), "{level:?}");
                    assert!(level.missing.contains(&Missing::FReadWide), "{level:?}");
                    l0_outcome = Some(format!("运行，N 的依据 {:?}", level.net_basis));
                    handle.stop();
                    match received.recv_timeout(Duration::from_secs(30)) {
                        Ok(Event::Gone {
                            failure: StartFailure::Stopped,
                            ..
                        }) => {}
                        _ => panic!("停止之后应收到 Stopped"),
                    }
                }
                Ok(Event::Gone { failure, .. }) => match failure {
                    StartFailure::BelowMinimum(level) => {
                        assert!(min > SandboxLevel::L0, "{level:?}");
                        assert!(level.readback_consistent, "{level:?}");
                        assert_eq!(level.level, SandboxLevel::L0);
                        assert!(level.missing.contains(&Missing::N), "{level:?}");
                    }
                    // 网络自检不过（第 5.7 节）：哪种最低等级都运行不了。
                    StartFailure::Hello(HelloProblem::NetCheck) => {
                        if min == SandboxLevel::L0 {
                            l0_outcome = Some("网络自检不过，拒绝".to_string());
                        }
                    }
                    other => panic!("{min:?}: {other:?}"),
                },
                Ok(_) => panic!("{min:?}: 意外的事件"),
                Err(_) => panic!("{min:?}: 等不到 worker 的事件"),
            }
            handle.join();
            drop(launcher);
        }
        eprintln!(
            "LPAC 不可用、最低等级 L0：{}；耗时 {:?}",
            l0_outcome.unwrap_or_default(),
            started.elapsed()
        );
    });
}

/// 外部读回与施加的措施不一致（规范第 4.10、5.4 节；第 16.1 节“外部读回”的 Windows 部分）：测试构建分别去掉 LPAC 属性、
/// 受限令牌、一项缓解策略（“缓解策略少传一项”），核心照常以为全部施加了，读回必须报不一致；一律 `sandbox_unavailable`，
/// 不看最低等级，不发 `task`。
///
/// 去掉 LPAC 的那一项走不到读回：普通 AppContainer 建得出 AFD 端点，worker 的网络自检在 `hello` 之前就不过
/// （本机 19045 实测），核心记 `NetCheckFailed`；网络依赖过滤平台的系统上自检可能通过，那时才是读回不一致。两种都是
/// 不看最低等级的拒绝，这里两种都认。
#[cfg(windows)]
#[test]
fn matrix_sbx_002_windows_readback_mismatch_is_refused_at_every_minimum() {
    // REQ: SBX-002
    // REQ: SBX-004
    use clairmap_platform::sandbox::Mitigation;
    use clairmap_platform::sandbox::test_faults::LaunchFaults;

    let exe = need_worker!();
    within(Duration::from_secs(300), move || {
        let started = Instant::now();
        // 预计等级低于最低等级时 `prepare` 先以此拒绝，走不到读回：这一行同样要求没有机器级的转储配置。
        require_no_machine_dump_config();
        let bench = Bench::new(&exe, true, 1, 30);
        let session = &bench.project.session;
        let input = store(&vault_of(session), &ids_of(session), TEXT);
        enqueue(session, &["test_echo"]);
        let cases = [
            (
                "去掉 LPAC",
                LaunchFaults {
                    no_lpac: true,
                    ..LaunchFaults::default()
                },
                Missing::N,
            ),
            (
                "去掉受限令牌",
                LaunchFaults {
                    no_restricted_token: true,
                    ..LaunchFaults::default()
                },
                Missing::W,
            ),
            (
                "少传一项缓解策略",
                LaunchFaults {
                    drop_mitigation: Some(Mitigation::DynamicCode),
                    ..LaunchFaults::default()
                },
                Missing::DynamicCode,
            ),
        ];
        for (what, faults, lost) in cases {
            for min in MINIMUMS {
                let config = with_min(&bench, min);
                let abort = refused(
                    parse_run(&bench, faulted(faults), &config, &input, None),
                    &bench,
                    "test_echo",
                );
                assert_eq!(abort.reason, Reason::SandboxUnavailable, "{what} {min:?}");
                if faults.no_lpac && abort.cause == AbortCause::NetCheckFailed {
                    continue;
                }
                assert_eq!(abort.cause, AbortCause::ReadbackMismatch, "{what} {min:?}");
                let level = abort.expected.expect("读回之后的等级");
                assert!(!level.readback_consistent, "{what}: {level:?}");
                assert!(level.missing.contains(&lost), "{what}: {level:?}");
            }
        }
        eprintln!("耗时 {:?}", started.elapsed());
    });
}

/// Windows，网络自检不过（规范第 5.7 节；第 16.1 节“网络自检”的 Windows 部分）：测试构建给令牌多带三个网络类 capability，
/// worker 自检连得出去、不发 `hello`，以 `NET_CHECK_FAILED` 退出；核心记 `n` 缺失，最低等级 L0 也拒绝。
#[cfg(windows)]
#[test]
fn matrix_sbx_004_windows_network_check_failure_is_refused_even_at_l0() {
    // REQ: SBX-004
    use clairmap_platform::sandbox::test_faults::LaunchFaults;

    let exe = need_worker!();
    within(Duration::from_secs(240), move || {
        let started = Instant::now();
        // 同上：预计等级低于最低等级时走不到网络自检。
        require_no_machine_dump_config();
        let bench = Bench::new(&exe, true, 1, 30);
        let session = &bench.project.session;
        let input = store(&vault_of(session), &ids_of(session), TEXT);
        enqueue(session, &["test_echo"]);
        let faults = LaunchFaults {
            net_caps: true,
            ..LaunchFaults::default()
        };
        for min in MINIMUMS {
            let config = with_min(&bench, min);
            let abort = refused(
                parse_run(&bench, faulted(faults), &config, &input, None),
                &bench,
                "test_echo",
            );
            assert_eq!(abort.reason, Reason::SandboxUnavailable, "{min:?}");
            assert_eq!(
                abort.cause,
                AbortCause::NetCheckFailed,
                "{min:?}: {abort:?}"
            );
        }
        eprintln!("耗时 {:?}", started.elapsed());
    });
}

/// 任一平台，网络自检不过（规范第 5.7、8.9 节）：worker 在 `hello` 之前以 `NET_CHECK_FAILED`（90）退出。现成的开关是测试种类
/// `test_exit_before_hello_90`（不施加沙箱的启动，三个平台都能跑），把它当作运行开始时的自检种类：三种最低等级都拒绝。
#[test]
fn matrix_sbx_004_network_check_failure_before_hello_is_refused_on_any_platform() {
    // REQ: SBX-004
    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        let started = Instant::now();
        let bench = Bench::new(&exe, false, 1, 30);
        let session = &bench.project.session;
        let input = store(&vault_of(session), &ids_of(session), TEXT);
        enqueue(session, &["test_echo"]);
        for min in MINIMUMS {
            let config = with_min(&bench, min);
            let opts = BrokerOptions {
                selfcheck_kind: super::tests::test_kind("test_exit_before_hello_90"),
                ..options(false)
            };
            let abort = refused(
                parse_run(&bench, opts, &config, &input, None),
                &bench,
                "test_echo",
            );
            assert_eq!(abort.reason, Reason::SandboxUnavailable, "{min:?}");
            // 预计等级（按本机探测）低于最低等级时在起 worker 之前就拒绝；L0 不会，必然走到网络自检。
            if min == SandboxLevel::L0 || abort.cause != AbortCause::BelowMinimum {
                assert_eq!(
                    abort.cause,
                    AbortCause::NetCheckFailed,
                    "{min:?}: {abort:?}"
                );
            }
        }
        eprintln!("耗时 {:?}", started.elapsed());
    });
}

/// 任一平台，`CLAIRMAP_SANDBOX_MIN_LEVEL` 已设（规范第 5.5 节）：不认它的值，按全局配置文件的最低等级判定，并给一条提示。
/// 用不施加沙箱的启动（实际等级恒为 L0）让结论只取决于最低等级：文件 L0、变量 L2 → 运行；文件 L2、变量 L0 → 拒绝。
/// 环境变量经 `EnvSource::fixed` 注入，不改进程环境。
#[test]
fn matrix_sbx_004_min_level_env_var_is_ignored_in_favour_of_the_global_file() {
    // REQ: SBX-004
    use crate::config::{CONFIG_FILE, EnvSource, resolve};

    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        let started = Instant::now();
        let bench = Bench::new(&exe, false, 1, 30);
        let session = &bench.project.session;
        let input = store(&vault_of(session), &ids_of(session), TEXT);
        enqueue(session, &["test_echo"]);
        for (file, env, runs) in [("L2", "L0", false), ("L0", "L2", true)] {
            let global = tempfile::tempdir().expect("全局配置目录");
            std::fs::write(
                global.path().join(CONFIG_FILE),
                format!("[sandbox]\nmin_level = \"{file}\"\nworkers = 1\n"),
            )
            .expect("写全局配置");
            let resolved = resolve(
                global.path(),
                &EnvSource::fixed([("CLAIRMAP_SANDBOX_MIN_LEVEL", env)]),
                None,
            )
            .expect("合成配置");
            let config = resolved.config.sandbox.clone();
            assert_eq!(format!("{:?}", config.min_level), file, "只认全局文件");
            let notice = resolved.min_level_env_notice().expect("一条提示");
            assert!(
                notice.contains(&format!("{file}（来自全局配置文件）")),
                "{notice}"
            );
            let result = parse_run(&bench, options(false), &config, &input, None);
            if runs {
                let outcome = ran(result, &bench, "test_echo");
                assert_eq!(outcome.sandbox_level, SandboxLevel::L0);
                assert!(outcome.degraded);
            } else {
                let abort = refused(result, &bench, "test_echo");
                assert_eq!(abort.reason, Reason::SandboxUnavailable);
                assert_eq!(abort.cause, AbortCause::BelowMinimum, "{abort:?}");
            }
        }
        eprintln!("耗时 {:?}", started.elapsed());
    });
}

// ----------------------------------------------------------------------
// 第 16.2 节：只在一次性运行器上跑的行（工作流事先改好机器状态）
// ----------------------------------------------------------------------

/// Windows，没有排除登记且自动补登记失败（规范第 5.4、15.1 节）：工作流删掉当前用户 `HKCU\...\ExcludedApplications` 里的
/// `clairmap-worker.exe` 并使该键不可写，再设 `CLAIRMAP_MATRIX_WER_UNWRITABLE=1`。期望 L0（`d`）；L2、L1 拒绝（提示 `clairmap init`），
/// L0 运行并提示。
#[cfg(windows)]
#[test]
#[ignore = "改注册表的权限，只在一次性运行器上跑：设 CLAIRMAP_DISPOSABLE_RUNNER=1"]
fn matrix_sbx_002_windows_without_wer_exclusion_and_failed_registration_is_l0_d() {
    // REQ: SBX-002
    // REQ: SBX-004
    if !disposable_runner() {
        return;
    }
    if std::env::var_os("CLAIRMAP_MATRIX_WER_UNWRITABLE").is_none_or(|value| value != "1") {
        eprintln!(
            "跳过：工作流没有设 CLAIRMAP_MATRIX_WER_UNWRITABLE=1（排除登记已删、该键不可写）"
        );
        return;
    }
    let exe = need_worker!();
    within(Duration::from_secs(240), move || {
        let bench = Bench::new(&exe, true, 1, 30);
        let session = &bench.project.session;
        let input = store(&vault_of(session), &ids_of(session), TEXT);
        enqueue(session, &["test_echo"]);
        // 生产的缺省：缺登记时自动补登记。
        let opts = BrokerOptions {
            auto_register_wer: true,
            ..options(true)
        };
        for min in [SandboxLevel::L2, SandboxLevel::L1] {
            let config = with_min(&bench, min);
            let abort = refused(
                parse_run(&bench, opts.clone(), &config, &input, None),
                &bench,
                "test_echo",
            );
            assert_eq!(abort.reason, Reason::SandboxUnavailable);
            assert_eq!(
                abort.cause,
                AbortCause::WerExclusionUnavailable,
                "{abort:?}"
            );
            let expected = abort.expected.expect("预计等级");
            assert_eq!(expected.level, SandboxLevel::L0);
            assert!(expected.missing.contains(&Missing::D), "{expected:?}");
        }
        let config = with_min(&bench, SandboxLevel::L0);
        let outcome = ran(
            parse_run(&bench, opts, &config, &input, None),
            &bench,
            "test_echo",
        );
        assert_eq!(outcome.sandbox_level, SandboxLevel::L0);
        assert!(outcome.degraded, "运行并提示");
        assert!(outcome.missing.contains(&Missing::D), "{outcome:?}");
    });
}

/// FAT 卷的根（工作流建好并挂载 FAT32 虚拟磁盘，经 `CLAIRMAP_TEST_FAT_ROOT` 给出；用例自己不挂）。
#[cfg(windows)]
fn fat_root() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("CLAIRMAP_TEST_FAT_ROOT")?);
    root.is_dir().then_some(root)
}

/// Windows，另插着 FAT 卷、产品位置都不在上面（规范第 3.8 节规则 1）：等级不变，三种最低等级都运行，结果数据带提醒。
#[cfg(windows)]
#[test]
#[ignore = "要挂载的 FAT 卷，只在一次性运行器上跑：设 CLAIRMAP_DISPOSABLE_RUNNER=1"]
fn matrix_sbx_003_windows_another_fat_volume_runs_with_a_reminder() {
    // REQ: SBX-003
    if !disposable_runner() {
        return;
    }
    let Some(fat) = fat_root() else {
        eprintln!("跳过：没有 CLAIRMAP_TEST_FAT_ROOT");
        return;
    };
    let exe = need_worker!();
    within(Duration::from_secs(240), move || {
        require_no_machine_dump_config();
        // 不是每块 FAT 卷在沙箱里都打得开（规范第 3.8 节）：打得开才是“沙箱挡不住的卷”，要有提醒；打不开时这块卷不该
        // 出现在提醒里。两种情形都核对，并把实际是哪一种打印出来。
        let access = sandbox_opens(&exe, &fat);
        let exposed = access == RootAccess::Opened;
        eprintln!(
            "FAT 卷 {} 在沙箱里 {access:?}：{}",
            fat.display(),
            if exposed {
                "沙箱挡不住，期望有提醒"
            } else {
                "不是沙箱挡不住的卷，期望没有提醒"
            }
        );
        let bench = Bench::new(&exe, true, 1, 30);
        let session = &bench.project.session;
        let input = store(&vault_of(session), &ids_of(session), TEXT);
        let shown = fat.to_string_lossy().to_lowercase();
        let shown = shown.trim_end_matches('\\').to_string();
        for min in MINIMUMS {
            let subject = format!("test_echo#{min:?}");
            enqueue(session, &[&subject]);
            let config = with_min(&bench, min);
            let outcome = ran(
                parse_run(&bench, options(true), &config, &input, None),
                &bench,
                &subject,
            );
            assert_eq!(
                outcome
                    .exposed_volumes
                    .iter()
                    .any(|volume| volume.to_lowercase().starts_with(&shown)),
                exposed,
                "提醒与沙箱里实际打不打得开（{access:?}）一致：{outcome:?}"
            );
        }
    });
}

/// Windows，数据目录、密钥目录或运行时目录在 FAT 卷上（规范第 3.8 节规则 2）：`location_unprotected`，不受最低等级影响，
/// 提示指出那一处位置；不发 `task`。
#[cfg(windows)]
#[test]
#[ignore = "要挂载的 FAT 卷，只在一次性运行器上跑：设 CLAIRMAP_DISPOSABLE_RUNNER=1"]
fn matrix_sbx_003_windows_product_location_on_fat_is_location_unprotected() {
    // REQ: SBX-003
    use clairmap_contracts::system::ProductLocation;

    if !disposable_runner() {
        return;
    }
    let Some(fat) = fat_root() else {
        eprintln!("跳过：没有 CLAIRMAP_TEST_FAT_ROOT");
        return;
    };
    let exe = need_worker!();
    within(Duration::from_secs(300), move || {
        require_no_machine_dump_config();
        // 规则 2 说的是“沙箱挡不住的卷”。这块 FAT 卷在沙箱里打不开时前提不成立（规范第 3.8 节以实际打得开为准），
        // 这一行在这台机器上验证不了：打印出来并跳过，不算通过的证据。
        let access = sandbox_opens(&exe, &fat);
        if access != RootAccess::Opened {
            eprintln!(
                "跳过：FAT 卷 {} 在沙箱里 {access:?}，不是沙箱挡不住的卷，规则 2 的前提不成立",
                fat.display()
            );
            return;
        }
        let bench = Bench::new(&exe, true, 1, 30);
        let session = &bench.project.session;
        let input = store(&vault_of(session), &ids_of(session), TEXT);
        enqueue(session, &["test_echo"]);
        let place = fat.join(format!("clairmap-matrix-{}", std::process::id()));
        let fat_data = place.join("data");
        let fat_keys = place.join("keys");
        let fat_program = place.join("app");
        let fat_runtime = fat_program.join(super::super::RUNTIME_SUBDIR);
        for dir in [&fat_data, &fat_keys, &fat_runtime] {
            std::fs::create_dir_all(dir).expect("在 FAT 卷上建目录");
        }
        std::fs::copy(&exe, super::super::worker_exe(&fat_runtime)).expect("复制 worker");
        // FAT 卷没有访问控制，授权必然做不了；规则 2 先于授权读回判定与否由产品决定，这里不强求授权成功。
        let _ = platform::grant_runtime_dir(&fat_runtime, super::super::RUNTIME_CAPABILITY);
        let ntfs = bench.install.paths(&bench.data_dir);
        let cases = [
            (
                ProductLocation::Data,
                ProductPaths {
                    data_dir: &fat_data,
                    ..ntfs
                },
            ),
            (
                ProductLocation::Key,
                ProductPaths {
                    key_dir: &fat_keys,
                    ..ntfs
                },
            ),
            (
                ProductLocation::Runtime,
                ProductPaths {
                    program_dir: &fat_program,
                    runtime_dir: &fat_runtime,
                    ..ntfs
                },
            ),
        ];
        for (location, paths) in cases {
            for min in MINIMUMS {
                let config = with_min(&bench, min);
                let abort = refused(
                    parse_run(&bench, options(true), &config, &input, Some(paths)),
                    &bench,
                    "test_echo",
                );
                assert_eq!(
                    abort.reason,
                    Reason::LocationUnprotected,
                    "{location:?} {min:?}"
                );
                assert_eq!(abort.cause, AbortCause::LocationUnprotected);
                assert!(
                    abort
                        .unprotected
                        .iter()
                        .any(|found| found.location == location),
                    "{location:?}: {abort:?}"
                );
            }
        }
        let _ = std::fs::remove_dir_all(&place);
    });
}

/// Windows，机器级本地转储（全局或按 worker 文件名）或自动启动的事后调试器（64 位或 32 位）：工作流先设好注册表，再设
/// `CLAIRMAP_MATRIX_MACHINE_DUMPS=1`，三种配置各跑一遍本用例。期望 L0（`d`）：最低等级 L2、L1 时核心拒绝启动 worker
/// （预计等级就已低于最低等级），L0 时运行并提示（规范第 5.4、16.2 节）。
#[cfg(windows)]
#[test]
#[ignore = "要机器级的转储配置，只在一次性运行器上跑：设 CLAIRMAP_DISPOSABLE_RUNNER=1"]
fn matrix_sbx_002_windows_machine_dump_settings_are_l0_d() {
    // REQ: SBX-002
    // REQ: SBX-004
    if !disposable_runner() {
        return;
    }
    if std::env::var_os("CLAIRMAP_MATRIX_MACHINE_DUMPS").is_none_or(|value| value != "1") {
        eprintln!("跳过：工作流没有设 CLAIRMAP_MATRIX_MACHINE_DUMPS=1");
        return;
    }
    let exe = need_worker!();
    within(Duration::from_secs(240), move || {
        let bench = Bench::new(&exe, true, 1, 30);
        let session = &bench.project.session;
        let input = store(&vault_of(session), &ids_of(session), TEXT);
        enqueue(session, &["test_echo"]);
        for min in [SandboxLevel::L2, SandboxLevel::L1] {
            let config = with_min(&bench, min);
            let abort = refused(
                parse_run(&bench, options(true), &config, &input, None),
                &bench,
                "test_echo",
            );
            assert_eq!(abort.reason, Reason::SandboxUnavailable);
            assert_eq!(abort.cause, AbortCause::BelowMinimum, "{abort:?}");
            let expected = abort.expected.expect("预计等级");
            assert_eq!(expected.level, SandboxLevel::L0);
            assert!(expected.missing.contains(&Missing::D), "{expected:?}");
        }
        let config = with_min(&bench, SandboxLevel::L0);
        let outcome = ran(
            parse_run(&bench, options(true), &config, &input, None),
            &bench,
            "test_echo",
        );
        assert_eq!(outcome.sandbox_level, SandboxLevel::L0);
        assert!(outcome.degraded);
        assert!(outcome.missing.contains(&Missing::D), "{outcome:?}");
    });
}

// ----------------------------------------------------------------------
// 第 16.5 节：SEC-006 扫描
// ----------------------------------------------------------------------

/// 系统临时目录与崩溃位置里读文件的上限：比它大的文件不读（只计数），不去读别的程序留下的大文件全文。产品自己的位置
/// 没有上限：那里的文件都是本程序写的，都要读到（带调试信息的 worker 可执行文件在切片 5 合入各解析器后超过 100 MiB）。
const SCAN_FILE_LIMIT: u64 = 64 * MIB;
/// 一次扫描至多看这么多个目录项。
const SCAN_ENTRY_LIMIT: usize = 20_000;
/// 扫描时每次读的字节数：内存与文件大小无关，标记跨块也能找到（块间保留标记长度减一的重叠）。
const SCAN_CHUNK: usize = 1024 * 1024;

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    let Some(&first) = needle.first() else {
        return true;
    };
    let mut start = 0;
    while let Some(offset) = haystack[start..].iter().position(|&byte| byte == first) {
        let at = start + offset;
        if haystack[at..].starts_with(needle) {
            return true;
        }
        start = at + 1;
    }
    false
}

/// 递归列出目录下的文件（大小与修改时间），至多 [`SCAN_ENTRY_LIMIT`] 项、深度 8；读不了的目录跳过。
fn list_files(dir: &Path, out: &mut BTreeMap<PathBuf, (u64, Option<SystemTime>)>) {
    fn walk(
        dir: &Path,
        depth: u32,
        seen: &mut usize,
        out: &mut BTreeMap<PathBuf, (u64, Option<SystemTime>)>,
    ) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            *seen += 1;
            if *seen > SCAN_ENTRY_LIMIT {
                return;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                if depth < 8 {
                    walk(&entry.path(), depth + 1, seen, out);
                }
            } else {
                out.insert(entry.path(), (meta.len(), meta.modified().ok()));
            }
        }
    }
    let mut seen = 0;
    walk(dir, 0, &mut seen, out);
}

/// 一批文件的扫描结果。
struct Scan {
    /// 含标记的文件。
    hits: Vec<PathBuf>,
    /// 读过的文件数。
    read: usize,
    /// 超过本次扫描的上限（[`scan_for`] 的 `limit`）没读的文件数。
    skipped: usize,
}

/// 扫描一批文件里有没有 `marker`。分块读，内存与文件大小无关；`limit` 给出时不读比它大的文件（计入 `skipped`），
/// `None` 表示全部读完。打不开或读不了的文件（被占用、没有权限）跳过。
fn scan_for(
    files: impl IntoIterator<Item = impl AsRef<Path>>,
    marker: &[u8],
    limit: Option<u64>,
) -> Scan {
    use std::io::Read as _;
    let mut scan = Scan {
        hits: Vec::new(),
        read: 0,
        skipped: 0,
    };
    let overlap = marker.len().saturating_sub(1);
    for path in files {
        let path = path.as_ref();
        let Ok(file) = std::fs::File::open(path) else {
            continue;
        };
        let Ok(meta) = file.metadata() else {
            continue;
        };
        if limit.is_some_and(|limit| meta.len() > limit) {
            scan.skipped += 1;
            continue;
        }
        // 逐块读；块间保留 `overlap` 字节，跨块的标记也找得到。读到标记就可以停。
        let mut reader = std::io::BufReader::with_capacity(SCAN_CHUNK, file);
        let mut tail: Vec<u8> = Vec::new();
        let mut hit = false;
        loop {
            let mut chunk = std::mem::take(&mut tail);
            let start = chunk.len();
            chunk.resize(start + SCAN_CHUNK, 0);
            let mut filled = start;
            loop {
                match reader.read(&mut chunk[filled..]) {
                    Ok(0) => break,
                    Ok(read) => filled += read,
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
                if filled == chunk.len() {
                    break;
                }
            }
            if filled == start {
                break;
            }
            chunk.truncate(filled);
            if contains(&chunk, marker) {
                hit = true;
                break;
            }
            let keep = overlap.min(chunk.len());
            chunk.drain(..chunk.len() - keep);
            tail = chunk;
            if filled < start + SCAN_CHUNK {
                break;
            }
        }
        scan.read += 1;
        if hit {
            scan.hits.push(path.to_path_buf());
        }
    }
    scan
}

/// 系统的崩溃报告与转储位置（规范第 16.1、16.5 节）。
fn crash_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if cfg!(windows) {
        if let Some(program_data) = std::env::var_os("ProgramData") {
            let wer = PathBuf::from(program_data).join(r"Microsoft\Windows\WER");
            for name in ["Temp", "ReportQueue", "ReportArchive"] {
                dirs.push(wer.join(name));
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = PathBuf::from(local);
            dirs.push(local.join("CrashDumps"));
            dirs.push(local.join(r"Microsoft\Windows\WER"));
        }
    } else {
        dirs.push(PathBuf::from("/var/crash"));
        dirs.push(PathBuf::from("/var/lib/apport/coredump"));
    }
    dirs
}

/// 一次带真实沙箱的消费运行（正常的 `test_echo` 与崩溃的 `test_panic`、`test_access_violation`）之后：数据目录、密钥目录、
/// 程序与运行时目录全文扫描，系统临时目录只扫运行期间新出现的项，崩溃报告与转储的位置只比较运行前后新增的文件；
/// 都找不到输入里的明文标记（SEC-006）。
///
/// 局限：两个崩溃种类在读输入之前就崩溃，worker 内存里没有标记；它们证明的是“崩溃不留报告与转储文件”，标记在转储里的
/// 情形要有“先取数再崩溃”的测试种类（`clairmap-worker` 不在本轨道的范围内，见报告）。
#[test]
fn sec_006_a_confined_parse_run_leaves_no_plaintext_marker_on_disk() {
    // REQ: SEC-006
    if !cfg!(any(windows, target_os = "linux")) {
        return;
    }
    let exe = need_worker!();
    within(Duration::from_secs(300), move || {
        let started = Instant::now();
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let marker = format!("SEC006-SANDBOX-MARKER-{nonce:x}-{}", std::process::id());
        let mut text = Vec::new();
        for line in 0..64 {
            text.extend_from_slice(format!("line {line} {marker} confidential\n").as_bytes());
        }

        // 检测手段的正对照：明文写进文件就能找到。
        let control = tempfile::tempdir().expect("对照目录");
        std::fs::write(control.path().join("plain.txt"), &text).expect("写对照");
        let mut found = BTreeMap::new();
        list_files(control.path(), &mut found);
        assert_eq!(
            scan_for(found.keys(), marker.as_bytes(), None).hits.len(),
            1,
            "扫描找得到明文"
        );
        // 分块读：标记正好跨过块边界（从 SCAN_CHUNK - 3 起）也找得到；没有标记的大文件不误报。
        let straddle = tempfile::tempdir().expect("跨块目录");
        let mut straddling = vec![0_u8; SCAN_CHUNK - 3];
        straddling.extend_from_slice(marker.as_bytes());
        straddling.extend(std::iter::repeat_n(0_u8, SCAN_CHUNK));
        let straddle_path = straddle.path().join("straddle.bin");
        std::fs::write(&straddle_path, &straddling).expect("写跨块");
        assert_eq!(
            scan_for([&straddle_path], marker.as_bytes(), None)
                .hits
                .len(),
            1,
            "标记跨块边界也找得到"
        );
        let clean_path = straddle.path().join("clean.bin");
        std::fs::write(&clean_path, vec![0_u8; 3 * SCAN_CHUNK]).expect("写对照");
        let clean = scan_for([&clean_path], marker.as_bytes(), None);
        assert!(clean.hits.is_empty() && clean.skipped == 0 && clean.read == 1);
        assert_eq!(
            scan_for([&clean_path], marker.as_bytes(), Some(1024)).skipped,
            1,
            "给了上限：超过的只计数"
        );

        let bench = Bench::new(&exe, true, 2, 30);
        let session = &bench.project.session;
        let input = store(&vault_of(session), &ids_of(session), &text);
        let subjects = ["test_echo", "test_panic", "test_access_violation"];
        enqueue(session, &subjects);
        let temp = std::env::temp_dir();
        let temp_before: std::collections::BTreeSet<PathBuf> = std::fs::read_dir(&temp)
            .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default();
        let mut crash_before = BTreeMap::new();
        for dir in crash_dirs() {
            list_files(&dir, &mut crash_before);
        }

        let outcome = parse_run(&bench, options(true), &bench.config, &input, None).expect("运行");
        let rows = states(session);
        assert_eq!(rows["test_echo"].0, "done", "{rows:?}");
        for crashed in ["test_panic", "test_access_violation"] {
            assert_eq!(rows[crashed].0, "failed", "{rows:?}");
            assert_eq!(rows[crashed].2.as_deref(), Some("crashed"), "{rows:?}");
        }
        assert_eq!(outcome.counts.done, 1);
        // WER 与转储是异步写的：等一会儿再比较。
        thread::sleep(Duration::from_secs(3));

        // 产品自己的位置：全文扫描。
        let mut own = BTreeMap::new();
        let project_root = bench.data_dir.parent().expect("项目临时目录").to_path_buf();
        for dir in [
            project_root.as_path(),
            bench.install.dir.path(),
            bench.install.keys.path(),
        ] {
            list_files(dir, &mut own);
        }
        assert!(
            own.len() > 3,
            "至少扫到库、密钥、对象与 worker：{}",
            own.len()
        );
        // 产品自己的位置不设上限：带调试信息的 worker 可执行文件也整个读到。
        let own = scan_for(own.keys(), marker.as_bytes(), None);
        assert!(own.hits.is_empty(), "产品位置里有明文标记：{:?}", own.hits);
        assert_eq!(own.skipped, 0, "产品位置的文件都读了");

        // 系统临时目录：只看运行期间新出现的项。
        let mut fresh = BTreeMap::new();
        if let Ok(entries) = std::fs::read_dir(&temp) {
            for entry in entries.flatten() {
                let path = entry.path();
                if temp_before.contains(&path) || path == control.path() {
                    continue;
                }
                if path.is_dir() {
                    list_files(&path, &mut fresh);
                } else if let Ok(meta) = entry.metadata() {
                    fresh.insert(path, (meta.len(), meta.modified().ok()));
                }
            }
        }
        let fresh = scan_for(fresh.keys(), marker.as_bytes(), Some(SCAN_FILE_LIMIT));
        assert!(
            fresh.hits.is_empty(),
            "临时目录里有明文标记：{:?}",
            fresh.hits
        );

        // 崩溃报告与转储：只看新增或改动的文件。
        let mut crash_after = BTreeMap::new();
        for dir in crash_dirs() {
            list_files(&dir, &mut crash_after);
        }
        let new_files: Vec<PathBuf> = crash_after
            .iter()
            .filter(|(path, facts)| crash_before.get(*path) != Some(*facts))
            .map(|(path, _)| path.clone())
            .take(500)
            .collect();
        let crash = scan_for(&new_files, marker.as_bytes(), Some(SCAN_FILE_LIMIT));
        assert!(
            crash.hits.is_empty(),
            "崩溃报告或转储里有明文标记：{:?}",
            crash.hits
        );
        eprintln!(
            "SEC-006：产品位置读 {} 个；临时目录新项读 {} 个（过大未读 {}）；崩溃位置新增 {} 个、读 {} 个（过大未读 {}）；耗时 {:?}",
            own.read,
            fresh.read,
            fresh.skipped,
            new_files.len(),
            crash.read,
            crash.skipped,
            started.elapsed()
        );
    });
}

// ----------------------------------------------------------------------
// 第 16.5 节：核心内存（待处理输出预算）
// ----------------------------------------------------------------------

/// 并发跑 `tasks` 个 `test_big_output`（每个的输出上限 `max_output`），交完任务后先不取结果，等预算的占用稳定下来再逐个取走。
/// 期间另开一个线程每毫秒读一次 broker 的记账（`OutputBudget::used`）。返回（峰值，全部任务的输出字节合计）。
///
/// 量的是 broker 自己的记账（文本长度加结构体大小的估算，规范第 6.2 节），不是进程常驻内存：平台层没有取进程内存占用的函数。
fn budget_peak(exe: &Path, tasks: u32, max_output: u64, wall: Duration) -> (u64, u64) {
    let bench = Bench::new(exe, false, tasks, 600);
    let session = &bench.project.session;
    let vault = vault_of(session);
    let ids = ids_of(session);
    let input = store(&vault, &ids, TEXT);
    thread::scope(|scope| {
        let mut broker = Broker::with_options(scope, options(false));
        broker.prepare(&bench.run_context()).expect("prepare");
        let shared = broker.shared.clone().expect("已准备");
        let stop = Arc::new(AtomicBool::new(false));
        let peak = Arc::new(AtomicU64::new(0));
        let monitor = {
            let (shared, stop, peak) = (Arc::clone(&shared), Arc::clone(&stop), Arc::clone(&peak));
            thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    peak.fetch_max(shared.budget.used(), Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(1));
                }
            })
        };
        for _ in 0..tasks {
            let mut job = dispatch(&vault, &ids, &input, "test_big_output", wall);
            job.limits.max_output = max_output;
            job.limits.output_stop = max_output / 10 * 9;
            job.limits.max_blocks = 5_000_000;
            // 预启动的同种类 worker 还没进入空闲时交还（`Busy`）：等它就绪再交，不取结果。
            let waited = Instant::now();
            while let Err(Busy(back)) = broker.submit(job) {
                assert!(waited.elapsed() < Duration::from_secs(60), "等不到空位");
                job = *back;
                thread::sleep(Duration::from_millis(20));
                broker.pump_events();
            }
        }
        // 先不取结果：等记账在 1 秒内不再变化（各会话都做完或都在等预算）。
        let mut last = u64::MAX;
        let mut steady = Instant::now();
        let waited = Instant::now();
        while steady.elapsed() < Duration::from_secs(1) && waited.elapsed() < wall {
            let now = shared.budget.used();
            if now != last {
                last = now;
                steady = Instant::now();
            }
            thread::sleep(Duration::from_millis(20));
        }
        let mut output = 0;
        for _ in 0..tasks {
            let done = broker.next().expect("结果");
            assert_eq!(
                done.outcome.result,
                AttemptResult::Done,
                "{:?}",
                done.outcome
            );
            output += done.outcome.output_bytes;
        }
        assert!(broker.next().is_none());
        assert_eq!(shared.budget.used(), 0, "取走之后全部释放");
        stop.store(true, Ordering::SeqCst);
        monitor.join().expect("监视线程");
        broker.shutdown();
        (peak.load(Ordering::SeqCst), output)
    })
}

/// 核心内存（规范第 6.2、8.8 节）：只含大量块的合法大输出，核心的待处理输出不超过“总预算加一个任务的输出上限”，取走即释放。
/// 现成种类里最接近“大量空引用”的是 `test_big_output`（约 1 KiB 一块的合成块，直到内容层停止线）；没有专发空引用的种类，
/// 空引用不占核心内存的断言在 `validate_tests.rs` 的 `sbx_005_many_empty_references_do_not_grow_core_memory`。
#[test]
fn sbx_005_real_workers_keep_pending_output_within_the_budget() {
    // REQ: SBX-005
    let exe = need_worker!();
    within(Duration::from_secs(120), move || {
        let started = Instant::now();
        let max_output = 8 * MIB;
        let (peak, output) = budget_peak(&exe, 2, max_output, Duration::from_secs(60));
        assert!(peak > 0, "记过账");
        assert!(peak <= OUTPUT_BUDGET + max_output, "{peak}");
        assert!(
            output >= 2 * (max_output / 10 * 8),
            "两个任务都写到停止线附近：{output}"
        );
        eprintln!(
            "峰值 {} MiB，输出合计 {} MiB；耗时 {:?}",
            peak / MIB,
            output / MIB,
            started.elapsed()
        );
    });
}

/// 512 MiB 预算的真实负载：三个任务各约 230 MiB（输出上限 256 MiB 的 90%），合计超过总预算；后到的会话等预算（不读管道），
/// 结果取走后放行。峰值不超过 512 MiB 加一个任务的输出上限，且确实顶到了预算附近。
///
/// 本机（调试构建）约 1 分钟：时间花在 worker 合成与核心校验约 700 MiB 的输出上，测试进程的内存峰值随之到 1 GiB 以上。
/// 所以不进日常的测试：名字带 `matrix_`，由 `cargo xtask sandbox-matrix` 的 core 组（带 `--include-ignored`）跑；
/// 它不改机器设置，手工跑：`cargo test -p clairmap-core --lib -- matrix_sbx_005 --ignored`。
#[test]
#[ignore = "约 1 分钟、内存峰值 1 GiB 以上：由 cargo xtask sandbox-matrix 的 core 组跑"]
fn matrix_sbx_005_real_workers_under_the_full_512_mib_budget() {
    // REQ: SBX-005
    let exe = need_worker!();
    within(Duration::from_secs(600), move || {
        let started = Instant::now();
        let max_output = 256 * MIB;
        let (peak, output) = budget_peak(&exe, 3, max_output, Duration::from_secs(300));
        assert!(output > OUTPUT_BUDGET, "合计超过总预算：{output}");
        assert!(peak <= OUTPUT_BUDGET + max_output, "{peak}");
        assert!(peak >= OUTPUT_BUDGET / 2, "顶到预算附近：{peak}");
        eprintln!(
            "峰值 {} MiB，输出合计 {} MiB；耗时 {:?}",
            peak / MIB,
            output / MIB,
            started.elapsed()
        );
    });
}
