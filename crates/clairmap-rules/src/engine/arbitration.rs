//! 单份文档的候选仲裁（ADR-0045 D148/D149）。不读写提及或决定，不接收资料原文。
//!
//! 调用方只用已验证的抽取/IR 事实构造输入：校验 UTF-8 字符边界、角色、绑定组、身份依据及语境提示；
//! 不能从任意规则属性或被合并的旧行重建这些提示。这里复验当前文档/修订、字节范围、支持依赖和关系端点。

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, VecDeque};

use clairmap_contracts::ontology::{
    EntityType, IdScheme, MentionPart, OntologyPhase, RelationType,
};
use clairmap_contracts::rulepack::NestedRelation;

use super::rule::EXAMPLE_CONFIDENCE_CAP;
use crate::{
    ids::entity_type_code,
    pack::{RelationMapping, nested_relation, sibling_relation},
};

pub const ARBITRATION_REVISION: u32 = 1;
/// 计的是支持记录，而不是外层去重后的提及行。
pub const MAX_SUPPORTS: usize = 5_000_000;
pub const MAX_PARTS: usize = 256;
pub const MAX_DEPENDENCY_DEPTH: usize = 32;
const MAX_TOTAL_PARTS: usize = 10_000_000;
const MAX_TOKEN_BYTES: usize = 256;
const MAX_OVERLAPS: usize = 2_000_000;

pub struct DocumentInput<'a, 'ir> {
    pub document_id: &'a str,
    pub ir_revision: u64,
    /// 只给当前 IR 的块 ID 与 UTF-8 字节长度，不给原文。
    pub blocks: &'ir BTreeMap<&'ir str, u32>,
    pub ruleset_fingerprint: [u8; 32],
    pub max_supports: usize,
    /// 生产传空；只在预览夹具开启明确的非 M1 类型。
    pub preview_types: &'ir [EntityType],
}

/// 文档由外层确定；只用主区间竞争，不把附加区间加入位置键。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Location<'a> {
    pub block_id: &'a str,
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Evidence<'a> {
    pub document_id: &'a str,
    pub ir_revision: u64,
    pub location: Location<'a>,
    pub parts: &'a [MentionPart],
}

/// 一个提及可有多份支持；`source` 是稳定的支持区分符，不能用输入下标或值原文。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SupportKey<'a> {
    pub mention_id: &'a str,
    pub source: &'a str,
}

/// 只传经验证的稳定 ID 或项目内的带密钥标记，不传规范值、名字或作用域原文。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Identity<'a> {
    Deterministic(&'a str),
    Anchored(&'a str),
    /// 按位置、完整区间、类型及槽暂归为同一解释；不自动形成实体。
    Unanchored,
    Unsupported,
}

impl<'a> Identity<'a> {
    fn token(self) -> &'a str {
        match self {
            Self::Deterministic(token) | Self::Anchored(token) => token,
            Self::Unanchored | Self::Unsupported => "",
        }
    }
}

/// 只有经验证、能区分同型独立角色的槽才用 `Verified`；普通规则标签不能开槽。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slot<'a> {
    #[default]
    Default,
    Verified(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SiblingBinding<'a> {
    pub group: &'a str,
    pub role: &'a str,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Dependency<'a> {
    #[default]
    Independent,
    Nested {
        parent: SupportKey<'a>,
        relation: NestedRelation,
    },
    Sibling {
        parent: SupportKey<'a>,
        relation: NestedRelation,
    },
}

impl<'a> Dependency<'a> {
    fn link(self) -> Option<(SupportKey<'a>, NestedRelation, bool)> {
        match self {
            Self::Independent => None,
            Self::Nested { parent, relation } => Some((parent, relation, false)),
            Self::Sibling { parent, relation } => Some((parent, relation, true)),
        }
    }
}

/// 只有策略明确互斥的解释才共用族；独立事实没有族。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OverlapFamily {
    MobileIdOrBankCard,
    SecretOrPasswordHash,
    PackageName,
    AddressOrVersion,
    PortOrTime,
    FileOrWebPath,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hints<'a> {
    pub structure: bool,
    pub context: bool,
    pub exclusive_family: Option<OverlapFamily>,
    /// 两条经过验证的支持共用一个配对标记：明确微信号、手机号校验通过且指同一个值。
    pub wechat_phone: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flags {
    pub retired: bool,
    pub partial: bool,
    pub unbound: bool,
    pub low_entropy: bool,
    pub worker_pending: bool,
    pub example: bool,
    /// 不支持、被反向线索否定、或只有不充分的形态证据（如无明确卡号证据的 15 位值）。
    pub unsupported: bool,
    /// 混在旧提及行里的角色、身份或父链无法拆回可靠的支持记录。
    pub ambiguous: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Candidate<'a> {
    pub key: SupportKey<'a>,
    pub evidence: Evidence<'a>,
    pub entity_type: EntityType,
    pub identity: Identity<'a>,
    pub confidence: f32,
    pub flags: Flags,
    pub hints: Hints<'a>,
    pub slot: Slot<'a>,
    pub sibling_binding: Option<SiblingBinding<'a>>,
    pub dependency: Dependency<'a>,
}

impl<'a> Candidate<'a> {
    pub fn new(
        key: SupportKey<'a>,
        evidence: Evidence<'a>,
        entity_type: EntityType,
        identity: Identity<'a>,
        confidence: f32,
    ) -> Self {
        Self {
            key,
            evidence,
            entity_type,
            identity,
            confidence,
            flags: Flags::default(),
            hints: Hints::default(),
            slot: Slot::Default,
            sibling_binding: None,
            dependency: Dependency::Independent,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SelectionKey<'a> {
    pub location: Location<'a>,
    pub slot: Slot<'a>,
}

/// 与抽取器/支持 ID 无关的已验证父解释依据。在入口按已验证的同一解释迁移身份依据，
/// 不可把两次抽取恰好命中同一个提及 ID 当作迁移。
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ParentBasis<'a> {
    pub location: Location<'a>,
    pub parts: &'a [MentionPart],
    pub entity_type: EntityType,
    pub identity: Identity<'a>,
    pub slot: Slot<'a>,
    pub binding: Option<SiblingBinding<'a>>,
    pub relation: NestedRelation,
    pub sibling: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ManualSelection<'a> {
    pub mention_id: &'a str,
    pub entity_type: EntityType,
    pub parts: &'a [MentionPart],
    pub identity: Identity<'a>,
    pub binding: Option<SiblingBinding<'a>>,
    /// 从直接父项到根；独立支持传空。
    pub parents: &'a [ParentBasis<'a>],
}

/// 调用方已重放、验证并筛到本文件的决定；清除即删除相应键。旧块键仍可保留待恢复。
pub type ManualSelections<'a> = BTreeMap<SelectionKey<'a>, ManualSelection<'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionState<'a> {
    Selected(SupportKey<'a>),
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelationSupport<'a> {
    pub relation: RelationType,
    pub from: SupportKey<'a>,
    pub to: SupportKey<'a>,
}

/// 一个解释及其仍然有效的各份支持；每份支持自己的完整区间和依赖不应丢弃。
#[derive(Clone, PartialEq)]
pub struct Winner<'a> {
    pub representative: Candidate<'a>,
    pub supports: Vec<SupportKey<'a>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Diagnostics {
    pub ineligible: usize,
    pub invalid_evidence: usize,
    pub invalid_parent: usize,
    pub inactive_parent: usize,
    pub ambiguous: usize,
}

#[derive(Clone, PartialEq)]
pub struct Outcome<'a> {
    pub revision: u32,
    pub ruleset_fingerprint: [u8; 32],
    pub ir_revision: u64,
    pub winners: Vec<Winner<'a>>,
    pub relations: Vec<RelationSupport<'a>>,
    pub selections: BTreeMap<SelectionKey<'a>, SelectionState<'a>>,
    pub diagnostics: Diagnostics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputError {
    Limit,
    InvalidDocument,
    DuplicateSupportKey,
}

#[derive(Clone, Copy, Default)]
struct State {
    parent: Option<usize>,
    depth: u8,
    valid: bool,
    active: bool,
    manual: u8,
    location: usize,
}

#[derive(Default)]
struct Contest<'a> {
    first: Option<(Slot<'a>, &'static str)>,
    slots: BTreeMap<(Slot<'a>, &'static str), usize>,
    family: BTreeSet<OverlapFamily>,
    pairs: BTreeMap<(&'static str, &'a str), usize>,
}

type Stages = BTreeMap<(u8, bool), Vec<usize>>;

#[derive(Default)]
struct LockSummary {
    count: usize,
    default: bool,
    first_type: Option<EntityType>,
    mixed_types: bool,
}

impl LockSummary {
    fn insert(&mut self, slot: Slot<'_>, entity_type: EntityType) {
        self.count += 1;
        self.default |= slot == Slot::Default;
        self.mixed_types |= *self.first_type.get_or_insert(entity_type) != entity_type;
    }

    fn blocks_other_slot(&self, c: &Candidate<'_>, own: bool) -> bool {
        self.count > usize::from(own)
            && (self.default
                || c.slot == Slot::Default
                || self.mixed_types
                || self.first_type != Some(c.entity_type))
    }
}

/// 超限返回错误，不能截成一个取决于输入到达顺序的结果。
pub fn arbitrate<'a>(
    doc: DocumentInput<'a, '_>,
    candidates: &[Candidate<'a>],
    manual: &ManualSelections<'a>,
) -> Result<Outcome<'a>, InputError> {
    if !token_ok(doc.document_id) {
        return Err(InputError::InvalidDocument);
    }
    if candidates.len() > doc.max_supports.min(MAX_SUPPORTS)
        || manual.len() > MAX_SUPPORTS
        || doc.preview_types.len() > EntityType::ALL.len()
        || doc.blocks.len() > MAX_SUPPORTS
        || candidates
            .iter()
            .any(|c| c.evidence.parts.len() > MAX_PARTS)
        || manual.values().any(|m| {
            m.parts.len() > MAX_PARTS
                || m.parents.len() > MAX_DEPENDENCY_DEPTH
                || m.parents.iter().any(|p| p.parts.len() > MAX_PARTS)
        })
    {
        return Err(InputError::Limit);
    }
    let part_count = candidates
        .iter()
        .map(|c| c.evidence.parts.len())
        .chain(manual.values().flat_map(|m| {
            std::iter::once(m.parts.len()).chain(m.parents.iter().map(|p| p.parts.len()))
        }))
        .try_fold(0usize, |n, parts| {
            n.checked_add(parts).filter(|&sum| sum <= MAX_TOTAL_PARTS)
        });
    if part_count.is_none() {
        return Err(InputError::Limit);
    }
    let mut out = Outcome {
        revision: ARBITRATION_REVISION,
        ruleset_fingerprint: doc.ruleset_fingerprint,
        ir_revision: doc.ir_revision,
        winners: Vec::new(),
        relations: Vec::new(),
        selections: manual
            .keys()
            .map(|key| (*key, SelectionState::Pending))
            .collect(),
        diagnostics: Diagnostics::default(),
    };
    let mut state = validate(&doc, candidates, &mut out.diagnostics)?;
    let mut locks: BTreeMap<_, LockSummary> = BTreeMap::new();
    for (key, selection) in manual {
        locks
            .entry(key.location)
            .or_default()
            .insert(key.slot, selection.entity_type);
    }
    let mut locations: Vec<_> = state
        .iter()
        .zip(candidates)
        .filter_map(|(s, c)| s.valid.then_some(c.evidence.location))
        .collect();
    locations.sort_unstable();
    locations.dedup();
    let overlaps = overlaps(&locations)?;
    let mut stages = Stages::new();
    for (i, c) in candidates.iter().enumerate() {
        if !state[i].valid {
            continue;
        }
        let key = selection_key(c);
        if let Some(m) = manual.get(&key)
            && matches_selection(i, candidates, &state, m)
        {
            state[i].manual = if m.mention_id == c.key.mention_id {
                2
            } else {
                1
            };
        }
        state[i].location = locations.binary_search(&key.location).expect("已登记位置");
        stages
            .entry((state[i].depth, state[i].manual == 0))
            .or_default()
            .push(i);
    }
    let independent_nested = independent_nested(candidates, &state);
    let mut contests: Vec<_> = locations.iter().map(|_| Contest::default()).collect();
    // 同一主区间可以有很多支持；也限制邻居重复检查的总数。
    let checks = state
        .iter()
        .filter(|s| s.valid)
        .try_fold(0usize, |sum, s| sum.checked_add(overlaps[s.location].len()));
    if checks.is_none_or(|n| n > MAX_OVERLAPS * 4) {
        return Err(InputError::Limit);
    }
    let mut waiting_for_pair: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    let mut wake = VecDeque::new();
    let mut depth = 0;
    for ((level, _), mut stage) in stages {
        if depth != level {
            // 父先于子：不回溯已处理完的依赖层。
            waiting_for_pair.clear();
            depth = level;
        }
        stage.sort_unstable_by(|&a, &b| rank(&candidates[a], state[a], &candidates[b], state[b]));
        let ranked: Vec<_> = stage.iter().map(|&i| (i, state[i].location)).collect();
        let mut order = StageOrder::new(&ranked, &locations, &overlaps);
        while let Some(i) = wake.pop_front().or_else(|| order.next()) {
            let c = &candidates[i];
            let here = state[i].location;
            if let Some(p) = state[i].parent
                && !state[p].active
            {
                out.diagnostics.inactive_parent += 1;
                continue;
            }
            let contest = &contests[here];
            let token = c.hints.wechat_phone;
            let partner = token
                .zip(wechat_partner(c.entity_type))
                .filter(|_| c.slot == Slot::Default)
                .map(|(token, partner)| (entity_type_code(partner), token));
            let known_partner = partner.and_then(|key| contest.pairs.get(&key)).copied();
            let pair = known_partner.filter(|&p| double_write(&candidates[p], c));
            let selection_key = selection_key(c);
            let own_lock = manual.contains_key(&selection_key);
            let slot_key = (c.slot, entity_type_code(c.entity_type));
            let previous = contest.slots.get(&slot_key).copied();
            if locks
                .get(&c.evidence.location)
                .is_some_and(|at| at.blocks_other_slot(c, own_lock))
                || previous.is_some_and(|w| !same_explanation(c, &out.winners[w].representative))
                || contest.first.is_some_and(|(slot, code)| {
                    previous.is_none()
                        && if code == slot_key.1 {
                            slot == Slot::Default || c.slot == Slot::Default
                        } else {
                            slot != Slot::Default || c.slot != Slot::Default
                        }
                })
            {
                continue;
            }
            // 一份较低排序的重复支持也可能是明确双写的来源。配对支持实际胜出后，才重试搭档。
            if pair.is_none()
                && previous.is_none()
                && ((own_lock && state[i].manual == 0)
                    || contest.first.is_some_and(|first| first.1 != slot_key.1))
            {
                if let Some(key) = partner
                    && known_partner.is_none()
                {
                    waiting_for_pair.entry((here, key)).or_default().push(i);
                }
                continue;
            }
            if overlap_conflict(
                i,
                candidates,
                &state,
                &locations,
                &overlaps[here],
                &contests,
                independent_nested.get(&ExplanationKey(c)),
            ) {
                continue;
            }

            state[i].active = true;
            let contest = &mut contests[here];
            if let Some(w) = previous {
                out.winners[w].supports.push(c.key);
            } else {
                contest.first.get_or_insert(slot_key);
                contest.slots.insert(slot_key, out.winners.len());
                out.winners.push(Winner {
                    representative: Candidate {
                        confidence: confidence(c),
                        ..*c
                    },
                    supports: vec![c.key],
                });
            }
            if let Some(family) = c.hints.exclusive_family {
                contest.family.insert(family);
            }
            if let Some(token) = token
                && c.slot == Slot::Default
                && wechat_partner(c.entity_type).is_some()
            {
                if let Some(p) = pair {
                    let (from, to) = if c.entity_type == EntityType::SocialAccount {
                        (c.key, candidates[p].key)
                    } else {
                        (candidates[p].key, c.key)
                    };
                    out.relations.push(RelationSupport {
                        relation: RelationType::BoundTo,
                        from,
                        to,
                    });
                }
                let code = (entity_type_code(c.entity_type), token);
                if let std::collections::btree_map::Entry::Vacant(entry) = contest.pairs.entry(code)
                {
                    entry.insert(i);
                    if let Some(pending) = waiting_for_pair.remove(&(here, code)) {
                        wake.extend(pending);
                    }
                }
            }
            if let Some(p) = state[i].parent
                && c.identity != Identity::Unanchored
                && candidates[p].identity != Identity::Unanchored
                && let Some((_, relation, _)) = c.dependency.link()
            {
                let sibling = matches!(c.dependency, Dependency::Sibling { .. });
                let mapping = dependency_relation(&candidates[p], c, relation, sibling)
                    .expect("已验证父链的关系端点");
                out.relations
                    .push(directed(mapping, candidates[p].key, c.key));
            }
            if state[i].manual != 0 {
                let entry = out
                    .selections
                    .entry(selection_key)
                    .or_insert(SelectionState::Pending);
                let original = manual[&selection_key].mention_id;
                if matches!(entry, SelectionState::Pending)
                    || matches!(entry, SelectionState::Selected(k) if k.mention_id != original && c.key.mention_id == original)
                {
                    *entry = SelectionState::Selected(c.key);
                }
            }
        }
    }
    for winner in &mut out.winners {
        winner.supports.sort_unstable();
    }
    out.winners.sort_unstable_by_key(|w| {
        (
            selection_key(&w.representative),
            entity_type_code(w.representative.entity_type),
        )
    });
    out.relations
        .sort_unstable_by_key(|r| (r.from, r.to, relation_code(r.relation)));
    Ok(out)
}

fn token_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_TOKEN_BYTES
}

fn valid_location(doc: &DocumentInput<'_, '_>, l: Location<'_>) -> bool {
    token_ok(l.block_id)
        && l.start < l.end
        && doc.blocks.get(l.block_id).is_some_and(|end| l.end <= *end)
}

fn part_location(part: &MentionPart) -> Location<'_> {
    Location {
        block_id: &part.block_id,
        start: part.span.start,
        end: part.span.end,
    }
}

fn valid_evidence(doc: &DocumentInput<'_, '_>, e: Evidence<'_>) -> bool {
    e.document_id == doc.document_id
        && e.ir_revision == doc.ir_revision
        && valid_location(doc, e.location)
        && e.parts
            .iter()
            .all(|p| valid_location(doc, part_location(p)))
}

fn eligible(doc: &DocumentInput<'_, '_>, c: &Candidate<'_>) -> bool {
    let f = c.flags;
    !(f.retired || f.partial || f.unbound || f.low_entropy || f.worker_pending || f.unsupported)
        && (0.0..=1.0).contains(&c.confidence)
        && (c.entity_type.phase() == OntologyPhase::M1
            || doc.preview_types.contains(&c.entity_type))
        && match c.identity {
            Identity::Deterministic(token) => {
                c.entity_type.id_scheme() == IdScheme::Deterministic && token_ok(token)
            }
            Identity::Anchored(token) => c.entity_type.anchorable() && token_ok(token),
            Identity::Unanchored => c.entity_type.id_scheme() == IdScheme::Random,
            Identity::Unsupported => false,
        }
}

fn validate<'a>(
    doc: &DocumentInput<'a, '_>,
    candidates: &[Candidate<'a>],
    diagnostics: &mut Diagnostics,
) -> Result<Vec<State>, InputError> {
    let mut keys = BTreeMap::new();
    let mut state = vec![State::default(); candidates.len()];
    for (i, c) in candidates.iter().enumerate() {
        if !token_ok(c.key.mention_id) || !token_ok(c.key.source) {
            diagnostics.invalid_evidence += 1;
            continue;
        }
        if keys.insert(c.key, i).is_some() {
            return Err(InputError::DuplicateSupportKey);
        }
        if !valid_evidence(doc, c.evidence) {
            diagnostics.invalid_evidence += 1;
            continue;
        }
        if c.flags.ambiguous
            || matches!(c.slot, Slot::Verified(token) if !token_ok(token))
            || c.sibling_binding
                .is_some_and(|b| !token_ok(b.group) || !token_ok(b.role))
            || c.hints.wechat_phone.is_some_and(|t| !token_ok(t))
        {
            diagnostics.ambiguous += 1;
        } else if !eligible(doc, c) {
            diagnostics.ineligible += 1;
        } else {
            state[i].valid = true;
        }
    }
    let mut children = vec![Vec::new(); candidates.len()];
    let mut ready = VecDeque::new();
    for (i, c) in candidates.iter().enumerate() {
        if !state[i].valid {
            continue;
        }
        let Some((key, relation, sibling)) = c.dependency.link() else {
            ready.push_back(i);
            continue;
        };
        let Some(&parent) = keys.get(&key) else {
            continue;
        };
        if !state[parent].valid || !valid_parent(c, &candidates[parent], relation, sibling) {
            continue;
        }
        state[i].parent = Some(parent);
        children[parent].push(i);
    }
    // 从合法根向下走；循环及衔接到坏链的后代都无法到达。无递归、无输入顺序依赖。
    let mut reached = vec![false; candidates.len()];
    while let Some(i) = ready.pop_front() {
        reached[i] = true;
        for &child in &children[i] {
            if usize::from(state[i].depth) < MAX_DEPENDENCY_DEPTH {
                state[child].depth = state[i].depth + 1;
                ready.push_back(child);
            }
        }
    }
    for (s, reached) in state.iter_mut().zip(reached) {
        if s.valid && !reached {
            s.valid = false;
            diagnostics.invalid_parent += 1;
        }
    }
    Ok(state)
}

fn contains(outer: Location<'_>, inner: Location<'_>) -> bool {
    outer.block_id == inner.block_id && outer.start <= inner.start && inner.end <= outer.end
}

fn valid_parent(
    c: &Candidate<'_>,
    p: &Candidate<'_>,
    relation: NestedRelation,
    sibling: bool,
) -> bool {
    if dependency_relation(p, c, relation, sibling).is_none() || p.key == c.key {
        return false;
    }
    if sibling {
        return c.evidence.location.block_id != p.evidence.location.block_id
            && matches!((c.sibling_binding, p.sibling_binding), (Some(c), Some(p))
                if token_ok(c.group) && token_ok(c.role) && token_ok(p.role)
                && c.group == p.group && !c.role.eq_ignore_ascii_case(p.role));
    }
    // 主段或附加段都可以在父证据的任何段里（跨块拼接）；整体不能与父完全同区间。
    let parent_parts =
        || std::iter::once(p.evidence.location).chain(p.evidence.parts.iter().map(part_location));
    let child_parts =
        || std::iter::once(c.evidence.location).chain(c.evidence.parts.iter().map(part_location));
    child_parts().all(|segment| parent_parts().any(|outer| contains(outer, segment)))
        && parent_parts().any(|outer| !child_parts().any(|inner| contains(inner, outer)))
}

fn dependency_relation(
    parent: &Candidate<'_>,
    child: &Candidate<'_>,
    declared: NestedRelation,
    sibling: bool,
) -> Option<RelationMapping> {
    if sibling {
        return sibling_relation(parent.entity_type, child.entity_type, declared);
    }
    nested_relation(parent.entity_type, child.entity_type, declared)
}

fn selection_key<'a>(c: &Candidate<'a>) -> SelectionKey<'a> {
    SelectionKey {
        location: c.evidence.location,
        slot: c.slot,
    }
}

fn parent_basis<'a>(c: &Candidate<'a>, p: &Candidate<'a>) -> ParentBasis<'a> {
    let (_, relation, sibling) = c.dependency.link().expect("已验证依赖");
    ParentBasis {
        location: p.evidence.location,
        parts: p.evidence.parts,
        entity_type: p.entity_type,
        identity: p.identity,
        slot: p.slot,
        binding: p.sibling_binding,
        relation,
        sibling,
    }
}

fn matches_selection(
    mut i: usize,
    candidates: &[Candidate<'_>],
    state: &[State],
    m: &ManualSelection<'_>,
) -> bool {
    let c = &candidates[i];
    if c.entity_type != m.entity_type
        || c.identity != m.identity
        || c.evidence.parts != m.parts
        || c.sibling_binding != m.binding
        || usize::from(state[i].depth) != m.parents.len()
    {
        return false;
    }
    for basis in m.parents {
        let p = state[i].parent.expect("已验证父链");
        if parent_basis(&candidates[i], &candidates[p]) != *basis {
            return false;
        }
        i = p;
    }
    true
}

fn same_explanation(c: &Candidate<'_>, p: &Candidate<'_>) -> bool {
    c.identity == p.identity
        && c.evidence.parts == p.evidence.parts
        && c.sibling_binding == p.sibling_binding
}

fn confidence(c: &Candidate<'_>) -> f32 {
    if c.flags.example {
        c.confidence.min(EXAMPLE_CONFIDENCE_CAP)
    } else {
        c.confidence
    }
}

fn rank(a: &Candidate<'_>, sa: State, b: &Candidate<'_>, sb: State) -> Ordering {
    (sb.manual, b.hints.structure, b.hints.context)
        .cmp(&(sa.manual, a.hints.structure, a.hints.context))
        // 已验证为有限数，-0 与 +0 同分；上下文不再加到分数上。
        .then_with(|| {
            confidence(b)
                .partial_cmp(&confidence(a))
                .unwrap_or(Ordering::Equal)
        })
        .then_with(|| {
            (entity_type_code(a.entity_type), a.identity.token(), a.key).cmp(&(
                entity_type_code(b.entity_type),
                b.identity.token(),
                b.key,
            ))
        })
}

fn wechat_partner(entity_type: EntityType) -> Option<EntityType> {
    match entity_type {
        EntityType::SocialAccount => Some(EntityType::Phone),
        EntityType::Phone => Some(EntityType::SocialAccount),
        _ => None,
    }
}

fn double_write(a: &Candidate<'_>, b: &Candidate<'_>) -> bool {
    a.slot == Slot::Default
        && b.slot == Slot::Default
        && matches!(
            (a.entity_type, b.entity_type),
            (EntityType::SocialAccount, EntityType::Phone)
                | (EntityType::Phone, EntityType::SocialAccount)
        )
        && a.hints.wechat_phone.is_some()
        && a.hints.wechat_phone == b.hints.wechat_phone
        && a.evidence.parts == b.evidence.parts
        && RelationType::BoundTo.allows(EntityType::SocialAccount, EntityType::Phone)
}

fn directed<'a>(
    mapping: RelationMapping,
    parent: SupportKey<'a>,
    child: SupportKey<'a>,
) -> RelationSupport<'a> {
    let (from, to) = if mapping.main_to_nested {
        (parent, child)
    } else {
        (child, parent)
    };
    RelationSupport {
        relation: mapping.relation,
        from,
        to,
    }
}

fn relation_code(r: RelationType) -> &'static str {
    match r {
        RelationType::PartOf => "part_of",
        RelationType::PointsTo => "points_to",
        RelationType::ServedBy => "served_by",
        RelationType::BoundTo => "bound_to",
        _ => "",
    }
}

/// 只为真正相交的不同主区间建索引；密集交叠超过硬预算时不发布截断结果。
fn overlaps(locations: &[Location<'_>]) -> Result<Vec<Vec<usize>>, InputError> {
    let mut neighbors = vec![Vec::new(); locations.len()];
    let mut active: BTreeSet<(u32, usize)> = BTreeSet::new();
    let mut block = None;
    let mut pairs = 0;
    for (i, l) in locations.iter().enumerate() {
        if block != Some(l.block_id) {
            active.clear();
            block = Some(l.block_id);
        }
        while active.first().is_some_and(|&(end, _)| end <= l.start) {
            active.pop_first();
        }
        pairs += active.len();
        if pairs > MAX_OVERLAPS {
            return Err(InputError::Limit);
        }
        for &(_, j) in &active {
            neighbors[i].push(j);
            neighbors[j].push(i);
        }
        active.insert((l.end, i));
    }
    Ok(neighbors)
}

/// 同一依赖层、同一人工优先层内，严格包含时先处理外层；其他可选项按全序入队。
/// 每个位置只登记一次包含约束，不把重叠连通分量一起淘汰。
struct StageOrder<'a> {
    ranked: &'a [(usize, usize)],
    locations: &'a [Location<'a>],
    overlaps: &'a [Vec<usize>],
    pending: BTreeMap<usize, (usize, Vec<usize>)>,
    ready: BinaryHeap<Reverse<usize>>,
}

impl<'a> StageOrder<'a> {
    fn new(
        ranked: &'a [(usize, usize)],
        locations: &'a [Location<'a>],
        overlaps: &'a [Vec<usize>],
    ) -> Self {
        let mut pending: BTreeMap<usize, (usize, Vec<usize>)> = BTreeMap::new();
        for (rank, &(_, location)) in ranked.iter().enumerate() {
            pending.entry(location).or_default().1.push(rank);
        }
        let mut ready = BinaryHeap::new();
        let mut counts = Vec::with_capacity(pending.len());
        for (&i, (_, ranks)) in &pending {
            let count = overlaps[i]
                .iter()
                .filter(|&&j| pending.contains_key(&j) && contains(locations[j], locations[i]))
                .count();
            counts.push(count);
            if count == 0 {
                ready.extend(ranks.iter().copied().map(Reverse));
            }
        }
        for ((count, _), n) in pending.values_mut().zip(counts) {
            *count = n;
        }
        Self {
            ranked,
            locations,
            overlaps,
            pending,
            ready,
        }
    }
}

impl Iterator for StageOrder<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        let Reverse(rank) = self.ready.pop()?;
        let (i, at) = self.ranked[rank];
        let (remaining, here_ranks) = self.pending.get_mut(&at).expect("已登记位置");
        // 首个可选项入队时 count 已归零；同位置的项都处理过才解除外层约束。
        *remaining += 1;
        if *remaining == here_ranks.len() {
            for &j in &self.overlaps[at] {
                if contains(self.locations[at], self.locations[j])
                    && let Some((remaining, ranks)) = self.pending.get_mut(&j)
                {
                    *remaining -= 1;
                    if *remaining == 0 {
                        self.ready.extend(ranks.iter().copied().map(Reverse));
                    }
                }
            }
        }
        Some(i)
    }
}

// 同一解释的独立支持可保留实体证据，但不能借用嵌套支持的关系。
// 只认可已验证的完整解释（不是共享 men_、类型或字面形态），只豁免其明确父链所在的位置。
struct ExplanationKey<'a, 'c>(&'c Candidate<'a>);

impl PartialEq for ExplanationKey<'_, '_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for ExplanationKey<'_, '_> {}

impl PartialOrd for ExplanationKey<'_, '_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ExplanationKey<'_, '_> {
    fn cmp(&self, other: &Self) -> Ordering {
        fn prefix<'a>(
            c: &Candidate<'a>,
        ) -> (
            SelectionKey<'a>,
            &'static str,
            &'a str,
            Option<(&'a str, &'a str)>,
        ) {
            (
                selection_key(c),
                entity_type_code(c.entity_type),
                c.identity.token(),
                c.sibling_binding.map(|b| (b.group, b.role)),
            )
        }
        prefix(self.0).cmp(&prefix(other.0)).then_with(|| {
            self.0
                .evidence
                .parts
                .iter()
                .map(part_location)
                .cmp(other.0.evidence.parts.iter().map(part_location))
        })
    }
}

fn independent_nested<'a, 'c>(
    candidates: &'c [Candidate<'a>],
    state: &[State],
) -> BTreeMap<ExplanationKey<'a, 'c>, BTreeSet<usize>> {
    let mut locations: BTreeMap<ExplanationKey<'a, 'c>, BTreeSet<usize>> = BTreeMap::new();
    for (i, c) in candidates.iter().enumerate() {
        if state[i].valid && c.dependency == Dependency::Independent {
            locations.entry(ExplanationKey(c)).or_default();
        }
    }
    for (i, c) in candidates.iter().enumerate() {
        if state[i].valid
            && matches!(c.dependency, Dependency::Nested { .. })
            && let Some(positions) = locations.get_mut(&ExplanationKey(c))
        {
            let mut at = i;
            while let Some(p) = state[at].parent {
                if !matches!(candidates[at].dependency, Dependency::Nested { .. }) {
                    break;
                }
                positions.insert(state[p].location);
                at = p;
            }
        }
    }
    locations.retain(|_, positions| !positions.is_empty());
    locations
}

fn overlap_conflict(
    i: usize,
    candidates: &[Candidate<'_>],
    state: &[State],
    locations: &[Location<'_>],
    neighbors: &[usize],
    contests: &[Contest<'_>],
    independent_nested: Option<&BTreeSet<usize>>,
) -> bool {
    let here = locations[state[i].location];
    neighbors.iter().copied().any(|j| {
        if contests[j].slots.is_empty() {
            return false;
        }
        let there = locations[j];
        if contains(there, here) {
            if candidates[i].dependency == Dependency::Independent
                && independent_nested.is_some_and(|p| p.contains(&j))
            {
                return false;
            }
            let mut child = i;
            while let Some(p) = state[child].parent {
                if !matches!(candidates[child].dependency, Dependency::Nested { .. }) {
                    break;
                }
                if state[p].location == j {
                    return false;
                }
                child = p;
            }
            return true;
        }
        contains(here, there)
            || candidates[i]
                .hints
                .exclusive_family
                .is_some_and(|f| contests[j].family.contains(&f))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use EntityType as E;
    use clairmap_contracts::common::Span;

    fn location(block_id: &'static str, start: u32, end: u32) -> Location<'static> {
        Location {
            block_id,
            start,
            end,
        }
    }

    fn candidate(
        id: &'static str,
        entity_type: E,
        at: Location<'static>,
        confidence: f32,
    ) -> Candidate<'static> {
        let identity = match entity_type.id_scheme() {
            IdScheme::Deterministic => Identity::Deterministic(id),
            IdScheme::Random => Identity::Unanchored,
        };
        Candidate::new(
            SupportKey {
                mention_id: id,
                source: "rule",
            },
            Evidence {
                document_id: "doc",
                ir_revision: 7,
                location: at,
                parts: &[],
            },
            entity_type,
            identity,
            confidence,
        )
    }

    fn default_location() -> Location<'static> {
        location("one", 20, 40)
    }

    fn run<'a>(
        c: &[Candidate<'a>],
        locks: &ManualSelections<'a>,
        preview: &[E],
        fingerprint: u8,
    ) -> Outcome<'a> {
        let blocks = BTreeMap::from([
            ("one", 100),
            ("two", 100),
            ("three", 100),
            ("parent", 100),
            ("child", 100),
            ("nested", 100),
        ]);
        // 输出不借用块索引与预览数组；将它们限制在单次仲裁调用内。
        arbitrate(
            DocumentInput {
                document_id: "doc",
                ir_revision: 7,
                blocks: &blocks,
                ruleset_fingerprint: [fingerprint; 32],
                max_supports: 100,
                preview_types: preview,
            },
            c,
            locks,
        )
        .expect("合成输入")
    }

    fn automatic<'a>(c: &[Candidate<'a>]) -> Outcome<'a> {
        run(c, &ManualSelections::new(), &[], 1)
    }

    fn types(out: &Outcome<'_>) -> Vec<E> {
        out.winners
            .iter()
            .map(|w| w.representative.entity_type)
            .collect()
    }

    fn lock<'a>(c: &Candidate<'a>, parents: &'a [ParentBasis<'a>]) -> ManualSelections<'a> {
        BTreeMap::from([(
            selection_key(c),
            ManualSelection {
                mention_id: c.key.mention_id,
                entity_type: c.entity_type,
                parts: c.evidence.parts,
                identity: c.identity,
                binding: c.sibling_binding,
                parents,
            },
        )])
    }

    #[test]
    fn ext_012_six_context_conflicts_and_preview() {
        let at = default_location();
        let mut imei = candidate("mobile", E::MobileDeviceId, at, 0.4);
        let mut pan = candidate("card", E::BankCard, at, 0.9);
        imei.hints.structure = true;
        assert_eq!(
            types(&run(
                &[pan, imei],
                &ManualSelections::new(),
                &[E::MobileDeviceId],
                1
            )),
            [E::MobileDeviceId]
        );
        pan.flags.unsupported = true; // IMEI 键，或无任何明确卡号证据的 15 位数。
        assert!(automatic(&[imei, pan]).winners.is_empty());
        assert!(automatic(&[pan]).winners.is_empty());
        pan.flags.unsupported = false;
        pan.hints.structure = true;
        assert_eq!(types(&automatic(&[pan])), [E::BankCard]); // 明确的 15 位卡号。

        let mut secret = candidate("secret", E::Credential, at, 0.4);
        let mut hash = candidate("hash", E::PasswordHash, at, 0.9);
        secret.hints.structure = true;
        assert_eq!(types(&automatic(&[hash, secret])), [E::Credential]); // AppSecret、已验证的可逆密文。
        secret.hints.structure = false;
        hash.hints.structure = true;
        assert_eq!(types(&automatic(&[hash, secret])), [E::PasswordHash]);
        secret.flags.unsupported = true;
        hash.flags.unsupported = true;
        assert!(automatic(&[hash, secret]).winners.is_empty());

        let mut app = candidate("app-id", E::AppId, at, 0.9);
        let mut product = candidate("app-product", E::MobileApp, at, 0.99);
        app.hints.structure = true;
        product.flags.unsupported = true; // 只有标识，未验证产品锚点。
        assert_eq!(types(&automatic(&[product, app])), [E::AppId]);
        app.flags.unsupported = true; // Java package。
        assert!(automatic(&[product, app]).winners.is_empty());
        app.flags.unsupported = false;
        product.flags.unsupported = false;
        product.evidence.location = location("two", 10, 20);
        product.identity = Identity::Anchored("product-anchor");
        assert_eq!(types(&automatic(&[product, app])), [E::AppId, E::MobileApp]);

        let mut ip = candidate("ip", E::Ip, at, 0.9);
        let mut port = candidate("port", E::Service, at, 0.9);
        ip.flags.unsupported = true; // OID、版本键。
        port.flags.unsupported = true; // 时间键。
        assert!(automatic(&[ip, port]).winners.is_empty());
        ip.flags.unsupported = false;
        port.flags.unsupported = false;
        port.flags.unbound = true;
        assert_eq!(types(&automatic(&[port, ip])), [E::Ip]);
        port.flags.unbound = false;
        let parts = [MentionPart {
            block_id: "two".into(),
            span: Span { start: 0, end: 8 },
        }];
        port.evidence.parts = &parts;
        port.hints.structure = true;
        assert_eq!(types(&automatic(&[port, ip])), [E::Service]);

        let mut web = candidate("web", E::WebPath, at, 0.9);
        let mut file = candidate("file", E::FilePath, at, 0.2);
        file.hints.structure = true;
        assert_eq!(
            types(&run(
                &[web, file],
                &ManualSelections::new(),
                &[E::FilePath],
                1
            )),
            [E::FilePath]
        );
        web.flags.unsupported = true; // 本机路径。
        assert!(automatic(&[file, web]).winners.is_empty());
        web.flags.unsupported = false;
        web.hints.structure = true;
        assert_eq!(types(&automatic(&[file, web])), [E::WebPath]);
    }

    #[test]
    fn ext_012_qualification_before_ranking() {
        let at = default_location();
        let mut invalid: Vec<_> = [
            "partial",
            "unbound",
            "retired",
            "low",
            "pending",
            "unsupported",
            "invalid-id",
            "nan",
            "ambiguous",
            "old",
            "foreign",
            "bad-range",
        ]
        .map(|id| candidate(id, E::Phone, at, 1.0))
        .into();
        invalid[0].flags.partial = true;
        invalid[1].flags.unbound = true;
        invalid[2].flags.retired = true;
        invalid[3].flags.low_entropy = true;
        invalid[4].flags.worker_pending = true;
        invalid[5].flags.unsupported = true;
        invalid[6].identity = Identity::Deterministic("");
        invalid[7].confidence = f32::NAN;
        invalid[8].flags.ambiguous = true;
        invalid[9].evidence.ir_revision = 6;
        invalid[10].evidence.document_id = "other-doc";
        invalid[11].evidence.location.end = 110;
        let mut example = candidate("example", E::Phone, at, 1.0);
        example.flags.example = true;
        let ordinary = candidate("ordinary", E::Email, at, 0.31);
        invalid.extend([example, ordinary]);
        let result = automatic(&invalid);
        assert_eq!(types(&result), [E::Email]);
        assert_eq!(result.diagnostics.ineligible, 8);
        assert_eq!(result.diagnostics.ambiguous, 1);
        assert_eq!(result.diagnostics.invalid_evidence, 3);
        assert!(
            automatic(&[example]).winners[0]
                .representative
                .flags
                .example
        );
    }

    #[test]
    fn ext_012_exact_competition_full_ordered_parts_and_duplicate_supports() {
        let at = default_location();
        let parts = [
            MentionPart {
                block_id: "two".into(),
                span: Span { start: 0, end: 10 },
            },
            MentionPart {
                block_id: "three".into(),
                span: Span { start: 0, end: 10 },
            },
        ];
        let reversed = [parts[1].clone(), parts[0].clone()];
        let mut a = candidate("rule-id", E::Phone, at, 0.8);
        a.evidence.parts = &parts;
        let mut model = a;
        model.key = SupportKey {
            mention_id: "model-id",
            source: "model",
        };
        model.confidence = 0.5;
        let mut wrong_order = a;
        wrong_order.key.source = "wrong-order";
        wrong_order.evidence.parts = &reversed;
        wrong_order.confidence = 0.7;
        let mut other_identity = a;
        other_identity.key.source = "different-identity";
        other_identity.identity = Identity::Deterministic("different-id");
        other_identity.confidence = 0.6;
        let other_type = candidate("email", E::Email, at, 0.79);
        let mut input = [a, model, wrong_order, other_identity, other_type];
        let result = automatic(&input);
        assert_eq!(types(&result), [E::Phone]);
        assert_eq!(result.winners[0].supports, [model.key, a.key]);
        assert_eq!(result.winners[0].representative.evidence.parts, parts);
        input.reverse();
        assert!(result == automatic(&input));
    }

    #[test]
    fn ext_012_type_code_tie_and_no_context_double_count() {
        let at = default_location();
        let ip = candidate("aaa", E::Ip, at, 0.5);
        let mut domain = candidate("zzz", E::Domain, at, 0.5);
        assert_eq!(types(&automatic(&[ip, domain])), [E::Domain]); // 代码顺序和枚举顺序相反。
        domain.hints.context = true;
        domain.confidence = 0.2;
        assert_eq!(types(&automatic(&[ip, domain])), [E::Domain]);
        let mut better = ip;
        better.hints.context = true;
        assert_eq!(types(&automatic(&[better, domain])), [E::Ip]);
        better.hints.structure = true;
        better.confidence = 0.1;
        assert_eq!(types(&automatic(&[better, domain])), [E::Ip]);
    }

    #[test]
    fn ext_012_ordered_nested_chains_and_explicit_edges() {
        let parent = candidate("parent", E::ConnectionString, location("one", 0, 90), 0.1);
        let mut child = candidate("child", E::Credential, location("one", 8, 20), 0.9);
        child.dependency = Dependency::Nested {
            parent: parent.key,
            relation: NestedRelation::PartOf,
        };
        let mut service = candidate("service", E::Service, location("one", 21, 42), 0.8);
        service.dependency = Dependency::Nested {
            parent: parent.key,
            relation: NestedRelation::PointsTo,
        };
        let invalid_at = location("one", 80, 99);
        let mut invalid = candidate("outside", E::Credential, invalid_at, 1.0);
        invalid.dependency = child.dependency;
        let mut invalid_endpoint = candidate("endpoint", E::BankCard, location("one", 50, 55), 1.0);
        invalid_endpoint.dependency = child.dependency;
        let unmarked = candidate("contained", E::Domain, location("one", 46, 48), 1.0);
        let out = automatic(&[service, child, unmarked, invalid, invalid_endpoint, parent]);
        assert_eq!(
            types(&out),
            [E::ConnectionString, E::Credential, E::Service]
        );
        assert_eq!(
            out.relations,
            [
                RelationSupport {
                    relation: RelationType::PartOf,
                    from: child.key,
                    to: parent.key
                },
                RelationSupport {
                    relation: RelationType::PointsTo,
                    from: parent.key,
                    to: service.key
                },
            ]
        );
        assert_eq!(out.diagnostics.invalid_parent, 2);
    }

    #[test]
    fn ext_012_sibling_roles_chain_loses_only_dependent_support() {
        let mut parent = candidate("source", E::ConnectionString, location("one", 0, 16), 0.8);
        parent.sibling_binding = Some(SiblingBinding {
            group: "cfg",
            role: "source",
        });
        let mut child = candidate("shared", E::Credential, location("two", 0, 12), 0.5);
        child.sibling_binding = Some(SiblingBinding {
            group: "cfg",
            role: "password",
        });
        child.dependency = Dependency::Sibling {
            parent: parent.key,
            relation: NestedRelation::PartOf,
        };
        let mut independent = child;
        independent.key.source = "independent";
        independent.dependency = Dependency::Independent;
        let mut wrong_group = child;
        wrong_group.key.source = "bad-group";
        wrong_group.sibling_binding = Some(SiblingBinding {
            group: "other-cfg",
            role: "password",
        });
        let mut wrong_role = child;
        wrong_role.key.source = "bad-role";
        wrong_role.sibling_binding = Some(SiblingBinding {
            group: "cfg",
            role: "Source",
        });
        let result = automatic(&[child, parent, independent, wrong_group, wrong_role]);
        assert_eq!(result.relations.len(), 1);
        assert_eq!(result.winners[1].supports, [independent.key, child.key]);
        assert_eq!(result.diagnostics.invalid_parent, 2);
        let winner = candidate("alternate", E::Url, parent.evidence.location, 1.0);
        let result = automatic(&[child, parent, independent, winner]);
        assert_eq!(types(&result), [E::Url, E::Credential]);
        assert_eq!(result.winners[1].supports, [independent.key]);
        assert_eq!(result.diagnostics.inactive_parent, 1);
        assert!(result.relations.is_empty());
    }

    #[test]
    fn ext_012_sibling_credentials_use_pairing_relations_not_part_of() {
        let mut password = candidate("password", E::Credential, location("one", 0, 16), 0.8);
        password.sibling_binding = Some(SiblingBinding {
            group: "cfg",
            role: "password",
        });
        let mut account = candidate("account", E::Account, location("two", 0, 12), 0.8);
        account.sibling_binding = Some(SiblingBinding {
            group: "cfg",
            role: "username",
        });
        account.dependency = Dependency::Sibling {
            parent: password.key,
            relation: NestedRelation::PartOf,
        };
        let result = automatic(&[account, password]);
        assert_eq!(types(&result), [E::Credential, E::Account]);
        assert_eq!(
            result.relations,
            [RelationSupport {
                relation: RelationType::UsesCredential,
                from: account.key,
                to: password.key,
            }]
        );
        assert_eq!(
            result
                .relations
                .iter()
                .filter(|edge| edge.relation == RelationType::PartOf)
                .count(),
            0
        );
        let standalone = candidate("standalone", E::Credential, location("three", 0, 12), 0.8);
        let standalone_result = automatic(&[standalone]);
        assert_eq!(types(&standalone_result), [E::Credential]);
        assert!(standalone_result.relations.is_empty());

        let mut access_key = candidate("access-key", E::AccessKey, location("one", 0, 16), 0.8);
        access_key.sibling_binding = Some(SiblingBinding {
            group: "cloud",
            role: "access_key_id",
        });
        let mut secret = candidate("secret", E::Credential, location("two", 0, 12), 0.8);
        secret.sibling_binding = Some(SiblingBinding {
            group: "cloud",
            role: "secret_access_key",
        });
        secret.dependency = Dependency::Sibling {
            parent: access_key.key,
            relation: NestedRelation::PartOf,
        };
        let result = automatic(&[secret, access_key]);
        assert_eq!(types(&result), [E::AccessKey, E::Credential]);
        assert_eq!(
            result.relations,
            [RelationSupport {
                relation: RelationType::PairsWith,
                from: access_key.key,
                to: secret.key,
            }]
        );

        let mut unsupported_child = candidate("unsupported", E::Url, location("two", 0, 12), 0.8);
        unsupported_child.sibling_binding = Some(SiblingBinding {
            group: "cfg",
            role: "url",
        });
        unsupported_child.dependency = Dependency::Sibling {
            parent: password.key,
            relation: NestedRelation::PartOf,
        };
        let result = automatic(&[unsupported_child, password]);
        assert_eq!(types(&result), [E::Credential]);
        assert_eq!(result.diagnostics.invalid_parent, 1);
        assert!(result.relations.is_empty());
    }

    #[test]
    fn ext_012_all_relation_directions_publish_ontology_valid_edges() {
        let declarations = [
            NestedRelation::PartOf,
            NestedRelation::PointsTo,
            NestedRelation::ServedBy,
        ];
        let mut sequence = 0usize;
        let mut published = 0usize;
        for &parent_type in E::ALL.iter() {
            for &child_type in E::ALL.iter() {
                for &declared in &declarations {
                    for sibling in [false, true] {
                        let mapping = if sibling {
                            sibling_relation(parent_type, child_type, declared)
                        } else {
                            nested_relation(parent_type, child_type, declared)
                        };
                        let Some(mapping) = mapping else {
                            continue;
                        };

                        let parent_id =
                            Box::leak(format!("direction-parent-{sequence}").into_boxed_str());
                        let child_id =
                            Box::leak(format!("direction-child-{sequence}").into_boxed_str());
                        sequence += 1;
                        let parent_location = if sibling {
                            location("parent", 0, 100)
                        } else {
                            location("nested", 0, 100)
                        };
                        let child_location = if sibling {
                            location("child", 0, 10)
                        } else {
                            location("nested", 10, 20)
                        };
                        let mut parent = candidate(parent_id, parent_type, parent_location, 0.8);
                        let mut child = candidate(child_id, child_type, child_location, 0.8);
                        if sibling {
                            parent.sibling_binding = Some(SiblingBinding {
                                group: "direction-group",
                                role: "parent",
                            });
                            child.sibling_binding = Some(SiblingBinding {
                                group: "direction-group",
                                role: "child",
                            });
                            child.dependency = Dependency::Sibling {
                                parent: parent.key,
                                relation: declared,
                            };
                        } else {
                            child.dependency = Dependency::Nested {
                                parent: parent.key,
                                relation: declared,
                            };
                        }
                        let candidates = [parent, child];
                        let result = automatic(&candidates);
                        for edge in result.relations {
                            let from = candidates
                                .iter()
                                .find(|candidate| candidate.key == edge.from)
                                .expect("关系起点应来自候选")
                                .entity_type;
                            let to = candidates
                                .iter()
                                .find(|candidate| candidate.key == edge.to)
                                .expect("关系终点应来自候选")
                                .entity_type;
                            assert!(
                                edge.relation.allows(from, to),
                                "{parent_type:?} {declared:?} {child_type:?} sibling={sibling} 发布了非法方向 {from:?}->{to:?}"
                            );
                            assert_eq!(edge.relation, mapping.relation, "仲裁和声明的关系不一致");
                            assert_eq!(
                                (from, to),
                                mapping.endpoints(parent_type, child_type),
                                "{parent_type:?} {declared:?} {child_type:?} sibling={sibling} 方向不一致"
                            );
                            published += 1;
                        }
                    }
                }
            }
        }
        assert!(published > 0, "穷举没有放行任何关系");
    }

    #[test]
    fn ext_012_cyclic_siblings_and_stale_parent() {
        // 自引用与无法到达合法根的后代都不能出实体或边。
        let mut parent = candidate("p", E::ConnectionString, location("one", 0, 30), 0.8);
        let mut child = candidate("c", E::Credential, location("one", 5, 10), 0.9);
        parent.dependency = Dependency::Nested {
            parent: parent.key,
            relation: NestedRelation::PartOf,
        };
        child.dependency = Dependency::Nested {
            parent: parent.key,
            relation: NestedRelation::PartOf,
        };
        let result = automatic(&[parent, child]);
        assert!(result.winners.is_empty());
        assert_eq!(result.diagnostics.invalid_parent, 2);
        parent.dependency = Dependency::Independent;
        parent.evidence.ir_revision = 6;
        let result = automatic(&[parent, child]);
        assert!(result.winners.is_empty());
        assert_eq!(result.diagnostics.invalid_parent, 1);
        assert_eq!(result.diagnostics.invalid_evidence, 1);
    }

    #[test]
    fn ext_012_overlap_greedy_without_connected_component_collapse() {
        let mut a = candidate("a", E::Ip, location("one", 0, 10), 0.9);
        let mut b = candidate("b", E::Ip, location("one", 7, 22), 0.8);
        let mut c = candidate("c", E::Ip, location("one", 20, 30), 0.7);
        for candidate in [&mut a, &mut b, &mut c] {
            candidate.hints.exclusive_family = Some(OverlapFamily::AddressOrVersion);
        }
        let out = automatic(&[b, c, a]);
        assert_eq!(
            out.winners
                .iter()
                .map(|w| w.representative.key)
                .collect::<Vec<_>>(),
            [a.key, c.key]
        );
        b.hints.exclusive_family = None;
        assert_eq!(automatic(&[b, c, a]).winners.len(), 3);
        let cidr = candidate("cidr", E::Cidr, location("one", 8, 15), 0.5);
        assert_eq!(automatic(&[a, cidr]).winners.len(), 2);
    }

    #[test]
    fn ext_012_manual_selection_is_pending_until_the_same_basis_returns() {
        let at = default_location();
        let original = candidate("original", E::Phone, at, 0.1);
        let fallback = candidate("fallback", E::Email, at, 0.99);
        let key = selection_key(&original);
        let locks = lock(&original, &[]);
        let first = run(&[fallback, original], &locks, &[], 1);
        assert_eq!(types(&first), [E::Phone]);
        assert_eq!(
            first.selections[&key],
            SelectionState::Selected(original.key)
        );
        let mut rebound = original;
        rebound.identity = Identity::Deterministic("unrelated");
        let second = run(&[rebound, fallback], &locks, &[], 2);
        assert!(second.winners.is_empty());
        assert_eq!(second.selections[&key], SelectionState::Pending);
        assert_eq!(second.ruleset_fingerprint, [2; 32]);
        assert_eq!(second.revision, ARBITRATION_REVISION);
        assert_eq!(second.ir_revision, 7);
        let mut model = original;
        model.key = SupportKey {
            mention_id: "model",
            source: "model",
        };
        let third = run(&[fallback, model], &locks, &[], 3);
        assert_eq!(third.selections[&key], SelectionState::Selected(model.key));
        let mut moved = fallback;
        moved.evidence.location.block_id = "two";
        let fourth = run(&[moved], &locks, &[], 4);
        assert_eq!(types(&fourth), [E::Email]);
        assert_eq!(fourth.selections[&key], SelectionState::Pending);
        assert_eq!(types(&automatic(&[fallback, original])), [E::Email]);
    }

    #[test]
    fn ext_012_wechat_phone_is_explicit_and_kept_by_manual_choice() {
        let at = default_location();
        let mut wechat = candidate("wechat", E::SocialAccount, at, 0.9);
        let mut phone = candidate("phone", E::Phone, at, 0.8);
        let third = candidate("unrelated", E::Email, at, 0.7);
        assert_eq!(
            types(&automatic(&[phone, wechat, third])),
            [E::SocialAccount]
        );
        wechat.hints.wechat_phone = Some("verified-pair");
        assert_eq!(
            types(&automatic(&[phone, wechat, third])),
            [E::SocialAccount]
        );
        phone.hints.wechat_phone = Some("verified-pair");
        let result = run(&[phone, wechat, third], &lock(&phone, &[]), &[], 7);
        assert_eq!(types(&result), [E::Phone, E::SocialAccount]);
        assert_eq!(
            result.relations,
            [RelationSupport {
                relation: RelationType::BoundTo,
                from: wechat.key,
                to: phone.key
            }]
        );
        let mut better_support = wechat;
        better_support.confidence = 0.95;
        better_support.key.source = "untagged";
        better_support.hints.wechat_phone = None;
        wechat.confidence = 0.7;
        let with_duplicate = automatic(&[wechat, better_support, phone]);
        assert_eq!(types(&with_duplicate), [E::Phone, E::SocialAccount]);
        assert_eq!(
            with_duplicate.relations,
            [RelationSupport {
                relation: RelationType::BoundTo,
                from: wechat.key,
                to: phone.key
            }]
        );
        wechat.flags.partial = true;
        assert_eq!(types(&automatic(&[phone, wechat, third])), [E::Phone]);
    }

    #[test]
    fn ext_012_nested_duplicates_and_losing_parent_do_not_borrow_edges() {
        let at = location("one", 0, 70);
        let parent = candidate("p", E::Url, at, 0.8);
        let mut child = candidate("child", E::Credential, location("one", 10, 20), 0.9);
        child.dependency = Dependency::Nested {
            parent: parent.key,
            relation: NestedRelation::PartOf,
        };
        let mut independent = child;
        independent.key.source = "separate";
        independent.dependency = Dependency::Independent;
        let result = automatic(&[parent, child, independent]);
        assert_eq!(result.winners[1].supports, [child.key, independent.key]);
        assert_eq!(result.relations.len(), 1);
        let competing = candidate("parent-winner", E::ConnectionString, at, 0.99);
        let result = automatic(&[parent, competing, independent, child]);
        assert_eq!(types(&result), [E::ConnectionString, E::Credential]);
        assert_eq!(result.winners[1].supports, [independent.key]);
        assert!(result.relations.is_empty());
    }

    #[test]
    fn ext_012_verified_roles_do_not_open_a_different_type_slot() {
        let at = default_location();
        let mut local = candidate("local", E::Account, at, 0.8);
        local.slot = Slot::Verified("local-role");
        let mut remote = candidate("remote", E::Account, at, 0.7);
        remote.slot = Slot::Verified("remote-role");
        let mut email = candidate("email", E::Email, at, 0.6);
        email.slot = Slot::Verified("different-role");
        assert_eq!(
            types(&automatic(&[local, remote, email])),
            [E::Account, E::Account]
        );
        remote.slot = local.slot;
        assert_eq!(types(&automatic(&[local, remote, email])), [E::Account]);
        let mut unverified = local;
        unverified.key.source = "ordinary";
        unverified.slot = Slot::Default;
        unverified.confidence = 0.95;
        let result = automatic(&[unverified, local, remote, email]);
        assert_eq!(types(&result), [E::Account]);
        assert_eq!(result.winners[0].supports, [unverified.key]);
    }

    #[test]
    fn ext_012_manual_parent_chain_must_match_all_verified_ancestors() {
        // 当前本体的三个依赖关系端点没有深链；在验证完成后的状态上隔离测试逐层匹配。
        let root = candidate("root", E::ConnectionString, location("one", 0, 70), 0.8);
        let mut middle = candidate("middle", E::Service, location("one", 10, 40), 0.8);
        let mut leaf = candidate("leaf", E::Credential, location("one", 15, 20), 0.8);
        middle.dependency = Dependency::Nested {
            parent: root.key,
            relation: NestedRelation::PointsTo,
        };
        leaf.dependency = Dependency::Nested {
            parent: middle.key,
            relation: NestedRelation::PartOf,
        };
        let basis = [parent_basis(&leaf, &middle), parent_basis(&middle, &root)];
        let m = lock(&leaf, &basis);
        let m = &m[&selection_key(&leaf)];
        let state = [
            State::default(),
            State {
                parent: Some(0),
                depth: 1,
                ..State::default()
            },
            State {
                parent: Some(1),
                depth: 2,
                ..State::default()
            },
        ];
        assert!(matches_selection(2, &[root, middle, leaf], &state, m));
        let mut rebound = root;
        rebound.identity = Identity::Deterministic("rebound-root");
        assert!(!matches_selection(2, &[rebound, middle, leaf], &state, m));
    }

    #[test]
    fn ext_012_limits_and_duplicate_source_keys_fail_without_truncation() {
        let c = candidate("first", E::Phone, default_location(), 0.8);
        let blocks = BTreeMap::from([("one", 100)]);
        let input = |limit| DocumentInput {
            document_id: "doc",
            ir_revision: 7,
            blocks: &blocks,
            ruleset_fingerprint: [0; 32],
            max_supports: limit,
            preview_types: &[],
        };
        assert!(matches!(
            arbitrate(input(0), &[c], &ManualSelections::new()),
            Err(InputError::Limit)
        ));
        assert!(matches!(
            arbitrate(input(2), &[c, c], &ManualSelections::new()),
            Err(InputError::DuplicateSupportKey)
        ));
    }
}
