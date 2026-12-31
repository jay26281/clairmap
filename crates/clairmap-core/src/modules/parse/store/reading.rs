//! 读法号、旧 IR 判据所需的投影和换代回执。
use super::super::reading_revision::Consent;
use clairmap_contracts::common::Span;
use clairmap_contracts::ir::{BlockKind, QualityFlag};

use crate::infra::db::{Query, SqlError, Tx};

pub(in crate::modules::parse) fn set_revision(
    tx: &mut Tx<'_>,
    document: &str,
    generation: u32,
    revision: i64,
) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE prs_result SET reading_revision=?3 WHERE document_id=?1 AND generation=?2",
        &[document.into(), generation.into(), revision.into()],
    )?;
    Ok(())
}

pub(in crate::modules::parse) fn has_older(
    view: &Query<'_>,
    parser: &str,
    revision: i64,
) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM prs_result WHERE state='current' AND parser_id=?1 AND coalesce(reading_revision,0)<?2)",
        &[parser.into(), revision.into()],
    )? != 0)
}

pub(in crate::modules::parse) fn has_losses(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM prs_result WHERE changed_registrations IS NOT NULL)",
        &[],
    )? != 0)
}

/// 等待用新代补跑模型的资料，关联替换前的确认和替换后的生效代次。
pub(in crate::modules::parse) fn model_followups(
    view: &Query<'_>,
) -> Result<Vec<(String, u32)>, SqlError> {
    view.query_all(
        "SELECT next.document_id,next.generation FROM prs_result prev
         JOIN prs_result next ON next.document_id=prev.document_id
          AND next.generation=json_extract(prev.changed_consent,'$.generation')
         WHERE prev.changed_consent IS NOT NULL AND json_extract(prev.changed_consent,'$.model')=1
           AND next.state='current' AND next.reading_revision IS NOT NULL
         ORDER BY next.document_id",
        &[],
        |row| Ok((row.get_text(0)?, super::to_u32(row.get_i64(1)?))),
    )
}

pub(in crate::modules::parse) struct OlderReading {
    pub(in crate::modules::parse) id: String,
    pub(in crate::modules::parse) generation: u32,
    pub(in crate::modules::parse) detected: Option<String>,
    pub(in crate::modules::parse) quality: Vec<QualityFlag>,
    pub(in crate::modules::parse) omitted: i64,
}

pub(in crate::modules::parse) fn older(
    view: &Query<'_>,
    parser: &str,
    revision: i64,
    document: Option<&str>,
) -> Result<Vec<OlderReading>, SqlError> {
    view.query_all(
        "SELECT document_id, generation, detected, quality, omitted_blocks
         FROM prs_result WHERE state='current' AND parser_id=?1 AND coalesce(reading_revision,0) < ?2
           AND (?3 IS NULL OR document_id=?3)
         ORDER BY document_id, generation DESC",
        &[parser.into(), revision.into(), document.into()],
        |row| Ok(OlderReading {
            id: row.get_text(0)?,
            generation: super::to_u32(row.get_i64(1)?),
            detected: row.get_opt_text(2)?,
            quality: super::quality_from_json(row.get_opt_text(3)?.as_deref()),
            omitted: row.get_i64(4)?,
        }),
    )
}

pub(in crate::modules::parse) fn visit_lines(
    view: &Query<'_>,
    id: &str,
    generation: u32,
    mut visit: impl FnMut(String, i64, i64, Option<Span>) -> bool,
) -> Result<(), SqlError> {
    view.for_each(
        "SELECT text, line_start, line_end, source_span FROM prs_block
         WHERE document_id=?1 AND generation=?2 AND line_start IS NOT NULL ORDER BY seq",
        &[id.into(), generation.into()],
        |row| {
            let span = row
                .get_opt_text(3)?
                .as_deref()
                .map(serde_json::from_str)
                .transpose()
                .map_err(|_| SqlError::row_shape(3))?;
            let start = row.get_i64(1)?;
            Ok(visit(
                row.get_text(0)?,
                start,
                row.get_opt_i64(2)?.unwrap_or(start),
                span,
            ))
        },
    )
}

pub(in crate::modules::parse) fn word_structure(
    view: &Query<'_>,
    id: &str,
    generation: u32,
) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM prs_block WHERE document_id=?1 AND generation=?2
            AND (kind IN ('table','table_cell','comment') OR member LIKE 'WordDocument/%' AND member <> 'WordDocument/main'))
           OR EXISTS(SELECT 1 FROM prs_external_ref WHERE document_id=?1 AND generation=?2)",
        &[id.into(), generation.into()],
    )? != 0)
}

pub(in crate::modules::parse) fn has_metadata(
    view: &Query<'_>,
    id: &str,
    generation: u32,
    mut predicate: impl FnMut(&BlockKind, &str) -> bool,
) -> Result<bool, SqlError> {
    let mut found = false;
    view.for_each(
        "SELECT attrs,text FROM prs_block WHERE document_id=?1 AND generation=?2 AND kind='metadata'",
        &[id.into(), generation.into()],
        |row| {
            let attrs = row.get_opt_text(0)?;
            let (kind, _) = super::block_kind_from_columns("metadata", attrs.as_deref()).ok_or_else(|| SqlError::row_shape(0))?;
            found = predicate(&kind, &row.get_text(1)?);
            Ok(!found)
        },
    )?;
    Ok(found)
}

pub(crate) fn ocr_blocks(view: &Query<'_>, id: &str, generation: u32) -> Result<i64, SqlError> {
    view.query_i64(
        "SELECT count(*) FROM prs_block WHERE document_id=?1 AND generation=?2 AND origin='ocr'",
        &[id.into(), generation.into()],
    )
}

pub(crate) fn save_consent(
    tx: &mut Tx<'_>,
    id: &str,
    source: u32,
    consent: &Consent,
) -> Result<(), SqlError> {
    let json = serde_json::to_string(consent).map_err(|_| SqlError::row_shape(0))?;
    tx.execute(
        "UPDATE prs_result SET changed_consent=?3 WHERE document_id=?1 AND generation=?2",
        &[id.into(), source.into(), json.as_str().into()],
    )?;
    Ok(())
}

pub(crate) fn consent(
    view: &Query<'_>,
    id: &str,
    target: u32,
) -> Result<Option<Consent>, SqlError> {
    let json = view.query_opt(
        "SELECT changed_consent FROM prs_result WHERE document_id=?1 AND state='current'
         AND json_extract(changed_consent, '$.generation')=?2 ORDER BY generation DESC LIMIT 1",
        &[id.into(), target.into()],
        |row| row.get_text(0),
    )?;
    json.map(|json| serde_json::from_str(&json).map_err(|_| SqlError::row_shape(0)))
        .transpose()
}

pub(crate) fn persist_loss(
    tx: &mut Tx<'_>,
    id: &str,
    target: u32,
    consent: &Consent,
) -> Result<(), SqlError> {
    if !consent.registrations.is_empty() {
        let json =
            serde_json::to_string(&consent.registrations).map_err(|_| SqlError::row_shape(0))?;
        tx.execute(
            "UPDATE prs_result SET changed_registrations=?3 WHERE document_id=?1 AND generation=?2",
            &[id.into(), target.into(), json.as_str().into()],
        )?;
    }
    Ok(())
}

pub(crate) fn losses(
    view: &Query<'_>,
    document: Option<&str>,
) -> Result<Vec<(String, String, String)>, SqlError> {
    view.query_all(
        "SELECT r.task_id || ':' || j.value, r.document_id, j.value FROM prs_result r, json_each(r.changed_registrations) j
         WHERE r.changed_registrations IS NOT NULL AND (?1 IS NULL OR r.document_id=?1)
         ORDER BY r.document_id, r.generation, j.value",
        &[document.into()], |row| Ok((row.get_text(0)?, row.get_text(1)?, row.get_text(2)?)))
}

pub(crate) fn dismiss(tx: &mut Tx<'_>, receipt: &str) -> Result<(), SqlError> {
    let (task, registration) = receipt
        .split_once(':')
        .ok_or_else(|| SqlError::row_shape(0))?;
    tx.execute(
        "UPDATE prs_result SET changed_registrations=NULLIF((SELECT json_group_array(value)
         FROM json_each(changed_registrations) WHERE value<>?2), '[]')
         WHERE task_id=?1 AND changed_registrations IS NOT NULL",
        &[task.into(), registration.into()],
    )?;
    Ok(())
}
