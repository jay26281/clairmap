//! PRV-003：已发布的放宽规则提及可通过真实 CLI 核对原文。

mod common;

use std::path::Path;

use clairmap_core::test_support::publish_relaxed_mentions;
use common::{Sandbox, path_arg};
use serde_json::Value;

#[test]
fn prv_003_doc_locate_matches_published_relaxed_comment() {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE") else {
        eprintln!("跳过：未设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
        return;
    };
    let sandbox = Sandbox::with_worker("relaxed-locate", Path::new(&worker));
    sandbox.init();
    let source = sandbox.src().join("comment.xlsx");
    // B4 批注的虚构值在“口令”之前，命中放宽的语境邻近规则。
    std::fs::write(
        &source,
        include_bytes!("fixtures/prv_003/relaxed-comment.xlsx"),
    )
    .expect("写虚构工作簿");
    let imported =
        sandbox.json_data(&["import", "--no-ocr", "--until", "graph", &path_arg(&source)]);
    let doc = imported["items"][0]["document_id"]
        .as_str()
        .expect("文档 ID");
    let mentions = || sandbox.json_data(&["mention", "list", "--doc", doc]);
    let expected = "FictionOne4";
    assert!(
        !mentions()["items"]
            .as_array()
            .expect("提及清单")
            .iter()
            .any(|item| item["raw"] == expected)
    );
    assert_eq!(
        publish_relaxed_mentions(&sandbox.engine(), doc, |raw| raw == expected),
        1
    );
    let published = mentions();
    let mention = published["items"]
        .as_array()
        .expect("提及清单")
        .iter()
        .find(|item| item["raw"] == expected)
        .expect("已发布的放宽提及");
    let id = mention["id"].as_str().expect("提及 ID");
    let detail = sandbox.json_data(&["mention", "show", id]);
    assert_eq!(
        detail["mention"]["extractor"]["id"],
        "clairmap.rules.relaxed"
    );

    let located = sandbox.json_data(&["doc", "locate", doc, "--mention", id]);
    let state = located["state"].as_str().expect("定位状态");
    let windows = located["windows"].as_array().expect("原文窗口");
    assert_eq!(
        (state, windows.len()),
        ("exact", 1),
        "放宽提及应能定位到原文"
    );
    assert_eq!(located["mentions"][0]["source"], "rule");
    let excerpt = &windows[0]["excerpt"];
    let excerpt_start = excerpt["start"].as_u64().expect("窗口起点") as usize;
    let span = &detail["mention"]["span"];
    let start = span["start"].as_u64().expect("提及起点") as usize;
    let end = span["end"].as_u64().expect("提及终点") as usize;
    assert_eq!(windows[0]["ranges"][0], *span);
    assert!(
        excerpt["text"]
            .as_str()
            .expect("窗口文本")
            .get(start - excerpt_start..end - excerpt_start)
            == Some(expected)
    );

    sandbox.json_data(&["finding", "run", "--all"]);
    let export_evidence = |file| {
        let output = sandbox.root().join(file);
        sandbox.json_data(&[
            "finding",
            "export",
            "--format",
            "json",
            "--rows",
            "evidence",
            "--without-values",
            "--include-gone",
            "--out",
            &path_arg(&output),
        ]);
        let rows: Vec<Value> =
            serde_json::from_slice(&std::fs::read(output).expect("读取无值导出"))
                .expect("解析证据导出");
        rows.into_iter()
            .find(|row| row["evidence"]["reference"]["mention_id"] == id)
            .expect("导出应包含该提及的证据")
    };
    let current = export_evidence("current.json");
    let finding = current["id"].as_str().expect("发现 ID");
    let show_unavailable = |finding: &str| {
        let shown = sandbox.json_data(&["finding", "show", finding]);
        shown["evidence"]
            .as_array()
            .expect("发现证据")
            .iter()
            .find(|evidence| evidence["reference"]["mention_id"] == id)
            .expect("详情应引用该提及")["unavailable"]
            .as_bool()
            .expect("详情给出可用性")
    };
    assert!(!show_unavailable(finding));
    assert_eq!(current["evidence"]["unavailable"], false);

    // 重解析并完成重新抽取后，原发现的引用还在，已退役的旧提及没有窗口。
    let reparse = sandbox.json_data(&["doc", "reparse", doc, "--until", "extract"]);
    assert_eq!(reparse["done"], 1);
    let old = sandbox.json_data(&["doc", "locate", doc, "--mention", id]);
    assert_eq!(old["state"], "superseded");
    assert_eq!(old["windows"].as_array().expect("原文窗口").len(), 0);
    assert!(show_unavailable(finding));
    let previous = export_evidence("reparsed.json");
    assert_eq!(previous["id"], finding);
    assert_eq!(previous["evidence"]["unavailable"], true);
}
