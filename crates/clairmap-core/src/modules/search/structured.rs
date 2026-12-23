//! 结构化检索（ADR-0048 D159）：同一权威快照、活支持交集、认证键集页。

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use clairmap_contracts::common::Hlc;
use clairmap_contracts::dictionary::Vocabulary;
use clairmap_contracts::ontology::{
    CANON_VERSION, EntityType, ONTOLOGY_REVISION, ONTOLOGY_VERSION, OntologyPhase, Source, Status,
};
use clairmap_contracts::search_query::{SearchQuery, SearchQueryGap, SearchQueryParams};
use clairmap_rules::canon::{CanonInput, Scope, canonical};
use serde::{Deserialize, Serialize};

use crate::infra::crypto::keystore::Secret32;
use crate::infra::db::{Query, SqlError, project_has_live_ops};
use crate::infra::ids::HmacIds;
use crate::modules::resolve::{
    self, EntityPredicate, EvidenceFilter, LiveEntityFilter, Position, ReadError, Snapshot,
    TimeRange,
};
use crate::modules::{audit, graph, ingest};

const QUERY_COMMAND: &str = "search.query";
const MAX_CURSOR: usize = 1536;
const CURSOR_USAGE: &str = "游标无效或不属于此查询；请从首页开始";

#[derive(Debug)]
pub(crate) enum QueryError {
    Usage(&'static str),
    StaleCursor,
    Budget,
    Sql(SqlError),
    Document(ingest::IngestError),
    Internal,
}

impl From<SqlError> for QueryError {
    fn from(error: SqlError) -> Self {
        Self::Sql(error)
    }
}

impl From<ReadError> for QueryError {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::Usage => Self::Usage("实体或证据选择器无效"),
            ReadError::Budget => Self::Budget,
            ReadError::Sql(e) => Self::Sql(e),
            ReadError::StaleCursor => Self::StaleCursor,
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum PayloadSelector {
    Any,
    CredentialKind { value: String },
    NormalizedIp { value: String, canon_v: u32 },
}

impl PayloadSelector {
    fn predicate(&self) -> EntityPredicate<'_> {
        match self {
            Self::Any => EntityPredicate::Any,
            Self::CredentialKind { value } => EntityPredicate::CredentialKind(value),
            Self::NormalizedIp { value, .. } => EntityPredicate::NormalizedIp(value),
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "axis", rename_all = "snake_case")]
enum EvidenceTime {
    Any,
    Observed { from_ms: i64, until_ms: i64 },
    Ingested { from: Hlc, until: Hlc },
}

impl EvidenceTime {
    fn range(&self) -> TimeRange {
        match *self {
            Self::Any => TimeRange::Any,
            Self::Observed { from_ms, until_ms } => TimeRange::Observed { from_ms, until_ms },
            Self::Ingested { from, until } => TimeRange::Ingested { from, until },
        }
    }
}

/// 只保留已校验和转型的谓词；游标、页长和选择器的原始字符串不参与绑定。
#[derive(Serialize)]
pub(crate) struct QuerySelectors {
    entity_type: Option<EntityType>,
    state: Option<Status>,
    source: Option<Source>,
    payload: PayloadSelector,
    time: EvidenceTime,
    #[serde(skip)]
    limit: u32,
}

fn decimal(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    bytes.iter().try_fold(0u32, |acc, byte| {
        acc.checked_mul(10)?.checked_add(u32::from(byte - b'0'))
    })
}

/// RFC 3339 的 UTC 写法，不舍入毫秒、不接受未声明或非 UTC 的时区。
pub(super) fn utc_ms(text: &str) -> Option<i64> {
    if !(20..=29).contains(&text.len()) {
        return None;
    }
    let core = text
        .strip_suffix(['Z', 'z'])
        .or_else(|| text.strip_suffix("+00:00"))?
        .as_bytes();
    if core.len() < 19
        || core[4] != b'-'
        || core[7] != b'-'
        || !matches!(core[10], b'T' | b't')
        || core[13] != b':'
        || core[16] != b':'
    {
        return None;
    }
    let year = i64::from(decimal(&core[..4])?);
    let month = decimal(&core[5..7])?;
    let day = decimal(&core[8..10])?;
    let hour = decimal(&core[11..13])?;
    let minute = decimal(&core[14..16])?;
    let second = decimal(&core[17..19])?;
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 400 == 0 || (year % 4 == 0 && year % 100 != 0) => 29,
        2 => 28,
        _ => return None,
    };
    if !(1..=days_in_month).contains(&day) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let millis = match &core[19..] {
        [] => 0,
        [b'.', fraction @ ..] if (1..=3).contains(&fraction.len()) => {
            decimal(fraction)? * 10u32.pow(3 - fraction.len() as u32)
        }
        _ => return None,
    };
    // 公历日期换算从三月开始分年，减去 1970-01-01 的日序。
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = i64::from((153 * ((month + 9) % 12) + 2) / 5 + day - 1);
    let days = era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100
        + day_of_year
        - 719_468;
    Some(days * 86_400_000 + i64::from((hour * 3600 + minute * 60 + second) * 1000 + millis))
}

fn parse_hlc(text: &str) -> Option<Hlc> {
    let (wall, counter) = text.split_once(':')?;
    if wall.is_empty()
        || wall.len() > 15
        || !wall.bytes().all(|b| b.is_ascii_digit())
        || counter.len() > 5
    {
        return None;
    }
    let hlc = Hlc {
        wall_ms: wall.parse().ok()?,
        counter: decimal(counter.as_bytes())?,
    };
    hlc.validate().ok()?;
    Some(hlc)
}

fn evidence_time(params: &SearchQueryParams) -> Result<EvidenceTime, QueryError> {
    match (
        params.observed_from.as_deref(),
        params.observed_until.as_deref(),
        params.evidence_hlc_from.as_deref(),
        params.evidence_hlc_until.as_deref(),
    ) {
        (None, None, None, None) => Ok(EvidenceTime::Any),
        (Some(from), Some(until), None, None) => {
            if let (Some(from_ms), Some(until_ms)) = (utc_ms(from), utc_ms(until))
                && from_ms < until_ms
            {
                Ok(EvidenceTime::Observed { from_ms, until_ms })
            } else {
                Err(QueryError::Usage(
                    "观测时间须为严格递增的 RFC 3339 UTC 毫秒区间",
                ))
            }
        }
        (None, None, Some(from), Some(until)) => {
            if let (Some(from), Some(until)) = (parse_hlc(from), parse_hlc(until))
                && from < until
            {
                Ok(EvidenceTime::Ingested { from, until })
            } else {
                Err(QueryError::Usage(
                    "证据入库时间须为严格递增的 wall_ms:counter 区间",
                ))
            }
        }
        _ => Err(QueryError::Usage(
            "证据时间的起止值必须成对，且两种时间不可混用",
        )),
    }
}

fn credential_kind(value: &str) -> Result<bool, QueryError> {
    static KINDS: OnceLock<Option<BTreeSet<String>>> = OnceLock::new();
    let kinds = KINDS.get_or_init(|| {
        let vocabulary: Vocabulary = toml::from_str(clairmap_rules::builtin::vocabulary()).ok()?;
        let attribute = vocabulary.attributes.into_iter().find(|attribute| {
            attribute.entity_type == Some(EntityType::Credential)
                && attribute.name == "credential_kind"
        })?;
        (!attribute.values.is_empty()).then(|| attribute.values.into_iter().collect())
    });
    kinds
        .as_ref()
        .map(|kinds| kinds.contains(value))
        .ok_or(QueryError::Internal)
}

pub(crate) fn validate_query(params: &SearchQueryParams) -> Result<QuerySelectors, QueryError> {
    let limit = params.limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(QueryError::Usage("--limit 必须在 1–200 之间"));
    }
    if params
        .cursor
        .as_ref()
        .is_some_and(|text| text.is_empty() || text.len() > MAX_CURSOR)
    {
        return Err(QueryError::Usage(CURSOR_USAGE));
    }
    if params
        .entity_type
        .is_some_and(|ty| ty.phase() != OntologyPhase::M1)
    {
        return Err(QueryError::Usage("此实体类型尚未启用"));
    }
    if params.doc.as_deref().is_some_and(|document| {
        let bytes = document.trim().as_bytes();
        !(8..=36).contains(&bytes.len())
            || !bytes[..4].eq_ignore_ascii_case(b"doc_")
            || !bytes[4..].iter().all(u8::is_ascii_hexdigit)
    }) {
        return Err(QueryError::Usage(
            "--doc 须为完整文档 ID 或含 doc_ 的至少八字符前缀",
        ));
    }
    if params.attr.len() > 8 {
        return Err(QueryError::Usage("--attr 至多指定八项"));
    }
    let mut payload = PayloadSelector::Any;
    for attribute in &params.attr {
        let Some(("credential_kind", value)) = attribute.split_once('=') else {
            return Err(QueryError::Usage("--attr 仅支持已登记的 名=值 条件"));
        };
        if !matches!(payload, PayloadSelector::Any) {
            return Err(QueryError::Usage("--attr 不可重复指定同一个属性"));
        }
        if params.entity_type != Some(EntityType::Credential)
            || value.len() > 64
            || !credential_kind(value)?
        {
            return Err(QueryError::Usage(
                "credential_kind 须用于 credential 类型，并使用其受控词表",
            ));
        }
        payload = PayloadSelector::CredentialKind {
            value: value.to_owned(),
        };
    }
    if let Some(value) = params.normalized.as_deref() {
        if params.entity_type != Some(EntityType::Ip) || value.len() > 64 {
            return Err(QueryError::Usage(
                "--normalized 目前只支持 ip 类型的完整规范值",
            ));
        }
        let input = CanonInput {
            raw: value,
            scope: Scope::NotScoped,
            worker_fingerprint: None,
        };
        let normalized = canonical(EntityType::Ip, &input)
            .ok()
            .filter(|normalized| normalized == value)
            .ok_or(QueryError::Usage("--normalized 须为完整规范 IP"))?;
        payload = PayloadSelector::NormalizedIp {
            value: normalized,
            canon_v: CANON_VERSION,
        };
    }
    Ok(QuerySelectors {
        entity_type: params.entity_type,
        state: params.state,
        source: params.evidence_source,
        payload,
        time: evidence_time(params)?,
        limit,
    })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Cursor {
    pub(crate) v: u8,
    pub(crate) binding: [u8; 32],
    pub(crate) graph: u64,
    pub(crate) project_revision: u64,
    pub(crate) global_revision: u64,
    pub(crate) position: Position,
}

impl Cursor {
    pub(crate) fn matches_binding(&self, expected: [u8; 32]) -> bool {
        Secret32::new(self.binding) == Secret32::new(expected)
    }
}

fn canonical_bytes(value: &impl Serialize) -> Result<Vec<u8>, QueryError> {
    let mut value = serde_json::to_value(value).map_err(|_| QueryError::Internal)?;
    value.sort_all_objects();
    serde_json::to_vec(&value).map_err(|_| QueryError::Internal)
}

pub(crate) fn selector_binding(
    ids: &HmacIds,
    command: &str,
    project: &str,
    selector: &impl Serialize,
) -> Result<[u8; 32], QueryError> {
    let bytes = canonical_bytes(selector)?;
    ids.labelled(
        "structured-search-selection-v1",
        &[command.as_bytes(), project.as_bytes(), &bytes],
    )
    .map_err(|_| QueryError::Internal)
}

fn cursor_mac(ids: &HmacIds, command: &str, bytes: &[u8]) -> Result<[u8; 32], QueryError> {
    ids.labelled("structured-search-page-v1", &[command.as_bytes(), bytes])
        .map_err(|_| QueryError::Usage(CURSOR_USAGE))
}

pub(crate) fn encode(ids: &HmacIds, command: &str, cursor: &Cursor) -> Result<String, QueryError> {
    let mut bytes = canonical_bytes(cursor)?;
    let tag = cursor_mac(ids, command, &bytes)?;
    bytes.extend_from_slice(&tag);
    let text = URL_SAFE_NO_PAD.encode(bytes);
    if text.len() > MAX_CURSOR {
        return Err(QueryError::Internal);
    }
    Ok(text)
}

pub(crate) fn decode(ids: &HmacIds, command: &str, text: &str) -> Result<Cursor, QueryError> {
    if text.len() > MAX_CURSOR {
        return Err(QueryError::Usage(CURSOR_USAGE));
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(text)
        .map_err(|_| QueryError::Usage(CURSOR_USAGE))?;
    let (body, tag) = bytes
        .split_at_checked(bytes.len().saturating_sub(32))
        .ok_or(QueryError::Usage(CURSOR_USAGE))?;
    let tag = Secret32::from_slice(tag).ok_or(QueryError::Usage(CURSOR_USAGE))?;
    if Secret32::new(cursor_mac(ids, command, body)?) != tag {
        return Err(QueryError::Usage(CURSOR_USAGE));
    }
    let cursor: Cursor =
        serde_json::from_slice(body).map_err(|_| QueryError::Usage(CURSOR_USAGE))?;
    if cursor.v != 1 {
        return Err(QueryError::Usage(CURSOR_USAGE));
    }
    Ok(cursor)
}

pub(crate) fn revision(view: &Query<'_>) -> Result<u64, SqlError> {
    if view.is_bounded() {
        return audit::qa_data_revision(view);
    }
    audit::count_events(view, &audit::EventFilter::default())
}

/// 有运行中的长操作（或无法证明没有）时，调用方不接受或发布跨请求游标。
pub(crate) fn live_operation(project: &Path, global: &Path) -> bool {
    project_has_live_ops(project).unwrap_or(true) || project_has_live_ops(global).unwrap_or(true)
}

/// 一次查询共两秒。核对证据用掉这么久以后，出处极多的实体按登记的处数算，不停在原处。
pub(crate) const CHECK_TIME: Duration = Duration::from_millis(700);

pub(crate) fn run_query(
    view: &Query<'_>,
    global: &Query<'_>,
    ids: &HmacIds,
    project: &str,
    params: &SearchQueryParams,
    selectors: &QuerySelectors,
) -> Result<SearchQuery, QueryError> {
    run_query_with_evidence(view, global, ids, project, params, selectors).map(|(data, _)| data)
}

pub(crate) fn run_query_with_evidence(
    view: &Query<'_>,
    global: &Query<'_>,
    ids: &HmacIds,
    project: &str,
    params: &SearchQueryParams,
    selectors: &QuerySelectors,
) -> Result<
    (
        SearchQuery,
        Vec<Option<clairmap_contracts::entity::GraphEvidence>>,
    ),
    QueryError,
> {
    let previous = params
        .cursor
        .as_deref()
        .map(|text| decode(ids, QUERY_COMMAND, text))
        .transpose()?;
    let global_revision = revision(global)?;
    let project_revision = revision(view)?;
    // 先判断库版本，资料删除或前缀集合改变后应从首页重来，而不是沿用旧选择器解析结果。
    if previous.as_ref().is_some_and(|p| {
        p.global_revision != global_revision || p.project_revision != project_revision
    }) {
        return Err(QueryError::StaleCursor);
    }
    let documents: Vec<_> = params
        .doc
        .as_deref()
        .map(|doc| ingest::search_resolve_document(view, doc))
        .transpose()
        .map_err(QueryError::Document)?
        .into_iter()
        .collect();
    let binding = selector_binding(
        ids,
        QUERY_COMMAND,
        project,
        &(
            ONTOLOGY_VERSION,
            ONTOLOGY_REVISION,
            CANON_VERSION,
            &documents,
            selectors,
        ),
    )?;
    if previous
        .as_ref()
        .is_some_and(|cursor| !cursor.matches_binding(binding))
    {
        return Err(QueryError::Usage(CURSOR_USAGE));
    }
    let default = Position::default();
    let start = previous
        .as_ref()
        .map_or(&default, |cursor| &cursor.position);
    let types: Vec<_> = selectors.entity_type.into_iter().collect();
    let filter = LiveEntityFilter {
        types: &types,
        state: selectors.state,
        evidence: EvidenceFilter {
            documents: &documents,
            source: selectors.source,
            time: selectors.time.range(),
            ..Default::default()
        },
        predicate: selectors.payload.predicate(),
    };
    let mut rows = 20_000u32;
    let mut bytes = 32 * 1024 * 1024usize;
    let until = Instant::now() + Duration::from_secs(2);
    let mut charge = |r, b| {
        let (Some(new_rows), Some(new_bytes)) = (rows.checked_sub(r), bytes.checked_sub(b)) else {
            return false;
        };
        rows = new_rows;
        bytes = new_bytes;
        Instant::now() <= until
    };
    let ((page, budget_stopped, skipped), generation, projection) =
        graph::with_snapshot(view, global, |snap| {
            snap.limit_checking(CHECK_TIME);
            if previous
                .as_ref()
                .is_some_and(|p| p.graph != snap.generation)
            {
                return Err(ReadError::StaleCursor);
            }
            let result = resolve::live_entity_page(
                snap,
                &filter,
                start,
                selectors.limit,
                true,
                &mut charge,
            )?;
            Ok((result, snap.generation, snap.projection()))
        })?;
    let mut evidence = Vec::new();
    let mut items = Vec::with_capacity(page.items.len());
    for item in page.items {
        items.push(item.summary.ok_or(QueryError::Internal)?);
        if view.is_bounded() {
            evidence.push(item.evidence);
        }
    }
    let next_cursor = page
        .next
        .map(|position| {
            encode(
                ids,
                QUERY_COMMAND,
                &Cursor {
                    v: 1,
                    binding,
                    graph: generation,
                    project_revision,
                    global_revision,
                    position,
                },
            )
        })
        .transpose()?;
    let mut gaps = Vec::new();
    // 现有发布路径没有可信观测事实的生产者；仍用快照中明确存有的权威时间做比较。
    if matches!(selectors.time, EvidenceTime::Observed { .. }) {
        gaps.push(SearchQueryGap::TrustedObservationProviderUnavailable);
    }
    if budget_stopped {
        gaps.push(SearchQueryGap::WorkBudgetExhausted);
    }
    Ok((
        SearchQuery {
            items,
            next_cursor,
            projection,
            gaps,
            skipped_entity_ids: skipped.into_iter().collect(),
        },
        evidence,
    ))
}

/// D160：同一快照批量取具有活跃支持的文档。仅查图，不读提及展示详情。
/// 键集未读完且预算不足时返回 Budget，而不是把未核实的文档当作没有支持。
pub(super) fn documents_with_entity(
    snap: &Snapshot<'_, '_>,
    documents: &[String],
    types: &[EntityType],
    state: Option<Status>,
    mut charge: impl FnMut(u32, usize) -> bool,
) -> resolve::ReadResult<BTreeSet<String>> {
    if documents.is_empty() {
        return Ok(BTreeSet::new());
    }
    let mut output = BTreeSet::new();
    let mut start = Position::default();
    let mut remaining: BTreeSet<_> = documents.iter().cloned().collect();
    while !remaining.is_empty() {
        let batch: Vec<_> = remaining.iter().cloned().collect();
        let filter = LiveEntityFilter {
            types,
            state,
            evidence: EvidenceFilter {
                documents: &batch,
                ..Default::default()
            },
            predicate: EntityPredicate::Any,
        };
        let (page, budget_stopped, _) =
            resolve::live_entity_page(snap, &filter, &start, 128, false, &mut charge)?;
        for item in page.items {
            for doc in item.documents {
                if remaining.remove(&doc) {
                    output.insert(doc);
                }
            }
        }
        if remaining.is_empty() {
            break;
        }
        if budget_stopped {
            return Err(ReadError::Budget);
        }
        let Some(next) = page.next else { break };
        start = next;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clairmap_contracts::entity::{ProjectionState, ProjectionStatus};
    use serde_json::json;

    use crate::infra::db::Tx;
    use crate::modules::ingest::test_support::{TestProject, ids_of, write_tx};

    #[test]
    fn sch_002_selectors_validate_shapes_without_echoing_inputs() {
        let parse = |v| validate_query(&serde_json::from_value(v).unwrap());
        assert!(
            parse(json!({"entity_type": "credential", "attr": ["credential_kind=password"]}))
                .is_ok()
        );
        assert!(parse(json!({"entity_type": "ip", "normalized": "2001:db8::1"})).is_ok());
        for params in [
            json!({"doc": "file:///合成秘密"}),
            json!({"doc": "doc_123"}),
            json!({"attr": ["credential_kind=password"]}),
            json!({"entity_type": "credential", "normalized": "合成秘密"}),
            json!({"entity_type": "ip", "normalized": "2001:0DB8::1"}),
            json!({"entity_type": "ip", "normalized": "192.0.2.1/24"}),
            json!({"entity_type": "credential", "attr": ["credential_kind=合成秘密"]}),
            json!({"entity_type": "credential", "attr": ["credential_kind=password", "credential_kind=pin"]}),
            json!({"entity_type": "credential", "attr": ["自由键=password"]}),
            json!({"observed_from": "2026-01-01T00:00:00Z"}),
            json!({"observed_from": "2026-01-01T00:00:00Z", "observed_until": "2026-01-01T00:00:00Z"}),
            json!({"evidence_hlc_from": "1:65536", "evidence_hlc_until": "2:0"}),
            json!({"evidence_hlc_from": "-1:0", "evidence_hlc_until": "2:0"}),
            json!({"evidence_hlc_from": "1:0", "evidence_hlc_until": "2:0", "observed_from": "2026-01-01T00:00:00Z", "observed_until": "2026-01-02T00:00:00Z"}),
            json!({"limit": 201}),
        ] {
            let Err(QueryError::Usage(reason)) = parse(params) else {
                panic!("选择器未拒绝")
            };
            assert!(!reason.contains("合成秘密"));
        }
        assert_eq!(utc_ms("1970-01-01T00:00:00.001Z"), Some(1));
        assert_eq!(utc_ms("1969-12-31T23:59:59.999Z"), Some(-1));
        assert_eq!(utc_ms("2000-02-29T00:00:00+00:00"), Some(951_782_400_000));
        assert_eq!(utc_ms("1900-02-29T00:00:00Z"), None);
        assert_eq!(utc_ms("2000-02-29T00:00:00.0001Z"), None);
        assert_eq!(utc_ms("2000-02-29T00:00:00-00:00"), None);
        assert_eq!(utc_ms("2000-02-29T00:00:00+08:00"), None);
    }

    #[test]
    fn sch_002_cursor_authentication_canonical_scope_and_revision() {
        let p = TestProject::new();
        let ids = ids_of(&p.session);
        let other = HmacIds::new(Secret32::new([42; 32]));
        let authored = |project: &str, selector: serde_json::Value| {
            selector_binding(&ids, QUERY_COMMAND, project, &selector).unwrap()
        };
        assert_eq!(
            authored(
                &p.project_id,
                json!({"time": {"until": 2, "from": 1}, "normalized": "192.0.2.1"})
            ),
            authored(
                &p.project_id,
                json!({"normalized": "192.0.2.1", "time": {"from": 1, "until": 2}})
            ),
        );
        assert_ne!(
            authored("另一个项目", json!({})),
            authored(&p.project_id, json!({}))
        );

        let mut params = SearchQueryParams {
            entity_type: Some(EntityType::Ip),
            normalized: Some("192.0.2.1".into()),
            ..Default::default()
        };
        let selectors = validate_query(&params).unwrap();
        let read = |params: &SearchQueryParams| {
            p.runtime
                .global
                .read(|global| {
                    Ok(p.session.db.read(|view| {
                        Ok(run_query(
                            view,
                            global,
                            &ids,
                            &p.project_id,
                            params,
                            &selectors,
                        ))
                    }))
                })
                .unwrap()
                .unwrap()
        };
        let result = read(&params).unwrap();
        assert!(result.items.is_empty() && result.next_cursor.is_none());
        assert_eq!(result.projection.state, ProjectionState::Current);
        // 生成同一真实快照上的有效位置，不保证此前确有结果。
        let cursor = p
            .runtime
            .global
            .read(|global| {
                Ok(p.session.db.read(|view| {
                    Ok(Cursor {
                        v: 1,
                        binding: selector_binding(
                            &ids,
                            QUERY_COMMAND,
                            &p.project_id,
                            &(
                                ONTOLOGY_VERSION,
                                ONTOLOGY_REVISION,
                                CANON_VERSION,
                                Vec::<String>::new(),
                                &selectors,
                            ),
                        )
                        .unwrap(),
                        graph: 0,
                        project_revision: revision(view)?,
                        global_revision: revision(global)?,
                        position: Position::new(
                            0,
                            vec!["ent_11111111111111111111111111111111".into()],
                        ),
                    })
                }))
            })
            .unwrap()
            .unwrap();
        let token = encode(&ids, QUERY_COMMAND, &cursor).unwrap();
        let mut visible = URL_SAFE_NO_PAD.decode(&token).unwrap();
        assert!(!String::from_utf8_lossy(&visible[..visible.len() - 32]).contains("192.0.2.1"));
        assert!(decode(&other, QUERY_COMMAND, &token).is_err());
        assert!(decode(&ids, "search.filter", &token).is_err());
        visible[0] ^= 1;
        assert!(decode(&ids, QUERY_COMMAND, &URL_SAFE_NO_PAD.encode(visible)).is_err());
        params.cursor = Some(token);
        assert!(read(&params).is_ok());
        let verify_position = |cursor: &Cursor| {
            let mut different = params.clone();
            different.cursor = Some(encode(&ids, QUERY_COMMAND, cursor).unwrap());
            read(&different)
        };
        let mut wrong_binding = cursor;
        wrong_binding.binding = authored(&p.project_id, json!({"state":"confirmed"}));
        assert!(matches!(
            verify_position(&wrong_binding),
            Err(QueryError::Usage(_))
        ));
        wrong_binding.binding = selector_binding(
            &ids,
            QUERY_COMMAND,
            &p.project_id,
            &(
                ONTOLOGY_VERSION,
                ONTOLOGY_REVISION,
                CANON_VERSION,
                Vec::<String>::new(),
                &selectors,
            ),
        )
        .unwrap();
        wrong_binding.graph += 1;
        assert!(matches!(
            verify_position(&wrong_binding),
            Err(QueryError::StaleCursor)
        ));
        write_tx(&p.session, |_| Ok::<(), SqlError>(()));
        assert!(matches!(read(&params), Err(QueryError::StaleCursor)));
        let observed = SearchQueryParams {
            observed_from: Some("1970-01-01T00:00:00Z".into()),
            observed_until: Some("1970-01-01T00:00:01Z".into()),
            ..Default::default()
        };
        let result = p
            .runtime
            .global
            .read(|global| {
                Ok(p.session.db.read(|view| {
                    Ok(run_query(
                        view,
                        global,
                        &ids,
                        &p.project_id,
                        &observed,
                        &validate_query(&observed).unwrap(),
                    ))
                }))
            })
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(
            result.gaps,
            [SearchQueryGap::TrustedObservationProviderUnavailable]
        );
    }

    const CREDS: &str = "ent_11111111111111111111111111111111";
    const MERGED: &str = "ent_22222222222222222222222222222222";
    const IP: &str = "ent_33333333333333333333333333333333";
    const NOISE: &str = "ent_00000000000000000000000000000000";
    const BLOCK: &str = "blk_11111111111111111111111111111111";

    fn add_doc(p: &TestProject, text: &str) -> String {
        let result = p
            .env
            .engine()
            .run_command("note.add", json!({"text": text, "no_parse": true}))
            .unwrap();
        assert!(result.error.is_none());
        result.data["document_id"].as_str().unwrap().into()
    }

    fn seed(tx: &mut Tx<'_>, a: &str, b: &str) -> Result<(), SqlError> {
        let client = tx.client_id().to_owned();
        for (basis, canonical, ty, value, state) in [
            (NOISE, NOISE, "credential", "fixture-empty", "candidate"),
            (CREDS, CREDS, "credential", "fixture-canonical", "confirmed"),
            (MERGED, CREDS, "credential", "fixture-member", "candidate"),
            (IP, IP, "ip", "192.0.2.11", "rejected"),
        ] {
            // xtask-allow(R1): 仅给隔离测试库写入合成事实，不是产品读路径。
            tx.execute("INSERT INTO ers_entity(id,entity_type,identity_kind,canon_v,normalized,label,canonical_id,state,confidence,sources_json,created_by,created_hlc) VALUES (?1,?2,'deterministic',1,?3,?3,?4,?5,0.8,'[\"rule\"]',?6,1)", &[basis.into(), ty.into(), value.into(), canonical.into(), state.into(), (&client).into()])?;
        }
        for (
            basis,
            canonical,
            ty,
            document,
            source,
            attr,
            observed,
            counter,
            normalized,
            canon_v,
        ) in [
            (
                CREDS,
                CREDS,
                "credential",
                a,
                "rule",
                r#"[{"name":"credential_kind","value":"password"}]"#,
                Some(10_i64),
                1_u32,
                "fixture-canonical",
                1,
            ),
            (
                MERGED,
                CREDS,
                "credential",
                b,
                "model",
                r#"[{"name":"credential_kind","value":"pin"}]"#,
                Some(20),
                2,
                "fixture-member",
                1,
            ),
            (IP, IP, "ip", a, "rule", "[]", None, 3, "192.0.2.11", 2),
            (
                IP,
                IP,
                "ip",
                b,
                "rule",
                "[]",
                None,
                4,
                "192.0.2.11",
                i64::from(CANON_VERSION),
            ),
        ] {
            let id = format!("men_{counter:032x}");
            let hlc = Hlc {
                wall_ms: 10,
                counter,
            }
            .pack()
            .unwrap();
            // xtask-allow(R1): 仅给隔离测试库写入合成事实，不是产品读路径。
            tx.execute("INSERT INTO ext_mention(mention_id,document_id,block_id,span_start,span_end,entity_type,raw,normalized,canon_v,extractor_id,extractor_version,confidence,attributes,created_by,created_hlc) VALUES (?1,?2,?3,0,4,?4,'fixture',?5,?6,'fixture','1',0.8,?7,?8,?9)", &[(&id).into(), document.into(), BLOCK.into(), ty.into(), normalized.into(), canon_v.into(), attr.into(), (&client).into(), hlc.into()])?;
            // xtask-allow(R1): 仅给隔离测试库写入合成事实，不是产品读路径。
            tx.execute("INSERT INTO ers_entity_mention(basis_entity_id,mention_id,support_role,document_id,evidence_generation,payload_revision,payload_revision_by,effective_entity_id,source,observed_ms,created_by,created_hlc) VALUES (?1,?2,'identity',?3,1,?4,?5,?6,?7,?8,?5,1)", &[basis.into(), (&id).into(), document.into(), hlc.into(), (&client).into(), canonical.into(), source.into(), observed.into()])?;
        }
        Ok(())
    }

    #[test]
    fn sch_002_intersects_same_live_support_and_batches_actual_documents() {
        let p = TestProject::new();
        let a = add_doc(&p, "证据夹具甲");
        let b = add_doc(&p, "证据夹具乙");
        let empty = add_doc(&p, "无支持文档");
        write_tx(&p.session, |tx| seed(tx, &a, &b));
        p.session
            .db
            .read(|view| {
                // 仅证据夹具：装配已经校验过的当前投影代次，不声称已接生产发布。
                let generation = |_: &str| Ok(Some(1));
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
                    &generation,
                    None,
                );
                let from = Hlc {
                    wall_ms: 10,
                    counter: 1,
                };
                let until = Hlc {
                    wall_ms: 10,
                    counter: 2,
                };
                let search = |predicate: EntityPredicate<'_>,
                              types: &[EntityType],
                              state: Option<Status>,
                              documents: &[String],
                              source: Option<Source>,
                              time: TimeRange|
                 -> Vec<String> {
                    let filter = LiveEntityFilter {
                        types,
                        state,
                        evidence: EvidenceFilter {
                            documents,
                            source,
                            time,
                            ..Default::default()
                        },
                        predicate,
                    };
                    let (page, cut, _) = resolve::live_entity_page(
                        &snap,
                        &filter,
                        &Position::default(),
                        50,
                        true,
                        |_, _| true,
                    )
                    .unwrap();
                    assert!(!cut && page.next.is_none());
                    page.items
                        .into_iter()
                        .map(|item| item.summary.unwrap().id)
                        .collect()
                };
                let cred = |kind, documents, source, time| {
                    search(
                        EntityPredicate::CredentialKind(kind),
                        &[EntityType::Credential],
                        Some(Status::Confirmed),
                        documents,
                        source,
                        time,
                    )
                };
                assert_eq!(
                    cred(
                        "password",
                        &[],
                        Some(Source::Rule),
                        TimeRange::Ingested { from, until }
                    ),
                    [CREDS]
                );
                assert!(cred("password", &[], Some(Source::Model), TimeRange::Any).is_empty());
                assert!(
                    cred("password", std::slice::from_ref(&b), None, TimeRange::Any).is_empty()
                );
                assert!(cred("pin", &[], None, TimeRange::Ingested { from, until }).is_empty());
                assert!(
                    cred(
                        "password",
                        &[],
                        None,
                        TimeRange::Observed {
                            from_ms: 11,
                            until_ms: 21
                        }
                    )
                    .is_empty()
                );
                assert_eq!(
                    cred(
                        "pin",
                        &[],
                        Some(Source::Model),
                        TimeRange::Observed {
                            from_ms: 20,
                            until_ms: 21
                        }
                    ),
                    [CREDS]
                );
                assert!(cred("pin", &[], Some(Source::Human), TimeRange::Any).is_empty());
                let ip = |documents, time| {
                    search(
                        EntityPredicate::NormalizedIp("192.0.2.11"),
                        &[EntityType::Ip],
                        Some(Status::Rejected),
                        documents,
                        None,
                        time,
                    )
                };
                assert!(ip(std::slice::from_ref(&a), TimeRange::Any).is_empty());
                assert_eq!(ip(std::slice::from_ref(&b), TimeRange::Any), [IP]);
                assert!(
                    ip(
                        &[],
                        TimeRange::Observed {
                            from_ms: 0,
                            until_ms: 1
                        }
                    )
                    .is_empty()
                );

                let documents = [a.clone(), b.clone(), empty.clone()];
                let types = [EntityType::Ip, EntityType::Credential];
                let mut work = 0;
                let matched = documents_with_entity(&snap, &documents, &types, None, |rows, _| {
                    work += rows;
                    true
                })
                .unwrap();
                assert_eq!(matched, BTreeSet::from([a.clone(), b.clone()]));
                assert!(work >= 3);
                assert!(
                    documents_with_entity(&snap, &documents, &[EntityType::Ip], None, |_, _| true)
                        .unwrap()
                        .is_empty()
                );
                assert!(matches!(
                    documents_with_entity(&snap, &documents, &types, None, |_, _| false),
                    Err(ReadError::Budget)
                ));

                let filter = LiveEntityFilter {
                    types: &[EntityType::Credential],
                    state: None,
                    evidence: EvidenceFilter::default(),
                    predicate: EntityPredicate::CredentialKind("password"),
                };
                let mut left = 2;
                let (page, cut, _) = resolve::live_entity_page(
                    &snap,
                    &filter,
                    &Position::default(),
                    50,
                    true,
                    |r, _| {
                        left -= i64::from(r);
                        left >= 0
                    },
                )
                .unwrap();
                assert!(cut && page.items.is_empty());
                let start = page.next.unwrap();
                assert_eq!(start.key, [NOISE]);
                let (page, cut, _) =
                    resolve::live_entity_page(&snap, &filter, &start, 50, true, |_, _| true)
                        .unwrap();
                assert!(!cut);
                assert_eq!(page.items[0].summary.as_ref().unwrap().id, CREDS);
                // 第一个就核不完的：出处极多就越过并报出编号，不停在原处；不多的照旧报错。
                let stuck = |plain| {
                    let mut left = 1;
                    resolve::with_test_counting(plain, 0, || {
                        resolve::live_entity_page(&snap, &filter, &start, 50, true, |r, _| {
                            left -= i64::from(r);
                            left >= -1
                        })
                    })
                };
                let (page, cut, skipped) = stuck(0).unwrap();
                assert!(cut && page.items.is_empty());
                assert_eq!(skipped.as_deref(), Some(CREDS));
                assert_eq!(page.next.unwrap().key, [CREDS]);
                assert!(matches!(stuck(1_000), Err(ReadError::Budget)));
                Ok(())
            })
            .unwrap();

        write_tx(&p.session, |tx| {
            tx.execute(
                // xtask-allow(R1): 仅给隔离测试库写入合成事实，不是产品读路径。
                "UPDATE ext_mention SET deleted=1 WHERE mention_id='men_00000000000000000000000000000002'",
                &[],
            )?;
            Ok::<(), SqlError>(())
        });
        p.session
            .db
            .read(|view| {
                let generation = |_: &str| Ok(Some(1));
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
                    &generation,
                    None,
                );
                let docs = [a, b];
                let matched =
                    documents_with_entity(&snap, &docs, &[EntityType::Credential], None, |_, _| {
                        true
                    })
                    .unwrap();
                // 不能把源已变动而尚未重算的归并类或其文档误标成当前匹配。
                assert!(matched.is_empty());
                assert_eq!(snap.projection().state, ProjectionState::Pending);
                Ok(())
            })
            .unwrap();
    }
}
