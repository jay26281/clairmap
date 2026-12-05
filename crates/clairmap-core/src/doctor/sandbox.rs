//! `doctor` 的沙箱检查（docs/specs/sandbox.md 第 15.2 节；SBX-001、SBX-002、SBX-004、PLT-011）。
//!
//! 始终只读：静态能力探测、机器级转储设置与 WER 排除登记的读回、`runtime` 子目录的布局与授权、白名单检查，
//! 再用与消费运行相同的启动函数试启动 `selfcheck`（[`crate::infra::sandbox::trial_launch`]），Windows 上照消费运行的做法
//! 分两次卷自检。不建容器配置文件、不授权、不写注册表、不写任何文件；排除登记缺失只报告，不补登记。
//!
//! - 预计等级：静态探测加机器级设置，经 [`judge`] 得出（`expected`）；
//! - 试启动成功时报告试启动等级（依据 `trial`）；失败或做不了时只报预计等级（依据 `static`），说明用 [`TrialError`] 的固定文字。
//!   试启动明确告诉了缺什么（网络自检不过、某项必备机制施加不了）时，把它并进报告的等级，免得报出一个比实情高的等级；
//!   契约里的 `expected` 仍是纯静态的结果。试启动或第一次卷自检本身失败（解析会因此被拒绝）时另报
//!   `SANDBOX_REQUIRED_MISSING`（error，决定 34）。
//! - 发现的说明与修复建议是固定文字加产品自己知道的路径（盘符、文件系统名），不含来自 worker 的字节，不含资料路径。
//! - Windows 专有的检查按探测结果的平台决定（生产代码里就是本机平台），所以 Linux 上不出现；Linux 不报两个卷编码（规则 6）。
//!
//! 每个探测都经 [`SandboxProbes`] 注入：生产代码接真函数（[`super::diagnose_system`]），测试注入假的，结果与本机环境无关。

use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

use clairmap_contracts::config::{SandboxConfig, SandboxLevel};
use clairmap_contracts::system::{
    CapabilitySidRoute, CorePatternKind, DebuggerState, DoctorFinding, DoctorSandbox, FindingLevel,
    LevelBasis, LinuxSandboxProbe, MinLevelSource, ProductLocation, VolumeCheck, WerExclusionState,
    WindowsSandboxProbe,
};
use clairmap_contracts::worker::{Missing, NetBasis, RootAccess};
use clairmap_platform::sandbox::{
    AeDebug, Capability, CapabilityProbe, CorePattern, MachineDumpConfig, Observed, Platform,
    RuntimeDirStatus,
};

use super::codes;
use crate::infra::sandbox::volumes::{self, RootPlan};
use crate::infra::sandbox::{
    InstallDirs, LevelInput, LevelOutcome, ProductPaths, RUNTIME_CAPABILITY, TrialError,
    TrialOutcome, judge, platform_max_level, worker_exe,
};

/// worker 的布局：`runtime` 子目录（运行时目录）与其中的 worker 可执行文件在不在（只看元数据）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WorkerLayout {
    /// worker 可执行文件（[`worker_exe`]）在 `runtime` 子目录里，且是普通文件。
    pub(crate) exe: bool,
    /// `runtime` 子目录存在且是目录。
    pub(crate) runtime_dir: bool,
}

/// 白名单检查不过的原因（规范第 3.3 节“启动 worker 前的检查”）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WhitelistIssue {
    /// `runtime` 子目录与某处位置互相包含。
    Overlap {
        location: ProductLocation,
        path: PathBuf,
    },
    /// 白名单路径的某一级是符号链接、联接点或重解析点。
    Link { path: PathBuf },
}

/// WER 排除登记的读回：每个文件名一项，登记存在为 `true`。
type WerStatus = io::Result<Vec<(String, bool)>>;

/// 试启动的签名（同 `crate::infra::sandbox::trial_launch`）。
type TrialFn<'a> =
    dyn Fn(&ProductPaths<'_>, &SandboxConfig, &[PathBuf]) -> Result<TrialOutcome, TrialError> + 'a;

/// 沙箱检查用到的全部探测。生产代码接真函数，测试注入假的。
pub(crate) struct SandboxProbes<'a> {
    /// 静态能力探测（`clairmap_platform::sandbox::probe`）。
    pub(crate) probe: &'a dyn Fn() -> CapabilityProbe,
    /// 机器级转储设置（`clairmap_platform::sandbox::machine_dump_config`）。
    pub(crate) machine_dump: &'a dyn Fn(&[&str]) -> MachineDumpConfig,
    /// 当前用户的 WER 排除登记的读回（`clairmap_platform::sandbox::wer_exclusion_status`）；只在 Windows 上调用。
    pub(crate) wer_exclusions: &'a dyn Fn(&[&str]) -> WerStatus,
    /// 程序目录与运行时目录（`crate::infra::sandbox::install_dirs`）。
    pub(crate) install_dirs: &'a dyn Fn() -> io::Result<InstallDirs>,
    /// worker 的布局（给运行时目录，即程序目录下的 `runtime` 子目录）。
    pub(crate) layout: &'a dyn Fn(&Path) -> WorkerLayout,
    /// `runtime` 子目录的授权读回（给 `runtime` 子目录）。
    pub(crate) runtime_acl: &'a dyn Fn(&Path) -> RuntimeDirStatus,
    /// 白名单检查（给 `runtime` 子目录、数据目录、密钥目录）。
    pub(crate) whitelist: &'a dyn Fn(&Path, &Path, &Path) -> Option<WhitelistIssue>,
    /// 卷自检要检查的根（`volumes::plan_roots`）；只在 Windows 上调用。
    pub(crate) plan_roots: &'a dyn Fn(&ProductPaths<'_>) -> io::Result<RootPlan>,
    /// 试启动（`crate::infra::sandbox::trial_launch`）。
    pub(crate) trial: &'a TrialFn<'a>,
}

/// 生产代码的 worker 布局检查（规范第 3.3 节）：`runtime_dir` 是程序目录下的 `runtime` 子目录，必须是目录；worker
/// 可执行文件只认 [`worker_exe`] 一处（与启动时用的路径相同）。
pub(crate) fn worker_layout(runtime_dir: &Path) -> WorkerLayout {
    WorkerLayout {
        exe: std::fs::metadata(worker_exe(runtime_dir)).is_ok_and(|meta| meta.is_file()),
        runtime_dir: std::fs::metadata(runtime_dir).is_ok_and(|meta| meta.is_dir()),
    }
}

/// 生产代码的授权读回（给 `runtime` 子目录；capability 名与 broker 启动时用的相同）。
pub(crate) fn runtime_acl(runtime_sub: &Path) -> RuntimeDirStatus {
    clairmap_platform::sandbox::runtime_dir_status(runtime_sub, RUNTIME_CAPABILITY)
}

/// 生产代码的白名单检查（规范第 3.3 节）：`runtime` 子目录与数据目录、密钥目录互不包含（项目目录都在数据目录里）；
/// 白名单路径的每一级都不是符号链接、联接点或重解析点。只看元数据。
pub(crate) fn whitelist_issue(
    runtime_sub: &Path,
    data_dir: &Path,
    key_dir: &Path,
) -> Option<WhitelistIssue> {
    for (location, dir) in [
        (ProductLocation::Data, data_dir),
        (ProductLocation::Key, key_dir),
    ] {
        if path_contains(runtime_sub, dir) || path_contains(dir, runtime_sub) {
            return Some(WhitelistIssue::Overlap {
                location,
                path: dir.to_path_buf(),
            });
        }
    }
    runtime_sub
        .ancestors()
        .filter(|level| !level.as_os_str().is_empty())
        .find(|level| is_link(level))
        .map(|level| WhitelistIssue::Link {
            path: level.to_path_buf(),
        })
}

/// `outer` 包含 `inner`（或二者相同），按路径的各级比较；Windows 上不分大小写。
fn path_contains(outer: &Path, inner: &Path) -> bool {
    let fold = |path: &Path| -> Vec<String> {
        path.components()
            .map(|part| {
                let text = part.as_os_str().to_string_lossy().into_owned();
                if cfg!(windows) {
                    text.to_lowercase()
                } else {
                    text
                }
            })
            .collect()
    };
    let (outer, inner) = (fold(outer), fold(inner));
    !outer.is_empty() && inner.len() >= outer.len() && inner[..outer.len()] == outer[..]
}

/// 是符号链接、联接点或（Windows）任何重解析点。不存在的不算。
fn is_link(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(windows)]
    let reparse_point = {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    };
    #[cfg(not(windows))]
    let reparse_point = false;
    meta.file_type().is_symlink() || reparse_point
}

/// 沙箱检查的输入：数据目录、密钥目录与生效的沙箱配置（`min_level` 只认全局配置文件）。
pub(crate) struct SandboxInput<'a> {
    pub(crate) data_dir: &'a Path,
    pub(crate) key_dir: &'a Path,
    pub(crate) config: &'a SandboxConfig,
    pub(crate) min_level_source: MinLevelSource,
    /// 全局配置文件读不出，按缺省值判断。
    pub(crate) config_unreadable: bool,
}

/// 卷自检的结果。
#[derive(Default)]
struct VolumeOutcome {
    plan: RootPlan,
    /// 取不到产品位置所在的卷（`plan_roots` 失败）。
    plan_failed: bool,
    /// 第一次自检的结果（与 `plan.product` 同序）；试启动失败时为 `None`。
    product_results: Option<Vec<RootAccess>>,
    /// 第一次自检的结果与清单项数不符。
    product_mismatch: bool,
    unprotected: Vec<crate::infra::sandbox::UnprotectedLocation>,
    /// 第二次自检的结果（与 `plan.others` 同序）；没有做或失败为 `None`。
    other_results: Option<Vec<RootAccess>>,
    exposed: Vec<VolumeCheck>,
    unchecked: u32,
}

/// 沙箱检查：返回发现项（未排序）与 `doctor` 报告的结构化字段。
pub(crate) fn check(
    input: &SandboxInput<'_>,
    probes: &SandboxProbes<'_>,
) -> (Vec<DoctorFinding>, DoctorSandbox) {
    let names = crate::runtime::worker_exe_names();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let probe = (probes.probe)();
    let platform = probe.platform;
    let windows = platform == Platform::Windows;
    let machine = (probes.machine_dump)(&names);
    let wer = windows.then(|| (probes.wer_exclusions)(&names));
    let wer_observed = match &wer {
        Some(Ok(list)) => Observed::Value(list.as_slice()),
        Some(Err(_)) => Observed::Unreadable,
        None => Observed::Absent,
    };
    let base = LevelInput {
        platform,
        probe: &probe,
        machine_dump: &machine,
        wer_exclusions: wer_observed,
        readback: None,
        hello: None,
        launch_missing: &[],
        net_check_failed: false,
        mitigations_off: &[],
        // 切片 3 的 worker 种类（Rust 写的 selfcheck 与解析器）都可预加载后锁死。
        kind_lockable: true,
        min_level: input.config.min_level,
    };
    let expected = judge(&base);

    let mut findings = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut trial: Result<TrialOutcome, TrialError> = Err(TrialError::WorkerMissing);
    let mut volumes_outcome = VolumeOutcome::default();
    let mut worker_missing = false;

    match (probes.install_dirs)() {
        Err(_) => {
            worker_missing = true;
            findings.push(finding(
                codes::SANDBOX_WORKER_MISSING,
                FindingLevel::Error,
                "取不到程序所在的目录，因此找不到 worker 可执行文件与 runtime 子目录：文件解析不可用".to_string(),
                Some(WORKER_MISSING_FIX.to_string()),
                None,
            ));
        }
        Ok(dirs) => {
            let paths = dirs.paths(input.data_dir, input.key_dir);
            // 运行时目录就是程序目录下的 `runtime` 子目录：布局、授权读回、白名单都对它做。
            let runtime_sub = dirs.runtime_dir.as_path();
            let layout = (probes.layout)(runtime_sub);
            if !(layout.exe && layout.runtime_dir) {
                worker_missing = true;
                findings.push(worker_missing_finding(&dirs, layout));
            }
            if layout.runtime_dir {
                let status = (probes.runtime_acl)(runtime_sub);
                findings.extend(runtime_dir_findings(windows, runtime_sub, &status));
            }
            if let Some(issue) = (probes.whitelist)(runtime_sub, input.data_dir, input.key_dir) {
                findings.push(whitelist_finding(runtime_sub, &issue));
            }
            if windows {
                match (probes.plan_roots)(&paths) {
                    Ok(plan) => volumes_outcome.plan = plan,
                    Err(_) => volumes_outcome.plan_failed = true,
                }
            }
            // 布局已经看出缺 worker：不试启动（结果只会是找不到 worker），`trial` 保持 `WorkerMissing`。
            if !worker_missing {
                trial = (probes.trial)(
                    &paths,
                    input.config,
                    &volumes::probe_list(&volumes_outcome.plan.product),
                );
            }
            match &trial {
                // 取不到产品位置所在的卷时卷自检没有做（`trial_failure_findings` 另报），不按空清单下结论。
                Ok(outcome) if !volumes_outcome.plan_failed => {
                    run_volume_checks(&paths, input.config, probes, outcome, &mut volumes_outcome);
                }
                Ok(_) => {}
                // 布局看着齐全，试启动却说找不到：照样报缺失。
                Err(TrialError::WorkerMissing) if !worker_missing => {
                    worker_missing = true;
                    findings.push(worker_missing_finding(
                        &dirs,
                        WorkerLayout {
                            exe: false,
                            runtime_dir: layout.runtime_dir,
                        },
                    ));
                }
                Err(_) => {}
            }
        }
    }

    // 报告的等级：试启动成功用试启动等级；否则用预计等级，并入试启动明确告诉的缺失（网络自检不过、必备机制施加不了）。
    let (reported, basis) = match &trial {
        Ok(outcome) => (outcome.level.clone(), LevelBasis::Trial),
        Err(error) => {
            let launch_missing = match error {
                TrialError::Confinement { missing } => missing
                    .iter()
                    .filter_map(|item| capability_of(*item))
                    .collect(),
                _ => Vec::new(),
            };
            let folded = LevelInput {
                launch_missing: &launch_missing,
                net_check_failed: matches!(error, TrialError::NetCheckFailed),
                ..base
            };
            (judge(&folded), LevelBasis::Static)
        }
    };
    let net_basis = trial.as_ref().ok().map(|outcome| outcome.net_basis);

    // 说明：试启动的情况、N 的依据、只报告的探测项、卷自检的情况。
    if let Err(error) = &trial {
        if !worker_missing || !matches!(error, TrialError::WorkerMissing) {
            notes.push(format!("试启动没有成功（{error}），只报预计等级。"));
        } else {
            notes.push("找不到 worker，试启动做不了，只报预计等级。".to_string());
        }
    }
    notes.push(net_basis_note(platform, net_basis));
    if input.config_unreadable {
        notes.push("全局配置文件读不出，最低等级按缺省值 L1 判断。".to_string());
    }
    notes.extend(aedebug_notes(&machine));
    if let Some(linux) = probe.linux.as_ref().filter(|_| platform == Platform::Linux) {
        notes.extend(linux_fallback_notes(linux));
    }
    if volumes_outcome.unchecked > 0 {
        notes.push(volumes::unchecked_volumes_reminder(
            volumes_outcome.unchecked,
        ));
    }

    findings.push(level_finding(
        &reported,
        basis,
        input.config.min_level,
        input.min_level_source,
        &notes,
    ));
    findings.extend(level_findings(platform, &reported, input.config.min_level));
    findings.extend(required_findings(
        platform,
        &reported,
        &machine,
        wer.as_ref(),
    ));
    findings.extend(trial_failure_findings(&trial, &volumes_outcome));
    if windows {
        findings.extend(windows_findings(&names, &machine, wer.as_ref()));
        if net_basis == Some(NetBasis::Filter) {
            findings.push(finding(
                codes::SANDBOX_NET_FILTER,
                FindingLevel::Info,
                "网络自检的结果是“依赖过滤平台”：N 成立，但机器上装了接管网络连接的软件（代理、部分 VPN 或安全软件）时可能失效"
                    .to_string(),
                None,
                None,
            ));
        }
        findings.extend(volume_findings(&volumes_outcome));
        // 程序目录或运行时目录在没有访问控制的卷上时，“授权不对”只是这件事的表现，
        // 它给的修法（运行 clairmap init）在这种卷上做不到：只留位置的那一条，把人指向“挪到 NTFS 卷”。
        if volumes_outcome.unprotected.iter().any(|item| {
            matches!(
                item.location,
                ProductLocation::Runtime | ProductLocation::Program
            )
        }) {
            findings.retain(|found| found.code != codes::SANDBOX_RUNTIME_ACL);
        }
    }

    let report = DoctorSandbox {
        expected: expected.assessment(),
        trial: trial
            .as_ref()
            .ok()
            .map(|outcome| outcome.level.assessment()),
        basis,
        min_level: input.config.min_level,
        min_level_source: input.min_level_source,
        net_basis,
        volumes: if windows {
            volume_checks(&volumes_outcome)
        } else {
            Vec::new()
        },
        volume_list_truncated: windows && volumes_outcome.plan.truncated,
        unprotected_locations: if windows {
            let mut found: Vec<ProductLocation> = volumes_outcome
                .unprotected
                .iter()
                .map(|item| item.location)
                .collect();
            found.dedup();
            found
        } else {
            Vec::new()
        },
        windows: windows
            .then(|| windows_probe(&probe, &machine, &names, wer.as_ref()))
            .flatten(),
        linux: (platform == Platform::Linux)
            .then(|| probe.linux.as_ref().map(linux_probe))
            .flatten(),
    };
    (findings, report)
}

/// 两次卷自检（规范第 3.8 节）：第一次已随试启动做完（`outcome.roots` 对应 `plan.product`），第二次查其余的根；
/// 第二次清单为空就不起，失败只算“有卷未能检查”。
fn run_volume_checks(
    paths: &ProductPaths<'_>,
    config: &SandboxConfig,
    probes: &SandboxProbes<'_>,
    outcome: &TrialOutcome,
    volumes_outcome: &mut VolumeOutcome,
) {
    let plan = &volumes_outcome.plan;
    let first = volumes::unprotected_locations(plan, &outcome.roots);
    let others = plan.others.len();
    let second = if others == 0 {
        None
    } else {
        (probes.trial)(paths, config, &volumes::probe_list(&plan.others))
            .ok()
            .map(|second| second.roots)
            .filter(|roots| roots.len() == others)
    };
    let (exposed, unchecked) = volumes::exposed_volumes(plan, second.as_deref());
    match first {
        Ok(found) => {
            volumes_outcome.unprotected = found;
            volumes_outcome.product_results = Some(outcome.roots.clone());
        }
        Err(volumes::ResultMismatch) => volumes_outcome.product_mismatch = true,
    }
    volumes_outcome.other_results = second;
    volumes_outcome.exposed = exposed;
    volumes_outcome.unchecked = unchecked;
}

/// 契约的缺失项 → 平台层的必备能力（只有八项必备能力有对应）。
fn capability_of(item: Missing) -> Option<Capability> {
    Some(match item {
        Missing::W => Capability::W,
        Missing::N => Capability::N,
        Missing::P => Capability::P,
        Missing::K => Capability::K,
        Missing::D => Capability::D,
        Missing::H => Capability::H,
        Missing::S => Capability::S,
        Missing::R => Capability::R,
        _ => return None,
    })
}

/// 缺失项的代号（契约里的小写文本，如 `w`、`f_read_wide`）。
fn missing_code(item: Missing) -> String {
    serde_json::to_value(item)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn level_name(level: SandboxLevel) -> &'static str {
    match level {
        SandboxLevel::L0 => "L0",
        SandboxLevel::L1 => "L1",
        SandboxLevel::L2 => "L2",
        SandboxLevel::L3 => "L3",
    }
}

fn finding(
    code: &str,
    level: FindingLevel,
    message: String,
    fix: Option<String>,
    path: Option<String>,
) -> DoctorFinding {
    DoctorFinding {
        code: code.to_string(),
        level,
        message,
        fix,
        path,
    }
}

const WORKER_MISSING_FIX: &str = "重新安装或解压完整的产品包：runtime 子目录应与 clairmap 在同一个目录里，worker 可执行文件在 runtime 子目录里";

/// 修复建议的公共部分：等级不够时只指向 doctor 与文档，不给降级命令（规范第 5.4 节）。
const LEVEL_FIX: &str = "按本次 doctor 的其他沙箱发现逐项处理；等级的判定规则与各缺失项的含义见 docs/specs/sandbox.md 第 5 节";

/// `SANDBOX_WORKER_MISSING`：缺的是程序目录下的 `runtime` 子目录，还是 `runtime` 子目录里的 worker 可执行文件。
/// `path` 是缺失的那一处（`runtime` 子目录，或 worker 可执行文件应在的位置）。
fn worker_missing_finding(dirs: &InstallDirs, layout: WorkerLayout) -> DoctorFinding {
    let (message, path) = if layout.runtime_dir {
        let exe = worker_exe(&dirs.runtime_dir);
        (
            format!(
                "runtime 子目录 {} 里缺少 worker 可执行文件 {}",
                dirs.runtime_dir.display(),
                crate::infra::sandbox::worker_file_name()
            ),
            exe,
        )
    } else {
        (
            format!(
                "程序目录 {} 下缺少 runtime 子目录 {}（worker 可执行文件在其中）",
                dirs.program_dir.display(),
                dirs.runtime_dir.display()
            ),
            dirs.runtime_dir.clone(),
        )
    };
    finding(
        codes::SANDBOX_WORKER_MISSING,
        FindingLevel::Error,
        format!("{message}：文件解析不可用（导入、查询等其他功能照常）"),
        Some(WORKER_MISSING_FIX.to_string()),
        Some(path.display().to_string()),
    )
}

/// 试启动或卷自检本身失败、解析因此会被拒绝的情形（决定 34）：各报一条 `SANDBOX_REQUIRED_MISSING`（error）。
/// 说明是固定文字加 [`TrialError`] 的固定文字（至多含保留的自检退出码），不含来自 worker 的字节，也不含路径。
///
/// - 第一次试启动：`WorkerFailed`、`ReadbackMismatch`、`ProbeFailed`、`Unsupported`；
/// - 第一次卷自检的结果项数不符、取不到产品位置所在的卷（Windows）。
///
/// 不在这里报的：`WorkerMissing`（`SANDBOX_WORKER_MISSING` 另报）；`NetCheckFailed`、`Confinement`（并进报告的等级后由
/// [`required_findings`] 逐项报）；第二次卷自检失败（只算“有卷未能检查”，写进 `SANDBOX_LEVEL` 的说明）。
fn trial_failure_findings(
    trial: &Result<TrialOutcome, TrialError>,
    volumes_outcome: &VolumeOutcome,
) -> Vec<DoctorFinding> {
    const UNAVAILABLE: &str =
        "解析会以 SANDBOX_UNAVAILABLE 拒绝：文件解析不可用，导入、查询等其他功能照常";
    let mut found = Vec::new();
    let mut push = |message: String, fix: &str| {
        found.push(finding(
            codes::SANDBOX_REQUIRED_MISSING,
            FindingLevel::Error,
            message,
            Some(fix.to_string()),
            None,
        ));
    };
    if let Err(error) = trial {
        match error {
            TrialError::Unsupported => push(
                format!("{error}：{UNAVAILABLE}"),
                "在 Windows 或 Linux 上进行文件解析；本平台的沙箱在后续版本提供",
            ),
            TrialError::WorkerFailed { .. } => push(
                format!("沙箱试启动没有成功（{error}）。{UNAVAILABLE}"),
                "重新安装或解压完整的产品包（worker 可执行文件可能损坏或与 clairmap 的版本不符）；仍不行时把本次 doctor 的输出交给技术支持",
            ),
            TrialError::ReadbackMismatch => push(
                format!("沙箱试启动没有成功（{error}）。{UNAVAILABLE}"),
                "检查是否有安全软件、调试或注入工具在改动新建的进程；排除后重新运行 clairmap doctor",
            ),
            TrialError::ProbeFailed => push(
                format!("卷自检没有做成（{error}）。{UNAVAILABLE}"),
                "检查是否有安全软件拦截了 worker；排除后重新运行 clairmap doctor",
            ),
            TrialError::WorkerMissing
            | TrialError::NetCheckFailed
            | TrialError::Confinement { .. } => {}
        }
    }
    if volumes_outcome.product_mismatch {
        push(
            format!("卷自检的答复与要检查的卷数不符。{UNAVAILABLE}"),
            "检查是否有安全软件拦截了 worker；排除后重新运行 clairmap doctor",
        );
    }
    if volumes_outcome.plan_failed {
        push(
            format!("取不到产品位置所在的卷，卷自检做不了。{UNAVAILABLE}"),
            "确认程序目录、数据目录、密钥目录所在的盘都可访问（网络驱动器已连上）后重新运行 clairmap doctor",
        );
    }
    found
}

/// `SANDBOX_RUNTIME_ACL`（Windows）。
///
/// “`runtime` 子目录可被当前用户之外的主体写入”不查、不提醒（规范第 2.3 节，用户 2026-12-02 决定）：
/// 别的本机主体能改写程序文件，是机器已经从别处被攻破的情形，不归本程序防。
fn runtime_dir_findings(
    windows: bool,
    runtime_sub: &Path,
    status: &RuntimeDirStatus,
) -> Vec<DoctorFinding> {
    let mut found = Vec::new();
    let shown = runtime_sub.display().to_string();
    if windows {
        let mut problems = Vec::new();
        let mut unreadable = false;
        for (observed, expected, problem) in [
            (
                &status.capability_read,
                true,
                "缺少运行时 capability 的读权限",
            ),
            (
                &status.restricted_read,
                true,
                "缺少 Users（或 Everyone）的读权限",
            ),
            (&status.granted_on_ancestor, false, "权限授在了上级目录上"),
        ] {
            match observed {
                Observed::Value(value) if *value == expected => {}
                Observed::Value(_) => problems.push(problem),
                Observed::Absent | Observed::Unreadable => unreadable = true,
            }
        }
        if unreadable {
            problems.push("授权读不出来");
        }
        if !problems.is_empty() {
            found.push(finding(
                codes::SANDBOX_RUNTIME_ACL,
                FindingLevel::Error,
                format!(
                    "runtime 子目录 {shown} 的授权不对：{}。解析会以 SANDBOX_UNAVAILABLE 拒绝",
                    problems.join("；")
                ),
                Some(
                    "运行 clairmap init 修复 runtime 子目录的授权（只授在 runtime 子目录上，不授在上级目录）；\
                     程序装在需要管理员权限才能修改的位置（如 Program Files）时，以管理员身份运行一次 clairmap init；\
                     doctor 只读回、不修改"
                        .to_string(),
                ),
                Some(shown),
            ));
        }
    }
    found
}

fn whitelist_finding(runtime_sub: &Path, issue: &WhitelistIssue) -> DoctorFinding {
    let (message, path) = match issue {
        WhitelistIssue::Overlap { location, path } => (
            format!(
                "白名单（runtime 子目录 {}）与{} {} 互相包含：worker 会读得到不该读的数据。解析会以 SANDBOX_UNAVAILABLE 拒绝",
                runtime_sub.display(),
                volumes::location_name(*location),
                path.display()
            ),
            path,
        ),
        WhitelistIssue::Link { path } => (
            format!(
                "白名单路径上的 {} 是符号链接、联接点或重解析点：授权可能落到别处。解析会以 SANDBOX_UNAVAILABLE 拒绝",
                path.display()
            ),
            path,
        ),
    };
    finding(
        codes::SANDBOX_WHITELIST_OVERLAP,
        FindingLevel::Error,
        message,
        Some(
            "把产品安装在与数据目录、密钥目录互不包含的位置，路径上不要经过符号链接或联接点；或用 --data-dir、--key-dir 把那两个目录挪开"
                .to_string(),
        ),
        Some(path.display().to_string()),
    )
}

/// `SANDBOX_LEVEL`（info）：等级、缺失项、生效的最低等级及其来源、判定依据，以及各项说明。
fn level_finding(
    reported: &LevelOutcome,
    basis: LevelBasis,
    min_level: SandboxLevel,
    source: MinLevelSource,
    notes: &[String],
) -> DoctorFinding {
    let missing: Vec<String> = reported
        .missing
        .iter()
        .map(|item| missing_code(*item))
        .collect();
    let mut message = format!(
        "沙箱等级 {}（依据：{}）；缺失项：{}；最低等级 {}（{}）。",
        level_name(reported.level),
        match basis {
            LevelBasis::Trial => "试启动",
            LevelBasis::Static => "静态探测",
        },
        if missing.is_empty() {
            "无".to_string()
        } else {
            missing.join("、")
        },
        level_name(min_level),
        match source {
            MinLevelSource::File => "来自全局配置文件",
            MinLevelSource::Default => "缺省值",
        }
    );
    for note in notes {
        let _ = write!(message, "{note}");
    }
    finding(
        codes::SANDBOX_LEVEL,
        FindingLevel::Info,
        message,
        None,
        None,
    )
}

/// `SANDBOX_DEGRADED`、`SANDBOX_BELOW_MINIMUM`、`SANDBOX_BELOW_L2`。
fn level_findings(
    platform: Platform,
    reported: &LevelOutcome,
    min_level: SandboxLevel,
) -> Vec<DoctorFinding> {
    let mut found = Vec::new();
    let level = level_name(reported.level);
    if reported.below_minimum {
        found.push(finding(
            codes::SANDBOX_BELOW_MINIMUM,
            FindingLevel::Error,
            format!(
                "沙箱等级 {level} 低于生效的最低等级 {}：文件解析会以 SANDBOX_UNAVAILABLE 拒绝（导入、查询等其他功能照常）",
                level_name(min_level)
            ),
            Some(LEVEL_FIX.to_string()),
            None,
        ));
    } else if reported.degraded {
        found.push(finding(
            codes::SANDBOX_DEGRADED,
            FindingLevel::Warning,
            format!(
                "沙箱等级 {level} 低于本平台能达到的最高等级 {}，但不低于最低等级：解析照常进行，每次解析提示一次",
                level_name(platform_max_level(platform))
            ),
            Some(LEVEL_FIX.to_string()),
            None,
        ));
    }
    match reported.level {
        SandboxLevel::L0 => found.push(finding(
            codes::SANDBOX_BELOW_L2,
            FindingLevel::Error,
            "沙箱等级 L0：有必备能力拿不到，解析进程的隔离不完整".to_string(),
            Some(LEVEL_FIX.to_string()),
            None,
        )),
        SandboxLevel::L1 => found.push(finding(
            codes::SANDBOX_BELOW_L2,
            FindingLevel::Warning,
            "沙箱等级 L1：没有 Landlock，只靠 seccomp 锁死，解析进程没有路径级的读权限边界".to_string(),
            Some(
                "换用支持 Landlock 的内核（5.13 起，且启动参数里的 LSM 列表包含 landlock）可以回到 L2".to_string(),
            ),
            None,
        )),
        SandboxLevel::L2 | SandboxLevel::L3 => {}
    }
    found
}

/// `SANDBOX_REQUIRED_MISSING`：每项拿不到的必备能力一条，说明按平台。
fn required_findings(
    platform: Platform,
    reported: &LevelOutcome,
    machine: &MachineDumpConfig,
    wer: Option<&WerStatus>,
) -> Vec<DoctorFinding> {
    reported
        .missing
        .iter()
        .filter(|item| capability_of(**item).is_some())
        .map(|item| {
            let (message, fix) = required_text(platform, *item, machine, wer);
            finding(
                codes::SANDBOX_REQUIRED_MISSING,
                FindingLevel::Error,
                message,
                Some(fix),
                None,
            )
        })
        .collect()
}

fn required_text(
    platform: Platform,
    item: Missing,
    machine: &MachineDumpConfig,
    wer: Option<&WerStatus>,
) -> (String, String) {
    let code = missing_code(item);
    let generic_fix = || LEVEL_FIX.to_string();
    let windows = platform == Platform::Windows;
    match (windows, item) {
        (true, Missing::D) => {
            let mut causes = Vec::new();
            match wer {
                Some(Ok(list)) if list.iter().all(|(_, present)| *present) && !list.is_empty() => {}
                Some(Ok(_)) => causes.push("当前用户缺少 worker 的 WER 排除登记"),
                _ => causes.push("读不出当前用户的 WER 排除登记"),
            }
            if machine.local_dumps_global.is(&true)
                || machine
                    .local_dumps_per_exe
                    .iter()
                    .any(|(_, on)| on.is(&true))
            {
                causes.push("开启了机器级本地转储（LocalDumps，全局或针对 worker 文件名）");
            }
            if [&machine.aedebug_64, &machine.aedebug_32]
                .iter()
                .any(|observed| auto_debugger(observed))
            {
                causes.push("登记了自动启动的事后调试器（AeDebug）");
            }
            let unreadable = matches!(machine.local_dumps_global, Observed::Unreadable)
                || machine
                    .local_dumps_per_exe
                    .iter()
                    .any(|(_, on)| matches!(on, Observed::Unreadable))
                || matches!(machine.aedebug_64, Observed::Unreadable)
                || matches!(machine.aedebug_32, Observed::Unreadable);
            if unreadable {
                causes.push("机器级转储设置读不出来");
            }
            if causes.is_empty() {
                causes.push("转储保护没有生效");
            }
            (
                format!(
                    "必备能力 {code}（转储）拿不到：{}。worker 崩溃时它的内存可能被写进转储文件",
                    causes.join("；")
                ),
                "缺 WER 排除登记：下次解析会自动补登记，也可运行 clairmap init；本地转储与自动启动的事后调试器要由管理员关闭\
                 （HKLM 下的 Windows Error Reporting\\LocalDumps 与 AeDebug 的 Auto）"
                    .to_string(),
            )
        }
        (true, Missing::W | Missing::N | Missing::S) => (
            format!(
                "必备能力 {code} 拿不到：探测不到 LPAC、取不到 lowbox 接口（NtCreateLowBoxToken），建不出受限令牌派生的 lowbox 令牌{}",
                if item == Missing::N {
                    "，或 worker 的网络自检没有通过"
                } else {
                    ""
                }
            ),
            generic_fix(),
        ),
        (true, _) => (
            format!("必备能力 {code} 拿不到：作业对象、进程属性或启动卫生措施施加或读回不过"),
            generic_fix(),
        ),
        (false, Missing::W | Missing::P | Missing::K | Missing::S) => (
            format!(
                "必备能力 {code} 拿不到：seccomp 或线程同步不可用，或外部读回看不到 worker 的过滤器"
            ),
            generic_fix(),
        ),
        (false, Missing::N) => (
            format!(
                "必备能力 {code}（网络）拿不到：seccomp 不可用，或 worker 的网络自检没有通过（网络只由 seccomp 保证）"
            ),
            generic_fix(),
        ),
        (false, Missing::D) => (
            format!("必备能力 {code}（转储）拿不到：外部读回看不到 worker 不可转储"),
            generic_fix(),
        ),
        (false, Missing::H) => (
            format!("必备能力 {code}（启动卫生）拿不到：核心自身不能设为不可转储"),
            generic_fix(),
        ),
        (false, _) => (
            format!("必备能力 {code} 拿不到：本平台没有对应的沙箱机制或施加不了"),
            generic_fix(),
        ),
    }
}

/// `Debugger` 非空且 `Auto` 为 1。
fn auto_debugger(observed: &Observed<AeDebug>) -> bool {
    observed
        .value()
        .is_some_and(|aedebug| aedebug.debugger_set && aedebug.auto)
}

/// Windows 专有：`SANDBOX_WER_EXCLUSION_MISSING`、`SANDBOX_POSTMORTEM_DEBUGGER`、`SANDBOX_WER_POLICY`。
fn windows_findings(
    names: &[&str],
    machine: &MachineDumpConfig,
    wer: Option<&WerStatus>,
) -> Vec<DoctorFinding> {
    let mut found = Vec::new();
    let wer_fix =
        "下次解析会自动补登记，也可运行 clairmap init（只写当前用户的 HKCU，不需要管理员）";
    match wer {
        Some(Ok(list)) => {
            let absent: Vec<&str> = names
                .iter()
                .copied()
                .filter(|name| !list.iter().any(|(got, present)| got == name && *present))
                .collect();
            if !absent.is_empty() {
                found.push(finding(
                    codes::SANDBOX_WER_EXCLUSION_MISSING,
                    FindingLevel::Error,
                    format!(
                        "当前用户缺少 {} 的 WER 排除登记：D 拿不到。doctor 只读，不补登记",
                        absent.join("、")
                    ),
                    Some(wer_fix.to_string()),
                    None,
                ));
            }
        }
        Some(Err(_)) => found.push(finding(
            codes::SANDBOX_WER_EXCLUSION_MISSING,
            FindingLevel::Error,
            "读不出当前用户的 WER 排除登记：按缺失处理，D 拿不到。doctor 只读，不补登记"
                .to_string(),
            Some(wer_fix.to_string()),
            None,
        )),
        None => {}
    }
    for (observed, which, key) in [
        (
            &machine.aedebug_64,
            "64 位",
            r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\AeDebug",
        ),
        (
            &machine.aedebug_32,
            "32 位",
            r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows NT\CurrentVersion\AeDebug",
        ),
    ] {
        if auto_debugger(observed) {
            found.push(finding(
                codes::SANDBOX_POSTMORTEM_DEBUGGER,
                FindingLevel::Error,
                format!(
                    "{which}的 AeDebug 登记了自动启动的事后调试器：worker 崩溃时调试器会被拉起并拿到它的内存，D 拿不到"
                ),
                Some(format!(
                    "由管理员把 {key} 的 Auto 改为 0，或删除其中的 Debugger"
                )),
                None,
            ));
        }
    }
    if machine.wer_policy_present.is(&true) {
        found.push(finding(
            codes::SANDBOX_WER_POLICY,
            FindingLevel::Warning,
            r"存在 WER 的组策略键（HKLM\SOFTWARE\Policies\Microsoft\Windows\Windows Error Reporting）：只报告，不改变等级（组策略对 WER 的作用未验证）"
                .to_string(),
            Some(
                "确认组策略没有开启本地转储或崩溃数据收集；确认无误可以忽略这条".to_string(),
            ),
            None,
        ));
    }
    found
}

/// 卷的发现（只在 Windows）：`SANDBOX_NOACL_VOLUME`（每卷一条）、`SANDBOX_LOCATION_NOACL`（每处位置一条）、
/// `SANDBOX_VOLUME_LIST_TRUNCATED`。两个卷编码都是 warning：`doctor` 不因它们失败。
fn volume_findings(outcome: &VolumeOutcome) -> Vec<DoctorFinding> {
    let mut found = Vec::new();
    for item in &outcome.unprotected {
        found.push(finding(
            codes::SANDBOX_LOCATION_NOACL,
            FindingLevel::Warning,
            volumes::unprotected_location_message(item),
            Some(volumes::unprotected_location_fix(item.location).to_string()),
            Some(item.path.display().to_string()),
        ));
    }
    for volume in &outcome.exposed {
        found.push(finding(
            codes::SANDBOX_NOACL_VOLUME,
            FindingLevel::Warning,
            volumes::exposed_volume_reminder(
                Path::new(&volume.root),
                volume.file_system.as_deref(),
            ),
            Some("解析前先弹出这块盘；不弹出也能照常解析".to_string()),
            Some(volume.root.clone()),
        ));
    }
    if outcome.plan.truncated {
        found.push(finding(
            codes::SANDBOX_VOLUME_LIST_TRUNCATED,
            FindingLevel::Info,
            format!(
                "要检查的根目录超过 {} 项（或本机的卷列不出来），超出的部分没有检查",
                volumes::MAX_ROOTS
            ),
            Some("卸下不用的卷或挂载点后重新运行 clairmap doctor".to_string()),
            None,
        ));
    }
    found
}

/// 卷自检的逐项结果：产品位置所在卷的根（第一次自检）与其余的根（第二次自检，没有答复的记 `error`）。
/// 试启动失败（第一次自检没有做）时为空。
fn volume_checks(outcome: &VolumeOutcome) -> Vec<VolumeCheck> {
    let Some(product) = outcome.product_results.as_ref() else {
        return Vec::new();
    };
    let mut checks: Vec<VolumeCheck> = outcome
        .plan
        .product
        .iter()
        .zip(product)
        .map(|(root, access)| VolumeCheck {
            root: root.root.to_string_lossy().into_owned(),
            file_system: root.file_system.clone(),
            persistent_acls: root.persistent_acls,
            access: *access,
            locations: root
                .locations
                .iter()
                .map(|(location, _)| *location)
                .collect(),
        })
        .collect();
    for (index, root) in outcome.plan.others.iter().enumerate() {
        let access = outcome
            .other_results
            .as_ref()
            .and_then(|results| results.get(index).copied())
            .unwrap_or(RootAccess::Error);
        checks.push(VolumeCheck {
            root: root.root.to_string_lossy().into_owned(),
            file_system: root.file_system.clone(),
            persistent_acls: root.persistent_acls,
            access,
            locations: Vec::new(),
        });
    }
    checks
}

/// N 的依据的说明（规范第 15.2 节）。
fn net_basis_note(platform: Platform, net_basis: Option<NetBasis>) -> String {
    match (platform, net_basis) {
        (_, Some(NetBasis::Driver)) => "N 的依据：建网络端点即被拒（驱动拒绝）。".to_string(),
        (_, Some(NetBasis::Filter)) => {
            "N 的依据：端点建得出来，连接被系统过滤平台拒绝（依赖过滤平台）。".to_string()
        }
        (Platform::Linux, _) => {
            "N 的依据：只由 seccomp 保证；Landlock 网络规则可被 MPTCP 绕过，不计入 N。".to_string()
        }
        (Platform::Windows, None) => "N 的依据要试启动成功才知道。".to_string(),
        _ => String::new(),
    }
}

/// `AeDebug` 登记了调试器但 `Auto` 不为 1：不单列编码，只在 `SANDBOX_LEVEL` 的依据里说明（规范第 15.2 节）。
fn aedebug_notes(machine: &MachineDumpConfig) -> Vec<String> {
    [
        (&machine.aedebug_64, "64 位"),
        (&machine.aedebug_32, "32 位"),
    ]
    .into_iter()
    .filter(|(observed, _)| {
        observed
            .value()
            .is_some_and(|aedebug| aedebug.debugger_set && !aedebug.auto)
    })
    .map(|(_, which)| {
        format!("{which}的 AeDebug 登记了事后调试器但没有设为自动启动（Auto 不为 1），不影响等级。")
    })
    .collect()
}

/// Linux 走了退路的项：不是缺失，只在 `SANDBOX_LEVEL` 的依据里说明（规范第 15.2 节）。
fn linux_fallback_notes(linux: &clairmap_platform::sandbox::LinuxProbe) -> Vec<String> {
    let mut notes = Vec::new();
    if !linux.seccomp_kill_process.is(&true) {
        notes.push("没有 seccomp 的“终止进程”动作，违规时改用陷入（退路，不算缺失）。".to_string());
    }
    if !linux.close_range.is(&true) {
        notes.push("没有 close_range，改为逐个关闭文件描述符（退路，不算缺失）。".to_string());
    }
    if !linux.data_rlimit_covers_mmap.is(&true) {
        notes.push("数据段限额不管 mmap，内存上限改用地址空间限额（退路，不算缺失）。".to_string());
    }
    notes
}

/// Windows 的静态探测项（契约的 `WindowsSandboxProbe`）。探测结果里没有 Windows 部分时为 `None`。
fn windows_probe(
    probe: &CapabilityProbe,
    machine: &MachineDumpConfig,
    names: &[&str],
    wer: Option<&WerStatus>,
) -> Option<WindowsSandboxProbe> {
    let windows = probe.windows.as_ref()?;
    let debugger = |observed: &Observed<AeDebug>| match observed.value() {
        Some(aedebug) if aedebug.debugger_set && aedebug.auto => DebuggerState::AutoStart,
        Some(aedebug) if aedebug.debugger_set => DebuggerState::Registered,
        _ => DebuggerState::None,
    };
    Some(WindowsSandboxProbe {
        lpac: windows.lpac.is(&true),
        lowbox_api: windows.lowbox_api.is(&true),
        capability_sid_route: match windows.derive_capability_api {
            Observed::Value(true) => Some(CapabilitySidRoute::System),
            Observed::Value(false) => Some(CapabilitySidRoute::Manual),
            Observed::Absent | Observed::Unreadable => None,
        },
        // 契约里这一项必填；读不到时按 1703 起的双值形式填（它只决定施加方式，不影响等级）。
        mitigation_form: match windows.mitigation_form {
            Observed::Value(form) => crate::infra::sandbox::mitigation_form(form),
            Observed::Absent | Observed::Unreadable => {
                clairmap_contracts::system::MitigationForm::Dual
            }
        },
        // 读不出登记时各项记为未登记（同样按缺失处理，SANDBOX_WER_EXCLUSION_MISSING 另有说明）。
        wer_exclusions: names
            .iter()
            .map(|name| WerExclusionState {
                name: (*name).to_string(),
                registered: matches!(wer, Some(Ok(list)) if list.iter().any(|(got, present)| got == name && *present)),
            })
            .collect(),
        local_dumps_global: machine.local_dumps_global.is(&true),
        local_dumps_worker: machine
            .local_dumps_per_exe
            .iter()
            .any(|(_, on)| on.is(&true)),
        postmortem_debugger_64: debugger(&machine.aedebug_64),
        postmortem_debugger_32: debugger(&machine.aedebug_32),
        wer_policy: machine.wer_policy_present.is(&true),
        admin_group_enabled: windows.admin_enabled.is(&true),
    })
}

/// Linux 的静态探测项（契约的 `LinuxSandboxProbe`）。读不到的布尔项记 `false`，只报告的系统设置读不到时不出现。
fn linux_probe(linux: &clairmap_platform::sandbox::LinuxProbe) -> LinuxSandboxProbe {
    LinuxSandboxProbe {
        seccomp: linux.seccomp.is(&true),
        seccomp_tsync: linux.seccomp_tsync.is(&true),
        kill_process_action: linux.seccomp_kill_process.is(&true),
        landlock_abi: linux.landlock_abi.value().copied().unwrap_or(0),
        landlock_restrict_all_threads: linux.landlock_all_threads.is(&true),
        landlock_net: linux.landlock_net.is(&true),
        landlock_scope: linux.landlock_scope.is(&true),
        data_rlimit_covers_mmap: linux.data_rlimit_covers_mmap.is(&true),
        close_range: linux.close_range.is(&true),
        pidfd: linux.pidfd.is(&true),
        status_no_new_privs: linux.status_no_new_privs_field.is(&true),
        status_seccomp_filters: linux.status_seccomp_filters_field.is(&true),
        core_nondumpable: linux.core_nondumpable.is(&true),
        cgroup: linux.cgroup_memory.is(&true),
        suid_dumpable: linux.suid_dumpable.value().copied(),
        core_pattern: linux.core_pattern.value().map(|pattern| match pattern {
            CorePattern::File => CorePatternKind::File,
            CorePattern::Pipe => CorePatternKind::Pipe,
        }),
        ping_group_range: linux
            .ping_group_range
            .value()
            .map(|(low, high)| [*low, *high]),
        io_uring_disabled: linux.io_uring_disabled.value().copied(),
        tcp_fastopen: linux.tcp_fastopen.value().copied(),
        mptcp_enabled: linux.mptcp_enabled.value().copied(),
    }
}

#[cfg(test)]
#[path = "sandbox_tests.rs"]
mod tests;
