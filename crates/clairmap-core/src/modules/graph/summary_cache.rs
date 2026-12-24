//! 后台按图谱读口径统计项目总量。读首页只取已完成且仍与发布快照相符的计数。

use std::collections::BTreeMap;
use std::time::Instant;

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::entity::ProjectionState;
use clairmap_contracts::graph::GraphTotalsMissing;
use serde::{Deserialize, Serialize};

use super::limit::unpublished;
use super::maintenance::pipeline_due;
use super::read::{RelationFilter, with_page_budget};
use super::{overview, store};
use crate::infra::db::{
    AuditDetail, DbError, GraphReservation, OpSpec, Query, SqlError, meta_get, meta_set,
};
use crate::infra::jobs::{self, JobKind};
use crate::modules::audit::graph_data_revision;
use crate::modules::project::ProjectSession;
use crate::modules::resolve::{self, EvidenceFilter, PageBudget, Position, ReadError, Snapshot};
use crate::runtime::Runtime;

const KEY: &str = "grf_overview_totals_v1";
const CHUNK: u32 = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Input {
    generation: u64,
    revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Summary {
    input: Input,
    /// `Some` 为待扫描的键（空串从头），`None` 表示该侧已读完。
    nodes: Option<String>,
    edges: Option<String>,
    entities: u64,
    relations: u64,
    /// 当前代有失效证据或超过单项核对上限，等输入变化再尝试。
    unavailable: bool,
    /// 前面各片核过的、出处最多的实体。算关系时直接用，不必每片都把几千处证据重核一遍。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    heavy: BTreeMap<String, u64>,
}

impl Summary {
    fn new(input: Input) -> Self {
        Self {
            input,
            nodes: Some(String::new()),
            edges: Some(String::new()),
            entities: 0,
            relations: 0,
            unavailable: false,
            heavy: BTreeMap::new(),
        }
    }

    fn finished(&self) -> bool {
        self.unavailable || (self.nodes.is_none() && self.edges.is_none())
    }

    fn step(&mut self, snap: &Snapshot<'_, '_>) -> Result<(), ReadError> {
        let position = |key: &str| {
            let key = (!key.is_empty()).then(|| key.to_owned());
            Position::new(0, key.into_iter().collect())
        };
        let after =
            |next: Option<Position>| next.map(|p| p.key.into_iter().next().unwrap_or_default());
        if let Some(key) = self.nodes.as_deref() {
            let page = resolve::entity_stats_page(
                snap,
                &position(key),
                CHUNK,
                &EvidenceFilter::default(),
                None,
            )?;
            self.entities += page.items.len() as u64;
            self.nodes = after(page.next);
        } else if let Some(key) = self.edges.as_deref() {
            let page =
                overview::relation_counts(snap, &RelationFilter::default(), &position(key), CHUNK)?;
            self.relations += page.items.iter().map(|row| row.count).sum::<u64>();
            self.edges = after(page.next);
        }
        Ok(())
    }
}

fn saved(view: &Query<'_>, input: &Input) -> Result<Option<Summary>, SqlError> {
    let Some(text) = meta_get(view, KEY)? else {
        return Ok(None);
    };
    let record: Summary = serde_json::from_str(&text).map_err(|_| SqlError::row_shape(0))?;
    Ok((record.input == *input).then_some(record))
}

fn input(view: &Query<'_>, generation: u64) -> Result<Input, SqlError> {
    Ok(Input {
        generation,
        revision: graph_data_revision(view)?,
    })
}

/// 全项目总数；没有时给原因。
pub(crate) fn totals(
    snap: &Snapshot<'_, '_>,
) -> Result<Result<(u64, u64), GraphTotalsMissing>, SqlError> {
    let (_, projection) = store::coverage(snap.view)?;
    if projection.state != ProjectionState::Current {
        let failed = projection.state != ProjectionState::BackfillRequired
            && !pipeline_due(snap.view)?
            && !unpublished(snap.view)?.is_empty();
        return Ok(Err(if failed {
            GraphTotalsMissing::GraphFailed
        } else {
            GraphTotalsMissing::GraphPending
        }));
    }
    if snap.generation != 0 && (snap.ruleset_fingerprint.is_none() || snap.uses_old_rules()) {
        return Ok(Err(GraphTotalsMissing::OutdatedRules));
    }
    // 图谱本身是全的，只是这一页核到了刚变动的证据。
    if snap.projection().state != ProjectionState::Current {
        return Ok(Err(GraphTotalsMissing::GraphPending));
    }
    if snap.generation == 0 {
        return Ok(Ok((0, 0)));
    }
    Ok(
        match saved(snap.view, &input(snap.view, snap.generation)?)?
            .filter(|summary| summary.finished())
        {
            None => Err(GraphTotalsMissing::Counting),
            Some(summary) if summary.unavailable => Err(GraphTotalsMissing::Unavailable),
            Some(summary) => Ok((summary.entities, summary.relations)),
        },
    )
}

pub(crate) fn summary_due(view: &Query<'_>, global: &Query<'_>) -> Result<bool, SqlError> {
    let (generation, projection) = store::coverage(view)?;
    if generation == 0
        || projection.state != ProjectionState::Current
        || !store::has_current_documents(view)?
        || jobs::queued_count_of(view, &[JobKind::Parse, JobKind::Extract])? != 0
    {
        return Ok(false);
    }
    Ok(
        !saved(view, &input(view, generation)?)?.is_some_and(|summary| summary.finished())
            && super::rule_version::verified(global, view)?.is_some(),
    )
}

pub(crate) fn summarize_batch(
    session: &ProjectSession,
    runtime: &Runtime,
    deadline: Instant,
    stopped: &dyn Fn() -> bool,
) -> Result<bool, DbError> {
    let expired = || Instant::now() >= deadline || stopped();
    if expired() {
        return Ok(false);
    }
    let _reservation = GraphReservation::acquire(session.db.path())?;
    let budget = PageBudget {
        exhausted: &expired,
        sql_interrupted: &|| false,
    };
    let planned = runtime.global.read(|global| {
        Ok(session.db.read(|view| {
            with_page_budget(view, global, Some(&budget), |snap| {
                if snap.ruleset_fingerprint.is_none()
                    || snap.projection().state != ProjectionState::Current
                {
                    return Ok(None);
                }
                let input = input(view, snap.generation)?;
                let mut summary = saved(view, &input)?.unwrap_or_else(|| Summary::new(input));
                let before = summary.clone();
                snap.resume_checked(std::mem::take(&mut summary.heavy));
                while !summary.finished() && !expired() {
                    match summary.step(snap) {
                        Ok(()) => summary.unavailable |= !snap.current_supports(),
                        Err(ReadError::Budget) => summary.unavailable = true,
                        Err(error) => return Err(error),
                    }
                    if snap.page_yielded() {
                        break;
                    }
                }
                if !summary.finished() {
                    summary.heavy = snap.checked_heavy();
                }
                Ok((summary != before).then_some(summary))
            })
            .map_err(|error| match error {
                ReadError::Sql(error) => error,
                _ => SqlError::row_shape(0),
            })
        }))
    })??;
    let Some(summary) = planned else {
        return Ok(false);
    };
    let spec = OpSpec::new(AuditAction::GraphProject, session.via)
        .target(&session.id)
        .detail(AuditDetail::new().label("op", "overview_summary"));
    session
        .db
        .write(spec, |tx| {
            let view = tx.query_view();
            let (generation, status) = store::coverage(&view)?;
            if status.state != ProjectionState::Current
                || input(&view, generation)? != summary.input
            {
                return Ok(false);
            }
            let text = serde_json::to_string(&summary).map_err(|_| SqlError::row_shape(0))?;
            meta_set(tx, KEY, &text)
        })
        .map_err(DbError::from)
}
