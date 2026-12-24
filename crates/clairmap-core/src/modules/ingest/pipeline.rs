//! 导入流水线：遍历、并行读取与加密、严格按遍历序分组提交（设计 6.5、6.6、6.9、6.10；ING-004、005、012，NFR-001、005）。
//!
//! ```text
//! 遍历线程(walk) ──任务(序号, 条目)──► N 个工作线程 ──结果(序号, 结果)──► 提交线程（调用方所在线程）
//!      ▲                                                          │ 重排缓冲：只取序号 = next 的结果
//!      └── 窗口：已派发而未提交的条目数 ≤ WINDOW=16384，且估算字节 ≤ WINDOW_BYTES=32 MiB ◄──┘
//! ```
//!
//! - **线程**：`std::thread::scope`，不引入异步运行时。遍历线程独占 [`Walker`]，给每个条目算出出处 ID 与条目键，
//!   不必读文件的（被跳过的、失败的、续导时上次已完成的）直接放进重排缓冲，要读的交给工作线程；工作线程只做 I/O、哈希与加密
//!   （[`process_file`]），只借用 `&Vault` 与 `&HmacIds`，不写库，只对 `ing_document` 做只读的存在性查询。
//! - **确定的顺序**：提交线程只取序号等于“下一个”的结果，所以“首次出现”（谁是 `imported`、谁是 `duplicate`）只由遍历序决定，
//!   与线程调度无关。窗口限制了重排缓冲的大小，排在前面的一个超大文件堵住提交时，其余线程仍能在窗口内继续干活。
//!   窗口同时按条目数（`WINDOW`）与估算字节数（`WINDOW_BYTES`，每项的几份路径文本长度之和加固定开销，`WalkItem::window_cost`）限界：
//!   路径短时每项约 1 KB，条目数先到上限（约 16 MiB）；路径很长（深目录、上万个文件）时每项可到几十 KB，字节数先到上限，
//!   窗口里的条目数自动变少，内存不随路径长度放大。窗口至少放得下一项，所以一个超长路径的条目也不会卡死遍历。
//! - **分组提交**：连续的结果凑成一组（至多 [`GROUP_MAX_ITEMS`] 项或 [`GROUP_MAX_MS`] 毫秒），先 `stat` 项目目录
//!   （[`Vault::check_alive`]，缺失即 `ProjectGone`），再在**一个** `OpHandle::write` 里写完这一组的全部行：
//!   文档、对象事实、解析任务入队、出处（`append` 对 `imported` 与 `duplicate` 都写，`remind` 只对 `imported` 写，带批内序号）、
//!   条目（UPSERT，续导时重试的失败项覆盖旧行）与批次计数的增量。判重以数据库的 `ON CONFLICT` 为最终裁决
//!   （[`record_content`]），另一个进程同时导入同内容也安全。组事务遇到数据库忙（`DbError::Busy`：等写锁或提交超时，多个导入进程
//!   并行写同一个项目时 SQLite 的忙处理器不公平，某个进程会连续等不到）不放弃：在总期限 [`BUSY_RETRY_DEADLINE`]（5 分钟）内带抖动退避
//!   持续重试（[`retry_busy`]，收尾与开批次的第一个事务共用它），等待期间照常发进度事件；期限到了才以 `error_class = db_busy` 中止，
//!   批次留在可续状态，重跑同一条命令即续导。
//! - **致命错误与条目级失败**（设计 6.9）：磁盘写满、项目目录不见、完整性问题是致命的：产生它的结果带着序号进入重排缓冲，
//!   提交线程按序走到它时先把它之前的条目提交掉，再中止；其后尚未开始读取的任务丢弃。其余失败是条目级的，记原因码，继续。
//!   对象存储自己的读写失败（`VaultError::Io`）是条目级的 `failed(io_error)`，但提交线程按遍历序数连续的个数，连续
//!   [`STORAGE_IO_ABORT_STREAK`]（64）个升级为致命（`error_class = storage_io`，[`Committer::track_storage`]）：权限或磁盘故障不会
//!   因为再试下一个文件而好转；源文件读取失败、占用（`locked`）、空间不足不计入，任何一个别的结果都把计数清零。
//! - **进度**：提交线程每 250 毫秒与每组提交之后发一次 [`Progress`]（不含路径与名称）。
//! - **内存上界**：`io_threads × INLINE_MAX`（读进内存的小文件）、重排缓冲、`io_threads × 256 KiB`（大文件的哈希与加密缓冲）
//!   与 SQLite 缓存之和，与文件总数、总字节无关；与路径长度也无关（重排缓冲按估算字节限界，上界约 `WINDOW_BYTES` 加一项）；
//!   续导时另有已完成条目键的集合，每项 16 字节。
//!
//! - **备用数据流**（ADR-0036 D67）：工作线程读完宿主后逐条读它的流（[`collect_streams`]），结果挂在宿主的条目上、按宿主的遍历序号
//!   在同一个组事务里提交（[`apply_stream`]，出处挂在宿主的文档下面）；续导时宿主已完成而它的流失败或要重做的，按序号只重试流。
//!
//! 没有不记审计的写事务：全部写入走长操作的写事务（`OpHandle::write`），长操作的 begin / done 两条事件由调用方（`resume.rs`）记。

use std::cell::Cell;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, Scope};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use std::ffi::OsStr;

use clairmap_contracts::ingest::codes::{self, method, reason, relation, status};
use clairmap_platform::source;

use super::content::{
    ContentContext, FileOrigin, ImportGroup, ItemIds, ProvenanceKind, record_import_content,
    stream_item_ids,
};
use super::error::IngestError;
use super::file::{
    FileCtx, FileOutcome, FileShared, HostStreams, ReadyFile, file_origin, host_streams,
    process_file, process_stream,
};
use super::request::ImportPlan;
use super::store::{self, Counts, NewItem};
use super::walk::{Decision, EntryType, ItemText, WalkItem, WalkSummary, Walker, truncate_text};
use super::{
    BUSY_BACKOFF_CAP_MS, BUSY_BACKOFF_START_MS, BUSY_RETRY_DEADLINE, GROUP_MAX_ITEMS, GROUP_MAX_MS,
    ImportRequest, Phase, Progress, STALL_SECS, STORAGE_IO_ABORT_STREAK, WINDOW, WINDOW_BYTES,
};
use crate::infra::db::{Db, DbError, OpHandle, Tx};
use crate::infra::ids::HmacIds;
use crate::infra::vault::{Vault, VaultError};

#[cfg(test)]
use super::fault::{Fault, FaultPlan};

/// 进度事件的最短间隔。
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

// ---------------------------------------------------------------------------------------------
// 续导时上次已完成的条目
// ---------------------------------------------------------------------------------------------

/// 续导时上次已经完成（`imported`、`duplicate`）的条目键集合，外加需要重做的那些。
///
/// 键是条目键（出处 ID 去掉前缀的 32 位十六进制）按 128 位整数排序存放，每项 16 字节，二分查找；
/// `redo` 是最近完成的条目里对象没有通过复核的（掉电可能丢掉最近一组的对象文件），它们从“已完成”里剔除，重新处理。
#[derive(Debug, Default)]
pub(super) struct Completed {
    keys: Vec<u128>,
    redo: HashSet<String>,
    /// 宿主文件已完成、但要重新枚举并重试它的备用数据流的遍历序号（流的条目失败，或流的对象没有通过复核；ADR-0036 D67）。
    stream_seqs: HashSet<u64>,
}

impl Completed {
    /// 没有已完成的条目（新批次）。
    pub(super) fn none() -> Self {
        Self::default()
    }

    /// 由条目键（十六进制文本）与要重做的条目键构造；不是 32 位十六进制的键被忽略。
    pub(super) fn new(keys: impl IntoIterator<Item = u128>, redo: HashSet<String>) -> Self {
        let mut keys: Vec<u128> = keys.into_iter().collect();
        keys.sort_unstable();
        keys.dedup();
        Self {
            keys,
            redo,
            stream_seqs: HashSet::new(),
        }
    }

    /// 带上要重试备用数据流的宿主遍历序号（见 `stream_seqs`）。
    pub(super) fn with_stream_retries(mut self, seqs: HashSet<u64>) -> Self {
        self.stream_seqs = seqs;
        self
    }

    /// 这个已完成的宿主文件（遍历序号 `seq`）要不要重新枚举、重试它的备用数据流。
    pub(super) fn retry_streams(&self, seq: u64) -> bool {
        self.stream_seqs.contains(&seq)
    }

    /// 条目键文本转成集合里的整数形式。
    pub(super) fn parse_key(item_key: &str) -> Option<u128> {
        if item_key.len() == 32 {
            u128::from_str_radix(item_key, 16).ok()
        } else {
            None
        }
    }

    /// 这个条目上次已经完成、本次不必重做。
    pub(super) fn is_done(&self, item_key: &str) -> bool {
        Self::parse_key(item_key).is_some_and(|key| {
            self.keys.binary_search(&key).is_ok() && !self.redo.contains(item_key)
        })
    }

    /// 这个条目上次完成过、但对象没有通过复核，本次要重做。
    pub(super) fn is_redo(&self, item_key: &str) -> bool {
        self.redo.contains(item_key)
    }

    /// 确认完成、本次不重做的条目数。
    pub(super) fn confirmed(&self) -> u64 {
        (self.keys.len() - self.redo.len().min(self.keys.len())) as u64
    }
}

// ---------------------------------------------------------------------------------------------
// 故障注入的入口：测试构建里转给 `FaultPlan`，正式构建里什么也不做
// ---------------------------------------------------------------------------------------------

/// 在注入点上取故障：测试构建里转给 [`FaultPlan`]，正式构建里没有任何代码。
#[derive(Clone, Copy)]
pub(super) struct Faults<'a> {
    #[cfg(test)]
    plan: Option<&'a FaultPlan>,
    #[cfg(not(test))]
    marker: std::marker::PhantomData<&'a ()>,
}

impl<'a> Faults<'a> {
    /// 取请求里的故障计划（正式构建里没有）。
    pub(super) fn of(request: &'a ImportRequest) -> Self {
        #[cfg(test)]
        {
            Self {
                plan: request.fault.as_deref(),
            }
        }
        #[cfg(not(test))]
        {
            let _ = request;
            Self {
                marker: std::marker::PhantomData,
            }
        }
    }

    /// 注入点：有故障就返回要抛出的错误。
    #[cfg(test)]
    pub(super) fn at(&self, point: Fault) -> Option<IngestError> {
        self.plan.and_then(|plan| plan.at(point))
    }

    /// 是否已经注入过“进程被杀”。正式构建恒为假。
    pub(super) fn crashed(&self) -> bool {
        #[cfg(test)]
        {
            self.plan.is_some_and(FaultPlan::crashed)
        }
        #[cfg(not(test))]
        {
            let _ = &self.marker;
            false
        }
    }

    /// 单文件读取的钩子。
    #[cfg(test)]
    fn file_hook(&self) -> Option<super::file::Hook<'a>> {
        self.plan.and_then(FaultPlan::file_hook)
    }

    /// 数据库忙重试的策略：测试可以缩短总期限与退避。
    pub(super) fn busy_policy(&self) -> BusyPolicy {
        #[cfg(test)]
        if let Some(policy) = self.plan.and_then(FaultPlan::busy_policy) {
            return policy;
        }
        BusyPolicy::DEFAULT
    }

    /// 组事务的大小与时间：测试可以覆盖。
    fn group_limits(&self) -> GroupLimits {
        #[cfg(test)]
        if let Some((items, wait_ms)) = self.plan.and_then(FaultPlan::group_limits) {
            return GroupLimits {
                items,
                wait: Duration::from_millis(wait_ms),
            };
        }
        GroupLimits {
            items: GROUP_MAX_ITEMS,
            wait: Duration::from_millis(GROUP_MAX_MS),
        }
    }
}

/// 在注入点上取故障，有则以错误返回（正式构建里展开为空）。
macro_rules! inject {
    ($faults:expr, $point:expr) => {{
        #[cfg(test)]
        {
            if let Some(error) = $faults.at($point) {
                return Err(error);
            }
        }
        #[cfg(not(test))]
        {
            let _ = &$faults;
        }
    }};
}
pub(super) use inject;

/// 组事务的大小与时间。
#[derive(Clone, Copy)]
struct GroupLimits {
    items: usize,
    wait: Duration,
}

// ---------------------------------------------------------------------------------------------
// 数据库忙的重试
// ---------------------------------------------------------------------------------------------

/// 数据库忙重试的策略：总期限与退避（毫秒）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BusyPolicy {
    /// 从第一次尝试起算的总期限；到了仍忙就放弃（`db_busy`）。
    pub(super) deadline: Duration,
    /// 退避的起点，每次失败翻倍。
    pub(super) start_ms: u64,
    /// 退避的上限。
    pub(super) cap_ms: u64,
}

impl BusyPolicy {
    /// 正式运行用的策略（见 [`BUSY_RETRY_DEADLINE`]）。
    pub(super) const DEFAULT: Self = Self {
        deadline: BUSY_RETRY_DEADLINE,
        start_ms: BUSY_BACKOFF_START_MS,
        cap_ms: BUSY_BACKOFF_CAP_MS,
    };
}

/// 抖动后的退避：在 `[step/2, step]` 毫秒之间取。不引入随机数依赖：取自时钟纳秒与进程号再混合，
/// 同时撞上同一把写锁的几个进程时钟纳秒与进程号各不相同，不会步调一致地再次相撞。
pub(super) fn jittered(step_ms: u64) -> Duration {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| u64::from(elapsed.subsec_nanos()));
    let seed = nanos ^ (u64::from(std::process::id()) << 24);
    let mixed = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
    let half = step_ms / 2;
    // 至少 1 毫秒：退避为 0 就成了忙等。
    Duration::from_millis((half + mixed % (step_ms - half + 1)).max(1))
}

/// 睡 `total`，每个进度间隔（250 毫秒）调用一次 `waiting`（让等待期间照常发进度事件）。
fn pause(total: Duration, waiting: &mut impl FnMut()) {
    let mut left = total;
    while !left.is_zero() {
        let slice = left.min(PROGRESS_EVERY);
        thread::sleep(slice);
        left -= slice;
        waiting();
    }
}

/// 数据库忙放弃时交出的错误：统一成 `IngestError::Db(DbError::Busy)`（类别 `db_busy`，命令层映射为可重试的 `CONFLICT`）。
fn busy_exhausted(error: IngestError, db_path: &Path) -> IngestError {
    match error {
        IngestError::Db(DbError::Busy { .. }) => error,
        _ => IngestError::Db(DbError::Busy {
            path: db_path.to_path_buf(),
        }),
    }
}

/// 数据库忙（类别 `db_busy`）时带抖动退避重复 `attempt`，直到成功、遇到别的错误或总期限到了。
///
/// 每次尝试自己也会在 SQLite 里等满 `busy_timeout`（缺省 5 秒）才返回忙，所以总耗时可能超出期限一次尝试的长度。
/// `attempt` 必须可以安全地重做：组事务整个回滚，登记长操作的事务没有登记成功，收尾事务没有收尾。
/// 等待期间每个进度间隔调用一次 `waiting`。期限到了仍忙，返回 `IngestError::Db(DbError::Busy)`。
/// 组提交、收尾与开批次的第一个事务共用它。
pub(super) fn retry_busy<T>(
    policy: BusyPolicy,
    db_path: &Path,
    mut attempt: impl FnMut() -> Result<T, IngestError>,
    mut waiting: impl FnMut(),
) -> Result<T, IngestError> {
    let started = Instant::now();
    let mut step = policy.start_ms.max(1);
    loop {
        match attempt() {
            Err(error) if error.class() == "db_busy" => {
                let elapsed = started.elapsed();
                if elapsed >= policy.deadline {
                    return Err(busy_exhausted(error, db_path));
                }
                pause(jittered(step).min(policy.deadline - elapsed), &mut waiting);
                step = step.saturating_mul(2).min(policy.cap_ms.max(1));
            }
            other => return other,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 线程之间交换的数据
// ---------------------------------------------------------------------------------------------

/// 一个条目的处理结果。
enum Outcome {
    /// 上次已经完成（续导）：不读文件，不写库。
    Resumed,
    /// 跳过（遍历阶段已定，或读取时发现是自身数据、超过大小上限、云占位）。
    Skipped(&'static str),
    /// 条目级失败。
    Failed(&'static str),
    /// 对象存储自己的读写失败：记 `failed(io_error)`，同时参与“连续失败升级为致命”的计数（[`Committer::track_storage`]）。
    StoreFailed(VaultError),
    /// 对象已就绪，等待在事务里记录。
    Ready(Box<ReadyFile>),
}

/// 一个条目连同它的派生 ID 与结果。
struct Entry {
    item: WalkItem,
    ids: ItemIds,
    outcome: Outcome,
    /// 宿主文件上的备用数据流（ADR-0036 D67）：跟在宿主之后、在同一个组事务里提交，出处的 `parent_document_id` 是宿主的文档。
    streams: Vec<StreamEntry>,
}

/// 宿主文件的一条备用数据流的结果（ADR-0036 D67）。条目与宿主同一个遍历序号，条目键与出处 ID 由
/// “宿主绝对路径:流名”派生（[`stream_item_ids`]），所以同一批次重跑不生重复的条目与出处。
struct StreamEntry {
    ids: ItemIds,
    /// 展示形式：“宿主路径:流名”（不可信文本）。
    text: ItemText,
    /// 枚举到的大小（跳过的条目记它）。
    size: u64,
    outcome: Outcome,
}

/// 重排缓冲里的一格：一个条目的结果，或一个致命错误（按序走到它时中止）。
enum Slot {
    Entry(Box<Entry>),
    Fatal(IngestError),
}

/// 派给工作线程的任务。
struct Task {
    slot: u64,
    item: WalkItem,
    ids: ItemIds,
    /// 续导时宿主已完成：不读它的内容，只重新枚举并重试它的备用数据流。
    streams_only: bool,
}

/// 遍历线程对一个条目的安排。
enum Route {
    Worker,
    /// 续导时宿主已完成而它的流要重试（[`Completed::retry_streams`]）。
    StreamsOnly,
    Immediate(Outcome),
}

#[derive(Default)]
struct State {
    tasks: VecDeque<Task>,
    results: BTreeMap<u64, Slot>,
    /// 下一个要提交的格号。
    next_commit: u64,
    /// 已派发的格数（格号 0..dispatched）。
    dispatched: u64,
    /// 窗口的上限：已派发而未提交的格数、估算字节数。
    max_items: usize,
    max_bytes: usize,
    /// 窗口里每个已派发而未提交的格子的估算字节数，队首对应 `next_commit`（致命错误的格子是 0）。
    costs: VecDeque<usize>,
    /// `costs` 之和：窗口里的估算字节数。
    window_bytes: usize,
    /// 遍历线程已结束派发。
    finished: bool,
    /// 出现了致命结果：不再派发。
    stop_push: bool,
    /// 硬中止：提交线程已经出错或结束，所有线程尽快收手。
    abort: bool,
    /// 有线程 panic。
    panicked: bool,
}

impl State {
    fn stopped(&self) -> bool {
        self.stop_push || self.abort
    }

    /// 窗口里还放得下一个估算为 `cost` 字节的条目：条目数与估算字节数都不超限；窗口是空的时候总是放得下
    /// （一个超长路径的条目自己就超过字节上限，也得能进去，否则遍历永远卡住）。
    fn has_room(&self, cost: usize) -> bool {
        let in_flight = self.dispatched - self.next_commit;
        in_flight == 0
            || (in_flight < self.max_items as u64 && self.window_bytes + cost <= self.max_bytes)
    }

    /// 取序号等于“下一个”的结果，同时从窗口里扣掉它的估算字节数。还没有就返回 `None`。
    fn pop_next(&mut self) -> Option<Slot> {
        let slot = self.results.remove(&self.next_commit)?;
        self.next_commit += 1;
        let cost = self.costs.pop_front().unwrap_or(0);
        self.window_bytes = self.window_bytes.saturating_sub(cost);
        Some(slot)
    }
}

/// 三类线程之间的交换：任务队列、重排缓冲与窗口。全部在一把锁下，三个条件变量各管一类等待者。
struct Exchange {
    state: Mutex<State>,
    /// 工作线程等任务。
    task_cv: Condvar,
    /// 提交线程等结果。
    result_cv: Condvar,
    /// 遍历线程等窗口腾出空位。
    window_cv: Condvar,
}

impl Exchange {
    fn new() -> Self {
        Self::with_window(WINDOW, WINDOW_BYTES)
    }

    /// 指定窗口上限（条目数、估算字节数）。
    fn with_window(max_items: usize, max_bytes: usize) -> Self {
        Self {
            state: Mutex::new(State {
                max_items: max_items.max(1),
                max_bytes,
                ..State::default()
            }),
            task_cv: Condvar::new(),
            result_cv: Condvar::new(),
            window_cv: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wake_all(&self) {
        self.task_cv.notify_all();
        self.result_cv.notify_all();
        self.window_cv.notify_all();
    }

    /// 硬中止：所有线程尽快收手。
    fn abort(&self) {
        self.lock().abort = true;
        self.wake_all();
    }

    /// 某个线程 panic：中止，并让提交线程报错（不然它会一直等一个永远不来的结果）。
    fn fail(&self) {
        {
            let mut state = self.lock();
            state.abort = true;
            state.panicked = true;
        }
        self.wake_all();
    }

    /// 派发一个条目；窗口满了就等。返回 `false` 表示已经停止派发。
    fn push(&self, item: WalkItem, ids: ItemIds, route: Route) -> bool {
        let cost = item.window_cost();
        let mut state = self.lock();
        while !state.has_room(cost) && !state.stopped() {
            state = self
                .window_cv
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        if state.stopped() {
            return false;
        }
        let slot = state.dispatched;
        state.dispatched += 1;
        state.costs.push_back(cost);
        state.window_bytes += cost;
        match route {
            Route::Worker | Route::StreamsOnly => {
                let streams_only = matches!(route, Route::StreamsOnly);
                state.tasks.push_back(Task {
                    slot,
                    item,
                    ids,
                    streams_only,
                });
                drop(state);
                self.task_cv.notify_one();
            }
            Route::Immediate(outcome) => {
                state.results.insert(
                    slot,
                    Slot::Entry(Box::new(Entry {
                        item,
                        ids,
                        outcome,
                        streams: Vec::new(),
                    })),
                );
                drop(state);
                self.result_cv.notify_one();
            }
        }
        true
    }

    /// 遍历线程自己的致命错误（出处 ID 算不出来等）：占一格，按序走到它时中止。队列里排在它前面的任务照常处理完。
    fn push_fatal(&self, error: IngestError) {
        let mut state = self.lock();
        let slot = state.dispatched;
        state.dispatched += 1;
        state.costs.push_back(0);
        state.results.insert(slot, Slot::Fatal(error));
        state.stop_push = true;
        drop(state);
        self.wake_all();
    }

    /// 遍历线程结束派发。
    fn finish_dispatch(&self) {
        self.lock().finished = true;
        self.wake_all();
    }

    /// 工作线程取一个任务；没有更多任务了返回 `None`。
    fn next_task(&self) -> Option<Task> {
        let mut state = self.lock();
        loop {
            if state.abort {
                return None;
            }
            if let Some(task) = state.tasks.pop_front() {
                return Some(task);
            }
            if state.stop_push || state.finished {
                return None;
            }
            state = self
                .task_cv
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// 工作线程交回一个结果。致命结果让派发停下来；队列里剩下的任务排在它之后（先进先出），都不再需要，丢弃。
    fn complete(&self, slot: u64, result: Slot) {
        let fatal = matches!(result, Slot::Fatal(_));
        {
            let mut state = self.lock();
            if fatal {
                state.stop_push = true;
                state.tasks.clear();
            }
            state.results.insert(slot, result);
        }
        if fatal {
            self.wake_all();
        } else {
            self.result_cv.notify_one();
        }
    }
}

/// 线程 panic 时通知提交线程（`Drop` 里看 `thread::panicking`）。
struct PanicGuard<'a>(&'a Exchange);

impl Drop for PanicGuard<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.fail();
        }
    }
}

/// 离开作用域（含提前返回与 panic）时让所有线程收手，免得线程作用域等不到它们结束。
struct AbortOnExit<'a>(&'a Exchange);

impl Drop for AbortOnExit<'_> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// 批内共享的计数（进度用）。
#[derive(Default)]
struct Counters {
    files_seen: AtomicU64,
    bytes_done: AtomicU64,
}

/// 各线程共享的只读环境。
struct Env<'a> {
    db: &'a Db,
    vault: &'a Vault,
    ids: &'a HmacIds,
    plan: &'a ImportPlan,
    batch_id: &'a str,
    completed: &'a Completed,
    /// 故障注入（只有测试构建里的工作线程用它）。
    #[cfg(test)]
    faults: Faults<'a>,
    shared: FileShared,
    exchange: Exchange,
    counters: Counters,
}

// ---------------------------------------------------------------------------------------------
// 遍历线程
// ---------------------------------------------------------------------------------------------

fn dispatch(env: &Env<'_>) -> WalkSummary {
    let _guard = PanicGuard(&env.exchange);
    let mut walker = Walker::new(env.plan);
    while let Some(item) = walker.next() {
        env.counters
            .files_seen
            .store(walker.summary().files_seen, Ordering::Relaxed);
        let ids = match item.item_ids(env.ids, env.batch_id) {
            Ok(ids) => ids,
            Err(error) => {
                env.exchange.push_fatal(error);
                break;
            }
        };
        let route = match item.decision {
            Decision::Read if env.completed.is_done(&ids.item_key) => {
                if env.plan.streams && env.completed.retry_streams(item.ordinal) {
                    Route::StreamsOnly
                } else {
                    Route::Immediate(Outcome::Resumed)
                }
            }
            Decision::Read => Route::Worker,
            Decision::Skip(code) => Route::Immediate(Outcome::Skipped(code)),
            Decision::Fail(code) => Route::Immediate(Outcome::Failed(code)),
        };
        if !env.exchange.push(item, ids, route) {
            break;
        }
    }
    env.counters
        .files_seen
        .store(walker.summary().files_seen, Ordering::Relaxed);
    env.exchange.finish_dispatch();
    walker.summary()
}

// ---------------------------------------------------------------------------------------------
// 工作线程
// ---------------------------------------------------------------------------------------------

/// 单文件处理的环境（测试构建里接上故障计划的文件钩子）。
fn file_ctx<'a>(env: &'a Env<'a>) -> FileCtx<'a> {
    let ctx = FileCtx::new(env.db, env.vault, env.ids, env.plan, &env.shared);
    #[cfg(test)]
    let ctx = {
        let mut ctx = ctx;
        ctx.hook = env.faults.file_hook();
        ctx
    };
    ctx
}

/// 宿主文件上的备用数据流逐条读取（ADR-0036 D67）：派生条目键；续导时上次已完成（且不需重做）的不读；流名不合格的记
/// `skipped(invalid_name)`、不打开；其余按普通文件的规则读取（[`process_stream`]）。致命错误整体返回。
fn collect_streams(
    env: &Env<'_>,
    ctx: &FileCtx<'_>,
    item: &WalkItem,
    host: &HostStreams,
) -> Result<Vec<StreamEntry>, IngestError> {
    let host_bytes = item.abs_path.as_os_str().as_encoded_bytes();
    let mut streams = Vec::with_capacity(host.listed.len());
    for stream in &host.listed {
        // 流名含 0x00 时派生失败（NTFS 不允许这样的流名）：没有键就没法记条目，跳过。
        let Ok(ids) = stream_item_ids(
            env.ids,
            env.batch_id,
            host_bytes,
            stream.name.as_encoded_bytes(),
        ) else {
            continue;
        };
        if env.completed.is_done(&ids.item_key) {
            continue;
        }
        let outcome = if source::is_valid_stream_name(&stream.name) {
            match process_stream(ctx, item, host.id, stream) {
                FileOutcome::Ready(ready) => {
                    env.counters
                        .bytes_done
                        .fetch_add(ready.size, Ordering::Relaxed);
                    Outcome::Ready(Box::new(ready))
                }
                FileOutcome::Skipped(code) => Outcome::Skipped(code),
                FileOutcome::Failed(code) => Outcome::Failed(code),
                FileOutcome::StoreFailed(error) => Outcome::StoreFailed(error),
                FileOutcome::Fatal(error) => return Err(error),
            }
        } else {
            Outcome::Skipped(reason::INVALID_NAME)
        };
        streams.push(StreamEntry {
            ids,
            text: stream_text(item, &stream.name, env.plan.limits.max_path_units),
            size: stream.size,
            outcome,
        });
    }
    Ok(streams)
}

/// 流条目的展示形式：绝对路径、相对路径与名称都是“宿主的那一项:流名”（宿主是导入根本身时相对路径取宿主文件名）；
/// 宿主路径或流名有损时，无损字节是宿主路径的无损字节加 `:` 加流名的编码字节。
fn stream_text(item: &WalkItem, name: &OsStr, max_path_bytes: usize) -> ItemText {
    let name_text = name.to_string_lossy();
    let (host_text, host_raw) = source::display(&item.abs_path);
    let mut abs = format!("{host_text}:{name_text}");
    truncate_text(&mut abs, max_path_bytes);
    let abs_raw = (host_raw.is_some() || name.to_str().is_none()).then(|| {
        let mut raw = host_raw.unwrap_or_else(|| host_text.as_bytes().to_vec());
        raw.push(b':');
        raw.extend_from_slice(name.as_encoded_bytes());
        raw
    });
    let host_rel = item.shown.rel.as_deref().unwrap_or(&item.shown.name);
    ItemText {
        abs,
        abs_raw,
        rel: Some(format!("{host_rel}:{name_text}")),
        name: format!("{}:{name_text}", item.shown.name),
    }
}

fn work(env: &Env<'_>) {
    let _guard = PanicGuard(&env.exchange);
    let ctx = file_ctx(env);
    while let Some(Task {
        slot,
        item,
        ids,
        streams_only,
    }) = env.exchange.next_task()
    {
        if streams_only {
            // 续导：宿主上次已完成，只重新枚举并重试它的流；宿主打不开就这次不重试。
            let streams = match host_streams(&ctx, &item) {
                Some(host) => collect_streams(env, &ctx, &item, &host),
                None => Ok(Vec::new()),
            };
            let result = match streams {
                Ok(streams) => Slot::Entry(Box::new(Entry {
                    item,
                    ids,
                    outcome: Outcome::Resumed,
                    streams,
                })),
                Err(error) => Slot::Fatal(error),
            };
            env.exchange.complete(slot, result);
            continue;
        }
        #[allow(unused_mut)]
        let mut outcome = process_file(&ctx, &item);
        #[cfg(test)]
        if let Some(error) = env.faults.at(Fault::FileDone {
            ordinal: item.ordinal,
        }) {
            // 对象存储的错误走与真实读写失败相同的分类（磁盘写满是致命，读写失败是可计数的条目级失败），其余是致命错误
            outcome = match error {
                IngestError::Vault(vault) => super::file::vault_outcome(vault),
                other => FileOutcome::Fatal(other),
            };
        }
        let entry = |item, ids, outcome| {
            Slot::Entry(Box::new(Entry {
                item,
                ids,
                outcome,
                streams: Vec::new(),
            }))
        };
        let result = match outcome {
            FileOutcome::Ready(mut ready) => {
                env.counters
                    .bytes_done
                    .fetch_add(ready.size, Ordering::Relaxed);
                let streams = match ready.streams.take() {
                    Some(host) => collect_streams(env, &ctx, &item, &host),
                    None => Ok(Vec::new()),
                };
                match streams {
                    Ok(streams) => Slot::Entry(Box::new(Entry {
                        item,
                        ids,
                        outcome: Outcome::Ready(Box::new(ready)),
                        streams,
                    })),
                    Err(error) => Slot::Fatal(error),
                }
            }
            FileOutcome::Skipped(code) => entry(item, ids, Outcome::Skipped(code)),
            FileOutcome::Failed(code) => entry(item, ids, Outcome::Failed(code)),
            FileOutcome::StoreFailed(error) => entry(item, ids, Outcome::StoreFailed(error)),
            FileOutcome::Fatal(error) => Slot::Fatal(error),
        };
        env.exchange.complete(slot, result);
    }
}

// ---------------------------------------------------------------------------------------------
// 提交线程
// ---------------------------------------------------------------------------------------------

/// 写一个组事务需要的只读信息。
struct Apply<'a> {
    batch_id: &'a str,
    plan: &'a ImportPlan,
    completed: &'a Completed,
    faults: Faults<'a>,
}

/// 凑组时的结果。
enum Gather {
    /// 凑满了一组。
    Full,
    /// 这一组攒的时间到了（先提交已有的部分）。
    Due,
    /// 全部条目都取完了。
    End,
    /// 走到了一个致命结果。
    Fatal(IngestError),
    /// 有线程 panic。
    Failed,
    /// 该发进度了，什么也没取到。
    Tick,
}

/// 一次流水线的结果。
#[derive(Debug, Clone, Copy)]
pub(super) struct RunOutcome {
    /// 遍历汇总（计数收尾与 `limits_hit` 用）。
    pub(super) summary: WalkSummary,
    /// 本次运行里因对象缺失或损坏而重写的已有对象数。
    pub(super) repaired: u64,
    /// 已消化的条目数（含续导时不必重做的）。
    pub(super) completed: u64,
    /// 读取处理的字节数。
    pub(super) bytes_done: u64,
}

/// 流水线的输入。
pub(super) struct Run<'a> {
    pub(super) db: &'a Db,
    /// 项目目录（写前可用空间预检用）。
    pub(super) project_dir: &'a std::path::Path,
    pub(super) op: &'a OpHandle<'a>,
    pub(super) vault: &'a Vault,
    pub(super) ids: &'a HmacIds,
    pub(super) plan: &'a ImportPlan,
    pub(super) batch_id: &'a str,
    pub(super) completed: &'a Completed,
    pub(super) progress: &'a (dyn Fn(Progress) + Send + Sync),
    pub(super) faults: Faults<'a>,
}

struct Committer<'r, 'e> {
    run: &'r Run<'r>,
    env: &'e Env<'e>,
    apply: Apply<'r>,
    limits: GroupLimits,
    group_no: u64,
    /// 已消化的条目数（含续导时不必重做的）。
    completed: u64,
    repaired: u64,
    /// 上一次发进度的时间（等待数据库忙的期间也要发进度，所以发进度只借 `&self`）。
    last_progress: Cell<Instant>,
    /// 按遍历序数的、连续的对象存储读写失败个数（[`Committer::track_storage`]）。
    store_streak: u32,
}

impl Committer<'_, '_> {
    /// 按遍历序数对象存储读写失败的连续个数：`StoreFailed` 加一，连续 [`STORAGE_IO_ABORT_STREAK`] 个就返回要中止的致命错误
    /// （`error_class = storage_io`）；任何别的结果（成功、复用、跳过、续导、源文件读取失败、占用、空间不足等）都把计数清零。
    /// 调用方先把这个条目放进当前组（它就是 `failed(io_error)`），再返回致命错误：已凑的一组照常提交，之后的条目留给续导。
    fn track_storage(&mut self, entry: &Entry) -> Option<IngestError> {
        let Outcome::StoreFailed(error) = &entry.outcome else {
            self.store_streak = 0;
            return None;
        };
        self.store_streak += 1;
        (self.store_streak >= STORAGE_IO_ABORT_STREAK).then_some(IngestError::Vault(*error))
    }

    /// 凑一组：取序号连续的结果，直到凑满、时间到、取完、遇到致命结果或该发进度。
    fn gather(&mut self, group: &mut Vec<Entry>, started: &mut Option<Instant>) -> Gather {
        let env = self.env;
        let exchange = &env.exchange;
        let mut state = exchange.lock();
        loop {
            if state.panicked {
                return Gather::Failed;
            }
            while group.len() < self.limits.items {
                let Some(slot) = state.pop_next() else {
                    break;
                };
                exchange.window_cv.notify_one();
                match slot {
                    Slot::Entry(entry) => {
                        let abort = self.track_storage(&entry);
                        group.push(*entry);
                        started.get_or_insert_with(Instant::now);
                        if let Some(error) = abort {
                            return Gather::Fatal(error);
                        }
                    }
                    Slot::Fatal(error) => return Gather::Fatal(error),
                }
            }
            if group.len() >= self.limits.items {
                return Gather::Full;
            }
            if state.finished && state.next_commit == state.dispatched {
                return Gather::End;
            }
            let now = Instant::now();
            let tick_due = self.last_progress.get() + PROGRESS_EVERY;
            let group_due = started.map(|since| since + self.limits.wait);
            if !group.is_empty() && group_due.is_some_and(|due| now >= due) {
                return Gather::Due;
            }
            if now >= tick_due {
                return Gather::Tick;
            }
            let until = group_due.map_or(tick_due, |due| due.min(tick_due));
            state = exchange
                .result_cv
                .wait_timeout(state, until.saturating_duration_since(now))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn emit_progress(&self) {
        self.last_progress.set(Instant::now());
        let phase = if self.completed == 0 {
            Phase::Scanning
        } else {
            Phase::Importing
        };
        (self.run.progress)(Progress {
            batch_id: self.run.batch_id.to_string(),
            phase,
            files_seen: self.env.counters.files_seen.load(Ordering::Relaxed),
            completed: self.completed,
            bytes_done: self.env.counters.bytes_done.load(Ordering::Relaxed),
            stalled: self
                .env
                .shared
                .gauge
                .stalled(Duration::from_secs(STALL_SECS)),
        });
    }

    /// 提交一组：先确认项目还在，再在一个写事务里写完（数据库忙时退避重试）。
    fn commit(&mut self, group: &mut Vec<Entry>) -> Result<(), IngestError> {
        if group.is_empty() {
            return Ok(());
        }
        let faults = self.run.faults;
        // 续导时全是已完成的条目：没有要写的。
        if group
            .iter()
            .all(|entry| matches!(entry.outcome, Outcome::Resumed) && entry.streams.is_empty())
        {
            self.completed += group.len() as u64;
            group.clear();
            return Ok(());
        }
        // 导入进程内存里有密钥，Unix 上项目目录被删之后库文件仍可写，所以不能只靠写入失败来发现。
        self.run.vault.check_alive()?;
        inject!(
            faults,
            Fault::BeforeGroup {
                group: self.group_no
            }
        );
        let delta = self.write_group(group)?;
        self.completed += group.len() as u64;
        self.repaired += delta.repaired;
        inject!(
            faults,
            Fault::AfterGroup {
                group: self.group_no
            }
        );
        self.group_no += 1;
        group.clear();
        Ok(())
    }

    /// 写一组：数据库忙（另一个进程占着写锁，等满 `busy_timeout`）时带抖动退避持续重试到总期限，等待期间照常发进度。
    /// 整组在一个事务里，失败就整组回滚，重试是安全的。
    fn write_group(&self, group: &[Entry]) -> Result<Counts, IngestError> {
        retry_busy(
            self.run.faults.busy_policy(),
            self.run.db.path(),
            || {
                self.run
                    .op
                    .write(|tx| apply_group(tx, &self.apply, self.group_no, group))
                    .map_err(IngestError::from)
            },
            || self.emit_progress(),
        )
    }

    /// 取结果、凑组、提交，直到全部条目处理完或出错。
    fn drive(&mut self) -> Result<(), IngestError> {
        let mut group: Vec<Entry> = Vec::new();
        let mut started: Option<Instant> = None;
        loop {
            match self.gather(&mut group, &mut started) {
                Gather::Tick => self.emit_progress(),
                Gather::Full | Gather::Due => {
                    self.commit(&mut group)?;
                    started = None;
                    self.emit_progress();
                }
                Gather::End => {
                    self.commit(&mut group)?;
                    self.emit_progress();
                    return Ok(());
                }
                Gather::Fatal(error) => {
                    // 模拟的进程被杀不提交正在攒的一组；真正的致命错误先把它之前的条目提交掉，再中止。
                    if !self.run.faults.crashed() {
                        self.commit(&mut group)?;
                    }
                    return Err(error);
                }
                Gather::Failed => {
                    return Err(IngestError::Integrity {
                        reason: "导入线程异常终止",
                    });
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 一组的写入
// ---------------------------------------------------------------------------------------------

/// 在一个写事务里写完一组：每个条目的行，加批次计数的增量。返回这一组的增量。
fn apply_group(
    tx: &mut Tx<'_>,
    apply: &Apply<'_>,
    group_no: u64,
    entries: &[Entry],
) -> Result<Counts, IngestError> {
    let now_ms = i64::try_from(tx.hlc().wall_ms).unwrap_or(i64::MAX);
    let mut delta = Counts::default();
    let mut registration =
        ImportGroup::new(apply.plan.category.is_some() || !apply.plan.tags.is_empty());
    for (index, entry) in entries.iter().enumerate() {
        apply_entry(tx, apply, now_ms, entry, &mut delta, &mut registration)?;
        inject!(
            apply.faults,
            Fault::InGroup {
                group: group_no,
                index
            }
        );
        let _ = index;
    }
    let _ = group_no;
    registration.finish(tx)?;
    if !store::add_counts(tx, apply.batch_id, &delta)? {
        return Err(IngestError::Conflict {
            reason: "批次的运行记录已不存在",
        });
    }
    Ok(delta)
}

/// 一个条目在 `ing_item` 里的落点：条目键、遍历序号、种类与路径（展示形式与无损字节）。
#[derive(Clone, Copy)]
struct Place<'a> {
    item_key: &'a str,
    seq: u64,
    entry: &'static str,
    path: &'a str,
    path_raw: Option<&'a [u8]>,
}

impl<'a> Place<'a> {
    /// 遍历产出的条目自己。
    fn of_item(item: &'a WalkItem, ids: &'a ItemIds) -> Self {
        Self {
            item_key: &ids.item_key,
            seq: item.ordinal,
            entry: item.entry.as_str(),
            path: &item.shown.abs,
            path_raw: item.shown.abs_raw.as_deref(),
        }
    }

    /// 宿主条目上的一条备用数据流：与宿主同一个遍历序号，种类是文件。
    fn of_stream(item: &WalkItem, stream: &'a StreamEntry) -> Self {
        Self {
            item_key: &stream.ids.item_key,
            seq: item.ordinal,
            entry: codes::entry::FILE,
            path: &stream.text.abs,
            path_raw: stream.text.abs_raw.as_deref(),
        }
    }
}

/// 写一个条目：跳过与失败的只有条目行；读好的内容走 [`apply_ready`]（文档、对象事实、任务、出处与条目行）；
/// 之后是宿主文件上的备用数据流（[`apply_stream`]，出处挂在宿主的文档下面）。
fn apply_entry(
    tx: &mut Tx<'_>,
    apply: &Apply<'_>,
    now_ms: i64,
    entry: &Entry,
    delta: &mut Counts,
    registration: &mut ImportGroup,
) -> Result<(), IngestError> {
    let Entry {
        item,
        ids,
        outcome,
        streams,
    } = entry;
    let place = Place::of_item(item, ids);
    // 宿主文件的文档：流的出处挂在它下面；宿主没有登记（跳过、失败、源文件变了）就不记它的流。
    let host_document: Option<String> = match outcome {
        Outcome::Resumed if streams.is_empty() => None,
        // 续导时宿主上次已完成、只重试它的流：宿主的文档取自上次的条目行。
        Outcome::Resumed => store::find_item(&tx.query_view(), apply.batch_id, &ids.item_key)?
            .filter(|row| matches!(row.status.as_str(), status::IMPORTED | status::DUPLICATE))
            .and_then(|row| row.document_id),
        Outcome::Skipped(code) => {
            let size = (item.entry == EntryType::File).then_some(item.meta.len);
            put_plain(tx, apply, now_ms, &place, status::SKIPPED, code, size)?;
            if item.entry == EntryType::Dir {
                delta.dirs_skipped += 1;
                if *code == reason::NOT_RECURSIVE {
                    delta.dirs_not_recursive += 1;
                }
            } else {
                delta.skipped += 1;
                delta.files_seen += 1;
            }
            None
        }
        Outcome::Failed(code) => {
            put_plain(tx, apply, now_ms, &place, status::FAILED, code, None)?;
            delta.failed += 1;
            // 失败的目录与不可用的根也算“枚举到的”（与遍历器的 files_seen 一致）。
            delta.files_seen += 1;
            None
        }
        // 对象存储读写失败：对用户同样是 `failed(io_error)`（是否升级为致命在凑组时已判断）
        Outcome::StoreFailed(_) => {
            put_plain(
                tx,
                apply,
                now_ms,
                &place,
                status::FAILED,
                reason::IO_ERROR,
                None,
            )?;
            delta.failed += 1;
            delta.files_seen += 1;
            None
        }
        Outcome::Ready(ready) => {
            let origin = file_origin(item, ready, &ids.provenance_id);
            apply_ready(
                tx,
                apply,
                now_ms,
                item,
                &place,
                ready,
                origin,
                delta,
                registration,
            )?
            .then(|| ready.prepared.document_id.clone())
        }
    };
    if let Some(parent) = host_document {
        for stream in streams {
            apply_stream(
                tx,
                apply,
                now_ms,
                item,
                stream,
                &parent,
                delta,
                registration,
            )?;
        }
    }
    Ok(())
}

/// 写宿主文件上的一条备用数据流（ADR-0036 D67）：跳过与失败的只有条目行（计数同普通文件）；读好的内容按普通文件的规则
/// 登记（[`apply_ready`]），出处 `method = stream`、`relation = stream`、`parent_document_id` 是宿主的文档，不带
/// `Zone.Identifier` 的信息（那是宿主文件的）。
#[allow(clippy::too_many_arguments)]
fn apply_stream(
    tx: &mut Tx<'_>,
    apply: &Apply<'_>,
    now_ms: i64,
    item: &WalkItem,
    stream: &StreamEntry,
    parent: &str,
    delta: &mut Counts,
    registration: &mut ImportGroup,
) -> Result<(), IngestError> {
    let place = Place::of_stream(item, stream);
    match &stream.outcome {
        Outcome::Resumed => {}
        Outcome::Skipped(code) => {
            put_plain(
                tx,
                apply,
                now_ms,
                &place,
                status::SKIPPED,
                code,
                Some(stream.size),
            )?;
            delta.skipped += 1;
            delta.files_seen += 1;
        }
        Outcome::Failed(code) => {
            put_plain(tx, apply, now_ms, &place, status::FAILED, code, None)?;
            delta.failed += 1;
            delta.files_seen += 1;
        }
        Outcome::StoreFailed(_) => {
            put_plain(
                tx,
                apply,
                now_ms,
                &place,
                status::FAILED,
                reason::IO_ERROR,
                None,
            )?;
            delta.failed += 1;
            delta.files_seen += 1;
        }
        Outcome::Ready(ready) => {
            let origin = FileOrigin {
                provenance_id: &stream.ids.provenance_id,
                method: method::STREAM,
                parent_document_id: Some(parent),
                relation: Some(relation::STREAM),
                abs_path: &stream.text.abs,
                path_raw: stream.text.abs_raw.as_deref(),
                rel_path: stream.text.rel.as_deref(),
                file_name: &stream.text.name,
                size: Some(ready.size),
                modified_ms: ready.meta.modified_ms,
                created_ms: ready.meta.created_ms,
                zone_raw: None,
                origin_url: None,
                referrer_url: None,
                zone_id: None,
            };
            if apply_ready(
                tx,
                apply,
                now_ms,
                item,
                &place,
                ready,
                origin,
                delta,
                registration,
            )? {
                // 读到内容并登记的流（新增或重复都算）计入 `streams`；跳过与失败的流只进普通计数。
                delta.streams += 1;
            }
        }
    }
    Ok(())
}

/// 登记读好的一份内容（文件或流）：文档、对象事实、任务与出处（[`record_content`]），再写条目行、加计数。
/// 返回内容是否登记了（续导重做时发现源文件的内容已经变了则没有登记，记 `failed(source_changed)`）。
#[allow(clippy::too_many_arguments)]
fn apply_ready(
    tx: &mut Tx<'_>,
    apply: &Apply<'_>,
    now_ms: i64,
    item: &WalkItem,
    place: &Place<'_>,
    ready: &ReadyFile,
    origin: FileOrigin<'_>,
    delta: &mut Counts,
    registration: &mut ImportGroup,
) -> Result<bool, IngestError> {
    // 上次完成、这次因对象缺失或损坏而重做的条目：先取上次的条目行（沿用状态、出处引用都靠它）。
    let redo = if apply.completed.is_redo(place.item_key) {
        store::find_item(&tx.query_view(), apply.batch_id, place.item_key)?
            .filter(|row| matches!(row.status.as_str(), status::IMPORTED | status::DUPLICATE))
    } else {
        None
    };
    if let Some(previous) = &redo
        && previous.document_id.as_deref() != Some(ready.prepared.document_id.as_str())
    {
        // 两次运行之间源文件的内容变了：重读到的是另一份内容。不改写条目的指向（它仍指向上次的文档与出处，两者一致，
        // 出处也没有被孤立），也不登记新内容；记 `failed(source_changed)`，让用户用新批次重新导入这个文件。
        // 上次那份内容的对象仍然缺失，库里的文档行留给一致性检查报告 `missing`。
        mark_source_changed(tx, apply, now_ms, place, previous, delta)?;
        return Ok(false);
    }
    // 读法只对文件本身生效，备用数据流不继承（D201）。
    let read_as = apply.plan.read_as.filter(|_| {
        origin.method != method::STREAM && super::read_as::supports_name(origin.file_name)
    });
    let root = &apply.plan.roots[item.root];
    let recorded = record_import_content(
        tx,
        &ready.prepared,
        &ContentContext {
            on_duplicate: apply.plan.on_duplicate,
            source: root.source.as_deref(),
            kind: ProvenanceKind::File {
                batch_id: apply.batch_id,
                ordinal: item.ordinal,
                origin,
            },
        },
        registration,
    )?;
    let mut final_status = if recorded.new_document {
        status::IMPORTED
    } else {
        status::DUPLICATE
    };
    let mut counted = true;
    // 出处引用：`append` 写出处时是这次的（出处 ID 由批次与路径确定，重做时与上次是同一个，`ON CONFLICT DO NOTHING`）；
    // `remind` 对已有内容不写出处，重做时就沿用上次条目的引用，不能把它覆盖成空（出处行还在，条目要继续指向它）。
    let mut provenance_id = recorded.provenance_id.clone();
    let mut restored = (final_status == status::DUPLICATE).then_some(recorded.restored);
    if let Some(previous) = &redo {
        // 重做：条目沿用上次的状态，计数不重复（`repaired` 照常加）。
        final_status = if previous.status == status::IMPORTED {
            status::IMPORTED
        } else {
            status::DUPLICATE
        };
        counted = false;
        if final_status == status::DUPLICATE && recorded.restored {
            // `remind` 的重复项上次没写出处；中断期间资料退出了，这次才写出处、重新登记。
            delta.restored += u64::from(previous.restored != Some(true));
        } else {
            // 上次写过出处的这次不会再判为重新登记：沿用上次的标记（旧版记下的没有标记，仍然没有）。
            restored = previous.restored;
        }
        if provenance_id.is_none() {
            provenance_id = previous.provenance_id.clone();
        }
    }
    store::upsert_item(
        tx,
        &NewItem {
            batch_id: apply.batch_id,
            item_key: place.item_key,
            seq: place.seq,
            entry: place.entry,
            status: final_status,
            reason: None,
            provenance_id: provenance_id.as_deref(),
            document_id: Some(&ready.prepared.document_id),
            path: place.path,
            path_raw: place.path_raw,
            size: Some(ready.size),
            finished_ms: now_ms,
            restored,
        },
    )?;
    if recorded.restored
        && let Some(requested) = apply.plan.read_as
    {
        super::read_as::renew_item_outcomes(
            tx,
            apply.batch_id,
            &ready.prepared.document_id,
            requested,
            Some(registration.pending_parse()),
        )?;
    }
    if let Some(requested) = read_as {
        super::read_as::register_item(
            tx,
            apply.batch_id,
            place.item_key,
            &ready.prepared.document_id,
            requested,
            Some(registration.pending_parse()),
        )?;
    }
    delta.repaired += u64::from(ready.prepared.object.repaired);
    if counted {
        delta.files_seen += 1;
        if final_status == status::IMPORTED {
            delta.imported += 1;
            delta.bytes_new += ready.size;
        } else {
            delta.duplicate += 1;
            delta.restored += u64::from(recorded.restored);
            delta.bytes_dup += ready.size;
        }
    }
    Ok(true)
}

/// 重做时发现源文件的内容已经变了：条目改记 `failed(source_changed)`，文档与出处的引用保持上次的样子（不改写指向）。
fn mark_source_changed(
    tx: &mut Tx<'_>,
    apply: &Apply<'_>,
    now_ms: i64,
    place: &Place<'_>,
    previous: &store::ItemRow,
    delta: &mut Counts,
) -> Result<(), IngestError> {
    store::upsert_item(
        tx,
        &NewItem {
            batch_id: apply.batch_id,
            item_key: place.item_key,
            seq: place.seq,
            entry: place.entry,
            status: status::FAILED,
            reason: Some(reason::SOURCE_CHANGED),
            provenance_id: previous.provenance_id.as_deref(),
            document_id: previous.document_id.as_deref(),
            path: place.path,
            path_raw: place.path_raw,
            size: previous.size,
            finished_ms: now_ms,
            restored: None,
        },
    )?;
    // 运行中的实时计数里它上次已经算作新增或重复，这里只加失败数；收尾时计数从条目聚合重算，以条目为准。
    delta.failed += 1;
    Ok(())
}

/// 跳过与失败的条目行（没有文档与出处）。
fn put_plain(
    tx: &mut Tx<'_>,
    apply: &Apply<'_>,
    now_ms: i64,
    place: &Place<'_>,
    state: &str,
    code: &str,
    size: Option<u64>,
) -> Result<(), IngestError> {
    store::upsert_item(
        tx,
        &NewItem {
            batch_id: apply.batch_id,
            item_key: place.item_key,
            seq: place.seq,
            entry: place.entry,
            status: state,
            reason: Some(code),
            provenance_id: None,
            document_id: None,
            path: place.path,
            path_raw: place.path_raw,
            size,
            finished_ms: now_ms,
            restored: None,
        },
    )?;
    Ok(())
}
// ---------------------------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------------------------

fn spawn_error(_: io::Error) -> IngestError {
    IngestError::Integrity {
        reason: "无法创建导入线程",
    }
}

/// 跑完整条流水线：遍历、读取、提交。返回遍历汇总与本次重写的对象数；出错时已提交的各组保留（批次留在可续状态）。
pub(super) fn run(run: &Run<'_>) -> Result<RunOutcome, IngestError> {
    let env = Env {
        db: run.db,
        vault: run.vault,
        ids: run.ids,
        plan: run.plan,
        batch_id: run.batch_id,
        completed: run.completed,
        #[cfg(test)]
        faults: run.faults,
        shared: FileShared::new(run.project_dir.to_path_buf()),
        exchange: Exchange::new(),
        counters: Counters::default(),
    };
    let threads = run.plan.io_threads.max(1);
    thread::scope(|scope| {
        let _abort = AbortOnExit(&env.exchange);
        let walker = spawn(scope, "clairmap-walk".to_string(), || dispatch(&env))?;
        let mut workers = Vec::with_capacity(threads);
        for index in 0..threads {
            match spawn(scope, format!("clairmap-io-{index}"), || work(&env)) {
                Ok(handle) => workers.push(handle),
                // 一个工作线程都起不来才算失败；起来几个算几个。
                Err(error) if workers.is_empty() => return Err(error),
                Err(_) => break,
            }
        }
        let mut committer = Committer {
            run,
            env: &env,
            apply: Apply {
                batch_id: run.batch_id,
                plan: run.plan,
                completed: run.completed,
                faults: run.faults,
            },
            limits: run.faults.group_limits(),
            group_no: 0,
            completed: 0,
            repaired: 0,
            last_progress: Cell::new(Instant::now()),
            store_streak: 0,
        };
        let driven = committer.drive();
        env.exchange.abort();
        let summary = walker.join();
        for worker in workers {
            let _ = worker.join();
        }
        driven?;
        let summary = summary.map_err(|_| IngestError::Integrity {
            reason: "遍历线程异常终止",
        })?;
        Ok(RunOutcome {
            summary,
            repaired: committer.repaired,
            completed: committer.completed,
            bytes_done: env.counters.bytes_done.load(Ordering::Relaxed),
        })
    })
}

fn spawn<'scope, 'env, T: Send + 'scope>(
    scope: &'scope Scope<'scope, 'env>,
    name: String,
    body: impl FnOnce() -> T + Send + 'scope,
) -> Result<thread::ScopedJoinHandle<'scope, T>, IngestError> {
    thread::Builder::new()
        .name(name)
        .spawn_scoped(scope, body)
        .map_err(spawn_error)
}

// ---------------------------------------------------------------------------------------------
// 重排窗口的单元测试（窗口是本文件私有的结构）
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod window_tests {
    //! 重排窗口同时按条目数与估算字节数限界（NFR-001：内存与路径长度无关）：用计数断言，不测进程内存。

    use std::path::PathBuf;
    use std::sync::atomic::AtomicUsize;

    use clairmap_contracts::ingest::codes::method;
    use clairmap_platform::source::{EntryKind, SourceMeta};

    use super::*;
    use crate::modules::ingest::walk::ItemText;

    /// 一个路径长度为 `path_len` 的条目（路径文本各存几份，和遍历产出的一样）。
    fn item(ordinal: u64, path_len: usize) -> WalkItem {
        let text = "p".repeat(path_len);
        WalkItem {
            ordinal,
            root: 0,
            entry: EntryType::File,
            method: method::FOLDER,
            decision: Decision::Skip("hidden"),
            meta: SourceMeta {
                kind: EntryKind::File,
                len: 0,
                modified_ms: None,
                created_ms: None,
                hidden: false,
                system: false,
                transparent: false,
            },
            fs_path: PathBuf::from(&text),
            abs_path: PathBuf::from(&text),
            shown: ItemText {
                abs: text.clone(),
                abs_raw: None,
                rel: Some(text.clone()),
                name: text,
            },
        }
    }

    fn ids(ordinal: u64) -> ItemIds {
        ItemIds {
            provenance_id: format!("prv_{ordinal:032x}"),
            item_key: format!("{ordinal:032x}"),
        }
    }

    /// 窗口里已派发而未提交的条目数与估算字节数。
    fn window_of(exchange: &Exchange) -> (u64, usize) {
        let state = exchange.lock();
        (state.dispatched - state.next_commit, state.window_bytes)
    }

    /// 提交线程取走下一个结果（与 `Committer::gather` 同一个入口），并唤醒遍历线程。
    fn commit_one(exchange: &Exchange) -> bool {
        let taken = exchange.lock().pop_next().is_some();
        exchange.window_cv.notify_one();
        taken
    }

    /// 遍历线程在后台推 `count` 个条目；返回已推进窗口的个数。
    fn spawn_producer<'scope>(
        scope: &'scope thread::Scope<'scope, '_>,
        exchange: &'scope Exchange,
        count: u64,
        path_len: usize,
        pushed: &'scope AtomicUsize,
    ) {
        scope.spawn(move || {
            for ordinal in 0..count {
                let route = Route::Immediate(Outcome::Skipped("hidden"));
                if !exchange.push(item(ordinal, path_len), ids(ordinal), route) {
                    return;
                }
                pushed.fetch_add(1, Ordering::SeqCst);
            }
            exchange.finish_dispatch();
        });
    }

    /// 等到推进的个数稳定（遍历线程被窗口挡住）。
    fn settle(pushed: &AtomicUsize) -> usize {
        let mut last = usize::MAX;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            thread::sleep(Duration::from_millis(100));
            let now = pushed.load(Ordering::SeqCst);
            if now == last || Instant::now() > deadline {
                return now;
            }
            last = now;
        }
    }

    // REQ: NFR-001
    #[test]
    fn nfr_001_long_paths_shrink_the_window_instead_of_growing_memory() {
        // 窗口的字节上限 64 KiB、条目上限 40：短路径（每项约 1 KB）时条目数先到上限；路径长（每项几 KB 到几十 KB）时字节先到上限，
        // 窗口里的条目数只有几个，估算字节数始终不超过上限加一项。
        let (max_items, max_bytes) = (40, 64 * 1024);
        for (path_len, expect_items) in [(10usize, 40u64), (2_000, 0), (10_000, 0)] {
            let exchange = Exchange::with_window(max_items, max_bytes);
            let pushed = AtomicUsize::new(0);
            thread::scope(|scope| {
                // 断言失败时也要让遍历线程收手，否则线程作用域永远等它。
                let _abort = AbortOnExit(&exchange);
                spawn_producer(scope, &exchange, 5_000, path_len, &pushed);
                let settled = settle(&pushed) as u64;
                let (in_flight, bytes) = window_of(&exchange);
                assert_eq!(settled, in_flight, "没有提交时，推进的就是窗口里的");
                let one = item(0, path_len).window_cost();
                if expect_items > 0 {
                    assert_eq!(in_flight, expect_items, "短路径：条目数先到上限");
                } else {
                    assert!(
                        in_flight < max_items as u64 && in_flight >= 1,
                        "长路径：条目数少于条目上限，实际 {in_flight}"
                    );
                    assert!(
                        bytes <= max_bytes + one,
                        "估算字节不超过上限加一项：{bytes} > {max_bytes} + {one}"
                    );
                    // 每项估算约五份路径文本：窗口里的项数与路径长度成反比。
                    let expected = (max_bytes / one) as u64;
                    assert!(
                        in_flight.abs_diff(expected) <= 1,
                        "{in_flight} 与按字节算的 {expected} 相差太多"
                    );
                }
                // 提交线程取走一项就腾出空间，遍历线程继续（窗口始终有界）。
                let before = pushed.load(Ordering::SeqCst);
                for _ in 0..50 {
                    // 遍历线程腾出空间后才会再推一项：取不到时稍等一下。
                    let mut taken = false;
                    for _ in 0..400 {
                        if commit_one(&exchange) {
                            taken = true;
                            break;
                        }
                        thread::sleep(Duration::from_millis(5));
                    }
                    assert!(taken, "窗口里总有可取的结果");
                    let (in_flight, bytes) = window_of(&exchange);
                    assert!(in_flight <= max_items as u64);
                    assert!(bytes <= max_bytes + one, "{bytes}");
                    thread::sleep(Duration::from_millis(2));
                }
                assert!(pushed.load(Ordering::SeqCst) > before, "腾出空间后遍历继续");
            });
        }
    }

    // REQ: NFR-001
    #[test]
    fn nfr_001_one_path_longer_than_the_whole_byte_budget_still_gets_through_alone() {
        // 窗口至少放得下一项：单个条目自己就超过字节上限，也不能让遍历永远卡住。
        let exchange = Exchange::with_window(1000, 4 * 1024);
        let huge = item(0, 40_000);
        assert!(huge.window_cost() > 4 * 1024);
        assert!(exchange.push(huge, ids(0), Route::Immediate(Outcome::Skipped("hidden"))));
        let pushed = AtomicUsize::new(0);
        thread::scope(|scope| {
            let _abort = AbortOnExit(&exchange);
            // 第二项要等第一项被提交才放得下。
            scope.spawn(|| {
                assert!(exchange.push(
                    item(1, 40_000),
                    ids(1),
                    Route::Immediate(Outcome::Skipped("hidden"))
                ));
                pushed.fetch_add(1, Ordering::SeqCst);
            });
            thread::sleep(Duration::from_millis(200));
            assert_eq!(
                pushed.load(Ordering::SeqCst),
                0,
                "窗口里已有一项，第二项等着"
            );
            assert!(commit_one(&exchange));
            let deadline = Instant::now() + Duration::from_secs(10);
            while pushed.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(pushed.load(Ordering::SeqCst), 1, "提交了第一项，第二项进来");
        });
        // 取空之后字节数回到 0（没有记账漂移）。
        while commit_one(&exchange) {}
        assert_eq!(window_of(&exchange).1, 0);
    }

    // REQ: NFR-001
    #[test]
    fn nfr_001_the_estimated_cost_covers_every_copy_of_the_path() {
        let long = item(0, 5_000);
        let short = item(0, 50);
        // 五份以上的路径文本都算：fs_path、abs_path、展示的绝对路径、相对路径、文件名。
        assert!(long.window_cost() >= 5 * 5_000);
        assert!(short.window_cost() < 2_000);
        let mut with_raw = item(0, 100);
        with_raw.shown.abs_raw = Some(vec![0u8; 300]);
        assert!(with_raw.window_cost() >= item(0, 100).window_cost() + 300);
    }
}
