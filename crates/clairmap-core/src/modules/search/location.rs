//! 依据权威快照定位；不触发解析、索引、抽取或图谱回填。

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use clairmap_contracts::common::{Hlc, Span};
use clairmap_contracts::entity::{ProjectionReason, ProjectionState, ProjectionStatus};
use clairmap_contracts::extract_cmd::MentionDetail;
use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::location::*;
use clairmap_contracts::ontology::Source;
use clairmap_contracts::search::{ByteRange, SearchExcerpt, SearchHit, SearchLocation};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::infra::crypto::keystore::ProjectKeys;
use crate::infra::db::{Query, SqlError};
use crate::infra::ids::is_uuid_v7;
use crate::infra::vault::{Vault, VaultError};
use crate::modules::{extract, graph, ingest, note, parse, resolve};
use resolve::{Position, ReadError, ReadResult, Snapshot, full_id};

#[cfg(test)]
mod cache_tests;
#[cfg(test)]
mod relaxed_tests;

const WINDOW_MAX: usize = 1024;
const CONTEXT_BYTES: usize = 96;
const MENTION_PAGE: u32 = 8;
const CANDIDATE_PAGE: u32 = 32;
const MAX_GRAPH_ITEMS: usize = 128;
const MAX_EVIDENCE_BYTES: usize = 8 * 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 512 * 1024;

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Selector<'a> {
    Block {
        generation: u32,
        id: &'a str,
        field: LocationField,
    },
    Mention {
        id: &'a str,
        anchors: Option<(u32, &'a str)>,
        revision: Option<EvidenceRevision>,
    },
    Provenance {
        id: &'a str,
        field: LocationField,
        revision: Option<EvidenceRevision>,
    },
    Note {
        id: &'a str,
        version: &'a str,
    },
}

#[derive(Serialize)]
pub(crate) struct Request<'a> {
    selector: Selector<'a>,
    range: Option<ByteRange>,
    epoch: Option<EvidenceRevision>,
}

fn revision(hlc: Option<&str>, by: Option<&str>) -> Result<Option<EvidenceRevision>, ReadError> {
    let (h, by) = match (hlc, by) {
        (None, None) => return Ok(None),
        (Some(h), Some(by)) if is_uuid_v7(by) => (h, by),
        _ => return Err(ReadError::Usage),
    };
    let (wall, counter) = h.split_once(':').ok_or(ReadError::Usage)?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(wall) || !digits(counter) {
        return Err(ReadError::Usage);
    }
    let hlc = Hlc {
        wall_ms: wall.parse().map_err(|_| ReadError::Usage)?,
        counter: counter.parse().map_err(|_| ReadError::Usage)?,
    };
    hlc.validate().map_err(|_| ReadError::Usage)?;
    Ok(Some(EvidenceRevision {
        hlc,
        client_id: by.to_owned(),
    }))
}

pub(crate) fn validate(p: &DocLocateParams) -> ReadResult<Request<'_>> {
    use LocationField::*;
    let range = match (p.start, p.end) {
        (None, None) => None,
        (Some(start), Some(end)) if start < end => Some(ByteRange { start, end }),
        _ => return Err(ReadError::Usage),
    };
    let epoch = match p.expect_epoch.as_deref() {
        Some(s) => {
            let (hlc, by) = s.rsplit_once(':').ok_or(ReadError::Usage)?;
            revision(Some(hlc), Some(by))?
        }
        None => None,
    };
    let mr = revision(
        p.expect_mention_hlc.as_deref(),
        p.expect_mention_by.as_deref(),
    )?;
    let pr = revision(
        p.expect_provenance_hlc.as_deref(),
        p.expect_provenance_by.as_deref(),
    )?;
    let anchors = match (p.expect_generation, p.expect_block.as_deref()) {
        (None, None) => None,
        (Some(g), Some(b)) if full_id(b, "blk_") && mr.is_some() => Some((g, b)),
        _ => return Err(ReadError::Usage),
    };
    if p.limit
        .is_some_and(|limit| !(1..=MENTION_PAGE).contains(&limit))
    {
        return Err(ReadError::Usage);
    }
    let selector = match (
        p.mention.as_deref(),
        p.block.as_deref(),
        p.generation,
        p.provenance.as_deref(),
        p.note.as_deref(),
        p.version.as_deref(),
    ) {
        (Some(id), None, None, None, None, None)
            if full_id(id, "men_") && p.field.is_none() && range.is_none() && pr.is_none() =>
        {
            Selector::Mention {
                id,
                anchors,
                revision: mr,
            }
        }
        (None, Some(id), Some(generation), None, None, None)
            if full_id(id, "blk_")
                && mr.is_none()
                && pr.is_none()
                && (range.is_none() || p.field.is_some()) =>
        {
            let field = p.field.unwrap_or(Text);
            if !matches!(field, Text | KeyValueKey | MemberPath) {
                return Err(ReadError::Usage);
            }
            Selector::Block {
                generation,
                id,
                field,
            }
        }
        (None, None, None, Some(id), None, None) if full_id(id, "prv_") && mr.is_none() => {
            let field = p.field.ok_or(ReadError::Usage)?;
            if !matches!(
                field,
                MemberPath | FileName | Source | OriginUrl | ReferrerUrl
            ) {
                return Err(ReadError::Usage);
            }
            Selector::Provenance {
                id,
                field,
                revision: pr,
            }
        }
        (None, None, None, None, Some(id), Some(version))
            if is_uuid_v7(id)
                && is_uuid_v7(version)
                && mr.is_none()
                && pr.is_none()
                && p.field.is_none_or(|field| field == NoteText) =>
        {
            Selector::Note { id, version }
        }
        _ => return Err(ReadError::Usage),
    };
    Ok(Request {
        selector,
        range,
        epoch,
    })
}

struct Scope<'a> {
    project: &'a str,
    document: &'a str,
    epoch: EvidenceRevision,
}

impl Scope<'_> {
    fn block(
        &self,
        generation: u32,
        id: &str,
        field: LocationField,
        range: Option<ByteRange>,
        block: Option<&parse::IrBlock>,
    ) -> SourceLocation {
        SourceLocation::Block {
            project_id: self.project.to_owned(),
            document_id: self.document.to_owned(),
            doc_epoch: Some(self.epoch.clone()),
            generation,
            block_id: id.to_owned(),
            block_seq: block.map(|b| b.seq),
            field,
            range,
            locator: block.map(|b| b.locator.clone()),
        }
    }

    fn provenance(
        &self,
        id: &str,
        field: LocationField,
        range: Option<ByteRange>,
        revision: Option<EvidenceRevision>,
    ) -> SourceLocation {
        SourceLocation::Provenance {
            project_id: self.project.to_owned(),
            document_id: self.document.to_owned(),
            doc_epoch: Some(self.epoch.clone()),
            provenance_id: id.to_owned(),
            provenance_revision: revision,
            field,
            range,
        }
    }

    fn note(&self, id: &str, version: &str, range: Option<ByteRange>) -> SourceLocation {
        SourceLocation::Note {
            project_id: self.project.to_owned(),
            document_id: self.document.to_owned(),
            doc_epoch: Some(self.epoch.clone()),
            note_id: id.to_owned(),
            version_id: version.to_owned(),
            field: LocationField::NoteText,
            range,
        }
    }
}

fn field_text(block: &parse::IrBlock, field: LocationField) -> Option<&str> {
    match (&block.kind, field) {
        (BlockKind::Member { .. }, LocationField::MemberPath) => Some(&block.text),
        (BlockKind::Member { .. }, _) => None,
        (BlockKind::KeyValue { key }, LocationField::KeyValueKey) => Some(key),
        (_, LocationField::Text) => Some(&block.text),
        _ => None,
    }
}

/// 为同一快照内已核对代次的块生成正文锚点。长字段只锚定实际返回的字节。
pub(crate) fn block_excerpt(
    project: &str,
    document: &str,
    epoch: &EvidenceRevision,
    generation: u32,
    block: &parse::IrBlock,
    field: LocationField,
) -> Option<LocateWindow> {
    let text = field_text(block, field)?;
    let scope = Scope {
        project,
        document,
        epoch: epoch.clone(),
    };
    let mut result = window(
        scope.block(generation, &block.block_id, field, None, Some(block)),
        text,
        None,
    );
    if !result.excerpt.text.is_empty() {
        let range = ByteRange {
            start: result.excerpt.start,
            end: result.excerpt.end,
        };
        if let SourceLocation::Block { range: anchor, .. } = &mut result.location {
            *anchor = Some(range);
        }
        result.ranges.push(range);
    }
    Some(result)
}

/// 核对块锚点或读取同块另一字段，无需反查与原文无关的图谱。
pub(crate) fn verified_block(
    view: &Query<'_>,
    location: &SourceLocation,
    other_field: Option<LocationField>,
) -> ReadResult<Option<LocateWindow>> {
    let SourceLocation::Block {
        project_id,
        document_id,
        doc_epoch,
        generation,
        block_id,
        field,
        range,
        ..
    } = location
    else {
        return Ok(None);
    };
    let Some(epoch) = ingest::location_document(view, document_id)? else {
        return Ok(None);
    };
    if doc_epoch
        .as_ref()
        .is_some_and(|expected| *expected != epoch)
        || parse::search_generation(view, document_id)? != Some(*generation)
    {
        return Ok(None);
    }
    let Some(block) = parse::location_block(view, document_id, *generation, block_id)? else {
        return Ok(None);
    };
    if let Some(field) = other_field {
        return Ok(block_excerpt(
            project_id,
            document_id,
            &epoch,
            *generation,
            &block,
            field,
        ));
    }
    let scope = Scope {
        project: project_id,
        document: document_id,
        epoch,
    };
    Ok(field_text(&block, *field)
        .filter(|text| range.is_none_or(|range| valid_range(text, range)))
        .map(|text| {
            window(
                scope.block(*generation, block_id, *field, *range, Some(&block)),
                text,
                *range,
            )
        }))
}

fn origin_text(origin: &ingest::SearchProvenance, field: LocationField) -> Option<&str> {
    use LocationField::*;
    match field {
        MemberPath => origin.member_path.as_deref(),
        FileName => origin.file_name.as_deref(),
        Source => origin.source.as_deref(),
        OriginUrl => origin.origin_url.as_deref(),
        ReferrerUrl => origin.referrer_url.as_deref(),
        _ => None,
    }
}

fn provenance_revision(origin: &ingest::SearchProvenance) -> Result<EvidenceRevision, SqlError> {
    Ok(EvidenceRevision {
        hlc: Hlc::unpack(origin.revision_hlc).map_err(|_| SqlError::row_shape(0))?,
        client_id: origin.revision_by.clone(),
    })
}

fn valid_range(text: &str, range: ByteRange) -> bool {
    range.start < range.end && text.get(range.start..range.end).is_some()
}

/// 仅将同一快照已核对的命中包装成新锚点；块 ID 来自已复核的索引映射，不能从旧块序猜测。
pub(super) fn from_search_hit(
    view: &Query<'_>,
    hit: &SearchHit,
    verified_block: Option<&str>,
) -> Result<Option<SourceLocation>, SqlError> {
    let Some(range) = hit.matched.filter(|_| !hit.masked) else {
        return Ok(None);
    };
    let Some(epoch) = ingest::location_document(view, &hit.document_id)? else {
        return Ok(None);
    };
    let scope = Scope {
        project: &hit.project_id,
        document: &hit.document_id,
        epoch,
    };
    let field = hit.field.into();
    Ok(match &hit.location {
        SearchLocation::Block {
            generation,
            block_seq,
            ..
        } => verified_block
            .filter(|id| full_id(id, "blk_"))
            .map(|block_id| SourceLocation::Block {
                project_id: hit.project_id.clone(),
                document_id: hit.document_id.clone(),
                doc_epoch: Some(scope.epoch.clone()),
                generation: *generation,
                block_id: block_id.to_owned(),
                block_seq: Some(*block_seq),
                field,
                range: Some(range),
                locator: hit.locator.clone(),
            }),
        SearchLocation::Provenance { provenance_id } => {
            let Some(origin) = ingest::search_provenance(view, scope.document, provenance_id)?
            else {
                return Ok(None);
            };
            if origin.note
                && note::search_version(view, scope.document, Some(provenance_id))?.is_none()
            {
                return Ok(None);
            }
            if !origin_text(&origin, field).is_some_and(|text| valid_range(text, range)) {
                return Ok(None);
            }
            Some(scope.provenance(
                provenance_id,
                field,
                Some(range),
                Some(provenance_revision(&origin)?),
            ))
        }
        SearchLocation::Note {
            note_id,
            version_id,
        } if field == LocationField::NoteText => {
            note::location_version(view, scope.document, note_id, version_id)?
                .filter(|(_, current)| *current)
                .map(|_| scope.note(note_id, version_id, Some(range)))
        }
        _ => None,
    })
}

fn window(location: SourceLocation, text: &str, range: Option<ByteRange>) -> LocateWindow {
    let floor = |mut i| {
        while !text.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    let ceil = |mut i| {
        while !text.is_char_boundary(i) {
            i += 1;
        }
        i
    };
    let (start, end, range_truncated) = match range {
        Some(r) if r.end - r.start > WINDOW_MAX => (r.start, floor(r.start + WINDOW_MAX), true),
        Some(r) => {
            let outside = WINDOW_MAX - (r.end - r.start);
            let start = ceil(r.start.saturating_sub(CONTEXT_BYTES.min(outside / 2)));
            let right = CONTEXT_BYTES.min(outside - (r.start - start));
            (
                start,
                floor(text.len().min(r.end.saturating_add(right))),
                false,
            )
        }
        None => (0, floor(text.len().min(WINDOW_MAX)), false),
    };
    LocateWindow {
        location,
        excerpt: SearchExcerpt {
            text: text[start..end].to_owned(),
            start,
            end,
            cut_before: start > 0,
            cut_after: end < text.len(),
        },
        ranges: range.into_iter().collect(),
        range_truncated,
    }
}

fn output(
    state: LocateState,
    location: Option<SourceLocation>,
    projection: ProjectionStatus,
) -> DocLocate {
    DocLocate {
        state,
        location,
        projection,
        windows: Vec::new(),
        mentions: Vec::new(),
        entities: Vec::new(),
        relations: Vec::new(),
        next_cursor: None,
    }
}

fn match_window(
    out: &mut DocLocate,
    location: SourceLocation,
    text: &str,
    range: Option<ByteRange>,
) -> ReadResult<()> {
    if range.is_some_and(|r| !valid_range(text, r)) {
        return Err(ReadError::Usage);
    }
    out.location = Some(location.clone());
    out.windows.push(window(location, text, range));
    Ok(())
}

fn span_range(s: Span) -> ByteRange {
    ByteRange {
        start: s.start as usize,
        end: s.end as usize,
    }
}

fn overlaps(a: Span, b: Option<ByteRange>) -> bool {
    b.is_none_or(|r| (a.start as usize) < r.end && r.start < a.end as usize)
}

fn missing(out: &mut DocLocate, stale: bool) {
    out.state = if stale {
        LocateState::Superseded
    } else {
        LocateState::Unavailable
    };
}

pub(crate) struct Target<'a> {
    pub(crate) project: &'a str,
    pub(crate) document: &'a str,
    pub(crate) global: &'a Query<'a>,
    pub(crate) dir: &'a Path,
    pub(crate) keys: &'a ProjectKeys,
}

/// `None` 表示当前快照确定对象不可见；无权读取的文档、出处和笔记版本不返回任何旧摘要。
pub(crate) fn locate(
    snap: &Snapshot<'_, '_>,
    target: &Target<'_>,
    req: &Request<'_>,
    start: &Position,
    limit: u32,
) -> ReadResult<(Option<DocLocate>, Option<Position>)> {
    let view = snap.view;
    let Some(epoch) = ingest::location_document(view, target.document)? else {
        return Ok((None, None));
    };
    let stale_epoch = req
        .epoch
        .as_ref()
        .is_some_and(|expected| *expected != epoch);
    let scope = Scope {
        project: target.project,
        document: target.document,
        epoch: req
            .epoch
            .as_ref()
            .filter(|_| stale_epoch)
            .unwrap_or(&epoch)
            .clone(),
    };
    let projection = snap.projection();
    let mut out = output(LocateState::Exact, None, projection);
    let mut next = None;
    match &req.selector {
        Selector::Provenance {
            id,
            field,
            revision,
        } => {
            let Some(origin) = ingest::search_provenance(view, scope.document, id)? else {
                return Ok((None, None));
            };
            if origin.note && note::search_version(view, scope.document, Some(id))?.is_none() {
                return Ok((None, None));
            }
            let actual = provenance_revision(&origin)?;
            let stale = stale_epoch || revision.as_ref().is_some_and(|r| *r != actual);
            if stale {
                missing(&mut out, true);
                out.location = Some(scope.provenance(id, *field, None, revision.clone()));
            } else if let Some(text) = origin_text(&origin, *field) {
                match_window(
                    &mut out,
                    scope.provenance(id, *field, req.range, Some(actual)),
                    text,
                    req.range,
                )?;
            } else {
                missing(&mut out, false);
                out.location = Some(scope.provenance(id, *field, None, Some(actual)));
            }
        }
        Selector::Note { id, version } => {
            let Some((_, current)) = note::location_version(view, scope.document, id, version)?
            else {
                return Ok((None, None));
            };
            if view.is_bounded() && !current {
                return Ok((None, None));
            }
            out.location = Some(scope.note(id, version, None));
            if stale_epoch {
                missing(&mut out, true);
            } else {
                let input = ingest::parse_input(view, scope.document)?
                    .ok_or_else(|| SqlError::row_shape(0))?;
                view.charge_object(input.plain_len)?;
                let max_len = if view.is_bounded() {
                    usize::try_from(input.plain_len).map_err(|_| ReadError::Budget)?
                } else {
                    note::NOTE_MAX_BYTES
                };
                match Vault::read_existing(target.dir, target.keys, &input.object_id, max_len) {
                    Ok(bytes) => {
                        let actual: [u8; 32] = Sha256::digest(&*bytes).into();
                        if bytes.len() as u64 != input.plain_len || actual != input.sha256 {
                            return Err(SqlError::row_shape(0).into());
                        }
                        let text =
                            std::str::from_utf8(&bytes).map_err(|_| SqlError::row_shape(0))?;
                        match_window(
                            &mut out,
                            scope.note(id, version, req.range),
                            text,
                            req.range,
                        )?;
                        if !current {
                            // 显式版本只读历史原文，不连到活图证据。
                            missing(&mut out, true);
                        }
                    }
                    Err(VaultError::Missing | VaultError::Locked) => missing(&mut out, !current),
                    Err(error) => return Err(SqlError::from(error).into()),
                }
            }
        }
        Selector::Block {
            generation,
            id,
            field,
        } => {
            if locate_block(
                view,
                &scope,
                (*generation, id, *field),
                req.range,
                stale_epoch,
                &mut out,
            )? && *field == LocationField::Text
            {
                let rule_current =
                    rule_input_current(snap, target.global, scope.document, *generation)?;
                if !rule_current {
                    mark_pending(&mut out);
                }
                next = reverse(
                    snap,
                    &scope,
                    *generation,
                    id,
                    req.range,
                    start,
                    limit,
                    rule_current,
                    &mut out,
                )?;
            }
        }
        Selector::Mention {
            id,
            anchors,
            revision,
        } => {
            let Some(loc) =
                extract::evidence_location(view, id)?.filter(|l| l.document_id == scope.document)
            else {
                return Ok((None, None));
            };
            let current = parse::search_generation(view, scope.document)?;
            let actual = mention_revision(loc.revision, &loc.revision_by)?;
            let stale = stale_epoch
                || loc.retired
                || revision
                    .as_ref()
                    .is_some_and(|expected| *expected != actual)
                || anchors.is_some_and(|(generation, id)| {
                    current != Some(generation) || loc.block_id != id
                });
            if stale {
                missing(&mut out, true);
                out.location = anchors.map(|(generation, block)| {
                    scope.block(generation, block, LocationField::Text, None, None)
                });
            } else if let Some(generation) = current {
                let rule_current =
                    rule_input_current(snap, target.global, scope.document, generation)?;
                if let Some(mut evidence) = checked_mention(
                    snap,
                    &scope,
                    generation,
                    id,
                    (&loc.block_id, loc.span, &loc.parts),
                    actual,
                    rule_current,
                    &mut EvidenceBudget::default(),
                )? {
                    out.location = evidence.windows.first().map(|w| w.location.clone());
                    out.windows = std::mem::take(&mut evidence.windows);
                    add_mention(&mut out, evidence)?;
                } else {
                    mark_pending(&mut out);
                    missing(&mut out, false);
                }
            } else {
                missing(&mut out, false);
            }
        }
    }
    if out.projection == projection {
        out.projection = snap.projection();
    }
    if serde_json::to_vec(&out)
        .map_err(|_| SqlError::row_shape(0))?
        .len()
        > MAX_OUTPUT_BYTES
    {
        return Err(ReadError::Budget);
    }
    Ok((Some(out), next))
}

/// 无反查条件时只读文档修订、生效代和块 ID 索引，不为跳转装载图谱快照。
pub(crate) fn block_position(
    view: &Query<'_>,
    project: &str,
    document: &str,
    req: &Request<'_>,
) -> ReadResult<Option<DocLocate>> {
    let Selector::Block {
        generation,
        id,
        field,
    } = req.selector
    else {
        return Err(ReadError::Usage);
    };
    let Some(epoch) = ingest::location_document(view, document)? else {
        return Ok(None);
    };
    let stale_epoch = req
        .epoch
        .as_ref()
        .is_some_and(|expected| *expected != epoch);
    let scope = Scope {
        project,
        document,
        epoch: req.epoch.clone().unwrap_or(epoch),
    };
    let mut out = output(LocateState::Exact, None, graph::projection_status(view)?);
    locate_block(
        view,
        &scope,
        (generation, id, field),
        req.range,
        stale_epoch,
        &mut out,
    )?;
    Ok(Some(out))
}

fn locate_block(
    view: &Query<'_>,
    scope: &Scope<'_>,
    (generation, id, field): (u32, &str, LocationField),
    range: Option<ByteRange>,
    stale_epoch: bool,
    out: &mut DocLocate,
) -> ReadResult<bool> {
    let current = parse::search_generation(view, scope.document)?;
    out.location = Some(scope.block(generation, id, field, None, None));
    if stale_epoch || current != Some(generation) {
        missing(out, stale_epoch || current.is_some_and(|g| g > generation));
        return Ok(false);
    }
    let Some(block) = parse::location_block(view, scope.document, generation, id)? else {
        missing(out, false);
        return Ok(false);
    };
    let Some(text) = field_text(&block, field) else {
        missing(out, false);
        return Ok(false);
    };
    let location = scope.block(generation, id, field, range, Some(&block));
    match_window(out, location, text, range)?;
    Ok(true)
}

fn rule_input_current(
    snap: &Snapshot<'_, '_>,
    global: &Query<'_>,
    document: &str,
    generation: u32,
) -> Result<bool, SqlError> {
    let Some((_, fp)) = extract::complete_graph_input(snap.view, document, generation)? else {
        return Ok(false);
    };
    // 兼容原先只有图谱证明的库。新抽取还能独立核对实际装配指纹，不受图谱是否已发布影响。
    Ok(snap.ruleset_fingerprint == Some(fp.as_str())
        || extract::verified_extraction(global, snap.view, &fp)?
        || crate::modules::graph::rule_input_valid(snap.view, global, &fp)?)
}

/// 在发现读取快照中用原文定位的同一套条件复核提及。
pub(crate) struct MentionAvailability<'a, 'view, 'db> {
    snap: &'a Snapshot<'view, 'db>,
    global: &'a Query<'a>,
    documents: RefCell<HashMap<String, Option<(u32, bool)>>>,
}

impl<'a, 'view, 'db> MentionAvailability<'a, 'view, 'db> {
    pub(crate) fn new(snap: &'a Snapshot<'view, 'db>, global: &'a Query<'a>) -> Self {
        Self {
            snap,
            global,
            documents: RefCell::default(),
        }
    }

    fn input(&self, document: &str) -> Result<Option<(u32, bool)>, SqlError> {
        if let Some(input) = self.documents.borrow().get(document) {
            return Ok(*input);
        }
        let view = self.snap.view;
        let input = if ingest::location_document(view, document)?.is_some()
            && let Some(generation) = parse::search_generation(view, document)?
        {
            Some((
                generation,
                rule_input_current(self.snap, self.global, document, generation)?,
            ))
        } else {
            None
        };
        let mut documents = self.documents.borrow_mut();
        if documents.len() < 4096 {
            documents.insert(document.to_owned(), input);
        }
        Ok(input)
    }

    pub(in crate::modules) fn check(
        &self,
        id: &str,
        loc: &extract::EvidenceLocation,
        details: &extract::MentionDetailPage<'_, '_>,
    ) -> ReadResult<bool> {
        let document = &loc.document_id;
        let Some((generation, rule_current)) = self.input(document)? else {
            return Ok(false);
        };
        mention_revision(loc.revision, &loc.revision_by)?;
        let Some(detail) = details.detail(id)? else {
            return Ok(false);
        };
        Ok(verify_mention(
            self.snap,
            document,
            generation,
            detail,
            (&loc.block_id, loc.span, &loc.parts),
            rule_current,
            &mut EvidenceBudget::default(),
            |_, _, _| {},
        )?
        .is_some())
    }
}

fn mark_pending(out: &mut DocLocate) {
    if out.projection.state == ProjectionState::Current {
        out.projection = ProjectionStatus {
            state: ProjectionState::Pending,
            reason: Some(ProjectionReason::StaleInput),
            pending: None,
            failed: None,
        };
    }
}

fn mention_revision(packed: u64, by: &str) -> Result<EvidenceRevision, SqlError> {
    Ok(EvidenceRevision {
        hlc: Hlc::unpack(i64::try_from(packed).map_err(|_| SqlError::row_shape(0))?)
            .map_err(|_| SqlError::row_shape(0))?,
        client_id: by.to_owned(),
    })
}

struct CheckedMention {
    mention: LocatedMention,
    windows: Vec<LocateWindow>,
    entities: Vec<LocatedGraphItem>,
    relations: Vec<LocatedGraphItem>,
}

struct VerifiedMention {
    source: Source,
    rule: Option<String>,
    entities: Vec<LocatedGraphItem>,
    relations: Vec<LocatedGraphItem>,
}

#[derive(Default)]
struct EvidenceBudget(usize);

impl EvidenceBudget {
    fn charge(&mut self, bytes: usize) -> ReadResult<()> {
        self.0 = self.0.saturating_add(bytes);
        if self.0 > MAX_EVIDENCE_BYTES {
            return Err(ReadError::Budget);
        }
        Ok(())
    }
}

// `evidence_location` 的返回类型是 owner 的窄事实；完整详情只为核对生产者与规则获取。
#[expect(
    clippy::too_many_arguments,
    reason = "证据必须携带完整锚点、生产者验证和共享预算"
)]
fn checked_mention(
    snap: &Snapshot<'_, '_>,
    scope: &Scope<'_>,
    generation: u32,
    id: &str,
    (block_id, span, parts): (&str, Span, &[clairmap_contracts::ontology::MentionPart]),
    payload_revision: EvidenceRevision,
    rule_current: bool,
    budget: &mut EvidenceBudget,
) -> ReadResult<Option<CheckedMention>> {
    let Some(detail) = extract::mention_detail(snap.view, id, false)? else {
        return Ok(None);
    };
    let mut windows = Vec::new();
    let verified = verify_mention(
        snap,
        scope.document,
        generation,
        detail,
        (block_id, span, parts),
        rule_current,
        budget,
        |block, text, range| {
            let location = scope.block(
                generation,
                &block.block_id,
                LocationField::Text,
                Some(range),
                Some(block),
            );
            windows.push(window(location, text, Some(range)));
        },
    )?;
    Ok(verified.map(|verified| CheckedMention {
        mention: LocatedMention {
            mention_id: id.to_owned(),
            source: Some(verified.source),
            rule: verified.rule,
            payload_revision,
        },
        windows,
        entities: verified.entities,
        relations: verified.relations,
    }))
}

#[expect(
    clippy::too_many_arguments,
    reason = "共享核验需要定位锚点、预算和窗口接收者"
)]
fn verify_mention(
    snap: &Snapshot<'_, '_>,
    document: &str,
    generation: u32,
    detail: MentionDetail,
    (block_id, span, parts): (&str, Span, &[clairmap_contracts::ontology::MentionPart]),
    rule_current: bool,
    budget: &mut EvidenceBudget,
    mut verified_range: impl FnMut(&parse::IrBlock, &str, ByteRange),
) -> ReadResult<Option<VerifiedMention>> {
    let id = detail.mention.id.as_str();
    let ancillary_bytes = detail
        .candidates
        .iter()
        .chain(&detail.children)
        .map(|m| m.raw.len() + m.normalized.as_ref().map_or(0, String::len) + 512)
        .sum::<usize>();
    budget.charge(ancillary_bytes + detail.mention.raw.len() + detail.mention.normalized.len())?;
    let mut charge = |bytes| budget.charge(bytes);
    let entities = resolve::entities_at_mention(snap, document, generation, id, &mut charge)?;
    let relations = graph::relations_at_mention(snap, id, &mut charge)?;
    // 块 ID 在重解析前后可能相同，绝不能用来推测生产代。对于非规则生产者，
    // 必须已有同修订、同有效解析代的发布支持，才可把它认作当前证据。
    let source = match detail.mention.extractor.id.as_str() {
        "clairmap.rules" if rule_current => Source::Rule,
        producer @ "clairmap.rules.relaxed"
            if rule_current
                && extract::mention_current_in_generation(
                    snap.view,
                    document,
                    producer,
                    &detail.mention.attributes,
                    generation,
                )? =>
        {
            Source::Rule
        }
        "clairmap.llm"
            if entities
                .iter()
                .chain(&relations)
                .any(|item| item.supports.iter().any(|s| s.source == Source::Model)) =>
        {
            Source::Model
        }
        _ => return Ok(None),
    };
    let rule = if source == Source::Rule {
        detail.mention.extractor.rule
    } else {
        None
    };
    let mut raw = detail.mention.raw.as_str();
    for (index, (block_id, span)) in std::iter::once((block_id, span))
        .chain(parts.iter().map(|p| (p.block_id.as_str(), p.span)))
        .enumerate()
    {
        if !full_id(block_id, "blk_") {
            return Err(SqlError::row_shape(0).into());
        }
        let Some(block) = snap.location_block(document, generation, block_id)? else {
            return Ok(None);
        };
        let Some(text) = field_text(&block, LocationField::Text) else {
            return Ok(None);
        };
        budget.charge(text.len())?;
        let range = span_range(span);
        let bytes = text
            .get(range.start..range.end)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| SqlError::row_shape(0))?;
        // 按主段、附段及其分隔顺序复核，而非用制表符切分可能含制表符的原段。
        if index > 0 {
            raw = raw
                .strip_prefix('\t')
                .ok_or_else(|| SqlError::row_shape(0))?;
        }
        raw = raw
            .strip_prefix(bytes)
            .ok_or_else(|| SqlError::row_shape(0))?;
        verified_range(&block, text, range);
    }
    if !raw.is_empty() {
        return Err(SqlError::row_shape(0).into());
    }
    Ok(Some(VerifiedMention {
        source,
        rule,
        entities,
        relations,
    }))
}

#[expect(clippy::too_many_arguments, reason = "反查与原位置和分页锚点绑定")]
fn reverse(
    snap: &Snapshot<'_, '_>,
    scope: &Scope<'_>,
    generation: u32,
    block_id: &str,
    range: Option<ByteRange>,
    start: &Position,
    limit: u32,
    rule_current: bool,
    out: &mut DocLocate,
) -> ReadResult<Option<Position>> {
    let mut after = match start.key.as_slice() {
        [] if start.segment == 0 => None,
        [id] if full_id(id, "men_") && start.segment == 0 => Some(id.clone()),
        _ => return Err(ReadError::Usage),
    };
    let span = range
        .map(|r| {
            Ok::<_, ReadError>(Span {
                start: u32::try_from(r.start).map_err(|_| ReadError::Usage)?,
                end: u32::try_from(r.end).map_err(|_| ReadError::Usage)?,
            })
        })
        .transpose()?;
    let mut budget = EvidenceBudget::default();
    loop {
        let rows = extract::evidence_at_block(
            snap.view,
            scope.document,
            block_id,
            span,
            after.as_deref(),
            CANDIDATE_PAGE,
        )?;
        let more = rows.len() == CANDIDATE_PAGE as usize;
        for id in rows {
            let Some(loc) = extract::evidence_location(snap.view, &id)? else {
                return Err(SqlError::row_shape(0).into());
            };
            if loc.document_id != scope.document
                || loc.retired
                || !std::iter::once((loc.block_id.as_str(), loc.span))
                    .chain(loc.parts.iter().map(|p| (p.block_id.as_str(), p.span)))
                    .any(|(b, span)| b == block_id && overlaps(span, range))
            {
                return Err(SqlError::row_shape(0).into());
            }
            let revision = mention_revision(loc.revision, &loc.revision_by)?;
            match checked_mention(
                snap,
                scope,
                generation,
                &id,
                (&loc.block_id, loc.span, &loc.parts),
                revision,
                rule_current,
                &mut budget,
            ) {
                // 只在后面确实还有结果时发游标，保留下一条证据在下一页。
                Ok(Some(_)) if out.mentions.len() >= limit as usize => {
                    return Ok(after.map(|id| Position::new(0, vec![id])));
                }
                Ok(Some(evidence)) => add_mention(out, evidence)?,
                Ok(None) => mark_pending(out),
                Err(ReadError::Budget) if !out.mentions.is_empty() => {
                    return Ok(after.map(|id| Position::new(0, vec![id])));
                }
                Err(error) => return Err(error),
            }
            after = Some(id);
        }
        if !more {
            return Ok(None);
        }
    }
}

fn merge_items(items: &mut Vec<LocatedGraphItem>, new: Vec<LocatedGraphItem>) -> ReadResult<()> {
    let mut merged = std::mem::take(items)
        .into_iter()
        .map(|item| (item.id.clone(), item))
        .collect::<BTreeMap<_, _>>();
    for item in new {
        match merged.entry(item.id.clone()) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(item);
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                if entry.get().state != item.state {
                    return Err(SqlError::row_shape(0).into());
                }
                let supports = &mut entry.get_mut().supports;
                for support in item.supports {
                    if !supports.iter().any(|s| {
                        s.mention_id == support.mention_id
                            && s.source == support.source
                            && s.role == support.role
                    }) {
                        supports.push(support);
                    }
                }
            }
        }
    }
    if merged.len() > MAX_GRAPH_ITEMS {
        return Err(ReadError::Budget);
    }
    items.extend(merged.into_values());
    Ok(())
}

fn add_mention(out: &mut DocLocate, evidence: CheckedMention) -> ReadResult<()> {
    merge_items(&mut out.entities, evidence.entities)?;
    merge_items(&mut out.relations, evidence.relations)?;
    out.mentions.push(evidence.mention);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prv_003_large_match_retains_full_original_bytes_on_valid_boundaries() {
        let text = "甲😀乙".repeat(512);
        let range = ByteRange {
            start: 3,
            end: text.len() - 3,
        };
        let scope = Scope {
            project: "test-project",
            document: "test-document",
            epoch: EvidenceRevision {
                hlc: Hlc {
                    wall_ms: 1,
                    counter: 1,
                },
                client_id: "test-client".into(),
            },
        };
        let excerpt = window(
            scope.note("test-note", "test-version", Some(range)),
            &text,
            Some(range),
        );
        assert!(excerpt.range_truncated);
        assert_eq!(excerpt.ranges[0].start, range.start);
        assert_eq!(excerpt.ranges[0].end, range.end);
        assert_eq!(excerpt.excerpt.start, range.start);
        assert!(excerpt.excerpt.end - excerpt.excerpt.start <= WINDOW_MAX);
        assert!(text.is_char_boundary(excerpt.excerpt.end));
        assert!(excerpt.excerpt.cut_before && excerpt.excerpt.cut_after);
    }

    #[test]
    fn prv_003_verified_graph_evidence_round_trips_to_original_bytes_and_exact_entity() {
        use clairmap_contracts::extract_cmd::{ExtractTrigger, MentionListParams};
        use clairmap_contracts::ir::{
            BBox, BBoxUnit, Locator, ParserInfo, TextEncoding, TextOrigin,
        };
        use clairmap_contracts::ontology::EntityType;
        use clairmap_contracts::rulepack::RelaxLevel;
        use clairmap_contracts::worker::{AttemptResult, DoneStats};
        use serde_json::json;

        use crate::infra::jobs::{self, JobKind};
        use crate::infra::sandbox::{
            AttemptOutcome, StagedBlocks, StagedIr,
            validate::{AcceptedBlock, AcceptedHead},
        };
        use crate::modules::ingest::test_support::{TestProject, ids_of, write_tx};

        const BODY: &str = "节点😀 198.51.100.42:8443";
        const IP: &str = "198.51.100.42";
        const BLOCK: &str = "blk_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let p = TestProject::new();
        let engine = p.env.engine();
        let added = engine
            .run_command("note.add", json!({"text":BODY,"no_parse":true}))
            .unwrap();
        let doc = added.data["document_id"].as_str().unwrap();
        let bbox = BBox {
            x: 2.0,
            y: 6.0,
            width: 40.0,
            height: 12.0,
            unit: BBoxUnit::Px,
        };
        let mut blocks: Vec<_> = (0..16)
            .map(|index| AcceptedBlock {
                index,
                id: format!("blk_{index:032x}"),
                parent: None,
                kind: BlockKind::Paragraph,
                text: format!("别处的节点 192.0.2.{}", index + 1),
                locator: Locator::default(),
                hidden: None,
                origin: TextOrigin::Native,
                confidence: None,
            })
            .collect();
        blocks.push(AcceptedBlock {
            index: blocks.len() as u32,
            id: BLOCK.into(),
            parent: None,
            kind: BlockKind::Paragraph,
            text: BODY.into(),
            locator: Locator {
                page: Some(1),
                bbox: Some(bbox),
                ..Default::default()
            },
            hidden: None,
            origin: TextOrigin::Native,
            confidence: None,
        });
        let mut ir = StagedIr {
            head: AcceptedHead {
                markdown_tables: None,
                sha256: crate::infra::db::hex_lower(&Sha256::digest(BODY.as_bytes())),
                size: BODY.len() as u64,
                detected: "text".into(),
                declared_extension: None,
                extension_mismatch: false,
                encoding: Some(TextEncoding::Utf8),
                parser: ParserInfo {
                    id: "clairmap.text".into(),
                    version: "1".into(),
                },
            },
            quality: Vec::new(),
            stats: DoneStats {
                blocks: blocks.len() as u32,
                ..Default::default()
            },
            blocks: StagedBlocks::Memory(blocks),
            children: Vec::new(),
            external_refs: Vec::new(),
        };
        write_tx(&p.session, |tx| {
            jobs::enqueue_once(tx, JobKind::Parse, doc, 1)?;
            let task = jobs::latest_task(&tx.query_view(), doc)?.unwrap();
            assert_eq!(task.generation, 1);
            let claim = jobs::claim(tx, &task.task_id, "fixture-parse")?.unwrap();
            let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
            jobs::finish(tx, &claim, &outcome)?;
            parse::commit_staged(tx, &claim, &outcome, &mut ir)
        });
        // 手工放宽所得的指纹包含 L1，与自动 L0 的不同。抽取完成即可核对原文，
        // 即使图谱发布还未开始，也不用读取时按默认选项装配。
        let extraction = extract::run_extract_configured(
            &p.session,
            &p.runtime.global,
            &extract::ExtractRequest {
                trigger: ExtractTrigger::Manual,
                scope: extract::ExtractScope::Queued,
                threads: 1,
                doc_timeout: std::time::Duration::from_secs(60),
                max_mentions: 200_000,
                interrupt: None,
                yara_max_mb: 16,
                sandbox: None,
            },
            None,
            None,
            extract::RulesetOptions {
                relax_level: RelaxLevel::L1,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(extraction.done, 1);
        let ids = ids_of(&p.session);
        let ip_id = ids.entity_id(EntityType::Ip, 1, IP).unwrap();
        let service_id = ids
            .entity_id(EntityType::Service, 1, "fixture-service")
            .unwrap();
        write_tx(&p.session, |tx| {
            let find = |ty| -> Result<String, SqlError> {
                let page = extract::mention_page(
                    &tx.query_view(),
                    &MentionListParams {
                        doc: Some(doc.into()),
                        entity_type: Some(ty),
                        limit: Some(100),
                        ..Default::default()
                    },
                    false,
                )?;
                Ok(page
                    .items
                    .into_iter()
                    .find(|item| item.block_id.as_deref() == Some(BLOCK))
                    .unwrap()
                    .id)
            };
            let ip = find(EntityType::Ip)?;
            let service = find(EntityType::Service)?;
            // 只有图发布覆盖和规范实体使用测试种子；IR 发布与规则提及是真路径。
            resolve::seed_read_fixture(tx, doc, &ip_id, &service_id, &ip, &service)
        });
        let assemblies = extract::assembly_count();
        p.runtime
            .global
            .read(|global| {
                Ok(p.session.db.read(|view| {
                    let proof = |_: &str| Ok(Some(1));
                    let published = |_: &str, _: Option<u32>| {
                        Ok(Some(resolve::PublishedDocument {
                            generation: 1,
                            old_rules: false,
                            replacing_rules: false,
                        }))
                    };
                    let snap = Snapshot::new(
                        view,
                        1,
                        None,
                        ProjectionStatus {
                            state: ProjectionState::Current,
                            reason: None,
                            pending: Some(0),
                            failed: None,
                        },
                        &published,
                        &proof,
                        None,
                    );
                    let start = Position::default();
                    let detail = resolve::entity_detail(&snap, &ip_id, &start, 1)
                        .unwrap()
                        .unwrap()
                        .0;
                    let legacy = &detail.evidence[0];
                    let params =
                        DocLocateParams::from_evidence(p.project_id.clone(), legacy).unwrap();
                    let target = Target {
                        project: &p.project_id,
                        document: doc,
                        global,
                        dir: &p.session.dir,
                        keys: &p.session.keys,
                    };
                    let run = |params: &DocLocateParams| {
                        locate(&snap, &target, &validate(params).unwrap(), &start, 8)
                            .unwrap()
                            .0
                            .unwrap()
                    };
                    let exact = run(&params);
                    assert_eq!(exact.state, LocateState::Exact);
                    let first = &exact.windows[0];
                    let byte_start = BODY.find(IP).unwrap();
                    assert_eq!(first.ranges[0].start, byte_start);
                    assert_eq!(first.ranges[0].end, byte_start + IP.len());
                    assert!(byte_start > BODY[..byte_start].encode_utf16().count());
                    let SourceLocation::Block {
                        locator: Some(locator),
                        ..
                    } = &first.location
                    else {
                        panic!("没有辅助坐标")
                    };
                    assert_eq!(locator.bbox, Some(bbox));
                    assert_eq!(exact.entities.len(), 1);
                    assert_eq!(exact.entities[0].id, ip_id);
                    assert_eq!(exact.mentions[0].source, Some(Source::Rule));

                    let reverse = run(&DocLocateParams::from_location(&first.location).unwrap());
                    assert!(reverse.entities.iter().any(|entity| entity.id == ip_id));
                    let outside = run(&DocLocateParams {
                        document: doc.into(),
                        generation: Some(1),
                        block: Some(BLOCK.into()),
                        field: Some(LocationField::Text),
                        start: Some(0),
                        end: Some(3),
                        ..Default::default()
                    });
                    assert!(outside.mentions.is_empty() && outside.entities.is_empty());
                    let params_for_block = DocLocateParams {
                        document: doc.into(),
                        generation: Some(1),
                        block: Some(BLOCK.into()),
                        field: Some(LocationField::Text),
                        ..Default::default()
                    };
                    let block = validate(&params_for_block).unwrap();
                    let (first_page, next) = locate(&snap, &target, &block, &start, 1).unwrap();
                    let first_page = first_page.unwrap();
                    assert_eq!(first_page.mentions.len(), 1);
                    let (second, tail) =
                        locate(&snap, &target, &block, &next.expect("还有同块提及"), 8).unwrap();
                    let second = second.unwrap();
                    assert!(!second.mentions.is_empty() && tail.is_none());
                    assert!(
                        second
                            .mentions
                            .iter()
                            .all(|m| m.mention_id != first_page.mentions[0].mention_id)
                    );
                    let mut stale_params = params;
                    stale_params.expect_mention_hlc = Some("1:0".into());
                    let stale = run(&stale_params);
                    assert_eq!(stale.state, LocateState::Superseded);
                    assert!(stale.windows.is_empty() && stale.entities.is_empty());
                    Ok(())
                }))
            })
            .unwrap()
            .unwrap();
        assert_eq!(
            extract::assembly_count(),
            assemblies,
            "按提及与按块定位均不装配规则集"
        );

        let changed = engine
            .run_command("rule.disable", json!({"target":"clairmap.identity"}))
            .unwrap();
        assert!(changed.error.is_none());
        p.runtime
            .global
            .read(|global| {
                Ok(p.session.db.read(|view| {
                    assert!(!extract::verified_extraction(
                        global,
                        view,
                        &extraction.ruleset
                    )?);
                    Ok(())
                }))
            })
            .unwrap()
            .unwrap();
        assert_eq!(extract::assembly_count(), assemblies);
    }
}
