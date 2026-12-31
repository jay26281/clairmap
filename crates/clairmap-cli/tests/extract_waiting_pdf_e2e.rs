mod common;

use common::{Sandbox, path_arg, write_file};
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PDF: &[u8] = include_bytes!("data/reextract-locked.pdf");
const PASSWORD: &[u8] = b"fixture-reader-passphrase\n";

fn worker() -> Option<PathBuf> {
    let worker = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE").map(PathBuf::from);
    if worker.is_none() {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
    }
    worker
}

fn import_locked(sandbox: &Sandbox) -> String {
    sandbox.init();
    let pdf = write_file(&sandbox.src(), "locked.pdf", PDF);
    sandbox
        .run(&["import", "--no-ocr", &path_arg(&pdf), "--json"])
        .data()["items"][0]["document_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn add_password(sandbox: &Sandbox, until: &str) {
    sandbox
        .run_stdin(
            &["password", "add", "--stdin", "--until", until, "--json"],
            PASSWORD,
        )
        .success();
}

fn wait_again(sandbox: &Sandbox, document: &str) {
    sandbox.json_data(&["password", "remove", "--all"]);
    let outcome = sandbox.run(&["doc", "reparse", document, "--json"]);
    assert!(matches!(outcome.code, 0 | 10));
    let detail = sandbox.json_data(&["doc", "show", document]);
    assert_eq!(detail["parse"]["task_state"], "blocked");
}

fn mention_count(sandbox: &Sandbox, document: &str) -> usize {
    sandbox.json_data(&["mention", "list", "--doc", document])["items"]
        .as_array()
        .unwrap()
        .len()
}

fn assert_index_reads(sandbox: &Sandbox, document: &str, generation: u64) {
    let result = sandbox.json_data(&["search", "text", "laboperator", "--doc", document]);
    assert!(
        result["hits"].as_array().unwrap().iter().any(|hit| {
            hit["document_id"] == document
                && hit["kind"] == "body"
                && hit["location"]["type"] == "block"
                && hit["location"]["generation"] == generation
        }),
        "全文检索须保留成功代的正文与定位"
    );
    let mentions = sandbox.json_data(&["mention", "list", "--doc", document]);
    assert!(
        mentions["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["raw"] == "laboperator")
    );
}

fn active_risks(sandbox: &Sandbox, document: &str) -> Vec<String> {
    let data = sandbox.json_data(&["finding", "list", "--doc", document]);
    let mut ids: Vec<_> = data["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["state"] != "gone")
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort_unstable();
    ids
}

fn extract_and_assert_graph(sandbox: &Sandbox, flags: &[&str]) {
    let mut args = vec!["extract", "run", "--json"];
    args.extend_from_slice(flags);
    let output = sandbox.run(&args).success().envelope();
    assert_eq!(output["data"]["done"], 1);
    let graph = output["advice"]
        .as_array()
        .unwrap()
        .iter()
        .find(|notice| notice["code"] == "graph.projection_updated")
        .expect("重抽必须实际发布图谱");
    assert_eq!(graph["params"]["published"], 1);
    assert_eq!(graph["params"]["failed"], 0);
}

fn assert_risks_published(sandbox: &Sandbox, document: &str) {
    let run = sandbox.json_data(&["pipeline", "run"]);
    let segments = run["segments"].as_array().unwrap();
    for name in ["graph", "risk"] {
        let segment = segments.iter().find(|row| row["segment"] == name).unwrap();
        assert_eq!(segment["failed"], 0, "{name}");
        if name == "risk" {
            assert!(
                segment["processed"].as_u64().unwrap() > 0,
                "风险必须处理本次发布"
            );
        }
    }
    assert!(run.get("reextract").is_none());
    assert_eq!(mention_count(sandbox, document), 14);
    assert_eq!(active_risks(sandbox, document).len(), 3);
}

#[test]
fn ext_010_grf_001_waiting_pdf_reextract_publishes_the_last_successful_read() {
    let Some(worker) = worker() else { return };
    let sandbox = Sandbox::with_worker("reextract-waiting-pdf", &worker);
    let document = import_locked(&sandbox);
    assert_eq!(sandbox.json_data(&["extract", "run", "--all"])["done"], 0);
    assert_eq!(
        sandbox.json_data(&["extract", "status"])["documents_stale"],
        0
    );

    add_password(&sandbox, "index");
    sandbox.json_data(&["finding", "run"]);
    assert_eq!(mention_count(&sandbox, &document), 14);
    let risks = active_risks(&sandbox, &document);
    assert_eq!(risks.len(), 3);
    let first = sandbox.json_data(&["doc", "show", &document])["parse"]["generation"]
        .as_u64()
        .unwrap();
    wait_again(&sandbox, &document);
    assert_eq!(mention_count(&sandbox, &document), 14);
    sandbox.json_data(&["rule", "disable", "clairmap.system/sys.person-before-email"]);
    assert_eq!(
        sandbox.json_data(&["extract", "status"])["documents_stale"],
        1
    );
    extract_and_assert_graph(&sandbox, &["--stale"]);
    assert_risks_published(&sandbox, &document);
    assert_eq!(active_risks(&sandbox, &document), risks);
    assert_index_reads(&sandbox, &document, first);

    add_password(&sandbox, "parse");
    extract_and_assert_graph(&sandbox, &[]);
    assert_risks_published(&sandbox, &document);
    let detail = sandbox.json_data(&["doc", "show", &document]);
    let latest = detail["parse"]["generation"].as_u64().unwrap();
    assert!(latest > first);
    assert_index_reads(&sandbox, &document, latest);
    assert_eq!(detail["parse"]["task_state"], "done");
    assert_eq!(detail["extraction"]["state"], "done");
    assert_eq!(sandbox.json_data(&["extract", "run"])["done"], 0);
}

fn old_run(sandbox: &Sandbox, old: &Path, args: &[&str], password: Option<&[u8]>) -> Value {
    let mut child = Command::new(old)
        .args(args)
        .args(["--json", "--quiet"])
        .env("CLAIRMAP_KEY_DIR", sandbox.keys())
        .env("CLAIRMAP_DATA_DIR", sandbox.data())
        .stdin(if password.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("运行旧程序");
    if let Some(password) = password {
        child.stdin.take().unwrap().write_all(password).unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success() || output.status.code() == Some(10),
        "旧程序命令失败：{}",
        args[0]
    );
    let reply: Value = serde_json::from_slice(&output.stdout).expect("旧程序的 JSON 输出");
    reply["data"].clone()
}

#[test]
fn ext_010_grf_001_upgrade_recovers_a_pdf_the_old_program_extracted_while_locked() {
    let Some(worker) = worker() else { return };
    let Some(old) = std::env::var_os("CLAIRMAP_TEST_WAITING_BASELINE_EXE")
        .or_else(|| std::env::var_os("CLAIRMAP_TEST_BASELINE_EXE"))
        .map(PathBuf::from)
    else {
        eprintln!("跳过旧程序抽空对照：未提供基线程序");
        return;
    };
    let sandbox = Sandbox::with_worker("upgrade-reextract-waiting", &worker);
    let pdf = write_file(&sandbox.src(), "locked.pdf", PDF);
    let run = |args: &[&str]| old_run(&sandbox, &old, args, None);
    run(&["init"]);
    let imported = run(&["import", "--no-ocr", &path_arg(&pdf)]);
    let document = imported["items"][0]["document_id"].as_str().unwrap();
    old_run(
        &sandbox,
        &old,
        &["password", "add", "--stdin"],
        Some(PASSWORD),
    );
    run(&["pipeline", "run"]);
    run(&["finding", "run"]);
    let successful = run(&["doc", "show", document])["parse"]["generation"]
        .as_u64()
        .unwrap();
    assert!(
        run(&["mention", "list", "--doc", document])["items"]
            .as_array()
            .unwrap()
            .len()
            >= 14
    );
    run(&["password", "remove", "--all"]);
    run(&["doc", "reparse", document]);
    run(&["extract", "run", "--doc", document]);
    assert_eq!(
        run(&["mention", "list", "--doc", document])["items"],
        serde_json::json!([])
    );
    assert_eq!(
        run(&["extract", "status"])["documents_stale"],
        0,
        "旧版指纹仍然有效"
    );

    sandbox.init();
    assert_eq!(
        sandbox.json_data(&["extract", "status"])["documents_stale"],
        1
    );
    let status = sandbox.json_data(&["pipeline", "status"]);
    assert_eq!(status["reextract"]["parse_generation_changed"], 1);
    extract_and_assert_graph(&sandbox, &["--stale"]);
    assert_risks_published(&sandbox, document);
    assert_index_reads(&sandbox, document, successful);
    assert_eq!(
        sandbox.json_data(&["extract", "status"])["documents_stale"],
        0
    );
}
