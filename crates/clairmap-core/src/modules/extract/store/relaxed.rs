//! 放宽层的派生候选 SQL（D122）。原文只在加密库内，不实现 Debug。

use crate::infra::db::{Query, Row, SqlError, Tx};
use clairmap_contracts::common::Span;

pub(in super::super) struct RowData {
    pub id: String,
    pub block: String,
    pub span: Span,
    pub kind: String,
    pub level: i64,
    pub payload: String,
}

pub(in super::super) struct Scan<'a> {
    pub doc: &'a str,
    pub generation: u32,
    pub fp: &'a str,
    pub task: &'a str,
}

pub(in super::super) fn clear(tx: &mut Tx<'_>, doc: &str) -> Result<(), SqlError> {
    retire(tx, doc, None)?;
    Ok(())
}

pub(in super::super) fn retire(
    tx: &mut Tx<'_>,
    doc: &str,
    generation: Option<u32>,
) -> Result<u64, SqlError> {
    let client = tx.client_id().to_owned();
    let hlc = tx.hlc_packed();
    Ok(tx.execute(
        "UPDATE ext_relaxed_candidate SET deleted=1, updated_by=?2, updated_hlc=?3 \
         WHERE document_id=?1 AND deleted=0 AND (?4 IS NULL OR parse_generation=?4)",
        &[
            doc.into(),
            client.as_str().into(),
            hlc.into(),
            generation.map(i64::from).into(),
        ],
    )? as u64)
}

pub(in super::super) fn insert(
    tx: &mut Tx<'_>,
    scan: &Scan<'_>,
    row: &RowData,
) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute("INSERT INTO ext_relaxed_candidate (mention_id, document_id, parse_generation, ruleset_fp, extract_task, level, block_id, span_start, span_end, entity_type, payload, created_by, created_hlc) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)", &[
        row.id.as_str().into(), scan.doc.into(), scan.generation.into(), scan.fp.into(), scan.task.into(), row.level.into(), row.block.as_str().into(), row.span.start.into(), row.span.end.into(), row.kind.as_str().into(), row.payload.as_str().into(), client.as_str().into(), hlc.into()
    ])?;
    Ok(())
}

fn row_data(row: &Row<'_>) -> Result<RowData, SqlError> {
    let coordinate = |i| u32::try_from(row.get_i64(i)?).map_err(|_| SqlError::row_shape(i));
    Ok(RowData {
        id: row.get_text(0)?,
        block: row.get_text(1)?,
        span: Span {
            start: coordinate(2)?,
            end: coordinate(3)?,
        },
        kind: row.get_text(4)?,
        level: row.get_i64(5)?,
        payload: row.get_text(6)?,
    })
}

/// 缺省只展示拿不准；具体用途由业务层给状态，键集分页避免大偏移。
pub(in super::super) fn rows(
    view: &Query<'_>,
    scan: &Scan<'_>,
    judgement: &str,
    after: &str,
    limit: u32,
) -> Result<Vec<RowData>, SqlError> {
    view.query_all("SELECT mention_id, block_id, span_start, span_end, entity_type, level, payload FROM ext_relaxed_candidate WHERE document_id = ?1 AND parse_generation = ?2 AND ruleset_fp = ?3 AND extract_task = ?4 AND (judgement = ?5 OR (?5 = 'unresolved' AND (judgement = 'uncertain' OR (judgement = 'pending' AND json_extract(payload, '$.rule') = ?8)))) AND mention_id > ?6 AND deleted = 0 ORDER BY mention_id LIMIT ?7", &[
        scan.doc.into(), scan.generation.into(), scan.fp.into(), scan.task.into(), judgement.into(), after.into(), limit.into(), clairmap_rules::engine::CONTEXTUAL_PASSWORD_RULE.into()
    ], row_data)
}

/// 未退役的整组候选与“有没有判断”，按提及 ID 排。
pub(in super::super) fn current(
    view: &Query<'_>,
    doc: &str,
    limit: u32,
) -> Result<Vec<(RowData, bool)>, SqlError> {
    view.query_all("SELECT mention_id, block_id, span_start, span_end, entity_type, level, payload, judgement <> 'pending' FROM ext_relaxed_candidate WHERE document_id = ?1 AND deleted = 0 ORDER BY mention_id LIMIT ?2", &[
        doc.into(), limit.into()
    ], |row| Ok((row_data(row)?, row.get_i64(7)? != 0)))
}

/// 判假历史与当前快照分开。按任务 ID、提及 ID 组合做稳定键集分页。
pub(in super::super) fn false_history(
    view: &Query<'_>,
    doc: &str,
    task: &str,
    id: &str,
    limit: u32,
) -> Result<Vec<(RowData, String, bool)>, SqlError> {
    view.query_all("SELECT mention_id, block_id, span_start, span_end, entity_type, level, payload, extract_task, deleted FROM ext_relaxed_candidate WHERE document_id = ?1 AND judgement = 'false' AND (extract_task, mention_id) > (?2, ?3) ORDER BY extract_task, mention_id LIMIT ?4", &[
        doc.into(), task.into(), id.into(), limit.into()
    ], |row| Ok((row_data(row)?, row.get_text(7)?, row.get_i64(8)? != 0)))
}

pub(in super::super) fn update(
    tx: &mut Tx<'_>,
    scan: &Scan<'_>,
    id: &str,
    judgement: &str,
    judge_task: &str,
) -> Result<bool, SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    Ok(tx.execute("UPDATE ext_relaxed_candidate SET judgement = ?6, judgement_task = ?7, updated_by = ?8, updated_hlc = ?9 WHERE document_id = ?1 AND parse_generation = ?2 AND ruleset_fp = ?3 AND extract_task = ?4 AND mention_id = ?5 AND judgement = 'pending' AND deleted = 0", &[
        scan.doc.into(), scan.generation.into(), scan.fp.into(), scan.task.into(), id.into(), judgement.into(), judge_task.into(), client.as_str().into(), hlc.into()
    ])? == 1)
}

/// L0 不扫描提及表；只在曾有已发布的放宽候选时退役对应分区。
pub(in super::super) fn has_published(view: &Query<'_>, doc: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64("SELECT EXISTS(SELECT 1 FROM ext_relaxed_candidate WHERE document_id = ?1 AND judgement = 'true' AND deleted = 0)", &[doc.into()])? != 0)
}
