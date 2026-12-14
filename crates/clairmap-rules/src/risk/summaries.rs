//! 按资料、项目及隐藏位置聚合。门槛按规范实体去重，证据保留计数和有限样例。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::finding::{
    EvidenceBlock, EvidenceCategory as C, EvidenceCount, EvidenceRole, ExclusionReason as X,
    ImpactRef, ImpactRole, SeverityFactor,
};
use clairmap_contracts::ontology::{EntityType as E, Source};

use super::facts::{Index, Mention, entity_key};
use super::graph::{Privileges, eligible_secret};
use super::{Candidate, Key, MAX_SAMPLES_PER_CATEGORY, RuleContext};

fn mobile<'a>(index: &Index<'a>, mention: Mention<'a>) -> bool {
    match index.property(mention, "line_kind") {
        Some("mobile") => true,
        Some(_) => false,
        None => index
            .entity(entity_key(mention))
            .and_then(|entity| entity.value)
            .and_then(|value| value.strip_prefix("+86"))
            .is_some_and(|value| {
                value.len() == 11
                    && matches!(value.as_bytes(), [b'1', b'3'..=b'9', ..])
                    && value.bytes().all(|c| c.is_ascii_digit())
            }),
    }
}

fn pii<'a>(index: &Index<'a>, mention: Mention<'a>) -> Option<C> {
    match mention.kind {
        E::IdCard | E::BankCard | E::IdDocument | E::FinancialAccount => Some(C::SensitivePii),
        E::Phone if mobile(index, mention) => Some(C::GeneralPii),
        E::Email if index.property(mention, "role_mailbox") != Some("true") => Some(C::GeneralPii),
        E::SocialAccount => Some(C::GeneralPii),
        _ => None,
    }
}

fn credential<'a>(index: &Index<'a>, mention: Mention<'a>) -> Option<C> {
    if !eligible_secret(index, mention) {
        return None;
    }
    match mention.kind {
        E::Credential => Some(C::Credential),
        E::PrivateKey => Some(C::PrivateKey),
        E::AccessKey => Some(C::AccessKey),
        E::ConnectionString => Some(C::ConnectionString),
        E::Webhook => Some(C::Webhook),
        E::PasswordHash => Some(C::PasswordHash),
        _ => None,
    }
}

fn document_ref(document: &str) -> ImpactRef {
    ImpactRef {
        id: document.into(),
        entity_type: None,
        role: ImpactRole::Document,
        client_asset: true,
    }
}

type ValueKey<'a> = (C, &'a str);
type Values<'a> = BTreeMap<ValueKey<'a>, Mention<'a>>;

fn keep_strongest<'a>(values: &mut Values<'a>, key: ValueKey<'a>, mention: Mention<'a>) {
    values
        .entry(key)
        .and_modify(|old| {
            if mention.confidence > old.confidence
                || (mention.confidence == old.confidence && mention.id < old.id)
            {
                *old = mention;
            }
        })
        .or_insert(mention);
}

#[derive(Default)]
struct Counts<'a> {
    present: Values<'a>,
    low: BTreeSet<ValueKey<'a>>,
    rule_support: bool,
}

impl<'a> Counts<'a> {
    fn insert(&mut self, index: &Index<'a>, category: C, mention: Mention<'a>) {
        let key = (category, index.canonical(entity_key(mention)));
        if mention.confidence >= 0.50 {
            keep_strongest(&mut self.present, key, mention);
            self.rule_support |= mention.source != Source::Model;
        } else {
            self.low.insert(key);
        }
    }

    fn high_confidence(&self) -> usize {
        self.present
            .values()
            .filter(|m| m.confidence >= 0.80)
            .count()
    }

    fn sensitive(&self) -> usize {
        self.present
            .keys()
            .filter(|(category, _)| *category == C::SensitivePii)
            .count()
    }

    fn extend(&mut self, other: &Self) {
        for (&key, &mention) in &other.present {
            keep_strongest(&mut self.present, key, mention);
        }
        self.rule_support |= other.rule_support;
    }

    fn evidence(&self, document: &str, candidate: &mut Candidate<'_>) {
        let mut per_category = BTreeMap::<C, (u64, u64)>::new();
        for (&(category, _), &mention) in &self.present {
            let (count, _) = per_category.entry(category).or_default();
            if (*count as usize) < MAX_SAMPLES_PER_CATEGORY {
                candidate
                    .evidence
                    .push(mention.evidence(EvidenceRole::Subject));
            }
            *count += 1;
        }
        for key in &self.low {
            if !self.present.contains_key(key) {
                per_category.entry(key.0).or_default().1 += 1;
            }
        }
        candidate.counts.extend(per_category.into_iter().map(
            |(category, (count, low_confidence_count))| EvidenceCount {
                document_id: document.into(),
                category,
                count,
                low_confidence_count,
            },
        ));
        candidate.impact.push(document_ref(document));
    }
}

fn pii_tier(count: &Counts<'_>, threshold: usize) -> Option<&'static str> {
    let n = count.present.len();
    let sensitive = count.sensitive();
    if sensitive >= threshold.saturating_mul(100) || n >= threshold.saturating_mul(1000) {
        Some("critical")
    } else if sensitive >= threshold.saturating_mul(10) || n >= threshold.saturating_mul(100) {
        Some("high")
    } else if sensitive >= threshold || n >= threshold.saturating_mul(10) {
        Some("medium")
    } else if n >= threshold {
        Some("low")
    } else {
        None
    }
}

fn same_record_identities(index: &Index<'_>, document: &str) -> usize {
    index
        .records
        .range((document, "")..)
        .take_while(|((doc, _), _)| *doc == document)
        .filter(|(_, record)| {
            let roles = record
                .iter()
                .copied()
                .filter(|m| index.qualified(m) && m.confidence >= 0.50)
                .fold(0, |roles, m| {
                    roles
                        | match m.kind {
                            E::Person => 1,
                            E::IdCard if m.basis_entity.is_some() => 2,
                            E::Phone if m.basis_entity.is_some() && mobile(index, m) => 4,
                            _ => 0,
                        }
                });
            roles == 7
        })
        .count()
}

fn summary<'a>(counts: &Counts<'a>, subkind: &'static str, threshold: usize) -> Candidate<'a> {
    Candidate {
        subkind,
        prior: if counts.high_confidence() >= threshold {
            0.90
        } else {
            0.70
        },
        model_only: Some(!counts.rule_support),
        ..Default::default()
    }
}

pub(super) fn bulk_pii<Error>(context: &mut RuleContext<'_, '_, Error>) -> Result<(), Error> {
    let index = context.index;
    let threshold = context.rule.params.document_threshold.unwrap_or(10) as usize;
    let project_threshold =
        threshold.saturating_mul(context.rule.params.project_multiplier.unwrap_or(10) as usize);
    let triple_threshold = context.rule.params.identity_triples.unwrap_or(10) as usize;
    let mut documents = Vec::new();
    let mut project = Counts::default();
    let mut triple_count = 0usize;
    for (&doc, mentions) in &index.by_document {
        let mut counts = Counts::default();
        let candidates: Vec<_> = mentions
            .iter()
            .copied()
            .filter_map(|m| m.basis_entity.and_then(|_| pii(index, m).map(|c| (m, c))))
            .collect();
        for (m, category) in candidates
            .iter()
            .copied()
            .filter(|(m, _)| index.qualified(m))
        {
            counts.insert(index, category, m);
        }
        let triples = same_record_identities(index, doc);
        triple_count += triples;
        if let Some(subkind) = pii_tier(&counts, threshold) {
            let mut candidate = summary(&counts, subkind, threshold);
            if triples >= triple_threshold {
                candidate.factors.push(SeverityFactor::IdentityTriple);
            }
            counts.evidence(doc, &mut candidate);
            context.emit(Key::Document(doc), candidate)?;
        } else if !counts.present.is_empty() || !counts.low.is_empty() {
            context.exclude_at(X::BelowThreshold, doc, None);
        } else if !candidates.is_empty() {
            context.eligible(&candidates.iter().map(|(m, _)| *m).collect::<Vec<_>>());
        }
        project.extend(&counts);
        if !counts.present.is_empty() {
            documents.push((doc, counts));
        }
    }
    if let Some(subkind) = pii_tier(&project, project_threshold) {
        let mut candidate = summary(&project, subkind, project_threshold);
        if triple_count >= triple_threshold {
            candidate.factors.push(SeverityFactor::IdentityTriple);
        }
        documents
            .sort_unstable_by_key(|(doc, counts)| (std::cmp::Reverse(counts.present.len()), *doc));
        for (doc, counts) in documents {
            counts.evidence(doc, &mut candidate);
        }
        context.emit(Key::Project, candidate)?;
    } else if !project.present.is_empty() {
        context.exclude(X::BelowThreshold);
    }
    Ok(())
}

pub(super) fn hidden_sensitive<'a, Error>(
    context: &mut RuleContext<'a, '_, Error>,
    privileged: &Privileges<'a>,
) -> Result<(), Error> {
    let index = context.index;
    let threshold = context.rule.params.document_threshold.unwrap_or(10) as usize;
    for (&doc, mentions) in &index.by_document {
        let mut subkinds = BTreeSet::new();
        let mut support = Vec::new();
        let mut sensitive = BTreeSet::new();
        for m in mentions
            .iter()
            .copied()
            .filter(|m| m.hidden.is_some() || m.block_kind != EvidenceBlock::Body)
        {
            let category = pii(index, m);
            let is_secret = credential(index, m).is_some();
            let is_privileged =
                m.kind == E::Account && privileged.contains_key(index.canonical(entity_key(m)));
            if !is_secret && category.is_none() && !is_privileged {
                continue;
            }
            support.push(m);
            if !index.qualified(m) {
                continue;
            }
            if category == Some(C::SensitivePii) {
                sensitive.insert(index.canonical(entity_key(m)));
            }
            let rank = if is_secret {
                3
            } else if category == Some(C::SensitivePii) {
                2
            } else if m.block_kind == EvidenceBlock::Metadata
                && m.hidden.is_none()
                && !is_privileged
            {
                0
            } else {
                1
            };
            subkinds.insert(rank);
        }
        let support = context.eligible(&support);
        let Some(rank) = subkinds.last().copied() else {
            continue;
        };
        let mut candidate = Candidate::new(
            [
                "metadata_only",
                "hidden_pii_general",
                "hidden_pii_sensitive",
                "hidden_secret",
            ][rank],
            support,
        );
        if rank == 2 && sensitive.len() >= threshold {
            candidate.factors.push(SeverityFactor::HiddenSensitiveCount);
        }
        candidate.impact.push(document_ref(doc));
        context.emit(Key::Document(doc), candidate)?;
    }
    Ok(())
}

pub(super) fn bulk_credential<Error>(
    context: &mut RuleContext<'_, '_, Error>,
) -> Result<(), Error> {
    let index = context.index;
    let threshold = context.rule.params.document_threshold.unwrap_or(5) as usize;
    let critical = context.rule.params.critical_threshold.unwrap_or(50) as usize;
    for (&doc, mentions) in &index.by_document {
        let mut counts = Counts::default();
        let candidates: Vec<_> = mentions
            .iter()
            .copied()
            .filter_map(|m| credential(index, m).map(|c| (m, c)))
            .collect();
        for (m, category) in candidates
            .iter()
            .copied()
            .filter(|(m, _)| index.qualified(m))
        {
            counts.insert(index, category, m);
        }
        if counts.present.len() >= threshold {
            let subkind = if counts.present.len() >= critical {
                "critical"
            } else {
                "bulk"
            };
            let mut candidate = summary(&counts, subkind, threshold);
            counts.evidence(doc, &mut candidate);
            context.emit(Key::Document(doc), candidate)?;
        } else if !counts.present.is_empty() || !counts.low.is_empty() {
            context.exclude_at(X::BelowThreshold, doc, None);
        } else if !candidates.is_empty() {
            context.eligible(&candidates.iter().map(|(m, _)| *m).collect::<Vec<_>>());
        }
    }
    Ok(())
}
