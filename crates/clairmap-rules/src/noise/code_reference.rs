//! 代码里的间接引用被当成口令或密钥 → [`NoiseVerdict::Suppress`]（EXT-008）。
//!
//! 来源：detect-secrets（Apache-2.0）`detect_secrets/filters/heuristic.py` 的 `is_indirect_reference`，
//! CredSweeper（MIT）`credsweeper/filters/value_method_check.py` 的思路；按本仓库写法改写，不照搬代码。
//!
//! `password = get_password()`、`secret: os.environ["APP_SECRET"]`、`token = config.api_token`、`pwd = dbPassword;`：
//! 赋值号右边是函数调用、下标取值、属性链或另一个变量，值在别处，这一行没有秘密。判据（值没有被引号包着时才看，
//! 引号里的串是字面量）：
//!
//! - **调用与下标**：值是标识符链（`a.b.c`），紧跟着 `(` 或 `[`；或值本身就是“标识符链 + 括号”（`get_password()`、
//!   `os.environ[`、`request.headers['apikey']`）；
//! - **属性链**：两段以上的标识符链，首段是常见的对象名（`config`、`settings`、`os`、`process`、`self`、`this`、`args`…），
//!   或末段是秘密的名字（`password`、`secret`、`token`、`api_key`…）：`config.password`、`process.env.DB_PASS`；
//! - **变量**：小驼峰（`dbPassword`）或全大写下划线（`DB_PASSWORD`）的标识符里带秘密的名字，且值后面紧跟语句结束的
//!   `;`、`)` 或 `,`（`.env` 里的 `PASS=DB_PASSWORD` 后面没有这些，不算）。
//!
//! 只看凭据、访问密钥与口令哈希。真实口令里也可能有点号（`Lc.Core.2026`）：段以数字开头的不是标识符链，留着。

use clairmap_contracts::ontology::EntityType;

use super::hash_like_commit::is_secret_type;
use super::util::any_occurrence;
use super::{NoiseContext, NoiseFilter, NoiseVerdict, suppress};

pub(crate) static CODE_REFERENCE: CodeReference = CodeReference;

pub(crate) const NAME: &str = "code_reference";

/// 属性链的常见首段（小写比较）。
const OBJECT_WORDS: [&str; 24] = [
    "app", "args", "cfg", "conf", "config", "context", "ctx", "env", "environ", "options", "opts",
    "os", "params", "process", "props", "request", "req", "secrets", "self", "settings", "system",
    "this", "vars", "window",
];

/// 秘密的名字片段（小写比较，出现在末段或变量名里）。
const SECRET_WORDS: [&str; 9] = [
    "password",
    "passwd",
    "pwd",
    "secret",
    "token",
    "apikey",
    "api_key",
    "credential",
    "passphrase",
];

pub(crate) struct CodeReference;

impl NoiseFilter for CodeReference {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        if !is_secret_type(ctx.entity_type) || ctx.entity_type == EntityType::PasswordHash {
            return NoiseVerdict::Keep;
        }
        let value = ctx.value.trim();
        if value.is_empty() || value.len() > 256 {
            return NoiseVerdict::Keep;
        }
        let reference = any_occurrence(ctx.line, value, |occurrence| {
            let quoted = occurrence.before.ends_with(['"', '\'', '`'])
                && occurrence.after.starts_with(['"', '\'', '`']);
            !quoted && is_reference(value, occurrence.after)
        });
        if reference {
            suppress(NAME)
        } else {
            NoiseVerdict::Keep
        }
    }
}

/// 值（及其后面紧跟的文本）是代码里的间接引用。
fn is_reference(value: &str, after: &str) -> bool {
    // 值本身是“标识符链 + 括号”：`get_password()`、`os.environ[`、`request.headers['apikey']`
    if let Some(open) = value.find(['(', '['])
        && open > 0
        && is_identifier_chain(&value[..open])
        && (value.ends_with([')', ']']) || open == value.len() - 1)
    {
        return true;
    }
    if !is_identifier_chain(value) {
        return false;
    }
    if after.starts_with(['(', '[']) {
        return true;
    }
    let segments: Vec<&str> = value.split('.').collect();
    if segments.len() >= 2 {
        let first = segments[0].to_ascii_lowercase();
        let last = segments[segments.len() - 1].to_ascii_lowercase();
        return OBJECT_WORDS.contains(&first.as_str())
            || SECRET_WORDS.iter().any(|word| last.contains(word));
    }
    let lower = value.to_ascii_lowercase();
    let statement_end = after
        .trim_start_matches([' ', '\t'])
        .starts_with([';', ')', ',']);
    statement_end
        && SECRET_WORDS.iter().any(|word| lower.contains(word))
        && (is_lower_camel(value) || is_upper_snake(value))
}

/// 点号连接的标识符：每段以字母、`_` 或 `$` 开头，其余是字母数字、`_`、`$`。
fn is_identifier_chain(text: &str) -> bool {
    !text.is_empty()
        && text.split('.').all(|segment| {
            let mut chars = segment.chars();
            chars
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
        })
}

/// 小驼峰：小写字母开头，后面有大写字母，只有 ASCII 字母数字。
fn is_lower_camel(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_lowercase())
        && text.chars().any(|c| c.is_ascii_uppercase())
        && text.chars().all(|c| c.is_ascii_alphanumeric())
}

/// 全大写下划线：至少一个 `_`，字母全是大写。
fn is_upper_snake(text: &str) -> bool {
    text.contains('_')
        && text.starts_with(|c: char| c.is_ascii_uppercase())
        && text
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;

    use super::*;

    fn judge(value: &str, line: &str) -> NoiseVerdict {
        CODE_REFERENCE.judge(&NoiseContext {
            entity_type: EntityType::Credential,
            value,
            line,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    #[test]
    fn ext_008_code_reference_suppresses_indirect_values() {
        // REQ: EXT-008
        for (value, line) in [
            ("get_password()", "password = get_password()"),
            ("os.environ[", "secret: os.environ[\"APP_SECRET\"]"),
            ("config.password", "db_password = config.password"),
            (
                "process.env.DB_PASS",
                "const password = process.env.DB_PASS;",
            ),
            ("dbPassword", "conn.password = dbPassword;"),
            ("DB_PASSWORD", "connect(user, DB_PASSWORD)"),
        ] {
            assert_eq!(judge(value, line), NoiseVerdict::Suppress, "{line}");
        }
        assert!(
            super::super::take_suppressed_by_filter()
                .iter()
                .any(|(name, count)| *name == NAME && *count == 6)
        );
    }

    #[test]
    fn ext_008_code_reference_keeps_literals() {
        // REQ: EXT-008
        for (value, line) in [
            ("config.password", "password = \"config.password\""),
            ("Lc.Core.2026", "password = Lc.Core.2026"),
            ("Admin@123", "password = Admin@123"),
            ("DB_PASSWORD", "PASS=DB_PASSWORD"),
            ("myPassword1", "password=myPassword1"),
            ("abc.def", "password = abc.def"),
        ] {
            assert_eq!(judge(value, line), NoiseVerdict::Keep, "{line}");
        }
    }
}
