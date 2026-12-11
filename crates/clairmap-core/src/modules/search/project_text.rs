//! 单项目全文页复用索引和原值核对，同一快照生成权威定位。

use std::time::Instant;

use clairmap_contracts::search::{LocatedTextHit, SearchProjectText, SearchProjectTextParams};

use crate::infra::db::Query;
use crate::infra::ids::HmacIds;
use crate::modules::{ingest, parse, resolve::Position};

use super::structured::{self, Cursor, QueryError};
use super::{Request, ResultPage, WorkBudget, literal, location, query, status};

const COMMAND: &str = "search.project-text";

pub(crate) fn validate(params: &SearchProjectTextParams) -> Result<(), QueryError> {
    if !literal::valid_words(&params.query)
        || params.limit.is_some_and(|limit| !(1..=50).contains(&limit))
    {
        return Err(QueryError::Usage("关键词或每页条数超出限额"));
    }
    Ok(())
}

pub(crate) fn page(
    view: &Query<'_>,
    global: &Query<'_>,
    ids: &HmacIds,
    project: &str,
    params: &SearchProjectTextParams,
    deadline: Instant,
) -> Result<SearchProjectText, QueryError> {
    validate(params)?;
    let doc = params
        .document
        .as_deref()
        .map(|doc| ingest::search_resolve_document(view, doc))
        .transpose()
        .map_err(QueryError::Document)?;
    let revision = structured::revision(view)?;
    let global_revision = structured::revision(global)?;
    let binding =
        structured::selector_binding(ids, COMMAND, project, &("all_words", &doc, &params.query))?;
    let request = Request {
        project,
        doc: doc.as_deref(),
        query: &params.query,
        limit: params.limit.unwrap_or(20) as usize,
        masked: false,
        probe_more: true,
    };
    let index = status(view)?;
    let no_ir = doc
        .as_deref()
        .map(|d| parse::search_generation(view, d).map(|g| g.is_none()))
        .transpose()?;
    let mut output = ResultPage::new(&request, index, no_ir);
    if let Some(cursor) = params.cursor.as_deref() {
        let cursor = structured::decode(ids, COMMAND, cursor)?;
        if !cursor.matches_binding(binding) {
            return Err(QueryError::Usage("游标不属于此全文查询"));
        }
        if cursor.project_revision != revision || cursor.global_revision != global_revision {
            return Err(QueryError::StaleCursor);
        }
        output.before = match cursor.position.key.as_slice() {
            [key] if cursor.position.segment == 0 => key.parse().ok().filter(|key| *key > 0),
            _ => None,
        }
        .ok_or(QueryError::Usage("全文游标无效"))?;
    }
    let mut hits = Vec::new();
    let mut gap = false;
    let mut failure = None;
    query::visit_matching(
        view,
        &request,
        &mut output,
        &mut WorkBudget::new(deadline),
        &mut query::Unfiltered,
        Some(&literal::Words::new(&params.query)),
        |hit, block, _| {
            match location::from_search_hit(view, &hit, block) {
                Ok(Some(location)) => {
                    if let Some(excerpt) = hit.excerpt {
                        hits.push(LocatedTextHit {
                            kind: hit.kind,
                            location,
                            excerpt,
                        });
                    }
                }
                Ok(None) => gap = true,
                Err(error) => {
                    failure = Some(error);
                    return false;
                }
            }
            true
        },
    )?;
    if let Some(error) = failure {
        return Err(error.into());
    }
    let truncated = output.data.truncated || gap;
    let more = output.data.more;
    let next_cursor = output
        .last_delivered
        .filter(|_| truncated || more == Some(true))
        .map(|rid| {
            structured::encode(
                ids,
                COMMAND,
                &Cursor {
                    v: 1,
                    binding,
                    graph: 0,
                    project_revision: revision,
                    global_revision,
                    position: Position::new(0, vec![rid.to_string()]),
                },
            )
        })
        .transpose()?;
    let coverage = output.data.projects.remove(0);
    Ok(SearchProjectText {
        hits,
        coverage,
        truncated,
        more,
        next_cursor,
    })
}
