use crate::infra::db::{Param, Query, Row, SqlError};

use super::IngestError;

pub(crate) fn search_document(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    let current = super::lifecycle::current_clause(view)?;
    Ok(view.query_i64(
        &format!("SELECT EXISTS(SELECT 1 FROM ing_document d WHERE d.document_id=?1 AND d.deleted=0 {current})"),
        &[document.into()],
    )? == 1)
}

/// 已经删掉、不在用的全部资料。登记的行只打墓碑、不删，都在这张表里；通常很少，多数项目一份也没有。
pub(crate) fn gone_documents(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    let current = super::lifecycle::current_clause(view)?;
    view.query_all(
        &format!(
            "SELECT d.document_id FROM ing_document d WHERE NOT (d.deleted=0 {current})
             ORDER BY d.document_id"
        ),
        &[],
        |row| row.get_text(0),
    )
}

/// `documents` 里已经删掉、不在用的那几份。
pub(crate) fn gone_among<'a>(
    view: &Query<'_>,
    documents: impl IntoIterator<Item = &'a String>,
) -> Result<Vec<String>, SqlError> {
    let current = super::lifecycle::current_clause(view)?;
    let documents: Vec<_> = documents.into_iter().collect();
    let ids = serde_json::to_string(&documents).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        &format!(
            "SELECT value FROM json_each(?1) WHERE NOT EXISTS(
               SELECT 1 FROM ing_document d WHERE d.document_id=value AND d.deleted=0 {current})"
        ),
        &[ids.as_str().into()],
        |row| row.get_text(0),
    )
}

pub(crate) fn search_document_ids(
    view: &Query<'_>,
    after: &str,
    limit: u32,
) -> Result<Vec<String>, SqlError> {
    let current = super::lifecycle::current_clause(view)?;
    view.query_all(&format!("SELECT d.document_id FROM ing_document d WHERE d.document_id > ?1 AND d.deleted = 0 {current} ORDER BY d.document_id LIMIT ?2"), &[after.into(), limit.into()], |row| row.get_text(0))
}

pub(crate) fn search_resolve_document(
    view: &Query<'_>,
    selector: &str,
) -> Result<String, IngestError> {
    super::report::resolve_document_id(view, selector)
}

pub(crate) fn document_tree(view: &Query<'_>, root: &str) -> Result<Vec<String>, SqlError> {
    super::store::document_tree(view, root)
}

#[derive(Clone)]
pub(crate) struct SearchProvenance {
    pub(crate) id: String,
    pub(crate) note: bool,
    pub(crate) member: bool,
    pub(crate) file_name: Option<String>,
    pub(crate) member_path: Option<String>,
    pub(crate) source: Option<String>,
    pub(crate) origin_url: Option<String>,
    pub(crate) referrer_url: Option<String>,
    pub(crate) created_hlc: i64,
    pub(crate) created_by: String,
    pub(crate) ordinal: i64,
    pub(crate) revision_hlc: i64,
    pub(crate) revision_by: String,
}

const COLUMNS: &str = "provenance_id, method, file_name, CASE WHEN method = 'member' THEN rel_path END, source, origin_url, referrer_url, created_hlc, created_by, ordinal, coalesce(updated_hlc, created_hlc), coalesce(updated_by, created_by)";

fn provenance(row: &Row<'_>) -> Result<SearchProvenance, SqlError> {
    let method = row.get_text(1)?;
    Ok(SearchProvenance {
        id: row.get_text(0)?,
        note: method == "note",
        member: method == "member",
        file_name: row.get_opt_text(2)?,
        member_path: row.get_opt_text(3)?,
        source: row.get_opt_text(4)?,
        origin_url: row.get_opt_text(5)?,
        referrer_url: row.get_opt_text(6)?,
        created_hlc: row.get_i64(7)?,
        created_by: row.get_text(8)?,
        ordinal: row.get_i64(9)?,
        revision_hlc: row.get_i64(10)?,
        revision_by: row.get_text(11)?,
    })
}

pub(crate) fn search_provenance_after(
    view: &Query<'_>,
    document: &str,
    after: &str,
    limit: u32,
) -> Result<Vec<SearchProvenance>, SqlError> {
    view.query_all(&format!("SELECT {COLUMNS} FROM ing_provenance WHERE document_id = ?1 AND deleted = 0 AND provenance_id > ?2 ORDER BY provenance_id LIMIT ?3"), &[document.into(), after.into(), limit.into()], provenance)
}

pub(crate) fn search_provenance(
    view: &Query<'_>,
    document: &str,
    id: &str,
) -> Result<Option<SearchProvenance>, SqlError> {
    view.query_opt(&format!("SELECT {COLUMNS} FROM ing_provenance WHERE document_id = ?1 AND provenance_id = ?2 AND deleted = 0"), &[document.into(), id.into()], provenance)
}

/// 只认同一容器内精确且唯一的活成员路径；多个出处即不猜。
pub(crate) fn search_has_unique_member(
    view: &Query<'_>,
    parent: &str,
    path: &str,
) -> Result<bool, SqlError> {
    let rows = view.query_all("SELECT document_id FROM ing_provenance WHERE parent_document_id = ?1 AND method = 'member' AND rel_path = ?2 AND deleted = 0 LIMIT 2", &[parent.into(), path.into()], |row| row.get_text(0))?;
    Ok(rows.len() == 1 && search_document(view, &rows[0])?)
}

/// 同文档、同字段同文字的活出处，按 ID 提供代表候选。查询只选择固定列。
pub(crate) fn search_equivalent_sources(
    view: &Query<'_>,
    document: &str,
    column: SearchSourceColumn,
    text: &str,
    ids: std::ops::RangeInclusive<&str>,
    limit: u32,
) -> Result<Vec<(String, bool)>, SqlError> {
    let column = match column {
        SearchSourceColumn::Source => "source",
        SearchSourceColumn::Origin => "origin_url",
        SearchSourceColumn::Referrer => "referrer_url",
    };
    view.query_all(&format!("SELECT provenance_id, method = 'note' FROM ing_provenance WHERE document_id = ?1 AND deleted = 0 AND {column} = ?2 AND provenance_id > ?3 AND provenance_id <= ?4 ORDER BY provenance_id LIMIT ?5"), &[Param::from(document), text.into(), (*ids.start()).into(), (*ids.end()).into(), limit.into()], |row| Ok((row.get_text(0)?, row.get_i64(1)? != 0)))
}

#[derive(Clone, Copy)]
pub(crate) enum SearchSourceColumn {
    Source,
    Origin,
    Referrer,
}

#[cfg(test)]
pub(crate) fn search_tombstone_fixture(
    db: &crate::infra::db::Db,
    op: crate::infra::db::OpSpec,
    doc: &str,
) -> Result<(), crate::infra::db::DbError> {
    db.write(op, |tx| {
        tx.execute(
            "UPDATE ing_document SET deleted = 1 WHERE document_id = ?1",
            &[doc.into()],
        )?;
        Ok::<_, SqlError>(())
    })?;
    Ok(())
}

/// 复核活资料后取已物化的生命周期戳；旧记录使用已存的文档事实修订。
pub(crate) fn location_document(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<clairmap_contracts::location::EvidenceRevision>, SqlError> {
    super::lifecycle::current_epoch(view, document)
}

/// 仅为指定笔记版本核实保留的出处，不读名称、路径或来源。
pub(crate) fn retained_note_provenance(
    view: &Query<'_>,
    document: &str,
    provenance: &str,
) -> Result<Option<String>, SqlError> {
    view.query_opt(
        "SELECT batch_id FROM ing_provenance WHERE document_id=?1 AND provenance_id=?2 AND method='note'",
        &[document.into(), provenance.into()],
        |row| row.get_text(0),
    )
}

/// 笔记版本自己的那条活出处：批次、有效来源（及是否自动取得）与登记时间。已撤下时没有，不用别的出处代替。
pub(crate) struct NoteProvenance {
    pub(crate) batch_id: String,
    pub(crate) source: Option<String>,
    pub(crate) source_auto: bool,
    pub(crate) created_hlc: i64,
}

pub(crate) fn live_note_provenance(
    view: &Query<'_>,
    document: &str,
    provenance: &str,
) -> Result<Option<NoteProvenance>, SqlError> {
    view.query_opt(
        "SELECT batch_id,source,origin_url,created_hlc FROM ing_provenance \
         WHERE document_id=?1 AND provenance_id=?2 AND method='note' AND deleted=0",
        &[document.into(), provenance.into()],
        |row| {
            let (source, source_auto) = super::content::effective_source(
                row.get_opt_text(1)?.as_deref(),
                row.get_opt_text(2)?.as_deref(),
            );
            Ok(NoteProvenance {
                batch_id: row.get_text(0)?,
                source,
                source_auto,
                created_hlc: row.get_i64(3)?,
            })
        },
    )
}

/// 流水线只显示首个活出处的文件名。
pub(crate) fn pipeline_file_name(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<String>, SqlError> {
    Ok(super::store::first_provenance(view, document, None)?.and_then(|row| row.file_name))
}

pub(crate) fn search_document_count_after(view: &Query<'_>, after: &str) -> Result<u64, SqlError> {
    let current = super::lifecycle::current_clause(view)?;
    let count = view.query_i64(
        &format!(
            "SELECT count(*) FROM ing_document d WHERE d.document_id>?1 AND d.deleted=0 {current}"
        ),
        &[after.into()],
    )?;
    u64::try_from(count).map_err(|_| SqlError::row_shape(0))
}

/// 导航只取所有活出处的路径分量和筛选所需元数据。
pub(crate) struct NavigationOrigin {
    pub(crate) method: String,
    pub(crate) name: Option<String>,
    pub(crate) path: Vec<u8>,
    pub(crate) relative: Option<String>,
    pub(crate) source: Option<String>,
    pub(crate) batch: String,
}

/// 活资料的首次登记时间与对象大小，供导航分页复用导入侧的排序口径。
pub(crate) fn navigation_order(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<(i64, i64)>, SqlError> {
    let current = super::lifecycle::current_clause(view)?;
    view.query_opt(
        &format!("SELECT d.created_hlc,d.size FROM ing_document d WHERE d.document_id=?1 AND d.deleted=0 {current}"),
        &[document.into()],
        |row| Ok((row.get_i64(0)?, row.get_i64(1)?)),
    )
}

pub(crate) fn navigation_origins(
    view: &Query<'_>,
    doc: &str,
) -> Result<Vec<NavigationOrigin>, SqlError> {
    view.query_all(
        "SELECT method,file_name,coalesce(path_raw,cast(abs_path AS blob),x''),rel_path,
                coalesce(source,origin_url),batch_id
        FROM ing_provenance WHERE document_id=?1 AND deleted=0
        ORDER BY created_hlc,created_by,ordinal,provenance_id",
        &[doc.into()],
        |r| {
            Ok(NavigationOrigin {
                method: r.get_text(0)?,
                name: r.get_opt_text(1)?,
                path: r.get_blob(2)?,
                relative: r.get_opt_text(3)?,
                source: r.get_opt_text(4)?,
                batch: r.get_text(5)?,
            })
        },
    )
}

pub(crate) struct NavigationImportDocument {
    pub(crate) created_hlc: i64,
    pub(crate) size: i64,
    pub(crate) origins: Vec<NavigationOrigin>,
}

/// 读取同一提交组中活文档的出处，保持单份刷新时的首次出处顺序。
pub(crate) fn navigation_import_documents(
    view: &Query<'_>,
    documents: &str,
) -> Result<std::collections::BTreeMap<String, NavigationImportDocument>, SqlError> {
    let current = super::lifecycle::current_clause(view)?;
    let rows = view.query_all(
        &format!(
            "SELECT d.document_id,d.created_hlc,d.size,p.method,p.file_name,
                    coalesce(p.path_raw,cast(p.abs_path AS blob),x''),p.rel_path,
                    coalesce(p.source,p.origin_url),p.batch_id
             FROM json_each(?1) ids CROSS JOIN ing_document d ON d.document_id=ids.value
             JOIN ing_provenance p ON p.document_id=d.document_id AND p.deleted=0
             WHERE d.deleted=0 {current}
             ORDER BY d.document_id,p.created_hlc,p.created_by,p.ordinal,p.provenance_id"
        ),
        &[documents.into()],
        |row| {
            Ok((
                row.get_text(0)?,
                row.get_i64(1)?,
                row.get_i64(2)?,
                NavigationOrigin {
                    method: row.get_text(3)?,
                    name: row.get_opt_text(4)?,
                    path: row.get_blob(5)?,
                    relative: row.get_opt_text(6)?,
                    source: row.get_opt_text(7)?,
                    batch: row.get_text(8)?,
                },
            ))
        },
    )?;
    let mut out = std::collections::BTreeMap::new();
    for (document, created_hlc, size, origin) in rows {
        out.entry(document)
            .or_insert_with(|| NavigationImportDocument {
                created_hlc,
                size,
                origins: Vec::new(),
            })
            .origins
            .push(origin);
    }
    Ok(out)
}

/// 追溯容器的原始批次，优先取同一份内容最早的活外部出处。
pub(crate) fn classification_batch(
    view: &Query<'_>,
    parent: &str,
) -> Result<Option<String>, SqlError> {
    let mut next = parent.to_owned();
    let mut visited = std::collections::BTreeSet::new();
    while visited.insert(next.clone()) {
        let Some((batch, ancestor)) = view.query_opt(
            "SELECT batch_id,parent_document_id FROM ing_provenance
             WHERE document_id=?1 AND deleted=0
             ORDER BY (parent_document_id IS NOT NULL),created_hlc,ordinal,provenance_id LIMIT 1",
            &[(&next).into()],
            |r| Ok((r.get_text(0)?, r.get_opt_text(1)?)),
        )?
        else {
            return Ok(None);
        };
        match ancestor {
            Some(ancestor) => next = ancestor,
            None => return Ok(Some(batch)),
        }
    }
    Ok(None)
}

pub(crate) fn resolve_navigation_batch(
    view: &Query<'_>,
    text: &str,
) -> Result<String, IngestError> {
    super::report::resolve_batch(view, text)
}

/// 批次的当前资料及嵌套成员。同内容的多个出处只返回一次。
pub(crate) fn classification_documents(
    view: &Query<'_>,
    batch: &str,
) -> Result<Vec<String>, SqlError> {
    let current = super::lifecycle::current_clause(view)?;
    view.query_all(&format!("WITH RECURSIVE members(document_id) AS (
        SELECT document_id FROM ing_provenance WHERE batch_id=?1 AND deleted=0
        UNION SELECT p.document_id FROM ing_provenance p JOIN members m ON p.parent_document_id=m.document_id WHERE p.deleted=0
        ) SELECT d.document_id FROM members JOIN ing_document d USING(document_id)
          WHERE d.deleted=0 {current} ORDER BY d.document_id"), &[batch.into()], |r| r.get_text(0))
}
