//! 显式分隔行的 Markdown 表。先在内存预算内规划整份输出，再决定是否发结构块。
//! 回退使用原分段器，避免把原本能发布的资料变成超过图谱限额的资料。

use std::{collections::HashMap, iter::Peekable, ops::Range};

use clairmap_contracts::{
    common::Span,
    ir::{BlockKind, Locator, MAX_GRAPH_DOCUMENT_BLOCKS, TextEncoding},
    markdown_tables::{
        Cells, Line, Scope, TableContext, TableStart, cell_ranges, may_contain_link,
        physical_lines, reference_definition, split_cells, split_sql_password,
        sql_password_columns, table_lines, table_start,
    },
    parse_cmd::{MarkdownTableFallback, MarkdownTableNotice},
    worker::Task,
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
    pub(super) notice: MarkdownTableNotice,
    pub(super) invalid_encoding: bool,
    saw_table: bool,
    has_reference_definition: bool,
    limit: Option<MarkdownTableFallback>,
    max_blocks: usize,
    max_output: u64,
    estimated_bytes: u64,
}

impl Plan {
    fn new(task: &Task) -> Self {
        Self {
            blocks: Vec::new(),
            notice: MarkdownTableNotice::default(),
            invalid_encoding: false,
            saw_table: false,
            has_reference_definition: false,
            limit: None,
            max_blocks: task.limits.max_blocks.min(MAX_GRAPH_DOCUMENT_BLOCKS as u32) as usize,
            max_output: task.limits.output_stop.saturating_sub(8192),
            estimated_bytes: 0,
        }
    }

    fn push(&mut self, block: BlockSpec) {
        if self.reserve_block(&block.text) {
            self.blocks.push(block);
        }
    }

    fn reserve_block(&mut self, text: &str) -> bool {
        if self.limit.is_some() {
            return false;
        }
        if self.blocks.len() >= self.max_blocks {
            self.limit = Some(MarkdownTableFallback::BlockLimit);
            return false;
        }
        // 预留块属性、定位和帧包络。正文按实际 JSON 转义开销估算。
        self.estimated_bytes = self
            .estimated_bytes
            .saturating_add(384 + text.bytes().map(plain::json_cost).sum::<usize>() as u64);
        if self.estimated_bytes > self.max_output {
            self.limit = Some(MarkdownTableFallback::PlanningBudget);
            return false;
        }
        true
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
            let value = inline_text(raw);
            let start = line.body_at + cell.start;
            let end = line.body_at + cell.end;
            if value.trim().is_empty() {
                continue;
            }
            if !fits_block(&value, task) {
                self.limit = Some(MarkdownTableFallback::PlanningBudget);
                return;
            }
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

    fn check_table_links(&mut self, row: &str) {
        if self.limit != Some(MarkdownTableFallback::TableHasLinks)
            && may_contain_link(row, self.has_reference_definition)
        {
            self.limit = Some(MarkdownTableFallback::TableHasLinks);
        }
    }

    fn check_text_context(&mut self, row: &str, context: &mut TableContext) {
        if self.limit.is_none() && context.needs_text(row) {
            self.limit = Some(MarkdownTableFallback::TableNeedsTextContext);
        }
    }

    fn report_line(&mut self, number: u32) {
        self.notice.skipped_line_count += 1;
        if self.notice.skipped_lines.len() < MarkdownTableNotice::MAX_LINES {
            self.notice.skipped_lines.push(number);
        }
    }

    fn scan(&mut self, text: &str, task: &Task) -> Result<(), ConnError> {
        self.has_reference_definition =
            physical_lines(text).any(|(_, line, _)| reference_definition(line));
        let mut lines = table_lines(text).peekable();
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
            if let TableStart::TooWide(width) = start {
                self.saw_table = true;
                self.limit.get_or_insert(MarkdownTableFallback::ColumnLimit);
                self.check_table_links(header.body);
                lines.next();
                while let Some(line) = lines.peek().filter(|line| line.scope == header.scope) {
                    let actual = cell_ranges(line.body).take(width + 1).count();
                    if actual == 0 {
                        break;
                    }
                    self.check_table_links(line.body);
                    if actual > width {
                        self.report_line(line.number);
                    }
                    lines.next();
                }
                pending = lines.next();
                continue;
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
            self.check_table_links(header.body);
            let mut context = TableContext::default();
            self.check_text_context(header.body, &mut context);
            let sql_columns = sql_password_columns(header.body, &head);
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
                sql_columns,
                &mut context,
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
        sql_columns: bool,
        context: &mut TableContext,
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
            self.check_table_links(line.body);
            self.check_text_context(line.body, context);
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
                    if self.limit.is_none() && cells.len() >= 2 {
                        let left = &line.body[cells[0].clone()];
                        let right = &line.body[cells[1].clone()];
                        if sql_columns && split_sql_password(left, right) {
                            self.limit = Some(MarkdownTableFallback::TableNeedsTextContext);
                        }
                    }
                    self.add_cells(line, cells, rows, parent, task);
                    // 格按连续的表内行编号，原始行号单独定位。
                    rows += 1;
                }
            }
        }
        // 抽取按连续的子格读同一个父表，多列行另以原位置发出。
        for (range, line) in extras {
            self.add_plain(text, range, line, task)?;
        }
        Ok(rows)
    }
}

fn fits_block(text: &str, task: &Task) -> bool {
    text.len() <= task.limits.max_block_text as usize
        && text.bytes().map(plain::json_cost).sum::<usize>() + 384
            <= (task.limits.max_frame as usize).min(crate::emit::BATCH_TARGET)
}

fn inline_text(raw: &str) -> String {
    if let Some(code) = whole_marker(raw, b'`', usize::MAX) {
        let code = if code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty() {
            &code[1..code.len() - 1]
        } else {
            code
        };
        return visible(code, true);
    }
    let text = whole_marker(raw, b'*', 3)
        .or_else(|| whole_marker(raw, b'_', 3))
        .unwrap_or(raw);
    if !text.contains('`') {
        return visible(text, false);
    }
    let code = inline_code_ends(text);
    let mut result = String::with_capacity(text.len());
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
        } else {
            cursor += 1;
        }
    }
    result.push_str(&visible(&text[pending..], false));
    result
}

/// 从右向左为每一段反引号找相同长度的下一段，避免在不闭合的标记上反复扫尾部。
fn inline_code_ends(text: &str) -> HashMap<usize, usize> {
    let mut ends = HashMap::new();
    let mut by_width = HashMap::new();
    let mut urls: Vec<_> = url_tokens(text).collect();
    let mut end = text.len();
    let bytes = text.as_bytes();
    loop {
        let lower = urls.last().map_or(0, |range| range.end);
        let Some(last) = bytes[lower..end].iter().rposition(|byte| *byte == b'`') else {
            let Some(url) = urls.pop() else { break };
            end = url.start;
            continue;
        };
        let last = lower + last;
        let width = bytes[lower..=last]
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

fn url_tokens(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let text = if text.contains("://") { text } else { "" };
    let mut at = 0;
    text.split_inclusive(char::is_whitespace)
        .filter_map(move |word| {
            let start = at;
            at += word.len();
            word.contains("://")
                .then(|| start..start + word.trim_end().len())
        })
}

fn visible(text: &str, code: bool) -> String {
    let mut result = String::with_capacity(text.len());
    let mut pending = 0;
    for url in url_tokens(text) {
        decode_visible(&text[pending..url.start], code, &mut result);
        pending = url.end;
        result.push_str(&text[url]);
    }
    decode_visible(&text[pending..], code, &mut result);
    result
}

fn decode_visible(mut text: &str, code: bool, result: &mut String) {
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
