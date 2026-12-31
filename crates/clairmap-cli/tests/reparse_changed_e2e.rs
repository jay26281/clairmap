mod common;

use common::{Sandbox, path_arg, write_file};

#[test]
fn acc_413_reparse_changed_preview_and_status_use_the_cli_registry() {
    let sandbox = Sandbox::new("reparse-changed");
    sandbox.init();
    let preview = sandbox.json_data(&[
        "doc",
        "reparse-changed",
        "--preview",
        "--offset",
        "1",
        "--limit",
        "2",
    ]);
    assert_eq!(preview["summary"]["without_registered"]["documents"], 0);
    assert_eq!(preview["summary"]["with_registered"]["documents"], 0);
    assert_eq!(preview["offset"], 1);
    assert_eq!(preview["limit"], 2);
    assert_eq!(preview["documents"], serde_json::json!([]));
    let status = sandbox.json_data(&["pipeline", "status"]);
    assert!(status.get("reparse_changed").is_none());
}

// REQ: EXT-010, PRS-009
#[test]
fn ext_010_reextract_uses_the_last_successful_encrypted_pdf_generation() {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE") else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
        return;
    };
    let sandbox = Sandbox::with_worker("reextract-locked-pdf", std::path::Path::new(&worker));
    sandbox.init();
    let pdf = write_file(
        &sandbox.src(),
        "locked.pdf",
        include_bytes!("data/reextract-locked.pdf"),
    );
    let imported = sandbox
        .run(&["import", "--no-ocr", &path_arg(&pdf), "--json"])
        .data();
    let doc = imported["items"][0]["document_id"].as_str().unwrap();
    let preview = sandbox.json_data(&["doc", "reparse-changed", "--preview"]);
    assert_eq!(preview["documents"], serde_json::json!([]));
    let status = sandbox.json_data(&["extract", "status"]);
    assert_eq!(status["documents_stale"], 0);
    let add_password = || {
        sandbox.run_stdin(
            &["password", "add", "--stdin", "--json"],
            b"fixture-reader-passphrase\n",
        );
        sandbox.json_data(&["pipeline", "run"]);
    };
    let ips = || {
        let list = sandbox.json_data(&["mention", "list", "--doc", doc, "--entity-type", "ip"]);
        list["items"].as_array().unwrap().len()
    };
    add_password();
    assert_eq!(ips(), 14);
    let first = sandbox.json_data(&["doc", "show", doc]);
    sandbox.json_data(&["password", "remove", "--all"]);
    sandbox.run(&["doc", "reparse", doc, "--json"]);
    assert_eq!(
        sandbox.json_data(&["doc", "show", doc])["parse"]["task_state"],
        "blocked"
    );
    assert_eq!(ips(), 14);
    sandbox.json_data(&["rule", "disable", "clairmap.system/sys.person-before-email"]);
    assert_eq!(
        sandbox.json_data(&["extract", "status"])["documents_stale"],
        1
    );
    sandbox.json_data(&["extract", "run", "--stale"]);
    assert_eq!(ips(), 14);
    let run = sandbox.json_data(&["pipeline", "run"]);
    assert!(run.get("reextract").is_none(), "重抽后还报过期");
    let graph = run["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["segment"] == "graph")
        .unwrap();
    assert_eq!(graph["state"], "idle", "重抽后图谱没有追平");
    assert_eq!(
        sandbox.json_data(&["extract", "status"])["documents_stale"],
        0
    );
    sandbox
        .run_stdin(
            &["password", "add", "--stdin", "--until", "parse", "--json"],
            b"fixture-reader-passphrase\n",
        )
        .success();
    let extracted = sandbox.json_data(&["extract", "run"]);
    assert_eq!(extracted["done"], 1);
    sandbox.json_data(&["pipeline", "run"]);
    assert_eq!(ips(), 14);
    let show = sandbox.json_data(&["doc", "show", doc]);
    assert_eq!(show["parse"]["task_state"], "done");
    assert!(show["parse"]["generation"].as_u64() > first["parse"]["generation"].as_u64());
    assert_eq!(show["extraction"]["state"], "done");
}
