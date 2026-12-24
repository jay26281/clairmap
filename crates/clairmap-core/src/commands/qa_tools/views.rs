//! 各视图只投影同一快照中读到并核实的来源窗口。

use std::collections::HashSet;

use clairmap_contracts::entity::{
    EntityListParams, EntityShowParams, GraphEvidence, ProjectionState,
};
use clairmap_contracts::ingest::DocShowParams;
use clairmap_contracts::location::{
    DocLocate, DocLocateParams, EvidenceRevision, LocateState, LocateWindow, LocationField,
    SourceLocation,
};
use clairmap_contracts::ontology::{EntityType, RelationType};
use clairmap_contracts::qa_cmd::{
    QaAbout, QaGap, QaSourceKind, SELECTION_MAX_BYTES, SELECTION_MAX_LOCATIONS,
};
use clairmap_contracts::relation::{RelationListParams, RelationShowParams};
use clairmap_contracts::search::{ByteRange, IndexState, SearchProjectTextParams};
use clairmap_contracts::search_query::{SearchQueryGap, SearchQueryParams};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::modules::{audit, graph, ingest, parse as parsed, resolve, search};
use resolve::{EvidenceFilter, Position, ReadError, ReadResult};
use search::{location, project_text, structured};

use super::super::entity::{check_id, read_error, selected_types, split_notice};
use super::super::search::{fixed_error, structured_error};
use super::table::Row as TableRow;
use super::{
    CommandError, Evidence, MentionProof, Page, PreparedAbout, Proof, ReadView, Snapshot,
    invalid_input,
};
use crate::infra::db::DbError;

pub(in crate::commands) const PROJECT_TEXT: ReadView = ReadView {
    fields: &["query", "document", "limit", "cursor"],
    read: text,
};
pub(in crate::commands) const SEARCH_QUERY: ReadView = ReadView {
    fields: &[
        "doc",
        "entity_type",
        "state",
        "evidence_source",
        "attr",
        "normalized",
        "observed_from",
        "observed_until",
        "evidence_hlc_from",
        "evidence_hlc_until",
        "limit",
        "cursor",
    ],
    read: query,
};
pub(in crate::commands) const DOC_LOCATE: ReadView = ReadView {
    fields: &[
        "document",
        "mention",
        "generation",
        "block",
        "provenance",
        "note",
        "version",
        "field",
        "start",
        "end",
        "expect_epoch",
        "expect_mention_hlc",
        "expect_mention_by",
        "expect_generation",
        "expect_block",
        "expect_provenance_hlc",
        "expect_provenance_by",
        "limit",
        "cursor",
    ],
    read: locate,
};
pub(in crate::commands) const DOC_SHOW: ReadView = ReadView {
    fields: &["document", "offset", "limit"],
    read: content,
};
pub(in crate::commands) const ENTITY_LIST: ReadView = ReadView {
    fields: &["type", "category", "limit", "cursor"],
    read: entities,
};
pub(in crate::commands) const ENTITY_SHOW: ReadView = ReadView {
    fields: &["id", "limit", "cursor"],
    read: entity,
};
pub(in crate::commands) const RELATION_LIST: ReadView = ReadView {
    fields: &[
        "type", "category", "entity", "doc", "state", "limit", "cursor",
    ],
    read: relations,
};
pub(in crate::commands) const RELATION_SHOW: ReadView = ReadView {
    fields: &["id", "limit", "cursor"],
    read: relation,
};

fn parse<T: DeserializeOwned>(raw: Value) -> Result<T, CommandError> {
    serde_json::from_value(raw).map_err(|_| invalid_input())
}

fn text(snap: &Snapshot<'_>, raw: Value) -> Result<Page, CommandError> {
    let params: SearchProjectTextParams = parse(raw)?;
    let result = project_text::page(
        snap.view,
        snap.global,
        snap.ids,
        snap.project,
        &params,
        project_text::ReadLimit::Tool {
            deadline: snap.deadline,
            budget: snap.read_budget,
        },
    )
    .map_err(structured_error)?;
    let mut page = Page {
        truncated: result.truncated,
        more: result.more,
        cursor: result.next_cursor,
        ..Page::default()
    };
    if result.coverage.budget {
        page.mark_gap(QaGap::BudgetExceeded);
    }
    let mut seen = HashSet::new();
    for hit in result.hits {
        let Some(params) = DocLocateParams::from_location(&hit.location) else {
            continue;
        };
        match TableRow::from_anchor(snap, &hit.location, &mut seen, &mut page) {
            Ok(true) => continue,
            Ok(false) => {}
            Err(_) if snap.read_budget.exhausted() => {
                page.truncated = true;
                page.mark_gap(QaGap::BudgetExceeded);
                break;
            }
            Err(error) => return Err(read_error(error)),
        }
        let value = if params.field == Some(LocationField::KeyValueKey) {
            match location::verified_block(snap.view, &hit.location, Some(LocationField::Text)) {
                Ok(value) => value,
                Err(_) if snap.read_budget.exhausted() => {
                    page.truncated = true;
                    page.mark_gap(QaGap::BudgetExceeded);
                    None
                }
                Err(error) => return Err(read_error(error)),
            }
        } else {
            None
        };
        page.rows.push(Evidence::new(
            QaSourceKind::Document,
            params.document.clone(),
            hit.location,
            hit.excerpt,
        ));
        if let Some(value) = value {
            page.rows.push(Evidence::new(
                QaSourceKind::Document,
                params.document,
                value.location,
                value.excerpt,
            ));
        }
    }
    if result.coverage.index.as_ref().is_none_or(|index| {
        index.state != IndexState::Ready || index.pending != 0 || index.failed != 0
    }) {
        page.mark_gap(QaGap::IndexIncomplete);
    }
    if result.coverage.no_effective_ir == Some(true) {
        page.mark_gap(QaGap::SourceUnparsed);
    }
    Ok(page)
}

fn content(snap: &Snapshot<'_>, raw: Value) -> Result<Page, CommandError> {
    let params: DocShowParams = parse(raw)?;
    check_id(&params.document, "doc_")?;
    let sql = |error| fixed_error(DbError::Sql(error));
    let mut page = Page::default();
    let Some(epoch) = ingest::location_document(snap.view, &params.document).map_err(sql)? else {
        page.mark_gap(QaGap::SourceUnavailable);
        return Ok(page);
    };
    let Some(generation) = parsed::search_generation(snap.view, &params.document).map_err(sql)?
    else {
        page.mark_gap(QaGap::SourceUnparsed);
        return Ok(page);
    };
    let mut after = params.offset.unwrap_or(0).checked_sub(1);
    let limit = params.limit.unwrap_or(1) as usize;
    let mut records = 0;
    let mut seen = HashSet::new();
    loop {
        let blocks = match parsed::qa_body_after(snap.view, &params.document, generation, after, 1)
        {
            Ok(blocks) => blocks,
            Err(_) if snap.read_budget.exhausted() => {
                page.truncated = true;
                page.mark_gap(QaGap::BudgetExceeded);
                break;
            }
            Err(error) => return Err(sql(error)),
        };
        let Some(block) = blocks.into_iter().next() else {
            page.more = Some(false);
            break;
        };
        after = Some(block.seq);
        let start = page.rows.len();
        if let Some(row) = TableRow::of(&block) {
            if seen.insert(row) {
                match row.project(snap, &params.document, &epoch, generation, &mut page, after) {
                    Ok(()) => {}
                    Err(_) if snap.read_budget.exhausted() => {
                        page.truncated = true;
                        page.mark_gap(QaGap::BudgetExceeded);
                        break;
                    }
                    Err(error) => return Err(read_error(error)),
                }
            }
        } else {
            for field in [
                LocationField::KeyValueKey,
                LocationField::Text,
                LocationField::MemberPath,
            ] {
                if let Some(window) = location::block_excerpt(
                    snap.project,
                    &params.document,
                    &epoch,
                    generation,
                    &block,
                    field,
                ) && !window.excerpt.text.is_empty()
                {
                    let mut row = Evidence::new(
                        QaSourceKind::Document,
                        params.document.clone(),
                        window.location,
                        window.excerpt,
                    );
                    row.object = Some(json!({"next_offset":block.seq.saturating_add(1)}));
                    page.rows.push(row);
                }
            }
        }
        if page.rows.len() == start {
            continue;
        }
        if records == limit {
            page.rows.truncate(start);
            page.more = Some(true);
            break;
        }
        records += 1;
    }
    Ok(page)
}

fn entities(snap: &Snapshot<'_>, raw: Value) -> Result<Page, CommandError> {
    let params: EntityListParams = parse(raw.clone())?;
    let selected = selected_types(params.entity_type, &EntityType::ALL);
    let types: Vec<_> = EntityType::ALL
        .into_iter()
        .filter(|ty| {
            (selected.is_empty() || selected.contains(ty))
                && params
                    .category
                    .is_none_or(|category| ty.category() == category)
        })
        .collect();
    with_cursor(snap, "entity.list", &raw, |graph, position| {
        let mut page = Page::default();
        if types.is_empty() {
            return Ok((page, None));
        }
        let filter = resolve::EntityFilter {
            types: &types,
            ..Default::default()
        };
        let list = resolve::entity_page(graph, &filter, position, params.limit.unwrap_or(1))?;
        let revision = audit::qa_data_revision(snap.view)?;
        for item in list.items {
            let support = resolve::evidence_page(graph, &item.id, &Position::default(), 16)?;
            let live: Vec<_> = support
                .items
                .iter()
                .filter(|row| !row.retired && !row.unavailable)
                .collect();
            let Some(first) = live.first() else { continue };
            let docs: std::collections::BTreeSet<_> =
                live.iter().map(|row| &row.document_id).collect();
            let exact =
                support.next.is_none() && graph.projection().state == ProjectionState::Current;
            if support.next.is_some() {
                page.mark_gap(QaGap::ResultsTruncated);
            }
            let degree = graph::degree(graph, &item)?;
            let mut object = json!({"type":item.entity_type, "document_count":docs.len(),
                "documents":docs, "document_count_exact":exact});
            if let Some(degree) = degree {
                object["degree"] = json!(degree);
            } else {
                object["degree_incomplete"] = json!(true);
                page.mark_gap(QaGap::ResultsTruncated);
            }
            let start = page.rows.len();
            add_support(
                &mut page,
                snap,
                graph,
                QaSourceKind::Entity,
                &item.id,
                object,
                first,
            )?;
            for row in &mut page.rows[start..] {
                row.data_revision = Some(revision);
                // 列表是检索线索，跨资料的结论需逐份引用详情证据。
                row.citable = false;
            }
        }
        Ok((page, list.next))
    })
}

fn query(snap: &Snapshot<'_>, raw: Value) -> Result<Page, CommandError> {
    let params: SearchQueryParams = parse(raw)?;
    let selectors = structured::validate_query(&params).map_err(structured_error)?;
    let (result, supports) = structured::run_query_with_evidence(
        snap.view,
        snap.global,
        snap.ids,
        snap.project,
        &params,
        &selectors,
    )
    .map_err(structured_error)?;
    wrap(snap, |graph| {
        let mut page = Page {
            truncated: result.gaps.contains(&SearchQueryGap::WorkBudgetExhausted),
            more: result.next_cursor.as_ref().map(|_| true),
            cursor: result.next_cursor,
            ..Page::default()
        };
        if result.projection.state != ProjectionState::Current {
            page.mark_gap(QaGap::ProjectionIncomplete);
        }
        if result
            .gaps
            .contains(&SearchQueryGap::TrustedObservationProviderUnavailable)
        {
            page.mark_gap(QaGap::QueryIncomplete);
        }
        for (summary, support) in result.items.into_iter().zip(supports) {
            let Some(support) = support else {
                page.mark_gap(QaGap::ProjectionIncomplete);
                continue;
            };
            add_support(
                &mut page,
                snap,
                graph,
                QaSourceKind::Entity,
                &summary.id,
                json!({"type":summary.entity_type}),
                &support,
            )?;
        }
        Ok(page)
    })
}

fn wrap(
    snap: &Snapshot<'_>,
    read: impl FnOnce(&resolve::Snapshot<'_, '_>) -> ReadResult<Page>,
) -> Result<Page, CommandError> {
    match graph::with_snapshot(snap.view, snap.global, read) {
        Ok(page) => Ok(page),
        Err(ReadError::Budget) => Ok(Page {
            gaps: vec![QaGap::BudgetExceeded],
            truncated: true,
            ..Page::default()
        }),
        Err(error) => Err(read_error(error)),
    }
}

fn at(
    snap: &Snapshot<'_>,
    graph: &resolve::Snapshot<'_, '_>,
    params: &DocLocateParams,
    position: &Position,
) -> ReadResult<(Option<DocLocate>, Option<Position>)> {
    let request = location::validate(params)?;
    let target = location::Target {
        project: snap.project,
        document: &params.document,
        global: snap.global,
        dir: snap.dir,
        keys: snap.keys,
    };
    location::locate(
        graph,
        &target,
        &request,
        position,
        params.limit.unwrap_or(1),
    )
}

fn add_support(
    page: &mut Page,
    snap: &Snapshot<'_>,
    graph: &resolve::Snapshot<'_, '_>,
    kind: QaSourceKind,
    object: &str,
    info: Value,
    evidence: &GraphEvidence,
) -> ReadResult<()> {
    let (Some(block), Some(by), Ok(generation)) = (
        evidence.block_id.as_ref(),
        evidence.payload_revision_by.as_ref(),
        u32::try_from(evidence.evidence_generation),
    ) else {
        page.mark_gap(QaGap::ProjectionIncomplete);
        return Ok(());
    };
    if evidence.retired || evidence.unavailable {
        page.mark_gap(QaGap::ProjectionIncomplete);
        return Ok(());
    }
    let params = DocLocateParams {
        document: evidence.document_id.clone(),
        mention: Some(evidence.mention_id.clone()),
        expect_generation: Some(generation),
        expect_block: Some(block.clone()),
        expect_mention_hlc: Some(format!(
            "{}:{}",
            evidence.payload_revision.wall_ms, evidence.payload_revision.counter
        )),
        expect_mention_by: Some(by.clone()),
        ..DocLocateParams::default()
    };
    let (result, _) = at(snap, graph, &params, &Position::default())?;
    let Some(result) = result.filter(|r| r.state == LocateState::Exact) else {
        page.mark_gap(QaGap::ProjectionIncomplete);
        return Ok(());
    };
    for window in result.windows {
        let mut row = Evidence::new(kind, object.to_owned(), window.location, window.excerpt);
        row.object = Some(info.clone());
        row.mention = Some(MentionProof {
            id: evidence.mention_id.clone(),
            revision: EvidenceRevision {
                hlc: evidence.payload_revision,
                client_id: by.clone(),
            },
        });
        page.rows.push(row);
    }
    Ok(())
}

fn locate(snap: &Snapshot<'_>, raw: Value) -> Result<Page, CommandError> {
    let params: DocLocateParams = parse(raw.clone())?;
    check_id(&params.document, "doc_")?;
    let request = location::validate(&params).map_err(read_error)?;
    let project = |result: Option<DocLocate>| {
        let mut page = Page::default();
        let Some(result) = result.filter(|r| r.state == LocateState::Exact) else {
            page.mark_gap(QaGap::SourceUnavailable);
            return Ok(page);
        };
        let mention = params.mention.as_ref().and_then(|id| {
            result
                .mentions
                .iter()
                .find(|m| m.mention_id == *id)
                .map(|m| MentionProof {
                    id: id.clone(),
                    revision: m.payload_revision.clone(),
                })
        });
        let mut seen = HashSet::new();
        for window in result.windows {
            if params.mention.is_none()
                && params.start.is_none()
                && TableRow::from_anchor(snap, &window.location, &mut seen, &mut page)?
            {
                continue;
            }
            let mut location = window.location;
            // 配置键和原值分开索引。通过同块读取到完整原值时，可用整字段的字节区间签发引用。
            if let SourceLocation::Block {
                field: LocationField::Text,
                range,
                ..
            } = &mut location
                && range.is_none()
                && !window.excerpt.cut_before
                && !window.excerpt.cut_after
                && window.excerpt.start < window.excerpt.end
            {
                *range = Some(ByteRange {
                    start: window.excerpt.start,
                    end: window.excerpt.end,
                });
            }
            let mut row = Evidence::new(
                if mention.is_some() {
                    QaSourceKind::Mention
                } else {
                    QaSourceKind::SourceLocation
                },
                params
                    .mention
                    .clone()
                    .unwrap_or_else(|| params.document.clone()),
                location,
                window.excerpt,
            );
            row.mention = mention.clone();
            page.rows.push(row);
        }
        Ok(page)
    };
    if params.block.is_some() && params.cursor.is_none() {
        return location::block_position(snap.view, snap.project, &params.document, &request)
            .and_then(project)
            .map_err(read_error);
    }
    with_cursor(snap, "doc.locate", &raw, |graph, position| {
        let (result, next) = at(snap, graph, &params, position)?;
        Ok((project(result)?, next))
    })
}

fn entity(snap: &Snapshot<'_>, raw: Value) -> Result<Page, CommandError> {
    let params: EntityShowParams = parse(raw.clone())?;
    check_id(&params.id, "ent_")?;
    with_cursor(snap, "entity.show", &raw, |graph, position| {
        let mut page = Page::default();
        if let Some(split) =
            graph.split_id(&params.id, snap.ids, snap.project, snap.split_signer)?
        {
            page.notices.push(split_notice(&split, snap.project));
            if split.read_redirect() {
                return Ok((page, None));
            }
        }
        let Some(canonical) = resolve::canonical_id(graph, &params.id)? else {
            return Ok((page, None));
        };
        let evidence =
            resolve::evidence_page(graph, &canonical, position, params.limit.unwrap_or(1))?;
        for support in evidence.items {
            add_support(
                &mut page,
                snap,
                graph,
                QaSourceKind::Entity,
                &canonical,
                Value::Null,
                &support,
            )?;
        }
        Ok((page, evidence.next))
    })
}

fn relation(snap: &Snapshot<'_>, raw: Value) -> Result<Page, CommandError> {
    let params: RelationShowParams = parse(raw.clone())?;
    check_id(&params.id, "rel_")?;
    with_cursor(snap, "relation.show", &raw, |graph, position| {
        let mut page = Page::default();
        let Some((result, next)) =
            graph::relation_detail(graph, &params.id, position, params.limit.unwrap_or(1))?
        else {
            return Ok((page, None));
        };
        if result.relation.retired {
            return Ok((page, None));
        }
        for support in result.evidence {
            add_support(
                &mut page,
                snap,
                graph,
                QaSourceKind::Relation,
                &result.relation.id,
                relation_info(&result.relation),
                &support,
            )?;
        }
        Ok((page, next))
    })
}

fn relation_info(relation: &clairmap_contracts::relation::RelationSummary) -> Value {
    json!({"type":relation.relation_type,"from":relation.from.id,"to":relation.to.id})
}

fn relations(snap: &Snapshot<'_>, raw: Value) -> Result<Page, CommandError> {
    let params: RelationListParams = parse(raw.clone())?;
    if let Some(id) = params.entity.as_deref() {
        check_id(id, "ent_")?;
    }
    let docs: Vec<_> = params
        .doc
        .as_deref()
        .map(|doc| ingest::search_resolve_document(snap.view, doc))
        .transpose()
        .map_err(super::super::ingest::ingest_error)?
        .into_iter()
        .collect();
    let types = selected_types(params.relation_type, &RelationType::ALL);
    with_cursor(snap, "relation.list", &raw, |graph, position| {
        let mut page = Page::default();
        if let Some(id) = params.entity.as_deref()
            && let Some(split) = graph.split_id(id, snap.ids, snap.project, snap.split_signer)?
        {
            page.notices.push(split_notice(&split, snap.project));
            if split.read_redirect() {
                return Ok((page, None));
            }
        }
        let filter = graph::RelationFilter {
            types: &types,
            category: params.category,
            state: params.state,
            entity: params.entity.as_deref(),
            evidence: EvidenceFilter {
                documents: &docs,
                ..EvidenceFilter::default()
            },
            ..graph::RelationFilter::default()
        };
        let limit = params.limit.unwrap_or(1);
        let list = if !docs.is_empty() {
            graph::relations_for_documents(graph, &filter, position, limit)?
        } else if filter.entity.is_some() {
            graph::incident_relations(graph, &filter, position, limit)?
        } else {
            graph::relation_page(graph, &filter, position, limit)?
        };
        for item in list.items {
            let Some((detail, _)) =
                graph::relation_detail(graph, &item.id, &Position::default(), 8)?
            else {
                continue;
            };
            if let Some(support) = detail.evidence.iter().find(|support| {
                !support.retired
                    && !support.unavailable
                    && (docs.is_empty() || docs.contains(&support.document_id))
            }) {
                add_support(
                    &mut page,
                    snap,
                    graph,
                    QaSourceKind::Relation,
                    &item.id,
                    relation_info(&item),
                    support,
                )?;
            } else {
                page.mark_gap(QaGap::ProjectionIncomplete);
            }
        }
        Ok((page, list.next))
    })
}

fn with_cursor(
    snap: &Snapshot<'_>,
    name: &'static str,
    raw: &Value,
    read: impl FnOnce(&resolve::Snapshot<'_, '_>, &Position) -> ReadResult<(Page, Option<Position>)>,
) -> Result<Page, CommandError> {
    let mut selector = raw.clone();
    let object = selector.as_object_mut().ok_or_else(invalid_input)?;
    let token = object.remove("cursor");
    let cursor = token
        .as_ref()
        .and_then(Value::as_str)
        .map(|token| structured::decode(snap.ids, name, token))
        .transpose()
        .map_err(structured_error)?;
    let binding = structured::selector_binding(snap.ids, name, snap.project, &selector)
        .map_err(structured_error)?;
    let project_revision =
        structured::revision(snap.view).map_err(|e| fixed_error(DbError::Sql(e)))?;
    let global_revision =
        structured::revision(snap.global).map_err(|e| fixed_error(DbError::Sql(e)))?;
    if cursor.as_ref().is_some_and(|c| !c.matches_binding(binding)) {
        return Err(invalid_input());
    }
    wrap(snap, |graph| {
        if cursor.as_ref().is_some_and(|c| {
            c.project_revision != project_revision
                || c.global_revision != global_revision
                || c.graph != graph.generation
        }) {
            return Err(ReadError::StaleCursor);
        }
        let position = cursor.map_or_else(Position::default, |c| c.position);
        let (mut page, next) = read(graph, &position)?;
        if name != "doc.locate" && graph.projection().state != ProjectionState::Current {
            page.mark_gap(QaGap::ProjectionIncomplete);
        }
        page.more = next.as_ref().map(|_| true);
        page.cursor = next
            .map(|position| {
                structured::encode(
                    snap.ids,
                    name,
                    &structured::Cursor {
                        v: 1,
                        binding,
                        graph: graph.generation,
                        project_revision,
                        global_revision,
                        position,
                    },
                )
            })
            .transpose()
            .map_err(|_| ReadError::Usage)?;
        Ok(page)
    })
}

pub(super) fn still_available(snap: &Snapshot<'_>, row: &Proof) -> Result<bool, CommandError> {
    if let Some(epoch) = row.document_epoch.as_ref() {
        return Ok(ingest::location_document(snap.view, &row.object_id)
            .map_err(|e| fixed_error(DbError::Sql(e)))?
            .as_ref()
            == Some(epoch));
    }
    Ok(verified_windows(snap, row)?.is_some())
}

pub(super) fn verified_windows(
    snap: &Snapshot<'_>,
    row: &Proof,
) -> Result<Option<Vec<clairmap_contracts::location::LocateWindow>>, CommandError> {
    if let Some(revision) = row.data_revision
        && revision
            != audit::qa_data_revision(snap.view).map_err(|e| fixed_error(DbError::Sql(e)))?
    {
        return Ok(None);
    }
    let Some(params) = row
        .location
        .as_ref()
        .and_then(DocLocateParams::from_location)
    else {
        return Ok(None);
    };
    if params.project.as_deref() != Some(snap.project) {
        return Ok(None);
    }
    if !row.row_locations.is_empty() {
        let mut windows = Vec::new();
        for anchor in &row.row_locations {
            let window = if row.source_type == QaSourceKind::SourceLocation {
                selected_window(snap, anchor)?
            } else {
                location::verified_block(snap.view, anchor, None).map_err(read_error)?
            };
            let Some(window) = window else {
                return Ok(None);
            };
            windows.push(window);
        }
        return Ok(Some(windows));
    }
    if row.mention.is_none()
        && let Some(anchor @ SourceLocation::Block { .. }) = row.location.as_ref()
    {
        return location::verified_block(snap.view, anchor, None)
            .map(|window| window.map(|window| vec![window]))
            .map_err(read_error);
    }
    graph::with_snapshot(snap.view, snap.global, |graph| {
        let (result, _) = at(snap, graph, &params, &Position::default())?;
        let Some(result) = result.filter(|out| out.state == LocateState::Exact) else {
            return Ok(None);
        };
        let Some(proof) = &row.mention else {
            return Ok(Some(result.windows));
        };
        let mention_params = DocLocateParams {
            document: params.document,
            mention: Some(proof.id.clone()),
            expect_mention_hlc: Some(format!(
                "{}:{}",
                proof.revision.hlc.wall_ms, proof.revision.hlc.counter
            )),
            expect_mention_by: Some(proof.revision.client_id.clone()),
            ..DocLocateParams::default()
        };
        let (mention, _) = at(snap, graph, &mention_params, &Position::default())?;
        let valid = mention.is_some_and(|mention| {
            mention.state == LocateState::Exact
                && mention
                    .mentions
                    .iter()
                    .any(|m| m.mention_id == proof.id && m.payload_revision == proof.revision)
                && match row.source_type {
                    QaSourceKind::Entity => {
                        mention.entities.iter().any(|item| item.id == row.object_id)
                    }
                    QaSourceKind::Relation => mention
                        .relations
                        .iter()
                        .any(|item| item.id == row.object_id),
                    _ => true,
                }
        });
        Ok(valid.then_some(result.windows))
    })
    .map_err(read_error)
}

fn selected_window(
    snap: &Snapshot<'_>,
    anchor: &SourceLocation,
) -> Result<Option<LocateWindow>, CommandError> {
    let SourceLocation::Block {
        project_id,
        doc_epoch: Some(_),
        range: Some(range),
        ..
    } = anchor
    else {
        return Ok(None);
    };
    if project_id != snap.project || range.start >= range.end {
        return Ok(None);
    }
    let Some(mut window) = location::verified_block(snap.view, anchor, None).map_err(read_error)?
    else {
        return Ok(None);
    };
    let excerpt = &mut window.excerpt;
    let Some(text) = excerpt
        .text
        .get(range.start - excerpt.start..range.end - excerpt.start)
    else {
        return Ok(None);
    };
    excerpt.text = text.to_owned();
    excerpt.cut_before |= excerpt.start < range.start;
    excerpt.cut_after |= excerpt.end > range.end;
    excerpt.start = range.start;
    excerpt.end = range.end;
    Ok(Some(window))
}

pub(super) fn about(
    snap: &Snapshot<'_>,
    about: &QaAbout,
) -> Result<Option<PreparedAbout>, CommandError> {
    let mut selected_text = None;
    let mut notices = Vec::new();
    let proof = match about {
        QaAbout::Document { id } => {
            check_id(id, "doc_")?;
            ingest::location_document(snap.view, id)
                .map_err(|e| fixed_error(DbError::Sql(e)))?
                .map(|epoch| Proof {
                    source_type: QaSourceKind::Document,
                    object_id: id.clone(),
                    location: None,
                    row_locations: Vec::new(),
                    mention: None,
                    document_epoch: Some(epoch),
                    data_revision: None,
                })
        }
        QaAbout::Mention { id } => {
            check_id(id, "men_")?;
            let Some(mention) = crate::modules::extract::mention_detail(snap.view, id, false)
                .map_err(|e| fixed_error(DbError::Sql(e)))?
            else {
                return Ok(None);
            };
            if mention.retired {
                return Ok(None);
            }
            let page = locate(
                snap,
                json!({"document":mention.mention.document_id,"mention":id,"limit":1}),
            )?;
            page.rows.first().map(Evidence::proof)
        }
        QaAbout::Entity { id } => {
            let page = entity(snap, json!({"id":id,"limit":1}))?;
            notices = page.notices;
            page.rows.first().map(Evidence::proof)
        }
        QaAbout::Relation { id } => {
            let page = relation(snap, json!({"id":id,"limit":1}))?;
            page.rows.first().map(Evidence::proof)
        }
        QaAbout::SourceLocation { location } => {
            let Some(params) = DocLocateParams::from_location(location) else {
                return Ok(None);
            };
            if params.project.as_deref() != Some(snap.project) {
                return Ok(None);
            }
            let mut proof = Proof {
                row_locations: Vec::new(),
                source_type: QaSourceKind::SourceLocation,
                object_id: params.document,
                location: Some((**location).clone()),
                mention: None,
                document_epoch: None,
                data_revision: None,
            };
            if let SourceLocation::Block {
                range: Some(range), ..
            } = location.as_ref()
            {
                if range.end - range.start > SELECTION_MAX_BYTES {
                    return Err(CommandError::usage("问答选区最多 1024 个 UTF-8 字节"));
                }
                // 区间复核使用授权快照中的原字段。只向模型交付选区，窗口上下文不随之出机。
                let Some(window) = selected_window(snap, location)? else {
                    return Ok(None);
                };
                selected_text = Some(window.excerpt.text);
                proof.location = Some(window.location);
                Some(proof)
            } else {
                still_available(snap, &proof)?.then_some(proof)
            }
        }
        QaAbout::SourceLocations { locations } => {
            if !(1..=SELECTION_MAX_LOCATIONS).contains(&locations.len()) {
                return Err(CommandError::usage("问答选区需要 1 至 24 个位置"));
            }
            let mut bytes = 0usize;
            let mut anchors = Vec::with_capacity(locations.len());
            let mut pieces = Vec::with_capacity(locations.len());
            for anchor in locations {
                let SourceLocation::Block {
                    range: Some(range), ..
                } = anchor
                else {
                    return Ok(None);
                };
                let Some(len) = range.end.checked_sub(range.start) else {
                    return Ok(None);
                };
                bytes = bytes.saturating_add(len);
                if bytes > SELECTION_MAX_BYTES {
                    return Err(CommandError::usage("问答选区合计最多 1024 个 UTF-8 字节"));
                }
                let Some(window) = selected_window(snap, anchor)? else {
                    return Ok(None);
                };
                anchors.push(window.location);
                pieces.push(window.excerpt.text);
            }
            let primary = &anchors[0];
            let Some(params) = DocLocateParams::from_location(primary) else {
                return Ok(None);
            };
            selected_text = Some(pieces.join("\t"));
            Some(Proof {
                source_type: QaSourceKind::SourceLocation,
                object_id: params.document,
                location: Some(primary.clone()),
                row_locations: anchors,
                mention: None,
                document_epoch: None,
                data_revision: None,
            })
        }
    };
    Ok(proof.map(|proof| PreparedAbout {
        proof,
        notices,
        selected_text,
    }))
}
