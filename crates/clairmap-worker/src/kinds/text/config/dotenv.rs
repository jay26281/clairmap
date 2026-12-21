//! `.env`（`clairmap.config`）：自写，按 dotenv 的常见语法：
//!
//! - `KEY=value`、`export KEY=value`（`export` 前缀去掉）；键两端的空白去掉；
//! - 值：两端的空白去掉；成对的双引号或单引号去掉（双引号里的 `\\n`、`\\r`、`\\t`、`\\"`、`\\\\` 解出，单引号里的原样）；
//! - 注释：行首（去空白后）的 `#`；引号外的行内 ` #` 也是注释；
//! - 没有分隔符的行：值为空串的键；整个文件一个键都没有才算失败（调用方退回行组分块）；
//! - 键路径：与别的格式一致，键名里的点当作路径分隔（`A.B=1` → `A.B`，显示不变）；没有点的键就是它自己。

use super::common::{self, Collected, LineIndex};

pub(crate) fn parse(text: &str, lines: &LineIndex, out: &mut Collected) -> bool {
    let bytes = text.as_bytes();
    let mut pos = 0usize;
    let mut keys = 0usize;
    while pos < bytes.len() {
        let line_start = pos;
        let line_end = eol(bytes, pos);
        pos = next_line(bytes, line_end);
        let mut i = line_start;
        while i < line_end && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if i >= line_end {
            continue;
        }
        if bytes[i] == b'#' {
            let content = String::from_utf8_lossy(&bytes[i + 1..line_end]).into_owned();
            out.coverage.mark(i..i + 1);
            out.comment(content.trim(), i + 1, line_end, lines);
            continue;
        }
        let line = String::from_utf8_lossy(&bytes[i..line_end]).into_owned();
        // `export ` 前缀去掉；`lead` 是键在源文件里的起点
        let stripped = line
            .strip_prefix("export ")
            .map_or(line.as_str(), str::trim_start);
        let lead = i + (line.as_str().len() - stripped.trim_start().len());
        let line = stripped;
        let Some(at) = line.find('=') else {
            // 没有等号：整行当键（值空）
            let key = line.trim().to_owned();
            if key.is_empty() {
                continue;
            }
            emit(out, lines, &key, "", lead, line_end);
            out.coverage.mark(i..line_end);
            keys += 1;
            continue;
        };
        let key = line[..at].trim().to_owned();
        let value_raw = line[at + 1..].trim();
        let quoted_end = quoted_end(value_raw);
        let (value, span_len) = if let Some(end) = quoted_end {
            let inner = &value_raw[1..end - 1];
            let decoded = if value_raw.starts_with('"') {
                unescape_double(inner)
            } else {
                inner.to_owned()
            };
            (decoded, end)
        } else {
            let cut = value_raw
                .find(" #")
                .or_else(|| value_raw.find("\t#"))
                .unwrap_or(value_raw.len());
            let value = value_raw[..cut].trim_end();
            (value.to_owned(), value.len())
        };
        let value_start =
            lead + at + 1 + (line[at + 1..].len() - line[at + 1..].trim_start().len());
        // 引号去掉后值的文本不含引号，但 span 仍覆盖带引号的原文（值在源文件里的样子）
        let value_end = value_start + span_len;
        emit(
            out,
            lines,
            &key,
            &value,
            value_start,
            value_end.min(line_end),
        );
        out.coverage.mark(i..value_start);
        if quoted_end.is_some() {
            let tail = &value_raw[span_len..];
            if let Some(comment) = tail.trim_start().strip_prefix('#') {
                let start = value_end + tail.len() - tail.trim_start().len();
                out.comment(tail.trim_start(), start, start + 1 + comment.len(), lines);
            }
        }
        keys += 1;
    }
    keys > 0
}

/// 引号后的空白及注释不属于值的源区间。
fn quoted_end(raw: &str) -> Option<usize> {
    let mut bytes = raw.bytes();
    let quote = bytes.next().filter(|ch| matches!(ch, b'"' | b'\''))?;
    let mut escaped = false;
    for (index, byte) in bytes.enumerate() {
        if escaped {
            escaped = false;
        } else if byte == b'\\' && quote == b'"' {
            escaped = true;
        } else if byte == quote {
            let end = index + 2;
            let suffix = &raw[end..];
            return (suffix.is_empty()
                || (suffix.starts_with(char::is_whitespace)
                    && suffix.trim_start().starts_with('#')))
            .then_some(end);
        }
    }
    None
}

fn emit(out: &mut Collected, lines: &LineIndex, key: &str, value: &str, start: usize, end: usize) {
    let path = key.split('.').map(|s| s.to_owned()).collect::<Vec<_>>();
    common::emit_leaf(
        out,
        lines,
        &common::KeyPath::from_segments(&path),
        value,
        start,
        end,
    );
}

/// 双引号里的转义：`\\n`、`\\r`、`\\t`、`\\f`、`\\b`、`\\"`、`\\\\`、`\\$`；别的 `\\x` 照 `\\x` 留。
fn unescape_double(raw: &str) -> String {
    if !raw.contains('\\') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.peek().copied() {
            Some('n') => {
                out.push('\n');
                chars.next();
            }
            Some('r') => {
                out.push('\r');
                chars.next();
            }
            Some('t') => {
                out.push('\t');
                chars.next();
            }
            Some('f') => {
                out.push('\u{c}');
                chars.next();
            }
            Some('b') => {
                out.push('\u{8}');
                chars.next();
            }
            Some('"') => {
                out.push('"');
                chars.next();
            }
            Some('\\') => {
                out.push('\\');
                chars.next();
            }
            Some('$') => {
                out.push('$');
                chars.next();
            }
            _ => out.push('\\'),
        }
    }
    out
}

fn eol(bytes: &[u8], start: usize) -> usize {
    let mut j = start;
    while j < bytes.len() && bytes[j] != b'\n' {
        j += 1;
    }
    if j > start && bytes[j - 1] == b'\r' {
        j -= 1;
    }
    j
}

fn next_line(bytes: &[u8], line_end: usize) -> usize {
    if line_end < bytes.len() {
        line_end + 1
    } else {
        bytes.len()
    }
}
