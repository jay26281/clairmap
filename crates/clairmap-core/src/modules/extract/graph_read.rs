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

/// 提交版本（包含模型分区墓碑的最后修订）；用于发布前的同事务比较。
pub(crate) struct GraphInput {
    pub(crate) parse_generation: u32,
    pub(crate) ruleset_fp: String,
    pub(crate) task_id: String,
    pub(crate) truncated: bool,
    pub(crate) latest_done: bool,
    pub(crate) partitions: std::collections::BTreeMap<String, i64>,
}

pub(crate) fn graph_input(view: &Query<'_>, doc: &str) -> Result<Option<GraphInput>, SqlError> {
    let Some(s) = store::state_of(view, doc)? else {
        return Ok(None);
    };
    let latest_done = jobs::latest_task_of(view, JobKind::Extract, doc)?
        .is_some_and(|t| t.task_id == s.task_id && t.state == TaskState::Done);
    let partition = "CASE json_extract(a.value, '$.value') WHEN 'note_extract' THEN 'note_extract' WHEN 'block_extract' THEN 'block_extract' END";
    let partitions = view.query_all(&format!("SELECT {partition}, max(coalesce(m.updated_hlc,m.created_hlc)) \
        FROM ext_mention m, json_each(m.attributes) a WHERE m.document_id=?1 AND m.extractor_id='clairmap.llm' \
        AND json_extract(a.value,'$.name')='source_partition' AND ({partition}) IS NOT NULL GROUP BY 1"),
        &[doc.into()], |r| Ok((r.get_text(0)?, r.get_i64(1)?)))?.into_iter().collect();
    Ok(Some(GraphInput {
        parse_generation: s.parse_generation,
        ruleset_fp: s.ruleset_fp,
        task_id: s.task_id,
        truncated: s.truncated,
        latest_done,
        partitions,
    }))
}

pub(crate) fn graph_truncated_documents(
    view: &Query<'_>,
    after: &str,
    limit: u32,
) -> Result<Vec<String>, SqlError> {
    view.query_all("SELECT document_id FROM ext_doc_state WHERE truncated=1 AND document_id>?1 ORDER BY document_id LIMIT ?2",
        &[after.into(),limit.into()], |r| r.get_text(0))
}

use crate::infra::db::{Row, parse_enum};
use clairmap_contracts::ontology::{AttributePair, EntityType, Source};

/// 不实现 Debug：只在加密库写入路径或内存里使用。
pub(crate) struct GraphMention {
    pub(crate) id: String,
    pub(crate) document_id: String,
    pub(crate) block_id: String,
    pub(crate) span: Span,
    pub(crate) parts: Vec<MentionPart>,
    pub(crate) entity_type: EntityType,
    pub(crate) raw: String,
    pub(crate) normalized: Option<String>,
    pub(crate) canon_v: Option<u32>,
    pub(crate) attributes: Vec<AttributePair>,
    pub(crate) parent_id: Option<String>,
    pub(crate) confidence: f32,
    pub(crate) source: Source,
    pub(crate) created_hlc: i64,
    pub(crate) revision: i64,
    pub(crate) revision_by: String,
    pub(crate) retired: bool,
    pub(crate) example: bool,
    pub(crate) partial: bool,
    pub(crate) unbound: bool,
}

const MENTION: &str = "mention_id,document_id,block_id,span_start,span_end,parts,entity_type,raw,normalized,canon_v,\
    attributes,parent_id,confidence,extractor_id,created_hlc,coalesce(updated_hlc,created_hlc),\
    coalesce(updated_by,created_by),deleted,example,partial,unbound";
fn graph_mention_row(r: &Row<'_>) -> Result<GraphMention, SqlError> {
    let u32_at = |i| u32::try_from(r.get_i64(i)?).map_err(|_| SqlError::row_shape(i));
    let span = Span {
        start: u32_at(3)?,
        end: u32_at(4)?,
    };
    let parts = r
        .get_opt_text(5)?
        .map(|t| serde_json::from_str(&t).map_err(|_| SqlError::row_shape(5)))
        .transpose()?
        .unwrap_or_default();
    let confidence = r.get_f64(12)?;
    if span.start >= span.end || !(0.0..=1.0).contains(&confidence) {
        return Err(SqlError::row_shape(0));
    }
    Ok(GraphMention {
        id: r.get_text(0)?,
        document_id: r.get_text(1)?,
        block_id: r.get_text(2)?,
        span,
        parts,
        entity_type: parse_enum(&r.get_text(6)?).ok_or_else(|| SqlError::row_shape(6))?,
        raw: r.get_text(7)?,
        normalized: r.get_opt_text(8)?,
        canon_v: r
            .get_opt_i64(9)?
            .map(|n| u32::try_from(n).map_err(|_| SqlError::row_shape(9)))
            .transpose()?,
        attributes: serde_json::from_str(&r.get_text(10)?).map_err(|_| SqlError::row_shape(10))?,
        parent_id: r.get_opt_text(11)?,
        confidence: confidence as f32,
        source: match r.get_text(13)?.as_str() {
            "clairmap.rules" => Source::Rule,
            "clairmap.llm" => Source::Model,
            _ => Source::Plugin,
        },
        created_hlc: r.get_i64(14)?,
        revision: r.get_i64(15)?,
        revision_by: r.get_text(16)?,
        retired: r.get_i64(17)? != 0,
        example: r.get_i64(18)? != 0,
        partial: r.get_i64(19)? != 0,
        unbound: r.get_i64(20)? != 0,
    })
}

pub(crate) fn graph_mentions(
    view: &Query<'_>,
    doc: &str,
    limit: u32,
) -> Result<Vec<GraphMention>, SqlError> {
    view.query_all(&format!("SELECT {MENTION} FROM ext_mention WHERE document_id=?1 AND deleted=0 ORDER BY mention_id LIMIT ?2"),
        &[doc.into(),limit.into()],graph_mention_row)
}

pub(crate) fn graph_mention(view: &Query<'_>, id: &str) -> Result<Option<GraphMention>, SqlError> {
    view.query_opt(
        &format!("SELECT {MENTION} FROM ext_mention WHERE mention_id=?1"),
        &[id.into()],
        graph_mention_row,
    )
}

/// 图谱的新鲜度栅栏只取装配输入的登记元数据，不取规则和词典原文。
/// 摘要覆盖已登记内容；修订还区分被替换、停用再启用以及恢复旧快照的情形。
pub(crate) fn graph_rule_inputs(
    view: &Query<'_>,
    project: bool,
) -> Result<Vec<(String, String, i64, String)>, SqlError> {
    let dictionaries = if project {
        "SELECT dict_id,digest,coalesce(updated_hlc,created_hlc),coalesce(updated_by,created_by) \
         FROM ext_project_dict WHERE deleted=0 AND enabled=1 ORDER BY dict_id"
    } else {
        "SELECT dict_id,digest,coalesce(updated_hlc,created_hlc),coalesce(updated_by,created_by) \
         FROM ext_dictionary WHERE deleted=0 AND enabled=1 ORDER BY dict_id"
    };
    let row = |r: &Row<'_>| {
        Ok((
            r.get_text(0)?,
            r.get_text(1)?,
            r.get_i64(2)?,
            r.get_text(3)?,
        ))
    };
    let mut inputs = view.query_all(dictionaries, &[], row)?;
    if !project {
        inputs.extend(view.query_all(
            "SELECT 'pack:'||pack_id,digest,coalesce(updated_hlc,created_hlc),coalesce(updated_by,created_by) \
             FROM ext_rule_pack WHERE deleted=0 AND enabled=1 ORDER BY pack_id", &[], row)?);
        inputs.extend(view.query_all(
            "SELECT 'off:'||rule_ref,'',coalesce(updated_hlc,created_hlc),coalesce(updated_by,created_by) \
             FROM ext_rule_override WHERE deleted=0 AND enabled=0 ORDER BY rule_ref", &[], row)?);
    }
    Ok(inputs)
}
