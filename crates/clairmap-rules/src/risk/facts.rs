//! 借用同一项目快照里的事实。携带资料值的视图不实现 Debug。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::classify::Sensitivity;
use clairmap_contracts::common::Span;
use clairmap_contracts::extract_cmd::ConfidenceBand;
use clairmap_contracts::finding::{EvidenceBlock, EvidenceRef, EvidenceRole, FindingEvidence};
use clairmap_contracts::ir::{ExternalRefKind, HiddenReason, TextOrigin};
use clairmap_contracts::location::EvidenceRevision;
use clairmap_contracts::ontology::{AttributePair, EntityType as E, RelationType as R, Source};

#[derive(Clone, Copy)]
pub struct EntityFact<'a> {
    pub basis_id: &'a str,
    pub canonical_id: &'a str,
    pub kind: E,
    /// 供账号、组、手机号与地址的判定使用，秘密不从这里读取。
    pub value: Option<&'a str>,
    pub attributes: &'a [AttributePair],
    pub rejected: bool,
    pub confirmed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RecordRole {
    Account,
    Target,
}

#[derive(Clone, Copy)]
pub struct MentionFact<'a> {
    pub id: &'a str,
    pub document: &'a str,
    pub block: &'a str,
    pub span: Span,
    pub revision: &'a EvidenceRevision,
    pub basis_entity: Option<&'a str>,
    /// 来源已确认连接串是否携带认证秘密时提供；缺省时用合格子提及或组成关系推断。
    pub connection_has_password: Option<bool>,
    /// 文本型地址、手机号等非秘密候选可在没有实体时提供这个值。
    pub value: Option<&'a str>,
    pub kind: E,
    pub confidence: f32,
    pub source: Source,
    pub origin: TextOrigin,
    pub attributes: &'a [AttributePair],
    pub live: bool,
    pub rejected: bool,
    pub strict: bool,
    pub hidden: Option<HiddenReason>,
    pub block_kind: EvidenceBlock,
    pub parent: Option<&'a str>,
    pub record: Option<&'a str>,
    pub record_role: Option<RecordRole>,
}

#[derive(Clone, Copy)]
pub struct RelationFact<'a> {
    pub id: &'a str,
    pub kind: R,
    pub from: &'a str,
    pub to: &'a str,
    pub documents: &'a [&'a str],
    pub attributes: &'a [AttributePair],
    pub rejected: bool,
}

#[derive(Clone, Copy)]
pub struct DocumentFact<'a> {
    pub id: &'a str,
    pub sensitivity: Option<Sensitivity>,
}

#[derive(Clone, Copy)]
pub struct ExternalFact<'a> {
    pub document: &'a str,
    pub kind: ExternalRefKind,
    pub block_id: Option<&'a str>,
    pub target: &'a str,
    pub entity_id: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeakTier {
    VendorDefault,
    Dictionary,
}

/// 词典查找使用当前全局、项目层合并后的视图。
pub trait RiskDictionaries {
    fn weak_tier(&self, value: &str) -> Option<WeakTier>;
    fn internal_domain(&self, host: &str) -> bool;
    fn platform_owned(&self, host: &str) -> bool;
}

pub trait PasswordValues {
    fn password(&self, basis_id: &str) -> Option<&str>;
}

#[derive(Clone, Copy)]
pub struct AccountSupportFact<'a> {
    pub username: Option<&'a str>,
    pub scoped: bool,
    pub privileged: bool,
    pub cloud_console: bool,
}

impl<'a> AccountSupportFact<'a> {
    pub fn from_value(value: Option<&'a str>, attributes: &[AttributePair]) -> Self {
        Self {
            username: value.map(super::graph::username),
            scoped: value.is_some_and(|value| !value.starts_with("?doc:") && value.contains('@'))
                && !crate::engine::support::read(attributes)
                    .is_some_and(|hint| hint.scope_from_password_note),
            privileged: attr(attributes, "privileged") == Some("true"),
            cloud_console: attr(attributes, "account_kind") == Some("cloud_console"),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Facts<'a> {
    pub entities: &'a [EntityFact<'a>],
    pub mentions: &'a [MentionFact<'a>],
    pub relations: &'a [RelationFact<'a>],
    pub documents: &'a [DocumentFact<'a>],
    pub external_refs: &'a [ExternalFact<'a>],
    pub organization_names: &'a [&'a str],
    pub dictionaries: Option<&'a dyn RiskDictionaries>,
    /// 仅弱口令检测器调用，键为凭据的基础实体 ID。
    pub password: Option<&'a dyn PasswordValues>,
    /// 有该规范账号键时，名称判定只使用这里的当前合格支持。
    pub account_supports: Option<&'a BTreeMap<&'a str, Vec<AccountSupportFact<'a>>>>,
}

pub(super) type Mention<'a> = &'a MentionFact<'a>;
pub(super) type Entity<'a> = &'a EntityFact<'a>;
pub(super) type Relation<'a> = &'a RelationFact<'a>;

pub(super) fn attr<'a>(attrs: &'a [AttributePair], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|a| a.name == name)
        .map(|a| a.value.as_str())
}

impl MentionFact<'_> {
    pub(super) fn example(&self) -> bool {
        attr(self.attributes, "example") == Some("true")
    }

    pub(super) fn evidence(&self, role: EvidenceRole) -> FindingEvidence {
        evidence(
            EvidenceRef::Mention {
                mention_id: self.id.into(),
                document_id: self.document.into(),
                block_id: self.block.into(),
                span: self.span,
                revision: self.revision.clone(),
            },
            role,
            EvidenceMeta {
                hidden: self.hidden,
                block_kind: Some(self.block_kind),
                source: Some(self.source),
                origin: Some(self.origin),
                band: Some(ConfidenceBand::of(self.confidence)),
            },
        )
    }
}

#[derive(Default)]
pub(super) struct EvidenceMeta {
    pub hidden: Option<HiddenReason>,
    pub block_kind: Option<EvidenceBlock>,
    pub source: Option<Source>,
    pub origin: Option<TextOrigin>,
    pub band: Option<ConfidenceBand>,
}

pub(super) fn evidence(
    reference: EvidenceRef,
    role: EvidenceRole,
    meta: EvidenceMeta,
) -> FindingEvidence {
    FindingEvidence {
        role,
        reference,
        hidden: meta.hidden,
        block_kind: meta.block_kind,
        subkind: None,
        source: meta.source,
        origin: meta.origin,
        band: meta.band,
        first_seen: None,
        retired: false,
        unavailable: false,
        unplaced: false,
    }
}

pub(super) fn entity_key(mention: Mention<'_>) -> &str {
    mention.basis_entity.unwrap_or(mention.id)
}

pub(super) struct Index<'a> {
    pub facts: Facts<'a>,
    pub entities: BTreeMap<&'a str, Entity<'a>>,
    pub canonical_entities: BTreeMap<&'a str, Vec<Entity<'a>>>,
    pub mentions: BTreeMap<&'a str, Mention<'a>>,
    pub grouped: BTreeMap<(E, &'a str), Vec<Mention<'a>>>,
    pub by_document: BTreeMap<&'a str, Vec<Mention<'a>>>,
    pub records: BTreeMap<(&'a str, &'a str), Vec<Mention<'a>>>,
    pub adjacent: BTreeMap<&'a str, Vec<Relation<'a>>>,
    pub documents: BTreeMap<&'a str, &'a DocumentFact<'a>>,
    pub components: BTreeMap<&'a str, Vec<Mention<'a>>>,
}

impl<'a> Index<'a> {
    pub fn new(facts: Facts<'a>) -> Self {
        let mut index = Self {
            facts,
            entities: facts
                .entities
                .iter()
                .map(|item| (item.basis_id, item))
                .collect(),
            canonical_entities: BTreeMap::new(),
            mentions: facts.mentions.iter().map(|item| (item.id, item)).collect(),
            grouped: BTreeMap::new(),
            by_document: BTreeMap::new(),
            records: BTreeMap::new(),
            adjacent: BTreeMap::new(),
            documents: facts.documents.iter().map(|item| (item.id, item)).collect(),
            components: BTreeMap::new(),
        };
        for item in index.entities.values().filter(|e| !e.rejected) {
            index
                .canonical_entities
                .entry(item.canonical_id)
                .or_default()
                .push(item);
        }
        for item in index.mentions.values().copied() {
            let key = index.canonical(entity_key(item));
            index
                .grouped
                .entry((item.kind, key))
                .or_default()
                .push(item);
            index
                .by_document
                .entry(item.document)
                .or_default()
                .push(item);
            if let Some(record) = item.record {
                index
                    .records
                    .entry((item.document, record))
                    .or_default()
                    .push(item);
            }
            if let Some(parent) = item.parent {
                index.components.entry(parent).or_default().push(item);
            }
        }
        let mut relations: Vec<_> = facts.relations.iter().filter(|r| !r.rejected).collect();
        relations.sort_unstable_by_key(|r| r.id);
        for relation in relations {
            let from = index.canonical(relation.from);
            let to = index.canonical(relation.to);
            index.adjacent.entry(from).or_default().push(relation);
            if from != to {
                index.adjacent.entry(to).or_default().push(relation);
            }
        }
        index
    }

    pub fn canonical(&self, id: &'a str) -> &'a str {
        self.entities
            .get(id)
            .map_or(id, |entity| entity.canonical_id)
    }

    pub fn entity(&self, id: &str) -> Option<Entity<'a>> {
        self.entities
            .get(id)
            .copied()
            .filter(|e| !e.rejected)
            .or_else(|| self.canonical_entities.get(id)?.first().copied())
    }

    fn current_account_supports(&self, id: &str) -> Option<&'a [AccountSupportFact<'a>]> {
        self.facts.account_supports?.get(id).map(Vec::as_slice)
    }

    pub fn account_supports(&self, id: &str) -> impl Iterator<Item = AccountSupportFact<'a>> + '_ {
        let current = self.current_account_supports(id);
        current.into_iter().flatten().copied().chain(
            self.canonical_entities
                .get(id)
                .filter(|_| current.is_none())
                .into_iter()
                .flatten()
                .map(|entity| AccountSupportFact::from_value(entity.value, entity.attributes)),
        )
    }

    pub fn weak_password_usernames(&self, id: &str) -> impl Iterator<Item = &'a str> + '_ {
        let current = self.current_account_supports(id);
        let representative = current
            .is_none()
            .then(|| self.entity(id)?.value.map(super::graph::username))
            .flatten();
        current
            .into_iter()
            .flatten()
            .filter_map(|support| support.username)
            .chain(representative)
    }

    pub fn state_allows(&self, item: Mention<'_>) -> bool {
        item.live
            && !item.rejected
            && !item
                .basis_entity
                .is_some_and(|id| self.entities.get(id).is_none_or(|entity| entity.rejected))
    }

    pub fn usable(&self, item: Mention<'_>) -> bool {
        self.state_allows(item)
            && attr(item.attributes, "partial") != Some("true")
            && item.confidence.is_finite()
            && (0.0..=1.0).contains(&item.confidence)
    }

    pub fn qualified(&self, item: Mention<'_>) -> bool {
        self.usable(item) && !item.example()
    }

    pub fn property(&self, item: Mention<'a>, name: &str) -> Option<&'a str> {
        attr(item.attributes, name)
            .or_else(|| attr(self.entities.get(item.basis_entity?)?.attributes, name))
    }

    pub fn relations(&self, id: &'a str) -> impl Iterator<Item = Relation<'a>> + '_ {
        self.adjacent
            .get(self.canonical(id))
            .into_iter()
            .flatten()
            .copied()
            .filter(|r| self.entity(r.from).is_some() && self.entity(r.to).is_some())
    }

    pub fn record(&self, mention: Mention<'a>) -> impl Iterator<Item = Mention<'a>> + '_ {
        mention
            .record
            .and_then(|r| self.records.get(&(mention.document, r)))
            .into_iter()
            .flatten()
            .copied()
            .filter(|m| self.qualified(m))
    }

    pub fn supported(&self, kind: E, id: &'a str) -> Vec<Mention<'a>> {
        self.supported_in(kind, id, false)
    }

    pub fn supported_in(&self, kind: E, id: &'a str, example: bool) -> Vec<Mention<'a>> {
        self.grouped
            .get(&(kind, self.canonical(id)))
            .into_iter()
            .flatten()
            .copied()
            .filter(|m| self.usable(m) && m.example() == example)
            .collect()
    }

    /// 记录里的角色必须指向唯一的规范实体。
    pub fn record_role(&self, mention: Mention<'a>, role: RecordRole) -> Option<Mention<'a>> {
        let mut matching = self
            .record(mention)
            .filter(|m| m.record_role == Some(role) && m.basis_entity.is_some());
        let first = matching.next()?;
        let id = self.canonical(entity_key(first));
        matching
            .all(|item| self.canonical(entity_key(item)) == id)
            .then_some(first)
    }

    pub fn basis_ids(&self, mentions: &[Mention<'a>]) -> BTreeSet<&'a str> {
        mentions.iter().filter_map(|m| m.basis_entity).collect()
    }
}
