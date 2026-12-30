//! 明文凭据、口令复用、高权限账号、默认或弱口令，以及口令哈希。

use core::net::IpAddr;
use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::finding::{
    EvidenceRef, EvidenceRole, ExclusionReason as X, FindingSignal as S, ImpactRole,
    SeverityFactor as F,
};
use clairmap_contracts::ontology::{EntityType as E, RelationType as R};

use super::facts::{Index, Mention, evidence};
use super::graph::{Impact, Privileges, eligible_secret};
use super::{Candidate, Key, RuleContext};

fn key<'a>(index: &Index<'a>, mentions: &[Mention<'a>]) -> Key<'a> {
    let ids = index.basis_ids(mentions);
    if ids.is_empty() {
        Key::Mention(mentions[0].id)
    } else {
        Key::Entity(ids)
    }
}

fn credential_kind<'a>(index: &Index<'a>, mention: Mention<'a>) -> Option<&'a str> {
    index.property(mention, "credential_kind")
}

fn allowed_kind<'a>(context: &RuleContext<'a, '_, impl Sized>, mention: Mention<'a>) -> bool {
    context
        .rule
        .params
        .credential_kinds
        .as_ref()
        .is_some_and(|kinds| {
            credential_kind(context.index, mention)
                .is_some_and(|kind| kinds.iter().any(|item| item == kind))
        })
}

fn bind<'a>(index: &Index<'a>, id: &'a str, mentions: &[Mention<'a>]) -> Impact<'a> {
    Impact::secret(index, id, mentions)
}

fn inherited(
    impact: &Impact<'_>,
    privileged: &Privileges<'_>,
    index: &Index<'_>,
    is_weak: bool,
    candidate: &mut Candidate<'_>,
) {
    if impact
        .client_accounts(index)
        .any(|id| privileged.contains_key(id))
    {
        candidate.factors.push(F::PrivilegedAccount);
    }
    if is_weak {
        candidate.factors.push(F::WeakSecret);
    }
    if impact.test_environment() {
        candidate.factors.push(F::TestEnvironment);
    }
    if impact.client_accounts(index).next().is_some() {
        candidate.signals.push(S::BoundAccount);
    }
}

fn attach<'a>(impact: &Impact<'a>, index: &Index<'a>, candidate: &mut Candidate<'_>) {
    candidate.impact = impact.references(index);
    candidate.evidence.extend(impact.evidence());
}

fn add_secret_signals(impact: &Impact<'_>, candidate: &mut Candidate<'_>) {
    if impact.record_target {
        candidate.signals.push(S::RecordTarget);
    }
    if impact.exploitable {
        candidate.factors.push(F::ExploitableRecord);
    }
    if candidate
        .mentions
        .iter()
        .filter(|m| m.strict)
        .map(|m| m.document)
        .collect::<BTreeSet<_>>()
        .len()
        >= 3
    {
        candidate.signals.push(S::MultiDocument);
    }
}

fn parent<'a>(index: &Index<'a>, m: Mention<'a>) -> Option<Mention<'a>> {
    m.parent
        .and_then(|id| index.mentions.get(id).copied())
        .filter(|p| index.usable(p) && (m.example() || !p.example()))
}

fn components<'a>(
    index: &Index<'a>,
    mentions: &[Mention<'a>],
    types: &[E],
    candidate: &mut Candidate<'a>,
) {
    for mention in mentions {
        if let Some(children) = index.components.get(mention.id) {
            candidate.evidence.extend(
                children
                    .iter()
                    .copied()
                    .filter(|m| {
                        index.usable(m)
                            && m.example() == candidate.example_only
                            && eligible_secret(index, m)
                            && types.contains(&m.kind)
                    })
                    .map(|m| m.evidence(EvidenceRole::Component)),
            );
        }
    }
}

fn secret_subkind<'a>(index: &Index<'a>, m: Mention<'a>, paired: bool) -> &'static str {
    match m.kind {
        E::PrivateKey => "private_key",
        E::AccessKey
            if matches!(index.property(m, "key_kind"), Some("api_key" | "sts_temp"))
                || matches!(index.property(m, "id_kind"), Some("api_key" | "token")) =>
        {
            "cloud_key"
        }
        E::AccessKey => "access_key_id",
        E::ConnectionString => "connection_string",
        E::Webhook => "webhook",
        E::Credential if paired => "cloud_key",
        E::Credential if parent(index, m).is_some_and(|p| p.kind == E::Url) => "token_in_url",
        _ => match credential_kind(index, m) {
            Some(
                "password" | "default_password" | "device_local" | "passphrase"
                | "keystore_password",
            ) => "password",
            Some("file_password") => "file_password",
            Some("session_cookie" | "invite_token" | "stream_key" | "otp") => "session_or_invite",
            Some("license_key" | "security_answer") => "low_value_secret",
            Some("mnemonic") => "mnemonic",
            _ => "api_secret",
        },
    }
}

fn encrypted<'a>(index: &Index<'a>, m: Mention<'a>) -> bool {
    index.property(m, "encrypted") == Some("true")
        || index.property(m, "key_format") == Some("encrypted_pem")
}

fn put_pair<'a>(
    index: &Index<'a>,
    from: &'a str,
    to: &'a str,
    pair_id: &'a str,
    example: bool,
    pairs: &mut BTreeMap<&'a str, Vec<(&'a str, &'a str)>>,
) {
    if example
        && (!index.supported(E::AccessKey, from).is_empty()
            || !index.supported(E::Credential, to).is_empty())
    {
        return;
    }
    let is_access_id = index
        .supported_in(E::AccessKey, from, example)
        .iter()
        .any(|m| secret_subkind(index, m, false) == "access_key_id");
    let has_secret = index
        .supported_in(E::Credential, to, example)
        .iter()
        .any(|m| eligible_secret(index, m));
    if is_access_id && has_secret {
        pairs
            .entry(index.canonical(to))
            .or_default()
            .push((index.canonical(from), pair_id));
    }
}

pub(super) fn secret_exposure<'a, Error>(
    context: &mut RuleContext<'a, '_, Error>,
    privileged: &Privileges<'a>,
    weak: &BTreeSet<&'a str>,
) -> Result<(), Error> {
    let index = context.index;
    let types = context.rule.params.types.as_deref().unwrap_or_default();
    let mut pairs = BTreeMap::new();
    let mut example_pairs = BTreeMap::new();
    if types.contains(&E::AccessKey) && types.contains(&E::Credential) {
        for relation in index
            .facts
            .relations
            .iter()
            .filter(|r| r.kind == R::PairsWith && !r.rejected)
        {
            for (example, pairs) in [(false, &mut pairs), (true, &mut example_pairs)] {
                put_pair(
                    index,
                    relation.from,
                    relation.to,
                    relation.id,
                    example,
                    pairs,
                );
                put_pair(
                    index,
                    relation.to,
                    relation.from,
                    relation.id,
                    example,
                    pairs,
                );
            }
        }
    }
    let paired_keys: BTreeSet<_> = pairs.values().flatten().map(|(id, _)| *id).collect();
    let example_keys: BTreeSet<_> = example_pairs
        .values()
        .flatten()
        .map(|(id, _)| *id)
        .collect();
    for (&(kind, id), all) in &index.grouped {
        if !types.contains(&kind) {
            continue;
        }
        let (mut mentions, example) = context.exposure_support(all);
        if mentions.is_empty() {
            continue;
        }
        mentions.retain(|m| eligible_secret(index, m));
        if mentions.is_empty() {
            context.exclude_mentions(X::KindOutOfScope, all);
            continue;
        }
        let (pairs, paired_keys) = if example {
            (&example_pairs, &example_keys)
        } else {
            (&pairs, &paired_keys)
        };
        if paired_keys.contains(id) {
            continue;
        }
        if kind == E::Credential {
            let standalone = |m| {
                parent(index, m)
                    .is_none_or(|p| !types.contains(&p.kind) || !eligible_secret(index, p))
            };
            if !mentions.iter().copied().any(standalone) && !pairs.contains_key(id) {
                context.exclude_mentions(X::NestedOnly, all);
                continue;
            }
        }
        let impact = bind(index, id, &mentions);
        if impact.non_client_only(true) {
            context.exclude_mentions(X::NonClientTarget, all);
            continue;
        }
        let subkind = mentions
            .iter()
            .map(|m| secret_subkind(index, m, pairs.contains_key(id)))
            .max_by_key(|name| {
                (
                    context.subkind(name).map(|s| s.severity),
                    std::cmp::Reverse(*name),
                )
            })
            .expect("已有合格支持");
        let anchor = key(index, &mentions);
        let mut candidate = Candidate::exposure(subkind, mentions.clone(), example);
        if kind == E::PrivateKey && mentions.iter().all(|m| encrypted(index, m)) {
            candidate.factors.push(F::EncryptedKey);
        }
        inherited(
            &impact,
            privileged,
            index,
            weak.contains(id),
            &mut candidate,
        );
        add_secret_signals(&impact, &mut candidate);
        attach(&impact, index, &mut candidate);
        components(index, &mentions, types, &mut candidate);
        if let Some(pairs) = pairs.get(id) {
            for &(id, relation) in pairs {
                candidate.evidence.extend(
                    index
                        .supported_in(E::AccessKey, id, example)
                        .iter()
                        .map(|m| m.evidence(EvidenceRole::Component)),
                );
                candidate.evidence.push(evidence(
                    EvidenceRef::Relation {
                        relation_id: relation.into(),
                    },
                    EvidenceRole::Support,
                    Default::default(),
                ));
            }
        }
        context.emit(anchor, candidate)?;
    }
    Ok(())
}

fn proven_distinct_accounts<'a>(values: impl Iterator<Item = &'a str>) -> bool {
    let mut username = None;
    let mut known_system = None;
    for value in values {
        // 文档前缀是隔离临时实体用的，占位作用域不能作为不同账号的证据。
        let (name, system) = if let Some(local) = value.strip_prefix("?doc:") {
            let Some((_, name)) = local.split_once('#') else {
                continue;
            };
            (name, None)
        } else {
            value
                .rsplit_once('@')
                .map_or((value, None), |(name, system)| {
                    (name, Some(system).filter(|system| !system.is_empty()))
                })
        };
        if !name.is_empty()
            && (*username.get_or_insert(name) != name
                || system.is_some_and(|system| *known_system.get_or_insert(system) != system))
        {
            return true;
        }
    }
    false
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TargetWriting {
    host: String,
    known: bool,
    ip: bool,
    short_name: bool,
    port: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TargetProof {
    writings: Vec<TargetWriting>,
}

fn split_target_authority(value: &str) -> (&str, Option<u16>) {
    if let Some(rest) = value.strip_prefix('[')
        && let Some(close) = rest.find(']')
    {
        let host = &rest[..close];
        let port = rest[close + 1..]
            .strip_prefix(':')
            .and_then(|port| port.parse().ok());
        return (host, port);
    }
    if let Some((host, port)) = value.rsplit_once(':')
        && !host.contains(':')
        && let Ok(port) = port.parse()
    {
        return (host, Some(port));
    }
    (value, None)
}

fn target_proof(index: &Index<'_>, entity: super::facts::Entity<'_>) -> TargetProof {
    // 合并后的实体保留全部非空写法。每个不同写法只解析一次，空值和纯空白忽略。
    let mut values = BTreeSet::new();
    if let Some(value) = entity
        .value
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        values.insert(value);
    }
    for mention in index.supported(entity.kind, entity.canonical_id) {
        if let Some(value) = mention
            .value
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            values.insert(value);
        }
    }
    let writings = values.into_iter().map(parse_target_writing).collect();
    TargetProof { writings }
}

fn parse_target_writing(raw: &str) -> TargetWriting {
    let authority = raw
        .split_once("://")
        .map_or(raw, |(_, rest)| rest)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(raw);
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, rest)| rest);
    let (host, port) = split_target_authority(authority);
    let host = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let (host, ip) = match host.parse::<IpAddr>() {
        Ok(address) => (address.to_string(), true),
        Err(_) => (host, false),
    };
    let short_name = !ip && !host.contains('.');
    TargetWriting {
        host,
        known: true,
        short_name,
        ip,
        port,
    }
}

fn target_same(left: &TargetWriting, right: &TargetWriting) -> bool {
    if !left.known || !right.known {
        return false;
    }
    let ports_match = left.port.is_none() || right.port.is_none() || left.port == right.port;
    if !ports_match || left.ip != right.ip {
        return false;
    }
    left.host == right.host
        || (!left.ip
            && left.short_name != right.short_name
            && if left.short_name {
                right.host.split('.').next() == Some(left.host.as_str())
            } else {
                left.host.split('.').next() == Some(right.host.as_str())
            })
}

fn targets_same(left: &TargetProof, right: &TargetProof) -> bool {
    !left.writings.is_empty()
        && !right.writings.is_empty()
        && left
            .writings
            .iter()
            .any(|left| right.writings.iter().any(|right| target_same(left, right)))
}

fn targets_distinct(left: &TargetProof, right: &TargetProof) -> bool {
    !left.writings.is_empty()
        && !right.writings.is_empty()
        && left
            .writings
            .iter()
            .all(|left| right.writings.iter().all(|right| !target_same(left, right)))
}

fn proven_distinct_targets<'a>(
    index: &Index<'_>,
    targets: impl Iterator<Item = super::facts::Entity<'a>>,
) -> bool {
    let proofs: Vec<_> = targets.map(|entity| target_proof(index, entity)).collect();
    proofs.iter().enumerate().any(|(left, proof)| {
        proofs
            .iter()
            .skip(left + 1)
            .any(|other| targets_distinct(proof, other))
    })
}

fn target_more_specific(left: &TargetProof, right: &TargetProof) -> bool {
    let specificity = |proof: &TargetProof| {
        proof
            .writings
            .iter()
            .map(|writing| (writing.port.is_some() as u8, (!writing.short_name) as u8))
            .max()
            .unwrap_or_default()
    };
    specificity(left) > specificity(right)
}

fn password_reuse_impact<'a>(
    index: &Index<'a>,
    impact: &Impact<'a>,
) -> Vec<clairmap_contracts::finding::ImpactRef> {
    let targets: Vec<_> = impact
        .targets
        .values()
        .copied()
        .map(|entity| (entity, target_proof(index, entity)))
        .collect();
    let mut references: Vec<_> = impact
        .accounts
        .keys()
        .filter_map(|id| {
            index
                .entity(id)
                .map(|entity| super::graph::impact(entity, ImpactRole::Account))
        })
        .collect();
    for (position, (entity, proof)) in targets.iter().enumerate() {
        let keep = targets
            .iter()
            .enumerate()
            .all(|(other_position, (_, other))| {
                if other_position == position || !targets_same(proof, other) {
                    true
                } else if target_more_specific(other, proof) {
                    false
                } else if target_more_specific(proof, other) {
                    true
                } else {
                    position < other_position
                }
            });
        if keep {
            references.push(super::graph::impact(entity, ImpactRole::Target));
        }
    }
    references.extend(
        impact
            .secrets
            .values()
            .map(|entity| super::graph::impact(entity, ImpactRole::Secret)),
    );
    references
}

pub(super) fn password_reuse<'a, Error>(
    context: &mut RuleContext<'a, '_, Error>,
    privileged: &Privileges<'a>,
    weak: &BTreeSet<&'a str>,
) -> Result<(), Error> {
    let index = context.index;
    for (&(kind, id), all) in &index.grouped {
        if kind != E::Credential || all.iter().all(|m| m.basis_entity.is_none()) {
            continue;
        }
        let mut mentions = context.eligible(all);
        if mentions.is_empty() {
            continue;
        }
        mentions.retain(|m| allowed_kind(context, m));
        if mentions.is_empty() {
            context.exclude_mentions(X::KindOutOfScope, all);
            continue;
        }
        let impact = bind(index, id, &mentions);
        let accounts: Vec<_> = impact.client_accounts(index).collect();
        let documents: BTreeSet<_> = mentions.iter().map(|m| m.document).collect();
        let cross = proven_distinct_targets(index, impact.client_targets())
            || proven_distinct_accounts(accounts.iter().filter_map(|id| index.entity(id)?.value));
        let suspected = !cross && documents.len() >= 2 && {
            let bound_documents: BTreeSet<_> = accounts
                .iter()
                .flat_map(|id| impact.accounts[id].iter().copied())
                .collect();
            accounts.is_empty()
                || (!bound_documents.is_empty() && !documents.is_subset(&bound_documents))
        };
        if !cross && !suspected {
            context.exclude_mentions(X::BelowThreshold, all);
            continue;
        }
        let anchor = key(index, &mentions);
        let mut candidate =
            Candidate::new(if cross { "cross_account" } else { "suspected" }, mentions);
        inherited(
            &impact,
            privileged,
            index,
            weak.contains(id),
            &mut candidate,
        );
        candidate.signals.retain(|s| *s != S::BoundAccount);
        candidate.signals.push(if cross {
            S::ReuseCrossAccount
        } else {
            S::ReuseSuspected
        });
        candidate.impact = password_reuse_impact(index, &impact);
        candidate.evidence.extend(impact.evidence());
        context.emit(anchor, candidate)?;
    }
    Ok(())
}

pub(super) fn privileged_account<'a, Error>(
    context: &mut RuleContext<'a, '_, Error>,
    privileged: &Privileges<'a>,
    weak: &BTreeSet<&'a str>,
) -> Result<(), Error> {
    let index = context.index;
    for (&(kind, id), all) in &index.grouped {
        if kind != E::Account {
            continue;
        }
        let mentions = context.eligible(all);
        let Some(signals) = privileged.get(id) else {
            continue;
        };
        if mentions.is_empty() {
            continue;
        }
        let impact = Impact::account(index, id, &mentions);
        if impact.non_client_only(false) {
            context.exclude_mentions(X::NonClientTarget, all);
            continue;
        }
        let anchor = key(index, &mentions);
        let subkind = if impact.bound_secret {
            "with_secret"
        } else if impact.client_targets().next().is_some()
            || index.account_supports(id).any(|support| support.scoped)
            || mentions.iter().any(|m| {
                index
                    .property(m, "scope")
                    .is_some_and(|scope| !scope.starts_with("?doc:"))
            })
        {
            "with_target"
        } else {
            "name_only"
        };
        let mut candidate = Candidate::new(subkind, mentions);
        candidate.signals = signals.clone();
        if subkind == "with_secret" {
            candidate.signals.push(S::BoundSecret);
        }
        if impact.record_target {
            candidate.signals.push(S::RecordTarget);
        }
        if impact.exploitable {
            candidate.factors.push(F::ExploitableRecord);
        }
        if impact.secrets.keys().any(|id| weak.contains(id)) {
            candidate.factors.push(F::WeakSecret);
        }
        if impact.test_environment() {
            candidate.factors.push(F::TestEnvironment);
        }
        attach(&impact, index, &mut candidate);
        context.emit(anchor, candidate)?;
    }
    Ok(())
}

fn fold_eq(left: &str, right: &str) -> bool {
    left.chars()
        .flat_map(char::to_lowercase)
        .eq(right.chars().flat_map(char::to_lowercase))
}

fn digit_sequence(value: &str) -> bool {
    if value.len() < 2 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let delta = i16::from(value.as_bytes()[1]) - i16::from(value.as_bytes()[0]);
    matches!(delta, -1..=1)
        && value
            .as_bytes()
            .windows(2)
            .all(|pair| i16::from(pair[1]) - i16::from(pair[0]) == delta)
}

fn organization_password(value: &str, org: &str) -> bool {
    if org.chars().count() < 3 {
        return false;
    }
    let Some((offset, _)) = value.char_indices().nth(org.chars().count()) else {
        return false;
    };
    let (stem, suffix) = value.split_at(offset);
    fold_eq(stem, org)
        && (1..=6).contains(&suffix.chars().count())
        && suffix
            .chars()
            .all(|c| c.is_ascii_digit() || c.is_ascii_punctuation())
}

pub(super) fn organization_stems(value: &str) -> impl Iterator<Item = &str> {
    value
        .char_indices()
        .rev()
        .take(6)
        .take_while(|(_, ch)| ch.is_ascii_digit() || ch.is_ascii_punctuation())
        .map(|(offset, _)| &value[..offset])
}

pub(super) fn organization_key<Error>(
    hmac: &super::FindingHmac<'_, Error>,
    value: &str,
) -> Result<Option<String>, Error> {
    let length = value.chars().count();
    if length < 3 {
        return Ok(None);
    }
    let folded: String = value.chars().flat_map(char::to_lowercase).collect();
    let folded =
        base64::Engine::encode(&base64::prelude::BASE64_URL_SAFE_NO_PAD, folded.as_bytes());
    hmac(
        "finding",
        &[
            b"organization-stem",
            length.to_string().as_bytes(),
            folded.as_bytes(),
        ],
    )
    .map(|digest| Some(format!("o:{}", super::hex_prefix(&digest))))
}

fn weak_shape(value: &str, keyboard: &[String]) -> bool {
    let len = value.chars().count();
    let mut classes = 0;
    for c in value.chars() {
        classes |= if c.is_lowercase() {
            1u8
        } else if c.is_uppercase() {
            2
        } else if c.is_numeric() {
            4
        } else if c.is_alphabetic() {
            8
        } else {
            16
        };
    }
    let first = value.chars().next();
    let repeated = first.is_some() && value.chars().all(|c| Some(c) == first);
    let digits = value.split(|c: char| !c.is_ascii_digit()).any(|run| {
        run.as_bytes().windows(6).any(|window| {
            window[0] != window[1] && std::str::from_utf8(window).is_ok_and(digit_sequence)
        })
    });
    let keyboard = value.as_bytes().windows(6).any(|run| {
        keyboard.iter().any(|keys| {
            keys.as_bytes().windows(6).any(|key| {
                run.eq_ignore_ascii_case(key)
                    || run
                        .iter()
                        .zip(key.iter().rev())
                        .all(|(a, b)| a.eq_ignore_ascii_case(b))
            })
        })
    });
    let word_and_digits = value.trim_end_matches(|c: char| c.is_ascii_digit());
    let suffix = &value[word_and_digits.len()..];
    let word =
        !word_and_digits.is_empty() && word_and_digits.bytes().all(|c| c.is_ascii_alphabetic());
    let year = suffix.len() == 4
        && suffix
            .parse::<u16>()
            .is_ok_and(|n| (1900..=2099).contains(&n));
    let capitalized = word_and_digits
        .as_bytes()
        .split_first()
        .is_some_and(|(first, rest)| {
            first.is_ascii_uppercase() && rest.iter().all(u8::is_ascii_lowercase)
        });
    len < 8
        || (classes.count_ones() == 1 && len < 12)
        || repeated
        || digits
        || keyboard
        || (word && (year || (capitalized && (1..=4).contains(&suffix.len()))))
}

fn weak_signals<'a>(
    context: &RuleContext<'a, '_, impl Sized>,
    m: Mention<'a>,
    value: Option<&str>,
    usernames: &[&str],
) -> Vec<(&'static str, S)> {
    use super::WeakTier;
    let index = context.index;
    let refs = &context.rule.lists;
    let kind = credential_kind(index, m);
    let documented = kind == Some("default_password");
    let mut found = Vec::new();
    if let Some(value) = value {
        let tier = index
            .facts
            .dictionaries
            .and_then(|dict| dict.weak_tier(value));
        if tier == Some(WeakTier::VendorDefault) {
            found.push(("vendor_default", S::VendorDefault));
        }
        if documented {
            found.push(("documented_default", S::DocumentedDefault));
        }
        let suffix = context.pack.entries(refs.password_suffixes.as_deref());
        if usernames.iter().any(|&user| {
            !user.is_empty()
                && (fold_eq(value, user)
                    || suffix.iter().any(|s| {
                        value
                            .strip_suffix(s)
                            .is_some_and(|stem| fold_eq(stem, user))
                    }))
        }) {
            found.push(("equals_account", S::EqualsAccount));
        }
        if tier == Some(WeakTier::Dictionary) {
            found.push(("dictionary", S::Dictionary));
        }
        if index
            .facts
            .organization_names
            .iter()
            .any(|org| organization_password(value, org))
        {
            found.push(("org_name", S::OrgName));
        }
        if kind == Some("otp")
            && (digit_sequence(value)
                || context
                    .pack
                    .entries(refs.fixed_otps.as_deref())
                    .iter()
                    .any(|s| s == value))
        {
            found.push(("fixed_otp", S::FixedOtp));
        }
        if weak_shape(
            value,
            context.pack.entries(refs.keyboard_sequences.as_deref()),
        ) || index.property(m, "strength") == Some("weak")
        {
            found.push(("weak_pattern", S::WeakPattern));
        }
    } else if documented {
        found.push(("documented_default", S::DocumentedDefault));
    } else if index.property(m, "strength") == Some("weak") {
        found.push(("weak_pattern", S::WeakPattern));
    }
    found
}

pub(super) fn weak_password<'a, Error>(
    context: &mut RuleContext<'a, '_, Error>,
    privileged: &Privileges<'a>,
) -> Result<BTreeSet<&'a str>, Error> {
    let index = context.index;
    let mut matched = BTreeSet::new();
    let order = [
        "vendor_default",
        "documented_default",
        "equals_account",
        "dictionary",
        "org_name",
        "fixed_otp",
        "weak_pattern",
    ];
    for (&(kind, id), all) in &index.grouped {
        if kind != E::Credential || all.iter().all(|m| m.basis_entity.is_none()) {
            continue;
        }
        let mut mentions = context.eligible(all);
        if mentions.is_empty() {
            continue;
        }
        mentions.retain(|m| allowed_kind(context, m));
        if mentions.is_empty() {
            context.exclude_mentions(X::KindOutOfScope, all);
            continue;
        }
        mentions.retain(|m| index.property(m, "storage") != Some("obfuscated"));
        if mentions.is_empty() {
            context.exclude_mentions(X::Obfuscated, all);
            continue;
        }
        let impact = bind(index, id, &mentions);
        let usernames: Vec<_> = impact
            .client_accounts(index)
            .flat_map(|id| index.weak_password_usernames(id))
            .collect();
        let mut signals = BTreeMap::new();
        let mut support = Vec::new();
        let mut too_long = false;
        let mut evaluated = false;
        for &mention in &mentions {
            let value = index
                .facts
                .password
                .and_then(|values| values.password(mention.basis_entity?));
            if value.is_some_and(|value| value.chars().take(65).count() > 64) {
                too_long = true;
                continue;
            }
            evaluated = true;
            let found = weak_signals(context, mention, value, &usernames);
            if !found.is_empty() {
                support.push(mention);
                signals.extend(found);
            }
        }
        let Some(subkind) = order.into_iter().find(|s| signals.contains_key(s)) else {
            if too_long && !evaluated {
                context.exclude_mentions(X::TooLong, all);
            }
            continue;
        };
        matched.insert(id);
        let anchor = key(index, &support);
        let mut candidate = Candidate::new(subkind, support);
        candidate.signals.extend(signals.values().copied());
        inherited(&impact, privileged, index, false, &mut candidate);
        attach(&impact, index, &mut candidate);
        context.emit(anchor, candidate)?;
    }
    Ok(matched)
}

pub(super) fn hash_exposure<'a, Error>(
    context: &mut RuleContext<'a, '_, Error>,
    privileged: &Privileges<'a>,
) -> Result<(), Error> {
    let index = context.index;
    for (&(kind, id), all) in &index.grouped {
        if kind != E::PasswordHash {
            continue;
        }
        let (mut mentions, example) = context.exposure_support(all);
        mentions.retain(|m| m.basis_entity.is_some());
        if mentions.is_empty() {
            continue;
        }
        let subkind = mentions
            .iter()
            .map(|m| {
                let algo = index
                    .property(m, "hash_algo")
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if index.property(m, "pth_usable") == Some("true")
                    || matches!(algo.as_str(), "ntlm" | "lm")
                {
                    "pass_the_hash"
                } else if matches!(
                    algo.as_str(),
                    "md5"
                        | "sha1"
                        | "sha-1"
                        | "sha256"
                        | "sha-256"
                        | "sha512"
                        | "sha-512"
                        | "mysql"
                        | "mysql323"
                        | "mysql41"
                ) {
                    "fast_hash"
                } else if matches!(
                    algo.as_str(),
                    "bcrypt"
                        | "scrypt"
                        | "argon2"
                        | "argon2i"
                        | "argon2id"
                        | "sha512crypt"
                        | "sha256crypt"
                        | "pbkdf2"
                ) {
                    "slow_hash"
                } else {
                    "unknown_hash"
                }
            })
            .min_by_key(|kind| match *kind {
                "pass_the_hash" => 0,
                "fast_hash" => 1,
                "slow_hash" => 2,
                _ => 3,
            })
            .expect("已有合格支持");
        let impact = bind(index, id, &mentions);
        let anchor = key(index, &mentions);
        let mut candidate = Candidate::exposure(subkind, mentions, example);
        inherited(&impact, privileged, index, false, &mut candidate);
        attach(&impact, index, &mut candidate);
        context.emit(anchor, candidate)?;
    }
    Ok(())
}
