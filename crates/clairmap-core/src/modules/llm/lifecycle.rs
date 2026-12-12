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

/// 调用方已撤掉资料的最后一个活输入；按文档 ID 取消任务、退役候选。对象、其它资料、全局模板不动。
/// 调用方负责审计并在同一事务更新权威生命周期（历史或删除）。
#[allow(dead_code, reason = "10b 将在资料退役事务中调用")]
pub(crate) fn cancel_document(tx: &mut Tx<'_>, document: &str) -> Result<u64, SqlError> {
    let count = store::cancel_document_jobs(tx, document)?;
    store::retire_document_candidates(tx, document)?;
    Ok(count)
}
