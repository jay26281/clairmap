//! 配置键路径分组的端到端回归。
//!
//! 这些用例从真实 worker 的配置解析开始，检查记录关系和明文凭据风险，避免只验证内部组号。

mod common;

use std::path::PathBuf;

use common::{Sandbox, write_file};
use serde_json::Value;

fn worker() -> Option<PathBuf> {
    std::env::var_os("CLAIRMAP_TEST_WORKER_EXE")
        .or_else(|| std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE"))
        .map(PathBuf::from)
        .filter(|path| path.is_file())
}

struct Outcome {
    relations: Value,
    findings: Value,
}

fn run_case(tag: &str, name: &str, body: &str) -> Option<Outcome> {
    let worker = worker()?;
    let sandbox = Sandbox::with_worker(tag, &worker);
    sandbox.init();
    let path = write_file(&sandbox.src(), name, body.as_bytes());
    let report = sandbox.import_ok(&[&path], &["--until", "graph", "--no-ocr"]);
    let document = report["items"][0]["document_id"]
        .as_str()
        .expect("导入产生文档")
        .to_owned();
    sandbox.json_data(&["pipeline", "run"]);
    sandbox.json_data(&["finding", "run", "--all"]);
    Some(Outcome {
        relations: sandbox.json_data(&["relation", "list", "--doc", &document, "--limit", "100"]),
        findings: sandbox.json_data(&["finding", "list", "--doc", &document, "--limit", "100"]),
    })
}

fn rows(value: &Value) -> &[Value] {
    value["items"].as_array().expect("查询结果有 items")
}

fn has_edge(value: &Value, kind: &str, from_type: &str, from_label: Option<&str>) -> bool {
    rows(value).iter().any(|edge| {
        edge["type"] == kind
            && edge["from"]["type"] == from_type
            && from_label.is_none_or(|label| edge["from"]["label"] == label)
    })
}

fn has_credential_edge(value: &Value) -> bool {
    rows(value).iter().any(|edge| {
        edge["type"] == "uses_credential"
            && edge["from"]["type"] == "account"
            && edge["to"]["type"] == "credential"
    })
}

fn plaintext_severities(value: &Value) -> Vec<&str> {
    rows(value)
        .iter()
        .filter(|finding| finding["type"] == "plaintext_credential")
        .filter_map(|finding| finding["severity"].as_str())
        .collect()
}

#[test]
fn ext_006_properties_account_password_and_unrelated_host_has_no_target() {
    let Some(outcome) = run_case(
        "props-unrelated-account",
        "application.properties",
        "app.db.username=svc_orders\napp.db.password=Qx#Fiction2026\nnotify.smtp.host=mail-ops.corp.example\n",
    ) else {
        return;
    };
    assert!(!has_edge(
        &outcome.relations,
        "has_account",
        "host",
        Some("mail-ops.corp.example")
    ));
    assert!(has_credential_edge(&outcome.relations));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}

#[test]
fn ext_006_properties_password_only_and_unrelated_host_has_no_target() {
    let Some(outcome) = run_case(
        "props-unrelated-password",
        "application.properties",
        "app.db.password=Qx#Fiction2027\nnotify.smtp.host=mail-alert.corp.example\n",
    ) else {
        return;
    };
    assert!(!has_edge(
        &outcome.relations,
        "has_account",
        "host",
        Some("mail-alert.corp.example")
    ));
    assert!(!has_credential_edge(&outcome.relations));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}

#[test]
fn ext_006_properties_database_host_wins_over_unrelated_host() {
    let Some(outcome) = run_case(
        "props-database-host",
        "application.properties",
        "app.db.host=db-ledger.corp.example\napp.db.username=svc_ledger\napp.db.password=Qx#Fiction2028\nnotify.smtp.host=mail-ledger.corp.example\n",
    ) else {
        return;
    };
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "host",
        Some("db-ledger.corp.example")
    ));
    assert!(!has_edge(
        &outcome.relations,
        "has_account",
        "host",
        Some("mail-ledger.corp.example")
    ));
    assert!(has_credential_edge(&outcome.relations));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_properties_two_unrelated_hosts_have_no_target() {
    let Some(outcome) = run_case(
        "props-two-unrelated-hosts",
        "application.properties",
        "app.db.username=svc_archive\napp.db.password=Qx#Fiction2029\nnotify.smtp.host=mail-a.corp.example\nnotify.smtp.backup.host=mail-b.corp.example\n",
    ) else {
        return;
    };
    assert!(!has_edge(&outcome.relations, "has_account", "host", None));
    assert!(has_credential_edge(&outcome.relations));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}

#[test]
fn ext_006_nested_json_keeps_unrelated_host_unbound() {
    let Some(outcome) = run_case(
        "nested-json-unrelated-host",
        "application.json",
        r#"{"app":{"db":{"username":"svc_json","password":"Jx#Fiction2026"}},"notify":{"smtp":{"host":"mail-json.corp.example"}}}"#,
    ) else {
        return;
    };
    assert!(!has_edge(&outcome.relations, "has_account", "host", None));
    assert!(has_credential_edge(&outcome.relations));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}

#[test]
fn ext_006_nested_yaml_keeps_unrelated_host_unbound() {
    let Some(outcome) = run_case(
        "nested-yaml-unrelated-host",
        "application.yml",
        "app:\n  db:\n    username: svc_yaml\n    password: Yx#Fiction2026\nnotify:\n  smtp:\n    host: mail-yaml.corp.example\n",
    ) else {
        return;
    };
    assert!(!has_edge(&outcome.relations, "has_account", "host", None));
    assert!(has_credential_edge(&outcome.relations));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}

#[test]
fn ext_006_unsegmented_ini_has_the_same_parent_group_as_properties() {
    let Some(outcome) = run_case(
        "ini-unsegmented",
        "application.ini",
        "app.db.username=svc_ini\napp.db.password=Ix#Fiction2026\nnotify.smtp.host=mail-ini.corp.example\n",
    ) else {
        return;
    };
    assert!(!has_edge(&outcome.relations, "has_account", "host", None));
    assert!(has_credential_edge(&outcome.relations));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}

#[test]
fn ext_006_app_db_host_username_password_bind_to_the_same_host() {
    let Some(outcome) = run_case(
        "props-same-app-db",
        "application.properties",
        "app.db.host=db-primary.corp.example\napp.db.username=svc_primary\napp.db.password=Px#Fiction2026\n",
    ) else {
        return;
    };
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "host",
        Some("db-primary.corp.example")
    ));
    assert!(has_credential_edge(&outcome.relations));
}

#[test]
fn ext_006_root_host_username_password_bind_to_the_same_host() {
    let Some(outcome) = run_case(
        "props-root-config",
        "application.properties",
        "host=db-root.corp.example\nusername=svc_root\npassword=Rx#Fiction2026\n",
    ) else {
        return;
    };
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "host",
        Some("db-root.corp.example")
    ));
    assert!(has_credential_edge(&outcome.relations));
}

#[test]
fn ext_006_two_database_prefixes_bind_each_host_to_its_own_account() {
    let Some(outcome) = run_case(
        "props-two-databases",
        "application.properties",
        "ds.master.host=db-master.corp.example\nds.master.username=svc_master\nds.master.password=Mx#Fiction2026\nds.slave.host=db-slave.corp.example\nds.slave.username=svc_slave\nds.slave.password=Sx#Fiction2026\n",
    ) else {
        return;
    };
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "host",
        Some("db-master.corp.example")
    ));
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "host",
        Some("db-slave.corp.example")
    ));
    assert_eq!(
        rows(&outcome.relations)
            .iter()
            .filter(|edge| edge["type"] == "uses_credential")
            .count(),
        2
    );
}

#[test]
fn ext_006_database_host_beats_a_host_in_a_sibling_section() {
    let Some(outcome) = run_case(
        "props-sibling-section",
        "application.properties",
        "app.db.host=db-section.corp.example\napp.db.username=svc_section\napp.db.password=Dx#Fiction2026\nnotify.smtp.host=mail-section.corp.example\n",
    ) else {
        return;
    };
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "host",
        Some("db-section.corp.example")
    ));
    assert!(!has_edge(
        &outcome.relations,
        "has_account",
        "host",
        Some("mail-section.corp.example")
    ));
}

#[test]
fn ext_006_credentials_wrappers_keep_account_password_and_outer_host_together() {
    for wrapper in ["credentials", "credential", "auth"] {
        let Some(outcome) = run_case(
            &format!("props-{wrapper}-wrapper"),
            "application.properties",
            &format!(
                "app.db.host=db-{wrapper}.corp.example\napp.db.{wrapper}.username=svc_{wrapper}\napp.db.{wrapper}.password=Wx#Fiction2026\n"
            ),
        ) else {
            return;
        };
        assert!(has_edge(
            &outcome.relations,
            "has_account",
            "host",
            Some(&format!("db-{wrapper}.corp.example"))
        ));
        assert!(has_credential_edge(&outcome.relations));
    }
}

#[test]
fn ext_006_connection_pool_wrappers_keep_account_password_and_outer_host_together() {
    for wrapper in ["hikari", "druid", "dbcp2", "tomcat"] {
        let Some(outcome) = run_case(
            &format!("props-{wrapper}-pool"),
            "application.properties",
            &format!(
                "app.db.host=db-{wrapper}.corp.example\napp.db.{wrapper}.username=svc_{wrapper}\napp.db.{wrapper}.password=Px#Fiction2026\n"
            ),
        ) else {
            return;
        };
        assert!(has_edge(
            &outcome.relations,
            "has_account",
            "host",
            Some(&format!("db-{wrapper}.corp.example"))
        ));
        assert!(has_credential_edge(&outcome.relations));
    }
}

#[test]
#[ignore = "连接串实体未进入结构记录角色，目标 URL 关系不是本次 Section 分组代码覆盖的链路"]
fn ext_006_datasource_url_binds_pool_account_and_password_to_the_url() {
    let Some(outcome) = run_case(
        "props-datasource-url",
        "application.properties",
        "spring.datasource.url=jdbc:mysql://db-url.internal:3306/orders\nspring.datasource.hikari.username=svc_url\nspring.datasource.hikari.password=Ux#Fiction2026\n",
    ) else {
        return;
    };
    assert!(has_credential_edge(&outcome.relations));
    assert!(!has_edge(&outcome.relations, "has_account", "host", None));
}

#[test]
fn ext_006_jdbc_url_does_not_bind_an_unrelated_host() {
    let Some(outcome) = run_case(
        "props-jdbc-url",
        "application.properties",
        "jdbc.url=jdbc:mysql://db-jdbc.corp.example:3306/orders\njdbc.username=svc_jdbc\njdbc.password=Jx#Fiction2026\nnotify.smtp.host=mail-jdbc.corp.example\n",
    ) else {
        return;
    };
    assert!(!has_edge(
        &outcome.relations,
        "has_account",
        "host",
        Some("mail-jdbc.corp.example")
    ));
    assert!(has_credential_edge(&outcome.relations));
}

#[test]
fn ext_006_deeper_host_prefix_does_not_bind_to_database_password() {
    let Some(outcome) = run_case(
        "props-deeper-host",
        "application.properties",
        "app.db.primary.host=db-primary.corp.example\napp.db.username=svc_deeper\napp.db.password=Dx#Fiction2026\n",
    ) else {
        return;
    };
    assert!(!has_edge(&outcome.relations, "has_account", "host", None));
    assert!(has_credential_edge(&outcome.relations));
}

#[test]
fn ext_006_side_section_host_does_not_bind_to_database_password() {
    let Some(outcome) = run_case(
        "props-side-section",
        "application.properties",
        "app.db.username=svc_side\napp.db.password=Sx#Fiction2026\napp.host=app-side.corp.example\n",
    ) else {
        return;
    };
    assert!(!has_edge(&outcome.relations, "has_account", "host", None));
    assert!(has_credential_edge(&outcome.relations));
}

#[test]
fn ext_006_underscore_keys_and_dotenv_do_not_create_a_host_target() {
    for (name, body) in [
        (
            "application.properties",
            "db_password=Ux#Fiction2026\nsmtp_host=mail-under.corp.example\n",
        ),
        (
            ".env",
            "DB_PASSWORD=Ex#Fiction2026\nSMTP_HOST=mail-env.corp.example\n",
        ),
    ] {
        let Some(outcome) = run_case("underscore-keys", name, body) else {
            return;
        };
        assert!(!has_edge(&outcome.relations, "has_account", "host", None));
    }
}

#[test]
#[ignore = "TOML 顶层 dotted key 先被 worker 的逐行覆盖率检查退回纯文本，问题不在 Section 分组"]
fn ext_006_toml_top_level_dotted_keys_bind_account_password_and_host() {
    let Some(outcome) = run_case(
        "toml-dotted-config",
        "application.toml",
        "app.db.host = \"db-toml.corp.example\"\napp.db.username = \"svc_toml\"\napp.db.password = \"Tx#Fiction2026\"\n",
    ) else {
        return;
    };
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "host",
        Some("db-toml.corp.example")
    ));
    assert!(has_credential_edge(&outcome.relations));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}
