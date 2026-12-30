use std::collections::BTreeSet;
use std::convert::Infallible;
use std::sync::{LazyLock, OnceLock};

use clairmap_contracts::classify::Sensitivity;
use clairmap_contracts::common::{Hlc, Severity, Span};
use clairmap_contracts::finding::ImpactRole;
use clairmap_contracts::ir::{ExternalRefKind as K, HiddenReason, TextOrigin};
use clairmap_contracts::location::EvidenceRevision;
use clairmap_contracts::ontology::{AttributePair, EntityType as E, RelationType as R, Source};
use sha2::{Digest, Sha256};

use super::*;
use crate::pack::PackOrigin;

static PACK: LazyLock<LoadedRiskPack> = LazyLock::new(|| {
    let pack = load_risk_pack(BUILTIN_RISK_PACK, PackOrigin::Builtin).unwrap();
    assert!(pack.issues.is_empty(), "{:?}", pack.issues);
    pack
});

fn fake_hmac(label: &str, parts: &[&[u8]]) -> Result<[u8; 32], Infallible> {
    // 只在测试中使用的确定性回调；核心另用真实项目密钥验证。
    Ok(Sha256::digest([label.as_bytes(), &parts.join(&0u8)].join(&0u8)).into())
}

fn detect_type(kind: FindingType, facts: Facts<'_>) -> Vec<FindingDraft> {
    detect(&PACK, facts, &Default::default(), &fake_hmac)
        .unwrap()
        .findings
        .into_iter()
        .filter(|f| f.finding_type == kind)
        .collect()
}

fn one(kind: FindingType, facts: Facts<'_>, subkind: &str) -> FindingDraft {
    let mut findings = detect_type(kind, facts);
    assert_eq!(findings.len(), 1, "{kind:?}, {subkind}");
    let finding = findings.pop().unwrap();
    assert_eq!(finding.subkind, subkind);
    assert!(finding.evidence_count > 0);
    assert!(!finding.evidence.is_empty());
    finding
}

fn none(kind: FindingType, facts: Facts<'_>, case: usize) {
    assert!(detect_type(kind, facts).is_empty(), "{kind:?}, 反例 {case}");
}

fn attrs(data: &[(&str, &str)]) -> Vec<AttributePair> {
    data.iter()
        .map(|(name, value)| AttributePair {
            name: (*name).into(),
            value: (*value).into(),
        })
        .collect()
}

fn entity(id: &str, kind: E) -> EntityFact<'_> {
    EntityFact {
        basis_id: id,
        canonical_id: id,
        kind,
        value: None,
        attributes: &[],
        rejected: false,
        confirmed: false,
    }
}

fn mention<'a>(id: &'a str, doc: &'a str, entity: &'a str, kind: E) -> MentionFact<'a> {
    static REVISION: OnceLock<EvidenceRevision> = OnceLock::new();
    MentionFact {
        id,
        document: doc,
        block: "b",
        span: Span { start: 0, end: 3 },
        revision: REVISION.get_or_init(|| EvidenceRevision {
            hlc: Hlc {
                wall_ms: 1,
                counter: 0,
            },
            client_id: "fixture".into(),
        }),
        basis_entity: Some(entity),
        connection_has_password: None,
        value: None,
        kind,
        confidence: 0.90,
        source: Source::Rule,
        origin: TextOrigin::Native,
        attributes: &[],
        live: true,
        rejected: false,
        strict: true,
        hidden: None,
        block_kind: EvidenceBlock::Body,
        parent: None,
        record: None,
        record_role: None,
    }
}

fn relation<'a>(id: &'a str, kind: R, from: &'a str, to: &'a str) -> RelationFact<'a> {
    RelationFact {
        id,
        kind,
        from,
        to,
        documents: &["d"],
        attributes: &[],
        rejected: false,
    }
}

#[test]
fn grf_002_plaintext_credential_positive_and_negative() {
    let kind = FindingType::PlaintextCredential;
    for (ty, credential_kind, expected) in [
        (E::Credential, "password", "password"),
        (E::Credential, "file_password", "file_password"),
        (E::Credential, "otp", "session_or_invite"),
        (E::Credential, "mnemonic", "mnemonic"),
        (E::PrivateKey, "", "private_key"),
        (E::Webhook, "", "webhook"),
        (E::AccessKey, "", "access_key_id"),
        (E::ConnectionString, "", "connection_string"),
        (E::Credential, "", "api_secret"),
    ] {
        let properties = attrs(&[("credential_kind", credential_kind)]);
        let entities = [entity("x", ty)];
        let mut m = mention("m", "d", "x", ty);
        m.attributes = &properties;
        m.connection_has_password = (ty == E::ConnectionString).then_some(true);
        if ty == E::PrivateKey {
            m.basis_entity = None;
        }
        let finding = one(
            kind,
            Facts {
                entities: &entities,
                mentions: &[m],
                ..Default::default()
            },
            expected,
        );
        assert_eq!(
            finding.anchor.kind,
            if ty == E::PrivateKey {
                AnchorKind::Mention
            } else {
                AnchorKind::Entity
            }
        );
    }
    for (case, (ty, property)) in [
        (E::Credential, ("partial", "true")),
        (E::Credential, ("credential_kind", "pin")),
        (E::Credential, ("credential_kind", "cvv")),
        (E::ConnectionString, ("", "")),
        (E::PasswordHash, ("hash_algo", "bcrypt")),
        (E::Credential, ("", "")),
        (E::Credential, ("", "")),
    ]
    .into_iter()
    .enumerate()
    {
        let properties = attrs(&[property]);
        let entities = [entity("x", ty)];
        let mut m = mention("m", "d", "x", ty);
        m.attributes = &properties;
        m.live = case != 5;
        m.rejected = case == 6;
        none(
            kind,
            Facts {
                entities: &entities,
                mentions: &[m],
                ..Default::default()
            },
            case,
        );
    }

    let entities = [
        entity("parent", E::ConnectionString),
        entity("x", E::Credential),
        entity("ak", E::AccessKey),
    ];
    let parent = mention("p", "d", "parent", E::ConnectionString);
    let child = MentionFact {
        parent: Some("p"),
        ..mention("c", "d", "x", E::Credential)
    };
    let finding = one(
        kind,
        Facts {
            entities: &entities,
            mentions: &[parent, child],
            ..Default::default()
        },
        "connection_string",
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|m| m.role == EvidenceRole::Component)
    );
    let ak = mention("a", "d", "ak", E::AccessKey);
    let relations = [relation("pair", R::PairsWith, "ak", "x")];
    let finding = one(
        kind,
        Facts {
            entities: &entities,
            mentions: &[
                ak,
                MentionFact {
                    parent: None,
                    ..child
                },
            ],
            relations: &relations,
            ..Default::default()
        },
        "cloud_key",
    );
    assert!(finding.anchor.key == "x");
    assert_eq!(finding.severity.level, Severity::High);
    assert!(
        finding
            .evidence
            .iter()
            .any(|m| m.role == EvidenceRole::Component)
    );
}

#[test]
fn grf_002_rejected_private_key_mention_stays_out_of_plaintext_findings() {
    let mut mention = mention("m", "d", "x", E::PrivateKey);
    mention.basis_entity = None;
    mention.rejected = true;
    none(
        FindingType::PlaintextCredential,
        Facts {
            mentions: &[mention],
            ..Default::default()
        },
        0,
    );
}

#[test]
fn grf_002_encrypted_private_key_is_lower_severity_and_records_factor() {
    let properties = attrs(&[("encrypted", "true")]);
    let mut mention = mention("m", "d", "x", E::PrivateKey);
    mention.attributes = &properties;
    mention.basis_entity = None;
    let finding = one(
        FindingType::PlaintextCredential,
        Facts {
            mentions: &[mention],
            ..Default::default()
        },
        "private_key",
    );
    assert_eq!(finding.severity.base, Severity::High);
    assert_eq!(finding.severity.level, Severity::Medium);
    assert_eq!(
        finding.severity.factors[0].factor,
        SeverityFactor::EncryptedKey
    );
}

#[test]
fn grf_002_password_reuse_positive_and_negative() {
    let kind = FindingType::PasswordReuse;
    let entities = [
        entity("x", E::Credential),
        EntityFact {
            value: Some("alice@db1"),
            ..entity("a", E::Account)
        },
        EntityFact {
            value: Some("bob@db1"),
            ..entity("b", E::Account)
        },
        EntityFact {
            value: Some("db1.corp.lanchuan.net"),
            ..entity("t1", E::Host)
        },
        EntityFact {
            value: Some("cache1.corp.lanchuan.net"),
            ..entity("t2", E::Service)
        },
    ];
    for (credential, bindings, expected) in [
        ("password", &[][..], "suspected"),
        ("passphrase", &[][..], "suspected"),
        ("default_password", &[][..], "suspected"),
        ("device_local", &[][..], "suspected"),
        (
            "password",
            &[
                relation("r1", R::UsesCredential, "a", "x"),
                relation("r2", R::UsesCredential, "b", "x"),
            ],
            "cross_account",
        ),
        (
            "password",
            &[
                relation("r1", R::AuthenticatesTo, "x", "t1"),
                relation("r2", R::AuthenticatesTo, "x", "t2"),
            ],
            "cross_account",
        ),
    ] {
        let properties = attrs(&[("credential_kind", credential)]);
        let m = MentionFact {
            attributes: &properties,
            ..mention("m", "d", "x", E::Credential)
        };
        let next = MentionFact {
            id: "m2",
            document: "d2",
            ..m
        };
        let facts = Facts {
            entities: &entities,
            mentions: &[m, next],
            relations: bindings,
            ..Default::default()
        };
        let finding = one(kind, facts, expected);
        assert_eq!(
            finding.confidence.score >= 0.80,
            expected == "cross_account"
        );
    }
    for (case, (credential, doc, account)) in [
        ("otp", "d2", false),
        ("pin", "d2", false),
        ("cvv", "d2", false),
        ("token", "d2", false),
        ("password", "d", false),
        ("password", "d2", true),
        ("password", "d2", false),
    ]
    .into_iter()
    .enumerate()
    {
        let properties = attrs(&[("credential_kind", credential)]);
        let relations = [RelationFact {
            documents: &["d", "d2"],
            ..relation("same", R::UsesCredential, "a", "x")
        }];
        let m = MentionFact {
            attributes: &properties,
            rejected: case == 6,
            ..mention("m", "d", "x", E::Credential)
        };
        let next = MentionFact {
            id: "m2",
            document: doc,
            ..m
        };
        none(
            kind,
            Facts {
                entities: &entities,
                mentions: &[m, next],
                relations: if account { &relations } else { &[] },
                ..Default::default()
            },
            case,
        );
    }
    // 复用仅按 ID，在没有弱口令检测时不会读取凭据值。
    let properties = attrs(&[("credential_kind", "password")]);
    let m = MentionFact {
        attributes: &properties,
        ..mention("m", "d", "x", E::Credential)
    };
    let next = MentionFact {
        id: "m2",
        document: "d2",
        ..m
    };
    let disabled = ["clairmap.risk/default-or-weak-password".to_owned()].into();
    struct UnexpectedLookup;
    impl PasswordValues for UnexpectedLookup {
        fn password(&self, _: &str) -> Option<&str> {
            panic!("复用不应读取值");
        }
    }
    let no_value = UnexpectedLookup;
    let result = detect(
        &PACK,
        Facts {
            entities: &entities,
            mentions: &[m, next],
            password: Some(&no_value),
            ..Default::default()
        },
        &disabled,
        &fake_hmac,
    )
    .unwrap();
    assert!(result.findings.iter().any(|f| f.finding_type == kind));
}

#[test]
fn grf_002_password_reuse_requires_proof_that_account_scopes_differ() {
    let properties = attrs(&[("credential_kind", "password")]);
    for (case, left, right, distinct) in [
        ("两端未定", "?doc:d#operator", "?doc:d2#operator", false),
        ("一端未定", "operator@db1", "?doc:d2#operator", false),
        ("两端已定", "operator@db1", "operator@db2", true),
        ("用户名不同", "?doc:d#alice", "?doc:d2#bob", true),
    ] {
        let entities = [
            entity("secret", E::Credential),
            EntityFact {
                value: Some(left),
                ..entity("a", E::Account)
            },
            EntityFact {
                value: Some(right),
                ..entity("b", E::Account)
            },
        ];
        let mention = MentionFact {
            attributes: &properties,
            ..mention("m1", "d", "secret", E::Credential)
        };
        let mentions = [
            mention,
            MentionFact {
                id: "m2",
                document: "d2",
                ..mention
            },
            MentionFact {
                id: "m3",
                document: "d3",
                ..mention
            },
        ];
        let relations = [
            relation("r1", R::UsesCredential, "a", "secret"),
            RelationFact {
                documents: &["d2"],
                ..relation("r2", R::UsesCredential, "b", "secret")
            },
        ];
        let facts = Facts {
            entities: &entities,
            mentions: &mentions[..2],
            relations: &relations,
            ..Default::default()
        };
        if distinct {
            one(FindingType::PasswordReuse, facts, "cross_account");
        } else {
            assert!(
                detect_type(FindingType::PasswordReuse, facts).is_empty(),
                "{case}"
            );
            one(
                FindingType::PasswordReuse,
                Facts {
                    mentions: &mentions,
                    ..facts
                },
                "suspected",
            );
        }
    }
}

#[test]
fn grf_002_privileged_account_positive_and_negative() {
    let kind = FindingType::PrivilegedAccountExposure;
    for (case, (name, expected)) in [
        ("DEMO\\Administrator", "name_only"),
        ("oracle", "name_only"),
        ("opsadmin", "name_only"),
        ("normal", "name_only"),
        ("member", "name_only"),
        ("owner-user", "with_target"),
        ("root2", "name_only"),
        ("admin@example.invalid", "with_secret"),
    ]
    .into_iter()
    .enumerate()
    {
        let privileged = attrs(&[("privileged", "true")]);
        let permission = attrs(&[("permission", "owner")]);
        let entities = [
            EntityFact {
                value: Some(name),
                attributes: if case == 3 { &privileged } else { &[] },
                ..entity("a", E::Account)
            },
            EntityFact {
                value: Some("wheel"),
                ..entity("g", E::UserGroup)
            },
            entity("t", E::Host),
            entity("c", E::Credential),
        ];
        let relations = [
            relation("group", R::MemberOf, "a", "g"),
            RelationFact {
                attributes: &permission,
                ..relation("perm", R::HasPermission, "a", "t")
            },
            relation("target", R::HasAccount, "t", "a"),
            relation("binding", R::UsesCredential, "a", "c"),
        ];
        let evidence = [
            mention("m", "d", "a", E::Account),
            mention("s", "d", "c", E::Credential),
        ];
        let relations = match case {
            4 => &relations[..1],
            5 => &relations[1..3],
            7 => &relations[3..],
            _ => &[],
        };
        one(
            kind,
            Facts {
                entities: &entities,
                mentions: &evidence,
                relations,
                ..Default::default()
            },
            expected,
        );
    }
    for (case, name) in [
        "editor",
        "administration",
        "admin",
        "root",
        "administrator",
        "sa",
        "sys",
    ]
    .into_iter()
    .enumerate()
    {
        let example = attrs(&[("example", "true")]);
        let partial = attrs(&[("partial", "true")]);
        let party = attrs(&[("party", "third_party")]);
        let entities = [
            EntityFact {
                value: Some(name),
                rejected: case == 4,
                ..entity("a", E::Account)
            },
            EntityFact {
                attributes: &party,
                ..entity("t", E::Host)
            },
        ];
        let relations = [relation("target", R::HasAccount, "t", "a")];
        let m = MentionFact {
            attributes: match case {
                2 => &example,
                3 => &partial,
                _ => &[],
            },
            live: case != 5,
            ..mention("m", "d", "a", E::Account)
        };
        none(
            kind,
            Facts {
                entities: &entities,
                mentions: &[m],
                relations: if case == 6 { &relations } else { &[] },
                ..Default::default()
            },
            case,
        );
    }
}

struct PasswordFixture<'a>(&'a str);

impl PasswordValues for PasswordFixture<'_> {
    fn password(&self, _: &str) -> Option<&str> {
        Some(self.0)
    }
}

struct DictionaryFixture;

impl RiskDictionaries for DictionaryFixture {
    fn weak_tier(&self, value: &str) -> Option<WeakTier> {
        match value {
            "fictional-factory-value" => Some(WeakTier::VendorDefault),
            "fictional-common-value" => Some(WeakTier::Dictionary),
            _ => None,
        }
    }
    fn internal_domain(&self, host: &str) -> bool {
        host.ends_with(".office.invalid")
    }
    fn platform_owned(&self, host: &str) -> bool {
        host == "platform.invalid"
    }
}

#[test]
fn grf_002_weak_password_positive_and_negative() {
    let kind = FindingType::DefaultOrWeakPassword;
    for (case, (credential, value, expected)) in [
        ("password", "fictional-factory-value", "vendor_default"),
        ("default_password", "S7u!4seJ#t2", "documented_default"),
        ("device_local", "DEMOUSER@123", "equals_account"),
        ("password", "fictional-common-value", "dictionary"),
        ("password", "Fictional!234", "org_name"),
        ("otp", "234567", "fixed_otp"),
        ("password", "Zf2!", "weak_pattern"),
        ("password", "qwertyZZ!", "weak_pattern"),
    ]
    .into_iter()
    .enumerate()
    {
        let properties = attrs(&[("credential_kind", credential)]);
        let entities = [
            entity("x", E::Credential),
            EntityFact {
                value: Some("demouser"),
                ..entity("a", E::Account)
            },
        ];
        let m = MentionFact {
            attributes: &properties,
            ..mention("m", "d", "x", E::Credential)
        };
        let relations = [relation("bind", R::UsesCredential, "a", "x")];
        let get = PasswordFixture(value);
        let facts = Facts {
            entities: &entities,
            mentions: &[m],
            password: Some(&get),
            dictionaries: Some(&DictionaryFixture),
            relations: if case == 2 { &relations } else { &[] },
            organization_names: &["Fictional"],
            ..Default::default()
        };
        let finding = one(kind, facts, expected);
        if expected == "weak_pattern" {
            assert_eq!(finding.confidence.band, ConfidenceBand::Medium);
        }
    }
    let long = "A".repeat(65);
    for (case, (credential, value, attr)) in [
        ("password", "S7u!4seJ#t2", ("", "")),
        ("token", "123456", ("", "")),
        ("passphrase", "Zf2!", ("", "")),
        ("password", "123456", ("example", "true")),
        ("password", "123456", ("storage", "obfuscated")),
        ("default_password", long.as_str(), ("", "")),
        ("pin", "123456", ("", "")),
        ("cvv", "123", ("", "")),
    ]
    .into_iter()
    .enumerate()
    {
        let properties = attrs(&[("credential_kind", credential), attr]);
        let entities = [entity("x", E::Credential)];
        let m = MentionFact {
            attributes: &properties,
            ..mention("m", "d", "x", E::Credential)
        };
        let get = PasswordFixture(value);
        none(
            kind,
            Facts {
                entities: &entities,
                mentions: &[m],
                password: Some(&get),
                ..Default::default()
            },
            case,
        );
    }
}

struct BatchCase<'a> {
    count: usize,
    kind: E,
    confidence: f32,
    properties: &'a [AttributePair],
    separate_documents: bool,
    unique: usize,
    live: bool,
}

impl Default for BatchCase<'_> {
    fn default() -> Self {
        Self {
            count: 10,
            kind: E::Email,
            confidence: 0.9,
            properties: &[],
            separate_documents: false,
            unique: usize::MAX,
            live: true,
        }
    }
}

impl BatchCase<'_> {
    fn run(&self, finding: FindingType) -> Vec<FindingDraft> {
        let ids: Vec<_> = (0..self.count).map(|i| format!("fixture-{i}")).collect();
        let entities: Vec<_> = ids.iter().map(|id| entity(id, self.kind)).collect();
        let mentions: Vec<_> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| MentionFact {
                attributes: self.properties,
                connection_has_password: (self.kind == E::ConnectionString).then_some(true),
                confidence: self.confidence,
                live: self.live,
                ..mention(
                    id,
                    if self.separate_documents { id } else { "d" },
                    &ids[i % self.unique],
                    self.kind,
                )
            })
            .collect();
        let documents = [DocumentFact {
            id: "d",
            sensitivity: Some(Sensitivity::Core),
        }];
        detect_type(
            finding,
            Facts {
                entities: &entities,
                mentions: &mentions,
                documents: &documents,
                ..Default::default()
            },
        )
    }
}

#[test]
fn grf_002_bulk_pii_positive_and_negative() {
    let kind = FindingType::BulkPiiExposure;
    let mobile = attrs(&[("line_kind", "mobile")]);
    for (count, ty, confidence, properties, separate, expected, level, prior) in [
        (
            10,
            E::Email,
            0.9,
            &[][..],
            false,
            "low",
            Severity::Low,
            0.90,
        ),
        (
            10,
            E::Phone,
            0.70,
            &mobile,
            false,
            "low",
            Severity::Low,
            0.70,
        ),
        (
            10,
            E::IdCard,
            0.9,
            &[],
            false,
            "medium",
            Severity::Medium,
            0.9,
        ),
        (
            100,
            E::BankCard,
            0.9,
            &[],
            false,
            "high",
            Severity::High,
            0.9,
        ),
        (
            1000,
            E::IdCard,
            0.9,
            &[],
            false,
            "critical",
            Severity::Critical,
            0.9,
        ),
        (
            100,
            E::SocialAccount,
            0.9,
            &[],
            true,
            "low",
            Severity::Low,
            0.9,
        ),
        (
            10,
            E::IdDocument,
            0.81,
            &[],
            false,
            "medium",
            Severity::Medium,
            0.9,
        ),
    ] {
        let result = BatchCase {
            count,
            kind: ty,
            confidence,
            properties,
            separate_documents: separate,
            ..Default::default()
        }
        .run(kind);
        let anchor = if separate {
            AnchorKind::Project
        } else {
            AnchorKind::Document
        };
        let finding = result
            .iter()
            .find(|f| f.anchor.kind == anchor)
            .expect("应有相应锚点的发现");
        assert_eq!(finding.subkind, expected);
        assert_eq!(finding.severity.level, level);
        assert_eq!(finding.confidence.prior, prior);
        if separate {
            assert_eq!(result.len(), 1);
            assert_eq!(finding.document_count, 100);
        } else {
            assert_eq!(
                finding.score.importance_source,
                ImportanceSource::DocumentSensitivity
            );
            assert_eq!(finding.score.importance, 5);
            assert!(finding.evidence.len() <= MAX_SAMPLES_PER_CATEGORY);
        }
    }
    let role = attrs(&[("role_mailbox", "true")]);
    let landline = attrs(&[("line_kind", "landline")]);
    let partial = attrs(&[("partial", "true")]);
    let example = attrs(&[("example", "true")]);
    for candidate in [
        BatchCase {
            count: 9,
            ..Default::default()
        },
        BatchCase {
            unique: 1,
            ..Default::default()
        },
        BatchCase {
            confidence: 0.49,
            ..Default::default()
        },
        BatchCase {
            properties: &role,
            ..Default::default()
        },
        BatchCase {
            kind: E::Phone,
            properties: &landline,
            ..Default::default()
        },
        BatchCase {
            properties: &partial,
            ..Default::default()
        },
        BatchCase {
            properties: &example,
            ..Default::default()
        },
        BatchCase {
            kind: E::Person,
            ..Default::default()
        },
        BatchCase {
            count: 99,
            separate_documents: true,
            ..Default::default()
        },
    ] {
        assert!(candidate.run(kind).is_empty());
    }
}

#[test]
fn grf_002_hidden_sensitive_positive_and_negative() {
    let kind = FindingType::SensitiveHiddenContent;
    for (ty, hidden, block, expected) in [
        (
            E::Credential,
            Some(HiddenReason::VeryHiddenSheet),
            EvidenceBlock::Body,
            "hidden_secret",
        ),
        (
            E::PasswordHash,
            Some(HiddenReason::Revision),
            EvidenceBlock::Revision,
            "hidden_secret",
        ),
        (E::Webhook, None, EvidenceBlock::Notes, "hidden_secret"),
        (
            E::BankCard,
            Some(HiddenReason::Column),
            EvidenceBlock::Body,
            "hidden_pii_sensitive",
        ),
        (E::Email, None, EvidenceBlock::Comment, "hidden_pii_general"),
        (E::Email, None, EvidenceBlock::Metadata, "metadata_only"),
        (
            E::Account,
            Some(HiddenReason::Text),
            EvidenceBlock::Body,
            "hidden_pii_general",
        ),
        (
            E::PrivateKey,
            None,
            EvidenceBlock::Metadata,
            "hidden_secret",
        ),
    ] {
        let entities = [EntityFact {
            value: Some("admin"),
            ..entity("x", ty)
        }];
        let m = MentionFact {
            hidden,
            block_kind: block,
            ..mention("m", "d", "x", ty)
        };
        let finding = one(
            kind,
            Facts {
                entities: &entities,
                mentions: &[m],
                ..Default::default()
            },
            expected,
        );
        assert_eq!(finding.evidence[0].role, EvidenceRole::Location);
        assert_eq!(finding.evidence[0].hidden, hidden);
    }
    for (case, (ty, block, property)) in [
        (E::Credential, EvidenceBlock::Body, ("", "")),
        (E::Credential, EvidenceBlock::Notes, ("example", "true")),
        (E::Credential, EvidenceBlock::Notes, ("partial", "true")),
        (E::Email, EvidenceBlock::Metadata, ("role_mailbox", "true")),
        (E::Phone, EvidenceBlock::Metadata, ("line_kind", "landline")),
        (E::Account, EvidenceBlock::Notes, ("", "")),
        (E::Ip, EvidenceBlock::Comment, ("", "")),
    ]
    .into_iter()
    .enumerate()
    {
        let properties = attrs(&[property]);
        let entities = [EntityFact {
            value: Some("editor"),
            ..entity("x", ty)
        }];
        let m = MentionFact {
            block_kind: block,
            attributes: &properties,
            ..mention("m", "d", "x", ty)
        };
        none(
            kind,
            Facts {
                entities: &entities,
                mentions: &[m],
                ..Default::default()
            },
            case,
        );
    }
}

#[test]
fn grf_002_external_reference_positive_and_negative() {
    let kind = FindingType::ExternalReferenceHoneytoken;
    for (structural, target, party, expected, severity) in [
        (
            K::RemoteTemplate,
            "https://fixture.invalid/template",
            "",
            "remote_template",
            Severity::High,
        ),
        (
            K::UncPath,
            r"\\fixture.invalid\share\file",
            "",
            "unc_path",
            Severity::High,
        ),
        (
            K::UncPath,
            r"\\OFFICE\share\file",
            "",
            "unc_path_internal",
            Severity::Medium,
        ),
        (
            K::UncPath,
            r"\\srv.office.invalid\share\file",
            "",
            "unc_path_internal",
            Severity::Medium,
        ),
        (
            K::PdfLaunch,
            "local-unknown-target",
            "",
            "pdf_launch",
            Severity::High,
        ),
        (
            K::PdfUri,
            "https://fixture.invalid/path",
            "attacker",
            "pdf_uri",
            Severity::Medium,
        ),
        (
            K::Hyperlink,
            "https://tracking.example.invalid/open",
            "",
            "honeytoken_known",
            Severity::High,
        ),
        (
            K::ExternalImage,
            "https://fixture.invalid/pixel",
            "",
            "honeytoken_heuristic",
            Severity::Medium,
        ),
        (
            K::ExternalImage,
            "https://fixture.invalid/test",
            "tester",
            "external_image",
            Severity::Info,
        ),
    ] {
        let properties = attrs(&[("party", party)]);
        let entities = [EntityFact {
            attributes: &properties,
            ..entity("x", E::Url)
        }];
        let refs = [ExternalFact {
            block_id: Some("b"),
            document: "d",
            kind: structural,
            target,
            entity_id: Some("x"),
        }];
        let facts = Facts {
            entities: &entities,
            external_refs: &refs,
            dictionaries: Some(&DictionaryFixture),
            ..Default::default()
        };
        let result = one(kind, facts, expected);
        assert_eq!(result.severity.level, severity);
        if expected == "honeytoken_heuristic" {
            assert_eq!(result.confidence.band, ConfidenceBand::Medium);
        }
        let EvidenceRef::ExternalReference { target_key, .. } = &result.evidence[0].reference
        else {
            panic!("应有外部引用定位");
        };
        assert_eq!(target_key.len(), 32);
    }
    for (case, (structural, value, properties)) in [
        (
            Some(K::ExternalImage),
            "https://platform.invalid/pixel",
            &[][..],
        ),
        (Some(K::Hyperlink), "https://platform.invalid/", &[]),
        (Some(K::Hyperlink), "https://fixture.invalid/page", &[]),
        (None, "https://fixture.invalid/pixel", &[]),
        (None, "https://not-oast.fixture.invalid/", &[]),
        (None, "https://fixture.invalid/", &[]),
        (None, "https://dnslog.cn.fixture.invalid/", &[]),
    ]
    .into_iter()
    .enumerate()
    {
        let refs: Vec<_> = structural
            .into_iter()
            .map(|kind| ExternalFact {
                block_id: Some("b"),
                document: "d",
                kind,
                target: value,
                entity_id: None,
            })
            .collect();
        let entities = [EntityFact {
            value: Some(value),
            ..entity("x", E::Url)
        }];
        let m = MentionFact {
            attributes: properties,
            ..mention("m", "d", "x", E::Url)
        };
        none(
            kind,
            Facts {
                entities: &entities,
                mentions: &[m],
                external_refs: &refs,
                dictionaries: Some(&DictionaryFixture),
                ..Default::default()
            },
            case,
        );
    }
    let entities = [EntityFact {
        value: Some("oast.fixture.invalid"),
        ..entity("x", E::Domain)
    }];
    let m = mention("m", "d", "x", E::Domain);
    one(
        kind,
        Facts {
            entities: &entities,
            mentions: &[m],
            ..Default::default()
        },
        "oast_callback",
    );
    let example = attrs(&[("example", "true")]);
    none(
        kind,
        Facts {
            entities: &entities,
            mentions: &[MentionFact {
                attributes: &example,
                ..m
            }],
            ..Default::default()
        },
        7,
    );
    let refs = [
        ExternalFact {
            block_id: Some("b"),
            target: "https://fixture.invalid/file",
            document: "d",
            kind: K::PdfUri,
            entity_id: None,
        },
        ExternalFact {
            block_id: Some("b"),
            target: "https://FIXTURE.invalid:8080/other",
            document: "e",
            kind: K::RemoteTemplate,
            entity_id: None,
        },
    ];
    let result = one(
        kind,
        Facts {
            external_refs: &refs,
            ..Default::default()
        },
        "remote_template",
    );
    assert_eq!(result.document_count, 2);
    assert_eq!(result.evidence_count, 2);
    let local = [
        ExternalFact {
            document: "d",
            kind: K::PdfLaunch,
            target: "fixture.bin",
            block_id: None,
            entity_id: None,
        },
        ExternalFact {
            document: "other",
            kind: K::PdfLaunch,
            target: "fixture.bin",
            block_id: None,
            entity_id: None,
        },
    ];
    assert_eq!(
        detect_type(
            kind,
            Facts {
                external_refs: &local,
                ..Default::default()
            }
        )
        .len(),
        2
    );
}

#[test]
fn grf_002_password_hash_positive_and_negative() {
    let kind = FindingType::PasswordHashExposure;
    for (algo, expected) in [
        ("NTLM", "pass_the_hash"),
        ("LM", "pass_the_hash"),
        ("MD5", "fast_hash"),
        ("SHA-256", "fast_hash"),
        ("bcrypt", "slow_hash"),
        ("argon2id", "slow_hash"),
        ("", "unknown_hash"),
    ] {
        let properties = attrs(&[("hash_algo", algo), ("salted", "true")]);
        let entities = [entity("x", E::PasswordHash)];
        let m = MentionFact {
            attributes: &properties,
            ..mention("m", "d", "x", E::PasswordHash)
        };
        one(
            kind,
            Facts {
                entities: &entities,
                mentions: &[m],
                ..Default::default()
            },
            expected,
        );
    }
    for (case, (ty, property)) in [
        (E::Credential, ("hash_algo", "MD5")),
        (E::FileHash, ("hash_algo", "MD5")),
        (E::PasswordHash, ("partial", "true")),
        (E::PasswordHash, ("", "")),
        (E::PasswordHash, ("", "")),
        (E::PasswordHash, ("", "")),
    ]
    .into_iter()
    .enumerate()
    {
        let properties = attrs(&[property]);
        let entities = [EntityFact {
            rejected: case == 5,
            ..entity("x", ty)
        }];
        let m = MentionFact {
            live: case != 3,
            basis_entity: (case != 4).then_some("x"),
            attributes: &properties,
            ..mention("m", "d", "x", ty)
        };
        none(
            kind,
            Facts {
                entities: &entities,
                mentions: &[m],
                ..Default::default()
            },
            case,
        );
    }
}

#[test]
fn grf_002_grf_003_example_exposures_drop_upgrades_and_keep_other_downgrades() {
    let test = attrs(&[("environment", "test")]);
    let admin = attrs(&[("privileged", "true")]);
    let relations = [
        relation("uses", R::UsesCredential, "account", "secret"),
        relation("target", R::AuthenticatesTo, "secret", "service"),
    ];
    for (kind, ty, property, subkind, base, level) in [
        (
            FindingType::PlaintextCredential,
            E::Credential,
            ("credential_kind", "password"),
            "password",
            Severity::High,
            Severity::Low,
        ),
        (
            FindingType::PasswordHashExposure,
            E::PasswordHash,
            ("hash_algo", "NTLM"),
            "pass_the_hash",
            Severity::High,
            Severity::Low,
        ),
        (
            FindingType::PlaintextCredential,
            E::AccessKey,
            ("id_kind", "access_key"),
            "access_key_id",
            Severity::Low,
            Severity::Info,
        ),
    ] {
        let entities = [
            entity("secret", ty),
            EntityFact {
                attributes: &admin,
                ..entity("account", E::Account)
            },
            EntityFact {
                attributes: &test,
                ..entity("service", E::Service)
            },
        ];
        let example = attrs(&[("example", "true"), property]);
        let normal = attrs(&[property]);
        let support = [
            MentionFact {
                confidence: 0.25,
                attributes: &example,
                ..mention("m1", "d", "secret", ty)
            },
            MentionFact {
                confidence: 0.30,
                attributes: &example,
                ..mention("m2", "e", "secret", ty)
            },
            MentionFact {
                confidence: 0.17,
                attributes: &example,
                ..mention("m3", "f", "secret", ty)
            },
            mention("account", "d", "account", E::Account),
        ];
        let with = |mentions| Facts {
            entities: &entities,
            relations: &relations,
            mentions,
            ..Default::default()
        };
        let example_finding = one(kind, with(&support), subkind);
        assert!(example_finding.example_only);
        assert_eq!(example_finding.severity.base, base);
        assert_eq!(example_finding.severity.level, level);
        assert_eq!(
            example_finding
                .severity
                .factors
                .iter()
                .map(|f| (f.factor, f.delta))
                .collect::<Vec<_>>(),
            [
                (SeverityFactor::TestEnvironment, -1),
                (SeverityFactor::ExampleValue, -1)
            ]
        );
        assert_eq!(example_finding.confidence.prior, 0.30);
        assert_eq!(
            example_finding.confidence.band,
            clairmap_contracts::extract_cmd::ConfidenceBand::Low
        );
        assert!(example_finding.confidence.signals.is_empty());
        let count = detect(&PACK, with(&support), &Default::default(), &fake_hmac).unwrap();
        assert!(
            count
                .findings
                .iter()
                .filter(|f| f.example_only)
                .all(|f| f.finding_type == kind)
        );

        let mut mixed_support = support;
        mixed_support[0].attributes = &normal;
        mixed_support[0].confidence = 0.84;
        let mixed = one(kind, with(&mixed_support), subkind);
        let normal = one(kind, with(&[mixed_support[0], mixed_support[3]]), subkind);
        assert_eq!(mixed.id, example_finding.id);
        assert!(!mixed.example_only);
        assert!(mixed.severity == normal.severity);
        assert!(mixed.confidence == normal.confidence);
        assert!(mixed.evidence == normal.evidence);
        assert_eq!(mixed.document_count, normal.document_count);
    }
}

#[test]
fn grf_002_bulk_credential_positive_and_negative() {
    let kind = FindingType::BulkCredentialExposure;
    for (ty, count, confidence, expected) in [
        (E::Credential, 5, 0.9, "bulk"),
        (E::PrivateKey, 5, 0.6, "bulk"),
        (E::AccessKey, 5, 0.9, "bulk"),
        (E::ConnectionString, 5, 0.9, "bulk"),
        (E::Webhook, 5, 0.9, "bulk"),
        (E::PasswordHash, 49, 0.9, "bulk"),
        (E::PasswordHash, 50, 0.9, "critical"),
    ] {
        let mut results = BatchCase {
            kind: ty,
            count,
            confidence,
            ..Default::default()
        }
        .run(kind);
        assert_eq!(results.len(), 1);
        let finding = results.pop().unwrap();
        assert_eq!(finding.subkind, expected);
        assert_eq!(
            finding.confidence.prior,
            if confidence >= 0.8 { 0.9 } else { 0.7 }
        );
        assert_eq!(finding.evidence_counts[0].count as usize, count);
        assert_eq!(finding.evidence.len(), count.min(MAX_SAMPLES_PER_CATEGORY));
    }
    let example = attrs(&[("example", "true")]);
    let partial = attrs(&[("partial", "true")]);
    let pin = attrs(&[("credential_kind", "pin")]);
    let cases = [
        BatchCase {
            kind: E::Credential,
            count: 4,
            ..Default::default()
        },
        BatchCase {
            kind: E::Credential,
            unique: 4,
            ..Default::default()
        },
        BatchCase {
            kind: E::Credential,
            confidence: 0.49,
            ..Default::default()
        },
        BatchCase {
            kind: E::Credential,
            properties: &example,
            ..Default::default()
        },
        BatchCase {
            kind: E::Credential,
            properties: &partial,
            ..Default::default()
        },
        BatchCase {
            kind: E::Credential,
            properties: &pin,
            ..Default::default()
        },
        BatchCase {
            kind: E::Credential,
            live: false,
            ..Default::default()
        },
        BatchCase {
            kind: E::Credential,
            separate_documents: true,
            ..Default::default()
        },
    ];
    for candidate in cases {
        assert!(candidate.run(kind).is_empty());
    }
}

#[test]
fn grf_008_confirmed_low_confidence_credentials_stay_in_bulk_thresholds() {
    let ids: Vec<_> = (0..30).map(|i| format!("confirmed-{i}")).collect();
    let entities: Vec<_> = ids
        .iter()
        .map(|id| {
            let mut item = entity(id, E::Credential);
            item.confirmed = true;
            item
        })
        .collect();
    let mention_ids: Vec<_> = (0..30).map(|i| format!("credential-{i}")).collect();
    let mentions: Vec<_> = mention_ids
        .iter()
        .zip(&ids)
        .map(|(mention_id, entity_id)| MentionFact {
            confidence: 0.10,
            source: Source::Model,
            ..mention(mention_id, "d", entity_id, E::Credential)
        })
        .collect();
    let documents = [DocumentFact {
        id: "d",
        sensitivity: Some(Sensitivity::Core),
    }];
    let findings = detect_type(
        FindingType::BulkCredentialExposure,
        Facts {
            entities: &entities,
            mentions: &mentions,
            documents: &documents,
            ..Default::default()
        },
    );
    let finding = findings
        .iter()
        .find(|finding| finding.anchor.kind == AnchorKind::Document)
        .expect("确认过的 30 个口令仍应达到凭据集中门槛");
    assert_eq!(finding.subkind, "bulk");
    assert_eq!(finding.severity.level, Severity::High);
    assert_eq!(finding.confidence.prior, 0.90);

    let few_ids: Vec<_> = (0..3).map(|i| format!("few-{i}")).collect();
    let three_entities: Vec<_> = few_ids
        .iter()
        .map(|id| {
            let mut item = entity(id, E::Credential);
            item.confirmed = true;
            item
        })
        .collect();
    let few_mention_ids: Vec<_> = (0..3).map(|i| format!("few-m-{i}")).collect();
    let three_mentions: Vec<_> = few_mention_ids
        .iter()
        .zip(&few_ids)
        .map(|(mention_id, entity_id)| MentionFact {
            confidence: 0.10,
            source: Source::Model,
            ..mention(mention_id, "d", entity_id, E::Credential)
        })
        .collect();
    let few = detect_type(
        FindingType::BulkCredentialExposure,
        Facts {
            entities: &three_entities,
            mentions: &three_mentions,
            documents: &documents,
            ..Default::default()
        },
    );
    assert!(few.is_empty(), "只有 3 个确认值仍不足门槛");
}

#[test]
fn grf_008_confirmed_low_confidence_pii_counts_stay_in_document_thresholds() {
    let ids: Vec<_> = (0..10).map(|i| format!("pii-confirmed-{i}")).collect();
    let entities: Vec<_> = ids
        .iter()
        .map(|id| {
            let mut item = entity(id, E::Email);
            item.confirmed = true;
            item
        })
        .collect();
    let mention_ids: Vec<_> = (0..10).map(|i| format!("pii-mention-{i}")).collect();
    let mentions: Vec<_> = ids
        .iter()
        .zip(&mention_ids)
        .map(|(id, mention_id)| MentionFact {
            confidence: 0.10,
            source: Source::Model,
            ..mention(mention_id, "d", id, E::Email)
        })
        .collect();
    let documents = [DocumentFact {
        id: "d",
        sensitivity: Some(Sensitivity::Core),
    }];
    let finding = one(
        FindingType::BulkPiiExposure,
        Facts {
            entities: &entities,
            mentions: &mentions,
            documents: &documents,
            ..Default::default()
        },
        "low",
    );
    assert_eq!(finding.evidence_counts[0].count, 10);
}

#[test]
fn grf_008_confirmed_low_confidence_same_record_identity_count_stays() {
    let attrs = attrs(&[("line_kind", "mobile")]);
    let entity_ids = ["person-confirmed", "id-confirmed", "phone-confirmed"];
    let kinds = [E::Person, E::IdCard, E::Phone];
    let mention_ids = ["record-mention-0", "record-mention-1", "record-mention-2"];
    let entities: Vec<_> = entity_ids
        .iter()
        .zip(kinds)
        .map(|(id, kind)| {
            let mut item = entity(id, kind);
            item.confirmed = true;
            item
        })
        .collect();
    let mentions: Vec<_> = entity_ids
        .iter()
        .zip(kinds)
        .zip(mention_ids)
        .map(|((id, kind), mention_id)| MentionFact {
            confidence: 0.10,
            source: Source::Model,
            attributes: if kind == E::Phone { &attrs } else { &[] },
            record: Some("record-1"),
            record_role: None,
            ..mention(mention_id, "d", id, kind)
        })
        .collect();
    let profiles = pii_profiles(Facts {
        entities: &entities,
        mentions: &mentions,
        ..Default::default()
    });
    assert_eq!(profiles["d"].0.triples, 1);
}

#[test]
fn grf_008_confirmed_low_confidence_project_pii_profiles_stay() {
    let ids: Vec<_> = (0..10).map(|i| format!("profile-confirmed-{i}")).collect();
    let entities: Vec<_> = ids
        .iter()
        .map(|id| {
            let mut item = entity(id, E::Phone);
            item.confirmed = true;
            item
        })
        .collect();
    let mobile = attrs(&[("line_kind", "mobile")]);
    let mention_ids: Vec<_> = (0..10).map(|i| format!("profile-mention-{i}")).collect();
    let mentions: Vec<_> = ids
        .iter()
        .zip(&mention_ids)
        .map(|(id, mention_id)| MentionFact {
            confidence: 0.10,
            source: Source::Model,
            attributes: &mobile,
            ..mention(mention_id, "d", id, E::Phone)
        })
        .collect();
    let profiles = pii_profiles(Facts {
        entities: &entities,
        mentions: &mentions,
        ..Default::default()
    });
    let summary = &profiles["d"].0;
    assert_eq!(
        summary.counts.iter().map(|item| item.count).sum::<u64>(),
        10
    );
}

#[test]
fn grf_008_confirmed_low_confidence_counted_values_stay_after_disposition() {
    let ids: Vec<_> = (0..3).map(|i| format!("counted-confirmed-{i}")).collect();
    let entities: Vec<_> = ids
        .iter()
        .map(|id| {
            let mut item = entity(id, E::Credential);
            item.confirmed = true;
            item
        })
        .collect();
    let properties = attrs(&[("credential_kind", "password")]);
    let mention_ids: Vec<_> = (0..3).map(|i| format!("counted-mention-{i}")).collect();
    let mentions: Vec<_> = ids
        .iter()
        .zip(&mention_ids)
        .map(|(id, mention_id)| MentionFact {
            confidence: 0.10,
            source: Source::Model,
            attributes: &properties,
            ..mention(mention_id, "d", id, E::Credential)
        })
        .collect();
    let values = counted_values(Facts {
        entities: &entities,
        mentions: &mentions,
        ..Default::default()
    });
    assert_eq!(values["d"].len(), 3);
}

#[test]
fn grf_008_risk_pack_validates_scope_and_fingerprints_changes() {
    let disabled = BTreeSet::new();
    let fingerprint =
        |pack, disabled, dicts: &[_]| risk_ruleset_fingerprint(&[pack], disabled, dicts);
    assert_eq!(PACK.rules().len(), 9);
    let base = fingerprint(&PACK, &disabled, &[]);
    let malformed = BUILTIN_RISK_PACK.replacen("secret_exposure", "unknown_detector", 1);
    let partial = load_risk_pack(&malformed, PackOrigin::Builtin).unwrap();
    assert_eq!(partial.rules().len(), 8);
    assert_eq!(
        partial.issues,
        [RiskPackIssue {
            code: PackProblem::Detector,
            rule_index: Some(0)
        }]
    );
    for (from, to, code) in [
        (
            "document_threshold = 10",
            "document_threshold = 0",
            PackProblem::Parameters,
        ),
        (
            "strong_names = \"privileged-names-strong\"",
            "strong_names = \"unknown\"",
            PackProblem::ListReference,
        ),
        (
            "subkind = \"file_password\"",
            "subkind = \"password\"",
            PackProblem::Subkinds,
        ),
        (
            "更换文档或压缩包口令",
            "更换 {value}",
            PackProblem::Remediation,
        ),
    ] {
        let invalid = BUILTIN_RISK_PACK.replacen(from, to, 1);
        let parsed = load_risk_pack(&invalid, PackOrigin::Builtin).unwrap();
        assert_eq!(parsed.rules().len(), 8);
        assert_eq!(parsed.issues[0].code, code);
    }
    assert!(matches!(
        load_risk_pack(BUILTIN_RISK_PACK, PackOrigin::Imported { signed: false }),
        Err(RiskPackIssue {
            code: PackProblem::ReservedId,
            ..
        })
    ));
    let format = BUILTIN_RISK_PACK.replacen("format_version = 1", "format_version = 2", 1);
    assert!(matches!(
        load_risk_pack(&format, PackOrigin::Builtin),
        Err(RiskPackIssue {
            code: PackProblem::Schema,
            ..
        })
    ));
    let version = BUILTIN_RISK_PACK.replacen("1.0.0", "1.0.1", 1);
    let version = load_risk_pack(&version, PackOrigin::Builtin).unwrap();
    assert_ne!(base, fingerprint(&version, &disabled, &[]));
    let disabled_rule = ["clairmap.risk/password-reuse".into()].into();
    assert_ne!(base, fingerprint(&PACK, &disabled_rule, &[]));
    let a = RiskDictionaryDigest {
        kind: RiskDictionary::WeakPassword,
        layer: "project".into(),
        id: "fixture.weak".into(),
        digest: [1; 32],
    };
    let b = RiskDictionaryDigest {
        kind: RiskDictionary::InternalSuffix,
        layer: "global".into(),
        id: "fixture.internal".into(),
        digest: [2; 32],
    };
    assert_ne!(
        base,
        fingerprint(&PACK, &disabled, std::slice::from_ref(&a))
    );
    assert_eq!(
        fingerprint(&PACK, &disabled, &[a.clone(), b.clone()]),
        fingerprint(&PACK, &disabled, &[b, a])
    );
}

#[test]
fn grf_008_finding_identity_ignores_rule_revision_and_input_order() {
    let kind = FindingType::PlaintextCredential;
    let entities = [
        entity("a", E::Credential),
        EntityFact {
            canonical_id: "a",
            ..entity("b", E::Credential)
        },
    ];
    let mentions = [
        mention("m1", "d", "a", E::Credential),
        mention("m2", "d2", "b", E::Credential),
    ];
    let facts = Facts {
        entities: &entities,
        mentions: &mentions,
        ..Default::default()
    };
    let base = one(kind, facts, "api_secret");
    assert_eq!(base.aliases.len(), 1);
    assert!(base.id < base.aliases[0]);
    let altered = BUILTIN_RISK_PACK.replacen("version = \"1.0.0\"", "version = \"1.0.1\"", 1);
    let pack = load_risk_pack(&altered, PackOrigin::Builtin).unwrap();
    let reordered = [mentions[1], mentions[0]];
    let out = detect(
        &pack,
        Facts {
            mentions: &reordered,
            ..facts
        },
        &Default::default(),
        &fake_hmac,
    )
    .unwrap();
    assert!(base.id == out.findings[0].id);
    assert!(base.evidence == out.findings[0].evidence);
}

#[test]
fn grf_003_risk_factors_and_confidence_explain_the_score() {
    let flags = attrs(&[("credential_kind", "password")]);
    let test = attrs(&[("environment", "dev"), ("importance", "5")]);
    let entities = [
        entity("s", E::Credential),
        EntityFact {
            value: Some("admin"),
            ..entity("a", E::Account)
        },
        EntityFact {
            attributes: &test,
            ..entity("t", E::BusinessSystem)
        },
    ];
    let m = MentionFact {
        record: Some("row"),
        attributes: &flags,
        ..mention("m", "d", "s", E::Credential)
    };
    let a = MentionFact {
        record: Some("row"),
        record_role: Some(RecordRole::Account),
        ..mention("a", "d", "a", E::Account)
    };
    let t = MentionFact {
        record: Some("row"),
        record_role: Some(RecordRole::Target),
        ..mention("target", "d", "t", E::BusinessSystem)
    };
    let get = PasswordFixture("weak");
    let facts = Facts {
        entities: &entities,
        mentions: &[m, a, t],
        password: Some(&get),
        ..Default::default()
    };
    let finding = one(FindingType::PlaintextCredential, facts, "password");
    assert_eq!(finding.severity.base, Severity::High);
    assert_eq!(finding.severity.level, Severity::Critical);
    assert_eq!(
        finding
            .severity
            .factors
            .iter()
            .map(|f| f.factor)
            .collect::<Vec<_>>(),
        [
            SeverityFactor::PrivilegedAccount,
            SeverityFactor::ExploitableRecord,
            SeverityFactor::WeakSecret,
            SeverityFactor::TestEnvironment
        ]
    );
    assert!((finding.confidence.score - log_odds_score(0.9, 0.45)).abs() < 0.001);
    assert_eq!(finding.score.importance, 5);
    assert_eq!(finding.score.score, 10.0);
    assert_eq!(finding.impact_count, 2);
}

fn assert_password_reuse_targets(
    document: &str,
    backup: &str,
    targets: &[(&str, E, &str)],
    accounts: &[(&str, &str)],
    expected_subkind: Option<&str>,
    expected_target_ids: &[&str],
) {
    let properties = attrs(&[("credential_kind", "password")]);
    let mut entities = vec![entity("secret", E::Credential)];
    entities.extend(targets.iter().map(|&(id, kind, value)| EntityFact {
        value: Some(value),
        ..entity(id, kind)
    }));
    entities.extend(accounts.iter().map(|&(id, value)| EntityFact {
        value: Some(value),
        ..entity(id, E::Account)
    }));
    let mentions = [
        MentionFact {
            attributes: &properties,
            ..mention("secret-primary", document, "secret", E::Credential)
        },
        MentionFact {
            attributes: &properties,
            ..mention("secret-backup", backup, "secret", E::Credential)
        },
    ];
    let relation_documents = [document, backup];
    let mut relations = Vec::new();
    relations.extend(targets.iter().map(|&(id, _, _)| RelationFact {
        documents: &relation_documents,
        ..relation(id, R::AuthenticatesTo, "secret", id)
    }));
    relations.extend(accounts.iter().map(|&(id, _)| RelationFact {
        documents: &relation_documents,
        ..relation(id, R::UsesCredential, id, "secret")
    }));
    let finding = detect_type(
        FindingType::PasswordReuse,
        Facts {
            entities: &entities,
            mentions: &mentions,
            relations: &relations,
            ..Default::default()
        },
    );
    match expected_subkind {
        Some(expected) => {
            assert_eq!(finding.len(), 1);
            assert_eq!(finding[0].subkind, expected);
            let actual: Vec<_> = finding[0]
                .impact
                .iter()
                .filter(|reference| reference.role == ImpactRole::Target)
                .map(|reference| reference.id.as_str())
                .collect();
            assert_eq!(actual, expected_target_ids);
        }
        None => assert!(finding.is_empty()),
    }
}

#[test]
fn grf_002_password_reuse_same_fqdn_backup_is_not_cross_target() {
    for (document, backup) in [
        ("ledger.properties", "ledger-copy.properties"),
        ("ledger.yml", "ledger-copy.yml"),
    ] {
        assert_password_reuse_targets(
            document,
            backup,
            &[
                ("target-a", E::Host, "DB1.CORP.LANCHUAN.NET"),
                ("target-b", E::Host, "db1.corp.lanchuan.net."),
            ],
            &[("account", "operator@db1.corp.lanchuan.net")],
            None,
            &[],
        );
    }
}

#[test]
fn grf_002_password_reuse_same_short_name_backup_is_not_cross_target() {
    for (document, backup) in [
        ("ledger.properties", "ledger-copy.properties"),
        ("ledger.yml", "ledger-copy.yml"),
    ] {
        assert_password_reuse_targets(
            document,
            backup,
            &[("target-a", E::Host, "db1"), ("target-b", E::Host, "DB1")],
            &[("account", "operator@db1")],
            None,
            &[],
        );
    }
}

#[test]
fn grf_002_password_reuse_short_name_and_fqdn_are_not_cross_target() {
    for (document, backup) in [
        ("ledger.properties", "ledger-copy.properties"),
        ("ledger.yml", "ledger-copy.yml"),
    ] {
        assert_password_reuse_targets(
            document,
            backup,
            &[
                ("target-a", E::Host, "db1"),
                ("target-b", E::Domain, "db1.corp.lanchuan.net"),
            ],
            &[("account", "operator@db1")],
            None,
            &[],
        );
    }
}

#[test]
fn grf_002_password_reuse_same_ip_backup_is_not_cross_target() {
    for (document, backup) in [
        ("ledger.properties", "ledger-copy.properties"),
        ("ledger.yml", "ledger-copy.yml"),
    ] {
        assert_password_reuse_targets(
            document,
            backup,
            &[
                ("target-a", E::Ip, "198.51.100.42"),
                ("target-b", E::Ip, "198.51.100.42"),
            ],
            &[("account", "operator@198.51.100.42")],
            None,
            &[],
        );
    }
}

#[test]
fn grf_002_password_reuse_same_url_host_ignores_path() {
    for (document, backup) in [
        ("ledger.properties", "ledger-copy.properties"),
        ("ledger.yml", "ledger-copy.yml"),
    ] {
        assert_password_reuse_targets(
            document,
            backup,
            &[
                (
                    "target-a",
                    E::Url,
                    "https://operator@db1.corp.lanchuan.net/admin",
                ),
                ("target-b", E::Url, "https://DB1.CORP.LANCHUAN.NET/metrics"),
            ],
            &[("account", "operator@db1.corp.lanchuan.net")],
            None,
            &[],
        );
    }
}

#[test]
fn grf_002_password_reuse_same_or_missing_port_is_not_cross_target() {
    for (document, backup) in [
        ("ledger.properties", "ledger-copy.properties"),
        ("ledger.yml", "ledger-copy.yml"),
    ] {
        for (left, right) in [
            (
                "db1.corp.lanchuan.net:3306/tcp",
                "db1.corp.lanchuan.net/tcp",
            ),
            (
                "db1.corp.lanchuan.net:3306/tcp",
                "db1.corp.lanchuan.net:3306/tcp",
            ),
            (
                "jdbc:mysql://db1.corp.lanchuan.net/orders",
                "db1.corp.lanchuan.net:3306/tcp",
            ),
            ("[2001:db8::42]:5432/tcp", "https://[2001:db8::42]:5432/ui"),
        ] {
            assert_password_reuse_targets(
                document,
                backup,
                &[
                    ("target-a", E::Service, left),
                    ("target-b", E::Service, right),
                ],
                &[("account", "operator@db1.corp.lanchuan.net")],
                None,
                &[],
            );
        }
    }
}

#[test]
fn grf_002_password_reuse_different_explicit_ports_are_cross_targets() {
    for (document, backup) in [
        ("ledger.properties", "ledger-copy.properties"),
        ("ledger.yml", "ledger-copy.yml"),
    ] {
        assert_password_reuse_targets(
            document,
            backup,
            &[
                ("target-a", E::Service, "db1.corp.lanchuan.net:5432/tcp"),
                ("target-b", E::Service, "db1.corp.lanchuan.net:3306/tcp"),
                ("target-c", E::Host, "db1.corp.lanchuan.net"),
            ],
            &[],
            Some("cross_account"),
            &["target-a", "target-b"],
        );
    }
}

#[test]
fn grf_002_password_reuse_different_names_and_ip_are_cross_targets() {
    for (document, backup) in [
        ("ledger.properties", "ledger-copy.properties"),
        ("ledger.yml", "ledger-copy.yml"),
    ] {
        assert_password_reuse_targets(
            document,
            backup,
            &[
                ("target-a", E::Domain, "db1.corp.lanchuan.net"),
                ("target-b", E::Url, "https://db1.corp.lanchuan.net/metrics"),
                ("target-c", E::Ip, "198.51.100.42"),
            ],
            &[],
            Some("cross_account"),
            &["target-a", "target-c"],
        );
    }
}

#[test]
fn grf_002_password_reuse_same_host_without_account_is_suspected() {
    for (document, backup) in [
        ("ledger.properties", "ledger-copy.properties"),
        ("ledger.yml", "ledger-copy.yml"),
    ] {
        assert_password_reuse_targets(
            document,
            backup,
            &[
                ("target-a", E::Host, "db1.corp.lanchuan.net"),
                ("target-b", E::Url, "https://db1.corp.lanchuan.net/console"),
            ],
            &[],
            Some("suspected"),
            &["target-a"],
        );
    }
}

#[test]
fn grf_002_password_reuse_distinct_accounts_override_same_host() {
    for (document, backup) in [
        ("ledger.properties", "ledger-copy.properties"),
        ("ledger.yml", "ledger-copy.yml"),
    ] {
        assert_password_reuse_targets(
            document,
            backup,
            &[
                ("target-a", E::Host, "db1.corp.lanchuan.net"),
                ("target-b", E::Url, "https://db1.corp.lanchuan.net/console"),
            ],
            &[("account-a", "operator@db1"), ("account-b", "reporter@db1")],
            Some("cross_account"),
            &["target-a"],
        );
    }
}

#[test]
fn grf_002_password_reuse_target_proof_is_pairwise_and_deduplicates_generic_hosts() {
    for (document, backup) in [
        ("ledger.properties", "ledger-copy.properties"),
        ("ledger.yml", "ledger-copy.yml"),
    ] {
        assert_password_reuse_targets(
            document,
            backup,
            &[
                ("target-a", E::Host, "db1"),
                ("target-b", E::Service, "db1:5432/tcp"),
                ("target-c", E::Service, "db1:3306/tcp"),
            ],
            &[],
            Some("cross_account"),
            &["target-b", "target-c"],
        );
        assert_password_reuse_targets(
            document,
            backup,
            &[
                ("target-a", E::Host, "db1"),
                ("target-b", E::Domain, "db1.corp.a.example"),
                ("target-c", E::Domain, "db1.corp.b.example"),
            ],
            &[],
            Some("cross_account"),
            &["target-b", "target-c"],
        );
    }
}

#[test]
fn grf_002_password_reuse_rotated_credentials_on_one_host_do_not_create_two_findings() {
    for (document, backup) in [
        ("ledger.properties", "ledger-copy.properties"),
        ("ledger.yml", "ledger-copy.yml"),
    ] {
        let properties = attrs(&[("credential_kind", "password")]);
        let entities = [
            entity("old-secret", E::Credential),
            entity("new-secret", E::Credential),
            EntityFact {
                value: Some("db1.corp.lanchuan.net"),
                ..entity("target-a", E::Host)
            },
            EntityFact {
                value: Some("db1.corp.lanchuan.net."),
                ..entity("target-b", E::Host)
            },
            EntityFact {
                value: Some("operator@db1.corp.lanchuan.net"),
                ..entity("account", E::Account)
            },
        ];
        let mentions = [
            MentionFact {
                attributes: &properties,
                ..mention("old-primary", document, "old-secret", E::Credential)
            },
            MentionFact {
                attributes: &properties,
                ..mention("old-backup", backup, "old-secret", E::Credential)
            },
            MentionFact {
                attributes: &properties,
                ..mention("new-primary", document, "new-secret", E::Credential)
            },
            MentionFact {
                attributes: &properties,
                ..mention("new-backup", backup, "new-secret", E::Credential)
            },
        ];
        let relation_documents = [document, backup];
        let relations = [
            RelationFact {
                documents: &relation_documents,
                ..relation("old-target", R::AuthenticatesTo, "old-secret", "target-a")
            },
            RelationFact {
                documents: &relation_documents,
                ..relation(
                    "old-target-copy",
                    R::AuthenticatesTo,
                    "old-secret",
                    "target-b",
                )
            },
            RelationFact {
                documents: &relation_documents,
                ..relation("old-account", R::UsesCredential, "account", "old-secret")
            },
            RelationFact {
                documents: &relation_documents,
                ..relation("new-target", R::AuthenticatesTo, "new-secret", "target-b")
            },
            RelationFact {
                documents: &relation_documents,
                ..relation(
                    "new-target-copy",
                    R::AuthenticatesTo,
                    "new-secret",
                    "target-a",
                )
            },
            RelationFact {
                documents: &relation_documents,
                ..relation("new-account", R::UsesCredential, "account", "new-secret")
            },
        ];
        assert!(
            detect_type(
                FindingType::PasswordReuse,
                Facts {
                    entities: &entities,
                    mentions: &mentions,
                    relations: &relations,
                    ..Default::default()
                }
            )
            .is_empty()
        );
    }
}

#[test]
fn grf_002_password_reuse_reads_target_support_when_entity_value_is_missing() {
    let properties = attrs(&[("credential_kind", "password")]);
    let entities = [
        entity("secret", E::Credential),
        EntityFact {
            value: None,
            ..entity("target-a", E::Host)
        },
        EntityFact {
            value: None,
            ..entity("target-b", E::Host)
        },
    ];
    let mentions = [
        MentionFact {
            attributes: &properties,
            ..mention(
                "secret-primary",
                "ledger.properties",
                "secret",
                E::Credential,
            )
        },
        MentionFact {
            attributes: &properties,
            ..mention(
                "secret-backup",
                "ledger-copy.properties",
                "secret",
                E::Credential,
            )
        },
        MentionFact {
            value: Some("db1.corp.lanchuan.net"),
            ..mention("host-primary", "ledger.properties", "target-a", E::Host)
        },
        MentionFact {
            value: Some("DB1.CORP.LANCHUAN.NET."),
            ..mention("host-backup", "ledger-copy.properties", "target-b", E::Host)
        },
    ];
    let relations = [
        relation("target-primary", R::AuthenticatesTo, "secret", "target-a"),
        relation("target-backup", R::AuthenticatesTo, "secret", "target-b"),
    ];
    let finding = one(
        FindingType::PasswordReuse,
        Facts {
            entities: &entities,
            mentions: &mentions,
            relations: &relations,
            ..Default::default()
        },
        "suspected",
    );
    let targets: Vec<_> = finding
        .impact
        .iter()
        .filter(|reference| reference.role == ImpactRole::Target)
        .collect();
    assert_eq!(targets.len(), 1);
}

#[test]
fn grf_002_password_reuse_unknown_targets_do_not_prove_cross_target() {
    let properties = attrs(&[("credential_kind", "password")]);
    let entities = [
        entity("secret", E::Credential),
        entity("target-a", E::Host),
        entity("target-b", E::Host),
    ];
    let mentions = [
        MentionFact {
            attributes: &properties,
            ..mention(
                "secret-primary",
                "ledger.properties",
                "secret",
                E::Credential,
            )
        },
        MentionFact {
            attributes: &properties,
            ..mention(
                "secret-backup",
                "ledger-copy.properties",
                "secret",
                E::Credential,
            )
        },
    ];
    let relation_documents = ["ledger.properties", "ledger-copy.properties"];
    let relations = [
        RelationFact {
            documents: &relation_documents,
            ..relation("target-primary", R::AuthenticatesTo, "secret", "target-a")
        },
        RelationFact {
            documents: &relation_documents,
            ..relation("target-backup", R::AuthenticatesTo, "secret", "target-b")
        },
    ];
    let finding = one(
        FindingType::PasswordReuse,
        Facts {
            entities: &entities,
            mentions: &mentions,
            relations: &relations,
            ..Default::default()
        },
        "suspected",
    );
    assert_eq!(
        finding
            .impact
            .iter()
            .filter(|reference| reference.role == ImpactRole::Target)
            .count(),
        2
    );

    let entities = [
        entity("secret", E::Credential),
        EntityFact {
            value: Some("db1.corp.lanchuan.net"),
            ..entity("target-a", E::Host)
        },
        entity("target-b", E::Host),
    ];
    let finding = one(
        FindingType::PasswordReuse,
        Facts {
            entities: &entities,
            mentions: &mentions,
            relations: &relations,
            ..Default::default()
        },
        "suspected",
    );
    assert_eq!(
        finding
            .impact
            .iter()
            .filter(|reference| reference.role == ImpactRole::Target)
            .count(),
        2
    );
}

#[test]
fn grf_002_password_reuse_conflicting_target_support_still_deduplicates_same_host() {
    let properties = attrs(&[("credential_kind", "password")]);
    let entities = [
        entity("secret", E::Credential),
        entity("target-a", E::Host),
        EntityFact {
            value: Some("db1.corp.lanchuan.net"),
            ..entity("target-b", E::Host)
        },
    ];
    let mentions = [
        MentionFact {
            attributes: &properties,
            ..mention(
                "secret-primary",
                "ledger.properties",
                "secret",
                E::Credential,
            )
        },
        MentionFact {
            attributes: &properties,
            ..mention(
                "secret-backup",
                "ledger-copy.properties",
                "secret",
                E::Credential,
            )
        },
        MentionFact {
            value: Some("db1.corp.lanchuan.net"),
            ..mention("host-primary", "ledger.properties", "target-a", E::Host)
        },
        MentionFact {
            value: Some("db2.corp.lanchuan.net"),
            ..mention(
                "host-primary-copy",
                "ledger-copy.properties",
                "target-a",
                E::Host,
            )
        },
        MentionFact {
            value: Some("db1.corp.lanchuan.net"),
            ..mention("host-backup", "ledger-copy.properties", "target-b", E::Host)
        },
    ];
    let relation_documents = ["ledger.properties", "ledger-copy.properties"];
    let relations = [
        RelationFact {
            documents: &relation_documents,
            ..relation("target-primary", R::AuthenticatesTo, "secret", "target-a")
        },
        RelationFact {
            documents: &relation_documents,
            ..relation("target-backup", R::AuthenticatesTo, "secret", "target-b")
        },
    ];
    let finding = one(
        FindingType::PasswordReuse,
        Facts {
            entities: &entities,
            mentions: &mentions,
            relations: &relations,
            ..Default::default()
        },
        "suspected",
    );
    assert_eq!(
        finding
            .impact
            .iter()
            .filter(|reference| reference.role == ImpactRole::Target)
            .count(),
        1
    );
}

#[test]
fn grf_002_password_reuse_merged_host_writings_prove_other_target_distinct() {
    let properties = attrs(&[("credential_kind", "password")]);
    let entities = [
        entity("secret", E::Credential),
        entity("target-a", E::Host),
        EntityFact {
            value: Some("lcdb09"),
            ..entity("target-b", E::Host)
        },
        EntityFact {
            value: Some("operator@lcdb01"),
            ..entity("account", E::Account)
        },
    ];
    let mentions = [
        MentionFact {
            attributes: &properties,
            ..mention(
                "secret-primary",
                "ledger.properties",
                "secret",
                E::Credential,
            )
        },
        MentionFact {
            attributes: &properties,
            ..mention(
                "secret-backup",
                "ledger-copy.properties",
                "secret",
                E::Credential,
            )
        },
        MentionFact {
            value: Some("lcdb01"),
            ..mention("host-primary", "ledger.properties", "target-a", E::Host)
        },
        MentionFact {
            value: Some("lcdb02"),
            ..mention(
                "host-primary-copy",
                "ledger-copy.properties",
                "target-a",
                E::Host,
            )
        },
        MentionFact {
            value: Some("operator@lcdb01"),
            ..mention(
                "account-primary",
                "ledger.properties",
                "account",
                E::Account,
            )
        },
    ];
    let relation_documents = ["ledger.properties", "ledger-copy.properties"];
    let relations = [
        RelationFact {
            documents: &relation_documents,
            ..relation("target-primary", R::AuthenticatesTo, "secret", "target-a")
        },
        RelationFact {
            documents: &relation_documents,
            ..relation("target-backup", R::AuthenticatesTo, "secret", "target-b")
        },
        RelationFact {
            documents: &relation_documents,
            ..relation("account-link", R::UsesCredential, "account", "secret")
        },
    ];
    let finding = one(
        FindingType::PasswordReuse,
        Facts {
            entities: &entities,
            mentions: &mentions,
            relations: &relations,
            ..Default::default()
        },
        "cross_account",
    );
    assert_eq!(
        finding
            .impact
            .iter()
            .filter(|reference| reference.role == ImpactRole::Target)
            .count(),
        2
    );
}

#[test]
fn grf_002_password_reuse_merged_hosts_use_all_writings_pairwise() {
    let properties = attrs(&[("credential_kind", "password")]);
    let relation_documents = ["ledger.properties", "ledger-copy.properties"];

    let make_facts = |left_values: &[&'static str], right_values: &[&'static str]| {
        let entities = [
            entity("secret", E::Credential),
            EntityFact {
                value: left_values.first().copied(),
                ..entity("target-a", E::Host)
            },
            EntityFact {
                value: right_values.first().copied(),
                ..entity("target-b", E::Host)
            },
        ];
        let mut mentions = vec![
            MentionFact {
                attributes: &properties,
                ..mention(
                    "secret-primary",
                    "ledger.properties",
                    "secret",
                    E::Credential,
                )
            },
            MentionFact {
                attributes: &properties,
                ..mention(
                    "secret-backup",
                    "ledger-copy.properties",
                    "secret",
                    E::Credential,
                )
            },
        ];
        let mut next_id = 0;
        for value in left_values.iter().skip(1) {
            mentions.push(MentionFact {
                value: Some(value),
                ..mention(
                    match next_id {
                        0 => "left-support-1",
                        _ => "left-support-2",
                    },
                    "ledger.properties",
                    "target-a",
                    E::Host,
                )
            });
            next_id += 1;
        }
        for value in right_values.iter().skip(1) {
            mentions.push(MentionFact {
                value: Some(value),
                ..mention(
                    match next_id {
                        1 => "right-support-1",
                        _ => "right-support-2",
                    },
                    "ledger-copy.properties",
                    "target-b",
                    E::Host,
                )
            });
            next_id += 1;
        }
        let relations = [
            RelationFact {
                documents: &relation_documents,
                ..relation("target-primary", R::AuthenticatesTo, "secret", "target-a")
            },
            RelationFact {
                documents: &relation_documents,
                ..relation("target-backup", R::AuthenticatesTo, "secret", "target-b")
            },
        ];
        (entities, mentions, relations)
    };

    let (entities, mentions, relations) = make_facts(&["lcdb01", "lcdb02"], &["lcdb09", "lcdb10"]);
    let finding = one(
        FindingType::PasswordReuse,
        Facts {
            entities: &entities,
            mentions: &mentions,
            relations: &relations,
            ..Default::default()
        },
        "cross_account",
    );
    assert_eq!(
        finding
            .impact
            .iter()
            .filter(|reference| reference.role == ImpactRole::Target)
            .count(),
        2
    );

    let (entities, mentions, relations) = make_facts(&["lcdb01", "lcdb02"], &["lcdb09", "lcdb02"]);
    let finding = one(
        FindingType::PasswordReuse,
        Facts {
            entities: &entities,
            mentions: &mentions,
            relations: &relations,
            ..Default::default()
        },
        "suspected",
    );
    assert_eq!(
        finding
            .impact
            .iter()
            .filter(|reference| reference.role == ImpactRole::Target)
            .count(),
        1
    );
}

#[test]
fn grf_002_password_reuse_impact_keeps_most_specific_merged_writing() {
    let properties = attrs(&[("credential_kind", "password")]);
    let entities = [
        entity("secret", E::Credential),
        EntityFact {
            value: Some("db1"),
            ..entity("target-a", E::Host)
        },
        EntityFact {
            value: Some("db1"),
            ..entity("target-b", E::Host)
        },
    ];
    let mentions = [
        MentionFact {
            attributes: &properties,
            ..mention(
                "secret-primary",
                "ledger.properties",
                "secret",
                E::Credential,
            )
        },
        MentionFact {
            attributes: &properties,
            ..mention(
                "secret-backup",
                "ledger-copy.properties",
                "secret",
                E::Credential,
            )
        },
        MentionFact {
            value: Some("db1.corp.lanchuan.net:5432"),
            ..mention(
                "host-backup-detail",
                "ledger-copy.properties",
                "target-b",
                E::Host,
            )
        },
    ];
    let relation_documents = ["ledger.properties", "ledger-copy.properties"];
    let relations = [
        RelationFact {
            documents: &relation_documents,
            ..relation("target-primary", R::AuthenticatesTo, "secret", "target-a")
        },
        RelationFact {
            documents: &relation_documents,
            ..relation("target-backup", R::AuthenticatesTo, "secret", "target-b")
        },
    ];
    let finding = one(
        FindingType::PasswordReuse,
        Facts {
            entities: &entities,
            mentions: &mentions,
            relations: &relations,
            ..Default::default()
        },
        "suspected",
    );
    let targets: Vec<_> = finding
        .impact
        .iter()
        .filter(|reference| reference.role == ImpactRole::Target)
        .map(|reference| reference.id.as_str())
        .collect();
    // target-b 的写法按排序先是粗写法 db1，后是更细的带端口完整域名。
    assert_eq!(targets, ["target-b"]);
}

#[test]
fn grf_002_password_reuse_url_credentials_do_not_hide_host_difference() {
    for (document, backup) in [
        ("ledger.properties", "ledger-copy.properties"),
        ("ledger.yml", "ledger-copy.yml"),
    ] {
        assert_password_reuse_targets(
            document,
            backup,
            &[
                (
                    "target-a",
                    E::Url,
                    "https://operator:NorthLake%23Ledger@db1.corp.lanchuan.net/admin",
                ),
                (
                    "target-b",
                    E::Url,
                    "https://operator:NorthLake%23Ledger@db2.corp.lanchuan.net/metrics",
                ),
            ],
            &[],
            Some("cross_account"),
            &["target-a", "target-b"],
        );
        assert_password_reuse_targets(
            document,
            backup,
            &[
                (
                    "target-a",
                    E::Url,
                    "https://operator:NorthLake%23Ledger@db1.corp.lanchuan.net/admin",
                ),
                (
                    "target-b",
                    E::Url,
                    "https://operator:NorthLake%23Ledger@DB1.CORP.LANCHUAN.NET/metrics",
                ),
            ],
            &[],
            Some("suspected"),
            &["target-a"],
        );
    }
}
