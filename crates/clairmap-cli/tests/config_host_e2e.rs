//! 配置键路径分组的端到端回归。
//!
//! 这些用例从真实 worker 的配置解析开始，检查记录关系和明文凭据风险，避免只验证内部组号。

mod common;

use std::path::PathBuf;

use common::{Sandbox, write_file};
use serde_json::Value;

fn worker() -> PathBuf {
    std::env::var_os("CLAIRMAP_TEST_WORKER_EXE")
        .or_else(|| std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE"))
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .unwrap_or_else(|| {
            panic!("配置端到端测试需要 CLAIRMAP_TEST_WORKER_EXE 或 CLAIRMAP_TEST_PROD_WORKER_EXE")
        })
}

struct Outcome {
    relations: Value,
    findings: Value,
}

fn run_case(tag: &str, name: &str, body: &str) -> Outcome {
    let worker = worker();
    let sandbox = Sandbox::with_worker(tag, &worker);
    sandbox.init();
    let path = write_file(&sandbox.src(), name, body.as_bytes());
    run_imported_case(sandbox, path)
}

fn run_file_case(tag: &str, relative: &str) -> Outcome {
    let worker = worker();
    let sandbox = Sandbox::with_worker(tag, &worker);
    sandbox.init();
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/corpus")
        .join(relative);
    assert!(path.is_file(), "测试资料不存在：{}", path.display());
    run_imported_case(sandbox, path)
}

fn run_imported_case(sandbox: common::Sandbox, path: PathBuf) -> Outcome {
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

fn has_any_edge(value: &Value, kind: &str, from_type: &str, from_label: Option<&str>) -> bool {
    rows(value).iter().any(|edge| {
        edge["type"] == kind
            && edge["from"]["type"] == from_type
            && from_label.is_none_or(|label| edge["from"]["label"] == label)
    })
}

fn has_any_credential_edge(value: &Value) -> bool {
    rows(value).iter().any(|edge| {
        edge["type"] == "uses_credential"
            && edge["from"]["type"] == "account"
            && edge["to"]["type"] == "credential"
    })
}

fn has_edge(
    value: &Value,
    kind: &str,
    from_type: &str,
    from_label: &str,
    to_type: &str,
    to_label: &str,
) -> bool {
    rows(value).iter().any(|edge| {
        edge["type"] == kind
            && edge["from"]["type"] == from_type
            && edge["from"]["label"] == from_label
            && edge["to"]["type"] == to_type
            && edge["to"]["label"] == to_label
    })
}

fn has_credential_edge(value: &Value, account: &str, credential: &str) -> bool {
    has_edge(
        value,
        "uses_credential",
        "account",
        account,
        "credential",
        credential,
    )
}

fn plaintext_severities(value: &Value) -> Vec<&str> {
    rows(value)
        .iter()
        .filter(|finding| finding["type"] == "plaintext_credential")
        .filter_map(|finding| finding["severity"].as_str())
        .collect()
}

fn finding_severities<'a>(value: &'a Value, kind: &str) -> Vec<&'a str> {
    rows(value)
        .iter()
        .filter(|finding| finding["type"] == kind)
        .filter_map(|finding| finding["severity"].as_str())
        .collect()
}

#[test]
fn ext_006_properties_account_password_and_unrelated_host_has_no_target() {
    let outcome = run_case(
        "props-unrelated-account",
        "application.properties",
        "app.db.username=svc_orders\napp.db.password=Qx#Fiction2026\nnotify.smtp.host=mail-ops.corp.example\n",
    );
    assert!(!has_any_edge(
        &outcome.relations,
        "has_account",
        "host",
        None
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_orders",
        "Qx#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}

#[test]
fn ext_006_properties_password_only_and_unrelated_host_has_no_target() {
    let outcome = run_case(
        "props-unrelated-password",
        "application.properties",
        "app.db.password=Qx#Fiction2027\nnotify.smtp.host=mail-alert.corp.example\n",
    );
    assert!(!has_any_edge(
        &outcome.relations,
        "has_account",
        "host",
        None
    ));
    assert!(!has_any_credential_edge(&outcome.relations));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}

#[test]
fn ext_006_properties_database_host_wins_over_unrelated_host() {
    let outcome = run_case(
        "props-database-host",
        "application.properties",
        "app.db.host=db-ledger.corp.example\napp.db.username=svc_ledger\napp.db.password=Qx#Fiction2028\nnotify.smtp.host=mail-ledger.corp.example\n",
    );
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "host",
        "db-ledger.corp.example",
        "account",
        "svc_ledger"
    ));
    assert!(!has_edge(
        &outcome.relations,
        "has_account",
        "host",
        "mail-ledger.corp.example",
        "account",
        "svc_ledger"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_ledger",
        "Qx#Fiction2028"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_properties_two_unrelated_hosts_have_no_target() {
    let outcome = run_case(
        "props-two-unrelated-hosts",
        "application.properties",
        "app.db.username=svc_archive\napp.db.password=Qx#Fiction2029\nnotify.smtp.host=mail-a.corp.example\nnotify.smtp.backup.host=mail-b.corp.example\n",
    );
    assert!(!has_any_edge(
        &outcome.relations,
        "has_account",
        "host",
        None
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_archive",
        "Qx#Fiction2029"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}

#[test]
fn ext_006_nested_json_keeps_unrelated_host_unbound() {
    let outcome = run_case(
        "nested-json-unrelated-host",
        "application.json",
        r#"{"app":{"db":{"username":"svc_json","password":"Jx#Fiction2026"}},"notify":{"smtp":{"host":"mail-json.corp.example"}}}"#,
    );
    assert!(!has_any_edge(
        &outcome.relations,
        "has_account",
        "host",
        None
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_json",
        "Jx#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}

#[test]
fn ext_006_nested_yaml_keeps_unrelated_host_unbound() {
    let outcome = run_case(
        "nested-yaml-unrelated-host",
        "application.yml",
        "app:\n  db:\n    username: svc_yaml\n    password: Yx#Fiction2026\nnotify:\n  smtp:\n    host: mail-yaml.corp.example\n",
    );
    assert!(!has_any_edge(
        &outcome.relations,
        "has_account",
        "host",
        None
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_yaml",
        "Yx#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}

#[test]
fn ext_006_unsegmented_ini_has_the_same_parent_group_as_properties() {
    let outcome = run_case(
        "ini-unsegmented",
        "application.ini",
        "app.db.username=svc_ini\napp.db.password=Ix#Fiction2026\nnotify.smtp.host=mail-ini.corp.example\n",
    );
    assert!(!has_any_edge(
        &outcome.relations,
        "has_account",
        "host",
        None
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_ini",
        "Ix#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}

#[test]
fn ext_006_app_db_host_username_password_bind_to_the_same_host() {
    let outcome = run_case(
        "props-same-app-db",
        "application.properties",
        "app.db.host=db-primary.corp.example\napp.db.username=svc_primary\napp.db.password=Px#Fiction2026\n",
    );
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "host",
        "db-primary.corp.example",
        "account",
        "svc_primary"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_primary",
        "Px#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_root_host_username_password_bind_to_the_same_host() {
    let outcome = run_case(
        "props-root-config",
        "application.properties",
        "host=db-root.corp.example\nusername=svc_root\npassword=Rx#Fiction2026\n",
    );
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "host",
        "db-root.corp.example",
        "account",
        "svc_root"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_root",
        "Rx#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_two_database_prefixes_bind_each_host_to_its_own_account() {
    let outcome = run_case(
        "props-two-databases",
        "application.properties",
        "ds.master.host=db-master.corp.example\nds.master.username=svc_master\nds.master.password=Mx#Fiction2026\nds.slave.host=db-slave.corp.example\nds.slave.username=svc_slave\nds.slave.password=Sx#Fiction2026\n",
    );
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "host",
        "db-master.corp.example",
        "account",
        "svc_master"
    ));
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "host",
        "db-slave.corp.example",
        "account",
        "svc_slave"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_master",
        "Mx#Fiction2026"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_slave",
        "Sx#Fiction2026"
    ));
    assert_eq!(
        plaintext_severities(&outcome.findings),
        vec!["critical", "critical"]
    );
}

#[test]
fn ext_006_database_host_beats_a_host_in_a_sibling_section() {
    let outcome = run_case(
        "props-sibling-section",
        "application.properties",
        "app.db.host=db-section.corp.example\napp.db.username=svc_section\napp.db.password=Dx#Fiction2026\nnotify.smtp.host=mail-section.corp.example\n",
    );
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "host",
        "db-section.corp.example",
        "account",
        "svc_section"
    ));
    assert!(!has_edge(
        &outcome.relations,
        "has_account",
        "host",
        "mail-section.corp.example",
        "account",
        "svc_section"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_section",
        "Dx#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
}

#[test]
fn ext_006_same_section_host_and_port_keep_the_service_relation() {
    let outcome = run_case(
        "props-same-host-port",
        "application.properties",
        "app.db.host=db-port.internal\napp.db.port=5432\napp.db.username=svc_port\napp.db.password=Port#Fiction2026\n",
    );
    assert!(has_edge(
        &outcome.relations,
        "has_service",
        "host",
        "db-port.internal",
        "service",
        "5432\tdb-port.internal"
    ));
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "host",
        "db-port.internal",
        "account",
        "svc_port"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_port",
        "Port#Fiction2026"
    ));
}

#[test]
fn ext_006_cross_section_host_and_port_do_not_create_a_service_relation() {
    let outcome = run_case(
        "props-cross-host-port",
        "application.properties",
        "app.db.host=db-cross.internal\nredis.net.port=6379\napp.db.username=svc_cross\napp.db.password=Cross#Fiction2026\n",
    );
    assert!(!has_any_edge(
        &outcome.relations,
        "has_service",
        "host",
        Some("db-cross.internal")
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_cross",
        "Cross#Fiction2026"
    ));
}

#[test]
fn ext_006_credentials_wrappers_keep_account_password_and_outer_host_together() {
    for wrapper in ["credentials", "credential", "auth"] {
        let outcome = run_case(
            &format!("props-{wrapper}-wrapper"),
            "application.properties",
            &format!(
                "app.db.host=db-{wrapper}.corp.example\napp.db.{wrapper}.username=svc_{wrapper}\napp.db.{wrapper}.password=Wx#Fiction2026\n"
            ),
        );
        assert!(has_edge(
            &outcome.relations,
            "has_account",
            "host",
            &format!("db-{wrapper}.corp.example"),
            "account",
            &format!("svc_{wrapper}"),
        ));
        assert!(has_credential_edge(
            &outcome.relations,
            &format!("svc_{wrapper}"),
            "Wx#Fiction2026"
        ));
        assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
    }
}

#[test]
fn ext_006_connection_pool_wrappers_keep_account_password_and_outer_host_together() {
    for wrapper in ["hikari", "druid", "dbcp2", "tomcat"] {
        let outcome = run_case(
            &format!("props-{wrapper}-pool"),
            "application.properties",
            &format!(
                "app.db.host=db-{wrapper}.corp.example\napp.db.{wrapper}.username=svc_{wrapper}\napp.db.{wrapper}.password=Px#Fiction2026\n"
            ),
        );
        assert!(has_edge(
            &outcome.relations,
            "has_account",
            "host",
            &format!("db-{wrapper}.corp.example"),
            "account",
            &format!("svc_{wrapper}"),
        ));
        assert!(has_credential_edge(
            &outcome.relations,
            &format!("svc_{wrapper}"),
            "Px#Fiction2026"
        ));
        assert_eq!(plaintext_severities(&outcome.findings), vec!["critical"]);
    }
}

#[test]
fn ext_006_datasource_url_binds_pool_account_and_password_to_the_url() {
    let outcome = run_case(
        "props-datasource-url",
        "application.properties",
        "spring.datasource.url=jdbc:mysql://db-url.internal:3306/orders\nspring.datasource.hikari.username=svc_url\nspring.datasource.hikari.password=Ux#Fiction2026\n",
    );
    assert!(has_edge(
        &outcome.relations,
        "points_to",
        "connection_string",
        "jdbc:mysql://db-url.internal:3306/orders",
        "service",
        "db-url.internal:3306"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_url",
        "Ux#Fiction2026"
    ));
    assert!(!has_any_edge(
        &outcome.relations,
        "has_account",
        "host",
        None
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}

#[test]
fn ext_006_app_db_url_and_pool_credentials_bind_to_the_same_connection_string() {
    let outcome = run_case(
        "props-app-db-url",
        "application.properties",
        "app.db.url=jdbc:mysql://app-db.internal:3306/orders\napp.db.hikari.username=svc_app_db\napp.db.hikari.password=Ax#Fiction2026\n",
    );
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_app_db",
        "Ax#Fiction2026"
    ));
    assert!(has_edge(
        &outcome.relations,
        "points_to",
        "connection_string",
        "jdbc:mysql://app-db.internal:3306/orders",
        "service",
        "app-db.internal:3306"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}

#[test]
fn ext_006_jdbc_url_does_not_bind_an_unrelated_host() {
    let outcome = run_case(
        "props-jdbc-url",
        "application.properties",
        "jdbc.url=jdbc:mysql://db-jdbc.corp.example:3306/orders\njdbc.username=svc_jdbc\njdbc.password=Jx#Fiction2026\nnotify.smtp.host=mail-jdbc.corp.example\n",
    );
    assert!(!has_any_edge(
        &outcome.relations,
        "has_account",
        "host",
        Some("mail-jdbc.corp.example")
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_jdbc",
        "Jx#Fiction2026"
    ));
    assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
}

#[test]
fn ext_006_deeper_host_prefix_does_not_bind_to_database_password() {
    let outcome = run_case(
        "props-deeper-host",
        "application.properties",
        "app.db.primary.host=db-primary.corp.example\napp.db.username=svc_deeper\napp.db.password=Dx#Fiction2026\n",
    );
    assert!(!has_any_edge(
        &outcome.relations,
        "has_account",
        "host",
        None
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_deeper",
        "Dx#Fiction2026"
    ));
}

#[test]
fn ext_006_side_section_host_does_not_bind_to_database_password() {
    let outcome = run_case(
        "props-side-section",
        "application.properties",
        "app.db.username=svc_side\napp.db.password=Sx#Fiction2026\napp.host=app-side.corp.example\n",
    );
    assert!(!has_any_edge(
        &outcome.relations,
        "has_account",
        "host",
        None
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_side",
        "Sx#Fiction2026"
    ));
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
        let outcome = run_case("underscore-keys", name, body);
        assert!(!has_any_edge(
            &outcome.relations,
            "has_account",
            "host",
            None
        ));
        assert_eq!(plaintext_severities(&outcome.findings), vec!["high"]);
    }
}

#[test]
fn ext_006_real_ads_sync_keeps_playout_and_datasource_credentials_separate() {
    let outcome = run_file_case(
        "real-ads-sync",
        "media/广告编排系统/ads-sync/application.properties",
    );
    assert!(has_credential_edge(
        &outcome.relations,
        "ads_admin",
        "Adv#Sched2023"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "playadmin",
        "Ys#Play2022"
    ));
    assert_eq!(
        rows(&outcome.relations)
            .iter()
            .filter(|edge| edge["type"] == "uses_credential")
            .count(),
        2
    );
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "url",
        "http://10.91.10.21:8090/playlist/import",
        "account",
        "playadmin"
    ));
    assert!(!has_any_edge(
        &outcome.relations,
        "has_account",
        "host",
        None
    ));
    assert_eq!(
        plaintext_severities(&outcome.findings),
        vec!["critical", "critical"]
    );
    assert_eq!(
        finding_severities(&outcome.findings, "privileged_account_exposure"),
        vec!["high", "high"]
    );
}

#[test]
fn ext_006_real_erp_interface_keeps_mes_and_erp_credentials_separate() {
    let outcome = run_file_case(
        "real-erp-interface",
        "manufacturing/ERP/erp-interface/application.properties",
    );
    assert!(has_credential_edge(
        &outcome.relations,
        "erp_dba",
        "Erp#Hj2021db"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "svc_mesif",
        "MesIf!Erp2026"
    ));
    assert_eq!(
        rows(&outcome.relations)
            .iter()
            .filter(|edge| edge["type"] == "uses_credential")
            .count(),
        2
    );
    assert!(!has_any_edge(
        &outcome.relations,
        "has_account",
        "host",
        None
    ));
}

#[test]
fn ext_006_real_aml_engine_keeps_dmp_and_aml_credentials_separate() {
    let outcome = run_file_case(
        "real-aml-engine",
        "insurance/反洗钱/aml-engine/application.properties",
    );
    assert!(has_credential_edge(
        &outcome.relations,
        "aml_app",
        "Aml#Hy2024"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "dmp_etl",
        "Dmp#Hive2025"
    ));
    assert_eq!(
        rows(&outcome.relations)
            .iter()
            .filter(|edge| edge["type"] == "uses_credential")
            .count(),
        2
    );
    assert!(!has_any_edge(
        &outcome.relations,
        "has_account",
        "host",
        None
    ));
}

#[test]
fn ext_006_real_pms_service_keeps_rtdb_and_pms_credentials_separate() {
    let outcome = run_file_case(
        "real-pms-service",
        "energy/生产管理系统/pms-service/application.properties",
    );
    assert!(has_credential_edge(
        &outcome.relations,
        "pms_app",
        "Pms@2023ky"
    ));
    assert!(has_credential_edge(
        &outcome.relations,
        "rtdb_reader",
        "Rtdb!Kunyu88"
    ));
    assert_eq!(
        rows(&outcome.relations)
            .iter()
            .filter(|edge| edge["type"] == "uses_credential")
            .count(),
        2
    );
    assert!(has_edge(
        &outcome.relations,
        "has_account",
        "url",
        "http://10.31.30.40:8086/api/v2/",
        "account",
        "rtdb_reader"
    ));
    assert!(!has_any_edge(
        &outcome.relations,
        "has_account",
        "host",
        None
    ));
    assert_eq!(
        plaintext_severities(&outcome.findings),
        vec!["high", "high"]
    );
    assert!(finding_severities(&outcome.findings, "password_reuse").is_empty());
}
