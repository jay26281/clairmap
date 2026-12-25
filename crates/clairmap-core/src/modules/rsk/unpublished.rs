//! 没有算风险、风险停在上一次、图片没识别与没读全的资料：流水线状态、风险清单的覆盖、运行与导出的回执都用这一份说明。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::pipeline::{
    NotAnalyzedCause, NotAnalyzedCount, NotReadDocument, NotReadHint, NotReadKind, OcrSkippedHint,
    PartlyReadHint, UnpublishedDocument, UnpublishedHint, UnreadDocument,
};

use super::store;
use crate::{
    infra::{
        db::{Query, SqlError, has_migration},
        jobs::{self, JobKind, TaskState},
    },
    modules::{
        graph::{self, LimitCause},
        ingest, parse,
    },
};

/// 几种没读全、没算风险的说明，各处一起给。
#[derive(Default)]
pub(crate) struct Unread {
    pub(crate) unpublished: Option<UnpublishedHint>,
    pub(crate) ocr_skipped: Option<OcrSkippedHint>,
    pub(crate) partly_read: Option<PartlyReadHint>,
    pub(crate) not_read: Option<NotReadHint>,
}

impl Unread {
    /// 归档的项目照样说明结果不全，只是不给做不了的命令。
    pub(crate) fn read(view: &Query<'_>, project: &str, archived: bool) -> Result<Self, SqlError> {
        Self::with(view, project, archived, &parse::flagged(view)?)
    }

    /// 同上，没读全的已经扫过一遍。
    pub(crate) fn with(
        view: &Query<'_>,
        project: &str,
        archived: bool,
        flagged: &parse::Flagged,
    ) -> Result<Self, SqlError> {
        let mut out = Self {
            unpublished: hint(view, project)?,
            ocr_skipped: ocr_skipped(view, project, &flagged.ocr_skipped)?,
            partly_read: partly_read(view, &flagged.partly_read)?,
            not_read: not_read(view, project, flagged)?,
        };
        if archived {
            for row in out
                .unpublished
                .iter_mut()
                .flat_map(|hint| &mut hint.documents)
            {
                row.command = None;
            }
            if let Some(hint) = &mut out.ocr_skipped {
                hint.command = None;
                hint.retry_command = None;
            }
        }
        Ok(out)
    }
}

struct Row {
    row: graph::Unpublished,
    /// 用户指定按表格读、图谱放不下，改回来就能恢复。
    table: bool,
    reprocessing: bool,
    /// 从没发布过、也不在重新处理的，为什么没有算风险。
    cause: Option<NotAnalyzedCause>,
}

/// 没有这样的资料时为空。图谱最近一次没能更新的都算，不论原因，也不论以前发布过没有。
fn hint(view: &Query<'_>, project: &str) -> Result<Option<UnpublishedHint>, SqlError> {
    let failed = graph::unpublished(view)?;
    if failed.is_empty() {
        return Ok(None);
    }
    let ids: Vec<_> = failed.iter().map(|row| row.document.clone()).collect();
    let chosen = ingest::revertible(view, &ids)?;
    let reprocessing = jobs::reprocessing_among(view, &ids)?;
    let limits = graph::limit_causes(view)?;
    let mut rows = Vec::new();
    for mut row in failed {
        let reprocessing = reprocessing.contains(&row.document);
        // 不是因为太大的失败，改回读法没有用，不劝；选了表格而生效的仍是文本那一代（表格没解析成）的也一样。
        let table = chosen.contains(&row.document)
            && row.oversized(view)?
            && parse::read_as::current(view, &row.document)?
                .is_none_or(|reading| reading.is_table());
        // 从没发布过、正在重新处理的，段里已经写着待办；抽取失败的不改变追平，也不算在重新处理里。
        if reprocessing && !table && (!row.published || row.reason == graph::EXTRACT_FAILED) {
            continue;
        }
        let table = table && !reprocessing;
        let cause = (!row.published && !reprocessing)
            .then(|| cause(&row.reason, limits.get(&row.document).copied()));
        if table {
            row.reason = graph::OVER_LIMIT.into();
        }
        rows.push(Row {
            row,
            table,
            reprocessing,
            cause,
        });
    }
    if rows.is_empty() {
        return Ok(None);
    }
    rows.sort_by_key(|row| (!row.table, row.reprocessing));
    // 抽取失败的，图谱里仍是上一次的结果，别的资料不必等它。
    let held: Vec<_> = rows
        .iter()
        .filter(|row| row.row.published && row.row.reason != graph::EXTRACT_FAILED)
        .map(|row| row.row.document.clone())
        .collect();
    let mut counts = BTreeMap::new();
    for cause in rows.iter().filter_map(|row| row.cause) {
        *counts.entry(cause).or_insert(0) += 1;
    }
    let mut hint = UnpublishedHint {
        total: rows.len() as u64,
        tables: rows.iter().filter(|row| row.table).count() as u64,
        reprocessing: rows.iter().filter(|row| row.reprocessing).count() as u64,
        not_analyzed: counts.values().sum(),
        not_analyzed_by_cause: counts
            .into_iter()
            .map(|(cause, count)| NotAnalyzedCount { cause, count })
            .collect(),
        waiting_risk: sharing(view, &held)?,
        documents: Vec::new(),
    };
    for Row {
        row,
        table,
        reprocessing,
        cause,
    } in rows.into_iter().take(UnpublishedHint::LISTED)
    {
        hint.documents.push(UnpublishedDocument {
            file_name: ingest::pipeline_file_name(view, &row.document)?,
            // 算行数要读内容，状态会被反复查，只在 `doc show` 与导入回执里算。
            split: None,
            command: table.then(|| {
                format!(
                    "clairmap doc reparse {} --read-as auto --project {project}",
                    row.document
                )
            }),
            document_id: row.document,
            reason: row.reason,
            not_analyzed: cause,
            reprocessing,
        });
    }
    Ok(Some(hint))
}

/// 从没发布过的一份为什么没有算风险。图谱的失败原因逐个对应，没有专门说法的、旧版没记细分原因的归到“别的原因”。
fn cause(reason: &str, limit: Option<LimitCause>) -> NotAnalyzedCause {
    match reason {
        "partial_parse" => NotAnalyzedCause::PartialParse,
        "truncated_extraction" => NotAnalyzedCause::TruncatedExtraction,
        graph::EXTRACT_FAILED => NotAnalyzedCause::ExtractFailed,
        graph::OVER_LIMIT => match limit {
            Some(LimitCause::TooLarge) => NotAnalyzedCause::TooLarge,
            Some(LimitCause::MentionsDropped) => NotAnalyzedCause::TruncatedExtraction,
            Some(LimitCause::ValueInDocument | LimitCause::ValueInProject) => {
                NotAnalyzedCause::ValueTooFrequent
            }
            Some(LimitCause::Other) | None => NotAnalyzedCause::Other,
        },
        _ => NotAnalyzedCause::Other,
    }
}

/// 现行结果里图片没有识别文字的资料；没有时为空。
fn ocr_skipped(
    view: &Query<'_>,
    project: &str,
    skipped: &[String],
) -> Result<Option<OcrSkippedHint>, SqlError> {
    if skipped.is_empty() {
        return Ok(None);
    }
    // 上一次补做失败的，`--ocr-pending` 不再带上，要先重试。
    let failed: BTreeSet<_> = jobs::pipeline_failures(view, &[JobKind::Parse])?
        .into_iter()
        .map(|failure| failure.document)
        .collect();
    let failed = skipped.iter().filter(|id| failed.contains(*id)).count() as u64;
    Ok(Some(OcrSkippedHint {
        total: skipped.len() as u64,
        failed,
        documents: named(view, skipped)?,
        command: Some(format!(
            "clairmap parse run --ocr-pending --project {project}"
        )),
        retry_command: (failed != 0)
            .then(|| format!("clairmap parse run --retry-failed --project {project}")),
    }))
}

/// 有的部分没读出来、照常算了风险的资料；没有时为空。
fn partly_read(view: &Query<'_>, partly: &[String]) -> Result<Option<PartlyReadHint>, SqlError> {
    if partly.is_empty() {
        return Ok(None);
    }
    Ok(Some(PartlyReadHint {
        total: partly.len() as u64,
        documents: named(view, partly)?,
    }))
}

/// 没读成的与还不支持的；都没有时为空。任务做完了、却没有读到内容的也在内。
fn not_read(
    view: &Query<'_>,
    project: &str,
    flagged: &parse::Flagged,
) -> Result<Option<NotReadHint>, SqlError> {
    let mut kinds: BTreeMap<NotReadKind, Vec<String>> = BTreeMap::new();
    let marked: Vec<_> = flagged.unreadable.iter().chain(&flagged.unparsed).collect();
    let nothing_read = !parse::any_read(view, &marked, None)?;
    for (document, state) in parse::not_read(view)? {
        let kind = match state {
            TaskState::Blocked => NotReadKind::AwaitingPassword,
            TaskState::Held => NotReadKind::Held,
            TaskState::Unsupported => NotReadKind::Unsupported,
            _ => NotReadKind::ParseFailed,
        };
        kinds.entry(kind).or_default().push(document);
    }
    for (kind, documents) in [
        (NotReadKind::Unreadable, &flagged.unreadable),
        (NotReadKind::Unsupported, &flagged.unparsed),
    ] {
        if !documents.is_empty() {
            kinds
                .entry(kind)
                .or_default()
                .extend(documents.iter().cloned());
        }
    }
    let count = |kind| kinds.get(&kind).map_or(0, Vec::len) as u64;
    let all: u64 = kinds.values().map(|documents| documents.len() as u64).sum();
    if all == 0 {
        return Ok(None);
    }
    // 几种轮着取，哪一种都不会被排在前面的占满。
    let longest = kinds.values().map(Vec::len).max().unwrap_or(0);
    let mut listed: Vec<_> = (0..longest)
        .flat_map(|index| {
            kinds
                .iter()
                .filter_map(move |(kind, documents)| Some((*kind, documents.get(index)?)))
        })
        .take(UnpublishedHint::LISTED)
        .collect();
    listed.sort();
    let documents = listed
        .into_iter()
        .map(|(kind, document)| {
            Ok(NotReadDocument {
                file_name: ingest::pipeline_file_name(view, document)?,
                document_id: document.clone(),
                kind,
            })
        })
        .collect::<Result<Vec<_>, SqlError>>()?;
    let mut command = format!("clairmap parse status --failed --project {project}");
    // 这条命令缺省只列 100 份。
    if all > 100 {
        command.push_str(&format!(" --limit {}", all.min(10_000)));
    }
    Ok(Some(NotReadHint {
        total: all - count(NotReadKind::Unsupported),
        parse_failed: count(NotReadKind::ParseFailed),
        awaiting_password: count(NotReadKind::AwaitingPassword),
        held: count(NotReadKind::Held),
        unreadable: count(NotReadKind::Unreadable),
        macros_only: flagged.macros_only.len() as u64,
        unsupported: count(NotReadKind::Unsupported),
        nothing_read,
        unlisted: all - documents.len() as u64,
        documents,
        command,
    }))
}

fn named(view: &Query<'_>, ids: &[String]) -> Result<Vec<UnreadDocument>, SqlError> {
    ids.iter()
        .take(UnpublishedHint::LISTED)
        .map(|document_id| {
            Ok(UnreadDocument {
                file_name: ingest::pipeline_file_name(view, document_id)?,
                document_id: document_id.clone(),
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
