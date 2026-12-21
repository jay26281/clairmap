//! 模型任务的输入证明（D163）：生命周期戳与解析代次必须同时匹配。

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

pub(crate) fn legacy_dictionary_classification_exists(
    view: &Query<'_>,
    document: &str,
) -> Result<bool, SqlError> {
    store::legacy_dictionary_classification_exists(view, document)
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
