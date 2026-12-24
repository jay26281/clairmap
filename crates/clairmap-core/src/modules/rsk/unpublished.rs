//! 图谱放不下新结果的资料与被它们连累的风险：流水线状态、风险清单的覆盖都用这一份说明。

use std::collections::BTreeSet;

use clairmap_contracts::pipeline::{UnpublishedDocument, UnpublishedHint};

use super::store;
use crate::{
    infra::{
        db::{Query, SqlError, has_migration},
        jobs,
    },
    modules::{graph, ingest, parse},
};

/// 没有这样的资料时为空。用户指定按表格读而放不下的都算，别的只在以前发布过（会连累别人）时算。
pub(crate) fn hint(view: &Query<'_>, project: &str) -> Result<Option<UnpublishedHint>, SqlError> {
    let failed = graph::unpublished(view)?;
    if failed.is_empty() {
        return Ok(None);
    }
    let ids: Vec<_> = failed.iter().map(|row| row.document.clone()).collect();
    let chosen = ingest::revertible(view, &ids)?;
    let reprocessing = jobs::reprocessing_among(view, &ids)?;
    let mut rows = Vec::new();
    for mut row in failed {
        let reprocessing = reprocessing.contains(&row.document);
        // 不是因为太大的失败，改回读法没有用，不劝；选了表格而生效的仍是文本那一代（表格没解析成）的也一样。
        let table = chosen.contains(&row.document)
            && row.oversized(view)?
            && parse::read_as::current(view, &row.document)?
                .is_none_or(|reading| reading.is_table());
        if !row.published && !table {
            continue;
        }
        let table = table && !reprocessing;
        if table {
            row.reason = graph::OVER_LIMIT.into();
        }
        rows.push(Row {
            table,
            reprocessing,
            row,
        });
    }
    if rows.is_empty() {
        return Ok(None);
    }
    rows.sort_by_key(|row| (!row.table, row.reprocessing));
    let held: Vec<_> = rows
        .iter()
        .filter(|row| row.row.published)
        .map(|row| row.row.document.clone())
        .collect();
    let mut hint = UnpublishedHint {
        total: rows.len() as u64,
        tables: rows.iter().filter(|row| row.table).count() as u64,
        reprocessing: rows.iter().filter(|row| row.reprocessing).count() as u64,
        waiting_risk: sharing(view, &held)?,
        documents: Vec::new(),
    };
    for Row {
        row,
        table,
        reprocessing,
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
            reprocessing,
        });
    }
    Ok(Some(hint))
}

struct Row {
    row: graph::Unpublished,
    /// 用户指定按表格读、图谱放不下，改回来就能恢复。
    table: bool,
    reprocessing: bool,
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
