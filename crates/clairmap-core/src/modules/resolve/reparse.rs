//! 批量换代的保护范围包括决定写入时冻结的出处和后来保留的证据关联。
use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::entity::{
    CandidateSelectionKey, DecisionAliasBasis, DecisionEnvelope, DecisionIdentity, DecisionPayload,
    DecisionTarget,
};

use crate::infra::db::{Query, SqlError};

#[derive(Default)]
pub(crate) struct ReparsePeople(BTreeMap<String, BTreeMap<String, bool>>);

impl ReparsePeople {
    pub(crate) fn read(view: &Query<'_>, documents: &BTreeSet<String>) -> Result<Self, SqlError> {
        if documents.is_empty() || !crate::infra::db::has_migration(view, "ers", 1)? {
            return Ok(Self::default());
        }
        let mut history = History {
            documents,
            written: BTreeMap::new(),
            owners: BTreeMap::new(),
        };
        view.for_each(
            "SELECT envelope_jcs FROM ers_decision WHERE source='human'",
            &[],
            |row| {
                let raw = row.get_blob(0)?;
                let envelope: DecisionEnvelope =
                    serde_json::from_slice(&raw).map_err(|_| SqlError::row_shape(0))?;
                history.record(envelope.payload)?;
                Ok(true)
            },
        )?;
        history.finish(view)
    }

    pub(crate) fn affected(&self, document: &str) -> bool {
        self.0.contains_key(document)
    }

    pub(crate) fn count_affected(&self, document: &str) -> usize {
        self.0.get(document).map_or(0, BTreeMap::len)
    }

    pub(crate) fn counts(&self) -> (u64, u64) {
        let people: BTreeSet<_> = self.0.values().flat_map(|people| people.keys()).collect();
        let minor = self
            .0
            .values()
            .filter(|people| people.values().all(|minor| *minor))
            .count();
        (people.len() as u64, minor as u64)
    }
}

struct History<'a> {
    documents: &'a BTreeSet<String>,
    written: BTreeMap<String, BTreeSet<String>>,
    // 只有确认和驳回可算轻影响，还要核对是不是按值固定的身份。
    owners: BTreeMap<String, bool>,
}

impl History<'_> {
    fn place(&mut self, document: String, subject: String) {
        if self.documents.contains(&document) {
            self.written.entry(document).or_default().insert(subject);
        }
    }

    fn identity(&mut self, owner: DecisionIdentity, state_only: bool) {
        self.owners
            .entry(owner.id.clone())
            .and_modify(|only| *only &= state_only)
            .or_insert(state_only);
        for support in owner.supports {
            self.place(support.evidence.document_id, owner.id.clone());
        }
    }

    fn record(&mut self, payload: DecisionPayload) -> Result<(), SqlError> {
        match payload {
            DecisionPayload::CreateSoft { entity } => self.identity(entity, false),
            DecisionPayload::Merge { left, right } => {
                for owner in left.into_iter().chain(right) {
                    self.identity(owner, false);
                }
            }
            DecisionPayload::Split {
                original,
                separated_from,
                new_entity,
                moves,
            } => {
                for moved in moves {
                    self.place(moved.evidence.document_id, new_entity.id.clone());
                }
                for owner in original
                    .into_iter()
                    .chain(separated_from)
                    .chain([new_entity])
                {
                    self.identity(owner, false);
                }
            }
            DecisionPayload::CannotLink { left, right } => {
                self.identity(left, false);
                self.identity(right, false);
            }
            DecisionPayload::Confirm { target } | DecisionPayload::Reject { target } => {
                if let DecisionTarget::Entity { members } = target {
                    for owner in members {
                        self.identity(owner, true);
                    }
                }
            }
            DecisionPayload::AliasAdd { owner, basis, .. }
            | DecisionPayload::AliasRemove { owner, basis, .. } => {
                match basis {
                    DecisionAliasBasis::Name { evidence, .. } => {
                        self.place(evidence.document_id, owner.id.clone());
                    }
                    DecisionAliasBasis::LegacyId { legacy } => self.identity(legacy, false),
                }
                self.identity(owner, false);
            }
            DecisionPayload::SelectCandidate {
                key,
                interpretation,
            } => {
                let selection = selection_key(&key)?;
                self.place(key.document_id, selection.clone());
                self.place(interpretation.evidence.document_id, selection.clone());
                for parent in interpretation.parents {
                    self.place(parent.key.document_id, selection.clone());
                }
            }
            DecisionPayload::ClearCandidateSelection { key, .. } => {
                let selection = selection_key(&key)?;
                self.place(key.document_id, selection);
            }
        }
        Ok(())
    }

    fn finish(self, view: &Query<'_>) -> Result<ReparsePeople, SqlError> {
        let ids = json(&self.owners.keys().collect::<Vec<_>>())?;
        let aliases: BTreeMap<_, _> = view
            .query_all(
                "SELECT e.id,e.canonical_id,e.identity_kind='deterministic'
                      AND e.normalized NOT LIKE '?doc:%'
                 FROM json_each(?1) i CROSS JOIN ers_entity e ON e.id=i.value",
                &[ids.as_str().into()],
                |row| {
                    Ok((
                        row.get_text(0)?,
                        (row.get_text(1)?, row.get_opt_i64(2)? == Some(1)),
                    ))
                },
            )?
            .into_iter()
            .collect();
        let mut kinds = BTreeMap::new();
        for (id, state_only) in self.owners {
            let (canonical, fixed) = aliases.get(&id).cloned().unwrap_or((id, false));
            let minor = state_only && fixed;
            kinds
                .entry(canonical)
                .and_modify(|only| *only &= minor)
                .or_insert(minor);
        }
        let mut people = ReparsePeople::default();
        for (document, subjects) in self.written {
            let found = people.0.entry(document).or_default();
            for subject in subjects {
                let id = aliases.get(&subject).map_or(subject.as_str(), |(id, _)| id);
                found.insert(id.into(), kinds.get(id).copied().unwrap_or(false));
            }
        }
        if !kinds.is_empty() {
            // 也保留决定之后才出现的关联，证据暂时撤下时仍可识别旧的归属。
            let docs = json(self.documents)?;
            let owners = json(&kinds.keys().collect::<Vec<_>>())?;
            view.for_each(
                "SELECT DISTINCT s.document_id,e.canonical_id
                 FROM json_each(?1) i CROSS JOIN ers_entity_mention s ON s.document_id=i.value
                 JOIN ers_entity e ON e.id IN (s.basis_entity_id,s.partition_entity_id,s.effective_entity_id)
                 WHERE e.canonical_id IN (SELECT value FROM json_each(?2))",
                &[docs.as_str().into(), owners.as_str().into()],
                |row| {
                    let owner = row.get_text(1)?;
                    people.0.entry(row.get_text(0)?).or_default().insert(owner.clone(), kinds[&owner]);
                    Ok(true)
                },
            )?;
        }
        Ok(people)
    }
}

fn json(value: &impl serde::Serialize) -> Result<String, SqlError> {
    serde_json::to_string(value).map_err(|_| SqlError::row_shape(0))
}

fn selection_key(key: &CandidateSelectionKey) -> Result<String, SqlError> {
    Ok(format!("selection:{}", json(key)?))
}
