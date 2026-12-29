//! TOML 点分键的配置解析端到端回归。

mod common;

use std::path::PathBuf;

use common::{Sandbox, write_file};
use serde_json::Value;

fn worker() -> PathBuf {
    let test_worker = std::env::var_os("CLAIRMAP_TEST_WORKER_EXE").map(PathBuf::from);
    let production_worker = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE").map(PathBuf::from);
    assert!(
        test_worker.as_ref().is_some_and(|path| path.is_file())
            && production_worker
                .as_ref()
                .is_some_and(|path| path.is_file()),
        "配置端到端测试需要两个 worker 环境变量都指向可执行文件"
    );
    production_worker.expect("已检查生产 worker")
}

struct Outcome {
    relations: Value,
    findings: Value,
}

fn run_case(tag: &str, body: &str) -> Outcome {
    let worker = worker();
    let sandbox = Sandbox::with_worker(tag, &worker);
    sandbox.init();
    let path = write_file(&sandbox.src(), "application.toml", body.as_bytes());
    let report = sandbox.import_ok(&[&path], &["--until", "graph", "--no-ocr"]);
    let document = report["items"][0]["document_id"]
        .as_str()
        .expect("导入产生文档")
        .to_owned();
    sandbox.json_data(&["pipeline", "run"]);
    sandbox.json_data(&["finding", "run", "--all"]);
    Outcome {
        relations: sandbox.json_data(&["relation", "list", "--doc", &document, "--limit", "100"]),
        findings: sandbox.json_data(&["finding", "list", "--doc", &document, "--limit", "100"]),
    }
}

fn rows(value: &Value) -> &[Value] {
    value["items"].as_array().expect("查询结果有 items")
}

fn has_account_edge(value: &Value, host: &str, account: &str) -> bool {
    rows(value).iter().any(|edge| {
        edge["type"] == "has_account"
            && edge["from"]["type"] == "host"
            && edge["from"]["label"] == host
            && edge["to"]["type"] == "account"
            && edge["to"]["label"] == account
    })
}

fn has_credential_edge(value: &Value, account: &str, password: &str) -> bool {
    rows(value).iter().any(|edge| {
        edge["type"] == "uses_credential"
            && edge["from"]["type"] == "account"
            && edge["from"]["label"] == account
            && edge["to"]["type"] == "credential"
            && edge["to"]["label"] == password
    })
}

fn plaintext_severities(value: &Value) -> Vec<&str> {
    rows(value)
        .iter()
        .filter(|finding| finding["type"] == "plaintext_credential")
        .filter_map(|finding| finding["severity"].as_str())
        .collect()
}

fn has_any_account_edge(value: &Value) -> bool {
    rows(value).iter().any(|edge| edge["type"] == "has_account")
}

#[test]
fn ext_006_toml_top_level_dotted_keys_bind_account_password_and_host() {
    let outcome = run_case(
        "toml-top-level-dotted",
        "app.db.host = \"db-toml.corp.example\"\napp.db.username = \"svc_toml\"\napp.db.password = \"Tx#Fiction2026\"\n",
    );
    assert!(has_account_edge(
        &outcome.relations,
        "db-toml.corp.example",
        "svc_toml"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_toml",
        "Tx#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_toml_section_dotted_keys_bind_account_password_and_host() {
    let outcome = run_case(
        "toml-section-dotted",
        "[app]\ndb.host = \"db-toml-section.corp.example\"\ndb.username = \"svc_toml_section\"\ndb.password = \"Ts#Fiction2026\"\n",
    );
    assert!(has_account_edge(
        &outcome.relations,
        "db-toml-section.corp.example",
        "svc_toml_section"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_toml_section",
        "Ts#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_toml_inline_dotted_keys_bind_account_password_and_host() {
    let outcome = run_case(
        "toml-inline-dotted",
        "app = { db.host = \"db-toml-inline.corp.example\", db.username = \"svc_toml_inline\", db.password = \"Ti#Fiction2026\" }\n",
    );
    assert!(has_account_edge(
        &outcome.relations,
        "db-toml-inline.corp.example",
        "svc_toml_inline"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_toml_inline",
        "Ti#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_toml_array_table_dotted_keys_bind_account_password_and_host() {
    let outcome = run_case(
        "toml-array-table-dotted",
        "[[app]]\ndb.host = \"db-toml-array.corp.example\"\ndb.username = \"svc_toml_array\"\ndb.password = \"Ta#Fiction2026\"\n",
    );
    assert!(has_account_edge(
        &outcome.relations,
        "db-toml-array.corp.example",
        "svc_toml_array"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_toml_array",
        "Ta#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_toml_split_dotted_prefix_binds_account_password_and_host() {
    let outcome = run_case(
        "toml-split-dotted",
        "app.db.host = \"db-toml-split.corp.example\"\n# 同一个前缀在另一处继续出现\napp.db.username = \"svc_toml_split\"\napp.db.password = \"Ts#Fiction2026\"\n",
    );
    assert!(has_account_edge(
        &outcome.relations,
        "db-toml-split.corp.example",
        "svc_toml_split"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_toml_split",
        "Ts#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_toml_header_and_dotted_groups_both_keep_their_bindings() {
    let outcome = run_case(
        "toml-header-and-dotted",
        "app.db.host = \"db-dotted-mixed.corp.example\"\napp.db.username = \"svc_dotted_mixed\"\napp.db.password = \"Td#Fiction2026\"\n[header.db]\nhost = \"db-header-mixed.corp.example\"\nusername = \"svc_header_mixed\"\npassword = \"Th#Fiction2026\"\n",
    );
    assert!(has_account_edge(
        &outcome.relations,
        "db-dotted-mixed.corp.example",
        "svc_dotted_mixed"
    ));
    assert!(has_account_edge(
        &outcome.relations,
        "db-header-mixed.corp.example",
        "svc_header_mixed"
    ));
    assert_eq!(
        rows(&outcome.relations)
            .iter()
            .filter(|edge| edge["type"] == "uses_credential")
            .count(),
        2
    );
    assert_eq!(
        plaintext_severities(&outcome.findings),
        vec!["critical", "critical"]
    );
}

#[test]
fn ext_006_toml_quoted_dotted_keys_stay_plain_text() {
    let outcome = run_case(
        "toml-quoted-dotted",
        "\"app.db\".host = \"db-quoted.corp.example\"\n\"app.db\".username = \"svc_quoted\"\n\"app.db\".password = \"Tq#Fiction2026\"\n",
    );
    assert!(!has_any_account_edge(&outcome.relations));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}
