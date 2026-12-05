//! 等级判定（docs/specs/sandbox.md 第 5 节；轨道 BR-2 实现）。
//!
//! [`judge`] 是“观察到的能力 → 等级”的纯函数：不做任何探测与 I/O，输入全部是平台层门面给出的纯数据
//! （[`CapabilityProbe`]、[`Readback`]、[`MachineDumpConfig`]、WER 排除登记的读回）加上 worker 的 `hello` 自报与最低等级。
//! 同一个函数算三种等级（规范第 5.3 节）：
//!
//! - 预计等级：`doctor` 与消费运行开始时，只有静态探测与机器级设置（`readback`、`hello` 都是 `None`）；
//! - 试启动等级：`doctor` 用 `selfcheck` 种类试启动后的外部读回与 `hello`；
//! - 实际等级：每个 worker 经外部读回之后，用核心施加成功且读回一致的措施，加上 `hello` 报告的 Landlock 部分。
//!
//! 规范第 5.2 节的规则（第一条命中即返回）：任一必备能力为假 → L0；F 无 → L0；F 仅锁死 → Linux 且可锁死的种类 L1，否则 L0；
//! F 宽 → L2；F 严格 → Linux L2（M1 不提供 L3），其他平台加固项（只记录项除外）没有缺失时 L3、有缺失时 L2。
//! 不可能的组合（如 Windows 的仅锁死）返回 L0；`missing` 总是列出全部缺失项。
//!
//! 实现分两步：
//!
//! 1. [`assess`] 把原始观察换算成第 5.2 节的抽象输入（[`Cells`]：平台、八项必备能力、F 的档位、缺失的加固项、
//!    种类是否可锁死），同时核对外部读回是否与核心施加的措施一致、取出 N 的依据；
//! 2. [`classify`] 是第 5.2 节的规则本身，只看 [`Cells`]。
//!
//! 换算的约定（规范第 3.1、3.6、3.7、4.1、4.4、4.10 节）：
//!
//! - 读不到（[`Observed::Unreadable`]）一律按拿不到；“本机没有这一项”（[`Observed::Absent`]）按各字段的说明处理。
//! - 外部读回的某项不符：对应能力记缺失；只有核心本来施加了这项措施（静态探测可用、启动没报缺失）时才算读回不一致。
//! - 第 5.4 节的拒绝、降级与继续不在本文件判定：调用方据 [`LevelOutcome`] 的 `below_minimum`（拒绝）、`degraded`（提示）、
//!   `readback_consistent`（终止该 worker，不受最低等级影响）组合。网络自检不过时 worker 不发 `hello`，调用方按
//!   `AbortCause::NetCheckFailed` 中止，最低等级为 L0 也一样（本函数只记 `n` 缺失）。

use std::collections::BTreeSet;

use clairmap_contracts::config::SandboxLevel;
use clairmap_contracts::system::LevelAssessment;
use clairmap_contracts::worker::{Hello, Missing, NetBasis, NetCheck, SelfApplied};
use clairmap_platform::sandbox::{
    Capability, CapabilityProbe, HardeningCheck, LinuxProbe, LinuxReadback, MachineDumpConfig,
    Mitigation, MitigationForm, Observed, Platform, Readback, WindowsProbe, WindowsReadback,
};
use clairmap_platform::seccomp_rules::FILTER_LAYERS;

/// 等级判定的输入（规范第 5.2 节的 `platform`、`required`、`f`、`hardening_missing`、`kind_lockable`，在这里以“原始观察”的形式给出，
/// 由 [`judge`] 换算成能力集合）。全部是借用的纯数据，构造它不做任何 I/O。
#[derive(Debug, Clone, Copy)]
pub(crate) struct LevelInput<'a> {
    /// 本进程所在的平台（`Platform::current()`）；表驱动测试可以给别的平台。
    pub(crate) platform: Platform,
    /// 静态能力探测（`clairmap_platform::sandbox::probe`，规范第 4.11 节）：`doctor` 与每次消费运行开始时各取一次。
    /// Linux 的“核心自身不可转储”（H）也在这里（`LinuxProbe::core_nondumpable`）。
    pub(crate) probe: &'a CapabilityProbe,
    /// 机器级的转储配置（`machine_dump_config`，规范第 3.6 节）：全局或针对 worker 文件名的 `LocalDumps`、
    /// 64 位或 32 位 `AeDebug` 的自动启动调试器，任一存在即 D 拿不到。非 Windows 各项为 `Absent`。
    pub(crate) machine_dump: &'a MachineDumpConfig,
    /// 当前用户的 WER 排除登记（`wer_exclusion_status` 的结果，每个 worker 文件名一项，规范第 15.1 节）：
    /// `Value` 为读到的登记表，任一为 `false` 即 D 拿不到；`Unreadable` 为读取失败（同样按 D 拿不到）；
    /// `Absent` 为非 Windows（没有这一项）。消费运行开始时缺失会先自动补登记，这里给的是补登记之后再读回的结果。
    pub(crate) wer_exclusions: Observed<&'a [(String, bool)]>,
    /// 该 worker 的外部读回（`Sandboxed::readback`，规范第 4.10 节）；算预计等级时为 `None`。
    /// 两部分都是 `None` 的读回（测试用的不施加沙箱的启动函数）一律判 L0。
    pub(crate) readback: Option<&'a Readback>,
    /// worker 的 `hello` 自报（已按 Schema 与身份字段校验）：`self_applied`、`landlock_abi` 决定 Linux 的 F 严格（Landlock）
    /// 还是仅锁死；`net_check` 决定 N 的依据（[`LevelOutcome::net_basis`]）。算预计等级时为 `None`。
    pub(crate) hello: Option<&'a Hello>,
    /// 启动时施加失败而拿不到的必备能力（`LaunchError::Confinement` 的 `missing`）；没有启动或启动成功时为空。
    pub(crate) launch_missing: &'a [Capability],
    /// worker 在 `hello` 之前以保留退出码 `exit_code::NET_CHECK_FAILED` 退出（规范第 8.9 节）：记 `n` 缺失。
    pub(crate) net_check_failed: bool,
    /// 该 worker 种类按种类关闭的缓解策略（Windows，`LaunchSpec::mitigations_off`）：没有读回时（预计等级）据此记加固项缺失；
    /// 有读回时以读回里的 `HardeningCheck::applied` 为准。
    pub(crate) mitigations_off: &'a [Mitigation],
    /// 该 worker 种类是否声明“可预加载后锁死”（规范第 5.2 节 `kind_lockable`）：没有 Landlock 的 Linux 上决定 L1 还是 L0。
    pub(crate) kind_lockable: bool,
    /// 生效的最低等级（`sandbox.min_level`，只认全局配置文件，缺省 L1）：只用来算 [`LevelOutcome::below_minimum`]，
    /// 不影响施加的措施（实际施加的永远是本机拿得到的最高等级）。
    pub(crate) min_level: SandboxLevel,
}

/// 等级判定的结果（规范第 5.2 节的输出，加上调用方要用的三个派生判断）。只含枚举与布尔，可以进审计 detail、
/// 尝试记录、结果数据与 `doctor` 报告。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LevelOutcome {
    /// 等级 L0–L3。
    pub(crate) level: SandboxLevel,
    /// 全部缺失项，按 [`Missing`] 的声明顺序排列、去重：必备能力（`w`…`r`）、F 的档位（`f_read_wide`、`f_lock_only`、`f_none`）、
    /// 加固项（含只记录的 `cgroup`、`pidfd`、`landlock_net`、`landlock_scope`）。不只列决定等级的那一项。
    pub(crate) missing: Vec<Missing>,
    /// 是否降级：等级低于本平台在 M1 能达到的最高等级（Windows L3、Linux L2；其余平台恒为真）。
    /// 进结果数据的 `degraded` 与审计 done 事件；为真时消费运行给一条提示（规范第 5.4 节）。
    pub(crate) degraded: bool,
    /// 等级低于输入的最低等级：预计等级如此则以 `sandbox_unavailable` 中止运行；`doctor` 报 `SANDBOX_BELOW_MINIMUM`。
    pub(crate) below_minimum: bool,
    /// N 的依据（规范第 3.1 节）：有 `hello` 时由 `hello.net_check` 得出（`driver`、`filter`、`seccomp`）；预计等级为 `None`。
    pub(crate) net_basis: Option<NetBasis>,
    /// 外部读回与核心施加的措施一致（规范第 4.10 节）。为假时该 worker 立即终止，按 `sandbox_unavailable` 处理，
    /// **不受最低等级影响**；必备项读不到（`Unreadable`）同样算不一致。没有读回（预计等级）时为真。
    pub(crate) readback_consistent: bool,
}

impl LevelOutcome {
    /// 契约里的等级与缺失项（`doctor` 报告、结果数据）。
    pub(crate) fn assessment(&self) -> LevelAssessment {
        LevelAssessment {
            level: self.level,
            missing: self.missing.clone(),
        }
    }
}

/// 必备能力的缺失项代号，按声明顺序。
const REQUIRED: [Missing; 8] = [
    Missing::W,
    Missing::N,
    Missing::P,
    Missing::K,
    Missing::D,
    Missing::H,
    Missing::S,
    Missing::R,
];

/// Linux 上全靠 seccomp 拿到的必备能力（规范第 4.4 节机制表）：seccomp 或线程同步不可用、读回看不到过滤器时一并缺失。
/// H 靠核心构造的环境与核心不可转储，R 靠 rlimit 与核心墙钟，都不靠 seccomp。
const SECCOMP_BASED: [Missing; 6] = [
    Missing::W,
    Missing::N,
    Missing::P,
    Missing::K,
    Missing::D,
    Missing::S,
];

/// lowbox 令牌提供的必备能力（规范第 4.1 节：取不到 `NtCreateLowBoxToken` 或建不出受限令牌派生的 lowbox 令牌时 `w`、`n`、`s` 缺失）。
const LOWBOX_BASED: [Missing; 3] = [Missing::W, Missing::N, Missing::S];

/// Windows 的全部加固项代号（规范第 3.7 节），读回缺了某一项时按缺失记。
const WINDOWS_HARDENING: [Missing; 14] = [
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
    Missing::Cet,
    Missing::ProcDacl,
    Missing::JobDie,
    Missing::ErrorMode,
];

/// 作业界面限制全部打开的位掩码（`JOB_OBJECT_UILIMIT_HANDLES` 到 `JOB_OBJECT_UILIMIT_EXITWINDOWS` 共 8 位，规范第 3.5 节）。
const JOB_UI_LIMIT_ALL: u32 = 0x0000_00FF;

/// 作业活动进程数上限的期望值（规范第 4.1 节 P）。
const JOB_ACTIVE_PROCESSES: u32 = 1;

/// `/proc/<pid>/status` 的 `Seccomp` 字段为过滤模式时的值（规范第 4.10 节）。
const SECCOMP_MODE_FILTER: u8 = 2;

/// F 的四档（规范第 3.1 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum FTier {
    /// 严格：只读得到白名单。
    Strict,
    /// 宽：读得到操作系统向全部应用包开放的系统级位置（M1 的各平台都不会落在这一档）。
    Wide,
    /// 仅锁死：没有路径级访问控制，锁死后拒绝一切按路径的调用（只在 Linux L1）。
    LockOnly,
    /// 无：以上都做不到。
    NoBoundary,
}

impl FTier {
    /// 这一档对应的缺失项代号；严格没有缺失。
    const fn missing(self) -> Option<Missing> {
        match self {
            Self::Strict => None,
            Self::Wide => Some(Missing::FReadWide),
            Self::LockOnly => Some(Missing::FLockOnly),
            Self::NoBoundary => Some(Missing::FNone),
        }
    }
}

/// 第 5.2 节的抽象输入（“能力集合”）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Cells {
    platform: Platform,
    /// W、N、P、K、D、H、S、R 各一个布尔值，次序同 [`REQUIRED`]；`true` 为拿到。
    required: [bool; 8],
    f: FTier,
    /// 缺失的加固项代号（含只记录的项）。只收加固项：必备能力与 F 的代号在这里被忽略。
    hardening_missing: BTreeSet<Missing>,
    kind_lockable: bool,
}

/// 是否是加固项代号（不是必备能力，也不是 F 的档位）。
const fn is_hardening(item: Missing) -> bool {
    !item.is_required()
        && !matches!(
            item,
            Missing::FReadWide | Missing::FLockOnly | Missing::FNone
        )
}

/// 规范第 5.2 节的规则：能力集合 → 等级与有序的缺失项。纯函数。
fn classify(cells: &Cells) -> (SandboxLevel, Vec<Missing>) {
    let mut missing = BTreeSet::new();
    for (item, held) in REQUIRED.iter().zip(cells.required) {
        if !held {
            missing.insert(*item);
        }
    }
    missing.extend(cells.f.missing());
    missing.extend(
        cells
            .hardening_missing
            .iter()
            .copied()
            .filter(|item| is_hardening(*item)),
    );
    (level_of(cells), missing.into_iter().collect())
}

/// 第 5.2 节的五条规则，按顺序，第一条命中即返回。
fn level_of(cells: &Cells) -> SandboxLevel {
    // 规则 1：任一必备能力为假。
    if cells.required.contains(&false) {
        return SandboxLevel::L0;
    }
    match cells.f {
        // 规则 2。
        FTier::NoBoundary => SandboxLevel::L0,
        // 规则 3：只有 Linux 提供 L1（Windows、macOS 不提供，规范第 4.1、4.9 节）。
        FTier::LockOnly => {
            if cells.platform == Platform::Linux && cells.kind_lockable {
                SandboxLevel::L1
            } else {
                SandboxLevel::L0
            }
        }
        // 规则 4：F 宽只留给 macOS 的退路（规范第 3.1 节）。Windows 的 F 宽就是普通 AppContainer，不计任何等级（第 4.1 节）；
        // Linux 只有严格与仅锁死。这两处是“该平台上不可能出现的组合”，返回 L0。
        FTier::Wide => {
            if cells.platform == Platform::MacOs {
                SandboxLevel::L2
            } else {
                SandboxLevel::L0
            }
        }
        // 规则 5。
        FTier::Strict => match cells.platform {
            Platform::Linux => SandboxLevel::L2,
            Platform::Windows | Platform::MacOs => {
                let hardening_short = cells
                    .hardening_missing
                    .iter()
                    .any(|item| is_hardening(*item) && !item.is_record_only());
                if hardening_short {
                    SandboxLevel::L2
                } else {
                    SandboxLevel::L3
                }
            }
            // 其他 Unix 没有任何沙箱机制。
            Platform::Other => SandboxLevel::L0,
        },
    }
}

/// 换算过程中的累计：拿到的必备能力、缺失的加固项、读回是否一致。
struct Tally {
    required: [bool; 8],
    hardening_missing: BTreeSet<Missing>,
    consistent: bool,
}

impl Tally {
    fn new() -> Self {
        Self {
            required: [true; 8],
            hardening_missing: BTreeSet::new(),
            consistent: true,
        }
    }

    /// 某项必备能力拿不到。
    fn lose(&mut self, item: Missing) {
        if let Some(index) = REQUIRED.iter().position(|required| *required == item) {
            self.required[index] = false;
        }
    }

    fn lose_all(&mut self, items: &[Missing]) {
        for item in items {
            self.lose(*item);
        }
    }

    /// 某个加固项缺失。
    fn harden_missing(&mut self, item: Missing) {
        self.hardening_missing.insert(item);
    }

    /// 一项外部读回的核对：不符时 `items` 记缺失；`applied`（核心本来施加了这项措施）时同时记读回不一致。
    fn check(&mut self, ok: bool, applied: bool, items: &[Missing]) {
        if !ok {
            self.lose_all(items);
            if applied {
                self.consistent = false;
            }
        }
    }

    /// 一个加固项的读回（`HardeningCheck` 的四条规则）。
    fn hardening(&mut self, item: Missing, check: &HardeningCheck) {
        match (check.applied, check.observed) {
            // 系统不支持这一项（如旧系统上的 CET）：不算缺失。
            (_, Observed::Absent) | (true, Observed::Value(true)) => {}
            // 按种类关闭，或核心施加失败：记缺失，照常运行。
            (false, _) => self.harden_missing(item),
            // 施加了却读回未生效或读不到：读回不一致。
            (true, Observed::Value(false) | Observed::Unreadable) => {
                self.harden_missing(item);
                self.consistent = false;
            }
        }
    }

    /// 读回里没有本平台的那一部分：没有施加任何沙箱（测试用的启动函数，两部分都是 `None`）判 L0；
    /// 只有别的平台的那一部分是不可能的组合，同样判 L0，并记读回不一致。
    fn unconfined(&mut self, readback: &Readback) {
        self.lose_all(&REQUIRED);
        if readback.windows.is_some() || readback.linux.is_some() {
            self.consistent = false;
        }
    }

    fn into_cells(self, platform: Platform, f: FTier, kind_lockable: bool) -> Cells {
        Cells {
            platform,
            required: self.required,
            f,
            hardening_missing: self.hardening_missing,
            kind_lockable,
        }
    }
}

/// 换算的结果。
struct Assessment {
    cells: Cells,
    net_basis: Option<NetBasis>,
    consistent: bool,
}

/// 契约的缺失项代号。
const fn capability_missing(capability: Capability) -> Missing {
    match capability {
        Capability::W => Missing::W,
        Capability::N => Missing::N,
        Capability::P => Missing::P,
        Capability::K => Missing::K,
        Capability::D => Missing::D,
        Capability::H => Missing::H,
        Capability::S => Missing::S,
        Capability::R => Missing::R,
    }
}

/// 缓解策略的缺失项代号。
const fn mitigation_missing(mitigation: Mitigation) -> Missing {
    match mitigation {
        Mitigation::Win32k => Missing::Win32k,
        Mitigation::DynamicCode => Missing::DynamicCode,
        Mitigation::StrictHandle => Missing::StrictHandle,
        Mitigation::ExtensionPoint => Missing::ExtensionPoint,
        Mitigation::Font => Missing::Font,
        Mitigation::ImageRemote => Missing::ImageRemote,
        Mitigation::ImageLowIl => Missing::ImageLowIl,
        Mitigation::Aslr => Missing::Aslr,
        Mitigation::HeapTerminate => Missing::HeapTerminate,
        Mitigation::Cfg => Missing::Cfg,
        Mitigation::Cet => Missing::Cet,
    }
}

/// N 的依据；自检结果与平台对不上（不可能的组合）时为 `None`。
const fn net_basis_on(platform: Platform, check: NetCheck) -> Option<NetBasis> {
    match (platform, check) {
        (Platform::Windows, NetCheck::AfdEndpointDenied | NetCheck::AfdConnectDenied)
        | (Platform::Linux, NetCheck::SocketDenied) => Some(check.net_basis()),
        _ => None,
    }
}

/// 等级判定（规范第 5.2 节）：纯函数，不做任何探测与 I/O，不 panic。
///
/// 唯一取的进程状态是 Linux 读回核对 `PPid` 用的本进程号（`std::process::id()`，进程内恒定，不是 I/O）。
pub(crate) fn judge(input: &LevelInput<'_>) -> LevelOutcome {
    let assessment = assess(input);
    let (level, missing) = classify(&assessment.cells);
    let max = super::platform_max_level(input.platform);
    LevelOutcome {
        level,
        missing,
        degraded: max == SandboxLevel::L0 || level < max,
        below_minimum: level < input.min_level,
        net_basis: assessment.net_basis,
        readback_consistent: assessment.consistent,
    }
}

/// 原始观察 → 第 5.2 节的能力集合。
fn assess(input: &LevelInput<'_>) -> Assessment {
    let mut tally = Tally::new();
    for capability in input.launch_missing {
        tally.lose(capability_missing(*capability));
    }
    if input.net_check_failed {
        tally.lose(Missing::N);
    }

    // `hello` 只认已锁死的（校验本应已拒绝 `locked = false`，这里再保守一次）。有读回或给了 `hello` 时，
    // N 要有与平台相符的自检结果：没有合格的 `hello` 就记 `n` 缺失。
    let hello = input.hello.filter(|hello| hello.locked);
    let hello_expected = input.readback.is_some() || input.hello.is_some();
    let net_basis = hello
        .filter(|_| !input.net_check_failed)
        .and_then(|hello| net_basis_on(input.platform, hello.net_check));
    if hello_expected && net_basis.is_none() {
        tally.lose(Missing::N);
    }

    let f = match input.platform {
        Platform::Windows => assess_windows(input, &mut tally),
        Platform::Linux => assess_linux(input, hello, hello_expected, &mut tally),
        // macOS 在 M1 没有沙箱启动；其他 Unix 没有任何沙箱机制。
        Platform::MacOs | Platform::Other => {
            tally.lose_all(&REQUIRED);
            if let Some(readback) = input.readback {
                tally.unconfined(readback);
            }
            FTier::NoBoundary
        }
    };

    let consistent = tally.consistent;
    Assessment {
        cells: tally.into_cells(input.platform, f, input.kind_lockable),
        net_basis,
        consistent,
    }
}

/// 启动时报告了这项必备能力施加失败。
fn launched_without(input: &LevelInput<'_>, capability: Capability) -> bool {
    input.launch_missing.contains(&capability)
}

/// Windows 的静态探测；探测结果不是 Windows 的（不可能的组合）时为 `None`，按全部读不到处理。
fn windows_probe(probe: &CapabilityProbe) -> Option<&WindowsProbe> {
    if probe.platform == Platform::Windows {
        probe.windows.as_ref()
    } else {
        None
    }
}

/// Linux 的静态探测；同上。
fn linux_probe(probe: &CapabilityProbe) -> Option<&LinuxProbe> {
    if probe.platform == Platform::Linux {
        probe.linux.as_ref()
    } else {
        None
    }
}

/// Windows 的 D（规范第 3.6 节，三条都满足才算拿到）：当前用户的 WER 排除登记逐项存在；没有全局或针对 worker 文件名的
/// 本地转储；64 位与 32 位两处都没有自动启动的事后调试器（`Debugger` 非空且 `Auto` 为 1）。WER 组策略只报告，不看。
fn windows_dumps_blocked(input: &LevelInput<'_>) -> bool {
    let registered = match input.wer_exclusions {
        Observed::Value(list) => !list.is_empty() && list.iter().all(|(_, present)| *present),
        // `Absent` 只出现在非 Windows：在 Windows 上是不可能的组合，与读不到一样按拿不到。
        Observed::Absent | Observed::Unreadable => false,
    };
    // 按文件名的那一项必须真的查过（清单不为空）；其余判断在平台层的 `permits_dumps`，测试用的是同一个。
    let dumps = input.machine_dump;
    registered && !dumps.local_dumps_per_exe.is_empty() && !dumps.permits_dumps()
}

/// Windows（规范第 3.6、3.7、4.1、4.10 节）。返回 F 的档位。
fn assess_windows(input: &LevelInput<'_>, tally: &mut Tally) -> FTier {
    let probe = windows_probe(input.probe);
    let lowbox_api = probe.is_some_and(|probe| probe.lowbox_api.is(&true));
    let lpac_probe = probe.is_some_and(|probe| probe.lpac.is(&true));
    let admin_enabled = probe.is_some_and(|probe| probe.admin_enabled.is(&true));
    let single_form = probe.is_some_and(|probe| probe.mitigation_form.is(&MitigationForm::Single));

    // W、N、S 与 F：受限令牌派生的 lowbox 令牌。启动报 W 缺失即建不出令牌。
    let token_applied = lowbox_api && !launched_without(input, Capability::W);
    if !token_applied {
        tally.lose_all(&LOWBOX_BASED);
    }
    // N 只认 LPAC。探测不到 LPAC 时核心不请求它：`n` 缺失，F 只到“宽”。
    let lpac_applied = token_applied && lpac_probe;
    if !lpac_probe {
        tally.lose(Missing::N);
    }
    if !windows_dumps_blocked(input) {
        tally.lose(Missing::D);
    }

    let mut token = token_applied;
    let mut lpac = lpac_applied;
    match input.readback {
        None => {
            // 预计等级：按种类关闭的缓解策略记缺失；单值形式的系统不支持 CET，不算缺失。
            for mitigation in input.mitigations_off {
                if !(*mitigation == Mitigation::Cet && single_form) {
                    tally.harden_missing(mitigation_missing(*mitigation));
                }
            }
        }
        Some(readback) => {
            let Some(windows) = readback.windows.as_ref() else {
                tally.unconfined(readback);
                for item in WINDOWS_HARDENING {
                    tally.harden_missing(item);
                }
                return FTier::NoBoundary;
            };
            token &= check_windows_token(windows, token_applied, admin_enabled, tally);
            let lpac_ok = windows.lpac.is(&true);
            tally.check(lpac_ok, lpac_applied, &[Missing::N]);
            lpac &= lpac_ok;
            check_windows_job(input, windows, tally);
            check_windows_hardening(input, windows, tally);
        }
    }

    if !token {
        FTier::NoBoundary
    } else if !lpac {
        FTier::Wide
    } else {
        FTier::Strict
    }
}

/// Windows 令牌的读回（规范第 4.10 节）：AppContainer、容器 SID、capability 恰为运行时一个、限制 SID 恰为 Everyone 与 Users；
/// 核心以提升的管理员运行时 Administrators 仅拒绝、只剩 `SeChangeNotifyPrivilege`。不符即 `w`、`n`、`s` 缺失（规范第 4.1 节）。
fn check_windows_token(
    windows: &WindowsReadback,
    applied: bool,
    admin_enabled: bool,
    tally: &mut Tally,
) -> bool {
    // 核心未提升时这两项为 `Absent`；探测说核心是提升的管理员时必须读到 `true`。
    let elevated_ok = |observed: &Observed<bool>| match observed {
        Observed::Value(value) => *value,
        Observed::Absent => !admin_enabled,
        Observed::Unreadable => false,
    };
    let ok = windows.app_container.is(&true)
        && windows.container_sid_matches.is(&true)
        && windows.capabilities_exact.is(&true)
        && windows.restricted_sids_exact.is(&true)
        && elevated_ok(&windows.admin_deny_only)
        && elevated_ok(&windows.privileges_minimal);
    tally.check(ok, applied, &LOWBOX_BASED);
    ok
}

/// Windows 作业与进程属性的读回（规范第 4.1、4.3 节）：K（作业、关闭即杀、不许脱离）、P（子进程策略、活动进程数 1）、
/// S（界面限制全开）、R（内存与 CPU 上限）。
fn check_windows_job(input: &LevelInput<'_>, windows: &WindowsReadback, tally: &mut Tally) {
    let k_ok = windows.in_job.is(&true)
        && windows.job_kill_on_close.is(&true)
        && windows.job_breakaway_allowed.is(&false);
    tally.check(k_ok, !launched_without(input, Capability::K), &[Missing::K]);

    // 子进程策略：读到“禁止”为准；系统没有这项查询（Server 2016，读回为 `Absent`）时不算不符——属性在创建时
    // 已被系统接受，P 由作业的活动进程数上限把关，那一项始终要读到 1。读到“未禁止”或读不到仍是不符。
    let child_policy_ok = matches!(
        windows.child_process_blocked,
        Observed::Value(true) | Observed::Absent
    );
    let p_ok = child_policy_ok && windows.job_active_process_limit.is(&JOB_ACTIVE_PROCESSES);
    tally.check(p_ok, !launched_without(input, Capability::P), &[Missing::P]);

    let s_ok = windows
        .job_ui_restrictions
        .value()
        .is_some_and(|mask| mask & JOB_UI_LIMIT_ALL == JOB_UI_LIMIT_ALL);
    tally.check(s_ok, !launched_without(input, Capability::S), &[Missing::S]);

    let r_ok = windows
        .job_process_memory_limit
        .value()
        .is_some_and(|limit| *limit > 0)
        && windows
            .job_process_time_limit_100ns
            .value()
            .is_some_and(|limit| *limit > 0);
    tally.check(r_ok, !launched_without(input, Capability::R), &[Missing::R]);
}

/// Windows 加固项的读回（规范第 3.7、4.10 节；以读回里的 `applied` 为准）。读回缺了某个缓解策略的条目：记缺失；
/// 该项不在按种类关闭之列时同时记读回不一致（核心施加了却核对不了）。
fn check_windows_hardening(input: &LevelInput<'_>, windows: &WindowsReadback, tally: &mut Tally) {
    for mitigation in Mitigation::ALL {
        let item = mitigation_missing(mitigation);
        let mut seen = false;
        for (_, check) in windows
            .mitigations
            .iter()
            .filter(|(entry, _)| *entry == mitigation)
        {
            seen = true;
            tally.hardening(item, check);
        }
        if !seen {
            tally.harden_missing(item);
            if !input.mitigations_off.contains(&mitigation) {
                tally.consistent = false;
            }
        }
    }
    tally.hardening(Missing::ProcDacl, &windows.proc_dacl);
    tally.hardening(Missing::JobDie, &windows.job_die);
    tally.hardening(Missing::ErrorMode, &windows.error_mode);
}

/// Linux（规范第 3.6、3.7、4.4、4.10 节）。返回 F 的档位。
fn assess_linux(
    input: &LevelInput<'_>,
    hello: Option<&Hello>,
    hello_expected: bool,
    tally: &mut Tally,
) -> FTier {
    let probe = linux_probe(input.probe);
    let probed = |field: fn(&LinuxProbe) -> &Observed<bool>| {
        probe.is_some_and(|probe| field(probe).is(&true))
    };

    // W、N、P、K、D、S 全靠三层 seccomp（含线程同步安装）。
    let seccomp_applied = probed(|probe| &probe.seccomp) && probed(|probe| &probe.seccomp_tsync);
    if !seccomp_applied {
        tally.lose_all(&SECCOMP_BASED);
    }
    // H：核心自身不可转储（规范第 3.4 节第 8 条）。
    if !probed(|probe| &probe.core_nondumpable) {
        tally.lose(Missing::H);
    }
    // 只记录的项。
    if !probed(|probe| &probe.pidfd) {
        tally.harden_missing(Missing::Pidfd);
    }
    if !probed(|probe| &probe.cgroup_memory) {
        tally.harden_missing(Missing::Cgroup);
    }

    // Landlock 没有外部读回：有 `hello` 时按它的自报（锁死后、接触输入前的可信消息），预计等级按探测的 ABI。
    let (landlock, landlock_net, landlock_scope) = if hello_expected {
        hello.map_or((false, false, false), |hello| {
            let applied = |item: SelfApplied| hello.self_applied.contains(&item);
            let landlock = applied(SelfApplied::Landlock) && hello.landlock_abi > 0;
            (
                landlock,
                landlock && applied(SelfApplied::LandlockNet),
                landlock && applied(SelfApplied::LandlockScope),
            )
        })
    } else {
        let landlock =
            probe.is_some_and(|probe| probe.landlock_abi.value().is_some_and(|abi| *abi > 0));
        (
            landlock,
            landlock && probed(|probe| &probe.landlock_net),
            landlock && probed(|probe| &probe.landlock_scope),
        )
    };
    if !landlock_net {
        tally.harden_missing(Missing::LandlockNet);
    }
    if !landlock_scope {
        tally.harden_missing(Missing::LandlockScope);
    }

    let mut seccomp = seccomp_applied;
    if let Some(readback) = input.readback {
        let Some(linux) = readback.linux.as_ref() else {
            tally.unconfined(readback);
            return FTier::NoBoundary;
        };
        seccomp &= check_linux_readback(input, probe, linux, seccomp_applied, tally);
    }

    // 有读回却没有合格的 `hello`：worker 没有证明自己已锁死，F 两档都不成立。
    let locked = !hello_expected || hello.is_some();
    if !seccomp || !locked {
        FTier::NoBoundary
    } else if landlock {
        FTier::Strict
    } else if input.kind_lockable {
        FTier::LockOnly
    } else {
        // 不可锁死的种类遇到没有 Landlock：F 无（规范第 5.1、5.4 节）。
        FTier::NoBoundary
    }
}

/// Linux 的外部读回（规范第 4.10 节，“字段存在才检查”；探测说字段存在而读回没有，按读回不一致）。返回 seccomp 是否核对通过。
fn check_linux_readback(
    input: &LevelInput<'_>,
    probe: Option<&LinuxProbe>,
    linux: &LinuxReadback,
    seccomp_applied: bool,
    tally: &mut Tally,
) -> bool {
    let field_present = |field: fn(&LinuxProbe) -> &Observed<bool>| {
        probe.is_some_and(|probe| field(probe).is(&true))
    };

    let filters_ok = match linux.seccomp_filters {
        Observed::Value(layers) => layers >= u32::from(FILTER_LAYERS),
        Observed::Absent => !field_present(|probe| &probe.status_seccomp_filters_field),
        Observed::Unreadable => false,
    };
    let seccomp_ok = linux.seccomp_mode.is(&SECCOMP_MODE_FILTER) && filters_ok;
    tally.check(seccomp_ok, seccomp_applied, &SECCOMP_BASED);

    let no_new_privs_ok = match linux.no_new_privs {
        Observed::Value(value) => value,
        Observed::Absent => !field_present(|probe| &probe.status_no_new_privs_field),
        Observed::Unreadable => false,
    };
    tally.check(
        no_new_privs_ok,
        !launched_without(input, Capability::P),
        &[Missing::P],
    );

    // K：父进程必须是核心（父进程死亡信号绑在核心上）。
    tally.check(
        linux.ppid.is(&std::process::id()),
        !launched_without(input, Capability::K),
        &[Missing::K],
    );
    // D：`/proc/<pid>/status` 的属主为 0 是 worker 不可转储的外部表现；worker 在 `main` 第一行设它，总是施加了。
    tally.check(linux.status_owner_uid.is(&0), true, &[Missing::D]);

    seccomp_ok
}

#[cfg(test)]
#[path = "level_tests.rs"]
mod tests;
