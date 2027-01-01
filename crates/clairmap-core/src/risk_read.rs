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
// 暂时保留位置，避免和在改这个文件的分支冲突。
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::*;
    use crate::infra::crypto::keystore::Secret32;
    use crate::infra::ids::HmacIds;
    use clairmap_contracts::common::Span;
    use clairmap_contracts::finding::{AnchorKind, FindingType};
    use clairmap_contracts::ontology::RelationType;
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

    fn account(canonical: &str, old_value: Option<&str>) -> Entity {
        Entity {
            canonical: canonical.into(),
            kind: EntityType::Account,
            value: old_value.map(str::to_owned),
            attributes: Vec::new(),
            rejected: false,
            confirmed: false,
        }
    }

    fn support(id: &str, document: &str, basis: &str, value: &str) -> Mention {
        Mention {
            row: GraphMention {
                id: id.into(),
                document_id: document.into(),
                block_id: id.into(),
                span: Span { start: 0, end: 4 },
                parts: Vec::new(),
                entity_type: EntityType::Account,
                raw: String::new(),
                normalized: Some(value.into()),
                canon_v: Some(1),
                attributes: Vec::new(),
                parent_id: None,
                confidence: 0.9,
                source: Source::Rule,
                created_hlc: 0,
                revision: 0,
                revision_by: String::new(),
                retired: false,
                example: false,
                partial: false,
                unbound: false,
            },
            entity: Some(basis.into()),
            revision: EvidenceRevision {
                hlc: Hlc {
                    wall_ms: 0,
                    counter: 0,
                },
                client_id: String::new(),
            },
            hidden: None,
            block: EvidenceBlock::Body,
            origin: TextOrigin::Native,
            eligible: true,
        }
    }

    fn account_value_is(snapshot: &RiskSnapshot, id: &str, expected: Option<&str>) {
        snapshot.with_facts(&Dictionaries::default(), |reader| {
            assert!(
                reader
                    .facts()
                    .entities
                    .iter()
                    .any(|e| e.basis_id == id && e.value == expected)
            );
        });
    }

    fn account_support(mention: &Mention, canonical: &str) -> RiskAccountSupport {
        RiskAccountSupport {
            canonical: canonical.into(),
            member: mention.entity.clone().unwrap(),
            document: mention.row.document_id.clone(),
            mention: mention.row.id.clone(),
            value: mention.row.normalized.clone(),
            attributes: mention.row.attributes.clone(),
            confidence: mention.row.confidence,
            example: mention.row.example,
        }
    }

    #[test]
    fn grf_002_current_account_values_are_independent_of_snapshot_and_member_order() {
        for (left, right) in [("member-1", "member-2"), ("member-2", "member-1")] {
            let left_support = support("first", "doc-a", left, "current-user@host");
            let right_support = support("second", "doc-b", right, "other-user@host");
            let mut unknown = support("unknown", "doc-0", "root", "?doc:doc-0#uncertain-user");
            unknown.row.confidence = 1.0;
            let part = |local: Mention, reverse: bool| {
                let mut supports = [&left_support, &right_support, &unknown];
                if reverse {
                    supports.reverse();
                }
                let mut snapshot = RiskSnapshot {
                    entities: BTreeMap::from([
                        ("root".into(), account("root", Some("old-user@host"))),
                        (left.into(), account("root", Some("current-user@host"))),
                        (right.into(), account("root", Some("other-user@host"))),
                    ]),
                    account_supports: BTreeMap::from([("root".into(), AccountSupports::default())]),
                    mentions: vec![local],
                    ..RiskSnapshot::default()
                };
                for support in supports {
                    snapshot
                        .record_account_support(account_support(support, "root"))
                        .unwrap();
                }
                snapshot
            };
            for reverse in [false, true] {
                let mut a = part(
                    support("first", "doc-a", left, "current-user@host"),
                    reverse,
                );
                let mut b = part(
                    support("second", "doc-b", right, "other-user@host"),
                    !reverse,
                );
                account_value_is(&a, "root", Some("current-user@host"));
                account_value_is(&b, "root", Some("current-user@host"));
                if reverse {
                    std::mem::swap(&mut a, &mut b);
                }
                a.include(b);
                account_value_is(&a, "root", Some("current-user@host"));
                account_value_is(&a, left, Some("current-user@host"));
                account_value_is(&a, right, Some("other-user@host"));
                let mut own = support("third", "doc-c", "root", "old-user@host");
                own.row.confidence = 0.7;
                a.record_account_support(account_support(&own, "root"))
                    .unwrap();
                account_value_is(&a, "root", Some("old-user@host"));
            }
        }
    }

    fn reuse_with_account_support(right: Mention) -> RiskSnapshot {
        let secret = "shared-credential";
        let credential = |id, doc| {
            let mut m = support(id, doc, secret, "");
            m.row.entity_type = EntityType::Credential;
            m.row.normalized = None;
            m.row.attributes.push(AttributePair {
                name: "credential_kind".into(),
                value: "password".into(),
            });
            m
        };
        let relation = |id: &str, account: &str, document: &str| Relation {
            row: RelationSummary {
                id: id.into(),
                relation_type: RelationType::UsesCredential,
                from: RelationEndpoint {
                    id: account.into(),
                    entity_type: EntityType::Account,
                    label: String::new(),
                    normalized: None,
                },
                to: RelationEndpoint {
                    id: secret.into(),
                    entity_type: EntityType::Credential,
                    label: String::new(),
                    normalized: None,
                },
                state: Status::Candidate,
                sources: vec![Source::Rule],
                confidence: 0.9,
                confidence_evidence: None,
                cross_document: None,
                records: Vec::new(),
                evidence_count: 1,
                base_edge_count: None,
                retired: false,
            },
            documents: vec![document.into()],
            attributes: Vec::new(),
        };
        let mut secret_entity = account(secret, None);
        secret_entity.kind = EntityType::Credential;
        let left = support("left-support", "doc-a", "left", "?doc:doc-a#same-user");
        let account_supports = BTreeMap::from([
            ("left".into(), AccountSupports::default()),
            ("right".into(), AccountSupports::default()),
        ]);
        let supports = [
            account_support(&left, "left"),
            account_support(&right, "right"),
        ];
        let take = if right.row.retired { 1 } else { 2 };
        let mut snapshot = RiskSnapshot {
            entities: BTreeMap::from([
                ("left".into(), account("left", Some("?doc:doc-a#same-user"))),
                (
                    "right".into(),
                    account("right", Some("?doc:doc-b#old-user")),
                ),
                (secret.into(), secret_entity),
            ]),
            account_supports,
            mentions: vec![
                left,
                right,
                credential("secret-a", "doc-a"),
                credential("secret-b", "doc-b"),
            ],
            relations: vec![
                relation("rel-a", "left", "doc-a"),
                relation("rel-b", "right", "doc-b"),
            ],
            documents: vec!["doc-a".into(), "doc-b".into()],
            ..RiskSnapshot::default()
        };
        for support in supports.into_iter().take(take) {
            snapshot.record_account_support(support).unwrap();
        }
        snapshot
    }

    fn assert_no_cross_account_reuse(snapshot: &RiskSnapshot) {
        let pack = load_risk_pack(BUILTIN_RISK_PACK, PackOrigin::Builtin).unwrap();
        let ids = HmacIds::new(Secret32::new([23; 32]));
        let sign = |label: &str, parts: &[&[u8]]| ids.labelled(label, parts);
        snapshot.with_facts(&Dictionaries::default(), |reader| {
            let results = detect(&pack, reader.facts(), &Default::default(), &sign).unwrap();
            assert!(
                !results
                    .findings
                    .iter()
                    .any(|f| f.finding_type == FindingType::PasswordReuse
                        && f.subkind == "cross_account")
            );
        });
    }

    #[test]
    fn grf_002_same_current_username_does_not_prove_cross_account_reuse() {
        let right = support("right-support", "doc-b", "right", "?doc:doc-b#same-user");
        assert_no_cross_account_reuse(&reuse_with_account_support(right));
    }

    #[test]
    fn grf_002_retired_account_support_never_supplies_an_old_username() {
        let mut right = support("right-support", "doc-b", "right", "?doc:doc-b#other-user");
        right.row.retired = true;
        let snapshot = reuse_with_account_support(right);
        account_value_is(&snapshot, "right", None);
        assert_no_cross_account_reuse(&snapshot);
    }

    #[test]
    fn grf_002_account_support_query_pages_and_filters_current_proofs() {
        use crate::modules::ingest::{
            self, DocumentVisibility,
            test_support::{TestProject, write_tx},
        };
        use serde_json::json;

        let p = TestProject::new();
        let engine = p.env.engine();
        let command = |name, args| engine.run_command(name, args).unwrap().data;
        let add = |paragraphs: &[&str]| {
            let note = command(
                "note.add",
                json!({"text":paragraphs.join("\n"),"no_parse":true}),
            );
            let doc = note["document_id"].as_str().unwrap().to_owned();
            graph::stage_paragraphs(&p.session, &doc, 1, false, paragraphs);
            doc
        };
        let first = add(&["账号 admin"]);
        let many = add(&["账号 fictviewer"; 260]);
        graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
            command("pipeline.run", json!({"segment":["extract","graph"]}));
        });
        let account = |doc| {
            command("entity.list", json!({"type":"account","doc":doc}))["items"][0]["id"].clone()
        };
        let merged = command(
            "entity.merge",
            json!({"a":account(&first),"b":account(&many)}),
        );
        let canonical = merged["canonical_entity_ids"][0].as_str().unwrap();
        let read = || {
            p.runtime
                .global
                .read(|global| {
                    Ok(p.session.db.read(|view| {
                        Ok(graph::with_risk_snapshot(view, global, |snapshot| {
                            let mut counts = (0, 0, 0);
                            resolve::risk_account_supports(
                                snapshot,
                                [canonical].into_iter(),
                                &|| false,
                                |support| {
                                    if support.document == first {
                                        counts.0 += 1;
                                        counts.2 += usize::from(support.example);
                                    }
                                    if support.document == many {
                                        counts.1 += 1;
                                    }
                                    Ok(())
                                },
                            )?;
                            Ok(counts)
                        }))
                    }))
                })
                .unwrap()
                .unwrap()
                .unwrap()
        };
        assert_eq!(read(), (1, 260, 0), "支持跨页时须全部读到");
        for (label, retired, generation, revision_delta) in [
            ("退役支持", true, 1, 0),
            ("解析代次不符", false, 2, 0),
            ("载荷修订不符", false, 1, 1),
        ] {
            write_tx(&p.session, |tx| {
                resolve::set_risk_support_fixture(tx, &first, retired, generation, revision_delta)
            });
            assert_eq!(read(), (0, 260, 0), "{label}不能提供账号值");
            write_tx(&p.session, |tx| {
                resolve::set_risk_support_fixture(tx, &first, false, 1, -revision_delta)
            });
        }
        for (label, retired, partial) in [("退役提及", true, false), ("不完整提及", false, true)]
        {
            write_tx(&p.session, |tx| {
                extract::set_risk_mention_fixture(tx, &first, retired, false, partial)
            });
            assert_eq!(read(), (0, 260, 0), "{label}不能提供账号值");
            write_tx(&p.session, |tx| {
                extract::set_risk_mention_fixture(tx, &first, false, false, false)
            });
        }
        write_tx(&p.session, |tx| {
            extract::set_risk_mention_fixture(tx, &first, false, true, false)
        });
        assert_eq!(read(), (1, 260, 1), "示例提及随示例标记交给账号取值");
        write_tx(&p.session, |tx| {
            ingest::retire_visibility(tx, &first, DocumentVisibility::History)?;
            graph::invalidate_historical_document(tx, &first)
        });
        assert_eq!(read(), (0, 260, 0), "历史资料不能提供账号值");
    }

    #[test]
    fn grf_002_split_restores_current_example_only_account_name() {
        use crate::modules::ingest::test_support::{TestProject, write_tx};
        use serde_json::json;

        let p = TestProject::new();
        let engine = p.env.engine();
        let command = |name, args| engine.run_command(name, args).unwrap().data;
        let add = |text: &str| {
            let note = command("note.add", json!({"text":text,"no_parse":true}));
            let doc = note["document_id"].as_str().unwrap().to_owned();
            graph::stage_paragraphs(&p.session, &doc, 1, false, &[text]);
            doc
        };
        let example = add("username=fictexamplereader");
        let ordinary = add("username=fictcurrentreader");
        graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
            command("pipeline.run", json!({"segment":["extract","graph"]}));
        });
        write_tx(&p.session, |tx| {
            extract::set_risk_mention_fixture(tx, &example, false, true, false)
        });
        let account = |doc: &str| {
            command("entity.list", json!({"type":"account","doc":doc}))["items"][0]["id"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let snapshot = || {
            let ids = HmacIds::new(p.session.keys.id_key());
            p.runtime
                .global
                .read(|global| {
                    Ok(p.session.db.read(|view| {
                        Ok(RiskSnapshot::load(
                            view,
                            global,
                            &ids,
                            &[example.clone(), ordinary.clone()],
                            || false,
                        ))
                    }))
                })
                .unwrap()
                .unwrap()
                .unwrap()
        };

        let left = account(&example);
        let right = account(&ordinary);
        let detail = command("entity.show", json!({"id":left}));
        let mention = detail["evidence"][0]["mention_id"].as_str().unwrap();
        let example_value = detail["entity"]["normalized"].as_str().unwrap();
        let ordinary_detail = command("entity.show", json!({"id":right}));
        let ordinary_value = ordinary_detail["entity"]["normalized"].as_str().unwrap();
        account_value_is(&snapshot(), &left, Some(example_value));

        let merged = command("entity.merge", json!({"a":left,"b":right}));
        let merged = merged["canonical_entity_ids"][0].as_str().unwrap();
        let together = snapshot();
        account_value_is(&together, merged, Some(ordinary_value));
        together.with_facts(&Dictionaries::default(), |reader| {
            let supports = &reader.facts().account_supports.unwrap()[merged];
            assert_eq!(supports.len(), 1, "混合支持只采用非示例用户名");
            assert_eq!(supports[0].username, Some("fictcurrentreader"));
        });

        command("entity.split", json!({"id":merged,"mention":[mention]}));
        account_value_is(&snapshot(), &account(&example), Some(example_value));
    }

    #[test]
    fn grf_002_worker_pending_private_key_mention_enters_plaintext_findings() {
        use crate::modules::{graph, ingest::test_support::TestProject};
        use serde_json::json;

        let project = TestProject::new();
        let engine = project.env.engine();
        let note = engine
            .run_command("note.add", json!({"text":"私钥样本", "no_parse":true}))
            .unwrap()
            .data;
        let document = note["document_id"].as_str().unwrap().to_owned();
        let body = [
            "-----BEGIN RSA ",
            "PRIVATE KEY-----\n",
            "MIIBOgIBAAJBAKj34GkxFhD90vcNLYLInFEX6Ppy1tPf9Cnzj4p4WGeKLs1Pt8Qu\n",
            "-----END RSA ",
            "PRIVATE KEY-----",
        ]
        .concat();
        graph::stage_paragraphs(&project.session, &document, 1, false, &[&body]);
        graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
            engine
                .run_command("pipeline.run", json!({"segment":["extract","graph"]}))
                .unwrap();
        });
        engine
            .run_command("finding.run", json!({"all":true}))
            .unwrap();
        let listing = engine
            .run_command("finding.list", json!({"doc":document}))
            .unwrap()
            .data;
        let findings = listing["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["type"] == "plaintext_credential")
            .collect::<Vec<_>>();
        assert_eq!(findings.len(), 1, "当前私钥提及应出一条明文凭据发现");
        assert_eq!(findings[0]["subject"]["kind"], "mention");
        assert!(
            !findings[0]["subject"]["label"]
                .as_str()
                .unwrap_or_default()
                .contains("BEGIN RSA")
        );

        let export = project.env.root().join("private-key-findings.json");
        engine
            .run_command(
                "finding.export",
                json!({
                    "out": export,
                    "format": "json",
                    "rows": "evidence",
                    "without_values": true,
                }),
            )
            .unwrap();
        let exported = std::fs::read_to_string(export).unwrap();
        assert!(!exported.contains("BEGIN RSA"));
    }

    #[test]
    fn grf_002_private_key_pending_gate_keeps_competing_and_non_private_rows_out() {
        let pending = || {
            let mut key = support("pending", "doc", "pending", "").row;
            key.entity_type = EntityType::PrivateKey;
            key.normalized = None;
            key.canon_v = None;
            key.attributes = vec![AttributePair {
                name: "canon_pending".into(),
                value: "worker".into(),
            }];
            key
        };
        let key = pending();
        let winners = BTreeSet::new();
        assert!(eligible_mention(&key, false, &winners, &[], false));
        assert!(!eligible_mention(&key, false, &winners, &[], true));

        let winner_locations = vec![(
            key.block_id.clone(),
            Span {
                start: key.span.start,
                end: key.span.end + 1,
            },
        )];
        assert!(!eligible_mention(
            &key,
            false,
            &BTreeSet::from(["winner".into()]),
            &winner_locations,
            false,
        ));

        let mut public_key = pending();
        public_key.entity_type = EntityType::PublicKey;
        assert!(!eligible_mention(&public_key, false, &winners, &[], false));
        let mut canonical = pending();
        canonical.canon_v = Some(1);
        assert!(!eligible_mention(&canonical, false, &winners, &[], false));

        for (retired, partial, unbound) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let mut blocked = pending();
            blocked.retired = retired;
            blocked.partial = partial;
            blocked.unbound = unbound;
            assert!(!eligible_mention(&blocked, false, &winners, &[], false));
        }
        for pending_marker in [None, Some("model"), Some("worker")] {
            let mut blocked = pending();
            blocked.attributes.clear();
            if let Some(value) = pending_marker {
                blocked.attributes.push(AttributePair {
                    name: "canon_pending".into(),
                    value: value.into(),
                });
            }
            assert_eq!(
                eligible_mention(&blocked, false, &winners, &[], false),
                pending_marker == Some("worker")
            );
        }
        for kind in [EntityType::Certificate, EntityType::FilePath] {
            let mut unrelated = pending();
            unrelated.entity_type = kind;
            assert!(!eligible_mention(&unrelated, false, &winners, &[], false));
        }
    }

    #[test]
    fn grf_002_rejected_private_key_mention_uses_database_gate() {
        let project = crate::modules::ingest::test_support::TestProject::new();
        let document = "doc-rejected";
        let mention = "mention-rejected";
        let entity = "ent-rejected";
        project
            .session
            .db
            .tamper_for_tests(&format!(
                // xtask-allow(R1): 测试夹具直接写 resolve 模块的表，验证数据库驳回门控。
                "INSERT INTO ers_entity(id,entity_type,identity_kind,canon_v,normalized,canonical_id,label,state,confidence,created_by,created_hlc) VALUES ('{entity}','private_key','private_key',1,'fingerprint','{entity}',NULL,'rejected',1.0,'test',1);\
                 INSERT INTO ers_entity_mention(basis_entity_id,mention_id,support_role,document_id,evidence_generation,payload_revision,source,created_by,created_hlc,effective_entity_id) VALUES ('{entity}','{mention}','subject','{document}',1,1,'rule','test',1,'{entity}');"
            ))
            .unwrap();
        let rejected = project
            .session
            .db
            .read(|view| resolve::rejected_mentions(view, document))
            .unwrap();
        assert!(rejected.contains(mention));
        let mut key = support(mention, document, mention, "").row;
        key.entity_type = EntityType::PrivateKey;
        key.canon_v = None;
        key.attributes = vec![AttributePair {
            name: "canon_pending".into(),
            value: "worker".into(),
        }];
        assert!(!eligible_mention(
            &key,
            false,
            &BTreeSet::new(),
            &[],
            rejected.contains(mention),
        ));
    }
}

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, OnceLock},
};

use clairmap_contracts::{
    common::{Hlc, Span},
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
        AccountSupportFact, BUILTIN_RISK_PACK, DocumentFact, EntityFact, ExternalFact,
        LoadedRiskPack, MentionFact, PasswordValues, RecordRole, RelationFact, RiskDictionary,
        RiskDictionaryDigest, load_risk_pack, risk_ruleset_fingerprint,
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
        resolve::{self, ReadError, RiskAccountSupport, Snapshot},
    },
};

pub(crate) struct RiskRules {
    pub pack: LoadedRiskPack,
    pub fingerprint: String,
    pub disabled: BTreeSet<String>,
    dictionaries: Dictionaries,
}

/// 一次流水线运行里装好的规则，跟着这次运行一起放掉。大词典装一次要几秒，不能每一片都重装。
#[derive(Default)]
pub(crate) struct LoadedRiskRules(std::cell::RefCell<Option<(String, Arc<RiskRules>)>>);

impl RiskRules {
    /// 词典与规则在当前快照里一点没变才接着用，别的进程改过就重新装。
    pub fn load_again(
        global: &Query<'_>,
        project: &Query<'_>,
        loaded: &LoadedRiskRules,
    ) -> Result<Arc<Self>, SqlError> {
        if !extract::has_user_dictionaries(global, project)? {
            loaded.0.replace(None);
            return Self::load(global, project);
        }
        let inputs = extract::rule_input_digest(global, project)?;
        if let Some((known, rules)) = &*loaded.0.borrow()
            && *known == inputs
        {
            return Ok(Arc::clone(rules));
        }
        // 先放掉旧的再装，大词典不在内存里留两份。
        loaded.0.replace(None);
        let rules = Self::load(global, project)?;
        // 状态与写入前的核对只要指纹，顺手记下，免得再装一遍。
        extract::cached_fingerprint(global, project, extract::FingerprintUse::Risk, || {
            Ok(rules.fingerprint.clone())
        })?;
        loaded.0.replace(Some((inputs, Arc::clone(&rules))));
        Ok(rules)
    }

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
    confirmed: bool,
}

struct AccountValue {
    value: String,
    priority: (bool, bool, f32, Reverse<String>, Reverse<String>),
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct AccountName {
    username: Option<String>,
    scoped: bool,
    privileged: bool,
    cloud_console: bool,
}

#[derive(Default)]
struct AccountSupports {
    has_non_example: bool,
    names: BTreeSet<AccountName>,
    values: BTreeMap<String, AccountValue>,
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
    account_supports: BTreeMap<String, AccountSupports>,
    pub account_support_documents: BTreeSet<String>,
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

fn pending_private_key(row: &GraphMention) -> bool {
    row.entity_type == EntityType::PrivateKey
        && row.canon_v.is_none()
        && row
            .attributes
            .iter()
            .any(|attribute| attribute.name == "canon_pending" && attribute.value == "worker")
        && !row.retired
        && !row.partial
        && !row.unbound
}

fn mark_encrypted_private_key(row: &mut GraphMention) {
    if row.entity_type != EntityType::PrivateKey
        || !(row.raw.contains("-----BEGIN ENCRYPTED PRIVATE KEY-----")
            || row.raw.contains("Proc-Type: 4,ENCRYPTED")
            || row.attributes.iter().any(|attribute| {
                (attribute.name == "encrypted" && attribute.value == "true")
                    || (attribute.name == "key_format" && attribute.value == "encrypted_pem")
            }))
        || row
            .attributes
            .iter()
            .any(|attribute| attribute.name == "encrypted" && attribute.value == "true")
    {
        return;
    }
    row.attributes.push(AttributePair {
        name: "encrypted".into(),
        value: "true".into(),
    });
}

fn eligible_mention(
    row: &GraphMention,
    assigned: bool,
    winners: &BTreeSet<String>,
    winner_locations: &[(String, Span)],
    rejected: bool,
) -> bool {
    !rejected
        && (assigned
            || winners.contains(&row.id)
            || pending_private_key(row)
                && !winner_locations.iter().any(|(block, span)| {
                    block == &row.block_id && span.start < row.span.end && row.span.start < span.end
                }))
}

impl RiskSnapshot {
    pub(crate) fn accounts_with_removed_password_note_scope(&self) -> BTreeSet<&str> {
        self.mentions
            .iter()
            .filter(|mention| {
                mention.row.entity_type == EntityType::Account
                    && clairmap_rules::engine::support::removed_password_note_scope(
                        &mention.row.attributes,
                    )
            })
            .map(|mention| mention.row.id.as_str())
            .collect()
    }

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
            let rejected_mentions = resolve::rejected_mentions(view, document)?;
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
                        &Default::default(),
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
            let winner_locations: Vec<_> = rows
                .iter()
                .filter(|row| winners.contains(&row.id))
                .map(|row| (row.block_id.clone(), row.span))
                .collect();
            for mut row in rows {
                if row.example && !row.attributes.iter().any(|a| a.name == "example") {
                    row.attributes.push(AttributePair {
                        name: "example".into(),
                        value: "true".into(),
                    });
                }
                mark_encrypted_private_key(&mut row);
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
                let eligible = eligible_mention(
                    &row,
                    assignment.is_some(),
                    &winners,
                    &winner_locations,
                    rejected_mentions.contains(&row.id),
                );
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
            if row.edited_account {
                snapshot
                    .account_supports
                    .entry(row.canonical.clone())
                    .or_default();
            }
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
                    confirmed: row.state == Status::Confirmed,
                },
            );
        }
        if !snapshot.account_supports.is_empty() {
            let accounts: Vec<_> = snapshot.account_supports.keys().cloned().collect();
            let documents = resolve::risk_account_supports(
                graph,
                accounts.iter().map(String::as_str),
                stopped,
                |support| snapshot.record_account_support(support),
            )?;
            snapshot.account_support_documents.extend(documents);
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
        // 两份快照来自同一事务，同一账号的支持在各自读取时已补齐。
        self.account_supports.append(&mut related.account_supports);
        self.account_support_documents
            .append(&mut related.account_support_documents);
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

    /// 每个规范账号优先采用非示例支持，整组都是示例时保留示例上的名称。
    fn record_account_support(&mut self, support: RiskAccountSupport) -> Result<(), SqlError> {
        let canonical = support.canonical.as_str();
        let account = self
            .account_supports
            .get_mut(canonical)
            .ok_or_else(|| SqlError::row_shape(0))?;
        if support.example && account.has_non_example {
            return Ok(());
        }
        if !support.example && !account.has_non_example {
            account.has_non_example = true;
            account.names.clear();
            account.values.clear();
        }
        let fact = AccountSupportFact::from_value(support.value.as_deref(), &support.attributes);
        account.names.insert(AccountName {
            username: fact.username.map(str::to_owned),
            scoped: fact.scoped,
            privileged: fact.privileged,
            cloud_console: fact.cloud_console,
        });
        let Some(value) = support.value.as_deref().filter(|value| !value.is_empty()) else {
            return Ok(());
        };
        let member = support.member.as_str();
        for id in std::iter::once(canonical).chain((member != canonical).then_some(member)) {
            let Some(entity) = self
                .entities
                .get(id)
                .filter(|row| row.canonical == canonical)
            else {
                continue;
            };
            let preferred = entity.value.as_deref() == Some(value);
            let priority = (
                preferred,
                fact.scoped,
                support.confidence,
                Reverse(support.document.as_str()),
                Reverse(support.mention.as_str()),
            );
            if account.values.get(id).is_none_or(|choice| {
                let (preferred, scoped, confidence, document, mention) = &choice.priority;
                priority
                    > (
                        *preferred,
                        *scoped,
                        *confidence,
                        Reverse(document.0.as_str()),
                        Reverse(mention.0.as_str()),
                    )
            }) {
                account.values.insert(
                    id.into(),
                    AccountValue {
                        value: value.into(),
                        priority: (
                            preferred,
                            fact.scoped,
                            support.confidence,
                            Reverse(support.document.clone()),
                            Reverse(support.mention.clone()),
                        ),
                    },
                );
            }
        }
        Ok(())
    }

    pub fn with_facts<T>(
        &self,
        dictionaries: &Dictionaries,
        use_facts: impl FnOnce(&dyn RiskRead) -> T,
    ) -> T {
        let account_supports: BTreeMap<_, _> = self
            .account_supports
            .iter()
            .map(|(id, supports)| {
                (
                    id.as_str(),
                    supports
                        .names
                        .iter()
                        .map(|support| AccountSupportFact {
                            username: support.username.as_deref(),
                            scoped: support.scoped,
                            privileged: support.privileged,
                            cloud_console: support.cloud_console,
                        })
                        .collect(),
                )
            })
            .collect();
        let entities: Vec<_> = self
            .entities
            .iter()
            .map(|(id, row)| EntityFact {
                basis_id: id,
                canonical_id: &row.canonical,
                kind: row.kind,
                value: match row.kind {
                    EntityType::Account => match self.account_supports.get(&row.canonical) {
                        Some(account) => account.values.get(id).map(|choice| choice.value.as_str()),
                        None => row.value.as_deref(),
                    },
                    EntityType::Credential
                    | EntityType::PrivateKey
                    | EntityType::AccessKey
                    | EntityType::ConnectionString
                    | EntityType::Webhook
                    | EntityType::PasswordHash => None,
                    _ => row.value.as_deref(),
                },
                attributes: &row.attributes,
                rejected: row.rejected,
                confirmed: row.confirmed,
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
                account_supports: (!account_supports.is_empty()).then_some(&account_supports),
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
