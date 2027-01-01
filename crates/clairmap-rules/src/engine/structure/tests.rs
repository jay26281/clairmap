use clairmap_contracts::common::Span;
use clairmap_contracts::ir::{BlockKind, HiddenReason, Locator, TextOrigin};
use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rulepack::RelaxLevel;

use crate::builtin;
use crate::engine::{
    BlockInput, Budget, CandidateMention, DocInput, Ruleset, RulesetInput, compile_with_level,
};
use crate::pack::{LoadLimits, PackOrigin, parse_pack};

use super::{RECORD_GROUP, RECORD_LABEL, RECORD_ROLE};

fn rules() -> Ruleset {
    let packs = builtin::packs()
        .iter()
        .filter(|(name, _)| {
            matches!(
                *name,
                "clairmap.credential.rules.toml" | "clairmap.system.rules.toml"
            )
        })
        .map(|(_, text)| {
            (
                parse_pack(text, &LoadLimits::BUILTIN).expect("内置规则包"),
                PackOrigin::Builtin,
            )
        })
        .collect();
    let (rules, report) = compile_with_level(
        RulesetInput {
            packs,
            disabled: &Default::default(),
            dictionaries: Vec::new(),
            registry: None,
            vocabulary: &toml::from_str(builtin::vocabulary()).expect("内置词表"),
            limits_user: LoadLimits::USER,
        },
        RelaxLevel::L1,
    );
    assert!(report.errors.is_empty());
    rules
}

fn table() -> BlockKind {
    BlockKind::Table {
        rows: 0,
        columns: 0,
    }
}

fn cell(row: u32, column: u32) -> BlockKind {
    BlockKind::TableCell {
        row,
        column,
        row_span: 1,
        col_span: 1,
    }
}

fn walk<'a>(blocks: &'a [(BlockKind, &'a str)], mut feed: impl FnMut(&BlockInput<'_>)) {
    let mut parent_seq = None;
    for (index, (kind, text)) in blocks.iter().enumerate() {
        let seq = u32::try_from(index).expect("夹具序号");
        feed(&BlockInput {
            seq,
            block_id: &format!("block_{seq}"),
            parent_seq: matches!(kind, BlockKind::TableCell { .. })
                .then_some(parent_seq)
                .flatten(),
            kind,
            text,
            locator: &Locator {
                page: Some(1),
                ..Locator::default()
            },
            hidden: Some(HiddenReason::Sheet),
            origin: TextOrigin::Native,
            confidence: None,
        });
        if matches!(kind, BlockKind::Table { .. }) {
            parent_seq = Some(seq);
        }
    }
}

const BUDGET: Budget = Budget {
    deadline: None,
    max_mentions: 400,
};

fn doc() -> DocInput {
    DocInput {
        document_id: "doc_fixture".into(),
    }
}

fn extract(rules: &Ruleset, blocks: &[(BlockKind, &str)]) -> Vec<CandidateMention> {
    let mut session = rules.begin(doc(), BUDGET);
    walk(blocks, |block| session.feed(block).expect("喂块"));
    session.finish().expect("完成抽取").mentions
}

fn strict_builtin_rules() -> &'static Ruleset {
    static RULES: std::sync::LazyLock<Ruleset> = std::sync::LazyLock::new(|| {
        let (rules, report) = crate::engine::compile(RulesetInput {
            packs: builtin::packs()
                .iter()
                .map(|(_, source)| {
                    (
                        parse_pack(source, &LoadLimits::BUILTIN).expect("内置规则包"),
                        PackOrigin::Builtin,
                    )
                })
                .collect(),
            disabled: &Default::default(),
            dictionaries: Vec::new(),
            registry: None,
            vocabulary: &toml::from_str(builtin::vocabulary()).expect("内置词表"),
            limits_user: LoadLimits::USER,
        });
        assert!(report.errors.is_empty());
        rules
    });
    &RULES
}

#[test]
fn ext_006_config_account_scope_uses_a_unique_sibling_endpoint() {
    let account = "spring.datasource.username=sample_svc";
    for (text, expected) in [
        (account.to_owned(), "?doc:doc_fixture#sample_svc"),
        (
            format!("spring.datasource.url=jdbc:mysql://192.0.2.14:3306/demo\n{account}"),
            "sample_svc@192.0.2.14",
        ),
        (
            format!("report.datasource.url=jdbc:mysql://192.0.2.14:3306/demo\n{account}"),
            "?doc:doc_fixture#sample_svc",
        ),
        (
            format!(
                "spring.datasource.host=192.0.2.16\nspring.datasource.url=jdbc:mysql://192.0.2.14:3306/demo\n{account}"
            ),
            "?doc:doc_fixture#sample_svc",
        ),
    ] {
        let hits = extract(strict_builtin_rules(), &[paragraph(&text)]);
        let matches = hits
            .iter()
            .filter(|mention| mention.entity_type == EntityType::Account)
            .collect::<Vec<_>>();
        assert_eq!(matches.len(), 1);
        assert!(
            matches[0].normalized.as_deref() == Some(expected),
            "账号作用域不符"
        );
    }
}

#[test]
fn ext_008_credential_controls_keeps_only_the_six_example_mentions() {
    let sample = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../testdata/eval/noise/internet/ci/credential_controls.log"
    ));
    let hits = extract(strict_builtin_rules(), &[paragraph(sample)]);
    for (kind, count) in [
        (EntityType::AccessKey, 2),
        (EntityType::Credential, 3),
        (EntityType::PasswordHash, 1),
    ] {
        let typed = hits
            .iter()
            .filter(|mention| mention.entity_type == kind)
            .collect::<Vec<_>>();
        assert_eq!(typed.len(), count, "{kind:?}");
        assert!(
            typed
                .iter()
                .all(|mention| mention.example && mention.confidence <= 0.30),
            "{kind:?}"
        );
    }
}

fn attribute<'a>(mention: &'a CandidateMention, name: &str) -> Option<&'a str> {
    mention
        .attributes
        .iter()
        .find(|attribute| attribute.name == name)
        .map(|attribute| attribute.value.as_str())
}

fn get<'a>(mentions: &'a [CandidateMention], id: &str, kind: EntityType) -> &'a CandidateMention {
    mentions
        .iter()
        .find(|m| m.block_id == id && m.entity_type == kind)
        .expect("应有对应块和类型的证据")
}

#[test]
fn ext_012_path_literals_do_not_act_as_nested_configuration_keys() {
    use clairmap_contracts::ir::{FieldPathSegment, FieldRecord, FieldRecordKind, FieldStructure};

    let rules = rules();
    let mut session = rules.begin(doc(), BUDGET);
    let keys = [
        ("settings.password", vec!["settings.password"], 1),
        ("settings.password", vec!["settings", "password"], 9),
        ("settings.username", vec!["settings", "username"], 9),
        ("settings.username", vec!["settings", "username"], 80),
    ];
    for (index, (legacy, segments, start)) in keys.into_iter().enumerate() {
        let value = if index < 2 {
            "Synthetic#52"
        } else {
            "sample_user"
        };
        session
            .feed(&BlockInput {
                seq: index as u32,
                block_id: &format!("config_{index}"),
                parent_seq: None,
                kind: &BlockKind::KeyValue { key: legacy.into() },
                text: value,
                locator: &Locator {
                    structure: Some(FieldStructure {
                        version: 1,
                        label: None,
                        record: FieldRecord {
                            kind: FieldRecordKind::Object,
                            start,
                        },
                        path: segments
                            .into_iter()
                            .map(|name| FieldPathSegment::Key { name: name.into() })
                            .collect(),
                    }),
                    ..Locator::default()
                },
                hidden: None,
                origin: TextOrigin::Native,
                confidence: None,
            })
            .expect("配置值");
    }
    let mentions = session.finish().unwrap().mentions;
    assert!(
        !mentions
            .iter()
            .any(|m| m.block_id == "config_0" && m.entity_type == EntityType::Credential)
    );
    let password = get(&mentions, "config_1", EntityType::Credential);
    let account = get(&mentions, "config_2", EntityType::Account);
    let other = get(&mentions, "config_3", EntityType::Account);
    assert!(attribute(password, RECORD_GROUP).is_some());
    assert_eq!(
        attribute(password, RECORD_GROUP),
        attribute(account, RECORD_GROUP)
    );
    assert_ne!(
        attribute(account, RECORD_GROUP),
        attribute(other, RECORD_GROUP)
    );
}

fn config_group(kind: clairmap_contracts::ir::FieldRecordKind, path: &[&str]) -> String {
    use clairmap_contracts::ir::{FieldPathSegment, FieldRecord, FieldStructure};

    let field = FieldStructure {
        version: 1,
        label: None,
        record: FieldRecord { kind, start: 0 },
        path: path
            .iter()
            .map(|name| FieldPathSegment::Key {
                name: (*name).to_owned(),
            })
            .collect(),
    };
    super::ConfigField::new(
        &field,
        path.last().copied().unwrap_or_default(),
        "doc_fixture",
    )
    .group
}

#[test]
fn ext_006_section_records_share_the_same_parent_key_group() {
    use clairmap_contracts::ir::FieldRecordKind;

    let same_database = [
        config_group(FieldRecordKind::Section, &["app", "db", "host"]),
        config_group(FieldRecordKind::Section, &["app", "db", "username"]),
        config_group(FieldRecordKind::Section, &["app", "db", "password"]),
    ];
    assert!(
        same_database
            .windows(2)
            .all(|groups| groups[0] == groups[1])
    );

    let root = [
        config_group(FieldRecordKind::Section, &["host"]),
        config_group(FieldRecordKind::Section, &["username"]),
        config_group(FieldRecordKind::Section, &["password"]),
    ];
    assert!(root.windows(2).all(|groups| groups[0] == groups[1]));
}

#[test]
fn ext_006_section_root_group_keeps_the_previous_group_key() {
    use clairmap_contracts::ir::FieldRecordKind;

    let expected = super::super::matching::bind_group_id("doc_fixture", None, "config:Section:0");
    assert_eq!(config_group(FieldRecordKind::Section, &["host"]), expected);
}

#[test]
fn ext_006_section_records_keep_different_parent_key_groups() {
    use clairmap_contracts::ir::FieldRecordKind;

    assert_ne!(
        config_group(FieldRecordKind::Section, &["ds", "master", "host"]),
        config_group(FieldRecordKind::Section, &["ds", "slave", "host"])
    );
    assert_ne!(
        config_group(FieldRecordKind::Section, &["app", "db", "host"]),
        config_group(FieldRecordKind::Section, &["notify", "smtp", "host"])
    );
    assert_ne!(
        config_group(FieldRecordKind::Section, &["app", "db", "password"]),
        config_group(FieldRecordKind::Section, &["app", "host"])
    );
}

#[test]
fn ext_006_section_records_strip_only_credential_wrappers() {
    use clairmap_contracts::ir::FieldRecordKind;

    for wrapper in ["credentials", "credential", "auth"] {
        for key in ["username", "password"] {
            assert_eq!(
                config_group(FieldRecordKind::Section, &["app", "db", wrapper, key]),
                config_group(FieldRecordKind::Section, &["app", "db", "host"])
            );
        }
    }
}

#[test]
fn ext_006_section_records_strip_only_connection_pool_wrappers() {
    use clairmap_contracts::ir::FieldRecordKind;

    for wrapper in ["hikari", "druid", "dbcp2", "tomcat"] {
        for key in ["username", "password"] {
            assert_eq!(
                config_group(FieldRecordKind::Section, &["app", "db", wrapper, key]),
                config_group(FieldRecordKind::Section, &["app", "db", "host"])
            );
        }
    }
}

#[test]
fn ext_006_section_records_pair_datasource_url_with_pool_credentials() {
    use clairmap_contracts::ir::FieldRecordKind;

    assert_eq!(
        config_group(
            FieldRecordKind::Section,
            &["spring", "datasource", "hikari", "username"]
        ),
        config_group(FieldRecordKind::Section, &["spring", "datasource", "url"])
    );
}

#[test]
fn ext_006_section_records_keep_jdbc_url_separate_from_unrelated_host() {
    use clairmap_contracts::ir::FieldRecordKind;

    assert_ne!(
        config_group(FieldRecordKind::Section, &["jdbc", "url"]),
        config_group(FieldRecordKind::Section, &["notify", "smtp", "host"])
    );
}

#[test]
fn ext_006_non_section_records_keep_record_start_grouping() {
    use clairmap_contracts::ir::FieldRecordKind;

    // JSON / YAML / XML 的记录种类不按键路径改组，保持记录起点语义。
    assert_eq!(
        config_group(FieldRecordKind::Object, &["app", "db", "password"]),
        config_group(FieldRecordKind::Object, &["notify", "smtp", "host"])
    );
}

#[test]
fn ext_008_code_password_literals_exclude_defaults_fixtures_and_placeholders() {
    let kind = || BlockKind::Code { language: None };
    let mentions = extract(
        &rules(),
        &[
            (kind(), r#"password = "Synthetic#52""#),
            (kind(), r#"connection.setPassword("Synthetic#53");"#),
            (
                kind(),
                r#"CREATE USER analyst IDENTIFIED BY "Synthetic#54";"#,
            ),
            (kind(), r#"def connect(password="Synthetic#55"):"#),
            (kind(), r#"const fixture_password = "Synthetic#56";"#),
            (kind(), r#"fixture.setPassword("Synthetic#57");"#),
            (kind(), r#"setPassword("${APP_PASSWORD}");"#),
        ],
    );
    let blocks: std::collections::BTreeSet<_> = mentions
        .iter()
        .filter(|m| m.entity_type == EntityType::Credential)
        .map(|m| m.block_id.as_str())
        .collect();
    assert_eq!(
        blocks,
        ["block_0", "block_1", "block_2"].into_iter().collect()
    );
}

#[test]
fn ext_012_bound_and_unbound_password_supports_are_not_ambiguous() {
    let mentions = extract(
        strict_builtin_rules(),
        &[(
            BlockKind::Paragraph,
            "Server=192.0.2.50:1433;Database=erp;User ID=erp_ro;Password=Synthetic#52;",
        )],
    );
    let password = mentions
        .iter()
        .find(|mention| {
            mention.entity_type == EntityType::Credential && mention.raw == "Synthetic#52"
        })
        .expect("连接串口令应有一条提及");
    assert!(password.parent.is_some(), "应保留连接串父提及");
    assert!(password.rule.ends_with("/cred.conn-odbc"));
    assert!(!crate::engine::support::read(&password.attributes).is_some_and(|hint| hint.ambiguous));
}

#[test]
fn ext_012_datasource_binding_survives_a_duplicate_password_rule() {
    use clairmap_contracts::ir::{FieldPathSegment, FieldRecord, FieldRecordKind, FieldStructure};

    let rules = strict_builtin_rules();
    let mut session = rules.begin(doc(), BUDGET);
    for (seq, (key, value, leaf)) in [
        (0, ("spring.datasource.username", "demo_app", "username")),
        (
            1,
            ("spring.datasource.password", "Synthetic#53", "password"),
        ),
    ] {
        session
            .feed(&BlockInput {
                seq,
                block_id: if leaf == "username" {
                    "datasource_username"
                } else {
                    "datasource_password"
                },
                parent_seq: None,
                kind: &BlockKind::KeyValue { key: key.into() },
                text: value,
                locator: &Locator {
                    structure: Some(FieldStructure {
                        version: 1,
                        label: None,
                        record: FieldRecord {
                            kind: FieldRecordKind::Object,
                            start: 1,
                        },
                        path: key
                            .split('.')
                            .map(|name| FieldPathSegment::Key { name: name.into() })
                            .collect(),
                    }),
                    ..Locator::default()
                },
                hidden: None,
                origin: TextOrigin::Native,
                confidence: None,
            })
            .expect("数据源配置块");
    }
    let mentions = session.finish().expect("结束抽取").mentions;
    let password = mentions
        .iter()
        .find(|mention| mention.entity_type == EntityType::Credential)
        .expect("数据源口令应有提及");
    let account = mentions
        .iter()
        .find(|mention| mention.entity_type == EntityType::Account)
        .expect("数据源账号应有提及");
    assert_eq!(
        attribute(password, "bind_group"),
        attribute(account, "bind_group")
    );
    assert_eq!(attribute(account, "bind_role"), Some("username"));
    assert_eq!(attribute(password, "bind_role"), Some("password"));
    assert!(!crate::engine::support::read(&password.attributes).is_some_and(|hint| hint.ambiguous));
}

#[test]
fn ext_008_pdf_password_states_do_not_produce_credential_mentions() {
    let status = || BlockKind::Metadata {
        name: "pdf.encryption.user_password_state".into(),
    };
    let password = || BlockKind::KeyValue {
        key: "password".into(),
    };
    let mentions = extract(
        strict_builtin_rules(),
        &[
            (status(), "candidate"),
            (status(), "empty"),
            (password(), "candidate"),
            (password(), "empty"),
        ],
    );
    let mut credential_blocks: Vec<_> = mentions
        .iter()
        .filter(|mention| mention.entity_type == EntityType::Credential)
        .map(|mention| mention.block_id.as_str())
        .collect();
    credential_blocks.sort_unstable();
    assert_eq!(credential_blocks, ["block_2", "block_3"]);
}

#[test]
fn ext_008_rdp_extracts_plaintext_password_but_not_encryption_notes() {
    let mut blocks: Vec<_> = [
        "password",
        "passwordpasswd",
        "passwordsecret",
        "passwordtoken",
        "passwordsecretkey",
    ]
    .into_iter()
    .map(|name| {
        (
            BlockKind::Metadata {
                name: format!("rdp.{name}.encryption_state"),
            },
            "含加密存储的凭据（未解密）",
        )
    })
    .collect();
    blocks.push((
        BlockKind::KeyValue {
            key: "rdp.password".into(),
        },
        "Cinder#624x",
    ));
    let mentions = extract(strict_builtin_rules(), &blocks);
    let credential_blocks: Vec<_> = mentions
        .iter()
        .filter(|mention| mention.entity_type == EntityType::Credential)
        .map(|mention| mention.block_id.as_str())
        .collect();
    assert_eq!(credential_blocks, ["block_5"]);
}

#[test]
fn prs_001_structured_labels_keep_value_locators() {
    let mentions = extract(
        &rules(),
        &[
            (table(), ""),
            (cell(0, 0), "主机名"),
            (cell(0, 1), "账号"),
            (cell(0, 2), "口令"),
            (cell(1, 0), "fixture-01"),
            (cell(1, 1), "  fixture_admin "),
            (cell(1, 2), "  Demo#26  "),
            (cell(2, 0), "fixture-02"),
            (cell(2, 1), "fixture_ro"),
            (cell(2, 2), "Demo#27"),
        ],
    );
    let host = get(&mentions, "block_4", EntityType::Host);
    let account = get(&mentions, "block_5", EntityType::Account);
    let password = get(&mentions, "block_6", EntityType::Credential);
    let next = get(&mentions, "block_9", EntityType::Credential);
    let group = attribute(host, RECORD_GROUP).expect("主机有记录组");
    assert_eq!(attribute(password, RECORD_GROUP), Some(group));
    assert_eq!(attribute(account, RECORD_GROUP), Some(group));
    assert_ne!(attribute(next, RECORD_GROUP), Some(group));
    assert_eq!(attribute(password, RECORD_ROLE), Some("credential"));
    assert_eq!(attribute(account, RECORD_ROLE), Some("account"));
    assert_eq!(account.span, Span { start: 2, end: 15 });
    assert_eq!(attribute(password, RECORD_LABEL), Some("block_3"));
    assert_eq!(password.span, Span { start: 2, end: 9 });
    assert_eq!(attribute(password, "hidden"), Some("sheet"));
    assert!(password.parent.is_none());
}

#[test]
fn ext_006_header_and_assignment_share_validation() {
    let mentions = extract(
        &rules(),
        &[
            (table(), ""),
            (cell(0, 0), "账号"),
            (cell(0, 1), "密码"),
            (cell(0, 2), "备注"),
            (cell(1, 0), "fixture_user"),
            (cell(1, 1), "Demo#26"),
            (cell(1, 2), "口令策略随 19c 升级"),
            (cell(2, 0), "fixture_user2"),
            (cell(2, 1), "false"),
            (
                BlockKind::KeyValue {
                    key: "口令".into()
                },
                "Demo#26",
            ),
            (
                BlockKind::KeyValue {
                    key: "口令".into()
                },
                "false",
            ),
        ],
    );
    let table = get(&mentions, "block_5", EntityType::Credential);
    let assignment = get(&mentions, "block_9", EntityType::Credential);
    assert_eq!(table.rule, assignment.rule);
    assert_eq!(table.normalized, assignment.normalized);
    assert!(
        mentions
            .iter()
            .all(|m| m.entity_type != EntityType::Credential
                || matches!(m.block_id.as_str(), "block_5" | "block_9"))
    );
}

#[test]
fn ext_008_comment_does_not_trigger_password_near() {
    let rules = rules();
    let blocks = [(
        BlockKind::Comment { author: None },
        "随 19c 迁移一并评估改口令",
    )];
    assert!(
        extract(&rules, &blocks)
            .iter()
            .all(|m| m.entity_type != EntityType::Credential)
    );
    let mut relaxed = rules.begin_relaxed(doc(), BUDGET).expect("一级候选已启用");
    walk(&blocks, |block| relaxed.feed(block).expect("喂块"));
    assert!(
        relaxed
            .finish(&[])
            .expect("放宽候选")
            .candidates
            .iter()
            .any(|candidate| {
                candidate.mention.entity_type == EntityType::Credential
                    && candidate.mention.rule.ends_with("/cred.password-near-cn")
            })
    );
}

#[test]
fn ext_012_relaxed_password_reads_only_an_adjacent_native_continuation() {
    let rules = rules();
    for (second_line, expected) in [(Some(1), true), (Some(2), false), (None, false)] {
        let mut relaxed = rules.begin_contextual_passwords(doc(), BUDGET).unwrap();
        for (seq, line, text) in [
            (0, Some(1), "旧口令仍须轮换，例如 Fict#102"),
            (1, second_line, " 、Fiction789 "),
        ] {
            relaxed
                .feed(&BlockInput {
                    seq,
                    block_id: &format!("block_{seq}"),
                    parent_seq: None,
                    kind: &BlockKind::Paragraph,
                    text,
                    locator: &Locator {
                        line_start: line,
                        ..Locator::default()
                    },
                    hidden: None,
                    origin: TextOrigin::Native,
                    confidence: None,
                })
                .unwrap();
        }
        let actual = relaxed
            .finish(&[])
            .unwrap()
            .candidates
            .into_iter()
            .any(|item| item.mention.block_id == "block_1" && item.mention.raw == "Fiction789");
        assert_eq!(actual, expected);
    }
}

#[test]
fn ext_006_structured_confidence_distinguishes_corroboration_and_conflict() {
    use clairmap_contracts::extract_cmd::{ConfidenceBand, ConfidenceSignal};

    let rules = rules();
    let blocks = [
        (table(), ""),
        (cell(0, 0), "账号"),
        (cell(0, 1), "口令"),
        (cell(0, 2), "所属系统"),
        (cell(1, 0), "fixture_admin"),
        (cell(1, 1), "Fixture#26"),
        (cell(1, 2), "办公系统"),
        (cell(2, 0), "fixture_user"),
        (cell(2, 1), "见备注"),
        (cell(2, 2), "办公打印机"),
        (cell(3, 0), "fixture_ro"),
        (cell(3, 1), "Fixture#27"),
        (cell(3, 2), "采购系统"),
        (cell(4, 0), "fixture_rw"),
        (cell(4, 1), "Fixture#28"),
        (cell(4, 2), "销售系统"),
    ];
    let mentions = extract(&rules, &blocks);
    assert!(mentions == extract(&rules, &blocks), "结构评分可重跑");
    let scored = |id, kind| {
        let mention = get(&mentions, id, kind);
        let evidence = crate::engine::confidence::read(&mention.attributes).expect("融合证据");
        (mention.confidence, evidence)
    };
    let (score, strong) = scored("block_5", EntityType::Credential);
    assert!(score >= 0.80 && strong.band == ConfidenceBand::High);
    for signal in [
        ConfidenceSignal::LabelExact,
        ConfidenceSignal::ValueShape,
        ConfidenceSignal::ColumnConsistency,
        ConfidenceSignal::RecordRole,
    ] {
        assert!(
            strong
                .contributions
                .iter()
                .any(|c| c.signal == signal && c.delta > 0.0)
        );
    }
    let (_, weak) = scored("block_8", EntityType::Credential);
    assert_eq!(weak.band, ConfidenceBand::Low);
    let (_, equipment) = scored("block_9", EntityType::BusinessSystem);
    assert_eq!(equipment.band, ConfidenceBand::Low);
    assert!(
        equipment
            .contributions
            .iter()
            .any(|c| c.signal == ConfidenceSignal::LabelAlias)
    );
}

#[test]
fn ext_008_disclosure_requires_an_explicit_predicate_in_the_same_clause() {
    let rules = rules();
    let blocks = [
        (BlockKind::Paragraph, "当前口令仍为 Fixture#26，请安排轮换"),
        (BlockKind::Paragraph, "口令已改为：“Fixture#27！”"),
        (BlockKind::Paragraph, "口令仍为 V2.1，计划升级"),
        (BlockKind::Paragraph, "口令已改为 2026-12-11"),
        (
            BlockKind::Paragraph,
            "口令策略：已改为由审批保管，编号 REQ2026",
        ),
        (BlockKind::Paragraph, "口令已改为，变更单号 REQ2026"),
    ];
    let mentions = extract(&rules, &blocks);
    let disclosure: Vec<_> = mentions
        .iter()
        .filter(|mention| mention.rule.ends_with("/cred.password-disclosure-cn"))
        .map(|mention| mention.block_id.as_str())
        .collect();
    assert_eq!(disclosure, ["block_0", "block_1"]);
}

#[test]
fn ext_012_multirow_and_ambiguous_header_candidates() {
    let rules = rules();
    let merged = BlockKind::TableCell {
        row: 0,
        column: 0,
        row_span: 1,
        col_span: 2,
    };
    let mentions = extract(
        &rules,
        &[
            (table(), ""),
            (merged, "生产区"),
            (cell(1, 0), "账号"),
            (cell(1, 1), "口令"),
            (cell(2, 0), "fixture_user"),
            (cell(2, 1), "Demo#26"),
        ],
    );
    assert_eq!(
        attribute(
            get(&mentions, "block_5", EntityType::Credential),
            RECORD_LABEL
        ),
        Some("block_3")
    );

    let ambiguous = extract(
        &rules,
        &[
            (table(), ""),
            (cell(0, 0), "主机"),
            (cell(0, 1), "账号"),
            (cell(1, 0), "fixture-01"),
            (cell(1, 1), "fixture_user"),
            (cell(2, 0), "口令"),
            (cell(3, 0), "Demo#26"),
        ],
    );
    assert!(
        ambiguous
            .iter()
            .all(|m| attribute(m, RECORD_GROUP).is_none())
    );
}

#[test]
fn ext_012_structured_forms_and_transposed_records_keep_their_boundaries() {
    let rules = rules();
    let mentions = extract(
        &rules,
        &[
            (table(), ""),
            (cell(0, 0), "账号"),
            (cell(0, 1), "fixture_form"),
            (cell(0, 2), "口令"),
            (cell(0, 3), "Demo#26"),
            (cell(4, 0), "账号"),
            (cell(5, 0), "fixture_above"),
            (cell(6, 0), "口令"),
            (cell(7, 0), "Demo#27"),
            (table(), ""),
            (cell(0, 0), "账号"),
            (cell(0, 1), "fixture_one"),
            (cell(0, 2), "fixture_two"),
            (cell(1, 0), "口令"),
            (cell(1, 1), "Demo#28"),
            (cell(1, 2), "Demo#29"),
        ],
    );
    let group = |id, kind| attribute(get(&mentions, id, kind), RECORD_GROUP).expect("应有分组");
    assert_eq!(
        group("block_2", EntityType::Account),
        group("block_4", EntityType::Credential)
    );
    assert_eq!(
        group("block_6", EntityType::Account),
        group("block_8", EntityType::Credential)
    );
    assert_ne!(
        group("block_4", EntityType::Credential),
        group("block_8", EntityType::Credential)
    );
    assert_eq!(
        group("block_11", EntityType::Account),
        group("block_14", EntityType::Credential)
    );
    assert_eq!(
        group("block_12", EntityType::Account),
        group("block_15", EntityType::Credential)
    );
    assert_ne!(
        group("block_14", EntityType::Credential),
        group("block_15", EntityType::Credential)
    );
}

#[test]
fn ext_012_repeated_headers_and_empty_rows_end_the_previous_range() {
    let mentions = extract(
        &rules(),
        &[
            (table(), ""),
            (cell(0, 0), "账号"),
            (cell(0, 1), "口令"),
            (cell(1, 0), "fixture_first"),
            (cell(1, 1), "Demo#26"),
            (cell(2, 0), "账号"),
            (cell(2, 1), "密码"),
            (cell(3, 0), "fixture_second"),
            (cell(3, 1), "Demo#27"),
            (cell(4, 0), ""),
            (cell(5, 0), "fixture_third"),
            (cell(5, 1), "Demo#28"),
        ],
    );
    let first = get(&mentions, "block_4", EntityType::Credential);
    let second = get(&mentions, "block_8", EntityType::Credential);
    assert_eq!(attribute(first, RECORD_LABEL), Some("block_2"));
    assert_eq!(attribute(second, RECORD_LABEL), Some("block_6"));
    assert_ne!(
        attribute(first, RECORD_GROUP),
        attribute(second, RECORD_GROUP)
    );
    assert!(mentions.iter().all(|mention| {
        mention.entity_type != EntityType::Credential
            || matches!(mention.block_id.as_str(), "block_4" | "block_8")
    }));
}

#[test]
fn ext_006_a_form_can_include_unmapped_labels_without_typing_their_values() {
    let mentions = extract(
        &rules(),
        &[
            (table(), ""),
            (cell(0, 0), "账号"),
            (cell(0, 1), "fixture_user"),
            (cell(0, 2), "分配任务"),
            (cell(0, 3), "fixture_other"),
            (cell(1, 0), "存放位置"),
            (cell(1, 1), "fixture_note"),
            (cell(1, 2), "口令"),
            (cell(1, 3), "Demo#28"),
        ],
    );
    let account = get(&mentions, "block_2", EntityType::Account);
    let credential = get(&mentions, "block_8", EntityType::Credential);
    assert_eq!(
        attribute(account, RECORD_GROUP),
        attribute(credential, RECORD_GROUP)
    );
    assert!(
        mentions
            .iter()
            .all(|m| !matches!(m.block_id.as_str(), "block_4" | "block_6"))
    );
}

/// 全部内置规则包（个人信息、金融等类型的字段要用）。
fn all_rules() -> Ruleset {
    let packs = builtin::packs()
        .iter()
        .map(|(_, text)| {
            (
                parse_pack(text, &LoadLimits::BUILTIN).expect("内置规则包"),
                PackOrigin::Builtin,
            )
        })
        .collect();
    let (rules, report) = compile_with_level(
        RulesetInput {
            packs,
            disabled: &Default::default(),
            dictionaries: Vec::new(),
            registry: None,
            vocabulary: &toml::from_str(builtin::vocabulary()).expect("内置词表"),
            limits_user: LoadLimits::USER,
        },
        RelaxLevel::L1,
    );
    assert!(report.errors.is_empty());
    rules
}

fn of_type(mentions: &[CandidateMention], kind: EntityType) -> Vec<&str> {
    let mut blocks: Vec<_> = mentions
        .iter()
        .filter(|m| m.entity_type == kind)
        .map(|m| m.block_id.as_str())
        .collect();
    blocks.sort_unstable();
    blocks.dedup();
    blocks
}

// 测试样本·虚拟数据：台账首行口令留空（口令写在别处），列义按全列取样，整表照常抽取。
#[test]
fn ext_012_first_row_blank_password_still_types_the_whole_column() {
    let rules = rules();
    let mentions = extract(
        &rules,
        &[
            (table(), ""),
            (cell(0, 0), "账号"),
            (cell(0, 1), "所属/连接地址"),
            (cell(0, 2), "口令"),
            (cell(1, 0), "fixture_pg"),
            (cell(1, 1), "192.0.2.14:5432"),
            (cell(1, 2), ""),
            (cell(2, 0), "fixture_app"),
            (cell(2, 1), "192.0.2.14:5432"),
            (cell(2, 2), "Fixt#Ure2026x"),
            (cell(3, 0), "fixture_ro"),
            (cell(3, 1), "192.0.2.14:5432"),
            (cell(3, 2), "FixRo!2026"),
        ],
    );
    assert_eq!(
        of_type(&mentions, EntityType::Credential),
        ["block_12", "block_9"]
    );
    assert_eq!(
        of_type(&mentions, EntityType::Account),
        ["block_10", "block_4", "block_7"]
    );
    let account = get(&mentions, "block_7", EntityType::Account);
    let password = get(&mentions, "block_9", EntityType::Credential);
    assert_eq!(
        attribute(account, RECORD_GROUP),
        attribute(password, RECORD_GROUP)
    );
    assert_eq!(attribute(password, RECORD_ROLE), Some("credential"));

    // 只有两列、首行口令为空也一样。
    let mentions = extract(
        &rules,
        &[
            (table(), ""),
            (cell(0, 0), "账号"),
            (cell(0, 1), "口令"),
            (cell(1, 0), "fixture_pg"),
            (cell(1, 1), ""),
            (cell(2, 0), "fixture_app"),
            (cell(2, 1), "Fixt#Ure2026x"),
        ],
    );
    assert_eq!(of_type(&mentions, EntityType::Credential), ["block_6"]);
    assert_eq!(
        of_type(&mentions, EntityType::Account),
        ["block_3", "block_5"]
    );
}

// 测试样本·虚拟数据：只有“主机名”一列的清单。
#[test]
fn ext_012_single_column_host_list_is_typed_by_its_header() {
    let mentions = extract(
        &rules(),
        &[
            (table(), ""),
            (cell(0, 0), "主机名"),
            (cell(1, 0), "fixtureapp01"),
            (cell(2, 0), "fixtureapp02"),
        ],
    );
    assert_eq!(of_type(&mentions, EntityType::Host), ["block_2", "block_3"]);
    // 数据行不当表头：只有一个已知标签、其余格带数字的行不开表区。
    let mentions = extract(
        &rules(),
        &[
            (table(), ""),
            (cell(0, 0), "fixtureapp01"),
            (cell(0, 1), "主机"),
            (cell(1, 0), "fixtureapp02"),
            (cell(1, 1), "fixtureapp03"),
        ],
    );
    assert!(of_type(&mentions, EntityType::Host).is_empty());
}

// 测试样本·虚拟数据：隐藏表只有口令列，或账号列的表头不在常用词里。
#[test]
fn ext_012_password_only_and_account_at_host_columns_are_typed() {
    let rules = rules();
    let mentions = extract(
        &rules,
        &[
            (table(), ""),
            (cell(0, 0), "对应账号"),
            (cell(0, 1), "口令"),
            (cell(1, 0), "fixture_ro"),
            (cell(1, 1), "Fixt#Ure2026x"),
        ],
    );
    let account = get(&mentions, "block_3", EntityType::Account);
    let password = get(&mentions, "block_4", EntityType::Credential);
    assert_eq!(
        attribute(account, RECORD_GROUP),
        attribute(password, RECORD_GROUP)
    );
    let mentions = extract(
        &rules,
        &[
            (table(), ""),
            (cell(0, 0), "口令"),
            (cell(1, 0), "Fixt#Ure2026x"),
            (cell(2, 0), "FixRo!2026"),
        ],
    );
    assert_eq!(
        of_type(&mentions, EntityType::Credential),
        ["block_2", "block_3"]
    );
    let mentions = extract(
        &rules,
        &[
            (table(), ""),
            (cell(0, 0), "对应账号或主机"),
            (cell(0, 1), "口令"),
            (cell(1, 0), "root@fixturedb01.example.internal"),
            (cell(1, 1), "Fixt#Ure2026x"),
            (cell(2, 0), "fixturedb02"),
            (cell(2, 1), "FixRo!2026"),
        ],
    );
    let account = get(&mentions, "block_3", EntityType::Account);
    let password = get(&mentions, "block_4", EntityType::Credential);
    assert_eq!(
        attribute(account, RECORD_GROUP),
        attribute(password, RECORD_GROUP)
    );
    assert_eq!(of_type(&mentions, EntityType::Account), ["block_3"]);
    assert!(of_type(&mentions, EntityType::Email).is_empty());
}

// 测试样本·虚拟数据：模型的表头映射只在规则确实按表头定了类型的列上让位（D173）。
#[test]
fn llm_006_known_headers_left_untyped_by_rules_stay_open_to_model() {
    let typed = super::rule_typed_columns(&[
        (2, 2, "FixRo!2026"),
        (0, 0, "账号"),
        (0, 1, "所属/连接地址"),
        (0, 2, "口令"),
        (1, 0, "fixture_pg"),
        (1, 1, "192.0.2.14:5432"),
        (2, 0, "fixture_ro"),
        (2, 1, "192.0.2.14:5432"),
    ]);
    assert_eq!(typed, [0, 1, 2].into_iter().collect());
    // 表头词认得、但下面紧接的又是一行表头：规则不定类型，模型可以补上。
    let typed = super::rule_typed_columns(&[
        (0, 0, "账号"),
        (0, 1, "口令"),
        (1, 0, "账号"),
        (1, 1, "口令"),
    ]);
    assert!(typed.is_empty());
}

fn paragraph(text: &str) -> (BlockKind, &str) {
    (BlockKind::Paragraph, text)
}

// 测试样本·虚拟数据：同一串号码既过身份证校验又过 Luhn 时，只按证件号给类型。
#[test]
fn ext_008_resident_id_numbers_are_not_also_bank_cards_or_uscc() {
    let mentions = extract(
        &all_rules(),
        &[paragraph("客户证件号码 310101198001010050 已核对")],
    );
    assert_eq!(of_type(&mentions, EntityType::IdCard), ["block_0"]);
    assert!(of_type(&mentions, EntityType::BankCard).is_empty());
    assert!(of_type(&mentions, EntityType::Uscc).is_empty());
    // 真正的卡号照常。
    let mentions = extract(
        &all_rules(),
        &[paragraph("收款卡号 6222 0252 1730 5974 已核对")],
    );
    assert_eq!(of_type(&mentions, EntityType::BankCard), ["block_0"]);
}

// 测试样本·虚拟数据：打了码的口令只有部分值；占位、加密引用与“见某处”的说明不当口令原值。
#[test]
fn ext_008_masked_and_placeholder_passwords_are_not_plain_secrets() {
    let rules = all_rules();
    let mentions = extract(&rules, &[paragraph("password=Op********7")]);
    let masked = mentions
        .iter()
        .find(|m| m.entity_type == EntityType::Credential)
        .expect("打码的口令仍留一条");
    assert!(masked.partial);
    let mentions = extract(
        &rules,
        &[
            paragraph("账号口令：见堡垒机"),
            paragraph("spring.datasource.password=ENC(FIXTURE_DB_PASSWORD)"),
        ],
    );
    assert!(
        mentions
            .iter()
            .filter(|m| m.entity_type == EntityType::Credential)
            .all(|m| m.example && m.block_id == "block_1")
    );
}

// 测试样本·虚拟数据：URL 里的口令按 URL 编码解码后作规范值，查询串后面的参数不并进口令。
#[test]
fn ext_007_url_encoded_password_is_decoded_and_cut_at_the_next_parameter() {
    let mentions = extract(
        &all_rules(),
        &[paragraph(
            "url: jdbc:mysql://192.0.2.12:3306/demo?user=demo_app&password=Dm0%40Sample26&useSSL=false",
        )],
    );
    let credentials: Vec<_> = mentions
        .iter()
        .filter(|m| m.entity_type == EntityType::Credential)
        .collect();
    assert!(!credentials.is_empty());
    assert!(
        credentials
            .iter()
            .all(|m| m.normalized.as_deref() == Some("Dm0@Sample26") && m.raw == "Dm0%40Sample26")
    );
}

// 测试样本·虚拟数据：口语化的改口令写法、正文里的“主机 X”、不是邮箱的“账号@主机”与 Message-ID。
#[test]
fn ext_006_colloquial_passwords_and_labelled_hosts_in_prose() {
    let rules = all_rules();
    let mentions = extract(
        &rules,
        &[
            paragraph(
                "10:31 张三：示例库上给“只读查询与报表”用的数据库应用账号口令改成了 SampRo#2026",
            ),
            paragraph("主机 demoapp51；地址 192.0.2.13；账号 root；口令 Smp@2023Q2"),
            paragraph("交接给 root@demoapp01.example.internal 处理"),
            paragraph("Message-ID: <AB12CD34EF56AB78.12345678@mail.example.com>"),
        ],
    );
    let values = |kind| {
        let mut v: Vec<_> = mentions
            .iter()
            .filter(|m| m.entity_type == kind)
            .map(|m| m.raw.as_str())
            .collect();
        v.sort_unstable();
        v
    };
    assert_eq!(
        values(EntityType::Credential),
        ["SampRo#2026", "Smp@2023Q2"]
    );
    assert_eq!(values(EntityType::Host), ["demoapp51"]);
    assert!(values(EntityType::Email).is_empty());
}

// 测试样本·虚拟数据：“口令”后面的值在修订里被删掉，修订块紧跟在标签段落之后。
#[test]
fn ext_006_revised_value_after_a_password_label_is_read_as_its_value() {
    use clairmap_contracts::ir::RevisionChange;
    let revision = || BlockKind::Revision {
        change: RevisionChange::Deleted,
        author: None,
        date: None,
    };
    let mentions = extract(
        &all_rules(),
        &[
            paragraph("主机 demoapp71；地址 192.0.2.10；账号 root；口令"),
            (revision(), "#@96!kFixture"),
            paragraph("备注"),
            (revision(), "Smp#NotAfterLabel1"),
        ],
    );
    assert_eq!(of_type(&mentions, EntityType::Credential), ["block_1"]);
}

// 测试样本·虚拟数据：隐藏表“对应账号或主机”列写成“账号@地址:端口”。
#[test]
fn ext_012_account_at_address_and_port_cells_pair_with_their_password() {
    let mentions = extract(
        &rules(),
        &[
            (table(), ""),
            (cell(0, 0), "对应账号或主机"),
            (cell(0, 1), "口令"),
            (cell(1, 0), "fixture_pg@192.0.2.14:5432/tcp"),
            (cell(1, 1), "Fixt#Ure2026x"),
        ],
    );
    let account = get(&mentions, "block_3", EntityType::Account);
    let password = get(&mentions, "block_4", EntityType::Credential);
    assert_eq!(
        account.normalized.as_deref(),
        Some("fixture_pg@192.0.2.14:5432/tcp")
    );
    assert_eq!(
        attribute(account, RECORD_GROUP),
        attribute(password, RECORD_GROUP)
    );
}

#[test]
fn ext_012_identity_column_disambiguates_persons_only_with_valid_row_samples() {
    for (second_id, expected) in [("990001199108030022", true), ("990001199108030023", false)] {
        let mentions = extract(
            strict_builtin_rules(),
            &[
                (table(), ""),
                (cell(0, 0), "对应账号或主机"),
                (cell(0, 1), "完成登记的证件号"),
                (cell(1, 0), "顾星桥"),
                (cell(1, 1), "990001199003020012"),
                (cell(2, 0), "乔雨枫"),
                (cell(2, 1), second_id),
            ],
        );
        if expected {
            let person = get(&mentions, "block_3", EntityType::Person);
            let id = get(&mentions, "block_4", EntityType::IdCard);
            assert_eq!(attribute(person, RECORD_ROLE), Some("person"));
            assert_eq!(attribute(id, RECORD_ROLE), Some("id_card"));
            assert_eq!(attribute(person, RECORD_GROUP), attribute(id, RECORD_GROUP));
        } else {
            assert!(of_type(&mentions, EntityType::Person).is_empty());
        }
    }
}

#[test]
fn ext_012_xref_ledger_keeps_each_row_and_sets_account_attributes() {
    let blocks = [
        (table(), ""),
        (cell(0, 0), "账号"),
        (cell(0, 1), "所在主机或系统"),
        (cell(0, 2), "账号类型"),
        (cell(0, 3), "用途"),
        (cell(0, 4), "使用方"),
        (cell(1, 0), "demo_dba"),
        (cell(1, 1), " 示例库 "),
        (cell(1, 2), "ＤＢＡ 账号"),
        (cell(1, 3), " 每日对账 "),
        (cell(1, 4), "示例终端"),
        (cell(2, 0), "demo_reader"),
        (cell(2, 1), ""),
        (cell(2, 2), "只读账号"),
        (cell(2, 3), "校对"),
        (cell(2, 4), "示例终端"),
    ];
    let mentions = extract(strict_builtin_rules(), &blocks);
    let account = get(&mentions, "block_6", EntityType::Account);
    let description = account.description.as_ref().expect("台账描述");
    let target = description.target.as_ref().expect("目标名");
    assert!(target.text == "示例库" && target.part.block_id == "block_7");
    assert_eq!(target.part.span, Span { start: 1, end: 10 });
    assert!(
        description
            .purpose
            .as_ref()
            .is_some_and(|slot| slot.text == "每日对账")
    );
    assert!(
        description
            .class
            .as_ref()
            .is_some_and(|(class, _)| class.as_str() == "db_admin")
    );
    assert!(
        account
            .attributes
            .iter()
            .any(|a| a.name == "privileged" && a.value == "true")
    );
    assert!(
        account
            .attributes
            .iter()
            .any(|a| a.name == "account_kind" && a.value == "database")
    );
    let reader = get(&mentions, "block_11", EntityType::Account);
    let description = reader.description.as_ref().expect("只有用途的描述");
    assert!(description.target.is_none() && description.class.is_none());
    assert!(
        description
            .purpose
            .as_ref()
            .is_some_and(|slot| slot.text == "校对")
    );
    assert!(
        mentions
            .iter()
            .all(|m| m.entity_type == EntityType::Account || m.description.is_none())
    );
}

#[test]
fn ext_001_xref_disclosure_binds_only_declared_slots_of_the_same_match() {
    let mentions = extract(
        strict_builtin_rules(),
        &[(
            BlockKind::Paragraph,
            "示例库上给“校对业务”用的数据库应用账号口令改为 Dummy#42，另一账号口令改为 Demo#765。",
        )],
    );
    let first = mentions
        .iter()
        .find(|m| m.raw == "Dummy#42")
        .expect("披露口令");
    let description = first.description.as_ref().expect("正文描述");
    assert!(
        description
            .target
            .as_ref()
            .is_some_and(|slot| slot.text == "示例库")
    );
    assert!(
        description
            .class
            .as_ref()
            .is_some_and(|(class, _)| class.as_str() == "db_application")
    );
    assert!(
        description
            .purpose
            .as_ref()
            .is_some_and(|slot| slot.text == "校对业务")
    );
    let second = mentions
        .iter()
        .find(|m| m.raw == "Demo#765")
        .expect("后一条口令");
    assert!(second.description.is_none());
}

#[test]
fn ext_012_xref_ledger_does_not_describe_a_record_with_two_accounts() {
    let mentions = extract(
        strict_builtin_rules(),
        &[
            (table(), ""),
            (cell(0, 0), "账号"),
            (cell(0, 1), "登录账号"),
            (cell(0, 2), "所在系统"),
            (cell(0, 3), "账号类型"),
            (cell(1, 0), "reader_one"),
            (cell(1, 1), "reader_two"),
            (cell(1, 2), "示例库"),
            (cell(1, 3), "数据库管理员账号"),
        ],
    );
    for id in ["block_5", "block_6"] {
        let account = get(&mentions, id, EntityType::Account);
        assert!(account.description.is_none());
        assert!(account.attributes.iter().all(|a| a.name != "privileged"));
    }
}

#[test]
fn ext_012_account_binding_respects_configuration_records_and_table_rows() {
    use clairmap_contracts::ir::{FieldPathSegment, FieldRecord, FieldRecordKind, FieldStructure};
    let rules = strict_builtin_rules();
    let mut session = rules.begin(doc(), BUDGET);
    for (seq, (record, key, text)) in [
        (1, "hostname", "primary-01"),
        (1, "db_username", "demo_writer"),
        (1, "db_password", "Synthetic#23"),
        (2, "hostname", "secondary-02"),
        (2, "db_username", "demo_reader"),
        (2, "db_password", "Synthetic#42"),
    ]
    .into_iter()
    .enumerate()
    {
        session
            .feed(&BlockInput {
                seq: seq as u32,
                block_id: &format!("config_{seq}"),
                parent_seq: None,
                kind: &BlockKind::KeyValue { key: key.into() },
                text,
                locator: &Locator {
                    structure: Some(FieldStructure {
                        version: 1,
                        label: None,
                        record: FieldRecord {
                            kind: FieldRecordKind::Object,
                            start: record,
                        },
                        path: vec![FieldPathSegment::Key { name: key.into() }],
                    }),
                    ..Locator::default()
                },
                hidden: None,
                origin: TextOrigin::Native,
                confidence: None,
            })
            .expect("配置块");
    }
    let config = session.finish().expect("配置记录").mentions;
    let table = extract(
        rules,
        &[
            (table(), ""),
            (cell(0, 0), "主机名"),
            (cell(0, 1), "对应账户"),
            (cell(0, 2), "口令"),
            (cell(1, 0), "primary-01"),
            (cell(1, 1), "demo_writer"),
            (cell(1, 2), "Synthetic#23"),
            (cell(2, 0), "secondary-02"),
            (cell(2, 1), "demo_reader"),
            (cell(2, 2), "Synthetic#42"),
        ],
    );
    let prose = extract(
        rules,
        &[(
            BlockKind::Paragraph,
            "primary-01 的账号：demo_writer 口令改为 Synthetic#23，secondary-02 的账户 demo_reader 口令改成了 Synthetic#42",
        )],
    );
    for mentions in [config, table, prose] {
        let group = |value| {
            let mention = mentions
                .iter()
                .find(|m| m.raw == value)
                .expect("该值有提及");
            mention
                .attributes
                .iter()
                .find(|a| a.name == RECORD_GROUP)
                .expect("有明确分组")
                .value
                .as_str()
        };
        assert!(group("primary-01") == group("demo_writer"));
        assert!(group("demo_writer") == group("Synthetic#23"));
        assert!(group("secondary-02") == group("demo_reader"));
        assert!(group("demo_reader") == group("Synthetic#42"));
        assert!(group("demo_writer") != group("demo_reader"));
    }
}

#[test]
fn ext_008_account_counts_are_not_account_values() {
    for text in [
        "特权账号 156 条",
        "账号：156 条",
        "账号：156条，等候复核",
        "账号：156 个（含停用）",
        "账号：156 项 (本月)",
        "账号：156 条。下一部分",
        "账号：156 条  需复核",
        "「账号：156 条」已复核",
    ] {
        let hits = extract(strict_builtin_rules(), &[paragraph(text)]);
        assert!(
            !hits
                .iter()
                .any(|hit| hit.entity_type == EntityType::Account),
            "{text}"
        );
    }
    for (text, account) in [
        ("账号：156", "156"),
        ("使用账号：156，等候复核", "156"),
        ("账号：156 条目下继续核对", "156"),
        ("账号：156 个人使用", "156"),
        ("账号：156X 条", "156X"),
        ("账号：156　名：小明", "156"),
        ("账号：156 条:小明", "156"),
        ("账号：156 个 = 小明", "156"),
        ("账号：156 项　＝小明", "156"),
    ] {
        let hits = extract(strict_builtin_rules(), &[paragraph(text)]);
        assert!(
            hits.iter()
                .any(|hit| hit.entity_type == EntityType::Account && hit.raw == account),
            "{text}"
        );
    }
}

#[test]
fn ext_008_password_table_notes_are_retained_as_examples() {
    let rs = strict_builtin_rules();
    let ledger = |header, password| {
        extract(
            rs,
            &[
                (table(), ""),
                (cell(0, 0), "账号"),
                (cell(0, 1), header),
                (cell(1, 0), "admin"),
                (cell(1, 1), password),
            ],
        )
    };
    let masked = ledger("密码", "******");
    let masked_account = get(&masked, "block_3", EntityType::Account);
    for note in [
        "见密码本",
        "无",
        "-",
        "（IT托管）",
        "见工单INC20260912",
        "已交给IT2组",
        "见密码.xlsx",
    ] {
        let hits = ledger("密码", note);
        let secret = get(&hits, "block_4", EntityType::Credential);
        assert!(secret.example, "{note}");
        assert!(secret.confidence <= 0.3, "{note}");
        assert_eq!(secret.raw, note);
        let account = get(&hits, "block_3", EntityType::Account);
        assert_eq!(account.confidence, masked_account.confidence, "{note}");
        assert_eq!(account.normalized, masked_account.normalized, "{note}");
        if note == "见密码.xlsx" {
            assert!(crate::engine::support::removed_password_note_scope(
                &account.attributes
            ));
        }
    }
    for text in ["密码：无", "密码：见密码本"] {
        let hits = extract(rs, &[paragraph(text)]);
        assert!(
            !hits
                .iter()
                .any(|hit| hit.entity_type == EntityType::Credential),
            "{text}"
        );
    }
}

#[test]
fn ext_008_password_notes_count_as_masks_in_column_consistency() {
    let rs = strict_builtin_rules();
    let column_consistency = |value| {
        let hits = extract(
            rs,
            &[
                (table(), ""),
                (cell(0, 0), "账号"),
                (cell(0, 1), "密码"),
                (cell(1, 0), "root"),
                (cell(1, 1), value),
                (cell(2, 0), "admin"),
                (cell(2, 1), "见密码本"),
                (cell(3, 0), "operator"),
                (cell(3, 1), "Demo#RQ27e"),
                (cell(4, 0), "demo_ops"),
                (cell(4, 1), "无"),
            ],
        );
        let secret = get(&hits, "block_8", EntityType::Credential);
        assert!(!secret.example);
        crate::engine::confidence::read(&secret.attributes)
            .unwrap()
            .contributions
            .into_iter()
            .find(|part| {
                part.signal == clairmap_contracts::extract_cmd::ConfidenceSignal::ColumnConsistency
            })
            .unwrap()
            .delta
    };
    let masked = column_consistency("******");
    assert!((masked - (-0.4)).abs() < 1e-6);
    assert_eq!(column_consistency("见工单INC20260912"), masked);
    assert!(column_consistency("Demo#Yv28t") > masked);
}

#[test]
fn ext_006_account_scope_can_use_the_address_after_the_account() {
    let hits = extract(
        strict_builtin_rules(),
        &[paragraph(
            "维护登录 账号 fixture_maint 来源 192.0.2.18 认证成功",
        )],
    );
    let account = get(&hits, "block_0", EntityType::Account);
    assert_eq!(
        account.normalized.as_deref(),
        Some("fixture_maint@192.0.2.18")
    );
}
