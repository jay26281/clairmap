//! 显式风险重算。按待办提交派生结果，批次之间可以中断。

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use clairmap_contracts::{
    audit::AuditAction,
    entity::ProjectionState,
    finding::{AnchorKind, FindingRun, RiskRunMode},
    ontology::{EntityType, Source},
};
use clairmap_rules::risk::{Detection, FindingDraft, detect, stable_finding_id};

use super::{Error, decision, store};
use crate::{
    infra::{
        crypto::keystore::ClientIdentity,
        db::{AuditDetail, Db, OpHandle, OpSpec, Query, Tx},
        ids::HmacIds,
    },
    modules::{
        graph,
        project::{LifecycleLock, ProjectSession},
        resolve::ReadError,
    },
    risk_read::{self, RiskRules, RiskSnapshot},
};

const BATCH_SIZE: u32 = 32;

pub(crate) struct RunOptions<'a> {
    pub mode: RiskRunMode,
    pub budget: Option<Duration>,
    pub interrupt: Option<&'a AtomicBool>,
}

pub(crate) fn snapshot_error(error: ReadError) -> Error {
    match error {
        ReadError::Budget | ReadError::StaleCursor => Error::Busy,
        ReadError::Sql(error) => error.into(),
        ReadError::Usage => Error::Integrity,
    }
}

fn generation(view: &Query<'_>, global: &Query<'_>, current: bool) -> Result<i64, Error> {
    graph::with_snapshot(view, global, |snap| {
        if current && snap.projection().state != ProjectionState::Current {
            return Err(ReadError::Budget);
        }
        i64::try_from(snap.generation).map_err(|_| crate::infra::db::SqlError::row_shape(0).into())
    })
    .map_err(snapshot_error)
}

fn plan(
    view: &Query<'_>,
    rules: &RiskRules,
    mode: RiskRunMode,
    graph_generation: i64,
) -> Result<Vec<String>, Error> {
    let state = store::state(view)?;
    let (pending, _) = store::pending_counts(view)?;
    if state.mode.as_deref() == Some(mode.as_str())
        && pending != 0
        && state.target_fingerprint.as_deref() == Some(&rules.fingerprint)
        && state.target_graph_generation == Some(graph_generation)
    {
        return Ok(Vec::new());
    }
    match mode {
        RiskRunMode::All => {
            let docs: BTreeSet<_> = risk_read::documents(view)?
                .into_iter()
                .chain(store::profiles(view)?)
                .collect();
            Ok(docs.into_iter().collect())
        }
        RiskRunMode::Stale => Ok(store::stale_documents(view, &rules.fingerprint)?),
        RiskRunMode::RetryFailed => Ok(Vec::new()),
        RiskRunMode::Incremental => {
            if state.fingerprint.is_none()
                || (pending != 0 && state.mode.is_none())
                || state.graph_generation == Some(graph_generation)
            {
                return Ok(Vec::new());
            }
            // 上游事务登记接通前，以图代次核对资料集合。规则变更期间只补增删范围，
            // 既有资料的发现等显式重算，直到上游能逐份登记变化。
            let live: BTreeSet<_> = risk_read::documents(view)?.into_iter().collect();
            let profiled: BTreeSet<_> = store::profiles(view)?.into_iter().collect();
            if state.fingerprint.as_deref() == Some(&rules.fingerprint) {
                Ok(live.union(&profiled).cloned().collect())
            } else {
                Ok(live.symmetric_difference(&profiled).cloned().collect())
            }
        }
    }
}

pub(crate) fn run(
    session: &ProjectSession,
    global: &Db,
    signer: &ClientIdentity,
    options: RunOptions<'_>,
    lifecycle: LifecycleLock,
) -> Result<FindingRun, Error> {
    global.read(|global| Ok(run_snapshot(session, global, signer, options, lifecycle)))?
}

fn empty() -> FindingRun {
    FindingRun {
        documents: 0,
        findings_new: 0,
        findings_changed: 0,
        findings_gone: 0,
        pending: 0,
        failed: 0,
        caught_up: false,
        interrupted: false,
        budget_reached: false,
        yielded: false,
    }
}

fn run_snapshot(
    session: &ProjectSession,
    global: &Query<'_>,
    signer: &ClientIdentity,
    mut options: RunOptions<'_>,
    lifecycle: LifecycleLock,
) -> Result<FindingRun, Error> {
    let started = Instant::now();
    let ids = HmacIds::new(session.keys.id_key());
    let (rules, state, counts) = session.db.read(|view| {
        Ok((
            RiskRules::load(global, view)?,
            store::state(view)?,
            store::pending_counts(view)?,
        ))
    })?;
    let mut result = empty();
    if matches!(
        options.mode,
        RiskRunMode::Incremental | RiskRunMode::RetryFailed
    ) {
        if state
            .target_fingerprint
            .as_deref()
            .is_some_and(|target| target != rules.fingerprint)
        {
            result.pending = counts.0;
            result.failed = counts.1;
            result.caught_up = counts == (0, 0)
                && session
                    .db
                    .read(|view| Ok(risk_read::documents(view)?.is_empty()))?;
            return Ok(result);
        }
        if options.mode == RiskRunMode::Incremental && counts.0 != 0 {
            options.mode = match state.mode.as_deref() {
                Some("all") => RiskRunMode::All,
                Some("stale") => RiskRunMode::Stale,
                Some("retry_failed") => RiskRunMode::RetryFailed,
                _ => RiskRunMode::Incremental,
            };
        }
    }
    let planned = session.db.read(|view| {
        Ok(generation(view, global, false)
            .and_then(|generation| plan(view, &rules, options.mode, generation)))
    })??;
    let retry = options.mode == RiskRunMode::RetryFailed && counts.1 != 0;
    if counts.0 == 0 && planned.is_empty() && !retry {
        result.failed = counts.1;
        result.caught_up = counts.1 == 0
            && session.db.read(|view| {
                Ok((|| -> Result<_, Error> {
                    if risk_read::documents(view)?.is_empty() {
                        return Ok(true);
                    }
                    let state = store::state(view)?;
                    let generation = match generation(view, global, true) {
                        Ok(generation) => generation,
                        Err(Error::Busy) => return Ok(false),
                        Err(error) => return Err(error),
                    };
                    Ok(state.fingerprint.as_deref() == Some(&rules.fingerprint)
                        && state.graph_generation == Some(generation)
                        && store::stale(view, &rules.fingerprint)? == 0)
                })())
            })??;
        return Ok(result);
    }
    let mut op = session.db.begin_op(
        OpSpec::new(AuditAction::RiskAnalyze, session.via)
            .target(&session.id)
            .exclusive()
            .detail(AuditDetail::new().label("mode", options.mode.as_str())),
    )?;
    // 长操作已登记，归档与删除会检查登记，无须继续占用全局生命周期锁。
    drop(lifecycle);
    let outcome = process(
        &op,
        session,
        global,
        signer,
        &ids,
        &rules,
        &options,
        started,
        &mut result,
    );
    if let Err(error) = outcome {
        op.abort(crate::infra::db::OpError::error_class(&error))?;
        return Err(error);
    }
    let (pending, failed) = session.db.read(store::pending_counts)?;
    result.pending = pending;
    result.failed = failed;
    result.caught_up = pending == 0 && failed == 0;
    let detail = AuditDetail::new()
        .label("mode", options.mode.as_str())
        .count("documents", result.documents)
        .count("findings_new", result.findings_new)
        .count("findings_changed", result.findings_changed)
        .count("findings_gone", result.findings_gone)
        .count("pending", result.pending);
    op.finish_by_ref(detail)?;
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
fn process(
    op: &OpHandle<'_>,
    session: &ProjectSession,
    global: &Query<'_>,
    signer: &ClientIdentity,
    ids: &HmacIds,
    rules: &RiskRules,
    options: &RunOptions<'_>,
    started: Instant,
    result: &mut FindingRun,
) -> Result<(), Error> {
    let (planned_generation, replace_fingerprint) = op.write(|tx| {
        let observed = generation(&tx.query_view(), global, false)?;
        let state = store::state(&tx.query_view())?;
        let docs = plan(&tx.query_view(), rules, options.mode, observed)?;
        if options.mode == RiskRunMode::RetryFailed {
            store::retry(tx)?;
        } else {
            super::enqueue(tx, &docs, &[], options.mode.as_str())?;
        }
        store::set_mode(tx, options.mode, &rules.fingerprint, observed)?;
        let replace_fingerprint = matches!(options.mode, RiskRunMode::All | RiskRunMode::Stale)
            || options.mode == RiskRunMode::RetryFailed
                && state.fingerprint.is_none()
                && state.target_fingerprint.as_deref() == Some(&rules.fingerprint);
        Ok::<_, Error>((observed, replace_fingerprint))
    })?;
    let interrupted = || {
        options
            .interrupt
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    };
    let budget_reached = || {
        options
            .budget
            .is_some_and(|budget| started.elapsed() >= budget)
    };
    let stopped = |result: &mut FindingRun| {
        result.interrupted = interrupted();
        result.budget_reached = !result.interrupted && budget_reached();
        result.interrupted || result.budget_reached
    };
    if stopped(result) {
        return Ok(());
    }
    let plan = session.db.read(|view| {
        Ok(
            RiskSnapshot::load(view, global, ids, || interrupted() || budget_reached())
                .map(|snapshot| {
                    let sign = |label: &str, input: &[&[u8]]| ids.labelled(label, input);
                    snapshot.with_facts(rules.dictionaries(), |facts| {
                        let mut detection =
                            detect(&rules.pack, facts.facts(), &rules.disabled, &sign)
                                .map_err(|_| Error::Integrity)?;
                        for draft in &mut detection.findings {
                            let Some(aliases) = draft
                                .canonical_entity
                                .as_ref()
                                .and_then(|id| snapshot.legacy.get(id))
                            else {
                                continue;
                            };
                            for basis in aliases {
                                let id = stable_finding_id(
                                    &sign,
                                    draft.finding_type,
                                    AnchorKind::Entity,
                                    basis,
                                )
                                .map_err(|_| Error::Integrity)?;
                                if id != draft.id && !draft.alias_anchors.contains_key(&id) {
                                    draft.aliases.push(id.clone());
                                    draft.alias_anchors.insert(id, basis.clone());
                                }
                            }
                        }
                        Ok((snapshot.generation, detection, profiles(facts.facts())))
                    })
                })
                .map_err(snapshot_error)
                .and_then(|r| r),
        )
    })?;
    let (snapshot_generation, detection, profiles) = match plan {
        Ok(plan) => plan,
        Err(Error::Busy) => {
            result.yielded = !stopped(result);
            return Ok(());
        }
        Err(error) => {
            op.write(|tx| store::fail(tx, "input_unreadable").map_err(Error::from))?;
            return Err(error);
        }
    };
    if i64::try_from(snapshot_generation).ok() != Some(planned_generation) {
        result.yielded = true;
        return Ok(());
    }
    let completed_generation = matches!(options.mode, RiskRunMode::All | RiskRunMode::Incremental)
        .then_some(planned_generation);
    let completed_fingerprint = replace_fingerprint.then_some(rules.fingerprint.as_str());
    let mut applied = BTreeSet::new();
    loop {
        if stopped(result) {
            break;
        }
        let batch = op.write(|tx| {
            if generation(&tx.query_view(), global, true)? != planned_generation {
                return Err(Error::Busy);
            }
            let ready = store::pending(&tx.query_view(), BATCH_SIZE)?;
            if ready.is_empty() {
                store::complete(tx, completed_fingerprint, completed_generation, &detection)?;
                return Ok(None);
            }
            let changes = apply(
                tx,
                session,
                signer,
                &ready,
                &detection,
                &rules.fingerprint,
                options.mode == RiskRunMode::Stale,
                &mut applied,
            )?;
            for item in &ready {
                if item.kind == "document" {
                    store::update_profile(
                        tx,
                        &item.id,
                        profiles.get(&item.id),
                        detection.document_exclusions.get(&item.id),
                    )?;
                }
                store::remove_pending(tx, item)?;
            }
            if store::pending_counts(&tx.query_view())?.0 == 0 {
                store::complete(tx, completed_fingerprint, completed_generation, &detection)?;
            }
            Ok::<_, Error>(Some((ready, changes)))
        });
        match batch {
            Ok(Some((ready, (created, changed, gone)))) => {
                result.documents +=
                    ready.iter().filter(|item| item.kind == "document").count() as u64;
                result.findings_new += created;
                result.findings_changed += changed;
                result.findings_gone += gone;
                if session.db.read(store::pending_counts)?.0 == 0 {
                    break;
                }
            }
            Ok(None) => break,
            Err(error) => {
                let error = Error::from(error);
                if matches!(error, Error::Busy) {
                    result.yielded = true;
                    break;
                }
                op.write(|tx| store::fail(tx, "integrity").map_err(Error::from))?;
                return Err(error);
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn apply(
    tx: &mut Tx<'_>,
    session: &ProjectSession,
    signer: &ClientIdentity,
    ready: &[store::Pending],
    detection: &Detection,
    fp: &str,
    stale: bool,
    applied: &mut BTreeSet<String>,
) -> Result<(u64, u64, u64), Error> {
    let docs: BTreeSet<_> = ready
        .iter()
        .filter(|s| s.kind == "document")
        .map(|s| s.id.as_str())
        .collect();
    let entities: BTreeSet<_> = ready
        .iter()
        .filter(|s| s.kind == "entity")
        .map(|s| s.id.as_str())
        .collect();
    let mut affected: BTreeSet<_> = store::affected(
        &tx.query_view(),
        &store::encode(&docs)?,
        &store::encode(&entities)?,
        stale.then_some(fp),
    )?
    .into_iter()
    .collect();
    let matches =
        |draft: &FindingDraft| match draft.anchor.kind {
            AnchorKind::Project if !docs.is_empty() => true,
            AnchorKind::Document if docs.contains(draft.anchor.key.as_str()) => true,
            AnchorKind::Entity
                if draft
                    .canonical_entity
                    .as_deref()
                    .is_some_and(|id| entities.contains(id)) =>
            {
                true
            }
            _ => {
                draft.evidence.iter().any(|e| {
                    store::evidence_document(&e.reference).is_some_and(|d| docs.contains(d))
                }) || draft
                    .impact
                    .iter()
                    .any(|i| entities.contains(i.id.as_str()))
            }
        };
    let selected: Vec<_> = detection
        .findings
        .iter()
        .filter(|draft| {
            if stale {
                return affected.contains(&draft.id)
                    || draft.aliases.iter().any(|id| affected.contains(id));
            }
            matches(draft)
                || affected.contains(&draft.id)
                || draft.aliases.iter().any(|id| affected.contains(id))
        })
        .collect();
    let mut changes = (0, 0, 0);
    for draft in selected {
        affected.remove(&draft.id);
        for id in &draft.aliases {
            affected.remove(id);
        }
        if !applied.insert(draft.id.clone()) {
            continue;
        }
        let (created, changed) = store::persist(tx, draft, fp)?;
        decision::refresh(tx, &session.id, &draft.id, signer)?;
        changes.0 += u64::from(created);
        changes.1 += u64::from(changed);
    }
    for id in affected {
        changes.2 += u64::from(store::retire(tx, &id)?);
    }
    Ok(changes)
}

fn profiles(facts: clairmap_rules::risk::Facts<'_>) -> BTreeMap<String, store::Profile> {
    let mut rows: BTreeMap<_, _> = facts
        .documents
        .iter()
        .map(|doc| {
            (
                doc.id.to_owned(),
                store::Profile {
                    revision: String::new(),
                    counts: BTreeMap::new(),
                    pii: BTreeMap::new(),
                },
            )
        })
        .collect();
    let canonical: BTreeMap<_, _> = facts
        .entities
        .iter()
        .map(|entity| (entity.basis_id, entity.canonical_id))
        .collect();
    let mut counted = BTreeSet::new();
    for mention in facts
        .mentions
        .iter()
        .filter(|m| m.live && !m.rejected && m.source != Source::Human)
    {
        let Some(profile) = rows.get_mut(mention.document) else {
            continue;
        };
        if let Ok(hlc) = mention.revision.hlc.pack() {
            let revision = format!("{hlc:019}");
            if revision > profile.revision {
                profile.revision = revision;
            }
        }
        let Some(id) = mention.basis_entity.and_then(|id| canonical.get(id)) else {
            continue;
        };
        let category = match mention.kind {
            EntityType::IdCard | EntityType::BankCard => "sensitive_pii",
            EntityType::Phone | EntityType::Email => "general_pii",
            EntityType::Credential
            | EntityType::AccessKey
            | EntityType::PrivateKey
            | EntityType::ConnectionString
            | EntityType::PasswordHash
            | EntityType::Webhook => "credential",
            _ => continue,
        };
        if counted.insert((mention.document, *id, category)) {
            *profile.counts.entry(category.into()).or_default() += 1;
            if category.ends_with("_pii") && mention.confidence >= 0.5 {
                profile.pii.insert((*id).to_owned(), category);
            }
        }
    }
    for reference in facts.external_refs {
        if let Some(profile) = rows.get_mut(reference.document) {
            *profile
                .counts
                .entry("external_reference".into())
                .or_default() += 1;
        }
    }
    rows
}
