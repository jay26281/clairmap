//! 按原基础身份查已发布的活支持，保留分区与有效归属的区别。

use super::{MAX_SUPPORTS, Query, SUPPORT, SqlError, Support, full_id, support};

pub(in crate::modules::resolve) struct SplitSupport {
    pub(in crate::modules::resolve) evidence: Support,
    pub(in crate::modules::resolve) partition: Option<String>,
    pub(in crate::modules::resolve) effective: String,
    pub(in crate::modules::resolve) active_target: bool,
}

pub(in crate::modules::resolve) fn supports(
    view: &Query<'_>,
    basis: &str,
) -> Result<Option<Vec<SplitSupport>>, SqlError> {
    let rows = view.query_all(
        &format!(
            "SELECT {SUPPORT}, s.partition_entity_id, s.effective_entity_id, \
             coalesce(e.deleted=0 AND e.id=e.canonical_id, 0) \
             FROM ers_entity_mention s LEFT JOIN ers_entity e ON e.id=s.effective_entity_id \
             WHERE s.basis_entity_id=?1 AND s.deleted=0 AND s.effective_entity_id IS NOT NULL LIMIT ?2"
        ),
        &[basis.into(), (MAX_SUPPORTS + 1).into()],
        |row| {
            let partition = row.get_opt_text(10)?;
            let effective = row.get_text(11)?;
            if partition.as_deref().is_some_and(|id| !full_id(id, "ent_")) {
                return Err(SqlError::row_shape(10));
            }
            if !full_id(&effective, "ent_") {
                return Err(SqlError::row_shape(11));
            }
            Ok(SplitSupport {
                evidence: support(row)?,
                partition,
                effective,
                active_target: row.get_i64(12)? != 0,
            })
        },
    )?;
    Ok((rows.len() <= MAX_SUPPORTS as usize).then_some(rows))
}
