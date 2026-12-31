//! 读法号只记在发布结果里，不进入块编号。命中判据只看已经校验的旧 IR。
use std::collections::BTreeMap;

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
        active: false,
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
        reason: ReparseReason::PdfPasswordState,
        active: false,
    },
    Change {
        parser: "clairmap.connection",
        revision: 1,
        reason: ReparseReason::RdpPasswordState,
        active: false,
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
        ReparseReason::PdfPasswordState => Some("pdf"),
        ReparseReason::RdpPasswordState => Some("connection"),
    }
}

pub(crate) fn has_work_to_check(view: &Query<'_>) -> Result<bool, SqlError> {
    for c in changes() {
        if !store::has_older(view, c.parser, c.revision, detected(c.reason))? {
            continue;
        }
        if c.reason != ReparseReason::MarkdownTables || has_old_markdown_table(view, c)? {
            return Ok(true);
        }
    }
    Ok(!model_followups(view)?.is_empty())
}

fn has_old_markdown_table(view: &Query<'_>, change: &Change) -> Result<bool, SqlError> {
    let pairs: Vec<_> = store::older(view, change.parser, change.revision, Some("md"))?
        .into_iter()
        .map(|row| (row.id, row.generation))
        .collect();
    let mut current = None;
    let mut lines = MarkdownLines::default();
    store::visit_lines(view, &pairs, |pair, text, start, end, span| {
        if current.as_ref() != Some(&pair) {
            if lines.matches() {
                return false;
            }
            current = Some(pair);
            lines = MarkdownLines::default();
        }
        lines.block(&text, start, end, span);
        !lines.found
    })?;
    Ok(lines.matches())
}

pub(crate) fn model_followups(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    if !crate::infra::jobs::has_changed_publication(view)?
        || !crate::modules::extract::body_model_committed(view)?
    {
        return Ok(Vec::new());
    }
    let tasks = crate::infra::jobs::changed_parse_publications(view)?;
    crate::modules::extract::changed_reading_model_followups(
        view,
        store::current_publications(view, &tasks)?,
    )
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
                let mut lines = BTreeMap::<_, MarkdownLines>::new();
                store::visit_lines(view, &pairs, |pair, text, start, end, span| {
                    let state = lines.entry(pair).or_default();
                    if !state.found {
                        state.block(&text, start, end, span);
                    }
                    !stop()
                })?;
                lines
                    .into_iter()
                    .filter_map(|(key, line)| line.matches().then_some(key))
                    .collect()
            }
            ReparseReason::LegacyWordTables => pairs.into_iter().collect(),
            ReparseReason::PdfPasswordState => {
                store::password_metadata(view, &pairs, "pdf.encryption.user_password", None)?
            }
            ReparseReason::RdpPasswordState => store::password_metadata(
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

#[derive(Default)]
struct MarkdownLines {
    tail: String,
    line: i64,
    span: Option<clairmap_contracts::common::Span>,
    found: bool,
}

impl MarkdownLines {
    fn matches(&self) -> bool {
        self.found || markdown_separator(&self.tail)
    }

    fn block(
        &mut self,
        text: &str,
        start: i64,
        end: i64,
        span: Option<clairmap_contracts::common::Span>,
    ) {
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

pub(super) fn ocr_blocks(view: &Query<'_>, id: &str, generation: u32) -> Result<i64, SqlError> {
    store::ocr_blocks(view, id, generation)
}

pub(super) fn source(view: &Query<'_>, id: &str) -> Result<Option<(u32, i64)>, SqlError> {
    store::source(view, id)
}

/// 领取和提交批量任务前，重新核对人工决定的历史出处。
pub(crate) fn claim_allowed(
    view: &Query<'_>,
    claimed: &crate::infra::jobs::Claimed,
    ready: impl FnOnce(bool, bool, bool) -> bool,
) -> Result<bool, SqlError> {
    use crate::modules::{extract, ingest, resolve};
    let id = &claimed.subject_id;
    if !crate::infra::jobs::is_changed_parse(view, &claimed.task_id)? {
        return Ok(true);
    }
    let Some((generation, ocr)) = source(view, id)? else {
        return Ok(false);
    };
    let evidence = extract::changed_reading_model_sources(view, &[(id.clone(), generation)])?
        .remove(id)
        .unwrap_or_default();
    let note = evidence.body_only
        && ingest::document_origin(view, id)? == Some(ingest::DocumentOrigin::Note);
    Ok(ingest::search_document(view, id)?
        && ready(ocr != 0, evidence.body_only, note)
        && !evidence.header
        && (!evidence.body_only || evidence.body_committed)
        && !resolve::ReparsePeople::read(view, &[id.clone()].into())?.affected(id))
}
