//! 用户指定的读取方式（D201）在 `ing_document` 与 `ing_item` 里的列（迁移 0005）。

use std::collections::BTreeMap;

use clairmap_contracts::ingest::{ReadAs, codes::method};

use super::to_u64;
use crate::infra::db::{Param, Query, SqlError, Tx};

/// 本批里某份资料对显式读法的处置：（处置，关联的解析任务）。
pub(crate) type Disposition = (String, Option<String>);

/// 资料有没有存着 `table`。没有指定、资料不存在或已注销都是 `false`。
pub(crate) fn chosen_table(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM ing_document \
         WHERE document_id = ?1 AND deleted = 0 AND read_as = ?2)",
        &[document.into(), ReadAs::Table.as_str().into()],
    )? == 1)
}

/// 里面存着 `table` 的资料。
pub(crate) fn chosen_among(
    view: &Query<'_>,
    documents: &[String],
) -> Result<Vec<String>, SqlError> {
    let ids = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        "SELECT d.document_id FROM json_each(?1) j CROSS JOIN ing_document d \
           ON d.document_id = j.value WHERE d.deleted = 0 AND d.read_as = ?2",
        &[ids.as_str().into(), ReadAs::Table.as_str().into()],
        |row| row.get_text(0),
    )
}

/// 各资料的字节数，只取图谱可能放不下的。
pub(crate) fn large_sizes(
    view: &Query<'_>,
    documents: &[String],
) -> Result<BTreeMap<String, u64>, SqlError> {
    if documents.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    Ok(view
        .query_all(
            "SELECT d.document_id, d.size FROM json_each(?1) j CROSS JOIN ing_document d \
               ON d.document_id = j.value WHERE d.deleted = 0",
            &[ids.as_str().into()],
            |row| Ok((row.get_text(0)?, to_u64(row.get_i64(1)?))),
        )?
        .into_iter()
        .filter(|(_, size)| crate::modules::graph::may_exceed(*size))
        .collect())
}

/// 存下选择：`table` 写入，`auto` 写回 NULL。
///
/// 没有生命周期行的资料拿 `updated_hlc` 当引用世代（`lifecycle::state`），而改读法不是退出或恢复：先把现有世代落成一行，
/// 免得更新元数据顺带作废旧的引用。证据是否仍有效由解析代次判断。同一事务里刚登记的资料世代不变，不必落行。
pub(crate) fn set_choice(
    tx: &mut Tx<'_>,
    document: &str,
    requested: ReadAs,
) -> Result<(), SqlError> {
    let client = tx.client_id().to_owned();
    let hlc = tx.hlc_packed();
    tx.execute(
        "INSERT INTO ing_doc_lifecycle (document_id, visibility, epoch_hlc, epoch_by) \
         SELECT document_id, 'current', coalesce(updated_hlc, created_hlc), \
                coalesce(updated_by, created_by) \
         FROM ing_document WHERE document_id = ?1 AND deleted = 0 \
           AND coalesce(updated_hlc, created_hlc) <> ?2 \
         ON CONFLICT(document_id) DO NOTHING",
        &[document.into(), hlc.into()],
    )?;
    let stored = (requested == ReadAs::Table).then_some(requested.as_str());
    tx.execute(
        "UPDATE ing_document SET read_as = ?2, updated_hlc = ?3, updated_by = ?4 \
         WHERE document_id = ?1 AND deleted = 0",
        &[
            document.into(),
            Param::from(stored),
            hlc.into(),
            client.as_str().into(),
        ],
    )?;
    Ok(())
}

/// 有效文件出处的文件名（磁盘文件与容器成员；随手记与备用数据流不支持指定，不在里面）。
pub(crate) fn file_names(view: &Query<'_>, document: &str) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT DISTINCT file_name FROM ing_provenance WHERE document_id = ?1 AND deleted = 0 \
         AND file_name IS NOT NULL AND method IN (?2, ?3, ?4)",
        &[
            document.into(),
            method::FILE.into(),
            method::FOLDER.into(),
            method::MEMBER.into(),
        ],
        |row| row.get_text(0),
    )
}

/// 本批里这份资料首个适用条目的处置。
pub(crate) fn batch_disposition(
    view: &Query<'_>,
    batch: &str,
    document: &str,
) -> Result<Option<Disposition>, SqlError> {
    view.query_opt(
        "SELECT read_as_outcome, read_as_task_id FROM ing_item \
         WHERE batch_id = ?1 AND document_id = ?2 AND read_as_outcome IS NOT NULL \
         ORDER BY seq, item_key LIMIT 1",
        &[batch.into(), document.into()],
        |row| Ok((row.get_text(0)?, row.get_opt_text(1)?)),
    )
}

/// 本批里这份资料已有处置的条目。
pub(crate) fn disposed_items(
    view: &Query<'_>,
    batch: &str,
    document: &str,
) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT item_key FROM ing_item \
         WHERE batch_id = ?1 AND document_id = ?2 AND read_as_outcome IS NOT NULL ORDER BY item_key",
        &[batch.into(), document.into()],
        |row| row.get_text(0),
    )
}

/// 给已写入的条目记处置。
pub(crate) fn set_disposition(
    tx: &mut Tx<'_>,
    batch: &str,
    item_key: &str,
    disposition: &Disposition,
) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE ing_item SET read_as_outcome = ?3, read_as_task_id = ?4 \
         WHERE batch_id = ?1 AND item_key = ?2",
        &[
            batch.into(),
            item_key.into(),
            disposition.0.as_str().into(),
            Param::from(disposition.1.as_deref()),
        ],
    )?;
    Ok(())
}

/// 本批各处置的资料数（按资料去重）。
pub(crate) fn disposition_totals(
    view: &Query<'_>,
    batch: &str,
) -> Result<Vec<(String, u64)>, SqlError> {
    view.query_all(
        "SELECT read_as_outcome, count(DISTINCT document_id) FROM ing_item \
         WHERE batch_id = ?1 AND read_as_outcome IS NOT NULL \
         GROUP BY read_as_outcome ORDER BY read_as_outcome",
        &[batch.into()],
        |row| Ok((row.get_text(0)?, to_u64(row.get_i64(1)?))),
    )
}

/// 一份资料在本批里的处置，连同现在存着的选择。
pub(crate) struct BatchDocument {
    pub(crate) document: String,
    pub(crate) outcome: String,
    /// 关联的解析任务。
    pub(crate) task: Option<String>,
    /// 现在存着 `table`；已注销的为假。
    pub(crate) table: bool,
}

/// 本批登记过处置的资料，按资料去重，取首个适用条目的处置（与 [`batch_disposition`] 相同）。
pub(crate) fn batch_documents(
    view: &Query<'_>,
    batch: &str,
) -> Result<Vec<BatchDocument>, SqlError> {
    view.query_all(
        "SELECT i.document_id, i.read_as_outcome, i.read_as_task_id, \
                coalesce(d.deleted = 0 AND d.read_as = ?2, 0) \
         FROM (SELECT document_id, read_as_outcome, read_as_task_id, \
                 row_number() OVER (PARTITION BY document_id ORDER BY seq, item_key) AS nth \
               FROM ing_item \
               WHERE batch_id = ?1 AND document_id IS NOT NULL AND read_as_outcome IS NOT NULL) i \
         LEFT JOIN ing_document d ON d.document_id = i.document_id \
         WHERE i.nth = 1 ORDER BY i.document_id",
        &[batch.into(), ReadAs::Table.as_str().into()],
        |row| {
            Ok(BatchDocument {
                document: row.get_text(0)?,
                outcome: row.get_text(1)?,
                task: row.get_opt_text(2)?,
                table: row.get_i64(3)? == 1,
            })
        },
    )
}

/// 本批读到内容、而选项对它的每个条目都不适用的资料数。
pub(crate) fn inapplicable_documents(view: &Query<'_>, batch: &str) -> Result<u64, SqlError> {
    Ok(to_u64(view.query_i64(
        "SELECT count(*) FROM (SELECT document_id FROM ing_item \
         WHERE batch_id = ?1 AND document_id IS NOT NULL \
         GROUP BY document_id HAVING max(read_as_outcome IS NOT NULL) = 0)",
        &[batch.into()],
    )?))
}

/// 重复条目：（资料，这次的路径，处置，现在是否存着 `table`）。
pub(crate) type DuplicateReading = (String, String, Option<String>, bool);

/// 可能“内容早已在库、读法不同”的条目。只取重复项里以 `.csv`、`.tsv` 交来的，和读法没有变化的。
pub(crate) fn duplicate_readings(
    view: &Query<'_>,
    batch: &str,
) -> Result<Vec<DuplicateReading>, SqlError> {
    view.query_all(
        "SELECT i.document_id, i.path, i.read_as_outcome, \
                coalesce(d.deleted = 0 AND d.read_as = ?2, 0) \
         FROM ing_item i LEFT JOIN ing_document d ON d.document_id = i.document_id \
         WHERE i.batch_id = ?1 AND i.status = 'duplicate' AND i.document_id IS NOT NULL \
           AND (i.read_as_outcome = 'unchanged' OR i.path LIKE '%.csv' OR i.path LIKE '%.tsv') \
         ORDER BY i.document_id, i.seq, i.item_key",
        &[batch.into(), ReadAs::Table.as_str().into()],
        |row| {
            Ok((
                row.get_text(0)?,
                row.get_text(1)?,
                row.get_opt_text(2)?,
                row.get_i64(3)? == 1,
            ))
        },
    )
}

/// 本批的资料连同从里面逐层展开出来的成员。
const TREE: &str = "WITH RECURSIVE tree(document_id) AS (\
     SELECT document_id FROM ing_item WHERE batch_id = ?1 AND document_id IS NOT NULL \
     UNION SELECT p.document_id FROM tree JOIN ing_provenance p \
       ON p.parent_document_id = tree.document_id AND p.method = 'member' AND p.deleted = 0)";

/// 本批压缩包（含嵌套）里已登记的 `.txt` 成员出处条数。
pub(crate) fn member_txt_provenances(view: &Query<'_>, batch: &str) -> Result<u64, SqlError> {
    Ok(to_u64(view.query_i64(
        &format!(
            "{TREE} SELECT count(*) FROM tree JOIN ing_provenance p \
             ON p.parent_document_id = tree.document_id \
             WHERE p.method = 'member' AND p.deleted = 0 \
               AND p.file_name LIKE '_%.txt'"
        ),
        &[batch.into()],
    )?))
}

/// 本批（含嵌套）里看文件名是压缩包的资料；展开没有由调用方按任务状态判断。
pub(crate) fn archives(
    view: &Query<'_>,
    batch: &str,
    extensions: &str,
) -> Result<Vec<String>, SqlError> {
    view.query_all(
        &format!(
            "{TREE} SELECT tree.document_id FROM tree WHERE EXISTS (\
               SELECT 1 FROM ing_provenance p JOIN json_each(?2) e \
               ON p.file_name LIKE '_%.' || e.value \
               WHERE p.document_id = tree.document_id AND p.deleted = 0) \
             ORDER BY tree.document_id"
        ),
        &[batch.into(), extensions.into()],
        |row| row.get_text(0),
    )
}
