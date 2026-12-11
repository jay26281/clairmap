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

const SYNONYMS: &[&[&str]] = &[&["口令", "密码", "password", "passwd", "pass", "pwd"]];
pub(super) const MAX_GROUPS: usize = 8;

#[derive(PartialEq)]
enum Group<'a> {
    Literal(String),
    Synonyms(&'a [&'a str]),
}

pub(super) struct Words(Vec<Group<'static>>);

impl Words {
    pub(super) fn new(query: &str) -> Option<Self> {
        let mut groups = Vec::new();
        for word in query.split_whitespace() {
            let group = SYNONYMS
                .iter()
                .copied()
                .find(|set| set.iter().any(|item| item.eq_ignore_ascii_case(word)))
                .map_or_else(
                    || Group::Literal(word.to_ascii_lowercase()),
                    Group::Synonyms,
                );
            if !groups.contains(&group) {
                groups.push(group);
            }
        }
        (!groups.is_empty() && groups.len() <= MAX_GROUPS).then_some(Self(groups))
    }

    pub(super) fn mask(&self) -> u16 {
        (1 << self.0.len()) - 1
    }

    pub(super) fn expression(&self) -> String {
        self.0
            .iter()
            .map(|group| match group {
                Group::Literal(word) => phrase(word),
                Group::Synonyms(words) => words
                    .iter()
                    .map(|word| phrase(word))
                    .collect::<Vec<_>>()
                    .join(" OR "),
            })
            .collect::<Vec<_>>()
            .join(" OR ")
    }

    pub(super) fn locations(&self, raw: &str) -> Vec<(Range<usize>, u16)> {
        let mut matches: Vec<_> = self
            .0
            .iter()
            .enumerate()
            .filter_map(|(index, group)| {
                let range = match group {
                    Group::Literal(word) => find(raw, word),
                    Group::Synonyms(words) => words
                        .iter()
                        .filter_map(|word| find(raw, word))
                        .min_by_key(|range| (range.start, std::cmp::Reverse(range.len()))),
                }?;
                Some((range, 1 << index))
            })
            .collect();
        matches.sort_by_key(|(range, _)| range.start);
        let mut windows: Vec<(Range<usize>, u16)> = Vec::new();
        for (range, group) in matches {
            if let Some((last, groups)) = windows.last_mut() {
                let end = last.end.max(range.end);
                if raw[last.start..end]
                    .chars()
                    .take(super::query::EXCERPT_SCALARS + 1)
                    .count()
                    <= super::query::EXCERPT_SCALARS
                {
                    last.end = end;
                    *groups |= group;
                    continue;
                }
            }
            windows.push((range, group));
        }
        windows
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sch_001_llm_005_qa_project_text_synonyms_form_one_group() {
        let words = Words::new("柜台\t口令　PASSWORD 密码").unwrap();
        assert_eq!(words.mask(), 0b11);
        for term in ["口令", "密码", "Password", "PASSWD", "pass", "pwd"] {
            let text = format!("柜台 {term}");
            let groups = words.locations(&text);
            assert_eq!(groups, [(0..text.len(), 0b11)]);
        }
        assert_eq!(words.locations("密码"), [(0.."密码".len(), 0b10)]);
        assert!(Words::new("a b c d e f g h i").is_none());
    }
}
