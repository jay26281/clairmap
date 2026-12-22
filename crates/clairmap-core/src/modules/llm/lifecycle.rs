//! 模型任务的输入证明（D163）：生命周期戳与解析代次必须同时匹配。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::location::EvidenceRevision;
use serde::{Deserialize, Serialize};

use super::store::project::{self as store, JobRow};
use crate::{
    infra::db::{Query, SqlError, Tx, meta_get, meta_set},
    modules::{ingest, parse},
};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    pub(super) generation: u32,
    epoch: EvidenceRevision,
}

impl Input {
    pub(super) fn current(view: &Query<'_>, doc: &str) -> Result<Option<Self>, SqlError> {
        let Some(epoch) = ingest::location_document(view, doc)? else {
            return Ok(None);
        };
        let Some(head) = parse::current_ir(view, doc)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            generation: head.generation,
            epoch,
        }))
    }

    /// 区分生命周期撤销和解析替代；只返回固定类别，不含输入。
    pub(super) fn stale_reason(
        &self,
        view: &Query<'_>,
        doc: &str,
    ) -> Result<Option<&'static str>, SqlError> {
        if ingest::location_document(view, doc)?.as_ref() != Some(&self.epoch) {
            return Ok(Some("stale_document"));
        }
        Ok(
            (!parse::current_ir(view, doc)?.is_some_and(|head| head.generation == self.generation))
                .then_some("stale_ir"),
        )
    }

    /// 队列可跨进程消费；用既有内部版本键，不改变迁移。只存两个修订标识，不存内容。
    pub(super) fn save(&self, tx: &mut Tx<'_>, job: &str) -> Result<(), SqlError> {
        let mut value = serde_json::to_value(self).map_err(|_| SqlError::row_shape(0))?;
        value.sort_all_objects();
        meta_set(tx, &input_key(job), &value.to_string())?;
        Ok(())
    }

    pub(super) fn of_job(view: &Query<'_>, job: &str) -> Result<Option<Self>, SqlError> {
        meta_get(view, &input_key(job))?
            .map(|value| serde_json::from_str(&value).map_err(|_| SqlError::row_shape(0)))
            .transpose()
    }
}

fn input_key(job: &str) -> String {
    format!("llm_job_input_v1:{job}")
}

/// 老版完成的任务只有调用记录里的代次。仅在当前 epoch 不晚于它的入队修订时保留其读兼容性；
/// 未绑定证明的旧队列任务不准运行，由用户重新排队。
pub(super) fn readable(view: &Query<'_>, job: &JobRow, current: &Input) -> Result<bool, SqlError> {
    if job.state == store::CANCELLED || job.error_class.as_deref() == Some("stale_extract") {
        return Ok(false);
    }
    if let Some(input) = Input::of_job(view, &job.job_id)? {
        return Ok(input == *current);
    }
    Ok(job.state == store::DONE
        && current
            .epoch
            .hlc
            .pack()
            .map_err(|_| SqlError::row_shape(0))?
            <= job.created_hlc
        && store::completed_for_generation(view, &job.job_id, current.generation)?)
}

pub(crate) struct LegacyDictionaryJob {
    pub(super) id: String,
    pub(crate) document: String,
    pub(crate) completed_hlc: i64,
    pub(crate) header: bool,
    pub(crate) generation: Option<u32>,
}

/// 供 ext@3 升级核对旧词表的完整性。缺少输入证明时，调用方不能排除该资料。
pub(crate) fn legacy_dictionary_jobs(
    view: &Query<'_>,
    after: i64,
) -> Result<Vec<LegacyDictionaryJob>, SqlError> {
    if !crate::infra::db::has_migration(view, "llm", 3)? {
        return Ok(Vec::new());
    }
    let mut jobs = store::legacy_dictionary_jobs(view, after)?;
    for job in &mut jobs {
        if let Some(saved) = meta_get(view, &input_key(&job.id))? {
            // 代次记录不一致或无法解码，都不能用于排除某词。
            job.generation = serde_json::from_str::<Input>(&saved)
                .ok()
                .map(|input| input.generation)
                .filter(|&generation| job.generation.is_none_or(|old| old == generation));
        }
    }
    Ok(jobs)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LegacyAnalysisPath {
    Header,
    Body,
}

pub(crate) struct LegacyDictionaryAnalysis {
    pub(crate) path: LegacyAnalysisPath,
    pub(crate) classified: bool,
}

struct HeaderTraceAllowlist {
    tasks: &'static [&'static str],
    candidates: &'static [&'static str],
    templates: &'static [&'static str],
    audit_operations: &'static [&'static str],
}

/// 只有这些明确的表头痕迹可以降低单条痕迹的证据要求。新类型默认走正文。
const HEADER_TRACES: HeaderTraceAllowlist = HeaderTraceAllowlist {
    tasks: &["header_map"],
    candidates: &["column"],
    templates: &["header_map", "header_template"],
    audit_operations: &[
        "header_template",
        "header_cache_reuse",
        "header_template_reuse",
        "header_template_save",
    ],
};

impl LegacyAnalysisPath {
    fn from_task(task: &str) -> Self {
        if HEADER_TRACES.tasks.contains(&task) {
            Self::Header
        } else {
            Self::Body
        }
    }

    fn from_trace(trace: &store::LegacyAnalysisTrace) -> Self {
        if trace
            .candidate
            .as_deref()
            .is_some_and(|kind| !HEADER_TRACES.candidates.contains(&kind))
            || trace.template.as_deref().is_some_and(|template| {
                !template.split_once('@').is_some_and(|(kind, version)| {
                    !version.is_empty() && HEADER_TRACES.templates.contains(&kind)
                })
            })
        {
            Self::Body
        } else {
            Self::from_task(&trace.task)
        }
    }
}

#[derive(Default)]
struct LegacyRunEvidence {
    documents: BTreeSet<String>,
    path: Option<LegacyAnalysisPath>,
    header_confirmed: bool,
}

/// 列出资料一生留下的最严路径。任务可能不在，仍可用候选的 run_id 关联审计。
pub(crate) fn legacy_dictionary_analysis(
    view: &Query<'_>,
) -> Result<BTreeMap<String, LegacyDictionaryAnalysis>, SqlError> {
    if !crate::infra::db::has_migration(view, "llm", 3)? {
        return Ok(BTreeMap::new());
    }
    let mut documents = BTreeMap::new();
    let mut runs = BTreeMap::<_, LegacyRunEvidence>::new();
    for trace in store::legacy_analysis_traces(view)? {
        let path = LegacyAnalysisPath::from_trace(&trace);
        if trace.classified {
            record_analysis(&mut documents, trace.document.clone(), path, true);
        }
        let run = runs.entry(trace.run).or_default();
        run.documents.insert(trace.document);
        run.path = run.path.max(Some(path));
        run.header_confirmed |= trace.candidate.is_none() && path == LegacyAnalysisPath::Header;
    }
    add_legacy_audit_paths(view, &mut documents, runs)?;
    Ok(documents)
}

fn add_legacy_audit_paths(
    view: &Query<'_>,
    documents: &mut BTreeMap<String, LegacyDictionaryAnalysis>,
    mut runs: BTreeMap<String, LegacyRunEvidence>,
) -> Result<(), SqlError> {
    crate::modules::audit::query::for_each_model_evidence(view, |_, target, detail| {
        record_legacy_audit_event(documents, &mut runs, target, detail);
    })?;
    finish_legacy_audit_paths(view, documents, runs)
}

fn record_legacy_audit_event(
    documents: &mut BTreeMap<String, LegacyDictionaryAnalysis>,
    runs: &mut BTreeMap<String, LegacyRunEvidence>,
    target: Option<&str>,
    detail: Option<&serde_json::Value>,
) {
    let field = |key: &str| detail?.get(key)?.as_str();
    let path = field("task")
        .map(LegacyAnalysisPath::from_task)
        .max(field("op").and_then(audit_operation_path));
    let targets = [field("document_id"), target]
        .into_iter()
        .flatten()
        .filter(|id| known_document_id(id));
    if let Some(run) = field("job_id") {
        let record = runs.entry(run.to_owned()).or_default();
        record.documents.extend(targets.map(str::to_owned));
        record.path = record.path.max(path);
        record.header_confirmed |= path == Some(LegacyAnalysisPath::Header);
    } else {
        for document in targets {
            record_analysis(
                documents,
                document.to_owned(),
                path.unwrap_or(LegacyAnalysisPath::Body),
                false,
            );
        }
    }
}

fn finish_legacy_audit_paths(
    view: &Query<'_>,
    documents: &mut BTreeMap<String, LegacyDictionaryAnalysis>,
    runs: BTreeMap<String, LegacyRunEvidence>,
) -> Result<(), SqlError> {
    for (id, mut record) in runs {
        if record.documents.is_empty()
            && let Some(saved) = meta_get(view, &input_key(&id))?
            && let Ok(input) = serde_json::from_str::<Input>(&saved)
        {
            // 任务和候选都没有时，用尚存的输入修订反查可能的资料。
            record
                .documents
                .extend(ingest::legacy_model_revision_documents(view, &input.epoch)?);
        }
        // 只剩候选时，还须有可关联的表头审计才能确认这次任务走表头。
        let path = if record.header_confirmed && record.path == Some(LegacyAnalysisPath::Header) {
            LegacyAnalysisPath::Header
        } else {
            LegacyAnalysisPath::Body
        };
        for document in record.documents {
            record_analysis(documents, document, path, false);
        }
    }
    Ok(())
}

fn known_document_id(id: &str) -> bool {
    id.strip_prefix("doc_").is_some_and(|suffix| {
        suffix.len() == 32 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

fn audit_operation_path(op: &str) -> Option<LegacyAnalysisPath> {
    if HEADER_TRACES.audit_operations.contains(&op) || HEADER_TRACES.tasks.contains(&op) {
        Some(LegacyAnalysisPath::Header)
    } else if matches!(op, "enqueue" | "run") {
        // 调度动作没有声明任务种类，沿用能关联的任务或候选；仍拿不准时按正文。
        None
    } else {
        Some(LegacyAnalysisPath::Body)
    }
}

fn record_analysis(
    documents: &mut BTreeMap<String, LegacyDictionaryAnalysis>,
    document: String,
    path: LegacyAnalysisPath,
    classified: bool,
) {
    let record = documents
        .entry(document)
        .or_insert(LegacyDictionaryAnalysis { path, classified });
    record.path = record.path.max(path);
    record.classified |= classified;
}

pub(crate) fn legacy_dictionary_body_candidates(
    view: &Query<'_>,
    document: &str,
    label: &str,
) -> Result<Vec<Option<String>>, SqlError> {
    store::legacy_dictionary_body_candidates(view, document, label)
}

/// 调用方已撤掉资料的最后一个活输入；按文档 ID 取消任务、退役候选。对象、其它资料、全局模板不动。
/// 调用方负责审计并在同一事务更新权威生命周期（历史或删除）。
#[allow(dead_code, reason = "10b 将在资料退役事务中调用")]
pub(crate) fn cancel_document(tx: &mut Tx<'_>, document: &str) -> Result<u64, SqlError> {
    let count = store::cancel_document_jobs(tx, document)?;
    store::retire_document_candidates(tx, document)?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::db::{AuditDetail, OpSpec};
    use crate::modules::audit::test_support::{
        reverse_model_evidence_test_times, tamper_model_evidence_client_type,
    };
    use crate::modules::audit::{EventFilter, EventSummary, PageSpec, page_events};
    use crate::runtime::test_support::Env;
    use clairmap_contracts::audit::{AuditAction, Via};
    use serde_json::{Value, json};

    fn old_model_events(view: &Query<'_>) -> Result<Vec<EventSummary>, SqlError> {
        let actions = ["llm_call".to_owned(), "llm_queue_change".to_owned()];
        let filter = EventFilter {
            actions: &actions,
            ..EventFilter::default()
        };
        let mut all: Vec<EventSummary> = Vec::new();
        loop {
            let events = page_events(
                view,
                &filter,
                &PageSpec {
                    newest_first: false,
                    after: all.last().map(|row| (row.time.as_str(), row.seq)),
                    limit: 256,
                    offset: 0,
                },
            )?;
            if events.is_empty() {
                return Ok(all);
            }
            all.extend(events);
        }
    }

    #[test]
    fn llm_006_legacy_audit_sequence_pages_match_time_pages() {
        let env = Env::new();
        let engine = env.engine();
        engine.run_command("init", Value::Null).unwrap();
        let projects = engine.run_command("project.list", json!({})).unwrap();
        let project_id = projects.data["current_id"].as_str().unwrap();
        let (runtime, _) = env.open().unwrap();
        let session =
            crate::modules::project::open_session_for_read(&runtime.project_env(), project_id)
                .unwrap();
        let doc = |number| format!("doc_{number:032x}");

        for number in 0..804 {
            let action = match number % 3 {
                0 => AuditAction::LlmCall,
                1 => AuditAction::LlmQueueChange,
                _ => AuditAction::Import,
            };
            let task = if number % 2 == 0 {
                "header_map"
            } else {
                "block_extract"
            };
            let mut detail = AuditDetail::new().label("task", task);
            if matches!(number, 0 | 781) {
                detail = detail.id("job_id", "shared-job");
            }
            session
                .db
                .write(
                    OpSpec::new(action, Via::Cli)
                        .target(doc(number))
                        .detail(detail),
                    |_| Ok::<_, SqlError>(()),
                )
                .unwrap();
        }
        reverse_model_evidence_test_times(&session.db, &doc(4));

        session
            .db
            .read(|view| {
                let old = old_model_events(view)?;
                assert_eq!(old.len(), 536);
                assert!(old.windows(2).any(|rows| rows[0].time == rows[1].time));
                assert!(old.windows(2).any(|rows| rows[0].seq > rows[1].seq));
                let mut new = Vec::new();
                crate::modules::audit::query::for_each_model_evidence(
                    view,
                    |seq, target, detail| {
                        new.push((seq as u64, target.map(str::to_owned), detail.cloned()));
                    },
                )?;
                let mut old_rows: Vec<_> = old
                    .iter()
                    .map(|row| (row.seq, row.target.clone(), row.detail.clone()))
                    .collect();
                old_rows.sort_by_key(|row| row.0);
                new.sort_by_key(|row| row.0);
                assert_eq!(old_rows, new);

                let mut expected = BTreeMap::new();
                let mut runs = BTreeMap::new();
                for event in old {
                    record_legacy_audit_event(
                        &mut expected,
                        &mut runs,
                        event.target.as_deref(),
                        event.detail.as_ref(),
                    );
                }
                finish_legacy_audit_paths(view, &mut expected, runs)?;
                let mut observed = BTreeMap::new();
                add_legacy_audit_paths(view, &mut observed, BTreeMap::new())?;
                assert!(observed[&doc(4)].path == LegacyAnalysisPath::Body);
                assert!(observed[&doc(0)].path == LegacyAnalysisPath::Body);
                assert!(observed[&doc(6)].path == LegacyAnalysisPath::Header);
                assert!(expected.keys().eq(observed.keys()));
                for (document, row) in expected {
                    let actual = &observed[&document];
                    assert!(
                        row.path == actual.path && row.classified == actual.classified,
                        "资料路径不一致：{document}"
                    );
                }
                Ok(())
            })
            .unwrap();

        tamper_model_evidence_client_type(&session.db, &doc(4));
        session
            .db
            .read(|view| {
                assert!(old_model_events(view).is_err());
                assert!(
                    crate::modules::audit::query::for_each_model_evidence(view, |_, _, _| {})
                        .is_err()
                );
                Ok(())
            })
            .unwrap();
    }
}
