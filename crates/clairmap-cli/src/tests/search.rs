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
    let output = plain(
        &temp,
        &["clairmap", "search", "text", "样例", "--all-projects"],
    );
    assert_eq!(output.code, 0, "{}", output.stderr);
    assert!(output.stdout.contains("项目 "));
}
