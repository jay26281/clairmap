//! `clairmap.html`：html、htm、xhtml（ADR-0036 D66 第 3 点；PRS-004、PRS-005）。`clairmap.mail` 的 HTML 正文复用
//! [`extract_text`] 与 [`emit_extracted`]（邮件正文与网页存档里的 HTML 用同一套抽取）。
//!
//! 解析只用 html5ever 的**分词器**（不用 tree builder，更不用 markup5ever_rcdom）：自己维护打开元素的栈来判断块边界、
//! 隐藏内容与表格结构。规则：
//!
//! - `title` 是 `heading`（1 级）；段落、`li`、`table` / `table_cell` 分别映射到对应块；实体由分词器解码；空白按 HTML 的
//!   规则折叠（`pre` 内保留）；
//! - 隐藏内容（PRS-004）：HTML 注释、`hidden` 属性、行内样式的 `display:none` / `visibility:hidden`、`<input type="hidden">`
//!   的名与值、`<template>`、`<noscript>`，块带 `hidden`（`HiddenReason::Other`）；
//! - 内联 `<script>`、`<style>` 的内容输出为 `code`（`language` 为 `javascript` / `css`；`application/ld+json` 等按 `type`
//!   给 `json` 或类型名），脚本里常有接口密钥；
//! - 外部引用（PRS-005，只记录绝不访问，红线 3）：`href`、`src`、`srcset`、`action`、`formaction`、`<link href>`、
//!   `<meta http-equiv="refresh">` 的 URL、`<base href>`、CSS 的 `url(...)` 与 `@import`。远程地址（`http`、`https`、`ftp`、
//!   `//`、UNC）进 `external_refs`；`data:`、`mailto:`、`javascript:` 不算外部引用；
//! - 字符集：BOM → 前 4 KiB 里的 `<meta charset>` / `http-equiv` 声明 → D52 的识别；声明不对（严格解码失败）时退回 D52；
//! - 元素数、嵌套深度、抽取的块数与文本总量、表格单元格、单块文本都在限额内截断并报告；畸形 HTML 不 panic。
//!
//! 内存：调用方先把输入读进内存（`clairmap.html` 至多 [`HTML_MAX_BYTES`]），解码成一份 `String`，再按 64 KiB 分段喂给分词器。
//! 抽取出来的块由 [`HTML_MAX_BLOCKS`] 与 [`HTML_MAX_TEXT_BYTES`] 限制，与输入大小无关。

use std::cell::RefCell;

use clairmap_contracts::ir::{
    BlockKind, ExternalRefKind, HiddenReason, Locator, QualityFlag, TextEncoding,
};
use clairmap_contracts::worker::{Task, TaskLimits, WireExternalRef};
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{
    BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::{BlockEmitter, BlockNo, BlockSpec};
use crate::kinds::text::encoding;
use crate::kinds::text::plain::TextOutcome;
use crate::kinds::text::source::{Source, SourceError};
use clairmap_contracts::worker::DoneStats;

/// `clairmap.html` 一次解析的输入字节上限：解码后的文本进内存，64 MiB 的输入在最坏情况下（UTF-16 或全 CJK 的 GB18030）
/// 约占用数百 MiB；worker 的提交内存上限是 2 GiB（`sandbox.memory_mb`）。超过的部分截断并标 `truncated`。
pub(crate) const HTML_MAX_BYTES: usize = 64 * 1024 * 1024;

/// 抽取块文本的合计上限（内存与输出量的第二道保险；发射器的 `max_blocks` / `output_stop` 是第一道）。
const HTML_MAX_TEXT_BYTES: usize = 64 * 1024 * 1024;

/// 抽取的块数上限（与任务的 `max_blocks` 取较小者）。
const HTML_MAX_BLOCKS: usize = 500_000;

/// 元素数上限：超过后不再喂输入（畸形 HTML 可以只有标签）。
const HTML_MAX_ELEMENTS: usize = 1_000_000;

/// 找 `<meta charset>` 的字节数（D66 第 3 点：前 4 KiB）。
pub(crate) const META_SNIFF_BYTES: usize = 4096;

/// 表格单元格数上限（每个单元格是一块）。
const MAX_TABLE_CELLS: usize = 100_000;

/// 一张表格缓冲的单元格文本合计上限。
const MAX_TABLE_BYTES: usize = 16 * 1024 * 1024;

/// 一条注释的最大文本（超出的截断）。
const MAX_COMMENT_BYTES: usize = 64 * 1024;

/// 一个外部引用目标的最大字节数（发射器按 `max_string` 再截）。
const MAX_REF_TARGET_BYTES: usize = 8 * 1024;

/// 抽取的限额（由任务的 `limits` 得到；`clairmap.mail` 复用同一套）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct HtmlLimits {
    /// 单块文本上限（字节）。
    pub(crate) max_block_text: usize,
    /// 抽取的块数上限。
    pub(crate) max_blocks: usize,
    /// 外部引用数上限。
    pub(crate) max_external_refs: usize,
    /// 打开元素的栈深上限。
    pub(crate) max_depth: usize,
    /// 非正文字符串上限（`code.language`、`key_value.key`）。
    pub(crate) max_string: usize,
}

impl HtmlLimits {
    /// 从任务的限额构造：`max_blocks` 与本文件的内部上限取较小者；`max_block_text` 不超过 `clairmap.text` 的设计上限。
    pub(crate) fn from_limits(limits: &TaskLimits) -> Self {
        Self {
            max_block_text: usize::try_from(limits.max_block_text)
                .unwrap_or(usize::MAX)
                .clamp(1, super::plain::MAX_BLOCK_BYTES),
            max_blocks: usize::try_from(limits.max_blocks)
                .unwrap_or(usize::MAX)
                .clamp(1, HTML_MAX_BLOCKS),
            max_external_refs: usize::try_from(limits.max_external_refs)
                .unwrap_or(usize::MAX)
                .max(1),
            max_depth: usize::try_from(limits.max_depth)
                .unwrap_or(usize::MAX)
                .max(1),
            max_string: usize::try_from(limits.max_string)
                .unwrap_or(usize::MAX)
                .max(1),
        }
    }

    /// 从任务构造。
    pub(crate) fn from_task(task: &Task) -> Self {
        Self::from_limits(&task.limits)
    }
}

/// 抽取出来的一块（[`extract_text`] 的产出）。不实现 `Debug`：文本是资料内容。
pub(crate) struct HtmlBlock {
    /// 块类型（`heading`、`paragraph`、`list_item`、`table`、`table_cell`、`code`、`comment`、`key_value`、`metadata`）。
    pub(crate) kind: BlockKind,
    /// 块的文本（实体已解码、空白已折叠；注释与脚本样式保留原文）。
    pub(crate) text: String,
    /// 隐藏原因（PRS-004）；可见内容为 `None`。
    pub(crate) hidden: Option<HiddenReason>,
    /// 父块在 [`HtmlText::blocks`] 里的下标（表格 → 单元格）；只指向更早的块。
    pub(crate) parent: Option<usize>,
    /// 起始行号（1 起，尽力而为）。
    pub(crate) line: Option<u32>,
    /// 结束行号（含）。
    pub(crate) line_end: Option<u32>,
}

/// 一条外部引用（[`HtmlText::external`]）。不实现 `Debug`：目标是资料内容。
pub(crate) struct HtmlRef {
    /// 引用类型。
    pub(crate) kind: ExternalRefKind,
    /// 目标（原样）。
    pub(crate) target: String,
    /// 所在的块（[`HtmlText::blocks`] 里的下标）；没有可归属的块时为 `None`。
    pub(crate) block: Option<usize>,
}

/// 一个 HTML 片段的抽取结果（[`extract_text`] 的产出）。不实现 `Debug`：文本与 URL 是资料内容。
pub(crate) struct HtmlText {
    /// 按阅读顺序排列的块。
    pub(crate) blocks: Vec<HtmlBlock>,
    /// 外部引用的目标（远程地址，原样）。只记录，不取回。
    pub(crate) external: Vec<HtmlRef>,
    /// 带 `hidden` 的块数。
    pub(crate) hidden_blocks: u32,
    /// 因限额略去的块数。
    pub(crate) omitted_blocks: u32,
    /// 因限额略去的字节数（包括表格单元格与注释的截断）。
    pub(crate) omitted_bytes: u64,
    /// 被截断的文本数（单块、注释、外部引用目标）。
    pub(crate) truncated_texts: u32,
    /// 有截断或略去（`done.quality` 带 `truncated`）。
    pub(crate) truncated: bool,
}

/// 从一个 HTML 片段抽取块与外部引用（`clairmap.mail` 的 HTML 正文也用它）。`html` 已按编码解码；纯函数，不做 I/O。
pub(crate) fn extract_text(html: &str, limits: &HtmlLimits) -> HtmlText {
    let sink = HtmlSink {
        state: RefCell::new(Extractor::new(limits)),
    };
    let tokenizer = Tokenizer::new(sink, TokenizerOpts::default());
    let queue = BufferQueue::default();
    const CHUNK: usize = 64 * 1024;
    let mut fed = 0_usize;
    while fed < html.len() {
        if tokenizer.sink.state.borrow().stopped() {
            break;
        }
        let mut end = (fed + CHUNK).min(html.len());
        while !html.is_char_boundary(end) {
            end -= 1;
        }
        queue.push_back(StrTendril::from(&html[fed..end]));
        // 分词器在输入不够时会留住不完整的标签，等下一段；`feed` 的返回值只对脚本执行有意义，这里忽略。
        let _ = tokenizer.feed(&queue);
        fed = end;
    }
    if fed < html.len() {
        tokenizer
            .sink
            .state
            .borrow_mut()
            .note_unprocessed((html.len() - fed) as u64);
    }
    tokenizer.end();
    tokenizer.sink.state.into_inner().finish()
}

/// 把抽取出来的块经 [`BlockEmitter`] 发出（`clairmap.html` 与 `clairmap.mail` 共用），返回发出的块数与外部引用。
/// 空白块不发（抽取时已去掉）。发射器到限额后剩下的块只计入略去量。
pub(crate) struct EmittedHtml {
    /// 发出的块数。
    pub(crate) emitted: u32,
    /// 因发射器停止而略去的块文本字节数。
    pub(crate) skipped_bytes: u64,
    /// 外部引用（`block` 已换成到达序号；对应块没发出时为 `None`）。
    pub(crate) wires: Vec<WireExternalRef>,
}

/// 发出 [`HtmlText::blocks`]；见 [`EmittedHtml`]。
pub(crate) fn emit_extracted<Sink: IrSink>(
    extracted: HtmlText,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
) -> Result<EmittedHtml, ConnError> {
    let mut arrival: Vec<Option<u32>> = vec![None; extracted.blocks.len()];
    let mut emitted = 0_u32;
    let mut skipped_bytes = 0_u64;
    for (index, block) in extracted.blocks.into_iter().enumerate() {
        let parent = block
            .parent
            .and_then(|parent| arrival.get(parent).copied().flatten())
            .map(BlockNo);
        let locator = Locator {
            line_start: block.line,
            line_end: block.line_end,
            ..Locator::default()
        };
        let text_len = block.text.len() as u64;
        let mut spec = BlockSpec::new(block.kind, block.text, locator);
        spec.parent = parent;
        spec.hidden = block.hidden;
        match emitter.emit(sink, spec)? {
            Some(no) => {
                arrival[index] = Some(no.0);
                emitted = emitted.saturating_add(1);
            }
            None => {
                // 发射器已停：这一块与后面的都不发。`IrEmitter::push` 已把这一块的文本计入略去量；
                // 后面的块同样经 `push` 记一次，这里只把停下的状态记下来。
                skipped_bytes = skipped_bytes.saturating_add(text_len);
            }
        }
    }
    let wires = extracted
        .external
        .into_iter()
        .map(|reference| WireExternalRef {
            kind: reference.kind,
            target: reference.target,
            block: reference
                .block
                .and_then(|index| arrival.get(index).copied().flatten()),
        })
        .collect();
    Ok(EmittedHtml {
        emitted,
        skipped_bytes,
        wires,
    })
}

/// `clairmap.html` 的入口：从 `source` 顺序读全部输入（已判定为文本、编码为 `encoding`），按 [`extract_text`] 抽取并产出块。
/// `encoding` 在文本路径上必有值（分派只在 `encoding::detect` 认出编码后选它）。
pub(crate) fn parse<S: Source, Sink: IrSink>(
    source: &mut S,
    encoding: Option<TextEncoding>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    task: &Task,
) -> Result<TextOutcome, ConnError> {
    let limits = HtmlLimits::from_task(task);
    let (raw, dropped) = read_prefix(source, HTML_MAX_BYTES)?;
    let (text, declared_wrong) = decode_document(&raw, encoding);
    let extracted = extract_text(&text, &limits);
    let mut quality = Vec::new();
    // 略去的字节：抽取层自己截掉的（表格、注释、上限）加上读入后被上限丢弃的。发射器因停止而略去的块由
    // `IrEmitter` 自己计入 `done.stats`，这里不重复记。
    let omitted = extracted.omitted_bytes.saturating_add(dropped);
    let truncated_texts = extracted.truncated_texts;
    let mut truncated = extracted.truncated || dropped > 0;
    let emitted = emit_extracted(extracted, emitter, sink)?;
    if emitted.skipped_bytes > 0 {
        // 发射器到限额停下：`IrEmitter` 已把剩下的块计入略去量并标 truncated，这里只合并质量标记。
        truncated = true;
    }
    if !emitted.wires.is_empty() {
        emitter.refs(sink, emitted.wires)?;
    }
    if declared_wrong {
        quality.push(QualityFlag::PartialFailure);
    }
    if truncated {
        quality.push(QualityFlag::Truncated);
    }
    Ok(TextOutcome {
        stats: DoneStats {
            blocks: emitted.emitted,
            omitted_bytes: omitted,
            truncated_texts,
            ..DoneStats::default()
        },
        quality,
    })
}

/// 顺序读至多 `cap` 字节。返回（读到的字节，因达到上限而丢弃的字节）。
fn read_prefix<S: Source>(source: &mut S, cap: usize) -> Result<(Vec<u8>, u64), ConnError> {
    let mut out = Vec::new();
    let mut dropped = 0_u64;
    loop {
        if out.len() >= cap {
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
        let room = cap - out.len();
        if chunk.len() > room {
            out.extend_from_slice(&chunk[..room]);
            dropped = dropped.saturating_add((chunk.len() - room) as u64);
            break;
        }
        out.extend_from_slice(chunk);
    }
    Ok((out, dropped))
}

/// 按 BOM → `<meta charset>` → D52 的顺序确定编码并解码整份输入（`clairmap.mail` 的 msg 正文也用它）。返回（文本，声明不对）。
pub(crate) fn decode_document(raw: &[u8], provided: Option<TextEncoding>) -> (String, bool) {
    // 1. BOM
    if raw.starts_with(b"\xEF\xBB\xBF") {
        let decoded = encoding::decode_all(raw, TextEncoding::Utf8);
        return (decoded.text, decoded.invalid);
    }
    if raw.starts_with(b"\xFF\xFE") {
        let decoded = encoding::decode_all(raw, TextEncoding::Utf16Le);
        return (decoded.text, decoded.invalid);
    }
    if raw.starts_with(b"\xFE\xFF") {
        let decoded = encoding::decode_all(raw, TextEncoding::Utf16Be);
        return (decoded.text, decoded.invalid);
    }
    // 2. `<meta charset>` / `http-equiv`（没有 BOM 时看前 4 KiB）。`utf-16` 的声明在无 BOM 时按 HTML 规范忽略。
    if let Some(label) = meta_charset(raw) {
        let lower = label.trim().to_ascii_lowercase();
        if !lower.starts_with("utf-16") && !lower.starts_with("utf16") {
            if let Some(decoded) = encoding::decode_labeled(raw, &label)
                && !decoded.invalid
            {
                return (decoded.text, false);
            }
            // 声明不对：退回 D52
            let fallback = provided.unwrap_or(TextEncoding::Utf8);
            let decoded = encoding::decode_all(raw, fallback);
            return (decoded.text, true);
        }
    }
    // 3. D52 的识别结果
    let fallback = provided.unwrap_or(TextEncoding::Utf8);
    let decoded = encoding::decode_all(raw, fallback);
    (decoded.text, decoded.invalid)
}

/// 前 [`META_SNIFF_BYTES`] 个字节里的 `<meta charset=…>` 或 `http-equiv="Content-Type"` 声明。纯 ASCII 扫描。
pub(crate) fn meta_charset(raw: &[u8]) -> Option<String> {
    let end = raw.len().min(META_SNIFF_BYTES);
    let text: String = raw[..end]
        .iter()
        .map(|byte| char::from(byte.to_ascii_lowercase()))
        .collect();
    let mut pos = 0;
    while let Some(found) = text[pos..].find("<meta") {
        let start = pos + found + 5;
        let rest = &text[start..];
        let Some(tag_end) = rest.find('>') else {
            break;
        };
        let tag = &rest[..tag_end];
        if let Some(label) = attribute_value(tag, "charset") {
            let label = label.trim();
            if !label.is_empty() {
                return Some(label.to_string());
            }
        }
        if attribute_value(tag, "http-equiv").is_some_and(|value| value.trim() == "content-type")
            && let Some(content) = attribute_value(tag, "content")
            && let Some(label) = charset_in_content(content)
        {
            return Some(label);
        }
        pos = start + tag_end + 1;
    }
    None
}

/// 标签里某个属性的值（属性名小写；`tag` 已小写）。按属性逐个扫描，引号里的内容不当属性名
/// （`content="text/html; charset=gbk"` 里的 `charset` 不是属性）。
fn attribute_value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let mut cursor = 0;
    while cursor < bytes.len() {
        while cursor < bytes.len() && (bytes[cursor].is_ascii_whitespace() || bytes[cursor] == b'/')
        {
            cursor += 1;
        }
        let name_start = cursor;
        while cursor < bytes.len()
            && !bytes[cursor].is_ascii_whitespace()
            && bytes[cursor] != b'='
            && bytes[cursor] != b'/'
        {
            cursor += 1;
        }
        if cursor == name_start {
            cursor += 1;
            continue;
        }
        let attribute = &tag[name_start..cursor];
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let mut value = "";
        if cursor < bytes.len() && bytes[cursor] == b'=' {
            cursor += 1;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < bytes.len() && (bytes[cursor] == b'"' || bytes[cursor] == b'\'') {
                let quote = bytes[cursor];
                cursor += 1;
                let start = cursor;
                while cursor < bytes.len() && bytes[cursor] != quote {
                    cursor += 1;
                }
                value = &tag[start..cursor];
                if cursor < bytes.len() {
                    cursor += 1;
                }
            } else {
                let start = cursor;
                while cursor < bytes.len()
                    && !bytes[cursor].is_ascii_whitespace()
                    && bytes[cursor] != b'>'
                {
                    cursor += 1;
                }
                value = &tag[start..cursor];
            }
        }
        if attribute.eq_ignore_ascii_case(name) {
            return Some(value);
        }
    }
    None
}

/// `content="text/html; charset=gbk"` 里的 `charset=`。
fn charset_in_content(content: &str) -> Option<String> {
    let lower = content.to_ascii_lowercase();
    let index = lower.find("charset")?;
    let mut rest = &content[index + "charset".len()..];
    rest = rest.trim_start();
    rest = rest.strip_prefix('=')?.trim_start();
    let value = if let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') {
        let inner = &rest[1..];
        let end = inner.find(quote).unwrap_or(inner.len());
        &inner[..end]
    } else {
        let end = rest
            .find(|ch: char| ch.is_ascii_whitespace() || ch == ';' || ch == '"' || ch == '\'')
            .unwrap_or(rest.len());
        &rest[..end]
    };
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

// ---------------------------------------------------------------------------------------------
// 分词器的去处：维护打开元素的栈
// ---------------------------------------------------------------------------------------------

/// 把 [`Extractor`] 包成 `TokenSink`（html5ever 的 `process_token` 只有 `&self`，所以用 `RefCell`）。
struct HtmlSink {
    state: RefCell<Extractor>,
}

impl TokenSink for HtmlSink {
    type Handle = ();

    fn process_token(&self, token: Token, line_number: u64) -> TokenSinkResult<()> {
        self.state.borrow_mut().process(token, line_number)
    }
}

/// 一个打开元素的角色（决定块类型与块边界）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// 行内或容器元素：不影响块类型。
    Normal,
    /// 标题。
    Heading(u8),
    /// 列表项。
    ListItem,
    /// 段落类块（`p`、`div` 等）。
    Block,
    /// 预格式（保留空白）。
    Pre,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChatFlow {
    Ordinary,
    Message,
    Inline,
    Separator,
}

/// 一个打开的元素。
struct Open {
    name: String,
    role: Role,
    chat: ChatFlow,
    /// 子树是否隐藏（最近的祖先隐藏原因）。
    hidden: Option<HiddenReason>,
    /// `td` / `th` 的跨列、跨行。
    col_span: u32,
    row_span: u32,
}

/// 正在收集的文本块。
#[derive(Default)]
struct TextBuffer {
    text: String,
    line: u64,
    started: bool,
}

/// 脚本 / 样式的内容（原样保留，不折叠空白）。
struct Capture {
    kind: CaptureKind,
    language: String,
    text: String,
    hidden: Option<HiddenReason>,
    line: u64,
    /// 已经因单块上限切出去过（统计用）。
    chunks: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptureKind {
    Script,
    Style,
}

/// 一个表格单元格。
struct Cell {
    row: u32,
    column: u32,
    row_span: u32,
    col_span: u32,
    text: String,
    hidden: Option<HiddenReason>,
    line: u64,
}

/// 正在缓冲的表格（只有最外层表格建块；嵌套表格的单元格文字并入外层单元格）。
struct TableBuild {
    rows: u32,
    max_columns: u32,
    current_row: u32,
    next_column: u32,
    cells: Vec<Cell>,
    open: Option<Cell>,
    cell_bytes: usize,
    hidden: Option<HiddenReason>,
    line: u64,
    omitted_cells: u32,
}

impl TableBuild {
    fn new(hidden: Option<HiddenReason>, line: u64) -> Self {
        Self {
            rows: 0,
            max_columns: 0,
            current_row: 0,
            next_column: 0,
            cells: Vec::new(),
            open: None,
            cell_bytes: 0,
            hidden,
            line,
            omitted_cells: 0,
        }
    }
}

/// 抽取的状态机。
struct Extractor {
    limits: HtmlLimits,
    blocks: Vec<HtmlBlock>,
    external: Vec<HtmlRef>,
    hidden_blocks: u32,
    omitted_blocks: u32,
    omitted_bytes: u64,
    truncated_texts: u32,
    truncated: bool,
    text_bytes: usize,
    external_omitted: u32,
    elements: usize,
    max_elements: usize,
    stopped: bool,
    last_line: u64,
    depth_omitted: u32,
    stack: Vec<Open>,
    ignored_depth: usize,
    buffer: TextBuffer,
    capture: Option<Capture>,
    table_depth: u32,
    table: Option<TableBuild>,
    list_depth: u32,
}

impl Extractor {
    fn new(limits: &HtmlLimits) -> Self {
        Self {
            limits: *limits,
            blocks: Vec::new(),
            external: Vec::new(),
            hidden_blocks: 0,
            omitted_blocks: 0,
            omitted_bytes: 0,
            truncated_texts: 0,
            truncated: false,
            text_bytes: 0,
            external_omitted: 0,
            elements: 0,
            max_elements: HTML_MAX_ELEMENTS,
            stopped: false,
            last_line: 0,
            depth_omitted: 0,
            stack: Vec::new(),
            ignored_depth: 0,
            buffer: TextBuffer::default(),
            capture: None,
            table_depth: 0,
            table: None,
            list_depth: 0,
        }
    }

    fn stopped(&self) -> bool {
        self.stopped
    }

    /// 因元素数到上限而没喂给分词器的字节：计入略去量。
    fn note_unprocessed(&mut self, bytes: u64) {
        if bytes > 0 {
            self.omitted_bytes = self.omitted_bytes.saturating_add(bytes);
            self.truncated = true;
        }
    }

    fn process(&mut self, token: Token, line: u64) -> TokenSinkResult<()> {
        if self.stopped {
            return TokenSinkResult::Continue;
        }
        self.last_line = line;
        match token {
            Token::CharacterTokens(text) => {
                self.push_text(text.as_ref(), line);
                TokenSinkResult::Continue
            }
            // NUL 由发射器去掉；这里不把它当文本。
            Token::NullCharacterToken => TokenSinkResult::Continue,
            Token::CommentToken(text) => {
                self.comment(text.as_ref(), line);
                TokenSinkResult::Continue
            }
            Token::TagToken(tag) => self.tag(tag, line),
            Token::DoctypeToken(_) | Token::EOFToken | Token::ParseError(_) => {
                TokenSinkResult::Continue
            }
        }
    }

    fn tag(&mut self, tag: Tag, line: u64) -> TokenSinkResult<()> {
        match tag.kind {
            TagKind::StartTag => self.start_tag(&tag, line),
            TagKind::EndTag => {
                self.end_tag(&tag, line);
                TokenSinkResult::Continue
            }
        }
    }

    fn start_tag(&mut self, tag: &Tag, line: u64) -> TokenSinkResult<()> {
        self.elements += 1;
        if self.elements > self.max_elements {
            self.stopped = true;
            self.truncated = true;
            return TokenSinkResult::Continue;
        }
        let name: &str = &tag.name;
        let own_hidden = element_hidden(tag, name);
        self.scan_refs(name, tag);
        if name == "br" {
            self.push_text("\n", line);
            return TokenSinkResult::Continue;
        }
        let inside_message = self
            .stack
            .last()
            .is_some_and(|open| open.chat != ChatFlow::Ordinary);
        let classes = attribute(tag, "class").unwrap_or("");
        let has_class = |names: &[&str]| {
            classes
                .split_ascii_whitespace()
                .any(|class| names.contains(&class))
        };
        let boundary = is_block_boundary(name);
        let wrapper = matches!(name, "div" | "p" | "section" | "article");
        let chat = if self.table_depth == 0
            && !self.in_pre()
            && (wrapper || name == "li")
            && has_class(&["msg", "message"])
        {
            ChatFlow::Message
        } else if inside_message && !own_hidden && (!boundary || wrapper) {
            if wrapper || name == "time" || has_class(&["who", "from_name", "time", "date"]) {
                ChatFlow::Separator
            } else {
                ChatFlow::Inline
            }
        } else {
            ChatFlow::Ordinary
        };
        match chat {
            ChatFlow::Inline => {}
            ChatFlow::Separator => self.chat_space(line),
            ChatFlow::Message => self.flush_text(line),
            ChatFlow::Ordinary if boundary || inside_message => self.flush_text(line),
            ChatFlow::Ordinary => {}
        }
        if is_void(name) {
            if name == "input"
                && attribute(tag, "type")
                    .is_some_and(|value| value.trim().eq_ignore_ascii_case("hidden"))
            {
                self.flush_text(line);
                self.emit_hidden_input(tag, line);
            }
            return TokenSinkResult::Continue;
        }
        let role = if name == "title" {
            Role::Heading(1)
        } else {
            role_of(name)
        };
        // 表格结构（只有最外层表格建块）。
        match name {
            "table" => {
                self.table_depth = self.table_depth.saturating_add(1);
                if self.table_depth == 1 {
                    let hidden = self
                        .current_hidden()
                        .or(own_hidden.then_some(HiddenReason::Other));
                    self.table = Some(TableBuild::new(hidden, line));
                }
            }
            "tr" if self.table_depth == 1 => {
                self.close_cell();
                if let Some(table) = self.table.as_mut() {
                    table.rows = table.rows.saturating_add(1);
                    table.current_row = table.rows.saturating_sub(1);
                    table.next_column = 0;
                }
            }
            "td" | "th" if self.table_depth == 1 => {
                self.close_cell();
                let hidden = self
                    .current_hidden()
                    .or(own_hidden.then_some(HiddenReason::Other));
                let col_span = span_attribute(tag, "colspan");
                let row_span = span_attribute(tag, "rowspan");
                if let Some(table) = self.table.as_mut() {
                    if table.rows == 0 {
                        table.rows = 1;
                        table.current_row = 0;
                    }
                    table.open = Some(Cell {
                        row: table.current_row,
                        column: table.next_column,
                        row_span,
                        col_span,
                        text: String::new(),
                        hidden,
                        line,
                    });
                    table.next_column = table.next_column.saturating_add(col_span);
                    table.max_columns = table.max_columns.max(table.next_column);
                }
            }
            _ => {}
        }
        if name == "ul" || name == "ol" {
            self.list_depth = self.list_depth.saturating_add(1);
        }
        self.push_open(name, role, chat, own_hidden);
        if name == "script" {
            self.start_capture(CaptureKind::Script, tag, own_hidden, line);
            return TokenSinkResult::RawData(RawKind::ScriptData);
        }
        if name == "style" {
            self.start_capture(CaptureKind::Style, tag, own_hidden, line);
            return TokenSinkResult::RawData(RawKind::Rcdata);
        }
        if name == "title" || name == "textarea" {
            return TokenSinkResult::RawData(RawKind::Rcdata);
        }
        if matches!(name, "xmp" | "iframe" | "noembed" | "noframes") {
            return TokenSinkResult::RawData(RawKind::Rawtext);
        }
        if name == "plaintext" {
            return TokenSinkResult::Plaintext;
        }
        TokenSinkResult::Continue
    }

    fn end_tag(&mut self, tag: &Tag, line: u64) {
        let name: &str = &tag.name;
        if self.ignored_depth > 0 {
            self.ignored_depth -= 1;
            return;
        }
        if self.capture.is_some() && (name == "script" || name == "style") {
            self.finish_capture();
            self.flush_text(line);
            self.pop_to(name);
            return;
        }
        let closing = self.stack.iter().rposition(|open| open.name == name);
        match closing.map(|pos| &self.stack[pos..]) {
            Some(open)
                if open
                    .iter()
                    .all(|item| matches!(item.chat, ChatFlow::Inline | ChatFlow::Separator)) =>
            {
                if open.iter().any(|item| item.chat == ChatFlow::Separator) {
                    self.chat_space(line);
                }
            }
            _ => self.flush_text(line),
        }
        if (name == "td" || name == "th" || name == "tr" || name == "table")
            && self.table_depth == 1
        {
            self.close_cell();
        }
        self.pop_to(name);
        if name == "table" && self.table_depth == 0 {
            self.finalize_table(line);
        }
    }

    fn chat_space(&mut self, line: u64) {
        if self.buffer.text.ends_with(|c: char| !c.is_whitespace()) {
            self.push_text(" ", line);
        }
    }

    fn push_open(&mut self, name: &str, role: Role, chat: ChatFlow, own_hidden: bool) {
        let hidden = self
            .current_hidden()
            .or(own_hidden.then_some(HiddenReason::Other));
        if self.stack.len() >= self.limits.max_depth {
            self.ignored_depth += 1;
            self.depth_omitted = self.depth_omitted.saturating_add(1);
            self.truncated = true;
            self.omitted_bytes = self.omitted_bytes.saturating_add(1);
            return;
        }
        self.stack.push(Open {
            name: name.to_string(),
            role,
            chat,
            hidden,
            col_span: 1,
            row_span: 1,
        });
    }

    fn pop_to(&mut self, name: &str) {
        let Some(position) = self.stack.iter().rposition(|open| open.name == name) else {
            return;
        };
        while self.stack.len() > position {
            let open = self.stack.pop().expect("刚检查过");
            match open.name.as_str() {
                "ul" | "ol" => self.list_depth = self.list_depth.saturating_sub(1),
                "table" => self.table_depth = self.table_depth.saturating_sub(1),
                _ => {}
            }
        }
    }

    fn current_hidden(&self) -> Option<HiddenReason> {
        self.stack.iter().rev().find_map(|open| open.hidden)
    }

    fn current_role(&self) -> Role {
        self.stack
            .iter()
            .rev()
            .map(|open| open.role)
            .find(|role| *role != Role::Normal)
            .unwrap_or(Role::Normal)
    }

    fn current_kind(&self) -> BlockKind {
        match self.current_role() {
            Role::Heading(level) => BlockKind::Heading { level },
            Role::ListItem => BlockKind::ListItem {
                level: self.list_depth.saturating_sub(1).min(u32::from(u8::MAX)) as u8,
            },
            Role::Block | Role::Pre | Role::Normal => BlockKind::Paragraph,
        }
    }

    fn in_pre(&self) -> bool {
        self.stack.iter().any(|open| open.role == Role::Pre)
    }

    fn push_text(&mut self, mut text: &str, line: u64) {
        if text.is_empty() {
            return;
        }
        if self.capture.is_some() {
            while !text.is_empty() {
                let room = self.limits.max_block_text.saturating_sub(
                    self.capture
                        .as_ref()
                        .map_or(0, |capture| capture.text.len()),
                );
                if room == 0 {
                    self.flush_capture_chunk(line);
                    continue;
                }
                let mut cut = text.len().min(room);
                while !text.is_char_boundary(cut) {
                    cut -= 1;
                }
                if cut == 0 {
                    self.flush_capture_chunk(line);
                    continue;
                }
                if let Some(capture) = self.capture.as_mut() {
                    capture.text.push_str(&text[..cut]);
                }
                text = &text[cut..];
                if !text.is_empty() {
                    self.flush_capture_chunk(line);
                }
            }
            return;
        }
        if self.table_depth == 1
            && self
                .table
                .as_ref()
                .is_some_and(|table| table.open.is_some())
        {
            self.append_cell_text(text);
            return;
        }
        while !text.is_empty() {
            let room = self
                .limits
                .max_block_text
                .saturating_sub(self.buffer.text.len());
            if room == 0 {
                self.flush_text(line);
                continue;
            }
            let mut cut = text.len().min(room);
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            if cut == 0 {
                self.flush_text(line);
                continue;
            }
            if !self.buffer.started {
                self.buffer.started = true;
                self.buffer.line = line;
            }
            self.buffer.text.push_str(&text[..cut]);
            text = &text[cut..];
            if !text.is_empty() {
                self.flush_text(line);
            }
        }
    }

    /// 把缓冲的文本按当前角色收成一块或几块（表格内则并进单元格）。
    fn flush_text(&mut self, line: u64) {
        if self.buffer.text.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.buffer.text);
        let start = self.buffer.line;
        self.buffer.started = false;
        if self.table_depth == 1
            && self
                .table
                .as_ref()
                .is_some_and(|table| table.open.is_some())
        {
            self.append_cell_text(&text);
            return;
        }
        let hidden = self.current_hidden();
        let text = if self.in_pre() {
            text
        } else {
            collapse_whitespace(&text)
        };
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let kind = self.current_kind();
        self.emit_text_chunks(kind, text, hidden, start, line);
    }

    /// 按单块上限把一段文本切成若干块。
    fn emit_text_chunks(
        &mut self,
        kind: BlockKind,
        mut text: &str,
        hidden: Option<HiddenReason>,
        start: u64,
        end: u64,
    ) {
        while !text.is_empty() {
            let mut cut = text.len().min(self.limits.max_block_text);
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            if cut == 0 {
                break;
            }
            let (piece, rest) = text.split_at(cut);
            self.push_block(kind.clone(), piece.to_string(), hidden, None, start, end);
            text = rest;
        }
    }

    #[allow(clippy::too_many_arguments, reason = "块的位置与归属都是独立的字段")]
    fn push_block(
        &mut self,
        kind: BlockKind,
        text: String,
        hidden: Option<HiddenReason>,
        parent: Option<usize>,
        start: u64,
        end: u64,
    ) -> Option<usize> {
        if self.blocks.len() >= self.limits.max_blocks
            || self.text_bytes.saturating_add(text.len()) > HTML_MAX_TEXT_BYTES
        {
            self.omitted_blocks = self.omitted_blocks.saturating_add(1);
            self.omitted_bytes = self.omitted_bytes.saturating_add(text.len() as u64);
            self.truncated = true;
            return None;
        }
        let index = self.blocks.len();
        if hidden.is_some() {
            self.hidden_blocks = self.hidden_blocks.saturating_add(1);
        }
        self.text_bytes = self.text_bytes.saturating_add(text.len());
        self.blocks.push(HtmlBlock {
            kind,
            text,
            hidden,
            parent,
            line: u32::try_from(start).ok(),
            line_end: u32::try_from(end).ok(),
        });
        Some(index)
    }

    fn comment(&mut self, text: &str, line: u64) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        self.flush_text(line);
        let kept = truncate_utf8(text, MAX_COMMENT_BYTES);
        if kept.len() < text.len() {
            self.truncated_texts = self.truncated_texts.saturating_add(1);
            self.truncated = true;
            self.omitted_bytes = self
                .omitted_bytes
                .saturating_add((text.len() - kept.len()) as u64);
        }
        let text = kept;
        self.push_block(
            BlockKind::Comment { author: None },
            text.to_string(),
            Some(HiddenReason::Other),
            None,
            line,
            line,
        );
    }

    fn emit_hidden_input(&mut self, tag: &Tag, line: u64) {
        let name = attribute(tag, "name").unwrap_or("").trim();
        let value = attribute(tag, "value").unwrap_or("").trim();
        if name.is_empty() && value.is_empty() {
            return;
        }
        let kind = if name.is_empty() {
            BlockKind::Metadata {
                name: "input".to_string(),
            }
        } else {
            BlockKind::KeyValue {
                key: truncate_utf8(name, self.limits.max_string).to_string(),
            }
        };
        self.push_block(
            kind,
            value.to_string(),
            Some(HiddenReason::Other),
            None,
            line,
            line,
        );
    }

    fn start_capture(&mut self, kind: CaptureKind, tag: &Tag, own_hidden: bool, line: u64) {
        let language = match kind {
            CaptureKind::Style => "css".to_string(),
            CaptureKind::Script => script_language(attribute(tag, "type"), self.limits.max_string),
        };
        let hidden = self
            .current_hidden()
            .or(own_hidden.then_some(HiddenReason::Other));
        self.capture = Some(Capture {
            kind,
            language,
            text: String::new(),
            hidden,
            line,
            chunks: 0,
        });
    }

    /// 把当前脚本 / 样式缓冲收成 `code` 块（到单块上限时切块）。
    fn flush_capture_chunk(&mut self, line: u64) {
        let Some(capture) = self.capture.as_mut() else {
            return;
        };
        if capture.text.is_empty() {
            return;
        }
        let text = std::mem::take(&mut capture.text);
        let is_style = capture.kind == CaptureKind::Style;
        let language = capture.language.clone();
        let hidden = capture.hidden;
        let start = capture.line;
        capture.chunks = capture.chunks.saturating_add(1);
        capture.line = line;
        if is_style {
            // `<style>` 里的 `url(...)` 与 `@import` 也是外部引用（PRS-005）。
            self.scan_css(&text);
        }
        let kind = BlockKind::Code {
            language: Some(language),
        };
        self.emit_text_chunks(kind, &text, hidden, start, line);
    }

    fn finish_capture(&mut self) {
        self.flush_capture_chunk(self.last_line);
        self.capture = None;
    }

    // ----- 表格 ---------------------------------------------------------------------------

    fn append_cell_text(&mut self, text: &str) {
        let max = self.limits.max_block_text;
        let Some(table) = self.table.as_mut() else {
            return;
        };
        let Some(cell) = table.open.as_mut() else {
            return;
        };
        if !cell.text.is_empty() && !cell.text.ends_with(char::is_whitespace) {
            cell.text.push('\n');
        }
        let room = max.saturating_sub(cell.text.len());
        let mut cut = text.len().min(room);
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        cell.text.push_str(&text[..cut]);
        if cut < text.len() {
            self.truncated = true;
            self.truncated_texts = self.truncated_texts.saturating_add(1);
            self.omitted_bytes = self.omitted_bytes.saturating_add((text.len() - cut) as u64);
        }
    }

    fn close_cell(&mut self) {
        let Some(table) = self.table.as_mut() else {
            return;
        };
        let Some(cell) = table.open.take() else {
            return;
        };
        if table.cells.len() >= MAX_TABLE_CELLS
            || table.cell_bytes.saturating_add(cell.text.len()) > MAX_TABLE_BYTES
        {
            table.omitted_cells = table.omitted_cells.saturating_add(1);
            self.omitted_blocks = self.omitted_blocks.saturating_add(1);
            self.omitted_bytes = self.omitted_bytes.saturating_add(cell.text.len() as u64);
            self.truncated = true;
            return;
        }
        table.cell_bytes = table.cell_bytes.saturating_add(cell.text.len());
        table.cells.push(cell);
    }

    fn finalize_table(&mut self, line: u64) {
        self.close_cell();
        let Some(table) = self.table.take() else {
            return;
        };
        if table.rows == 0 && table.cells.is_empty() {
            return;
        }
        let rows = table.rows.max(1);
        let columns = table.max_columns.max(1);
        let index = self.push_block(
            BlockKind::Table { rows, columns },
            String::new(),
            table.hidden,
            None,
            table.line,
            line,
        );
        let Some(index) = index else {
            return;
        };
        for cell in table.cells {
            let text = collapse_whitespace(&cell.text);
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            self.push_block(
                BlockKind::TableCell {
                    row: cell.row,
                    column: cell.column,
                    row_span: cell.row_span,
                    col_span: cell.col_span,
                },
                text.to_string(),
                cell.hidden,
                Some(index),
                cell.line,
                line,
            );
        }
        if table.omitted_cells > 0 {
            self.truncated = true;
        }
    }

    // ----- 外部引用 -----------------------------------------------------------------------

    fn push_ref(&mut self, preferred: ExternalRefKind, raw: &str) {
        let raw = raw.trim();
        if raw.is_empty() {
            return;
        }
        let Some(kind) = classify_remote(raw, preferred) else {
            return;
        };
        if self.external.len() >= self.limits.max_external_refs {
            self.external_omitted = self.external_omitted.saturating_add(1);
            self.truncated = true;
            return;
        }
        let target = if raw.len() > MAX_REF_TARGET_BYTES {
            self.truncated_texts = self.truncated_texts.saturating_add(1);
            self.truncated = true;
            truncate_utf8(raw, MAX_REF_TARGET_BYTES).to_string()
        } else {
            raw.to_string()
        };
        self.external.push(HtmlRef {
            kind,
            target,
            block: Some(self.blocks.len()),
        });
    }

    fn scan_refs(&mut self, name: &str, tag: &Tag) {
        if let Some(style) = attribute(tag, "style") {
            self.scan_css(style);
        }
        match name {
            "a" | "area" => {
                if let Some(href) = attribute(tag, "href") {
                    self.push_ref(ExternalRefKind::Hyperlink, href);
                }
            }
            "link" => {
                if let Some(href) = attribute(tag, "href") {
                    self.push_ref(ExternalRefKind::Other, href);
                }
            }
            "img" => {
                if let Some(src) = attribute(tag, "src") {
                    self.push_ref(ExternalRefKind::ExternalImage, src);
                }
                if let Some(srcset) = attribute(tag, "srcset") {
                    for candidate in srcset.split(',') {
                        if let Some(url) = candidate.split_whitespace().next() {
                            self.push_ref(ExternalRefKind::ExternalImage, url);
                        }
                    }
                }
            }
            "script" => {
                if let Some(src) = attribute(tag, "src") {
                    self.push_ref(ExternalRefKind::Other, src);
                }
            }
            "iframe" | "frame" | "embed" | "audio" | "video" | "source" | "track" => {
                if let Some(src) = attribute(tag, "src") {
                    self.push_ref(ExternalRefKind::Other, src);
                }
            }
            "object" => {
                if let Some(data) = attribute(tag, "data") {
                    self.push_ref(ExternalRefKind::Other, data);
                }
            }
            "form" => {
                if let Some(action) = attribute(tag, "action") {
                    self.push_ref(ExternalRefKind::Other, action);
                }
            }
            "input" | "button" => {
                if let Some(action) = attribute(tag, "formaction") {
                    self.push_ref(ExternalRefKind::Other, action);
                }
            }
            "base" => {
                if let Some(href) = attribute(tag, "href") {
                    self.push_ref(ExternalRefKind::Other, href);
                }
            }
            "blockquote" | "q" | "del" | "ins" => {
                if let Some(cite) = attribute(tag, "cite") {
                    self.push_ref(ExternalRefKind::Hyperlink, cite);
                }
            }
            "meta" => {
                if attribute(tag, "http-equiv")
                    .is_some_and(|value| value.trim().eq_ignore_ascii_case("refresh"))
                    && let Some(content) = attribute(tag, "content")
                    && let Some(url) = refresh_url(content)
                {
                    self.push_ref(ExternalRefKind::Other, &url);
                }
            }
            _ => {}
        }
    }

    /// CSS 的 `url(...)` 与 `@import`（行内 `style` 与 `<style>` 的内容）。
    fn scan_css(&mut self, css: &str) {
        let lower: Vec<u8> = css
            .as_bytes()
            .iter()
            .map(|byte| byte.to_ascii_lowercase())
            .collect();
        let mut from = 0;
        while let Some(found) = find_bytes(&lower[from..], b"url(") {
            let open = from + found + 4;
            let Some(close) = lower[open..].iter().position(|byte| *byte == b')') else {
                break;
            };
            let value = css[open..open + close].trim();
            let value = value.trim_matches(|ch| ch == '"' || ch == '\'');
            if !value.is_empty() {
                let kind = css_ref_kind(css, open);
                self.push_ref(kind, value);
            }
            from = open + close + 1;
        }
        let mut from = 0;
        while let Some(found) = find_bytes(&lower[from..], b"@import") {
            let mut cursor = from + found + 7;
            while cursor < lower.len() && lower[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < lower.len() && lower[cursor] != b'u' {
                let rest = &css[cursor..];
                let url = rest
                    .strip_prefix('"')
                    .and_then(|rest| rest.split('"').next())
                    .or_else(|| {
                        rest.strip_prefix('\'')
                            .and_then(|rest| rest.split('\'').next())
                    });
                if let Some(url) = url
                    && !url.is_empty()
                {
                    self.push_ref(ExternalRefKind::Other, url);
                }
            }
            from = from + found + 7;
        }
    }

    fn finish(mut self) -> HtmlText {
        self.flush_text(self.last_line);
        if self.capture.is_some() {
            self.finish_capture();
        }
        if self.table.is_some() {
            self.finalize_table(self.last_line);
        }
        let block_count = self.blocks.len();
        for reference in &mut self.external {
            if reference.block.is_some_and(|index| index >= block_count) {
                reference.block = None;
            }
        }
        HtmlText {
            blocks: self.blocks,
            external: self.external,
            hidden_blocks: self.hidden_blocks,
            omitted_blocks: self.omitted_blocks,
            omitted_bytes: self.omitted_bytes,
            truncated_texts: self.truncated_texts,
            truncated: self.truncated,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 纯函数
// ---------------------------------------------------------------------------------------------

/// 元素自身的隐藏标记（`hidden` 属性、行内样式、`template`、`noscript`）。
fn element_hidden(tag: &Tag, name: &str) -> bool {
    attribute(tag, "hidden").is_some()
        || name == "template"
        || name == "noscript"
        || attribute(tag, "style").is_some_and(style_hides)
}

/// 行内样式里的 `display:none` / `visibility:hidden`（大小写与 `!important` 都不敏感）。
fn style_hides(style: &str) -> bool {
    for declaration in style.split(';') {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let property = property.trim().to_ascii_lowercase();
        let mut value = value.trim().to_ascii_lowercase();
        if let Some(stripped) = value.strip_suffix("!important") {
            value = stripped.trim().to_string();
        }
        if (property == "display" && value == "none")
            || (property == "visibility" && value == "hidden")
        {
            return true;
        }
    }
    false
}

/// 元素是否是空元素（没有内容，也没有结束标签）。
fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "command"
            | "embed"
            | "frame"
            | "hr"
            | "img"
            | "input"
            | "keygen"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

/// 会结束当前文本块的元素（块级元素）。
fn is_block_boundary(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "caption"
            | "center"
            | "dd"
            | "details"
            | "dir"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "li"
            | "main"
            | "menu"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "section"
            | "summary"
            | "table"
            | "tbody"
            | "td"
            | "tfoot"
            | "th"
            | "thead"
            | "tr"
            | "ul"
            | "title"
            | "script"
            | "style"
            | "textarea"
            | "xmp"
            | "iframe"
            | "noembed"
            | "noframes"
            | "plaintext"
    )
}

/// 元素的角色。
fn role_of(name: &str) -> Role {
    match name {
        "h1" => Role::Heading(1),
        "h2" => Role::Heading(2),
        "h3" => Role::Heading(3),
        "h4" => Role::Heading(4),
        "h5" => Role::Heading(5),
        "h6" => Role::Heading(6),
        "li" => Role::ListItem,
        "pre" => Role::Pre,
        "p" | "div" | "blockquote" | "section" | "article" | "header" | "footer" | "main"
        | "nav" | "aside" | "address" | "fieldset" | "figure" | "figcaption" | "details"
        | "summary" | "dl" | "dt" | "dd" | "form" | "center" | "dir" | "menu" | "caption"
        | "tbody" | "thead" | "tfoot" => Role::Block,
        _ => Role::Normal,
    }
}

/// 元素的属性值（属性名小写；html5ever 已把属性名转小写）。
fn attribute<'a>(tag: &'a Tag, name: &str) -> Option<&'a str> {
    tag.attrs
        .iter()
        .find(|attr| &*attr.name.local == name)
        .map(|attr| attr.value.as_ref())
}

/// `colspan` / `rowspan`：1–65534，缺省与非法值都是 1。
fn span_attribute(tag: &Tag, name: &str) -> u32 {
    attribute(tag, name)
        .and_then(|value| value.trim().parse::<u32>().ok())
        .filter(|value| (1..=65534).contains(value))
        .unwrap_or(1)
}

/// 脚本的 `language`：没有 `type` 或 JavaScript 的各种写法是 `javascript`，JSON 系是 `json`，其余按声明的类型。
fn script_language(kind: Option<&str>, max_string: usize) -> String {
    let kind = kind.unwrap_or("").trim().to_ascii_lowercase();
    match kind.as_str() {
        ""
        | "module"
        | "text/javascript"
        | "application/javascript"
        | "text/ecmascript"
        | "application/ecmascript"
        | "text/jscript"
        | "text/livescript" => "javascript".to_string(),
        "application/ld+json" | "application/json" | "text/json" => "json".to_string(),
        other => truncate_utf8(other, max_string).to_string(),
    }
}

/// 空白折叠（HTML 的默认空白规则）：连续的空白字符变成一个空格，首尾由调用方去。
fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(64 * 1024));
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

/// 在字符边界上截到至多 `max` 字节。
pub(crate) fn truncate_utf8(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// 字节子串查找（`needle` 小写）。
fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// 远程地址的分类：UNC → `unc_path`；`//`、`http(s)://`、`ftp(s)://` 按引用出现的属性给 kind；
/// `data:`、`mailto:`、`javascript:` 与相对地址不算外部引用。
pub(super) fn classify_remote(raw: &str, preferred: ExternalRefKind) -> Option<ExternalRefKind> {
    if raw.starts_with("\\\\") {
        return Some(ExternalRefKind::UncPath);
    }
    if raw.starts_with("//") {
        return Some(preferred);
    }
    let bytes = raw.as_bytes();
    for scheme in [&b"https://"[..], b"http://", b"ftps://", b"ftp://"] {
        if bytes.len() >= scheme.len() && bytes[..scheme.len()].eq_ignore_ascii_case(scheme) {
            return Some(preferred);
        }
    }
    None
}

/// CSS `url(...)` 的引用类型：背景、边框图片、列表图标、内容与遮罩按外链图片，其余是其他。
fn css_ref_kind(css: &str, url_start: usize) -> ExternalRefKind {
    let lower: Vec<u8> = css.as_bytes()[..url_start]
        .iter()
        .map(|byte| byte.to_ascii_lowercase())
        .collect();
    let mut start = 0;
    for (index, byte) in lower.iter().enumerate() {
        if matches!(*byte, b';' | b'{' | b'}') {
            start = index + 1;
        }
    }
    let declaration = &lower[start..];
    let Some(colon) = declaration.iter().position(|byte| *byte == b':') else {
        return ExternalRefKind::Other;
    };
    let property = String::from_utf8_lossy(&declaration[..colon]);
    if [
        "background",
        "border-image",
        "list-style",
        "content",
        "mask",
    ]
    .iter()
    .any(|needle| property.contains(needle))
    {
        ExternalRefKind::ExternalImage
    } else {
        ExternalRefKind::Other
    }
}

/// `<meta http-equiv="refresh" content="5; url=http://…">` 里的 URL。
fn refresh_url(content: &str) -> Option<String> {
    let lower = content.to_ascii_lowercase();
    let index = lower.find("url")?;
    let mut rest = content[index + 3..].trim_start();
    rest = rest.strip_prefix('=')?.trim_start();
    let value = if let Some(quote) = rest.chars().next().filter(|ch| *ch == '"' || *ch == '\'') {
        let inner = &rest[1..];
        let end = inner.find(quote).unwrap_or(inner.len());
        &inner[..end]
    } else {
        let end = rest
            .find(|ch: char| ch == ';' || ch.is_whitespace())
            .unwrap_or(rest.len());
        &rest[..end]
    };
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

#[cfg(test)]
mod tests;
