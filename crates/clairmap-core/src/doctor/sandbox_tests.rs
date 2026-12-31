//! `doctor` 沙箱检查的测试（docs/specs/sandbox.md 第 15.2 节）：全部探测注入假的，结果与本机环境无关；不改动注册表与文件。

use std::cell::{Cell, RefCell};

use clairmap_contracts::system::DoctorReport;
use clairmap_platform::sandbox::{LinuxProbe, MitigationForm, WindowsProbe};

use super::*;
use crate::infra::sandbox::volumes::PlannedRoot;

const PROGRAM: &str = r"C:\app";
/// 运行时目录：程序目录下的 `runtime` 子目录。
const RUNTIME: &str = r"C:\app\runtime";
const DATA: &str = r"E:\clairmap-data";
const KEY: &str = r"E:\keys";

fn windows_probe_ok() -> CapabilityProbe {
    CapabilityProbe {
        platform: Platform::Windows,
        windows: Some(WindowsProbe {
            lowbox_api: Observed::Value(true),
            lpac: Observed::Value(true),
            derive_capability_api: Observed::Value(false),
            mitigation_form: Observed::Value(MitigationForm::Double),
            admin_enabled: Observed::Value(false),
        }),
        linux: None,
    }
}

fn linux_probe_ok() -> CapabilityProbe {
    CapabilityProbe {
        platform: Platform::Linux,
        windows: None,
        linux: Some(LinuxProbe {
            seccomp: Observed::Value(true),
            seccomp_tsync: Observed::Value(true),
            seccomp_kill_process: Observed::Value(true),
            landlock_abi: Observed::Value(6),
            landlock_all_threads: Observed::Value(false),
            landlock_net: Observed::Value(true),
            landlock_scope: Observed::Value(true),
            data_rlimit_covers_mmap: Observed::Value(true),
            close_range: Observed::Value(true),
            pidfd: Observed::Value(true),
            status_no_new_privs_field: Observed::Value(true),
            status_seccomp_filters_field: Observed::Value(true),
            core_nondumpable: Observed::Value(true),
            suid_dumpable: Observed::Value(2),
            core_pattern: Observed::Value(CorePattern::Pipe),
            cgroup_memory: Observed::Value(true),
            ping_group_range: Observed::Value((1, 0)),
            io_uring_disabled: Observed::Absent,
            tcp_fastopen: Observed::Value(1),
            mptcp_enabled: Observed::Value(true),
        }),
    }
}

fn clean_machine(windows: bool) -> MachineDumpConfig {
    let value = |v: bool| {
        if windows {
            Observed::Value(v)
        } else {
            Observed::Absent
        }
    };
    MachineDumpConfig {
        local_dumps_global: value(false),
        local_dumps_per_exe: crate::runtime::worker_exe_names()
            .into_iter()
            .map(|name| (name, value(false)))
            .collect(),
        aedebug_64: if windows {
            Observed::Value(AeDebug::default())
        } else {
            Observed::Absent
        },
        aedebug_32: if windows {
            Observed::Value(AeDebug::default())
        } else {
            Observed::Absent
        },
        wer_policy_present: value(false),
    }
}

fn outcome(
    level: SandboxLevel,
    missing: &[Missing],
    degraded: bool,
    below_minimum: bool,
    net_basis: NetBasis,
) -> LevelOutcome {
    LevelOutcome {
        level,
        missing: missing.to_vec(),
        degraded,
        below_minimum,
        net_basis: Some(net_basis),
        readback_consistent: true,
    }
}

fn trial_ok(level: LevelOutcome, roots: Vec<RootAccess>) -> Result<TrialOutcome, TrialError> {
    Ok(TrialOutcome {
        net_basis: level.net_basis.unwrap_or(NetBasis::Driver),
        level,
        roots,
    })
}

fn planned(root: &str, fs: &str, locations: &[(ProductLocation, &str)]) -> PlannedRoot {
    PlannedRoot {
        root: PathBuf::from(root),
        file_system: Some(fs.to_string()),
        persistent_acls: Some(fs == "NTFS"),
        locations: locations
            .iter()
            .map(|(location, path)| (*location, PathBuf::from(path)))
            .collect(),
    }
}

/// 产品位置在 C:（NTFS，程序与运行时）与 E:（FAT32，数据与密钥）上，另插着 F:（FAT32）与 D:（光盘）。
fn usb_plan() -> RootPlan {
    RootPlan {
        product: vec![
            planned(
                r"C:\",
                "NTFS",
                &[
                    (ProductLocation::Program, PROGRAM),
                    (ProductLocation::Runtime, RUNTIME),
                ],
            ),
            planned(
                r"E:\",
                "FAT32",
                &[(ProductLocation::Data, DATA), (ProductLocation::Key, KEY)],
            ),
        ],
        others: vec![planned(r"F:\", "FAT32", &[]), planned(r"D:\", "UDF", &[])],
        truncated: false,
    }
}

/// 一组可调的假探针。缺省是一台健康的 Windows：试启动成功、L3、没有挡不住的卷。
struct Fake {
    probe: CapabilityProbe,
    machine: MachineDumpConfig,
    wer: Result<Vec<(String, bool)>, ()>,
    install: Option<InstallDirs>,
    layout: WorkerLayout,
    acl: RuntimeDirStatus,
    whitelist: Option<WhitelistIssue>,
    plan: Result<RootPlan, ()>,
    first: Result<TrialOutcome, TrialError>,
    second: Result<Vec<RootAccess>, TrialError>,
    config: SandboxConfig,
    plan_calls: Cell<u32>,
    trial_lists: RefCell<Vec<Vec<PathBuf>>>,
}

impl Fake {
    fn windows() -> Self {
        let names = crate::runtime::worker_exe_names();
        Self {
            probe: windows_probe_ok(),
            machine: clean_machine(true),
            wer: Ok(names.into_iter().map(|name| (name, true)).collect()),
            install: Some(InstallDirs {
                program_dir: PathBuf::from(PROGRAM),
                runtime_dir: PathBuf::from(RUNTIME),
            }),
            layout: WorkerLayout {
                exe: true,
                runtime_dir: true,
            },
            acl: RuntimeDirStatus {
                capability_read: Observed::Value(true),
                restricted_read: Observed::Value(true),
                granted_on_ancestor: Observed::Value(false),
            },
            whitelist: None,
            plan: Ok(RootPlan {
                product: vec![planned(
                    r"C:\",
                    "NTFS",
                    &[
                        (ProductLocation::Program, PROGRAM),
                        (ProductLocation::Runtime, RUNTIME),
                        (ProductLocation::Data, DATA),
                        (ProductLocation::Key, KEY),
                    ],
                )],
                others: Vec::new(),
                truncated: false,
            }),
            first: trial_ok(
                outcome(SandboxLevel::L3, &[], false, false, NetBasis::Driver),
                vec![RootAccess::Denied],
            ),
            second: Err(TrialError::ProbeFailed),
            config: SandboxConfig::default(),
            plan_calls: Cell::new(0),
            trial_lists: RefCell::new(Vec::new()),
        }
    }

    fn linux() -> Self {
        Self {
            probe: linux_probe_ok(),
            machine: clean_machine(false),
            acl: RuntimeDirStatus {
                capability_read: Observed::Absent,
                restricted_read: Observed::Absent,
                granted_on_ancestor: Observed::Absent,
            },
            plan: Ok(usb_plan()),
            first: trial_ok(
                outcome(SandboxLevel::L2, &[], false, false, NetBasis::Seccomp),
                Vec::new(),
            ),
            ..Self::windows()
        }
    }

    fn run(&self) -> (Vec<DoctorFinding>, DoctorSandbox) {
        let probe = || self.probe.clone();
        let machine = |_: &[&str]| self.machine.clone();
        let wer = |_: &[&str]| {
            self.wer
                .clone()
                .map_err(|()| io::Error::other("模拟的读取失败"))
        };
        let install = || {
            self.install
                .clone()
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
        };
        let layout = |_: &Path| self.layout;
        let acl = |_: &Path| self.acl.clone();
        let whitelist = |_: &Path, _: &Path, _: &Path| self.whitelist.clone();
        let plan = |_: &ProductPaths<'_>| {
            self.plan_calls.set(self.plan_calls.get() + 1);
            self.plan
                .clone()
                .map_err(|()| io::Error::from(io::ErrorKind::NotFound))
        };
        let trial = |_: &ProductPaths<'_>, _: &SandboxConfig, roots: &[PathBuf]| {
            let mut lists = self.trial_lists.borrow_mut();
            lists.push(roots.to_vec());
            if lists.len() == 1 {
                self.first.clone()
            } else {
                let level = outcome(SandboxLevel::L3, &[], false, false, NetBasis::Driver);
                self.second.clone().and_then(|roots| trial_ok(level, roots))
            }
        };
        let probes = SandboxProbes {
            probe: &probe,
            machine_dump: &machine,
            wer_exclusions: &wer,
            install_dirs: &install,
            layout: &layout,
            runtime_acl: &acl,
            whitelist: &whitelist,
            plan_roots: &plan,
            trial: &trial,
        };
        check(
            &SandboxInput {
                data_dir: Path::new(DATA),
                key_dir: Path::new(KEY),
                config: &self.config,
                min_level_source: MinLevelSource::Default,
                config_unreadable: false,
            },
            &probes,
        )
    }
}

fn codes_of(findings: &[DoctorFinding]) -> Vec<&str> {
    findings
        .iter()
        .map(|finding| finding.code.as_str())
        .collect()
}

fn only<'a>(findings: &'a [DoctorFinding], code: &str) -> &'a DoctorFinding {
    let matching: Vec<&DoctorFinding> = findings.iter().filter(|f| f.code == code).collect();
    assert_eq!(matching.len(), 1, "{code}：{:?}", codes_of(findings));
    matching[0]
}

fn count(findings: &[DoctorFinding], code: &str) -> usize {
    findings.iter().filter(|f| f.code == code).count()
}

fn errors(findings: &[DoctorFinding]) -> usize {
    findings
        .iter()
        .filter(|f| f.level == FindingLevel::Error)
        .count()
}

/// 每条非提示的沙箱发现都带修复建议，说明里没有未替换的占位符。
fn assert_actionable(findings: &[DoctorFinding]) {
    for finding in findings {
        assert!(finding.code.starts_with("SANDBOX_"), "{}", finding.code);
        if finding.level != FindingLevel::Info {
            assert!(finding.fix.is_some(), "{} 没有修复建议", finding.code);
        }
        assert!(!finding.message.contains('{'), "{}", finding.message);
    }
}

/// 健康的 Windows：试启动成功，只有一条 `SANDBOX_LEVEL`（info，依据 trial），结构化字段齐全，`doctor` 不失败。
// REQ: SBX-004
#[test]
fn sbx_004_a_healthy_windows_machine_reports_only_the_trial_level() {
    let fake = Fake::windows();
    let (findings, report) = fake.run();
    assert_eq!(codes_of(&findings), [codes::SANDBOX_LEVEL], "{findings:?}");
    let level = &findings[0];
    assert_eq!(level.level, FindingLevel::Info);
    for part in [
        "沙箱等级 L3",
        "依据：试启动",
        "缺失项：无",
        "最低等级 L1（缺省值）",
        "驱动拒绝",
    ] {
        assert!(level.message.contains(part), "{part}：{}", level.message);
    }
    assert_eq!(report.basis, LevelBasis::Trial);
    assert_eq!(report.expected.level, SandboxLevel::L3, "{report:?}");
    assert_eq!(
        report.trial.as_ref().map(|trial| trial.level),
        Some(SandboxLevel::L3)
    );
    assert_eq!(report.min_level, SandboxLevel::L1);
    assert_eq!(report.min_level_source, MinLevelSource::Default);
    assert_eq!(report.net_basis, Some(NetBasis::Driver));
    assert_eq!(report.volumes.len(), 1);
    assert_eq!(report.volumes[0].access, RootAccess::Denied);
    assert_eq!(report.volumes[0].locations.len(), 4);
    assert!(report.unprotected_locations.is_empty() && !report.volume_list_truncated);
    let windows = report.windows.as_ref().expect("Windows 的探测项");
    assert!(windows.lpac && windows.lowbox_api && !windows.admin_group_enabled);
    assert_eq!(
        windows.capability_sid_route,
        Some(CapabilitySidRoute::Manual)
    );
    assert!(windows.wer_exclusions.iter().all(|state| state.registered));
    assert_eq!(windows.postmortem_debugger_64, DebuggerState::None);
    assert!(report.linux.is_none());
    // 第一次自检只带产品位置所在卷的根；其余的根为空，不起第二次。
    assert_eq!(*fake.trial_lists.borrow(), [vec![PathBuf::from(r"C:\")]]);
    assert_eq!(fake.plan_calls.get(), 1);
}

/// 试启动失败或做不了：只报预计等级（依据 static），说明里是 `TrialError` 的固定文字；`trial` 字段不出现。
/// 解析会因此被拒绝的情形（worker 起不来、读回不一致、第一次卷自检失败、没有沙箱实现）另报一条
/// `SANDBOX_REQUIRED_MISSING`（error，决定 34），说明文件解析不可用、其余功能照常。
// REQ: SBX-004
#[test]
fn sbx_004_a_failed_trial_falls_back_to_the_expected_level_and_reports_the_refusal() {
    for (error, text) in [
        (TrialError::Unsupported, "本平台或本构建不支持沙箱启动"),
        (TrialError::ReadbackMismatch, "外部读回与施加的措施不一致"),
        (
            TrialError::WorkerFailed {
                self_check_code: Some(3),
            },
            "自检退出码 3",
        ),
        (
            TrialError::WorkerFailed {
                self_check_code: None,
            },
            "worker 没有正常启动",
        ),
        (TrialError::ProbeFailed, "卷自检没有得到合格的答复"),
    ] {
        let fake = Fake {
            first: Err(error.clone()),
            ..Fake::windows()
        };
        let (findings, report) = fake.run();
        assert_eq!(report.basis, LevelBasis::Static);
        assert!(report.trial.is_none() && report.net_basis.is_none());
        assert!(report.volumes.is_empty(), "第一次自检没有做，不列卷");
        let level = only(&findings, codes::SANDBOX_LEVEL);
        assert!(
            level.message.contains("依据：静态探测") && level.message.contains(text),
            "{}",
            level.message
        );
        assert_eq!(fake.trial_lists.borrow().len(), 1, "第一次失败就不起第二次");
        let refused = only(&findings, codes::SANDBOX_REQUIRED_MISSING);
        assert_eq!(refused.level, FindingLevel::Error, "{error:?}");
        for part in [
            text,
            "SANDBOX_UNAVAILABLE",
            "文件解析不可用",
            "其他功能照常",
        ] {
            assert!(
                refused.message.contains(part),
                "{part}：{}",
                refused.message
            );
        }
        assert!(refused.path.is_none());
        assert_eq!(errors(&findings), 1, "{findings:?}");
        assert_eq!(count(&findings, codes::SANDBOX_WORKER_MISSING), 0);
        assert_actionable(&findings);
    }

    // 找不到 worker：只报 SANDBOX_WORKER_MISSING，不重复报 SANDBOX_REQUIRED_MISSING。
    let fake = Fake {
        first: Err(TrialError::WorkerMissing),
        ..Fake::windows()
    };
    let (findings, _) = fake.run();
    only(&findings, codes::SANDBOX_WORKER_MISSING);
    assert_eq!(count(&findings, codes::SANDBOX_REQUIRED_MISSING), 0);
    assert_eq!(errors(&findings), 1, "{findings:?}");
}

/// 第一次卷自检的结果项数不符、取不到产品位置所在的卷：解析会被拒绝，各报一条 `SANDBOX_REQUIRED_MISSING`（error）；
/// 第二次卷自检失败仍只是提醒（见 `sbx_001_a_failed_second_check_only_leaves_volumes_unchecked`）。
// REQ: SBX-001
#[test]
fn sbx_001_a_failed_first_volume_check_is_an_error() {
    let fake = Fake {
        plan: Ok(usb_plan()),
        first: trial_ok(
            outcome(SandboxLevel::L3, &[], false, false, NetBasis::Driver),
            vec![RootAccess::Denied],
        ),
        ..Fake::windows()
    };
    let (findings, report) = fake.run();
    let refused = only(&findings, codes::SANDBOX_REQUIRED_MISSING);
    assert_eq!(refused.level, FindingLevel::Error);
    assert!(
        refused.message.contains("卷数不符") && refused.message.contains("文件解析不可用"),
        "{}",
        refused.message
    );
    assert!(report.volumes.is_empty());
    assert_eq!(report.basis, LevelBasis::Trial, "试启动本身成功");
    assert_eq!(errors(&findings), 1, "{findings:?}");
    assert_actionable(&findings);

    let fake = Fake {
        plan: Err(()),
        ..Fake::windows()
    };
    let (findings, report) = fake.run();
    let refused = only(&findings, codes::SANDBOX_REQUIRED_MISSING);
    assert!(
        refused.message.contains("取不到产品位置所在的卷")
            && refused.message.contains("SANDBOX_UNAVAILABLE"),
        "{}",
        refused.message
    );
    assert_eq!(
        *fake.trial_lists.borrow(),
        [Vec::<PathBuf>::new()],
        "没有清单就不带 probe，也不起第二次"
    );
    assert!(report.volumes.is_empty());
    assert_eq!(errors(&findings), 1, "{findings:?}");
    assert_actionable(&findings);

    // 两件事同时发生：各报一条。
    let fake = Fake {
        plan: Err(()),
        first: Err(TrialError::ReadbackMismatch),
        ..Fake::windows()
    };
    let (findings, _) = fake.run();
    assert_eq!(count(&findings, codes::SANDBOX_REQUIRED_MISSING), 2);
}

/// 网络自检不过、必备机制施加不了：并进报告的等级（L0，逐项 `SANDBOX_REQUIRED_MISSING`）；契约里的 `expected` 仍是纯静态的。
// REQ: SBX-002
#[test]
fn sbx_002_a_trial_that_names_missing_capabilities_lowers_the_reported_level() {
    let fake = Fake {
        first: Err(TrialError::NetCheckFailed),
        ..Fake::windows()
    };
    let (findings, report) = fake.run();
    assert_eq!(report.expected.level, SandboxLevel::L3);
    let required = only(&findings, codes::SANDBOX_REQUIRED_MISSING);
    assert_eq!(required.level, FindingLevel::Error);
    assert!(
        required.message.contains("必备能力 n"),
        "{}",
        required.message
    );
    assert!(
        required.message.contains("网络自检"),
        "{}",
        required.message
    );
    assert_eq!(
        only(&findings, codes::SANDBOX_BELOW_MINIMUM).level,
        FindingLevel::Error
    );
    assert_eq!(
        only(&findings, codes::SANDBOX_BELOW_L2).level,
        FindingLevel::Error
    );
    assert!(
        only(&findings, codes::SANDBOX_LEVEL)
            .message
            .contains("沙箱等级 L0")
    );

    let fake = Fake {
        first: Err(TrialError::Confinement {
            missing: vec![Missing::W, Missing::S],
        }),
        ..Fake::windows()
    };
    let (findings, _) = fake.run();
    assert_eq!(
        count(&findings, codes::SANDBOX_REQUIRED_MISSING),
        3,
        "w、n、s：{findings:?}"
    );
    assert_actionable(&findings);
}

/// 当前用户缺少 WER 排除登记：`SANDBOX_WER_EXCLUSION_MISSING`（error，doctor 不补登记，说下次解析会自动补、也可 init），
/// 同时 D 拿不到：`SANDBOX_REQUIRED_MISSING`（d）、L0。读不出登记同样按缺失。
// REQ: SBX-002
#[test]
fn sbx_002_a_missing_wer_exclusion_is_an_error_and_costs_d() {
    let names = crate::runtime::worker_exe_names();
    for wer in [
        Ok(names.iter().map(|name| (name.clone(), false)).collect()),
        Err(()),
    ] {
        let fake = Fake {
            wer: wer.clone(),
            first: Err(TrialError::WorkerMissing),
            ..Fake::windows()
        };
        let (findings, report) = fake.run();
        let missing = only(&findings, codes::SANDBOX_WER_EXCLUSION_MISSING);
        assert_eq!(missing.level, FindingLevel::Error);
        let fix = missing.fix.as_deref().expect("有修复建议");
        assert!(
            fix.contains("自动补登记") && fix.contains("clairmap init"),
            "{fix}"
        );
        assert!(
            missing.message.contains("doctor 只读"),
            "{}",
            missing.message
        );
        let d = only(&findings, codes::SANDBOX_REQUIRED_MISSING);
        assert!(
            d.message.contains("必备能力 d") && d.message.contains("WER 排除登记"),
            "{}",
            d.message
        );
        assert_eq!(report.expected.level, SandboxLevel::L0);
        assert!(report.expected.missing.contains(&Missing::D));
        assert!(
            report
                .windows
                .as_ref()
                .expect("探测项")
                .wer_exclusions
                .iter()
                .all(|state| !state.registered)
        );
        assert_actionable(&findings);
        if wer.is_err() {
            assert!(missing.message.contains("读不出"), "{}", missing.message);
        }
    }
}

/// 自动启动的事后调试器：`SANDBOX_POSTMORTEM_DEBUGGER`（error，D 拿不到）；只登记、不自动启动的只在依据里说明；
/// 组策略键只报 `SANDBOX_WER_POLICY`（warning）；机器级本地转储写进 d 的原因。
// REQ: SBX-002
#[test]
fn sbx_002_machine_level_dump_settings_are_reported_by_their_own_codes() {
    let mut machine = clean_machine(true);
    machine.aedebug_64 = Observed::Value(AeDebug {
        debugger_set: true,
        auto: true,
    });
    machine.aedebug_32 = Observed::Value(AeDebug {
        debugger_set: true,
        auto: false,
    });
    machine.wer_policy_present = Observed::Value(true);
    machine.local_dumps_global = Observed::Value(true);
    let fake = Fake {
        machine,
        first: Err(TrialError::WorkerMissing),
        ..Fake::windows()
    };
    let (findings, report) = fake.run();
    let debugger = only(&findings, codes::SANDBOX_POSTMORTEM_DEBUGGER);
    assert_eq!(debugger.level, FindingLevel::Error);
    assert!(
        debugger.message.starts_with("64 位"),
        "{}",
        debugger.message
    );
    assert_eq!(
        only(&findings, codes::SANDBOX_WER_POLICY).level,
        FindingLevel::Warning
    );
    let level = only(&findings, codes::SANDBOX_LEVEL);
    assert!(
        level
            .message
            .contains("32 位的 AeDebug 登记了事后调试器但没有设为自动启动"),
        "{}",
        level.message
    );
    let d = only(&findings, codes::SANDBOX_REQUIRED_MISSING);
    assert!(
        d.message.contains("LocalDumps") && d.message.contains("AeDebug"),
        "{}",
        d.message
    );
    let windows = report.windows.expect("探测项");
    assert_eq!(windows.postmortem_debugger_64, DebuggerState::AutoStart);
    assert_eq!(windows.postmortem_debugger_32, DebuggerState::Registered);
    assert!(windows.wer_policy && windows.local_dumps_global && !windows.local_dumps_worker);
    assert_actionable(&findings);
}

/// 降级但不低于最低等级：`SANDBOX_DEGRADED`（warning）；低于最低等级：`SANDBOX_BELOW_MINIMUM`（error），不再报降级。
// REQ: SBX-004
#[test]
fn sbx_004_degraded_and_below_minimum_follow_the_table() {
    let fake = Fake {
        first: trial_ok(
            outcome(
                SandboxLevel::L2,
                &[Missing::Cfg],
                true,
                false,
                NetBasis::Driver,
            ),
            vec![RootAccess::Denied],
        ),
        ..Fake::windows()
    };
    let (findings, _) = fake.run();
    let degraded = only(&findings, codes::SANDBOX_DEGRADED);
    assert_eq!(degraded.level, FindingLevel::Warning);
    assert!(degraded.message.contains("L2") && degraded.message.contains("L3"));
    assert_eq!(count(&findings, codes::SANDBOX_BELOW_MINIMUM), 0);
    assert_eq!(count(&findings, codes::SANDBOX_BELOW_L2), 0);
    assert_eq!(
        count(&findings, codes::SANDBOX_REQUIRED_MISSING),
        0,
        "加固项不是必备能力"
    );
    assert!(
        only(&findings, codes::SANDBOX_LEVEL)
            .message
            .contains("缺失项：cfg")
    );

    let fake = Fake {
        config: SandboxConfig {
            min_level: SandboxLevel::L3,
            ..SandboxConfig::default()
        },
        first: trial_ok(
            outcome(
                SandboxLevel::L2,
                &[Missing::Cfg],
                true,
                true,
                NetBasis::Driver,
            ),
            vec![RootAccess::Denied],
        ),
        ..Fake::windows()
    };
    let (findings, report) = fake.run();
    let below = only(&findings, codes::SANDBOX_BELOW_MINIMUM);
    assert_eq!(below.level, FindingLevel::Error);
    assert!(below.message.contains("L3") && below.message.contains("SANDBOX_UNAVAILABLE"));
    assert_eq!(count(&findings, codes::SANDBOX_DEGRADED), 0);
    assert_eq!(report.min_level, SandboxLevel::L3);
    // 不给降低最低等级的命令（规范第 5.4 节）。
    for finding in &findings {
        let text = format!(
            "{} {}",
            finding.message,
            finding.fix.as_deref().unwrap_or("")
        );
        assert!(!text.contains("config set"), "{text}");
    }
    assert_actionable(&findings);
}

/// Linux：没有 Landlock 时可锁死的种类为 L1（`SANDBOX_BELOW_L2` 为 warning、降级提示），走了退路的项只在依据里说明；
/// Windows 专有的检查与两个卷编码一个也不出现，也不规划卷（规则 6）。
// REQ: SBX-003
#[test]
fn sbx_003_linux_without_landlock_is_l1_and_never_reports_windows_or_volume_codes() {
    let mut probe = linux_probe_ok();
    if let Some(linux) = probe.linux.as_mut() {
        linux.landlock_abi = Observed::Value(0);
        linux.close_range = Observed::Value(false);
    }
    let fake = Fake {
        probe,
        first: Err(TrialError::WorkerMissing),
        ..Fake::linux()
    };
    let (findings, report) = fake.run();
    assert_eq!(report.expected.level, SandboxLevel::L1, "{report:?}");
    let below = only(&findings, codes::SANDBOX_BELOW_L2);
    assert_eq!(below.level, FindingLevel::Warning);
    assert_eq!(
        only(&findings, codes::SANDBOX_DEGRADED).level,
        FindingLevel::Warning
    );
    let level = only(&findings, codes::SANDBOX_LEVEL);
    assert!(
        level.message.contains("只由 seccomp 保证") && level.message.contains("close_range"),
        "{}",
        level.message
    );
    assert_eq!(fake.plan_calls.get(), 0, "Linux 不规划卷");
    assert!(fake.trial_lists.borrow()[0].is_empty(), "Linux 不带 probe");
    for code in [
        codes::SANDBOX_NOACL_VOLUME,
        codes::SANDBOX_LOCATION_NOACL,
        codes::SANDBOX_VOLUME_LIST_TRUNCATED,
        codes::SANDBOX_WER_EXCLUSION_MISSING,
        codes::SANDBOX_POSTMORTEM_DEBUGGER,
        codes::SANDBOX_WER_POLICY,
        codes::SANDBOX_NET_FILTER,
        codes::SANDBOX_RUNTIME_ACL,
    ] {
        assert_eq!(count(&findings, code), 0, "{code}");
    }
    assert!(report.windows.is_none() && report.volumes.is_empty());
    let linux = report.linux.expect("Linux 的探测项");
    assert_eq!(linux.landlock_abi, 0);
    assert!(!linux.close_range && linux.seccomp);
    assert_eq!(linux.core_pattern, Some(CorePatternKind::Pipe));
    assert_eq!(linux.ping_group_range, Some([1, 0]));
    assert_eq!(linux.io_uring_disabled, None);

    // 最低等级设为 L2：低于最低等级。
    let fake = Fake {
        config: SandboxConfig {
            min_level: SandboxLevel::L2,
            ..SandboxConfig::default()
        },
        ..fake
    };
    let (findings, _) = fake.run();
    assert_eq!(
        only(&findings, codes::SANDBOX_BELOW_MINIMUM).level,
        FindingLevel::Error
    );
    assert_actionable(&findings);

    // 健康的 Linux（有 Landlock，试启动成功）：L2，只有一条 SANDBOX_LEVEL。
    let (findings, report) = Fake::linux().run();
    assert_eq!(codes_of(&findings), [codes::SANDBOX_LEVEL], "{findings:?}");
    assert_eq!(report.net_basis, Some(NetBasis::Seccomp));
}

/// 卷自检分两次：第一次只带产品位置所在卷的根，第二次带其余的根。产品位置在打得开的卷上：每处一条
/// `SANDBOX_LOCATION_NOACL`（warning，说明文件解析不可用、fix 给挪法）；另插着的打得开的卷：每卷一条
/// `SANDBOX_NOACL_VOLUME`（warning）。两者都不让 doctor 失败。
// REQ: SBX-001
#[test]
fn sbx_001_volume_self_checks_report_unprotected_locations_and_exposed_volumes_as_warnings() {
    let fake = Fake {
        plan: Ok(usb_plan()),
        first: trial_ok(
            outcome(SandboxLevel::L3, &[], false, false, NetBasis::Driver),
            vec![RootAccess::Denied, RootAccess::Opened],
        ),
        second: Ok(vec![RootAccess::Opened, RootAccess::Denied]),
        ..Fake::windows()
    };
    let (findings, report) = fake.run();
    assert_eq!(errors(&findings), 0, "{findings:?}");
    assert_eq!(
        *fake.trial_lists.borrow(),
        [
            vec![PathBuf::from(r"C:\"), PathBuf::from(r"E:\")],
            vec![PathBuf::from(r"F:\"), PathBuf::from(r"D:\")],
        ]
    );
    let locations: Vec<&DoctorFinding> = findings
        .iter()
        .filter(|f| f.code == codes::SANDBOX_LOCATION_NOACL)
        .collect();
    assert_eq!(locations.len(), 2);
    for finding in &locations {
        assert_eq!(finding.level, FindingLevel::Warning);
        assert!(
            finding.message.contains("文件解析不可用")
                && finding.message.contains("E:（FAT32）")
                && finding.message.contains("其他功能照常可用"),
            "{}",
            finding.message
        );
    }
    assert_eq!(locations[0].path.as_deref(), Some(DATA));
    assert!(
        locations[0]
            .fix
            .as_deref()
            .is_some_and(|fix| fix.contains("--data-dir"))
    );
    assert!(
        locations[1]
            .fix
            .as_deref()
            .is_some_and(|fix| fix.contains("--key-dir"))
    );
    let exposed = only(&findings, codes::SANDBOX_NOACL_VOLUME);
    assert_eq!(exposed.level, FindingLevel::Warning);
    assert_eq!(
        exposed.message,
        volumes::exposed_volume_reminder(Path::new(r"F:\"), Some("FAT32"))
    );
    assert_eq!(exposed.path.as_deref(), Some(r"F:\"));
    assert_eq!(
        report.unprotected_locations,
        [ProductLocation::Data, ProductLocation::Key]
    );
    let access: Vec<(&str, RootAccess)> = report
        .volumes
        .iter()
        .map(|volume| (volume.root.as_str(), volume.access))
        .collect();
    assert_eq!(
        access,
        [
            (r"C:\", RootAccess::Denied),
            (r"E:\", RootAccess::Opened),
            (r"F:\", RootAccess::Opened),
            (r"D:\", RootAccess::Denied),
        ]
    );
    assert_eq!(
        report.volumes[1].locations,
        [ProductLocation::Data, ProductLocation::Key]
    );
    assert_eq!(report.volumes[2].file_system.as_deref(), Some("FAT32"));
    assert_actionable(&findings);
}

/// 第二次自检失败只算“有卷未能检查”：不报暴露的卷，逐项记 `error`，说明写进 `SANDBOX_LEVEL`；别的发现不受影响。
/// 根目录清单被截断：`SANDBOX_VOLUME_LIST_TRUNCATED`（info）。
// REQ: SBX-001
#[test]
fn sbx_001_a_failed_second_check_only_leaves_volumes_unchecked() {
    let mut plan = usb_plan();
    plan.truncated = true;
    let fake = Fake {
        plan: Ok(plan),
        first: trial_ok(
            outcome(SandboxLevel::L3, &[], false, false, NetBasis::Driver),
            vec![RootAccess::Denied, RootAccess::Denied],
        ),
        second: Err(TrialError::ProbeFailed),
        ..Fake::windows()
    };
    let (findings, report) = fake.run();
    assert_eq!(count(&findings, codes::SANDBOX_NOACL_VOLUME), 0);
    assert_eq!(count(&findings, codes::SANDBOX_LOCATION_NOACL), 0);
    assert!(
        only(&findings, codes::SANDBOX_LEVEL)
            .message
            .contains("2 个卷未能检查")
    );
    let truncated = only(&findings, codes::SANDBOX_VOLUME_LIST_TRUNCATED);
    assert_eq!(truncated.level, FindingLevel::Info);
    assert!(report.volume_list_truncated);
    assert_eq!(
        report.basis,
        LevelBasis::Trial,
        "第二次失败不影响试启动等级"
    );
    assert_eq!(report.volumes[2].access, RootAccess::Error);
    assert_eq!(report.volumes[3].access, RootAccess::Error);
    assert_eq!(errors(&findings), 0, "第二次自检失败只是提醒");
    assert_eq!(count(&findings, codes::SANDBOX_REQUIRED_MISSING), 0);
}

/// worker 或 `runtime` 子目录缺失、取不到程序目录、试启动报找不到 worker：`SANDBOX_WORKER_MISSING`（error），只报一条。
// REQ: PLT-011
#[test]
fn plt_011_a_missing_worker_is_an_error_with_a_reinstall_fix() {
    let fake = Fake {
        layout: WorkerLayout {
            exe: false,
            runtime_dir: false,
        },
        first: Err(TrialError::WorkerMissing),
        ..Fake::windows()
    };
    let (findings, _) = fake.run();
    let missing = only(&findings, codes::SANDBOX_WORKER_MISSING);
    assert_eq!(missing.level, FindingLevel::Error);
    for part in [
        "程序目录 C:\\app 下缺少 runtime 子目录 C:\\app\\runtime",
        "文件解析不可用",
    ] {
        assert!(
            missing.message.contains(part),
            "{part}：{}",
            missing.message
        );
    }
    assert_eq!(missing.path.as_deref(), Some(RUNTIME));
    let fix = missing.fix.as_deref().expect("有修复建议");
    assert!(
        fix.contains("runtime 子目录应与 clairmap 在同一个目录里")
            && fix.contains("worker 可执行文件在 runtime 子目录里"),
        "{fix}"
    );
    assert_eq!(
        count(&findings, codes::SANDBOX_RUNTIME_ACL),
        0,
        "没有 runtime 子目录就不查授权"
    );
    assert_eq!(count(&findings, codes::SANDBOX_REQUIRED_MISSING), 0);
    assert!(
        fake.trial_lists.borrow().is_empty(),
        "布局已看出缺 worker 就不试启动"
    );

    // 有 runtime 子目录、缺 worker 可执行文件（布局说缺，或布局看着齐全而试启动说找不到）：说的是 runtime 子目录里缺 worker。
    for layout in [
        WorkerLayout {
            exe: false,
            runtime_dir: true,
        },
        WorkerLayout {
            exe: true,
            runtime_dir: true,
        },
    ] {
        let fake = Fake {
            layout,
            first: Err(TrialError::WorkerMissing),
            ..Fake::windows()
        };
        let (findings, _) = fake.run();
        let missing = only(&findings, codes::SANDBOX_WORKER_MISSING);
        let worker = crate::infra::sandbox::worker_file_name();
        assert!(
            missing.message.contains(&format!(
                "runtime 子目录 {RUNTIME} 里缺少 worker 可执行文件 {worker}"
            )),
            "{}",
            missing.message
        );
        assert_eq!(
            missing.path.as_deref(),
            Some(
                crate::infra::sandbox::worker_exe(Path::new(RUNTIME))
                    .display()
                    .to_string()
                    .as_str()
            )
        );
    }

    let fake = Fake {
        install: None,
        ..Fake::windows()
    };
    let (findings, report) = fake.run();
    only(&findings, codes::SANDBOX_WORKER_MISSING);
    assert!(
        fake.trial_lists.borrow().is_empty(),
        "取不到程序目录就不试启动"
    );
    assert_eq!(report.basis, LevelBasis::Static);
    assert_actionable(&findings);
}

/// 程序整个放在没有访问控制的卷上（实机：Windows 11 的 FAT32 盘）：`runtime` 子目录的授权读不出，
/// 但它的修法（`clairmap init`）在这种卷上做不到。只报位置的那两条提醒（程序目录、运行时目录），不再报
/// `SANDBOX_RUNTIME_ACL`；`doctor` 因此没有 error 级的发现。
// REQ: SBX-001
#[test]
fn sbx_001_runtime_acl_error_gives_way_to_the_location_warning_on_a_volume_without_acls() {
    let broken = RuntimeDirStatus {
        capability_read: Observed::Unreadable,
        restricted_read: Observed::Unreadable,
        granted_on_ancestor: Observed::Unreadable,
    };
    let fake = Fake {
        acl: broken.clone(),
        plan: Ok(RootPlan {
            product: vec![
                planned(
                    r"E:\",
                    "FAT32",
                    &[
                        (ProductLocation::Program, PROGRAM),
                        (ProductLocation::Runtime, RUNTIME),
                    ],
                ),
                planned(
                    r"C:\",
                    "NTFS",
                    &[(ProductLocation::Data, DATA), (ProductLocation::Key, KEY)],
                ),
            ],
            others: Vec::new(),
            truncated: false,
        }),
        first: trial_ok(
            outcome(SandboxLevel::L3, &[], false, false, NetBasis::Driver),
            vec![RootAccess::Opened, RootAccess::Denied],
        ),
        ..Fake::windows()
    };
    let (findings, report) = fake.run();
    assert_eq!(errors(&findings), 0, "{findings:?}");
    assert_eq!(count(&findings, codes::SANDBOX_RUNTIME_ACL), 0);
    assert_eq!(count(&findings, codes::SANDBOX_LOCATION_NOACL), 2);
    assert_eq!(
        report.unprotected_locations,
        [ProductLocation::Program, ProductLocation::Runtime]
    );
    assert_actionable(&findings);

    // 对照：同样的授权状态，但不受保护的只是数据目录与密钥目录（程序在 NTFS 卷上）——授权不对照报。
    let fake = Fake {
        acl: broken,
        plan: Ok(usb_plan()),
        first: trial_ok(
            outcome(SandboxLevel::L3, &[], false, false, NetBasis::Driver),
            vec![RootAccess::Denied, RootAccess::Opened],
        ),
        second: Ok(vec![RootAccess::Denied, RootAccess::Denied]),
        ..Fake::windows()
    };
    let (findings, _) = fake.run();
    assert_eq!(
        only(&findings, codes::SANDBOX_RUNTIME_ACL).level,
        FindingLevel::Error
    );
    assert_eq!(count(&findings, codes::SANDBOX_LOCATION_NOACL), 2);
}

/// `runtime` 子目录的授权（Windows）：缺 capability 读权限、缺 Users 读权限、授在上级目录、读不出都报 `SANDBOX_RUNTIME_ACL`；
/// 白名单重叠或有链接报 `SANDBOX_WHITELIST_OVERLAP`。“`runtime` 子目录别人能不能写”不查（规范第 2.3 节）。
// REQ: SBX-001
#[test]
fn sbx_001_runtime_dir_and_whitelist_problems_are_errors() {
    let fake = Fake {
        acl: RuntimeDirStatus {
            capability_read: Observed::Value(false),
            restricted_read: Observed::Unreadable,
            granted_on_ancestor: Observed::Value(true),
        },
        whitelist: Some(WhitelistIssue::Overlap {
            location: ProductLocation::Data,
            path: PathBuf::from(DATA),
        }),
        ..Fake::windows()
    };
    let (findings, _) = fake.run();
    let acl = only(&findings, codes::SANDBOX_RUNTIME_ACL);
    assert_eq!(acl.level, FindingLevel::Error);
    for part in ["capability", "上级目录", "读不出"] {
        assert!(acl.message.contains(part), "{part}：{}", acl.message);
    }
    // 修复建议指向 clairmap init（必要时以管理员身份），只授在 runtime 子目录上；doctor 自己只读回。
    let fix = acl.fix.as_deref().expect("有修复建议");
    for part in ["clairmap init", "管理员", "不授在上级目录", "只读回"] {
        assert!(fix.contains(part), "{part}：{fix}");
    }
    assert!(!fix.contains("安装程序"), "M1 没有安装程序：{fix}");
    let overlap = only(&findings, codes::SANDBOX_WHITELIST_OVERLAP);
    assert_eq!(overlap.level, FindingLevel::Error);
    assert!(overlap.message.contains("数据目录"), "{}", overlap.message);
    assert_actionable(&findings);

    // Linux：没有要读回的授权，不报 `SANDBOX_RUNTIME_ACL`。
    let fake = Fake {
        whitelist: Some(WhitelistIssue::Link {
            path: PathBuf::from("/opt/link"),
        }),
        ..Fake::linux()
    };
    let (findings, _) = fake.run();
    assert_eq!(count(&findings, codes::SANDBOX_RUNTIME_ACL), 0);
    assert!(
        only(&findings, codes::SANDBOX_WHITELIST_OVERLAP)
            .message
            .contains("/opt/link")
    );
}

/// 网络自检“依赖过滤平台”：`SANDBOX_NET_FILTER`（info），依据里写明；“驱动拒绝”不报。
// REQ: SBX-002
#[test]
fn sbx_002_a_filter_platform_net_basis_is_an_info_finding() {
    let fake = Fake {
        first: trial_ok(
            outcome(SandboxLevel::L3, &[], false, false, NetBasis::Filter),
            vec![RootAccess::Denied],
        ),
        ..Fake::windows()
    };
    let (findings, report) = fake.run();
    let filter = only(&findings, codes::SANDBOX_NET_FILTER);
    assert_eq!(filter.level, FindingLevel::Info);
    assert!(filter.message.contains("依赖过滤平台"));
    assert!(
        only(&findings, codes::SANDBOX_LEVEL)
            .message
            .contains("依赖过滤平台")
    );
    assert_eq!(report.net_basis, Some(NetBasis::Filter));
    assert_eq!(
        count(&Fake::windows().run().0, codes::SANDBOX_NET_FILTER),
        0
    );
}

/// 真实的白名单检查：`runtime` 子目录与数据目录、密钥目录互相包含时报重叠；互不包含、路径上没有链接时不报。
// REQ: SBX-001
#[test]
fn sbx_001_the_real_whitelist_check_finds_containment_both_ways() {
    let temp = tempfile::TempDir::new().expect("临时目录");
    let root = temp.path();
    let install = root.join("app");
    let runtime_sub = install.join(crate::infra::sandbox::RUNTIME_SUBDIR);
    std::fs::create_dir_all(&runtime_sub).expect("建 runtime");
    let data = root.join("data");
    let keys = root.join("keys");
    assert_eq!(whitelist_issue(&runtime_sub, &data, &keys), None);
    assert_eq!(
        whitelist_issue(&runtime_sub, &install, &keys),
        Some(WhitelistIssue::Overlap {
            location: ProductLocation::Data,
            path: install.clone(),
        })
    );
    assert_eq!(
        whitelist_issue(&runtime_sub, &data, &runtime_sub.join("k")),
        Some(WhitelistIssue::Overlap {
            location: ProductLocation::Key,
            path: runtime_sub.join("k"),
        })
    );
    assert!(path_contains(Path::new("/a/b"), Path::new("/a/b/c")));
    assert!(!path_contains(Path::new("/a/b"), Path::new("/a/bc")));
    if cfg!(windows) {
        assert!(path_contains(
            Path::new(r"C:\App"),
            Path::new(r"c:\app\runtime")
        ));
    }
    // 布局检查只看元数据，给的是 runtime 子目录本身：有 runtime 子目录、没有 worker 可执行文件。
    let layout = worker_layout(&runtime_sub);
    assert!(layout.runtime_dir && !layout.exe);
    // worker 可执行文件放在程序目录里不算（只认 runtime 子目录里那一处）。
    let worker = crate::infra::sandbox::worker_exe(&install);
    std::fs::write(&worker, b"").expect("放一个假的 worker");
    assert!(!worker_layout(&runtime_sub).exe);
    std::fs::write(crate::infra::sandbox::worker_exe(&runtime_sub), b"")
        .expect("放一个假的 worker");
    assert_eq!(
        worker_layout(&runtime_sub),
        WorkerLayout {
            exe: true,
            runtime_dir: true
        }
    );
    // runtime 子目录不存在。
    assert_eq!(
        worker_layout(&root.join("missing")),
        WorkerLayout {
            exe: false,
            runtime_dir: false
        }
    );
}

/// 接进 `diagnose`：报告里有 `sandbox` 一节与 `SANDBOX_LEVEL`；没有初始化的环境照样只读（不建任何目录）；
/// 全局配置文件不存在时最低等级来自缺省值。
// REQ: PLT-011
#[test]
fn plt_011_diagnose_adds_the_sandbox_section_without_writing_anything() {
    let temp = tempfile::TempDir::new().expect("临时目录");
    let key_dir = temp.path().join("keys");
    let data_dir = temp.path().join("data");
    let locations = crate::paths::Locations {
        key_dir: crate::paths::ResolvedDir {
            path: key_dir.clone(),
            source: clairmap_contracts::system::PathSource::Argument,
        },
        data_dir: crate::paths::ResolvedDir {
            path: data_dir.clone(),
            source: clairmap_contracts::system::PathSource::Argument,
        },
    };
    let fake = Fake::linux();
    let probe = || fake.probe.clone();
    let machine = |_: &[&str]| fake.machine.clone();
    let wer = |_: &[&str]| Ok(Vec::new());
    let install = || {
        Ok(InstallDirs {
            program_dir: temp.path().join("app"),
            runtime_dir: temp.path().join("app").join("runtime"),
        })
    };
    let layout = |_: &Path| fake.layout;
    let acl = |_: &Path| fake.acl.clone();
    let whitelist = |_: &Path, _: &Path, _: &Path| None;
    let plan = |_: &ProductPaths<'_>| Ok(RootPlan::default());
    let trial = |_: &ProductPaths<'_>, config: &SandboxConfig, _: &[PathBuf]| {
        assert_eq!(config.min_level, SandboxLevel::L1);
        fake.first.clone()
    };
    let sandbox_probes = SandboxProbes {
        probe: &probe,
        machine_dump: &machine,
        wer_exclusions: &wer,
        install_dirs: &install,
        layout: &layout,
        runtime_acl: &acl,
        whitelist: &whitelist,
        plan_roots: &plan,
        trial: &trial,
    };
    let ocr_probes = super::super::ocr::OcrProbes {
        model_state: &|_, _| clairmap_contracts::system::OcrModelState::Ok,
        kind_trial: &|_, _| Ok(()),
        pdf_trial: &|_, _| Ok(()),
    };
    let report: DoctorReport = super::super::diagnose(
        &locations,
        &super::super::SystemProbes {
            locations: &|_, _| Vec::new(),
            process_hardening: &Vec::new,
            crash_dump_config: &Vec::new,
            sandbox: Some(&sandbox_probes),
            ocr: Some(&ocr_probes),
            database_pages: true,
        },
    );
    let sandbox = report.sandbox.as_ref().expect("有沙箱一节");
    assert_eq!(sandbox.min_level_source, MinLevelSource::Default);
    assert!(
        report
            .findings
            .iter()
            .any(|finding| finding.code == codes::SANDBOX_LEVEL)
    );
    assert!(
        report
            .findings
            .iter()
            .any(|finding| finding.code == codes::NOT_INITIALIZED)
    );
    assert_eq!(report.summary.errors, 0, "{:?}", report.findings);
    assert!(!key_dir.exists() && !data_dir.exists(), "doctor 不建目录");
    // 序列化后有 sandbox 字段，可以读回。
    let json = serde_json::to_value(&report).expect("序列化");
    assert!(json["sandbox"]["expected"]["level"].is_string());
    // OCR 一节（PRS-009）：跟在沙箱检查之后，配置文件不存在时按缺省值（开启）。
    assert_eq!(json["ocr"]["profile"], "ppocrv6s-1");
    assert_eq!(json["ocr"]["enabled"], true);
    assert_eq!(json["ocr"]["models"].as_array().map(Vec::len), Some(3));
    assert!(
        report
            .findings
            .iter()
            .any(|finding| finding.code == codes::OCR_STATUS)
    );
}

/// `CLAIRMAP_SANDBOX_MIN_LEVEL`：报 `SANDBOX_MIN_LEVEL_ENV`（warning，只一条，不含变量的值），不再当作拼错的变量报
/// `CONFIG_ENV_UNKNOWN`；别的不认识的变量照报。
// REQ: SBX-004
#[test]
fn sbx_004_the_min_level_environment_variable_has_its_own_finding() {
    let mut report = DoctorReport {
        product: String::new(),
        version: String::new(),
        platform: String::new(),
        key_dir: clairmap_contracts::system::LocationInfo {
            path: String::new(),
            source: clairmap_contracts::system::PathSource::Default,
            exists: false,
        },
        master_key: clairmap_contracts::system::FileInfo {
            path: String::new(),
            exists: false,
        },
        data_dir: clairmap_contracts::system::LocationInfo {
            path: String::new(),
            source: clairmap_contracts::system::PathSource::Default,
            exists: false,
        },
        findings: Vec::new(),
        summary: clairmap_contracts::system::DoctorSummary::default(),
        sandbox: None,
        ocr: None,
        ocr_cache: None,
        high_throughput: None,
        database_memory_protection: None,
    };
    super::super::add_env_findings(
        &mut report,
        &[
            "CLAIRMAP_SANDBOX_MIN_LEVEL".to_string(),
            "CLAIRMAP_SANDBOX_MIN_LEVELS".to_string(),
            "CLAIRMAP_SANDBOX_WORKERS".to_string(),
        ],
    );
    let env = only(&report.findings, codes::SANDBOX_MIN_LEVEL_ENV);
    assert_eq!(env.level, FindingLevel::Warning);
    assert_eq!(env.message, crate::config::MIN_LEVEL_ENV_FINDING_MESSAGE);
    assert_eq!(
        env.fix.as_deref(),
        Some(crate::config::MIN_LEVEL_ENV_FINDING_FIX)
    );
    let unknown = only(&report.findings, codes::CONFIG_ENV_UNKNOWN);
    assert!(unknown.message.contains("CLAIRMAP_SANDBOX_MIN_LEVELS"));
    assert_eq!(report.summary.warnings, 2);
}
