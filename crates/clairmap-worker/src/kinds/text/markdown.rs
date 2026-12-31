//! 显式分隔行的 Markdown 表。先在内存预算内规划整份输出，再决定是否发结构块。
//! 回退使用原分段器，避免把原本能发布的资料变成超过图谱限额的资料。

use std::{collections::HashMap, iter::Peekable, ops::Range};

use clairmap_contracts::{
    common::Span,
    ir::{BlockKind, ExternalRefKind, Locator, MAX_GRAPH_DOCUMENT_BLOCKS, TextEncoding},
    parse_cmd::{MarkdownTableFallback, MarkdownTableNotice},
    worker::{Task, WireExternalRef},
};

use super::{
    blocks::{BlockNo, BlockSpec},
    encoding::{Decoder, Detected},
    plain,
    source::{Source, SourceError},
};
use crate::frame::ConnError;

const MAX_INPUT: u64 = 16 * 1024 * 1024;
const MAX_DECODED: usize = 32 * 1024 * 1024;
const MAX_DEPTH: usize = 64;
const MAX_FRONT_MATTER: u64 = 64 * 1024;

pub(super) enum Reading {
    Planned(Plan),
    Plain(MarkdownTableNotice),
}

pub(super) fn read(
    source: &mut impl Source,
    encoding: TextEncoding,
    task: &Task,
) -> Result<Reading, ConnError> {
    let fallback = |reason| {
        Reading::Plain(MarkdownTableNotice {
            fallback: Some(reason),
            ..MarkdownTableNotice::default()
        })
    };
    if source.len() > MAX_INPUT {
        return Ok(fallback(MarkdownTableFallback::PlanningBudget));
    }
    let mut decoder = Decoder::new(Detected {
        encoding,
        bom: true,
    });
    let mut text = String::new();
    loop {
        match source.next_chunk() {
            Ok([]) => break,
            Ok(bytes) => {
                decoder.decode(bytes, false, &mut text);
            }
            Err(SourceError::Quota { .. }) => {
                return Ok(fallback(MarkdownTableFallback::PlanningBudget));
            }
            Err(SourceError::Io) => return Err(ConnError::Broken),
        }
        if text.len() > MAX_DECODED {
            return Ok(fallback(MarkdownTableFallback::PlanningBudget));
        }
    }
    decoder.decode(&[], true, &mut text);
    let mut plan = Plan::new(task);
    plan.invalid_encoding = decoder.saw_invalid();
    plan.scan(&text, task)?;
    if let Some(reason) = plan.limit {
        if plan.saw_table {
            plan.notice.fallback = Some(reason);
        }
        return Ok(Reading::Plain(plan.notice));
    }
    Ok(Reading::Planned(plan))
}

pub(super) struct Plan {
    pub(super) blocks: Vec<BlockSpec>,
    pub(super) references: Vec<WireExternalRef>,
    pub(super) notice: MarkdownTableNotice,
    pub(super) invalid_encoding: bool,
    saw_table: bool,
    limit: Option<MarkdownTableFallback>,
    max_blocks: usize,
    max_output: u64,
    estimated_bytes: u64,
}

impl Plan {
    fn new(task: &Task) -> Self {
        Self {
            blocks: Vec::new(),
            references: Vec::new(),
            notice: MarkdownTableNotice::default(),
            invalid_encoding: false,
            saw_table: false,
            limit: None,
            max_blocks: task.limits.max_blocks.min(MAX_GRAPH_DOCUMENT_BLOCKS as u32) as usize,
            max_output: task.limits.output_stop.saturating_sub(8192),
            estimated_bytes: 0,
        }
    }

    fn push(&mut self, block: BlockSpec) {
        if self.limit.is_some() {
            return;
        }
        if self.blocks.len() >= self.max_blocks {
            self.limit = Some(MarkdownTableFallback::BlockLimit);
            return;
        }
        // 预留块属性、定位和帧包络。正文按实际 JSON 转义开销估算。
        self.estimated_bytes = self
            .estimated_bytes
            .saturating_add(384 + block.text.bytes().map(plain::json_cost).sum::<usize>() as u64);
        if self.estimated_bytes > self.max_output {
            self.limit = Some(MarkdownTableFallback::PlanningBudget);
            return;
        }
        self.blocks.push(block);
    }

    fn add_plain(
        &mut self,
        text: &str,
        range: Range<usize>,
        line: u32,
        task: &Task,
    ) -> Result<(), ConnError> {
        let start = range.start;
        if range.is_empty() || self.limit.is_some() {
            return Ok(());
        }
        let dropped = plain::paragraphs_at(&text[range], start as u64, line, task, &mut |block| {
            self.push(block);
            Ok(true)
        })?;
        if dropped > 0 {
            self.limit
                .get_or_insert(MarkdownTableFallback::PlanningBudget);
        }
        Ok(())
    }

    fn add_cells(
        &mut self,
        line: Line<'_>,
        cells: Vec<Range<usize>>,
        row: u32,
        parent: BlockNo,
        task: &Task,
    ) {
        if self.limit.is_some() {
            return;
        }
        for (column, cell) in cells.into_iter().enumerate() {
            let raw = &line.body[cell.clone()];
            if raw.len() > plain::MAX_BLOCK_BYTES {
                self.limit = Some(MarkdownTableFallback::PlanningBudget);
                return;
            }
            let (value, references) = inline_text(raw);
            if value.trim().is_empty() {
                continue;
            }
            if value.len() > task.limits.max_block_text as usize
                || value.bytes().map(plain::json_cost).sum::<usize>() + 384
                    > (task.limits.max_frame as usize).min(crate::emit::BATCH_TARGET)
            {
                self.limit = Some(MarkdownTableFallback::PlanningBudget);
                return;
            }
            for target in references {
                let Some(kind) = super::html::classify_remote(target, ExternalRefKind::Hyperlink)
                else {
                    continue;
                };
                if self.references.len() >= task.limits.max_external_refs as usize
                    || target.len() > task.limits.max_string as usize
                {
                    self.limit = Some(MarkdownTableFallback::PlanningBudget);
                    return;
                }
                self.estimated_bytes = self.estimated_bytes.saturating_add(
                    128 + target.bytes().map(plain::json_cost).sum::<usize>() as u64,
                );
                self.references.push(WireExternalRef {
                    kind,
                    target: target.to_owned(),
                    block: Some(self.blocks.len() as u32),
                });
            }
            let start = line.body_at + cell.start;
            let end = line.body_at + cell.end;
            self.push(
                BlockSpec::new(
                    BlockKind::TableCell {
                        row,
                        column: column as u32,
                        row_span: 1,
                        col_span: 1,
                    },
                    value,
                    Locator {
                        line_start: Some(line.number),
                        line_end: Some(line.number),
                        source_span: Some(Span {
                            start: start as u32,
                            end: end as u32,
                        }),
                        ..Locator::default()
                    },
                )
                .with_parent(parent),
            );
            if self.limit.is_some() {
                return;
            }
        }
    }

    fn report_line(&mut self, number: u32) {
        self.notice.skipped_line_count += 1;
        if self.notice.skipped_lines.len() < MarkdownTableNotice::MAX_LINES {
            self.notice.skipped_lines.push(number);
        }
    }

    fn scan(&mut self, text: &str, task: &Task) -> Result<(), ConnError> {
        let protected = front_matter(text);
        let mut contexts = Contexts::default();
        let mut lines = physical_lines(text)
            .map(|(at, raw, number)| contexts.line(at, raw, number, at < protected))
            .peekable();
        let mut plain_at = 0;
        let mut plain_line = 1;
        let mut pending = lines.next();
        while let Some(header) = pending.take() {
            let Some(next) = lines.peek().copied() else {
                break;
            };
            let Some(start) = table_start(header, next) else {
                pending = lines.next();
                continue;
            };
            if matches!(start, TableStart::TooWide) {
                self.saw_table = true;
                self.limit = Some(MarkdownTableFallback::ColumnLimit);
            }
            let TableStart::Valid(head) = start else {
                self.report_line(next.number);
                lines.next();
                // 这一片原样交给段落构造器，避免把坏表的某行重新解释为表头。
                while lines.peek().is_some_and(|line| {
                    line.scope == header.scope && split_cells(line.body, 1).is_some()
                }) {
                    lines.next();
                }
                pending = lines.next();
                continue;
            };
            self.saw_table = true;
            self.add_plain(text, plain_at..header.at, plain_line, task)?;
            let parent = BlockNo(self.blocks.len() as u32);
            self.push(BlockSpec::new(
                BlockKind::Table {
                    rows: 1,
                    columns: head.len() as u32,
                },
                "",
                Locator {
                    line_start: Some(header.number),
                    ..Locator::default()
                },
            ));
            let width = head.len();
            self.add_cells(header, head, 0, parent, task);
            lines.next();
            plain_at = next.end;
            plain_line = next.number + 1;
            let rows = self.add_rows(
                text,
                &mut lines,
                width,
                parent,
                &mut plain_at,
                &mut plain_line,
                header.scope,
                task,
            )?;
            if self.limit.is_none()
                && let BlockKind::Table { rows: height, .. } =
                    &mut self.blocks[parent.0 as usize].kind
            {
                *height = rows;
            }
            pending = lines.next();
        }
        self.add_plain(text, plain_at..text.len(), plain_line, task)
    }

    #[allow(clippy::too_many_arguments, reason = "扫描位置与发块预算属于同一张表")]
    fn add_rows<'a>(
        &mut self,
        text: &'a str,
        lines: &mut Peekable<impl Iterator<Item = Line<'a>>>,
        width: usize,
        parent: BlockNo,
        plain_at: &mut usize,
        plain_line: &mut u32,
        scope: Option<Scope>,
        task: &Task,
    ) -> Result<u32, ConnError> {
        let mut rows = 1;
        let mut extras = Vec::new();
        while let Some(line) = lines.peek().copied().filter(|line| line.scope == scope) {
            let Some(cells) = split_cells(line.body, width) else {
                break;
            };
            lines.next();
            *plain_at = line.end;
            *plain_line = line.number + 1;
            match cells {
                Cells::TooWide => {
                    self.report_line(line.number);
                    if self.limit.is_none() {
                        if extras.len() >= self.max_blocks {
                            self.limit = Some(MarkdownTableFallback::BlockLimit);
                        } else {
                            extras.push((line.at..line.end, line.number));
                        }
                    }
                }
                Cells::Within(cells) => {
                    self.add_cells(line, cells, rows, parent, task);
                    // 格按连续的表内行编号，原始行号单独定位。
                    rows += 1;
                }
            }
        }
        // 抽取按连续的子格读同一个父表。原文块留在表后，仍带自己的行和字节区间。
        for (range, line) in extras {
            self.add_plain(text, range, line, task)?;
        }
        Ok(rows)
    }
}

type Scope = u64;

#[derive(Clone, Copy)]
struct Line<'a> {
    at: usize,
    end: usize,
    number: u32,
    body_at: usize,
    body: &'a str,
    scope: Option<Scope>,
}

fn physical_lines(text: &str) -> impl Iterator<Item = (usize, &str, u32)> {
    let mut at = 0;
    let mut number = 0;
    std::iter::from_fn(move || {
        let rest = &text[at..];
        if rest.is_empty() {
            return None;
        }
        let length = rest.find(['\r', '\n']).map_or(rest.len(), |end| {
            end + if rest[end..].starts_with("\r\n") {
                2
            } else {
                1
            }
        });
        let line = (at, &rest[..length], number + 1);
        at += length;
        number += 1;
        Some(line)
    })
}

fn front_matter(text: &str) -> usize {
    let mut lines = physical_lines(text);
    if !lines
        .next()
        .is_some_and(|(_, raw, _)| raw.trim_end() == "---")
    {
        return 0;
    }
    for (at, raw, _) in lines.take_while(|(at, _, _)| (*at as u64) < MAX_FRONT_MATTER) {
        if matches!(raw.trim_end(), "---" | "...") {
            return at + raw.len();
        }
    }
    0
}

#[derive(Clone, Copy)]
enum Container {
    Quote,
    List(usize),
}

impl Container {
    fn strip(self, text: &str) -> Option<&str> {
        match self {
            Self::Quote => quote_prefix(text),
            Self::List(width) => {
                let prefix = text.as_bytes().get(..width)?;
                prefix
                    .iter()
                    .all(|byte| *byte == b' ')
                    .then(|| &text[width..])
            }
        }
    }
}

#[derive(Default)]
struct Contexts {
    containers: Vec<(Container, Scope)>,
    next_scope: Scope,
    fence: Option<(u8, usize)>,
}

impl Contexts {
    fn line<'a>(&mut self, at: usize, raw: &'a str, number: u32, protected: bool) -> Line<'a> {
        let mut line = Line {
            at,
            end: at + raw.len(),
            number,
            body_at: at,
            body: raw.trim_end_matches(['\r', '\n']),
            scope: None,
        };
        if !protected {
            line.scope = self.scope(&mut line);
        }
        line
    }

    fn scope(&mut self, line: &mut Line<'_>) -> Option<Scope> {
        let mut body = line.body;
        let mut matched = 0;
        for (container, _) in &self.containers {
            let Some(rest) = container.strip(body) else {
                break;
            };
            body = rest;
            matched += 1;
        }
        let missing = &self.containers[matched..];
        // 列表里的空行可以省缩进；引用里的空行要有引用前缀。
        let blank_in_list = body.trim().is_empty()
            && missing
                .iter()
                .all(|(container, _)| matches!(container, Container::List(_)));
        if let Some((mark, count)) = self.fence {
            if missing.is_empty() || blank_in_list {
                if let Some(code) = strip_block_indent(body)
                    && let Some((closing, length, rest)) = fence(code)
                    && closing == mark
                    && length >= count
                    && rest.trim().is_empty()
                {
                    self.fence = None;
                }
                return None;
            }
            self.fence = None;
        }
        if blank_in_list {
            return None;
        }
        self.containers.truncate(matched);
        loop {
            let trimmed = strip_block_indent(body)?;
            let (container, rest) = if let Some(rest) = quote_prefix(body) {
                (Container::Quote, rest)
            } else if let Some(width) = list_prefix(trimmed)
                && !trimmed[width..].starts_with('|')
            {
                (
                    Container::List(body.len() - trimmed.len() + width),
                    &trimmed[width..],
                )
            } else {
                if let Some((mark, length, rest)) = fence(trimmed)
                    && (mark != b'`' || !rest.contains('`'))
                {
                    self.fence = Some((mark, length));
                    return None;
                }
                line.body_at = line.at + (line.body.len() - body.len());
                line.body = body;
                return Some(self.containers.last().map_or(0, |(_, scope)| *scope));
            };
            if self.containers.len() == MAX_DEPTH {
                return None;
            }
            self.next_scope += 1;
            self.containers.push((container, self.next_scope));
            body = rest;
        }
    }
}

fn strip_block_indent(body: &str) -> Option<&str> {
    let leading = body
        .bytes()
        .take(4)
        .take_while(|byte| *byte == b' ')
        .count();
    (leading <= 3 && !body[leading..].starts_with('\t')).then(|| &body[leading..])
}

fn quote_prefix(body: &str) -> Option<&str> {
    let indent = body
        .bytes()
        .take(4)
        .take_while(|byte| *byte == b' ')
        .count();
    let rest = body
        .get(indent..)
        .filter(|_| indent <= 3)?
        .strip_prefix('>')?;
    Some(rest.strip_prefix([' ', '\t']).unwrap_or(rest))
}

fn list_prefix(body: &str) -> Option<usize> {
    let bytes = body.as_bytes();
    let number = bytes
        .iter()
        .take(10)
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let marker = match bytes.first() {
        Some(b'-' | b'+' | b'*') => 1,
        Some(_) if (1..=9).contains(&number) && matches!(bytes.get(number), Some(b'.' | b')')) => {
            number + 1
        }
        _ => return None,
    };
    let spaces = bytes[marker..]
        .iter()
        .take(5)
        .take_while(|byte| **byte == b' ')
        .count();
    (1..=4).contains(&spaces).then_some(marker + spaces)
}

fn fence(text: &str) -> Option<(u8, usize, &str)> {
    let mark @ (b'`' | b'~') = *text.as_bytes().first()? else {
        return None;
    };
    let count = text.bytes().take_while(|byte| *byte == mark).count();
    (count >= 3).then_some((mark, count, &text[count..]))
}

enum TableStart {
    Valid(Vec<Range<usize>>),
    Invalid,
    TooWide,
}

fn table_start(header: Line<'_>, divider: Line<'_>) -> Option<TableStart> {
    if header.scope.is_none()
        || header.scope != divider.scope
        || is_heading(header.body.trim_start())
    {
        return None;
    }
    let mut count = 0;
    let mut ascii = true;
    for range in cell_ranges(divider.body) {
        let cell = &divider.body[range];
        let marks = cell.strip_prefix(':').unwrap_or(cell);
        let marks = marks.strip_suffix(':').unwrap_or(marks);
        if marks.is_empty()
            || !marks
                .chars()
                .all(|mark| matches!(mark, '-' | '－' | '—' | '–' | '−'))
        {
            return None;
        }
        ascii &= marks.bytes().all(|mark| mark == b'-');
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let cells = split_cells(header.body, MAX_GRAPH_DOCUMENT_BLOCKS as usize)?;
    match cells {
        Cells::TooWide => Some(TableStart::TooWide),
        Cells::Within(cells) if cells.iter().all(Range::is_empty) => None,
        Cells::Within(_) if count > MAX_GRAPH_DOCUMENT_BLOCKS as usize => Some(TableStart::TooWide),
        Cells::Within(cells) if ascii && count == cells.len() => Some(TableStart::Valid(cells)),
        Cells::Within(_) => Some(TableStart::Invalid),
    }
}

fn is_heading(body: &str) -> bool {
    let marks = body
        .bytes()
        .take(7)
        .take_while(|byte| *byte == b'#')
        .count();
    (1..=6).contains(&marks)
        && body
            .as_bytes()
            .get(marks)
            .is_none_or(u8::is_ascii_whitespace)
}

enum Cells {
    Within(Vec<Range<usize>>),
    TooWide,
}

fn split_cells(value: &str, width: usize) -> Option<Cells> {
    let mut cells = cell_ranges(value);
    let kept: Vec<_> = cells.by_ref().take(width).collect();
    if cells.next().is_some() {
        Some(Cells::TooWide)
    } else {
        (!kept.is_empty()).then_some(Cells::Within(kept))
    }
}

/// 只切未转义的管线；无管线的行没有格。分隔行可用这一路逐格验形，无须攒进内存。
fn cell_ranges(value: &str) -> impl Iterator<Item = Range<usize>> {
    let left = value.len() - value.trim_start().len();
    let right = value.trim_end().len().max(left);
    let mut bytes = (left..right).zip(value.as_bytes()[left..right].iter().copied());
    let mut start = left;
    let mut escaped = false;
    let mut saw_pipe = false;
    std::iter::from_fn(move || {
        for (at, byte) in bytes.by_ref() {
            let pipe = byte == b'|' && !escaped;
            escaped = byte == b'\\' && !escaped;
            if pipe {
                saw_pipe = true;
                let begin = std::mem::replace(&mut start, at + 1);
                if at != left {
                    return Some(trim_range(value, begin..at));
                }
            }
        }
        if saw_pipe && start < right {
            let begin = std::mem::replace(&mut start, right);
            Some(trim_range(value, begin..right))
        } else {
            None
        }
    })
}

fn trim_range(text: &str, range: Range<usize>) -> Range<usize> {
    let raw = &text[range.clone()];
    let start = range.end - raw.trim_start().len();
    start..(range.start + raw.trim_end().len()).max(start)
}

fn inline_text(raw: &str) -> (String, Vec<&str>) {
    if let Some(code) = whole_marker(raw, b'`', usize::MAX) {
        let code = if code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty() {
            &code[1..code.len() - 1]
        } else {
            code
        };
        return (visible(code, true), Vec::new());
    }
    let text = whole_marker(raw, b'*', 3)
        .or_else(|| whole_marker(raw, b'_', 3))
        .unwrap_or(raw);
    if !text.contains(['[', '`']) {
        return (visible(text, false), Vec::new());
    }
    let code = inline_code_ends(text);
    let mut result = String::with_capacity(text.len());
    let mut refs = Vec::new();
    let mut cursor = 0;
    let mut pending = 0;
    let bytes = text.as_bytes();
    while cursor < bytes.len() {
        if bytes[cursor] == b'\\' && bytes.get(cursor + 1).is_some_and(u8::is_ascii_punctuation) {
            cursor += 2;
        } else if let Some(&end) = code.get(&cursor) {
            result.push_str(&visible(&text[pending..cursor], false));
            result.push_str(&visible(&text[cursor..end], true));
            cursor = end;
            pending = cursor;
        } else if bytes[cursor] == b'['
            && (cursor == 0 || bytes[cursor - 1] != b'!')
            && let Some((length, label, target)) = link_at(&text[cursor..])
        {
            result.push_str(&visible(&text[pending..cursor], false));
            if has_credential_syntax(target) {
                result.push_str(&text[cursor..cursor + length]);
            } else {
                result.push_str(&visible(label, false));
            }
            refs.push(target);
            cursor += length;
            pending = cursor;
        } else {
            cursor += 1;
        }
    }
    result.push_str(&visible(&text[pending..], false));
    (result, refs)
}

/// 保留原值给已有规则判断。这里只认链接目标的结构。
fn has_credential_syntax(target: &str) -> bool {
    let authority = target
        .strip_prefix("//")
        .or_else(|| target.split_once("://").map(|(_, address)| address));
    let userinfo = authority.and_then(|address| address.split('/').next()?.rsplit_once('@'));
    if userinfo.is_some_and(|(user, _)| {
        user.split_once(':').is_some_and(|(name, password)| {
            !name.is_empty() && !name.contains(['?', '#']) && !password.is_empty()
        })
    }) {
        return true;
    }
    target.split_once('?').is_some_and(|(_, query)| {
        query
            .split('#')
            .next()
            .unwrap_or_default()
            .split(['&', ';'])
            .any(|parameter| {
                parameter.split_once('=').is_some_and(|(key, value)| {
                    !value.is_empty()
                        && [
                            "password",
                            "passwd",
                            "pwd",
                            "token",
                            "access_token",
                            "api_key",
                            "apikey",
                            "api_secret",
                            "client_secret",
                            "secret",
                        ]
                        .iter()
                        .any(|name| key.eq_ignore_ascii_case(name))
                })
            })
    })
}

/// 从右向左为每一段反引号找相同长度的下一段，避免在不闭合的标记上反复扫尾部。
fn inline_code_ends(text: &str) -> HashMap<usize, usize> {
    let mut ends = HashMap::new();
    let mut by_width = HashMap::new();
    let mut end = text.len();
    let bytes = text.as_bytes();
    while let Some(last) = bytes[..end].iter().rposition(|byte| *byte == b'`') {
        let width = bytes[..=last]
            .iter()
            .rev()
            .take_while(|byte| **byte == b'`')
            .count();
        let start = last + 1 - width;
        if let Some(next) = by_width.insert(width, last + 1) {
            ends.insert(start, next);
        }
        end = start;
    }
    ends
}

fn whole_marker(text: &str, mark: u8, max: usize) -> Option<&str> {
    let bytes = text.as_bytes();
    let count = bytes.iter().take_while(|byte| **byte == mark).count();
    if count == 0
        || count > max
        || count.saturating_mul(2) >= bytes.len()
        || bytes.iter().rev().take_while(|byte| **byte == mark).count() != count
    {
        return None;
    }
    let inner = &text[count..text.len() - count];
    if mark != b'`'
        && (inner.starts_with(char::is_whitespace) || inner.ends_with(char::is_whitespace))
    {
        return None;
    }
    let mut run = 0;
    let mut escaped = false;
    for byte in inner.bytes() {
        if byte == mark && !escaped {
            run += 1;
        } else {
            if run == count {
                return None;
            }
            run = 0;
        }
        escaped = mark != b'`' && byte == b'\\' && !escaped;
    }
    (!escaped && run != count).then_some(inner)
}

fn link_at(text: &str) -> Option<(usize, &str, &str)> {
    let contents = text.strip_prefix('[')?;
    let close = contents.find(['[', ']', '`', '\r', '\n'])?;
    let label = &contents[..close];
    let rest = contents[close..].strip_prefix("](")?;
    let end = rest.find(|ch: char| matches!(ch, ')' | '(' | '[') || ch.is_whitespace())?;
    let raw = &rest[..end];
    if label.is_empty() || raw.is_empty() || !rest[end..].starts_with(')') {
        return None;
    }
    let target = raw
        .strip_prefix('<')
        .and_then(|raw| raw.strip_suffix('>'))
        .unwrap_or(raw);
    Some((text.len() - rest.len() + end + 1, label, target))
}

fn visible(mut text: &str, code: bool) -> String {
    let mut result = String::with_capacity(text.len());
    while let Some(ch) = text.chars().next() {
        text = &text[ch.len_utf8()..];
        if ch == '\\'
            && let Some(next) = text.chars().next()
            && (next == '|' || !code && next.is_ascii_punctuation())
        {
            result.push(next);
            text = &text[next.len_utf8()..];
        } else if !code
            && ch == '&'
            && let Some((length, decoded)) = entity(text)
        {
            result.extend(decoded.into_iter().flatten());
            text = &text[length..];
        } else if !code
            && ch == '<'
            && let Some(end) = break_tag(text)
        {
            result.push('\n');
            text = &text[end..];
        } else {
            result.push(ch);
        }
    }
    result
}

fn entity(text: &str) -> Option<(usize, [Option<char>; 2])> {
    let end = text.as_bytes().iter().take(34).position(|b| *b == b';')?;
    let name = &text[..end];
    let decoded = if let Some(number) = name.strip_prefix('#') {
        let (base, digits) = number
            .strip_prefix(['x', 'X'])
            .map_or((10, number), |digits| (16, digits));
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(digits, base).ok()?;
        [
            Some(
                char::from_u32(value)
                    .filter(|ch| *ch != '\0')
                    .unwrap_or('\u{fffd}'),
            ),
            None,
        ]
    } else {
        let (first, second) = *html5ever::data::NAMED_ENTITIES.get(&text[..=end])?;
        let scalar = |cp| char::from_u32(cp).filter(|ch| *ch != '\0');
        [scalar(first), scalar(second)]
    };
    Some((end + 1, decoded))
}

fn break_tag(text: &str) -> Option<usize> {
    let end = text
        .as_bytes()
        .iter()
        .take(12)
        .position(|byte| *byte == b'>')?;
    let tag = text[..end].trim_end();
    let tag = tag.strip_suffix('/').unwrap_or(tag).trim_end();
    tag.eq_ignore_ascii_case("br").then_some(end + 1)
}
