//! 把单条人工意图冻结为签名载荷；重放用抽取事实确定引用，不从旧图谱恢复事实。

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

use clairmap_contracts::common::{Hlc, Span};
use clairmap_contracts::entity::{
    CandidateIdentityBasis, CandidateInterpretation, CandidateParentBasis, CandidateSelectionKey,
    CandidateSelectionSlot, DecisionAliasBasis, DecisionEvidencePart, DecisionEvidenceRef,
    DecisionIdentity, DecisionIdentitySupport, DecisionPayload, DecisionRevision,
    DecisionSupportMove, DecisionSupportRole, DecisionTarget, EntityDecisionWarning,
    EntityIdentityKind, EntitySelection, EntitySelectionState, SelectionInactiveReason,
};
use clairmap_contracts::ontology::{IdScheme, MentionPart, OntologyPhase, Source, Status};
use clairmap_rules::engine::arbitration::{
    Identity, Location, MAX_DEPENDENCY_DEPTH, ManualSelection, ManualSelections, ParentBasis,
    SelectionKey, SiblingBinding, Slot,
};
use clairmap_rules::engine::support;

use super::decision;
use super::decision_error;
use super::intent::{
    AlreadyRegistered, EntityDecisionError as Error, EntityIntent, Recovery, RetiredEntity,
};
use super::publish::same_payload;
use super::read::full_id;
use super::replay::{
    self, CandidateLock, PendingSplit, Replay, ReplayError, ReplayInput, SupportSlot,
};
use super::split_successor::{self, SplitId};
use super::store;
use crate::infra::crypto::keystore::{ClientIdentity, derive::hex_encode};
use crate::infra::db::{DbError, Query, parse_enum};
use crate::infra::ids::{HmacIds, is_uuid_v7, uuid_v7_at};
use crate::infra::jobs::TaskState;
use crate::modules::extract::arbitration::{
    NearPasswordDecision, NearPasswordDecisions, NearPasswordSelections,
};
use crate::modules::extract::{self, GraphMention};
use crate::modules::{ingest, parse};

const MAX_DOCUMENTS: usize = 64;
const MAX_FROZEN: usize = 2048;
const MAX_REFS: usize = 80_000;
const MAX_WITNESS_PARTS: usize = 250_000;
const MAX_MENTIONS: u32 = extract::MAX_MENTIONS;

type Result<T> = std::result::Result<T, Error>;

pub(in crate::modules) struct Prepared {
    pub(in crate::modules) payload: DecisionPayload,
    pub(in crate::modules) basis_entity_ids: Vec<String>,
    pub(in crate::modules) alias_id: Option<String>,
    pub(in crate::modules) mention_id: Option<String>,
    pub(in crate::modules) warnings: Vec<EntityDecisionWarning>,
    pub(in crate::modules) affected_documents: BTreeSet<String>,
    pub(in crate::modules) evidence_count: Option<usize>,
    pub(in crate::modules) split_notices: Vec<SplitId>,
    /// 新登记占了一处本来还能找回的旧登记。
    pub(in crate::modules) superseded: Option<String>,
}

/// 只向重放器提供确实存在的 S 提及定位。已验签的旧修订仍用其提交代次，不能用现在的载荷冒充。
pub(in crate::modules) fn load_replay(
    view: &Query<'_>,
    project_id: &str,
    signer: &ClientIdentity,
    current_identities: &[DecisionIdentity],
) -> Result<Replay> {
    let signed = decision::load(view, project_id, |client| {
        (client == signer.client_id()).then(|| signer.signing_public_key())
    })
    .map_err(decision_error)?;
    let mut witnesses = Witnesses::new(view);
    for item in &signed {
        match &item.envelope().payload {
            DecisionPayload::CreateSoft { entity } => witnesses.identity(entity)?,
            DecisionPayload::Merge { left, right } => {
                for basis in left.iter().chain(right) {
                    witnesses.identity(basis)?;
                }
            }
            DecisionPayload::Split {
                original,
                separated_from,
                new_entity,
                moves,
            } => {
                for basis in original.iter().chain(separated_from).chain([new_entity]) {
                    witnesses.identity(basis)?;
                }
                for support in moves {
                    witnesses.add(&support.evidence)?;
                }
            }
            DecisionPayload::CannotLink { left, right } => {
                witnesses.identity(left)?;
                witnesses.identity(right)?;
            }
            DecisionPayload::Confirm {
                target: DecisionTarget::Entity { members },
            }
            | DecisionPayload::Reject {
                target: DecisionTarget::Entity { members },
            } => {
                for basis in members {
                    witnesses.identity(basis)?;
                }
            }
            DecisionPayload::AliasAdd { owner, basis, .. }
            | DecisionPayload::AliasRemove { owner, basis, .. } => {
                witnesses.identity(owner)?;
                match basis {
                    DecisionAliasBasis::Name { evidence, .. } => {
                        witnesses.add(evidence)?;
                    }
                    DecisionAliasBasis::LegacyId { legacy } => witnesses.identity(legacy)?,
                }
            }
            DecisionPayload::SelectCandidate {
                key,
                interpretation,
            } => {
                if let Some(loc) = witnesses.add(&interpretation.evidence)?
                    && (key.block_id != loc.block_id
                        || key.span != loc.span
                        || interpretation.parts.len() != loc.parts.len()
                        || interpretation
                            .parts
                            .iter()
                            .zip(&loc.parts)
                            .any(|(a, b)| a.block_id != b.block_id || a.span != b.span))
                {
                    return Err(Error::Integrity);
                }
            }
            _ => {}
        }
    }
    let mut replay = replay::replay(
        ReplayInput {
            identities: current_identities,
            evidence: &witnesses.refs.into_values().collect::<Vec<_>>(),
            // M1 没有关系人工变更入口。
            relations: &BTreeSet::new(),
        },
        &signed,
    )
    .map_err(|error| match error {
        ReplayError::Budget => Error::Budget,
        ReplayError::Integrity | ReplayError::Dependency => Error::Integrity,
    })?;
    for verified in &signed {
        let envelope = verified.envelope();
        match &envelope.payload {
            DecisionPayload::CreateSoft { entity }
                if replay.outcomes.get(&envelope.id) == Some(&replay::Outcome::Applied) =>
            {
                replay.manual_birth_slots.insert(
                    entity.id.clone(),
                    entity
                        .supports
                        .iter()
                        .map(|s| SupportSlot::new(&entity.id, &s.evidence, &s.role))
                        .collect(),
                );
            }
            DecisionPayload::Split {
                original,
                separated_from,
                new_entity,
                moves,
            } => {
                let moved = replay
                    .partition_slots
                    .get(&new_entity.id)
                    .map_or(0, Vec::len);
                let involved: BTreeSet<_> = original
                    .iter()
                    .chain(separated_from)
                    .chain([new_entity])
                    .map(|identity| &identity.id)
                    .chain(
                        moves
                            .iter()
                            .flat_map(|m| [&m.basis_entity_id, &m.from_entity_id]),
                    )
                    .collect();
                for id in involved {
                    replay.split_history.entry(id.clone()).or_default();
                }
                if replay.outcomes.get(&envelope.id) == Some(&replay::Outcome::Pending) {
                    replay.pending_splits.insert(
                        new_entity.id.clone(),
                        PendingSplit {
                            slots: moves.iter().map(SupportSlot::moved).collect(),
                            received: moves
                                .iter()
                                .map(|m| m.evidence.document_id.clone())
                                .collect(),
                            others: original
                                .iter()
                                .chain(separated_from)
                                .flat_map(|identity| &identity.supports)
                                .map(|support| support.evidence.document_id.clone())
                                .collect(),
                        },
                    );
                }
                // 只有拆分前的原类失去了这些支持。分隔约束涉及的另一方也需复核旧号。
                for identity in original {
                    *replay.split_history.entry(identity.id.clone()).or_default() += moved;
                }
            }
            _ => {}
        }
    }
    Ok(replay)
}

struct Witnesses<'a, 'db> {
    view: &'a Query<'db>,
    mentions: BTreeMap<String, Option<extract::EvidenceLocation>>,
    documents: BTreeMap<String, bool>,
    refs: BTreeMap<(String, Hlc, String, u32), DecisionEvidenceRef>,
    work: usize,
    parts: usize,
}

impl<'a, 'db> Witnesses<'a, 'db> {
    fn new(view: &'a Query<'db>) -> Self {
        Self {
            view,
            mentions: BTreeMap::new(),
            documents: BTreeMap::new(),
            refs: BTreeMap::new(),
            work: 0,
            parts: 0,
        }
    }

    fn identity(&mut self, basis: &DecisionIdentity) -> Result<()> {
        for support in &basis.supports {
            self.add(&support.evidence)?;
        }
        Ok(())
    }

    fn add(
        &mut self,
        evidence: &DecisionEvidenceRef,
    ) -> Result<Option<&extract::EvidenceLocation>> {
        self.work += 1;
        if self.work > MAX_REFS {
            return Err(Error::Budget);
        }
        let loc = match self.mentions.entry(evidence.mention_id.clone()) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let loc = extract::evidence_location(self.view, &evidence.mention_id)?;
                self.parts += loc.as_ref().map_or(0, |loc| loc.parts.len());
                if self.parts > MAX_WITNESS_PARTS {
                    return Err(Error::Budget);
                }
                entry.insert(loc)
            }
        };
        let Some(loc) = loc else {
            return Ok(None);
        };
        if loc.document_id != evidence.document_id {
            return Err(Error::Integrity);
        }
        let exists = match self.documents.entry(loc.document_id.clone()) {
            std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                // 留存版本可以校验既有签名的定位，图谱读侧仍不给历史见证提供活定位。
                *entry.insert(matches!(
                    ingest::document_visibility(self.view, &loc.document_id)?,
                    Some(ingest::DocumentVisibility::Current | ingest::DocumentVisibility::History)
                ))
            }
        };
        if !exists {
            return Ok(None);
        }
        let revision = evidence.revision.hlc.pack().map_err(|_| Error::Integrity)?;
        if revision < loc.created_hlc {
            return Ok(None);
        }
        // 同一提及的 immutable 定位证明引用；未来尚未到达的修订不参与。
        if u64::try_from(revision).map_err(|_| Error::Integrity)? > loc.revision {
            return Ok(None);
        }
        let key = (
            evidence.mention_id.clone(),
            evidence.revision.hlc,
            evidence.revision.client_id.clone(),
            evidence.generation,
        );
        self.refs.entry(key).or_insert_with(|| evidence.clone());
        Ok(Some(loc))
    }
}

fn check_id(id: &str, prefix: &str) -> Result<()> {
    if full_id(id, prefix) {
        Ok(())
    } else {
        Err(Error::Usage)
    }
}

fn load_mention(view: &Query<'_>, id: &str) -> Result<GraphMention> {
    check_id(id, "men_")?;
    let mention = extract::graph_mention(view, id)?.ok_or(Error::NotFound)?;
    if !ingest::search_document(view, &mention.document_id)? {
        return Err(Error::NotFound);
    }
    Ok(mention)
}

fn evidence(m: &GraphMention, generation: u32) -> Result<DecisionEvidenceRef> {
    let reference = DecisionEvidenceRef {
        mention_id: m.id.clone(),
        document_id: m.document_id.clone(),
        generation,
        revision: DecisionRevision {
            hlc: Hlc::unpack(m.revision).map_err(|_| Error::Integrity)?,
            client_id: m.revision_by.clone(),
        },
    };
    decision::validate_evidence(&reference).map_err(decision_error)?;
    Ok(reference)
}

fn generation(view: &Query<'_>, document: &str) -> Result<u32> {
    let head = parse::current_ir(view, document)?.ok_or(Error::Conflict)?;
    if extract::complete_graph_input(view, document, head.generation)?.is_none() {
        return Err(Error::Conflict);
    }
    Ok(head.generation)
}

fn mentions(view: &Query<'_>, document: &str) -> Result<Vec<GraphMention>> {
    extract::graph_mentions(view, document, MAX_MENTIONS + 1).map_err(|err| {
        if extract::graph_mention_budget_exceeded(&err) {
            Error::Budget
        } else {
            err.into()
        }
    })
}

fn attr<'a>(m: &'a GraphMention, name: &str) -> Option<&'a str> {
    m.attributes
        .iter()
        .find(|p| p.name == name)
        .map(|p| p.value.as_str())
}

fn eligible(m: &GraphMention) -> bool {
    !m.retired
        && !m.partial
        && !m.unbound
        && m.entity_type.phase() == OntologyPhase::M1
        && !support::read(&m.attributes)
            .is_some_and(|h| h.unsupported || h.ambiguous || h.low_entropy)
        && attr(m, "canon_pending") != Some("worker")
}

fn binding(m: &GraphMention) -> Option<SiblingBinding<'_>> {
    if !support::read(&m.attributes).is_some_and(|h| !h.ambiguous) {
        return None;
    }
    let (group, role) = attr(m, "bind_group").zip(attr(m, "bind_role"))?;
    Some(SiblingBinding { group, role })
}

fn binding_token(ids: &HmacIds, binding: SiblingBinding<'_>) -> Result<String> {
    ids.labelled(
        "entity-selection-binding",
        &[binding.group.as_bytes(), binding.role.as_bytes()],
    )
    .map(|bytes| hex_encode(&bytes))
    .map_err(|_| Error::Integrity)
}

fn candidate_key(m: &GraphMention) -> CandidateSelectionKey {
    // 本阶段已提交的提及没有单独的多角色支持记录，不以属性伪造独立槽。
    CandidateSelectionKey {
        document_id: m.document_id.clone(),
        block_id: m.block_id.clone(),
        span: m.span,
        slot: CandidateSelectionSlot::Default {},
    }
}

fn candidate_identity(m: &GraphMention, ids: &HmacIds) -> Result<CandidateIdentityBasis> {
    match m.entity_type.id_scheme() {
        IdScheme::Random => Ok(CandidateIdentityBasis::Unanchored {}),
        IdScheme::Deterministic => {
            let (version, value) = m
                .canon_v
                .zip(m.normalized.as_deref())
                .filter(|(v, n)| *v > 0 && !n.is_empty())
                .ok_or(Error::Conflict)?;
            let entity_id = ids
                .entity_id(m.entity_type, version, value)
                .map_err(|_| Error::Integrity)?;
            Ok(CandidateIdentityBasis::Deterministic { entity_id })
        }
    }
}

fn freeze_parts(m: &GraphMention) -> Vec<DecisionEvidencePart> {
    m.parts
        .iter()
        .map(|p| DecisionEvidencePart {
            block_id: p.block_id.clone(),
            span: p.span,
        })
        .collect()
}

fn candidate(
    view: &Query<'_>,
    ids: &HmacIds,
    m: &GraphMention,
    generation: u32,
) -> Result<CandidateInterpretation> {
    if !eligible(m) {
        return Err(Error::Conflict);
    }
    let mut parents = Vec::new();
    let mut cursor = None;
    let mut seen = BTreeSet::from([m.id.clone()]);
    loop {
        let current = cursor.as_ref().unwrap_or(m);
        let Some(parent_id) = &current.parent_id else {
            break;
        };
        if parents.len() >= MAX_DEPENDENCY_DEPTH || !seen.insert(parent_id.clone()) {
            return Err(Error::Conflict);
        }
        let parent = extract::graph_mention(view, parent_id)?
            .filter(|p| p.document_id == m.document_id && eligible(p))
            .ok_or(Error::Conflict)?;
        parents.push(CandidateParentBasis {
            key: candidate_key(&parent),
            parts: freeze_parts(&parent),
            entity_type: parent.entity_type,
            role: DecisionSupportRole::Direct {},
            identity: candidate_identity(&parent, ids)?,
            relation: attr(current, "nested_rel")
                .and_then(parse_enum)
                .ok_or(Error::Conflict)?,
            sibling: binding(current).is_some() && current.block_id != parent.block_id,
            binding_token: binding(&parent)
                .map(|b| binding_token(ids, b))
                .transpose()?,
        });
        cursor = Some(parent);
    }
    Ok(CandidateInterpretation {
        entity_type: m.entity_type,
        role: DecisionSupportRole::Direct {},
        identity: candidate_identity(m, ids)?,
        parts: freeze_parts(m),
        evidence: evidence(m, generation)?,
        binding_token: binding(m).map(|b| binding_token(ids, b)).transpose()?,
        parents,
    })
}

fn live_identity(basis: &CandidateIdentityBasis) -> Identity<'_> {
    match basis {
        CandidateIdentityBasis::Deterministic { entity_id } => Identity::Deterministic(entity_id),
        CandidateIdentityBasis::Anchored { entity_id } => Identity::Anchored(entity_id),
        CandidateIdentityBasis::Unanchored {} => Identity::Unanchored,
    }
}

fn location(block: &str, span: Span) -> Location<'_> {
    Location {
        block_id: block,
        start: span.start,
        end: span.end,
    }
}

fn slot(slot: &CandidateSelectionSlot) -> Slot<'_> {
    match slot {
        CandidateSelectionSlot::Default {} => Slot::Default,
        CandidateSelectionSlot::Verified { token } => Slot::Verified(token),
    }
}

fn parts(frozen: &[DecisionEvidencePart]) -> Vec<MentionPart> {
    frozen
        .iter()
        .map(|p| MentionPart {
            block_id: p.block_id.clone(),
            span: p.span,
        })
        .collect()
}

fn manual_selections<T>(
    view: &Query<'_>,
    ids: &HmacIds,
    document: &str,
    locks: &[&CandidateLock],
    f: impl FnOnce(&ManualSelections<'_>) -> T,
) -> Result<T> {
    if locks.len() > MAX_FROZEN {
        return Err(Error::Budget);
    }
    let needed: BTreeSet<_> = locks
        .iter()
        .flat_map(|l| {
            l.interpretation.binding_token.iter().chain(
                l.interpretation
                    .parents
                    .iter()
                    .filter_map(|p| p.binding_token.as_ref()),
            )
        })
        .collect();
    let candidates = if needed.is_empty() {
        Vec::new()
    } else {
        mentions(view, document)?
    };
    let mut bindings = BTreeMap::new();
    for binding in candidates.iter().filter_map(binding) {
        let token = binding_token(ids, binding)?;
        if needed.contains(&token)
            && bindings
                .insert(token, binding)
                .is_some_and(|old| old != binding)
        {
            return Err(Error::Integrity);
        }
    }
    let resolve_binding = |token: Option<&String>| token.and_then(|t| bindings.get(t).copied());
    let own_parts: Vec<_> = locks
        .iter()
        .map(|l| parts(&l.interpretation.parts))
        .collect();
    let parent_parts: Vec<Vec<_>> = locks
        .iter()
        .map(|l| {
            l.interpretation
                .parents
                .iter()
                .map(|p| parts(&p.parts))
                .collect()
        })
        .collect();
    let parent_bases: Vec<Vec<_>> = locks
        .iter()
        .zip(&parent_parts)
        .map(|(l, parts)| {
            l.interpretation
                .parents
                .iter()
                .zip(parts)
                .map(|(p, parts)| {
                    let binding = resolve_binding(p.binding_token.as_ref());
                    ParentBasis {
                        location: location(&p.key.block_id, p.key.span),
                        parts,
                        entity_type: p.entity_type,
                        slot: slot(&p.key.slot),
                        binding,
                        relation: p.relation,
                        sibling: p.sibling,
                        identity: if p.binding_token.is_some() && binding.is_none()
                            || !matches!(p.role, DecisionSupportRole::Direct {})
                        {
                            Identity::Unsupported
                        } else {
                            live_identity(&p.identity)
                        },
                    }
                })
                .collect()
        })
        .collect();
    let selections = locks
        .iter()
        .zip(&own_parts)
        .zip(&parent_bases)
        .map(|((lock, parts), parents)| {
            let i = &lock.interpretation;
            let binding = resolve_binding(i.binding_token.as_ref());
            let identity = if lock.pending
                || i.binding_token.is_some() && binding.is_none()
                || !matches!(i.role, DecisionSupportRole::Direct {})
            {
                // 保留锁键：不可验证的锁仍然压住改型，直到恢复或显式清除。
                Identity::Unsupported
            } else {
                live_identity(&i.identity)
            };
            (
                SelectionKey {
                    location: location(&lock.key.block_id, lock.key.span),
                    slot: slot(&lock.key.slot),
                },
                ManualSelection {
                    mention_id: &i.evidence.mention_id,
                    entity_type: i.entity_type,
                    parts,
                    identity,
                    binding,
                    parents,
                },
            )
        })
        .collect();
    Ok(f(&selections))
}

fn near_password_selections(locks: &[&CandidateLock]) -> NearPasswordSelections {
    locks
        .iter()
        .map(|lock| {
            (
                lock.key.block_id.clone(),
                u64::from(lock.key.span.start),
                u64::from(lock.key.span.end),
                lock.interpretation.entity_type,
            )
        })
        .collect()
}

fn near_password_lookup(replay: &Replay) -> impl Fn(&str, &str) -> NearPasswordDecision + '_ {
    let mut member_counts = BTreeMap::new();
    for id in replay.canonical.values() {
        *member_counts.entry(id.as_str()).or_insert(0usize) += 1;
    }
    move |id, mention| {
        let assigned = replay.assignments.get(&SupportSlot {
            basis_entity_id: id.to_owned(),
            mention_id: mention.to_owned(),
            role: "direct".to_owned(),
        });
        let owner = assigned.map_or(id, |item| item.entity_id.as_str());
        let canonical = replay.canonical.get(owner).map_or(owner, String::as_str);
        match replay.entity_states.get(canonical) {
            Some(Status::Rejected) => NearPasswordDecision::Rejected,
            Some(Status::Confirmed) => NearPasswordDecision::Protected,
            None if owner != id || member_counts.get(canonical).copied().unwrap_or(0) > 1 => {
                NearPasswordDecision::Protected
            }
            _ => NearPasswordDecision::None,
        }
    }
}

/// 改过读法之后，按旧读法的证据做的选择退出仲裁（D201）：以后改回原读法也不再算数。没有选择的资料不查库。
fn retain_same_reading(
    view: &Query<'_>,
    document: &str,
    locks: &mut Vec<&CandidateLock>,
) -> Result<()> {
    if locks.is_empty() {
        return Ok(());
    }
    if let Some(from) = parse::read_as::boundary(view, document)? {
        locks.retain(|lock| lock.interpretation.evidence.generation >= from);
    }
    Ok(())
}

pub(in crate::modules) fn with_manual_selections<T>(
    view: &Query<'_>,
    ids: &HmacIds,
    replay: &Replay,
    document: &str,
    f: impl FnOnce(&ManualSelections<'_>, &NearPasswordDecisions<'_>) -> T,
) -> Result<T> {
    let mut locks = replay
        .candidate_locks
        .values()
        .filter(|l| l.key.document_id == document)
        .collect::<Vec<_>>();
    retain_same_reading(view, document, &mut locks)?;
    let lookup = near_password_lookup(replay);
    let decisions = NearPasswordDecisions {
        selected: near_password_selections(&locks),
        lookup: &lookup,
    };
    manual_selections(view, ids, document, &locks, |selections| {
        f(selections, &decisions)
    })
}

fn find_lock<'a>(
    view: &Query<'_>,
    replay: &'a Replay,
    mention: &str,
    operation: Option<&str>,
) -> Result<Option<&'a CandidateLock>> {
    check_id(mention, "men_")?;
    if operation.is_some_and(|id| !is_uuid_v7(id)) {
        return Err(Error::Usage);
    }
    let loc = extract::evidence_location(view, mention)?;
    if let Some(loc) = &loc
        && !ingest::search_document(view, &loc.document_id)?
    {
        return Err(Error::NotFound);
    }
    let mut found = None;
    for lock in replay.candidate_locks.values().filter(|lock| {
        operation.is_none_or(|id| lock.operation_id == id)
            && loc.as_ref().map_or_else(
                || lock.interpretation.evidence.mention_id == mention,
                |loc| {
                    lock.key.document_id == loc.document_id
                        && lock.key.block_id == loc.block_id
                        && lock.key.span == loc.span
                },
            )
    }) {
        if loc.is_none() && !ingest::search_document(view, &lock.key.document_id)? {
            continue;
        }
        if found.replace(lock).is_some() {
            return Err(Error::AmbiguousSelection);
        }
    }
    if found.is_none() && (operation.is_some() || loc.is_none()) {
        return Err(Error::NotFound);
    }
    Ok(found)
}

/// 双写搭档可能胜出，但必须与自己的签名解释逐字段匹配才算被锁选中。
pub(in crate::modules) fn selection(
    view: &Query<'_>,
    ids: &HmacIds,
    replay: &Replay,
    mention: &str,
    operation: Option<&str>,
) -> Result<EntitySelection> {
    let mut result = EntitySelection {
        mention_id: mention.into(),
        state: EntitySelectionState::Automatic,
        selected_type: None,
        selected_mention_id: None,
        operation_id: None,
        inactive_reason: None,
    };
    let Some(lock) = find_lock(view, replay, mention, operation)? else {
        return Ok(result);
    };
    result.state = EntitySelectionState::Pending;
    result.selected_type = Some(lock.interpretation.entity_type);
    result.selected_mention_id = Some(lock.interpretation.evidence.mention_id.clone());
    result.operation_id = Some(lock.operation_id.clone());
    if parse::read_as::boundary(view, &lock.key.document_id)?
        .is_some_and(|from| lock.interpretation.evidence.generation < from)
    {
        // 原提及属于改之前的读法，不给可以跳转的提及 ID；操作 ID 仍可用来清除。
        result.selected_mention_id = None;
        result.inactive_reason = Some(SelectionInactiveReason::ReadAsChanged);
        return Ok(result);
    }
    if lock.pending || !matches!(lock.key.slot, CandidateSelectionSlot::Default {}) {
        return Ok(result);
    }
    let document = &lock.key.document_id;
    let Some(full) = with_manual_selections(view, ids, replay, document, |locks, decisions| {
        extract::arbitrate_document(view, document, ids, locks, decisions)
    })??
    else {
        return Ok(result);
    };
    let winners: BTreeSet<_> = full.winners.iter().map(String::as_str).collect();
    // 优先查原 ID；换来源时复核同一竞争键下完整解释，不以类型或原 ID 相同代替。
    let original = lock.interpretation.evidence.mention_id.as_str();
    let rows = mentions(view, document)?;
    let mut candidates: Vec<_> = rows
        .iter()
        .filter(|m| {
            m.block_id == lock.key.block_id
                && m.span == lock.key.span
                && m.entity_type == lock.interpretation.entity_type
                && winners.contains(m.id.as_str())
        })
        .collect();
    candidates.sort_unstable_by_key(|m| (m.id != original, m.id.as_str()));
    for fact in candidates {
        let key = candidate_key(fact);
        let live = match candidate(view, ids, fact, full.parse_generation) {
            Ok(live) => live,
            Err(Error::Conflict) => continue,
            Err(error) => return Err(error),
        };
        if lock.matches(&key, &live) {
            result.state = EntitySelectionState::Selected;
            result.selected_mention_id = Some(fact.id.clone());
            break;
        }
    }
    Ok(result)
}

pub(in crate::modules) fn alias_id(ids: &HmacIds, owner: &str, mention: &str) -> Result<String> {
    let digest = ids
        .labelled("alias", &[owner.as_bytes(), b"name", mention.as_bytes()])
        .map_err(|_| Error::Integrity)?;
    Ok(format!("als_{}", &hex_encode(&digest)[..32]))
}

struct Scope<'a> {
    view: &'a Query<'a>,
    ids: &'a HmacIds,
    replay: &'a Replay,
    current: bool,
    split_notices: RefCell<Vec<SplitId>>,
}

impl Scope<'_> {
    fn identity(&self, id: &str) -> Result<&DecisionIdentity> {
        self.replay.identities.get(id).ok_or(Error::Integrity)
    }

    fn basis(&self, id: &str) -> Result<&DecisionIdentity> {
        check_id(id, "ent_")?;
        if self.replay.split_history.is_empty()
            && let Some(basis) = self.replay.identities.get(id)
        {
            return Ok(basis);
        }
        let row = store::lookup(self.view, id)?;
        if let Some(split) =
            split_successor::classify(self.view, self.ids, self.replay, id, row.as_ref())?
        {
            let split = split.admit(self.current)?;
            let target = if split.can_confirm_current() {
                let current = split.current.as_deref().ok_or(Error::Integrity)?;
                Some(self.identity(current)?)
            } else {
                None
            };
            self.split_notices.borrow_mut().push(split);
            if let Some(target) = target {
                return Ok(target);
            }
        }
        if let Some(basis) = self.replay.identities.get(id) {
            return Ok(basis);
        }
        let row = row.ok_or(Error::NotFound)?;
        self.replay
            .identities
            .get(&row.member.id)
            .ok_or(Error::Conflict)
    }

    /// 只对还有有效证据的实体作决定。决定日志认得编号不等于它还活着：对失效的实体作决定会记下来却没有效果。
    fn live(&self, id: &str) -> Result<&DecisionIdentity> {
        let basis = self.basis(id)?;
        let root = self.canonical(&basis.id)?;
        let live = self
            .view
            .query_opt(
                "SELECT 1 FROM ers_entity_mention WHERE effective_entity_id=?1 AND deleted=0 LIMIT 1",
                &[root.into()],
                |r| r.get_i64(0),
            )?
            .is_some();
        if live {
            return Ok(basis);
        }
        Err(Error::Retired(RetiredEntity {
            entity: id.into(),
            next: recovery(self.view, basis)?,
        }))
    }

    fn canonical(&self, id: &str) -> Result<&str> {
        self.replay
            .canonical
            .get(id)
            .map(String::as_str)
            .ok_or(Error::Integrity)
    }

    fn members(&self, canonical: &str) -> Result<Vec<DecisionIdentity>> {
        self.freeze(
            self.replay
                .canonical
                .iter()
                .filter_map(|(id, root)| (root == canonical).then_some(id)),
        )
    }

    fn freeze<'b>(
        &self,
        ids: impl IntoIterator<Item = &'b String>,
    ) -> Result<Vec<DecisionIdentity>> {
        let mut result = Vec::new();
        let mut count = 0;
        for id in ids {
            let i = self.identity(id)?;
            count += 1 + i.supports.len();
            if count > MAX_FROZEN {
                return Err(Error::Budget);
            }
            result.push(i.clone());
        }
        Ok(result)
    }
}

impl Prepared {
    fn new(payload: DecisionPayload) -> Self {
        Self {
            payload,
            basis_entity_ids: Vec::new(),
            alias_id: None,
            mention_id: None,
            warnings: Vec::new(),
            affected_documents: BTreeSet::new(),
            evidence_count: None,
            split_notices: Vec::new(),
            superseded: None,
        }
    }

    fn document(&mut self, document: &str) -> Result<()> {
        if !full_id(document, "doc_") {
            return Err(Error::Integrity);
        }
        self.affected_documents.insert(document.into());
        if self.affected_documents.len() > MAX_DOCUMENTS {
            return Err(Error::Budget);
        }
        Ok(())
    }

    fn class_documents(&mut self, view: &Query<'_>, canonical: &str) -> Result<()> {
        let rows = view.query_all(
            "SELECT DISTINCT document_id FROM ers_entity_mention WHERE effective_entity_id=?1 AND deleted=0 ORDER BY document_id LIMIT ?2",
            &[canonical.into(), ((MAX_DOCUMENTS + 1) as i64).into()],
            |row| row.get_text(0),
        )?;
        if rows.len() > MAX_DOCUMENTS {
            return Err(Error::Budget);
        }
        for doc in rows {
            if ingest::search_document(view, &doc)? {
                self.document(&doc)?;
            }
        }
        Ok(())
    }
}

fn allocate(wall_ms: u64) -> Result<String> {
    Ok(format!(
        "ent_{}",
        uuid_v7_at(wall_ms).map_err(DbError::from)?.replace('-', "")
    ))
}

fn same_location(a: &GraphMention, b: &GraphMention) -> bool {
    a.document_id == b.document_id
        && a.block_id == b.block_id
        && a.span == b.span
        && a.parts == b.parts
}

fn independent(m: &GraphMention) -> bool {
    m.parent_id.is_none()
        && !m
            .attributes
            .iter()
            .any(|p| matches!(p.name.as_str(), "bind_group" | "bind_role" | "nested_rel"))
}

/// 已发布的投影里，这个基础身份是否还有没退役的支持。
fn supported(view: &Query<'_>, basis: &str) -> Result<bool> {
    Ok(view
        .query_opt(
            "SELECT 1 FROM ers_entity_mention WHERE basis_entity_id=?1 AND deleted=0 LIMIT 1",
            &[basis.into()],
            |r| r.get_i64(0),
        )?
        .is_some())
}

/// 登记在这条提及上的实体现在归哪一类；已经失效的为 `None`。
fn occupant(
    view: &Query<'_>,
    basis: &str,
    mention: &str,
    generation: u32,
) -> Result<Option<String>> {
    Ok(view.query_opt(
        "SELECT effective_entity_id FROM ers_entity_mention WHERE basis_entity_id=?1 AND mention_id=?2 \
         AND evidence_generation=?3 AND deleted=0 AND effective_entity_id IS NOT NULL LIMIT 1",
        &[basis.into(), mention.into(), i64::from(generation).into()],
        |r| r.get_text(0),
    )?)
}

/// 失效的实体怎么接回来。只看它自己登记过的证据，不猜别处的同名。
pub(in crate::modules) fn recovery(view: &Query<'_>, basis: &DecisionIdentity) -> Result<Recovery> {
    if !matches!(
        basis.identity_kind,
        EntityIdentityKind::ManualSoft | EntityIdentityKind::ManualPartition
    ) || basis.entity_type.id_scheme() != IdScheme::Random
    {
        return Ok(Recovery::Automatic);
    }
    let mut register: Option<(String, String, bool)> = None;
    let mut find = None;
    let mut unread = None;
    let mut unrecognized = None;
    for support in &basis.supports {
        let document = &support.evidence.document_id;
        if !ingest::search_document(view, document)? {
            continue;
        }
        let document = document.clone();
        let current = parse::current_ir(view, &document)?.map(|head| head.generation);
        let fact = extract::graph_mention(view, &support.evidence.mention_id)?
            .filter(|fact| fact.document_id == document);
        let (Some(generation), Some(fact)) = (current, fact) else {
            find = Some(document);
            continue;
        };
        if eligible(&fact)
            && generation == support.evidence.generation
            && same_payload(&support.evidence, &fact)
        {
            return Ok(Recovery::Reextract { document });
        }
        let places = extract::same_text_mentions(view, &fact)?;
        // 这一处还在时就已并存的同名（正文写了一次、图片里又写了一次）不是它挪过去的位置。
        let coexisted =
            |m: &GraphMention| m.id != fact.id && fact.retired && m.created_hlc < fact.revision;
        let usable: Vec<_> = places
            .current
            .iter()
            .filter(|m| eligible(m) && !coexisted(m))
            .collect();
        // 同一处可能有词典和模型两条提及，取编号小的，提示不随存放次序变。
        let found = if usable.iter().any(|m| m.id == fact.id) {
            Some((fact.id.clone(), false))
        } else if usable
            .windows(2)
            .all(|pair| same_location(pair[0], pair[1]))
            && places.former == 1
        {
            usable.first().map(|m| (m.id.clone(), true))
        } else {
            None
        };
        match found {
            Some((mention, moved)) => {
                let better = register
                    .as_ref()
                    .is_none_or(|(_, id, was)| (moved, &mention) < (*was, id));
                if better {
                    register = Some((document, mention, moved));
                }
            }
            None if usable.is_empty() && parse::ocr_was_skipped(view, &document, generation)? => {
                unread = Some(document);
            }
            // 代次没变，字就还在原处；提及按原编号回来时，原来的登记自己接上。
            None if usable.is_empty()
                && fact.retired
                && generation == support.evidence.generation =>
            {
                unrecognized = Some(document);
            }
            None => find = Some(document),
        }
    }
    if register.is_none()
        && let Some(document) = unrecognized
    {
        return Ok(Recovery::Unrecognized { document });
    }
    Ok(match (register, unread, find) {
        (Some((document, mention, moved)), ..) => Recovery::Register {
            document,
            mention,
            moved,
        },
        (None, Some(document), _) => Recovery::EnableOcr { document },
        (None, None, Some(document)) => Recovery::Find { document },
        (None, None, None) => Recovery::SourceRemoved,
    })
}

fn source_peer(a: &GraphMention, b: &GraphMention) -> bool {
    matches!(
        (a.source, b.source),
        (Source::Rule, Source::Model) | (Source::Model, Source::Rule)
    ) && a.entity_type == b.entity_type
        && same_location(a, b)
        && independent(a)
        && independent(b)
        && eligible(b)
        && match a.entity_type.id_scheme() {
            IdScheme::Deterministic => {
                a.canon_v.is_some()
                    && a.normalized.is_some()
                    && a.canon_v == b.canon_v
                    && a.normalized == b.normalized
            }
            IdScheme::Random => a.raw == b.raw,
        }
}

fn current_group(
    view: &Query<'_>,
    ids: &HmacIds,
    replay: &Replay,
    m: &GraphMention,
) -> Result<(u32, Vec<GraphMention>)> {
    let doc = &m.document_id;
    if m.retired {
        return Err(Error::MentionGone {
            document: doc.clone(),
        });
    }
    if !eligible(m) {
        return Err(Error::Conflict);
    }
    let snapshot = with_manual_selections(view, ids, replay, doc, |locks, decisions| {
        extract::arbitrate_document(view, doc, ids, locks, decisions)
    })??
    // 仲裁没有结果：这份资料的图谱没跟上，或者跟不上。具体等哪一步由写入口补上。
    .ok_or_else(|| Error::Unsettled {
        document: doc.clone(),
        needs: None,
    })?;
    let mut current = mentions(view, doc)?;
    if !current.iter().any(|row| row.id == m.id) {
        return Err(Error::Conflict);
    }
    current.retain(|row| row.id == m.id || source_peer(m, row));
    let wins: BTreeSet<_> = snapshot.winners.iter().map(String::as_str).collect();
    if !current.iter().any(|row| wins.contains(row.id.as_str())) {
        return Err(Error::Conflict);
    }
    Ok((snapshot.parse_generation, current))
}

/// 首次搬移的支持须在原身份的见证里。人工身份只记登记时的修订，提及后来只换了修订的，
/// 返回要补进这次决定的当前见证；重放因此仍按完全相等核对，不需要知道本机的当前修订。
/// 一个槽搬过一次就有前序操作，不再走到这里，所以每个槽至多补一条。
/// `late` 指这条提及在原身份里没有任何见证，只是跟着同一格里有见证的提及归进来的：
/// 登记之后才出现，不是数据对不上。
pub(super) fn moved_witness(
    basis: &DecisionIdentity,
    moved: &DecisionSupportMove,
    fact: &GraphMention,
    late: impl Fn(&str) -> bool,
) -> Result<Option<DecisionIdentitySupport>> {
    let mut witnesses = basis.supports.iter().filter(|s| s.role == moved.role);
    if witnesses.clone().any(|s| s.evidence == moved.evidence) {
        return Ok(None);
    }
    if basis.identity_kind == EntityIdentityKind::ManualSoft
        && same_payload(&moved.evidence, fact)
        && witnesses.any(|s| {
            s.evidence.generation == moved.evidence.generation && same_payload(&s.evidence, fact)
        })
    {
        return Ok(Some(DecisionIdentitySupport {
            role: moved.role.clone(),
            evidence: moved.evidence.clone(),
        }));
    }
    if basis.identity_kind == EntityIdentityKind::ManualSoft
        && !basis
            .supports
            .iter()
            .any(|s| s.evidence.mention_id == fact.id)
        && basis.supports.iter().any(|s| late(&s.evidence.mention_id))
    {
        return Err(Error::UnregisteredEvidence);
    }
    Err(Error::Integrity)
}

/// 有新的一代在等着换掉现在的结果时，等的是哪一步；没有在等的为空。
fn reparse_needs(view: &Query<'_>, document: &str) -> Result<Option<Option<&'static str>>> {
    if let Some(task) = crate::infra::jobs::latest_task(view, document)?
        && task.state == TaskState::Queued
        && crate::infra::jobs::is_changed_parse(view, &task.task_id)?
    {
        return Ok(None);
    }
    Ok(
        parse::reparse_pending(view, document)?.map(|state| match state {
            TaskState::Blocked => Some("password"),
            TaskState::Held => Some("resume"),
            _ => None,
        }),
    )
}

fn split(scope: &Scope<'_>, id: &str, mentions: Vec<String>, wall_ms: u64) -> Result<Prepared> {
    if mentions.is_empty() {
        return Err(Error::Usage);
    }
    if mentions.len() > MAX_FROZEN {
        return Err(Error::Budget);
    }
    for m in &mentions {
        check_id(m, "men_")?;
    }
    let selected: BTreeSet<_> = mentions.iter().map(String::as_str).collect();
    let root = scope.canonical(&scope.live(id)?.id)?;
    let mut original = scope.members(root)?;
    // 查同一事务的有效支持，再逐个核对 S 修订、冻结的身份见证和当前胜出的拆分前序。
    let rows = scope.view.query_all(
        "SELECT basis_entity_id,mention_id,support_role,document_id,evidence_generation,payload_revision,\
         payload_revision_by,partition_entity_id FROM ers_entity_mention \
         WHERE effective_entity_id=?1 AND deleted=0 ORDER BY document_id,mention_id,support_role,basis_entity_id LIMIT ?2",
        &[root.into(), ((MAX_FROZEN + 1) as i64).into()],
        |r| Ok((r.get_text(0)?, r.get_text(1)?, r.get_text(2)?, r.get_text(3)?,
            r.get_i64(4)?, r.get_i64(5)?, r.get_opt_text(6)?, r.get_opt_text(7)?)),
    )?;
    if rows.len() > MAX_FROZEN {
        return Err(Error::Budget);
    }
    let mut locations = Vec::new();
    let mut matched = BTreeSet::new();
    let mut facts = BTreeMap::new();
    let mut generations = BTreeMap::new();
    let mut documents = BTreeSet::new();
    for (basis, mention, role, doc, published_generation, packed, by, partition) in rows {
        if !documents.contains(&doc) {
            if documents.len() == MAX_DOCUMENTS {
                return Err(Error::Budget);
            }
            if !ingest::search_document(scope.view, &doc)? {
                return Err(Error::Conflict);
            }
            generations.insert(doc.clone(), generation(scope.view, &doc)?);
            documents.insert(doc.clone());
        }
        let fact = match facts.entry(mention.clone()) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(extract::graph_mention(scope.view, &mention)?.ok_or(Error::Integrity)?)
            }
        };
        let generation = generations[&doc];
        if fact.document_id != doc {
            return Err(Error::Integrity);
        }
        if fact.retired
            || i64::from(generation) != published_generation
            || fact.revision != packed
            || by.as_deref() != Some(fact.revision_by.as_str())
        {
            return Err(Error::Conflict);
        }
        let role_value = match role.as_str() {
            "direct" => DecisionSupportRole::Direct {},
            "anchor" => DecisionSupportRole::Anchor {},
            token
                if token.len() == 64
                    && token
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) =>
            {
                DecisionSupportRole::Verified {
                    token: token.into(),
                }
            }
            _ => return Err(Error::Integrity),
        };
        let evidence = evidence(fact, generation)?;
        let slot = SupportSlot::new(&basis, &evidence, &role_value);
        let assignment = scope.replay.assignments.get(&slot);
        let from = partition.as_deref().unwrap_or(&basis);
        if scope.canonical(from)? != root {
            return Err(Error::Conflict);
        }
        let from_entity_id = from.to_owned();
        if selected.contains(mention.as_str()) {
            matched.insert(mention.clone());
        }
        locations.push((
            DecisionSupportMove {
                basis_entity_id: basis,
                role: role_value,
                evidence,
                from_entity_id,
                previous_operation_id: assignment.map(|a| a.operation_id.clone()),
            },
            assignment.map(|a| a.entity_id.as_str()) == partition.as_deref(),
        ));
    }
    if matched.len() != selected.len() {
        for mention in selected {
            load_mention(scope.view, mention)?;
        }
        return Err(Error::Conflict);
    }
    // 拆成两边以后，哪一边的证据全在等着重新解析的资料上，做完就整个失效；用户看过的名单里没有它。
    for taken in [true, false] {
        let side: BTreeSet<_> = locations
            .iter()
            .filter(|(m, _)| matched.contains(&m.evidence.mention_id) == taken)
            .map(|(m, _)| &m.evidence.document_id)
            .collect();
        let mut waiting = None;
        let mut stays = side.is_empty();
        for document in side {
            match reparse_needs(scope.view, document)? {
                Some(needs) => waiting = waiting.or(Some((document, needs))),
                None => {
                    stays = true;
                    break;
                }
            }
        }
        if let Some((document, needs)) = waiting.filter(|_| !stays) {
            return Err(Error::Unsettled {
                document: document.clone(),
                needs,
            });
        }
    }
    // 同一支持身份及角色下的多来源解释不得只拆一半；不移动同一 men_ 上其他类的支持。
    let mut picked: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (m, _) in &locations {
        if matched.contains(&m.evidence.mention_id) {
            picked
                .entry((&m.basis_entity_id, role_code(&m.role)))
                .or_insert_with(Vec::new)
                .push(&facts[&m.evidence.mention_id]);
        }
    }
    let mut moves = Vec::new();
    for (m, valid_assignment) in &locations {
        let directly = matched.contains(&m.evidence.mention_id);
        if !directly
            && !picked
                .get(&(&m.basis_entity_id, role_code(&m.role)))
                .is_some_and(|group| {
                    group
                        .iter()
                        .any(|f| source_peer(f, &facts[&m.evidence.mention_id]))
                })
        {
            continue;
        }
        if !valid_assignment {
            // 归在拆出的一方却没有自己的搬移，是跟着同格提及过来的；决定只能从签过名的地方接着搬。
            return Err(
                if m.previous_operation_id.is_none() && m.from_entity_id != m.basis_entity_id {
                    Error::FollowedEvidence
                } else {
                    Error::Conflict
                },
            );
        }
        if m.previous_operation_id.is_none() {
            let basis = original
                .iter_mut()
                .find(|i| i.id == m.basis_entity_id)
                .ok_or(Error::Integrity)?;
            let fact = &facts[&m.evidence.mention_id];
            let witness = moved_witness(basis, m, fact, |registered| {
                facts
                    .get(registered)
                    .is_some_and(|peer| source_peer(peer, fact))
            })?;
            basis.supports.extend(witness);
        }
        moves.push(m.clone());
    }
    // 见证只增不减，补完仍须在冻结上限内，否则签下去以后这一方再也冻结不了。
    if original.iter().map(|i| 1 + i.supports.len()).sum::<usize>() > MAX_FROZEN {
        return Err(Error::Budget);
    }
    if moves.is_empty() || moves.len() >= locations.len() {
        return Err(Error::Conflict);
    }
    let mut separated = BTreeSet::new();
    for (a, b) in scope.replay.separations.keys() {
        if scope.canonical(a)? == root {
            separated.insert(b.clone());
        }
        if scope.canonical(b)? == root {
            separated.insert(a.clone());
        }
    }
    let separated_from = scope.freeze(&separated)?;
    let fresh_id = allocate(wall_ms)?;
    let new_entity = DecisionIdentity {
        id: fresh_id.clone(),
        entity_type: original[0].entity_type,
        identity_kind: EntityIdentityKind::ManualPartition,
        canon_v: None,
        supports: moves
            .iter()
            .map(|m| DecisionIdentitySupport {
                role: m.role.clone(),
                evidence: m.evidence.clone(),
            })
            .collect(),
    };
    let n = moves.len();
    let mut result = Prepared::new(DecisionPayload::Split {
        original,
        separated_from,
        new_entity,
        moves,
    });
    result.basis_entity_ids = vec![root.into(), fresh_id];
    result.evidence_count = Some(n);
    for doc in documents {
        result.document(&doc)?;
    }
    Ok(result)
}

fn role_code(role: &DecisionSupportRole) -> &str {
    match role {
        DecisionSupportRole::Direct {} => "direct",
        DecisionSupportRole::Anchor {} => "anchor",
        DecisionSupportRole::Verified { token } => token,
    }
}

fn add_alias(scope: &Scope<'_>, ids: &HmacIds, id: &str, mention: &str) -> Result<Prepared> {
    let owner = scope.live(id)?;
    let fact = load_mention(scope.view, mention)?;
    if owner.entity_type.is_secret()
        || fact.entity_type != owner.entity_type
        || !independent(&fact)
        || fact.raw.trim().is_empty()
    {
        return Err(Error::Usage);
    }
    let (generation, _) = current_group(scope.view, ids, scope.replay, &fact)?;
    let evidence = evidence(&fact, generation)?;
    let alias_id = alias_id(ids, &owner.id, mention)?;
    let basis = DecisionAliasBasis::Name {
        evidence,
        provenance_id: None,
    };
    let mut frozen = scope.freeze([&owner.id])?;
    let mut result = Prepared::new(DecisionPayload::AliasAdd {
        owner: frozen.remove(0),
        alias_id: alias_id.clone(),
        basis,
    });
    result.basis_entity_ids.push(owner.id.clone());
    result.alias_id = Some(alias_id);
    result.mention_id = Some(mention.into());
    result.evidence_count = Some(1);
    result.document(&fact.document_id)?;
    Ok(result)
}

fn remove_alias(scope: &Scope<'_>, ids: &HmacIds, id: &str, alias: String) -> Result<Prepared> {
    check_id(&alias, "als_")?;
    let canonical = scope.canonical(&scope.basis(id)?.id)?;
    let (owner, origin, legacy, provenance) = scope.view.query_opt(
        "SELECT basis_entity_id,mention_id,legacy_id,provenance_id FROM ers_alias WHERE id=?1 AND deleted=0",
        &[(&alias).into()], |r| Ok((r.get_text(0)?, r.get_opt_text(1)?, r.get_opt_text(2)?, r.get_opt_text(3)?)),
    )?.ok_or(Error::NotFound)?;
    if scope.canonical(&owner)? != canonical {
        return Err(Error::NotFound);
    }
    let mut document = None;
    let basis = if let Some(override_row) = scope.replay.aliases.get(&alias) {
        if override_row.owner_entity_id != owner || !override_row.present {
            return Err(Error::Integrity);
        }
        match &override_row.basis {
            DecisionAliasBasis::Name { evidence, .. }
                if origin.as_deref() == Some(evidence.mention_id.as_str()) =>
            {
                document = Some(evidence.document_id.clone());
            }
            DecisionAliasBasis::LegacyId { legacy: basis }
                if legacy.as_deref() == Some(basis.id.as_str()) => {}
            _ => return Err(Error::Integrity),
        }
        override_row.basis.clone()
    } else if let Some(origin) = origin {
        if alias_id(ids, &owner, &origin)? != alias {
            return Err(Error::Integrity);
        }
        let fact = load_mention(scope.view, &origin)?;
        let recorded = scope
            .identity(&owner)?
            .supports
            .iter()
            .filter(|support| {
                support.evidence.mention_id == origin
                    && matches!(support.role, DecisionSupportRole::Direct {})
            })
            .max_by_key(|support| {
                (
                    &support.evidence.revision.hlc,
                    &support.evidence.revision.client_id,
                )
            })
            .ok_or(Error::Conflict)?;
        if recorded.evidence.document_id != fact.document_id {
            return Err(Error::Integrity);
        }
        document = Some(fact.document_id);
        DecisionAliasBasis::Name {
            evidence: recorded.evidence.clone(),
            provenance_id: provenance,
        }
    } else if let Some(legacy) = legacy {
        DecisionAliasBasis::LegacyId {
            legacy: scope.freeze([&legacy])?.remove(0),
        }
    } else {
        return Err(Error::Integrity);
    };
    let mut result = Prepared::new(DecisionPayload::AliasRemove {
        owner: scope.freeze([&owner])?.remove(0),
        alias_id: alias.clone(),
        basis,
    });
    result.basis_entity_ids.push(owner);
    result.alias_id = Some(alias);
    if let Some(doc) = document {
        result.document(&doc)?;
    }
    Ok(result)
}

/// 资料排着重新解析时，用户看过的名单里没有这时才做的决定，做完可能就不管用了，谁也没看过。所以和登记一样，等做完再说。
/// 看两路，和名单一致：决定写到的资料排着，一律拒绝；人的证据在排着的资料上，合并拒绝，别的决定只看名单上有没有他。
fn refuse_unlisted(scope: &Scope<'_>, prepared: &Prepared) -> Result<()> {
    let mut entities: BTreeSet<String> = prepared
        .basis_entity_ids
        .iter()
        .map(|id| scope.canonical(id).unwrap_or(id).to_owned())
        .collect();
    let mut merge = false;
    let mut written = None;
    match &prepared.payload {
        DecisionPayload::Merge { .. } => merge = true,
        // 拆出来的一方还没有编号可查，看原来那一方。
        DecisionPayload::Split { original, .. } => {
            entities = original
                .iter()
                .map(|basis| scope.canonical(&basis.id).unwrap_or(&basis.id).to_owned())
                .collect();
        }
        DecisionPayload::Confirm { .. }
        | DecisionPayload::Reject { .. }
        | DecisionPayload::CannotLink { .. } => {}
        DecisionPayload::AliasAdd { basis, .. } | DecisionPayload::AliasRemove { basis, .. } => {
            if let DecisionAliasBasis::Name { evidence, .. } = basis {
                written = Some(&evidence.document_id);
            }
        }
        DecisionPayload::SelectCandidate { interpretation, .. } => {
            written = Some(&interpretation.evidence.document_id);
        }
        // 登记自己查过；清掉选择是撤回决定。
        DecisionPayload::CreateSoft { .. } | DecisionPayload::ClearCandidateSelection { .. } => {
            return Ok(());
        }
    }
    if let Some(document) = written
        && let Some(needs) = reparse_needs(scope.view, document)?
    {
        return Err(Error::Unsettled {
            document: document.clone(),
            needs,
        });
    }
    for entity in &entities {
        let mut waiting = BTreeMap::new();
        for document in super::registered::evidence_documents(scope.view, entity)? {
            if let Some(needs) = reparse_needs(scope.view, &document)? {
                waiting.insert(document, needs);
            }
        }
        if waiting.is_empty() {
            continue;
        }
        let documents: BTreeSet<_> = waiting.keys().cloned().collect();
        let refused = if merge {
            documents.first().cloned()
        } else {
            super::registered::off_list(scope.view, entity, &documents)?
        };
        if let Some((document, needs)) =
            refused.and_then(|document| waiting.remove_entry(&document))
        {
            return Err(Error::Unsettled { document, needs });
        }
    }
    Ok(())
}

/// 验证单条入口意图，不追加决定、不更新投影、不执行事务。
pub(in crate::modules) fn prepare(
    view: &Query<'_>,
    ids: &HmacIds,
    intent: EntityIntent,
    replay: &Replay,
    wall_ms: u64,
    current: bool,
) -> Result<Prepared> {
    let scope = Scope {
        view,
        ids,
        replay,
        current,
        split_notices: RefCell::new(Vec::new()),
    };
    let mut result = prepare_intent(&scope, intent, wall_ms)?;
    refuse_unlisted(&scope, &result)?;
    result.split_notices = scope.split_notices.into_inner();
    Ok(result)
}

fn prepare_intent(scope: &Scope<'_>, intent: EntityIntent, wall_ms: u64) -> Result<Prepared> {
    let Scope {
        view, ids, replay, ..
    } = *scope;
    match intent {
        EntityIntent::Create { mention } => {
            let fact = load_mention(view, &mention)?;
            if fact.entity_type.id_scheme() != IdScheme::Random
                || fact.entity_type.phase() != OntologyPhase::M1
            {
                return Err(Error::Usage);
            }
            // 旧一代在新一代提交之前照常可用，这时登记的人会在提交时马上失效，用户看过的名单里也没有他。
            if let Some(needs) = reparse_needs(view, &fact.document_id)? {
                return Err(Error::Unsettled {
                    document: fact.document_id,
                    needs,
                });
            }
            let (generation, group) = current_group(view, ids, replay, &fact)?;
            let group_ids: BTreeSet<_> = group.iter().map(|m| &m.id).collect();
            let mut superseded = None;
            for m in &group {
                let Some(found) = replay.registrations.get(&(m.id.clone(), "direct".into())) else {
                    continue;
                };
                // 决定日志里有登记不等于它还有效：重新解析、重抽让它失去证据之后，这一处要能重新登记。
                if let Some(entity) = occupant(view, &found.entity_id, &m.id, generation)? {
                    return Err(Error::AlreadyRegistered(AlreadyRegistered {
                        entity,
                        anchored: false,
                    }));
                }
                let old = scope.identity(&found.entity_id)?;
                if matches!(recovery(view, old)?, Recovery::Reextract { .. }) {
                    superseded = Some(old.id.clone());
                }
            }
            for basis in replay.identities.values().filter(|basis| {
                matches!(
                    basis.identity_kind,
                    EntityIdentityKind::AnchoredSoft | EntityIdentityKind::RecordScoped
                ) && basis.entity_type == fact.entity_type
                    && basis.supports.iter().any(|s| {
                        matches!(s.role, DecisionSupportRole::Direct {})
                            && group_ids.contains(&s.evidence.mention_id)
                            && s.evidence.generation == generation
                            && group.iter().any(|m| same_payload(&s.evidence, m))
                    })
            }) {
                // 已退役的记录范围身份让得出这条提及：登记优先于记录角色，角色以后恢复也只发布登记的那一个。
                // 锚定身份另按标识发布，不看登记，退役后让出会在标识恢复时变成两个。
                let live = supported(view, &basis.id)?;
                if basis.identity_kind == EntityIdentityKind::AnchoredSoft || live {
                    return Err(Error::AlreadyRegistered(AlreadyRegistered {
                        entity: scope.canonical(&basis.id)?.to_owned(),
                        anchored: !live,
                    }));
                }
            }
            // 重新解析换了代次，冻结的证据对不上，但同一个身份又认回了这一处：照样算已有归属，
            // 不然登记会把合并进去的人仅有的证据接走。
            for basis in replay.identities.values().filter(|basis| {
                basis.identity_kind == EntityIdentityKind::RecordScoped
                    && basis.entity_type == fact.entity_type
            }) {
                for m in &group {
                    if let Some(entity) = occupant(view, &basis.id, &m.id, generation)? {
                        return Err(Error::AlreadyRegistered(AlreadyRegistered {
                            entity: scope.canonical(&entity)?.to_owned(),
                            anchored: false,
                        }));
                    }
                }
            }
            if group.len() > MAX_FROZEN {
                return Err(Error::Budget);
            }
            let id = allocate(wall_ms)?;
            let supports = group
                .iter()
                .map(|m| {
                    Ok(DecisionIdentitySupport {
                        role: DecisionSupportRole::Direct {},
                        evidence: evidence(m, generation)?,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            let n = supports.len();
            let entity = DecisionIdentity {
                id: id.clone(),
                entity_type: fact.entity_type,
                identity_kind: EntityIdentityKind::ManualSoft,
                canon_v: None,
                supports,
            };
            let mut result = Prepared::new(DecisionPayload::CreateSoft { entity });
            result.basis_entity_ids.push(id);
            result.mention_id = Some(mention);
            result.evidence_count = Some(n);
            result.superseded = superseded;
            result.document(&fact.document_id)?;
            Ok(result)
        }
        EntityIntent::Merge { a, b } => {
            let (a, b) = (scope.live(&a)?, scope.live(&b)?);
            let (left, right) = (scope.canonical(&a.id)?, scope.canonical(&b.id)?);
            if left == right {
                return Err(Error::AlreadyMerged);
            }
            if a.entity_type != b.entity_type {
                return Err(Error::Conflict);
            }
            let l = scope.members(left)?;
            let r = scope.members(right)?;
            let mut basis_ids: Vec<_> = l.iter().chain(&r).map(|i| i.id.clone()).collect();
            basis_ids.sort_unstable();
            let mut result = Prepared::new(DecisionPayload::Merge { left: l, right: r });
            result.basis_entity_ids = basis_ids;
            if replay.cannot_links.iter().any(|(a, b)| matches!((replay.canonical.get(a).map(String::as_str), replay.canonical.get(b).map(String::as_str)),
                (Some(x), Some(y)) if (x == left && y == right) || (x == right && y == left))) {
                result.warnings.push(EntityDecisionWarning::CannotLink);
            }
            result.class_documents(view, left)?;
            result.class_documents(view, right)?;
            Ok(result)
        }
        EntityIntent::Split { id, mentions } => split(scope, &id, mentions, wall_ms),
        EntityIntent::CannotLink { a, b } => {
            let (a, b) = (scope.live(&a)?, scope.live(&b)?);
            if a.entity_type != b.entity_type
                || scope.canonical(&a.id)? == scope.canonical(&b.id)?
            {
                return Err(Error::Conflict);
            }
            let mut frozen = scope.freeze([&a.id, &b.id])?.into_iter();
            let left = frozen.next().ok_or(Error::Integrity)?;
            let right = frozen.next().ok_or(Error::Integrity)?;
            let mut result = Prepared::new(DecisionPayload::CannotLink { left, right });
            result.basis_entity_ids = vec![a.id.clone(), b.id.clone()];
            result.basis_entity_ids.sort_unstable();
            Ok(result)
        }
        EntityIntent::Confirm { ref id } | EntityIntent::Reject { ref id } => {
            let basis = scope.live(id)?;
            let root = scope.canonical(&basis.id)?;
            let members = scope.members(root)?;
            let basis_ids = members.iter().map(|i| i.id.clone()).collect();
            let target = DecisionTarget::Entity { members };
            let payload = if matches!(intent, EntityIntent::Confirm { .. }) {
                DecisionPayload::Confirm { target }
            } else {
                DecisionPayload::Reject { target }
            };
            let mut result = Prepared::new(payload);
            result.basis_entity_ids = basis_ids;
            result.class_documents(view, root)?;
            Ok(result)
        }
        EntityIntent::AliasAdd { id, mention } => add_alias(scope, ids, &id, &mention),
        EntityIntent::AliasRemove { id, alias } => remove_alias(scope, ids, &id, alias),
        EntityIntent::SelectMention {
            mention,
            clear,
            operation,
        } => {
            if !clear && operation.is_some() {
                return Err(Error::Usage);
            }
            let (payload, document) = if clear {
                let lock = find_lock(view, replay, &mention, operation.as_deref())?
                    .ok_or(Error::Conflict)?;
                (
                    DecisionPayload::ClearCandidateSelection {
                        key: lock.key.clone(),
                        selection_id: lock.operation_id.clone(),
                    },
                    lock.key.document_id.clone(),
                )
            } else {
                let fact = load_mention(view, &mention)?;
                if fact.retired {
                    return Err(Error::MentionGone {
                        document: fact.document_id,
                    });
                }
                let generation = generation(view, &fact.document_id)?;
                let key = candidate_key(&fact);
                let interpretation = candidate(view, ids, &fact, generation)?;
                let proposed = CandidateLock {
                    key: key.clone(),
                    interpretation: interpretation.clone(),
                    operation_id: String::new(),
                    pending: false,
                };
                let rivals = replay
                    .candidate_locks
                    .values()
                    .filter(|l| l.key.document_id == fact.document_id && l.key != key);
                let mut locks = rivals.chain([&proposed]).collect::<Vec<_>>();
                retain_same_reading(view, &fact.document_id, &mut locks)?;
                let lookup = near_password_lookup(replay);
                let decisions = NearPasswordDecisions {
                    selected: near_password_selections(&locks),
                    lookup: &lookup,
                };
                let trial = manual_selections(view, ids, &fact.document_id, &locks, |locks| {
                    extract::arbitrate_document(view, &fact.document_id, ids, locks, &decisions)
                })??
                .ok_or(Error::Conflict)?;
                if !trial.winners.contains(&mention) {
                    return Err(Error::Conflict);
                }
                (
                    DecisionPayload::SelectCandidate {
                        key,
                        interpretation,
                    },
                    fact.document_id,
                )
            };
            let mut result = Prepared::new(payload);
            result.mention_id = Some(mention);
            result.evidence_count = (!clear).then_some(1);
            result.document(&document)?;
            Ok(result)
        }
    }
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ontology::EntityType;
    use serde_json::json;

    use super::*;
    use crate::modules::ingest::test_support::{TestProject, ids_of};

    const MENTION: &str = "men_00000000000000000000000000000001";
    const BLOCK: &str = "blk_00000000000000000000000000000002";
    const FIRST: &str = "0190aaaa-0000-7000-8000-000000000003";
    const SECOND: &str = "0190aaaa-0000-7000-8000-000000000004";

    fn lock(document: &str, operation: &str, slot: CandidateSelectionSlot) -> CandidateLock {
        CandidateLock {
            key: CandidateSelectionKey {
                document_id: document.into(),
                block_id: BLOCK.into(),
                span: Span { start: 3, end: 8 },
                slot,
            },
            interpretation: CandidateInterpretation {
                entity_type: EntityType::Ip,
                role: DecisionSupportRole::Direct {},
                identity: CandidateIdentityBasis::Deterministic {
                    entity_id: "ent_00000000000000000000000000000005".into(),
                },
                parts: vec![],
                evidence: DecisionEvidenceRef {
                    mention_id: MENTION.into(),
                    document_id: document.into(),
                    generation: 1,
                    revision: DecisionRevision {
                        hlc: Hlc {
                            wall_ms: 123,
                            counter: 0,
                        },
                        client_id: FIRST.into(),
                    },
                },
                binding_token: None,
                parents: vec![],
            },
            operation_id: operation.into(),
            pending: true,
        }
    }

    #[test]
    fn ext_012_pending_independent_slots_remain_distinct_and_clearable_without_a_live_mention() {
        let p = TestProject::new();
        let doc = p
            .env
            .engine()
            .run_command("note.add", json!({"text":"人工选择占位", "no_parse":true}))
            .unwrap()
            .data["document_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let ids = ids_of(&p.session);
        let token = "a".repeat(64);
        let first = lock(&doc, FIRST, CandidateSelectionSlot::Default {});
        let second = lock(
            &doc,
            SECOND,
            CandidateSelectionSlot::Verified {
                token: token.clone(),
            },
        );
        let mut replay = Replay::default();
        for l in [first, second] {
            replay
                .candidate_locks
                .insert(replay::CandidateKey::new(&l.key), l);
        }
        p.session.db.read(|view| {
            assert!(matches!(selection(view, &ids, &replay, MENTION, None), Err(Error::AmbiguousSelection)));
            let pending = selection(view, &ids, &replay, MENTION, Some(SECOND)).unwrap();
            assert_eq!(pending.state, EntitySelectionState::Pending);
            assert_eq!(pending.operation_id.as_deref(), Some(SECOND));
            with_manual_selections(view, &ids, &replay, &doc, |locks, _decisions| {
                assert_eq!(locks.len(), 2);
                let key = SelectionKey { location: location(BLOCK, Span { start: 3, end: 8 }), slot: Slot::Verified(&token) };
                assert_eq!(locks[&key].identity, Identity::Unsupported);
            }).unwrap();
            let result = prepare(view, &ids, EntityIntent::SelectMention { mention: MENTION.into(), clear: true, operation: Some(SECOND.into()) }, &replay, 123, false).unwrap();
            assert!(matches!(result.payload,
                DecisionPayload::ClearCandidateSelection { key: CandidateSelectionKey { slot: CandidateSelectionSlot::Verified { token: saved }, .. }, selection_id }
                if saved == token && selection_id == SECOND));
            assert_eq!(result.affected_documents, BTreeSet::from([doc.clone()]));
            Ok(())
        }).unwrap();
    }

    #[derive(Default)]
    pub(super) struct OldNearPasswordDecisions {
        pub(super) selected: NearPasswordSelections,
        pub(super) protected: NearPasswordSelections,
        pub(super) rejected: NearPasswordSelections,
    }

    // 逐条扫描的旧写法，用于对照成员计数。
    pub(super) fn near_password_decisions_per_mention(
        view: &Query<'_>,
        ids: &HmacIds,
        replay: &Replay,
        document: &str,
        locks: &[&CandidateLock],
    ) -> Result<OldNearPasswordDecisions> {
        let mut decisions = OldNearPasswordDecisions::default();
        for lock in locks {
            decisions.selected.insert((
                lock.key.block_id.clone(),
                u64::from(lock.key.span.start),
                u64::from(lock.key.span.end),
                lock.interpretation.entity_type,
            ));
        }
        for mention in extract::graph_mentions(view, document, MAX_MENTIONS + 1)? {
            let Some(canon) =
                mention
                    .canon_v
                    .zip(mention.normalized.as_deref())
                    .and_then(|(version, value)| {
                        ids.entity_id(mention.entity_type, version, value).ok()
                    })
            else {
                continue;
            };
            let assignment = replay.assignments.get(&SupportSlot {
                basis_entity_id: canon.clone(),
                mention_id: mention.id.clone(),
                role: "direct".to_owned(),
            });
            let assigned = assignment.map(|item| item.entity_id.as_str());
            let current = assigned
                .and_then(|id| replay.canonical.get(id))
                .or_else(|| replay.canonical.get(&canon))
                .unwrap_or(&canon);
            let split_out = assigned.is_some_and(|id| id != canon);
            let merged_members = replay
                .canonical
                .values()
                .filter(|id| id.as_str() == current.as_str())
                .count();
            if replay.entity_states.get(current) == Some(&Status::Rejected) {
                decisions.rejected.insert((
                    mention.block_id.clone(),
                    u64::from(mention.span.start),
                    u64::from(mention.span.end),
                    mention.entity_type,
                ));
            }
            let protected = replay.entity_states.get(current) == Some(&Status::Confirmed)
                || (!replay.entity_states.contains_key(current)
                    && (split_out || merged_members > 1));
            if protected {
                decisions.protected.insert((
                    mention.block_id,
                    u64::from(mention.span.start),
                    u64::from(mention.span.end),
                    mention.entity_type,
                ));
            }
        }
        Ok(decisions)
    }

    fn decision_command(
        engine: &crate::Engine,
        name: &str,
        args: serde_json::Value,
    ) -> serde_json::Value {
        let reply = crate::commands::with_test_read_budget(None, || engine.run_command(name, args))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(reply.error.is_none(), "{name}: {:?}", reply.error);
        reply.data
    }

    fn ip_decision_fixture(
        project: &TestProject,
        addresses: &[&str],
    ) -> (crate::Engine, String, Vec<GraphMention>) {
        let engine = project.env.engine();
        let note = decision_command(
            &engine,
            "note.add",
            json!({"text":"实体决定夹具", "no_parse":true}),
        );
        let doc = note["document_id"].as_str().expect("资料编号").to_owned();
        let lines = addresses
            .iter()
            .map(|ip| format!("IP 地址 {ip}"))
            .collect::<Vec<_>>();
        crate::modules::graph::stage_paragraphs(
            &project.session,
            &doc,
            1,
            false,
            &lines.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(120), || {
            decision_command(
                &engine,
                "pipeline.run",
                json!({"segment":["extract","graph"]}),
            );
        });
        let mentions = project
            .session
            .db
            .read(|view| extract::graph_mentions(view, &doc, MAX_MENTIONS + 1))
            .expect("读取决定夹具提及");
        assert_eq!(mentions.len(), addresses.len());
        (engine, doc, mentions)
    }

    fn decision_location(mention: &GraphMention) -> (String, u64, u64, EntityType) {
        (
            mention.block_id.clone(),
            u64::from(mention.span.start),
            u64::from(mention.span.end),
            mention.entity_type,
        )
    }

    #[test]
    fn ext_012_near_password_merge_counts_match_per_mention_scan() {
        use crate::infra::db::{OpSpec, SqlError};
        use clairmap_contracts::audit::AuditAction;

        let project = TestProject::new();
        let addresses = (1..=10)
            .map(|index| format!("198.51.100.{index}"))
            .collect::<Vec<_>>();
        let (engine, doc, mentions) = ip_decision_fixture(
            &project,
            &addresses.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        let (_, signer, _) = project.env.open_parts();
        let ids = ids_of(&project.session);
        let mentions = addresses
            .iter()
            .map(|ip| {
                mentions
                    .iter()
                    .find(|mention| mention.normalized.as_ref() == Some(ip))
                    .expect("IP 提及")
            })
            .collect::<Vec<_>>();
        let entity = mentions
            .iter()
            .map(|mention| {
                ids.entity_id(
                    mention.entity_type,
                    mention.canon_v.unwrap(),
                    mention.normalized.as_deref().unwrap(),
                )
                .expect("实体编号")
            })
            .collect::<Vec<_>>();

        let merged = decision_command(
            &engine,
            "entity.merge",
            json!({"a":entity[0], "b":entity[1]}),
        );
        decision_command(
            &engine,
            "entity.cannot-link",
            json!({"a":entity[2], "b":entity[3]}),
        );
        // 命令入口的人工合并会越过不能关联。用同一个签名决定入口写入一条会被挡住的规则合并。
        let blocked = project
            .session
            .db
            .write(
                OpSpec::new(AuditAction::EntityDecision, project.session.via),
                |tx| {
                    let replay =
                        load_replay(&tx.query_view(), &project.project_id, &signer, &[]).unwrap();
                    let payload = DecisionPayload::Merge {
                        left: vec![replay.identities[&entity[2]].clone()],
                        right: vec![replay.identities[&entity[3]].clone()],
                    };
                    let signed =
                        decision::append_local(tx, &signer, Source::Rule, payload).unwrap();
                    Ok::<_, SqlError>(signed.envelope().id.clone())
                },
            )
            .unwrap();

        let second_merge = decision_command(
            &engine,
            "entity.merge",
            json!({"a":entity[4], "b":entity[5]}),
        );
        let (kept, moved) = if entity[4] < entity[5] {
            (4, 5)
        } else {
            (5, 4)
        };
        assert_eq!(second_merge["canonical_entity_ids"][0], entity[kept]);
        let split = decision_command(
            &engine,
            "entity.split",
            json!({
                "id": entity[kept], "mention": [mentions[moved].id]
            }),
        );
        decision_command(&engine, "entity.confirm", json!({"id":entity[6]}));
        decision_command(&engine, "entity.reject", json!({"id":entity[7]}));
        let alias = decision_command(
            &engine,
            "entity.alias-add",
            json!({
                "id":entity[8], "mention":mentions[9].id
            }),
        );

        project
            .session
            .db
            .read(|view| {
                let replay = load_replay(view, &project.project_id, &signer, &[]).unwrap();
                assert_eq!(
                    replay.outcomes[merged["operation_id"].as_str().unwrap()],
                    replay::Outcome::Applied
                );
                assert_eq!(replay.outcomes[&blocked], replay::Outcome::Blocked);
                assert_eq!(replay.canonical[&entity[2]], entity[2]);
                assert_eq!(replay.canonical[&entity[3]], entity[3]);
                let split_owner = split["basis_entity_ids"][1].as_str().unwrap();
                assert_eq!(
                    replay.assignments[&SupportSlot {
                        basis_entity_id: entity[moved].clone(),
                        mention_id: mentions[moved].id.clone(),
                        role: "direct".into(),
                    }]
                        .entity_id,
                    split_owner
                );
                assert_ne!(
                    replay.canonical[split_owner],
                    replay.canonical[&entity[kept]]
                );
                assert!(replay.aliases[alias["alias_id"].as_str().unwrap()].present);
                assert!(!replay.entity_states.contains_key(&entity[8]));

                let expected =
                    near_password_decisions_per_mention(view, &ids, &replay, &doc, &[]).unwrap();
                let lookup = near_password_lookup(&replay);
                let mut actual = OldNearPasswordDecisions::default();
                for row in &mentions {
                    let (version, value) = row.canon_v.zip(row.normalized.as_deref()).unwrap();
                    let id = ids.entity_id(row.entity_type, version, value).unwrap();
                    match lookup(&id, &row.id) {
                        NearPasswordDecision::Protected => {
                            actual.protected.insert(decision_location(row));
                        }
                        NearPasswordDecision::Rejected => {
                            actual.rejected.insert(decision_location(row));
                        }
                        NearPasswordDecision::None => {}
                    }
                }
                assert_eq!(actual.protected, expected.protected);
                assert_eq!(actual.rejected, expected.rejected);
                assert_eq!(
                    actual.protected,
                    [0, 1, 4, 5, 6]
                        .map(|index| decision_location(mentions[index]))
                        .into()
                );
                assert_eq!(actual.rejected, [decision_location(mentions[7])].into());
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn ext_012_selection_without_entity_decisions_keeps_arbitration() {
        let project = TestProject::new();
        let (engine, doc, mentions) = ip_decision_fixture(&project, &["198.51.100.41"]);
        let mention = &mentions[0];
        decision_command(
            &engine,
            "entity.select-mention",
            json!({"mention":mention.id}),
        );
        let (_, signer, _) = project.env.open_parts();
        let ids = ids_of(&project.session);

        project
            .session
            .db
            .read(|view| {
                let replay = load_replay(view, &project.project_id, &signer, &[]).unwrap();
                assert!(replay.canonical.is_empty());
                assert!(replay.assignments.is_empty());
                assert!(replay.entity_states.is_empty());
                assert_eq!(replay.candidate_locks.len(), 1);
                let selected_only = NearPasswordDecisions {
                    selected: [decision_location(mention)].into(),
                    ..Default::default()
                };
                with_manual_selections(view, &ids, &replay, &doc, |locks, actual| {
                    assert_eq!(locks.len(), 1);
                    assert_eq!(actual.selected, selected_only.selected);
                    let id = ids
                        .entity_id(
                            mention.entity_type,
                            mention.canon_v.unwrap(),
                            mention.normalized.as_deref().unwrap(),
                        )
                        .unwrap();
                    assert_eq!(
                        (actual.lookup)(&id, &mention.id),
                        NearPasswordDecision::None
                    );
                    let snapshot = extract::arbitrate_document(view, &doc, &ids, locks, actual)
                        .unwrap()
                        .unwrap();
                    let selected_snapshot =
                        extract::arbitrate_document(view, &doc, &ids, locks, &selected_only)
                            .unwrap()
                            .unwrap();
                    assert!(snapshot == selected_snapshot, "只含选定时完整仲裁结论相同");
                    assert_eq!(
                        snapshot.winners.as_slice(),
                        std::slice::from_ref(&mention.id)
                    );
                })
                .unwrap();
                Ok(())
            })
            .unwrap();
    }
}

#[cfg(test)]
#[path = "manual_arbitration_tests.rs"]
mod arbitration_tests;
