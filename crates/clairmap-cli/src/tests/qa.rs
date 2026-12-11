//! 问答的 CLI 终态信封、输入隔离与中断。

use super::*;

#[test]
fn plt_009_llm_007_qa_cli_emits_one_terminal_envelope() {
    let temp = TempDir::new("qa-envelope");
    let created = plain(&temp, &["clairmap", "qa", "create", "--json"]);
    assert_eq!(created.code, 0);
    let data = data_of(&created);
    let conversation = data["conversation_id"].as_str().unwrap();
    let added = plain(
        &temp,
        &[
            "clairmap",
            "llm",
            "config-add",
            "qa-sample",
            "--protocol",
            "openai",
            "--base-url",
            "http://127.0.0.1:9/v1",
            "--model",
            "fake",
            "--json",
        ],
    );
    assert_eq!(added.code, 0);
    let marker = "虚构 CLI 问题标记";
    let no_terminal = ScriptedConsole::non_interactive();
    let io = ScriptedIo::with_stdin(marker.as_bytes());
    let args = ["clairmap", "qa", "ask", conversation, "--stdin", "--json"];
    let answer = clairmap_io(&temp, &no_terminal, &io, &args);
    assert_eq!(answer.code, 12);
    assert_eq!(answer.stdout.lines().count(), 1);
    let envelope = json_of(&answer);
    assert_eq!(envelope["error"]["code"], "QA_MODEL_FAILED");
    assert_eq!(envelope["data"]["status"], "failed");
    assert!(!answer.stdout.contains(marker) && !answer.stderr.contains(marker));

    let io = ScriptedIo::with_stdin(marker.as_bytes()).with_interrupt_requested();
    let answer = clairmap_io(&temp, &no_terminal, &io, &args);
    assert_eq!(answer.code, 130);
    assert_eq!(answer.stdout.lines().count(), 1);
    assert_eq!(data_of(&answer)["status"], "cancelled");
}
