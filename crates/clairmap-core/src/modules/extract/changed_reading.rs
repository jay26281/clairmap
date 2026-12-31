//! 证据和规则过期判断由抽取模块提供给批量重新解析。
use std::collections::BTreeSet;

use crate::infra::db::{Query, SqlError, hex_lower};
use crate::infra::jobs::{self, JobKind, TaskState};
use crate::modules::{ingest, parse};

use super::FactProducer;
use super::rule_version::{FingerprintUse, cached_fingerprint};
use super::ruleset::{RulesetOptions, active_ruleset_with_options};
use super::{commit, store};

pub(crate) fn changed_reading_model_sources(
    view: &Query<'_>,
    document: &str,
) -> Result<(bool, bool), SqlError> {
    store::changed_reading_model_sources(view, document)
}

/// 新解析代次上已有正文模型抽取的提交证明。
pub(crate) fn changed_reading_model_current(
    view: &Query<'_>,
    document: &str,
    generation: u32,
) -> Result<bool, SqlError> {
    Ok(commit::revisions(view, document)?
        .iter()
        .any(|(producer, stamp)| {
            matches!(producer, FactProducer::ModelNote | FactProducer::ModelText)
                && stamp.generation == generation
        }))
}

pub(crate) struct StaleReading {
    pub(crate) document: String,
    extracted_hlc: i64,
}

pub(crate) fn changed_reading_still_stale(
    view: &Query<'_>,
    row: &StaleReading,
) -> Result<bool, SqlError> {
    Ok(store::state_of(view, &row.document)?
        .is_some_and(|state| state.extracted_hlc == row.extracted_hlc))
}

pub(super) fn changed_extraction_current(
    view: &Query<'_>,
    document: &str,
    fingerprint: &str,
) -> Result<bool, SqlError> {
    let (Some(head), Some(state)) = (
        parse::current_ir(view, document)?,
        store::state_of(view, document)?,
    ) else {
        return Ok(false);
    };
    Ok(head.generation == state.parse_generation
        && state.ruleset_fp == fingerprint
        && commit::revisions(view, document)?
            .get(&FactProducer::Rules)
            .is_some_and(|stamp| {
                stamp.generation == state.parse_generation && stamp.revision == state.extracted_hlc
            }))
}

pub(crate) fn changed_reading_stale<'a>(
    view: &Query<'_>,
    global: &Query<'_>,
    options: RulesetOptions,
    excluded: impl IntoIterator<Item = &'a String>,
) -> Result<Vec<StaleReading>, SqlError> {
    let excluded: BTreeSet<_> = excluded.into_iter().collect();
    let fingerprint =
        cached_fingerprint(global, view, FingerprintUse::Extraction(options), || {
            Ok(hex_lower(
                &active_ruleset_with_options(global, Some(view), options)?
                    .ruleset
                    .fingerprint(),
            ))
        })?;
    let mut stale = std::collections::BTreeMap::new();
    let mut after: Option<String> = None;
    loop {
        let page = store::rule_states_page(view, after.as_deref(), 256)?;
        if page.is_empty() {
            break;
        }
        for (doc, fp, revision) in &page {
            if excluded.contains(doc) || parse::current_ir(view, doc)?.is_none() {
                continue;
            }
            if fp == &fingerprint
                && commit::revisions(view, doc)?
                    .get(&FactProducer::Rules)
                    .is_none_or(|stamp| stamp.revision == *revision)
            {
                continue;
            }
            if jobs::latest_task(view, doc)?.is_some_and(|task| {
                matches!(
                    task.state,
                    TaskState::Queued | TaskState::Running | TaskState::Held | TaskState::Blocked
                )
            }) || jobs::latest_task_of(view, JobKind::Extract, doc)?
                .is_some_and(|task| task.state == TaskState::Running)
            {
                continue;
            }
            stale.insert(doc.clone(), *revision);
        }
        after = page.last().map(|(id, _, _)| id.clone());
    }
    for gone in ingest::gone_among(view, stale.keys())? {
        stale.remove(&gone);
    }
    Ok(stale
        .into_iter()
        .map(|(document, extracted_hlc)| StaleReading {
            document,
            extracted_hlc,
        })
        .collect())
}
