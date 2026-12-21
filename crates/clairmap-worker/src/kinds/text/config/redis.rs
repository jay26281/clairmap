//! Redis 配置按首个空白切开指令和参数，参数内的冒号、等号和反斜杠都留在原文里。

use std::collections::BTreeSet;

use clairmap_contracts::ir::FieldRecordKind;

use super::common::{self, Collected, KeyPath, LineIndex};

/// 所有正文行都须是已知指令，且需有效的 requirepass 加两种不同的 Redis 专用指令。
pub(in crate::kinds::text) fn looks_like_conf(text: &str) -> bool {
    let mut found = BTreeSet::new();
    for line in super::super::lines_with_endings(text).map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, _)) = directive(line) else {
            return false;
        };
        // 通用的监听、日志等指令只核对形状，不作为 Redis 专用证据。
        if !one_of(
            key,
            &["port", "bind", "daemonize", "dir", "logfile", "save"],
        ) {
            found.insert(key.to_ascii_lowercase());
        }
    }
    found.contains("requirepass") && found.len() >= 3
}

fn directive(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once([' ', '\t'])?;
    let value = value.trim_start();
    let valid = match key.to_ascii_lowercase().as_str() {
        "requirepass" | "masterauth" | "dir" => single_argument(value),
        "appendonly" | "protected-mode" | "daemonize" => one_of(value, &["yes", "no"]),
        "appendfsync" => one_of(value, &["always", "everysec", "no"]),
        "databases" => value.parse::<u32>().is_ok_and(|number| number > 0),
        "dbfilename" => single_argument(value) && value.trim_matches(['\'', '"']).ends_with(".rdb"),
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
        "port" => port(value),
        "bind" => bindings(value),
        "save" => save(value),
        "logfile" => single_argument(value) || empty_argument(value),
        "rename-command" => rename_command(value),
        _ => false,
    };
    valid.then_some((key, value))
}

fn empty_argument(value: &str) -> bool {
    matches!(value, "\"\"" | "''")
}

fn single_argument(value: &str) -> bool {
    // 成对引号可以包住一个带空白的参数，闭引号之后不能再接参数。
    !value.is_empty()
        && (!value
            .contains(|ch: char| ch.is_whitespace() || ch.is_control() || matches!(ch, '\'' | '"'))
            || (value.len() > 2 && super::super::is_quoted_argument(value)))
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

fn bindings(value: &str) -> bool {
    !value.is_empty()
        && value.split_ascii_whitespace().all(|argument| {
            let address = argument.strip_prefix('-').unwrap_or(argument);
            matches!(address, "localhost" | "::" | "::1")
                || (address.as_bytes().iter().filter(|&&b| b == b'.').count() == 3
                    && address.split('.').all(|octet| {
                        octet.bytes().all(|byte| byte.is_ascii_digit())
                            && octet.parse::<u8>().is_ok()
                    }))
        })
}

fn save(value: &str) -> bool {
    if empty_argument(value) {
        return true;
    }
    let mut arguments = value.split_ascii_whitespace();
    let seconds = arguments.next();
    seconds.is_some_and(|number| number.parse::<u64>().is_ok_and(|number| number > 0))
        && arguments
            .next()
            .is_some_and(|number| number.parse::<u64>().is_ok())
        && arguments.next().is_none()
}

fn rename_command(value: &str) -> bool {
    value
        .split_once([' ', '\t'])
        .is_some_and(|(command, replacement)| {
            let replacement = replacement.trim_start();
            !command.is_empty()
                && command
                    .bytes()
                    .all(|byte| byte.is_ascii_alphabetic() || matches!(byte, b'-' | b'_'))
                && (single_argument(replacement) || empty_argument(replacement))
        })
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
    for raw in super::super::lines_with_endings(text) {
        let line = raw.trim();
        let start = offset + raw.len() - raw.trim_start().len();
        let end = start + line.len();
        offset += raw.len();
        if line.is_empty() {
            continue;
        }
        if let Some(comment) = line.strip_prefix('#') {
            out.coverage.mark(start..start + 1);
            let comment = comment.trim_start();
            out.comment(comment, end - comment.len(), end, lines);
            continue;
        }
        let Some((key, value)) = directive(line) else {
            return false;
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
