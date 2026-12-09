//! 图谱所需的最小只读事实；不读原文，不走提及的显示与候选展开路径。

use clairmap_contracts::{common::Span, ontology::MentionPart};

use super::store;
use crate::infra::{
    db::{Query, SqlError},
    jobs::{self, JobKind, TaskState},
};

pub(crate) struct EvidenceLocation {
    pub(crate) document_id: String,
    pub(crate) block_id: String,
    pub(crate) span: Span,
    pub(crate) parts: Vec<MentionPart>,
    pub(crate) created_hlc: i64,
    pub(crate) revision: u64,
    pub(crate) revision_by: String,
    pub(crate) retired: bool,
}

/// 按完整 ID 查不可变定位及当前载荷修订（含墓碑）。不在此证明解析块仍可用。
pub(crate) fn evidence_location(
    view: &Query<'_>,
    id: &str,
) -> Result<Option<EvidenceLocation>, SqlError> {
    view.query_opt(
        "SELECT document_id, block_id, span_start, span_end, parts, created_hlc, \
         coalesce(updated_hlc, created_hlc), coalesce(updated_by, created_by), deleted \
         FROM ext_mention WHERE mention_id = ?1",
        &[id.into()],
        |row| {
            let coordinate =
                |col| u32::try_from(row.get_i64(col)?).map_err(|_| SqlError::row_shape(col));
            let span = Span {
                start: coordinate(2)?,
                end: coordinate(3)?,
            };
            let parts: Vec<MentionPart> = row
                .get_opt_text(4)?
                .map(|text| serde_json::from_str(&text).map_err(|_| SqlError::row_shape(4)))
                .transpose()?
                .unwrap_or_default();
            if span.start >= span.end
                || parts.len() > 256
                || parts.iter().any(|p| p.span.start >= p.span.end)
            {
                return Err(SqlError::row_shape(4));
            }
            Ok(EvidenceLocation {
                document_id: row.get_text(0)?,
                block_id: row.get_text(1)?,
                span,
                parts,
                created_hlc: row.get_i64(5)?,
                revision: u64::try_from(row.get_i64(6)?).map_err(|_| SqlError::row_shape(6))?,
                revision_by: row.get_text(7)?,
                retired: row.get_i64(8)? != 0,
            })
        },
    )
}

/// 已成功且完整提交的规则输入。未完成的新任务或截断不能冒充完整输入。无效候选的拒绝不等于截断。
pub(crate) fn complete_graph_input(
    view: &Query<'_>,
    document: &str,
    generation: u32,
) -> Result<Option<(String, String)>, SqlError> {
    let Some(state) = store::state_of(view, document)?
        .filter(|s| s.parse_generation == generation && !s.truncated)
    else {
        return Ok(None);
    };
    let task = jobs::latest_task_of(view, JobKind::Extract, document)?;
    Ok(task
        .filter(|t| t.state == TaskState::Done && t.task_id == state.task_id)
        .map(|_| (state.task_id, state.ruleset_fp)))
}

/// 有没有提及事实（含退役事实）。只查是否存在，不读载荷或扫描全表。
pub(crate) fn has_mentions(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view.query_i64("SELECT EXISTS(SELECT 1 FROM ext_mention)", &[])? != 0)
}
