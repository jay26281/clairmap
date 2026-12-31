//! 抽取长操作的执行器（ADR-0039 D93 第 3–8 点、D101）。
//!
//! 抽取在核心进程里跑，不起 worker：协调线程（调用方的线程）认领任务、把任务交给 `extract.threads` 个匹配线程、
//! 按文档批量提交；匹配线程各自一条只读连接分页读 IR（[`parse::ir_blocks_after`]）、喂给后端（[`MatchBackend`]）。
//!
//! - 每份文档：只读事务里取当前解析代次与块（按 `seq` 分页，每页至多 1,000 块或累计文本 8 MiB），匹配；写事务里先核对
//!   “该文档的当前解析代次仍是读到的那一代”，再结束尝试、写提及与标签、更新 `ext_doc_state`；代次已变就放弃结果、
//!   尝试以 `done` 结束（新代次的解析提交时已经排了新任务）。
//! - 写入按文档批量：一个写事务至多 64 份文档或 5 万行。整批因一条坏行失败时逐份重试，坏的那份只影响它自己
//!   （尝试记 `failed` / `internal`，按 `infra::jobs` 的规则重试一次）。
//! - 超时（D101 第 4 点）：整份不提交、记 `timeout`、不重试；候选数达到 `extract.max_mentions_per_doc`：照常提交并记截断。
//! - 放宽扫描（D122）在严格扫描完成后，用独立预算重读同一代 IR；失败或截断只丢弃放宽候选，不影响严格结果。
//! - 中断（`ExtractRequest::interrupt`）：进行中的文档不提交，长操作以 `interrupted` 收尾，它名下的任务由
//!   `infra::jobs::recover_op` 放回队列（长操作收尾的同一个写事务里）。中断落在分类阶段时（抽取阶段已经结束）
//!   进行中的分类照常提交、不再认领，运行同样以 `interrupted` 收尾，还没认领的分类任务留在队列。
//! - 审计：`extract` 长操作记 begin / done（或 failed）；done 的 detail 只有计数、枚举、规则集指纹与 `canon_v`
//!   （LOG-004：不含任何匹配到的值、样例文本或文档内容）。

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, ScopedJoinHandle};
use std::time::{Duration, Instant};

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::extract_cmd::{ExtractSummary, ExtractTrigger};
use clairmap_contracts::ir::ParserInfo;
use clairmap_contracts::ontology::{CANON_VERSION, EntityType, ONTOLOGY_REVISION};
use clairmap_contracts::worker::{AttemptResult, Reason};
use clairmap_rules::engine::{
    BlockInput, Budget, CandidateMention, ExternalRefInput, ExtractError, Extraction,
    RelaxedCandidate, RequiredWords,
};

use super::backend::{MatchBackend, RulesetBackend};
use super::commit::{self, ExtractCommit, FactProducer};
use super::judgement::Coverage;
use super::rule_version::{RuleProof, save_extraction};
use super::ruleset::{RulesetOptions, active_ruleset_with_options};
use super::store::{self, DocState};
use super::{RELAXED_LIMIT, classify, relaxed, ruleset::ActiveRuleset};
use crate::infra::crypto::keystore::derive::Secret32;
use crate::infra::db::{
    AuditDetail, Db, DbError, DbKind, OpHandle, OpSpec, Query, ReadOnlyDb, SqlError, SqlErrorKind,
    Tx, WriteError, hex_lower, meta_get, meta_set,
};
use crate::infra::jobs::{self, Claimed, Finished, JobKind, TaskState};
use crate::infra::sandbox::AttemptOutcome;
use crate::modules::ingest::{BUSY_BACKOFF_CAP_MS, BUSY_BACKOFF_START_MS, BUSY_RETRY_DEADLINE};
use crate::modules::parse;
use crate::modules::project::ProjectSession;

/// 抽取运行的范围（D93 第 5、7 点）。
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) enum ExtractScope {
    /// 只消费队列里已排着的抽取任务（自动接续与不带选项的 `extract run`）。
    Queued,
    /// 流水线只在期限内认领新任务，已认领的结果照常提交。
    Batch(Duration),
    /// 为这一份文档排新代次，再消费（`--doc <ID>`）。文档没有当前 IR 时不排。
    Document(String),
    /// 为全部有当前 IR 的文档排新代次，再消费（`--all`）。
    All,
    /// 只为“上次抽取所用规则集指纹 ≠ 当前指纹”的文档排新代次，再消费（`--stale`）。
    Stale,
    /// 先把 `failed` 的抽取任务重新入队，再消费（`--retry-failed`）。
    RetryFailed,
}

impl ExtractScope {
    /// 审计 detail 里的枚举值。
    const fn as_str(&self) -> &'static str {
        match self {
            Self::Queued | Self::Batch(_) => "queued",
            Self::Document(_) => "document",
            Self::All => "all",
            Self::Stale => "stale",
            Self::RetryFailed => "retry_failed",
        }
    }
}

/// 一次抽取运行的请求（命令层构造）。
pub(crate) struct ExtractRequest {
    /// 触发方式（审计 `trigger`）。
    pub(crate) trigger: ExtractTrigger,
    /// 范围。
    pub(crate) scope: ExtractScope,
    /// 匹配线程数（`extract.threads`；0 为自动）。
    pub(crate) threads: u32,
    /// 每份文档的时限（`extract.doc_timeout_secs`）。
    pub(crate) doc_timeout: Duration,
    /// 每份文档的候选提及数上限（`extract.max_mentions_per_doc`）。
    pub(crate) max_mentions: u32,
    /// 中断标志：置起后不再认领新任务，进行中的文档不提交（适配层在 Ctrl-C 时置起）。没有给时不中断。
    pub(crate) interrupt: Option<Arc<AtomicBool>>,
    /// 输入超过这么多 MiB 的文档不做 YARA 分类（`extract.yara_max_mb`）。
    pub(crate) yara_max_mb: u32,
    /// 分类与规则编译检查要用的沙箱环境（产品位置与生效的沙箱配置）；没有时不做分类，任务留在队列。
    pub(crate) sandbox: Option<classify::SandboxEnv>,
}

/// 抽取进度：只有计数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExtractProgress {
    /// 本次运行认领的文档数（去重）。
    pub(crate) documents: u64,
    /// 已知总数（开始时是队列里的任务数）。
    pub(crate) total: u64,
    /// 已结束的文档数（任何结果）。
    pub(crate) completed: u64,
}

/// 抽取运行失败。错误信息是固定文字，不含资料的名称、路径与内容。
#[derive(Debug)]
pub(crate) enum ExtractRunError {
    /// 本项目已有存活的抽取长操作。
    Busy,
    /// 数据库或审计的错误。
    Store(DbError),
    /// 库里的 `canon_v` 或 `ontology_revision` 比程序的大：拒绝运行（D94 第 6 点）。
    MetaNewer,
    /// 匹配线程异常结束（引擎缺陷）：进行中的文档没有提交，任务已放回队列。
    WorkerFailed,
}

impl ExtractRunError {
    /// 失败事件的 `error_class`。
    fn class(&self) -> &'static str {
        match self {
            Self::Busy => "op_conflict",
            Self::Store(DbError::Audit(_)) => "audit_error",
            Self::Store(DbError::Busy { .. }) => "db_busy",
            Self::Store(_) => "db_error",
            Self::MetaNewer => "meta_newer",
            Self::WorkerFailed => "worker_failed",
        }
    }
}

impl std::fmt::Display for ExtractRunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => f.write_str("本项目已有一个抽取运行正在进行"),
            Self::Store(error) => write!(f, "抽取失败：{error}"),
            Self::MetaNewer => {
                f.write_str("库由更新的程序写入，抽取拒绝运行（运行 doctor 查看原因）")
            }
            Self::WorkerFailed => f.write_str("抽取线程异常结束；进行中的文档没有提交，请稍后重试"),
        }
    }
}

impl std::error::Error for ExtractRunError {}

impl From<DbError> for ExtractRunError {
    fn from(error: DbError) -> Self {
        match error {
            DbError::OpConflict => Self::Busy,
            other => Self::Store(other),
        }
    }
}

impl From<SqlError> for ExtractRunError {
    fn from(error: SqlError) -> Self {
        Self::Store(DbError::Sql(error))
    }
}

/// 块分页：每页至多这么多个块（D101 第 1 点）。
const PAGE_BLOCKS: u32 = 1_000;
/// 块分页：一页累计的文本达到这么多字节就截页，下一页从截断处接着读。
const PAGE_BYTES: usize = 8 * 1024 * 1024;
/// 放宽扫描每份文档的独立时限，从严格扫描结束后开始计。
const RELAXED_TIMEOUT: Duration = Duration::from_secs(30);
/// 一个写事务至多提交这么多份文档（D93 第 3 点）。
const BATCH_DOCUMENTS: usize = 64;
/// 一个写事务至多写这么多行（提及、标签与每份文档的状态行合计）。
const BATCH_ROWS: usize = 50_000;
/// 范围排队的写事务至多处理这么多份文档（D93 第 5 点）。
const ENQUEUE_PAGE: u32 = 10_000;
/// 没有结果到来时多久看一次匹配线程是否还活着。
const WORKER_POLL: Duration = Duration::from_millis(500);
/// 自动线程数（`extract.threads = 0`）：可用核数与 4 的较小者（D101 第 5 点）。
const AUTO_THREADS_CAP: usize = 4;

/// 消费本项目的抽取队列（ADR-0039 D93 第 3 点）。见模块文档。
///
/// - `session`：项目的写会话（调用方已按 `extract` 动作取得）；
/// - `global`：全局库（导入的规则包与启停；装配规则集用）；
/// - `request`：触发方式、范围与预算；
/// - `progress`：进度回调，每份文档结束后调用一次；没有给时不报进度。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) fn run_extract(
    session: &ProjectSession,
    global: &Db,
    request: &ExtractRequest,
    progress: Option<&(dyn Fn(ExtractProgress) + Send + Sync)>,
) -> Result<ExtractSummary, ExtractRunError> {
    run_extract_committing(session, global, request, progress, None)
}

pub(crate) fn run_extract_committing(
    session: &ProjectSession,
    global: &Db,
    request: &ExtractRequest,
    progress: Option<&(dyn Fn(ExtractProgress) + Send + Sync)>,
    on_commit: Option<&ExtractCommit<'_>>,
) -> Result<ExtractSummary, ExtractRunError> {
    run_extract_configured(
        session,
        global,
        request,
        progress,
        on_commit,
        RulesetOptions::default(),
    )
}

pub(crate) struct PreparedRules {
    backend: RulesetBackend,
    words: Arc<RequiredWords>,
    pub(crate) proof: RuleProof,
}

impl PreparedRules {
    /// 只在同一对读快照里装配，不认领任务，也不写库。
    pub(crate) fn prepare(
        global: &Query<'_>,
        project: &Query<'_>,
        options: RulesetOptions,
    ) -> Result<Self, SqlError> {
        let (active, proof) = assemble_in(global, project, options)?;
        let backend = RulesetBackend::new(active.ruleset, active.composition, options.relax_level);
        let words = super::ruleset::required_words(global)?;
        Ok(Self {
            backend,
            words,
            proof,
        })
    }

    pub(crate) fn run(
        &self,
        session: &ProjectSession,
        global: &Db,
        request: &ExtractRequest,
        progress: Option<&(dyn Fn(ExtractProgress) + Send + Sync)>,
        on_commit: Option<&ExtractCommit<'_>>,
    ) -> Result<ExtractSummary, ExtractRunError> {
        let revisions = global.read(crate::modules::llm::judgement_revisions)?;
        run_extract_with_commit(
            session,
            request,
            &self.backend,
            progress,
            on_commit,
            Some(self.proof.clone()),
            Replay {
                revisions,
                words: Arc::clone(&self.words),
            },
        )
    }
}

pub(crate) fn run_extract_configured(
    session: &ProjectSession,
    global: &Db,
    request: &ExtractRequest,
    progress: Option<&(dyn Fn(ExtractProgress) + Send + Sync)>,
    on_commit: Option<&ExtractCommit<'_>>,
    options: RulesetOptions,
) -> Result<ExtractSummary, ExtractRunError> {
    let prepared = session.db.read(|project| {
        Ok(global.read(|global| PreparedRules::prepare(global, project, options)))
    })??;
    prepared.run(session, global, request, progress, on_commit)
}

/// 同 [`run_extract`]，匹配后端由调用方给（测试用假后端；D91 的接缝）。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) fn run_extract_with(
    session: &ProjectSession,
    request: &ExtractRequest,
    backend: &dyn MatchBackend,
    progress: Option<&(dyn Fn(ExtractProgress) + Send + Sync)>,
) -> Result<ExtractSummary, ExtractRunError> {
    run_extract_with_commit(
        session,
        request,
        backend,
        progress,
        None,
        None,
        Replay::default(),
    )
}

fn run_extract_with_commit(
    session: &ProjectSession,
    request: &ExtractRequest,
    backend: &dyn MatchBackend,
    progress: Option<&(dyn Fn(ExtractProgress) + Send + Sync)>,
    on_commit: Option<&ExtractCommit<'_>>,
    proof: Option<RuleProof>,
    replay: Replay,
) -> Result<ExtractSummary, ExtractRunError> {
    // 库里的规范化版本或本体修订号比程序的大：不登记长操作、不写任何东西（D94 第 6 点）。
    check_meta(&session.db)?;
    let fingerprint = hex_lower(&backend.fingerprint());
    let composition = backend.composition();
    let mut op = session.db.begin_op(
        OpSpec::new(AuditAction::Extract, session.via)
            .target(session.id.clone())
            .exclusive()
            .detail(begin_detail(request)),
    )?;
    // 装配与登记完成后才开始计算消费期限。一次冷启动也必须能认领实际待办。
    let batch_deadline = match request.scope {
        ExtractScope::Batch(budget) => Some(Instant::now() + budget),
        _ => None,
    };
    let mut run = Run {
        session,
        op: &op,
        request,
        batch_deadline,
        backend,
        on_commit,
        context: CommitContext {
            ids: crate::infra::ids::HmacIds::new(session.keys.id_key()),
            proof,
            replay,
            fingerprint: fingerprint.clone(),
            engine_version: composition.engine_version.clone(),
            packs_json: serde_json::to_string(&composition.packs).unwrap_or_else(|_| "[]".into()),
            dictionaries_json: serde_json::to_string(&composition.dictionaries)
                .unwrap_or_else(|_| "[]".into()),
            yara_digest: backend.yara_digest().map(|digest| hex_lower(&digest)),
        },
        progress,
        seen: BTreeSet::new(),
        retry: VecDeque::new(),
        retry_set: BTreeSet::new(),
        totals: Totals::default(),
        outcomes: HashMap::new(),
        settled: 0,
        total: 0,
    };
    let driven = run.drive();
    let interrupted = run.interrupted();
    let totals = run.totals;
    let settled = run.settled;
    let seen = run.seen.len() as u64;
    // 每份任务在本次运行里最后一次尝试的结论（重试过的以最后一次为准；不采 `jobs::run_counts`：手动重试把尝试次数清零后，
    // 它按尝试记录重算会把清零前的失败也算进 `failed`）。
    let finals: Vec<DocFinal> = run.outcomes.values().copied().collect();
    let count = |pick: fn(&DocFinal) -> bool| {
        finals
            .iter()
            .filter(|final_state| pick(final_state))
            .count() as u64
    };

    let by_type = if matches!(request.scope, ExtractScope::Batch(_)) {
        Vec::new()
    } else {
        session
            .db
            .read(|view| store::count_mentions_by_type(view, None))
            .unwrap_or_default()
    };
    // 还排着的抽取任务：队列里的，加上本次运行名下仍 `running`、收尾时由 `recover_op` 放回队列的。
    let remaining = remaining_count(session, op.id());
    let summary = ExtractSummary {
        op_id: op.id().to_string(),
        trigger: request.trigger,
        documents: seen,
        done: count(|final_state| final_state.done),
        failed: count(|final_state| final_state.failed),
        timeout: count(|final_state| final_state.timeout),
        truncated: count(|final_state| final_state.truncated),
        mentions_new: totals.inserted,
        mentions_updated: totals.updated,
        mentions_retired: totals.retired,
        suppressed: totals.suppressed,
        judgements_unjudged: totals.judgements_unjudged,
        judgements_unpublished: totals.judgements_unpublished,
        tags_new: totals.tags_inserted,
        tags_retired: totals.tags_retired,
        classify: None,
        ruleset: fingerprint,
        canon_v: CANON_VERSION,
        interrupted,
        remaining,
        stale_reasons: None,
        unavailable: None,
        registered_loss: None,
    };
    let detail = done_detail(&summary, settled, &by_type, totals);
    if let Some(progress) = progress {
        progress(ExtractProgress {
            documents: seen,
            total: seen.saturating_add(remaining),
            completed: settled,
        });
    }

    match driven {
        Ok(()) if !interrupted => {
            // 运行结束前消费本项目的分类任务：命中的规则写 `yara` 标签，分类的计数进 done 事件。
            let mut summary = summary;
            let idle = summary.documents == 0;
            summary.classify =
                classify::drain(session, &op, request, backend, batch_deadline, idle);
            // 中断落在分类阶段（抽取阶段结束之后才置起）：进行中的分类照常提交，drain 不再认领新任务；
            // 运行同样以 `interrupted` 收尾（退出码 130），还排着的分类任务下次再消费（D93 第 8 点）。
            if request
                .interrupt
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::SeqCst))
            {
                summary.interrupted = true;
                summary.remaining = remaining_with_classify(session, op.id());
                let _ = op.abort_with(
                    "interrupted",
                    done_detail(&summary, settled, &by_type, totals),
                );
                return Ok(summary);
            }
            finish_op(&mut op, done_detail(&summary, settled, &by_type, totals))?;
            Ok(summary)
        }
        Ok(()) => {
            // 中断：进行中的文档没有提交；长操作以 interrupted 收尾，它名下的任务由 recover_op 放回队列。
            let _ = op.abort_with("interrupted", detail);
            Ok(summary)
        }
        Err(error) => {
            let _ = op.abort_with(error.class(), AuditDetail::new());
            Err(error)
        }
    }
}

/// 还排着的任务数：队列里的抽取任务，加上本次运行名下仍 `running`、收尾时由 `recover_op` 放回队列的。
fn remaining_count(session: &ProjectSession, op_id: &str) -> u64 {
    session
        .db
        .read(|view| {
            Ok(jobs::queued_count_of(view, &[JobKind::Extract])?
                + jobs::running_count_of(view, op_id)?)
        })
        .unwrap_or(0)
}

/// 运行在分类阶段被中断时的 `remaining`：抽取的（[`remaining_count`]）加上队列里还排着的分类任务——
/// 它们同样由下一次 `extract run` 消费。
fn remaining_with_classify(session: &ProjectSession, op_id: &str) -> u64 {
    let queued_classify = session
        .db
        .read(|view| jobs::queued_count_of(view, &[JobKind::Classify]))
        .unwrap_or(0);
    remaining_count(session, op_id).saturating_add(queued_classify)
}

/// 在同一对快照里装配当前生效的规则集（全局库 + 项目库）。
fn assemble_in(
    global: &Query<'_>,
    project: &Query<'_>,
    options: RulesetOptions,
) -> Result<(ActiveRuleset, RuleProof), SqlError> {
    let active = active_ruleset_with_options(global, Some(project), options)?;
    let fingerprint = hex_lower(&active.ruleset.fingerprint());
    let proof = RuleProof::certify(global, project, fingerprint, options)?;
    Ok((active, proof))
}

#[cfg(test)]
fn assemble(
    session: &ProjectSession,
    global: &Db,
    options: RulesetOptions,
) -> Result<(ActiveRuleset, RuleProof), ExtractRunError> {
    Ok(session
        .db
        .read(|project| Ok(global.read(|global| assemble_in(global, project, options))))??)
}

/// 库里的 `canon_v` / `ontology_revision` 不比程序的大才继续（D94 第 6 点）。
fn check_meta(db: &Db) -> Result<(), ExtractRunError> {
    let (canon_v, revision) = db.read(|view| {
        Ok((
            meta_get(view, "canon_v")?,
            meta_get(view, "ontology_revision")?,
        ))
    })?;
    for (stored, current) in [(canon_v, CANON_VERSION), (revision, ONTOLOGY_REVISION)] {
        let Some(stored) = stored else { continue };
        let value: u32 = stored.trim().parse().map_err(|_| {
            ExtractRunError::Store(DbError::Sql(SqlError::invalid_input(
                "库里的规范化版本或本体修订号不是数字",
            )))
        })?;
        if value > current {
            return Err(ExtractRunError::MetaNewer);
        }
    }
    Ok(())
}

/// begin 事件的 detail：触发方式与范围（枚举）。
fn begin_detail(request: &ExtractRequest) -> AuditDetail {
    AuditDetail::new()
        .label("trigger", trigger_label(request.trigger))
        .label("scope", request.scope.as_str())
}

const fn trigger_label(trigger: ExtractTrigger) -> &'static str {
    match trigger {
        ExtractTrigger::Auto => "auto",
        ExtractTrigger::Manual => "manual",
    }
}

/// done 事件的 detail：只有计数、枚举、规则集指纹与 `canon_v`（D93 第 10 点、LOG-004）。
/// `by_type` 是本次运行结束后项目里生效的提及按类型的计数（只写非零项，键是 `type_<类型代码>`）。
fn done_detail(
    summary: &ExtractSummary,
    settled: u64,
    by_type: &[(String, u64)],
    totals: Totals,
) -> AuditDetail {
    let relaxed = totals.relaxed;
    let mut detail = AuditDetail::new()
        .label("trigger", trigger_label(summary.trigger))
        .count("documents", summary.documents)
        .count("done", summary.done)
        .count("failed", summary.failed)
        .count("timeout", summary.timeout)
        .count("truncated", summary.truncated)
        .count("settled", settled)
        .count("mentions_new", summary.mentions_new)
        .count("mentions_updated", summary.mentions_updated)
        .count("mentions_retired", summary.mentions_retired)
        .count("suppressed", summary.suppressed)
        .count("tags_new", summary.tags_new)
        .count("tags_retired", summary.tags_retired)
        .count("remaining", summary.remaining)
        .flag("interrupted", summary.interrupted)
        .hash("ruleset", &summary.ruleset)
        .count("canon_v", u64::from(summary.canon_v));
    for (key, count) in [
        ("storage_dropped", totals.storage_dropped),
        ("candidates_rejected", totals.candidates_rejected),
        ("relaxed_truncated", relaxed.truncated),
        ("relaxed_timeout", relaxed.timeout),
        ("relaxed_failed", relaxed.failed),
    ] {
        if count > 0 {
            detail = detail.count(key, count);
        }
    }
    if let Some(classify) = summary.classify {
        detail = detail
            .count("classify_documents", classify.documents)
            .count("classify_done", classify.done)
            .count("classify_failed", classify.failed)
            .count("classify_skipped_size", classify.skipped_size)
            .flag("classify_engine_available", classify.engine_available);
    }
    for (entity_type, count) in by_type {
        if *count == 0 {
            continue;
        }
        let Some(key) = type_key(entity_type) else {
            continue;
        };
        detail = detail.count(key, *count);
    }
    detail
}

/// 实体类型代码 → 审计 detail 的键 `type_<代码>`（键必须是编译期常量）。穷举、不带通配分支：新增类型必须在这里登记，
/// 漏登记时 [`type_key`] 返回 `None`（该类型不进 detail），测试 `log_004_type_keys_match_the_serialized_codes` 逐个核对。
fn type_key(entity_type: &str) -> Option<&'static str> {
    let parsed = crate::infra::db::parse_enum::<EntityType>(entity_type)?;
    Some(match parsed {
        EntityType::Ip => "type_ip",
        EntityType::Cidr => "type_cidr",
        EntityType::Domain => "type_domain",
        EntityType::Url => "type_url",
        EntityType::Mac => "type_mac",
        EntityType::Email => "type_email",
        EntityType::Phone => "type_phone",
        EntityType::IdCard => "type_id_card",
        EntityType::BankCard => "type_bank_card",
        EntityType::Uscc => "type_uscc",
        EntityType::Account => "type_account",
        EntityType::Credential => "type_credential",
        EntityType::PrivateKey => "type_private_key",
        EntityType::AccessKey => "type_access_key",
        EntityType::ConnectionString => "type_connection_string",
        EntityType::PasswordHash => "type_password_hash",
        EntityType::Certificate => "type_certificate",
        EntityType::Host => "type_host",
        EntityType::BusinessSystem => "type_business_system",
        EntityType::Person => "type_person",
        EntityType::Organization => "type_organization",
        EntityType::Department => "type_department",
        EntityType::Service => "type_service",
        EntityType::WebPath => "type_web_path",
        EntityType::Asn => "type_asn",
        EntityType::Wifi => "type_wifi",
        EntityType::NetworkZone => "type_network_zone",
        EntityType::MobileApp => "type_mobile_app",
        EntityType::MiniProgram => "type_mini_program",
        EntityType::OfficialAccount => "type_official_account",
        EntityType::AppId => "type_app_id",
        EntityType::ChatGroup => "type_chat_group",
        EntityType::DeviceSerial => "type_device_serial",
        EntityType::RemoteAccessId => "type_remote_access_id",
        EntityType::MobileDeviceId => "type_mobile_device_id",
        EntityType::Facility => "type_facility",
        EntityType::Product => "type_product",
        EntityType::Database => "type_database",
        EntityType::FileShare => "type_file_share",
        EntityType::FilePath => "type_file_path",
        EntityType::CodeRepo => "type_code_repo",
        EntityType::ContainerImage => "type_container_image",
        EntityType::FileHash => "type_file_hash",
        EntityType::DataAsset => "type_data_asset",
        EntityType::CloudAccount => "type_cloud_account",
        EntityType::CloudResource => "type_cloud_resource",
        EntityType::ObjectBucket => "type_object_bucket",
        EntityType::K8sCluster => "type_k8s_cluster",
        EntityType::UserGroup => "type_user_group",
        EntityType::AdDomain => "type_ad_domain",
        EntityType::PublicKey => "type_public_key",
        EntityType::Webhook => "type_webhook",
        EntityType::IdDocument => "type_id_document",
        EntityType::SocialAccount => "type_social_account",
        EntityType::MemberNo => "type_member_no",
        EntityType::VehicleId => "type_vehicle_id",
        EntityType::Address => "type_address",
        EntityType::FinancialAccount => "type_financial_account",
        EntityType::Vulnerability => "type_vulnerability",
        EntityType::ReportedIssue => "type_reported_issue",
        EntityType::ThreatEntity => "type_threat_entity",
        EntityType::FilingNumber => "type_filing_number",
    })
}

/// 带忙重试地记 done。
fn finish_op(op: &mut OpHandle<'_>, detail: AuditDetail) -> Result<(), ExtractRunError> {
    let started = Instant::now();
    let mut step = BUSY_BACKOFF_START_MS.max(1);
    loop {
        match op.finish_by_ref(detail.clone()) {
            Ok(()) => return Ok(()),
            Err(DbError::Busy { .. }) if started.elapsed() < BUSY_RETRY_DEADLINE => {
                thread::sleep(Duration::from_millis(step));
                step = step.saturating_mul(2).min(BUSY_BACKOFF_CAP_MS.max(1));
            }
            Err(error) => return Err(ExtractRunError::Store(error)),
        }
    }
}

/// 匹配线程数：0 为自动（可用核数与 4 的较小者），否则按配置（至多 16）。
fn thread_count(configured: u32) -> usize {
    if configured > 0 {
        return configured.min(16) as usize;
    }
    thread::available_parallelism()
        .map(|count| count.get().min(AUTO_THREADS_CAP))
        .unwrap_or(1)
        .max(1)
}

// ---------------------------------------------------------------------------------------------
// 协调线程：认领、派给匹配线程、按文档批量提交
// ---------------------------------------------------------------------------------------------

/// 重抽时沿用已有判断要用的：现有模型配置的修订，和各规则的必需词。
#[derive(Default)]
struct Replay {
    revisions: Vec<String>,
    words: Arc<RequiredWords>,
}

/// 提交一批结果时不变的上下文。
struct CommitContext {
    ids: crate::infra::ids::HmacIds,
    replay: Replay,
    proof: Option<RuleProof>,
    fingerprint: String,
    engine_version: String,
    packs_json: String,
    dictionaries_json: String,
    yara_digest: Option<String>,
}

/// 本次运行的累计计数（进结果数据与审计 detail）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Totals {
    inserted: u64,
    updated: u64,
    retired: u64,
    suppressed: u64,
    judgements_unjudged: u64,
    judgements_unpublished: u64,
    storage_dropped: u64,
    candidates_rejected: u64,
    tags_inserted: u64,
    tags_retired: u64,
    relaxed: RelaxedCounts,
}

/// 放宽丢弃只写独立的审计计数，不算作 L0 的失败或截断。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct RelaxedCounts {
    truncated: u64,
    timeout: u64,
    failed: u64,
}

/// 一次消费运行的状态。
struct Run<'a> {
    session: &'a ProjectSession,
    op: &'a OpHandle<'a>,
    request: &'a ExtractRequest,
    batch_deadline: Option<Instant>,
    backend: &'a dyn MatchBackend,
    context: CommitContext,
    on_commit: Option<&'a ExtractCommit<'a>>,
    progress: Option<&'a (dyn Fn(ExtractProgress) + Send + Sync)>,
    /// 本次运行认领过的任务（进度事件的“已认领”）。
    seen: BTreeSet<String>,
    /// 本次运行待重试的任务（排在全部其他任务之后）。
    retry: VecDeque<String>,
    retry_set: BTreeSet<String>,
    totals: Totals,
    /// 每份任务在本次运行里最后一次尝试的结论（任务 ID → 结论）。
    outcomes: HashMap<String, DocFinal>,
    /// 已结束的文档数（任何结果）。
    settled: u64,
    /// 进度的已知总数（开始时是队列里的任务数，只增不减）。
    total: u64,
}

/// 一份文档交给写线程的结果。
struct DocResult {
    claimed: Claimed,
    started: Instant,
    outcome: DocOutcome,
}

/// 匹配线程对一份文档的结论。
enum DocOutcome {
    /// 匹配完成。`generation` 为 `None`：文档没有当前 IR，没有可抽取的内容。
    Matched {
        generation: Option<u32>,
        extraction: Extraction,
        relaxed: RelaxedScan,
    },
    /// 超过时限：整份不提交（D101 第 4 点）。
    Timeout,
    /// 内部错误（含读 IR 失败）：按 `infra::jobs` 的规则重试一次。
    Internal,
    /// 中断标志在文档中途置起：结果丢弃，任务留给长操作收尾时放回队列。
    Interrupted,
}

/// 只有完整的放宽扫描交付候选；不提交任何中途得到的前缀。
enum RelaxedScan {
    Skipped,
    Complete(Vec<RelaxedCandidate>),
    Truncated,
    Failed(ExtractError),
}

impl RelaxedScan {
    fn candidates(&self) -> &[RelaxedCandidate] {
        match self {
            Self::Complete(candidates) => candidates,
            _ => &[],
        }
    }
}

impl DocResult {
    /// 提交这份文档要写的行数（提及、标签、放宽候选与状态行）。
    fn rows(&self) -> usize {
        match &self.outcome {
            DocOutcome::Matched {
                extraction,
                relaxed,
                ..
            } => extraction.mentions.len() + extraction.tags.len() + relaxed.candidates().len() + 1,
            _ => 1,
        }
    }
}

impl Run<'_> {
    fn interrupted(&self) -> bool {
        self.request
            .interrupt
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst))
    }

    /// 一个写事务，数据库忙时带退避重试到期限（与解析相同：5 分钟）。
    fn write<R>(
        &self,
        mut body: impl FnMut(&mut Tx<'_>) -> Result<R, SqlError>,
    ) -> Result<R, ExtractRunError> {
        let started = Instant::now();
        let mut step = BUSY_BACKOFF_START_MS.max(1);
        loop {
            match self.op.write(&mut body) {
                Ok(value) => return Ok(value),
                Err(error)
                    if is_busy(&error)
                        && !self.batch_expired()
                        && started.elapsed() < BUSY_RETRY_DEADLINE =>
                {
                    thread::sleep(
                        Duration::from_millis(step)
                            .min(BUSY_RETRY_DEADLINE.saturating_sub(started.elapsed())),
                    );
                    step = step.saturating_mul(2).min(BUSY_BACKOFF_CAP_MS.max(1));
                }
                Err(error) => return Err(ExtractRunError::Store(db_error_of(error))),
            }
        }
    }

    /// 按范围排队（`--doc` / `--all` / `--stale` / `--retry-failed`），然后消费队列。
    fn batch_expired(&self) -> bool {
        self.batch_deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
    }

    fn drive(&mut self) -> Result<(), ExtractRunError> {
        self.enqueue_scope()?;
        self.total = self
            .session
            .db
            .read(|view| jobs::queued_count_of(view, &[JobKind::Extract]))
            .unwrap_or(0);
        if self.total == 0
            && let Some(proof) = &self.context.proof
        {
            // 配置修订可变化而有效指纹相同。空运行也登记已复验的装配输入。
            self.write(|tx| save_extraction(tx, proof))?;
        }
        let threads = thread_count(self.request.threads);
        // 匹配线程借用的都是共享引用：先拷出来，`self` 才能在协调循环里可变借用。
        let session: &ProjectSession = self.session;
        let db = &session.db;
        let key = session.keys.db_key();
        let path = session.db.path().to_path_buf();
        let kind = DbKind::Project {
            project_id: session.id.clone(),
        };
        let backend = self.backend;
        let request = self.request;
        let (job_tx, job_rx) = channel::<Claimed>();
        let job_rx = Mutex::new(job_rx);
        let (result_tx, result_rx) = channel::<DocResult>();
        let mut pending: Vec<DocResult> = Vec::new();
        let mut pending_rows = 0_usize;
        let (key, path, kind, job_rx) = (&key, &path, &kind, &job_rx);
        let outcome = thread::scope(|scope| {
            let mut workers: Vec<ScopedJoinHandle<'_, ()>> = Vec::with_capacity(threads);
            for _ in 0..threads {
                let results = result_tx.clone();
                workers.push(scope.spawn(move || {
                    worker(db, key, path, kind, backend, request, job_rx, &results);
                }));
            }
            drop(result_tx);
            let driven = self.coordinate(
                &job_tx,
                &result_rx,
                &workers,
                &mut pending,
                &mut pending_rows,
            );
            // 关闭任务通道：匹配线程做完手头的任务就退出。
            drop(job_tx);
            let mut died = false;
            for worker in workers {
                died |= worker.join().is_err();
            }
            match driven {
                Ok(()) if died => Err(ExtractRunError::WorkerFailed),
                other => other,
            }
        });
        // 正常路径上 pending 已在循环里提交；这里只是兜底（不会有内容）。
        if !pending.is_empty() {
            self.commit(&mut pending)?;
        }
        outcome
    }

    /// 主循环：把任务派给空闲的匹配线程，取回结果，攒够一批就提交。
    fn coordinate(
        &mut self,
        job_tx: &Sender<Claimed>,
        results: &Receiver<DocResult>,
        workers: &[ScopedJoinHandle<'_, ()>],
        pending: &mut Vec<DocResult>,
        pending_rows: &mut usize,
    ) -> Result<(), ExtractRunError> {
        let mut inflight = 0_usize;
        let mut draining = false;
        loop {
            while inflight < workers.len()
                && !draining
                && !self.interrupted()
                && (self.seen.is_empty() || !self.batch_expired())
            {
                match self.claim_next()? {
                    Some(claimed) => {
                        #[cfg(test)]
                        crate::runtime::test_support::reparse_kill_checkpoint(
                            "old_extract_claimed",
                        );
                        self.dispatch(job_tx, claimed)?;
                        inflight += 1;
                    }
                    None => draining = true,
                }
            }
            if inflight == 0 {
                if !pending.is_empty() {
                    self.commit(pending)?;
                    *pending_rows = 0;
                    if draining && !self.interrupted() && !self.batch_expired() {
                        // 提交前，同一资料的新任务可能正等旧任务结束。
                        draining = false;
                        continue;
                    }
                }
                if draining && !self.interrupted() && !self.batch_expired() {
                    // 队列取完：本次运行待重试的任务排在最后。
                    match self.claim_retry()? {
                        Some(claimed) => {
                            self.dispatch(job_tx, claimed)?;
                            inflight += 1;
                            draining = false;
                            continue;
                        }
                        None => return Ok(()),
                    }
                }
                return Ok(());
            }
            match results.recv_timeout(WORKER_POLL) {
                Ok(result) => {
                    inflight -= 1;
                    if matches!(result.outcome, DocOutcome::Interrupted) {
                        continue;
                    }
                    *pending_rows += result.rows();
                    pending.push(result);
                    if pending.len() >= BATCH_DOCUMENTS
                        || *pending_rows >= BATCH_ROWS
                        || self.interrupted()
                    {
                        self.commit(pending)?;
                        *pending_rows = 0;
                        draining = false;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if workers.iter().all(ScopedJoinHandle::is_finished) {
                        return Err(ExtractRunError::WorkerFailed);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Err(ExtractRunError::WorkerFailed),
            }
        }
    }

    fn dispatch(
        &mut self,
        job_tx: &Sender<Claimed>,
        claimed: Claimed,
    ) -> Result<(), ExtractRunError> {
        self.seen.insert(claimed.task_id.clone());
        self.retry_set.remove(&claimed.task_id);
        job_tx
            .send(claimed)
            .map_err(|_| ExtractRunError::WorkerFailed)
    }

    /// 认领队列里的下一个抽取任务（解析的循环只认 `parse`，这里只认 `extract`）。
    fn claim_next(&mut self) -> Result<Option<Claimed>, ExtractRunError> {
        let op_id = self.op.id().to_string();
        let skip = self.retry_set.clone();
        let fingerprint = &self.context.fingerprint;
        self.write(|tx| {
            while let Some(task) =
                jobs::claim_next_excluding(tx, &op_id, &[JobKind::Extract], &skip, &[])?
            {
                let view = tx.query_view();
                if !redundant_changed_extract(&view, &task, fingerprint)? {
                    return Ok(Some(task));
                }
                jobs::cancel_changed_task(tx, &task)?;
            }
            Ok(None)
        })
    }

    /// 认领本次运行待重试的任务（按任务 ID）。
    fn claim_retry(&mut self) -> Result<Option<Claimed>, ExtractRunError> {
        let op_id = self.op.id().to_string();
        while let Some(task_id) = self.retry.pop_front() {
            self.retry_set.remove(&task_id);
            let fingerprint = &self.context.fingerprint;
            let claimed = self.write(|tx| {
                let Some(task) = jobs::claim(tx, &task_id, &op_id)? else {
                    return Ok(None);
                };
                if redundant_changed_extract(&tx.query_view(), &task, fingerprint)? {
                    jobs::cancel_changed_task(tx, &task)?;
                    return Ok(None);
                }
                Ok(Some(task))
            })?;
            if claimed.is_some() {
                return Ok(claimed);
            }
        }
        Ok(None)
    }

    /// 按范围排队（D93 第 5、7 点）。每个写事务至多处理 [`ENQUEUE_PAGE`] 份文档。
    fn enqueue_scope(&mut self) -> Result<(), ExtractRunError> {
        let scope = self.request.scope.clone();
        match scope {
            ExtractScope::Queued | ExtractScope::Batch(_) => {}
            ExtractScope::Document(document_id) => {
                let has_ir = self
                    .session
                    .db
                    .read(|view| Ok(parse::extraction_ir(view, &document_id)?.is_some()))?;
                if has_ir {
                    self.write(|tx| {
                        jobs::release_explicit_extract(tx, &document_id)?;
                        jobs::enqueue_next(tx, JobKind::Extract, &document_id)?;
                        Ok(())
                    })?;
                }
            }
            ExtractScope::All => {
                let mut after: Option<String> = None;
                loop {
                    let page = self.session.db.read(|view| {
                        parse::documents_for_extraction(view, after.as_deref(), ENQUEUE_PAGE)
                    })?;
                    if page.is_empty() {
                        break;
                    }
                    let last = page.last().cloned();
                    let full = page.len() as u32 >= ENQUEUE_PAGE;
                    self.write(|tx| {
                        for document_id in &page {
                            jobs::release_explicit_extract(tx, document_id)?;
                            jobs::enqueue_next(tx, JobKind::Extract, document_id)?;
                        }
                        Ok(())
                    })?;
                    after = last;
                    if !full {
                        break;
                    }
                }
            }
            ExtractScope::Stale => {
                let mut after: Option<String> = None;
                while !self.interrupted() {
                    let (last, candidates) = self.session.db.read(|view| {
                        let page = store::rule_states_page(view, after.as_deref(), ENQUEUE_PAGE)?;
                        let last = page
                            .last()
                            .filter(|_| page.len() as u32 == ENQUEUE_PAGE)
                            .map(|(doc, _, _)| doc.clone());
                        let mut out = Vec::new();
                        for (doc, fingerprint, revision) in page {
                            let stale = fingerprint != self.context.fingerprint
                                || super::commit::revisions(view, &doc)?
                                    .get(&FactProducer::Rules)
                                    .is_some_and(|stamp| stamp.revision != revision);
                            if stale && parse::extraction_ir(view, &doc)?.is_some() {
                                out.push(doc);
                            }
                        }
                        Ok((last, out))
                    })?;
                    if !candidates.is_empty() {
                        self.write(|tx| {
                            for document_id in &candidates {
                                jobs::release_explicit_extract(tx, document_id)?;
                                jobs::enqueue_next(tx, JobKind::Extract, document_id)?;
                            }
                            Ok(())
                        })?;
                    }
                    if last.is_none() {
                        break;
                    }
                    after = last;
                }
            }
            ExtractScope::RetryFailed => {
                self.write(|tx| {
                    jobs::requeue_failed_of(tx, JobKind::Extract)?;
                    Ok(())
                })?;
            }
        }
        Ok(())
    }

    /// 提交一批结果：先整批一个写事务；整批因 SQL 失败（非忙）时逐份重试，坏的那份只影响它自己。
    fn commit(&mut self, pending: &mut Vec<DocResult>) -> Result<(), ExtractRunError> {
        let batch = std::mem::take(pending);
        match self.write(|tx| commit_batch(tx, &self.context, &batch, self.on_commit)) {
            Ok(done) => self.record(done),
            // 整批失败：逐份重试。
            Err(ExtractRunError::Store(DbError::Sql(_))) => {
                for doc in &batch {
                    let single = self.write(|tx| {
                        commit_batch(tx, &self.context, std::slice::from_ref(doc), self.on_commit)
                    });
                    match single {
                        Ok(done) => self.record(done)?,
                        Err(ExtractRunError::Store(DbError::Sql(_))) => {
                            // 这一份写不进去（坏行）：把它的尝试记为失败，任务按 jobs 的规则重试。
                            let claimed = &doc.claimed;
                            let outcome =
                                AttemptOutcome::bare(AttemptResult::Failed, Some(Reason::Internal));
                            let finished = self.write(|tx| jobs::finish(tx, claimed, &outcome))?;
                            self.after_finish(claimed, finished);
                            self.outcomes.insert(
                                claimed.task_id.clone(),
                                DocFinal {
                                    failed: true,
                                    ..DocFinal::default()
                                },
                            );
                            self.settled += 1;
                            self.report();
                        }
                        Err(error) => return Err(error),
                    }
                }
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    /// 记下一批提交的结果（计数、待重试的任务）并报进度。
    fn record(&mut self, done: BatchOutcome) -> Result<(), ExtractRunError> {
        self.totals.inserted += done.totals.inserted;
        self.totals.updated += done.totals.updated;
        self.totals.retired += done.totals.retired;
        self.totals.suppressed += done.totals.suppressed;
        self.totals.judgements_unjudged += done.totals.judgements_unjudged;
        self.totals.judgements_unpublished += done.totals.judgements_unpublished;
        self.totals.tags_inserted += done.totals.tags_inserted;
        self.totals.tags_retired += done.totals.tags_retired;
        self.totals.storage_dropped += done.totals.storage_dropped;
        self.totals.candidates_rejected += done.totals.candidates_rejected;
        self.totals.relaxed.truncated += done.totals.relaxed.truncated;
        self.totals.relaxed.timeout += done.totals.relaxed.timeout;
        self.totals.relaxed.failed += done.totals.relaxed.failed;
        self.settled += done.settled.len() as u64;
        for (task_id, final_state) in done.settled {
            self.outcomes.insert(task_id, final_state);
        }
        for task_id in done.requeued {
            if self.retry_set.insert(task_id.clone()) {
                self.retry.push_back(task_id);
            }
        }
        self.report();
        Ok(())
    }

    /// 一个任务结束后的 bookkeeping：可重试的原因回到队列时排到本次运行的最后。
    fn after_finish(&mut self, claimed: &Claimed, finished: Finished) {
        if let Finished::Committed {
            state: TaskState::Queued,
            ..
        } = finished
            && self.retry_set.insert(claimed.task_id.clone())
        {
            self.retry.push_back(claimed.task_id.clone());
        }
    }

    /// 进度事件（只有计数）。
    fn report(&self) {
        let Some(progress) = self.progress else {
            return;
        };
        let queued = self
            .session
            .db
            .read(|view| jobs::queued_count_of(view, &[JobKind::Extract]))
            .unwrap_or(0);
        let documents = self.seen.len() as u64;
        let total = self.total.max(documents.saturating_add(queued));
        progress(ExtractProgress {
            documents,
            total,
            completed: self.settled,
        });
    }
}

/// 一份任务在本次运行里最后一次尝试的结论（进结果数据与审计 detail）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct DocFinal {
    /// 抽取成功（尝试记 `done`）。
    done: bool,
    /// 抽取失败且不再自动重试（任务进 `failed`）。
    failed: bool,
    /// 因超时失败（整份不提交）。
    timeout: bool,
    /// 候选数达到上限而截断。
    truncated: bool,
}

/// 一批提交的结果。
#[derive(Default)]
struct BatchOutcome {
    totals: Totals,
    /// 结束尝试的任务与结论。
    settled: Vec<(String, DocFinal)>,
    /// 因可重试的原因回到队列的任务（本次运行最后再取）。
    requeued: Vec<String>,
}

fn redundant_changed_extract(
    view: &Query<'_>,
    task: &Claimed,
    fingerprint: &str,
) -> Result<bool, SqlError> {
    if jobs::is_after_changed_extract(view, &task.task_id)?
        && crate::modules::resolve::ReparsePeople::read(view, &[task.subject_id.clone()].into())?
            .affected(&task.subject_id)
    {
        return Ok(true);
    }
    Ok(jobs::shares_changed_extract(view, task)?
        && super::changed_reading::changed_extraction_current(view, &task.subject_id, fingerprint)?)
}

/// 在一个写事务里提交一批文档（至多 [`BATCH_DOCUMENTS`] 份或 [`BATCH_ROWS`] 行）：
/// 每份文档先核对解析代次，再结束尝试（`jobs::finish`，带条件），成功后写提及、标签与状态行。
fn commit_batch(
    tx: &mut Tx<'_>,
    context: &CommitContext,
    batch: &[DocResult],
    on_commit: Option<&ExtractCommit<'_>>,
) -> Result<BatchOutcome, SqlError> {
    // 第一次提交时在同一事务里登记库的规范化版本与本体修订号（D94 第 6 点）和用过的规则集（D93 第 6 点）；幂等。
    meta_set(tx, "canon_v", &CANON_VERSION.to_string())?;
    meta_set(tx, "ontology_revision", &ONTOLOGY_REVISION.to_string())?;
    store::ensure_ruleset(
        tx,
        &context.fingerprint,
        &context.engine_version,
        CANON_VERSION,
        ONTOLOGY_REVISION,
        &context.packs_json,
        &context.dictionaries_json,
    )?;
    if let Some(proof) = &context.proof {
        save_extraction(tx, proof)?;
    }
    let mut outcome = BatchOutcome::default();
    for doc in batch {
        let claimed = &doc.claimed;
        let document_id = claimed.subject_id.as_str();
        let duration_ms = u64::try_from(doc.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        if matches!(&doc.outcome, DocOutcome::Matched { .. })
            && redundant_changed_extract(&tx.query_view(), claimed, &context.fingerprint)?
        {
            jobs::cancel_changed_task(tx, claimed)?;
            continue;
        }
        let attempt = match &doc.outcome {
            DocOutcome::Matched { extraction, .. } => {
                let mut attempt = done_outcome(duration_ms);
                attempt.truncated = extraction.truncated;
                attempt
            }
            DocOutcome::Timeout => failed_outcome(Reason::Timeout, duration_ms),
            // 中断的结果不进批次；万一进了，按内部错误处理。
            DocOutcome::Internal | DocOutcome::Interrupted => {
                failed_outcome(Reason::Internal, duration_ms)
            }
        };
        let finished = jobs::finish(tx, claimed, &attempt)?;
        let Finished::Committed {
            result,
            state,
            reason,
        } = &finished
        else {
            continue; // 任务已不归本次运行（被启动恢复等收回）：什么也不写
        };
        outcome.settled.push((
            claimed.task_id.clone(),
            DocFinal {
                done: *result == AttemptResult::Done,
                failed: *state == TaskState::Failed,
                timeout: *state == TaskState::Failed && *reason == Some(Reason::Timeout),
                truncated: *result == AttemptResult::Done && attempt.truncated,
            },
        ));
        if *state == TaskState::Queued {
            outcome.requeued.push(claimed.task_id.clone());
        }
        if *result != AttemptResult::Done {
            continue;
        }
        let DocOutcome::Matched {
            generation: Some(generation),
            extraction,
            relaxed,
        } = &doc.outcome
        else {
            continue; // 没有当前 IR：尝试记 done，不写任何东西
        };
        let generation = *generation;
        if !parse::extraction_ir(&tx.query_view(), document_id)?
            .is_some_and(|head| head.generation == generation)
            || store::state_of(&tx.query_view(), document_id)?
                .is_some_and(|state| state.extract_generation > claimed.generation)
        {
            continue; // 旧解析结果或迟到的旧抽取任务不能盖过已经提交的结果。
        }
        let keep_column_scores = super::commit::revisions(&tx.query_view(), document_id)?
            .get(&FactProducer::ModelHeader)
            .is_some_and(|stamp| stamp.generation == generation);
        let rule_mentions = super::judgement::replay_strict(
            &tx.query_view(),
            document_id,
            generation,
            &context.replay.revisions,
            &context.replay.words,
            &extraction.mentions,
        )?;
        let rule_mentions = super::derived_keys::prepare(rule_mentions, &context.ids);
        let mentions =
            store::write_rule_mentions(tx, document_id, &rule_mentions, keep_column_scores)?;
        if keep_column_scores {
            super::source::merge_existing_model_hosts(tx, document_id)?;
        }
        let tags = store::write_doc_tags(tx, document_id, &extraction.tags)?;
        store::upsert_doc_state(
            tx,
            &DocState {
                document_id,
                parse_generation: generation,
                extract_generation: claimed.generation,
                ruleset_fp: &context.fingerprint,
                canon_v: CANON_VERSION,
                engine_version: &context.engine_version,
                mentions: mentions.live,
                suppressed: extraction.stats.suppressed,
                dropped: extraction.stats.dropped_oversize
                    + extraction.stats.dropped_invalid
                    + mentions.dropped,
                truncated: extraction.truncated,
                task_id: &claimed.task_id,
            },
        )?;
        #[cfg(test)]
        crate::runtime::test_support::record_reparse_extraction(
            tx,
            document_id,
            generation,
            &context.fingerprint,
        )?;
        // 只提交整组候选。L0、放宽失败或任一扫描截断时以空集合收回旧一轮的放宽结果。
        let complete = !extraction.truncated && mentions.dropped == 0;
        let scan = store::relaxed::Scan {
            doc: document_id,
            generation,
            fp: &context.fingerprint,
            task: &claimed.task_id,
        };
        let publish_replayed = relaxed::replace_scan(
            tx,
            &scan,
            if complete { relaxed.candidates() } else { &[] },
            &context.replay.revisions,
            &context.replay.words,
        )?;
        let rejected = extraction.stats.dropped_oversize + extraction.stats.dropped_invalid;
        commit::notify(
            tx,
            document_id,
            generation,
            FactProducer::Rules,
            mentions.dropped,
            rejected,
            on_commit,
        )?;
        if publish_replayed {
            relaxed::publish_true(tx, &scan, on_commit)?;
        }
        let coverage = match relaxed {
            _ if !complete => Coverage::Partial,
            RelaxedScan::Complete(_) | RelaxedScan::Skipped => Coverage::Full,
            RelaxedScan::Truncated | RelaxedScan::Failed(_) => Coverage::StrictOnly,
        };
        let returned = super::judgement::settle_legacy(
            tx,
            document_id,
            generation,
            coverage,
            &context.replay.words,
        )?;
        outcome.totals.judgements_unjudged += returned.unjudged;
        outcome.totals.judgements_unpublished += returned.unpublished;
        if complete {
            crate::modules::llm::run::retry_stale_judgement(tx, document_id, generation)?;
        }
        outcome.totals.storage_dropped += mentions.dropped;
        outcome.totals.candidates_rejected += rejected;
        match relaxed {
            RelaxedScan::Truncated => outcome.totals.relaxed.truncated += 1,
            RelaxedScan::Failed(ExtractError::Timeout) => outcome.totals.relaxed.timeout += 1,
            RelaxedScan::Failed(ExtractError::Internal) => outcome.totals.relaxed.failed += 1,
            RelaxedScan::Skipped | RelaxedScan::Complete(_) => {}
        }
        // 抽取提交之后（同一个写事务里）判断要不要为这份文档排分类任务。
        classify::after_extract(tx, document_id, generation, context.yara_digest.as_deref())?;
        outcome.totals.inserted += mentions.inserted;
        outcome.totals.updated += mentions.updated;
        outcome.totals.retired += mentions.retired;
        outcome.totals.suppressed += extraction.stats.suppressed;
        outcome.totals.tags_inserted += tags.inserted;
        outcome.totals.tags_retired += tags.retired;
    }
    Ok(outcome)
}

/// 成功的尝试记录：抽取器记 `clairmap.rules` 与引擎版本，耗时记 `duration_ms`（D93 第 7 点）。
fn done_outcome(duration_ms: u64) -> AttemptOutcome {
    let mut outcome = AttemptOutcome::bare(AttemptResult::Done, None);
    outcome.parser = Some(ParserInfo {
        id: clairmap_rules::ENGINE_ID.to_string(),
        version: clairmap_rules::ENGINE_VERSION.to_string(),
    });
    outcome.duration_ms = Some(duration_ms);
    outcome
}

fn failed_outcome(reason: Reason, duration_ms: u64) -> AttemptOutcome {
    let mut outcome = AttemptOutcome::bare(AttemptResult::Failed, Some(reason));
    outcome.duration_ms = Some(duration_ms);
    outcome
}

pub(super) fn is_busy(error: &WriteError<SqlError>) -> bool {
    match error {
        WriteError::Db(DbError::Busy { .. }) => true,
        WriteError::Db(DbError::Sql(sql)) | WriteError::Op(sql) => sql.kind() == SqlErrorKind::Busy,
        WriteError::OpAndAudit { op, .. } => op.kind() == SqlErrorKind::Busy,
        _ => false,
    }
}

pub(super) fn db_error_of(error: WriteError<SqlError>) -> DbError {
    match error {
        WriteError::Op(sql) => DbError::Sql(sql),
        WriteError::Audit(audit) | WriteError::OpAndAudit { audit, .. } => DbError::Audit(audit),
        WriteError::Db(error) => error,
    }
}

// ---------------------------------------------------------------------------------------------
// 匹配线程
// ---------------------------------------------------------------------------------------------

/// 匹配线程的只读来源：各自一条只读连接（D101 第 5 点）；打不开时退回会话的读连接（`Db::read` 串行取快照）。
enum Reader<'a> {
    Own(ReadOnlyDb),
    Shared(&'a Db),
}

impl<'a> Reader<'a> {
    fn open(db: &'a Db, key: &Secret32, path: &Path, kind: &DbKind) -> Self {
        match ReadOnlyDb::open(path, key, kind.clone()) {
            Ok(own) => Self::Own(own),
            Err(_) => Self::Shared(db),
        }
    }

    fn read<R>(&self, f: impl FnOnce(&Query<'_>) -> Result<R, SqlError>) -> Result<R, DbError> {
        match self {
            Self::Own(own) => own.read(f),
            Self::Shared(db) => db.read(f),
        }
    }
}

/// 匹配线程：取任务，分页读 IR，喂给后端，把结果交回协调线程。读到任务通道关闭为止。
#[allow(
    clippy::too_many_arguments,
    reason = "一个线程的全部上下文：库、密钥、路径、种类、后端、请求与两条通道"
)]
fn worker(
    db: &Db,
    key: &Secret32,
    path: &Path,
    kind: &DbKind,
    backend: &dyn MatchBackend,
    request: &ExtractRequest,
    jobs: &Mutex<Receiver<Claimed>>,
    results: &Sender<DocResult>,
) {
    let reader = Reader::open(db, key, path, kind);
    loop {
        let claimed = {
            let receiver = jobs.lock().unwrap_or_else(PoisonError::into_inner);
            receiver.recv()
        };
        let Ok(claimed) = claimed else { break };
        let started = Instant::now();
        // 匹配里 panic 只作废这一份：不接住的话这个线程就没了，它手里那份的结果永远不会交回来，协调线程会一直等下去。
        let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
            match_document(&reader, backend, request, &claimed.subject_id)
        }))
        .unwrap_or(DocOutcome::Internal);
        if results
            .send(DocResult {
                claimed,
                started,
                outcome,
            })
            .is_err()
        {
            break;
        }
    }
}

/// 读一份文档的当前 IR 并匹配。块按 `seq` 分页（每页至多 [`PAGE_BLOCKS`] 块或累计文本 [`PAGE_BYTES`] 字节），
/// 逐块喂给后端；外部引用最后喂入。读库失败按内部错误处理（该文档的尝试记 `internal`，按 jobs 的规则重试一次）。
fn match_document(
    reader: &Reader<'_>,
    backend: &dyn MatchBackend,
    request: &ExtractRequest,
    document_id: &str,
) -> DocOutcome {
    let deadline = Instant::now() + request.doc_timeout;
    let head = match reader.read(|view| parse::extraction_ir(view, document_id)) {
        Ok(Some(head)) => head,
        Ok(None) => {
            return DocOutcome::Matched {
                generation: None,
                extraction: empty_extraction(),
                relaxed: RelaxedScan::Skipped,
            };
        }
        Err(_) => return DocOutcome::Internal,
    };
    let mut doc = backend.begin(
        document_id,
        head.parser_id.as_deref(),
        Budget {
            deadline: Some(deadline),
            max_mentions: request.max_mentions,
        },
    );
    if let Err(error) = feed_document_blocks(
        reader,
        request,
        document_id,
        head.generation,
        deadline,
        |block| doc.feed(block),
    ) {
        return match error {
            BlockScanError::Match(error) => outcome_of(error),
            BlockScanError::Interrupted => DocOutcome::Interrupted,
        };
    }
    let refs = match reader.read(|view| parse::ir_external_refs(view, document_id, head.generation))
    {
        Ok(refs) => refs,
        Err(_) => return DocOutcome::Internal,
    };
    for reference in &refs {
        let fed = doc.feed_external_ref(&ExternalRefInput {
            kind: reference.kind,
            target: &reference.target,
            block_seq: reference.block_seq,
        });
        if let Err(error) = fed {
            return outcome_of(error);
        }
    }
    drop(refs);
    let extraction = match doc.finish() {
        Ok(extraction) => extraction,
        Err(error) => return outcome_of(error),
    };
    let relaxed = if extraction.truncated {
        RelaxedScan::Skipped
    } else {
        // 不交错喂块：放宽工作的墙钟时间也不能计入 L0 时限。按同一代次再读，不在内存留整份 IR。
        match scan_relaxed(
            reader,
            backend,
            request,
            document_id,
            head.generation,
            &extraction.mentions,
        ) {
            Ok(scan) => scan,
            Err(BlockScanError::Match(error)) => RelaxedScan::Failed(error),
            Err(BlockScanError::Interrupted) => return DocOutcome::Interrupted,
        }
    };
    DocOutcome::Matched {
        generation: Some(head.generation),
        extraction,
        relaxed,
    }
}

fn scan_relaxed(
    reader: &Reader<'_>,
    backend: &dyn MatchBackend,
    request: &ExtractRequest,
    document_id: &str,
    generation: u32,
    strict: &[CandidateMention],
) -> Result<RelaxedScan, BlockScanError> {
    let deadline = Instant::now() + RELAXED_TIMEOUT;
    let Some(mut doc) = backend.begin_relaxed(
        document_id,
        Budget {
            deadline: Some(deadline),
            max_mentions: RELAXED_LIMIT,
        },
    ) else {
        return Ok(RelaxedScan::Skipped);
    };
    feed_document_blocks(
        reader,
        request,
        document_id,
        generation,
        deadline,
        |block| doc.feed(block),
    )?;
    let result = doc.finish(strict).map_err(BlockScanError::Match);
    if interrupted(request) {
        return Err(BlockScanError::Interrupted);
    }
    let result = result?;
    if Instant::now() >= deadline {
        return Err(BlockScanError::Match(ExtractError::Timeout));
    }
    Ok(
        if result.truncated || result.candidates.len() > RELAXED_LIMIT as usize {
            RelaxedScan::Truncated
        } else if result.candidates.iter().all(relaxed::admissible) {
            RelaxedScan::Complete(result.candidates)
        } else {
            // 规则允许比库的原文字段更长的匹配（例如 64 KiB）；一个存不了也不要提交不完整的放宽组。
            RelaxedScan::Failed(ExtractError::Internal)
        },
    )
}

enum BlockScanError {
    Match(ExtractError),
    Interrupted,
}

/// 严格与放宽共用同一种分页和块输入，不让两条扫描路径的 IR 口径分叉。
fn feed_document_blocks(
    reader: &Reader<'_>,
    request: &ExtractRequest,
    document_id: &str,
    generation: u32,
    deadline: Instant,
    mut feed: impl FnMut(&BlockInput<'_>) -> Result<(), ExtractError>,
) -> Result<(), BlockScanError> {
    let mut after = None;
    loop {
        let page = reader
            .read(|view| parse::ir_blocks_after(view, document_id, generation, after, PAGE_BLOCKS))
            .map_err(|_| BlockScanError::Match(ExtractError::Internal))?;
        if page.is_empty() {
            return Ok(());
        }
        let mut bytes = 0_usize;
        for block in &page {
            if interrupted(request) {
                return Err(BlockScanError::Interrupted);
            }
            // 时限的兜底：引擎在“块 × 规则”之间检查；这里在块与块之间再查一次。
            if Instant::now() >= deadline {
                return Err(BlockScanError::Match(ExtractError::Timeout));
            }
            feed(&BlockInput {
                seq: block.seq,
                block_id: &block.block_id,
                parent_seq: block.parent_seq,
                kind: &block.kind,
                text: &block.text,
                locator: &block.locator,
                hidden: block.hidden,
                origin: block.origin,
                confidence: block.confidence,
            })
            .map_err(BlockScanError::Match)?;
            after = Some(block.seq);
            bytes = bytes.saturating_add(block.text.len());
            if bytes >= PAGE_BYTES {
                break;
            }
        }
        if page.len() < PAGE_BLOCKS as usize && bytes < PAGE_BYTES {
            return Ok(());
        }
    }
}

fn outcome_of(error: ExtractError) -> DocOutcome {
    match error {
        ExtractError::Timeout => DocOutcome::Timeout,
        ExtractError::Internal => DocOutcome::Internal,
    }
}

fn interrupted(request: &ExtractRequest) -> bool {
    request
        .interrupt
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::SeqCst))
}

fn empty_extraction() -> Extraction {
    Extraction {
        mentions: Vec::new(),
        tags: Vec::new(),
        stats: Default::default(),
        truncated: false,
    }
}

// ---------------------------------------------------------------------------------------------
// 测试：管线、存储、审计（用假后端；起真 worker 的端到端由 s8-a4 做）
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc::channel;
    use std::sync::{Arc, Mutex};

    use clairmap_contracts::audit::{AuditAction, Via};
    use clairmap_contracts::common::Span;
    use clairmap_contracts::extract_cmd::{ExtractTrigger, MentionFlag, MentionListParams};
    use clairmap_contracts::ir::{
        BlockKind, ExternalRefKind, Locator, ParserInfo, TextEncoding, TextOrigin,
    };
    use clairmap_contracts::ontology::{EntityType, MentionPart};
    use clairmap_contracts::rulepack::RelaxLevel;
    use clairmap_contracts::worker::{AttemptResult, DoneStats};
    use clairmap_rules::engine::RelaxedExtraction;
    use serde_json::Value;

    use super::*;
    use crate::infra::db::{OpSpec, Param, enum_text, meta_get, meta_set};
    use crate::infra::jobs::TreeBudget;
    use crate::infra::sandbox::validate::{
        AcceptedBlock, AcceptedExternalRef, AcceptedHead, block_id, locator_jcs,
    };
    use crate::infra::sandbox::{StagedBlocks, StagedIr};
    use crate::modules::audit::list_events;
    use crate::modules::extract::backend::fake::{self, FakeBackend, FakeReply};
    use crate::modules::extract::backend::{DocMatch, RelaxedDocMatch, RulesetComposition};
    use crate::modules::extract::{
        MENTION_MASK, document_extraction, mention_detail, mention_page, status,
    };
    use crate::modules::ingest::test_support::{TestProject, write_tx};

    const DOC_A: &str = "doc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const DOC_B: &str = "doc_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const DOC_C: &str = "doc_cccccccccccccccccccccccccccccccc";
    const DOC_NONE: &str = "doc_dddddddddddddddddddddddddddddddd";
    const PARSER_TAG: &str = "clairmap.text@1";
    /// 解析提交用的操作 ID（测试里用来把解析的尝试与抽取的尝试分开）。
    const PARSE_OP: &str = "op-parse-test";

    /// 文档内容的 SHA-256（块 ID 的输入之一；每份文档不同，块 ID 才不会跨文档相同）。
    fn sha_of(document_id: &str) -> String {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(document_id.as_bytes());
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn block_in(document_id: &str, index: u32, text: &str) -> AcceptedBlock {
        let locator = Locator {
            line_start: Some(index + 1),
            line_end: Some(index + 1),
            ..Locator::default()
        };
        AcceptedBlock {
            index,
            id: block_id(&sha_of(document_id), PARSER_TAG, &locator_jcs(&locator), 0),
            parent: None,
            kind: BlockKind::Paragraph,
            text: text.to_string(),
            locator,
            hidden: None,
            origin: TextOrigin::Native,
            confidence: None,
        }
    }

    fn block(index: u32, text: &str) -> AcceptedBlock {
        block_in(DOC_A, index, text)
    }

    fn blocks(document_id: &str, texts: &[&str]) -> Vec<AcceptedBlock> {
        texts
            .iter()
            .enumerate()
            .map(|(index, text)| block_in(document_id, index as u32, text))
            .collect()
    }

    /// 与解析的消费循环一样：同一个写事务里结束解析任务、把 IR 写进 `prs_*`（解析提交时排抽取任务）。
    fn commit_ir(
        session: &ProjectSession,
        document_id: &str,
        generation: u32,
        blocks: Vec<AcceptedBlock>,
        refs: Vec<AcceptedExternalRef>,
    ) {
        let mut ir = StagedIr {
            head: AcceptedHead {
                sha256: sha_of(document_id),
                size: 4096,
                detected: "text".to_string(),
                declared_extension: Some("txt".to_string()),
                extension_mismatch: false,
                encoding: Some(TextEncoding::Utf8),
                parser: ParserInfo {
                    id: "clairmap.text".to_string(),
                    version: "1".to_string(),
                },
            },
            quality: Vec::new(),
            stats: DoneStats {
                blocks: blocks.len() as u32,
                external_refs: refs.len() as u32,
                ..DoneStats::default()
            },
            blocks: StagedBlocks::Memory(blocks),
            children: Vec::new(),
            external_refs: refs,
        };
        write_tx(session, |tx| {
            crate::modules::ingest::test_support::seed_document(tx, document_id)?;
            jobs::enqueue_once(tx, JobKind::Parse, document_id, generation)?;
            let claimed =
                jobs::claim_next_excluding(tx, PARSE_OP, &[JobKind::Parse], &BTreeSet::new(), &[])?
                    .expect("刚入队的解析任务");
            let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
            jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
            parse::commit_staged(tx, &claimed, &outcome, &mut ir)
        });
    }

    fn request(scope: ExtractScope) -> ExtractRequest {
        ExtractRequest {
            trigger: ExtractTrigger::Manual,
            scope,
            threads: 1,
            doc_timeout: Duration::from_secs(60),
            max_mentions: 200_000,
            interrupt: None,
            yara_max_mb: 16,
            sandbox: None,
        }
    }

    fn run(
        session: &ProjectSession,
        backend: &dyn MatchBackend,
        request: &ExtractRequest,
    ) -> ExtractSummary {
        run_extract_with(session, request, backend, None).expect("抽取")
    }

    /// 每块整段文本作为一条 IP 提及的脚本。
    fn whole_block(
        rule: &'static str,
        confidence: f32,
    ) -> impl Fn(&str, &BlockInput<'_>) -> FakeReply + Send + Sync + 'static {
        move |_, block| FakeReply {
            mentions: vec![fake::mention(
                block.block_id,
                Span {
                    start: 0,
                    end: block.text.len() as u32,
                },
                Vec::new(),
                EntityType::Ip,
                block.text,
                Some(block.text),
                rule,
                confidence,
            )],
            ..FakeReply::default()
        }
    }

    /// 一行提及（测试读回核对；带值，不派生 `Debug`）。
    #[derive(Clone, PartialEq)]
    struct Row {
        id: String,
        block_id: String,
        span_start: i64,
        span_end: i64,
        parts: Option<String>,
        entity_type: String,
        raw: String,
        normalized: Option<String>,
        extractor_id: String,
        extractor_version: String,
        rule: Option<String>,
        pack_version: Option<String>,
        confidence: f64,
        attributes: String,
        example: i64,
        partial: i64,
        unbound: i64,
        parent_id: Option<String>,
        created_hlc: i64,
        updated_hlc: Option<i64>,
        deleted: i64,
    }

    const ROW_COLUMNS: &str = "mention_id, block_id, span_start, span_end, parts, entity_type, raw, \
         normalized, extractor_id, extractor_version, rule, pack_version, confidence, attributes, \
         example, partial, unbound, parent_id, created_hlc, updated_hlc, deleted";

    fn rows(session: &ProjectSession, document_id: &str) -> Vec<Row> {
        session
            .db
            .read(|view| {
                view.query_all(
                    &format!(
                        "SELECT {ROW_COLUMNS} FROM ext_mention WHERE document_id = ?1 \
                         ORDER BY block_id, span_start, mention_id"
                    ),
                    &[Param::from(document_id)],
                    |row| {
                        Ok(Row {
                            id: row.get_text(0)?,
                            block_id: row.get_text(1)?,
                            span_start: row.get_i64(2)?,
                            span_end: row.get_i64(3)?,
                            parts: row.get_opt_text(4)?,
                            entity_type: row.get_text(5)?,
                            raw: row.get_text(6)?,
                            normalized: row.get_opt_text(7)?,
                            extractor_id: row.get_text(8)?,
                            extractor_version: row.get_text(9)?,
                            rule: row.get_opt_text(10)?,
                            pack_version: row.get_opt_text(11)?,
                            confidence: row.get_f64(12)?,
                            attributes: row.get_text(13)?,
                            example: row.get_i64(14)?,
                            partial: row.get_i64(15)?,
                            unbound: row.get_i64(16)?,
                            parent_id: row.get_opt_text(17)?,
                            created_hlc: row.get_i64(18)?,
                            updated_hlc: row.get_opt_i64(19)?,
                            deleted: row.get_i64(20)?,
                        })
                    },
                )
            })
            .expect("读提及")
    }

    /// 抽取任务：（文档 ID，状态，尝试次数，`error_class`），按文档与代次。
    fn extract_tasks(session: &ProjectSession) -> Vec<(String, String, i64, Option<String>)> {
        session
            .db
            .read(|view| jobs::tasks_for_tests(view, JobKind::Extract))
            .expect("抽取任务")
            .into_iter()
            .map(|(subject, state, attempts, class, _)| (subject, state, attempts, class))
            .collect()
    }

    /// 某份文档抽取的尝试记录：（结果，原因），不含解析的尝试。
    fn extract_attempts(
        session: &ProjectSession,
        document_id: &str,
    ) -> Vec<(String, Option<String>)> {
        session
            .db
            .read(|view| jobs::attempts_for_tests(view, document_id))
            .expect("尝试记录")
            .into_iter()
            .filter(|(_, _, _, op)| op != PARSE_OP)
            .map(|(_, result, reason, _)| (result.unwrap_or_default(), reason))
            .collect()
    }

    /// `ext_doc_state`：（文档 ID，解析代次，抽取代次，规则集指纹，提及数，截断）。
    fn states(session: &ProjectSession) -> Vec<(String, i64, i64, String, i64, i64)> {
        session
            .db
            .read(|view| {
                view.query_all(
                    "SELECT document_id, parse_generation, extract_generation, ruleset_fp, \
                         mentions, truncated FROM ext_doc_state ORDER BY document_id",
                    &[],
                    |row| {
                        Ok((
                            row.get_text(0)?,
                            row.get_i64(1)?,
                            row.get_i64(2)?,
                            row.get_text(3)?,
                            row.get_i64(4)?,
                            row.get_i64(5)?,
                        ))
                    },
                )
            })
            .expect("读抽取状态")
    }

    /// 项目链上 `extract` 事件的（结果，detail）。
    fn extract_events(session: &ProjectSession) -> Vec<(String, Value)> {
        list_events(&session.db)
            .expect("事件")
            .into_iter()
            .filter(|event| event.action == "extract")
            .map(|event| (event.outcome, event.detail.unwrap_or(Value::Null)))
            .collect()
    }

    /// 在项目库的读快照里执行 `f`（读连接的锁不可重入：`f` 里不能再开 `Db::read`）。
    fn with_view<R>(session: &ProjectSession, f: impl FnOnce(&Query<'_>) -> R) -> R {
        session
            .db
            .read(|view| Ok::<_, SqlError>(f(view)))
            .expect("读")
    }

    fn task(
        document_id: &str,
        state: &str,
        attempts: i64,
        class: Option<&str>,
    ) -> (String, String, i64, Option<String>) {
        (
            document_id.to_string(),
            state.to_string(),
            attempts,
            class.map(str::to_string),
        )
    }

    fn pending_levels(view: &Query<'_>, document_id: &str) -> Result<Vec<i64>, SqlError> {
        view.query_all(
            "SELECT level FROM ext_relaxed_candidate WHERE document_id = ?1 \
             AND deleted = 0 AND judgement = 'pending' ORDER BY level",
            &[document_id.into()],
            |row| row.get_i64(0),
        )
    }

    #[test]
    fn ext_012_grf_001_stale_repairs_legacy_rule_revision_with_the_same_fingerprint() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(
            session,
            DOC_A,
            0,
            blocks(DOC_A, &["192.0.2.42"]),
            Vec::new(),
        );
        let scan = |scope| {
            run_extract(session, &project.runtime.global, &request(scope), None).expect("抽取")
        };
        let original = scan(ExtractScope::Queued);
        assert_eq!(original.done, 1);
        write_tx(session, |tx| {
            // 模拟旧版只更新生产者修订的提交。
            let mut stamps = super::super::commit::revisions(&tx.query_view(), DOC_A)?;
            stamps.get_mut(&FactProducer::Rules).unwrap().revision = tx.hlc_packed();
            super::super::commit::store_revisions(tx, DOC_A, &stamps)
        });
        assert!(
            !session
                .db
                .read(|view| super::super::graph_input(view, DOC_A, 0))
                .unwrap()
                .latest_done
        );
        let repaired = scan(ExtractScope::Stale);
        assert_eq!((repaired.done, repaired.ruleset), (1, original.ruleset));
        assert!(
            session
                .db
                .read(|view| super::super::graph_input(view, DOC_A, 0))
                .unwrap()
                .latest_done
        );
        assert_eq!(scan(ExtractScope::Stale).documents, 0);
    }

    #[test]
    fn llm_006_relaxed_levels_replace_pending_without_changing_strict_hits() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(
            session,
            DOC_A,
            0,
            blocks(
                DOC_A,
                &[
                    "192.0.2.1",
                    "交接笔记：口令 → Invented!",
                    "fIq7Vt-A2dC9_zUmGx3WbN6pP4sK0rYe",
                ],
            ),
            Vec::new(),
        );
        let options = |relax_level| RulesetOptions {
            relax_level,
            ..Default::default()
        };
        let fingerprint = |level| {
            assemble(session, &project.runtime.global, options(level))
                .expect("装配")
                .0
                .ruleset
                .fingerprint()
        };
        let l0 = run_extract(
            session,
            &project.runtime.global,
            &request(ExtractScope::Queued),
            None,
        )
        .expect("严格抽取");
        let strict = rows(session, DOC_A);
        assert!(strict.iter().any(|row| row.entity_type == "ip"));
        assert_eq!(l0.ruleset, hex_lower(&fingerprint(RelaxLevel::L0)));
        for (level, expected) in [
            (RelaxLevel::L1, &[1][..]),
            (RelaxLevel::L2, &[1, 2][..]),
            (RelaxLevel::L0, &[][..]),
        ] {
            let hook = |tx: &mut Tx<'_>, event: super::super::FactCommit<'_>| {
                let doc = event.document;
                let view = tx.query_view();
                let state = store::state_of(&view, doc)?.expect("先写抽取状态");
                let task = jobs::latest_task_of(&view, JobKind::Extract, doc)?.expect("同一任务");
                assert_eq!(
                    (doc, event.generation, event.rule_task),
                    (DOC_A, 0, Some(state.task_id.as_str()))
                );
                assert_eq!(task.state, TaskState::Done);
                assert_eq!(task.task_id, state.task_id);
                assert_eq!(pending_levels(&view, doc)?, expected, "先写待判断候选");
                Ok(())
            };
            let candidate_run = run_extract_configured(
                session,
                &project.runtime.global,
                &request(ExtractScope::Stale),
                None,
                Some(&hook),
                options(level),
            )
            .expect("按级别重跑");
            assert_eq!(
                (
                    candidate_run.documents,
                    candidate_run.done,
                    candidate_run.failed,
                    candidate_run.truncated
                ),
                (1, 1, 0, 0)
            );
            assert_eq!(candidate_run.ruleset, hex_lower(&fingerprint(level)));
            assert!(
                rows(session, DOC_A) == strict,
                "放宽不进入严格结果，也不改写已存在的提及"
            );
            assert_eq!(
                session
                    .db
                    .read(|view| pending_levels(view, DOC_A))
                    .expect("读候选"),
                expected
            );
        }
    }

    struct RelaxedFaultBackend {
        strict: FakeBackend,
        scan: Option<ExtractError>,
    }

    impl MatchBackend for RelaxedFaultBackend {
        fn fingerprint(&self) -> [u8; 32] {
            self.strict.fingerprint()
        }
        fn composition(&self) -> &RulesetComposition {
            self.strict.composition()
        }
        fn begin(
            &self,
            doc: &str,
            parser_id: Option<&str>,
            budget: Budget,
        ) -> Box<dyn DocMatch + '_> {
            self.strict.begin(doc, parser_id, budget)
        }
        fn begin_relaxed(&self, _: &str, budget: Budget) -> Option<Box<dyn RelaxedDocMatch + '_>> {
            assert_eq!(budget.max_mentions, RELAXED_LIMIT);
            assert!(
                budget
                    .deadline
                    .is_some_and(|deadline| deadline > Instant::now())
            );
            Some(Box::new(RelaxedFault {
                error: self.scan,
                prefix: None,
            }))
        }
    }

    struct RelaxedFault {
        error: Option<ExtractError>,
        prefix: Option<RelaxedCandidate>,
    }

    impl RelaxedDocMatch for RelaxedFault {
        fn feed(&mut self, block: &BlockInput<'_>) -> Result<(), ExtractError> {
            if block.seq == 1 {
                let span = Span {
                    start: 0,
                    end: block.text.len() as u32,
                };
                self.prefix = Some(RelaxedCandidate {
                    mention: fake::mention(
                        block.block_id,
                        span,
                        Vec::new(),
                        EntityType::Credential,
                        block.text,
                        None,
                        "test.fake/relaxed",
                        0.4,
                    ),
                    level: RelaxLevel::L1,
                });
            }
            Ok(())
        }

        fn finish(
            self: Box<Self>,
            strict: &[CandidateMention],
        ) -> Result<RelaxedExtraction, ExtractError> {
            assert_eq!(strict.len(), 1, "放宽结尾看到完整的 L0 提及");
            let prefix = self.prefix.expect("放宽读到与 L0 相同的 IR");
            if let Some(error) = self.error {
                return Err(error);
            }
            Ok(RelaxedExtraction {
                candidates: vec![prefix],
                truncated: true,
            })
        }
    }

    #[test]
    fn llm_006_relaxed_failure_and_truncation_clear_the_group_but_commit_l0() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(
            session,
            DOC_A,
            0,
            blocks(DOC_A, &["192.0.2.1", "口令 → Invented!"]),
            Vec::new(),
        );
        // 旧版判断还提不提示；提示的话，是不是现在重判不了。
        let legacy = || {
            with_view(session, |view| {
                let text = meta_get(view, &format!("ext_hit_judgement_cache_v1:{DOC_A}"))
                    .expect("读判断缓存")?;
                Some(if text.contains(r#""hold":"blocked""#) {
                    "blocked"
                } else if text.contains(r#""hold":"unused""#) {
                    "unused"
                } else {
                    "open"
                })
            })
        };
        let mut before = None;
        for (scan, key) in [
            (None, "relaxed_truncated"),
            (Some(ExtractError::Timeout), "relaxed_timeout"),
            (Some(ExtractError::Internal), "relaxed_failed"),
        ] {
            let req = ExtractRequest {
                max_mentions: 2,
                ..request(ExtractScope::Document(DOC_A.into()))
            };
            let seeded = run_extract_configured(
                session,
                &project.runtime.global,
                &req,
                None,
                None,
                RulesetOptions {
                    relax_level: RelaxLevel::L1,
                    ..Default::default()
                },
            )
            .expect("先提交完整的放宽扫描");
            assert_eq!((seeded.done, seeded.truncated), (1, 0));
            assert_eq!(
                with_view(session, |view| pending_levels(view, DOC_A).expect("待判断")),
                [1]
            );
            // 和当前命中都对不上的旧版判断：完整扫描之后不再提示，没做完的扫描说不准，照旧提示。
            assert_eq!(legacy(), before, "完整扫描之后不提示用不上的旧条目");
            before = Some("unused");
            session
                .db
                .write(OpSpec::new(AuditAction::Extract, session.via), |tx| {
                    meta_set(
                        tx,
                        &format!("ext_hit_judgement_cache_v1:{DOC_A}"),
                        r#"{"unused:m":{"task":"t","verdict":"true","stamp":1}}"#,
                    )
                })
                .expect("放一条旧条目");
            let backend = RelaxedFaultBackend {
                strict: FakeBackend::new(1, |id, block| {
                    if block.seq == 0 {
                        whole_block("test.fake/ip", 0.5)(id, block)
                    } else {
                        FakeReply::default()
                    }
                }),
                scan,
            };
            let summary = run(session, &backend, &req);
            assert_eq!(
                (
                    summary.done,
                    summary.failed,
                    summary.timeout,
                    summary.truncated
                ),
                (1, 0, 0, 0)
            );
            assert_eq!(
                rows(session, DOC_A)
                    .iter()
                    .filter(|row| row.deleted == 0)
                    .count(),
                1
            );
            assert!(
                with_view(session, |view| pending_levels(view, DOC_A)
                    .expect("候选已清空"))
                .is_empty()
            );
            assert_eq!(
                legacy(),
                Some("blocked"),
                "放宽候选没写全，说明现在重判不了"
            );
            let events = extract_events(session);
            assert_eq!(events.last().expect("抽取结束").1[key], 1);
        }
    }

    /// 解析提交排的抽取任务被抽取运行取完：每份文档的当前 IR 各抽一遍，提及、标签与状态落库（EXT-001、ERS-002）。
    // REQ: EXT-001
    #[test]
    fn ext_001_extract_tasks_drain_queue_after_parse() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(
            session,
            DOC_A,
            0,
            blocks(DOC_A, &["192.0.2.1", "192.0.2.2"]),
            vec![AcceptedExternalRef {
                kind: ExternalRefKind::Hyperlink,
                target: "http://example.invalid/".to_string(),
                block: Some(0),
            }],
        );
        commit_ir(
            session,
            DOC_B,
            0,
            blocks(DOC_B, &["198.51.100.1"]),
            Vec::new(),
        );
        assert_eq!(
            extract_tasks(session),
            [
                task(DOC_A, "queued", 0, None),
                task(DOC_B, "queued", 0, None)
            ],
            "解析提交时排了抽取任务"
        );

        let mut req = request(ExtractScope::Queued);
        req.threads = 2;
        let backend = FakeBackend::new(1, whole_block("test.fake/ip", 0.5));
        let summary = run(session, &backend, &req);
        assert_eq!(
            (
                summary.documents,
                summary.done,
                summary.failed,
                summary.timeout
            ),
            (2, 2, 0, 0)
        );
        assert_eq!(
            (
                summary.mentions_new,
                summary.mentions_updated,
                summary.mentions_retired,
                summary.suppressed
            ),
            (3, 0, 0, 0)
        );
        assert_eq!(summary.ruleset, "01".repeat(32));
        assert_eq!(summary.canon_v, CANON_VERSION);
        assert!(!summary.interrupted && summary.remaining == 0 && summary.unavailable.is_none());
        assert!(summary.classify.is_none(), "分类骨架什么也不做");
        assert_eq!(backend.fed.load(Ordering::Relaxed), 3, "每块喂一次");
        assert_eq!(
            backend.refs.load(Ordering::Relaxed),
            1,
            "外部引用也喂给后端"
        );
        assert_eq!(
            extract_tasks(session),
            [task(DOC_A, "done", 1, None), task(DOC_B, "done", 1, None)]
        );

        let a = rows(session, DOC_A);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].raw, "192.0.2.1");
        assert_eq!(a[1].raw, "192.0.2.2");
        for row in &a {
            assert_eq!(row.entity_type, "ip");
            assert_eq!(row.normalized.as_deref(), Some(row.raw.as_str()));
            assert_eq!(row.extractor_id, "clairmap.rules");
            assert_eq!(row.extractor_version, "1");
            assert_eq!(row.rule.as_deref(), Some("test.fake/ip"));
            assert_eq!(row.pack_version.as_deref(), Some("1.0.0"));
            assert!((row.confidence - 0.5).abs() < 1e-6);
            assert_eq!((row.deleted, row.updated_hlc), (0, None));
            assert!(row.id.starts_with("men_") && row.id.len() == 36);
        }
        assert_eq!(rows(session, DOC_B).len(), 1);
        assert_eq!(
            states(session),
            [
                (DOC_A.to_string(), 0, 0, "01".repeat(32), 2, 0),
                (DOC_B.to_string(), 0, 0, "01".repeat(32), 1, 0),
            ]
        );
    }

    /// 同一提及第二次抽取时规则与置信度变了：身份列（块 ID、区间、附加区间、抽取器、类型）与 `raw` 不变，
    /// 可变列更新、`updated_hlc` 变了；可变列没变时不写（ERS-002、D94 第 3 点）。
    // REQ: ERS-002
    #[test]
    fn ers_002_mention_identity_columns_never_change() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(session, DOC_A, 0, blocks(DOC_A, &["192.0.2.1"]), Vec::new());
        let first = run(
            session,
            &FakeBackend::new(1, whole_block("test.fake/ip-a", 0.5)),
            &request(ExtractScope::Queued),
        );
        assert_eq!((first.mentions_new, first.mentions_updated), (1, 0));
        let before = rows(session, DOC_A).remove(0);
        assert!(before.updated_hlc.is_none(), "插入时不写 updated_hlc");

        let second = run(
            session,
            &FakeBackend::new(1, whole_block("test.fake/ip-b", 0.9)),
            &request(ExtractScope::Document(DOC_A.to_string())),
        );
        assert_eq!(
            (
                second.mentions_new,
                second.mentions_updated,
                second.mentions_retired
            ),
            (0, 1, 0)
        );
        let after = rows(session, DOC_A).remove(0);
        assert_eq!(after.id, before.id, "同一区间同一类型：同一个提及 ID");
        assert_eq!(after.block_id, before.block_id);
        assert_eq!(
            (after.span_start, after.span_end),
            (before.span_start, before.span_end)
        );
        assert_eq!(after.parts, before.parts);
        assert_eq!(after.entity_type, before.entity_type);
        assert_eq!(after.extractor_id, before.extractor_id);
        assert_eq!(after.extractor_version, before.extractor_version);
        assert_eq!(after.raw, before.raw);
        assert_eq!(after.created_hlc, before.created_hlc);
        assert_eq!(after.deleted, 0);
        assert_eq!(after.rule.as_deref(), Some("test.fake/ip-b"));
        assert!((after.confidence - 0.9).abs() < 1e-6);
        assert!(
            after
                .updated_hlc
                .is_some_and(|hlc| hlc > before.created_hlc),
            "更新时写 updated_hlc"
        );

        // 第三次规则与置信度都没变：不更新，`updated_hlc` 不动。
        let third = run(
            session,
            &FakeBackend::new(1, whole_block("test.fake/ip-b", 0.9)),
            &request(ExtractScope::Document(DOC_A.to_string())),
        );
        assert_eq!((third.mentions_new, third.mentions_updated), (0, 0));
        assert_eq!(rows(session, DOC_A)[0].updated_hlc, after.updated_hlc);
    }

    /// 重抽取后不再出现的提及打墓碑（不物理删除），之后又出现则复活（ERS-002、D94 第 3 点）。
    // REQ: ERS-002
    #[test]
    fn ers_002_reextract_tombstones_vanished_and_revives_returning() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(
            session,
            DOC_A,
            0,
            blocks(DOC_A, &["192.0.2.1 192.0.2.2"]),
            Vec::new(),
        );
        // 块文本 19 字节：两段各 9 字节，中间隔一个空格。
        let script = move |keep: &'static str| {
            move |_: &str, block: &BlockInput<'_>| {
                let span = |start: u32| Span {
                    start,
                    end: start + 9,
                };
                let mut mentions = Vec::new();
                if keep != "second" {
                    mentions.push(fake::mention(
                        block.block_id,
                        span(0),
                        Vec::new(),
                        EntityType::Ip,
                        "192.0.2.1",
                        Some("192.0.2.1"),
                        "test.fake/ip",
                        0.5,
                    ));
                }
                if keep != "first" {
                    mentions.push(fake::mention(
                        block.block_id,
                        span(10),
                        Vec::new(),
                        EntityType::Ip,
                        "192.0.2.2",
                        Some("192.0.2.2"),
                        "test.fake/ip",
                        0.5,
                    ));
                }
                FakeReply {
                    mentions,
                    ..FakeReply::default()
                }
            }
        };
        let doc = || ExtractScope::Document(DOC_A.to_string());
        let first = run(
            session,
            &FakeBackend::new(1, script("both")),
            &request(doc()),
        );
        assert_eq!((first.mentions_new, first.mentions_retired), (2, 0));

        let second = run(
            session,
            &FakeBackend::new(1, script("first")),
            &request(doc()),
        );
        assert_eq!(
            (
                second.mentions_new,
                second.mentions_updated,
                second.mentions_retired
            ),
            (0, 0, 1)
        );
        let both = rows(session, DOC_A);
        assert_eq!(both.len(), 2, "墓碑不物理删除");
        assert_eq!((both[0].raw.as_str(), both[0].deleted), ("192.0.2.1", 0));
        assert_eq!((both[1].raw.as_str(), both[1].deleted), ("192.0.2.2", 1));
        assert!(both[1].updated_hlc.is_some(), "打墓碑写 updated_hlc");
        assert_eq!(states(session)[0].4, 1, "状态行记生效的提及数");

        // 默认列表不含墓碑；`include_retired` 才列出来。
        let listed = |retired: bool| {
            with_view(session, |view| {
                mention_page(
                    view,
                    &MentionListParams {
                        doc: Some(DOC_A.to_string()),
                        include_retired: retired,
                        ..MentionListParams::default()
                    },
                    false,
                )
            })
            .expect("提及列表")
        };
        let live = listed(false);
        assert_eq!(live.items.len(), 1);
        assert_eq!(live.items[0].raw, "192.0.2.1");
        assert!(!live.items[0].retired);
        let all = listed(true);
        assert_eq!(all.items.len(), 2);
        assert!(
            all.items
                .iter()
                .any(|row| row.retired && row.raw == "192.0.2.2")
        );

        let third = run(
            session,
            &FakeBackend::new(1, script("both")),
            &request(doc()),
        );
        assert_eq!(
            (
                third.mentions_new,
                third.mentions_updated,
                third.mentions_retired
            ),
            (0, 1, 0),
            "复活计入更新"
        );
        let revived = rows(session, DOC_A);
        assert_eq!(
            (revived[1].raw.as_str(), revived[1].deleted),
            ("192.0.2.2", 0)
        );
        assert_eq!(states(session)[0].4, 2);
    }

    /// 两个项目库、同一份内容、同一个后端：提及 ID 集合相同（ERS-003）。
    ///
    /// 提及 ID 是纯函数（块 ID、区间、附加区间、抽取器与类型），不含项目 ID 密钥，也不含值；所以共享项目 ID 密钥的
    /// 两端各自抽取得到同一组 ID——这里用两个不同的项目（各自的 ID 密钥）验证，结果相同。实体 ID（带密钥）在
    /// `infra::ids` 的黄金样例里钉死。
    // REQ: ERS-003
    #[test]
    fn ers_003_two_projects_sharing_key_get_same_mention_ids() {
        let project = TestProject::new();
        let other = project.session_of(&project.create_project("乙丙丁科技有限公司", "乙丙丁"));
        for session in [&project.session, &other] {
            commit_ir(
                session,
                DOC_A,
                0,
                blocks(DOC_A, &["192.0.2.1", "账号 admin 密码", "198.51.100.7"]),
                Vec::new(),
            );
        }
        let backend = FakeBackend::new(7, whole_block("test.fake/ip", 0.5));
        let ids = |session: &ProjectSession| -> BTreeSet<String> {
            run(session, &backend, &request(ExtractScope::Queued));
            rows(session, DOC_A).into_iter().map(|row| row.id).collect()
        };
        let (first, second) = (ids(&project.session), ids(&other));
        assert_eq!(first.len(), 3);
        assert_eq!(first, second, "两个项目得到同一组提及 ID");
    }

    /// 第一次提交时在同一事务里写 `sys_meta` 的 `canon_v` 与 `ontology_revision`（ERS-010、D94 第 6 点），
    /// 并把规则集组成登记进 `ext_ruleset`（第二次用到同一指纹时不重复写；换了指纹就多一行）。
    // REQ: ERS-010
    #[test]
    fn ers_010_project_meta_records_canon_v_and_ontology_revision() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(session, DOC_A, 0, blocks(DOC_A, &["192.0.2.1"]), Vec::new());
        let meta = |key: &str| {
            session
                .db
                .read(|view| meta_get(view, key))
                .expect("读库元信息")
        };
        assert_eq!((meta("canon_v"), meta("ontology_revision")), (None, None));

        let first = run(
            session,
            &FakeBackend::new(1, whole_block("test.fake/ip", 0.5)),
            &request(ExtractScope::Queued),
        );
        assert_eq!(
            (meta("canon_v"), meta("ontology_revision")),
            (
                Some(CANON_VERSION.to_string()),
                Some(ONTOLOGY_REVISION.to_string())
            )
        );
        let rulesets =
            |session: &ProjectSession| -> Vec<(String, String, i64, i64, String, String)> {
                session
                    .db
                    .read(|view| {
                        view.query_all(
                            "SELECT ruleset_fp, engine_version, canon_v, ontology_revision, packs, \
                         dictionaries FROM ext_ruleset ORDER BY ruleset_fp",
                            &[],
                            |row| {
                                Ok((
                                    row.get_text(0)?,
                                    row.get_text(1)?,
                                    row.get_i64(2)?,
                                    row.get_i64(3)?,
                                    row.get_text(4)?,
                                    row.get_text(5)?,
                                ))
                            },
                        )
                    })
                    .expect("读规则集")
            };
        let registered = rulesets(session);
        assert_eq!(registered.len(), 1);
        assert_eq!(registered[0].0, first.ruleset);
        assert_eq!(registered[0].1, "1");
        assert_eq!((registered[0].2, registered[0].3), (1, 1));
        let packs: Value = serde_json::from_str(&registered[0].4).expect("packs 是 JSON");
        assert_eq!(packs[0]["id"], "test.fake");
        assert_eq!(packs[0]["signed"], false);
        assert_eq!(registered[0].5, "[]");

        // 同一指纹再跑一次：不重复登记。换了指纹：多一行。
        run(
            session,
            &FakeBackend::new(1, whole_block("test.fake/ip", 0.5)),
            &request(ExtractScope::Document(DOC_A.to_string())),
        );
        assert_eq!(rulesets(session).len(), 1);
        let second = run(
            session,
            &FakeBackend::new(2, whole_block("test.fake/ip", 0.5)),
            &request(ExtractScope::Document(DOC_A.to_string())),
        );
        let registered = rulesets(session);
        assert_eq!(registered.len(), 2);
        assert_eq!(registered[1].0, second.ruleset);
        assert_eq!(
            states(session)[0].3,
            second.ruleset,
            "文档状态记最后一次的指纹"
        );
    }

    /// 库里的 `canon_v` 或 `ontology_revision` 比程序的大：抽取拒绝运行，不登记长操作、不写任何东西；其余功能照常
    /// （`extract status` 照常返回并报出库里的值；ERS-010、D94 第 6 点）。
    // REQ: ERS-010
    #[test]
    fn ers_010_newer_meta_blocks_extract_only() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(session, DOC_A, 0, blocks(DOC_A, &["192.0.2.1"]), Vec::new());
        write_tx(session, |tx| {
            meta_set(tx, "canon_v", "2")?;
            meta_set(tx, "ontology_revision", "1")
        });

        let error = run_extract_with(
            session,
            &request(ExtractScope::Queued),
            &FakeBackend::new(1, whole_block("test.fake/ip", 0.5)),
            None,
        )
        .expect_err("拒绝运行");
        assert!(matches!(error, ExtractRunError::MetaNewer), "{error:?}");
        assert!(extract_events(session).is_empty(), "没有登记长操作");
        assert_eq!(extract_tasks(session), [task(DOC_A, "queued", 0, None)]);
        assert!(rows(session, DOC_A).is_empty() && states(session).is_empty());

        // 只读接口照常：报出库里的版本，规则集指纹等不受影响。
        let status = match session
            .db
            .read(|view| Ok(project.runtime.global.read(|global| status(view, global))))
        {
            Ok(Ok(status)) => status,
            other => panic!("状态读不出来：{other:?}"),
        };
        assert_eq!(status.db_canon_v, Some(2));
        assert_eq!(status.db_ontology_revision, Some(1));
        assert_eq!(status.canon_v, CANON_VERSION);
        assert_eq!(status.documents_extracted, 0);

        // 本体修订号比程序的大同样拒绝；不大于时照常。
        write_tx(session, |tx| {
            meta_set(tx, "canon_v", "1")?;
            meta_set(tx, "ontology_revision", "9")
        });
        assert!(matches!(
            run_extract_with(
                session,
                &request(ExtractScope::Queued),
                &FakeBackend::new(1, whole_block("test.fake/ip", 0.5)),
                None,
            ),
            Err(ExtractRunError::MetaNewer)
        ));
        write_tx(session, |tx| meta_set(tx, "ontology_revision", "1"));
        let summary = run(
            session,
            &FakeBackend::new(1, whole_block("test.fake/ip", 0.5)),
            &request(ExtractScope::Queued),
        );
        assert_eq!(summary.done, 1);
    }

    #[test]
    fn ext_012_xref_commit_matches_ledger_and_prose_without_storing_description_text() {
        use clairmap_contracts::ontology::{AttributePair, MentionPart};
        let project = TestProject::new();
        let session = &project.session;
        let mut ledger = blocks(
            DOC_A,
            &[
                "",
                "账号",
                "所在系统",
                "账号类型",
                "用途",
                "report_user",
                "ＳｔｏｒｅＤＢ",
                "数据库应用账号",
                "每日　核对",
            ],
        );
        ledger[0].kind = BlockKind::Table {
            rows: 2,
            columns: 4,
        };
        for (index, cell) in ledger.iter_mut().skip(1).enumerate() {
            cell.parent = Some(0);
            cell.kind = BlockKind::TableCell {
                row: (index / 4) as u32,
                column: (index % 4) as u32,
                row_span: 1,
                col_span: 1,
            };
        }
        let purpose_block = ledger[8].id.clone();
        commit_ir(session, DOC_A, 0, ledger, Vec::new());
        commit_ir(
            session,
            DOC_B,
            0,
            blocks(
                DOC_B,
                &["storedb 上给“每日 核对”用的数据库应用账号口令改成了 Demo#30"],
            ),
            Vec::new(),
        );
        run_extract(
            session,
            &project.runtime.global,
            &request(ExtractScope::Queued),
            None,
        )
        .expect("抽取账号与口令的描述");
        let account = rows(session, DOC_A)
            .into_iter()
            .find(|row| row.entity_type == "account")
            .expect("账号提及");
        let secret = rows(session, DOC_B)
            .into_iter()
            .find(|row| row.entity_type == "credential")
            .expect("口令提及");
        let attrs = |value: &str| serde_json::from_str::<Vec<AttributePair>>(value).expect("属性");
        let a = attrs(&account.attributes);
        let b = attrs(&secret.attributes);
        for name in ["_xref_target", "_xref_class", "_xref_purpose"] {
            let key = |attrs: &[AttributePair]| {
                attrs
                    .iter()
                    .find(|attr| attr.name == name)
                    .expect("账号描述字段")
                    .value
                    .clone()
            };
            assert!(key(&a) == key(&b));
        }
        assert!(
            a.iter()
                .any(|attr| attr.name == "account_kind" && attr.value == "database")
        );
        let purpose = a
            .iter()
            .find(|attr| attr.name == "_xref_purpose_span")
            .expect("用途定位");
        let part: MentionPart = serde_json::from_str(&purpose.value).expect("区间");
        assert!(part.block_id == purpose_block && part.span.start == 0);
        assert!(
            !account.attributes.contains("ＳｔｏｒｅＤＢ")
                && !secret.attributes.contains("storedb")
        );
        assert!(!account.attributes.contains("每日") && !secret.attributes.contains("每日"));
        let detail = with_view(session, |view| mention_detail(view, &account.id, false))
            .expect("读取账号")
            .expect("账号详情");
        assert!(
            detail
                .mention
                .attributes
                .iter()
                .all(|attr| !attr.name.starts_with("_xref_"))
        );
    }

    #[test]
    fn ext_007_wireguard_private_key_gets_project_scoped_canonical_value() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let fixture = STANDARD.encode([0x42; 32]);
        let assignment = format!("PrivateKey = {fixture}");
        let mut values = Vec::new();
        for _ in 0..2 {
            let project = TestProject::new();
            let session = &project.session;
            commit_ir(session, DOC_A, 0, blocks(DOC_A, &[&assignment]), Vec::new());
            let mut structured = block_in(DOC_B, 0, &fixture);
            structured.kind = BlockKind::KeyValue {
                key: "wireguard.Interface.PrivateKey".into(),
            };
            commit_ir(session, DOC_B, 0, vec![structured], Vec::new());
            run_extract(
                session,
                &project.runtime.global,
                &request(ExtractScope::Queued),
                None,
            )
            .expect("抽取虚构的 WireGuard 私钥");
            let row = |doc| {
                rows(session, doc)
                    .into_iter()
                    .find(|r| r.entity_type == "private_key")
                    .expect("私钥提及")
            };
            let first = row(DOC_A);
            assert!(first.normalized == row(DOC_B).normalized);
            assert!(!first.attributes.contains("canon_pending"));
            let normalized = first.normalized.expect("密钥具有规范值");
            assert!(
                normalized.starts_with("wireguard:hmac-sha256:") && !normalized.contains(&fixture)
            );
            values.push(normalized);
        }
        assert!(values[0] != values[1]);
    }

    /// 嵌套提及的 `parent_id` 与复合提及的附加区间（`parts`）落库并读得回来；证据每个区间一条，子提及列在父提及下
    /// （EXT-012、D94 第 5 点、D98 第 4 点）。
    // REQ: EXT-012
    #[test]
    fn ext_012_nested_parent_and_parts_persisted() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(
            session,
            DOC_A,
            0,
            blocks(
                DOC_A,
                &[
                    "jdbc:mysql://192.0.2.1:3306/db",
                    "user=admin password=TopSecret",
                ],
            ),
            Vec::new(),
        );
        // 父提及的 ID 取决于第一块的块 ID：脚本按块序号取第一块的块 ID 构造子提及的 `parent`。
        let first_block_id = block(0, "jdbc:mysql://192.0.2.1:3306/db").id;
        let parent_id = fake::mention_id(
            &first_block_id,
            Span { start: 0, end: 11 },
            &[MentionPart {
                block_id: first_block_id.clone(),
                span: Span { start: 13, end: 26 },
            }],
            EntityType::ConnectionString,
        );
        let backend = FakeBackend::new(1, move |_, block: &BlockInput<'_>| {
            if block.seq == 0 {
                // 连接串：主区间是协议头，附加区间是主机端口。
                FakeReply {
                    mentions: vec![fake::mention(
                        block.block_id,
                        Span { start: 0, end: 11 },
                        vec![MentionPart {
                            block_id: block.block_id.to_string(),
                            span: Span { start: 13, end: 26 },
                        }],
                        EntityType::ConnectionString,
                        "jdbc:mysql://192.0.2.1:3306/db",
                        Some("jdbc:mysql://192.0.2.1:3306/db"),
                        "test.fake/conn",
                        0.6,
                    )],
                    ..FakeReply::default()
                }
            } else {
                // 口令：嵌套在连接串之下（父提及在另一块里）。
                let mut child = fake::mention(
                    block.block_id,
                    Span { start: 12, end: 32 },
                    Vec::new(),
                    EntityType::Credential,
                    "password=TopSecret",
                    Some("password=TopSecret"),
                    "test.fake/password",
                    0.4,
                );
                child.parent = Some(parent_id.clone());
                FakeReply {
                    mentions: vec![child],
                    ..FakeReply::default()
                }
            }
        });
        let summary = run(session, &backend, &request(ExtractScope::Queued));
        assert_eq!((summary.done, summary.mentions_new), (1, 2));

        let all = rows(session, DOC_A);
        let parent = all
            .iter()
            .find(|row| row.entity_type == "connection_string")
            .expect("连接串");
        let child = all
            .iter()
            .find(|row| row.entity_type == "credential")
            .expect("口令");
        assert_eq!(child.parent_id.as_deref(), Some(parent.id.as_str()));
        let parts: Vec<MentionPart> =
            serde_json::from_str(parent.parts.as_deref().expect("附加区间")).expect("parts");
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].block_id, parent.block_id);
        assert_eq!((parts[0].span.start, parts[0].span.end), (13, 26));

        let detail = with_view(session, |view| mention_detail(view, &parent.id, false))
            .expect("详情")
            .expect("有这条提及");
        assert_eq!(detail.mention.parts, parts);
        assert_eq!(detail.evidence.len(), 2, "主区间与附加区间各一条证据");
        assert_eq!(detail.evidence[0].span, Some(Span { start: 0, end: 11 }));
        assert_eq!(detail.evidence[1].span, Some(Span { start: 13, end: 26 }));
        assert_eq!(detail.children.len(), 1);
        assert_eq!(detail.children[0].id, child.id);
        assert_eq!(
            detail.children[0].parent.as_deref(),
            Some(parent.id.as_str())
        );
        assert!(detail.candidates.is_empty());
        assert!(!detail.retired && !detail.masked);
        let batched = with_view(session, |view| {
            super::super::MentionDetailPage::new(view, &[&parent.id, &child.id])?.detail(&parent.id)
        })
        .unwrap();
        assert!(batched.as_ref() == Some(&detail));
        assert!(
            with_view(session, |view| {
                mention_detail(view, "men_00000000000000000000000000000000", false)
            })
            .expect("详情")
            .is_none()
        );
    }

    /// 同一区间不同类型是不同的提及 ID，全部保留；`mention show` 列出同区间的其他候选（EXT-012、D94 第 5 点）。
    // REQ: EXT-012
    #[test]
    fn ext_012_same_span_two_types_both_kept() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(
            session,
            DOC_A,
            0,
            blocks(DOC_A, &["203.0.113.0/24"]),
            Vec::new(),
        );
        let backend = FakeBackend::new(1, |_, block: &BlockInput<'_>| {
            let span = Span {
                start: 0,
                end: block.text.len() as u32,
            };
            FakeReply {
                mentions: vec![
                    fake::mention(
                        block.block_id,
                        span,
                        Vec::new(),
                        EntityType::Cidr,
                        block.text,
                        Some("203.0.113.0/24"),
                        "test.fake/cidr",
                        0.7,
                    ),
                    fake::mention(
                        block.block_id,
                        span,
                        Vec::new(),
                        EntityType::Ip,
                        block.text,
                        None,
                        "test.fake/ip",
                        0.5,
                    ),
                ],
                ..FakeReply::default()
            }
        });
        let summary = run(session, &backend, &request(ExtractScope::Queued));
        assert_eq!(summary.mentions_new, 2);
        let all = rows(session, DOC_A);
        assert_eq!(all.len(), 2);
        assert_ne!(all[0].id, all[1].id);
        assert_eq!(all[0].span_start, all[1].span_start);
        assert_eq!(all[0].span_end, all[1].span_end);
        let cidr = all
            .iter()
            .find(|row| row.entity_type == "cidr")
            .expect("网段");
        let ip = all
            .iter()
            .find(|row| row.entity_type == "ip")
            .expect("地址");
        assert_eq!(cidr.normalized.as_deref(), Some("203.0.113.0/24"));
        assert_eq!(ip.normalized, None, "没有规范值的候选照常保留");

        let detail = with_view(session, |view| mention_detail(view, &cidr.id, false))
            .expect("详情")
            .expect("有这条提及");
        assert_eq!(detail.candidates.len(), 1);
        assert_eq!(detail.candidates[0].id, ip.id);
        assert_eq!(detail.candidates[0].entity_type, EntityType::Ip);
        let batched = with_view(session, |view| {
            super::super::MentionDetailPage::new(view, &[&cidr.id, &ip.id])?.detail(&cidr.id)
        })
        .unwrap();
        assert!(batched.as_ref() == Some(&detail));
    }

    // REQ: EXT-012
    // REQ: EXT-010
    #[test]
    fn ext_012_production_arbitration_leaves_candidates_and_refuses_stale_generations() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(
            session,
            DOC_A,
            0,
            blocks(
                DOC_A,
                &[
                    "IMEI: 356938035643809",
                    "卡号 378282246310005",
                    "378282246310005",
                    "AppSecret = 0123456789abcdef0123456789abcdef",
                ],
            ),
            Vec::new(),
        );
        run_extract(
            session,
            &project.runtime.global,
            &request(ExtractScope::Queued),
            None,
        )
        .expect("生产包抽取");
        let facts = rows(session, DOC_A);
        let card_rows: Vec<_> = facts
            .iter()
            .filter(|row| row.entity_type == "bank_card")
            .collect();
        assert!(card_rows.len() >= 2, "候选不因仲裁被删除");
        let ids = crate::infra::ids::HmacIds::new(session.keys.id_key());
        let read = || {
            session
                .db
                .read(|view| {
                    super::super::arbitrate_document(
                        view,
                        DOC_A,
                        &ids,
                        &Default::default(),
                        &Default::default(),
                    )
                })
                .expect("仲裁")
        };
        let outcome = read().expect("当前完整结果");
        let visible = |raw| {
            card_rows
                .iter()
                .any(|row| row.raw == raw && outcome.winners.contains(&row.id))
        };
        assert!(!visible("356938035643809"));
        assert!(visible("378282246310005"));
        assert_eq!(
            card_rows
                .iter()
                .filter(|row| outcome.winners.contains(&row.id))
                .count(),
            1
        );
        assert_eq!(
            outcome.revision,
            clairmap_rules::engine::arbitration::ARBITRATION_REVISION
        );
        commit_ir(session, DOC_A, 1, blocks(DOC_A, &["重新解析"]), Vec::new());
        assert!(read().is_none(), "旧抽取不能当作本代完整结果");
    }

    // REQ: EXT-010
    #[test]
    fn ext_010_commit_hook_reports_complete_and_truncated_results() {
        use std::sync::atomic::AtomicUsize;
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(
            session,
            DOC_A,
            0,
            blocks(DOC_A, &["地址 192.0.2.1"]),
            Vec::new(),
        );
        let calls = Arc::new(AtomicUsize::new(0));
        let completed = calls.clone();
        let hook = move |tx: &mut Tx<'_>, event: super::super::FactCommit<'_>| {
            use super::super::FactCoverage;
            assert_eq!(event.document, DOC_A);
            assert_eq!(event.producer, FactProducer::Rules);
            let state = store::state_of(&tx.query_view(), event.document)?.expect("提交状态");
            assert_eq!(event.rule_task, Some(state.task_id.as_str()));
            assert_eq!(event.generation, state.parse_generation);
            assert_eq!(event.revision, state.extracted_hlc);
            assert_eq!(
                event.coverage,
                if event.generation == 0 {
                    FactCoverage::Complete
                } else {
                    FactCoverage::Truncated
                }
            );
            assert_eq!(state.truncated, event.generation != 0);
            completed.fetch_add(1, Ordering::Relaxed);
            Ok(())
        };
        let request = request(ExtractScope::Queued);
        run_extract_committing(
            session,
            &project.runtime.global,
            &request,
            None,
            Some(&hook),
        )
        .expect("完整提交");
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        commit_ir(
            session,
            DOC_A,
            1,
            blocks(DOC_A, &["地址 192.0.2.1 192.0.2.2 192.0.2.3"]),
            Vec::new(),
        );
        let summary = run_extract_committing(
            session,
            &project.runtime.global,
            &ExtractRequest {
                max_mentions: 1,
                ..request
            },
            None,
            Some(&hook),
        )
        .expect("截断的提及仍可提交");
        assert_eq!(summary.truncated, 1);
        assert_eq!(calls.load(Ordering::Relaxed), 2, "截断也登记事实变化");
    }

    #[test]
    fn grf_001_retiring_old_parse_keeps_reused_current_mentions_and_other_producers() {
        use super::super::{FactChange, RetirementCounts, RetirementScope, retire_document};
        use clairmap_rules::ids::mention_id_with;

        let project = TestProject::new();
        let session = &project.session;
        let block = block(0, "192.0.2.1");
        let make_backend = || FakeBackend::new(1, whole_block("test.fake/ip", 0.5));
        let span = Span { start: 0, end: 9 };
        let write_external = |tx: &mut Tx<'_>, producer: FactProducer, generation| {
            let (extractor, partition) = producer.owner();
            let mut row = fake::with_attributes(
                fake::mention(
                    &block.id,
                    span,
                    Vec::new(),
                    EntityType::Ip,
                    "192.0.2.1",
                    None,
                    "test.fake/ip",
                    0.5,
                ),
                &[("source_partition", partition.unwrap())],
                false,
                false,
                false,
            );
            row.id = mention_id_with(extractor, "1", &block.id, span, &[], EntityType::Ip);
            store::write_mention_partition(tx, DOC_A, extractor, "1", partition, &[row])?;
            commit::notify(tx, DOC_A, generation, producer, 0, 0, None)
        };
        let seed_candidate = |tx: &mut Tx<'_>, generation, task| {
            store::relaxed::insert(
                tx,
                &store::relaxed::Scan {
                    doc: DOC_A,
                    generation,
                    fp: &"a".repeat(64),
                    task,
                },
                &store::relaxed::RowData {
                    id: fake::mention_id(&block.id, span, &[], EntityType::Ip),
                    block: block.id.clone(),
                    span,
                    kind: "ip".into(),
                    level: 1,
                    payload: "{}".into(),
                },
            )
        };
        let yara_id = clairmap_rules::ids::doc_tag_id(DOC_A, "yara", "test.fake/yara", "fixture");
        commit_ir(session, DOC_A, 0, vec![block.clone()], vec![]);
        run(session, &make_backend(), &request(ExtractScope::Queued));
        write_tx(session, |tx| {
            write_external(tx, FactProducer::ModelNote, 0)?;
            store::write_yara_tags(
                tx,
                DOC_A,
                &[store::YaraTag {
                    id: &yara_id,
                    tag: "fixture",
                    rule: "test.fake/yara",
                    pack_version: "1",
                }],
            )?;
            store::upsert_classification(
                tx,
                &store::Classification {
                    document_id: DOC_A,
                    yara_digest: Some(&"b".repeat(64)),
                    classify_generation: 0,
                    skipped: None,
                },
            )?;
            commit::set_yara_generation(tx, DOC_A, Some(0))
        });
        let original_rule = rows(session, DOC_A)
            .into_iter()
            .find(|row| row.extractor_id == clairmap_rules::ENGINE_ID)
            .unwrap();
        commit_ir(session, DOC_A, 1, vec![block.clone()], vec![]);
        run(session, &make_backend(), &request(ExtractScope::Queued));
        write_tx(session, |tx| {
            // 证明相同块在新代仍存在，旧代的 IR 已被物理清理。
            let view = tx.query_view();
            assert!(parse::location_block(&view, DOC_A, 0, &block.id)?.is_none());
            assert!(parse::location_block(&view, DOC_A, 1, &block.id)?.is_some());
            write_external(tx, FactProducer::Relaxed, 1)?;
            seed_candidate(tx, 0, "old-scan")?;
            seed_candidate(tx, 1, "new-scan")?;
            store::upsert_classification(
                tx,
                &store::Classification {
                    document_id: DOC_A,
                    yara_digest: None,
                    classify_generation: 1,
                    skipped: Some("size"),
                },
            )?;
            let calls = AtomicUsize::new(0);
            let check = |tx: &mut Tx<'_>, change: FactChange<'_>| {
                let FactChange::Retired(retired) = change else {
                    panic!("应通知退役")
                };
                assert_eq!(retired.document, DOC_A);
                assert_eq!(retired.scope, RetirementScope::ParseGeneration(0));
                assert_eq!(retired.revision, tx.hlc_packed());
                let view = tx.query_view();
                let input = super::super::graph_input(&view, DOC_A, 1)?;
                assert!(input.latest_done);
                assert!(input.producers.contains_key(&FactProducer::Relaxed));
                assert!(!commit::revisions(&view, DOC_A)?.contains_key(&FactProducer::ModelNote));
                assert_eq!(
                    store::classification_of(&view, DOC_A)?
                        .unwrap()
                        .classify_generation,
                    Some(1)
                );
                calls.fetch_add(1, Ordering::Relaxed);
                Ok(())
            };
            assert_eq!(
                retire_document(tx, DOC_A, RetirementScope::ParseGeneration(0), &check)?,
                RetirementCounts {
                    mentions: 1,
                    candidates: 1,
                    tags: 1,
                }
            );
            assert_eq!(calls.load(Ordering::Relaxed), 1);
            Ok::<_, SqlError>(())
        });
        let after = rows(session, DOC_A);
        let rule = after.iter().find(|row| row.id == original_rule.id).unwrap();
        assert_eq!(
            rule.updated_hlc, original_rule.updated_hlc,
            "同 ID 且无成员更新的新规则提及保留"
        );
        assert_eq!(rule.deleted, 0);
        assert_eq!(
            after
                .iter()
                .find(|row| row.extractor_id == "clairmap.llm")
                .unwrap()
                .deleted,
            1
        );
        assert_eq!(
            after
                .iter()
                .find(|row| row.extractor_id == "clairmap.rules.relaxed")
                .unwrap()
                .deleted,
            0
        );
    }

    #[test]
    fn nte_003_grf_001_whole_retirement_is_document_scoped_and_hook_failure_rolls_back() {
        use super::super::{FactChange, RetirementCounts, RetirementScope, retire_document};
        use crate::modules::ingest;

        let project = TestProject::new();
        let session = &project.session;
        let doc = |text| {
            project
                .env
                .engine()
                .run_command(
                    "note.add",
                    serde_json::json!({
                        "text": text, "no_parse": true,
                    }),
                )
                .unwrap()
                .data["document_id"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let a = doc("合成测试一");
        // 资料身份按内容去重：两条独立笔记共用同一文档和对象，不能伪造两个相同对象的文档 ID。
        assert_eq!(doc("合成测试一"), a);
        let provenance = project
            .env
            .engine()
            .run_command("doc.provenance", serde_json::json!({"document":a}))
            .unwrap();
        assert_eq!(provenance.data["page"]["total"], 2);
        let b = doc("合成测试二");
        for doc in [&a, &b] {
            commit_ir(session, doc, 0, blocks(doc, &["192.0.2.1"]), vec![]);
        }
        let backend = FakeBackend::new(1, |doc, block| {
            let mut reply = whole_block("test.fake/ip", 0.5)(doc, block);
            reply.tags.push(fake::tag(doc, "fixture", "test.fake/tag"));
            reply
        });
        run(session, &backend, &request(ExtractScope::Queued));
        let no_op = |_: &mut Tx<'_>, _: FactChange<'_>| Ok(());
        let op = || OpSpec::new(AuditAction::Import, Via::Cli);
        let first_source = provenance.data["provenance"][0]["provenance_id"]
            .as_str()
            .unwrap();
        write_tx(session, |tx| {
            let client = tx.client_id().to_owned();
            let hlc = tx.hlc_packed();
            assert_eq!(
                tx.execute(
                    // xtask-allow(R1): 仅模拟 10b 撤销第一条出处、仍有另一条活出处。
                    "UPDATE ing_provenance SET deleted=1, updated_by=?2, updated_hlc=?3 \
                     WHERE provenance_id=?1 AND deleted=0",
                    &[first_source.into(), client.as_str().into(), hlc.into()],
                )?,
                1
            );
            assert!(ingest::search_document(&tx.query_view(), &a)?);
            assert!(retire_document(tx, &a, RetirementScope::History, &no_op).is_err());
            Ok::<_, SqlError>(())
        });
        let remaining = project
            .env
            .engine()
            .run_command("doc.provenance", serde_json::json!({"document":a}))
            .unwrap();
        assert_eq!(remaining.data["page"]["total"], 1);
        assert_eq!(rows(session, &a)[0].deleted, 0, "剩余活出处支撑同一提及");
        let failing = |tx: &mut Tx<'_>, event: FactChange<'_>| {
            let FactChange::Retired(event) = event else {
                panic!("应通知退役")
            };
            assert_eq!(event.scope, RetirementScope::Deleted);
            assert_eq!(event.document, a);
            let view = tx.query_view();
            assert!(!ingest::search_document(&view, &a)?);
            assert!(store::state_of(&view, &a)?.is_none());
            assert!(commit::revisions(&view, &a)?.is_empty());
            assert!(store::tag_counts(&view, Some(&a))?.is_empty());
            assert!(store::active_for_document(&view, &a, 10)?.is_empty());
            assert_eq!(store::active_for_document(&view, &b, 10)?.len(), 1);
            Err(SqlError::invalid_input("测试要求整个事务回滚"))
        };
        let tombstone = |tx: &mut Tx<'_>| -> Result<(), SqlError> {
            tx.execute(
                // xtask-allow(R1): 仅测试模拟同事务的 10b 资料墓碑；生产代码由 ingest 写事实。
                "UPDATE ing_document SET deleted=1 WHERE document_id=?1",
                &[a.as_str().into()],
            )?;
            Ok(())
        };
        assert!(
            session
                .db
                .write(op(), |tx| {
                    tombstone(tx)?;
                    retire_document(tx, &a, RetirementScope::Deleted, &failing)
                })
                .is_err()
        );
        assert_eq!(rows(session, &a)[0].deleted, 0);
        assert!(
            session
                .db
                .read(|view| ingest::search_document(view, &a))
                .unwrap()
        );
        write_tx(session, |tx| {
            tombstone(tx)?;
            assert_eq!(
                retire_document(tx, &a, RetirementScope::Deleted, &no_op)?,
                RetirementCounts {
                    mentions: 1,
                    candidates: 0,
                    tags: 1,
                }
            );
            Ok::<_, SqlError>(())
        });
        assert_eq!(rows(session, &a)[0].deleted, 1);
        assert_eq!(rows(session, &b)[0].deleted, 0);
    }

    #[test]
    fn grf_001_native_storage_loss_is_not_an_ordinary_rejection() {
        use super::super::{FactCommit, FactCoverage};
        use crate::modules::graph;
        use clairmap_contracts::entity::ProjectionReason;

        let p = TestProject::new();
        let reply = p
            .env
            .engine()
            .run_command(
                "note.add",
                serde_json::json!({"text":"部分落库测试","no_parse":true}),
            )
            .unwrap();
        let doc = reply.data["document_id"].as_str().unwrap();
        commit_ir(
            &p.session,
            doc,
            0,
            blocks(doc, &["192.0.2.1", "192.0.2.2"]),
            Vec::new(),
        );
        let context = CommitContext {
            ids: crate::infra::ids::HmacIds::new(p.session.keys.id_key()),
            replay: Replay::default(),
            proof: None,
            fingerprint: "0".repeat(64),
            engine_version: "1".into(),
            packs_json: "[]".into(),
            dictionaries_json: "[]".into(),
            yara_digest: None,
        };
        for (attempt, drop) in [true, false].into_iter().enumerate() {
            let make = |index, raw: &str| {
                let block = block_in(doc, index, raw);
                fake::mention(
                    &block.id,
                    Span { start: 0, end: 9 },
                    Vec::new(),
                    EntityType::Ip,
                    raw,
                    Some("192.0.2.1"),
                    "test.fake/ip",
                    0.8,
                )
            };
            let large = "x".repeat(store::MENTION_RAW_MAX_BYTES + 1);
            let mut mentions = vec![make(0, "192.0.2.1")];
            if drop {
                mentions.push(make(1, &large));
            }
            let expected = u64::from(drop);
            let hook = |tx: &mut Tx<'_>, event: FactCommit<'_>| {
                assert_eq!(
                    (event.storage_dropped, event.candidates_rejected),
                    (expected, 3)
                );
                assert_eq!(
                    event.coverage,
                    if drop {
                        FactCoverage::StorageDropped
                    } else {
                        FactCoverage::Complete
                    }
                );
                graph::invalidate_document(tx, event)
            };
            let outcome = write_tx(&p.session, |tx| {
                if attempt > 0 {
                    jobs::enqueue_next(tx, JobKind::Extract, doc)?;
                }
                let claimed = jobs::claim_next_excluding(
                    tx,
                    "fixture-extract",
                    &[JobKind::Extract],
                    &BTreeSet::new(),
                    &[],
                )?
                .expect("待抽取");
                assert_eq!(claimed.subject_id, doc);
                assert_eq!(
                    parse::extraction_ir(&tx.query_view(), doc)?.map(|head| head.generation),
                    Some(0)
                );
                commit_batch(
                    tx,
                    &context,
                    &[DocResult {
                        claimed,
                        started: Instant::now(),
                        outcome: DocOutcome::Matched {
                            generation: Some(0),
                            relaxed: RelaxedScan::Skipped,
                            extraction: Extraction {
                                mentions,
                                tags: Vec::new(),
                                truncated: false,
                                stats: clairmap_rules::engine::ExtractStats {
                                    dropped_oversize: 1,
                                    dropped_invalid: 2,
                                    ..Default::default()
                                },
                            },
                        },
                    }],
                    Some(&hook),
                )
            });
            assert_eq!(
                (
                    outcome.totals.storage_dropped,
                    outcome.totals.candidates_rejected
                ),
                (expected, 3)
            );
            p.session
                .db
                .read(|v| {
                    assert_eq!(store::state_of(v, doc)?.unwrap().dropped, expected + 3);
                    assert_eq!(store::active_for_document(v, doc, 10)?.len(), 1);
                    assert_eq!(
                        graph::projection_status(v)?.reason,
                        Some(if drop {
                            ProjectionReason::BudgetExceeded
                        } else {
                            ProjectionReason::Queued
                        })
                    );
                    assert_eq!(
                        super::super::complete_graph_input(v, doc, 0)?.is_some(),
                        !drop
                    );
                    Ok(())
                })
                .unwrap();
        }
    }

    /// 抽取的尝试记在 `job_attempt` 里：抽取器 `clairmap.rules`、引擎版本与耗时（LOG-005、D93 第 7、9 点）。
    // REQ: LOG-005
    #[test]
    fn log_005_extract_attempts_recorded() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(session, DOC_A, 0, blocks(DOC_A, &["192.0.2.1"]), Vec::new());
        run(
            session,
            &FakeBackend::new(1, whole_block("test.fake/ip", 0.5)),
            &request(ExtractScope::Queued),
        );
        let attempts = session
            .db
            .read(|view| jobs::attempt_parsers_for_tests(view, DOC_A, JobKind::Extract))
            .expect("尝试记录");
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0].0, 1);
        assert_eq!(attempts[0].1.as_deref(), Some("clairmap.rules"));
        assert_eq!(attempts[0].2.as_deref(), Some("1"));
        assert!(attempts[0].3.is_some(), "记了耗时");
        assert_eq!(
            extract_attempts(session, DOC_A),
            [("done".to_string(), None)]
        );
    }

    /// `extract` 长操作在项目链记 begin 与 done 两条事件；done 的 detail 只有计数、枚举、规则集指纹与 `canon_v`，
    /// 不含任何候选的原文（LOG-003、LOG-004、D93 第 10 点）。
    // REQ: LOG-003
    #[test]
    fn log_003_extract_op_has_begin_and_done() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(
            session,
            DOC_A,
            0,
            blocks(DOC_A, &["192.0.2.1", "192.0.2.2"]),
            Vec::new(),
        );
        let summary = run(
            session,
            &FakeBackend::new(1, whole_block("test.fake/ip", 0.5)),
            &request(ExtractScope::Queued),
        );
        let events = extract_events(session);
        assert_eq!(events.len(), 2, "begin 与 done 各一条：{events:?}");
        assert_eq!(events[0].0, "success");
        assert_eq!(events[0].1["phase"], "begin");
        assert_eq!(events[0].1["trigger"], "manual");
        assert_eq!(events[0].1["scope"], "queued");
        assert_eq!(events[0].1["op_id"], summary.op_id.as_str());
        assert_eq!(events[1].0, "success");
        let done = &events[1].1;
        assert_eq!(done["phase"], "done");
        assert_eq!(done["op_id"], summary.op_id.as_str());
        assert_eq!(done["documents"], 1);
        assert_eq!(done["done"], 1);
        assert_eq!(done["failed"], 0);
        assert_eq!(done["timeout"], 0);
        assert_eq!(done["mentions_new"], 2);
        assert_eq!(done["mentions_updated"], 0);
        assert_eq!(done["mentions_retired"], 0);
        assert_eq!(done["suppressed"], 0);
        assert_eq!(done["type_ip"], 2, "按类型的提及数");
        assert_eq!(done["ruleset"], summary.ruleset.as_str());
        assert_eq!(done["canon_v"], 1);
        assert_eq!(done["interrupted"], false);
        assert_eq!(done["remaining"], 0);
    }

    /// 审计 detail 里不出现任何候选的 `raw`（也不出现文档 ID）；键与取值都是常量键、计数、枚举与哈希（LOG-004）。
    // REQ: LOG-004
    #[test]
    fn log_004_extract_audit_detail_has_no_values() {
        let project = TestProject::new();
        let session = &project.session;
        let secret = "TopSecret-192.0.2.9";
        commit_ir(session, DOC_A, 0, blocks(DOC_A, &[secret]), Vec::new());
        let backend = FakeBackend::new(1, move |_, block: &BlockInput<'_>| FakeReply {
            mentions: vec![fake::with_attributes(
                fake::mention(
                    block.block_id,
                    Span {
                        start: 0,
                        end: block.text.len() as u32,
                    },
                    Vec::new(),
                    EntityType::Credential,
                    block.text,
                    Some(block.text),
                    "test.fake/password",
                    0.4,
                ),
                &[("credential_kind", "password")],
                false,
                false,
                false,
            )],
            tags: vec![fake::tag(DOC_A, secret, "test.fake/tag")],
            ..FakeReply::default()
        });
        run(session, &backend, &request(ExtractScope::Queued));

        let events = extract_events(session);
        assert_eq!(events.len(), 2);
        for (_, detail) in &events {
            let text = serde_json::to_string(detail).expect("序列化");
            assert!(!text.contains(secret), "detail 含原文：{text}");
            assert!(!text.contains(DOC_A), "detail 含文档 ID：{text}");
            let object = detail.as_object().expect("detail 是对象");
            for (key, value) in object {
                assert!(
                    key.bytes()
                        .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_')),
                    "键 {key}"
                );
                match value {
                    Value::Bool(_) | Value::Number(_) => {}
                    Value::String(text) => assert!(
                        text.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
                        "{key} = {text}"
                    ),
                    other => panic!("{key} 不是标量：{other}"),
                }
            }
        }
    }

    /// 中断（Ctrl-C 的标志）：进行中的文档不提交，长操作以 `interrupted` 收尾，名下仍是 `running` 的任务由
    /// `recover_op` 放回队列、尝试记 `interrupted`；队列里没认领的不动（LOG-005、D93 第 8 点）。
    // REQ: LOG-005
    #[test]
    fn log_005_interrupted_extract_requeues_running_tasks() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(
            session,
            DOC_A,
            0,
            blocks(DOC_A, &["192.0.2.1", "192.0.2.2", "192.0.2.3"]),
            Vec::new(),
        );
        commit_ir(
            session,
            DOC_B,
            0,
            blocks(DOC_B, &["198.51.100.1"]),
            Vec::new(),
        );
        commit_ir(
            session,
            DOC_C,
            0,
            blocks(DOC_C, &["198.51.100.2"]),
            Vec::new(),
        );
        let flag = Arc::new(AtomicBool::new(false));
        let backend = FakeBackend::new(1, move |document_id, block: &BlockInput<'_>| {
            let mut reply = whole_block("test.fake/ip", 0.5)(document_id, block);
            // 第一份文档的第二块喂完之后中断到来。
            reply.interrupt = document_id == DOC_A && block.seq == 1;
            reply
        })
        .interrupting(Arc::clone(&flag));
        let mut req = request(ExtractScope::Queued);
        req.interrupt = Some(Arc::clone(&flag));

        let summary = run(session, &backend, &req);
        assert!(summary.interrupted);
        assert_eq!(
            (summary.documents, summary.done, summary.mentions_new),
            (1, 0, 0)
        );
        assert_eq!(summary.remaining, 3);
        assert_eq!(
            extract_tasks(session),
            [
                task(DOC_A, "queued", 0, None),
                task(DOC_B, "queued", 0, None),
                task(DOC_C, "queued", 0, None),
            ],
            "进行中的任务回到队列，没认领的不动"
        );
        assert_eq!(
            extract_attempts(session, DOC_A),
            [("interrupted".to_string(), Some("interrupted".to_string()))]
        );
        assert!(rows(session, DOC_A).is_empty(), "进行中的文档没有提交");
        assert!(states(session).is_empty());

        let events = extract_events(session);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].1["phase"], "begin");
        assert_eq!(events[1].0, "failure");
        assert_eq!(events[1].1["phase"], "failed");
        assert_eq!(events[1].1["error_class"], "interrupted");

        // 中断标志在开始前就已置起：什么都不认领。
        flag.store(true, Ordering::SeqCst);
        let again = run(session, &backend, &req);
        assert!(again.interrupted);
        assert_eq!((again.documents, again.remaining), (0, 3));
    }

    /// 排一个分类任务，带上中断标志的请求。标志由 [`set_on_progress`] 在最后一次进度事件（抽取阶段结束、分类之前）
    /// 到来时置起。
    fn classify_phase_setup(session: &ProjectSession) -> (Arc<AtomicBool>, ExtractRequest) {
        write_tx(session, |tx| {
            jobs::enqueue_next(tx, JobKind::Classify, DOC_A)?;
            Ok::<_, SqlError>(())
        });
        let flag = Arc::new(AtomicBool::new(false));
        let mut req = request(ExtractScope::Queued);
        req.interrupt = Some(Arc::clone(&flag));
        (flag, req)
    }

    fn set_on_progress(flag: &Arc<AtomicBool>) -> impl Fn(ExtractProgress) + Send + Sync + use<'_> {
        let flag = Arc::clone(flag);
        move |_progress: ExtractProgress| flag.store(true, Ordering::SeqCst)
    }

    /// 中断落在分类阶段：抽取正常结束，分类一个也不认领（没有启用的 YARA 规则时本来会把排着的任务收掉），
    /// 长操作以 `interrupted` 收尾（`failure` 事件、`error_class = interrupted`，CLI 以 130 退出），
    /// 结果的 `interrupted` 为真、`remaining` 计入留在队列里的分类任务。
    // REQ: LOG-005
    #[test]
    fn log_005_interrupt_during_classify_ends_the_run_as_interrupted() {
        let project = TestProject::new();
        let session = &project.session;
        let (flag, req) = classify_phase_setup(session);
        let backend = FakeBackend::new(1, whole_block("test.fake/ip", 0.5));
        let summary =
            run_extract_with(session, &req, &backend, Some(&set_on_progress(&flag))).expect("抽取");
        assert!(
            summary.interrupted,
            "中断落在分类阶段，运行以 interrupted 收尾"
        );
        assert_eq!(summary.remaining, 1, "留在队列里的分类任务计入 remaining");
        assert!(summary.classify.is_none(), "没有做分类");
        let events = extract_events(session);
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].0, "failure");
        assert_eq!(events[1].1["error_class"], "interrupted");
        assert_eq!(events[1].1["interrupted"], true);
        assert_eq!(events[1].1["remaining"], 1);
        // 任务留在队列、没被收掉：下一次运行（没有中断）接着把它收掉。
        let next = run(session, &backend, &request(ExtractScope::Queued));
        assert!(!next.interrupted && next.remaining == 0);
        let queued = session
            .db
            .read(|view| jobs::queued_count_of(view, &[JobKind::Classify]))
            .expect("读");
        assert_eq!(queued, 0);
    }

    /// 同一情形下有启用的 YARA 规则、但没有沙箱环境：分类任务本来就会留在队列，运行同样以 `interrupted` 收尾。
    // REQ: LOG-005
    #[test]
    fn log_005_interrupt_during_classify_with_yara_rules_keeps_tasks_queued() {
        let project = TestProject::new();
        let session = &project.session;
        let imported = crate::modules::extract::import_pack(
            &project.runtime.global,
            Via::Cli,
            r#"format_version = 1
id = "example.interrupt-yara"
name = "中断"
version = "1.0.0"

[[rules]]
id = "token"
name = "虚构令牌"
category = "classification"
severity = "info"
[rules.matcher]
type = "yara"
source = '''
rule fictional_token { strings: $a = "ACME-FICTIONAL-TOKEN-0001" condition: $a }
'''
"#,
            None,
        )
        .expect("导入");
        assert!(imported.pack.enabled);
        let (flag, req) = classify_phase_setup(session);
        let summary = run_extract(
            session,
            &project.runtime.global,
            &req,
            Some(&set_on_progress(&flag)),
        )
        .expect("抽取");
        assert!(summary.interrupted);
        assert!(summary.classify.is_none(), "没有沙箱环境，不做分类");
        assert_eq!(summary.remaining, 1);
        let queued = session
            .db
            .read(|view| jobs::queued_count_of(view, &[JobKind::Classify]))
            .expect("读");
        assert_eq!(queued, 1, "分类任务留在队列");
        let events = extract_events(session);
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].0, "failure");
        assert_eq!(events[1].1["error_class"], "interrupted");
    }

    /// 提交前核对解析代次：读到的代次已被新一代取代时放弃结果、尝试以 `done` 结束，不写任何提及；
    /// 新代次的解析提交时排的新任务接着抽取新 IR（EXT-001、D93 第 3 点）。
    // REQ: EXT-001
    #[test]
    fn ext_001_stale_parse_generation_discards_result() {
        let project = TestProject::new();
        let session = &project.session;
        let old = blocks(DOC_A, &["192.0.2.1"]);
        // 新一代的块换了定位（行号），块 ID 随之不同。
        let new = vec![block_in(DOC_A, 7, "198.51.100.9")];
        commit_ir(session, DOC_A, 0, old.clone(), Vec::new());

        // 假后端在第一块上等测试线程提交新一代解析之后才放行：确定性地让“读到的代次”在提交前过时。
        let (release_tx, release_rx) = channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let gated = AtomicBool::new(true);
        let backend = FakeBackend::new(1, move |_, block: &BlockInput<'_>| {
            // 只在第一次喂块时等放行（之后的任务不再等）。
            if gated.swap(false, Ordering::SeqCst) {
                let _ = release_rx.lock().expect("锁").recv();
            }
            whole_block("test.fake/ip", 0.5)("", block)
        });
        let summary = thread::scope(|scope| {
            let handle = scope.spawn(|| run(session, &backend, &request(ExtractScope::Queued)));
            while backend.fed.load(Ordering::Relaxed) == 0 {
                thread::sleep(Duration::from_millis(1));
            }
            commit_ir(session, DOC_A, 1, new.clone(), Vec::new());
            release_tx.send(()).expect("放行");
            handle.join().expect("抽取线程")
        });

        assert_eq!((summary.documents, summary.done, summary.failed), (2, 2, 0));
        assert_eq!(summary.mentions_new, 1, "只写新代次的提及");
        let written = rows(session, DOC_A);
        assert_eq!(written.len(), 1);
        assert_eq!(written[0].raw, "198.51.100.9");
        assert_eq!(written[0].block_id, new[0].id);
        assert_ne!(written[0].block_id, old[0].id);
        assert_eq!(
            extract_attempts(session, DOC_A),
            [("done".to_string(), None), ("done".to_string(), None)],
            "过时的那个尝试也记 done"
        );
        assert_eq!(
            extract_tasks(session),
            [task(DOC_A, "done", 1, None), task(DOC_A, "done", 1, None)]
        );
        assert_eq!(states(session)[0].1, 1, "状态行记新代次");
    }

    /// 超时：整份不提交（没有提及、没有状态行），尝试记 `failed` / `timeout`，不重试；其余文档照常。
    /// `extract run --retry-failed` 把失败的抽取任务重新入队（EXT-004、D93 第 7 点、D101 第 4 点）。
    // REQ: EXT-004
    #[test]
    fn ext_004_doc_timeout_fails_without_partial_commit() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(
            session,
            DOC_A,
            0,
            blocks(DOC_A, &["192.0.2.1", "192.0.2.2"]),
            Vec::new(),
        );
        commit_ir(
            session,
            DOC_B,
            0,
            blocks(DOC_B, &["198.51.100.1"]),
            Vec::new(),
        );
        let slow = |document_id: &str, block: &BlockInput<'_>| {
            if document_id == DOC_A && block.seq == 1 {
                // 第二块喂到一半超时：第一块的候选不能提交。
                return FakeReply {
                    error: Some(ExtractError::Timeout),
                    ..FakeReply::default()
                };
            }
            whole_block("test.fake/ip", 0.5)(document_id, block)
        };
        let summary = run(
            session,
            &FakeBackend::new(1, slow),
            &request(ExtractScope::Queued),
        );
        assert_eq!(
            (
                summary.documents,
                summary.done,
                summary.failed,
                summary.timeout
            ),
            (2, 1, 1, 1)
        );
        assert_eq!(summary.mentions_new, 1);
        assert!(rows(session, DOC_A).is_empty(), "超时的文档没有部分提交");
        assert_eq!(states(session).len(), 1);
        assert_eq!(states(session)[0].0, DOC_B);
        assert_eq!(
            extract_tasks(session),
            [
                task(DOC_A, "failed", 1, Some("timeout")),
                task(DOC_B, "done", 1, None)
            ]
        );
        assert_eq!(
            extract_attempts(session, DOC_A),
            [("failed".to_string(), Some("timeout".to_string()))],
            "不重试"
        );

        // 核心侧的兜底：时限已到（这里是 0 秒）就不再往下喂，同样记 timeout。
        commit_ir(
            session,
            DOC_C,
            0,
            blocks(DOC_C, &["198.51.100.2"]),
            Vec::new(),
        );
        let mut zero = request(ExtractScope::Document(DOC_C.to_string()));
        zero.doc_timeout = Duration::ZERO;
        let summary = run(
            session,
            &FakeBackend::new(1, whole_block("test.fake/ip", 0.5)),
            &zero,
        );
        assert_eq!((summary.timeout, summary.mentions_new), (1, 0));
        assert_eq!(
            extract_tasks(session)[2],
            task(DOC_C, "failed", 1, Some("timeout"))
        );

        // `--retry-failed`：失败的任务重新入队（尝试次数清零），再跑一次成功。
        let retried = run(
            session,
            &FakeBackend::new(1, whole_block("test.fake/ip", 0.5)),
            &request(ExtractScope::RetryFailed),
        );
        assert_eq!((retried.documents, retried.done), (2, 2));
        assert_eq!(rows(session, DOC_A).len(), 2);
        assert_eq!(rows(session, DOC_C).len(), 1);
    }

    /// 候选数达到 `extract.max_mentions_per_doc`：按数量截断（确定性的），照常提交并记截断（EXT-001、D101 第 4 点）。
    // REQ: EXT-001
    #[test]
    fn ext_001_mention_cap_truncates_deterministically() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(
            session,
            DOC_A,
            0,
            blocks(DOC_A, &["0123456789", "0123456789", "0123456789"]),
            Vec::new(),
        );
        // 每块 4 条（偏移 0、2、4、6，各 2 字节），三块共 12 条；上限 5。
        let script = |_: &str, block: &BlockInput<'_>| FakeReply {
            mentions: (0..4)
                .map(|index| {
                    let start = index * 2;
                    fake::mention(
                        block.block_id,
                        Span {
                            start,
                            end: start + 2,
                        },
                        Vec::new(),
                        EntityType::Ip,
                        &block.text[start as usize..(start + 2) as usize],
                        None,
                        "test.fake/ip",
                        0.5,
                    )
                })
                .collect(),
            ..FakeReply::default()
        };
        let mut capped = request(ExtractScope::Queued);
        capped.max_mentions = 5;
        let first = run(session, &FakeBackend::new(1, script), &capped);
        assert_eq!((first.mentions_new, first.truncated, first.done), (5, 1, 1));
        let kept: Vec<String> = rows(session, DOC_A).into_iter().map(|row| row.id).collect();
        assert_eq!(kept.len(), 5);
        assert_eq!(states(session)[0].5, 1, "状态行记截断");
        assert_eq!(states(session)[0].4, 5);

        // 重抽取（同一上限）：留下的还是同样那 5 条。
        capped.scope = ExtractScope::Document(DOC_A.to_string());
        let second = run(session, &FakeBackend::new(1, script), &capped);
        assert_eq!(
            (
                second.mentions_new,
                second.mentions_retired,
                second.truncated
            ),
            (0, 0, 1)
        );
        let again: Vec<String> = rows(session, DOC_A).into_iter().map(|row| row.id).collect();
        assert_eq!(again, kept);

        let extraction = with_view(session, |view| document_extraction(view, DOC_A))
            .expect("抽取一节")
            .expect("有");
        assert!(extraction.truncated && extraction.state.as_deref() == Some("done"));
    }

    /// 内部错误：尝试记 `failed` / `internal`，按 `infra::jobs` 的规则在本次运行里重试一次；第二次仍失败则进 `failed`
    /// （D93 第 7 点）。
    // REQ: EXT-001
    #[test]
    fn ext_001_internal_error_retries_once_then_fails() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(session, DOC_A, 0, blocks(DOC_A, &["192.0.2.1"]), Vec::new());
        commit_ir(
            session,
            DOC_B,
            0,
            blocks(DOC_B, &["198.51.100.1"]),
            Vec::new(),
        );
        let calls = AtomicUsize::new(0);
        let flaky = move |document_id: &str, block: &BlockInput<'_>| {
            if document_id == DOC_A && calls.fetch_add(1, Ordering::SeqCst) == 0 {
                return FakeReply {
                    error: Some(ExtractError::Internal),
                    ..FakeReply::default()
                };
            }
            whole_block("test.fake/ip", 0.5)(document_id, block)
        };
        let summary = run(
            session,
            &FakeBackend::new(1, flaky),
            &request(ExtractScope::Queued),
        );
        assert_eq!((summary.documents, summary.done, summary.failed), (2, 2, 0));
        assert_eq!(
            extract_attempts(session, DOC_A),
            [
                ("failed".to_string(), Some("internal".to_string())),
                ("done".to_string(), None),
            ],
            "第一次失败，第二次重试成功"
        );
        assert_eq!(extract_tasks(session)[0], task(DOC_A, "done", 2, None));

        // 一直失败：第二次失败后不再重试，任务进 `failed`。
        let always = |document_id: &str, block: &BlockInput<'_>| {
            if document_id == DOC_B {
                return FakeReply {
                    error: Some(ExtractError::Internal),
                    ..FakeReply::default()
                };
            }
            whole_block("test.fake/ip", 0.5)(document_id, block)
        };
        let summary = run(
            session,
            &FakeBackend::new(1, always),
            &request(ExtractScope::Document(DOC_B.to_string())),
        );
        assert_eq!((summary.documents, summary.done, summary.failed), (1, 0, 1));
        assert_eq!(
            extract_tasks(session).last(),
            Some(&task(DOC_B, "failed", 2, Some("internal"))),
            "新代次的那一条进了 failed"
        );
        assert_eq!(
            extract_attempts(session, DOC_B),
            [
                ("done".to_string(), None),
                ("failed".to_string(), Some("internal".to_string())),
                ("failed".to_string(), Some("internal".to_string())),
            ],
            "新代次：第一次失败，重试一次仍失败，不再重试"
        );
    }

    /// 两份资料，其中一份一匹配就 panic：只作废那一份（按内部错误重试一次后进 `failed`），另一份照常抽完。
    fn check_panic_fails_only_one(threads: u32) {
        let project = TestProject::new();
        let session = &project.session;
        for (doc, value) in [(DOC_A, "192.0.2.1"), (DOC_B, "198.51.100.1")] {
            commit_ir(session, doc, 0, blocks(doc, &[value]), Vec::new());
        }
        let panics = |document_id: &str, block: &BlockInput<'_>| {
            assert!(document_id != DOC_A, "测试用的 panic");
            whole_block("test.fake/ip", 0.5)(document_id, block)
        };
        let summary = run(
            session,
            &FakeBackend::new(1, panics),
            &ExtractRequest {
                threads,
                ..request(ExtractScope::Queued)
            },
        );
        assert_eq!((summary.documents, summary.done, summary.failed), (2, 1, 1));
        assert_eq!(
            extract_attempts(session, DOC_A),
            [
                ("failed".to_string(), Some("internal".to_string())),
                ("failed".to_string(), Some("internal".to_string())),
            ]
        );
        assert_eq!(rows(session, DOC_B).len(), 1, "另一份照常");
    }

    // REQ: EXT-001
    #[test]
    fn ext_001_panic_in_matching_fails_only_that_document() {
        check_panic_fails_only_one(1);
    }

    /// 两个匹配线程：一个崩了、另一个还在等任务时，以前协调线程会一直等下去。
    // REQ: EXT-001
    #[test]
    fn ext_001_panic_in_one_of_two_workers_does_not_wait_forever() {
        /// 离开作用域（含断言失败）就撤掉限时，免得误伤同一个测试程序里别的用例。
        struct Finished(std::sync::Arc<AtomicBool>);
        impl Drop for Finished {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let finished = Finished(std::sync::Arc::new(AtomicBool::new(false)));
        let watched = std::sync::Arc::clone(&finished.0);
        thread::spawn(move || {
            for _ in 0..240 {
                thread::sleep(Duration::from_millis(500));
                if watched.load(Ordering::Relaxed) {
                    return;
                }
            }
            eprintln!("一个匹配线程 panic 后，抽取两分钟没有返回");
            std::process::abort();
        });
        check_panic_fails_only_one(2);
    }

    /// 范围：`--all` 为全部有当前 IR 的文档排新代次；`--stale` 只排“上次抽取所用规则集指纹 ≠ 当前指纹”的；
    /// `--doc` 只排一份（没有当前 IR 的文档不排）；不带选项只消费队列（D93 第 5 点）。
    // REQ: EXT-001
    #[test]
    fn ext_001_scopes_enqueue_exactly_the_right_documents() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(session, DOC_A, 0, blocks(DOC_A, &["192.0.2.1"]), Vec::new());
        commit_ir(
            session,
            DOC_B,
            0,
            blocks(DOC_B, &["198.51.100.1"]),
            Vec::new(),
        );
        let old = FakeBackend::new(1, whole_block("test.fake/ip", 0.5));
        let new = FakeBackend::new(2, whole_block("test.fake/ip", 0.5));
        run(session, &old, &request(ExtractScope::Queued));
        assert_eq!(states(session).len(), 2);

        // 换了规则集指纹：`--stale` 两份都排（上次用的都是旧指纹）。
        let stale = run(session, &new, &request(ExtractScope::Stale));
        assert_eq!((stale.documents, stale.done), (2, 2));
        assert!(
            states(session)
                .iter()
                .all(|state| state.3 == "02".repeat(32))
        );
        assert_eq!(states(session)[0].2, 1, "抽取代次加一");
        // 指纹没变：`--stale` 什么都不排。
        let none = run(session, &new, &request(ExtractScope::Stale));
        assert_eq!((none.documents, none.remaining), (0, 0));

        // `--all`：全部有当前 IR 的文档各排新代次。
        let all = run(session, &new, &request(ExtractScope::All));
        assert_eq!((all.documents, all.done), (2, 2));
        assert_eq!(states(session)[0].2, 2);
        // `--doc`：只排一份；没有当前 IR 的文档不排。
        let one = run(
            session,
            &new,
            &request(ExtractScope::Document(DOC_B.to_string())),
        );
        assert_eq!((one.documents, one.done), (1, 1));
        assert_eq!(states(session)[0].2, 2);
        assert_eq!(states(session)[1].2, 3);
        let missing = run(
            session,
            &new,
            &request(ExtractScope::Document(DOC_NONE.to_string())),
        );
        assert_eq!((missing.documents, missing.remaining), (0, 0));
        // 队列里没有任务时，不带选项的运行什么都不做（但仍记 begin / done）。
        let idle = run(session, &new, &request(ExtractScope::Queued));
        assert_eq!((idle.documents, idle.done, idle.remaining), (0, 0, 0));
        assert_eq!(extract_events(session).len(), 14);
    }

    /// 整批提交里有一份坏行（这里是一条提及 ID 不合约束）时逐份重试：好的文档照常提交，坏的那份只影响它自己
    /// （尝试记 `failed` / `internal`，按规则重试一次后进 `failed`）。
    // REQ: EXT-001
    #[test]
    fn ext_001_one_bad_document_does_not_sink_the_batch() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(session, DOC_A, 0, blocks(DOC_A, &["192.0.2.1"]), Vec::new());
        commit_ir(
            session,
            DOC_B,
            0,
            blocks(DOC_B, &["198.51.100.1"]),
            Vec::new(),
        );
        let script = |document_id: &str, block: &BlockInput<'_>| {
            let mut reply = whole_block("test.fake/ip", 0.5)(document_id, block);
            if document_id == DOC_A {
                reply.mentions[0].id = "men_bad".to_string();
            }
            reply
        };
        let summary = run(
            session,
            &FakeBackend::new(1, script),
            &request(ExtractScope::Queued),
        );
        assert_eq!((summary.documents, summary.done, summary.failed), (2, 1, 1));
        assert!(rows(session, DOC_A).is_empty());
        assert_eq!(rows(session, DOC_B).len(), 1, "同一批里的好文档照常提交");
        assert_eq!(
            extract_tasks(session)[0],
            task(DOC_A, "failed", 2, Some("internal"))
        );
    }

    /// 同一项目已有存活的抽取长操作：后来的运行被拒（`op_conflict`），不认领任何任务（照解析的做法）。
    // REQ: EXT-001
    #[test]
    fn ext_001_a_second_run_conflicts_without_taking_tasks() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(session, DOC_A, 0, blocks(DOC_A, &["192.0.2.1"]), Vec::new());
        let held = session
            .db
            .begin_op(
                OpSpec::new(AuditAction::Extract, Via::Cli)
                    .target(session.id.clone())
                    .exclusive(),
            )
            .expect("第一个抽取长操作");
        let error = run_extract_with(
            session,
            &request(ExtractScope::Queued),
            &FakeBackend::new(1, whole_block("test.fake/ip", 0.5)),
            None,
        )
        .expect_err("被拒");
        assert!(matches!(error, ExtractRunError::Busy), "{error:?}");
        assert_eq!(extract_tasks(session), [task(DOC_A, "queued", 0, None)]);
        assert!(extract_attempts(session, DOC_A).is_empty());
        drop(held);
        assert_eq!(
            run(
                session,
                &FakeBackend::new(1, whole_block("test.fake/ip", 0.5)),
                &request(ExtractScope::Queued)
            )
            .done,
            1
        );
    }

    /// 块按 `seq` 分页（每页至多 1,000 块或累计文本 8 MiB 就截页）：每块恰好喂一次、顺序不变；外部引用最后喂入
    /// （D101 第 1 点）。
    // REQ: EXT-001
    #[test]
    fn ext_001_blocks_are_paged_by_count_and_bytes() {
        let project = TestProject::new();
        let session = &project.session;
        let many: Vec<AcceptedBlock> = (0..2_500)
            .map(|index| block_in(DOC_A, index, "x"))
            .collect();
        commit_ir(session, DOC_A, 0, many, Vec::new());
        let seen = Arc::new(Mutex::new(Vec::<u32>::new()));
        let recorder = Arc::clone(&seen);
        let backend = FakeBackend::new(1, move |_, block: &BlockInput<'_>| {
            recorder.lock().expect("锁").push(block.seq);
            FakeReply::default()
        });
        let summary = run(session, &backend, &request(ExtractScope::Queued));
        assert_eq!(summary.done, 1);
        let seen = seen.lock().expect("锁").clone();
        assert_eq!(
            seen,
            (0..2_500).collect::<Vec<u32>>(),
            "每块一次，按 seq 升序"
        );

        // 四个 3 MiB 的块：每页在累计文本达到 8 MiB 时截页（每页两块）。
        let big = "a".repeat(3 << 20);
        let big_blocks: Vec<AcceptedBlock> =
            (0..4).map(|index| block_in(DOC_B, index, &big)).collect();
        commit_ir(session, DOC_B, 0, big_blocks, Vec::new());
        let seen = Arc::new(Mutex::new(Vec::<u32>::new()));
        let recorder = Arc::clone(&seen);
        let backend = FakeBackend::new(1, move |_, block: &BlockInput<'_>| {
            recorder.lock().expect("锁").push(block.seq);
            FakeReply::default()
        });
        run(
            session,
            &backend,
            &request(ExtractScope::Document(DOC_B.to_string())),
        );
        assert_eq!(*seen.lock().expect("锁"), vec![0, 1, 2, 3]);
        assert_eq!(backend.bytes.load(Ordering::Relaxed), 12 << 20);
    }

    /// 状态查询：`extract status`（任务、失败原因、按类型的提及数、保留标记、标签、按旧规则集抽取的文档数）、
    /// `mention list` 的键集分页与筛选、`mention show`、遮挡模式下秘密类型整值遮挡（D99 第 1、2 点）。
    // REQ: ERS-002
    #[test]
    fn ers_002_status_list_and_detail_queries() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(
            session,
            DOC_A,
            0,
            blocks(DOC_A, &["192.0.2.1 192.0.2.2"]),
            Vec::new(),
        );
        commit_ir(
            session,
            DOC_B,
            0,
            blocks(DOC_B, &["198.51.100.1"]),
            Vec::new(),
        );
        // 同一区间上的两个类型（IP 与口令），外加一个文档标签。假后端的指纹取当前装配出的规则集的指纹，所以不 stale。
        let Ok((active, _)) = assemble(session, &project.runtime.global, RulesetOptions::default())
        else {
            panic!("规则集装配不出来");
        };
        let current = active.ruleset.fingerprint();
        let mut backend = FakeBackend::new(0, |document_id: &str, block: &BlockInput<'_>| {
            let span = Span {
                start: 0,
                end: block.text.len() as u32,
            };
            FakeReply {
                mentions: vec![
                    fake::mention(
                        block.block_id,
                        span,
                        Vec::new(),
                        EntityType::Ip,
                        block.text,
                        Some(block.text),
                        "test.fake/ip",
                        0.5,
                    ),
                    fake::with_attributes(
                        fake::mention(
                            block.block_id,
                            span,
                            Vec::new(),
                            EntityType::Credential,
                            block.text,
                            Some(block.text),
                            "test.fake/password",
                            0.4,
                        ),
                        &[],
                        true,
                        false,
                        false,
                    ),
                ],
                tags: vec![fake::tag(document_id, "pii", "test.fake/tag")],
                ..FakeReply::default()
            }
        });
        backend.fingerprint = current;
        run(session, &backend, &request(ExtractScope::Queued));
        let first_id = rows(session, DOC_A)[0].id.clone();
        let status = match session
            .db
            .read(|view| Ok(project.runtime.global.read(|global| status(view, global))))
        {
            Ok(Ok(status)) => status,
            other => panic!("状态读不出来：{other:?}"),
        };
        let page = |params: MentionListParams, masked: bool| {
            with_view(session, |view| mention_page(view, &params, masked)).expect("列表")
        };
        let page1 = page(
            MentionListParams {
                limit: Some(2),
                ..MentionListParams::default()
            },
            false,
        );
        let page2 = page(
            MentionListParams {
                limit: Some(2),
                cursor: page1.next_cursor.clone(),
                ..MentionListParams::default()
            },
            false,
        );
        let detail = with_view(session, |view| mention_detail(view, &first_id, true))
            .expect("详情")
            .expect("有这条提及");
        let extraction = with_view(session, |view| document_extraction(view, DOC_A))
            .expect("抽取一节")
            .expect("有");

        assert_eq!(
            status.tasks,
            [clairmap_contracts::parse_cmd::TaskCount {
                state: "done".into(),
                count: 2
            }]
        );
        assert!(status.failures.is_empty());
        assert_eq!(
            status.mentions,
            [
                clairmap_contracts::extract_cmd::TypeCount {
                    entity_type: EntityType::Credential,
                    count: 2
                },
                clairmap_contracts::extract_cmd::TypeCount {
                    entity_type: EntityType::Ip,
                    count: 2
                },
            ]
        );
        assert_eq!(status.flags.example, 2);
        assert_eq!((status.flags.partial, status.flags.unbound), (0, 0));
        assert_eq!(status.tags.len(), 1);
        assert_eq!(
            (status.tags[0].tag.as_str(), status.tags[0].count),
            ("pii", 2)
        );
        assert_eq!(status.documents_extracted, 2);
        assert_eq!(status.documents_stale, 0);
        assert_eq!(status.ruleset, hex_lower(&current));
        assert_eq!(
            (status.db_canon_v, status.db_ontology_revision),
            (Some(1), Some(1))
        );
        assert_eq!(status.yara_rules, 0);

        // 键集分页：每页两条，第二页从第一页的游标之后开始；最后一页没有游标。
        assert_eq!(page1.items.len(), 2);
        assert!(page1.next_cursor.is_some());
        assert_eq!(page2.items.len(), 2);
        assert!(page2.next_cursor.is_none());
        let mut ids: Vec<&str> = page1.items.iter().map(|row| row.id.as_str()).collect();
        ids.extend(page2.items.iter().map(|row| row.id.as_str()));
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), 4, "两页不重不漏");
        assert!(
            ids[..2]
                .iter()
                .all(|id| page1.items.iter().any(|row| row.id == *id))
        );
        assert!(
            page2.items.iter().all(|row| row.document_id == DOC_B),
            "第二页是另一份文档"
        );

        // 详情（遮挡模式）：秘密类型的原文与规范值整值遮挡，同区间的其他候选照常列出。
        assert!(detail.masked);
        assert_eq!(detail.mention.entity_type, EntityType::Ip);
        assert_eq!(detail.mention.raw, "192.0.2.1 192.0.2.2");
        assert_eq!(detail.candidates.len(), 1);
        assert_eq!(detail.candidates[0].entity_type, EntityType::Credential);
        assert_eq!(detail.candidates[0].raw, MENTION_MASK);
        assert_eq!(
            detail.candidates[0].normalized.as_deref(),
            Some(MENTION_MASK)
        );
        assert_eq!(detail.candidates[0].flags, [MentionFlag::Example]);
        // 不遮挡时原样给出。
        let plain = with_view(session, |view| mention_detail(view, &first_id, false))
            .expect("详情")
            .expect("有这条提及");
        assert!(!plain.masked);
        assert_eq!(plain.candidates[0].raw, "192.0.2.1 192.0.2.2");

        assert_eq!(extraction.state.as_deref(), Some("done"));
        assert_eq!(
            extraction.ruleset.as_deref(),
            Some(hex_lower(&current).as_str())
        );
        assert_eq!(extraction.mentions.len(), 2);
        assert_eq!(extraction.tags, ["pii"]);
        assert_eq!(extraction.flags.example, 1);
        assert!(!extraction.truncated && !extraction.classified);
        assert!(
            with_view(session, |view| document_extraction(view, DOC_NONE))
                .expect("抽取一节")
                .is_none()
        );

        // 筛选：按类型、按保留标记、按规则；坏游标被拒绝。
        let filtered = |params: MentionListParams| page(params, false);
        assert_eq!(
            filtered(MentionListParams {
                entity_type: Some(EntityType::Credential),
                ..Default::default()
            })
            .items
            .len(),
            2
        );
        assert_eq!(
            filtered(MentionListParams {
                flag: Some(MentionFlag::Example),
                ..Default::default()
            })
            .items
            .len(),
            2
        );
        assert_eq!(
            filtered(MentionListParams {
                rule: Some("test.fake/ip".into()),
                ..Default::default()
            })
            .items
            .len(),
            2
        );
        assert_eq!(
            filtered(MentionListParams {
                doc: Some(DOC_B.into()),
                ..Default::default()
            })
            .items
            .len(),
            2
        );
        assert!(
            with_view(session, |view| {
                mention_page(
                    view,
                    &MentionListParams {
                        cursor: Some("zz".into()),
                        ..MentionListParams::default()
                    },
                    false,
                )
            })
            .is_err(),
            "坏游标被拒绝"
        );

        // 换指纹重抽一份：`extract status` 报出“按旧规则集抽取”的文档数。
        run(
            session,
            &FakeBackend::new(1, whole_block("test.fake/ip", 0.5)),
            &request(ExtractScope::Document(DOC_B.to_string())),
        );
        let after = match session.db.read(|view| {
            Ok(project
                .runtime
                .global
                .read(|global| crate::modules::extract::status(view, global)))
        }) {
            Ok(Ok(status)) => status,
            other => panic!("状态读不出来：{other:?}"),
        };
        assert_eq!(after.documents_stale, 1);
        assert_eq!(after.mentions.len(), 2, "重抽后类型计数不变");
    }

    /// 审计 detail 的按类型键 `type_<代码>` 与实体类型的序列化代码一一对应（新增类型漏登记时这里失败）。
    // REQ: LOG-004
    #[test]
    fn log_004_type_keys_match_the_serialized_codes() {
        for entity_type in EntityType::ALL {
            let code = enum_text(&entity_type).expect("类型代码");
            assert_eq!(
                type_key(&code),
                Some(format!("type_{code}").as_str()),
                "{code}"
            );
            assert_eq!(type_key("no_such_type"), None);
        }
    }

    /// V3：单写事务 5 万行的耗时与库增长（每条提及的平均字节）。默认不跑：`cargo test -p clairmap-core \
    /// v3_bulk_write -- --ignored --nocapture`。
    #[test]
    #[ignore = "V3 的手工测量"]
    fn v3_bulk_write_50k_rows_in_one_transaction() {
        let project = TestProject::new();
        let session = &project.session;
        commit_ir(session, DOC_A, 0, blocks(DOC_A, &["192.0.2.1"]), Vec::new());
        let block_id = block(0, "192.0.2.1").id;
        let candidates: Vec<_> = (0..50_000_u32)
            .map(|index| {
                let value = format!("192.0.2.{}", index % 250);
                let mut mention = fake::mention(
                    &block_id,
                    Span {
                        start: index % 9,
                        end: index % 9 + 9,
                    },
                    Vec::new(),
                    EntityType::Ip,
                    &value,
                    Some(&value),
                    "test.fake/ip",
                    0.5,
                );
                mention.id = fake::mention_id(
                    &block_id,
                    Span {
                        start: index,
                        end: index + 1,
                    },
                    &[],
                    EntityType::Ip,
                );
                mention
            })
            .collect();
        // 库增长按主库文件的大小量（读视图的授权规则不让查 PRAGMA）：量之前先把 WAL 并入主文件。
        let file_bytes = || {
            std::fs::metadata(session.db.path())
                .map(|meta| meta.len() as i64)
                .expect("库文件大小")
        };
        session.db.checkpoint_for_tests();
        let before = file_bytes();
        let started = Instant::now();
        let delta = write_tx(session, |tx| store::write_mentions(tx, DOC_A, &candidates));
        let elapsed = started.elapsed();
        session.db.checkpoint_for_tests();
        let after = file_bytes();
        println!(
            "V3: 50000 行单事务 {:?}，库增长 {} 字节（每条 {} 字节）",
            elapsed,
            after - before,
            (after - before) / 50_000
        );
        assert_eq!(delta.inserted, 50_000);
        // 第二次同样 5 万行（全部命中已有行、不变）：只读已有行与比较的耗时。
        let started = Instant::now();
        let again = write_tx(session, |tx| store::write_mentions(tx, DOC_A, &candidates));
        println!("V3: 同样 5 万行重写（无变化）{:?}", started.elapsed());
        assert_eq!((again.inserted, again.updated), (0, 0));
    }

    /// 当前进程的常驻集字节数（Linux 的 `/proc/self/statm` 第二项 × 4 KiB；读不到时为 0）。
    fn resident_bytes() -> u64 {
        let Ok(text) = std::fs::read_to_string("/proc/self/statm") else {
            return 0;
        };
        text.split_whitespace()
            .nth(1)
            .and_then(|pages| pages.parse::<u64>().ok())
            .map_or(0, |pages| pages * 4096)
    }

    /// V5：两个匹配线程同时跑时的峰值常驻内存（每 2 毫秒采样一次）。两份文档各 16 MiB 文本（64 块 × 256 KiB），
    /// 每页至多 8 MiB，线程各持一页。默认不跑：`cargo test -p clairmap-core v5_two_match -- --ignored --nocapture`。
    #[test]
    #[ignore = "V5 的手工测量"]
    fn v5_two_match_threads_peak_memory() {
        const BLOCK_BYTES: usize = 256 << 10;
        const BLOCKS: u32 = 64;
        let project = TestProject::new();
        let session = &project.session;
        let text = "a".repeat(BLOCK_BYTES);
        for document_id in [DOC_A, DOC_B] {
            let many: Vec<AcceptedBlock> = (0..BLOCKS)
                .map(|index| block_in(document_id, index, &text))
                .collect();
            commit_ir(session, document_id, 0, many, Vec::new());
        }
        drop(text);
        // 不产候选的脚本：量到的只有分页读出的 IR 文本与各线程自己的读连接。
        let backend = FakeBackend::new(1, |_, _| FakeReply::default());
        let measure = |threads: u32| {
            let mut request = request(ExtractScope::All);
            request.threads = threads;
            let baseline = resident_bytes();
            let stop = Arc::new(AtomicBool::new(false));
            let peak = Arc::new(AtomicUsize::new(0));
            let sampler = std::thread::spawn({
                let stop = Arc::clone(&stop);
                let peak = Arc::clone(&peak);
                move || {
                    while !stop.load(Ordering::Relaxed) {
                        peak.fetch_max(resident_bytes() as usize, Ordering::Relaxed);
                        std::thread::sleep(Duration::from_millis(2));
                    }
                }
            });
            let started = Instant::now();
            let summary = run(session, &backend, &request);
            let elapsed = started.elapsed();
            stop.store(true, Ordering::Relaxed);
            sampler.join().expect("采样线程");
            let peak = peak.load(Ordering::Relaxed) as u64;
            println!(
                "V5: {threads} 个匹配线程，{} 份文档，{:?}：基线 {} MiB，峰值 {} MiB，增量 {} MiB",
                summary.done,
                elapsed,
                baseline >> 20,
                peak >> 20,
                peak.saturating_sub(baseline) >> 20
            );
            assert_eq!(summary.done, 2);
        };
        measure(1);
        measure(2);
        // 每块一条带原文的候选（每份文档 16 MiB 候选）：候选本身也占内存。
        let carrying = FakeBackend::new(1, whole_block("test.fake/ip", 0.5));
        let baseline = resident_bytes();
        let mut request = request(ExtractScope::All);
        request.threads = 2;
        let summary = run(session, &carrying, &request);
        let after = resident_bytes();
        println!(
            "V5: 2 个匹配线程、每块一条带原文的候选：{} 份文档，结束后常驻 {} MiB（基线 {} MiB）",
            summary.done,
            after >> 20,
            baseline >> 20
        );
    }
}
