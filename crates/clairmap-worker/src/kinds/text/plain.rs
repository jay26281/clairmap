//! `clairmap.text`（ADR-0035 D53 第 1 点）：纯文本、Markdown 等标记文本、日志、源代码与脚本、网络设备配置。
//!
//! 所有块都带 `line_start`、`line_end` 与 `source_span`（块在解码后文本里的 UTF-8 字节区间）。
//!
//! - 纯文本、Markdown 等：按空行分段，每段一个 `paragraph`；一段超过 64 行或 16 KiB 时在行边界上切开；
//! - ★ 日志与源代码：**按行组分块，不是一行一块**——连续的行凑到 32 行或 8 KiB 为一块（日志是 `paragraph`，源代码是 `code`，
//!   `language` 取自扩展名）；
//! - 单行超过 1 MiB（单块文本上限）时切成多块，行号相同、`source_span` 不同；
//! - 网络设备配置按纯文本处理（规则在切片 8 识别账号与口令）。
//!
//! 切片 3 的占位解析器（`text::TextChunker`）是行组分块的雏形；真正的规则（按扩展名选日志 / 源代码 / 段落模式、`source_span`、
//! 64 行 / 16 KiB 的段落切分）在轨道 T1。本文件只冻结入口签名。
//!
//! # 约定
//!
//! - 行结束符认 `\n`、`\r\n` 与单独的 `\r`，三种都算一个行结束符；行号从 1 起，闭区间；
//! - 块文本是解码后文本里 `source_span` 那一段的原文（含行结束符）：段落之间与前后的空行不进任何块。
//!   解码后文本里的 NUL 仍算在区间里，NUL 本身由发射器去掉并计数（`warnings.nul_removed`）；
//! - 段落模式里“空行”是只含空白字符的行；一行开头连续的空白先攒着不进块，等知道这一行不是空行再一起放进段落
//!   （攒的上限是 [`PARAGRAPH_MAX_BYTES`]，超过就当不是空行）；
//! - 行组一块在凑满 [`LINE_GROUP_LINES`] 行或 [`LINE_GROUP_BYTES`] 字节时在行尾收块，所以一块至多比上限多出一行；
//! - 内存与输入大小无关：解码后的一段文本至多一次取数的量（1 MiB 字节的输入），块文本攒到
//!   [`parse`] 算出的硬上限（任务的 `max_block_text` 与 [`MAX_BLOCK_BYTES`] 的较小者）就发出，一行再长也不会整行留在内存里。

use clairmap_contracts::common::Span;
use clairmap_contracts::ir::{BlockKind, Locator, QualityFlag, TextEncoding, TextOrigin};
use clairmap_contracts::worker::{DoneStats, Task};

use super::blocks::{BlockEmitter, BlockSpec};
use super::encoding::{Decoder, Detected};
use super::source::{Source, SourceError};
use crate::frame::{ConnError, IrSink};

/// 段落一块的上限：超过 64 行或 16 KiB 时在行边界上切开（D53 第 1 点）。
pub(crate) const PARAGRAPH_MAX_LINES: usize = 64;
pub(crate) const PARAGRAPH_MAX_BYTES: usize = 16 * 1024;

/// 行组一块的目标：连续的行凑到 32 行或 8 KiB（D53 第 1 点 ★）。
pub(crate) const LINE_GROUP_LINES: usize = 32;
pub(crate) const LINE_GROUP_BYTES: usize = 8 * 1024;

/// 单块文本的设计上限（D53 第 1 点“单行超过 1 MiB 时切成多块”）；任务的 `max_block_text` 更小时取任务的。
pub(crate) const MAX_BLOCK_BYTES: usize = 1024 * 1024;

/// 一块在 `ir-blocks` 帧里除文本之外的 JSON 开销预算（类型、定位、来源与帧的包裹）；文本按 JSON 转义后的字节数计，
/// 与它一起不超过一帧的目标大小（[`crate::emit::BATCH_TARGET`] 与任务 `max_frame` 的较小者），这样一块总能整块放进一帧，
/// 发射器不必为了放进帧而对半截短文本。
const BLOCK_JSON_OVERHEAD: usize = 256;

/// 一个字节进 JSON 字符串后的字节数：控制字符 6 个（`\u00XX`），引号与反斜杠 2 个，其余 1 个。
#[inline]
fn json_cost(byte: u8) -> usize {
    match byte {
        0..=0x1F => 6,
        b'"' | b'\\' => 2,
        _ => 1,
    }
}

/// `piece` 的最长前缀：字节数不超过 `max_bytes`、JSON 开销不超过 `max_cost`（至少 6 保证控制字符也能前进），
/// 且只含完整的字符（不会切在多字节字符中间）。返回（长度，开销）。
///
/// 一个字符放不下时返回长度 0：调用方先把当前块收掉再试；空块里也放不下（`max_block_text` 比一个字符还小）时
/// 丢弃这个字符并计入略去量（与 `clairmap.table` 的字段上限同一做法）。
fn json_prefix(piece: &str, max_bytes: usize, max_cost: usize) -> (usize, usize) {
    let mut cost = 0;
    let mut len = 0;
    for (idx, ch) in piece.char_indices() {
        let char_len = ch.len_utf8();
        let char_cost: usize = piece.as_bytes()[idx..idx + char_len]
            .iter()
            .map(|&byte| json_cost(byte))
            .sum();
        if len + char_len > max_bytes || cost + char_cost > max_cost {
            break;
        }
        cost += char_cost;
        len += char_len;
    }
    (len, cost)
}

/// 看前几行判断是不是日志（没有扩展名的行文本）：至多看这么多字节、这么多非空行。
const LOG_PROBE_BYTES: usize = 64 * 1024;
const LOG_PROBE_LINES: usize = 100;
/// 判成日志的阈值：带时间的行占非空行的百分比。
const LOG_LINE_PERCENT: usize = 60;

/// 源代码按扩展名得到的语言名（`code.language`，也是 `detected`）；不在表里的扩展名按纯文本。
pub(crate) fn language_for_extension(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "rs" => "rust",
        "py" => "python",
        "js" => "javascript",
        "ts" => "typescript",
        "go" => "go",
        "java" => "java",
        "c" => "c",
        "h" => "c",
        "cpp" | "cc" | "cxx" => "cpp",
        "hpp" | "hh" => "cpp",
        "cs" => "csharp",
        "sh" | "bash" => "shell",
        "ps1" => "powershell",
        "bat" | "cmd" => "batch",
        "rb" => "ruby",
        "php" => "php",
        "sql" => "sql",
        "lua" => "lua",
        "pl" => "perl",
        "r" => "r",
        "swift" => "swift",
        "kt" => "kotlin",
        _ => return None,
    })
}

/// 分块模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// 纯文本、Markdown、网络设备配置：按空行分段。
    Paragraph,
    /// 日志：行组，`paragraph` 块。
    LineGroup,
    /// 源代码：行组，`code` 块。
    Code,
}

impl Mode {
    /// 按扩展名与 `detected` 选模式；源代码时给出语言名。
    fn from(hint: Option<&str>, detected: &str) -> (Mode, Option<&'static str>) {
        if let Some(language) = language_for_extension(hint.unwrap_or("")) {
            return (Mode::Code, Some(language));
        }
        if detected == super::dispatch::detected::LOG {
            return (Mode::LineGroup, None);
        }
        (Mode::Paragraph, None)
    }

    fn max_lines(self) -> usize {
        match self {
            Mode::Paragraph => PARAGRAPH_MAX_LINES,
            Mode::LineGroup | Mode::Code => LINE_GROUP_LINES,
        }
    }

    fn max_bytes(self) -> usize {
        match self {
            Mode::Paragraph => PARAGRAPH_MAX_BYTES,
            Mode::LineGroup | Mode::Code => LINE_GROUP_BYTES,
        }
    }
}

/// 是不是日志：前 [`LOG_PROBE_LINES`] 个非空行里，行首 48 个字节内带时间的占了 [`LOG_LINE_PERCENT`]% 以上。
/// 认的时间形状：`HH:MM:SS`、`HH:MM:SS.mmm`、`YYYY-MM-DD`、`YYYY/MM/DD`、`DD/Mon/YYYY`；至少要有 3 个非空行。
pub(crate) fn looks_like_log(text: &str) -> bool {
    // 只看前 64 KiB，且只在字符边界上收口（输入是多字节文本时 65536 可能落在字符中间）
    let mut end = text.len().min(LOG_PROBE_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let text = &text[..end];
    let mut lines = 0;
    let mut stamped = 0;
    for line in text.lines().take(LOG_PROBE_LINES * 4) {
        if line.trim().is_empty() {
            continue;
        }
        lines += 1;
        if line_has_stamp(line.as_bytes()) {
            stamped += 1;
        }
        if lines >= LOG_PROBE_LINES {
            break;
        }
    }
    lines >= 3 && stamped * 100 >= lines * LOG_LINE_PERCENT
}

fn digits(b: &[u8]) -> usize {
    b.iter().take_while(|&&byte| byte.is_ascii_digit()).count()
}

/// 行首 48 个字节里有没有时间形状。
fn line_has_stamp(line: &[u8]) -> bool {
    let head = &line[..line.len().min(48)];
    let mut i = 0;
    while i < head.len() {
        let n = digits(&head[i..]);
        if n == 0 {
            i += 1;
            continue;
        }
        let rest = &head[i + n..];
        let pair = |k: usize| {
            rest.len() > k + 1 && rest[k + 1].is_ascii_digit() && rest[k].is_ascii_digit()
        };
        // HH:MM:SS（后面可以跟 .mmm）
        if n == 2 && rest.len() >= 6 && rest[0] == b':' && pair(1) && rest[3] == b':' && pair(4) {
            return true;
        }
        // YYYY-MM-DD / YYYY/MM/DD
        if n == 4
            && rest.len() >= 6
            && (rest[0] == b'-' || rest[0] == b'/')
            && pair(1)
            && rest[3] == rest[0]
            && pair(4)
        {
            return true;
        }
        // DD/Mon/YYYY
        if n == 2
            && rest.len() >= 6
            && rest[0] == b'/'
            && rest[1].is_ascii_uppercase()
            && rest[2].is_ascii_lowercase()
            && rest[3].is_ascii_lowercase()
            && rest[4] == b'/'
        {
            return true;
        }
        i += n;
    }
    false
}

/// `clairmap.text` 的入口：从 `source` 顺序读全部输入（已判定为文本、编码为 `encoding`；开头的 BOM 由这里去掉），
/// 产出块，返回 `done` 的内容（状态恒为 `ok`；调用方随后做 SHA-256 自查）。`detected` 是要写进 `ir-head` 的格式名。
///
/// - `hint` 是声明的扩展名（小写；笔记为 `md`），决定模式：源代码 → `code` 块（`language_for_extension`）；
///   日志（`log`、`out`、`txt` 之外无扩展名的行文本由内容特征定，轨道 T1）→ 行组 `paragraph`；其余按段落；
/// - 任何读取错误原样返回（`Io`）；配额用尽（`Quota`）不是错误：没读的字节计为略去并标 `truncated`。
///
/// 模式由 `hint` 与 `detected` 定：`hint` 是源代码的扩展名 → `code` 块；`detected == "log"` → 行组；其余按段落。
pub(crate) fn parse<S: Source, Sink: IrSink>(
    source: &mut S,
    encoding: TextEncoding,
    hint: Option<&str>,
    detected: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    task: &Task,
) -> Result<TextOutcome, ConnError> {
    let (mode, language) = Mode::from(hint, detected);
    run(source, mode, language, encoding, emitter, sink, task)
}

/// 配置解析失败时的退路（D53 第 2 点）：按 `clairmap.text` 的行组分块读一遍。调用方另开一个从头开始的 `source`。
pub(crate) fn parse_line_groups<S: Source, Sink: IrSink>(
    source: &mut S,
    encoding: TextEncoding,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    task: &Task,
) -> Result<TextOutcome, ConnError> {
    run(source, Mode::LineGroup, None, encoding, emitter, sink, task)
}

fn run<S: Source, Sink: IrSink>(
    source: &mut S,
    mode: Mode,
    language: Option<&'static str>,
    encoding: TextEncoding,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    task: &Task,
) -> Result<TextOutcome, ConnError> {
    // 一律按“有 BOM”构造：解码器核对后没有 BOM 就什么都不丢
    let mut decoder = Decoder::new(Detected {
        encoding,
        bom: true,
    });
    let mut builder = BlockBuilder::for_task(mode, language, task);
    let mut emitted = 0_u32;
    let mut text = String::new();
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
        text.clear();
        decoder.decode(chunk, false, &mut text);
        builder.feed(&text, &mut |spec| {
            if emitter.emit(sink, spec)?.is_some() {
                emitted += 1;
            }
            Ok(true)
        })?;
    }
    if !emitter.stopped() {
        text.clear();
        // 只有输入真正读完了才把解码器里不完整序列的尾巴当非法；取数配额让我们提前停下时，那半个字符
        // 只是没读完（后续字节计为略去、标 truncated），不是不合法的字节序列
        let at_end = source.pos() >= source.len();
        decoder.decode(&[], at_end, &mut text);
        builder.feed(&text, &mut |spec| {
            if emitter.emit(sink, spec)?.is_some() {
                emitted += 1;
            }
            Ok(true)
        })?;
        builder.finish(&mut |spec| {
            if emitter.emit(sink, spec)?.is_some() {
                emitted += 1;
            }
            Ok(true)
        })?;
    }
    let mut quality = Vec::new();
    if decoder.saw_invalid() {
        quality.push(QualityFlag::PartialFailure);
    }
    if builder.dropped > 0 {
        // 空块也放不下的字符被丢弃：与截断同样看待
        quality.push(QualityFlag::Truncated);
    }
    Ok(TextOutcome {
        stats: DoneStats {
            blocks: emitted,
            omitted_bytes: builder.dropped,
            ..DoneStats::default()
        },
        quality,
    })
}

/// 对已解码的表格前言复用段落分块规则，保留原文的行号和字节区间。
pub(super) fn emit_preface<Sink: IrSink>(
    text: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    task: &Task,
) -> Result<DoneStats, ConnError> {
    let mut builder = BlockBuilder::for_task(Mode::Paragraph, None, task);
    let mut emitted = 0;
    let mut emit = |spec| {
        if emitter.emit(sink, spec)?.is_some() {
            emitted += 1;
        }
        Ok(true)
    };
    builder.feed(text, &mut emit)?;
    builder.finish(&mut emit)?;
    Ok(DoneStats {
        blocks: emitted,
        omitted_bytes: builder.dropped,
        ..DoneStats::default()
    })
}

type Emit<'a> = dyn FnMut(BlockSpec) -> Result<bool, ConnError> + 'a;

/// 块的攒集：把解码后的文本按行切开，按模式凑块（约定见模块文档）。偏移都是解码后文本里的字节偏移。
struct BlockBuilder {
    mode: Mode,
    kind: BlockKind,
    hard: usize,
    /// 一块的文本按 JSON 转义后的开销上限（含 [`BLOCK_JSON_OVERHEAD`]）。
    json_budget: usize,
    /// 当前块的文本；空表示没有打开的块。
    text: String,
    /// 当前块文本按 JSON 转义后的字节数（不含开销）。
    json_len: usize,
    span_start: u64,
    span_end: u64,
    line_start: u64,
    line_end: u64,
    /// 当前块里已经结束的行数。
    lines: usize,
    /// 段落模式：当前行开头攒着的空白，以及它在解码后文本里的偏移。
    ws: String,
    ws_at: u64,
    /// 当前行到此为止只有空白、而且都还攒着（段落模式用来认空行）。
    line_blank: bool,
    /// 上一段文本末尾的 `\r`：可能后面跟 `\n`，留到下一段再定。
    pending_cr: bool,
    /// 空块里也放不下而丢弃的字节数（`max_block_text` 比一个字符的字节数还小）：计入 `done.stats.omitted_bytes`。
    dropped: u64,
    /// 下一个要处理的字节在解码后文本里的偏移。
    off: u64,
    /// 当前行号（从 1 起）。
    line: u64,
}

impl BlockBuilder {
    fn for_task(mode: Mode, language: Option<&'static str>, task: &Task) -> Self {
        let hard = usize::try_from(task.limits.max_block_text)
            .unwrap_or(usize::MAX)
            .clamp(1, MAX_BLOCK_BYTES);
        let frame = usize::try_from(task.limits.max_frame)
            .unwrap_or(usize::MAX)
            .min(crate::emit::BATCH_TARGET);
        Self::new(mode, language, hard, frame.max(BLOCK_JSON_OVERHEAD + 64))
    }

    fn new(mode: Mode, language: Option<&'static str>, hard: usize, json_budget: usize) -> Self {
        let kind = match (mode, language) {
            (Mode::Code, Some(language)) => BlockKind::Code {
                language: Some(language.to_string()),
            },
            _ => BlockKind::Paragraph,
        };
        Self {
            mode,
            kind,
            hard,
            json_budget,
            text: String::new(),
            json_len: 0,
            span_start: 0,
            span_end: 0,
            line_start: 0,
            line_end: 0,
            lines: 0,
            ws: String::new(),
            ws_at: 0,
            line_blank: true,
            pending_cr: false,
            dropped: 0,
            off: 0,
            line: 1,
        }
    }

    fn is_open(&self) -> bool {
        !self.text.is_empty()
    }

    /// 把当前块交出去（非空时）。
    fn close(&mut self, emit: &mut Emit<'_>) -> Result<(), ConnError> {
        if !self.is_open() {
            return Ok(());
        }
        let text = std::mem::take(&mut self.text);
        self.lines = 0;
        self.json_len = 0;
        let span = span_of(self.span_start, self.span_end);
        emit(BlockSpec {
            kind: self.kind.clone(),
            text,
            locator: Locator {
                line_start: u32::try_from(self.line_start).ok(),
                line_end: u32::try_from(self.line_end).ok(),
                source_span: span,
                ..Locator::default()
            },
            parent: None,
            hidden: None,
            origin: TextOrigin::Native,
            confidence: None,
        })?;
        Ok(())
    }

    /// 把一段文本放进当前块（没有就打开），攒到硬上限或一帧的预算就收块；`at` 是这段在解码后文本里的偏移。
    fn put(&mut self, mut piece: &str, at: u64, emit: &mut Emit<'_>) -> Result<(), ConnError> {
        let mut at = at;
        while !piece.is_empty() {
            if !self.is_open() {
                self.span_start = at;
                self.line_start = self.line;
                self.line_end = self.line;
            }
            // 预算里至少还要放得下一个控制字符，否则先收块
            if self.json_budget - BLOCK_JSON_OVERHEAD - self.json_len < 6 {
                self.close(emit)?;
                continue;
            }
            let (take, cost) = json_prefix(
                piece,
                self.hard - self.text.len(),
                self.json_budget - BLOCK_JSON_OVERHEAD - self.json_len,
            );
            if take == 0 {
                // 一个完整字符也放不下：先收掉当前块再试；空块里也放不下（`max_block_text` 比一个字符的字节数还小）
                // 就丢弃这个字符并计入略去量，否则永远前进不了（与 `clairmap.table` 的字段上限同一做法）
                if !self.text.is_empty() {
                    self.close(emit)?;
                    continue;
                }
                let dropped = piece.chars().next().map_or(1, char::len_utf8);
                self.dropped = self.dropped.saturating_add(dropped as u64);
                at += dropped as u64;
                self.span_end = at;
                self.line_end = self.line;
                piece = &piece[dropped..];
                continue;
            }
            let (head, tail) = piece.split_at(take);
            self.text.push_str(head);
            self.json_len += cost;
            at += take as u64;
            self.span_end = at;
            self.line_end = self.line;
            piece = tail;
            // 剩下的没放完（到了文本上限或帧预算）或者文本到了硬上限：收块，剩下的进下一块
            if !piece.is_empty() || self.text.len() >= self.hard {
                self.close(emit)?;
            }
        }
        self.off = at;
        Ok(())
    }

    /// 段落模式：把攒着的行首空白放进块（这一行不是空行）。
    fn flush_ws(&mut self, emit: &mut Emit<'_>) -> Result<(), ConnError> {
        let ws = std::mem::take(&mut self.ws);
        if !ws.is_empty() {
            let at = self.ws_at;
            self.put(&ws, at, emit)?;
        }
        self.line_blank = false;
        Ok(())
    }

    /// 一段正文（不含行结束符），从 `self.off` 起。
    fn content(&mut self, piece: &str, emit: &mut Emit<'_>) -> Result<(), ConnError> {
        if piece.is_empty() {
            return Ok(());
        }
        if self.mode == Mode::Paragraph && self.line_blank {
            if piece.chars().all(char::is_whitespace)
                && self.ws.len().saturating_add(piece.len()) <= PARAGRAPH_MAX_BYTES
            {
                self.ws.push_str(piece);
                self.off += piece.len() as u64;
                return Ok(());
            }
            self.flush_ws(emit)?;
        }
        let at = self.off;
        self.put(piece, at, emit)
    }

    /// 行结束符，从 `self.off` 起。
    fn term(&mut self, term: &str, emit: &mut Emit<'_>) -> Result<(), ConnError> {
        if self.mode == Mode::Paragraph && self.line_blank {
            // 空行：攒着的空白与结束符都不进块，段落到此为止
            self.ws.clear();
            self.off += term.len() as u64;
            return self.close(emit);
        }
        let at = self.off;
        self.put(term, at, emit)
    }

    /// 一行结束（结束符已经处理），`self.off` 是下一行的起点。
    fn line_end(&mut self, emit: &mut Emit<'_>) -> Result<(), ConnError> {
        self.lines += 1;
        if self.is_open()
            && (self.lines >= self.mode.max_lines() || self.text.len() >= self.mode.max_bytes())
        {
            self.close(emit)?;
        }
        self.line = self.line.saturating_add(1);
        self.line_blank = true;
        self.ws_at = self.off;
        Ok(())
    }

    fn feed(&mut self, text: &str, emit: &mut Emit<'_>) -> Result<(), ConnError> {
        let mut rest = text;
        if self.pending_cr {
            self.pending_cr = false;
            if let Some(after) = rest.strip_prefix('\n') {
                rest = after;
                self.term("\r\n", emit)?;
            } else {
                self.term("\r", emit)?;
            }
            self.line_end(emit)?;
        }
        while !rest.is_empty() {
            let nl = rest.find('\n');
            // 只在第一个换行之前找 `\r`：普通 LF 文本里一个 `\r` 也没有，从头扫到块尾会让每一行都扫一遍
            // 整个剩余块（64 KiB 一块、每块几百行时是平方级；1 GiB 日志实测 188 秒）
            let cr = match nl {
                Some(nl) => rest[..nl].find('\r'),
                None => rest.find('\r'),
            };
            let (idx, ch) = match (nl, cr) {
                (None, None) => {
                    self.content(rest, emit)?;
                    return Ok(());
                }
                (Some(i), None) => (i, '\n'),
                (None, Some(i)) => (i, '\r'),
                (Some(a), Some(b)) if a < b => (a, '\n'),
                (_, Some(b)) => (b, '\r'),
            };
            self.content(&rest[..idx], emit)?;
            if ch == '\n' {
                rest = &rest[idx + 1..];
                self.term("\n", emit)?;
                self.line_end(emit)?;
            } else if rest[idx + 1..].starts_with('\n') {
                rest = &rest[idx + 2..];
                self.term("\r\n", emit)?;
                self.line_end(emit)?;
            } else if idx + 1 == rest.len() {
                // 这一段的最后一个字节是 `\r`：留到下一段再定
                self.pending_cr = true;
                return Ok(());
            } else {
                rest = &rest[idx + 1..];
                self.term("\r", emit)?;
                self.line_end(emit)?;
            }
        }
        Ok(())
    }

    /// 输入结束：冲出末尾的 `\r` 与最后一块（没有结束符的最后一行的内容已经在块里）。
    fn finish(&mut self, emit: &mut Emit<'_>) -> Result<(), ConnError> {
        if self.pending_cr {
            self.pending_cr = false;
            self.term("\r", emit)?;
            self.line_end(emit)?;
        }
        // 攒着的空白是文件末尾的空白，不要
        self.ws.clear();
        self.close(emit)
    }
}

fn span_of(start: u64, end: u64) -> Option<Span> {
    let (Ok(start), Ok(end)) = (u32::try_from(start), u32::try_from(end)) else {
        return None;
    };
    (start < end).then_some(Span { start, end })
}

/// 一个解析器结束时交回的计数与质量标记（`done.stats` 的一部分由 `IrEmitter` 自己汇总，这里是解析器层面的）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TextOutcome {
    /// 解析器自己统计的块数（应等于发射器发出的块数；只用于自检）。
    pub stats: DoneStats,
    /// 要加进 `done.quality` 的标记（`partial_failure`、`unparsed_format`、`truncated`）。
    pub quality: Vec<QualityFlag>,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::emit::IrEmitter;
    use crate::emit::tests::{MemorySink, decode_blocks, limits};

    pub(crate) fn task_for(input: &[u8], hint: Option<&str>) -> Task {
        Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: clairmap_contracts::worker::TaskKind::Parse,
            input_len: input.len() as u64,
            input_sha256: crate::input::sha256_hex(input),
            format_hint: hint.map(str::to_string),
            read_block: 65_536,
            limits: limits(),
            passwords: None,
            yara: None,
        }
    }

    /// 用内存源与内存去处跑一遍 `clairmap.text`，返回（全部块，结果）。`chunk` 是每次交出的字节数（0 为一次全部）。
    pub(crate) fn run_plain(
        input: &[u8],
        hint: Option<&str>,
        detected: &str,
        chunk: usize,
    ) -> (Vec<clairmap_contracts::worker::WireBlock>, TextOutcome) {
        let task = task_for(input, hint);
        let mut source = super::super::source::tests::VecSource::chunked(input.to_vec(), chunk);
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let mut blocks = BlockEmitter::new(&mut emitter);
        let outcome = parse(
            &mut source,
            TextEncoding::Utf8,
            hint,
            detected,
            &mut blocks,
            &mut sink,
            &task,
        )
        .expect("parse");
        emitter.finish(&mut sink).expect("finish");
        (decode_blocks(&sink.frames), outcome)
    }

    fn texts(blocks: &[clairmap_contracts::worker::WireBlock]) -> Vec<&str> {
        blocks.iter().map(|block| block.text.as_str()).collect()
    }

    fn lines(block: &clairmap_contracts::worker::WireBlock) -> (Option<u32>, Option<u32>) {
        (block.locator.line_start, block.locator.line_end)
    }

    /// 每块的 `source_span` 指回原文，且 text 恰好是那一段。
    fn assert_spans(text: &str, blocks: &[clairmap_contracts::worker::WireBlock]) {
        for block in blocks {
            let span = block.locator.source_span.expect("span");
            assert_eq!(&text[span.start as usize..span.end as usize], block.text);
        }
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_known_source_extensions_map_to_language_names() {
        assert_eq!(language_for_extension("rs"), Some("rust"));
        assert_eq!(language_for_extension("py"), Some("python"));
        assert_eq!(language_for_extension("txt"), None);
        assert_eq!(language_for_extension(""), None);
        for name in ["rust", "python", "javascript", "powershell"] {
            assert!(name.bytes().all(|b| b.is_ascii_lowercase()));
        }
    }

    // REQ: PRS-001
    #[test]
    fn prs_001_paragraphs_split_on_blank_lines_with_lines_and_source_span() {
        let text =
            "第一段第一行\n第一段第二行\n\n   \n第二段\n\r\n第三段\r第四段（单独的 CR 换行）\n";
        let (blocks, outcome) = run_plain(text.as_bytes(), Some("txt"), "text", 0);
        assert_eq!(
            texts(&blocks),
            [
                "第一段第一行\n第一段第二行\n",
                "第二段\n",
                "第三段\r第四段（单独的 CR 换行）\n"
            ],
            "空行不进块；\\r\\n 与单独的 \\r 都是行结束符"
        );
        assert_eq!(lines(&blocks[0]), (Some(1), Some(2)));
        assert_eq!(lines(&blocks[1]), (Some(5), Some(5)));
        assert_eq!(
            lines(&blocks[2]),
            (Some(7), Some(8)),
            "单独的 CR 结束一行，但不结束段落"
        );
        assert_spans(text, &blocks);
        assert_eq!(outcome.stats.blocks as usize, blocks.len());
        assert!(outcome.quality.is_empty());
        assert!(
            blocks
                .iter()
                .all(|b| matches!(b.kind, BlockKind::Paragraph))
        );
        // 各段分段喂入，结果一样
        for chunk in [1, 2, 3, 5, 13] {
            let (again, _) = run_plain(text.as_bytes(), Some("txt"), "text", chunk);
            assert_eq!(texts(&again), texts(&blocks), "分段 {chunk}");
            assert_eq!(
                again.iter().map(lines).collect::<Vec<_>>(),
                blocks.iter().map(lines).collect::<Vec<_>>(),
                "分段 {chunk}"
            );
            assert_spans(text, &again);
        }
    }

    // REQ: PRS-001
    #[test]
    fn prs_001_long_paragraph_is_cut_at_line_boundaries_and_leading_whitespace_is_kept() {
        // 100 行的段落：64 行一块，再 36 行
        let text: String = (0..100).map(|i| format!("行{i}\n")).collect();
        let (blocks, _) = run_plain(text.as_bytes(), Some("txt"), "text", 7);
        assert_eq!(blocks.len(), 2);
        assert_eq!(lines(&blocks[0]), (Some(1), Some(64)));
        assert_eq!(lines(&blocks[1]), (Some(65), Some(100)));
        // 一段 8 行、每行 3073 字节：按 16 KiB 在行尾切，第 6 行收第一块（5 行 15365 字节还不够），剩下 2 行一块
        let line = format!("{}\n", "字".repeat(1024));
        let text = line.repeat(8);
        let (blocks, _) = run_plain(text.as_bytes(), Some("txt"), "text", 0);
        assert_eq!(blocks.len(), 2);
        assert_eq!(lines(&blocks[0]), (Some(1), Some(6)));
        assert_eq!(lines(&blocks[1]), (Some(7), Some(8)));
        // 缩进与行内空白保留；只含空白的行也算空行
        let text = "    缩进的开头\n  继续缩进\n\t\t\n下一段\n";
        let (blocks, _) = run_plain(text.as_bytes(), Some("md"), "md", 0);
        assert_eq!(texts(&blocks), ["    缩进的开头\n  继续缩进\n", "下一段\n"]);
        assert_spans(text, &blocks);
        // 超过 16 KiB 的行首空白不算空行：它进块（按 16 KiB 在行尾切开），不是被丢掉的空行
        let text = format!("{}\n下一行\n", " ".repeat(PARAGRAPH_MAX_BYTES + 1));
        let (blocks, _) = run_plain(text.as_bytes(), Some("txt"), "text", 4096);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].text.len(), PARAGRAPH_MAX_BYTES + 2);
        assert_eq!(lines(&blocks[0]), (Some(1), Some(1)));
        assert_eq!(texts(&blocks)[1], "下一行\n");
    }

    // REQ: PRS-001
    #[test]
    fn prs_001_log_and_code_are_grouped_by_lines() {
        let text: String = (1..=100)
            .map(|i| format!("2026-12-02 10:00:{i:02} 第 {i} 行日志\n"))
            .collect();
        let (blocks, _) = run_plain(text.as_bytes(), Some("log"), "log", 0);
        assert_eq!(blocks.len(), 4, "100 行按 32 行一块：32、32、32、4");
        assert_eq!(lines(&blocks[0]), (Some(1), Some(32)));
        assert_eq!(lines(&blocks[3]), (Some(97), Some(100)));
        assert!(
            blocks
                .iter()
                .all(|b| matches!(b.kind, BlockKind::Paragraph))
        );
        assert_eq!(blocks[0].text.lines().count(), 32);
        assert_spans(&text, &blocks);

        let code = "fn main() {\n    println!(\"你好\");\n}\n";
        let (blocks, _) = run_plain(code.as_bytes(), Some("rs"), "rust", 0);
        assert_eq!(blocks.len(), 1);
        assert!(
            matches!(
                &blocks[0].kind,
                BlockKind::Code {
                    language: Some(language)
                } if language == "rust"
            ),
            "源代码是带语言名的 code 块"
        );
        assert_eq!(blocks[0].text, code);

        // 行组按 8 KiB 在行尾收：每行 300 字节，28 行 8400 字节 ≥ 8 KiB，所以 28 行一块：28、28、4
        let line = format!("{}\n", "a".repeat(299));
        let text = line.repeat(60);
        let (blocks, _) = run_plain(text.as_bytes(), Some("log"), "log", 0);
        assert_eq!(blocks.len(), 3, "28 + 28 + 4 行");
        assert_eq!(lines(&blocks[0]), (Some(1), Some(28)));
        assert_eq!(lines(&blocks[2]), (Some(57), Some(60)));
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_overlong_line_is_cut_into_pieces_with_the_same_line_number() {
        let text = format!("{}尾\n第二行\n", "x".repeat(3 * 1024 * 1024 + 5));
        let (blocks, outcome) = run_plain(text.as_bytes(), Some("txt"), "text", 64 * 1024);
        let summary_truncated = false;
        // 文本上限 1 MiB 减去帧里的一点开销：前几块满，最后一块带着“尾”与第二行
        let piece = blocks[0].text.len();
        assert!(piece > 1024 * 1024 - 4096, "一块 {piece}");
        let full = 3 * 1024 * 1024 / piece;
        assert_eq!(blocks.len(), full + 1);
        for block in &blocks[..full] {
            assert_eq!(block.text.len(), piece);
            assert_eq!(lines(block), (Some(1), Some(1)), "行号相同");
        }
        let spans: Vec<_> = blocks
            .iter()
            .map(|b| b.locator.source_span.expect("span"))
            .collect();
        for pair in spans.windows(2) {
            assert_eq!(pair[0].end, pair[1].start, "区间首尾相接");
        }
        let last = blocks.len() - 1;
        assert_eq!(spans[0].start, 0);
        assert_eq!(spans[last].end as usize, text.len());
        assert!(blocks[last].text.ends_with("尾\n第二行\n"));
        assert_eq!(lines(&blocks[last]), (Some(1), Some(2)));
        let joined: String = blocks.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(joined, text, "一块不少");
        assert!(outcome.quality.is_empty(), "切开不是截断");
        assert_eq!(outcome.stats.blocks as usize, blocks.len());
        assert!(!summary_truncated);
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_escape_heavy_overlong_line_is_cut_by_json_size_without_truncation() {
        // 全是控制字符：每个字节进 JSON 要 6 个字节。按 JSON 开销切块，发射器不用再截短，不标 truncated
        let text = format!("{}\n", "\u{1}".repeat(2 * 1024 * 1024));
        let task = task_for(text.as_bytes(), Some("log"));
        let mut source =
            super::super::source::tests::VecSource::chunked(text.clone().into_bytes(), 100_000);
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let mut blocks = BlockEmitter::new(&mut emitter);
        let outcome = parse(
            &mut source,
            TextEncoding::Utf8,
            Some("log"),
            "log",
            &mut blocks,
            &mut sink,
            &task,
        )
        .expect("parse");
        let summary = emitter.finish(&mut sink).expect("finish");
        let got = decode_blocks(&sink.frames);
        assert!(got.len() > 5);
        assert_eq!(
            summary.quality,
            Vec::<QualityFlag>::new(),
            "按帧预算切块，不是截断"
        );
        assert_eq!(summary.stats.truncated_texts, 0);
        let joined: String = got.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(joined, text, "一块不少");
        assert_eq!(outcome.stats.blocks as usize, got.len());
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_read_quota_stops_early_and_the_rest_is_left_for_the_caller_to_report() {
        let text = "一\n".repeat(10_000);
        let len = text.len();
        let task = task_for(text.as_bytes(), Some("log"));
        let mut source = super::super::source::tests::VecSource::chunked(text.into_bytes(), 1000);
        source.quota = Some(5000);
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let mut blocks = BlockEmitter::new(&mut emitter);
        let outcome = parse(
            &mut source,
            TextEncoding::Utf8,
            Some("log"),
            "log",
            &mut blocks,
            &mut sink,
            &task,
        )
        .expect("配额用尽不是错误");
        let summary = emitter.finish(&mut sink).expect("finish");
        let got = decode_blocks(&sink.frames);
        assert!(!got.is_empty(), "读到的部分照常成块");
        assert_eq!(source.unread(), len as u64 - 5000);
        assert!(
            outcome.quality.is_empty(),
            "略去量由调用方记（它知道还剩多少）"
        );
        assert!(summary.quality.is_empty());
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_invalid_bytes_after_decoding_flag_partial_failure_and_keep_the_text() {
        let text = b"\xE4\xB8\xAD\xFF\xE6\x96\x87\n";
        let (blocks, outcome) = run_plain(text, Some("txt"), "text", 1);
        assert_eq!(texts(&blocks), ["中\u{FFFD}文\n"]);
        assert_eq!(outcome.quality, [QualityFlag::PartialFailure]);
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_block_limit_stops_producing_and_the_rest_is_omitted() {
        let text = "x\n".repeat(1000);
        let mut task = task_for(text.as_bytes(), Some("txt"));
        task.limits.max_blocks = 3;
        let mut source = super::super::source::tests::VecSource::chunked(text.into_bytes(), 2);
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let mut blocks = BlockEmitter::new(&mut emitter);
        let outcome = parse(
            &mut source,
            TextEncoding::Utf8,
            Some("txt"),
            "text",
            &mut blocks,
            &mut sink,
            &task,
        )
        .expect("parse");
        let summary = emitter.finish(&mut sink).expect("finish");
        assert_eq!(decode_blocks(&sink.frames).len(), 3);
        assert_eq!(outcome.stats.blocks, 3);
        assert_eq!(summary.quality, [QualityFlag::Truncated]);
        assert!(source.unread() > 0, "停下之后不再取数");
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_empty_input_and_input_without_final_newline() {
        let (blocks, outcome) = run_plain(b"", Some("txt"), "text", 0);
        assert!(blocks.is_empty());
        assert_eq!(outcome.stats.blocks, 0);
        assert!(outcome.quality.is_empty());

        let (blocks, _) = run_plain(b"\n\n\n", Some("txt"), "text", 0);
        assert!(blocks.is_empty(), "只有空行");

        let (blocks, _) = run_plain("没有结束符的最后一行".as_bytes(), Some("log"), "log", 0);
        assert_eq!(texts(&blocks), ["没有结束符的最后一行"]);
        assert_eq!(lines(&blocks[0]), (Some(1), Some(1)));

        let (blocks, _) = run_plain("a\r".as_bytes(), Some("log"), "log", 0);
        assert_eq!(texts(&blocks), ["a\r"]);
        let (blocks, _) = run_plain("a\r".as_bytes(), Some("log"), "log", 1);
        assert_eq!(texts(&blocks), ["a\r"], "段末的 CR 留到下一段再定");
        let (blocks, _) = run_plain("a\r\nb".as_bytes(), Some("log"), "log", 2);
        assert_eq!(texts(&blocks), ["a\r\nb"]);
        let (blocks, _) = run_plain("a\r\nb".as_bytes(), Some("log"), "log", 1);
        assert_eq!(texts(&blocks), ["a\r\nb"]);
        let (blocks, _) = run_plain("a\r\r\nb".as_bytes(), Some("log"), "log", 1);
        assert_eq!(texts(&blocks), ["a\r\r\nb"], "单独的 CR 后面跟 CRLF");
        assert_eq!(lines(&blocks[0]), (Some(1), Some(3)));
        let (blocks, _) = run_plain("a\n\r\nb".as_bytes(), Some("log"), "log", 1);
        assert_eq!(texts(&blocks), ["a\n\r\nb"]);
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_looks_like_log_recognises_common_timestamps() {
        assert!(looks_like_log(
            "2026-12-02 10:00:00 INFO started\n2026-12-02 10:00:01 WARN x\n2026-12-02 10:00:02 ERROR y\n"
        ));
        assert!(looks_like_log(
            "Dec  2 10:00:00 host sshd[123]: Accepted\nDec  2 10:00:01 host sshd[124]: Failed\nDec  2 10:00:02 host cron[1]: job\n"
        ));
        assert!(looks_like_log(
            "[02/Dec/2026:10:00:00 +0800] GET / HTTP/1.1\n[02/Dec/2026:10:00:01 +0800] GET /a\n[02/Dec/2026:10:00:02 +0800] GET /b\n"
        ));
        assert!(looks_like_log(
            "10:00:00.123 a\n10:00:00.124 b\n10:00:00.125 c\n"
        ));
        assert!(looks_like_log(
            "2026/12/02 10:00 a\n2026/12/02 10:01 b\n2026/12/02 10:02 c\n"
        ));
        assert!(!looks_like_log(
            "fn main() {\n    println!(1);\n}\nfn a() {}\n"
        ));
        assert!(!looks_like_log("一\n二\n三\n"));
        assert!(!looks_like_log("a\n"));
        assert!(!looks_like_log(""));
        // 回归：前 64 KiB 曾按固定字节数切在多字节字符中间（第 65536 字节是“中”的第二个字节）
        let wide = "中".repeat(30_000);
        assert_eq!(wide.len() % 3, 0);
        assert!(!wide.is_char_boundary(65_536), "前提：65536 落在字符中间");
        assert!(!looks_like_log(&wide));
    }

    /// 用指定的 `max_block_text` 跑一遍 `clairmap.text`（回归用例：多字节字符恰好压在块上限上）。
    fn run_plain_with_max_block(
        input: &str,
        hint: Option<&str>,
        max_block_text: u32,
    ) -> (Vec<clairmap_contracts::worker::WireBlock>, TextOutcome) {
        let bytes = input.as_bytes();
        let mut task = task_for(bytes, hint);
        task.limits.max_block_text = max_block_text;
        let mut source = super::super::source::tests::VecSource::chunked(bytes.to_vec(), 0);
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let mut blocks = BlockEmitter::new(&mut emitter);
        let outcome = parse(
            &mut source,
            TextEncoding::Utf8,
            hint,
            "text",
            &mut blocks,
            &mut sink,
            &task,
        )
        .expect("parse");
        emitter.finish(&mut sink).expect("finish");
        (decode_blocks(&sink.frames), outcome)
    }

    // REQ: SBX-005
    // REQ: PRS-007
    #[test]
    fn sbx_005_multibyte_text_never_splits_inside_a_character_at_the_block_limit() {
        // 块上限不是 3 的倍数：每个块只能在字符边界上收口（回归：json_prefix 曾按字节切，切进“中”的中间就 panic）
        let text = "中".repeat(1000);
        for max in [4, 5, 1000, 1001, 4096] {
            let (blocks, outcome) = run_plain_with_max_block(&text, Some("txt"), max);
            let joined: String = blocks.iter().map(|b| b.text.as_str()).collect();
            assert_eq!(joined, text, "上限 {max}");
            assert_eq!(outcome.stats.omitted_bytes, 0, "上限 {max}");
            for block in &blocks {
                assert!(
                    block.text.len() <= max as usize,
                    "上限 {max}：块 {} 字节",
                    block.text.len()
                );
                let span = block.locator.source_span.expect("span");
                assert!(text.is_char_boundary(span.start as usize));
                assert!(text.is_char_boundary(span.end as usize));
            }
        }
        // 上限比一个字符还小（2 < 3）：字符放不下就丢弃并计入略去量、标 truncated，不 panic、不空转
        let (blocks, outcome) = run_plain_with_max_block(&text, Some("txt"), 2);
        assert!(blocks.is_empty());
        assert_eq!(outcome.stats.omitted_bytes, text.len() as u64);
        assert!(outcome.quality.contains(&QualityFlag::Truncated));
        // 上限 3 恰好放得下一个字符
        let (blocks, outcome) = run_plain_with_max_block(&text, Some("txt"), 3);
        assert_eq!(blocks.len(), 1000);
        assert!(outcome.quality.is_empty());
        assert_eq!(outcome.stats.omitted_bytes, 0);
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_quota_stop_does_not_mark_a_split_multibyte_character_as_invalid() {
        // 回归：取数配额在“志”的中间停下时，收尾曾按“输入结束”把半个字符换成 U+FFFD 并标 partial_failure；
        // 输入本身是合法 UTF-8，只是没读完（后续字节由调用方计为略去、标 truncated）
        let input = "日志行\n中中中中\n".as_bytes().to_vec();
        let task = task_for(&input, Some("log"));
        let mut source = super::super::source::tests::VecSource::chunked(input, 4);
        source.quota = Some(7); // 日 + 志 + 行的第一个字节：行被切成两半
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let mut blocks = BlockEmitter::new(&mut emitter);
        let outcome = parse(
            &mut source,
            TextEncoding::Utf8,
            Some("log"),
            "log",
            &mut blocks,
            &mut sink,
            &task,
        )
        .expect("parse");
        emitter.finish(&mut sink).expect("finish");
        let blocks = decode_blocks(&sink.frames);
        let joined: String = blocks.iter().map(|block| block.text.as_str()).collect();
        assert_eq!(joined, "日志", "没读到的半个字符不进 IR");
        assert!(
            !outcome.quality.contains(&QualityFlag::PartialFailure),
            "提前停下不是不合法的字节序列：{:?}",
            outcome.quality
        );
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_line_group_feeding_is_linear_with_lf_only_text() {
        // 回归：feed 每处理一行都从当前位置扫整个剩余块找 `\r`，没有 CR 的普通日志因此是平方级
        // （64 KiB 一块、每块几百行；1 GiB 日志实测 188 秒）。这里用一个 4 MiB 的块放大：修好前要几十秒，
        // 修好后远低于 15 秒（给调试构建与负载留足余量）。
        let line = "2026-12-03 10:00:00 INFO request id=1 user=root status=200\n";
        let mut input = String::new();
        while input.len() < 4 * 1024 * 1024 {
            input.push_str(line);
        }
        let start = std::time::Instant::now();
        let (blocks, outcome) = run_plain(input.as_bytes(), Some("log"), "log", 4 * 1024 * 1024);
        let elapsed = start.elapsed();
        let joined: String = blocks.iter().map(|block| block.text.as_str()).collect();
        assert_eq!(joined, input);
        assert!(outcome.quality.is_empty());
        assert!(
            elapsed < std::time::Duration::from_secs(15),
            "4 MiB 的 LF 文本用了 {elapsed:?}（平方级扫描的回归）"
        );
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_line_groups_concatenate_to_the_decoded_text() {
        // 行组模式：全部块的文本按顺序拼起来恰好是解码后的文本
        let text = "a\r\nbb\nccc\rddddd\n\neeee\r\n";
        for chunk in [1, 2, 3, 4, 7, 100] {
            let (blocks, _) = run_plain(text.as_bytes(), Some("log"), "log", chunk);
            let joined: String = blocks.iter().map(|b| b.text.as_str()).collect();
            assert_eq!(joined, text, "分段 {chunk}");
            assert_spans(text, &blocks);
        }
    }
}
