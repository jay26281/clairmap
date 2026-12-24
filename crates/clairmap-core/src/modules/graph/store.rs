//! 关系、关系证据及发布覆盖的私有查询。

use clairmap_contracts::entity::{ProjectionState, ProjectionStatus};
use clairmap_contracts::ontology::{AttributePair, RelationType, Source, Status};
use clairmap_contracts::relation::RelationBasis;
use serde::de::DeserializeOwned;

use crate::infra::db::{Query, Row, SqlError, Tx, enum_text, parse_enum};
use crate::modules::extract;
use crate::modules::resolve::{MAX_SCAN, Support, full_id, sources, valid_role};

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

pub(super) fn risk_edges(view: &Query<'_>, documents: &[String]) -> Result<Vec<Edge>, SqlError> {
    let documents = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        &format!("SELECT {COLS} FROM (
           SELECT DISTINCT e.relation_id FROM json_each(?1) j CROSS JOIN grf_relation_evidence e
           ON e.document_id=j.value WHERE e.deleted=0
        ) keys CROSS JOIN grf_relation r ON r.id=keys.relation_id
        WHERE r.deleted=0 AND r.state<>'rejected' AND r.relation_type IN
          ('uses_credential','authenticates_to','points_to','part_of','has_account','member_of','has_permission','pairs_with')
        ORDER BY r.id"),
        &[documents.as_str().into()],
        edge,
    )
}

pub(super) fn edges(
    view: &Query<'_>,
    (after, scan): (&str, u32),
    types: &[RelationType],
    (state, basis): (Option<&str>, Option<RelationBasis>),
    historical: bool,
    entity: Option<&str>,
    documents: &[String],
) -> Result<Vec<Edge>, SqlError> {
    let types = serde_json::to_string(types).map_err(|_| SqlError::row_shape(0))?;
    let docs = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    let by_basis = match basis {
        None => "",
        Some(basis) if !crate::infra::db::has_migration(view, "grf", 3)? => {
            if basis == RelationBasis::CrossDocument {
                return Ok(Vec::new());
            }
            ""
        }
        Some(RelationBasis::Local) => {
            "AND NOT EXISTS(SELECT 1 FROM grf_xref_edge x WHERE x.relation_id=r.id)"
        }
        Some(RelationBasis::CrossDocument) => {
            "AND EXISTS(SELECT 1 FROM grf_xref_edge x WHERE x.relation_id=r.id)"
        }
    };
    view.query_all(&format!("SELECT {COLS} FROM grf_relation r WHERE r.id > ?1 \
        AND (?2 = '[]' OR r.relation_type IN (SELECT value FROM json_each(?2))) AND ((?3 IS NULL AND r.state != 'rejected') OR r.state = ?3) AND (?4 OR r.deleted = 0) \
        AND (?5 IS NULL OR r.from_entity_id = ?5 OR r.to_entity_id = ?5 OR ?4) \
        AND (?6 = '[]' OR r.id IN (SELECT relation_id FROM grf_relation_evidence \
            WHERE document_id IN (SELECT value FROM json_each(?6)) AND (?4 OR deleted = 0))) \
        {by_basis} ORDER BY r.id LIMIT ?7"),
        &[after.into(), types.as_str().into(), state.into(), historical.into(), entity.into(), docs.as_str().into(), (scan + 1).into()], edge)
}

/// 两个方向分别沿端点索引取有界窗口，再去重、按基础 ID 合并。
pub(super) fn incident_edges(
    view: &Query<'_>,
    id: &str,
    after: &str,
    scan: u32,
) -> Result<Vec<Edge>, SqlError> {
    // 条数直接写进语句：绑定的 LIMIT 每次执行都会让 SQLite 重编译一遍，一页页读时占去三成时间。
    let limit = scan + 1;
    view.query_all(
        &format!("SELECT {COLS} FROM grf_relation r WHERE r.id IN (\
            SELECT id FROM (SELECT id FROM grf_relation WHERE from_entity_id=?1 AND id>?2 AND deleted=0 ORDER BY id LIMIT {limit}) \
            UNION SELECT id FROM (SELECT id FROM grf_relation WHERE to_entity_id=?1 AND id>?2 AND deleted=0 ORDER BY id LIMIT {limit})\
            ) ORDER BY r.id LIMIT {limit}"),
        &[id.into(), after.into()],
        edge,
    )
}

/// 各实体有多少条活的基础边（两端分别数到 `cap` 为止），用来估数它要读多少。
pub(super) fn incident_sizes(
    view: &Query<'_>,
    ids: &[&str],
    cap: u32,
) -> Result<Vec<(String, u32)>, SqlError> {
    let ids = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        &format!(
            "SELECT j.value,
            (SELECT count(*) FROM (SELECT 1 FROM grf_relation INDEXED BY grf_relation_from
               WHERE from_entity_id=j.value AND deleted=0 LIMIT {cap}))
          + (SELECT count(*) FROM (SELECT 1 FROM grf_relation INDEXED BY grf_relation_to
               WHERE to_entity_id=j.value AND deleted=0 LIMIT {cap}))
         FROM json_each(?1) j"
        ),
        &[ids.as_str().into()],
        |row| {
            let size = u32::try_from(row.get_i64(1)?).map_err(|_| SqlError::row_shape(1))?;
            Ok((row.get_text(0)?, size))
        },
    )
}

/// 相连关系的大致条数：同类、同方向、同一对端只算一条，不逐条核对证据。只用来排先后，不作数目给人看。
pub(super) fn rough_degrees(
    view: &Query<'_>,
    ids: &[&str],
) -> Result<Vec<(String, u64)>, SqlError> {
    let ids = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        "SELECT j.value, (SELECT count(*) FROM (SELECT DISTINCT relation_type, to_entity_id
                   FROM grf_relation INDEXED BY grf_relation_from
                   WHERE from_entity_id=j.value AND deleted=0 AND state!='rejected'))
              + (SELECT count(*) FROM (SELECT DISTINCT relation_type, from_entity_id
                   FROM grf_relation INDEXED BY grf_relation_to
                   WHERE to_entity_id=j.value AND deleted=0 AND state!='rejected'))
         FROM json_each(?1) j",
        &[ids.as_str().into()],
        |row| {
            let count = u64::try_from(row.get_i64(1)?).map_err(|_| SqlError::row_shape(1))?;
            Ok((row.get_text(0)?, count))
        },
    )
}

/// 全项目的基础边是否多于 `most` 条；数到分界为止。
pub(super) fn more_relations_than(view: &Query<'_>, most: u32) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        &format!("SELECT count(*) FROM (SELECT 1 FROM grf_relation LIMIT {most}+1)"),
        &[],
    )? > i64::from(most))
}

/// 批量沿两个端点索引读取基础边，每条基础边一行。
pub(super) fn incident_for_list(
    view: &Query<'_>,
    ids: &[&str],
    after: &str,
) -> Result<Vec<Edge>, SqlError> {
    incident_for_nodes(view, ids, after, None, MAX_SCAN)
}

pub(super) fn incident_for_nodes(
    view: &Query<'_>,
    ids: &[&str],
    after: &str,
    state: Option<&str>,
    scan: u32,
) -> Result<Vec<Edge>, SqlError> {
    let ids = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    let limit = scan + 1;
    view.query_all(
        &format!(
            "WITH candidates(id) AS (
            SELECT r.id FROM json_each(?1) j
              CROSS JOIN grf_relation r INDEXED BY grf_relation_from ON r.from_entity_id=j.value
              WHERE r.id>?2 AND r.deleted=0 AND ((?3 IS NULL AND r.state!='rejected') OR r.state=?3)
            UNION
            SELECT r.id FROM json_each(?1) j
              CROSS JOIN grf_relation r INDEXED BY grf_relation_to ON r.to_entity_id=j.value
              WHERE r.id>?2 AND r.deleted=0 AND ((?3 IS NULL AND r.state!='rejected') OR r.state=?3)
         ) SELECT {COLS} FROM candidates c JOIN grf_relation r ON c.id=r.id
           ORDER BY r.id LIMIT {limit}"
        ),
        &[ids.as_str().into(), after.into(), state.into()],
        edge,
    )
}

/// 只沿既有端点索引读这一对的活边；对称边可能以任一方向落库。
pub(super) fn parallel_edges(
    view: &Query<'_>,
    edge: &Edge,
    limit: u32,
) -> Result<Vec<Edge>, SqlError> {
    let (Some(from), Some(to)) = (edge.from.as_deref(), edge.to.as_deref()) else {
        return Ok(Vec::new());
    };
    let ty = enum_text(&edge.ty).ok_or_else(|| SqlError::row_shape(1))?;
    let direction = |first, second| {
        format!(
            "SELECT {COLS} FROM grf_relation r INDEXED BY grf_relation_from
         WHERE r.from_entity_id=?{first} AND r.to_entity_id=?{second}
           AND r.deleted=0 AND r.relation_type=?3"
        )
    };
    // 同类型的边通常遍布全项目，沿端点索引缩小范围再核对另一端和类型。
    let mut sql = direction(1, 2);
    if edge.ty.is_symmetric() && from != to {
        sql.push_str(" UNION ALL ");
        sql.push_str(&direction(2, 1));
    }
    sql.push_str(" ORDER BY 1 LIMIT ?4");
    view.query_all(
        &sql,
        &[from.into(), to.into(), ty.as_str().into(), limit.into()],
        self::edge,
    )
}

/// 一页边里还有别的活边与之平行的那些；其余的自成一组，不必逐条再查。
/// 起点的邻边整页只读一遍。逐条边各读一遍时，起点一热（一台主机几万个账号）就是平方级。
pub(super) fn with_parallel(
    view: &Query<'_>,
    page: &[Edge],
) -> Result<std::collections::HashSet<String>, SqlError> {
    use std::collections::{BTreeSet, HashMap, HashSet};
    let mut wanted = HashMap::<(&str, &str), Vec<&Edge>>::new();
    let mut starts = BTreeSet::new();
    for edge in page {
        let (Some(from), Some(to)) = (edge.from.as_deref(), edge.to.as_deref()) else {
            continue;
        };
        starts.insert(from);
        wanted.entry((from, to)).or_default().push(edge);
        if edge.ty.is_symmetric() && from != to {
            starts.insert(to);
            wanted.entry((to, from)).or_default().push(edge);
        }
    }
    let starts = serde_json::to_string(&starts).map_err(|_| SqlError::row_shape(0))?;
    let mut found = HashSet::new();
    view.for_each(
        "SELECT r.id,r.from_entity_id,r.to_entity_id,r.relation_type FROM json_each(?1) j
         CROSS JOIN grf_relation r INDEXED BY grf_relation_from ON r.from_entity_id=j.value
         WHERE r.deleted=0 AND r.to_entity_id IS NOT NULL",
        &[starts.as_str().into()],
        |row| {
            if let Some(edges) = wanted.get(&(row.get_str(1)?, row.get_str(2)?)) {
                let (id, ty) = (row.get_str(0)?, code::<RelationType>(row, 3)?);
                found.extend(
                    edges
                        .iter()
                        .filter(|edge| edge.ty == ty && edge.id != id)
                        .map(|edge| edge.id.clone()),
                );
            }
            Ok(true)
        },
    )?;
    Ok(found)
}

pub(super) fn supports(view: &Query<'_>, id: &str) -> Result<Vec<Support>, SqlError> {
    view.query_all(
        &format!("SELECT {EVIDENCE} FROM grf_relation_evidence WHERE relation_id = ?1"),
        &[id.into()],
        support,
    )
}

pub(super) fn supports_for_edges(
    view: &Query<'_>,
    ids: &[&str],
) -> Result<Option<std::collections::HashMap<String, Vec<Support>>>, SqlError> {
    const LIMIT: u32 = 8192;
    let ids = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    let rows = view.query_all(
        &format!(
            "SELECT {EVIDENCE}, relation_id FROM json_each(?1) j
                  CROSS JOIN grf_relation_evidence ON relation_id=j.value LIMIT {LIMIT}+1"
        ),
        &[ids.as_str().into()],
        |row| Ok((row.get_text(10)?, support(row)?)),
    )?;
    if rows.len() > LIMIT as usize {
        return Ok(None);
    }
    let mut supports = std::collections::HashMap::<String, Vec<_>>::new();
    for (id, support) in rows {
        supports.entry(id).or_default().push(support);
    }
    Ok(Some(supports))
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
            failed: None,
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

pub(super) fn has_current_documents(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT published_documents FROM grf_projection_state WHERE key='project'",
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
