//! 预启动池、并发与 [`super::Dispatcher`] 的真实现 [`Broker`]（docs/specs/sandbox.md 第 3.3、3.8、5.4、6、7.3–7.6、8.8、
//! 14.2 节；切片 3 轨道 BR-2）。
//!
//! - 预启动：按种类；空闲的（含正在启动、还没派任务的）各种类合计至多 2 个；忙与空闲合计不超过 `sandbox.workers`
//!   （0 为自动：逻辑核数的一半、4、可用物理内存除以 `sandbox.memory_mb` × 1.5 三者取小，至少 1，在 `prepare` 时算出）。
//!   取走一个就按需补一个（[`Broker::submit`]）。一文一进程：每个 worker 只处理一个任务，结束即弃（规范第 7.3 节）。
//! - 全部 worker 的待处理输出总预算 512 MiB（[`OutputBudget`]）：已收到、尚未交给消费循环落库的 IR 计入；超出时暂停读取
//!   该 worker 的管道，墙钟照常计时。
//! - 看门狗、WerFault 与结束方式的归类在 `worker.rs`。
//!
//! # 线程模型
//!
//! [`Dispatcher`](super::Dispatcher) 的方法都在消费循环的线程里调用，这个线程**绝不等 worker**：它只做不阻塞在 worker 上的事。
//!
//! - **会话线程**（每个 worker 一个，`'static`）：不借用对象存储，取数与子文件暂存的请求经事件通道（无界，`Event`）交回
//!   这里，在 [`Broker::next`]（阻塞等事件）与 [`Broker::submit`]（顺手处理已到的事件）里处理。
//! - **取数**在消费循环的线程上直接答复：只读本地的加密对象（单次至多 `max_read`），不等 worker。
//! - **子文件暂存**：收到 `Event::Stage` 时取出该槽位任务的对象存储与 ID 计算器、算出对象 ID，在调用方给的
//!   `std::thread::scope` 里为这一次暂存开一个暂存线程（作用域线程才能借用 `&'v Vault`），线程里跑
//!   `Vault::stage_stream(.., ChunkReader, ..)`。块经会话线程到暂存线程的有界通道（至多 4 块 × 64 KiB）流过去。暂存线程
//!   做完把结果（`StagedObject<'v>` 或错误，连同给会话线程的答复通道）放进暂存结果通道（无界，每个暂存至多一条），再发
//!   一个 `Event::Staged` 唤醒消费循环；消费循环核对槽位与任务标识（`ticket`）后把对象记到任务上、回编号，对不上就丢弃
//!   （`StagedObject` 的 `Drop` 删暂存）且不回编号。每个会话同时至多一个暂存在进行（会话等答复才继续），所以暂存线程
//!   至多与忙的 worker 一样多，按次开、做完即结束，不必常驻。
//! - 任务在暂存期间结束（超时、被杀、改派）：会话线程一侧的块通道断开，暂存线程读到结束，长度或哈希不符，暂存删除。
//!   收尾（[`Broker::shutdown`] 与 `Drop`）另置一个标志，暂存线程至多 100 毫秒内以错误结束，作用域结束时不会挂住。
//! - 全部启动都在一个贯穿整个运行的专用线程上做（`worker::Launcher`，Linux 的父进程死亡信号所需）。
//!
//! # 接线（切片 4）
//!
//! 先借好对象存储与 ID 计算器，再开作用域，在作用域里构造 broker 并跑消费运行：
//!
//! ```text
//! let vault = ...; let ids = ...;
//! std::thread::scope(|scope| {
//!     let mut broker = Broker::new(scope);
//!     run_parse(session, &request, &vault, &ids, &inputs, &mut broker)
//! })
//! ```
//!
//! broker 在作用域结束前随 `Drop` 收尾（`shutdown` 幂等），暂存线程随之结束。
//!
//! # 运行级原因
//!
//! 运行中某次启动遇到 `sandbox_unavailable` 或 `worker_unavailable`（含预启动的 worker 起不来、空闲下违规）：之后交来的
//! 任务一律以该原因立即结束（不算尝试），消费循环据此不再取新任务（规范第 14.2 节末条）。

// 生产构建里 broker 的唯一调用者是解析命令（`modules::parse::run_parse` 配上 [`Broker`]），命令层随切片 4 接线。
#![cfg_attr(not(test), allow(dead_code, reason = "切片 4 的解析命令接线后使用"))]

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::Poll;
use std::thread::{self, Scope};
use std::time::{Duration, Instant};

use clairmap_contracts::config::OcrConfig;
use clairmap_contracts::worker::{AttemptResult, OcrSettings, Reason, WorkerKind};
use clairmap_platform::sandbox::{self as platform, Observed, Platform};
use zeroize::Zeroize;

use super::volumes::{self, RootPlan};
use super::worker::{
    self, ChunkReader, Command, Event, LaunchMode, Launcher, RunShared, SelfcheckFailure,
    SpaceGauge, SpawnArgs, StartFailure, TaskOrder, Timing, WorkerHandle, WorkerSetup,
};
use super::{
    AbortCause, AttemptOutcome, Busy, Completion, Dispatch, Dispatcher, IrSpillBackend,
    LevelOutcome, Prepared, ProductPaths, RunAbort, RunContext, StagedBlocks, StagedChild,
    StagedResult, UnprotectedLocation,
};
use crate::infra::ids::HmacIds;
use crate::infra::vault::{Expect, IrStaging, RangedObject, StagedObject, Vault, VaultError};

/// 全部 worker 的待处理输出总预算（规范第 6.2 节，暂定，切片 4）。也是单个任务的 IR 在内存里的上限。
pub(crate) const OUTPUT_BUDGET: u64 = 512 * 1024 * 1024;

/// 空闲的预启动 worker 各种类合计至多这么多个（规范第 7.4 节）。
const MAX_IDLE: usize = 2;

/// `sandbox.workers` 的自动取值的上限（规范第 6.1 节）。
const AUTO_WORKERS_CAP: u64 = 4;

/// 收尾时等全部 worker 线程结束的上限：每个线程都由看门狗与强杀兜住，这只防万一。
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(30);

// ======================================================================
// 待处理输出的总预算
// ======================================================================

#[derive(Debug, Default)]
struct BudgetState {
    /// 已计入的字节（进行中任务的 IR 加已结束、尚未交出的成功结果）。
    used: u64,
    /// 正在处理任务的会话数。
    active: u32,
    /// 正在等预算的会话数。
    waiting: u32,
    /// 已结束、等消费循环取走的成功结果占的字节。
    held: u64,
    /// 运行收尾：不再等。
    closed: bool,
}

/// 全部 worker 共用的待处理输出预算（规范第 8.8 节）。等预算的会话线程不读管道（背压）；为免全部会话互相等死，只有在
/// 还有别的会话在前进、或有已结束的结果等着被取走（取走即释放）时才等，否则放行（单个任务另受 IR 内存上限约束）。
#[derive(Debug)]
pub(crate) struct OutputBudget {
    limit: u64,
    state: Mutex<BudgetState>,
    cv: Condvar,
}

impl OutputBudget {
    pub(crate) fn new(limit: u64) -> Self {
        Self {
            limit,
            state: Mutex::new(BudgetState::default()),
            cv: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, BudgetState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 一个会话开始处理任务。
    pub(crate) fn begin_task(&self) {
        self.lock().active += 1;
    }

    /// 一个会话结束：`hold` 为真（成功的结果）时它计入的字节留到 [`OutputBudget::release_held`]，否则立即释放。
    pub(crate) fn end_task(&self, charged: u64, hold: bool) {
        let mut state = self.lock();
        state.active = state.active.saturating_sub(1);
        if hold {
            state.held = state.held.saturating_add(charged);
        } else {
            state.used = state.used.saturating_sub(charged);
        }
        self.cv.notify_all();
    }

    /// 消费循环取走了一个成功的结果。
    pub(crate) fn release_held(&self, charged: u64) {
        let mut state = self.lock();
        state.held = state.held.saturating_sub(charged);
        state.used = state.used.saturating_sub(charged);
        self.cv.notify_all();
    }

    /// 计入 `bytes`；超出预算时等（见类型说明）。`killed` 为真（看门狗已强杀）或预算已关闭时不再等。
    pub(crate) fn acquire(&self, bytes: u64, killed: &AtomicBool) {
        let mut state = self.lock();
        loop {
            let fits = state.used.saturating_add(bytes) <= self.limit;
            let stuck = state.held == 0 && state.waiting + 1 >= state.active;
            if fits || stuck || state.closed || killed.load(Ordering::SeqCst) {
                state.used = state.used.saturating_add(bytes);
                return;
            }
            state.waiting += 1;
            state = self
                .cv
                .wait_timeout(state, Duration::from_millis(100))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            state.waiting -= 1;
        }
    }

    /// 运行收尾：放开全部等待。
    pub(crate) fn close(&self) {
        self.lock().closed = true;
        self.cv.notify_all();
    }

    /// 已计入的字节（测试用）。
    #[cfg(test)]
    pub(crate) fn used(&self) -> u64 {
        self.lock().used
    }
}

// ======================================================================
// 并发数
// ======================================================================

/// `task.ocr.budget_ms`（ADR-0037 D75 第 3 点）：任务的墙钟时限减去余量。worker 到了预算就停止识别剩下的帧 / 页，余量留给它
/// 把已有的块发完、核心落库。余量取时限的十分之一，至少 10 秒、至多 60 秒；时限本身不到 20 秒时取一半。至少 1 毫秒。
pub(crate) fn ocr_budget_ms(wall_clock: Duration) -> u64 {
    let total = wall_clock.as_millis().min(u128::from(u64::MAX)) as u64;
    let margin = if total < 20_000 {
        total / 2
    } else {
        (total / 10).clamp(10_000, 60_000)
    };
    total.saturating_sub(margin).max(1)
}

/// `sandbox.workers` 为 0 时的自动取值（规范第 6.1 节）：逻辑核数的一半、4、可用物理内存除以（`memory_mb` × 1.5）三者取小，
/// 至少 1。可用物理内存取不到（`None`）时只看前两项。
pub(crate) fn auto_workers(
    logical_cores: usize,
    available_memory: Option<u64>,
    memory_mb: u32,
) -> u32 {
    let mut workers = (logical_cores as u64 / 2).min(AUTO_WORKERS_CAP);
    if let Some(available) = available_memory {
        let per_worker = u64::from(memory_mb)
            .saturating_mul(1024 * 1024)
            .saturating_mul(3)
            / 2;
        if let Some(fit) = available.checked_div(per_worker) {
            workers = workers.min(fit);
        }
    }
    u32::try_from(workers.max(1)).unwrap_or(1)
}

/// 可用物理内存。Linux 读 `/proc/meminfo` 的 `MemAvailable`；Windows 要平台层的系统调用（`GlobalMemoryStatusEx`），
/// 平台层还没有这个函数，暂取不到（只按核数与 4 取值）。
fn available_memory() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        parse_mem_available(&text)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// `/proc/meminfo` 里 `MemAvailable:  <n> kB` 的字节数。
pub(crate) fn parse_mem_available(meminfo: &str) -> Option<u64> {
    let line = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?;
    let mut parts = line.split_whitespace();
    let value: u64 = parts.next()?.parse().ok()?;
    match parts.next() {
        Some("kB") => value.checked_mul(1024),
        None => Some(value),
        Some(_) => None,
    }
}

// ======================================================================
// 运行开始前的检查（纯函数与只读检查）
// ======================================================================

/// 白名单与数据目录、密钥目录、项目目录互不包含，白名单路径的每一级都不是链接（规范第 3.3 节）。比较的是解析之后的路径；
/// 解析不了的位置（还不存在）不参与包含关系的比较。
pub(crate) fn whitelist_ok(runtime: &Path, others: &[&Path]) -> bool {
    let linked = runtime.ancestors().any(|level| {
        std::fs::symlink_metadata(level).is_ok_and(|meta| meta.file_type().is_symlink())
    });
    if linked {
        return false;
    }
    let Ok(runtime) = std::fs::canonicalize(runtime) else {
        return false;
    };
    others
        .iter()
        .filter_map(|other| std::fs::canonicalize(other).ok())
        .all(|other| !other.starts_with(&runtime) && !runtime.starts_with(&other))
}

/// `runtime` 子目录的授权读回（规范第 3.3 节；Windows）：运行时 capability 与限制 SID 之一都读得到，且没有授在上级目录上。
fn runtime_acl_ok(status: &platform::RuntimeDirStatus) -> bool {
    let readable =
        |observed: &Observed<bool>| matches!(observed, Observed::Value(true) | Observed::Absent);
    readable(&status.capability_read)
        && readable(&status.restricted_read)
        && !matches!(status.granted_on_ancestor, Observed::Value(true))
}

/// WER 排除登记的读回；缺失且允许时自动补登记再读一次（规范第 15.1 节）。返回读回与“这次补上了”。非 Windows 为 `Absent`。
fn read_wer(auto_register: bool) -> (Observed<Vec<(String, bool)>>, bool) {
    if !cfg!(windows) {
        return (Observed::Absent, false);
    }
    let name = super::worker_file_name();
    let names = [name.as_str()];
    let complete = |list: &[(String, bool)]| !list.is_empty() && list.iter().all(|(_, ok)| *ok);
    match platform::wer_exclusion_status(&names) {
        Ok(list) if complete(&list) => (Observed::Value(list), false),
        Ok(list) => {
            if !auto_register || platform::register_wer_exclusion(&names).is_err() {
                return (Observed::Value(list), false);
            }
            match platform::wer_exclusion_status(&names) {
                Ok(again) => {
                    let registered = complete(&again);
                    (Observed::Value(again), registered)
                }
                Err(_) => (Observed::Unreadable, false),
            }
        }
        Err(_) => (Observed::Unreadable, false),
    }
}

fn wer_complete(wer: &Observed<Vec<(String, bool)>>) -> bool {
    match wer {
        Observed::Value(list) => !list.is_empty() && list.iter().all(|(_, ok)| *ok),
        Observed::Absent => true,
        Observed::Unreadable => false,
    }
}

fn abort(reason: Reason, cause: AbortCause, expected: Option<LevelOutcome>) -> RunAbort {
    RunAbort {
        reason,
        cause,
        expected,
        unprotected: Vec::new(),
    }
}

/// 两次卷自检的结论（规范第 3.8 节）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VolumeReport {
    pub(crate) exposed: Vec<clairmap_contracts::system::VolumeCheck>,
    pub(crate) unchecked: u32,
    /// 第一次自检的那个 worker 的实际等级。
    pub(crate) level: LevelOutcome,
}

/// 卷自检没过。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VolumeFailure {
    /// 第一次自检起不来或没进入空闲（含读回不一致、网络自检不过、实际等级低于最低等级）。`with_roots` 为真表示这次自检
    /// 本来要查产品位置所在的卷。
    Start {
        failure: StartFailure,
        with_roots: bool,
    },
    /// 第一次自检没得到合格的 `probe-result`，或项数不符。
    Probe,
    /// 产品位置在沙箱挡不住的卷上（规则 2）。
    Unprotected(Vec<UnprotectedLocation>),
}

impl VolumeFailure {
    fn into_abort(self, expected: LevelOutcome) -> RunAbort {
        match self {
            Self::Start {
                failure,
                with_roots,
            } => {
                let level = failure.level().cloned().unwrap_or(expected);
                let (reason, cause) = match (failure.cause(), with_roots) {
                    // 卷自检起不来：除能说清的几种之外，都按卷自检失败（`sandbox_unavailable`，规范第 3.8 节第 7 步）。
                    (
                        cause @ (AbortCause::NetCheckFailed
                        | AbortCause::ReadbackMismatch
                        | AbortCause::BelowMinimum
                        | AbortCause::Unsupported
                        | AbortCause::WorkerMissing),
                        true,
                    ) => (Reason::SandboxUnavailable, cause),
                    (_, true) => (Reason::SandboxUnavailable, AbortCause::VolumeCheckFailed),
                    (cause, false) => (failure.reason(), cause),
                };
                abort(reason, cause, Some(level))
            }
            Self::Probe => abort(
                Reason::SandboxUnavailable,
                AbortCause::VolumeCheckFailed,
                Some(expected),
            ),
            Self::Unprotected(found) => RunAbort {
                reason: Reason::LocationUnprotected,
                cause: AbortCause::LocationUnprotected,
                expected: Some(expected),
                unprotected: found,
            },
        }
    }
}

/// 按计划做两次卷自检（规范第 3.8 节）。第一次查产品位置所在卷的根（清单为空时仍起一个 `selfcheck`，只验证 `hello` 与外部
/// 读回，即运行开始时的预启动校验）；第二次查其余的根，失败或超时只算“没有答复”，不影响解析。
pub(crate) fn check_volumes(
    shared: &Arc<RunShared>,
    launcher: &Launcher,
    kind: &WorkerKind,
    plan: &RootPlan,
) -> Result<VolumeReport, VolumeFailure> {
    let with_roots = !plan.product.is_empty();
    let first = worker::run_selfcheck(
        shared,
        launcher,
        kind,
        &volumes::probe_list(&plan.product),
        true,
    );
    let first = match first {
        Ok(first) => first,
        Err(SelfcheckFailure::Start(failure)) => {
            return Err(VolumeFailure::Start {
                failure,
                with_roots,
            });
        }
        Err(SelfcheckFailure::Probe(_)) => return Err(VolumeFailure::Probe),
    };
    let unprotected =
        volumes::unprotected_locations(plan, &first.roots).map_err(|_| VolumeFailure::Probe)?;
    if !unprotected.is_empty() {
        return Err(VolumeFailure::Unprotected(unprotected));
    }
    let (exposed, unchecked) = if plan.others.is_empty() {
        volumes::exposed_volumes(plan, Some(&[]))
    } else {
        let second = worker::run_selfcheck(
            shared,
            launcher,
            kind,
            &volumes::probe_list(&plan.others),
            true,
        )
        .ok()
        .map(|outcome| outcome.roots);
        volumes::exposed_volumes(plan, second.as_deref())
    };
    Ok(VolumeReport {
        exposed,
        unchecked,
        level: first.level,
    })
}

// ======================================================================
// Broker
// ======================================================================

/// broker 的选项。生产用 [`BrokerOptions::default`]；测试可换成不施加沙箱的启动、关掉自动补登记、调短时限。
#[derive(Debug, Clone)]
pub(crate) struct BrokerOptions {
    pub(crate) mode: LaunchMode,
    /// 缺 WER 排除登记时自动补登记（规范第 15.1 节）。测试关掉它：测试不改注册表。
    pub(crate) auto_register_wer: bool,
    /// 运行开始时做卷自检的种类（生产是 `selfcheck`）。
    pub(crate) selfcheck_kind: WorkerKind,
    pub(crate) timing: Timing,
    /// 测试：给某个种类的会话注入故障（`worker::SessionFault`）。
    #[cfg(test)]
    pub(crate) fault: Option<(WorkerKind, worker::SessionFault)>,
}

impl Default for BrokerOptions {
    fn default() -> Self {
        Self {
            mode: LaunchMode::Confined,
            auto_register_wer: true,
            selfcheck_kind: WorkerKind::Selfcheck,
            timing: Timing::default(),
            #[cfg(test)]
            fault: None,
        }
    }
}

/// 一个已派出的任务在 broker 这边的状态：输入对象与暂存的子文件都借用本次运行的对象存储。
struct Assigned<'v> {
    task_id: String,
    /// 本次运行内唯一的任务标识：暂存线程的结果凭它认领，对不上（任务已结束、槽位已换人）就丢弃。
    ticket: u64,
    order: Option<Box<TaskOrder>>,
    input: RangedObject<'v>,
    vault: &'v Vault,
    ids: &'v HmacIds,
    staged: Vec<Option<StagedObject<'v>>>,
    /// 这个任务的 IR 加密暂存文件（落库接口溢出时由会话线程经 `Event::IrSpill` 请求打开）；`Finished` 时换成结果里的真后端。
    ir_spill: Option<IrStaging<'v>>,
}

/// 一个暂存线程的结果（暂存线程 → 消费循环的线程）。
struct StageDone<'v> {
    slot: u64,
    ticket: u64,
    result: Result<StagedObject<'v>, VaultError>,
    /// 核心重算的 SHA-256（带声明值时等于它），随编号一起答复给会话线程。
    sha256: [u8; 32],
    /// 给会话线程的答复：暂存的编号。认领不了时不答复，丢弃即断开（会话线程按通道断开处理）。
    reply: SyncSender<Result<(usize, [u8; 32]), VaultError>>,
}

/// 把一个暂存结果记到槽位的任务上（纯逻辑，便于测试）。槽位不是忙的、或任务标识对不上：丢弃结果（暂存随之删除），
/// 不回编号。返回是否认领了。
fn claim_staged<'v>(state: Option<&mut SlotState<'v>>, done: StageDone<'v>) -> bool {
    let StageDone {
        ticket,
        result,
        sha256,
        reply,
        ..
    } = done;
    let Some(SlotState::Busy(assigned)) = state else {
        return false;
    };
    if assigned.ticket != ticket {
        return false;
    }
    let answer = result.map(|object| {
        assigned.staged.push(Some(object));
        (assigned.staged.len() - 1, sha256)
    });
    // 会话线程已不在：对象留在任务上，随任务结束删除。
    let _ = reply.send(answer);
    true
}

enum SlotState<'v> {
    /// 正在启动（`hello` 与读回）；带着任务的是派发时新起的，不带的是预启动的。
    Starting(Option<Box<Assigned<'v>>>),
    /// 空闲，等任务。
    Idle,
    /// 正在处理任务。
    Busy(Box<Assigned<'v>>),
}

struct Slot<'v> {
    kind: WorkerKind,
    handle: WorkerHandle,
    structure: bool,
    state: SlotState<'v>,
}

/// [`Dispatcher`] 的真实现（规范第 7、14 节）。见模块文档。`'s` 是调用方开的 `std::thread::scope`（暂存线程开在里面），
/// `'v` 是本次运行的对象存储与 ID 计算器的借用。
pub(crate) struct Broker<'s, 'v> {
    options: BrokerOptions,
    scope: &'s Scope<'s, 'v>,
    shared: Option<Arc<RunShared>>,
    launcher: Option<Launcher>,
    events_tx: Sender<Event>,
    events: Receiver<Event>,
    /// 暂存线程的结果。
    staged_tx: Sender<StageDone<'v>>,
    staged: Receiver<StageDone<'v>>,
    /// 已开出、结果还没收到的暂存线程数。
    staging: usize,
    /// 运行收尾：暂存线程不再等块。
    cancel: Arc<AtomicBool>,
    slots: BTreeMap<u64, Slot<'v>>,
    legacy_text: bool,
    next_slot: u64,
    next_ticket: u64,
    workers: u32,
    /// 本次运行给 `image` 任务的 OCR 开关与线程数（`prepare` 时按生效的并发数算定；ADR-0037 D74 第 2 点）。
    ocr: (bool, u32),
    /// 运行级原因：之后交来的任务一律以它结束。
    broken: Option<Reason>,
    /// 已结束、等 `next` 交出的结果，带着要释放的预算。
    ready: VecDeque<(Completion<'v>, u64)>,
    /// 已不在槽位里、会话线程还没收齐的 worker。
    retired: Vec<WorkerHandle>,
    closed: bool,
}

impl<'s, 'v> Broker<'s, 'v> {
    /// 生产用：真实的沙箱启动。`scope` 是调用方开的作用域（见模块文档的接线）。
    #[allow(dead_code, reason = "切片 4 的解析命令接线后使用")]
    pub(crate) fn new(scope: &'s Scope<'s, 'v>) -> Self {
        Self::with_options(scope, BrokerOptions::default())
    }

    pub(crate) fn with_options(scope: &'s Scope<'s, 'v>, options: BrokerOptions) -> Self {
        let (events_tx, events) = mpsc::channel();
        let (staged_tx, staged) = mpsc::channel();
        Self {
            options,
            scope,
            shared: None,
            launcher: None,
            events_tx,
            events,
            staged_tx,
            staged,
            staging: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            slots: BTreeMap::new(),
            legacy_text: false,
            next_slot: 1,
            next_ticket: 1,
            workers: 1,
            ocr: (true, 1),
            broken: None,
            ready: VecDeque::new(),
            retired: Vec::new(),
            closed: false,
        }
    }

    fn live(&self) -> usize {
        self.slots.len()
    }

    fn idle_count(&self) -> usize {
        self.slots
            .values()
            .filter(|slot| matches!(slot.state, SlotState::Idle | SlotState::Starting(None)))
            .count()
    }

    /// 启动一个 worker 放进新槽位。失败给出原因（调用方决定怎么结束任务）。
    fn launch(
        &mut self,
        kind: &WorkerKind,
        assigned: Option<Box<Assigned<'v>>>,
    ) -> Result<(), (StartFailure, Option<Box<Assigned<'v>>>)> {
        let (Some(shared), Some(launcher)) = (self.shared.as_ref(), self.launcher.as_ref()) else {
            return Err((
                StartFailure::Launch(platform::LaunchError::Unsupported),
                assigned,
            ));
        };
        let slot = self.next_slot;
        self.next_slot += 1;
        let structure = !self.legacy_text && *kind == WorkerKind::Text;
        match worker::spawn_worker(
            shared,
            launcher,
            SpawnArgs {
                slot,
                kind,
                events: self.events_tx.clone(),
                structure,
                reject_below_minimum: true,
            },
        ) {
            Ok(handle) => {
                self.slots.insert(
                    slot,
                    Slot {
                        kind: kind.clone(),
                        handle,
                        structure,
                        state: SlotState::Starting(assigned),
                    },
                );
                Ok(())
            }
            Err(failure) => Err((failure, assigned)),
        }
    }

    /// 一个立即结束的任务（不算尝试的运行级原因，或没有能处理它的种类）。
    fn complete_now(&mut self, task_id: String, kind: &WorkerKind, outcome: AttemptOutcome) {
        let mut outcome = outcome;
        outcome.worker_kind = Some(kind.clone());
        self.ready.push_back((
            Completion {
                task_id,
                outcome,
                staged: StagedResult::empty(),
                redirect_to: None,
                net_basis: None,
                password_index: None,
                classified: None,
            },
            0,
        ));
    }

    fn run_level(&mut self, task_id: String, kind: &WorkerKind, reason: Reason) {
        self.broken.get_or_insert(reason);
        self.complete_now(
            task_id,
            kind,
            AttemptOutcome::bare(AttemptResult::Failed, Some(reason)),
        );
    }

    /// 取走一个之后按需补一个预启动的（规范第 7.4 节）。补不起来算运行级原因。
    fn top_up(&mut self, kind: &WorkerKind) {
        if self.broken.is_some()
            || self.live() >= self.workers as usize
            || self.idle_count() >= MAX_IDLE
        {
            return;
        }
        if let Err((failure, _)) = self.launch(kind, None) {
            self.broken.get_or_insert(failure.reason());
        }
    }

    /// 把一个槽位移出（会话线程随后自己收尾）。
    fn retire(&mut self, slot: u64) -> Option<SlotState<'v>> {
        let removed = self.slots.remove(&slot)?;
        self.retired.push(removed.handle);
        Some(removed.state)
    }

    fn reap_retired(&mut self) {
        let (done, live): (Vec<_>, Vec<_>) = std::mem::take(&mut self.retired)
            .into_iter()
            .partition(WorkerHandle::is_finished);
        self.retired = live;
        for handle in done {
            handle.join();
        }
    }

    /// 处理一个来自 worker 线程的事件。
    fn handle(&mut self, event: Event) {
        match event {
            Event::Ready { slot, .. } => self.on_ready(slot),
            Event::Gone { slot, failure } => self.on_gone(slot, &failure),
            Event::Read {
                slot,
                offset,
                len,
                reply,
            } => {
                let answer = match self.slots.get_mut(&slot).map(|slot| &mut slot.state) {
                    Some(SlotState::Busy(assigned)) => {
                        let mut data = vec![0u8; len];
                        match assigned.input.read_at(offset, &mut data) {
                            Ok(charge) => Ok((data, charge)),
                            Err(error) => {
                                data.zeroize();
                                Err(error)
                            }
                        }
                    }
                    _ => Err(VaultError::Missing),
                };
                if let Err(mpsc::SendError(Ok((mut data, _)))) = reply.send(answer) {
                    data.zeroize();
                }
            }
            Event::Stage {
                slot,
                sha256,
                size,
                chunks,
                reply,
            } => self.on_stage(slot, sha256, size, chunks, reply),
            Event::Staged => self.drain_staged(),
            Event::IrSpill {
                slot,
                request,
                reply,
            } => self.on_ir_spill(slot, request, reply),
            Event::Finished { slot, report } => {
                let state = self.retire(slot);
                let Some(SlotState::Busy(mut assigned)) = state else {
                    return;
                };
                let mut report = *report;
                let children = report
                    .children
                    .iter()
                    .filter_map(|(token, sha256, size)| {
                        let object = assigned.staged.get_mut(*token)?.take()?;
                        Some(StagedChild {
                            object,
                            sha256: *sha256,
                            size: *size,
                        })
                    })
                    .collect();
                // IR 的暂存文件：把会话线程一侧的代理后端换成真后端（读回只能在消费循环的线程上做）。
                // 没有打开过暂存文件却报了溢出（不该发生）：读回一律失败，结果按 `integrity` 放弃。
                let mut report_ir = report.ir.take();
                let spill_backend = assigned
                    .ir_spill
                    .take()
                    .map(|staging| Box::new(staging) as Box<dyn IrSpillBackend + 'v>);
                if let Some(spill) = report_ir.as_mut().and_then(|ir| match &mut ir.blocks {
                    StagedBlocks::Spilled(spill) => Some(spill),
                    StagedBlocks::Memory(_) => None,
                }) {
                    spill.inner = spill_backend.unwrap_or_else(|| {
                        Box::new(worker::IrSpillProxy {
                            slot,
                            events: self.events_tx.clone(),
                        })
                    });
                }
                // 余下的暂存（失败、改派）随 `assigned` 丢弃即删除。
                let task_id = std::mem::take(&mut assigned.task_id);
                drop(assigned);
                self.ready.push_back((
                    Completion {
                        task_id,
                        outcome: report.outcome,
                        staged: StagedResult {
                            ir: report_ir,
                            children,
                        },
                        redirect_to: report.redirect_to,
                        net_basis: report.net_basis,
                        password_index: report.password_index,
                        classified: report.classified,
                    },
                    report.held,
                ));
            }
            // 预启动的 worker 不做卷自检。
            Event::Probed { slot, .. } => {
                let _ = self.retire(slot);
            }
        }
    }

    /// IR 暂存请求（落库接口溢出到加密暂存文件之后，ADR-0035 D54 第 3 点）：第一次 `Append` 时用该槽位任务的对象存储打开
    /// 暂存文件，之后追加；`Seal` 封存。都在消费循环的线程上做（本地文件，至多 2 MiB 一行）。槽位不是忙的：答复 `Missing`。
    fn on_ir_spill(
        &mut self,
        slot: u64,
        request: worker::SpillRequest,
        reply: SyncSender<Result<(), VaultError>>,
    ) {
        let answer = match self.slots.get_mut(&slot).map(|slot| &mut slot.state) {
            Some(SlotState::Busy(assigned)) => {
                let opened = match assigned.ir_spill.as_mut() {
                    Some(staging) => Ok(staging),
                    None => match assigned.vault.open_ir_staging() {
                        Ok(staging) => Ok(assigned.ir_spill.insert(staging)),
                        Err(error) => Err(error),
                    },
                };
                opened.and_then(|staging| match request {
                    worker::SpillRequest::Append(line) => staging.append(&line),
                    worker::SpillRequest::Seal => staging.seal(),
                })
            }
            _ => Err(VaultError::Missing),
        };
        let _ = reply.send(answer);
    }

    /// 子文件暂存请求：在作用域里开一个暂存线程，消费循环的线程不读块（见模块文档）。槽位不是忙的：答复 `Missing`，
    /// 丢掉块通道（会话线程的发送随之失败）。
    fn on_stage(
        &mut self,
        slot: u64,
        declared: Option<[u8; 32]>,
        size: u64,
        chunks: Receiver<worker::Chunk>,
        reply: SyncSender<Result<(usize, [u8; 32]), VaultError>>,
    ) {
        let Some(SlotState::Busy(assigned)) = self.slots.get(&slot).map(|slot| &slot.state) else {
            let _ = reply.send(Err(VaultError::Missing));
            return;
        };
        let ids = assigned.ids;
        let vault: &'v Vault = assigned.vault;
        let ticket = assigned.ticket;
        let input = ChunkReader::cancellable(chunks, Arc::clone(&self.cancel));
        let results = self.staged_tx.clone();
        let wake = self.events_tx.clone();
        let spawned = thread::Builder::new()
            .name("clairmap-sandbox-stage".into())
            .spawn_scoped(self.scope, move || {
                // 带了声明的哈希：按它派生对象 ID，边收边核对（规范第 8.7 节）。不带（切片 5 起，流式解出的大成员）：
                // 先匿名暂存（一次性随机密钥），收完后按重算的哈希派生对象 ID 转存成正式的子文件暂存对象。
                let (result, sha256) = match declared {
                    Some(sha256) => (
                        vault.stage_stream(
                            &ids.object_id(&sha256),
                            input,
                            Expect { sha256, len: size },
                        ),
                        sha256,
                    ),
                    None => match vault.stage_anonymous(input, size) {
                        Ok(anonymous) => {
                            let sha256 = anonymous.digest();
                            (anonymous.restore(ids), sha256)
                        }
                        Err(error) => (Err(error), [0; 32]),
                    },
                };
                // broker 已不在：结果随发送失败丢弃，暂存删除。
                let _ = results.send(StageDone {
                    slot,
                    ticket,
                    result,
                    sha256,
                    reply,
                });
                let _ = wake.send(Event::Staged);
            });
        // 开不起线程：闭包连同答复通道一起丢弃，会话线程按通道断开处理（`internal`）。
        if spawned.is_ok() {
            self.staging += 1;
        }
    }

    /// 收下已做完的暂存（不阻塞）。
    fn drain_staged(&mut self) {
        while let Ok(done) = self.staged.try_recv() {
            self.staging = self.staging.saturating_sub(1);
            let state = self.slots.get_mut(&done.slot).map(|slot| &mut slot.state);
            let _ = claim_staged(state, done);
        }
    }

    /// 会话线程已经结束、却没有结束事件在途的带任务的槽位：补一个 `internal` 结果并回收槽位（守卫兜底的兜底）。
    /// 先把通道里现有的事件收完再判：线程结束之前发出的事件此刻一定已在通道里。
    fn reap_lost(&mut self) {
        let lost: Vec<u64> = self
            .slots
            .iter()
            .filter(|(_, slot)| {
                matches!(
                    slot.state,
                    SlotState::Starting(Some(_)) | SlotState::Busy(_)
                ) && slot.handle.is_finished()
            })
            .map(|(id, _)| *id)
            .collect();
        if lost.is_empty() {
            return;
        }
        while let Ok(event) = self.events.try_recv() {
            self.handle(event);
        }
        self.drain_staged();
        for slot in lost {
            let Some(entry) = self.slots.get(&slot) else {
                continue;
            };
            if !matches!(
                entry.state,
                SlotState::Starting(Some(_)) | SlotState::Busy(_)
            ) {
                continue;
            }
            let kind = entry.kind.clone();
            if let Some(SlotState::Starting(Some(assigned)) | SlotState::Busy(assigned)) =
                self.retire(slot)
            {
                self.complete_now(
                    assigned.task_id.clone(),
                    &kind,
                    AttemptOutcome::bare(AttemptResult::Failed, Some(Reason::Internal)),
                );
            }
        }
    }

    fn on_ready(&mut self, slot: u64) {
        let Some(entry) = self.slots.get_mut(&slot) else {
            return;
        };
        let state = std::mem::replace(&mut entry.state, SlotState::Idle);
        entry.state = match state {
            SlotState::Starting(Some(mut assigned)) => {
                if let Some(order) = assigned.order.take() {
                    // 发不出去：会话线程已退出，随后的 `Gone` 把任务按运行级原因结束。
                    let _ = entry.handle.command(Command::Task(order));
                }
                SlotState::Busy(assigned)
            }
            SlotState::Starting(None) | SlotState::Idle => SlotState::Idle,
            busy @ SlotState::Busy(_) => busy,
        };
    }

    fn on_gone(&mut self, slot: u64, failure: &StartFailure) {
        let Some(entry) = self.slots.get(&slot) else {
            return;
        };
        let kind = entry.kind.clone();
        let offered_structure = entry.structure;
        let state = self.retire(slot);
        if *failure == StartFailure::Stopped {
            return;
        }
        let (state, reason) = match state {
            Some(SlotState::Starting(assigned))
                if offered_structure
                    && matches!(
                        failure,
                        StartFailure::Hello(worker::HelloProblem::SelfCheck(
                            clairmap_contracts::worker::exit_code::ARGS_INVALID
                        ))
                    ) =>
            {
                // 旧 worker 在接触资料之前明确拒绝新增选项。用同样的沙箱及旧参数重启。
                self.legacy_text = true;
                match self.launch(&kind, assigned) {
                    Ok(()) => return,
                    Err((failure, assigned)) => {
                        (Some(SlotState::Starting(assigned)), failure.reason())
                    }
                }
            }
            state => (state, failure.reason()),
        };
        match state {
            Some(SlotState::Starting(Some(assigned)) | SlotState::Busy(assigned)) => {
                self.run_level(assigned.task_id.clone(), &kind, reason);
            }
            _ => {
                self.broken.get_or_insert(reason);
            }
        }
    }

    /// 处理已经到达的事件，不阻塞。
    fn pump_events(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            self.handle(event);
        }
        self.drain_staged();
        self.reap_lost();
        self.reap_retired();
    }

    fn has_work(&self) -> bool {
        self.slots.values().any(|slot| {
            matches!(
                slot.state,
                SlotState::Starting(Some(_)) | SlotState::Busy(_)
            )
        })
    }

    fn prepare_inner(&mut self, run: &RunContext<'_>) -> Result<Prepared, RunAbort> {
        let paths: &ProductPaths<'_> = &run.paths;
        let config = run.config;
        let names = [super::worker_file_name()];
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (wer, wer_registered) = read_wer(self.options.auto_register_wer);
        let mut setup = WorkerSetup::new(
            paths,
            config,
            self.options.mode,
            platform::probe(),
            platform::machine_dump_config(&names),
            wer,
        );
        setup.timing = self.options.timing;
        #[cfg(test)]
        {
            setup.fault = self.options.fault.clone();
        }
        if !setup.exe.is_file() || !setup.runtime.is_dir() {
            return Err(abort(
                Reason::WorkerUnavailable,
                AbortCause::WorkerMissing,
                None,
            ));
        }

        // 预计等级（规范第 5.3、14.2 节第 4 步）。
        let expected = setup.expected_level();
        if expected.below_minimum {
            let cause = if setup.platform == Platform::Windows && !wer_complete(&setup.wer) {
                AbortCause::WerExclusionUnavailable
            } else {
                AbortCause::BelowMinimum
            };
            return Err(abort(Reason::SandboxUnavailable, cause, Some(expected)));
        }

        // 白名单与 runtime 子目录的授权（规范第 3.3 节）。
        let others = [paths.data_dir, paths.key_dir, run.project_dir];
        if !whitelist_ok(&setup.runtime, &others) {
            return Err(abort(
                Reason::SandboxUnavailable,
                AbortCause::WhitelistOverlap,
                Some(expected),
            ));
        }
        // 授权不对时一定拒绝，但先不返回：运行时目录在没有访问控制的卷上时授权也读不出来，那种情形要按
        // `location_unprotected` 报（提示里给挪法，规范第 3.8 节规则 2），由下面的卷自检分辨。
        let runtime_acl_missing = setup.mode == LaunchMode::Confined
            && !runtime_acl_ok(&platform::runtime_dir_status(
                &setup.runtime,
                super::RUNTIME_CAPABILITY,
            ));

        let shared = Arc::new(RunShared {
            setup,
            budget: OutputBudget::new(OUTPUT_BUDGET),
            space: SpaceGauge::new(run.project_dir),
        });
        let launcher = Launcher::start().map_err(|_| {
            abort(
                Reason::WorkerUnavailable,
                AbortCause::WorkerFailed,
                Some(expected.clone()),
            )
        })?;

        // 卷自检（Windows；规范第 3.8 节）与预启动校验。卷自检的结论只对真实的沙箱有意义：测试的不施加沙箱方式下 worker
        // 什么都打得开，按空清单处理（仍起一个自检 worker 校验 `hello`）。生产构建只有 `Confined` 一支。
        let planned = match shared.setup.mode {
            LaunchMode::Confined => volumes::plan_roots(paths).map_err(|_| {
                abort(
                    Reason::SandboxUnavailable,
                    AbortCause::VolumeCheckFailed,
                    Some(expected.clone()),
                )
            }),
            #[cfg(any(test, feature = "test-support"))]
            LaunchMode::Unconfined => Ok(RootPlan {
                product: Vec::new(),
                others: Vec::new(),
                truncated: false,
            }),
            // 测试的带故障启动仍是真实的沙箱：卷自检照常。
            #[cfg(all(windows, any(test, feature = "test-support")))]
            LaunchMode::Faulted(_) => volumes::plan_roots(paths).map_err(|_| {
                abort(
                    Reason::SandboxUnavailable,
                    AbortCause::VolumeCheckFailed,
                    Some(expected.clone()),
                )
            }),
        };
        if runtime_acl_missing {
            // 只查产品位置所在卷的根：它们打得开，原因就是“产品位置在沙箱挡不住的卷上”；其余情形（自检起不来、
            // 根打不开、列不出卷）一律按授权不对拒绝。
            let unprotected = planned.ok().and_then(|plan| {
                let product_only = RootPlan {
                    others: Vec::new(),
                    ..plan
                };
                let kind = &self.options.selfcheck_kind;
                match check_volumes(&shared, &launcher, kind, &product_only) {
                    Err(failure @ VolumeFailure::Unprotected(_)) => Some(failure),
                    _ => None,
                }
            });
            return Err(match unprotected {
                Some(failure) => failure.into_abort(expected),
                None => abort(
                    Reason::SandboxUnavailable,
                    AbortCause::RuntimeAcl,
                    Some(expected),
                ),
            });
        }
        let plan = planned?;
        let report = check_volumes(&shared, &launcher, &self.options.selfcheck_kind, &plan)
            .map_err(|failure| failure.into_abort(expected.clone()))?;

        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        self.workers = if config.workers == 0 {
            auto_workers(cores, available_memory(), config.memory_mb)
        } else {
            config.workers
        };
        let ocr = OcrConfig {
            enabled: run.ocr.enabled,
            threads: run.ocr.threads,
        };
        self.ocr = (
            run.ocr.enabled,
            ocr.effective_threads(u32::try_from(cores).unwrap_or(u32::MAX), self.workers),
        );
        self.shared = Some(shared);
        self.launcher = Some(launcher);
        Ok(Prepared {
            expected,
            workers: self.workers,
            exposed_volumes: report.exposed,
            unchecked_roots: report.unchecked,
            volume_list_truncated: plan.truncated,
            wer_registered,
        })
    }
}

impl<'v> Dispatcher<'v> for Broker<'_, 'v> {
    fn prepare(&mut self, run: &RunContext<'_>) -> Result<Prepared, RunAbort> {
        self.prepare_inner(run)
    }

    fn submit(&mut self, job: Dispatch<'v>) -> Result<(), Busy<'v>> {
        self.pump_events();
        let kind = job.worker_kind.clone();
        if let Some(reason) = self.broken {
            self.complete_now(
                job.task_id,
                &kind,
                AttemptOutcome::bare(AttemptResult::Failed, Some(reason)),
            );
            return Ok(());
        }
        // 没有能处理它的种类（规范第 12.3 节）：`unsupported`。
        if !worker::kind_spec(&kind).is_some_and(|spec| spec.tasks) {
            self.complete_now(
                job.task_id,
                &kind,
                AttemptOutcome::bare(AttemptResult::Unsupported, None),
            );
            return Ok(());
        }
        let idle = self
            .slots
            .iter()
            .find(|(_, slot)| slot.kind == kind && matches!(slot.state, SlotState::Idle))
            .map(|(id, _)| *id);
        let foreign_idle = self
            .slots
            .iter()
            .find(|(_, slot)| {
                slot.kind != kind
                    && matches!(slot.state, SlotState::Idle | SlotState::Starting(None))
            })
            .map(|(id, _)| *id);
        if idle.is_none() && self.live() >= self.workers as usize {
            match foreign_idle {
                // 腾出一个别的种类的空闲 worker。
                Some(slot) => {
                    if let Some(entry) = self.slots.get(&slot) {
                        entry.handle.stop();
                        entry.handle.kill();
                    }
                    let _ = self.retire(slot);
                }
                None => return Err(Busy(Box::new(job))),
            }
        }
        let Dispatch {
            task_id,
            input,
            input_sha256,
            input_len,
            format_hint,
            declared_extension,
            limits,
            wall_clock,
            vault,
            ids,
            passwords,
            ocr_cache,
            ocr_store,
            yara,
            ..
        } = job;
        // `image` 与 `pdf` 种类的任务带 OCR 设置（ADR-0037 D74 第 2 点、D75 第 3 点；ADR-0038 D85 第 4 点）；别的种类不带。
        let ocr = matches!(kind, WorkerKind::Image | WorkerKind::Pdf).then(|| OcrSettings {
            enabled: self.ocr.0,
            threads: self.ocr.1,
            budget_ms: ocr_budget_ms(wall_clock),
        });
        let order = Box::new(TaskOrder {
            task_id: task_id.clone(),
            input_sha256,
            input_len,
            format_hint,
            declared_extension,
            limits,
            wall_clock,
            block_size: input.block_size(),
            passwords,
            ocr,
            ocr_cache,
            ocr_store,
            yara,
        });
        let ticket = self.next_ticket;
        self.next_ticket += 1;
        let mut assigned = Box::new(Assigned {
            task_id,
            ticket,
            order: Some(order),
            input,
            vault,
            ids,
            staged: Vec::new(),
            ir_spill: None,
        });
        match idle {
            Some(slot) => {
                if let Some(entry) = self.slots.get_mut(&slot) {
                    if let Some(order) = assigned.order.take() {
                        let _ = entry.handle.command(Command::Task(order));
                    }
                    entry.state = SlotState::Busy(assigned);
                }
            }
            None => {
                if let Err((failure, assigned)) = self.launch(&kind, Some(assigned)) {
                    let task_id = assigned
                        .map(|assigned| assigned.task_id.clone())
                        .unwrap_or_default();
                    self.run_level(task_id, &kind, failure.reason());
                    return Ok(());
                }
            }
        }
        self.top_up(&kind);
        Ok(())
    }

    fn next(&mut self) -> Option<Completion<'v>> {
        // 不会等到期限：没有结果可交时只在没有进行中的任务才返回。
        match self.next_with_deadline(None) {
            Poll::Ready(done) => done,
            Poll::Pending => None,
        }
    }

    fn next_until(&mut self, deadline: Instant) -> Poll<Option<Completion<'v>>> {
        self.next_with_deadline(Some(deadline))
    }

    fn shutdown(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.cancel.store(true, Ordering::SeqCst);
        if let Some(shared) = &self.shared {
            shared.budget.close();
        }
        for slot in self.slots.values() {
            slot.handle.stop();
            slot.handle.kill();
        }
        let slots = std::mem::take(&mut self.slots);
        for (_, slot) in slots {
            self.retired.push(slot.handle);
        }
        // 等全部会话线程与暂存线程收尾；期间丢掉它们的请求与暂存结果（答复的通道随之断开，代理返回错误，会话结束；
        // 丢掉的暂存随之删除）。
        let started = Instant::now();
        loop {
            self.discard_pending();
            if (self.retired.iter().all(WorkerHandle::is_finished) && self.staging == 0)
                || started.elapsed() > SHUTDOWN_LIMIT
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        for handle in std::mem::take(&mut self.retired) {
            if handle.is_finished() {
                handle.join();
            }
        }
        self.discard_pending();
        // 未交出的结果：暂存的子文件随之删除。
        self.ready.clear();
        // 全部 worker 结束之后才停启动线程（Linux：它是全部 worker 的父进程死亡信号所绑定的线程）。
        drop(self.launcher.take());
    }
}

impl<'s, 'v> Broker<'s, 'v> {
    /// [`Dispatcher::next`] 的主体：有结果就交出；没有进行中的任务返回 `Ready(None)`；`deadline` 为 `Some` 且已到而仍有
    /// 任务在进行时返回 `Pending`。等待按至多 1 秒分段（与原来一样，期间照常清扫丢失与退役的 worker）。
    fn next_with_deadline(&mut self, deadline: Option<Instant>) -> Poll<Option<Completion<'v>>> {
        loop {
            if let Some((completion, held)) = self.ready.pop_front() {
                if let Some(shared) = &self.shared {
                    shared.budget.release_held(held);
                }
                return Poll::Ready(Some(completion));
            }
            if !self.has_work() {
                return Poll::Ready(None);
            }
            let now = Instant::now();
            let wait = Duration::from_secs(1);
            let wait = match deadline {
                Some(deadline) if deadline <= now => return Poll::Pending,
                Some(deadline) => wait.min(deadline - now),
                None => wait,
            };
            match self.events.recv_timeout(wait) {
                Ok(event) => self.handle(event),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {}
            }
            self.drain_staged();
            self.reap_lost();
            self.reap_retired();
        }
    }

    /// 收尾：丢掉已到的事件与暂存结果。
    fn discard_pending(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            drop(event);
        }
        while let Ok(done) = self.staged.try_recv() {
            self.staging = self.staging.saturating_sub(1);
            drop(done);
        }
    }
}

impl Drop for Broker<'_, '_> {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
#[path = "pool_tests.rs"]
mod tests;

/// 降级环境矩阵（规范第 16.2 节，`cargo xtask sandbox-matrix` 的 core 组跑 `matrix_` 开头的用例）与第 16.5 节的补缺。
/// 模块名不带 `matrix_`：按名字过滤时只选中矩阵用例本身，第 16.5 节的用例不跟着进 `sandbox-matrix`。
#[cfg(test)]
#[path = "matrix_tests.rs"]
mod degraded;
