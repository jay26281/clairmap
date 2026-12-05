//! 占位解析器的纯文本部分（切片 3；真正的解析器在切片 4）：把按块取到的字节流解码成文本、切成带行号的块。
//!
//! - 解码：UTF-8，跨取数边界的多字节序列先留着等下一段；非法字节换成 U+FFFD（不失败、不丢后文）；
//! - 切块：按行组（ir.md 第 10 节“纯文本按段落或行组分块”）：块文本是源文本的连续一段（含换行符），
//!   在行尾凑够软目标就收一块；单行超过硬上限（`max_block_text`）就在字符边界上切开，所以没有块超过上限、也不丢文本；
//! - 定位：`line_start`、`line_end`（从 1 起，闭区间）；行号超过 `u32` 时不写行号；
//! - NUL 不在这里处理：发出前由 [`crate::emit`] 统一去掉并计数。
//!
//! 全部块的文本按顺序拼起来，恰好等于输入的有损解码结果（单元测试断言这一点）。

use clairmap_contracts::ir::{BlockKind, Locator, TextOrigin};
use clairmap_contracts::worker::WireBlock;

/// 行组的软目标（字节）：在行尾达到它就收一块。
pub(crate) const SOFT_BLOCK_BYTES: usize = 16 * 1024;

/// 增量的有损 UTF-8 解码器。
#[derive(Debug, Default)]
pub(crate) struct Utf8Stream {
    /// 上一段末尾不完整的多字节序列（至多 3 字节）。
    pending: Vec<u8>,
}

impl Utf8Stream {
    /// 解码一段；`last` 为真时把剩下的不完整序列也换成 U+FFFD。
    pub(crate) fn decode(&mut self, bytes: &[u8], last: bool) -> String {
        let mut joined;
        let mut rest: &[u8] = if self.pending.is_empty() {
            bytes
        } else {
            joined = std::mem::take(&mut self.pending);
            joined.extend_from_slice(bytes);
            &joined
        };
        let mut out = String::with_capacity(rest.len());
        loop {
            match std::str::from_utf8(rest) {
                Ok(valid) => {
                    out.push_str(valid);
                    break;
                }
                Err(error) => {
                    let (valid, after) = rest.split_at(error.valid_up_to());
                    // valid 已经验证过是 UTF-8
                    out.push_str(std::str::from_utf8(valid).unwrap_or_default());
                    match error.error_len() {
                        Some(bad) => {
                            out.push(char::REPLACEMENT_CHARACTER);
                            rest = &after[bad..];
                        }
                        None => {
                            if last {
                                out.push(char::REPLACEMENT_CHARACTER);
                            } else {
                                self.pending = after.to_vec();
                            }
                            break;
                        }
                    }
                }
            }
        }
        out
    }
}

/// `s` 中不超过 `max` 字节的最长字符边界前缀的长度（至少一个字符，以免切不动）。
fn prefix_len(s: &str, max: usize) -> usize {
    if s.len() <= max {
        return s.len();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    if end == 0 {
        // 一个字符也放不下：至少给一个字符，由发出时的单块上限截断（emit 记 truncated_texts）
        s.chars().next().map_or(0, char::len_utf8)
    } else {
        end
    }
}

/// 行组切块器。
#[derive(Debug)]
pub(crate) struct TextChunker {
    decoder: Utf8Stream,
    soft: usize,
    hard: usize,
    /// 当前块的文本。
    text: String,
    /// 当前块第一个字符所在的行。
    start_line: u64,
    /// 当前块最后一个字符所在的行。
    end_line: u64,
    /// 下一个字符所在的行（从 1 起）。
    line: u64,
}

impl TextChunker {
    /// `max_block_text` 是任务给的单块文本上限（字节）。
    pub(crate) fn new(max_block_text: u32) -> Self {
        let hard = usize::try_from(max_block_text).unwrap_or(usize::MAX).max(1);
        Self {
            decoder: Utf8Stream::default(),
            soft: SOFT_BLOCK_BYTES.min(hard),
            hard,
            text: String::new(),
            start_line: 1,
            end_line: 1,
            line: 1,
        }
    }

    /// 喂一段字节，返回这段里凑满的块。
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Vec<WireBlock> {
        let decoded = self.decoder.decode(bytes, false);
        let mut out = Vec::new();
        self.push_text(&decoded, &mut out);
        out
    }

    /// 输入结束：冲出解码器剩下的字节与最后一块。
    pub(crate) fn finish(mut self) -> Vec<WireBlock> {
        let decoded = self.decoder.decode(&[], true);
        let mut out = Vec::new();
        self.push_text(&decoded, &mut out);
        self.take_block(&mut out);
        out
    }

    fn push_text(&mut self, decoded: &str, out: &mut Vec<WireBlock>) {
        for piece in decoded.split_inclusive('\n') {
            let mut rest = piece;
            while !rest.is_empty() {
                let room = self.hard - self.text.len();
                let take = if rest.len() <= room {
                    rest.len()
                } else if self.text.is_empty() {
                    prefix_len(rest, room)
                } else {
                    // 当前块放不下这一段：先收块，下一轮从空块开始
                    self.take_block(out);
                    continue;
                };
                let (head, tail) = rest.split_at(take);
                if self.text.is_empty() {
                    self.start_line = self.line;
                }
                self.text.push_str(head);
                self.end_line = self.line;
                rest = tail;
                if self.text.len() >= self.hard {
                    self.take_block(out);
                }
            }
            if piece.ends_with('\n') {
                self.line = self.line.saturating_add(1);
                if self.text.len() >= self.soft {
                    self.take_block(out);
                }
            }
        }
    }

    fn take_block(&mut self, out: &mut Vec<WireBlock>) {
        if self.text.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.text);
        let lines = u32::try_from(self.start_line)
            .ok()
            .zip(u32::try_from(self.end_line).ok());
        out.push(WireBlock {
            kind: BlockKind::Paragraph,
            text,
            locator: Locator {
                line_start: lines.map(|(start, _)| start),
                line_end: lines.map(|(_, end)| end),
                ..Locator::default()
            },
            parent: None,
            hidden: None,
            origin: TextOrigin::Native,
            confidence: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 按给定的分段喂入，返回全部块。
    fn chunk(input: &[u8], max_block_text: u32, step: usize) -> Vec<WireBlock> {
        let mut chunker = TextChunker::new(max_block_text);
        let mut blocks = Vec::new();
        for piece in input.chunks(step.max(1)) {
            blocks.extend(chunker.feed(piece));
        }
        blocks.extend(chunker.finish());
        blocks
    }

    fn joined(blocks: &[WireBlock]) -> String {
        blocks.iter().map(|block| block.text.as_str()).collect()
    }

    /// 每块非空、不超过上限、行号合理且单调；拼起来等于有损解码。
    fn assert_well_formed(input: &[u8], max_block_text: u32, step: usize) -> Vec<WireBlock> {
        let blocks = chunk(input, max_block_text, step);
        let expected = String::from_utf8_lossy(input);
        assert_eq!(joined(&blocks), expected, "step {step}");
        let mut last_end = 1;
        for block in &blocks {
            assert!(!block.text.is_empty());
            assert!(
                block.text.len() <= (max_block_text as usize).max(4),
                "{} > {max_block_text}",
                block.text.len()
            );
            let start = block.locator.line_start.expect("起始行");
            let end = block.locator.line_end.expect("结束行");
            assert!(
                start <= end && start >= last_end,
                "{start}..{end} after {last_end}"
            );
            // 块内的换行数与行号跨度一致（最后一个换行属于 end 行）
            let newlines = block.text.matches('\n').count() as u32;
            let trailing = u32::from(block.text.ends_with('\n'));
            assert_eq!(end - start, newlines - trailing);
            last_end = end;
            assert!(block.parent.is_none());
        }
        blocks
    }

    #[test]
    fn sbx_006_empty_input_yields_no_blocks() {
        assert!(chunk(b"", 1 << 20, 7).is_empty());
    }

    #[test]
    fn sbx_006_ascii_lines_are_grouped_with_line_numbers() {
        let input = b"first line\nsecond line\n\nfourth\n";
        for step in [1, 2, 3, 5, 64] {
            let blocks = assert_well_formed(input, 1 << 20, step);
            assert_eq!(blocks.len(), 1);
            assert_eq!(blocks[0].locator.line_start, Some(1));
            assert_eq!(blocks[0].locator.line_end, Some(4));
        }
        // 软目标在行尾收块
        let many: String = (0..5000).map(|i| format!("line {i}\n")).collect();
        let blocks = assert_well_formed(many.as_bytes(), 1 << 20, 4096);
        assert!(blocks.len() > 1);
        assert!(blocks.iter().all(|block| block.text.ends_with('\n')));
    }

    #[test]
    fn sbx_006_multibyte_characters_survive_every_split_point() {
        let input = "甲乙丙\n😀 emoji 和 ünïcödé\n末行没有换行".as_bytes();
        for step in 1..=9 {
            for max in [4, 5, 7, 16, 1 << 20] {
                assert_well_formed(input, max, step);
            }
        }
    }

    #[test]
    fn sbx_006_invalid_utf8_becomes_replacement_characters() {
        let input = b"ok\xff\xfe mid \xe4\xb8 tail \xe4\xb8";
        for step in 1..=6 {
            let blocks = assert_well_formed(input, 1 << 20, step);
            let text = joined(&blocks);
            assert!(text.contains('\u{FFFD}'));
            assert!(text.starts_with("ok"));
            assert!(text.contains(" tail "));
        }
        // 只有半个字符
        let blocks = assert_well_formed(b"\xe4", 64, 1);
        assert_eq!(joined(&blocks), "\u{FFFD}");
    }

    #[test]
    fn sbx_005_an_overlong_line_is_split_at_char_boundaries_without_loss() {
        let line = "长".repeat(10_000) + "x".repeat(5_000).as_str();
        let input = format!("{line}\nshort\n");
        for max in [7, 1000, 4096] {
            let blocks = assert_well_formed(input.as_bytes(), max, 1 << 20);
            assert!(blocks.len() > 1);
            assert!(blocks.iter().all(|block| block.text.len() <= max as usize));
        }
        // 上限小于一个字符：每块一个字符（发出时再按上限截断）
        let blocks = chunk("长长".as_bytes(), 2, 1);
        assert_eq!(blocks.len(), 2);
    }

    #[test]
    fn sbx_005_utf8_stream_keeps_incomplete_sequences_until_the_next_chunk() {
        let mut stream = Utf8Stream::default();
        let bytes = "é".as_bytes();
        assert_eq!(stream.decode(&bytes[..1], false), "");
        assert_eq!(stream.decode(&bytes[1..], false), "é");
        assert_eq!(stream.decode(&bytes[..1], true), "\u{FFFD}");
    }
}
