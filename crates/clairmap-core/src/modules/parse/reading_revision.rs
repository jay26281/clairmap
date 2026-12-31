//! 读法号只记在发布结果里，不进入块编号。命中判据只看已经校验的旧 IR。
use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::common::Span;
use clairmap_contracts::markdown_tables::{
    Cells, TableContext, TableStart, cell_ranges, may_contain_link, physical_lines,
    reference_definition, split_cells, split_sql_password, sql_password_columns, table_lines,
    table_start,
};

use clairmap_contracts::ir::QualityFlag;
use clairmap_contracts::reparse_changed::ReparseReason;

use crate::infra::db::{Query, SqlError, Tx};

use super::store::reading as store;

#[cfg(test)]
mod tests;

struct Change {
    parser: &'static str,
    revision: i64,
    reason: ReparseReason,
    active: bool,
}

// 实际读法合并时，随对应解析器改动逐行启用。
const CHANGES: &[Change] = &[
    Change {
        parser: "clairmap.text",
        revision: 1,
        reason: ReparseReason::MarkdownTables,
        active: true,
    },
    Change {
        parser: "clairmap.doc",
        revision: 1,
        reason: ReparseReason::LegacyWordTables,
        active: false,
    },
    Change {
        parser: "clairmap.pdf",
        revision: 1,
        reason: ReparseReason::LockedPdfState,
        active: true,
    },
    Change {
        parser: "clairmap.connection",
        revision: 1,
        reason: ReparseReason::RdpCredentialState,
        active: true,
    },
];

#[cfg(test)]
thread_local! {
    static OLD_WRITER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn pending_enabled() -> bool {
    PENDING.get()
}

#[cfg(test)]
pub(crate) fn with_pending<T>(f: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            PENDING.set(self.0);
        }
    }
    let _reset = Reset(PENDING.replace(true));
    f()
}

/// 合包打开登记后，逻辑夹具仍可模拟旧写入端。
#[cfg(test)]
pub(crate) fn with_old_writer<T>(f: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            OLD_WRITER.set(self.0);
        }
    }
    let _reset = Reset(OLD_WRITER.replace(true));
    f()
}

fn changes() -> impl Iterator<Item = &'static Change> {
    #[cfg(test)]
    let pending = PENDING.get();
    #[cfg(not(test))]
    let pending = false;
    CHANGES.iter().filter(move |entry| entry.active || pending)
}

fn current(parser: &str) -> Option<i64> {
    changes()
        .filter(|entry| entry.parser == parser)
        .map(|entry| entry.revision)
        .max()
}

pub(super) fn record(
    tx: &mut Tx<'_>,
    document: &str,
    generation: u32,
    parser: &str,
) -> Result<(), SqlError> {
    #[cfg(test)]
    if OLD_WRITER.get() {
        return Ok(());
    }
    if let Some(revision) = current(parser) {
        store::set_revision(tx, document, generation, revision)?;
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Candidate {
    pub(crate) generation: u32,
    pub(crate) reasons: Vec<ReparseReason>,
    pub(crate) ocr: bool,
}

fn detected(reason: ReparseReason) -> Option<&'static str> {
    match reason {
        ReparseReason::MarkdownTables => Some("md"),
        ReparseReason::LegacyWordTables => None,
        ReparseReason::LockedPdfState => Some("pdf"),
        ReparseReason::RdpCredentialState => Some("connection"),
    }
}

/// 只看结果头。精确判据在有时限的扫描或名单查询里执行。
pub(crate) fn may_have_older(view: &Query<'_>) -> Result<bool, SqlError> {
    for change in changes() {
        if store::has_older(
            view,
            change.parser,
            change.revision,
            detected(change.reason),
        )? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn expired_unless(
    view: &Query<'_>,
    stop: &dyn Fn() -> bool,
) -> Result<Option<BTreeMap<String, Candidate>>, SqlError> {
    let mut found = BTreeMap::<String, Candidate>::new();
    for c in changes() {
        let rows = store::older(view, c.parser, c.revision, detected(c.reason))?;
        let pairs: Vec<_> = rows
            .iter()
            .map(|row| (row.id.clone(), row.generation))
            .collect();
        let hits = match c.reason {
            ReparseReason::MarkdownTables => {
                let mut hits = markdown_changes(view, &pairs, stop)?;
                hits.extend(
                    rows.iter()
                        .filter(|row| row.quality.contains(&QualityFlag::Truncated))
                        .map(|row| (row.id.clone(), row.generation)),
                );
                hits
            }
            ReparseReason::LegacyWordTables => pairs.into_iter().collect(),
            ReparseReason::LockedPdfState => {
                store::password_metadata(view, &pairs, "pdf.encryption.user_password", None)?
            }
            ReparseReason::RdpCredentialState => store::password_metadata(
                view,
                &pairs,
                "rdp.password",
                Some("含加密存储的凭据（未解密）"),
            )?,
        };
        if stop() {
            return Ok(None);
        }
        for row in rows {
            if !hits.contains(&(row.id.clone(), row.generation)) {
                continue;
            }
            let candidate = found.entry(row.id).or_insert_with(|| Candidate {
                generation: row.generation,
                ..Candidate::default()
            });
            if candidate.generation == row.generation {
                if !candidate.reasons.contains(&c.reason) {
                    candidate.reasons.push(c.reason);
                }
                candidate.ocr = row.quality.contains(&QualityFlag::OcrApplied);
            }
        }
    }
    let unchecked: Vec<_> = found
        .iter()
        .filter(|(_, c)| !c.ocr)
        .map(|(id, c)| (id.clone(), c.generation))
        .collect();
    for (id, _) in store::with_ocr(view, &unchecked)? {
        if let Some(candidate) = found.get_mut(&id) {
            candidate.ocr = true;
        }
    }
    Ok(Some(found))
}

fn markdown_changes(
    view: &Query<'_>,
    pairs: &[store::Generation],
    stop: &dyn Fn() -> bool,
) -> Result<BTreeSet<store::Generation>, SqlError> {
    let mut hits = BTreeSet::new();
    let mut current: Option<(store::Generation, MarkdownLines)> = None;
    let mut finish = |current: Option<(store::Generation, MarkdownLines)>| {
        if let Some((key, lines)) = current
            && !stop()
            && lines.changed(stop)
        {
            hits.insert(key);
        }
    };
    // 旧段落按资料、块序来，核完一份便释放它的正文。
    store::visit_lines(view, pairs, |pair, text, start, end, span| {
        if current.as_ref().is_none_or(|(key, _)| key != &pair) {
            finish(current.take());
            current = Some((pair, MarkdownLines::default()));
        }
        if stop() {
            return false;
        }
        if let Some((_, lines)) = &mut current {
            lines.block(&text, start, end, span);
        }
        !stop()
    })?;
    finish(current);
    Ok(hits)
}

// 只在旧结果的段落和定位能拼回连贯正文时，用与 worker 相同的表边界及回退条件排除。
fn markdown_changes_in(text: &str, stop: &dyn Fn() -> bool) -> bool {
    let has_references =
        physical_lines(text).any(|(_, line, _)| stop() || reference_definition(line));
    let mut lines = table_lines(text).peekable();
    let mut found = false;
    while let Some(header) = lines.next() {
        if stop() {
            return false;
        }
        let Some(start) = lines
            .peek()
            .and_then(|divider| table_start(header, *divider))
        else {
            continue;
        };
        lines.next();
        let head = match start {
            TableStart::TooWide(_) => return false,
            TableStart::Invalid => {
                while !stop()
                    && lines.peek().is_some_and(|line| {
                        line.scope == header.scope && cell_ranges(line.body).next().is_some()
                    })
                {
                    lines.next();
                }
                continue;
            }
            TableStart::Valid(head) => head,
        };
        found = true;
        let mut context = TableContext::default();
        if may_contain_link(header.body, has_references) || context.needs_text(header.body) {
            return false;
        }
        let sql = sql_password_columns(header.body, &head);
        while let Some(line) = lines.peek().filter(|line| line.scope == header.scope) {
            if stop() {
                return false;
            }
            let body = line.body;
            let Some(cells) = split_cells(body, head.len()) else {
                break;
            };
            lines.next();
            if may_contain_link(body, has_references)
                || context.needs_text(body)
                || sql
                    && matches!(&cells, Cells::Within(cells) if cells.len() >= 2
                    && split_sql_password(&body[cells[0].clone()], &body[cells[1].clone()]))
            {
                return false;
            }
        }
    }
    found
}

fn markdown_separator(mut line: &str) -> bool {
    line = line.trim();
    while let Some(rest) = line.strip_prefix('>') {
        line = rest.trim_start();
    }
    if !line.contains('|') {
        return false;
    }
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').unwrap_or(line);
    line.split('|').all(|cell| {
        let cell = cell.trim();
        let cell = cell.strip_prefix(':').unwrap_or(cell);
        let cell = cell.strip_suffix(':').unwrap_or(cell);
        !cell.is_empty() && cell.bytes().all(|byte| byte == b'-')
    })
}

struct MarkdownLines {
    text: Option<String>,
    tail: String,
    line: i64,
    span: Option<Span>,
    found: bool,
}

impl Default for MarkdownLines {
    fn default() -> Self {
        Self {
            text: Some(String::new()),
            tail: String::new(),
            line: 0,
            span: None,
            found: false,
        }
    }
}

impl MarkdownLines {
    fn matches(&self) -> bool {
        self.found || markdown_separator(&self.tail)
    }

    fn changed(&self, stop: &dyn Fn() -> bool) -> bool {
        self.text
            .as_ref()
            .map_or_else(|| self.matches(), |text| markdown_changes_in(text, stop))
    }

    /// 旧段落只省略空白行。行号或字节位置不能说明间隔只是空白时，沿用保守的分隔行判据。
    fn append(&mut self, text: &str, start: i64, span: Option<Span>) -> Option<()> {
        const MAX_OLD_TEXT: u32 = 32 * 1024 * 1024;
        let source = self.text.as_mut()?;
        let span = span.filter(|span| span.end <= MAX_OLD_TEXT)?;
        if usize::try_from(span.end.checked_sub(span.start)?).ok()? != text.len() {
            return None;
        }
        let gap = usize::try_from(
            span.start
                .checked_sub(self.span.map_or(0, |span| span.end))?,
        )
        .ok()?;
        let ends_line = source.ends_with(['\n', '\r']);
        if gap > 0 {
            if !source.is_empty() && !ends_line {
                return None;
            }
            let blank = usize::try_from(start.checked_sub(self.line)?.checked_sub(1)?).ok()?;
            if blank == 0 || blank > gap {
                return None;
            }
            // 用 CR 补空行，避免紧接旧块末尾的 CR 时合成一个 CRLF。
            source.extend(std::iter::repeat_n(' ', gap - blank));
            source.extend(std::iter::repeat_n('\r', blank));
        } else {
            let same_line = source.ends_with('\r') && text.starts_with('\n');
            let expected = if self.span.is_none() {
                1
            } else {
                self.line + i64::from(ends_line && !same_line)
            };
            if start != expected {
                return None;
            }
        }
        source.push_str(text);
        Some(())
    }

    fn block(&mut self, text: &str, start: i64, end: i64, span: Option<Span>) {
        if self.append(text, start, span).is_none() {
            self.text = None;
        }
        if self.found {
            self.line = end;
            self.span = span;
            return;
        }
        let joins =
            start == self.line && self.span.zip(span).is_some_and(|(a, b)| a.end == b.start);
        if !joins {
            self.found |= markdown_separator(&self.tail);
            self.tail.clear();
        }
        let mut lines = text.split('\n').peekable();
        while let Some(line) = lines.next() {
            self.tail.push_str(line);
            if lines.peek().is_some() {
                self.found |= markdown_separator(&self.tail);
                self.tail.clear();
            }
        }
        self.line = end;
        self.span = span;
    }
}
