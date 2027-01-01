//! 显式与后台风险重算。按待办提交派生结果，批次之间可以中断。

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use clairmap_contracts::{
    audit::AuditAction,
    finding::{AnchorKind, FindingRun, FindingState, FindingType, RiskChange, RiskRunMode},
    ontology::{EntityType, Source},
};
use clairmap_rules::risk::{
    Detection, FindingDraft, counted_values, detect_project_pii, detect_scoped, input_keys,
    pii_profiles, stable_finding_id,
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
    risk_read::{LoadedRiskRules, RiskRules, RiskSnapshot},
};

const BATCH_SIZE: u32 = 32;
/// 一次写事务的证据上限。超过后按发现拆段，避免单个事务长时间占写锁。
const EVIDENCE_SEGMENT_LIMIT: usize = 2_500;
/// 写风险时写连接留多少库页。
const WRITER_CACHE_KIB: u32 = 16 * 1024;
/// 牵连的旧发现超过这么多条时，这一批改留 `WIDE_CACHE_KIB`，写完还原。
const WIDE_FINDINGS: usize = 256;
const WIDE_CACHE_KIB: u32 = 64 * 1024;

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[derive(Default)]
struct ProcessOutcome {
    failed: u64,
    first_batch_fetch_ms: Option<u64>,
    scan_advanced: bool,
}

struct SegmentOutcome {
    changes: (u64, u64, u64),
    written: BTreeSet<String>,
    #[cfg(test)]
    materialized: BTreeSet<String>,
    more: bool,
    count_only: BTreeSet<String>,
}

struct SegmentBatch {
    changes: (u64, u64, u64),
    written: BTreeSet<String>,
    more: bool,
    count_only: BTreeSet<String>,
    #[cfg(test)]
    materialized: BTreeSet<String>,
}

struct ApplyOutcome {
    changes: (u64, u64, u64),
    written: BTreeSet<String>,
    #[cfg(test)]
    materialized: BTreeSet<String>,
}

fn severity_label(severity: clairmap_contracts::common::Severity) -> &'static str {
    match severity {
        clairmap_contracts::common::Severity::Critical => "严重",
        clairmap_contracts::common::Severity::High => "高",
        clairmap_contracts::common::Severity::Medium => "中",
        clairmap_contracts::common::Severity::Low => "低",
        clairmap_contracts::common::Severity::Info => "提示",
    }
}

fn finding_label(
    finding: &store::Finding,
) -> Result<(String, String, clairmap_contracts::common::Severity), SqlError> {
    let payload = finding.payload()?;
    Ok((
        payload.title,
        format!(
            "{} {:.2}",
            severity_label(payload.severity.level),
            payload.score.score
        ),
        payload.severity.level,
    ))
}

fn collect_risk_changes(
    view: &Query<'_>,
    before: &BTreeMap<String, (String, String, clairmap_contracts::common::Severity)>,
    tracked: &BTreeSet<String>,
) -> Result<Vec<RiskChange>, SqlError> {
    struct OrderedChange {
        change: RiskChange,
        category: u8,
        severity: clairmap_contracts::common::Severity,
    }
    let mut changes = Vec::new();
    for id in tracked {
        let Some(current) = store::finding(view, id)? else {
            continue;
        };
        if let Some((old_title, old_label, old_severity)) = before.get(id) {
            let (title, new_label, new_severity) = if current.active {
                finding_label(&current)?
            } else {
                (old_title.clone(), "已消失".to_owned(), *old_severity)
            };
            if old_title == &title && old_label == &new_label {
                continue;
            }
            let category = if !current.active {
                0
            } else if old_severity > &new_severity {
                1
            } else {
                2
            };
            changes.push(OrderedChange {
                change: RiskChange {
                    id: id.clone(),
                    title,
                    from: old_label.clone(),
                    to: new_label,
                },
                category,
                severity: *old_severity,
            });
        } else if current.active {
            let (title, label, severity) = finding_label(&current)?;
            changes.push(OrderedChange {
                change: RiskChange {
                    id: id.clone(),
                    title,
                    from: "新增".to_owned(),
                    to: label,
                },
                category: 2,
                severity,
            });
        }
    }
    changes.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| b.severity.cmp(&a.severity))
            .then_with(|| a.change.id.cmp(&b.change.id))
    });
    Ok(changes.into_iter().map(|item| item.change).collect())
}

fn project_pii_finding_id(ids: &HmacIds) -> Result<String, Error> {
    let sign = |label: &str, input: &[&[u8]]| ids.labelled(label, input);
    stable_finding_id(
        &sign,
        FindingType::BulkPiiExposure,
        AnchorKind::Project,
        "pii",
    )
    .map_err(|_| Error::Integrity)
}

pub(crate) struct RunOutcome {
    pub(crate) summary: FindingRun,
    pub(crate) scan_advanced: bool,
}

#[cfg(test)]
type TestSegmentCountAction = Box<dyn FnMut(usize)>;
#[cfg(test)]
type TestSegmentWrittenAction = Box<dyn FnMut(&BTreeSet<String>)>;

#[cfg(test)]
thread_local! {
    static TEST_PIPELINE_ATTEMPTS: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    static TEST_EVIDENCE_LIMIT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    static TEST_SEGMENT_STOP_AFTER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    static TEST_SEGMENT_ACTION: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
    static TEST_SEGMENT_RELEASED: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
    static TEST_SEGMENT_BEGIN: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
    #[allow(clippy::type_complexity)]
    static TEST_SEGMENT_COUNT: std::cell::RefCell<Option<TestSegmentCountAction>> = const { std::cell::RefCell::new(None) };
    #[allow(clippy::type_complexity)]
    static TEST_SEGMENT_WRITTEN: std::cell::RefCell<Option<TestSegmentWrittenAction>> = const { std::cell::RefCell::new(None) };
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

#[cfg(test)]
pub(super) fn reset_test_pipeline_checkpoint(session: &ProjectSession) {
    session
        .db
        .write(
            OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
            |tx| store::save_scan_checkpoint(tx, &Default::default()),
        )
        .unwrap();
}

fn evidence_segment_limit() -> usize {
    #[cfg(test)]
    if let Some(limit) = TEST_EVIDENCE_LIMIT.with(std::cell::Cell::get) {
        return limit;
    }
    EVIDENCE_SEGMENT_LIMIT
}

#[cfg(test)]
pub(super) fn with_test_evidence_segment_limit<T>(limit: usize, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<usize>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_EVIDENCE_LIMIT.with(|cell| cell.set(self.0));
        }
    }
    let _reset = Reset(TEST_EVIDENCE_LIMIT.with(|cell| cell.replace(Some(limit))));
    f()
}

#[cfg(test)]
fn test_segment_stop_after(segment: usize) -> bool {
    TEST_SEGMENT_STOP_AFTER.with(|cell| cell.get().is_some_and(|stop| stop == segment))
}

#[cfg(test)]
pub(super) fn with_test_segment_stop_after<T>(segment: usize, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<usize>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_SEGMENT_STOP_AFTER.with(|cell| cell.set(self.0));
        }
    }
    let _reset = Reset(TEST_SEGMENT_STOP_AFTER.with(|cell| cell.replace(Some(segment))));
    f()
}

#[cfg(test)]
pub(super) fn with_test_segment_action<T>(
    action: impl FnMut() + 'static,
    f: impl FnOnce() -> T,
) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_SEGMENT_ACTION.with(|cell| *cell.borrow_mut() = None);
        }
    }
    TEST_SEGMENT_ACTION.with(|cell| *cell.borrow_mut() = Some(Box::new(action)));
    let _reset = Reset;
    f()
}

#[cfg(test)]
pub(super) fn with_test_segment_released<T>(
    action: impl FnMut() + 'static,
    f: impl FnOnce() -> T,
) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_SEGMENT_RELEASED.with(|cell| *cell.borrow_mut() = None);
        }
    }
    TEST_SEGMENT_RELEASED.with(|cell| *cell.borrow_mut() = Some(Box::new(action)));
    let _reset = Reset;
    f()
}

#[cfg(test)]
pub(super) fn with_test_segment_begin<T>(
    action: impl FnMut() + 'static,
    f: impl FnOnce() -> T,
) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_SEGMENT_BEGIN.with(|cell| *cell.borrow_mut() = None);
        }
    }
    TEST_SEGMENT_BEGIN.with(|cell| *cell.borrow_mut() = Some(Box::new(action)));
    let _reset = Reset;
    f()
}

#[cfg(test)]
pub(super) fn with_test_segment_count<T>(
    action: impl FnMut(usize) + 'static,
    f: impl FnOnce() -> T,
) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_SEGMENT_COUNT.with(|cell| *cell.borrow_mut() = None);
        }
    }
    TEST_SEGMENT_COUNT.with(|cell| *cell.borrow_mut() = Some(Box::new(action)));
    let _reset = Reset;
    f()
}

#[cfg(test)]
pub(super) fn with_test_segment_written<T>(
    action: impl FnMut(&BTreeSet<String>) + 'static,
    f: impl FnOnce() -> T,
) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_SEGMENT_WRITTEN.with(|cell| *cell.borrow_mut() = None);
        }
    }
    TEST_SEGMENT_WRITTEN.with(|cell| *cell.borrow_mut() = Some(Box::new(action)));
    let _reset = Reset;
    f()
}

#[cfg(test)]
fn test_segment_action() {
    TEST_SEGMENT_ACTION.with(|cell| {
        if let Some(action) = cell.borrow_mut().as_mut() {
            action();
        }
    });
}

#[cfg(test)]
fn test_segment_released() {
    TEST_SEGMENT_RELEASED.with(|cell| {
        if let Some(action) = cell.borrow_mut().as_mut() {
            action();
        }
    });
}

#[cfg(test)]
fn test_segment_begin() {
    TEST_SEGMENT_BEGIN.with(|cell| {
        if let Some(action) = cell.borrow_mut().as_mut() {
            action();
        }
    });
}

#[cfg(test)]
fn test_segment_count(count: usize) {
    TEST_SEGMENT_COUNT.with(|cell| {
        if let Some(action) = cell.borrow_mut().as_mut() {
            action(count);
        }
    });
}

#[cfg(test)]
fn test_segment_written(written: &BTreeSet<String>) {
    TEST_SEGMENT_WRITTEN.with(|cell| {
        if let Some(action) = cell.borrow_mut().as_mut() {
            action(written);
        }
    });
}

pub(crate) struct RunOptions<'a> {
    pub mode: RiskRunMode,
    pub budget: Option<Duration>,
    pub interrupt: Option<&'a AtomicBool>,
    pub yield_now: &'a dyn Fn() -> bool,
    pub pipeline_batch_size: Option<u32>,
    /// 同一次流水线运行里前面几片装好的规则。
    pub loaded: Option<&'a LoadedRiskRules>,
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
        // 计划里只剩等上游或失败的几份时，别的资料可能又按另一版规则算过。
        && (mode != RiskRunMode::All
            || super::pipeline::OtherRules::load(
                &view,
                true,
                &rules.fingerprint,
                &store::documents_by_other_rules(
                    &view,
                    &rules.fingerprint,
                    store::stale(&view, &rules.fingerprint)?,
                )?,
            )?
            .unplanned
                == 0)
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
    // 缺省只留 2 MiB 库页，一批写几千条发现时反复换页，每换一次都要重新加解密。
    session.db.set_writer_page_cache_kib(WRITER_CACHE_KIB);
    let ids = HmacIds::new(session.keys.id_key());
    let (rules, has_work, waiting, rules_load_ms) = global.read(|global| {
        Ok(session.db.read(|view| {
            let load_started = Instant::now();
            let rules = match options.loaded {
                Some(loaded) => RiskRules::load_again(global, view, loaded)?,
                None => RiskRules::load(global, view)?,
            };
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
    // 后台那次没人看回执，留到用户手动重算时一并写出。
    let noticed = !pipeline && !session.db.read(store::count_only_notice)?.is_empty();
    if !has_work {
        if noticed {
            result.count_only = session.db.write(
                OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
                |tx| store::take_count_only_notice(tx).map_err(Error::from),
            )?;
        }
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
    let outcome = outcome.and_then(|outcome| {
        // 手动算的也先落库，写到一半出错或被杀，下次重算时照样列出；算完由这份回执接过去。
        if !pipeline && (noticed || !result.count_only.is_empty()) {
            let earlier = op.write(|tx| store::take_count_only_notice(tx).map_err(Error::from))?;
            for id in earlier {
                if !result.count_only.contains(&id) {
                    result.count_only.push(id);
                }
            }
        }
        Ok(outcome)
    });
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
        unfinished: None,
        unfinished_sandbox: None,
        cleaning: false,
        caveats: None,
        waiting_upstream: None,
        failed: 0,
        caught_up: false,
        unpublished: None,
        ocr_skipped: None,
        partly_read: None,
        not_read: None,
        interrupted: false,
        budget_reached: false,
        yielded: false,
        risk_changes: Vec::new(),
        risk_changes_total: 0,
        count_only: Vec::new(),
        rules_changed: None,
        reextract_first: None,
        reextracting: None,
        upstream_failed: None,
        shared_pending: false,
    }
}

fn summarize(
    session: &ProjectSession,
    global: &Db,
    rules: &RiskRules,
    pipeline: bool,
    result: &mut FindingRun,
) -> Result<(), Error> {
    let (pending, unfinished, runnable, upstream, failed, caught_up, rules_changed, unread) =
        global.read(|global| {
            Ok(session.db.read(|view| {
                if pipeline {
                    let approved = store::state(view)?.approved(&rules.fingerprint);
                    let work =
                        super::pipeline::pending_work(view, global, approved, &rules.fingerprint)?;
                    return Ok((
                        work.ready_documents,
                        super::pipeline::Unfinished::default(),
                        work.runnable(),
                        work.waiting_document_count(),
                        store::pending_counts(view)?.1,
                        false,
                        None,
                        super::Unread::default(),
                    ));
                }
                let state =
                    super::pipeline::status_with_fingerprint(view, global, &rules.fingerprint)?;
                let failed = state.failures.iter().map(|reason| reason.count).sum();
                let unfinished = super::pipeline::unfinished(view, &state.ready)?;
                let caught_up = !state.runnable
                    && state.upstream == 0
                    && failed == 0
                    && state.backfill == 0
                    && !unfinished.any()
                    && state.rules_changed.is_none();
                // 归档的项目不能运行。
                let unread = super::Unread::read(view, &session.id, false)?;
                let caught_up = caught_up
                    && unread
                        .unpublished
                        .as_ref()
                        .is_none_or(|hint| !hint.unsettled());
                Ok((
                    state.pending,
                    unfinished,
                    state.runnable,
                    state.upstream,
                    failed,
                    caught_up,
                    state.rules_changed,
                    unread,
                ))
            }))
        })??;
    result.pending = pending;
    result.unfinished = unfinished.count();
    result.cleaning = unfinished.cleaning;
    result.waiting_upstream = (upstream != 0).then_some(upstream);
    result.failed = failed;
    result.caught_up = caught_up;
    result.rules_changed = rules_changed;
    result.unpublished = unread.unpublished;
    result.ocr_skipped = unread.ocr_skipped;
    result.partly_read = unread.partly_read;
    result.not_read = unread.not_read;
    result.shared_pending = pending == 0 && runnable;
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
    // 流水线的一片从这里起算，规则已经装好。每片至少试一批再看时间：慢机器上光装规则就可能用完一片，
    // 一批都不试就算没进展，待办便一直排着。
    let begun = if options.pipeline_batch_size.is_some() {
        Instant::now()
    } else {
        started
    };
    let attempts = std::cell::Cell::new(0u32);
    let splitting = std::cell::Cell::new(false);
    let budget_reached = || {
        #[cfg(test)]
        if options.pipeline_batch_size.is_some()
            && let Some(limit) = TEST_PIPELINE_ATTEMPTS.get()
        {
            return attempts.get() >= limit;
        }
        // 一批里有一份要等上游或读不了，整批都得拆开重试。拆完之前不看时间，至少写成一批：
        // 否则每片只剩一份可做，下一片又取满一批、又碰上同一份。
        if options.pipeline_batch_size.is_some() && (attempts.get() == 0 || splitting.get()) {
            return false;
        }
        options
            .budget
            .is_some_and(|budget| begun.elapsed() >= budget)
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
    // 旧版留在主表行里的明细先搬完再重算。一页一个短事务，每次至少搬一页，叫停、让位或到点就下次接着搬。
    if session.db.read(store::inline_payloads_left)? {
        while op.write(store::move_inline_payloads)? {
            result.interrupted = interrupted();
            result.yielded = !result.interrupted && (options.yield_now)();
            result.budget_reached = !result.interrupted
                && !result.yielded
                && options
                    .budget
                    .is_some_and(|budget| begun.elapsed() >= budget);
            if result.interrupted || result.yielded || result.budget_reached {
                return Ok(ProcessOutcome {
                    scan_advanced: true,
                    ..ProcessOutcome::default()
                });
            }
        }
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
    let mut wrote = false;
    let mut risk_before = BTreeMap::new();
    let mut risk_tracked = BTreeSet::new();
    'process_loop: loop {
        splitting.set(!wrote && !batches.is_empty());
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
        attempts.set(attempts.get() + 1);
        let stale = ready.first().is_some_and(|item| item.stale);
        let mut upstream_wait = None;
        // 一批要把同几句 SQL 对几千份资料各跑一遍，读期间只编译一次。
        let prepared = global.read(|global| {
            Ok(session.db.read_repeating(|view| {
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
        let project_pii_id = project_pii_finding_id(ids)?;
        let mut tracked_ids = prepared.prior_findings.to_vec();
        tracked_ids.extend(
            prepared
                .detection
                .findings
                .iter()
                .map(|finding| finding.id.clone()),
        );
        tracked_ids.push(project_pii_id);
        for id in tracked_ids {
            if !risk_tracked.insert(id.clone()) {
                continue;
            }
            if let Some(row) = session.db.read(|view| store::finding(view, &id))?
                && row.active
            {
                risk_before.insert(id, finding_label(&row)?);
            }
        }
        // 写事务里还要核一次指纹。先在外面算好，词典刚改过也不会占着写锁装新规则。
        let current = global
            .read(|global| Ok(session.db.read(|view| RiskRules::fingerprint(global, view))))??;
        if current != rules.fingerprint {
            result.yielded = true;
            break;
        }
        let planned_generation =
            i64::try_from(prepared.generation).map_err(|_| Error::Integrity)?;
        let selection = select(session, &ready, &prepared, stale)?;
        let selection = if selection.needs_segments() {
            selection.skip_unchanged(session, &ready, &rules.fingerprint)?
        } else {
            selection
        };
        let segments = selection.into_segments()?;
        let segment_count = segments.len();
        #[cfg(test)]
        test_segment_count(segment_count);
        let mut segment_written = BTreeSet::new();
        for (index, selection) in segments.into_iter().enumerate() {
            if index > 0 && stop_between_segments(result, &interrupted, options.yield_now) {
                break 'process_loop;
            }
            let final_segment = index + 1 == segment_count;
            let wide = prepared.prior_findings.len() > WIDE_FINDINGS;
            if wide {
                session.db.set_writer_page_cache_kib(WIDE_CACHE_KIB);
            }
            #[cfg(test)]
            test_segment_begin();
            let segment = write_segment(
                op,
                session,
                global,
                signer,
                ids,
                rules,
                &ready,
                &prepared,
                approved,
                stale,
                planned_generation,
                selection,
                final_segment,
                &segment_written,
            );
            if wide {
                session.db.set_writer_page_cache_kib(WRITER_CACHE_KIB);
            }
            match segment {
                Ok(segment) => {
                    #[cfg(test)]
                    test_segment_written(&segment.materialized);
                    result.count_only.extend(segment.count_only);
                    segment_written.extend(segment.written);
                    result.findings_new += segment.changes.0;
                    result.findings_changed += segment.changes.1;
                    result.findings_gone += segment.changes.2;
                    if final_segment {
                        wrote = true;
                        checkpoint.after = ready.last().map(store::Pending::position);
                        result.documents +=
                            ready.iter().filter(|item| item.kind == "document").count() as u64;
                        if !segment.more {
                            checkpoint = store::ScanCheckpoint::default();
                        }
                        if ready.is_empty() || !segment.more {
                            break 'process_loop;
                        }
                    } else {
                        #[cfg(test)]
                        test_segment_released();
                        // 事务已经释放写锁。锁的等待者每 100ms 才轮询一次，留 120ms
                        // 才能让另一个操作实际取得写锁，而不是只在本线程中让出瞬间。
                        if stop_between_segments(result, &interrupted, options.yield_now) {
                            break 'process_loop;
                        }
                        std::thread::sleep(Duration::from_millis(120));
                        if stop_between_segments(result, &interrupted, options.yield_now) {
                            break 'process_loop;
                        }
                        #[cfg(test)]
                        test_segment_action();
                        #[cfg(test)]
                        if test_segment_stop_after(index + 1) {
                            result.yielded = true;
                            break 'process_loop;
                        }
                    }
                }
                Err(error) => {
                    if matches!(error, Error::Busy) {
                        result.yielded = true;
                        break 'process_loop;
                    }
                    if ready.len() > 1 {
                        deferred = true;
                        split_batch(&mut batches, ready);
                        continue 'process_loop;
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
                    break 'process_loop;
                }
            }
        }
    }
    let changes = session
        .db
        .read(|view| collect_risk_changes(view, &risk_before, &risk_tracked))?;
    result.risk_changes_total = changes.len() as u64;
    result.risk_changes = changes.into_iter().take(20).collect();
    // 拆到一半被叫停、一批都没写成时，下片先检查一个待办，避免反复拆开同一批。
    checkpoint.single_next = !wrote && !batches.is_empty();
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

fn stop_between_segments(
    result: &mut FindingRun,
    interrupted: &impl Fn() -> bool,
    yield_now: &dyn Fn() -> bool,
) -> bool {
    result.interrupted = interrupted();
    result.yielded = !result.interrupted && yield_now();
    result.interrupted || result.yielded
}

#[allow(clippy::too_many_arguments)]
fn write_segment(
    op: &OpHandle<'_>,
    session: &ProjectSession,
    global: &Db,
    signer: &ClientIdentity,
    ids: &HmacIds,
    rules: &RiskRules,
    ready: &[store::Pending],
    prepared: &Prepared,
    approved: bool,
    stale: bool,
    planned_generation: i64,
    selection: Selection<'_>,
    final_segment: bool,
    prior_written: &BTreeSet<String>,
) -> Result<SegmentOutcome, Error> {
    let batch = global.read(|global| {
        Ok(op.write(|tx| {
            let view = tx.query_view();
            if graph::publication_generation(&view)? != planned_generation
                || !store::pending_unchanged(&view, ready)?
            {
                return Err(Error::Busy);
            }
            // 每段都重新核对准备阶段的规则、授权与输入代次。
            if RiskRules::fingerprint(global, &view)? != rules.fingerprint
                || (ready.iter().any(|item| item.planned)
                    && !store::state(&view)?.approved(&rules.fingerprint))
                || !prepared.inputs.ready(&view, global)?
            {
                return Err(Error::Busy);
            }
            store::clear_legacy_exclusions(tx)?;
            store::initialize_totals(tx)?;
            let mut count_only = BTreeSet::new();
            let applied = apply(
                tx,
                session,
                signer,
                ready,
                selection,
                &rules.fingerprint,
                &mut count_only,
                final_segment,
                prior_written,
            )?;
            let mut changes = applied.changes;
            let written = applied.written;
            #[cfg(test)]
            let materialized = applied.materialized;
            store::add_count_only_notice(tx, &count_only)?;
            if final_segment {
                for item in ready {
                    if item.kind == "document" {
                        store::update_input_keys(tx, &item.id, prepared.keys.get(&item.id))?;
                        store::update_profile(
                            tx,
                            &item.id,
                            prepared.profiles.get(&item.id),
                            prepared.detection.document_exclusions.get(&item.id),
                            (!stale).then_some(rules.fingerprint.as_str()),
                        )?;
                    }
                }
                store::remove_pending(tx, ready)?;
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
                        if !stale || recheck {
                            store::record_project_pii_rules(tx, &rules.fingerprint)?;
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
            }
            let more = if final_segment {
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
                more
            } else {
                true
            };
            Ok::<_, Error>(SegmentBatch {
                changes,
                written,
                more,
                count_only,
                #[cfg(test)]
                materialized,
            })
        }))
    })?;
    let batch = batch?;
    Ok(SegmentOutcome {
        changes: batch.changes,
        written: batch.written,
        #[cfg(test)]
        materialized: batch.materialized,
        more: batch.more,
        count_only: batch.count_only,
    })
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
        store::count_project(tx)?;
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
        // 只用来找旧编号，首次出现时间仍由锁内的 plan 计算。
        store::augment_mention_aliases(view, &mut detection.findings, i64::MAX)?;
        store::retain_password_note_account_ids(
            view,
            &mut detection.findings,
            &snapshot.accounts_with_removed_password_note_scope(),
        )?;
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

/// 成批更新已有发现，连同显示状态。要拆分归属、证据换过编号的不在返回值里，由调用方逐条写。
#[cfg(test)]
pub(super) fn update_known<'a>(
    tx: &mut Tx<'_>,
    project: &str,
    signer: &ClientIdentity,
    drafts: &[&'a FindingDraft],
    encoded: BTreeMap<&'a str, store::Encoded>,
    fp: &str,
) -> Result<BTreeMap<&'a str, store::Updated>, Error> {
    update_known_timed(tx, project, signer, drafts, encoded, fp)
}

fn update_known_timed<'a>(
    tx: &mut Tx<'_>,
    project: &str,
    signer: &ClientIdentity,
    drafts: &[&'a FindingDraft],
    encoded: BTreeMap<&'a str, store::Encoded>,
    fp: &str,
) -> Result<BTreeMap<&'a str, store::Updated>, Error> {
    let updated = store::persist_many(tx, drafts, encoded, fp)?;
    // 没有人工处置的都显示为“新”，一次写完；有处置的要核对签名，逐条重算。
    let undecided = updated
        .iter()
        .filter(|(_, row)| !row.decided)
        .map(|(id, _)| (*id, FindingState::New))
        .collect();
    store::set_displays(tx, &undecided, None)?;
    for (id, _) in updated.iter().filter(|(_, row)| row.decided) {
        decision::refresh(tx, project, id, signer)?;
    }
    Ok(updated)
}

/// 这一批要写或撤下的发现，在拿写锁之前选好、编码好。
struct Selection<'a> {
    affected: BTreeSet<String>,
    drafts: Vec<&'a FindingDraft>,
    encoded: BTreeMap<&'a str, store::Encoded>,
    counted: BTreeMap<String, store::CountPlan>,
    history: store::History,
    skipped: BTreeSet<String>,
}

impl<'a> Selection<'a> {
    fn needs_segments(&self) -> bool {
        self.drafts.len() >= 2
            && self
                .drafts
                .iter()
                .map(|draft| draft.evidence.len())
                .sum::<usize>()
                > evidence_segment_limit()
    }

    fn skip_unchanged(
        mut self,
        session: &ProjectSession,
        ready: &[store::Pending],
        fingerprint: &str,
    ) -> Result<Self, Error> {
        let latest_pending = ready
            .iter()
            .map(|item| item.stamp)
            .max()
            .unwrap_or(i64::MAX);
        let unchanged = session.db.read(|view| {
            store::unchanged_ids(
                view,
                &self.drafts,
                &self.encoded,
                fingerprint,
                latest_pending,
            )
        })?;
        if !unchanged.is_empty() {
            self.drafts.retain(|draft| !unchanged.contains(&draft.id));
            self.encoded.retain(|id, _| !unchanged.contains(*id));
            self.skipped.extend(unchanged);
        }
        Ok(self)
    }

    fn into_segments(self) -> Result<Vec<Self>, Error> {
        let total = self
            .drafts
            .iter()
            .map(|draft| draft.evidence.len())
            .sum::<usize>();
        if total <= evidence_segment_limit() || self.drafts.len() < 2 {
            return Ok(vec![self]);
        }
        let Selection {
            affected,
            drafts,
            encoded,
            counted,
            history,
            skipped,
        } = self;
        let mut groups: Vec<Vec<&'a FindingDraft>> = Vec::new();
        let mut current = Vec::new();
        let mut current_evidence = 0;
        for draft in drafts {
            let evidence = draft.evidence.len();
            if !current.is_empty() && current_evidence + evidence > evidence_segment_limit() {
                groups.push(std::mem::take(&mut current));
                current_evidence = 0;
            }
            current.push(draft);
            current_evidence += evidence;
        }
        if !current.is_empty() {
            groups.push(current);
        }
        if groups.is_empty() {
            groups.push(Vec::new());
        }

        let last = groups.len() - 1;
        let mut all_written: BTreeSet<String> = skipped;
        all_written.extend(
            groups
                .iter()
                .flat_map(|group| {
                    group.iter().flat_map(|draft| {
                        std::iter::once(draft.id.as_str())
                            .chain(draft.aliases.iter().map(String::as_str))
                    })
                })
                .map(str::to_owned)
                .collect::<BTreeSet<_>>(),
        );
        let final_affected: BTreeSet<String> = affected.difference(&all_written).cloned().collect();
        let mut segment_counted = (0..groups.len())
            .map(|_| BTreeMap::new())
            .collect::<Vec<BTreeMap<String, store::CountPlan>>>();
        for (document, plan) in counted {
            let segment = groups
                .iter()
                .position(|group| {
                    group
                        .iter()
                        .any(|draft| counted_finding_for(draft, &document))
                })
                .unwrap_or(last);
            segment_counted[segment].insert(document, plan);
        }

        let mut encoded = encoded;
        groups
            .into_iter()
            .enumerate()
            .map(|(index, drafts)| {
                let segment_encoded = drafts
                    .iter()
                    .map(|draft| {
                        encoded
                            .remove(draft.id.as_str())
                            .map(|item| (draft.id.as_str(), item))
                            .ok_or(Error::Integrity)
                    })
                    .collect::<Result<BTreeMap<_, _>, _>>()?;
                Ok(Self {
                    affected: if index == last {
                        final_affected.clone()
                    } else {
                        BTreeSet::new()
                    },
                    drafts,
                    encoded: segment_encoded,
                    counted: std::mem::take(&mut segment_counted[index]),
                    history: history.clone(),
                    skipped: BTreeSet::new(),
                })
            })
            .collect::<Result<Vec<_>, Error>>()
    }
}

fn counted_finding_for(draft: &FindingDraft, document: &str) -> bool {
    draft.anchor.kind == AnchorKind::Document
        && draft.anchor.key == document
        && matches!(
            draft.finding_type,
            FindingType::BulkPiiExposure | FindingType::BulkCredentialExposure
        )
}

fn select<'a>(
    session: &ProjectSession,
    ready: &[store::Pending],
    prepared: &'a Prepared,
    stale: bool,
) -> Result<Selection<'a>, Error> {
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
    let affected: BTreeSet<_> = prepared.prior_findings.iter().cloned().collect();
    let mut selected: BTreeSet<_> = affected
        .iter()
        .filter_map(|id| prepared.by_id.get(id).copied())
        .collect();
    if !stale {
        for id in &docs {
            selected.extend(prepared.by_document.get(*id).into_iter().flatten());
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
    let drafts: Vec<_> = selected
        .into_iter()
        .map(|index| &prepared.detection.findings[index])
        .collect();
    let encoded = store::encode_drafts(&drafts)?;
    let counted = counted_documents(ready, &drafts);
    let counted = session.db.read(|view| {
        counted
            .into_iter()
            .map(|doc| {
                let values = prepared
                    .profiles
                    .get(&doc)
                    .map_or(&[][..], |profile| profile.counted.as_slice());
                store::prepare_count(view, &doc, values).map(|plan| (doc, plan))
            })
            .collect::<Result<BTreeMap<_, _>, _>>()
    })?;
    let history_ids: BTreeSet<_> = drafts
        .iter()
        .flat_map(|draft| std::iter::once(&draft.id).chain(&draft.aliases))
        .map(String::as_str)
        .collect();
    let history = session
        .db
        .read(|view| store::History::load(view, &history_ids))?;
    Ok(Selection {
        affected,
        drafts,
        encoded,
        counted,
        history,
        skipped: BTreeSet::new(),
    })
}

fn counted_documents(ready: &[store::Pending], selected: &[&FindingDraft]) -> BTreeSet<String> {
    ready
        .iter()
        .filter(|item| item.kind == "document")
        .map(|item| item.id.clone())
        .chain(
            selected
                .iter()
                .filter(|draft| {
                    draft.anchor.kind == AnchorKind::Document
                        && matches!(
                            draft.finding_type,
                            FindingType::BulkPiiExposure | FindingType::BulkCredentialExposure
                        )
                })
                .map(|draft| draft.anchor.key.clone()),
        )
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn apply(
    tx: &mut Tx<'_>,
    session: &ProjectSession,
    signer: &ClientIdentity,
    ready: &[store::Pending],
    selection: Selection<'_>,
    fp: &str,
    count_only: &mut BTreeSet<String>,
    final_segment: bool,
    prior_written: &BTreeSet<String>,
) -> Result<ApplyOutcome, Error> {
    let Selection {
        mut affected,
        drafts: selected,
        encoded,
        counted,
        history,
        skipped,
    } = selection;
    #[cfg(test)]
    let mut materialized = BTreeSet::new();
    let docs: BTreeSet<_> = ready
        .iter()
        .filter(|s| s.kind == "document")
        .map(|s| s.id.as_str())
        .collect();
    // 汇总类先更新计入名单再写结果：没有名单的旧项目要拿旧结果做底。
    // 名单的读取和匹配已在拿锁前完成，锁内只应用写入计划。
    for (doc, plan) in counted {
        count_only.extend(store::apply_count(tx, &doc, plan)?);
    }
    // 可能撤下过证据的发现。新写的、证据没变的随后去掉。
    let mut written: BTreeSet<String> = affected.iter().cloned().collect();
    written.extend(prior_written.iter().cloned());
    for id in skipped {
        affected.remove(&id);
        written.insert(id);
    }
    for draft in &selected {
        #[cfg(test)]
        materialized.insert(draft.id.clone());
        #[cfg(test)]
        materialized.extend(draft.aliases.iter().cloned());
        written.insert(draft.id.clone());
        written.extend(draft.aliases.iter().cloned());
    }
    let fresh = store::fresh_ids(&tx.query_view(), &selected)?;
    let fresh_drafts: Vec<_> = selected
        .iter()
        .copied()
        .filter(|draft| fresh.contains(draft.id.as_str()))
        .collect();
    store::persist_fresh(tx, &fresh_drafts, fp)?;
    let mut changes = (fresh_drafts.len() as u64, 0, 0);
    let known: Vec<_> = selected
        .iter()
        .copied()
        .filter(|draft| !fresh.contains(draft.id.as_str()))
        .collect();
    let updated = update_known_timed(tx, &session.id, signer, &known, encoded, fp)?;
    // 只剩逐条写的要看旧证据的来历，历史快照已在锁外读取。
    for draft in selected {
        affected.remove(&draft.id);
        if fresh.contains(draft.id.as_str()) {
            written.remove(&draft.id);
            continue;
        }
        if let Some(row) = updated.get(draft.id.as_str()) {
            if !row.changed {
                written.remove(&draft.id);
            }
            changes.1 += u64::from(row.changed);
            continue;
        }
        for id in &draft.aliases {
            affected.remove(id);
        }
        let (created, changed) = store::persist_known(tx, draft, fp, &history)?;
        if !created && !changed && draft.aliases.is_empty() {
            written.remove(&draft.id);
        }
        if !created || !draft.aliases.is_empty() {
            decision::refresh(tx, &session.id, &draft.id, signer)?;
        }
        changes.0 += u64::from(created);
        changes.1 += u64::from(changed);
    }
    if final_segment {
        changes.2 += store::retire_many(tx, &affected)?;
        store::mark_absent(tx, &docs, &written.iter().map(String::as_str).collect())?;
    }
    Ok(ApplyOutcome {
        changes,
        written,
        #[cfg(test)]
        materialized,
    })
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
                    counted: Vec::new(),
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
    for (doc, values) in counted_values(facts) {
        if let Some(profile) = rows.get_mut(&doc) {
            profile.counted = values;
        }
    }
    rows
}
