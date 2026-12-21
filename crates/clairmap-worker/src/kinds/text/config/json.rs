//! JSON（`clairmap.config`）：自写的事件式词法器（ADR-0035 D57 第 1 点：要逐值的字节位置，`serde_json` 给不出）。
//!
//! 不建树、不递归：一个显式栈记录对象 / 数组的层级与当前键，每遇到一个叶子就记一个 `key_value`。
//! 语法错误、超过 [`CONFIG_MAX_DEPTH`]、字符串里的代理项不合法、数字不合 JSON：都是失败（整份退回行组分块）。
//! 字符串按 JSON 转义解出（`\uXXXX` 合成一个字符；不合法的代理项是失败），其余值的文本就是原文切片。
//! 顶层的标量（`"x"`、`1`）也记一个键值，键为空串。
//! 没有叶子的命名容器以原文作为值，保留它的键路径和定位。
//!
//! JSON 没有注释，所以不产出注释块。

use super::CONFIG_MAX_DEPTH;
use super::common;
use super::common::{Collected, KeyPath, LineIndex};
use clairmap_contracts::ir::FieldRecordKind;

/// 栈的一层（只用来数深度与校验括号配对）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    Object,
    Array,
}

pub(crate) fn parse(text: &str, lines: &LineIndex, out: &mut Collected) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut stack: Vec<Frame> = Vec::with_capacity(16);
    let mut path = KeyPath::default();
    skip_ws(bytes, &mut i);
    if !value(text, bytes, &mut i, lines, out, &mut stack, &mut path) {
        return false;
    }
    skip_ws(bytes, &mut i);
    i == bytes.len()
}

fn skip_ws(bytes: &[u8], i: &mut usize) {
    while matches!(bytes.get(*i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        *i += 1;
    }
}

/// 从 `i` 读一个值（`i` 已在值的位置）。容器压栈、读完弹栈。
fn value(
    text: &str,
    bytes: &[u8],
    i: &mut usize,
    lines: &LineIndex,
    out: &mut Collected,
    stack: &mut Vec<Frame>,
    path: &mut KeyPath,
) -> bool {
    let start = *i;
    match bytes.get(*i) {
        Some(b'{') => {
            let previous = path.set_record(FieldRecordKind::Object, start);
            let result = object(text, bytes, i, lines, out, stack, path);
            path.restore_record(previous);
            result
        }
        Some(b'[') => array(text, bytes, i, lines, out, stack, path),
        Some(b'"') => {
            if !skip_string(bytes, i) {
                return false;
            }
            let decoded = decode_string(text, start, *i);
            common::emit_leaf(out, lines, path, &decoded, start, *i);
            true
        }
        Some(b't') => literal(bytes, i, lines, out, path, b"true"),
        Some(b'f') => literal(bytes, i, lines, out, path, b"false"),
        Some(b'n') => literal(bytes, i, lines, out, path, b"null"),
        Some(b'-') | Some(b'0'..=b'9') => {
            if !number(bytes, i) {
                return false;
            }
            common::emit_leaf(out, lines, path, &text[start..*i], start, *i);
            true
        }
        _ => false,
    }
}

fn literal(
    bytes: &[u8],
    i: &mut usize,
    lines: &LineIndex,
    out: &mut Collected,
    path: &KeyPath,
    word: &[u8],
) -> bool {
    if !bytes[*i..].starts_with(word) {
        return false;
    }
    let start = *i;
    *i += word.len();
    let word = std::str::from_utf8(word).unwrap_or("");
    common::emit_leaf(out, lines, path, word, start, *i);
    true
}

fn number(bytes: &[u8], i: &mut usize) -> bool {
    let mut j = *i;
    if bytes.get(j) == Some(&b'-') {
        j += 1;
    }
    match bytes.get(j) {
        Some(b'0') => j += 1,
        Some(b'1'..=b'9') => {
            while matches!(bytes.get(j), Some(b'0'..=b'9')) {
                j += 1;
            }
        }
        _ => return false,
    }
    if bytes.get(j) == Some(&b'.') {
        j += 1;
        if !matches!(bytes.get(j), Some(b'0'..=b'9')) {
            return false;
        }
        while matches!(bytes.get(j), Some(b'0'..=b'9')) {
            j += 1;
        }
    }
    if matches!(bytes.get(j), Some(b'e') | Some(b'E')) {
        j += 1;
        if matches!(bytes.get(j), Some(b'+') | Some(b'-')) {
            j += 1;
        }
        if !matches!(bytes.get(j), Some(b'0'..=b'9')) {
            return false;
        }
        while matches!(bytes.get(j), Some(b'0'..=b'9')) {
            j += 1;
        }
    }
    *i = j;
    true
}

/// 跳过一个字符串（`i` 指向开头的 `"`），返回时 `i` 在结尾的 `"` 之后。
fn skip_string(bytes: &[u8], i: &mut usize) -> bool {
    *i += 1;
    loop {
        match bytes.get(*i) {
            Some(b'"') => {
                *i += 1;
                return true;
            }
            Some(b'\\') => match bytes.get(*i + 1) {
                Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => *i += 2,
                Some(b'u') => {
                    if !hex4(bytes, *i + 2) {
                        return false;
                    }
                    let unit = hex_value(bytes, *i + 2);
                    if (0xD800..0xDC00).contains(&unit) {
                        // 高代理后必须跟 `\uDC00–DFFF`
                        if bytes.get(*i + 6) != Some(&b'\\') || bytes.get(*i + 7) != Some(&b'u') {
                            return false;
                        }
                        if !hex4(bytes, *i + 8)
                            || !(0xDC00..0xE000).contains(&hex_value(bytes, *i + 8))
                        {
                            return false;
                        }
                        *i += 12;
                    } else if (0xDC00..0xE000).contains(&unit) {
                        return false;
                    } else {
                        *i += 6;
                    }
                }
                _ => return false,
            },
            // 控制字符必须转义
            Some(0..=0x1F) | None => return false,
            Some(_) => *i += 1,
        }
    }
}

fn hex4(bytes: &[u8], at: usize) -> bool {
    bytes
        .get(at..at + 4)
        .is_some_and(|h| h.iter().all(|b| b.is_ascii_hexdigit()))
}

fn hex_value(bytes: &[u8], at: usize) -> u16 {
    let mut v = 0u16;
    for b in bytes.get(at..at + 4).unwrap_or(&[]) {
        let digit = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => 0,
        };
        v = (v << 4) | u16::from(digit);
    }
    v
}

/// 解出一个字符串字面量（`[start, end)` 含两端的引号）。调用前 `skip_string` 已校验过。
fn decode_string(text: &str, start: usize, end: usize) -> String {
    let raw = text.get(start + 1..end - 1).unwrap_or("");
    if !raw.contains('\\') {
        return raw.to_owned();
    }
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\\' {
            let ch = raw[i..].chars().next().unwrap_or('\u{FFFD}');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        match bytes.get(i + 1) {
            Some(b'"') => out.push('"'),
            Some(b'\\') => out.push('\\'),
            Some(b'/') => out.push('/'),
            Some(b'b') => out.push('\u{8}'),
            Some(b'f') => out.push('\u{c}'),
            Some(b'n') => out.push('\n'),
            Some(b'r') => out.push('\r'),
            Some(b't') => out.push('\t'),
            Some(b'u') => {
                let unit = hex_value(bytes, i + 2);
                if (0xD800..0xDC00).contains(&unit) {
                    let low = hex_value(bytes, i + 8);
                    let c =
                        0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                    out.push(char::from_u32(c).unwrap_or('\u{FFFD}'));
                    i += 12;
                    continue;
                }
                out.push(char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}'));
                i += 6;
                continue;
            }
            _ => out.push('\u{FFFD}'),
        }
        i += 2;
    }
    out
}

fn object(
    text: &str,
    bytes: &[u8],
    i: &mut usize,
    lines: &LineIndex,
    out: &mut Collected,
    stack: &mut Vec<Frame>,
    path: &mut KeyPath,
) -> bool {
    if stack.len() >= CONFIG_MAX_DEPTH {
        return false;
    }
    stack.push(Frame::Object);
    *i += 1;
    skip_ws(bytes, i);
    if bytes.get(*i) == Some(&b'}') {
        *i += 1;
        stack.pop();
        return true;
    }
    let mut aliases = 0u32;
    let mut values = 0u32;
    let mut label = None;
    let mut paired_value = None;
    loop {
        skip_ws(bytes, i);
        if bytes.get(*i) != Some(&b'"') {
            return false;
        }
        let key_start = *i;
        if !skip_string(bytes, i) {
            return false;
        }
        let key_end = *i;
        let key = decode_string(text, key_start, *i);
        skip_ws(bytes, i);
        if bytes.get(*i) != Some(&b':') {
            return false;
        }
        *i += 1;
        skip_ws(bytes, i);
        let value_start = *i;
        let first = out.blocks.len();
        let before = out.accounted_blocks();
        let is_string = bytes.get(*i) == Some(&b'"');
        path.push(&key);
        if !value(text, bytes, i, lines, out, stack, path) {
            return false;
        }
        // 没有任何叶子的命名容器也要保留键和容器原文。
        if out.accounted_blocks() == before {
            common::emit_leaf(out, lines, path, &text[value_start..*i], value_start, *i);
        }
        out.coverage.mark(key_start..key_end);
        path.pop();
        let direct = (is_string && out.blocks.len() == first + 1).then_some(first);
        match key.as_str() {
            "key" | "name" => {
                aliases += 1;
                label = direct;
            }
            "value" => {
                values += 1;
                paired_value = direct;
            }
            _ => {}
        }
        skip_ws(bytes, i);
        match bytes.get(*i) {
            Some(b',') => *i += 1,
            Some(b'}') => {
                if aliases == 1
                    && values == 1
                    && let (Some(label), Some(value)) = (label, paired_value)
                {
                    out.pair(label, value);
                }
                *i += 1;
                stack.pop();
                return true;
            }
            _ => return false,
        }
    }
}

fn array(
    text: &str,
    bytes: &[u8],
    i: &mut usize,
    lines: &LineIndex,
    out: &mut Collected,
    stack: &mut Vec<Frame>,
    path: &mut KeyPath,
) -> bool {
    if stack.len() >= CONFIG_MAX_DEPTH {
        return false;
    }
    stack.push(Frame::Array);
    *i += 1;
    skip_ws(bytes, i);
    if bytes.get(*i) == Some(&b']') {
        *i += 1;
        stack.pop();
        return true;
    }
    let mut index = 0usize;
    loop {
        skip_ws(bytes, i);
        let previous = path.set_record(FieldRecordKind::ArrayElement, *i);
        path.push_index(index);
        if !value(text, bytes, i, lines, out, stack, path) {
            return false;
        }
        path.pop();
        path.restore_record(previous);
        index = index.saturating_add(1);
        skip_ws(bytes, i);
        match bytes.get(*i) {
            Some(b',') => *i += 1,
            Some(b']') => {
                *i += 1;
                stack.pop();
                return true;
            }
            _ => return false,
        }
    }
}
