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
    let actual: Vec<_> = blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Table { .. }))
        .map(|block| block.locator.line_start.unwrap())
        .collect();
    let expected = ["> A | B", "- C | D", "| Only |", "| H | I |"]
        .map(|header| (input.lines().position(|line| line == header).unwrap() + 1) as u32);
    assert_eq!(actual, expected);
    let visible = cells(&blocks);
    assert!(visible.contains(&(1, 0, "value")));
    assert!(!visible.iter().any(|(_, _, text)| *text == "ignored"));
}

#[test]
fn prs_003_markdown_inline_values_and_gbk() {
    // 文件按 GBK 写入。四个中文词分别是账号、密码、主机、名字。
    let input = b"  \xD5\xCB\xBA\xC5 | \xC3\xDC\xC2\xEB | \xD6\xF7\xBB\xFA\r\n\
  :- | :-: | -:\r\n\
  CORP\\admin | p\\*ss | \xC3\xFB\xD7\xD6\r\n\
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
    assert!(out.refs.is_empty());
    let decoded = concat!(
        "  账号 | 密码 | 主机\r\n",
        ":- | :-: | -:\r\n",
        "CORP\\admin | p\\*ss | 名字\r\n",
        "Abc\\_123 | a\\#1 | line<br />break\r\n",
        "a\\|b | p*as_s`w | `\\x&amp;\\|`"
    );
    for (row, column, original) in [
        (0, 0, "账号"),
        (1, 1, "p\\*ss"),
        (1, 2, "名字"),
        (2, 2, "line<br />break"),
        (3, 0, "a\\|b"),
    ] {
        let block = out.blocks.iter().find(|block| matches!(
            block.kind, BlockKind::TableCell { row: r, column: c, .. } if (r, c) == (row, column)
        )).unwrap();
        let start = decoded.find(original).unwrap();
        let source = block.locator.source_span.unwrap();
        assert_eq!(
            (source.start as usize, source.end as usize),
            (start, start + original.len())
        );
        assert_eq!(
            block.locator.line_start,
            Some(if row == 0 { 1 } else { row + 2 })
        );
    }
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
                let result = super::tests::run_fake_full(bytes, &task, 65_536);
                let elapsed = start.elapsed();
                assert_eq!(
                    (
                        result.done.stats.omitted_blocks,
                        result.done.stats.omitted_bytes
                    ),
                    (0, 0)
                );
                assert!(!result.done.quality.contains(&QualityFlag::Truncated));
                let notice = result.head.unwrap().format.markdown_tables;
                if kind == '|' {
                    let notice = notice.expect("多列行必须有提示");
                    assert_eq!(notice.fallback, None);
                    assert_eq!(notice.skipped_line_count, 1);
                    assert_eq!(notice.skipped_lines, [3]);
                } else {
                    assert!(notice.is_none());
                }
                assert_eq!(tables(&result.blocks), usize::from(kind != '>'));
                match kind {
                    '|' => assert!(
                        result
                            .blocks
                            .iter()
                            .any(|block| { block.text == format!("| marker | {line} |") })
                    ),
                    '>' => assert_eq!(
                        result
                            .blocks
                            .iter()
                            .map(|block| block.text.as_str())
                            .collect::<String>(),
                        input
                    ),
                    _ => assert!(cells(&result.blocks).iter().any(|(row, column, value)| {
                        (*row, *column) == (1, 1)
                            && value.chars().count()
                                == if kind == '\\' { length / 2 } else { length }
                    })),
                }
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
    let run = blocks(chat.as_bytes(), "md", 41);
    assert_eq!(tables(&run), 1);
    assert_eq!(cells(&run).len(), 10);
    assert_link_fallback(handover);
}

fn assert_link_fallback(input: &str) {
    use clairmap_contracts::parse_cmd::MarkdownTableFallback::TableHasLinks;

    let run = |hint| {
        super::tests::run_fake_full(
            input.as_bytes(),
            &task_for(input.as_bytes(), Some(hint)),
            65_536,
        )
    };
    let md = run("md");
    let plain = run("txt");
    let notice = md.head.unwrap().format.markdown_tables.unwrap();
    assert_eq!(notice.fallback, Some(TableHasLinks));
    assert_eq!(tables(&md.blocks), 0);
    assert!(md.blocks == plain.blocks, "回退的每一块须与原文字读法相同");
    assert!(md.refs == plain.refs, "外部引用须与原文字读法相同");
    assert_eq!(md.done.stats, plain.done.stats);
    assert_eq!(md.done.quality, plain.done.quality);
}

#[test]
fn prs_005_markdown_link_markers_make_the_entire_document_plain() {
    for value in [
        "[name](./target)",
        "[https://h.test](https://h.test)",
        "![//h/p](//h/p)",
        "![图]",
        "[![docs](https://h.test/i)](https://h.test/p)",
        "[name][id]",
        "[name](<https://h.test/a(b)>)",
        r#"[name](https://h.test/a "说明")"#,
        "[name](<https://ops:Example)Only9@host.test/>)",
        "[name](unfinished",
        "name](",
        "`x](`",
        "[name](https://h.test/)password=FixtureOnly9;",
        "[飞书](https://relay.test/get?app_secret=FixtureOnly9)",
    ] {
        let before = "前文\n\nA | B\n- | -\none | two\n\n";
        assert_link_fallback(&format!("{before}{value} | B\n- | -\nx | y\n\n后文\n"));
        assert_link_fallback(&format!("{before}A | B\n- | -\n{value} | y\n\n后文\n"));
    }
}

#[test]
fn prs_005_markdown_short_reference_needs_a_document_definition() {
    let input = "账号 | 密码 | 地址 | 说明\n- | - | - | -\nsvc_a | Ab[12]xz | <http://192.0.2.5:8080> | [可选] [mysql] <键> <ops@example.test>\n";
    let run = blocks(input.as_bytes(), "md", 41);
    assert!(cells(&run).contains(&(1, 1, "Ab[12]xz")));
    assert!(cells(&run).contains(&(1, 2, "<http://192.0.2.5:8080>")));
    assert!(cells(&run).contains(&(1, 3, "[可选] [mysql] <键> <ops@example.test>")));
    for def in [
        "[控制台]: /path",
        "   [控制台]: https://host.test/",
        "> > [控制台]: ./index",
        "[控制台]:\n  /portal",
        "- [控制台]: /portal",
        "> 1.   - [控制台]:",
        "    [控制台]: /path",
        "[控制台]: ",
        "```\n[控制台]: /portal\n```",
    ] {
        assert_link_fallback(&format!("A | B\n- | -\nx | [控制台]\n\n{def}"));
    }
    for def in ["[控制台] : /path", "普通文字 [控制台]: /path"] {
        assert_eq!(
            tables(&blocks(
                format!("A | B\n- | -\nx | [控制台]\n\n{def}").as_bytes(),
                "md",
                17
            )),
            1
        );
    }
    assert_link_fallback(
        r"A | B
- | -
[飞书\]内网] | https://relay.test/

[飞书\]内网]: /portal
",
    );
    let split_label = "A | B\n- | -\n[控制 | 台]\n\n[控制台]: /path";
    assert_eq!(tables(&blocks(split_label.as_bytes(), "md", 17)), 1);
}

#[test]
fn prs_003_markdown_retains_url_bytes_and_decodes_other_text() {
    let input = r"A | B
- | -
x | &amp; https://ops:Vk8&sol;Rn27x@host.test/ &lt;
y | <https://ops:Qm9&sol;Ly82z@host.test/a\|b> \*
z | &amp; https://host.test/`path`/a\?b=&sol; `&amp;`
";
    let run = blocks(input.as_bytes(), "md", 23);
    assert!(cells(&run).contains(&(1, 1, "& https://ops:Vk8&sol;Rn27x@host.test/ <")));
    assert!(cells(&run).contains(&(2, 1, r"<https://ops:Qm9&sol;Ly82z@host.test/a\|b> *")));
    assert!(cells(&run).contains(&(3, 1, r"& https://host.test/`path`/a\?b=&sol; `&amp;`")));
}

#[test]
fn prs_003_markdown_keeps_context_dependent_rows_in_plain_text() {
    use clairmap_contracts::parse_cmd::MarkdownTableFallback::TableNeedsTextContext;
    for table in [
        "项目 | 内容\n- | -\n**AccessKeySecret** | sample\n",
        "项目 | 内容\n- | -\nsEcReTiD | sample\n",
        "分组 | 用途 | 值\n- | - | -\n生产 | 后台密码哈希 | sample\n",
        "分组 | 协议 | 参数\n- | - | -\n生产 | SNMPv2c | ro=sample\n",
        "分组 | 项目 | 内容\n- | - | -\n生产 | access_key_id | sample\n",
        "账号 | password_hash\n- | -\nops | sample\n",
        "账号 | 密码\n- | -\nops | 0123456789abcdef0123456789abcdef\n",
        "平台 | AccessKeyId | AccessKeySecret\n- | - | -\napp | id | secret\n",
        "账号 | SHA-256\n- | -\nops | sample\n",
        "设备 | snmp\n- | -\ncore | ro=sample\n",
        "协议 | 参数\n- | -\nSNMP | ro=sample\n",
        "操作 | 条件\n- | -\nSET v='sample' | WHERE k='mail.smtp.password'\n",
    ] {
        let input = table.as_bytes();
        let run = super::tests::run_fake_full(input, &task_for(input, Some("md")), 23);
        let notice = run.head.unwrap().format.markdown_tables.unwrap();
        assert_eq!(notice.fallback, Some(TableNeedsTextContext));
        assert!(run.blocks == blocks(input, "txt", 23));
    }
    for table in [
        "账号 | 密码 | 变更摘要\n- | - | -\nops | sample | 新建\n",
        "操作 | 条件\n- | -\nSET v='sample' | WHERE k='public'\n",
        "类别 | 内容\n- | -\n类别项 | file\n",
    ] {
        assert_eq!(tables(&blocks(table.as_bytes(), "md", 23)), 1);
    }
}

#[test]
fn prs_003_markdown_bare_urls_and_links_outside_the_table_keep_cells() {
    let input =
        "[outside](https://example.test)\n\nA | B\n- | -\nhttps://h.test/ | line<br />break\n";
    let run = super::tests::run_fake_full(
        input.as_bytes(),
        &task_for(input.as_bytes(), Some("md")),
        41,
    );
    assert!(run.head.unwrap().format.markdown_tables.is_none());
    assert_eq!(
        cells(&run.blocks),
        [
            (0, 0, "A"),
            (0, 1, "B"),
            (1, 0, "https://h.test/"),
            (1, 1, "line\nbreak")
        ]
    );
    assert!(run.refs.is_empty());
    assert_eq!(run.blocks[0].text, "[outside](https://example.test)\n");
}

#[test]
fn prs_003_markdown_mixed_quote_fences_keep_only_real_tables() {
    let input = concat!(
        "- > ~~~\n",
        "  > code | only\n  > - | -\n  > x | y\n  > ~~~\n",
        "  > listed | real\n  > - | -\n  > shown | again\n\n",
        "> ~~~\n> hidden | code\n> - | -\n> x | y\n\n",
        "> separate | real\n> - | -\n> shown | later\n"
    );
    let run = blocks(input.as_bytes(), "md", 3);
    let table_lines: Vec<_> = run
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::Table { .. }))
        .map(|block| block.locator.line_start)
        .collect();
    assert_eq!(table_lines, [Some(6), Some(15)], "只允许两张真表");
    assert_eq!(
        cells(&run)
            .iter()
            .map(|(_, _, text)| *text)
            .collect::<Vec<_>>(),
        [
            "listed", "real", "shown", "again", "separate", "real", "shown", "later"
        ]
    );
}

#[test]
fn prs_007_markdown_wide_sparse_header_keeps_last_column() {
    let input = format!(
        "| first |{} password=FixtureOnly9 |\n| - |{} - |\n|{} more |\n",
        " |".repeat(20_000),
        " - |".repeat(20_000),
        " x |".repeat(20_002)
    );
    let result = super::tests::run_fake_full(
        input.as_bytes(),
        &task_for(input.as_bytes(), Some("md")),
        4096,
    );
    assert_eq!(tables(&result.blocks), 0, "超宽稀疏表应整份照文字读");
    let notice = result.head.unwrap().format.markdown_tables.unwrap();
    assert_eq!(
        notice.fallback,
        Some(clairmap_contracts::parse_cmd::MarkdownTableFallback::ColumnLimit)
    );
    assert_eq!(notice.skipped_lines, [3]);
    assert_eq!(notice.skipped_line_count, 1);
    assert!(result.done.quality.is_empty());
    assert!(
        result
            .blocks
            .iter()
            .any(|block| block.text.contains("password="))
    );
}

#[test]
fn prs_007_markdown_fallback_keeps_counting_bad_rows() {
    let input = format!(
        "a | b\n- | - | -\n\nA | B\n- | -\nfirst | extra | row\n{}{}",
        "v | v\n".repeat(10_100),
        "late | extra | column\n".repeat(14),
    );
    let result = super::tests::run_fake_full(
        input.as_bytes(),
        &task_for(input.as_bytes(), Some("md")),
        4096,
    );
    let notice = result.head.unwrap().format.markdown_tables.unwrap();
    assert_eq!(
        notice.fallback,
        Some(clairmap_contracts::parse_cmd::MarkdownTableFallback::BlockLimit)
    );
    assert_eq!(tables(&result.blocks), 0);
    assert_eq!(notice.skipped_line_count, 16, "回退前后的异常行都要统计");
    assert_eq!(
        notice.skipped_lines,
        [2, 6, 10107, 10108, 10109, 10110, 10111, 10112, 10113, 10114]
    );
}

#[test]
fn sbx_005_markdown_linear_standalone_carriage_returns() {
    use std::time::{Duration, Instant};

    let measure = |length| {
        let input = format!("{}\nA | B\r- | -\rc | d", "\r".repeat(length));
        let bytes = input.as_bytes();
        let task = task_for(bytes, Some("md"));
        (0..3)
            .map(|_| {
                let start = Instant::now();
                let (_, done, blocks) = run_fake(bytes, &task, 65_536);
                let elapsed = start.elapsed();
                assert_eq!(tables(&blocks), 1);
                assert_eq!(done.stats.omitted_bytes, 0);
                assert!(cells(&blocks).contains(&(1, 1, "d")));
                elapsed
            })
            .min()
            .unwrap()
    };
    let short = measure(50_000);
    let long = measure(100_000);
    println!("单独回车：50000={short:?}，100000={long:?}");
    assert!(long <= short * 3 + Duration::from_millis(12));
}

#[test]
fn sbx_005_markdown_forty_thousand_images_fall_back_without_refs() {
    let mut input = String::from("分类 | 内容\n- | -\n图片 | ");
    use std::fmt::Write;
    for index in 0..40_000 {
        write!(input, "![//h{index:05}/p](//h{index:05}/p) ").unwrap();
    }
    assert_link_fallback(&input);
}
