//! 固定种子的合成运维句子与值。模板按场景组合，值与标签独立抽样。

use std::collections::BTreeSet;

use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::EntityType;

use super::{InputBlock, LEGACY, RULES, run};

const RELEASE_NAMES: &[&str] = &[
    "REDIS_PASS",
    "db-pass",
    "redisPassword",
    "redisPass",
    "dbPasswd",
    "cachePwd",
    "mysqlRootPassword",
    "apiSecret",
    "authToken",
    "PGPASSWORD",
    "SSHPASS",
    "MYSQLPASSWORD",
    "RSYNCPASSWORD",
];

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as usize % n
    }

    fn pick<'a, T>(&mut self, values: &'a [T]) -> &'a T {
        &values[self.below(values.len())]
    }
}

fn input<'a>(layout: usize, text: &'a str) -> InputBlock<'a> {
    match layout {
        0 => InputBlock::paragraph("body", text),
        1 => InputBlock::cell("body", 1, 0, text, 0),
        2 | 3 => InputBlock::paragraph("body", text).kind(BlockKind::Code {
            language: Some(if layout == 2 { "text" } else { "cfg" }.into()),
        }),
        _ => InputBlock::paragraph("body", text).kind(BlockKind::TextLine),
    }
}

#[test]
fn ext_008_random_non_credentials() {
    const ACTION: &[&str] = &[
        "read", "list", "inspect", "describe", "show", "lookup", "report",
    ];
    const LABEL: &[&str] = &["password", "passwd", "pwd", "secret", "token", "pw"];
    const HOST: &[&str] = &["cache", "gateway", "billing", "node", "sync", "relay"];
    const DOMAIN: &[&str] = &[
        "east.example.invalid",
        "lab.local",
        "test.internal",
        "sub.test.lan",
    ];
    const CMD: &[&str] = &["kubectl", "docker", "oc", "helm"];
    const ALGORITHM: &[&str] = &["SHA", "SHA2", "SHA3", "AES", "Scrypt", "Bcrypt", "MD5"];
    const TICKET: &[&str] = &["INC", "REQ", "BUG", "TASK", "TICKET", "ISSUE", "CVE"];
    let mut random = Random(0x45a8_c1fe_82b0_148f);
    let mut samples = BTreeSet::new();
    let mut templates = BTreeSet::new();
    let mut failures = Vec::new();
    for i in 0..20_000 {
        let action = random.below(ACTION.len());
        let label = random.below(LABEL.len());
        let layout = random.below(5);
        let host = random.pick(HOST);
        let region = random.pick(DOMAIN);
        let tool = random.pick(CMD);
        let algorithm = random.pick(ALGORITHM);
        let ticket = random.pick(TICKET);
        let serial = random.below(900_000) + 100_000;
        let hour = random.below(24);
        let minute = random.below(60);
        let alias = LABEL[label];
        let verb = ACTION[action];
        let variant = random.below(3);
        let join = ["-", "_", "."][variant];
        let family = i % 14;
        let template = match family {
            0 | 2 => (family, action, label, variant),
            1 | 4 | 7 | 8 | 10 | 11 | 12 => (family, action, label, 0),
            3 => (
                family,
                action,
                CMD.iter().position(|candidate| candidate == tool).unwrap(),
                0,
            ),
            5 | 6 | 9 => (family, action, 0, 0),
            _ => (family, 0, label, 0),
        };
        templates.insert(template);
        let text = match family {
            0 => format!("{verb} {alias} {host}{join}{serial}.{region}"),
            1 => format!("{verb} {alias} {ticket}-{serial}"),
            2 => format!(
                "{verb} {alias} {algorithm}{join}{}",
                [128, 192, 256, 1024][serial % 4]
            ),
            3 => format!("{tool} {verb} --namespace {host} secret {host}-{serial}"),
            4 => format!("{verb} {alias} v{}.{}.{serial}", serial % 19, minute),
            5 => format!("{hour:02}:{minute:02} status=bad_password count={serial} action={verb}"),
            6 => format!(
                "{hour:02}:{minute:02} RESET_PASSWORD operator={host}{serial} action={verb}"
            ),
            7 => format!("{verb} {alias} hxxps://{host}{serial}.{region}/info"),
            8 => format!("{verb} {alias} {host}{serial}.conf"),
            9 => format!("reset password {host}{serial} {verb}"),
            10 => format!(
                "{verb} {alias} 20{:02}-{:02}-{:02}",
                serial % 30,
                minute % 12 + 1,
                hour + 1
            ),
            11 => format!("{verb} {alias} 192.0.2.{}", serial % 254 + 1),
            12 => format!("{verb} {alias} {serial}mins"),
            _ => format!("launch --{alias} Q{serial}+"),
        };
        samples.insert(text.clone());
        let head = input(layout, &text);
        let blocks = if family == 13 {
            let end = text.len() as u32;
            let tail = InputBlock::paragraph("suffix", "Next6F")
                .kind(head.kind.clone())
                .source_span(end, end + 6);
            let mut tail = tail;
            tail.parent = head.parent;
            vec![head.source_span(0, end), tail]
        } else {
            vec![head]
        };
        let old = run(&LEGACY, &blocks);
        let new = run(&RULES, &blocks);
        assert!(old.mentions == new.mentions, "{text}");
        let hits: Vec<_> = new
            .mentions
            .into_iter()
            .filter(|hit| hit.entity_type == EntityType::Credential)
            .collect();
        if !hits.is_empty() && failures.len() < 30 {
            failures.push((
                text,
                hits.into_iter().map(|hit| hit.raw).collect::<Vec<_>>(),
            ));
        }
    }
    println!(
        "20,000 rows, {} unique, {} templates",
        samples.len(),
        templates.len()
    );
    assert!(samples.len() >= 19_000 && templates.len() >= 200);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn ext_008_random_named_release_non_credentials() {
    let mut random = Random(0xf62b_8091_ca64_787d);
    let mut samples = BTreeSet::new();
    for i in 0..20_000 {
        let name = random.pick(RELEASE_NAMES);
        let suffix = random.below(900_000) + 100_000;
        let value = match i % 5 {
            0 => format!("/srv/secret/{suffix}"),
            1 => format!("${{ENV_{suffix}}}"),
            2 => format!("ticket INC-{suffix}"),
            3 => format!("v1.4.{suffix}"),
            _ => format!("'{suffix}ms'"),
        };
        let text = format!("- name: {name} # 当前配置\n  value: {value} # 参考");
        let block = input(random.below(5), &text);
        let old = run(&LEGACY, std::slice::from_ref(&block));
        let new = run(&RULES, &[block]);
        assert!(old.mentions == new.mentions, "{text}");
        assert!(
            new.mentions
                .iter()
                .all(|hit| hit.entity_type != EntityType::Credential),
            "{text}"
        );
        samples.insert(text);
    }
    assert!(samples.len() >= 19_000);
    println!("20,000 named non-credentials, {} unique", samples.len());
}

#[test]
fn ext_008_random_chinese_and_named_non_credentials() {
    let mut random = Random(0xc352_9c42_02d5_f1a9);
    for _ in 0..300 {
        let id = random.below(900_000) + 100_000;
        let year = 2020 + random.below(20);
        let day = 1 + random.below(28);
        let chinese = [
            format!("服务恢复前，口令先改成‘一人一号’，通知第{id}组"),
            format!("口令改为 {year} 年 2 月 {day} 日启用"),
            format!("账号口令是值班组 / 支援组分别保管，第{id}批"),
            format!("口令先改成 `~ops{id}/vault`，等管理员到场"),
        ];
        let named = [
            format!("- name: DB_PASSWORD\n  value: \"~/vault{id}\""),
            format!("key: mail.password\nvalue: '%DB_PASS{id}%'"),
            format!("name: DB_PASSWORD\nvalue:   # 第{id}组使用密钥柜"),
            format!("name: DB_PASSWORD\nvalueFrom: env\nname: WORK_ORDER\nvalue: Req{id}"),
        ];
        for text in [random.pick(&chinese), random.pick(&named)] {
            let blocks = [input(random.below(5), text)];
            let old = run(&LEGACY, &blocks);
            let new = run(&RULES, &blocks);
            assert!(old.mentions == new.mentions, "{text}");
            assert!(
                new.mentions
                    .iter()
                    .all(|m| m.entity_type != EntityType::Credential),
                "{text}"
            );
        }
    }
}

fn value(random: &mut Random, i: usize) -> String {
    const LETTER: &[u8] = b"ADEFHJKMNPRSTUVWYZabdefghijkmnpqrstuvwyz";
    const DIGIT: &[u8] = b"0123456789";
    const SYMBOL: &[u8] = b"!%@+~^#*_-";
    const EDGE_SYMBOL: &[u8] = b"!%@+~^#*_";
    let length = 6 + i % 25;
    let mut bytes = Vec::with_capacity(length);
    bytes.push(*random.pick(LETTER));
    bytes.push(*random.pick(DIGIT));
    bytes.push(*random.pick(SYMBOL));
    for n in 3..length {
        let alphabet = if n % 3 == 0 {
            SYMBOL
        } else {
            *random.pick(&[LETTER, DIGIT])
        };
        bytes.push(*random.pick(alphabet));
    }
    for k in (1..bytes.len()).rev() {
        bytes.swap(k, random.below(k + 1));
    }
    // 连字符可以在值里出现；避免把样例拼成命令长选项。
    if bytes.starts_with(b"--") {
        bytes[0] = *random.pick(EDGE_SYMBOL);
    }
    // 三连星号属于显式遮盖，正例使用有间隔的星号。
    for at in 2..bytes.len() {
        if &bytes[at - 2..=at] == b"***" {
            bytes[at] = b'+';
        }
    }
    String::from_utf8(bytes).unwrap()
}

#[test]
fn ext_008_random_credentials_keep_the_exact_span() {
    let mut random = Random(0xe384_6fb9_708c_a25d);
    let mut failures = Vec::new();
    let mut symbol_placements = [0; 3];
    let mut bare = 0;
    let mut named = 0;
    for i in 0..2_000 {
        let generated = value(&mut random, i);
        let first = if i.is_multiple_of(32) {
            let name = ["Shanghai", "Shadow", "Caesar"][i / 32 % 3];
            format!("{name}{}", 2000 + i)
        } else {
            generated
        };
        symbol_placements[0] += usize::from(first.as_bytes()[0].is_ascii_punctuation());
        symbol_placements[1] +=
            usize::from(first.as_bytes()[first.len() - 1].is_ascii_punctuation());
        symbol_placements[2] += usize::from(
            first.as_bytes()[1..first.len() - 1]
                .iter()
                .filter(|b| b.is_ascii_punctuation())
                .count()
                >= 2,
        );
        let second = value(&mut random, i + 11);
        let expected;
        let text;
        let unquoted = i % 16 < 8 && first.as_bytes()[0].is_ascii_alphanumeric();
        let formatted = if unquoted {
            first.clone()
        } else {
            format!("`{first}`")
        };
        let blocks = match i % 8 {
            0 => {
                text = if i / 8 % 5 == 3 {
                    format!(r#"local-user labops{i} password plaintext "{first}""#)
                } else {
                    bare += usize::from(unquoted);
                    format!("launch --password {formatted} --dry")
                };
                expected = vec![first.as_str()];
                vec![input(i / 8 % 5, &text)]
            }
            1 => {
                bare += usize::from(unquoted);
                text = format!("口令先改成 {formatted}，稍后核对");
                expected = vec![first.as_str()];
                vec![input(i / 8 % 5, &text)]
            }
            2 => {
                text = format!("账号口令是 qa{} / `{first}`", i + 201);
                expected = vec![first.as_str()];
                vec![input(i / 8 % 5, &text)]
            }
            3 => {
                bare += usize::from(unquoted);
                let name = RELEASE_NAMES[i / 8 % RELEASE_NAMES.len()];
                text = if unquoted {
                    format!("name: {name}\nvalue: {first}")
                } else {
                    format!("name: {name}\nvalue: '{first}'")
                };
                expected = vec![first.as_str()];
                vec![input(i / 8 % 5, &text)]
            }
            4 => {
                text = format!("INFO item=APP_PASSWORD value=\"{first}\" status=updated");
                expected = vec![first.as_str()];
                vec![input(i / 8 % 5, &text)]
            }
            5 => {
                text = format!("`{first}`");
                expected = vec![first.as_str()];
                let mut head = input(0, "默认口令：");
                head.locator.line_start = Some(1);
                let mut tail = InputBlock::paragraph("value", &text);
                tail.locator.line_start = Some(3);
                vec![head, tail]
            }
            6 => {
                text = format!(
                    "user qa{} password `{first}` user qa{} password `{second}`",
                    i + 201,
                    i + 202
                );
                expected = vec![first.as_str(), second.as_str()];
                vec![input(i / 8 % 5, &text)]
            }
            _ => {
                text = format!("name: APP_PASSWORD\nvalue: '{first}'");
                expected = vec![first.as_str()];
                let mut head = InputBlock::key_value("body", "env[1].name", "APP_PASSWORD");
                head.locator.line_start = Some(1);
                let mut tail = InputBlock::key_value("value", "env[1].value", &first);
                tail.locator.line_start = Some(2);
                if matches!(first.as_bytes()[0], b'*' | b'!') {
                    // 源文本的 YAML 标签及别名写法须用有引号的文本例子。
                    vec![input(i / 8 % 5, &text)]
                } else {
                    vec![head, tail]
                }
            }
        };
        let old = run(&LEGACY, &blocks);
        let new = run(&RULES, &blocks);
        assert!(
            old.mentions.iter().all(|hit| new.mentions.contains(hit)),
            "{text}"
        );
        if !matches!(i % 8, 3 | 4 | 7) {
            assert!(new.mentions == old.mentions, "{text}");
            continue;
        }
        named += 1;
        let hits: Vec<_> = new
            .mentions
            .into_iter()
            .filter(|hit| hit.entity_type == EntityType::Credential)
            .collect();
        let seen = hits.iter().map(|hit| hit.raw.as_str()).collect::<Vec<_>>();
        if (seen != expected
            || hits.iter().any(|hit| {
                blocks
                    .iter()
                    .find(|block| block.id == hit.block_id)
                    .and_then(|block| {
                        block
                            .text
                            .get(hit.span.start as usize..hit.span.end as usize)
                    })
                    != Some(hit.raw.as_str())
            }))
            && failures.len() < 30
        {
            failures.push((
                text,
                expected.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                hits.into_iter().map(|hit| hit.raw).collect::<Vec<_>>(),
            ));
        }
    }
    println!("2,000 rows, {named} named values, symbol placements {symbol_placements:?}");
    println!("{bare} bare rows in the shared fixture");
    assert!(bare > 0);
    assert_eq!(named, 750);
    assert!(symbol_placements.into_iter().all(|n| n > 0));
    assert!(failures.is_empty(), "{failures:#?}");
}
