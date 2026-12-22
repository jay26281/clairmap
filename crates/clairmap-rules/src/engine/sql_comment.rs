//! SQL 里“确定注释掉了”的判断。只看当前块，不记状态。
//!
//! 漏掉真口令比多报一条注释里的示例严重得多，所以只认一种块注释：`/*` 是所在行第一个非空白字符，
//! 同一块里有收尾的 `*/`、收尾在行末，中间没有另一个 `/*`。跨块、行中间起头、没有收尾、可执行注释
//! （`/*!`、`/*M!`），以及字符串或路径里的 `/*` 都不算。整行的 `--`、`#` 注释另按行首判断。

use std::ops::Range;

use clairmap_contracts::ir::BlockKind;

pub(super) fn is_sql_code(kind: &BlockKind) -> bool {
    matches!(kind, BlockKind::Code { language: Some(language) } if language == "sql")
}

/// 当前块里可以确定是注释的区间，从 `/*` 起到 `*/` 止，按起点排列、互不重叠。对文本长度是线性的。
pub(super) fn closed_block_comments(text: &str) -> Vec<Range<usize>> {
    let mut comments: Vec<Range<usize>> = Vec::new();
    // 下一个 `*/` 与下一个 `/*` 的位置，只向后移动。
    let mut close = 0;
    let mut open = 0;
    let mut line_start = 0;
    for line in text.split_inclusive(['\n', '\r']) {
        let first = line_start + (line.len() - line.trim_ascii_start().len());
        line_start += line.len();
        if comments.last().is_some_and(|comment| first < comment.end) {
            continue;
        }
        let Some(body) = text.get(first..).and_then(|rest| rest.strip_prefix("/*")) else {
            continue;
        };
        if body.starts_with('!') || body.starts_with("M!") {
            continue;
        }
        let from = first + 2;
        if close < from {
            let Some(found) = text[from..].find("*/") else {
                break;
            };
            close = from + found;
        }
        if open < from {
            open = text[from..]
                .find("/*")
                .map_or(text.len(), |found| from + found);
        }
        // 中间还有 `/*`（含 `/*/` 这种与收尾共用星号的）：这个开头可能只是路径或字符串里的字符。
        if open <= close {
            continue;
        }
        let end = close + 2;
        let tail = text[end..].split(['\n', '\r']).next().unwrap_or_default();
        if matches!(tail.trim_ascii(), "" | ";") {
            comments.push(first..end);
        }
    }
    comments
}

/// 整个 `span` 落在其中一段注释的 `/*` 与 `*/` 之间时，返回那段注释。
pub(super) fn enclosing(comments: &[Range<usize>], span: Range<usize>) -> Option<&Range<usize>> {
    let after = comments.partition_point(|comment| comment.start < span.start);
    comments[..after]
        .last()
        .filter(|comment| span.start >= comment.start + 2 && span.end + 2 <= comment.end)
}

/// 行首（忽略空白）是 `--` 或 `#`：整行是注释。
pub(super) fn is_line_comment(line: &str) -> bool {
    let line = line.trim_ascii_start();
    line.starts_with("--") || line.starts_with('#')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 标记 `PW` 是不是落在确定的注释里。
    fn dropped(text: &str) -> bool {
        let start = text.find("PW").expect("样例里有标记");
        enclosing(&closed_block_comments(text), start..start + 2).is_some()
    }

    #[test]
    fn ext_008_sql_closed_block_comment_at_line_start_is_certain() {
        for text in [
            "/* PW */",
            "  \t/* PW */  ",
            "/* PW */;\nSELECT 1;",
            "/*\nPW\n*/",
            "/*\r\nPW\r\n*/\r\n",
            "/*\rPW\r*/\r",
            "SELECT 1;\n/** 说明\n * PW\n **/\nSELECT 2;",
            "/* a */\n/*\nPW\n*/",
            "/*+ PW */",
        ] {
            assert!(dropped(text), "{text:?}");
        }
    }

    #[test]
    fn ext_008_sql_uncertain_comment_keeps_the_password() {
        for text in [
            // 没有收尾。
            "/*\nPW",
            // 行中间起头。
            "SELECT 1; /*\nPW\n*/",
            "HOST rm -f /u01/dump/*\nPW\n/* end */",
            "PROMPT /* step 1\nPW\n*/",
            ":!!del /data/bk/*\nPW\n*/",
            // 引号里的定界符。
            "SELECT '/data/*';\nPW\n/* end */",
            "SELECT N'D:\\Backup\\';\nSELECT '/data/*';\nPW\n/* end */",
            // 行首的 `/*` 是折行的路径或多行字符串：后面的 `*/` 属于另一段注释。
            "HOST rm -f -\n/*.tmp\nPW\n/* end */",
            "INSERT INTO t VALUES ('a\n/* b');\nPW\n/* end */",
            "/*/\nPW\n/*/*/",
            // 收尾后面同一行还有内容。
            "/*\nPW\n*/ SELECT 1;",
            "HOST rm -f -\n/*.tmp\nPW\nSELECT '*/5 * * * *';",
            // MySQL、MariaDB 会执行。
            "/*!50706\nPW\n*/",
            "/*M!100100\nPW\n*/",
            "/*! PW */",
            // 注释先关掉了。
            "/* 提示 */ PW",
            "/*+ hint */\nPW",
            "/*\n header\n*/\nPW",
        ] {
            assert!(!dropped(text), "{text:?}");
        }
        // 值跨过收尾。
        let text = "/*\nPW*/";
        assert!(enclosing(&closed_block_comments(text), 3..7).is_none());
    }

    #[test]
    fn ext_008_sql_comment_scan_is_linear_on_many_openers() {
        let text = "/*\n".repeat(200_000);
        assert!(closed_block_comments(&text).is_empty());
        let nested = format!("{}*/", "/*\n".repeat(200_000));
        assert_eq!(closed_block_comments(&nested).len(), 1);
    }

    #[test]
    fn ext_008_sql_line_comment_starts_the_line() {
        assert!(is_line_comment("  -- CREATE LOGIN a"));
        assert!(is_line_comment("# CREATE LOGIN a"));
        assert!(is_line_comment("#CREATE LOGIN a"));
        assert!(!is_line_comment("SELECT 1; -- CREATE LOGIN a"));
        assert!(!is_line_comment("CREATE LOGIN a"));
    }
}
