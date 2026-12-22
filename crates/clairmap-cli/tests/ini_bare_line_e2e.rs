//! INI 里没有分隔符的行留成正文：用生产 worker 从导入走到图谱与风险发现。

mod common;

use std::path::{Path, PathBuf};

use common::{Sandbox, path_arg, write_file};
use serde_json::Value;

fn production(tag: &str) -> Option<Sandbox> {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE") else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE（生产构建的 worker）");
        return None;
    };
    let sandbox = Sandbox::with_worker(tag, &PathBuf::from(worker));
    sandbox.init();
    Some(sandbox)
}

fn import(sandbox: &Sandbox, path: &Path) -> String {
    let imported = sandbox.json_data(&["import", "--no-ocr", "--until", "graph", &path_arg(path)]);
    imported["items"][0]["document_id"]
        .as_str()
        .expect("文档 ID")
        .to_owned()
}

fn projection(sandbox: &Sandbox, doc: &str) -> Value {
    sandbox.json_data(&["entity", "list", "--doc", doc])["projection"].clone()
}

#[test]
fn grf_001_freeradius_brace_lines_keep_the_graph_and_findings() {
    // REQ: PRS-001
    let Some(sandbox) = production("ini-freeradius") else {
        return;
    };
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/corpus");
    let mut failures = Vec::new();
    for (relative, secrets) in [
        ("education/网络中心/freeradius/clients.conf", 3),
        ("telecom/AAA平台/raddb/clients.conf", 4),
    ] {
        let doc = import(&sandbox, &corpus.join(relative));
        let run = sandbox.json_data(&["finding", "run", "--all"]);
        let parse = sandbox.json_data(&["doc", "show", &doc])["parse"].clone();
        let state = projection(&sandbox, &doc);
        let credentials = sandbox.json_data(&["mention", "list", "--doc", &doc, "--limit", "1000"])
            ["items"]
            .as_array()
            .expect("提及列表")
            .iter()
            .filter(|item| item["type"] == "credential")
            .count();
        // 同一份资料里同值的口令归成一条发现，按证据数逐处核对。
        let findings = sandbox.json_data(&[
            "finding",
            "list",
            "--type",
            "plaintext_credential",
            "--limit",
            "1000",
        ]);
        let mut located = std::collections::BTreeSet::new();
        for item in findings["items"].as_array().expect("发现列表") {
            let detail = sandbox.json_data(&["finding", "show", item["id"].as_str().unwrap()]);
            for evidence in detail["evidence"].as_array().expect("发现证据") {
                let reference = &evidence["reference"];
                if reference["kind"] == "mention" && reference["document_id"] == doc.as_str() {
                    located.insert(reference["mention_id"].as_str().unwrap().to_owned());
                }
            }
        }
        if parse["detected"] != "ini"
            || parse["omitted_blocks"] != 0
            || parse["omitted_bytes"] != 0
            || state["state"] != "current"
            || credentials != secrets
            || located.len() != secrets
        {
            failures.push(format!(
                "{relative}：省略 {} 块，图谱 {state}，口令 {credentials}，有明文口令发现的口令 {}，风险追平 {}",
                parse["omitted_blocks"],
                located.len(),
                run["caught_up"]
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn prs_001_bare_ini_lines_are_visible_searchable_and_published() {
    // REQ: GRF-001
    let Some(sandbox) = production("ini-bare-lines") else {
        return;
    };
    let mut failures = Vec::new();
    for (name, line) in [
        ("chinese.ini", "本段由值班室维护"),
        ("word.ini", "UNASSIGNED"),
        ("close.ini", "}"),
        ("open.ini", "{"),
    ] {
        let input = format!("[db]\nhost = db.example.test\n  {line}\nport = 5432\n");
        let doc = import(
            &sandbox,
            &write_file(&sandbox.src(), name, input.as_bytes()),
        );
        let detail = sandbox.json_data(&["doc", "show", &doc, "--content"]);
        let state = projection(&sandbox, &doc);
        let shown = detail["content"]["blocks"]
            .as_array()
            .expect("正文块")
            .iter()
            .filter(|block| {
                block["kind"]["type"] == "paragraph"
                    && block["text"] == line
                    && block["locator"]["line_start"] == 3
                    && block["locator"]["line_end"] == 3
            })
            .count();
        let hits = sandbox
            .run_stdin(
                &["search", "text", "--stdin", "--doc", &doc, "--json"],
                line.as_bytes(),
            )
            .success()
            .data()["hits"]
            .as_array()
            .expect("检索结果")
            .len();
        let quality = &detail["parse"]["quality"];
        if detail["parse"]["omitted_blocks"] != 0
            || detail["parse"]["omitted_bytes"] != 0
            || !(quality.is_null() || quality.as_array().is_some_and(Vec::is_empty))
            || state["state"] != "current"
            || shown != 1
            || hits != 1
        {
            failures.push(format!(
                "{name}：省略 {} 块，图谱 {state}，正文 {shown} 处，检索 {hits} 处",
                detail["parse"]["omitted_blocks"]
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// 一份资料自己的关系：类型与两端的值，排好序。
fn relations(sandbox: &Sandbox, doc: &str) -> Vec<String> {
    let mut rows: Vec<String> = sandbox
        .json_data(&["relation", "list", "--doc", doc, "--limit", "1000"])["items"]
        .as_array()
        .expect("关系列表")
        .iter()
        .map(|item| {
            format!(
                "{} {} {}",
                item["type"].as_str().unwrap(),
                item["from"]["label"].as_str().unwrap(),
                item["to"]["label"].as_str().unwrap()
            )
        })
        .collect();
    rows.sort();
    rows
}

#[test]
fn grf_001_bare_lines_between_account_and_secret_keep_the_pair() {
    // REQ: PRS-001
    let mut failures = Vec::new();
    for (line, tag) in [
        ("", "none"),
        ("UNASSIGNED\n", "word"),
        ("}\n", "brace"),
        ("本段由值班室维护\n", "chinese"),
    ] {
        // 每种写法各用一个项目目录，两份资料的实体不会互相归并。
        let Some(sandbox) = production(&format!("ini-pair-{tag}")) else {
            return;
        };
        for (name, input, expected) in [
            (
                "pair.ini",
                format!("[db]\nuser = svcuser1\n{line}password = {}\n", secret(1)),
                vec![format!("uses_credential svcuser1 {}", secret(1))],
            ),
            (
                "host.ini",
                format!(
                    "[db]\nhost = 10.20.2.5\n{line}user = svcuser2\n{line}password = {}\n",
                    secret(2)
                ),
                vec![
                    "has_account 10.20.2.5 svcuser2".to_owned(),
                    format!("uses_credential svcuser2 {}", secret(2)),
                ],
            ),
            (
                "root.ini",
                format!("username = svcuser3\n{line}password = {}\n", secret(3)),
                vec![format!("uses_credential svcuser3 {}", secret(3))],
            ),
        ] {
            let doc = import(
                &sandbox,
                &write_file(&sandbox.src(), name, input.as_bytes()),
            );
            let found = relations(&sandbox, &doc);
            if found != expected {
                // 口令是合成的，仍只报条数，避免值进日志。
                failures.push(format!(
                    "{tag}/{name}：应有 {} 条配对，实际 {} 条",
                    expected.len(),
                    found.len()
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// 合成口令：拆开写，免得源码里有像真口令的整串。
fn secret(index: u8) -> String {
    ["Zq", &index.to_string(), "w!Rk7", "mV4s"].concat()
}

#[test]
fn grf_001_truncated_bare_line_still_blocks_the_graph_with_a_reason() {
    // REQ: PRS-001
    let Some(sandbox) = production("ini-bare-truncated") else {
        return;
    };
    let long = "x".repeat(65_537);
    let doc = import(
        &sandbox,
        &write_file(
            &sandbox.src(),
            "long.ini",
            format!("[db]\n{long}\nport = 5432\n").as_bytes(),
        ),
    );
    let parse = sandbox.json_data(&["doc", "show", &doc])["parse"].clone();
    assert_ne!(parse["omitted_bytes"], 0);
    assert_eq!(parse["quality"], serde_json::json!(["truncated"]));
    let state = projection(&sandbox, &doc);
    assert_eq!(state["state"], "failed");
    assert_eq!(state["reason"], "partial_parse");
    let failures = sandbox.json_data(&[
        "pipeline",
        "failures",
        "--segment",
        "graph",
        "--reason",
        "partial_parse",
    ]);
    let items = failures["items"].as_array().expect("失败列表");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["document_id"], doc.as_str());
    assert_eq!(items[0]["reason"], "partial_parse");
}
