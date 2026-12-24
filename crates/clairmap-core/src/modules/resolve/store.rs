//! 实体表的 SQL，全部按快照读取。

use std::collections::HashMap;

use clairmap_contracts::entity::{EntityAlias, EntityAliasValue, EntityMember};
use clairmap_contracts::ontology::{EntityType, Source, Status};
use serde::de::DeserializeOwned;

use super::read::{MAX_SCAN, Support, full_id, sources};
use crate::infra::db::{Query, Row, SqlError, parse_enum};

pub(super) mod split_successor;

pub(super) struct Basis {
    pub(super) member: EntityMember,
    pub(super) canonical_id: String,
    pub(super) state: Status,
    pub(super) confidence: f32,
    pub(super) sources: Vec<Source>,
}

const BASIS: &str = "e.id, e.entity_type, e.identity_kind, e.canon_v, e.label, e.normalized, e.deleted, e.canonical_id, e.state, e.confidence, e.sources_json";
const SUPPORT: &str = "s.document_id, s.mention_id, s.support_role, s.source, s.evidence_generation, s.payload_revision, s.payload_revision_by, s.ingest_hlc, s.observed_ms, s.deleted OR s.effective_entity_id IS NULL";
// 已分配给别类的活跃支持不计入原基础成员；历史支持以最后分区归类。
const SUPPORT_CLASS: &str = "(s.effective_entity_id = ?1 OR (s.effective_entity_id IS NULL AND coalesce(s.partition_entity_id, s.basis_entity_id) IN (SELECT id FROM ers_entity WHERE canonical_id = ?1)))";

fn code<T: DeserializeOwned>(r: &Row<'_>, col: usize) -> Result<T, SqlError> {
    parse_enum(&r.get_text(col)?).ok_or_else(|| SqlError::row_shape(col))
}

fn member(r: &Row<'_>) -> Result<EntityMember, SqlError> {
    let id = r.get_text(0)?;
    if !full_id(&id, "ent_") {
        return Err(SqlError::row_shape(0));
    }
    Ok(EntityMember {
        id,
        entity_type: code(r, 1)?,
        identity_kind: code(r, 2)?,
        canon_v: r
            .get_opt_i64(3)?
            .map(|n| u32::try_from(n).map_err(|_| SqlError::row_shape(3)))
            .transpose()?,
        label: r.get_opt_text(4)?,
        normalized: r.get_opt_text(5)?,
        retired: r.get_i64(6)? != 0,
    })
}

fn basis_row(r: &Row<'_>) -> Result<Basis, SqlError> {
    let confidence = r.get_f64(9)?;
    if !(0.0..=1.0).contains(&confidence) {
        return Err(SqlError::row_shape(9));
    }
    Ok(Basis {
        member: member(r)?,
        canonical_id: r.get_text(7)?,
        state: code(r, 8)?,
        confidence: confidence as f32,
        sources: sources(&r.get_text(10)?)?,
    })
}

fn support(r: &Row<'_>) -> Result<Support, SqlError> {
    let role = r.get_text(2)?;
    let document = r.get_text(0)?;
    let mention = r.get_text(1)?;
    if !full_id(&document, "doc_") || !full_id(&mention, "men_") || !super::read::valid_role(&role)
    {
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

pub(super) fn basis(view: &Query<'_>, id: &str) -> Result<Option<Basis>, SqlError> {
    view.query_opt(
        &format!("SELECT {BASIS} FROM ers_entity e WHERE e.id = ?1"),
        &[id.into()],
        basis_row,
    )
}

pub(super) fn lookup(view: &Query<'_>, id: &str) -> Result<Option<Basis>, SqlError> {
    if let Some(row) = basis(view, id)? {
        return Ok(Some(row));
    }
    let mut rows = view.query_all(
        &format!("SELECT DISTINCT {BASIS} FROM ers_alias a JOIN ers_entity e ON e.id = a.basis_entity_id \
            WHERE a.legacy_id = ?1 AND a.deleted = 0 ORDER BY e.id LIMIT 2"),
        &[id.into()], basis_row,
    )?;
    if rows.len() > 1 {
        return Err(SqlError::row_shape(0));
    }
    Ok(rows.pop())
}

pub(super) fn entities(
    view: &Query<'_>,
    after: &str,
    types: &[EntityType],
    state: Option<&str>,
    historical: bool,
    documents: &[String],
    limit: u32,
) -> Result<Vec<Basis>, SqlError> {
    let types = serde_json::to_string(types).map_err(|_| SqlError::row_shape(0))?;
    let docs = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        &format!("SELECT {BASIS} FROM ers_entity e WHERE e.id > ?1 AND e.id = e.canonical_id \
            AND (?2 = '[]' OR e.entity_type IN (SELECT value FROM json_each(?2))) \
            AND ((?3 IS NULL AND e.state != 'rejected') OR e.state = ?3) AND (?4 OR e.deleted = 0) \
            AND (?5 = '[]' OR e.id IN (SELECT s.effective_entity_id FROM ers_entity_mention s \
                WHERE s.document_id IN (SELECT value FROM json_each(?5)) AND s.deleted = 0) \
              OR (?4 AND e.id IN (SELECT b.canonical_id FROM ers_entity_mention s JOIN ers_entity b \
                ON b.id = coalesce(s.partition_entity_id, s.basis_entity_id) \
                WHERE s.effective_entity_id IS NULL AND s.document_id IN (SELECT value FROM json_each(?5)))) \
              OR (?4 AND e.id IN (SELECT s.effective_entity_id FROM ers_entity_mention s WHERE s.document_id IN (SELECT value FROM json_each(?5))))) \
            ORDER BY e.id LIMIT ?6"),
        &[after.into(), types.as_str().into(), state.into(), historical.into(), docs.as_str().into(), limit.into()], basis_row,
    )
}

/// 统计只读规范 ID、类型与状态，不读标签、规范值或别名。候选仍须逐一核对活跃支持。
pub(super) fn stats_candidates(
    view: &Query<'_>,
    after: &str,
    state: Option<&str>,
    scan: u32,
) -> Result<Vec<(String, Option<EntityType>)>, SqlError> {
    // 先截原始键窗口：即使整库都是不计数的成员或墓碑，本次也不遍历余下主键。
    view.query_all(
        "SELECT id, CASE WHEN id=canonical_id AND deleted=0 AND state!='rejected' AND (?3 IS NULL OR state=?3) THEN entity_type END, state FROM ers_entity \
         WHERE id > ?1 ORDER BY id LIMIT ?2",
        &[after.into(), (scan + 1).into(), state.into()],
        |row| {
            let id = row.get_text(0)?;
            if !full_id(&id, "ent_") { return Err(SqlError::row_shape(0)); }
            let ty = row.get_opt_text(1)?.map(|ty| parse_enum(&ty).ok_or_else(|| SqlError::row_shape(1))).transpose()?;
            if ty.is_some() && !matches!(code(row, 2)?, Status::Candidate | Status::Confirmed) {
                return Err(SqlError::row_shape(2));
            }
            Ok((id, ty))
        },
    )
}

// 历史支持沿最后分区或基础身份查，避免为每个实体扫一遍全库的空归属行。
// 不设条数上限：常见的口令、网关地址全项目归一个实体，处数随资料一直涨，截断会把数报错。
pub(super) fn supports(view: &Query<'_>, canonical: &str) -> Result<Vec<Support>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {SUPPORT} FROM ers_entity_mention s WHERE s.effective_entity_id=?1
          UNION ALL
          SELECT {SUPPORT} FROM ers_entity_mention s INDEXED BY ers_entity_mention_partition
            WHERE s.partition_entity_id IS NOT NULL AND s.effective_entity_id IS NULL
            AND s.partition_entity_id IN (SELECT id FROM ers_entity WHERE canonical_id=?1)
          UNION ALL
          SELECT {SUPPORT} FROM ers_entity e JOIN ers_entity_mention s ON s.basis_entity_id=e.id
            WHERE e.canonical_id=?1 AND s.partition_entity_id IS NULL AND +s.effective_entity_id IS NULL"
        ),
        &[canonical.into()],
        support,
    )
}

pub(super) fn live_supports(view: &Query<'_>, canonical: &str) -> Result<Vec<Support>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {SUPPORT} FROM ers_entity_mention s INDEXED BY ers_entity_mention_effective
                  WHERE s.effective_entity_id=?1 AND s.deleted=0"
        ),
        &[canonical.into()],
        support,
    )
}

/// 从第 `skip` 处起的 `limit` 处活跃证据；处数极多时先认一认有没有要找的。
pub(super) fn live_supports_page(
    view: &Query<'_>,
    canonical: &str,
    skip: u32,
    limit: u32,
) -> Result<Vec<Support>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {SUPPORT} FROM ers_entity_mention s INDEXED BY ers_entity_mention_effective
                  WHERE s.effective_entity_id=?1 AND s.deleted=0 LIMIT {limit} OFFSET {skip}"
        ),
        &[canonical.into()],
        support,
    )
}

pub(super) struct SupportDocument {
    pub(super) document: String,
    pub(super) first_generation: u32,
    pub(super) last_generation: u32,
    pub(super) count: u64,
}

/// 活跃证据分布在哪些资料里，每份是哪一代、有几处；按资料编号分页。
pub(super) fn live_support_documents(
    view: &Query<'_>,
    canonical: &str,
    after: &str,
    limit: u32,
) -> Result<Vec<SupportDocument>, SqlError> {
    view.query_all(
        "SELECT document_id,min(evidence_generation),max(evidence_generation),count(*)
         FROM ers_entity_mention INDEXED BY ers_entity_mention_effective
         WHERE effective_entity_id=?1 AND document_id>?2 AND deleted=0
         GROUP BY document_id ORDER BY document_id LIMIT ?3",
        &[canonical.into(), after.into(), i64::from(limit).into()],
        |r| {
            let number = |i| {
                r.get_i64(i)
                    .and_then(|n| u32::try_from(n).map_err(|_| SqlError::row_shape(i)))
            };
            Ok(SupportDocument {
                document: r.get_text(0)?,
                first_generation: number(1)?,
                last_generation: number(2)?,
                count: number(3)?.into(),
            })
        },
    )
}

/// 只取一份资料里的活跃证据，同样分批。
pub(super) fn live_supports_in(
    view: &Query<'_>,
    canonical: &str,
    document: &str,
    skip: u32,
    limit: u32,
) -> Result<Vec<Support>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {SUPPORT} FROM ers_entity_mention s INDEXED BY ers_entity_mention_document
                  WHERE s.document_id=?2 AND s.effective_entity_id=?1 AND s.deleted=0
                  LIMIT {limit} OFFSET {skip}"
        ),
        &[canonical.into(), document.into()],
        support,
    )
}

/// 只取一条提及对一个实体的活跃证据。
pub(super) fn live_supports_at(
    view: &Query<'_>,
    canonical: &str,
    mention: &str,
) -> Result<Vec<Support>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {SUPPORT} FROM ers_entity_mention s INDEXED BY ers_entity_mention_mention
                  WHERE s.mention_id=?2 AND s.effective_entity_id=?1 AND s.deleted=0"
        ),
        &[canonical.into(), mention.into()],
        support,
    )
}

pub(super) fn risk_supports(
    view: &Query<'_>,
    doc: &str,
) -> Result<Vec<(String, EntityType, Support)>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {SUPPORT},s.effective_entity_id,e.entity_type
         FROM ers_entity_mention s INDEXED BY ers_entity_mention_document
         JOIN ers_entity e ON e.id=s.effective_entity_id
         WHERE s.document_id=?1 AND s.deleted=0 ORDER BY s.effective_entity_id"
        ),
        &[doc.into()],
        |r| Ok((r.get_text(10)?, code(r, 11)?, support(r)?)),
    )
}

pub(crate) struct RiskMember {
    pub(crate) canonical: String,
    pub(crate) state: Status,
    pub(crate) member: EntityMember,
    pub(crate) edited_account: bool,
}

// 新分区、曾搬出支持的基础成员和人工合并的目标，都可能使原规范值与现证据分开。
// 保留已退役的搬移槽作为标记，避免最后一条支持退役后重新采用旧值。
const RISK_EDITED_MEMBER: &str = "e.identity_kind='manual_partition' OR (
    EXISTS(SELECT 1 FROM ers_decision WHERE kind='split') AND EXISTS(
        SELECT 1 FROM ers_entity_mention s
        WHERE s.basis_entity_id=e.id AND s.partition_entity_id IS NOT NULL
    )) OR (
    EXISTS(SELECT 1 FROM ers_decision WHERE kind='merge') AND EXISTS(
        SELECT 1 FROM ers_decision d INDEXED BY ers_decision_entity
        WHERE d.target_entity_id=e.id AND d.kind='merge'
    ))";

pub(super) fn risk_members(view: &Query<'_>, ids: &str) -> Result<Vec<RiskMember>, SqlError> {
    view.query_all(
        &format!("SELECT e.id,e.entity_type,e.identity_kind,e.canon_v,e.label,e.normalized,e.deleted,c.id,c.state,
             CASE WHEN c.entity_type='account' AND c.state!='rejected'
                  AND ({RISK_EDITED_MEMBER}) THEN 1 ELSE 0 END
         FROM json_each(?1) j CROSS JOIN ers_entity c ON c.id=j.value AND c.canonical_id=c.id
         CROSS JOIN ers_entity e INDEXED BY ers_entity_canonical ON e.canonical_id=c.id"),
        &[ids.into()],
        |r| Ok(RiskMember { canonical: r.get_text(7)?, state: code(r, 8)?, member: member(r)?, edited_account: r.get_i64(9)? != 0 }),
    )
}

/// 资料的风险依赖索引可能仍登记着合拆前的成员 ID。
pub(super) fn risk_edited_accounts(view: &Query<'_>, ids: &str) -> Result<Vec<String>, SqlError> {
    view.query_all(
        &format!(
            "WITH edited AS (
            SELECT DISTINCT c.canonical_id FROM json_each(?1) j
            CROSS JOIN ers_entity c ON c.id=j.value
            WHERE c.entity_type='account'
              AND EXISTS(SELECT 1 FROM ers_decision WHERE kind IN ('merge','split'))
              AND EXISTS(SELECT 1 FROM ers_entity e INDEXED BY ers_entity_canonical
                         WHERE e.canonical_id=c.canonical_id AND ({RISK_EDITED_MEMBER}))
         ) SELECT m.id FROM edited c
         CROSS JOIN ers_entity m INDEXED BY ers_entity_canonical ON m.canonical_id=c.canonical_id"
        ),
        &[ids.into()],
        |row| row.get_text(0),
    )
}

#[derive(Clone, Default)]
pub(super) struct RiskSupportPosition {
    pub(super) account: String,
    pub(super) document: String,
    pub(super) mention: String,
    role: String,
    basis: String,
}

pub(super) struct RiskSupportSlot {
    pub(super) position: RiskSupportPosition,
    pub(super) member: String,
    pub(super) generation: u32,
    pub(super) revision: u64,
    pub(super) revision_by: Option<String>,
    pub(super) ingest_hlc: Option<i64>,
}

/// 按活跃支持索引分页。页键包含原始支持槽的全部排序字段。
pub(super) fn risk_account_supports(
    view: &Query<'_>,
    ids: &str,
    after: &RiskSupportPosition,
    limit: u32,
) -> Result<Vec<RiskSupportSlot>, SqlError> {
    view.query_all(
        "SELECT s.effective_entity_id,s.document_id,s.mention_id,s.support_role,s.basis_entity_id,
                coalesce(s.partition_entity_id,s.basis_entity_id),s.evidence_generation,
                s.payload_revision,s.payload_revision_by,s.ingest_hlc
         FROM ers_entity_mention s INDEXED BY ers_entity_mention_effective
         WHERE s.effective_entity_id IN (SELECT value FROM json_each(?1)) AND s.deleted=0
           AND (s.effective_entity_id,s.document_id,s.mention_id,s.support_role,s.basis_entity_id)
                > (?2,?3,?4,?5,?6)
         ORDER BY s.effective_entity_id,s.document_id,s.mention_id,s.support_role,s.basis_entity_id
         LIMIT ?7",
        &[
            ids.into(),
            after.account.as_str().into(),
            after.document.as_str().into(),
            after.mention.as_str().into(),
            after.role.as_str().into(),
            after.basis.as_str().into(),
            limit.into(),
        ],
        |row| {
            let position = RiskSupportPosition {
                account: row.get_text(0)?,
                document: row.get_text(1)?,
                mention: row.get_text(2)?,
                role: row.get_text(3)?,
                basis: row.get_text(4)?,
            };
            if !full_id(&position.document, "doc_")
                || !full_id(&position.mention, "men_")
                || !super::read::valid_role(&position.role)
            {
                return Err(SqlError::row_shape(1));
            }
            Ok(RiskSupportSlot {
                position,
                member: row.get_text(5)?,
                generation: u32::try_from(row.get_i64(6)?).map_err(|_| SqlError::row_shape(6))?,
                revision: u64::try_from(row.get_i64(7)?).map_err(|_| SqlError::row_shape(7))?,
                revision_by: row.get_opt_text(8)?,
                ingest_hlc: row.get_opt_i64(9)?,
            })
        },
    )
}

#[cfg(test)]
pub(super) fn set_risk_support_fixture(
    tx: &mut crate::infra::db::Tx<'_>,
    document: &str,
    retired: bool,
    generation: u32,
    revision_delta: i64,
) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE ers_entity_mention SET deleted=?2,evidence_generation=?3,
                payload_revision=payload_revision+?4 WHERE document_id=?1",
        &[
            document.into(),
            retired.into(),
            generation.into(),
            revision_delta.into(),
        ],
    )?;
    Ok(())
}

pub(super) fn risk_legacy(view: &Query<'_>, ids: &str) -> Result<Vec<(String, String)>, SqlError> {
    view.query_all(
        "SELECT DISTINCT e.canonical_id,a.legacy_id
         FROM json_each(?1) j CROSS JOIN ers_entity e INDEXED BY ers_entity_canonical ON e.canonical_id=j.value
         CROSS JOIN ers_alias a ON a.basis_entity_id=e.id
         WHERE a.deleted=0 AND a.legacy_id IS NOT NULL ORDER BY e.canonical_id,a.legacy_id",
        &[ids.into()],
        |r| Ok((r.get_text(0)?,r.get_text(1)?)),
    )
}

pub(super) fn risk_rejected(view: &Query<'_>, ids: &str) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT DISTINCT e.canonical_id FROM json_each(?1) j CROSS JOIN ers_entity e ON e.id=j.value
         WHERE e.state='rejected'",
        &[ids.into()], |r| r.get_text(0),
    )
}

/// 为一批关系端点预取身份和活跃支持。高扇出时由调用者逐点复核。
pub(super) type EndpointInputs = (Basis, Vec<Support>);

pub(super) fn live_endpoint_inputs(
    view: &Query<'_>,
    ids: &[&str],
) -> Result<Option<Vec<EndpointInputs>>, SqlError> {
    let Some(mut supports) = live_supports_for(view, ids)? else {
        return Ok(None);
    };
    let ids = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    let bases = view.query_all(
        &format!(
            "SELECT {BASIS} FROM json_each(?1) j
                  CROSS JOIN ers_entity e ON e.id=j.value AND e.canonical_id=e.id"
        ),
        &[ids.as_str().into()],
        basis_row,
    )?;
    Ok(Some(
        bases
            .into_iter()
            .map(|basis| {
                let rows = supports.remove(&basis.member.id).unwrap_or_default();
                (basis, rows)
            })
            .collect(),
    ))
}

pub(super) fn live_supports_for(
    view: &Query<'_>,
    ids: &[&str],
) -> Result<Option<HashMap<String, Vec<Support>>>, SqlError> {
    const LIMIT: usize = 8192;
    let ids = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    let rows = view.query_all(
        &format!(
            "SELECT {SUPPORT}, s.effective_entity_id
                  FROM json_each(?1) j
                  CROSS JOIN ers_entity_mention s INDEXED BY ers_entity_mention_effective
                    ON s.effective_entity_id=j.value AND s.deleted=0 LIMIT {LIMIT}+1"
        ),
        &[ids.as_str().into()],
        |row| Ok((row.get_text(10)?, support(row)?)),
    )?;
    if rows.len() > LIMIT {
        return Ok(None);
    }
    let mut supports = HashMap::<String, Vec<_>>::new();
    for (id, support) in rows {
        supports.entry(id).or_default().push(support);
    }
    Ok(Some(supports))
}

pub(super) fn values(view: &Query<'_>, canonical: &str) -> Result<Vec<(u32, String)>, SqlError> {
    view.query_all(
        "SELECT DISTINCT e.canon_v, e.normalized FROM ers_entity e WHERE e.canonical_id = ?1 \
         AND e.deleted = 0 AND e.normalized IS NOT NULL AND EXISTS (SELECT 1 FROM ers_entity_mention s \
         WHERE s.effective_entity_id = ?1 AND s.deleted = 0 AND coalesce(s.partition_entity_id, s.basis_entity_id) = e.id) \
         ORDER BY e.canon_v, e.normalized LIMIT 2",
        &[canonical.into()], |r| Ok((u32::try_from(r.get_i64(0)?).map_err(|_| SqlError::row_shape(0))?, r.get_text(1)?)),
    )
}

pub(super) fn evidence_rows(
    view: &Query<'_>,
    canonical: &str,
    after: &[String],
) -> Result<Vec<(String, Support)>, SqlError> {
    let key = |n| after.get(n).map_or("", String::as_str);
    view.query_all(&format!("SELECT {SUPPORT}, s.basis_entity_id FROM ers_entity_mention s WHERE {SUPPORT_CLASS} \
            AND (s.document_id, s.mention_id, s.support_role, s.basis_entity_id) > (?2, ?3, ?4, ?5) \
            ORDER BY s.document_id, s.mention_id, s.support_role, s.basis_entity_id LIMIT ?6"),
        &[canonical.into(), key(0).into(), key(1).into(), key(2).into(), key(3).into(), (super::read::page_scan(view) + 1).into()],
        |r| { let id = r.get_text(10)?; if !full_id(&id, "ent_") { return Err(SqlError::row_shape(10)); } Ok((id, support(r)?)) })
}

/// 在规范类的其他成员中寻找候选。输出前仍从活跃支持核实规范值的唯一性。
pub(super) fn matching_member_values(
    view: &Query<'_>,
    ids: &[&str],
    mut matches: impl FnMut(&str) -> bool,
) -> Result<std::collections::HashSet<String>, SqlError> {
    let ids = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    let mut matched = std::collections::HashSet::new();
    view.for_each(
        "SELECT e.canonical_id, e.normalized
         FROM json_each(?1) j
         CROSS JOIN ers_entity e INDEXED BY ers_entity_canonical ON e.canonical_id=j.value
         WHERE e.id<>e.canonical_id AND e.deleted=0 AND e.normalized IS NOT NULL",
        &[ids.as_str().into()],
        |r| {
            let id = r.get_text(0)?;
            if !matched.contains(&id) && matches(&r.get_text(1)?) {
                matched.insert(id);
            }
            Ok(true)
        },
    )?;
    Ok(matched)
}

/// 任何失效的活跃支持都会使整行退出普通列表。通过详情复核的条目，其排序键就是这个计数。
/// 发布时墓碑的有效身份一律置空，只数索引就够，不必逐条回表看 `deleted`。
pub(super) fn ranking_support_counts(
    view: &Query<'_>,
    ids: &[&str],
) -> Result<std::collections::HashMap<String, u64>, SqlError> {
    let ids = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        "SELECT j.value, (SELECT count(*) FROM ers_entity_mention s INDEXED BY ers_entity_mention_effective
                         WHERE s.effective_entity_id=j.value)
         FROM json_each(?1) j",
        &[ids.as_str().into()],
        |r| Ok((r.get_text(0)?, u64::try_from(r.get_i64(1)?).map_err(|_| SqlError::row_shape(1))?)),
    ).map(|rows| rows.into_iter().collect())
}

/// 这些资料里的实体，哪些的活跃出处不少于 `least` 处。
pub(super) fn shared_entities(
    view: &Query<'_>,
    documents: &str,
    least: u32,
) -> Result<Vec<String>, SqlError> {
    view.query_all(
        &format!(
            "WITH ids(id) AS (
               SELECT DISTINCT s.effective_entity_id FROM json_each(?1) j
                 CROSS JOIN ers_entity_mention s INDEXED BY ers_entity_mention_document
                   ON s.document_id=j.value AND s.effective_entity_id IS NOT NULL)
             SELECT id FROM ids WHERE {least}=(SELECT count(*) FROM (
               SELECT 1 FROM ers_entity_mention x INDEXED BY ers_entity_mention_effective
                WHERE x.effective_entity_id=ids.id LIMIT {least}))"
        ),
        &[documents.into()],
        |row| row.get_text(0),
    )
}

/// 这些资料里，哪些含有所给实体中的任何一个。
pub(super) fn documents_with_entities(
    view: &Query<'_>,
    documents: &str,
    entities: &str,
) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT j.value FROM json_each(?1) j WHERE EXISTS(
           SELECT 1 FROM json_each(?2) e
             CROSS JOIN ers_entity_mention s INDEXED BY ers_entity_mention_document
               ON s.document_id=j.value AND s.effective_entity_id=e.value)",
        &[documents.into(), entities.into()],
        |row| row.get_text(0),
    )
}

pub(super) fn aliases(
    view: &Query<'_>,
    canonical: &str,
    after: &str,
) -> Result<Vec<EntityAlias>, SqlError> {
    view.query_all(
        "SELECT a.id, a.basis_entity_id, a.alias_kind, a.name, a.legacy_id, a.mention_id, a.provenance_id, a.source, a.deleted \
         FROM ers_alias a JOIN ers_entity e ON e.id = a.basis_entity_id WHERE e.canonical_id = ?1 AND a.id > ?2 ORDER BY a.id LIMIT ?3",
        &[canonical.into(), after.into(), (MAX_SCAN + 1).into()],
        |r| {
            let id = r.get_text(0)?;
            if !full_id(&id, "als_") { return Err(SqlError::row_shape(0)); }
            let value = match r.get_text(2)?.as_str() {
                "name" => EntityAliasValue::Name { label: r.get_text(3)?, mention_id: r.get_text(5)?, provenance_id: r.get_opt_text(6)? },
                "legacy_id" => EntityAliasValue::LegacyId { legacy_id: r.get_text(4)? },
                _ => return Err(SqlError::row_shape(2)),
            };
            Ok(EntityAlias { id, basis_entity_id: r.get_text(1)?, source: code(r, 7)?, value, retired: r.get_i64(8)? != 0 })
        },
    )
}

pub(super) fn members(
    view: &Query<'_>,
    canonical: &str,
    after: &str,
) -> Result<Vec<EntityMember>, SqlError> {
    view.query_all(&format!("SELECT {BASIS} FROM ers_entity e WHERE e.canonical_id = ?1 AND e.id > ?2 ORDER BY e.id LIMIT ?3"),
        &[canonical.into(), after.into(), (MAX_SCAN + 1).into()], member)
}

pub(super) fn entities_at_mention(
    view: &Query<'_>,
    mention: &str,
) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT DISTINCT effective_entity_id FROM ers_entity_mention WHERE mention_id = ?1 AND deleted = 0 \
         AND effective_entity_id IS NOT NULL ORDER BY effective_entity_id LIMIT 17",
        &[mention.into()],
        |row| row.get_text(0),
    )
}

/// 派生索引只用于发现候选文档，身份见证仍从当前仲裁和签名决定重新取得。
pub(super) fn decision_documents(view: &Query<'_>, ids: &[&str]) -> Result<Vec<String>, SqlError> {
    let mut docs = std::collections::BTreeSet::new();
    for id in ids {
        if !full_id(id, "ent_") {
            return Err(SqlError::invalid_input("需要完整实体 ID"));
        }
        let Some(basis) = lookup(view, id)? else {
            continue;
        };
        let found = view.query_all(
            "SELECT DISTINCT s.document_id FROM ers_entity_mention s \
             JOIN ers_entity e ON e.id=coalesce(s.partition_entity_id,s.basis_entity_id) \
             WHERE e.canonical_id=?1 AND s.deleted=0",
            &[(&basis.canonical_id).into()],
            |r| r.get_text(0),
        )?;
        docs.extend(found);
    }
    Ok(docs.into_iter().collect())
}
