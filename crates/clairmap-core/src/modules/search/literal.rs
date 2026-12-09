//! D140 的字符位置编码。每个标量恰好一个 ASCII 词元，SQLite 不解释用户文本。

use std::fmt::Write;
use std::ops::Range;

use clairmap_contracts::search::{
    QUERY_MAX_BYTES as QUERY_BYTES, QUERY_MAX_SCALARS as QUERY_SCALARS,
};
const WINDOW: usize = 8192;
const STRIDE: usize = WINDOW - (QUERY_SCALARS - 1);

pub(crate) fn valid(query: &str) -> bool {
    query.len() <= QUERY_BYTES
        && query.chars().count() <= QUERY_SCALARS
        && !query.trim().is_empty()
        && !query.contains(['\0', '\r', '\n'])
}

pub(super) fn encode(text: &str) -> String {
    let mut tokens = String::with_capacity(text.len() * 8);
    for ch in text.chars() {
        if !tokens.is_empty() {
            tokens.push(' ');
        }
        let _ = write!(tokens, "u{:06x}", u32::from(ch.to_ascii_lowercase()));
    }
    tokens
}

pub(super) fn phrase(query: &str) -> String {
    format!("\"{}\"", encode(query))
}

/// 返回当前窗的边界及后继窗的起点；只有确实还有未覆盖文字时才返回后继。
pub(super) fn window(text: &str) -> (usize, Option<usize>) {
    let mut next = None;
    for (n, (byte, _)) in text.char_indices().enumerate() {
        if n == STRIDE {
            next = Some(byte);
        }
        if n == WINDOW {
            return (byte, next);
        }
    }
    (text.len(), None)
}

pub(super) fn find(text: &str, query: &str) -> Option<Range<usize>> {
    if query.is_empty() {
        return None;
    }
    text.as_bytes()
        .windows(query.len())
        .position(|bytes| bytes.eq_ignore_ascii_case(query.as_bytes()))
        .map(|start| start..start + query.len())
}
