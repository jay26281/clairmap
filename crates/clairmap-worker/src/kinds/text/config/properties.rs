//! Java properties（`clairmap.config`）：自写，按 `java.util.Properties` 的行式语法：
//!
//! - `key=value`、`key:value`、`key value`：第一个未转义的 `=`、`:` 或空白是分隔符；
//! - 注释：行首（去空白后）的 `#` 或 `!`；
//! - 续行：行尾奇数个反斜杠时下一行接上（下一行开头的空白去掉）；
//! - 转义：键与值里的 `\t \n \r \f \\ \: \=` 与 `\uXXXX` 解出；别的 `\x` 照 `x`；
//! - 没有分隔符的行是值为空串的键；整个文件一个键都没有才算失败（调用方退回行组分块）。
//!
//! 键路径：键名里的点当作路径分隔（`spring.datasource.url` → 三段）——显示成同一个字符串，但与别的格式一致地分层。

use super::common::{self, Collected, LineIndex};
use clairmap_contracts::ir::FieldRecordKind;

pub(crate) fn parse(text: &str, lines: &LineIndex, out: &mut Collected) -> bool {
    let bytes = text.as_bytes();
    let mut pos = 0usize;
    let mut keys = 0usize;
    while pos < bytes.len() {
        let mut i = pos;
        let line_end = eol(bytes, pos);
        pos = next_line(bytes, line_end);
        while i < line_end && (bytes[i] == b' ' || bytes[i] == b'\t' || bytes[i] == b'\x0c') {
            i += 1;
        }
        if i >= line_end {
            continue;
        }
        if bytes[i] == b'#' || bytes[i] == b'!' {
            let content = String::from_utf8_lossy(&bytes[i + 1..line_end]).into_owned();
            out.coverage.mark(i..i + 1);
            out.comment(content.trim(), i + 1, line_end, lines);
            continue;
        }
        // 逻辑行：行尾是奇数个反斜杠时，下一行去掉行首空白后接上
        let mut logical: Vec<u8> = Vec::new();
        let mut start = i;
        let mut end = line_end;
        let logical_end;
        loop {
            let mut trailing = 0usize;
            while end > start && bytes[end - 1] == b'\\' {
                trailing += 1;
                end -= 1;
            }
            let odd = trailing % 2 == 1;
            let content_end = end + trailing - usize::from(odd);
            logical.extend_from_slice(&bytes[start..content_end]);
            if !odd || pos >= bytes.len() {
                if odd {
                    // 文件在续行上结束：那个反斜杠是最后一个字节
                }
                logical_end = content_end;
                break;
            }
            let next_end = eol(bytes, pos);
            let mut k = pos;
            while k < next_end && (bytes[k] == b' ' || bytes[k] == b'\t' || bytes[k] == b'\x0c') {
                k += 1;
            }
            start = k;
            end = next_end;
            pos = next_line(bytes, next_end);
        }
        let logical = String::from_utf8_lossy(&logical).into_owned();
        let Some((key_raw, value_raw, value_offset)) = split_kv(&logical) else {
            continue;
        };
        let key = unescape(key_raw);
        let value = unescape(value_raw);
        let mut path = common::KeyPath::default();
        path.set_record(FieldRecordKind::Section, 0);
        for segment in key.split('.') {
            path.push(segment);
        }
        // 值的起点：逻辑行起点加值的偏移（续行的值跨多行时 end 用逻辑行结束处）
        let value_start = i + value_offset;
        common::emit_leaf(
            out,
            lines,
            &path,
            &value,
            value_start,
            logical_end.max(value_start),
        );
        out.coverage.mark(i..pos);
        keys += 1;
    }
    keys > 0
}

/// 第一个未转义的 `=`、`:` 或空白处分开；返回（键的原文、值的原文、值在行里的偏移）。
fn split_kv(line: &str) -> Option<(&str, &str, usize)> {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'=' | b':' => {
                // 分隔符前的空白也去掉
                let mut k = i;
                while k > 0 && (bytes[k - 1] == b' ' || bytes[k - 1] == b'\t') {
                    k -= 1;
                }
                let mut v = i + 1;
                while v < bytes.len()
                    && (bytes[v] == b' ' || bytes[v] == b'\t' || bytes[v] == b'\x0c')
                {
                    v += 1;
                }
                return Some((&line[..k], &line[v..], v));
            }
            b' ' | b'\t' | b'\x0c' => {
                let mut v = i;
                while v < bytes.len()
                    && (bytes[v] == b' '
                        || bytes[v] == b'\t'
                        || bytes[v] == b'\x0c'
                        || bytes[v] == b'='
                        || bytes[v] == b':')
                {
                    v += 1;
                }
                return Some((&line[..i], &line[v..], v));
            }
            _ => i += 1,
        }
    }
    Some((line, "", line.len()))
}

/// 解 properties 转义。
fn unescape(raw: &str) -> String {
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
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('f') => out.push('\u{c}'),
            Some('u') => {
                let mut v = 0u32;
                for _ in 0..4 {
                    match chars.next().and_then(|h| h.to_digit(16)) {
                        Some(d) => v = v * 16 + d,
                        None => break,
                    }
                }
                out.push(char::from_u32(v).unwrap_or('\u{FFFD}'));
            }
            Some(other) => out.push(other),
            None => out.push('\\'),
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
    match &bytes[line_end..] {
        [b'\r', b'\n', ..] => line_end + 2,
        [b'\n', ..] => line_end + 1,
        _ => bytes.len(),
    }
}
