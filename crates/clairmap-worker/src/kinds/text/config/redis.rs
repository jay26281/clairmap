//! Redis 配置按首个空白切开指令和参数，保留参数的原文与区间。

use clairmap_contracts::ir::{FieldRecordKind, TextEncoding};

use super::common::{self, Collected, KeyPath, LineIndex};

mod directives;

#[cfg(test)]
mod tests;

/// 与取到的编码探测前缀使用同一上限，能核对含完整注释的官方模板。
const MAX_INPUT_BYTES: usize = 1024 * 1024;

pub(in crate::kinds::text) fn matches_input(
    head: &[u8],
    encoding: TextEncoding,
    input_len: u64,
) -> bool {
    if head.len() as u64 != input_len || head.len() > MAX_INPUT_BYTES {
        return false;
    }
    let decoded = common::decode(head, encoding);
    !decoded.invalid && scan(&decoded.text, |_, _, _| {})
}

pub(super) fn line_ends(text: &str) -> impl Iterator<Item = usize> {
    lines(text)
        .scan(0, |offset, line| {
            *offset += line.len();
            Some((*offset, line))
        })
        .filter_map(|(end, line)| line.ends_with(['\r', '\n']).then_some(end))
}

fn lines(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let end = text.find(['\r', '\n']).map_or(text.len(), |index| {
            index
                + if text[index..].starts_with("\r\n") {
                    2
                } else {
                    1
                }
        });
        let (line, rest) = text.split_at(end);
        text = rest;
        Some(line)
    })
}

fn scan(text: &str, mut visit: impl FnMut(usize, &str, Option<(&str, &str)>)) -> bool {
    let mut has_password = false;
    let mut has_evidence = false;
    let mut daemon = directives::DaemonListener::default();
    let mut offset = 0;
    for raw in lines(text) {
        // Redis 的 config.c/loadServerConfigFromString 只裁去这些 ASCII 字符。
        const LINE_WHITESPACE: [char; 4] = [' ', '\t', '\r', '\n'];
        let unindented = raw.trim_start_matches(LINE_WHITESPACE);
        let line = unindented.trim_end_matches(LINE_WHITESPACE);
        let start = offset + raw.len() - unindented.len();
        offset += raw.len();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('#') {
            visit(start, line, None);
            continue;
        }
        // Redis 7.x 的部分多参数指令允许零个参数。
        let (key, value) = line.split_once([' ', '\t']).unwrap_or((line, ""));
        let value = value.trim();
        // 等号开头或单独的冒号是明确赋值。保留值内部的分隔符与 IPv6 的双冒号。
        if value.starts_with('=')
            || value
                .strip_prefix(':')
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            return false;
        }
        let Some(role) = directives::validate(key, value) else {
            return false;
        };
        has_password |= role == directives::Role::Password;
        has_evidence |= role == directives::Role::Evidence;
        if !has_evidence {
            daemon.observe(key, value);
        }
        visit(start, line, Some((key, value)));
    }
    has_password && (has_evidence || daemon.supplies_evidence())
}

pub(super) fn parse(text: &str, lines: &LineIndex, out: &mut Collected) -> bool {
    scan(text, |start, line, directive| {
        // 值和注释仍沿用原来的正文区间，保留参数两侧的空白处理。
        let end = start + line.trim_end().len();
        if let Some((key, value)) = directive {
            let value_start = end - value.len();
            let mut path = KeyPath::default();
            path.set_record(FieldRecordKind::Section, 0);
            path.push(key);
            out.coverage.mark(start..value_start);
            common::emit_leaf(out, lines, &path, value, value_start, end);
        } else {
            let comment = line[1..].trim();
            out.coverage.mark(start..start + 1);
            if !comment.is_empty() {
                out.comment(comment, end - comment.len(), end, lines);
            }
        }
    })
}
