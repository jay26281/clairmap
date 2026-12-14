//! 显式与后台风险重算。按待办提交派生结果，批次之间可以中断。

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use clairmap_contracts::{
    audit::AuditAction,
    finding::{AnchorKind, FindingRun, RiskRunMode},
    ontology::{EntityType, Source},
};
use clairmap_rules::risk::{Detection, detect, stable_finding_id};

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
    risk_read::{RiskRules, RiskSnapshot},
};

const BATCH_SIZE: u32 = 32;

pub(crate) struct RunOptions<'a> {
    pub mode: RiskRunMode,
    pub budget: Option<Duration>,
    pub interrupt: Option<&'a AtomicBool>,
    pub yield_now: &'a dyn Fn() -> bool,
    pub preparation: Option<&'a BatchPreparation>,
}

/// 一次驱动内复用已检测的同一图代次，避免按写批反复扫描。
#[derive(Default)]
pub(crate) struct BatchPreparation(RefCell<Option<Rc<Prepared>>>);

struct Prepared {
    generation: u64,
    fingerprint: String,
    detection: Detection,
    profiles: BTreeMap<String, store::Profile>,
    by_document: BTreeMap<String, Vec<usize>>,
    by_entity: BTreeMap<String, Vec<usize>>,
    by_id: BTreeMap<String, usize>,
    project: Vec<usize>,
}

impl Prepared {
    fn new(
        generation: u64,
        fingerprint: &str,
        detection: Detection,
        profiles: BTreeMap<String, store::Profile>,
    ) -> Self {
        let mut prepared = Self {
            generation,
            fingerprint: fingerprint.to_owned(),
            detection,
            profiles,
            by_document: BTreeMap::new(),
            by_entity: BTreeMap::new(),
            by_id: BTreeMap::new(),
            project: Vec::new(),
        };
        for (index, draft) in prepared.detection.findings.iter().enumerate() {
            for id in std::iter::once(&draft.id).chain(&draft.aliases) {
                prepared.by_id.insert(id.clone(), index);
            }
            if draft.anchor.kind == AnchorKind::Project {
                prepared.project.push(index);
            }
            let mut docs = draft.documents.iter().collect::<BTreeSet<_>>();
            if draft.anchor.kind == AnchorKind::Document {
                docs.insert(&draft.anchor.key);
            }
            for doc in docs {
                prepared
                    .by_document
                    .entry(doc.clone())
                    .or_default()
                    .push(index);
            }
            let entities: BTreeSet<_> = draft
                .canonical_entity
                .iter()
                .chain(
                    draft
                        .impact
                        .iter()
                        .filter(|item| item.entity_type.is_some())
                        .map(|item| &item.id),
                )
                .collect();
            for entity in entities {
                prepared
                    .by_entity
                    .entry(entity.clone())
                    .or_default()
                    .push(index);
            }
        }
        prepared
    }
}

pub(crate) fn snapshot_error(error: ReadError) -> Error {
    match error {
        ReadError::Budget | ReadError::StaleCursor => Error::Busy,
        ReadError::Sql(error) => error.into(),
        ReadError::Usage => Error::Integrity,
    }
}

fn schedule(
    tx: &mut Tx<'_>,
    rules: &RiskRules,
    mode: RiskRunMode,
    graph_generation: i64,
) -> Result<(), Error> {
    match mode {
        RiskRunMode::Incremental => return Ok(()),
        RiskRunMode::RetryFailed => return Ok(store::retry(tx)?),
        RiskRunMode::All | RiskRunMode::Stale => {}
    }
    let view = tx.query_view();
    let state = store::state(&view)?;
    if state.approved(&rules.fingerprint)
        && state.mode.as_deref() == Some(mode.as_str())
        && store::has_plan(&view, mode.as_str())?
    {
        return Ok(());
    }
    let docs = match mode {
        RiskRunMode::All => graph::published_risk_inputs(&view)?
            .into_iter()
            .map(|(doc, _)| doc)
            .chain(store::profiles(&view)?)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>(),
        _ => store::stale_documents(&view, &rules.fingerprint)?,
    };
    if docs.is_empty() {
        return Ok(());
    }
    if !state.approved(&rules.fingerprint) || mode == RiskRunMode::All {
        store::discard_plan(tx, "all")?;
        store::discard_plan(tx, "stale")?;
    }
    for doc in docs {
        store::enqueue_plan(tx, &doc, mode.as_str())?;
    }
    let approved_mode =
        if state.approved(&rules.fingerprint) && state.mode.as_deref() == Some("all") {
            RiskRunMode::All
        } else {
            mode
        };
    store::set_mode(tx, approved_mode, &rules.fingerprint, graph_generation)?;
    Ok(())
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
    options: RunOptions<'_>,
    lifecycle: LifecycleLock,
) -> Result<FindingRun, Error> {
    let started = Instant::now();
    let ids = HmacIds::new(session.keys.id_key());
    let (rules, has_work) = session.db.read(|view| {
        let rules = RiskRules::load(global, view)?;
        let state = store::state(view)?;
        let has_work = store::due(view, state.approved(&rules.fingerprint))?
            || match options.mode {
                RiskRunMode::All => {
                    !graph::published_risk_inputs(view)?.is_empty()
                        || !store::profiles(view)?.is_empty()
                }
                RiskRunMode::Stale => store::stale(view, &rules.fingerprint)? != 0,
                RiskRunMode::RetryFailed => store::pending_counts(view)?.1 != 0,
                RiskRunMode::Incremental => false,
            };
        Ok((rules, has_work))
    })?;
    let mut result = empty();
    if !has_work {
        summarize(session, &rules, &mut result)?;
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
    summarize(session, &rules, &mut result)?;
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

fn summarize(
    session: &ProjectSession,
    rules: &RiskRules,
    result: &mut FindingRun,
) -> Result<(), Error> {
    let state = session
        .db
        .read(|view| super::pipeline::status_for(view, &rules.fingerprint))?;
    result.pending = state.pending;
    result.failed = state.failures.iter().map(|reason| reason.count).sum();
    result.caught_up =
        !state.runnable && result.failed == 0 && state.backfill == 0 && state.stale == 0;
    Ok(())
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
    let (planned_generation, approved) = if options.mode == RiskRunMode::Incremental {
        session.db.read(|view| {
            Ok((
                graph::publication_generation(view)?,
                store::state(view)?.approved(&rules.fingerprint),
            ))
        })?
    } else {
        op.write(|tx| {
            let observed = graph::publication_generation(&tx.query_view())?;
            schedule(tx, rules, options.mode, observed)?;
            Ok::<_, Error>((
                observed,
                store::state(&tx.query_view())?.approved(&rules.fingerprint),
            ))
        })?
    };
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
        result.yielded = !result.interrupted && !result.budget_reached && (options.yield_now)();
        result.interrupted || result.budget_reached || result.yielded
    };
    let pipeline = options.preparation.is_some();
    if interrupted() || (options.yield_now)() || (!pipeline && budget_reached()) {
        stopped(result);
        return Ok(());
    }
    let saved = options
        .preparation
        .and_then(|work| work.0.borrow().as_ref().cloned())
        .filter(|work| {
            i64::try_from(work.generation).ok() == Some(planned_generation)
                && work.fingerprint == rules.fingerprint
        });
    let prepared = if let Some(saved) = saved {
        Ok(saved)
    } else {
        session.db.read(|view| {
            Ok(RiskSnapshot::load(view, global, ids, || {
                interrupted() || (options.yield_now)() || (!pipeline && budget_reached())
            })
            .map(|snapshot| {
                let sign = |label: &str, input: &[&[u8]]| ids.labelled(label, input);
                snapshot.with_facts(rules.dictionaries(), |facts| {
                    let mut detection = detect(&rules.pack, facts.facts(), &rules.disabled, &sign)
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
                    Ok(Rc::new(Prepared::new(
                        snapshot.generation,
                        &rules.fingerprint,
                        detection,
                        profiles(facts.facts()),
                    )))
                })
            })
            .map_err(snapshot_error)
            .and_then(|r| r))
        })?
    };
    let prepared = match prepared {
        Ok(plan) => plan,
        Err(Error::Busy) => {
            if !stopped(result) {
                result.yielded = true;
            }
            return Ok(());
        }
        Err(error) => {
            let ready = session
                .db
                .read(|view| store::pending(view, approved, BATCH_SIZE))?;
            let code = if matches!(error, Error::Integrity) {
                "integrity"
            } else {
                "input_unreadable"
            };
            op.write(|tx| store::fail(tx, &ready, code).map_err(Error::from))?;
            return if pipeline { Ok(()) } else { Err(error) };
        }
    };
    if i64::try_from(prepared.generation).ok() != Some(planned_generation) {
        result.yielded = true;
        return Ok(());
    }
    if let Some(cache) = options.preparation {
        cache.0.replace(Some(Rc::clone(&prepared)));
    }
    let mut applied = BTreeSet::new();
    loop {
        if interrupted() || (options.yield_now)() || (!pipeline && budget_reached()) {
            stopped(result);
            break;
        }
        let ready = session
            .db
            .read(|view| store::pending(view, approved, BATCH_SIZE))?;
        if ready.is_empty() {
            break;
        }
        let batch = op.write(|tx| {
            if graph::publication_generation(&tx.query_view())? != planned_generation {
                return Err(Error::Busy);
            }
            let mut changes = (0, 0, 0);
            for stale in [false, true] {
                let scopes = ready
                    .iter()
                    .filter(|item| item.stale == stale)
                    .collect::<Vec<_>>();
                if !scopes.is_empty() {
                    let delta = apply(
                        tx,
                        session,
                        signer,
                        &scopes,
                        &prepared,
                        &rules.fingerprint,
                        stale,
                        &mut applied,
                    )?;
                    changes.0 += delta.0;
                    changes.1 += delta.1;
                    changes.2 += delta.2;
                }
            }
            for item in &ready {
                if item.kind == "document" {
                    store::update_profile(
                        tx,
                        &item.id,
                        prepared.profiles.get(&item.id),
                        prepared.detection.document_exclusions.get(&item.id),
                    )?;
                }
                store::remove_pending(tx, item)?;
            }
            let view = tx.query_view();
            let state = store::state(&view)?;
            let finished =
                approved && !store::has_plan(&view, "all")? && !store::has_plan(&view, "stale")?;
            if !store::due(&view, approved)? {
                let replace = finished || state.fingerprint.is_none();
                store::finish_batch(
                    tx,
                    replace.then_some(rules.fingerprint.as_str()),
                    Some(planned_generation),
                    &prepared.detection,
                    finished,
                )?;
            }
            Ok::<_, Error>(changes)
        });
        match batch {
            Ok((created, changed, gone)) => {
                result.documents +=
                    ready.iter().filter(|item| item.kind == "document").count() as u64;
                result.findings_new += created;
                result.findings_changed += changed;
                result.findings_gone += gone;
                if pipeline && budget_reached() {
                    break;
                }
            }
            Err(error) => {
                let error = Error::from(error);
                if matches!(error, Error::Busy) {
                    result.yielded = true;
                    break;
                }
                let code = if matches!(error, Error::Integrity) {
                    "integrity"
                } else {
                    "internal"
                };
                op.write(|tx| store::fail(tx, &ready, code).map_err(Error::from))?;
                return if pipeline { Ok(()) } else { Err(error) };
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
    ready: &[&store::Pending],
    prepared: &Prepared,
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
    let mut selected: BTreeSet<_> = affected
        .iter()
        .filter_map(|id| prepared.by_id.get(id).copied())
        .collect();
    if !stale {
        if !docs.is_empty() {
            selected.extend(&prepared.project);
        }
        for id in docs {
            selected.extend(prepared.by_document.get(id).into_iter().flatten());
        }
        for id in entities {
            selected.extend(prepared.by_entity.get(id).into_iter().flatten());
        }
    }
    let mut changes = (0, 0, 0);
    for index in selected {
        let draft = &prepared.detection.findings[index];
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
