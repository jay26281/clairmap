//! 等级判定的测试（规范第 5.2 节的规则、第 5.4 节的情形、第 5.8 节的实测环境，加上输入空间的穷举与不变量）。

use std::collections::BTreeSet;

use clairmap_contracts::config::SandboxLevel::{self, L0, L1, L2, L3};
use clairmap_contracts::worker::{
    Hello, Missing, NetBasis, NetCheck, SelfApplied, WORKER_PROTOCOL_VERSION, WorkerKind,
};
use clairmap_platform::sandbox::Observed::{self, Absent, Unreadable, Value};
use clairmap_platform::sandbox::{
    AeDebug, Capability, CapabilityProbe, CorePattern, HardeningCheck, LinuxProbe, LinuxReadback,
    MachineDumpConfig, Mitigation, MitigationForm, Platform, Readback, WindowsProbe,
    WindowsReadback,
};

use super::{Cells, FTier, LevelInput, LevelOutcome, REQUIRED, classify, judge};

const WORKER_EXE: &str = "clairmap-worker.exe";
const PLATFORMS: [Platform; 4] = [
    Platform::Windows,
    Platform::Linux,
    Platform::MacOs,
    Platform::Other,
];
const TIERS: [FTier; 4] = [
    FTier::Strict,
    FTier::Wide,
    FTier::LockOnly,
    FTier::NoBoundary,
];
const MIN_LEVELS: [SandboxLevel; 4] = [L0, L1, L2, L3];

// ======================================================================
// 构造输入
// ======================================================================

/// 一组自有的输入数据；[`Scenario::judge`] 借用它们构造 [`LevelInput`]。
#[derive(Debug, Clone)]
struct Scenario {
    platform: Platform,
    probe: CapabilityProbe,
    dumps: MachineDumpConfig,
    wer: Observed<Vec<(String, bool)>>,
    readback: Option<Readback>,
    hello: Option<Hello>,
    launch_missing: Vec<Capability>,
    net_check_failed: bool,
    mitigations_off: Vec<Mitigation>,
    kind_lockable: bool,
    min_level: SandboxLevel,
}

impl Scenario {
    /// Windows 的预计等级：静态探测与机器级设置都齐全（19045 的形状）。
    fn windows() -> Self {
        Self {
            platform: Platform::Windows,
            probe: CapabilityProbe {
                platform: Platform::Windows,
                windows: Some(WindowsProbe {
                    lowbox_api: Value(true),
                    lpac: Value(true),
                    derive_capability_api: Value(true),
                    mitigation_form: Value(MitigationForm::Double),
                    admin_enabled: Value(false),
                }),
                linux: None,
            },
            dumps: MachineDumpConfig {
                local_dumps_global: Value(false),
                local_dumps_per_exe: vec![(WORKER_EXE.to_string(), Value(false))],
                aedebug_64: Value(AeDebug::default()),
                aedebug_32: Value(AeDebug::default()),
                wer_policy_present: Value(false),
            },
            wer: Value(vec![(WORKER_EXE.to_string(), true)]),
            readback: None,
            hello: None,
            launch_missing: Vec::new(),
            net_check_failed: false,
            mitigations_off: Vec::new(),
            kind_lockable: true,
            min_level: L1,
        }
    }

    /// Windows 的实际等级：外部读回全部一致，网络自检是驱动拒绝。
    fn windows_actual() -> Self {
        Self {
            readback: Some(Readback {
                windows: Some(windows_readback()),
                linux: None,
            }),
            hello: Some(hello(NetCheck::AfdEndpointDenied, Vec::new(), 0)),
            ..Self::windows()
        }
    }

    /// Linux 的预计等级：探测齐全，Landlock 为给定的 ABI（0 即没有）。
    fn linux(abi: u8) -> Self {
        Self {
            platform: Platform::Linux,
            probe: CapabilityProbe {
                platform: Platform::Linux,
                windows: None,
                linux: Some(LinuxProbe {
                    seccomp: Value(true),
                    seccomp_tsync: Value(true),
                    seccomp_kill_process: Value(true),
                    landlock_abi: Value(abi),
                    landlock_all_threads: Value(abi >= 8),
                    landlock_net: Value(abi >= 4),
                    landlock_scope: Value(abi >= 6),
                    data_rlimit_covers_mmap: Value(true),
                    close_range: Value(true),
                    pidfd: Value(true),
                    status_no_new_privs_field: Value(true),
                    status_seccomp_filters_field: Value(true),
                    core_nondumpable: Value(true),
                    suid_dumpable: Value(2),
                    core_pattern: Value(CorePattern::Pipe),
                    cgroup_memory: Value(true),
                    ping_group_range: Value((1, 0)),
                    io_uring_disabled: Value(0),
                    tcp_fastopen: Value(1),
                    mptcp_enabled: Value(false),
                }),
            },
            dumps: MachineDumpConfig {
                local_dumps_global: Absent,
                local_dumps_per_exe: vec![("clairmap-worker".to_string(), Absent)],
                aedebug_64: Absent,
                aedebug_32: Absent,
                wer_policy_present: Absent,
            },
            wer: Absent,
            readback: None,
            hello: None,
            launch_missing: Vec::new(),
            net_check_failed: false,
            mitigations_off: Vec::new(),
            kind_lockable: true,
            min_level: L1,
        }
    }

    /// Linux 的实际等级：读回一致，`hello` 按 ABI 报告 Landlock。
    fn linux_actual(abi: u8) -> Self {
        Self {
            readback: Some(Readback {
                windows: None,
                linux: Some(linux_readback()),
            }),
            hello: Some(linux_hello(abi)),
            ..Self::linux(abi)
        }
    }

    fn windows_probe(&mut self) -> &mut WindowsProbe {
        self.probe.windows.as_mut().expect("Windows 探测")
    }

    fn linux_probe(&mut self) -> &mut LinuxProbe {
        self.probe.linux.as_mut().expect("Linux 探测")
    }

    fn windows_readback(&mut self) -> &mut WindowsReadback {
        self.readback
            .as_mut()
            .and_then(|readback| readback.windows.as_mut())
            .expect("Windows 读回")
    }

    fn linux_readback(&mut self) -> &mut LinuxReadback {
        self.readback
            .as_mut()
            .and_then(|readback| readback.linux.as_mut())
            .expect("Linux 读回")
    }

    fn judge(&self) -> LevelOutcome {
        let wer = match &self.wer {
            Value(list) => Value(list.as_slice()),
            Absent => Absent,
            Unreadable => Unreadable,
        };
        let outcome = judge(&LevelInput {
            platform: self.platform,
            probe: &self.probe,
            machine_dump: &self.dumps,
            wer_exclusions: wer,
            readback: self.readback.as_ref(),
            hello: self.hello.as_ref(),
            launch_missing: &self.launch_missing,
            net_check_failed: self.net_check_failed,
            mitigations_off: &self.mitigations_off,
            kind_lockable: self.kind_lockable,
            min_level: self.min_level,
        });
        assert_invariants(self.platform, self.min_level, &outcome);
        outcome
    }
}

fn applied() -> HardeningCheck {
    HardeningCheck {
        applied: true,
        observed: Value(true),
    }
}

fn not_applied() -> HardeningCheck {
    HardeningCheck {
        applied: false,
        observed: Value(false),
    }
}

fn windows_readback() -> WindowsReadback {
    WindowsReadback {
        app_container: Value(true),
        container_sid_matches: Value(true),
        capabilities_exact: Value(true),
        lpac: Value(true),
        restricted_sids_exact: Value(true),
        admin_deny_only: Absent,
        privileges_minimal: Absent,
        in_job: Value(true),
        job_kill_on_close: Value(true),
        job_breakaway_allowed: Value(false),
        job_active_process_limit: Value(1),
        job_ui_restrictions: Value(0xFF),
        job_process_memory_limit: Value(512 << 20),
        job_process_time_limit_100ns: Value(14_400 * 10_000_000),
        child_process_blocked: Value(true),
        mitigations: Mitigation::ALL
            .iter()
            .map(|mitigation| (*mitigation, applied()))
            .collect(),
        proc_dacl: applied(),
        job_die: applied(),
        error_mode: applied(),
    }
}

fn set_mitigation(readback: &mut WindowsReadback, mitigation: Mitigation, check: HardeningCheck) {
    for (entry, value) in &mut readback.mitigations {
        if *entry == mitigation {
            *value = check;
        }
    }
}

fn linux_readback() -> LinuxReadback {
    LinuxReadback {
        seccomp_mode: Value(2),
        no_new_privs: Value(true),
        seccomp_filters: Value(3),
        ppid: Value(std::process::id()),
        status_owner_uid: Value(0),
    }
}

fn hello(net_check: NetCheck, self_applied: Vec<SelfApplied>, landlock_abi: u8) -> Hello {
    Hello {
        protocol: WORKER_PROTOCOL_VERSION,
        worker_kind: WorkerKind::Selfcheck,
        worker_version: "0.1.0".into(),
        locked: true,
        self_applied,
        landlock_abi,
        net_check,
    }
}

/// Linux worker 的 `hello`：按 ABI 报告 Landlock 与两个只记录的项（规范第 4.6 节第 4、8 步）。
fn linux_hello(abi: u8) -> Hello {
    let mut applied = Vec::new();
    if abi > 0 {
        applied.push(SelfApplied::Landlock);
    }
    if abi >= 4 {
        applied.push(SelfApplied::LandlockNet);
    }
    if abi >= 6 {
        applied.push(SelfApplied::LandlockScope);
    }
    applied.extend([SelfApplied::Seccomp, SelfApplied::NoDump]);
    hello(NetCheck::SocketDenied, applied, abi)
}

// ======================================================================
// 断言
// ======================================================================

/// 每次判定都要满足的不变量。
#[track_caller]
fn assert_invariants(platform: Platform, min_level: SandboxLevel, outcome: &LevelOutcome) {
    assert!(
        outcome.missing.windows(2).all(|pair| pair[0] < pair[1]),
        "缺失项有序、去重：{outcome:?}"
    );
    if outcome.missing.iter().any(|item| item.is_required()) {
        assert_eq!(outcome.level, L0, "必备能力缺失必为 L0：{outcome:?}");
    }
    if outcome.missing.contains(&Missing::FNone) {
        assert_eq!(outcome.level, L0, "F 无必为 L0：{outcome:?}");
    }
    let max = match platform {
        Platform::Windows => Some(L3),
        Platform::Linux => Some(L2),
        Platform::MacOs | Platform::Other => None,
    };
    assert_eq!(
        outcome.degraded,
        max.is_none_or(|max| outcome.level < max),
        "{outcome:?}"
    );
    assert!(max.is_none_or(|max| outcome.level <= max), "{outcome:?}");
    assert_eq!(outcome.below_minimum, outcome.level < min_level);
    let assessment = outcome.assessment();
    assert_eq!(
        (assessment.level, assessment.missing),
        (outcome.level, outcome.missing.clone())
    );
}

#[track_caller]
fn assert_level(outcome: &LevelOutcome, level: SandboxLevel, missing: &[Missing]) {
    assert_eq!(outcome.level, level, "{outcome:?}");
    assert_eq!(outcome.missing, missing, "{outcome:?}");
}

fn cells(platform: Platform, f: FTier, hardening: &[Missing], kind_lockable: bool) -> Cells {
    Cells {
        platform,
        required: [true; 8],
        f,
        hardening_missing: hardening.iter().copied().collect(),
        kind_lockable,
    }
}

// ======================================================================
// 第 5.2 节的规则（classify），每条至少一个正例一个反例
// ======================================================================

#[test]
fn sbx_003_rule1_any_required_capability_false_is_l0() {
    for platform in PLATFORMS {
        for (index, capability) in REQUIRED.iter().enumerate() {
            let mut row = cells(platform, FTier::Strict, &[], true);
            row.required[index] = false;
            assert_eq!(classify(&row), (L0, vec![*capability]), "{platform:?}");
        }
    }
    // 反例：必备齐全、F 严格时不是 L0。
    assert_eq!(
        classify(&cells(Platform::Linux, FTier::Strict, &[], true)).0,
        L2
    );
    assert_eq!(
        classify(&cells(Platform::Windows, FTier::Strict, &[], true)).0,
        L3
    );
}

#[test]
fn sbx_003_rule2_f_none_is_l0() {
    for platform in PLATFORMS {
        assert_eq!(
            classify(&cells(platform, FTier::NoBoundary, &[], true)),
            (L0, vec![Missing::FNone])
        );
    }
    assert_ne!(
        classify(&cells(Platform::Linux, FTier::Strict, &[], true)).0,
        L0
    );
}

#[test]
fn sbx_003_rule3_lock_only_is_l1_only_on_linux_for_lockable_kinds() {
    assert_eq!(
        classify(&cells(Platform::Linux, FTier::LockOnly, &[], true)),
        (L1, vec![Missing::FLockOnly])
    );
    // 反例：不可锁死的种类；Windows、macOS 不提供 L1（不可能的组合）。
    assert_eq!(
        classify(&cells(Platform::Linux, FTier::LockOnly, &[], false)).0,
        L0
    );
    for platform in [Platform::Windows, Platform::MacOs, Platform::Other] {
        assert_eq!(
            classify(&cells(platform, FTier::LockOnly, &[], true)),
            (L0, vec![Missing::FLockOnly])
        );
    }
}

#[test]
fn sbx_003_rule4_f_wide_is_l2_only_where_the_platform_can_have_it() {
    assert_eq!(
        classify(&cells(Platform::MacOs, FTier::Wide, &[], true)),
        (L2, vec![Missing::FReadWide])
    );
    // 反例：Windows 的 F 宽是普通 AppContainer，不计等级；Linux 没有这一档。
    for platform in [Platform::Windows, Platform::Linux, Platform::Other] {
        assert_eq!(
            classify(&cells(platform, FTier::Wide, &[], true)),
            (L0, vec![Missing::FReadWide])
        );
    }
}

#[test]
fn sbx_003_rule5_f_strict_is_l2_on_linux_and_l3_minus_hardening_elsewhere() {
    let rows: [(Platform, &[Missing], SandboxLevel); 9] = [
        (Platform::Linux, &[], L2),
        (Platform::Linux, &[Missing::Win32k], L2),
        (Platform::Linux, &[Missing::Pidfd, Missing::LandlockNet], L2),
        (Platform::Windows, &[], L3),
        (Platform::Windows, &[Missing::Win32k], L2),
        (Platform::Windows, &[Missing::ErrorMode], L2),
        // 只记录的项不影响等级。
        (Platform::Windows, &[Missing::Cgroup, Missing::Pidfd], L3),
        (Platform::MacOs, &[], L3),
        (Platform::Other, &[], L0),
    ];
    for (platform, hardening, level) in rows {
        let (got, missing) = classify(&cells(platform, FTier::Strict, hardening, true));
        assert_eq!(got, level, "{platform:?} {hardening:?}");
        assert_eq!(missing, hardening, "{platform:?}");
    }
}

#[test]
fn sbx_003_missing_lists_every_item_in_declaration_order() {
    let mut row = cells(
        Platform::Windows,
        FTier::Wide,
        // 必备与 F 的代号混进加固项集合时被忽略。
        &[
            Missing::Cgroup,
            Missing::ErrorMode,
            Missing::Win32k,
            Missing::W,
            Missing::FNone,
        ],
        true,
    );
    row.required[4] = false; // D
    row.required[1] = false; // N
    assert_eq!(
        classify(&row),
        (
            L0,
            vec![
                Missing::N,
                Missing::D,
                Missing::FReadWide,
                Missing::Win32k,
                Missing::ErrorMode,
                Missing::Cgroup
            ]
        )
    );
}

#[test]
fn sbx_003_exhaustive_rule_table_invariants() {
    let hardening_sets: [&[Missing]; 4] = [
        &[],
        &[Missing::Win32k],
        &[Missing::Cgroup],
        &[Missing::Win32k, Missing::Cgroup],
    ];
    let level = |row: &Cells| classify(row).0;
    let mut rows = 0_u32;
    for platform in PLATFORMS {
        for bits in 0_u16..256 {
            for f in TIERS {
                for hardening in hardening_sets {
                    for kind_lockable in [false, true] {
                        rows += 1;
                        let mut row = cells(platform, f, hardening, kind_lockable);
                        for (index, held) in row.required.iter_mut().enumerate() {
                            *held = bits & (1 << index) != 0;
                        }
                        let (got, missing) = classify(&row);

                        // 缺失项与输入一致。
                        let mut expected = BTreeSet::new();
                        for (index, item) in REQUIRED.iter().enumerate() {
                            if !row.required[index] {
                                expected.insert(*item);
                            }
                        }
                        expected.extend(f.missing());
                        expected.extend(hardening.iter().copied());
                        assert_eq!(missing, expected.into_iter().collect::<Vec<_>>());

                        if bits != 0xFF || f == FTier::NoBoundary {
                            assert_eq!(got, L0, "{row:?}");
                        }
                        match platform {
                            Platform::Windows | Platform::MacOs => assert_ne!(got, L1),
                            Platform::Linux => assert_ne!(got, L3),
                            Platform::Other => assert_eq!(got, L0),
                        }

                        // 单调：任一能力由假改真，等级不降。
                        for index in 0..REQUIRED.len() {
                            if !row.required[index] {
                                let mut better = row.clone();
                                better.required[index] = true;
                                assert!(level(&better) >= got, "{row:?} → {better:?}");
                            }
                        }
                        if !kind_lockable {
                            let mut better = row.clone();
                            better.kind_lockable = true;
                            assert!(level(&better) >= got, "{row:?}");
                        }
                        if !hardening.is_empty() {
                            let mut better = row.clone();
                            better.hardening_missing.clear();
                            assert!(level(&better) >= got, "{row:?}");
                        }
                        // F 的两条链：无 ≤ 仅锁死 ≤ 严格，无 ≤ 宽 ≤ 严格。
                        for (lower, upper) in [
                            (FTier::NoBoundary, FTier::LockOnly),
                            (FTier::LockOnly, FTier::Strict),
                            (FTier::NoBoundary, FTier::Wide),
                            (FTier::Wide, FTier::Strict),
                        ] {
                            if f == lower {
                                let mut better = row.clone();
                                better.f = upper;
                                assert!(level(&better) >= got, "{row:?} → {upper:?}");
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(rows, 4 * 256 * 4 * 4 * 2);
}

// ======================================================================
// 第 5.4 节的情形（judge）
// ======================================================================

#[test]
fn sbx_002_windows_with_lpac_exclusion_and_all_hardening_is_l3() {
    let expected = Scenario::windows().judge();
    assert_level(&expected, L3, &[]);
    assert!(!expected.degraded && !expected.below_minimum && expected.readback_consistent);
    assert_eq!(expected.net_basis, None);

    let actual = Scenario::windows_actual().judge();
    assert_level(&actual, L3, &[]);
    assert!(!actual.degraded && !actual.below_minimum && actual.readback_consistent);
    assert_eq!(actual.net_basis, Some(NetBasis::Driver));
}

#[test]
fn sbx_002_windows_mitigation_off_by_kind_or_failed_hardening_is_l2_with_notice() {
    // 预计等级：按种类关闭禁用 win32k。
    let mut scenario = Scenario::windows();
    scenario.mitigations_off = vec![Mitigation::Win32k];
    let outcome = scenario.judge();
    assert_level(&outcome, L2, &[Missing::Win32k]);
    assert!(outcome.degraded && !outcome.below_minimum);

    // 实际等级：读回里该项未施加（applied 为假），照常运行。
    let mut scenario = Scenario::windows_actual();
    scenario.mitigations_off = vec![Mitigation::Win32k];
    set_mitigation(
        scenario.windows_readback(),
        Mitigation::Win32k,
        not_applied(),
    );
    let outcome = scenario.judge();
    assert_level(&outcome, L2, &[Missing::Win32k]);
    assert!(outcome.degraded && !outcome.below_minimum && outcome.readback_consistent);

    // 核心施加某个加固项失败（不是读回不一致）。
    for item in [Missing::ProcDacl, Missing::JobDie, Missing::ErrorMode] {
        let mut scenario = Scenario::windows_actual();
        let readback = scenario.windows_readback();
        let check = match item {
            Missing::ProcDacl => &mut readback.proc_dacl,
            Missing::JobDie => &mut readback.job_die,
            _ => &mut readback.error_mode,
        };
        *check = not_applied();
        let outcome = scenario.judge();
        assert_level(&outcome, L2, &[item]);
        assert!(outcome.readback_consistent);
    }

    // 创建进程遇到错误 87、24、50 时退掉全部缓解属性重试（轨道 W）：被去掉的项记未施加，L3 → L2；
    // CPU 不支持的 CET 读回为 Absent，不算缺失。
    let mut scenario = Scenario::windows_actual();
    for (mitigation, check) in &mut scenario.windows_readback().mitigations {
        *check = if *mitigation == Mitigation::Cet {
            HardeningCheck {
                applied: false,
                observed: Absent,
            }
        } else {
            not_applied()
        };
    }
    let outcome = scenario.judge();
    let expected: Vec<Missing> = Mitigation::ALL
        .iter()
        .filter(|mitigation| **mitigation != Mitigation::Cet)
        .map(|mitigation| super::mitigation_missing(*mitigation))
        .collect();
    assert_level(&outcome, L2, &expected);
    assert!(outcome.readback_consistent);
}

#[test]
fn sbx_002_cet_unsupported_is_not_missing() {
    // CPU 不支持：applied 跟随种类声明为真，读回 Absent（轨道 W 的约定）——不算缺失、不降级。
    for applied in [true, false] {
        let mut scenario = Scenario::windows_actual();
        set_mitigation(
            scenario.windows_readback(),
            Mitigation::Cet,
            HardeningCheck {
                applied,
                observed: Absent,
            },
        );
        let outcome = scenario.judge();
        assert_level(&outcome, L3, &[]);
        assert!(outcome.readback_consistent);
    }
    // 预计等级：单值形式的系统不支持 CET，按种类关闭也不算缺失；双值形式时算。
    let mut scenario = Scenario::windows();
    scenario.mitigations_off = vec![Mitigation::Cet];
    scenario.windows_probe().mitigation_form = Value(MitigationForm::Single);
    assert_level(&scenario.judge(), L3, &[]);
    scenario.windows_probe().mitigation_form = Value(MitigationForm::Double);
    assert_level(&scenario.judge(), L2, &[Missing::Cet]);
}

#[test]
fn sbx_002_windows_without_lpac_is_l0_n_and_runs_only_at_minimum_l0() {
    for lpac in [Value(false), Unreadable, Absent] {
        let mut scenario = Scenario::windows();
        scenario.windows_probe().lpac = lpac;
        let outcome = scenario.judge();
        assert_level(&outcome, L0, &[Missing::N, Missing::FReadWide]);
        assert!(outcome.below_minimum, "缺省最低等级 L1 下拒绝");
        scenario.min_level = L0;
        assert!(!scenario.judge().below_minimum);
    }
    // 第 5.7 节：探测不到 LPAC、网络自检仍通过（过滤平台拒绝）时，`n` 按读回记缺失，最低等级 L0 可以运行。
    let mut scenario = Scenario::windows_actual();
    scenario.windows_probe().lpac = Value(false);
    scenario.windows_readback().lpac = Value(false);
    scenario.hello = Some(hello(NetCheck::AfdConnectDenied, Vec::new(), 0));
    scenario.min_level = L0;
    let outcome = scenario.judge();
    assert_level(&outcome, L0, &[Missing::N, Missing::FReadWide]);
    assert!(outcome.readback_consistent && !outcome.below_minimum);
    assert_eq!(outcome.net_basis, Some(NetBasis::Filter));
}

#[test]
fn sbx_002_missing_wer_exclusion_is_l0_d_unless_re_registered() {
    let cases: [Observed<Vec<(String, bool)>>; 5] = [
        Value(vec![(WORKER_EXE.to_string(), false)]),
        Value(vec![
            (WORKER_EXE.to_string(), true),
            ("clairmap-worker-py.exe".to_string(), false),
        ]),
        Value(Vec::new()),
        Unreadable,
        // 非 Windows 才有的取值，在 Windows 上按拿不到。
        Absent,
    ];
    for wer in cases {
        let mut scenario = Scenario::windows();
        scenario.wer = wer;
        let outcome = scenario.judge();
        assert_level(&outcome, L0, &[Missing::D]);
        assert!(outcome.below_minimum);
        scenario.min_level = L0;
        assert!(!scenario.judge().below_minimum, "最低等级 L0 才运行");
    }
    // 补登记之后再读回存在：照常。
    assert_level(&Scenario::windows().judge(), L3, &[]);
}

#[test]
fn sbx_002_machine_local_dumps_or_auto_debugger_is_l0_d() {
    let edits: [fn(&mut MachineDumpConfig); 7] = [
        |dumps| dumps.local_dumps_global = Value(true),
        |dumps| dumps.local_dumps_per_exe[0].1 = Value(true),
        |dumps| dumps.local_dumps_per_exe.clear(),
        |dumps| dumps.local_dumps_global = Unreadable,
        |dumps| {
            dumps.aedebug_64 = Value(AeDebug {
                debugger_set: true,
                auto: true,
            })
        },
        |dumps| {
            dumps.aedebug_32 = Value(AeDebug {
                debugger_set: true,
                auto: true,
            })
        },
        |dumps| dumps.aedebug_32 = Unreadable,
    ];
    for edit in edits {
        let mut scenario = Scenario::windows_actual();
        edit(&mut scenario.dumps);
        let outcome = scenario.judge();
        assert_level(&outcome, L0, &[Missing::D]);
        assert!(outcome.below_minimum && outcome.readback_consistent);
    }
    // 只登记了调试器、Auto 不为 1：只报告；WER 组策略：只报告。
    let mut scenario = Scenario::windows_actual();
    scenario.dumps.aedebug_64 = Value(AeDebug {
        debugger_set: true,
        auto: false,
    });
    scenario.dumps.aedebug_32 = Value(AeDebug {
        debugger_set: false,
        auto: true,
    });
    scenario.dumps.wer_policy_present = Value(true);
    assert_level(&scenario.judge(), L3, &[]);
}

#[test]
fn sbx_003_linux_with_landlock_is_l2_without_notice() {
    for scenario in [Scenario::linux(6), Scenario::linux_actual(6)] {
        let outcome = scenario.judge();
        assert_level(&outcome, L2, &[]);
        assert!(!outcome.degraded && !outcome.below_minimum && outcome.readback_consistent);
    }
    assert_eq!(
        Scenario::linux_actual(6).judge().net_basis,
        Some(NetBasis::Seccomp)
    );
}

#[test]
fn sbx_003_linux_fallbacks_do_not_change_the_level() {
    // 没有“终止进程”动作（用陷入）、没有 close_range（循环关闭）、数据段限额不管 mmap（用地址空间限额）。
    for actual in [false, true] {
        let mut scenario = if actual {
            Scenario::linux_actual(8)
        } else {
            Scenario::linux(8)
        };
        let probe = scenario.linux_probe();
        probe.seccomp_kill_process = Value(false);
        probe.close_range = Value(false);
        probe.data_rlimit_covers_mmap = Value(false);
        probe.suid_dumpable = Value(0);
        probe.core_pattern = Value(CorePattern::File);
        let outcome = scenario.judge();
        assert_level(&outcome, L2, &[]);
        assert!(!outcome.degraded);
    }
}

#[test]
fn sbx_003_cgroup_or_pidfd_unavailable_is_only_recorded() {
    let mut scenario = Scenario::linux_actual(8);
    scenario.linux_probe().pidfd = Value(false);
    assert_level(&scenario.judge(), L2, &[Missing::Pidfd]);
    scenario.linux_probe().cgroup_memory = Unreadable;
    let outcome = scenario.judge();
    assert_level(&outcome, L2, &[Missing::Cgroup, Missing::Pidfd]);
    assert!(!outcome.degraded && outcome.readback_consistent);
}

#[test]
fn sbx_003_linux_without_landlock_lockable_kind_is_l1_with_notice() {
    let missing = [
        Missing::FLockOnly,
        Missing::LandlockNet,
        Missing::LandlockScope,
    ];
    for scenario in [Scenario::linux(0), Scenario::linux_actual(0)] {
        let outcome = scenario.judge();
        assert_level(&outcome, L1, &missing);
        assert!(outcome.degraded && !outcome.below_minimum && outcome.readback_consistent);
    }
}

#[test]
fn sbx_004_minimum_l2_refuses_the_l1_environment() {
    for mut scenario in [Scenario::linux(0), Scenario::linux_actual(0)] {
        scenario.min_level = L2;
        let outcome = scenario.judge();
        assert_eq!(outcome.level, L1);
        assert!(outcome.below_minimum);
    }
    // 反例：有 Landlock 的 L2 在最低等级 L2 下照常；L3 要求下 Linux 一律拒绝。
    let mut scenario = Scenario::linux_actual(6);
    scenario.min_level = L2;
    assert!(!scenario.judge().below_minimum);
    scenario.min_level = L3;
    assert!(scenario.judge().below_minimum);
}

#[test]
fn sbx_004_minimum_level_only_decides_refusal_not_the_level() {
    for min_level in MIN_LEVELS {
        for mut scenario in [
            Scenario::windows_actual(),
            Scenario::linux_actual(6),
            Scenario::linux(0),
        ] {
            let baseline = scenario.judge();
            scenario.min_level = min_level;
            let outcome = scenario.judge();
            assert_eq!(
                (&outcome.level, &outcome.missing, outcome.degraded),
                (&baseline.level, &baseline.missing, baseline.degraded)
            );
            assert_eq!(outcome.below_minimum, outcome.level < min_level);
        }
    }
}

#[test]
fn sbx_003_linux_without_landlock_non_lockable_kind_is_l0_f_none() {
    for mut scenario in [Scenario::linux(0), Scenario::linux_actual(0)] {
        scenario.kind_lockable = false;
        let outcome = scenario.judge();
        assert_level(
            &outcome,
            L0,
            &[Missing::FNone, Missing::LandlockNet, Missing::LandlockScope],
        );
        assert!(outcome.below_minimum);
        scenario.min_level = L0;
        assert!(!scenario.judge().below_minimum, "最低等级 L0 才运行");
    }
    // 反例：有 Landlock 时种类可不可锁死无关。
    let mut scenario = Scenario::linux_actual(6);
    scenario.kind_lockable = false;
    assert_level(&scenario.judge(), L2, &[]);
}

#[test]
fn sbx_003_other_required_capabilities_missing_are_l0() {
    let seccomp_based = [
        Missing::W,
        Missing::N,
        Missing::P,
        Missing::K,
        Missing::D,
        Missing::S,
        Missing::FNone,
    ];
    // seccomp 或线程同步不可用。
    for edit in [
        (|probe: &mut LinuxProbe| probe.seccomp = Value(false)) as fn(&mut LinuxProbe),
        |probe| probe.seccomp_tsync = Unreadable,
    ] {
        let mut scenario = Scenario::linux(6);
        edit(scenario.linux_probe());
        assert_level(&scenario.judge(), L0, &seccomp_based);
    }
    // 核心不能设为不可转储：H。
    let mut scenario = Scenario::linux_actual(6);
    scenario.linux_probe().core_nondumpable = Value(false);
    assert_level(&scenario.judge(), L0, &[Missing::H]);
    // 外部读回看不到不可转储：D，且读回不一致。
    let mut scenario = Scenario::linux_actual(6);
    scenario.linux_readback().status_owner_uid = Value(1000);
    let outcome = scenario.judge();
    assert_level(&outcome, L0, &[Missing::D]);
    assert!(!outcome.readback_consistent);
    // 建不了 lowbox 令牌：探测取不到接口，或启动报 W、N、S（规范第 4.1 节，F 记为无）。
    let lowbox = [Missing::W, Missing::N, Missing::S, Missing::FNone];
    let mut scenario = Scenario::windows();
    scenario.windows_probe().lowbox_api = Value(false);
    assert_level(&scenario.judge(), L0, &lowbox);
    let mut scenario = Scenario::windows();
    scenario.launch_missing = vec![Capability::W, Capability::N, Capability::S];
    let outcome = scenario.judge();
    assert_level(&outcome, L0, &lowbox);
    assert!(outcome.below_minimum);
    // Linux 在 exec 之前某一步失败：对应能力。
    let mut scenario = Scenario::linux(6);
    scenario.launch_missing = vec![Capability::K];
    assert_level(&scenario.judge(), L0, &[Missing::K]);
}

#[test]
fn sbx_002_network_self_check_basis_is_recorded_without_changing_the_level() {
    for (check, basis) in [
        (NetCheck::AfdEndpointDenied, NetBasis::Driver),
        (NetCheck::AfdConnectDenied, NetBasis::Filter),
    ] {
        let mut scenario = Scenario::windows_actual();
        scenario.hello = Some(hello(check, Vec::new(), 0));
        let outcome = scenario.judge();
        assert_level(&outcome, L3, &[]);
        assert_eq!(outcome.net_basis, Some(basis));
    }
}

#[test]
fn sbx_003_failed_network_self_check_is_l0_n_on_every_platform() {
    for mut scenario in [Scenario::windows(), Scenario::linux(6)] {
        scenario.net_check_failed = true;
        let outcome = scenario.judge();
        assert_level(&outcome, L0, &[Missing::N]);
        assert_eq!(outcome.net_basis, None);
        // 最低等级 L0 时 below_minimum 为假：拒绝由调用方按 NetCheckFailed 做，不看最低等级（规范第 5.7 节）。
        scenario.min_level = L0;
        assert!(!scenario.judge().below_minimum);
    }
    // 有读回却没有 hello（自检不过的 worker 不发 hello）：`n` 缺失；Linux 证明不了已锁死，F 无，Landlock 也没有自报。
    let mut scenario = Scenario::linux_actual(6);
    scenario.hello = None;
    scenario.net_check_failed = true;
    assert_level(
        &scenario.judge(),
        L0,
        &[
            Missing::N,
            Missing::FNone,
            Missing::LandlockNet,
            Missing::LandlockScope,
        ],
    );
    let mut scenario = Scenario::windows_actual();
    scenario.hello = None;
    assert_level(&scenario.judge(), L0, &[Missing::N]);
}

#[test]
fn sbx_003_readback_mismatch_is_flagged_regardless_of_min_level() {
    let lowbox = vec![Missing::W, Missing::N, Missing::S, Missing::FNone];
    let mut cases: Vec<(Scenario, SandboxLevel, Vec<Missing>)> = Vec::new();

    let mut scenario = Scenario::windows_actual();
    scenario.windows_readback().lpac = Value(false);
    cases.push((scenario, L0, vec![Missing::N, Missing::FReadWide]));

    let mut scenario = Scenario::windows_actual();
    scenario.windows_readback().app_container = Unreadable;
    cases.push((scenario, L0, lowbox.clone()));

    let mut scenario = Scenario::windows_actual();
    scenario.windows_readback().capabilities_exact = Value(false);
    cases.push((scenario, L0, lowbox.clone()));

    // 核心以提升的管理员运行，读回却没有管理员组仅拒绝。
    let mut scenario = Scenario::windows_actual();
    scenario.windows_probe().admin_enabled = Value(true);
    cases.push((scenario, L0, lowbox.clone()));

    let mut scenario = Scenario::windows_actual();
    scenario.windows_readback().in_job = Value(false);
    cases.push((scenario, L0, vec![Missing::K]));

    let mut scenario = Scenario::windows_actual();
    scenario.windows_readback().job_active_process_limit = Value(2);
    cases.push((scenario, L0, vec![Missing::P]));

    // 子进程策略读到“未禁止”，或读不到。
    let mut scenario = Scenario::windows_actual();
    scenario.windows_readback().child_process_blocked = Value(false);
    cases.push((scenario, L0, vec![Missing::P]));

    let mut scenario = Scenario::windows_actual();
    scenario.windows_readback().child_process_blocked = Unreadable;
    cases.push((scenario, L0, vec![Missing::P]));

    // 系统没有子进程策略的查询（Server 2016），但作业的活动进程数上限也不对：P 仍然缺失。
    let mut scenario = Scenario::windows_actual();
    scenario.windows_readback().child_process_blocked = Absent;
    scenario.windows_readback().job_active_process_limit = Value(2);
    cases.push((scenario, L0, vec![Missing::P]));

    let mut scenario = Scenario::windows_actual();
    scenario.windows_readback().child_process_blocked = Absent;
    scenario.windows_readback().job_active_process_limit = Unreadable;
    cases.push((scenario, L0, vec![Missing::P]));

    let mut scenario = Scenario::windows_actual();
    scenario.windows_readback().job_ui_restrictions = Value(0x7F);
    cases.push((scenario, L0, vec![Missing::S]));

    let mut scenario = Scenario::windows_actual();
    scenario.windows_readback().job_process_memory_limit = Unreadable;
    cases.push((scenario, L0, vec![Missing::R]));

    // 加固项：施加了却读回未生效、读不到，或读回里没有这一条。
    for observed in [Value(false), Unreadable] {
        let mut scenario = Scenario::windows_actual();
        set_mitigation(
            scenario.windows_readback(),
            Mitigation::DynamicCode,
            HardeningCheck {
                applied: true,
                observed,
            },
        );
        cases.push((scenario, L2, vec![Missing::DynamicCode]));
    }
    let mut scenario = Scenario::windows_actual();
    scenario
        .windows_readback()
        .mitigations
        .retain(|(mitigation, _)| *mitigation != Mitigation::Aslr);
    cases.push((scenario, L2, vec![Missing::Aslr]));

    let seccomp_based = vec![
        Missing::W,
        Missing::N,
        Missing::P,
        Missing::K,
        Missing::D,
        Missing::S,
        Missing::FNone,
    ];
    let mut scenario = Scenario::linux_actual(6);
    scenario.linux_readback().seccomp_mode = Value(0);
    cases.push((scenario, L0, seccomp_based.clone()));

    let mut scenario = Scenario::linux_actual(6);
    scenario.linux_readback().seccomp_filters = Value(2);
    cases.push((scenario, L0, seccomp_based.clone()));

    // 探测说字段存在，读回却没有。
    let mut scenario = Scenario::linux_actual(6);
    scenario.linux_readback().seccomp_filters = Absent;
    cases.push((scenario, L0, seccomp_based));

    let mut scenario = Scenario::linux_actual(6);
    scenario.linux_readback().no_new_privs = Value(false);
    cases.push((scenario, L0, vec![Missing::P]));

    let mut scenario = Scenario::linux_actual(6);
    scenario.linux_readback().ppid = Value(std::process::id().wrapping_add(1));
    cases.push((scenario, L0, vec![Missing::K]));

    for (scenario, level, missing) in cases {
        for min_level in MIN_LEVELS {
            let mut scenario = scenario.clone();
            scenario.min_level = min_level;
            let outcome = scenario.judge();
            assert_level(&outcome, level, &missing);
            assert!(!outcome.readback_consistent, "{outcome:?}");
        }
    }

    // 反例：提升的管理员且读回一致；没有提升时两项为 Absent。
    let mut scenario = Scenario::windows_actual();
    scenario.windows_probe().admin_enabled = Value(true);
    scenario.windows_readback().admin_deny_only = Value(true);
    scenario.windows_readback().privileges_minimal = Value(true);
    let outcome = scenario.judge();
    assert_level(&outcome, L3, &[]);
    assert!(outcome.readback_consistent);
}

#[test]
fn sbx_003_readback_without_a_sandbox_part_is_l0() {
    let all_required = REQUIRED.to_vec();

    // 两部分都是 None：测试用的不施加沙箱的启动函数。判 L0，不算读回不一致。
    let mut scenario = Scenario::windows_actual();
    scenario.readback = Some(Readback::default());
    let outcome = scenario.judge();
    let mut expected = all_required.clone();
    expected.push(Missing::FNone);
    expected.extend(super::WINDOWS_HARDENING);
    assert_level(&outcome, L0, &expected);
    assert!(outcome.readback_consistent);

    let mut scenario = Scenario::linux_actual(6);
    scenario.readback = Some(Readback::default());
    let outcome = scenario.judge();
    let mut expected = all_required.clone();
    expected.extend([Missing::FNone]);
    assert_eq!(outcome.level, L0);
    assert!(outcome.missing.starts_with(&expected), "{outcome:?}");
    assert!(outcome.readback_consistent);

    // 只有别的平台的那一部分：不可能的组合，读回不一致。
    let mut scenario = Scenario::windows_actual();
    scenario.readback = Some(Readback {
        windows: None,
        linux: Some(linux_readback()),
    });
    let outcome = scenario.judge();
    assert_eq!(outcome.level, L0);
    assert!(!outcome.readback_consistent);
}

#[test]
fn sbx_003_hello_must_be_locked_and_match_the_platform() {
    let mut scenario = Scenario::linux_actual(6);
    scenario.hello.as_mut().expect("hello").locked = false;
    let outcome = scenario.judge();
    assert_level(
        &outcome,
        L0,
        &[
            Missing::N,
            Missing::FNone,
            Missing::LandlockNet,
            Missing::LandlockScope,
        ],
    );
    assert_eq!(outcome.net_basis, None);

    let mut scenario = Scenario::windows_actual();
    scenario.hello = Some(hello(NetCheck::SocketDenied, Vec::new(), 0));
    let outcome = scenario.judge();
    assert_level(&outcome, L0, &[Missing::N]);
    assert_eq!(outcome.net_basis, None);

    let mut scenario = Scenario::linux_actual(6);
    scenario.hello.as_mut().expect("hello").net_check = NetCheck::AfdConnectDenied;
    assert_level(&scenario.judge(), L0, &[Missing::N]);

    // hello 没有报告 Landlock（worker 进入 L1）：按 hello 算，不看探测的 ABI。
    let mut scenario = Scenario::linux_actual(6);
    scenario.hello = Some(linux_hello(0));
    assert_level(
        &scenario.judge(),
        L1,
        &[
            Missing::FLockOnly,
            Missing::LandlockNet,
            Missing::LandlockScope,
        ],
    );
}

#[test]
fn sbx_003_probe_of_another_platform_is_unreadable() {
    let mut scenario = Scenario::windows();
    scenario.probe = Scenario::linux(6).probe;
    let outcome = scenario.judge();
    assert_eq!(outcome.level, L0);
    assert!(outcome.missing.contains(&Missing::W) && outcome.missing.contains(&Missing::N));

    let mut scenario = Scenario::linux(6);
    scenario.probe.linux = None;
    assert_eq!(scenario.judge().level, L0);
}

#[test]
fn sbx_003_macos_and_other_platforms_are_l0_in_m1() {
    for platform in [Platform::MacOs, Platform::Other] {
        let mut scenario = Scenario::linux(6);
        scenario.platform = platform;
        scenario.probe = CapabilityProbe {
            platform,
            windows: None,
            linux: None,
        };
        let mut expected = REQUIRED.to_vec();
        expected.push(Missing::FNone);
        let outcome = scenario.judge();
        assert_level(&outcome, L0, &expected);
        assert!(outcome.degraded && outcome.readback_consistent);
        scenario.min_level = L0;
        assert!(!scenario.judge().below_minimum);
    }
}

// ======================================================================
// 第 5.8 节的实测等级
// ======================================================================

#[test]
fn sbx_002_measured_windows_levels_match_the_table() {
    // Windows 10 22H2（19045）：CPU 不支持 CET（读回 Absent，applied 跟随种类声明），网络驱动拒绝。
    let mut win10 = Scenario::windows_actual();
    set_mitigation(
        win10.windows_readback(),
        Mitigation::Cet,
        HardeningCheck {
            applied: true,
            observed: Absent,
        },
    );
    let outcome = win10.judge();
    assert_level(&outcome, L3, &[]);
    assert_eq!(outcome.net_basis, Some(NetBasis::Driver));
    assert!(!outcome.below_minimum);

    // Windows 11 26H2：双值，含 CET。
    let outcome = Scenario::windows_actual().judge();
    assert_level(&outcome, L3, &[]);
    assert_eq!(outcome.net_basis, Some(NetBasis::Driver));

    // Windows Server 2016（14393）：单值形式（CET 不支持）、手工推导 capability SID、提升的内置管理员、网络依赖过滤平台。
    let mut server = Scenario::windows_actual();
    {
        let probe = server.windows_probe();
        probe.mitigation_form = Value(MitigationForm::Single);
        probe.derive_capability_api = Value(false);
        probe.admin_enabled = Value(true);
    }
    {
        let readback = server.windows_readback();
        readback.admin_deny_only = Value(true);
        readback.privileges_minimal = Value(true);
        set_mitigation(
            readback,
            Mitigation::Cet,
            HardeningCheck {
                applied: false,
                observed: Absent,
            },
        );
    }
    server.hello = Some(hello(NetCheck::AfdConnectDenied, Vec::new(), 0));
    let outcome = server.judge();
    assert_level(&outcome, L3, &[]);
    assert_eq!(outcome.net_basis, Some(NetBasis::Filter));
    assert!(outcome.readback_consistent && !outcome.below_minimum);
    // 预计等级同样按探测。
    let mut expected = Scenario::windows();
    expected.windows_probe().mitigation_form = Value(MitigationForm::Single);
    assert_level(&expected.judge(), L3, &[]);
    // “预计 L3 或 L2”：某项缓解策略在这台机器上施加不了时 L2，照常运行。
    set_mitigation(
        server.windows_readback(),
        Mitigation::ExtensionPoint,
        not_applied(),
    );
    let outcome = server.judge();
    assert_level(&outcome, L2, &[Missing::ExtensionPoint]);
    assert!(!outcome.below_minimum);
}

#[test]
fn sbx_003_measured_linux_levels_match_the_table() {
    // Ubuntu 24.04（6.8）：ABI 4，没有作用域与“作用于全部线程”。
    // Ubuntu 26.04（7.0）：ABI 8。Debian 13.8（6.12）：ABI 6。
    for (abi, missing) in [
        (4, vec![Missing::LandlockScope]),
        (8, Vec::new()),
        (6, Vec::new()),
    ] {
        for scenario in [Scenario::linux(abi), Scenario::linux_actual(abi)] {
            let outcome = scenario.judge();
            assert_level(&outcome, L2, &missing);
            assert!(!outcome.degraded && !outcome.below_minimum && outcome.readback_consistent);
        }
    }

    // CentOS 7.9（3.10）：没有 Landlock；有 seccomp 与线程同步；没有“终止进程”、close_range、pidfd；
    // 数据段限额只管 brk；`/proc/<pid>/status` 没有 NoNewPrivs 与 Seccomp_filters 字段。
    let mut centos = Scenario::linux_actual(0);
    {
        let probe = centos.linux_probe();
        probe.seccomp_kill_process = Value(false);
        probe.data_rlimit_covers_mmap = Value(false);
        probe.close_range = Value(false);
        probe.pidfd = Value(false);
        probe.status_no_new_privs_field = Value(false);
        probe.status_seccomp_filters_field = Value(false);
        probe.io_uring_disabled = Absent;
    }
    {
        let readback = centos.linux_readback();
        readback.no_new_privs = Absent;
        readback.seccomp_filters = Absent;
    }
    let outcome = centos.judge();
    assert_level(
        &outcome,
        L1,
        &[
            Missing::FLockOnly,
            Missing::Pidfd,
            Missing::LandlockNet,
            Missing::LandlockScope,
        ],
    );
    assert!(outcome.degraded && !outcome.below_minimum && outcome.readback_consistent);
    assert_eq!(outcome.net_basis, Some(NetBasis::Seccomp));
}

// ======================================================================
// 穷举：布尔与小枚举的笛卡儿积
// ======================================================================

/// Windows 的穷举维度。前 11 位是“能力”（置 1 为更好），其后三位是模式维度。
const WIN_CAPABILITY_BITS: u32 = 11;
const WIN_BITS: u32 = 14;

fn windows_case(bits: u32) -> Scenario {
    let bit = |index: u32| bits & (1 << index) != 0;
    let (lowbox, lpac, wer, no_local_dumps, no_auto_debugger, launch_ok, net_ok) =
        (bit(0), bit(1), bit(2), bit(3), bit(4), bit(5), bit(6));
    let (mitigations_on, rb_lpac, rb_proc_dacl, rb_ui_all) = (bit(7), bit(8), bit(9), bit(10));
    let (actual, filter, cet_absent) = (bit(11), bit(12), bit(13));

    let mut scenario = Scenario::windows();
    scenario.min_level = MIN_LEVELS[(bits % 4) as usize];
    let probe = scenario.windows_probe();
    probe.lowbox_api = Value(lowbox);
    probe.lpac = Value(lpac);
    scenario.wer = Value(vec![(WORKER_EXE.to_string(), wer)]);
    scenario.dumps.local_dumps_global = Value(!no_local_dumps);
    scenario.dumps.aedebug_64 = Value(AeDebug {
        debugger_set: !no_auto_debugger,
        auto: !no_auto_debugger,
    });
    if !launch_ok {
        scenario.launch_missing = vec![Capability::W, Capability::N, Capability::S];
    }
    scenario.net_check_failed = !net_ok;
    if !mitigations_on {
        scenario.mitigations_off = vec![Mitigation::Win32k];
    }
    if actual {
        let mut readback = windows_readback();
        readback.lpac = Value(rb_lpac);
        readback.proc_dacl = HardeningCheck {
            applied: rb_proc_dacl,
            observed: Value(rb_proc_dacl),
        };
        readback.job_ui_restrictions = Value(if rb_ui_all { 0xFF } else { 0x7F });
        set_mitigation(
            &mut readback,
            Mitigation::Win32k,
            HardeningCheck {
                applied: mitigations_on,
                observed: Value(mitigations_on),
            },
        );
        if cet_absent {
            set_mitigation(
                &mut readback,
                Mitigation::Cet,
                HardeningCheck {
                    applied: true,
                    observed: Absent,
                },
            );
        }
        scenario.readback = Some(Readback {
            windows: Some(readback),
            linux: None,
        });
        if net_ok {
            let check = if filter {
                NetCheck::AfdConnectDenied
            } else {
                NetCheck::AfdEndpointDenied
            };
            scenario.hello = Some(hello(check, Vec::new(), 0));
        }
    }
    scenario
}

/// Windows 穷举的独立判据：直接按规范写出每个输出。
fn windows_oracle(bits: u32) -> (SandboxLevel, Vec<Missing>, bool, Option<NetBasis>) {
    let bit = |index: u32| bits & (1 << index) != 0;
    let actual = bit(11);
    let token = bit(0) && bit(5);
    let lpac = bit(1) && (!actual || bit(8));
    let held = [
        token,                         // W
        token && lpac && bit(6),       // N
        true,                          // P
        true,                          // K
        bit(2) && bit(3) && bit(4),    // D
        true,                          // H
        token && (!actual || bit(10)), // S
        true,                          // R
    ];
    let f = if !token {
        FTier::NoBoundary
    } else if !lpac {
        FTier::Wide
    } else {
        FTier::Strict
    };
    let mut missing = BTreeSet::new();
    for (index, item) in REQUIRED.iter().enumerate() {
        if !held[index] {
            missing.insert(*item);
        }
    }
    missing.extend(f.missing());
    if !bit(7) {
        missing.insert(Missing::Win32k);
    }
    if actual && !bit(9) {
        missing.insert(Missing::ProcDacl);
    }
    let hardening = !bit(7) || (actual && !bit(9));
    let level = if held.contains(&false) || f != FTier::Strict {
        L0
    } else if hardening {
        L2
    } else {
        L3
    };
    let inconsistent = actual && ((token && bit(1) && !bit(8)) || (bit(5) && !bit(10)));
    let net_basis = (actual && bit(6)).then(|| {
        if bit(12) {
            NetBasis::Filter
        } else {
            NetBasis::Driver
        }
    });
    (
        level,
        missing.into_iter().collect(),
        !inconsistent,
        net_basis,
    )
}

#[test]
fn sbx_002_exhaustive_windows_inputs() {
    for bits in 0..(1_u32 << WIN_BITS) {
        let outcome = windows_case(bits).judge();
        let (level, missing, consistent, net_basis) = windows_oracle(bits);
        assert_eq!(outcome.level, level, "bits {bits:#016b}: {outcome:?}");
        assert_eq!(outcome.missing, missing, "bits {bits:#016b}");
        assert_eq!(outcome.readback_consistent, consistent, "bits {bits:#016b}");
        assert_eq!(outcome.net_basis, net_basis, "bits {bits:#016b}");
        for index in 0..WIN_CAPABILITY_BITS {
            if bits & (1 << index) == 0 {
                let better = windows_case(bits | (1 << index)).judge();
                assert!(
                    better.level >= outcome.level,
                    "bits {bits:#016b} 置第 {index} 位后等级下降"
                );
            }
        }
    }
}

/// Linux 的穷举维度。前 11 位是“能力”，其后两位是模式维度。
const LINUX_CAPABILITY_BITS: u32 = 11;
const LINUX_BITS: u32 = 13;

fn linux_case(bits: u32) -> Scenario {
    let bit = |index: u32| bits & (1 << index) != 0;
    let abi = if bit(3) { 6 } else { 0 };
    let (actual, old_kernel) = (bit(11), bit(12));
    let mut scenario = Scenario::linux(abi);
    scenario.min_level = MIN_LEVELS[(bits % 4) as usize];
    let probe = scenario.linux_probe();
    probe.seccomp = Value(bit(0));
    probe.seccomp_tsync = Value(bit(1));
    probe.core_nondumpable = Value(bit(2));
    probe.pidfd = Value(bit(5));
    probe.cgroup_memory = Value(bit(6));
    probe.status_no_new_privs_field = Value(!old_kernel);
    probe.status_seccomp_filters_field = Value(!old_kernel);
    scenario.kind_lockable = bit(4);
    scenario.net_check_failed = !bit(7);
    if actual {
        let pid = std::process::id();
        scenario.readback = Some(Readback {
            windows: None,
            linux: Some(LinuxReadback {
                seccomp_mode: Value(if bit(8) { 2 } else { 0 }),
                no_new_privs: if old_kernel { Absent } else { Value(true) },
                seccomp_filters: if old_kernel { Absent } else { Value(3) },
                ppid: Value(if bit(10) { pid } else { pid.wrapping_add(1) }),
                status_owner_uid: Value(if bit(9) { 0 } else { 1000 }),
            }),
        });
        if bit(7) {
            scenario.hello = Some(linux_hello(abi));
        }
    }
    scenario
}

fn linux_oracle(bits: u32) -> (SandboxLevel, Vec<Missing>, bool, Option<NetBasis>) {
    let bit = |index: u32| bits & (1 << index) != 0;
    let actual = bit(11);
    let seccomp = bit(0) && bit(1) && (!actual || bit(8));
    let held = [
        seccomp,                         // W
        seccomp && bit(7),               // N
        seccomp,                         // P
        seccomp && (!actual || bit(10)), // K
        seccomp && (!actual || bit(9)),  // D
        bit(2),                          // H
        seccomp,                         // S
        true,                            // R
    ];
    let locked = !actual || bit(7);
    let f = if !seccomp || !locked {
        FTier::NoBoundary
    } else if bit(3) {
        FTier::Strict
    } else if bit(4) {
        FTier::LockOnly
    } else {
        FTier::NoBoundary
    };
    let mut missing = BTreeSet::new();
    for (index, item) in REQUIRED.iter().enumerate() {
        if !held[index] {
            missing.insert(*item);
        }
    }
    missing.extend(f.missing());
    if !bit(5) {
        missing.insert(Missing::Pidfd);
    }
    if !bit(6) {
        missing.insert(Missing::Cgroup);
    }
    if !(bit(3) && locked) {
        missing.extend([Missing::LandlockNet, Missing::LandlockScope]);
    }
    let level = if held.contains(&false) {
        L0
    } else {
        match f {
            FTier::Strict => L2,
            FTier::LockOnly => L1,
            FTier::Wide | FTier::NoBoundary => L0,
        }
    };
    let inconsistent = actual && ((bit(0) && bit(1) && !bit(8)) || !bit(9) || !bit(10));
    let net_basis = (actual && bit(7)).then_some(NetBasis::Seccomp);
    (
        level,
        missing.into_iter().collect(),
        !inconsistent,
        net_basis,
    )
}

#[test]
fn sbx_003_exhaustive_linux_inputs() {
    for bits in 0..(1_u32 << LINUX_BITS) {
        let outcome = linux_case(bits).judge();
        let (level, missing, consistent, net_basis) = linux_oracle(bits);
        assert_eq!(outcome.level, level, "bits {bits:#015b}: {outcome:?}");
        assert_eq!(outcome.missing, missing, "bits {bits:#015b}");
        assert_eq!(outcome.readback_consistent, consistent, "bits {bits:#015b}");
        assert_eq!(outcome.net_basis, net_basis, "bits {bits:#015b}");
        for index in 0..LINUX_CAPABILITY_BITS {
            if bits & (1 << index) == 0 {
                let better = linux_case(bits | (1 << index)).judge();
                assert!(
                    better.level >= outcome.level,
                    "bits {bits:#015b} 置第 {index} 位后等级下降"
                );
            }
        }
    }
}
