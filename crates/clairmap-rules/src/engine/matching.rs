//! 规则 → 草稿：对一个近邻单元里的块逐条跑规则（ADR-0039 D93 第 3–5 点、D101 第 2–3 点；裁决 V4、V5）。
//!
//! 一个单元分两遍：
//!
//! 1. 门控：每块用门控自动机扫一遍（键值块连键路径一起扫；文本里有全角字符时，归一后的文本也扫一遍），
//!    记下每条规则的字面量与必需词在不在块里；另外单独记“下一块开头 `max_len` 字节内有没有字面量”，
//!    给跨块的匹配用（后缀字面量可能整个落在下一块里）；
//! 2. 匹配：没有可用字面量的规则每块都跑，有字面量的规则只在字面量出现（且有必需词的规则还要必需词出现）的块上跑，
//!    键值规则只在键对得上的 `key_value` / `metadata` 块上跑；`qr_code` 块的文本照常跑正则与关键词，认得出的键值形态
//!    另拆成键值对走键值规则（[`super::qr`]）。正则跑在“本块 + 分隔符 + 下一块开头至多 `max_len` 字节”
//!    的拼接文本上，起点落在下一块的匹配留给下一块；时限按“块 × 规则”检查。
//!
//! 一次命中依次过 `max_len`、`exclude`、掩码、校验器，通过后产出草稿（[`Draft`]）：主提及、`nested` 的子提及、
//! `bind_siblings` 的同级键提及。草稿交给会话在单元里收尾（近邻作用域、裸端口绑定、降噪、规范化、去重）。

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::time::Instant;

use clairmap_contracts::common::Span;
use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::{AttributePair, EntityType, MentionPart};
use clairmap_contracts::rulepack::{RelaxLevel, Validator};
use regex_automata::Match;
use regex_automata::meta::{CapturesMatches, FindMatches};
use regex_automata::util::captures::Captures;
use sha2::{Digest, Sha256};

use super::compile::nested_rel_name;
use super::draft::{Draft, Role, ScopeChoice, bare_port, is_mask_char, is_maskable};
use super::gate::GateHits;
use super::normalize::{Normalized, has_fullwidth};
use super::prefilter::{ByteSet, present_bytes};
use super::qr::{self, QrPair};
use super::rule::{
    AttributeSource, CompiledKeyValue, CompiledKeywords, CompiledNested, CompiledRegex,
    CompiledRule, KEYWORD_SHARD_PATTERNS, Matcher, capture, capture_text, first_captures,
};
use super::session::FedBlock;
use super::util::{
    floor_char_boundary, key_last_segment, key_prefix, shannon_entropy, trimmed_span,
};
use super::xref::{AccountDescription, DescriptionSlot, account_class};
use super::{Compiled, ExtractError};
use crate::ids::mention_id;
use crate::validate;

pub(super) mod password_assignment;

/// 只打标签的规则的一次命中（会话按规则与标签去重后记成文档标签）。
#[derive(Clone)]
pub(crate) struct TagHit {
    pub rule: usize,
    pub span: Span,
    pub raw: String,
}

/// 单元里匹配阶段的计数（会话把它们并进 `ExtractStats`）。
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct RunStats {
    pub dropped_oversize: u64,
    pub dropped_invalid: u64,
}

/// 一次匹配落在哪里：主区间在哪一块、附加区间在哪一块、显示用的原文、交给校验与规范化的值。
pub(crate) struct Located {
    pub block: usize,
    pub span: Span,
    pub parts: Vec<MentionPart>,
    pub raw: String,
    pub value: String,
}

impl Located {
    /// `text` 是第 `k` 块的拼接文本，`cut` 是下一块文本在其中的起点（没有拼接时等于本块文本的长度）。
    /// 匹配 `start..end` 的起点不在第 `k` 块自己的文本里时返回 `None`（它属于下一块）。
    fn new(
        buffer: &[FedBlock],
        k: usize,
        text: &str,
        cut: usize,
        start: usize,
        end: usize,
    ) -> Option<Located> {
        let own = buffer[k].text.len();
        if start >= own {
            return None;
        }
        let main_end = end.min(own);
        let (raw, parts) = if end > cut {
            let part = MentionPart {
                block_id: buffer[k + 1].block_id.clone(),
                span: Span {
                    start: 0,
                    end: (end - cut) as u32,
                },
            };
            // 复合提及的原文是各段用制表符接起来的。
            (
                format!("{}\t{}", &text[start..own], &text[cut..end]),
                vec![part],
            )
        } else {
            (text[start..main_end].to_string(), Vec::new())
        };
        Some(Located {
            block: k,
            span: Span {
                start: start as u32,
                end: main_end as u32,
            },
            parts,
            raw,
            value: text[start..end].to_string(),
        })
    }
}

/// 放宽匹配单元暂存的草稿上限，也是单次关键词扫描的暂存命中上限。
const RELAXED_UNIT_DRAFTS_MAX: usize = 4096;

/// 一个近邻单元的匹配。
pub(crate) struct UnitRun<'a> {
    pub rs: &'a Compiled,
    /// 会话缓冲；`unit` 是其中的下标区间，`unit.end` 处（如果有）是下一单元的第一块，拼接时用。
    pub buffer: &'a [FedBlock],
    pub unit: Range<usize>,
    /// 只跑这些规则（样例与 `rule test`），这时不看 `enabled`。
    pub only: Option<&'a [bool]>,
    pub deadline: Option<Instant>,
    /// 放宽会话的单元临时上限；严格抽取、样例与 `rule test` 不改原有行为。
    pub relaxed: bool,
    pub truncated: bool,
    pub document_id: &'a str,
    pub drafts: Vec<Draft>,
    pub supplemental: Vec<Draft>,
    bare_rule: Option<usize>,
    password_starts: HashSet<(usize, usize)>,
    pub tag_hits: Vec<TagHit>,
    pub stats: RunStats,
    /// 现有凭据规则认出的区间，保留到补充写法核对结束。
    pub(crate) common_drafts: Vec<Draft>,
    prior_credentials: BTreeMap<usize, Vec<Range<usize>>>,
    collect_claims: bool,
    /// 最近一次拼接的文本：`(块下标, 拼接长度, 文本, 下一块的起点)`。
    join_cache: Option<(usize, usize, String, usize)>,
}

fn stitch_kind(kind: &BlockKind) -> bool {
    matches!(
        kind,
        BlockKind::Paragraph | BlockKind::TextLine | BlockKind::Code { .. }
    )
}

/// 两块拼接之间的分隔符：上一块的文本以换行结束、或两块在源文本里直接相接时没有分隔符，否则是一个换行。
fn separator(previous: &FedBlock, next: &FedBlock) -> &'static str {
    if previous.text.ends_with('\n') || previous.text.ends_with('\r') {
        return "";
    }
    if let (Some(before), Some(after)) = (&previous.source_span, &next.source_span)
        && before.end == after.start
    {
        return "";
    }
    "\n"
}

/// `whole_word`：词条自己以 ASCII 字母数字开头（结尾）时，前面（后面）不能紧跟 ASCII 单词字符。
fn whole_word(text: &str, start: usize, end: usize) -> bool {
    fn word_byte(byte: u8) -> bool {
        byte.is_ascii_alphanumeric() || byte == b'_'
    }
    let bytes = text.as_bytes();
    let term = &bytes[start..end];
    let left_ok = !term[0].is_ascii_alphanumeric() || start == 0 || !word_byte(bytes[start - 1]);
    let right_ok = !term[term.len() - 1].is_ascii_alphanumeric()
        || end == bytes.len()
        || !word_byte(bytes[end]);
    left_ok && right_ok
}

/// 校验器全部通过才算命中。
/// 口令里连着四个以上的掩码字符、前后还留着明文字符（`Op********7`）：是打了码的口令，只有部分值。
/// 整串都是掩码的（`********`）由降噪的占位符过滤器标示例值。
fn partly_masked_secret(value: &str) -> bool {
    let mut run = 0usize;
    let mut longest = 0usize;
    let mut visible = false;
    for c in value.chars() {
        if is_mask_char(c) {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
            visible = true;
        }
    }
    longest >= 4 && visible
}

fn validator_ok(validators: &[Validator], value: &str) -> bool {
    validators
        .iter()
        .all(|validator| validate::check(validator, value))
}

/// 键值匹配器的键对不对得上：`keys` 与 `key_pattern` 都填了时都要对上。
/// 对上时返回键路径正则的捕获（没有 `key_pattern` 时里面是 `None`）；对不上时返回 `None`。
fn key_matches(key_value: &CompiledKeyValue, key: &Key<'_>) -> Option<Option<Captures>> {
    if !key_value.keys.is_empty() && !key_value.keys.contains(&key.last) {
        return None;
    }
    Some(match &key_value.key_pattern {
        Some(regex) => Some(first_captures(regex, key.path)?),
        None => None,
    })
}

/// 同一块的键路径在各条键值规则之间共用末段，捕获仍以原始路径为准。
struct Key<'a> {
    path: &'a str,
    last: String,
}

#[derive(Default)]
struct CommonClaims {
    prior: BTreeMap<usize, Vec<Range<usize>>>,
    added: BTreeMap<(usize, usize), usize>,
}

impl<'a> Key<'a> {
    fn new(path: &'a str) -> Self {
        Self {
            path,
            last: key_last_segment(path).to_lowercase(),
        }
    }
}

/// 键路径正则的捕获组（区间相对 `key`，取文本也用 `key`：键路径不是块文本的一部分）。
fn key_groups<'a>(captures: Option<&'a Captures>, key: &'a str) -> Option<Groups<'a, 'a>> {
    captures.map(|captures| Groups::Captures {
        captures,
        text: key,
    })
}

/// 一次命里的捕获组：正则解出来的捕获组，或者“抽取值就是整条命中”时的整体区间（没有别的组可取）。
enum Groups<'a, 't> {
    Captures {
        captures: &'a Captures,
        text: &'t str,
    },
    Whole {
        text: &'a str,
        start: usize,
        end: usize,
        group: usize,
    },
}

impl Groups<'_, '_> {
    /// 某个组在这次命中里匹配到的文本；这个组没有参加（或没有这个组）时是 `None`。
    fn get(&self, group: usize) -> Option<&str> {
        match self {
            Groups::Captures { captures, text } => capture_text(captures, group, text),
            Groups::Whole {
                text,
                start,
                end,
                group: whole,
            } => (group == *whole).then(|| &text[*start..*end]),
        }
    }
}

/// 正则的命中：解了捕获组的，或者只要整条命中区间的（抽取值就是整条命中时）。
enum RegexHits<'r, 't> {
    Captures(CapturesMatches<'r, 't>),
    Whole(FindMatches<'r, 't>),
}

impl<'r, 't> Iterator for RegexHits<'r, 't> {
    type Item = (Match, Option<Captures>);

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            RegexHits::Captures(hits) => hits.next().map(|captures| {
                let overall = capture(&captures, 0).expect("第 0 组是整个匹配");
                (overall, Some(captures))
            }),
            RegexHits::Whole(hits) => hits.next().map(|overall| (overall, None)),
        }
    }
}

/// 属性值：静态值，或捕获组在这次命中里匹配到的文本（空的不算）。
fn attribute_value(
    source: &AttributeSource,
    value_captures: Option<&Groups<'_, '_>>,
    key_captures: Option<&Groups<'_, '_>>,
) -> Option<String> {
    let (captures, group) = match source {
        AttributeSource::Static(value) => return Some(value.clone()),
        AttributeSource::Group {
            value: Some(group), ..
        } => (value_captures, *group),
        AttributeSource::Group {
            key: Some(group), ..
        } => (key_captures, *group),
        AttributeSource::Group {
            value: None,
            key: None,
        } => return None,
    };
    let text = captures?.get(group)?;
    (!text.is_empty()).then(|| text.to_string())
}

/// 同级键绑定的组号：父块 ID（没有父块时是文档 ID）与键路径前缀的哈希，取 SHA-256 的前 32 位十六进制。
/// 前缀按 ASCII 小写算，与同级键的查找一样不分大小写。
pub(super) fn bind_group_id(document_id: &str, parent_id: Option<&str>, prefix: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(b"clairmap.rules/bind_group\0");
    hash.update(parent_id.unwrap_or(document_id).as_bytes());
    hash.update(b"\0");
    hash.update(prefix.to_ascii_lowercase().as_bytes());
    let digest: [u8; 32] = hash.finalize().into();
    hex_16(&digest[..16])
}

/// 字节的小写十六进制（每字节两个字符）。
fn hex_16(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[usize::from(byte >> 4)] as char);
        out.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    out
}

fn push_attribute(list: &mut Vec<AttributePair>, name: &str, value: &str) {
    if !list.iter().any(|attribute| attribute.name == name) {
        list.push(AttributePair {
            name: name.to_string(),
            value: value.to_string(),
        });
    }
}

fn merge_claims(by_block: &mut BTreeMap<usize, Vec<Range<usize>>>) {
    for ranges in by_block.values_mut() {
        ranges.sort_unstable_by_key(|r| r.start);
        let mut merged: Vec<Range<usize>> = Vec::new();
        for range in ranges.drain(..) {
            if let Some(last) = merged.last_mut()
                && last.end > range.start
            {
                last.end = last.end.max(range.end);
            } else {
                merged.push(range);
            }
        }
        *ranges = merged;
    }
}

impl<'a> UnitRun<'a> {
    pub(crate) fn new(rs: &'a Compiled, buffer: &'a [FedBlock], unit: Range<usize>) -> Self {
        Self {
            rs,
            buffer,
            unit,
            only: None,
            deadline: None,
            relaxed: false,
            truncated: false,
            document_id: "",
            drafts: Vec::new(),
            supplemental: Vec::new(),
            bare_rule: rs.rule_by_reference(password_assignment::UNQUOTED_PASSWORD_RULE),
            password_starts: HashSet::new(),
            common_drafts: Vec::new(),
            prior_credentials: BTreeMap::new(),
            collect_claims: false,
            tag_hits: Vec::new(),
            stats: RunStats::default(),
            join_cache: None,
        }
    }

    fn check_deadline(&self) -> Result<(), ExtractError> {
        match self.deadline {
            Some(deadline) if Instant::now() >= deadline => Err(ExtractError::Timeout),
            _ => Ok(()),
        }
    }

    /// 限制放宽会话中尚未去重的临时草稿，并在单个匹配器连续产出命中时查时限。
    fn relaxed_limit(&mut self, count: usize) -> Result<bool, ExtractError> {
        if self.relaxed {
            self.check_deadline()?;
            if count >= RELAXED_UNIT_DRAFTS_MAX {
                self.truncated = true;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// 这条规则的必需部分在块里都有字节出现（没有必需部分的规则恒为真）。
    fn mandatory_present(&self, rule: usize, present: &ByteSet) -> bool {
        match &self.rs.rules[rule].matcher {
            Matcher::Regex(regex) => regex.mandatory.iter().all(|part| part.intersects(present)),
            _ => true,
        }
    }

    /// 这条规则现在跑不跑：指定了范围就看范围，否则看它是否启用。
    fn selected(&self, rule: usize) -> bool {
        !self.truncated
            && match self.only {
                Some(only) => only[rule],
                None => self.rs.rules[rule].enabled,
            }
    }

    /// 第 `k` 块能不能和缓冲里的下一块拼接：同一父块、都是段落 / 文本行 / 代码块。
    fn stitchable(&self, k: usize) -> bool {
        let Some(next) = self.buffer.get(k + 1) else {
            return false;
        };
        let block = &self.buffer[k];
        // 放宽规则只在一个 IR 块内找原文，防止块边界合成一条待判断线索。
        self.rs.level == RelaxLevel::L0
            && block.parent_seq == next.parent_seq
            && stitch_kind(&block.kind)
            && stitch_kind(&next.kind)
    }

    /// 第 `k` 块的拼接文本、下一块文本在其中的起点、本块自己文本的长度。
    /// 拼接过的文本从缓存里取出来用（不再复制一份），用完由 [`Self::cache_joined`] 放回去。
    fn joined(&mut self, k: usize, stitch_len: usize) -> (Cow<'a, str>, usize, usize) {
        let buffer = self.buffer;
        let block = &buffer[k];
        let own = block.text.len();
        if let Some((cached_k, cached_len, text, cut)) = self.join_cache.take()
            && cached_k == k
            && cached_len == stitch_len
        {
            return (Cow::Owned(text), cut, own);
        }
        let Some(next) = buffer
            .get(k + 1)
            .filter(|_| self.stitchable(k))
            .filter(|next| !next.text.is_empty())
        else {
            return (Cow::Borrowed(&block.text), own, own);
        };
        let separator = separator(block, next);
        let limit = floor_char_boundary(&next.text, stitch_len.min(next.text.len()));
        let mut joined = String::with_capacity(own + separator.len() + limit);
        joined.push_str(&block.text);
        joined.push_str(separator);
        joined.push_str(&next.text[..limit]);
        let cut = own + separator.len();
        (Cow::Owned(joined), cut, own)
    }

    /// 把用完的拼接文本放回缓存（同一块、同一拼接长度的下一条规则直接用）。
    fn cache_joined(&mut self, k: usize, stitch_len: usize, text: Cow<'a, str>, cut: usize) {
        if let Cow::Owned(text) = text {
            self.join_cache = Some((k, stitch_len, text, cut));
        }
    }

    /// 跑完这个单元。
    pub(crate) fn run(mut self) -> Result<Self, ExtractError> {
        let start = self.unit.start;
        let end = self.unit.end;
        // 第一遍：门控。`full` 是每块自己（键值块连键路径）的命中，`head` 是每块开头 `max_len` 字节内的命中，
        // 多算下一单元的第一块，给本单元最后一块的跨块匹配用。
        let mut full: Vec<GateHits> = Vec::with_capacity(end - start);
        let mut head: Vec<GateHits> = Vec::with_capacity(end - start + 1);
        if let Some(gate) = &self.rs.gate {
            let rs = self.rs;
            for k in start..=end {
                if self.relaxed {
                    self.check_deadline()?;
                }
                let Some(block) = self.buffer.get(k) else {
                    break;
                };
                let mut hits = rs.new_hits();
                let mut head_hits = rs.new_hits();
                if k == end {
                    if rs.level != RelaxLevel::L0 {
                        break;
                    }
                    // 下一单元的第一块：只要它开头部分的命中。
                    let head_len =
                        floor_char_boundary(&block.text, rs.max_stitch.min(block.text.len()));
                    gate.scan_with_head(
                        &block.text.as_bytes()[..head_len],
                        &mut hits,
                        &mut head_hits,
                        |rule| rs.stitch_len(rule),
                    );
                } else {
                    match &block.key {
                        // 键值块连键路径一起扫：位置偏移了，开头的位单独扫一遍。
                        Some(key) => {
                            let ctx = format!("{key}={}", block.text);
                            gate.scan(ctx.as_bytes(), &mut hits);
                            let head_len = floor_char_boundary(
                                &block.text,
                                rs.max_stitch.min(block.text.len()),
                            );
                            gate.scan_with_head(
                                &block.text.as_bytes()[..head_len],
                                &mut GateHits::new(rs.rules.len()),
                                &mut head_hits,
                                |rule| rs.stitch_len(rule),
                            );
                        }
                        None => gate.scan_with_head(
                            block.text.as_bytes(),
                            &mut hits,
                            &mut head_hits,
                            |rule| rs.stitch_len(rule),
                        ),
                    }
                    // 关键词规则在归一后的文本上匹配，门控也要扫一遍归一后的文本。
                    if rs.has_keywords && has_fullwidth(&block.text) {
                        let normalized = Normalized::new(&block.text);
                        gate.scan(normalized.text.as_bytes(), &mut hits);
                    }
                }
                head.push(head_hits);
                if k == end {
                    break;
                }
                full.push(hits);
            }
        }
        let bare = self.bare_rule.filter(|&rule| self.selected(rule));
        self.bare_rule = bare;
        let mut bare_blocks = Vec::new();
        let needs_normalized = self.rs.has_keywords;
        self.collect_claims = self.rs.common_forms.iter().any(|&(index, _)| {
            self.selected(index)
                && (full.is_empty()
                    || matches!(self.rs.rules[index].gate, super::rule::RuleGate::None)
                    || full.iter().any(|hits| hits.literal_hit(index)))
        });

        // 第二遍：逐块跑规则。
        for k in start..end {
            if self.truncated {
                break;
            }
            if self.relaxed {
                self.check_deadline()?;
            }
            let block = &self.buffer[k];
            let (ctx_text, shift): (Cow<'_, str>, usize) = match &block.key {
                Some(key) => (Cow::Owned(format!("{key}={}", block.text)), key.len() + 1),
                None => (Cow::Borrowed(block.text.as_str()), 0),
            };
            let normalized = (needs_normalized && has_fullwidth(&block.text))
                .then(|| Normalized::new(&block.text));
            // 没有门控的正则规则过预筛：块（连同按最长拼接长度接上的下一块开头）里缺了某条规则的必需部分的字节，
            // 这条规则就不可能命中，不跑。字节出现与否对文本只增不减，看最长的一份就够；指定了规则范围（样例、rule test）时不筛。
            // 规则照 `always` 的顺序跑。
            let present = (!self.rs.ungated_rules.is_empty() && self.only.is_none()).then(|| {
                let mut present = present_bytes(block.text.as_bytes());
                if self.stitchable(k)
                    && let Some(next) = self.buffer.get(k + 1)
                {
                    let head_len =
                        floor_char_boundary(&next.text, self.rs.max_stitch.min(next.text.len()));
                    present.union_with(&present_bytes(&next.text.as_bytes()[..head_len]));
                }
                present
            });
            for &rule in &self.rs.always {
                if self.selected(rule)
                    && present
                        .as_ref()
                        .is_none_or(|present| self.mandatory_present(rule, present))
                {
                    if Some(rule) == bare {
                        bare_blocks.push(k);
                    } else {
                        self.run_rule(rule, k, &ctx_text, shift, normalized.as_ref())?;
                    }
                }
            }
            if !self.rs.gated.is_empty() {
                let index = k - start;
                let here = &full[index];
                let next = if self.stitchable(k) {
                    head.get(index + 1)
                } else {
                    None
                };
                if here.any_literal_hit() || next.is_some_and(GateHits::any_literal_hit) {
                    for &rule in &self.rs.gated {
                        if !self.selected(rule) {
                            continue;
                        }
                        if !(here.literal_hit(rule)
                            || next.is_some_and(|hits| hits.literal_hit(rule)))
                        {
                            continue;
                        }
                        let required = self.rs.rules[rule]
                            .context
                            .as_ref()
                            .is_some_and(|context| context.required > 0);
                        if required && !here.required_hit(rule) {
                            continue;
                        }
                        if Some(rule) == bare {
                            bare_blocks.push(k);
                        } else {
                            self.run_rule(rule, k, &ctx_text, shift, normalized.as_ref())?;
                        }
                    }
                }
            }
            if block.password_continuation
                && let Some(rule) = self.rs.rule_by_reference(super::CONTEXTUAL_PASSWORD_RULE)
                && self.selected(rule)
            {
                self.run_rule(rule, k, &ctx_text, shift, normalized.as_ref())?;
            }
            if block.key.is_some() || block.field.as_ref().and_then(|field| field.key()).is_some() {
                let keys: Vec<_> = block
                    .key
                    .as_deref()
                    .into_iter()
                    .chain(block.field.iter().flat_map(|field| field.keys()))
                    .chain(block.config.iter().flat_map(|field| field.keys()))
                    .map(Key::new)
                    .collect();
                for &rule in &self.rs.key_value {
                    if self.selected(rule) {
                        self.run_key_value(rule, k, &keys, &ctx_text, shift)?;
                    }
                }
            } else if !self.rs.key_value.is_empty() && matches!(block.kind, BlockKind::QrCode) {
                // 二维码内容认得出的键值形态（WIFI、MECARD、vCard、otpauth）拆成键值对走键值规则（D98 第 6 点）；
                // 它的文本本身已经按普通块跑过正则与关键词。
                for pair in qr::split(&block.text) {
                    let key = Key::new(&pair.key);
                    for &rule in &self.rs.key_value {
                        if self.selected(rule) {
                            self.run_key_value_pair(rule, k, &pair, &key)?;
                        }
                    }
                }
            }
        }
        let run_common = std::mem::take(&mut self.collect_claims);
        let old_count = self.drafts.len();
        if let Some(index) = bare {
            for k in bare_blocks {
                let text = &self.buffer[k].text;
                self.run_rule(index, k, text, 0, None)?;
            }
        }
        self.supplemental = self.drafts.split_off(old_count);
        if run_common && !self.truncated {
            let old = self.drafts.len();
            self.run_common_forms(&full)?;
            self.common_drafts = self.drafts.split_off(old);
        }
        Ok(self)
    }

    /// 补充写法靠现有规则认过的区间避让，早于收尾的降噪、归一化与去重。
    fn run_common_forms(&mut self, full: &[GateHits]) -> Result<(), ExtractError> {
        let mut claims = None;
        for k in self.unit.clone() {
            let block = &self.buffer[k];
            let previous = k
                .checked_sub(1)
                .and_then(|i| self.buffer.get(i))
                .filter(|previous| {
                    previous.parent_seq == block.parent_seq
                        && previous.seq.checked_add(1) == Some(block.seq)
                });
            for &(index, form) in &self.rs.common_forms {
                if !self.selected(index) {
                    continue;
                }
                let rule = &self.rs.rules[index];
                let Matcher::Regex(regex) = &rule.matcher else {
                    continue;
                };
                let allow_previous = matches!(block.kind, BlockKind::KeyValue { .. });
                let former = previous.filter(|_| allow_previous).and_then(|previous| {
                    let previous = if matches!(previous.kind, BlockKind::Paragraph) {
                        k.checked_sub(2)
                            .and_then(|i| self.buffer.get(i))
                            .filter(|name| {
                                name.parent_seq == previous.parent_seq
                                    && name.seq.checked_add(1) == Some(previous.seq)
                                    && name.source_line == previous.source_line
                                    // YAML 解析器为行尾注释保留源码位置，正文不带井号。
                                    && (previous.text.trim_start().starts_with('#')
                                        || (previous.source_line_end.is_none_or(|end| {
                                            Some(end) == previous.source_line
                                        }) && name.source_span.zip(previous.source_span).is_some_and(
                                            |(scalar, comment)| scalar.end < comment.start,
                                        )))
                            })
                            .unwrap_or(previous)
                    } else {
                        previous
                    };
                    form.structured(block, previous)
                });
                if let Some(hit) = former {
                    let claims = claims.get_or_insert_with(|| self.common_claims());
                    self.accept_common_once(rule, k, hit.value.start, hit, claims)?;
                }
                if matches!(rule.gate, super::rule::RuleGate::Literals)
                    && full
                        .get(k - self.unit.start)
                        .is_some_and(|hits| !hits.literal_hit(index))
                {
                    continue;
                }
                for anchor in regex.regex.find_iter(&block.text) {
                    self.check_deadline()?;
                    let Some(hit) = form.read(
                        &block.text,
                        anchor.start()..anchor.end(),
                        previous
                            .filter(|previous| {
                                stitch_kind(&previous.kind) && stitch_kind(&block.kind)
                            })
                            .and_then(|previous| previous.text.lines().next_back()),
                    ) else {
                        continue;
                    };
                    let claims = claims.get_or_insert_with(|| self.common_claims());
                    self.accept_common_once(rule, k, anchor.start(), hit, claims)?;
                }
            }
        }
        Ok(())
    }

    fn common_claims(&mut self) -> CommonClaims {
        let mut claims = CommonClaims {
            prior: std::mem::take(&mut self.prior_credentials),
            ..CommonClaims::default()
        };
        for draft in &self.drafts {
            let start = draft.span.start as usize;
            let end = draft.span.end as usize;
            match draft.entity_type {
                EntityType::Credential | EntityType::PasswordHash => {
                    claims
                        .prior
                        .entry(draft.block)
                        .or_default()
                        .push(start..end);
                }
                _ => {}
            }
        }
        merge_claims(&mut claims.prior);
        claims
    }

    fn accept_common_once(
        &mut self,
        rule: &CompiledRule,
        k: usize,
        label: usize,
        hit: super::common_forms::Hit,
        claims: &mut CommonClaims,
    ) -> Result<(), ExtractError> {
        let block = &self.buffer[k];
        if block.continues_line && hit.value.end == block.text.len() {
            return Ok(());
        }
        if claims.prior.get(&k).is_some_and(|ranges| {
            let i = ranges.partition_point(|r| r.end <= label);
            ranges.get(i).is_some_and(|r| r.start < hit.value.end)
        }) || claims
            .added
            .range((k, 0)..(k, hit.value.end))
            .next_back()
            .is_some_and(|(_, end)| *end > hit.value.start)
        {
            return Ok(());
        }
        claims.added.insert((k, hit.value.start), hit.value.end);
        self.accept_common(rule, k, hit)
    }

    fn accept_common(
        &mut self,
        rule: &CompiledRule,
        k: usize,
        hit: super::common_forms::Hit,
    ) -> Result<(), ExtractError> {
        let block = &self.buffer[k];
        let Some(located) = Located::new(
            self.buffer,
            k,
            &block.text,
            block.text.len(),
            hit.value.start,
            hit.value.end,
        ) else {
            return Ok(());
        };
        let before = self.drafts.len();
        self.accept(
            rule,
            located,
            rule.base_confidence(),
            None,
            None,
            &[AttributePair {
                name: "credential_kind".into(),
                value: hit.subtype.into(),
            }],
            Vec::new(),
        )?;
        if let Some(draft) = self.drafts.get_mut(before) {
            draft.common_record = true;
        }
        Ok(())
    }

    fn run_rule(
        &mut self,
        index: usize,
        k: usize,
        ctx_text: &str,
        shift: usize,
        normalized: Option<&Normalized>,
    ) -> Result<(), ExtractError> {
        self.check_deadline()?;
        let rs = self.rs;
        let rule = &rs.rules[index];
        match &rule.matcher {
            Matcher::Regex(regex) => self.run_regex(rule, regex, k, ctx_text, shift),
            Matcher::Keywords(keywords) => {
                self.run_keywords(rule, keywords, k, ctx_text, shift, normalized)
            }
            Matcher::KeyValue(_) | Matcher::Yara(_) => Ok(()),
        }
    }

    fn run_regex(
        &mut self,
        rule: &CompiledRule,
        regex: &CompiledRegex,
        k: usize,
        ctx_text: &str,
        shift: usize,
    ) -> Result<(), ExtractError> {
        if Some(rule.index) == self.bare_rule {
            let text = &self.buffer[k].text;
            return self.run_regex_on(
                rule,
                regex,
                k,
                ctx_text,
                shift,
                text,
                text.len(),
                text.len(),
            );
        }
        let (text, cut, own) = self.joined(k, rule.max_len);
        let result = self.run_regex_on(rule, regex, k, ctx_text, shift, &text, cut, own);
        self.cache_joined(k, rule.max_len, text, cut);
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn run_regex_on(
        &mut self,
        rule: &CompiledRule,
        regex: &CompiledRegex,
        k: usize,
        ctx_text: &str,
        shift: usize,
        text: &str,
        cut: usize,
        own: usize,
    ) -> Result<(), ExtractError> {
        let base = rule.base_confidence();
        let value_group = regex.value_group.unwrap_or(0);
        // 抽取值就是整条命中、又没有嵌套与来自捕获组的属性时，只找整条命中，不解捕获组。
        let hits = if rule.whole_value_only() {
            RegexHits::Whole(regex.regex.find_iter(text))
        } else {
            RegexHits::Captures(regex.regex.captures_iter(text))
        };
        let bare = Some(rule.index) == self.bare_rule;
        let block = &self.buffer[k];
        let continued = bare
            && self.stitchable(k)
            && !text.ends_with(['\r', '\n'])
            && !self.buffer[k + 1].text.starts_with(['\r', '\n'])
            && !self.buffer[k + 1].text.is_empty()
            && separator(block, &self.buffer[k + 1]).is_empty();
        for (index, (overall, captures)) in hits.enumerate() {
            if bare && index % 256 == 0 {
                self.check_deadline()?;
            }
            if overall.start() >= cut || self.relaxed_limit(self.drafts.len())? {
                break;
            }
            let groups = captures.as_ref().map_or(
                Groups::Whole {
                    text,
                    start: overall.start(),
                    end: overall.end(),
                    group: value_group,
                },
                |captures| Groups::Captures { captures, text },
            );
            // 抽取值组是空的（可选组没有参与）时取整个匹配；抽取值整个落在下一块的留给下一块。
            let mut value = match captures
                .as_ref()
                .and_then(|captures| capture(captures, value_group))
            {
                Some(group) if !group.is_empty() => group,
                _ => overall,
            };
            if value.start() >= cut {
                break;
            }
            if bare {
                if self.password_starts.contains(&(k, value.start())) {
                    continue;
                }
                let Some(end) =
                    password_assignment::value_end_for_match(text, value.start(), &block.kind)
                else {
                    continue;
                };
                // 值或单、双引号正好顶到切口时，本块不足以判定右边界。
                if continued && (end == own || matches!(&text[end..], "\"" | "'")) {
                    continue;
                }
                value = Match::new(value.pattern(), value.start()..end);
            } else if self.bare_rule.is_some() {
                self.record_password_start(
                    rule.produces,
                    &rule.attributes,
                    Some(&groups),
                    None,
                    k,
                    value.start(),
                );
                for nested in &rule.nested {
                    if let Some(group) = captures.as_ref().and_then(|c| capture(c, nested.group)) {
                        self.record_password_start(
                            Some(nested.entity_type),
                            &nested.attributes,
                            Some(&groups),
                            None,
                            k,
                            group.start(),
                        );
                    }
                }
            }
            let Some(located) = Located::new(self.buffer, k, text, cut, value.start(), value.end())
            else {
                continue;
            };
            let mut confidence = base;
            if let Some(context) = &rule.context {
                let (required_ok, keyword_hit) = context.check(
                    ctx_text,
                    value.start() + shift,
                    value.end() + shift,
                    own + shift,
                );
                let continued = rule.reference == super::CONTEXTUAL_PASSWORD_RULE
                    && self.buffer[k].password_continuation
                    && super::util::enumerated_password_tail(&self.buffer[k].text)
                        == Some(located.raw.as_str());
                if !required_ok && !continued {
                    continue;
                }
                if keyword_hit {
                    confidence += context.weight;
                }
            }
            let mut children = Vec::new();
            for nested in &rule.nested {
                let Some(group) = captures
                    .as_ref()
                    .and_then(|captures| capture(captures, nested.group))
                    .filter(|group| !group.is_empty())
                else {
                    continue;
                };
                if let Some(located) =
                    Located::new(self.buffer, k, text, cut, group.start(), group.end())
                {
                    children.push((nested, located));
                }
            }
            self.accept(
                rule,
                located,
                confidence,
                Some(&groups),
                None,
                &[],
                children,
            )?;
        }
        Ok(())
    }

    fn run_keywords(
        &mut self,
        rule: &CompiledRule,
        keywords: &CompiledKeywords,
        k: usize,
        ctx_text: &str,
        shift: usize,
        normalized: Option<&Normalized>,
    ) -> Result<(), ExtractError> {
        let block = &self.buffer[k];
        let (haystack, map): (&str, Option<&Normalized>) = match normalized {
            Some(normalized) => (&normalized.text, Some(normalized)),
            None => (&block.text, None),
        };
        let base = rule.base_confidence();
        let mut hits: Vec<(usize, usize, usize)> = Vec::new();
        'shards: for (shard, ac) in keywords.shards.iter().enumerate() {
            if self.relaxed {
                self.check_deadline()?;
            }
            for hit in ac.find_iter(haystack) {
                if self.relaxed_limit(hits.len())? {
                    break 'shards;
                }
                hits.push((
                    hit.start(),
                    hit.end(),
                    shard * KEYWORD_SHARD_PATTERNS + hit.pattern().as_usize(),
                ));
            }
        }
        // 多片时归并成最左最长：按起点升序、同起点长者优先，跳过与上一条已接受的重叠的。
        let merged;
        let hits: &[(usize, usize, usize)] = if keywords.shards.len() > 1 {
            hits.sort_unstable_by_key(|(start, end, _)| (*start, std::cmp::Reverse(*end)));
            let mut kept = Vec::with_capacity(hits.len());
            let mut accepted_until = 0;
            for &(start, end, pattern) in &hits {
                if start < accepted_until {
                    continue;
                }
                accepted_until = end;
                kept.push((start, end, pattern));
            }
            merged = kept;
            &merged
        } else {
            &hits
        };
        for &(start, end, pattern) in hits {
            if self.relaxed_limit(self.drafts.len())? {
                break;
            }
            if keywords.whole_word && !whole_word(haystack, start, end) {
                continue;
            }
            let (start, end) = match map {
                Some(normalized) => (normalized.original(start), normalized.original(end)),
                None => (start, end),
            };
            let Some(located) =
                Located::new(self.buffer, k, &block.text, block.text.len(), start, end)
            else {
                continue;
            };
            let mut confidence = base;
            if let Some(context) = &rule.context {
                let (required_ok, keyword_hit) = context.check(
                    ctx_text,
                    start + shift,
                    end + shift,
                    block.text.len() + shift,
                );
                if !required_ok {
                    continue;
                }
                if keyword_hit {
                    confidence += context.weight;
                }
            }
            let extra = &keywords.entry_attributes[pattern];
            self.accept(rule, located, confidence, None, None, extra, Vec::new())?;
        }
        Ok(())
    }

    /// 键值规则在 `key_value` / `metadata` 块上的一次匹配：键路径是块的键，值是整块文本
    /// （写了 `value_pattern` 时是它在块文本上的捕获）。
    fn run_key_value(
        &mut self,
        index: usize,
        k: usize,
        keys: &[Key<'_>],
        ctx_text: &str,
        shift: usize,
    ) -> Result<(), ExtractError> {
        self.check_deadline()?;
        let rs = self.rs;
        let rule = &rs.rules[index];
        let Matcher::KeyValue(key_value) = &rule.matcher else {
            return Ok(());
        };
        let block = &self.buffer[k];
        let Some((key, key_captures)) = keys
            .iter()
            .find_map(|key| Some((key.path, key_matches(key_value, key)?)))
        else {
            return Ok(());
        };
        // 结构标签只供键值匹配及其上下文使用。正文匹配始终读取原块。
        let field_context = (block.key.as_deref() != Some(key) && rule.context.is_some())
            .then(|| format!("{key}={}", block.text));
        let (ctx_text, shift) = match &field_context {
            Some(context) => (context.as_str(), key.len() + 1),
            None => (ctx_text, shift),
        };
        let base = rule.base_confidence();
        let key_groups = key_groups(key_captures.as_ref(), key);
        match &key_value.value_pattern {
            None => {
                let Some(span) = trimmed_span(&block.text) else {
                    return Ok(());
                };
                let value = block.text[span.start as usize..span.end as usize].to_string();
                let located = Located {
                    block: k,
                    span,
                    parts: Vec::new(),
                    raw: value.clone(),
                    value,
                };
                if self.bare_rule.is_some() {
                    self.record_password_start(
                        rule.produces,
                        &rule.attributes,
                        None,
                        key_groups.as_ref(),
                        k,
                        span.start as usize,
                    );
                }
                let Some(confidence) = self.key_value_confidence(
                    rule,
                    ctx_text,
                    shift + span.start as usize,
                    shift + span.end as usize,
                    shift + block.text.len(),
                    base,
                ) else {
                    return Ok(());
                };
                self.accept(
                    rule,
                    located,
                    confidence,
                    None,
                    key_groups.as_ref(),
                    &[],
                    Vec::new(),
                )
            }
            Some(value_regex) => {
                let (value_text, offset) = if block.field.is_some() {
                    let trimmed_start = block.text.trim_start();
                    (
                        trimmed_start.trim_end(),
                        block.text.len() - trimmed_start.len(),
                    )
                } else {
                    (block.text.as_str(), 0)
                };
                for captures in value_regex
                    .regex
                    .captures_iter(regex_automata::Input::new(value_text))
                {
                    if self.relaxed_limit(self.drafts.len())? {
                        break;
                    }
                    let overall = capture(&captures, 0).expect("第 0 组是整个匹配");
                    let group = value_regex.value_group.unwrap_or(0);
                    let value = match capture(&captures, group) {
                        Some(group) if !group.is_empty() => group,
                        _ => overall,
                    };
                    let Some(located) = Located::new(
                        self.buffer,
                        k,
                        &block.text,
                        block.text.len(),
                        offset + value.start(),
                        offset + value.end(),
                    ) else {
                        continue;
                    };
                    let groups = Groups::Captures {
                        captures: &captures,
                        text: value_text,
                    };
                    if self.bare_rule.is_some() {
                        self.record_password_start(
                            rule.produces,
                            &rule.attributes,
                            Some(&groups),
                            key_groups.as_ref(),
                            k,
                            offset + value.start(),
                        );
                    }
                    let Some(confidence) = self.key_value_confidence(
                        rule,
                        ctx_text,
                        shift + offset + value.start(),
                        shift + offset + value.end(),
                        shift + block.text.len(),
                        base,
                    ) else {
                        continue;
                    };

                    self.accept(
                        rule,
                        located,
                        confidence,
                        Some(&groups),
                        key_groups.as_ref(),
                        &[],
                        Vec::new(),
                    )?;
                }
                Ok(())
            }
        }
    }

    /// 键值规则在二维码内容拆出的一对键值上的一次匹配（[`super::qr`]；D98 第 6 点）：键路径是 `<形态>.<键>`，
    /// 提及的区间是这一对的值在块文本里的原文（转义写法原样），交给排除、校验与规范化的是去掉转义之后的值；
    /// `value_pattern` 对去掉转义的值匹配，抽取值是它的捕获组，区间仍是整对值的原文。上下文窗口就是二维码的整段内容。
    fn run_key_value_pair(
        &mut self,
        index: usize,
        k: usize,
        pair: &QrPair,
        key: &Key<'_>,
    ) -> Result<(), ExtractError> {
        self.check_deadline()?;
        let rs = self.rs;
        let rule = &rs.rules[index];
        let Matcher::KeyValue(key_value) = &rule.matcher else {
            return Ok(());
        };
        let Some(key_captures) = key_matches(key_value, key) else {
            return Ok(());
        };
        let block = &self.buffer[k];
        let raw = &block.text[pair.span.clone()];
        let span = Span {
            start: pair.span.start as u32,
            end: pair.span.end as u32,
        };
        let Some(confidence) = self.key_value_confidence(
            rule,
            &block.text,
            pair.span.start,
            pair.span.end,
            block.text.len(),
            rule.base_confidence(),
        ) else {
            return Ok(());
        };
        let key_groups = key_groups(key_captures.as_ref(), &pair.key);
        match &key_value.value_pattern {
            None => {
                let located = Located {
                    block: k,
                    span,
                    parts: Vec::new(),
                    raw: raw.to_string(),
                    value: pair.value.clone(),
                };
                self.accept(
                    rule,
                    located,
                    confidence,
                    None,
                    key_groups.as_ref(),
                    &[],
                    Vec::new(),
                )
            }
            Some(value_regex) => {
                let text = &pair.value;
                for captures in value_regex
                    .regex
                    .captures_iter(regex_automata::Input::new(text))
                {
                    if self.relaxed_limit(self.drafts.len())? {
                        break;
                    }
                    let overall = capture(&captures, 0).expect("第 0 组是整个匹配");
                    let group = value_regex.value_group.unwrap_or(0);
                    let value = match capture(&captures, group) {
                        Some(group) if !group.is_empty() => &text[group.start()..group.end()],
                        _ => &text[overall.start()..overall.end()],
                    };
                    let located = Located {
                        block: k,
                        span,
                        parts: Vec::new(),
                        raw: raw.to_string(),
                        value: value.to_string(),
                    };
                    let groups = Groups::Captures {
                        captures: &captures,
                        text,
                    };
                    self.accept(
                        rule,
                        located,
                        confidence,
                        Some(&groups),
                        key_groups.as_ref(),
                        &[],
                        Vec::new(),
                    )?;
                }
                Ok(())
            }
        }
    }

    /// 键值命中的上下文（必需词与加权词）：必需词不满足时没有置信度（不产出），否则是加权之后的置信度。
    /// `start`、`end`、`limit` 都在 `ctx_text` 里。
    fn key_value_confidence(
        &self,
        rule: &CompiledRule,
        ctx_text: &str,
        start: usize,
        end: usize,
        limit: usize,
        base: f32,
    ) -> Option<f32> {
        let Some(context) = rule.context.as_ref() else {
            return Some(base);
        };
        let (required_ok, keyword_hit) = context.check(ctx_text, start, end, limit);
        required_ok.then_some(if keyword_hit {
            base + context.weight
        } else {
            base
        })
    }

    /// 原有口令规则的捕获先登记；上下文、排除与后续收尾都不能撤掉这个占位。
    fn record_password_start(
        &mut self,
        kind: Option<EntityType>,
        attributes: &[super::rule::CompiledAttribute],
        captures: Option<&Groups<'_, '_>>,
        key: Option<&Groups<'_, '_>>,
        block: usize,
        start: usize,
    ) {
        if kind == Some(EntityType::Credential)
            && attributes.iter().any(|attr| {
                attr.name == "credential_kind"
                    && match &attr.source {
                        AttributeSource::Static(value) => value == "password",
                        group => attribute_value(group, captures, key)
                            .is_some_and(|value| value == "password"),
                    }
            })
        {
            self.password_starts.insert((block, start));
        }
    }

    /// 一次命中过 `max_len`、`exclude`、掩码、校验器与熵值下限后产出草稿：主提及、子提及与同级键的提及。
    #[allow(clippy::too_many_arguments)]
    fn accept(
        &mut self,
        rule: &CompiledRule,
        located: Located,
        confidence: f32,
        value_captures: Option<&Groups<'_, '_>>,
        key_captures: Option<&Groups<'_, '_>>,
        extra_attributes: &[AttributePair],
        children: Vec<(&CompiledNested, Located)>,
    ) -> Result<(), ExtractError> {
        if self.bare_rule.is_some()
            && Some(rule.index) != self.bare_rule
            && !matches!(rule.matcher, Matcher::Regex(_))
        {
            self.record_password_start(
                rule.produces,
                &rule.attributes,
                value_captures,
                key_captures,
                located.block,
                located.span.start as usize,
            );
        }
        let Some(entity_type) = rule.produces else {
            self.tag_hits.push(TagHit {
                rule: rule.index,
                span: located.span,
                raw: located.raw,
            });
            return Ok(());
        };
        if self.collect_claims {
            for (kind, value) in std::iter::once((entity_type, &located)).chain(
                children
                    .iter()
                    .map(|(child, value)| (child.entity_type, value)),
            ) {
                if matches!(
                    kind,
                    EntityType::Credential | EntityType::PasswordHash | EntityType::AccessKey
                ) {
                    self.prior_credentials
                        .entry(value.block)
                        .or_default()
                        .push(value.span.start as usize..value.span.end as usize);
                    if let Some(part) = value.parts.first() {
                        self.prior_credentials
                            .entry(value.block + 1)
                            .or_default()
                            .push(part.span.start as usize..part.span.end as usize);
                    }
                }
            }
        }
        if located.value.len() > rule.max_len {
            self.stats.dropped_oversize += 1;
            return Ok(());
        }
        if rule
            .exclude
            .iter()
            .any(|regex| regex.is_match(&located.value))
        {
            return Ok(());
        }
        let masked = (is_maskable(entity_type) && located.value.chars().any(is_mask_char))
            || (entity_type == EntityType::Credential && partly_masked_secret(&located.value));
        let partial = rule.declares_partial || masked;
        if !partial && !validator_ok(&rule.validators, &located.value) {
            self.stats.dropped_invalid += 1;
            return Ok(());
        }
        // 证件号优先：同一串号码通过居民身份证校验时，不再按银行卡号或统一社会信用代码给类型
        // （18 位身份证号约有一成恰好也过 Luhn、少数过信用代码校验）。
        if !partial
            && matches!(entity_type, EntityType::BankCard | EntityType::Uscc)
            && validate::check(&Validator::IdCard, &located.value)
        {
            self.stats.dropped_invalid += 1;
            return Ok(());
        }
        // 熵值下限（`min_entropy`）：不到下限的当无效丢弃；号码类的掩码值与声明 partial 的不查（掩码会压低熵）。
        if !partial
            && rule
                .min_entropy
                .is_some_and(|minimum| shannon_entropy(&located.value) < minimum)
        {
            self.stats.dropped_invalid += 1;
            return Ok(());
        }

        let block = &self.buffer[located.block];
        let bind = (!rule.bind_siblings.is_empty())
            .then_some(block.key.as_deref())
            .flatten()
            .map(|key| {
                (
                    block.config.as_ref().map_or_else(
                        || {
                            bind_group_id(
                                self.document_id,
                                block.parent_id.as_deref(),
                                key_prefix(key),
                            )
                        },
                        |field| {
                            bind_group_id(self.document_id, Some(&field.group), key_prefix(key))
                        },
                    ),
                    key_last_segment(key).to_string(),
                )
            });
        let mut attributes = Vec::with_capacity(rule.attributes.len() + extra_attributes.len());
        for attribute in &rule.attributes {
            if let Some(value) = attribute_value(&attribute.source, value_captures, key_captures) {
                push_attribute(&mut attributes, &attribute.name, &value);
            }
        }
        for attribute in extra_attributes {
            push_attribute(&mut attributes, &attribute.name, &attribute.value);
        }
        let parent_id = mention_id(&block.block_id, located.span, &located.parts, entity_type);
        let unbound = entity_type == EntityType::Service && bare_port(&located.value).is_some();
        let description = rule.describes.as_ref().and_then(|groups| {
            if self.relaxed {
                return None;
            }
            let Groups::Captures { captures, .. } = value_captures? else {
                return None;
            };
            let slot = |index| {
                let hit = capture(captures, index)?;
                (hit.len() <= rule.max_len)
                    .then(|| {
                        DescriptionSlot::new(&block.block_id, &block.text, hit.start(), hit.end())
                    })
                    .flatten()
            };
            let target = slot(groups.target);
            let class = match slot(groups.class) {
                Some(value) => Some((account_class(&value.text)?, value)),
                None => None,
            };
            let description = AccountDescription {
                target,
                class,
                purpose: groups.purpose.and_then(slot),
            };
            (!description.is_empty()).then(|| Box::new(description))
        });
        let main = self.drafts.len();
        self.drafts.push(Draft {
            rule: Some(rule.index),
            block: located.block,
            span: located.span,
            parts: located.parts,
            raw: located.raw,
            value: located.value,
            entity_type,
            attributes,
            description,
            common_record: false,
            parent: None,
            parent_id: None,
            role: Role::Main,
            confidence,
            partial,
            unbound,
            bind_group: bind.as_ref().map(|(group, _)| group.clone()),
            bind_role: bind.as_ref().map(|(_, role)| role.clone()),
            scope: ScopeChoice::NotScoped,
        });

        for (nested, located) in children {
            if located.value.len() > rule.max_len {
                self.stats.dropped_oversize += 1;
                continue;
            }
            let masked = is_maskable(nested.entity_type) && located.value.chars().any(is_mask_char);
            let mut attributes = Vec::with_capacity(nested.attributes.len() + 1);
            for attribute in &nested.attributes {
                if let Some(value) =
                    attribute_value(&attribute.source, value_captures, key_captures)
                {
                    push_attribute(&mut attributes, &attribute.name, &value);
                }
            }
            push_attribute(&mut attributes, "nested_rel", nested.nested_rel);
            let unbound =
                nested.entity_type == EntityType::Service && bare_port(&located.value).is_some();
            self.drafts.push(Draft {
                rule: Some(rule.index),
                block: located.block,
                span: located.span,
                parts: located.parts,
                raw: located.raw,
                value: located.value,
                entity_type: nested.entity_type,
                attributes,
                description: None,
                common_record: false,
                parent: Some(main),
                parent_id: Some(parent_id.clone()),
                role: Role::Child,
                confidence,
                partial: rule.declares_partial || masked,
                unbound,
                bind_group: None,
                bind_role: None,
                scope: ScopeChoice::NotScoped,
            });
        }

        // 同级键：同一父块、键路径前缀相同的并列键里，末段等于绑定键名的那一块，它的值另产出一个提及。
        if let Some((group, _)) = &bind {
            let prefix = key_prefix(block.key.as_deref().unwrap_or(""));
            for binding in &rule.bind_siblings {
                for other in self.unit.clone() {
                    let other_block = &self.buffer[other];
                    if other == located.block || other_block.parent_seq != block.parent_seq {
                        continue;
                    }
                    let Some(other_key) = other_block.key.as_deref() else {
                        continue;
                    };
                    if !prefix.eq_ignore_ascii_case(key_prefix(other_key))
                        || !key_last_segment(other_key).eq_ignore_ascii_case(&binding.key)
                    {
                        continue;
                    }
                    let Some(span) = trimmed_span(&other_block.text) else {
                        continue;
                    };
                    let value =
                        other_block.text[span.start as usize..span.end as usize].to_string();
                    if value.len() > rule.max_len {
                        self.stats.dropped_oversize += 1;
                        continue;
                    }
                    if rule.exclude.iter().any(|regex| regex.is_match(&value)) {
                        continue;
                    }
                    let masked =
                        is_maskable(binding.entity_type) && value.chars().any(is_mask_char);
                    let mut attributes = Vec::new();
                    push_attribute(
                        &mut attributes,
                        "nested_rel",
                        nested_rel_name(binding.relation),
                    );
                    self.drafts.push(Draft {
                        rule: Some(rule.index),
                        block: other,
                        span,
                        parts: Vec::new(),
                        raw: value.clone(),
                        value,
                        entity_type: binding.entity_type,
                        attributes,
                        description: None,
                        common_record: false,
                        parent: Some(main),
                        parent_id: Some(parent_id.clone()),
                        role: Role::Sibling,
                        confidence,
                        partial: rule.declares_partial || masked,
                        unbound: false,
                        bind_group: Some(group.clone()),
                        bind_role: Some(key_last_segment(other_key).to_string()),
                        scope: ScopeChoice::NotScoped,
                    });
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_001_whole_word_checks_ascii_boundaries_only() {
        let text = "chroot root root_x";
        assert_eq!(&text[2..6], "root");
        assert!(!whole_word(text, 2, 6), "前面是字母");
        assert!(whole_word(text, 7, 11));
        assert!(!whole_word(text, 12, 16), "后面是下划线");
        assert!(!whole_word("1root", 1, 5), "前面是数字");
        assert!(whole_word("-root-", 1, 5), "连字符不是单词字符");
        assert!(whole_word("中文root中文", 6, 10), "汉字不是 ASCII 单词字符");
        assert!(
            whole_word("@example.com", 0, 12),
            "词条以非字母数字开头时不查前面"
        );
        assert!(
            !whole_word("x@example.comm", 1, 13),
            "结尾是字母，后面不能跟字母数字"
        );
        assert!(whole_word("x@example.com", 1, 13), "到文本末尾");
    }

    #[test]
    fn ext_002_bind_group_hash_is_lowercased_and_32_hex_chars() {
        assert_eq!(
            bind_group_id("doc", Some("blk_p"), "Spring.DataSource."),
            bind_group_id("doc", Some("blk_p"), "spring.datasource."),
            "前缀不分大小写"
        );
        assert_ne!(
            bind_group_id("doc", Some("blk_p"), "spring.datasource."),
            bind_group_id("doc", None, "spring.datasource.")
        );
        assert_eq!(bind_group_id("doc", None, "a.").len(), 32);
    }
}
