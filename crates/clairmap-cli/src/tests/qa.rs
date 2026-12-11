//! 问答的 CLI 终态信封、输入隔离与中断。

use super::*;

#[test]
fn llm_007_qa_cli_citation_highlights_original_window() {
    let text = "端口 = 1521";
    let range = serde_json::json!({"start":text.find("1521").unwrap(),"end":text.len()});
    let location = serde_json::json!({
        "type":"block", "project_id":"project", "document_id":"doc",
        "generation":0, "block_id":"block", "field":"text",
        "range":range, "locator":{"line_start":3}
    });
    let citation = serde_json::json!({
        "state":"exact", "citation_id":"rtest_1", "source_type":"document",
        "object_id":"doc", "location":location,
        "window":{
            "location":location,
            "excerpt":{"text":text,"start":0,"end":text.len(),"cut_before":false,"cut_after":false},
            "ranges":[range],"range_truncated":false
        }
    });
    let rendered = render::text_for(
        "qa.cite",
        &citation,
        render::Invocation::of("qa.cite", &serde_json::json!({})),
    );
    assert!(rendered.contains("第 3 行"));
    assert!(rendered.contains("端口 = 【1521】"));
}

fn conversation(temp: &TempDir) -> String {
    let created = plain(temp, &["clairmap", "qa", "create", "--json"]);
    assert_eq!(created.code, 0);
    let data = data_of(&created);
    let conversation = data["conversation_id"].as_str().unwrap().to_owned();
    let added = plain(
        temp,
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
    conversation
}

#[test]
fn plt_009_llm_007_qa_cli_emits_one_terminal_envelope() {
    let temp = TempDir::new("qa-envelope");
    let conversation = conversation(&temp);
    let marker = "虚构 CLI 问题标记";
    let no_terminal = ScriptedConsole::non_interactive();
    let io = ScriptedIo::with_stdin(marker.as_bytes());
    let args = ["clairmap", "qa", "ask", &conversation, "--stdin", "--json"];
    let answer = clairmap_io(&temp, &no_terminal, &io, &args);
    assert_eq!(answer.code, 12);
    assert_eq!(answer.stdout.lines().count(), 1);
    let envelope = json_of(&answer);
    assert_eq!(envelope["error"]["code"], "QA_MODEL_FAILED");
    assert_eq!(envelope["data"]["status"], "failed");
    assert!(
        envelope["advice"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["code"] == "llm.test_needed")
    );
    assert!(!answer.stdout.contains(marker) && !answer.stderr.contains(marker));

    let io = ScriptedIo::with_stdin(marker.as_bytes()).with_interrupt_requested();
    let answer = clairmap_io(&temp, &no_terminal, &io, &args);
    assert_eq!(answer.code, 130);
    assert_eq!(answer.stdout.lines().count(), 1);
    assert_eq!(data_of(&answer)["status"], "cancelled");
}

#[test]
fn plt_009_llm_007_qa_cli_cancel_from_another_call_uses_interrupt_code() {
    struct StopAtStart<'a> {
        input: ScriptedIo,
        temp: &'a TempDir,
    }

    impl Io for StopAtStart<'_> {
        fn read_stdin(&self, max: usize) -> Result<Zeroizing<Vec<u8>>, ReadLimitedError> {
            self.input.read_stdin(max)
        }

        fn read_stdin_line(
            &self,
            max: usize,
        ) -> Result<Option<Zeroizing<Vec<u8>>>, ReadLimitedError> {
            self.input.read_stdin_line(max)
        }

        fn painter(&self) -> Option<Arc<dyn Painter>> {
            None
        }

        fn interrupt(&self) -> Option<Interrupt> {
            None
        }

        fn write_preview(&self, text: &str) -> std::io::Result<()> {
            if let Some(id) = text
                .strip_prefix("问答轮 ")
                .and_then(|text| text.strip_suffix("。\n"))
            {
                assert!(!text.contains("未提交预览"));
                let stop = plain(self.temp, &["clairmap", "qa", "cancel", id, "--json"]);
                assert_eq!(stop.code, 0);
                assert_eq!(data_of(&stop)["state"], "requested");
            }
            Ok(())
        }
    }

    let temp = TempDir::new("qa-cross-cancel");
    let conversation = conversation(&temp);
    let io = StopAtStart {
        input: ScriptedIo::with_stdin("虚构问题".as_bytes()),
        temp: &temp,
    };
    let result = clairmap_io(
        &temp,
        &ScriptedConsole::non_interactive(),
        &io,
        &["clairmap", "qa", "ask", &conversation, "--stdin"],
    );
    assert_eq!(result.code, EXIT_CODE_INTERRUPT);
    assert!(result.stdout.contains("已停止"));
}
