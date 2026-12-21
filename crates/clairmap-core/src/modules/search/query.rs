//! 查询从行键降序的候选推进；匹配、去重、披露在同一个库快照中完成。

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::{Duration, Instant};

use clairmap_contracts::search::*;

use crate::infra::db::{Query, SqlError};
use crate::modules::{ingest, note, parse};

use super::{literal, source, store};

const MAX_ROWS: u32 = 20_000;
const MAX_DECODED: usize = 32 * 1024 * 1024;
pub(super) const MAX_OUTPUT: usize = 1024 * 1024;
pub(super) const EXCERPT_SCALARS: usize = 320;
const PAGE: u32 = 16;

/// 同一次命令在所有项目快照中共用的工作预算。
pub(crate) struct WorkBudget {
    pub(super) deadline: Option<Instant>,
    rows: u32,
    row_limit: u32,
    decoded: usize,
}

impl WorkBudget {
    pub(crate) fn new(deadline: impl Into<Option<Instant>>) -> Self {
        Self {
            deadline: deadline.into(),
            rows: 0,
            row_limit: MAX_ROWS,
            decoded: 0,
        }
    }

    pub(crate) fn index_deadline() -> Option<Instant> {
        let deadline = Instant::now() + Duration::from_secs(2);
        #[cfg(test)]
        {
            crate::test_support::read_deadline(deadline)
        }
        #[cfg(not(test))]
        {
            Some(deadline)
        }
    }

    pub(crate) fn cross_project() -> Self {
        #[cfg(any(test, feature = "test-support"))]
        if !crate::test_support::cross_project_search_deadline_enabled() {
            return Self {
                deadline: None,
                rows: 0,
                row_limit: MAX_ROWS,
                decoded: 0,
            };
        }
        Self::new(Instant::now() + Duration::from_secs(2))
    }

    pub(super) fn with_row_limit(mut self, limit: u32) -> Self {
        self.row_limit = limit;
        self
    }

    pub(super) fn timed_out(&self) -> bool {
        deadline_reached(self.deadline)
    }

    pub(super) fn charge(&mut self, rows: u32, bytes: usize) -> bool {
        self.rows = self.rows.saturating_add(rows);
        self.decoded = self.decoded.saturating_add(bytes);
        !self.exhausted()
    }

    pub(super) fn exhausted(&self) -> bool {
        self.total_limit_reached() || self.timed_out()
    }

    fn total_limit_reached(&self) -> bool {
        self.rows >= self.row_limit || self.decoded >= MAX_DECODED
    }
}

pub(crate) struct Request<'a> {
    pub project: &'a str,
    pub doc: Option<&'a str>,
    pub query: &'a str,
    pub limit: usize,
    pub masked: bool,
    pub include_context: bool,
    pub probe_more: bool,
}

pub(crate) struct ResultPage {
    pub data: SearchText,
    pub(super) total_limit: bool,
    pub(super) other_truncation: bool,
    /// 当 SQLite 在一页中间被取消时，已验证结果仍可交付。
    seen: HashSet<Identity>,
    /// 续读从上一页最后一条已接收记录之前推进。
    pub(super) before: i64,
    pub(super) last_delivered: Option<i64>,
}

impl ResultPage {
    pub(crate) fn new(r: &Request<'_>, index: IndexStatus, no_effective_ir: Option<bool>) -> Self {
        let state = match index.state {
            IndexState::Unbuilt => SearchProjectState::Unbuilt,
            IndexState::Building => SearchProjectState::Building,
            IndexState::Incompatible => SearchProjectState::Incompatible,
            IndexState::Ready if index.pending != 0 || index.failed != 0 => {
                SearchProjectState::Lagging
            }
            IndexState::Ready => SearchProjectState::Searched,
        };
        Self {
            data: SearchText {
                scope: SearchScope::Project,
                hits: Vec::new(),
                projects: vec![SearchProject {
                    project_id: r.project.to_owned(),
                    state,
                    index: Some(index),
                    reason: None,
                    masked: r.masked,
                    budget: false,
                    no_effective_ir,
                }],
                not_visited_projects: 0,
                truncated: false,
                more: None,
            },
            total_limit: false,
            other_truncation: false,
            seen: HashSet::new(),
            before: i64::MAX,
            last_delivered: None,
        }
    }

    pub(super) fn start_scan(&mut self) {
        self.seen.clear();
        self.data.more = None;
    }

    pub(crate) fn truncate(&mut self) {
        self.other_truncation = true;
        self.mark_truncated();
    }

    pub(super) fn truncate_at_total_limit(&mut self) {
        self.total_limit = true;
        self.mark_truncated();
    }

    pub(super) fn truncate_for_budget(&mut self, budget: &WorkBudget) {
        self.total_limit |= budget.total_limit_reached();
        self.other_truncation |= budget.timed_out();
        self.mark_truncated();
    }

    fn mark_truncated(&mut self) {
        self.data.truncated = true;
        let status = &mut self.data.projects[0];
        status.budget = true;
        if matches!(status.state, SearchProjectState::Searched) {
            status.state = SearchProjectState::Budget;
        }
    }
}

#[derive(PartialEq, Eq, Hash)]
enum Identity {
    Block(String, u32, u32),
    Window(String, u32, u32, SearchField, usize),
    Name(String, SearchField, String),
    Member(String, String, SearchField, String),
    Source(String, SearchField, String),
    Note(String),
    NoteWindow(String, usize),
}

pub(crate) fn run(
    view: &Query<'_>,
    r: &Request<'_>,
    output: &mut ResultPage,
    budget: &mut WorkBudget,
) -> Result<(), SqlError> {
    let mut hits = Vec::new();
    let mut bytes = 1024;
    let result = visit(view, r, output, budget, |hit, size| {
        bytes += size;
        if bytes > MAX_OUTPUT {
            return false;
        }
        hits.push(hit);
        true
    });
    output.data.hits = hits;
    result
}

pub(super) fn visit(
    view: &Query<'_>,
    r: &Request<'_>,
    output: &mut ResultPage,
    budget: &mut WorkBudget,
    mut accept: impl FnMut(SearchHit, usize) -> bool,
) -> Result<(), SqlError> {
    visit_filtered(view, r, output, budget, &mut Unfiltered, |hit, _, size| {
        accept(hit, size)
    })
}

/// 先为一个候选批次准备同快照的资料/图事实，再检查逐条出处；原查询不走这些筛项。
pub(super) trait CandidateFilter {
    fn prepare(
        &mut self,
        page: &[store::Mapping],
        budget: &mut WorkBudget,
    ) -> Result<bool, SqlError>;
    fn accepts(&self, candidate: &store::Mapping) -> bool;
    fn representative_required(&self) -> bool;
}

pub(super) struct Unfiltered;

impl CandidateFilter for Unfiltered {
    fn prepare(&mut self, _: &[store::Mapping], _: &mut WorkBudget) -> Result<bool, SqlError> {
        Ok(true)
    }
    fn accepts(&self, _: &store::Mapping) -> bool {
        true
    }
    fn representative_required(&self) -> bool {
        true
    }
}

pub(super) fn visit_filtered(
    view: &Query<'_>,
    r: &Request<'_>,
    output: &mut ResultPage,
    budget: &mut WorkBudget,
    filter: &mut impl CandidateFilter,
    mut accept: impl FnMut(SearchHit, Option<&str>, usize) -> bool,
) -> Result<(), SqlError> {
    visit_matching(
        view,
        r,
        output,
        budget,
        filter,
        None,
        |hit, block, size, _| accept(hit, block, size),
    )
}

pub(super) struct WordScan<'a> {
    pub(super) words: &'a literal::Words,
    pub(super) expression: &'a str,
    pub(super) candidate_limit: u32,
}

pub(super) fn visit_matching(
    view: &Query<'_>,
    r: &Request<'_>,
    output: &mut ResultPage,
    budget: &mut WorkBudget,
    filter: &mut impl CandidateFilter,
    words: Option<WordScan<'_>>,
    mut accept: impl FnMut(SearchHit, Option<&str>, usize, u16) -> bool,
) -> Result<(), SqlError> {
    let Some(state) = store::state(view)? else {
        return Ok(());
    };
    if !matches!(state.phase, IndexState::Ready | IndexState::Building) {
        return Ok(());
    }
    let phrase;
    let expression = if let Some(scan) = &words {
        scan.expression
    } else {
        phrase = literal::phrase(r.query);
        &phrase
    };
    let doc = words.as_ref().and(r.doc);
    let (first, last) = match doc {
        Some(doc) => {
            let Some(bounds) = store::candidate_bounds(view, &state.epoch, doc)? else {
                output.data.more = Some(false);
                return Ok(());
            };
            bounds
        }
        None => (i64::MIN, i64::MAX - 1),
    };
    let mut before = output.before.min(last.saturating_add(1));
    let end_rows = words.as_ref().map_or(budget.row_limit, |scan| {
        budget
            .row_limit
            .min(budget.rows.saturating_add(scan.candidate_limit))
    });
    let mut alive = HashMap::new();
    let mut generations = HashMap::new();
    if r.limit == 0 && !r.probe_more {
        return Ok(());
    }
    loop {
        if budget.exhausted() {
            output.truncate_for_budget(budget);
            return Ok(());
        }
        if budget.rows == end_rows {
            output.truncate();
            return Ok(());
        }
        let page = store::candidates(
            view,
            &state.epoch,
            expression,
            (first, before),
            PAGE.min(end_rows - budget.rows),
            doc,
        )?;
        if page.is_empty() {
            if matches!(output.data.projects[0].state, SearchProjectState::Searched) {
                output.data.more = Some(false);
            }
            return Ok(());
        }
        budget.rows += page.len() as u32;
        for m in &page {
            budget.decoded = budget
                .decoded
                .saturating_add(m.note.as_ref().map_or(0, String::len) + 128);
        }
        if !filter.prepare(&page, budget)? {
            output.truncate();
            return Ok(());
        }
        for m in page {
            before = m.rid;
            if budget.timed_out() || budget.decoded >= MAX_DECODED {
                output.truncate_for_budget(budget);
                return Ok(());
            }
            if !m.visible || r.doc.is_some_and(|d| d != m.document) || !filter.accepts(&m) {
                continue;
            }
            let live = if let Some(live) = alive.get(&m.document) {
                *live
            } else {
                let live = ingest::search_document(view, &m.document)?;
                alive.insert(m.document.clone(), live);
                live
            };
            if !live {
                continue;
            }
            let block = !m.version.is_empty() && m.field != SearchField::NoteText;
            let generation = if block {
                let cached = if let Some(generation) = generations.get(&m.document) {
                    *generation
                } else {
                    let generation = parse::search_generation(view, &m.document)?;
                    generations.insert(m.document.clone(), generation);
                    generation
                };
                if cached != Some(m.version.parse().map_err(|_| SqlError::row_shape(0))?) {
                    continue;
                }
                cached
            } else {
                None
            };
            let Some(mut checked) = check(view, &m, generation, r.include_context && !r.masked)?
            else {
                continue;
            };
            if m.field != SearchField::NoteText {
                budget.decoded = budget.decoded.saturating_add(checked.text.len());
            }
            if budget.decoded >= MAX_DECODED {
                output.truncate_for_budget(budget);
                return Ok(());
            }
            let base = if m.field == SearchField::NoteText {
                m.start
            } else {
                0
            };
            let raw = checked
                .text
                .get(
                    m.start - base
                        ..m.end
                            .checked_sub(base)
                            .ok_or_else(|| SqlError::row_shape(0))?,
                )
                .ok_or_else(|| SqlError::row_shape(0))?;
            let matches = if let Some(scan) = &words {
                if let Some(generation) = generation {
                    checked.key = Identity::Window(
                        m.document.clone(),
                        generation,
                        m.ordinal,
                        m.field,
                        m.start,
                    );
                } else if m.field == SearchField::NoteText {
                    checked.key = Identity::NoteWindow(m.document.clone(), m.start);
                }
                scan.words.locations(raw)
            } else {
                literal::find(raw, r.query)
                    .map(|span| vec![(span, 1)])
                    .unwrap_or_default()
            };
            if matches.is_empty() {
                return Err(SqlError::row_shape(0));
            }
            if output.seen.contains(&checked.key) {
                continue;
            }
            if output.seen.len() == r.limit {
                output.data.more = Some(true);
                return Ok(());
            }
            if checked.kind == SearchKind::Source && filter.representative_required() {
                let Some(provenance_id) = representative(view, &m, &checked.text, budget.deadline)?
                else {
                    output.truncate();
                    return Ok(());
                };
                checked.location = SearchLocation::Provenance { provenance_id };
            }
            for (range, groups) in matches {
                let found = m.start + range.start..m.start + range.end;
                let hit = SearchHit {
                    project_id: r.project.to_string(),
                    document_id: m.document.clone(),
                    kind: checked.kind,
                    field: m.field,
                    masked: r.masked,
                    location: checked.location.clone(),
                    locator: if r.masked {
                        None
                    } else {
                        checked.locator.clone()
                    },
                    excerpt: if r.masked {
                        None
                    } else {
                        Some(excerpt(
                            &checked.text,
                            base,
                            found.clone(),
                            m.field == SearchField::NoteText && checked.cut,
                        ))
                    },
                    matched: (!r.masked).then_some(ByteRange {
                        start: found.start,
                        end: found.end,
                    }),
                    context: checked.context.clone(),
                    hidden: checked.hidden,
                };
                let size = serde_json::to_vec(&hit)
                    .map_err(|_| SqlError::row_shape(0))?
                    .len()
                    + 1;
                if !accept(hit, block.then_some(m.source.as_str()), size, groups) {
                    output.mark_truncated();
                    return Ok(());
                }
            }
            output.last_delivered = Some(m.rid);
            output.seen.insert(checked.key);
            if !r.probe_more && output.seen.len() >= r.limit {
                return Ok(());
            }
        }
    }
}

struct Checked {
    key: Identity,
    kind: SearchKind,
    location: SearchLocation,
    text: String,
    locator: Option<clairmap_contracts::ir::Locator>,
    cut: bool,
    context: Option<SearchContext>,
    hidden: Option<clairmap_contracts::ir::HiddenReason>,
}

fn check(
    view: &Query<'_>,
    m: &store::Mapping,
    generation: Option<u32>,
    include_context: bool,
) -> Result<Option<Checked>, SqlError> {
    use SearchField::*;
    if m.field == NoteText {
        let Some(version) = note::search_version(view, &m.document, None)? else {
            return Ok(None);
        };
        if version.note_id != m.source || version.version_id != m.version {
            return Ok(None);
        }
        let cut = note::search_size(view, &m.document)?.is_some_and(|n| n > m.end as u64);
        return Ok(Some(Checked {
            key: Identity::Note(m.document.clone()),
            kind: SearchKind::NoteText,
            location: SearchLocation::Note {
                note_id: version.note_id,
                version_id: version.version_id,
            },
            text: m.note.clone().ok_or_else(|| SqlError::row_shape(0))?,
            locator: None,
            cut,
            context: None,
            hidden: None,
        }));
    }
    if let Some(generation) = generation {
        let Some(block) =
            parse::ir_blocks_after(view, &m.document, generation, m.ordinal.checked_sub(1), 1)?
                .pop()
                .filter(|b| b.seq == m.ordinal && b.block_id == m.source)
        else {
            return Err(SqlError::row_shape(0));
        };
        let context = if include_context && m.field != MemberPath {
            block_context(view, &m.document, generation, &block)?
        } else {
            None
        };
        let hidden = block.hidden;
        let (fields, locator) = source::block_fields(view, &m.document, block)?;
        let Some((_, text)) = fields
            .into_iter()
            .flatten()
            .find(|(field, _)| *field == m.field)
        else {
            return Ok(None);
        };
        let kind = if m.field == MemberPath {
            SearchKind::FileName
        } else {
            SearchKind::Body
        };
        let location = SearchLocation::Block {
            generation,
            block_seq: m.ordinal,
            page: locator.page,
            line_start: locator.line_start,
            line_end: locator.line_end,
        };
        return Ok(Some(Checked {
            key: Identity::Block(m.document.clone(), generation, m.ordinal),
            kind,
            location,
            text,
            locator: Some(locator),
            cut: false,
            context,
            hidden,
        }));
    }
    let Some(origin) = ingest::search_provenance(view, &m.document, &m.source)? else {
        return Ok(None);
    };
    if origin.note && note::search_version(view, &m.document, Some(&origin.id))?.is_none() {
        return Ok(None);
    }
    let member = origin.member;
    let member_path = origin.member_path.clone();
    let Some(text) = source::provenance_fields(origin)
        .into_iter()
        .find_map(|(f, value)| (f == m.field).then_some(value).flatten())
    else {
        return Err(SqlError::row_shape(0));
    };
    let (kind, key) = if matches!(m.field, FileName | MemberPath) {
        let key = if member {
            Identity::Member(
                m.document.clone(),
                member_path.unwrap_or_default(),
                m.field,
                text.clone(),
            )
        } else {
            Identity::Name(m.document.clone(), m.field, text.clone())
        };
        (SearchKind::FileName, key)
    } else {
        (
            SearchKind::Source,
            Identity::Source(m.document.clone(), m.field, text.clone()),
        )
    };
    Ok(Some(Checked {
        key,
        kind,
        location: SearchLocation::Provenance {
            provenance_id: m.source.clone(),
        },
        text,
        locator: None,
        cut: false,
        context: None,
        hidden: None,
    }))
}

fn block_context(
    view: &Query<'_>,
    document: &str,
    generation: u32,
    block: &parse::IrBlock,
) -> Result<Option<SearchContext>, SqlError> {
    const SIDE_BYTES: usize = 256;
    let mut previous = parse::search_neighbors(view, document, generation, block, true)?;
    previous.reverse();
    let mut before = previous.join("\n");
    let mut start = before.len().saturating_sub(SIDE_BYTES);
    while !before.is_char_boundary(start) {
        start += 1;
    }
    drop(before.drain(..start));
    let mut after = parse::search_neighbors(view, document, generation, block, false)?.join("\n");
    let mut end = SIDE_BYTES.min(after.len());
    while !after.is_char_boundary(end) {
        end -= 1;
    }
    after.truncate(end);
    Ok((!before.is_empty() || !after.is_empty()).then_some(SearchContext { before, after }))
}

/// 不把历史笔记出处当代表，也不在预算见底时随意换用更大的 ID。
fn deadline_reached(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|at| Instant::now() >= at)
}

fn representative(
    view: &Query<'_>,
    m: &store::Mapping,
    text: &str,
    deadline: Option<Instant>,
) -> Result<Option<String>, SqlError> {
    use ingest::SearchSourceColumn as Column;
    let column = match m.field {
        SearchField::Source => Column::Source,
        SearchField::OriginUrl => Column::Origin,
        SearchField::ReferrerUrl => Column::Referrer,
        _ => return Err(SqlError::row_shape(0)),
    };
    let mut after = String::new();
    while !deadline_reached(deadline) {
        let page = ingest::search_equivalent_sources(
            view,
            &m.document,
            column,
            text,
            after.as_str()..=m.source.as_str(),
            32,
        )?;
        if page.is_empty() {
            // 本候选已经验证有效，本身也应出现在这一组。
            return Err(SqlError::row_shape(0));
        }
        for (id, is_note) in page {
            if deadline_reached(deadline) {
                return Ok(None);
            }
            if !is_note || note::search_version(view, &m.document, Some(&id))?.is_some() {
                return Ok(Some(id));
            }
            after = id;
        }
    }
    Ok(None)
}

fn excerpt(text: &str, base: usize, found: Range<usize>, tail_cut: bool) -> SearchExcerpt {
    let local = found.start - base..found.end - base;
    let spare = EXCERPT_SCALARS - text[local.clone()].chars().count();
    let start = text[..local.start]
        .char_indices()
        .rev()
        .take(spare / 2)
        .last()
        .map_or(local.start, |(i, _)| i);
    let after = spare - text[start..local.start].chars().count();
    let end = text[local.end..]
        .char_indices()
        .nth(after)
        .map_or(text.len(), |(i, _)| local.end + i);
    SearchExcerpt {
        text: text[start..end].to_string(),
        start: base + start,
        end: base + end,
        cut_before: base + start != 0,
        cut_after: end != text.len() || tail_cut,
    }
}
