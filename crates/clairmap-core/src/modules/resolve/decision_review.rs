//! 换规则前先比一遍：以前没算数、换规则后会自己生效的旧决定，列出来等用户点。
//! 只在内存里算，输入是已验签的决定和资料在不在，不读投影，也不写库。
//!
//! 已知限制：同一条决定既引用了还没到的资料、又牵到已注销的资料时，会不会弄断后来的决定，
//! 要等那份资料到了才算得准，现在不会提前列出。只搬一处证据的旧拆分也在此列：资料一到它就生效。
//! 没有同步时，资料不会“还没到”；做同步时，收到资料以后要再比一次名单。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::common::Hlc;
use clairmap_contracts::entity::{
    DecisionAliasBasis, DecisionEnvelope, DecisionEvidenceRef, DecisionIdentity, DecisionPayload,
    DecisionSupportRole, DecisionTarget,
};
use clairmap_contracts::ontology::Status;

use super::decision::VerifiedDecision;
use super::frozen_replay;
use super::replay::{
    self, Outcome, Replay, ReplayError, ReplayInput, SupportSlot, automatic, birth, identity_refs,
    order,
};

type Result<T> = std::result::Result<T, ReplayError>;

/// 资料在不在。表里没有的一律算还没到。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Presence {
    Present,
    Deregistered,
}

/// 一条证据最初的位置，含已注销的。
#[derive(Clone)]
pub(super) struct Placement {
    pub(super) slot: SupportSlot,
    pub(super) document: String,
    pub(super) created: Hlc,
}

#[derive(Clone, Copy)]
pub(super) struct Input<'a> {
    pub(super) identities: &'a [DecisionIdentity],
    pub(super) placements: &'a [Placement],
    pub(super) documents: &'a BTreeMap<String, Presence>,
    pub(super) decisions: &'a [VerifiedDecision],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Reason {
    /// 以前没算数。
    Dormant,
    /// 原来在生效，换规则后会多藏别人的风险。
    ChangedPerson,
    /// 原来在生效，换规则后它看过的证据哪一处都不算它的。
    Scattered,
    /// 重新生效会弄断后来的、一直在生效的决定。
    BreaksLater,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Merge,
    Reject,
    Split,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Item {
    pub(super) kind: Kind,
    pub(super) reason: Reason,
    /// 牵到的已注销资料。
    pub(super) documents: BTreeSet<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Change {
    pub(super) slot: SupportSlot,
    pub(super) before: (String, Status),
    pub(super) after: (String, Status),
}

#[derive(Default, PartialEq, Eq)]
pub(super) struct Review {
    pub(super) items: BTreeMap<String, Item>,
    /// 写在没生效的编号名下的旧确认：没算数，也不会生效，只告诉用户。
    pub(super) idle_confirms: BTreeSet<String>,
    /// 重新生效的旧确认，写进回执。
    pub(super) revived_confirms: BTreeSet<String>,
    /// 名单之外，编号、状态或同组的证据变了的。
    pub(super) changes: Vec<Change>,
    pub(super) rounds: usize,
}

impl Review {
    pub(super) fn held(&self) -> BTreeSet<String> {
        self.items.keys().cloned().collect()
    }

    /// 按失效的资料归组。一条只进一组：牵到几份的，归到牵涉最多条的那一份。
    pub(super) fn groups(&self) -> BTreeMap<Option<&str>, BTreeSet<&str>> {
        let mut sizes = BTreeMap::<&str, usize>::new();
        for document in self.items.values().flat_map(|item| &item.documents) {
            *sizes.entry(document).or_default() += 1;
        }
        let mut groups = BTreeMap::<Option<&str>, BTreeSet<&str>>::new();
        for (id, item) in &self.items {
            let document = item
                .documents
                .iter()
                .map(String::as_str)
                .max_by_key(|d| (sizes[d], std::cmp::Reverse(*d)));
            groups.entry(document).or_default().insert(id);
        }
        groups
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ReviewError {
    Replay(ReplayError),
    /// 比完仍有证据被新藏起来，或分着的被合到一起。什么都不能写。
    Unsettled,
}

impl From<ReplayError> for ReviewError {
    fn from(error: ReplayError) -> Self {
        Self::Replay(error)
    }
}

/// 一条决定引用的全部证据。
pub(super) fn references(payload: &DecisionPayload) -> Vec<&DecisionEvidenceRef> {
    let mut refs: Vec<_> = identity_refs(payload)
        .into_iter()
        .chain(birth(payload))
        .flat_map(|identity| &identity.supports)
        .map(|support| &support.evidence)
        .collect();
    match payload {
        DecisionPayload::Split { moves, .. } => refs.extend(moves.iter().map(|m| &m.evidence)),
        DecisionPayload::AliasAdd {
            basis: DecisionAliasBasis::Name { evidence, .. },
            ..
        }
        | DecisionPayload::AliasRemove {
            basis: DecisionAliasBasis::Name { evidence, .. },
            ..
        } => refs.push(evidence),
        DecisionPayload::SelectCandidate { interpretation, .. } => {
            refs.push(&interpretation.evidence);
        }
        _ => {}
    }
    refs
}

fn witnesses(
    input: Input<'_>,
    admit: impl Fn(Option<Presence>) -> bool,
) -> Vec<DecisionEvidenceRef> {
    let mut seen = BTreeSet::new();
    input
        .decisions
        .iter()
        .flat_map(|d| references(&d.envelope().payload))
        .filter(|e| admit(input.documents.get(&e.document_id).copied()))
        .filter(|e| {
            seen.insert((
                &e.mention_id,
                e.revision.hlc,
                &e.revision.client_id,
                e.generation,
            ))
        })
        .cloned()
        .collect()
}

/// 旧规则：只认在册的。
pub(super) fn replay_before(input: Input<'_>) -> Result<Replay> {
    frozen_replay::replay(
        ReplayInput {
            identities: input.identities,
            evidence: &witnesses(input, |p| p == Some(Presence::Present)),
            relations: &BTreeSet::new(),
        },
        input.decisions,
    )
}

/// 新规则：已注销的也认得，旧决定照样成立；没到的仍待定。
pub(super) fn replay_after(input: Input<'_>, held: &BTreeSet<String>) -> Result<Replay> {
    replay::replay_held(
        ReplayInput {
            identities: input.identities,
            evidence: &witnesses(input, |p| p.is_some()),
            relations: &BTreeSet::new(),
        },
        input.decisions,
        held,
    )
}

fn owner<'a>(replay: &'a Replay, slot: &'a SupportSlot) -> &'a str {
    replay
        .assignments
        .get(slot)
        .map_or(&slot.basis_entity_id, |a| &a.entity_id)
}

fn canonical<'a>(replay: &'a Replay, id: &'a str) -> &'a str {
    replay.canonical.get(id).map_or(id, String::as_str)
}

/// 这条证据现在显示在哪个编号下面。
pub(super) fn place<'a>(replay: &'a Replay, slot: &'a SupportSlot) -> &'a str {
    canonical(replay, owner(replay, slot))
}

pub(super) fn state(replay: &Replay, place: &str) -> Status {
    replay
        .entity_states
        .get(place)
        .copied()
        .unwrap_or(Status::Candidate)
}

fn slot_of(basis: &str, evidence: &DecisionEvidenceRef, role: &DecisionSupportRole) -> SupportSlot {
    SupportSlot::new(basis, evidence, role)
}

/// 决定的索引：按时刻排好，并能把写在拆出编号名下的证据还原到最初的编号。
struct Log<'a> {
    ordered: Vec<&'a DecisionEnvelope>,
    rank: BTreeMap<&'a str, usize>,
    births: BTreeMap<&'a str, usize>,
    origins: BTreeMap<(&'a str, SupportSlot), &'a str>,
}

impl<'a> Log<'a> {
    fn new(decisions: &'a [VerifiedDecision]) -> Self {
        let mut ordered: Vec<_> = decisions.iter().map(VerifiedDecision::envelope).collect();
        ordered.sort_unstable_by_key(|e| order(e));
        ordered.dedup_by_key(|e| &e.id);
        let mut log = Self {
            rank: BTreeMap::new(),
            births: BTreeMap::new(),
            origins: BTreeMap::new(),
            ordered,
        };
        for (rank, &e) in log.ordered.iter().enumerate() {
            log.rank.insert(&e.id, rank);
            if let Some(identity) = birth(&e.payload) {
                log.births.insert(&identity.id, rank);
            }
            if let DecisionPayload::Split {
                new_entity, moves, ..
            } = &e.payload
            {
                for m in moves {
                    log.origins.insert(
                        (&new_entity.id, slot_of("", &m.evidence, &m.role)),
                        &m.basis_entity_id,
                    );
                }
            }
        }
        log
    }

    /// 记录里写着的证据，按最初的编号认。
    fn slots<'b>(
        &'b self,
        identity: &'b DecisionIdentity,
    ) -> impl Iterator<Item = SupportSlot> + 'b {
        identity.supports.iter().map(move |s| {
            let basis = if automatic(identity) {
                identity.id.as_str()
            } else {
                self.origins
                    .get(&(identity.id.as_str(), slot_of("", &s.evidence, &s.role)))
                    .copied()
                    // 登记出来的编号就是它自己的最初编号。
                    .unwrap_or(&identity.id)
            };
            slot_of(basis, &s.evidence, &s.role)
        })
    }

    /// 每条证据在胜支上依次搬到过哪里。
    fn trails<'b>(&self, replay: &'b Replay) -> BTreeMap<&'b SupportSlot, Vec<(usize, &'b str)>> {
        let mut trails = BTreeMap::<&SupportSlot, Vec<(usize, &str)>>::new();
        for (id, slots) in &replay.partition_slots {
            if let Some(&rank) = self.births.get(id.as_str()) {
                for slot in slots {
                    trails.entry(slot).or_default().push((rank, id));
                }
            }
        }
        for trail in trails.values_mut() {
            trail.sort_unstable();
        }
        trails
    }

    /// 牵到的已注销资料，含它依赖的拆分、登记所引用的。
    fn causes(&self, id: &str, documents: &BTreeMap<String, Presence>) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut visited = BTreeSet::new();
        let mut pending: Vec<_> = self.rank.get(id).copied().into_iter().collect();
        while let Some(rank) = pending.pop() {
            if !visited.insert(rank) {
                continue;
            }
            let payload = &self.ordered[rank].payload;
            found.extend(
                references(payload)
                    .into_iter()
                    .filter(|e| documents.get(&e.document_id) == Some(&Presence::Deregistered))
                    .map(|e| e.document_id.clone()),
            );
            pending.extend(
                identity_refs(payload)
                    .into_iter()
                    .filter_map(|i| self.births.get(i.id.as_str()).copied()),
            );
            if let DecisionPayload::Split { moves, .. } = payload {
                pending.extend(
                    moves.iter().filter_map(|m| {
                        self.rank.get(m.previous_operation_id.as_deref()?).copied()
                    }),
                );
            }
        }
        found
    }

    /// 一处的“已驳回”是哪一条决定给的。
    fn rejected_by(&self, replay: &Replay) -> BTreeMap<String, usize> {
        let mut decided = BTreeSet::new();
        let mut rejected = BTreeMap::new();
        for (rank, e) in self.ordered.iter().enumerate().rev() {
            let (rejects, members) = match &e.payload {
                DecisionPayload::Confirm {
                    target: DecisionTarget::Entity { members },
                } => (false, members),
                DecisionPayload::Reject {
                    target: DecisionTarget::Entity { members },
                } => (true, members),
                _ => continue,
            };
            if !matches!(
                replay.outcomes.get(&e.id),
                Some(Outcome::Applied | Outcome::Superseded)
            ) {
                continue;
            }
            for i in members {
                let place = canonical(replay, &i.id);
                if decided.insert(place) && rejects {
                    rejected.insert(place.to_owned(), rank);
                }
            }
        }
        rejected
    }
}

fn kind(payload: &DecisionPayload) -> Option<Kind> {
    match payload {
        DecisionPayload::Merge { .. } => Some(Kind::Merge),
        DecisionPayload::Reject {
            target: DecisionTarget::Entity { .. },
        } => Some(Kind::Reject),
        DecisionPayload::Split { .. } => Some(Kind::Split),
        _ => None,
    }
}

/// 一次拆分把几处的证据搬到一起：最初的编号、拆分前所在、旧结果里显示在哪，有一样不止一处就算。
fn gathers(payload: &DecisionPayload, before: &Replay) -> bool {
    let DecisionPayload::Split { moves, .. } = payload else {
        return false;
    };
    let mut origins = BTreeSet::new();
    let mut sources = BTreeSet::new();
    let mut places = BTreeSet::new();
    for m in moves {
        origins.insert(&m.basis_entity_id);
        sources.insert(&m.from_entity_id);
        places.insert(place(before, &SupportSlot::moved(m)).to_owned());
    }
    origins.len() > 1 || sources.len() > 1 || places.len() > 1
}

/// 找出要先等用户点的旧决定，以及名单之外仍会变的每一处。
pub(super) fn review(input: Input<'_>) -> std::result::Result<Review, ReviewError> {
    let log = Log::new(input.decisions);
    let before = replay_before(input)?;
    // 没到的资料补来也救不活的，才是因为注销没算数。
    let missing = !witnesses(input, |p| p.is_none()).is_empty();
    let arrived = if missing {
        Some(frozen_replay::replay(
            ReplayInput {
                identities: input.identities,
                evidence: &witnesses(input, |p| p != Some(Presence::Deregistered)),
                relations: &BTreeSet::new(),
            },
            input.decisions,
        )?)
    } else {
        None
    };
    let dormant: BTreeSet<&str> = log
        .ordered
        .iter()
        .filter(|e| {
            arrived.as_ref().unwrap_or(&before).outcomes.get(&e.id) == Some(&Outcome::Pending)
        })
        .map(|e| e.id.as_str())
        .collect();
    let mut why = BTreeMap::<&str, (Kind, Reason)>::new();
    for e in &log.ordered {
        if !dormant.contains(e.id.as_str()) {
            continue;
        }
        match kind(&e.payload) {
            Some(Kind::Split) if !gathers(&e.payload, &before) => {}
            Some(kind) => {
                why.insert(&e.id, (kind, Reason::Dormant));
            }
            None => {}
        }
    }
    let rejected_before = log.rejected_by(&before);
    let mut rounds = 0;
    let (held, after) = loop {
        rounds += 1;
        let held: BTreeSet<String> = why.keys().map(|id| (*id).to_owned()).collect();
        let after = replay_after(input, &held)?;
        let rejected_after = log.rejected_by(&after);
        let mut found = BTreeMap::<&str, (Kind, Reason)>::new();
        for e in &log.ordered {
            // 旧规则下被拆开的约束挡住、现在能合上的，也是以前没算数。
            if matches!(e.payload, DecisionPayload::Merge { .. })
                && before.outcomes.get(&e.id) == Some(&Outcome::Blocked)
                && after.outcomes.get(&e.id) == Some(&Outcome::Applied)
            {
                found.insert(&e.id, (Kind::Merge, Reason::Dormant));
            }
        }
        for p in input.placements {
            let now = place(&after, &p.slot);
            if state(&after, now) == Status::Rejected
                && state(&before, place(&before, &p.slot)) != Status::Rejected
            {
                let rank = *rejected_after.get(now).ok_or(ReplayError::Integrity)?;
                found.insert(&log.ordered[rank].id, (Kind::Reject, Reason::ChangedPerson));
            }
        }
        if found.is_empty() {
            for id in breaking_splits(&log, &dormant, &before, &after) {
                found.insert(id, (Kind::Split, Reason::BreaksLater));
            }
        }
        if found.is_empty() {
            let mut lost = BTreeMap::<usize, bool>::new();
            for p in input.placements {
                if let Some(&rank) = rejected_before.get(place(&before, &p.slot)) {
                    let now = state(&after, place(&after, &p.slot)) == Status::Candidate;
                    *lost.entry(rank).or_insert(true) &= now;
                }
            }
            for (rank, _) in lost.into_iter().filter(|(_, lost)| *lost) {
                let id = log.ordered[rank].id.as_str();
                if !why.contains_key(id) {
                    found.insert(id, (Kind::Reject, Reason::Scattered));
                }
            }
        }
        if found.is_empty() {
            break (held, after);
        }
        let known = why.len();
        why.extend(found);
        if why.len() == known {
            return Err(ReviewError::Unsettled);
        }
    };
    let changes = changes(input.placements, &before, &after)?;
    let mut result = Review {
        rounds,
        changes,
        ..Review::default()
    };
    for (id, (kind, reason)) in why {
        result.items.insert(
            id.to_owned(),
            Item {
                kind,
                reason,
                documents: log.causes(id, input.documents),
            },
        );
    }
    for e in &log.ordered {
        let DecisionPayload::Confirm {
            target: DecisionTarget::Entity { members },
        } = &e.payload
        else {
            continue;
        };
        if !dormant.contains(e.id.as_str()) {
            continue;
        }
        if members.iter().any(|i| {
            log.births
                .get(i.id.as_str())
                .is_some_and(|&rank| held.contains(&log.ordered[rank].id))
        }) {
            result.idle_confirms.insert(e.id.clone());
        } else if after.outcomes.get(&e.id) == Some(&Outcome::Applied) {
            result.revived_confirms.insert(e.id.clone());
        }
    }
    Ok(result)
}

/// 重新生效以后，会把后来一直在生效的决定看过的证据搬走的拆分。
fn breaking_splits<'a>(
    log: &Log<'a>,
    dormant: &BTreeSet<&str>,
    before: &Replay,
    after: &Replay,
) -> BTreeSet<&'a str> {
    let trails = log.trails(after);
    let mut found = BTreeSet::new();
    for (rank, e) in log.ordered.iter().enumerate() {
        if !matches!(
            e.payload,
            DecisionPayload::Merge { .. }
                | DecisionPayload::Confirm {
                    target: DecisionTarget::Entity { .. }
                }
                | DecisionPayload::Reject {
                    target: DecisionTarget::Entity { .. }
                }
        ) || before.outcomes.get(&e.id) != Some(&Outcome::Applied)
            || after.outcomes.get(&e.id) == Some(&Outcome::Held)
        {
            continue;
        }
        let refs = identity_refs(&e.payload);
        let members: BTreeSet<_> = refs.iter().map(|i| i.id.as_str()).collect();
        for i in &refs {
            for slot in log.slots(i) {
                if owner(before, &slot) != i.id || members.contains(owner(after, &slot)) {
                    continue;
                }
                // 只怪点这条决定之前的拆分；之后的拆分本来就该把它分开。
                found.extend(
                    trails
                        .get(&slot)
                        .into_iter()
                        .flatten()
                        .filter(|(split, _)| *split < rank)
                        .map(|(split, _)| log.ordered[*split].id.as_str())
                        .filter(|id| dormant.contains(id)),
                );
            }
        }
    }
    found
}

fn changes(
    placements: &[Placement],
    before: &Replay,
    after: &Replay,
) -> std::result::Result<Vec<Change>, ReviewError> {
    let mut old = BTreeMap::<&str, BTreeSet<&SupportSlot>>::new();
    let mut new = BTreeMap::<&str, BTreeSet<&SupportSlot>>::new();
    for p in placements {
        old.entry(place(before, &p.slot))
            .or_default()
            .insert(&p.slot);
        new.entry(place(after, &p.slot))
            .or_default()
            .insert(&p.slot);
    }
    for group in new.values() {
        let mut places = group.iter().map(|slot| place(before, slot));
        let first = places.next();
        if places.any(|p| Some(p) != first) {
            return Err(ReviewError::Unsettled);
        }
    }
    Ok(placements
        .iter()
        .filter_map(|p| {
            let (from, to) = (place(before, &p.slot), place(after, &p.slot));
            let change = Change {
                slot: p.slot.clone(),
                before: (from.to_owned(), state(before, from)),
                after: (to.to_owned(), state(after, to)),
            };
            (change.before != change.after || old[from] != new[to]).then_some(change)
        })
        .collect())
}

/// 自己人散在几处时，已驳回的那一处要不要让用户再看一次。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Spread {
    /// 散开了就再看一次。
    Any,
    /// 有一处不是已驳回，才再看一次。
    Mixed,
}

/// 已驳回、但里面有点驳回时没见过的资料的那几处，连同是哪几条。这几处显示成未确认。
pub(super) fn unseen(
    input: Input<'_>,
    replay: &Replay,
    spread: Spread,
) -> BTreeMap<String, BTreeSet<SupportSlot>> {
    let log = Log::new(input.decisions);
    let trails = log.trails(replay);
    let at = |slot: &SupportSlot, rank: usize| {
        trails
            .get(slot)
            .and_then(|trail| trail.iter().rev().find(|(moved, _)| *moved < rank))
            .map_or_else(|| slot.basis_entity_id.clone(), |(_, id)| (*id).to_owned())
    };
    let document: BTreeMap<_, _> = input
        .decisions
        .iter()
        .flat_map(|d| references(&d.envelope().payload))
        .map(|e| (e.mention_id.as_str(), e.document_id.as_str()))
        .collect();
    let mut groups = BTreeMap::<&str, Vec<&Placement>>::new();
    let mut spots = BTreeMap::<&str, BTreeSet<&str>>::new();
    for p in input.placements {
        let now = place(replay, &p.slot);
        groups.entry(now).or_default().push(p);
        spots
            .entry(&p.slot.basis_entity_id)
            .or_default()
            .insert(now);
    }
    let mut result = BTreeMap::<String, BTreeSet<SupportSlot>>::new();
    let mut waiting = Vec::new();
    for (now, rank) in log.rejected_by(replay) {
        // 见过的：驳回时写着、当时还在那里的；之后又由用户合进来的。
        let mut ids = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for (rank, e) in log.ordered.iter().enumerate().skip(rank) {
            let refs = identity_refs(&e.payload);
            let joins = matches!(e.payload, DecisionPayload::Merge { .. })
                && replay.outcomes.get(&e.id) == Some(&Outcome::Applied)
                && refs.iter().any(|i| ids.contains(i.id.as_str()));
            if !ids.is_empty() && !joins {
                continue;
            }
            for i in refs {
                ids.insert(i.id.as_str());
                for slot in log.slots(i) {
                    if at(&slot, rank) == i.id
                        && let Some(document) = document.get(slot.mention_id.as_str())
                    {
                        seen.insert((slot.basis_entity_id, *document));
                    }
                }
            }
        }
        let decided = log.ordered[rank].hlc;
        for p in groups.get(now.as_str()).into_iter().flatten() {
            let basis = &p.slot.basis_entity_id;
            let here = input.documents.get(&p.document);
            // 点驳回时已经不在的，回来以前不算来了新资料。
            if seen.contains(&(basis.clone(), p.document.as_str()))
                || here.is_none()
                || (here == Some(&Presence::Deregistered) && p.created < decided)
            {
                continue;
            }
            if seen.iter().any(|(own, _)| own == basis) {
                if spots[basis.as_str()].len() > 1 {
                    waiting.push((now.clone(), p));
                }
            } else {
                result
                    .entry(now.clone())
                    .or_default()
                    .insert(p.slot.clone());
            }
        }
    }
    // 一处改成未确认，散在别处的自己人也就不再是“每处都驳回过”。
    loop {
        let known = result.len();
        for (now, p) in &waiting {
            let mixed = spots[p.slot.basis_entity_id.as_str()]
                .iter()
                .any(|spot| result.contains_key(*spot) || state(replay, spot) != Status::Rejected);
            if spread == Spread::Any || mixed {
                result
                    .entry(now.clone())
                    .or_default()
                    .insert(p.slot.clone());
            }
        }
        if result.len() == known {
            return result;
        }
    }
}

#[cfg(test)]
#[path = "decision_review_tests.rs"]
mod tests;
