//! 风险段的资料级进度与失败视图。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::entity::ProjectionState;
use clairmap_contracts::parse_cmd::ReasonCount;

use super::store;
use crate::{
    infra::{
        db::{Query, SqlError, Tx},
        jobs::FailureRow,
    },
    modules::graph,
    risk_read::RiskRules,
};

#[derive(Default)]
pub(crate) struct PipelineStatus {
    pub done: u64,
    pub pending: u64,
    pub backfill: u64,
    pub stale: u64,
    pub failures: Vec<ReasonCount>,
    pub runnable: bool,
}

pub(crate) fn status(view: &Query<'_>, global: &Query<'_>) -> Result<PipelineStatus, SqlError> {
    status_for(view, &RiskRules::fingerprint(global, view)?)
}

pub(super) fn status_for(view: &Query<'_>, fingerprint: &str) -> Result<PipelineStatus, SqlError> {
    let approved = store::state(view)?.approved(fingerprint);
    let queue: BTreeMap<_, _> = store::document_queue(view, approved)?
        .into_iter()
        .filter(|row| row.authorized)
        .map(|row| (row.document, row.error))
        .collect();
    let mut state = if queue.len() <= 128
        && crate::infra::db::has_migration(view, "rsk", 2)?
        && graph::projection_status(view)?.state == ProjectionState::Current
        && store::stale(view, fingerprint)? == 0
    {
        // 图谱已追平时只核对队列里的交集，普通增量不展开整个项目的资料 ID。
        let mut done = store::indexed_count(view)?;
        let mut queued_current = 0;
        for doc in queue.keys() {
            done -= u64::from(store::profile_indexed(view, doc)?);
            queued_current += u64::from(graph::risk_input(view, doc)?.is_some());
        }
        PipelineStatus {
            done,
            backfill: graph::published_risk_count(view)?.saturating_sub(done + queued_current),
            ..Default::default()
        }
    } else {
        document_progress(view, fingerprint, &queue)?
    };
    let mut failure_counts = BTreeMap::new();
    for error in queue.into_values() {
        if let Some(reason) = error {
            *failure_counts.entry(reason).or_default() += 1;
        } else {
            state.pending += 1;
        }
    }
    state.failures = failure_counts
        .into_iter()
        .map(|(reason, count)| ReasonCount { reason, count })
        .collect();
    state.runnable = state.pending != 0 || store::due(view, approved)?;
    Ok(state)
}

fn document_progress(
    view: &Query<'_>,
    fingerprint: &str,
    queue: &BTreeMap<String, Option<String>>,
) -> Result<PipelineStatus, SqlError> {
    let published: BTreeSet<_> = graph::published_risk_inputs(view)?
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let backfill = store::indexed_profiles(view)?
        .into_iter()
        .collect::<BTreeSet<_>>();
    let stale = store::stale_documents(view, fingerprint)?
        .into_iter()
        .collect::<BTreeSet<_>>();
    let mut state = PipelineStatus::default();
    for id in &published {
        if !queue.contains_key(id) {
            if !backfill.contains(id) {
                state.backfill += 1;
            } else if stale.contains(id) {
                state.stale += 1;
            } else {
                state.done += 1;
            }
        }
    }
    // 退役资料的旧证据也可授权重算。
    state.stale += stale
        .iter()
        .filter(|id| !published.contains(*id) && !queue.contains_key(*id))
        .count() as u64;
    Ok(state)
}

pub(crate) fn failures(view: &Query<'_>) -> Result<Vec<FailureRow>, SqlError> {
    Ok(store::document_queue(view, true)?
        .into_iter()
        .filter_map(|row| {
            Some(FailureRow {
                id: row.document.clone(),
                document: row.document,
                reason: row.error?,
                stamp: row.stamp,
                attempts: 0,
                channel: None,
            })
        })
        .collect())
}

pub(crate) fn retry_document(tx: &mut Tx<'_>, doc: &str) -> Result<bool, SqlError> {
    store::retry_document(tx, doc)
}
