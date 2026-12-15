//! 风险检测使用的只读接缝（D183）。快照须来自同一个项目、同一个读视图。

use clairmap_rules::risk::Facts;

/// 核心的存储适配器负责组装事实并把借用限定在同一快照内。
pub trait RiskRead {
    fn facts(&self) -> Facts<'_>;
}

/// 供检测器接入和上层测试使用的内存夹具。
pub struct RiskFixture<'a> {
    pub snapshot: Facts<'a>,
}

impl RiskRead for RiskFixture<'_> {
    fn facts(&self) -> Facts<'_> {
        self.snapshot
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::crypto::keystore::Secret32;
    use crate::infra::ids::HmacIds;
    use clairmap_contracts::finding::{AnchorKind, FindingType};
    use clairmap_rules::pack::PackOrigin;
    use clairmap_rules::risk::{BUILTIN_RISK_PACK, detect, load_risk_pack, stable_finding_id};

    #[test]
    fn grf_008_fixture_uses_the_project_hmac_callback() {
        let ids = HmacIds::new(Secret32::new([23; 32]));
        let fixture = RiskFixture {
            snapshot: Facts::default(),
        };
        let pack = load_risk_pack(BUILTIN_RISK_PACK, PackOrigin::Builtin).unwrap();
        let sign = |label: &str, parts: &[&[u8]]| ids.labelled(label, parts);
        let result = detect(&pack, fixture.facts(), &Default::default(), &sign).unwrap();
        assert!(result.findings.is_empty());
        let id = stable_finding_id(
            &sign,
            FindingType::BulkPiiExposure,
            AnchorKind::Project,
            "pii",
        )
        .unwrap();
        assert_eq!(id.len(), 36);
        assert!(
            stable_finding_id(
                &sign,
                FindingType::BulkPiiExposure,
                AnchorKind::Project,
                "pii\0"
            )
            .is_err()
        );
        let other = HmacIds::new(Secret32::new([24; 32]));
        let other_sign = |label: &str, parts: &[&[u8]]| other.labelled(label, parts);
        assert!(
            !id.eq(&stable_finding_id(
                &other_sign,
                FindingType::BulkPiiExposure,
                AnchorKind::Project,
                "pii"
            )
            .unwrap())
        );
    }
}

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::{
    common::Hlc,
    entity::{EntityAliasValue, EntitySummary, ProjectionState},
    finding::EvidenceBlock,
    ir::{BlockKind, ExternalRefKind, HiddenReason, TextOrigin},
    location::EvidenceRevision,
    ontology::{AttributePair, EntityType, Source, Status},
    relation::RelationSummary,
};
use clairmap_rules::{
    dict::Dictionaries,
    engine::arbitration::ManualSelections,
    pack::PackOrigin,
    risk::{
        BUILTIN_RISK_PACK, DocumentFact, EntityFact, ExternalFact, LoadedRiskPack, MentionFact,
        PasswordValues, RecordRole, RelationFact, RiskDictionary, RiskDictionaryDigest,
        load_risk_pack, risk_ruleset_fingerprint,
    },
};

use sha2::{Digest, Sha256};

use crate::{
    infra::{
        db::{Query, SqlError, hex_lower},
        ids::HmacIds,
    },
    modules::{
        extract::{self, GraphMention},
        graph, ingest, parse,
        resolve::{self, Position, ReadError, Snapshot},
    },
};

pub(crate) struct RiskRules {
    pub pack: LoadedRiskPack,
    pub fingerprint: String,
    pub disabled: BTreeSet<String>,
    active: extract::ActiveRuleset,
}

impl RiskRules {
    pub fn load(global: &Query<'_>, project: &Query<'_>) -> Result<Self, SqlError> {
        let pack = load_risk_pack(BUILTIN_RISK_PACK, PackOrigin::Builtin)
            .map_err(|_| SqlError::row_shape(0))?;
        let active = extract::active_ruleset(global, Some(project))?;
        let mut dictionaries = active
            .composition
            .dictionaries
            .iter()
            .filter_map(|entry| {
                let kind = active.ruleset.dictionaries().risk_kind(&entry.id)?;
                let mut digest = [0; 32];
                for (index, slot) in digest.iter_mut().enumerate() {
                    *slot =
                        u8::from_str_radix(entry.digest.get(index * 2..index * 2 + 2)?, 16).ok()?;
                }
                Some(RiskDictionaryDigest {
                    kind,
                    id: entry.id.clone(),
                    layer: "effective".into(),
                    digest,
                })
            })
            .collect::<Vec<_>>();
        dictionaries.push(RiskDictionaryDigest {
            kind: RiskDictionary::PlatformOwned,
            id: "clairmap.platform-registry".into(),
            layer: "builtin".into(),
            digest: Sha256::digest(clairmap_rules::builtin::registry()).into(),
        });
        let disabled = BTreeSet::new();
        let fingerprint = hex_lower(&risk_ruleset_fingerprint(
            &[&pack],
            &disabled,
            &dictionaries,
        ));
        Ok(Self {
            pack,
            fingerprint,
            disabled,
            active,
        })
    }

    pub fn dictionaries(&self) -> &Dictionaries {
        self.active.ruleset.dictionaries()
    }
}

struct Entity {
    canonical: String,
    kind: EntityType,
    value: Option<String>,
    attributes: Vec<AttributePair>,
    rejected: bool,
}

struct Mention {
    row: GraphMention,
    entity: Option<String>,
    revision: EvidenceRevision,
    hidden: Option<HiddenReason>,
    block: EvidenceBlock,
    origin: TextOrigin,
    eligible: bool,
}

struct External {
    document: String,
    kind: ExternalRefKind,
    target: String,
    block: Option<String>,
}

struct Relation {
    row: RelationSummary,
    documents: Vec<String>,
    attributes: Vec<AttributePair>,
}

#[derive(Default)]
pub(crate) struct RiskSnapshot {
    entities: BTreeMap<String, Entity>,
    mentions: Vec<Mention>,
    relations: Vec<Relation>,
    documents: Vec<String>,
    external: Vec<External>,
    pub legacy: BTreeMap<String, Vec<String>>,
    pub generation: u64,
}

impl PasswordValues for RiskSnapshot {
    fn password(&self, basis_id: &str) -> Option<&str> {
        self.entities.get(basis_id)?.value.as_deref()
    }
}

fn block_kind(kind: &BlockKind) -> EvidenceBlock {
    match kind {
        BlockKind::Comment { .. } => EvidenceBlock::Comment,
        BlockKind::Notes => EvidenceBlock::Notes,
        BlockKind::Metadata { .. } => EvidenceBlock::Metadata,
        BlockKind::Revision { .. } => EvidenceBlock::Revision,
        _ => EvidenceBlock::Body,
    }
}

pub(crate) fn documents(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    let mut all = Vec::new();
    loop {
        let after = all.last().map_or("", String::as_str);
        let page = ingest::search_document_ids(view, after, 512)?;
        if page.is_empty() {
            return Ok(all);
        }
        all.extend(page);
    }
}

impl RiskSnapshot {
    pub fn load(
        view: &Query<'_>,
        global: &Query<'_>,
        ids: &HmacIds,
        stopped: impl Fn() -> bool,
    ) -> Result<Self, ReadError> {
        let check = || {
            if stopped() {
                Err(ReadError::Budget)
            } else {
                Ok(())
            }
        };
        graph::with_snapshot(view, global, |graph| {
            if graph.projection().state != ProjectionState::Current {
                return Err(ReadError::Budget);
            }
            let mut snapshot = Self {
                generation: graph.generation,
                documents: documents(view)?,
                ..Self::default()
            };
            let mut assignments = BTreeMap::new();
            for state in [None, Some(Status::Rejected)] {
                let mut position = Position::default();
                loop {
                    check()?;
                    let filter = resolve::EntityFilter {
                        state,
                        ..Default::default()
                    };
                    let page = resolve::entity_page(graph, &filter, &position, 128)?;
                    for summary in page.items {
                        snapshot.entity(graph, summary, &mut assignments, &check)?;
                    }
                    let Some(next) = page.next else { break };
                    position = next;
                }
            }
            for document in &snapshot.documents {
                check()?;
                let Some(head) = parse::current_ir(view, document)? else {
                    continue;
                };
                let winners: BTreeSet<_> =
                    extract::arbitrate_document(view, document, ids, &ManualSelections::default())?
                        .map(|result| result.winners.into_iter().collect())
                        .unwrap_or_default();
                let mut blocks = BTreeMap::new();
                let mut after = None;
                loop {
                    check()?;
                    let page = parse::ir_blocks_after(view, document, head.generation, after, 128)?;
                    if page.is_empty() {
                        break;
                    }
                    after = page.last().map(|block| block.seq);
                    for block in page {
                        blocks.insert(
                            block.block_id,
                            (
                                block.seq,
                                block.hidden,
                                block_kind(&block.kind),
                                block.origin,
                            ),
                        );
                    }
                }
                let block_ids: BTreeMap<_, _> =
                    blocks.iter().map(|(id, (seq, ..))| (*seq, id)).collect();
                for reference in parse::ir_external_refs(view, document, head.generation)? {
                    snapshot.external.push(External {
                        document: document.clone(),
                        kind: reference.kind,
                        target: reference.target,
                        block: reference
                            .block_seq
                            .and_then(|seq| block_ids.get(&seq))
                            .map(|id| (*id).clone()),
                    });
                }
                for mut row in extract::graph_mentions(view, document, 100_001)? {
                    if row.example && !row.attributes.iter().any(|a| a.name == "example") {
                        row.attributes.push(AttributePair {
                            name: "example".into(),
                            value: "true".into(),
                        });
                    }
                    let Some((_, hidden, block, origin)) = blocks.get(&row.block_id).copied()
                    else {
                        continue;
                    };
                    let revision = EvidenceRevision {
                        hlc: Hlc::unpack(row.revision).map_err(|_| SqlError::row_shape(0))?,
                        client_id: row.revision_by.clone(),
                    };
                    let assignment = assignments.get(&(row.id.clone(), row.entity_type));
                    let natural = row
                        .canon_v
                        .zip(row.normalized.as_deref())
                        .and_then(|(v, value)| ids.entity_id(row.entity_type, v, value).ok());
                    let entity = if let Some(canonical) = assignment {
                        natural
                            .filter(|basis| {
                                snapshot
                                    .entities
                                    .get(basis)
                                    .is_some_and(|e| e.canonical == *canonical)
                            })
                            .or_else(|| Some(canonical.clone()))
                    } else {
                        natural.filter(|basis| {
                            snapshot.entities.get(basis).is_some_and(|e| e.rejected)
                        })
                    };
                    if let Some(basis) = &entity {
                        let canonical = &snapshot.entities[basis].canonical.clone();
                        for id in BTreeSet::from([basis, canonical]) {
                            let Some(item) = snapshot.entities.get_mut(id) else {
                                continue;
                            };
                            for attribute in &row.attributes {
                                if !item.attributes.contains(attribute) {
                                    item.attributes.push(attribute.clone());
                                }
                            }
                        }
                    }
                    let eligible = assignment.is_some() || winners.contains(&row.id);
                    snapshot.mentions.push(Mention {
                        row,
                        entity,
                        revision,
                        hidden,
                        block,
                        origin,
                        eligible,
                    });
                }
            }
            let mut position = Position::default();
            loop {
                check()?;
                // 跨文件推断的检测口径由 ADR-0054 S5 接入。
                let filter = graph::RelationFilter {
                    basis: Some(clairmap_contracts::relation::RelationBasis::Local),
                    ..Default::default()
                };
                let page = graph::relation_page(graph, &filter, &position, 128)?;
                for row in page.items {
                    let mut documents = BTreeSet::new();
                    let mut attributes = Vec::new();
                    let mut pos = Position::default();
                    check()?;
                    while let Some((show, next)) =
                        graph::relation_detail(graph, &row.id, &pos, 128)?
                    {
                        check()?;
                        documents.extend(
                            show.evidence
                                .into_iter()
                                .filter(|e| {
                                    !e.retired
                                        && !e.unavailable
                                        && !matches!(
                                            e.role.as_str(),
                                            "account" | "credential" | "xref_binding"
                                        )
                                })
                                .map(|e| e.document_id),
                        );
                        attributes = show.attributes;
                        let Some(next) = next else { break };
                        pos = next;
                    }
                    snapshot.relations.push(Relation {
                        row,
                        documents: documents.into_iter().collect(),
                        attributes,
                    });
                }
                let Some(next) = page.next else { break };
                position = next;
            }
            Ok(snapshot)
        })
    }

    fn entity(
        &mut self,
        graph: &Snapshot<'_, '_>,
        summary: EntitySummary,
        assignments: &mut BTreeMap<(String, EntityType), String>,
        check: &impl Fn() -> Result<(), ReadError>,
    ) -> Result<(), ReadError> {
        let canonical = summary.id;
        let mut position = Position::default();
        let mut legacy = Vec::new();
        check()?;
        while let Some((show, next)) = resolve::entity_detail(graph, &canonical, &position, 128)? {
            check()?;
            for evidence in show
                .evidence
                .into_iter()
                .filter(|e| !e.retired && !e.unavailable)
            {
                assignments
                    .entry((evidence.mention_id, summary.entity_type))
                    .or_insert_with(|| canonical.clone());
            }
            legacy.extend(
                show.aliases
                    .into_iter()
                    .filter_map(|alias| match alias.value {
                        EntityAliasValue::LegacyId { legacy_id } => Some(legacy_id),
                        _ => None,
                    }),
            );
            for member in show.members {
                self.entities.insert(
                    member.id,
                    Entity {
                        canonical: canonical.clone(),
                        kind: member.entity_type,
                        value: member.normalized,
                        attributes: Vec::new(),
                        rejected: summary.state == Status::Rejected,
                    },
                );
            }
            let Some(next) = next else { break };
            position = next;
        }
        if !legacy.is_empty() {
            self.legacy.insert(canonical.clone(), legacy);
        }
        {
            self.entities
                .entry(canonical.clone())
                .or_insert_with(|| Entity {
                    canonical: canonical.clone(),
                    kind: summary.entity_type,
                    value: summary
                        .normalized
                        .clone()
                        .or_else(|| Some(summary.label.clone())),
                    attributes: Vec::new(),
                    rejected: summary.state == Status::Rejected,
                });
        }
        Ok(())
    }

    pub fn with_facts<T>(
        &self,
        dictionaries: &Dictionaries,
        use_facts: impl FnOnce(&dyn RiskRead) -> T,
    ) -> T {
        let entities: Vec<_> = self
            .entities
            .iter()
            .map(|(id, row)| EntityFact {
                basis_id: id,
                canonical_id: &row.canonical,
                kind: row.kind,
                value: (!matches!(
                    row.kind,
                    EntityType::Credential
                        | EntityType::PrivateKey
                        | EntityType::AccessKey
                        | EntityType::ConnectionString
                        | EntityType::Webhook
                        | EntityType::PasswordHash
                ))
                .then_some(row.value.as_deref())
                .flatten(),
                attributes: &row.attributes,
                rejected: row.rejected,
            })
            .collect();
        let mentions: Vec<_> = self
            .mentions
            .iter()
            .map(|m| {
                let row = &m.row;
                let (record, record_role) =
                    row.record_role().map_or((None, None), |(group, role)| {
                        let role = match role {
                            "account" => Some(RecordRole::Account),
                            "target" | "host" | "service" => Some(RecordRole::Target),
                            _ => None,
                        };
                        (Some(group), role)
                    });
                MentionFact {
                    id: &row.id,
                    document: &row.document_id,
                    block: &row.block_id,
                    span: row.span,
                    revision: &m.revision,
                    basis_entity: m.entity.as_deref(),
                    connection_has_password: None,
                    value: (!matches!(
                        row.entity_type,
                        EntityType::Credential
                            | EntityType::PrivateKey
                            | EntityType::AccessKey
                            | EntityType::ConnectionString
                            | EntityType::Webhook
                            | EntityType::PasswordHash
                    ))
                    .then_some(row.normalized.as_deref().unwrap_or(&row.raw)),
                    kind: row.entity_type,
                    confidence: row.confidence,
                    source: row.source,
                    origin: m.origin,
                    attributes: &row.attributes,
                    live: !row.retired,
                    rejected: !m.eligible || row.partial,
                    strict: row.source == Source::Rule && !row.unbound,
                    hidden: m.hidden,
                    block_kind: m.block,
                    parent: row.parent_id.as_deref(),
                    record,
                    record_role,
                }
            })
            .collect();
        let relation_documents: Vec<Vec<_>> = self
            .relations
            .iter()
            .map(|r| r.documents.iter().map(String::as_str).collect())
            .collect();
        let relations: Vec<_> = self
            .relations
            .iter()
            .zip(&relation_documents)
            .map(|(r, docs)| RelationFact {
                id: &r.row.id,
                kind: r.row.relation_type,
                from: &r.row.from.id,
                to: &r.row.to.id,
                documents: docs,
                attributes: &r.attributes,
                rejected: r.row.state == Status::Rejected,
            })
            .collect();
        let documents: Vec<_> = self
            .documents
            .iter()
            .map(|id| DocumentFact {
                id,
                sensitivity: None,
            })
            .collect();
        let external_refs: Vec<_> = self
            .external
            .iter()
            .map(|r| ExternalFact {
                document: &r.document,
                kind: r.kind,
                block_id: r.block.as_deref(),
                target: &r.target,
                entity_id: None,
            })
            .collect();
        let organization_names: Vec<_> = entities
            .iter()
            .filter(|e| e.kind == EntityType::Organization)
            .filter_map(|e| e.value)
            .collect();
        use_facts(&RiskFixture {
            snapshot: Facts {
                entities: &entities,
                mentions: &mentions,
                relations: &relations,
                documents: &documents,
                external_refs: &external_refs,
                organization_names: &organization_names,
                dictionaries: Some(dictionaries),
                password: Some(self),
            },
        })
    }
}

pub(crate) fn entity_label(
    graph: &Snapshot<'_, '_>,
    id: &str,
) -> Result<Option<EntitySummary>, ReadError> {
    resolve::entity_detail(graph, id, &Position::default(), 1)
        .map(|row| row.map(|(show, _)| show.entity))
}
