//! `clairmap.config` 八种格式共用的东西：行号索引、解码、键路径、注释与块的暂存。
//!
//! 每种格式都把结果攒进 [`Collected`]，由入口在整份文档解析成功之后统一发射（见 `config.rs` 的“两阶段”）。

use clairmap_contracts::common::Span;
use clairmap_contracts::ir::{
    BlockKind, ExternalRefKind, FIELD_STRUCTURE_VERSION, FieldPathSegment, FieldRecord,
    FieldRecordKind, FieldStructure, Locator, QualityFlag, TextEncoding,
};
use clairmap_contracts::worker::WireExternalRef;

use super::super::blocks::BlockSpec;

/// 一份配置文件允许的最大字节数：超过就不按配置解析（退回行组分块，那里是流式的）。配置文件远不到这个量级。
pub(crate) const MAX_DOCUMENT_BYTES: usize = 64 << 20;

/// 单个键路径在解析阶段的上限（字节）：超过截断并记一次 `truncated`（发射器另按 `max_string` 截）。
pub(crate) const MAX_KEY_BYTES: usize = 16 * 1024;

/// 单个值的文本在解析阶段的上限（字节）：超过截断并记一次 `truncated`（发射器另按 `max_block_text` 截）。
pub(crate) const MAX_VALUE_BYTES: usize = 1 << 20;

/// 单条注释的上限（字节）：超过截断并记一次 `truncated`。
pub(crate) const MAX_COMMENT_BYTES: usize = 64 * 1024;

/// 按字符边界截到不超过 `max` 字节；返回截掉的字节数（没截为 0）。
pub(crate) fn truncate_char_boundary(text: &mut String, max: usize) -> usize {
    if text.len() <= max {
        return 0;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let cut = text.len() - end;
    text.truncate(end);
    cut
}

/// 把输入按识别出的编码解成 UTF-8。与 `clairmap.text` 走同一条解码路径（`encoding::decode_all`，即 `encoding::Decoder`）：
/// 开头的 BOM 核对后去掉，不合法的序列换成 U+FFFD（D52 第 4 点），`invalid` 为真时调用方标 `partial_failure`。
/// 不另写一套：R12 只准 `encoding_rs` 出现在 `kinds/text/encoding.rs`。
pub(crate) fn decode(raw: &[u8], encoding: TextEncoding) -> super::super::encoding::Decoded {
    super::super::encoding::decode_all(raw, encoding)
}

/// 行号索引：每行起点的字节偏移（第 0 行从 0 起；默认以 `\n` 分行）。
pub(crate) struct LineIndex {
    /// 第 `i` 行（从 0 起）的起点，末尾再放 `len + 1` 作哨兵，所以 `line_number` 可以二分。
    starts: Vec<usize>,
    bytes: Vec<u8>,
    len: usize,
    /// 字符序号 → 字节偏移的检查点：每 [`CHAR_CHECKPOINT`] 个字符记一个字节偏移（给按字符计数的库用，如 saphyr-parser）。
    char_offsets: Vec<usize>,
}

/// 两个检查点之间的字符数。
const CHAR_CHECKPOINT: usize = 64;

impl LineIndex {
    pub(crate) fn new(text: &str) -> Self {
        Self::from_line_ends(text, text.match_indices('\n').map(|(index, _)| index + 1))
    }

    pub(super) fn from_line_ends(text: &str, ends: impl Iterator<Item = usize>) -> Self {
        let bytes = text.as_bytes();
        let mut starts = Vec::with_capacity(64);
        starts.push(0usize);
        starts.extend(ends);
        starts.push(bytes.len() + 1);
        let mut char_offsets = Vec::new();
        if !text.is_ascii() {
            for (n, (i, _)) in text.char_indices().enumerate() {
                if n % CHAR_CHECKPOINT == 0 {
                    char_offsets.push(i);
                }
            }
        }
        Self {
            starts,
            bytes: bytes.to_vec(),
            len: bytes.len(),
            char_offsets,
        }
    }

    /// 字符序号（从 0 起）换成字节偏移：纯 ASCII 时二者相同；否则从最近的检查点往后数。
    pub(crate) fn char_to_byte(&self, chars: usize) -> usize {
        if self.char_offsets.is_empty() {
            return chars.min(self.len);
        }
        let cp = chars / CHAR_CHECKPOINT;
        // 最后一个检查点之后可能没有条目：退到最后一个
        let cp = cp.min(self.char_offsets.len() - 1);
        let mut byte = self.char_offsets[cp];
        let mut n = cp * CHAR_CHECKPOINT;
        while n < chars && byte < self.len {
            // 按UTF-8 的首字节跳过一个字符
            let b = self.bytes[byte];
            byte += match b {
                0..=0x7F => 1,
                0xC0..=0xDF => 2,
                0xE0..=0xEF => 3,
                _ => 4,
            };
            n += 1;
        }
        byte.min(self.len)
    }

    /// 第 `line` 行（从 0 起）的范围：`[start, end)` 不含行尾的换行与 `\r`。
    pub(crate) fn range(&self, line: usize) -> (usize, usize) {
        let len = self.bytes.len();
        let start = self.starts.get(line).copied().unwrap_or(0).min(len);
        let next = self
            .starts
            .get(line + 1)
            .copied()
            .unwrap_or(len + 1)
            .min(len + 1);
        // next 是下一行的起点（或哨兵 len + 1）：本行含换行时最后一个字节是 '\n'
        let mut end = next.min(len);
        if end > start && next > len {
            // 哨兵：末行没有换行
        } else if end > start && self.bytes[end - 1] == b'\n' {
            end -= 1;
        }
        if end > start && self.bytes[end - 1] == b'\r' {
            end -= 1;
        }
        (start, end)
    }
}

/// 字节偏移所在的行号（从 1 起）。`offset` 等于行起点时就是那一行。
pub(crate) fn line_number(lines: &LineIndex, offset: usize) -> u32 {
    let i = match lines.starts.binary_search(&offset) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    };
    // 末尾的哨兵不对应任何行
    let i = i.min(lines.starts.len().saturating_sub(2));
    i as u32 + 1
}

/// 字节区间 `[start, end)` 的定位：行号闭区间与 `source_span`。
pub(crate) fn locator(start: usize, end: usize, lines: &LineIndex) -> Locator {
    let start = start.min(lines.len);
    let end = end.min(lines.len).max(start);
    Locator {
        line_start: Some(line_number(lines, start)),
        line_end: Some(line_number(
            lines,
            if end > start { end - 1 } else { start },
        )),
        source_span: Some(Span {
            start: u32::try_from(start).unwrap_or(u32::MAX),
            end: u32::try_from(end).unwrap_or(u32::MAX),
        }),
        ..Locator::default()
    }
}

/// 待发射的一块。
pub(crate) struct Pending {
    pub(crate) spec: BlockSpec,
}

/// 解析阶段攒下的结果。有上限：块数到 `max_blocks`、文本总字节到 `max_bytes` 之后不再攒，只计略去（入口标 `truncated`），
/// 这样解析一个几百万个叶子的 JSON 也不会把内存吃光。
#[derive(Default)]
pub(crate) struct Collected {
    pub(crate) coverage: super::coverage::Coverage,
    pub(crate) blocks: Vec<Pending>,
    pub(crate) external_refs: Vec<WireExternalRef>,
    pub(crate) quality: Vec<QualityFlag>,
    pub(crate) structure: bool,
    /// 被截断的文本数（入口并入发射器的计数）。
    pub(crate) truncated: u32,
    /// 上限：块数与文本总字节（来自 `task.limits`）。
    pub(crate) max_blocks: usize,
    pub(crate) max_bytes: usize,
    /// 已收集的内容所用的输出预算。
    output_bytes: usize,
    /// 因上限没有攒的块数。
    pub(crate) omitted: u32,
    /// 略去的字节数：因上限没有攒的块的文本长度，加上键、值、注释、外部引用目标被截掉的部分
    /// （入口并入 `done.stats.omitted_bytes`，发射器不知道这一项）。
    pub(crate) omitted_bytes: u64,
}

impl Collected {
    pub(crate) fn accounted_blocks(&self) -> u64 {
        self.blocks.len() as u64 + u64::from(self.omitted)
    }

    /// 单一记录里的确定性兄弟键配对。标签只改变值块的结构证据。
    pub(crate) fn pair(&mut self, label: usize, value: usize) {
        if !self.structure {
            return;
        }
        let Some(label) = self
            .blocks
            .get(label)
            .and_then(|block| pair_label(&block.spec.text))
        else {
            return;
        };
        let Some(field) = self
            .blocks
            .get_mut(value)
            .and_then(|block| block.spec.locator.structure.as_mut())
        else {
            return;
        };
        let bytes = label.len();
        field.label = Some(label);
        if field.bounded(MAX_KEY_BYTES) {
            self.account(bytes);
        } else {
            field.label = None;
        }
    }

    /// 记一个键值；`[start, end)` 是值（或整个键值对）在源文件里的字节区间。
    pub(crate) fn key_value(
        &mut self,
        key: &str,
        value: &str,
        start: usize,
        end: usize,
        lines: &LineIndex,
    ) {
        let mut key = key.to_owned();
        self.truncate(&mut key, MAX_KEY_BYTES);
        let mut value = value.to_owned();
        self.truncate(&mut value, MAX_VALUE_BYTES);
        self.account(key.len() + value.len());
        self.blocks.push(Pending {
            spec: BlockSpec::new(
                BlockKind::KeyValue { key },
                value,
                locator(start, end, lines),
            ),
        });
    }

    /// 记一条注释（`paragraph`，文本不带注释符号本身以外的加工：各格式自己决定留不留符号）。
    pub(crate) fn comment(&mut self, text: &str, start: usize, end: usize, lines: &LineIndex) {
        self.coverage.mark(start..end);
        self.paragraph(text, start, end, lines);
    }

    /// 暂存正文段落，受与注释相同的块数和字节上限约束。
    pub(crate) fn paragraph(&mut self, text: &str, start: usize, end: usize, lines: &LineIndex) {
        if self.full() {
            self.note_omitted(text.len());
            return;
        }
        let mut text = text.to_owned();
        self.truncate(&mut text, MAX_COMMENT_BYTES);
        self.account(text.len());
        self.blocks.push(Pending {
            spec: BlockSpec::new(BlockKind::Paragraph, text, locator(start, end, lines)),
        });
    }

    /// 记一条外部引用（只记目标与类型；`block` 留空，定位在注释里不出现）。
    pub(crate) fn external_ref(&mut self, kind: ExternalRefKind, target: &str) {
        let mut target = target.to_owned();
        self.truncate(&mut target, MAX_KEY_BYTES);
        self.external_refs.push(WireExternalRef {
            kind,
            target,
            block: None,
        });
    }

    /// 到上限了：之后的块只计略去。
    pub(crate) fn full(&self) -> bool {
        self.blocks.len() >= self.max_blocks || self.output_bytes >= self.max_bytes
    }

    /// 略去的内容独立统计，只在实际收集内容时扣除输出预算。
    pub(crate) fn note_omitted(&mut self, bytes: usize) {
        self.omitted = self.omitted.saturating_add(1);
        self.omitted_bytes = self.omitted_bytes.saturating_add(bytes as u64);
        if !self.quality.contains(&QualityFlag::Truncated) {
            self.quality.push(QualityFlag::Truncated);
        }
    }

    fn account(&mut self, text_len: usize) {
        self.output_bytes = self.output_bytes.saturating_add(text_len);
    }

    pub(crate) fn note_truncation(&mut self) {
        self.truncated = self.truncated.saturating_add(1);
        if !self.quality.contains(&QualityFlag::Truncated) {
            self.quality.push(QualityFlag::Truncated);
        }
    }

    /// 把文本截到上限 `max`：截过就记一次截断，截掉的字节数计入略去字节。
    pub(crate) fn truncate(&mut self, text: &mut String, max: usize) {
        let cut = truncate_char_boundary(text, max);
        if cut > 0 {
            self.omitted_bytes = self.omitted_bytes.saturating_add(cut as u64);
            self.note_truncation();
        }
    }
}

pub(crate) fn pair_label(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty() && text.len() <= 256 && !text.contains(['\r', '\n', '\0']))
        .then(|| text.to_owned())
}

/// 键路径：对象用 `.` 连接，数组下标 `[i]`，XML 属性 `@名字`，XML 同名兄弟元素带下标。
///
/// 每一段单独保存，拼接时再决定要不要点：下标段直接接在前面。
#[derive(Default, Clone)]
pub(crate) struct KeyPath {
    segments: Vec<FieldPathSegment>,
    record: Option<FieldRecord>,
}

impl KeyPath {
    pub(crate) fn from_segments(segments: &[String]) -> Self {
        let mut path = Self::default();
        for segment in segments {
            path.push(segment);
        }
        path
    }

    /// 加一段键名（点分隔）。
    pub(crate) fn push(&mut self, segment: &str) {
        self.segments.push(FieldPathSegment::Key {
            name: segment.to_owned(),
        });
    }

    /// 加一段数组下标 `[i]`（直接接在前面，不加点）。
    pub(crate) fn push_index(&mut self, index: usize) {
        self.segments.push(FieldPathSegment::Index {
            index: u32::try_from(index).unwrap_or(u32::MAX),
        });
    }

    pub(crate) fn push_attribute(&mut self, name: &str) {
        self.segments.push(FieldPathSegment::Attribute {
            name: name.to_owned(),
        });
    }

    pub(crate) fn push_element(&mut self, name: &str, index: usize) {
        self.segments.push(FieldPathSegment::Element {
            name: name.to_owned(),
            occurrence: u32::try_from(index).unwrap_or(u32::MAX),
        });
    }

    pub(crate) fn set_record(
        &mut self,
        kind: FieldRecordKind,
        offset: usize,
    ) -> Option<FieldRecord> {
        self.record.replace(FieldRecord {
            kind,
            start: u32::try_from(offset).unwrap_or(u32::MAX),
        })
    }

    pub(crate) fn restore_record(&mut self, record: Option<FieldRecord>) {
        self.record = record;
    }

    pub(crate) fn pop(&mut self) {
        self.segments.pop();
    }

    pub(crate) fn len(&self) -> usize {
        self.segments.len()
    }

    /// 逐段核对键名是否与当前路径的末尾一致。数组下标不能充当键段。
    pub(crate) fn matches_key_suffix(&self, names: &[&str]) -> bool {
        if names.is_empty() || names.len() > self.segments.len() {
            return false;
        }
        self.segments[self.segments.len() - names.len()..]
            .iter()
            .zip(names)
            .all(|(segment, name)| {
                matches!(segment, FieldPathSegment::Key { name: actual } if actual == name)
            })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    /// 当前路径文本；超过 `max_total` 字节时返回 `None`（调用方改用 [`Self::to_text_truncated`] 并记一次截断）。
    pub(crate) fn to_text(&self, max_total: usize) -> Option<String> {
        (self.text_len() <= max_total).then(|| self.to_text_truncated(max_total))
    }

    /// 完整路径文本的字节数（各段加点）。
    pub(crate) fn text_len(&self) -> usize {
        self.segments
            .iter()
            .enumerate()
            .map(|(i, segment)| legacy_segment_len(segment, i != 0))
            .sum()
    }

    /// 截断后的路径文本：整段整段地留，放不下的段不要（不劈开一段，避免把多字节字符切成半个）。
    pub(crate) fn to_text_truncated(&self, max_total: usize) -> String {
        let mut out = String::new();
        for (i, segment) in self.segments.iter().enumerate() {
            if out
                .len()
                .saturating_add(legacy_segment_len(segment, i != 0))
                > max_total
            {
                break;
            }
            match segment {
                FieldPathSegment::Index { index } => {
                    use std::fmt::Write;
                    let _ = write!(out, "[{index}]");
                }
                FieldPathSegment::Key { name } => {
                    if i != 0 && !name.starts_with('[') {
                        out.push('.');
                    }
                    out.push_str(name);
                }
                FieldPathSegment::Attribute { name } => {
                    if i != 0 {
                        out.push('.');
                    }
                    out.push('@');
                    out.push_str(name);
                }
                FieldPathSegment::Element { name, occurrence } => {
                    use std::fmt::Write;
                    if i != 0 {
                        out.push('.');
                    }
                    let _ = write!(out, "{name}[{occurrence}]");
                }
            }
        }
        out
    }
}

fn legacy_segment_len(segment: &FieldPathSegment, after_first: bool) -> usize {
    match segment {
        FieldPathSegment::Key { name } => {
            name.len() + usize::from(after_first && !name.starts_with('['))
        }
        FieldPathSegment::Attribute { name } => name.len() + 1 + usize::from(after_first),
        FieldPathSegment::Element { name, occurrence } => {
            name.len()
                + usize::from(after_first)
                + 3
                + occurrence.checked_ilog10().unwrap_or(0) as usize
        }
        FieldPathSegment::Index { index } => 3 + index.checked_ilog10().unwrap_or(0) as usize,
    }
}

/// 记一个叶子：键路径超过上限时截断（整段地留）。各格式共用。
pub(crate) fn emit_leaf(
    out: &mut Collected,
    lines: &LineIndex,
    path: &KeyPath,
    value: &str,
    start: usize,
    end: usize,
) {
    out.coverage.mark(start..end);
    emit_labeled_leaf(out, lines, path, None, value, start..end);
}

/// 配对语法用标签覆盖末段。源定位可以跨过不属于值的内容，由调用方标记实际已交代的区间。
pub(crate) fn emit_labeled_leaf(
    out: &mut Collected,
    lines: &LineIndex,
    path: &KeyPath,
    label: Option<String>,
    value: &str,
    range: std::ops::Range<usize>,
) {
    if out.full() {
        out.note_omitted(value.len());
        return;
    }
    let key = match path.to_text(MAX_KEY_BYTES) {
        Some(key) => key,
        None => {
            let kept = path.to_text_truncated(MAX_KEY_BYTES);
            out.note_truncation();
            out.omitted_bytes = out
                .omitted_bytes
                .saturating_add((path.text_len() - kept.len()) as u64);
            kept
        }
    };
    out.key_value(&key, value, range.start, range.end, lines);
    if out.structure
        && let Some(record) = path.record
    {
        let structure = FieldStructure {
            version: FIELD_STRUCTURE_VERSION,
            path: path.segments.clone(),
            label,
            record,
        };
        if structure.bounded(MAX_KEY_BYTES) && record.start as usize <= range.start {
            out.account(path.text_len() + structure.label.as_ref().map_or(0, String::len));
            out.blocks
                .last_mut()
                .expect("值块刚已加入")
                .spec
                .locator
                .structure = Some(structure);
        }
    }
}

/// 行首缩进之后第一个非空白字节的位置（只按 ASCII 空白：空格与制表）。
pub(crate) fn skip_spaces(text: &str, mut i: usize) -> usize {
    let bytes = text.as_bytes();
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    i
}

/// 从 `i` 起到行尾（不含换行与 `\r`）的长度。
pub(crate) fn to_line_end(text: &str, i: usize) -> usize {
    let bytes = text.as_bytes();
    let mut j = i;
    while j < bytes.len() && bytes[j] != b'\n' {
        j += 1;
    }
    if j > i && bytes[j - 1] == b'\r' {
        j -= 1;
    }
    j
}

/// `text` 在 `i` 处是否以 `needle` 开头。
pub(crate) fn starts_with_at(text: &str, i: usize, needle: &str) -> bool {
    text.as_bytes()[i.min(text.len())..].starts_with(needle.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::super::toml;
    use super::*;

    #[test]
    fn sbx_005_toml_stops_collecting_keys_and_comments_when_output_is_full() {
        let text = "kept = \"1234\"\nskipped = \"later\"\n# note\n";
        let lines = LineIndex::new(text);
        let mut out = Collected {
            max_blocks: 8,
            max_bytes: "kept".len() + "1234".len(),
            ..Collected::default()
        };

        assert!(toml::parse(text, &lines, &mut out));
        assert!(out.full());
        assert_eq!(out.output_bytes, out.max_bytes);
        assert_eq!(out.blocks.len(), 1);
        let kept = &out.blocks[0].spec;
        assert!(matches!(&kept.kind, BlockKind::KeyValue { key } if key == "kept"));
        assert_eq!(kept.text, "1234");
        assert_eq!(out.omitted, 2, "后续的键与注释各略去一次");
        assert_eq!(out.omitted_bytes, ("later".len() + "note".len()) as u64);
        assert!(out.quality.contains(&QualityFlag::Truncated));
    }
}
