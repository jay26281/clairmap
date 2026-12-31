//! 模板与变量引用写法的值 → [`NoiseVerdict::Example`]（EXT-008）。
//!
//! 来源：detect-secrets（Apache-2.0）`detect_secrets/filters/heuristic.py` 的 `is_templated_secret`、
//! `is_prefixed_with_dollar_sign`；按本仓库写法改写，不照搬代码。
//!
//! [`super::placeholder`] 已经认整个值以 `${`、`{{`、`%(`、`<…>` 等起头的占位符；这里补它没有的几种写法：
//!
//! - `$DB_PASSWORD`、`$env:DB_PASSWORD`（shell 与 PowerShell 的变量）：`$` 后面是带 `_` 或全大写的标识符——
//!   `$ecret99` 这种以 `$` 开头的真实口令不算；
//! - `%DB_PASSWORD%`（Windows 批处理的环境变量）；
//! - `{password}`、`{0}`、`#{db.password}`（格式化串与 Spring / Ruby 的插值）；
//! - `@DB_PASSWORD@`（Maven 资源过滤、autoconf）、`__DB_PASSWORD__`（部署脚本的替换标记）；
//! - 值中间夹着完整的 `${…}` 或 `{{…}}`（`prefix-${SUFFIX}`）。
//!
//! 和占位符一样不丢弃：打 `example` 标记、置信度封顶 0.3。只看凭据、访问密钥、口令哈希与账号。

use clairmap_contracts::ontology::EntityType;

use super::{NoiseContext, NoiseFilter, NoiseVerdict};

pub(crate) static TEMPLATE_REFERENCE: TemplateReference = TemplateReference;

pub(crate) const NAME: &str = "template_reference";

pub(crate) struct TemplateReference;

impl NoiseFilter for TemplateReference {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        if !matches!(
            ctx.entity_type,
            EntityType::Credential
                | EntityType::AccessKey
                | EntityType::PasswordHash
                | EntityType::Account
        ) {
            return NoiseVerdict::Keep;
        }
        if is_template(ctx.value.trim()) {
            NoiseVerdict::Example
        } else {
            NoiseVerdict::Keep
        }
    }
}

fn is_template(value: &str) -> bool {
    if let Some(name) = value.strip_prefix('$') {
        let name = name
            .strip_prefix("env:")
            .or_else(|| name.strip_prefix("ENV:"))
            .unwrap_or(name);
        if is_variable_name(name) {
            return true;
        }
    }
    let wrapped = |open: &str, close: &str| {
        value.len() > open.len() + close.len()
            && value.starts_with(open)
            && value.ends_with(close)
            && is_reference_body(&value[open.len()..value.len() - close.len()])
    };
    if wrapped("%", "%") || wrapped("#{", "}") || wrapped("{", "}") {
        return true;
    }
    // `@…@` 与 `__…__` 只认全大写的名字（`@dmin@` 这样的口令留着）
    for (open, close) in [("@", "@"), ("__", "__")] {
        if let Some(inner) = value
            .strip_prefix(open)
            .and_then(|rest| rest.strip_suffix(close))
            && inner.len() >= 2
            && inner
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            && inner.starts_with(|c: char| c.is_ascii_uppercase())
        {
            return true;
        }
    }
    contains_closed(value, "${", "}") || contains_closed(value, "{{", "}}")
}

/// 环境变量名：至少两个字符的标识符，带 `_` 或字母全大写。
fn is_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() >= 2
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && (name.contains('_') || !name.chars().any(|c| c.is_ascii_lowercase()))
}

/// 插值的内部：标识符、点号路径或数字下标（`password`、`db.password`、`0`）。
fn is_reference_body(body: &str) -> bool {
    !body.is_empty()
        && body.len() <= 64
        && body.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && body
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// 值里有一段完整的 `open … close`，中间是插值的内部。
fn contains_closed(value: &str, open: &str, close: &str) -> bool {
    value.find(open).is_some_and(|start| {
        let rest = &value[start + open.len()..];
        rest.find(close)
            .is_some_and(|end| is_reference_body(rest[..end].trim()))
    })
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;

    use super::*;

    fn judge(entity_type: EntityType, value: &str) -> NoiseVerdict {
        TEMPLATE_REFERENCE.judge(&NoiseContext {
            occurrence: None,
            entity_type,
            value,
            line: value,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    #[test]
    fn ext_008_template_reference_marks_variables() {
        // REQ: EXT-008
        for value in [
            "$DB_PASSWORD",
            "$env:APP_SECRET",
            "%DB_PASS%",
            "{password}",
            "{0}",
            "#{db.password}",
            "@JDBC_PASSWORD@",
            "__DEPLOY_TOKEN__",
            "pre-${SUFFIX}",
            "tk_{{ vault_token }}",
        ] {
            assert_eq!(
                judge(EntityType::Credential, value),
                NoiseVerdict::Example,
                "{value}"
            );
        }
        assert_eq!(
            judge(EntityType::AccessKey, "$ACCESS_KEY_ID"),
            NoiseVerdict::Example
        );
    }

    #[test]
    fn ext_008_template_reference_keeps_real_values() {
        // REQ: EXT-008
        for value in [
            "$ecret99",
            "Admin@123",
            "%pass word%",
            "{not a var}",
            "p@ss@",
            "@dmin@",
            "__init__",
            "Lc#Core2026",
        ] {
            assert_eq!(
                judge(EntityType::Credential, value),
                NoiseVerdict::Keep,
                "{value}"
            );
        }
        assert_eq!(judge(EntityType::Url, "$DB_PASSWORD"), NoiseVerdict::Keep);
    }

    #[test]
    fn ext_008_template_reference_edge_inputs() {
        // REQ: EXT-008
        for value in [
            "",
            "a",
            "$",
            "%",
            "@@",
            "${",
            "{{}}",
            "%口令%",
            "${口令}",
            "口令",
        ] {
            assert_eq!(
                judge(EntityType::Credential, value),
                NoiseVerdict::Keep,
                "{value}"
            );
        }
    }
}
