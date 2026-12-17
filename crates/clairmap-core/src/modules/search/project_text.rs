//! 单项目全文查询在同一快照核对原值，并按资料的多词证据排序。

mod ranking;

use std::collections::{BTreeMap, HashSet};
use std::time::Instant;

use clairmap_contracts::search::{
    LocatedTextHit, SearchProjectText, SearchProjectTextParams, SearchProjectTextTruncation,
};

use crate::infra::db::{Query, ReadBudget, ScanDeadline};
use crate::infra::ids::HmacIds;
use crate::modules::{ingest, parse, resolve::Position};

use super::structured::{self, Cursor, QueryError};
use super::{Request, ResultPage, WorkBudget, literal, location, query, status};
use ranking::Witness;

const COMMAND: &str = "search.project-text";
pub(crate) const MATCH_VERSION: &str = "document-v2";
pub(crate) const SYNONYM_VERSION: &str = "synonyms-v1";
const MAX_CANDIDATES: u32 = 192;
const MAX_WINDOWS: usize = 96;
const MAX_SEED_ROWS: u32 = 96;
const MAX_ROWS_PER_GROUP_AND_DOCUMENT: u32 = 12;

pub(crate) enum ReadLimit<'a> {
    Command(&'a ScanDeadline),
    Tool {
        deadline: Option<Instant>,
        budget: &'a ReadBudget,
    },
}

pub(crate) fn validate(params: &SearchProjectTextParams) -> Result<(), QueryError> {
    if !literal::valid_words(&params.query)
        || literal::Words::new(&params.query).is_none()
        || params.limit.is_some_and(|limit| !(1..=50).contains(&limit))
    {
        return Err(QueryError::Usage("关键词、查询组或每页条数超出限额"));
    }
    Ok(())
}

pub(crate) fn page(
    view: &Query<'_>,
    global: &Query<'_>,
    ids: &HmacIds,
    project: &str,
    params: &SearchProjectTextParams,
    limit: ReadLimit<'_>,
) -> Result<SearchProjectText, QueryError> {
    validate(params)?;
    let words = literal::Words::new(&params.query).ok_or(QueryError::Usage("关键词无效"))?;
    let doc = params
        .document
        .as_deref()
        .map(|doc| ingest::search_resolve_document(view, doc))
        .transpose()
        .map_err(QueryError::Document)?;
    let revision = structured::revision(view)?;
    let global_revision = structured::revision(global)?;
    let binding = structured::selector_binding(
        ids,
        COMMAND,
        project,
        &(MATCH_VERSION, SYNONYM_VERSION, &doc, &params.query),
    )?;
    let previous = params
        .cursor
        .as_deref()
        .map(|cursor| structured::decode(ids, COMMAND, cursor))
        .transpose()?;
    if let Some(cursor) = &previous {
        if !cursor.matches_binding(binding) {
            return Err(QueryError::Usage("游标不属于此全文查询"));
        }
        if cursor.project_revision != revision || cursor.global_revision != global_revision {
            return Err(QueryError::StaleCursor);
        }
    }
    let request = Request {
        project,
        doc: doc.as_deref(),
        query: &params.query,
        limit: MAX_WINDOWS,
        masked: false,
        include_context: matches!(limit, ReadLimit::Command(_)),
        probe_more: true,
    };
    let index = status(view)?;
    let no_ir = doc
        .as_deref()
        .map(|d| parse::search_generation(view, d).map(|g| g.is_none()))
        .transpose()?;
    let mut output = ResultPage::new(&request, index, no_ir);
    let mut documents = BTreeMap::<String, Vec<Witness>>::new();
    let mut missing = false;
    let mut count = 0;
    let mut windows_limited = false;
    // 直接命令只给索引扫描计时。问答工具在外层安装自己的中断回调。
    let (deadline, read_budget) = match limit {
        ReadLimit::Command(_) => (WorkBudget::index_deadline(), None),
        ReadLimit::Tool { deadline, budget } => (deadline, Some(budget)),
    };
    let mut work = WorkBudget::new(deadline).with_row_limit(MAX_CANDIDATES);
    let mut collect = |request: &Request<'_>,
                       expression: &str,
                       candidate_limit: u32,
                       output: &mut ResultPage,
                       work: &mut WorkBudget| {
        let mut failure = None;
        query::visit_matching(
            view,
            request,
            output,
            work,
            &mut query::Unfiltered,
            Some(query::WordScan {
                words: &words,
                expression,
                candidate_limit,
            }),
            |hit, block, _, groups| {
                if count == MAX_WINDOWS {
                    windows_limited = true;
                    return false;
                }
                match location::from_search_hit(view, &hit, block) {
                    Ok(Some(location)) => {
                        if let Some(excerpt) = hit.excerpt {
                            documents.entry(hit.document_id).or_default().push(Witness {
                                hit: LocatedTextHit {
                                    kind: hit.kind,
                                    location,
                                    excerpt,
                                    context: hit.context,
                                    hidden: hit.hidden,
                                },
                                groups,
                            });
                            count += 1;
                        }
                    }
                    Ok(None) => missing = true,
                    Err(error) => {
                        failure = Some(error);
                        return false;
                    }
                }
                true
            },
        )?;
        failure.map_or(Ok(()), Err)
    };
    let mut scan = || {
        let mut expressions = words.expressions();
        if expressions.len() == 1 {
            return collect(
                &request,
                &expressions[0],
                MAX_CANDIDATES,
                &mut output,
                &mut work,
            );
        }
        let Some(state) = super::store::state(view)? else {
            return Ok(());
        };
        if !matches!(
            state.phase,
            clairmap_contracts::search::IndexState::Ready
                | clairmap_contracts::search::IndexState::Building
        ) || work.exhausted()
        {
            if work.exhausted() {
                output.truncate_for_budget(&work);
            }
            return Ok(());
        }
        // 先用最少的组找到候选资料。组内同义词不拆开比较频率。
        let mut frequencies = expressions
            .into_iter()
            .map(|expr| {
                super::store::sample_frequency(view, &expr, MAX_CANDIDATES + 1)
                    .map(|count| (count, expr))
            })
            .collect::<Result<Vec<_>, _>>()?;
        frequencies.sort_unstable();
        if frequencies[0].0 == 0 {
            output.data.more = (output.data.projects[0].state
                == clairmap_contracts::search::SearchProjectState::Searched)
                .then_some(false);
            return Ok(());
        }
        expressions = frequencies.into_iter().map(|(_, expr)| expr).collect();
        let docs = if let Some(document) = request.doc {
            vec![document.to_owned()]
        } else {
            let seeds = super::store::seed_documents(
                view,
                &state.epoch,
                &expressions[0],
                MAX_SEED_ROWS + 1,
            )?;
            if seeds.len() > MAX_SEED_ROWS as usize {
                output.truncate_at_total_limit();
            }
            work.charge(
                seeds.len().min(MAX_SEED_ROWS as usize) as u32,
                seeds.len() * 64,
            );
            let mut seen = HashSet::new();
            seeds
                .into_iter()
                .take(MAX_SEED_ROWS as usize)
                .flatten()
                .filter(|doc| seen.insert(doc.clone()))
                .collect()
        };
        for document in docs {
            if work.exhausted() {
                output.truncate_for_budget(&work);
                return Ok(());
            }
            let local = Request {
                doc: Some(&document),
                ..request
            };
            for expression in &expressions {
                output.start_scan();
                // 各组都有自己的窗口额度，避免长文档内的常见词占满全部候选。
                collect(
                    &local,
                    expression,
                    MAX_ROWS_PER_GROUP_AND_DOCUMENT,
                    &mut output,
                    &mut work,
                )?;
                if work.exhausted() {
                    output.truncate_for_budget(&work);
                    return Ok(());
                }
            }
        }
        if !output.data.truncated {
            output.data.more = Some(false);
        }
        Ok(())
    };
    let search = match (limit, deadline) {
        (ReadLimit::Command(timing), Some(at)) => timing.run(at, scan),
        _ => scan().map(|()| false),
    };
    let scan_incomplete = if read_budget.is_some_and(ReadBudget::exhausted) {
        true
    } else {
        search? || (read_budget.is_none() && output.data.truncated && work.timed_out())
    };
    if scan_incomplete {
        output.truncate();
    }
    if windows_limited || output.data.more == Some(true) {
        output.truncate_at_total_limit();
    }
    let (ranked, per_document_truncated) = ranking::flatten(documents, words.mask());
    use SearchProjectTextTruncation::{Other, PerDocumentWindowLimit, TotalLimit};
    let truncation_reasons = [
        per_document_truncated.then_some(PerDocumentWindowLimit),
        output.total_limit.then_some(TotalLimit),
        (output.other_truncation || missing).then_some(Other),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    let truncated = output.data.truncated || per_document_truncated || missing;
    let fingerprint = crate::infra::db::hex_lower(&structured::selector_binding(
        ids,
        COMMAND,
        project,
        &ranked.iter().map(|hit| &hit.location).collect::<Vec<_>>(),
    )?);
    let start: usize = match previous
        .as_ref()
        .map(|cursor| cursor.position.key.as_slice())
    {
        None => 0,
        Some([start, fingerprint_before]) if fingerprint_before == &fingerprint => start
            .parse()
            .ok()
            .filter(|n| *n > 0 && *n < ranked.len())
            .ok_or(QueryError::Usage("全文游标无效"))?,
        // 本次未扫完时，候选集的指纹变化不能证明游标失效，也不能从旧位置续读。
        _ if scan_incomplete => ranked.len(),
        _ => return Err(QueryError::StaleCursor),
    };
    let take = params.limit.unwrap_or(20) as usize;
    let has_next = start + take < ranked.len();
    let next_cursor = (has_next && !scan_incomplete)
        .then(|| {
            structured::encode(
                ids,
                COMMAND,
                &Cursor {
                    v: 1,
                    binding,
                    graph: 0,
                    project_revision: revision,
                    global_revision,
                    position: Position::new(0, vec![(start + take).to_string(), fingerprint]),
                },
            )
        })
        .transpose()?;
    let coverage = output.data.projects.remove(0);
    let more = if has_next {
        Some(true)
    } else if !truncated && output.data.more == Some(false) {
        Some(false)
    } else {
        None
    };
    Ok(SearchProjectText {
        hits: ranked.into_iter().skip(start).take(take).collect(),
        coverage,
        truncated,
        truncation_reasons,
        more,
        next_cursor,
    })
}
