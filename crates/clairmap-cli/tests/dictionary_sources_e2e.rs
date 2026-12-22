//! 验证词表来源未知提示在 CLI、自检与结构化输出中一致，并在清除后消失。

mod common;

use clairmap_contracts::llm_cmd::MODEL_DICTIONARY_REANALYSIS;
use clairmap_core::test_support::seed_unknown_model_dictionary;
use common::Sandbox;
use serde_json::json;

const MESSAGE: &str = "2 条旧词条来源未知，注销资料不会停用它们。";
const TERMS: [&str; 2] = ["沈雨浦", "梁沐芃"];
const CODE: &str = "MODEL_DICTIONARY_UNKNOWN_SOURCES";

#[test]
fn llm_006_plt_011_397_unknown_source_notice_in_cli_text_and_json() {
    let sandbox = Sandbox::new("dictionary-source-notice");
    sandbox.init();
    let projects = sandbox.json_data(&["project", "list"]);
    let project = projects["current_id"].as_str().expect("当前项目");
    let fix = format!(
        "清除未知来源登记，请运行 clairmap llm dictionary-revoke --project {project} --unknown-only 并确认。将停用所有没有明确在用来源的未知旧词条，其中可能有仍在用的词。已有明确在用来源的词条继续生效。{MODEL_DICTIONARY_REANALYSIS}"
    );
    for task in ["header_map", "block_extract", "note_extract"] {
        assert!(fix.contains(&format!("llm run --document <资料> --task {task}")));
    }
    assert!(fix.contains("already_done"));
    let assert_absent = || {
        let list = sandbox.json_data(&["llm", "dictionary-list"]);
        assert!(list.get("unknown_sources").is_none());
        let text = sandbox.run(&["llm", "dictionary-list"]).success();
        assert!(!text.stdout.contains("注销资料不会停用它们"));
        let report = sandbox
            .run(&["doctor", "--json"])
            .doctor_clean_outside_sandbox();
        assert!(
            report.data()["findings"]
                .as_array()
                .unwrap()
                .iter()
                .all(|item| item["code"] != CODE)
        );
    };
    assert_absent();

    seed_unknown_model_dictionary(&sandbox.engine(), &TERMS);
    let text = sandbox.run(&["llm", "dictionary-list"]).success();
    assert_eq!(
        text.stdout.lines().next(),
        Some(format!("{MESSAGE}{fix}").as_str()),
    );
    let list = sandbox.json_data(&["llm", "dictionary-list"]);
    assert_eq!(
        list["unknown_sources"],
        json!({"count": 2, "message": MESSAGE, "fix": fix})
    );
    let report = sandbox
        .run(&["doctor", "--json"])
        .doctor_clean_outside_sandbox();
    let data = report.data();
    let finding = data["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["code"] == CODE)
        .expect("doctor 应提示来源未知");
    assert_eq!(finding["message"], MESSAGE);
    assert_eq!(finding["fix"], fix);
    let text = sandbox.run(&["doctor"]);
    assert!(text.stdout.contains(MESSAGE));
    assert!(text.stdout.contains(&fix));
    for term in TERMS {
        assert!(!text.stdout.contains(term));
        assert!(!report.stdout.contains(term));
    }

    let result = sandbox.json_data(&["llm", "dictionary-revoke", "--unknown-only", "--yes"]);
    assert_eq!(
        result,
        json!({"revoked": false, "changed": true, "stopped_unknown": 2, "discarded_unknown": 2})
    );
    assert_absent();
    let repeated = sandbox
        .run(&["llm", "dictionary-revoke", "--unknown-only", "--yes"])
        .success();
    assert!(
        repeated
            .stdout
            .contains("已清除 0 条未知来源登记，实际停用 0 条旧词条")
    );
}
