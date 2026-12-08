//! 技术验证 V6：用户包的最坏情况（ADR-0039 实现回写第 3 节）。五条手工用例，默认不跑，各在一个进程里跑
//! （`VmHWM` 是进程生命期内的峰值，几条放在一个进程里跑时后面的量到的是前面的峰值）：
//!
//! ```sh
//! cargo test -p clairmap-rules --release v6_worst_case_regex_pack -- --ignored --nocapture
//! cargo test -p clairmap-rules --release v6_worst_case_max_sized_patterns -- --ignored --nocapture
//! cargo test -p clairmap-rules --release v6_worst_case_keyword_rule -- --ignored --nocapture
//! cargo test -p clairmap-rules --release v6_worst_case_keyword_dictionary -- --ignored --nocapture
//! cargo test -p clairmap-rules --release v6_worst_case_inflated_programs -- --ignored --nocapture
//! ```
//!
//! 通过标准：加载 < 5 秒、编译内存 < 256 MB。
//!
//! - **规则数到上限**：2,000 条正则规则，每条 8 个样例，正则尽量长（约 1.2 KiB 一条），文件贴近 4 MiB；
//! - **正则大小到上限**：每条正则贴近单条的 4 KiB 上限（字面量分支），规则数按文件 4 MiB 装得下的算（约 900 条）；
//! - **关键词规则到上限**：一条关键词规则 10 万个词条（账号名，建自动机最慢的形态），文件贴近 4 MiB；
//! - **词典到上限**：10 万词条的关键词词典（词典合成的关键词规则走另一条编译路径）；
//! - **编译内存的最坏情况**：嵌套的有界重复让每条正则的编译结果逼近单条的 `size_limit`（1 MiB），源码只有几十字节，
//!   文件大小限制管不住它。先找出还能编译的最大写法，再编译 60 条量峰值（2,000 条按比例推算，免得把测试机的内存吃光）。

mod common;

use std::time::Instant;

use clairmap_contracts::dictionary::Vocabulary;
use clairmap_rules::engine::{Ruleset, RulesetInput};
use clairmap_rules::pack::{LoadLimits, LoadReport, PackOrigin, parse_pack};
use common::{compile_with, dictionary, vocabulary};

/// Linux 的 `/proc/self/status` 里 `VmHWM`（峰值常驻，KiB）；读不到时为 `None`（只量时间）。
fn peak_rss_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// 规则数到上限时每条正则的字面量分支数：2,000 条规则、每条 8 个样例时，文件贴近 4 MiB 的限额。
const ARMS: usize = 62;
/// 正则大小到上限时每条正则的字面量分支数：168 个约 24 字节的分支，正则约 4.0 KiB，贴近 4 KiB 的上限。
const MAX_ARMS: usize = 168;

/// 一个正则包：`rules` 条正则规则，每条的正则由 `arms` 个字面量分支组成，每条 `samples` 正样例与 `samples` 负样例。
fn regex_pack(rules: usize, arms: usize, samples: usize) -> String {
    let mut out = String::with_capacity(4 << 20);
    out.push_str(
        "format_version = 1\nid = \"example.heavy\"\nname = \"heavy\"\nversion = \"1.0.0\"\n",
    );
    for rule in 0..rules {
        let mut pattern = String::from("(?-u:\\b)(?:");
        for arm in 0..arms {
            if arm > 0 {
                pattern.push('|');
            }
            pattern.push_str(&format!("host{rule:04}{arm:04}.example"));
        }
        pattern.push_str(")(?-u:\\b)");
        out.push_str(&format!(
            "[[rules]]\nid = \"r{rule:04}\"\nname = \"r{rule:04}\"\ncategory = \"network\"\nseverity = \"low\"\nproduces = \"domain\"\nconfidence = 0.6\n[rules.matcher]\ntype = \"regex\"\npattern = \"{pattern}\"\n"
        ));
        for sample in 0..samples {
            out.push_str(&format!(
                "[[rules.examples.positive]]\ntext = \"主机 host{rule:04}{sample:04}.example 已登记\"\n"
            ));
            out.push_str(&format!(
                "[[rules.examples.negative]]\ntext = \"交换机 192.0.2.{sample} 的端口已关闭\"\n"
            ));
        }
    }
    out
}

struct Loaded {
    parse_secs: f64,
    compile_secs: f64,
    after_parse_kib: Option<u64>,
    before_kib: Option<u64>,
    after_kib: Option<u64>,
    report: LoadReport,
    text_bytes: usize,
}

/// 解析并编译一个用户包，量各步耗时与峰值常驻。
fn measure(text: &str) -> Loaded {
    let limits = LoadLimits::USER;
    assert!(
        text.len() <= limits.max_pack_bytes,
        "包文件 {} 字节，超过限额 {}",
        text.len(),
        limits.max_pack_bytes
    );
    let before_kib = peak_rss_kib();
    let started = Instant::now();
    let pack = parse_pack(text, &limits).expect("顶到限额的用户包可以解析");
    let parse_secs = started.elapsed().as_secs_f64();
    let after_parse_kib = peak_rss_kib();
    let started = Instant::now();
    let vocabulary: Vocabulary = vocabulary();
    let (ruleset, report): (Ruleset, LoadReport) = clairmap_rules::engine::compile(RulesetInput {
        packs: vec![(pack, PackOrigin::Imported { signed: true })],
        disabled: &std::collections::BTreeSet::new(),
        dictionaries: Vec::new(),
        registry: None,
        vocabulary: &vocabulary,
        limits_user: limits,
    });
    let compile_secs = started.elapsed().as_secs_f64();
    let after_kib = peak_rss_kib();
    assert_ne!(ruleset.fingerprint(), [0u8; 32]);
    Loaded {
        parse_secs,
        compile_secs,
        after_parse_kib,
        before_kib,
        after_kib,
        report,
        text_bytes: text.len(),
    }
}

fn print(label: &str, loaded: &Loaded, compiled_rules: usize) {
    let total = loaded.parse_secs + loaded.compile_secs;
    match (loaded.before_kib, loaded.after_parse_kib, loaded.after_kib) {
        (Some(before), Some(after_parse), Some(after)) => println!(
            "V6 {label}：文件 {} 字节、{} 条规则；解析 {:.3} 秒，编译 {:.3} 秒，合计 {:.3} 秒；\
             峰值常驻：解析后 {} MiB（之前 {} MiB），编译后 {} MiB（增量 {} MiB）；\
             编译进来的规则 {} 条，出错 {} 条，没有门控的 {} 条",
            loaded.text_bytes,
            compiled_rules,
            loaded.parse_secs,
            loaded.compile_secs,
            total,
            after_parse >> 10,
            before >> 10,
            after >> 10,
            after.saturating_sub(before) >> 10,
            compiled_rules - loaded.report.errors.len(),
            loaded.report.errors.len(),
            loaded.report.ungated_rules.len(),
        ),
        _ => println!(
            "V6 {label}：文件 {} 字节、{} 条规则；解析 {:.3} 秒，编译 {:.3} 秒，合计 {:.3} 秒；这台机器读不到 VmHWM",
            loaded.text_bytes, compiled_rules, loaded.parse_secs, loaded.compile_secs, total,
        ),
    }
}

#[test]
#[ignore = "V6 的手工测量"]
fn v6_worst_case_regex_pack() {
    let text = regex_pack(2_000, ARMS, 4);
    let loaded = measure(&text);
    assert!(
        loaded.report.errors.is_empty(),
        "{:?}",
        loaded.report.errors
    );
    print("规则数到上限的正则包", &loaded, 2_000);
}

#[test]
#[ignore = "V6 的手工测量"]
fn v6_worst_case_max_sized_patterns() {
    // 每条正则贴近 4 KiB：文件 4 MiB 装得下多少条就放多少条（每条 2 个样例），再放一条就超限。
    let limit = LoadLimits::USER.max_pack_bytes;
    let one = regex_pack(1, MAX_ARMS, 1).len() - 70;
    let mut rules = limit / one + 2;
    let mut text = regex_pack(rules, MAX_ARMS, 1);
    while text.len() > limit {
        rules -= 1;
        text = regex_pack(rules, MAX_ARMS, 1);
    }
    assert!(regex_pack(rules + 1, MAX_ARMS, 1).len() > limit);
    let loaded = measure(&text);
    assert!(
        loaded.report.errors.is_empty(),
        "{:?}",
        loaded.report.errors
    );
    print("正则大小到上限的正则包", &loaded, rules);
}

/// 10 万个账号形的词条（共享前缀 `acct_`，约 31 字节一个）：100,000 × 34 字节贴近文件的 4 MiB。
fn account_terms(prefix: &str) -> impl Iterator<Item = String> {
    (0..100_000_u32).map(move |index| {
        format!(
            "{prefix}{index:06}_prod@example.corp{}",
            char::from(b'a' + (index % 26) as u8)
        )
    })
}

#[test]
#[ignore = "V6 的手工测量"]
fn v6_worst_case_keyword_rule() {
    let terms: Vec<String> = account_terms("acct_")
        .map(|term| format!("\"{term}\""))
        .collect();
    let text = format!(
        "format_version = 1\nid = \"example.words\"\nname = \"words\"\nversion = \"1.0.0\"\n[[rules]]\nid = \"accounts\"\nname = \"accounts\"\ncategory = \"identity\"\nseverity = \"low\"\nproduces = \"account\"\n[rules.matcher]\ntype = \"keywords\"\nterms = [{}]\n",
        terms.join(",")
    );
    let loaded = measure(&text);
    assert!(
        loaded.report.errors.is_empty(),
        "{:?}",
        loaded.report.errors
    );
    print("关键词规则到上限", &loaded, 1);
}

#[test]
#[ignore = "V6 的手工测量"]
fn v6_worst_case_keyword_dictionary() {
    let mut text = String::with_capacity(4 << 20);
    text.push_str(
        "format_version = 1\nid = \"example.accounts\"\nname = \"accounts\"\nversion = \"1.0.0\"\nkind = \"keywords\"\nproduces = \"account\"\n",
    );
    for term in account_terms("acct_") {
        text.push_str("[[entries]]\nkey = \"");
        text.push_str(&term);
        text.push_str("\"\n");
    }
    // 词典由核心解析（这里直接按契约解析），解析本身也量进去：10 万词条的 TOML 解析比编译更吃内存。
    let before_kib = peak_rss_kib();
    let dictionary = dictionary(&text);
    assert_eq!(dictionary.entries.len(), 100_000);
    let after_parse_kib = peak_rss_kib();
    let started = Instant::now();
    let (ruleset, report) = compile_with(
        &[(common::test_pack(""), PackOrigin::Imported { signed: true })],
        &std::collections::BTreeSet::new(),
        vec![dictionary],
    );
    let elapsed = started.elapsed().as_secs_f64();
    let after_kib = peak_rss_kib();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_ne!(ruleset.fingerprint(), [0u8; 32]);
    match (before_kib, after_kib) {
        (Some(before), Some(after)) => println!(
            "V6 词典到上限（10 万词条，文件 {} 字节）：编译 {:.3} 秒；峰值常驻：解析后 {} MiB（之前 {} MiB），编译后 {} MiB（增量 {} MiB）",
            text.len(),
            elapsed,
            after_parse_kib.unwrap_or(0) >> 10,
            before >> 10,
            after >> 10,
            after.saturating_sub(before) >> 10,
        ),
        _ => println!(
            "V6 词典到上限（10 万词条，文件 {} 字节）：编译 {elapsed:.3} 秒；这台机器读不到 VmHWM",
            text.len()
        ),
    }
}

/// 编译内存最坏情况里编译的规则数：每条逼近 1 MiB，60 条不超过测试机的余量；2,000 条按比例推算。
const INFLATED_RULES: usize = 60;

#[test]
#[ignore = "V6 的手工测量"]
fn v6_worst_case_inflated_programs() {
    // 嵌套的有界重复：`(?:[0-9a-f]{inner}){outer}` 的编译结果约有 inner × outer 个状态。
    // 先找出不超过单条 size_limit（1 MiB）的最大 inner（outer 固定 200），再编译 INFLATED_RULES 条。
    let limits = LoadLimits::USER;
    let mut inner = 0usize;
    for candidate in (10..=600usize).step_by(5) {
        let pattern = format!("(?:[0-9a-f]{{{candidate}}}){{200}}");
        if regex::RegexBuilder::new(&pattern)
            .size_limit(limits.regex_size_limit)
            .dfa_size_limit(limits.dfa_size_limit)
            .nest_limit(limits.nest_limit)
            .build()
            .is_err()
        {
            break;
        }
        inner = candidate;
    }
    assert!(inner > 0);
    let pattern = format!("(?:[0-9a-f]{{{inner}}}){{200}}");
    let head = peak_rss_kib();
    let mut text = String::new();
    text.push_str(
        "format_version = 1\nid = \"example.inflated\"\nname = \"inflated\"\nversion = \"1.0.0\"\n",
    );
    for rule in 0..INFLATED_RULES {
        text.push_str(&format!(
            "[[rules]]\nid = \"r{rule:04}\"\nname = \"r{rule:04}\"\ncategory = \"network\"\nseverity = \"low\"\nproduces = \"credential\"\n[rules.matcher]\ntype = \"regex\"\npattern = \"{pattern}\"\n"
        ));
    }
    let loaded = measure(&text);
    assert!(
        loaded.report.errors.is_empty(),
        "{:?}",
        loaded.report.errors
    );
    println!(
        "V6 单条正则 `{pattern}`（{} 字节）是不超过单条 size_limit 的最大写法；{INFLATED_RULES} 条的源码共 {} 字节",
        pattern.len(),
        loaded.text_bytes
    );
    if let (Some(head), Some(after)) = (head, loaded.after_kib) {
        let delta = after.saturating_sub(head);
        println!(
            "V6 找上限时单条的峰值常驻 {} MiB；{INFLATED_RULES} 条合计 {} MiB（增量 {} MiB，每条约 {} KiB）；按比例 2,000 条约 {} MiB",
            head >> 10,
            after >> 10,
            delta >> 10,
            delta / INFLATED_RULES as u64,
            (delta * 2_000 / INFLATED_RULES as u64) >> 10,
        );
    }
    print("编译内存的最坏情况", &loaded, INFLATED_RULES);
}
