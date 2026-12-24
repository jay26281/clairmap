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

#[test]
fn llm_009_pause_receipts_and_help_explain_restart_from_zero() {
    let job = serde_json::json!({
        "job_id": "test-job", "document_id": "test-doc", "task":"block_extract",
        "state":"queued", "priority":"normal", "config":"model",
        "chunks_done":2, "chunks_total":3, "created_at":"2026-12-20T00:00:00Z"
    });
    let run = serde_json::json!({
        "enqueued":1, "paused":true, "remaining":1,
        "results":[{"job":job, "accepted":2, "rejected":0,"calls":2,"candidates":[]}]
    });
    let queue = serde_json::json!({"jobs":[job],"paused":true,"changed":1});
    for (command, data) in [("llm.run", run), ("llm.queue-pause", queue)] {
        let shown = crate::render::text(command, &data);
        assert!(shown.contains("上次做了 2/3 块"));
        assert!(shown.contains("从第 0 块重做"));
    }
    let temp = TempDir::new("llm-pause-help");
    let help = plain(&temp, &["clairmap", "llm", "queue-pause", "--help"]);
    assert!(help.stdout.contains("从第 0 块重做"));
    assert!(crate::render::LLM_START_HINT.contains("从第 0 块重做"));
    assert!(!crate::render::LLM_START_HINT.contains("已完成的块的结果保留"));
}

#[test]
fn llm_009_run_text_shows_uncertain_and_withholds_failed_pass_count() {
    let mut report = serde_json::json!({
        "enqueued":1, "paused":false, "remaining":0,
        "results":[{
            "job": {
                "job_id":"test-job", "document_id":"test-doc", "task":"hit_judge",
                "state":"done", "priority":"normal", "config":"model",
                "chunks_done":3, "chunks_total":3, "created_at":"2026-12-20T00:00:00Z"
            },
            "accepted":1, "rejected":1, "uncertain":1, "calls":3, "candidates":[]
        }]
    });
    let shown = crate::render::text("llm.run", &report);
    assert!(shown.contains("通过 1 条，拒绝 1 条，拿不准 1 条"));
    assert!(shown.contains("通过＝判为真，拒绝＝疑似误报"));
    assert!(!shown.contains("不等于判为真"));
    report["results"][0]["job"]["task"] = serde_json::json!("block_extract");
    let shown = crate::render::text("llm.run", &report);
    assert!(shown.contains("通过指通过落地核对，不等于判为真"));
    assert!(!shown.contains("疑似误报"));
    report["results"][0]["job"]["state"] = serde_json::json!("failed");
    let shown = crate::render::text("llm.run", &report);
    assert!(shown.contains("失败，本轮未发布"));
    assert!(!shown.contains("通过 1 条"));
}

#[test]
fn llm_009_partial_failed_and_stopped_receipts_say_what_took_effect() {
    let gaps = serde_json::json!({
        "answered":2, "unanswered":1, "reasons":[{"reason":"invalid_output","count":1}],
        "judged":2, "unjudged":1, "tries":1, "message":"判了 2 处，1 处没判成，保持原样。"
    });
    let mut report = serde_json::json!({
        "enqueued":1, "paused":false, "remaining":3,
        "stopped": {
            "reason":"timeout", "task":"hit_judge", "document_id":"test-doc",
            "message":"模型一直没回话，可能太慢或停了，已停下。还有 3 份在排队。"
        },
        "results":[{
            "job": {
                "job_id":"test-job", "document_id":"test-doc", "task":"hit_judge",
                "state":"partial", "priority":"normal", "config":"model", "gaps":gaps,
                "chunks_done":3, "chunks_total":3, "created_at":"2026-12-20T00:00:00Z"
            },
            "accepted":1, "rejected":1, "uncertain":0, "calls":4, "candidates":[]
        }]
    });
    let rerun = "重跑：clairmap llm run --document test-doc --task hit_judge";
    let shown = crate::render::text("llm.run", &report);
    assert!(shown.contains("部分完成") && shown.contains("判了 2 处，1 处没判成，保持原样"));
    assert!(shown.contains("通过 1 条，拒绝 1 条") && shown.contains(rerun));
    assert!(shown.contains("还有 3 份在排队") && shown.contains("clairmap llm queue-resume"));
    assert!(!shown.contains("本轮未发布") && !shown.contains("队列里还有"));

    // 试过两轮的不再给重跑的命令；整份没生效的只说原因，不写通过几条。
    report["stopped"] = serde_json::Value::Null;
    report["results"][0]["job"]["gaps"]["exhausted"] = serde_json::json!(true);
    assert!(!crate::render::text("llm.run", &report).contains(rerun));
    report["results"][0]["job"]["state"] = serde_json::json!("failed");
    let shown = crate::render::text("llm.run", &report);
    assert!(shown.contains("本轮未发布") && !shown.contains("通过 1 条"));
}
