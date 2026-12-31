//! D155：同事务登记失效，按有界批次验证输入并发布；历史投影不因重试或截断消失。

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::entity::{ProjectionReason, ProjectionState, ProjectionStatus};
use clairmap_contracts::ir::QualityFlag;
use serde::{Deserialize, Serialize};

use super::{
    rule_version::{self, ValidRules},
    store,
};
use crate::infra::db::{
    AuditDetail, Db, DbError, OpError, OpSpec, Query, SqlError, SqlErrorKind, Tx, WriteError,
    meta_get, meta_get_each, meta_set, parse_enum,
};
use crate::infra::ids::is_uuid_v7;
use crate::infra::jobs::{self, JobKind, TaskState};
use crate::modules::{
    extract, ingest, parse,
    resolve::{PublishedDocument, full_id},
};

const POLICY_REVISION: u32 = 3;
const LAST_LOCAL_POLICY: u32 = 2;
const SCAN_PAGE: u32 = 32;
const PUBLISH_PAGE: u32 = 8;
const RUN_BUDGET: Duration = Duration::from_secs(15);
#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static TEST_RUN_BUDGET: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
}

#[cfg(any(test, feature = "test-support"))]
struct TestRunBudget(Option<Duration>);

#[cfg(any(test, feature = "test-support"))]
impl Drop for TestRunBudget {
    fn drop(&mut self) {
        TEST_RUN_BUDGET.set(self.0);
    }
}

#[cfg(any(test, feature = "test-support"))]
fn test_run_budget(budget: Duration) -> TestRunBudget {
    TestRunBudget(TEST_RUN_BUDGET.replace(Some(budget)))
}

/// 通用命令样例不把规则编译的机器速度当作发布正确性的前提。
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn with_test_run_budget<T>(budget: Duration, f: impl FnOnce() -> T) -> T {
    let _budget = test_run_budget(budget);
    f()
}

const MAX_INPUT_BYTES: usize = 2048;

/// 本机版本证明，不含匹配值或证据内容；发布器只收到完整输入或删除通知。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProjectionInput {
    policy_revision: u32,
    pub(crate) parse_generation: u32,
    pub(crate) ruleset_fp: String,
    pub(crate) task_id: String,
    // 读旧版待办，不把其中缺失的分区版本当作当期证明。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    partitions: BTreeMap<String, i64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    producers: BTreeMap<extract::FactProducer, extract::ProducerRevision>,
    partial_parse: bool,
    truncated: bool,
    latest_done: bool,
    pub(crate) removed: bool,
}

impl ProjectionInput {
    fn empty(parse_generation: u32) -> Self {
        Self {
            policy_revision: POLICY_REVISION,
            parse_generation,
            ruleset_fp: String::new(),
            task_id: String::new(),
            partitions: BTreeMap::new(),
            producers: BTreeMap::new(),
            partial_parse: false,
            truncated: false,
            latest_done: false,
            removed: false,
        }
    }

    fn removed() -> Self {
        Self {
            removed: true,
            ..Self::empty(0)
        }
    }

    fn validate(&self) -> Result<(), SqlError> {
        let has_commit = !self.task_id.is_empty();
        if self.policy_revision == 0
            || (has_commit && (!is_uuid_v7(&self.task_id) || !valid_fingerprint(&self.ruleset_fp)))
            || (!has_commit
                && (!self.ruleset_fp.is_empty()
                    || !self.partitions.is_empty()
                    || self.latest_done
                    || self.truncated))
            || self.partitions.iter().any(|(key, &revision)| {
                !matches!(key.as_str(), "note_extract" | "block_extract") || revision < 0
            })
            || self
                .producers
                .values()
                .any(|p| p.generation != self.parse_generation || p.revision < 0)
            || (self.removed
                && (self.parse_generation != 0
                    || has_commit
                    || self.partial_parse
                    || !self.producers.is_empty()))
        {
            return Err(SqlError::row_shape(0));
        }
        Ok(())
    }

    fn encode(&self) -> Result<String, SqlError> {
        self.validate()?;
        let text = serde_json::to_string(self).map_err(|_| SqlError::row_shape(0))?;
        if text.len() > MAX_INPUT_BYTES {
            return Err(SqlError::row_shape(0));
        }
        Ok(text)
    }

    fn decode(text: &str) -> Result<Self, SqlError> {
        if text.len() > MAX_INPUT_BYTES {
            return Err(SqlError::row_shape(0));
        }
        let input: Self = serde_json::from_str(text).map_err(|_| SqlError::row_shape(0))?;
        input.validate()?;
        Ok(input)
    }
}

fn valid_fingerprint(fp: &str) -> bool {
    fp.len() == 64 && fp.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

fn check_document(doc: &str) -> Result<(), SqlError> {
    if full_id(doc, "doc_") {
        Ok(())
    } else {
        Err(SqlError::invalid_input("需要完整文档 ID"))
    }
}

struct Observed {
    input: ProjectionInput,
    blocked: Option<ProjectionReason>,
}

/// 解析覆盖与抽取覆盖分别验证。找不到实际解析代的质量证明时，不猜其完整。
fn observe(view: &Query<'_>, doc: &str, rules: Option<&ValidRules>) -> Result<Observed, SqlError> {
    use ProjectionReason::{
        BudgetExceeded, Failed, PartialParse, Queued, StaleInput, TruncatedExtraction,
    };
    if !ingest::search_document(view, doc)? || history_only(view, doc)? {
        return Ok(Observed {
            input: ProjectionInput::removed(),
            blocked: None,
        });
    }
    let generation = parse::current_ir(view, doc)?.map(|head| head.generation);
    let parsed = match generation {
        Some(generation) => parse::detail_parts(view, doc, None, None)?
            .parse
            .filter(|p| p.generation == generation && p.state == "current"),
        None => None,
    };
    let proved = if let Some(p) = &parsed
        && let Some(task) = &p.task_id
    {
        jobs::parse_done(view, doc, p.generation, task)? == Some(TaskState::Done)
    } else {
        false
    };
    let partial = parsed.as_ref().is_some_and(|p| {
        p.omitted_blocks != 0 || p.omitted_bytes != 0 || p.quality.contains(&QualityFlag::Truncated)
    });
    let mut input = ProjectionInput {
        partial_parse: partial,
        ..ProjectionInput::empty(generation.unwrap_or(0))
    };
    if let Some(generation) = generation {
        let fact = extract::graph_input(view, doc, generation)?;
        if let Some((task, fp)) = fact.rule {
            input.task_id = task;
            input.ruleset_fp = fp;
        }
        input.truncated = fact.truncated;
        input.latest_done = fact.latest_done;
        input.producers = fact.producers;
    }
    input.validate()?;
    let blocked = if partial {
        Some(PartialParse)
    } else if input.truncated {
        Some(TruncatedExtraction)
    } else if input.producers.values().any(|p| p.storage_dropped > 0) {
        Some(BudgetExceeded)
    } else if !proved {
        Some(StaleInput)
    } else if !input.latest_done {
        let task = jobs::latest_task_of(view, JobKind::Extract, doc)?;
        Some(match task.map(|task| task.state) {
            Some(TaskState::Failed | TaskState::Blocked | TaskState::Unsupported) => Failed,
            Some(TaskState::Done) => StaleInput,
            _ => Queued,
        })
    } else if rules.is_some_and(|rules| !rules.contains(&input.ruleset_fp)) {
        Some(StaleInput)
    } else {
        None
    };
    Ok(Observed { input, blocked })
}

/// 读接口用同一项目快照核对完整发布版本；只看快列或待办是否为空均不足以证明活跃。
pub(super) fn document_current(
    view: &Query<'_>,
    doc: &str,
    rules: &ValidRules,
) -> Result<Option<u32>, SqlError> {
    let Some(mut published) = published_input(view, doc, rules)? else {
        return Ok(None);
    };
    // 第三版只追加跨文件结论。旧版的本地边仍有原来的证据证明。
    if published.policy_revision == LAST_LOCAL_POLICY {
        published.policy_revision = POLICY_REVISION;
    }
    let observed = observe(view, doc, Some(rules))?;
    Ok(
        (observed.blocked.is_none() && !observed.input.removed && published == observed.input)
            .then_some(observed.input.parse_generation),
    )
}

/// 图谱没跟上时要人做的那一步（[`EntityDecisionError::Unsettled`] 的 `needs`）；推进流水线就行的为空。
///
/// [`EntityDecisionError::Unsettled`]: crate::modules::resolve::EntityDecisionError::Unsettled
pub(super) fn unsettled_need(
    view: &Query<'_>,
    doc: &str,
    rules: &ValidRules,
) -> Result<Option<&'static str>, SqlError> {
    use ProjectionReason::{BudgetExceeded, Failed, PartialParse, StaleInput, TruncatedExtraction};
    // 有新的一代在排着，处理完它就好，不看旧的一代。
    if parse::reparse_pending(view, doc)?.is_some() {
        return Ok(None);
    }
    let observed = observe(view, doc, Some(rules))?;
    Ok(match observed.blocked {
        Some(PartialParse | TruncatedExtraction | BudgetExceeded) => Some("incomplete"),
        Some(Failed) => Some("retry_extract"),
        Some(StaleInput) if observed.input.latest_done => Some("reextract"),
        // 抽取都齐了，图谱放不下、更新失败过：再推进也一样。
        None if view.query_i64(
            &format!("SELECT EXISTS(SELECT 1 FROM grf_doc_projection WHERE document_id=?1 AND state='pending' AND reason IN ({FAILED_PROJECTION}))"),
            &[doc.into()],
        )? != 0 =>
        {
            Some("incomplete")
        }
        _ => None,
    })
}

/// 同一已发布代次的解析质量不会原地改写；定位已核对成功任务，不重复展开处理链与格式统计。
pub(super) fn published_for_read(
    view: &Query<'_>,
    doc: &str,
    rules: &ValidRules,
    located: Option<u32>,
) -> Result<Option<PublishedDocument>, SqlError> {
    let Some(generation) = located else {
        return Ok(None);
    };
    let Some(published) = published_input(view, doc, rules)?
        .filter(|p| p.is_complete_publication(generation) && rules.contains(&p.ruleset_fp))
    else {
        return Ok(None);
    };
    let actual = extract::graph_input(view, doc, generation)?;
    Ok(
        (actual.latest_done && published.matches_facts(&actual)).then_some(PublishedDocument {
            generation,
            old_rules: false,
            replacing_rules: false,
        }),
    )
}

impl ProjectionInput {
    fn is_complete_publication(&self, generation: u32) -> bool {
        matches!(self.policy_revision, LAST_LOCAL_POLICY | POLICY_REVISION)
            && self.parse_generation == generation
            && self.latest_done
            && !self.removed
            && !self.truncated
            && !self.partial_parse
            && self.partitions.is_empty()
            && self.producers.values().all(|p| p.storage_dropped == 0)
    }

    fn matches_facts(&self, actual: &extract::GraphInput) -> bool {
        !actual.truncated
            && actual
                .rule
                .as_ref()
                .is_some_and(|(task, fp)| task == &self.task_id && fp == &self.ruleset_fp)
            && actual.producers == self.producers
    }
}

/// 浏览保留同一活解析代的上次完整发布。仅换规则时允许新抽取先提交、图谱随后切换。
pub(super) fn previous_publication(
    view: &Query<'_>,
    doc: &str,
    rules: &ValidRules,
    located: Option<u32>,
) -> Result<Option<PublishedDocument>, SqlError> {
    let Some(generation) = located else {
        return Ok(None);
    };
    let Some(row) = document(view, doc)? else {
        return Ok(None);
    };
    let Some(published) = row.published.filter(|published| {
        published.is_complete_publication(generation) && !rules.contains(&published.ruleset_fp)
    }) else {
        return Ok(None);
    };
    let actual = extract::graph_input(view, doc, generation)?;
    let replacing_rules = row.reason == Some(ProjectionReason::Queued)
        && row.pending.is_some_and(|pending| {
            pending.ruleset_fp != published.ruleset_fp
                && pending.is_complete_publication(generation)
                && actual.latest_done
                && pending.matches_facts(&actual)
                && pending
                    .producers
                    .iter()
                    .filter(|(kind, _)| **kind != extract::FactProducer::Rules)
                    .eq(published
                        .producers
                        .iter()
                        .filter(|(kind, _)| **kind != extract::FactProducer::Rules))
        });
    Ok(
        (replacing_rules || (row.state == DocState::Current && published.matches_facts(&actual)))
            .then_some(PublishedDocument {
                generation,
                old_rules: true,
                replacing_rules,
            }),
    )
}

fn published_input(
    view: &Query<'_>,
    doc: &str,
    rules: &ValidRules,
) -> Result<Option<ProjectionInput>, SqlError> {
    check_document(doc)?;
    // 读图时逐份调用。指纹取出来再比，放进 SQL 的集合里每次都要建一张临时表。
    let input = view.query_opt(
        "SELECT published_ruleset,published_input FROM grf_doc_projection WHERE document_id=?1 \
         AND state='current' AND pending_input IS NULL AND reason IS NULL",
        &[doc.into()],
        |row| match row.get_opt_text(0)? {
            Some(fp) if rules.contains(&fp) => ProjectionInput::decode(&row.get_text(1)?).map(Some),
            _ => Ok(None),
        },
    )?;
    Ok(input.flatten())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DocState {
    Pending,
    Current,
    Removed,
}

impl DocState {
    fn text(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Current => "current",
            Self::Removed => "removed",
        }
    }
}

#[derive(PartialEq, Eq)]
struct Document {
    published: Option<ProjectionInput>,
    pending: Option<ProjectionInput>,
    state: DocState,
    reason: Option<ProjectionReason>,
}

fn document(view: &Query<'_>, doc: &str) -> Result<Option<Document>, SqlError> {
    view.query_opt(
        "SELECT published_input, pending_input, state, reason FROM grf_doc_projection WHERE document_id = ?1",
        &[doc.into()],
        |r| {
            let input = |i| r.get_opt_text(i)?.as_deref().map(ProjectionInput::decode).transpose();
            let published = input(0)?;
            let pending = input(1)?;
            let reason = r.get_opt_text(3)?.map(|s| parse_enum(&s).ok_or_else(|| SqlError::row_shape(3))).transpose()?;
            let state = match (r.get_text(2)?.as_str(), published.is_some(), pending.is_some(), reason.is_some()) {
                ("pending", _, true, true) => DocState::Pending,
                ("current", true, false, false) => DocState::Current,
                ("removed", false, false, false) => DocState::Removed,
                _ => return Err(SqlError::row_shape(2)),
            };
            Ok(Document { published, pending, state, reason })
        },
    )
}

fn count(state: Option<DocState>, includes: impl Fn(DocState) -> bool) -> i64 {
    i64::from(state.is_some_and(includes))
}

fn write_document(
    tx: &mut Tx<'_>,
    doc: &str,
    previous: Option<&Document>,
    next: &Document,
) -> Result<(), SqlError> {
    if previous == Some(next) {
        return Ok(());
    }
    let published = next
        .published
        .as_ref()
        .map(ProjectionInput::encode)
        .transpose()?;
    let pending = next
        .pending
        .as_ref()
        .map(ProjectionInput::encode)
        .transpose()?;
    let reason = next.reason.map(reason_code);
    // 复核发现输入不能发布时也是一次失败。相同输入与原因的重复登记在上方直接返回。
    let failed_at = next
        .reason
        .filter(|reason| {
            matches!(
                reason,
                ProjectionReason::PartialParse
                    | ProjectionReason::TruncatedExtraction
                    | ProjectionReason::BudgetExceeded
                    | ProjectionReason::Failed
            )
        })
        .map(|_| tx.hlc_packed());
    tx.execute(
        "INSERT INTO grf_doc_projection(document_id, published_input, pending_input, state, reason, \
                    published_generation, published_ruleset, published_extract_task, attempt_hlc, attempts) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, coalesce(?9, 0), (?9 IS NOT NULL)) \
         ON CONFLICT(document_id) DO UPDATE SET \
            published_input=excluded.published_input, pending_input=excluded.pending_input, \
            state=excluded.state, reason=excluded.reason, published_generation=excluded.published_generation, \
            published_ruleset=excluded.published_ruleset, published_extract_task=excluded.published_extract_task,
            attempt_hlc=coalesce(?9, CASE WHEN pending_input IS excluded.pending_input THEN attempt_hlc ELSE 0 END),
            attempts=(CASE WHEN pending_input IS excluded.pending_input THEN attempts ELSE 0 END) + excluded.attempts",
        &[doc.into(), published.as_ref().into(), pending.as_ref().into(), next.state.text().into(), reason.into(),
          next.published.as_ref().map(|p| i64::from(p.parse_generation)).into(),
          next.published.as_ref().map(|p| &p.ruleset_fp).into(), next.published.as_ref().map(|p| &p.task_id).into(), failed_at.into()],
    )?;
    let old = previous.map(|d| d.state);
    let new = Some(next.state);
    let delta = |includes: fn(DocState) -> bool| count(new, includes) - count(old, includes);
    tx.execute(
        "UPDATE grf_projection_state SET generation=generation+1, target_documents=target_documents+?1, \
           published_documents=published_documents+?2, pending_documents=pending_documents+?3, \
           phase=CASE WHEN phase='backfill_required' THEN phase \
                      WHEN scan_complete=0 OR pending_documents+?3>0 THEN 'pending' ELSE 'current' END, \
           reason=CASE WHEN phase='backfill_required' THEN NULL WHEN pending_documents+?3=0 THEN \
                       CASE WHEN scan_complete=0 THEN 'queued' END \
                   ELSE (SELECT reason FROM grf_doc_projection \
                      WHERE state='pending' ORDER BY document_id LIMIT 1) END \
         WHERE key='project'",
        &[delta(|s| s != DocState::Removed).into(), delta(|s| s == DocState::Current).into(),
          delta(|s| s == DocState::Pending).into()],
    )?;
    Ok(())
}

fn reason_code(reason: ProjectionReason) -> &'static str {
    match reason {
        ProjectionReason::Queued => "queued",
        ProjectionReason::StaleInput => "stale_input",
        ProjectionReason::PartialParse => "partial_parse",
        ProjectionReason::TruncatedExtraction => "truncated_extraction",
        ProjectionReason::BudgetExceeded => "budget_exceeded",
        ProjectionReason::Busy => "busy",
        ProjectionReason::Interrupted => "interrupted",
        ProjectionReason::Failed => "failed",
    }
}

fn registration(old: Option<&Document>, observed: Observed) -> Option<Document> {
    if (observed.input.removed && old.is_none_or(|d| d.state == DocState::Removed))
        || (observed.blocked.is_none()
            && old.is_some_and(|d| {
                d.state == DocState::Current && d.published.as_ref() == Some(&observed.input)
            }))
    {
        return None;
    }
    let next = Document {
        published: old.and_then(|d| d.published.clone()),
        pending: Some(observed.input),
        state: DocState::Pending,
        reason: Some(observed.blocked.unwrap_or(ProjectionReason::Queued)),
    };
    (old != Some(&next)).then_some(next)
}

fn register(
    tx: &mut Tx<'_>,
    doc: &str,
    old: Option<&Document>,
    observed: Observed,
) -> Result<(), SqlError> {
    if let Some(next) = registration(old, observed) {
        // 还没试就知道放不下的（提及没有存全）。试过才知道的由 `set_rejected` 再记一次。
        if next.reason == Some(ProjectionReason::BudgetExceeded) {
            super::limit::record_cause(tx, doc, false)?;
        }
        if old.is_some() && crate::infra::db::has_migration(&tx.query_view(), "grf", 3)? {
            super::xref::invalidate(tx, doc)?;
        }
        write_document(tx, doc, old, &next)?;
    }
    Ok(())
}

/// 抽取提交接缝：只接受该事务内的权威版本，不用迟到的通知回写旧版本。
pub(crate) fn invalidate_document(
    tx: &mut Tx<'_>,
    change: extract::FactCommit<'_>,
) -> Result<(), SqlError> {
    use extract::FactCoverage;
    let doc = change.document;
    check_document(doc)?;
    let view = tx.query_view();
    let observed = observe(&view, doc, None)?;
    if observed.input.removed
        || observed.input.parse_generation != change.generation
        || change.rule_task
            != (!observed.input.task_id.is_empty()).then_some(observed.input.task_id.as_str())
        || !observed
            .input
            .producers
            .get(&change.producer)
            .is_some_and(|proof| {
                (
                    proof.revision,
                    proof.storage_dropped,
                    proof.candidates_rejected,
                ) == (
                    change.revision,
                    change.storage_dropped,
                    change.candidates_rejected,
                )
            })
    {
        return Ok(());
    }
    let expected = if observed.input.truncated {
        FactCoverage::Truncated
    } else if observed
        .input
        .producers
        .values()
        .any(|p| p.storage_dropped > 0)
    {
        FactCoverage::StorageDropped
    } else if !observed.input.latest_done {
        FactCoverage::MissingRuleInput
    } else {
        FactCoverage::Complete
    };
    if change.coverage != expected {
        return Err(SqlError::row_shape(0));
    }
    let old = document(&view, doc)?;
    // 派生读和后台消费从同一份权威证明复核；回调不尝试发布。
    register(tx, doc, old.as_ref(), observed)
}

/// 仍活跃的资料只撤下旧模型分区的图投影。
pub(crate) fn invalidate_source_change(tx: &mut Tx<'_>, doc: &str) -> Result<(), SqlError> {
    let view = tx.query_view();
    let observed = observe(&view, doc, None)?;
    let old = document(&view, doc)?;
    register(tx, doc, old.as_ref(), observed)
}

const HISTORY_PREFIX: &str = "grf_history_only_v1:";

fn history_key(doc: &str) -> String {
    format!("{HISTORY_PREFIX}{doc}")
}

fn is_history(value: &str) -> Result<bool, SqlError> {
    match value {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(SqlError::row_shape(0)),
    }
}

pub(super) fn history_only(view: &Query<'_>, doc: &str) -> Result<bool, SqlError> {
    meta_get(view, &history_key(doc))?.map_or(Ok(false), |value| is_history(&value))
}

/// 10b：拥有方确认没有其他活出处后，在保留笔记旧版本的同一事务调用。只退役活动图，不丢历史。
#[allow(dead_code, reason = "笔记编辑的接缝由 10b 调用")]
pub(crate) fn invalidate_historical_document(tx: &mut Tx<'_>, doc: &str) -> Result<(), SqlError> {
    check_document(doc)?;
    if ingest::document_visibility(&tx.query_view(), doc)?
        != Some(ingest::DocumentVisibility::History)
    {
        return Err(SqlError::invalid_input("不存在可保留的资料历史"));
    }
    meta_set(tx, &history_key(doc), "1")?;
    register_removed(tx, doc)
}

/// 10b：重新获得活出处时，拥有方先推进解析/任务围栏，再在同一事务开放正常投影。
#[allow(dead_code, reason = "资料重新取得活出处时由 10b 调用")]
pub(crate) fn restore_historical_document(tx: &mut Tx<'_>, doc: &str) -> Result<(), SqlError> {
    check_document(doc)?;
    if history_only(&tx.query_view(), doc)? {
        if !ingest::search_document(&tx.query_view(), doc)? {
            return Err(SqlError::invalid_input("资料未恢复可见"));
        }
        meta_set(tx, &history_key(doc), "0")?;
        advance_graph_generation(tx)?;
    }
    Ok(())
}

/// 10b：源库先在原事务中提交文档墓碑，再登记源图投影失效。目标库仍经正常事实提交重算。
#[allow(dead_code, reason = "资料删除和移动的接缝由 10b 调用")]
pub(crate) fn invalidate_removed_document(tx: &mut Tx<'_>, doc: &str) -> Result<(), SqlError> {
    check_document(doc)?;
    let view = tx.query_view();
    if ingest::search_document(&view, doc)? {
        return Err(SqlError::invalid_input("资料尚未删除，不能登记源库图失效"));
    }
    if history_only(&view, doc)? {
        meta_set(tx, &history_key(doc), "0")?;
        // 已经完成历史退役时也须使旧的只读游标失效。
        advance_graph_generation(tx)?;
    }
    register_removed(tx, doc)
}

fn register_removed(tx: &mut Tx<'_>, doc: &str) -> Result<(), SqlError> {
    let old = document(&tx.query_view(), doc)?;
    register(
        tx,
        doc,
        old.as_ref(),
        Observed {
            input: ProjectionInput::removed(),
            blocked: None,
        },
    )
}

/// 人工决定同事务推进图代次，使等待发布的消费者从新决定重算。
pub(crate) fn advance_graph_generation(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE grf_projection_state SET generation=generation+1 WHERE key='project'",
        &[],
    )?;
    Ok(())
}

#[derive(PartialEq, Eq)]
struct Checkpoint {
    generation: i64,
    phase: ProjectionState,
    target: Option<String>,
    policy: Option<i64>,
    after: Option<String>,
    scan_complete: bool,
}

fn checkpoint(view: &Query<'_>) -> Result<Checkpoint, SqlError> {
    view.query_row(
        "SELECT generation, phase, target_input, policy_revision, scan_after_document_id, scan_complete \
         FROM grf_projection_state WHERE key='project'", &[], |r| {
            let target = r.get_opt_text(2)?;
            if target.as_deref().is_some_and(|s| !valid_fingerprint(s)) {
                return Err(SqlError::row_shape(2));
            }
            let after = r.get_opt_text(4)?;
            if let Some(doc) = &after { check_document(doc)?; }
            Ok(Checkpoint { generation: r.get_i64(0)?,
                phase: parse_enum(&r.get_text(1)?).ok_or_else(|| SqlError::row_shape(1))?,
                target, policy: r.get_opt_i64(3)?, after, scan_complete: r.get_i64(5)? == 1 })
        },
    )
}

fn setup_backfill(tx: &mut Tx<'_>, fingerprint: &str) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE grf_projection_state SET phase='pending', reason='queued', target_input=?1, policy_revision=?2, \
         scan_after_document_id=NULL, scan_complete=0, generation=generation+1 WHERE key='project'",
        &[fingerprint.into(), POLICY_REVISION.into()],
    )?;
    Ok(())
}

fn scan_page(tx: &mut Tx<'_>, cp: &Checkpoint, rules: &ValidRules) -> Result<bool, SqlError> {
    let docs = parse::documents_with_ir(&tx.query_view(), cp.after.as_deref(), SCAN_PAGE)?;
    for doc in &docs {
        check_document(doc)?;
        let view = tx.query_view();
        let old = document(&view, doc)?;
        let observed = observe(&view, doc, Some(rules))?;
        // 只是规则变了的，上一版仍可浏览，留在已发布里等重抽。改成待发布会让它从图谱里消失。
        if observed.blocked == Some(ProjectionReason::StaleInput)
            && old.as_ref().is_some_and(|old| {
                old.state == DocState::Current && old.published.as_ref() == Some(&observed.input)
            })
        {
            continue;
        }
        register(tx, doc, old.as_ref(), observed)?;
    }
    let complete = docs.len() < SCAN_PAGE as usize;
    tx.execute(
        "UPDATE grf_projection_state SET scan_after_document_id=coalesce(?1,scan_after_document_id), \
         scan_complete=?2, phase=CASE WHEN ?2 AND pending_documents=0 THEN 'current' ELSE 'pending' END, \
         reason=CASE WHEN ?2 AND pending_documents=0 THEN NULL ELSE coalesce(reason,'queued') END \
         WHERE key='project'",
        &[docs.last().into(), complete.into()],
    )?;
    if complete {
        align_target(tx, rules)?;
    }
    Ok(complete)
}

#[derive(Default)]
pub(crate) struct ProjectionChanges {
    pub(crate) entities_changed: u64,
    pub(crate) relations_changed: u64,
}

pub(crate) enum ProjectionFailure {
    BudgetExceeded,
    /// 同一个值的出处太多；登记的原因与上面相同，只是细分原因不同。
    ValueBudgetExceeded,
    Integrity,
    Stale,
    InvalidInput,
    Database(DbError),
    Sql(SqlError),
}

impl From<SqlError> for ProjectionFailure {
    fn from(error: SqlError) -> Self {
        Self::Sql(error)
    }
}

#[derive(Debug)]
enum BatchFailure {
    Superseded,
    Interrupted,
    /// 第几份、登记的原因、审计里的错误类，以及是不是因为一个值的出处太多。
    Rejected(usize, ProjectionReason, &'static str, bool),
    Store(SqlError),
}

impl From<SqlError> for BatchFailure {
    fn from(error: SqlError) -> Self {
        Self::Store(error)
    }
}

impl OpError for BatchFailure {
    fn error_class(&self) -> &'static str {
        match self {
            Self::Superseded => "stale_input",
            Self::Interrupted => "interrupted",
            Self::Rejected(_, _, class, _) => class,
            Self::Store(error) => error.error_class(),
        }
    }
}

impl From<WriteError<BatchFailure>> for DbError {
    fn from(error: WriteError<BatchFailure>) -> Self {
        match error {
            WriteError::Db(error) => error,
            WriteError::Audit(error) | WriteError::OpAndAudit { audit: error, .. } => {
                Self::Audit(error)
            }
            WriteError::Op(BatchFailure::Store(error)) => error.into(),
            WriteError::Op(_) => Self::InvalidOptions("图谱投影批次没有提交"),
        }
    }
}

pub(crate) struct ProjectionRun {
    pub(crate) projection: ProjectionStatus,
    pub(crate) documents: u64,
    pub(crate) entities_changed: u64,
    pub(crate) relations_changed: u64,
    pub(crate) failed: u64,
    /// 这一次有没有写下新的进展。只是查过一遍不算，调用方据此决定还要不要接着跑。
    pub(crate) advanced: bool,
    /// 补过规则证明。规则一直在变时可以一再发生，所以不算进 `advanced`。
    pub(crate) certified: bool,
}

struct Work {
    doc: String,
    row: Document,
    observed: Observed,
}

fn plan(
    view: &Query<'_>,
    after: &str,
    rules: &ValidRules,
    pipeline: bool,
) -> Result<(Checkpoint, Vec<Work>), SqlError> {
    let cp = checkpoint(view)?;
    let docs = view.query_all(
        "SELECT document_id FROM grf_doc_projection WHERE state='pending' AND document_id>?1 AND (?3=0 OR reason='queued') ORDER BY document_id LIMIT ?2",
        &[after.into(), (if pipeline { 4 } else { PUBLISH_PAGE }).into(), i64::from(pipeline).into()], |r| r.get_text(0),
    )?;
    let mut work = Vec::with_capacity(docs.len());
    for doc in docs {
        check_document(&doc)?;
        let row = document(view, &doc)?.ok_or_else(|| SqlError::row_shape(0))?;
        let observed = observe(view, &doc, Some(rules))?;
        work.push(Work { doc, row, observed });
    }
    Ok((cp, work))
}

pub(super) fn status(
    view: &Query<'_>,
    rules: Option<&ValidRules>,
    report_failures: bool,
) -> Result<(u64, ProjectionStatus), SqlError> {
    let (generation, mut status) = store::coverage(view)?;
    let cp = checkpoint(view)?;
    // 写批次沿用项目水位，避免每批重新扫描还没发布的大队列。
    if report_failures && status.pending != Some(0) {
        let (pending, reasons) = queued_and_failed(view)?;
        let failed = reasons.iter().map(|reason| reason.count).sum();
        status.failed = (failed != 0).then_some(failed);
        if status.state == ProjectionState::Pending {
            if pending == 0 && cp.scan_complete && failed != 0 {
                status.state = ProjectionState::Failed;
                status.pending = Some(0);
                status.reason = Some(match reasons.as_slice() {
                    [entry] => parse_enum(&entry.reason).ok_or_else(|| SqlError::row_shape(0))?,
                    _ => ProjectionReason::Failed,
                });
            } else {
                status.pending = (pending != 0).then_some(pending);
                if pending != 0 || !cp.scan_complete {
                    status.reason = Some(ProjectionReason::Queued);
                }
            }
        }
    }
    if cp
        .target
        .as_deref()
        .zip(rules.filter(|rules| !rules.is_empty()))
        .is_some_and(|(target, rules)| !rules.contains(target))
        && status.state != ProjectionState::BackfillRequired
    {
        // 未逐份对齐旧指纹时总数未知；已登记、且已知更具体的失败原因仍要保留。
        status.pending = None;
        if matches!(
            status.state,
            ProjectionState::Current | ProjectionState::Failed
        ) || status.reason == Some(ProjectionReason::Queued)
        {
            status.reason = Some(ProjectionReason::StaleInput);
        }
        status.state = ProjectionState::Pending;
    } else if status.state == ProjectionState::Current
        && cp.policy.is_some_and(|old| {
            old != i64::from(POLICY_REVISION) && old != i64::from(LAST_LOCAL_POLICY)
        })
    {
        status.state = ProjectionState::Pending;
        status.reason = Some(ProjectionReason::StaleInput);
        status.pending = None;
    }
    Ok((generation, status))
}

/// 扫描水位和规则相同，才能用已登记资料限定核验范围。
pub(super) fn degree_page_waiting(
    view: &Query<'_>,
    status: ProjectionStatus,
    limit: u32,
) -> Result<Option<Vec<String>>, SqlError> {
    if status.pending.is_none_or(|n| n >= u64::from(limit))
        || !checkpoint(view)?.scan_complete
        || super::xref::due(view)?
    {
        return Ok(None);
    }
    let docs = view.query_all(
        "SELECT document_id FROM grf_doc_projection WHERE state='pending' LIMIT ?1",
        &[limit.into()],
        |row| row.get_text(0),
    )?;
    Ok((docs.len() < limit as usize).then_some(docs))
}

fn settled(tx: &mut Tx<'_>, item: &Work) -> Result<(), SqlError> {
    let input = &item.observed.input;
    let next = if input.removed {
        Document {
            published: None,
            pending: None,
            state: DocState::Removed,
            reason: None,
        }
    } else {
        Document {
            published: Some(input.clone()),
            pending: None,
            state: DocState::Current,
            reason: None,
        }
    };
    write_document(tx, &item.doc, Some(&item.row), &next)
}

#[cfg(test)]
pub(super) fn seed_current(
    tx: &mut Tx<'_>,
    doc: &str,
    proof: &rule_version::RuleProof,
) -> Result<(), SqlError> {
    let view = tx.query_view();
    let observed = observe(&view, doc, None)?;
    if observed.blocked.is_some() || observed.input.removed {
        return Err(SqlError::row_shape(0));
    }
    let old = document(&view, doc)?;
    register(
        tx,
        doc,
        old.as_ref(),
        Observed {
            input: observed.input.clone(),
            blocked: None,
        },
    )?;
    let row = document(&tx.query_view(), doc)?.ok_or_else(|| SqlError::row_shape(0))?;
    settled(
        tx,
        &Work {
            doc: doc.to_owned(),
            row,
            observed,
        },
    )?;
    rule_version::save_target_for_test(tx, proof)?;
    let fingerprints = serde_json::to_string(&[&proof.fingerprint]).expect("夹具指纹");
    set_initial_target(tx, &proof.fingerprint, &fingerprints)
}

/// 全部资料都按有效规则发布完，检查点才指向用户重抽所用的指纹。
fn set_initial_target(tx: &mut Tx<'_>, target: &str, fingerprints: &str) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE grf_projection_state SET target_input=?1, policy_revision=?2 \
         WHERE key='project' AND scan_complete=1 AND (target_input IS NULL OR (target_input<>?1 \
           AND pending_documents=0 AND NOT EXISTS (SELECT 1 FROM grf_doc_projection \
             WHERE state='current' AND coalesce(published_ruleset,'') NOT IN \
               (SELECT value FROM json_each(?3)))))",
        &[target.into(), POLICY_REVISION.into(), fingerprints.into()],
    )?;
    Ok(())
}

/// 让检查点的目标如实反映已发布的资料。
fn align_target(tx: &mut Tx<'_>, rules: &ValidRules) -> Result<(), SqlError> {
    let Some(target) = rules.target() else {
        return Ok(());
    };
    let fingerprints = rules.json()?;
    // 检查点的目标有效，不等于每份都有效。有一份按失效规则发布的，目标就不能停在有效指纹上，
    // 否则整个图谱会被说成最新。
    tx.execute(
        "UPDATE grf_projection_state SET target_input=(SELECT published_ruleset FROM grf_doc_projection
           WHERE state='current' AND published_ruleset NOT IN (SELECT value FROM json_each(?1)) LIMIT 1)
         WHERE key='project' AND scan_complete=1 AND target_input IN (SELECT value FROM json_each(?1))
           AND EXISTS (SELECT 1 FROM grf_doc_projection
             WHERE state='current' AND published_ruleset NOT IN (SELECT value FROM json_each(?1)))",
        &[fingerprints.as_str().into()],
    )?;
    set_initial_target(tx, target, &fingerprints)
}

/// 有效指纹变了以后对账一次，与证明同事务提交。
///
/// 等着规则的资料若又按有效规则算，重新排上，随后仍逐份复核，核不过的退回等待。
/// 排过的记一次尝试，输入不变就不再自动排，所以核不过的不会反复占用流水线。
fn reconcile_rules(tx: &mut Tx<'_>, rules: &ValidRules) -> Result<(), SqlError> {
    let fingerprints = rules.json()?;
    tx.execute(
        "UPDATE grf_doc_projection SET reason='queued', attempts=attempts+1
         WHERE state='pending' AND reason='stale_input'
         AND json_extract(pending_input,'$.ruleset_fp') IN (SELECT value FROM json_each(?1))",
        &[fingerprints.as_str().into()],
    )?;
    align_target(tx, rules)
}

/// 规则有效却还标着等规则、也没重新排过的资料。旧版程序只认一个指纹，会把另一半资料标成这样，
/// 而规则没变，证明不必重做，要单独看。
fn returning_documents(view: &Query<'_>, rules: &ValidRules) -> Result<bool, SqlError> {
    if !crate::infra::db::has_migration(view, "grf", 2)? {
        return Ok(false);
    }
    Ok(view.query_i64(
        "SELECT EXISTS (SELECT 1 FROM grf_doc_projection
           WHERE state='pending' AND reason='stale_input' AND attempts=0
             AND json_extract(pending_input,'$.ruleset_fp') IN (SELECT value FROM json_each(?1)))",
        &[(&rules.json()?).into()],
    )? != 0)
}

/// 批内先复核全部文档及图代次，再执行任何派生写入；重叠闭包顺序应用并同事务发布。
fn apply_batch(
    tx: &mut Tx<'_>,
    cp: &Checkpoint,
    global: &Query<'_>,
    rules: &ValidRules,
    work: &[Work],
    stopped: &impl Fn() -> bool,
    publish: &mut impl FnMut(
        &mut Tx<'_>,
        &str,
        &ProjectionInput,
    ) -> Result<ProjectionChanges, ProjectionFailure>,
) -> Result<ProjectionChanges, BatchFailure> {
    let view = tx.query_view();
    if checkpoint(&view)? != *cp || rule_version::complete(global, &view)?.as_ref() != Some(rules) {
        return Err(BatchFailure::Superseded);
    }
    for item in work {
        let actual = observe(&view, &item.doc, Some(rules))?;
        if actual.blocked.is_some()
            || actual.input != item.observed.input
            || document(&view, &item.doc)?.as_ref() != Some(&item.row)
            || item.row.pending.as_ref() != Some(&actual.input)
        {
            return Err(BatchFailure::Superseded);
        }
    }
    let mut changes = ProjectionChanges::default();
    for (index, item) in work.iter().enumerate() {
        if stopped() {
            return Err(BatchFailure::Interrupted);
        }
        let delta = publish(tx, &item.doc, &item.observed.input).map_err(|error| {
            let frequent_value = matches!(error, ProjectionFailure::ValueBudgetExceeded);
            let (reason, class) = match error {
                ProjectionFailure::BudgetExceeded | ProjectionFailure::ValueBudgetExceeded => {
                    (ProjectionReason::BudgetExceeded, "budget_exceeded")
                }
                ProjectionFailure::Integrity => (ProjectionReason::Failed, "integrity"),
                ProjectionFailure::Stale => (ProjectionReason::StaleInput, "stale_input"),
                ProjectionFailure::InvalidInput => {
                    (ProjectionReason::Failed, "invalid_projection_input")
                }
                ProjectionFailure::Sql(error) if error.kind() == SqlErrorKind::Busy => {
                    return BatchFailure::Store(error);
                }
                ProjectionFailure::Sql(error)
                    if matches!(
                        error.kind(),
                        SqlErrorKind::Constraint | SqlErrorKind::NoRows
                    ) =>
                {
                    (ProjectionReason::Failed, "integrity")
                }
                ProjectionFailure::Sql(error) => (ProjectionReason::Failed, error.error_class()),
                ProjectionFailure::Database(error) => {
                    (ProjectionReason::Failed, error.error_class())
                }
            };
            BatchFailure::Rejected(index, reason, class, frequent_value)
        })?;
        changes.entities_changed = changes
            .entities_changed
            .saturating_add(delta.entities_changed);
        changes.relations_changed = changes
            .relations_changed
            .saturating_add(delta.relations_changed);
        settled(tx, item)?;
    }
    if stopped() {
        return Err(BatchFailure::Interrupted);
    }
    if let Some(target) = rules.target() {
        set_initial_target(tx, target, &rules.json()?)?;
    }
    let pending = tx.query_view().query_i64(
        "SELECT pending_documents FROM grf_projection_state WHERE key='project'",
        &[],
    )?;
    let pending = u64::try_from(pending).map_err(|_| SqlError::row_shape(0))?;
    tx.set_detail(
        AuditDetail::new()
            .count("documents", work.len() as u64)
            .count("entities_changed", changes.entities_changed)
            .count("relations_changed", changes.relations_changed)
            .count("pending", pending),
    );
    Ok(changes)
}

fn progress_spec(via: Via, id: &str) -> OpSpec {
    OpSpec::new(AuditAction::Extract, via)
        .target(id)
        .detail(AuditDetail::new().label("op", "graph_maintenance"))
}

/// 规则装配修订变了，或有资料的规则又有效时，也安排一次写侧核对，哪怕没有资料待投影。
pub(crate) fn rule_proof_due(view: &Query<'_>, global: &Query<'_>) -> Result<bool, SqlError> {
    if !store::has_projection_documents(view)? {
        return Ok(false);
    }
    match rule_version::complete(global, view)? {
        Some(rules) => returning_documents(view, &rules),
        None => Ok(true),
    }
}

/// 一次命令里至多补几份证明。正常只要两份，多出的留给补到一半规则又变的情形。
const MAX_PROOF_STEPS: usize = 4;

/// 补齐规则证明。规则在补的过程中又变了就停下，留给下一次。
pub(crate) fn refresh_rule_proof(project: &Db, global: &Db, via: Via) -> Result<bool, DbError> {
    if !global.read(|g| Ok(project.read(|view| rule_proof_due(view, g))))?? {
        return Ok(false);
    }
    let mut saved = false;
    for _ in 0..MAX_PROOF_STEPS {
        if !refresh_rule_proof_step(project, global, via, None)? {
            break;
        }
        saved = true;
    }
    Ok(saved)
}

enum ProofStep {
    Certify(rule_version::Missing, rule_version::RuleProof),
    Requeue,
    Settled,
}

/// 补一份证明并立即存下，每次至多装配一套规则。证明都齐时，只把规则又有效的资料重新排上。
/// 返回是否写了库。
pub(crate) fn refresh_rule_proof_step(
    project: &Db,
    global: &Db,
    via: Via,
    relax: Option<clairmap_contracts::rulepack::RelaxLevel>,
) -> Result<bool, DbError> {
    let id = project
        .kind()
        .project_id()
        .ok_or(DbError::InvalidOptions("图谱维护需要项目库"))?;
    let planned = global.read(|g| {
        Ok(project.read(|view| {
            Ok(match rule_version::missing(g, view, relax)? {
                Some(missing) => {
                    ProofStep::Certify(missing, rule_version::certify(g, view, missing)?)
                }
                None if rule_proof_due(view, g)? => ProofStep::Requeue,
                None => ProofStep::Settled,
            })
        }))
    })??;
    let (missing, proof) = match planned {
        ProofStep::Certify(missing, proof) => (missing, proof),
        ProofStep::Settled => return Ok(false),
        ProofStep::Requeue => {
            return Ok(global.read(|g| {
                Ok(project.write(progress_spec(via, id), |tx| {
                    let rules = rule_version::complete(g, &tx.query_view())?;
                    if let Some(rules) = &rules {
                        reconcile_rules(tx, rules)?;
                    }
                    Ok::<_, SqlError>(rules.is_some())
                }))
            })??);
        }
    };
    Ok(global.read(|g| {
        Ok(project.write(progress_spec(via, id), |tx| {
            let view = tx.query_view();
            if !proof.matches(g, &view)? || rule_version::missing(g, &view, relax)? != Some(missing)
            {
                return Ok(false);
            }
            rule_version::save(tx, g, missing, &proof)?;
            if let Some(rules) = rule_version::complete(g, &tx.query_view())? {
                reconcile_rules(tx, &rules)?;
            }
            Ok::<_, SqlError>(true)
        }))
    })??)
}

fn busy(error: &DbError) -> bool {
    matches!(error, DbError::Busy { .. })
        || matches!(error, DbError::Sql(sql) if sql.kind() == SqlErrorKind::Busy)
}

/// 抽取与投影分开收尾；读命令不走此入口。回填扫描和消费都可在下一次显式写命令继续。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MaintenanceMode {
    Queued,
    Backfill,
    Pipeline { deadline: Instant },
}

pub(crate) fn maintain(
    project: &Db,
    global: &Db,
    via: Via,
    mode: MaintenanceMode,
    options: Option<extract::RulesetOptions>,
    cancelled: impl Fn() -> bool,
    mut publish: impl FnMut(
        &mut Tx<'_>,
        &str,
        &ProjectionInput,
    ) -> Result<ProjectionChanges, ProjectionFailure>,
) -> Result<ProjectionRun, DbError> {
    let id = project
        .kind()
        .project_id()
        .ok_or(DbError::InvalidOptions("图谱维护需要项目库"))?;
    let report_failures = !matches!(mode, MaintenanceMode::Pipeline { .. });
    let mut result = ProjectionRun {
        projection: project.read(|v| status(v, None, false).map(|(_, status)| status))?,
        documents: 0,
        entities_changed: 0,
        relations_changed: 0,
        failed: 0,
        advanced: false,
        certified: false,
    };
    let relax = options.map(|options| options.relax_level);
    let cp = project.read(checkpoint)?;
    if mode != MaintenanceMode::Backfill
        && (result.projection.pending.unwrap_or(0) == 0
            && (cp.scan_complete || cp.phase == ProjectionState::BackfillRequired))
    {
        // 旧二进制已发布图但没存规则证明；普通写命令可核对现有版本，不必重新抽取。
        let refresh = global.read(|g| {
            Ok(project.read(|v| {
                Ok(store::has_projection_documents(v)?
                    && rule_version::missing(g, v, relax)?.is_some())
            }))
        })??;
        if !refresh || cancelled() {
            return Ok(result);
        }
    }
    let time = match mode {
        MaintenanceMode::Pipeline { deadline } => {
            deadline.saturating_duration_since(Instant::now())
        }
        _ => RUN_BUDGET,
    };
    #[cfg(any(test, feature = "test-support"))]
    let time = TEST_RUN_BUDGET.get().unwrap_or(time);
    let started = Instant::now();
    // 流水线每片至少做一步再看时间。读待办就用完一片的慢机器，也得一步步往前走。
    let attempted = std::cell::Cell::new(!matches!(mode, MaintenanceMode::Pipeline { .. }));
    let stopped = || cancelled() || (attempted.get() && started.elapsed() >= time);
    let mut rules = None;
    let error = match consume(
        project,
        global,
        via,
        id,
        mode,
        relax,
        &stopped,
        &attempted,
        &mut publish,
        &mut result,
        &mut rules,
    ) {
        Err(error) if busy(&error) => true,
        // 审计或存储失败不会反转已经提交的抽取；由编排层分别报告。
        Err(error) => return Err(error),
        Ok(()) => false,
    };
    result.projection = match project
        .read(|v| status(v, rules.as_ref(), report_failures).map(|(_, status)| status))
    {
        Ok(status) => status,
        Err(error) if busy(&error) => result.projection,
        Err(error) => return Err(error),
    };
    let reason = if error {
        Some(ProjectionReason::Busy)
    } else if matches!(
        result.projection.state,
        ProjectionState::Current | ProjectionState::Failed
    ) {
        None
    } else if cancelled() {
        Some(ProjectionReason::Interrupted)
    } else if stopped() {
        Some(ProjectionReason::BudgetExceeded)
    } else {
        None
    };
    if let Some(reason) = reason {
        result.projection.state = ProjectionState::Pending;
        result.projection.reason = Some(reason);
    }
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
fn consume(
    project: &Db,
    global: &Db,
    via: Via,
    id: &str,
    mode: MaintenanceMode,
    relax: Option<clairmap_contracts::rulepack::RelaxLevel>,
    stopped: &impl Fn() -> bool,
    attempted: &std::cell::Cell<bool>,
    publish: &mut impl FnMut(
        &mut Tx<'_>,
        &str,
        &ProjectionInput,
    ) -> Result<ProjectionChanges, ProjectionFailure>,
    result: &mut ProjectionRun,
    run_rules: &mut Option<ValidRules>,
) -> Result<(), DbError> {
    if stopped() {
        return Ok(());
    }
    // 每补一份就存下，时限用完时下一次从这里接着做。
    for _ in 0..MAX_PROOF_STEPS {
        if !refresh_rule_proof_step(project, global, via, relax)? {
            break;
        }
        result.certified = true;
        attempted.set(true);
        if stopped() {
            break;
        }
    }
    let Some(rules) =
        global.read(|g| Ok(project.read(|local| rule_version::complete(g, local))))??
    else {
        return Ok(());
    };
    *run_rules = Some(rules.clone());
    let rules = &rules;
    let fp = rules
        .target()
        .ok_or(DbError::InvalidOptions("图谱维护缺规则证明"))?;
    let valid_target = |cp: &Checkpoint| cp.target.as_deref().is_some_and(|fp| rules.contains(fp));
    let mut cp = project.read(checkpoint)?;
    if mode == MaintenanceMode::Backfill
        && (cp.scan_complete
            || cp.phase == ProjectionState::BackfillRequired
            || !valid_target(&cp)
            || cp.policy != Some(i64::from(POLICY_REVISION)))
    {
        project.write(progress_spec(via, id), |tx| setup_backfill(tx, fp))?;
        cp = project.read(checkpoint)?;
        result.advanced = true;
    } else if !cp.scan_complete && cp.phase == ProjectionState::Pending && !valid_target(&cp) {
        // 扫到一半规则变了。按旧规则续扫没有意义，从头按当前规则扫，同一套规则只重来一次。
        project.write(progress_spec(via, id), |tx| {
            if checkpoint(&tx.query_view())? == cp {
                setup_backfill(tx, fp)?;
            }
            Ok::<_, SqlError>(())
        })?;
        cp = project.read(checkpoint)?;
        result.advanced = true;
    }
    while !stopped()
        && !cp.scan_complete
        && cp.phase == ProjectionState::Pending
        && valid_target(&cp)
        && cp.policy == Some(i64::from(POLICY_REVISION))
    {
        project.write(progress_spec(via, id), |tx| {
            // 另一进程已推进时，从其水位续做，不重置或倒退。
            let current = checkpoint(&tx.query_view())?;
            if !current.scan_complete && valid_target(&current) {
                scan_page(tx, &current, rules)?;
            }
            Ok::<_, SqlError>(())
        })?;
        attempted.set(true);
        cp = project.read(checkpoint)?;
        result.advanced = true;
    }
    let mut after = String::new();
    let mut conflicts = 0;
    // 流水线的时间片在事务之间生效。撤销已经完成的投影会使大文档在每一轮重复耗尽时间片。
    let pipeline = matches!(mode, MaintenanceMode::Pipeline { .. });
    let stop_write = || !pipeline && stopped();
    while !stopped() {
        let (cp, work) = project.read(|view| plan(view, &after, rules, pipeline))?;
        attempted.set(true);
        let Some(last) = work.last().map(|item| item.doc.clone()) else {
            break;
        };
        let (ready, waiting): (Vec<_>, Vec<_>) = work.into_iter().partition(|item| {
            item.observed.blocked.is_none()
                && item.row.pending.as_ref() == Some(&item.observed.input)
        });
        if !ready.is_empty() {
            let nested = global.read(|g| {
                Ok(project.write(
                    OpSpec::new(AuditAction::GraphProject, via).target(id),
                    |tx| apply_batch(tx, &cp, g, rules, &ready, &stop_write, publish),
                ))
            })?;
            match nested {
                Ok(changes) => {
                    result.advanced = true;
                    result.documents += ready.len() as u64;
                    result.entities_changed = result
                        .entities_changed
                        .saturating_add(changes.entities_changed);
                    result.relations_changed = result
                        .relations_changed
                        .saturating_add(changes.relations_changed);
                }
                Err(WriteError::Op(BatchFailure::Interrupted)) => break,
                Err(WriteError::Op(BatchFailure::Superseded)) => {
                    conflicts += 1;
                    if conflicts >= 3 {
                        break;
                    }
                    continue;
                }
                Err(WriteError::Op(BatchFailure::Rejected(index, reason, _, frequent_value))) => {
                    // 整批已回滚。只给失败者记原因；其余文档下轮继续，不发布半份证据闭包。
                    let item = &ready[index];
                    set_rejected(project, via, id, item, rules, reason, frequent_value)?;
                    result.failed += 1;
                    result.advanced = true;
                    retry_other(
                        project,
                        global,
                        via,
                        id,
                        rules,
                        &ready,
                        index,
                        stopped,
                        &stop_write,
                        publish,
                        result,
                    )?;
                }
                Err(error) => return Err(error.into()),
            }
        }
        let changed = waiting
            .iter()
            .filter(|item| {
                item.row.pending.as_ref() != Some(&item.observed.input)
                    || item.row.reason != item.observed.blocked.or(Some(ProjectionReason::Queued))
            })
            .collect::<Vec<_>>();
        let mut ready_after_refresh = None;
        if !changed.is_empty() {
            result.advanced = true;
            project.write(progress_spec(via, id), |tx| {
                for item in changed {
                    let view = tx.query_view();
                    let old = document(&view, &item.doc)?;
                    let observed = observe(&view, &item.doc, Some(rules))?;
                    if observed.blocked.is_none() && old.as_ref() == Some(&item.row) {
                        ready_after_refresh.get_or_insert_with(|| item.doc.clone());
                    }
                    register(tx, &item.doc, old.as_ref(), observed)?;
                }
                Ok::<_, SqlError>(())
            })?;
        }
        conflicts = 0;
        // 输入刚对账的这页再读一次，随后才前移，避免只能等下一次用户操作。
        if ready_after_refresh.is_none() {
            after = last;
        }
    }
    Ok(())
}

fn set_rejected(
    project: &Db,
    via: Via,
    id: &str,
    item: &Work,
    rules: &ValidRules,
    reason: ProjectionReason,
    frequent_value: bool,
) -> Result<(), DbError> {
    Ok(project.write(progress_spec(via, id), |tx| {
        let view = tx.query_view();
        let old = document(&view, &item.doc)?;
        if old.as_ref() == Some(&item.row) {
            let observed = observe(&view, &item.doc, Some(rules))?;
            if observed.input == item.observed.input && observed.blocked.is_none() {
                register(
                    tx,
                    &item.doc,
                    old.as_ref(),
                    Observed {
                        blocked: Some(reason),
                        ..observed
                    },
                )?;
                if reason == ProjectionReason::BudgetExceeded {
                    super::limit::record_cause(tx, &item.doc, frequent_value)?;
                }
            }
        }
        Ok::<_, SqlError>(())
    })?)
}

#[allow(clippy::too_many_arguments)]
fn retry_other(
    project: &Db,
    global: &Db,
    via: Via,
    id: &str,
    rules: &ValidRules,
    work: &[Work],
    rejected: usize,
    stopped: &impl Fn() -> bool,
    stop_write: &impl Fn() -> bool,
    publish: &mut impl FnMut(
        &mut Tx<'_>,
        &str,
        &ProjectionInput,
    ) -> Result<ProjectionChanges, ProjectionFailure>,
    result: &mut ProjectionRun,
) -> Result<(), DbError> {
    for (index, item) in work.iter().enumerate() {
        if index == rejected || stopped() {
            continue;
        }
        let cp = project.read(checkpoint)?;
        match global.read(|g| {
            Ok(project.write(
                OpSpec::new(AuditAction::GraphProject, via).target(id),
                |tx| {
                    apply_batch(
                        tx,
                        &cp,
                        g,
                        rules,
                        std::slice::from_ref(item),
                        stop_write,
                        publish,
                    )
                },
            ))
        })? {
            Ok(changes) => {
                result.documents += 1;
                result.entities_changed = result
                    .entities_changed
                    .saturating_add(changes.entities_changed);
                result.relations_changed = result
                    .relations_changed
                    .saturating_add(changes.relations_changed);
            }
            Err(WriteError::Op(BatchFailure::Rejected(_, reason, _, frequent_value))) => {
                set_rejected(project, via, id, item, rules, reason, frequent_value)?;
                result.failed += 1;
            }
            Err(WriteError::Op(BatchFailure::Superseded | BatchFailure::Interrupted)) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

pub(crate) fn pipeline_due(view: &Query<'_>) -> Result<bool, SqlError> {
    let has_table = view.query_i64(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE name='grf_projection_state')",
        &[],
    )? != 0;
    if !has_table {
        return Ok(false);
    }
    let cp = checkpoint(view)?;
    Ok(super::xref::due(view)? || (cp.phase != ProjectionState::BackfillRequired && (!cp.scan_complete || view.query_i64(
        "SELECT EXISTS (SELECT 1 FROM grf_doc_projection WHERE state='pending' AND reason='queued')",
        &[],
    )? != 0)))
}

pub(super) fn xref_backfill_due(view: &Query<'_>) -> Result<bool, SqlError> {
    view.query_i64(
        "SELECT coalesce(policy_revision=?1 AND phase!='backfill_required',0)
         FROM grf_projection_state WHERE key='project'",
        &[LAST_LOCAL_POLICY.into()],
    )
    .map(|due| due != 0)
}

pub(super) fn xref_backfill_page(
    view: &Query<'_>,
    after: &str,
) -> Result<Vec<(String, u32)>, SqlError> {
    view.query_all(
        "SELECT document_id,published_generation FROM grf_doc_projection
         WHERE document_id>?1 AND state='current' AND json_extract(published_input,'$.policy_revision')=?2
         ORDER BY document_id LIMIT ?3",
        &[after.into(),LAST_LOCAL_POLICY.into(),PUBLISH_PAGE.into()],
        |r| Ok((r.get_text(0)?,u32::try_from(r.get_i64(1)?).map_err(|_| SqlError::row_shape(1))?)),
    )
}

pub(super) fn xref_backfill_complete(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE grf_projection_state SET policy_revision=?1 WHERE key='project' AND policy_revision=?2",
        &[POLICY_REVISION.into(),LAST_LOCAL_POLICY.into()],
    )?;
    Ok(())
}

pub(super) const FAILED_PROJECTION: &str =
    "'partial_parse','truncated_extraction','budget_exceeded','failed'";

fn queued_and_failed(
    view: &Query<'_>,
) -> Result<(u64, Vec<clairmap_contracts::parse_cmd::ReasonCount>), SqlError> {
    let counts = view.query_all(
        &format!(
            "SELECT reason, count(*) FROM grf_doc_projection WHERE state='pending'
                  AND (reason='queued' OR reason IN ({FAILED_PROJECTION})) GROUP BY reason"
        ),
        &[],
        |r| {
            Ok(clairmap_contracts::parse_cmd::ReasonCount {
                reason: r.get_text(0)?,
                count: u64::try_from(r.get_i64(1)?).map_err(|_| SqlError::row_shape(1))?,
            })
        },
    )?;
    let mut queued = 0;
    let mut failed = Vec::new();
    for count in counts {
        if count.reason == "queued" {
            queued = count.count;
        } else {
            failed.push(count);
        }
    }
    Ok((queued, failed))
}

/// 图谱段里没有失败、也还不能发布的资料。
#[derive(Default)]
pub(crate) struct WaitingPublications {
    /// 按失效的规则抽取，等用户重抽。
    pub(crate) rules_changed: u64,
    /// 规则有效而解析或抽取的完成记录对不上，等上游重新提交。
    pub(crate) upstream: u64,
}

/// 规则证明不齐时还分不清两种等待，由补证明的待办占住图谱段，这里不计数。
pub(crate) fn waiting_publications(
    view: &Query<'_>,
    global: &Query<'_>,
) -> Result<WaitingPublications, SqlError> {
    let Some(rules) = rule_version::complete(global, view)? else {
        return Ok(WaitingPublications::default());
    };
    view.query_row(
        "SELECT coalesce(sum(NOT valid),0), coalesce(sum(valid),0) FROM (
           SELECT coalesce(json_extract(pending_input,'$.ruleset_fp'),'')
                    IN (SELECT value FROM json_each(?1) UNION ALL SELECT '') AS valid
           FROM grf_doc_projection WHERE state='pending' AND reason='stale_input')",
        &[(&rules.json()?).into()],
        |row| {
            let count =
                |index| u64::try_from(row.get_i64(index)?).map_err(|_| SqlError::row_shape(index));
            Ok(WaitingPublications {
                rules_changed: count(0)?,
                upstream: count(1)?,
            })
        },
    )
}

pub(crate) struct PipelineCounts {
    pub(crate) projection: ProjectionStatus,
    pub(crate) done: u64,
    pub(crate) pending: u64,
    pub(crate) failed: Vec<clairmap_contracts::parse_cmd::ReasonCount>,
}

/// 抽取做完、等着发布到图谱的资料。项目还没补建图谱时要等用户同意，不算。
pub(crate) fn queued_documents(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    if checkpoint(view)?.phase == ProjectionState::BackfillRequired {
        return Ok(Vec::new());
    }
    view.query_all(
        "SELECT document_id FROM grf_doc_projection WHERE state='pending' AND reason='queued'",
        &[],
        |row| row.get_text(0),
    )
}

pub(crate) fn pipeline_counts(view: &Query<'_>) -> Result<PipelineCounts, SqlError> {
    let projection = store::coverage(view)?.1;
    let count = |sql| -> Result<u64, SqlError> {
        u64::try_from(view.query_i64(sql, &[])?).map_err(|_| SqlError::row_shape(0))
    };
    let (mut pending, failed) = queued_and_failed(view)?;
    let done = count("SELECT published_documents FROM grf_projection_state WHERE key='project'")?;
    let cp = checkpoint(view)?;
    if cp.phase == ProjectionState::BackfillRequired {
        pending = 0;
    } else if !cp.scan_complete {
        pending = pending.max(1);
    }
    Ok(PipelineCounts {
        projection,
        done,
        pending,
        failed,
    })
}

/// 图谱里这份资料现在用的是哪一代解析结果；没发布过、已撤下的为空。
pub(crate) fn published_generation(view: &Query<'_>, doc: &str) -> Result<Option<u32>, SqlError> {
    let found = view.query_opt(
        "SELECT published_generation FROM grf_doc_projection WHERE document_id=?1",
        &[doc.into()],
        |row| row.get_opt_i64(0),
    )?;
    found
        .flatten()
        .map(|generation| u32::try_from(generation).map_err(|_| SqlError::row_shape(0)))
        .transpose()
}

/// 图谱里每份资料现在用的是哪一代解析结果。
pub(crate) fn published_generations(view: &Query<'_>) -> Result<Vec<(String, u32)>, SqlError> {
    view.query_all(
        "SELECT document_id,published_generation FROM grf_doc_projection WHERE published_generation IS NOT NULL",
        &[],
        |row| {
            Ok((
                row.get_text(0)?,
                u32::try_from(row.get_i64(1)?).map_err(|_| SqlError::row_shape(1))?,
            ))
        },
    )
}

/// 已发布且仍可读的投影，带证据所属的解析代次。
pub(crate) fn published_risk_inputs(view: &Query<'_>) -> Result<Vec<(String, u32)>, SqlError> {
    view.query_all(
        "SELECT document_id, published_generation FROM grf_doc_projection
         WHERE state='current' ORDER BY document_id",
        &[],
        |row| {
            Ok((
                row.get_text(0)?,
                u32::try_from(row.get_i64(1)?).map_err(|_| SqlError::row_shape(1))?,
            ))
        },
    )
}

/// 里面 [`risk_input`] 有值的份数。
pub(crate) fn risk_inputs_among(view: &Query<'_>, docs: &[String]) -> Result<u64, SqlError> {
    Ok(published_among(view, docs)?.len() as u64)
}

pub(crate) fn risk_input(view: &Query<'_>, doc: &str) -> Result<Option<u32>, SqlError> {
    view.query_opt(
        "SELECT published_generation FROM grf_doc_projection WHERE document_id=?1 AND state='current'",
        &[doc.into()],
        |row| u32::try_from(row.get_i64(0)?).map_err(|_| SqlError::row_shape(0)),
    )
}

/// 发布未完成的资料不提供否定证据。没有上一版的终态失败不影响别的资料。
///
/// 两种资料要等，条件各管各的：
/// - 已发布、规则已失效：按自己抽取时的选项也对不上当前规则。带不带模型词表的两个有效指纹都算有效。
/// - 待发布：有上一版的，或没到终态失败的。这一支只看发布进度，与规则是否有效无关。
pub(crate) fn risk_waiting_documents(
    view: &Query<'_>,
    global: &Query<'_>,
    docs: &[String],
) -> Result<Vec<String>, SqlError> {
    if docs.is_empty() {
        return Ok(Vec::new());
    }
    // 没有证明时集合为空，已发布的都要等。
    let rules = rule_version::valid(global, view)?;
    let docs = serde_json::to_string(docs).map_err(|_| SqlError::row_shape(0))?;
    let candidates = view.query_all(
        &format!(
            "SELECT p.document_id,p.state='current',p.published_ruleset
             FROM json_each(?1) j CROSS JOIN grf_doc_projection p ON p.document_id=j.value
             WHERE p.state='current'
                OR (p.state='pending' AND (p.published_input IS NOT NULL
                    OR coalesce(p.reason, 'queued') NOT IN ({FAILED_PROJECTION})))"
        ),
        &[docs.as_str().into()],
        |row| {
            let valid =
                row.get_i64(1)? != 0 && row.get_opt_text(2)?.is_some_and(|fp| rules.contains(&fp));
            Ok((!valid).then_some(row.get_text(0)?))
        },
    )?;
    let candidates = candidates.into_iter().flatten().collect();
    current_risk_sources(view, candidates)
}

/// 解析提交可以先于抽取通知。此时登记仍指向已发布的旧代，账号的完整支持须等新代发布。
pub(crate) fn risk_waiting_account_documents(
    view: &Query<'_>,
    global: &Query<'_>,
    docs: &[String],
) -> Result<Vec<String>, SqlError> {
    let mut waiting = risk_waiting_documents(view, global, docs)?;
    if docs.is_empty() {
        return Ok(waiting);
    }
    let published = published_among(view, docs)?;
    waiting.extend(current_risk_sources(
        view,
        parse::replaced_risk_generations(view, &published)?,
    )?);
    waiting.sort_unstable();
    waiting.dedup();
    Ok(waiting)
}

/// 里面已发布的资料与发布时的解析代次。
fn published_among(view: &Query<'_>, docs: &[String]) -> Result<Vec<(String, u32)>, SqlError> {
    let docs = serde_json::to_string(docs).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        "SELECT p.document_id,p.published_generation FROM json_each(?1) j
         CROSS JOIN grf_doc_projection p ON p.document_id=j.value
         WHERE p.state='current' AND p.published_generation IS NOT NULL",
        &[docs.as_str().into()],
        |row| {
            let generation = u32::try_from(row.get_i64(1)?).map_err(|_| SqlError::row_shape(1))?;
            Ok((row.get_text(0)?, generation))
        },
    )
}

/// 里面最新一代已经发布进图谱的：放得下，不用再逐份算大小。
pub(crate) fn settled_among(
    view: &Query<'_>,
    docs: &[String],
) -> Result<std::collections::BTreeSet<String>, SqlError> {
    if docs.is_empty() || !crate::infra::db::has_migration(view, "grf", 1)? {
        return Ok(std::collections::BTreeSet::new());
    }
    let published = published_among(view, docs)?;
    let replaced = parse::replaced_risk_generations(view, &published)?;
    let mut settled: std::collections::BTreeSet<_> = published
        .into_iter()
        .map(|(document, _)| document)
        .collect();
    for document in replaced {
        settled.remove(&document);
    }
    Ok(settled)
}

/// 有上一版的待发布资料，供风险段查找已登记的证据依赖。
pub(crate) fn risk_republishing_documents(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    let candidates = view.query_all(
        "SELECT document_id FROM grf_doc_projection
         WHERE state='pending' AND published_input IS NOT NULL",
        &[],
        |row| row.get_text(0),
    )?;
    current_risk_sources(view, candidates)
}

#[cfg(test)]
thread_local! {
    static ONE_BY_ONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 期间改回一份一份查，供测试比对。
#[cfg(test)]
pub(super) fn checking_one_by_one<T>(f: impl FnOnce() -> T) -> T {
    ONE_BY_ONE.set(true);
    let result = f();
    ONE_BY_ONE.set(false);
    result
}

fn current_risk_sources(
    view: &Query<'_>,
    candidates: Vec<String>,
) -> Result<Vec<String>, SqlError> {
    #[cfg(test)]
    if ONE_BY_ONE.get() {
        let mut current = Vec::new();
        for doc in candidates {
            if ingest::document_visibility(view, &doc)? == Some(ingest::DocumentVisibility::Current)
                && !history_only(view, &doc)?
            {
                current.push(doc);
            }
        }
        return Ok(current);
    }
    // 重抽以后全部资料都在等发布，状态、发现清单和流水线的每一批都要查一遍，所以成批查。
    let mut current = ingest::current_documents(view, &candidates)?;
    for (doc, value) in meta_get_each(view, HISTORY_PREFIX, &candidates)? {
        if current.contains(&doc) && is_history(&value)? {
            current.remove(&doc);
        }
    }
    Ok(candidates
        .into_iter()
        .filter(|doc| current.contains(doc))
        .collect())
}

pub(crate) fn published_risk_count(view: &Query<'_>) -> Result<u64, SqlError> {
    let count = view.query_i64(
        "SELECT published_documents FROM grf_projection_state WHERE key='project'",
        &[],
    )?;
    u64::try_from(count).map_err(|_| SqlError::row_shape(0))
}

pub(crate) fn publication_generation(view: &Query<'_>) -> Result<i64, SqlError> {
    view.query_i64(
        "SELECT generation FROM grf_projection_state WHERE key='project'",
        &[],
    )
}

pub(crate) fn pipeline_failures(view: &Query<'_>) -> Result<Vec<jobs::FailureRow>, SqlError> {
    let migrated = crate::infra::db::has_migration(view, "grf", 2)?;
    let attempt_columns = if migrated {
        "attempt_hlc, attempts"
    } else {
        "0, 0"
    };
    view.query_all(
        &format!("SELECT document_id, reason, {attempt_columns} FROM grf_doc_projection WHERE state='pending' AND reason IN ({FAILED_PROJECTION})"),
        &[],
        |r| {
            let document = r.get_text(0)?;
            Ok(jobs::FailureRow {
                id: document.clone(), document, reason: r.get_text(1)?, stamp: r.get_i64(2)?,
                attempts: u32::try_from(r.get_i64(3)?).map_err(|_| SqlError::row_shape(3))?,
                channel: None,
            })
        },
    )
}

pub(crate) fn retry_pipeline_document(tx: &mut Tx<'_>, document: &str) -> Result<bool, SqlError> {
    Ok(tx.execute(
        &format!(
            "UPDATE grf_doc_projection SET reason='queued'
                  WHERE document_id=?1 AND state='pending' AND reason IN ({FAILED_PROJECTION})"
        ),
        &[document.into()],
    )? == 1)
}

#[cfg(test)]
pub(crate) fn stage_republication_budget_failure(
    session: &crate::modules::project::ProjectSession,
    doc: &str,
) {
    session
        .db
        .write(OpSpec::new(AuditAction::GraphProject, session.via), |tx| {
            let old = document(&tx.query_view(), doc)?.expect("夹具已有投影记录");
            assert!(old.published.is_some(), "夹具必须已有上一版投影");
            let failed = Document {
                published: old.published.clone(),
                pending: old.pending.clone().or_else(|| old.published.clone()),
                state: DocState::Pending,
                reason: Some(ProjectionReason::BudgetExceeded),
            };
            write_document(tx, doc, Some(&old), &failed)
        })
        .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::audit::{EventFilter, count_events};
    use crate::modules::extract::{ExtractRequest, ExtractScope, run_extract_committing};
    use crate::modules::graph::tests::{stage, stage_paragraphs};
    use crate::modules::ingest::test_support::{TestProject, write_tx};
    use clairmap_contracts::extract_cmd::ExtractTrigger;
    use serde_json::json;

    fn insert_document(project: &TestProject, label: &str) -> String {
        let reply = project
            .env
            .engine()
            .run_command("note.add", json!({"text": label, "no_parse": true}))
            .expect("导入测试文档");
        reply.data["document_id"]
            .as_str()
            .expect("文档 ID")
            .to_owned()
    }

    #[test]
    fn grf_008_plt_019_sources_checked_together_match_checking_them_one_by_one() {
        use ingest::DocumentVisibility::{Current, Deleted, History};
        let project = TestProject::new();
        let docs: Vec<_> = (0..7)
            .map(|n| insert_document(&project, &format!("测试样本·虚拟数据 {n}")))
            .collect();
        write_tx(&project.session, |tx| {
            for (doc, visibility) in docs.iter().zip([Current, History, Deleted]) {
                ingest::visibility_fixture(tx, doc, visibility)?;
            }
            meta_set(tx, &history_key(&docs[3]), "1")?;
            meta_set(tx, &history_key(&docs[4]), "0")?;
            meta_set(tx, &history_key(&docs[1]), "1").map(drop)
        });
        let missing = "doc_00000000000000000000000000000000".to_owned();
        // 次序与重复照原样留着，调用方自己去重。
        let mut candidates: Vec<_> = docs.iter().rev().cloned().collect();
        candidates.extend([missing, docs[5].clone()]);
        project
            .session
            .db
            .read(|view| {
                let expected =
                    checking_one_by_one(|| current_risk_sources(view, candidates.clone()))?;
                assert_eq!(expected.len(), 5, "要有留下的也有去掉的");
                // 一条语句带几千个编号也不分批，条数多少都一样。
                for count in [1, 999, 1000, 1001, 2032] {
                    let mut many: Vec<_> = (0..count).map(|n| format!("doc_{n:032x}")).collect();
                    many[count - 1] = docs[5].clone();
                    assert_eq!(
                        current_risk_sources(view, many)?,
                        [docs[5].clone()],
                        "{count}"
                    );
                }
                assert_eq!(current_risk_sources(view, candidates.clone())?, expected);
                assert!(current_risk_sources(view, Vec::new())?.is_empty());
                Ok(())
            })
            .unwrap();
        // 查的中途别处提交了改动：这一次读到的仍全是之前的。
        project
            .session
            .db
            .read(|view| {
                let before = current_risk_sources(view, docs.clone())?;
                write_tx(&project.session, |tx| {
                    ingest::visibility_fixture(tx, &docs[5], History)?;
                    meta_set(tx, &history_key(&docs[6]), "1").map(drop)
                });
                assert_eq!(current_risk_sources(view, docs.clone())?, before);
                Ok(())
            })
            .unwrap();
        let after = project
            .session
            .db
            .read(|view| current_risk_sources(view, docs.clone()))
            .unwrap();
        assert!(!after.contains(&docs[5]) && !after.contains(&docs[6]));
        write_tx(&project.session, |tx| {
            meta_set(tx, &history_key(&docs[0]), "坏值").map(drop)
        });
        let broken = project
            .session
            .db
            .read(|view| current_risk_sources(view, docs.clone()));
        assert!(broken.is_err(), "标记读不懂时照旧报错，不当成现行");
    }

    /// 只认这一个指纹时的发布代次。
    fn current_as(view: &Query<'_>, doc: &str, fp: &str) -> Result<Option<u32>, SqlError> {
        let proof = rule_version::stored(view)?.filter(|proof| proof.fingerprint == fp);
        document_current(view, doc, &ValidRules::for_test(proof))
    }

    fn extract_documents(project: &TestProject) -> String {
        let summary = run_extract_committing(
            &project.session,
            &project.runtime.global,
            &ExtractRequest {
                trigger: ExtractTrigger::Manual,
                scope: ExtractScope::Queued,
                threads: 1,
                doc_timeout: Duration::from_secs(5),
                max_mentions: 100,
                interrupt: None,
                yara_max_mb: 1,
                sandbox: None,
            },
            None,
            Some(&invalidate_document),
        )
        .expect("提交抽取事实");
        assert_eq!(summary.failed, 0);
        assert_eq!(summary.truncated, 0);
        summary.ruleset
    }

    fn successful_publications(project: &TestProject) -> u64 {
        project
            .session
            .db
            .read(|view| {
                count_events(
                    view,
                    &EventFilter {
                        actions: &["graph_project".into()],
                        outcome: Some("success"),
                        ..EventFilter::default()
                    },
                )
            })
            .expect("查询投影审计")
    }

    #[test]
    fn plt_019_grf_001_projection_distinguishes_queued_and_failed_inputs() {
        let project = TestProject::new();
        let good = insert_document(&project, "测试样本·完整资料");
        let bad = insert_document(&project, "测试样本·截断资料");
        let blocked = insert_document(&project, "测试样本·等待解析");
        stage_paragraphs(
            &project.session,
            &good,
            1,
            false,
            &["合成节点 198.51.100.9:5432"],
        );
        stage(&project, &bad, 1, true);
        extract_documents(&project);
        write_tx(&project.session, |tx| {
            invalidate_source_change(tx, &blocked)
        });
        let engine = project.env.engine();
        let command = |name, params| engine.run_command(name, params).unwrap().data;
        let projection = || {
            crate::commands::with_test_read_budget(None, || {
                command("entity.list", json!({}))["projection"].clone()
            })
        };
        let mixed = projection();
        assert_eq!(mixed["state"], "pending");
        assert_eq!(mixed["pending"], 1);
        assert_eq!(mixed["failed"], 1);
        super::with_test_run_budget(Duration::from_secs(60), || {
            command("pipeline.run", json!({"segment":["graph"]}));
        });
        let failed = projection();
        assert_eq!(failed["state"], "failed");
        assert_eq!(failed["pending"], 0);
        assert_eq!(failed["failed"], 1);
        let pipeline = command("pipeline.status", json!({}));
        let graph = pipeline["segments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["segment"] == "graph")
            .unwrap();
        assert_eq!(graph["pending"], 0);
        assert_eq!(graph["failed"], 1);
        let failure = command("pipeline.failures", json!({"segment":"graph"}));
        assert_eq!(failure["items"][0]["reason"], "partial_parse");
        assert_eq!(failure["items"][0]["document_id"], bad);
        assert_eq!(failure["items"][0]["retryable"], false);
        let retry = command("pipeline.retry", json!({"segment":"graph","doc":[bad]}));
        assert_eq!(retry["requeued"], 0);
        assert_eq!(projection(), failed);
    }

    #[test]
    fn plt_019_graph_partial_parse_records_real_attempt_and_omits_legacy_zero() {
        let project = TestProject::new();
        let doc = insert_document(&project, "测试样本·虚拟数据");
        stage(&project, &doc, 1, true);
        extract_documents(&project);
        let engine = project.env.engine();
        let failures = || {
            engine
                .run_command("pipeline.failures", json!({"segment":"graph"}))
                .unwrap()
                .data
        };
        let before = failures();
        let row = &before["items"][0];
        assert_eq!(row["document_id"], doc);
        assert_eq!(row["reason"], "partial_parse");
        assert_eq!(row["attempts"], 1);
        assert!(
            row["last_attempt_at"]
                .as_str()
                .is_some_and(|stamp| !stamp.starts_with("1970"))
        );
        write_tx(&project.session, |tx| invalidate_source_change(tx, &doc));
        assert_eq!(failures(), before);

        // 旧版已经落下失败，但没有记录尝试。读接口不能用纪元零点填补。
        write_tx(&project.session, |tx| {
            tx.execute(
                "UPDATE grf_doc_projection SET attempt_hlc=0, attempts=0 WHERE document_id=?1",
                &[(&doc).into()],
            )
        });
        let legacy = failures();
        assert!(legacy["items"][0].get("last_attempt_at").is_none());
        assert!(legacy["items"][0].get("attempts").is_none());
    }

    #[test]
    fn plt_019_graph_commits_the_batch_when_the_slice_expires_mid_write() {
        let _budget = test_run_budget(Duration::MAX);
        let project = TestProject::new();
        let doc = insert_document(&project, "测试样本·虚拟数据");
        stage(&project, &doc, 1, false);
        let fp = extract_documents(&project);
        let assemblies = extract::assembly_count();
        let engine = project.env.engine();
        let status = engine.run_command("pipeline.status", json!({})).unwrap();
        assert!(status.error.is_none());
        assert_eq!(status.data["segments"][2]["state"], "queued");
        assert_eq!(extract::assembly_count(), assemblies);
        let expired = std::cell::Cell::new(false);
        let run = maintain(
            &project.session.db,
            &project.runtime.global,
            Via::Cli,
            MaintenanceMode::Pipeline {
                deadline: Instant::now() + RUN_BUDGET,
            },
            Default::default(),
            || expired.get(),
            |_, _, _| {
                expired.set(true);
                Ok(ProjectionChanges::default())
            },
        )
        .unwrap();
        assert!(expired.get());
        assert_eq!(extract::assembly_count(), assemblies);
        assert_eq!(run.documents, 1);
        assert_eq!(successful_publications(&project), 1);
        assert_eq!(
            project
                .session
                .db
                .read(|v| current_as(v, &doc, &fp))
                .unwrap(),
            Some(1)
        );
    }

    #[test]
    fn grf_001_retry_without_extraction_republishes_one_batch_and_no_duplicate() {
        let _budget = test_run_budget(Duration::MAX);
        let p = TestProject::new();
        let doc = insert_document(&p, "重试测试文档");
        stage(&p, &doc, 1, false);
        let fp = extract_documents(&p);
        let db = &p.session.db;
        let global = &p.runtime.global;
        let run = maintain(
            db,
            global,
            Via::Cli,
            MaintenanceMode::Queued,
            Default::default(),
            || false,
            |_, _, _| Err(ProjectionFailure::BudgetExceeded),
        )
        .expect("保留超限待办");
        assert_eq!(
            run.projection.reason,
            Some(ProjectionReason::BudgetExceeded)
        );
        assert_eq!(run.projection.state, ProjectionState::Failed);
        assert_eq!(run.projection.pending, Some(0));
        assert_eq!(run.projection.failed, Some(1));
        assert_eq!(run.failed, 1);
        assert_eq!(successful_publications(&p), 0);
        let run = maintain(
            db,
            global,
            Via::Cli,
            MaintenanceMode::Queued,
            Default::default(),
            || false,
            |_, id, version| {
                assert_eq!(id, doc);
                assert_eq!(version.parse_generation, 1);
                Ok(ProjectionChanges::default())
            },
        )
        .expect("不重抽取也能发布");
        assert_eq!(run.documents, 1);
        assert_eq!(run.projection.state, ProjectionState::Current);
        assert_eq!(db.read(|v| current_as(v, &doc, &fp)).unwrap(), Some(1));
        let run = maintain(
            db,
            global,
            Via::Cli,
            MaintenanceMode::Queued,
            Default::default(),
            || false,
            |_, _, _| panic!("已发布输入不得重复消费"),
        )
        .expect("重复消费无写入");
        assert_eq!(run.documents, 0);
        assert_eq!(successful_publications(&p), 1);
    }

    #[test]
    fn grf_001_graph_project_audit_distinguishes_integrity_budget_and_stale() {
        let p = TestProject::new();
        let doc = insert_document(&p, "发布失败审计夹具");
        stage(&p, &doc, 0, false);
        extract_documents(&p);
        for (failure, expected, reason) in [
            (
                ProjectionFailure::Integrity,
                "integrity",
                ProjectionReason::Failed,
            ),
            (
                ProjectionFailure::BudgetExceeded,
                "budget_exceeded",
                ProjectionReason::BudgetExceeded,
            ),
            (
                ProjectionFailure::Stale,
                "stale_input",
                ProjectionReason::StaleInput,
            ),
            (
                ProjectionFailure::Sql(SqlError::row_shape(0)),
                "sql_error",
                ProjectionReason::Failed,
            ),
        ] {
            let error = std::cell::RefCell::new(Some(failure));
            let result = with_test_run_budget(Duration::from_secs(600), || {
                maintain(
                    &p.session.db,
                    &p.runtime.global,
                    Via::Cli,
                    MaintenanceMode::Queued,
                    Default::default(),
                    || false,
                    |_, _, _| Err(error.borrow_mut().take().expect("每次只尝试一份")),
                )
            })
            .unwrap();
            assert_eq!(
                (result.documents, result.failed, result.projection.reason),
                (0, 1, Some(reason))
            );
            let audit = crate::modules::audit::list_events(&p.session.db).unwrap();
            let last = audit
                .iter()
                .rev()
                .find(|event| event.action == "graph_project")
                .unwrap();
            assert_eq!(last.outcome, "failure");
            assert_eq!(last.detail.as_ref().unwrap()["error_class"], expected);
        }
    }

    #[test]
    fn grf_001_partial_parse_preserves_published_input_and_rejects_late_notification() {
        let _budget = test_run_budget(Duration::MAX);
        let p = TestProject::new();
        let doc = insert_document(&p, "独立解析覆盖测试文档");
        stage(&p, &doc, 1, false);
        let fp = extract_documents(&p);
        let db = &p.session.db;
        let global = &p.runtime.global;
        maintain(
            db,
            global,
            Via::Cli,
            MaintenanceMode::Queued,
            Default::default(),
            || false,
            |_, _, _| Ok(ProjectionChanges::default()),
        )
        .unwrap();
        let proof = db.read(|view| extract::graph_input(view, &doc, 1)).unwrap();
        stage(&p, &doc, 2, true);
        assert_eq!(db.read(|v| current_as(v, &doc, &fp)).unwrap(), None);
        assert_eq!(extract_documents(&p), fp, "截断解析不等于抽取截断");
        let stamp = &proof.producers[&extract::FactProducer::Rules];
        write_tx(&p.session, |tx| {
            invalidate_document(
                tx,
                extract::FactCommit {
                    document: &doc,
                    generation: 1,
                    producer: extract::FactProducer::Rules,
                    coverage: extract::FactCoverage::Complete,
                    rule_task: proof.rule.as_ref().map(|(task, _)| task.as_str()),
                    revision: stamp.revision,
                    storage_dropped: stamp.storage_dropped,
                    candidates_rejected: stamp.candidates_rejected,
                },
            )
        });
        let run = maintain(
            db,
            global,
            Via::Cli,
            MaintenanceMode::Queued,
            Default::default(),
            || false,
            |_, _, _| panic!("解析不完整不得退役旧证据"),
        )
        .expect("保留原发布证明");
        assert_eq!(run.projection.reason, Some(ProjectionReason::PartialParse));
        let row = db.read(|v| document(v, &doc)).unwrap().unwrap();
        assert_eq!(row.published.unwrap().parse_generation, 1);
        let pending = row.pending.unwrap();
        assert_eq!(pending.parse_generation, 2);
        assert!(pending.partial_parse && !pending.truncated);
        assert_eq!(successful_publications(&p), 1);
    }

    /// 选好待办之后、发布之前词表撤销了，按旧词表抽的那批一份也不许发布。
    #[test]
    fn llm_006_publication_rechecks_a_dictionary_revoked_after_planning() {
        let p = TestProject::new();
        let doc = insert_document(&p, "发布前撤销词表的夹具");
        stage_paragraphs(&p.session, &doc, 1, false, &["登记人程予安"]);
        write_tx(&p.session, |tx| {
            extract::collect_model_dictionary_fixture(
                tx,
                &doc,
                [(clairmap_contracts::ontology::EntityType::Person, "程予安")],
            )
        });
        extract_documents(&p);
        let db = &p.session.db;
        let global = &p.runtime.global;
        while refresh_rule_proof_step(db, global, Via::Cli, None).unwrap() {}
        let rules = global
            .read(|g| Ok(db.read(|view| rule_version::complete(g, view))))
            .unwrap()
            .unwrap()
            .expect("两份证明已补齐");
        assert!(rules.has_automatic(), "夹具须有两个有效指纹");
        let (cp, work) = db.read(|view| plan(view, "", &rules, true)).unwrap();
        assert_eq!(work.len(), 1);
        assert!(work[0].observed.blocked.is_none(), "夹具须选中可发布的资料");
        write_tx(&p.session, |tx| {
            extract::revoke_model_dictionary(tx).map(|_| ())
        });
        let result = global
            .read(|g| {
                Ok(db.write(progress_spec(Via::Cli, &p.session.id), |tx| {
                    apply_batch(tx, &cp, g, &rules, &work, &|| false, &mut |_, _, _| {
                        panic!("规则已变，不许发布")
                    })
                }))
            })
            .unwrap();
        assert!(matches!(
            result,
            Err(WriteError::Op(BatchFailure::Superseded))
        ));
        let left = global
            .read(|g| Ok(db.read(|view| rule_version::valid(g, view))))
            .unwrap()
            .unwrap();
        assert!(left.is_empty(), "两个指纹应一起失效");
    }
}
