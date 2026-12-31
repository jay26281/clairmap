//! 已验签的拆分记录决定哪些编号需要复核，当前支持决定能否按该编号写入。

use std::{borrow::Borrow, collections::BTreeSet};

use clairmap_contracts::{entity::EntityIdentityKind, ontology::IdScheme};

use super::intent::EntityDecisionError as Error;
use super::manual::load_replay;
use super::read::{ReadError, ReadResult, Snapshot, full_id};
use super::replay::{Replay, SupportSlot};
use super::store::{
    self, Basis,
    split_successor::{
        SplitSupport, has_splits, supports, supports_for_effective, supports_for_slots,
    },
};
use crate::infra::{
    crypto::keystore::ClientIdentity,
    db::{Query, SqlError},
    ids::HmacIds,
};
use crate::modules::{extract, ingest, parse};

pub(crate) const REASSIGNED_ID_ADVICE: &str = "entity.split_reassigned_id";

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Withdrawn {
    /// 注销的是划入的资料，不是拆分时引用的其他资料。
    pub received: bool,
    /// 划入的支持里仍有效的，现在归哪些编号。
    pub remaining: BTreeSet<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SplitId {
    pub requested: String,
    pub current: Option<String>,
    pub former: BTreeSet<String>,
    pub moved_count: usize,
    pub retained: bool,
    pub redirected: bool,
    /// 拆分因资料注销而不再生效。
    pub withdrawn: Option<Withdrawn>,
    /// 已发布的支持里一条都查不到。查到了但暂时核不实的不算。只用来选提示。
    pub no_support: bool,
    /// 没有支持，但当时的提及只是退役、资料没换过解析结果，`entity show` 会列出找回的办法。只用来选提示。
    pub restorable: bool,
    retains_number: bool,
}

impl SplitId {
    /// 已核实原指向的编号应改用后继。没有活跃当前方时也不能确认写入。
    pub(crate) fn can_confirm_current(&self) -> bool {
        !self.retained && !self.redirected && self.current.is_some()
    }

    pub(crate) fn read_redirect(&self) -> bool {
        self.redirected && !self.retains_number
    }

    pub(crate) fn permits(&self, current: bool) -> bool {
        self.retained || (current && self.can_confirm_current())
    }

    pub(crate) fn admit(self, current: bool) -> Result<Self, Error> {
        if self.permits(current) {
            Ok(self)
        } else {
            Err(Error::SplitId(self))
        }
    }
}

fn agrees_with_replay(replay: &Replay, row: &SplitSupport) -> bool {
    let partition = row.partition.as_deref();
    let owner = partition.unwrap_or(&row.slot.basis_entity_id);
    // 有签名分配的槽必须匹配胜支。发布时核实的同槽副证也可继承该分区。
    replay
        .assignments
        .get(&row.slot)
        .is_none_or(|winner| Some(winner.entity_id.as_str()) == partition)
        && replay.canonical.get(owner) == Some(&row.effective)
}

fn active_support(view: &Query<'_>, replay: &Replay, row: &SplitSupport) -> Result<bool, Error> {
    if !row.active_target || !agrees_with_replay(replay, row) {
        return Ok(false);
    }
    let evidence = &row.evidence;
    if !matches!(
        ingest::document_visibility(view, &evidence.document)?,
        Some(ingest::DocumentVisibility::Current)
    ) || parse::extraction_ir(view, &evidence.document)?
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

fn same_value(
    view: &Query<'_>,
    ids: &HmacIds,
    row: &SplitSupport,
    requested: &str,
) -> Result<bool, Error> {
    let Some(fact) = extract::graph_mention(view, &row.evidence.mention)? else {
        return Ok(false);
    };
    let Some((version, normalized)) = fact
        .canon_v
        .zip(fact.normalized.as_deref())
        .filter(|(v, n)| *v > 0 && !n.is_empty() && !n.contains('\0'))
    else {
        return Ok(false);
    };
    Ok(fact.entity_type.id_scheme() == IdScheme::Deterministic
        && ids
            .entity_id(fact.entity_type, version, normalized)
            .is_ok_and(|id| id == requested))
}

/// 拆分新生成的编号当时划入的全部槽。并发拆分中落败的槽不在分区名单里，须按签名决定补回。
fn received_slots(replay: &Replay, id: &str) -> Option<Vec<SupportSlot>> {
    let mut slots: BTreeSet<_> = replay.partition_slots.get(id)?.iter().cloned().collect();
    let signed: BTreeSet<_> = replay
        .identities
        .get(id)?
        .supports
        .iter()
        .map(|support| SupportSlot::new("", &support.evidence, &support.role))
        .map(|slot| (slot.mention_id, slot.role))
        .collect();
    // 身份见证不含基础身份，按提及和角色找回每个有签名分配的槽。
    slots.extend(
        replay
            .assignments
            .keys()
            .filter(|slot| signed.contains(&(slot.mention_id.clone(), slot.role.clone())))
            .cloned(),
    );
    Some(slots.into_iter().collect())
}

/// 与 `entity show` 列出找回办法的条件一致：人工身份，提及退役了，资料仍是当时的解析结果。
fn restorable(view: &Query<'_>, replay: &Replay, id: &str) -> Result<bool, Error> {
    let Some(identity) = replay.identities.get(id).filter(|identity| {
        matches!(
            identity.identity_kind,
            EntityIdentityKind::ManualSoft | EntityIdentityKind::ManualPartition
        )
    }) else {
        return Ok(false);
    };
    for support in &identity.supports {
        let evidence = &support.evidence;
        if extract::evidence_location(view, &evidence.mention_id)?
            .is_some_and(|loc| loc.retired && loc.document_id == evidence.document_id)
            && matches!(
                ingest::document_visibility(view, &evidence.document_id)?,
                Some(ingest::DocumentVisibility::Current)
            )
            && parse::extraction_ir(view, &evidence.document_id)?
                .is_some_and(|ir| ir.generation == evidence.generation)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 拆分决定待定时，只有查实引用的资料已注销才说明原因。
fn withdrawn(view: &Query<'_>, replay: &Replay, id: &str) -> Result<Option<Withdrawn>, Error> {
    let Some(pending) = replay.pending_splits.get(id) else {
        return Ok(None);
    };
    let any_deleted = |documents: &BTreeSet<String>| -> Result<bool, Error> {
        for document in documents {
            if ingest::document_visibility(view, document)?
                == Some(ingest::DocumentVisibility::Deleted)
            {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let received = any_deleted(&pending.received)?;
    if !received && !any_deleted(&pending.others)? {
        return Ok(None);
    }
    let mut remaining = BTreeSet::new();
    for row in supports_for_slots(view, &pending.slots)?.unwrap_or_default() {
        if active_support(view, replay, &row)? {
            remaining.insert(row.effective);
        }
    }
    Ok(Some(Withdrawn {
        received,
        remaining,
    }))
}

pub(super) fn classify(
    view: &Query<'_>,
    ids: &HmacIds,
    replay: &Replay,
    requested: &str,
    basis: Option<&Basis>,
) -> Result<Option<SplitId>, Error> {
    let id = if replay.split_history.contains_key(requested) {
        requested
    } else {
        basis.map_or(requested, |row| row.member.id.as_str())
    };
    let Some(&moved_count) = replay.split_history.get(id) else {
        return Ok(None);
    };
    let root = basis
        .filter(|row| replay.canonical.get(id) == Some(&row.canonical_id))
        .map(|row| row.canonical_id.as_str());
    let deterministic = replay
        .identities
        .get(id)
        .is_some_and(|identity| identity.identity_kind == EntityIdentityKind::Deterministic);
    let mut state = SplitId {
        requested: requested.to_owned(),
        current: None,
        former: BTreeSet::new(),
        moved_count,
        retained: false,
        redirected: false,
        withdrawn: withdrawn(view, replay, id)?,
        no_support: false,
        restorable: false,
        retains_number: root == Some(id),
    };

    let mut current_empty = root.is_none();
    if let Some(root) = root
        && let Some(rows) = supports_for_effective(view, root)?
    {
        current_empty = rows.is_empty();
        for row in rows {
            if active_support(view, replay, &row)? {
                state.current = Some(root.to_owned());
                if deterministic && same_value(view, ids, &row, id)? {
                    state.retained = true;
                    return Ok(Some(state));
                }
                if !deterministic {
                    break;
                }
            }
        }
    }

    let birth = replay.manual_birth_slots.get(id);
    let received = received_slots(replay, id);
    let required = birth.or(received.as_ref());
    let rows = match required {
        Some(slots) => supports_for_slots(view, slots)?,
        None => supports(view, id)?,
    };
    let Some(rows) = rows else {
        return Ok(Some(state));
    };
    state.no_support = current_empty && rows.is_empty();
    state.restorable = state.no_support && restorable(view, replay, id)?;
    let mut present = BTreeSet::new();
    let mut stayed = false;
    for row in rows {
        if !active_support(view, replay, &row)?
            || (deterministic && !same_value(view, ids, &row, id)?)
        {
            continue;
        }
        if birth.is_some()
            && !replay
                .registrations
                .get(&(row.slot.mention_id.clone(), row.slot.role.clone()))
                .is_some_and(|registration| registration.entity_id == id)
        {
            continue;
        }
        present.insert(row.slot);
        if Some(row.effective.as_str()) == root {
            stayed = true;
        } else {
            state.former.insert(row.effective);
        }
    }
    let complete = !present.is_empty()
        && required.is_none_or(|slots| slots.iter().all(|slot| present.contains(slot)));
    // 没有登记或划入过支持的编号，不能凭现有支持认定没换指向。
    // `complete` 保证至少有一条有效支持，`former` 为空时它们就都在当前一方。
    // 一类支持超过 MAX_SUPPORTS（4096）条时查不出当前一方，只有这时 `current` 单独起作用。
    state.retained =
        required.is_some() && state.current.is_some() && complete && state.former.is_empty();
    let start = SupportSlot {
        basis_entity_id: id.to_owned(),
        mention_id: String::new(),
        role: String::new(),
    };
    let known_assignment = required.is_some()
        || replay
            .assignments
            .range(start..)
            .take_while(|(slot, _)| slot.basis_entity_id == id)
            .all(|(slot, _)| present.contains(slot));
    state.redirected =
        root.is_some() && complete && known_assignment && !stayed && !state.former.is_empty();
    Ok(Some(state))
}

/// 对不冻结实体决定、但会写入或外送资料的入口，在调用方的当前事务内复核。
pub(crate) fn check_split_id(
    view: &Query<'_>,
    ids: &HmacIds,
    project: &str,
    signer: &ClientIdentity,
    id: &str,
    current: bool,
) -> Result<Option<SplitId>, Error> {
    if !full_id(id, "ent_") {
        return Err(Error::Usage);
    }
    if !has_splits(view)? {
        return Ok(None);
    }
    let replay = load_replay(view, project, signer, &[])?;
    classify(view, ids, &replay, id, store::lookup(view, id)?.as_ref())?
        .map(|split| split.admit(current))
        .transpose()
}

fn read_error(error: Error) -> ReadError {
    match error {
        Error::Budget => ReadError::Budget,
        Error::Sql(error) => ReadError::Sql(error),
        Error::Conflict => ReadError::StaleCursor,
        _ => SqlError::row_shape(0).into(),
    }
}

impl Snapshot<'_, '_> {
    pub(crate) fn split_id<S: Borrow<ClientIdentity>>(
        &self,
        id: &str,
        ids: &HmacIds,
        project: &str,
        signer: impl FnOnce() -> ReadResult<S>,
    ) -> ReadResult<Option<SplitId>> {
        Ok(self.split_ids([id], ids, project, signer)?.pop())
    }

    /// 多编号共用一次验签重放，保留每个选择器各自的提示。
    pub(crate) fn split_ids<'id, S: Borrow<ClientIdentity>>(
        &self,
        requested: impl IntoIterator<Item = &'id str>,
        ids: &HmacIds,
        project: &str,
        signer: impl FnOnce() -> ReadResult<S>,
    ) -> ReadResult<Vec<SplitId>> {
        let mut requested = requested.into_iter().peekable();
        if requested.peek().is_none() || !has_splits(self.view)? {
            return Ok(Vec::new());
        }
        let replay =
            load_replay(self.view, project, signer()?.borrow(), &[]).map_err(read_error)?;
        let mut seen = BTreeSet::new();
        let mut result = Vec::new();
        for id in requested {
            if seen.insert(id)
                && let Some(item) = classify(
                    self.view,
                    ids,
                    &replay,
                    id,
                    store::lookup(self.view, id)?.as_ref(),
                )
                .map_err(read_error)?
            {
                result.push(item);
            }
        }
        Ok(result)
    }
}
