use super::*;

const REQUIRED: &[(&str, i64, ReparseReason)] = &[
    ("clairmap.text", 1, ReparseReason::MarkdownTables),
    ("clairmap.doc", 1, ReparseReason::LegacyWordTables),
    ("clairmap.pdf", 1, ReparseReason::PdfPasswordState),
    ("clairmap.connection", 1, ReparseReason::RdpPasswordState),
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
fn prs_001_old_connection_and_pdf_metadata_only() {
    let rdp = BlockKind::Metadata {
        name: "rdp.password 51".into(),
    };
    let pdf = BlockKind::Metadata {
        name: "pdf.encryption.user_password".into(),
    };
    assert!(old_password_key(
        ReparseReason::RdpPasswordState,
        &rdp,
        RDP_OLD_VALUE
    ));
    assert!(!old_password_key(
        ReparseReason::RdpPasswordState,
        &rdp,
        "other"
    ));
    assert!(old_password_key(
        ReparseReason::PdfPasswordState,
        &pdf,
        "candidate"
    ));
    assert!(!old_password_key(
        ReparseReason::PdfPasswordState,
        &BlockKind::KeyValue {
            key: "pdf.encryption.user_password".into()
        },
        "candidate"
    ));
}

#[test]
fn prs_001_partial_word_is_a_candidate() {
    assert!(uncertain_word(&[QualityFlag::Truncated], 0, false));
    assert!(uncertain_word(&[QualityFlag::PartialFailure], 0, false));
    assert!(uncertain_word(&[], 0, true));
    assert!(!uncertain_word(&[], 0, false));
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
