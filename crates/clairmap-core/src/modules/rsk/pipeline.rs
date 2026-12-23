//! 风险段的资料级进度与失败视图。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::entity::ProjectionState;
use clairmap_contracts::finding::RiskRulesChanged;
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
    /// 等用户确认后要重算的资料。
    pub stale: u64,
    /// 旧结果还没按现在的规则重算完；重算已经开始时，剩下的在待办与失败里。
    pub rules_changed: Option<RiskRulesChanged>,
    pub failures: Vec<ReasonCount>,
    pub runnable: bool,
}

/// 旧结果要不要重算。状态、覆盖与回执都用这一处的判断。
///
/// 旧发现全已消失、或原来就没有发现时，只看项目记下的规则。
pub(super) fn rules_changed(
    view: &Query<'_>,
    fingerprint: &str,
) -> Result<Option<RiskRulesChanged>, SqlError> {
    let state = store::state(view)?;
    let recalculating = state.recalculating(fingerprint);
    // 全部重算算完能算的以后，还在的旧发现都属于等上游或失败的几份，那两处另有报告。
    let changed = store::computed_by_other_rules(view, &state, fingerprint)?
        || (!recalculating && store::stale(view, fingerprint)? != 0);
    Ok(changed.then_some(RiskRulesChanged { recalculating }))
}

pub(crate) fn status(view: &Query<'_>, global: &Query<'_>) -> Result<PipelineStatus, SqlError> {
    let fingerprint = RiskRules::fingerprint(global, view)?;
    status_with_fingerprint(view, global, &fingerprint)
}

pub(super) fn status_with_fingerprint(
    view: &Query<'_>,
    global: &Query<'_>,
    fingerprint: &str,
) -> Result<PipelineStatus, SqlError> {
    let mut status = status_for(view, fingerprint)?;
    let approved = store::state(view)?.approved(fingerprint);
    let work = pending_work(view, global, approved, fingerprint)?;
    status.pending = work.ready_documents;
    status.upstream = work.waiting_document_count();
    status.runnable = work.runnable();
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
    approved: bool,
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
        ready: waiting.is_empty() && !store::documents_due(view, approved)?,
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
pub(super) struct PendingWork {
    pub(super) ready_documents: u64,
    ready_entities: u64,
    waiting_documents: BTreeSet<String>,
    waiting_entities: BTreeMap<String, String>,
    pii: ProjectPiiWork,
}

impl PendingWork {
    pub(super) fn runnable(&self) -> bool {
        self.ready_documents != 0 || self.ready_entities != 0 || self.pii.ready
    }

    /// 将待分析资料、实体待办的阻塞资料和复核所等的证据资料按 ID 合并。
    pub(super) fn waiting_document_count(&self) -> u64 {
        self.waiting_documents
            .iter()
            .chain(self.waiting_entities.values())
            .chain(&self.pii.waiting)
            .collect::<BTreeSet<_>>()
            .len() as u64
    }

    pub(super) fn waiting_keys(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.waiting_documents
            .iter()
            .map(|id| ("document", id.as_str()))
            .chain(
                self.waiting_entities
                    .keys()
                    .map(|id| ("entity", id.as_str())),
            )
    }
}

pub(super) fn pending_work(
    view: &Query<'_>,
    global: &Query<'_>,
    approved: bool,
    fingerprint: &str,
) -> Result<PendingWork, SqlError> {
    let docs: Vec<_> = store::document_queue(view, approved)?
        .into_iter()
        .filter(|row| row.authorized && row.error.is_none())
        .map(|row| row.document)
        .collect();
    let entities = store::pending_entities(view)?;
    let pii = project_pii_work(view, global, approved)?;
    if docs.is_empty() && entities == 0 {
        return Ok(PendingWork {
            pii,
            ..Default::default()
        });
    }

    let recorded = store::upstream_waits(
        view,
        approved,
        fingerprint,
        graph::publication_generation(view)?,
    )?;
    let sources: Vec<_> = recorded
        .iter()
        .map(|wait| wait.document.clone())
        .chain(docs.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    // 证明刷新或资料退役可能不改变图谱代次，仍按当下的发布状态核对阻塞资料。
    let mut blocked: BTreeSet<_> = graph::risk_waiting_documents(view, global, &sources)?
        .into_iter()
        .collect();
    let account_sources: Vec<_> = recorded
        .iter()
        .filter(|wait| wait.account_support && !blocked.contains(&wait.document))
        .map(|wait| wait.document.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    blocked.extend(graph::risk_waiting_account_documents(
        view,
        global,
        &account_sources,
    )?);

    // 已经有上一版的证据依赖无需逐份重新准备。项目级个人信息有独立的复核范围。
    let republishing = graph::risk_republishing_documents(view)?;
    let mut keys = store::input_keys(view, &republishing)?;
    keys.remove("project_pii");
    let related = store::input_documents(view, &keys)?;
    let mut waiting_documents = BTreeSet::new();
    let mut waiting_entities = BTreeMap::new();
    for wait in recorded
        .into_iter()
        .filter(|wait| blocked.contains(&wait.document))
    {
        if wait.kind == "entity" {
            waiting_entities.insert(wait.id, wait.document);
        } else {
            waiting_documents.insert(wait.id);
        }
    }

    let pending = docs.len() as u64;
    waiting_documents.extend(
        docs.into_iter()
            .filter(|doc| blocked.contains(doc) || related.contains(doc)),
    );
    Ok(PendingWork {
        ready_documents: pending - waiting_documents.len() as u64,
        ready_entities: entities - waiting_entities.len() as u64,
        waiting_documents,
        waiting_entities,
        pii,
    })
}

pub(super) fn status_for(view: &Query<'_>, fingerprint: &str) -> Result<PipelineStatus, SqlError> {
    let approved = store::state(view)?.approved(fingerprint);
    let queue: BTreeSet<_> = store::document_queue(view, approved)?
        .into_iter()
        .filter(|row| row.authorized)
        .map(|row| row.document)
        .collect();
    let mut state = if queue.len() <= 128
        && crate::infra::db::has_migration(view, "rsk", 2)?
        && graph::projection_status(view)?.state == ProjectionState::Current
        && store::stale(view, fingerprint)? == 0
    {
        // 图谱已追平时只核对队列里的交集，普通增量不展开整个项目的资料 ID。
        let mut done = store::indexed_count(view)?;
        let mut queued_current = 0;
        for doc in &queue {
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
    for row in store::failed_queue(view)? {
        *failure_counts.entry(row.reason).or_default() += 1;
    }
    state.failures = failure_counts
        .into_iter()
        .map(|(reason, count)| ReasonCount { reason, count })
        .collect();
    let project = store::state(view)?;
    state.rules_changed = rules_changed(view, fingerprint)?;
    if !project.recalculating(fingerprint)
        && store::computed_by_other_rules(view, &project, fingerprint)?
    {
        // 分不出哪几份是升级后才按新规则算的，全部重算时一起再算。
        state.stale += std::mem::take(&mut state.done);
    } else if state.rules_changed.is_none() {
        state.done += std::mem::take(&mut state.stale);
    }
    if project.project_pii_recheck && !store::legacy_profiles_complete(view)? {
        state.backfill = state.backfill.max(1);
    }
    Ok(state)
}

fn document_progress(
    view: &Query<'_>,
    fingerprint: &str,
    queue: &BTreeSet<String>,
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
        if !queue.contains(id) {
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
        .filter(|id| !published.contains(*id) && !queue.contains(*id))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plt_019_upstream_wait_counts_distinct_documents_across_work_kinds() {
        let work = PendingWork {
            waiting_documents: BTreeSet::from(["doc_a".into(), "doc_b".into()]),
            waiting_entities: BTreeMap::from([
                ("ent_1".into(), "doc_a".into()),
                ("ent_2".into(), "doc_c".into()),
                ("ent_3".into(), "doc_c".into()),
            ]),
            pii: ProjectPiiWork {
                ready: false,
                waiting: vec!["doc_b".into(), "doc_c".into(), "doc_d".into()],
            },
            ..Default::default()
        };
        assert_eq!(work.waiting_document_count(), 4);
    }
}
