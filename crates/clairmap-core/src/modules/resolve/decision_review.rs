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

/// 资料在不在。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Presence {
    Present,
    Deregistered,
}

/// 一份资料在库里的一段时间，早的在前。取自出处行：每次导入各留一行，注销只打墓碑，来去的时刻都在。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stay {
    /// 第一次读出证据的时刻；重新导入的是导入的时刻。重抽、重新解析、换规则版本、重建图谱都不另起一段。
    pub(super) from: Hlc,
    pub(super) until: Option<Hlc>,
    /// 同一批一起来的，先后不算。
    pub(super) batch: String,
    /// 压缩包成员重新展开会改写原来那一行，中间来去的时刻丢了。
    pub(super) lost: bool,
}

/// 一条证据最初的位置，含已注销的、重新解析后退役的。
#[derive(Clone)]
pub(super) struct Placement {
    pub(super) slot: SupportSlot,
    pub(super) document: String,
    /// 第一次读出它的时刻。
    pub(super) created: Hlc,
    /// 重新解析后退役的时刻；资料注销不算。
    pub(super) retired: Option<Hlc>,
}

#[derive(Clone, Copy)]
pub(super) struct Input<'a> {
    pub(super) identities: &'a [DecisionIdentity],
    pub(super) placements: &'a [Placement],
    /// 没有的一律算还没到。
    pub(super) documents: &'a BTreeMap<String, Vec<Stay>>,
    pub(super) decisions: &'a [VerifiedDecision],
}

impl Input<'_> {
    fn presence(&self, document: &str) -> Option<Presence> {
        let last = self.documents.get(document)?.last()?;
        Some(if last.until.is_none() {
            Presence::Present
        } else {
            Presence::Deregistered
        })
    }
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
        .filter(|e| admit(input.presence(&e.document_id)))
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
    fn causes(&self, id: &str, input: Input<'_>) -> BTreeSet<String> {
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
                    .filter(|e| input.presence(&e.document_id) == Some(Presence::Deregistered))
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

    /// 每一处的状态，和给出它的那一条决定。作废以前的决定管不到当时那一组的编号。
    fn standing(&self, replay: &Replay, voided: &[Voided]) -> BTreeMap<String, (Status, usize)> {
        let mut states = BTreeMap::new();
        for (rank, e) in self.ordered.iter().enumerate().rev() {
            let (status, members) = match &e.payload {
                DecisionPayload::Confirm {
                    target: DecisionTarget::Entity { members },
                } => (Status::Confirmed, members),
                DecisionPayload::Reject {
                    target: DecisionTarget::Entity { members },
                } => (Status::Rejected, members),
                _ => continue,
            };
            if !matches!(
                replay.outcomes.get(&e.id),
                Some(Outcome::Applied | Outcome::Superseded)
            ) {
                continue;
            }
            for i in members {
                if voided
                    .iter()
                    .any(|v| e.hlc < v.at && v.members.contains(&i.id))
                {
                    continue;
                }
                states
                    .entry(canonical(replay, &i.id).to_owned())
                    .or_insert((status, rank));
            }
        }
        states
    }

    /// 一处的“已驳回”是哪一条决定给的。
    fn rejected_by(&self, replay: &Replay) -> BTreeMap<String, usize> {
        self.standing(replay, &[])
            .into_iter()
            .filter(|(_, (status, _))| *status == Status::Rejected)
            .map(|(place, (_, rank))| (place, rank))
            .collect()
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
                documents: log.causes(id, input),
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

/// 新资料来的时候自己人散在几处，要不要让用户再看一次。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Spread {
    /// 散开了就再看一次。
    Any,
    /// 有一处不是已驳回，才再看一次。
    Mixed,
}

/// 一组已驳回的里来了用户没见过的资料：改成未确认，以前的决定对这一组从此作废。
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Voided {
    pub(super) at: Hlc,
    pub(super) place: String,
    /// 来的是哪一条证据。
    pub(super) slot: SupportSlot,
    /// 当时这一组里做过确认、驳回的编号。
    members: BTreeSet<String>,
}

pub(super) struct Settled {
    pub(super) replay: Replay,
    /// 没有的都是未确认。
    pub(super) states: BTreeMap<String, Status>,
    pub(super) voided: Vec<Voided>,
}

impl Settled {
    pub(super) fn state(&self, place: &str) -> Status {
        self.states.get(place).copied().unwrap_or(Status::Candidate)
    }
}

/// 新规则的重放，加上“请再看一次”。
///
/// 作废不另外记录，每次都从决定记录和资料的来去推：按时间走到每次来资料的那一刻，
/// 看它落进去的那一组是不是已驳回、点那次驳回时见没见过它的自己人、自己人散没散。
/// 只看那一刻以前的，所以以后再合并、拆分、注销、重新导入，都不会让作废的回来。
/// 重抽、重新解析出来的不是来资料，不问。
pub(super) fn settle(input: Input<'_>, held: &BTreeSet<String>, spread: Spread) -> Result<Settled> {
    let replay = replay_after(input, held)?;
    let log = Log::new(input.decisions);
    let arrivals = arrivals(input, &log);
    let mut voided = Vec::new();
    let mut then: Option<(Vec<VerifiedDecision>, Replay)> = None;
    for (rank, &(at, batch, _)) in arrivals.iter().enumerate() {
        let before = |d: &&VerifiedDecision| d.envelope().hlc < at;
        let known = input.decisions.iter().filter(before).count();
        // 两次之间没有新的决定，不用重走。
        if then.as_ref().is_none_or(|(past, _)| past.len() != known) {
            let past: Vec<_> = input.decisions.iter().filter(before).cloned().collect();
            let replay = replay_after(
                Input {
                    decisions: &past,
                    ..input
                },
                held,
            )?;
            then = Some((past, replay));
        }
        let Some((past, replay)) = &then else {
            continue;
        };
        // 同一批里先来的，看不到后来的让哪一处改成了未确认，回头再看一遍，先后才不影响结果。
        let mut from = rank;
        while let Some(v) = arrivals[from..=rank]
            .iter()
            .filter(|(_, other, _)| *other == batch)
            .find_map(|(_, _, p)| arrive(input, past, replay, &voided, spread, at, p))
        {
            voided.push(v);
            from = 0;
        }
    }
    let states = log
        .standing(&replay, &voided)
        .into_iter()
        .map(|(place, (status, _))| (place, status))
        .collect();
    Ok(Settled {
        replay,
        states,
        voided,
    })
}

/// 要看的每一次“来资料”，按时刻排好。
fn arrivals<'a>(input: Input<'a>, log: &Log<'_>) -> Vec<(Hlc, &'a str, &'a Placement)> {
    let Some(first) = log
        .ordered
        .iter()
        .filter(|e| kind(&e.payload) == Some(Kind::Reject))
        .map(|e| e.hlc)
        .min()
    else {
        return Vec::new();
    };
    let mut mixed = BTreeSet::new();
    for e in &log.ordered {
        match &e.payload {
            DecisionPayload::Merge { left, right } => {
                mixed.extend(left.iter().chain(right).map(|i| i.id.as_str()));
            }
            DecisionPayload::Split { moves, .. } => {
                mixed.extend(moves.iter().map(|m| m.basis_entity_id.as_str()));
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    for p in input.placements {
        let basis = p.slot.basis_entity_id.as_str();
        // 没合并、没拆分过的编号，落进去的只有自己人，驳回时一定见过。
        if !mixed.contains(basis) {
            continue;
        }
        for stay in input.documents.get(&p.document).into_iter().flatten() {
            // 资料来了以后才重新读出来的，不算来资料。
            if p.created > stay.from {
                continue;
            }
            found.push((stay.from, stay.batch.as_str(), p));
            // 时刻丢了的，最后一次注销以前，每条决定刚做完时都当它来过，宁可多问。
            // 从没拆过的人只有一处，不会因此算成散着；驳回时不在的，本来就是那以后才回来的。
            if stay.lost {
                found.extend(
                    log.ordered
                        .iter()
                        .filter(|e| e.hlc > stay.from)
                        .filter(|e| stay.until.is_none_or(|gone| e.hlc < gone))
                        .map(|e| {
                            let after = Hlc {
                                counter: e.hlc.counter.saturating_add(1),
                                ..e.hlc
                            };
                            (after, stay.batch.as_str(), p)
                        }),
                );
            }
        }
    }
    found.retain(|(at, _, _)| first < *at);
    found.sort_unstable_by(|(a, _, p), (b, _, q)| (a, &p.slot).cmp(&(b, &q.slot)));
    found
}

/// 一条证据在 `at` 来到，`past` 是那以前的决定。它落进去的一组要不要请用户再看一次。
fn arrive(
    input: Input<'_>,
    past: &[VerifiedDecision],
    replay: &Replay,
    voided: &[Voided],
    spread: Spread,
    at: Hlc,
    p: &Placement,
) -> Option<Voided> {
    let log = Log::new(past);
    let states = log.standing(replay, voided);
    let now = place(replay, &p.slot);
    let &(Status::Rejected, rank) = states.get(now)? else {
        return None;
    };
    let seen = seen(&log, replay, rank);
    let basis = &p.slot.basis_entity_id;
    if seen.contains(&(basis.clone(), p.document.as_str())) {
        return None;
    }
    if seen.iter().any(|(own, _)| own == basis) {
        let clicked = log.ordered[rank].hlc;
        // 点驳回以前就不在了的，不算散着的一处；以后才注销的仍算，不然注销一份就把散过抹掉了。
        let spots: BTreeSet<_> = input
            .placements
            .iter()
            .filter(|q| q.slot.basis_entity_id == *basis)
            .filter(|q| q.created <= at && q.retired.is_none_or(|gone| gone > clicked))
            .filter(|q| {
                input
                    .documents
                    .get(&q.document)
                    .into_iter()
                    .flatten()
                    .any(|stay| stay.from <= at && stay.until.is_none_or(|gone| gone > clicked))
            })
            .map(|q| place(replay, &q.slot))
            .collect();
        let rejected = |spot: &&str| {
            states
                .get(*spot)
                .is_some_and(|(status, _)| *status == Status::Rejected)
        };
        if spots.len() < 2
            || (spread == Spread::Mixed && spots.iter().all(rejected))
            || answered(&log, voided, rank, basis)
        {
            return None;
        }
    }
    let members = log
        .ordered
        .iter()
        .filter_map(|e| decided(&e.payload))
        .flatten()
        .filter(|i| canonical(replay, &i.id) == now)
        .map(|i| i.id.clone())
        .collect();
    Some(Voided {
        at,
        place: now.to_owned(),
        slot: p.slot.clone(),
        members,
    })
}

/// 一条确认或驳回点的是哪几个编号。
fn decided(payload: &DecisionPayload) -> Option<&Vec<DecisionIdentity>> {
    match payload {
        DecisionPayload::Confirm {
            target: DecisionTarget::Entity { members },
        }
        | DecisionPayload::Reject {
            target: DecisionTarget::Entity { members },
        } => Some(members),
        _ => None,
    }
}

/// 为同一个人问过，用户看过以后又点了驳回，就不再问，直到再把他拆开。
fn answered(log: &Log<'_>, voided: &[Voided], rejected: usize, basis: &str) -> bool {
    let click = log.ordered[rejected];
    let asked = voided.iter().any(|v| {
        v.at < click.hlc
            && v.slot.basis_entity_id == basis
            && decided(&click.payload)
                .into_iter()
                .flatten()
                .any(|i| v.members.contains(&i.id))
    });
    asked
        && !log.ordered.iter().any(|e| {
            e.hlc > click.hlc
                && matches!(&e.payload, DecisionPayload::Split { moves, .. }
                    if moves.iter().any(|m| m.basis_entity_id == basis))
        })
}

/// 点驳回时见过的，按最初编号和资料认：驳回时写着、当时还在那里的；之后又由用户合进来的。
fn seen<'a>(log: &Log<'a>, replay: &Replay, rejected: usize) -> BTreeSet<(String, &'a str)> {
    let trails = log.trails(replay);
    let at = |slot: &SupportSlot, rank: usize| {
        trails
            .get(slot)
            .and_then(|trail| trail.iter().rev().find(|(moved, _)| *moved < rank))
            .map_or_else(|| slot.basis_entity_id.clone(), |(_, id)| (*id).to_owned())
    };
    let mut document = BTreeMap::new();
    for e in &log.ordered {
        for r in references(&e.payload) {
            document.insert(r.mention_id.as_str(), r.document_id.as_str());
        }
    }
    let mut ids = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for (rank, e) in log.ordered.iter().enumerate().skip(rejected) {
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
    seen
}

#[cfg(test)]
#[path = "decision_review_tests.rs"]
mod tests;
