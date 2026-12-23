//! LLM-006：升级后旧版模型判断的提示，照抄命令行里打印的命令能把放宽提及找回来。

mod common;

use clairmap_core::test_support::{
    LoopbackModel, ModelFixtureResponse, age_hit_judgements, stage_graph_fixture_note,
};
use common::Sandbox;
use serde_json::json;

const PUBLISHED: &str = "FixtureGood81";

fn answer() -> ModelFixtureResponse {
    let chunk =
        json!({"choices": [{"delta": {"content": "{\"j\":\"t\"}"}, "finish_reason": "stop"}]});
    ModelFixtureResponse::Raw(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
             data: {chunk}\n\ndata: [DONE]\n\n"
        )
        .into_bytes(),
    )
}

/// 文本输出里按顺序列出的命令，去掉序号。
fn commands(text: &str) -> Vec<Vec<String>> {
    text.lines()
        .filter_map(|line| line.split_once(". clairmap "))
        .map(|(_, rest)| rest.split(' ').map(str::to_owned).collect())
        .collect()
}

#[test]
fn llm_006_printed_commands_bring_back_the_mention_after_an_upgrade() {
    let model = LoopbackModel::start(|_, _| answer());
    let sandbox = Sandbox::new("hit-judge-upgrade");
    sandbox.init();
    sandbox.json_data(&[
        "llm",
        "config-add",
        "judge",
        "--protocol",
        "openai",
        "--base-url",
        &model.base_url(),
        "--model",
        "fake",
        "--tier",
        "2A",
    ]);
    let doc = sandbox
        .run_stdin(
            &["note", "add", "--text", "-", "--no-parse", "--json"],
            "升级夹具".as_bytes(),
        )
        .success()
        .data()["document_id"]
        .as_str()
        .expect("文档 ID")
        .to_owned();
    stage_graph_fixture_note(
        &sandbox.engine(),
        &doc,
        &format!("这次口令我觉得应继续沿用旧值 {PUBLISHED}，随后轮换。"),
    );
    let run = |args: &[String]| {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        sandbox.run(&args).success()
    };
    let status = || sandbox.run(&["extract", "status"]).success().stdout;
    // 照 `extract status` 那一句给的命令，看逐份的清单。
    let listed = || {
        let text = status();
        assert!(
            text.contains("至多 1 份资料的模型判断是旧版做的，要重跑"),
            "{text}"
        );
        let command = text
            .lines()
            .find_map(|line| line.split_once("：clairmap "))
            .expect("提示带命令")
            .1;
        run(&command.split(' ').map(str::to_owned).collect::<Vec<_>>()).stdout
    };
    let published = || {
        sandbox
            .run(&["mention", "list", "--doc", &doc])
            .success()
            .stdout
            .contains(PUBLISHED)
    };
    sandbox.run(&["extract", "run", "--doc", &doc]).success();
    sandbox
        .run(&["llm", "run", "--document", &doc, "--task", "hit_judge"])
        .success();
    assert!(published());
    assert!(!status().contains("旧版"));
    assert_eq!(age_hit_judgements(&sandbox.engine(), &doc), 1);

    let text = listed();
    assert!(
        text.contains("模型判断：1 份资料的模型判断是旧版做的，要重跑"),
        "{text}"
    );
    assert!(text.contains("以下 1 份合计：1 处命中"), "{text}");
    let steps = commands(&text);
    assert_eq!(steps.len(), 2, "{text}");
    let receipt = run(&steps[0]).stdout;
    assert!(
        receipt.contains("有 1 处命中退回未判断") && receipt.contains("其中 1 处原先判真"),
        "{receipt}"
    );
    assert!(!published());
    let text = listed();
    assert!(text.contains("已退回未判断 1 条（其中 1 条"), "{text}");
    // 重抽过的只剩判断一步，与原来的第二步相同。
    assert_eq!(commands(&text), steps[1..], "{text}");
    run(&steps[1]);
    assert!(published());
    assert!(!status().contains("旧版"));
    let text = sandbox
        .run(&["extract", "status", "--outdated-judgements"])
        .success()
        .stdout;
    assert!(text.contains("没有旧版判断要重跑"), "{text}");

    // 没有可用的模型：不叫用户重抽，反而提醒先别重抽。
    assert_eq!(age_hit_judgements(&sandbox.engine(), &doc), 1);
    sandbox
        .run(&["llm", "config-remove", "judge", "--yes"])
        .success();
    let text = sandbox
        .run(&["extract", "status", "--outdated-judgements"])
        .success()
        .stdout;
    assert!(
        text.contains("没有可用的模型") && text.contains("不要重抽"),
        "{text}"
    );
    assert!(commands(&text).is_empty(), "{text}");
}
