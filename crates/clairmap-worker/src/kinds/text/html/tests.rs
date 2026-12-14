//! `clairmap.html` 的单元测试：块映射、隐藏内容、外部引用、字符集与畸形输入（样本在代码里生成，PRS-003、PRS-004、PRS-005、ING-010）。

use clairmap_contracts::ir::{BlockKind, ExternalRefKind, HiddenReason, TextEncoding};
use clairmap_contracts::worker::WireBlock;

use super::*;
use crate::kinds::text::tests::{run_fake_full, task_for};

/// 跑一遍 `clairmap.html`（经 `text` 种类的完整分派与发射路径）。
fn run_html(input: &[u8], hint: &str, chunk: usize) -> crate::kinds::text::tests::FakeRun {
    let task = task_for(input, Some(hint));
    run_fake_full(input, &task, chunk)
}

fn texts(blocks: &[WireBlock]) -> Vec<&str> {
    blocks.iter().map(|block| block.text.as_str()).collect()
}

fn find<'a>(blocks: &'a [WireBlock], text: &str) -> &'a WireBlock {
    blocks
        .iter()
        .find(|block| block.text == text)
        .unwrap_or_else(|| panic!("找不到块 {text:?}：{:?}", texts(blocks)))
}

#[test]
fn prs_003_html_chat_keeps_author_time_and_inline_message_together() {
    let sample = r#"<html><body>
<div class="msg"><span class="who">小林</span><span class="time">09:00</span><div class="text">收到<strong>工单</strong>。<br>开始处理。</div></div>
<div class="message default clearfix"><div class="date">09:01</div><div class="from_name">小陈</div><div class="text">我来复核。</div></div>
</body></html>"#;
    let run = run_html(sample.as_bytes(), "html", 0);
    assert_eq!(
        texts(&run.blocks),
        ["小林 09:00 收到工单。 开始处理。", "09:01 小陈 我来复核。",]
    );
    assert!(
        run.blocks
            .iter()
            .all(|block| block.kind == BlockKind::Paragraph)
    );
}

#[test]
fn prs_004_html_chat_keeps_hidden_content_separate() {
    let sample = br#"<html><body><div class="msg"><span class="who">Lin</span><div class="text">first<span hidden>hidden</span>last</div></div></body></html>"#;
    let run = run_html(sample, "html", 0);
    assert_eq!(texts(&run.blocks), ["Lin first", "hidden", "last"]);
    assert_eq!(run.blocks[1].hidden, Some(HiddenReason::Other));
    assert!(run.blocks[0].hidden.is_none() && run.blocks[2].hidden.is_none());
}

// REQ: PRS-003
#[test]
fn prs_003_html_blocks_map_headings_paragraphs_lists_and_tables() {
    let html = br#"<html><head><title>Report &amp; attachments</title></head><body>
<p>First &lt;secret&gt; paragraph.</p>
<ul><li>outer item</li><li><ul><li>inner item</li></ul></li></ul>
<table><tr><th>Name</th><th>Account</th></tr>
<tr><td>Alice</td><td colspan="2">admin</td></tr></table>
</body></html>"#;
    let run = run_html(html, "html", 0);
    assert!(
        run.done.status == clairmap_contracts::worker::DoneStatus::Ok,
        "{:?}",
        run.done
    );
    let blocks = &run.blocks;

    let title = find(blocks, "Report & attachments");
    assert!(
        title.kind == BlockKind::Heading { level: 1 },
        "标题块的级别"
    );
    let paragraph = find(blocks, "First <secret> paragraph.");
    assert!(paragraph.kind == BlockKind::Paragraph);
    let outer = find(blocks, "outer item");
    assert!(outer.kind == BlockKind::ListItem { level: 0 });
    let inner = find(blocks, "inner item");
    assert!(inner.kind == BlockKind::ListItem { level: 1 });

    // 表格容器在前，单元格是它的子块（行、列、跨列）。
    let table_index = blocks
        .iter()
        .position(|block| matches!(block.kind, BlockKind::Table { .. }))
        .expect("有表格块");
    let table = &blocks[table_index];
    assert!(
        table.kind
            == BlockKind::Table {
                rows: 2,
                columns: 3
            }
    );
    assert_eq!(table.text, "");
    let alice = find(blocks, "Alice");
    assert!(
        alice.kind
            == BlockKind::TableCell {
                row: 1,
                column: 0,
                row_span: 1,
                col_span: 1
            }
    );
    assert_eq!(alice.parent, Some(table_index as u32));
    let admin = find(blocks, "admin");
    assert!(
        admin.kind
            == BlockKind::TableCell {
                row: 1,
                column: 1,
                row_span: 1,
                col_span: 2
            }
    );
    assert_eq!(admin.parent, Some(table_index as u32));
    // 表头也在表格里，且按出现顺序排在单元格之前
    assert_eq!(find(blocks, "Name").parent, Some(table_index as u32));
    assert!(
        table_index
            < blocks
                .iter()
                .position(|block| block.text == "Alice")
                .unwrap()
    );
}

// REQ: PRS-003
#[test]
fn prs_003_html_script_and_style_contents_are_code_blocks() {
    let html = br#"<html><head>
<style>.banner { color: red; }</style>
<script>var apiKey = "sk-live-123";</script>
<script type="application/ld+json">{"@type":"Report","name":"q3"}</script>
</head><body><p>visible</p></body></html>"#;
    let run = run_html(html, "html", 0);
    let blocks = &run.blocks;
    let css = find(blocks, ".banner { color: red; }");
    assert!(
        css.kind
            == BlockKind::Code {
                language: Some("css".into())
            }
    );
    let script = find(blocks, "var apiKey = \"sk-live-123\";");
    assert!(
        script.kind
            == BlockKind::Code {
                language: Some("javascript".into())
            }
    );
    let json = find(blocks, r#"{"@type":"Report","name":"q3"}"#);
    assert!(
        json.kind
            == BlockKind::Code {
                language: Some("json".into())
            }
    );
    // 脚本与样式不再被丢弃：内容是可见的代码块（脚本里常有接口密钥）。
    assert!(run.done.status == clairmap_contracts::worker::DoneStatus::Ok);
}

// REQ: PRS-004
#[test]
fn prs_004_html_hidden_content_is_marked() {
    let html = br#"<html><body>
<!-- internal note: rotate the token -->
<div hidden>hidden attribute</div>
<span style="display: none">display none</span>
<span style="visibility:hidden">invisible</span>
<input type="hidden" name="csrf" value="t0ken">
<template><p>template text</p></template>
<noscript>enable scripts</noscript>
<p>visible</p>
</body></html>"#;
    let run = run_html(html, "html", 0);
    let blocks = &run.blocks;
    for text in [
        "internal note: rotate the token",
        "hidden attribute",
        "display none",
        "invisible",
        "template text",
        "enable scripts",
    ] {
        let block = find(blocks, text);
        assert_eq!(block.hidden, Some(HiddenReason::Other), "{text}");
    }
    let comment = find(blocks, "internal note: rotate the token");
    assert!(comment.kind == BlockKind::Comment { author: None });
    let input = find(blocks, "t0ken");
    assert!(input.kind == BlockKind::KeyValue { key: "csrf".into() });
    assert_eq!(input.hidden, Some(HiddenReason::Other));
    assert_eq!(find(blocks, "visible").hidden, None);
}

// REQ: PRS-005
#[test]
fn prs_005_html_external_refs_record_remote_targets_only() {
    let html = br##"<html><head>
<base href="https://example.invalid/reports/">
<link rel="stylesheet" href="https://example.invalid/site.css">
<meta http-equiv="refresh" content="0; url=https://example.invalid/next">
<style>@import "https://example.invalid/theme.css";
.bg { background-image: url('ftp://example.invalid/bg.png'); }</style>
</head><body>
<a href="http://example.invalid/a">link</a>
<a href="mailto:someone@example.invalid">mail</a>
<a href="javascript:alert(1)">js</a>
<a href="#section">anchor</a>
<img src="https://example.invalid/logo.png" srcset="//cdn.example.invalid/l.png 1x, /local.png 2x">
<img src="data:image/png;base64,AAAA">
<form action="https://example.invalid/post"></form>
<blockquote cite="\\fileserver\share\evidence.txt">quote</blockquote>
<div style="background: url(https://example.invalid/inline.png)">styled</div>
</body></html>"##;
    let run = run_html(html, "html", 0);
    let targets: Vec<(&str, ExternalRefKind)> = run
        .refs
        .iter()
        .map(|reference| (reference.target.as_str(), reference.kind))
        .collect();
    let has = |target: &str, kind: ExternalRefKind| {
        targets
            .iter()
            .any(|(found, found_kind)| *found == target && *found_kind == kind)
    };
    assert!(
        has("https://example.invalid/reports/", ExternalRefKind::Other),
        "{targets:?}"
    );
    assert!(has(
        "https://example.invalid/site.css",
        ExternalRefKind::Other
    ));
    assert!(has("https://example.invalid/next", ExternalRefKind::Other));
    assert!(has(
        "https://example.invalid/theme.css",
        ExternalRefKind::Other
    ));
    assert!(has(
        "ftp://example.invalid/bg.png",
        ExternalRefKind::ExternalImage
    ));
    assert!(has("http://example.invalid/a", ExternalRefKind::Hyperlink));
    assert!(has(
        "https://example.invalid/logo.png",
        ExternalRefKind::ExternalImage
    ));
    assert!(has(
        "//cdn.example.invalid/l.png",
        ExternalRefKind::ExternalImage
    ));
    assert!(has("https://example.invalid/post", ExternalRefKind::Other));
    assert!(has(
        "https://example.invalid/inline.png",
        ExternalRefKind::ExternalImage
    ));
    assert!(has(
        "\\\\fileserver\\share\\evidence.txt",
        ExternalRefKind::UncPath
    ));
    // 不访问、不记录本地与伪协议
    for excluded in [
        "mailto:someone@example.invalid",
        "javascript:alert(1)",
        "#section",
        "data:image/png;base64,AAAA",
        "/local.png",
    ] {
        assert!(
            !targets.iter().any(|(target, _)| *target == excluded),
            "{excluded}"
        );
    }
}

// REQ: ING-010
#[test]
fn ing_010_html_meta_charset_decodes_gbk_without_bom() {
    // “报告”的 GBK 字节（B1 A8 B8 E6），声明 gbk；没有 BOM。
    let mut html = b"<html><head><meta charset=\"gbk\"></head><body><p>".to_vec();
    html.extend_from_slice(&[0xB1, 0xA8, 0xB8, 0xE6]);
    html.extend_from_slice(b"</p></body></html>");
    let run = run_html(&html, "html", 0);
    assert!(run.done.status == clairmap_contracts::worker::DoneStatus::Ok);
    assert!(
        texts(&run.blocks).contains(&"报告"),
        "{:?}",
        texts(&run.blocks)
    );
    assert!(
        run.done.quality.is_empty(),
        "声明与内容一致，不应标 partial_failure：{:?}",
        run.done.quality
    );
}

// REQ: ING-010
#[test]
fn ing_010_html_meta_charset_that_lies_falls_back_to_detection() {
    // 内容是 GBK，声明 utf-8：严格解码失败，退回 D52 的识别（GB18030）。
    let mut html = b"<html><head><meta charset=\"utf-8\"></head><body><p>".to_vec();
    html.extend_from_slice(&[0xC3, 0xDC, 0xC2, 0xEB]); // “密码”
    html.extend_from_slice(b"</p></body></html>");
    let run = run_html(&html, "html", 0);
    assert!(
        texts(&run.blocks).contains(&"密码"),
        "{:?}",
        texts(&run.blocks)
    );
    assert!(
        run.done
            .quality
            .contains(&clairmap_contracts::ir::QualityFlag::PartialFailure),
        "{:?}",
        run.done.quality
    );
}

// REQ: PRS-003
#[test]
fn prs_003_malformed_and_truncated_html_does_not_panic() {
    let mut html = String::from("<div><p>unclosed <b>bold<p>second");
    html.push_str("</body>");
    let run = run_html(html.as_bytes(), "html", 0);
    assert!(run.done.status == clairmap_contracts::worker::DoneStatus::Ok);
    assert!(
        texts(&run.blocks)
            .iter()
            .any(|text| text.contains("unclosed"))
    );

    // 未闭合的 script：内容按原文收进 code，不 panic。
    let run = run_html(b"<script>var a = 1;", "html", 0);
    assert!(run.done.status == clairmap_contracts::worker::DoneStatus::Ok);
    assert!(
        texts(&run.blocks)
            .iter()
            .any(|text| text.contains("var a = 1"))
    );

    // 很深的嵌套：到 max_depth 后不再跟踪，标 truncated，不 panic、不无界递归。
    let mut deep = String::new();
    for _ in 0..200 {
        deep.push_str("<div>");
    }
    deep.push_str("deep text");
    for _ in 0..200 {
        deep.push_str("</div>");
    }
    let run = run_html(deep.as_bytes(), "html", 0);
    assert!(run.done.status == clairmap_contracts::worker::DoneStatus::Ok);
    assert!(
        texts(&run.blocks)
            .iter()
            .any(|text| text.contains("deep text"))
    );

    // 空输入与纯注释
    let run = run_html(b"", "html", 0);
    assert!(run.done.status == clairmap_contracts::worker::DoneStatus::Ok);
    assert!(run.blocks.is_empty());
}

// REQ: PRS-003
#[test]
fn prs_003_html_meta_charset_sniffer_handles_both_forms() {
    assert_eq!(
        meta_charset(br#"<meta charset="GBK">"#).as_deref(),
        Some("gbk")
    );
    assert_eq!(
        meta_charset(br#"<meta http-equiv="Content-Type" content="text/html; charset=gb2312">"#)
            .as_deref(),
        Some("gb2312")
    );
    assert_eq!(
        meta_charset(br"<meta name=viewport content=width=device-width>"),
        None
    );
    // 只在前 4 KiB 里找
    let mut later = vec![b' '; META_SNIFF_BYTES];
    later.extend_from_slice(br#"<meta charset="gbk">"#);
    assert_eq!(meta_charset(&later), None);
}

// REQ: PRS-005
#[test]
fn prs_005_html_srcset_and_refresh_url_parsing() {
    assert_eq!(
        refresh_url("5; url='https://example.invalid/x'").as_deref(),
        Some("https://example.invalid/x")
    );
    assert_eq!(
        refresh_url("0;URL=https://example.invalid/y"),
        Some("https://example.invalid/y".to_string())
    );
    assert_eq!(refresh_url("30"), None);
    assert_eq!(
        classify_remote("HTTPS://EXAMPLE.INVALID/x", ExternalRefKind::Hyperlink),
        Some(ExternalRefKind::Hyperlink)
    );
    assert_eq!(
        classify_remote("mailto:a@b", ExternalRefKind::Hyperlink),
        None
    );
    assert_eq!(
        classify_remote("\\\\srv\\share", ExternalRefKind::Hyperlink),
        Some(ExternalRefKind::UncPath)
    );
}

// REQ: ING-010
#[test]
fn ing_010_html_utf16_with_bom_decodes() {
    let mut bytes = vec![0xFF, 0xFE];
    for unit in "<p>证据</p>".encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let run = run_html(&bytes, "html", 0);
    assert!(
        texts(&run.blocks).contains(&"证据"),
        "{:?}",
        texts(&run.blocks)
    );
    assert!(
        run.head
            .as_ref()
            .is_some_and(|head| head.format.encoding == Some(TextEncoding::Utf16Le))
    );
}
