//! YARA 分类任务的入队与消费（ADR-0039 D92 第 4 点）。
//!
//! - [`after_extract`]：抽取提交之后（同一个写事务里）判断要不要为这份文档排分类任务——当前启用了 YARA 规则，且这份文档
//!   上次分类所用的规则集摘要与现在不同（或从没分类过、上次因大小跳过、或上次分类对应的解析代次已过时）时排一个
//!   `classify` 任务。没有启用的 YARA 规则时不排，已有的 `yara` 标签**不动**：上次分类的结果仍是事实，规则停用后标签保留。
//! - [`drain`]：`extract run` 结束之前消费本项目的分类任务：经 `infra::sandbox` 与解析同一套启动、等级判定、并发
//!   （`sandbox.workers`）与时限（`sandbox.memory_mb`、`sandbox.timeout_secs`），每份文档一个 `yara` 种类的 worker 进程。
//!   命中的规则在规则包里声明的 `tags` 写进 `ext_doc_tag`（`source = 'yara'`），本次没命中的旧 `yara` 标签打墓碑；
//!   输入超过 `extract.yara_max_mb` 的不启动 worker。
//! - [`check_yara_rules`]（经 [`compile_check`]）：`rule check` / `rule import` / `rule enable` 对包里 YARA 规则的检查——
//!   编译错误（规则 ID、行号）、引擎不可用的告警，以及正则串里不带上界重复的告警（裁决 V1）。
//!
//! 核心永不链接 YARA 引擎（D92 第 1 点）：规则源码只在这里组装进 `task.yara`，编译与扫描都在 worker 里；帧里回来的只有
//! 下标、错误代码与行号。日志、审计与错误信息里不含规则源码、引擎的错误文字与文档内容（LOG-004）。
//!
//! 规则包里某条 YARA 规则编译不过时，同一规则集对每份文档都编译不过：这一轮分类在第一次失败后不再认领新任务，剩余任务
//! 留在队列，任务记失败（`yara_compile`，不重试）；哪条规则出错由 `rule check` 报告。连续几份文档都在会话里失败
//! （超时、超内存、输出超限、协议违规、异常退出、Schema 不合规、沙箱违规，[`STOP_AFTER_SESSION_FAILURES`]）时同样停止认领。
//!
//! 没有启用的 YARA 规则时，已排的分类任务在 [`drain`] 里收掉（记完成）；没有沙箱环境时任务留在队列。

#[cfg(test)]
mod e2e;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use clairmap_contracts::config::SandboxConfig;
use clairmap_contracts::extract_cmd::ClassifySummary;
use clairmap_contracts::rule_cmd::{PackIssue, PackIssueCode};
use clairmap_contracts::worker::{
    AttemptResult, Classified, MAX_FRAME_BYTES, MAX_READ_BYTES, Reason, TaskLimits, WorkerKind,
    YaraSource, YaraTask, yara_task_fits_frame, yara_task_is_valid,
};
use clairmap_rules::engine::YaraRuleRef;
use clairmap_rules::ids::doc_tag_id;

use super::backend::MatchBackend;
use super::run::{ExtractRequest, db_error_of, is_busy};
use super::store::{self, Classification, YaraTag};
use crate::infra::db::{DbError, OpHandle, SqlError, Tx, hex_lower};
use crate::infra::ids::HmacIds;
use crate::infra::jobs::{self, Claimed, Finished, JobKind};
use crate::infra::sandbox::pool::Broker;
use crate::infra::sandbox::{
    AttemptOutcome, Busy, Completion, Dispatch, Dispatcher, OcrRun, ProductPaths, RunContext,
    WALL_CLOCK_CAP, vault_reason,
};
use crate::infra::vault::Vault;
use crate::modules::ingest::{
    self, BUSY_BACKOFF_CAP_MS, BUSY_BACKOFF_START_MS, BUSY_RETRY_DEADLINE, ParseInput,
};
use crate::modules::parse;
use crate::modules::project::ProjectSession;

/// 文档标签的来源（`ext_doc_tag.source`）。
const TAG_SOURCE: &str = "yara";

/// 分类被跳过的原因：输入超过 `extract.yara_max_mb`。
const SKIP_SIZE: &str = "size";

const MIB: u64 = 1024 * 1024;
/// 取数配额：输入长度的 16 倍且至少 64 MiB（与解析任务相同，`sandbox.md` 第 6.2 节）。worker 顺序读一遍，配额永远够；
/// 不够时 worker 标 `truncated`，会话按 `output_limit` 判失败。
const READ_QUOTA_FACTOR: u64 = 16;
const READ_QUOTA_MIN: u64 = 64 * MIB;

/// 分类与规则编译检查要用的沙箱环境：产品位置与生效的沙箱配置。命令层从运行时取好后放进 [`ExtractRequest`] 或交给
/// [`check_pack`](super::check_pack) 等入口；没有它时分类留到下一次运行（任务留在队列），编译检查按“引擎不可用”告警。
#[derive(Debug, Clone)]
pub(crate) struct SandboxEnv {
    program_dir: PathBuf,
    runtime_dir: PathBuf,
    data_dir: PathBuf,
    key_dir: PathBuf,
    /// 生效的沙箱配置（`sandbox.*`，本机层面）。
    pub(crate) config: SandboxConfig,
}

impl SandboxEnv {
    pub(crate) fn new(paths: &ProductPaths<'_>, config: SandboxConfig) -> Self {
        Self {
            program_dir: paths.program_dir.to_path_buf(),
            runtime_dir: paths.runtime_dir.to_path_buf(),
            data_dir: paths.data_dir.to_path_buf(),
            key_dir: paths.key_dir.to_path_buf(),
            config,
        }
    }

    /// 四处产品位置。
    pub(crate) fn paths(&self) -> ProductPaths<'_> {
        ProductPaths {
            program_dir: &self.program_dir,
            runtime_dir: &self.runtime_dir,
            data_dir: &self.data_dir,
            key_dir: &self.key_dir,
        }
    }
}

/// 抽取提交之后（同一个写事务里）判断要不要为这份文档排分类任务。见模块文档。
///
/// - `parse_generation`：这次抽取所读的解析代次（分类的状态行记它）；
/// - `yara_digest`：当前启用的 YARA 规则集的摘要（64 位小写十六进制）；没有启用的 YARA 规则时为 `None`，不排任务。
pub(crate) fn after_extract(
    tx: &mut Tx<'_>,
    document_id: &str,
    parse_generation: u32,
    yara_digest: Option<&str>,
) -> Result<(), SqlError> {
    let Some(digest) = yara_digest else {
        return Ok(());
    };
    let previous = store::classification_of(&tx.query_view(), document_id)?;
    let due = match previous {
        None => true,
        Some(row) => {
            row.skipped.is_some()
                || row.yara_digest.as_deref() != Some(digest)
                || row.classify_generation != Some(parse_generation)
        }
    };
    if due {
        jobs::enqueue_next(tx, JobKind::Classify, document_id)?;
    }
    Ok(())
}

/// 抽取运行结束之前消费本项目的分类任务（[`ClassifySummary`]）；本次没有做分类时返回 `None`：
///
/// - 没有启用的 YARA 规则：已排的分类任务收掉（[`retire_queued`]，记完成），不起 worker；
/// - 没有沙箱环境：任务留在队列，等下一次有沙箱环境的运行。
///
/// 源码清单超出契约的上限（`yara_task_is_valid`，或序列化后放不进一个 `task` 帧）时不做分类、任务留在队列，返回
/// `engine_available = false` 的计数。
///
/// `op` 是 `extract` 长操作（分类的写事务与尝试记录都在它名下）；`interrupt` 置起后不再认领新任务，进行中的照常收尾并提交
/// （每份文档是独立的事务）。抽取阶段就被中断的运行不要调它（长操作以 `interrupted` 收尾，它名下的任务由 `recover_op`
/// 放回队列）；中断落在分类阶段的，由调用方在本函数返回之后以 `interrupted` 收尾，还没认领的任务留在队列。
///
/// `at_least_one`：时间片已经用完也做一份。只在这一片没有别的活时给，抽取做过一片的不再多扫一份，免得让行时多等。
pub(crate) fn drain(
    session: &ProjectSession,
    op: &OpHandle<'_>,
    request: &ExtractRequest,
    backend: &dyn MatchBackend,
    batch_deadline: Option<Instant>,
    at_least_one: bool,
) -> Option<ClassifySummary> {
    let rules = backend.yara_rules();
    if rules.is_empty() {
        retire_queued(session, op, request, batch_deadline);
        return None;
    }
    let sandbox = request.sandbox.as_ref()?;
    let digest = hex_lower(&backend.yara_digest()?);
    let mut summary = ClassifySummary {
        engine_available: true,
        ..ClassifySummary::default()
    };
    let sources: Vec<YaraSource> = rules
        .iter()
        .enumerate()
        .map(|(index, rule)| YaraSource {
            index: u32::try_from(index).unwrap_or(u32::MAX),
            source: rule.source.clone(),
        })
        .collect();
    let yara = YaraTask {
        ruleset_digest: digest.clone(),
        sources,
        compile_only: false,
    };
    if !yara_task_is_valid(&yara) || !yara_task_fits_frame(&yara) {
        // 规则集超出一次任务能带的量（各包单独检查时都合规，合起来超了）：不做分类，任务留在队列（doctor 另报引擎不可用）。
        summary.engine_available = false;
        summary.rules_too_large = true;
        return Some(summary);
    }
    let queued = session
        .db
        .read(|view| jobs::queued_count_of(view, &[JobKind::Classify]))
        .unwrap_or(0);
    if queued == 0 {
        return Some(summary);
    }
    let Ok(vault) = Vault::open(&session.dir, &session.keys) else {
        summary.engine_available = false;
        return Some(summary);
    };
    let ids = HmacIds::new(session.keys.id_key());
    let project_dir = session.dir.clone();
    let run = RunContext {
        paths: sandbox.paths(),
        project_dir: &project_dir,
        config: &sandbox.config,
        ocr: OcrRun::default(),
    };
    let mut drain = Drain {
        session,
        op,
        request,
        batch_deadline,
        at_least_one,
        rules: &rules,
        digest: &digest,
        max_bytes: u64::from(request.yara_max_mb) * MIB,
        max_output_mb: sandbox.config.max_output_mb,
        timeout_secs: sandbox.config.timeout_secs,
        summary: ClassifySummary {
            engine_available: true,
            ..ClassifySummary::default()
        },
        inflight: HashMap::new(),
        stopped: false,
        broken: false,
        session_failures: 0,
    };
    thread::scope(|scope| {
        let mut broker = Broker::new(scope);
        drain.drive(&mut broker, &run, &vault, &ids, &yara);
        broker.shutdown();
    });
    Some(drain.summary)
}

/// 没有启用的 YARA 规则时一个写事务至多收掉这么多个分类任务。
const RETIRE_BATCH: u32 = 256;

/// 没有启用的 YARA 规则时把已排的分类任务收掉，返回收掉的个数。不收的话它们永远留在队列：`drain` 没有规则可用，
/// 而每次 `parse` 的自动抽取都会因它们登记一次什么也不做的 `extract` 长操作。
///
/// 任务状态机里没有“取消”，按与“没有当前 IR 的文档”相同的方式记完成（`done`，一条不起 worker 的尝试记录）；不写分类状态
/// 与标签——文档的旧 `yara` 标签按“规则停用后标签保留”的缺省不动（见模块文档）。之后重新启用规则时，文档的分类状态
/// 仍是旧摘要，下次抽取提交时照常重排。都在 `op` 名下，长操作照常收尾、照常记审计。中断标志置起后停下，留下的下次再收。
fn retire_queued(
    session: &ProjectSession,
    op: &OpHandle<'_>,
    request: &ExtractRequest,
    batch_deadline: Option<Instant>,
) -> u64 {
    let queued = session
        .db
        .read(|view| jobs::queued_count_of(view, &[JobKind::Classify]))
        .unwrap_or(0);
    if queued == 0 {
        return 0;
    }
    let op_id = op.id().to_string();
    let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
    let mut retired = 0_u64;
    loop {
        // 每片至少收一批，再看到没到点。
        if retired != 0 && batch_deadline.is_some_and(|deadline| Instant::now() >= deadline)
            || request
                .interrupt
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::SeqCst))
        {
            break;
        }
        let batch = write_retrying(op, |tx| {
            let mut count = 0_u32;
            while count < RETIRE_BATCH {
                let Some(claimed) = jobs::claim_next_excluding(
                    tx,
                    &op_id,
                    &[JobKind::Classify],
                    &BTreeSet::new(),
                    &[],
                )?
                else {
                    break;
                };
                jobs::finish(tx, &claimed, &outcome)?;
                count += 1;
            }
            Ok(count)
        });
        match batch {
            Ok(count) => {
                retired += u64::from(count);
                if count < RETIRE_BATCH {
                    break;
                }
            }
            // 库读写出错：停下，留下的任务下次再收（这一批的写事务已回滚）。
            Err(_) => break,
        }
    }
    retired
}

/// 一个写事务，数据库忙时带退避重试到期限（与抽取相同）。
fn write_retrying<R>(
    op: &OpHandle<'_>,
    mut body: impl FnMut(&mut Tx<'_>) -> Result<R, SqlError>,
) -> Result<R, DbError> {
    let started = Instant::now();
    let mut step = BUSY_BACKOFF_START_MS.max(1);
    loop {
        match op.write(&mut body) {
            Ok(value) => return Ok(value),
            Err(error) if is_busy(&error) && started.elapsed() < BUSY_RETRY_DEADLINE => {
                thread::sleep(
                    Duration::from_millis(step)
                        .min(BUSY_RETRY_DEADLINE.saturating_sub(started.elapsed())),
                );
                step = step.saturating_mul(2).min(BUSY_BACKOFF_CAP_MS.max(1));
            }
            Err(error) => return Err(db_error_of(error)),
        }
    }
}

/// 连续这么多份文档以会话失败结束（超时、超内存、输出超限、协议违规、异常退出、Schema 不合规、沙箱违规）时，本轮不再
/// 认领新任务。这几种失败多半出在规则集本身（例如灾难性回溯的正则把每份文档都拖到时限，或扫描时触发沙箱违规被终止），
/// 编译检查只编译、不扫描，拦不住；继续认领只会让每份文档都同样失败。
/// 取 3：一两次可能是个别文档的问题（超大、畸形），连续三次基本可以认定与文档无关，而代价至多是三份文档的时限。
/// 剩下的任务留在队列，等下一轮（规则改了、限额调了之后）再试；已失败的那几份照常记失败（不重试）。
const STOP_AFTER_SESSION_FAILURES: u32 = 3;

/// 计入 [`STOP_AFTER_SESSION_FAILURES`] 的失败原因：worker 起来了、会话没有走到合格的结束（`crashed`、
/// `schema_invalid`、`sandbox_violation` 与四种限额、协议类的一样：按文档看是可重试或个别的，连续几份就与文档无关）。
/// 不计的：核心自己的 `internal`、输入对不上的 `integrity`、`yara_compile`（它另有停止认领的分支）。
fn is_session_failure(reason: Option<Reason>) -> bool {
    matches!(
        reason,
        Some(
            Reason::Timeout
                | Reason::MemoryLimit
                | Reason::OutputLimit
                | Reason::ProtocolViolation
                | Reason::Crashed
                | Reason::SchemaInvalid
                | Reason::SandboxViolation
        )
    )
}

/// 一次分类消费的状态。
struct Drain<'a> {
    session: &'a ProjectSession,
    op: &'a OpHandle<'a>,
    request: &'a ExtractRequest,
    batch_deadline: Option<Instant>,
    /// 到点了也先认领一份。
    at_least_one: bool,
    /// 启用的 YARA 规则（下标与 `task.yara.sources` 一致）。
    rules: &'a [YaraRuleRef],
    /// 本次 YARA 规则集的摘要（64 位小写十六进制）。
    digest: &'a str,
    /// 输入超过它的文档不扫描。
    max_bytes: u64,
    /// 生效的沙箱配置里任务限额要用的两项（`sandbox.max_output_mb`、`sandbox.timeout_secs`）。
    max_output_mb: u32,
    timeout_secs: u32,
    summary: ClassifySummary,
    /// 已派发、还没结束的任务：任务 ID →（认领时的记录，认领那一刻的解析代次）。
    inflight: HashMap<String, (Claimed, u32)>,
    /// 编译失败或库读写出错之后不再认领新任务（进行中的照常收尾）。
    stopped: bool,
    /// 遇到运行级原因（沙箱或 worker 不可用）：之后交来的任务都会立刻以它结束，不再认领。
    broken: bool,
    /// 按结束的先后，连续以会话失败（[`is_session_failure`]）结束的任务数；有别的结局时清零。
    session_failures: u32,
}

impl Drain<'_> {
    fn interrupted(&self) -> bool {
        self.request
            .interrupt
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst))
    }

    /// 不再认领新任务。
    fn claiming_stopped(&self) -> bool {
        self.stopped
            || self.broken
            || self.interrupted()
            || (self.summary.documents != 0 || !self.at_least_one)
                && self
                    .batch_deadline
                    .is_some_and(|deadline| Instant::now() >= deadline)
    }

    /// 一个写事务，数据库忙时带退避重试到期限（与抽取相同）。
    fn write<R>(
        &mut self,
        body: impl FnMut(&mut Tx<'_>) -> Result<R, SqlError>,
    ) -> Result<R, DbError> {
        write_retrying(self.op, body)
    }

    /// 结束一个不派发的尝试（没有 worker：不计等级、耗时与字节数）。
    fn settle_without_worker(
        &mut self,
        claimed: &Claimed,
        outcome: &AttemptOutcome,
        classification: Option<Classification<'_>>,
    ) -> Result<bool, DbError> {
        self.write(|tx| {
            let finished = jobs::finish(tx, claimed, outcome)?;
            let committed = matches!(
                finished,
                Finished::Committed {
                    result: AttemptResult::Done,
                    ..
                }
            );
            if committed
                && let Some(classification) = classification.as_ref()
                && ingest::search_document(&tx.query_view(), classification.document_id)?
                && parse::extraction_ir(&tx.query_view(), classification.document_id)?
                    .is_some_and(|head| head.generation == classification.classify_generation)
            {
                // 大小跳过不替换标签；覆盖分类状态前为旧库保留此前实际分类的代次。
                super::commit::preserve_yara_generation(tx, classification.document_id)?;
                store::upsert_classification(tx, classification)?;
            }
            Ok(committed)
        })
    }

    /// 认领下一个任务并准备好派发。队列空了、或认领之后发现不用启动 worker，返回 `None`（后者已在写事务里结束）。
    fn next_job<'v>(
        &mut self,
        vault: &'v Vault,
        ids: &'v HmacIds,
        yara: &YaraTask,
    ) -> Result<Option<Dispatch<'v>>, DbError> {
        loop {
            if self.claiming_stopped() {
                return Ok(None);
            }
            let claimed = {
                let op_id = self.op.id().to_string();
                self.write(|tx| {
                    jobs::claim_next_excluding(
                        tx,
                        &op_id,
                        &[JobKind::Classify],
                        &BTreeSet::new(),
                        &[],
                    )
                })?
            };
            let Some(claimed) = claimed else {
                return Ok(None);
            };
            self.summary.documents += 1;
            let document_id = claimed.subject_id.clone();
            // 输入规格与当前解析代次（只读）。读库失败按 `internal`（可重试）；没有输入记录按 `integrity`；没有当前 IR 的文档
            // 没有可附着的代次：任务记 done、不写任何东西。
            let read = self.session.db.read(|view| {
                Ok((
                    ingest::parse_input(view, &document_id)?,
                    parse::extraction_ir(view, &document_id)?,
                ))
            });
            let (input, generation) = match read {
                Ok((Some(input), Some(head))) => (input, head.generation),
                Ok((input, _)) => {
                    let outcome = if input.is_some() {
                        AttemptOutcome::bare(AttemptResult::Done, None)
                    } else {
                        AttemptOutcome::bare(AttemptResult::Failed, Some(Reason::Integrity))
                    };
                    let failed = outcome.result == AttemptResult::Failed;
                    self.settle_without_worker(&claimed, &outcome, None)?;
                    if failed {
                        self.summary.failed += 1;
                    }
                    continue;
                }
                _ => {
                    let outcome =
                        AttemptOutcome::bare(AttemptResult::Failed, Some(Reason::Internal));
                    self.settle_without_worker(&claimed, &outcome, None)?;
                    self.summary.failed += 1;
                    continue;
                }
            };
            if input.plain_len > self.max_bytes {
                // 输入超过 `extract.yara_max_mb`：不启动 worker，任务记完成、分类状态记 `size`。
                let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
                let committed = self.settle_without_worker(
                    &claimed,
                    &outcome,
                    Some(Classification {
                        document_id: &document_id,
                        yara_digest: None,
                        classify_generation: generation,
                        skipped: Some(SKIP_SIZE),
                    }),
                )?;
                if committed {
                    self.summary.skipped_size += 1;
                }
                continue;
            }
            match self.dispatch(claimed.clone(), generation, &input, vault, ids, yara) {
                Ok(job) => return Ok(Some(job)),
                Err(reason) => {
                    // 打不开输入对象：这个任务以该原因结束（`integrity` / `locked` / `internal`），继续取下一个。
                    let outcome = AttemptOutcome::bare(AttemptResult::Failed, Some(reason));
                    self.settle_without_worker(&claimed, &outcome, None)?;
                    self.summary.failed += 1;
                    continue;
                }
            }
        }
    }

    fn dispatch<'v>(
        &mut self,
        claimed: Claimed,
        generation: u32,
        input: &ParseInput,
        vault: &'v Vault,
        ids: &'v HmacIds,
        yara: &YaraTask,
    ) -> Result<Dispatch<'v>, Reason> {
        let opened = vault
            .open_ranged(&input.object_id, input.plain_len)
            .map_err(|error| vault_reason(&error))?;
        self.inflight
            .insert(claimed.task_id.clone(), (claimed.clone(), generation));
        Ok(Dispatch {
            task_id: claimed.task_id.clone(),
            worker_kind: WorkerKind::Yara,
            input: opened,
            input_sha256: input.sha256,
            input_len: input.plain_len,
            format_hint: None,
            declared_extension: None,
            limits: classify_limits(input.plain_len, self.max_output_mb),
            wall_clock: wall_clock(self.timeout_secs, input.plain_len),
            depth: 0,
            vault,
            ids,
            passwords: Vec::new(),
            ocr_cache: Default::default(),
            ocr_store: None,
            yara: Some(yara.clone()),
        })
    }

    /// 主循环：有空位就认领、派发；收一个结果就结束一个尝试。
    fn drive<'v>(
        &mut self,
        broker: &mut Broker<'_, 'v>,
        run: &RunContext<'_>,
        vault: &'v Vault,
        ids: &'v HmacIds,
        yara: &YaraTask,
    ) {
        let workers = match broker.prepare(run) {
            Ok(prepared) => prepared.workers.max(1) as usize,
            Err(_) => {
                self.summary.engine_available = false;
                return;
            }
        };
        let mut inflight = 0_usize;
        let mut pending: Option<Dispatch<'v>> = None;
        loop {
            while !self.claiming_stopped() && inflight + usize::from(pending.is_some()) < workers {
                let job = match pending.take() {
                    Some(job) => Some(job),
                    None => match self.next_job(vault, ids, yara) {
                        Ok(job) => job,
                        Err(_) => {
                            // 库读写出错：停止认领，进行中的照常收尾（它们的写事务各自重试）。
                            self.stopped = true;
                            None
                        }
                    },
                };
                let Some(job) = job else {
                    self.stopped = true;
                    break;
                };
                // 没有空位时 broker 把任务原样交回：先收一个结果，再重交。
                match broker.submit(job) {
                    Ok(()) => inflight += 1,
                    Err(Busy(boxed)) => pending = Some(*boxed),
                }
            }
            if inflight == 0 {
                if let Some(job) = pending.take() {
                    // 没有进行中的任务却交不进去：broker 已带运行级原因，这一份立刻以它结束。
                    let task_id = job.task_id.clone();
                    if broker.submit(job).is_ok()
                        && let Some(done) = broker.next()
                        && done.task_id == task_id
                    {
                        self.settle(done);
                    }
                }
                return;
            }
            match broker.next() {
                Some(done) => {
                    inflight -= 1;
                    self.settle(done);
                }
                None => return,
            }
        }
    }

    /// 一个任务结束：写标签与分类状态，或结束失败的尝试。
    fn settle(&mut self, done: Completion<'_>) {
        let Some((claimed, generation)) = self.inflight.remove(&done.task_id) else {
            return;
        };
        if done.outcome.reason.is_some_and(Reason::is_run_level) {
            // 不算尝试：任务已回到队列。之后交来的任务都会立刻以它结束，不再认领。
            self.broken = true;
            self.summary.engine_available = false;
            return;
        }
        let outcome = done.outcome.clone();
        if outcome.result != AttemptResult::Done {
            let compile = outcome.reason == Some(Reason::YaraCompile);
            let settled = self.write(|tx| jobs::finish(tx, &claimed, &outcome));
            if let Ok(Finished::Committed { .. }) = settled {
                self.summary.failed += 1;
            }
            if compile {
                // 同一规则集对每份文档都编译不过：本轮不再认领。
                self.stopped = true;
            }
            if is_session_failure(outcome.reason) {
                self.session_failures += 1;
                if self.session_failures >= STOP_AFTER_SESSION_FAILURES {
                    // 连续几份都在会话里失败：多半是规则集本身跑不动，本轮不再认领（见常量的说明）。
                    self.stopped = true;
                }
            } else {
                self.session_failures = 0;
            }
            return;
        }
        self.session_failures = 0;
        let committed = self.commit(claimed, generation, outcome, done.classified.as_ref());
        if committed {
            self.summary.done += 1;
        }
    }

    /// 把一次成功的分类写进库：结束尝试、核对解析代次、写标签与分类状态。返回是否写入。
    fn commit(
        &mut self,
        claimed: Claimed,
        generation: u32,
        outcome: AttemptOutcome,
        classified: Option<&Classified>,
    ) -> bool {
        let digest = self.digest.to_string();
        let owned = classified
            .map(|classified| self.tags_of(&claimed.subject_id, classified))
            .unwrap_or_default();
        let pack_versions: Vec<&str> = owned
            .iter()
            .map(|(_, _, reference)| {
                self.rules
                    .iter()
                    .find(|rule| rule.reference == *reference)
                    .map_or("", |rule| rule.pack_version.as_str())
            })
            .collect();
        let tags: Vec<YaraTag<'_>> = owned
            .iter()
            .zip(pack_versions.iter())
            .map(|((id, tag, reference), pack_version)| YaraTag {
                id,
                tag,
                rule: reference,
                pack_version,
            })
            .collect();
        let document_id = claimed.subject_id.clone();
        let written = self.write(|tx| {
            let finished = jobs::finish(tx, &claimed, &outcome)?;
            if !matches!(
                finished,
                Finished::Committed {
                    result: AttemptResult::Done,
                    ..
                }
            ) {
                return Ok(false);
            }
            // 只写当前解析代次的文档：代次已变就放弃结果（新一代的抽取提交时会再排分类）。
            if !ingest::search_document(&tx.query_view(), &document_id)?
                || !parse::extraction_ir(&tx.query_view(), &document_id)?
                    .is_some_and(|head| head.generation == generation)
            {
                return Ok(false);
            }
            store::write_yara_tags(tx, &document_id, &tags)?;
            crate::modules::navigation::refresh(tx, &document_id, true)?;
            super::commit::set_yara_generation(tx, &document_id, Some(generation))?;
            store::upsert_classification(
                tx,
                &Classification {
                    document_id: &document_id,
                    yara_digest: Some(&digest),
                    classify_generation: generation,
                    skipped: None,
                },
            )?;
            Ok(true)
        });
        match written {
            Ok(true) => true,
            Ok(false) => false,
            Err(_) => {
                // 写不进去（库忙到期限、约束冲突）：尝试记录还没结束，由长操作收尾时的 recover_op 放回队列。
                false
            }
        }
    }

    /// 命中的规则在规则包里声明的标签：（标签 ID、标签、规则引用）。标签 ID 按
    /// `ids::doc_tag_id(文档, "yara", 规则引用, 标签)`，是算出来的字符串，所以调用方先拥有它们再借给 [`YaraTag`]。
    fn tags_of(&self, document_id: &str, classified: &Classified) -> Vec<(String, String, String)> {
        let mut tags = Vec::new();
        for &hit in &classified.hits {
            let Some(rule) = self.rules.get(hit as usize) else {
                continue;
            };
            for tag in &rule.tags {
                tags.push((
                    doc_tag_id(document_id, TAG_SOURCE, &rule.reference, tag),
                    tag.clone(),
                    rule.reference.clone(),
                ));
            }
        }
        tags
    }
}

/// 分类任务的限额：没有 IR 与子文件，只有一个 `classified` 帧要收回（至多 4,096 个下标与错误记录）。
fn classify_limits(input_len: u64, max_output_mb: u32) -> TaskLimits {
    let max_output = u64::from(max_output_mb).saturating_mul(MIB).max(16 * MIB);
    TaskLimits {
        max_blocks: 0,
        max_block_text: 0,
        max_depth: 0,
        max_string: 0,
        max_child_refs: 0,
        max_external_refs: 0,
        max_output,
        output_stop: max_output / 10 * 9,
        max_frame: MAX_FRAME_BYTES,
        max_read: MAX_READ_BYTES,
        read_quota: input_len
            .saturating_mul(READ_QUOTA_FACTOR)
            .max(READ_QUOTA_MIN),
        max_children: 0,
        max_child_bytes: 0,
    }
}

/// 墙钟时限：基础值 + 输入每 MiB（向上取整）1 秒，总上限 4 小时（与解析任务相同，规范第 6.2 节）。
fn wall_clock(timeout_secs: u32, input_len: u64) -> Duration {
    let extra = input_len.div_ceil(MIB);
    Duration::from_secs(u64::from(timeout_secs).saturating_add(extra)).min(WALL_CLOCK_CAP)
}

/// 规则检查的编译检查结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CompileCheck {
    /// 做成了：编译错误（下标与给出的源码顺序一致；没有错误时为空）。
    Errors(Vec<clairmap_contracts::worker::YaraCompileError>),
    /// worker 起来了、会话失败（超时、超内存、异常退出、协议违规）：这份规则集在沙箱的限额里编不完，分类时每份文档都会
    /// 同样失败。按编译错误处理：包可以导入、不能启用（不知道是哪条规则，所以不带规则 ID）。
    SessionFailed,
    /// 源码清单不合规：序列化后放不进一个 `task` 帧（或超出契约的条数与大小）。没有起 worker；按 `yara_too_large` 报错。
    TooLarge,
    /// 没做成（没有沙箱环境、worker 起不来）：按“引擎不可用”告警，不阻止导入与启用。
    Unavailable,
}

#[cfg(test)]
thread_local! {
    /// 测试：本线程的编译检查给 `yara` 种类的会话注入的故障（模拟起来了而会话失败的 worker）。
    pub(crate) static COMPILE_FAULT: std::cell::RefCell<Option<crate::infra::sandbox::worker::SessionFault>> =
        const { std::cell::RefCell::new(None) };
}

/// `rule check` / `rule import` / `rule enable` 的 YARA 编译检查（ADR-0039 D92 第 2 点）：把包里的 YARA 规则源码按给出的
/// 顺序（下标即顺序）发给一个 `yara` 种类的 worker（`compile_only` 任务，输入长度 0），带回编译错误。
/// 源码清单先按契约查形状与序列化后的大小（不合规时 [`CompileCheck::TooLarge`]，与有没有沙箱环境无关）；
/// `sandbox` 为 `None`（命令层取不到产品位置）时按“引擎不可用”。
pub(crate) fn compile_check(
    sandbox: Option<&SandboxEnv>,
    sources: Vec<YaraSource>,
) -> CompileCheck {
    use crate::infra::sandbox::CompileTrialError;
    let task = YaraTask {
        // 摘要在只编译的任务里没有用处，取全零。
        ruleset_digest: "0".repeat(64),
        sources,
        compile_only: true,
    };
    if !yara_task_is_valid(&task) || !yara_task_fits_frame(&task) {
        return CompileCheck::TooLarge;
    }
    let Some(sandbox) = sandbox else {
        return CompileCheck::Unavailable;
    };
    #[cfg(test)]
    let fault = COMPILE_FAULT.with(|fault| fault.borrow().clone());
    #[cfg(test)]
    let outcome = match fault {
        Some(fault) => crate::infra::sandbox::worker::trial_compile_with_fault(
            &sandbox.paths(),
            &sandbox.config,
            task,
            fault,
        ),
        None => crate::infra::sandbox::trial_yara_compile(&sandbox.paths(), &sandbox.config, task),
    };
    #[cfg(not(test))]
    let outcome =
        crate::infra::sandbox::trial_yara_compile(&sandbox.paths(), &sandbox.config, task);
    match outcome {
        Ok(classified) => CompileCheck::Errors(classified.errors),
        Err(CompileTrialError::Session) => CompileCheck::SessionFailed,
        Err(CompileTrialError::InvalidTask) => CompileCheck::TooLarge,
        Err(CompileTrialError::Start(_)) => CompileCheck::Unavailable,
    }
}

/// 规则包里 YARA 规则的检查（`rule check` / `rule import` / `rule enable` 的调用点；ADR-0039 D92 第 2 点）。
/// `rules` 是（规则 ID，源码），按包里的顺序；返回（错误，告警）：
///
/// - 编译错误各转成一条 `YaraCompile`（规则 ID、行号；没有文字）；
/// - worker 起来了而会话失败（超时、超内存、异常退出、协议违规）：一条不带规则 ID 的 `YaraCompile` 错误（包可导入、不能启用）；
/// - 源码清单序列化后放不进一个 `task` 帧：一条 `YaraTooLarge` 错误（包不能导入）；
/// - 引擎不可用（没有沙箱环境、worker 起不来）：一条 `YaraEngineUnavailable` 告警，不阻止导入与启用；
/// - 正则串里不带上界的重复：每条规则每个行号一条 `RegexUnboundedRepeat` 告警（boreal 的超时打断不了正则的内层循环，
///   裁决 V1；写在这里而不是规则 crate 的加载检查里，是为了不动 `clairmap-rules`）。
pub(crate) fn check_yara_rules(
    rules: &[(&str, &str)],
    sandbox: Option<&SandboxEnv>,
) -> (Vec<PackIssue>, Vec<PackIssue>) {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    for (rule, source) in rules {
        for line in unbounded_repeat_lines(source) {
            warnings.push(PackIssue {
                code: PackIssueCode::RegexUnboundedRepeat,
                rule: Some((*rule).to_string()),
                field: Some("matcher.source".to_string()),
                line: Some(line),
            });
        }
    }
    let sources = rules
        .iter()
        .enumerate()
        .map(|(index, (_, source))| YaraSource {
            index: u32::try_from(index).unwrap_or(u32::MAX),
            source: (*source).to_string(),
        })
        .collect();
    match compile_check(sandbox, sources) {
        CompileCheck::Errors(compile_errors) => {
            for error in compile_errors {
                let Some((rule, _)) = rules.get(error.index as usize) else {
                    continue;
                };
                errors.push(PackIssue {
                    code: PackIssueCode::YaraCompile,
                    rule: Some((*rule).to_string()),
                    field: None,
                    line: error.line,
                });
            }
        }
        // 起来了而会话失败：契约的问题代码里没有“编不完”这一类（`YaraErrorCode::TooComplex` 只在 worker 的帧里，
        // 不进 `PackIssue`），按最贴切的 `YaraCompile` 报，不带规则 ID 与行号——不知道是哪条规则拖垮了编译。
        CompileCheck::SessionFailed => errors.push(PackIssue {
            code: PackIssueCode::YaraCompile,
            rule: None,
            field: None,
            line: None,
        }),
        // 清单序列化后放不进一个 `task` 帧：与规则 crate 的单条与合计大小检查同一个代码。
        CompileCheck::TooLarge => errors.push(PackIssue {
            code: PackIssueCode::YaraTooLarge,
            rule: None,
            field: Some("matcher.source".to_string()),
            line: None,
        }),
        CompileCheck::Unavailable => warnings.push(PackIssue {
            code: PackIssueCode::YaraEngineUnavailable,
            rule: None,
            field: None,
            line: None,
        }),
    }
    (errors, warnings)
}

/// YARA 源码里正则串（`$a = /…/`）中含有不带上界重复的行号（从 1 起，升序、去重）。不带上界重复指对“点类”原子的
/// `*`、`+`、`{n,}`：点类是 `.`，或同时含 `\s` 与 `\S`、或覆盖 `\x00`–`\xff` 的字符类——与规则引擎对普通正则的写法检查
/// 同一口径（`clairmap-rules` 的 `has_unbounded_dot`）。只看每行里第一个 `= /` 之后的正则串（YARA 的正则串不跨行；整行是
/// `//` 注释时跳过），不解析 YARA 语法：这只是提醒，漏报几个可以接受，所以不追求识别全部写法。
pub(crate) fn unbounded_repeat_lines(source: &str) -> Vec<u32> {
    let mut lines = Vec::new();
    for (index, line) in source.lines().enumerate() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        if let Some(body) = regex_body(line)
            && has_unbounded_repeat(body)
        {
            lines.push(u32::try_from(index + 1).unwrap_or(u32::MAX));
        }
    }
    lines
}

/// 一行里的正则串：第一个由 `=`（中间只隔空白）引出的 `/` 到下一个没转义的 `/` 之间的内容。
fn regex_body(line: &str) -> Option<&str> {
    let mut prev_non_space = '\0';
    let mut start = None;
    for (offset, ch) in line.char_indices() {
        match ch {
            '/' if prev_non_space == '=' && start.is_none() => start = Some(offset + 1),
            '/' if start.is_some() => {
                let before = &line[..offset];
                let escaped = before
                    .bytes()
                    .rev()
                    .take_while(|byte| *byte == b'\\')
                    .count()
                    % 2
                    == 1;
                if !escaped {
                    return Some(&line[start?..offset]);
                }
            }
            _ => {}
        }
        if !ch.is_whitespace() {
            prev_non_space = ch;
        }
    }
    None
}

/// 正则串里是否有对点类原子的不带上界重复。
fn has_unbounded_repeat(body: &str) -> bool {
    let bytes = body.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'[' => {
                let Some(end) = class_end(bytes, index + 1) else {
                    return false;
                };
                let dot_like = {
                    let class = &body[index + 1..end];
                    (class.contains("\\s") && class.contains("\\S"))
                        || class.to_ascii_lowercase().contains("\\x00-\\xff")
                };
                if dot_like && unbounded_quantifier(bytes, end + 1) {
                    return true;
                }
                index = end + 1;
            }
            b'.' if unbounded_quantifier(bytes, index + 1) => return true,
            _ => index += 1,
        }
    }
    false
}

/// 从 `from` 起的字符类到哪里结束（`]` 的下标；类开始处的 `]` 是字面量）。不闭合时为 `None`。
fn class_end(bytes: &[u8], from: usize) -> Option<usize> {
    let mut index = from;
    if bytes.get(index) == Some(&b'^') {
        index += 1;
    }
    if bytes.get(index) == Some(&b']') {
        index += 1;
    }
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b']' => return Some(index),
            _ => index += 1,
        }
    }
    None
}

/// `at` 处的量词是否不带上界：`*`、`+` 或 `{n,}`。
fn unbounded_quantifier(bytes: &[u8], at: usize) -> bool {
    match bytes.get(at) {
        Some(b'*' | b'+') => true,
        Some(b'{') => {
            let mut index = at + 1;
            while bytes.get(index).is_some_and(u8::is_ascii_digit) {
                index += 1;
            }
            index > at + 1 && bytes.get(index) == Some(&b',') && bytes.get(index + 1) == Some(&b'}')
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// YARA 正则串里不带上界的重复：按行号报出（点类的 `*`、`+`、`{n,}`；有上界的、窄字符类的、注释里的都不算）。
    // REQ: EXT-003
    #[test]
    fn ext_003_yara_unbounded_repeat_lines() {
        let source = r#"rule a {
  strings:
    $a = /ab+c/ // 窄类，不报
    $b = /.*/ 
    $c = /[a-z]+x/
    $d = /\x20-\x7e{4,}/ 窄类，不报
    $e = /[\s\S]*.*\/\// end
    $f = /x.{3}/ 
    // $g = /.+/
  condition: any of them
}"#;
        assert_eq!(unbounded_repeat_lines(source), [4, 7]);
        // 正则串里带转义的斜杠
        assert_eq!(
            regex_body(r#"    $u = /http:\/\/x*/ mods"#),
            Some(r"http:\/\/x*")
        );
        assert_eq!(regex_body("  condition: $a and not $b"), None);
        assert_eq!(regex_body(r#"  $n = "a/b""#), None);
        // 嵌套在量词里的不带上界重复（调研实测会灾难性回溯的写法）、不带上界的区间
        assert_eq!(
            unbounded_repeat_lines("rule x {\n strings: $r = /(.*a){20}/ condition: $r }"),
            [2]
        );
        assert_eq!(
            unbounded_repeat_lines("rule y { strings: $s = /ab.{2,}/ condition: $s }"),
            [1]
        );
        assert!(
            unbounded_repeat_lines("rule z { strings: $s = /a.{2,5}/ condition: $s }").is_empty()
        );
    }
}
