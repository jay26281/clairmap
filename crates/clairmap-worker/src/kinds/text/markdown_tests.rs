//! Markdown 表格通过文本 worker 的分派和发块口走通。

use clairmap_contracts::ir::{BlockKind, QualityFlag};
use clairmap_contracts::worker::WireBlock;

use super::tests::{run_fake, task_for};

const LEDGER: &str = include_str!("../../../../../testdata/eval/markdown-tables/ledger.md");
const VERTICAL: &str = include_str!("../../../../../testdata/eval/markdown-tables/vertical.md");

fn blocks(input: &[u8], hint: &str, chunk: usize) -> Vec<WireBlock> {
    let (_, _, blocks) = run_fake(input, &task_for(input, Some(hint)), chunk);
    blocks
}

fn tables(blocks: &[WireBlock]) -> usize {
    blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Table { .. }))
        .count()
}

fn cells(blocks: &[WireBlock]) -> Vec<(u32, u32, &str)> {
    blocks
        .iter()
        .filter_map(|block| match block.kind {
            BlockKind::TableCell { row, column, .. } => Some((row, column, block.text.as_str())),
            _ => None,
        })
        .collect()
}

#[test]
fn prs_003_markdown_pipe_table_emits_addressable_cells() {
    for (input, count) in [(LEDGER, 10), (VERTICAL, 6)] {
        let blocks = blocks(input.as_bytes(), "md", 3);
        assert_eq!(tables(&blocks), 1, "Markdown 分隔行应产生一个表块");
        assert_eq!(cells(&blocks).len(), count);
        for block in &blocks {
            if matches!(block.kind, BlockKind::TableCell { .. }) {
                let span = block.locator.source_span.expect("格内原位置");
                assert_eq!(
                    input[span.start as usize..span.end as usize].trim(),
                    block.text
                );
                assert!(block.parent.is_some());
            }
        }
    }
}

#[test]
fn prs_003_markdown_boundaries_and_inline_text() {
    let input = "正文紧贴表头\r\n  A\t| B\r\n :- | -: \r\n x\\_1 | `a&amp;b`\r\n **z** | &lt;&gt;&#124; &amp;\r\n正文紧跟\r\n\r\n```md\r\nA | B\r\n- | -\r\na | b\r\n```";
    let blocks = blocks(input.as_bytes(), "markdown", 1);
    assert_eq!(tables(&blocks), 1, "正文与代码边界间的一张表");
    assert_eq!(
        cells(&blocks),
        [
            (0, 0, "A"),
            (0, 1, "B"),
            (1, 0, "x_1"),
            (1, 1, "a&amp;b"),
            (2, 0, "z"),
            (2, 1, "<>| &")
        ]
    );
    assert!(blocks.iter().any(|block| block.text.contains("正文紧跟")));
}

#[test]
fn prs_003_markdown_ragged_rows_keep_following_records() {
    let input = b"A | B\n- | -\na | b | c\nd | e\n| f |\n";
    let (_, done, blocks) = run_fake(input, &task_for(input, Some("md")), 2);
    assert_eq!(tables(&blocks), 1, "多列行之后仍应有同一张表");
    assert_eq!(
        cells(&blocks),
        [
            (0, 0, "A"),
            (0, 1, "B"),
            (1, 0, "d"),
            (1, 1, "e"),
            (2, 0, "f")
        ]
    );
    assert!(blocks.iter().any(|block| block.text == "a | b | c\n"));
    assert!(
        blocks
            .iter()
            .any(|block| { block.text == "d" && block.locator.line_start == Some(4) })
    );
    assert!(!done.quality.contains(&QualityFlag::Truncated));
    assert_eq!(
        (done.stats.omitted_blocks, done.stats.omitted_bytes),
        (0, 0)
    );
}

#[test]
fn prs_003_markdown_table_budget_falls_back_to_original_paragraphs() {
    for rows in [3000, 4000] {
        let input = format!(
            "a | b | c | d | e | f\n- | - | - | - | - | -\n{}",
            "v | v | v | v | v | v\n".repeat(rows)
        );
        let md = blocks(input.as_bytes(), "md", 4096);
        if rows == 3000 {
            assert_eq!(tables(&md), 1, "预算内应发出表");
            assert_eq!(cells(&md).len(), (rows + 1) * 6);
        } else {
            let plain = blocks(input.as_bytes(), "txt", 4096);
            assert_eq!(tables(&md), 0);
            assert!(md == plain, "回退后的正文和定位应与纯文本一样");
        }
    }
}

#[test]
fn prs_003_markdown_containers_and_incomplete_paste() {
    let input = concat!(
        "---\nignored | metadata\n- | -\na | b\n---\n\n",
        "> A | B\n> - | -\n> a | b\n\n",
        "- C | D\n  - | -\n  e | f\n\n结束列表\n\n",
        "    A | B\n    - | -\n    a | b\n\n",
        "> ```\n> A | B\n> - | -\n> a | b\n> ```\n\n",
        "甲 ｜ 乙\n—— ｜ ——\n\n",
        "user | password\n------+------\n\n",
        "+---+---+\n| a | b |\n+---+---+\n\n",
        "目录 | 页码\n操作说明 | 3\n\n",
        "```mermaid\nflowchart LR\nA -->|参数| B\n```\n\n",
        "A | B\na | b\n\n",
        "| Only |\n| - |\n| value |\n\n",
        "| H | I |\n| - | - |\n\n",
        "| | |\n| - | - |\n| a | b |\n"
    );
    let blocks = blocks(input.as_bytes(), "md", 4);
    assert_eq!(tables(&blocks), 4);
    let visible = cells(&blocks);
    assert!(visible.contains(&(1, 0, "value")));
    assert!(!visible.iter().any(|(_, _, text)| *text == "ignored"));
}

#[test]
fn prs_003_markdown_inline_links_and_gbk() {
    // 文件按 GBK 写入。四个中文词分别是账号、密码、主机、名字。
    let input = b"  \xD5\xCB\xBA\xC5 | \xC3\xDC\xC2\xEB | \xD6\xF7\xBB\xFA\r\n\
  :- | :-: | -:\r\n\
  CORP\\admin | p\\*ss | [\xC3\xFB\xD7\xD6](https://example.test)\r\n\
  Abc\\_123 | a\\#1 | line<br />break\r\n\
  a\\|b | p*as_s`w | `\\x&amp;\\|`";
    let out = super::tests::run_fake_full(input, &task_for(input, Some("md")), 13);
    assert_eq!(
        out.head.as_ref().and_then(|head| head.format.encoding),
        Some(clairmap_contracts::ir::TextEncoding::Gb18030)
    );
    let visible = cells(&out.blocks);
    for (row, column, value) in [
        (1, 0, "CORP\\admin"),
        (1, 1, "p*ss"),
        (1, 2, "名字"),
        (2, 0, "Abc_123"),
        (2, 1, "a#1"),
        (2, 2, "line\nbreak"),
        (3, 0, "a|b"),
        (3, 1, "p*as_s`w"),
        (3, 2, "\\x&amp;|"),
    ] {
        assert!(visible.contains(&(row, column, value)));
    }
    assert_eq!(out.refs.len(), 1);
    assert_eq!(out.refs[0].target, "https://example.test");
}

#[test]
fn sbx_005_markdown_fifty_thousand_character_row_is_bounded() {
    let input = format!("a | b\n- | -\nshort | {}", "字".repeat(50_000));
    let blocks = blocks(input.as_bytes(), "md", 107);
    assert_eq!(tables(&blocks), 1);
    assert!(
        cells(&blocks)
            .iter()
            .any(|(_, _, value)| value.chars().count() == 50_000)
    );
}

#[test]
fn prs_007_markdown_fallback_reports_ten_source_lines_and_no_omissions() {
    let mut input = "a | b\n- | - | -\n\na | b\n— | -\n\nA | B\n- | -\n".to_owned();
    input.push_str(&"v | w | x\n".repeat(13));
    input.push_str("kept | row");
    let input = input.as_bytes();
    let result = super::tests::run_fake_full(input, &task_for(input, Some("md")), 1);
    let notice = result
        .head
        .expect("文档头")
        .format
        .markdown_tables
        .expect("读法提示");
    assert_eq!(notice.skipped_line_count, 15);
    assert_eq!(notice.skipped_lines, [2, 5, 9, 10, 11, 12, 13, 14, 15, 16]);
    assert!(notice.fallback.is_none());
    assert_eq!(
        (
            result.done.stats.omitted_blocks,
            result.done.stats.omitted_bytes
        ),
        (0, 0)
    );
    assert!(result.done.quality.is_empty());
    assert!(cells(&result.blocks).contains(&(1, 1, "row")));
}

#[test]
fn sbx_005_markdown_huge_table_has_a_non_truncating_notice() {
    use clairmap_contracts::parse_cmd::MarkdownTableFallback;
    let input = format!(
        "a | b | c | d | e | f\n- | - | - | - | - | -\n{}",
        "v | v | v | v | v | v\n".repeat(4000)
    );
    let out = super::tests::run_fake_full(
        input.as_bytes(),
        &task_for(input.as_bytes(), Some("md")),
        4096,
    );
    assert_eq!(
        out.head
            .and_then(|head| head.format.markdown_tables)
            .and_then(|notice| notice.fallback),
        Some(MarkdownTableFallback::BlockLimit)
    );
    assert_eq!(
        (out.done.stats.omitted_blocks, out.done.stats.omitted_bytes),
        (0, 0)
    );
    assert!(!out.done.quality.contains(&QualityFlag::Truncated));
}

fn linear_case(kind: char) {
    use std::time::{Duration, Instant};

    let min = |length| {
        let line = kind.to_string().repeat(length);
        let input = if kind == '>' {
            format!("{line} A | B\n{line} - | -\n{line} a | b")
        } else {
            format!("A | B\n- | -\n| marker | {line} |")
        };
        let bytes = input.as_bytes();
        let task = task_for(bytes, Some("md"));
        (0..3)
            .map(|_| {
                let start = Instant::now();
                let result = run_fake(bytes, &task, 65_536);
                let elapsed = start.elapsed();
                assert_eq!(result.1.stats.omitted_bytes, 0);
                elapsed
            })
            .min()
            .expect("三次计时")
    };
    let smaller = min(50_000);
    let larger = min(100_000);
    println!("字符 {kind:?}：50000={smaller:?}，100000={larger:?}");
    assert!(larger <= smaller * 3 + Duration::from_millis(20));
}

#[test]
fn sbx_005_markdown_linear_backticks() {
    linear_case('`');
}

#[test]
fn sbx_005_markdown_linear_pipes() {
    linear_case('|');
}

#[test]
fn sbx_005_markdown_linear_backslashes() {
    linear_case('\\');
}

#[test]
fn sbx_005_markdown_linear_quotes() {
    linear_case('>');
}

#[test]
fn prs_003_markdown_industry_examples_keep_their_own_table() {
    let chat = include_str!("../../../../../testdata/eval/markdown-tables/chat-note.md");
    let handover = include_str!("../../../../../testdata/eval/markdown-tables/manufacturing.md");
    for input in [chat, handover] {
        let run = blocks(input.as_bytes(), "md", 41);
        assert_eq!(tables(&run), 1);
        assert_eq!(cells(&run).len(), 10);
    }
}

#[test]
fn prs_005_markdown_inline_links_keep_visible_text_and_code_literals() {
    let input = b"A | B\n- | -\nx | before [one](https://example.test/a) [two](https://example.test/b) `&lt;`\n*alpha* | _bravo_";
    let run = super::tests::run_fake_full(input, &task_for(input, Some("md")), 12);
    assert!(cells(&run.blocks).contains(&(1, 1, "before one two `&lt;`")));
    assert!(cells(&run.blocks).contains(&(2, 0, "alpha")));
    assert!(cells(&run.blocks).contains(&(2, 1, "bravo")));
    assert_eq!(run.refs.len(), 2);
}
