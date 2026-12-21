//! 识别整位成员拆出后留下的旧编号。部分拆分和仍作为规范编号的身份沿用原解析。

use std::collections::BTreeSet;

use super::intent::EntityDecisionError;
use super::read::{ReadError, ReadResult, Snapshot};
use super::replay::{Replay, SupportSlot};
use super::store::{self, split_successor::supports};
use crate::infra::db::{Query, SqlError};

pub(super) fn for_write(
    view: &Query<'_>,
    replay: &Replay,
    id: &str,
) -> Result<Vec<String>, EntityDecisionError> {
    let Some(root) = replay.canonical.get(id).filter(|root| root.as_str() != id) else {
        return Ok(Vec::new());
    };
    let Some(basis) = store::basis(view, id)?.filter(|basis| basis.member.retired) else {
        return Ok(Vec::new());
    };
    if basis.canonical_id != *root {
        return Err(EntityDecisionError::Conflict);
    }
    let rows = supports(view, id)?.ok_or(EntityDecisionError::Budget)?;
    let mut successors = BTreeSet::new();
    for row in rows {
        let slot = SupportSlot {
            basis_entity_id: id.to_owned(),
            mention_id: row.evidence.mention,
            role: row.evidence.role,
        };
        let partition = row.partition.as_deref();
        // 有签名分配的槽必须匹配胜支。发布时核实的同槽副证也可继承该分区。
        if replay
            .assignments
            .get(&slot)
            .is_some_and(|winner| Some(winner.entity_id.as_str()) != partition)
            || replay.canonical.get(partition.unwrap_or(id)) != Some(&row.effective)
            || !row.active_target
        {
            return Err(EntityDecisionError::Conflict);
        }
        if row.effective == *root {
            return Ok(Vec::new());
        }
        successors.insert(row.effective);
    }
    Ok(successors.into_iter().collect())
}

impl Snapshot<'_, '_> {
    /// 只为按编号打开实体详情取后继。这里使用同一读快照中已发布并复核的支持。
    pub(crate) fn split_successor_ids(&self, id: &str) -> ReadResult<Vec<String>> {
        let Some(basis) = store::lookup(self.view, id)? else {
            return Ok(Vec::new());
        };
        if !basis.member.retired || basis.member.id == basis.canonical_id {
            return Ok(Vec::new());
        }
        let rows = supports(self.view, &basis.member.id)?.ok_or(ReadError::Budget)?;
        let mut successors = BTreeSet::new();
        for row in rows {
            if row.effective == basis.canonical_id {
                return Ok(Vec::new());
            }
            if row.partition.is_none() || !row.active_target {
                return Err(SqlError::row_shape(0).into());
            }
            if row.evidence.checked(self)?.is_some_and(|e| !e.retired) {
                successors.insert(row.effective);
            }
        }
        Ok(successors.into_iter().collect())
    }
}
