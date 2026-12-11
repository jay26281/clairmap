//! D140 的字符位置编码。每个标量恰好一个 ASCII 词元，SQLite 不解释用户文本。

use std::fmt::Write;
use std::ops::Range;

use clairmap_contracts::search::{
    QUERY_MAX_BYTES as QUERY_BYTES, QUERY_MAX_SCALARS as QUERY_SCALARS,
};
const WINDOW: usize = 8192;
const STRIDE: usize = WINDOW - (QUERY_SCALARS - 1);

pub(crate) fn valid(query: &str) -> bool {
    valid_words(query) && !query.contains(['\r', '\n'])
}

pub(super) fn valid_words(query: &str) -> bool {
    query.len() <= QUERY_BYTES
        && query.chars().count() <= QUERY_SCALARS
        && !query.trim().is_empty()
        && !query.contains('\0')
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

pub(super) struct Words<'a>(Vec<&'a str>);

impl<'a> Words<'a> {
    pub(super) fn new(query: &'a str) -> Self {
        Self(query.split_whitespace().collect())
    }

    pub(super) fn expression(&self) -> String {
        self.0
            .iter()
            .map(|word| phrase(word))
            .collect::<Vec<_>>()
            .join(" AND ")
    }

    pub(super) fn location(&self, raw: &str) -> Option<Range<usize>> {
        let mut locations = self.0.iter().map(|word| find(raw, word));
        let mut span = locations.next()??;
        let mut first = span.clone();
        for hit in locations {
            let hit = hit?;
            if hit.start < first.start {
                first = hit.clone();
            }
            span.start = span.start.min(hit.start);
            span.end = span.end.max(hit.end);
        }
        // 保留有界片段。相距太远时，仍核过全部词，定位在最先出现的词。
        if raw[span.clone()]
            .chars()
            .take(super::query::EXCERPT_SCALARS + 1)
            .count()
            > super::query::EXCERPT_SCALARS
        {
            return Some(first);
        }
        Some(span)
    }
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
