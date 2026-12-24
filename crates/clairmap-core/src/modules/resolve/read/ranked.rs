//! 实体值匹配和排序使用同一只读快照。游标只记最后经过的实体 ID。

use std::time::Duration;

use clairmap_contracts::entity::EntitySort::{self, *};
use clairmap_contracts::extract_cmd::ConfidenceBand;

use super::{
    EntityFilter, EntitySummary, OntologyPhase, Page, Position, ReadError, ReadResult, Snapshot,
    SqlError, collect_page, enum_text, full_id, store, summarize, summary_evidence,
};
use crate::modules::graph;

const BATCH: u32 = 512;
/// 逐个数关系时批小些，到时限能及时停。
const EXACT_BATCH: u32 = 128;
/// 首页逐个数关系最多数这么久，翻页时放宽一倍。
const RANK_TIME: Duration = Duration::from_secs(4);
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
    /// 相连关系数，与是不是准数。没数全的按估数排，不当成 0。
    Degree(u64, bool),
}

struct Candidate {
    id: String,
    key: Key,
}

pub(crate) fn ranked_entity_page(
    snap: &Snapshot<'_, '_>,
    filter: &EntityFilter<'_>,
    ranking: EntityRanking<'_>,
    start: &Position,
    limit: u32,
    mut enrich: impl FnMut(&mut EntitySummary) -> ReadResult<()>,
) -> ReadResult<Page<EntitySummary>> {
    filter.evidence.validate()?;
    let state = filter.state.as_ref().and_then(enum_text);
    let types = filter
        .entity_type
        .as_ref()
        .map_or(filter.types, std::slice::from_ref);
    let sort = ranking.sort;
    let mut ranked = Vec::new();
    let mut after = String::new();
    let mut bytes = 0;
    let by_degree = matches!(sort, Some(DegreeAsc | DegreeDesc));
    // 游标的段记着这一轮是不是按估数排的，翻页时照旧，不中途换排法。
    let rough = u8::from(by_degree) * start.segment;
    let mut exact = by_degree && rough == 0 && graph::degrees_rankable(snap)?;
    let time = if start.key.is_empty() {
        RANK_TIME
    } else {
        2 * RANK_TIME
    };
    loop {
        snap.check_budget()?;
        if exact && snap.ranking_exhausted(time) {
            // 前面几页是按实数排的，这次数不完就接不上：换了次序会漏行或重复，请从首页重来。
            if !start.key.is_empty() {
                return Err(ReadError::StaleCursor);
            }
            // 逐个数来不及了：从头按估数排，不把两种数混在一起比。
            exact = false;
            after.clear();
            ranked.clear();
            bytes = 0;
        }
        let batch = if exact { EXACT_BATCH } else { BATCH };
        let rows = store::entities(
            snap.view,
            &after,
            types,
            state.as_deref(),
            filter.include_retired,
            filter.evidence.documents,
            batch,
        )?;
        if let Some(last) = rows.last() {
            after.clone_from(&last.member.id);
        }
        let tail = rows.len() < batch as usize;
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
        let degrees = if exact {
            graph::list_degrees(snap, &ids)?
        } else {
            Default::default()
        };
        let rough = if by_degree {
            let missing: Vec<_> = ids
                .iter()
                .copied()
                .filter(|id| !degrees.contains_key(*id))
                .collect();
            graph::rough_degrees(snap, &missing)?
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
                    let Some(found) =
                        summary_evidence(snap, &basis, &filter.evidence, filter.include_retired)?
                    else {
                        continue;
                    };
                    Key::Metric(found.count)
                }
                Some(DegreeAsc | DegreeDesc) => match degrees.get(id) {
                    Some(count) => Key::Degree(*count, true),
                    None => {
                        let count = *rough.get(id).ok_or_else(|| SqlError::row_shape(0))?;
                        // 没数全的排在数得全的后面，不与它们混着比。
                        let least = if exact {
                            u64::from(snap.plain_edges())
                        } else {
                            0
                        };
                        Key::Degree(count.max(least), false)
                    }
                },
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
    let segment = u8::from(by_degree && !exact);
    snap.order_estimated.set(by_degree && !exact);
    let descending = matches!(
        sort,
        Some(EvidenceDesc | ValueDesc | ConfidenceDesc | DegreeDesc)
    );
    ranked.sort_unstable_by(|a, b| {
        let order = if descending {
            b.key.cmp(&a.key)
        } else {
            a.key.cmp(&b.key)
        };
        order.then_with(|| a.id.cmp(&b.id))
    });
    let offset = match start.key.as_slice() {
        [] if start.segment == 0 => 0,
        [id] if start.segment <= u8::from(by_degree) && full_id(id, "ent_") => {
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
                .filter(|item| {
                    ranking.query.is_none_or(|query| {
                        fold(&item.label).contains(query)
                            || item
                                .normalized
                                .as_deref()
                                .is_some_and(|value| fold(value).contains(query))
                    })
                });
            if let Some(item) = &mut item {
                if let Key::Degree(count, true) = row.key {
                    item.degree = Some(count);
                }
                enrich(item)?;
            }
            Ok((Position::new(segment, vec![row.id]), item))
        },
        start,
        false,
    )
}
