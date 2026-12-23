//! 只读汇总使用同一数据库快照。

use std::collections::BTreeMap;

use crate::infra::db::{GraphReservation, IndexReservation};
use crate::infra::jobs::JobKind;
use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::entity::ProjectionState;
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
    row.waiting.push(WaitCount { condition, count });
}

pub(super) struct Snapshot {
    pub(super) status: PipelineStatus,
    pub(super) index_scanning: bool,
}

pub(super) fn describe(
    view: &Query<'_>,
    global: &Query<'_>,
    project: &str,
    archived: bool,
    worker: bool,
    model: Result<&str, WaitCondition>,
    ocr: OcrReady,
) -> Result<Snapshot, SqlError> {
    let stale = stale_documents(view, global, archived)?;
    // 归档项目不推进图谱与风险，不提。
    let unpublished = if archived {
        None
    } else {
        rsk::unpublished(view, project)?
    };
    // 用户指定的读法让图谱放不下：没改回来以前不算追平。
    let oversized = unpublished.as_ref().is_some_and(|hint| hint.tables != 0);
    let mut index_scanning = false;
    let mut segments = Vec::new();
    for segment in IMPLEMENTED_SEGMENTS {
        let mut risk_runnable = false;
        let mut row = SegmentStatus {
            segment,
            unit: unit(segment),
            state: SegmentState::Disabled,
            total: 0,
            done: 0,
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
                    if risk.upstream != 0 {
                        wait(&mut row, WaitCondition::UpstreamPublication, risk.upstream);
                    }
                    row.failed_by_reason = risk.failures;
                    if risk.backfill != 0 {
                        wait(&mut row, WaitCondition::BackfillRequired, risk.backfill);
                    }
                    if risk.stale != 0 {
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
                if let Some(condition) = model.err().or(paused.then_some(WaitCondition::LlmPaused))
                {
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
    Ok(Snapshot {
        status: PipelineStatus {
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
            unpublished,
        },
        index_scanning,
    })
}

pub(super) fn worker_available() -> bool {
    crate::infra::sandbox::install_dirs()
        .is_ok_and(|dirs| crate::infra::sandbox::worker_exe(&dirs.runtime_dir).is_file())
}

pub(super) fn status(
    engine: &Engine,
    params: PipelineStatusParams,
) -> Result<PipelineStatus, CommandError> {
    snapshot(engine, params.project.as_deref()).map(|(_, snapshot)| snapshot.status)
}

pub(super) fn snapshot(
    engine: &Engine,
    project: Option<&str>,
) -> Result<(String, Snapshot), CommandError> {
    let target = search::read_target_with_init(engine, project, false)?;
    let db = target.open()?;
    let archived = target.state == Some(ProjectState::Archived);
    let local = crate::config::resolve(
        &target.locations.data_dir.path,
        engine.env(),
        Some(&target.config),
    )
    .map_err(|_| CommandError::usage("无法读取流水线配置"))?;
    let ocr = crate::commands::parse::ocr_ready(local.config.ocr.enabled, &target.locations, false);
    let mut result = target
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
                )
            }))
        })
        .map_err(db_error)?
        .map_err(db_error)?;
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
    Ok((target.project, result))
}

pub(super) fn stale_documents(
    view: &Query<'_>,
    global: &Query<'_>,
    archived: bool,
) -> Result<u64, SqlError> {
    if archived || !table(view, "ext_doc_state")? {
        return Ok(0);
    }
    ext::count_pipeline_rules_changed(view, global)
}
