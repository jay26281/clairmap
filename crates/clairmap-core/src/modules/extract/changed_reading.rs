//! 证据和规则过期判断由抽取模块提供给批量重新解析。
use std::collections::BTreeMap;

use crate::infra::db::{Query, SqlError, hex_lower};
use crate::modules::{ingest, parse};

use super::FactProducer;
use super::rule_version::{FingerprintUse, cached_fingerprint};
use super::ruleset::{RulesetOptions, active_ruleset_with_options};
use super::{commit, store};

#[derive(Clone, Copy, Default)]
pub(crate) struct ReadingModelEvidence {
    pub(crate) header: bool,
    pub(crate) body_only: bool,
    pub(crate) body_committed: bool,
}

pub(crate) fn body_model_committed(view: &Query<'_>) -> Result<bool, SqlError> {
    crate::infra::db::meta_has_json_fields(
        view,
        "ext_fact_revisions_v1:",
        "$.model_note",
        "$.model_text",
    )
}

pub(crate) fn changed_reading_model_sources(
    view: &Query<'_>,
    sources: &[(String, u32)],
) -> Result<BTreeMap<String, ReadingModelEvidence>, SqlError> {
    let ids: Vec<_> = sources.iter().map(|(id, _)| id.clone()).collect();
    let mentions = store::changed_reading_model_sources(view, &ids)?;
    let stamps = commit::revisions_for(view, &ids)?;
    Ok(sources
        .iter()
        .map(|(id, generation)| {
            let (header, body_only) = mentions.get(id).copied().unwrap_or_default();
            let committed = |producer| {
                stamps
                    .get(id)
                    .and_then(|s| s.get(&producer))
                    .is_some_and(|s| s.generation == *generation)
            };
            (
                id.clone(),
                ReadingModelEvidence {
                    header: header || committed(FactProducer::ModelHeader),
                    body_only,
                    body_committed: committed(FactProducer::ModelNote)
                        || committed(FactProducer::ModelText),
                },
            )
        })
        .collect())
}

/// 解析结果已经换代，旧正文模型的分区尚未提交新代的结果。
pub(crate) fn changed_reading_model_followups(
    view: &Query<'_>,
    sources: Vec<(String, u32)>,
) -> Result<Vec<String>, SqlError> {
    let ids: Vec<_> = sources.iter().map(|(id, _)| id.clone()).collect();
    let stamps = commit::revisions_for(view, &ids)?;
    let gone = ingest::gone_among(view, ids.iter())?;
    Ok(sources
        .into_iter()
        .filter_map(|(id, generation)| {
            let pending = stamps.get(&id).is_some_and(|rows| {
                [FactProducer::ModelNote, FactProducer::ModelText]
                    .iter()
                    .any(|producer| {
                        rows.get(producer)
                            .is_some_and(|s| s.generation < generation)
                    })
            });
            (pending && !gone.contains(&id)).then_some(id)
        })
        .collect())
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

/// 只数这次已经写入抽取结果的资料。队列里退役的重复任务不会增加份数。
pub(crate) fn changed_reading_publications(
    view: &Query<'_>,
    documents: &[String],
    since: i64,
) -> Result<u64, SqlError> {
    store::published_since(view, documents, since)
}

pub(super) fn changed_extraction_current(
    view: &Query<'_>,
    document: &str,
    fingerprint: &str,
) -> Result<bool, SqlError> {
    let (Some(head), Some(state)) = (
        parse::extraction_ir(view, document)?,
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

pub(crate) fn changed_reading_stale(
    view: &Query<'_>,
    global: &Query<'_>,
    options: RulesetOptions,
) -> Result<Vec<StaleReading>, SqlError> {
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
            if parse::extraction_ir(view, doc)?.is_none() {
                continue;
            }
            if fp == &fingerprint
                && commit::revisions(view, doc)?
                    .get(&FactProducer::Rules)
                    .is_none_or(|stamp| stamp.revision == *revision)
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
