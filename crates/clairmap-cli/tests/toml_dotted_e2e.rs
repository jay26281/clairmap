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
    mentions: Value,
    entities: Value,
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
        mentions: sandbox.json_data(&["mention", "list", "--doc", &document, "--limit", "1000"]),
        entities: sandbox.json_data(&["entity", "list", "--doc", &document, "--limit", "1000"]),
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

fn has_plaintext_target(value: &Value, target: &str, severity: &str) -> bool {
    rows(value).iter().any(|finding| {
        finding["type"] == "plaintext_credential"
            && (finding["subject"]["label"] == target
                || finding["subject"]["label"] == format!("\"{target}\""))
            && finding["severity"] == severity
    })
}

fn has_any_account_edge(value: &Value) -> bool {
    rows(value).iter().any(|edge| edge["type"] == "has_account")
}

fn has_credential_node(value: &Value) -> bool {
    rows(value)
        .iter()
        .any(|edge| edge["from"]["type"] == "credential" || edge["to"]["type"] == "credential")
}

fn credential_items(value: &Value) -> Vec<&Value> {
    rows(value)
        .iter()
        .filter(|row| row["type"] == "credential")
        .collect()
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
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_dotted_mixed",
        "Td#Fiction2026"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_header_mixed",
        "Th#Fiction2026"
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
fn ext_006_toml_quoted_dotted_keys_bind_account_password_and_host() {
    let outcome = run_case(
        "toml-quoted-dotted",
        "\"app.db\".host = \"db-quoted.corp.example\"\n\"app.db\".username = \"svc_quoted\"\n\"app.db\".password = \"Tq#Fiction2026\"\n",
    );
    assert!(has_account_edge(
        &outcome.relations,
        "db-quoted.corp.example",
        "svc_quoted"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_quoted",
        "Tq#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_toml_inline_quoted_comma_key_stays_plain_text() {
    let outcome = run_case(
        "toml-inline-quoted-comma",
        "app = { \"db,x\".host = \"db-unrecognized.corp.example\", \"db,x\".username = \"svc_unrecognized\", \"db,x\".password = \"Tu#Fiction2026\" }\n",
    );
    assert!(!has_any_account_edge(&outcome.relations));
    assert!(has_plaintext_target(
        &outcome.findings,
        "Tu#Fiction2026",
        "high"
    ));
}

#[test]
fn ext_006_toml_table_quoted_comma_key_keeps_bindings() {
    let outcome = run_case(
        "toml-table-quoted-comma",
        "[app.db]\nhost = \"db-quoted-comma.corp.example\"\nusername = \"svc_quoted_comma\"\npassword = \"Tq#Fiction2026\"\n\"主,备\" = \"双机\"\n",
    );
    assert!(has_account_edge(
        &outcome.relations,
        "db-quoted-comma.corp.example",
        "svc_quoted_comma"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_quoted_comma",
        "Tq#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_toml_inline_quoted_comma_key_keeps_bindings() {
    let outcome = run_case(
        "toml-inline-quoted-comma-supported",
        "[app.db]\nhost = \"db-inline-comma.corp.example\"\nusername = \"svc_inline_comma\"\npassword = \"Ti#Fiction2026\"\nopts = { \"a,b\" = 1 }\n",
    );
    assert!(has_account_edge(
        &outcome.relations,
        "db-inline-comma.corp.example",
        "svc_inline_comma"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_inline_comma",
        "Ti#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_toml_dotted_keys_with_ports_bind_account_password_and_host() {
    let outcome = run_case(
        "toml-dotted-ports",
        "app.db.host = \"db-ports.corp.example\"\napp.db.username = \"svc_ports\"\napp.db.password = \"Tp#Fiction2026\"\napp.db.ports = [5432, 5433]\n",
    );
    assert!(has_account_edge(
        &outcome.relations,
        "db-ports.corp.example",
        "svc_ports"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_ports",
        "Tp#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_toml_dotted_keys_with_pool_bind_account_password_and_host() {
    let outcome = run_case(
        "toml-dotted-pool",
        "app.db.host = \"db-pool.corp.example\"\napp.db.username = \"svc_pool\"\napp.db.password = \"Tl#Fiction2026\"\napp.db.pool = { max = 20 }\n",
    );
    assert!(has_account_edge(
        &outcome.relations,
        "db-pool.corp.example",
        "svc_pool"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_pool",
        "Tl#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_toml_spaced_dotted_keys_bind_account_password_and_host() {
    let outcome = run_case(
        "toml-spaced-dotted",
        "app . db . host = \"db-spaced.corp.example\"\napp . db . username = \"svc_spaced\"\napp . db . password = \"Ts#Fiction2026\"\n",
    );
    assert!(has_account_edge(
        &outcome.relations,
        "db-spaced.corp.example",
        "svc_spaced"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_spaced",
        "Ts#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_toml_table_with_empty_array_keeps_bindings() {
    let outcome = run_case(
        "toml-table-empty-array",
        "[app.db]\nhost = \"db-empty-array.corp.example\"\nusername = \"svc_empty_array\"\npassword = \"Te#Fiction2026\"\ntags = []\n",
    );
    assert!(has_account_edge(
        &outcome.relations,
        "db-empty-array.corp.example",
        "svc_empty_array"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_empty_array",
        "Te#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_toml_table_with_empty_inline_table_keeps_bindings() {
    let outcome = run_case(
        "toml-table-empty-inline",
        "[app.db]\nhost = \"db-empty-inline.corp.example\"\nusername = \"svc_empty_inline\"\npassword = \"Tf#Fiction2026\"\nopts = {}\n",
    );
    assert!(has_account_edge(
        &outcome.relations,
        "db-empty-inline.corp.example",
        "svc_empty_inline"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_empty_inline",
        "Tf#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_toml_table_with_empty_header_keeps_bindings() {
    let outcome = run_case(
        "toml-table-empty-header",
        "[app.db]\nhost = \"db-empty-header.corp.example\"\nusername = \"svc_empty_header\"\npassword = \"Tg#Fiction2026\"\n[other]\n",
    );
    assert!(has_account_edge(
        &outcome.relations,
        "db-empty-header.corp.example",
        "svc_empty_header"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_empty_header",
        "Tg#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_toml_quoted_equals_container_binds_account_and_password() {
    let outcome = run_case(
        "toml-quoted-equals-container",
        "users = { \"cn=app,dc=x\" = { username = \"svc_cn\", password = \"Tc#Fiction2026\" } }\n",
    );
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_cn",
        "Tc#Fiction2026"
    ));
}

#[test]
fn ext_006_toml_empty_password_values_do_not_become_credentials() {
    for (tag, body) in [
        ("toml-empty-password-array", "password = []\n"),
        ("toml-empty-password-inline", "password = {}\n"),
        ("toml-empty-password-header", "[password]\n"),
    ] {
        let outcome = run_case(tag, body);
        assert!(!has_credential_node(&outcome.relations), "{tag}");
        assert!(
            !rows(&outcome.findings)
                .iter()
                .any(|finding| finding["type"] == "plaintext_credential"),
            "{tag}"
        );
        let mentions = credential_items(&outcome.mentions);
        assert!(
            mentions.is_empty(),
            "{tag}: credential mentions {mentions:?}"
        );
        let entities = credential_items(&outcome.entities);
        assert!(
            entities.is_empty(),
            "{tag}: credential entities {entities:?}"
        );
    }
}

#[test]
fn ext_006_toml_nonempty_password_has_credential_mention_and_entity() {
    let outcome = run_case(
        "toml-password-credential-lists",
        "app.db.host = \"db-lists.corp.example\"\napp.db.username = \"svc_lists\"\napp.db.password = \"Tl#Fiction2026\"\n",
    );
    let mentions = credential_items(&outcome.mentions);
    assert!(!mentions.is_empty(), "credential mentions: {mentions:?}");
    let entities = credential_items(&outcome.entities);
    assert!(!entities.is_empty(), "credential entities: {entities:?}");
}
