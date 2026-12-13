//! 只读汇总使用同一数据库快照。

use std::collections::BTreeMap;

use crate::infra::jobs::JobKind;
use clairmap_contracts::entity::ProjectionState;
use clairmap_contracts::parse_cmd::ReasonCount;
use clairmap_contracts::pipeline::*;
use clairmap_contracts::search::IndexState;

use super::{
    CommandError, Engine, IMPLEMENTED_SEGMENTS, ProjectState, Query, SqlError, db_error, enabled,
    ext, graph, jobs, kinds, sch, search, table,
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
    archived: bool,
    worker: bool,
    stale: bool,
) -> Result<Snapshot, SqlError> {
    let mut index_scanning = false;
    let mut segments = Vec::new();
    for segment in IMPLEMENTED_SEGMENTS {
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
        };
        if !enabled(segment, archived) {
            if segment == PipelineSegment::Llm && !archived {
                wait(&mut row, WaitCondition::LlmDisabled, 0);
            }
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
                if segment == PipelineSegment::Extract && stale {
                    wait(&mut row, WaitCondition::RulesChanged, 0);
                }
            }
            PipelineSegment::Graph => {
                if table(view, "grf_projection_state")? {
                    let counts = graph::pipeline_counts(view)?;
                    row.done = counts.done;
                    row.pending = counts.pending;
                    row.failed_by_reason = counts.failed;
                    if counts.projection.state == ProjectionState::BackfillRequired {
                        wait(&mut row, WaitCondition::BackfillRequired, 0);
                    }
                } else {
                    wait(&mut row, WaitCondition::BackfillRequired, 0);
                }
                if stale {
                    wait(&mut row, WaitCondition::RulesChanged, 0);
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
            _ => {}
        }
        row.failed = row.failed_by_reason.iter().map(|r| r.count).sum();
        row.total = row.done
            + row.running
            + row.pending
            + row.failed
            + row.waiting.iter().map(|w| w.count).sum::<u64>();
        row.state = if row.running != 0 {
            SegmentState::Running
        } else if row.pending == 0 && !row.waiting.is_empty() {
            SegmentState::Waiting
        } else {
            SegmentState::Idle
        };
        segments.push(row);
    }
    Ok(Snapshot {
        status: PipelineStatus {
            caught_up: !index_scanning && segments.iter().all(|s| s.pending + s.running == 0),
            segments,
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
    snapshot(engine, params.project.as_deref()).map(|snapshot| snapshot.status)
}

pub(super) fn snapshot(engine: &Engine, project: Option<&str>) -> Result<Snapshot, CommandError> {
    let target = search::read_target_with_init(engine, project, false)?;
    let db = target.open()?;
    let archived = target.state == Some(ProjectState::Archived);
    let mut result = target
        .registry
        .read(|global| {
            Ok(db.read(|view| {
                let stale = !archived
                    && table(view, "ext_doc_state")?
                    && ext::has_stale_pipeline_input(view, global).unwrap_or(false);
                describe(view, archived, worker_available(), stale)
            }))
        })
        .map_err(db_error)?
        .map_err(db_error)?;
    for row in &mut result.status.segments {
        if let Some(rate) = engine.pipeline_rate(&target.project, row.segment) {
            row.rate_per_min = Some(rate);
            row.eta_secs = Some((60.0 * row.pending as f64 / rate).ceil() as u64);
        }
    }
    Ok(result)
}
