//! 读法号只记在发布结果里，不进入块编号。命中判据只看已经校验的旧 IR。
use std::collections::BTreeMap;

use clairmap_contracts::ir::{BlockKind, QualityFlag};
use clairmap_contracts::reparse_changed::ReparseReason;
use serde::{Deserialize, Serialize};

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
    if let Some(revision) = current(parser) {
        store::set_revision(tx, document, generation, revision)?;
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Candidate {
    pub(crate) generation: u32,
    pub(crate) target: i64,
    pub(crate) reasons: Vec<ReparseReason>,
    pub(crate) ocr: bool,
    pub(crate) waiting_password: bool,
}

pub(crate) fn expired(
    view: &Query<'_>,
    document: Option<&str>,
) -> Result<BTreeMap<String, Candidate>, SqlError> {
    expired_unless(view, document, &|| false)?.ok_or_else(|| SqlError::row_shape(0))
}

pub(crate) fn has_work_to_check(view: &Query<'_>) -> Result<bool, SqlError> {
    for change in changes() {
        if store::has_older(view, change.parser, change.revision)? {
            return Ok(true);
        }
    }
    Ok(store::has_losses(view)? || !store::model_followups(view)?.is_empty())
}

pub(crate) fn model_followups(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    let mut pending = Vec::new();
    for (id, generation) in store::model_followups(view)? {
        if crate::modules::ingest::search_document(view, &id)?
            && !crate::modules::extract::changed_reading_model_current(view, &id, generation)?
        {
            pending.push(id);
        }
    }
    Ok(pending)
}

pub(crate) fn expired_unless(
    view: &Query<'_>,
    document: Option<&str>,
    stop: &dyn Fn() -> bool,
) -> Result<Option<BTreeMap<String, Candidate>>, SqlError> {
    let mut found = BTreeMap::<String, Candidate>::new();
    for change in changes() {
        for row in store::older(view, change.parser, change.revision, document)? {
            let store::OlderReading {
                id,
                generation,
                detected,
                quality,
                omitted,
            } = row;
            if stop() {
                return Ok(None);
            }
            if !matches_format(change.reason, detected.as_deref()) {
                continue;
            }
            let blocked = quality.contains(&QualityFlag::PasswordRequired);
            if blocked && change.reason != ReparseReason::PdfPasswordState {
                continue;
            }
            if !blocked && !affects(view, &id, generation, change.reason, &quality, omitted)? {
                continue;
            }
            let candidate = found.entry(id.clone()).or_insert_with(|| Candidate {
                generation,
                waiting_password: blocked,
                ..Candidate::default()
            });
            if (candidate.waiting_password && !blocked) || candidate.generation == generation {
                candidate.generation = generation;
                candidate.waiting_password = blocked;
                candidate.target = current(change.parser).unwrap_or(change.revision);
                if !candidate.reasons.contains(&change.reason) {
                    candidate.reasons.push(change.reason);
                }
                candidate.ocr = quality.contains(&QualityFlag::OcrApplied)
                    || ocr_blocks(view, &id, generation)? != 0;
            }
        }
    }
    Ok(Some(found))
}

fn matches_format(reason: ReparseReason, detected: Option<&str>) -> bool {
    match reason {
        ReparseReason::MarkdownTables => detected == Some("md"),
        ReparseReason::LegacyWordTables => detected == Some("doc"),
        ReparseReason::PdfPasswordState => detected == Some("pdf"),
        ReparseReason::RdpPasswordState => detected == Some("rdp"),
    }
}

fn affects(
    view: &Query<'_>,
    id: &str,
    generation: u32,
    reason: ReparseReason,
    quality: &[QualityFlag],
    omitted: i64,
) -> Result<bool, SqlError> {
    match reason {
        ReparseReason::MarkdownTables => {
            let mut lines = MarkdownLines::default();
            store::visit_lines(view, id, generation, |text, start, end, span| {
                lines.block(&text, start, end, span);
                !lines.found
            })?;
            Ok(lines.found || markdown_separator(&lines.tail))
        }
        ReparseReason::LegacyWordTables => Ok(uncertain_word(
            quality,
            omitted,
            store::word_structure(view, id, generation)?,
        )),
        ReparseReason::PdfPasswordState | ReparseReason::RdpPasswordState => {
            store::has_metadata(view, id, generation, |kind, value| {
                old_password_key(reason, kind, value)
            })
        }
    }
}

fn uncertain_word(quality: &[QualityFlag], omitted: i64, structure: bool) -> bool {
    structure
        || omitted != 0
        || quality.iter().any(|flag| {
            matches!(
                flag,
                QualityFlag::PartialFailure | QualityFlag::Truncated | QualityFlag::UnparsedFormat
            )
        })
}

const RDP_OLD_VALUE: &str = "含加密存储的凭据（未解密）";

fn old_password_key(reason: ReparseReason, kind: &BlockKind, value: &str) -> bool {
    let BlockKind::Metadata { name: key } = kind else {
        return false;
    };
    match reason {
        ReparseReason::PdfPasswordState => key == "pdf.encryption.user_password",
        ReparseReason::RdpPasswordState => {
            key.starts_with("rdp.password") && value == RDP_OLD_VALUE
        }
        _ => false,
    }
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

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Consent {
    pub(crate) generation: u32,
    pub(crate) people: Vec<String>,
    pub(crate) registrations: Vec<String>,
    pub(crate) ocr_blocks: i64,
    pub(crate) model: bool,
}

pub(crate) fn ocr_blocks(view: &Query<'_>, id: &str, generation: u32) -> Result<i64, SqlError> {
    store::ocr_blocks(view, id, generation)
}

pub(crate) fn save_consent(
    tx: &mut Tx<'_>,
    id: &str,
    generation: u32,
    consent: &Consent,
) -> Result<(), SqlError> {
    store::save_consent(tx, id, generation, consent)
}

pub(super) fn consent(
    view: &Query<'_>,
    id: &str,
    target: u32,
) -> Result<Option<Consent>, SqlError> {
    store::consent(view, id, target)
}

pub(super) fn persist_loss(
    tx: &mut Tx<'_>,
    id: &str,
    target: u32,
    consent: &Consent,
) -> Result<(), SqlError> {
    store::persist_loss(tx, id, target, consent)
}

pub(crate) fn losses(
    view: &Query<'_>,
    document: Option<&str>,
) -> Result<Vec<(String, String, String)>, SqlError> {
    store::losses(view, document)
}

pub(crate) fn dismiss(tx: &mut Tx<'_>, receipt: &str) -> Result<(), SqlError> {
    store::dismiss(tx, receipt)
}

/// 入队以后仍可在旧代登记。认领在同一事务按当前决定集合重新核对。
pub(crate) fn claim_allowed(
    view: &Query<'_>,
    claimed: &crate::infra::jobs::Claimed,
    ready: impl FnOnce(bool, bool, bool) -> bool,
) -> Result<bool, SqlError> {
    use crate::modules::{
        extract, ingest,
        resolve::{Current, People},
    };
    let id = &claimed.subject_id;
    if !crate::infra::jobs::is_changed_parse(view, &claimed.task_id)? {
        return Ok(true);
    }
    let Some(consent) = consent(view, id, claimed.generation)? else {
        return Ok(false);
    };
    let ids = std::collections::BTreeSet::from([id.clone()]);
    let (header, model_only) = extract::changed_reading_model_sources(view, id)?;
    let note =
        model_only && ingest::document_origin(view, id)? == Some(ingest::DocumentOrigin::Note);
    Ok(ingest::search_document(view, id)?
        && ready(consent.ocr_blocks != 0, model_only, note)
        && !header
        && (!model_only || consent.model)
        && People::read(view, &ids, Current::Parsed)?.changed_reading_fingerprint(&ids)
            == consent.people)
}
