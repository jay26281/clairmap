//! 按原基础身份或已重放的支持槽查已发布的活支持。

use super::{MAX_SUPPORTS, Query, SUPPORT, SqlError, Support, full_id, support};
use crate::modules::resolve::replay::SupportSlot;

pub(in crate::modules::resolve) struct SplitSupport {
    pub(in crate::modules::resolve) slot: SupportSlot,
    pub(in crate::modules::resolve) evidence: Support,
    pub(in crate::modules::resolve) partition: Option<String>,
    pub(in crate::modules::resolve) effective: String,
    pub(in crate::modules::resolve) active_target: bool,
}

/// 只用于跳过没有拆分日志的项目。具体的支持搬移须从已验签的胜支取得。
pub(in crate::modules::resolve) fn has_splits(view: &Query<'_>) -> Result<bool, SqlError> {
    view.query_row(
        "SELECT EXISTS(SELECT 1 FROM ers_decision WHERE kind='split')",
        &[],
        |row| Ok(row.get_i64(0)? != 0),
    )
}

pub(in crate::modules::resolve) fn supports(
    view: &Query<'_>,
    basis: &str,
) -> Result<Option<Vec<SplitSupport>>, SqlError> {
    matching_supports(view, "s.basis_entity_id=?1", basis)
}

pub(in crate::modules::resolve) fn supports_for_effective(
    view: &Query<'_>,
    id: &str,
) -> Result<Option<Vec<SplitSupport>>, SqlError> {
    matching_supports(view, "s.effective_entity_id=?1", id)
}

pub(in crate::modules::resolve) fn supports_for_slots(
    view: &Query<'_>,
    slots: &[SupportSlot],
) -> Result<Option<Vec<SplitSupport>>, SqlError> {
    if slots.len() > MAX_SUPPORTS as usize {
        return Ok(None);
    }
    let keys: Vec<_> = slots
        .iter()
        .map(|slot| (&slot.basis_entity_id, &slot.mention_id, &slot.role))
        .collect();
    let keys = serde_json::to_string(&keys).map_err(|_| SqlError::row_shape(0))?;
    matching_supports(
        view,
        "(s.basis_entity_id,s.mention_id,s.support_role) IN (\
         SELECT value->>0,value->>1,value->>2 FROM json_each(?1))",
        &keys,
    )
}

fn matching_supports(
    view: &Query<'_>,
    selector: &str,
    argument: &str,
) -> Result<Option<Vec<SplitSupport>>, SqlError> {
    let rows = view.query_all(
        &format!(
            "SELECT {SUPPORT}, s.partition_entity_id, s.effective_entity_id, \
             coalesce(e.deleted=0 AND e.id=e.canonical_id, 0), s.basis_entity_id \
             FROM ers_entity_mention s LEFT JOIN ers_entity e ON e.id=s.effective_entity_id \
             WHERE {selector} AND s.deleted=0 AND s.effective_entity_id IS NOT NULL LIMIT ?2"
        ),
        &[argument.into(), (MAX_SUPPORTS + 1).into()],
        |row| {
            let partition = row.get_opt_text(10)?;
            let effective = row.get_text(11)?;
            if partition.as_deref().is_some_and(|id| !full_id(id, "ent_")) {
                return Err(SqlError::row_shape(10));
            }
            if !full_id(&effective, "ent_") {
                return Err(SqlError::row_shape(11));
            }
            let evidence = support(row)?;
            Ok(SplitSupport {
                slot: SupportSlot {
                    basis_entity_id: row.get_text(13)?,
                    mention_id: evidence.mention.clone(),
                    role: evidence.role.clone(),
                },
                evidence,
                partition,
                effective,
                active_target: row.get_i64(12)? != 0,
            })
        },
    )?;
    Ok((rows.len() <= MAX_SUPPORTS as usize).then_some(rows))
}
