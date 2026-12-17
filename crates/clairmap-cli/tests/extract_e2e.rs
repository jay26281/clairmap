//! 抽取命令的黑盒端到端（EXT-001、EXT-002）：把被测的 `clairmap` 与 worker 复制成沙盒里的一份安装
//! （`common::Sandbox::with_worker`），导入含文档保留段 IP、虚构邮箱与 AWS 示例访问密钥的 `.txt`，
//! 走真实的解析与抽取，确认提及来自内置规则包、重解析后旧提及退役。
//!
//! 这里而不是核心的命令单测里做，是因为命令单测与其余 `--lib` 用例在同一个进程里：把 worker 放到测试程序旁的
//! `runtime` 目录会让同一进程里那些“没有 worker、解析不可用”的用例看到 worker。用沙盒里的一份独立安装后，
//! 只有这个测试程序会用到它。
//!
//! 需要 `CLAIRMAP_TEST_PROD_WORKER_EXE`（生产构建）或 `CLAIRMAP_TEST_WORKER_EXE`（带 `test-kinds` 的构建）指向
//! `clairmap-worker`；都没有时打印一行并跳过。

mod common;

use std::path::PathBuf;

use common::{Sandbox, path_arg, write_file};
use serde_json::Value;

/// 生产构建的 worker（优先），或带 `test-kinds` 的测试 worker。
const PROD_WORKER_ENV: &str = "CLAIRMAP_TEST_PROD_WORKER_EXE";
const TEST_WORKER_ENV: &str = "CLAIRMAP_TEST_WORKER_EXE";

/// 端到端用的文本：文档保留段 IP、虚构邮箱与 AWS 官方文档示例密钥各一个。
const E2E_TEXT: &str = "客户资料摘录\n\
    文档保留段地址：192.0.2.10 与 198.51.100.7\n\
    联系人：security@example.test\n\
    示例访问密钥：AKIAIOSFODNN7EXAMPLE\n";
const E2E_AK: &str = "AKIAIOSFODNN7EXAMPLE";

fn worker() -> Option<PathBuf> {
    for key in [PROD_WORKER_ENV, TEST_WORKER_ENV] {
        if let Some(path) = std::env::var_os(key).map(PathBuf::from)
            && path.is_file()
        {
            return Some(path);
        }
    }
    eprintln!(
        "跳过：没有设置 {PROD_WORKER_ENV} 或 {TEST_WORKER_ENV}（clairmap-worker 可执行文件）"
    );
    None
}

/// 一次 `mention list --json` 的 items（缺省不含退役）。
fn items(data: &Value) -> &[Value] {
    data["items"].as_array().expect("mention list 的 items")
}

fn by_type<'a>(rows: &'a [Value], kind: &str) -> Vec<&'a Value> {
    rows.iter().filter(|row| row["type"] == kind).collect()
}

fn rule_of(row: &Value) -> &str {
    row["rule"].as_str().expect("提及的规则引用")
}

/// 某一类型的提及都来自 `prefix` 开头的规则包（内置规则 ID 会随规则包调整，只断言包前缀）。
#[track_caller]
fn assert_rule_prefix(rows: &[&Value], prefix: &str) {
    for row in rows {
        assert!(
            rule_of(row).starts_with(prefix),
            "{} 的规则 {} 应以 {prefix} 开头",
            row["type"],
            rule_of(row)
        );
    }
}

#[test]
fn ext_002_import_text_then_mentions_listed() {
    let Some(worker) = worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("extract-builtin", &worker);
    sandbox.init();
    let path = write_file(&sandbox.src(), "资料/摘录.txt", E2E_TEXT.as_bytes());

    let report = sandbox
        .run(&["import", &path_arg(&path), "--json"])
        .success()
        .data();
    assert_eq!(report["counts"]["imported"], 1, "{report}");
    assert_eq!(report["parse"]["done"], 1, "{report}");
    let extract = &report["parse"]["extract"];
    assert_eq!(extract["trigger"], "auto", "{extract}");
    assert!(
        extract["mentions_new"].as_u64().unwrap_or(0) >= 3,
        "{extract}"
    );

    let listed = sandbox.json_data(&["mention", "list", "--limit", "50"]);
    assert_eq!(listed["masked"], false);
    let rows = items(&listed);
    // 三种形态都由内置规则产出；不写死规则 ID，只断言包前缀。
    let ips = by_type(rows, "ip");
    assert!(!ips.is_empty(), "内置网络包应产出 IP：{listed}");
    assert_rule_prefix(&ips, "clairmap.network/");
    let emails = by_type(rows, "email");
    assert!(!emails.is_empty(), "内置身份包应产出邮箱：{listed}");
    assert_rule_prefix(&emails, "clairmap.identity/");
    let secrets = by_type(rows, "access_key");
    assert!(!secrets.is_empty(), "内置凭据包应产出访问密钥：{listed}");
    assert_rule_prefix(&secrets, "clairmap.credential/");
    let secret = secrets
        .into_iter()
        .find(|row| row["raw"] == E2E_AK)
        .expect("AWS 官方文档示例密钥");
    // 示例值与文档保留段的 `example` 标记由 8b 的 `clairmap.examples` 包提供，本轮不断言。
    let secret_rule = rule_of(secret);
    let detail = sandbox.json_data(&["mention", "show", ips[0]["id"].as_str().unwrap()]);
    let evidence = &detail["confidence_evidence"];
    assert!(evidence["prior"].is_number());
    assert!(evidence["band"].is_string());
    assert!(
        evidence["contributions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| matches!(
                c["signal"].as_str(),
                Some("validator_passed" | "validator_not_configured")
            ))
    );

    // 过滤：按类型与按命中的规则都能缩小到一页。
    let ips = sandbox.json_data(&["mention", "list", "--entity-type", "ip", "--limit", "10"]);
    assert!(!items(&ips).is_empty());
    assert!(items(&ips).iter().all(|row| row["type"] == "ip"), "{ips}");
    let by_rule = sandbox.json_data(&["mention", "list", "--rule", secret_rule]);
    assert!(!items(&by_rule).is_empty(), "{by_rule}");
    assert!(
        items(&by_rule).iter().all(|row| row["rule"] == secret_rule),
        "{by_rule}"
    );
}

#[test]
fn sec_012_mention_mask_notice_matches_output_coverage() {
    let Some(worker) = worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("mention-mask-coverage", &worker);
    sandbox.init();
    let pack = write_file(
        &sandbox.src(),
        "mask-coverage.rules.toml",
        r#"
format_version = 1
id = "example.mask-coverage"
name = "遮挡提示测试规则"
version = "1.0.0"

[[rules]]
id = "marked-value"
name = "带标记的虚构凭据"
category = "credential"
severity = "high"
produces = "credential"
[rules.matcher]
type = "regex"
pattern = "演练码<<(?P<value>[A-Za-z0-9]{1,64})>>"
value_group = "value"
[[rules.examples.positive]]
text = "演练码<<Zp8t>>"
expect = "Zp8t"
[[rules.examples.negative]]
text = "没有标记 Zp8t"
"#
        .as_bytes(),
    );
    sandbox.run(&["rule", "import", &path_arg(&pack)]).success();
    let import = |name, text: &str| {
        let path = write_file(&sandbox.src(), name, text.as_bytes());
        sandbox.json_data(&["import", &path_arg(&path)])["items"][0]["document_id"]
            .as_str()
            .expect("文档 ID")
            .to_owned()
    };
    let covered = import("covered.txt", "默认账号 Zp8t/Zp8t\n");
    let short = import(
        "short.txt",
        "默认账号 Z8t/Q9Q9\n演练码<<Z8t>>\n编号 AZ8t9\n",
    );
    // 同前缀的候选反复经过逐字比较，使账号所在块用完匹配预算。
    let mut crowded_text = format!("默认账号 Zp8t/Zp8t，{}\n", "A".repeat(5000));
    for index in 0..64 {
        use std::fmt::Write as _;
        writeln!(crowded_text, "演练码<<AAAA{}{:03}>>", "Z".repeat(43), index).unwrap();
    }
    let crowded = import("crowded.txt", &crowded_text);

    let complete_notice = "秘密类型的值已遮挡";
    let incomplete_notice = "部分内容无法核对";
    let doc = sandbox
        .run(&["doc", "show", &short, "--content", "--mask"])
        .success();
    assert!(doc.stderr.contains(incomplete_notice));
    assert!(!doc.stdout.contains(complete_notice) && !doc.stderr.contains(complete_notice));

    for (document, contains_short, is_crowded) in [
        (&covered, false, false),
        (&short, true, false),
        (&crowded, false, true),
    ] {
        for filter in [None, Some("credential"), Some("account")] {
            let mut args = vec![
                "mention", "list", "--mask", "--doc", document, "--limit", "1000",
            ];
            if let Some(kind) = filter {
                args.extend(["--entity-type", kind]);
            }
            let result = sandbox.run(&args).success();
            let incomplete = is_crowded && filter != Some("credential");
            assert!(result.stdout.contains("条提及"), "筛选 {filter:?} 应有提及");
            assert!(
                result.stdout.contains("******"),
                "筛选 {filter:?} 应遮挡提及"
            );
            assert!(
                !result
                    .stdout
                    .contains(if contains_short { "Z8t" } else { "Zp8t" })
            );
            assert_eq!(
                result.stdout.contains(incomplete_notice)
                    || result.stderr.contains(incomplete_notice),
                incomplete,
                "筛选 {filter:?} 的覆盖提示应与占位原因相符"
            );
            assert_eq!(
                result.stdout.contains(complete_notice) || result.stderr.contains(complete_notice),
                !incomplete,
                "筛选 {filter:?} 的肯定提示应与覆盖相符"
            );
        }
    }

    let accounts = sandbox.json_data(&[
        "mention",
        "list",
        "--doc",
        &crowded,
        "--entity-type",
        "account",
    ]);
    let id = items(&accounts)[0]["id"].as_str().expect("账号提及 ID");
    let detail = sandbox.run(&["mention", "show", id, "--mask"]).success();
    assert!(detail.stderr.contains(incomplete_notice));
    assert!(!detail.stdout.contains(complete_notice) && !detail.stderr.contains(complete_notice));
}

#[test]
fn ext_012_record_support_survives_reextract_and_manual_lock() {
    let Some(worker) = worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("record-support", &worker);
    sandbox.init();
    let path = write_file(&sandbox.src(), "record.csv", "主机名,账号,口令\nlogin-a.sample.test,fixture_a,Sample#781\nlogin-b.sample.test,fixture_b,Sample#782\n".as_bytes());
    let report = sandbox.json_data(&["import", &path_arg(&path)]);
    let doc = report["items"][0]["document_id"].as_str().unwrap();
    let list = |kind| sandbox.json_data(&["relation", "list", "--type", kind, "--doc", doc]);
    let targets = list("has_account");
    let secrets = list("uses_credential");
    assert_eq!(items(&targets).len(), 2);
    assert_eq!(items(&secrets).len(), 2);
    assert!(
        items(&targets)
            .iter()
            .all(|edge| edge["confidence_evidence"].is_object()
                && edge["records"].as_array().is_some_and(|r| r.len() == 1))
    );
    let edge = &items(&targets)[0];
    let id = edge["id"].as_str().unwrap();
    let first = sandbox.json_data(&["relation", "show", id]);
    let login = first["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["role"] == "to")
        .unwrap();
    let mention = login["mention_id"].as_str().unwrap();
    sandbox.json_data(&["entity", "select-mention", mention]);
    sandbox.json_data(&["extract", "run", "--doc", doc]);
    assert_eq!(items(&list("has_account")).len(), 2);
    assert_eq!(
        sandbox.json_data(&["relation", "show", id])["relation"]["records"],
        edge["records"]
    );
    sandbox.json_data(&["doc", "reparse", doc]);
    assert_eq!(items(&list("has_account")).len(), 2);
    assert_eq!(items(&list("uses_credential")).len(), 2);
    let account = edge["to"]["id"].as_str().unwrap();
    sandbox.json_data(&["entity", "reject", account]);
    assert_eq!(items(&list("has_account")).len(), 1);
    assert_eq!(items(&list("uses_credential")).len(), 1);
    sandbox.json_data(&["doc", "delete", doc, "--yes"]);
    let remaining = sandbox.json_data(&[
        "relation",
        "list",
        "--type",
        "has_account",
        "--type",
        "uses_credential",
    ]);
    assert!(items(&remaining).is_empty());
}

#[test]
fn grf_001_hidden_airline_ledger_has_account_and_credential_edges() {
    let Some(worker) = worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("hidden-airline-ledger", &worker);
    sandbox.init();
    let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../testdata/corpus/civil-aviation/信息技术部/离港订座机务等系统管理账号台账.xlsx",
    );
    let report = sandbox.json_data(&["import", "--no-ocr", &path_arg(&sample)]);
    let doc = report["items"][0]["document_id"].as_str().unwrap();
    let edges = sandbox.json_data(&[
        "relation",
        "list",
        "--doc",
        doc,
        "--type",
        "has_account",
        "--type",
        "uses_credential",
        "--limit",
        "100",
    ]);
    let content = sandbox.json_data(&["doc", "show", doc, "--content", "--limit", "500"]);
    let positions: std::collections::BTreeMap<_, _> = content["content"]["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|block| block["locator"]["sheet"] == "运维口令")
        .filter_map(|block| Some((block["id"].as_str()?, block["locator"]["cell"].as_str()?)))
        .collect();
    let mut groups = std::collections::BTreeMap::<_, (bool, bool)>::new();
    for edge in items(&edges) {
        let is_target = edge["type"] == "has_account" && edge["from"]["type"] == "host";
        let is_secret = edge["type"] == "uses_credential" && edge["to"]["type"] == "credential";
        for record in edge["records"].as_array().unwrap() {
            let Some(from) = record["from_block_id"]
                .as_str()
                .and_then(|k| positions.get(k))
            else {
                continue;
            };
            let Some(to) = record["to_block_id"]
                .as_str()
                .and_then(|k| positions.get(k))
            else {
                continue;
            };
            let Some(row) = to
                .get(1..)
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|r| (2..=16).contains(r))
            else {
                continue;
            };
            assert_eq!(from.get(1..), to.get(1..));
            let support = groups.entry(record["group"].as_str().unwrap()).or_default();
            support.0 |= is_target && *from == format!("A{row}") && *to == format!("B{row}");
            support.1 |= is_secret && *from == format!("B{row}") && *to == format!("C{row}");
        }
    }
    assert_eq!(groups.values().filter(|&&(a, b)| a && b).count(), 15);
}

#[test]
fn grf_001_record_port_field_binds_only_to_its_address() {
    let Some(worker) = worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("record-port", &worker);
    sandbox.init();
    let path = write_file(
        &sandbox.src(),
        "ports.csv",
        "IP地址,端口\n10.91.23.46,8443\n10.91.23.47,9443\n".as_bytes(),
    );
    sandbox.json_data(&["import", &path_arg(&path)]);
    let edges = sandbox.json_data(&["relation", "list", "--type", "has_service"]);
    assert_eq!(items(&edges).len(), 2);
    for edge in items(&edges) {
        let detail = sandbox.json_data(&["relation", "show", edge["id"].as_str().unwrap()]);
        assert!(
            detail["attributes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["name"] == "state" && a["value"] == "unverified")
        );
        assert_eq!(edge["records"][0]["basis"], "structure");
    }
}

#[test]
fn ext_006_production_plist_field_structure_reaches_credential_matching() {
    let Some(worker) = std::env::var_os(PROD_WORKER_ENV)
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    else {
        eprintln!("跳过：没有设置 {PROD_WORKER_ENV}（生产构建的 worker）");
        return;
    };
    let sandbox = Sandbox::with_worker("plist-field-structure", &worker);
    sandbox.init();
    let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/corpus/finance-bank/配置/应用/mbank-ios/LCBConfig.plist");
    let report = sandbox.json_data(&["import", &path_arg(&sample)]);
    assert_eq!(report["parse"]["done"], 1, "配置块必须通过协议校验");
    let document = report["items"][0]["document_id"].as_str().expect("文档 ID");
    let listed = sandbox.json_data(&[
        "mention",
        "list",
        "--doc",
        document,
        "--entity-type",
        "credential",
    ]);
    assert!(
        items(&listed)
            .iter()
            .any(|row| rule_of(row).ends_with("/cred.config-app-secret")),
        "落库的 plist 字段标签必须参与键值匹配"
    );
}

#[test]
fn ext_006_bug_22_php_literal_passwords_reach_extraction() {
    let Some(worker) = std::env::var_os(PROD_WORKER_ENV).map(PathBuf::from) else {
        eprintln!("跳过：没有设置 {PROD_WORKER_ENV}（生产构建的 worker）");
        return;
    };
    let sandbox = Sandbox::with_worker("php-passwords", &worker);
    sandbox.init();
    let path = write_file(
        &sandbox.src(),
        "config.php",
        br#"<?php
define('DB_PASS', 'Orbit!Acorn27');
define ( "CACHE_PASS" , "Spruce!Cloud82" );
const MAIL_PASS = 'Quartz!River16';
$config = [
    'password' => 'Birch!Basin24',
    "password" => "Cedar!Hill53",
];
$inline = ['password' => 'Dune!Crane62'];
// define('COMMENT_PASS', 'Ignored!Line28');
# define("LEGACY_PASS", "Ignored!Line29");
/* define('BLOCK_PASS', 'Ignored!Block31'); */
/*
define('BLOCK_PASS', 'Ignored!Block33');
'password' => 'Ignored!Block34',
*/
define('PLACEHOLDER_PASS', '<secret>');
define('TEMPLATE_PASS', '${DB_PASS}');
define('DEFAULT_PASS', 'changeme');
define('EXAMPLE_PASS', 'Ignored!Example32');
define('ENV_PASS', getenv('DB_PASS'));
define('EMPTY_PASS', '');
define('COMPUTED_PASS', 'part' . getenv('DB_PASS'));
$other = ['password' => '', 'password' => 'changeme', 'password' => getenv('DB_PASS')];
$other = ['password' => 'part' . getenv('DB_PASS')];
"#,
    );
    let report = sandbox.json_data(&["import", "--until", "graph", &path_arg(&path)]);
    assert_eq!(report["parse"]["done"], 1, "生产 worker 应解析 PHP");
    let listed = sandbox.json_data(&["mention", "list", "--entity-type", "credential"]);
    let rows = items(&listed);
    for (syntax, expected) in [
        ("单引号 define", "Orbit!Acorn27"),
        ("双引号带空格 define", "Spruce!Cloud82"),
        ("const", "Quartz!River16"),
        ("单引号数组", "Birch!Basin24"),
        ("双引号数组", "Cedar!Hill53"),
        ("行内数组", "Dune!Crane62"),
    ] {
        assert!(
            rows.iter().any(|row| row["raw"] == expected),
            "PHP 应命中{syntax}"
        );
    }
    assert_eq!(rows.len(), 6, "PHP 反例不应产生凭据");
    let run = sandbox.json_data(&["finding", "run", "--all"]);
    assert_eq!(run["caught_up"], true);
    let findings = sandbox.json_data(&["finding", "list"]);
    assert!(
        items(&findings)
            .iter()
            .any(|row| row["type"] == "plaintext_credential")
    );
}

#[test]
fn ext_006_bug_22_docker_auth_paths_reach_extraction() {
    let Some(worker) = std::env::var_os(PROD_WORKER_ENV).map(PathBuf::from) else {
        eprintln!("跳过：没有设置 {PROD_WORKER_ENV}（生产构建的 worker）");
        return;
    };
    let sandbox = Sandbox::with_worker("docker-auth-paths", &worker);
    sandbox.init();
    let object = write_file(
        &sandbox.src(),
        "config.json",
        br#"{
          "auths": {
            "registry": {"auth": "dGVzdDpTcHJ1Y2UhQ2xvdWQ4Mg=="},
            "invalid": {"auth": "not!base64!"},
            "other": {"email": "dGVzdDpRdWFydHohUml2ZXIxNg=="}
          }
        }"#,
    );
    let array = write_file(
        &sandbox.src(),
        "indexed.json",
        br#"{"auths":[{"legacy":{"auth":"dGVzdDpCaXJjaCFCYXNpbjI0"}}]}"#,
    );
    let report = sandbox.json_data(&[
        "import",
        "--until",
        "graph",
        &path_arg(&object),
        &path_arg(&array),
    ]);
    assert_eq!(
        report["parse"]["done"], 2,
        "生产 worker 应解析两个 JSON 文件"
    );
    let listed = sandbox.json_data(&[
        "mention",
        "list",
        "--rule",
        "clairmap.config/cfg.docker-auth",
    ]);
    let rows = items(&listed);
    for (syntax, expected) in [
        ("无下标的对象键", "dGVzdDpTcHJ1Y2UhQ2xvdWQ4Mg=="),
        ("原有带下标的键", "dGVzdDpCaXJjaCFCYXNpbjI0"),
    ] {
        assert!(
            rows.iter().any(|row| row["raw"] == expected),
            "Docker 应命中{syntax}"
        );
    }
    assert_eq!(rows.len(), 2, "Docker 反例不应命中规则");
    let run = sandbox.json_data(&["finding", "run", "--all"]);
    assert_eq!(run["caught_up"], true);
    let findings = sandbox.json_data(&["finding", "list"]);
    assert!(
        items(&findings)
            .iter()
            .any(|row| row["type"] == "plaintext_credential")
    );
}

#[test]
fn prs_014_signed_apk_extracts_the_manifest_certificate_and_embedded_domain() {
    let Some(worker) = std::env::var_os(PROD_WORKER_ENV)
        .map(PathBuf::from)
        .filter(|path| path.is_file())
    else {
        eprintln!("跳过：没有设置 {PROD_WORKER_ENV}（生产构建的 worker）");
        return;
    };
    let sandbox = Sandbox::with_worker("signed-apk", &worker);
    sandbox.init();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/extract-samples/m1-apk");
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(fixture.join("manifest.json")).unwrap()).unwrap();
    let entry = &manifest["files"][0];
    let path = fixture.join(entry["path"].as_str().unwrap());
    let report = sandbox.import_ok(&[&path], &[]);
    assert_eq!(report["counts"]["imported"], 1);
    let doc = report["items"][0]["document_id"].as_str().unwrap();
    let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
    assert_eq!(detail["parse"]["state"], "current");
    let app_parser = detail["parse"]["parser_id"].clone();
    assert_eq!(app_parser, "clairmap.app");
    let listed = sandbox.json_data(&["mention", "list", "--doc", doc, "--limit", "200"]);
    for planted in entry["planted"].as_array().unwrap() {
        assert!(
            items(&listed).iter().any(|row| {
                row["type"] == planted["type"]
                    && row["raw"] == planted["value"]
                    && planted
                        .get("normalized")
                        .is_none_or(|value| row["normalized"] == *value)
            }),
            "APK 中缺少标注类型 {}",
            planted["type"]
        );
        if planted["type"] == "certificate" {
            assert!(
                !items(&listed).iter().any(|row| {
                    row["type"] == "password_hash" && row["raw"] == planted["value"]
                })
            );
        }
    }
    assert!(
        !items(&listed)
            .iter()
            .any(|row| { row["type"] == "domain" && row["raw"] == "classes.dex" })
    );

    let apk = std::fs::read(path).unwrap();
    let broken = write_file(&sandbox.src(), "truncated.apk", &apk[..64]);
    let report = sandbox.import_ok(&[&broken], &[]);
    assert_eq!(report["parse"]["taken"], 1);
    // 截断的包只剩 ZIP 头：按普通压缩包处理并带质量标记，不当成有效 APK，也不产出应用类提及。
    let doc = report["items"][0]["document_id"].as_str().unwrap();
    let detail = sandbox.json_data(&["doc", "show", doc]);
    assert_ne!(
        detail["parse"]["parser_id"], app_parser,
        "截断的应用包不得当成有效 APK"
    );
    assert!(
        detail["parse"]["quality"]
            .as_array()
            .is_some_and(|flags| flags.iter().any(|flag| flag == "truncated")
                && flags.iter().all(|flag| flag != "multi_volume")),
        "截断的应用包应标为截断"
    );
    let listed = sandbox.json_data(&["mention", "list", "--doc", doc]);
    assert!(items(&listed).is_empty());
}

#[test]
fn grf_001_first_parse_generation_publishes_on_auto_and_manual_extract() {
    let Some(worker) = std::env::var_os(PROD_WORKER_ENV)
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    else {
        eprintln!("跳过：没有设置 {PROD_WORKER_ENV}（生产构建的 worker）");
        return;
    };
    let sandbox = Sandbox::with_worker("graph-first-generation", &worker);
    sandbox.init();
    let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/corpus/civil-aviation/信息技术部/机场VPN登录审计导出（2026-08）.csv");
    let imported = sandbox.json_data(&["import", &path_arg(&sample)]);
    assert_eq!(imported["counts"]["imported"], 1);
    assert_eq!(imported["parse"]["done"], 1);
    assert_eq!(imported["parse"]["extract"]["trigger"], "auto");
    let doc = imported["items"][0]["document_id"]
        .as_str()
        .expect("文档 ID");
    assert_eq!(
        sandbox.json_data(&["doc", "show", doc])["parse"]["generation"],
        0
    );
    let assert_published = |count| {
        let list = sandbox.json_data(&["entity", "list", "--doc", doc]);
        assert_eq!(list["projection"]["state"], "current");
        let first = list["items"]
            .as_array()
            .unwrap()
            .first()
            .expect("发布了实体");
        let detail = sandbox.json_data(&["entity", "show", first["id"].as_str().unwrap()]);
        assert!(
            detail["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["evidence_generation"] == 0 && e["retired"] == false)
        );
        let audit = sandbox.json_data(&["log", "query", "--action", "graph_project"]);
        let events = audit["events"].as_array().unwrap();
        assert!(events.iter().all(|e| e["outcome"] == "success"));
        // 图谱段也审计总览摘要的补齐，只统计发布文档的事件。
        let publications: Vec<_> = events
            .iter()
            .filter(|e| e["detail"]["op"] != "overview_summary")
            .collect();
        assert_eq!(publications.len(), count);
        assert!(
            publications
                .iter()
                .all(|event| event["detail"]["documents"] == 1)
        );
    };
    assert_published(1);

    // 启用模型配置使手工装配走模型词表分支；这里只抽取，不调用模型。
    sandbox
        .run(&[
            "llm",
            "config-add",
            "fixture",
            "--protocol",
            "openai",
            "--base-url",
            "http://127.0.0.1:9/v1",
            "--model",
            "fixture",
            "--tier",
            "1A",
            "--json",
        ])
        .success();
    let manual = sandbox.json_data(&["extract", "run", "--all"]);
    assert_eq!(manual["trigger"], "manual");
    assert_eq!(manual["done"], 1);
    assert_published(2);
}

#[test]
fn ext_001_reparse_reextracts_and_retires() {
    let Some(worker) = worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("extract-reparse", &worker);
    sandbox.init();
    let path = write_file(&sandbox.src(), "资料/摘录.txt", E2E_TEXT.as_bytes());
    let report = sandbox
        .run(&["import", &path_arg(&path), "--json"])
        .success()
        .data();
    let document = report["items"][0]["document_id"]
        .as_str()
        .expect("文档 ID")
        .to_string();
    let before = sandbox.json_data(&["mention", "list", "--doc", &document, "--limit", "100"]);
    assert!(
        !by_type(items(&before), "ip").is_empty(),
        "第一次抽取有 IP：{before}"
    );

    // 停用整个内置网络包（规则 ID 会随内置包调整，包 ID 稳定）；重解析后重新抽取，旧 IP 提及退役，
    // 邮箱与访问密钥（属于其他内置包）仍在。
    sandbox
        .run(&["rule", "disable", "clairmap.network", "--json"])
        .success();
    let reparse = sandbox
        .run(&["doc", "reparse", &document, "--json"])
        .success()
        .data();
    assert_eq!(reparse["done"], 1, "{reparse}");
    let extract = &reparse["extract"];
    assert!(
        extract["mentions_retired"].as_u64().unwrap_or(0) >= 1,
        "{extract}"
    );

    let live = sandbox.json_data(&["mention", "list", "--doc", &document, "--limit", "100"]);
    assert!(
        by_type(items(&live), "ip").is_empty(),
        "停用的网络包不再产出 IP：{live}"
    );
    assert!(!by_type(items(&live), "email").is_empty(), "{live}");
    assert!(!by_type(items(&live), "access_key").is_empty(), "{live}");

    let all = sandbox.json_data(&[
        "mention",
        "list",
        "--doc",
        &document,
        "--include-retired",
        "--limit",
        "100",
    ]);
    let retired_ip = items(&all)
        .iter()
        .find(|row| row["type"] == "ip")
        .expect("退役的 IP 提及");
    assert_eq!(retired_ip["retired"], true, "{all}");
    assert!(
        rule_of(retired_ip).starts_with("clairmap.network/"),
        "退役的是内置网络包产出的提及：{all}"
    );
}
