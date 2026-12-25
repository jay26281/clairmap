//! 注销过的资料再交一次：资料会重新登记，回执要写明，不能和真的只是重复的混在一起（ING-004、ING-005、NTE-002）。

mod common;

use std::path::Path;

use common::{Sandbox, path_arg, write_file};
use serde_json::Value;

const TEXT: &str = "测试样本·虚拟数据：设备甲的说明。\n";

/// 登记一份资料的两种办法。
#[derive(Clone, Copy, Debug, PartialEq)]
enum First {
    File,
    Note,
}

fn count(data: &Value, key: &str) -> u64 {
    data["counts"][key].as_u64().unwrap_or(0)
}

/// 命令行那一行里某一项的数（“重复 1”）；没有这一项是 `None`。
fn shown(line: &str, label: &str) -> Option<u64> {
    let rest = &line[line.find(&format!("{label} "))? + label.len() + 1..];
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// 核对一行份数：几项加起来等于看过的，且与 `--json` 一致。
#[track_caller]
fn assert_line(line: &str, data: &Value) {
    let restored = count(data, "restored");
    assert_eq!(
        shown(line, "重新登记"),
        (restored > 0).then_some(restored),
        "{line}"
    );
    assert_eq!(
        shown(line, "重复"),
        Some(count(data, "duplicate") - restored),
        "{line}"
    );
    let sum: u64 = ["新增", "重新登记", "重复", "跳过", "失败"]
        .iter()
        .filter_map(|label| shown(line, label))
        .sum();
    assert_eq!(sum, count(data, "files_seen"), "{line}");
    // `restored` 是 `duplicate` 的一部分，按 JSON 加总时不再加一次。
    let json: u64 = ["imported", "duplicate", "skipped", "failed"]
        .iter()
        .map(|key| count(data, key))
        .sum();
    assert_eq!(json, count(data, "files_seen"));
}

/// 批次在 `batch show` 与 `batch list` 里的两种输出都与回执一致。
#[track_caller]
fn assert_batch(sandbox: &Sandbox, receipt: &Value) -> String {
    let id = receipt["batch"]["batch_id"].as_str().expect("批次 ID");
    let shown = sandbox.json_data(&["batch", "show", id]);
    assert_eq!(shown["counts"], receipt["counts"]);
    let text = sandbox.run(&["batch", "show", id]).success().stdout;
    assert_line(text.lines().next().expect("摘要行"), receipt);
    let list = sandbox.run(&["batch", "list"]).success().stdout;
    let line = list.lines().find(|line| line.contains(id)).expect("这一批");
    assert_line(line, receipt);
    text
}

fn import(sandbox: &Sandbox, root: &Path, extra: &[&str]) -> Value {
    let mut options = vec!["--no-parse"];
    options.extend_from_slice(extra);
    sandbox.import_ok(&[root], &options)
}

fn add_note(sandbox: &Sandbox, policy: &str) -> Value {
    let args = ["note", "add", "--text", "-", "--no-parse", "--json"];
    sandbox
        .run_stdin(
            &[&args[..], &["--on-duplicate", policy]].concat(),
            TEXT.as_bytes(),
        )
        .success()
        .data()
}

/// 先登记（文件或随手记），要不要注销，再交同内容的文件。返回第二次的回执。
fn again(first: First, delete: bool, labels: &[&str], policy: &[&str]) -> (Sandbox, Value) {
    let sandbox = Sandbox::new("restored");
    let file = write_file(&sandbox.src(), "a.txt", TEXT.as_bytes());
    let id = |data: &Value, key: &str| data[key].as_str().expect("ID").to_owned();
    match first {
        First::File => {
            let document = id(&import(&sandbox, &file, labels)["items"][0], "document_id");
            if delete {
                sandbox.json_data(&["doc", "delete", &document, "--yes"]);
            }
        }
        First::Note => {
            let note = add_note(&sandbox, "append");
            if delete {
                sandbox.json_data(&["note", "delete", &id(&note, "note_id"), "--yes"]);
            }
        }
    }
    let mut options = labels.to_vec();
    options.extend_from_slice(policy);
    let receipt = import(&sandbox, &file, &options);
    (sandbox, receipt)
}

// REQ: ING-004、ING-005
#[test]
fn ing_005_a_deleted_document_imported_again_is_reported_as_registered_again() {
    let policies: [&[&str]; 3] = [
        &[],
        &["--on-duplicate", "append"],
        &["--on-duplicate", "remind"],
    ];
    for policy in policies {
        for labels in [&[][..], &["--category", "network_assets", "--tag", "对照"]] {
            for (first, delete) in [
                (First::File, true),
                (First::File, false),
                (First::Note, true),
            ] {
                let case = format!("{first:?} {delete} {labels:?} {policy:?}");
                let (sandbox, receipt) = again(first, delete, labels, policy);
                assert_eq!(count(&receipt, "imported"), 0, "{case}");
                assert_eq!(count(&receipt, "duplicate"), 1, "{case}");
                assert_eq!(count(&receipt, "restored"), u64::from(delete), "{case}");
                assert_eq!(receipt["items"][0]["status"], "duplicate", "{case}");
                // 没有重新登记的，这几个字段不出现。
                assert_eq!(
                    receipt["items"][0].get("restored"),
                    delete.then_some(&Value::Bool(true)),
                    "{case}"
                );
                assert_eq!(receipt["counts"].get("restored").is_some(), delete);
                assert!(receipt["counts"].get("restored_unknown").is_none());

                let text = assert_batch(&sandbox, &receipt);
                assert_eq!(text.contains("重新登记（列出 1 项）"), delete, "{text}");
                assert_eq!(text.contains("\n重复（列出 1 项）"), !delete, "{text}");
                assert_eq!(text.contains("当时重新登记了"), delete, "{text}");
                assert!(!text.contains("现在又能查到"), "{text}");
                let listed = sandbox.json_data(&[
                    "doc",
                    "list",
                    "--batch",
                    receipt["batch"]["batch_id"].as_str().expect("批次 ID"),
                ]);
                let registered = delete || !policy.contains(&"remind");
                assert_eq!(listed["page"]["total"], u64::from(registered), "{case}");
            }
        }
    }
}

// REQ: ING-004
#[test]
fn ing_004_a_mixed_batch_adds_up_and_marks_each_restored_item() {
    for policy in ["append", "remind"] {
        let sandbox = Sandbox::new("restored-mixed");
        let src = sandbox.src();
        write_file(&src, "a.txt", b"kept\n");
        let gone = write_file(&src, "b.txt", TEXT.as_bytes());
        import(&sandbox, &src, &[]);
        let document = import(&sandbox, &gone, &[])["items"][0]["document_id"]
            .as_str()
            .expect("文档 ID")
            .to_owned();
        sandbox.json_data(&["doc", "delete", &document, "--yes"]);

        // 同一份注销过的内容在这一批里出现两次：第一次重新登记，第二次就是重复。
        write_file(&src, "c.txt", TEXT.as_bytes());
        write_file(&src, "d.txt", b"new\n");
        let receipt = import(&sandbox, &src, &["--on-duplicate", policy]);
        let expected = [
            ("files_seen", 4),
            ("imported", 1),
            ("duplicate", 3),
            ("restored", 1),
        ];
        for (key, value) in expected {
            assert_eq!(count(&receipt, key), value, "{policy} {key}");
        }
        let marked: Vec<&str> = receipt["items"]
            .as_array()
            .expect("条目")
            .iter()
            .filter(|item| item["restored"] == true)
            .map(|item| item["document_id"].as_str().expect("文档 ID"))
            .collect();
        assert_eq!(marked, [document.as_str()], "{policy}");
        assert_batch(&sandbox, &receipt);

        let rerun = sandbox
            .run(&["import", &path_arg(&src), "--recursive", "--no-parse"])
            .success();
        assert!(!rerun.combined().contains("重新登记"), "再交一次就只是重复");
    }
}

// REQ: ING-005、PLT-018
#[test]
fn plt_018_the_next_steps_lead_to_the_registered_again_documents() {
    let (sandbox, _) = again(First::File, false, &[], &[]);
    let file = path_arg(&sandbox.src().join("a.txt"));
    let args = ["import", &file, "--no-parse", "--on-duplicate", "remind"];
    let plain = sandbox.run(&args).success().combined();
    assert!(!plain.contains("doc list --batch"), "{plain}");
    let documents = sandbox.json_data(&["doc", "list"]);
    let document = documents["documents"][0]["document_id"]
        .as_str()
        .expect("文档");
    sandbox.json_data(&["doc", "delete", document, "--yes"]);
    let text = sandbox.run(&args).success().combined();
    for part in [
        "现在又能查到",
        "clairmap finding list",
        "doc list --batch",
        "查看重新登记的资料",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }
}

// REQ: NTE-002
#[test]
fn nte_002_a_note_with_deleted_content_says_it_was_registered_again() {
    for policy in ["append", "remind"] {
        let (sandbox, receipt) = again(First::File, false, &[], &[]);
        let document = receipt["items"][0]["document_id"].as_str().expect("文档");
        sandbox.json_data(&["doc", "delete", document, "--yes"]);
        // 先由注销的文件恢复，再由注销的随手记恢复。
        for round in 0..2 {
            let note = add_note(&sandbox, policy);
            assert_eq!(note["restored"], true, "{policy} {round}");
            assert_eq!(note["created_note"], true);
            assert_eq!(note["created_document"], false);
            assert_eq!(note["document_id"], document);
            let batch = note["batch_id"].as_str().expect("批次");
            let shown = sandbox.json_data(&["batch", "show", batch]);
            assert_eq!(count(&shown, "restored"), 1);
            assert_eq!(shown["items"][0]["restored"], true);
            let note = note["note_id"].as_str().expect("笔记");
            sandbox.json_data(&["note", "delete", note, "--yes"]);
        }
        let text = sandbox
            .run_stdin(
                &[
                    "note",
                    "add",
                    "--text",
                    "-",
                    "--no-parse",
                    "--on-duplicate",
                    policy,
                ],
                TEXT.as_bytes(),
            )
            .success();
        assert!(text.stdout.contains("已重新登记"), "{}", text.stdout);
        assert!(
            add_note(&sandbox, policy).get("restored").is_none(),
            "再记一次不是"
        );
    }
}

// REQ: ING-005
#[test]
fn ing_005_import_help_says_deleted_content_is_registered_again() {
    let sandbox = Sandbox::new("restored-help");
    for command in [&["import", "--help"][..], &["note", "add", "--help"]] {
        let help = sandbox.run(command).success().stdout;
        assert!(help.contains("以前注销过的内容"), "{help}");
    }
}
