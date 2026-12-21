//! 用生产 worker 导入 #312 的原始 BZ2，核对唯一子件的正文、检索和提及。

mod common;

use std::{fs, path::PathBuf};

use common::{Sandbox, sha256_hex, write_file};
use serde_json::{Value, json};

fn sandbox_with_prod_worker(tag: &str) -> Option<Sandbox> {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE") else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE（生产构建的 worker）");
        return None;
    };
    let sandbox = Sandbox::with_worker(tag, &PathBuf::from(worker));
    sandbox.init();
    Some(sandbox)
}

#[test]
fn prs_002_finance_bank_bzip2_log_keeps_all_lines_searchable() {
    // REQ: PRS-007
    let Some(sandbox) = sandbox_with_prod_worker("log-ini-sniff") else {
        return;
    };

    // finance-bank.py 生成的原样本，清单下标从零起。只复制压缩件，明文留在内存中。
    let corpus =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/corpus/finance-bank");
    let manifest: Value =
        serde_json::from_slice(&fs::read(corpus.join("manifest.json")).expect("读取清单"))
            .expect("清单是 JSON");
    let entry = &manifest["files"][59];
    let relative = entry["path"].as_str().expect("原样本路径");
    let original = corpus.join(relative);
    let payload = fs::read(&original).expect("读取 BZ2 原件");
    assert_eq!(payload.len(), 1361);
    let source = write_file(&sandbox.src(), relative, &payload);
    let imported = sandbox.import_ok(&[&source], &["--source", "邮件和压缩包核对"]);
    assert_eq!(imported["counts"]["imported"], 1);
    let parent = imported["items"][0]["document_id"]
        .as_str()
        .expect("压缩件 ID");
    sandbox.run(&["pipeline", "run"]).success();
    let children = sandbox.json_data(&["doc", "list", "--parent", parent]);
    let children = children["documents"].as_array().expect("子件列表");
    assert_eq!(children.len(), 1);
    let child = children[0]["document_id"].as_str().expect("子件 ID");

    let shown = sandbox.run(&[
        "doc",
        "show",
        child,
        "--content",
        "--limit",
        "1000",
        "--json",
    ]);
    assert_eq!(shown.code, 0, "应能读取子件正文");
    let shown: Value = serde_json::from_str(&shown.stdout).expect("正文响应是 JSON");
    let detail = &shown["data"];
    let blocks = detail["content"]["blocks"].as_array().expect("正文块列表");
    let located_lines: u64 = blocks
        .iter()
        .map(|block| {
            let locator = &block["locator"];
            let start = locator["line_start"].as_u64().expect("起始行");
            let end = locator["line_end"].as_u64().expect("结束行");
            end + 1 - start
        })
        .sum();
    let body: String = blocks
        .iter()
        .map(|block| block["text"].as_str().expect("正文块文本"))
        .collect();
    let parse = &detail["parse"];
    assert_eq!(
        located_lines,
        46,
        "#312 子件正文应完整（detected={}，块数={}）",
        parse["detected"],
        blocks.len()
    );
    assert_eq!(parse["parser_id"], "clairmap.text");
    assert_eq!(parse["detected"], "log");
    assert_eq!(parse["omitted_blocks"], 0);
    assert_eq!(parse["omitted_bytes"], 0);
    assert_eq!(body.lines().count(), 46);
    assert_eq!(body.len(), 2477);
    // 对原件用标准 bz2 解压得到的摘要，覆盖全部 46 行和换行符。
    assert_eq!(
        sha256_hex(body.as_bytes()),
        "933db49f60b8884898d4cede2d953f60f863dd923e17cec4a4371eb3a3b0d6eb"
    );

    for query in ["登录", "口令", "账号", "sqlplus", "database"] {
        let found = sandbox.run_stdin(
            &[
                "search", "text", "--stdin", "--doc", child, "--mask", "--limit", "100", "--json",
            ],
            query.as_bytes(),
        );
        assert_eq!(found.code, 0, "检索命令应成功");
        let found = found.data();
        assert!(
            found["hits"]
                .as_array()
                .is_some_and(|hits| !hits.is_empty()),
            "子件正文应能检索到 {query}"
        );
        assert_eq!(found["truncated"], false);
    }

    let listed = sandbox.run(&[
        "mention", "list", "--doc", child, "--limit", "1000", "--json",
    ]);
    assert_eq!(listed.code, 0, "应能读取子件提及");
    let listed: Value = serde_json::from_str(&listed.stdout).expect("提及响应是 JSON");
    let mentions = listed["data"]["items"].as_array().expect("提及列表");
    let credentials: Vec<_> = entry["planted"]
        .as_array()
        .expect("埋设标注")
        .iter()
        .filter(|item| item["type"] == "credential")
        .map(|item| item["value"].as_str().expect("口令标注"))
        .collect();
    assert_eq!(credentials.len(), 2);
    for &value in &credentials {
        assert!(body.contains(value), "子件正文应包含标注口令");
    }
    let matched: Vec<_> = credentials
        .iter()
        .map(|value| {
            mentions
                .iter()
                .filter(|row| row["type"] == "credential" && row["raw"] == *value)
                .count()
        })
        .collect();
    // 原反馈的 TXT 对照确认了第一种值的精确提及。
    assert!(matched[0] > 0, "第一种标注口令应有精确提及");
    eprintln!("两种标注口令各自的精确提及数：{matched:?}");
}

#[test]
fn prs_001_ini_section_suffix_is_visible_and_searchable() {
    // REQ: PRS-007
    let Some(sandbox) = sandbox_with_prod_worker("ini-section-suffix") else {
        return;
    };
    let suffix = "searchable suffix";
    let input = format!("[main]  {suffix}\r\nport=1234\r\n");
    let path = write_file(&sandbox.src(), "section.ini", input.as_bytes());
    let imported = sandbox.import_ok(&[&path], &[]);
    let doc = imported["items"][0]["document_id"]
        .as_str()
        .expect("文档 ID");
    let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
    let blocks = detail["content"]["blocks"].as_array().expect("正文块列表");
    assert!(
        blocks.iter().any(|block| {
            block["kind"]["type"] == "paragraph"
                && block["text"] == suffix
                && block["locator"]["line_start"] == 1
                && block["locator"]["line_end"] == 1
                && block["locator"]["source_span"]
                    == json!({"start": "[main]  ".len(), "end": "[main]  ".len() + suffix.len()})
        }),
        "节名尾文应在 doc show 的第一行正文块中"
    );
    let hits = sandbox.json_data(&["search", "text", "searchable", "--doc", doc]);
    assert!(!hits["hits"].as_array().expect("检索结果").is_empty());
}

#[test]
fn prs_002_dated_mixed_log_keeps_empty_timestamp_searchable() {
    // REQ: PRS-007
    assert_dated_log_keeps_all_lines(
        "dated-log",
        "[2026-10-17 10:00:00] start\n[2026-10-17 10:00:01]\n[2026-10-17 10:00:02] end\n[2026-10-17 10:00:03]\nstatus=ok",
        "log",
    );
}

#[test]
fn prs_002_dated_mixed_conf_keeps_empty_timestamp_searchable() {
    // REQ: PRS-007
    assert_dated_log_keeps_all_lines(
        "dated-log.conf",
        "[2026-10-17 10:00:00] start\nstep=1\n[2026-10-17 10:00:01]\nstep=2",
        "text",
    );
}

fn assert_dated_log_keeps_all_lines(name: &str, input: &str, expected_format: &str) {
    let Some(sandbox) = sandbox_with_prod_worker("dated-mixed-log") else {
        return;
    };
    let path = write_file(&sandbox.src(), name, input.as_bytes());
    let imported = sandbox.import_ok(&[&path], &[]);
    let doc = imported["items"][0]["document_id"]
        .as_str()
        .expect("文档 ID");
    let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
    let blocks = detail["content"]["blocks"].as_array().expect("正文块列表");
    let body: String = blocks
        .iter()
        .map(|block| block["text"].as_str().expect("正文块文本"))
        .collect();
    let timestamp = "[2026-10-17 10:00:01]";
    let found = sandbox
        .run_stdin(
            &["search", "text", "--stdin", "--doc", doc, "--json"],
            timestamp.as_bytes(),
        )
        .success()
        .data();
    let hits = found["hits"].as_array().expect("检索结果");
    assert_eq!(
        (
            detail["parse"]["detected"].as_str(),
            body.as_str(),
            hits.len()
        ),
        (Some(expected_format), input, 1),
        "{name} 应逐行保留正文，且空时间戳有一处命中"
    );
    assert!(
        hits[0]["excerpt"]["text"]
            .as_str()
            .is_some_and(|text| text.lines().any(|line| line == timestamp)),
        "命中应包含空时间戳这一整行"
    );
}

#[test]
fn prs_001_large_ini_omission_preserves_the_following_key() {
    let Some(sandbox) = sandbox_with_prod_worker("ini-output-budget") else {
        return;
    };
    sandbox
        .run(&["config", "set", "sandbox.max_output_mb", "1"])
        .success();
    let large = "x".repeat(950_000);
    for (name, separator) in [("suffix.ini", " "), ("bare.ini", "\n")] {
        let input = format!("[main]{separator}{large}\nport=1234\n");
        let path = write_file(&sandbox.src(), name, input.as_bytes());
        let imported = sandbox.import_ok(&[&path], &["--until", "parse"]);
        let doc = imported["items"][0]["document_id"]
            .as_str()
            .expect("文档 ID");
        let detail = sandbox.json_data(&["doc", "show", doc, "--content"]);
        assert_eq!(detail["parse"]["detected"], "ini", "{name}");
        let blocks = detail["content"]["blocks"].as_array().expect("正文块列表");
        assert!(
            blocks.iter().any(|block| {
                block["kind"]["type"] == "key_value"
                    && block["kind"]["key"] == "main.port"
                    && block["text"] == "1234"
            }),
            "{name} 应保留 main.port 键，实际块数 {}",
            blocks.len()
        );
        if separator == "\n" {
            assert_eq!(detail["parse"]["omitted_bytes"], large.len() as u64);
        } else {
            let suffix = blocks
                .iter()
                .find(|block| block["kind"]["type"] == "paragraph")
                .and_then(|block| block["text"].as_str())
                .expect("应保留节名尾文");
            assert_eq!(suffix.len(), 65_536);
            assert!(large.starts_with(suffix));
            assert_eq!(detail["parse"]["omitted_bytes"], 884_464);
            assert!(
                detail["parse"]["quality"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|flag| flag == "truncated")
            );
        }
    }
}
