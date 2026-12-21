//! YAML（`clairmap.config`）：`saphyr-parser` 的事件（非递归、带字节位置的 `Span`）加自写的注释扫描。
//!
//! - 每个叶子标量一个 `key_value`：映射的键进路径（点连接），序列元素是 `[i]`；块标量（`|`、`>`）是叶子；
//! - 没有叶子的命名流式容器保留键路径和定位，空文本表示没有标量值；
//! - 嵌套（映射 / 序列的层级）超过 [`CONFIG_MAX_DEPTH`]、扫描错误：失败（整份退回行组分块）；
//! - 注释：`saphyr-parser` 不产出注释事件，所以这里另扫一遍——每行找一个不在单引号、双引号或块标量内部的 `#`
//!   （须在行首或空白之后），到行尾为止是一条 `paragraph`；
//! - 别名（`*x`）：不展开，叶子保留源文的名字；
//! - 没有值的键（`key:` 后面是另一个键或空）记成值为空串的叶子；
//! - 多文档（`---` 分隔）：第二个文档起键路径从头，照常产出。
//!
//! 标量文本按库给的事件原样（库已解掉引号与折叠），不再解析成布尔 / 数字——`text` 是“值的文本形式”。

use saphyr_parser::{Event, Parser, ScalarStyle, Span, SpannedEventReceiver};

use super::CONFIG_MAX_DEPTH;
use super::common::{self, Collected, LineIndex};
use clairmap_contracts::ir::{FieldRecord, FieldRecordKind};

/// 栈的一层。
enum Level {
    Seq {
        next: usize,
    },
    Map {
        /// `true`：下一个标量是键；`false`：下一个标量是值。
        at_key: bool,
        /// 等待值的键在源文件里的区间（容器关闭时它还没有值：按这里记一个空值的叶子）。
        key_span: Option<(usize, usize)>,
    },
}

type SourceKey = (usize, usize);
type ContainerKey = (SourceKey, usize, u64);

/// 收集事件的接收器：不递归。
struct Collector<'a> {
    text: &'a str,
    lines: &'a LineIndex,
    out: &'a mut Collected,
    path: common::KeyPath,
    stack: Vec<Level>,
    records: Vec<Option<FieldRecord>>,
    container_keys: Vec<Option<ContainerKey>>,
    failed: bool,
}

fn span_range(text: &str, lines: &LineIndex, span: &Span) -> (usize, usize) {
    // 库的 Marker::index 按字符计（不是字节）：换成字节偏移，再用 `get` 式的防御对齐到字符边界
    let mut start = lines.char_to_byte(span.start.index()).min(text.len());
    let mut end = lines.char_to_byte(span.end.index()).min(text.len());
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (start, end.max(start))
}

impl<'a> Collector<'a> {
    fn new(text: &'a str, lines: &'a LineIndex, out: &'a mut Collected) -> Self {
        Self {
            text,
            lines,
            out,
            path: common::KeyPath::default(),
            stack: Vec::with_capacity(16),
            records: Vec::with_capacity(16),
            container_keys: Vec::with_capacity(16),
            failed: false,
        }
    }

    /// 容器开始：先把父层里等着的键（或序列下标）推进路径。
    fn enter(&mut self, start: usize) -> bool {
        if self.stack.len() >= CONFIG_MAX_DEPTH {
            self.failed = true;
            return false;
        }
        let key = match self.stack.last_mut() {
            Some(Level::Seq { next }) => {
                self.path.push_index(*next);
                *next += 1;
                None
            }
            Some(Level::Map { at_key, key_span }) => {
                // 键后面直接是容器：键已在读到它时推进路径，值就是容器
                *at_key = true;
                key_span.take()
            }
            None => {
                if !self.path.is_empty() {
                    self.path.pop();
                }
                None
            }
        };
        self.container_keys
            .push(key.map(|span| (span, start, self.out.accounted_blocks())));
        true
    }

    /// 容器关闭：弹一层，路径跟着弹；父映射里等着的键到此有了值（就是刚关的容器），不再等。
    fn leave(&mut self, closing: usize) {
        self.stack.pop();
        if let Some(Some(((key_start, key_end), start, before))) = self.container_keys.pop() {
            if self.out.accounted_blocks() == before
                && let Some(raw) = self.text.get(start..=closing)
                && matches!(
                    (raw.as_bytes().first(), raw.as_bytes().last()),
                    (Some(b'['), Some(b']')) | (Some(b'{'), Some(b'}'))
                )
            {
                // 定界符是语法，注释由扫描器单独出段落。容器区间只用于定位。
                common::emit_labeled_leaf(
                    self.out,
                    self.lines,
                    &self.path,
                    None,
                    "",
                    start..closing + 1,
                );
            }
            if self.out.accounted_blocks() > before {
                self.out.coverage.mark(key_start..key_end);
            }
        }
        self.path.restore_record(self.records.pop().flatten());
        if !self.path.is_empty() {
            self.path.pop();
        }
        if let Some(Level::Map { at_key, key_span }) = self.stack.last_mut() {
            *at_key = true;
            *key_span = None;
        }
    }

    /// 映射关闭时还等着值的键：记成空值的叶子（位置是键本身）。
    fn close_pending_key(&mut self) {
        if let Some(Level::Map { at_key, key_span }) = self.stack.last_mut()
            && !*at_key
            && let Some((start, end)) = key_span.take()
        {
            common::emit_leaf(self.out, self.lines, &self.path, "", start, end);
            self.path.pop();
            *at_key = true;
        }
    }

    fn scalar(&mut self, value: &str, start: usize, end: usize) {
        match self.stack.last_mut() {
            Some(Level::Map { at_key, key_span }) if *at_key => {
                // 键：推进路径，等值
                self.path.push(value);
                *at_key = false;
                *key_span = Some((start, end));
            }
            Some(Level::Map { at_key, key_span }) => {
                // 值：路径里有键
                common::emit_leaf(self.out, self.lines, &self.path, value, start, end);
                if let Some((start, end)) = key_span.take() {
                    self.out.coverage.mark(start..end);
                }
                self.path.pop();
                *at_key = true;
            }
            Some(Level::Seq { next }) => {
                let previous = self.path.set_record(FieldRecordKind::ArrayElement, start);
                self.path.push_index(*next);
                common::emit_leaf(self.out, self.lines, &self.path, value, start, end);
                self.path.pop();
                self.path.restore_record(previous);
                *next += 1;
            }
            None => {
                // 顶层标量：键为空串
                common::emit_leaf(self.out, self.lines, &self.path, value, start, end);
            }
        }
    }
}

impl SpannedEventReceiver<'_> for Collector<'_> {
    fn on_event(&mut self, event: Event<'_>, span: Span) {
        if self.failed {
            return;
        }
        let (start, end) = span_range(self.text, self.lines, &span);
        match event {
            Event::StreamStart
            | Event::StreamEnd
            | Event::DocumentStart(_)
            | Event::DocumentEnd => {
                self.close_pending_key();
                self.stack.clear();
                self.records.clear();
                self.container_keys.clear();
                self.path = common::KeyPath::default();
                if matches!(event, Event::DocumentStart(true) | Event::DocumentEnd)
                    && matches!(self.text.get(start..end), Some("---" | "..."))
                {
                    self.out.coverage.mark(start..end);
                }
            }
            Event::Alias(_) => {
                if let Some(name) = self.text.get(start..end) {
                    self.scalar(name, start, end);
                }
            }
            Event::Scalar(value, style, _, _) => {
                // 没有值的键（`key:`）库给一个 `~` 的空标量：记成空串
                let value = if value == "~" && style == ScalarStyle::Plain && start == end {
                    String::new()
                } else {
                    value.to_string()
                };
                self.scalar(&value, start, end);
            }
            Event::SequenceStart(_, _) | Event::MappingStart(_, _) => {
                if !self.enter(start) {
                    return;
                }
                let map = matches!(event, Event::MappingStart(_, _));
                let previous = self.path.set_record(
                    if map {
                        FieldRecordKind::Object
                    } else {
                        FieldRecordKind::ArrayElement
                    },
                    start,
                );
                self.records.push(previous);
                self.stack.push(if map {
                    Level::Map {
                        at_key: true,
                        key_span: None,
                    }
                } else {
                    Level::Seq { next: 0 }
                });
            }
            Event::SequenceEnd => self.leave(start),
            Event::MappingEnd => {
                self.close_pending_key();
                self.leave(start);
            }
            Event::Nothing => {}
        }
    }
}

pub(crate) fn parse(text: &str, lines: &LineIndex, out: &mut Collected) -> bool {
    let mut collector = Collector::new(text, lines, out);
    let mut parser = Parser::new_from_str(text);
    if parser.load(&mut collector, true).is_err() || collector.failed {
        return false;
    }
    for comment in scan_comments(text) {
        if let Some(body) = text.get(comment.start..comment.end) {
            let body = body.strip_prefix('#').unwrap_or(body);
            let lead = body.len() - body.trim_start().len();
            let start = comment.start + 1 + lead;
            out.coverage.mark(comment.start..start);
            out.comment(body.trim(), start, comment.end, lines);
        }
    }
    true
}

/// 一条注释的字节区间（含 `#`）。
struct CommentSpan {
    start: usize,
    end: usize,
}

/// 每行找注释：不在单引号、双引号或块标量内部；`#` 在行首（去空白后）或空白之后。
fn scan_comments(text: &str) -> Vec<CommentSpan> {
    let bytes = text.as_bytes();
    let mut result = Vec::new();
    // 块标量：头行的缩进；后续行缩进更大的是内容
    let mut block_indent: Option<usize> = None;
    let mut line_start = 0usize;
    while line_start <= bytes.len() {
        if line_start >= bytes.len() {
            break;
        }
        let line_end = to_eol(bytes, line_start);
        let line = &bytes[line_start..line_end];
        let indent = count_indent(line);
        if let Some(header) = block_indent {
            if line_is_blank(line) || indent > header {
                line_start = line_end + 1;
                continue;
            }
            block_indent = None;
        }
        let mut quote: Option<u8> = None;
        let mut found = None;
        let mut i = indent;
        while i < line.len() {
            let b = line[i];
            match quote {
                Some(q) => {
                    if b == b'\\' && q == b'"' {
                        i += 2;
                        continue;
                    }
                    if b == q {
                        if q == b'\'' && line.get(i + 1) == Some(&b'\'') {
                            i += 2;
                            continue;
                        }
                        quote = None;
                    }
                    i += 1;
                }
                None => match b {
                    b'\'' | b'"' => {
                        quote = Some(b);
                        i += 1;
                    }
                    b'|' | b'>' => {
                        // 块标量头：`|`、`|-`、`|+2`、`>-` 等，后面只能跟空白或注释
                        let rest = &line[i + 1..];
                        let mut j = 0;
                        while j < rest.len()
                            && (rest[j].is_ascii_digit() || rest[j] == b'-' || rest[j] == b'+')
                        {
                            j += 1;
                        }
                        let k = skip_ascii_ws(rest, j);
                        if k == rest.len() || rest[k] == b'#' {
                            block_indent = Some(indent);
                            if rest.get(k) == Some(&b'#') && k > 0 {
                                found = Some(i + 1 + k);
                            }
                            break;
                        }
                        i += 1;
                    }
                    b'#' => {
                        if i == indent || line[i - 1] == b' ' || line[i - 1] == b'\t' {
                            found = Some(i);
                        }
                        break;
                    }
                    _ => i += 1,
                },
            }
        }
        if let Some(at) = found {
            let end = line_end_trimmed(line, at);
            result.push(CommentSpan {
                start: line_start + at,
                end: line_start + end,
            });
        }
        line_start = line_end + 1;
    }
    result
}

fn to_eol(bytes: &[u8], start: usize) -> usize {
    let mut j = start;
    while j < bytes.len() && bytes[j] != b'\n' {
        j += 1;
    }
    // 行尾的 \r 不属于本行内容
    if j > start && bytes[j - 1] == b'\r' {
        j -= 1;
    }
    j
}

fn count_indent(line: &[u8]) -> usize {
    let mut i = 0;
    while i < line.len() && (line[i] == b' ' || line[i] == b'\t') {
        i += 1;
    }
    i
}

fn skip_ascii_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    i
}

fn line_is_blank(line: &[u8]) -> bool {
    line.iter()
        .all(|b| *b == b' ' || *b == b'\t' || *b == b'\r')
}

fn line_end_trimmed(line: &[u8], from: usize) -> usize {
    let mut end = line.len();
    while end > from && (line[end - 1] == b' ' || line[end - 1] == b'\t' || line[end - 1] == b'\r')
    {
        end -= 1;
    }
    end
}
