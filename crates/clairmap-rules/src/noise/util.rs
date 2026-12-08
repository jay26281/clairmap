//! 过滤器共用的小工具：在行里定位候选、取前后窗口、比对标签词。
//!
//! 全部是字节级的手写扫描，不起正则；窗口有上限，长的行（整块没有换行时“一行”就是整块）不会拖慢过滤。

/// 候选在行里的一次出现：之前与之后的文本。
#[derive(Clone, Copy)]
pub(crate) struct Occurrence<'a> {
    pub(crate) before: &'a str,
    pub(crate) after: &'a str,
}

/// 一行里至多看到这么多处出现；候选的值在一行里重复这么多次时，后面的不再看。
const MAX_OCCURRENCES: usize = 16;

/// 候选在行里的各次出现里，有没有一次满足 `predicate`。值不是行的子串时（跨块拼接的匹配）按“整行在前的唯一一次”看。
pub(crate) fn any_occurrence(
    line: &str,
    value: &str,
    mut predicate: impl FnMut(Occurrence<'_>) -> bool,
) -> bool {
    let mut from = 0usize;
    let mut seen = 0usize;
    while from <= line.len() && seen < MAX_OCCURRENCES {
        let Some(at) = line[from..].find(value) else {
            break;
        };
        let start = from + at;
        let end = start + value.len();
        if predicate(Occurrence {
            before: &line[..start],
            after: &line[end..],
        }) {
            return true;
        }
        seen += 1;
        from = end;
    }
    seen == 0
        && predicate(Occurrence {
            before: line,
            after: "",
        })
}

/// 候选作为独立的记号（前后不是 ASCII 字母数字、下划线、连字符或小数点）在行里出现的次数，每处调用一次 `visit`。
pub(crate) fn token_occurrences(
    line: &str,
    value: &str,
    mut visit: impl FnMut(Occurrence<'_>),
) -> usize {
    let mut from = 0usize;
    let mut seen = 0usize;
    let is_token_byte = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.';
    while from <= line.len() && seen < MAX_OCCURRENCES {
        let Some(at) = line[from..].find(value) else {
            break;
        };
        let start = from + at;
        let end = start + value.len();
        from = end;
        let (before, after) = (&line[..start], &line[end..]);
        if before.ends_with(is_token_byte)
            || after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        {
            continue;
        }
        seen += 1;
        visit(Occurrence { before, after });
    }
    seen
}

/// 候选在行里的第一处出现；值不是行的子串时是“整行在前、空串在后”。
pub(crate) fn first_occurrence<'a>(line: &'a str, value: &str) -> Occurrence<'a> {
    match line.find(value) {
        Some(at) => Occurrence {
            before: &line[..at],
            after: &line[at + value.len()..],
        },
        None => Occurrence {
            before: line,
            after: "",
        },
    }
}

/// `text` 末尾至多 `max` 字节，落在字符边界上（不足一个字符的那几个字节不取）。
pub(crate) fn tail(text: &str, max: usize) -> &str {
    let mut start = text.len().saturating_sub(max);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

/// `text` 开头至多 `max` 字节，落在字符边界上。
pub(crate) fn head(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// 标签与值之间的连接符：空白、冒号、等号、引号、括号、逗号、分号、竖线、连字符、下划线、斜杠。
fn is_gap(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t'
            | ':'
            | '='
            | '"'
            | '\''
            | '('
            | ')'
            | '['
            | '|'
            | ','
            | ';'
            | '>'
            | '-'
            | '_'
            | '/'
            | '：'
    )
}

/// 去掉末尾的连接符。
pub(crate) fn trim_gap(text: &str) -> &str {
    text.trim_end_matches(is_gap)
}

/// 去掉开头的连接符。
pub(crate) fn trim_gap_start(text: &str) -> &str {
    text.trim_start_matches(|c: char| {
        matches!(
            c,
            ' ' | '\t' | ':' | '=' | '"' | '\'' | ')' | ']' | '|' | ',' | ';' | '-' | '_' | '：'
        )
    })
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// `text` 去掉末尾连接符之后是否以 `word` 结尾，且 `word` 之前是词的起点（ASCII 字母数字与下划线之外）。
/// ASCII 不分大小写。
pub(crate) fn ends_with_word(text: &str, word: &str) -> bool {
    let text = trim_gap(text);
    let (bytes, word_bytes) = (text.as_bytes(), word.as_bytes());
    if bytes.len() < word_bytes.len()
        || !bytes[bytes.len() - word_bytes.len()..].eq_ignore_ascii_case(word_bytes)
    {
        return false;
    }
    match bytes[..bytes.len() - word_bytes.len()].last() {
        None => true,
        Some(&byte) => !is_word_byte(byte),
    }
}

/// 同 [`ends_with_word`]，但标签前面只要求不是 ASCII 字母数字（允许 `_` 与 `.`）：环境变量与键名风格的写法
/// （`APP_VERSION=…`、`project.version = …`）。
pub(crate) fn ends_with_word_loose(text: &str, word: &str) -> bool {
    let text = trim_gap(text);
    let (bytes, word_bytes) = (text.as_bytes(), word.as_bytes());
    bytes.len() >= word_bytes.len()
        && bytes[bytes.len() - word_bytes.len()..].eq_ignore_ascii_case(word_bytes)
        && bytes[..bytes.len() - word_bytes.len()]
            .last()
            .is_none_or(|&byte| !byte.is_ascii_alphanumeric())
}

/// 同 [`ends_with_word`]，返回命中过的那个词。
pub(crate) fn ends_with_label<'w>(text: &str, labels: &'w [&'static str]) -> Option<&'w str> {
    let text = trim_gap(text);
    let bytes = text.as_bytes();
    labels.iter().copied().find(|label| {
        let label_bytes = label.as_bytes();
        bytes.len() >= label_bytes.len()
            && bytes[bytes.len() - label_bytes.len()..].eq_ignore_ascii_case(label_bytes)
            && bytes[..bytes.len() - label_bytes.len()]
                .last()
                .is_none_or(|&byte| !is_word_byte(byte))
    })
}

/// `text` 去掉开头连接符之后是否以 `word` 开头，且 `word` 之后是词的终点。ASCII 不分大小写。
pub(crate) fn starts_with_word(text: &str, word: &str) -> bool {
    let text = trim_gap_start(text);
    let (bytes, word_bytes) = (text.as_bytes(), word.as_bytes());
    bytes.len() >= word_bytes.len()
        && bytes[..word_bytes.len()].eq_ignore_ascii_case(word_bytes)
        && bytes[word_bytes.len()..]
            .first()
            .is_none_or(|&byte| !is_word_byte(byte))
}

/// 行里是否有某个词（ASCII 不分大小写，前后不能是 ASCII 字母数字与下划线）。
pub(crate) fn has_word(line: &str, words: &[&'static str]) -> bool {
    let bytes = line.as_bytes();
    for word in words {
        let needle = word.as_bytes();
        let first = needle[0].to_ascii_lowercase();
        let mut at = 0usize;
        while at + needle.len() <= bytes.len() {
            let Some(offset) = bytes[at..]
                .iter()
                .position(|&byte| byte.to_ascii_lowercase() == first)
            else {
                break;
            };
            let start = at + offset;
            if start + needle.len() > bytes.len() {
                break;
            }
            if bytes[start..start + needle.len()].eq_ignore_ascii_case(needle)
                && (start == 0 || !is_word_byte(bytes[start - 1]))
                && bytes
                    .get(start + needle.len())
                    .is_none_or(|&byte| !is_word_byte(byte))
            {
                return true;
            }
            at = start + 1;
        }
    }
    false
}

/// ASCII 十六进制。
pub(crate) fn is_hex(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// 8-4-4-4-12 的十六进制写法（不分大小写）。
pub(crate) fn is_uuid(value: &str) -> bool {
    let groups: Vec<&str> = value.split('-').collect();
    groups.len() == 5
        && [8, 4, 4, 4, 12]
            .iter()
            .zip(&groups)
            .all(|(&len, group)| group.len() == len && is_hex(group))
}

/// `value` 以 `.` 分段后各段都非空、只含 ASCII 字母数字、连字符与下划线，共 `min..=max` 段。
pub(crate) fn ascii_labels(value: &str, min: usize, max: usize) -> Option<Vec<&str>> {
    let labels: Vec<&str> = value.split('.').collect();
    if labels.len() < min
        || labels.len() > max
        || labels.iter().any(|label| {
            label.is_empty()
                || !label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        })
    {
        return None;
    }
    Some(labels)
}

/// 候选所在块的键（键值块是键路径，元数据块是属性名），按键路径末段之前的形式给出；其他块没有。
pub(crate) fn block_key(kind: &clairmap_contracts::ir::BlockKind) -> Option<&str> {
    use clairmap_contracts::ir::BlockKind;
    match kind {
        BlockKind::KeyValue { key } => Some(key.as_str()),
        BlockKind::Metadata { name } => Some(name.as_str()),
        _ => None,
    }
}

/// 键路径的末段（不分大小写比较时先转小写）：去掉 `@`、数组下标与收尾括号，按 `.`、`/`、`[`、`:`、`\` 切分。
pub(crate) fn key_last_segment_lower(key: &str) -> String {
    let last = key
        .rsplit(['.', '/', '[', ':', '\\'])
        .find(|piece| !piece.is_empty())
        .unwrap_or(key);
    let last = last.strip_suffix(']').unwrap_or(last);
    last.strip_prefix('@').unwrap_or(last).to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn util_occurrences_windows_and_labels() {
        assert!(any_occurrence("a b a b", "a", |at| at.before.is_empty()));
        assert!(!any_occurrence("a b a b", "a", |at| at.after.is_empty()));
        assert!(any_occurrence("中文 abc 中文", "abc", |at| at.before
            == "中文 "
            && at.after == " 中文"));
        assert!(!any_occurrence("abcd", "abc", |at| at.after.is_empty()));
        assert_eq!(tail("中文abc", 4), "abc");
        assert_eq!(tail("中文abc", 5), "abc");
        assert_eq!(tail("中文abc", 2), "bc");
        assert_eq!(head("中文abc", 4), "中");
        assert_eq!(head("中文abc", 5), "中");
        assert_eq!(head("中文abc", 6), "中文");
        assert_eq!(trim_gap("版本号：= \" "), "版本号");
        assert_eq!(trim_gap("sha256:"), "sha256");
        assert_eq!(trim_gap("trace_id = "), "trace_id");
        assert!(ends_with_word("当前版本 ", "版本"));
        assert!(ends_with_word("Release: ", "release"));
        assert!(!ends_with_word("myrelease ", "release"));
        assert!(ends_with_word_loose("APP_VERSION=", "version"));
        assert!(!ends_with_word_loose("APP_VERSIONX=", "version"));
        assert!(ends_with_label("口令哈希 ", VERSION_LABELS_IN_TEST).is_none());
        assert_eq!(
            ends_with_label("Release: ", VERSION_LABELS_IN_TEST),
            Some("release")
        );
        assert_eq!(ends_with_label("myrelease ", VERSION_LABELS_IN_TEST), None);
        assert!(starts_with_word(" 版本已发布", "版本"));
        assert!(!starts_with_word(" 版本号", "版本号xxx"));
        assert!(has_word("Checking out Revision 9f3c", GIT_WORDS_IN_TEST));
        assert!(!has_word("Checking out Revision 9f3c", &["rev"]));
        assert!(!has_word("digital signal", GIT_WORDS_IN_TEST));
        assert!(!has_word("header", GIT_WORDS_IN_TEST));
        assert!(is_uuid("6ba7b810-9dad-11d1-80b4-00c04fd430c8"));
        assert!(!is_uuid("6ba7b810-9dad-11d1-80b4-00c04fd430c"));
        assert_eq!(key_last_segment_lower("manifest.@package"), "package");
        assert_eq!(
            key_last_segment_lower("services.api.labels.build.commit"),
            "commit"
        );
    }

    const VERSION_LABELS_IN_TEST: &[&str] = &["release", "版本"];
    const GIT_WORDS_IN_TEST: &[&str] = &["git", "revision"];
}
