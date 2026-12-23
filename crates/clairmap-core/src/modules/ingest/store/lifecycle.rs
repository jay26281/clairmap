//! 生命周期、出处闭包与对象待办的存储。

use crate::infra::db::{Query, SqlError, Tx};

use super::super::DocumentVisibility;

pub(crate) fn documents_matching_revision(
    view: &Query<'_>,
    hlc: i64,
    client: &str,
    has_lifecycle: bool,
) -> Result<Vec<String>, SqlError> {
    let known_epoch = if has_lifecycle {
        " OR EXISTS (SELECT 1 FROM ing_doc_lifecycle l WHERE l.document_id=d.document_id
                     AND l.epoch_hlc=?1 AND l.epoch_by=?2)"
    } else {
        ""
    };
    view.query_all(
        &format!(
            "SELECT d.document_id FROM ing_document d
                  WHERE (d.created_hlc=?1 AND d.created_by=?2){known_epoch}"
        ),
        &[hlc.into(), client.into()],
        |row| row.get_text(0),
    )
}

#[derive(Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Origin {
    pub(crate) id: String,
    pub(crate) document: String,
    pub(crate) parent: Option<String>,
    pub(crate) relation: Option<String>,
    pub(crate) method: String,
    revision: i64,
    client: String,
}

pub(crate) fn origins(
    view: &Query<'_>,
    document: &str,
    children: bool,
    limit: u32,
) -> Result<Vec<Origin>, SqlError> {
    let field = if children {
        "parent_document_id"
    } else {
        "document_id"
    };
    view.query_all(
        &format!(
            "SELECT provenance_id, document_id, parent_document_id, relation, method,              coalesce(updated_hlc,created_hlc), coalesce(updated_by,created_by)              FROM ing_provenance WHERE {field}=?1 AND deleted=0 ORDER BY provenance_id LIMIT ?2"
        ),
        &[document.into(), limit.into()],
        |row| Ok(Origin {
            id: row.get_text(0)?,
            document: row.get_text(1)?,
            parent: row.get_opt_text(2)?,
            relation: row.get_opt_text(3)?,
            method: row.get_text(4)?,
            revision: row.get_i64(5)?,
            client: row.get_text(6)?,
        }),
    )
}

pub(crate) fn retire_origin(tx: &mut Tx<'_>, origin: &str) -> Result<bool, SqlError> {
    let client = tx.client_id().to_owned();
    Ok(tx.execute(
        "UPDATE ing_provenance SET deleted=1, updated_hlc=?2, updated_by=?3          WHERE provenance_id=?1 AND deleted=0",
        &[origin.into(), tx.hlc_packed().into(), client.as_str().into()],
    )? == 1)
}

pub(crate) fn suppress_member(tx: &mut Tx<'_>, origin: &Origin) -> Result<(), SqlError> {
    let parent = origin
        .parent
        .as_deref()
        .ok_or_else(|| SqlError::row_shape(0))?;
    let relation = origin
        .relation
        .as_deref()
        .ok_or_else(|| SqlError::row_shape(0))?;
    let client = tx.client_id().to_owned();
    tx.execute(
        "INSERT INTO ing_child_suppression(parent_document_id,relation,edge_id,child_document_id,created_by,created_hlc)          VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT DO UPDATE SET deleted=0,updated_by=?5,updated_hlc=?6",
        &[parent.into(), relation.into(), origin.id.as_str().into(), origin.document.as_str().into(),
          client.as_str().into(), tx.hlc_packed().into()],
    )?;
    Ok(())
}

pub(crate) fn member_suppressed(
    view: &Query<'_>,
    parent: &str,
    relation: &str,
    id: &str,
    document: &str,
) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM ing_child_suppression WHERE parent_document_id=?1          AND relation=?2 AND edge_id=?3 AND child_document_id=?4 AND deleted=0)",
        &[parent.into(), relation.into(), id.into(), document.into()],
    )? == 1)
}

pub(crate) fn set_visibility(
    tx: &mut Tx<'_>,
    document: &str,
    state: DocumentVisibility,
) -> Result<(), SqlError> {
    let state = match state {
        DocumentVisibility::Current => "current",
        DocumentVisibility::History => "history",
        DocumentVisibility::Deleted => "deleted",
    };
    let client = tx.client_id().to_owned();
    tx.execute(
        "INSERT INTO ing_doc_lifecycle(document_id,visibility,epoch_hlc,epoch_by) VALUES(?1,?2,?3,?4)          ON CONFLICT(document_id) DO UPDATE SET visibility=excluded.visibility,epoch_hlc=excluded.epoch_hlc,epoch_by=excluded.epoch_by",
        &[document.into(), state.into(), tx.hlc_packed().into(), client.as_str().into()],
    )?;
    Ok(())
}

/// 注销的同一事务里清空用户指定的读法：以后再导入按新的请求算（D201）。
pub(crate) fn set_deleted(tx: &mut Tx<'_>, document: &str, deleted: bool) -> Result<(), SqlError> {
    let client = tx.client_id().to_owned();
    tx.execute(
        "UPDATE ing_document SET deleted=?2, updated_hlc=?3, updated_by=?4 WHERE document_id=?1",
        &[
            document.into(),
            deleted.into(),
            tx.hlc_packed().into(),
            client.as_str().into(),
        ],
    )?;
    if deleted && crate::infra::db::has_migration(&tx.query_view(), "ing", 5)? {
        tx.execute(
            "UPDATE ing_document SET read_as=NULL WHERE document_id=?1",
            &[document.into()],
        )?;
    }
    Ok(())
}

pub(crate) fn queue_gc(tx: &mut Tx<'_>, document: &str) -> Result<u64, SqlError> {
    let client = tx.client_id().to_owned();
    Ok(tx.execute(
        "INSERT INTO ing_gc_pending(object_id,document_id,epoch_hlc,epoch_by,phase)          SELECT object_id,document_id,?2,?3,'queued' FROM ing_document WHERE document_id=?1          ON CONFLICT(object_id) DO UPDATE SET epoch_hlc=?2,epoch_by=?3,phase='queued',            op_id=NULL,attempts=0,retry_after_ms=0",
        &[document.into(), tx.hlc_packed().into(), client.as_str().into()],
    )? as u64)
}

pub(crate) fn cancel_gc(tx: &mut Tx<'_>, document: &str) -> Result<(), SqlError> {
    tx.execute(
        "DELETE FROM ing_gc_pending WHERE object_id=(SELECT object_id FROM ing_document WHERE document_id=?1)",
        &[document.into()],
    )?;
    Ok(())
}

/// 按生命周期世代复核登记过的候选。后续真正回收还须在对象门控内重新验证。
pub(crate) fn gc_candidates(view: &Query<'_>, limit: u32) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT g.document_id FROM ing_gc_pending g JOIN ing_document d ON d.object_id=g.object_id          JOIN ing_doc_lifecycle l ON l.document_id=g.document_id          WHERE d.document_id=g.document_id AND d.deleted=1 AND l.visibility='deleted'          AND (l.epoch_hlc,l.epoch_by)=(g.epoch_hlc,g.epoch_by)          AND NOT EXISTS(SELECT 1 FROM ing_provenance p WHERE p.document_id=d.document_id AND p.deleted=0)          ORDER BY g.retry_after_ms,g.object_id LIMIT ?1",
        &[limit.into()], |row| row.get_text(0),
    )
}

/// 历史批次保留计数，已撤下的出处不再授权回显批次的根或来源。
pub(crate) fn batch_has_retired_origin(view: &Query<'_>, batch: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM ing_provenance WHERE batch_id=?1 AND deleted=1)          OR EXISTS(SELECT 1 FROM ing_item i WHERE i.batch_id=?1 AND i.provenance_id IS NULL                    AND EXISTS(SELECT 1 FROM ing_provenance p WHERE p.document_id=i.document_id AND p.deleted=1))",
        &[batch.into()],
    )? == 1)
}

pub(crate) fn document_has_retired_origin(
    view: &Query<'_>,
    document: &str,
) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM ing_provenance WHERE document_id=?1 AND deleted=1)",
        &[document.into()],
    )? == 1)
}

pub(crate) fn quota_document_len(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<u64>, SqlError> {
    view.query_opt(
        "SELECT size FROM ing_document WHERE document_id=?1",
        &[document.into()],
        |row| Ok(super::to_u64(row.get_i64(0)?)),
    )
}

pub(crate) fn origin_document(view: &Query<'_>, origin: &str) -> Result<Option<String>, SqlError> {
    view.query_opt(
        "SELECT document_id FROM ing_provenance WHERE provenance_id=?1",
        &[origin.into()],
        |row| row.get_text(0),
    )
}
