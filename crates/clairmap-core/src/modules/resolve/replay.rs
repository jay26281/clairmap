//! D151 全量参考重放。S 事实与已验签 O 决定是唯一输入，不读 D 投影、上次胜负或到达顺序。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::common::Hlc;
use clairmap_contracts::entity::{
    CandidateInterpretation, CandidateSelectionKey, CandidateSelectionSlot, DecisionAliasBasis,
    DecisionEnvelope, DecisionEvidenceRef, DecisionIdentity, DecisionIdentitySupport,
    DecisionPayload, DecisionSupportMove, DecisionSupportRole, DecisionTarget, EntityIdentityKind,
};
use clairmap_contracts::ontology::{EntityType, Source, Status};

use super::decision::{VerifiedDecision, validate_evidence, validate_identity};

pub(in crate::modules) struct ReplayInput<'a> {
    /// 从 S 事实或可验证的身份记录得到的基础身份，不能使用 D 投影。
    pub(in crate::modules) identities: &'a [DecisionIdentity],
    /// 已核对 S 提及及其提交修订的引用（可以是可信 O 见证引用到的旧修订）；解析代次单独保留，不冒充载荷修订。
    pub(in crate::modules) evidence: &'a [DecisionEvidenceRef],
    pub(in crate::modules) relations: &'a BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::modules) enum ReplayError {
    Integrity,
    Dependency,
    Budget,
}

impl std::fmt::Display for ReplayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Integrity => "决定或事实的见证互相矛盾",
            Self::Dependency => "决定依赖无效",
            Self::Budget => "决定重放超出预算",
        })
    }
}

impl std::error::Error for ReplayError {}

type Result<T> = std::result::Result<T, ReplayError>;

type Pair = (String, String);

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::modules) struct SupportSlot {
    pub(in crate::modules) basis_entity_id: String,
    pub(in crate::modules) mention_id: String,
    pub(in crate::modules) role: String,
}

impl SupportSlot {
    pub(in crate::modules) fn new(
        basis: &str,
        evidence: &DecisionEvidenceRef,
        role: &DecisionSupportRole,
    ) -> Self {
        Self {
            basis_entity_id: basis.to_owned(),
            mention_id: evidence.mention_id.clone(),
            role: role_code(role).to_owned(),
        }
    }

    pub(super) fn moved(m: &DecisionSupportMove) -> Self {
        Self::new(&m.basis_entity_id, &m.evidence, &m.role)
    }
}

fn role_code(role: &DecisionSupportRole) -> &str {
    match role {
        DecisionSupportRole::Direct {} => "direct",
        DecisionSupportRole::Anchor {} => "anchor",
        DecisionSupportRole::Verified { token } => token,
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::modules) struct Assignment {
    pub(in crate::modules) entity_id: String,
    pub(in crate::modules) operation_id: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::modules) struct AliasOverride {
    pub(in crate::modules) owner_entity_id: String,
    pub(in crate::modules) basis: DecisionAliasBasis,
    pub(in crate::modules) present: bool,
    pub(in crate::modules) operation_id: String,
    pub(in crate::modules) source: Source,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::modules) struct CandidateKey {
    document_id: String,
    block_id: String,
    start: u32,
    end: u32,
    slot: String,
}

impl CandidateKey {
    pub(in crate::modules) fn new(key: &CandidateSelectionKey) -> Self {
        Self {
            document_id: key.document_id.clone(),
            block_id: key.block_id.clone(),
            start: key.span.start,
            end: key.span.end,
            slot: match &key.slot {
                CandidateSelectionSlot::Default {} => String::new(),
                CandidateSelectionSlot::Verified { token } => token.clone(),
            },
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::modules) struct CandidateLock {
    pub(in crate::modules) key: CandidateSelectionKey,
    pub(in crate::modules) interpretation: CandidateInterpretation,
    pub(in crate::modules) operation_id: String,
    /// 原始提及还不可定位；先保留锁，不能把它当成一条已验证的活跃解释。
    pub(in crate::modules) pending: bool,
}

impl CandidateLock {
    /// `live` 应先经 D148 的资格、父链与绑定校验；此处比的是解释，而非当前分数或提及 ID。
    /// 显式 canon 迁移的等价依据由调用方先核对；这里不猜测身份或自动接受同类型的新值。
    pub(in crate::modules) fn matches(
        &self,
        key: &CandidateSelectionKey,
        live: &CandidateInterpretation,
    ) -> bool {
        let frozen = &self.interpretation;
        self.key == *key
            && live.entity_type == frozen.entity_type
            && live.role == frozen.role
            && live.identity == frozen.identity
            && live.parts == frozen.parts
            && live.binding_token == frozen.binding_token
            && live.parents == frozen.parents
            && live.evidence.document_id == frozen.evidence.document_id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::modules) enum Outcome {
    Applied,
    Pending,
    Superseded,
    Blocked,
    /// 引用都认得，但要等用户点，先不生效。
    Held,
}

/// 待定拆分引用的资料与当时划入的槽。
#[derive(Default, PartialEq, Eq)]
pub(super) struct PendingSplit {
    pub(super) slots: Vec<SupportSlot>,
    pub(super) received: BTreeSet<String>,
    pub(super) others: BTreeSet<String>,
}

#[derive(Default, PartialEq, Eq)]
pub(in crate::modules) struct Replay {
    pub(in crate::modules) identities: BTreeMap<String, DecisionIdentity>,
    /// 可独立定位的 O 见证与出生身份，不含只有 S 当前输入的身份。
    pub(in crate::modules) witnessed: BTreeSet<String>,
    pub(in crate::modules) canonical: BTreeMap<String, String>,
    pub(in crate::modules) assignments: BTreeMap<SupportSlot, Assignment>,
    /// 胜支上每个分区曾接收的支持槽，含仍在这个分区和后来搬出的槽。
    pub(super) partition_slots: BTreeMap<String, Vec<SupportSlot>>,
    /// 已验签拆分涉及的编号及其已生效的搬移数，仅用于命令入口复核。
    pub(super) split_history: BTreeMap<String, usize>,
    /// 还不能生效的拆分，按它新生成的编号登记。只供提示说明原因：重放结束后才填，
    /// 不进签名、不落库，也不影响归属和重放结果。
    pub(super) pending_splits: BTreeMap<String, PendingSplit>,
    /// CreateSoft 决定登记的出生槽，保留已失效的槽供复核。
    pub(super) manual_birth_slots: BTreeMap<String, Vec<SupportSlot>>,
    pub(in crate::modules) registrations: BTreeMap<(String, String), Assignment>,
    pub(in crate::modules) entity_states: BTreeMap<String, Status>,
    pub(in crate::modules) relation_states: BTreeMap<String, Status>,
    pub(in crate::modules) aliases: BTreeMap<String, AliasOverride>,
    pub(in crate::modules) candidate_locks: BTreeMap<CandidateKey, CandidateLock>,
    /// 未被成功人工合并解除的约束，值为分隔的操作 ID。
    pub(in crate::modules) separations: BTreeMap<Pair, String>,
    pub(in crate::modules) cannot_links: BTreeSet<Pair>,
    /// 即使人工 merge 被允许，也保留涉及既知 cannot-link 的提示。
    pub(in crate::modules) cannot_link_warnings: BTreeSet<String>,
    pub(in crate::modules) outcomes: BTreeMap<String, Outcome>,
}

/// 本机预算控制。不产出半个结果，也不影响 O 决定并集。
struct Work(usize);
impl Work {
    fn add(&mut self, n: usize) -> Result<()> {
        self.0 = self.0.checked_sub(n).ok_or(ReplayError::Budget)?;
        Ok(())
    }
}

pub(super) fn automatic(i: &DecisionIdentity) -> bool {
    matches!(
        i.identity_kind,
        EntityIdentityKind::AnchoredSoft
            | EntityIdentityKind::Deterministic
            | EntityIdentityKind::RecordScoped
    )
}

pub(super) fn order(e: &DecisionEnvelope) -> (bool, Hlc, &str, &str) {
    (e.source == Source::Human, e.hlc, &e.client_id, &e.id)
}

fn same_identity(a: &DecisionIdentity, b: &DecisionIdentity) -> bool {
    a.id == b.id
        && a.entity_type == b.entity_type
        && a.identity_kind == b.identity_kind
        && a.canon_v == b.canon_v
}

pub(super) fn identity_refs(p: &DecisionPayload) -> Vec<&DecisionIdentity> {
    match p {
        DecisionPayload::CreateSoft { .. } => vec![],
        DecisionPayload::Merge { left, right } => left.iter().chain(right).collect(),
        DecisionPayload::Split {
            original,
            separated_from,
            ..
        } => original.iter().chain(separated_from).collect(),
        DecisionPayload::CannotLink { left, right } => vec![left, right],
        DecisionPayload::Confirm { target } | DecisionPayload::Reject { target } => match target {
            DecisionTarget::Entity { members } => members.iter().collect(),
            DecisionTarget::Relation { .. } => vec![],
        },
        DecisionPayload::AliasAdd { owner, basis, .. }
        | DecisionPayload::AliasRemove { owner, basis, .. } => match basis {
            DecisionAliasBasis::Name { .. } => vec![owner],
            DecisionAliasBasis::LegacyId { legacy } => vec![owner, legacy],
        },
        DecisionPayload::SelectCandidate { .. }
        | DecisionPayload::ClearCandidateSelection { .. } => vec![],
    }
}

pub(super) fn birth(p: &DecisionPayload) -> Option<&DecisionIdentity> {
    match p {
        DecisionPayload::CreateSoft { entity } => Some(entity),
        DecisionPayload::Split { new_entity, .. } => Some(new_entity),
        _ => None,
    }
}

type EvidenceKey<'a> = (&'a str, Hlc, &'a str);
type ClaimKey<'a> = (EvidenceKey<'a>, &'a str, EntityType, bool, Option<u32>);
type WitnessOrder<'a> = (&'a str, &'a str, Hlc, &'a str, u32);

fn evidence_key(e: &DecisionEvidenceRef) -> EvidenceKey<'_> {
    (&e.mention_id, e.revision.hlc, &e.revision.client_id)
}

#[derive(Default)]
struct Facts<'a> {
    locations: BTreeMap<&'a str, &'a str>,
    admitted: BTreeSet<EvidenceKey<'a>>,
    declared_locations: BTreeMap<&'a str, &'a str>,
    /// 单一修订的同种解释不能同时声明两个基础身份；不同角色或规范化版本可以。
    claims: BTreeMap<ClaimKey<'a>, &'a str>,
    descriptions: BTreeMap<&'a str, &'a DecisionIdentity>,
    witnesses: BTreeMap<&'a str, BTreeMap<WitnessOrder<'a>, &'a DecisionIdentitySupport>>,
}

impl<'a> Facts<'a> {
    fn record_locator(&mut self, evidence: &'a DecisionEvidenceRef) -> Result<()> {
        validate_evidence(evidence).map_err(|_| ReplayError::Integrity)?;
        if self
            .locations
            .insert(&evidence.mention_id, &evidence.document_id)
            .is_some_and(|doc| doc != evidence.document_id)
        {
            return Err(ReplayError::Integrity);
        }
        self.admitted.insert(evidence_key(evidence));
        self.record_revision(evidence)?;
        Ok(())
    }

    fn record_revision(&mut self, e: &'a DecisionEvidenceRef) -> Result<bool> {
        // 解析重跑可不修改提及载荷，因而相同载荷修订可能用于不同解析代次；但文档归属不变。
        if self
            .declared_locations
            .insert(&e.mention_id, &e.document_id)
            .is_some_and(|doc| doc != e.document_id)
        {
            return Err(ReplayError::Integrity);
        }
        self.knows(e)
    }

    fn knows(&self, e: &DecisionEvidenceRef) -> Result<bool> {
        match self.locations.get(e.mention_id.as_str()) {
            Some(&document) if document == e.document_id => {
                Ok(self.admitted.contains(&evidence_key(e)))
            }
            Some(_) => Err(ReplayError::Integrity),
            None => Ok(false),
        }
    }

    fn describe(&mut self, i: &'a DecisionIdentity) -> Result<()> {
        if self
            .descriptions
            .insert(&i.id, i)
            .is_some_and(|old| !same_identity(old, i))
        {
            return Err(ReplayError::Integrity);
        }
        Ok(())
    }

    fn claim(&mut self, i: &'a DecisionIdentity, s: &'a DecisionIdentitySupport) -> Result<bool> {
        let e = &s.evidence;
        let known = self.record_revision(e)?;
        if automatic(i) {
            let key = (
                evidence_key(e),
                role_code(&s.role),
                i.entity_type,
                i.identity_kind == EntityIdentityKind::AnchoredSoft,
                i.canon_v,
            );
            if self
                .claims
                .insert(key, &i.id)
                .is_some_and(|old| old != i.id)
            {
                return Err(ReplayError::Integrity);
            }
        }
        Ok(known)
    }

    fn add_witness(&mut self, i: &'a DecisionIdentity, s: &'a DecisionIdentitySupport) {
        let e = &s.evidence;
        self.witnesses.entry(&i.id).or_default().insert(
            (
                &e.mention_id,
                role_code(&s.role),
                e.revision.hlc,
                &e.revision.client_id,
                e.generation,
            ),
            s,
        );
    }

    fn identity_witness(&mut self, i: &'a DecisionIdentity) -> Result<()> {
        self.describe(i)?;
        for s in &i.supports {
            if self.claim(i, s)? && automatic(i) {
                self.add_witness(i, s);
            }
        }
        Ok(())
    }

    fn materialize(&self, id: &str) -> Result<DecisionIdentity> {
        let mut i = (*self.descriptions.get(id).ok_or(ReplayError::Integrity)?).clone();
        i.supports = self
            .witnesses
            .get(id)
            .into_iter()
            .flat_map(|s| s.values().copied())
            .cloned()
            .collect();
        Ok(i)
    }
}

fn sorted(decisions: &[VerifiedDecision]) -> Result<Vec<&DecisionEnvelope>> {
    let mut ids = BTreeMap::new();
    let mut seqs = BTreeMap::new();
    let mut project = None;
    for e in decisions.iter().map(VerifiedDecision::envelope) {
        if project
            .replace(e.project_id.as_str())
            .is_some_and(|id| id != e.project_id)
        {
            return Err(ReplayError::Integrity);
        }
        if ids.insert(e.id.as_str(), e).is_some_and(|old| old != e)
            || seqs
                .insert((e.client_id.as_str(), e.seq), e.id.as_str())
                .is_some_and(|id| id != e.id)
        {
            return Err(ReplayError::Integrity);
        }
    }
    let mut ordered: Vec<_> = ids.into_values().collect();
    ordered.sort_unstable_by_key(|&e| order(e));
    Ok(ordered)
}

/// 对同一组 S/O 输入，从零重建等价类、支持寄存器、历史解释与人工状态。
pub(in crate::modules) fn replay(
    input: ReplayInput<'_>,
    decisions: &[VerifiedDecision],
) -> Result<Replay> {
    replay_held(input, decisions, &BTreeSet::new())
}

/// `held` 里的合并、确认、驳回不起作用。`held` 里的拆分不搬证据，也不分隔；
/// 它发出的编号仍认得，以它为前序的拆分改接到它自己的前序上。
pub(super) fn replay_held(
    input: ReplayInput<'_>,
    decisions: &[VerifiedDecision],
    held: &BTreeSet<String>,
) -> Result<Replay> {
    let mut work = Work(8_000_000);
    work.add(decisions.len())?;
    work.add(input.evidence.len())?;
    work.add(input.identities.len())?;
    let ordered = sorted(decisions)?;
    let mut calculator = Calculator::new(input, &ordered, work)?;
    calculator.held = ordered
        .iter()
        .enumerate()
        .filter_map(|(rank, e)| held.contains(&e.id).then_some(rank))
        .collect();
    calculator.run(&ordered)
}

struct Calculator<'a> {
    facts: Facts<'a>,
    /// rank 是升序全序的下标，不是到达顺序。用于比较时间键及显式依赖。
    operations: BTreeMap<&'a str, (usize, &'a DecisionPayload)>,
    births: BTreeMap<&'a str, usize>,
    ready: BTreeSet<usize>,
    held: BTreeSet<usize>,
    automatic_ids: BTreeSet<&'a str>,
    relations: &'a BTreeSet<String>,
    result: Replay,
    work: Work,
}

impl<'a> Calculator<'a> {
    fn new(
        input: ReplayInput<'a>,
        ordered: &[&'a DecisionEnvelope],
        mut work: Work,
    ) -> Result<Self> {
        let mut facts = Facts::default();
        let mut automatic_ids = BTreeSet::new();
        for evidence in input.evidence {
            facts.record_locator(evidence)?;
        }
        for i in input.identities {
            validate_identity(i).map_err(|_| ReplayError::Integrity)?;
            // 手工身份的唯一来源是 O 出生记录，不接受缓存来的身份或间接支持。
            if !automatic(i) || i.supports.is_empty() {
                return Err(ReplayError::Integrity);
            }
            work.add(i.supports.len())?;
            for support in &i.supports {
                facts.record_locator(&support.evidence)?;
            }
        }
        for i in input.identities {
            facts.identity_witness(i)?;
            automatic_ids.insert(i.id.as_str());
        }
        let mut witnessed = BTreeSet::new();
        let mut births = BTreeMap::new();
        let mut operations = BTreeMap::new();
        for (rank, e) in ordered.iter().enumerate() {
            let p = &e.payload;
            operations.insert(e.id.as_str(), (rank, p));
            if let Some(i) = birth(p) {
                if births.insert(i.id.as_str(), rank).is_some() {
                    return Err(ReplayError::Integrity);
                }
                work.add(i.supports.len())?;
                facts.identity_witness(i)?;
            }
            for i in identity_refs(p) {
                work.add(1 + i.supports.len())?;
                facts.identity_witness(i)?;
                if automatic(i)
                    && i.supports
                        .iter()
                        .any(|s| facts.admitted.contains(&evidence_key(&s.evidence)))
                {
                    witnessed.insert(i.id.clone());
                }
            }
            match p {
                DecisionPayload::AliasAdd {
                    basis: DecisionAliasBasis::Name { evidence, .. },
                    ..
                }
                | DecisionPayload::AliasRemove {
                    basis: DecisionAliasBasis::Name { evidence, .. },
                    ..
                }
                | DecisionPayload::SelectCandidate {
                    interpretation: CandidateInterpretation { evidence, .. },
                    ..
                } => {
                    facts.record_revision(evidence)?;
                }
                DecisionPayload::Split { moves, .. } => {
                    work.add(moves.len())?;
                    for m in moves {
                        facts.record_revision(&m.evidence)?;
                    }
                }
                _ => {}
            }
        }
        automatic_ids.extend(facts.witnesses.keys().copied());
        Ok(Self {
            facts,
            operations,
            births,
            ready: BTreeSet::new(),
            held: BTreeSet::new(),
            automatic_ids,
            relations: input.relations,
            result: Replay {
                witnessed,
                ..Replay::default()
            },
            work,
        })
    }

    fn known_identity(&self, r: &DecisionIdentity, birth_check: Option<usize>) -> Result<bool> {
        let mut known = if automatic(r) {
            self.automatic_ids.contains(r.id.as_str())
        } else if let Some(&birth) = self.births.get(r.id.as_str()) {
            if birth_check.is_some_and(|rank| birth >= rank) {
                return Err(ReplayError::Dependency);
            }
            self.ready.contains(&birth)
        } else {
            false
        };
        for s in &r.supports {
            known &= self.facts.knows(&s.evidence)?;
        }
        Ok(known)
    }

    fn validate_operations(&mut self, ordered: &[&'a DecisionEnvelope]) -> Result<()> {
        let rows = || ordered.iter().copied().enumerate();
        // 手工出生先定是否可验证。自动合并/确认可引用已出生手工身份，不受全序的人工优先位倒置。
        for (rank, e) in rows()
            .filter(|(_, e)| birth(&e.payload).is_some())
            .chain(rows().filter(|(_, e)| birth(&e.payload).is_none()))
        {
            let p = &e.payload;
            let birth_check = birth(p).map(|_| rank);
            let mut known = true;
            for i in identity_refs(p) {
                known &= self.known_identity(i, birth_check)?;
            }
            match p {
                DecisionPayload::CreateSoft { entity } => {
                    for s in &entity.supports {
                        known &= self.facts.knows(&s.evidence)?;
                    }
                }
                DecisionPayload::Split {
                    original,
                    new_entity,
                    moves,
                    ..
                } => {
                    known &= self.validate_split(rank, original, new_entity, moves)?;
                }
                DecisionPayload::Confirm {
                    target: DecisionTarget::Relation { relation_id },
                }
                | DecisionPayload::Reject {
                    target: DecisionTarget::Relation { relation_id },
                } => {
                    known &= self.relations.contains(relation_id);
                }
                DecisionPayload::AliasAdd {
                    basis: DecisionAliasBasis::Name { evidence, .. },
                    ..
                }
                | DecisionPayload::AliasRemove {
                    basis: DecisionAliasBasis::Name { evidence, .. },
                    ..
                }
                | DecisionPayload::SelectCandidate {
                    interpretation: CandidateInterpretation { evidence, .. },
                    ..
                } => {
                    known &= self.facts.knows(evidence)?;
                }
                DecisionPayload::ClearCandidateSelection { key, selection_id } => {
                    known &= match self.operations.get(selection_id.as_str()).copied() {
                        Some((prev, DecisionPayload::SelectCandidate { key: old_key, .. }))
                            if prev < rank && key == old_key =>
                        {
                            true
                        }
                        Some(_) => return Err(ReplayError::Dependency),
                        None => false,
                    };
                }
                _ => {}
            }
            if !known {
                self.result.outcomes.insert(e.id.clone(), Outcome::Pending);
                continue;
            }
            // 出生仍要登记，后面的记录写着这个编号。
            if self.held.contains(&rank) {
                self.result.outcomes.insert(e.id.clone(), Outcome::Held);
            }
            if birth(p).is_some() || !self.held.contains(&rank) {
                self.ready.insert(rank);
            }
            if let Some(i) = birth(p) {
                for s in &i.supports {
                    self.facts.add_witness(i, s);
                }
            }
            // 非出生操作也可见证已经独立确认过的人工身份的历史支持，但不能凭它凭空创建身份。
            for i in identity_refs(p).into_iter().filter(|i| !automatic(i)) {
                for s in &i.supports {
                    self.facts.add_witness(i, s);
                }
            }
        }
        Ok(())
    }

    fn validate_split(
        &mut self,
        rank: usize,
        original: &[DecisionIdentity],
        new: &'a DecisionIdentity,
        moves: &'a [DecisionSupportMove],
    ) -> Result<bool> {
        let mut known = true;
        let mut slots = BTreeSet::new();
        for m in moves {
            let slot = SupportSlot::moved(m);
            if !slots.insert(slot.clone()) {
                return Err(ReplayError::Dependency);
            }
            known &= self.facts.knows(&m.evidence)?;
            if let Some(previous) = &m.previous_operation_id {
                match self.operations.get(previous.as_str()).copied() {
                    Some((
                        prev,
                        DecisionPayload::Split {
                            new_entity, moves, ..
                        },
                    )) if prev < rank && new_entity.id == m.from_entity_id => {
                        self.work.add(moves.len())?;
                        if !moves.iter().any(|old| {
                            SupportSlot::moved(old) == slot
                                && old.evidence.document_id == m.evidence.document_id
                        }) {
                            return Err(ReplayError::Dependency);
                        }
                        known &= self.ready.contains(&prev);
                    }
                    Some(_) => return Err(ReplayError::Dependency),
                    None => known = false,
                }
            } else {
                let from = original
                    .iter()
                    .find(|i| i.id == m.from_entity_id)
                    .ok_or(ReplayError::Dependency)?;
                self.work.add(from.supports.len())?;
                if !from
                    .supports
                    .iter()
                    .any(|s| s.role == m.role && s.evidence == m.evidence)
                {
                    return Err(ReplayError::Dependency);
                }
            }
        }
        for s in &new.supports {
            self.work.add(moves.len())?;
            if !moves
                .iter()
                .any(|m| m.role == s.role && m.evidence == s.evidence)
            {
                return Err(ReplayError::Dependency);
            }
        }
        Ok(known)
    }

    fn run(mut self, ordered: &[&'a DecisionEnvelope]) -> Result<Replay> {
        self.validate_operations(ordered)?;
        for id in &self.automatic_ids {
            self.result
                .identities
                .insert((*id).to_owned(), self.facts.materialize(id)?);
        }
        for (&id, rank) in &self.births {
            if self.ready.contains(rank) {
                let mut i = self.facts.materialize(id)?;
                if let DecisionPayload::Split { moves, .. } = &ordered[*rank].payload {
                    for m in moves {
                        self.work.add(i.supports.len())?;
                        if !i
                            .supports
                            .iter()
                            .any(|s| s.role == m.role && s.evidence == m.evidence)
                        {
                            i.supports.push(DecisionIdentitySupport {
                                role: m.role.clone(),
                                evidence: m.evidence.clone(),
                            });
                        }
                    }
                }
                self.result.witnessed.insert(id.to_owned());
                self.result.identities.insert(id.to_owned(), i);
            }
        }
        self.register(ordered);
        let split_pairs = self.split(ordered)?;
        self.merge(ordered, split_pairs)?;
        self.finish(ordered)?;
        Ok(self.result)
    }

    fn register(&mut self, ordered: &[&DecisionEnvelope]) {
        for &rank in self.ready.iter().rev() {
            let e = ordered[rank];
            let DecisionPayload::CreateSoft { entity } = &e.payload else {
                continue;
            };
            let mut won = false;
            for s in &entity.supports {
                let key = (s.evidence.mention_id.clone(), role_code(&s.role).to_owned());
                if let std::collections::btree_map::Entry::Vacant(slot) =
                    self.result.registrations.entry(key)
                {
                    slot.insert(Assignment {
                        entity_id: entity.id.clone(),
                        operation_id: e.id.clone(),
                    });
                    won = true;
                }
            }
            self.result.outcomes.insert(
                e.id.clone(),
                if won {
                    Outcome::Applied
                } else {
                    Outcome::Superseded
                },
            );
        }
    }

    /// 跳过没生效的前序，直到一条生效的，或回到最初的编号。
    fn effective_previous<'b>(
        &self,
        ordered: &[&'b DecisionEnvelope],
        m: &'b DecisionSupportMove,
    ) -> Result<Option<&'b str>> {
        let slot = SupportSlot::moved(m);
        let mut previous = m.previous_operation_id.as_deref();
        while let Some(id) = previous {
            let (rank, _) = self.operations.get(id).ok_or(ReplayError::Integrity)?;
            if !self.held.contains(rank) {
                break;
            }
            let DecisionPayload::Split { moves, .. } = &ordered[*rank].payload else {
                return Err(ReplayError::Integrity);
            };
            previous = moves
                .iter()
                .find(|old| SupportSlot::moved(old) == slot)
                .ok_or(ReplayError::Dependency)?
                .previous_operation_id
                .as_deref();
        }
        Ok(previous)
    }

    fn split(&mut self, ordered: &[&DecisionEnvelope]) -> Result<BTreeMap<Pair, usize>> {
        let mut children = BTreeMap::<SupportSlot, BTreeMap<Option<&str>, usize>>::new();
        for &rank in self.ready.difference(&self.held) {
            if let DecisionPayload::Split { moves, .. } = &ordered[rank].payload {
                for m in moves {
                    let previous = self.effective_previous(ordered, m)?;
                    children
                        .entry(SupportSlot::moved(m))
                        .or_default()
                        .insert(previous, rank);
                }
            }
        }
        let mut active = BTreeSet::new();
        for (slot, by_previous) in children {
            let mut previous = None;
            let mut assignment = None;
            while let Some(&rank) = by_previous.get(&previous) {
                self.work.add(1)?;
                let e = ordered[rank];
                let DecisionPayload::Split { new_entity, .. } = &e.payload else {
                    return Err(ReplayError::Integrity);
                };
                active.insert(rank);
                previous = Some(e.id.as_str());
                self.result
                    .partition_slots
                    .entry(new_entity.id.clone())
                    .or_default()
                    .push(slot.clone());
                assignment = Some(Assignment {
                    entity_id: new_entity.id.clone(),
                    operation_id: e.id.clone(),
                });
            }
            if let Some(a) = assignment {
                self.result.assignments.insert(slot, a);
            }
        }
        let mut pairs = BTreeMap::new();
        for &rank in self.ready.difference(&self.held) {
            let e = ordered[rank];
            if let DecisionPayload::Split {
                original,
                separated_from,
                new_entity,
                moves,
            } = &e.payload
            {
                let outcome = if active.contains(&rank) {
                    // 前序没生效时，证据是从更早的地方搬来的，和那里也要分开。
                    if !self.held.is_empty() {
                        for m in moves {
                            let from = match self.effective_previous(ordered, m)? {
                                Some(id) => match self.operations.get(id) {
                                    Some((_, DecisionPayload::Split { new_entity, .. })) => {
                                        &new_entity.id
                                    }
                                    _ => return Err(ReplayError::Integrity),
                                },
                                None => &m.basis_entity_id,
                            };
                            pairs.insert(pair(from, &new_entity.id), rank);
                        }
                    }
                    for i in original.iter().chain(separated_from) {
                        pairs.insert(pair(&i.id, &new_entity.id), rank);
                    }
                    Outcome::Applied
                } else {
                    Outcome::Superseded
                };
                self.result.outcomes.insert(e.id.clone(), outcome);
            }
        }
        Ok(pairs)
    }

    fn merge(
        &mut self,
        ordered: &[&DecisionEnvelope],
        mut separations: BTreeMap<Pair, usize>,
    ) -> Result<()> {
        for &rank in &self.ready {
            let e = ordered[rank];
            if let DecisionPayload::CannotLink { left, right } = &e.payload {
                self.result.cannot_links.insert(pair(&left.id, &right.id));
                self.result.outcomes.insert(e.id.clone(), Outcome::Applied);
            }
        }
        let mut dsu = Components::new(self.result.identities.keys().map(String::as_str));
        // 人工优先，人工内全序降序；自动同样固定降序。
        for &rank in self.ready.iter().rev() {
            let e = ordered[rank];
            let DecisionPayload::Merge { left, right } = &e.payload else {
                continue;
            };
            let roots = left
                .iter()
                .chain(right)
                .map(|i| dsu.root(&i.id))
                .collect::<Result<BTreeSet<_>>>()?;
            let l: BTreeSet<_> = left.iter().map(|i| i.id.as_str()).collect();
            let r: BTreeSet<_> = right.iter().map(|i| i.id.as_str()).collect();
            let human = e.source == Source::Human;
            let mut allowed = true;
            let mut remove = Vec::new();
            self.work.add(separations.len())?;
            for ((a, b), &split) in &separations {
                if dsu.new_internal(a, b, &roots)? {
                    if human
                        && rank > split
                        && ((l.contains(a.as_str()) && r.contains(b.as_str()))
                            || (l.contains(b.as_str()) && r.contains(a.as_str())))
                    {
                        remove.push((a.clone(), b.clone()));
                    } else {
                        allowed = false;
                    }
                }
            }
            self.work.add(self.result.cannot_links.len())?;
            for (a, b) in &self.result.cannot_links {
                if dsu.new_internal(a, b, &roots)? {
                    if human {
                        self.result.cannot_link_warnings.insert(e.id.clone());
                    } else {
                        allowed = false;
                    }
                }
            }
            if allowed {
                dsu.join(roots);
                for key in remove {
                    separations.remove(&key);
                }
            }
            self.result.outcomes.insert(
                e.id.clone(),
                if allowed {
                    Outcome::Applied
                } else {
                    Outcome::Blocked
                },
            );
        }
        self.result.canonical = dsu.canonical();
        self.result.separations = separations
            .into_iter()
            .map(|(pair, rank)| (pair, ordered[rank].id.clone()))
            .collect();
        Ok(())
    }

    fn finish(&mut self, ordered: &[&DecisionEnvelope]) -> Result<()> {
        let mut claims = BTreeMap::<&str, (&str, &str, bool)>::new();
        let mut candidate_keys = BTreeSet::new();
        for (rank, e) in ordered.iter().enumerate().rev() {
            let ready = self.ready.contains(&rank);
            let applied = match &e.payload {
                DecisionPayload::SelectCandidate {
                    key,
                    interpretation,
                } => {
                    let map_key = CandidateKey::new(key);
                    let fresh = candidate_keys.insert(map_key.clone());
                    if fresh {
                        self.result.candidate_locks.insert(
                            map_key,
                            CandidateLock {
                                key: key.clone(),
                                interpretation: interpretation.clone(),
                                operation_id: e.id.clone(),
                                pending: !ready,
                            },
                        );
                    }
                    fresh
                }
                DecisionPayload::ClearCandidateSelection { key, .. } if ready => {
                    candidate_keys.insert(CandidateKey::new(key))
                }
                DecisionPayload::Confirm { target } | DecisionPayload::Reject { target }
                    if ready =>
                {
                    let state = if matches!(&e.payload, DecisionPayload::Confirm { .. }) {
                        Status::Confirmed
                    } else {
                        Status::Rejected
                    };
                    match target {
                        DecisionTarget::Entity { members } => {
                            let mut latest = false;
                            for i in members {
                                let id = self
                                    .result
                                    .canonical
                                    .get(&i.id)
                                    .ok_or(ReplayError::Integrity)?;
                                if let std::collections::btree_map::Entry::Vacant(slot) =
                                    self.result.entity_states.entry(id.clone())
                                {
                                    slot.insert(state);
                                    latest = true;
                                }
                            }
                            latest
                        }
                        DecisionTarget::Relation { relation_id } => {
                            if let std::collections::btree_map::Entry::Vacant(slot) =
                                self.result.relation_states.entry(relation_id.clone())
                            {
                                slot.insert(state);
                                true
                            } else {
                                false
                            }
                        }
                    }
                }
                DecisionPayload::AliasAdd {
                    owner,
                    alias_id,
                    basis,
                }
                | DecisionPayload::AliasRemove {
                    owner,
                    alias_id,
                    basis,
                } => {
                    let (legacy, origin) = match basis {
                        DecisionAliasBasis::Name { evidence, .. } => {
                            (false, evidence.mention_id.as_str())
                        }
                        DecisionAliasBasis::LegacyId { legacy } => (true, legacy.id.as_str()),
                    };
                    let claim = (owner.id.as_str(), origin, legacy);
                    if claims
                        .insert(alias_id, claim)
                        .is_some_and(|old| old != claim)
                    {
                        return Err(ReplayError::Integrity);
                    }
                    if ready
                        && let std::collections::btree_map::Entry::Vacant(slot) =
                            self.result.aliases.entry(alias_id.clone())
                    {
                        slot.insert(AliasOverride {
                            owner_entity_id: owner.id.clone(),
                            basis: basis.clone(),
                            present: matches!(&e.payload, DecisionPayload::AliasAdd { .. }),
                            operation_id: e.id.clone(),
                            source: e.source,
                        });
                        true
                    } else {
                        false
                    }
                }
                _ => continue,
            };
            if ready {
                self.result.outcomes.insert(
                    e.id.clone(),
                    if applied {
                        Outcome::Applied
                    } else {
                        Outcome::Superseded
                    },
                );
            }
        }
        Ok(())
    }
}

fn pair(a: &str, b: &str) -> Pair {
    if a < b {
        (a.to_owned(), b.to_owned())
    } else {
        (b.to_owned(), a.to_owned())
    }
}

struct Components<'a> {
    indexes: BTreeMap<&'a str, usize>,
    parent: Vec<usize>,
    sizes: Vec<usize>,
    minimum: Vec<&'a str>,
}

impl<'a> Components<'a> {
    fn new(ids: impl Iterator<Item = &'a str>) -> Self {
        let minimum: Vec<_> = ids.collect();
        let indexes = minimum
            .iter()
            .copied()
            .enumerate()
            .map(|(n, id)| (id, n))
            .collect();
        Self {
            indexes,
            parent: (0..minimum.len()).collect(),
            sizes: vec![1; minimum.len()],
            minimum,
        }
    }

    fn find(&self, mut index: usize) -> usize {
        while self.parent[index] != index {
            index = self.parent[index];
        }
        index
    }

    fn root(&self, id: &str) -> Result<usize> {
        self.indexes
            .get(id)
            .map(|&n| self.find(n))
            .ok_or(ReplayError::Integrity)
    }

    fn new_internal(&self, a: &str, b: &str, roots: &BTreeSet<usize>) -> Result<bool> {
        let a = self.root(a)?;
        let b = self.root(b)?;
        Ok(a != b && roots.contains(&a) && roots.contains(&b))
    }

    fn join(&mut self, roots: BTreeSet<usize>) {
        let Some(big) = roots.iter().copied().max_by_key(|&i| self.sizes[i]) else {
            return;
        };
        for root in roots {
            if root != big {
                self.parent[root] = big;
                self.sizes[big] += self.sizes[root];
                self.minimum[big] = self.minimum[big].min(self.minimum[root]);
            }
        }
    }

    fn canonical(self) -> BTreeMap<String, String> {
        self.indexes
            .iter()
            .map(|(&id, &n)| (id.to_owned(), self.minimum[self.find(n)].to_owned()))
            .collect()
    }
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod tests;
