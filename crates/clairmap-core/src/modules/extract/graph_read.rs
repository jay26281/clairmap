//! 图谱所需的最小只读事实；不读原文，不走提及的显示与候选展开路径。

use clairmap_contracts::{common::Span, ontology::MentionPart};

use super::{FactCoverage, store};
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
pub(super) fn complete_rule_input(
    view: &Query<'_>,
    document: &str,
    generation: u32,
) -> Result<Option<(String, String)>, SqlError> {
    let input = graph_input(view, document, generation)?;
    Ok((input.latest_done
        && !input.truncated
        && !input
            .producers
            .get(&super::FactProducer::Rules)
            .is_some_and(|p| p.storage_dropped > 0))
    .then_some(input.rule)
    .flatten())
}

pub(crate) fn complete_graph_input(
    view: &Query<'_>,
    document: &str,
    generation: u32,
) -> Result<Option<(String, String)>, SqlError> {
    let input = graph_input(view, document, generation)?;
    Ok((input.latest_done
        && !input.truncated
        && input.producers.values().all(|p| p.storage_dropped == 0))
    .then_some(input.rule)
    .flatten())
}

/// 有没有提及事实（含退役事实）。只查是否存在，不读载荷或扫描全表。
pub(crate) fn has_mentions(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view.query_i64("SELECT EXISTS(SELECT 1 FROM ext_mention)", &[])? != 0)
}

/// 权威提交版本：固定分区独立保存，包括无提及或只改分数的提交，不从当前活行反推。
pub(crate) struct GraphInput {
    pub(crate) rule: Option<(String, String)>,
    pub(crate) truncated: bool,
    pub(crate) latest_done: bool,
    pub(crate) producers: std::collections::BTreeMap<super::FactProducer, super::ProducerRevision>,
}

impl GraphInput {
    pub(crate) fn coverage(&self) -> FactCoverage {
        if self.truncated {
            FactCoverage::Truncated
        } else if self.producers.values().any(|s| s.storage_dropped > 0) {
            FactCoverage::StorageDropped
        } else if !self.latest_done {
            FactCoverage::MissingRuleInput
        } else {
            FactCoverage::Complete
        }
    }
}

pub(crate) fn graph_input(
    view: &Query<'_>,
    doc: &str,
    generation: u32,
) -> Result<GraphInput, SqlError> {
    let producers = super::commit::revisions(view, doc)?
        .into_iter()
        .filter(|(_, revision)| revision.generation == generation)
        .collect::<std::collections::BTreeMap<_, _>>();
    let state = store::state_of(view, doc)?.filter(|s| s.parse_generation == generation);
    let latest = jobs::latest_task_of(view, JobKind::Extract, doc)?;
    let latest_done = state.as_ref().is_some_and(|s| {
        (producers
            .get(&super::FactProducer::Rules)
            .map_or(s.dropped == 0, |row| row.revision == s.extracted_hlc))
            && latest.is_some_and(|t| t.task_id == s.task_id && t.state == TaskState::Done)
    });
    let truncated = state.as_ref().is_some_and(|s| s.truncated);
    Ok(GraphInput {
        rule: state.map(|s| (s.task_id, s.ruleset_fp)),
        truncated,
        latest_done,
        producers,
    })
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
            "clairmap.rules" | "clairmap.rules.relaxed" => Source::Rule,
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

fn graph_mention_budget() -> SqlError {
    SqlError::invalid_input("图谱提及已达到读取限额")
}

pub(crate) fn graph_mention_budget_exceeded(error: &SqlError) -> bool {
    error == &graph_mention_budget()
}

pub(crate) fn graph_mentions(
    view: &Query<'_>,
    doc: &str,
    limit: u32,
) -> Result<Vec<GraphMention>, SqlError> {
    let Some(head) = crate::modules::parse::current_ir(view, doc)? else {
        return Ok(Vec::new());
    };
    let revisions = super::commit::revisions(view, doc)?;
    let rows = view.query_all(&format!("SELECT {MENTION} FROM ext_mention WHERE document_id=?1 AND deleted=0 ORDER BY mention_id LIMIT ?2"),
        &[doc.into(),limit.into()], |row| Ok((graph_mention_row(row)?,row.get_text(13)?)))?;
    // 达到调用方上限时不因去掉旧分区而误报完整。
    if rows.len() >= limit as usize {
        return Err(graph_mention_budget());
    }
    Ok(rows
        .into_iter()
        .filter(|(row, extractor)| {
            super::commit::mention_current(extractor, &row.attributes, &revisions, head.generation)
        })
        .map(|(row, _)| row)
        .collect())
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
