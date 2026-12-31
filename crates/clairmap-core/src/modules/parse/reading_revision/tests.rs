use super::*;

const REQUIRED: &[(&str, i64, ReparseReason)] = &[
    ("clairmap.text", 1, ReparseReason::MarkdownTables),
    ("clairmap.doc", 1, ReparseReason::LegacyWordTables),
    ("clairmap.pdf", 1, ReparseReason::LockedPdfState),
    ("clairmap.connection", 1, ReparseReason::RdpCredentialState),
];

fn missing_from(entries: &[&Change]) -> Option<ReparseReason> {
    REQUIRED.iter().find_map(|&(parser, revision, reason)| {
        (!entries.iter().any(|entry| {
            (entry.parser, entry.revision, entry.reason) == (parser, revision, reason)
        }))
        .then_some(reason)
    })
}

#[test]
fn prs_001_reading_changes_are_registered_once_and_only_enabled_together() {
    let mut seen = std::collections::BTreeSet::new();
    for entry in CHANGES {
        assert!(seen.insert((entry.parser, entry.revision)));
    }
    let entries = CHANGES.iter().collect::<Vec<_>>();
    assert_eq!(missing_from(&entries), None, "实际判据表缺少读法号");
    for &(parser, revision, _) in REQUIRED {
        assert_eq!(with_pending(|| current(parser)), Some(revision));
    }
}

#[test]
fn prs_001_registration_check_rejects_a_missing_markdown_row() {
    let entries = CHANGES
        .iter()
        .filter(|entry| entry.reason != ReparseReason::MarkdownTables)
        .collect::<Vec<_>>();
    let missing = missing_from(&entries);
    assert_eq!(missing, Some(ReparseReason::MarkdownTables));
    println!("去掉 Markdown 判据行：登记检查发现缺少 Markdown 表格读法号");
}

#[test]
fn prs_001_markdown_separators() {
    for line in [
        "| --- | :---: |",
        " --- | ---:",
        "> > :--- |",
        "| --- |",
        "  > | ---:",
    ] {
        assert!(markdown_separator(line), "{line}");
    }
    for line in ["---", "| abc |", "||", "--- | : |", "a | ---", " | - - |"] {
        assert!(!markdown_separator(line), "{line}");
    }
}

#[test]
fn prs_001_markdown_line_fragments_join_only_when_the_spans_touch() {
    use clairmap_contracts::common::Span;
    let split = |right| {
        let mut lines = MarkdownLines::default();
        lines.block("| --- | :", 3, 3, Some(Span { start: 8, end: 17 }));
        lines.block("---:  ", 3, 3, Some(right));
        lines.found || markdown_separator(&lines.tail)
    };
    assert!(split(Span { start: 17, end: 23 }));
    assert!(!split(Span { start: 19, end: 25 }));
}

#[test]
fn prs_001_markdown_pdf_and_rdp_are_active_in_the_release() {
    assert_eq!(current("clairmap.pdf"), Some(1));
    assert_eq!(current("clairmap.connection"), Some(1));
    assert_eq!(current("clairmap.text"), Some(1));
    assert_eq!(current("clairmap.doc"), None);
}

#[test]
fn acc_413_markdown_ignores_proven_whole_document_fallbacks() {
    let changes = |text: &str| markdown_changes_in(text, &|| false);
    let table = "| 账号 | 口令 |\r\n| --- | --- |\r\n| user | value |\r\n";
    assert!(changes(table));
    for value in [
        "[名称](https://example.test)",
        "![图](img.png)",
        "[名称][ref]",
        "SNMP",
        "MD5",
        "Secret Access Key",
        "00112233445566778899aabbccddeeff",
    ] {
        assert!(
            !changes(&format!("{table}| 要按文字读 | {value} |")),
            "{value}"
        );
    }
    assert!(!changes(&format!("```md\n{table}```\n")));
    assert!(changes(&format!(
        "{table}\n正文 [链接](https://example.test) SNMP"
    )));
    assert!(changes(&format!(
        "```\n| MD5 | 指纹 |\n| - | - |\n```\n\n{table}"
    )));
    assert!(changes(&format!(
        "| 源地址 | 密码 |\n| - |\n| MD5 | hash |\n\n{table}"
    )));
}

#[test]
fn acc_413_markdown_reconstructs_only_located_old_paragraphs() {
    let first = "| 账号 | 口令 |\n| - | - |\n| user | value |\n";
    let second = "| 账号 | MD5 |\n| - | - |\n| user | value |\n";
    let span = |start, text: &str| Span {
        start,
        end: start + text.len() as u32,
    };
    let mut lines = MarkdownLines::default();
    lines.block(first, 1, 3, Some(span(0, first)));
    lines.block(second, 5, 7, Some(span(first.len() as u32 + 1, second)));
    assert!(!lines.changed(&|| false));
    let mut uncertified = MarkdownLines::default();
    uncertified.block(first, 1, 3, None);
    uncertified.block(second, 5, 7, None);
    assert!(uncertified.changed(&|| false));
}
