//! 一个文档的抽取会话：喂块、按近邻单元缓冲、跑匹配与收尾、外部引用、文档标签、预算与统计（ADR-0039 D93、D101 第 4 点）。
//!
//! 块按到达顺序进缓冲。近邻单元是“同一父块的同一表格行”或“同一父块下键路径前缀相同的并列键”，其余块各自成一个单元；
//! 一个单元最多 256 块或 8 MiB，超了就封口。单元在下一单元的第一块到达时处理（这时它才有可以拼接的下一块），
//! `finish` 处理最后打开的那个。处理过的块文本最多留 32 MiB，给晚到的外部引用找目标。
//!
//! 预算：块与块之间、以及单元里的每条规则之前查时限，超时返回 [`ExtractError::Timeout`]，整份不提交；
//! 候选数达到 `max_mentions` 就停止、标截断，照常提交。

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::OnceLock;
use std::time::Instant;

use clairmap_contracts::common::Span;
use clairmap_contracts::ir::{BlockKind, ExternalRefKind, HiddenReason, TextOrigin};
use clairmap_contracts::ontology::{AttributePair, CANON_VERSION, EntityType};
use clairmap_contracts::rulepack::RelaxLevel;

use super::draft::{Draft, MentionKey, Neighbors, PendingKey, Role, ScopeChoice, is_scoped};
use super::matching::{TagHit, UnitRun};
use super::structure::{ConfigField, Field, Tables};
use super::util::{external_ref_kind_name, key_prefix};
use super::{
    BlockInput, Budget, CandidateMention, Compiled, DocTagHit, ExternalRefInput, ExtractError,
    ExtractStats, Extraction,
};
use crate::canon::{self, CanonError};
use crate::ids::doc_tag_id;

/// 一个近邻单元最多缓冲这么多块。
pub(super) const UNIT_MAX_BLOCKS: usize = 256;
/// 一个近邻单元最多缓冲这么多字节的文本。
const UNIT_MAX_BYTES: usize = 8 << 20;
/// 处理过的块文本最多留这么多字节，给晚到的外部引用找目标。
const RETAIN_BYTES: usize = 32 << 20;
/// 记住最近这么多块的 ID，供后来的子块解析父块 ID。
const RECENT_IDS: usize = 65_536;
/// 样例与 `rule test` 里最多留这么多条只打标签的命中。
const TAG_HITS_MAX: usize = 256;

/// 缓冲里的一块。
pub(crate) struct FedBlock {
    pub seq: u32,
    pub block_id: String,
    pub parent_seq: Option<u32>,
    pub parent_id: Option<String>,
    pub kind: BlockKind,
    /// `key_value` / `metadata` 块的键（完整键路径）；其他块为空。
    pub key: Option<String>,
    pub(super) field: Option<Field>,
    pub(super) config: Option<ConfigField>,
    pub(super) apk_role: Option<(EntityType, &'static str)>,
    pub text: String,
    pub(super) lines: OnceLock<super::util::LineIndex>,
    pub(super) urls: OnceLock<super::util::UrlIndex>,
    pub(super) trimmed: OnceLock<(usize, usize)>,
    /// 源文本里的字节区间（判断两块是不是直接相接）。
    pub source_span: Option<Span>,
    pub(super) source_line: Option<u32>,
    pub(super) source_line_end: Option<u32>,
    pub(super) continues_line: bool,
    pub(super) password_continuation: bool,
    pub hidden: Option<HiddenReason>,
    pub(super) password_sheet: bool,
    pub origin: TextOrigin,
    pub confidence: Option<f32>,
}

impl FedBlock {
    pub(super) fn lines(&self) -> &super::util::LineIndex {
        self.lines
            .get_or_init(|| super::util::LineIndex::new(&self.text))
    }

    pub(super) fn trimmed(&self) -> &str {
        let &(start, end) = self.trimmed.get_or_init(|| {
            let after_start = self.text.trim_start();
            let start = self.text.len() - after_start.len();
            (start, start + after_start.trim_end().len())
        });
        &self.text[start..end]
    }

    pub(super) fn line_range(&self, at: usize) -> (usize, usize) {
        self.lines().range(at.min(self.text.len()), self.text.len())
    }
}

/// 会话为什么停了。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    Running,
    /// 候选数达到上限。
    Truncated,
    /// 超过时限。
    TimedOut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum UnitKey {
    Single,
    Row { parent: Option<u32>, row: u32 },
    Keys { parent: Option<u32>, prefix: String },
    Config(clairmap_contracts::ir::FieldRecord),
}

struct Unit {
    key: UnitKey,
    range: Range<usize>,
    neighbors: Neighbors,
    /// 到了单元的上限：下一块即使同组也另起一个单元。
    sealed: bool,
    bytes: usize,
}

/// 密钥类型对应的指纹元数据块的名字（PEM 原文块的 `metadata` 子块）。
fn fingerprint_name(entity_type: EntityType) -> Option<&'static str> {
    use EntityType as E;
    match entity_type {
        E::PrivateKey => Some("private_key.public_key_fingerprint"),
        E::PublicKey => Some("public_key.sha256_fingerprint"),
        E::Certificate => Some("certificate.sha256_fingerprint"),
        _ => None,
    }
}

/// 指纹元数据块的名字（PEM 原文块的 `metadata` 子块）；不是指纹块时为空。
fn fingerprint_block_name(name: &str) -> Option<&'static str> {
    match name {
        "private_key.public_key_fingerprint" => Some("private_key.public_key_fingerprint"),
        "private_key.encrypted" => Some("private_key.encrypted"),
        "public_key.sha256_fingerprint" => Some("public_key.sha256_fingerprint"),
        "certificate.sha256_fingerprint" => Some("certificate.sha256_fingerprint"),
        _ => None,
    }
}

fn key_of(kind: &BlockKind) -> Option<String> {
    match kind {
        BlockKind::KeyValue { key } => Some(key.clone()),
        BlockKind::Metadata { name } => Some(name.clone()),
        _ => None,
    }
}

fn apk_role(block: &BlockInput<'_>) -> Option<(EntityType, &'static str)> {
    use EntityType as E;
    let BlockKind::Metadata { name } = block.kind else {
        return None;
    };
    if block.origin != TextOrigin::Native {
        return None;
    }
    let member = block.locator.member.as_deref()?;
    match name.as_str() {
        "android.package" if member == "AndroidManifest.xml" => Some((E::AppId, "apk_package")),
        "android.application_label" if member == "AndroidManifest.xml" => {
            Some((E::MobileApp, "apk_application"))
        }
        "android.signature.v1.signer.certificate.sha256_fingerprint"
            if member
                .get(..9)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("META-INF/")) =>
        {
            Some((E::Certificate, "apk_signer"))
        }
        "android.signature.v2.signer.certificate.sha256_fingerprint"
        | "android.signature.v3.signer.certificate.sha256_fingerprint"
            if member == "APK Signing Block" =>
        {
            Some((E::Certificate, "apk_signer"))
        }
        _ => None,
    }
}

/// 一个文档的抽取会话。
pub struct ExtractSession<'r> {
    pub(crate) rs: &'r Compiled,
    pub(crate) document_id: String,
    budget: Budget,
    /// 只跑这些规则（样例与 `rule test`），这时不看 `enabled`。
    pub(crate) only: Option<Vec<bool>>,
    /// 会话缓冲：处理过的块留在前面（给外部引用找目标），没处理的单元在末尾。
    pub(crate) buffer: Vec<FedBlock>,
    /// `buffer[..processed_until]` 已经处理过。
    processed_until: usize,
    /// 处理过的块文本已经留了多少字节（超过 `retain_bytes` 就压缩）。
    retained_bytes: usize,
    /// 处理过的块文本最多留这么多字节，给晚到的外部引用找目标。
    retain_bytes: usize,
    /// 块的到达序号 → 缓冲下标（块还在缓冲里时有效）。
    by_seq: HashMap<u32, usize>,
    block_ids: HashMap<u32, String>,
    id_order: VecDeque<u32>,
    open: Option<Unit>,
    pub(crate) mentions: Vec<CandidateMention>,
    pub(crate) supplemental: Vec<CandidateMention>,
    pub(crate) common_mentions: Vec<CandidateMention>,
    pub(crate) index: HashMap<MentionKey, usize>,
    pub(crate) stats: ExtractStats,
    pub(crate) stopped: Stop,
    pub(crate) truncated: bool,
    pub(crate) max_mentions: usize,
    pub(crate) pending_keys: Vec<PendingKey>,
    /// 解析器算好的密钥指纹：`(原文块的到达序号, 元数据块的名字)` → 指纹。
    fingerprints: HashMap<(u32, &'static str), String>,
    /// OpenSSH 复合私钥中任一把带口令时，原文块的到达序号。
    encrypted_private_key_blocks: HashSet<u32>,
    tags: Vec<DocTagHit>,
    tag_seen: HashSet<(usize, String)>,
    /// 只打标签的规则的命中（样例与 `rule test` 用，带原文，所以有上限）。
    pub(crate) tag_hits: Vec<TagHit>,
    keep_tag_hits: bool,
    tables: Tables,
    apk_metadata: bool,
    /// 上一块是以“口令”“密码”标签收尾的原生段落时它的序号：紧跟其后的修订块按这个标签的值看。
    password_label_before: Option<u32>,
}

impl<'r> ExtractSession<'r> {
    pub(crate) fn new(
        rs: &'r Compiled,
        document_id: &str,
        budget: Budget,
        only: Option<Vec<bool>>,
        keep_tag_hits: bool,
    ) -> Self {
        Self {
            rs,
            document_id: document_id.to_string(),
            budget,
            only,
            buffer: Vec::new(),
            processed_until: 0,
            retained_bytes: 0,
            // 放宽会话不接收外部引用，已经处理的块不必留给引用定位。
            retain_bytes: if rs.level == RelaxLevel::L0 {
                RETAIN_BYTES
            } else {
                0
            },
            by_seq: HashMap::new(),
            block_ids: HashMap::new(),
            id_order: VecDeque::new(),
            open: None,
            mentions: Vec::new(),
            supplemental: Vec::new(),
            common_mentions: Vec::new(),
            index: HashMap::new(),
            stats: ExtractStats::default(),
            stopped: Stop::Running,
            truncated: false,
            max_mentions: budget.max_mentions as usize,
            pending_keys: Vec::new(),
            fingerprints: HashMap::new(),
            encrypted_private_key_blocks: HashSet::new(),
            tags: Vec::new(),
            tag_seen: HashSet::new(),
            tag_hits: Vec::new(),
            keep_tag_hits,
            tables: Tables::default(),
            apk_metadata: false,
            password_label_before: None,
        }
    }

    pub(crate) fn check_deadline(&mut self) -> Result<(), ExtractError> {
        if self.stopped == Stop::TimedOut {
            return Err(ExtractError::Timeout);
        }
        if let Some(deadline) = self.budget.deadline
            && Instant::now() >= deadline
        {
            self.stopped = Stop::TimedOut;
            return Err(ExtractError::Timeout);
        }
        Ok(())
    }

    fn remember_id(&mut self, seq: u32, id: &str) {
        self.block_ids.insert(seq, id.to_string());
        self.id_order.push_back(seq);
        while self.id_order.len() > RECENT_IDS {
            if let Some(old) = self.id_order.pop_front() {
                self.block_ids.remove(&old);
            }
        }
    }

    /// 用解析头提供来源。只有应用包解析器产生的固定元数据能带 APK 角色。
    pub fn with_parser_id(mut self, parser_id: Option<&str>) -> Self {
        self.apk_metadata = parser_id == Some("clairmap.app");
        self
    }

    /// 喂一块。
    pub fn feed(&mut self, block: &BlockInput<'_>) -> Result<(), ExtractError> {
        self.check_deadline()?;
        self.stats.blocks += 1;
        self.stats.bytes += block.text.len() as u64;
        if self.stopped != Stop::Running {
            // 已经停了（候选数到上限）：后面的块只计数，不再缓冲。
            return Ok(());
        }
        // “口令”后面的值被修订删掉或改写（Word 修订）时，修订块单独成块：按紧挨着的标签当键值看。
        let revised_value = matches!(block.kind, BlockKind::Revision { .. })
            && self
                .password_label_before
                .is_some_and(|seq| seq.checked_add(1) == Some(block.seq))
            && (4..=128).contains(&block.text.trim().len())
            && !block.text.trim().contains(char::is_whitespace);
        self.password_label_before =
            (matches!(block.kind, BlockKind::Paragraph) && block.origin == TextOrigin::Native && {
                let tail = block.text.trim_end().trim_end_matches([':', '：']);
                tail.ends_with("口令") || tail.ends_with("密码")
            })
            .then_some(block.seq);
        let legacy_key = if revised_value {
            Some("口令".to_owned())
        } else {
            key_of(block.kind)
        };
        let config = match (block.kind, &block.locator.structure) {
            (BlockKind::KeyValue { key }, Some(field)) if field.bounded(4096) => {
                Some(ConfigField::new(field, key, &self.document_id))
            }
            _ => None,
        };
        let key = match &config {
            Some(field) => field.keys().next().map(str::to_owned),
            None => legacy_key,
        };
        let block = FedBlock {
            seq: block.seq,
            block_id: block.block_id.to_string(),
            parent_seq: block.parent_seq,
            parent_id: None,
            kind: block.kind.clone(),
            key,
            field: None,
            config,
            apk_role: self.apk_metadata.then(|| apk_role(block)).flatten(),
            text: block.text.to_string(),
            lines: OnceLock::new(),
            urls: OnceLock::new(),
            trimmed: OnceLock::new(),
            source_span: block.locator.source_span,
            source_line: block.locator.line_start,
            source_line_end: block.locator.line_end.or(block.locator.line_start),
            continues_line: false,
            password_continuation: false,
            hidden: block.hidden,
            password_sheet: block.locator.sheet.as_deref().is_some_and(|name| {
                matches!(
                    name.trim(),
                    "运维口令" | "口令" | "当前口令" | "特权口令" | "密码"
                ) || name.trim().eq_ignore_ascii_case("passwords")
                    || name.trim().eq_ignore_ascii_case("credentials")
            }),
            origin: block.origin,
            confidence: block.confidence,
        };
        if !self.tables.handles(&block) {
            return self.feed_ready(block);
        }
        let mut ready = Vec::new();
        self.tables.feed(block, &self.document_id, &mut ready);
        for block in ready {
            self.feed_ready(block)?;
        }
        Ok(())
    }

    fn feed_ready(&mut self, mut block: FedBlock) -> Result<(), ExtractError> {
        if self.stopped != Stop::Running {
            return Ok(());
        }
        block.parent_id = block
            .parent_seq
            .and_then(|seq| self.block_ids.get(&seq).cloned());
        self.remember_id(block.seq, &block.block_id);
        if let (BlockKind::Metadata { name }, Some(parent)) = (&block.kind, block.parent_seq)
            && let Some(name) = fingerprint_block_name(name)
        {
            self.fingerprints
                .insert((parent, name), block.text.to_string());
        }
        if let (BlockKind::Metadata { name }, Some(parent)) = (&block.kind, block.parent_seq)
            && name
                .strip_prefix("private_key[")
                .and_then(|name| name.strip_suffix("].encrypted"))
                .is_some_and(|index| {
                    !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit())
                })
            && block.text.trim().eq_ignore_ascii_case("true")
        {
            self.encrypted_private_key_blocks.insert(parent);
        }
        // 先处理上一单元，再把新块放进缓冲：处理上一单元可能压缩缓冲（丢掉已处理的前缀），
        // 压缩之后才取新块的下标。否则新单元会记着压缩前的下标，处理它时越界。
        if self.rs.level == RelaxLevel::L1 {
            let token = super::util::enumerated_password_tail(&block.text);
            block.password_continuation = matches!(block.kind, BlockKind::Paragraph)
                && block.origin == TextOrigin::Native
                && token.is_some()
                && self.buffer.last().is_some_and(|prev| {
                    matches!(prev.kind, BlockKind::Paragraph)
                        && prev.origin == TextOrigin::Native
                        && prev.parent_seq == block.parent_seq
                        && prev.seq.checked_add(1) == Some(block.seq)
                        && prev.source_line.is_some()
                        && prev.source_line == block.source_line
                        && {
                            let tail = &prev.text[super::util::ceil_char_boundary(
                                &prev.text,
                                prev.text.len().saturating_sub(100),
                            )..];
                            tail.contains("口令") || tail.contains("密码")
                        }
                });
        }
        // 这个定位必须在处理上一单元之前写入：匹配时后一块可能还没入缓冲。
        if let Some(previous) = self.buffer.last_mut()
            && previous.seq.checked_add(1) == Some(block.seq)
            && previous.parent_seq == block.parent_seq
            && (matches!(
                previous.kind,
                BlockKind::Paragraph | BlockKind::TextLine | BlockKind::Code { .. }
            ) && matches!(
                block.kind,
                BlockKind::Paragraph | BlockKind::TextLine | BlockKind::Code { .. }
            ) || previous.kind == block.kind)
            && !previous.text.ends_with(['\n', '\r'])
            && !block.text.starts_with(['\n', '\r'])
        {
            previous.continues_line = match previous.source_line_end.zip(block.source_line) {
                Some((end, start)) => end == start,
                None => previous
                    .source_span
                    .zip(block.source_span)
                    .is_some_and(|(end, start)| end.end == start.start),
            };
        }
        let key = block.config.as_ref().map_or_else(
            || unit_key(&block.kind, block.parent_seq),
            |field| UnitKey::Config(field.record),
        );
        let neighbors = neighbors_of(&key);
        let extends = self
            .open
            .as_ref()
            .is_some_and(|open| !open.sealed && open.key == key);
        if !extends && let Some(closed) = self.open.take() {
            self.process_unit(&closed)?;
        }
        let at = self.buffer.len();
        self.by_seq.insert(block.seq, at);
        let bytes = block.text.len();
        self.buffer.push(block);
        match self.open.as_mut() {
            Some(open) if extends => {
                open.range.end = at + 1;
                open.bytes += bytes;
                if open.range.len() >= UNIT_MAX_BLOCKS || open.bytes >= UNIT_MAX_BYTES {
                    open.sealed = true;
                }
            }
            _ => {
                self.open = Some(Unit {
                    key,
                    range: at..at + 1,
                    neighbors,
                    sealed: false,
                    bytes,
                });
            }
        }
        Ok(())
    }

    /// 喂一条外部引用：目标原文在它所在的块里出现时产出一条 url / file_share 提及（属性 `ref_kind`），
    /// 否则是文档标签 `external_ref:<种类>`。
    pub fn feed_external_ref(&mut self, r: &ExternalRefInput<'_>) -> Result<(), ExtractError> {
        self.check_deadline()?;
        self.finish_table()?;
        let found = r
            .block_seq
            .and_then(|seq| self.by_seq.get(&seq).copied())
            .and_then(|at| self.buffer[at].text.find(r.target).map(|start| (at, start)));
        let located = found.and_then(|(at, start)| {
            let entity_type = ref_entity_type(r.kind, r.target)?;
            let span = Span {
                start: start as u32,
                end: (start + r.target.len()) as u32,
            };
            Some((at, span, entity_type))
        });
        let Some((at, span, entity_type)) = located else {
            let tag = format!("external_ref:{}", external_ref_kind_name(r.kind));
            if self.tag_seen.insert((usize::MAX, tag.clone())) {
                self.tags.push(DocTagHit {
                    id: doc_tag_id(&self.document_id, "external_ref", "", &tag),
                    tag,
                    rule: String::new(),
                    pack_version: String::new(),
                });
            }
            return Ok(());
        };
        // 同一区间同一类型已经有提及（规则先找到的）：只把 `ref_kind` 补上去。
        let key = MentionKey::new(&self.buffer[at].block_id, span, &[], entity_type);
        if let Some(&existing) = self.index.get(&key) {
            push_attribute(
                &mut self.mentions[existing].attributes,
                "ref_kind",
                external_ref_kind_name(r.kind),
            );
            return Ok(());
        }
        let draft = Draft {
            rule: None,
            block: at,
            span,
            parts: Vec::new(),
            raw: r.target.to_string(),
            value: r.target.to_string(),
            entity_type,
            attributes: vec![AttributePair {
                name: "ref_kind".into(),
                value: external_ref_kind_name(r.kind).to_string(),
            }],
            description: None,
            common_record: false,
            parent: None,
            parent_id: None,
            role: Role::Ref,
            confidence: REF_CONFIDENCE,
            partial: false,
            unbound: false,
            bind_group: None,
            bind_role: None,
            scope: if is_scoped(entity_type) {
                ScopeChoice::Unknown
            } else {
                ScopeChoice::NotScoped
            },
        };
        self.emit_draft(draft)?;
        Ok(())
    }

    /// 结束会话，产出结果。
    pub fn finish(self) -> Result<Extraction, ExtractError> {
        self.finish_with_tags().map(|(extraction, _)| extraction)
    }

    /// 结束会话，连同只打标签的规则的命中（样例与 `rule test` 用）。
    pub(crate) fn finish_with_tags(mut self) -> Result<(Extraction, Vec<TagHit>), ExtractError> {
        if self.stopped == Stop::TimedOut {
            return Err(ExtractError::Timeout);
        }
        self.check_deadline()?;
        self.finish_table()?;
        if let Some(open) = self.open.take() {
            self.process_unit(&open)?;
        }
        self.resolve_pending_keys();
        super::xref::finish_accounts(&mut self.mentions, self.truncated);
        let remaining = self.max_mentions.saturating_sub(self.mentions.len());
        self.truncated |= self.supplemental.len() > remaining;
        self.mentions
            .extend(self.supplemental.into_iter().take(remaining));
        if !self.common_mentions.is_empty() && !self.truncated {
            let mut seen: HashSet<_> = self
                .mentions
                .iter()
                .map(|mention| mention.id.clone())
                .collect();
            for mention in self.common_mentions {
                if !seen.insert(mention.id.clone()) {
                    continue;
                }
                if self.mentions.len() == self.max_mentions {
                    self.truncated = true;
                    break;
                }
                self.mentions.push(mention);
            }
        }
        Ok((
            Extraction {
                mentions: self.mentions,
                tags: self.tags,
                stats: self.stats,
                truncated: self.truncated,
            },
            self.tag_hits,
        ))
    }

    fn finish_table(&mut self) -> Result<(), ExtractError> {
        let mut ready = Vec::new();
        self.tables.finish(&self.document_id, &mut ready);
        for block in ready {
            self.feed_ready(block)?;
        }
        Ok(())
    }

    /// 处理一个封口的单元：匹配、文档标签、收尾。
    fn process_unit(&mut self, unit: &Unit) -> Result<(), ExtractError> {
        if self.stopped != Stop::Running {
            self.processed_until = unit.range.end;
            return Ok(());
        }
        self.check_deadline()?;
        let range = unit.range.clone();
        let neighbors = unit.neighbors.clone();
        let mut run = UnitRun::new(self.rs, &self.buffer, range.clone());
        run.only = self.only.as_deref();
        run.deadline = self.budget.deadline;
        run.relaxed = self.rs.level != RelaxLevel::L0 && self.only.is_none();
        run.document_id = &self.document_id;
        let run = match run.run() {
            Ok(run) => run,
            Err(error) => {
                if error == ExtractError::Timeout {
                    self.stopped = Stop::TimedOut;
                }
                return Err(error);
            }
        };
        // 匹配阶段就丢掉的（超长、校验器不过）也算进候选数：candidates = 留下的 + suppressed + 丢弃的 + 重复的。
        self.stats.candidates += run.stats.dropped_oversize + run.stats.dropped_invalid;
        self.stats.dropped_oversize += run.stats.dropped_oversize;
        self.stats.dropped_invalid += run.stats.dropped_invalid;
        let UnitRun {
            drafts,
            supplemental,
            common_drafts,
            tag_hits,
            truncated,
            ..
        } = run;
        self.record_tags(tag_hits);
        let first = self.mentions.len();
        self.finalize_drafts(drafts, &range, &neighbors)?;
        let first_supplemental = self.supplemental.len();
        self.finish_supplemental(supplemental, first)?;
        if !common_drafts.is_empty() {
            let bare = &self.supplemental[first_supplemental..];
            let mut spans: HashMap<&str, Vec<Span>> = HashMap::new();
            for mention in bare {
                spans
                    .entry(&mention.block_id)
                    .or_default()
                    .push(mention.span);
            }
            // 裸值补录按块内起点依次收尾，留下的区间互不重叠。
            let mut common_drafts = common_drafts;
            common_drafts.retain(|draft| {
                let block = self.buffer[draft.block].block_id.as_str();
                !spans.get(block).is_some_and(|ranges| {
                    let at = ranges.partition_point(|span| span.end <= draft.span.start);
                    ranges
                        .get(at)
                        .is_some_and(|span| span.start < draft.span.end)
                })
            });
            for draft in common_drafts {
                self.emit_draft(draft)?;
            }
        }
        if truncated {
            self.truncated = true;
            self.stopped = Stop::Truncated;
        }
        self.processed_until = range.end;
        self.retained_bytes += unit.bytes;
        self.compact();
        Ok(())
    }

    /// 只打标签的规则命中 → 文档标签（同一规则同一标签一份文档一条）。
    fn record_tags(&mut self, hits: Vec<TagHit>) {
        for hit in hits {
            if self.keep_tag_hits && self.tag_hits.len() < TAG_HITS_MAX {
                self.tag_hits.push(hit.clone());
            }
            let rule = &self.rs.rules[hit.rule];
            for tag in &rule.tags {
                if self.tag_seen.insert((hit.rule, tag.clone())) {
                    self.tags.push(DocTagHit {
                        id: doc_tag_id(&self.document_id, "rule", &rule.reference, tag),
                        tag: tag.clone(),
                        rule: rule.reference.clone(),
                        pack_version: rule.pack_version.clone(),
                    });
                }
            }
        }
    }

    /// 留着的块文本超过上限：把处理过的块从缓冲里丢掉。
    ///
    /// 只在 `process_unit` 末尾调用，那时没有打开的单元（`feed` 先处理上一单元再放新块，
    /// `finish` 也是先取走再处理），所以 `buffer` 里剩下的全是没有处理过的块，下标从 0 起算。
    fn compact(&mut self) {
        if self.retained_bytes <= self.retain_bytes {
            return;
        }
        let cut = std::mem::take(&mut self.processed_until);
        self.buffer.drain(..cut);
        self.retained_bytes = 0;
        self.by_seq.retain(|_, at| {
            if *at < cut {
                false
            } else {
                *at -= cut;
                true
            }
        });
    }

    /// 测试用：把“处理过的块最多留多少字节”调小，让压缩在很小的输入上发生。
    #[cfg(test)]
    pub(crate) fn set_retain_bytes(&mut self, bytes: usize) {
        self.retain_bytes = bytes;
    }

    /// 密钥类候选的规范值：指纹元数据子块这时都到了。
    fn resolve_pending_keys(&mut self) {
        if self.pending_keys.is_empty() {
            return;
        }
        // 同一处提及登记过多次（同一 ID 再次出现时替换了旧提及）的以最后一次为准，只算最后一次。
        let mut latest: Vec<usize> = Vec::with_capacity(self.pending_keys.len());
        let mut seen: HashSet<usize> = HashSet::with_capacity(self.pending_keys.len());
        for (position, pending) in self.pending_keys.iter().enumerate().rev() {
            if seen.insert(pending.mention) {
                latest.push(position);
            }
        }
        latest.reverse();
        // 先按下标回写规范值，最后才丢掉不合法的密钥提及：丢弃之后下标会变，按下标回写会写到别的提及上，
        // 或者让后面的密钥提及拿不到自己的规范值。
        let mut invalid: Vec<usize> = Vec::new();
        for position in latest {
            let pending = &self.pending_keys[position];
            let mention_index = pending.mention;
            let block_seq = pending.block_seq;
            let entity_type = pending.entity_type;
            let value = pending.value.clone();
            let scope = pending.scope.scope(&self.document_id);
            let fingerprint = fingerprint_name(entity_type)
                .and_then(|name| self.fingerprints.get(&(block_seq, name)))
                .map(String::as_str);
            match canon::canonical(
                entity_type,
                &canon::CanonInput {
                    raw: &value,
                    scope,
                    worker_fingerprint: fingerprint,
                },
            ) {
                Ok(value) => {
                    let mention = &mut self.mentions[mention_index];
                    mention.normalized = Some(value);
                    mention.canon_v = Some(CANON_VERSION);
                    self.mark_encrypted_private_key(mention_index, block_seq, entity_type);
                }
                Err(CanonError::NeedsWorker) => {
                    push_attribute(
                        &mut self.mentions[mention_index].attributes,
                        "canon_pending",
                        "worker",
                    );
                    self.mark_encrypted_private_key(mention_index, block_seq, entity_type);
                }
                Err(CanonError::NotDeterministic) => {}
                Err(CanonError::Invalid | CanonError::TooLong | CanonError::ContainsNul) => {
                    self.stats.dropped_invalid += 1;
                    invalid.push(mention_index);
                }
            }
        }
        if invalid.is_empty() {
            return;
        }
        // 父提及没有留下来，它的嵌套提及也不留（它们已经计进候选数，丢掉时计 dropped_invalid）。
        let dropped_ids: HashSet<&str> = invalid
            .iter()
            .map(|&at| self.mentions[at].id.as_str())
            .collect();
        let mut dropped = vec![false; self.mentions.len()];
        for at in &invalid {
            dropped[*at] = true;
        }
        for (at, mention) in self.mentions.iter().enumerate() {
            if !dropped[at]
                && mention
                    .parent
                    .as_deref()
                    .is_some_and(|parent| dropped_ids.contains(parent))
            {
                dropped[at] = true;
                self.stats.dropped_invalid += 1;
            }
        }
        // 丢掉之后的下标：去重表只改值、不重建键。
        let mut removed_before = Vec::with_capacity(self.mentions.len());
        let mut removed = 0;
        let mut at = 0;
        self.mentions.retain(|_| {
            removed_before.push(removed);
            let keep = !dropped[at];
            if !keep {
                removed += 1;
            }
            at += 1;
            keep
        });
        self.index.retain(|_, at| !dropped[*at]);
        for at in self.index.values_mut() {
            *at -= removed_before[*at];
        }
    }

    fn mark_encrypted_private_key(
        &mut self,
        mention: usize,
        block_seq: u32,
        entity_type: EntityType,
    ) {
        if entity_type != EntityType::PrivateKey
            || !(self
                .fingerprints
                .get(&(block_seq, "private_key.encrypted"))
                .is_some_and(|value| value.eq_ignore_ascii_case("true"))
                || self.encrypted_private_key_blocks.contains(&block_seq))
        {
            return;
        }
        push_attribute(&mut self.mentions[mention].attributes, "encrypted", "true");
    }
}

/// 外部引用的置信度：解析器记录的引用，目标是原样记下的。
const REF_CONFIDENCE: f32 = 0.9;

/// 外部引用的目标是什么提及：UNC 路径是 file_share，带方案的是 url，其余不是提及（只打标签）。
fn ref_entity_type(kind: ExternalRefKind, target: &str) -> Option<EntityType> {
    use EntityType as E;
    let unc =
        kind == ExternalRefKind::UncPath || target.starts_with("\\\\") || target.starts_with("//");
    if unc {
        return Some(E::FileShare);
    }
    target.contains("://").then_some(E::Url)
}

fn push_attribute(list: &mut Vec<AttributePair>, name: &str, value: &str) {
    if !list.iter().any(|attribute| attribute.name == name) {
        list.push(AttributePair {
            name: name.to_string(),
            value: value.to_string(),
        });
    }
}

fn unit_key(kind: &BlockKind, parent_seq: Option<u32>) -> UnitKey {
    match kind {
        BlockKind::TableCell { row, .. } => UnitKey::Row {
            parent: parent_seq,
            row: *row,
        },
        _ => match key_of(kind) {
            Some(key) => UnitKey::Keys {
                parent: parent_seq,
                prefix: key_prefix(&key).to_ascii_lowercase(),
            },
            None => UnitKey::Single,
        },
    }
}

/// 会话用的近邻范围（[`Neighbors`]）。
fn neighbors_of(key: &UnitKey) -> Neighbors {
    match key {
        UnitKey::Single => Neighbors::None,
        UnitKey::Row { .. } => Neighbors::Row,
        UnitKey::Keys { .. } | UnitKey::Config(_) => Neighbors::Keys,
    }
}
