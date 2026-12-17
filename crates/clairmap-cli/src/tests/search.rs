//! 检索的 CLI 接线、使用契约与敏感输入回归。

use super::*;

#[test]
fn sch_001_text_labels_note_and_body_hits() {
    let excerpt = serde_json::json!({
        "text": "样例文本", "start": 0, "end": 12, "cut_before": false, "cut_after": false
    });
    let data = serde_json::json!({
        "scope": "project", "projects": [], "not_visited_projects": 0, "truncated": false,
        "hits": [
            {
                "kind": "note_text", "field": "note_text", "masked": false, "excerpt": excerpt,
                "project_id": "project", "document_id": "document",
                "location": {"type": "note", "note_id": "note", "version_id": "version"}
            },
            {
                "kind": "body", "field": "text", "masked": false, "excerpt": excerpt,
                "project_id": "project", "document_id": "document",
                "location": {"type": "block", "generation": 1, "block_seq": 0}
            }
        ]
    });
    let shown = render::text("search.text", &data);
    assert!(
        shown.contains("随手记原文"),
        "search text 缺少随手记原文类型"
    );
    assert!(
        shown.contains("解析后正文"),
        "search text 缺少解析后正文类型"
    );
    assert!(!shown.contains("NoteText"));
    assert_eq!(shown.matches("样例文本").count(), 2);
}

#[test]
fn sch_001_project_text_labels_note_and_body_hits_with_identical_excerpts() {
    let excerpt = serde_json::json!({
        "text": "样例文本", "start": 0, "end": 12, "cut_before": false, "cut_after": false
    });
    let data = serde_json::json!({
        "coverage": {"project_id": "project", "state": "searched", "masked": false, "budget": false},
        "truncated": false,
        "hits": [
            {
                "kind": "note_text", "excerpt": excerpt,
                "location": {
                    "type": "note", "project_id": "project", "document_id": "document",
                    "note_id": "note", "version_id": "version", "field": "note_text"
                }
            },
            {
                "kind": "body", "excerpt": excerpt,
                "location": {
                    "type": "block", "project_id": "project", "document_id": "document",
                    "generation": 1, "block_id": "block", "field": "text"
                }
            }
        ]
    });
    let shown = render::text("search.project-text", &data);
    let rows: Vec<_> = shown
        .lines()
        .filter(|line| line.contains("样例文本"))
        .collect();
    assert_eq!(rows.len(), 2);
    assert!(
        rows[0].contains("随手记原文"),
        "search project-text 缺少随手记原文类型"
    );
    assert!(
        rows[1].contains("解析后正文"),
        "search project-text 缺少解析后正文类型"
    );
}

#[test]
fn sch_001_project_text_reports_all_detected_truncation_reasons() {
    let shown = render::text(
        "search.project-text",
        &serde_json::json!({
            "hits": [],
            "coverage": { "project_id": "test", "state": "budget", "masked": false, "budget": true },
            "truncated": true,
            "truncation_reasons": ["per_document_window_limit", "total_limit", "other"]
        }),
    );
    assert!(shown.contains("每份资料最多 8 个窗口"));
    assert!(shown.contains("search text <词> --doc <文档>"));
    assert!(shown.contains("总量上限"));
    assert!(shown.contains("其他原因"));
}

fn truncation_sample(temp: &TempDir) -> String {
    let samples = temp.0.join("samples");
    for number in 0..9 {
        write_file(&samples.join(format!("试用样本{number}.txt")), "同一份正文");
    }
    let imported = plain(
        temp,
        &[
            "clairmap",
            "import",
            samples.to_str().unwrap(),
            "--recursive",
            "--on-duplicate",
            "append",
            "--no-parse",
            "--json",
        ],
    );
    assert_eq!(imported.code, 0, "{}", imported.stderr);
    let imported = data_of(&imported);
    assert_eq!(plain(temp, &["clairmap", "search", "index-run"]).code, 0);
    imported["items"][0]["document_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn check_truncation_guidance(temp: &TempDir, args: &[&str], masked: bool) -> String {
    let shown = plain(temp, args);
    assert_eq!(shown.code, 0, "{}", shown.stderr);
    assert!(
        shown.stdout.contains("最多 200 处"),
        "{} 缺少 200 处上限",
        args[2]
    );
    assert!(shown.stdout.contains("换更具体的词"));
    assert!(!shown.stdout.contains("全部命中"));
    assert!(shown.stdout.contains("doc show <文档> --content"));
    assert_eq!(
        shown.stdout.contains("doc show <文档> --content --mask"),
        masked
    );
    shown.stdout
}

#[test]
fn sch_001_sec_012_bug_27_project_text_truncation_guidance_follows_masking() {
    let temp = TempDir::new("project-text-truncation-guidance");
    let doc = truncation_sample(&temp);
    let project = [
        "clairmap",
        "search",
        "project-text",
        "试用样本",
        "--document",
        &doc,
    ];
    let mut json_args = project.to_vec();
    json_args.push("--json");
    let windows = data_of(&plain(&temp, &json_args));
    assert_eq!(windows["hits"].as_array().unwrap().len(), 8);
    assert_eq!(
        windows["truncation_reasons"],
        serde_json::json!(["per_document_window_limit"])
    );

    let shown = check_truncation_guidance(&temp, &project, false);
    assert!(shown.contains("search text <词> --doc <文档> --limit 200"));
    enable_project_mask(&temp);
    check_truncation_guidance(&temp, &project, true);
}

#[test]
fn sch_001_sec_012_bug_27_search_text_truncation_guidance_follows_masking() {
    let temp = TempDir::new("search-text-truncation-guidance");
    let doc = truncation_sample(&temp);
    let document = [
        "clairmap",
        "search",
        "text",
        "试用样本",
        "--doc",
        &doc,
        "--limit",
        "1",
    ];
    let mut json_args = document.to_vec();
    json_args.push("--json");
    assert_eq!(data_of(&plain(&temp, &json_args))["more"], true);
    check_truncation_guidance(&temp, &document, false);

    let mut explicit_mask = document.to_vec();
    explicit_mask.push("--mask");
    check_truncation_guidance(&temp, &explicit_mask, true);
    enable_project_mask(&temp);
    check_truncation_guidance(&temp, &document, true);

    for args in [
        &document[..6],
        &["clairmap", "search", "text", "试用样本", "--limit", "1"][..],
    ] {
        let shown = plain(&temp, args);
        assert_eq!(shown.code, 0);
        assert!(!shown.stdout.contains("doc show <文档> --content"));
    }
}

fn enable_project_mask(temp: &TempDir) {
    let set = plain(
        temp,
        &[
            "clairmap",
            "project",
            "config-set",
            "display.mask_secrets",
            "true",
        ],
    );
    assert_eq!(set.code, 0, "{}", set.stderr);
}

#[test]
fn sch_001_sec_012_bug_27_search_help_explains_document_truncation() {
    let temp = TempDir::new("search-truncation-help");
    for action in ["text", "project-text"] {
        let shown = plain(&temp, &["clairmap", "search", action, "--help"]);
        assert_eq!(shown.code, 0);
        assert!(
            shown.stdout.contains("最多 200 处"),
            "search {action} 帮助缺少 200 处上限"
        );
        assert!(shown.stdout.contains("doc show <文档> --content"));
        assert!(shown.stdout.contains("开启遮挡时加 --mask"));
        assert!(shown.stdout.contains("换更具体的词"));
    }
}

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
    assert_eq!(data_of(&argv)["hits"][0]["kind"], "note_text");
    let parsed: clairmap_contracts::search::SearchText =
        serde_json::from_value(data_of(&argv)).unwrap();
    assert_eq!(parsed.hits.len(), 1);
    let project = plain(
        &temp,
        &["clairmap", "search", "project-text", "试文", "--json"],
    );
    assert_eq!(project.code, 0, "{}", project.stderr);
    assert_eq!(data_of(&project)["hits"][0]["kind"], "note_text");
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
fn sch_002_ing_017_search_filter_category_matches_document_list() {
    let temp = TempDir::new("search-filter-category");
    let mut documents = Vec::new();
    for text in ["虚构分类样本甲", "虚构分类样本乙", "虚构分类样本丙"] {
        let added = plain(
            &temp,
            &[
                "clairmap",
                "note",
                "add",
                "--text",
                text,
                "--no-parse",
                "--json",
            ],
        );
        assert_eq!(added.code, 0, "{}", added.stderr);
        documents.push(data_of(&added)["document_id"].as_str().unwrap().to_owned());
    }
    let classified = plain(
        &temp,
        &[
            "clairmap",
            "doc",
            "classify",
            &documents[0],
            &documents[1],
            "--category",
            "business_data",
        ],
    );
    assert_eq!(classified.code, 0, "{}", classified.stderr);
    assert_eq!(plain(&temp, &["clairmap", "search", "index-run"]).code, 0);

    for (category, expected_count) in [
        ("business_data", 2),
        ("uncategorized", 1),
        ("fixture-private-category", 0),
        ("", 0),
    ] {
        let listed = plain(
            &temp,
            &["clairmap", "doc", "list", "--category", category, "--json"],
        );
        assert_eq!(listed.code, 0, "{}", listed.stderr);
        let listed_data = data_of(&listed);
        let listed_docs = listed_data["documents"].as_array().unwrap();
        assert_eq!(listed_docs.len(), expected_count);

        let mut expected_hits = Vec::new();
        for doc in listed_docs {
            let id = doc["document_id"].as_str().unwrap();
            let per_doc = plain(
                &temp,
                &[
                    "clairmap",
                    "search",
                    "filter",
                    "虚构分类样本",
                    "--doc",
                    id,
                    "--json",
                ],
            );
            assert_eq!(per_doc.code, 0, "{}", per_doc.stderr);
            expected_hits.extend(
                data_of(&per_doc)["hits"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .cloned(),
            );
        }
        assert_eq!(expected_hits.len(), expected_count);

        let filtered = plain(
            &temp,
            &[
                "clairmap",
                "search",
                "filter",
                "虚构分类样本",
                "--category",
                category,
                "--json",
            ],
        );
        assert_eq!(
            filtered.code, listed.code,
            "search filter: {}",
            filtered.stdout
        );
        let filtered_data = data_of(&filtered);
        let hits = filtered_data["hits"].as_array().unwrap();
        assert_eq!(hits.len(), expected_hits.len());
        assert!(expected_hits.iter().all(|hit| hits.contains(hit)));
        assert_eq!(filtered_data["projects"][0]["category_available"], true);

        let without_query = plain(
            &temp,
            &[
                "clairmap",
                "search",
                "filter",
                "--category",
                category,
                "--json",
            ],
        );
        assert_eq!(without_query.code, listed.code, "{}", without_query.stderr);
        let filtered_docs = data_of(&without_query);
        let filtered_docs = filtered_docs["documents"].as_array().unwrap();
        assert_eq!(filtered_docs.len(), listed_docs.len());
        assert!(filtered_docs.iter().all(|doc| {
            listed_docs
                .iter()
                .any(|listed| listed["document_id"] == doc["document_id"])
        }));
    }

    let help = plain(&temp, &["clairmap", "search", "filter", "--help"]);
    assert_eq!(help.code, 0);
    let category_help = help
        .stdout
        .lines()
        .find(|line| line.contains("--category"))
        .unwrap();
    assert!(category_help.contains("按生效类别筛选"));
    assert!(!category_help.contains("尚未启用") && !category_help.contains("ING-017"));
}

#[test]
fn sch_002_missing_observation_provider_and_invalid_scope_are_visible() {
    let temp = TempDir::new("search-provider-gaps");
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
