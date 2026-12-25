//! 分类模块的持久事实与规则结果。

use crate::infra::db::{Query, SqlError, Tx};

pub(super) fn save_batch(
    tx: &mut Tx<'_>,
    batch: &str,
    category: Option<&str>,
    tags: &[String],
) -> Result<(), SqlError> {
    let data = serde_json::to_string(tags).map_err(|_| SqlError::row_shape(0))?;
    let client = tx.client_id().to_owned();
    tx.execute(
        "INSERT INTO cls_batch(batch_id,category,tags_json,created_by,created_hlc)
        VALUES (?1,?2,?3,?4,?5) ON CONFLICT(batch_id) DO NOTHING",
        &[
            batch.into(),
            category.into(),
            (&data).into(),
            (&client).into(),
            tx.hlc_packed().into(),
        ],
    )?;
    Ok(())
}

type BatchClassification = (Option<String>, Vec<String>);

pub(super) fn batch(
    view: &Query<'_>,
    batch: &str,
) -> Result<Option<BatchClassification>, SqlError> {
    view.query_opt(
        "SELECT category,tags_json FROM cls_batch WHERE batch_id=?1 AND deleted=0",
        &[batch.into()],
        |row| {
            let tags =
                serde_json::from_str(&row.get_text(1)?).map_err(|_| SqlError::row_shape(1))?;
            Ok((row.get_opt_text(0)?, tags))
        },
    )
}

pub(super) fn set(
    tx: &mut Tx<'_>,
    doc: &str,
    slot: &str,
    value: Option<&str>,
    basis: &str,
) -> Result<Option<String>, SqlError> {
    let existing = tx.query_view().query_opt(
        "SELECT value_id,value,deleted FROM cls_human WHERE document_id=?1 AND slot=?2",
        &[doc.into(), slot.into()],
        |r| Ok((r.get_text(0)?, r.get_text(1)?, r.get_i64(2)? != 0)),
    )?;
    let live = existing.as_ref().filter(|(_, _, deleted)| !deleted);
    if live.map(|(_, saved, _)| saved.as_str()) == value {
        return Ok(None);
    }
    let client = tx.client_id().to_owned();
    let stamp = tx.hlc_packed();
    let id = match existing {
        Some((id, _, _)) => id,
        None => crate::infra::ids::uuid_v7().map_err(|_| SqlError::id_unavailable())?,
    };
    if let Some(value) = value {
        tx.execute("INSERT INTO cls_human(document_id,slot,value,basis,value_id,created_by,created_hlc)
            VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(document_id,slot) DO UPDATE SET
            value=excluded.value,basis=excluded.basis,deleted=0,updated_by=excluded.created_by,updated_hlc=excluded.created_hlc",
            &[doc.into(),slot.into(),value.into(),basis.into(),(&id).into(),(&client).into(),stamp.into()])?;
    } else {
        tx.execute("UPDATE cls_human SET deleted=1,updated_by=?3,updated_hlc=?4 WHERE document_id=?1 AND slot=?2",
            &[doc.into(),slot.into(),(&client).into(),stamp.into()])?;
    }
    Ok(Some(id))
}

pub(super) fn human(
    view: &Query<'_>,
    doc: &str,
) -> Result<Vec<(String, String, String)>, SqlError> {
    view.query_all(
        "SELECT slot,value,basis FROM cls_human WHERE document_id=?1 AND deleted=0 ORDER BY slot",
        &[doc.into()],
        |r| Ok((r.get_text(0)?, r.get_text(1)?, r.get_text(2)?)),
    )
}

/// （文档，类别，来源，设下它的 HLC）。
type HumanCategory = (String, String, String, i64);

pub(super) fn human_categories(
    view: &Query<'_>,
    documents: &[&str],
) -> Result<Vec<HumanCategory>, SqlError> {
    let mut out = Vec::new();
    for chunk in documents.chunks(500) {
        let keys = serde_json::to_string(chunk).map_err(|_| SqlError::row_shape(0))?;
        out.extend(view.query_all(
            "SELECT h.document_id,h.value,h.basis,coalesce(h.updated_hlc,h.created_hlc)
             FROM json_each(?1) j CROSS JOIN cls_human h ON h.document_id=j.value
             WHERE h.slot='category' AND h.deleted=0",
            &[keys.as_str().into()],
            |row| {
                Ok((
                    row.get_text(0)?,
                    row.get_text(1)?,
                    row.get_text(2)?,
                    row.get_i64(3)?,
                ))
            },
        )?);
    }
    Ok(out)
}

pub(super) fn never_classified(view: &Query<'_>, documents: &[&str]) -> Result<u64, SqlError> {
    let mut count = 0;
    for chunk in documents.chunks(500) {
        let keys = serde_json::to_string(chunk).map_err(|_| SqlError::row_shape(0))?;
        count += view.query_i64(
            "SELECT count(*) FROM json_each(?1) j WHERE NOT EXISTS(
               SELECT 1 FROM cls_human h WHERE h.document_id=j.value AND h.slot='category')",
            &[keys.as_str().into()],
        )?;
    }
    Ok(count.unsigned_abs())
}

pub(super) fn has_human_decision(
    view: &Query<'_>,
    doc: &str,
    slot: &str,
) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM cls_human WHERE document_id=?1 AND slot=?2)",
        &[doc.into(), slot.into()],
    )? != 0)
}

pub(super) fn rule(
    tx: &mut Tx<'_>,
    doc: &str,
    category: Option<(&str, &str)>,
    sensitivity: Option<(&str, &str)>,
) -> Result<(), SqlError> {
    if category.is_none() && sensitivity.is_none() {
        tx.execute("DELETE FROM cls_rule WHERE document_id=?1", &[doc.into()])?;
    } else {
        let (cat, cat_basis) = category.unzip();
        let (level, level_basis) = sensitivity.unzip();
        tx.execute("INSERT INTO cls_rule(document_id,category,category_basis,sensitivity,sensitivity_basis)
            VALUES(?1,?2,?3,?4,?5) ON CONFLICT(document_id) DO UPDATE SET
            category=excluded.category,category_basis=excluded.category_basis,
            sensitivity=excluded.sensitivity,sensitivity_basis=excluded.sensitivity_basis",
            &[doc.into(),cat.into(),cat_basis.into(),level.into(),level_basis.into()])?;
    }
    Ok(())
}

type RuleValues = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

pub(super) fn read_rule(view: &Query<'_>, doc: &str) -> Result<Option<RuleValues>, SqlError> {
    view.query_opt("SELECT category,category_basis,sensitivity,sensitivity_basis FROM cls_rule WHERE document_id=?1",
        &[doc.into()], |r| Ok((r.get_opt_text(0)?,r.get_opt_text(1)?,r.get_opt_text(2)?,r.get_opt_text(3)?)))
}
