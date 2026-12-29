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

use std::path::{Path, PathBuf};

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
fn ext_006_import_mysql_account_script_exposes_all_planted_passwords() {
    let Some(worker) = worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("mysql-account-passwords", &worker);
    sandbox.init();
    let corpus = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/corpus/internet");
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(corpus.join("manifest.json")).unwrap()).unwrap();
    let relative = "平台研发部/ucenter/db/ucenter_init.sql";
    let entry = manifest["files"]
        .as_array()
        .expect("语料文件清单")
        .iter()
        .find(|entry| entry["path"] == relative)
        .expect("样本在清单里");
    assert_eq!(entry["format"], "sql");
    let sample = corpus.join(relative);
    let report = sandbox.import_ok(&[&sample], &["--no-ocr", "--until", "graph"]);
    assert_eq!(report["parse"]["done"], 1, "必须用真实 worker 解析 SQL");
    let document = report["items"][0]["document_id"].as_str().expect("文档 ID");
    let listed = sandbox.json_data(&[
        "mention",
        "list",
        "--doc",
        document,
        "--entity-type",
        "credential",
    ]);
    let passwords = items(&listed);
    assert_eq!(passwords.len(), 4, "样本里的四处明文口令都应被抽取");
    let planted = by_type(entry["planted"].as_array().unwrap(), "credential");
    assert_eq!(planted.len(), 3);
    assert!(
        planted
            .iter()
            .all(|value| passwords.iter().any(|row| row["raw"] == value["value"]))
    );
    assert!(
        passwords
            .iter()
            .all(|row| planted.iter().any(|value| row["raw"] == value["value"]))
    );

    let run = sandbox.json_data(&["finding", "run", "--all"]);
    assert_eq!(run["caught_up"], true);
    let findings = sandbox.json_data(&["finding", "list"]);
    let plaintext = by_type(items(&findings), "plaintext_credential");
    assert_eq!(plaintext.len(), 3);
    assert!(plaintext.iter().all(|row| row["severity"] == "high"));
    assert_eq!(
        by_type(items(&findings), "bulk_credential_exposure").len(),
        1
    );
}

#[test]
fn ext_008_import_sql_password_statements_respects_literal_boundaries() {
    let Some(worker) = worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("sql-password-statements", &worker);
    sandbox.init();
    let sql = r#"
CREATE USER 'alpha'@'localhost' IDENTIFIED BY 'Cedar!329';
ALTER USER 'beta'@'192.0.2.%' IDENTIFIED BY 'Birch!786';
GRANT SELECT, INSERT ON reports.* TO 'gamma'@'%' IDENTIFIED BY 'Larch!641';
ALTER USER 'delta'@'localhost' IDENTIFIED WITH mysql_native_password BY 'Hazel!918';
SET PASSWORD FOR 'epsilon'@'localhost' = 'Maple!264';
CREATE LOGIN [report reader] WITH PASSWORD = 'Flint!683';
ALTER USER service_ro IDENTIFIED BY "Slate!731";
-- CREATE USER ignored IDENTIFIED BY 'Copper!368';
# ALTER USER ignored IDENTIFIED WITH mysql_native_password BY 'Grove!432';
/* 文档中的演示
CREATE USER ignored IDENTIFIED BY 'Mica!658';
SET PASSWORD FOR ignored = 'Garnet!832';
*/
ALTER USER ignored IDENTIFIED BY VALUES 'HASH0123456789';
ALTER USER ignored IDENTIFIED WITH mysql_native_password AS '*2DBA98F3D5B3AEEF891F77AA00D20CBF0FCCAB20';
ALTER USER ignored IDENTIFIED BY '<password>';
ALTER USER ignored IDENTIFIED BY 'password';
"#;
    let path = write_file(&sandbox.src(), "password-statements.sql", sql.as_bytes());
    let report = sandbox.import_ok(&[&path], &["--no-ocr"]);
    assert_eq!(report["parse"]["done"], 1, "必须用真实 worker 解析 SQL");
    let doc = report["items"][0]["document_id"].as_str().expect("文档 ID");
    let listed = sandbox.json_data(&[
        "mention",
        "list",
        "--doc",
        doc,
        "--entity-type",
        "credential",
    ]);
    let expected = [
        "Cedar!329",
        "Birch!786",
        "Larch!641",
        "Hazel!918",
        "Maple!264",
        "Flint!683",
        "Slate!731",
        // 多行注释里自成一行的语句照认。
        "Mica!658",
        "Garnet!832",
    ];
    for (index, value) in expected.iter().enumerate() {
        assert_eq!(
            items(&listed)
                .iter()
                .filter(|row| row["raw"] == *value)
                .count(),
            1,
            "第 {} 条 SQL 应恰好产出一条提及，原文只包括口令",
            index + 1
        );
    }
    assert_eq!(items(&listed).len(), expected.len(), "反例不应产出口令提及");
    assert!(items(&listed).iter().any(|row| row["raw"] == "Slate!731"
        && rule_of(row) == "clairmap.credential/cred.sql-user-identified-by"));
}

#[test]
fn ext_008_import_mysql_reports_password_inside_comment_across_ir_blocks() {
    let Some(worker) = worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("mysql-long-comment", &worker);
    sandbox.init();
    let statement = "CREATE USER 'report_reader'@'localhost' IDENTIFIED BY 'Rowan!634';";
    // 注释结束后再放一条相同的语句，注释分隔符都在中间语句的匹配窗口之外。
    let padding = "SELECT 1;\n".repeat(96);
    let sql = format!("/*\n{padding}{statement}\n{padding}*/\n{statement}\n");
    let path = write_file(&sandbox.src(), "long-comment.sql", sql.as_bytes());
    let report = sandbox.import_ok(&[&path], &["--no-ocr"]);
    assert_eq!(report["parse"]["done"], 1, "必须用真实 worker 解析 SQL");
    let doc = report["items"][0]["document_id"].as_str().expect("文档 ID");
    let content = sandbox.json_data(&["doc", "show", doc, "--content"]);
    let blocks: Vec<&str> = content["content"]["blocks"]
        .as_array()
        .expect("代码块")
        .iter()
        .map(|block| block["text"].as_str().expect("块文本"))
        .collect();
    let commented_block = blocks
        .iter()
        .position(|text| text.contains(statement))
        .expect("注释里的 SQL 语句保留在 IR 中");
    assert!(
        blocks[..commented_block]
            .iter()
            .any(|text| text.contains("/*"))
    );
    assert!(
        blocks[commented_block..=commented_block + 1]
            .iter()
            .all(|text| !text.contains("/*") && !text.contains("*/"))
    );
    assert!(
        blocks[commented_block + 2..]
            .iter()
            .any(|text| text.contains("*/"))
    );

    let listed = sandbox.json_data(&[
        "mention",
        "list",
        "--doc",
        doc,
        "--entity-type",
        "credential",
    ]);
    // 引擎不判断注释，里面的语句照报（宁可多报，不漏真口令）。
    assert_eq!(items(&listed).len(), 2);
    assert!(
        items(&listed)
            .iter()
            .all(|row| rule_of(row) == "clairmap.credential/cred.sql-mysql-identified-by")
    );
}

fn import_code_mentions(name: &str, code: &str) -> Option<Value> {
    let worker = worker()?;
    let sandbox = Sandbox::with_worker("code-password-candidates", &worker);
    sandbox.init();
    let path = write_file(&sandbox.src(), name, code.as_bytes());
    let report = sandbox.import_ok(&[&path], &["--no-ocr"]);
    assert_eq!(report["parse"]["done"], 1, "必须用真实 worker 解析代码");
    let doc = report["items"][0]["document_id"].as_str().expect("文档 ID");
    Some(sandbox.json_data(&["mention", "list", "--doc", doc]))
}

#[test]
fn ext_008_sql_candidate_keeps_mssql_hash_only() {
    let hash = format!("0x0200{}", "3a9b1f8c".repeat(17));
    let sql = format!("CREATE LOGIN report_reader WITH PASSWORD = {hash} HASHED;");
    let Some(mentions) = import_code_mentions("mssql-hash.sql", &sql) else {
        return;
    };
    assert_eq!(by_type(items(&mentions), "credential").len(), 0);
    let hashes = by_type(items(&mentions), "password_hash");
    assert_eq!(hashes.len(), 1);
    assert_eq!(rule_of(hashes[0]), "clairmap.credential/cred.hash-mssql");
    assert!(hashes[0]["raw"] == hash);
}

#[test]
fn ext_008_sql_candidate_keeps_mysql_hash_only() {
    let hash = "a92731f81268b014dfc1c123008ec2da08b7efcb";
    let sql = format!("ALTER USER report_reader IDENTIFIED BY PASSWORD '*{hash}';");
    let Some(mentions) = import_code_mentions("mysql-hash.sql", &sql) else {
        return;
    };
    assert_eq!(by_type(items(&mentions), "credential").len(), 0);
    let hashes = by_type(items(&mentions), "password_hash");
    assert_eq!(hashes.len(), 1);
    assert_eq!(
        rule_of(hashes[0]),
        "clairmap.credential/cred.hash-sha1-context"
    );
    assert!(hashes[0]["raw"] == hash);
}

const COMMENTED_LOGIN: &str = "CREATE LOGIN report_reader WITH PASSWORD = 'Vut!93abc';";

/// 注释里的 `CREATE LOGIN` 示例由原有通用规则认，和改动前一样照报。
#[test]
fn ext_008_sql_candidate_reports_commented_login() {
    for (name, sql) in [
        ("line-comment.sql", format!("-- {COMMENTED_LOGIN}\n")),
        (
            "inline-block-comment.sql",
            format!("/* {COMMENTED_LOGIN} */\n"),
        ),
        (
            "multiline-block-comment.sql",
            format!("/*\n{COMMENTED_LOGIN}\n*/\n"),
        ),
    ] {
        let Some(mentions) = import_code_mentions(name, &sql) else {
            return;
        };
        assert_eq!(by_type(items(&mentions), "credential").len(), 1, "{name}");
    }
}

#[test]
fn ext_008_sql_candidate_keeps_password_disclosed_in_comment() {
    let sql = "-- 注：初始口令统一为 Cedar!329，首次登录强制修改。\nSELECT 1;\n";
    let Some(mentions) = import_code_mentions("password-disclosure.sql", sql) else {
        return;
    };
    let passwords = by_type(items(&mentions), "credential");
    assert_eq!(passwords.len(), 1, "注释里直接披露的真实口令也要提取");
    assert!(passwords[0]["raw"] == "Cedar!329");
}

#[test]
fn ext_008_sql_candidate_keeps_quoted_password_literals() {
    let sql = "\
CREATE LOGIN alpha WITH PASSWORD = '0xA46B91FDA7E8';
CREATE LOGIN beta WITH PASSWORD = 'Birch!/*--#*/786';
ALTER USER gamma# IDENTIFIED BY \"Slate!731\";
";
    let Some(mentions) = import_code_mentions("quoted-passwords.sql", sql) else {
        return;
    };
    let passwords = by_type(items(&mentions), "credential");
    assert_eq!(passwords.len(), 3);
    assert!(
        passwords.iter().all(|row| {
            matches!(
                row["raw"].as_str(),
                Some("0xA46B91FDA7E8" | "Birch!/*--#*/786" | "Slate!731")
            )
        }),
        "引号内的十六进制前缀与注释符号都是口令的一部分"
    );
}

#[test]
fn ext_008_sql_candidate_keeps_password_assignment_in_javascript() {
    let Some(mentions) =
        import_code_mentions("password.js", "const account_password = 'Cedar!329';")
    else {
        return;
    };
    let passwords = by_type(items(&mentions), "credential");
    assert_eq!(passwords.len(), 1);
    assert_eq!(
        rule_of(passwords[0]),
        "clairmap.credential/cred.assignment-password"
    );
    assert!(passwords[0]["raw"] == "Cedar!329");
}

/// 导入一段代码并走到风险清单，返回口令提及原文与明文口令风险条数。
fn import_code_credentials_and_risks(name: &str, code: &str) -> Option<(Vec<String>, usize)> {
    let worker = worker()?;
    let sandbox = Sandbox::with_worker("sql-password-risks", &worker);
    sandbox.init();
    let path = write_file(&sandbox.src(), name, code.as_bytes());
    let report = sandbox.import_ok(&[&path], &["--no-ocr", "--until", "graph"]);
    assert_eq!(report["parse"]["done"], 1, "必须用真实 worker 解析代码");
    let doc = report["items"][0]["document_id"].as_str().expect("文档 ID");
    let mentions = sandbox.json_data(&[
        "mention",
        "list",
        "--doc",
        doc,
        "--entity-type",
        "credential",
    ]);
    let mut raws: Vec<String> = items(&mentions)
        .iter()
        .map(|row| row["raw"].as_str().expect("口令原文").to_owned())
        .collect();
    raws.sort();
    let run = sandbox.json_data(&["finding", "run", "--all"]);
    assert_eq!(run["caught_up"], true);
    let findings = sandbox.json_data(&["finding", "list"]);
    let plaintext = by_type(items(&findings), "plaintext_credential").len();
    Some((raws, plaintext))
}

#[test]
fn ext_012_import_datasource_and_connection_formats_reach_findings() {
    let Some(worker) = worker() else {
        if std::env::var_os("CI").is_some() {
            panic!(
                "CI 必须提供 {PROD_WORKER_ENV} 或 {TEST_WORKER_ENV}，不能跳过真实 worker 端到端测试"
            );
        }
        return;
    };
    let sandbox = Sandbox::with_worker("datasource-password-formats", &worker);
    sandbox.init();
    let files = [
        write_file(
            &sandbox.src(),
            "datasource.xml",
            br#"<datasources><datasource name="demo"><username>demo_xml</username><password>Synthetic#xml53</password></datasource></datasources>"#,
        ),
        write_file(
            &sandbox.src(),
            "datasource.json",
            br#"{"datasource":{"username":"demo_json","password":"Synthetic#json53"}}"#,
        ),
        write_file(
            &sandbox.src(),
            "access.properties",
            b"cloud.access_key_id=AKIA7Q9M4X2P8L6N3R5T\ncloud.secret_access_key=Jt8vP3mQ7xL2nR9cW5kH1sZ6\n",
        ),
        write_file(
            &sandbox.src(),
            "access.yml",
            b"cloud:\n  access_key_id: AKIA4H8K2N6P9Q3R7S5V\n  secret_access_key: Yw6dK2pM9rT4xN8cJ3vL7sQ5\n",
        ),
        write_file(
            &sandbox.src(),
            "access.json",
            br#"{"cloud":{"access_key_id":"AKIA9C4F7M2Q8N6R3T5V","secret_access_key":"Gh5pL8sW2xR7nD4kQ9mC6vT3"}}"#,
        ),
        write_file(
            &sandbox.src(),
            "web.config",
            br#"<?xml version="1.0"?><configuration><connectionStrings><add name="DEMO" connectionString="Server=10.20.30.40;Database=DEMO;User Id=demo_sa;Password=Synthetic#ado53;" providerName="System.Data.SqlClient"/></connectionStrings></configuration>"#,
        ),
        write_file(
            &sandbox.src(),
            "odbc.txt",
            b"Server=dbhost01;Database=DEMO;User Id=demo_odbc;Password=Synthetic#odbc53;",
        ),
    ];
    let paths: Vec<&Path> = files.iter().map(|path| path.as_path()).collect();
    let report = sandbox.import_ok(&paths, &["--no-ocr", "--until", "graph"]);
    assert_eq!(
        report["parse"]["done"], 7,
        "七种输入都必须由真实 worker 解析"
    );
    sandbox.json_data(&["finding", "run", "--all"]);

    let attribute = |detail: &Value, name: &str| {
        detail["mention"]["attributes"]
            .as_array()
            .expect("提及属性")
            .iter()
            .find(|attribute| attribute["name"] == name)
            .and_then(|attribute| attribute["value"].as_str())
            .map(str::to_owned)
    };
    for (index, item) in report["items"].as_array().unwrap().iter().enumerate() {
        let doc = item["document_id"].as_str().expect("文档 ID");
        let credentials = sandbox.json_data(&[
            "mention",
            "list",
            "--doc",
            doc,
            "--entity-type",
            "credential",
        ]);
        let credentials = items(&credentials);
        assert_eq!(credentials.len(), 1, "同一位置的口令只能保留一条提及");
        let credential_id = credentials[0]["id"].as_str().expect("口令提及 ID");
        let credential = sandbox.json_data(&["mention", "show", credential_id]);

        if index < 2 {
            let accounts =
                sandbox.json_data(&["mention", "list", "--doc", doc, "--entity-type", "account"]);
            let accounts = items(&accounts);
            assert_eq!(accounts.len(), 1, "数据源账号提及应保留");
            let account_id = accounts[0]["id"].as_str().expect("账号提及 ID");
            let account = sandbox.json_data(&["mention", "show", account_id]);
            assert_eq!(
                attribute(&credential, "bind_role").as_deref(),
                Some("password")
            );
            assert_eq!(
                attribute(&account, "bind_role").as_deref(),
                Some("username")
            );
            assert_eq!(
                attribute(&credential, "bind_group"),
                attribute(&account, "bind_group")
            );
            let relations = sandbox.json_data(&[
                "relation",
                "list",
                "--doc",
                doc,
                "--type",
                "uses_credential",
            ]);
            let relations = items(&relations);
            assert_eq!(
                relations.len(),
                1,
                "数据源账号与口令应有一条 uses_credential"
            );
            assert_eq!(relations[0]["from"]["type"], "account");
            assert_eq!(relations[0]["to"]["type"], "credential");
            let part_of =
                sandbox.json_data(&["relation", "list", "--doc", doc, "--type", "part_of"]);
            assert!(items(&part_of).is_empty(), "同级账号与口令不得发布 part_of");
        } else if index < 5 {
            let access_keys = sandbox.json_data(&[
                "mention",
                "list",
                "--doc",
                doc,
                "--entity-type",
                "access_key",
            ]);
            assert_eq!(items(&access_keys).len(), 1, "云密钥编号应保留");
            let credentials = sandbox.json_data(&[
                "mention",
                "list",
                "--doc",
                doc,
                "--entity-type",
                "credential",
            ]);
            assert_eq!(items(&credentials).len(), 1, "云密钥秘密应保留");
            let relations =
                sandbox.json_data(&["relation", "list", "--doc", doc, "--type", "pairs_with"]);
            let relations = items(&relations);
            assert_eq!(relations.len(), 1, "云密钥应有一条 pairs_with");
            let endpoint_types = [
                relations[0]["from"]["type"].as_str(),
                relations[0]["to"]["type"].as_str(),
            ];
            assert!(endpoint_types.contains(&Some("access_key")));
            assert!(endpoint_types.contains(&Some("credential")));
            let findings = sandbox.json_data(&[
                "finding",
                "list",
                "--doc",
                doc,
                "--type",
                "plaintext_credential",
            ]);
            let findings = items(&findings);
            assert_eq!(findings.len(), 1, "云密钥应只有一条凭据发现");
            assert_eq!(findings[0]["subkind"], "cloud_key");
            assert_eq!(findings[0]["severity"], "high");
        } else {
            // ADO.NET 与 ODBC 由连接串解析器产出连接串父项和口令子项，不走同级键账号绑定。
            let accounts =
                sandbox.json_data(&["mention", "list", "--doc", doc, "--entity-type", "account"]);
            assert!(items(&accounts).is_empty(), "连接串输入没有独立账号提及");
            let connection_strings = sandbox.json_data(&[
                "mention",
                "list",
                "--doc",
                doc,
                "--entity-type",
                "connection_string",
            ]);
            assert_eq!(
                items(&connection_strings).len(),
                1,
                "连接串输入应有一个连接串父项"
            );
            assert!(attribute(&credential, "bind_group").is_none());
            assert!(attribute(&credential, "bind_role").is_none());
            assert!(credential["mention"]["parent"].is_string());
            assert_eq!(
                attribute(&credential, "nested_rel").as_deref(),
                Some("part_of")
            );
        }

        let findings = sandbox.json_data(&[
            "finding",
            "list",
            "--doc",
            doc,
            "--type",
            "plaintext_credential",
        ]);
        let findings = items(&findings);
        assert_eq!(findings.len(), 1, "每份输入应有一条明文凭据发现");
        let detail = sandbox.json_data(&["finding", "show", findings[0]["id"].as_str().unwrap()]);
        assert!(
            !detail["evidence"].as_array().unwrap().is_empty(),
            "发现必须带证据"
        );
    }
}

#[test]
fn ext_008_import_sql_password_starting_with_comment_marker_raises_risk() {
    let sql = "\
CREATE USER apps1 IDENTIFIED BY \"/*Slate#731\";
CREATE USER 'svc_b'@'%' IDENTIFIED BY '/*Cedar#329';
SET PASSWORD FOR 'svc_c'@'%' = '/*Birch#786';
CREATE LOGIN app_d WITH PASSWORD = '/*Flint#683';
/*
CREATE USER apps_old IDENTIFIED BY \"Rowan#114\";
*/
";
    let Some((raws, plaintext)) = import_code_credentials_and_risks("comment-marker.sql", sql)
    else {
        return;
    };
    assert_eq!(
        raws,
        [
            "/*Birch#786",
            "/*Cedar#329",
            "/*Flint#683",
            "/*Slate#731",
            "Rowan#114"
        ],
        "引号内以注释符号开头的值仍是口令，多行注释里自成一行的语句也认"
    );
    assert_eq!(plaintext, 5);
}

#[test]
fn ext_008_import_sql_set_password_hash_is_not_plaintext() {
    let digits = "2DBA98F3D5B3AEEF891F77AA00D20CBF0FCCAB2";
    let hash = format!("*{digits}0");
    let short = format!("*{digits}");
    let long = format!("*{digits}07");
    let not_hex = format!("*{digits}G");
    let sql: String = [&hash, &short, &long, &not_hex]
        .iter()
        .enumerate()
        .map(|(n, value)| format!("SET PASSWORD FOR 'svc_{n}'@'%' = '{value}';\n"))
        .collect();
    let Some((raws, plaintext)) = import_code_credentials_and_risks("set-password.sql", &sql)
    else {
        return;
    };
    let mut expected = [short, long, not_hex];
    expected.sort();
    assert_eq!(raws, expected, "只有 40 位十六进制的值按哈希排除");
    assert_eq!(plaintext, 3);
}

#[test]
fn ext_008_import_sql_national_string_login_password_raises_risk() {
    let sql = "\
CREATE LOGIN app_b WITH PASSWORD = N'Sparrow#284';
-- CREATE LOGIN old_b WITH PASSWORD = N'Heron#552';
";
    let Some((raws, plaintext)) = import_code_credentials_and_risks("national-login.sql", sql)
    else {
        return;
    };
    assert_eq!(raws, ["Sparrow#284"]);
    assert_eq!(plaintext, 1);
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
    sandbox.json_data(&["doc", "reparse", doc, "--invalidate-registered"]);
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
