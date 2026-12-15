//! ADR-0054 D192、D193 的精确匹配与评分。

use std::collections::{BTreeMap, BTreeSet};

use XrefAnchor as Anchor;
use XrefLayer as Layer;
use clairmap_contracts::relation::{XrefAnchor, XrefLayer};

use super::Fact;

pub(super) struct Anchors<'a> {
    bucket: &'a str,
    bindings: BTreeMap<&'a str, Vec<&'a Fact>>,
    conflicts: BTreeSet<&'a str>,
}

impl<'a> Anchors<'a> {
    pub(super) fn new(bucket: &'a str, named: &'a [Fact]) -> Self {
        let mut by_doc: BTreeMap<&str, Option<(&str, &Fact)>> = BTreeMap::new();
        let mut conflicts = BTreeSet::new();
        for fact in named {
            let Some(scope) = fact.scope.as_deref() else {
                continue;
            };
            let entry = by_doc.entry(&fact.document).or_insert(Some((scope, fact)));
            if entry.is_some_and(|(old, _)| old != scope) {
                *entry = None;
                conflicts.insert(fact.document.as_str());
            }
        }
        let mut bindings: BTreeMap<&str, Vec<&Fact>> = BTreeMap::new();
        for (scope, witness) in by_doc.into_values().flatten() {
            bindings.entry(scope).or_default().push(witness);
        }
        for witnesses in bindings.values_mut() {
            witnesses.sort_unstable_by(|a, b| a.mention.cmp(&b.mention));
        }
        Self {
            bucket,
            bindings,
            conflicts,
        }
    }

    pub(super) fn scopes(&self) -> Vec<&str> {
        if self.bucket.starts_with("name:") {
            self.bindings.keys().copied().collect()
        } else {
            vec![self.bucket]
        }
    }

    pub(super) fn conflict_count(&self) -> usize {
        self.conflicts.len()
    }

    pub(super) fn multi_scope(&self) -> bool {
        self.bindings.len() > 1
    }

    pub(super) fn anchor(&self, account: &Fact, credential_doc: &str) -> Option<Anchor> {
        if account.document == credential_doc {
            return None;
        }
        if !self.bucket.starts_with("name:") {
            return (account.scope.as_deref() == Some(self.bucket)).then_some(
                if self.bucket.starts_with("app:") {
                    Anchor::App
                } else {
                    Anchor::Service
                },
            );
        }
        if account.target.as_deref() == Some(self.bucket)
            && !self.conflicts.contains(account.document.as_str())
        {
            return Some(Anchor::NameDirect);
        }
        self.bindings
            .get(account.scope.as_deref()?)?
            .iter()
            .any(|w| w.document != credential_doc)
            .then_some(Anchor::NameBound)
    }

    pub(super) fn witnesses(&self, account: &Fact, credential_doc: &str) -> Vec<&Fact> {
        account
            .scope
            .as_deref()
            .and_then(|scope| self.bindings.get(scope))
            .into_iter()
            .flatten()
            .copied()
            .filter(|w| w.document != credential_doc)
            .take(3)
            .collect()
    }
}

type Candidates<'a> = BTreeMap<&'a str, Vec<(&'a Fact, Anchor)>>;

pub(super) enum Selection<'a> {
    Matches(Layer, Candidates<'a>),
    Skip(&'static str),
}

pub(super) fn candidates<'a>(
    anchors: &Anchors<'_>,
    profiles: &'a [Fact],
    descriptor: &Fact,
) -> Selection<'a> {
    let anchored = || {
        profiles.iter().filter_map(|profile| {
            anchors
                .anchor(profile, &descriptor.document)
                .map(|anchor| (profile, anchor))
        })
    };
    let same_class = || anchored().filter(|(profile, _)| profile.class == descriptor.class);
    let layer = match descriptor.purpose.as_ref() {
        None => Layer::PurposeAbsent,
        Some(purpose) if same_class().any(|(p, _)| p.purpose.as_ref() == Some(purpose)) => {
            Layer::PurposeMatch
        }
        Some(_) if anchored().any(|(p, _)| p.purpose.is_some()) => {
            return Selection::Skip("purpose_mismatch");
        }
        Some(_) => Layer::PurposeUnrecorded,
    };
    let mut by_entity: BTreeMap<&str, Vec<_>> = BTreeMap::new();
    for (profile, anchor) in same_class() {
        if layer != Layer::PurposeMatch || profile.purpose == descriptor.purpose {
            by_entity
                .entry(&profile.entity)
                .or_default()
                .push((profile, anchor));
            if by_entity.len() > 3 {
                return Selection::Skip("too_many_candidates");
            }
        }
    }
    if by_entity.is_empty() {
        Selection::Skip("no_candidate")
    } else {
        Selection::Matches(layer, by_entity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grf_009_xref_uses_exact_anchors_and_checks_purpose_across_types() {
        let d = Fact::fixture("secret", "memo", Some("name:demo"), None, Some("report"));
        let binding = Fact::fixture(
            "anchor",
            "ledger",
            Some("name:demo"),
            Some("service:a"),
            None,
        );
        let typed = Fact::fixture("reader", "other", None, Some("service:a"), Some("report"));
        let wrong_scope = Fact::fixture(
            "peer",
            "other",
            Some("name:demo-test"),
            Some("service:b"),
            Some("report"),
        );
        let bindings = [binding];
        let anchors = Anchors::new("name:demo", &bindings);
        let profiles = [typed, wrong_scope];
        let Selection::Matches(Layer::PurposeMatch, groups) = candidates(&anchors, &profiles, &d)
        else {
            panic!("精确用途与名称绑定");
        };
        assert_eq!(groups.len(), 1);
        assert_eq!(groups["reader"][0].1, Anchor::NameBound);
        let mut other_class = profiles[0].clone();
        other_class.class = Some("os".into());
        let mut unknown_purpose = bindings[0].clone();
        unknown_purpose.purpose = None;
        assert!(matches!(
            candidates(&anchors, &[other_class, unknown_purpose], &d),
            Selection::Skip("purpose_mismatch")
        ));
    }

    #[test]
    fn grf_009_xref_rejects_conflicting_bindings_and_more_than_three_entities() {
        let d = Fact::fixture("secret", "memo", Some("name:demo"), None, None);
        let profiles = [
            Fact::fixture("a", "ledger", Some("name:demo"), Some("service:a"), None),
            Fact::fixture("b", "ledger", Some("name:demo"), Some("service:b"), None),
        ];
        let anchors = Anchors::new("name:demo", &profiles);
        assert_eq!(anchors.conflict_count(), 1);
        assert!(matches!(
            candidates(&anchors, &profiles, &d),
            Selection::Skip("no_candidate")
        ));

        let profiles = ["a", "b", "c", "d"]
            .map(|id| Fact::fixture(id, id, Some("name:demo"), Some("service:a"), None));
        let anchors = Anchors::new("name:demo", &profiles);
        assert!(matches!(
            candidates(&anchors, &profiles, &d),
            Selection::Skip("too_many_candidates")
        ));
        assert!(
            matches!(candidates(&anchors, &profiles[..3], &d), Selection::Matches(_, g) if g.len() == 3)
        );
    }
}
