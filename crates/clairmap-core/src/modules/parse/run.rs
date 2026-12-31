//! 消费循环（规范第 14.2 节的运行序列；调用约定见模块文档）。只面向 [`Lane`]。

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::Poll;
use std::thread;
use std::time::{Duration, Instant};

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::config::SandboxLevel;
use clairmap_contracts::worker::{AttemptResult, MagicFamily, Missing, NetBasis, Reason};

use super::detail::{self, MinLevel, Summary};
use super::estimate::{self, DocMeta, EXACT_LIMIT, Models};
use super::lane::{Lane, LaneDone, Published};
use super::{ParseError, ParseOutcome, ParseProgress, ParseRequest};
use crate::commands::{LongTreeDecision, LongTreePrompt, ParsePrompts};
use crate::infra::db::{
    Db, DbError, OpError, OpHandle, OpSpec, Query, SqlError, SqlErrorKind, Tx, WriteError,
};
use crate::infra::jobs::{self, Claimed, Finished, RunCounts, reason_class};
use crate::infra::sandbox::{AttemptOutcome, LevelOutcome, Prepared, platform_max_level};
use crate::modules::ingest::{BUSY_BACKOFF_CAP_MS, BUSY_BACKOFF_START_MS, BUSY_RETRY_DEADLINE};
use crate::modules::project::{ProjectError, ProjectSession, ProjectState};

/// 数据库忙重试的策略：总期限与退避（毫秒）。缺省同导入（5 分钟，50 毫秒起翻倍到 1 秒）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BusyPolicy {
    pub(crate) deadline: Duration,
    pub(crate) start_ms: u64,
    pub(crate) cap_ms: u64,
}

impl BusyPolicy {
    const DEFAULT: Self = Self {
        deadline: BUSY_RETRY_DEADLINE,
        start_ms: BUSY_BACKOFF_START_MS,
        cap_ms: BUSY_BACKOFF_CAP_MS,
    };
}

/// 故障注入（只在测试构建里存在）。
#[cfg(test)]
pub(crate) struct ParseFault {
    /// 处理完这么多个结果之后模拟进程被杀。
    pub(crate) crash_after: Option<u64>,
    /// 测试可以在收到已校验的 IR、尚未提交时阻塞消费线程。
    pub(crate) before_commit: Option<fn(&mut crate::infra::sandbox::StagedIr<'_>)>,
    /// 从第几个写事务起（从 1 数）一律报数据库忙。
    pub(crate) busy_from: Option<u64>,
    /// 数据库忙重试的策略（测试不必等 5 分钟）。
    pub(crate) busy: Option<BusyPolicy>,
    /// 已开始的写事务数。
    pub(crate) writes: AtomicU64,
}

#[cfg(test)]
impl ParseFault {
    pub(crate) fn new() -> Self {
        Self {
            crash_after: None,
            before_commit: None,
            busy_from: None,
            busy: None,
            writes: AtomicU64::new(0),
        }
    }
}

/// 写事务里的失败。
enum StepError {
    /// SQL 失败。
    Sql(SqlError),
    /// 提交暂存的结果（IR 落库、发布暂存的子文件）失败：放弃这次结果（事务回滚），本次尝试以这个原因结束。
    Publish(Reason),
    /// 收尾时 `expand` 批次记 `done` 失败（[`Lane::settle_run`]）：长操作改用不带这一步的收尾。
    Finish(Reason),
}

impl From<SqlError> for StepError {
    fn from(error: SqlError) -> Self {
        Self::Sql(error)
    }
}

impl OpError for StepError {
    fn error_class(&self) -> &'static str {
        match self {
            Self::Sql(error) => error.error_class(),
            Self::Publish(reason) | Self::Finish(reason) => reason_class(*reason),
        }
    }
}

/// 一次写的结果：成功、提交失败（事务已回滚）。
enum Wrote<R> {
    Ok(R),
    Publish(Reason),
}

/// 运行中止的原因（数据库层面）。
enum Halt {
    /// 数据库忙到期限。
    Busy,
    /// 其他数据库或审计错误。
    Db(DbError),
    /// 测试：模拟进程被杀。
    #[cfg(test)]
    Crash,
}

fn is_busy(error: &WriteError<StepError>) -> bool {
    match error {
        WriteError::Db(DbError::Busy { .. }) => true,
        WriteError::Db(DbError::Sql(sql)) | WriteError::Op(StepError::Sql(sql)) => {
            sql.kind() == SqlErrorKind::Busy
        }
        _ => false,
    }
}

fn into_halt(error: WriteError<StepError>) -> Halt {
    match error {
        WriteError::Db(DbError::Busy { .. }) => Halt::Busy,
        WriteError::Db(error) => Halt::Db(error),
        WriteError::Op(StepError::Sql(sql)) => Halt::Db(DbError::Sql(sql)),
        WriteError::Op(StepError::Publish(_)) => Halt::Db(DbError::InvalidOptions("发布结果失败")),
        // 只在收尾事务里出现，收尾不走这里。
        WriteError::Op(StepError::Finish(reason)) => {
            Halt::Db(DbError::InvalidOptions(reason_class(reason)))
        }
        WriteError::Audit(audit) | WriteError::OpAndAudit { audit, .. } => {
            Halt::Db(DbError::Audit(audit))
        }
    }
}

/// 一个进行中的任务。
struct Inflight {
    claimed: Claimed,
    /// 本次运行里已经改派过一次（第二次改派按 `unsupported` 结束）。
    redirected: bool,
}

/// 停止取新任务的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// 达到数量限制。
    Limit,
    /// 运行级原因：已认领未派出的任务放回队列，进行中的取完后以它中止。
    RunLevel(Reason),
}

/// 一次消费运行的状态。
struct Run<'a, 'db, L: Lane> {
    session: &'a ProjectSession,
    op: &'a OpHandle<'db>,
    lane: &'a mut L,
    policy: BusyPolicy,
    #[cfg(test)]
    fault: Option<&'a super::ParseFault>,
    limit: Option<u64>,
    batch: Option<(Instant, u64)>,
    stop_batch: Option<&'a (dyn Fn() -> bool + Sync)>,
    inflight: HashMap<String, Inflight>,
    /// 本次运行认领各任务的时刻（任务 ID → 时刻）：提交结果时算这个任务占用并发槽位的时间（`job_attempt.slot_ms`，耗时估算的
    /// 样本）。改派不重置；任务离开进行中时删去。
    claimed_at: HashMap<String, Instant>,
    /// 已构造、还没交给 broker 的派发（`submit` 交还的排在最前）。
    pending: VecDeque<(String, L::Job)>,
    /// 已交给 broker、还没取回结果的任务数。
    submitted: usize,
    /// 本次运行待重试的任务（排在全部其他任务之后）。
    retry: VecDeque<String>,
    retry_set: BTreeSet<String>,
    /// 本次运行取过、此刻又回到队列里的任务（重试、运行级原因放回）：算已知总数时不把它们再算成新任务。
    requeued: BTreeSet<String>,
    /// 本次运行认领过的任务（数量限制按它算）。
    seen: BTreeSet<String>,
    stop: Option<Stop>,
    net_basis: Option<NetBasis>,
    completions: u64,
    /// 进度事件的“已知总数”（D68 第 6 点：随展开增长）：开始时是队列里的任务数，之后是新入队的子文件累计上去的，
    /// 只增不减（已结束的尝试数 + 进行中的任务数 + 还排着的任务数，取历次的最大值）。不报进度时不用。
    known_total: u64,
    /// 进度回调（没有给时不报）。
    progress: Option<&'a (dyn Fn(super::ParseProgress) + Send + Sync)>,
    /// 耗时估算与长树提醒的状态（ADR-0036 D62 第 3 点）。
    cost: Cost,
    /// 交互钩子（适配层接上的，或非交互的实现）。
    prompts: Arc<dyn ParsePrompts>,
    /// 正在等回答的长树提醒（在别的线程上问）：等回答期间消费循环照常处理别的树，只不取这棵树的任务。
    prompt: Option<PendingPrompt>,
    /// 等着问的树（一次只问一棵；前面的答了再问下一棵）：（根任务 ID，阈值，这棵树的预计耗时合计，问题）。它们的任务同样先不取。
    prompt_queue: VecDeque<(String, u32, u64, LongTreePrompt)>,
    /// 提醒在等回答（正在问或排在后面）的树（根任务 ID）：取任务时跳过。
    waiting: BTreeSet<String>,
    /// 本次运行里被暂缓的任务数（结果数据的 `held`）。
    held: u64,
    /// 本次运行里展开并发布为文档的子文件数（结果数据的 `children_published`）。
    children_published: u64,
}

/// 耗时估算的状态（ADR-0036 D62 第 3 点）。模型先用随包初值，第一次要逐棵树估算时才按本项目的成功尝试拟合一次；文档的输入
/// （长度与种类）按运行记住。进度事件的剩余时间按认领、重新入队与子文件入队增减（只在报进度时维护）。
/// 一个正在等回答的长树提醒：问题在别的线程上问（适配层的实现会阻塞在终端上），消费循环照常处理别的树，
/// 只不取这棵树的任务；回答到了在下一次循环里生效。
struct PendingPrompt {
    /// 树根任务的 ID。
    root: String,
    /// 问的时候这棵树的阈值（分钟）：“继续”时它翻一倍。
    threshold: u32,
    /// 问的时候这棵树还排着的任务的预计耗时合计（毫秒）：“暂缓”时从剩余时间里扣掉。
    millis: u64,
    /// 问问题的线程。
    answer: thread::JoinHandle<LongTreeDecision>,
}

/// 有提醒在等回答时，等 worker 结果一次最多等这么久，然后回去看回答到了没有。
const PROMPT_POLL: Duration = Duration::from_millis(200);

/// 进行中的任务交来的 OCR 识别结果多久写一次缓存（ADR-0038 D86 第 4 点：边收边存，不等任务结束）。
const OCR_FLUSH: Duration = Duration::from_secs(2);

/// 估算查文档输入（[`Lane::doc_meta`]）用的读快照：已经在 `Db::read` 的闭包里时用那个快照（[`Source::View`]）；不在时现开一个
/// （[`Source::Db`]）。读连接的锁不可重入：在闭包里再开读快照会在同一线程上自锁，整个运行卡死（切片 5 的修复）。
#[derive(Clone, Copy)]
enum Source<'q, 'c> {
    View(&'q Query<'c>),
    Db(&'q Db),
}

impl Source<'_, '_> {
    fn doc_meta<L: Lane>(self, lane: &L, subject: &str) -> Option<DocMeta> {
        match self {
            Source::View(view) => lane.doc_meta(view, subject),
            Source::Db(db) => db
                .read(|view| Ok(lane.doc_meta(view, subject)))
                .ok()
                .flatten(),
        }
    }
}

struct Cost {
    /// 要不要估算：报进度（剩余时间）或 `parse.confirm_minutes` 大于 0（提醒）时才要。
    enabled: bool,
    /// 维护剩余时间（只在报进度时）。
    tracking: bool,
    /// 实际的并发数（`prepare` 给出的）。
    workers: u32,
    /// 提醒阈值（分钟）；0 为从不提醒。
    confirm_minutes: u32,
    /// 模型：先是随包初值，拟合之后是本项目的（`fitted` 为真）。
    models: Models,
    fitted: bool,
    /// 文档的输入（按文档 ID）：估算与进度都按它查，查过的不再查库。
    known: HashMap<String, DocMeta>,
    /// 还排在队列里（`queued`）的任务的预计耗时合计（毫秒，未除并发数；只在报进度时维护）。
    pending_millis: u64,
    /// 进行中的任务的预计耗时合计（毫秒；按整个耗时算——不知道各自进行到哪了，宁可多估）。
    inflight_millis: u64,
    /// 每棵树里还排着的任务（`queued` 与 `held`）的预计耗时合计（毫秒，未除并发数）：随认领、重排、展开增减。第一次见到
    /// 一棵树时逐个算（[`Cost::tree_millis`]），之后只是查表——判断“这棵树超没超过阈值”不必每次逐个估算。拟合之后清空。
    trees: HashMap<String, u64>,
    /// 每棵树的生效阈值（分钟）：用户选了“继续”的树翻过倍。
    thresholds: HashMap<String, u32>,
    /// 用户选了“暂缓”的树（根任务 ID）：之后它新展开出的子文件在同一事务里跟着暂缓，不再问。
    held_trees: BTreeSet<String>,
    /// 本次运行里预计耗时超过阈值的树（根任务 ID）。
    long_trees: BTreeSet<String>,
    /// 用户选了“本次都继续”：不再问任何一棵树（照常估算与计数）。
    continue_all: bool,
}

/// 记忆的文档输入条数上限：超过就清空重来（队列有一百万个任务时内存仍有界）。
const KNOWN_LIMIT: usize = 200_000;

impl Cost {
    fn new(enabled: bool, tracking: bool, workers: u32, confirm_minutes: u32) -> Self {
        Self {
            enabled,
            tracking,
            workers: workers.max(1),
            confirm_minutes,
            models: Models::builtin(),
            fitted: false,
            known: HashMap::new(),
            pending_millis: 0,
            inflight_millis: 0,
            trees: HashMap::new(),
            thresholds: HashMap::new(),
            held_trees: BTreeSet::new(),
            long_trees: BTreeSet::new(),
            continue_all: false,
        }
    }

    /// 按本项目的成功尝试拟合模型（一次运行只做一次；已经拟合过或失败过就不再做）。估算尽力而为：拟合失败时继续用随包初值。
    fn fit<L: Lane>(&mut self, view: &Query<'_>, lane: &L) {
        if self.fitted {
            return;
        }
        match Models::fit(view, &mut |subject: &str| lane.doc_meta(view, subject)) {
            Ok(models) => {
                self.models = models;
                self.fitted = true;
            }
            Err(_) => self.fitted = true,
        }
    }

    /// 文档的预计耗时（毫秒）：输入先查记住的，没有再问 lane；查不到的文档为 0。
    fn millis_of<L: Lane>(&mut self, source: Source<'_, '_>, lane: &L, subject: &str) -> u64 {
        self.meta_of(source, lane, subject)
            .map_or(0, |meta| self.models.millis_for(meta))
    }

    /// 文档的输入：先查记住的，没有再问 lane（在 `source` 的读快照里）并记住；查不到（文档已删、读失败）为 `None`。
    fn meta_of<L: Lane>(
        &mut self,
        source: Source<'_, '_>,
        lane: &L,
        subject: &str,
    ) -> Option<DocMeta> {
        match self.known.get(subject) {
            Some(meta) => Some(*meta),
            None => {
                let meta = source.doc_meta(lane, subject)?;
                if self.known.len() >= KNOWN_LIMIT {
                    self.known.clear();
                }
                self.known.insert(subject.to_string(), meta);
                Some(meta)
            }
        }
    }

    /// 开始时整个队列里还排着的任务的预计耗时合计（逐个算，超过 [`EXACT_LIMIT`] 按平均值放大）。
    fn init<L: Lane>(&mut self, view: &Query<'_>, lane: &L) {
        let Ok((total, subjects)) = jobs::pending_subjects(view, None, EXACT_LIMIT) else {
            return;
        };
        let mut millis = 0_u64;
        let mut counted = 0_u64;
        for subject in &subjects {
            let cost = self.millis_of(Source::View(view), lane, subject);
            millis = millis.saturating_add(cost);
            counted += u64::from(cost > 0);
        }
        if total > subjects.len() as u64 && counted > 0 {
            millis = millis.div_ceil(counted).saturating_mul(total);
        }
        self.pending_millis = millis;
    }

    /// 模型换了（拟合之后）重算剩余时间：按此刻还排着的任务重新过一遍；每棵树的合计作废，下次用到时重算。
    fn recompute<L: Lane>(&mut self, view: &Query<'_>, lane: &L) {
        self.trees.clear();
        if self.tracking {
            self.init(view, lane);
        }
    }

    /// 这棵树里还排着的任务的预计耗时合计（毫秒）：第一次见到这棵树时逐个算（先按本项目的成功尝试拟合模型），之后查表。
    /// 读库失败为 `None`（调用方当没有超过）。
    fn tree_millis<L: Lane>(&mut self, view: &Query<'_>, lane: &L, root: &str) -> Option<u64> {
        if !self.fitted {
            // 普通文档和未展开子件的办公文件都有根任务，但没有剩余树可估。
            // 先查当前树的水位，免得每个流水线短批重新读取全项目的历史样本。
            if jobs::pending_count(view, Some(root)).ok()? == 0 {
                return Some(0);
            }
            self.fit(view, lane);
            self.recompute(view, lane);
        }
        if let Some(millis) = self.trees.get(root) {
            return Some(*millis);
        }
        let models = self.models;
        let estimate = estimate::estimate_tree(
            view,
            Some(root),
            self.workers,
            0,
            &models,
            &mut |subject: &str| self.meta_of(Source::View(view), lane, subject),
        )
        .ok()?;
        let millis = estimate.millis;
        self.trees.insert(root.to_string(), millis);
        Some(millis)
    }

    /// 用户暂缓了一棵树：它还排着的任务（合计 `millis`）进了 `held`，不再算在队列里；之后它新展开出的子文件跟着暂缓、不再问。
    fn hold(&mut self, root: &str, millis: u64) {
        self.held_trees.insert(root.to_string());
        self.trees.remove(root);
        if self.tracking {
            self.pending_millis = self.pending_millis.saturating_sub(millis);
        }
    }

    /// 认领了一个任务：它离开队列、进入进行中。不估算时什么也不做（不为它查库）。
    fn on_claim<L: Lane>(&mut self, db: &Db, lane: &L, claimed: &Claimed) {
        if !self.enabled {
            return;
        }
        let cost = self.millis_of(Source::Db(db), lane, &claimed.subject_id);
        if self.tracking {
            self.pending_millis = self.pending_millis.saturating_sub(cost);
            self.inflight_millis = self.inflight_millis.saturating_add(cost);
        }
        self.sub_tree(&claimed.root_task_id, cost);
    }

    /// 一个任务结束了（任何结果）：离开进行中。
    fn on_settled<L: Lane>(&mut self, db: &Db, lane: &L, claimed: &Claimed) {
        if self.tracking {
            let cost = self.millis_of(Source::Db(db), lane, &claimed.subject_id);
            self.inflight_millis = self.inflight_millis.saturating_sub(cost);
        }
    }

    /// 一个任务回到了队列（重试、运行级原因放回）。
    fn on_requeue<L: Lane>(&mut self, db: &Db, lane: &L, claimed: &Claimed) {
        if self.tracking {
            let cost = self.millis_of(Source::Db(db), lane, &claimed.subject_id);
            self.pending_millis = self.pending_millis.saturating_add(cost);
        }
    }

    /// 一个容器发布了一批子文件（已入队）：计入队列与这棵树。
    fn on_children(&mut self, root: &str, enqueued: &[(String, DocMeta)]) {
        let mut total = 0_u64;
        for (subject, meta) in enqueued {
            if self.known.len() >= KNOWN_LIMIT {
                self.known.clear();
            }
            self.known.insert(subject.clone(), *meta);
            total = total.saturating_add(self.models.millis_for(*meta));
        }
        if self.tracking {
            self.pending_millis = self.pending_millis.saturating_add(total);
        }
        self.sub_tree(root, 0);
        if let Some(millis) = self.trees.get_mut(root) {
            *millis = millis.saturating_add(total);
        }
    }

    /// 这棵树的合计减去 `cost`（查得到的树才维护；没见过的树第一次用到时整体算）。
    fn sub_tree(&mut self, root: &str, cost: u64) {
        if let Some(millis) = self.trees.get_mut(root) {
            *millis = millis.saturating_sub(cost);
        }
    }

    /// 剩余时间（秒，按并发数折算）：队列里的加进行中的（后者按整个耗时算，宁可多估）。
    fn remaining_secs(&self) -> u64 {
        self.pending_millis
            .saturating_add(self.inflight_millis)
            .div_ceil(u64::from(self.workers))
            .div_ceil(1000)
    }
}

impl<L: Lane> Run<'_, '_, L> {
    /// 每个任务结束后报一次进度（只有计数与剩余时间）。
    fn report(&mut self) {
        if !self.progress.is_some() {
            return;
        }
        // 已知总数 = 本次运行取过的任务（含进行中的）加队列里还没取过的；重试、放回的任务取过，不再算新任务（D68 第 6 点）。
        // 读不到队列长度（不应发生）就按 0：总数只会少算这一次，下一次事件改正。
        let queued = self.session.db.read(jobs::queued_count).unwrap_or(0);
        let seen = self.seen.len() as u64;
        self.known_total = self
            .known_total
            .max(seen.saturating_add(queued.saturating_sub(self.requeued.len() as u64)));
        let remaining_secs = if self.cost.tracking {
            self.cost.remaining_secs()
        } else {
            0
        };
        if let Some(progress) = self.progress {
            progress(ParseProgress {
                taken: self.seen.len() as u64,
                total: self.known_total,
                completed: self.completions,
                remaining_secs,
            });
        }
    }

    /// 一个写事务，数据库忙时带退避重试到期限。发布失败不重试，交给调用方。
    fn write<R>(
        &mut self,
        mut body: impl FnMut(&mut Tx<'_>, &mut L) -> Result<R, StepError>,
    ) -> Result<Wrote<R>, Halt> {
        let started = Instant::now();
        let mut step = self.policy.start_ms.max(1);
        loop {
            #[cfg(test)]
            let injected = self.fault.is_some_and(|fault| {
                let n = fault.writes.fetch_add(1, Ordering::SeqCst) + 1;
                fault.busy_from.is_some_and(|from| n >= from)
            });
            #[cfg(not(test))]
            let injected = false;
            let lane = &mut *self.lane;
            let result = if injected {
                Err(WriteError::Db(DbError::Busy {
                    path: self.session.db.path().to_path_buf(),
                }))
            } else {
                self.op.write(|tx| body(tx, lane))
            };
            match result {
                Ok(value) => return Ok(Wrote::Ok(value)),
                Err(WriteError::Op(StepError::Publish(reason))) => {
                    return Ok(Wrote::Publish(reason));
                }
                Err(error) if is_busy(&error) => {
                    let elapsed = started.elapsed();
                    if elapsed >= self.policy.deadline {
                        return Err(Halt::Busy);
                    }
                    thread::sleep(Duration::from_millis(step).min(self.policy.deadline - elapsed));
                    step = step.saturating_mul(2).min(self.policy.cap_ms.max(1));
                }
                Err(error) => return Err(into_halt(error)),
            }
        }
    }

    fn changed_claim_allowed(
        tx: &mut Tx<'_>,
        lane: &L,
        claimed: &Claimed,
    ) -> Result<bool, StepError> {
        if super::reading_revision::claim_allowed(&tx.query_view(), claimed, |ocr, model, note| {
            lane.changed_sources_ready(ocr, model, note)
        })? {
            return Ok(true);
        }
        jobs::cancel_changed_task(tx, claimed)?;
        crate::modules::navigation::refresh(tx, &claimed.subject_id, false)?;
        Ok(false)
    }

    /// 认领下一个任务：先按取任务顺序取新任务（未达数量限制时），再取本次运行待重试的。
    fn claim(&mut self) -> Result<Option<Claimed>, Halt> {
        if self.stop_batch.is_some_and(|stop| stop()) {
            self.stop.get_or_insert(Stop::Limit);
            return Ok(None);
        }
        let op_id = self.op.id().to_string();
        let taken = self.seen.len() as u64;
        let may_take_new = self.limit.is_none_or(|limit| taken < limit)
            && self
                .batch
                .is_none_or(|(deadline, slots)| taken < slots || Instant::now() < deadline);
        if may_take_new {
            let skip = self.retry_set.clone();
            // 提醒在等回答的树先不取（别的树照常）。
            let waiting: Vec<String> = self.waiting.iter().cloned().collect();
            let Wrote::Ok(claimed) = self.write(|tx, lane| {
                while let Some(claimed) = jobs::claim_next_excluding(
                    tx,
                    &op_id,
                    &[jobs::JobKind::Parse],
                    &skip,
                    &waiting,
                )? {
                    if Self::changed_claim_allowed(tx, lane, &claimed)? {
                        return Ok(Some(claimed));
                    }
                }
                Ok(None)
            })?
            else {
                return Ok(None);
            };
            if claimed.is_some() {
                #[cfg(test)]
                crate::runtime::test_support::reparse_kill_checkpoint("claimed");
                return Ok(claimed);
            }
        }
        while let Some(task_id) = self.retry.pop_front() {
            self.retry_set.remove(&task_id);
            if let Wrote::Ok(Some(claimed)) =
                self.write(|tx, lane| match jobs::claim(tx, &task_id, &op_id)? {
                    Some(claimed) if Self::changed_claim_allowed(tx, lane, &claimed)? => {
                        Ok(Some(claimed))
                    }
                    _ => Ok(None),
                })?
            {
                return Ok(Some(claimed));
            }
        }
        if !may_take_new {
            self.stop.get_or_insert(Stop::Limit);
        }
        Ok(None)
    }

    /// 尽量把任务交给 broker：先交还被 `Busy` 退回的，再认领新的，直到 broker 没有空位、队列空或停止取新任务。
    fn fill(&mut self) -> Result<(), Halt> {
        loop {
            if let Some(Stop::RunLevel(reason)) = self.stop {
                // 已认领未派出的任务放回队列（不算尝试）。
                while let Some((task_id, _job)) = self.pending.pop_front() {
                    self.release(&task_id, reason)?;
                }
                return Ok(());
            }
            // broker 可能把刚认领的任务退回；让行时由收尾事务归还认领，不再启动它。
            if self.stop_batch.is_some_and(|stop| stop()) {
                self.stop.get_or_insert(Stop::Limit);
                return Ok(());
            }
            if let Some((task_id, job)) = self.pending.pop_front() {
                match self.lane.submit(job) {
                    Ok(()) => {
                        self.submitted += 1;
                        continue;
                    }
                    Err(job) if self.submitted > 0 => {
                        self.pending.push_front((task_id, job));
                        return Ok(());
                    }
                    Err(_job) => {
                        // 一个进行中的任务也没有，broker 仍然没有空位：起不来 worker，按运行级原因处理。
                        self.stop = Some(Stop::RunLevel(Reason::WorkerUnavailable));
                        self.release(&task_id, Reason::WorkerUnavailable)?;
                        continue;
                    }
                }
            }
            // 达到数量限制（`Stop::Limit`）之后不再取新任务，但本次运行里待重试的任务照常取回（重试不另算，
            // `ParseRequest::limit`）；`claim` 在没有可取的时候自己返回 `None`。
            let Some(claimed) = self.claim()? else {
                return Ok(());
            };
            self.seen.insert(claimed.task_id.clone());
            self.claimed_at
                .insert(claimed.task_id.clone(), Instant::now());
            self.requeued.remove(&claimed.task_id);
            self.cost.on_claim(&self.session.db, &*self.lane, &claimed);
            match self.lane.build(&claimed) {
                Ok(job) => {
                    let task_id = claimed.task_id.clone();
                    self.inflight.insert(
                        task_id.clone(),
                        Inflight {
                            claimed,
                            redirected: false,
                        },
                    );
                    self.pending.push_back((task_id, job));
                }
                Err(reason) => {
                    let outcome = AttemptOutcome::bare(AttemptResult::Failed, Some(reason));
                    self.settle(claimed, outcome, None, None, None)?;
                }
            }
        }
    }

    /// 把一个已认领、未派出的任务以运行级原因放回队列（删去未结束的尝试记录，不算尝试）。
    fn release(&mut self, task_id: &str, reason: Reason) -> Result<(), Halt> {
        if let Some(entry) = self.inflight.remove(task_id) {
            let outcome = AttemptOutcome::bare(AttemptResult::Failed, Some(reason));
            self.settle(entry.claimed, outcome, None, None, None)?;
        }
        Ok(())
    }

    /// 在一个写事务里结束一次尝试（D54 第 4 点）：
    ///
    /// - 结果 `done`：条件提交成功后，在**同一事务**里把暂存的 IR 写进 `prs_*`、取代上一代、发布暂存的子文件（[`Lane::commit`]）；
    ///   任一步失败则事务回滚、放弃这次结果，本次尝试以那个原因重记一次失败（任务按第 12.5 节重试或进 `failed`）；
    /// - 结果 `unsupported` 且 `family` 有值（认得出但这一版不能解析，D51 第 5 点）：条件提交成功后，在同一事务里写一行没有块的
    ///   结果行（[`Lane::commit_unsupported`]）；写失败同样放弃重来；
    /// - 结果 `blocked`（`password_required`，切片 5 起；ADR-0036 D63 第 3 点）：条件提交把任务记 `blocked` 后，在同一事务里
    ///   落库已发出的 IR 与未加密成员的子文件（[`Lane::commit_blocked`]），`password_index` 有值时给口令本记一次成功；
    ///   写失败同样放弃重来；
    /// - 其余结果：只做条件提交。
    ///
    /// 返回发布的子文件（[`Published`]；没有发布为空）：调用方据它估算这棵树（[`Run::after_expand`]）。
    #[allow(clippy::too_many_arguments)]
    fn settle(
        &mut self,
        claimed: Claimed,
        outcome: AttemptOutcome,
        staged: Option<L::Staged>,
        family: Option<MagicFamily>,
        password_index: Option<u32>,
    ) -> Result<Published, Halt> {
        let budget = self.lane.budget(&claimed.task_id);
        let mut staged = staged;
        let mut published = Published::default();
        // 用户已经暂缓了这棵树（它选“暂缓”时这个任务正在进行）：它发布出的子文件在同一事务里跟着暂缓。
        let held_tree = self.cost.held_trees.contains(&claimed.root_task_id);
        let mut held_here = 0_u64;
        let claimed_at = self.claimed_at.get(&claimed.task_id).copied();
        let first = self.write(|tx, lane| {
            if matches!(outcome.result, AttemptResult::Done | AttemptResult::Blocked)
                && !Self::changed_claim_allowed(tx, lane, &claimed)?
            {
                return Ok(Finished::Lost);
            }
            let finished = jobs::finish_with_budget(tx, &claimed, &outcome, budget)?;
            match &finished {
                Finished::Committed {
                    result: AttemptResult::Done,
                    ..
                } => {
                    if let Some(staged) = staged.take() {
                        published = lane
                            .commit(tx, &claimed, &outcome, staged)
                            .map_err(StepError::Publish)?;
                        if held_tree {
                            held_here = super::hold_tree(tx, &claimed.root_task_id)?;
                        }
                    }
                }
                Finished::Committed {
                    result: AttemptResult::Blocked,
                    ..
                } => {
                    if let Some(staged) = staged.take() {
                        published = lane
                            .commit_blocked(tx, &claimed, &outcome, staged, password_index)
                            .map_err(StepError::Publish)?;
                    }
                }
                Finished::Committed {
                    result: AttemptResult::Unsupported,
                    ..
                } if family.is_some()
                    && !jobs::is_changed_parse(&tx.query_view(), &claimed.task_id)? =>
                {
                    lane.commit_unsupported(tx, &claimed, &outcome, family)
                        .map_err(StepError::Publish)?;
                }
                _ => {}
            }
            if matches!(finished, Finished::Committed { .. }) {
                crate::modules::navigation::refresh(tx, &claimed.subject_id, false)?;
            }
            record_slot(tx, &claimed, &finished, claimed_at)?;
            Ok(finished)
        })?;
        let finished = match first {
            Wrote::Ok(finished) => {
                #[cfg(test)]
                if matches!(
                    finished,
                    Finished::Committed {
                        result: AttemptResult::Done,
                        ..
                    }
                ) {
                    crate::runtime::test_support::reparse_kill_checkpoint("published");
                }
                finished
            }
            Wrote::Publish(reason) => {
                // 发布失败：事务回滚，这次没有发布任何子文件。
                published = Published::default();
                held_here = 0;
                let mut failed = outcome.clone();
                failed.result = AttemptResult::Failed;
                failed.reason = Some(reason);
                match self.write(|tx, _| {
                    let finished = jobs::finish_with_budget(tx, &claimed, &failed, budget)?;
                    if matches!(finished, Finished::Committed { .. }) {
                        crate::modules::navigation::refresh(tx, &claimed.subject_id, false)?;
                    }
                    record_slot(tx, &claimed, &finished, claimed_at)?;
                    Ok(finished)
                })? {
                    Wrote::Ok(finished) => finished,
                    // 第二次没有提交，不会走到这里。
                    Wrote::Publish(_) => Finished::Lost,
                }
            }
        };
        self.held = self.held.saturating_add(held_here);
        self.after_finish(&claimed, finished);
        Ok(published)
    }

    fn after_finish(&mut self, claimed: &Claimed, finished: Finished) {
        let task_id = &claimed.task_id;
        self.claimed_at.remove(task_id);
        self.cost.on_settled(&self.session.db, &*self.lane, claimed);
        match finished {
            Finished::Redirected { next } => {
                // 只有改派路径会得到它；那里自己处理。这里不会到达，保守地按丢失处理。
                let _ = next;
                self.inflight.remove(task_id);
                self.lane.forget(task_id);
            }
            Finished::Lost => {
                self.inflight.remove(task_id);
                self.lane.forget(task_id);
            }
            Finished::Released => {
                self.inflight.remove(task_id);
                self.lane.forget(task_id);
                self.requeued.insert(task_id.clone());
                self.cost.on_requeue(&self.session.db, &*self.lane, claimed);
                if !matches!(self.stop, Some(Stop::RunLevel(_))) {
                    self.stop = Some(Stop::RunLevel(Reason::WorkerUnavailable));
                }
            }
            Finished::Committed { state, .. } => {
                self.inflight.remove(task_id);
                self.lane.forget(task_id);
                if state == jobs::TaskState::Queued {
                    self.requeued.insert(task_id.clone());
                    self.cost.on_requeue(&self.session.db, &*self.lane, claimed);
                    if self.retry_set.insert(task_id.clone()) {
                        self.retry.push_back(task_id.clone());
                    }
                }
            }
        }
    }

    /// 一个容器任务提交了子文件（D62 第 3 点的判断时机）：累计发布的个数，新入队的子文件计入剩余时间，然后估算这棵树。
    /// 用户已经暂缓的树，新子文件已在提交的同一个事务里暂缓（不算还排着的）。
    fn after_expand(&mut self, claimed: &Claimed, published: &Published) -> Result<(), Halt> {
        self.children_published = self.children_published.saturating_add(published.count);
        if !self.cost.enabled {
            return Ok(());
        }
        if !self.cost.held_trees.contains(&claimed.root_task_id) {
            self.cost
                .on_children(&claimed.root_task_id, &published.enqueued);
        }
        self.check_tree(claimed)
    }

    /// 这棵树里还排着的任务的预计耗时超过了阈值就问用户（D62 第 3 点）：
    ///
    /// 1. 先看这棵树的合计（[`Cost::trees`]：随认领、重排、展开增减，第一次见到时逐个算），按并发数折算后到不了阈值就不逐个估算；
    /// 2. 逐个估算（子文件的长度已知，种类按扩展名查，除以并发数；含暂缓的），不超过阈值为止；
    /// 3. 超过了：记入 `long_trees`；用户选了“本次都继续”之外，问一次——“继续”则这棵树的阈值翻一倍（再翻一倍才会再问），
    ///    “暂缓”则这棵树还排着的任务进 `held`（单独一个写事务，没有别的改动），“本次都继续”则本次运行不再问。
    ///
    /// 估算与暂缓尽力而为：读库失败就当没有超过（不因为估算让运行失败）。
    fn check_tree(&mut self, claimed: &Claimed) -> Result<(), Halt> {
        // 用户已经暂缓过这棵树：不再问（它新展开出的子文件已在提交的同一个事务里跟着暂缓）。这棵树的上一次提醒还在等回答
        // （进行中的容器又展开了一批）：不重复问，回答按整棵树生效。
        if self.cost.confirm_minutes == 0
            || self.cost.held_trees.contains(&claimed.root_task_id)
            || self.waiting.contains(&claimed.root_task_id)
        {
            return Ok(());
        }
        let root = claimed.root_task_id.clone();
        let threshold = self
            .cost
            .thresholds
            .get(&root)
            .copied()
            .unwrap_or(self.cost.confirm_minutes);
        let workers = self.cost.workers;
        let tree_millis = self
            .session
            .db
            .read(|view| -> Result<Option<u64>, SqlError> {
                Ok(self.cost.tree_millis(view, &*self.lane, &root))
            });
        let Ok(Some(tree_millis)) = tree_millis else {
            return Ok(());
        };
        if tree_millis.div_ceil(u64::from(workers)).div_ceil(1000)
            <= u64::from(threshold).saturating_mul(60)
        {
            return Ok(());
        }
        let Cost { models, known, .. } = &mut self.cost;
        let lane = &*self.lane;
        let estimate = self.session.db.read(|view| {
            let mut meta_of = |subject: &str| {
                known.get(subject).copied().or_else(|| {
                    let meta = lane.doc_meta(view, subject)?;
                    if known.len() >= KNOWN_LIMIT {
                        known.clear();
                    }
                    known.insert(subject.to_string(), meta);
                    Some(meta)
                })
            };
            estimate::estimate_tree(view, Some(&root), workers, threshold, models, &mut meta_of)
        });
        let estimate = match estimate {
            Ok(estimate) if estimate.exceeds() => estimate,
            _ => return Ok(()),
        };
        self.cost.long_trees.insert(root.clone());
        if self.cost.continue_all {
            return Ok(());
        }
        self.ask(
            root,
            threshold,
            estimate.millis,
            LongTreePrompt {
                document_id: self
                    .session
                    .db
                    .read(|view| jobs::subject_of(view, &claimed.root_task_id))
                    .ok()
                    .flatten()
                    .unwrap_or_default(),
                children: estimate.documents,
                bytes: estimate.bytes,
                estimated_secs: estimate.remaining_secs,
                confirm_minutes: threshold,
                doubled: threshold != self.cost.confirm_minutes,
            },
        );
        Ok(())
    }

    /// 把一次长树提醒交给交互钩子：没有别的提醒在等就在另一个线程上问，否则排在后面（一次只问一棵）。从现在起这棵树的
    /// 任务先不取，直到回答生效（[`Run::apply_decision`]）。
    fn ask(&mut self, root: String, threshold: u32, millis: u64, prompt: LongTreePrompt) {
        self.waiting.insert(root.clone());
        if self.prompt.is_some() {
            self.prompt_queue
                .push_back((root, threshold, millis, prompt));
            return;
        }
        let prompts = Arc::clone(&self.prompts);
        let answer = thread::spawn(move || prompts.confirm_long_tree(&prompt));
        self.prompt = Some(PendingPrompt {
            root,
            threshold,
            millis,
            answer,
        });
    }

    /// 回答到了就让它生效，然后接着问排着的下一棵；没到什么都不做。返回是否有回答生效了。
    fn poll_prompt(&mut self) -> Result<bool, Halt> {
        if !self
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.answer.is_finished())
        {
            return Ok(false);
        }
        let prompt = self.prompt.take().expect("有提醒在等回答");
        let decision = prompt.answer.join().unwrap_or(LongTreeDecision::Continue);
        self.apply_decision(prompt.root, prompt.threshold, prompt.millis, decision)?;
        Ok(true)
    }

    /// 队列只剩需要确认的树时等回答。协作调用继续检查预算与让行。
    fn wait_prompt(&mut self) -> Result<(), Halt> {
        if self.stop_batch.is_some() {
            thread::sleep(PROMPT_POLL);
            return Ok(());
        }
        let Some(prompt) = self.prompt.take() else {
            return Ok(());
        };
        let decision = prompt.answer.join().unwrap_or(LongTreeDecision::Continue);
        self.apply_decision(prompt.root, prompt.threshold, prompt.millis, decision)
    }

    /// 让一个回答生效并从等回答的树里去掉这棵树；之后排着的下一棵接着问。
    fn apply_decision(
        &mut self,
        root: String,
        threshold: u32,
        millis: u64,
        decision: LongTreeDecision,
    ) -> Result<(), Halt> {
        match decision {
            LongTreeDecision::Continue => {
                self.waiting.remove(&root);
                self.cost
                    .thresholds
                    .insert(root, threshold.saturating_mul(2));
            }
            LongTreeDecision::ContinueAll => {
                // 本次运行不再问：排着的都不问了，它们的树照常处理。
                self.cost.continue_all = true;
                self.prompt_queue.clear();
                self.waiting.clear();
            }
            LongTreeDecision::Hold => {
                let Ok(Wrote::Ok(held)) = self.write(|tx, _| Ok(super::hold_tree(tx, &root)?))
                else {
                    return Ok(());
                };
                self.held = self.held.saturating_add(held);
                self.cost.hold(&root, millis);
                self.waiting.remove(&root);
            }
        }
        if let Some((root, threshold, millis, prompt)) = self.prompt_queue.pop_front() {
            self.ask(root, threshold, millis, prompt);
        }
        Ok(())
    }

    /// 处理一个结束的任务。
    fn complete(&mut self, done: LaneDone<L::Staged>) -> Result<(), Halt> {
        let Some(entry) = self.inflight.get(&done.task_id) else {
            return Ok(()); // 不认识的任务：丢弃暂存
        };
        self.submitted = self.submitted.saturating_sub(1);
        self.completions += 1;
        if let Some(basis) = done.net_basis {
            self.net_basis = Some(detail::weakest(self.net_basis, basis));
        }
        let claimed = entry.claimed.clone();
        let redirected_before = entry.redirected;
        let mut outcome = done.outcome;
        if let Some(reason) = outcome.reason
            && reason.is_run_level()
        {
            // 运行级原因：不再取新任务，进行中的照常取完。
            self.stop = Some(Stop::RunLevel(reason));
            self.inflight.remove(&claimed.task_id);
            self.settle(claimed, outcome, None, None, None)?;
            self.report();
            return Ok(());
        }
        let mut family = None;
        if outcome.result == AttemptResult::Redirected {
            match (redirected_before, done.redirect_to) {
                (false, Some(detected)) => return self.redirect(claimed, outcome, detected),
                // 第二次改派、或没有给出魔数族：任务记 unsupported（第 7.5 节）；有族时仍写一行结果行（D51 第 5 点）。
                (_, detected) => {
                    outcome.result = AttemptResult::Unsupported;
                    outcome.reason = None;
                    family = detected;
                }
            }
        } else if outcome.result == AttemptResult::Unsupported {
            // 容器内细分后“暂不支持”的格式（ADR-0036 D60 第 5 点）：worker 以 unsupported 结束并给出细分后的族，写进结果行。
            family = done.redirect_to;
        }
        let published = self.settle(
            claimed.clone(),
            outcome,
            Some(done.staged),
            family,
            done.password_index,
        )?;
        self.after_expand(&claimed, &published)?;
        self.report();
        Ok(())
    }

    /// 改派（第 7.5 节）：目标种类没有登记 → `unsupported`；构造派发失败 → 这次尝试以那个原因失败；否则在一个写事务里把本次尝试记
    /// `redirected` 并开下一次尝试，再派给目标种类。
    fn redirect(
        &mut self,
        claimed: Claimed,
        mut outcome: AttemptOutcome,
        family: MagicFamily,
    ) -> Result<(), Halt> {
        let job = match self.lane.rebuild(&claimed, family) {
            // 改派目标没有登记（本切片的全部二进制族）：任务记 `unsupported`，并写一行没有块的结果行（D51 第 5 点）。
            None => {
                outcome.result = AttemptResult::Unsupported;
                outcome.reason = None;
                self.settle(claimed, outcome, None, Some(family), None)?;
                return Ok(());
            }
            Some(Err(reason)) => {
                outcome.result = AttemptResult::Failed;
                outcome.reason = Some(reason);
                self.settle(claimed, outcome, None, None, None)?;
                return Ok(());
            }
            Some(Ok(job)) => job,
        };
        let budget = self.lane.budget(&claimed.task_id);
        let finished = match self
            .write(|tx, _| Ok(jobs::finish_with_budget(tx, &claimed, &outcome, budget)?))?
        {
            Wrote::Ok(finished) => finished,
            Wrote::Publish(_) => Finished::Lost,
        };
        match finished {
            Finished::Redirected { next } => {
                let task_id = next.task_id.clone();
                self.inflight.insert(
                    task_id.clone(),
                    Inflight {
                        claimed: next,
                        redirected: true,
                    },
                );
                self.pending.push_back((task_id, job));
            }
            other => self.after_finish(&claimed, other),
        }
        Ok(())
    }

    /// 把会话交来的 OCR 识别结果写进缓存（ADR-0038 D86 第 4 点）。数据库忙与其他写错误照别的写处理。
    fn flush_ocr(&mut self) -> Result<(), Halt> {
        if !self.lane.ocr_pending() {
            return Ok(());
        }
        if let Wrote::Ok(()) = self.write(|tx, lane| lane.store_ocr(tx).map_err(StepError::Sql))? {
            self.lane.ocr_stored();
        }
        Ok(())
    }

    /// 主循环：填满 broker，取一个结果，直到没有进行中的任务。
    fn drive(&mut self) -> Result<(), Halt> {
        loop {
            self.poll_prompt()?;
            self.fill()?;
            if self.submitted == 0 {
                if self.prompt.is_some() && !self.stop_batch.is_some_and(|stop| stop()) {
                    // 只剩等回答的那棵树：阻塞到回答为止（回答之后它的任务才可能被取）。
                    self.wait_prompt()?;
                    continue;
                }
                return Ok(());
            }
            // 不在 worker 结果上无限等：有提醒在等回答时等一小会儿就回去看回答到了没有；其余时候定期把进行中的任务交来的 OCR
            // 结果写进缓存（D86 第 4 点），这样任务中途超时或崩溃后重试只做剩下的图。
            let wait = if self.prompt.is_some() {
                PROMPT_POLL
            } else {
                OCR_FLUSH
            };
            let done = match self.lane.next_until(Instant::now() + wait) {
                Poll::Ready(done) => done,
                Poll::Pending => {
                    self.flush_ocr()?;
                    continue;
                }
            };
            // 先写这个任务（和别的任务）已交来的 OCR 结果，再提交它的结果：提交失败或结果被放弃时缓存照样留着。
            self.flush_ocr()?;
            let Some(done) = done else {
                // broker 说没有进行中的任务而我们以为有：不再等；它们由收尾事务放回队列。
                if self.prompt.is_some() && !self.stop_batch.is_some_and(|stop| stop()) {
                    self.wait_prompt()?;
                    continue;
                }
                return Ok(());
            };
            #[cfg(test)]
            let done = {
                let mut done = done;
                if let Some(hook) = self.fault.and_then(|fault| fault.before_commit) {
                    L::before_commit(&mut done.staged, hook);
                }
                done
            };
            self.complete(done)?;
            #[cfg(test)]
            if self
                .fault
                .and_then(|fault| fault.crash_after)
                .is_some_and(|after| self.completions >= after)
            {
                return Err(Halt::Crash);
            }
        }
    }
}

/// 在提交结果的写事务的最后记下这个任务占用并发槽位的时间（`job_attempt.slot_ms`，ADR-0036 D62 第 3 点的估算样本）：从本次
/// 运行认领它起，到此刻（IR 落库与子文件发布都已在本事务里做完，只差提交）。只记真正结束了的尝试（[`Finished::Committed`]）；
/// 不知道认领时刻（不应发生）就不记。数据库忙重试时整个闭包重跑，时间按重跑那一刻算。
fn record_slot(
    tx: &mut Tx<'_>,
    claimed: &Claimed,
    finished: &Finished,
    claimed_at: Option<Instant>,
) -> Result<(), StepError> {
    if let (Finished::Committed { .. }, Some(at)) = (finished, claimed_at) {
        let millis = u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
        jobs::record_slot(tx, &claimed.attempt_id, millis)?;
    }
    Ok(())
}

/// 收尾时的等级汇总（结果数据与 done / failed 事件共用）。
struct Levels {
    level: SandboxLevel,
    missing: BTreeSet<Missing>,
    degraded: bool,
}

fn levels(counts: &RunCounts, expected: &LevelOutcome) -> Levels {
    let (level, missing) = match counts.lowest_level {
        Some(level) => (level, counts.missing.clone()),
        None => (expected.level, expected.missing.iter().copied().collect()),
    };
    let degraded = level < platform_max_level(clairmap_platform::sandbox::Platform::current());
    Levels {
        level,
        missing,
        degraded,
    }
}

/// 登记之后复核项目状态（规则同导入）：只有 `active` 才继续。
fn recheck<'db>(
    op: OpHandle<'db>,
    request: &ParseRequest<'_>,
) -> Result<OpHandle<'db>, ParseError> {
    let Some(probe) = &request.state_probe else {
        return Ok(op);
    };
    // 失败事件的 `error_class` 取自错误本身（`ParseError::class`），两处不会写岔。
    let error = match probe.state() {
        Ok(ProjectState::Active) => return Ok(op),
        Ok(ProjectState::Archived) => ParseError::Archived,
        Ok(_) => ParseError::StateChanged {
            error_class: "state_changed",
        },
        Err(ProjectError::NotFound) => ParseError::StateChanged {
            error_class: "project_gone",
        },
        Err(_) => ParseError::StateChanged {
            error_class: "state_unknown",
        },
    };
    let _ = op.abort(error.class());
    Err(error)
}

/// 带忙重试地登记长操作。
fn begin_op<'db>(
    session: &'db ProjectSession,
    spec: &OpSpec,
    policy: BusyPolicy,
) -> Result<OpHandle<'db>, ParseError> {
    let started = Instant::now();
    let mut step = policy.start_ms.max(1);
    loop {
        match session.db.begin_op(spec.clone()) {
            Ok(op) => return Ok(op),
            Err(DbError::Busy { .. }) if started.elapsed() < policy.deadline => {
                thread::sleep(Duration::from_millis(step));
                step = step.saturating_mul(2).min(policy.cap_ms.max(1));
            }
            Err(error) => return Err(error.into()),
        }
    }
}

/// 执行一次消费运行（运行序列见模块文档）。`lane.shutdown` 在任何返回路径上都恰好调用一次（模拟崩溃除外）。
pub(super) fn execute<L: Lane>(
    session: &ProjectSession,
    request: &ParseRequest<'_>,
    lane: &mut L,
) -> Result<ParseOutcome, ParseError> {
    #[cfg(test)]
    let fault = request.fault.as_deref();
    #[cfg(test)]
    let policy = fault
        .and_then(|fault| fault.busy)
        .unwrap_or(BusyPolicy::DEFAULT);
    #[cfg(not(test))]
    let policy = BusyPolicy::DEFAULT;
    // 小批的写锁由调度器负责退避；不要在消费运行里按整场解析的策略重试。
    let policy = if request
        .batch_time
        .as_ref()
        .is_some_and(|slice| slice.stop.is_some())
    {
        BusyPolicy {
            deadline: Duration::ZERO,
            ..policy
        }
    } else {
        policy
    };
    let min = MinLevel {
        level: request.run.config.min_level,
        source: request.min_level_source,
    };
    let spec_for = |expected: Option<&LevelOutcome>| {
        OpSpec::new(AuditAction::Parse, session.via)
            .target(session.id.clone())
            .exclusive()
            .detail(detail::begin(request.trigger, min, expected))
    };

    // 第 4–6 步：探测、读回、卷自检、预启动。
    let prepared: Prepared = match lane.prepare() {
        Ok(prepared) => prepared,
        Err(abort) => {
            lane.shutdown();
            let op = begin_op(session, &spec_for(abort.expected.as_ref()), policy)?;
            let extra = detail::aborted(
                min,
                abort.expected.as_ref(),
                &abort.unprotected,
                abort.reason == Reason::LocationUnprotected,
            );
            op.abort_with(reason_class(abort.reason), extra)?;
            return Err(ParseError::Unavailable { abort });
        }
    };

    // 第 3 步：登记独占长操作。
    let op = match begin_op(session, &spec_for(Some(&prepared.expected)), policy) {
        Ok(op) => op,
        Err(error) => {
            lane.shutdown();
            return Err(error);
        }
    };
    let op = match recheck(op, request) {
        Ok(op) => op,
        Err(error) => {
            lane.shutdown();
            return Err(error);
        }
    };
    lane.begin();

    let tracking = request.progress.is_some();
    let known_total = if tracking {
        session.db.read(jobs::queued_count).unwrap_or(0)
    } else {
        0
    };
    let mut run = Run {
        session,
        op: &op,
        lane,
        policy,
        #[cfg(test)]
        fault,
        limit: request.limit,
        // 至少给每个并发槽一次派发机会，避免冷启动起停开销把批次压成串行。
        batch: request.batch_time.as_ref().map(|slice| {
            let warmup_slots = if slice.stop.is_some() {
                0
            } else {
                prepared.workers
            };
            (Instant::now() + slice.time, u64::from(warmup_slots))
        }),
        stop_batch: request.batch_time.as_ref().and_then(|slice| slice.stop),
        inflight: HashMap::new(),
        claimed_at: HashMap::new(),
        pending: VecDeque::new(),
        submitted: 0,
        retry: VecDeque::new(),
        retry_set: BTreeSet::new(),
        requeued: BTreeSet::new(),
        seen: BTreeSet::new(),
        stop: None,
        net_basis: None,
        completions: 0,
        known_total,
        progress: request.progress,
        cost: Cost::new(
            tracking || request.confirm_minutes > 0,
            tracking,
            prepared.workers,
            request.confirm_minutes,
        ),
        prompts: Arc::clone(&request.prompts),
        prompt: None,
        prompt_queue: VecDeque::new(),
        waiting: BTreeSet::new(),
        held: 0,
        children_published: 0,
    };
    if tracking {
        let _ = session.db.read(|view| -> Result<(), SqlError> {
            run.cost.init(view, &*run.lane);
            Ok(())
        });
    }
    let driven = run.drive();
    let stop = run.stop;
    let net_basis = run.net_basis;
    let held = run.held;
    let children_published = run.children_published;
    // 耗时估算（D62 第 3 点）：本次运行有容器任务提交过子文件时，结果数据带整个队列里还排着的任务（含暂缓的）的预计耗时。
    let estimate = if run.children_published > 0 && run.cost.enabled && run.stop_batch.is_none() {
        let _ = session.db.read(|view| -> Result<(), SqlError> {
            run.cost.fit(view, &*run.lane);
            Ok(())
        });
        let workers = run.cost.workers;
        let long_trees = run.cost.long_trees.len() as u64;
        let Cost { models, known, .. } = &mut run.cost;
        let lane = &*run.lane;
        session
            .db
            .read(|view| {
                let mut meta_of = |subject: &str| {
                    known.get(subject).copied().or_else(|| {
                        let meta = lane.doc_meta(view, subject)?;
                        known.insert(subject.to_string(), meta);
                        Some(meta)
                    })
                };
                estimate::estimate_tree(
                    view,
                    None,
                    workers,
                    request.confirm_minutes,
                    models,
                    &mut meta_of,
                )
            })
            .ok()
            .map(|mut estimate| {
                estimate.long_trees = long_trees;
                estimate
            })
    } else {
        None
    };

    #[cfg(test)]
    if let Err(Halt::Crash) = driven {
        op.simulate_crash();
        return Err(ParseError::Crashed);
    }
    lane.shutdown();

    // 数量限制：队列里确实还有任务才算（恰好处理完队列里全部任务时不提示“再运行一次继续”）。
    let limit_reached = match stop {
        Some(Stop::Limit) => session.db.read(jobs::queued_count).unwrap_or(0) > 0,
        _ => false,
    };
    let counts = session
        .db
        .read(|view| jobs::run_counts(view, op.id()))
        .unwrap_or_default();
    let levels = levels(&counts, &prepared.expected);
    let summary = Summary {
        counts: &counts,
        min,
        expected: &prepared.expected,
        degraded: levels.degraded,
        net_basis,
        exposed_volumes: prepared.exposed_volumes.len() as u64,
        held,
        children_published,
        read_as_table: session
            .db
            .read(|view| super::read_as::tables_read_by(view, op.id()))
            .unwrap_or_default(),
    };
    let outcome = ParseOutcome {
        op_id: op.id().to_string(),
        counts: counts.clone(),
        sandbox_level: levels.level,
        degraded: levels.degraded,
        missing: levels.missing.iter().copied().collect(),
        net_basis,
        exposed_volumes: prepared
            .exposed_volumes
            .iter()
            .map(|volume| volume.root.clone())
            .collect(),
        // 与 `exposed_volumes` 同序：提醒里写明文件系统名（没有为空）。
        exposed_file_systems: prepared
            .exposed_volumes
            .iter()
            .map(|volume| volume.file_system.clone())
            .collect(),
        unchecked_roots: prepared.unchecked_roots,
        volume_list_truncated: prepared.volume_list_truncated,
        limit_reached,
        held,
        children_published,
        estimate,
    };

    match driven {
        Ok(()) => match stop {
            Some(Stop::RunLevel(reason)) => {
                abort_op(op, reason_class(reason), &summary, lane)?;
                Err(ParseError::Stopped {
                    reason,
                    partial: Box::new(outcome),
                })
            }
            None | Some(Stop::Limit) => {
                let mut op = op;
                finish_op(&mut op, &summary, policy, lane)?;
                Ok(outcome)
            }
        },
        Err(Halt::Busy) => {
            // 收尾事务把进行中的任务放回队列；记不上就留给启动恢复。
            let _ = abort_op(op, "db_busy", &summary, lane);
            Err(ParseError::Busy)
        }
        Err(Halt::Db(error)) => {
            let class = match &error {
                DbError::Audit(_) => "audit_error",
                _ => "db_error",
            };
            let _ = abort_op(op, class, &summary, lane);
            Err(ParseError::Db(error))
        }
        #[cfg(test)]
        Err(Halt::Crash) => Err(ParseError::Crashed),
    }
}

/// 收尾的一步：在记事件的同一个写事务里收尾 `expand` 批次（[`Lane::settle_run`]，D61 第 4 点）。
fn settle_batch<L: Lane>(lane: &mut L, tx: &mut Tx<'_>) -> Result<(), StepError> {
    lane.settle_run(tx).map(|_| ()).map_err(StepError::Finish)
}

/// 收尾事务的失败转成数据库错误（没有业务的错误类型可带：只剩数据库与审计的）。
fn db_error_of(error: WriteError<StepError>) -> DbError {
    match error {
        WriteError::Db(error) => error,
        WriteError::Audit(error) | WriteError::OpAndAudit { audit: error, .. } => {
            DbError::Audit(error)
        }
        WriteError::Op(step) => DbError::InvalidOptions(match step {
            StepError::Finish(reason) | StepError::Publish(reason) => reason_class(reason),
            StepError::Sql(error) => error.error_class(),
        }),
    }
}

/// 带忙重试地记 done（`finish_by_ref` 不消费句柄，失败后还能再来）。先在同一个写事务里收尾 `expand` 批次；批次收尾失败
/// （不是数据库忙）时长操作改用不带它的收尾：批次留在 `running`（`batch list` 显示为 `interrupted`），不影响已提交的任务结果。
fn finish_op<L: Lane>(
    op: &mut OpHandle<'_>,
    summary: &Summary<'_>,
    policy: BusyPolicy,
    lane: &mut L,
) -> Result<(), ParseError> {
    let started = Instant::now();
    let mut step = policy.start_ms.max(1);
    loop {
        match op.finish_by_ref_with(summary.detail(), |tx| settle_batch(lane, tx)) {
            Ok(()) => return Ok(()),
            Err(WriteError::Db(DbError::Busy { .. })) if started.elapsed() < policy.deadline => {
                thread::sleep(Duration::from_millis(step));
                step = step.saturating_mul(2).min(policy.cap_ms.max(1));
            }
            Err(WriteError::Op(StepError::Finish(_)))
            | Err(WriteError::OpAndAudit {
                op: StepError::Finish(_),
                ..
            }) => break,
            Err(error) => return Err(db_error_of(error).into()),
        }
    }
    loop {
        match op.finish_by_ref(summary.detail()) {
            Ok(()) => return Ok(()),
            Err(DbError::Busy { .. }) if started.elapsed() < policy.deadline => {
                thread::sleep(Duration::from_millis(step));
                step = step.saturating_mul(2).min(policy.cap_ms.max(1));
            }
            Err(error) => return Err(error.into()),
        }
    }
}

/// 失败收尾（只试一次，同以前）：同一个写事务里先收尾 `expand` 批次；批次收尾失败就只记事件。记不上（数据库忙、
/// 审计失败）就留给启动恢复：句柄随后被丢弃时再尽力记一次。
fn abort_op<L: Lane>(
    mut op: OpHandle<'_>,
    error_class: &'static str,
    summary: &Summary<'_>,
    lane: &mut L,
) -> Result<(), DbError> {
    match op.abort_with_before(error_class, summary.detail(), |tx| settle_batch(lane, tx)) {
        Ok(()) => Ok(()),
        Err(WriteError::Op(StepError::Finish(_)))
        | Err(WriteError::OpAndAudit {
            op: StepError::Finish(_),
            ..
        }) => op.abort_with(error_class, summary.detail()),
        Err(error) => Err(db_error_of(error)),
    }
}
