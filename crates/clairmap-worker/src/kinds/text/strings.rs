//! `clairmap.strings`（PRS-011，ADR-0035 D53 第 4 点）：未识别格式的字符串兜底。
//!
//! - 提取 ASCII（至少 6 个字符）、UTF-16LE（至少 6 个字符）、GBK（至少 4 个汉字）的可见字符串；
//! - 凑成至多 4 KiB 的 `paragraph` 块，`origin = strings`，每块一条字符串一行（`text_line` 不用：一块多条）；
//! - 定位：每块的 `source_span` 是它覆盖的原始字节区间（第一条字符串的起点到最后一条的终点）；行号按原始字节里的 `\n` 计；
//! - 文档标 `unparsed_format`；`detected` 是魔数族名或 `unknown`。
//!
//! 不做 Unicode 规范化、不去重（重复的字符串保留，命中定位靠偏移）。流式：一次只持有一个 4 KiB 块与当前正在攒的字符串。
//!
//! # 规则细节
//!
//! - ASCII：可打印 ASCII（0x20–0x7E）的连续串；
//! - UTF-16LE：从输入的偶数偏移起、高字节为 0 且低字节是可打印 ASCII 的连续单元（二进制里的 ASCII 宽字符串）；
//! - GBK：首字节 0x81–0xFE、第二字节 0x40–0xFE（不含 0x7F）的连续两字节序列，解码后至少 4 个字是汉字
//!   （CJK 统一表意文字与扩展 A）；四字节序列不认；
//! - 一条串到了 [`item_max`] 就先收成一条、再从下一个字节开新串（不丢、不算截断），所以一块不超过 4 KiB；
//! - 一次取数的最后一个字节留给下一段（两字节的序列可能跨段）；缓冲末尾的首字节是不是序列、没完的串，都留到下一段或输入结束再定。

use clairmap_contracts::common::Span;
use clairmap_contracts::ir::{BlockKind, Locator, QualityFlag, TextOrigin};
use clairmap_contracts::worker::{DoneStats, Task};

use super::blocks::{BlockEmitter, BlockSpec};
use super::encoding::strict_gb18030;
use super::plain::TextOutcome;
use super::source::{Source, SourceError};
use crate::frame::{ConnError, IrSink};

/// 一块的目标大小（D53 第 4 点）。
pub(crate) const STRINGS_BLOCK_BYTES: usize = 4096;

/// 各编码的最短长度（字符数）。
pub(crate) const MIN_ASCII_CHARS: usize = 6;
pub(crate) const MIN_UTF16_CHARS: usize = 6;
pub(crate) const MIN_GBK_CHARS: usize = 4;

/// 提取到的字符串的来源编码（定位与显示用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum StringKind {
    Ascii,
    Utf16Le,
    Gbk,
}

impl StringKind {
    /// 最短长度（ASCII / UTF-16 按字符，GBK 按两字节序列）。
    fn min_chars(self) -> usize {
        match self {
            StringKind::Ascii => MIN_ASCII_CHARS,
            StringKind::Utf16Le => MIN_UTF16_CHARS,
            StringKind::Gbk => MIN_GBK_CHARS,
        }
    }

    /// 一条串的原始字节上限：ASCII / UTF-16 4096 字节（解出至多 4096 字节文本），GBK 2048 字节（1024 个字，至多 3 KiB）。
    fn item_max(self) -> usize {
        match self {
            StringKind::Ascii | StringKind::Utf16Le => STRINGS_BLOCK_BYTES,
            StringKind::Gbk => STRINGS_BLOCK_BYTES / 2,
        }
    }
}

/// 字符串块的来源标记（`origin = strings`）。
pub(crate) const ORIGIN: TextOrigin = TextOrigin::Strings;

type Emit<'a> = dyn FnMut(BlockSpec) -> Result<bool, ConnError> + 'a;

fn is_printable(byte: u8) -> bool {
    (0x20..=0x7E).contains(&byte)
}

fn is_gbk_lead(byte: u8) -> bool {
    (0x81..=0xFE).contains(&byte)
}

fn is_gbk_trail(byte: u8) -> bool {
    (0x40..=0xFE).contains(&byte) && byte != 0x7F
}

fn is_ideograph(ch: char) -> bool {
    matches!(ch as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF)
}

fn line_no(line: u64) -> Option<u32> {
    u32::try_from(line).ok()
}

fn span_of(start: u64, end: u64) -> Option<Span> {
    let (Ok(start), Ok(end)) = (u32::try_from(start), u32::try_from(end)) else {
        return None;
    };
    (start < end).then_some(Span { start, end })
}

/// `clairmap.strings` 的入口：从 `source` 读二进制输入，产出字符串块。`detected` 是魔数族名（认不出为 `unknown`）。
/// 返回的 `quality` 含 `unparsed_format`。读取错误原样返回；配额用尽与发射器停止都不是错误：没读的字节由调用方计为略去。
pub(crate) fn parse<S: Source, Sink: IrSink>(
    source: &mut S,
    detected: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    task: &Task,
) -> Result<TextOutcome, ConnError> {
    let _ = (detected, task);
    let mut scanner = Scanner::new();
    let mut pack = Pack::new();
    let mut emitted = 0_u32;
    let mut carry: Vec<u8> = Vec::new();
    let mut base = 0_u64;
    loop {
        if emitter.stopped() {
            break;
        }
        let chunk = match source.next_chunk() {
            Ok(chunk) => chunk,
            Err(SourceError::Quota { .. }) => break,
            Err(SourceError::Io) => return Err(ConnError::Broken),
        };
        if chunk.is_empty() {
            break;
        }
        // 上一段留下的最后一个字节（偏移正是 `base`）接在这一段前面；这一段的最后一个字节留给下一段
        let mut buf = std::mem::take(&mut carry);
        buf.extend_from_slice(chunk);
        let scan_to = buf.len() - 1;
        scanner.scan(&buf, scan_to, base, &mut pack, &mut |spec| {
            let sent = emitter.emit(sink, spec)?.is_some();
            emitted += u32::from(sent);
            Ok(sent)
        })?;
        base += scan_to as u64;
        carry = buf[scan_to..].to_vec();
        if pack.stopped {
            break;
        }
    }
    // 输入结束：处理留下的那个字节，再把没完的串收尾
    if !emitter.stopped() && !pack.stopped {
        let buf = std::mem::take(&mut carry);
        scanner.scan(&buf, buf.len(), base, &mut pack, &mut |spec| {
            let sent = emitter.emit(sink, spec)?.is_some();
            emitted += u32::from(sent);
            Ok(sent)
        })?;
        scanner.finish(&mut pack, &mut |spec| {
            let sent = emitter.emit(sink, spec)?.is_some();
            emitted += u32::from(sent);
            Ok(sent)
        })?;
    }
    Ok(TextOutcome {
        stats: DoneStats {
            blocks: emitted,
            ..DoneStats::default()
        },
        quality: vec![QualityFlag::UnparsedFormat],
    })
}

/// 正在攒的一条串。
struct Run {
    kind: Option<StringKind>,
    start: u64,
    line: u64,
    /// 字符数（ASCII / UTF-16）或两字节序列数（GBK）。
    count: usize,
    /// 原始字节长度。
    len: usize,
    /// 攒的内容：ASCII / UTF-16 是解好的文本（都是 ASCII），GBK 是原始字节。
    data: Vec<u8>,
}

impl Run {
    fn new() -> Self {
        Self {
            kind: None,
            start: 0,
            line: 0,
            count: 0,
            len: 0,
            data: Vec::new(),
        }
    }

    fn is_open(&self) -> bool {
        self.kind.is_some()
    }
}

/// 攒块的缓冲：每条串一行，凑到 [`STRINGS_BLOCK_BYTES`] 就发。发射器停了之后不再攒、不再发（`stopped`）。
struct Pack {
    text: String,
    span_start: u64,
    span_end: u64,
    line_start: u64,
    line_end: u64,
    stopped: bool,
}

impl Pack {
    fn new() -> Self {
        Self {
            text: String::new(),
            span_start: 0,
            span_end: 0,
            line_start: 0,
            line_end: 0,
            stopped: false,
        }
    }

    fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// 放一条串；放不下就先把攒着的发出去。发射器停了返回假。
    fn push(
        &mut self,
        text: &str,
        start: u64,
        end: u64,
        line: u64,
        emit: &mut Emit<'_>,
    ) -> Result<bool, ConnError> {
        let cost = text.len() + usize::from(!self.is_empty());
        if !self.is_empty() && self.text.len() + cost > STRINGS_BLOCK_BYTES && !self.flush(emit)? {
            return Ok(false);
        }
        if self.is_empty() {
            self.span_start = start;
            self.line_start = line;
        } else {
            self.text.push('\n');
        }
        self.text.push_str(text);
        self.span_end = end;
        self.line_end = line;
        Ok(true)
    }

    /// 发出攒着的块；返回是否发出了（没有东西可发也算真；发射器停了为假并记下）。
    fn flush(&mut self, emit: &mut Emit<'_>) -> Result<bool, ConnError> {
        if self.is_empty() {
            return Ok(true);
        }
        let text = std::mem::take(&mut self.text);
        let sent = emit(BlockSpec {
            kind: BlockKind::Paragraph,
            text,
            locator: Locator {
                line_start: line_no(self.line_start),
                line_end: line_no(self.line_end),
                source_span: span_of(self.span_start, self.span_end),
                ..Locator::default()
            },
            parent: None,
            hidden: None,
            origin: ORIGIN,
            confidence: None,
        })?;
        self.stopped |= !sent;
        Ok(sent)
    }
}

/// 把 `data` 接到串 `run` 上（原始字节长度见 [`StringKind::item_max`] 的算法，计数加 `count`）；
/// 串到上限就先收成一条再开新串。
#[allow(
    clippy::too_many_arguments,
    reason = "内部函数：串、种类、位置、行号、内容、计数、块缓冲、发射口"
)]
fn extend(
    run: &mut Run,
    kind: StringKind,
    at: u64,
    line: u64,
    data: &[u8],
    raw_len: usize,
    count: usize,
    pack: &mut Pack,
    emit: &mut Emit<'_>,
) -> Result<(), ConnError> {
    if run.is_open() && run.len + raw_len > kind.item_max() {
        take(run, pack, emit)?;
    }
    if !run.is_open() {
        run.kind = Some(kind);
        run.start = at;
        run.line = line;
    }
    run.data.extend_from_slice(data);
    run.len += raw_len;
    run.count += count;
    Ok(())
}

/// 一条串结束：够长的收进块，不够长的丢掉。
fn take(run: &mut Run, pack: &mut Pack, emit: &mut Emit<'_>) -> Result<(), ConnError> {
    let kind = run.kind.unwrap_or(StringKind::Ascii);
    let data = std::mem::take(&mut run.data);
    let (start, len, line) = (run.start, run.len, run.line);
    *run = Run::new();
    if run_count(kind, &data) < kind.min_chars() {
        return Ok(());
    }
    let text = match kind {
        // 都是可打印 ASCII，from_utf8 不会失败；失败就当没有这条串
        StringKind::Ascii | StringKind::Utf16Le => String::from_utf8(data).ok(),
        StringKind::Gbk => strict_gb18030(&data)
            .filter(|text| text.chars().filter(|ch| is_ideograph(*ch)).count() >= MIN_GBK_CHARS),
    };
    let Some(text) = text else {
        return Ok(());
    };
    pack.push(&text, start, start + len as u64, line, emit)?;
    Ok(())
}

fn close(run: &mut Run, pack: &mut Pack, emit: &mut Emit<'_>) -> Result<(), ConnError> {
    if run.is_open() {
        take(run, pack, emit)?;
    }
    Ok(())
}

/// 三种串的扫描器，见模块文档。
struct Scanner {
    ascii: Run,
    utf16: Run,
    gbk: Run,
    /// GBK 两字节序列的第二个字节在下一个位置：到那里跳过。
    gbk_skip: bool,
    /// 当前行号（按原始字节里的 `\n` 计，从 1 起）。
    line: u64,
}

impl Scanner {
    fn new() -> Self {
        Self {
            ascii: Run::new(),
            utf16: Run::new(),
            gbk: Run::new(),
            gbk_skip: false,
            line: 1,
        }
    }

    /// 扫 `buf[..to]`（`to` 至多 `buf.len()`，看第二个字节时可以用 `buf[to]`），`base` 是 `buf[0]` 在输入里的偏移。
    /// 没完的串留着等下一段或 [`Self::finish`]。发射器停了就提前返回。
    fn scan(
        &mut self,
        buf: &[u8],
        to: usize,
        base: u64,
        pack: &mut Pack,
        emit: &mut Emit<'_>,
    ) -> Result<(), ConnError> {
        let to = to.min(buf.len());
        let line = &mut self.line;
        for i in 0..to {
            if buf[i] == 0x0A {
                *line += 1;
            }
            let at = base + i as u64;
            let byte = buf[i];
            let next = buf.get(i + 1).copied();
            let line = *line;
            // ASCII
            if is_printable(byte) {
                extend(
                    &mut self.ascii,
                    StringKind::Ascii,
                    at,
                    line,
                    &[byte],
                    1,
                    1,
                    pack,
                    emit,
                )?;
            } else {
                close(&mut self.ascii, pack, emit)?;
            }
            // UTF-16LE：只在偶数偏移上看，两字节一起
            if at.is_multiple_of(2) {
                match next {
                    Some(0) if is_printable(byte) => extend(
                        &mut self.utf16,
                        StringKind::Utf16Le,
                        at,
                        line,
                        &[byte],
                        2,
                        1,
                        pack,
                        emit,
                    )?,
                    _ => close(&mut self.utf16, pack, emit)?,
                }
            }
            // GBK：两字节序列
            if self.gbk_skip {
                self.gbk_skip = false;
            } else if let Some(second) = next
                && is_gbk_lead(byte)
                && is_gbk_trail(second)
            {
                self.gbk_skip = true;
                extend(
                    &mut self.gbk,
                    StringKind::Gbk,
                    at,
                    line,
                    &[byte, second],
                    2,
                    1,
                    pack,
                    emit,
                )?;
            } else if !(is_gbk_lead(byte) && next.is_none()) {
                // 首字节在缓冲末尾、看不到第二个字节：留到下一段再定
                close(&mut self.gbk, pack, emit)?;
            }
            if pack.stopped {
                return Ok(());
            }
        }
        Ok(())
    }

    /// 输入结束：三条没完的串收尾，攒着的块发出去。
    fn finish(&mut self, pack: &mut Pack, emit: &mut Emit<'_>) -> Result<(), ConnError> {
        close(&mut self.ascii, pack, emit)?;
        close(&mut self.utf16, pack, emit)?;
        close(&mut self.gbk, pack, emit)?;
        pack.flush(emit)?;
        Ok(())
    }
}

fn run_count(kind: StringKind, data: &[u8]) -> usize {
    match kind {
        StringKind::Gbk => data.len() / 2,
        _ => data.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::tests::{MemorySink, decode_blocks, limits};
    use crate::emit::{IrEmitter, Summary};

    pub(crate) fn task_for(input: &[u8]) -> Task {
        Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: clairmap_contracts::worker::TaskKind::Parse,
            input_len: input.len() as u64,
            input_sha256: crate::input::sha256_hex(input),
            format_hint: None,
            read_block: 65_536,
            limits: limits(),
            passwords: None,
            yara: None,
        }
    }

    /// 跑一遍 `clairmap.strings`，返回（全部块，结果，汇总）。`chunk` 是每次交出的字节数（0 为一次全部）。
    pub(crate) fn run_strings(
        input: &[u8],
        chunk: usize,
    ) -> (Vec<WireBlock>, TextOutcome, Summary) {
        let task = task_for(input);
        let mut source = super::super::source::tests::VecSource::chunked(input.to_vec(), chunk);
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let mut blocks = BlockEmitter::new(&mut emitter);
        let outcome = parse(&mut source, "unknown", &mut blocks, &mut sink, &task).expect("parse");
        let summary = emitter.finish(&mut sink).expect("finish");
        (decode_blocks(&sink.frames), outcome, summary)
    }

    use clairmap_contracts::worker::WireBlock;

    fn lines_of(blocks: &[WireBlock]) -> Vec<String> {
        blocks
            .iter()
            .flat_map(|b| b.text.split('\n'))
            .map(str::to_string)
            .collect()
    }

    // REQ: PRS-011
    #[test]
    fn prs_011_strings_limits_are_the_spec_values() {
        assert_eq!(STRINGS_BLOCK_BYTES, 4096);
        assert_eq!(MIN_ASCII_CHARS, 6);
        assert_eq!(MIN_UTF16_CHARS, 6);
        assert_eq!(MIN_GBK_CHARS, 4);
        assert_eq!(ORIGIN, TextOrigin::Strings);
    }

    // REQ: PRS-011
    #[test]
    fn prs_011_ascii_utf16le_and_gbk_strings_are_extracted_from_an_unknown_binary() {
        // 一个没有魔数的假二进制，夹着三种串
        let mut input: Vec<u8> = vec![0x00, 0x13, 0x37, 0x00, 0xFF, 0x01];
        let ascii_at = input.len();
        input.extend_from_slice(b"CREATE TABLE users (name TEXT)\n");
        input.extend_from_slice(&[0x00, 0x7F, 0x01, 0x02]);
        while !input.len().is_multiple_of(2) {
            input.push(0x00);
        }
        let utf16_at = input.len();
        for ch in "SecretKey!!".chars() {
            input.extend_from_slice(&[ch as u8, 0x00]);
        }
        input.extend_from_slice(&[0xDE, 0xAD, 0x00, 0x0A, 0x05]);
        let gbk_at = input.len();
        input.extend_from_slice(b"\xB0\xB2\xC8\xAB\xB7\xFE\xCE\xF1"); // 安全服务
        input.extend_from_slice(&[0x00, 0x01, 0x02, 0x03, 0x00]);
        assert_eq!(ascii_at, 6);
        assert_eq!(utf16_at, 42);
        assert_eq!(gbk_at % 2, 1, "GBK 串从奇数位起也要能认");

        let (blocks, outcome, summary) = run_strings(&input, 0);
        let lines = lines_of(&blocks);
        assert_eq!(
            lines,
            ["CREATE TABLE users (name TEXT)", "SecretKey!!", "安全服务"]
        );
        assert_eq!(outcome.quality, [QualityFlag::UnparsedFormat]);
        assert!(summary.quality.is_empty());
        assert!(
            blocks
                .iter()
                .all(|b| matches!(b.kind, BlockKind::Paragraph))
        );
        assert!(blocks.iter().all(|b| b.origin == TextOrigin::Strings));
        let span = |b: &WireBlock| b.locator.source_span.expect("span");
        // 一块：第一条串的起点到最后一条的终点；行号按 \n 计（三条串分别在第 1、2、3 行）
        assert_eq!(span(&blocks[0]).start as usize, ascii_at);
        assert_eq!(span(&blocks[0]).end as usize, gbk_at + 8);
        assert_eq!(
            (blocks[0].locator.line_start, blocks[0].locator.line_end),
            (Some(1), Some(3))
        );
        assert_eq!(outcome.stats.blocks as usize, blocks.len());
        // 分段喂入，结果一样
        for chunk in [1, 2, 3, 4, 5, 7, 13, 40] {
            let (again, _, _) = run_strings(&input, chunk);
            assert_eq!(lines_of(&again), lines, "分段 {chunk}");
            assert_eq!(span(&again[0]), span(&blocks[0]), "分段 {chunk}");
        }
    }

    // REQ: PRS-011
    #[test]
    fn prs_011_blocks_are_packed_to_4kib_and_long_runs_are_split_without_loss() {
        // 1000 条 26 字节的串：每块至多 4 KiB
        let mut input = Vec::new();
        for i in 0..1000 {
            input.extend_from_slice(format!("{i:08}abcdefghijklmnopqr").as_bytes());
            input.push(0x00);
        }
        let (blocks, outcome, summary) = run_strings(&input, 333);
        assert!((6..=8).contains(&blocks.len()), "{} 块", blocks.len());
        for block in &blocks {
            assert!(block.text.len() <= STRINGS_BLOCK_BYTES);
            assert!(!block.text.contains('\0'));
        }
        let lines = lines_of(&blocks);
        assert_eq!(lines.len(), 1000);
        assert_eq!(lines[0], "00000000abcdefghijklmnopqr");
        assert_eq!(lines[999], "00000999abcdefghijklmnopqr");
        assert!(summary.quality.is_empty(), "切块不是截断");
        assert_eq!(outcome.stats.blocks as usize, blocks.len());
        // 一条很长的串：按 4096 字节切成几条，一条不少；块区间单调
        let text = "x".repeat(3 * STRINGS_BLOCK_BYTES + 7);
        let input = format!("{text}\n").into_bytes();
        let (blocks, _, summary) = run_strings(&input, 10_000);
        let joined: String = lines_of(&blocks).concat();
        assert_eq!(joined, text);
        assert!(summary.quality.is_empty());
        let spans: Vec<_> = blocks
            .iter()
            .map(|b| b.locator.source_span.expect("span"))
            .collect();
        assert_eq!(spans[0].start, 0);
        for pair in spans.windows(2) {
            assert!(pair[0].end <= pair[1].start, "块区间单调");
        }
        assert_eq!(
            spans.last().unwrap().end as usize,
            3 * STRINGS_BLOCK_BYTES + 7
        );
        // GBK 长串：2048 字节一条，解出至多 3 KiB
        let gbk_long = b"\xBA\xBA\xD7\xD6".repeat(3000); // 汉字 × 3000，共 6000 个字
        let (blocks, _, summary) = run_strings(&gbk_long, 997);
        assert!(blocks.iter().all(|b| b.text.len() <= STRINGS_BLOCK_BYTES));
        assert_eq!(lines_of(&blocks).concat().chars().count(), 6000);
        assert!(summary.quality.is_empty());
    }

    // REQ: PRS-011
    #[test]
    fn prs_011_gbk_pairs_without_ideographs_and_short_runs_are_dropped() {
        // 两字节序列都对但解出来不是汉字（GBK 的 A9 A4 起是制表符）：不收
        let (blocks, _, _) = run_strings(&b"\xA9\xA4".repeat(12), 0);
        assert!(blocks.is_empty(), "没有汉字就不是 GBK 串");
        // 不足长度的串不收；正好够长度的收
        let (blocks, _, _) = run_strings(b"short\x00\x01exactly!\x00abcde", 0);
        assert_eq!(lines_of(&blocks), ["exactly!"]);
        let (blocks, _, _) = run_strings(b"\xBA\xBA\xD7\xD6\xBA\xBA", 0);
        assert!(blocks.is_empty(), "三个汉字不够");
        let (blocks, _, _) = run_strings(b"\xBA\xBA\xD7\xD6\xBA\xBA\xD7\xD6", 0);
        assert_eq!(lines_of(&blocks), ["汉字汉字"]);
        // 混了标点的 GBK 串：汉字够 4 个就整条收（A3 BA 是全角冒号）
        let (blocks, _, _) = run_strings(b"\xBA\xBA\xA3\xBA\xD7\xD6\xBA\xBA\xD7\xD6", 0);
        assert_eq!(lines_of(&blocks), ["汉：字汉字"]);
        // UTF-16 串不足 6 个字符不收；奇数位起的宽字符串不收（不对齐）
        let (blocks, _, _) = run_strings(b"A\x00B\x00C\x00", 0);
        assert!(blocks.is_empty(), "ABC 只有 3 个");
        let (blocks, _, _) = run_strings(b"h\x00e\x00l\x00l\x00o\x00!\x00", 0);
        assert_eq!(lines_of(&blocks), ["hello!"]);
        let (blocks, _, _) = run_strings(b"\x00h\x00e\x00l\x00l\x00o\x00!\x00", 0);
        assert!(blocks.is_empty(), "从奇数位起的宽字符串不对齐，不收");
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_strings_parser_stops_at_the_block_limit_and_reports_truncated() {
        let mut input = Vec::new();
        for i in 0..2000 {
            input.extend_from_slice(format!("string-{i:08}-pad\n").as_bytes());
        }
        let mut task = task_for(&input);
        task.limits.max_blocks = 5;
        let mut source = super::super::source::tests::VecSource::chunked(input, 97);
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let mut blocks = BlockEmitter::new(&mut emitter);
        let outcome = parse(&mut source, "unknown", &mut blocks, &mut sink, &task).expect("parse");
        let summary = emitter.finish(&mut sink).expect("finish");
        assert_eq!(decode_blocks(&sink.frames).len(), 5);
        assert_eq!(outcome.quality, [QualityFlag::UnparsedFormat]);
        assert_eq!(summary.quality, [QualityFlag::Truncated]);
        assert!(source.unread() > 0, "停下之后不再取数");
    }

    // REQ: PRS-011
    #[test]
    fn prs_011_empty_and_stringless_inputs_produce_no_blocks() {
        for input in [&b""[..], b"\x00\x01\x02", b"\xFF\xFF\xFF", b"\x81"] {
            let (blocks, outcome, summary) = run_strings(input, 1);
            assert!(blocks.is_empty());
            assert_eq!(outcome.stats.blocks, 0);
            assert_eq!(outcome.quality, [QualityFlag::UnparsedFormat]);
            assert!(summary.quality.is_empty());
        }
    }
}
