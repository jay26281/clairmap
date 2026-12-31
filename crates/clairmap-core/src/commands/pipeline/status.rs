//! 只读汇总使用同一数据库快照。

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::infra::db::{GraphReservation, IndexReservation};
use crate::infra::jobs::JobKind;
use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::cli::CommandAdvice;
use clairmap_contracts::entity::ProjectionState;
use clairmap_contracts::finding::UpstreamFailed;
use clairmap_contracts::parse_cmd::ReasonCount;
use clairmap_contracts::pipeline::*;
use clairmap_contracts::search::IndexState;

use crate::commands::registered::OcrReady;

use super::{
    CommandError, Engine, IMPLEMENTED_SEGMENTS, ProjectState, Query, SqlError, db_error, enabled,
    ext, graph, jobs, kinds, rsk, sch, search, table,
};

fn unit(segment: PipelineSegment) -> SegmentUnit {
    match segment {
        PipelineSegment::Index => SegmentUnit::IndexTarget,
        PipelineSegment::Llm => SegmentUnit::LlmJob,
        _ => SegmentUnit::Document,
    }
}

fn wait(row: &mut SegmentStatus, condition: WaitCondition, count: u64) {
    // 每种条件只报一条，界面按条件取文案与动作。
    match row
        .waiting
        .iter_mut()
        .find(|wait| wait.condition == condition)
    {
        Some(wait) => wait.count += count,
        None => row.waiting.push(WaitCount { condition, count }),
    }
}

pub(super) struct Snapshot {
    pub(super) status: PipelineStatus,
    pub(super) index_scanning: bool,
    /// 从头取状态用了多久，不含打开、升级项目库。在已打开的会话里算的为零。
    pub(super) took: Duration,
}

/// `stop` 为真就不再往下查，返回空。
#[allow(clippy::too_many_arguments)]
pub(super) fn describe(
    view: &Query<'_>,
    global: &Query<'_>,
    project: &str,
    archived: bool,
    worker: bool,
    model: Result<&str, WaitCondition>,
    ocr: OcrReady,
    stop: &dyn Fn() -> bool,
) -> Result<Option<Snapshot>, SqlError> {
    if stop() {
        return Ok(None);
    }
    // 份数只数一次，抽取段与重抽提示共用。
    let completed = if !archived && table(view, "ext_doc_state")? {
        ext::completed_extractions(view)?
    } else {
        Vec::new()
    };
    if stop() {
        return Ok(None);
    }
    let stale = if completed.is_empty() {
        0
    } else {
        // 图谱已经证明过的指纹直接用，不必再装配规则集。
        let valid = graph::valid_fingerprints(view, global)?;
        ext::count_pipeline_rules_changed(view, global, &completed, valid.as_deref())?
    };
    if stop() {
        return Ok(None);
    }
    let unread = rsk::Unread::read(view, project, archived)?;
    // 用户指定的读法让图谱放不下：没改回来以前不算追平。
    let oversized = !archived
        && unread
            .unpublished
            .as_ref()
            .is_some_and(UnpublishedHint::unsettled);
    let mut index_scanning = false;
    let mut segments = Vec::new();
    let mut ready = Vec::new();
    for segment in IMPLEMENTED_SEGMENTS {
        if stop() {
            return Ok(None);
        }
        let mut risk_runnable = false;
        let mut row = SegmentStatus {
            segment,
            unit: unit(segment),
            state: SegmentState::Disabled,
            total: 0,
            done: 0,
            partial: 0,
            resumable: false,
            running: 0,
            pending: 0,
            failed: 0,
            failed_by_reason: Vec::new(),
            waiting: Vec::new(),
            rate_per_min: None,
            eta_secs: None,
            summary_pending: None,
            xref_pending: None,
            xref_backfill: None,
            xref_skipped: Vec::new(),
        };
        if !enabled(segment, archived) {
            segments.push(row);
            continue;
        }
        match segment {
            PipelineSegment::Parse | PipelineSegment::Extract => {
                let mut reasons = BTreeMap::new();
                for (state, reason, count) in jobs::pipeline_counts(view, kinds(segment))? {
                    match state.as_str() {
                        "done" | "unsupported" => row.done += count,
                        "queued" => row.pending += count,
                        "running" => row.running += count,
                        "failed" => {
                            *reasons
                                .entry(reason.unwrap_or_else(|| "internal".into()))
                                .or_default() += count
                        }
                        "blocked" => wait(&mut row, WaitCondition::AwaitingPassword, count),
                        "held" => wait(&mut row, WaitCondition::Held, count),
                        _ => {}
                    }
                }
                row.failed_by_reason = reasons
                    .into_iter()
                    .map(|(reason, count)| ReasonCount { reason, count })
                    .collect();
                if !worker && row.pending != 0 {
                    let need_worker = if segment == PipelineSegment::Parse {
                        row.pending
                    } else {
                        jobs::pipeline_counts(view, &[JobKind::Classify])?
                            .iter()
                            .filter(|(state, _, _)| state == "queued")
                            .map(|(_, _, count)| *count)
                            .sum::<u64>()
                            .min(row.pending)
                    };
                    if need_worker != 0 {
                        row.pending -= need_worker;
                        wait(&mut row, WaitCondition::SandboxUnavailable, need_worker);
                    }
                }
                if segment == PipelineSegment::Parse {
                    // 解析做过一遍，但文字识别还没补：不能算在已完成里。
                    let held = crate::commands::registered::reparse_waiting(view)?.len() as u64;
                    if held != 0 {
                        row.done = row
                            .done
                            .checked_sub(held)
                            .ok_or_else(|| SqlError::row_shape(0))?;
                        // 识别做不了的时候没有要确认的，不催用户去点一个做不了的事。
                        let condition = match ocr {
                            OcrReady::Ready => WaitCondition::RegisteredEntities,
                            OcrReady::Disabled => WaitCondition::RegisteredOcrDisabled,
                            OcrReady::NoModel => WaitCondition::RegisteredOcrUnavailable,
                        };
                        wait(&mut row, condition, held);
                    }
                }
                if segment == PipelineSegment::Extract {
                    row.summary_pending =
                        crate::modules::navigation::incomplete(view)?.then_some(true);
                    if stale != 0 {
                        row.done = row
                            .done
                            .checked_sub(stale)
                            .ok_or_else(|| SqlError::row_shape(0))?;
                        wait(&mut row, WaitCondition::RulesChanged, stale);
                    }
                }
            }
            PipelineSegment::Graph => {
                if table(view, "grf_projection_state")? {
                    let counts = graph::pipeline_counts(view)?;
                    row.done = counts.done;
                    row.pending = counts.pending;
                    row.failed_by_reason = counts.failed;
                    let xref = graph::xref_pipeline_status(view)?;
                    row.xref_pending = (xref.pending != 0).then_some(xref.pending);
                    row.xref_backfill = xref.backfill.then_some(true);
                    row.xref_skipped = xref.skipped;
                    // 即使其他资料等重抽，已发布且指纹相同的资料也能靠证明刷新继续分析。
                    row.summary_pending = (xref.pending != 0
                        || xref.backfill
                        || graph::rule_proof_due(view, global)?
                        || (stale == 0 && graph::summary_due(view, global)?))
                    .then_some(true);
                    if xref.rules_changed {
                        wait(&mut row, WaitCondition::RulesChanged, 0);
                    }
                    if stop() {
                        return Ok(None);
                    }
                    let waiting = graph::waiting_publications(view, global)?;
                    if waiting.rules_changed != 0 {
                        wait(&mut row, WaitCondition::RulesChanged, waiting.rules_changed);
                    }
                    if waiting.upstream != 0 {
                        wait(
                            &mut row,
                            WaitCondition::UpstreamPublication,
                            waiting.upstream,
                        );
                    }
                    if counts.projection.state == ProjectionState::BackfillRequired {
                        wait(&mut row, WaitCondition::BackfillRequired, 0);
                    }
                } else {
                    wait(&mut row, WaitCondition::BackfillRequired, 0);
                }
            }
            PipelineSegment::Risk => {
                if table(view, "rsk_state")? {
                    let risk = rsk::pipeline::status(view, global)?;
                    risk_runnable = risk.runnable;
                    row.done = risk.done;
                    row.pending = risk.pending;
                    ready = risk.ready;
                    if risk.upstream != 0 {
                        wait(&mut row, WaitCondition::UpstreamPublication, risk.upstream);
                    }
                    row.failed_by_reason = risk.failures;
                    if risk.backfill != 0 {
                        wait(&mut row, WaitCondition::BackfillRequired, risk.backfill);
                    }
                    if risk.stale != 0 || risk.rules_changed.is_some() {
                        wait(&mut row, WaitCondition::RulesChanged, risk.stale);
                    }
                } else if table(view, "grf_projection_state")? {
                    let count = graph::pipeline_counts(view)?.done;
                    if count != 0 {
                        wait(&mut row, WaitCondition::BackfillRequired, count);
                    }
                }
            }
            PipelineSegment::Index => {
                let index = sch::status(view)?;
                index_scanning = index.state == IndexState::Building;
                let (done, running, unregistered) = sch::pipeline_counts(view)?;
                row.done = done;
                row.running = running;
                row.pending = if index.state == IndexState::Incompatible
                    || index.state == IndexState::Unbuilt
                {
                    unregistered
                } else {
                    index.pending.saturating_sub(running) + unregistered
                };
                row.failed_by_reason = index.failed_by_reason;
            }
            PipelineSegment::Llm => {
                let (paused, counts) = super::llm::run::pipeline_status(view, model.ok())?;
                for (state, reason, count) in counts {
                    match state.as_str() {
                        "done" => row.done += count,
                        "partial" => {
                            row.done += count;
                            row.partial += count;
                        }
                        "queued" => row.pending += count,
                        "running" => row.running += count,
                        "unavailable" => wait(&mut row, WaitCondition::LlmUnavailable, count),
                        "failed" => row.failed_by_reason.push(ReasonCount {
                            reason: reason.unwrap_or_else(|| "internal".into()),
                            count,
                        }),
                        _ => {}
                    }
                }
                // 隔夜再看也要说停过；歇够了的另外标明，桌面据此再推进。
                let stopped = super::llm::run::pipeline_stopped(view)?.filter(|_| row.pending > 0);
                if let Some(condition) = (model.err())
                    .or(paused.then_some(WaitCondition::LlmPaused))
                    .or(stopped.map(|_| WaitCondition::LlmStopped))
                {
                    row.resumable = condition == WaitCondition::LlmStopped && stopped == Some(true);
                    let count = std::mem::take(&mut row.pending);
                    wait(&mut row, condition, count);
                }
            }
            _ => {}
        }
        row.failed = row.failed_by_reason.iter().map(|r| r.count).sum();
        row.total = row.done
            + row.running
            + row.pending
            + row.failed
            + row.waiting.iter().map(|w| w.count).sum::<u64>();
        row.state = if segment == PipelineSegment::Llm && model == Err(WaitCondition::LlmDisabled) {
            SegmentState::Disabled
        } else if row.pending != 0
            || risk_runnable
            || row.running != 0
            || row.summary_pending == Some(true)
            || (segment == PipelineSegment::Index && index_scanning)
        {
            SegmentState::Queued
        } else if !row.waiting.is_empty()
            || (segment == PipelineSegment::Risk && row.failed != 0)
            || (oversized && matches!(segment, PipelineSegment::Graph | PipelineSegment::Risk))
        {
            SegmentState::Waiting
        } else {
            SegmentState::Idle
        };
        segments.push(row);
    }
    if stop() {
        return Ok(None);
    }
    let reextract = if archived {
        None
    } else {
        let count = |segment, condition| {
            segments
                .iter()
                .filter(|row: &&SegmentStatus| row.segment == segment)
                .flat_map(|row| &row.waiting)
                .filter(|wait| wait.condition == condition)
                .map(|wait| wait.count)
                .sum()
        };
        reextract_among(
            view,
            global,
            &completed,
            count(PipelineSegment::Risk, WaitCondition::UpstreamPublication),
        )?
    };
    if stop() {
        return Ok(None);
    }
    // 不拿各段的待办相加：抽取段把分类也算在内，同一份资料会数两遍。
    if archived && table(view, "rsk_state")? {
        // 归档的各段不再报待办，还差不差照样要知道。
        ready = rsk::pipeline::status(view, global)?.ready;
    }
    let unfinished = if table(view, "grf_projection_state")? {
        rsk::pipeline::unfinished(view, &ready)?
    } else {
        rsk::pipeline::Unfinished::default()
    };
    #[cfg(test)]
    super::TEST_SETTLED.set(super::TEST_SETTLED.get() + 1);
    Ok(Some(Snapshot {
        status: PipelineStatus {
            unfinished: unfinished.count().filter(|_| !archived),
            cleaning: unfinished.cleaning && !archived,
            archived_unfinished: archived && unfinished.any(),
            caught_up: !index_scanning
                && !oversized
                && segments.iter().all(|s| {
                    s.pending + s.running == 0
                        && s.summary_pending != Some(true)
                        && !(s.segment == PipelineSegment::Risk
                            && (s.state == SegmentState::Queued
                                || s.failed != 0
                                || s.waiting
                                    .iter()
                                    .any(|w| w.condition == WaitCondition::UpstreamPublication)))
                }),
            segments,
            reextract,
            reparse_changed: None,
            unpublished: unread.unpublished,
            ocr_skipped: unread.ocr_skipped,
            partly_read: unread.partly_read,
            not_read: unread.not_read,
        },
        index_scanning,
        took: Duration::ZERO,
    }))
}

pub(super) fn worker_available() -> bool {
    crate::infra::sandbox::install_dirs()
        .is_ok_and(|dirs| crate::infra::sandbox::worker_exe(&dirs.runtime_dir).is_file())
}

pub(super) fn status(
    engine: &Engine,
    params: PipelineStatusParams,
) -> Result<PipelineStatus, CommandError> {
    let (project, snapshot) = snapshot(
        engine,
        params.project.as_deref(),
        search::upgrades_on_read(engine),
        &|| false,
        None,
    )?;
    let snapshot = snapshot.ok_or_else(|| CommandError::usage("没有算完状态"))?;
    if let Some(hint) = &snapshot.status.reextract {
        advise_reextract(engine, &project, hint);
    }
    Ok(snapshot.status)
}

pub(super) fn snapshot(
    engine: &Engine,
    project: Option<&str>,
    upgrade: bool,
    stop: &dyn Fn() -> bool,
    wanted: Option<&Arc<AtomicBool>>,
) -> Result<(String, Option<Snapshot>), CommandError> {
    let target = search::read_target_with_init(engine, project, false)?;
    // 各段的查询都按这一版的表结构写，先核版本：旧库照直查会缺表缺列，和真的坏了分不清。
    let mut db = target.open_current(engine, upgrade)?;
    target.check_migrations(&db)?;
    // 升级与核版本要做完，核过以后才能中途停；升级花的时间也不算查状态的。
    let began = Instant::now();
    // 一条查询在大项目上可能就要半秒多，所以连单条查询也能中途停。
    let cut = Arc::new(AtomicBool::new(false));
    if let Some(wanted) = wanted {
        db.give_way_when(wanted.clone(), cut.clone())
            .map_err(db_error)?;
    }
    let archived = target.state == Some(ProjectState::Archived);
    let local = crate::config::resolve(
        &target.locations.data_dir.path,
        engine.env(),
        Some(&target.config),
    )
    .map_err(|_| CommandError::usage("无法读取流水线配置"))?;
    let ocr = crate::commands::parse::ocr_ready(local.config.ocr.enabled, &target.locations, false);
    let result = target
        .registry
        .read(|global| {
            let model = super::llm::run::pipeline_model(global, local.config.pipeline.llm_auto)?;
            Ok(db.read(|view| {
                describe(
                    view,
                    global,
                    &target.project,
                    archived,
                    worker_available(),
                    model.as_ref().map(|row| row.name()).map_err(|cond| *cond),
                    ocr,
                    stop,
                )
            }))
        })
        .map_err(db_error)?;
    db.clear_deadline().map_err(db_error)?;
    if cut.load(Ordering::Relaxed) {
        return Ok((target.project, None));
    }
    let result = result.map_err(db_error)?;
    let Some(mut result) = result else {
        return Ok((target.project, None));
    };
    if !archived {
        attach_reading(engine, &mut db, &target, ocr, &mut result.status)?;
    }
    let actions = db.live_actions().map_err(db_error)?;
    let path = target.dir().join(crate::modules::project::PROJECT_DB_FILE);
    for row in &mut result.status.segments {
        let live = match row.segment {
            PipelineSegment::Parse => actions.contains(&AuditAction::Parse),
            PipelineSegment::Extract => actions.contains(&AuditAction::Extract),
            PipelineSegment::Graph => GraphReservation::live(&path).unwrap_or(false),
            PipelineSegment::Risk => actions.contains(&AuditAction::RiskAnalyze),
            PipelineSegment::Index => {
                actions.contains(&AuditAction::SearchIndex)
                    || IndexReservation::live(&path).unwrap_or(false)
            }
            PipelineSegment::Llm => actions.contains(&AuditAction::LlmQueueChange),
            _ => false,
        };
        if row.segment == PipelineSegment::Risk && archived {
            continue;
        }
        if live || engine.pipeline_active(&target.project, row.segment) {
            row.state = SegmentState::Running;
            result.status.caught_up = false;
        } else if row.running != 0 {
            // 进程崩溃后，下一次正常打开先把遗留认领放回队列。
            row.pending += std::mem::take(&mut row.running);
        }
        if let Some(rate) = engine.pipeline_rate(&target.project, row.segment) {
            row.rate_per_min = Some(rate);
            row.eta_secs = Some((60.0 * row.pending as f64 / rate).ceil() as u64);
        }
    }
    result.took = began.elapsed();
    Ok((target.project, Some(result)))
}

/// 沙箱用不了时，排着等解析的资料数；能解析时为 0。与解析段的 `sandbox_unavailable` 是同一个数。
pub(in crate::commands) fn sandbox_blocked(view: &Query<'_>) -> Result<u64, SqlError> {
    if worker_available() {
        return Ok(0);
    }
    Ok(jobs::pipeline_counts(view, &[JobKind::Parse])?
        .iter()
        .filter(|(state, _, _)| state == "queued")
        .map(|(_, _, count)| count)
        .sum())
}

/// 重抽可以改善什么。换版后规则证明还没补齐，有资料的规则变过就现算；只是没用上词表的等流水线补上再说。
/// `waiting_risk` 是风险段等上游的份数，图谱还有待办或失败时不能都算到重抽头上。
pub(in crate::commands) fn reextract(
    view: &Query<'_>,
    global: &Query<'_>,
    waiting_risk: u64,
) -> Result<Option<ReextractHint>, SqlError> {
    if !table(view, "ext_doc_state")? {
        return Ok(None);
    }
    let completed = ext::completed_extractions(view)?;
    reextract_among(view, global, &completed, waiting_risk)
}

/// 有资料在等，而上游有失败的。只数失败的份数，不逐份认谁在等谁：图谱与抽取都不动了还在等的，就是等它们。
/// 还有排着、在做的时候不报：等的可能只是它们，做完就好。分类失败不影响抽取结果，不算。
pub(in crate::commands) fn upstream_failed(
    view: &Query<'_>,
) -> Result<Option<UpstreamFailed>, SqlError> {
    let jobs = jobs::pipeline_counts(view, &[JobKind::Extract])?;
    let extractions = |states: &[&str]| -> u64 {
        jobs.iter()
            .filter(|(state, _, _)| states.contains(&state.as_str()))
            .map(|(_, _, count)| count)
            .sum()
    };
    if extractions(&["queued", "running"]) != 0 {
        return Ok(None);
    }
    let projections = graph::pipeline_counts(view)?;
    if projections.pending != 0 {
        return Ok(None);
    }
    let extract = extractions(&["failed"]);
    let graph = projections.failed.iter().map(|reason| reason.count).sum();
    Ok((extract + graph != 0).then_some(UpstreamFailed { extract, graph }))
}

fn reextract_among(
    view: &Query<'_>,
    global: &Query<'_>,
    completed: &[(String, u64)],
    waiting_risk: u64,
) -> Result<Option<ReextractHint>, SqlError> {
    if !table(view, "grf_projection_state")? {
        return Ok(None);
    }
    let valid = match graph::valid_fingerprints(view, global)? {
        Some(valid) => valid,
        None if ext::count_pipeline_rules_changed(view, global, completed, None)? == 0
            && ext::count_reextracting(view, global, None)? == 0 =>
        {
            return Ok(None);
        }
        None => graph::computed_fingerprints(view, global)?,
    };
    let mut hint = ext::reextract_hint(view, global, completed, &valid)?;
    if let Some(hint) = &mut hint
        && hint.rules_changed != 0
    {
        let graph = graph::pipeline_counts(view)?;
        if graph.pending == 0 && graph.failed.is_empty() {
            hint.waiting_risk = waiting_risk;
        }
    }
    Ok(hint)
}

/// 资料值得重抽时，在命令结果后面写明原因与份数。界面另从流水线状态里取，不重复弹。
pub(in crate::commands) fn advise_reextract(engine: &Engine, project: &str, hint: &ReextractHint) {
    if engine.via != Via::Cli {
        return;
    }
    // 词表读不出来时重抽一定失败，不能叫人去跑。
    let code = if hint.dictionary_unreadable {
        "extract.model_dictionary_broken"
    } else if hint.reextracting != 0 {
        "extract.reextracting"
    } else {
        "extract.reextract"
    };
    engine.push_advice(
        CommandAdvice::new(code, hint.message())
            .with_param("project", project)
            .with_param("rules_changed", hint.rules_changed)
            .with_param("missing_model_terms", hint.missing_model_terms)
            .with_param("waiting_risk", hint.waiting_risk)
            .with_param("reextracting", hint.reextracting)
            .with_param("judgements_at_risk", hint.judgements_at_risk),
    );
}

/// 查询和推进收尾共用同一套读法状态。
pub(super) fn attach_reading(
    engine: &Engine,
    db: &mut crate::infra::db::ReadOnlyDb,
    target: &crate::commands::search::ReadTarget,
    ocr: OcrReady,
    status: &mut PipelineStatus,
) -> Result<(), CommandError> {
    status.reparse_changed =
        crate::commands::reparse_changed::status::read(db, target, ocr, engine.via == Via::Cli)?;
    if let Some(hint) = &status.reparse_changed {
        status.caught_up = false;
        let waiting = hint.checking
            || hint.counts.as_ref().is_some_and(|counts| {
                counts.eligible + counts.with_registered.documents + counts.excluded + counts.failed
                    != 0
            });
        if waiting
            && let Some(parse) = status
                .segments
                .iter_mut()
                .find(|row| row.segment == PipelineSegment::Parse)
            && parse.state == SegmentState::Idle
        {
            parse.state = SegmentState::Waiting;
        }
    }
    if db.read(jobs::changed_extract_waiting).map_err(db_error)?
        && let Some(extract) = status
            .segments
            .iter_mut()
            .find(|row| row.segment == PipelineSegment::Extract)
    {
        extract.pending += db
            .read(jobs::held_changed_extract_count)
            .map_err(db_error)?;
        extract.state = SegmentState::Queued;
        status.caught_up = false;
    }
    Ok(())
}
