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

    #[test]
    fn grf_008_builtin_risk_fingerprint_matches_assembled_rules() {
        let project = crate::modules::ingest::test_support::TestProject::new();
        let runtime = project.env.engine().runtime().unwrap();
        assert!(
            runtime
                .global
                .read(|global| {
                    Ok(project
                        .session
                        .db
                        .read(|local| {
                            let current = RiskRules::fingerprint(global, local)?;
                            Ok(current == RiskRules::assemble(global, local)?.fingerprint)
                        })
                        .unwrap())
                })
                .unwrap()
        );
    }
}

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, OnceLock},
};

use clairmap_contracts::{
    common::Hlc,
    finding::EvidenceBlock,
    ir::{BlockKind, ExternalRefKind, HiddenReason, TextOrigin},
    location::EvidenceRevision,
    ontology::{AttributePair, EntityType, Source, Status},
    relation::{RelationEndpoint, RelationSummary},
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
        graph::{self, RiskReadError},
        ingest, parse,
        resolve::{self, ReadError, Snapshot},
    },
};

pub(crate) struct RiskRules {
    pub pack: LoadedRiskPack,
    pub fingerprint: String,
    pub disabled: BTreeSet<String>,
    dictionaries: Dictionaries,
}

impl RiskRules {
    /// 读命令只需要指纹。内置资料的摘要直接从内嵌文本计算。
    pub fn fingerprint(global: &Query<'_>, project: &Query<'_>) -> Result<String, SqlError> {
        static BUILTIN: OnceLock<String> = OnceLock::new();
        if extract::has_user_dictionaries(global, project)? {
            return extract::cached_fingerprint(
                global,
                project,
                extract::FingerprintUse::Risk,
                || Ok(Self::assemble(global, project)?.fingerprint),
            );
        }
        if let Some(fingerprint) = BUILTIN.get() {
            return Ok(fingerprint.clone());
        }
        let pack = load_risk_pack(BUILTIN_RISK_PACK, PackOrigin::Builtin)
            .map_err(|_| SqlError::row_shape(0))?;
        let digests = clairmap_rules::builtin::dictionaries()
            .iter()
            .filter_map(|(file, text)| {
                let id = file.strip_suffix(".dict.toml")?;
                let kind = match id {
                    "clairmap.weak-password" => RiskDictionary::WeakPassword,
                    "clairmap.public-suffix" | "clairmap.internal-suffix" => {
                        RiskDictionary::InternalSuffix
                    }
                    "clairmap.platform-owned" => RiskDictionary::PlatformOwned,
                    _ => return None,
                };
                Some(RiskDictionaryDigest {
                    kind,
                    id: id.into(),
                    layer: "effective".into(),
                    digest: Sha256::digest(text).into(),
                })
            })
            .collect();
        let fingerprint = fingerprint_of(&pack, &BTreeSet::new(), digests);
        Ok(BUILTIN.get_or_init(|| fingerprint).clone())
    }

    pub fn load(global: &Query<'_>, project: &Query<'_>) -> Result<Arc<Self>, SqlError> {
        // 只有内嵌材料可以跨项目、跨快照复用。用户词典始终在当前快照生效。
        static BUILTIN: OnceLock<Arc<RiskRules>> = OnceLock::new();
        if extract::has_user_dictionaries(global, project)? {
            return Self::assemble(global, project).map(Arc::new);
        }
        if let Some(rules) = BUILTIN.get() {
            return Ok(Arc::clone(rules));
        }
        let rules = Arc::new(Self::assemble(global, project)?);
        Ok(Arc::clone(BUILTIN.get_or_init(|| rules)))
    }

    fn assemble(global: &Query<'_>, project: &Query<'_>) -> Result<Self, SqlError> {
        let pack = load_risk_pack(BUILTIN_RISK_PACK, PackOrigin::Builtin)
            .map_err(|_| SqlError::row_shape(0))?;
        let input = extract::dictionary_input(global, Some(project), false)?;
        let selected = clairmap_rules::dict::select_dictionaries(&input.dictionaries);
        let vocabulary = toml::from_str(clairmap_rules::builtin::vocabulary())
            .map_err(|_| SqlError::row_shape(0))?;
        let registry = toml::from_str(clairmap_rules::builtin::registry())
            .map_err(|_| SqlError::row_shape(0))?;
        let dictionaries = Dictionaries::for_risk(
            &selected,
            &registry,
            &clairmap_rules::vocab::Vocab::from_contract(&vocabulary),
        );
        let digests = input
            .info
            .iter()
            .filter_map(|entry| {
                let kind = dictionaries.risk_kind(&entry.id)?;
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
        let disabled = BTreeSet::new();
        let fingerprint = fingerprint_of(&pack, &disabled, digests);
        Ok(Self {
            pack,
            fingerprint,
            disabled,
            dictionaries,
        })
    }

    #[cfg(test)]
    pub(crate) fn measure_uncached_rules(
        global: &Query<'_>,
        project: &Query<'_>,
    ) -> Result<std::time::Duration, SqlError> {
        let start = std::time::Instant::now();
        let _ = Self::assemble(global, project)?;
        Ok(start.elapsed())
    }

    pub fn dictionaries(&self) -> &Dictionaries {
        &self.dictionaries
    }
}

fn fingerprint_of(
    pack: &LoadedRiskPack,
    disabled: &BTreeSet<String>,
    mut digests: Vec<RiskDictionaryDigest>,
) -> String {
    digests.push(RiskDictionaryDigest {
        kind: RiskDictionary::PlatformOwned,
        id: "clairmap.platform-registry".into(),
        layer: "builtin".into(),
        digest: Sha256::digest(clairmap_rules::builtin::registry()).into(),
    });
    hex_lower(&risk_ruleset_fingerprint(&[pack], disabled, &digests))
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

struct PendingMention {
    mention: Mention,
    assignment: Option<String>,
    natural: Option<String>,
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

impl RiskSnapshot {
    pub fn load(
        view: &Query<'_>,
        global: &Query<'_>,
        ids: &HmacIds,
        documents: &[String],
        stopped: impl Fn() -> bool,
    ) -> Result<Self, RiskReadError> {
        graph::with_risk_snapshot(view, global, |graph| {
            Self::read_documents(view, graph, ids, documents, &stopped)
        })
    }

    fn read_documents(
        view: &Query<'_>,
        graph: &Snapshot<'_, '_>,
        ids: &HmacIds,
        documents: &[String],
        stopped: &impl Fn() -> bool,
    ) -> Result<Self, RiskReadError> {
        let check = || {
            if stopped() {
                Err(ReadError::Budget)
            } else {
                Ok(())
            }
        };
        let mut inputs = Vec::new();
        for document in documents {
            check()?;
            if let Some(generation) = graph::risk_input(view, document)?
                && ingest::search_document(view, document)?
            {
                inputs.push((document.clone(), generation));
            }
        }
        // 按资料 ID 取属性，使增量与全量的取值顺序一致。
        inputs.sort_unstable();
        let mut snapshot = Self {
            generation: graph.generation,
            documents: inputs.iter().map(|(doc, _)| doc.clone()).collect(),
            ..Self::default()
        };
        let mut pending = Vec::new();
        let mut canonicals = BTreeSet::new();
        let mut unmatched = BTreeSet::new();
        for relation in graph::risk_relations(graph, &snapshot.documents, stopped)? {
            canonicals.extend([
                relation.relation.from.id.clone(),
                relation.relation.to.id.clone(),
            ]);
            snapshot.relations.push(Relation {
                row: relation.relation,
                documents: relation.documents,
                attributes: relation.attributes,
            });
        }
        let relation_documents: BTreeSet<_> = snapshot
            .relations
            .iter()
            .flat_map(|relation| relation.documents.iter().map(String::as_str))
            .collect();
        for (document, generation) in &inputs {
            check()?;
            let rows = extract::graph_mentions(view, document, 100_001)?;
            let external = parse::ir_external_refs(view, document, *generation)?;
            // 纯网络地址和服务清单只登记已覆盖。风险关系与外部引用走完整的证据核对。
            if external.is_empty()
                && !relation_documents.contains(document.as_str())
                && rows.iter().all(|row| {
                    matches!(
                        row.entity_type,
                        EntityType::Ip | EntityType::Cidr | EntityType::Service
                    )
                })
            {
                continue;
            }
            let assignments: BTreeMap<_, _> = resolve::risk_assignments(graph, document, &rows)?
                .into_iter()
                .map(|(mention, kind, canonical)| ((mention, kind), canonical))
                .collect();
            canonicals.extend(assignments.values().cloned());
            // 已分配的支持已经过图谱仲裁。仅无实体的候选需要按旧口径复核胜者。
            let winners: BTreeSet<_> = if rows.iter().any(|row| {
                !row.retired
                    && !row.partial
                    && !assignments.contains_key(&(row.id.clone(), row.entity_type))
            }) {
                match crate::modules::rsk::publication_winners(view, document)? {
                    Some(winners) => winners,
                    None => extract::arbitrate_document(
                        view,
                        document,
                        ids,
                        &ManualSelections::default(),
                    )?
                    .map(|result| result.winners.into_iter().collect())
                    .unwrap_or_default(),
                }
            } else {
                BTreeSet::new()
            };
            let mut blocks = BTreeMap::new();
            let mut after = None;
            loop {
                check()?;
                let page = parse::risk_blocks_after(view, document, *generation, after)?;
                if page.is_empty() {
                    break;
                }
                after = page.last().map(|block| block.seq);
                for block in page {
                    blocks.insert(
                        block.id,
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
            for reference in external {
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
            for mut row in rows {
                if row.example && !row.attributes.iter().any(|a| a.name == "example") {
                    row.attributes.push(AttributePair {
                        name: "example".into(),
                        value: "true".into(),
                    });
                }
                let Some((_, hidden, block, origin)) = blocks.get(&row.block_id).copied() else {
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
                if assignment.is_none() {
                    unmatched.extend(natural.iter().cloned());
                }
                let eligible = assignment.is_some() || winners.contains(&row.id);
                pending.push(PendingMention {
                    assignment: assignment.cloned(),
                    natural,
                    mention: Mention {
                        row,
                        entity: None,
                        revision,
                        hidden,
                        block,
                        origin,
                        eligible,
                    },
                });
            }
        }
        if canonicals.is_empty() && unmatched.is_empty() {
            snapshot.mentions = pending.into_iter().map(|item| item.mention).collect();
            return Ok(snapshot);
        }
        let members = resolve::risk_members(graph, &canonicals, &unmatched)?;
        for row in members.members {
            snapshot.entities.insert(
                row.member.id,
                Entity {
                    canonical: row.canonical,
                    kind: row.member.entity_type,
                    value: if row.member.retired {
                        None
                    } else {
                        row.member.normalized
                    },
                    attributes: Vec::new(),
                    rejected: row.state == Status::Rejected,
                },
            );
        }
        for (canonical, alias) in members.legacy {
            snapshot.legacy.entry(canonical).or_default().push(alias);
        }
        for PendingMention {
            mut mention,
            assignment,
            natural,
        } in pending
        {
            mention.entity = if let Some(canonical) = assignment {
                natural
                    .filter(|id| {
                        snapshot
                            .entities
                            .get(id)
                            .is_some_and(|member| member.canonical == canonical)
                    })
                    .or_else(|| {
                        snapshot
                            .entities
                            .contains_key(&canonical)
                            .then_some(canonical)
                    })
            } else {
                natural.filter(|id| {
                    snapshot
                        .entities
                        .get(id)
                        .is_some_and(|member| member.rejected)
                })
            };
            snapshot.mentions.push(mention);
        }
        snapshot.collect_attributes();
        Ok(snapshot)
    }

    /// 同一读事务里补入反查命中的资料，避免为扩大锚点范围再读一次本批资料。
    pub fn include(&mut self, mut related: Self) {
        self.mentions.append(&mut related.mentions);
        self.mentions.sort_unstable_by(|a, b| {
            (&a.row.document_id, &a.row.id).cmp(&(&b.row.document_id, &b.row.id))
        });
        self.entities.append(&mut related.entities);
        self.legacy.append(&mut related.legacy);
        self.documents.append(&mut related.documents);
        self.documents.sort_unstable();
        self.external.append(&mut related.external);
        self.relations.append(&mut related.relations);
        self.relations
            .sort_unstable_by(|a, b| a.row.id.cmp(&b.row.id));
        self.relations.dedup_by(|a, b| a.row.id == b.row.id);
        for entity in self.entities.values_mut() {
            entity.attributes.clear();
        }
        self.collect_attributes();
    }

    fn collect_attributes(&mut self) {
        for mention in &self.mentions {
            if let Some(basis) = &mention.entity {
                let canonical = self.entities[basis].canonical.clone();
                let ids = [
                    Some(basis.as_str()),
                    (canonical != *basis).then_some(canonical.as_str()),
                ];
                for id in ids.into_iter().flatten() {
                    if let Some(item) = self.entities.get_mut(id) {
                        for attribute in &mention.row.attributes {
                            if !item.attributes.contains(attribute) {
                                item.attributes.push(attribute.clone());
                            }
                        }
                    }
                }
            }
        }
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
) -> Result<Option<RelationEndpoint>, ReadError> {
    resolve::risk_label(graph, id)
}
