//! 由常见英文词拼成的标识符被当成口令或密钥 → [`NoiseVerdict::Example`]（EXT-008）。
//!
//! 来源：CredSweeper（MIT）`credsweeper/filters/value_dictionary_keyword_check.py`、`value_camel_case_check.py`、
//! `value_last_word_check.py` 的思路（值是字典词或驼峰拼起来的变量名就不是秘密）；按本仓库写法改写，词表自拟，
//! 不照搬代码与词表。
//!
//! `password: newPassword`、`"secret": "SECRET_KEY"`、`api_key = api-key-value`：值是变量名、键名或说明文字，
//! 由 [`COMMON_WORDS`] 里的词拼成。判据：值只有 ASCII 字母与 `_`、`-`、`.` 分隔符（没有数字与其他符号），
//! 按分隔符与小驼峰切成至少两个词，每个词都在词表里，且写法是小驼峰（`newPassword`）或带分隔符
//! （`SECRET_KEY`、`api-key`）。大驼峰（`AdminPassword`）与连写（`adminpassword`）可能是真实的弱口令，留着。
//!
//! 不丢弃：打 `example` 标记、置信度封顶 0.3，使用者仍能看到这一处。只看凭据与访问密钥。

use clairmap_contracts::ontology::EntityType;

use super::{NoiseContext, NoiseFilter, NoiseVerdict};

pub(crate) static WORD_IDENTIFIER: WordIdentifier = WordIdentifier;

pub(crate) const NAME: &str = "word_identifier";

/// 代码与配置里常见的词（小写）。只收拼变量名、键名的词；弱口令里常见的 `admin`、`root`、`master`、`pass`、`my`
/// 不收（`admin_pass`、`root.master` 可能就是口令）。
const COMMON_WORDS: &[&str] = &[
    "access",
    "account",
    "api",
    "app",
    "auth",
    "authentication",
    "authorization",
    "base",
    "bearer",
    "cache",
    "cert",
    "change",
    "client",
    "code",
    "config",
    "confirm",
    "confirmation",
    "connection",
    "consumer",
    "context",
    "cookie",
    "credential",
    "credentials",
    "current",
    "data",
    "database",
    "db",
    "default",
    "dev",
    "encrypted",
    "encryption",
    "env",
    "example",
    "field",
    "file",
    "form",
    "get",
    "hash",
    "hashed",
    "header",
    "id",
    "input",
    "internal",
    "jwt",
    "key",
    "keys",
    "local",
    "login",
    "name",
    "new",
    "none",
    "not",
    "null",
    "oauth",
    "old",
    "param",
    "passphrase",
    "password",
    "passwords",
    "path",
    "pin",
    "private",
    "prod",
    "public",
    "pwd",
    "random",
    "redis",
    "refresh",
    "remote",
    "repeat",
    "request",
    "required",
    "reset",
    "response",
    "salt",
    "sample",
    "secret",
    "secrets",
    "server",
    "service",
    "session",
    "set",
    "sign",
    "signing",
    "smtp",
    "some",
    "string",
    "temp",
    "test",
    "text",
    "the",
    "this",
    "token",
    "tokens",
    "type",
    "update",
    "user",
    "username",
    "valid",
    "validate",
    "value",
    "var",
    "variable",
    "verify",
    "your",
];

pub(crate) struct WordIdentifier;

impl NoiseFilter for WordIdentifier {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        if !matches!(
            ctx.entity_type,
            EntityType::Credential | EntityType::AccessKey
        ) {
            return NoiseVerdict::Keep;
        }
        if is_word_identifier(ctx.value.trim()) {
            NoiseVerdict::Example
        } else {
            NoiseVerdict::Keep
        }
    }
}

fn is_word_identifier(value: &str) -> bool {
    if value.len() < 4
        || value.len() > 64
        || !value
            .chars()
            .all(|c| c.is_ascii_alphabetic() || matches!(c, '_' | '-' | '.'))
        || !value.starts_with(|c: char| c.is_ascii_alphabetic())
    {
        return false;
    }
    let separated = value.contains(['_', '-', '.']);
    let lower_camel = !separated
        && value.starts_with(|c: char| c.is_ascii_lowercase())
        && value.chars().any(|c| c.is_ascii_uppercase());
    if !(separated || lower_camel) {
        return false;
    }
    let mut words = 0usize;
    for piece in value.split(['_', '-', '.']) {
        if piece.is_empty() {
            continue;
        }
        let all_upper = !piece.chars().any(|c| c.is_ascii_lowercase());
        let mut start = 0usize;
        let bytes = piece.as_bytes();
        for index in 1..=bytes.len() {
            let boundary =
                index == bytes.len() || (!all_upper && bytes[index].is_ascii_uppercase());
            if boundary {
                let word = piece[start..index].to_ascii_lowercase();
                if !COMMON_WORDS.contains(&word.as_str()) {
                    return false;
                }
                words += 1;
                start = index;
            }
        }
    }
    words >= 2
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;

    use super::*;

    fn judge(entity_type: EntityType, value: &str) -> NoiseVerdict {
        WORD_IDENTIFIER.judge(&NoiseContext {
            occurrence: None,
            entity_type,
            value,
            line: value,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    #[test]
    fn ext_008_word_identifier_marks_variable_names() {
        // REQ: EXT-008
        for value in [
            "newPassword",
            "SECRET_KEY",
            "api-key-value",
            "confirmPassword",
            "db.password",
            "client_secret",
        ] {
            assert_eq!(
                judge(EntityType::Credential, value),
                NoiseVerdict::Example,
                "{value}"
            );
        }
        assert_eq!(
            judge(EntityType::AccessKey, "ACCESS_KEY_ID"),
            NoiseVerdict::Example
        );
    }

    #[test]
    fn ext_008_word_identifier_keeps_passwords() {
        // REQ: EXT-008
        for value in [
            "AdminPassword",
            "adminpassword",
            "password",
            "Admin@123",
            "purple_monkey",
            "newPassword2026",
            "Lc#Core2026",
        ] {
            assert_eq!(
                judge(EntityType::Credential, value),
                NoiseVerdict::Keep,
                "{value}"
            );
        }
        assert_eq!(
            judge(EntityType::PasswordHash, "SECRET_KEY"),
            NoiseVerdict::Keep
        );
    }

    #[test]
    fn ext_008_word_identifier_edge_inputs() {
        // REQ: EXT-008
        for value in [
            "",
            "a",
            "_",
            "--",
            "口令",
            "new口令",
            "newPassword口令",
            "é_key",
        ] {
            assert_eq!(
                judge(EntityType::Credential, value),
                NoiseVerdict::Keep,
                "{value}"
            );
        }
    }
}
