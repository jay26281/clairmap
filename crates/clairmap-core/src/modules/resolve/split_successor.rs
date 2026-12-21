//! 识别整位成员拆出的旧编号，以及拆分后仍留在原类的规范编号。

use std::{borrow::Borrow, collections::BTreeSet};

use clairmap_contracts::entity::EntityIdentityKind;

use super::intent::EntityDecisionError as Error;
use super::manual::load_replay;
use super::read::{ReadError, ReadResult, Snapshot, full_id};
use super::replay::{Replay, SupportSlot};
use super::store::{
    self, Basis,
    split_successor::{SplitSupport, has_splits, supports, supports_for_slots},
};
use crate::infra::{
    crypto::keystore::ClientIdentity,
    db::{Query, SqlError},
};
use crate::modules::{extract, ingest, parse};

pub(crate) const REASSIGNED_ID_ADVICE: &str = "entity.split_reassigned_id";

pub(crate) enum SplitId {
    Retired(Vec<String>),
    Reassigned(ReassignedId),
}

pub(crate) struct ReassignedId {
    pub current: String,
    pub former: BTreeSet<String>,
    pub ambiguous: bool,
}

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

fn current_support(view: &Query<'_>, row: &SplitSupport) -> Result<bool, Error> {
    let evidence = &row.evidence;
    if !matches!(
        ingest::document_visibility(view, &evidence.document)?,
        Some(ingest::DocumentVisibility::Current)
    ) || parse::current_ir(view, &evidence.document)?
        .is_none_or(|ir| ir.generation != evidence.generation)
    {
        return Ok(false);
    }
    Ok(
        extract::evidence_location(view, &evidence.mention)?.is_some_and(|loc| {
            !loc.retired
                && loc.document_id == evidence.document
                && loc.revision == evidence.revision
                && evidence.revision_by.as_deref() == Some(loc.revision_by.as_str())
        }),
    )
}

/// 只有胜支上的分配能证明支持曾经搬出。已经合回同类的分配不算换了指向。
fn reassigned(view: &Query<'_>, replay: &Replay, id: &str) -> Result<Option<ReassignedId>, Error> {
    let start = SupportSlot {
        basis_entity_id: id.to_owned(),
        mention_id: String::new(),
        role: String::new(),
    };
    let basis_assignments = replay
        .assignments
        .range(start..)
        .take_while(|(slot, _)| slot.basis_entity_id == id)
        .map(|(_, assignment)| assignment);
    let partition_assignments = replay
        .partition_slots
        .get(id)
        .into_iter()
        .flatten()
        .filter_map(|slot| replay.assignments.get(slot));
    let mut moved = BTreeSet::new();
    for assignment in basis_assignments.chain(partition_assignments) {
        let effective = replay
            .canonical
            .get(&assignment.entity_id)
            .ok_or(Error::Conflict)?;
        if effective != id {
            moved.insert(effective.as_str());
        }
    }
    if moved.is_empty() {
        return Ok(None);
    }
    if replay.canonical.get(id).is_none_or(|root| root != id) {
        return Err(Error::Conflict);
    }
    let basis = store::basis(view, id)?
        .filter(|row| row.canonical_id == id)
        .ok_or(Error::Conflict)?;
    let standalone_deterministic = basis.member.identity_kind == EntityIdentityKind::Deterministic
        && !replay
            .canonical
            .iter()
            .any(|(member, root)| root == id && member != id);
    let mut live_destinations = BTreeSet::new();
    let mut live_slots = BTreeSet::new();
    let (published, mut ambiguous) = match rows(view, &basis, Some(replay)) {
        Ok(rows) => (rows, false),
        Err(Error::Budget) => (Vec::new(), true),
        Err(error) => return Err(error),
    };
    for row in published {
        let agrees = agrees_with_replay(replay, &row) && row.active_target;
        if standalone_deterministic && row.effective == id && agrees && current_support(view, &row)?
        {
            // 单独的确定性身份还持有自己的活支持。拆开重复证据没有把旧号交给另一基础成员。
            return Ok(None);
        }
        if agrees && moved.contains(row.effective.as_str()) && current_support(view, &row)? {
            live_destinations.insert(row.effective);
            live_slots.insert(row.slot);
        } else {
            // 有登记留下、存在过期投影，或不能把副证归到唯一一边时，都不选写入目标。
            ambiguous = true;
        }
    }
    ambiguous |= live_destinations.len() != 1 || live_destinations.len() != moved.len();
    if basis.member.identity_kind == EntityIdentityKind::ManualSoft {
        let identity = replay.identities.get(id).ok_or(Error::Conflict)?;
        let registered = identity
            .supports
            .iter()
            .map(|support| SupportSlot::new(id, &support.evidence, &support.role))
            .filter(|slot| {
                replay
                    .registrations
                    .get(&(slot.mention_id.clone(), slot.role.clone()))
                    .is_some_and(|registration| registration.entity_id == id)
            });
        let mut registered = registered.peekable();
        // 人工登记要能从出生槽核实去向，不能用后来增加的支持冒充原登记。
        ambiguous |=
            registered.peek().is_none() || registered.any(|slot| !live_slots.contains(&slot));
    }
    Ok(Some(ReassignedId {
        current: id.to_owned(),
        former: live_destinations,
        ambiguous,
    }))
}

pub(super) fn for_write(
    view: &Query<'_>,
    replay: &Replay,
    id: &str,
) -> Result<Option<SplitId>, Error> {
    let Some(root) = replay.canonical.get(id) else {
        return Ok(None);
    };
    if root == id {
        return Ok(reassigned(view, replay, id)?.map(SplitId::Reassigned));
    }
    let Some(basis) = store::basis(view, id)?.filter(|basis| basis.member.retired) else {
        return Ok(None);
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
            return Ok(None);
        }
        successors.insert(row.effective);
    }
    Ok(retired(successors))
}

fn retired(successors: BTreeSet<String>) -> Option<SplitId> {
    (!successors.is_empty()).then(|| SplitId::Retired(successors.into_iter().collect()))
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
    let Some(basis) = store::lookup(view, id)? else {
        return Ok(());
    };
    if !retired_member(&basis) && (basis.canonical_id != basis.member.id || !has_splits(view)?) {
        return Ok(());
    }
    let replay = load_replay(view, project, signer, &[])?;
    if match replay.canonical.get(&basis.member.id) {
        Some(id) => id != &basis.canonical_id,
        None => retired_member(&basis),
    } {
        return Err(Error::Conflict);
    }
    match for_write(view, &replay, &basis.member.id)? {
        Some(split) => Err(Error::SplitId(split)),
        None => Ok(()),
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
    pub(crate) fn split_id<S: Borrow<ClientIdentity>>(
        &self,
        id: &str,
        project: &str,
        signer: impl FnOnce() -> ReadResult<S>,
    ) -> ReadResult<Option<SplitId>> {
        let Some(basis) = store::lookup(self.view, id)? else {
            return Ok(None);
        };
        if basis.member.id == basis.canonical_id {
            if !has_splits(self.view)? {
                return Ok(None);
            }
            let replay =
                load_replay(self.view, project, signer()?.borrow(), &[]).map_err(read_error)?;
            return read_reassigned(self.view, &replay, &basis)
                .map(|item| item.map(SplitId::Reassigned));
        }
        if !retired_member(&basis) {
            return Ok(None);
        }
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
                return Ok(None);
            }
            if row.partition.is_none() || !row.active_target {
                return Err(SqlError::row_shape(0).into());
            }
            if row.evidence.checked(self)?.is_some_and(|e| !e.retired) {
                successors.insert(row.effective);
            }
        }
        Ok(retired(successors))
    }

    /// 多 ID 读取共用一次已验签重放，保留这些入口原有的查询结果。
    pub(crate) fn reassigned_ids<'id, S: Borrow<ClientIdentity>>(
        &self,
        ids: impl IntoIterator<Item = &'id str>,
        project: &str,
        signer: impl FnOnce() -> ReadResult<S>,
    ) -> ReadResult<Vec<ReassignedId>> {
        let mut ids = ids.into_iter().peekable();
        if ids.peek().is_none() || !has_splits(self.view)? {
            return Ok(Vec::new());
        }
        let replay =
            load_replay(self.view, project, signer()?.borrow(), &[]).map_err(read_error)?;
        let mut seen = BTreeSet::new();
        let mut result = Vec::new();
        for id in ids {
            if let Some(basis) = store::lookup(self.view, id)?
                && basis.canonical_id == basis.member.id
                && seen.insert(basis.member.id.clone())
                && let Some(item) = read_reassigned(self.view, &replay, &basis)?
            {
                result.push(item);
            }
        }
        Ok(result)
    }
}

fn read_reassigned(
    view: &Query<'_>,
    replay: &Replay,
    basis: &Basis,
) -> ReadResult<Option<ReassignedId>> {
    reassigned(view, replay, &basis.member.id).map_err(|error| match error {
        Error::Conflict => ReadError::StaleCursor,
        other => read_error(other),
    })
}
