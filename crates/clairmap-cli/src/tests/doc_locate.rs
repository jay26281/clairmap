//! `doc locate` 的 CLI / 机器契约与终端转义。

use super::*;

#[test]
fn prv_003_prv_002_locate_note_round_trip_and_keeps_utf8_byte_ranges() {
    let temp = TempDir::new("locate-note");
    let body = "开头\u{1b}[31m中文\u{202e}\n末尾";
    let added = plain(
        &temp,
        &[
            "clairmap",
            "note",
            "add",
            "--no-parse",
            "--text",
            body,
            "--json",
        ],
    );
    assert_eq!(added.code, 0);
    let added = data_of(&added);
    let doc = added["document_id"].as_str().unwrap();
    let note = added["note_id"].as_str().unwrap();
    assert_eq!(plain(&temp, &["clairmap", "search", "index-run"]).code, 0);
    let search = plain(&temp, &["clairmap", "search", "text", "中文", "--json"]);
    assert_eq!(search.code, 0);
    let search = data_of(&search);
    let hit = &search["hits"][0];
    let version = hit["location"]["version_id"].as_str().unwrap();
    let args = [
        "clairmap",
        "doc",
        "locate",
        doc,
        "--note",
        note,
        "--version",
        version,
        "--start",
        "11",
        "--end",
        "17",
    ];
    let visible = plain(&temp, &args);
    assert_eq!(visible.code, 0);
    assert!(visible.stdout.contains("【中文】"));
    assert!(visible.stdout.contains("字节 11..17"));
    assert!(
        visible.stdout.contains("\\x1B")
            && visible.stdout.contains("\\u{202E}")
            && visible.stdout.contains("\\n")
    );
    assert!(!visible.stdout.contains('\u{1b}') && !visible.stdout.contains('\u{202e}'));
    let mut args = args.to_vec();
    args.push("--json");
    let json = plain(&temp, &args);
    assert_eq!(json.code, 0);
    let data = data_of(&json);
    assert_eq!(data["state"], "exact");
    assert_eq!(data["windows"][0]["excerpt"]["text"], body);
    assert_eq!(data["windows"][0]["ranges"][0], hit["match"]);
    assert_eq!(data["location"]["version_id"], version);
    args[9] = "12";
    assert_eq!(plain(&temp, &args).code, 2);
}

#[test]
fn prv_003_locate_provenance_refuses_stale_revisions_and_wrong_document() {
    let temp = TempDir::new("locate-origin");
    let entry = |body| {
        let result = plain(
            &temp,
            &[
                "clairmap",
                "note",
                "add",
                "--no-parse",
                "--text",
                body,
                "--source",
                "夹具来源",
                "--json",
            ],
        );
        assert_eq!(result.code, 0);
        data_of(&result)
    };
    let first = entry("合成一");
    let second = entry("合成二");
    let doc = first["document_id"].as_str().unwrap();
    let origin = first["provenance_id"].as_str().unwrap();
    let args = [
        "clairmap",
        "doc",
        "locate",
        doc,
        "--provenance",
        origin,
        "--field",
        "source",
        "--json",
    ];
    let exact = plain(&temp, &args);
    assert_eq!(exact.code, 0);
    let exact = data_of(&exact);
    let rev = &exact["location"]["provenance_revision"];
    let by = rev["client_id"].as_str().unwrap();
    let hlc = format!("{}:{}", rev["hlc"]["wall_ms"], rev["hlc"]["counter"]);
    let with_rev = |value| {
        let mut args = args.to_vec();
        args.extend([
            "--expect-provenance-hlc",
            value,
            "--expect-provenance-by",
            by,
        ]);
        plain(&temp, &args)
    };
    assert_eq!(data_of(&with_rev(&hlc))["state"], "exact");
    let stale = with_rev("1:0");
    assert_eq!(stale.code, 0);
    assert!(!stale.stdout.contains("夹具来源"));
    assert_eq!(data_of(&stale)["state"], "superseded");
    let mut wrong = args;
    wrong[3] = second["document_id"].as_str().unwrap();
    assert_eq!(plain(&temp, &wrong).code, 3);
}
