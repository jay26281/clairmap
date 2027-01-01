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
fn ext_008_named_release_aliases() {
    for name in [
        "REDIS_PASS",
        "db-pass",
        "redisPassword",
        "redisPass",
        "dbPasswd",
        "cachePwd",
        "mysqlRootPassword",
        "apiSecret",
        "PGPASSWORD",
        "SSHPASS",
        "MYSQLPASSWORD",
        "RSYNCPASSWORD",
    ] {
        exact(
            &format!("name: {name}\nvalue: Qt76!Aw"),
            "Qt76!Aw",
            "password",
        );
    }
    exact("name: authToken\nvalue: Qt76!Aw", "Qt76!Aw", "token");
    for (name, value) in [
        ("MAX_LOGIN_PASS", "5"),
        ("TEST_PASS", "120"),
        ("REDIS_PASS", "ABCDEFG"),
        ("REDIS_PASS", "586243"),
        ("SSHPASS", "586243"),
        ("BYPASS", "Qt76!Aw"),
        ("FIRST_PASS", "Qt76!Aw"),
        ("firstPass", "Qt76!Aw"),
        ("ONE_PASS_MODE", "Qt76!Aw"),
        ("passwordPolicy", "Qt76!Aw"),
        ("resetPasswordUrl", "Qt76!Aw"),
        ("tokenType", "Qt76!Aw"),
        ("SERVICEPASSWORD", "Qt76!Aw"),
        ("password", "Qt76!Aw"),
        ("PASSWORD", "Qt76!Aw"),
    ] {
        let text = format!("name: {name}\nvalue: {value}");
        assert_no_credential(&text);
    }
    assert_no_credential("INFO item=REDIS_PASS value=\"Qt76!Aw\" feature=demo");
}

#[test]
fn ext_008_named_release_yaml_inline_comments() {
    // YAML worker 把注释正文放在独立段落里，去掉井号，保留源码区间。
    let mut key = InputBlock::key_value("name", "[0].name", "DB_PASSWORD").source_span(8, 19);
    key.locator.line_start = Some(1);
    let mut key_comment = InputBlock::paragraph("name-comment", "库").source_span(24, 27);
    key_comment.locator.line_start = Some(1);
    let mut value = InputBlock::key_value("value", "[0].value", "Qt76!Aw").source_span(37, 44);
    value.locator.line_start = Some(2);
    let mut value_comment = InputBlock::paragraph("value-comment", "值").source_span(47, 50);
    value_comment.locator.line_start = Some(2);

    for blocks in [
        vec![key.clone(), value.clone(), value_comment.clone()],
        vec![key.clone(), key_comment.clone(), value.clone()],
        vec![
            key.clone(),
            key_comment.clone(),
            value.clone(),
            value_comment,
        ],
    ] {
        let hits = mentions(&blocks, EntityType::Credential);
        assert_eq!(hits.len(), 1, "块数 {}", blocks.len());
        assert_eq!(hits[0].block_id, "value");
        assert_eq!(hits[0].raw, "Qt76!Aw");
        assert_eq!(hits[0].normalized.as_deref(), Some("Qt76!Aw"));
        assert_eq!((hits[0].span.start, hits[0].span.end), (0, 7));
    }

    value.locator.line_start = Some(3);
    assert!(mentions(&[key.clone(), value.clone()], EntityType::Credential).is_empty());
    key_comment.locator.line_start = Some(2);
    assert!(mentions(&[key, key_comment, value], EntityType::Credential).is_empty());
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
fn ext_008_named_candidates_report_when_they_do_not_fit() {
    let existing = InputBlock::paragraph("existing", "password: Mar47!sh");
    let first = InputBlock::paragraph("first", "name: DB_PASSWORD\nvalue: Haz87!el");
    let second = InputBlock::paragraph("second", "name: APP_PASSWORD\nvalue: Ced42!ar");
    let budget = |max_mentions| clairmap_rules::engine::Budget {
        deadline: None,
        max_mentions,
    };
    for blocks in [
        [existing.clone(), first.clone()],
        [first.clone(), existing.clone()],
    ] {
        let old = common::run_budget(&LEGACY, &blocks, budget(1));
        let full = common::run_budget(&RULES, &blocks, budget(2));
        let limited = common::run_budget(&RULES, &blocks, budget(1));
        assert_eq!(old.mentions.len(), 1);
        assert!(!old.truncated);
        assert!(full.mentions[..1] == old.mentions);
        assert_eq!(full.mentions[1].raw, "Haz87!el");
        assert!(!full.truncated);
        assert!(limited.mentions == old.mentions);
        assert!(limited.truncated, "旧规则占满时漏报截断");
    }

    let named_only = [first, second];
    let limited = common::run_budget(&RULES, &named_only, budget(1));
    let full = common::run_budget(&RULES, &named_only, budget(2));
    assert_eq!(full.mentions.len(), 2);
    assert!(limited.mentions == full.mentions[..1]);
    assert!(limited.truncated, "相邻名值自己占满时漏报截断");
    assert!(!full.truncated);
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

#[test]
fn ext_008_mixed_password_forms_report_each_occurrence_once() {
    use clairmap_contracts::ir::BlockKind;

    const LEGACY: &str = "clairmap.credential/cred.password-en";
    const BARE: &str = "clairmap.credential/cred.assignment-password-unquoted";
    const NAMED: &str = "clairmap.credential/cred.named-credential";
    let mut seed = 0x91d4_239au32;
    let mut misses = 0;
    let mut duplicates = 0;
    let mut wrong_rule = 0;
    for case in 0..5000 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let value = format!("Mix!{seed:08x}Z");
        let (text, expected_rule) = match seed >> 29 {
            0 => (format!("password={value}"), LEGACY),
            1 => (format!("DB_PASSWORD={value}"), BARE),
            2 => (format!("AUTH_PWD: {value}"), BARE),
            3 => (format!("- name: APP_PASSWORD\n  value: {value}"), NAMED),
            4 => (format!("name: mail.password\nvalue: '{value}'"), NAMED),
            5 => (format!("INFO item=APP_PASSWORD value=\"{value}\""), NAMED),
            6 => (format!("mysql_password: {value}"), BARE),
            _ => (format!("password={value}\nstatus=ready"), LEGACY),
        };
        let mut blocks = vec![InputBlock::paragraph("assignment", &text)];
        // 把口令列里的真实口令、说明与正文赋值混在同一份资料里。
        let cell_value = format!("Row@{case:04}K");
        blocks.extend([
            InputBlock::paragraph("table", "").kind(BlockKind::Table {
                rows: 3,
                columns: 2,
            }),
            InputBlock::cell("account_header", 0, 0, "账号", 1),
            InputBlock::cell("password_header", 0, 1, "密码", 1),
            InputBlock::cell("account_note", 1, 0, "operator", 1),
            InputBlock::cell("note", 1, 1, "见密码本", 1),
            InputBlock::cell("account_real", 2, 0, "operator", 1),
            InputBlock::cell("table_password", 2, 1, &cell_value, 1),
        ]);
        let hits = mentions(&blocks, EntityType::Credential);
        for (block, raw, example) in [
            ("assignment", value.as_str(), false),
            ("note", "见密码本", true),
            ("table_password", cell_value.as_str(), false),
        ] {
            let mut same = hits.iter().filter(|hit| hit.block_id == block);
            if let Some(hit) = same.next() {
                if hit.raw != raw
                    || hit.normalized.as_deref() != Some(raw)
                    || hit.example != example
                {
                    misses += 1;
                }
                if block == "assignment" && hit.rule != expected_rule {
                    wrong_rule += 1;
                }
                if same.next().is_some() {
                    duplicates += 1;
                }
            } else {
                misses += 1;
            }
        }
        if hits.iter().any(|hit| {
            !matches!(
                hit.block_id.as_str(),
                "assignment" | "note" | "table_password"
            )
        }) {
            duplicates += 1;
        }
    }
    assert_eq!((misses, duplicates, wrong_rule), (0, 0, 0));
}

#[test]
fn ext_008_named_fields_yield_to_earlier_password_rules() {
    let value = "Mix!14bd850cZ";
    for (key, rule) in [
        ("password", "clairmap.credential/cred.password-en"),
        (
            "DB_PASSWORD",
            "clairmap.credential/cred.assignment-password-unquoted",
        ),
    ] {
        let text = format!("name: APP_PASSWORD\nvalue: {key}:{value}");
        let hits = mentions(
            &[InputBlock::paragraph("block", &text)],
            EntityType::Credential,
        );
        assert_eq!(hits.len(), 1, "{key}");
        assert_eq!(hits[0].rule, rule, "{key}");
        assert_eq!(hits[0].normalized.as_deref(), Some(value), "{key}");
    }
}
