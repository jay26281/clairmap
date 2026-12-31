//! 后台流水线：原模块拥有队列、事务和审计，这里只查询和调度各段。

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::modules::project::ProjectState;
use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::config::SandboxConfig;
use clairmap_contracts::entity::ProjectionReason;
use clairmap_contracts::extract_cmd::{ClassifySummary, ExtractSummary, ExtractTrigger};
use clairmap_contracts::parse_cmd::ParseSummary;
use clairmap_contracts::pipeline::*;
use clairmap_contracts::search::{IndexMode, IndexState};
use clairmap_contracts::system::MinLevelSource;
use serde_json::json;

use super::{
    ArgSpec, CommandError, CommandSpec, Effect, Example, Group, PROJECT_ARG, ProgressEvent,
    ProgressPhase, Reply, Scope, extract, parse, search,
};
use crate::Engine;
use crate::infra::db::{DbError, Query, SqlError, SqlErrorKind};
use crate::infra::jobs::{self, JobKind};
use crate::modules::{
    extract as ext, graph, llm, navigation, parse as prs, project, rsk, search as sch,
};
use crate::risk_read::{LoadedRiskRules, RiskRules};
use crate::runtime::Runtime;

mod failure;
mod preparation;
mod status;
pub(super) use status::{advise_reextract, reextract, sandbox_blocked, upstream_failed};

use failure::{failures, retry};
use status::{describe, snapshot, status, worker_available};

pub(super) const GROUPS: &[Group] = &[Group {
    name: "pipeline",
    summary: "后台流水线：查看进度、推进、检查和重排失败项",
}];

const IMPLEMENTED_SEGMENTS: [PipelineSegment; 6] = PipelineSegment::ALL;

const SEGMENTS: &[&str] = &["parse", "extract", "graph", "risk", "index", "llm"];
const SEGMENT: ArgSpec = ArgSpec::option("segment", "段", "流水线段").choices(SEGMENTS);
const REASON: ArgSpec = ArgSpec::option("reason", "代码", "只选指定的失败原因，可重复").many();
pub(super) const UNTIL_ARG: ArgSpec =
    ArgSpec::option("until", "段", "推进到指定段为止（缺省 index），none 只登记")
        .choices(&["none", "parse", "extract", "graph", "risk", "index", "all"]);
pub(super) const ACTIONS: &[AuditAction] = &[
    AuditAction::Parse,
    AuditAction::Extract,
    AuditAction::PasswordAdd,
    AuditAction::GraphProject,
    AuditAction::RiskAnalyze,
    AuditAction::SearchIndex,
    AuditAction::LlmQueueChange,
    AuditAction::LlmCall,
    AuditAction::LlmDispatch,
];
const PROJECT_ARGS: &[ArgSpec] = &[PROJECT_ARG];
const RUN_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    SEGMENT.many(),
    ArgSpec::option(
        "budget_secs",
        "秒",
        "做事的时间，缺省跑到追平；总用时大约再加上查状态的时间",
    )
    .integer(),
];
const FAILURE_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    SEGMENT.required(),
    REASON,
    ArgSpec::option("limit", "条数", "每页条数，缺省 50").integer(),
    ArgSpec::option("cursor", "游标", "上一页返回的游标"),
];
const RETRY_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    SEGMENT.required(),
    REASON,
    ArgSpec::option("doc", "资料", "资料 ID 或前缀，可重复").many(),
    ArgSpec::flag("all", "本段全部失败项"),
];

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "pipeline.status",
            "查看各段进度、失败和等待条件",
            |engine, params| status(engine, params).map(Reply::ok),
        )
        .mcp("job_status")
        .scope(Scope::Project)
        .args(PROJECT_ARGS)
        .overview(8)
        .examples(&[Example {
            note: "查看当前项目",
            command: "clairmap pipeline status",
        }]),
        CommandSpec::engine(
            "pipeline.run",
            "分批推进已登记的流水线待办",
            |engine, params| run(engine, params).map(Reply::ok),
        )
        .scope(Scope::Project)
        .args(RUN_ARGS)
        .effect(Effect::Write)
        .audit(ACTIONS)
        .overview(9)
        .needs_state()
        .sample(sample_run)
        .examples(&[Example {
            note: "用十分钟补建索引",
            command: "clairmap pipeline run --segment index --budget-secs 600",
        }]),
        CommandSpec::engine(
            "pipeline.failures",
            "按段查看失败项",
            |engine, params| failures(engine, params).map(Reply::ok),
        )
        .scope(Scope::Project)
        .args(FAILURE_ARGS)
        .examples(&[Example {
            note: "查看解析失败",
            command: "clairmap pipeline failures --segment parse",
        }])
        .sample(|_, _| json!({"segment":"parse"})),
        CommandSpec::engine("pipeline.retry", "重排失败项，立即返回", retry)
            .scope(Scope::Project)
            .args(RETRY_ARGS)
            .effect(Effect::Write)
            .audit(ACTIONS)
            .needs_state()
            .examples(&[Example {
                note: "重排所有解析失败的资料",
                command: "clairmap pipeline retry --segment parse --all",
            }])
            .sample(sample_retry),
    ]
}

fn sample_work(engine: &Engine, scratch: &std::path::Path) -> String {
    let file = scratch.join("pipeline-sample.txt");
    std::fs::write(&file, "测试样本·虚拟数据").expect("写示例文件");
    let result = engine
        .run_command("import", json!({"paths":[file], "until":"none"}))
        .expect("登记示例资料");
    result.data["items"][0]["document_id"]
        .as_str()
        .expect("示例资料 ID")
        .to_owned()
}

fn sample_run(engine: &Engine, scratch: &std::path::Path) -> serde_json::Value {
    sample_work(engine, scratch);
    json!({"segment":["index"]})
}

#[cfg(any(test, feature = "test-support"))]
fn sample_retry(engine: &Engine, scratch: &std::path::Path) -> serde_json::Value {
    let document = sample_work(engine, scratch);
    let (_, session) = super::ingest::read_session(engine, None).expect("示例项目");
    session
        .db
        .write(
            crate::infra::db::OpSpec::new(AuditAction::SearchIndex, session.via),
            |tx| sch::fail_pipeline_fixture(tx, &document),
        )
        .expect("登记示例失败");
    json!({"segment":"index","all":true})
}

#[cfg(not(any(test, feature = "test-support")))]
fn sample_retry(_engine: &Engine, _scratch: &std::path::Path) -> serde_json::Value {
    serde_json::Value::Null
}

fn db_error(error: DbError) -> CommandError {
    search::fixed_error(error)
}

fn action(segment: PipelineSegment) -> AuditAction {
    match segment {
        PipelineSegment::Parse => AuditAction::Parse,
        PipelineSegment::Graph => AuditAction::GraphProject,
        PipelineSegment::Risk => AuditAction::RiskAnalyze,
        PipelineSegment::Index => AuditAction::SearchIndex,
        PipelineSegment::Llm => AuditAction::LlmQueueChange,
        _ => AuditAction::Extract,
    }
}

fn kinds(segment: PipelineSegment) -> &'static [JobKind] {
    match segment {
        PipelineSegment::Parse => &[JobKind::Parse],
        PipelineSegment::Extract => &[JobKind::Extract, JobKind::Classify],
        _ => &[],
    }
}

fn enabled(segment: PipelineSegment, archived: bool) -> bool {
    segment == PipelineSegment::Index || !archived
}

fn table(view: &Query<'_>, name: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=?1 AND type='table')",
        &[name.into()],
    )? != 0)
}

#[derive(Default)]
pub(crate) struct Rates {
    samples: MutexRates,
    preparation: preparation::Cache,
    active: std::sync::Mutex<BTreeMap<(String, PipelineSegment), usize>>,
    next_batch: AtomicUsize,
}

struct ActiveBatch<'a> {
    rates: &'a Rates,
    key: (String, PipelineSegment),
}

impl Drop for ActiveBatch<'_> {
    fn drop(&mut self) {
        let mut active = self
            .rates
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let std::collections::btree_map::Entry::Occupied(mut entry) =
            active.entry(self.key.clone())
        {
            *entry.get_mut() -= 1;
            if *entry.get() == 0 {
                entry.remove();
            }
        }
    }
}
type MutexRates =
    std::sync::Mutex<BTreeMap<(String, PipelineSegment), VecDeque<(Instant, Duration, u64)>>>;

impl Engine {
    fn start_pipeline_batch(&self, project: &str, segment: PipelineSegment) -> ActiveBatch<'_> {
        let rates = &self.pipeline_rates;
        let key = (project.to_owned(), segment);
        *rates
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(key.clone())
            .or_default() += 1;
        ActiveBatch { rates, key }
    }

    fn pipeline_active(&self, project: &str, segment: PipelineSegment) -> bool {
        self.pipeline_rates
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(&(project.to_owned(), segment))
    }

    fn record_pipeline_rate(
        &self,
        project: &str,
        segment: PipelineSegment,
        start: Instant,
        count: u64,
    ) {
        let mut rates = self
            .pipeline_rates
            .samples
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        rates.retain(|_, samples| {
            samples.retain(|(at, _, _)| at.elapsed() < Duration::from_secs(300));
            !samples.is_empty()
        });
        if count != 0 {
            rates
                .entry((project.to_string(), segment))
                .or_default()
                .push_back((Instant::now(), start.elapsed(), count));
        }
    }

    fn pipeline_rate(&self, project: &str, segment: PipelineSegment) -> Option<f64> {
        let rates = self
            .pipeline_rates
            .samples
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (count, elapsed) = rates
            .get(&(project.to_string(), segment))?
            .iter()
            .filter(|(at, _, _)| at.elapsed() < Duration::from_secs(300))
            .fold((0_u64, 0.0), |(n, secs), (_, duration, count)| {
                (n + count, secs + duration.as_secs_f64())
            });
        (elapsed > 0.0).then_some(count as f64 * 60.0 / elapsed)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Followup {
    pub until: PipelineUntil,
    pub trigger: prs::Trigger,
    pub no_ocr: bool,
    pub parse_limit: Option<u64>,
}

impl Followup {
    fn segments(&self) -> &[PipelineSegment] {
        use PipelineSegment::*;
        match self.until {
            PipelineUntil::None => &[],
            PipelineUntil::Parse => &[Parse],
            PipelineUntil::Extract => &[Parse, Extract],
            PipelineUntil::Graph => &[Parse, Extract, Graph],
            PipelineUntil::Risk => &[Parse, Extract, Graph, Risk],
            PipelineUntil::All => &IMPLEMENTED_SEGMENTS,
            _ => &[Parse, Extract, Graph, Risk, Index],
        }
    }
}

pub(super) struct ResultData {
    pub run: PipelineRun,
    pub parse: Option<ParseSummary>,
    pub parse_error: Option<prs::ParseError>,
    /// 结尾算状态用了多久。
    closing: Duration,
    /// 结尾的状态没算：前台在等，先让出来。
    unsettled: bool,
}

fn result_of(status: PipelineStatus) -> PipelineRun {
    PipelineRun {
        segments: status
            .segments
            .into_iter()
            .map(|s| SegmentRun {
                segment: s.segment,
                processed: 0,
                failed: 0,
                remaining: s.pending,
                state: s.state,
                waiting: s.waiting,
                op_id: None,
                count_only: Vec::new(),
                blocked: None,
            })
            .collect(),
        caught_up: status.caught_up,
        reextract: status.reextract,
        reparse_changed: status.reparse_changed,
        unpublished: status.unpublished,
        ocr_skipped: status.ocr_skipped,
        partly_read: status.partly_read,
        not_read: status.not_read,
        budget_reached: false,
        status_secs: None,
        yielded: false,
        interrupted: false,
        registered_loss: None,
    }
}

/// 状态还没算完就让行：什么也没做，各段都按还有活报，不说追平。
fn gave_way() -> PipelineRun {
    PipelineRun {
        segments: IMPLEMENTED_SEGMENTS.map(untouched).into(),
        caught_up: false,
        reextract: None,
        reparse_changed: None,
        unpublished: None,
        ocr_skipped: None,
        partly_read: None,
        not_read: None,
        budget_reached: false,
        status_secs: None,
        yielded: true,
        interrupted: false,
        registered_loss: None,
    }
}

/// 结尾没算状态。没动过的段照开头的状态报。动过的段，剩余报做完手上那一批时的数，在等什么仍照开头的报。
/// 前面的段刚做成过，后面没动过的段多半又有了活，不报空闲。
fn carry(rows: &mut [SegmentRun], opening: Vec<SegmentStatus>) {
    let mut fed = false;
    for (row, before) in rows.iter_mut().zip(opening) {
        let moved = row.processed != 0;
        if row.processed == 0 && row.remaining == 0 {
            row.remaining = before.pending;
            if row.state != SegmentState::WaitingLock {
                row.state = before.state;
            }
        } else if row.state == SegmentState::Idle {
            if row.remaining != 0 {
                row.state = SegmentState::Queued;
            } else if !before.waiting.is_empty() {
                row.state = SegmentState::Waiting;
            }
        }
        if fed && !moved && row.state == SegmentState::Idle {
            row.state = SegmentState::Queued;
        }
        fed |= moved;
        row.waiting = before.waiting;
    }
}

/// 没算的状态：不列各段，也不说追平。
fn unknown() -> PipelineStatus {
    PipelineStatus {
        caught_up: false,
        segments: Vec::new(),
        unfinished: None,
        cleaning: false,
        archived_unfinished: false,
        reextract: None,
        reparse_changed: None,
        unpublished: None,
        ocr_skipped: None,
        partly_read: None,
        not_read: None,
    }
}

fn untouched(segment: PipelineSegment) -> SegmentRun {
    SegmentRun {
        segment,
        processed: 0,
        failed: 0,
        remaining: 0,
        state: SegmentState::Queued,
        op_id: None,
        waiting: Vec::new(),
        count_only: Vec::new(),
        blocked: None,
    }
}

fn run(engine: &Engine, params: PipelineRunParams) -> Result<PipelineRun, CommandError> {
    let (project, run) = run_project(engine, params)?;
    if let Some(hint) = &run.reextract {
        advise_reextract(engine, &project, hint);
    }
    Ok(run)
}

fn run_project(
    engine: &Engine,
    params: PipelineRunParams,
) -> Result<(String, PipelineRun), CommandError> {
    if params.budget_secs == Some(0) || params.segment.len() > PipelineSegment::ALL.len() {
        return Err(CommandError::usage("预算须为正数，最多选 6 个段"));
    }
    if !crate::runtime::data_present(&engine.locations()?.data_dir.path) {
        engine.runtime()?;
    }
    let selected = if params.segment.is_empty() {
        &IMPLEMENTED_SEGMENTS
    } else {
        params.segment.as_slice()
    };
    let (project_id, initial) = snapshot(
        engine,
        params.project.as_deref(),
        true,
        &|| engine.pipeline_should_yield(),
        engine.pipeline_yield.as_ref(),
    )?;
    let Some(initial) = initial else {
        return Ok((project_id, gave_way()));
    };
    let opening = initial.took;
    #[cfg(test)]
    let opening = {
        std::thread::sleep(TEST_OPENING.get());
        opening + TEST_OPENING.get()
    };
    let can_work = initial.status.segments.iter().any(|s| {
        selected.contains(&s.segment)
            && (s.pending != 0
                || s.running != 0
                || s.summary_pending == Some(true)
                || (s.segment == PipelineSegment::Risk && s.state == SegmentState::Queued)
                // 上次停在模型服务用不了上：再跑就先测一次，通了接着做。
                || s.waiting
                    .iter()
                    .any(|wait| wait.condition == WaitCondition::LlmStopped))
    }) || (initial.index_scanning && selected.contains(&PipelineSegment::Index));
    // 预算从这里起算。旧项目上算一遍状态可能就要几十秒，算进去的话，每次都是一份没做就到点。
    let deadline = params
        .budget_secs
        .map(|n| Instant::now() + Duration::from_secs(u64::from(n)));
    let interrupted = || {
        engine
            .interrupt()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    };
    let budget_reached = || deadline.is_some_and(|at| Instant::now() >= at);
    if !can_work || interrupted() || engine.pipeline_should_yield() {
        let mut result = result_of(initial.status);
        result.interrupted = interrupted();
        result.yielded = engine.pipeline_should_yield();
        return Ok((project_id, result));
    }
    let runtime = engine.runtime()?;
    let env = runtime.project_env();
    let session = if deadline.is_some() || engine.pipeline_yield.is_some() {
        project::open_session_for_pipeline(&env, &project_id)
    } else {
        project::open_session_for_read(&env, &project_id)
    };
    let session = match session {
        Ok(session) => session,
        Err(project::ProjectError::Db(error)) if busy(&error) => {
            let mut result = result_of(initial.status);
            for row in &mut result.segments {
                if selected.contains(&row.segment)
                    && matches!(row.state, SegmentState::Queued | SegmentState::Running)
                {
                    row.state = SegmentState::WaitingLock;
                }
            }
            result.interrupted = interrupted();
            result.yielded = engine.pipeline_should_yield();
            result.budget_reached = budget_reached();
            return Ok((project_id, result));
        }
        Err(error) => return Err(super::project::command_error(error)),
    };
    // 大项目光打开就要半秒多，打开以后再问一次。
    if engine.pipeline_should_yield() {
        let mut result = result_of(initial.status);
        result.yielded = true;
        return Ok((project_id, result));
    }
    let follow = Followup {
        until: PipelineUntil::Index,
        trigger: prs::Trigger::Manual,
        no_ocr: false,
        parse_limit: None,
    };
    let mut result = drive(
        engine, &runtime, &session, selected, &follow, deadline, true,
    )?;
    if result.unsettled {
        carry(&mut result.run.segments, initial.status.segments);
    }
    let status = opening + result.closing;
    if deadline.is_some() && status >= NOTED_STATUS {
        result.run.status_secs = Some(status.as_secs());
    }
    Ok((project_id, result.run))
}

pub(super) fn follow(
    engine: &Engine,
    runtime: &Runtime,
    session: &project::ProjectSession,
    params: &Followup,
) -> Result<ResultData, CommandError> {
    let mut result = drive(
        engine,
        runtime,
        session,
        params.segments(),
        params,
        None,
        false,
    )?;
    let mut notices = Vec::new();
    let resume = Followup {
        trigger: prs::Trigger::Password,
        parse_limit: None,
        ..*params
    };
    loop {
        let blocked = result.parse.as_ref().map_or(0, |summary| summary.blocked);
        if blocked == 0
            || result.run.interrupted
            || result.run.yielded
            || result.parse_error.is_some()
            || !parse::offer_password(engine, session, blocked, &mut notices)
        {
            break;
        }
        let later = drive(
            engine,
            runtime,
            session,
            resume.segments(),
            &resume,
            None,
            false,
        )?;
        let mut combined = later.run;
        for (row, previous) in combined.segments.iter_mut().zip(result.run.segments) {
            row.processed += previous.processed;
            row.failed += previous.failed;
            row.op_id = row.op_id.take().or(previous.op_id);
        }
        combined.registered_loss =
            super::registered::merge(result.run.registered_loss.take(), combined.registered_loss);
        result.run = combined;
        if let Some(mut summary) = later.parse {
            let extract = summary.extract.take();
            parse::accumulate_pipeline_summary(&mut result.parse, summary);
            if let Some(total) = &mut result.parse {
                total.extract = parse::merge_extract(total.extract.take(), extract);
            }
        } else if let Some(summary) = &mut result.parse {
            summary.blocked = 0;
        }
        result.parse_error = later.parse_error;
    }
    engine.push_notices(notices);
    Ok(result)
}

fn busy(error: &DbError) -> bool {
    matches!(error, DbError::OpConflict | DbError::Busy { .. })
        || matches!(error, DbError::Sql(sql) if sql.kind() == SqlErrorKind::Busy)
}

enum Batch {
    Empty,
    Locked,
    Waiting,
    Preparing,
    Parsed(prs::ParseOutcome),
    Summarized(u64),
    /// 数了一片全项目总数。
    TotalsCounted,
    /// 总数该算了，但先让别的段做完。
    TotalsDeferred,
    /// 补了一份图谱的规则证明。
    RulesCertified,
    Analyzed(u64, u64),
    ParseError(prs::ParseError),
    Extracted(ExtractSummary, u64),
    Projected(graph::GraphMaintenance),
    Risk {
        result: clairmap_contracts::finding::FindingRun,
        previous_failures: u64,
        queue_advanced: bool,
    },
    Indexed(clairmap_contracts::search::IndexRun),
}

struct DriveContext<'a> {
    engine: &'a Engine,
    runtime: &'a Runtime,
    session: &'a project::ProjectSession,
    sandbox: OnceCell<(SandboxConfig, MinLevelSource)>,
    cooperative: bool,
    /// 带预算或会让行的调用，例如桌面后台。
    bounded: bool,
    risk_rules: LoadedRiskRules,
    wait_for_risk_batch: bool,
    /// 别的段都没有活了才数全项目总数，新资料的风险不被它拖慢。
    count_totals: bool,
}

impl DriveContext<'_> {
    fn sandbox_config(&self) -> &(SandboxConfig, MinLevelSource) {
        self.sandbox
            .get_or_init(|| parse::sandbox_config(self.engine, self.runtime))
    }
}

fn active_guard(
    context: &DriveContext<'_>,
) -> Result<Option<project::LifecycleLock>, CommandError> {
    let runtime = context.runtime;
    let Some(lock) = project::LifecycleLock::try_acquire(&runtime.locations.data_dir.path)
        .map_err(super::project::command_error)?
    else {
        return Ok(None);
    };
    let state = project::registry_state(&runtime.project_env(), &context.session.id)
        .map_err(super::project::command_error)?;
    Ok((state == ProjectState::Active).then_some(lock))
}

pub(super) fn configured_model(
    engine: &Engine,
    runtime: &Runtime,
    session: &project::ProjectSession,
) -> Result<Result<llm::run::PipelineModel, WaitCondition>, CommandError> {
    let enabled = crate::commands::ingest::write_config(engine, runtime, &session.id)?
        .pipeline
        .llm_auto;
    runtime
        .global
        .read(|v| llm::run::pipeline_model(v, enabled))
        .map_err(db_error)
}

pub(super) fn publish_model(
    tx: &mut crate::infra::db::Tx<'_>,
    event: ext::FactCommit<'_>,
) -> Result<(), SqlError> {
    let document = event.document;
    graph::invalidate_document(tx, event)?;
    navigation::refresh(tx, document, false)
}

fn backfill_navigation(context: &DriveContext<'_>) -> Result<Batch, CommandError> {
    let session = context.session;
    if !session.db.read(navigation::incomplete).map_err(db_error)? {
        return Ok(Batch::Empty);
    }
    if !session
        .db
        .live_op_targets(AuditAction::Extract)
        .map_err(db_error)?
        .is_empty()
    {
        return Ok(Batch::Locked);
    }
    let Some(_lock) = active_guard(context)? else {
        return Ok(Batch::Locked);
    };
    match session.db.write(
        crate::infra::db::OpSpec::new(AuditAction::Extract, session.via)
            .target(&session.id)
            .detail(crate::infra::db::AuditDetail::new().label("op", "navigation_summary")),
        navigation::backfill,
    ) {
        Ok(count) => Ok(Batch::Summarized(count)),
        Err(error) => {
            let error = DbError::from(error);
            if busy(&error) {
                Ok(Batch::Locked)
            } else {
                Err(db_error(error))
            }
        }
    }
}

fn batch(
    context: &DriveContext<'_>,
    segment: PipelineSegment,
    params: &Followup,
    parse_limit: u64,
    parse_batch: Option<prs::ParseSlice<'_>>,
    slice_end: Instant,
    stop: &dyn Fn() -> bool,
) -> Result<Batch, CommandError> {
    let DriveContext {
        engine,
        runtime,
        session,
        ..
    } = *context;
    let failure = |error| {
        if busy(&error) {
            Ok(Batch::Locked)
        } else {
            Err(db_error(error))
        }
    };
    match segment {
        PipelineSegment::Parse => {
            if session.db.read(jobs::queued_count).map_err(db_error)? == 0 {
                return Ok(Batch::Empty);
            }
            if !session
                .db
                .live_op_targets(AuditAction::Parse)
                .map_err(db_error)?
                .is_empty()
            {
                return Ok(Batch::Locked);
            }
            match parse::parse_batch(
                engine,
                session,
                params.trigger,
                Some(parse_limit),
                params.no_ocr,
                (&context.sandbox_config().0, context.sandbox_config().1),
                parse_batch,
            ) {
                Ok(result) => Ok(Batch::Parsed(result)),
                Err(prs::ParseError::Conflict | prs::ParseError::Busy) => Ok(Batch::Locked),
                Err(error) => Ok(Batch::ParseError(error)),
            }
        }
        PipelineSegment::Extract => {
            if session
                .db
                .read(jobs::changed_extract_waiting)
                .map_err(db_error)?
            {
                let Some(_lock) = active_guard(context)? else {
                    return Ok(Batch::Locked);
                };
                #[cfg(test)]
                crate::runtime::test_support::reparse_kill_checkpoint("before_release");
                if let Err(error) = session.db.write(
                    crate::infra::db::OpSpec::new(AuditAction::Extract, session.via)
                        .target(session.id.clone()),
                    jobs::release_changed_extract,
                ) {
                    return failure(match error {
                        crate::infra::db::WriteError::Db(error) => error,
                        crate::infra::db::WriteError::Op(error) => error.into(),
                        crate::infra::db::WriteError::Audit(error)
                        | crate::infra::db::WriteError::OpAndAudit { audit: error, .. } => {
                            DbError::Audit(error)
                        }
                    });
                }
                #[cfg(test)]
                crate::runtime::test_support::reparse_kill_checkpoint("after_release");
            }
            if session
                .db
                .read(|view| parse::auto_extract_due(view, true))
                .map_err(db_error)?
                == 0
            {
                return backfill_navigation(context);
            }
            let sandbox = parse::sandbox_env_with(runtime, context.sandbox_config().0.clone());
            let with_sandbox = sandbox.is_some();
            let queued = session
                .db
                .read(|v| parse::auto_extract_due(v, with_sandbox))
                .map_err(db_error)?;
            if queued == 0 {
                return backfill_navigation(context);
            }
            if !session
                .db
                .live_op_targets(AuditAction::Extract)
                .map_err(db_error)?
                .is_empty()
            {
                return Ok(Batch::Locked);
            }
            let changed = session
                .db
                .read(jobs::changed_extract_queued)
                .map_err(db_error)?;
            let prepared = if context.cooperative && !changed {
                let Some(rules) = engine.pipeline_rates.preparation.ready(context)? else {
                    return Ok(Batch::Preparing);
                };
                if stop() {
                    return Ok(Batch::Waiting);
                }
                Some(rules)
            } else {
                None
            };
            let Some(_lock) = active_guard(context)? else {
                return Ok(Batch::Locked);
            };
            let rules = if changed {
                extract::RuleInput::Options(extract::ruleset_options(runtime)?)
            } else {
                prepared.as_deref().map_or_else(
                    || extract::RuleInput::Options(Default::default()),
                    extract::RuleInput::Prepared,
                )
            };
            match extract::run_extract(
                engine,
                session,
                runtime,
                ExtractTrigger::Auto,
                ext::ExtractScope::Batch(slice_end.saturating_duration_since(Instant::now())),
                sandbox,
                rules,
            ) {
                Ok(result) => {
                    let remaining = session
                        .db
                        .read(|v| parse::auto_extract_due(v, with_sandbox))
                        .map_err(db_error)?;
                    Ok(Batch::Extracted(result, queued.saturating_sub(remaining)))
                }
                Err(ext::ExtractRunError::MetaNewer) => Ok(Batch::Extracted(
                    extract::unavailable_summary(
                        ExtractTrigger::Auto,
                        clairmap_contracts::extract_cmd::ExtractUnavailable::MetaNewer,
                    ),
                    0,
                )),
                Err(ext::ExtractRunError::Busy) => Ok(Batch::Locked),
                Err(ext::ExtractRunError::Store(error)) if busy(&error) => Ok(Batch::Locked),
                Err(error) => Err(extract::extract_failure(error)),
            }
        }
        PipelineSegment::Graph => {
            let projection_due = session.db.read(graph::pipeline_due).map_err(db_error)?;
            let (proof_due, summary_due) = runtime
                .global
                .read(|global| {
                    Ok(session.db.read(|view| {
                        let proof = graph::rule_proof_due(view, global)?;
                        let summary =
                            !projection_due && !proof && graph::summary_due(view, global)?;
                        Ok((proof, summary))
                    }))
                })
                .map_err(db_error)?
                .map_err(db_error)?;
            if !projection_due && !proof_due && !summary_due {
                return Ok(Batch::Empty);
            }
            if summary_due {
                if !context.count_totals {
                    return Ok(Batch::TotalsDeferred);
                }
                match session.db.read(graph::summary_timing).map_err(db_error)? {
                    graph::SummaryTiming::Now => {}
                    // 导入等命令自带的后续处理不为它多等，留给后台或下一次 `pipeline run`。
                    _ if params.trigger != prs::Trigger::Manual => return Ok(Batch::Empty),
                    graph::SummaryTiming::Settling => return Ok(Batch::Preparing),
                    graph::SummaryTiming::Long => {}
                }
            }
            let Some(_lock) = active_guard(context)? else {
                return Ok(Batch::Locked);
            };
            if proof_due && !projection_due {
                // 装配一套要一两秒，每片只做一份，做完即存。有资料待投影时由下面的维护补。
                return match graph::refresh_rule_proof_step(
                    &session.db,
                    &runtime.global,
                    session.via,
                    None,
                ) {
                    Ok(true) => Ok(Batch::RulesCertified),
                    Ok(false) => Ok(Batch::Empty),
                    Err(error) => failure(error),
                };
            }
            if summary_due {
                return match graph::summarize_batch(session, runtime, slice_end, stop) {
                    Ok(true) => Ok(Batch::TotalsCounted),
                    Ok(false) => Ok(Batch::Empty),
                    Err(error) => failure(error),
                };
            }
            match graph::maintain_batch(session, runtime, slice_end, stop) {
                Ok(r) if r.projection.reason == Some(ProjectionReason::Busy) => Ok(Batch::Locked),
                Ok(r) => Ok(Batch::Projected(r)),
                Err(e) => failure(e),
            }
        }
        PipelineSegment::Risk => {
            let (pending, failed) = session.db.read(rsk::queued).map_err(db_error)?;
            if pending == 0 || (context.wait_for_risk_batch && pending < RISK_CATCHUP_MIN_PENDING) {
                return Ok(Batch::Empty);
            }
            // 先装好规则再取全局锁。大词典要装几秒，拿着锁装，点确认和改设置都得等。
            runtime
                .global
                .read(|global| {
                    Ok(session.db.read(|view| {
                        RiskRules::load_again(global, view, &context.risk_rules).map(drop)
                    }))
                })
                .map_err(db_error)?
                .map_err(db_error)?;
            let Some(lock) = active_guard(context)? else {
                return Ok(Batch::Locked);
            };
            if stop() {
                return Ok(Batch::Waiting);
            }
            let interrupt = engine.interrupt();
            let batch_size = if context.bounded {
                BOUNDED_RISK_BATCH
            } else {
                RISK_BATCH
            };
            #[cfg(test)]
            let batch_size = TEST_RISK_BATCH.get().unwrap_or(batch_size);
            let result = rsk::run(
                session,
                &runtime.global,
                &runtime.client,
                rsk::RunOptions {
                    mode: clairmap_contracts::finding::RiskRunMode::Incremental,
                    budget: Some(slice_end.saturating_duration_since(Instant::now())),
                    interrupt: interrupt.as_deref(),
                    yield_now: &|| engine.pipeline_should_yield(),
                    pipeline_batch_size: Some(batch_size),
                    loaded: Some(&context.risk_rules),
                },
                lock,
            );
            match result {
                Ok(outcome) => {
                    let result = outcome.summary;
                    let queue_advanced = outcome.scan_advanced
                        || (result.documents == 0
                            && !result.yielded
                            && session.db.read(rsk::queued).map_err(db_error)?.0 < pending);
                    Ok(Batch::Risk {
                        result,
                        previous_failures: failed,
                        queue_advanced,
                    })
                }
                Err(rsk::Error::Busy) => Ok(Batch::Locked),
                Err(error) => Err(super::finding::error(error)),
            }
        }
        PipelineSegment::Index => {
            let Some(state) = session.db.read(sch::pipeline_due).map_err(db_error)? else {
                return Ok(Batch::Empty);
            };
            let Some((state_of_project, _reservation)) =
                project::try_reserve_pipeline_index(&runtime.project_env(), &session.id)
                    .map_err(super::project::command_error)?
            else {
                return Ok(Batch::Locked);
            };
            let mode = if state == IndexState::Incompatible {
                IndexMode::Rebuild
            } else {
                IndexMode::Continue
            };
            match sch::index_pipeline_batch(
                session,
                mode,
                state_of_project == ProjectState::Archived,
                slice_end,
                stop,
            ) {
                Ok(r) => Ok(Batch::Indexed(r)),
                Err(e) => failure(e),
            }
        }
        PipelineSegment::Llm => {
            let Ok(model) = configured_model(engine, runtime, session)? else {
                return Ok(Batch::Waiting);
            };
            let (paused, counts) = session
                .db
                .read(|view| llm::run::pipeline_status(view, Some(model.name())))
                .map_err(db_error)?;
            if paused
                || !counts
                    .iter()
                    .any(|(state, _, n)| *n != 0 && matches!(state.as_str(), "queued" | "running"))
            {
                return Ok(Batch::Empty);
            }
            for action in [AuditAction::QaTurn, AuditAction::LlmQueueChange] {
                if !session
                    .db
                    .live_op_targets(action)
                    .map_err(db_error)?
                    .is_empty()
                {
                    return Ok(Batch::Locked);
                }
            }
            let Some(_lock) = active_guard(context)? else {
                return Ok(Batch::Locked);
            };
            let progress = |p: llm::run::Progress| {
                engine.emit_progress(ProgressEvent::analyzing(
                    p.done,
                    p.total,
                    p.remaining_secs.unwrap_or(0),
                ));
            };
            let batch = llm::run::pipeline_batch(
                session,
                &runtime.global,
                model,
                &progress,
                &publish_model,
            )?;
            Ok(match batch {
                llm::run::PipelineBatch::Busy => Batch::Locked,
                llm::run::PipelineBatch::Stopped => Batch::Waiting,
                llm::run::PipelineBatch::Done(done, failed) => Batch::Analyzed(done, failed),
            })
        }
        _ => Ok(Batch::Waiting),
    }
}

/// 一次运行里至多补几份图谱的规则证明。有模型词表的项目一次要两份。
const MAX_RULE_CERTIFICATIONS: u32 = 8;
/// 图谱至多连着白跑几片。每片至少做一步，还白跑只能是一直和别的写入撞上。
const MAX_STALLED_SLICES: u32 = 3;
const PIPELINE_SLICE: Duration = Duration::from_secs(1);

#[cfg(test)]
thread_local! {
    static TEST_BUDGET_OVER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static TEST_SLICE: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
    static TEST_RISK_BATCH: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    static TEST_OPENING: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
    /// 本线程把状态从头算到尾的次数。
    static TEST_SETTLED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// 每次运行开头算状态那一步多花这么久。
#[cfg(test)]
fn with_slow_opening<T>(time: Duration, f: impl FnOnce() -> T) -> T {
    struct Reset(Duration);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_OPENING.set(self.0);
        }
    }
    let _reset = Reset(TEST_OPENING.replace(time));
    f()
}

/// 每片只试一批、每批只算几份，好在两批之间插进别的操作。
#[cfg(test)]
pub(crate) fn with_risk_batch<T>(size: u32, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<u32>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_RISK_BATCH.set(self.0);
        }
    }
    let _reset = Reset(TEST_RISK_BATCH.replace(Some(size)));
    with_expired_slices(f)
}

/// 运行期间调 [`end_test_budget`] 就算这次的总预算到点，不靠时钟。
#[cfg(test)]
pub(crate) fn with_test_budget<T>(f: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_BUDGET_OVER.set(false);
        }
    }
    let _reset = Reset;
    f()
}

#[cfg(test)]
pub(crate) fn end_test_budget() {
    TEST_BUDGET_OVER.set(true);
}

/// 每片都从一开始就到点，等于一台慢到什么都来不及做的机器。
#[cfg(test)]
pub(crate) fn with_expired_slices<T>(f: impl FnOnce() -> T) -> T {
    struct Reset(Option<Duration>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_SLICE.set(self.0);
        }
    }
    let _reset = Reset(TEST_SLICE.replace(Some(Duration::ZERO)));
    f()
}

fn slice_time() -> Duration {
    #[cfg(test)]
    if let Some(time) = TEST_SLICE.get() {
        return time;
    }
    PIPELINE_SLICE
}
/// 算状态用了这么久，回执里写出来，免得以为预算没起作用。
const NOTED_STATUS: Duration = Duration::from_secs(2);
const RISK_CATCHUP_MIN_PENDING: u64 = 64;
/// 前台不限时的运行一批算几份风险。再多，写入一批占着写锁会超过 1 秒。
const RISK_BATCH: u32 = 64;
/// 带预算或会让行的调用（桌面后台）一批算几份风险。叫停时这一批白算，所以比前台小。
/// 两种份数都不随快慢变。同一个值牵连的资料每批都要重读一遍，和这批几份几乎无关：
/// 越慢越少取，每份都付一次重读，只会更慢。
const BOUNDED_RISK_BATCH: u32 = 8;

/// 用整批耗时估算一秒能接续多少份资料。遇到慢批立即缩小，恢复时最多翻倍。
/// 时间到点和逐份让行仍由解析段检查，条数只用来限制需要收尾的任务。
fn parse_batch_size(previous: u64, maximum: u64, taken: u64, elapsed: Duration) -> u64 {
    if taken == 0 {
        return previous;
    }
    let estimated = u128::from(taken) * PIPELINE_SLICE.as_micros() / elapsed.as_micros().max(1);
    estimated.clamp(1, u128::from(maximum.min(previous.saturating_mul(2)))) as u64
}

/// 图谱连着白跑了几片。
#[derive(Default)]
struct Stalled(u32);

impl Stalled {
    /// 还有待办而到了点，要不要接着跑下一片。什么也没写下，是和别的写入撞上了，再试几片；
    /// 一直这样就停。中间写下过东西就重新数。
    fn go_on(&mut self, advanced: bool, expired: bool) -> bool {
        if advanced {
            self.0 = 0;
        } else if expired {
            self.0 += 1;
        }
        expired && self.0 <= MAX_STALLED_SLICES
    }
}

fn drive(
    engine: &Engine,
    runtime: &Runtime,
    session: &project::ProjectSession,
    selected: &[PipelineSegment],
    params: &Followup,
    deadline: Option<Instant>,
    time_parse: bool,
) -> Result<ResultData, CommandError> {
    let bounded = deadline.is_some() || engine.pipeline_yield.is_some();
    let stoppable = bounded || engine.interrupt().is_some();
    let sliced_parse = time_parse || stoppable;
    let mut context = DriveContext {
        engine,
        runtime,
        session,
        sandbox: OnceCell::new(),
        cooperative: stoppable,
        bounded,
        risk_rules: LoadedRiskRules::default(),
        wait_for_risk_batch: false,
        count_totals: false,
    };
    let env = runtime.project_env();
    let archived = project::registry_state(&env, &session.id)
        .map_err(super::project::command_error)?
        == ProjectState::Archived;
    let Some(before) =
        super::registered::Before::read_unless(session, &|| engine.pipeline_should_yield())
            .map_err(db_error)?
    else {
        return Ok(ResultData {
            run: gave_way(),
            parse: None,
            parse_error: None,
            closing: Duration::ZERO,
            unsettled: true,
        });
    };
    let mut results = IMPLEMENTED_SEGMENTS.map(|s| SegmentRun {
        state: SegmentState::Idle,
        ..untouched(s)
    });
    let mut parsed = None;
    let mut extracted = None;
    let mut parse_error = None;
    let mut taken = 0;
    let mut blocked = 0;
    let mut unworkable = None;
    let mut skipped = BTreeSet::new();
    let mut warned = false;
    let mut may_lose = false;
    let max_parse_batch = if bounded { 4 } else { 64 };
    let mut parse_batch_limit = max_parse_batch;

    let interrupted_now = || {
        engine
            .interrupt()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    };
    let budget_now = || {
        #[cfg(test)]
        if TEST_BUDGET_OVER.get() {
            return true;
        }
        deadline.is_some_and(|t| Instant::now() >= t)
    };
    // `pipeline run` 每次至少让各段轮到一回，再看预算：机器再忙，多跑几次也能做完。叫停与让行不等。
    // 模型一次可以跑几分钟，不在内；随手记之类自带的后续处理要快，也不在内。
    let mut guaranteed = deadline.is_some() && params.trigger == prs::Trigger::Manual;
    let waived = AtomicBool::new(false);
    let stop = || {
        interrupted_now()
            || engine.pipeline_should_yield()
            || (!waived.load(Ordering::Relaxed) && budget_now())
    };
    let mut order = [0, 1, 2, 3, 4, 5];
    let rotate = bounded && selected.len() > 1;
    // 元数据索引无需等待解析。首次协作调用先给它一个时间片，之后从上次让行处继续。
    let first = if rotate {
        order[..5].rotate_right(1);
        engine.pipeline_rates.next_batch.load(Ordering::Relaxed)
    } else {
        0
    };
    let mut certified = 0;
    let mut stalled = Stalled::default();
    'rounds: loop {
        let mut progress = false;
        let mut preparing = false;
        let mut others = false;
        let mut deferred = false;
        let mut only_certified = false;
        context.wait_for_risk_batch = false;
        for position in (first..order.len()).chain(0..first) {
            waived.store(guaranteed, Ordering::Relaxed);
            if stop() {
                break 'rounds;
            }
            let i = order[position];
            let row = &mut results[i];
            let segment = row.segment;
            waived.store(
                guaranteed && segment != PipelineSegment::Llm,
                Ordering::Relaxed,
            );
            if stop() {
                continue;
            }
            let remaining = params.parse_limit.unwrap_or(u64::MAX).saturating_sub(taken);
            if !selected.contains(&segment)
                || !enabled(segment, archived)
                || skipped.contains(&segment)
                || (segment == PipelineSegment::Parse && remaining == 0)
            {
                continue;
            }
            let start = Instant::now();
            let slice_end = match deadline {
                Some(deadline) if !waived.load(Ordering::Relaxed) => {
                    deadline.min(start + slice_time())
                }
                _ => start + slice_time(),
            };
            // 独立流水线与有界调用按时钟让行。不限时的前台接续用条数上限，
            // 摊销准备与回收沙箱的固定开销，并保持各段轮流推进。
            let parse_slice = sliced_parse.then_some(prs::ParseSlice {
                time: slice_time(),
                stop: stoppable.then_some(&stop as &(dyn Fn() -> bool + Sync)),
            });
            if rotate {
                engine
                    .pipeline_rates
                    .next_batch
                    .store((position + 1) % order.len(), Ordering::Relaxed);
            }
            let _active = engine.start_pipeline_batch(&session.id, segment);
            let work = batch(
                &context,
                segment,
                params,
                remaining.min(parse_batch_limit),
                parse_slice,
                slice_end,
                &stop,
            )?;
            // 人工决定只在资料换代时才会失效，索引与风险不换代。中途碰到锁的可能已经发布过几份，也算。
            may_lose |= !matches!(segment, PipelineSegment::Index | PipelineSegment::Risk)
                && !matches!(work, Batch::Empty | Batch::Waiting | Batch::Preparing);
            // 模型段可以跑很久，不算在内。
            others |= segment != PipelineSegment::Llm
                && !matches!(
                    work,
                    Batch::Empty
                        | Batch::Waiting
                        | Batch::Preparing
                        | Batch::Locked
                        | Batch::ParseError(_)
                        | Batch::TotalsCounted
                        | Batch::TotalsDeferred
                );
            let (done, failed) = match work {
                Batch::Empty | Batch::Waiting => continue,
                Batch::Preparing => {
                    preparing = true;
                    continue;
                }

                Batch::Locked => {
                    skipped.insert(segment);
                    row.state = SegmentState::WaitingLock;
                    continue;
                }
                Batch::ParseError(error) => {
                    skipped.insert(segment);
                    if matches!(error, prs::ParseError::Unavailable { .. }) {
                        row.state = SegmentState::Waiting;
                    }
                    parse_error = Some(error);
                    continue;
                }
                Batch::Parsed(outcome) => {
                    if !warned {
                        parse::push_run_notices(engine, &outcome);
                        warned = true;
                    }
                    let current = parse::summary_of(params.trigger, &outcome);
                    if sliced_parse {
                        parse_batch_limit = parse_batch_size(
                            parse_batch_limit,
                            max_parse_batch,
                            current.taken,
                            start.elapsed(),
                        );
                    }
                    taken += current.taken;
                    blocked += current.blocked;
                    let done = current.done + current.unsupported + current.failed;
                    let failed = current.failed;
                    row.op_id = Some(current.op_id.clone());
                    progress |= current.taken > 0;
                    parse::accumulate_pipeline_summary(&mut parsed, current);
                    (done, failed)
                }
                Batch::Extracted(summary, consumed) => {
                    if !summary.op_id.is_empty() {
                        row.op_id = Some(summary.op_id.clone());
                    }
                    if summary.unavailable.is_some() {
                        skipped.insert(segment);
                    }
                    unworkable = if summary.unavailable.is_some() {
                        Some(RunBlock::ProjectNewer)
                    } else {
                        let large = |classify: &ClassifySummary| classify.rules_too_large;
                        summary
                            .classify
                            .as_ref()
                            .is_some_and(large)
                            .then_some(RunBlock::ClassifyRulesTooLarge)
                    };
                    let failed = summary.failed + summary.classify.as_ref().map_or(0, |c| c.failed);
                    let done = (summary.done + summary.failed).max(consumed);
                    extracted = parse::merge_extract(extracted.take(), Some(summary));
                    (done, failed)
                }
                Batch::Summarized(count) => {
                    // 汇报已提交的摘要，避免调度方把回填当成等锁。抽取速率只用抽取任务估算。
                    row.processed += count;
                    progress |= count != 0;
                    continue;
                }
                Batch::RulesCertified => {
                    // 别处一直在改规则时，补好的证明会一再作废。到了次数就不再算进展，留给下一次。
                    certified += 1;
                    progress |= certified <= MAX_RULE_CERTIFICATIONS;
                    only_certified = certified <= MAX_RULE_CERTIFICATIONS;
                    continue;
                }
                Batch::TotalsCounted => {
                    progress = true;
                    continue;
                }
                Batch::TotalsDeferred => {
                    deferred = true;
                    continue;
                }
                Batch::Analyzed(done, failed) => (done, failed),
                Batch::Projected(result) => {
                    if result.certified {
                        certified += 1;
                        progress |= certified <= MAX_RULE_CERTIFICATIONS;
                        only_certified = result.published + result.failed == 0
                            && certified <= MAX_RULE_CERTIFICATIONS;
                    }
                    // 本轮仍在发布资料时合并零散的风险待办。图谱歇下来的一轮处理尾批。
                    context.wait_for_risk_batch = !bounded && result.published != 0;
                    row.remaining = result.projection.pending.unwrap_or_default();
                    progress |= result.xref_worked;
                    let expired = result.projection.reason
                        == Some(ProjectionReason::BudgetExceeded)
                        && row.remaining != 0;
                    progress |= stalled.go_on(result.advanced, expired);
                    (result.published + result.failed, result.failed)
                }

                Batch::Risk {
                    result,
                    previous_failures,
                    queue_advanced,
                } => {
                    progress |= queue_advanced;
                    row.remaining = result.pending;
                    if result.yielded && !stop() {
                        skipped.insert(segment);
                        row.state = SegmentState::WaitingLock;
                        continue;
                    }
                    let failed = result.failed.saturating_sub(previous_failures);
                    for id in result.count_only {
                        if !row.count_only.contains(&id) {
                            row.count_only.push(id);
                        }
                    }
                    (result.documents + failed, failed)
                }
                Batch::Indexed(result) => {
                    row.op_id = Some(result.op_id);
                    row.remaining = result.remaining;
                    progress |= result.budget_reached;
                    (result.indexed + result.empty + result.failed, result.failed)
                }
            };
            row.state = SegmentState::Idle;
            row.processed += done;
            row.failed += failed;
            engine.record_pipeline_rate(&session.id, segment, start, done.saturating_sub(failed));
            progress |= done != 0;
            let completed = row.processed;
            let total = completed + row.remaining;
            let phase = match segment {
                PipelineSegment::Graph => ProgressPhase::Projecting { total },
                PipelineSegment::Risk => ProgressPhase::AssessingRisk { total },
                PipelineSegment::Index => ProgressPhase::Indexing { total },
                PipelineSegment::Parse => {
                    let remaining = session.db.read(jobs::queued_count).map_err(db_error)?;
                    engine.emit_progress(ProgressEvent::parsing(
                        completed,
                        Some(completed + remaining),
                        0,
                    ));
                    continue;
                }
                _ => continue,
            };
            engine.emit_progress(ProgressEvent {
                batch_id: String::new(),
                phase,
                files_seen: total,
                completed,
                bytes_done: 0,
                stalled: 0,
            });
        }
        // 图谱只补好了规则证明、资料一份没动，不算轮到过，再给一回。
        guaranteed &= only_certified;
        waived.store(false, Ordering::Relaxed);
        if progress {
            context.count_totals = !others;
        } else if deferred {
            context.count_totals = true;
        } else {
            if !preparing || stop() {
                break;
            }
            // 只在其它段也没有可做的待办时等装配；期间继续检查预算与让行。
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    let closing = Instant::now();
    let worker =
        worker_available() && !matches!(parse_error, Some(prs::ParseError::Unavailable { .. }));
    let archived = project::registry_state(&env, &session.id)
        .map_err(super::project::command_error)?
        == ProjectState::Archived;
    let model = configured_model(engine, runtime, session)?;
    let ocr = super::parse::ocr_ready(
        super::parse::ocr_config(engine, runtime).enabled,
        &runtime.locations,
        false,
    );
    let end = runtime
        .global
        .read(|global| {
            Ok(session.db.read(|v| {
                describe(
                    v,
                    global,
                    &session.id,
                    archived,
                    worker,
                    model.as_ref().map(|row| row.name()).map_err(|cond| *cond),
                    ocr,
                    // 只有界面后台给让行信号。前台在等的时候不为回执多算这一遍，它随后自己会取状态。
                    &|| engine.pipeline_should_yield(),
                )
            }))
        })
        .map_err(db_error)?
        .map_err(db_error)?;
    let unsettled = end.is_none();
    let mut end = end.map_or_else(unknown, |end| end.status);
    if !archived
        && !unsettled
        && session
            .db
            .read(|view| {
                Ok(prs::reading_revision::has_work_to_check(view)?
                    || jobs::changed_extract_waiting(view)?)
            })
            .map_err(db_error)?
    {
        let target = super::search::fixed_read_target(&runtime.locations, &session.id)?;
        let mut read = target.open()?;
        status::attach_reading(engine, &mut read, &target, ocr, &mut end)?;
    }
    for (row, status) in results.iter_mut().zip(end.segments) {
        if row.state != SegmentState::WaitingLock || status.state == SegmentState::Disabled {
            row.state = status.state;
        }
        row.remaining = status.pending;
        row.waiting = status.waiting;
        // 停在这里是因为做不了，不是没来得及：写明原因，免得叫人白跑。
        // 等锁而停的，普通抽取可能还没做完，不能这么说。
        if row.segment == PipelineSegment::Extract
            && row.remaining != 0
            && row.state != SegmentState::WaitingLock
            && !stop()
        {
            row.blocked = unworkable;
        }
    }
    let mut registered_loss = if may_lose {
        before.loss(runtime, session).map_err(db_error)?
    } else {
        None
    };
    if let Some(loss) = &mut registered_loss {
        super::registered::redact(engine, loss);
    }
    if let Some(summary) = &mut parsed {
        summary.extract = extracted;
        summary.blocked = blocked;
        summary.limit_reached =
            params.parse_limit.is_some_and(|limit| taken >= limit) && results[0].remaining != 0;
    }
    Ok(ResultData {
        closing: closing.elapsed(),
        unsettled,
        run: PipelineRun {
            segments: results.into(),
            caught_up: end.caught_up,
            reextract: end.reextract,
            reparse_changed: end.reparse_changed,
            unpublished: end.unpublished,
            ocr_skipped: end.ocr_skipped,
            partly_read: end.partly_read,
            not_read: end.not_read,
            budget_reached: budget_now(),
            status_secs: None,
            yielded: unsettled || engine.pipeline_should_yield(),
            interrupted: interrupted_now(),
            registered_loss,
        },
        parse: parsed,
        parse_error,
    })
}

pub(super) fn auto_result(
    engine: &Engine,
    result: ResultData,
    trigger: prs::Trigger,
) -> (Option<ParseSummary>, PipelineRun) {
    let mut parse = result.parse;
    if let Some(error) = result.parse_error {
        if let Some(notice) = super::parse::auto_failure_notice(&error) {
            engine.push_notices(vec![notice]);
        }
        match super::parse::classify_failure(error) {
            super::parse::Failure::NotStarted(reason) => {
                parse.get_or_insert_with(|| super::parse::not_started_summary(trigger, &reason));
            }
            super::parse::Failure::Other(prs::ParseError::Stopped { partial, .. }) => {
                super::parse::push_run_notices(engine, &partial);
                super::parse::accumulate_pipeline_summary(
                    &mut parse,
                    super::parse::summary_of(trigger, &partial),
                );
            }
            _ => {}
        }
    }
    if parse.is_none() && result.run.segments[0].state == SegmentState::WaitingLock {
        let error = prs::ParseError::Conflict;
        if let Some(notice) = super::parse::auto_failure_notice(&error) {
            engine.push_notices(vec![notice]);
        }
        if let super::parse::Failure::NotStarted(reason) = super::parse::classify_failure(error) {
            parse = Some(super::parse::not_started_summary(trigger, &reason));
        }
    }
    (parse, result.run)
}

pub(super) fn auto_follow(
    engine: &Engine,
    runtime: &Runtime,
    session: &project::ProjectSession,
    params: Followup,
) -> (Option<ParseSummary>, Option<PipelineRun>) {
    if params.until == PipelineUntil::None {
        return (None, None);
    }
    match follow(engine, runtime, session, &params) {
        Ok(result) => {
            let (parse, run) = auto_result(engine, result, params.trigger);
            (parse, Some(run))
        }
        Err(_) => {
            engine.push_notices(vec![
                "流水线未追平，已登记的待办可用 clairmap pipeline run 继续。".into(),
            ]);
            (None, None)
        }
    }
}

#[cfg(test)]
#[path = "pipeline_tests.rs"]
mod tests;

/// CLI 新笔记至少接续到抽取；其余接续有界，由独立的流水线命令继续。
pub(super) fn note_follow(
    engine: &Engine,
    runtime: &Runtime,
    session: &project::ProjectSession,
    no_parse: bool,
    through_extract: bool,
) -> Option<ParseSummary> {
    if no_parse {
        search::auto(engine, session);
        return None;
    }
    let params = Followup {
        until: if through_extract {
            PipelineUntil::Extract
        } else {
            PipelineUntil::Index
        },
        trigger: prs::Trigger::Note,
        no_ocr: false,
        parse_limit: None,
    };
    let deadline = || Instant::now() + Duration::from_secs(2);
    let parse = drive(
        engine,
        runtime,
        session,
        params.segments(),
        &params,
        (!through_extract).then(deadline),
        !through_extract,
    );
    let tail = if through_extract {
        drive(
            engine,
            runtime,
            session,
            &[
                PipelineSegment::Graph,
                PipelineSegment::Risk,
                PipelineSegment::Index,
            ],
            &params,
            Some(deadline()),
            true,
        )
        .map(|_| ())
    } else {
        Ok(())
    };
    if parse.is_err() || tail.is_err() {
        engine.push_notices(vec![
            "流水线未追平，可用 clairmap pipeline run 继续。".into(),
        ]);
    }
    parse
        .ok()
        .and_then(|result| auto_result(engine, result, params.trigger).0)
}
