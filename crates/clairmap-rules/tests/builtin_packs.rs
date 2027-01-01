//! 内置规则包的契约解析、加载告警、样例执行与类型覆盖（EXT-002、EXT-005、EXT-006）。
//!
//! 三个测试都是泛型的：遍历 [`clairmap_rules::builtin::packs`] 里的全部内置包，8b 加包后不用改。
//! 失败信息只带包 ID、规则 ID、样例下标与失败种类，不带样例文本（SEC-006、LOG-004）。

use std::collections::BTreeSet;

use clairmap_contracts::dictionary::{Dictionary, PlatformRegistry, Vocabulary};
use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rulepack::{Matcher, RULE_PACK_VERSION, RelaxLevel, RulePack};
use clairmap_rules::builtin;
use clairmap_rules::engine::{Budget, Ruleset, RulesetInput, compile, compile_with_level};
use clairmap_rules::pack::{LoadLimits, LoadReport, PackOrigin, parse_pack};

mod common;

/// 按内置限额解析全部内置包。
fn parsed_packs() -> Vec<(RulePack, PackOrigin)> {
    builtin::packs()
        .iter()
        .map(|(file, text)| {
            let pack = parse_pack(text, &LoadLimits::BUILTIN).unwrap_or_else(|issue| {
                panic!("{file} 不能按契约解析：{issue:?}");
            });
            (pack, PackOrigin::Builtin)
        })
        .collect()
}

fn builtin_vocabulary() -> Vocabulary {
    toml::from_str(builtin::vocabulary()).expect("内置词表能按契约解析")
}

fn builtin_registry() -> PlatformRegistry {
    toml::from_str(builtin::registry()).expect("平台注册表能按契约解析")
}

fn builtin_dictionaries() -> Vec<Dictionary> {
    builtin::dictionaries()
        .iter()
        .map(|(file, text)| {
            toml::from_str(text).unwrap_or_else(|error| panic!("{file} 不能按契约解析：{error}"))
        })
        .collect()
}

/// 编译全部内置包（与核心的加载路径一致：内置来源、无停用项）。
fn compiled_at(max_level: RelaxLevel) -> (Ruleset, LoadReport) {
    compiled_with(parsed_packs(), &BTreeSet::new(), max_level)
}

fn compiled_with(
    packs: Vec<(RulePack, PackOrigin)>,
    disabled: &BTreeSet<String>,
    max_level: RelaxLevel,
) -> (Ruleset, LoadReport) {
    let vocabulary = builtin_vocabulary();
    compile_with_level(
        RulesetInput {
            packs,
            disabled,
            dictionaries: builtin_dictionaries(),
            registry: Some(builtin_registry()),
            vocabulary: &vocabulary,
            limits_user: LoadLimits::USER,
        },
        max_level,
    )
}

fn compiled() -> (Ruleset, LoadReport) {
    compiled_at(RelaxLevel::L0)
}

fn sample_count(pack: &RulePack) -> u32 {
    pack.rules
        .iter()
        .map(|rule| (rule.examples.positive.len() + rule.examples.negative.len()) as u32)
        .sum()
}

/// 只做解析与数据形态检查：每个包能按契约解析、ID 与文件名一致、每条规则的正则与排除模式能按
/// 内置限额编译（V3：size_limit 1 MiB、dfa_size_limit 2 MiB）、每条规则至少 2 个正例与 2 个负例。
/// 引擎与校验器未实现时也能运行。
#[test]
fn ext_005_builtin_packs_parse_by_contract() {
    let mut ids = BTreeSet::new();
    let mut regex_errors = Vec::new();
    for (file, text) in builtin::packs() {
        let pack = parse_pack(text, &LoadLimits::BUILTIN)
            .unwrap_or_else(|issue| panic!("{file} 不能按契约解析：{issue:?}"));
        let expected_id = file
            .strip_suffix(".rules.toml")
            .unwrap_or_else(|| panic!("{file} 的文件名应以 .rules.toml 结尾"));
        assert_eq!(pack.id, expected_id, "{file} 的包 ID 与文件名不一致");
        assert_eq!(pack.format_version, RULE_PACK_VERSION, "{file}");
        let version = match pack.id.as_str() {
            "clairmap.credential" => "1.0.1",
            "clairmap.mobile" => "1.1.0",
            _ => "1.0.0",
        };
        assert_eq!(pack.version, version, "{file}");
        assert!(ids.insert(pack.id.clone()), "包 ID 重复：{}", pack.id);

        let mut rule_ids = BTreeSet::new();
        for rule in &pack.rules {
            assert!(
                rule_ids.insert(rule.id.clone()),
                "{file} 的规则 ID 重复：{}",
                rule.id
            );
            assert!(
                rule.examples.positive.len() >= 2,
                "{file} 的规则 {} 少于 2 个正样例",
                rule.id
            );
            assert!(
                rule.examples.negative.len() >= 2,
                "{file} 的规则 {} 少于 2 个负样例",
                rule.id
            );
            let mut check = |kind: &str, pattern: &str| {
                if let Err(error) = regex::RegexBuilder::new(pattern)
                    .size_limit(LoadLimits::BUILTIN.regex_size_limit)
                    .dfa_size_limit(LoadLimits::BUILTIN.dfa_size_limit)
                    .nest_limit(LoadLimits::BUILTIN.nest_limit)
                    .build()
                {
                    regex_errors.push(format!(
                        "{file} 的规则 {} 的{kind}不能编译：{error}",
                        rule.id
                    ));
                }
            };
            if let Matcher::Regex { pattern, .. } = &rule.matcher {
                check("正则", pattern);
            }
            for exclude in &rule.exclude {
                check("排除模式", exclude);
            }
        }
    }
    assert!(regex_errors.is_empty(), "{}", regex_errors.join("\n"));
}

/// EXT-002 / EXT-005：全部内置包的样例必须通过。失败时列出包 / 规则 / 样例序号 / 失败种类，
/// 不打印样例文本。每个包的样例都要真的执行过（引擎的骨架没有跑样例时这个断言会失败）。
#[test]
fn ext_002_builtin_rule_samples_pass() {
    let (ruleset, report) = compiled_at(RelaxLevel::L2);
    assert!(report.errors.is_empty(), "加载错误：{:?}", report.errors);

    let mut failures = Vec::new();
    for (pack, _) in parsed_packs() {
        let expected = sample_count(&pack);
        let outcome = ruleset.run_samples(&pack.id);
        assert_eq!(
            outcome.passed + outcome.failed.len() as u32,
            expected,
            "{} 的样例没有全部执行（期望 {}，实际通过 {}、失败 {}）",
            pack.id,
            expected,
            outcome.passed,
            outcome.failed.len()
        );
        failures.extend(
            outcome
                .failed
                .into_iter()
                .map(|failure| (pack.id.clone(), failure)),
        );
    }

    let described: Vec<String> = failures
        .iter()
        .map(|(pack_id, failure)| {
            format!(
                "包 {pack_id} / 规则 {} / {}{} / 失败种类 {:?}",
                failure.rule,
                if failure.positive {
                    "正样例"
                } else {
                    "负样例"
                },
                failure.index,
                failure.kind
            )
        })
        .collect();
    assert!(described.is_empty(), "样例失败：\n{}", described.join("\n"));
}

/// EXT-005：内置包加载零告警（词表、样例齐全、规则 ID、限额等）。
#[test]
fn ext_005_builtin_packs_have_no_load_warnings() {
    let (_, report) = compiled_at(RelaxLevel::L2);
    assert!(
        report.errors.is_empty(),
        "内置包加载错误：{:?}",
        report.errors
    );
    assert!(
        report.warnings.is_empty(),
        "内置包加载告警：{:?}",
        report.warnings
    );
}

/// EXT-006：本轨道负责的核心类型各有至少一条启用的规则。
#[test]
fn ext_006_core_types_have_rules() {
    let required: BTreeSet<EntityType> = [
        EntityType::Ip,
        EntityType::Cidr,
        EntityType::Domain,
        EntityType::Url,
        EntityType::Mac,
        EntityType::IdCard,
        EntityType::Phone,
        EntityType::Email,
        EntityType::BankCard,
        EntityType::Credential,
        EntityType::PrivateKey,
        EntityType::AccessKey,
        EntityType::ConnectionString,
        EntityType::PasswordHash,
        EntityType::Uscc,
    ]
    .into_iter()
    .collect();

    let mut covered = BTreeSet::new();
    for (pack, _) in parsed_packs() {
        for rule in &pack.rules {
            if rule.enabled
                && rule.relax_level.unwrap_or_default() == RelaxLevel::L0
                && let Some(entity_type) = rule.produces
            {
                covered.insert(entity_type);
            }
        }
    }

    let missing: Vec<&EntityType> = required.difference(&covered).collect();
    assert!(
        missing.is_empty(),
        "以下核心类型没有启用的规则：{:?}",
        missing
    );
}

/// EXT-006：切片 8b 新增的 M1 类型（服务、路径、应用与账号类、九个新类型）各有至少一条启用的规则。
#[test]
fn ext_006_m1_new_types_have_rules() {
    let required: BTreeSet<EntityType> = [
        EntityType::Service,
        EntityType::WebPath,
        EntityType::MobileApp,
        EntityType::MiniProgram,
        EntityType::OfficialAccount,
        EntityType::Person,
        EntityType::Account,
        EntityType::Host,
        EntityType::Organization,
        EntityType::BusinessSystem,
        EntityType::Department,
        EntityType::Certificate,
    ]
    .into_iter()
    .collect();

    let mut covered = BTreeSet::new();
    for (pack, _) in parsed_packs() {
        for rule in &pack.rules {
            if rule.enabled
                && rule.relax_level.unwrap_or_default() == RelaxLevel::L0
                && let Some(entity_type) = rule.produces
            {
                covered.insert(entity_type);
            }
        }
    }

    let missing: Vec<&EntityType> = required.difference(&covered).collect();
    assert!(
        missing.is_empty(),
        "以下新类型没有启用的规则：{:?}",
        missing
    );
}

/// `cred.url-userinfo-password` 兜住 `net.url` 丢掉的情形：userinfo 的口令里有 `#` 时整条 URL 判不合法，
/// 嵌套的 credential 跟着没有；这条规则不挂 url 校验器，照常产出。口令里没有 `#` 时两条规则命中同一区间、同一类型，
/// 只留一条。只有用户名、没有口令的 URL 不产出 credential。
#[test]
fn ext_002_url_password_survives_hash_in_userinfo() {
    let (ruleset, _) = compiled();
    let text = "取流地址 rtsp://cam_demo:Cam#Demo2026x@example.com:554/Streaming/Channels/101";
    let extraction = common::lines(&ruleset, &[text]);
    let credentials: Vec<_> = extraction
        .mentions
        .iter()
        .filter(|mention| mention.entity_type == EntityType::Credential)
        .collect();
    assert_eq!(credentials.len(), 1, "口令里带 # 时仍要有一条 credential");
    assert_eq!(credentials[0].raw, "Cam#Demo2026x");
    assert_eq!(
        credentials[0].rule,
        "clairmap.credential/cred.url-userinfo-password"
    );
    assert!(
        extraction
            .mentions
            .iter()
            .all(|mention| mention.entity_type != EntityType::Url),
        "整条 URL 带 # 的 userinfo 判不合法，不产出 url"
    );

    let extraction = common::lines(
        &ruleset,
        &["临时账号 http://alice:s3cr3t-demo@example.com/"],
    );
    let credentials: Vec<_> = extraction
        .mentions
        .iter()
        .filter(|mention| mention.entity_type == EntityType::Credential)
        .collect();
    assert_eq!(credentials.len(), 1, "同一区间的 credential 只留一条");
    assert_eq!(credentials[0].raw, "s3cr3t-demo");
    assert!(
        extraction
            .mentions
            .iter()
            .any(|mention| mention.entity_type == EntityType::Url),
        "口令合法时 URL 照常产出"
    );

    let extraction = common::lines(&ruleset, &["管理入口 https://admin@example.com:8443/"]);
    assert!(
        extraction
            .mentions
            .iter()
            .all(|mention| mention.entity_type != EntityType::Credential),
        "只有用户名的 URL 不产出 credential"
    );
}

/// `cred.config-password` 按键名后缀匹配，会和固定位置的可逆混淆规则（组策略 `@cpassword`、VNC、mRemoteNG、WinSCP、
/// McAfee SiteList）命中同一区间、同一类型；去重留置信度高的那条，产出的是带 `storage = obfuscated` 的那一条。
#[test]
fn ext_002_obfuscated_password_rules_win_over_config_password() {
    let (ruleset, _) = compiled();
    for (key, value, rule) in [
        (
            "Groups[0].User[0].Properties[0].@cpassword",
            "j1Uyj3Vx8TY9LtLZil2uAuZkFQA/4latT76ZwgdHdhw",
            "clairmap.config/cfg.gpp-cpassword",
        ),
        (
            "Connection.Password",
            "7a3e91c04bd2f568",
            "clairmap.config/cfg.vnc-password",
        ),
        (
            "Connections[0].Node[0].Node[1].@Password",
            "SGVsbG9EZW1vTVJlbW90ZU5HMjAyNlZhbHVlQUJDRA==",
            "clairmap.config/cfg.mremoteng-password",
        ),
        (
            r"Sessions\backup-host.Password",
            "A35C755E6D593D323332316C390E3433",
            "clairmap.config/cfg.winscp-password",
        ),
        (
            "SiteLists[0].SiteList[0].HttpSite[0].Password[0]",
            "DemoOnlySiteListValue2026Ab==",
            "clairmap.config/cfg.mcafee-sitelist-password",
        ),
    ] {
        let extraction = common::run(
            &ruleset,
            &[common::InputBlock::key_value("blk_0", key, value)],
        );
        let credentials: Vec<_> = extraction
            .mentions
            .iter()
            .filter(|mention| mention.entity_type == EntityType::Credential)
            .collect();
        assert_eq!(credentials.len(), 1, "{rule}");
        assert_eq!(credentials[0].rule, rule);
        assert_eq!(
            common::attr(&credentials[0].attributes, "storage"),
            Some("obfuscated"),
            "{rule}"
        );
    }
}

/// 全部内置包只加入 L1/L2 后，严格视图仍与未加放宽规则的视图完全相同。
#[test]
fn ext_005_builtin_relaxed_rules_preserve_strict_fingerprint_and_output() {
    let vocabulary = builtin_vocabulary();
    let (strict, strict_report) = compiled();
    let mut legacy = parsed_packs();
    for (pack, _) in &mut legacy {
        pack.rules
            .retain(|rule| rule.relax_level.unwrap_or_default() == RelaxLevel::L0);
    }
    let (legacy, legacy_report) = compile(RulesetInput {
        packs: legacy,
        disabled: &BTreeSet::new(),
        dictionaries: builtin_dictionaries(),
        registry: Some(builtin_registry()),
        vocabulary: &vocabulary,
        limits_user: LoadLimits::USER,
    });
    assert_eq!(strict_report, legacy_report);
    assert_eq!(strict.fingerprint(), legacy.fingerprint());
    let blocks = [
        common::InputBlock::paragraph("blk1", "交接笔记：口令 → Invented!"),
        common::InputBlock::paragraph("blk2", "  Sy8_mkW5aG1vZ0-qN6DfX9P2jR4eCtL3  "),
        common::InputBlock::paragraph("blk3", "地址：192.0.2.1"),
    ];
    let result = common::run(&strict, &blocks);
    assert!(result == common::run(&legacy, &blocks));
    let (relaxed, _) = compiled_at(RelaxLevel::L2);
    assert!(result == common::run(&relaxed, &blocks));
    let mut session = relaxed
        .begin_relaxed(
            clairmap_rules::engine::DocInput {
                document_id: "doc_test".into(),
            },
            clairmap_rules::engine::Budget {
                deadline: None,
                max_mentions: 20,
            },
        )
        .expect("放宽会话");
    for (seq, block) in blocks.iter().enumerate() {
        session.feed(&block.block_input(seq as u32)).expect("喂块");
    }
    let result = session.finish(&result.mentions).expect("结束");
    assert!(
        result
            .candidates
            .iter()
            .any(|entry| entry.level == RelaxLevel::L1
                && entry.mention.rule == "clairmap.credential/cred.relaxed-key-arrow")
    );
    assert!(
        result
            .candidates
            .iter()
            .any(|entry| entry.level == RelaxLevel::L2
                && entry.mention.rule == "clairmap.credential/cred.relaxed-standalone-token")
    );
}

fn check_assignment_line(text: &str, count: usize) {
    let (ruleset, report) = compiled();
    assert!(report.errors.is_empty(), "内置包加载错误");
    let start = std::time::Instant::now();
    let budget = clairmap_rules::engine::Budget {
        deadline: Some(start + std::time::Duration::from_secs(15)),
        max_mentions: 10_000,
    };
    let result = common::run_budget(
        &ruleset,
        &[common::InputBlock::paragraph("blk_password_line", text)],
        budget,
    );
    assert!(!result.truncated);
    assert_eq!(
        result
            .mentions
            .iter()
            .filter(|m| m.entity_type == EntityType::Credential)
            .count(),
        count
    );
    assert!(start.elapsed() < std::time::Duration::from_secs(15));
}

#[test]
fn ext_004_long_password_word_line() {
    check_assignment_line(&"password password PASSWORD ".repeat(1400), 0);
}

#[test]
fn ext_004_long_password_line_with_many_invalid_assignments() {
    check_assignment_line(
        &"DB_PASSWORD=get_password() DB_PASSWORD=${RUN_VALUE} ".repeat(950),
        0,
    );
}

#[test]
fn ext_004_long_password_line_with_many_valid_assignments() {
    check_assignment_line(&"DB_PASSWORD=Fict#Sample2026! ".repeat(1100), 1100);
}

#[test]
fn ext_008_bare_password_stays_in_its_block() {
    let (ruleset, report) = compiled();
    assert!(report.errors.is_empty());
    for (left, right, gap, expected) in [
        ("DB_PASSWORD=Oak72", "West8 next=yes", 0, None),
        ("DB_PASSWORD=Lake83", "West=9", 0, None),
        ("DB_PASSWORD=Ash", "Oak83 口令记录", 0, None),
        ("DB_PASSWORD=", "Oak72", 0, None),
        ("\"DB_PASSWORD=Lake83\"", "x", 0, None),
        ("DB_PASSWORD=Oak72\n", "next=yes", 0, Some("Oak72")),
        ("DB_PASSWORD=Oak72", "\nnext=yes", 0, Some("Oak72")),
        ("DB_PASSWORD=Oak72", "next=yes", 1, Some("Oak72")),
        ("DB_PASSWORD=Oak72 ", "next=yes", 0, Some("Oak72")),
    ] {
        let cut = left.len() as u32;
        let start = cut + gap;
        let result = common::run(
            &ruleset,
            &[
                common::InputBlock::paragraph("left", left).source_span(0, cut),
                common::InputBlock::paragraph("right", right)
                    .source_span(start, start + right.len() as u32),
            ],
        );
        let mut credentials = result
            .mentions
            .iter()
            .filter(|row| row.rule.ends_with("/cred.assignment-password-unquoted"));
        assert_eq!(
            credentials.next().map(|row| {
                assert!(row.parts.is_empty());
                row.raw.as_str()
            }),
            expected,
            "{left:?} / {right:?}"
        );
        assert!(credentials.next().is_none());
    }
}

#[test]
fn ext_008_supplemental_password_limit_reports_overflow() {
    let (ruleset, _) = compiled();
    for count in [1000, 1001] {
        let text: String = (0..count)
            .map(|i| format!("DB_PASSWORD=Oak!{i:04}\n"))
            .collect();
        let result = common::run_budget(
            &ruleset,
            &[common::InputBlock::paragraph("passwords", &text)],
            Budget {
                deadline: None,
                max_mentions: 1000,
            },
        );
        assert_eq!(result.mentions.len(), 1000);
        assert!(
            result
                .mentions
                .iter()
                .all(|row| row.rule.ends_with("/cred.assignment-password-unquoted"))
        );
        assert_eq!(result.truncated, count > 1000);
    }
}

#[test]
fn ext_008_legacy_password_capture_reserves_its_start_before_exclusion() {
    let legacy = "clairmap.credential/cred.password-en";
    let input = [common::InputBlock::paragraph(
        "passwords",
        "login_failed password=Elm!30",
    )];
    let (stock, _) = compiled();
    assert!(
        common::run(&stock, &input)
            .mentions
            .iter()
            .any(|row| row.rule == legacy && row.raw == "Elm!30")
    );

    let mut packs = parsed_packs();
    let old = packs
        .iter_mut()
        .flat_map(|(pack, _)| &mut pack.rules)
        .find(|rule| rule.id == "cred.password-en")
        .unwrap();
    old.exclude.push("^Elm!30$".into());
    let (excluded, report) = compiled_with(packs.clone(), &BTreeSet::new(), RelaxLevel::L0);
    assert!(report.errors.is_empty());
    assert!(common::run(&excluded, &input).mentions.is_empty());

    let (disabled, report) =
        compiled_with(packs, &BTreeSet::from([legacy.to_owned()]), RelaxLevel::L0);
    assert!(report.errors.is_empty());
    assert!(common::run(&disabled, &input).mentions.iter().any(|row| {
        row.rule.ends_with("/cred.assignment-password-unquoted") && row.raw == "Elm!30"
    }));
}

#[test]
fn ext_008_bare_assignment_rejects_pipes_quote_tails_and_batch_parameters() {
    let (ruleset, _) = compiled();
    for (text, language, expected) in [
        ("DB_PASSWORD=admin| cat", None, None),
        ("DB_PASSWORD=admin|cat", Some("shell"), None),
        ("user=alice|DB_PASSWORD=Birch7|host=west", None, None),
        (r#""DB_PASSWORD=Ab|12cd""#, None, Some("Ab|12cd")),
        (r#""DB_PASSWORD=Lake83". ./run.sh"#, Some("shell"), None),
        (r#""DB_PASSWORD=Lake83"x"#, None, None),
        (r#""DB_PASSWORD=Lake83"7"#, None, None),
        (r#""DB_PASSWORD=Lake83"/log"#, None, None),
        (r#""DB_PASSWORD=Lake83"'y'"#, None, None),
        (r#"["DB_PASSWORD=Lake83", "A=b"]"#, None, Some("Lake83")),
        (r#""DB_PASSWORD=Lake83","#, Some("yaml"), Some("Lake83")),
        (r#""DB_PASSWORD=Lake83","#, Some("json"), Some("Lake83")),
        (r#""DB_PASSWORD=Lake83","#, Some("shell"), None),
        ("'DB_PASSWORD=Lake83')", Some("bash"), Some("Lake83")),
        (r#""DB_PASSWORD=Lake83"；场地"#, None, Some("Lake83")),
        (r#""DB_PASSWORD=Lake83"场地"#, None, Some("Lake83")),
        ("`DB_PASSWORD=Lake83`.", None, Some("Lake83")),
        ("set DB_PASSWORD=%*", Some("batch"), None),
        ("set DB_PASSWORD=%~1", Some("batch"), None),
        ("DB_PASSWORD=Oak%1", Some("batch"), Some("Oak%1")),
    ] {
        let mut input = common::InputBlock::paragraph("password", text);
        if let Some(language) = language {
            input = input.kind(clairmap_contracts::ir::BlockKind::Code {
                language: Some(language.into()),
            });
        }
        let result = common::run(&ruleset, &[input]);
        let values: Vec<_> = result
            .mentions
            .iter()
            .filter(|row| row.rule.ends_with("/cred.assignment-password-unquoted"))
            .map(|row| row.raw.as_str())
            .collect();
        assert_eq!(values, expected.into_iter().collect::<Vec<_>>(), "{text}");
    }
    for number in 1..=9 {
        let text = format!("set DB_PASSWORD=%{number}");
        assert!(
            common::lines(&ruleset, &[&text]).mentions.is_empty(),
            "{text}"
        );
    }
    for suffix in [' ', ';', ')', ']', '}', '|', '&', '<', '>', '。'] {
        let text = format!("'DB_PASSWORD=Lake83'{suffix}next");
        let result = common::lines(&ruleset, &[&text]);
        assert!(
            result.mentions.iter().any(|row| row.raw == "Lake83"
                && row.rule.ends_with("/cred.assignment-password-unquoted")),
            "{text}"
        );
    }
}

#[test]
fn ext_008_url_query_keeps_the_token_even_with_a_long_path() {
    let (ruleset, report) = compiled();
    assert!(report.errors.is_empty());
    let text = format!(
        "GET https://service.example.test/{}?password=Birch，Fiction7&next=1",
        "x".repeat(384),
    );
    let result = common::run(
        &ruleset,
        &[common::InputBlock::paragraph("blk_url_password", &text)],
    );
    let credentials: Vec<_> = result
        .mentions
        .iter()
        .filter(|row| row.entity_type == EntityType::Credential)
        .collect();
    assert_eq!(credentials.len(), 1);
    let token = credentials[0];
    assert_eq!(token.raw, "Birch，Fiction7");
    assert_eq!(token.normalized.as_deref(), Some("Birch，Fiction7"));
    assert!(token.parent.is_some());
    assert!(
        token
            .attributes
            .iter()
            .any(|attribute| { attribute.name == "credential_kind" && attribute.value == "token" })
    );
}

#[test]
fn ext_008_bare_assignment_keeps_only_unclaimed_literals() {
    let (ruleset, report) = compiled();
    assert!(report.errors.is_empty());
    let cases = [
        ("password=Oak72,****", "Oak72", false),
        ("DB_PASSWORD=Oak72, ****", "Oak72", true),
        ("`DB_PASSWORD=Oak72`", "Oak72", true),
        ("db.test.pass=731945", "731945", true),
        ("db.max.pass=731945", "731945", true),
        ("DB_PASSWORD=Blue_Key7 Blue_Key7()", "Blue_Key7", true),
    ];
    for (text, raw, bare) in cases {
        let result = common::run(
            &ruleset,
            &[common::InputBlock::paragraph("blk_password", text)],
        );
        assert!(
            result.mentions.iter().any(|row| {
                row.entity_type == EntityType::Credential
                    && row.raw == raw
                    && row.rule.ends_with("/cred.assignment-password-unquoted") == bare
            }),
            "指定写法缺少预期候选：{text}"
        );
        if !bare {
            assert!(
                !result
                    .mentions
                    .iter()
                    .any(|row| row.rule.ends_with("/cred.assignment-password-unquoted"))
            );
        }
    }
    let source = common::InputBlock::paragraph("blk_shell", "echo 'DB_PASSWORD=Oak72|West8'").kind(
        clairmap_contracts::ir::BlockKind::Code {
            language: Some("shell".into()),
        },
    );
    let result = common::run(&ruleset, &[source]);
    assert!(result.mentions.iter().any(|row| row.raw == "Oak72|West8"));

    for (language, text, expected) in [
        ("javascript", "dbPassword = cachedValue7", None),
        (
            "javascript",
            "echo('dbPassword = cachedValue7')",
            Some("cachedValue7"),
        ),
        ("rust", r#"format!("?APP_PASSWORD={}", fixture);"#, None),
        (
            "powershell",
            "$data = @\"\nAPP_PASSWORD: $FirstPassphrase\n\"@",
            None,
        ),
        ("powershell", "Write-Output 'APP_PASSWORD=$pring2028'", None),
    ] {
        let input = common::InputBlock::paragraph("blk_binding", text).kind(
            clairmap_contracts::ir::BlockKind::Code {
                language: Some(language.into()),
            },
        );
        let result = common::run(&ruleset, &[input]);
        let mut bare = result
            .mentions
            .iter()
            .filter(|row| row.rule.ends_with("/cred.assignment-password-unquoted"));
        assert_eq!(bare.next().map(|row| row.raw.as_str()), expected, "{text}");
        assert!(bare.next().is_none());
    }

    for (text, value, example) in [
        ("示例：DB_PASSWORD=Oak72", "Oak72", true),
        ("INFO example: DB_PASSWORD=Oak72", "Oak72", false),
        ("team=example DB_PASSWORD=Oak72", "Oak72", false),
        ("DB_PASSWORD=your_password", "your_password", true),
    ] {
        let result = common::run(
            &ruleset,
            &[common::InputBlock::paragraph("blk_example", text)],
        );
        assert!(
            result.mentions.iter().any(|row| {
                row.raw == value
                    && row.example == example
                    && row.rule.ends_with("/cred.assignment-password-unquoted")
            }),
            "{text}"
        );
    }

    let left = "DB_PASSWORD=Elm72";
    let right = "pwd=Lake83";
    let at = left.len() as u32;
    let result = common::run(
        &ruleset,
        &[
            common::InputBlock::paragraph("left", left).source_span(0, at),
            common::InputBlock::paragraph("right", right).source_span(at, at + right.len() as u32),
        ],
    );
    let mut values = result
        .mentions
        .iter()
        .filter(|row| row.entity_type == EntityType::Credential)
        .map(|row| row.raw.as_str())
        .collect::<Vec<_>>();
    values.sort_unstable();
    assert_eq!(values, ["Lake83"]);
}

#[test]
fn ext_004_password_line_cost_scales_with_input() {
    use std::time::{Duration, Instant};

    let (ruleset, report) = compiled();
    assert!(report.errors.is_empty());
    for (label, half_blank, sample, url, language, ratio) in [
        ("段落密排", false, "DB_PASS: 7 ", "", None, 3.5),
        ("代码密排", false, "DB_PASS: 7 ", "", Some("python"), 3.5),
        ("前半为空白", true, "DB_PASS: 7 ", "", None, 2.5),
        (
            "行首网址和百分号",
            false,
            "password=Fict%2172 ",
            "https://fixture.example.test/ ",
            None,
            2.5,
        ),
    ] {
        let measure = |mib: usize| {
            let mut text = url.to_owned();
            let bytes = mib << 20;
            if half_blank {
                text.push_str(&" ".repeat(bytes / 2));
            }
            let count = (bytes - text.len()) / sample.len();
            text.push_str(&sample.repeat(count));
            let mut block = common::InputBlock::paragraph("blk_password_dense", &text);
            if let Some(language) = language {
                block.kind = clairmap_contracts::ir::BlockKind::Code {
                    language: Some(language.to_owned()),
                };
            }
            let cpu_start = thread_cpu_ticks();
            let start = Instant::now();
            let result = common::run_budget(
                &ruleset,
                &[block],
                clairmap_rules::engine::Budget {
                    deadline: Some(start + Duration::from_secs(120)),
                    max_mentions: 250_000,
                },
            );
            let elapsed = start.elapsed();
            let cpu = cpu_start.zip(thread_cpu_ticks()).map(|(a, b)| b - a);
            assert!(!result.truncated);
            assert_eq!(
                result
                    .mentions
                    .iter()
                    .filter(|row| row.entity_type == EntityType::Credential)
                    .count(),
                if language == Some("python") { 0 } else { count }
            );
            (elapsed, cpu)
        };
        // 两个硬门槛取三组交错测量的中位数。Linux 上优先按抽取线程的 CPU 时间测量。
        let repeats = if ratio == 2.5 { 3 } else { 1 };
        let mut ratios = Vec::with_capacity(repeats);
        for repeat in 0..repeats {
            let (one, two) = if repeat % 2 == 0 {
                (measure(1), measure(2))
            } else {
                let two = measure(2);
                (measure(1), two)
            };
            let scale = match (one.1, two.1) {
                (Some(a), Some(b)) if a > 0 => b as f64 / a as f64,
                _ => two.0.as_secs_f64() / one.0.as_secs_f64(),
            };
            println!(
                "{label} 1 MiB {:?}（CPU {:?}），2 MiB {:?}（CPU {:?}），倍数 {scale:.3}",
                one.0, one.1, two.0, two.1
            );
            ratios.push(scale);
        }
        ratios.sort_by(f64::total_cmp);
        assert!(ratios[ratios.len() / 2] <= ratio, "{label} 倍长后用时异常");
    }
}

#[cfg(target_os = "linux")]
fn thread_cpu_ticks() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/thread-self/stat").ok()?;
    // 线程名可能有空格或括号。其后的字段从 state 开始，utime、stime 是第 14、15 项。
    let (_, fields) = stat.rsplit_once(')')?;
    let mut fields = fields.split_whitespace().skip(11);
    Some(fields.next()?.parse::<u64>().ok()? + fields.next()?.parse::<u64>().ok()?)
}

#[cfg(not(target_os = "linux"))]
fn thread_cpu_ticks() -> Option<u64> {
    None
}
