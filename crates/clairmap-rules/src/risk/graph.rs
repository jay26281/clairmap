//! 发现所需的关系方向、最多两跳的影响范围及独立记录信号。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::finding::{
    EvidenceRef, EvidenceRole, FindingEvidence, FindingSignal as S, ImpactRef, ImpactRole,
};
use clairmap_contracts::ontology::{EntityType as E, RelationType as R};
use clairmap_contracts::riskpack::{Detector, RiskRule};

use super::facts::{Entity, Index, Mention, RecordRole, attr, entity_key, evidence};
use super::pack::LoadedRiskPack;

pub(super) fn is_secret(kind: E) -> bool {
    super::pack::SECRET_TYPES.contains(&kind) || kind == E::PasswordHash
}

pub(super) fn eligible_secret<'a>(index: &Index<'a>, mention: Mention<'a>) -> bool {
    match mention.kind {
        E::Credential => !matches!(
            attr(mention.attributes, "credential_kind").or_else(|| attr(
                index.entity(entity_key(mention))?.attributes,
                "credential_kind"
            )),
            Some("pin" | "cvv")
        ),
        E::ConnectionString => connection_has_password(index, mention),
        kind => is_secret(kind),
    }
}

fn connection_has_password<'a>(index: &Index<'a>, mention: Mention<'a>) -> bool {
    if let Some(has_password) = mention.connection_has_password {
        return has_password;
    }
    let component = |child: Mention<'a>| {
        child.kind == E::Credential
            && child.document == mention.document
            && index.usable(child)
            && child.example() == mention.example()
            && eligible_secret(index, child)
    };
    if index
        .components
        .get(mention.id)
        .is_some_and(|children| children.iter().copied().any(component))
    {
        return true;
    }
    let parent = index.canonical(entity_key(mention));
    index.relations(parent).any(|relation| {
        relation.kind == R::PartOf
            && index.canonical(relation.to) == parent
            && (relation.documents.is_empty() || relation.documents.contains(&mention.document))
            && index
                .supported_in(E::Credential, relation.from, mention.example())
                .into_iter()
                .any(component)
    })
}

pub(super) fn is_target(kind: E) -> bool {
    matches!(
        kind,
        E::BusinessSystem
            | E::Host
            | E::Service
            | E::Database
            | E::Ip
            | E::Domain
            | E::Url
            | E::FileShare
            | E::Wifi
            | E::AdDomain
            | E::MobileApp
            | E::MiniProgram
            | E::OfficialAccount
            | E::CloudAccount
            | E::CodeRepo
            | E::K8sCluster
            | E::ObjectBucket
            | E::CloudResource
            | E::ChatGroup
    )
}

pub(super) fn client_asset(entity: Entity<'_>) -> bool {
    attr(entity.attributes, "scope") != Some("platform_owned")
        && matches!(
            attr(entity.attributes, "party"),
            None | Some("unknown" | "client")
        )
}

pub(super) fn username(value: &str) -> &str {
    let value = value
        .strip_prefix("?doc:")
        .and_then(|scope| scope.split_once('#').map(|(_, user)| user))
        .unwrap_or(value);
    let user = value.rsplit_once('@').map_or(value, |(user, _)| user);
    user.rsplit('\\').next().unwrap_or(user)
}

pub(super) type Privileges<'a> = BTreeMap<&'a str, Vec<S>>;

pub(super) fn privileged_accounts<'a, 'rule>(
    index: &Index<'a>,
    pack: &LoadedRiskPack,
    rules: impl Iterator<Item = &'rule RiskRule>,
) -> Privileges<'a> {
    let rules: Vec<_> = rules
        .filter(|r| r.detector == Detector::PrivilegedAccount)
        .collect();
    let mut result = BTreeMap::new();
    for (&(kind, id), mentions) in &index.grouped {
        if kind != E::Account || !mentions.iter().any(|m| index.qualified(m)) {
            continue;
        }
        if !index.canonical_entities.contains_key(id) {
            continue;
        }
        let mut signals = Vec::new();
        if index
            .account_supports(id)
            .any(|support| attr(support.attributes, "privileged") == Some("true"))
            || mentions
                .iter()
                .any(|m| index.qualified(m) && attr(m.attributes, "privileged") == Some("true"))
        {
            signals.push(S::PrivilegedAttr);
        }
        for rule in &rules {
            signals.extend(privilege_signals(index, pack, rule, id));
        }
        signals.sort_unstable();
        signals.dedup();
        if !signals.is_empty() {
            result.insert(id, signals);
        }
    }
    result
}

fn listed(value: &str, list: &[String]) -> bool {
    let folded = value.to_lowercase();
    list.iter().any(|entry| entry.to_lowercase() == folded)
}

fn matching_part(user: &str, entries: &[String]) -> bool {
    let user = user.to_lowercase();
    let mut parts = user
        .split(|c: char| !c.is_alphabetic())
        .filter(|part| !part.is_empty());
    parts.any(|part| {
        entries.iter().any(|entry| {
            entry == part
                || (entry.len() >= 4
                    && part
                        .strip_suffix(entry)
                        .is_some_and(|prefix| !prefix.is_empty() && prefix.len() <= 8))
        })
    })
}

fn privilege_signals<'a>(
    index: &Index<'a>,
    pack: &LoadedRiskPack,
    rule: &RiskRule,
    id: &'a str,
) -> Vec<S> {
    let refs = &rule.lists;
    let names: Vec<_> = index
        .account_supports(id)
        .filter_map(|support| support.value.map(username))
        .collect();
    let root_account = index.account_supports(id).any(|support| {
        attr(support.attributes, "account_kind") == Some("cloud_console")
            && support
                .value
                .is_some_and(|name| username(name).eq_ignore_ascii_case("root"))
    });
    let name_signal = if root_account
        || names
            .iter()
            .any(|name| listed(name, pack.entries(refs.strong_names.as_deref())))
    {
        Some(S::NameStrong)
    } else if names
        .iter()
        .any(|name| listed(name, pack.entries(refs.product_names.as_deref())))
    {
        Some(S::NameProduct)
    } else if names
        .iter()
        .any(|name| matching_part(name, pack.entries(refs.name_parts.as_deref())))
    {
        Some(S::NamePattern)
    } else {
        None
    };
    let admin = index.relations(id).any(|relation| {
        index.canonical(relation.from) == id
            && match relation.kind {
                R::MemberOf => index.entity(relation.to).is_some_and(|group| {
                    group.kind == E::UserGroup
                        && group.value.is_some_and(|name| {
                            listed(name, pack.entries(refs.admin_groups.as_deref()))
                        })
                }),
                R::HasPermission => matches!(
                    attr(relation.attributes, "permission"),
                    Some("admin" | "owner")
                ),
                _ => false,
            }
    });
    name_signal
        .into_iter()
        .chain(admin.then_some(S::AdminGroup))
        .collect()
}

#[derive(Default)]
pub(super) struct Impact<'a> {
    pub accounts: BTreeMap<&'a str, BTreeSet<&'a str>>,
    pub targets: BTreeMap<&'a str, Entity<'a>>,
    pub secrets: BTreeMap<&'a str, Entity<'a>>,
    pub relations: BTreeSet<&'a str>,
    pub support: BTreeMap<&'a str, Mention<'a>>,
    pub record_target: bool,
    pub exploitable: bool,
    pub bound_secret: bool,
}

impl<'a> Impact<'a> {
    pub fn secret(index: &Index<'a>, id: &'a str, mentions: &[Mention<'a>]) -> Self {
        let mut result = Self::default();
        for relation in index.relations(id) {
            let from = index.canonical(relation.from);
            let to = index.canonical(relation.to);
            match relation.kind {
                R::UsesCredential
                    if to == id && index.entity(from).is_some_and(|e| e.kind == E::Account) =>
                {
                    result
                        .accounts
                        .entry(from)
                        .or_default()
                        .extend(relation.documents.iter().copied());
                    // 绑定证据没有标注资料时，不能用它主张资料级复用。
                    result.relations.insert(relation.id);
                }
                R::AuthenticatesTo
                    if from == id && index.entity(to).is_some_and(|e| e.kind == E::Account) =>
                {
                    result
                        .accounts
                        .entry(to)
                        .or_default()
                        .extend(relation.documents.iter().copied());
                    result.relations.insert(relation.id);
                }
                R::PointsTo | R::AuthenticatesTo if from == id => {
                    result.add_target(index, to, relation.id);
                }
                R::PartOf
                    if from == id
                        && index
                            .entity(to)
                            .is_some_and(|e| e.kind == E::ConnectionString) =>
                {
                    result.connection_targets(index, to);
                }
                _ => {}
            }
        }
        for &mention in mentions {
            if let Some(parent) = mention
                .parent
                .and_then(|parent| index.mentions.get(parent).copied())
                && parent.kind == E::ConnectionString
                && index.qualified(parent)
            {
                result.connection_targets(index, index.canonical(entity_key(parent)));
            }
            let account = index
                .record_role(mention, RecordRole::Account)
                .filter(|m| m.kind == E::Account);
            if let Some(account) = account {
                result
                    .accounts
                    .entry(index.canonical(entity_key(account)))
                    .or_default()
                    .insert(mention.document);
                result.support.insert(account.id, account);
            }
            if let Some(target) = index.record_role(mention, RecordRole::Target)
                && let Some(entity) = index
                    .entity(entity_key(target))
                    .filter(|e| is_target(e.kind))
            {
                result.targets.insert(entity.canonical_id, entity);
                result.support.insert(target.id, target);
                result.record_target |= client_asset(entity);
                result.exploitable |= account.is_some() && client_asset(entity);
            }
        }
        let accounts: Vec<_> = result.accounts.keys().copied().collect();
        for account in accounts {
            result.account_targets(index, account);
        }
        result
    }

    pub fn account(index: &Index<'a>, id: &'a str, mentions: &[Mention<'a>]) -> Self {
        let mut result = Self::default();
        result.account_targets(index, id);
        for relation in index.relations(id) {
            if index.canonical(relation.from) == id
                && relation.kind == R::UsesCredential
                && let Some(entity) = index.entity(relation.to).filter(|e| is_secret(e.kind))
                && index
                    .supported(entity.kind, entity.canonical_id)
                    .iter()
                    .any(|m| eligible_secret(index, m))
            {
                result.secrets.insert(entity.canonical_id, entity);
                result.bound_secret = true;
                result.relations.insert(relation.id);
            }
        }
        for &mention in mentions {
            let mut client_target = false;
            if let Some(target) = index.record_role(mention, RecordRole::Target)
                && let Some(entity) = index
                    .entity(entity_key(target))
                    .filter(|e| is_target(e.kind))
            {
                result.targets.insert(entity.canonical_id, entity);
                result.support.insert(target.id, target);
                client_target = client_asset(entity);
                result.record_target |= client_target;
            }
            if !index
                .record_role(mention, RecordRole::Account)
                .is_some_and(|account| index.canonical(entity_key(account)) == id)
            {
                continue;
            }
            let mut secrets = index.record(mention).filter(|m| eligible_secret(index, m));
            if let Some(secret) = secrets.next()
                && secrets
                    .all(|m| index.canonical(entity_key(m)) == index.canonical(entity_key(secret)))
            {
                result.bound_secret = true;
                result.exploitable |= client_target;
                result.support.insert(secret.id, secret);
                if let Some(secret) = index.entity(entity_key(secret)) {
                    result.secrets.insert(secret.canonical_id, secret);
                }
            }
        }
        result
    }

    fn add_target(&mut self, index: &Index<'a>, id: &'a str, relation: &'a str) {
        if let Some(entity) = index.entity(id).filter(|e| is_target(e.kind)) {
            self.targets.insert(entity.canonical_id, entity);
            self.relations.insert(relation);
        }
    }

    fn account_targets(&mut self, index: &Index<'a>, id: &'a str) {
        for relation in index.relations(id) {
            if index.canonical(relation.to) == id && relation.kind == R::HasAccount {
                self.add_target(index, relation.from, relation.id);
            }
        }
    }

    fn connection_targets(&mut self, index: &Index<'a>, id: &'a str) {
        for relation in index.relations(id) {
            if index.canonical(relation.from) == id && relation.kind == R::PointsTo {
                self.add_target(index, relation.to, relation.id);
            }
        }
    }

    pub fn non_client_only(&self, keep_platform_secrets: bool) -> bool {
        !self.targets.is_empty()
            && self.targets.values().all(|e| {
                !client_asset(e)
                    && !(keep_platform_secrets
                        && attr(e.attributes, "scope") == Some("platform_owned")
                        && matches!(
                            attr(e.attributes, "party"),
                            None | Some("unknown" | "client")
                        ))
            })
    }

    pub fn client_accounts(&self, index: &Index<'_>) -> impl Iterator<Item = &'a str> {
        self.accounts
            .keys()
            .copied()
            .filter(|id| index.entity(id).is_some_and(client_asset))
    }

    pub fn client_targets(&self) -> impl Iterator<Item = Entity<'a>> {
        self.targets.values().copied().filter(|e| client_asset(e))
    }

    pub fn test_environment(&self) -> bool {
        self.client_targets()
            .any(|e| matches!(attr(e.attributes, "environment"), Some("test" | "dev")))
    }

    pub fn references(&self, index: &Index<'a>) -> Vec<ImpactRef> {
        self.accounts
            .keys()
            .filter_map(|id| index.entity(id).map(|e| impact(e, ImpactRole::Account)))
            .chain(self.targets.values().map(|e| impact(e, ImpactRole::Target)))
            .chain(self.secrets.values().map(|e| impact(e, ImpactRole::Secret)))
            .collect()
    }

    pub fn evidence(&self) -> Vec<FindingEvidence> {
        self.relations
            .iter()
            .map(|id| {
                evidence(
                    EvidenceRef::Relation {
                        relation_id: (*id).into(),
                    },
                    EvidenceRole::Support,
                    Default::default(),
                )
            })
            .chain(
                self.support
                    .values()
                    .map(|m| m.evidence(EvidenceRole::Support)),
            )
            .collect()
    }
}

pub(super) fn impact(entity: Entity<'_>, role: ImpactRole) -> ImpactRef {
    ImpactRef {
        id: entity.canonical_id.into(),
        entity_type: Some(entity.kind),
        role,
        client_asset: client_asset(entity),
    }
}
