//! 技术验证 V6：用户包的最坏情况（ADR-0039 实现回写第 3 节）。手工用例，默认不跑，release 下跑：
//!
//! ```sh
//! cargo test -p clairmap-rules --release v6_worst_case -- --ignored --nocapture
//! ```
//!
//! 通过标准：加载 < 5 秒（解析 + 编译）、编译内存 < 256 MB（`VmHWM`）。用例依次跑（文件里有一把锁），每条只量一个包；
//! `VmHWM` 是进程生命期内的峰值，一个进程里跑几条时后面的增量是累加的，断言看的是绝对峰值。要看每条的增量时
//! 一条一个进程：`cargo test -p clairmap-rules --release v6_worst_case_regex_pack -- --ignored --nocapture`。
//!
//! 超预算或超单条限额的包。断言被拒：报告里恰有一条不带规则 ID 的 `regex_too_big`，规则集里没有这个包的规则，在目标内：
//!
//! - **规则数到上限**：2,000 条正则规则，正则约 1.2 KiB 一条（编译结果约 118 KiB 一条），文件贴近 4 MiB；
//! - **正则大小到上限**：每条正则贴近 4 KiB（字面量分支），规则数按文件 4 MiB 装得下的算；
//! - **编译内存的最坏情况**：嵌套的有界重复 `(?:[0-9a-f]{65}){200}`，21 个字节的源码编出的 NFA 超过单条的 `size_limit`，
//!   2,000 条每条都要建到限额才被拒；
//! - **超限的正则成灾**：汉字类的嵌套重复，一个类是一串带转移表的状态，建到限额才被拒是最慢的形态（每条几毫秒）；
//! - **排除模式成灾**：每条规则带几十个超限的 `exclude` 模式（`exclude` 的条数没有单独的上限），文件贴近 4 MiB。
//!
//! 预算内最重的包。断言通过，且在目标内：
//!
//! - **预算装满的正则包**：几百个短字面量分支的正则（编译最慢的形态），规则数正好把编译结果的预算用完；
//! - **关键词规则到上限**：一条关键词规则 10 万个词条（账号名，建自动机最慢的形态），文件贴近 4 MiB；
//! - **词典到上限**：10 万词条的关键词词典（词典合成的关键词规则走另一条编译路径）。

mod common;

use std::sync::Mutex;
use std::time::Instant;

use clairmap_contracts::dictionary::Vocabulary;
use clairmap_contracts::rule_cmd::{PackIssue, PackIssueCode};
use clairmap_rules::engine::{Ruleset, RulesetInput};
use clairmap_rules::pack::{LoadLimits, LoadReport, PackOrigin, parse_pack};
use common::{compile_with, dictionary, vocabulary};

/// 目标（ADR-0039 实现回写第 3 节）：加载 < 5 秒，编译峰值常驻 < 256 MB。
const LOAD_TARGET_SECS: f64 = 5.0;
const PEAK_TARGET_KIB: u64 = 256 << 10;

/// 用例依次跑：一条在量的时候不能有另一条同时编译（两个核的机器，计时会翻倍）。
static SERIAL: Mutex<()> = Mutex::new(());

/// Linux 的 `/proc/self/status` 里 `VmHWM`（峰值常驻，KiB）；读不到时为 `None`（只量时间）。
fn peak_rss_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// 规则数到上限时每条正则的字面量分支数：2,000 条规则、每条 4 个样例时，文件贴近 4 MiB 的限额。
const ARMS: usize = 62;
/// 正则大小到上限时每条正则的字面量分支数：168 个约 24 字节的分支，正则约 4.0 KiB，贴近 4 KiB 的上限。
const MAX_ARMS: usize = 168;
/// 一条正则规则在包文件里的固定开销（ID、名称、匹配器之外的部分），估算文件大小时用。
const RULE_OVERHEAD_BYTES: usize = 200;

/// 一条正则规则：`rule` 是序号，正则是 `arms` 个字面量分支。
fn regex_rule(rule: usize, arms: usize, samples: usize, produces: &str) -> String {
    let mut pattern = String::from("(?-u:\\b)(?:");
    for arm in 0..arms {
        if arm > 0 {
            pattern.push('|');
        }
        pattern.push_str(&format!("host{rule:04}{arm:04}.example"));
    }
    pattern.push_str(")(?-u:\\b)");
    regex_rule_with_pattern(rule, &pattern, samples, produces)
}

/// 一条正则规则写进包文件：模式写进 TOML 的基本字符串，反斜杠要双写。
fn regex_rule_with_pattern(rule: usize, pattern: &str, samples: usize, produces: &str) -> String {
    let pattern = pattern.replace('\\', "\\\\");
    let mut out = format!(
        "[[rules]]\nid = \"r{rule:04}\"\nname = \"r{rule:04}\"\ncategory = \"network\"\nseverity = \"low\"\nproduces = \"{produces}\"\nconfidence = 0.6\n[rules.matcher]\ntype = \"regex\"\npattern = \"{pattern}\"\n"
    );
    for sample in 0..samples {
        out.push_str(&format!(
            "[[rules.examples.positive]]\ntext = \"主机 host{rule:04}{sample:04}.example 已登记\"\n"
        ));
        out.push_str(&format!(
            "[[rules.examples.negative]]\ntext = \"交换机 192.0.2.{sample} 的端口已关闭\"\n"
        ));
    }
    out
}

fn pack_header(id: &str) -> String {
    format!("format_version = 1\nid = \"{id}\"\nname = \"heavy\"\nversion = \"1.0.0\"\n")
}

/// 一个正则包：`rules` 条正则规则，每条的正则由 `arms` 个字面量分支组成，每条 `samples` 正样例与 `samples` 负样例。
fn regex_pack(rules: usize, arms: usize, samples: usize) -> String {
    let mut out = String::with_capacity(4 << 20);
    out.push_str(&pack_header("example.heavy"));
    for rule in 0..rules {
        out.push_str(&regex_rule(rule, arms, samples, "domain"));
    }
    out
}

struct Loaded {
    parse_secs: f64,
    compile_secs: f64,
    before_kib: Option<u64>,
    after_parse_kib: Option<u64>,
    after_kib: Option<u64>,
    report: LoadReport,
    ruleset: Ruleset,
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
        before_kib,
        after_parse_kib,
        after_kib,
        report,
        ruleset,
        text_bytes: text.len(),
    }
}

/// 不带规则 ID 的错误（包级问题）。
fn pack_level_errors(loaded: &Loaded) -> Vec<&PackIssue> {
    loaded
        .report
        .errors
        .iter()
        .filter(|issue| issue.rule.is_none())
        .collect()
}

/// 带规则 ID 的错误数。
fn rule_level_errors(loaded: &Loaded) -> usize {
    loaded.report.errors.len() - pack_level_errors(loaded).len()
}

fn print(label: &str, loaded: &Loaded, rules: usize) {
    let total = loaded.parse_secs + loaded.compile_secs;
    let outcome = if pack_level_errors(loaded).is_empty() {
        "加载".to_string()
    } else {
        "整包不加载".to_string()
    };
    match (loaded.before_kib, loaded.after_parse_kib, loaded.after_kib) {
        (Some(before), Some(after_parse), Some(after)) => println!(
            "V6 {label}：文件 {} 字节、{rules} 条规则；解析 {:.3} 秒，编译 {:.3} 秒，合计 {total:.3} 秒；\
             峰值常驻：解析后 {} MiB（之前 {} MiB），编译后 {} MiB（增量 {} MiB）；\
             {outcome}：规则级错误 {} 条，包级错误 {} 条，没有门控的 {} 条",
            loaded.text_bytes,
            loaded.parse_secs,
            loaded.compile_secs,
            after_parse >> 10,
            before >> 10,
            after >> 10,
            after.saturating_sub(before) >> 10,
            rule_level_errors(loaded),
            pack_level_errors(loaded).len(),
            loaded.report.ungated_rules.len(),
        ),
        _ => println!(
            "V6 {label}：文件 {} 字节、{rules} 条规则；解析 {:.3} 秒，编译 {:.3} 秒，合计 {total:.3} 秒；这台机器读不到 VmHWM；\
             {outcome}：规则级错误 {} 条，包级错误 {} 条",
            loaded.text_bytes,
            loaded.parse_secs,
            loaded.compile_secs,
            rule_level_errors(loaded),
            pack_level_errors(loaded).len(),
        ),
    }
}

/// 在目标内：加载 < 5 秒，峰值常驻 < 256 MB。
fn assert_within_target(label: &str, loaded: &Loaded) {
    let total = loaded.parse_secs + loaded.compile_secs;
    assert!(
        total < LOAD_TARGET_SECS,
        "{label}：加载 {total:.3} 秒，超过目标"
    );
    if let Some(after) = loaded.after_kib {
        assert!(
            after < PEAK_TARGET_KIB,
            "{label}：峰值常驻 {} KiB，超过目标",
            after
        );
    }
}

/// 超预算的包被拒：报告里恰有一条不带规则 ID 的 `regex_too_big`（字段指向用完预算的那条正则），其余错误都是规则级的
/// `regex_too_big`（超单条限额、在预算用完之前被拒的那些），规则集里没有这个包的规则，且在目标内。
/// `probe` 是一段能被这个包的第一条规则命中的文本。
fn assert_withdrawn(label: &str, loaded: &Loaded, pack_id: &str, probe: &str) {
    assert_within_target(label, loaded);
    let pack_level = pack_level_errors(loaded);
    assert_eq!(
        pack_level.len(),
        1,
        "恰有一条包级的 regex_too_big：{:?}",
        loaded.report.errors
    );
    assert_eq!(pack_level[0].code, PackIssueCode::RegexTooBig);
    assert!(
        pack_level[0]
            .field
            .as_deref()
            .is_some_and(|field| !field.is_empty()),
        "包级的错误要指出是哪条正则用完了预算"
    );
    assert!(
        loaded
            .report
            .errors
            .iter()
            .filter(|issue| issue.rule.is_some())
            .all(|issue| issue.code == PackIssueCode::RegexTooBig),
        "{:?}",
        loaded.report.errors
    );
    // 规则级的超限错误最多到预算用完为止（每条按 size_limit 记账，第 budget / size_limit + 1 条用完）。
    let max_rule_errors =
        LoadLimits::USER.max_compiled_bytes / LoadLimits::USER.regex_size_limit + 1;
    assert!(
        rule_level_errors(loaded) <= max_rule_errors,
        "{} 条超限的正则之后预算才用完？",
        rule_level_errors(loaded)
    );
    assert!(
        loaded.ruleset.test_text(pack_id, probe).is_empty(),
        "超预算的包不加载：规则集里没有它的规则"
    );
}

/// 通过的包：没有错误，`probe` 能被这个包命中，且在目标内。
fn assert_accepted(label: &str, loaded: &Loaded, pack_id: &str, probe: &str) {
    assert_within_target(label, loaded);
    assert!(
        loaded.report.errors.is_empty(),
        "{}：{:?}",
        label,
        loaded.report.errors
    );
    assert!(
        !loaded.ruleset.test_text(pack_id, probe).is_empty(),
        "没有超预算的包照常加载"
    );
}

/// 装得下 `rules` 条规则的最大文件不超过 4 MiB 时的规则数：每条 `per_rule` 字节。
fn rules_that_fit(per_rule: usize) -> usize {
    (LoadLimits::USER.max_pack_bytes - pack_header("example.heavy").len()) / per_rule
}

#[test]
#[ignore = "V6 的手工测量"]
fn v6_worst_case_regex_pack() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // 2,000 条 × 约 118 KiB 的编译结果约 230 MiB：预算（32 MiB）在两百多条之后用完，整包不加载。
    let text = regex_pack(2_000, ARMS, 4);
    let loaded = measure(&text);
    print("规则数到上限的正则包", &loaded, 2_000);
    assert_withdrawn(
        "规则数到上限的正则包",
        &loaded,
        "example.heavy",
        "主机 host00000000.example 已登记",
    );
}

#[test]
#[ignore = "V6 的手工测量"]
fn v6_worst_case_max_sized_patterns() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // 每条正则贴近 4 KiB：文件 4 MiB 装得下多少条就放多少条（每条 2 个样例），再放一条就超限。
    let limit = LoadLimits::USER.max_pack_bytes;
    let one = regex_pack(1, MAX_ARMS, 1).len() - pack_header("example.heavy").len();
    let mut rules = limit / one + 2;
    let mut text = regex_pack(rules, MAX_ARMS, 1);
    while text.len() > limit {
        rules -= 1;
        text = regex_pack(rules, MAX_ARMS, 1);
    }
    assert!(regex_pack(rules + 1, MAX_ARMS, 1).len() > limit);
    let loaded = measure(&text);
    print("正则大小到上限的正则包", &loaded, rules);
    assert_withdrawn(
        "正则大小到上限的正则包",
        &loaded,
        "example.heavy",
        "主机 host00000000.example 已登记",
    );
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
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let terms: Vec<String> = account_terms("acct_")
        .map(|term| format!("\"{term}\""))
        .collect();
    let text = format!(
        "{}[[rules]]\nid = \"accounts\"\nname = \"accounts\"\ncategory = \"identity\"\nseverity = \"low\"\nproduces = \"account\"\n[rules.matcher]\ntype = \"keywords\"\nterms = [{}]\n",
        pack_header("example.words"),
        terms.join(",")
    );
    let loaded = measure(&text);
    print("关键词规则到上限", &loaded, 1);
    assert_accepted(
        "关键词规则到上限",
        &loaded,
        "example.words",
        "账号 acct_000001_prod@example.corpb",
    );
}

#[test]
#[ignore = "V6 的手工测量"]
fn v6_worst_case_keyword_dictionary() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut text = String::with_capacity(4 << 20);
    text.push_str(&pack_header("example.accounts"));
    text.push_str("kind = \"keywords\"\nproduces = \"account\"\n");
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
    match (before_kib, after_parse_kib, after_kib) {
        (Some(before), Some(after_parse), Some(after)) => {
            println!(
                "V6 词典到上限（10 万词条，文件 {} 字节）：编译 {elapsed:.3} 秒；峰值常驻：解析后 {} MiB（之前 {} MiB），编译后 {} MiB（增量 {} MiB）",
                text.len(),
                after_parse >> 10,
                before >> 10,
                after >> 10,
                after.saturating_sub(before) >> 10
            );
            assert!(
                elapsed < LOAD_TARGET_SECS,
                "词典到上限：编译 {elapsed:.3} 秒，超过目标"
            );
            assert!(
                after < PEAK_TARGET_KIB,
                "词典到上限：峰值常驻 {after} KiB，超过目标"
            );
        }
        _ => {
            println!(
                "V6 词典到上限（10 万词条，文件 {} 字节）：编译 {elapsed:.3} 秒；这台机器读不到 VmHWM",
                text.len()
            );
            assert!(
                elapsed < LOAD_TARGET_SECS,
                "词典到上限：编译 {elapsed:.3} 秒，超过目标"
            );
        }
    }
}

/// 嵌套的有界重复：编译结果约有 inner × outer 个状态，源码只有 21 个字节。
const INFLATED_PATTERN: &str = "(?:[0-9a-f]{65}){200}";

#[test]
#[ignore = "V6 的手工测量"]
fn v6_worst_case_inflated_programs() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // 单条就超过用户包的 size_limit；每条被拒之前都要建到限额那么大，2,000 条全靠预算（每条按 size_limit 记账）停下来。
    let limits = LoadLimits::USER;
    assert!(
        regex::RegexBuilder::new(INFLATED_PATTERN)
            .size_limit(limits.regex_size_limit)
            .dfa_size_limit(limits.dfa_size_limit)
            .nest_limit(limits.nest_limit)
            .build()
            .is_err(),
        "这个写法在用户包的单条限额下编不过"
    );
    let rules = rules_that_fit(INFLATED_PATTERN.len() + RULE_OVERHEAD_BYTES).min(limits.max_rules);
    let mut text = pack_header("example.inflated");
    for rule in 0..rules {
        text.push_str(&regex_rule_with_pattern(
            rule,
            INFLATED_PATTERN,
            0,
            "credential",
        ));
    }
    let loaded = measure(&text);
    print("编译内存的最坏情况（嵌套的有界重复）", &loaded, rules);
    assert_withdrawn(
        "编译内存的最坏情况",
        &loaded,
        "example.inflated",
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789",
    );
}

/// 汉字类的嵌套重复：一个类在 UTF-8 下是一串带转移表的状态，建到 size_limit 才被拒是最慢的形态（每条几毫秒）。
fn slow_failure_pattern(rule: usize) -> String {
    let arms: Vec<String> = (0..30).map(|_| "\\p{Han}{2}".to_string()).collect();
    format!("(?:{}){{8}}r{rule:04}", arms.join("|"))
}

#[test]
#[ignore = "V6 的手工测量"]
fn v6_worst_case_slow_failures() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let limits = LoadLimits::USER;
    let pattern = slow_failure_pattern(0);
    assert!(
        regex::RegexBuilder::new(&pattern)
            .size_limit(limits.regex_size_limit)
            .dfa_size_limit(limits.dfa_size_limit)
            .nest_limit(limits.nest_limit)
            .build()
            .is_err(),
        "这个写法在用户包的单条限额下编不过"
    );
    let rules = rules_that_fit(pattern.len() + RULE_OVERHEAD_BYTES).min(limits.max_rules);
    let mut text = pack_header("example.slow");
    for rule in 0..rules {
        text.push_str(&regex_rule_with_pattern(
            rule,
            &slow_failure_pattern(rule),
            0,
            "credential",
        ));
    }
    let loaded = measure(&text);
    print("超限的正则成灾（汉字类的嵌套重复）", &loaded, rules);
    assert_withdrawn(
        "超限的正则成灾",
        &loaded,
        "example.slow",
        "汉字类的嵌套重复，规则集里不该有它",
    );
}

#[test]
#[ignore = "V6 的手工测量"]
fn v6_worst_case_exclude_flood() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // 每条规则的正则很小，`exclude` 里塞满超限的模式：exclude 的条数没有单独的上限，只有文件大小管得住。
    let limits = LoadLimits::USER;
    let excludes_per_rule = 70usize;
    let excludes = format!(
        "exclude = [{}]\n",
        std::iter::repeat_n(format!("'{INFLATED_PATTERN}'"), excludes_per_rule)
            .collect::<Vec<_>>()
            .join(",")
    );
    let small = "(?-u:\\b)host[0-9]{4}\\.example(?-u:\\b)";
    let rule_text = |rule: usize| {
        regex_rule_with_pattern(rule, small, 0, "domain").replacen(
            "[rules.matcher]\n",
            &format!("{excludes}[rules.matcher]\n"),
            1,
        )
    };
    let rules = rules_that_fit(rule_text(0).len()).min(limits.max_rules);
    let mut text = pack_header("example.excludes");
    for rule in 0..rules {
        text.push_str(&rule_text(rule));
    }
    let loaded = measure(&text);
    print(
        &format!("排除模式成灾（每条规则 {excludes_per_rule} 个超限的 exclude）"),
        &loaded,
        rules,
    );
    assert_withdrawn(
        "排除模式成灾",
        &loaded,
        "example.excludes",
        "主机 host0000.example 已登记",
    );
}

/// 预算装满的正则包里每条正则的短字面量分支数：分支越多，预筛自动机里的模式越多，编译越慢；
/// 390 个 9 字节的分支约 3.9 KiB，贴近 4 KiB 的上限。
const SHORT_ARMS: usize = 390;

/// 预算内最重的包：编译最慢的形态（几百个短字面量分支的正则），规则数正好把编译结果的预算用完。
#[test]
#[ignore = "V6 的手工测量"]
fn v6_worst_case_budget_filling_pack() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let limits = LoadLimits::USER;
    let pattern_of = |rule: usize| {
        let mut pattern = String::from("(?-u:\\b)(?:");
        for arm in 0..SHORT_ARMS {
            if arm > 0 {
                pattern.push('|');
            }
            pattern.push_str(&format!("h{arm:03}x{rule:04}"));
        }
        pattern.push_str(")(?-u:\\b)");
        pattern
    };
    let pattern = pattern_of(0);
    assert!(pattern.len() <= limits.max_pattern_bytes);
    // 每条的编译结果一样大（只差几个数字）：按一条的 memory_usage 算出装满预算的规则数，留 1 MiB 余量。
    let per_rule = regex_automata::meta::Builder::new()
        .configure(
            regex_automata::meta::Config::new()
                .match_kind(regex_automata::MatchKind::LeftmostFirst)
                .utf8_empty(true)
                .hybrid_cache_capacity(2 << 20)
                .nfa_size_limit(Some(limits.regex_size_limit))
                .dfa_size_limit(Some(limits.dfa_size_limit)),
        )
        .build(&pattern)
        .expect("编译")
        .memory_usage();
    let rules = ((limits.max_compiled_bytes - (1 << 20)) / per_rule).min(limits.max_rules);
    let mut text = pack_header("example.full");
    for rule in 0..rules {
        text.push_str(&regex_rule_with_pattern(
            rule,
            &pattern_of(rule),
            1,
            "domain",
        ));
    }
    let loaded = measure(&text);
    println!(
        "V6 预算装满的正则包：每条正则 {} 字节、编译结果 {} 字节；{rules} 条合计约 {} MiB（预算 {} MiB）",
        pattern.len(),
        per_rule,
        (rules * per_rule) >> 20,
        limits.max_compiled_bytes >> 20
    );
    print("预算装满的正则包", &loaded, rules);
    assert!(
        rules * per_rule > limits.max_compiled_bytes - (2 << 20),
        "规则数要把预算用完"
    );
    assert_accepted(
        "预算装满的正则包",
        &loaded,
        "example.full",
        "主机 h000x0000 h419x0000 已登记",
    );
}
