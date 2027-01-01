//! 已写明名称的相邻凭据字段。

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

mod named;

#[derive(Clone, Copy)]
pub(super) enum Form {
    Named,
}

pub(super) struct Hit {
    pub value: Range<usize>,
    pub subtype: &'static str,
}

impl Form {
    pub fn of(reference: &str) -> Option<Self> {
        (reference == "clairmap.credential/cred.named-credential").then_some(Self::Named)
    }

    pub fn gate_literals(self) -> &'static [&'static str] {
        &["value:", "value ", "value\t", "value="]
    }

    pub fn read(
        self,
        text: &str,
        anchor: Range<usize>,
        previous_line: Option<&str>,
    ) -> Option<Hit> {
        named::text_pair(text, anchor, previous_line)
    }

    pub fn structured(
        self,
        block: &super::session::FedBlock,
        previous: &super::session::FedBlock,
    ) -> Option<Hit> {
        named::structured(block, previous)
    }
}

pub(super) fn horizontal(text: &str) -> &str {
    text.trim_start_matches([' ', '\t'])
}

#[derive(Clone, Copy)]
pub(super) enum Shape {
    Mixed,
    NamedPassword,
}

static ALGORITHM_PART: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(?:(?:hmac)?(?:scram|sha(?:ke)?|md5(?:crypt)?|aes|scrypt|bcrypt|des|pbkdf|argon|ntlm|base|oauth)[0-9]*(?:id|i|d)?",
        r"|hmac|crypt|gcm|cbc|ctr|ccm|ecb|cfb|ofb|xts)$"
    )).expect("算法名的组成部分")
});

fn algorithm_name(value: &str) -> bool {
    // 带修订号的常见名称也是完整的算法名。
    static VARIANT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:scrypt[-_]n[0-9]+|md5[-_]v[0-9]+|bcrypt[-_]2[abxy])$")
            .expect("带修订号的算法名")
    });
    value.split(['-', '_', '/', '.', '+']).all(|part| {
        !part.is_empty()
            && (ALGORITHM_PART.is_match(part) || part.bytes().all(|b| b.is_ascii_digit()))
    }) || VARIANT.is_match(value)
}

static OTHER_VALUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(?:",
        r"(?:inc|req|bug|task|ticket|issue|change|workorder|jira|cve)[-_]?[0-9]+(?:-[0-9]+)?",
        r"|(?:srv|host|node|vm|pc|server)(?:[-_][a-z]+)*[-_]?[0-9]+(?:\.[-a-z0-9]+)*",
        r"|(?:release[-_]?|version[-_]?|ver[-_]?|v)?[0-9]+(?:\.[0-9]+)+(?:[-_][a-z0-9]+)?",
        r"|[0-9]{2,4}[-/.][0-9]{1,2}[-/.][0-9]{1,2}",
        r"|[0-9]{1,8}(?:ms|sec|mins?|hours?|days?|[hdsm])",
        r"|[a-z0-9_-]+\.(?:txt|log|cfg|conf|ini|yaml|yml|json|pem|key|zip|bak|sql|sh)",
        r"|(?:[a-z0-9_-]+\.)+(?:example\.(?:invalid|com|org)|internal|local|lan)",
        r")$"
    ))
    .expect("常见的非口令值")
});

fn terminator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '，' | '。' | '；' | '、' | '）' | '】' | '》' | '」' | '』'
        )
}

/// 扫描到词的末尾才验值。引号只从配对的语法边界去掉；不把禁用符号之前的子串当值。
pub(super) fn token_range(
    text: &str,
    shape: Shape,
    outer_quote: Option<char>,
) -> Option<Range<usize>> {
    let range = value_span(text, outer_quote)?;
    valid(&text[range.clone()], shape).then_some(range)
}

pub(super) fn value_span(text: &str, outer_quote: Option<char>) -> Option<Range<usize>> {
    let quote = match text.chars().next()? {
        '"' => Some(('"', 1)),
        '\'' => Some(('\'', 1)),
        '`' => Some(('`', 1)),
        '“' => Some(('”', '“'.len_utf8())),
        '‘' => Some(('’', '‘'.len_utf8())),
        '「' => Some(('」', '「'.len_utf8())),
        _ => None,
    };
    let start = quote.map_or(0, |(_, bytes)| bytes);
    let close = quote.map(|(close, _)| close).or(outer_quote);
    let mut end = text.len();
    let mut boundary = None;
    for (at, c) in text[start..].char_indices() {
        if at > 256 {
            return None;
        }
        if Some(c) == close || terminator(c) {
            end = start + at;
            boundary = Some(c);
            break;
        }
    }
    let wrap_end = if boundary.is_some() && boundary == close {
        end + close?.len_utf8()
    } else if quote.is_some() {
        return None;
    } else {
        end
    };
    if wrap_end > end
        && text[wrap_end..]
            .chars()
            .next()
            .is_some_and(|c| !terminator(c))
    {
        return None;
    }
    Some(start..end)
}

fn path_or_variable(value: &str) -> bool {
    (value.starts_with('~') && value.contains(['/', '\\']))
        || value
            .strip_prefix('%')
            .and_then(|middle| middle.strip_suffix('%'))
            .is_some_and(|name| {
                !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
}

fn valid(value: &str, shape: Shape) -> bool {
    if value.is_empty() || value.len() > 256 || path_or_variable(value) {
        return false;
    }
    if value.len() < 6
        || value.ends_with(['.', ',', ';', ':', '?'])
        || value.starts_with(['/', '='])
        || ["--", "./", "../"]
            .iter()
            .any(|prefix| value.starts_with(prefix))
        || value.contains([
            '$', '(', ')', '{', '}', '[', ']', '<', '>', '\\', '|', ',', ';', '&', '\'', '"', '`',
        ])
        || ["***", "xxx", "XXX"]
            .iter()
            .any(|mask| value.contains(mask))
        || value.contains("://")
        || value
            .split_once('/')
            .is_some_and(|(_, tail)| tail.contains('/') || OTHER_VALUE.is_match(tail))
        || value.split_once('=').is_some_and(|(key, _)| {
            key.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
        })
    {
        return false;
    }
    let bytes = value.as_bytes();
    let digits = bytes.iter().all(u8::is_ascii_digit);
    if matches!(shape, Shape::NamedPassword) && digits {
        return !compact_date(value);
    }
    bytes.iter().all(u8::is_ascii_graphic)
        && bytes.iter().any(u8::is_ascii_alphabetic)
        && bytes.iter().any(u8::is_ascii_digit)
        && !(value.contains('_')
            && bytes
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_'))
        && !algorithm_name(value)
        && !OTHER_VALUE.is_match(value)
}

fn compact_date(value: &str) -> bool {
    matches!(value.len(), 6 | 8)
        && matches!(value[..4].parse::<u32>(), Ok(1900..=2199))
        && matches!(value[4..6].parse::<u32>(), Ok(1..=12))
        && (value.len() == 6 || matches!(value[6..].parse::<u32>(), Ok(1..=31)))
}
