//! 通用口令赋值的名字、值与边界判断，供正文与结构键值共用。

use clairmap_contracts::{ir::BlockKind, ontology::EntityType};
use regex_automata::Match;

use crate::noise::{CODE_REFERENCE, NoiseContext, NoiseFilter, NoiseVerdict, PLACEHOLDER};

use super::floor_char_boundary;

pub(super) const UNQUOTED: &str = "clairmap.credential/cred.assignment-password-unquoted";

const VALUE_LIMIT: usize = 256;
const CONTEXT_LIMIT: usize = 128;

pub(super) fn regex_rule(rule: &str) -> bool {
    matches!(
        rule,
        UNQUOTED | "clairmap.credential/cred.password-en" | "clairmap.credential/cred.set-password"
    )
}

pub(super) fn key_value_rule(rule: &str) -> bool {
    matches!(
        rule,
        "clairmap.credential/cred.config-password" | "clairmap.credential/cred.config-pass"
    )
}

fn key_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-')
}

fn lhs(before: &str) -> Option<(&str, &str, char)> {
    let before = before.trim_end_matches([' ', '\t']);
    let operator = before
        .chars()
        .next_back()
        .filter(|ch| matches!(ch, '=' | ':' | '：'))?;
    let lhs = before[..before.len() - operator.len_utf8()].trim_end_matches([' ', '\t']);
    let start = lhs.trim_end_matches(key_char).len();
    (start < lhs.len()).then(|| (&lhs[..start], &lhs[start..], operator))
}

pub(super) fn regex_value(rule: &str, text: &str, value: Match, kind: &BlockKind) -> Option<Match> {
    if value.end() > text.len() {
        return (rule != UNQUOTED).then_some(value);
    }
    let start = value.start();
    let left = super::super::util::ceil_char_boundary(text, start.saturating_sub(CONTEXT_LIMIT));
    let Some((prefix, key, operator)) = lhs(&text[left..start]) else {
        return (rule != UNQUOTED).then_some(value);
    };
    if text[value.range()].starts_with(['"', '\'']) {
        return Some(value);
    }
    let right = floor_char_boundary(text, start.saturating_add(VALUE_LIMIT + CONTEXT_LIMIT));
    let tail = &text[start..right];
    let query = prefix.ends_with(['?', '&']) && prefix.contains('?');
    // 完整 URL 保留现有 URL 与 JDBC 规则的取值、类别和排除方式。
    if query
        && prefix.contains("://")
        && ["password", "passwd", "pwd"]
            .iter()
            .any(|label| key.eq_ignore_ascii_case(label))
    {
        return (rule != UNQUOTED).then_some(value);
    }
    let end = value_end(tail, query, kind);
    if end == 0 || end > VALUE_LIMIT || (end == tail.len() && right < text.len()) {
        return None;
    }
    if !literal(key, tail, end, prefix, operator, kind) {
        return None;
    }
    // 旧规则有时只圈住裸值的一截。把完整区间留给裸赋值规则。
    (rule == UNQUOTED || start + end <= value.end())
        .then(|| Match::new(value.pattern(), start..start + end))
}

fn value_end(tail: &str, query: bool, kind: &BlockKind) -> usize {
    let shell = matches!(kind, BlockKind::Code { language: Some(lang) } if lang == "shell" || lang == "sh" || lang == "bash");
    for (at, ch) in tail.char_indices() {
        let after = &tail[at + ch.len_utf8()..];
        let next = after.trim_start_matches([' ', '\t']);
        let boundary = match ch {
            ',' | ';' => {
                (shell && ch == ';')
                    || next.is_empty()
                    || next.starts_with(['\r', '\n', '#', '"', '\'', '`'])
                    || next.starts_with("//")
                    || next_field(next, ch == ';')
            }
            '&' | '#' if query => true,
            '.' => next.is_empty() || next.starts_with(['\r', '\n']),
            '\\' => next.is_empty() || next.starts_with(['\r', '\n']),
            _ => {
                ch.is_whitespace()
                    || matches!(
                        ch,
                        '"' | '\''
                            | '`'
                            | '“'
                            | '”'
                            | '‘'
                            | '’'
                            | '，'
                            | '。'
                            | '；'
                            | '、'
                            | '）'
                            | '】'
                    )
            }
        };
        if boundary {
            return at;
        }
    }
    tail.len()
}

/// 连接串的下一字段可有空格，如 `Persist Security Info=`。
fn next_field(text: &str, allow_spaces: bool) -> bool {
    text.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        && text
            .trim_start_matches(|ch| key_char(ch) || allow_spaces && ch == ' ')
            .trim_start_matches([' ', '\t'])
            .starts_with(['=', ':', '：'])
}

pub(super) fn structured_literal(key: &str, raw: &str, kind: &BlockKind) -> bool {
    raw.starts_with(['"', '\'']) || literal(key, raw, raw.len(), "", '=', kind)
}

fn literal(
    key: &str,
    tail: &str,
    end: usize,
    prefix: &str,
    operator: char,
    kind: &BlockKind,
) -> bool {
    let (raw, following) = tail.split_at(end);
    let following = following.trim_start_matches([' ', '\t']);
    let key_path = key;
    let key = super::key_last_segment(key);
    if raw.is_empty()
        || raw.starts_with(['$', '%', '{', '<', '>', '[', ':', '=', '?', '/'])
        || raw == "@password"
        || ["==", "!=", "=>"]
            .iter()
            .any(|op| following.starts_with(op))
        || raw.starts_with("!vault")
        || raw.starts_with("!Ref")
        || raw.starts_with("!secret")
        || raw == "#"
        || raw.starts_with("./")
        || raw.starts_with("../")
        || raw.starts_with("\\\\")
        || raw.starts_with("vault:")
        || raw.eq_ignore_ascii_case("convertto-securestring")
    {
        return false;
    }

    let word = raw.to_ascii_lowercase();
    if matches!(
        word.as_str(),
        "true"
            | "false"
            | "required"
            | "optional"
            | "invalid"
            | "missing"
            | "none"
            | "nil"
            | "null"
            | "undefined"
            | "on"
            | "off"
            | "enabled"
            | "disabled"
            | "string"
            | "str"
            | "bool"
            | "boolean"
            | "int"
            | "__u32"
            | "__u64"
    ) || word.starts_with("enc(")
        || word.starts_with("http://")
        || word.starts_with("https://")
        || word.starts_with("ffi::")
        || word.starts_with("optional[")
        || word.starts_with("0x") && word[2..].bytes().all(|b| b.is_ascii_hexdigit())
        || key.eq_ignore_ascii_case("oldpwd")
        || operator == ':' && prefix.trim_end().ends_with('?')
        || matches!(kind, BlockKind::Code { language: Some(lang) } if lang == "sql")
            && matches!(word.as_str(), "n" | "e" | "u&")
            && following.starts_with('\'')
        || (key.eq_ignore_ascii_case("test_pass") || key.eq_ignore_ascii_case("total_pass"))
            && raw.bytes().all(|b| b.is_ascii_digit())
        || matches!(raw, "见" | "参考" | "数据库口令" | "动态口令器" | "已托管")
        || raw.starts_with("见保险柜")
        || raw.starts_with("若")
            && key.eq_ignore_ascii_case("password")
            && prefix
                .split_ascii_whitespace()
                .next_back()
                .is_some_and(|word| word.eq_ignore_ascii_case("bad"))
        || matches!(word.as_str(), "pwd" | "pass" | "password" | "passwd")
            && following.starts_with(['}', ')', ']'])
    {
        return false;
    }
    let typed_code = matches!(kind, BlockKind::Code { language: Some(lang) }
        if matches!(lang.as_str(), "rust" | "c" | "cpp" | "csharp" | "go" | "java" | "kotlin" | "typescript" | "python"));
    let identifier = |s: &str| {
        s.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_') && s.chars().all(key_char)
    };
    if raw.contains("::")
        || raw.starts_with("&str")
        || raw.starts_with("*mut")
        || raw.starts_with("*const")
        || raw.starts_with("var.")
        || raw.starts_with("local.")
        || raw.starts_with("module.")
        || raw.starts_with("DEMO_") && (typed_code || key_path.starts_with("this."))
        || typed_code
            && (operator == ':'
                || ["const ", "let ", "var ", "static "]
                    .iter()
                    .any(|word| prefix.trim_start().starts_with(word)))
            && identifier(raw)
        || raw.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
            && raw
                .split_once('(')
                .is_some_and(|(name, _)| identifier(name))
    {
        return false;
    }
    let context = NoiseContext {
        entity_type: EntityType::Credential,
        value: raw,
        line: tail,
        block_kind: kind,
        exclusions: &[],
    };
    PLACEHOLDER.judge(&context) != NoiseVerdict::Example
        && CODE_REFERENCE.judge(&context) != NoiseVerdict::Suppress
}

/// 只看此处赋值键紧邻的示例提示，标题和上一行不作依据。
pub(in crate::engine) fn explicit_example(rule: &str, before: &str) -> bool {
    if !regex_rule(rule) {
        return false;
    }
    let left =
        super::super::util::ceil_char_boundary(before, before.len().saturating_sub(CONTEXT_LIMIT));
    let Some((prefix, _, _)) = lhs(&before[left..]) else {
        return false;
    };
    let label = prefix
        .trim_end_matches([' ', '\t', '`', ':', '：'])
        .to_ascii_lowercase();
    ["示例", "例如", "example", "for example"]
        .iter()
        .any(|word| {
            label
                .strip_suffix(word)
                .is_some_and(|head| !head.ends_with(key_char))
        })
}
