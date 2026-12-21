//! 识别整位成员拆出后留下的旧编号。部分拆分和仍作为规范编号的身份沿用原解析。

use std::{borrow::Borrow, collections::BTreeSet};

use clairmap_contracts::entity::EntityIdentityKind;

use super::intent::EntityDecisionError as Error;
use super::manual::load_replay;
use super::read::{ReadError, ReadResult, Snapshot, full_id};
use super::replay::Replay;
use super::store::{
    self, Basis,
    split_successor::{SplitSupport, supports, supports_for_slots},
};
use crate::infra::{
    crypto::keystore::ClientIdentity,
    db::{Query, SqlError},
};

fn retired_member(basis: &Basis) -> bool {
    basis.member.retired && basis.member.id != basis.canonical_id
}

fn rows(
    view: &Query<'_>,
    basis: &Basis,
    replay: Option<&Replay>,
) -> Result<Vec<SplitSupport>, Error> {
    let mut rows = supports(view, &basis.member.id)?.ok_or(Error::Budget)?;
    if let Some(slots) = replay.and_then(|r| r.partition_slots.get(&basis.member.id)) {
        let previous = supports_for_slots(view, slots)?.ok_or(Error::Budget)?;
        rows.extend(previous);
        if rows.len() > super::read::MAX_SUPPORTS as usize {
            return Err(Error::Budget);
        }
    }
    Ok(rows)
}

fn agrees_with_replay(replay: &Replay, row: &SplitSupport) -> bool {
    let partition = row.partition.as_deref();
    // 有签名分配的槽必须匹配胜支。发布时核实的同槽副证也可继承该分区。
    replay
        .assignments
        .get(&row.slot)
        .is_none_or(|winner| Some(winner.entity_id.as_str()) == partition)
        && replay
            .canonical
            .get(partition.unwrap_or(&row.slot.basis_entity_id))
            == Some(&row.effective)
}

pub(super) fn for_write(view: &Query<'_>, replay: &Replay, id: &str) -> Result<Vec<String>, Error> {
    let Some(root) = replay.canonical.get(id).filter(|root| root.as_str() != id) else {
        return Ok(Vec::new());
    };
    let Some(basis) = store::basis(view, id)?.filter(|basis| basis.member.retired) else {
        return Ok(Vec::new());
    };
    if basis.canonical_id != *root {
        return Err(Error::Conflict);
    }
    let mut successors = BTreeSet::new();
    for row in rows(view, &basis, Some(replay))? {
        if !agrees_with_replay(replay, &row) || !row.active_target {
            return Err(Error::Conflict);
        }
        if row.effective == *root {
            return Ok(Vec::new());
        }
        successors.insert(row.effective);
    }
    Ok(successors.into_iter().collect())
}

/// 对不冻结实体决定、但会写入或外送资料的入口，在调用方的当前事务内拒绝旧编号。
pub(crate) fn check_split_id(
    view: &Query<'_>,
    project: &str,
    signer: &ClientIdentity,
    id: &str,
) -> Result<(), Error> {
    if !full_id(id, "ent_") {
        return Err(Error::Usage);
    }
    let Some(basis) = store::lookup(view, id)?.filter(retired_member) else {
        return Ok(());
    };
    let replay = load_replay(view, project, signer, &[])?;
    if replay.canonical.get(&basis.member.id) != Some(&basis.canonical_id) {
        return Err(Error::Conflict);
    }
    let successors = for_write(view, &replay, &basis.member.id)?;
    if successors.is_empty() {
        Ok(())
    } else {
        Err(Error::SplitId(successors))
    }
}

fn read_error(error: Error) -> ReadError {
    match error {
        Error::Budget => ReadError::Budget,
        Error::Sql(error) => ReadError::Sql(error),
        _ => SqlError::row_shape(0).into(),
    }
}

impl Snapshot<'_, '_> {
    /// 详情与导出使用同一读快照中已发布并复核的支持。中间分区的来源须查已验签的胜支。
    pub(crate) fn split_successor_ids<S: Borrow<ClientIdentity>>(
        &self,
        id: &str,
        project: &str,
        signer: impl FnOnce() -> ReadResult<S>,
    ) -> ReadResult<Vec<String>> {
        let Some(basis) = store::lookup(self.view, id)?.filter(retired_member) else {
            return Ok(Vec::new());
        };
        let replay = if basis.member.identity_kind == EntityIdentityKind::ManualPartition {
            Some(load_replay(self.view, project, signer()?.borrow(), &[]).map_err(read_error)?)
        } else {
            None
        };
        let mut successors = BTreeSet::new();
        for row in rows(self.view, &basis, replay.as_ref()).map_err(read_error)? {
            if replay.as_ref().is_some_and(|r| {
                r.canonical.get(&basis.member.id) != Some(&basis.canonical_id)
                    || !agrees_with_replay(r, &row)
            }) {
                return Err(ReadError::StaleCursor);
            }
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
