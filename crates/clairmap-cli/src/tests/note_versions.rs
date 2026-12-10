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
