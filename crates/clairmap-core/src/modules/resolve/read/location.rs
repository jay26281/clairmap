//! 同一读快照内复用定位用的原文块和已核对的支持组。

use std::collections::HashMap;
use std::rc::Rc;

use clairmap_contracts::location::{LocatedGraphItem, LocatedSupport};
use clairmap_contracts::ontology::{OntologyPhase, Status};

use super::{
    EvidenceFilter, ReadError, ReadResult, Snapshot, Support, charged_supports, check_entity,
    inspect_supports_with, registered_supports, store,
};
use crate::infra::db::SqlError;
use crate::modules::parse;

#[derive(Default)]
pub(super) struct LocationBlocks {
    blocks: HashMap<(String, u32, String), Rc<parse::IrBlock>>,
    bytes: usize,
}

#[derive(Clone, Copy)]
pub(in crate::modules) enum LocationGroupKind {
    Entity,
    Relation,
}

#[derive(Default)]
pub(super) struct LocationGroups {
    entities: HashMap<String, Rc<LocationGroup>>,
    relations: HashMap<String, Rc<LocationGroup>>,
    support_rows: usize,
}

#[derive(Default)]
struct MentionSupports {
    rows: usize,
    live: bool,
    located: Vec<LocatedSupport>,
}

#[derive(Default)]
pub(in crate::modules) struct LocationGroup {
    supports: HashMap<String, MentionSupports>,
    pub(in crate::modules) state: Option<Status>,
    charge: usize,
    rows: usize,
}

impl Snapshot<'_, '_> {
    pub(in crate::modules) fn location_block(
        &self,
        document: &str,
        generation: u32,
        block: &str,
    ) -> Result<Option<Rc<parse::IrBlock>>, SqlError> {
        let key = (document.to_owned(), generation, block.to_owned());
        if let Some(hit) = self.location_blocks.borrow().blocks.get(&key) {
            return Ok(Some(Rc::clone(hit)));
        }
        let Some(value) = parse::location_block(self.view, document, generation, block)? else {
            return Ok(None);
        };
        let value = Rc::new(value);
        let mut cache = self.location_blocks.borrow_mut();
        let bytes = cache.bytes.saturating_add(value.text.len());
        if cache.blocks.len() < 128 && bytes <= 8 * 1024 * 1024 {
            cache.bytes = bytes;
            cache.blocks.insert(key, Rc::clone(&value));
        }
        Ok(Some(value))
    }

    pub(in crate::modules) fn location_group(
        &self,
        kind: LocationGroupKind,
        id: &str,
        charge: &mut dyn FnMut(usize) -> ReadResult<()>,
        load: impl FnOnce(&mut dyn FnMut(usize) -> ReadResult<()>) -> ReadResult<LocationGroup>,
    ) -> ReadResult<Rc<LocationGroup>> {
        let cached = self.location_groups.borrow();
        let hit = match kind {
            LocationGroupKind::Entity => cached.entities.get(id),
            LocationGroupKind::Relation => cached.relations.get(id),
        };
        if let Some(group) = hit {
            // 缓存消除重读，每条提及仍按同一支持组的原始成本扣费。
            charge(group.charge)?;
            return Ok(Rc::clone(group));
        }
        drop(cached);
        let mut total = 0;
        let mut group = load(&mut |bytes| {
            charge(bytes)?;
            total += bytes;
            Ok(())
        })?;
        group.charge = total;
        let mut cached = self.location_groups.borrow_mut();
        let rows = cached.support_rows + group.rows;
        let group = Rc::new(group);
        // 按加入前的行数判断：出处很多的那一个正是最不该逐条提及重读的。
        if cached.entities.len() + cached.relations.len() < 512 && cached.support_rows <= 16_384 {
            cached.support_rows = rows;
            let groups = match kind {
                LocationGroupKind::Entity => &mut cached.entities,
                LocationGroupKind::Relation => &mut cached.relations,
            };
            groups.insert(id.to_owned(), Rc::clone(&group));
        }
        Ok(group)
    }
}

impl LocationGroup {
    pub(in crate::modules) fn inspect(
        snap: &Snapshot<'_, '_>,
        supports: &[Support],
        mut charge_parts: impl FnMut(usize) -> ReadResult<()>,
    ) -> ReadResult<(Self, (bool, bool, u64))> {
        let mut group = Self {
            rows: supports.len(),
            ..Default::default()
        };
        for support in supports {
            group
                .supports
                .entry(support.mention.clone())
                .or_default()
                .rows += 1;
        }
        let result = inspect_supports_with(snap, supports, false, |e, live| {
            charge_parts(e.parts.len())?;
            if live {
                let slot = group
                    .supports
                    .get_mut(&e.mention_id)
                    .ok_or_else(|| SqlError::row_shape(0))?;
                slot.live = true;
                if !e.unavailable && e.payload_revision_by.is_some() {
                    slot.located.push(LocatedSupport {
                        mention_id: e.mention_id.clone(),
                        source: e.source,
                        role: e.role.clone(),
                    });
                }
            }
            Ok(live)
        })?;
        Ok((group, result))
    }

    pub(in crate::modules) fn item(
        &self,
        id: String,
        mention: &str,
        kind: LocationGroupKind,
        charge: &mut dyn FnMut(usize) -> ReadResult<()>,
    ) -> ReadResult<Option<LocatedGraphItem>> {
        let Some(state) = self.state else {
            return Ok(None);
        };
        let Some(supports) = self.supports.get(mention) else {
            return Ok(None);
        };
        if matches!(kind, LocationGroupKind::Entity) && !supports.live {
            return Ok(None);
        }
        charge(512 * supports.rows)?;
        if supports.located.len() > 64 {
            return Err(ReadError::Budget);
        }
        Ok((!supports.located.is_empty()).then(|| LocatedGraphItem {
            id,
            state,
            supports: supports.located.clone(),
        }))
    }
}

/// 只返回指定提及直接支撑的活规范实体。
pub(in crate::modules) fn entities_at_mention(
    snap: &Snapshot<'_, '_>,
    document: &str,
    generation: u32,
    mention: &str,
    charge: &mut impl FnMut(usize) -> ReadResult<()>,
) -> ReadResult<Vec<LocatedGraphItem>> {
    if snap
        .document(document)?
        .published
        .is_none_or(|proof| proof.old_rules || proof.generation != generation)
    {
        snap.stale.set(true);
        return Ok(Vec::new());
    }
    let ids = store::entities_at_mention(snap.view, mention)?;
    if ids.len() > 16 {
        return Err(ReadError::Budget);
    }
    let mut items = Vec::new();
    let kind = LocationGroupKind::Entity;
    let basis_of = |id: &str| -> ReadResult<store::Basis> {
        let basis = store::basis(snap.view, id)?.ok_or_else(|| SqlError::row_shape(0))?;
        if basis.canonical_id != id {
            return Err(SqlError::row_shape(0).into());
        }
        Ok(basis)
    };
    for id in ids {
        if registered_supports(snap, &id)?
            .is_some_and(|count| count > u64::from(snap.plain_edges()))
        {
            // 处数极多的不把整组读成定位：实体是否仍有效成批核，定位只取这条提及自己的。
            let basis = basis_of(&id)?;
            if basis.member.retired || basis.member.entity_type.phase() != OntologyPhase::M1 {
                continue;
            }
            let filter = EvidenceFilter::default();
            let live = check_entity(
                snap,
                &id,
                &filter,
                false,
                true,
                &mut |supports| charge(charged_supports(supports) * 512),
                |_, _, eligible| Ok(eligible),
            )?;
            if live.is_none() {
                snap.skip_entity(&id);
            }
            if live.is_some_and(|found| found.matched && !found.retired && found.count != 0) {
                let supports = store::live_supports_at(snap.view, &id, mention)?;
                let (mut group, _) =
                    LocationGroup::inspect(snap, &supports, |parts| charge(128 * parts))?;
                group.state = Some(basis.state);
                items.extend(group.item(id, mention, kind, charge)?);
            }
            continue;
        }
        let group = snap.location_group(kind, &id, charge, |charge| {
            let basis = basis_of(&id)?;
            if basis.member.retired || basis.member.entity_type.phase() != OntologyPhase::M1 {
                return Ok(LocationGroup::default());
            }
            let supports = store::supports(snap.view, &id)?;
            charge(charged_supports(supports.len()) * 512)?;
            let (mut group, (matched, retired, count)) =
                LocationGroup::inspect(snap, &supports, |parts| charge(128 * parts))?;
            group.state = (matched && !retired && count != 0).then_some(basis.state);
            Ok(group)
        })?;
        if let Some(item) = group.item(id, mention, kind, charge)? {
            items.push(item);
        }
    }
    Ok(items)
}

#[cfg(test)]
mod tests;
