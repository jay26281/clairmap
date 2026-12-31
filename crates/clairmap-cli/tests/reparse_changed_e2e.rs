mod common;

use common::{Sandbox, path_arg, write_file};
use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;

#[test]
fn acc_413_reparse_changed_list_and_status_use_the_cli_registry() {
    let sandbox = Sandbox::new("reparse-changed");
    sandbox.init();
    let preview = sandbox.json_data(&[
        "doc",
        "reparse-changed",
        "--after",
        "doc_00000000000000000000000000000001",
        "--limit",
        "2",
    ]);
    assert_eq!(preview["summary"]["documents"], 0);
    assert_eq!(preview["summary"]["with_registered"]["documents"], 0);
    assert!(preview.get("next_cursor").is_none());
    assert_eq!(preview["limit"], 2);
    assert_eq!(preview["documents"], serde_json::json!([]));
    let status = sandbox.json_data(&["pipeline", "status"]);
    assert!(status.get("reparse_changed").is_none());
    sandbox
        .run(&["doc", "reparse-changed", "--after", "doc_1"])
        .exits(2);
}

fn worker() -> Option<PathBuf> {
    let worker = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE").map(PathBuf::from);
    if worker.is_none() {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
    }
    worker
}

const RDP: &str = "full address:s:192.0.2.1\r\nPassword 51:B:01000000\r\n";

#[test]
fn acc_413_rdp_imported_with_the_updated_reader_is_not_listed() {
    let Some(worker) = worker() else { return };
    let sandbox = Sandbox::with_worker("rdp-new-reader", &worker);
    sandbox.init();
    let path = write_file(&sandbox.src(), "new.rdp", RDP.as_bytes());
    let imported = sandbox.json_data(&["import", "--until", "parse", &path_arg(&path)]);
    let doc = imported["items"][0]["document_id"].as_str().unwrap();
    let show = sandbox.json_data(&["doc", "show", doc, "--content"]);
    assert_eq!(show["parse"]["task_state"], "done");
    assert!(
        show.to_string()
            .contains("rdp.Password 51.encryption_state")
    );
    let list = sandbox.json_data(&["doc", "reparse-changed"]);
    assert_eq!(list["documents"], serde_json::json!([]));
}

#[test]
fn acc_413_reparse_page_continues_after_the_previous_boundary_is_reparsed() {
    let Some(worker) = worker() else { return };
    let Some(old) = std::env::var_os("CLAIRMAP_TEST_BASELINE_EXE") else {
        eprintln!("跳过真实旧项目翻页对照：未提供基线程序");
        return;
    };
    let sandbox = Sandbox::with_worker("reparse-page-after-reading", &worker);
    let old_run = |args: &[&str]| {
        let output = Command::new(&old)
            .args(args)
            .args(["--json", "--quiet"])
            .env("CLAIRMAP_KEY_DIR", sandbox.keys())
            .env("CLAIRMAP_DATA_DIR", sandbox.data())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "旧程序失败：{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    old_run(&["init"]);
    for at in 0..3 {
        let body = format!("{RDP}username:s:fictional-{at}\r\n");
        let path = write_file(&sandbox.src(), &format!("old-{at}.rdp"), body.as_bytes());
        old_run(&["import", &path_arg(&path)]);
    }
    sandbox.init();

    let list = sandbox.json_data(&["doc", "reparse-changed"]);
    assert_eq!(list["summary"]["documents"], 3);
    let first = sandbox.json_data(&["doc", "reparse-changed", "--limit", "1"]);
    let cursor = first["next_cursor"].as_str().unwrap();
    assert_eq!(first["documents"][0]["document_id"], cursor);
    let read = |document: &str| sandbox.json_data(&["doc", "show", document]);
    assert_eq!(read(cursor)["parse"]["generation"], 0);

    sandbox.json_data(&["doc", "reparse", cursor, "--until", "none"]);
    sandbox.json_data(&["pipeline", "run"]);
    let done = read(cursor);
    assert_eq!(done["parse"]["generation"], 1);
    assert_eq!(done["parse"]["task_state"], "done");
    let second = sandbox.json_data(&["doc", "reparse-changed", "--limit", "1", "--after", cursor]);
    assert_eq!(second["summary"]["documents"], 2);
    assert_eq!(
        second["documents"][0]["document_id"],
        list["documents"][1]["document_id"]
    );
    let next = second["next_cursor"].as_str().unwrap();
    let third = sandbox.json_data(&["doc", "reparse-changed", "--limit", "1", "--after", next]);
    assert_eq!(
        third["documents"][0]["document_id"],
        list["documents"][2]["document_id"]
    );
    assert!(third.get("next_cursor").is_none());
}
