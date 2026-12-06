//! 抽取状态的只读接口（ADR-0039 D99 第 1 点；由 s8-a1 实现）：`extract status`、`doc show` 的抽取一节、
//! `mention list`、`mention show`。
//!
//! 步骤 0 的骨架：一律返回空结果。

use clairmap_contracts::extract_cmd::{
    DocExtraction, ExtractStatus, FlagCounts, MentionDetail, MentionList, MentionListParams,
};

use crate::infra::db::{Query, SqlError};

/// 步骤 0 的骨架与“还没有抽取过任何文档”的规则集指纹：64 个 `0`（[`Ruleset::fingerprint`] 的空值）。
pub(crate) const EMPTY_RULESET_FP: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

/// `extract status`（只读）：`view` 是项目库，`global` 是全局库（导入的包与启停）。
///
/// 步骤 0 的骨架：全部计数为 0。TODO(s8-a1)。
#[allow(dead_code, reason = "切片 8 的接口冻结；s8-a1 实现并接入")]
pub(crate) fn status(_view: &Query<'_>, _global: &Query<'_>) -> Result<ExtractStatus, SqlError> {
    Ok(ExtractStatus {
        tasks: Vec::new(),
        failures: Vec::new(),
        mentions: Vec::new(),
        flags: FlagCounts::default(),
        tags: Vec::new(),
        documents_extracted: 0,
        documents_stale: 0,
        ruleset: EMPTY_RULESET_FP.to_string(),
        canon_v: clairmap_contracts::ontology::CANON_VERSION,
        ontology_revision: clairmap_contracts::ontology::ONTOLOGY_REVISION,
        db_canon_v: None,
        db_ontology_revision: None,
        yara_rules: 0,
    })
}

/// `doc show` 的抽取一节（只读）：文档从没排过抽取任务时为 `None`。
///
/// 步骤 0 的骨架：一律返回 `None`。TODO(s8-a1)。
#[allow(dead_code, reason = "切片 8 的接口冻结；s8-a1 实现并接入")]
pub(crate) fn document_extraction(
    _view: &Query<'_>,
    _document_id: &str,
) -> Result<Option<DocExtraction>, SqlError> {
    Ok(None)
}

/// `mention list` 的一页（只读）。
///
/// 步骤 0 的骨架：空页。TODO(s8-a1)。
#[allow(dead_code, reason = "切片 8 的接口冻结；s8-a1 实现并接入")]
pub(crate) fn mention_page(
    _view: &Query<'_>,
    _filter: &MentionListParams,
) -> Result<MentionList, SqlError> {
    Ok(MentionList {
        items: Vec::new(),
        next_cursor: None,
        masked: false,
    })
}

/// `mention show`（只读）：没有这个提及时为 `None`。
///
/// 步骤 0 的骨架：一律返回 `None`。TODO(s8-a1)。
#[allow(dead_code, reason = "切片 8 的接口冻结；s8-a1 实现并接入")]
pub(crate) fn mention_detail(
    _view: &Query<'_>,
    _id: &str,
) -> Result<Option<MentionDetail>, SqlError> {
    Ok(None)
}
