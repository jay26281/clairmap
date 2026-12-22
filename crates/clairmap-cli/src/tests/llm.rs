//! 模型命令的 CLI 输入与中断路径。

use super::*;

#[path = "llm_template_drop.rs"]
mod template_drop;

// REQ: LLM-001
// REQ: LOG-004
// REQ: PLT-009
// REQ: NFR-005
#[test]
fn llm_006_cli_uses_the_interrupt_flag_and_returns_the_partial_report() {
    let temp = TempDir::new("llm-interrupt");
    let console = ScriptedConsole::non_interactive();
    let key = "sk-fake-cli-input";
    let io = ScriptedIo::with_stdin(format!("{key}\n").as_bytes());
    let add = clairmap_io(
        &temp,
        &console,
        &io,
        &[
            "clairmap",
            "llm",
            "config-add",
            "fake",
            "--protocol",
            "openai",
            "--base-url",
            "http://127.0.0.1:9/v1",
            "--model",
            "fake",
            "--tier",
            "1",
            "--api-key-stdin",
            "--json",
        ],
    );
    assert_eq!(add.code, 0);
    assert!(!add.stdout.contains(key) && !add.stderr.contains(key));
    assert_eq!(data_of(&add)["config"]["has_api_key"], true);
    assert_eq!(io.interrupt_installs(), 0);

    let (io, painter) = ScriptedIo::default()
        .with_interrupt_requested()
        .with_painter();
    let text = clairmap_io(
        &temp,
        &console,
        &io,
        &["clairmap", "llm", "test", "--quick"],
    );
    assert_eq!(io.interrupt_installs(), 1);
    assert_eq!(text.code, 130);
    assert!(text.stdout.contains("模型测试已中断，配置未写回"));
    assert_eq!(painter.texts("line"), [LLM_TEST_INTERRUPT_NOTICE]);
    assert!(painter.texts("refresh").is_empty());

    let io = ScriptedIo::default().with_interrupt_requested();
    let json = clairmap_io(
        &temp,
        &console,
        &io,
        &[
            "clairmap", "llm", "test", "--tier", "2", "--quick", "--json",
        ],
    );
    assert_eq!(io.interrupt_installs(), 1);
    assert_eq!(json.code, 130);
    let envelope = json_of(&json);
    assert_eq!(envelope["ok"], true);
    assert_eq!(envelope["data"]["interrupted"], true);
    assert_eq!(envelope["data"]["probes"], serde_json::json!([]));
    assert_eq!(envelope["data"]["config"]["tier"], 1);
    assert!(envelope["data"].get("applied_tier").is_none());
}

#[test]
fn sec_011_llm_001_cli_requires_confirmation_for_llm_destructive_commands() {
    let temp = TempDir::new("llm-confirm");
    let add = [
        "clairmap",
        "llm",
        "config-add",
        "fake",
        "--protocol",
        "openai",
        "--base-url",
        "http://127.0.0.1:9/v1",
        "--model",
        "fake",
    ];
    assert_eq!(plain(&temp, &add).code, 0);
    let no_terminal = ScriptedConsole::non_interactive();
    let io = ScriptedIo::default();
    for command in [
        &["clairmap", "llm", "config-remove", "fake"][..],
        &["clairmap", "llm", "dictionary-revoke"][..],
        &["clairmap", "llm", "dictionary-undo-upgrade"][..],
    ] {
        let denied = clairmap_io(&temp, &no_terminal, &io, command);
        assert_eq!(denied.code, 2);
        assert!(denied.stderr.contains("--yes"));
    }
    assert_eq!(
        plain(&temp, &["clairmap", "llm", "config-show", "fake"]).code,
        0
    );

    let terminal = ScriptedConsole::interactive(&["no"]);
    let cancelled = clairmap_io(
        &temp,
        &terminal,
        &io,
        &["clairmap", "llm", "config-remove", "fake"],
    );
    assert_eq!(cancelled.code, 5);
    assert!(terminal.prompts.borrow()[0].contains("fake"));
    assert_eq!(
        plain(
            &temp,
            &["clairmap", "llm", "config-remove", "fake", "--yes"]
        )
        .code,
        0
    );

    let terminal = ScriptedConsole::interactive(&["yes"]);
    let revoked = clairmap_io(
        &temp,
        &terminal,
        &io,
        &["clairmap", "llm", "dictionary-revoke", "--json"],
    );
    assert_eq!(revoked.code, 0);
    assert_eq!(data_of(&revoked)["changed"], true);
    assert!(terminal.prompts.borrow()[0].contains("已撤销的词条也无法恢复"));
    assert_eq!(
        plain(&temp, &["clairmap", "llm", "queue-cancel", "--all"]).code,
        0
    );
}

#[test]
fn plt_018_llm_008_cli_renders_portable_advice_as_commands() {
    let temp = TempDir::new("llm-advice");
    let args = [
        "clairmap",
        "llm",
        "config-add",
        "fake",
        "--protocol",
        "openai",
        "--base-url",
        "http://127.0.0.1:9/v1",
        "--model",
        "fake",
    ];
    let json = plain(&temp, &[&args[..], &["--json"]].concat());
    assert_eq!(json.code, 0);
    let warning = &data_of(&json)["warnings"][0];
    assert_eq!(warning["advice"]["code"], "llm.test_needed");
    assert_eq!(warning["advice"]["params"]["config"], "fake");
    assert!(!warning["message"].as_str().unwrap().contains("clairmap "));
    let shown = plain(&temp, &[&args[..], &["--replace"]].concat());
    assert!(shown.stdout.contains("clairmap llm test fake"));

    let check = plain(
        &temp,
        &["clairmap", "llm", "test", "fake", "--quick", "--json"],
    );
    assert_eq!(check.code, 11);
    let error = &json_of(&check)["error"];
    assert_eq!(error["advice"]["code"], "llm.test_quick");
    assert_eq!(error["advice"]["params"]["config"], "fake");
    assert!(check.stderr.contains("clairmap llm test fake --quick"));

    let extract = plain(&temp, &["clairmap", "extract", "run", "--all", "--json"]);
    assert_eq!(extract.code, 0);
    let envelope = json_of(&extract);
    let advice = envelope["advice"].as_array().unwrap();
    assert!(
        advice
            .iter()
            .any(|item| item["code"] == "extract.view_status")
    );
    assert!(
        advice
            .iter()
            .any(|item| item["code"].as_str().unwrap().starts_with("graph.")
                && item["params"]["project"].is_string())
    );
    assert!(
        advice
            .iter()
            .all(|item| !item["message"].as_str().unwrap().contains("clairmap "))
    );
    assert!(extract.stderr.contains("clairmap extract status"));
}
