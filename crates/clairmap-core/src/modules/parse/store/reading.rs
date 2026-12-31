//! 读法号和旧解析结果所需的投影。
use clairmap_contracts::common::Span;
use clairmap_contracts::ir::QualityFlag;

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
    detected: Option<&str>,
) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM prs_result WHERE state='current' AND parser_id=?1
           AND coalesce(reading_revision,0)<?2 AND (?3 IS NULL OR detected=?3)
           AND coalesce(quality,'') NOT LIKE '%\"password_required\"%')",
        &[parser.into(), revision.into(), detected.into()],
    )? != 0)
}

pub(in crate::modules::parse) struct OlderReading {
    pub(in crate::modules::parse) id: String,
    pub(in crate::modules::parse) generation: u32,
    pub(in crate::modules::parse) quality: Vec<QualityFlag>,
}

pub(in crate::modules::parse) fn older(
    view: &Query<'_>,
    parser: &str,
    revision: i64,
    detected: Option<&str>,
) -> Result<Vec<OlderReading>, SqlError> {
    view.query_all(
        "SELECT document_id, generation, quality FROM prs_result
         WHERE state='current' AND parser_id=?1 AND coalesce(reading_revision,0)<?2 AND (?3 IS NULL OR detected=?3)
         AND coalesce(quality,'') NOT LIKE '%\"password_required\"%'
         ORDER BY document_id, generation DESC",
        &[parser.into(), revision.into(), detected.into()],
        |row| {
            Ok(OlderReading {
                id: row.get_text(0)?,
                generation: super::to_u32(row.get_i64(1)?),
                quality: super::quality_from_json(row.get_opt_text(2)?.as_deref()),
            })
        },
    )
}

pub(in crate::modules::parse) type Generation = (String, u32);

pub(in crate::modules::parse) fn visit_lines(
    view: &Query<'_>,
    pairs: &[Generation],
    mut visit: impl FnMut(Generation, String, i64, i64, Option<Span>) -> bool,
) -> Result<(), SqlError> {
    if pairs.is_empty() {
        return Ok(());
    }
    let keys = serde_json::to_string(pairs).map_err(|_| SqlError::row_shape(0))?;
    view.for_each(
        "SELECT b.document_id,b.generation,b.text,b.line_start,b.line_end,b.source_span
         FROM json_each(?1) k CROSS JOIN prs_block b
           ON b.document_id=k.value->>0 AND b.generation=k.value->>1
         WHERE b.line_start IS NOT NULL ORDER BY b.document_id,b.generation,b.seq",
        &[keys.as_str().into()],
        |row| {
            let span = row
                .get_opt_text(5)?
                .as_deref()
                .map(serde_json::from_str)
                .transpose()
                .map_err(|_| SqlError::row_shape(5))?;
            let start = row.get_i64(3)?;
            Ok(visit(
                (row.get_text(0)?, super::to_u32(row.get_i64(1)?)),
                row.get_text(2)?,
                start,
                row.get_opt_i64(4)?.unwrap_or(start),
                span,
            ))
        },
    )
}

pub(in crate::modules::parse) fn password_metadata(
    view: &Query<'_>,
    pairs: &[Generation],
    prefix: &str,
    value: Option<&str>,
) -> Result<std::collections::BTreeSet<Generation>, SqlError> {
    let keys = serde_json::to_string(pairs).map_err(|_| SqlError::row_shape(0))?;
    Ok(view
        .query_all(
            &format!(
                "SELECT DISTINCT b.document_id,b.generation FROM json_each(?1) k
             CROSS JOIN prs_block b ON b.document_id=k.value->>0 AND b.generation=k.value->>1
             WHERE {PASSWORD_METADATA}"
            ),
            &[keys.as_str().into(), prefix.into(), value.into()],
            |row| Ok((row.get_text(0)?, super::to_u32(row.get_i64(1)?))),
        )?
        .into_iter()
        .collect())
}

const PASSWORD_METADATA: &str =
    "b.kind='metadata' AND CASE WHEN ?3 IS NULL THEN b.attrs->>'name'=?2
    ELSE lower(substr(b.attrs->>'name',1,length(?2)))=?2
      AND lower(b.attrs->>'name') NOT GLOB '*.encryption_state'
      AND b.text=?3 END";

pub(in crate::modules::parse) fn with_ocr(
    view: &Query<'_>,
    pairs: &[Generation],
) -> Result<Vec<Generation>, SqlError> {
    if pairs.is_empty() {
        return Ok(Vec::new());
    }
    let keys = serde_json::to_string(pairs).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        "SELECT k.value->>0,k.value->>1 FROM json_each(?1) k
         WHERE EXISTS(SELECT 1 FROM prs_block b
           WHERE b.document_id=k.value->>0 AND b.generation=k.value->>1 AND b.origin='ocr')",
        &[keys.as_str().into()],
        |row| Ok((row.get_text(0)?, super::to_u32(row.get_i64(1)?))),
    )
}
