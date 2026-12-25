//! 笔记版本命令的 CLI 契约、窗口与终端转义。

use super::*;
use clairmap_contracts::note::{NoteHistory, NoteVersion, NoteVersionState};

#[test]
fn nte_003_arc_006_note_read_cli_roundtrips_typed_metadata_and_original_windows() {
    let temp = TempDir::new("note-versions");
    let body = "甲a🙂b\r\n末行\u{1b}[2J\u{202e}尾";
    let added = clairmap_io(
        &temp,
        &ScriptedConsole::non_interactive(),
        &ScriptedIo::with_stdin(body.as_bytes()),
        &[
            "clairmap",
            "note",
            "add",
            "--text",
            "-",
            "--no-parse",
            "--json",
        ],
    );
    assert_eq!(added.code, 0, "{}", added.stderr);
    let added: NoteAddResult = serde_json::from_value(data_of(&added)).expect("添加契约");
    let note = added.note_id.as_deref().expect("笔记 ID");

    let listed = plain(&temp, &["clairmap", "note", "history", note, "--json"]);
    assert_eq!(listed.code, 0, "{}", listed.stderr);
    assert!(!listed.stdout.contains("末行"));
    let history: NoteHistory = serde_json::from_value(data_of(&listed)).expect("历史契约");
    assert_eq!(history.note_id, note);
    assert_eq!(history.versions.len(), 1);
    assert!(history.next_cursor.is_none());
    let version = &history.versions[0];
    assert_eq!(version.state, NoteVersionState::Current);
    assert_eq!(version.document_id, added.document_id);
    assert_eq!(version.content_sha256.len(), 64);
    let history_text = plain(&temp, &["clairmap", "note", "history", note]);
    assert_eq!(history_text.code, 0, "{}", history_text.stderr);
    assert!(history_text.stdout.contains("当前") && !history_text.stdout.contains("末行"));

    let read = plain(
        &temp,
        &["clairmap", "note", "show", note, "--limit", "6", "--json"],
    );
    assert_eq!(read.code, 0, "{}", read.stderr);
    let first: NoteVersion = serde_json::from_value(data_of(&read)).expect("原文契约");
    assert!(first.version == *version);
    assert_eq!(first.window.text, "甲a");
    assert_eq!(first.window.next_offset, Some(4));

    let read = plain(
        &temp,
        &[
            "clairmap",
            "note",
            "show",
            note,
            "--version",
            &version.version_id,
            "--offset",
            "4",
            "--json",
        ],
    );
    assert_eq!(read.code, 0, "{}", read.stderr);
    let second: NoteVersion = serde_json::from_value(data_of(&read)).expect("原文续页契约");
    assert_eq!(second.window.text, &body[4..]);
    assert_eq!(second.window.end, body.len() as u32);
    assert!(second.window.next_offset.is_none());

    let rendered = plain(&temp, &["clairmap", "note", "show", note]);
    assert_eq!(rendered.code, 0, "{}", rendered.stderr);
    assert!(rendered.stdout.contains("\\x0D\n  末行\\x1B[2J\\u{202E}尾"));
    assert!(!rendered.stdout.contains('\u{1b}') && !rendered.stdout.contains('\u{202e}'));
}

#[test]
fn nte_003_log_004_note_read_rejects_invalid_input_without_echoing_values() {
    let temp = TempDir::new("note-versions-usage");
    let marker = "note-selector-canary-1cd34";
    let full = "01900000-0000-7000-8000-000000000001";
    for command in [
        &["clairmap", "note", "show", marker, "--json"][..],
        &[
            "clairmap",
            "note",
            "show",
            full,
            "--version",
            marker,
            "--json",
        ],
        &[
            "clairmap", "note", "history", full, "--limit", "201", "--json",
        ],
        &[
            "clairmap", "note", "show", full, "--limit", "16385", "--json",
        ],
    ] {
        let bad = plain(&temp, command);
        assert_eq!(bad.code, 2);
        assert_eq!(json_of(&bad)["error"]["code"], "USAGE");
        assert!(!bad.stdout.contains(marker) && !bad.stderr.contains(marker));
    }
}

#[test]
fn nte_003_sec_011_edit_reads_stdin_and_delete_requires_confirmation() {
    let temp = TempDir::new("note-edit-delete");
    let added = plain(
        &temp,
        &[
            "clairmap",
            "note",
            "add",
            "--text",
            "原笔记",
            "--no-parse",
            "--json",
        ],
    );
    let data = data_of(&added);
    let note = data["note_id"].as_str().unwrap();
    let history = plain(&temp, &["clairmap", "note", "history", note, "--json"]);
    let data = data_of(&history);
    let base = data["versions"][0]["version_id"].as_str().unwrap();
    let edited = clairmap_io(
        &temp,
        &ScriptedConsole::non_interactive(),
        &ScriptedIo::with_stdin("替代笔记".as_bytes()),
        &[
            "clairmap",
            "note",
            "edit",
            note,
            "--base-version",
            base,
            "--text",
            "-",
            "--no-parse",
            "--json",
        ],
    );
    assert_eq!(edited.code, 0, "{}", edited.stderr);
    assert_eq!(data_of(&edited)["unchanged"], false);
    assert_eq!(plain(&temp, &["clairmap", "note", "delete", note]).code, 2);
    let declined = clairmap(
        &temp,
        &ScriptedConsole::interactive(&["no"]),
        &["clairmap", "note", "delete", note],
    );
    assert_eq!(declined.code, 5);
    let confirmed = plain(
        &temp,
        &["clairmap", "note", "delete", note, "--yes", "--json"],
    );
    assert_eq!(confirmed.code, 0, "{}", confirmed.stderr);
    assert_eq!(data_of(&confirmed)["versions"], 2);
}

#[test]
fn nte_003_doc_show_lists_shared_note_versions_and_omits_deleted_notes() {
    let temp = TempDir::new("doc-show-notes");
    let body = "笔记共有的内容";
    let run = |command: &[&str]| {
        let out = plain(&temp, command);
        assert_eq!(out.code, 0, "{}", out.stderr);
        out
    };
    let add = || {
        let data = data_of(&run(&[
            "clairmap",
            "note",
            "add",
            "--text",
            body,
            "--no-parse",
            "--json",
        ]));
        let added: NoteAddResult = serde_json::from_value(data).expect("添加契约");
        let note = added.note_id.expect("笔记 ID");
        let history = data_of(&run(&["clairmap", "note", "history", &note, "--json"]));
        let version = history["versions"][0]["version_id"]
            .as_str()
            .expect("版本 ID");
        (added.document_id, note, version.to_owned())
    };

    let (document, first, original) = add();
    // 来源、时间与第几版另测；这里只核对列哪几条。当前版本一定带，出处已撤下的旧版本不带。
    let show = || {
        let mut data = data_of(&run(&[
            "clairmap", "doc", "show", &document, "--mask", "--json",
        ]));
        let notes = data.get_mut("notes").and_then(Value::as_array_mut);
        for note in notes.into_iter().flatten() {
            let current = note["state"] == "current";
            let origin = note.as_object_mut().expect("笔记").remove("origin");
            assert_eq!(origin.is_some(), current);
        }
        data
    };
    assert_eq!(
        show()["notes"],
        serde_json::json!([{ "note_id": first, "version_id": original, "state": "current" }]),
    );
    let shown = run(&["clairmap", "doc", "show", &document, "--mask"]);
    assert!(
        shown
            .stdout
            .contains(&format!("笔记 {first}，版本 {original}（当前）"))
    );

    let (shared, second, second_version) = add();
    assert_eq!(shared, document);
    assert_ne!(first, second);
    let second_entry = serde_json::json!({
        "note_id": second, "version_id": second_version, "state": "current"
    });
    let expect = |mut entries: Vec<Value>| {
        entries.sort_by(|a, b| {
            (a["note_id"].as_str(), a["version_id"].as_str())
                .cmp(&(b["note_id"].as_str(), b["version_id"].as_str()))
        });
        assert_eq!(show()["notes"], Value::Array(entries));
    };
    expect(vec![
        serde_json::json!({ "note_id": first, "version_id": original, "state": "current" }),
        second_entry.clone(),
    ]);

    let edit = |base: &str, text: &str| {
        data_of(&run(&[
            "clairmap",
            "note",
            "edit",
            &first,
            "--base-version",
            base,
            "--text",
            text,
            "--no-parse",
            "--json",
        ]))
    };
    let edited = edit(&original, "编辑后的独立内容");
    assert_ne!(edited["document_id"], document);
    let historical = serde_json::json!({
        "note_id": first, "version_id": original, "state": "superseded"
    });
    expect(vec![historical.clone(), second_entry.clone()]);
    let returned = edit(edited["current_version_id"].as_str().unwrap(), body);
    assert_eq!(returned["document_id"], document);
    expect(vec![
        historical,
        second_entry.clone(),
        serde_json::json!({
            "note_id": first, "version_id": returned["current_version_id"], "state": "current"
        }),
    ]);

    let delete = |note: &str| run(&["clairmap", "note", "delete", note, "--yes", "--json"]);
    delete(&first);
    expect(vec![second_entry]);

    // 文件内容与笔记相同。删除最后一条笔记后，文件出处仍使这份文档可见。
    let path = temp.0.join("shared.txt");
    write_file(&path, body);
    run(&[
        "clairmap",
        "import",
        path.to_str().expect("路径"),
        "--no-parse",
        "--json",
    ]);
    delete(&second);
    assert!(show().get("notes").is_none());
}

// 试用反馈 #356、#365：正文相同的几条在命令行里也分得清，编辑、删除的回执写明是哪一条；遮挡时来源照样盖住。
#[test]
fn nte_003_sec_012_same_body_notes_print_their_own_origin() {
    let temp = TempDir::new("note-origins");
    let run = |command: &[&str]| {
        let out = plain(&temp, command);
        assert_eq!(out.code, 0, "{}", out.stderr);
        out
    };
    let add = |source: &str| {
        data_of(&run(&[
            "clairmap",
            "note",
            "add",
            "--text",
            "同样的交接正文",
            "--source",
            source,
            "--no-parse",
            "--json",
        ]))
    };
    let early = add("早班 password=Zq7!交接");
    let night = add("夜班交接");
    let document = early["document_id"].as_str().expect("资料");
    let note = night["note_id"].as_str().expect("笔记");
    let shown = run(&["clairmap", "doc", "show", document]).stdout;
    for source in ["早班 password=Zq7!交接", "夜班交接"] {
        assert!(shown.contains(&format!("来源 {source}，记于 ")), "{shown}");
    }
    assert_eq!(
        shown.matches("（UTC），第 1 版（共 1 版）").count(),
        2,
        "{shown}"
    );
    let masked = run(&["clairmap", "doc", "show", document, "--mask"]);
    assert!(!masked.stdout.contains("Zq7!"), "{}", masked.stdout);

    let history = data_of(&run(&["clairmap", "note", "history", note, "--json"]));
    let base = history["versions"][0]["version_id"].as_str().expect("版本");
    let edited = run(&[
        "clairmap",
        "note",
        "edit",
        note,
        "--base-version",
        base,
        "--text",
        "夜班改过的正文",
        "--no-parse",
    ]);
    assert!(
        edited.stdout.contains("来源 夜班交接，记于 "),
        "{}",
        edited.stdout
    );
    assert!(
        edited.stdout.contains("第 2 版（共 2 版）"),
        "{}",
        edited.stdout
    );
    let third = add("中班交接");
    let early_note = early["note_id"].as_str().expect("笔记");
    run(&["clairmap", "note", "delete", early_note, "--yes"]);
    // 来源与时间出自同一条（#369）：早班那条删了，来源换成后记的，时间也跟着换。
    let detail = data_of(&run(&["clairmap", "doc", "show", document, "--json"]));
    let time = detail["document"]["first_imported_at"]
        .as_str()
        .expect("时间");
    assert_eq!(detail["document"]["first_batch_id"], third["batch_id"]);
    let shown = run(&["clairmap", "doc", "show", document]).stdout;
    assert!(shown.contains("首次来源：中班交接\n"), "{shown}");
    assert!(
        shown.contains(&format!("首次来源的时间：{time}（UTC）")),
        "{shown}"
    );
    let deleted = run(&["clairmap", "note", "delete", note, "--yes"]);
    assert!(
        deleted.stdout.contains("来源 夜班交接，记于 "),
        "{}",
        deleted.stdout
    );
}
