//! D154 关系查询：证据、端点与覆盖均在同一项目快照核对。

use clairmap_contracts::entity::ProjectionStatus;
use clairmap_contracts::ir::QualityFlag;
use clairmap_contracts::ontology::{AttributePair, OntologyPhase, RelationType, Status};
use clairmap_contracts::relation::{RelationEndpoint, RelationShow, RelationSummary};

use super::store::{self, Edge};
use crate::infra::db::{Query, SqlError, enum_text, hex_lower};
use crate::modules::resolve::{
    self, EvidenceFilter, MAX_SCAN, Page, Position, ReadError, ReadResult, Snapshot, collect_page,
    full_id, inspect_supports,
};
use crate::modules::{extract, parse};

/// 本机发布覆盖（初始空图的发布代次为 0）；实体和关系查询另核对所用证据的实时权威状态。
#[allow(dead_code, reason = "D154 读接口，由升级测试及 10b 消费")]
pub(crate) fn projection_status(view: &Query<'_>) -> Result<ProjectionStatus, SqlError> {
    store::coverage(view).map(|(_, status)| status)
}

/// 在同一个项目快照中连续调用 resolve/graph 查询；不允许缓存此上下文跨事务。
/// 全局快照只用于取当前规则集，不参与跨库 SQL。
pub(crate) fn with_snapshot<T>(
    view: &Query<'_>,
    global: &Query<'_>,
    f: impl FnOnce(&Snapshot<'_, '_>) -> ReadResult<T>,
) -> ReadResult<T> {
    let (generation, status) = store::coverage(view)?;
    // 有已发布的文档才装配规则。每次快照至多一次，不能把老指纹标 current。
    let current = std::cell::RefCell::new(None);
    let check = |doc: &str| {
        let Some((ir, fp, task)) = store::published_input(view, doc)? else {
            return Ok(None);
        };
        let mut current = current.borrow_mut();
        if current.is_none() {
            *current = Some(hex_lower(
                &extract::active_ruleset(global, Some(view))?
                    .ruleset
                    .fingerprint(),
            ));
        }
        if current.as_deref() != Some(fp.as_str())
            || parse::search_generation(view, doc)? != Some(ir)
        {
            return Ok(None);
        }
        let parsed = parse::detail_parts(view, doc, None, None)?.parse;
        if !parsed.is_some_and(|p| {
            p.generation == ir
                && p.state == "current"
                && p.omitted_blocks == 0
                && p.omitted_bytes == 0
                && !p.quality.contains(&QualityFlag::Truncated)
        }) {
            return Ok(None);
        }
        Ok(extract::complete_graph_input(view, doc, ir)?
            .filter(|(t, f)| t == &task && f == &fp)
            .map(|_| ir))
    };
    let check_location = |doc: &str| parse::search_generation(view, doc);
    f(&Snapshot::new(
        view,
        generation,
        status,
        &check,
        &check_location,
    ))
}

/// 10b 只接受本体声明的关系身份属性谓词；不把任意 SQL 片段或自由属性键透传。
pub(crate) struct IdentityPredicate<'a> {
    pub(crate) name: &'a str,
    pub(crate) value: &'a str,
}

#[derive(Default)]
pub(crate) struct RelationFilter<'a> {
    pub(crate) relation_type: Option<RelationType>,
    pub(crate) state: Option<Status>,
    pub(crate) include_retired: bool,
    pub(crate) evidence: EvidenceFilter<'a>,
    pub(crate) entity: Option<&'a str>,
    pub(crate) identity: &'a [IdentityPredicate<'a>],
}

fn valid_value(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256 && !value.contains(['=', '\0', '\n', '\r'])
}

fn attributes(edge: &Edge) -> ReadResult<Vec<AttributePair>> {
    let keys = edge.ty.identity_attributes();
    let mut seen = std::collections::BTreeSet::new();
    for a in &edge.identity {
        if !keys.contains(&a.name.as_str())
            || !valid_value(&a.value)
            || !seen.insert(a.name.as_str())
        {
            return Err(SqlError::row_shape(6).into());
        }
    }
    if edge
        .attributes
        .iter()
        .any(|a| keys.contains(&a.name.as_str()))
    {
        return Err(SqlError::row_shape(7).into());
    }
    let mut values = edge.identity.clone();
    values.extend(edge.attributes.iter().cloned());
    values.sort_by(|a, b| (&a.name, &a.value).cmp(&(&b.name, &b.value)));
    Ok(values)
}

fn summary(
    snap: &Snapshot<'_, '_>,
    edge: &Edge,
    filter: &EvidenceFilter<'_>,
    historical: bool,
) -> ReadResult<Option<RelationSummary>> {
    if edge.ty.phase() != OntologyPhase::M1 {
        return Ok(None);
    }
    let (matched, retired, evidence_count) = inspect_supports(
        snap,
        &store::supports(snap.view, &edge.id)?,
        filter,
        historical,
    )?;
    if !matched || evidence_count == 0 {
        return Ok(None);
    }
    let Some(from) = resolve::endpoint(snap, &edge.from_basis)? else {
        return Ok(None);
    };
    let Some(to) = resolve::endpoint(snap, &edge.to_basis)? else {
        return Ok(None);
    };
    if !edge.ty.allows(from.entity_type, to.entity_type) {
        return Err(SqlError::row_shape(1).into());
    }
    // D152：当前合并造成的自边不进邻接；保留历史。没有本体显式许可的自边也不进邻接。
    let retired = retired
        || edge.retired
        || from.retired
        || to.retired
        || from.id == to.id
        || edge.from.as_deref() != Some(from.id.as_str())
        || edge.to.as_deref() != Some(to.id.as_str())
        || from.state == Status::Rejected
        || to.state == Status::Rejected;
    if retired && !historical {
        return Ok(None);
    }
    attributes(edge)?;
    let endpoint = |e: clairmap_contracts::entity::EntitySummary| RelationEndpoint {
        id: e.id,
        entity_type: e.entity_type,
        label: e.label,
    };
    Ok(Some(RelationSummary {
        id: edge.id.clone(),
        relation_type: edge.ty,
        from: endpoint(from),
        to: endpoint(to),
        state: edge.state,
        sources: edge.sources.clone(),
        confidence: edge.confidence,
        evidence_count,
        retired,
    }))
}

pub(crate) fn relation_page(
    snap: &Snapshot<'_, '_>,
    filter: &RelationFilter<'_>,
    start: &Position,
    limit: u32,
) -> ReadResult<Page<RelationSummary>> {
    filter.evidence.validate()?;
    if filter.identity.len() > 8
        || filter.identity.iter().any(|p| {
            !valid_value(p.value)
                || !filter
                    .relation_type
                    .is_some_and(|t| t.identity_attributes().contains(&p.name))
        })
    {
        return Err(ReadError::Usage);
    }
    let entity = if let Some(id) = filter.entity {
        let Some(id) = resolve::canonical_id(snap, id)? else {
            return Ok(Page {
                items: Vec::new(),
                next: None,
            });
        };
        Some(id)
    } else {
        None
    };
    let ty = filter.relation_type.as_ref().and_then(enum_text);
    let state = filter.state.as_ref().and_then(enum_text);
    let mut rows = store::edges(
        snap.view,
        start.key.first().map_or("", String::as_str),
        ty.as_deref(),
        state.as_deref(),
        filter.include_retired,
        entity.as_deref(),
        filter.evidence.documents,
    )?;
    let more = rows.len() > MAX_SCAN as usize;
    rows.truncate(MAX_SCAN as usize);
    collect_page(
        rows,
        limit,
        |edge| {
            let key = Position::new(0, vec![edge.id.clone()]);
            if !filter.identity.iter().all(|p| {
                edge.identity
                    .iter()
                    .any(|a| a.name == p.name && a.value == p.value)
            }) {
                return Ok((key, None));
            }
            let summary = summary(snap, &edge, &filter.evidence, filter.include_retired)?;
            Ok((
                key,
                summary.filter(|s| {
                    entity
                        .as_ref()
                        .is_none_or(|id| id == &s.from.id || id == &s.to.id)
                }),
            ))
        },
        start,
        more,
    )
}

#[allow(dead_code, reason = "D154 读接口，10b 接续")]
pub(crate) fn incident_relations(
    snap: &Snapshot<'_, '_>,
    filter: &RelationFilter<'_>,
    start: &Position,
    limit: u32,
) -> ReadResult<Page<RelationSummary>> {
    if filter.entity.is_none() {
        return Err(ReadError::Usage);
    }
    relation_page(snap, filter, start, limit)
}

#[allow(dead_code, reason = "D154 读接口，10b 接续")]
pub(crate) fn relations_for_documents(
    snap: &Snapshot<'_, '_>,
    filter: &RelationFilter<'_>,
    start: &Position,
    limit: u32,
) -> ReadResult<Page<RelationSummary>> {
    if filter.evidence.documents.is_empty() {
        return Err(ReadError::Usage);
    }
    relation_page(snap, filter, start, limit)
}

pub(crate) fn relation_detail(
    snap: &Snapshot<'_, '_>,
    id: &str,
    start: &Position,
    limit: u32,
) -> ReadResult<Option<(RelationShow, Option<Position>)>> {
    if !full_id(id, "rel_") {
        return Err(ReadError::Usage);
    }
    let Some(edge) = store::by_id(snap.view, id)? else {
        return Ok(None);
    };
    let Some(relation) = summary(snap, &edge, &EvidenceFilter::default(), true)? else {
        return Ok(None);
    };
    let mut rows = store::evidence_page(snap.view, id, &start.key)?;
    let more = rows.len() > MAX_SCAN as usize;
    rows.truncate(MAX_SCAN as usize);
    let page = collect_page(
        rows,
        limit,
        |s| {
            let key = Position::new(
                0,
                vec![s.document.clone(), s.mention.clone(), s.role.clone()],
            );
            Ok((key, s.checked(snap)?))
        },
        start,
        more,
    )?;
    Ok(Some((
        RelationShow {
            relation,
            attributes: attributes(&edge)?,
            evidence: page.items,
            next_cursor: None,
            projection: snap.projection(),
        },
        page.next,
    )))
}

/// 只查指定提及本身支撑的活边；端点或同文档的其他提及不能替代边证据。
pub(crate) fn relations_at_mention(
    snap: &Snapshot<'_, '_>,
    mention: &str,
    charge: &mut impl FnMut(usize) -> ReadResult<()>,
) -> ReadResult<Vec<clairmap_contracts::location::LocatedGraphItem>> {
    use clairmap_contracts::location::{LocatedGraphItem, LocatedSupport};

    let ids = store::relations_at_mention(snap.view, mention)?;
    if ids.len() > 16 {
        return Err(ReadError::Budget);
    }
    let mut items = Vec::new();
    for id in ids {
        let Some(edge) = store::by_id(snap.view, &id)? else {
            return Err(SqlError::row_shape(0).into());
        };
        let all_supports = store::supports(snap.view, &id)?;
        // 旧聚合读取独立核对整组证据与端点；也给重复读取记账。
        charge(all_supports.len() * 1024)?;
        let Some(relation) = summary(snap, &edge, &EvidenceFilter::default(), false)? else {
            continue;
        };
        let mut supports = Vec::new();
        for support in all_supports.into_iter().filter(|s| s.mention == mention) {
            charge(512)?;
            if let Some(e) = support
                .checked(snap)?
                .filter(|e| !e.retired && !e.unavailable && e.payload_revision_by.is_some())
            {
                supports.push(LocatedSupport {
                    mention_id: e.mention_id,
                    source: e.source,
                    role: e.role,
                });
            }
        }
        if supports.len() > 64 {
            return Err(ReadError::Budget);
        }
        if !supports.is_empty() {
            items.push(LocatedGraphItem {
                id: relation.id,
                state: relation.state,
                supports,
            });
        }
    }
    Ok(items)
}
