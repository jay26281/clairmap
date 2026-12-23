//! 加载与编译：正则写法（裁决 V2）、限额（V3）、门控（V4）、规则集指纹、样例、词表告警、保留前缀。

mod common;

use std::time::Instant;

use clairmap_contracts::rule_cmd::{PackIssueCode, SampleFailureKind};
use clairmap_rules::pack::{LoadLimits, PackOrigin};

use common::*;

/// 一条产出 ip 的正则规则。模式写进 TOML 的基本字符串，反斜杠要双写。
fn rule(id: &str, pattern: &str) -> String {
    format!(
        "[[rules]]\nid = \"{id}\"\nname = \"{id}\"\ncategory = \"network\"\nseverity = \"low\"\nproduces = \"ip\"\n[rules.matcher]\ntype = \"regex\"\npattern = \"{}\"\n",
        pattern.replace('\\', "\\\\")
    )
}

/// 一条产出指定类型的正则规则，带一正一负样例。
fn rule_typed_with_samples(
    id: &str,
    produces: &str,
    category: &str,
    pattern: &str,
    positive: &str,
) -> String {
    format!(
        "[[rules]]\nid = \"{id}\"\nname = \"{id}\"\ncategory = \"{category}\"\nseverity = \"low\"\nproduces = \"{produces}\"\n[rules.matcher]\ntype = \"regex\"\npattern = \"{}\"\n[[rules.examples.positive]]\ntext = \"{positive}\"\n[[rules.examples.negative]]\ntext = \"none\"\n",
        pattern.replace('\\', "\\\\")
    )
}

fn compile_origins(
    packs: &[(clairmap_contracts::rulepack::RulePack, PackOrigin)],
) -> (
    clairmap_rules::engine::Ruleset,
    clairmap_rules::pack::LoadReport,
) {
    compile_with(packs, &std::collections::BTreeSet::new(), Vec::new())
}

#[test]
fn ext_004_unicode_word_boundary_is_rejected_everywhere() {
    for pattern in [
        r"\b(?:[0-9]{1,3}[.]){3}[0-9]{1,3}\b",
        r"(?u)\b192[.]0[.]2[.]1\b",
        r"192\.0\.2\.1\B",
    ] {
        for origin in [
            PackOrigin::Builtin,
            PackOrigin::Imported { signed: true },
            PackOrigin::Imported { signed: false },
        ] {
            let pack = test_pack(&rule("ip", pattern));
            let (ruleset, report) = compile_origins(&[(pack, origin)]);
            assert_eq!(
                issue(&report, PackIssueCode::RegexUnicodeBoundary)
                    .map(|issue| issue.rule.as_deref()),
                Some(Some("ip")),
                "{pattern}"
            );
            assert!(
                ruleset
                    .test_text("example.test/ip", "ip 192.0.2.1")
                    .is_empty(),
                "该规则不加载"
            );
        }
    }
    // ASCII 写法照常。
    let pack = test_pack(&rule(
        "ip",
        r"(?-u:\b)(?:[0-9]{1,3}[.]){3}[0-9]{1,3}(?-u:\b)",
    ));
    let (ruleset, report) = compile_origins(&[(pack, PackOrigin::Builtin)]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(ruleset.test_text("example.test", "ip 192.0.2.1").len(), 1);
}

#[test]
fn ext_004_unicode_classes_and_unbounded_repeats_are_errors_or_warnings() {
    let builtin = test_pack(&rule("ip", r"\d{1,3}(?:\.\d{1,3}){3}"));
    let (_, report) = compile_origins(&[(builtin, PackOrigin::Builtin)]);
    let found = issue(&report, PackIssueCode::RegexUnicodeClass).expect("内置包：Unicode 类是错误");
    assert_eq!(found.field.as_deref(), Some("rules[0].matcher.pattern"));
    assert!(report.warnings.is_empty());

    let user = test_pack(&rule("ip", r"\d{1,3}(?:\.\d{1,3}){3}"));
    let (ruleset, report) = compile_origins(&[(user, PackOrigin::Imported { signed: true })]);
    assert!(report.errors.is_empty(), "用户包：只告警");
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.code == PackIssueCode::RegexUnicodeClass)
    );
    assert_eq!(
        ruleset.test_text("example.test", "192.0.2.1").len(),
        1,
        "规则照常加载"
    );

    let builtin = test_pack(&rule("ip", r"^.*192\.0\.2\.1.*$"));
    let (_, report) = compile_origins(&[(builtin, PackOrigin::Builtin)]);
    assert!(issue(&report, PackIssueCode::RegexUnboundedRepeat).is_some());
    let user = test_pack(&rule("ip", r"^.*192\.0\.2\.1.*$"));
    let (_, report) = compile_origins(&[(user, PackOrigin::Imported { signed: true })]);
    assert!(report.errors.is_empty());
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.code == PackIssueCode::RegexUnboundedRepeat)
    );

    // 语义上等于“任意字符”的类不带上界：`[^\n]+`、`[\s\S]*`、`(?s:.)+`、`\S+`。
    // 取反的 Unicode Perl 类（`\W`、`\D`、`\S`）与 `\w`、`\d`、`\s` 同样处理。
    let user = test_pack(&rule("ip", r"192\.0\.2\.\W+"));
    let (_, report) = compile_origins(&[(user, PackOrigin::Imported { signed: true })]);
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.code == PackIssueCode::RegexUnicodeClass),
        "\\W"
    );
    let builtin = test_pack(&rule("ip", r"192\.0\.2\.\W+"));
    let (_, report) = compile_origins(&[(builtin, PackOrigin::Builtin)]);
    assert!(
        issue(&report, PackIssueCode::RegexUnicodeClass).is_some(),
        "内置包里 \\W 是错误"
    );
    for pattern in [r"[^\n]+192\.0\.2\.1", r"[\s\S]*192", r"(?s:.)+192"] {
        let user = test_pack(&rule("ip", pattern));
        let (_, report) = compile_origins(&[(user, PackOrigin::Imported { signed: true })]);
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| warning.code == PackIssueCode::RegexUnboundedRepeat),
            "{pattern}"
        );
    }
    for pattern in [
        r"(?-u:\s)*192\.0\.2\.1",
        r"\p{Han}*口令",
        r".{0,64}192\.0\.2\.1",
        r"[0-9A-Za-z_]+",
        r"[0-9]{1,3}(?:\.[0-9]{1,3}){3}",
    ] {
        let user = test_pack(&rule("ip", pattern));
        let (_, report) = compile_origins(&[(user, PackOrigin::Imported { signed: true })]);
        assert!(
            report.errors.is_empty()
                && report
                    .warnings
                    .iter()
                    .all(|warning| warning.code == PackIssueCode::MissingSamples),
            "{pattern}: {:?}",
            report.warnings
        );
        let builtin = test_pack(&rule("ip", pattern));
        let (_, report) = compile_origins(&[(builtin, PackOrigin::Builtin)]);
        assert!(report.errors.is_empty(), "{pattern}: {:?}", report.errors);
    }
}

#[test]
fn ext_004_backreference_and_lookaround_rejected() {
    for pattern in [r"(a)\1", r"(?<=x)y", r"(?!x)y", r"(?<x)y"] {
        let pack = test_pack(&format!(
            "{}[[rules]]\nid = \"ok\"\nname = \"ok\"\ncategory = \"network\"\nseverity = \"low\"\nproduces = \"ip\"\n[rules.matcher]\ntype = \"regex\"\npattern = \"192[.]0[.]2[.]1\"\n",
            rule("bad", pattern)
        ));
        let (ruleset, report) = compile(&[pack]);
        let found = issue(&report, PackIssueCode::RegexInvalid).expect("回溯引用与环视是编译错误");
        assert_eq!(found.rule.as_deref(), Some("bad"), "{pattern}");
        assert_eq!(found.field.as_deref(), Some("rules[0].matcher.pattern"));
        assert_eq!(report.errors.len(), 1, "{pattern}");
        assert_eq!(
            ruleset.test_text("example.test", "192.0.2.1").len(),
            1,
            "别的规则照常"
        );
    }
}

#[test]
fn ext_004_oversized_regex_rejected() {
    // 21 个字符的源码，编译后的程序超过用户包的 size_limit（512 KiB）。
    let pack = test_pack(&format!(
        "{}{}",
        rule("big", "(([a-z]{16}){16}){64}"),
        rule("ip", "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}")
    ));
    let started = Instant::now();
    let (ruleset, report) = compile(&[pack]);
    assert!(started.elapsed().as_secs() < 2);
    assert!(issue(&report, PackIssueCode::RegexTooBig).is_some());
    assert_eq!(report.errors.len(), 1);
    assert_eq!(ruleset.test_text("example.test", "192.0.2.1").len(), 1);
    // 嵌套深度超过 64。
    let deep = format!("{}192{}", "(".repeat(70), ")".repeat(70));
    let pack = test_pack(&rule("deep", &deep));
    let (_, report) = compile(&[pack]);
    assert!(
        issue(&report, PackIssueCode::RegexInvalid).is_some(),
        "nest_limit"
    );
}

#[test]
fn ext_004_user_pack_limits() {
    let limits = LoadLimits::USER;
    assert_eq!(limits.max_pack_bytes, 4 << 20);
    assert_eq!(limits.max_rules, 2_000);
    assert_eq!(limits.max_pattern_bytes, 4 << 10);
    assert_eq!(limits.max_terms, 100_000);
    assert_eq!(limits.max_term_bytes, 256);
    assert_eq!(limits.regex_size_limit, 512 << 10);
    assert_eq!(limits.dfa_size_limit, 1 << 20);
    assert_eq!(limits.nest_limit, 64);
    assert_eq!(limits.max_compiled_bytes, 32 << 20);

    // 文件大小：先查字节数，不解析。
    let big = format!(
        "format_version = 1\nid = \"example.big\"\nname = \"big\"\nversion = \"1.0.0\"\n# {}\nrules = []\n",
        "x".repeat(4 << 20)
    );
    let error = clairmap_rules::pack::parse_pack(&big, &limits)
        .err()
        .expect("加载失败");
    assert_eq!(error.code, PackIssueCode::TooLarge);
    let fits = format!(
        "format_version = 1\nid = \"example.big\"\nname = \"big\"\nversion = \"1.0.0\"\n# {}\nrules = []\n",
        "x".repeat((4 << 20) - 200)
    );
    assert!(clairmap_rules::pack::parse_pack(&fits, &limits).is_ok());

    // 规则数：2,000 条可以，2,001 条不行。
    let rules = |count: usize| {
        (0..count)
            .map(|index| rule(&format!("r{index}"), "192[.]0[.]2[.]1"))
            .collect::<String>()
    };
    assert!(clairmap_rules::pack::parse_pack(&format!("format_version = 1\nid = \"example.many\"\nname = \"many\"\nversion = \"1.0.0\"\n{}", rules(2_000)), &limits).is_ok());
    let error = clairmap_rules::pack::parse_pack(
        &format!(
            "format_version = 1\nid = \"example.many\"\nname = \"many\"\nversion = \"1.0.0\"\n{}",
            rules(2_001)
        ),
        &limits,
    )
    .err()
    .expect("加载失败");
    assert_eq!(error.code, PackIssueCode::TooManyRules);

    // 正则源码长度：4,096 字节可以，4,097 不行（只跳过那一条）。
    let fits = format!("192[.]0[.]2[.]1{}(|)()", "(?:)".repeat(1019));
    assert_eq!(fits.len(), 4096);
    let pack = test_pack(&format!(
        "{}{}",
        rule("fits", &fits),
        rule("ip", "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}")
    ));
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(
        ruleset.test_text("example.test/fits", "192.0.2.1").len(),
        1,
        "恰好 4,096 字节的正则照常用"
    );
    let long = format!("192[.]0[.]2[.]1{}(|)(|)", "(?:)".repeat(1019));
    assert_eq!(long.len(), 4097);
    let pack = test_pack(&format!(
        "{}{}",
        rule("long", &long),
        rule("ip", "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}")
    ));
    let (ruleset, report) = compile(&[pack]);
    let found = issue(&report, PackIssueCode::PatternTooLong).expect("超长正则");
    assert_eq!(found.field.as_deref(), Some("rules[0].matcher.pattern"));
    assert_eq!(
        ruleset.test_text("example.test", "192.0.2.1").len(),
        1,
        "别的规则照常"
    );

    // 关键词数：100,000 可以，100,001 不行；单个词条 256 字节可以，257 不行。
    let terms = |count: usize, term: &str| {
        let mut text = String::from(
            "[[rules]]\nid = \"kw\"\nname = \"kw\"\ncategory = \"identity\"\nseverity = \"low\"\nproduces = \"account\"\n[rules.matcher]\ntype = \"keywords\"\nterms = [\n",
        );
        for index in 0..count {
            text.push_str(&format!("\"{term}{index}\",\n"));
        }
        text.push_str("]\n");
        text
    };
    // 10 万个共享前缀的词条：构建要是线性的（LeftmostLongest 在 1.1.5 里是平方级的，要 200 多秒）。
    let started = Instant::now();
    let pack = test_pack(&terms(100_000, "u"));
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    let hits = ruleset.test_text("example.test", "u7 and u12345");
    let raws: Vec<&str> = hits.iter().map(|hit| hit.raw.as_str()).collect();
    assert_eq!(raws, ["u7", "u12345"]);
    let pack = test_pack(&terms(100_001, "u"));
    let (_, report) = compile(&[pack]);
    let found = issue(&report, PackIssueCode::TooManyTerms).expect("关键词数");
    assert_eq!(found.field.as_deref(), Some("rules[0].matcher.terms"));
    let pack = test_pack(&terms(1, &"a".repeat(255)));
    let (_, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let pack = test_pack(&terms(1, &"a".repeat(256)));
    let (_, report) = compile(&[pack]);
    assert!(issue(&report, PackIssueCode::TermTooLong).is_some());

    // YARA 源码：单条 ≤ 64 KiB，合计 ≤ 4 MiB。
    let yara = |source: &str| {
        format!(
            "[[rules]]\nid = \"y\"\nname = \"y\"\ncategory = \"classification\"\nseverity = \"info\"\ntags = [\"x\"]\n[rules.matcher]\ntype = \"yara\"\nsource = \"\"\"{source}\"\"\"\n"
        )
    };
    let pack = test_pack(&yara(&"a".repeat(65_536)));
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(ruleset.yara_rules().len(), 1);
    let pack = test_pack(&yara(&"a".repeat(65_537)));
    let (_, report) = compile(&[pack]);
    assert!(issue(&report, PackIssueCode::YaraTooLarge).is_some());
    let builtin_limits = LoadLimits::BUILTIN;
    assert_eq!(builtin_limits.regex_size_limit, 1 << 20);
    assert_eq!(builtin_limits.dfa_size_limit, 2 << 20);
}

#[test]
fn ext_004_redos_patterns_finish_within_budget() {
    // 线性时间引擎：灾难性回溯的模式对 1 MiB 的对抗输入也要在时限内结束。
    // 测试是不优化的构建、与其他测试并行跑，阈值放宽到 10 秒：指数级回溯根本跑不完，线性时间再慢也在几秒内。
    let input = "a".repeat(1 << 20);
    for (pattern, text) in [
        ("(a+)+$", input.as_str()),
        ("(a|aa)*b", input.as_str()),
        ("(x+x+)+y", "x".repeat(1 << 20).as_str()),
    ] {
        let pack = test_pack(&rule("redos", pattern));
        let started = Instant::now();
        let (ruleset, report) = compile(&[pack]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let extraction = lines(&ruleset, &[text]);
        let elapsed = started.elapsed();
        assert!(extraction.mentions.is_empty());
        assert!(
            elapsed < std::time::Duration::from_secs(10),
            "{pattern} 用了 {elapsed:?}"
        );
        assert!(issue(&report, PackIssueCode::RegexUnicodeClass).is_none());
    }
}

#[test]
fn ext_004_ungated_rules_are_listed_and_gated_rules_skip_blocks() {
    // 各规则产出的类型与值相称：不合法的值在规范化时会被丢掉，与门控无关。
    let pack = test_pack(&format!(
        "{}{}{}{}",
        rule_typed_with_samples(
            "ak",
            "access_key",
            "credential",
            "AKIA[0-9A-Z]{16}",
            "AKIA0123456789ABCDEF",
        ),
        rule_typed_with_samples(
            "short",
            "credential",
            "credential",
            "[^0-9A-Za-z]{6,}",
            "......"
        ),
        rule_typed_with_samples(
            "digits",
            "phone",
            "identity",
            "1[3-9][0-9]{9}",
            "13912345678"
        ),
        rule_typed_with_samples(
            "boundary",
            "ip",
            "network",
            "(?-u:\\b)(?:[0-9]{1,3}[.]){3}[0-9]{1,3}(?-u:\\b)",
            "192.0.2.1",
        )
    ));
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(
        report.ungated_rules,
        ["example.test/short"],
        "抽不出可用字面量的规则单独列出；号码类与地址类用开头两个字节进门控"
    );
    // 门控只决定跑不跑，不改变结果：有字面量的块与没有的块结果一致。
    assert_eq!(
        ruleset
            .test_text("example.test", "AKIA0123456789ABCDEF and 192.0.2.1")
            .len(),
        2,
        "AKIA 与地址各一条；标点规则在这段文本上没有命中"
    );
    let normalized: Vec<Option<String>> = ruleset
        .test_text("example.test", "AKIA0123456789ABCDEF and 192.0.2.1")
        .into_iter()
        .map(|hit| hit.normalized)
        .collect();
    assert_eq!(
        normalized,
        [
            Some("AKIA0123456789ABCDEF".to_string()),
            Some("192.0.2.1".to_string())
        ]
    );
    let hits = ruleset.test_text("example.test", "13912345678");
    assert_eq!(hits.len(), 1, "号码类照常命中");
    assert_eq!(hits[0].normalized.as_deref(), Some("+8613912345678"));
    assert_eq!(
        ruleset
            .test_text("example.test", "AKIA0123456789ABCDEF")
            .len(),
        1
    );
    let empty = test_pack("");
    let (_, report) = compile(&[empty]);
    assert!(report.ungated_rules.is_empty());
}

#[test]
fn ext_005_unknown_attribute_value_warns() {
    let pack = test_pack(
        r#"
[[rules]]
id = "pw"
name = "pw"
category = "credential"
severity = "high"
produces = "credential"
tags = ["whatever"]
[rules.matcher]
type = "regex"
pattern = "(?i)password[ \t]*=[ \t]*(?P<v>[^ \t\r\n]+)"
[[rules.attributes]]
name = "credential_kind"
value = "bogus"
[[rules.attributes]]
name = "zone"
value = "x"
[[rules.attributes]]
name = "credential_kind"
value = "password"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(
        report.errors.is_empty(),
        "词表外只告警：{:?}",
        report.errors
    );
    let value = issue(&report, PackIssueCode::UnknownAttributeValue).expect("取值不在词表");
    assert_eq!(value.field.as_deref(), Some("rules[0].attributes[0].value"));
    let name = issue(&report, PackIssueCode::UnknownAttribute).expect("属性名不在词表");
    assert_eq!(name.field.as_deref(), Some("rules[0].attributes[1].name"));
    assert!(
        issue(&report, PackIssueCode::UnknownTag).is_none(),
        "词表没有标签表时不检查标签"
    );
    // 词表外的属性照样附在提及上（告警不拒绝）。
    let extraction = lines(&ruleset, &["password = Admin@123"]);
    assert_eq!(extraction.mentions.len(), 1);
    assert_eq!(
        attr(&extraction.mentions[0].attributes, "credential_kind"),
        Some("bogus")
    );
    assert_eq!(attr(&extraction.mentions[0].attributes, "zone"), Some("x"));
}

#[test]
fn ext_005_missing_samples_warn() {
    let pack = test_pack(&format!(
        "{}{}",
        rule("ip", "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"),
        r#"
[[rules]]
id = "half"
name = "half"
category = "network"
severity = "low"
produces = "ip"
[rules.matcher]
type = "regex"
pattern = "198[.]51[.]100[.][0-9]+"
[[rules.examples.positive]]
text = "198.51.100.1"
"#
    ));
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty());
    let missing = report
        .warnings
        .iter()
        .filter(|warning| warning.code == PackIssueCode::MissingSamples)
        .map(|warning| warning.rule.clone().expect("带规则 ID"))
        .collect::<Vec<_>>();
    assert_eq!(missing, ["ip", "half"], "按规则顺序");
    assert!(
        ruleset.run_samples("example.test").failed.is_empty(),
        "只缺样例不算样例失败"
    );
}

#[test]
fn ext_005_failing_sample_reported() {
    let pack = test_pack(
        r#"
[[example_ranges]]
type = "ip"
method = "cidr"
value = "192.0.2.0/24"
description = "RFC 5737 文档地址段"
[[rules]]
id = "ip"
name = "ip"
category = "network"
severity = "low"
produces = "ip"
[rules.matcher]
type = "regex"
pattern = "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"
[[rules.examples.positive]]
text = "no address"
[[rules.examples.positive]]
text = "a 192.0.2.1 b"
expect = "192.0.2.1"
[[rules.examples.positive]]
text = "192.0.2.1"
expect_type = "domain"
[[rules.examples.positive]]
text = "192.0.2.1"
expect_normalized = "192.0.2.1"
[[rules.examples.positive]]
text = "192.0.2.1"
expect_example = false
[[rules.examples.positive]]
text = "198.51.100.7"
expect_example = true
[[rules.examples.positive]]
text = "192.0.2.1"
expect_attributes = [{ name = "scope", value = "doc_example" }]
[[rules.examples.negative]]
text = "192.0.2.9"
[[rules.examples.negative]]
text = "nothing"
[[rules]]
id = "kv"
name = "kv"
category = "credential"
severity = "high"
produces = "credential"
[rules.matcher]
type = "key_value"
keys = ["password"]
[[rules.examples.positive]]
text = "password = Admin@123"
expect = "Admin@123"
[[rules.examples.negative]]
text = "username = root"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let samples = ruleset.run_samples("example.test/ip");
    assert_eq!(
        samples.passed, 3,
        "负样例“nothing”、一条各项都对的正样例、一条只核对规范值的正样例"
    );
    let failures: Vec<(u32, bool, SampleFailureKind)> = samples
        .failed
        .iter()
        .map(|failure| (failure.index, failure.positive, failure.kind))
        .collect();
    assert_eq!(
        failures,
        [
            (0, true, SampleFailureKind::Missed),
            (2, true, SampleFailureKind::WrongType),
            (4, true, SampleFailureKind::WrongExample),
            (5, true, SampleFailureKind::WrongExample),
            (6, true, SampleFailureKind::WrongAttributes),
            (0, false, SampleFailureKind::Unexpected),
        ]
    );
    assert!(
        samples
            .failed
            .iter()
            .all(|failure| failure.rule == "example.test/ip")
    );
    // 整个包：键值规则的样例按 `键 = 值` 拆。
    let samples = ruleset.run_samples("example.test");
    assert_eq!(samples.passed, 5);
    assert_eq!(samples.failed.len(), 6);
    // 只跑一条规则。
    assert!(ruleset.run_samples("example.test/kv").failed.is_empty());
}

#[test]
fn ext_005_samples_check_nested_and_tags() {
    let pack = test_pack(
        r#"
[[rules]]
id = "conn"
name = "conn"
category = "credential"
severity = "high"
produces = "connection_string"
[rules.matcher]
type = "regex"
pattern = "[a-z]+://(?P<host>[0-9A-Za-z.-]+):(?P<port>[0-9]{2,5})"
[[rules.nested]]
type = "service"
group = "port"
relation = "points_to"
[[rules.examples.positive]]
text = "mysql://192.0.2.5:3306"
expect = "mysql://192.0.2.5:3306"
expect_nested = [{ type = "service", value = "3306" }]
[[rules.examples.positive]]
text = "mysql://192.0.2.5:3306"
expect_nested = [{ type = "service", value = "3307" }]
[[rules]]
id = "classify"
name = "classify"
category = "classification"
severity = "info"
tags = ["confidential"]
[rules.matcher]
type = "keywords"
terms = ["机密"]
[[rules.examples.positive]]
text = "内部机密"
[[rules.examples.negative]]
text = "公开"
"#,
    );
    let (ruleset, report) = compile(&[pack]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let samples = ruleset.run_samples("example.test");
    assert_eq!(samples.passed, 3);
    assert_eq!(samples.failed.len(), 1);
    assert_eq!(samples.failed[0].rule, "example.test/conn");
    assert_eq!(samples.failed[0].index, 1);
    assert_eq!(samples.failed[0].kind, SampleFailureKind::WrongNested);
}

#[test]
fn ext_005_reserved_namespace_and_engine_version() {
    let pack = test_pack_as(
        "clairmap.fake",
        &rule("ip", "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"),
    );
    // 没有签名的导入包冒用 clairmap. 前缀：拒绝。
    let (ruleset, report) =
        compile_origins(&[(pack.clone(), PackOrigin::Imported { signed: false })]);
    let found = issue(&report, PackIssueCode::ReservedNamespace).expect("保留前缀");
    assert_eq!(found.field.as_deref(), Some("id"));
    assert!(ruleset.test_text("clairmap.fake", "192.0.2.1").is_empty());
    // 有签名或内置：照常。
    let (ruleset, report) =
        compile_origins(&[(pack.clone(), PackOrigin::Imported { signed: true })]);
    assert!(report.errors.is_empty());
    assert_eq!(ruleset.test_text("clairmap.fake", "192.0.2.1").len(), 1);
    let (ruleset, report) = compile_origins(&[(pack, PackOrigin::Builtin)]);
    assert!(report.errors.is_empty());
    assert_eq!(ruleset.test_text("clairmap.fake", "192.0.2.1").len(), 1);
    // min_engine 高于当前引擎：加载失败。
    let text = "format_version = 1\nid = \"example.new\"\nname = \"new\"\nversion = \"1.0.0\"\nmin_engine = 2\nrules = []\n";
    let error = clairmap_rules::pack::parse_pack(text, &LoadLimits::USER)
        .err()
        .expect("加载失败");
    assert_eq!(error.code, PackIssueCode::EngineTooOld);
    assert_eq!(clairmap_rules::ENGINE_VERSION, 1);
}

#[test]
fn ext_005_fingerprint_changes_with_pack_version_and_disabled_rules() {
    let rules = rule("ip", "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}");
    let v1 = test_pack_versioned("example.test", "1.0.0", &rules);
    let v2 = test_pack_versioned("example.test", "1.0.1", &rules);
    let base = compile(std::slice::from_ref(&v1)).0.fingerprint();
    assert_eq!(
        base,
        compile(std::slice::from_ref(&v1)).0.fingerprint(),
        "同样的输入指纹相同"
    );
    assert_ne!(base, compile(&[v2]).0.fingerprint(), "包版本");
    // 只改注释或空白：结构摘要不变，指纹不变。
    let commented = clairmap_rules::pack::parse_pack(
        &format!("format_version = 1\nid = \"example.test\"\nname = \"test\"\nversion = \"1.0.0\"\n# 注释\n\n{}", rules.replace("severity = \"low\"", "severity = \"low\"  ")),
        &LoadLimits::USER,
    )
    .unwrap();
    assert_eq!(
        base,
        compile(&[commented]).0.fingerprint(),
        "文本变了但结构没变"
    );
    // 改规则内容（停用后指纹里没有它）。
    let other = test_pack_versioned(
        "example.test",
        "1.0.0",
        &rule("ip", "198[.]51[.]100[.][0-9]+"),
    );
    assert_ne!(
        base,
        compile(std::slice::from_ref(&other)).0.fingerprint(),
        "规则内容"
    );
    let disabled_rule = disabled(&["example.test/ip"]);
    let fingerprint_disabled = compile_with(
        &[(v1.clone(), PackOrigin::Imported { signed: true })],
        &disabled_rule,
        Vec::new(),
    )
    .0
    .fingerprint();
    assert_ne!(base, fingerprint_disabled, "停用清单进了指纹");
    assert_ne!(
        fingerprint_disabled,
        compile_with(
            &[(other, PackOrigin::Imported { signed: true })],
            &disabled_rule,
            Vec::new()
        )
        .0
        .fingerprint(),
        "包的结构摘要覆盖整包，停用的规则也算"
    );
    let disabled_pack = disabled(&["example.test"]);
    assert_ne!(
        base,
        compile_with(
            &[(v1.clone(), PackOrigin::Imported { signed: true })],
            &disabled_pack,
            Vec::new()
        )
        .0
        .fingerprint()
    );
    assert_ne!(
        fingerprint_disabled,
        compile_with(
            &[(v1, PackOrigin::Imported { signed: true })],
            &disabled_pack,
            Vec::new()
        )
        .0
        .fingerprint(),
        "停用整包与停用一条规则不同"
    );
    // 不存在的停用项不进指纹。
    let noop = disabled(&["example.nope"]);
    assert_eq!(
        base,
        compile_with(
            &[(
                test_pack_versioned("example.test", "1.0.0", &rules),
                PackOrigin::Imported { signed: true }
            )],
            &noop,
            Vec::new()
        )
        .0
        .fingerprint()
    );
    // 规则自身 enabled = false。
    let off = test_pack(
        &rules
            .replace("produces = \"ip\"", "produces = \"ip\"\nenabled = false")
            .to_string(),
    );
    assert_ne!(base, compile(&[off]).0.fingerprint());
    // 顺序无关；多个包。
    let a = test_pack_as("example.a", &rules);
    let b = test_pack_as("example.b", &rules);
    assert_eq!(
        compile(&[a.clone(), b.clone()]).0.fingerprint(),
        compile(&[b, a]).0.fingerprint()
    );
    assert_ne!(
        compile(&[test_pack_versioned("example.test", "1.0.0", &rules), b2()])
            .0
            .fingerprint(),
        base
    );
}

fn b2() -> clairmap_contracts::rulepack::RulePack {
    test_pack_as("example.b", &rule("ip", "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"))
}

#[test]
fn ext_005_fingerprint_covers_dictionaries_and_engine_revision() {
    let rules = rule("ip", "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}");
    let pack = test_pack_versioned("example.test", "1.0.0", &rules);
    let origin = PackOrigin::Imported { signed: true };
    let none = compile_with(
        &[(pack.clone(), origin)],
        &std::collections::BTreeSet::new(),
        Vec::new(),
    )
    .0
    .fingerprint();
    let dictionary = dictionary(
        "format_version = 1\nid = \"example.words\"\nname = \"words\"\nversion = \"1.0.0\"\nkind = \"keywords\"\nproduces = \"account\"\n[[entries]]\nkey = \"root\"\n",
    );
    let some = compile_with(
        &[(pack.clone(), origin)],
        &std::collections::BTreeSet::new(),
        vec![dictionary.clone()],
    )
    .0
    .fingerprint();
    assert_ne!(none, some, "词典进了指纹");
    let mut changed = dictionary;
    changed.version = "1.0.1".into();
    assert_ne!(
        some,
        compile_with(
            &[(pack, origin)],
            &std::collections::BTreeSet::new(),
            vec![changed]
        )
        .0
        .fingerprint()
    );
    assert_eq!(clairmap_rules::ENGINE_REVISION, 16);
    assert_eq!(
        clairmap_rules::ids::engine_extractor(),
        format!(
            "{}@{}",
            clairmap_rules::ENGINE_ID,
            clairmap_rules::ENGINE_VERSION
        )
    );
}

#[test]
fn ext_005_disabled_rules_do_not_run() {
    let origin = PackOrigin::Imported { signed: true };
    let pack = test_pack_as(
        "example.test",
        &format!(
            "{}[[rules]]\nid = \"off\"\nname = \"off\"\ncategory = \"network\"\nseverity = \"low\"\nproduces = \"ip\"\nenabled = false\n[rules.matcher]\ntype = \"regex\"\npattern = \"198[.]51[.]100[.][0-9]+\"\n",
            rule("ip", "192[.]0[.]2[.][0-9]+")
        ),
    );
    let (ruleset, _) = compile_with(
        &[(pack.clone(), origin)],
        &std::collections::BTreeSet::new(),
        Vec::new(),
    );
    let extraction = lines(&ruleset, &["192.0.2.1 198.51.100.7"]);
    assert_eq!(extraction.mentions.len(), 1, "规则自身 enabled = false");
    assert_eq!(extraction.mentions[0].raw, "192.0.2.1");
    // 停用一条规则。
    let other = test_pack_as(
        "example.other",
        &rule("doc_range", "198[.]51[.]100[.][0-9]+"),
    );
    let (ruleset, _) = compile_with(
        &[(pack.clone(), origin), (other, origin)],
        &disabled(&["example.test/ip"]),
        Vec::new(),
    );
    let extraction = lines(&ruleset, &["192.0.2.1 198.51.100.7"]);
    assert_eq!(extraction.mentions.len(), 1);
    assert_eq!(extraction.mentions[0].rule, "example.other/doc_range");
    // 停用整包。
    let (ruleset, _) = compile_with(&[(pack, origin)], &disabled(&["example.test"]), Vec::new());
    assert!(lines(&ruleset, &["192.0.2.1"]).mentions.is_empty());
    // rule test 与样例照常跑停用的规则。
    let (ruleset, _) = compile_with(
        &[(
            test_pack_as("example.test", &rule("ip", "192[.]0[.]2[.]1")),
            origin,
        )],
        &disabled(&["example.test/ip"]),
        Vec::new(),
    );
    assert_eq!(ruleset.test_text("example.test/ip", "192.0.2.1").len(), 1);
    assert!(
        ruleset.run_samples("example.test/ip").failed.is_empty(),
        "停用的规则照样跑样例（这条没有样例）"
    );
}

#[test]
fn ext_005_test_text_reports_hits() {
    let pack = test_pack(
        r#"
[[rules]]
id = "ip"
name = "ip"
category = "network"
severity = "low"
produces = "ip"
tags = ["network"]
[rules.matcher]
type = "regex"
pattern = "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"
[[rules]]
id = "password"
name = "password"
category = "credential"
severity = "high"
produces = "credential"
[rules.matcher]
type = "key_value"
keys = ["password"]
"#,
    );
    let (ruleset, _) = compile(&[pack]);
    let hits = ruleset.test_text("example.test", "192.0.2.1 then 192.0.2.9");
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].raw, "192.0.2.1");
    assert_eq!(
        hits[0].entity_type,
        Some(clairmap_contracts::ontology::EntityType::Ip)
    );
    assert_eq!(hits[0].block_id.as_deref(), Some("blk_sample"));
    assert_eq!(
        hits[0].span,
        clairmap_contracts::common::Span { start: 0, end: 9 }
    );
    assert_eq!(hits[0].tags, ["network"]);
    assert_eq!(hits[0].normalized.as_deref(), Some("192.0.2.1"));
    assert!(near(hits[0].confidence, 0.4));
    assert_eq!(ruleset.test_text("example.test/ip", "192.0.2.1").len(), 1);
    assert!(ruleset.test_text("example.nope", "192.0.2.1").is_empty());
    // 文本像 `键 = 值` 而目标是键值规则时按 key_value 块跑。
    assert_eq!(
        ruleset
            .test_text("example.test/password", "password = Admin@123")
            .len(),
        1
    );
    let hit = &ruleset.test_text("example.test/password", "password = Admin@123")[0];
    assert_eq!(hit.raw, "Admin@123");
    assert!(
        ruleset
            .test_text("example.test/ip", "192.0.2.1 = x")
            .is_empty()
            || ruleset.test_text("example.test/ip", "192.0.2.1 = x")[0].raw == "192.0.2.1"
    );
}

/// L0 的置信度刻意最低；即使同一提及被更高置信度的放宽规则命中，结果也不能被改写。
#[test]
fn ext_005_relax_levels_keep_l0_and_prefer_the_lowest_candidate_level() {
    use clairmap_contracts::rulepack::RelaxLevel;
    use clairmap_rules::engine::{Budget, DocInput, RulesetInput, compile_with_level};

    let mut pack = test_pack(&format!(
        "{}{}{}",
        rule("strict", "192[.]0[.]2[.]1"),
        rule("contextual", "192[.]0[.]2[.][12]"),
        rule("shape", "192[.]0[.]2[.][123]"),
    ));
    pack.rules[1].relax_level = Some(RelaxLevel::L1);
    pack.rules[1].confidence = Some(0.8);
    pack.rules[2].relax_level = Some(RelaxLevel::L2);
    pack.rules[2].confidence = Some(1.0);
    let blocks = [
        InputBlock::paragraph("blk_0", "192.0.2.1"),
        InputBlock::paragraph("blk_1", "192.0.2.2"),
        InputBlock::paragraph("blk_2", "192.0.2.3"),
    ];
    let vocabulary = vocabulary();
    let disabled = std::collections::BTreeSet::new();
    let input = || RulesetInput {
        packs: vec![(pack.clone(), PackOrigin::Imported { signed: true })],
        disabled: &disabled,
        dictionaries: Vec::new(),
        registry: None,
        vocabulary: &vocabulary,
        limits_user: LoadLimits::USER,
    };
    let doc = || DocInput {
        document_id: "doc_test".into(),
    };
    let budget = Budget {
        deadline: None,
        max_mentions: 10,
    };
    let (l0, _) = compile_with_level(input(), RelaxLevel::L0);
    assert!(l0.begin_relaxed(doc(), budget).is_none());
    let strict = run(&l0, &blocks);
    assert_eq!(strict.mentions.len(), 1);
    let mut last_fingerprint = l0.fingerprint();
    for (level, expected) in [
        (RelaxLevel::L1, &[RelaxLevel::L1][..]),
        (RelaxLevel::L2, &[RelaxLevel::L1, RelaxLevel::L2][..]),
    ] {
        let (rules, report) = compile_with_level(input(), level);
        assert!(report.errors.is_empty());
        assert_ne!(rules.fingerprint(), last_fingerprint);
        last_fingerprint = rules.fingerprint();
        assert!(run(&rules, &blocks) == strict);
        let mut relaxed = rules.begin_relaxed(doc(), budget).expect("放宽会话");
        for (seq, block) in blocks.iter().enumerate() {
            relaxed.feed(&block.block_input(seq as u32)).expect("喂块");
        }
        let result = relaxed.finish(&strict.mentions).expect("结束候选会话");
        assert!(!result.truncated);
        assert_eq!(
            result
                .candidates
                .iter()
                .map(|entry| entry.level)
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(result.candidates[0].mention.block_id, "blk_1");
        assert_eq!(result.candidates[0].mention.rule, "example.test/contextual");
        assert!(
            result
                .candidates
                .iter()
                .all(|entry| entry.mention.id != strict.mentions[0].id)
        );

        let mut small = rules
            .begin_relaxed(
                doc(),
                Budget {
                    max_mentions: 1,
                    ..budget
                },
            )
            .expect("放宽会话");
        for (seq, block) in blocks.iter().enumerate() {
            small.feed(&block.block_input(seq as u32)).expect("喂块");
        }
        let small = small.finish(&strict.mentions).expect("结束");
        assert!(small.truncated);
        assert!(
            small.candidates.is_empty(),
            "L1 被严格重复挤满时，不能直接把 L2 当作最小级别"
        );

        let past = Instant::now() - std::time::Duration::from_secs(1);
        let timed = rules
            .begin_relaxed(
                doc(),
                Budget {
                    deadline: Some(past),
                    ..budget
                },
            )
            .expect("放宽会话");
        assert!(matches!(
            timed.finish(&strict.mentions),
            Err(clairmap_rules::engine::ExtractError::Timeout)
        ));
    }
}

#[test]
fn ext_004_relaxed_budget_failure_does_not_displace_strict_rules_or_dictionary() {
    use clairmap_contracts::rulepack::{Matcher, RelaxLevel};
    use clairmap_rules::engine::{RulesetInput, compile_with_level};

    let mut pack = test_pack(&rule("strict", "192[.]0[.]2[.]1"));
    let strict = pack.rules[0].clone();
    let mut costly = strict.clone();
    costly.id = "costly".into();
    costly.relax_level = Some(RelaxLevel::L1);
    costly.matcher = Matcher::Regex {
        pattern: "(([a-z]{16}){16}){64}".into(),
        value_group: None,
    };
    let mut referenced = strict;
    referenced.id = "referenced".into();
    referenced.relax_level = Some(RelaxLevel::L2);
    referenced.matcher = Matcher::Keywords {
        terms: Vec::new(),
        dictionary: Some("example.words".into()),
        case_insensitive: false,
        whole_word: false,
    };
    let words = dictionary(
        "format_version = 1\nid = 'example.words'\nname = 'words'\nversion = '1.0.0'\nkind = 'keywords'\nproduces = 'account'\n[[entries]]\nkey = 'samplelocal'\n",
    );
    let vocabulary = vocabulary();
    let disabled = std::collections::BTreeSet::new();
    let input = |pack| RulesetInput {
        packs: vec![(pack, PackOrigin::Imported { signed: true })],
        disabled: &disabled,
        dictionaries: vec![words.clone()],
        registry: None,
        vocabulary: &vocabulary,
        limits_user: LoadLimits {
            max_compiled_bytes: 128 << 10,
            ..LoadLimits::USER
        },
    };
    let (prior, report) = compile_with_level(input(pack.clone()), RelaxLevel::L0);
    assert!(report.errors.is_empty());
    pack.rules.extend([costly, referenced]);
    let (l0, report) = compile_with_level(input(pack.clone()), RelaxLevel::L0);
    assert!(report.errors.is_empty());
    assert_eq!(prior.fingerprint(), l0.fingerprint());
    let (l2, report) = compile_with_level(input(pack), RelaxLevel::L2);
    assert!(
        report
            .errors
            .iter()
            .any(|issue| issue.code == PackIssueCode::PackOverBudget)
    );
    let blocks = [InputBlock::paragraph("blk_0", "192.0.2.1 samplelocal")];
    let before = run(&prior, &blocks);
    assert_eq!(before.mentions.len(), 2);
    assert!(before == run(&l2, &blocks));
}

#[test]
fn ext_005_describes_requires_an_l0_secret_regex_and_existing_groups() {
    let spec = || clairmap_contracts::rulepack::Describes {
        target_group: "target".into(),
        class_group: "class".into(),
        purpose_group: None,
    };
    let mut base = test_pack(&rule(
        "description",
        r"(?P<target>store) (?P<class>DBA) (?P<value>Demo)",
    ));
    base.rules[0].describes = Some(spec());
    let (_, report) = compile_origins(&[(base.clone(), PackOrigin::Builtin)]);
    assert!(issue(&report, PackIssueCode::Schema).is_some());
    base.rules[0].produces = Some(clairmap_contracts::ontology::EntityType::Credential);
    let (_, report) = compile_origins(&[(base.clone(), PackOrigin::Builtin)]);
    assert!(report.errors.is_empty());
    base.rules[0].describes.as_mut().unwrap().purpose_group = Some("absent".into());
    let (_, report) = compile_origins(&[(base.clone(), PackOrigin::Builtin)]);
    assert!(issue(&report, PackIssueCode::ValueGroupMissing).is_some());
    base.rules[0].describes = Some(spec());
    base.rules[0].relax_level = Some(clairmap_contracts::rulepack::RelaxLevel::L1);
    let (_, report) = clairmap_rules::engine::compile_with_level(
        clairmap_rules::engine::RulesetInput {
            packs: vec![(base, PackOrigin::Builtin)],
            disabled: &Default::default(),
            dictionaries: Vec::new(),
            registry: None,
            vocabulary: &vocabulary(),
            limits_user: LoadLimits::USER,
        },
        clairmap_contracts::rulepack::RelaxLevel::L1,
    );
    assert!(issue(&report, PackIssueCode::Schema).is_some());
}
