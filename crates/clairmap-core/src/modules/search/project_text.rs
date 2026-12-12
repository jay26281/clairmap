//! 单项目全文查询在同一快照核对原值，并按资料的多词证据排序。

mod ranking;

use std::collections::BTreeMap;
use std::time::Instant;

use clairmap_contracts::search::{LocatedTextHit, SearchProjectText, SearchProjectTextParams};

use crate::infra::db::{Query, ReadBudget, ScanDeadline};
use crate::infra::ids::HmacIds;
use crate::modules::{ingest, parse, resolve::Position};

use super::structured::{self, Cursor, QueryError};
use super::{Request, ResultPage, WorkBudget, literal, location, query, status};
use ranking::Witness;

const COMMAND: &str = "search.project-text";
pub(crate) const MATCH_VERSION: &str = "document-v1";
pub(crate) const SYNONYM_VERSION: &str = "synonyms-v1";
const MAX_CANDIDATES: u32 = 192;
const MAX_WINDOWS: usize = 96;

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
    // 直接命令只给索引扫描计时。问答工具在外层安装自己的中断回调。
    let (deadline, read_budget) = match limit {
        ReadLimit::Command(_) => (WorkBudget::index_deadline(), None),
        ReadLimit::Tool { deadline, budget } => (deadline, Some(budget)),
    };
    let mut work = WorkBudget::new(deadline).with_row_limit(MAX_CANDIDATES);
    let mut scan = || {
        let mut failure = None;
        query::visit_matching(
            view,
            &request,
            &mut output,
            &mut work,
            &mut query::Unfiltered,
            Some(&words),
            |hit, block, _, groups| {
                if count == MAX_WINDOWS {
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
    let search = match (limit, deadline) {
        (ReadLimit::Command(timing), Some(at)) => timing.run(at, scan),
        _ => scan().map(|()| false),
    };
    let timed_out = if read_budget.is_some_and(ReadBudget::exhausted) {
        output.truncate();
        false
    } else {
        search? || (read_budget.is_none() && output.data.truncated && work.timed_out())
    };
    if timed_out || output.data.more == Some(true) {
        output.truncate();
    }
    let (ranked, per_document_truncated) = ranking::flatten(documents, words.mask());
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
        _ if timed_out => ranked.len(),
        _ => return Err(QueryError::StaleCursor),
    };
    let take = params.limit.unwrap_or(20) as usize;
    let has_next = start + take < ranked.len();
    let next_cursor = (has_next && !timed_out)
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
        more,
        next_cursor,
    })
}
