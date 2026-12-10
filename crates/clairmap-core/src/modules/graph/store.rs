//! 关系、关系证据及发布覆盖的私有查询。

use clairmap_contracts::entity::{ProjectionState, ProjectionStatus};
use clairmap_contracts::ontology::{AttributePair, RelationType, Source, Status};
use serde::de::DeserializeOwned;

use crate::infra::db::{Query, Row, SqlError, Tx, parse_enum};
use crate::modules::extract;
use crate::modules::resolve::{MAX_SCAN, MAX_SUPPORTS, Support, full_id, sources, valid_role};

pub(super) struct Edge {
    pub(super) id: String,
    pub(super) ty: RelationType,
    pub(super) from_basis: String,
    pub(super) to_basis: String,
    pub(super) from: Option<String>,
    pub(super) to: Option<String>,
    pub(super) identity: Vec<AttributePair>,
    pub(super) attributes: Vec<AttributePair>,
    pub(super) state: Status,
    pub(super) confidence: f32,
    pub(super) sources: Vec<Source>,
    pub(super) retired: bool,
}

const COLS: &str = "r.id, r.relation_type, r.from_basis_id, r.to_basis_id, r.from_entity_id, r.to_entity_id, r.identity_attributes_json, r.attributes_json, r.state, r.confidence, r.sources_json, r.deleted";
const EVIDENCE: &str = "document_id, mention_id, role, source, evidence_generation, payload_revision, payload_revision_by, ingest_hlc, observed_ms, deleted";

fn code<T: DeserializeOwned>(r: &Row<'_>, col: usize) -> Result<T, SqlError> {
    parse_enum(&r.get_text(col)?).ok_or_else(|| SqlError::row_shape(col))
}

fn edge(r: &Row<'_>) -> Result<Edge, SqlError> {
    let id = r.get_text(0)?;
    let from_basis = r.get_text(2)?;
    let to_basis = r.get_text(3)?;
    let confidence = r.get_f64(9)?;
    if !full_id(&id, "rel_")
        || !full_id(&from_basis, "ent_")
        || !full_id(&to_basis, "ent_")
        || !(0.0..=1.0).contains(&confidence)
    {
        return Err(SqlError::row_shape(0));
    }
    let attrs = |col| serde_json::from_str(&r.get_text(col)?).map_err(|_| SqlError::row_shape(col));
    Ok(Edge {
        id,
        ty: code(r, 1)?,
        from_basis,
        to_basis,
        from: r.get_opt_text(4)?,
        to: r.get_opt_text(5)?,
        identity: attrs(6)?,
        attributes: attrs(7)?,
        state: code(r, 8)?,
        confidence: confidence as f32,
        sources: sources(&r.get_text(10)?)?,
        retired: r.get_i64(11)? != 0,
    })
}

fn support(r: &Row<'_>) -> Result<Support, SqlError> {
    let document = r.get_text(0)?;
    let mention = r.get_text(1)?;
    let role = r.get_text(2)?;
    if !full_id(&document, "doc_") || !full_id(&mention, "men_") || !valid_role(&role) {
        return Err(SqlError::row_shape(0));
    }
    Ok(Support {
        document,
        mention,
        role,
        source: code(r, 3)?,
        generation: u32::try_from(r.get_i64(4)?).map_err(|_| SqlError::row_shape(4))?,
        revision: u64::try_from(r.get_i64(5)?).map_err(|_| SqlError::row_shape(5))?,
        revision_by: r.get_opt_text(6)?,
        ingest_hlc: r.get_opt_i64(7)?,
        observed_ms: r.get_opt_i64(8)?,
        historical: r.get_i64(9)? != 0,
    })
}

pub(super) fn by_id(view: &Query<'_>, id: &str) -> Result<Option<Edge>, SqlError> {
    view.query_opt(
        &format!("SELECT {COLS} FROM grf_relation r WHERE r.id = ?1"),
        &[id.into()],
        edge,
    )
}

pub(super) fn edges(
    view: &Query<'_>,
    after: &str,
    ty: Option<&str>,
    state: Option<&str>,
    historical: bool,
    entity: Option<&str>,
    documents: &[String],
) -> Result<Vec<Edge>, SqlError> {
    let docs = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(&format!("SELECT {COLS} FROM grf_relation r WHERE r.id > ?1 \
        AND (?2 IS NULL OR r.relation_type = ?2) AND ((?3 IS NULL AND r.state != 'rejected') OR r.state = ?3) AND (?4 OR r.deleted = 0) \
        AND (?5 IS NULL OR r.from_entity_id = ?5 OR r.to_entity_id = ?5 OR ?4) \
        AND (?6 = '[]' OR r.id IN (SELECT relation_id FROM grf_relation_evidence \
            WHERE document_id IN (SELECT value FROM json_each(?6)) AND (?4 OR deleted = 0))) \
        ORDER BY r.id LIMIT ?7"),
        &[after.into(), ty.into(), state.into(), historical.into(), entity.into(), docs.as_str().into(), (MAX_SCAN + 1).into()], edge)
}

/// 只沿既有端点索引读取候选；对称边可能以任一方向落库。
pub(super) fn parallel_edges(
    view: &Query<'_>,
    edge: &Edge,
    limit: u32,
) -> Result<Option<Vec<Edge>>, SqlError> {
    let (Some(from), Some(to)) = (edge.from.as_deref(), edge.to.as_deref()) else {
        return Ok(Some(Vec::new()));
    };
    // 按出边索引限定实际扫描窗口，再筛另一端与类型，避免在大扇出节点扫遍索引。
    let sql = format!(
        "SELECT {COLS} FROM grf_relation r INDEXED BY grf_relation_from \
        WHERE r.from_entity_id=?1 ORDER BY r.id LIMIT ?2"
    );
    let mut edges = view.query_all(&sql, &[from.into(), limit.into()], self::edge)?;
    if edges.len() == limit as usize {
        return Ok(None);
    }
    edges.retain(|r| !r.retired && r.ty == edge.ty && r.to.as_deref() == Some(to));
    if edge.ty.is_symmetric() && from != to {
        let mut reverse = view.query_all(&sql, &[to.into(), limit.into()], self::edge)?;
        if reverse.len() == limit as usize {
            return Ok(None);
        }
        reverse.retain(|r| !r.retired && r.ty == edge.ty && r.to.as_deref() == Some(from));
        edges.extend(reverse);
        edges.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    }
    Ok(Some(edges))
}

pub(super) fn supports(view: &Query<'_>, id: &str) -> Result<Vec<Support>, SqlError> {
    view.query_all(
        &format!("SELECT {EVIDENCE} FROM grf_relation_evidence WHERE relation_id = ?1 LIMIT ?2"),
        &[id.into(), (MAX_SUPPORTS + 1).into()],
        support,
    )
}

pub(super) fn evidence_page(
    view: &Query<'_>,
    id: &str,
    after: &[String],
) -> Result<Vec<Support>, SqlError> {
    let key = |n| after.get(n).map_or("", String::as_str);
    view.query_all(&format!("SELECT {EVIDENCE} FROM grf_relation_evidence WHERE relation_id = ?1 \
        AND (document_id, mention_id, role) > (?2, ?3, ?4) ORDER BY document_id, mention_id, role LIMIT ?5"),
        &[id.into(), key(0).into(), key(1).into(), key(2).into(), (MAX_SCAN + 1).into()], support)
}

/// 随 grf@1 同事务初始化。只探测提及是否存在，不读取任何提及载荷。
pub(super) fn initialize(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    let has_mentions = extract::has_mentions(&tx.query_view())?;
    let phase = if has_mentions {
        "backfill_required"
    } else {
        "current"
    };
    tx.execute(
        "INSERT INTO grf_projection_state (key, phase, scan_complete) VALUES ('project', ?1, ?2)",
        &[phase.into(), (!has_mentions).into()],
    )?;
    Ok(())
}

pub(super) fn coverage(view: &Query<'_>) -> Result<(u64, ProjectionStatus), SqlError> {
    let (generation, mut status) = view.query_row(
        "SELECT generation, phase, reason, pending_documents FROM grf_projection_state WHERE key = 'project'",
        &[],
        |r| Ok((u64::try_from(r.get_i64(0)?).map_err(|_| SqlError::row_shape(0))?, ProjectionStatus {
            state: code(r, 1)?,
            reason: r.get_opt_text(2)?.map(|text| parse_enum(&text).ok_or_else(|| SqlError::row_shape(2))).transpose()?,
            pending: Some(u64::try_from(r.get_i64(3)?).map_err(|_| SqlError::row_shape(3))?),
        })),
    )?;
    // 只读接口阶段：空图（代次 0）之后首次抽取可能还未接失效回调，不能继续声称完整。
    if status.state == ProjectionState::Current && generation == 0 && extract::has_mentions(view)? {
        status.state = ProjectionState::BackfillRequired;
    }
    if status.state == ProjectionState::BackfillRequired {
        status.pending = None;
    }
    Ok((generation, status))
}

pub(super) fn has_projection_documents(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM grf_doc_projection WHERE state != 'removed')",
        &[],
    )? != 0)
}

pub(super) fn relations_at_mention(
    view: &Query<'_>,
    mention: &str,
) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT DISTINCT relation_id FROM grf_relation_evidence WHERE mention_id = ?1 AND deleted = 0 \
         ORDER BY relation_id LIMIT 17",
        &[mention.into()],
        |row| row.get_text(0),
    )
}
