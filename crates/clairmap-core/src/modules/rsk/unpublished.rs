//! 没有算风险、风险停在上一次与图片没识别的资料：流水线状态、风险清单的覆盖、运行与导出的回执都用这一份说明。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::pipeline::{
    NotAnalyzedCause, NotAnalyzedCount, OcrSkippedHint, PartlyReadHint, UnpublishedDocument,
    UnpublishedHint, UnreadDocument,
};

use super::store;
use crate::{
    infra::db::{Query, SqlError, has_migration},
    modules::{extract, graph, ingest, parse, resolve},
};

/// 没有这样的资料时为空。图谱最近一次没能更新的都算，不论原因，也不论以前发布过没有。
pub(crate) fn hint(view: &Query<'_>, project: &str) -> Result<Option<UnpublishedHint>, SqlError> {
    let failed = graph::unpublished(view)?;
    if failed.is_empty() {
        return Ok(None);
    }
    let ids: Vec<_> = failed.iter().map(|row| row.document.clone()).collect();
    let tables = ingest::revertible(view, &ids)?;
    let mut rows = failed;
    rows.sort_by_key(|row| !tables.contains(&row.document));
    let held: Vec<_> = rows
        .iter()
        .filter(|row| row.published)
        .map(|row| row.document.clone())
        .collect();
    let mut frequent = extract::FrequentValues::new(resolve::MAX_SUPPORTS);
    let mut causes = BTreeMap::new();
    let mut counts = BTreeMap::new();
    for row in rows.iter().filter(|row| !row.published) {
        let cause = cause(view, row, &mut frequent)?;
        *counts.entry(cause).or_insert(0) += 1;
        causes.insert(row.document.clone(), cause);
    }
    let mut hint = UnpublishedHint {
        total: rows.len() as u64,
        tables: rows
            .iter()
            .filter(|row| tables.contains(&row.document))
            .count() as u64,
        not_analyzed: causes.len() as u64,
        not_analyzed_by_cause: counts
            .into_iter()
            .map(|(cause, count)| NotAnalyzedCount { cause, count })
            .collect(),
        waiting_risk: sharing(view, &held)?,
        documents: Vec::new(),
    };
    for row in rows.into_iter().take(UnpublishedHint::LISTED) {
        let not_analyzed = causes.get(&row.document).copied();
        let split =
            if tables.contains(&row.document) || not_analyzed == Some(NotAnalyzedCause::TooLarge) {
                graph::split_table(view, &row.document)?
            } else {
                None
            };
        hint.documents.push(UnpublishedDocument {
            file_name: ingest::pipeline_file_name(view, &row.document)?,
            command: tables.contains(&row.document).then(|| {
                format!(
                    "clairmap doc reparse {} --read-as auto --project {project}",
                    row.document
                )
            }),
            document_id: row.document,
            reason: row.reason,
            not_analyzed,
            split,
        });
    }
    Ok(Some(hint))
}

/// 从没发布过的一份为什么没有算风险。图谱的失败原因逐个对应，新加的没有说法的归到“别的原因”。
fn cause(
    view: &Query<'_>,
    row: &graph::Unpublished,
    frequent: &mut extract::FrequentValues,
) -> Result<NotAnalyzedCause, SqlError> {
    Ok(match row.reason.as_str() {
        "partial_parse" => NotAnalyzedCause::PartialParse,
        "truncated_extraction" => NotAnalyzedCause::TruncatedExtraction,
        graph::EXTRACT_FAILED => NotAnalyzedCause::ExtractFailed,
        "budget_exceeded" if row.mentions_dropped(view)? => NotAnalyzedCause::TruncatedExtraction,
        "budget_exceeded" if row.too_large(view)? => NotAnalyzedCause::TooLarge,
        "budget_exceeded" if frequent.any_in(view, &row.document)? => {
            NotAnalyzedCause::ValueTooFrequent
        }
        _ => NotAnalyzedCause::Other,
    })
}

/// 现行结果里图片没有识别文字的资料；没有时为空。
pub(crate) fn ocr_skipped(
    view: &Query<'_>,
    project: &str,
) -> Result<Option<OcrSkippedHint>, SqlError> {
    let (total, ids) = parse::ocr_skipped(view, UnpublishedHint::LISTED as u64)?;
    if total == 0 {
        return Ok(None);
    }
    Ok(Some(OcrSkippedHint {
        total,
        documents: named(view, ids)?,
        command: format!("clairmap parse run --ocr-pending --project {project}"),
    }))
}

/// 有的部分没读出来、照常算了风险的资料；没有时为空。
pub(crate) fn partly_read(view: &Query<'_>) -> Result<Option<PartlyReadHint>, SqlError> {
    let (total, ids) = parse::partly_read(view, UnpublishedHint::LISTED as u64)?;
    if total == 0 {
        return Ok(None);
    }
    Ok(Some(PartlyReadHint {
        total,
        documents: named(view, ids)?,
    }))
}

fn named(view: &Query<'_>, ids: Vec<String>) -> Result<Vec<UnreadDocument>, SqlError> {
    ids.into_iter()
        .map(|document_id| {
            Ok(UnreadDocument {
                file_name: ingest::pipeline_file_name(view, &document_id)?,
                document_id,
            })
        })
        .collect()
}

/// 与这些资料登记过相同风险输入（同一口令、账号等）的，加上已经在等它们发布的别的资料数。
fn sharing(view: &Query<'_>, documents: &[String]) -> Result<u64, SqlError> {
    if documents.is_empty() || !has_migration(view, "rsk", 1)? {
        return Ok(0);
    }
    let mut keys = store::input_keys(view, documents)?;
    keys.remove("project_pii");
    let own: BTreeSet<_> = documents.iter().collect();
    let mut sharing = store::input_documents(view, &keys)?;
    sharing.extend(store::documents_waiting_on(view, documents)?);
    Ok(sharing
        .iter()
        .filter(|document| !own.contains(document))
        .count() as u64)
}
