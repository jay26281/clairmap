//! 通用口令赋值的名字、值与边界判断，供正文与结构键值共用。

use clairmap_contracts::ir::BlockKind;
use regex_automata::Match;

use super::floor_char_boundary;

pub(in crate::engine) const UNQUOTED: &str =
    "clairmap.credential/cred.assignment-password-unquoted";
const ENGLISH: &str = "clairmap.credential/cred.password-en";
const SET: &str = "clairmap.credential/cred.set-password";
const QUOTED: &str = "clairmap.credential/cred.assignment-password";
const QUOTED_SINGLE: &str = "clairmap.credential/cred.password-quoted-single";

const VALUE_LIMIT: usize = 256;
pub(in crate::engine) const CONTEXT_LIMIT: usize = 128;
// 与 URL 查询规则允许的原文长度一致。只在键紧接查询参数分隔符时查找。
const URL_CONTEXT_LIMIT: usize = 4096;

pub(in crate::engine) fn legacy_regex(rule: &str) -> bool {
    matches!(rule, ENGLISH | SET)
}

pub(in crate::engine) fn key_value_rule(rule: &str) -> bool {
    matches!(
        rule,
        "clairmap.credential/cred.config-password" | "clairmap.credential/cred.config-pass"
    )
}

pub(in crate::engine) fn assignment_rule(rule: &str) -> bool {
    legacy_regex(rule) || key_value_rule(rule) || matches!(rule, UNQUOTED | QUOTED | QUOTED_SINGLE)
}

pub(in crate::engine) fn explicit_assignment(rule: &str, key: Option<&str>, before: &str) -> bool {
    if key_value_rule(rule) {
        return key.is_some();
    }
    assignment_rule(rule)
        && lhs(before.trim_end_matches(['"', '\'']))
            .is_some_and(|(prefix, _, _)| !url_query(prefix))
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

fn shell(kind: &BlockKind) -> bool {
    matches!(kind, BlockKind::Code { language: Some(lang) }
        if matches!(lang.as_str(), "shell" | "sh" | "bash" | "zsh"))
}

fn shell_operator(tail: &str) -> bool {
    tail.starts_with("&&") || tail.starts_with(['|', ';'])
}

fn closing_wrapper(prefix: &str) -> Option<char> {
    match prefix.trim_end().chars().next_back()? {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        _ => None,
    }
}

/// 旧匹配所用的原区间优先。只处理明确的括注或 shell 命令边界。
pub(super) fn regex_value(rule: &str, text: &str, value: Match, kind: &BlockKind) -> Option<Match> {
    let start = value.start();
    let left = super::super::util::ceil_char_boundary(text, start.saturating_sub(CONTEXT_LIMIT));
    let before = &text[left..start];
    let before = before.rsplit(['\r', '\n']).next().unwrap_or(before);
    let Some((prefix, key, operator)) = lhs(before) else {
        return (rule != UNQUOTED).then_some(value);
    };
    let shell = shell(kind);
    let wrapper = closing_wrapper(prefix);
    let query = prefix.ends_with(['?', '&']) && {
        let left =
            super::super::util::ceil_char_boundary(text, start.saturating_sub(URL_CONTEXT_LIMIT));
        lhs(&text[left..start]).is_some_and(|(head, _, _)| url_query(head))
    };
    if rule != UNQUOTED {
        let raw = &text[value.range()];
        if raw.starts_with(['"', '\'']) || query {
            return Some(value);
        }
        let mut end = raw.len();
        if let Some(closer) = wrapper {
            end = raw.strip_suffix(closer).map_or(end, str::len);
        }
        if let Some(at) = raw.find('（').filter(|&at| {
            let close_limit =
                floor_char_boundary(text, (start + at + CONTEXT_LIMIT).min(text.len()));
            text[start + at..close_limit]
                .split(['\r', '\n'])
                .next()
                .is_some_and(|tail| tail.contains('）'))
        }) {
            end = end.min(at);
        }
        if shell
            && let Some(at) = raw
                .char_indices()
                .find_map(|(at, _)| shell_operator(&raw[at..]).then_some(at))
        {
            end = end.min(at);
        }
        return (end > 0).then(|| Match::new(value.pattern(), start..start + end));
    }
    if query || operator == ':' && before.ends_with(':') && text[start..].starts_with(':') {
        return None;
    }
    let right = floor_char_boundary(text, start.saturating_add(VALUE_LIMIT + CONTEXT_LIMIT));
    let tail = &text[start..right];
    let end = value_end_with_wrapper(
        tail,
        shell,
        shell || docker_instruction(kind, prefix),
        wrapper,
    );
    if end == 0 || end > VALUE_LIMIT || (end == tail.len() && right < text.len()) {
        return None;
    }
    literal(key, tail, end, prefix, operator, kind)
        .then(|| Match::new(value.pattern(), start..start + end))
}

fn url_query(prefix: &str) -> bool {
    let field = prefix
        .rsplit(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '\'' | '`'))
        .next()
        .unwrap_or(prefix);
    field.ends_with(['?', '&'])
        && field
            .split_once("://")
            .is_some_and(|(_, rest)| rest.contains('?'))
}

fn docker_instruction(kind: &BlockKind, prefix: &str) -> bool {
    matches!(kind, BlockKind::Code { language: Some(lang) }
        if lang == "dockerfile")
        // Dockerfile 当前会给出段落块，只能使用行首指令识别续行。
        || prefix.split_ascii_whitespace().next().is_some_and(|name| {
            ["ENV", "ARG", "RUN"].iter().any(|instruction| name.eq_ignore_ascii_case(instruction))
        })
}

#[cfg(test)]
fn value_end(tail: &str, shell: bool, continuation: bool) -> usize {
    value_end_with_wrapper(tail, shell, continuation, None)
}

fn value_end_with_wrapper(
    tail: &str,
    shell: bool,
    continuation: bool,
    wrapper: Option<char>,
) -> usize {
    let mut wrapped_value = false;
    for (at, ch) in tail.char_indices() {
        let after = &tail[at + ch.len_utf8()..];
        let next = after.trim_start_matches([' ', '\t']);
        if Some(ch) == wrapper && !wrapped_value {
            return at;
        }
        if at == 0 && matches!(ch, '[' | '(' | '{') {
            wrapped_value = true;
        }
        if shell && shell_operator(&tail[at..]) {
            return at;
        }
        let boundary = match ch {
            ',' | ';' => {
                (shell && ch == ';')
                    || after.starts_with([' ', '\t'])
                    || next.is_empty()
                    || next.starts_with(['\r', '\n', '#', '"', '\'', '`'])
                    || next.starts_with("//")
                    || next_field(next, ch == ';')
            }
            '&' => {
                after.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
                    && after.trim_start_matches(key_char).starts_with('=')
            }
            '.' => {
                after.starts_with([' ', '\t']) || next.is_empty() || next.starts_with(['\r', '\n'])
            }
            '\\' if continuation => next.is_empty() || next.starts_with(['\r', '\n']),
            _ => {
                ch.is_whitespace()
                    || matches!(
                        ch,
                        '"' | '\'' | '，' | '。' | '；' | '、' | '（' | '）' | '】'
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

fn identifier(text: &str) -> bool {
    text.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn type_syntax(raw: &str) -> bool {
    let base = raw.trim_start_matches(['&', '*', '[', '(']);
    let name = base
        .split(['<', '[', ']', ')', '}', ',', ';'])
        .next()
        .unwrap_or_default();
    (base.len() < raw.len() && name.is_empty()) || identifier(name)
}

fn count_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    let Some(stem) = lower.strip_suffix("pass") else {
        return false;
    };
    let stem = stem.trim_end_matches(['_', '.', '-']);
    stem.rsplit(['_', '.', '-']).next().is_some_and(|word| {
        matches!(
            word,
            "test"
                | "total"
                | "num"
                | "number"
                | "count"
                | "max"
                | "min"
                | "first"
                | "second"
                | "third"
                | "last"
                | "passed"
                | "failed"
        )
    })
}

fn chinese_explanation(raw: &str) -> bool {
    raw.chars().all(|ch| matches!(ch, '\u{3400}'..='\u{9FFF}'))
        && (matches!(raw, "见" | "同上" | "待定" | "待补" | "已托管" | "另行提供")
            || ["见附件", "见保险柜", "详见", "参见", "联系", "询问", "由"]
                .iter()
                .any(|word| raw.starts_with(word) && (*word != "由" || raw.ends_with("提供")))
            || raw.starts_with("若") && raw.contains("在") && raw.chars().count() >= 6
            || raw.starts_with("假如") && raw.chars().count() >= 6
            || raw.ends_with("口令") && (raw.starts_with("数据库") || raw.starts_with("见")))
}

/// 已有占位词仍走示例通道，只有没有秘密字面值的模板和掩码退出。
pub(in crate::engine) fn template(raw: &str) -> bool {
    let raw = raw.trim_matches(['"', '\'']);
    !raw.is_empty() && raw.bytes().all(|b| b == b'*')
        || raw.starts_with('<') && raw.ends_with('>')
        || ["${", "{{", "$(", "{%", "%{", "%(", "@{"]
            .iter()
            .any(|marker| raw.starts_with(marker))
}

pub(in crate::engine) fn short_number_noise(key: &str, raw: &str, suffix: &str) -> bool {
    let raw = raw.trim_matches(['"', '\'']);
    if raw.is_empty() || raw.len() > 6 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let mut word = String::new();
    let mut words = Vec::new();
    for c in key.chars() {
        if !c.is_ascii_alphanumeric()
            || c.is_ascii_uppercase() && word.ends_with(|c: char| c.is_ascii_lowercase())
        {
            words.push(std::mem::take(&mut word));
        }
        if c.is_ascii_alphanumeric() {
            word.push(c);
        }
    }
    words.push(word);
    count_key(key)
        || words.iter().any(|word| {
            ["otp", "cvv", "cvv2", "cvc", "pin", "port"]
                .iter()
                .any(|label| word.eq_ignore_ascii_case(label))
        })
        || key.eq_ignore_ascii_case("pass")
            && suffix
                .trim_start_matches(['"', '\'', ' ', '\t', ',', ';'])
                .get(..5)
                .is_some_and(|field| field.eq_ignore_ascii_case("fail="))
}

pub(in crate::engine) fn numeric_noise(
    rule: &str,
    key: Option<&str>,
    before: &str,
    value: &str,
    after: &str,
) -> bool {
    let label = if key_value_rule(rule) {
        key
    } else {
        lhs(before.trim_end_matches(['"', '\''])).map(|(_, key, _)| key)
    };
    label.is_some_and(|key| short_number_noise(key, value, after))
}

fn reference(raw: &str) -> bool {
    let identifier_or_position = |value: &str| {
        identifier(value)
            && value
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            || !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
    };
    let bind_parameter = |label: &str| {
        identifier(label)
            && ["password", "passwd", "pwd", "passphrase", "pass"]
                .iter()
                .any(|word| label.to_ascii_lowercase().ends_with(word))
    };
    let path_component = |part: &str| !part.is_empty() && part.chars().all(key_char);
    let rooted_path = raw.strip_prefix('/').is_some_and(|path| {
        path.contains('/') && path.trim_end_matches('/').split('/').all(path_component)
    });

    ["${", "{{", "./", "../", "\\\\", "vault:"]
        .iter()
        .any(|marker| raw.starts_with(marker))
        || ["!vault", "!ref", "!secret"]
            .iter()
            .any(|tag| raw.eq_ignore_ascii_case(tag))
        || raw.strip_prefix('$').is_some_and(identifier_or_position)
        || raw.strip_prefix('%').is_some_and(|value| {
            value.strip_suffix('%').is_some_and(identifier)
                || matches!(value, "s" | "d" | "i" | "u" | "f" | "x" | "X" | "v")
        })
        || raw.strip_prefix([':', '@']).is_some_and(bind_parameter)
        || raw == "?"
        || rooted_path
        || raw
            .strip_prefix('{')
            .and_then(|s| s.strip_suffix('}'))
            .is_some_and(identifier)
}

fn code_expression(
    key: &str,
    raw: &str,
    prefix: &str,
    operator: char,
    suffix: &str,
    kind: &BlockKind,
) -> bool {
    let language = match kind {
        BlockKind::Code {
            language: Some(lang),
        } => lang.as_str(),
        _ => "",
    };
    let typed = matches!(
        language,
        "rust"
            | "c"
            | "cpp"
            | "csharp"
            | "go"
            | "java"
            | "javascript"
            | "kotlin"
            | "typescript"
            | "python"
            | "swift"
    );
    let line_head = prefix.trim();
    let following = suffix.trim_start_matches([' ', '\t']);
    let declaration = line_head
        .split_ascii_whitespace()
        .next()
        .is_some_and(|word| matches!(word, "const" | "let" | "var" | "static"));
    let member = key.contains('.') && key.split('.').all(identifier);
    let symbol = identifier(raw)
        && (raw.contains('_') || raw.chars().skip(1).any(|ch| ch.is_ascii_uppercase()));
    let command = raw.split_once('-').is_some_and(|(verb, noun)| {
        verb.starts_with(|ch: char| ch.is_ascii_uppercase())
            && noun.starts_with(|ch: char| ch.is_ascii_uppercase())
            && identifier(verb)
            && identifier(noun)
    });
    let comment = ["//", "/*", "*", "#"]
        .iter()
        .any(|marker| line_head.starts_with(marker));
    let integer = raw
        .trim_end_matches(['}', ']', ')'])
        .strip_suffix(',')
        .or_else(|| following.starts_with(',').then_some(raw));
    let numeric_member = integer.is_some_and(|value| value.parse::<i64>().is_ok())
        && (line_head.is_empty() || line_head.ends_with(['{', ',']));
    let string_introducer = matches!(raw, "b" | "r" | "c" | "rb" | "br" | "f")
        && suffix.starts_with(['"', '\''])
        || language == "rust"
            && matches!(raw.trim_end_matches('#'), "r" | "br" | "cr")
            && suffix.starts_with('"');

    // 代码里的数组、对象或映射箭头在赋值号后起头，尚未给出口令值。
    let collection = matches!(raw, "[" | "{") || raw.starts_with("[{") || raw.starts_with("[[");
    let mapping_arrow = operator == '=' && raw == ">";
    collection
        || mapping_arrow
        || raw.contains("::")
        || raw.starts_with("&str")
        || raw.starts_with("*mut")
        || raw.starts_with("*const")
        || ["var.", "local.", "module."]
            .iter()
            .any(|root| raw.starts_with(root))
            && raw.split('.').all(identifier)
        || raw.split_once('(').is_some_and(|(name, args)| {
            name.split('.').all(identifier)
                && (args.is_empty()
                    || args.starts_with(')')
                    || args.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_'))
        })
        || typed
            && (string_introducer
                || !comment
                    && (numeric_member
                        || operator == ':' && (type_syntax(raw) || prefix.ends_with('$'))
                        || declaration && identifier(raw)
                        || member && identifier(raw) && following.starts_with(';')))
        || typed && !comment && member && symbol && following.starts_with(';')
        || language == "powershell" && command
        || language == "sql"
            && matches!(raw.to_ascii_lowercase().as_str(), "n" | "e" | "u&")
            && following.starts_with('\'')
        || operator == ':' && prefix.trim_end().ends_with('?')
        || ["==", "!=", "=>"]
            .iter()
            .any(|op| following.starts_with(op))
}

fn code_value_reference(
    key: &str,
    raw: &str,
    prefix: &str,
    suffix: &str,
    kind: &BlockKind,
) -> bool {
    let language = match kind {
        BlockKind::Code {
            language: Some(language),
        } => language.as_str(),
        _ => "",
    };
    let variable = raw.strip_prefix('$').is_some_and(|name| {
        identifier(name)
            || name
                .split_once(':')
                .is_some_and(|(scope, name)| identifier(scope) && identifier(name))
    });
    let format_argument = raw == "{}"
        || raw
            .strip_prefix('{')
            .and_then(|raw| raw.strip_suffix('}'))
            .is_some_and(|index| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()));
    let member_assignment = key.split_once('.').is_some_and(|(receiver, key)| {
        matches!(receiver, "this" | "self") && key.split('.').all(identifier)
    }) && suffix.trim_start_matches([' ', '\t']).starts_with(';')
        && identifier(raw)
        && raw.bytes().any(|b| b.is_ascii_uppercase())
        && raw
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    (shell(kind) || language == "powershell") && variable
        || language == "rust" && format_argument && prefix.contains("format!")
        || member_assignment
}

fn literal(
    key: &str,
    tail: &str,
    end: usize,
    prefix: &str,
    operator: char,
    kind: &BlockKind,
) -> bool {
    let (raw, suffix) = tail.split_at(end);
    let following = suffix.trim_start_matches([' ', '\t']);
    let joined_pass = key.ends_with("PASS")
        && key.len() > 4
        && key
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    if joined_pass
        && !prefix
            .split_ascii_whitespace()
            .next_back()
            .is_some_and(|word| {
                word.eq_ignore_ascii_case("export") || word.eq_ignore_ascii_case("set")
            })
        || raw.is_empty()
        || tail
            .strip_prefix('#')
            .is_some_and(|comment| comment.is_empty() || comment.starts_with(char::is_whitespace))
        || raw.starts_with('=')
        || template(raw)
        || reference(raw)
        || chinese_explanation(raw)
        || short_number_noise(key, raw, suffix)
        || super::key_last_segment(key).eq_ignore_ascii_case("oldpwd")
        || super::key_last_segment(key).eq_ignore_ascii_case("pwd") && raw.starts_with(['/', '~'])
        || code_value_reference(key, raw, prefix, suffix, kind)
        || code_expression(key, raw, prefix, operator, suffix, kind)
    {
        return false;
    }

    let word = raw.to_ascii_lowercase();
    let non_secret_word = matches!(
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
    );
    !(non_secret_word
        || word.starts_with("enc(")
        || word.starts_with("http://")
        || word.starts_with("https://")
        || word.starts_with("optional[")
        || word.strip_prefix("0x").is_some_and(|digits| {
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit())
        })
        || matches!(word.as_str(), "pwd" | "pass" | "password" | "passwd")
            && following.starts_with(['}', ')', ']']))
}

/// 旧口令只在可识别的源码内且捕获本身有语法证据时降噪。
pub(in crate::engine) fn legacy_code(
    rule: &str,
    raw: &str,
    before: &str,
    after: &str,
    kind: &BlockKind,
) -> bool {
    if !legacy_regex(rule)
        || raw.starts_with(['"', '\''])
        || !matches!(kind, BlockKind::Code { language: Some(lang) }
            if matches!(lang.as_str(), "rust" | "c" | "cpp" | "csharp" | "go" | "java" | "kotlin" | "python" | "javascript" | "typescript" | "swift" | "powershell"))
    {
        return false;
    }
    let Some((prefix, key, operator)) = lhs(before) else {
        return false;
    };
    code_expression(key, raw, prefix, operator, after, kind)
        && (operator == ':'
            && (prefix.contains(['(', '{', ','])
                || prefix.trim_start().starts_with("pub ")
                || raw.contains(['<', '['])
                || matches!(raw, "str" | "String" | "bool" | "int"))
            || raw.contains("::")
            || raw.starts_with(['&', '*'])
            || raw.contains('(')
            || ["const ", "let ", "var "]
                .iter()
                .any(|word| prefix.trim_start().starts_with(word)))
}

/// 提示词本身带冒号，而且和前一个字段的等号分开。
pub(in crate::engine) fn explicit_example(rule: &str, before: &str) -> bool {
    if !assignment_rule(rule) {
        return false;
    }
    let left =
        super::super::util::ceil_char_boundary(before, before.len().saturating_sub(CONTEXT_LIMIT));
    let Some((prefix, _, _)) = lhs(before[left..].trim_end_matches(['"', '\''])) else {
        return false;
    };
    let Some(label) = prefix
        .trim_end_matches([' ', '\t', '`'])
        .strip_suffix([':', '：'])
    else {
        return false;
    };
    let label = label.to_ascii_lowercase();
    ["示例", "例如", "example"].iter().any(|word| {
        label.strip_suffix(word).is_some_and(|head| {
            head.is_empty()
                || head.ends_with(|ch: char| {
                    ch.is_whitespace() || matches!(ch, '。' | '，' | '；' | ';' | ',')
                }) && !head.trim_end().ends_with('=')
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_008_password_assignment_respects_source_syntax() {
        let rust = BlockKind::Code {
            language: Some("rust".to_owned()),
        };
        for (index, (before, after, expected)) in [
            ("pub const LDAP_PWD: ", "&'static str;", false),
            ("fn bind(repo_password: ", "P2) {}", false),
            ("pub client_pwd: ", "[u8; 4],", false),
            ("pub rpc_password: ", "Option<&[u8]>,", false),
            ("export_pass: ", "21,", false),
            ("ROUTER_PASS = ", "136,", false),
            ("let cfg = Options { mode: 1, cache_pass: ", "12, };", false),
            ("let temporary_pwd = ", "br#\"mocked\"#;", false),
            ("let session_password = ", "b\"mocked\";", false),
            ("let import_pwd = ", "r\"illustration\";", false),
            (
                "macro_rules! read { ($user_password:",
                "expr) => {} }",
                false,
            ),
            ("/// `ServicePassword:", ":probe()` 返回当前状态", false),
            ("// DB_PASSWORD: ", "admin", true),
            ("// DB_PASSWORD: ", "[Pebble!51", true),
            ("DB_PASS = ", "123456", true),
            ("DB_PASS = ", "2", true),
            ("// DB_PASSWORD = ", "branch!1", true),
            ("// DB_PASSWORD = ", "ruby!27", true),
        ]
        .into_iter()
        .enumerate()
        {
            let text = format!("{before}{after}");
            let start = before.len();
            let candidate = Match::new(regex_automata::PatternID::ZERO, start..start + 1);
            assert_eq!(
                regex_value(UNQUOTED, &text, candidate, &rust).is_some(),
                expected,
                "第 {} 例",
                index + 1
            );
        }
    }

    #[test]
    fn ext_008_bare_password_noise_keeps_literals_that_resemble_noise() {
        let paragraph = BlockKind::Paragraph;
        let code = BlockKind::Code {
            language: Some("typescript".to_owned()),
        };
        // 每类三种说明、计数或引用，另放与其相似的两个字面量。
        for (index, (key, value, prefix, operator, kind, expected)) in [
            ("DB_PASSWORD", "详见值班手册", "", ':', &paragraph, false),
            ("DB_PASSWORD", "由值守人员提供", "", ':', &paragraph, false),
            ("DB_PASSWORD", "联系机房管理员", "", ':', &paragraph, false),
            ("DB_PASSWORD", "假如需临时开通", "", ':', &paragraph, false),
            ("DB_PASSWORD", "白露入北窗", "", ':', &paragraph, true),
            ("DB_PASSWORD", "若木听风", "", ':', &paragraph, true),
            ("DB_PASSWORD", "密码收藏7", "", ':', &paragraph, true),
            ("failed.numPass", "189", "", '=', &paragraph, false),
            ("QA_FIRST_PASS", "218", "", '=', &paragraph, false),
            ("max-pass", "227", "", '=', &paragraph, false),
            ("DB_PASS", "123456", "", '=', &paragraph, true),
            ("QA_FIRST_PASS", "218!", "", '=', &paragraph, true),
            (
                "profile.dbPassword",
                "KEY_FROM_RING;",
                "",
                '=',
                &code,
                false,
            ),
            ("saved_password", "SecretWrapper;", "", ':', &code, false),
            ("legacy_pwd", "resolveKey();", "const ", '=', &code, false),
            ("dbPassword", "KEY_FROM_RING", "", '=', &paragraph, true),
            ("profile.dbPassword", "Blue_Vault9!;", "", '=', &code, true),
            ("svc_password", "[", "", ':', &paragraph, false),
            ("service_pwd", "[{ min: 9 }]", "", ':', &paragraph, false),
            ("db_password", "[[item]]", "", '=', &code, false),
            ("DB_PASSWORD", "[BlueOak7!", "", '=', &paragraph, true),
            ("DB_PASSWORD", "{Alpine37!", "", '=', &paragraph, true),
            ("SERVICE_PWD", "> lookup", "", '=', &code, false),
            ("SQL_PASSWORD", "> keyring()", "", '=', &code, false),
            ("CACHE_PWD", "> KEY_FROM_ENV", "", '=', &paragraph, false),
            ("DB_PASSWORD", ">FroWnd17!", "", '=', &paragraph, true),
            ("DB_PASSWORD", ">Birch82#", "", ':', &paragraph, true),
            ("DB_PASSWORD", "$LOGIN_VALUE", "", '=', &paragraph, false),
            ("DB_PASSWORD", "${CRED_VALUE}", "", '=', &paragraph, false),
            ("DB_PASSWORD", "$27", "", '=', &paragraph, false),
            ("DB_PASSWORD", "$Grove!19", "", '=', &paragraph, true),
            ("DB_PASSWORD", "$1-spring", "", '=', &paragraph, true),
            ("DB_PASSWORD", "%CRED_VALUE%", "", '=', &paragraph, false),
            ("DB_PASSWORD", "%d", "", '=', &paragraph, false),
            ("DB_PASSWORD", "%v", "", '=', &paragraph, false),
            ("DB_PASSWORD", "%orchard37", "", '=', &paragraph, true),
            ("DB_PASSWORD", "%Branch9!", "", '=', &paragraph, true),
            ("DB_PASSWORD", "/srv/keys/db", "", '=', &paragraph, false),
            ("DB_PASSWORD", "./private.txt", "", '=', &paragraph, false),
            (
                "DB_PASSWORD",
                "../conf/recovery",
                "",
                '=',
                &paragraph,
                false,
            ),
            ("DB_PASSWORD", "/BlueOak7!", "", '=', &paragraph, true),
            ("DB_PASSWORD", "/alpine71", "", '=', &paragraph, true),
            ("DB_PASSWORD", "@db_pwd", "", '=', &paragraph, false),
            ("DB_PASSWORD", ":login_pass", "", '=', &paragraph, false),
            (
                "DB_PASSWORD",
                "@session_passphrase",
                "",
                '=',
                &paragraph,
                false,
            ),
            ("DB_PASSWORD", "@Alder17!", "", '=', &paragraph, true),
            ("DB_PASSWORD", ":quartz!17", "", '=', &paragraph, true),
        ]
        .into_iter()
        .enumerate()
        {
            let end = value_end(value, false, false);
            assert_eq!(
                literal(key, value, end, prefix, operator, kind),
                expected,
                "第 {} 例",
                index + 1
            );
        }
    }
}
