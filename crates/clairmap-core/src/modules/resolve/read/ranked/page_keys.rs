//! 先按短键取页，再从原快照核对详情及可见证据。

use std::collections::{HashMap, HashSet};

use clairmap_contracts::ontology::Status;

use super::*;
use crate::infra::db::Param;

const ELIGIBILITY: &str = "
    e.id=e.canonical_id AND e.deleted=0 AND e.state<>'rejected'
    AND e.entity_type IN (SELECT value FROM json_each(?1))
    AND (?2 IS NULL OR e.state=?2)
    AND (?3 IS NULL OR e.confidence>=?3) AND (?4 IS NULL OR e.confidence<?4)
";
const KEYWORD_MEMBERSHIP: &str = "(?5 IS NULL OR e.id IN (SELECT value FROM json_each(?5)))";
// 计入 36 字节 ID 的字符串、哈希槽与扩容、以及序列化后的 UTF-8 缓冲。
const MAX_KEYWORD_IDS: usize = MAX_RANK_BYTES / 256;

#[cfg(test)]
thread_local! {
    static KEYWORD_ID_LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_KEYWORD_IDS) };
}

pub(super) fn supports(filter: &EntityFilter<'_>) -> bool {
    !filter.include_retired
        && filter.evidence.documents.is_empty()
        && filter.evidence.root_document.is_none()
        && filter.evidence.source.is_none()
        && matches!(filter.evidence.time, super::super::TimeRange::Any)
        && filter.state != Some(Status::Rejected)
}

fn json<T: serde::Serialize>(value: &T) -> Result<String, SqlError> {
    serde_json::to_string(value).map_err(|_| SqlError::row_shape(0))
}

struct Args {
    types: String,
    state: Option<String>,
    low: Option<f64>,
    high: Option<f64>,
}

fn midpoint(value: f32) -> f64 {
    (f64::from(value) + f64::from(f32::from_bits(value.to_bits() - 1))) / 2.0
}

impl Args {
    fn new(filter: &EntityFilter<'_>) -> Result<Self, SqlError> {
        let types = filter
            .entity_type
            .as_ref()
            .map_or(filter.types, std::slice::from_ref);
        let eligible_types = super::super::EntityType::ALL
            .into_iter()
            .filter(|kind| {
                kind.phase() == OntologyPhase::M1 && (types.is_empty() || types.contains(kind))
            })
            .collect::<Vec<_>>();
        // 0.50 的中点舍入到上界，0.80 的中点舍入到前一个 f32。
        let high = f64::from_bits(midpoint(0.80).to_bits() + 1);
        let (low, high) = match filter.band {
            None => (None, None),
            Some(ConfidenceBand::Low) => (None, Some(midpoint(0.50))),
            Some(ConfidenceBand::Medium) => (Some(midpoint(0.50)), Some(high)),
            Some(ConfidenceBand::High) => (Some(high), None),
        };
        Ok(Self {
            types: json(&eligible_types)?,
            state: filter.state.as_ref().and_then(enum_text),
            low,
            high,
        })
    }
}

fn candidate_params(args: &Args) -> [Param<'_>; 4] {
    [
        args.types.as_str().into(),
        args.state.as_deref().into(),
        args.low.map_or(Param::Absent, Param::Real),
        args.high.map_or(Param::Absent, Param::Real),
    ]
}

fn matching_ids(snap: &Snapshot<'_, '_>, args: &Args, query: &str) -> ReadResult<Option<String>> {
    #[cfg(test)]
    let limit = KEYWORD_ID_LIMIT.get();
    #[cfg(not(test))]
    let limit = MAX_KEYWORD_IDS;
    let mut passing = HashSet::new();
    let mut over_budget = false;
    // 一次扫描检查名单标签与归并成员的规范值。排名时仍筛选规范实体。
    snap.view.for_each(
        "SELECT canonical_id,CASE WHEN id=canonical_id THEN label ELSE '' END,coalesce(normalized,'')
         FROM ers_entity NOT INDEXED WHERE deleted=0 AND (
           (id<>canonical_id AND normalized IS NOT NULL) OR
           (id=canonical_id AND state<>'rejected'
            AND entity_type IN (SELECT value FROM json_each(?1))
            AND (?2 IS NULL OR state=?2)
            AND (?3 IS NULL OR confidence>=?3) AND (?4 IS NULL OR confidence<?4))
         )",
        &candidate_params(args),
        |row| {
            if contains_folded(row.get_str(1)?, query) || contains_folded(row.get_str(2)?, query) {
                let id = row.get_str(0)?;
                if !full_id(id, "ent_") {
                    return Err(SqlError::row_shape(0));
                }
                if !passing.contains(id) {
                    if passing.len() == limit {
                        over_budget = true;
                        return Ok(false);
                    }
                    passing.insert(id.to_owned());
                }
            }
            Ok(true)
        },
    )?;
    if over_budget {
        return Ok(None);
    }
    // SQL 只用这个数组检验成员资格，顺序不参与排序或游标。
    Ok(Some(json(&passing)?))
}

fn contains_folded(value: &str, query: &str) -> bool {
    if value
        .bytes()
        .all(|byte| byte.is_ascii() && !byte.is_ascii_uppercase())
    {
        value.contains(query)
    } else {
        fold(value).contains(query)
    }
}

const LIVE_NODES: &str = "
live_nodes AS MATERIALIZED (
    SELECT id,entity_type,state,confidence FROM ers_entity INDEXED BY ers_entity_page_keys
    WHERE id=canonical_id AND deleted=0 AND state<>'rejected'
      AND entity_type IN (SELECT value FROM json_each(?10))
), chosen AS MATERIALIZED (
    SELECT id FROM live_nodes
    WHERE entity_type IN (SELECT value FROM json_each(?1))
      AND (?2 IS NULL OR state=?2)
      AND (?3 IS NULL OR confidence>=?3) AND (?4 IS NULL OR confidence<?4)
      AND (?5 IS NULL OR id IN (SELECT value FROM json_each(?5)))
)";
const UNFILTERED_NODES: &str = "
live_nodes AS MATERIALIZED (
    SELECT id FROM ers_entity INDEXED BY ers_entity_page_keys
    WHERE id=canonical_id AND deleted=0 AND state<>'rejected'
      AND entity_type IN (SELECT value FROM json_each(?10))
)";

const CONFIDENCE: &str = "
metric AS NOT MATERIALIZED (
    SELECT id,confidence key FROM eligible
    WHERE ?5 IS NULL OR id IN (SELECT value FROM json_each(?5))
), anchor AS MATERIALIZED (SELECT confidence key FROM ers_entity WHERE id=?6)";

const EVIDENCE: &str = "
metric AS NOT MATERIALIZED (
    SELECT effective_entity_id id,count(*) key FROM ers_entity_mention NOT INDEXED
    WHERE deleted=0 AND effective_entity_id IN (
        SELECT id FROM eligible WHERE ?5 IS NULL OR id IN (SELECT value FROM json_each(?5))
    ) GROUP BY effective_entity_id
), anchor AS MATERIALIZED (
    SELECT count(*) key FROM ers_entity_mention INDEXED BY ers_entity_mention_effective
    WHERE effective_entity_id=?6 AND deleted=0
)";

struct Keys<'a> {
    args: Args,
    sort: EntitySort,
    keyword: Option<String>,
    unfiltered: bool,
    can_use_zero_prefix: bool,
    // 校正只用于本次快照，既不写库，也不跨页留存。
    corrections: Option<&'a str>,
}

impl Keys<'_> {
    fn candidates(
        &self,
        snap: &Snapshot<'_, '_>,
        after: &str,
        limit: u32,
    ) -> ReadResult<Vec<Candidate>> {
        let mut params = candidate_params(&self.args).to_vec();
        params.push(self.keyword.as_deref().into());
        if !after.is_empty() {
            params.push(after.into());
            let support = if matches!(self.sort, EvidenceAsc | EvidenceDesc) {
                "AND EXISTS (SELECT 1 FROM ers_entity_mention s INDEXED BY ers_entity_mention_effective
                             WHERE s.effective_entity_id=e.id AND s.deleted=0)"
            } else {
                ""
            };
            let eligible = snap.view.query_i64(
                &format!(
                    "SELECT EXISTS (SELECT 1 FROM ers_entity e WHERE e.id=?6
                    AND {ELIGIBILITY} AND {KEYWORD_MEMBERSHIP} {support})"
                ),
                &params,
            )?;
            params.pop();
            if eligible == 0 {
                return Err(ReadError::StaleCursor);
            }
        }
        if matches!(self.sort, ValueAsc | ValueDesc) {
            return values(snap, self.sort, after, limit, &params);
        }
        params.extend([Param::Text(after), Param::Int(i64::from(limit))]);
        let degree = matches!(self.sort, DegreeAsc | DegreeDesc);
        let confidence = matches!(self.sort, ConfidenceAsc | ConfidenceDesc);
        let entity_types = json(
            &super::super::EntityType::ALL
                .into_iter()
                .filter(|kind| kind.phase() == OntologyPhase::M1)
                .collect::<Vec<_>>(),
        )?;
        let (symmetric, relation_types, eligible);
        let (keys, metric) = if degree {
            (symmetric, relation_types) = graph::degree_page_types()?;
            params.extend([
                Param::Text(&symmetric),
                Param::Text(&relation_types),
                Param::Text(&entity_types),
            ]);
            if self.can_use_zero_prefix && self.sort == DegreeAsc && self.keyword.is_some() {
                let zeros = graph::degree_page_metric(graph::DegreePagePlan::KeywordZeros);
                let sql =
                    format!("WITH {LIVE_NODES}, {zeros} SELECT id FROM zero_page ORDER BY id");
                let rows = snap.view.query_all(&sql, &params, |row| {
                    Ok(Candidate {
                        id: row.get_text(0)?,
                        key: Key::Metric(0),
                    })
                })?;
                if rows.len() == limit as usize {
                    return Ok(rows);
                }
            }
            let plan = match (
                self.corrections,
                self.keyword.is_some(),
                self.sort,
                self.unfiltered,
            ) {
                (Some(corrections), _, _, _) => {
                    params.push(corrections.into());
                    graph::DegreePagePlan::Corrected
                }
                (_, true, _, _) => graph::DegreePagePlan::Keyword,
                (_, false, DegreeAsc, _) => graph::DegreePagePlan::Ascending,
                (_, false, DegreeDesc, true) => graph::DegreePagePlan::Descending,
                _ => graph::DegreePagePlan::General,
            };
            let keys = if matches!(plan, graph::DegreePagePlan::Descending) {
                UNFILTERED_NODES
            } else {
                LIVE_NODES
            };
            (keys, graph::degree_page_metric(plan))
        } else {
            eligible = format!(
                "eligible AS (SELECT e.id,e.confidence FROM ers_entity e
                 INDEXED BY ers_entity_page_keys WHERE {ELIGIBILITY})"
            );
            (
                eligible.as_str(),
                if confidence { CONFIDENCE } else { EVIDENCE },
            )
        };
        let (direction, comparison) = if descending(Some(self.sort)) {
            ("DESC", "<")
        } else {
            ("ASC", ">")
        };
        let sql = format!(
            "WITH {keys}, {metric}
             SELECT id,key FROM metric
             WHERE (?6='' OR key {comparison} (SELECT key FROM anchor)
                    OR (key=(SELECT key FROM anchor) AND id>?6))
             ORDER BY key {direction},id ASC LIMIT ?7"
        );
        Ok(snap.view.query_all(&sql, &params, |row| {
            let key = if confidence {
                u64::from((row.get_f64(1)? as f32 + 0.0).to_bits())
            } else {
                u64::try_from(row.get_i64(1)?).map_err(|_| SqlError::row_shape(1))?
            };
            Ok(Candidate {
                id: row.get_text(0)?,
                key: Key::Metric(key),
            })
        })?)
    }
}

fn values(
    snap: &Snapshot<'_, '_>,
    sort: EntitySort,
    after: &str,
    limit: u32,
    params: &[Param<'_>],
) -> ReadResult<Vec<Candidate>> {
    let reversed = sort == ValueDesc;
    let anchor = if after.is_empty() {
        None
    } else {
        Some(
            snap.view
                .query_opt(
                    "SELECT label FROM ers_entity WHERE id=?1",
                    &[after.into()],
                    |row| Ok(fold(row.get_str(0)?)),
                )?
                .ok_or(ReadError::StaleCursor)?,
        )
    };
    // 只取一列标签和 ID，保留 Rust 的全角与 Unicode 折叠口径。
    let sql = format!(
        "SELECT e.id,e.label FROM ers_entity e NOT INDEXED WHERE {ELIGIBILITY} AND {KEYWORD_MEMBERSHIP}"
    );
    let limit = limit as usize;
    let mut candidates = Vec::new();
    let mut bytes = 0;
    let mut over_budget = false;
    let trim = |rows: &mut Vec<Candidate>| {
        if rows.len() > limit {
            rows.select_nth_unstable_by(limit, |a, b| compare_candidates(a, b, reversed));
            rows.truncate(limit);
        }
    };
    let row_bytes = |row: &Candidate| {
        size_of::<Candidate>()
            + row.id.len()
            + match &row.key {
                Key::Value(label) => label.capacity(),
                _ => 0,
            }
    };
    snap.view.for_each(&sql, params, |row| {
        let label = fold(row.get_str(1)?);
        let id = row.get_str(0)?;
        if anchor.as_ref().is_none_or(|key| {
            (if reversed {
                key.cmp(&label)
            } else {
                label.cmp(key)
            })
            .then_with(|| id.cmp(after))
            .is_gt()
        }) {
            let row = Candidate {
                id: id.to_owned(),
                key: Key::Value(label),
            };
            let weight = row_bytes(&row);
            if candidates.len() >= 2 * limit || bytes + weight > MAX_RANK_BYTES {
                trim(&mut candidates);
                bytes = candidates.iter().map(row_bytes).sum();
            }
            if bytes + weight > MAX_RANK_BYTES {
                over_budget = true;
                return Ok(false);
            }
            bytes += weight;
            candidates.push(row);
        }
        Ok(true)
    })?;
    if over_budget {
        return Err(ReadError::Budget);
    }
    trim(&mut candidates);
    sort_candidates(&mut candidates, Some(sort));
    Ok(candidates)
}

/// 关键字集合装不下时保留同一个游标，让原排序路径分批读候选。
pub(super) fn page(
    snap: &Snapshot<'_, '_>,
    filter: &EntityFilter<'_>,
    ranking: &EntityRanking<'_>,
    sort: EntitySort,
    start: &Position,
    limit: u32,
    related: bool,
) -> ReadResult<Option<(Page<EntitySummary>, bool)>> {
    let mut after = match start.key.as_slice() {
        [] if start.segment == 0 => String::new(),
        [id] if start.segment == 0 && full_id(id, "ent_") => id.clone(),
        _ => return Err(ReadError::Usage),
    };
    snap.check_budget()?;
    let args = Args::new(filter)?;
    let keyword = if let Some(query) = ranking.query {
        let Some(ids) = matching_ids(snap, &args, query)? else {
            return Ok(None);
        };
        Some(ids)
    } else {
        None
    };
    let by_degree = matches!(sort, DegreeAsc | DegreeDesc);
    let corrections = if by_degree {
        graph::corrected_page_degrees(snap)?
    } else {
        None
    };
    // 先读同一快照的待办，避免预算耗尽返回部分页后再次执行 SQL。
    let order_may_differ =
        (by_degree && corrections.is_none()) || graph::ranked_page_may_be_stale(snap)?;
    let used_published_only = by_degree && snap.current_supports();
    let corrections = corrections
        .as_ref()
        .filter(|counts| !counts.is_empty())
        .map(json)
        .transpose()?;
    let keys = Keys {
        args,
        sort,
        keyword,
        unfiltered: filter.entity_type.is_none()
            && filter.types.is_empty()
            && filter.band.is_none()
            && filter.state.is_none(),
        corrections: corrections.as_deref(),
        can_use_zero_prefix: used_published_only,
    };

    // 允许短键补位。证据失效、合并后的规范值不唯一时，前 50 个键未必填得满一页。
    let capacity = (limit + 80).max(128);
    let mut prepared = HashMap::new();
    let mut rows = Vec::new().into_iter();
    let mut at_end = false;
    let next = std::iter::from_fn(|| {
        let mut load = || -> ReadResult<_> {
            if rows.len() == 0 && !at_end {
                let new_rows = keys.candidates(snap, &after, capacity)?;
                at_end = new_rows.len() < capacity as usize;
                if let Some(last) = new_rows.last() {
                    after.clone_from(&last.id);
                }
                let ids = new_rows
                    .iter()
                    .take((limit as usize + 1).min(64))
                    .map(|row| row.id.as_str())
                    .collect::<Vec<_>>();
                prepared.clear();
                if !ids.is_empty() {
                    for (basis, supports) in
                        store::live_endpoint_inputs(snap.view, &ids)?.unwrap_or_default()
                    {
                        let id = basis.member.id.clone();
                        let item = super::super::evidence_summary(
                            snap,
                            &basis,
                            &supports,
                            &filter.evidence,
                            false,
                        )?
                        .map(|(count, retired, in_document)| {
                            let mut item =
                                super::super::make_summary(snap, &basis, count, retired)?;
                            item.in_document = in_document;
                            Ok::<_, ReadError>(item)
                        })
                        .transpose()?
                        .filter(|item| matches_item(ranking.query, item));
                        prepared.insert(id, item);
                    }
                }
                rows = new_rows.into_iter();
            }
            Ok(rows.next().map(|row: Candidate| {
                let item = prepared.remove(&row.id);
                (row, item)
            }))
        };
        load().transpose()
    });
    // 取页和取详情共用一个迭代器状态。键批尚未用完时，不重跑排名查询。
    let mut enriched = 0;
    let mut mismatches = HashSet::new();
    let page = collect_page(
        snap,
        next,
        limit,
        |row| {
            let (row, item) = row?;
            let mut item = match item {
                Some(item) => item,
                None => {
                    let basis =
                        store::basis(snap.view, &row.id)?.ok_or_else(|| SqlError::row_shape(0))?;
                    summarize(snap, &basis, &filter.evidence, false)?
                        .filter(|item| matches_item(ranking.query, item))
                }
            };
            if let Some(item) = &mut item
                && enriched < limit
            {
                graph::enrich_entity_list(snap, item, related)?;
                enriched += 1;
                let count = match sort {
                    DegreeAsc | DegreeDesc => item.degree,
                    EvidenceAsc | EvidenceDesc => Some(item.evidence_count),
                    _ => None,
                };
                if let (Some(checked), Key::Metric(key)) = (count, row.key)
                    && checked != key
                {
                    mismatches.insert(item.id.clone());
                }
            }
            Ok((Position::new(0, vec![row.id]), item))
        },
        start,
        false,
    )?;
    let order_may_differ = order_may_differ
        || !snap.current_supports()
        || page.items.iter().any(|item| mismatches.contains(&item.id));
    Ok(Some((page, order_may_differ)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ingest::test_support::write_tx;
    use crate::modules::project;
    use crate::modules::resolve::seed_named_peer;
    use crate::runtime::test_support::Env;
    use clairmap_contracts::ontology::EntityType;

    #[test]
    fn ers_002_keyword_limit_falls_back_and_preserves_the_position() {
        let env = Env::new();
        let engine = env.engine();
        let sample = graph::sample_graph_command(&engine, "neighbors");
        let runtime = engine.runtime().unwrap();
        let session =
            project::open_session_for_write(&runtime.project_env(), &runtime.default_project_id)
                .unwrap();
        let filter = EntityFilter {
            types: &[EntityType::Ip],
            ..Default::default()
        };
        let query = "198.51.100.2";
        let ranking = || EntityRanking {
            query: Some(query),
            sort: Some(ValueAsc),
        };
        let read = |position: &Position, reference: bool, use_keys: bool| {
            runtime
                .global
                .read(|global| {
                    Ok(session.db.read(|view| {
                        Ok(graph::with_page_budget(view, global, None, |snap| {
                            assert_eq!(
                                matching_ids(snap, &Args::new(&filter)?, query)?.is_some(),
                                use_keys
                            );
                            if reference {
                                ranked_entity_page_reference(
                                    snap,
                                    &filter,
                                    ranking(),
                                    position,
                                    1,
                                    |item| graph::enrich_entity_list(snap, item, false),
                                )
                            } else {
                                ranked_entity_page(snap, &filter, ranking(), position, 1, false)
                                    .map(|(page, _)| page)
                            }
                        }))
                    }))
                })
                .unwrap()
                .unwrap()
                .unwrap()
        };

        let previous_limit = KEYWORD_ID_LIMIT.replace(2);
        let start = Position::default();
        let first = read(&start, false, true);
        assert_eq!(first.items.len(), 1);
        let anchor = first.next.unwrap();
        let added = "ent_ffffffffffffffffffffffffffffffff";
        // 模拟下一快照的命中数增长，同时保留排序锚点。
        write_tx(&session, |tx| {
            seed_named_peer(
                tx,
                sample["entity"][1].as_str().unwrap(),
                added,
                "ip",
                "198.51.100.29",
                Some("198.51.100.29"),
            )
        });

        let mut position = start;
        let mut delivered = Vec::new();
        for index in 0..3 {
            let old = read(&position, true, false);
            let new = read(&position, false, false);
            assert!(new.items == old.items && new.next == old.next);
            assert_eq!(new.items.len(), 1);
            if index == 0 {
                assert!(new.items == first.items && new.next.as_ref() == Some(&anchor));
            }
            delivered.push(new.items[0].id.clone());
            if index < 2 {
                position = new.next.unwrap();
            } else {
                assert!(new.next.is_none());
            }
        }
        assert_eq!(delivered.iter().collect::<HashSet<_>>().len(), 3);
        assert_eq!(delivered.last().unwrap(), added);
        KEYWORD_ID_LIMIT.set(previous_limit);
    }

    #[test]
    fn ers_002_keyword_zero_prefix_can_continue_to_connected_entities() {
        let env = Env::new();
        let engine = env.engine();
        let sample = graph::sample_graph_command(&engine, "neighbors");
        let runtime = engine.runtime().unwrap();
        let db =
            project::open_project_for_read(&runtime.project_env(), &runtime.default_project_id)
                .unwrap();
        let zero = sample["entity"][1].as_str().unwrap();
        let connected = sample["entity"][0].as_str().unwrap();
        runtime.global.read(|global| {
            Ok(db.read(|view| {
                Ok(graph::with_snapshot(view, global, |snap| {
                    assert!(snap.current_supports());
                    let args = Args::new(&EntityFilter {
                        types: &[EntityType::Ip],
                        ..Default::default()
                    })?;
                    let keyword = matching_ids(snap, &args, "198.51.100.2")?;
                    assert!(keyword.is_some());
                    let keys = Keys {
                        args,
                        sort: DegreeAsc,
                        keyword,
                        unfiltered: false,
                        can_use_zero_prefix: true,
                        corrections: None,
                    };
                    let first = keys.candidates(snap, "", 1)?;
                    assert!(matches!(&first[..], [row] if row.id == zero && row.key == Key::Metric(0)));
                    let next = keys.candidates(snap, zero, 1)?;
                    assert!(matches!(&next[..], [row] if row.id == connected
                        && matches!(row.key, Key::Metric(count) if count > 0)));
                    assert!(keys.candidates(snap, connected, 1)?.is_empty());
                    assert!(matches!(
                        keys.candidates(snap, "ent_ffffffffffffffffffffffffffffffff", 1),
                        Err(ReadError::StaleCursor)
                    ));
                    Ok(())
                }))
            }))
        }).unwrap().unwrap().unwrap();
    }
}
