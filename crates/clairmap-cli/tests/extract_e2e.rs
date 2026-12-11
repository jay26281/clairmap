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
        assert_eq!(events.len(), count);
        assert!(
            events
                .iter()
                .all(|e| e["outcome"] == "success" && e["detail"]["documents"] == 1)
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
