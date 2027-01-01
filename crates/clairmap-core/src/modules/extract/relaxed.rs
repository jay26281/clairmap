//! D122：放宽层候选独立保管；判断不接受模型提供的原值、坐标或 ID。

use std::sync::Arc;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

use clairmap_contracts::{
    extract_cmd::{RelaxedItem, RelaxedList, RelaxedView},
    ontology::{AttributePair, EntityType},
    rulepack::RelaxLevel,
};
use clairmap_rules::{
    engine::{
        CONTEXTUAL_PASSWORD_RULE, CandidateMention, RelaxedCandidate, RequiredWords,
        UNQUOTED_PASSWORD_RULE, confidence,
    },
    ids::mention_id_with,
};
use serde::{Deserialize, Serialize};

use super::{
    ExtractCommit, FactProducer, commit, judgement,
    store::{
        self,
        relaxed::{self, RowData, Scan},
    },
};
use crate::{
    infra::db::{Query, SqlError, Tx, enum_text, parse_enum},
    modules::parse,
};

pub(crate) const RELAXED_LIMIT: u32 = 1000;
const EXTRACTOR: &str = "clairmap.rules.relaxed";
const VERSION: &str = "1";
const PARTITION: &str = "relaxed";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RelaxGrouping {
    Grouped,
    SecretsIndividual,
    Individual,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RelaxVerdict {
    True,
    False,
    Uncertain,
}

impl RelaxVerdict {
    fn name(self) -> &'static str {
        match self {
            Self::True => "true",
            Self::False => "false",
            Self::Uncertain => "uncertain",
        }
    }
}

/// 运行标记不是模型输入。完成时精确核对，不能把旧判断套到后来恰有相同区间的候选上。
pub(crate) struct RelaxSnapshot {
    pub(crate) generation: u32,
    fp: String,
    task: String,
}

impl RelaxSnapshot {
    fn scan<'a>(&'a self, doc: &'a str) -> Scan<'a> {
        Scan {
            doc,
            generation: self.generation,
            fp: &self.fp,
            task: &self.task,
        }
    }
}

pub(crate) struct RelaxSample {
    pub(crate) id: String,
    pub(crate) block: String,
    pub(crate) kind: EntityType,
    pub(crate) rule: String,
    /// 候选的原值（ADR-0049，D166）。
    pub(crate) raw: String,
    /// 原值在块文本里的 UTF-8 字节区间。
    pub(crate) span: (u32, u32),
}

/// 只存不在坐标列里的规则结果。放宽引擎不支持复合/嵌套；不接受这类载荷以免绕过其约束。
#[derive(Serialize, Deserialize)]
struct Payload {
    raw: String,
    normalized: Option<String>,
    canon_v: Option<u32>,
    rule: String,
    pack_version: String,
    confidence: f32,
    attributes: Vec<AttributePair>,
    example: bool,
    partial: bool,
    unbound: bool,
}

impl Payload {
    fn decode(row: &RowData) -> Result<Self, SqlError> {
        serde_json::from_str(&row.payload).map_err(|_| SqlError::row_shape(6))
    }
}

fn snapshot(view: &Query<'_>, doc: &str) -> Result<Option<RelaxSnapshot>, SqlError> {
    let Some(head) = parse::extraction_ir(view, doc)? else {
        return Ok(None);
    };
    let Some((task, fp)) = super::graph_read::complete_rule_input(view, doc, head.generation)?
    else {
        return Ok(None);
    };
    Ok(Some(RelaxSnapshot {
        generation: head.generation,
        fp,
        task,
    }))
}

/// 放宽引擎的输出还要符合提及层的大小与坐标约束；在扫描侧先验证，避免坏候选拖累 L0。
pub(super) fn admissible(candidate: &RelaxedCandidate) -> bool {
    let m = &candidate.mention;
    candidate.level != RelaxLevel::L0
        && m.parts.is_empty()
        && m.parent.is_none()
        && !m.raw.is_empty()
        && m.raw.len() <= store::MENTION_RAW_MAX_BYTES
        && u32::try_from(m.raw.len()).ok() == m.span.end.checked_sub(m.span.start)
}

/// 跟随抽取事务更新候选组，只重放与当前结构和模型修订匹配的判断。
pub(super) fn replace_scan(
    tx: &mut Tx<'_>,
    scan: &Scan<'_>,
    candidates: &[RelaxedCandidate],
    strict: &mut Cow<'_, [CandidateMention]>,
    revisions: &[String],
    words: &Arc<RequiredWords>,
) -> Result<bool, SqlError> {
    let doc = scan.doc;
    if candidates.len() > RELAXED_LIMIT as usize {
        return Err(SqlError::row_shape(0));
    }
    if relaxed::has_published(&tx.query_view(), doc)? {
        store::write_mention_partition(tx, doc, EXTRACTOR, VERSION, Some(PARTITION), &[])?;
    }
    relaxed::clear(tx, doc)?;
    let cache = judgement::read(&tx.query_view(), doc)?;
    let blocks = if revisions.is_empty() || cache.is_empty() {
        HashMap::new()
    } else {
        judgement::blocks(
            &tx.query_view(),
            doc,
            scan.generation,
            candidates
                .iter()
                .map(|c| c.mention.block_id.as_str())
                .collect(),
            words,
        )?
    };
    let bare: HashMap<_, _> = strict
        .iter()
        .filter(|m| m.rule == UNQUOTED_PASSWORD_RULE)
        .map(|m| ((m.block_id.as_str(), m.span.start), m.id.as_str()))
        .collect();
    let mut superseded = HashSet::new();
    let mut publish = false;
    for candidate in candidates {
        if !admissible(candidate) {
            return Err(SqlError::row_shape(0));
        }
        let m = &candidate.mention;
        let replayed = blocks
            .get(&m.block_id)
            .and_then(|block| cache.get(block, &m.raw, m.span, &m.rule, revisions));
        if m.entity_type == EntityType::Credential
            && let Some(&strict_id) = bare.get(&(m.block_id.as_str(), m.span.start))
        {
            // 同一坐标只有一个出口。有效的判真优先，否则用本轮严格结果。
            if !matches!(replayed, Some((RelaxVerdict::True, _))) {
                continue;
            }
            superseded.insert(strict_id.to_owned());
        }
        let level = i64::from(u8::from(candidate.level));
        let mut payload = serde_json::to_value(Payload {
            raw: m.raw.clone(),
            normalized: m.normalized.clone(),
            canon_v: m.canon_v,
            rule: m.rule.clone(),
            pack_version: m.pack_version.clone(),
            confidence: m.confidence,
            attributes: m.attributes.clone(),
            example: m.example,
            partial: m.partial,
            unbound: m.unbound,
        })
        .map_err(|_| SqlError::row_shape(6))?;
        payload.sort_all_objects();
        let id = mention_id_with(EXTRACTOR, VERSION, &m.block_id, m.span, &[], m.entity_type);
        relaxed::insert(
            tx,
            scan,
            &RowData {
                id: id.clone(),
                kind: enum_text(&m.entity_type).ok_or_else(|| SqlError::row_shape(4))?,
                block: m.block_id.clone(),
                span: m.span,
                level,
                payload: payload.to_string(),
            },
        )?;
        if let Some((verdict, judge_task)) = replayed {
            relaxed::update(tx, scan, &id, verdict.name(), judge_task)?;
            publish |= verdict == RelaxVerdict::True;
        }
    }
    if !superseded.is_empty() {
        strict.to_mut().retain(|mention| {
            mention.rule != UNQUOTED_PASSWORD_RULE || !superseded.contains(mention.id.as_str())
        });
    }
    Ok(publish)
}

pub(crate) fn samples(
    view: &Query<'_>,
    doc: &str,
    generation: u32,
    max: RelaxLevel,
) -> Result<Option<(RelaxSnapshot, Vec<RelaxSample>)>, SqlError> {
    let max = match max {
        RelaxLevel::L0 => return Ok(None),
        RelaxLevel::L1 => 1,
        RelaxLevel::L2 => 2,
    };
    let Some(snap) = snapshot(view, doc)?.filter(|s| s.generation == generation) else {
        return Ok(None);
    };
    let rows = relaxed::rows(view, &snap.scan(doc), "pending", "", RELAXED_LIMIT)?;
    let samples = rows
        .into_iter()
        .filter(|row| row.level <= max)
        .map(|row| {
            let payload = Payload::decode(&row)?;
            Ok(RelaxSample {
                id: row.id,
                block: row.block,
                kind: parse_enum(&row.kind).ok_or_else(|| SqlError::row_shape(4))?,
                rule: payload.rule,
                span: (row.span.start, row.span.end),
                raw: payload.raw,
            })
        })
        .collect::<Result<Vec<_>, SqlError>>()?;
    Ok(Some((snap, samples)))
}

/// 同一审计事务中结束判断并发布；失败、取消和旧任务都不能更新表或提及。
pub(crate) fn apply(
    tx: &mut Tx<'_>,
    doc: &str,
    expected: &RelaxSnapshot,
    judge_task: &str,
    decisions: &[(String, RelaxVerdict)],
    on_commit: Option<&ExtractCommit<'_>>,
) -> Result<bool, SqlError> {
    if !crate::modules::ingest::search_document(&tx.query_view(), doc)? {
        return Ok(false);
    }
    let Some(cur) = snapshot(&tx.query_view(), doc)?.filter(|s| {
        s.generation == expected.generation && s.fp == expected.fp && s.task == expected.task
    }) else {
        return Ok(false);
    };
    let scan = cur.scan(doc);
    let mut seen = HashSet::new();
    if decisions.iter().any(|(id, _)| !seen.insert(id)) {
        return Err(SqlError::row_shape(0));
    }
    // 先核对整批 ID 与状态，再改任一行，杜绝一部分判断跨过重跑。
    let count = relaxed::rows(&tx.query_view(), &scan, "pending", "", RELAXED_LIMIT)?
        .into_iter()
        .filter(|row| seen.contains(&row.id))
        .count();
    if count != decisions.len() {
        return Ok(false);
    }
    let mut publish = false;
    for (id, verdict) in decisions {
        if !relaxed::update(tx, &scan, id, verdict.name(), judge_task)? {
            return Err(SqlError::row_shape(0));
        }
        publish |= matches!(verdict, RelaxVerdict::True);
    }
    if publish {
        publish_true(tx, &scan, on_commit)?;
    }
    Ok(true)
}

pub(super) fn publish_true(
    tx: &mut Tx<'_>,
    scan: &Scan<'_>,
    on_commit: Option<&ExtractCommit<'_>>,
) -> Result<(), SqlError> {
    let rows = relaxed::rows(&tx.query_view(), scan, "true", "", RELAXED_LIMIT)?;
    let mut candidate_blocks: HashMap<_, Vec<_>> = HashMap::new();
    for row in rows {
        candidate_blocks
            .entry(row.block.clone())
            .or_default()
            .push(row);
    }
    let mut mentions = Vec::new();
    let mut after = None;
    while !candidate_blocks.is_empty() {
        let page = parse::ir_blocks_after(&tx.query_view(), scan.doc, scan.generation, after, 64)?;
        if page.is_empty() {
            return Err(SqlError::row_shape(1));
        }
        for block in page {
            after = Some(block.seq);
            for row in candidate_blocks.remove(&block.block_id).unwrap_or_default() {
                let mut payload = Payload::decode(&row)?;
                let range = row.span.start as usize..row.span.end as usize;
                if block.text.get(range) != Some(payload.raw.as_str()) {
                    return Err(SqlError::row_shape(2));
                }
                payload.attributes.retain(|a| {
                    !matches!(
                        a.name.as_str(),
                        "source_partition" | "source" | "model_judgement" | "relax_level"
                    )
                });
                payload.attributes.extend([
                    AttributePair {
                        name: "source_partition".into(),
                        value: PARTITION.into(),
                    },
                    AttributePair {
                        name: "source".into(),
                        value: "rule".into(),
                    },
                    AttributePair {
                        name: "model_judgement".into(),
                        value: "true".into(),
                    },
                    AttributePair {
                        name: "relax_level".into(),
                        value: row.level.to_string(),
                    },
                ]);
                if payload.rule == CONTEXTUAL_PASSWORD_RULE {
                    payload.confidence = confidence::context_judgement(
                        payload.confidence,
                        Some(true),
                        payload.example,
                        &mut payload.attributes,
                    );
                }
                mentions.push(CandidateMention {
                    description: None,
                    id: row.id,
                    block_id: row.block,
                    span: row.span,
                    parts: Vec::new(),
                    entity_type: parse_enum(&row.kind).ok_or_else(|| SqlError::row_shape(4))?,
                    raw: payload.raw,
                    normalized: payload.normalized,
                    canon_v: payload.canon_v,
                    rule: payload.rule,
                    pack_version: payload.pack_version,
                    confidence: payload.confidence,
                    attributes: payload.attributes,
                    example: payload.example,
                    partial: payload.partial,
                    unbound: payload.unbound,
                    parent: None,
                });
            }
        }
    }
    let delta = store::write_mention_partition(
        tx,
        scan.doc,
        EXTRACTOR,
        VERSION,
        Some(PARTITION),
        &mentions,
    )?;
    if delta.inserted + delta.updated + delta.retired + delta.dropped > 0 {
        commit::notify(
            tx,
            scan.doc,
            scan.generation,
            FactProducer::Relaxed,
            delta.dropped,
            0,
            on_commit,
        )?;
    }
    Ok(())
}

pub(crate) fn cache_applied(
    tx: &mut Tx<'_>,
    doc: &str,
    expected: &RelaxSnapshot,
    task: &str,
    revision: &str,
    decisions: &[(String, RelaxVerdict)],
    words: &Arc<RequiredWords>,
) -> Result<(), SqlError> {
    let decisions: HashMap<_, _> = decisions
        .iter()
        .map(|(id, verdict)| (id.as_str(), *verdict))
        .collect();
    let mut cache = judgement::read(&tx.query_view(), doc)?;
    let scan = expected.scan(doc);
    let mut rows = Vec::new();
    for verdict in [
        RelaxVerdict::True,
        RelaxVerdict::False,
        RelaxVerdict::Uncertain,
    ] {
        rows.extend(
            relaxed::rows(&tx.query_view(), &scan, verdict.name(), "", RELAXED_LIMIT)?
                .into_iter()
                .filter(|row| decisions.contains_key(row.id.as_str())),
        );
    }
    let blocks = judgement::blocks(
        &tx.query_view(),
        doc,
        expected.generation,
        rows.iter().map(|r| r.block.as_str()).collect(),
        words,
    )?;
    for row in rows {
        let payload = Payload::decode(&row)?;
        if let Some(block) = blocks.get(&row.block) {
            cache.insert(
                block,
                &payload.raw,
                row.span,
                &payload.rule,
                (decisions[row.id.as_str()], revision, task, tx.hlc_packed()),
            );
        }
    }
    if cache.has_legacy() {
        let view = tx.query_view();
        let spots = spots(&view, doc)?;
        let ids = spots.iter().map(|s| s.block.as_str()).collect();
        let blocks = judgement::blocks(&view, doc, expected.generation, ids, words)?;
        cache.retire_legacy(&blocks, &spots);
    }
    cache.save(tx, doc)
}

/// 当前这一组放宽候选，不论判断状态，也不要求抽取任务已经做完。
pub(super) fn spots(view: &Query<'_>, doc: &str) -> Result<Vec<judgement::Spot>, SqlError> {
    relaxed::current(view, doc, RELAXED_LIMIT)?
        .into_iter()
        .map(|(row, judged)| {
            let payload = Payload::decode(&row)?;
            Ok(judgement::Spot {
                block: row.block,
                raw: payload.raw,
                span: row.span,
                rule: payload.rule,
                applied: judged,
            })
        })
        .collect()
}

pub(crate) fn list(
    view: &Query<'_>,
    doc: &str,
    state: RelaxedView,
    after: &str,
    limit: u32,
) -> Result<RelaxedList, SqlError> {
    let Some(snap) = snapshot(view, doc)? else {
        return Ok(RelaxedList::default());
    };
    let judgement = match state {
        RelaxedView::Uncertain => "unresolved",
        RelaxedView::False => "false",
    };
    let rows = relaxed::rows(view, &snap.scan(doc), judgement, after, limit + 1)?;
    let mut output = RelaxedList::default();
    for (index, row) in rows.into_iter().enumerate() {
        if index == limit as usize {
            output.next_cursor = output.items.last().map(|row| row.mention_id.clone());
            break;
        }
        output
            .items
            .push(project_row(row, state, snap.task.clone(), false)?);
    }
    Ok(output)
}

pub(crate) fn false_history(
    view: &Query<'_>,
    doc: &str,
    task: &str,
    id: &str,
    limit: u32,
) -> Result<RelaxedList, SqlError> {
    let mut output = RelaxedList::default();
    if !crate::modules::ingest::search_document(view, doc)? {
        return Ok(output);
    }
    for (index, (row, task, retired)) in relaxed::false_history(view, doc, task, id, limit + 1)?
        .into_iter()
        .enumerate()
    {
        if index == limit as usize {
            output.next_cursor = output
                .items
                .last()
                .map(|row| format!("{}:{}", row.extract_task, row.mention_id));
            break;
        }
        output
            .items
            .push(project_row(row, RelaxedView::False, task, retired)?);
    }
    Ok(output)
}

fn project_row(
    row: RowData,
    state: RelaxedView,
    extract_task: String,
    retired: bool,
) -> Result<RelaxedItem, SqlError> {
    let mut payload = Payload::decode(&row)?;
    let contextual = payload.rule == CONTEXTUAL_PASSWORD_RULE;
    let score = if contextual {
        Some(confidence::context_judgement(
            payload.confidence,
            (state == RelaxedView::False).then_some(false),
            payload.example,
            &mut payload.attributes,
        ))
    } else if state == RelaxedView::Uncertain {
        Some(payload.confidence.clamp(0.0, 0.25))
    } else {
        None
    };
    Ok(RelaxedItem {
        mention_id: row.id,
        block_id: row.block,
        span: row.span,
        entity_type: parse_enum(&row.kind).ok_or_else(|| SqlError::row_shape(4))?,
        level: match row.level {
            1 => RelaxLevel::L1,
            2 => RelaxLevel::L2,
            _ => return Err(SqlError::row_shape(5)),
        },
        raw: payload.raw,
        rule: payload.rule,
        state,
        extract_task,
        retired,
        confidence: score,
        confidence_evidence: contextual
            .then(|| confidence::read(&payload.attributes))
            .flatten(),
    })
}
