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
