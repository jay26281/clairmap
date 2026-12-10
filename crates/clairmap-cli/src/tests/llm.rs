//! 模型命令的 CLI 输入与中断路径。

use super::*;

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
