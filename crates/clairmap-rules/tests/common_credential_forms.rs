//! 常用口令写法的值、区间与旧规则优先级。所有值均为虚构样例。

mod common;
#[path = "common_credential_forms/randomized.rs"]
mod randomized;

use std::collections::BTreeSet;
use std::sync::LazyLock;

use clairmap_contracts::ontology::EntityType;
use clairmap_rules::builtin;
use clairmap_rules::engine::{CandidateMention, Ruleset};
use clairmap_rules::pack::{LoadLimits, PackOrigin, parse_pack};

use common::{InputBlock, compile_with, dictionary, run};

fn rules(disabled: &BTreeSet<String>) -> Ruleset {
    let packs: Vec<_> = builtin::packs()
        .iter()
        .map(|(_, text)| {
            (
                parse_pack(text, &LoadLimits::BUILTIN).unwrap(),
                PackOrigin::Builtin,
            )
        })
        .collect();
    let dictionaries = builtin::dictionaries()
        .iter()
        .map(|(_, text)| dictionary(text))
        .collect();
    let (rules, report) = compile_with(&packs, disabled, dictionaries);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    rules
}

static RULES: LazyLock<Ruleset> = LazyLock::new(|| rules(&BTreeSet::new()));
static LEGACY: LazyLock<Ruleset> = LazyLock::new(|| {
    rules(
        &["password-space", "password-phrasing-cn", "named-credential"]
            .map(|name| format!("clairmap.credential/cred.{name}"))
            .into_iter()
            .collect(),
    )
});

fn mentions(blocks: &[InputBlock<'_>], kind: EntityType) -> Vec<CandidateMention> {
    run(&RULES, blocks)
        .mentions
        .into_iter()
        .filter(|m| m.entity_type == kind)
        .collect()
}

fn exact(text: &str, expected: &str, subtype: &str) {
    let hits = mentions(
        &[InputBlock::paragraph("block", text)],
        EntityType::Credential,
    );
    assert_eq!(hits.len(), 1, "{text}");
    let hit = &hits[0];
    assert_eq!(hit.raw, expected, "{text}");
    assert_eq!(hit.normalized.as_deref(), Some(expected), "{text}");
    assert_eq!(
        &text[hit.span.start as usize..hit.span.end as usize],
        expected
    );
    assert!(
        hit.attributes
            .iter()
            .any(|a| a.name == "credential_kind" && a.value == subtype)
    );
}

#[test]
fn ext_008_named_credential_requires_the_adjacent_value() {
    exact(
        "- name: DB_PASSWORD\n  value: Qt76!Aw # 虚构样例",
        "Qt76!Aw",
        "password",
    );
    exact(
        "key: 'mail.password' # 教学\nvalue: '586243'",
        "586243",
        "password",
    );
    exact(
        "INFO item=APP_PASSWORD value=\"Qt76!Aw\" feature=demo",
        "Qt76!Aw",
        "password",
    );
    exact(
        "name: APP_TOKEN\nvalue: 1c6f809e2a734db5",
        "1c6f809e2a734db5",
        "token",
    );
    for text in [
        "env:\n- name: DB_PASSWORD\n  valueFrom: env\n- name: SIGNER\n  value: Qt76!Aw",
        "- name: DB_PASSWORD\n  channel: local\n  value: Qt76!Aw",
        "- name: PASSWORD_ENCODER\n  value: Qt76!Aw",
        "- name: password\n  value: Qt76!Aw",
        "- name: DB_PASSWORD\n  value: ${DB_PASSWORD}",
        "- name: DB_PASSWORD\n  value: null",
        "- name: DB_PASSWORD\n  value: 12345",
        "- name: DB_PASSWORD\n  value: \"Qt76****\"",
    ] {
        assert!(
            mentions(
                &[InputBlock::paragraph("block", text)],
                EntityType::Credential
            )
            .is_empty(),
            "{text}"
        );
    }
}

#[test]
fn ext_008_named_credential_uses_config_blocks_without_reparse() {
    let mut key = InputBlock::key_value("name", "spec.env[3].name", "DB_PASSWORD");
    key.locator.line_start = Some(3);
    let mut value = InputBlock::key_value("value", "spec.env[3].value", "Qt76!Aw");
    value.locator.line_start = Some(4);
    let hits = mentions(&[key.clone(), value.clone()], EntityType::Credential);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].block_id, "value");
    assert_eq!(hits[0].raw, "Qt76!Aw");
    assert_eq!(hits[0].span.start, 0);
    assert!(clairmap_rules::engine::support::record_role(&hits[0].attributes).is_some());
    let mut comment = InputBlock::paragraph("comment", "# 配置注释");
    comment.locator.line_start = Some(3);
    assert_eq!(
        mentions(
            &[key.clone(), comment, value.clone()],
            EntityType::Credential
        )
        .len(),
        1
    );
    value.kind = clairmap_contracts::ir::BlockKind::KeyValue {
        key: "spec.env[4].value".into(),
    };
    assert!(mentions(&[key, value], EntityType::Credential).is_empty());
}

#[test]
fn ext_008_named_credential_ignores_empty_value_with_a_comment() {
    for text in [
        "name: APP_PASSWORD\nvalue: #Rotate26",
        "key: APP_PASSWORD\nvalue:   #Rotate26",
        "name: APP_PASSWORD\nvalue:   # Rotate26",
    ] {
        assert!(
            mentions(
                &[InputBlock::paragraph("block", text)],
                EntityType::Credential
            )
            .is_empty(),
            "{text}"
        );
    }
    exact(
        "name: APP_PASSWORD\nvalue: '#Rotate26'",
        "#Rotate26",
        "password",
    );
}

#[test]
fn ext_008_common_forms_do_not_accept_same_line_block_tail_fragments() {
    for (prefix, suffix) in [
        ("launch --password Si8n+Ba", "+Root --dry"),
        ("口令先改成 Si8n+Ba", "+Root 再核对"),
        ("name: APP_PASSWORD\nvalue: Si8n+Ba", "+Root"),
    ] {
        let mut first = InputBlock::paragraph("before", prefix).source_span(0, prefix.len() as u32);
        first.locator.line_start = Some(1);
        first.locator.line_end = Some(prefix.lines().count() as u32);
        let mut second = InputBlock::paragraph("after", suffix)
            .source_span(prefix.len() as u32, (prefix.len() + suffix.len()) as u32);
        second.locator.line_start = first.locator.line_end;
        assert!(
            mentions(&[first, second], EntityType::Credential).is_empty(),
            "{prefix}"
        );
    }
}

// 单独运行，进程的 CPU 时间不会计入同机其他开发线的编译。
#[cfg(target_os = "linux")]
const NON_CREDENTIAL_VALUES: [&str; 8] = [
    "~/vault2028",
    "~ops01/key",
    r"~ops01\key",
    "%DB_PASS2%",
    "SCRAM-SHA-256",
    "SHA-512/256",
    "PBKDF2-HMAC-SHA256",
    "AES_256.GCM+128",
];

fn assert_no_credential(text: &str) {
    assert!(
        mentions(
            &[InputBlock::paragraph("block", text)],
            EntityType::Credential
        )
        .is_empty(),
        "{text}"
    );
}

#[test]
fn ext_008_final_named_rejects_path_variable_and_algorithm_values() {
    for value in NON_CREDENTIAL_VALUES {
        assert_no_credential(&format!("- name: DB_PASSWORD\n  value: \"{value}\""));
    }
}

fn exact_old(text: &str) {
    let blocks = [InputBlock::paragraph("block", text)];
    let old = run(&LEGACY, &blocks);
    let new = run(&RULES, &blocks);
    assert!(
        new.mentions == old.mentions,
        "旧提及 {}，新版 {}，输入 {text}",
        old.mentions.len(),
        new.mentions.len()
    );
}

#[test]
fn ext_008_reviewed_old_fields_are_unchanged() {
    for text in [
        "username ops01 secret simple privilege 15",
        "Run `username ops01 password simple `.",
        "账号 ops01：账号密码是 Birch82/Sea941+",
        "账号 ops01，地址 10.2.8.51，账号密码是 Birch82/Sea941+",
        "enable password plaintext Birch82+",
        "password plaintext Birch82+",
        "账号口令是 ops01 / Birch82+",
        "主机 acctdb51；地址 10.2.8.51；账号 ops01 口令先改成 Qm7x!29",
        "账号 ops01 密码是 Qm74!sg，接口 token 4f18e29ac73b6085",
        "账号 ops01 已停用，接口 token 4f18e29ac73b6085",
        "`local-user ops password plaintext \"Birch82+\"`",
        "Run `enable password cleartext Birch82+`.",
        "账号口令是 ops01 / vC4k=8Q!",
        "账号口令是 \"ops01\" / \"Kq83!dm\"",
        "账号口令是 CORP\\ops01 / Kq83!dm",
        "账号口令一直是 ops01 / Kq83!dm",
    ] {
        exact_old(text);
    }
}

#[test]
fn ext_008_named_candidates_leave_room_for_later_existing_mentions() {
    let blocks = [
        InputBlock::paragraph("intro", "name: DB_PASSWORD\nvalue: Haz87!el"),
        InputBlock::paragraph("closing", "password: Mar47!sh"),
    ];
    let budget = clairmap_rules::engine::Budget {
        deadline: None,
        max_mentions: 1,
    };
    let old = common::run_budget(&LEGACY, &blocks, budget);
    let new = common::run_budget(&RULES, &blocks, budget);
    assert_eq!(old.mentions.len(), 1);
    assert!(new.mentions == old.mentions);
    assert_eq!(new.truncated, old.truncated);
}

#[test]
fn ext_008_markers_and_slash_pairs_do_not_add_mentions() {
    let mut seed = 0x3187_b89d_78c2_276e_u64;
    let mut pick = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as usize % n
    };
    let blanks = [" ", "  ", "\t"];
    let quotes = [("", ""), ("\"", "\""), ("'", "'"), ("`", "`")];
    let endings = ["", ".", ",", "，", "；"];
    for i in 0..2000 {
        let gap = blanks[pick(blanks.len())];
        let suffix = endings[pick(endings.len())];
        let (left, right) = quotes[pick(quotes.len())];
        let value = format!("Cedar{i:04}K!");
        let text = if i % 2 == 0 {
            let label = ["password", "secret"][pick(2)];
            let marker = ["plaintext", "simple", "cleartext", "0"][pick(4)];
            let command = ["username qaoperator", "enable"][pick(2)];
            format!("{command}{gap}{label}{gap}{marker}{gap}{left}{value}{right}{suffix}")
        } else {
            let label = ["账号口令是", "账号密码：", "账号 ops01：账号密码是"][pick(3)];
            let slash = ["/", "／"][pick(2)];
            format!("{label}{gap}{left}ops01{right}{gap}{slash}{gap}{left}{value}{right}{suffix}")
        };
        exact_old(&text);
    }
}
