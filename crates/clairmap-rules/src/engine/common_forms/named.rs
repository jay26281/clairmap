use std::ops::Range;

use clairmap_contracts::ir::BlockKind;

use super::super::session::FedBlock;
use super::super::util::{key_last_segment, key_prefix};
use super::{Hit, Shape, horizontal, token_range};

fn name_shape(name: &str, adjacent: bool) -> Option<(&'static str, Shape)> {
    if name.is_empty()
        || name.len() > 128
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
    {
        return None;
    }
    if let Some((prefix, last)) = name.rsplit_once(['.', '_', '-']) {
        if prefix.is_empty() {
            return None;
        }
        if adjacent && last.eq_ignore_ascii_case("pass") {
            // “第一遍”是步骤名称，其他 PASS 字段只接受字母与数字混合的值。
            return (!prefix.eq_ignore_ascii_case("first")).then_some(("password", Shape::Mixed));
        }
        if last.eq_ignore_ascii_case("token") {
            return Some(("token", Shape::Mixed));
        }
        if ["password", "passwd", "pwd", "secret"]
            .iter()
            .any(|word| last.eq_ignore_ascii_case(word))
        {
            return Some(("password", Shape::NamedPassword));
        }
    }
    if !adjacent {
        return None;
    }
    match name {
        "PGPASSWORD" | "MYSQLPASSWORD" | "RSYNCPASSWORD" => {
            return Some(("password", Shape::NamedPassword));
        }
        "SSHPASS" => return Some(("password", Shape::Mixed)),
        _ => {}
    }
    [
        ("Password", "password", Shape::NamedPassword),
        ("Passwd", "password", Shape::NamedPassword),
        ("Pwd", "password", Shape::NamedPassword),
        ("Pass", "password", Shape::Mixed),
        ("Secret", "password", Shape::NamedPassword),
        ("Token", "token", Shape::Mixed),
    ]
    .into_iter()
    .find_map(|(word, subtype, shape)| {
        let prefix = name.strip_suffix(word)?;
        (prefix
            .as_bytes()
            .last()
            .is_some_and(u8::is_ascii_alphanumeric)
            && (word != "Pass" || !prefix.eq_ignore_ascii_case("first")))
        .then_some((subtype, shape))
    })
}

fn hit(name: &str, value: &str, start: usize, single: bool) -> Option<Hit> {
    let (subtype, shape) = name_shape(name, single)?;
    if single && value.starts_with(['*', '!']) {
        // YAML 的别名和标签不能作明文值。
        return None;
    }
    let span = token_range(value, shape, None)?;
    let close = if span.start > 0 {
        value[span.end..].chars().next()?.len_utf8()
    } else {
        0
    };
    if single {
        let tail = horizontal(&value[span.end + close..]).trim_end_matches('\r');
        if !tail.is_empty() && !tail.starts_with('#') {
            return None;
        }
    }
    Some(Hit {
        value: start + span.start..start + span.end,
        subtype,
    })
}

fn label(line: &str) -> Option<&str> {
    let line = horizontal(line);
    let line = line.strip_prefix("- ").map_or(line, horizontal);
    let (key, name) = line.split_once(':')?;
    if !matches!(key.trim_end(), "name" | "key") {
        return None;
    }
    let name = horizontal(name);
    let (value, tail) = if let Some(quote) = name.chars().next().filter(|c| matches!(c, '\'' | '"'))
    {
        name[1..].split_once(quote)?
    } else {
        let end = name.find(char::is_whitespace).unwrap_or(name.len());
        name.split_at(end)
    };
    let tail = tail.trim_start();
    (tail.is_empty() || tail.starts_with('#')).then_some(value)
}

/// 段落里的两行、相邻文本块，或日志同一行的显式 `key/item=… value=…`。
pub(super) fn text_pair(text: &str, anchor: Range<usize>, previous: Option<&str>) -> Option<Hit> {
    let head = &text[anchor.clone()];
    let first = horizontal(head);
    let (name, yaml) = if first.starts_with("value") {
        let before = text[..anchor.start].strip_suffix('\n');
        let line = match before {
            Some(before) => before.rsplit('\n').next()?,
            None if anchor.start == 0 => previous?,
            None => return None,
        };
        (label(line)?, true)
    } else {
        if text[..anchor.start]
            .bytes()
            .next_back()
            .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        {
            return None;
        }
        let (_, rest) = first.split_once('=')?;
        (
            rest.split_ascii_whitespace()
                .next()?
                .trim_matches(['"', '\'']),
            false,
        )
    };
    let tail = &text[anchor.end..];
    let value = if yaml { tail.split('\n').next()? } else { tail };
    // 结构化块里已经是解析好的标量，只有文本写法中的井号可以开始注释。
    if yaml && value.starts_with('#') {
        return None;
    }
    hit(name, value, anchor.end, yaml)
}

pub(super) fn structured(block: &FedBlock, previous: &FedBlock) -> Option<Hit> {
    let (BlockKind::KeyValue { key }, BlockKind::KeyValue { key: before }) =
        (&block.kind, &previous.kind)
    else {
        return None;
    };
    if key_last_segment(key) != "value"
        || !matches!(key_last_segment(before), "name" | "key")
        || key_prefix(key) != key_prefix(before)
        || previous.source_line.and_then(|line| line.checked_add(1)) != block.source_line
        || block.source_line.is_none()
        || block.config.as_ref().map(|field| field.record)
            != previous.config.as_ref().map(|field| field.record)
    {
        return None;
    }
    let val = block.text.trim();
    let start = block.text.len() - block.text.trim_start().len();
    let result = hit(previous.text.trim(), val, start, true)?;
    (result.value.start == start && result.value.end == start + val.len()).then_some(result)
}
