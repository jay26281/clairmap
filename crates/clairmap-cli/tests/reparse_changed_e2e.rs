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

#[test]
fn acc_413_ext_010_upgrades_markdown_and_notes_from_before_table_reading() {
    use std::io::Write;
    use std::process::Stdio;

    let Some(worker) = worker() else { return };
    let Some(old) = std::env::var_os("CLAIRMAP_TEST_MARKDOWN_BASELINE_EXE") else {
        eprintln!("跳过 Markdown 升级对照：未提供表格改动前的主线程序");
        return;
    };
    let sandbox = Sandbox::with_worker("reparse-markdown-upgrade", &worker);
    let old_run = |args: &[&str], input: Option<&[u8]>| {
        let mut child = Command::new(&old)
            .args(args)
            .args(["--json", "--quiet"])
            .env("CLAIRMAP_KEY_DIR", sandbox.keys())
            .env("CLAIRMAP_DATA_DIR", sandbox.data())
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(body) = input {
            child.stdin.take().unwrap().write_all(body).unwrap();
        }
        let output = child.wait_with_output().unwrap();
        assert!(
            matches!(output.status.code(), Some(0 | 10)),
            "旧程序命令失败：{}",
            args[0]
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["data"].clone()
    };
    old_run(&["init"], None);
    let dictionary = write_file(
        &sandbox.src(),
        "people.toml",
        r#"
format_version = 1
id = "example.markdown-upgrade-people"
name = "虚构人名"
version = "1.0.0"
kind = "keywords"
produces = "person"
[[entries]]
key = "林知遥"
"#
        .as_bytes(),
    );
    old_run(&["dict", "import", &path_arg(&dictionary)], None);
    let import = |name, content: &[u8]| {
        let path = write_file(&sandbox.src(), name, content);
        old_run(&["import", "--no-parse", &path_arg(&path)], None)["items"][0]["document_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let ledger = include_str!("../../../testdata/eval/markdown-tables/ledger.md");
    let table = import("table.md", format!("值班人：林知遥\n\n{ledger}").as_bytes());
    let note = old_run(
        &["note", "add", "--text", "-", "--no-parse"],
        Some("| 账号 | noteoperator |\n| --- | --- |\n| 口令 | Amber!Note92 |\n".as_bytes()),
    )["document_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let fallback = import("fallback.md",
        b"| username | password |\n| --- | --- |\n| operator | [password](https://example.test) |\n");
    let ordinary = import(
        "ordinary.md",
        b"username: stableoperator\npassword: Stable-Amber-87\n",
    );
    let locked = import("locked.pdf", include_bytes!("data/reextract-locked.pdf"));
    old_run(&["pipeline", "run"], None);
    old_run(&["finding", "run"], None);

    let person = old_run(
        &[
            "mention",
            "list",
            "--doc",
            &table,
            "--entity-type",
            "person",
        ],
        None,
    );
    let person = person["items"][0]["id"]
        .as_str()
        .expect("旧读法认出了表外的人名");
    let registered = old_run(&["entity", "create", person], None);
    let registered = registered["canonical_entity_ids"][0].as_str().unwrap();
    let finding = old_run(&["finding", "list", "--doc", &ordinary], None);
    let finding = finding["items"][0]["id"]
        .as_str()
        .expect("普通资料已有风险");
    old_run(&["finding", "decide", finding, "--as", "confirmed"], None);
    assert_eq!(
        old_run(&["doc", "show", &locked], None)["parse"]["task_state"],
        "blocked"
    );

    sandbox.init();
    let list = || sandbox.json_data(&["doc", "reparse-changed"]);
    let listed = list();
    assert_eq!(listed["summary"]["documents"], 2);
    let mut actual: Vec<_> = listed["documents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            assert_eq!(row["reasons"], serde_json::json!(["markdown_tables"]));
            row["document_id"].as_str().unwrap()
        })
        .collect();
    actual.sort_unstable();
    let mut expected = [table.as_str(), note.as_str()];
    expected.sort_unstable();
    assert_eq!(actual, expected);
    assert_eq!(listed["summary"]["with_registered"]["documents"], 1);

    let refused = sandbox
        .run(&["doc", "reparse", &table, "--json"])
        .exits(2)
        .data();
    let held = &refused["registered_loss"]["held"]["items"][0];
    assert_eq!(held["entities"][0]["entity_id"], registered);
    let code = held["confirmation"].as_str().unwrap();
    let reread = sandbox.json_data(&[
        "doc",
        "reparse",
        &table,
        "--registered-confirmation",
        code,
        "--until",
        "all",
    ]);
    assert_eq!(
        reread["registered_loss"]["entities"][0]["entity_id"],
        registered
    );
    assert_eq!(
        reread["registered_loss"]["entities"][0]["impact"],
        "retired"
    );
    assert_eq!(list()["documents"][0]["document_id"], note);
    sandbox.json_data(&["doc", "reparse", &note, "--until", "all"]);
    assert_eq!(list()["documents"], serde_json::json!([]));

    for (document, account, secret) in [
        (&table, "svc_inventory", "Invent!ory6kJ9"),
        (&note, "noteoperator", "Amber!Note92"),
    ] {
        let show = sandbox.json_data(&["doc", "show", document, "--content"]);
        assert_eq!(show["parse"]["generation"], 1);
        assert!(
            show["content"]["blocks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|block| { block["kind"]["type"] == "table_cell" && block["text"] == secret })
        );
        let relations = sandbox.json_data(&["relation", "list", "--doc", document]);
        assert!(
            relations["items"].as_array().unwrap().iter().any(|edge| {
                edge["type"] == "uses_credential"
                    && edge["from"]["label"].as_str().is_some_and(|label| {
                        label == account
                            || label
                                .strip_prefix(account)
                                .is_some_and(|tail| tail.starts_with(" @ "))
                    })
                    && edge["to"]["label"] == secret
            }),
            "账号与口令须在同一表格出处配对"
        );
    }
    for document in [&ordinary, &fallback, &locked] {
        assert_eq!(
            sandbox.json_data(&["doc", "show", document])["parse"]["generation"],
            0
        );
    }
    let kept = sandbox.json_data(&["finding", "show", finding]);
    assert_eq!(kept["finding"]["id"], finding);
    assert_eq!(kept["finding"]["state"], "confirmed");
    let mention = sandbox.json_data(&[
        "mention",
        "list",
        "--doc",
        &table,
        "--entity-type",
        "person",
    ]);
    let next = mention["items"][0]["id"].as_str().unwrap();
    let restored = sandbox.json_data(&["entity", "create", next]);
    assert_ne!(restored["canonical_entity_ids"][0], registered);
}
