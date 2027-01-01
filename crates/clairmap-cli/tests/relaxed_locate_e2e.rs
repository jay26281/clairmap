//! PRV-003：已发布的放宽规则提及可通过真实 CLI 核对原文。

mod common;

use std::path::Path;

use clairmap_core::test_support::{prepend_test_block_space, publish_relaxed_mentions};
use common::{Sandbox, path_arg};
use serde_json::Value;

const EXPECTED: &str = "FictionOne4";

struct Fixture {
    sandbox: Sandbox,
    doc: String,
    id: String,
    finding: String,
    block: String,
    span: Value,
}

impl Fixture {
    fn new() -> Option<Self> {
        let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE") else {
            eprintln!("跳过：未设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
            return None;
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
            .expect("文档 ID")
            .to_owned();
        let mention = || {
            let list = sandbox.json_data(&["mention", "list", "--doc", &doc]);
            list["items"]
                .as_array()
                .expect("提及清单")
                .iter()
                .find(|item| item["raw"] == EXPECTED)
                .map(|item| item["id"].as_str().expect("提及 ID").to_owned())
        };
        assert!(mention().is_none());
        assert_eq!(
            publish_relaxed_mentions(&sandbox.engine(), &doc, |raw| raw == EXPECTED),
            1
        );
        let id = mention().expect("已发布的放宽提及");
        let detail = sandbox.json_data(&["mention", "show", &id]);
        assert_eq!(
            detail["mention"]["extractor"]["id"],
            "clairmap.rules.relaxed"
        );
        let block = detail["mention"]["block_id"]
            .as_str()
            .expect("提及块")
            .to_owned();
        let span = detail["mention"]["span"].clone();

        sandbox.json_data(&["finding", "run", "--all"]);
        let list = sandbox.json_data(&["finding", "list", "--type", "plaintext_credential"]);
        let finding = list["items"].as_array().expect("发现清单")[0]["id"]
            .as_str()
            .expect("发现 ID")
            .to_owned();
        Some(Self {
            sandbox,
            doc,
            id,
            finding,
            block,
            span,
        })
    }

    fn locate(&self) -> Value {
        self.sandbox
            .json_data(&["doc", "locate", &self.doc, "--mention", &self.id])
    }

    fn show_evidence(&self) -> Value {
        self.sandbox.json_data(&["finding", "show", &self.finding])["evidence"]
            .as_array()
            .expect("发现证据")
            .iter()
            .find(|item| item["reference"]["mention_id"] == self.id)
            .expect("详情应引用该提及")
            .clone()
    }

    fn export(&self, file: &str, format: &[&str]) -> String {
        let output = self.sandbox.root().join(file);
        let mut args = vec![
            "finding",
            "export",
            "--rows",
            "evidence",
            "--without-values",
            "--include-gone",
            "--type",
            "plaintext_credential",
        ];
        args.extend(format);
        let path = path_arg(&output);
        args.extend(["--out", &path]);
        self.sandbox.json_data(&args);
        std::fs::read_to_string(output).expect("读取无值导出")
    }

    fn json_export(&self) -> Value {
        let rows: Vec<Value> =
            serde_json::from_str(&self.export("evidence.json", &["--format", "json"]))
                .expect("解析证据导出");
        rows.into_iter()
            .find(|row| {
                row["id"] == self.finding && row["evidence"]["reference"]["mention_id"] == self.id
            })
            .expect("导出应包含该提及")
    }

    fn assert_csv(&self, unavailable: bool) {
        let records = csv_records(&self.export("evidence.csv", &[]));
        let (header, rows) = records.split_first().expect("CSV 表头");
        let row = rows
            .iter()
            .find(|row| row[0] == self.finding && row.iter().any(|field| field.contains(&self.id)))
            .expect("CSV 应包含该提及");
        // 按列名取，后面再添列也不影响这里。
        let column = |name: &str| {
            let at = header.iter().position(|field| field == name);
            at.map(|at| row[at].as_str())
        };
        let start = self.span["start"].to_string();
        let end = self.span["end"].to_string();
        let expected_location: [&str; 3] = if unavailable {
            ["", "", ""]
        } else {
            [&self.block, &start, &end]
        };
        assert_eq!(
            ["block_id", "span_start", "span_end"].map(column),
            expected_location.map(Some),
            "失效证据须清空导航坐标，有效的照给"
        );
        assert_eq!(
            column("unavailable"),
            Some(if unavailable { "true" } else { "false" }),
            "CSV 应明示可用性"
        );
    }

    fn assert_unavailable(&self, expected_state: &str) {
        let locate = self.locate();
        let show = self.show_evidence();
        let export = self.json_export();
        let actual = (
            locate["state"].as_str().expect("定位状态"),
            locate["windows"].as_array().expect("原文窗口").len(),
            show["unavailable"].as_bool().expect("详情给出可用性"),
            export["evidence"]["unavailable"]
                .as_bool()
                .expect("导出给出可用性"),
        );
        assert_eq!(
            actual,
            (expected_state, 0, true, true),
            "三个出口应一致拒绝失效证据"
        );
        assert_eq!(export["unavailable"], true);
    }

    fn reparse(&self, until: &str) {
        let result = self
            .sandbox
            .json_data(&["doc", "reparse", &self.doc, "--until", until]);
        assert_eq!(result["done"], 1);
    }
}

/// 把导出的 CSV 拆成行与字段：字段都带引号，里面可以有逗号、换行和成对的引号。
fn csv_records(text: &str) -> Vec<Vec<String>> {
    let (mut records, mut record, mut field) = (Vec::new(), Vec::new(), String::new());
    let mut quoted = false;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => record.push(std::mem::take(&mut field)),
            '\n' if !quoted => {
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            '\r' if !quoted => {}
            c => field.push(c),
        }
    }
    if !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }
    records
}

#[test]
fn prv_003_doc_locate_matches_published_relaxed_comment() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    let located = fixture.locate();
    let windows = located["windows"].as_array().expect("原文窗口");
    assert_eq!(
        (located["state"].as_str(), windows.len()),
        (Some("exact"), 1)
    );
    assert_eq!(located["mentions"][0]["source"], "rule");
    assert_eq!(windows[0]["location"]["block_id"], fixture.block);
    assert_eq!(windows[0]["ranges"][0], fixture.span);
    let excerpt = &windows[0]["excerpt"];
    let offset = excerpt["start"].as_u64().expect("窗口起点") as usize;
    let start = fixture.span["start"].as_u64().expect("提及起点") as usize;
    let end = fixture.span["end"].as_u64().expect("提及终点") as usize;
    assert!(
        excerpt["text"]
            .as_str()
            .expect("窗口文本")
            .get(start - offset..end - offset)
            == Some(EXPECTED)
    );

    let reverse = fixture.sandbox.json_data(&[
        "doc",
        "locate",
        &fixture.doc,
        "--generation",
        "0",
        "--block",
        &fixture.block,
        "--field",
        "text",
        "--start",
        &start.to_string(),
        "--end",
        &end.to_string(),
    ]);
    assert!(
        reverse["mentions"]
            .as_array()
            .expect("反查提及")
            .iter()
            .any(|m| m["mention_id"] == fixture.id)
    );
    let exported = fixture.json_export();
    assert_eq!(exported["unavailable"], false);
    for evidence in [&fixture.show_evidence(), &exported["evidence"]] {
        assert_eq!(evidence["unavailable"], false);
        assert_eq!(
            evidence["reference"]["block_id"],
            windows[0]["location"]["block_id"]
        );
        assert_eq!(evidence["reference"]["span"], windows[0]["ranges"][0]);
    }
    fixture.assert_csv(false);
}

#[test]
fn prv_003_relaxed_evidence_unavailable_before_reextract() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    fixture.reparse("parse");
    fixture.assert_unavailable("unavailable");
    fixture.assert_csv(true);
}

#[test]
fn prv_003_relaxed_evidence_unavailable_after_rule_disable() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    fixture
        .sandbox
        .json_data(&["rule", "disable", "clairmap.identity"]);
    fixture.assert_unavailable("unavailable");
    fixture.assert_csv(true);
}

#[test]
fn prv_003_relaxed_csv_marks_retired_evidence_unavailable() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    fixture.reparse("extract");
    // 检查 CSV 的独立缺陷，避免被仍在复现的出口判定短路。
    fixture.assert_csv(true);
    fixture.assert_unavailable("superseded");
}

#[test]
fn prv_003_relaxed_text_mismatch_is_integrity_at_all_outlets() {
    let Some(fixture) = Fixture::new() else {
        return;
    };
    let located = fixture.locate();
    assert_eq!(located["state"], "exact");
    assert_eq!(located["windows"].as_array().expect("原文窗口").len(), 1);
    assert_eq!(fixture.show_evidence()["unavailable"], false);
    prepend_test_block_space(&fixture.sandbox.engine(), &fixture.doc, &fixture.block);
    let sandbox = &fixture.sandbox;
    assert_eq!(
        sandbox
            .run(&[
                "doc",
                "locate",
                &fixture.doc,
                "--mention",
                &fixture.id,
                "--json"
            ])
            .error_code(),
        "INTEGRITY"
    );
    assert_eq!(
        sandbox
            .run(&["finding", "show", &fixture.finding, "--json"])
            .error_code(),
        "INTEGRITY"
    );
    for format in ["csv", "json"] {
        let output = sandbox.root().join(format!("corrupt.{format}"));
        let result = sandbox.run(&[
            "finding",
            "export",
            "--rows",
            "evidence",
            "--without-values",
            "--format",
            format,
            "--out",
            &path_arg(&output),
            "--json",
        ]);
        assert_eq!(result.error_code(), "INTEGRITY");
        assert!(!output.exists());
    }
}
