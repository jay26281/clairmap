//! `clairmap.table`（ADR-0035 D53 第 3 点）：csv、tsv。
//!
//! - 一份文件一个 `table` 块，单元格是它的 `table_cell` 子块（`row`、`column` 从 0 起），空单元格不产出；
//! - tsv 用制表符；csv 在 `,`、`;`、制表符、`|` 里按前 64 行的列数一致性选分隔符；
//! - 定位用行号；`cell`（A1 表示法）留给工作簿；
//! - 百万行 CSV（评测集）：流式处理，内存只持有一行与攒批的块；行数或输出到了限额即停并标 `truncated`、报告略去量。
//!
//! # 实现
//!
//! 自写的逐字符状态机（RFC 4180 的引号规则，与 Python `csv` 的宽松处理一致：引号后紧跟的字符并入字段，不闭合的引号读到
//! 文件尾为止并标 `partial_failure`）。不用 `csv` crate：它把整条记录攒在输出缓冲里、也不给字段在输入里的位置，超宽行与
//! 超长字段的内存上界要自己另做。记录结束符：`\n`、`\r\n`、单独的 `\r` 都算记录结束（引号内的原样保留）。
//!
//! 行列数：`table` 块先于单元格发出，而流式产出时行列数事先不知道。办法是把单元格先攒在内存里（估算上限
//! [`TABLE_BUFFER_MAX_BYTES`]），输入结束再发 `table` 与全部单元格，行列数精确——日常导出的表格都在这个范围内；
//! 超过上限的大表改为流式：此时发 `rows = 0`、`columns = 0`、不带 `line_end` 与 `source_span` 的 `table` 块，含义是
//! “流式产出，行列数未知”，单元格照常产出。内存有界：一个字段（至多 [`FIELD_MAX_BYTES`]）、攒批的单元格、一段解码后的文本。
//!
//! 限额：字段文本超过 `max_block_text`（至多 [`FIELD_MAX_BYTES`]）的部分丢掉并记 `truncated`；块数或输出到了上限
//! （发射器停止）就不再取数，没处理的输入按字节计入略去量；取数配额用尽同理。不 panic、不无界分配。
//!
//! 坐标 `row`、`column` 与行号都是 `u32`，`source_span` 的偏移也是 `u32`：解码后文本超过 4 GiB 时，超出的单元格不带
//! `source_span`（契约的限制，记入报告）。

use clairmap_contracts::common::Span;
use clairmap_contracts::ir::{BlockKind, Locator, QualityFlag, TextEncoding, TextOrigin};
use clairmap_contracts::worker::{DoneStats, Task};

use super::blocks::{BlockEmitter, BlockNo, BlockSpec};
use super::encoding::{Decoder, Detected};
use super::plain::{self, TextOutcome};
use super::source::{Source, SourceError};
use crate::frame::{ConnError, IrSink};

/// csv 选分隔符时看的前几行。
pub(crate) const DELIMITER_PROBE_ROWS: usize = 64;

/// 候选分隔符（D53 第 3 点）。
pub(crate) const DELIMITERS: &[char] = &[',', ';', '\t', '|'];

/// 选分隔符时最多解码的前缀（字节）：前 64 行通常只占几 KiB，超过这个长度的行不参与判定。
pub(crate) const PROBE_BYTES: usize = 64 * 1024;

/// 单元格文本的保存上限（字节）：实际取它与任务 `max_block_text` 的较小者，超出的部分丢掉并标 `truncated`。
pub(crate) const FIELD_MAX_BYTES: usize = 1024 * 1024;

/// 为了给出精确行列数而缓存的单元格的估算内存上限（字节）：文本长度加每个单元格的固定开销。
pub(crate) const TABLE_BUFFER_MAX_BYTES: usize = 8 * 1024 * 1024;

/// 缓存一个单元格的估算开销（结构体与 `String` 堆分配的余量）。
const CELL_OVERHEAD: usize = 64;

/// 表格格式（也是 `detected` 的取值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TableFormat {
    Csv,
    Tsv,
}

impl TableFormat {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            TableFormat::Csv => "csv",
            TableFormat::Tsv => "tsv",
        }
    }

    /// 扩展名 → 格式（没有为 `None`；`.csv` 以外的扩展名不会到这里）。
    pub(crate) fn for_extension(extension: &str) -> Option<Self> {
        Some(match extension {
            "csv" => TableFormat::Csv,
            "tsv" => TableFormat::Tsv,
            _ => return None,
        })
    }
}

/// 表头在去 BOM 的解码文本中的字节起点，以及原文行号。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TableStart {
    pub(super) offset: usize,
    pub(super) line: u32,
}

impl Default for TableStart {
    fn default() -> Self {
        Self { offset: 0, line: 1 }
    }
}

/// 嗅探只用完整的单行 TSV 记录。保留空格和空字段，只有字段开头的双引号才开始引用。
pub(super) fn tsv_columns(mut row: &str) -> Option<Vec<&str>> {
    let mut columns = Vec::new();
    loop {
        let end = if let Some(quoted) = row.strip_prefix('"') {
            let mut quotes = quoted.match_indices('"').peekable();
            let end = loop {
                let (index, _) = quotes.next()?;
                if quotes.next_if(|(next, _)| *next == index + 1).is_none() {
                    break index + 2;
                }
            };
            if !matches!(row.as_bytes().get(end), None | Some(b'\t')) {
                return None;
            }
            end
        } else {
            row.find('\t').unwrap_or(row.len())
        };
        columns.push(&row[..end]);
        let Some(rest) = row.get(end + 1..) else {
            return Some(columns);
        };
        row = rest;
    }
}

/// 按前 [`DELIMITER_PROBE_ROWS`] 行的列数一致性选分隔符：每个候选分隔符数每行的列数，取“各行列数一致且列数 ≥ 2”里列数最多的；
/// 都不一致时取第一行里出现最多的候选。纯函数。
///
/// 空行不参与判定；引号里的分隔符不数（`"1,234";abc` 是分号分隔）；并列时按 [`DELIMITERS`] 的先后。
pub(crate) fn choose_delimiter(probe: &[&str]) -> char {
    /// 一行里引号之外的分隔符个数。
    fn outside_quotes(line: &str, delimiter: char) -> usize {
        let mut quoted = false;
        line.chars()
            .filter(|ch| {
                if *ch == '"' {
                    quoted = !quoted;
                    return false;
                }
                !quoted && *ch == delimiter
            })
            .count()
    }

    /// 以 `delimiter` 分割时各非空行的列数；不一致为 `None`。
    fn consistent_width(probe: &[&str], delimiter: char) -> Option<usize> {
        let mut width: Option<usize> = None;
        for line in probe.iter().filter(|line| !line.is_empty()) {
            let current = outside_quotes(line, delimiter) + 1;
            match width {
                None => width = Some(current),
                Some(previous) if previous == current => {}
                Some(_) => return None,
            }
        }
        width
    }

    let mut best: Option<(usize, char)> = None;
    for delimiter in DELIMITERS {
        if let Some(width) = consistent_width(probe, *delimiter)
            && width >= 2
            && best.is_none_or(|(widest, _)| width > widest)
        {
            best = Some((width, *delimiter));
        }
    }
    if let Some((_, delimiter)) = best {
        return delimiter;
    }
    // 都不一致：第一行里出现最多的候选；一个都没有就用逗号
    let first = probe.iter().find(|line| !line.is_empty()).copied();
    let mut most = (0usize, ',');
    for delimiter in DELIMITERS {
        let count = first.map_or(0, |line| outside_quotes(line, *delimiter));
        if count > most.0 {
            most = (count, *delimiter);
        }
    }
    most.1
}

/// 从 `text` 里切出前 [`DELIMITER_PROBE_ROWS`] 行（去掉行尾的 `\r`）。`complete` 为假表示 `text` 的结尾可能切断了一行，
/// 末尾那段不返回。
fn probe_lines(text: &str, complete: bool) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut chars = text.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        let broken = match ch {
            '\n' => true,
            '\r' => chars.peek().is_none_or(|(_, next)| *next != '\n'),
            _ => false,
        };
        if !broken {
            continue;
        }
        let mut end = index;
        if ch == '\n' && end > start && text.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        lines.push(&text[start..end]);
        start = index + ch.len_utf8();
        if lines.len() >= DELIMITER_PROBE_ROWS {
            return lines;
        }
    }
    if complete && start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// 解码后文本里的字节区间 → 契约的 `Span`（偏移是 `u32`，放不下的为 `None`）。
fn span_of(start: u64, end: u64) -> Option<Span> {
    let start = u32::try_from(start).ok()?;
    let end = u32::try_from(end).ok()?;
    (start <= end).then_some(Span { start, end })
}

/// `clairmap.table` 的入口：产出 `table` 块与它的 `table_cell` 子块。
///
/// - 读取错误 `Io` 原样返回（`ConnError::Broken`）；取数配额用尽不是错误：没读的字节计为略去并标 `truncated`；
/// - 发射器停止（块数或输出到了上限）后不再取数，没处理的输入按字节计为略去；
/// - `quality`：`truncated` 当且仅当有截断或略去；`partial_failure` 当且仅当有不闭合的引号或不合法的字节序列；
/// - `stats.blocks` 是本函数发出的块数（含 `table` 块；应等于发射器的计数，供自检），`stats.omitted_bytes` 是被截掉的字段文本
///   的字节数（发射器不知道这一项，由调用方并入 `done.stats`）。
pub(crate) fn parse<S: Source, Sink: IrSink>(
    source: &mut S,
    encoding: TextEncoding,
    format: TableFormat,
    start: TableStart,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    task: &Task,
) -> Result<TextOutcome, ConnError> {
    let keep = FIELD_MAX_BYTES.min(task.limits.max_block_text as usize);
    let mut decoder = Decoder::new(Detected {
        encoding,
        bom: false,
    });
    let mut text = String::new();
    let mut machine = None;
    let mut bom_checked = false;
    let mut preface_stats = DoneStats::default();

    // 1. CSV 取前缀来选分隔符；带前言的 TSV 先取齐要按段落发射的文本。
    let probe_bytes = if format == TableFormat::Csv {
        PROBE_BYTES
    } else {
        start.offset
    };
    if probe_bytes > 0 {
        while !source.finished() && text.len() < probe_bytes {
            let chunk = read_chunk(source)?;
            if chunk.is_empty() {
                break;
            }
            decoder.decode(chunk, false, &mut text);
            if !text.is_empty() && !bom_checked {
                bom_checked = true;
                strip_bom(&mut text);
            }
        }
        let (preface, head) = text
            .split_at_checked(start.offset)
            .ok_or(ConnError::Broken)?;
        if !preface.is_empty() {
            preface_stats = plain::emit_preface(preface, emitter, sink, task)?;
        }
        let delimiter = if format == TableFormat::Csv {
            choose_delimiter(&probe_lines(head, source.finished()))
        } else {
            '\t'
        };
        let mut started = Machine::new(delimiter, keep, TABLE_BUFFER_MAX_BYTES, start);
        if emitter.stopped() {
            started.stopped = true;
            started.skip(head.len());
        } else {
            started.feed(head, emitter, sink)?;
        }
        text.clear();
        machine = Some(started);
    }

    // 2. 流式解析其余输入
    loop {
        if source.finished() || machine.as_ref().is_some_and(Machine::stopped) {
            break;
        }
        let chunk = read_chunk(source)?;
        if chunk.is_empty() {
            break;
        }
        decoder.decode(chunk, false, &mut text);
        if !text.is_empty() && !bom_checked {
            bom_checked = true;
            strip_bom(&mut text);
        }
        let running =
            machine.get_or_insert_with(|| Machine::new('\t', keep, TABLE_BUFFER_MAX_BYTES, start));
        let chunk_text = std::mem::take(&mut text);
        running.feed(&chunk_text, emitter, sink)?;
    }

    // 3. 收尾：解码器里可能还留着不完整序列的尾巴（上面的 `last` 一律为假，这里一次收完）。只有输入真正读完了
    //    （`unread == 0`）才把尾巴当非法；输出限额或取数配额让我们提前停下时，那半个字符只是没读完，不是
    //    不合法的字节序列（不能标 partial_failure）
    let at_end = source.pos() >= source.len();
    decoder.decode(&[], at_end, &mut text);
    if !text.is_empty() && !bom_checked {
        strip_bom(&mut text);
    }
    let running =
        machine.get_or_insert_with(|| Machine::new(',', keep, TABLE_BUFFER_MAX_BYTES, start));
    let tail = std::mem::take(&mut text);
    if running.stopped() {
        running.skip(tail.len());
    } else {
        running.feed(&tail, emitter, sink)?;
        running.end_input(emitter, sink)?;
        running.finish(emitter, sink)?;
    }
    // 没处理的输入：发射器停止之后当前段的剩余部分，以及之后没读的字节（含取数配额用尽的）。
    // `len - pos` 与 `unread` 取大者：前者不依赖实现怎样解释“停止后没读”
    let unread = source
        .unread()
        .max(source.len().saturating_sub(source.pos()));
    let mut skipped = running.skipped().saturating_add(unread);
    while skipped > 0 {
        let part = skipped.min(u64::from(u32::MAX));
        emitter.skip(usize::try_from(part).unwrap_or(usize::MAX));
        skipped -= part;
    }

    let mut quality = Vec::new();
    if running.unclosed_quote || decoder.saw_invalid() {
        quality.push(QualityFlag::PartialFailure);
    }
    quality.extend(emitter.quality());
    if preface_stats.omitted_bytes > 0 && !quality.contains(&QualityFlag::Truncated) {
        quality.push(QualityFlag::Truncated);
    }
    Ok(TextOutcome {
        stats: DoneStats {
            blocks: preface_stats.blocks.saturating_add(running.emitted),
            omitted_bytes: preface_stats
                .omitted_bytes
                .saturating_add(running.dropped_bytes),
            ..DoneStats::default()
        },
        quality,
    })
}

/// 取下一段：读取错误原样返回（会话随之结束）；配额用尽当作输入结束，没读的字节由 `Source::unread` 给出。
fn read_chunk<S: Source>(source: &mut S) -> Result<&[u8], ConnError> {
    match source.next_chunk() {
        Ok(chunk) => Ok(chunk),
        Err(SourceError::Quota { .. }) => Ok(&[]),
        Err(SourceError::Io) => Err(ConnError::Broken),
    }
}

/// 去掉开头的 U+FEFF（BOM 不进解码后的文本）。
fn strip_bom(text: &mut String) {
    if text.starts_with('\u{FEFF}') {
        text.drain(..'\u{FEFF}'.len_utf8());
    }
}

/// 记录内的字段状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    /// 记录开头或分隔符之后，字段还没开始。
    Start,
    /// 不带引号的字段。
    Plain,
    /// 引号内。
    Quoted,
    /// 引号内的字段刚遇到一个引号：可能是字段结束，也可能是转义引号的前半。
    AfterQuote,
}

/// 缓存起来的单元格（等 `table` 块定下行列数之后一起发）。不实现 `Debug`：文本是资料内容。
struct BufferedCell {
    text: String,
    row: u32,
    column: u32,
    line_start: u32,
    line_end: u32,
    span: Option<Span>,
}

/// 表格状态机。只持有一个字段的文本、缓存的上限以内的单元格与计数；不 panic，计数饱和。
struct Machine {
    delimiter: char,
    start: TableStart,
    /// 字段文本的保存上限（字节）。
    keep: usize,
    /// 缓存单元格的估算上限（字节）。
    buffer_max: usize,
    state: Field,
    field: String,
    /// 当前字段里被丢掉的字节数。
    field_dropped: usize,
    field_start: u64,
    field_line: u32,
    /// 已交出的解码后文本的字节数（当前字符的起点）。
    pos: u64,
    line: u32,
    /// 上一个字符是记录结束的 `\r`：紧跟着 `\n` 的话是 CRLF，不再算一次记录结束。
    prev_cr: bool,
    /// 引号内上一个字符是 `\r`：紧跟着 `\n` 的话是 CRLF，只算一次换行。
    quoted_cr: bool,
    row: u32,
    column: u32,
    rows: u32,
    columns: u32,
    last_record_line: u32,
    unclosed_quote: bool,
    buffer: Vec<BufferedCell>,
    buffered_bytes: usize,
    table_no: Option<BlockNo>,
    table_emitted: bool,
    emitted: u32,
    /// 因截断或停止而丢掉的字节数。
    dropped_bytes: u64,
    /// 发射器停止：不再处理输入。
    stopped: bool,
    /// 没处理就略去的字节数（已读出但没解析的那部分输入）。
    skipped: u64,
}

impl Machine {
    fn new(delimiter: char, keep: usize, buffer_max: usize, start: TableStart) -> Self {
        Self {
            delimiter,
            start,
            keep,
            buffer_max,
            state: Field::Start,
            field: String::new(),
            field_dropped: 0,
            field_start: start.offset as u64,
            field_line: start.line,
            pos: start.offset as u64,
            line: start.line,
            prev_cr: false,
            quoted_cr: false,
            row: 0,
            column: 0,
            rows: 0,
            columns: 0,
            last_record_line: start.line,
            unclosed_quote: false,
            buffer: Vec::new(),
            buffered_bytes: 0,
            table_no: None,
            table_emitted: false,
            emitted: 0,
            dropped_bytes: 0,
            stopped: false,
            skipped: 0,
        }
    }

    /// 发射器已停止：调用方不再送输入。
    fn stopped(&self) -> bool {
        self.stopped
    }

    /// 处理一段解码后的文本。
    fn feed<Sink: IrSink>(
        &mut self,
        text: &str,
        emitter: &mut BlockEmitter<'_, Sink>,
        sink: &mut Sink,
    ) -> Result<(), ConnError> {
        // 偏移按整份解码后文本计：段内的下标加上段起点的全局偏移
        let base = self.pos;
        let mut consumed = 0usize;
        for (index, ch) in text.char_indices() {
            if self.stopped {
                break;
            }
            consumed = index + ch.len_utf8();
            self.step(ch, base + index as u64, emitter, sink)?;
        }
        if self.stopped && consumed < text.len() {
            self.skip(text.len() - consumed);
        }
        Ok(())
    }

    fn step<Sink: IrSink>(
        &mut self,
        ch: char,
        at: u64,
        emitter: &mut BlockEmitter<'_, Sink>,
        sink: &mut Sink,
    ) -> Result<(), ConnError> {
        // 坐标：`at` 是当前字符的起点，`next` 是它的终点
        let next = at + ch.len_utf8() as u64;
        self.pos = next;
        if self.prev_cr {
            self.prev_cr = false;
            if ch == '\n' {
                return Ok(());
            }
        }
        match self.state {
            Field::Start => match ch {
                _ if ch == self.delimiter => {
                    // 空字段：不产出，只数列
                    self.end_field(at, emitter, sink)?;
                }
                '\r' | '\n' => {
                    // 记录的最后一个字段是空的（空行就是一个空字段）
                    self.end_field(at, emitter, sink)?;
                    self.end_record();
                    self.new_line(ch);
                }
                '"' => {
                    self.begin_field(at);
                    self.state = Field::Quoted;
                }
                _ => {
                    self.begin_field(at);
                    self.push(ch);
                    self.state = Field::Plain;
                }
            },
            Field::Plain | Field::AfterQuote => match ch {
                _ if ch == self.delimiter => {
                    self.end_field(at, emitter, sink)?;
                    self.field_start = next;
                    self.state = Field::Start;
                }
                '\r' | '\n' => {
                    self.end_field(at, emitter, sink)?;
                    self.end_record();
                    self.new_line(ch);
                    self.state = Field::Start;
                }
                '"' if self.state == Field::AfterQuote => {
                    // 转义引号
                    self.push('"');
                    self.state = Field::Quoted;
                }
                _ => {
                    // 引号后的字符并入字段（宽松处理）；不带引号的字段里的引号原样保留
                    self.push(ch);
                    self.state = Field::Plain;
                }
            },
            Field::Quoted => match ch {
                '"' => self.state = Field::AfterQuote,
                '\r' => {
                    self.push(ch);
                    self.line = self.line.saturating_add(1);
                    self.quoted_cr = true;
                }
                '\n' => {
                    self.push(ch);
                    if self.quoted_cr {
                        // CRLF 只算一次换行
                        self.line = self.line.saturating_sub(1);
                    }
                    self.line = self.line.saturating_add(1);
                    self.quoted_cr = false;
                }
                _ => {
                    self.push(ch);
                    self.quoted_cr = false;
                }
            },
        }
        Ok(())
    }

    /// 记录结束：行数加一、记下这一行的行号。
    fn end_record(&mut self) {
        // 最后一个字段结束后 `column` 已经是这一行的列数
        self.rows = self.rows.saturating_add(1);
        self.columns = self.columns.max(self.column);
        self.last_record_line = self.line;
        self.row = self.row.saturating_add(1);
        self.column = 0;
    }

    /// 行号加一；`\r` 之后紧跟着的 `\n` 不再算。
    fn new_line(&mut self, ch: char) {
        self.line = self.line.saturating_add(1);
        self.prev_cr = ch == '\r';
    }

    fn begin_field(&mut self, at: u64) {
        self.field_start = at;
        self.field_line = self.line;
    }

    /// 追加一个字符；超过保存上限的部分丢掉并计数。
    fn push(&mut self, ch: char) {
        if self.field.len() + ch.len_utf8() <= self.keep {
            self.field.push(ch);
        } else {
            self.field_dropped += ch.len_utf8();
        }
    }

    /// 字段结束：`end` 是字段在解码后文本里的终点（分隔符或记录结束符的起点）。
    fn end_field<Sink: IrSink>(
        &mut self,
        end: u64,
        emitter: &mut BlockEmitter<'_, Sink>,
        sink: &mut Sink,
    ) -> Result<(), ConnError> {
        if self.field_dropped > 0 {
            self.dropped_bytes = self.dropped_bytes.saturating_add(self.field_dropped as u64);
            self.field_dropped = 0;
            emitter.note_truncation();
        }
        let text = std::mem::take(&mut self.field);
        if !text.is_empty() {
            let cell = BufferedCell {
                text,
                row: self.row,
                column: self.column,
                line_start: self.field_line,
                line_end: self.line,
                span: span_of(self.field_start, end),
            };
            self.cell(cell, emitter, sink)?;
        }
        self.column = self.column.saturating_add(1);
        self.quoted_cr = false;
        Ok(())
    }

    /// 一个单元格：`table` 块发出之前先缓存（为了给出精确的行列数），超过上限就改为流式。
    fn cell<Sink: IrSink>(
        &mut self,
        cell: BufferedCell,
        emitter: &mut BlockEmitter<'_, Sink>,
        sink: &mut Sink,
    ) -> Result<(), ConnError> {
        if !self.table_emitted {
            let estimate = cell.text.len() + CELL_OVERHEAD;
            if self.buffered_bytes + estimate <= self.buffer_max {
                self.buffered_bytes += estimate;
                self.buffer.push(cell);
                return Ok(());
            }
            self.emit_table(true, emitter, sink)?;
        }
        self.emit_cell(cell, emitter, sink)
    }

    /// 发 `table` 块，接着发缓存的单元格。`streamed` 为真表示行列数未知（见模块文档）。
    fn emit_table<Sink: IrSink>(
        &mut self,
        streamed: bool,
        emitter: &mut BlockEmitter<'_, Sink>,
        sink: &mut Sink,
    ) -> Result<(), ConnError> {
        let (rows, columns, locator) = if streamed {
            (
                0,
                0,
                Locator {
                    line_start: Some(self.start.line),
                    ..Locator::default()
                },
            )
        } else {
            // 整张表的区间放不进 u32 偏移时不带
            let whole = span_of(self.start.offset as u64, self.pos);
            (
                self.rows,
                self.columns,
                Locator {
                    line_start: Some(self.start.line),
                    line_end: Some(self.last_record_line),
                    source_span: whole,
                    ..Locator::default()
                },
            )
        };
        let spec = BlockSpec {
            kind: BlockKind::Table { rows, columns },
            text: String::new(),
            locator,
            parent: None,
            hidden: None,
            origin: TextOrigin::Native,
            confidence: None,
        };
        self.table_no = emitter.emit(sink, spec)?;
        self.table_emitted = true;
        match self.table_no {
            Some(_) => self.emitted = self.emitted.saturating_add(1),
            None => self.stopped = true,
        }
        let buffered = std::mem::take(&mut self.buffer);
        for cell in buffered {
            self.emit_cell(cell, emitter, sink)?;
        }
        self.buffered_bytes = 0;
        Ok(())
    }

    fn emit_cell<Sink: IrSink>(
        &mut self,
        cell: BufferedCell,
        emitter: &mut BlockEmitter<'_, Sink>,
        sink: &mut Sink,
    ) -> Result<(), ConnError> {
        let kind = BlockKind::TableCell {
            row: cell.row,
            column: cell.column,
            row_span: 1,
            col_span: 1,
        };
        let locator = Locator {
            line_start: Some(cell.line_start),
            line_end: Some(cell.line_end),
            source_span: cell.span,
            ..Locator::default()
        };
        let spec = BlockSpec {
            kind,
            text: cell.text,
            locator,
            parent: self.table_no,
            hidden: None,
            origin: TextOrigin::Native,
            confidence: None,
        };
        match emitter.emit(sink, spec)? {
            Some(_) => self.emitted = self.emitted.saturating_add(1),
            None => self.stopped = true,
        }
        Ok(())
    }

    /// 输入结束：收下最后一个字段与记录（引号没闭合时标 `partial_failure`）。
    fn end_input<Sink: IrSink>(
        &mut self,
        emitter: &mut BlockEmitter<'_, Sink>,
        sink: &mut Sink,
    ) -> Result<(), ConnError> {
        self.prev_cr = false;
        match self.state {
            Field::Start => {}
            Field::Plain | Field::AfterQuote => {
                self.end_field(self.pos, emitter, sink)?;
                self.end_record();
            }
            Field::Quoted => {
                self.unclosed_quote = true;
                self.end_field(self.pos, emitter, sink)?;
                self.end_record();
            }
        }
        self.state = Field::Start;
        Ok(())
    }

    /// 全部输入处理完：还没发 `table` 块的（缓存没满）在这里发，行列数精确。
    fn finish<Sink: IrSink>(
        &mut self,
        emitter: &mut BlockEmitter<'_, Sink>,
        sink: &mut Sink,
    ) -> Result<(), ConnError> {
        if !self.table_emitted && self.rows > 0 {
            self.emit_table(false, emitter, sink)?;
        }
        Ok(())
    }

    /// 记下没处理就略去的字节数（已读出但没解析的那部分输入）。
    fn skip(&mut self, bytes: usize) {
        self.skipped = self.skipped.saturating_add(bytes as u64);
    }

    /// 没处理就略去的字节数。
    fn skipped(&self) -> u64 {
        self.skipped
    }
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::QualityFlag;
    use clairmap_contracts::worker::{TaskLimits, WireBlock};

    use super::super::source::{Source, SourceError};
    use super::*;
    use crate::emit::tests::{MemorySink, decode_blocks, limits};
    use crate::emit::{IrEmitter, Summary};
    use crate::session::tests::task_for;

    // REQ: PRS-003
    #[test]
    fn prs_003_table_formats_follow_the_extension() {
        assert_eq!(TableFormat::for_extension("csv"), Some(TableFormat::Csv));
        assert_eq!(TableFormat::for_extension("tsv"), Some(TableFormat::Tsv));
        assert_eq!(TableFormat::for_extension("txt"), None);
        assert_eq!(TableFormat::Csv.as_str(), "csv");
        assert_eq!(choose_delimiter(&["a,b", "1,2"]), ',');
        assert_eq!(DELIMITERS, &[',', ';', '\t', '|']);
    }

    /// 测试用的输入源：按固定大小切段，可以在某个位置之后模拟取数配额用尽或读写失败。
    struct TestSource {
        data: Vec<u8>,
        chunk: usize,
        handed: usize,
        /// 交出这么多字节之后配额用尽。
        quota_at: Option<usize>,
        /// 交出这么多字节之后读写失败。
        fail_at: Option<usize>,
        finished: bool,
    }

    impl TestSource {
        fn new(data: impl Into<Vec<u8>>) -> Self {
            Self {
                data: data.into(),
                chunk: 4096,
                handed: 0,
                quota_at: None,
                fail_at: None,
                finished: false,
            }
        }

        fn chunk(mut self, chunk: usize) -> Self {
            self.chunk = chunk;
            self
        }

        fn quota_at(mut self, at: usize) -> Self {
            self.quota_at = Some(at);
            self
        }

        fn fail_at(mut self, at: usize) -> Self {
            self.fail_at = Some(at);
            self
        }
    }

    impl Source for TestSource {
        fn len(&self) -> u64 {
            self.data.len() as u64
        }

        fn pos(&self) -> u64 {
            self.handed as u64
        }

        fn prefix(&mut self, n: usize) -> Result<&[u8], SourceError> {
            Ok(&self.data[..n.min(self.data.len())])
        }

        fn next_chunk(&mut self) -> Result<&[u8], SourceError> {
            if self.fail_at.is_some_and(|at| self.handed >= at) {
                return Err(SourceError::Io);
            }
            if self
                .quota_at
                .is_some_and(|at| self.handed >= at && self.handed < self.data.len())
            {
                self.finished = true;
                return Err(SourceError::Quota {
                    unread: (self.data.len() - self.handed) as u64,
                });
            }
            if self.handed >= self.data.len() {
                self.finished = true;
                return Ok(&[]);
            }
            let end = (self.handed + self.chunk).min(self.data.len());
            let chunk = &self.data[self.handed..end];
            self.handed = end;
            if end == self.data.len() {
                self.finished = true;
            }
            Ok(chunk)
        }

        fn finished(&self) -> bool {
            self.finished
        }

        /// 没读完就是没读的字节数；读完后只有配额用尽才大于 0。
        fn unread(&self) -> u64 {
            if !self.finished {
                return (self.data.len() - self.handed) as u64;
            }
            match self.quota_at {
                Some(at) if at < self.data.len() && at >= self.handed => {
                    (self.data.len() - self.handed) as u64
                }
                _ => 0,
            }
        }

        fn digest_check(self) -> Option<bool> {
            None
        }
    }

    /// 一次解析的全部结果。
    struct Run {
        blocks: Vec<WireBlock>,
        outcome: TextOutcome,
        summary: Summary,
        /// 调用方并入 `done.stats` 的方式：发射器的计数加上 `BlockEmitter` 本层的截断数。
        truncated_texts: u32,
    }

    /// 解码器是否仍是第 0 步的占位（轨道 T1 合入之前）：端到端用例在那之前跑不了。
    fn decoder_is_placeholder() -> bool {
        let mut decoder = Decoder::new(Detected {
            encoding: TextEncoding::Utf8,
            bom: false,
        });
        let mut out = String::new();
        decoder.decode(b"a", true, &mut out);
        out != "a"
    }

    fn run_with(
        source: &mut TestSource,
        encoding: TextEncoding,
        format: TableFormat,
        limits: &TaskLimits,
    ) -> Run {
        assert!(
            !decoder_is_placeholder(),
            "encoding::Decoder 还是第 0 步的占位：clairmap.table 的端到端用例要等轨道 T1 的解码器合入后才有意义"
        );
        let mut task = task_for(b"");
        task.limits = *limits;
        let mut sink = MemorySink {
            max_frame: limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(limits);
        let mut block_emitter = BlockEmitter::new(&mut emitter);
        let outcome = parse(
            source,
            encoding,
            format,
            TableStart::default(),
            &mut block_emitter,
            &mut sink,
            &task,
        )
        .expect("解析不返回会话错误");
        let layer_truncations = block_emitter.truncated_texts();
        let summary = emitter.finish(&mut sink).expect("finish");
        let truncated_texts = summary.stats.truncated_texts + layer_truncations;
        Run {
            blocks: decode_blocks(&sink.frames),
            outcome,
            summary,
            truncated_texts,
        }
    }

    fn run(input: &str, format: TableFormat) -> Run {
        run_with(
            &mut TestSource::new(input.as_bytes()),
            TextEncoding::Utf8,
            format,
            &limits(),
        )
    }

    /// `(row, column, text)`：按到达顺序的全部单元格。
    fn cells(out: &Run) -> Vec<(u32, u32, &str)> {
        out.blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::TableCell { row, column, .. } => {
                    Some((*row, *column, block.text.as_str()))
                }
                _ => None,
            })
            .collect()
    }

    /// `(rows, columns)`：第一个块必须是 `table`。
    fn dims(out: &Run) -> (u32, u32) {
        match &out.blocks[0].kind {
            BlockKind::Table { rows, columns } => (*rows, *columns),
            _ => panic!("第一个块不是 table"),
        }
    }

    /// 两份输出逐块相同（`WireBlock` 不实现 `Debug`，不能直接 `assert_eq!`）。
    fn same_blocks(a: &[WireBlock], b: &[WireBlock]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x == y)
    }

    fn clean(out: &Run) {
        assert_eq!(
            out.outcome.stats.blocks, out.summary.stats.blocks,
            "解析器的块数等于发射器的"
        );
        assert!(
            out.outcome.quality.is_empty(),
            "不该有质量标记：{:?}",
            out.outcome.quality
        );
        assert_eq!(out.summary.quality, Vec::<QualityFlag>::new());
        assert_eq!(out.outcome.stats.omitted_bytes, 0);
        assert_eq!(out.summary.stats.omitted_blocks, 0);
        assert_eq!(out.truncated_texts, 0);
    }

    /// 单元格的 `source_span` 必须落在原文里，且指向对应的原始字段（含引号）。
    fn spans_point_into(out: &Run, text: &str) {
        for block in &out.blocks {
            let Some(span) = block.locator.source_span else {
                continue;
            };
            let raw = text
                .get(span.start as usize..span.end as usize)
                .expect("source_span 落在字符边界上");
            if matches!(block.kind, BlockKind::TableCell { .. }) {
                let stripped = raw.strip_prefix('"').unwrap_or(raw);
                let stripped = stripped.strip_suffix('"').unwrap_or(stripped);
                let unescaped = stripped.replace("\"\"", "\"");
                assert!(
                    unescaped.contains(&block.text) || block.text.is_empty(),
                    "单元格文本 {:?} 应来自原文 {:?}",
                    block.text,
                    raw
                );
            }
        }
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_choose_delimiter_by_column_consistency() {
        // 一致的候选里列数最多的；只有一个候选够两列
        assert_eq!(choose_delimiter(&["a;b;c", "1;2;3"]), ';');
        assert_eq!(choose_delimiter(&["a\tb\tc", "1\t2\t3"]), '\t');
        assert_eq!(choose_delimiter(&["a|b|c", "1|2|3"]), '|');
        // 引号里的分隔符不数：带小数逗号的分号导出
        assert_eq!(choose_delimiter(&["\"1,234\";abc", "\"5,678\";def"]), ';');
        assert_eq!(choose_delimiter(&["\"x,y\",z", "\"p,q\",r"]), ',');
        // 都不一致：第一行里出现最多的；并列按候选顺序
        assert_eq!(choose_delimiter(&["a|b|c", "ab|cd", "xyz"]), '|');
        assert_eq!(choose_delimiter(&["a,b;c", "ab;cd;ef", "xy,z"]), ',');
        // 空行不参与；单行自身一致；没有候选用逗号
        assert_eq!(choose_delimiter(&["a,b", "", "1,2", ""]), ',');
        assert_eq!(choose_delimiter(&["x;y"]), ';');
        assert_eq!(choose_delimiter(&["abc", "def"]), ',');
        assert_eq!(choose_delimiter(&[]), ',');
        assert_eq!(choose_delimiter(&["", ""]), ',');
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_probe_lines_cut_at_record_breaks_and_drop_the_partial_tail() {
        assert_eq!(probe_lines("a,b\r\nc,d\ne", true), vec!["a,b", "c,d", "e"]);
        assert_eq!(probe_lines("a,b\r\nc,d\ne", false), vec!["a,b", "c,d"]);
        assert_eq!(probe_lines("a,b\n", true), vec!["a,b"]);
        assert_eq!(probe_lines("a\rb", true), vec!["a", "b"]);
        assert_eq!(probe_lines("", true), Vec::<&str>::new());
        let many = "x\n".repeat(100);
        assert_eq!(probe_lines(&many, true).len(), DELIMITER_PROBE_ROWS);
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_csv_golden_quotes_newlines_and_empty_cells() {
        let text = "名称,数量,备注\n\
                    \"点,一\",1,\"第一行\n第二行\"\n\
                    \"他说\"\"好\"\"\",,带;分号\n\
                    ,,\n\
                    收尾,42,\"\"";
        let out = run(text, TableFormat::Csv);
        clean(&out);
        assert_eq!(out.blocks.len(), 11);
        assert_eq!(dims(&out), (5, 3));
        assert_eq!(
            cells(&out),
            vec![
                (0, 0, "名称"),
                (0, 1, "数量"),
                (0, 2, "备注"),
                (1, 0, "点,一"),
                (1, 1, "1"),
                (1, 2, "第一行\n第二行"),
                (2, 0, "他说\"好\""),
                (2, 2, "带;分号"),
                (4, 0, "收尾"),
                (4, 1, "42"),
            ]
        );
        // 定位：行号从 1 起、跨行的字段是闭区间；source_span 是解码后文本里的字节区间
        let table = &out.blocks[0];
        assert_eq!(table.text, "");
        assert_eq!(table.parent, None);
        assert_eq!(table.locator.line_start, Some(1));
        assert_eq!(table.locator.line_end, Some(6));
        assert_eq!(
            table.locator.source_span,
            Some(Span {
                start: 0,
                end: text.len() as u32
            })
        );
        assert!(table.locator.cell.is_none(), "A1 表示法留给工作簿");
        let multi = &out.blocks[6];
        assert_eq!(
            (multi.locator.line_start, multi.locator.line_end),
            (Some(2), Some(3))
        );
        assert_eq!(multi.parent, Some(0));
        assert!(matches!(
            multi.kind,
            BlockKind::TableCell {
                row: 1,
                column: 2,
                row_span: 1,
                col_span: 1
            }
        ));
        assert_eq!(multi.origin, TextOrigin::Native);
        let quoted = &out.blocks[4];
        let span = quoted.locator.source_span.expect("带 source_span");
        assert_eq!(&text[span.start as usize..span.end as usize], "\"点,一\"");
        assert_eq!(
            (quoted.locator.line_start, quoted.locator.line_end),
            (Some(2), Some(2))
        );
        spans_point_into(&out, text);
        // 同样的内容换段大小，结果一致（CRLF、多字节字符跨段）
        let fine = run_with(
            &mut TestSource::new(text.as_bytes()).chunk(1),
            TextEncoding::Utf8,
            TableFormat::Csv,
            &limits(),
        );
        assert!(same_blocks(&fine.blocks, &out.blocks));
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_surveying_platform_export_style() {
        // 测绘成果导出的常见样式：UTF-8 BOM、CRLF、分号分隔、带千分位与小数逗号的数字、引号里含分隔符
        let text = "\u{FEFF}点号;X坐标;Y坐标;高程;备注\r\n\
                    P001;4 321 567,123;38 123 456,789;1023,45;\"路口;东南角\"\r\n\
                    P002;4 321 570,010;38 123 460,555;1018,20;\r\n\
                    P003;4 321 572,345;38 123 462,001;1020,00;\"俗称\"\"大石头\"\"\"\r\n";
        let out = run(text, TableFormat::Csv);
        clean(&out);
        assert_eq!(dims(&out), (4, 5));
        assert_eq!(
            cells(&out),
            vec![
                (0, 0, "点号"),
                (0, 1, "X坐标"),
                (0, 2, "Y坐标"),
                (0, 3, "高程"),
                (0, 4, "备注"),
                (1, 0, "P001"),
                (1, 1, "4 321 567,123"),
                (1, 2, "38 123 456,789"),
                (1, 3, "1023,45"),
                (1, 4, "路口;东南角"),
                (2, 0, "P002"),
                (2, 1, "4 321 570,010"),
                (2, 2, "38 123 460,555"),
                (2, 3, "1018,20"),
                (3, 0, "P003"),
                (3, 1, "4 321 572,345"),
                (3, 2, "38 123 462,001"),
                (3, 3, "1020,00"),
                (3, 4, "俗称\"大石头\""),
            ]
        );
        assert_eq!(
            out.blocks[0].locator.source_span.map(|s| s.end),
            Some(text.len() as u32 - 3)
        );
        spans_point_into(&out, &text[3..]);
        // 分隔符探测跨 CRLF 的段边界也一样
        let split = run_with(
            &mut TestSource::new(text.as_bytes()).chunk(13),
            TextEncoding::Utf8,
            TableFormat::Csv,
            &limits(),
        );
        assert!(same_blocks(&split.blocks, &out.blocks));
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_other_delimiters_and_tsv() {
        let pipe = run("a|b|c\n1||3\n", TableFormat::Csv);
        clean(&pipe);
        assert_eq!(dims(&pipe), (2, 3));
        assert_eq!(
            cells(&pipe),
            vec![
                (0, 0, "a"),
                (0, 1, "b"),
                (0, 2, "c"),
                (1, 0, "1"),
                (1, 2, "3")
            ]
        );

        // 逗号分隔的文件里出现制表符：按一致性选，不偏心逗号
        let mixed = run("a\tb\tc,d\n1\t2\t3,4\n", TableFormat::Csv);
        assert_eq!(dims(&mixed), (2, 3));
        assert_eq!(
            cells(&mixed),
            vec![
                (0, 0, "a"),
                (0, 1, "b"),
                (0, 2, "c,d"),
                (1, 0, "1"),
                (1, 1, "2"),
                (1, 2, "3,4")
            ]
        );

        let tsv = "名称\t数量\t备注\n一\t\t\"带\t制表符\"\n";
        let tsv = run(tsv, TableFormat::Tsv);
        clean(&tsv);
        assert_eq!(dims(&tsv), (2, 3));
        assert_eq!(
            cells(&tsv),
            vec![
                (0, 0, "名称"),
                (0, 1, "数量"),
                (0, 2, "备注"),
                (1, 0, "一"),
                (1, 2, "带\t制表符")
            ]
        );
    }

    // REQ: ING-010
    #[test]
    fn ing_010_utf16_input_is_parsed_with_spans_in_decoded_text() {
        let text = "名称,数量\n\"甲,乙\",2\n";
        let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let out = run_with(
            &mut TestSource::new(utf16).chunk(3),
            TextEncoding::Utf16Le,
            TableFormat::Csv,
            &limits(),
        );
        clean(&out);
        assert_eq!(dims(&out), (2, 2));
        assert_eq!(
            cells(&out),
            vec![(0, 0, "名称"), (0, 1, "数量"), (1, 0, "甲,乙"), (1, 1, "2")]
        );
        assert_eq!(
            out.blocks[3].locator.source_span,
            Some(Span {
                start: "名称,数量\n".len() as u32,
                end: "名称,数量\n\"甲,乙\"".len() as u32
            })
        );
        // UTF-16BE：解码后的文本与偏移相同（BOM 的识别与去掉是调用方与解码器的事，见分号导出的用例）
        let be: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let be = run_with(
            &mut TestSource::new(be).chunk(5),
            TextEncoding::Utf16Be,
            TableFormat::Csv,
            &limits(),
        );
        assert!(same_blocks(&be.blocks, &out.blocks));
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_malformed_input_is_lenient_and_flags_partial_failure() {
        // 引号不闭合：读到文件尾为止，标 partial_failure
        let out = run("a,b\n\"abc", TableFormat::Csv);
        assert_eq!(dims(&out), (2, 2));
        assert_eq!(cells(&out), vec![(0, 0, "a"), (0, 1, "b"), (1, 0, "abc")]);
        assert_eq!(out.outcome.quality, vec![QualityFlag::PartialFailure]);
        assert_eq!(out.summary.quality, Vec::<QualityFlag>::new());
        assert_eq!(out.outcome.stats.blocks, out.summary.stats.blocks);

        // 引号后紧跟的字符并入字段；不带引号的字段里的引号原样保留；转义引号
        let out = run("\"ab\"c,d\ne\"f,g\n\"\"\n\"\"\"\"\n", TableFormat::Csv);
        clean(&out);
        assert_eq!(dims(&out), (4, 2));
        assert_eq!(
            cells(&out),
            vec![
                (0, 0, "abc"),
                (0, 1, "d"),
                (1, 0, "e\"f"),
                (1, 1, "g"),
                (3, 0, "\"")
            ]
        );

        // 单独的 CR、CRLF 混用；引号里的 CRLF 保留且只算一次换行
        let out = run("a,b\rc,d\r\n\"x\r\ny\",z\n", TableFormat::Csv);
        clean(&out);
        assert_eq!(dims(&out), (3, 2));
        assert_eq!(
            cells(&out),
            vec![
                (0, 0, "a"),
                (0, 1, "b"),
                (1, 0, "c"),
                (1, 1, "d"),
                (2, 0, "x\r\ny"),
                (2, 1, "z")
            ]
        );
        assert_eq!(
            (
                out.blocks[5].locator.line_start,
                out.blocks[5].locator.line_end
            ),
            (Some(3), Some(4))
        );
        assert_eq!(out.blocks[0].locator.line_end, Some(4));

        // 空行是空记录；只有分隔符的行只数列；末尾有无换行一样
        let out = run("a\n\nb\n", TableFormat::Csv);
        clean(&out);
        assert_eq!(dims(&out), (3, 1));
        assert_eq!(cells(&out), vec![(0, 0, "a"), (2, 0, "b")]);
        assert_eq!(run(",,,\n", TableFormat::Csv).blocks.len(), 1);
        assert_eq!(dims(&run(",,,\n", TableFormat::Csv)), (1, 4));
        assert_eq!(dims(&run("a,b", TableFormat::Csv)), (1, 2));
        assert_eq!(dims(&run("a,b\n", TableFormat::Csv)), (1, 2));

        // 空输入不产出任何块；只有一个换行是一个空记录
        assert!(run("", TableFormat::Csv).blocks.is_empty());
        assert!(run("", TableFormat::Tsv).blocks.is_empty());
        assert_eq!(dims(&run("\n", TableFormat::Tsv)), (1, 1));

        // 列数不齐的行照常产出，列数取最宽的
        let out = run("a,b,c\n1\n2,3\n", TableFormat::Csv);
        clean(&out);
        assert_eq!(dims(&out), (3, 3));
        assert_eq!(cells(&out).len(), 6);
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_long_field_is_cut_at_max_block_text_and_reported() {
        let mut task_limits = limits();
        task_limits.max_block_text = 1024;
        let text = format!("a,{},b\n", "x".repeat(5000));
        let out = run_with(
            &mut TestSource::new(text.as_bytes()).chunk(100),
            TextEncoding::Utf8,
            TableFormat::Csv,
            &task_limits,
        );
        assert_eq!(dims(&out), (1, 3));
        assert_eq!(cells(&out)[1].2.len(), 1024);
        // source_span 仍指向整个原始字段
        let span = out.blocks[2].locator.source_span.expect("带 source_span");
        assert_eq!(span.end - span.start, 5000);
        assert_eq!(out.outcome.quality, vec![QualityFlag::Truncated]);
        assert_eq!(out.truncated_texts, 1);
        assert_eq!(out.outcome.stats.omitted_bytes, 3976);
        assert_eq!(
            out.summary.stats.omitted_bytes, 0,
            "截掉的部分发射器不知道，由解析器报告"
        );
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_huge_single_field_without_newline_stays_bounded() {
        // 32 MiB 没有换行的输入：只留 1 MiB，其余丢掉并报告
        let mut data = Vec::new();
        data.extend_from_slice(b"k,");
        data.resize(2 + 32 * 1024 * 1024, b'x');
        let out = run_with(
            &mut TestSource::new(data).chunk(64 * 1024),
            TextEncoding::Utf8,
            TableFormat::Csv,
            &limits(),
        );
        // table、k、被截断的长字段（解析器留 1 MiB；发射器再按帧上限对半截短，是它的事）
        assert_eq!(out.blocks.len(), 3);
        assert_eq!(dims(&out), (1, 2));
        let kept = out.blocks[2].text.len() as u64;
        assert!(
            kept >= FIELD_MAX_BYTES as u64 / 2 && kept <= FIELD_MAX_BYTES as u64,
            "{kept}"
        );
        assert_eq!(
            out.outcome.stats.omitted_bytes,
            32 * 1024 * 1024 - FIELD_MAX_BYTES as u64
        );
        assert_eq!(
            out.outcome.stats.omitted_bytes + out.summary.stats.omitted_bytes,
            32 * 1024 * 1024 - kept
        );
        assert_eq!(out.outcome.quality, vec![QualityFlag::Truncated]);
        // 多字节字符在截断点上不切碎
        let mut data = Vec::new();
        data.extend_from_slice(b"k,");
        data.resize(2 + 3 * 300_000, 0xE4_u8);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"k,");
        for _ in 0..300_000 {
            bytes.extend_from_slice("中".as_bytes());
        }
        let out = run_with(
            &mut TestSource::new(bytes).chunk(7),
            TextEncoding::Utf8,
            TableFormat::Csv,
            &limits(),
        );
        let text = &out.blocks[2].text;
        assert!(text.len() <= FIELD_MAX_BYTES && text.is_char_boundary(text.len()));
        assert!(text.chars().all(|ch| ch == '中'));
    }

    // REQ: SBX-002
    #[test]
    fn sbx_002_ultra_wide_row_stops_at_max_blocks_and_reports_omissions() {
        // 300 万列：块数到上限即停，余下的列为略去
        let wide = format!("{}\n", "1,".repeat(3_000_000));
        let mut task_limits = limits();
        task_limits.max_blocks = 100_000;
        let mut source = TestSource::new(wide.as_bytes()).chunk(256 * 1024);
        let out = run_with(
            &mut source,
            TextEncoding::Utf8,
            TableFormat::Csv,
            &task_limits,
        );
        assert_eq!(out.blocks.len(), 100_000);
        assert_eq!(out.summary.stats.blocks, 100_000);
        assert_eq!(out.outcome.stats.blocks, 100_000);
        // 第 100000 块触发停止，也计入略去；缓存里没发出去的单元格同样逐个计入
        assert!(out.summary.stats.omitted_blocks > 0);
        assert!(out.summary.stats.omitted_bytes > 0);
        assert!(out.outcome.quality.contains(&QualityFlag::Truncated));
        assert!(source.unread() > 0, "停止后不再取数");
        let last = out.blocks.last().expect("有块");
        assert!(matches!(
            last.kind,
            BlockKind::TableCell {
                row: 0,
                column: 99_998,
                ..
            }
        ));
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_output_stop_line_ends_the_table_cleanly() {
        let mut task_limits = limits();
        task_limits.max_output = 32 * 1024;
        task_limits.output_stop = task_limits.max_output / 10 * 9;
        let text = "名称,数量,备注\n".to_string() + &"甲,1,一些备注文字\n".repeat(2000);
        let mut source = TestSource::new(text.as_bytes()).chunk(1000);
        let out = run_with(
            &mut source,
            TextEncoding::Utf8,
            TableFormat::Csv,
            &task_limits,
        );
        assert!(out.blocks.len() >= 2 && out.blocks.len() < 8001);
        assert_eq!(out.outcome.quality, vec![QualityFlag::Truncated]);
        assert!(out.summary.stats.omitted_blocks > 0);
        assert!(out.outcome.stats.blocks == out.summary.stats.blocks);
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_exact_dimensions_within_buffer_and_streamed_beyond() {
        // 缓存范围内：行列数精确
        let text: String = (0..1000).map(|i| format!("r{i},c1,c2,c3,c4\n")).collect();
        let out = run(&text, TableFormat::Csv);
        clean(&out);
        assert_eq!(dims(&out), (1000, 5));
        assert_eq!(out.blocks.len(), 5001);
        assert_eq!(cells(&out).last(), Some(&(999, 4, "c4")));

        // 超过缓存上限：table 块的行列数为 0、不带 line_end 与 source_span，单元格照常
        let text: String = (0..150_000).map(|i| format!("r{i},c\n")).collect();
        let mut source = TestSource::new(text.as_bytes()).chunk(64 * 1024);
        let out = run_with(&mut source, TextEncoding::Utf8, TableFormat::Csv, &limits());
        clean(&out);
        assert_eq!(dims(&out), (0, 0));
        let table = &out.blocks[0];
        assert_eq!(
            (table.locator.line_start, table.locator.line_end),
            (Some(1), None)
        );
        assert!(table.locator.source_span.is_none());
        assert_eq!(out.blocks.len(), 300_001);
        let last = out.blocks.last().expect("有块");
        assert!(matches!(
            last.kind,
            BlockKind::TableCell {
                row: 149_999,
                column: 1,
                ..
            }
        ));
        assert_eq!(last.parent, Some(0));
        assert_eq!(cells(&out)[150_000], (75_000, 0, "r75000"));
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_read_quota_and_io_errors() {
        // 配额用尽：按已读到的内容结束，没读的字节计为略去并标 truncated
        let mut source = TestSource::new(b"a,b\nc,d\ne,f\n".to_vec())
            .chunk(4)
            .quota_at(4);
        let out = run_with(&mut source, TextEncoding::Utf8, TableFormat::Csv, &limits());
        assert_eq!(dims(&out), (1, 2));
        assert_eq!(cells(&out), vec![(0, 0, "a"), (0, 1, "b")]);
        assert_eq!(out.outcome.quality, vec![QualityFlag::Truncated]);
        assert_eq!(out.summary.stats.omitted_bytes, 8);
        assert_eq!(out.outcome.stats.blocks, out.summary.stats.blocks);

        // 探测前缀时就用尽
        let mut source = TestSource::new(b"a;b;c\nd;e;f\n".to_vec())
            .chunk(3)
            .quota_at(3);
        let out = run_with(&mut source, TextEncoding::Utf8, TableFormat::Csv, &limits());
        assert_eq!(cells(&out), vec![(0, 0, "a"), (0, 1, "b")]);
        assert_eq!(out.outcome.quality, vec![QualityFlag::Truncated]);

        // 读写失败：会话错误原样返回
        let mut task = task_for(b"");
        task.limits = limits();
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let mut block_emitter = BlockEmitter::new(&mut emitter);
        let mut source = TestSource::new(b"a,b\nc,d\n".to_vec()).chunk(2).fail_at(2);
        let error = parse(
            &mut source,
            TextEncoding::Utf8,
            TableFormat::Csv,
            TableStart::default(),
            &mut block_emitter,
            &mut sink,
            &task,
        )
        .expect_err("读写失败是会话错误");
        assert_eq!(error, ConnError::Broken);
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_quota_stop_does_not_mark_a_split_multibyte_character_as_invalid() {
        // 回归：取数配额在“中”的中间停下时，收尾曾按“输入结束”把半个字符换成 U+FFFD，给一份合法 UTF-8 的表
        // 标上 partial_failure。4 字节一段：“a,b\n”之后那一段末尾把“中”切成两半。
        let mut source = TestSource::new("a,b\n中中中中\n".as_bytes().to_vec())
            .chunk(4)
            .quota_at(8);
        let out = run_with(&mut source, TextEncoding::Utf8, TableFormat::Csv, &limits());
        assert_eq!(
            cells(&out),
            vec![(0, 0, "a"), (0, 1, "b"), (1, 0, "中")],
            "只丢掉没读到的字节，不把半个字符当内容"
        );
        assert!(
            !out.outcome.quality.contains(&QualityFlag::PartialFailure),
            "提前停下不是不合法的字节序列：{:?}",
            out.outcome.quality
        );
        assert!(out.outcome.quality.contains(&QualityFlag::Truncated));
    }

    // REQ: SBX-006
    #[test]
    fn sbx_006_deterministic_mutation_never_panics_and_keeps_invariants() {
        // 固定种子的变异：字母表里的字符随机拼接、随机段大小，断言不崩溃且输出自洽
        let alphabet = [
            'a', ',', ';', '\t', '|', '"', '\r', '\n', '中', ' ', '\u{1}',
        ];
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for round in 0..300u32 {
            let len = (next() % 300) as usize;
            let text: String = (0..len)
                .map(|_| alphabet[(next() % alphabet.len() as u64) as usize])
                .collect();
            let format = if round % 2 == 0 {
                TableFormat::Csv
            } else {
                TableFormat::Tsv
            };
            let chunk = 1 + (next() % 40) as usize;
            let mut source = TestSource::new(text.clone().into_bytes()).chunk(chunk);
            let out = run_with(&mut source, TextEncoding::Utf8, format, &limits());
            assert_eq!(out.outcome.stats.blocks, out.summary.stats.blocks);
            assert_eq!(out.outcome.stats.blocks as usize, out.blocks.len());
            if !out.blocks.is_empty() {
                assert!(matches!(out.blocks[0].kind, BlockKind::Table { .. }));
                if out.blocks[0].locator.source_span.map(|s| s.end) != Some(text.len() as u32) {
                    eprintln!(
                        "ROUND {round} chunk {chunk} len {} span {:?} text {:?}",
                        text.len(),
                        out.blocks[0].locator.source_span,
                        text
                    );
                }
                assert_eq!(
                    out.blocks[0].locator.source_span.map(|s| s.end),
                    Some(text.len() as u32)
                );
                let mut previous = (0u32, 0u32);
                for block in &out.blocks[1..] {
                    let BlockKind::TableCell { row, column, .. } = block.kind else {
                        panic!("table 之后只能是单元格");
                    };
                    assert_eq!(block.parent, Some(0));
                    assert!(previous <= (row, column), "单元格按行列顺序到达");
                    previous = (row, column);
                    let (Some(start), Some(end)) =
                        (block.locator.line_start, block.locator.line_end)
                    else {
                        panic!("单元格带行号");
                    };
                    assert!(start <= end && start >= 1);
                    if let Some(span) = block.locator.source_span {
                        assert!(text.get(span.start as usize..span.end as usize).is_some());
                    }
                    assert!(!block.text.is_empty() && !block.text.contains('\0'));
                }
            }
            if !out.outcome.quality.contains(&QualityFlag::Truncated) {
                assert_eq!(out.summary.stats.omitted_blocks, 0);
                assert_eq!(out.summary.stats.omitted_bytes, 0);
            }
            if out.outcome.quality.contains(&QualityFlag::PartialFailure) {
                // 只有不闭合的引号才会 partial_failure
                assert!(
                    out.outcome
                        .quality
                        .iter()
                        .filter(|f| **f == QualityFlag::PartialFailure)
                        .count()
                        == 1
                );
            }
        }
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_spans_beyond_u32_are_omitted_not_wrapped() {
        assert_eq!(span_of(5, 5), Some(Span { start: 5, end: 5 }));
        assert_eq!(span_of(u64::from(u32::MAX), u64::from(u32::MAX) + 1), None);
        assert_eq!(
            span_of(u64::from(u32::MAX) + 10, u64::from(u32::MAX) + 20),
            None
        );
        // Machine 直接喂数：模拟偏移超过 4 GiB 的单元格
        let mut emitter = IrEmitter::new(&limits());
        let mut sink = MemorySink {
            max_frame: usize::MAX,
            ..MemorySink::default()
        };
        let mut block_emitter = BlockEmitter::new(&mut emitter);
        {
            let mut machine = Machine::new(',', 16, 0, TableStart::default());
            machine.pos = u64::from(u32::MAX);
            let _ = machine.feed("a,b\n", &mut block_emitter, &mut sink);
            let _ = machine.end_input(&mut block_emitter, &mut sink);
            let _ = machine.finish(&mut block_emitter, &mut sink);
        }
        let _ = emitter.finish(&mut sink);
        let blocks = decode_blocks(&sink.frames);
        assert_eq!(blocks.len(), 3);
        assert!(blocks[1].locator.source_span.is_none());
        assert!(blocks[0].locator.source_span.is_none());
    }
}
