//! 同一项目快照内先核活出处/图支持，再做全文去重与排名；无词按文档 ID 接续。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;

use clairmap_contracts::{
    entity::{ProjectionState, ProjectionStatus},
    ingest::{DocKindFilter, DocParseStateFilter},
    ontology::OntologyPhase,
    parse_cmd::codes::task as parse_task,
    search::{SearchHit, SearchProjectState, SearchScope},
    search_filter::{
        SearchFilter, SearchFilterDocument, SearchFilterHit, SearchFilterParams,
        SearchFilterProject,
    },
};
use serde_json::json;

use crate::infra::{
    db::{Query, SqlError, enum_text},
    ids::HmacIds,
};
use crate::modules::{
    graph, ingest, navigation, note, parse,
    resolve::{Position, ReadError, Snapshot, full_id},
};

use super::{
    location,
    query::{self, CandidateFilter, Request, ResultPage, WorkBudget},
    store::Mapping,
    structured::{self, Cursor, QueryError},
};

const PAGE: u32 = 64;
const FILTER_COMMAND: &str = "search.filter";

pub(crate) struct Selectors {
    input: SearchFilterParams,
    imported: Option<Range<i64>>,
}

impl Selectors {
    pub(super) fn selects_category(&self) -> bool {
        self.input.category.is_some()
    }

    fn graph(&self) -> bool {
        !self.input.entity_type.is_empty() || self.input.entity_state.is_some()
    }

    fn origin(&self) -> bool {
        self.input.source.is_some() || self.imported.is_some()
    }

    fn origin_matches(&self, origin: &ingest::SearchProvenance) -> bool {
        self.input.source.as_ref().is_none_or(|expected| {
            effective_source(origin).is_some_and(|value| value.eq_ignore_ascii_case(expected))
        }) && self
            .imported
            .as_ref()
            .is_none_or(|range| range.contains(&(origin.created_hlc >> 16)))
    }
}

fn effective_source(origin: &ingest::SearchProvenance) -> Option<&str> {
    origin.source.as_deref().or(origin.origin_url.as_deref())
}

pub(crate) fn validate(params: &SearchFilterParams) -> Result<Selectors, QueryError> {
    let with_text = params.query.is_some() || params.stdin;
    if (params.query.is_some() && params.stdin)
        || params
            .query
            .as_deref()
            .is_some_and(|q| !super::valid_query(q))
        || (with_text && params.cursor.is_some())
        || (params.all_projects && (!with_text || params.project.is_some() || params.doc.is_some()))
    {
        return Err(QueryError::Usage(
            "跨项目需要关键词，不能同时选定项目或文档；只有无词筛选接受游标，关键词与 --stdin 互斥",
        ));
    }
    if !matches!(params.limit.unwrap_or(50), 1..=200)
        || params.file_type.len() > 64
        || params.entity_type.len() > 64
        || params.parse_state.len() > 7
    {
        return Err(QueryError::Usage("筛选项数量或 --limit 超出上限"));
    }
    if params
        .entity_type
        .iter()
        .any(|ty| ty.phase() != OntologyPhase::M1)
    {
        return Err(QueryError::Usage("此实体类型尚未启用"));
    }
    if params
        .cursor
        .as_ref()
        .is_some_and(|text| text.is_empty() || text.len() > 1536)
    {
        return Err(QueryError::Usage("游标无效或不属于此查询"));
    }
    let imported = match (&params.imported_from, &params.imported_until) {
        (None, None) => None,
        (Some(from), Some(until)) => Some(
            structured::utc_ms(from)
                .zip(structured::utc_ms(until))
                .filter(|(from, until)| from < until)
                .map(|(from, until)| from..until)
                .ok_or(QueryError::Usage(
                    "导入时间须为从早到晚的 RFC3339 UTC（至毫秒）区间",
                ))?,
        ),
        _ => return Err(QueryError::Usage("导入时间上下界必须成对提供")),
    };
    let mut input = SearchFilterParams {
        source: params.source.clone(),
        entity_type: params.entity_type.clone(),
        entity_state: params.entity_state,
        kind: params.kind,
        category: params.category.clone(),
        file_type: params.file_type.clone(),
        parse_state: params.parse_state.clone(),
        limit: params.limit,
        cursor: params.cursor.clone(),
        ..Default::default()
    };
    if let Some(source) = input.source.as_mut() {
        if source.trim().is_empty() || source.len() > 4096 || source.chars().any(char::is_control) {
            return Err(QueryError::Usage("资料来源选择器为空、超限或包含控制字符"));
        }
        source.make_ascii_lowercase();
    }
    for value in &mut input.file_type {
        let format = value.trim().trim_start_matches('.');
        if format.is_empty()
            || format.len() > 64
            || format.chars().any(char::is_control)
            || format.contains(['/', '\\'])
        {
            return Err(QueryError::Usage("文件格式选择器不合法；无扩展名用 -"));
        }
        *value = if format == "-" {
            String::new()
        } else {
            format.to_ascii_lowercase()
        };
    }
    input.file_type.sort_unstable();
    input.file_type.dedup();
    input
        .entity_type
        .sort_unstable_by_key(|value| enum_text(value).unwrap_or_default());
    input.entity_type.dedup();
    input
        .parse_state
        .sort_unstable_by_key(|value| value.as_status());
    input.parse_state.dedup();
    let selectors = Selectors { input, imported };
    if !with_text
        && !selectors.graph()
        && !selectors.origin()
        && params.doc.is_none()
        && params.kind.is_none()
        && !selectors.selects_category()
        && params.file_type.is_empty()
        && params.parse_state.is_empty()
    {
        return Err(QueryError::Usage("无关键词时请至少给一个资料或实体筛项"));
    }
    Ok(selectors)
}

struct Document {
    kind: DocKindFilter,
    file_type: String,
    origin: ingest::SearchProvenance,
    matching_origins: HashSet<String>,
}

fn format_of(file_name: Option<&str>) -> String {
    file_name
        .and_then(|name| name.rsplit_once('.'))
        .map_or_else(String::new, |(_, suffix)| suffix.to_ascii_lowercase())
}

fn origin_key(origin: &ingest::SearchProvenance) -> (i64, &str, i64, &str) {
    (
        origin.created_hlc,
        &origin.created_by,
        origin.ordinal,
        &origin.id,
    )
}

fn earlier_than(
    origin: &ingest::SearchProvenance,
    prior: &Option<ingest::SearchProvenance>,
) -> bool {
    prior
        .as_ref()
        .is_none_or(|existing| origin_key(origin) < origin_key(existing))
}

fn provenance_bytes(p: &ingest::SearchProvenance) -> usize {
    256 + [
        &p.file_name,
        &p.source,
        &p.origin_url,
        &p.referrer_url,
        &p.member_path,
    ]
    .into_iter()
    .filter_map(Option::as_ref)
    .map(String::len)
    .sum::<usize>()
}

fn document(
    view: &Query<'_>,
    id: &str,
    selectors: &Selectors,
    budget: &mut WorkBudget,
) -> Result<Option<Document>, ReadError> {
    let mut first = None;
    let mut matching = None;
    let mut matching_origins = HashSet::new();
    let mut after = String::new();
    loop {
        if budget.exhausted() {
            return Err(ReadError::Budget);
        }
        let page = ingest::search_provenance_after(view, id, &after, PAGE)?;
        let complete = page.len() < PAGE as usize;
        for origin in page {
            if !budget.charge(1, provenance_bytes(&origin)) {
                return Err(ReadError::Budget);
            }
            after.clone_from(&origin.id);
            if origin.note && note::search_version(view, id, Some(&origin.id))?.is_none() {
                continue;
            }
            let matches = selectors.origin_matches(&origin);
            if matches && selectors.origin() {
                matching_origins.insert(origin.id.clone());
            }
            if earlier_than(&origin, &first) {
                // 首个活出处决定种类和扩展名；与匹配来源的代表出处可能不同。
                if matches && selectors.origin() && earlier_than(&origin, &matching) {
                    matching = Some(origin.clone());
                }
                first = Some(origin);
            } else if matches && selectors.origin() && earlier_than(&origin, &matching) {
                matching = Some(origin);
            }
        }
        if complete {
            break;
        }
    }
    let Some(first) = first else {
        return Ok(None);
    };
    let kind = if first.note {
        DocKindFilter::Note
    } else {
        DocKindFilter::File
    };
    let file_type = format_of(first.file_name.as_deref());
    if selectors.input.kind.is_some_and(|filter| filter != kind)
        || (!selectors.input.file_type.is_empty()
            && !selectors.input.file_type.contains(&file_type))
    {
        return Ok(None);
    }
    let origin = if selectors.origin() {
        matching
    } else {
        Some(first)
    };
    Ok(origin.map(|origin| Document {
        kind,
        file_type,
        origin,
        matching_origins,
    }))
}

fn parse_state(value: Option<&str>) -> Result<DocParseStateFilter, SqlError> {
    use DocParseStateFilter::{Blocked, Failed, Held, Parsed, Pending, Unsupported};
    Ok(match value {
        None => DocParseStateFilter::None,
        Some("pending") => Pending,
        Some("parsed") => Parsed,
        Some("failed") => Failed,
        Some("unsupported") => Unsupported,
        Some("blocked") => Blocked,
        Some("held") => Held,
        Some(_) => return Err(SqlError::row_shape(0)),
    })
}

struct Facts<'a, 'db> {
    view: &'a Query<'db>,
    snapshot: Option<&'a Snapshot<'a, 'db>>,
    selectors: &'a Selectors,
    // 单项目按候选批次加载，只保留本命令预算内的摘要和筛选结果。
    docs: HashMap<String, Option<(Document, DocParseStateFilter)>>,
}

impl Facts<'_, '_> {
    fn load(
        &mut self,
        ids: Vec<String>,
        budget: &mut WorkBudget,
        want_parse: bool,
    ) -> Result<(), ReadError> {
        let ids: Vec<_> = ids
            .into_iter()
            .filter(|id| !self.docs.contains_key(id))
            .collect();
        let category_matches = self
            .selectors
            .input
            .category
            .as_deref()
            .map(|category| navigation::documents_with_category(self.view, &ids, category))
            .transpose()?;
        let mut matched = Vec::new();
        for id in ids {
            let facts = if category_matches
                .as_ref()
                .is_none_or(|ids| ids.contains(&id))
                && ingest::search_document(self.view, &id)?
            {
                document(self.view, &id, self.selectors, budget)?
            } else {
                None
            };
            if let Some(facts) = facts {
                matched.push((id, facts));
            } else {
                self.docs.insert(id, None);
            }
        }
        let ids: Vec<_> = matched.iter().map(|(id, _)| id.clone()).collect();
        let states: HashMap<_, _> = if want_parse || !self.selectors.input.parse_state.is_empty() {
            parse::document_parse_states(self.view, &ids)?
                .into_iter()
                .collect()
        } else {
            HashMap::new()
        };
        let mut eligible = Vec::new();
        matched.retain(|(id, _)| {
            let states_filter = &self.selectors.input.parse_state;
            if states_filter.is_empty()
                || states_filter
                    .iter()
                    .any(|state| state.as_status() == states.get(id).map(String::as_str))
            {
                eligible.push(id.clone());
                true
            } else {
                self.docs.insert(id.clone(), None);
                false
            }
        });
        let graph_matches = match self.snapshot {
            Some(snap) if !eligible.is_empty() => Some(structured::documents_with_entity(
                snap,
                &eligible,
                &self.selectors.input.entity_type,
                self.selectors.input.entity_state,
                |rows, bytes| budget.charge(rows, bytes),
            )?),
            _ => None,
        };
        for (id, facts) in matched {
            let value = if graph_matches
                .as_ref()
                .is_none_or(|items| items.contains(&id))
            {
                Some((facts, parse_state(states.get(&id).map(String::as_str))?))
            } else {
                None
            };
            self.docs.insert(id, value);
        }
        Ok(())
    }
}

struct TextFilter<'a, 'db> {
    request_doc: Option<&'a str>,
    facts: Facts<'a, 'db>,
}

impl CandidateFilter for TextFilter<'_, '_> {
    fn prepare(&mut self, page: &[Mapping], budget: &mut WorkBudget) -> Result<bool, SqlError> {
        let ids: BTreeSet<_> = page
            .iter()
            .filter(|m| m.visible && self.request_doc.is_none_or(|doc| m.document == doc))
            .map(|m| m.document.clone())
            .collect();
        match self.facts.load(ids.into_iter().collect(), budget, false) {
            Ok(()) => Ok(true),
            Err(ReadError::Budget) => Ok(false),
            Err(e) => Err(read_sql(e)),
        }
    }

    fn accepts(&self, m: &Mapping) -> bool {
        self.facts
            .docs
            .get(&m.document)
            .and_then(Option::as_ref)
            .is_some_and(|(doc, _)| {
                !self.facts.selectors.origin()
                    || !m.version.is_empty()
                    || doc.matching_origins.contains(&m.source)
            })
    }

    fn representative_required(&self) -> bool {
        !self.facts.selectors.origin()
    }
}

fn read_sql(e: ReadError) -> SqlError {
    match e {
        ReadError::Sql(error) => error,
        _ => SqlError::row_shape(0),
    }
}

pub(super) fn coverage(
    page: &ResultPage,
    projection: Option<ProjectionStatus>,
    parse_tasks_incomplete: Option<bool>,
    category_available: bool,
) -> SearchFilterProject {
    let status = &page.data.projects[0];
    SearchFilterProject {
        project_id: status.project_id.clone(),
        state: status.state,
        index: status.index.clone(),
        projection,
        reason: status.reason,
        budget: status.budget,
        no_effective_ir: status.no_effective_ir,
        parse_tasks_incomplete,
        category_available,
    }
}

pub(super) fn complete(status: &SearchFilterProject) -> bool {
    status.state == SearchProjectState::Searched
        && !status.budget
        && status.no_effective_ir != Some(true)
        && status
            .projection
            .as_ref()
            .is_none_or(|s| s.state == ProjectionState::Current)
}

/// 任务状态是独立提示；最新有效正文与最新尝试可能不同，故不拿任务数冒充漏索引条数。
pub(super) fn parse_coverage(
    view: &Query<'_>,
    page: &ResultPage,
    budget: &WorkBudget,
) -> Result<Option<bool>, SqlError> {
    let status = &page.data.projects[0];
    if status.no_effective_ir.is_some()
        || budget.exhausted()
        || status
            .index
            .as_ref()
            .is_none_or(|index| index.index_version.is_none())
    {
        return Ok(None);
    }
    Ok(Some(
        parse::status_report(view, None)?
            .tasks
            .iter()
            .any(|task| task.state != parse_task::DONE),
    ))
}

#[expect(
    clippy::too_many_arguments,
    reason = "快照、共享预算及部分输出在此共同接线"
)]
pub(super) fn text_snapshot(
    view: &Query<'_>,
    global: &Query<'_>,
    request: &Request<'_>,
    selectors: &Selectors,
    page: &mut ResultPage,
    projection: &mut Option<ProjectionStatus>,
    budget: &mut WorkBudget,
    mut accept: impl FnMut(SearchFilterHit, usize) -> bool,
) -> Result<(), SqlError> {
    let mut run = |snapshot: Option<&Snapshot<'_, '_>>| {
        *projection = snapshot.map(Snapshot::projection);
        let mut filter = TextFilter {
            request_doc: request.doc,
            facts: Facts {
                view,
                snapshot,
                selectors,
                docs: HashMap::new(),
            },
        };
        let mut hit_error = None;
        let result = query::visit_filtered(
            view,
            request,
            page,
            budget,
            &mut filter,
            |hit: SearchHit, verified_block, _| {
                let next = (|| {
                    let location = location::from_search_hit(view, &hit, verified_block)?
                        .ok_or_else(|| SqlError::row_shape(0))?;
                    let hit = SearchFilterHit {
                        project_id: hit.project_id,
                        document_id: hit.document_id,
                        kind: hit.kind,
                        field: hit.field,
                        location,
                        excerpt: hit.excerpt.ok_or_else(|| SqlError::row_shape(0))?,
                        matched: hit.matched.ok_or_else(|| SqlError::row_shape(0))?,
                    };
                    let size = json_size(&hit)?;
                    Ok::<_, SqlError>((hit, size))
                })();
                match next {
                    Ok((hit, size)) => accept(hit, size),
                    Err(e) => {
                        hit_error = Some(e);
                        false
                    }
                }
            },
        );
        *projection = snapshot.map(Snapshot::projection);
        result?;
        hit_error.map_or(Ok(()), Err)
    };
    if selectors.graph() {
        graph::with_snapshot(view, global, |snap| {
            snap.limit_checking(structured::CHECK_TIME);
            run(Some(snap)).map_err(ReadError::from)
        })
        .map_err(read_sql)
    } else {
        run(None)
    }
}

fn json_size(value: &impl serde::Serialize) -> Result<usize, SqlError> {
    serde_json::to_vec(value)
        .map(|v| v.len() + 1)
        .map_err(|_| SqlError::row_shape(0))
}

pub(crate) fn text(
    view: &Query<'_>,
    global: &Query<'_>,
    request: &Request<'_>,
    selectors: &Selectors,
    budget: &mut WorkBudget,
    output: &mut Option<SearchFilter>,
) -> Result<(), SqlError> {
    let category_available = navigation::category_available(view)?;
    let index = super::status(view)?;
    let no_ir = request
        .doc
        .map(|id| parse::search_generation(view, id).map(|g| g.is_none()))
        .transpose()?;
    let mut page = ResultPage::new(request, index, no_ir);
    let mut projection = None;
    let mut hits = Vec::new();
    let mut bytes = 1024;
    let result = text_snapshot(
        view,
        global,
        request,
        selectors,
        &mut page,
        &mut projection,
        budget,
        |hit, size| {
            bytes += size;
            if bytes > query::MAX_OUTPUT {
                return false;
            }
            hits.push(hit);
            true
        },
    );
    let parse_coverage = if result.is_ok() {
        parse_coverage(view, &page, budget)
    } else {
        Ok(None)
    };
    let status = coverage(
        &page,
        projection,
        parse_coverage.as_ref().copied().unwrap_or(None),
        category_available,
    );
    let more = page.data.more.filter(|value| *value || complete(&status));
    *output = Some(SearchFilter::Text {
        scope: SearchScope::Project,
        hits,
        projects: vec![status],
        not_visited_projects: 0,
        truncated: page.data.truncated,
        more,
    });
    result.and(parse_coverage.map(|_| ()))
}

pub(crate) fn truncated(output: &mut Option<SearchFilter>, project: &str) {
    let output = output.get_or_insert_with(|| SearchFilter::Text {
        scope: SearchScope::Project,
        hits: Vec::new(),
        projects: vec![SearchFilterProject {
            project_id: project.to_owned(),
            state: SearchProjectState::Budget,
            index: None,
            projection: None,
            reason: None,
            budget: true,
            no_effective_ir: None,
            parse_tasks_incomplete: None,
            category_available: false,
        }],
        not_visited_projects: 0,
        truncated: true,
        more: None,
    });
    if let SearchFilter::Text {
        projects,
        truncated,
        more,
        ..
    } = output
    {
        *truncated = true;
        projects[0].budget = true;
        if projects[0].state == SearchProjectState::Searched {
            projects[0].state = SearchProjectState::Budget;
        }
        *more = more.filter(|known| *known);
    }
}

struct DocumentPage {
    items: Vec<SearchFilterDocument>,
    after: Option<String>,
    budget: bool,
}

#[expect(
    clippy::too_many_arguments,
    reason = "资料页须同时保留快照、筛选条件和续读预算"
)]
fn document_page(
    view: &Query<'_>,
    snapshot: Option<&Snapshot<'_, '_>>,
    selectors: &Selectors,
    project: &str,
    doc: Option<&str>,
    start: &str,
    budget: &mut WorkBudget,
    timing: &crate::infra::db::ScanDeadline,
) -> Result<DocumentPage, ReadError> {
    let mut after = start.to_owned();
    let mut items = Vec::new();
    let mut bytes = 1024;
    let mut facts = Facts {
        view,
        snapshot,
        selectors,
        docs: HashMap::new(),
    };
    let limit = selectors.input.limit.unwrap_or(50) as usize;
    // 每页至多扫 1024 个文档；保留上次已核完的位置，即使一个命中也没有。
    // 要核图谱证据的先从一份起，逐批翻倍：有出处极多的实体时，一大批核不完就一份也给不出。
    let mut batch = if snapshot.is_some() { 1 } else { PAGE };
    let mut scanned = 0;
    while scanned < 1024 {
        let mut ids = Vec::new();
        let deadline = budget.deadline;
        let mut load = || {
            ids = match doc {
                Some(id) if after.is_empty() => vec![id.to_owned()],
                Some(_) => Vec::new(),
                None => ingest::search_document_ids(view, &after, batch)?,
            };
            if !budget.charge(ids.len() as u32, 128 * ids.len()) {
                return Err(ReadError::Budget);
            }
            facts.load(ids.clone(), budget, true)
        };
        let result = match deadline {
            Some(deadline) => {
                let mut result = Ok(());
                let interrupted = timing.run(deadline, || match load() {
                    Err(ReadError::Sql(error)) => Err(error),
                    other => {
                        result = other;
                        Ok(())
                    }
                })?;
                if interrupted {
                    Err(ReadError::Budget)
                } else {
                    result
                }
            }
            None => load(),
        };
        match result {
            // 续页里一份也没核完：报出来，不给原地不动的游标，照着翻的程序不会一直转。
            Err(ReadError::Budget) if !start.is_empty() && after == start => {
                return Err(ReadError::Budget);
            }
            Err(ReadError::Budget) => {
                return Ok(DocumentPage {
                    items,
                    after: (!after.is_empty()).then_some(after),
                    budget: true,
                });
            }
            Err(error) => return Err(error),
            Ok(()) => {}
        }
        if ids.is_empty() {
            return Ok(DocumentPage {
                items,
                after: None,
                budget: false,
            });
        }
        let at_end = ids.len() < batch as usize;
        scanned += ids.len();
        batch = (batch * 2).min(PAGE);
        for id in ids {
            if let Some(Some((doc, state))) = facts.docs.remove(&id) {
                let row = SearchFilterDocument {
                    project_id: project.to_owned(),
                    document_id: id.clone(),
                    kind: doc.kind,
                    file_type: doc.file_type,
                    parse_state: state,
                    provenance_id: doc.origin.id.clone(),
                    imported_ms: (doc.origin.created_hlc >> 16) as u64,
                    source: effective_source(&doc.origin).map(str::to_owned),
                    file_name: doc.origin.file_name,
                };
                let size = json_size(&row)?;
                if items.len() >= limit || bytes + size > query::MAX_OUTPUT {
                    return Ok(DocumentPage {
                        items,
                        after: Some(after),
                        budget: bytes + size > query::MAX_OUTPUT,
                    });
                }
                bytes += size;
                items.push(row);
            }
            after = id;
        }
        if at_end {
            return Ok(DocumentPage {
                items,
                after: None,
                budget: false,
            });
        }
    }
    Ok(DocumentPage {
        items,
        after: Some(after),
        budget: true,
    })
}

pub(crate) fn documents(
    view: &Query<'_>,
    global: &Query<'_>,
    ids: &HmacIds,
    project: &str,
    doc: Option<&str>,
    selectors: &Selectors,
    timing: &crate::infra::db::ScanDeadline,
) -> Result<SearchFilter, QueryError> {
    let p = &selectors.input;
    let previous = p
        .cursor
        .as_deref()
        .map(|text| structured::decode(ids, FILTER_COMMAND, text))
        .transpose()?;
    let project_revision = view.write_revision()?;
    let global_revision = global.write_revision()?;
    if previous.as_ref().is_some_and(|c| {
        c.project_revision != project_revision || c.global_revision != global_revision
    }) {
        return Err(QueryError::StaleCursor);
    }
    let doc = doc
        .map(|id| ingest::search_resolve_document(view, id))
        .transpose()
        .map_err(QueryError::Document)?;
    let mut bound_selectors = json!({
        "doc": doc, "entity_type": p.entity_type, "entity_state": p.entity_state, "kind": p.kind,
        "file_type": p.file_type, "parse_state": p.parse_state, "source": p.source,
        "imported": selectors.imported,
    });
    if let Some(category) = &p.category {
        bound_selectors["category"] = json!(category);
    }
    let binding = structured::selector_binding(ids, FILTER_COMMAND, project, &bound_selectors)?;
    if previous.as_ref().is_some_and(|cursor| {
        !cursor.matches_binding(binding)
            || cursor.position.segment != 0
            || cursor.position.key.len() != 1
            || !full_id(&cursor.position.key[0], "doc_")
    }) {
        return Err(QueryError::Usage("游标无效或不属于此查询"));
    }
    let run = |snapshot: Option<&Snapshot<'_, '_>>| {
        let graph = snapshot.map_or(0, |snap| snap.generation);
        if previous.as_ref().is_some_and(|c| c.graph != graph) {
            return Err(ReadError::StaleCursor);
        }
        let start = previous.as_ref().map_or("", |c| c.position.key[0].as_str());
        let mut budget = WorkBudget::new(WorkBudget::index_deadline());
        let page = document_page(
            view,
            snapshot,
            selectors,
            project,
            doc.as_deref(),
            start,
            &mut budget,
            timing,
        )?;
        Ok((page, graph, snapshot.map(Snapshot::projection)))
    };
    let (page, graph, projection) = if selectors.graph() {
        graph::with_snapshot(view, global, |snap| {
            snap.limit_checking(structured::CHECK_TIME);
            run(Some(snap))
        })
    } else {
        run(None)
    }
    .map_err(|e| match e {
        ReadError::StaleCursor => QueryError::StaleCursor,
        ReadError::Budget => QueryError::Budget,
        ReadError::Sql(e) => QueryError::Sql(e),
        ReadError::Usage => QueryError::Usage("资料筛选参数无效"),
    })?;
    let next_cursor = page
        .after
        .map(|after| {
            structured::encode(
                ids,
                FILTER_COMMAND,
                &Cursor {
                    v: 1,
                    binding,
                    graph,
                    project_revision,
                    global_revision,
                    position: Position::new(0, vec![after]),
                },
            )
        })
        .transpose()?;
    Ok(SearchFilter::Documents {
        scope: SearchScope::Project,
        documents: page.items,
        next_cursor,
        not_visited_projects: 0,
        truncated: page.budget,
        projects: vec![SearchFilterProject {
            project_id: project.to_owned(),
            state: if page.budget {
                SearchProjectState::Budget
            } else {
                SearchProjectState::Searched
            },
            index: None,
            projection,
            reason: None,
            budget: page.budget,
            no_effective_ir: None,
            parse_tasks_incomplete: None,
            category_available: navigation::category_available(view)?,
        }],
    })
}
