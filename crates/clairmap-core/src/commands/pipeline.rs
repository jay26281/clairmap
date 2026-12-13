//! 后台流水线：原模块拥有队列、事务和审计，这里只查询和调度各段。

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::modules::project::ProjectState;
use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::config::SandboxConfig;
use clairmap_contracts::entity::ProjectionReason;
use clairmap_contracts::extract_cmd::{ExtractSummary, ExtractTrigger};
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
    extract as ext, graph, llm, navigation, parse as prs, project, search as sch,
};
use crate::runtime::Runtime;

mod failure;
mod status;

use failure::{failures, retry};
use status::{describe, snapshot, status, worker_available};

pub(super) const GROUPS: &[Group] = &[Group {
    name: "pipeline",
    summary: "后台流水线：查看进度、推进、检查和重排失败项",
}];

const SEGMENTS: &[&str] = &["parse", "extract", "graph", "index", "llm"];
const SEGMENT: ArgSpec = ArgSpec::option("segment", "段", "流水线段").choices(SEGMENTS);
const REASON: ArgSpec = ArgSpec::option("reason", "代码", "只选指定的失败原因，可重复").many();
pub(super) const UNTIL_ARG: ArgSpec =
    ArgSpec::option("until", "段", "推进到指定段为止（缺省 index），none 只登记")
        .choices(&["none", "parse", "extract", "graph", "index", "all"]);
pub(super) const ACTIONS: &[AuditAction] = &[
    AuditAction::Parse,
    AuditAction::Extract,
    AuditAction::GraphProject,
    AuditAction::SearchIndex,
    AuditAction::LlmQueueChange,
    AuditAction::LlmCall,
    AuditAction::LlmDispatch,
];
const PROJECT_ARGS: &[ArgSpec] = &[PROJECT_ARG];
const RUN_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    SEGMENT.many(),
    ArgSpec::option("budget_secs", "秒", "本次运行预算，缺省跑到追平").integer(),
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
        CommandSpec::engine(
            "pipeline.retry",
            "重排失败项，立即返回",
            |engine, params| retry(engine, params).map(Reply::ok),
        )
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
pub(crate) struct Rates(MutexRates);
type MutexRates =
    std::sync::Mutex<BTreeMap<(String, PipelineSegment), VecDeque<(Instant, Duration, u64)>>>;

impl Engine {
    fn record_pipeline_rate(
        &self,
        project: &str,
        segment: PipelineSegment,
        start: Instant,
        count: u64,
    ) {
        let mut rates = self
            .pipeline_rates
            .0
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
            .0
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
            PipelineUntil::All => &PipelineSegment::ALL,
            _ => &[Parse, Extract, Graph, Index],
        }
    }
}

pub(super) struct ResultData {
    pub run: PipelineRun,
    pub parse: Option<ParseSummary>,
    pub parse_error: Option<prs::ParseError>,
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
            })
            .collect(),
        caught_up: status.caught_up,
        budget_reached: false,
        yielded: false,
        interrupted: false,
    }
}

fn run(engine: &Engine, params: PipelineRunParams) -> Result<PipelineRun, CommandError> {
    if params.budget_secs == Some(0) || params.segment.len() > 5 {
        return Err(CommandError::usage("预算须为正数，最多选 5 个段"));
    }
    if !crate::runtime::data_present(&engine.locations()?.data_dir.path) {
        engine.runtime()?;
    }
    let selected = if params.segment.is_empty() {
        &PipelineSegment::ALL
    } else {
        params.segment.as_slice()
    };
    let initial = snapshot(engine, params.project.as_deref())?;
    let can_work = initial.status.segments.iter().any(|s| {
        selected.contains(&s.segment)
            && (s.pending != 0 || s.running != 0 || s.summary_pending == Some(true))
    }) || (initial.index_scanning && selected.contains(&PipelineSegment::Index));
    if !can_work {
        let mut result = result_of(initial.status);
        result.interrupted = engine
            .interrupt()
            .is_some_and(|flag| flag.load(Ordering::Relaxed));
        result.yielded = engine.pipeline_should_yield();
        return Ok(result);
    }
    let (runtime, session) = super::ingest::read_session(engine, params.project.as_deref())?;
    let follow = Followup {
        until: PipelineUntil::Index,
        trigger: prs::Trigger::Manual,
        no_ocr: false,
        parse_limit: None,
    };
    let deadline = params
        .budget_secs
        .map(|n| Instant::now() + Duration::from_secs(u64::from(n)));
    Ok(drive(
        engine, &runtime, &session, selected, &follow, deadline, true,
    )?
    .run)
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
    Parsed(prs::ParseOutcome),
    Summarized(u64),
    Analyzed(u64, u64),
    ParseError(prs::ParseError),
    Extracted(ExtractSummary, u64),
    Projected(graph::GraphMaintenance),
    Indexed(clairmap_contracts::search::IndexRun),
}

struct DriveContext<'a> {
    engine: &'a Engine,
    runtime: &'a Runtime,
    session: &'a project::ProjectSession,
    sandbox: OnceCell<(SandboxConfig, MinLevelSource)>,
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
    parse_time: Option<Duration>,
    slice: Duration,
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
                parse_time,
            ) {
                Ok(result) => Ok(Batch::Parsed(result)),
                Err(prs::ParseError::Conflict | prs::ParseError::Busy) => Ok(Batch::Locked),
                Err(error) => Ok(Batch::ParseError(error)),
            }
        }
        PipelineSegment::Extract => {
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
            let Some(_lock) = active_guard(context)? else {
                return Ok(Batch::Locked);
            };
            match extract::run_extract(
                engine,
                session,
                runtime,
                ExtractTrigger::Auto,
                ext::ExtractScope::Batch(slice),
                sandbox,
                Default::default(),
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
            if !session.db.read(graph::pipeline_due).map_err(db_error)? {
                return Ok(Batch::Empty);
            }
            let Some(_lock) = active_guard(context)? else {
                return Ok(Batch::Locked);
            };
            match graph::maintain_batch(session, runtime) {
                Ok(r) if r.projection.reason == Some(ProjectionReason::Busy) => Ok(Batch::Locked),
                Ok(r) => Ok(Batch::Projected(r)),
                Err(e) => failure(e),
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
            match sch::index_run(
                session,
                mode,
                state_of_project == ProjectState::Archived,
                slice,
                None,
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
            let (done, failed, busy) = llm::run::pipeline_batch(
                session,
                &runtime.global,
                model,
                &progress,
                &publish_model,
            )?;
            Ok(if busy {
                Batch::Locked
            } else {
                Batch::Analyzed(done, failed)
            })
        }
        _ => Ok(Batch::Waiting),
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
    let context = DriveContext {
        engine,
        runtime,
        session,
        sandbox: OnceCell::new(),
    };
    let env = runtime.project_env();
    let archived = project::registry_state(&env, &session.id)
        .map_err(super::project::command_error)?
        == ProjectState::Archived;
    let mut results = PipelineSegment::ALL.map(|s| SegmentRun {
        segment: s,
        processed: 0,
        failed: 0,
        remaining: 0,
        state: SegmentState::Idle,
        op_id: None,
        waiting: Vec::new(),
    });
    let mut parsed = None;
    let mut extracted = None;
    let mut parse_error = None;
    let mut taken = 0;
    let mut blocked = 0;
    let mut skipped = BTreeSet::new();
    let mut warned = false;

    let mut interrupted = false;
    let mut yielded = false;
    let mut budget_reached = false;
    'rounds: loop {
        let mut progress = false;
        for row in &mut results {
            interrupted = engine
                .interrupt()
                .is_some_and(|flag| flag.load(Ordering::Relaxed));
            yielded = engine.pipeline_should_yield();
            budget_reached = deadline.is_some_and(|t| Instant::now() >= t);
            if interrupted || yielded || budget_reached {
                break 'rounds;
            }
            let segment = row.segment;
            let remaining = params.parse_limit.unwrap_or(u64::MAX).saturating_sub(taken);
            if !selected.contains(&segment)
                || !enabled(segment, archived)
                || skipped.contains(&segment)
                || (segment == PipelineSegment::Parse && remaining == 0)
            {
                continue;
            }
            let start = Instant::now();
            let slice = deadline.map_or(Duration::from_secs(1), |d| {
                d.saturating_duration_since(start)
                    .min(Duration::from_secs(1))
            });
            // 独立流水线与有界调用按时钟让行。不限时的前台接续用条数上限，
            // 摊销准备与回收沙箱的固定开销，并保持各段轮流推进。
            let parse_time = (time_parse || deadline.is_some() || engine.pipeline_yield.is_some())
                .then_some(slice);
            let work = batch(
                &context,
                segment,
                params,
                remaining.min(64),
                parse_time,
                slice,
            )?;
            let (done, failed) = match work {
                Batch::Empty | Batch::Waiting => continue,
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
                    let failed = summary.failed + summary.classify.as_ref().map_or(0, |c| c.failed);
                    let done = (summary.done + summary.failed).max(consumed);
                    extracted = parse::merge_extract(extracted.take(), Some(summary));
                    (done, failed)
                }
                Batch::Summarized(count) => {
                    progress |= count != 0;
                    continue;
                }
                Batch::Analyzed(done, failed) => (done, failed),
                Batch::Projected(result) => {
                    row.remaining = result.projection.pending.unwrap_or_default();
                    progress |= result.projection.reason == Some(ProjectionReason::BudgetExceeded)
                        && row.remaining != 0;
                    (result.published + result.failed, result.failed)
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
        if !progress {
            break;
        }
    }
    let worker =
        worker_available() && !matches!(parse_error, Some(prs::ParseError::Unavailable { .. }));
    let archived = project::registry_state(&env, &session.id)
        .map_err(super::project::command_error)?
        == ProjectState::Archived;
    let model = configured_model(engine, runtime, session)?;
    let end = runtime
        .global
        .read(|global| {
            Ok(session.db.read(|v| {
                let stale = !archived && ext::has_stale_pipeline_input(v, global).unwrap_or(false);
                describe(
                    v,
                    archived,
                    worker,
                    stale,
                    model.as_ref().map(|row| row.name()).map_err(|cond| *cond),
                )
            }))
        })
        .map_err(db_error)?
        .map_err(db_error)?;
    for (row, status) in results.iter_mut().zip(end.status.segments) {
        if row.state != SegmentState::WaitingLock || status.state == SegmentState::Disabled {
            row.state = status.state;
        }
        row.remaining = status.pending;
        row.waiting = status.waiting;
    }
    if let Some(summary) = &mut parsed {
        summary.extract = extracted;
        summary.blocked = blocked;
        summary.limit_reached =
            params.parse_limit.is_some_and(|limit| taken >= limit) && results[0].remaining != 0;
    }
    Ok(ResultData {
        run: PipelineRun {
            segments: results.into(),
            caught_up: end.status.caught_up,
            budget_reached,
            yielded,
            interrupted,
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

/// 随手记只做有界接续，剩余工作由独立的流水线命令推进。
pub(super) fn note_follow(
    engine: &Engine,
    runtime: &Runtime,
    session: &project::ProjectSession,
    no_parse: bool,
) -> Option<ParseSummary> {
    if no_parse {
        search::auto(engine, session);
        return None;
    }
    let params = Followup {
        until: PipelineUntil::Index,
        trigger: prs::Trigger::Note,
        no_ocr: false,
        parse_limit: None,
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    match drive(
        engine,
        runtime,
        session,
        params.segments(),
        &params,
        Some(deadline),
        true,
    ) {
        Ok(result) => auto_result(engine, result, params.trigger).0,
        Err(_) => {
            engine.push_notices(vec![
                "流水线未追平，可用 clairmap pipeline run 继续。".into(),
            ]);
            None
        }
    }
}
