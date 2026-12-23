//! 显式与后台风险重算。按待办提交派生结果，批次之间可以中断。

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use clairmap_contracts::{
    audit::AuditAction,
    finding::{AnchorKind, FindingRun, FindingType, RiskRunMode},
    ontology::{EntityType, Source},
};
use clairmap_rules::risk::{
    Detection, detect_project_pii, detect_scoped, input_keys, pii_profiles, stable_finding_id,
};

use super::{Error, decision, store};
use crate::{
    infra::{
        crypto::keystore::ClientIdentity,
        db::{AuditDetail, Db, OpHandle, OpSpec, Query, SqlError, Tx},
        ids::HmacIds,
    },
    modules::{
        graph,
        project::{LifecycleLock, ProjectSession},
        resolve::{self, ReadError},
    },
    risk_read::{RiskRules, RiskSnapshot},
};

const BATCH_SIZE: u32 = 32;

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[derive(Default)]
struct ProcessOutcome {
    failed: u64,
    first_batch_fetch_ms: Option<u64>,
    scan_advanced: bool,
}

pub(crate) struct RunOutcome {
    pub(crate) summary: FindingRun,
    pub(crate) scan_advanced: bool,
}

#[cfg(test)]
thread_local! {
    static TEST_PIPELINE_ATTEMPTS: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(super) fn with_test_pipeline_attempts<T>(limit: u32, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<u32>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_PIPELINE_ATTEMPTS.set(self.0);
        }
    }
    let _reset = Reset(TEST_PIPELINE_ATTEMPTS.replace(Some(limit)));
    f()
}

pub(crate) struct RunOptions<'a> {
    pub mode: RiskRunMode,
    pub budget: Option<Duration>,
    pub interrupt: Option<&'a AtomicBool>,
    pub yield_now: &'a dyn Fn() -> bool,
    pub pipeline_batch_size: Option<u32>,
}

struct Prepared {
    generation: u64,
    inputs: PreparedInputs,
    keys: BTreeMap<String, BTreeSet<String>>,
    affected: BTreeSet<String>,
    prior_findings: Vec<String>,
    detection: Detection,
    profiles: BTreeMap<String, store::Profile>,
    by_document: BTreeMap<String, Vec<usize>>,
    by_entity: BTreeMap<String, Vec<usize>>,
    by_id: BTreeMap<String, usize>,
}

struct PreparedInputs {
    documents: Vec<String>,
    account_supports: Vec<String>,
    account_documents: Vec<String>,
}

impl PreparedInputs {
    fn ready(&self, view: &Query<'_>, global: &Query<'_>) -> Result<bool, SqlError> {
        Ok(
            graph::risk_waiting_documents(view, global, &self.documents)?.is_empty()
                && graph::risk_waiting_account_documents(view, global, &self.account_supports)?
                    .is_empty(),
        )
    }
}

#[cfg(test)]
pub(super) fn check_account_support_write_fence(
    session: &ProjectSession,
    global: &Db,
    document: &str,
    replace_parse: impl FnOnce(),
) {
    let ids = HmacIds::new(session.keys.id_key());
    let prepared = global
        .read(|global| {
            Ok(session.db.read(|view| {
                let rules = RiskRules::load(global, view)?;
                let ready = store::pending(view, true, BATCH_SIZE, None, None)?;
                Ok(prepare(
                    view,
                    global,
                    &ids,
                    &rules,
                    &ready,
                    &mut None,
                    || false,
                ))
            }))
        })
        .unwrap()
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(
        prepared
            .inputs
            .account_supports
            .iter()
            .any(|doc| doc == document)
    );
    replace_parse();
    global
        .read(|global| {
            Ok(session
                .db
                .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
                    let view = tx.query_view();
                    assert_eq!(
                        graph::publication_generation(&view)? as u64,
                        prepared.generation
                    );
                    assert!(!prepared.inputs.ready(&view, global)?);
                    Ok::<_, SqlError>(())
                }))
        })
        .unwrap()
        .unwrap();
}

impl Prepared {
    fn new(
        generation: u64,
        inputs: PreparedInputs,
        keys: BTreeMap<String, BTreeSet<String>>,
        affected: BTreeSet<String>,
        prior_findings: Vec<String>,
        detection: Detection,
        profiles: BTreeMap<String, store::Profile>,
    ) -> Self {
        let mut prepared = Self {
            generation,
            inputs,
            keys,
            affected,
            prior_findings,
            detection,
            profiles,
            by_document: BTreeMap::new(),
            by_entity: BTreeMap::new(),
            by_id: BTreeMap::new(),
        };
        for (index, draft) in prepared.detection.findings.iter().enumerate() {
            for id in std::iter::once(&draft.id).chain(&draft.aliases) {
                prepared.by_id.insert(id.clone(), index);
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

fn analysis_read_error(error: graph::RiskReadError) -> Error {
    match error {
        graph::RiskReadError::Read(error) => snapshot_error(error),
        graph::RiskReadError::RelationLimit => Error::RelationLimit,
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
) -> Result<RunOutcome, Error> {
    let started = Instant::now();
    session.db.set_statement_cache_capacity(96);
    let pipeline = options.pipeline_batch_size.is_some();
    if !pipeline {
        session.db.set_writer_page_cache_kib(16 * 1024);
    }
    let ids = HmacIds::new(session.keys.id_key());
    let (rules, has_work, waiting, rules_load_ms) = global.read(|global| {
        Ok(session.db.read(|view| {
            let load_started = Instant::now();
            let rules = RiskRules::load(global, view)?;
            let rules_load_ms = elapsed_ms(load_started);
            let state = store::state(view)?;
            let approved = state.approved(&rules.fingerprint);
            let due = store::due(view, approved)?;
            let work = if due {
                super::pipeline::pending_work(view, global, approved, &rules.fingerprint)?
            } else {
                Default::default()
            };
            // 显式命令可补图谱规则证明。证明失效期间的过滤结果不能带进新快照。
            let refresh = due && !pipeline && graph::rule_proof_due(view, global)?;
            let has_work = (due && (work.runnable() || refresh))
                || match options.mode {
                    RiskRunMode::All => {
                        !graph::published_risk_inputs(view)?.is_empty()
                            || !store::profiles(view)?.is_empty()
                    }
                    RiskRunMode::Stale => store::stale(view, &rules.fingerprint)? != 0,
                    RiskRunMode::RetryFailed => store::pending_counts(view)?.1 != 0,
                    RiskRunMode::Incremental => false,
                };
            let waiting = if !refresh && options.mode == RiskRunMode::Incremental {
                let keys = work.waiting_keys().collect::<Vec<_>>();
                (!keys.is_empty())
                    .then(|| store::encode(&keys))
                    .transpose()?
            } else {
                None
            };
            Ok((rules, has_work, waiting, rules_load_ms))
        }))
    })??;
    let mut result = empty();
    if !has_work {
        summarize(session, global, &rules, pipeline, &mut result)?;
        return Ok(RunOutcome {
            summary: result,
            scan_advanced: false,
        });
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
        waiting.as_deref(),
        started,
        &mut result,
    );
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(error) => {
            op.abort(crate::infra::db::OpError::error_class(&error))?;
            return Err(error);
        }
    };
    summarize(session, global, &rules, pipeline, &mut result)?;
    let mut detail = AuditDetail::new()
        .label("mode", options.mode.as_str())
        .count("documents", result.documents)
        .count("findings_new", result.findings_new)
        .count("findings_changed", result.findings_changed)
        .count("findings_gone", result.findings_gone)
        .count("pending", result.pending)
        .count("rules_load_ms", rules_load_ms);
    if outcome.failed != 0 {
        detail = detail.count("failed", outcome.failed);
    }
    if let Some(ms) = outcome.first_batch_fetch_ms {
        detail = detail.count("first_batch_fetch_ms", ms);
    }
    if result.budget_reached {
        detail = detail.flag("budget_reached", true);
    }
    op.finish_by_ref(detail)?;
    Ok(RunOutcome {
        summary: result,
        scan_advanced: outcome.scan_advanced,
    })
}

fn empty() -> FindingRun {
    FindingRun {
        documents: 0,
        findings_new: 0,
        findings_changed: 0,
        findings_gone: 0,
        pending: 0,
        waiting_upstream: None,
        failed: 0,
        caught_up: false,
        unpublished: None,
        interrupted: false,
        budget_reached: false,
        yielded: false,
    }
}

fn summarize(
    session: &ProjectSession,
    global: &Db,
    rules: &RiskRules,
    pipeline: bool,
    result: &mut FindingRun,
) -> Result<(), Error> {
    let (pending, upstream, failed, caught_up, unpublished) = global.read(|global| {
        Ok(session.db.read(|view| {
            if pipeline {
                let approved = store::state(view)?.approved(&rules.fingerprint);
                let work =
                    super::pipeline::pending_work(view, global, approved, &rules.fingerprint)?;
                return Ok((
                    work.ready_documents,
                    work.waiting_document_count(),
                    store::pending_counts(view)?.1,
                    false,
                    None,
                ));
            }
            let state = super::pipeline::status_with_fingerprint(view, global, &rules.fingerprint)?;
            let failed = state.failures.iter().map(|reason| reason.count).sum();
            let caught_up = !state.runnable
                && state.upstream == 0
                && failed == 0
                && state.backfill == 0
                && state.stale == 0;
            let unpublished = super::unpublished::hint(view, &session.id)?;
            let caught_up = caught_up && unpublished.as_ref().is_none_or(|hint| hint.tables == 0);
            Ok((
                state.pending,
                state.upstream,
                failed,
                caught_up,
                unpublished,
            ))
        }))
    })??;
    result.pending = pending;
    result.waiting_upstream = (upstream != 0).then_some(upstream);
    result.failed = failed;
    result.caught_up = caught_up;
    result.unpublished = unpublished;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn process(
    op: &OpHandle<'_>,
    session: &ProjectSession,
    global: &Db,
    signer: &ClientIdentity,
    ids: &HmacIds,
    rules: &RiskRules,
    options: &RunOptions<'_>,
    waiting: Option<&str>,
    started: Instant,
    result: &mut FindingRun,
) -> Result<ProcessOutcome, Error> {
    let approved = if options.mode == RiskRunMode::Incremental {
        session
            .db
            .read(|view| Ok(store::state(view)?.approved(&rules.fingerprint)))?
    } else {
        global.read(|global| {
            Ok(op.write(|tx| {
                let view = tx.query_view();
                if RiskRules::fingerprint(global, &view)? != rules.fingerprint {
                    return Err(Error::Busy);
                }
                let observed = graph::publication_generation(&view)?;
                schedule(tx, rules, options.mode, observed)?;
                Ok(store::state(&tx.query_view())?.approved(&rules.fingerprint))
            }))
        })??
    };
    let interrupted = || {
        options
            .interrupt
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    };
    #[cfg(test)]
    let attempts = std::cell::Cell::new(0u32);
    let budget_reached = || {
        #[cfg(test)]
        if options.pipeline_batch_size.is_some()
            && let Some(limit) = TEST_PIPELINE_ATTEMPTS.get()
        {
            return attempts.get() >= limit;
        }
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
    let pipeline = options.pipeline_batch_size.is_some();
    if !pipeline && !stopped(result) {
        graph::refresh_rule_proof(&session.db, global, session.via)?;
    }
    let batch_size = options.pipeline_batch_size.unwrap_or_else(|| {
        if options.budget.is_some() {
            BATCH_SIZE
        } else {
            // 无时限的显式重算摊销批量取证与提交开销。
            BATCH_SIZE * 3
        }
    });
    let mut outcome = ProcessOutcome::default();
    let saved = if pipeline {
        session.db.read(store::scan_checkpoint)?
    } else {
        store::ScanCheckpoint::default()
    };
    let mut checkpoint = saved.clone();
    let mut after = saved.after.clone();
    let mut may_wrap = after.is_some();
    let mut single_next = saved.single_next;
    let mut deferred = saved != store::ScanCheckpoint::default();
    let mut batches = Vec::new();
    let mut upstream_waits = Vec::new();
    loop {
        if stopped(result) {
            break;
        }
        let ready = match batches.pop() {
            Some(batch) => batch,
            None => {
                let limit = if std::mem::take(&mut single_next) {
                    1
                } else {
                    batch_size
                };
                let mut batch = session
                    .db
                    .read(|view| store::pending(view, approved, limit, after.as_ref(), waiting))?;
                if let Some(first) = batch.first() {
                    outcome
                        .first_batch_fetch_ms
                        .get_or_insert_with(|| elapsed_ms(started));
                    // 旧规则授权与正常增量不共用写入范围。
                    if let Some(end) = batch.iter().position(|item| item.stale != first.stale) {
                        batch.truncate(end);
                    }
                    after = batch.last().map(store::Pending::position);
                } else {
                    // 本片只扫到队尾。下次从头重查曾经等待的待办。
                    checkpoint = store::ScanCheckpoint::default();
                    if after == saved.after && std::mem::take(&mut may_wrap) {
                        // 恢复发布可能先解开旧水位以前的待办。
                        after = None;
                        continue;
                    }
                    if !session.db.read(store::project_pii_due)? {
                        break;
                    }
                    if !global.read(|global| {
                        Ok(session.db.read(|view| {
                            Ok(super::pipeline::project_pii_work(view, global, approved)?.ready)
                        }))
                    })?? {
                        break;
                    }
                }
                batch
            }
        };
        #[cfg(test)]
        attempts.set(attempts.get() + 1);
        let stale = ready.first().is_some_and(|item| item.stale);
        let mut upstream_wait = None;
        let prepared = global.read(|global| {
            Ok(session.db.read(|view| {
                Ok(prepare(
                    view,
                    global,
                    ids,
                    rules,
                    &ready,
                    &mut upstream_wait,
                    || interrupted() || (options.yield_now)() || (!pipeline && budget_reached()),
                ))
            }))
        })??;
        let prepared = match prepared {
            Ok(Some(plan)) => plan,
            Ok(None) => {
                deferred = true;
                if let [item] = ready.as_slice() {
                    checkpoint.after = Some(item.position());
                    if let Some(wait) = upstream_wait {
                        upstream_waits.push((item.clone(), wait));
                    }
                }
                // 尚未逐项核对的范围留给拆批或下一个时间片。
                split_batch(&mut batches, ready);
                continue;
            }
            Err(Error::Busy) => {
                if !stopped(result) {
                    result.yielded = true;
                }
                break;
            }
            Err(error) => {
                if ready.len() > 1 {
                    deferred = true;
                    split_batch(&mut batches, ready);
                    continue;
                }
                let code = match error {
                    Error::RelationLimit => "relation_limit",
                    Error::Integrity => "integrity",
                    _ => "input_unreadable",
                };
                outcome.failed +=
                    op.write(|tx| store::fail(tx, &ready, code).map_err(Error::from))?;
                if !pipeline && !matches!(error, Error::RelationLimit) {
                    return Err(error);
                }
                checkpoint.after = ready.last().map(store::Pending::position);
                continue;
            }
        };
        let planned_generation =
            i64::try_from(prepared.generation).map_err(|_| Error::Integrity)?;
        let batch = global.read(|global| {
            Ok(op.write(|tx| {
                let view = tx.query_view();
                if graph::publication_generation(&view)? != planned_generation
                    || !store::pending_unchanged(&view, &ready)?
                {
                    return Err(Error::Busy);
                }
                // 重新取得全局快照，核对准备时的规则、授权与所用资料。
                if RiskRules::fingerprint(global, &view)? != rules.fingerprint
                    || (ready.iter().any(|item| item.planned)
                        && !store::state(&view)?.approved(&rules.fingerprint))
                    || !prepared.inputs.ready(&view, global)?
                {
                    return Err(Error::Busy);
                }
                store::initialize_totals(tx)?;
                let mut changes = apply(
                    tx,
                    session,
                    signer,
                    &ready,
                    &prepared,
                    &rules.fingerprint,
                    stale,
                )?;
                for item in &ready {
                    if item.kind == "document" {
                        store::update_input_keys(tx, &item.id, prepared.keys.get(&item.id))?;
                        store::update_profile(
                            tx,
                            &item.id,
                            prepared.profiles.get(&item.id),
                            prepared.detection.document_exclusions.get(&item.id),
                        )?;
                    }
                }
                store::remove_pending(tx, &ready)?;
                let view = tx.query_view();
                let recheck = store::state(&view)?.project_pii_recheck;
                if (prepared.affected.contains("project_pii") || recheck)
                    && (!recheck || store::legacy_profiles_complete(&view)?)
                {
                    if let Some((created, changed, gone)) = refresh_project_pii(
                        tx,
                        global,
                        session,
                        signer,
                        ids,
                        rules,
                        stale && !recheck,
                    )? {
                        if recheck {
                            store::set_project_pii_recheck(tx, false)?;
                        }
                        changes.0 += created;
                        changes.1 += changed;
                        changes.2 += gone;
                    } else if !recheck {
                        store::set_project_pii_recheck(tx, true)?;
                    }
                }
                let exclusion_scopes: BTreeSet<_> = prepared
                    .affected
                    .iter()
                    .filter(|key| key.starts_with("e:"))
                    .cloned()
                    .chain(
                        ready
                            .iter()
                            .filter(|item| item.kind == "document")
                            .map(|item| format!("d:{}", item.id)),
                    )
                    .collect();
                store::update_exclusions(
                    tx,
                    &exclusion_scopes,
                    &prepared.detection.scoped_exclusions,
                )?;
                let view = tx.query_view();
                let state = store::state(&view)?;
                let finished = approved
                    && !store::has_plan(&view, "all")?
                    && !store::has_plan(&view, "stale")?;
                let more = store::due(&view, approved)?;
                if !more {
                    let replace = finished || state.fingerprint.is_none();
                    store::finish_batch(
                        tx,
                        replace.then_some(rules.fingerprint.as_str()),
                        Some(planned_generation),
                        finished,
                    )?;
                }
                Ok::<_, Error>((changes, more))
            }))
        })?;
        match batch {
            Ok(((created, changed, gone), more)) => {
                checkpoint.after = ready.last().map(store::Pending::position);
                result.documents +=
                    ready.iter().filter(|item| item.kind == "document").count() as u64;
                result.findings_new += created;
                result.findings_changed += changed;
                result.findings_gone += gone;
                if !more {
                    checkpoint = store::ScanCheckpoint::default();
                }
                if ready.is_empty() || !more {
                    break;
                }
            }
            Err(error) => {
                let error = Error::from(error);
                if matches!(error, Error::Busy) {
                    result.yielded = true;
                    break;
                }
                if ready.len() > 1 {
                    deferred = true;
                    split_batch(&mut batches, ready);
                    continue;
                }
                let code = if matches!(error, Error::Integrity) {
                    "integrity"
                } else {
                    "internal"
                };
                outcome.failed +=
                    op.write(|tx| store::fail(tx, &ready, code).map_err(Error::from))?;
                if !pipeline || ready.is_empty() {
                    return Err(error);
                }
                checkpoint.after = ready.last().map(store::Pending::position);
            }
        }
    }
    // 遇到拆批且时间片已尽时，下片先检查一个待办，避免反复拆开同一批。
    checkpoint.single_next = !batches.is_empty();
    let save_checkpoint = pipeline && deferred && checkpoint != saved;
    if save_checkpoint || !upstream_waits.is_empty() {
        op.write(|tx| {
            if save_checkpoint {
                store::save_scan_checkpoint(tx, &checkpoint)?;
            }
            for (item, wait) in &upstream_waits {
                store::record_upstream_wait(tx, item, &rules.fingerprint, wait)?;
            }
            Ok::<_, Error>(())
        })?;
    }
    outcome.scan_advanced = save_checkpoint && checkpoint != store::ScanCheckpoint::default();
    Ok(outcome)
}

fn refresh_project_pii(
    tx: &mut Tx<'_>,
    global: &Query<'_>,
    session: &ProjectSession,
    signer: &ClientIdentity,
    ids: &HmacIds,
    rules: &RiskRules,
    stale: bool,
) -> Result<Option<(u64, u64, u64)>, Error> {
    let sign =
        |label: &str, input: &[&[u8]]| ids.labelled(label, input).map_err(|_| Error::Integrity);
    let id = stable_finding_id(
        &sign,
        FindingType::BulkPiiExposure,
        AnchorKind::Project,
        "pii",
    )?;
    let view = tx.query_view();
    let prior = store::finding(&view, &id)?;
    if stale
        && prior
            .as_ref()
            .is_none_or(|row| row.fingerprint == rules.fingerprint)
    {
        return Ok(Some((0, 0, 0)));
    }
    let active = prior.is_some_and(|row| row.active);
    if active && !super::pipeline::pii_publication_waits(&view, global)?.is_empty() {
        return Ok(None);
    }
    let total = store::pii_totals(&view)?;
    let output = detect_project_pii(&rules.pack, &rules.disabled, &sign, &total, || {
        store::pii_summaries(&view).map_err(Error::from)
    })?;
    // 图谱已经发布时，资料摘要仍可能分属不同批次。暂时低于阈值不能证明项目发现消失。
    if active
        && output.findings.is_empty()
        && store::documents_due(&view, store::state(&view)?.approved(&rules.fingerprint))?
    {
        return Ok(None);
    }
    store::update_exclusions(
        tx,
        &BTreeSet::from(["project_pii".to_owned()]),
        &output.scoped_exclusions,
    )?;
    if let Some(draft) = output.findings.first() {
        let (created, changed) = store::persist(tx, draft, &rules.fingerprint)?;
        if !created {
            decision::refresh(tx, &session.id, &draft.id, signer)?;
        }
        Ok(Some((u64::from(created), u64::from(changed), 0)))
    } else {
        Ok(Some((0, 0, u64::from(store::retire(tx, &id)?))))
    }
}

fn split_batch(batches: &mut Vec<Vec<store::Pending>>, mut batch: Vec<store::Pending>) {
    if batch.len() > 1 {
        batches.push(batch.split_off(batch.len() / 2));
        batches.push(batch);
    }
}

fn prepare(
    view: &Query<'_>,
    global: &Query<'_>,
    ids: &HmacIds,
    rules: &RiskRules,
    ready: &[store::Pending],
    upstream_wait: &mut Option<store::UpstreamWait>,
    stopped: impl Fn() -> bool,
) -> Result<Option<Prepared>, Error> {
    let documents: Vec<_> = ready
        .iter()
        .filter(|item| item.kind == "document")
        .map(|item| item.id.clone())
        .collect();
    if !graph::risk_waiting_documents(view, global, &documents)?.is_empty() {
        return Ok(None);
    }
    let mut affected = store::input_keys(view, &documents)?;
    affected.extend(
        ready
            .iter()
            .filter(|item| item.kind == "entity")
            .map(|item| format!("e:{}", item.id)),
    );
    let mut snapshot =
        RiskSnapshot::load(view, global, ids, &documents, &stopped).map_err(analysis_read_error)?;
    let sign = |label: &str, input: &[&[u8]]| ids.labelled(label, input);
    let keys = snapshot
        .with_facts(rules.dictionaries(), |facts| {
            input_keys(facts.facts(), &sign)
        })
        .map_err(|_| Error::Integrity)?;
    affected.extend(keys.values().flatten().cloned());
    let candidates: Vec<_> = affected
        .iter()
        .filter_map(|key| key.strip_prefix("e:"))
        .collect();
    let edited_accounts = resolve::risk_edited_accounts(view, &candidates)?;
    // 账号值的变化也要重算以凭据为锚点的发现。原发现可能已消失，改版资料也可能从未含有口令。
    let account_dependencies = store::account_dependencies(view, &edited_accounts)?;
    affected.extend(account_dependencies.entities);
    let org_keys: BTreeSet<_> = affected
        .iter()
        .filter(|key| key.starts_with("o:"))
        .cloned()
        .collect();
    let org_documents: Vec<_> = store::input_documents(view, &org_keys)?
        .into_iter()
        .collect();
    let org_entities = store::input_keys(view, &org_documents)?;
    affected.extend(org_entities.into_iter().filter(|key| key.starts_with("e:")));
    let entities: Vec<_> = affected
        .iter()
        .filter_map(|key| key.strip_prefix("e:"))
        .collect();
    let targets: Vec<_> = affected
        .iter()
        .filter_map(|key| key.strip_prefix("t:"))
        .collect();
    let prior_findings = store::affected(
        view,
        &store::encode(&documents)?,
        &store::encode(&entities)?,
        &store::encode(&targets)?,
        ready
            .first()
            .is_some_and(|item| item.stale)
            .then_some(rules.fingerprint.as_str()),
        &store::encode(&account_dependencies.documents)?,
    )?;
    let mut input_docs: BTreeSet<_> = documents.iter().cloned().collect();
    input_docs.extend(account_dependencies.documents.iter().cloned());
    for (kind, value) in store::finding_dependencies(view, &prior_findings)? {
        if kind == "d" {
            input_docs.insert(value);
        } else {
            affected.insert(format!("{kind}:{value}"));
        }
    }
    let related_keys = affected
        .iter()
        .filter(|key| key.as_str() != "project_pii")
        .cloned()
        .collect();
    let mut inputs = store::input_documents(view, &related_keys)?;
    inputs.extend(input_docs);
    for doc in &documents {
        inputs.remove(doc);
    }
    let inputs: Vec<_> = inputs.into_iter().collect();
    // 旧证据或共用锚点所在资料仍在换版时，暂缓整个受影响范围。
    if let Some(document) = graph::risk_waiting_documents(view, global, &inputs)?
        .into_iter()
        .next()
    {
        *upstream_wait = Some(store::UpstreamWait {
            document,
            generation: snapshot.generation,
            account_support: false,
        });
        return Ok(None);
    }
    if !inputs.is_empty() {
        let related = RiskSnapshot::load(view, global, ids, &inputs, &stopped)
            .map_err(analysis_read_error)?;
        snapshot.include(related);
    }
    let account_supports: Vec<_> = snapshot.account_support_documents.iter().cloned().collect();
    if let Some(document) = graph::risk_waiting_account_documents(view, global, &account_supports)?
        .into_iter()
        .next()
    {
        *upstream_wait = Some(store::UpstreamWait {
            document,
            generation: snapshot.generation,
            account_support: true,
        });
        return Ok(None);
    }
    snapshot.with_facts(rules.dictionaries(), |facts| {
        let facts = facts.facts();
        let mut detection = detect_scoped(&rules.pack, facts, &rules.disabled, &sign)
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
                let id = stable_finding_id(&sign, draft.finding_type, AnchorKind::Entity, basis)
                    .map_err(|_| Error::Integrity)?;
                if id != draft.id && !draft.alias_anchors.contains_key(&id) {
                    draft.aliases.push(id.clone());
                    draft.alias_anchors.insert(id, basis.clone());
                }
            }
        }
        Ok(Some(Prepared::new(
            snapshot.generation,
            PreparedInputs {
                documents: documents.into_iter().chain(inputs).collect(),
                account_supports,
                account_documents: account_dependencies.documents,
            },
            keys,
            affected,
            prior_findings,
            detection,
            profiles(facts),
        )))
    })
}

#[allow(clippy::too_many_arguments)]
fn apply(
    tx: &mut Tx<'_>,
    session: &ProjectSession,
    signer: &ClientIdentity,
    ready: &[store::Pending],
    prepared: &Prepared,
    fp: &str,
    stale: bool,
) -> Result<(u64, u64, u64), Error> {
    let docs: BTreeSet<_> = ready
        .iter()
        .filter(|s| s.kind == "document")
        .map(|s| s.id.as_str())
        .collect();
    let entities: BTreeSet<_> = prepared
        .affected
        .iter()
        .filter_map(|key| key.strip_prefix("e:"))
        .collect();
    let mut affected: BTreeSet<_> = prepared.prior_findings.iter().cloned().collect();
    let mut selected: BTreeSet<_> = affected
        .iter()
        .filter_map(|id| prepared.by_id.get(id).copied())
        .collect();
    if !stale {
        for id in docs {
            selected.extend(prepared.by_document.get(id).into_iter().flatten());
        }
        // 隐藏内容按资料成发现，其中的账号是否高权限可以由另一份资料的支持决定。
        for doc in &prepared.inputs.account_documents {
            selected.extend(
                prepared
                    .by_document
                    .get(doc)
                    .into_iter()
                    .flatten()
                    .filter(|index| {
                        prepared.detection.findings[**index].finding_type
                            == FindingType::SensitiveHiddenContent
                    }),
            );
        }
        for id in entities {
            selected.extend(
                prepared
                    .by_entity
                    .get(id)
                    .into_iter()
                    .flatten()
                    .filter(|index| {
                        let draft = &prepared.detection.findings[**index];
                        draft.anchor.kind == AnchorKind::Entity
                            && draft.canonical_entity.as_ref().is_some_and(|entity| {
                                prepared.affected.contains(&format!("e:{entity}"))
                            })
                    }),
            );
        }
        selected.extend(
            prepared
                .detection
                .findings
                .iter()
                .enumerate()
                .filter_map(|(i, draft)| {
                    (draft.anchor.kind == AnchorKind::Target
                        && prepared
                            .affected
                            .contains(&format!("t:{}", draft.anchor.key)))
                    .then_some(i)
                }),
        );
    }
    let selected: Vec<_> = selected
        .into_iter()
        .map(|index| &prepared.detection.findings[index])
        .collect();
    let fresh = store::fresh_ids(&tx.query_view(), &selected)?;
    let fresh_drafts: Vec<_> = selected
        .iter()
        .copied()
        .filter(|draft| fresh.contains(draft.id.as_str()))
        .collect();
    store::persist_fresh(tx, &fresh_drafts, fp)?;
    let mut changes = (fresh_drafts.len() as u64, 0, 0);
    for draft in selected {
        affected.remove(&draft.id);
        if fresh.contains(draft.id.as_str()) {
            continue;
        }
        for id in &draft.aliases {
            affected.remove(id);
        }
        let (created, changed) = store::persist(tx, draft, fp)?;
        if !created || !draft.aliases.is_empty() {
            decision::refresh(tx, &session.id, &draft.id, signer)?;
        }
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
                    pii: None,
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
    for (doc, pii) in pii_profiles(facts) {
        if let Some(profile) = rows.get_mut(&doc) {
            profile.pii = Some(pii);
        }
    }
    rows
}

/// 小实验：一组旧决定照算以后，哪几条发现会消失、降级。
/// 在一个写事务里照真实路径做决定、重算风险，记下结果后整笔回滚，不靠推。
/// 审计里只留一条，`mode` 写 `rehearsal`，和真的重算分得开。
#[cfg(test)]
pub(super) mod rehearsal {
    use super::*;
    use crate::infra::db::OpError;

    pub(in crate::modules::rsk) type Rows = BTreeMap<String, (bool, i64)>;

    /// 事务只能靠报错回滚，所以结果从错误里带出来。
    #[derive(Debug)]
    enum Rollback {
        Done(Rows),
        Failed(String),
    }

    impl std::fmt::Display for Rollback {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("只试算，不提交")
        }
    }

    impl std::error::Error for Rollback {}

    impl OpError for Rollback {
        fn error_class(&self) -> &'static str {
            "rehearsal"
        }
    }

    impl From<Error> for Rollback {
        fn from(error: Error) -> Self {
            Self::Failed(format!("{error:?}"))
        }
    }

    impl From<SqlError> for Rollback {
        fn from(error: SqlError) -> Self {
            Self::Failed(error.to_string())
        }
    }

    pub(in crate::modules::rsk) fn rows(view: &Query<'_>) -> Result<Rows, SqlError> {
        Ok(view
            .query_all(
                "SELECT id,active,severity FROM rsk_finding WHERE deleted=0 AND id=canonical_id",
                &[],
                |r| Ok((r.get_text(0)?, (r.get_i64(1)? != 0, r.get_i64(2)?))),
            )?
            .into_iter()
            .collect())
    }

    /// 试算的结果和占着写锁的时间。
    #[derive(Debug)]
    pub(in crate::modules::rsk) struct Rehearsal {
        pub(in crate::modules::rsk) rows: Rows,
        pub(in crate::modules::rsk) decided: Duration,
        pub(in crate::modules::rsk) locked: Duration,
    }

    /// `leaving` 在算完、回滚之前调用，测试用它模拟这时被杀。
    pub(in crate::modules::rsk) fn rehearse(
        session: &ProjectSession,
        global: &Db,
        signer: &ClientIdentity,
        decisions: u64,
        decide: impl FnOnce(&mut Tx<'_>, &Query<'_>) -> Result<(), String>,
        leaving: impl FnOnce(),
    ) -> Result<Rehearsal, String> {
        let ids = HmacIds::new(session.keys.id_key());
        let mut decided = Duration::ZERO;
        let mut started = Instant::now();
        let error = global
            .read(|global| {
                Ok(session.db.rehearse(|tx| {
                    started = Instant::now();
                    decide(tx, global).map_err(Rollback::Failed)?;
                    decided = started.elapsed();
                    let rules = RiskRules::load(global, &tx.query_view())?;
                    loop {
                        let ready =
                            store::pending(&tx.query_view(), true, BATCH_SIZE * 3, None, None)?;
                        if ready.is_empty() {
                            break;
                        }
                        let prepared = prepare(
                            &tx.query_view(),
                            global,
                            &ids,
                            &rules,
                            &ready,
                            &mut None,
                            || false,
                        )?
                        .ok_or_else(|| Rollback::Failed("还有资料在等上游".into()))?;
                        let fingerprint = &rules.fingerprint;
                        store::initialize_totals(tx)?;
                        apply(tx, session, signer, &ready, &prepared, fingerprint, false)?;
                        for item in ready.iter().filter(|item| item.kind == "document") {
                            store::update_input_keys(tx, &item.id, prepared.keys.get(&item.id))?;
                            store::update_profile(
                                tx,
                                &item.id,
                                prepared.profiles.get(&item.id),
                                prepared.detection.document_exclusions.get(&item.id),
                            )?;
                        }
                        store::remove_pending(tx, &ready)?;
                        if prepared.affected.contains("project_pii") {
                            refresh_project_pii(tx, global, session, signer, &ids, &rules, false)?;
                        }
                    }
                    let rows = rows(&tx.query_view())?;
                    leaving();
                    Err(Rollback::Done(rows))
                }))
            })
            .map_err(|e| e.to_string())?;
        let locked = started.elapsed();
        let rows = match error {
            crate::infra::db::WriteError::Op(Rollback::Done(rows)) => Ok(rows),
            crate::infra::db::WriteError::Op(Rollback::Failed(error)) => Err(error),
            error => Err(error.to_string()),
        }?;
        session
            .db
            .record_event(
                OpSpec::new(AuditAction::RiskAnalyze, session.via)
                    .target(&session.id)
                    .detail(
                        AuditDetail::new()
                            .label("mode", "rehearsal")
                            .count("decisions", decisions),
                    ),
                clairmap_contracts::audit::Outcome::Success,
            )
            .map_err(|e| e.to_string())?;
        Ok(Rehearsal {
            rows,
            decided,
            locked,
        })
    }
}
