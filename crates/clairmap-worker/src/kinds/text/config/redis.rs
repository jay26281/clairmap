//! Redis 配置按首个空白切开指令和参数，参数内的冒号、等号和反斜杠都留在原文里。

use std::collections::BTreeSet;

use clairmap_contracts::ir::FieldRecordKind;

use super::common::{self, Collected, KeyPath, LineIndex};

/// 需有效的 requirepass 加两种不同的 Redis 专用指令。port 可核对形状，单靠通用的端口配置不能作佐证。
pub(in crate::kinds::text) fn looks_like_conf<'a>(lines: impl Iterator<Item = &'a str>) -> bool {
    let mut found = BTreeSet::new();
    for (key, value) in lines.filter_map(directive) {
        let key = key.to_ascii_lowercase();
        let valid = match key.as_str() {
            "requirepass" | "masterauth" => single_argument(value),
            "appendonly" | "protected-mode" => one_of(value, &["yes", "no"]),
            "appendfsync" => one_of(value, &["always", "everysec", "no"]),
            "databases" => value.parse::<u32>().is_ok_and(|number| number > 0),
            "dbfilename" => {
                single_argument(value) && value.trim_matches(['\'', '"']).ends_with(".rdb")
            }
            "maxmemory" => memory_size(value),
            "maxmemory-policy" => one_of(
                value,
                &[
                    "volatile-lru",
                    "allkeys-lru",
                    "volatile-lfu",
                    "allkeys-lfu",
                    "volatile-random",
                    "allkeys-random",
                    "volatile-ttl",
                    "noeviction",
                ],
            ),
            "replicaof" => replica(value),
            "port" if !port(value) => return false,
            _ => false,
        };
        if valid {
            found.insert(key);
        }
    }
    found.contains("requirepass") && found.len() >= 3
}

fn directive(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.trim().split_once(char::is_whitespace)?;
    let value = value.trim_start();
    (key.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')))
    .then_some((key, value))
}

fn single_argument(value: &str) -> bool {
    let Some(&quote) = value.as_bytes().first() else {
        return false;
    };
    if !matches!(quote, b'\'' | b'"') {
        return !value.contains(char::is_whitespace);
    }
    // 成对引号可以包住一个带空白的参数，闭引号之后不能再接参数。
    let mut escaped = false;
    for (index, &byte) in value.as_bytes().iter().enumerate().skip(1) {
        if escaped {
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if byte == quote {
            return index > 1 && index + 1 == value.len();
        }
    }
    false
}

fn one_of(value: &str, choices: &[&str]) -> bool {
    choices
        .iter()
        .any(|choice| value.eq_ignore_ascii_case(choice))
}

fn memory_size(value: &str) -> bool {
    let unit = value.trim_start_matches(|ch: char| ch.is_ascii_digit());
    value[..value.len() - unit.len()].parse::<u64>().is_ok()
        && one_of(
            unit,
            &[
                "", "b", "k", "kb", "m", "mb", "g", "gb", "t", "tb", "p", "pb",
            ],
        )
}

fn port(value: &str) -> bool {
    value.bytes().all(|byte| byte.is_ascii_digit()) && value.parse::<u16>().is_ok()
}

fn replica(value: &str) -> bool {
    let mut arguments = value.split_whitespace();
    match (arguments.next(), arguments.next(), arguments.next()) {
        (Some(host), Some(parameter), None) => {
            (host.eq_ignore_ascii_case("no") && parameter.eq_ignore_ascii_case("one"))
                || (port(parameter)
                    && host.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b':' | b'-' | b'_')
                    }))
        }
        _ => false,
    }
}

pub(super) fn parse(text: &str, lines: &LineIndex, out: &mut Collected) -> bool {
    let mut offset = 0;
    let mut has_directive = false;
    for raw in text.split_inclusive('\n') {
        let line = raw.trim();
        let start = offset + raw.len() - raw.trim_start().len();
        let end = start + line.len();
        offset += raw.len();
        if line.is_empty() {
            continue;
        }
        if let Some(comment) = line.strip_prefix('#') {
            out.coverage.mark(start..start + 1);
            out.comment(comment.trim(), start + 1, end, lines);
            continue;
        }
        let Some((key, value)) = directive(line).filter(|(key, value)| {
            !one_of(key, &["requirepass", "masterauth"]) || single_argument(value)
        }) else {
            out.comment(line, start, end, lines);
            continue;
        };
        let value_start = end - value.len();
        let mut path = KeyPath::default();
        path.set_record(FieldRecordKind::Section, 0);
        path.push(key);
        out.coverage.mark(start..value_start);
        common::emit_leaf(out, lines, &path, value, value_start, end);
        has_directive = true;
    }
    has_directive
}
