//! 新裸值规则的赋值边界和局部检查。

use clairmap_contracts::ir::BlockKind;

use super::floor_char_boundary;

pub const UNQUOTED_PASSWORD_RULE: &str = "clairmap.credential/cred.assignment-password-unquoted";
const VALUE_LIMIT: usize = 256;
pub(in crate::engine) const CONTEXT_LIMIT: usize = 128;
// 与 URL 查询规则允许的原文长度一致。只在键紧接查询参数分隔符时查找。
const URL_CONTEXT_LIMIT: usize = 4096;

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

fn script(kind: &BlockKind) -> bool {
    matches!(kind, BlockKind::Code { language: Some(language) } if matches!(
        language.as_str(),
        "shell" | "sh" | "bash" | "zsh" | "fish" | "powershell" | "batch" | "bat" | "cmd"
    ))
}

fn source_code(kind: &BlockKind) -> bool {
    matches!(kind, BlockKind::Code { language: Some(language) } if !matches!(
        language.as_str(),
        "dockerfile" | "docker" | "compose" | "yaml" | "yml" | "env" | "dotenv"
            | "properties" | "ini" | "toml" | "text" | "txt" | "plain" | "plaintext"
    )) && !script(kind)
}

/// 只在当前块收值完整、后缀无歧义的赋值。
pub(super) fn value_end_for_match(text: &str, start: usize, kind: &BlockKind) -> Option<usize> {
    let left = super::super::util::ceil_char_boundary(text, start.saturating_sub(CONTEXT_LIMIT));
    let before = text[left..start].rsplit(['\r', '\n']).next()?;
    let (prefix, key, operator) = lhs(before)?;
    if prefix.ends_with(['?', '&']) {
        let url_left =
            super::super::util::ceil_char_boundary(text, start.saturating_sub(URL_CONTEXT_LIMIT));
        if lhs(&text[url_left..start]).is_some_and(|(head, _, _)| url_query(head)) {
            return None;
        }
    }

    let preceding = prefix.trim_end_matches([' ', '\t']).chars().next_back();
    if preceding.is_some_and(|ch| matches!(ch, '“' | '‘' | '「' | '『')) {
        return None;
    }
    let quote = preceding.filter(|ch| matches!(ch, '"' | '\'' | '`'));
    let right = floor_char_boundary(text, start.saturating_add(VALUE_LIMIT + CONTEXT_LIMIT));
    let tail = &text[start..right];
    let end = tail
        .find(|ch: char| {
            !ch.is_ascii_graphic()
                || matches!(
                    ch,
                    '(' | ')'
                        | '{'
                        | '}'
                        | '['
                        | ']'
                        | '<'
                        | '>'
                        | '$'
                        | '"'
                        | '\''
                        | '`'
                        | ','
                        | ';'
                        | '&'
                        | '\\'
                )
        })
        .unwrap_or(tail.len());
    if end == 0 || end > VALUE_LIMIT || (end == tail.len() && right < text.len()) {
        return None;
    }
    let (raw, suffix) = tail.split_at(end);
    if raw.ends_with(['.', ':', '?']) || operator == ':' && raw.starts_with(':') {
        return None;
    }
    if let Some(quote) = quote {
        let after = suffix.strip_prefix(quote)?;
        if quote != '`' && !valid_quoted_suffix(after, kind) {
            return None;
        }
    } else if raw.contains('|') || source_code(kind) || !valid_suffix(suffix) {
        return None;
    }
    literal(key, raw, suffix, prefix, operator, kind).then_some(start + end)
}

fn valid_suffix(suffix: &str) -> bool {
    let Some(ch) = suffix.chars().next() else {
        return true;
    };
    if ch.is_whitespace() || matches!(ch, '，' | '。' | '；' | '、' | '）') {
        return true;
    }
    if !matches!(ch, ',' | ';') {
        return false;
    }
    // 行尾的标点可能属于口令。逗号或分号须有可分开的后文才是分隔符。
    let after = &suffix[1..];
    after.starts_with(|c: char| {
        matches!(
            c,
            '\u{3400}'..='\u{9fff}' | '，' | '。' | '；' | '、' | '）'
        )
    }) || after.starts_with([' ', '\t'])
        && !after
            .split(['\r', '\n'])
            .next()
            .unwrap_or_default()
            .trim()
            .is_empty()
}

fn valid_quoted_suffix(suffix: &str, kind: &BlockKind) -> bool {
    suffix.chars().next().is_none_or(|ch| {
        ch.is_whitespace()
            || matches!(ch, ';' | ')' | ']' | '}' | '|' | '&' | '<' | '>')
            || matches!(ch, '\u{3001}'..='\u{3030}' | '\u{3400}'..='\u{4dbf}'
                | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'
                | '\u{20000}'..='\u{323af}' | '，' | '；' | '：' | '！' | '？' | '）' | '（'
                | '“' | '”' | '‘' | '’' | '…' | '—' | '－' | '．')
            || ch == ',' && !script(kind)
    })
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

fn identifier(text: &str) -> bool {
    text.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn count_key(key: &str) -> bool {
    let lower = key.rsplit('.').next().unwrap_or(key).to_ascii_lowercase();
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

fn reference(raw: &str) -> bool {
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

    ["./", "../", "vault:"]
        .iter()
        .any(|marker| raw.starts_with(marker))
        || ["!vault", "!ref", "!secret"]
            .iter()
            .any(|tag| raw.eq_ignore_ascii_case(tag))
        || raw.strip_prefix('%').is_some_and(|value| {
            value.strip_suffix('%').is_some_and(identifier)
                || matches!(value, "s" | "d" | "i" | "u" | "f" | "x" | "X" | "v")
                || matches!(value.as_bytes(), [b'*' | b'1'..=b'9'] | [b'~', b'1'..=b'9'])
        })
        || raw.strip_prefix([':', '@']).is_some_and(bind_parameter)
        || rooted_path
}

fn code_expression(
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
    let command = raw.split_once('-').is_some_and(|(verb, noun)| {
        verb.starts_with(|ch: char| ch.is_ascii_uppercase())
            && noun.starts_with(|ch: char| ch.is_ascii_uppercase())
            && identifier(verb)
            && identifier(noun)
    });
    let following = suffix.trim_start_matches([' ', '\t']);
    raw.contains("::")
        || raw.starts_with("*mut")
        || raw.starts_with("*const")
        || ["var.", "local.", "module."]
            .iter()
            .any(|root| raw.starts_with(root))
            && raw.split('.').all(identifier)
        || language == "powershell" && command
        || operator == ':' && prefix.trim_end().ends_with('?')
        || ["==", "!=", "=>"]
            .iter()
            .any(|op| following.starts_with(op))
}

fn member_assignment(key: &str, raw: &str, suffix: &str) -> bool {
    key.split_once('.').is_some_and(|(receiver, key)| {
        matches!(receiver, "this" | "self") && key.split('.').all(identifier)
    }) && suffix.trim_start_matches([' ', '\t']).starts_with(';')
        && identifier(raw)
        && raw.bytes().any(|b| b.is_ascii_uppercase())
        && raw
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

fn literal(
    key: &str,
    raw: &str,
    suffix: &str,
    prefix: &str,
    operator: char,
    kind: &BlockKind,
) -> bool {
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
        || raw == "#"
        || raw.starts_with('=')
        || raw.bytes().all(|byte| byte == b'*')
        || reference(raw)
        || short_number_noise(key, raw, suffix)
        || super::key_last_segment(key).eq_ignore_ascii_case("oldpwd")
        || super::key_last_segment(key).eq_ignore_ascii_case("pwd") && raw.starts_with(['/', '~'])
        || member_assignment(key, raw, suffix)
        || code_expression(raw, prefix, operator, suffix, kind)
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
        || word.starts_with("http://")
        || word.starts_with("https://")
        || word.strip_prefix("0x").is_some_and(|digits| {
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_hexdigit())
        })
        || matches!(word.as_str(), "pwd" | "pass" | "password" | "passwd")
            && suffix
                .trim_start_matches([' ', '\t'])
                .starts_with(['}', ')', ']']))
}

/// 只认赋值紧邻的独立示例标签。
pub(in crate::engine) fn explicit_example(before: &str) -> bool {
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
            let head = head.trim_end();
            head.is_empty()
                || matches!(head, "#" | "//" | "-" | "*" | ">")
                || head.ends_with(['。', '，', '；', ';', ','])
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_008_bare_assignment_rejects_ambiguous_values_whole() {
        let paragraph = BlockKind::Paragraph;
        for text in [
            "配置为 {DB_PASSWORD=${DB_PASSWORD}}",
            "配置为 (DB_PASSWORD=$(cat /run/db))",
            "DB_PASSWORD=Lake83. ./run.sh",
            "DB_PASSWORD=Oak!72.",
            "DB_PASSWORD=Oak!72?",
            "DB_PASSWORD=Oak!72,",
            "DB_PASSWORD=Oak!72;",
            "DB_PASSWORD=Oak!72:",
            "DB_PASSWORD=Oak72,2FA_PASSWORD=Beech99",
            "DB_PASSWORD=Oak!72”",
            "“DB_PASSWORD=Oak!72",
            "DB_PASSWORD::Oak!72",
            "`DB_PASSWORD=Oak!72",
            "DB_PASSWORD=Oak!72'",
        ] {
            let start = text.find("DB_PASSWORD").unwrap() + "DB_PASSWORD=".len();
            assert_eq!(value_end_for_match(text, start, &paragraph), None, "{text}");
        }
    }

    #[test]
    fn ext_008_bare_password_keeps_only_unambiguous_assignments() {
        let paragraph = BlockKind::Paragraph;
        for (text, language, expected) in [
            ("DB_PASSWORD=Owl!87 # 注释", None, Some("Owl!87")),
            ("DB_PASSWORD=Owl!87；上线前换", None, Some("Owl!87")),
            ("DB_PASSWORD=Owl!87）", None, Some("Owl!87")),
            ("DB_PASSWORD=Owl!87; user admin", None, Some("Owl!87")),
            ("DB_PASSWORD=Owl!87,上线前换", None, Some("Owl!87")),
            ("Environment=\"DB_PASSWORD=Owl!87\"", None, Some("Owl!87")),
            ("`DB_PASSWORD=Owl!87`", None, Some("Owl!87")),
            ("dbPassword = cachedValue7;", Some("javascript"), None),
            ("// DB_PASSWORD=Owl!87", Some("rust"), None),
            (r#"// "DB_PASSWORD=Owl!87""#, Some("rust"), Some("Owl!87")),
            ("export DB_PASSWORD=Owl!87", Some("shell"), Some("Owl!87")),
            ("DB_PASSWORD: 请找管理员领取", None, None),
            ("DB_PASSWORD=%CRED_VALUE%", None, None),
            ("DB_PASSWORD=/srv/keys/db", None, None),
            ("DB_PASSWORD=/BlueOak7!", None, Some("/BlueOak7!")),
            ("QA_FIRST_PASS=218", None, None),
            ("QA_FIRST_PASS=218!", None, Some("218!")),
            ("DB_PASS=123456", None, Some("123456")),
            ("DB_PASSWORD=required", None, None),
        ] {
            let kind = language.map(|name: &str| BlockKind::Code {
                language: Some(name.to_owned()),
            });
            let start = text.find(['=', ':']).unwrap() + 1;
            let start = if text.starts_with("Environment") {
                "Environment=\"DB_PASSWORD=".len()
            } else {
                start + text[start..].len() - text[start..].trim_start().len()
            };
            let end = value_end_for_match(text, start, kind.as_ref().unwrap_or(&paragraph));
            assert_eq!(end.map(|end| &text[start..end]), expected, "{text}");
        }
    }
}
