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

/// 短数字只有在实际命中的口令赋值中才有充分的语义。匹配口令词的普通句子不算。
pub(in crate::engine) fn explicit_assignment(rule: &str, key: Option<&str>, before: &str) -> bool {
    if key.is_some() && key_value_rule(rule) {
        return true;
    }
    (regex_rule(rule) || rule == "clairmap.credential/cred.assignment-password")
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

pub(super) fn regex_value(rule: &str, text: &str, value: Match, kind: &BlockKind) -> Option<Match> {
    if value.end() > text.len() {
        return (rule != UNQUOTED).then_some(value);
    }
    let start = value.start();
    let left = super::super::util::ceil_char_boundary(text, start.saturating_sub(CONTEXT_LIMIT));
    let before = &text[left..start];
    let before = before.rsplit(['\r', '\n']).next().unwrap_or(before);
    let Some((prefix, key, operator)) = lhs(before) else {
        return (rule != UNQUOTED).then_some(value);
    };
    if text[value.range()].starts_with(['"', '\'']) {
        return Some(value);
    }
    let right = floor_char_boundary(text, start.saturating_add(VALUE_LIMIT + CONTEXT_LIMIT));
    let tail = &text[start..right];
    // 完整 URL 保留现有 URL 与 JDBC 规则的取值、类别和排除方式。
    if url_query(prefix) {
        return (rule != UNQUOTED).then_some(value);
    }
    if operator == ':' && before.ends_with(':') && tail.starts_with(':') {
        return None;
    }
    let shell = matches!(kind, BlockKind::Code { language: Some(lang) }
        if matches!(lang.as_str(), "shell" | "sh" | "bash" | "zsh"));
    let end = value_end(tail, shell, shell || docker_instruction(kind, prefix));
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

fn value_end(tail: &str, shell: bool, continuation: bool) -> usize {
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
            '&' => {
                after.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
                    && after.trim_start_matches(key_char).starts_with('=')
            }
            '.' => next.is_empty() || next.starts_with(['\r', '\n']),
            '\\' if continuation => next.is_empty() || next.starts_with(['\r', '\n']),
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
    raw.chars().all(|ch| {
        matches!(ch,
        '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}'
        | '\u{20000}'..='\u{2FA1F}' | '\u{30000}'..='\u{323AF}')
    }) && ([
        "见",
        "参考",
        "同上",
        "待",
        "另行",
        "联系",
        "询问",
        "保管",
        "保险柜",
        "托管",
        "口令",
        "密码",
    ]
    .iter()
        .any(|word| raw.contains(word))
            || raw
                .split_once('由')
                .is_some_and(|(_, rest)| rest.contains("提供"))
            // 只有首段本身像一整段条件从句才滤；不会查看逗号后面的文字。
            || raw.chars().count() >= 6
                && ["若", "如果", "倘若", "假如", "只要"].iter().any(|word| raw.starts_with(word)))
}

fn reference(raw: &str) -> bool {
    let identifier_or_position = |value: &str| {
        identifier(value) || !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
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
        || raw.starts_with(['{', '<', '[']) && raw.ends_with(['}', '>', ']'])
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
        || member && symbol && following.starts_with(';')
        || language == "powershell" && command
        || language == "sql"
            && matches!(raw.to_ascii_lowercase().as_str(), "n" | "e" | "u&")
            && following.starts_with('\'')
        || operator == ':' && prefix.trim_end().ends_with('?')
        || ["==", "!=", "=>"]
            .iter()
            .any(|op| following.starts_with(op))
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
    if raw.is_empty()
        || tail
            .strip_prefix('#')
            .is_some_and(|comment| comment.is_empty() || comment.starts_with(char::is_whitespace))
        || raw.starts_with('=')
        || reference(raw)
        || chinese_explanation(raw)
        || raw.bytes().all(|b| b.is_ascii_digit()) && count_key(key)
        || super::key_last_segment(key).eq_ignore_ascii_case("oldpwd")
        || super::key_last_segment(key).eq_ignore_ascii_case("pwd") && raw.starts_with(['/', '~'])
        || code_expression(key, raw, prefix, operator, suffix, kind)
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
        || word.starts_with("optional[")
        || word.strip_prefix("0x").is_some_and(|digits| {
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit())
        })
        || matches!(word.as_str(), "pwd" | "pass" | "password" | "passwd")
            && following.starts_with(['}', ')', ']'])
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
