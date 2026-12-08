//! 编译结果的预算（V6，ADR-0039 实现回写第 3 节）：用户包里全部正则编译后的内存合计超过预算时整包不加载，
//! 超过单条 `size_limit` 被拒的正则按 `size_limit` 记账，排除模式、键值规则的正则与示例值的正则走同一套限额与预算。

mod common;

use std::collections::BTreeSet;

use clairmap_contracts::rule_cmd::PackIssueCode;
use clairmap_contracts::rulepack::RulePack;
use clairmap_rules::engine::{Ruleset, RulesetInput};
use clairmap_rules::pack::{LoadLimits, LoadReport, PackOrigin};
use common::{lines, near, test_pack_as, vocabulary, warnings_except_samples};

/// 规则数到上限的最坏情况里每条正则的字面量分支数（62 个分支的编译结果约 118 KiB）。
const ARMS: usize = 62;
/// 21 个字节的源码，编译出的 NFA 超过用户包的 `size_limit`。
const TOO_BIG: &str = "(([a-z]{16}){16}){64}";
const SMALL: &str = "host[0-9]{4}[.]example";

/// 用户包的限额，只把预算改小（单条限额照旧），让几条正则就能把预算用完。
fn limits_with_budget(bytes: usize) -> LoadLimits {
    LoadLimits {
        max_compiled_bytes: bytes,
        ..LoadLimits::USER
    }
}

fn compile_limited(packs: &[RulePack], limits: LoadLimits) -> (Ruleset, LoadReport) {
    clairmap_rules::engine::compile(RulesetInput {
        packs: packs
            .iter()
            .cloned()
            .map(|pack| (pack, PackOrigin::Imported { signed: true }))
            .collect(),
        disabled: &BTreeSet::new(),
        dictionaries: Vec::new(),
        registry: None,
        vocabulary: &vocabulary(),
        limits_user: limits,
    })
}

/// `arms` 个字面量分支的正则。
fn arms(rule: usize, count: usize) -> String {
    let mut pattern = String::from("(?-u:\\b)(?:");
    for arm in 0..count {
        if arm > 0 {
            pattern.push('|');
        }
        pattern.push_str(&format!("host{rule:04}{arm:04}.example"));
    }
    pattern.push_str(")(?-u:\\b)");
    pattern
}

/// 一条正则规则写进 TOML：模式放进字面量字符串（反斜杠不用转义）。
fn regex_rule(id: &str, pattern: &str, produces: &str) -> String {
    format!(
        "[[rules]]\nid = \"{id}\"\nname = \"{id}\"\ncategory = \"network\"\nseverity = \"low\"\nproduces = \"{produces}\"\n[rules.matcher]\ntype = \"regex\"\npattern = '{pattern}'\n"
    )
}

/// 一条正则的编译结果占的内存（与引擎同一套编译选项）。
fn compiled_bytes(pattern: &str) -> usize {
    let limits = LoadLimits::USER;
    regex_automata::meta::Builder::new()
        .configure(
            regex_automata::meta::Config::new()
                .match_kind(regex_automata::MatchKind::LeftmostFirst)
                .utf8_empty(true)
                .hybrid_cache_capacity(2 << 20)
                .nfa_size_limit(Some(limits.regex_size_limit))
                .dfa_size_limit(Some(limits.dfa_size_limit)),
        )
        .build(pattern)
        .expect("编译")
        .memory_usage()
}

#[test]
fn ext_004_pack_over_budget_is_withdrawn() {
    // 预算是每条编译结果的两倍半：第三条规则让合计超过预算，整包不加载——只有一条不带规则 ID 的 regex_too_big，
    // 字段指向用完预算的那条正则；后面的规则不再编译。
    let per_rule = compiled_bytes(&arms(0, ARMS));
    let over = test_pack_as(
        "a.over",
        &format!(
            "{}{}{}",
            regex_rule("r0", &arms(0, ARMS), "domain"),
            regex_rule("r1", &arms(1, ARMS), "domain"),
            regex_rule("r2", &arms(2, ARMS), "domain")
        ),
    );
    let fine = test_pack_as("b.fine", &regex_rule("ok", SMALL, "domain"));
    let (ruleset, report) = compile_limited(
        &[over.clone(), fine.clone()],
        limits_with_budget(per_rule * 5 / 2),
    );
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    let issue = &report.errors[0];
    assert_eq!(issue.code, PackIssueCode::RegexTooBig);
    assert!(issue.rule.is_none(), "包级的问题不带规则 ID");
    assert_eq!(issue.field.as_deref(), Some("rules[2].matcher.pattern"));
    // 前两条规则的告警照常记（它们编过了）；第三条之后没有规则可编译。
    assert!(
        warnings_except_samples(&report).is_empty(),
        "{:?}",
        report.warnings
    );
    let warned: Vec<&str> = report
        .warnings
        .iter()
        .filter_map(|warning| warning.rule.as_deref())
        .collect();
    assert_eq!(warned, ["r0", "r1", "ok"], "按规则顺序");
    // 规则集里没有超预算的包的规则，另一个包照常加载。
    assert!(
        ruleset
            .test_text("a.over", "host00000000.example")
            .is_empty()
    );
    assert_eq!(
        ruleset.test_text("b.fine", "host1234.example").len(),
        1,
        "别的包不受影响"
    );
    assert!(
        !report
            .ungated_rules
            .iter()
            .any(|rule| rule.starts_with("a.over/")),
        "{:?}",
        report.ungated_rules
    );
    assert_ne!(ruleset.fingerprint(), [0u8; 32]);
    // 预算够用时同一个包照常加载（预算装满的边界：合计恰好等于预算不算超）。
    let (ruleset, report) =
        compile_limited(&[over.clone(), fine], limits_with_budget(3 * per_rule));
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(ruleset.test_text("a.over", "host00010000.example").len(), 1);
    // 整包停用的包照样受预算约束：装配时它还是要编译（`rule test` 与样例要用）。
    let packs = vec![
        (over, PackOrigin::Imported { signed: true }),
        (
            test_pack_as("b.fine", &regex_rule("ok", SMALL, "domain")),
            PackOrigin::Imported { signed: true },
        ),
    ];
    let (ruleset, report) = clairmap_rules::engine::compile(RulesetInput {
        packs,
        disabled: &BTreeSet::from(["a.over".to_string()]),
        dictionaries: Vec::new(),
        registry: None,
        vocabulary: &vocabulary(),
        limits_user: limits_with_budget(per_rule * 5 / 2),
    });
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    assert!(
        ruleset
            .test_text("a.over", "host00000000.example")
            .is_empty()
    );
}

#[test]
fn ext_004_over_limit_regexes_are_charged_to_the_budget() {
    // 预算 1 MiB 是单条 size_limit（512 KiB）的两倍：前两条超限的正则各记一条规则级的 regex_too_big，
    // 第三条把预算用完：整包不加载，第四条起不再编译。
    let over = test_pack_as(
        "a.over",
        &(0..4)
            .map(|index| regex_rule(&format!("r{index}"), TOO_BIG, "credential"))
            .collect::<String>(),
    );
    let (_, report) = compile_limited(&[over], limits_with_budget(1 << 20));
    assert_eq!(report.errors.len(), 4, "{:?}", report.errors);
    for (issue, rule) in report.errors.iter().zip(["r0", "r1", "r2"]) {
        assert_eq!(issue.code, PackIssueCode::RegexTooBig);
        assert_eq!(issue.rule.as_deref(), Some(rule));
    }
    let last = &report.errors[3];
    assert_eq!(last.code, PackIssueCode::RegexTooBig);
    assert!(last.rule.is_none());
    assert_eq!(last.field.as_deref(), Some("rules[2].matcher.pattern"));
    // 语法错误不记账（没有建过 NFA）：它后面的超限正则照常只记规则级的错误。
    let broken = test_pack_as(
        "a.broken",
        &format!(
            "{}{}",
            regex_rule("r0", r"(a)\1", "credential"),
            regex_rule("r1", TOO_BIG, "credential")
        ),
    );
    let (_, report) = compile_limited(&[broken], limits_with_budget(1 << 20));
    assert_eq!(report.errors.len(), 2, "{:?}", report.errors);
    assert_eq!(report.errors[0].code, PackIssueCode::RegexInvalid);
    assert_eq!(report.errors[1].rule.as_deref(), Some("r1"));
}

#[test]
fn ext_004_exclude_and_key_value_regexes_are_budgeted() {
    let per_rule = compiled_bytes(&arms(0, ARMS));
    // 排除模式的编译结果也记账：主正则很小，第三个排除模式用完预算，只有一条包级的 regex_too_big 指向它。
    // `exclude` 是规则级字段，写在 `[rules.matcher]` 之前。
    let with_excludes = test_pack_as(
        "a.exclude",
        &regex_rule("ok", SMALL, "domain").replacen(
            "[rules.matcher]\n",
            &format!(
                "exclude = ['{}', '{}', '{}']\n[rules.matcher]\n",
                arms(0, ARMS),
                arms(1, ARMS),
                arms(2, ARMS)
            ),
            1,
        ),
    );
    let (ruleset, report) = compile_limited(std::slice::from_ref(&with_excludes), LoadLimits::USER);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(ruleset.test_text("a.exclude", "host1234.example").len(), 1);
    let (ruleset, report) = compile_limited(
        std::slice::from_ref(&with_excludes),
        limits_with_budget(per_rule * 5 / 2),
    );
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    assert_eq!(report.errors[0].code, PackIssueCode::RegexTooBig);
    assert!(report.errors[0].rule.is_none());
    assert_eq!(
        report.errors[0].field.as_deref(),
        Some("rules[0].exclude[2]")
    );
    assert!(
        ruleset
            .test_text("a.exclude", "host1234.example")
            .is_empty()
    );
    // 键值规则的键路径正则记了账，值正则是第二条：预算是一条半的时候它用完预算。
    let key_value = test_pack_as(
        "a.kv",
        &format!(
            "[[rules]]\nid = \"kv\"\nname = \"kv\"\ncategory = \"credential\"\nseverity = \"high\"\nproduces = \"credential\"\n[rules.matcher]\ntype = \"key_value\"\nkey_pattern = '{}'\nvalue_pattern = '{}'\n",
            arms(0, ARMS),
            arms(1, ARMS)
        ),
    );
    let (_, report) = compile_limited(
        std::slice::from_ref(&key_value),
        limits_with_budget(per_rule * 3 / 2),
    );
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    assert_eq!(report.errors[0].code, PackIssueCode::RegexTooBig);
    assert_eq!(
        report.errors[0].field.as_deref(),
        Some("rules[0].matcher.value_pattern")
    );
    let (_, report) = compile_limited(&[key_value], LoadLimits::USER);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
}

#[test]
fn ext_004_example_regex_follows_the_limits_and_the_budget() {
    // 用户包示例值的正则按用户的限额编译并参与示例值判断。
    let pack = test_pack_as(
        "a.examples",
        &format!(
            "[[example_ranges]]\ntype = \"domain\"\nmethod = \"regex\"\nvalue = '{SMALL}'\ndescription = \"示例域名\"\n{}",
            regex_rule("ok", SMALL, "domain")
        ),
    );
    let (ruleset, report) = compile_limited(std::slice::from_ref(&pack), LoadLimits::USER);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert!(
        warnings_except_samples(&report).is_empty(),
        "{:?}",
        report.warnings
    );
    let extraction = lines(&ruleset, &["host1234.example"]);
    assert_eq!(extraction.mentions.len(), 1);
    assert!(extraction.mentions[0].example, "示例值的正则生效");
    assert!(
        near(extraction.mentions[0].confidence, 0.3),
        "示例值封顶 0.3"
    );
    // 超过单条限额的示例值正则只告警（示例值只影响置信度），包照常加载；它按 size_limit 记账。
    let mut too_big = pack.clone();
    too_big.example_ranges[0].value = TOO_BIG.to_string();
    let (ruleset, report) = compile_limited(std::slice::from_ref(&too_big), LoadLimits::USER);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(
        warnings_except_samples(&report),
        [PackIssueCode::RegexTooBig]
    );
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.code == PackIssueCode::RegexTooBig)
        .expect("示例值正则的告警");
    assert_eq!(warning.field.as_deref(), Some("example_ranges[0].value"));
    assert!(warning.rule.is_none());
    assert_eq!(ruleset.test_text("a.examples", "host1234.example").len(), 1);
    // 预算比 size_limit 小：这条被拒的正则记账就把预算用完了，整包不加载。
    let (ruleset, report) = compile_limited(&[too_big], limits_with_budget(300 << 10));
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    assert_eq!(report.errors[0].code, PackIssueCode::RegexTooBig);
    assert_eq!(
        report.errors[0].field.as_deref(),
        Some("example_ranges[0].value")
    );
    assert!(
        ruleset
            .test_text("a.examples", "host1234.example")
            .is_empty()
    );
    // 写错、超长的示例值正则只告警，不记账（预算只够规则自己的正则：记账就超了）。
    let rule_only = limits_with_budget(2 * compiled_bytes(SMALL));
    let mut invalid = pack.clone();
    invalid.example_ranges[0].value = r"(a)\1".to_string();
    let (_, report) = compile_limited(&[invalid], rule_only);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(
        warnings_except_samples(&report),
        [PackIssueCode::RegexInvalid]
    );
    let mut long = pack;
    long.example_ranges[0].value = "a".repeat(LoadLimits::USER.max_pattern_bytes);
    let (_, report) = compile_limited(&[long], rule_only);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(
        warnings_except_samples(&report),
        [PackIssueCode::PatternTooLong]
    );
}
