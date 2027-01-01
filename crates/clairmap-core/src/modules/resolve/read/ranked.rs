//! 实体值匹配和排序使用同一只读快照。游标只记最后经过的实体 ID。

use clairmap_contracts::entity::EntitySort::{self, *};
use clairmap_contracts::extract_cmd::ConfidenceBand;

use super::{
    EntityFilter, EntitySummary, OntologyPhase, Page, Position, ReadError, ReadResult, Snapshot,
    SqlError, collect_page, enum_text, full_id, store, summarize, summary_evidence,
};
use crate::modules::graph;

mod page_keys;

const BATCH: u32 = 512;
const MAX_RANK_BYTES: usize = 64 * 1024 * 1024;

pub(crate) fn fold(text: &str) -> String {
    text.chars()
        .map(clairmap_rules::canon::fold_fullwidth_ascii)
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) struct EntityRanking<'a> {
    pub(crate) query: Option<&'a str>,
    pub(crate) sort: Option<EntitySort>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Id,
    Value(String),
    Metric(u64),
}

struct Candidate {
    id: String,
    key: Key,
}

fn descending(sort: Option<EntitySort>) -> bool {
    matches!(
        sort,
        Some(EvidenceDesc | ValueDesc | ConfidenceDesc | DegreeDesc)
    )
}

fn compare_candidates(a: &Candidate, b: &Candidate, reversed: bool) -> std::cmp::Ordering {
    (if reversed {
        b.key.cmp(&a.key)
    } else {
        a.key.cmp(&b.key)
    })
    .then_with(|| a.id.cmp(&b.id))
}

fn sort_candidates(rows: &mut [Candidate], sort: Option<EntitySort>) {
    rows.sort_unstable_by(|a, b| compare_candidates(a, b, descending(sort)));
}

fn matches_item(query: Option<&str>, item: &EntitySummary) -> bool {
    query.is_none_or(|query| {
        fold(&item.label).contains(query)
            || item
                .normalized
                .as_deref()
                .is_some_and(|value| fold(value).contains(query))
    })
}

#[cfg(test)]
thread_local! {
    static USE_REFERENCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn with_reference_entity_rank<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            USE_REFERENCE.set(self.0);
        }
    }
    let _restore = Restore(USE_REFERENCE.replace(true));
    f()
}

pub(crate) fn ranked_entity_page(
    snap: &Snapshot<'_, '_>,
    filter: &EntityFilter<'_>,
    ranking: EntityRanking<'_>,
    start: &Position,
    limit: u32,
    related: bool,
) -> ReadResult<(Page<EntitySummary>, bool)> {
    filter.evidence.validate()?;
    let limit = if ranking.sort.is_some() {
        limit.min(64)
    } else {
        limit
    };
    #[cfg(test)]
    let fast_path = !USE_REFERENCE.get();
    #[cfg(not(test))]
    let fast_path = true;
    if let Some(sort) = ranking.sort
        && fast_path
        && page_keys::supports(filter)
        && let Some(page) = page_keys::page(snap, filter, &ranking, sort, start, limit, related)?
    {
        return Ok(page);
    }
    let ranked = ranking.sort.is_some();
    let order_may_differ = ranked && graph::ranked_page_may_be_stale(snap)?;
    let page = ranked_entity_page_reference(snap, filter, ranking, start, limit, |item| {
        graph::enrich_entity_list(snap, item, related)
    })?;
    Ok((
        page,
        order_may_differ || (ranked && !snap.current_supports()),
    ))
}

pub(crate) fn ranked_entity_page_reference(
    snap: &Snapshot<'_, '_>,
    filter: &EntityFilter<'_>,
    ranking: EntityRanking<'_>,
    start: &Position,
    limit: u32,
    mut enrich: impl FnMut(&mut EntitySummary) -> ReadResult<()>,
) -> ReadResult<Page<EntitySummary>> {
    let state = filter.state.as_ref().and_then(enum_text);
    let types = filter
        .entity_type
        .as_ref()
        .map_or(filter.types, std::slice::from_ref);
    let sort = ranking.sort;
    let mut ranked = Vec::new();
    let mut after = String::new();
    let mut bytes = 0;
    loop {
        snap.check_budget()?;
        let rows = store::entities(
            snap.view,
            &after,
            types,
            state.as_deref(),
            filter.include_retired,
            filter.evidence.documents,
            BATCH,
        )?;
        if let Some(last) = rows.last() {
            after.clone_from(&last.member.id);
        }
        let tail = rows.len() < BATCH as usize;
        let mut pending = Vec::new();
        for basis in rows.into_iter().filter(|basis| {
            basis.member.entity_type.phase() == OntologyPhase::M1
                && filter
                    .band
                    .is_none_or(|band| band == ConfidenceBand::of(basis.confidence))
        }) {
            let label = if ranking.query.is_some() || matches!(sort, Some(ValueAsc | ValueDesc)) {
                fold(
                    basis
                        .member
                        .label
                        .as_deref()
                        .ok_or_else(|| SqlError::row_shape(5))?,
                )
            } else {
                String::new()
            };
            pending.push((basis, label));
        }
        if let Some(query) = ranking.query {
            let value_matches = |value: &str| fold(value).contains(query);
            let matches = |basis: &store::Basis, label: &str| {
                label.contains(query)
                    || basis
                        .member
                        .normalized
                        .as_deref()
                        .is_some_and(value_matches)
            };
            let missing: Vec<_> = pending
                .iter()
                .filter(|(basis, label)| !matches(basis, label))
                .map(|(basis, _)| basis.member.id.as_str())
                .collect();
            let alternate = if missing.is_empty() {
                Default::default()
            } else {
                store::matching_member_values(snap.view, &missing, value_matches)?
            };
            pending.retain(|(basis, label)| {
                matches(basis, label) || alternate.contains(&basis.member.id)
            });
        }
        let ids: Vec<_> = pending
            .iter()
            .map(|(basis, _)| basis.member.id.as_str())
            .collect();
        let counts = if !filter.include_retired && matches!(sort, Some(EvidenceAsc | EvidenceDesc))
        {
            store::ranking_support_counts(snap.view, &ids)?
        } else {
            Default::default()
        };
        let degrees = if matches!(sort, Some(DegreeAsc | DegreeDesc)) {
            // 关系数排序的候选只有固定大小的排序键和 ID；本批必定装不下时，先报预算。
            let batch_bytes: usize = ids.iter().map(|id| size_of::<Candidate>() + id.len()).sum();
            if batch_bytes > MAX_RANK_BYTES - bytes {
                return Err(ReadError::Budget);
            }
            graph::list_degrees(snap, &ids)?
        } else {
            Default::default()
        };
        for (basis, label) in pending {
            let id = &basis.member.id;
            let key = match sort {
                None => Key::Id,
                Some(ValueAsc | ValueDesc) => Key::Value(label),
                Some(ConfidenceAsc | ConfidenceDesc) => {
                    Key::Metric(u64::from((basis.confidence + 0.0).to_bits()))
                }
                Some(EvidenceAsc | EvidenceDesc) if !filter.include_retired => {
                    let count = *counts.get(id).ok_or_else(|| SqlError::row_shape(0))?;
                    if count == 0 {
                        continue;
                    }
                    Key::Metric(count)
                }
                Some(EvidenceAsc | EvidenceDesc) => {
                    // 历史支持的计数要以对应提及是否仍可读为准。
                    let Some((count, _, _)) =
                        summary_evidence(snap, &basis, &filter.evidence, filter.include_retired)?
                    else {
                        continue;
                    };
                    Key::Metric(count)
                }
                Some(DegreeAsc | DegreeDesc) => Key::Metric(degrees.get(id).copied().unwrap_or(0)),
            };
            bytes += size_of::<Candidate>()
                + id.len()
                + match &key {
                    Key::Value(value) => value.len(),
                    _ => 0,
                };
            if bytes > MAX_RANK_BYTES {
                return Err(ReadError::Budget);
            }
            ranked.push(Candidate {
                id: basis.member.id,
                key,
            });
        }
        if tail {
            break;
        }
    }
    sort_candidates(&mut ranked, sort);
    let offset = match start.key.as_slice() {
        [] if start.segment == 0 => 0,
        [id] if start.segment == 0 && full_id(id, "ent_") => {
            ranked
                .iter()
                .position(|row| row.id == *id)
                .ok_or(ReadError::StaleCursor)?
                + 1
        }
        _ => return Err(ReadError::Usage),
    };
    collect_page(
        snap,
        ranked.into_iter().skip(offset),
        limit,
        |row| {
            let basis = store::basis(snap.view, &row.id)?.ok_or_else(|| SqlError::row_shape(0))?;
            let mut item = summarize(snap, &basis, &filter.evidence, filter.include_retired)?
                .filter(|item| matches_item(ranking.query, item));
            if let Some(item) = &mut item {
                enrich(item)?;
            }
            Ok((Position::new(0, vec![row.id]), item))
        },
        start,
        false,
    )
}
