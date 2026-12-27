//! 风险段的资料级进度与失败视图。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::entity::ProjectionState;
use clairmap_contracts::finding::RiskRulesChanged;
use clairmap_contracts::parse_cmd::ReasonCount;

use super::store;
use crate::{
    infra::{
        db::{Query, SqlError, Tx},
        jobs::{self, FailureRow},
    },
    modules::{graph, ingest},
    risk_read::RiskRules,
};

#[derive(Default)]
pub(crate) struct PipelineStatus {
    pub done: u64,
    pub pending: u64,
    /// `pending` 是哪几份。
    pub ready: Vec<String>,
    pub backfill: u64,
    pub upstream: u64,
    /// 还是旧规则的结果、又没有待办的资料：要用户启动全部重算。
    pub stale: u64,
    pub rules_changed: Option<RiskRulesChanged>,
    pub failures: Vec<ReasonCount>,
    pub runnable: bool,
}

/// 分析过而现在的结果不是按这一版规则算的资料。
///
/// 等上游和失败的不在内：它们有待办，解除以后就按这一版规则算，另行报告。
pub(super) struct OtherRules {
    /// 没有待办，要用户启动全部重算。
    pub(super) unplanned: u64,
    /// 待办里的，轮到就按这一版规则算。
    queued: Vec<String>,
    /// 资料都算过了，项目级的大量个人信息还排着复核。
    project: bool,
}

impl OtherRules {
    /// `old` 是 [`store::documents_by_other_rules`]。一条命令里几处都要用，只查一遍。
    pub(super) fn load(
        view: &Query<'_>,
        approved: bool,
        fingerprint: &str,
        old: &BTreeSet<String>,
    ) -> Result<Self, SqlError> {
        let mut unplanned = old.clone();
        let mut queued = Vec::new();
        if !unplanned.is_empty() {
            for row in store::document_queue(view, approved)? {
                if (row.authorized || row.error.is_some())
                    && unplanned.remove(&row.document)
                    && row.error.is_none()
                {
                    queued.push(row.document);
                }
            }
        }
        Ok(Self {
            unplanned: unplanned.len() as u64,
            queued,
            project: store::project_pii_due(view)?
                && store::project_pii_by_other_rules(view, fingerprint)?,
        })
    }

    /// 旧结果要不要重算。状态、覆盖与回执都用这一处的判断。
    pub(super) fn changed(&self, work: &PendingWork) -> Option<RiskRulesChanged> {
        let recalculating = self
            .queued
            .iter()
            .any(|doc| !work.waiting_documents.contains(doc))
            // 剩下的资料都在等上游时复核也只能等，算作等上游：现在没有命令能让它往前走。
            || (self.project
                && work.pii.waiting.is_empty()
                && (work.pii.ready || work.ready_documents != 0));
        (self.unplanned != 0 || recalculating).then_some(RiskRulesChanged {
            recalculating: self.unplanned == 0,
            documents: self.unplanned,
        })
    }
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
    let old = store::documents_by_other_rules(view, fingerprint, store::stale(view, fingerprint)?)?;
    let mut status = status_for(view, fingerprint, &old)?;
    let approved = store::state(view)?.approved(fingerprint);
    let work = pending_work(view, global, approved, fingerprint)?;
    status.pending = work.ready_documents;
    status.upstream = work.waiting_document_count();
    status.runnable = work.runnable();
    status.rules_changed = OtherRules::load(view, approved, fingerprint, &old)?.changed(&work);
    status.ready = work.ready;
    Ok(status)
}

/// 还没处理完的资料，和删掉以后还没清完的。
#[derive(Clone, Copy, Default)]
pub(crate) struct Unfinished {
    /// 一份只数一次：重新排解析时，图谱里可能还排着它上一次的结果。删掉的不算，用户手里已经没有这份了。
    count: u64,
    /// 删掉的资料还排着：清完以前，剩下的结果可能还会变。
    pub(crate) cleaning: bool,
}

impl Unfinished {
    pub(crate) fn any(self) -> bool {
        self.count != 0 || self.cleaning
    }

    pub(crate) fn count(self) -> Option<u64> {
        (self.count != 0).then_some(self.count)
    }
}

/// `ready` 是可以推进的风险待办；等上游的那些已经数在前面几段里。
///
/// 刚登记、还没解析的资料既没有风险待办，也没有发布过，只看这两样会把排着队的项目当成算完了。
pub(crate) fn unfinished(view: &Query<'_>, ready: &[String]) -> Result<Unfinished, SqlError> {
    let mut queued: BTreeSet<_> = jobs::unfinished_documents(view)?.into_iter().collect();
    queued.extend(graph::queued_documents(view)?);
    queued.extend(ready.iter().cloned());
    if queued.is_empty() {
        return Ok(Unfinished::default());
    }
    let gone = ingest::gone_among(view, &queued)?.len() as u64;
    Ok(Unfinished {
        count: queued.len() as u64 - gone,
        cleaning: gone != 0,
    })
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
    /// `ready_documents` 是哪几份。
    pub(super) ready: Vec<String>,
    ready_entities: u64,
    waiting_documents: BTreeSet<String>,
    waiting_entities: BTreeMap<String, String>,
    pii: ProjectPiiWork,
}

impl PendingWork {
    pub(super) fn runnable(&self) -> bool {
        self.ready_documents != 0 || self.ready_entities != 0 || self.pii.ready
    }

    /// 没有资料待办，只剩实体或项目级的可以接着算。
    pub(super) fn shared_only(&self) -> bool {
        self.ready_documents == 0 && self.runnable()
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
        docs.iter()
            .filter(|doc| blocked.contains(*doc) || related.contains(*doc))
            .cloned(),
    );
    Ok(PendingWork {
        ready_documents: pending - waiting_documents.len() as u64,
        ready: docs
            .into_iter()
            .filter(|doc| !waiting_documents.contains(doc))
            .collect(),
        ready_entities: entities - waiting_entities.len() as u64,
        waiting_documents,
        waiting_entities,
        pii,
    })
}

/// `old` 同 [`OtherRules::load`]。
pub(super) fn status_for(
    view: &Query<'_>,
    fingerprint: &str,
    old: &BTreeSet<String>,
) -> Result<PipelineStatus, SqlError> {
    let approved = store::state(view)?.approved(fingerprint);
    let queue: BTreeSet<_> = store::document_queue(view, approved)?
        .into_iter()
        // 失败的只计入失败，它原来的计划已经作废时也一样。
        .filter(|row| row.authorized || row.error.is_some())
        .map(|row| row.document)
        .collect();
    let mut state = if queue.len() <= 128
        && crate::infra::db::has_migration(view, "rsk", 2)?
        && graph::projection_status(view)?.state == ProjectionState::Current
        && old.is_empty()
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
        document_progress(view, old, &queue)?
    };
    let mut failure_counts = BTreeMap::new();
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
    Ok(state)
}

fn document_progress(
    view: &Query<'_>,
    old: &BTreeSet<String>,
    queue: &BTreeSet<String>,
) -> Result<PipelineStatus, SqlError> {
    let published: BTreeSet<_> = graph::published_risk_inputs(view)?
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let backfill = store::indexed_profiles(view)?
        .into_iter()
        .collect::<BTreeSet<_>>();
    let mut state = PipelineStatus {
        // 正在换版、暂时没有发布的也算；已注销的没有分析记录。
        stale: old.difference(queue).count() as u64,
        ..Default::default()
    };
    for id in &published {
        if !queue.contains(id) {
            if !backfill.contains(id) {
                state.backfill += 1;
            } else if !old.contains(id) {
                state.done += 1;
            }
        }
    }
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
