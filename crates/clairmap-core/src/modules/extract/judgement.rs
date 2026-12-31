//! 只保存当前项目内的摘要与判断。原值和上下文只在内存中参与计算。

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use clairmap_contracts::common::Span;
use clairmap_contracts::extract_cmd::OutdatedJudgementBlock;
use clairmap_rules::engine::CandidateMention;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{ExtractCommit, FactProducer, RulesetOptions, commit, relaxed::RelaxVerdict, store};
use crate::infra::db::{Query, SqlError, Tx, meta_any, meta_get, meta_scan, meta_set};
use crate::modules::llm::{HIT_JUDGE_TEMPLATE_REVISION, judge_label, judge_window};
use crate::modules::parse;
use clairmap_rules::engine::RequiredWords;
use std::sync::Arc;

const MAX_ENTRIES: usize = 4096;
const MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    task: String,
    verdict: RelaxVerdict,
    stamp: i64,
    /// 判断时的模板修订。修订 2 及更早写下的条目没有这一项，读作空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revision: Option<u32>,
    /// 旧修订的条目在最近一次重抽时的处境。没有这一项就是还等着重判。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hold: Option<Hold>,
}

impl Entry {
    fn is_legacy(&self) -> bool {
        self.revision != Some(HIT_JUDGE_TEMPLATE_REVISION)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Hold {
    /// 和当时的命中都对不上，不再提示。命中回来时（例如重新启用规则）由那次重抽改回。
    Unused,
    /// 抽取不完整或放宽扫描没做完：说不准命中还在不在，现在也重判不了。
    Blocked,
    /// 命中太多没有取全，或有命中在正文里找不到，同样说不准。
    Unchecked,
}

pub(super) struct Cache(BTreeMap<String, Entry>);

pub(crate) fn model_revision(config: &str, tested: Option<i64>) -> String {
    format!("{config}:{}", tested.unwrap_or_default())
}

const META_PREFIX: &str = "ext_hit_judgement_cache_v1:";

fn meta_key(doc: &str) -> String {
    format!("{META_PREFIX}{doc}")
}

pub(super) struct ContextBlock {
    block: parse::IrBlock,
    header: Option<String>,
    words: Arc<RequiredWords>,
}

/// 当前修订的指纹。窗口与发给模型的上下文同一个取法：改了送出去的那一段就对不上，改别处不影响。
fn fingerprint(context: &ContextBlock, raw: &str, span: Span, rule: &str) -> Option<String> {
    // 复合提及的原值还含附加区间。主块只提供判断窗口，完整原值单独入摘要。
    let name = match &context.block.kind {
        clairmap_contracts::ir::BlockKind::KeyValue { key } => key,
        _ => context.header.as_deref().unwrap_or_default(),
    };
    let hit = span.start as usize..span.end as usize;
    let window = judge_window(&context.words, rule, &context.block.text, hit, name)?;
    digest(
        context,
        HIT_JUDGE_TEMPLATE_REVISION,
        [window.cut_before, window.cut_after],
        [rule, raw, &window.before, &window.after],
    )
}

/// 修订 2 的指纹，窗口跨行。只用来认出升级前留下的判断，好提示重跑；不据它沿用，也不再写入。
fn legacy_fingerprint(context: &ContextBlock, raw: &str, span: Span, rule: &str) -> Option<String> {
    const REVISION: u32 = 2;
    const BYTES: usize = 60;
    let text = context.block.text.as_str();
    let (start, end) = (span.start as usize, span.end as usize);
    text.get(start..end)?;
    let mut left = start.saturating_sub(BYTES);
    let mut right = end.saturating_add(BYTES).min(text.len());
    while !text.is_char_boundary(left) {
        left += 1;
    }
    while !text.is_char_boundary(right) {
        right -= 1;
    }
    digest(
        context,
        REVISION,
        [left > 0, right < text.len()],
        [rule, raw, &text[left..start], &text[end..right]],
    )
}

fn digest(
    context: &ContextBlock,
    revision: u32,
    cut: [bool; 2],
    [rule, raw, before, after]: [&str; 4],
) -> Option<String> {
    let mut h = Sha256::new();
    h.update(b"clairmap/hit-judgement/v1\0");
    h.update(revision.to_be_bytes());
    h.update(cut.map(u8::from));
    let mut kind = serde_json::to_value(&context.block.kind).ok()?;
    kind.sort_all_objects();
    let kind = kind.to_string();
    for part in [
        rule,
        kind.as_str(),
        context.header.as_deref().unwrap_or_default(),
        raw,
        before,
        after,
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
    decode(&text).ok_or_else(|| SqlError::row_shape(0))
}

/// 缓存文本损坏时为空。
fn decode(text: &str) -> Option<Cache> {
    if text.len() > MAX_BYTES {
        return None;
    }
    let items: BTreeMap<_, _> = serde_json::from_str(text).ok()?;
    (items.len() <= MAX_ENTRIES).then_some(Cache(items))
}

pub(super) fn blocks(
    view: &Query<'_>,
    doc: &str,
    generation: u32,
    mut ids: HashSet<&str>,
    words: &Arc<RequiredWords>,
) -> Result<Blocks, SqlError> {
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
                headers
                    .entry((parent, *column))
                    .or_insert_with(|| judge_label(&block.text));
            }
            if ids.remove(block.block_id.as_str()) {
                let header = match (block.parent_seq, &block.kind) {
                    (Some(parent), BlockKind::TableCell { column, .. }) => {
                        headers.get(&(parent, *column)).cloned()
                    }
                    _ => None,
                };
                found.insert(
                    block.block_id.clone(),
                    ContextBlock {
                        block,
                        header,
                        words: Arc::clone(words),
                    },
                );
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
                    revision: Some(HIT_JUDGE_TEMPLATE_REVISION),
                    hold: None,
                },
            );
        }
    }

    /// 有没有旧修订留下的条目。没有时不必读块、算指纹。
    pub(super) fn has_legacy(&self) -> bool {
        self.0.values().any(Entry::is_legacy)
    }

    /// 一个指纹下最近的判断，不分模型配置。
    fn latest(&self, key: &str) -> Option<RelaxVerdict> {
        let prefix = format!("{key}:");
        self.0
            .range(prefix.clone()..)
            .take_while(|(key, _)| key.starts_with(&prefix))
            .max_by_key(|(_, entry)| entry.stamp)
            .map(|(_, entry)| entry.verdict)
    }

    /// 这一处只有旧修订的判断、还没有新判断时，返回旧判断。
    fn outdated(&self, blocks: &Blocks, spot: &Spot) -> Option<RelaxVerdict> {
        let block = blocks.get(&spot.block)?;
        let old = self.latest(&legacy_fingerprint(
            block, &spot.raw, spot.span, &spot.rule,
        )?)?;
        let new = fingerprint(block, &spot.raw, spot.span, &spot.rule)?;
        self.latest(&new).is_none().then_some(old)
    }

    /// 删掉已经有新判断接替的旧条目。`spots` 是这份资料当前的全部同类命中：
    /// 还有一处没重判、又对着同一个旧条目的，条目留下，提示不能提前消失。
    /// 只在写入新判断的事务里调用，重抽、失败与取消都不经过这里。
    pub(super) fn retire_legacy(&mut self, blocks: &Blocks, spots: &[Spot]) {
        let (mut replaced, mut waiting) = (HashSet::new(), HashSet::new());
        for spot in spots {
            let Some(block) = blocks.get(&spot.block) else {
                continue;
            };
            let (Some(old), Some(new)) = (
                legacy_fingerprint(block, &spot.raw, spot.span, &spot.rule),
                fingerprint(block, &spot.raw, spot.span, &spot.rule),
            ) else {
                continue;
            };
            if self.latest(&new).is_some() {
                replaced.insert(old);
            } else {
                waiting.insert(old);
            }
        }
        self.0.retain(|key, _| {
            let key = key.split(':').next().unwrap_or_default();
            !replaced.contains(key) || waiting.contains(key)
        });
    }

    /// 还等着重判的旧条目的指纹：对得上当前一处命中，而这一处没有新判断。
    fn waiting(&self, blocks: &Blocks, spots: &[Spot]) -> HashSet<String> {
        spots
            .iter()
            .filter_map(|spot| {
                let block = blocks.get(&spot.block)?;
                let new = fingerprint(block, &spot.raw, spot.span, &spot.rule)?;
                self.latest(&new)
                    .is_none()
                    .then(|| legacy_fingerprint(block, &spot.raw, spot.span, &spot.rule))?
            })
            .collect()
    }

    /// 给旧条目标上处境：`waiting` 里的等着重判，其余的标 `rest`。返回有没有改动。
    fn settle_legacy(&mut self, waiting: &HashSet<String>, rest: Hold) -> bool {
        let mut changed = false;
        for (key, entry) in self.0.iter_mut().filter(|(_, entry)| entry.is_legacy()) {
            let hold = if waiting.contains(key.split(':').next().unwrap_or_default()) {
                None
            } else if entry.hold == Some(Hold::Unused) {
                Some(Hold::Unused)
            } else {
                Some(rest)
            };
            changed |= entry.hold != hold;
            entry.hold = hold;
        }
        changed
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

pub(super) type Blocks = HashMap<String, ContextBlock>;

/// 当前的一处命中，够算指纹。带原值，不实现 `Debug`。
pub(super) struct Spot {
    pub(super) block: String,
    pub(super) raw: String,
    pub(super) span: Span,
    pub(super) rule: String,
    /// 模型判断现在还作用在这一处上。
    pub(super) applied: bool,
}

fn strict_spots(view: &Query<'_>, doc: &str) -> Result<Vec<Spot>, SqlError> {
    use clairmap_contracts::extract_cmd::ConfidenceSignal;
    use clairmap_contracts::ontology::AttributePair;
    let mut spots = Vec::new();
    for hit in store::rule_hit_rows(view, doc)? {
        let Some(rule) = hit.rule else { continue };
        let attrs: Vec<AttributePair> =
            serde_json::from_str(&hit.attributes).map_err(|_| SqlError::row_shape(0))?;
        spots.push(Spot {
            block: hit.block_id,
            raw: hit.raw,
            span: Span {
                start: u32::try_from(hit.span_start).map_err(|_| SqlError::row_shape(0))?,
                end: u32::try_from(hit.span_end).map_err(|_| SqlError::row_shape(0))?,
            },
            rule,
            applied: clairmap_rules::engine::confidence::explain(&attrs, hit.confidence as f32)
                .contributions
                .iter()
                .any(|c| c.signal == ConfidenceSignal::Model),
        });
    }
    Ok(spots)
}

/// 一份资料的全部命中：普通命中，加放宽候选（含还没判断、暂不发布的）。
struct Spots {
    strict: Vec<Spot>,
    relaxed: Vec<Spot>,
    blocks: Blocks,
}

fn all_spots(
    view: &Query<'_>,
    doc: &str,
    generation: u32,
    words: &Arc<RequiredWords>,
) -> Result<Spots, SqlError> {
    let strict = strict_spots(view, doc)?;
    let relaxed = super::relaxed::spots(view, doc)?;
    let ids = strict.iter().chain(&relaxed).map(|s| s.block.as_str());
    let blocks = blocks(view, doc, generation, ids.collect(), words)?;
    Ok(Spots {
        strict,
        relaxed,
        blocks,
    })
}

impl Spots {
    fn waiting(&self, cache: &Cache) -> HashSet<String> {
        let mut keys = cache.waiting(&self.blocks, &self.strict);
        keys.extend(cache.waiting(&self.blocks, &self.relaxed));
        keys
    }

    /// 只有旧判断的命中，和其中已经退回未判断的。
    fn tally(&self, cache: &Cache) -> Outdated {
        let mut out = Outdated::default();
        for spot in &self.strict {
            let Some(verdict) = cache.outdated(&self.blocks, spot) else {
                continue;
            };
            out.hits += 1;
            out.needs_extract |= spot.applied;
            // “拿不准”本来就不动分数，没有可退回的。
            out.unjudged += u64::from(!spot.applied && verdict != RelaxVerdict::Uncertain);
        }
        for spot in &self.relaxed {
            let Some(verdict) = cache.outdated(&self.blocks, spot) else {
                continue;
            };
            out.hits += 1;
            out.needs_extract |= spot.applied;
            out.unjudged += u64::from(!spot.applied);
            out.unpublished += u64::from(!spot.applied && verdict == RelaxVerdict::True);
        }
        out
    }
}

/// 一次抽取写进库里的结果有多全。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Coverage {
    /// 普通命中与放宽候选都写全了。
    Full,
    /// 普通命中写全了，放宽扫描没做完、候选按空集合提交。
    StrictOnly,
    /// 普通命中被截断或有丢弃，这份资料现在不能判断。
    Partial,
}

/// 重抽写入新结果的同一个事务里，核对旧条目还对不对得上当前命中。对不上的留着但不再提示，
/// 免得提示一直挂着；以后命中回来，那次重抽会把提示恢复。没写全时对不上不等于命中不在，标成现在重判不了。
/// 返回因此退回未判断的命中数，给抽取的回执用。
pub(super) fn settle_legacy(
    tx: &mut Tx<'_>,
    doc: &str,
    generation: u32,
    coverage: Coverage,
    words: &Arc<RequiredWords>,
) -> Result<Outdated, SqlError> {
    let view = tx.query_view();
    let mut cache = read(&view, doc)?;
    if !cache.has_legacy() {
        return Ok(Outdated::default());
    }
    let spots = all_spots(&view, doc, generation, words)?;
    let returned = spots.tally(&cache);
    let mut waiting = HashSet::new();
    let mut rest = Hold::Blocked;
    if coverage != Coverage::Partial {
        waiting = spots.waiting(&cache);
        // 命中没取全，或者有命中找不到块，也说不准。
        let mut found = spots.strict.iter().chain(&spots.relaxed);
        let checked = spots.strict.len() < store::RULE_HIT_LIMIT
            && found.all(|spot| spots.blocks.contains_key(&spot.block));
        rest = match coverage {
            _ if !checked => Hold::Unchecked,
            Coverage::Full => Hold::Unused,
            _ => Hold::Blocked,
        };
    }
    if cache.settle_legacy(&waiting, rest) {
        cache.save(tx, doc)?;
    }
    Ok(returned)
}

/// 一份资料的缓存里要提示的旧条目。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Legacy {
    /// 有等着重判的。
    Open,
    /// 都标成了现在重判不了：放宽扫描没做完。
    Blocked,
    /// 都标成了现在重判不了：命中没有核对全。
    Unchecked,
    /// 缓存损坏，读不出来。
    Unreadable,
}

/// 缓存文本里有没有要提示的旧条目。只看修订号与处境，别的内容跳过，给 `extract status` 用。
/// 一份损坏只算它自己读不出来，不让整条命令失败。
fn text_legacy(text: &str) -> Option<Legacy> {
    #[derive(Deserialize)]
    struct Mark {
        #[serde(default)]
        revision: Option<u32>,
        #[serde(default)]
        hold: Option<Hold>,
    }
    struct Marks;
    impl<'de> serde::de::Visitor<'de> for Marks {
        type Value = Option<Legacy>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("判断缓存")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            use serde::de::IgnoredAny;
            let mut found = None;
            while let Some((_, mark)) = map.next_entry::<IgnoredAny, Mark>()? {
                if mark.revision == Some(HIT_JUDGE_TEMPLATE_REVISION) {
                    continue;
                }
                match mark.hold {
                    Some(Hold::Unused) => {}
                    Some(Hold::Blocked) => found = Some(Legacy::Blocked),
                    Some(Hold::Unchecked) => {
                        found.get_or_insert(Legacy::Unchecked);
                    }
                    None => {
                        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                        return Ok(Some(Legacy::Open));
                    }
                }
            }
            Ok(found)
        }
    }
    if text.len() > MAX_BYTES {
        return Some(Legacy::Unreadable);
    }
    serde::Deserializer::deserialize_map(&mut serde_json::Deserializer::from_str(text), Marks)
        .unwrap_or(Some(Legacy::Unreadable))
}

/// 还在用的资料里，判断缓存有旧条目要提示的，各按资料 ID 排。
#[derive(Default)]
pub(super) struct LegacyDocuments {
    /// 要重跑的。没读块、没算指纹，所以可能多算：旧条目对应的命中也许已经不在了。
    pub(super) open: Vec<String>,
    /// 现在重判不了的，附原因。
    pub(super) blocked: Vec<(String, OutdatedJudgementBlock)>,
}

/// 会被重抽碰到的资料里，有没有旧版的判断。找到一份就停，不逐份核对还用不用得上。
/// `valid` 是用户重抽所用的指纹在最前的有效指纹；已经按它抽过的不会再抽，已删除的也不算。
pub(super) fn has_legacy(view: &Query<'_>, valid: &[String]) -> Result<bool, SqlError> {
    meta_any(view, META_PREFIX, |key, text| {
        if text_legacy(text).is_none() {
            return Ok(false);
        }
        let doc = key.strip_prefix(META_PREFIX).unwrap_or_default().to_owned();
        if !crate::modules::ingest::search_document(view, &doc)? {
            return Ok(false);
        }
        Ok(store::fingerprints_of(view, &[doc])?
            .first()
            .is_some_and(|(fingerprint, _)| Some(fingerprint) != valid.first()))
    })
}

/// 只读缓存和各份资料的状态，给 `extract status` 用。`unavailable` 是整个项目现在都不能重判的原因。
/// `unanswered` 是模型试过多轮仍答不出的资料，只有这几份要读块核对。
pub(super) fn legacy_documents(
    view: &Query<'_>,
    active: (&str, RulesetOptions),
    unavailable: Option<OutdatedJudgementBlock>,
    unanswered: &HashSet<String>,
    words: &Arc<RequiredWords>,
) -> Result<LegacyDocuments, SqlError> {
    use OutdatedJudgementBlock as Reason;
    let mut found = LegacyDocuments::default();
    let docs = meta_scan(view, META_PREFIX, |text| Ok(text_legacy(text)))?;
    if docs.is_empty() {
        return Ok(found);
    }
    let extracted = store::extracted_documents(view)?;
    let unsupported = parse::unsupported_documents(view)?;
    let failed = crate::infra::jobs::failed_subjects(view, crate::infra::jobs::JobKind::Extract)?;
    let mut current = HashMap::new();
    for (key, legacy) in docs {
        let doc = key.strip_prefix(META_PREFIX).unwrap_or_default();
        if !crate::modules::ingest::search_document(view, doc)? {
            continue;
        }
        let reason = if legacy == Legacy::Unreadable {
            Some(Reason::CacheUnreadable)
        } else if unsupported.contains(doc) {
            // 旧的解析结果还在，但判断只认最近一次。
            Some(Reason::NotParsed)
        } else if failed.contains(doc) {
            Some(Reason::ExtractFailed)
        } else if extracted.get(doc) == Some(&false) && legacy == Legacy::Open {
            // 抽得完整、缓存里也没标记的，不用再查，绝大多数资料走这里。
            None
        } else {
            blocked(view, doc, legacy, active, &mut current)?
        };
        let mut reason = reason.or(unavailable);
        if reason.is_none()
            && unanswered.contains(doc)
            && outdated_document(view, doc, active, words)?
                .is_some_and(|state| state.hits > 0 && !state.needs_extract)
        {
            reason = Some(Reason::Unanswered);
        }
        match reason {
            Some(reason) => found.blocked.push((doc.to_owned(), reason)),
            None => found.open.push(doc.to_owned()),
        }
    }
    Ok(found)
}

/// 这份资料的旧判断是不是现在重判不了。
/// 按别的规则抽的不算：重抽一次可能就全了。`current` 按指纹记住规则是不是当前的。
fn blocked(
    view: &Query<'_>,
    doc: &str,
    legacy: Legacy,
    active: (&str, RulesetOptions),
    current: &mut HashMap<String, bool>,
) -> Result<Option<OutdatedJudgementBlock>, SqlError> {
    let Some(head) = parse::extraction_ir(view, doc)? else {
        return Ok(Some(OutdatedJudgementBlock::NotParsed));
    };
    let input = super::graph_read::graph_input(view, doc, head.generation)?;
    let Some((_, fp)) = input.rule.as_ref().filter(|_| input.latest_done) else {
        return Ok(None);
    };
    let is_current = match current.get(fp) {
        Some(known) => *known,
        None => {
            let known = super::rule_version::extraction_project_current(view, fp, Some(active))?;
            current.insert(fp.clone(), known);
            known
        }
    };
    if !is_current {
        return Ok(None);
    }
    let dropped = input
        .producers
        .get(&FactProducer::Rules)
        .is_some_and(|rules| rules.storage_dropped > 0);
    Ok(if input.truncated || dropped {
        Some(OutdatedJudgementBlock::ExtractIncomplete)
    } else {
        match legacy {
            Legacy::Blocked => Some(OutdatedJudgementBlock::RelaxedIncomplete),
            Legacy::Unchecked => Some(OutdatedJudgementBlock::HitsUnchecked),
            Legacy::Open | Legacy::Unreadable => None,
        }
    })
}

/// 一份资料里还等着重判的旧判断。
#[derive(Default)]
pub(super) struct Outdated {
    /// 只有旧判断的命中数。
    pub(super) hits: u64,
    /// 其中已经退回未判断的。
    pub(super) unjudged: u64,
    /// 退回的里面，原先判真、现在因此不再发布的放宽命中。
    pub(super) unpublished: u64,
    /// 要先重抽：旧判断还在起作用，抽取过期，或者留有对不上命中的旧条目。
    pub(super) needs_extract: bool,
}

/// 缓存损坏时为空。
fn outdated_document(
    view: &Query<'_>,
    doc: &str,
    active: (&str, RulesetOptions),
    words: &Arc<RequiredWords>,
) -> Result<Option<Outdated>, SqlError> {
    let text = meta_get(view, &meta_key(doc))?.unwrap_or_else(|| "{}".into());
    let Some(cache) = decode(&text) else {
        return Ok(None);
    };
    let Some(head) = parse::extraction_ir(view, doc)? else {
        return Ok(Some(Outdated::default()));
    };
    let spots = all_spots(view, doc, head.generation, words)?;
    let waiting = spots.waiting(&cache);
    let mut out = spots.tally(&cache);
    out.needs_extract |= verified_rule_task(view, doc, head.generation, Some(active))?.is_none()
        || cache.0.iter().any(|(key, entry)| {
            entry.is_legacy()
                && entry.hold.is_none()
                && !waiting.contains(key.split(':').next().unwrap_or_default())
        });
    Ok(Some(out))
}

/// 逐份核对的结果。
#[derive(Default)]
pub(super) struct OutdatedList {
    /// 要重跑的资料，按资料 ID 排，凑满上限为止。
    pub(super) items: Vec<(String, Outdated)>,
    /// 看过的资料里，旧条目对应的命中都已不在、重抽一次就不再提示的。
    pub(super) leftovers: Vec<String>,
    /// 现在重判不了的，不管看到哪里都列全。
    pub(super) blocked: Vec<(String, OutdatedJudgementBlock)>,
    /// 还没看的份数。为 0 就是查完了。
    pub(super) unchecked: u64,
}

/// 逐份核对要重跑的资料：命中已经不在的跳过、接着往下找，凑满 `limit` 份或查完为止。
pub(super) fn outdated(
    view: &Query<'_>,
    active: (&str, RulesetOptions),
    unavailable: Option<OutdatedJudgementBlock>,
    unanswered: &HashSet<String>,
    words: &Arc<RequiredWords>,
    limit: usize,
) -> Result<OutdatedList, SqlError> {
    let docs = legacy_documents(view, active, unavailable, unanswered, words)?;
    let mut list = OutdatedList {
        blocked: docs.blocked,
        ..Default::default()
    };
    let total = docs.open.len();
    for (index, doc) in docs.open.into_iter().enumerate() {
        if list.items.len() == limit {
            list.unchecked = (total - index) as u64;
            break;
        }
        let Some(state) = outdated_document(view, &doc, active, words)? else {
            let unreadable = OutdatedJudgementBlock::CacheUnreadable;
            list.blocked.push((doc, unreadable));
            continue;
        };
        if state.hits > 0 {
            list.items.push((doc, state));
        } else {
            list.leftovers.push(doc);
        }
    }
    Ok(list)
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
    active: Option<(&str, RulesetOptions)>,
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
    words: &Arc<RequiredWords>,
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
        words,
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
    words: &Arc<RequiredWords>,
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
        words,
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
    if cache.has_legacy() {
        let view = tx.query_view();
        let spots = strict_spots(&view, doc)?;
        let ids = spots.iter().map(|s| s.block.as_str()).collect();
        cache.retire_legacy(&self::blocks(&view, doc, generation, ids, words)?, &spots);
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
    words: &Arc<RequiredWords>,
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
        words,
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

/// 把一份资料的判断缓存改写成修订 2 留下的样子：旧指纹，条目不带修订号。返回改写的条数。
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn age_for_test(
    tx: &mut Tx<'_>,
    doc: &str,
    words: &Arc<RequiredWords>,
) -> Result<usize, SqlError> {
    let view = tx.query_view();
    let generation = parse::extraction_ir(&view, doc)?
        .expect("已有解析结果")
        .generation;
    let Spots {
        strict,
        relaxed,
        blocks,
    } = all_spots(&view, doc, generation, words)?;
    let cache = read(&view, doc)?;
    let mut old = BTreeMap::new();
    for spot in strict.iter().chain(&relaxed) {
        let block = &blocks[&spot.block];
        let new = fingerprint(block, &spot.raw, spot.span, &spot.rule).expect("新指纹");
        let key = legacy_fingerprint(block, &spot.raw, spot.span, &spot.rule).expect("旧指纹");
        for (name, entry) in cache.0.range(format!("{new}:")..format!("{new};")) {
            let entry = Entry {
                revision: None,
                ..entry.clone()
            };
            old.insert(name.replacen(&new, &key, 1), entry);
        }
    }
    let count = old.len();
    Cache(old).save(tx, doc)?;
    Ok(count)
}

/// 当作最近一次抽取没做完，给旧条目标上处境。
#[cfg(test)]
pub(crate) fn settle_unfinished_for_test(tx: &mut Tx<'_>, doc: &str) -> Result<(), SqlError> {
    settle_legacy(tx, doc, 0, Coverage::Partial, &Default::default()).map(|_| ())
}

/// 把一份资料的判断缓存写坏。
#[cfg(test)]
pub(crate) fn corrupt_for_test(tx: &mut Tx<'_>, doc: &str) -> Result<(), SqlError> {
    meta_set(tx, &meta_key(doc), "{\"写坏")?;
    Ok(())
}

/// 把最近一次抽取的状态改成被截断，缓存不动。
#[cfg(test)]
pub(crate) fn truncate_for_test(tx: &mut Tx<'_>, doc: &str) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE ext_doc_state SET truncated = 1 WHERE document_id = ?1",
        &[doc.into()],
    )?;
    Ok(())
}

#[cfg(test)]
fn fixture_block(text: &str) -> ContextBlock {
    ContextBlock {
        block: parse::IrBlock {
            seq: 0,
            block_id: "fixture".into(),
            parent_seq: None,
            kind: clairmap_contracts::ir::BlockKind::Paragraph,
            text: text.into(),
            locator: Default::default(),
            hidden: None,
            origin: clairmap_contracts::ir::TextOrigin::Native,
            confidence: None,
        },
        header: None,
        words: Default::default(),
    }
}

#[cfg(test)]
fn fixture_spot(text: &str) -> Spot {
    let start = text.find("Fiction123").expect("夹具里的值") as u32;
    Spot {
        block: "fixture".into(),
        raw: "Fiction123".into(),
        span: Span {
            start,
            end: start + 10,
        },
        rule: "rule/a".into(),
        applied: false,
    }
}

/// 改了相邻行，旧判断照用；改了本行，就不能用。发出去的上下文同一个取法。
#[cfg(test)]
#[test]
fn llm_006_judgement_fingerprint_follows_only_the_line_of_the_hit() {
    let key = |text: &str| {
        let spot = fixture_spot(text);
        fingerprint(&fixture_block(text), &spot.raw, spot.span, &spot.rule).unwrap()
    };
    let base = key("上一行\n值 Fiction123 尾\n下一行");
    for same in [
        "换了内容、也更长的上一行\n值 Fiction123 尾\n下一行也换了",
        "值 Fiction123 尾",
        "甲\r\n值 Fiction123 尾\r\n",
        "甲\r值 Fiction123 尾\r乙",
    ] {
        assert_eq!(key(same), base, "{same:?}");
    }
    for changed in ["上一行\n新值 Fiction123 尾\n下一行", "值 Fiction123 尾巴"] {
        assert_ne!(key(changed), base, "{changed:?}");
    }
}

/// 靠旁边的行才命中的，送出去的那一段越过行界：改了 60 字节以内的相邻行，旧判断不能用。
#[cfg(test)]
#[test]
fn llm_006_judgement_fingerprint_follows_what_is_sent() {
    let words = super::ruleset::builtin_required_words();
    let near = clairmap_rules::engine::CONTEXTUAL_PASSWORD_RULE;
    let key = |rule: &str, text: &str| {
        let spot = fixture_spot(text);
        let mut block = fixture_block(text);
        block.words = Arc::clone(&words);
        fingerprint(&block, &spot.raw, spot.span, rule).unwrap()
    };
    let far = "x".repeat(60);
    let base = key(
        near,
        &format!("甲\n新的口令如下{far}\nFiction123\n结尾{far}"),
    );
    assert_eq!(
        key(
            near,
            &format!("乙乙\n旧的口令如下{far}\nFiction123\n结尾{far}乙")
        ),
        base,
        "没送出去的不影响"
    );
    let base = key(near, "交接\n新的口令如下\nFiction123\n结尾");
    for changed in [
        "移交\n新的口令如下\nFiction123\n结尾",
        "交接\n旧的口令如下\nFiction123\n结尾",
        "交接\n新的口令如下\nFiction123\n收尾",
        "交接\n新的口令如下\nFiction123 口令\n结尾",
    ] {
        assert_ne!(key(near, changed), base, "{changed:?}");
    }
    // 没有必需词的规则、本行就有必需词的命中，都不看相邻行。
    for (rule, line) in [("rule/a", "Fiction123"), (near, "口令 Fiction123")] {
        assert_eq!(key(rule, &format!("新的口令如下\n{line}")), key(rule, line));
    }
}

/// 修订 2 的指纹取自改动之前的程序，定值不能变，否则升级后认不出旧判断。
#[cfg(test)]
#[test]
fn llm_006_legacy_judgements_are_recognised_and_read_without_a_revision() {
    let key = |block: &ContextBlock| {
        let spot = fixture_spot(&block.block.text);
        legacy_fingerprint(block, &spot.raw, spot.span, &spot.rule).unwrap()
    };
    assert_eq!(
        key(&fixture_block("a Fiction123 z")),
        "258590fddad3faf5504daaab4e89ca9048f0f200ab1ffb6af38d08edf7a8c289"
    );
    let mut wide = fixture_block(&format!(
        "{}\n值 Fiction123 尾\r\n{}",
        "甲".repeat(40),
        "乙".repeat(40)
    ));
    wide.header = Some("列".into());
    assert_eq!(
        key(&wide),
        "2731f108f54b60ca352be2da19a1adc2c00566f894f0e693f227e008632f6077"
    );

    // 旧条目缺修订号，新条目带修订号；多出不认识的字段也能读。
    let read = |text: &str| Cache(serde_json::from_str(text).expect("读缓存"));
    let old = read(r#"{"k:m":{"task":"t","verdict":"true","stamp":1}}"#);
    assert!(old.has_legacy());
    assert_eq!(old.0["k:m"].revision, None);
    assert!(!serde_json::to_string(&old.0).unwrap().contains("revision"));
    let new = read(r#"{"k:m":{"task":"t","verdict":"true","stamp":1,"revision":3,"later":0}}"#);
    assert!(!new.has_legacy());

    // `extract status` 只看修订号的快查，和整份读的结论一样。
    let entry = |revision: &str| format!(r#"{{"task":"t","verdict":"true","stamp":1{revision}}}"#);
    let (old, new) = (entry(""), entry(r#","revision":3"#));
    let unused = entry(r#","hold":"unused""#);
    let blocked = entry(r#","hold":"blocked""#);
    let unchecked = entry(r#","hold":"unchecked""#);
    for (first, second, legacy) in [
        (&new, &new, None),
        (&old, &new, Some(Legacy::Open)),
        (&new, &old, Some(Legacy::Open)),
        (&new, &unused, None),
        (&unused, &blocked, Some(Legacy::Blocked)),
        (&unchecked, &blocked, Some(Legacy::Blocked)),
        (&unchecked, &unused, Some(Legacy::Unchecked)),
        (&blocked, &old, Some(Legacy::Open)),
    ] {
        let text = format!(r#"{{"a:m":{first},"b:m":{second}}}"#);
        assert_eq!(text_legacy(&text), legacy, "{text}");
        let stored = serde_json::to_string(&read(&text).0).unwrap();
        assert_eq!(text_legacy(&stored), legacy, "{stored}");
    }
    assert_eq!(text_legacy("{}"), None);
    // 写坏的只算这一份读不出来。
    let cut = &format!(r#"{{"a:m":{new},"b:m":{old}}}"#)[..60];
    for broken in ["[]", "", cut] {
        assert_eq!(text_legacy(broken), Some(Legacy::Unreadable), "{broken}");
        assert!(decode(broken).is_none());
    }
}

/// 两处旧指纹相同、新指纹不同时，只重判了一处，旧条目要留下。
#[cfg(test)]
#[test]
fn llm_006_legacy_judgement_stays_until_every_hit_has_a_new_one() {
    // 60 字节恰好取到行首和取在行中间，修订 2 看到的一样。
    let line = format!("{} Fiction123", "a".repeat(59));
    let texts = [format!("乙\n{line}"), format!("乙\na{line}")];
    let spots: Vec<_> = texts
        .iter()
        .enumerate()
        .map(|(n, text)| Spot {
            block: n.to_string(),
            ..fixture_spot(text)
        })
        .collect();
    let blocks: Blocks = texts
        .iter()
        .enumerate()
        .map(|(n, text)| (n.to_string(), fixture_block(text)))
        .collect();
    let old = |n: usize| {
        let spot = &spots[n];
        legacy_fingerprint(&blocks[&spot.block], &spot.raw, spot.span, &spot.rule).unwrap()
    };
    assert_eq!(old(0), old(1));
    let mut cache = Cache(BTreeMap::from([(
        format!("{}:m", old(0)),
        Entry {
            task: "old".into(),
            verdict: RelaxVerdict::True,
            stamp: 1,
            revision: None,
            hold: None,
        },
    )]));
    for n in 0..2 {
        assert!(cache.outdated(&blocks, &spots[n]) == Some(RelaxVerdict::True));
        let spot = &spots[n];
        cache.insert(
            &blocks[&spot.block],
            &spot.raw,
            spot.span,
            &spot.rule,
            (RelaxVerdict::False, "m", "new", 2),
        );
        cache.retire_legacy(&blocks, &spots);
        assert_eq!(cache.has_legacy(), n == 0);
        assert!(cache.outdated(&blocks, spot).is_none());
    }
    assert_eq!(cache.0.len(), 2);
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
        words: Default::default(),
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
