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

/// 列出模型模块有痕迹的资料，并用项目审计补齐缺失的主记录。只匹配持久标识。
pub(crate) fn legacy_dictionary_analysis(
    view: &Query<'_>,
) -> Result<BTreeMap<String, LegacyDictionaryAnalysis>, SqlError> {
    if !crate::infra::db::has_migration(view, "llm", 3)? {
        return Ok(BTreeMap::new());
    }
    let mut documents: BTreeMap<_, _> = store::legacy_dictionary_analysis(view)?
        .into_iter()
        .map(|(document, body, classified)| {
            let path = if body {
                LegacyAnalysisPath::Body
            } else {
                LegacyAnalysisPath::Header
            };
            (document, LegacyDictionaryAnalysis { path, classified })
        })
        .collect();
    add_legacy_audit_paths(view, &mut documents)?;
    Ok(documents)
}

#[derive(Default)]
struct AuditModelJob {
    documents: BTreeSet<String>,
    path: Option<LegacyAnalysisPath>,
}

fn add_legacy_audit_paths(
    view: &Query<'_>,
    documents: &mut BTreeMap<String, LegacyDictionaryAnalysis>,
) -> Result<(), SqlError> {
    use crate::modules::audit::{EventFilter, PageSpec, page_events};

    let actions = ["llm_call".to_owned(), "llm_queue_change".to_owned()];
    let filter = EventFilter {
        actions: &actions,
        ..EventFilter::default()
    };
    let mut jobs = BTreeMap::<String, AuditModelJob>::new();
    let mut cursor: Option<(String, u64)> = None;
    loop {
        let events = page_events(
            view,
            &filter,
            &PageSpec {
                newest_first: false,
                after: cursor.as_ref().map(|(time, seq)| (time.as_str(), *seq)),
                limit: 256,
                offset: 0,
            },
        )?;
        let Some(last) = events.last() else { break };
        cursor = Some((last.time.clone(), last.seq));
        for event in events {
            let field = |key: &str| event.detail.as_ref()?.get(key)?.as_str();
            let op = field("op");
            let path = audit_analysis_path(field("task")).max(audit_analysis_path(op));
            let document = field("document_id")
                .filter(|id| known_document_id(id))
                .or_else(|| event.target.as_deref().filter(|id| known_document_id(id)));
            let document_run = document.is_some() && matches!(op, Some("enqueue" | "run"));
            if path.is_none() && event.action != "llm_call" && !document_run {
                continue;
            }
            if let Some(job) = field("job_id") {
                let record = jobs.entry(job.to_owned()).or_default();
                if let Some(document) = document {
                    record.documents.insert(document.to_owned());
                }
                record.path = record.path.max(path);
            } else if let Some(document) = document {
                record_analysis(
                    documents,
                    document.to_owned(),
                    path.unwrap_or(LegacyAnalysisPath::Body),
                );
            }
        }
    }
    for (id, mut record) in jobs {
        if let Some(job) = store::job(view, &id)? {
            record.documents.insert(job.document_id);
            record.path = record
                .path
                .max(audit_analysis_path(Some(job.task.as_str())));
        } else if record.documents.is_empty()
            && let Some(saved) = meta_get(view, &input_key(&id))?
            && let Ok(input) = serde_json::from_str::<Input>(&saved)
        {
            // 旧审计常只有任务 ID。任务行遗失时，结合尚存的输入修订反查资料。
            record
                .documents
                .extend(ingest::legacy_model_revision_documents(view, &input.epoch)?);
        }
        for document in record.documents {
            record_analysis(
                documents,
                document,
                record.path.unwrap_or(LegacyAnalysisPath::Body),
            );
        }
    }
    Ok(())
}

fn known_document_id(id: &str) -> bool {
    id.strip_prefix("doc_").is_some_and(|suffix| {
        suffix.len() == 32 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

fn audit_analysis_path(value: Option<&str>) -> Option<LegacyAnalysisPath> {
    match value? {
        "header_map"
        | "header_template"
        | "header_cache_reuse"
        | "header_template_reuse"
        | "header_template_save" => Some(LegacyAnalysisPath::Header),
        "block_extract" | "note_extract" | "classify" | "relaxed_judgement" | "hit_judge" => {
            Some(LegacyAnalysisPath::Body)
        }
        _ => None,
    }
}

fn record_analysis(
    documents: &mut BTreeMap<String, LegacyDictionaryAnalysis>,
    document: String,
    path: LegacyAnalysisPath,
) {
    documents
        .entry(document)
        .and_modify(|entry| entry.path = entry.path.max(path))
        .or_insert(LegacyDictionaryAnalysis {
            path,
            classified: false,
        });
}

/// 收词相关的历史候选可补充资料枚举。
pub(crate) fn legacy_dictionary_candidate_documents_after(
    view: &Query<'_>,
    after: &str,
    limit: u32,
) -> Result<Vec<String>, SqlError> {
    store::legacy_dictionary_candidate_documents_after(view, after, limit)
}

pub(crate) fn legacy_dictionary_body_candidates(
    view: &Query<'_>,
    document: &str,
    label: &str,
) -> Result<Vec<Option<String>>, SqlError> {
    store::legacy_dictionary_body_candidates(view, document, label)
}

/// 历史分类也算。旧版发布正文时使用的是当时的分类。
pub(crate) fn legacy_inventory_classification(
    view: &Query<'_>,
    document: &str,
) -> Result<bool, SqlError> {
    store::legacy_inventory_classification(view, document)
}

/// 调用方已撤掉资料的最后一个活输入；按文档 ID 取消任务、退役候选。对象、其它资料、全局模板不动。
/// 调用方负责审计并在同一事务更新权威生命周期（历史或删除）。
#[allow(dead_code, reason = "10b 将在资料退役事务中调用")]
pub(crate) fn cancel_document(tx: &mut Tx<'_>, document: &str) -> Result<u64, SqlError> {
    let count = store::cancel_document_jobs(tx, document)?;
    store::retire_document_candidates(tx, document)?;
    Ok(count)
}
