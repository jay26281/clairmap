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

/// 原文反查只取覆盖当前块及区间的候选，包括复合提及的附加区间。
pub(crate) fn evidence_at_block(
    view: &Query<'_>,
    document: &str,
    block: &str,
    range: Option<Span>,
    after: Option<&str>,
    limit: u32,
) -> Result<Vec<String>, SqlError> {
    let anchor = after
        .map(|id| {
            view.query_row(
                "SELECT block_id, span_start FROM ext_mention \
                 WHERE mention_id=?1 AND document_id=?2 AND deleted=0",
                &[id.into(), document.into()],
                |row| Ok((row.get_text(0)?, row.get_i64(1)?)),
            )
        })
        .transpose()?;
    let (after_block, after_start) = anchor
        .as_ref()
        .map_or(("", -1), |(id, start)| (id.as_str(), *start));
    let (start, end) = range.map_or((0, i64::MAX), |span| {
        (i64::from(span.start), i64::from(span.end))
    });
    view.query_all(
        "SELECT mention_id, block_id, span_start FROM ext_mention INDEXED BY ext_mention_block \
           WHERE block_id=?2 AND document_id=?1 AND deleted=0 AND span_start<?4 AND ?3<span_end \
             AND (block_id,span_start,mention_id)>(?5,?6,?7) \
         UNION ALL \
         SELECT mention_id, block_id, span_start FROM ext_mention INDEXED BY ext_mention_doc \
           WHERE document_id=?1 AND deleted=0 AND parts IS NOT NULL \
             AND (block_id,span_start,mention_id)>(?5,?6,?7) \
             AND NOT (block_id=?2 AND span_start<?4 AND ?3<span_end) \
             AND EXISTS (SELECT 1 FROM json_each(ext_mention.parts) AS part \
                         WHERE json_extract(part.value,'$.block_id')=?2 \
                           AND json_extract(part.value,'$.span.start')<?4 \
                           AND ?3<json_extract(part.value,'$.span.end')) \
         ORDER BY block_id, span_start, mention_id LIMIT ?8",
        &[
            document.into(),
            block.into(),
            start.into(),
            end.into(),
            after_block.into(),
            after_start.into(),
            after.unwrap_or("").into(),
            limit.into(),
        ],
        |row| row.get_text(0),
    )
}

/// 已成功且完整提交的规则输入。未完成的新任务或截断不能冒充完整输入。无效候选的拒绝不等于截断。
pub(crate) fn complete_rule_input(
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

/// 与逐份图谱证据读取使用同一份任务和提交事实，只查看抽取段。
pub(crate) fn rule_extractions_waiting(view: &Query<'_>) -> Result<bool, SqlError> {
    jobs::rule_extractions_waiting(
        view,
        "SELECT document_id,task_id FROM ext_doc_state WHERE task_id<>''",
    )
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
impl GraphMention {
    pub(crate) fn record_role(&self) -> Option<(&str, &str)> {
        let admitted_model = self.source == Source::Model
            && self
                .attributes
                .iter()
                .any(|attr| attr.name == "source_partition" && attr.value == "header_map");
        (self.source == Source::Rule || admitted_model).then_some(())?;
        clairmap_rules::engine::support::record_role(&self.attributes)
    }

    /// 能作邻近关系端点的规则提及：不在结构记录里、不是示例、不是部分值。
    pub(crate) fn near_endpoint(&self) -> bool {
        self.source == Source::Rule
            && !self.example
            && !self.partial
            && !self.retired
            && self.record_role().is_none()
            // 补录的裸口令不参与原有邻近关系的唯一性判定。
            && !clairmap_rules::engine::support::is_bare_password_assignment(&self.attributes)
    }
}

/// 一块文字（段落、配置片段、单元格）里写出的唯一主机名，同一块里还有账号或地址时作邻近关系的落点
/// （“主机 ebankdb51；地址 …；账号 root”“sysname BJ-RTR01 … local-user admin”）。
/// 同一块写了两个以上主机名的不选。返回这些主机提及的 ID。
pub(crate) fn near_hosts<'a>(
    mentions: impl IntoIterator<Item = &'a GraphMention>,
) -> std::collections::BTreeSet<&'a str> {
    #[derive(Default)]
    struct Block<'a> {
        hosts: Vec<&'a GraphMention>,
        partners: bool,
    }
    let mut blocks = std::collections::BTreeMap::<(&str, &str), Block<'a>>::new();
    for m in mentions.into_iter().filter(|m| m.near_endpoint()) {
        let block = blocks
            .entry((m.document_id.as_str(), m.block_id.as_str()))
            .or_default();
        match m.entity_type {
            EntityType::Host => block.hosts.push(m),
            EntityType::Account | EntityType::Ip => block.partners = true,
            _ => {}
        }
    }
    // 同一个主机名写了几遍按一个看，取最靠前的一处；写了两个不同的主机名就不选。
    let value = |m: &GraphMention| m.normalized.as_deref().unwrap_or(&m.raw).to_owned();
    blocks
        .into_values()
        .filter(|block| block.partners)
        .filter_map(|block| {
            let first = *block
                .hosts
                .iter()
                .min_by_key(|h| (h.span.start, h.id.as_str()))?;
            block
                .hosts
                .iter()
                .all(|h| value(h) == value(first))
                .then_some(first.id.as_str())
        })
        .collect()
}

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
    let Some(head) = crate::modules::parse::extraction_ir(view, doc)? else {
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

/// 同一份资料里与 `fact` 同类型、同样文字的提及。
pub(crate) struct SameText {
    /// 现在有效的，按编号升序。
    pub(crate) current: Vec<GraphMention>,
    /// 已经退役的共有几处。
    pub(crate) former: usize,
}

pub(crate) fn same_text_mentions(
    view: &Query<'_>,
    fact: &GraphMention,
) -> Result<SameText, SqlError> {
    let doc = fact.document_id.as_str();
    let mut out = SameText {
        current: Vec::new(),
        former: 0,
    };
    let Some(head) = crate::modules::parse::extraction_ir(view, doc)? else {
        return Ok(out);
    };
    let revisions = super::commit::revisions(view, doc)?;
    let kind =
        crate::infra::db::enum_text(&fact.entity_type).ok_or_else(|| SqlError::row_shape(6))?;
    let rows = view.query_all(
        &format!("SELECT {MENTION} FROM ext_mention WHERE document_id=?1 AND entity_type=?2 AND raw=?3 ORDER BY mention_id"),
        &[doc.into(), kind.as_str().into(), fact.raw.as_str().into()],
        |row| Ok((graph_mention_row(row)?, row.get_text(13)?)),
    )?;
    let mut former = std::collections::BTreeSet::new();
    for (row, extractor) in rows {
        if !row.retired
            && super::commit::mention_current(
                &extractor,
                &row.attributes,
                &revisions,
                head.generation,
            )
        {
            out.current.push(row);
        } else {
            former.insert((row.block_id, row.span.start, row.span.end));
        }
    }
    // 同一处有几个来源时，有的还在、有的退役，不另算一处旧的。
    for row in &out.current {
        former.remove(&(row.block_id.clone(), row.span.start, row.span.end));
    }
    out.former = former.len();
    Ok(out)
}

pub(crate) fn graph_mention(view: &Query<'_>, id: &str) -> Result<Option<GraphMention>, SqlError> {
    view.query_opt(
        &format!("SELECT {MENTION} FROM ext_mention WHERE mention_id=?1"),
        &[id.into()],
        graph_mention_row,
    )
}

/// 只批取调用方给出的账号提及。解析代和载荷修订仍由支持的拥有方核对。
pub(crate) struct RiskAccountMention {
    pub(crate) id: String,
    pub(crate) document: String,
    pub(crate) normalized: Option<String>,
    pub(crate) attributes: Vec<AttributePair>,
    pub(crate) confidence: f32,
    pub(crate) created_hlc: i64,
    pub(crate) revision: i64,
    pub(crate) revision_by: String,
    pub(crate) example: bool,
}

pub(crate) fn risk_account_mentions(
    view: &Query<'_>,
    ids: &std::collections::BTreeSet<&str>,
) -> Result<Vec<RiskAccountMention>, SqlError> {
    let ids = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        "SELECT m.mention_id,m.document_id,m.normalized,m.attributes,m.confidence,m.created_hlc,
                coalesce(m.updated_hlc,m.created_hlc),coalesce(m.updated_by,m.created_by),m.example
         FROM json_each(?1) j CROSS JOIN ext_mention m ON m.mention_id=j.value
         WHERE m.entity_type='account' AND m.deleted=0 AND m.partial=0",
        &[ids.as_str().into()],
        |row| {
            let confidence = row.get_f64(4)?;
            if !(0.0..=1.0).contains(&confidence) {
                return Err(SqlError::row_shape(4));
            }
            Ok(RiskAccountMention {
                id: row.get_text(0)?,
                document: row.get_text(1)?,
                normalized: row.get_opt_text(2)?,
                attributes: serde_json::from_str(&row.get_text(3)?)
                    .map_err(|_| SqlError::row_shape(3))?,
                confidence: confidence as f32,
                created_hlc: row.get_i64(5)?,
                revision: row.get_i64(6)?,
                revision_by: row.get_text(7)?,
                example: row.get_i64(8)? != 0,
            })
        },
    )
}

#[cfg(test)]
pub(crate) fn set_risk_mention_fixture(
    tx: &mut crate::infra::db::Tx<'_>,
    document: &str,
    retired: bool,
    example: bool,
    partial: bool,
) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE ext_mention SET deleted=?2,example=?3,partial=?4
         WHERE document_id=?1 AND entity_type='account'",
        &[
            document.into(),
            retired.into(),
            example.into(),
            partial.into(),
        ],
    )?;
    Ok(())
}

/// 核对抽取、图谱的规则指纹时使用登记元数据。
/// 摘要覆盖已登记内容；修订还区分被替换、停用再启用以及恢复旧快照的情形。
pub(super) fn rule_inputs(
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

/// 判断两条证据是不是同一处时要看的提及事实，含已退役的。
/// 不实现 Debug：带原值，只在写风险结果时的内存里用。
pub(crate) struct EvidenceMention {
    pub(crate) document_id: String,
    pub(crate) block_id: String,
    pub(crate) span: Span,
    pub(crate) entity_type: EntityType,
    pub(crate) raw: String,
    pub(crate) normalized: Option<String>,
    pub(crate) revision: i64,
    /// 重新抽取后不再有这一处的时刻。
    pub(crate) retired_at: Option<i64>,
    /// 资料已换代，这一处还在等同一抽取方重跑。
    pub(crate) superseded: bool,
    pub(crate) model: bool,
    /// 用户撤销了它所在的表头列，不是重新抽取没的。
    pub(crate) revoked: bool,
}

/// 这份资料现在有没有在用的提及。
pub(crate) fn document_has_mentions(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM ext_mention WHERE document_id=?1 AND deleted=0)",
        &[document.into()],
    )? != 0)
}

/// 这些块里在用的提及编号。
pub(crate) fn block_mentions(
    view: &Query<'_>,
    blocks: &std::collections::BTreeSet<&str>,
) -> Result<Vec<String>, SqlError> {
    if blocks.is_empty() {
        return Ok(Vec::new());
    }
    let blocks = serde_json::to_string(blocks).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        "SELECT m.mention_id FROM json_each(?1) j CROSS JOIN ext_mention m ON m.block_id=j.value
         WHERE m.deleted=0",
        &[blocks.as_str().into()],
        |row| row.get_text(0),
    )
}

pub(crate) fn evidence_mentions(
    view: &Query<'_>,
    ids: &std::collections::BTreeSet<&str>,
) -> Result<std::collections::BTreeMap<String, EvidenceMention>, SqlError> {
    if ids.is_empty() {
        return Ok(Default::default());
    }
    let ids = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    let rows = view.query_all(
        &format!(
            "SELECT {MENTION} FROM json_each(?1) j CROSS JOIN ext_mention ON mention_id=j.value"
        ),
        &[ids.as_str().into()],
        |row| Ok((graph_mention_row(row)?, row.get_text(13)?)),
    )?;
    let mut heads = std::collections::BTreeMap::new();
    let mut output = std::collections::BTreeMap::new();
    let mut revocations = std::collections::BTreeMap::new();
    for (row, extractor) in rows {
        let model = row.source == Source::Model;
        let revoked = if model && row.retired {
            if let Some(column) = row.attributes.iter().find(|a| a.name == "model_column") {
                if !revocations.contains_key(&row.document_id) {
                    let columns = crate::modules::llm::template_mapping::column_revocations(
                        view,
                        &row.document_id,
                    )?;
                    revocations.insert(row.document_id.clone(), columns);
                }
                // 撤销与打墓碑在同一事务；同一列后来再撤销一次，时刻只会更晚。
                revocations[&row.document_id]
                    .get(&column.value)
                    .is_some_and(|at| row.revision <= *at)
            } else {
                false
            }
        } else {
            false
        };
        let superseded = if model && !row.retired {
            if !heads.contains_key(&row.document_id) {
                let generation = crate::modules::parse::extraction_ir(view, &row.document_id)?
                    .map(|head| head.generation);
                let revisions = super::commit::revisions(view, &row.document_id)?;
                heads.insert(row.document_id.clone(), (generation, revisions));
            }
            let (generation, revisions) = &heads[&row.document_id];
            generation.is_none_or(|generation| {
                !super::commit::mention_current(&extractor, &row.attributes, revisions, generation)
            })
        } else {
            false
        };
        output.insert(
            row.id,
            EvidenceMention {
                document_id: row.document_id,
                block_id: row.block_id,
                span: row.span,
                entity_type: row.entity_type,
                raw: row.raw,
                normalized: row.normalized,
                revision: row.revision,
                retired_at: row.retired.then_some(row.revision),
                superseded,
                model,
                revoked,
            },
        );
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ingest::test_support::{TestProject, write_tx};

    #[test]
    fn prv_003_block_candidates_include_parts_without_duplicates_or_other_documents() {
        let p = TestProject::new();
        let block = "blk_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let other = "blk_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let mention = |number| format!("men_{number:032x}");
        let parts = serde_json::to_string(&[MentionPart {
            block_id: block.into(),
            span: Span { start: 0, end: 5 },
        }])
        .unwrap();
        write_tx(&p.session, |tx| -> Result<(), SqlError> {
            for (id, document, primary, start, parts, deleted) in [
                (1, "doc-a", block, 0, Some(parts.as_str()), false),
                (2, "doc-a", other, 0, Some(parts.as_str()), false),
                (3, "doc-a", block, 5, None, false),
                (4, "doc-b", other, 0, Some(parts.as_str()), false),
                (5, "doc-a", other, 0, Some(parts.as_str()), true),
            ] {
                let id = mention(id);
                tx.execute(
                    "INSERT INTO ext_mention(mention_id,document_id,block_id,span_start,span_end,parts, \
                     entity_type,raw,extractor_id,extractor_version,confidence,created_by,created_hlc,deleted) \
                     VALUES(?1,?2,?3,?4,?4+5,?5,'ip','fixture','fixture','1',0.5,'fixture',0,?6)",
                    &[id.as_str().into(), document.into(), primary.into(), i64::from(start).into(), parts.into(), deleted.into()],
                )?;
            }
            let view = tx.query_view();
            let span = Some(Span { start: 0, end: 5 });
            assert_eq!(
                evidence_at_block(&view, "doc-a", block, span, None, 8)?,
                [mention(1), mention(2)]
            );
            assert_eq!(
                evidence_at_block(&view, "doc-a", block, span, Some(&mention(1)), 8)?,
                [mention(2)]
            );
            Ok(())
        });
    }
}
