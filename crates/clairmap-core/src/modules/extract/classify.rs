//! YARA 分类任务的入队与消费（ADR-0039 D92 第 4 点；由 s8-b4 实现）。
//!
//! 抽取任务提交时，若当前启用了 YARA 规则、且该文档上次分类所用的 YARA 规则集摘要与现在不同，就排一个 `classify` 任务；
//! 消费者在 `extract run` 里经 `infra::sandbox` 与解析同一套启动、等级判定与时限，输入超过 `extract.yara_max_mb` 的文档不扫描。
//!
//! 步骤 0 的骨架：两个桩什么也不做（参数表由 s8-a1 / s8-b4 按需要调整）。

use clairmap_contracts::extract_cmd::ClassifySummary;

use crate::infra::db::{SqlError, Tx};
use crate::modules::project::ProjectSession;

/// 抽取提交之后（同一个写事务里）判断要不要为这份文档排分类任务。
///
/// 步骤 0 的桩：什么都不做。TODO(s8-b4)。
#[allow(dead_code, reason = "切片 8 的接口冻结；s8-b4 实现并接入")]
pub(crate) fn after_extract(
    _tx: &mut Tx<'_>,
    _document_id: &str,
    _yara_digest: Option<&str>,
) -> Result<(), SqlError> {
    Ok(())
}

/// 抽取运行结束之前消费本项目的分类任务；本次没有排过分类任务时返回 `None`。
///
/// 步骤 0 的桩：什么都不做。TODO(s8-b4)。
#[allow(dead_code, reason = "切片 8 的接口冻结；s8-b4 实现并接入")]
pub(crate) fn drain(_session: &ProjectSession) -> Option<ClassifySummary> {
    None
}
