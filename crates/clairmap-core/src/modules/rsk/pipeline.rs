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
    pub upstream: u64,
    pub stale: u64,
    pub failures: Vec<ReasonCount>,
    pub runnable: bool,
}

pub(crate) fn status(view: &Query<'_>, global: &Query<'_>) -> Result<PipelineStatus, SqlError> {
    let fingerprint = RiskRules::fingerprint(global, view)?;
    let mut status = status_for(view, &fingerprint)?;
    let docs = if status.pending > 0 {
        let approved = store::state(view)?.approved(&fingerprint);
        document_work(view, global, approved, &fingerprint)?
    } else {
        DocumentWork::default()
    };
    let pii = project_pii_work(view, global)?;
    status.pending = docs.ready;
    status.upstream = docs
        .waiting
        .into_iter()
        .chain(pii.waiting)
        .collect::<BTreeSet<_>>()
        .len() as u64;
    status.runnable = docs.ready != 0 || store::entity_due(view)? || pii.ready;
    Ok(status)
}

#[derive(Default)]
pub(super) struct ProjectPiiWork {
    pub(super) ready: bool,
    waiting: Vec<String>,
}

pub(super) fn project_pii_work(
    view: &Query<'_>,
    global: &Query<'_>,
) -> Result<ProjectPiiWork, SqlError> {
    if !store::project_pii_due(view)? {
        return Ok(ProjectPiiWork::default());
    }
    let waiting = if store::has_active_project_pii(view)? {
        pii_publication_waits(view, global)?
    } else {
        Vec::new()
    };
    Ok(ProjectPiiWork {
        ready: waiting.is_empty(),
        waiting,
    })
}

pub(super) fn pii_publication_waits(
    view: &Query<'_>,
    global: &Query<'_>,
) -> Result<Vec<String>, SqlError> {
    if graph::risk_projection_current(view, global)? {
        return Ok(Vec::new());
    }
    graph::risk_waiting_documents(view, global, &store::project_pii_documents(view)?)
}

#[derive(Default)]
pub(super) struct DocumentWork {
    pub(super) waiting: BTreeSet<String>,
    pub(super) ready: u64,
}

pub(super) fn document_work(
    view: &Query<'_>,
    global: &Query<'_>,
    approved: bool,
    fingerprint: &str,
) -> Result<DocumentWork, SqlError> {
    let docs: Vec<_> = store::document_queue(view, approved)?
        .into_iter()
        .filter(|row| row.authorized && row.error.is_none())
        .map(|row| row.document)
        .collect();
    if docs.is_empty() {
        return Ok(DocumentWork::default());
    }

    let recorded = store::upstream_waits(
        view,
        approved,
        fingerprint,
        graph::publication_generation(view)?,
    )?;
    let sources: Vec<_> = recorded
        .iter()
        .map(|(_, blocker)| blocker.clone())
        .chain(docs.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    // 证明刷新或资料退役可能不改变图谱代次，仍按当下的发布状态核对阻塞资料。
    let blocked: BTreeSet<_> = graph::risk_waiting_documents(view, global, &sources)?
        .into_iter()
        .collect();

    // 已经有上一版的证据依赖无需逐份重新准备。项目级个人信息有独立的复核范围。
    let republishing = graph::risk_republishing_documents(view)?;
    let mut keys = store::input_keys(view, &republishing)?;
    keys.remove("project_pii");
    let related = store::input_documents(view, &keys)?;
    let mut waiting: BTreeSet<_> = recorded
        .into_iter()
        .filter(|(_, blocker)| blocked.contains(blocker))
        .map(|(doc, _)| doc)
        .collect();

    let pending = docs.len() as u64;
    waiting.extend(
        docs.into_iter()
            .filter(|doc| blocked.contains(doc) || related.contains(doc)),
    );
    Ok(DocumentWork {
        ready: pending - waiting.len() as u64,
        waiting,
    })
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
    state.pending = queue.into_values().filter(Option::is_none).count() as u64;
    for row in store::failed_queue(view)? {
        *failure_counts.entry(row.reason).or_default() += 1;
    }
    state.failures = failure_counts
        .into_iter()
        .map(|(reason, count)| ReasonCount { reason, count })
        .collect();
    let recheck = store::state(view)?.project_pii_recheck;
    if recheck && !store::legacy_profiles_complete(view)? {
        state.backfill = state.backfill.max(1);
    }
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
    store::failed_queue(view)
}

pub(crate) fn retry_failure(tx: &mut Tx<'_>, row: &FailureRow) -> Result<bool, SqlError> {
    let kind = if row.document.is_empty() {
        "entity"
    } else {
        "document"
    };
    store::retry_scope(tx, kind, &row.id)
}
