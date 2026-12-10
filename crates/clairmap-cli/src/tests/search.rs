//! 检索的 CLI 接线、使用契约与敏感输入回归。

use super::*;

#[test]
fn sch_001_arc_006_arc_007_search_cli_argv_and_stdin_use_one_contract() {
    let temp = TempDir::new("search-cli");
    let added = plain(
        &temp,
        &[
            "clairmap",
            "note",
            "add",
            "--text",
            "测试文档 A.B",
            "--no-parse",
        ],
    );
    assert_eq!(added.code, 0);
    let run = plain(&temp, &["clairmap", "search", "index-run", "--json"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(data_of(&run)["remaining"], 0);
    let argv = plain(&temp, &["clairmap", "search", "text", "试文", "--json"]);
    assert_eq!(argv.code, 0, "{}", argv.stderr);
    let parsed: clairmap_contracts::search::SearchText =
        serde_json::from_value(data_of(&argv)).unwrap();
    assert_eq!(parsed.hits.len(), 1);
    let stdin = ScriptedIo::with_stdin("试文\r\n不读取第二行".as_bytes());
    let masked = clairmap_io(
        &temp,
        &ScriptedConsole::interactive(&[]),
        &stdin,
        &["clairmap", "search", "text", "--stdin", "--mask", "--json"],
    );
    assert_eq!(masked.code, 0);
    let data = data_of(&masked);
    assert_eq!(data["hits"][0]["document_id"], parsed.hits[0].document_id);
    assert!(data["hits"][0].get("match").is_none());
    assert!(!masked.stdout.contains("试文"));
    let render = plain(&temp, &["clairmap", "search", "text", "试文"]);
    assert_eq!(render.code, 0);
    assert!(render.stdout.contains("字节 3..9"));
}

#[test]
fn log_004_search_invalid_query_and_unknown_option_do_not_echo_values() {
    let temp = TempDir::new("search-secret-input");
    let marker = "synthetic-search-canary-028";
    for query in [
        format!("{marker}\r"),
        format!("--{marker}"),
        marker.repeat(40),
    ] {
        for json in [false, true] {
            let mut args = vec!["clairmap", "search", "text", &query];
            if json {
                args.push("--json");
            }
            let result = plain(&temp, &args);
            assert_eq!(result.code, 2);
            assert!(!result.stdout.contains(marker) && !result.stderr.contains(marker));
        }
    }
    let stdin = ScriptedIo::with_stdin(&[0xff, b'\n']);
    let result = clairmap_io(
        &temp,
        &ScriptedConsole::non_interactive(),
        &stdin,
        &["clairmap", "search", "text", "--stdin", "--json"],
    );
    assert_eq!(result.code, 2);
    assert!(result.stdout.contains("clairmap search text 密码"));
}

#[test]
fn sch_001_search_usage_prefers_position_and_keeps_stdin_for_scripts() {
    let temp = TempDir::new("search-usage");
    let help = plain(&temp, &["clairmap", "search", "text", "--help"]);
    assert_eq!(help.code, 0);
    assert!(help.stdout.contains("clairmap search text 密码"));
    assert!(help.stdout.contains("脚本用"));
    assert!(!help.stdout.contains("搜秘密值"));

    for args in [
        &["clairmap", "search", "text"][..],
        &["clairmap", "search", "text", "--synthetic-unknown"],
    ] {
        let result = plain(&temp, args);
        assert_eq!(result.code, 2);
        assert!(result.stderr.contains("clairmap search text 密码"));
        assert!(!result.stderr.contains("搜秘密值"));
        assert!(!result.stderr.contains("--synthetic-unknown"));
    }
}

#[test]
fn prj_010_sch_001_search_cli_all_projects_excludes_project_and_doc() {
    use clairmap_core::test_support::without_cross_project_search_deadline;
    let temp = TempDir::new("search-all-scope");
    for flag in ["--project", "--doc"] {
        let output = plain(
            &temp,
            &[
                "clairmap",
                "search",
                "text",
                "样例",
                "--all-projects",
                flag,
                "unused-fixture",
            ],
        );
        assert_eq!(output.code, 2);
        assert!(output.stderr.contains("不能与 --project 或 --doc 同用"));
    }
    let output = without_cross_project_search_deadline(|| {
        plain(
            &temp,
            &["clairmap", "search", "text", "样例", "--all-projects"],
        )
    });
    assert_eq!(output.code, 0, "{}", output.stderr);
    assert!(output.stdout.contains("项目 "));
}

#[test]
fn sch_002_prv_003_filter_stdin_shares_contract_and_formats_exact_utf8() {
    let temp = TempDir::new("search-filter-cli");
    let added = plain(
        &temp,
        &[
            "clairmap",
            "note",
            "add",
            "--text",
            "甲🔎虚构\u{202e}正文",
            "--no-parse",
        ],
    );
    assert_eq!(added.code, 0);
    assert_eq!(plain(&temp, &["clairmap", "search", "index-run"]).code, 0);
    let args = ["clairmap", "search", "filter", "虚构", "--kind", "note"];
    let shown = plain(&temp, &args);
    assert_eq!(shown.code, 0, "{}", shown.stderr);
    assert!(shown.stdout.contains("字节 7..13"));
    assert!(shown.stdout.contains("⟦虚构⟧"));
    assert!(!shown.stdout.contains('\u{202e}'));
    let stdin = ScriptedIo::with_stdin("虚构\r\n第二行".as_bytes());
    let via_stdin = clairmap_io(
        &temp,
        &ScriptedConsole::non_interactive(),
        &stdin,
        &[
            "clairmap", "search", "filter", "--stdin", "--kind", "note", "--json",
        ],
    );
    assert_eq!(via_stdin.code, 0, "{}", via_stdin.stderr);
    let mut argv = args.to_vec();
    argv.push("--json");
    assert_eq!(data_of(&via_stdin), data_of(&plain(&temp, &argv)));
}

#[test]
fn sch_002_missing_category_and_observation_providers_are_visible() {
    let temp = TempDir::new("search-provider-gaps");
    let missing = plain(
        &temp,
        &[
            "clairmap",
            "search",
            "filter",
            "--category",
            "fixture-private-category",
            "--json",
        ],
    );
    assert_eq!(missing.code, 4);
    assert!(missing.stdout.contains("ING-017"));
    assert!(!missing.stdout.contains("fixture-private-category"));
    let missing = plain(
        &temp,
        &[
            "clairmap",
            "search",
            "query",
            "--observed-from",
            "2026-01-01T00:00:00Z",
            "--observed-until",
            "2027-01-01T00:00:00Z",
            "--json",
        ],
    );
    assert_eq!(missing.code, 0, "{}", missing.stderr);
    assert!(
        data_of(&missing)["gaps"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!(
                "trusted_observation_provider_unavailable"
            ))
    );
    let no_word = plain(
        &temp,
        &[
            "clairmap",
            "search",
            "filter",
            "--all-projects",
            "--kind",
            "file",
        ],
    );
    assert_eq!(no_word.code, 2);
    assert!(no_word.stderr.contains("跨项目需要关键词"));
}
