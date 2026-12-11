//! 只保存当前项目内的摘要与判断。原值和上下文只在内存中参与计算。

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use clairmap_contracts::common::Span;
use clairmap_rules::engine::CandidateMention;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{ExtractCommit, commit, relaxed::RelaxVerdict, store};
use crate::infra::db::{Query, SqlError, Tx, meta_get, meta_set};
use crate::modules::llm::{
    HIT_JUDGE_CONTEXT_BYTES, HIT_JUDGE_LABEL_CHARS, HIT_JUDGE_TEMPLATE_REVISION,
};
use crate::modules::parse;

const MAX_ENTRIES: usize = 4096;

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    task: String,
    verdict: RelaxVerdict,
    stamp: i64,
}

pub(super) struct Cache(BTreeMap<String, Entry>);

pub(crate) fn model_revision(config: &str, tested: Option<i64>) -> String {
    format!("{config}:{}", tested.unwrap_or_default())
}

fn meta_key(doc: &str) -> String {
    format!("ext_hit_judgement_cache_v1:{doc}")
}

pub(super) struct ContextBlock {
    block: parse::IrBlock,
    header: Option<String>,
}

fn fingerprint(context: &ContextBlock, raw: &str, span: Span, rule: &str) -> Option<String> {
    let block = &context.block;
    let (start, end) = (span.start as usize, span.end as usize);
    // 复合提及的原值还含附加区间。主块只提供判断窗口，完整原值单独入摘要。
    block.text.get(start..end)?;
    let mut left = start.saturating_sub(HIT_JUDGE_CONTEXT_BYTES);
    let mut right = end
        .saturating_add(HIT_JUDGE_CONTEXT_BYTES)
        .min(block.text.len());
    while !block.text.is_char_boundary(left) {
        left += 1;
    }
    while !block.text.is_char_boundary(right) {
        right -= 1;
    }
    let mut h = Sha256::new();
    h.update(b"clairmap/hit-judgement/v1\0");
    h.update(HIT_JUDGE_TEMPLATE_REVISION.to_be_bytes());
    h.update([u8::from(left > 0), u8::from(right < block.text.len())]);
    let mut kind = serde_json::to_value(&block.kind).ok()?;
    kind.sort_all_objects();
    let kind = kind.to_string();
    for part in [
        rule,
        kind.as_str(),
        context.header.as_deref().unwrap_or_default(),
        raw,
        &block.text[left..start],
        &block.text[end..right],
    ] {
        h.update((part.len() as u64).to_be_bytes());
        h.update(part.as_bytes());
    }
    Some(crate::infra::db::hex_lower(&h.finalize()))
}

pub(super) fn read(view: &Query<'_>, doc: &str) -> Result<Cache, SqlError> {
    let Some(text) = meta_get(view, &meta_key(doc))? else {
        return Ok(Cache(BTreeMap::new()));
    };
    if text.len() > 2 * 1024 * 1024 {
        return Err(SqlError::row_shape(0));
    }
    let items: BTreeMap<_, _> = serde_json::from_str(&text).map_err(|_| SqlError::row_shape(0))?;
    if items.len() > MAX_ENTRIES {
        return Err(SqlError::row_shape(0));
    }
    Ok(Cache(items))
}

pub(super) fn blocks(
    view: &Query<'_>,
    doc: &str,
    generation: u32,
    mut ids: HashSet<&str>,
) -> Result<HashMap<String, ContextBlock>, SqlError> {
    use clairmap_contracts::ir::BlockKind;
    let mut found = HashMap::new();
    let mut headers = HashMap::new();
    let mut after = None;
    while !ids.is_empty() {
        let page = parse::ir_blocks_after(view, doc, generation, after, 64)?;
        if page.is_empty() {
            break;
        }
        for block in page {
            after = Some(block.seq);
            if let (Some(parent), BlockKind::TableCell { row: 0, column, .. }) =
                (block.parent_seq, &block.kind)
            {
                headers.entry((parent, *column)).or_insert_with(|| {
                    let text = block.text.trim();
                    let mut header: String = text.chars().take(HIT_JUDGE_LABEL_CHARS).collect();
                    if text.chars().nth(HIT_JUDGE_LABEL_CHARS).is_some() {
                        header.push('…');
                    }
                    header
                });
            }
            if ids.remove(block.block_id.as_str()) {
                let header = match (block.parent_seq, &block.kind) {
                    (Some(parent), BlockKind::TableCell { column, .. }) => {
                        headers.get(&(parent, *column)).cloned()
                    }
                    _ => None,
                };
                found.insert(block.block_id.clone(), ContextBlock { block, header });
            }
        }
    }
    Ok(found)
}

impl Cache {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn insert(
        &mut self,
        block: &ContextBlock,
        raw: &str,
        span: Span,
        rule: &str,
        entry: (RelaxVerdict, &str, &str, i64),
    ) {
        if let Some(key) = fingerprint(block, raw, span, rule) {
            let (verdict, revision, task, stamp) = entry;
            self.0.insert(
                format!("{key}:{revision}"),
                Entry {
                    task: task.into(),
                    verdict,
                    stamp,
                },
            );
        }
    }

    pub(super) fn get<'a>(
        &'a self,
        block: &ContextBlock,
        raw: &str,
        span: Span,
        rule: &str,
        revisions: &[String],
    ) -> Option<(RelaxVerdict, &'a str)> {
        let key = fingerprint(block, raw, span, rule)?;
        let entry = revisions
            .iter()
            .filter_map(|revision| self.0.get(&format!("{key}:{revision}")))
            .max_by_key(|entry| entry.stamp)?;
        Some((entry.verdict, entry.task.as_str()))
    }

    pub(super) fn save(mut self, tx: &mut Tx<'_>, doc: &str) -> Result<(), SqlError> {
        if self.0.len() > MAX_ENTRIES {
            let mut items: Vec<_> = self.0.into_iter().collect();
            items.sort_unstable_by(|(ka, a), (kb, b)| {
                b.stamp.cmp(&a.stamp).then_with(|| ka.cmp(kb))
            });
            self.0 = items.into_iter().take(MAX_ENTRIES).collect();
        }
        let encoded = serde_json::to_string(&self.0).map_err(|_| SqlError::row_shape(0))?;
        meta_set(tx, &meta_key(doc), &encoded)?;
        Ok(())
    }
}

fn flag(verdict: RelaxVerdict) -> Option<bool> {
    match verdict {
        RelaxVerdict::True => Some(true),
        RelaxVerdict::False => Some(false),
        RelaxVerdict::Uncertain => None,
    }
}

pub(crate) fn rule_task(
    view: &Query<'_>,
    doc: &str,
    generation: u32,
) -> Result<Option<String>, SqlError> {
    verified_rule_task(view, doc, generation, None)
}

pub(crate) fn verified_rule_task(
    view: &Query<'_>,
    doc: &str,
    generation: u32,
    active: Option<(&str, super::RulesetOptions)>,
) -> Result<Option<String>, SqlError> {
    let Some((task, fp)) = super::graph_read::complete_rule_input(view, doc, generation)? else {
        return Ok(None);
    };
    Ok(super::rule_version::extraction_project_current(view, &fp, active)?.then_some(task))
}

pub(crate) fn request_refresh(tx: &mut Tx<'_>, doc: &str) -> Result<(), SqlError> {
    use crate::infra::jobs::{self, JobKind};
    jobs::enqueue_next(tx, JobKind::Extract, doc)?;
    Ok(())
}

pub(crate) fn cached_strict_ids(
    view: &Query<'_>,
    doc: &str,
    generation: u32,
    revision: &str,
) -> Result<HashSet<String>, SqlError> {
    let cache = read(view, doc)?;
    if cache.is_empty() {
        return Ok(HashSet::new());
    }
    let hits = store::rule_hit_rows(view, doc)?;
    let blocks = blocks(
        view,
        doc,
        generation,
        hits.iter().map(|hit| hit.block_id.as_str()).collect(),
    )?;
    let revisions = [revision.to_owned()];
    Ok(hits
        .into_iter()
        .filter_map(|hit| {
            let span = Span {
                start: u32::try_from(hit.span_start).ok()?,
                end: u32::try_from(hit.span_end).ok()?,
            };
            cache.get(
                blocks.get(&hit.block_id)?,
                &hit.raw,
                span,
                hit.rule.as_deref()?,
                &revisions,
            )?;
            Some(hit.id)
        })
        .collect())
}

#[allow(
    clippy::too_many_arguments,
    reason = "同时校验规则任务、模型修订和文档代次"
)]
pub(crate) fn apply_strict(
    tx: &mut Tx<'_>,
    doc: &str,
    generation: u32,
    expected: &str,
    revision: &str,
    task: &str,
    decisions: &[(String, RelaxVerdict)],
    on_commit: Option<&ExtractCommit<'_>>,
) -> Result<bool, SqlError> {
    let view = tx.query_view();
    if rule_task(&view, doc, generation)?.as_deref() != Some(expected) {
        return Ok(false);
    }
    let decisions: HashMap<_, _> = decisions
        .iter()
        .map(|(id, verdict)| (id.as_str(), *verdict))
        .collect();
    let hits: Vec<_> = store::rule_hit_rows(&view, doc)?
        .into_iter()
        .filter(|hit| decisions.contains_key(hit.id.as_str()))
        .collect();
    let blocks = blocks(
        &view,
        doc,
        generation,
        hits.iter().map(|hit| hit.block_id.as_str()).collect(),
    )?;
    let mut cache = read(&view, doc)?;
    let mut changed = 0;
    for hit in hits {
        let Some(block) = blocks.get(&hit.block_id) else {
            continue;
        };
        let Some(rule) = hit.rule.as_deref() else {
            continue;
        };
        let span = Span {
            start: u32::try_from(hit.span_start).map_err(|_| SqlError::row_shape(0))?,
            end: u32::try_from(hit.span_end).map_err(|_| SqlError::row_shape(0))?,
        };
        let verdict = decisions[hit.id.as_str()];
        cache.insert(
            block,
            &hit.raw,
            span,
            rule,
            (verdict, revision, task, tx.hlc_packed()),
        );
        let mut attrs: Vec<clairmap_contracts::ontology::AttributePair> =
            serde_json::from_str(&hit.attributes).map_err(|_| SqlError::row_shape(0))?;
        let kind =
            crate::infra::db::parse_enum(&hit.entity_type).ok_or_else(|| SqlError::row_shape(0))?;
        let score =
            super::column::review_rule_score(hit.confidence, kind, flag(verdict), &mut attrs)?;
        let mut encoded = serde_json::to_value(&attrs).map_err(|_| SqlError::row_shape(0))?;
        encoded.sort_all_objects();
        changed += store::set_column_score(tx, &hit.id, score, &encoded.to_string())?;
    }
    cache.save(tx, doc)?;
    if changed > 0 {
        // 仍是同一次规则发布。更新原分区修订，不收回放宽结果。
        commit::refresh_rules(tx, doc, generation, on_commit)?;
    }
    Ok(true)
}

pub(super) fn replay_strict<'a>(
    view: &Query<'_>,
    doc: &str,
    generation: u32,
    revisions: &[String],
    mentions: &'a [CandidateMention],
) -> Result<Cow<'a, [CandidateMention]>, SqlError> {
    let mut replay = Cow::Borrowed(mentions);
    if revisions.is_empty() {
        return Ok(replay);
    }
    let cache = read(view, doc)?;
    if cache.is_empty() {
        return Ok(replay);
    }
    let blocks = blocks(
        view,
        doc,
        generation,
        mentions.iter().map(|m| m.block_id.as_str()).collect(),
    )?;
    for (index, m) in mentions
        .iter()
        .enumerate()
        .filter(|(_, m)| !m.example && !m.partial)
    {
        if let Some((verdict, _)) = blocks
            .get(&m.block_id)
            .and_then(|block| cache.get(block, &m.raw, m.span, &m.rule, revisions))
        {
            let m = &mut replay.to_mut()[index];
            m.confidence = clairmap_rules::engine::confidence::strict_judgement(
                m.confidence,
                flag(verdict),
                &mut m.attributes,
            );
        }
    }
    Ok(replay)
}

#[cfg(test)]
#[test]
fn llm_006_ext_012_cache_keys_include_rule_context_and_configuration_revision() {
    let mut block = ContextBlock {
        block: parse::IrBlock {
            seq: 0,
            block_id: "fixture".into(),
            parent_seq: None,
            kind: clairmap_contracts::ir::BlockKind::Paragraph,
            text: "a Fiction123 z".into(),
            locator: Default::default(),
            hidden: None,
            origin: clairmap_contracts::ir::TextOrigin::Native,
            confidence: None,
        },
        header: None,
    };
    let mut cache = Cache(BTreeMap::new());
    let old = model_revision("fixture", Some(1));
    let next = model_revision("fixture", Some(2));
    let span = Span { start: 2, end: 12 };
    cache.insert(
        &block,
        "Fiction123",
        span,
        "rule/a",
        (RelaxVerdict::True, &old, "task", 1),
    );
    assert!(
        cache
            .get(
                &block,
                "Fiction123",
                span,
                "rule/a",
                std::slice::from_ref(&old)
            )
            .is_some()
    );
    assert!(
        cache
            .get(
                &block,
                "Fiction123",
                span,
                "rule/b",
                std::slice::from_ref(&old)
            )
            .is_none()
    );
    assert!(
        cache
            .get(&block, "Fiction123", span, "rule/a", &[next])
            .is_none()
    );
    block.block.text.replace_range(0..1, "b");
    assert!(
        cache
            .get(&block, "Fiction123", span, "rule/a", &[old])
            .is_none()
    );
}
