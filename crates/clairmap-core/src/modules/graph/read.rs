//! D154 关系查询：证据、端点与覆盖均在同一项目快照核对。

use std::collections::{BTreeMap, HashMap, HashSet};

use clairmap_contracts::entity::{
    EntityRelated, EntitySummary, ProjectionReason, ProjectionState, ProjectionStatus,
};
use clairmap_contracts::ontology::{
    AttributePair, EntityCategory, EntityType, OntologyPhase, RelationType, Source, Status,
};
use clairmap_contracts::relation::{
    CrossDocument, CrossDocumentEdge, RelationBasis, RelationEndpoint, RelationRecord,
    RelationShow, RelationSummary,
};

use super::{
    derive::{CONFIDENCE_ATTRIBUTE, RECORD_ATTRIBUTE},
    maintenance, rule_version,
    store::{self, Edge},
    xref,
};
use crate::infra::db::{Query, SqlError, enum_text};
use crate::modules::parse;
use crate::modules::resolve::{
    self, EvidenceFilter, LocationGroup, LocationGroupKind, MAX_SCAN, Page, Position, ReadError,
    ReadResult, Snapshot, Support, collect_page, full_id, inspect_supports,
};

/// 本机发布覆盖（初始空图的发布代次为 0）；实体和关系查询另核对所用证据的实时权威状态。
#[allow(dead_code, reason = "D154 读接口，由升级测试及 10b 消费")]
pub(crate) fn projection_status(view: &Query<'_>) -> Result<ProjectionStatus, SqlError> {
    maintenance::status(view, None, true).map(|(_, status)| status)
}

pub(crate) fn risk_projection_current(
    view: &Query<'_>,
    global: &Query<'_>,
) -> Result<bool, SqlError> {
    let rules = if store::has_projection_documents(view)? {
        rule_version::valid(global, view)?
    } else {
        Default::default()
    };
    Ok(projection_for_read(view, &rules, false)?.1.state == ProjectionState::Current)
}

/// 当前有效的规则指纹。证明不齐时为空，由调用方自己核对。
pub(crate) fn valid_fingerprints(
    view: &Query<'_>,
    global: &Query<'_>,
) -> Result<Option<Vec<String>>, SqlError> {
    Ok(rule_version::complete(global, view)?.map(rule_version::ValidRules::into_fingerprints))
}

/// 当前有效的规则指纹。换版后证明全部失效，流水线补上之前在这里现算，不写库。
pub(crate) fn computed_fingerprints(
    view: &Query<'_>,
    global: &Query<'_>,
) -> Result<Vec<String>, SqlError> {
    rule_version::computed(global, view)
}

/// 按当前仍有效的规则抽取。有模型词表的项目带不带词表的两个指纹都算。
pub(crate) fn rule_input_valid(
    view: &Query<'_>,
    global: &Query<'_>,
    fingerprint: &str,
) -> Result<bool, SqlError> {
    Ok(rule_version::valid(global, view)?.contains(fingerprint))
}

/// 在同一个项目快照中连续调用 resolve/graph 查询；不允许缓存此上下文跨事务。
/// 全局快照只用于取当前规则集，不参与跨库 SQL。
#[allow(dead_code, reason = "D154 原生快照接口，10b 接续")]
pub(crate) fn with_snapshot<T>(
    view: &Query<'_>,
    global: &Query<'_>,
    f: impl FnOnce(&Snapshot<'_, '_>) -> ReadResult<T>,
) -> ReadResult<T> {
    read_snapshot(view, global, None, false, true, f)
}

/// 风险重算使用所选资料的发布证明。
pub(crate) fn with_risk_snapshot<T>(
    view: &Query<'_>,
    global: &Query<'_>,
    f: impl FnOnce(&Snapshot<'_, '_>) -> Result<T, RiskReadError>,
) -> Result<T, RiskReadError> {
    read_snapshot(view, global, None, false, false, f)
}

/// 终端列表可在稳定键之间让出；同一快照内的 10b 查询不隐式共享这个预算。
pub(crate) fn with_page_budget<T>(
    view: &Query<'_>,
    global: &Query<'_>,
    budget: Option<&resolve::PageBudget<'_>>,
    f: impl FnOnce(&Snapshot<'_, '_>) -> ReadResult<T>,
) -> ReadResult<T> {
    read_snapshot(view, global, budget, true, true, f)
}

fn read_snapshot<T, E: From<SqlError>>(
    view: &Query<'_>,
    global: &Query<'_>,
    budget: Option<&resolve::PageBudget<'_>>,
    browse: bool,
    report_failures: bool,
    f: impl FnOnce(&Snapshot<'_, '_>) -> Result<T, E>,
) -> Result<T, E> {
    let tracked = store::has_projection_documents(view)?;
    let rules = if tracked {
        rule_version::valid(global, view)?
    } else {
        Default::default()
    };
    let proved = tracked && rule_version::stored(view)?.is_some();
    let (generation, status) = projection_for_read(view, &rules, report_failures)?;
    let check_location = |doc: &str| {
        if maintenance::history_only(view, doc)? {
            Ok(None)
        } else {
            parse::search_generation(view, doc)
        }
    };
    let check = |doc: &str, located: Option<u32>| {
        if !rules.is_empty()
            && let Some(published) = maintenance::published_for_read(view, doc, &rules, located)?
        {
            return Ok(Some(published));
        }
        if browse && proved {
            return maintenance::previous_publication(view, doc, &rules, located);
        }
        Ok(None)
    };
    f(&Snapshot::new(
        view,
        generation,
        rules.target(),
        status,
        &check,
        &check_location,
        budget,
    ))
}

fn projection_for_read(
    view: &Query<'_>,
    rules: &rule_version::ValidRules,
    report_failures: bool,
) -> Result<(u64, ProjectionStatus), SqlError> {
    let (generation, mut status) = maintenance::status(view, Some(rules), report_failures)?;
    // 没有能对齐的版本时，即使所有老版本都是零命中，也不能说最新图为空。
    if rules.is_empty()
        && status.state != ProjectionState::BackfillRequired
        && store::has_current_documents(view)?
    {
        status.state = ProjectionState::Pending;
        status.pending = None;
        if status.reason.is_none()
            || status.reason == Some(ProjectionReason::Queued)
            || status.failed.is_some()
        {
            status.reason = Some(ProjectionReason::StaleInput);
        }
    }
    Ok((generation, status))
}

/// 10b 只接受本体声明的关系身份属性谓词；不把任意 SQL 片段或自由属性键透传。
pub(crate) struct IdentityPredicate<'a> {
    pub(crate) name: &'a str,
    pub(crate) value: &'a str,
}

#[derive(Default)]
pub(crate) struct RelationFilter<'a> {
    pub(crate) basis: Option<RelationBasis>,
    pub(crate) relation_type: Option<RelationType>,
    pub(crate) types: &'a [RelationType],
    pub(crate) category: Option<EntityCategory>,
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
    values.extend(
        edge.attributes
            .iter()
            .filter(|a| {
                !matches!(
                    a.name.as_str(),
                    RECORD_ATTRIBUTE | CONFIDENCE_ATTRIBUTE | xref::ATTRIBUTE
                )
            })
            .cloned(),
    );
    values.sort_by(|a, b| (&a.name, &a.value).cmp(&(&b.name, &b.value)));
    Ok(values)
}

fn metadata<T: serde::de::DeserializeOwned>(edge: &Edge, name: &str) -> ReadResult<Option<T>> {
    let mut values = edge
        .attributes
        .iter()
        .filter(|attribute| attribute.name == name);
    let Some(first) = values.next() else {
        return Ok(None);
    };
    if first.value.len() > 2048 || values.next().is_some() {
        return Err(SqlError::row_shape(7).into());
    }
    serde_json::from_str(&first.value)
        .map(Some)
        .map_err(|_| SqlError::row_shape(7).into())
}

fn cross_document(edge: &Edge) -> ReadResult<Option<CrossDocument>> {
    Ok(
        metadata::<CrossDocument>(edge, xref::ATTRIBUTE)?.map(|mut basis| {
            basis.old_rules = (basis.scoring_version != xref::VERSION).then_some(true);
            basis
        }),
    )
}

fn summary(
    snap: &Snapshot<'_, '_>,
    edge: &Edge,
    filter: &EvidenceFilter<'_>,
    historical: bool,
) -> ReadResult<Option<RelationSummary>> {
    summary_with_supports(snap, edge, filter, historical, None)
}

fn summary_with_supports(
    snap: &Snapshot<'_, '_>,
    edge: &Edge,
    filter: &EvidenceFilter<'_>,
    historical: bool,
    supports: Option<&[Support]>,
) -> ReadResult<Option<RelationSummary>> {
    if edge.ty.phase() != OntologyPhase::M1 {
        return Ok(None);
    }
    let fetched;
    let supports = if let Some(supports) = supports {
        supports
    } else {
        fetched = store::supports(snap.view, &edge.id)?;
        &fetched
    };
    let checked = inspect_supports(snap, supports, filter, historical)?;
    summary_from_checked_supports(snap, edge, historical, checked)
}

fn summary_from_checked_supports(
    snap: &Snapshot<'_, '_>,
    edge: &Edge,
    historical: bool,
    (matched, retired, evidence_count): (bool, bool, u64),
) -> ReadResult<Option<RelationSummary>> {
    if !matched || evidence_count == 0 {
        return Ok(None);
    }
    // 跨文件结论的任一端被删除后，历史也不能借别处同值实体泄露已删资料的出处。
    if let Some(xref) = cross_document(edge)?
        && (!crate::modules::ingest::document_visibility(snap.view, &xref.account_document_id)?
            .is_some_and(|state| state != crate::modules::ingest::DocumentVisibility::Deleted)
            || !crate::modules::ingest::document_visibility(
                snap.view,
                &xref.credential_document_id,
            )?
            .is_some_and(|state| state != crate::modules::ingest::DocumentVisibility::Deleted))
    {
        return Ok(None);
    }
    relation_summary(snap, edge, historical, retired, evidence_count)
}

fn relation_summary(
    snap: &Snapshot<'_, '_>,
    edge: &Edge,
    historical: bool,
    retired: bool,
    evidence_count: u64,
) -> ReadResult<Option<RelationSummary>> {
    let read_endpoint = |id: &str| {
        if historical {
            Ok(resolve::endpoint(snap, id)?.map(|item| {
                (
                    RelationEndpoint {
                        id: item.id,
                        entity_type: item.entity_type,
                        label: item.label,
                        normalized: item.normalized,
                    },
                    item.state,
                    item.retired,
                )
            }))
        } else {
            resolve::live_relation_endpoint(snap, id)
                .map(|item| item.map(|(endpoint, state)| (endpoint, state, false)))
        }
    };
    let Some((from, from_state, from_retired)) =
        read_endpoint(edge.from.as_deref().unwrap_or(&edge.from_basis))?
    else {
        return Ok(None);
    };
    let Some((to, to_state, to_retired)) =
        read_endpoint(edge.to.as_deref().unwrap_or(&edge.to_basis))?
    else {
        return Ok(None);
    };
    if from.entity_type.phase() != OntologyPhase::M1 || to.entity_type.phase() != OntologyPhase::M1
    {
        return Ok(None);
    }
    if !edge.ty.allows(from.entity_type, to.entity_type) {
        return Err(SqlError::row_shape(1).into());
    }
    // D152：当前合并造成的自边不进邻接；保留历史。没有本体显式许可的自边也不进邻接。
    let retired = retired
        || edge.retired
        || from_retired
        || to_retired
        || from.id == to.id
        || edge.from.as_deref() != Some(from.id.as_str())
        || edge.to.as_deref() != Some(to.id.as_str())
        || from_state == Status::Rejected
        || to_state == Status::Rejected;
    if retired && !historical {
        return Ok(None);
    }
    attributes(edge)?;
    Ok(Some(RelationSummary {
        id: edge.id.clone(),
        relation_type: edge.ty,
        from,
        to,
        state: edge.state,
        sources: edge.sources.clone(),
        confidence: edge.confidence,
        confidence_evidence: metadata(edge, CONFIDENCE_ATTRIBUTE)?,
        cross_document: cross_document(edge)?,
        records: metadata::<RelationRecord>(edge, RECORD_ATTRIBUTE)?
            .into_iter()
            .collect(),
        evidence_count,
        base_edge_count: None,
        retired,
    }))
}

// 单组工作有硬上限；不能把尚未核对的基础边当成完整聚合。
const MAX_GROUP_EDGES: u32 = 256;
// 单点统计需要完整邻接；超过上限时不交付估算度数。
const MAX_INCIDENT_ROWS: usize = 50_000;
pub(super) const MAX_GRAPH_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq, Hash)]
struct GroupKey {
    ty: String,
    from: String,
    to: String,
    identity: Vec<(String, String)>,
}

impl GroupKey {
    fn of(edge: &Edge) -> ReadResult<Self> {
        let mut from = edge.from.clone().ok_or_else(|| SqlError::row_shape(4))?;
        let mut to = edge.to.clone().ok_or_else(|| SqlError::row_shape(5))?;
        if edge.ty.is_symmetric() && from > to {
            std::mem::swap(&mut from, &mut to);
        }
        let mut identity: Vec<_> = edge
            .identity
            .iter()
            .map(|a| (a.name.clone(), a.value.clone()))
            .collect();
        identity.sort_unstable();
        Ok(Self {
            ty: enum_text(&edge.ty).ok_or_else(|| SqlError::row_shape(1))?,
            from,
            to,
            identity,
        })
    }
}

fn status_rank(state: Status) -> u8 {
    match state {
        Status::Confirmed => 2,
        Status::Candidate => 1,
        Status::Rejected => 0,
    }
}

struct Group {
    item: RelationSummary,
    members: Vec<String>,
    cross_score: Option<f32>,
}

impl Group {
    fn new(mut item: RelationSummary) -> Self {
        if item.relation_type.is_symmetric() && item.from.id > item.to.id {
            std::mem::swap(&mut item.from, &mut item.to);
        }
        Self {
            members: vec![item.id.clone()],
            cross_score: item.cross_document.as_ref().map(|_| item.confidence),
            item,
        }
    }

    fn add(&mut self, item: RelationSummary) -> ReadResult<()> {
        if self.members.len() >= MAX_GROUP_EDGES as usize {
            return Err(ReadError::Budget);
        }
        self.members.push(item.id);
        let all = &mut self.item;
        if item.cross_document.is_some()
            && self.cross_score.is_none_or(|score| item.confidence > score)
        {
            all.cross_document = item.cross_document;
            self.cross_score = Some(item.confidence);
        }
        if item.confidence > all.confidence
            || (item.confidence == all.confidence && all.confidence_evidence.is_none())
        {
            all.confidence = item.confidence;
            all.confidence_evidence = item.confidence_evidence;
        }
        for record in item.records {
            if !all.records.contains(&record) {
                all.records.push(record);
            }
        }
        all.evidence_count += item.evidence_count;
        if status_rank(item.state) > status_rank(all.state) {
            all.state = item.state;
        }
        for source in item.sources {
            if !all.sources.contains(&source) {
                all.sources.push(source);
            }
        }
        Ok(())
    }

    fn finish(mut self) -> (RelationSummary, Vec<String>) {
        self.item.sources.sort_by_key(|s| match s {
            Source::Human => 0,
            Source::Model => 1,
            Source::Plugin => 2,
            Source::Rule => 3,
        });
        self.item.base_edge_count = Some(self.members.len() as u64);
        (self.item, self.members)
    }
}

fn matching_state(state: Status, selected: Option<Status>) -> bool {
    selected.map_or(state != Status::Rejected, |selected| state == selected)
}

fn matching_basis(edge: &Edge, basis: Option<RelationBasis>) -> bool {
    basis.is_none_or(|basis| {
        (basis == RelationBasis::CrossDocument)
            == edge.attributes.iter().any(|a| a.name == xref::ATTRIBUTE)
    })
}

#[derive(Debug)]
pub(crate) enum RiskReadError {
    Read(ReadError),
    RelationLimit,
}

impl From<ReadError> for RiskReadError {
    fn from(error: ReadError) -> Self {
        Self::Read(error)
    }
}

impl From<SqlError> for RiskReadError {
    fn from(error: SqlError) -> Self {
        Self::Read(error.into())
    }
}

impl RiskReadError {
    fn browse(self) -> ReadError {
        match self {
            Self::Read(error) => error,
            Self::RelationLimit => ReadError::Budget,
        }
    }
}

fn aggregate(
    snap: &Snapshot<'_, '_>,
    edge: &Edge,
    key: &GroupKey,
    filter: &RelationFilter<'_>,
    mut verified: Option<RelationSummary>,
) -> Result<(RelationSummary, Vec<String>), RiskReadError> {
    let rows = store::parallel_edges(snap.view, edge, MAX_GROUP_EDGES + 1)?;
    if rows.len() > MAX_GROUP_EDGES as usize {
        return Err(RiskReadError::RelationLimit);
    }
    let mut combined: Option<Group> = None;
    for row in rows {
        if !matching_state(row.state, filter.state)
            || !matching_basis(&row, filter.basis)
            || &GroupKey::of(&row)? != key
        {
            continue;
        }
        // 列表已在同一读快照核对过当前基础边，可以复用活证据统计。
        let item = match verified.take_if(|item| item.id == row.id) {
            Some(item) => Some(item),
            None => summary(snap, &row, &filter.evidence, false)?,
        };
        let Some(item) = item else {
            continue;
        };
        if let Some(group) = &mut combined {
            group.add(item)?;
        } else {
            combined = Some(Group::new(item));
        }
    }
    Ok(combined.ok_or_else(|| SqlError::row_shape(0))?.finish())
}

pub(crate) fn relation_page(
    snap: &Snapshot<'_, '_>,
    filter: &RelationFilter<'_>,
    start: &Position,
    limit: u32,
) -> ReadResult<Page<RelationSummary>> {
    relation_page_with(snap, filter, start, limit, MAX_SCAN, |item| item)
}

pub(super) fn relation_page_with<T: serde::Serialize>(
    snap: &Snapshot<'_, '_>,
    filter: &RelationFilter<'_>,
    start: &Position,
    limit: u32,
    scan: u32,
    mut map: impl FnMut(RelationSummary) -> T,
) -> ReadResult<Page<T>> {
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
    match start.key.as_slice() {
        [] if start.segment == 0 => {}
        [id] if start.segment == 0 && full_id(id, "rel_") => {}
        _ => return Err(ReadError::Usage),
    }
    let mut seen = HashSet::new();
    let types = filter
        .relation_type
        .as_ref()
        .map_or(filter.types, std::slice::from_ref);
    let state = filter.state.as_ref().and_then(enum_text);
    let mut rows = store::edges(
        snap.view,
        (start.key.first().map_or("", String::as_str), scan),
        types,
        (state.as_deref(), filter.basis),
        filter.include_retired,
        entity.as_deref(),
        filter.evidence.documents,
    )?;
    let more = rows.len() > scan as usize;
    rows.truncate(scan as usize);
    let batched = if scan > MAX_SCAN && rows.len() > 1 {
        let ids: Vec<_> = rows.iter().map(|edge| edge.id.as_str()).collect();
        store::supports_for_edges(snap.view, &ids)?
    } else {
        None
    };
    collect_page(
        snap,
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
            let supports = batched
                .as_ref()
                .map(|rows| rows.get(&edge.id).map_or(&[][..], Vec::as_slice));
            let Some(item) = summary_with_supports(
                snap,
                &edge,
                &filter.evidence,
                filter.include_retired,
                supports,
            )?
            else {
                return Ok((key, None));
            };
            if entity
                .as_ref()
                .is_some_and(|id| id != &item.from.id && id != &item.to.id)
                || filter.category.is_some_and(|category| {
                    item.from.entity_type.category() != category
                        && item.to.entity_type.category() != category
                })
            {
                return Ok((key, None));
            }
            if item.retired {
                return Ok((key, Some(map(item))));
            }
            let group = GroupKey::of(&edge)?;
            if !seen.insert(group.clone()) {
                return Ok((key, None));
            }
            let verified = (!filter.include_retired).then_some(item);
            let (combined, _) =
                aggregate(snap, &edge, &group, filter, verified).map_err(RiskReadError::browse)?;
            // 只在最小有效基础 ID 的位置输出；跨页遇到余下证据边不会再输出。
            Ok((key, (combined.id == edge.id).then(|| map(combined))))
        },
        start,
        more,
    )
}

/// 一次按端点索引扫描基础边；与列表共用证据校验、分组键和合并规则。
/// 度数和邻域需要完整的一点邻接，不能把截断页当成邻接总量。
pub(super) fn adjacency(
    snap: &Snapshot<'_, '_>,
    id: &str,
    types: &[RelationType],
    state: Option<Status>,
    mut charge: impl FnMut() -> ReadResult<()>,
) -> ReadResult<Vec<RelationSummary>> {
    let mut after = String::new();
    let mut groups: HashMap<GroupKey, Group> = HashMap::new();
    let mut scanned = 0;
    let mut label_bytes = 0;
    loop {
        charge()?;
        let mut rows = store::incident_edges(snap.view, id, &after)?;
        let more = rows.len() > MAX_SCAN as usize;
        rows.truncate(MAX_SCAN as usize);
        if let Some(last) = rows.last() {
            after.clone_from(&last.id);
        }
        scanned += rows.len();
        if scanned > MAX_INCIDENT_ROWS {
            return Err(ReadError::Budget);
        }
        rows.retain(|edge| {
            !edge.retired
                && matching_state(edge.state, state)
                && (types.is_empty() || types.contains(&edge.ty))
        });
        for (key, item) in verified_live_edges(snap, &rows)? {
            if item.from.id != id && item.to.id != id {
                continue;
            }
            match groups.entry(key) {
                std::collections::hash_map::Entry::Occupied(mut entry) => {
                    entry.get_mut().add(item)?
                }
                std::collections::hash_map::Entry::Vacant(entry) => {
                    label_bytes += item.from.label.len() + item.to.label.len();
                    if label_bytes > MAX_GRAPH_BYTES {
                        return Err(ReadError::Budget);
                    }
                    entry.insert(Group::new(item));
                }
            }
        }
        if !more {
            break;
        }
    }
    let mut edges = groups
        .into_values()
        .map(|group| group.finish().0)
        .collect::<Vec<_>>();
    edges.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    Ok(edges)
}

fn verified_live_edges(
    snap: &Snapshot<'_, '_>,
    rows: &[Edge],
) -> ReadResult<Vec<(GroupKey, RelationSummary)>> {
    let filter = EvidenceFilter::default();
    let ids: Vec<_> = rows.iter().map(|edge| edge.id.as_str()).collect();
    let batch = if ids.len() > 1 {
        store::supports_for_edges(snap.view, &ids)?
    } else {
        None
    };
    let Some(batch) = batch else {
        let mut verified = Vec::new();
        for edge in rows {
            if let Some(item) = summary(snap, edge, &filter, false)? {
                verified.push((GroupKey::of(edge)?, item));
            }
        }
        return Ok(verified);
    };
    let mut supported = Vec::new();
    for edge in rows
        .iter()
        .filter(|edge| edge.ty.phase() == OntologyPhase::M1)
    {
        let supports = batch.get(&edge.id).map_or(&[][..], Vec::as_slice);
        let (matched, retired, count) = inspect_supports(snap, supports, &filter, false)?;
        if matched && !retired && count != 0 {
            supported.push((edge, count));
        }
    }
    resolve::prime_live_relation_endpoints(
        snap,
        supported
            .iter()
            .flat_map(|(edge, _)| [edge.from.as_deref(), edge.to.as_deref()])
            .flatten(),
    )?;
    let mut verified = Vec::new();
    for (edge, count) in supported {
        if let Some(item) = relation_summary(snap, edge, false, false, count)? {
            verified.push((GroupKey::of(edge)?, item));
        }
    }
    Ok(verified)
}

/// 同一层的一批节点共用端点索引查询和活证据校验。高扇出时退回逐点读取。
pub(super) fn adjacency_batch(
    snap: &Snapshot<'_, '_>,
    ids: &[&str],
    types: &[RelationType],
    state: Option<Status>,
) -> ReadResult<Option<HashMap<String, Vec<RelationSummary>>>> {
    if ids.len() < 2 {
        return Ok(None);
    }
    let selected: HashSet<_> = ids.iter().copied().collect();
    let state = state.as_ref().and_then(enum_text);
    let mut groups = HashMap::<GroupKey, Group>::new();
    let mut after = String::new();
    let mut scanned = 0;
    let mut label_bytes = 0;
    const SCAN: u32 = 512;
    loop {
        snap.check_budget()?;
        let mut rows = store::incident_for_nodes(snap.view, ids, &after, state.as_deref(), SCAN)?;
        let more = rows.len() > SCAN as usize;
        rows.truncate(SCAN as usize);
        if let Some(last) = rows.last() {
            after.clone_from(&last.id);
        }
        scanned += rows.len();
        if scanned > MAX_INCIDENT_ROWS {
            return Ok(None);
        }
        if !types.is_empty() {
            rows.retain(|edge| types.contains(&edge.ty));
        }
        for (key, item) in verified_live_edges(snap, &rows)? {
            match groups.entry(key) {
                std::collections::hash_map::Entry::Occupied(mut entry) => {
                    entry.get_mut().add(item)?
                }
                std::collections::hash_map::Entry::Vacant(entry) => {
                    label_bytes += item.from.label.len() + item.to.label.len();
                    if label_bytes > MAX_GRAPH_BYTES {
                        return Ok(None);
                    }
                    entry.insert(Group::new(item));
                }
            }
        }
        if !more {
            break;
        }
    }
    let mut by_node = HashMap::<String, Vec<RelationSummary>>::new();
    for group in groups.into_values() {
        let (edge, _) = group.finish();
        let from = selected.contains(edge.from.id.as_str());
        let to = selected.contains(edge.to.id.as_str());
        if from && to {
            label_bytes += edge.from.label.len() + edge.to.label.len();
            if label_bytes > MAX_GRAPH_BYTES {
                return Ok(None);
            }
            by_node
                .entry(edge.from.id.clone())
                .or_default()
                .push(edge.clone());
        }
        if to {
            by_node.entry(edge.to.id.clone()).or_default().push(edge);
        } else if from {
            by_node.entry(edge.from.id.clone()).or_default().push(edge);
        }
    }
    for edges in by_node.values_mut() {
        edges.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    }
    Ok(Some(by_node))
}

pub(crate) fn degree(snap: &Snapshot<'_, '_>, entity: &EntitySummary) -> ReadResult<u64> {
    if entity.retired || entity.state == Status::Rejected {
        return Ok(0);
    }
    Ok(adjacency(snap, &entity.id, &[], None, || Ok(()))?.len() as u64)
}

pub(crate) fn list_degrees(
    snap: &Snapshot<'_, '_>,
    ids: &[&str],
) -> ReadResult<HashMap<String, u64>> {
    let requested: HashSet<_> = ids.iter().copied().collect();
    let mut degrees = HashMap::new();
    let mut groups = HashMap::<GroupKey, u32>::new();
    let mut after = String::new();
    loop {
        snap.check_budget()?;
        let mut rows = store::incident_for_list(snap.view, ids, &after)?;
        let more = rows.len() > MAX_SCAN as usize;
        rows.truncate(MAX_SCAN as usize);
        if let Some(last) = rows.last() {
            after.clone_from(&last.id);
        }
        for (key, item) in verified_live_edges(snap, &rows)? {
            let count = groups.entry(key).or_default();
            *count += 1;
            if *count > MAX_GROUP_EDGES {
                return Err(ReadError::Budget);
            }
            if *count == 1 {
                for endpoint in [item.from.id, item.to.id] {
                    if requested.contains(endpoint.as_str()) {
                        *degrees.entry(endpoint).or_default() += 1;
                    }
                }
            }
        }
        if !more {
            return Ok(degrees);
        }
    }
}

pub(crate) fn enrich_entity_list(
    snap: &Snapshot<'_, '_>,
    item: &mut EntitySummary,
    related: bool,
) -> ReadResult<()> {
    if !related || item.entity_type.category() != EntityCategory::Credential {
        if item.degree.is_none() {
            item.degree = Some(degree(snap, item)?);
        }
        return Ok(());
    }
    let edges = if item.retired || item.state == Status::Rejected {
        Vec::new()
    } else {
        adjacency(snap, &item.id, &[], None, || snap.check_budget())?
    };
    item.degree = Some(edges.len() as u64);
    let mut hosts = BTreeMap::new();
    let mut accounts = BTreeMap::new();
    for edge in edges {
        if edge.relation_type == RelationType::UsesCredential && edge.to.id == item.id {
            match edge.from.entity_type {
                EntityType::Host => {
                    hosts.insert(edge.from.id.clone(), edge.from);
                }
                EntityType::Account => {
                    accounts.insert(edge.from.id.clone(), edge.from);
                }
                _ => {}
            }
        }
    }
    // 本体的 has_account 连接主机与账号。从已证实使用该凭据的账号向上找一跳。
    for account in accounts.keys() {
        let owners = adjacency(snap, account, &[RelationType::HasAccount], None, || {
            snap.check_budget()
        })?;
        for edge in owners {
            if edge.to.id == *account && edge.from.entity_type == EntityType::Host {
                hosts.insert(edge.from.id.clone(), edge.from);
            }
        }
    }
    let mut related = EntityRelated {
        host_count: hosts.len() as u64,
        account_count: accounts.len() as u64,
        hosts: hosts.into_values().take(3).collect(),
        accounts: accounts.into_values().take(3).collect(),
    };
    // 只为实际交付的端点取值，邻接扫描仍使用轻量端点。
    for endpoint in related.hosts.iter_mut().chain(&mut related.accounts) {
        endpoint.normalized = resolve::unique_normalized(snap, &endpoint.id)?.map(|(_, v)| v);
    }
    item.related = Some(related);
    Ok(())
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

/// 只读选定资料的关系，并把同组基础边的活跃出处收齐。
pub(crate) struct RiskRelation {
    pub(crate) relation: RelationSummary,
    pub(crate) documents: Vec<String>,
    pub(crate) attributes: Vec<AttributePair>,
}

pub(crate) fn risk_relations(
    snap: &Snapshot<'_, '_>,
    documents: &[String],
    stopped: &impl Fn() -> bool,
) -> Result<Vec<RiskRelation>, RiskReadError> {
    let mut groups = HashSet::new();
    let mut output = Vec::new();
    // 以当前资料索引定位候选，跨文件推断留给 ADR-0054 S5。
    let filter = RelationFilter {
        basis: Some(RelationBasis::Local),
        ..Default::default()
    };
    let mut edges = store::risk_edges(snap.view, documents)?;
    edges.retain(|edge| matching_basis(edge, filter.basis));
    resolve::prime_live_relation_endpoints(
        snap,
        edges
            .iter()
            .flat_map(|edge| [edge.from.as_deref(), edge.to.as_deref()])
            .flatten(),
    )?;
    let edge_ids: Vec<_> = edges.iter().map(|edge| edge.id.as_str()).collect();
    let batch_supports = store::supports_for_edges(snap.view, &edge_ids)?;
    for edge in &edges {
        if stopped() {
            return Err(ReadError::Budget.into());
        }
        if edge.from.is_none() || edge.to.is_none() {
            continue;
        }
        let key = GroupKey::of(edge)?;
        if groups.contains(&key) {
            continue;
        }
        let supports = batch_supports
            .as_ref()
            .map(|rows| rows.get(&edge.id).map_or(&[][..], Vec::as_slice));
        let Some(item) = summary_with_supports(snap, edge, &filter.evidence, false, supports)?
        else {
            continue;
        };
        let (item, members) = aggregate(snap, edge, &key, &filter, Some(item))?;
        groups.insert(key);
        let attributes = if members.len() == 1 {
            attributes(edge)?
        } else {
            let mut attrs = edge.identity.clone();
            attrs.sort_unstable_by(|a, b| a.name.cmp(&b.name));
            attrs
        };
        let mut support_documents = std::collections::BTreeSet::new();
        for member in members {
            let fetched;
            let supports = if let Some(supports) =
                batch_supports.as_ref().and_then(|rows| rows.get(&member))
            {
                supports
            } else {
                fetched = store::supports(snap.view, &member)?;
                &fetched
            };
            for support in supports {
                if let Some(evidence) = support.checked(snap)?
                    && !evidence.retired
                    && !evidence.unavailable
                {
                    support_documents.insert(evidence.document_id);
                }
            }
        }
        output.push(RiskRelation {
            relation: item,
            documents: support_documents.into_iter().collect(),
            attributes,
        });
    }
    Ok(output)
}

pub(crate) fn relation_detail(
    snap: &Snapshot<'_, '_>,
    id: &str,
    start: &Position,
    limit: u32,
) -> ReadResult<Option<(RelationShow, Option<Position>)>> {
    relation_detail_for_basis(snap, id, start, limit, None)
}

pub(crate) fn relation_detail_for_basis(
    snap: &Snapshot<'_, '_>,
    id: &str,
    start: &Position,
    limit: u32,
    basis: Option<RelationBasis>,
) -> ReadResult<Option<(RelationShow, Option<Position>)>> {
    if !full_id(id, "rel_") {
        return Err(ReadError::Usage);
    }
    let Some(edge) = store::by_id(snap.view, id)? else {
        return Ok(None);
    };
    if !matching_basis(&edge, basis) {
        return Ok(None);
    }
    let filter = RelationFilter {
        basis,
        ..Default::default()
    };
    let Some(basis) = summary(snap, &edge, &EvidenceFilter::default(), true)? else {
        return Ok(None);
    };
    // 历史或显式驳回的基础边继续单独可查，不参与当前聚合。
    let (mut relation, members) = if basis.retired || basis.state == Status::Rejected {
        (basis, vec![id.to_owned()])
    } else {
        aggregate(snap, &edge, &GroupKey::of(&edge)?, &filter, None)
            .map_err(RiskReadError::browse)?
    };
    // 详情游标绑定用户请求的基础 ID，后续调用可直接沿用响应中同一个 ID。
    relation.id = id.to_owned();
    let attributes = if members.len() == 1 {
        attributes(&edge)?
    } else {
        // 普通属性可能因各文档而异，不能当作该聚合的共同断言。
        let mut attrs = edge.identity.clone();
        attrs.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        attrs
    };
    let (after_id, after_support) = match start.key.as_slice() {
        [] if start.segment == 0 => ("", &[][..]),
        [base, rest @ ..] if start.segment == 0 && rest.len() == 3 && full_id(base, "rel_") => {
            (base.as_str(), rest)
        }
        _ => return Err(ReadError::Usage),
    };
    let mut rows = Vec::new();
    for base in members.iter().filter(|base| base.as_str() >= after_id) {
        let after = if base == after_id { after_support } else { &[] };
        rows.extend(
            store::evidence_page(snap.view, base, after)?
                .into_iter()
                .map(|s| (base, s)),
        );
        if rows.len() > MAX_SCAN as usize {
            break;
        }
    }
    let more = rows.len() > MAX_SCAN as usize;
    rows.truncate(MAX_SCAN as usize);
    let page = collect_page(
        snap,
        rows,
        limit,
        |(base, s)| {
            let key = Position::new(
                0,
                vec![
                    base.clone(),
                    s.document.clone(),
                    s.mention.clone(),
                    s.role.clone(),
                ],
            );
            let evidence = s
                .checked(snap)?
                .filter(|e| relation.retired || !e.retired)
                .map(|mut e| {
                    e.base_relation_id = Some(base.clone());
                    e
                });
            Ok((key, evidence))
        },
        start,
        more,
    )?;
    let mut cross_document_edges = Vec::new();
    let mut xref_descriptions = Vec::new();
    if relation.cross_document.is_some() {
        for base in &members {
            if let Some(edge) = store::by_id(snap.view, base)?
                && let Some(cross_document) = cross_document(&edge)?
            {
                cross_document_edges.push(CrossDocumentEdge {
                    base_relation_id: base.clone(),
                    cross_document,
                });
            }
        }
        for e in &page.items {
            if let Some(base) = &e.base_relation_id
                && let Some(location) = xref::locations(snap.view, e, base)?
            {
                xref_descriptions.push(location);
            }
        }
    }
    Ok(Some((
        RelationShow {
            relation,
            attributes,
            evidence: page.items,
            cross_document_edges,
            xref_descriptions,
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
    let ids = store::relations_at_mention(snap.view, mention)?;
    if ids.len() > 16 {
        return Err(ReadError::Budget);
    }
    let mut items = Vec::new();
    let kind = LocationGroupKind::Relation;
    for id in ids {
        let group = snap.location_group(kind, &id, charge, |charge| {
            let Some(edge) = store::by_id(snap.view, &id)? else {
                return Err(SqlError::row_shape(0).into());
            };
            let supports = store::supports(snap.view, &id)?;
            // 仍按旧预算计算整组及端点的核对成本。
            charge(supports.len() * 1024)?;
            if edge.ty.phase() != OntologyPhase::M1 {
                return Ok(LocationGroup::default());
            }
            let (mut group, checked) = LocationGroup::inspect(snap, &supports, |_| Ok(()))?;
            group.state = summary_from_checked_supports(snap, &edge, false, checked)?
                .map(|relation| relation.state);
            Ok(group)
        })?;
        if let Some(item) = group.item(id, mention, kind, charge)? {
            items.push(item);
        }
    }
    Ok(items)
}

/// 同一条关系在重新抽取后会换编号。按类型、两端实体与身份属性归组，供风险证据认出同一条。
pub(crate) struct RelationIdentity {
    pub(crate) group: String,
    pub(crate) rejected: bool,
}

pub(crate) fn relation_identities(
    view: &Query<'_>,
    ids: &std::collections::BTreeSet<&str>,
) -> Result<std::collections::BTreeMap<String, RelationIdentity>, SqlError> {
    let mut output = std::collections::BTreeMap::new();
    for mut edge in store::by_ids(view, ids)? {
        // 退役的边可能已没有当前端点，这时按原端点归组。
        edge.from.get_or_insert_with(|| edge.from_basis.clone());
        edge.to.get_or_insert_with(|| edge.to_basis.clone());
        let key = GroupKey::of(&edge).map_err(|_| SqlError::row_shape(0))?;
        output.insert(
            edge.id,
            RelationIdentity {
                group: serde_json::to_string(&(key.ty, key.from, key.to, key.identity))
                    .map_err(|_| SqlError::row_shape(0))?,
                rejected: edge.state == Status::Rejected,
            },
        );
    }
    Ok(output)
}

/// 读取关系证据所属的资料，不读取关系证据的提及入库时间。
pub(crate) fn relation_documents(
    view: &Query<'_>,
    ids: &std::collections::BTreeSet<&str>,
) -> Result<std::collections::BTreeMap<String, std::collections::BTreeSet<String>>, SqlError> {
    let mut output: std::collections::BTreeMap<_, std::collections::BTreeSet<String>> =
        std::collections::BTreeMap::new();
    for (relation, document) in view.query_all(
        "SELECT relation_id,document_id FROM grf_relation_evidence
         WHERE relation_id IN (SELECT value FROM json_each(?1)) AND deleted=0",
        &[serde_json::to_string(ids)
            .map_err(|_| SqlError::row_shape(0))?
            .as_str()
            .into()],
        |row| Ok((row.get_text(0)?, row.get_text(1)?)),
    )? {
        output.entry(relation).or_default().insert(document);
    }
    Ok(output)
}

/// 由实体模块提供同快照内的候选和活端点 CTE。这里拥有关系的分组口径。
#[derive(Clone, Copy)]
pub(crate) enum DegreePagePlan {
    General,
    Keyword,
    KeywordZeros,
    Ascending,
    Descending,
    Corrected,
}

pub(crate) fn degree_page_metric(plan: DegreePagePlan) -> &'static str {
    match plan {
        DegreePagePlan::General => concat!(
            include_str!("store/degree_general.sql"),
            ", metric AS NOT MATERIALIZED (SELECT id,key FROM counted),
               anchor AS MATERIALIZED (SELECT key FROM counted NOT INDEXED WHERE id=?6 LIMIT 1)"
        ),
        DegreePagePlan::Keyword => include_str!("store/degree_keyword.sql"),
        DegreePagePlan::KeywordZeros => include_str!("store/degree_keyword_zeros.sql"),
        DegreePagePlan::Ascending => include_str!("store/degree_ascending.sql"),
        DegreePagePlan::Descending => include_str!("store/degree_descending.sql"),
        DegreePagePlan::Corrected => concat!(
            include_str!("store/degree_general.sql"),
            ", correction AS MATERIALIZED (SELECT key id,value n FROM json_each(?11)),
               metric AS MATERIALIZED (
                   SELECT d.id,coalesce(c.n,d.key) key FROM counted d LEFT JOIN correction c ON c.id=d.id
               ), anchor AS MATERIALIZED (SELECT key FROM metric NOT INDEXED WHERE id=?6 LIMIT 1)"
        ),
    }
}

pub(crate) fn degree_page_types() -> Result<(String, String), SqlError> {
    let types = RelationType::ALL
        .into_iter()
        .filter(|ty| ty.phase() == OntologyPhase::M1);
    let json = |types: Vec<RelationType>| {
        serde_json::to_string(&types).map_err(|_| SqlError::row_shape(1))
    };
    Ok((
        json(types.clone().filter(|ty| ty.is_symmetric()).collect())?,
        json(types.collect())?,
    ))
}

/// 只校正小范围失效。受影响资料既可使边的证据失效，也可让边的另一端失去活证据。
pub(crate) fn corrected_page_degrees(
    snap: &Snapshot<'_, '_>,
) -> ReadResult<Option<BTreeMap<String, u64>>> {
    const DOCUMENT_LIMIT: u32 = 9;
    const EDGE_LIMIT: u32 = 128;

    let status = snap.projection();
    // 解析提交会先推进有效代，抽取提交才登记图谱待办。覆盖标记不能证明这段空窗。
    let published = maintenance::published_generations(snap.view)?;
    let mut replaced = parse::replaced_risk_generations(snap.view, &published)?;
    if !replaced.is_empty() {
        snap.mark_stale_supports();
    }
    if status.state != ProjectionState::Current {
        let Some(waiting) = maintenance::degree_page_waiting(snap.view, status, DOCUMENT_LIMIT)?
        else {
            return Ok(None);
        };
        replaced.extend(waiting);
        replaced.sort_unstable();
        replaced.dedup();
    }
    if replaced.is_empty() {
        return Ok(Some(BTreeMap::new()));
    }
    if replaced.len() >= DOCUMENT_LIMIT as usize {
        return Ok(None);
    }
    let documents = serde_json::to_string(&replaced).map_err(|_| SqlError::row_shape(0))?;
    let affected = resolve::entities_supported_by(snap, &documents, EDGE_LIMIT)?;
    if affected.len() >= EDGE_LIMIT as usize {
        return Ok(None);
    }
    let ids: Vec<_> = affected.iter().map(String::as_str).collect();
    let mut edges = store::edges_touching_documents(snap.view, &documents, EDGE_LIMIT)?;
    edges.extend(store::incident_for_nodes(
        snap.view, &ids, "", None, EDGE_LIMIT,
    )?);
    if edges.len() >= EDGE_LIMIT as usize {
        return Ok(None);
    }
    let mut endpoints: Vec<_> = edges
        .iter()
        .flat_map(|edge| [edge.from.as_deref(), edge.to.as_deref()])
        .flatten()
        .collect();
    endpoints.sort_unstable();
    endpoints.dedup();
    if endpoints.is_empty() {
        return Ok(Some(BTreeMap::new()));
    }
    // 核对完整邻接，避免同一个聚合的某条基础边失效时误扣仍存活的一组。
    let neighborhood = store::incident_for_nodes(snap.view, &endpoints, "", None, EDGE_LIMIT)?;
    if neighborhood.len() >= EDGE_LIMIT as usize {
        return Ok(None);
    }
    let verified = match verified_live_edges(snap, &neighborhood) {
        Ok(rows) => rows,
        Err(ReadError::Budget) => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut counts = endpoints
        .into_iter()
        .map(|id| (id.to_owned(), 0_u64))
        .collect::<BTreeMap<_, _>>();
    let mut groups = HashSet::new();
    for (key, edge) in verified {
        if groups.insert(key) {
            for id in [&edge.from.id, &edge.to.id] {
                if let Some(count) = counts.get_mut(id) {
                    *count += 1;
                }
            }
        }
    }
    Ok(Some(counts))
}

/// 排名只能用未校正的发布键时，页上的数仍以当前可见邻接为准。
pub(crate) fn enrich_unsettled_entity(
    snap: &Snapshot<'_, '_>,
    item: &mut EntitySummary,
    related: bool,
) -> ReadResult<()> {
    const EDGE_LIMIT: u32 = 128;
    if store::incident_for_nodes(snap.view, &[&item.id], "", None, EDGE_LIMIT)?.len()
        > EDGE_LIMIT as usize
    {
        return Ok(());
    }
    match enrich_entity_list(snap, item, related) {
        Err(ReadError::Budget) => Ok(()),
        result => result,
    }
}
