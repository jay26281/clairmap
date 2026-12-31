//! 接口文档（Swagger / OpenAPI）里示例字段的值 → [`NoiseVerdict::Example`]（EXT-008）。
//!
//! 来源：detect-secrets（Apache-2.0）`detect_secrets/filters/heuristic.py` 的 `is_swagger_file`（按文件名整文件跳过
//! Swagger 文件）；按本仓库写法改写，不照搬代码。
//!
//! 过滤器看不到文件名，改看值前面紧挨着的键名：`"example": "…"`、`example: …`、`x-example: …`、`"examples": ["…"]`、
//! `sample_value: …`。接口文档里的这些值是写文档的人填的示例，不是秘密；键值块（YAML、JSON 展开后）看键路径的末段。
//! 不丢弃：打 `example` 标记、置信度封顶 0.3。只看凭据、访问密钥与口令哈希。

use clairmap_contracts::ontology::EntityType;

use super::hash_like_commit::is_secret_type;
use super::util::{block_key, ends_with_label, last_key_segment};
use super::{NoiseContext, NoiseFilter, NoiseVerdict};

pub(crate) static OPENAPI_EXAMPLE: OpenapiExample = OpenapiExample;

pub(crate) const NAME: &str = "openapi_example";

const EXAMPLE_LABELS: [&str; 5] = [
    "example",
    "examples",
    "x-example",
    "sample_value",
    "example_value",
];

pub(crate) struct OpenapiExample;

impl NoiseFilter for OpenapiExample {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        if !is_secret_type(ctx.entity_type) {
            return NoiseVerdict::Keep;
        }
        let keyed = block_key(ctx.block_kind).is_some_and(|key| {
            let last = last_key_segment(key);
            EXAMPLE_LABELS
                .iter()
                .any(|label| last.eq_ignore_ascii_case(label))
        });
        let labeled = ctx.any_occurrence(ctx.value, |occurrence| {
            // `"example": "…"` 的键名带着引号；去掉连接符后比对键名
            let before = occurrence.before.trim_end_matches(['"', '\'']);
            ends_with_label(before, &EXAMPLE_LABELS).is_some()
                || (ctx.entity_type == EntityType::AccessKey
                    && ends_with_label(
                        before,
                        &["example key", "sample key", "示例 key", "样例 key"],
                    )
                    .is_some())
        });
        if keyed || labeled {
            NoiseVerdict::Example
        } else {
            NoiseVerdict::Keep
        }
    }
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;
    use clairmap_contracts::ontology::EntityType;

    use super::*;

    fn judge(value: &str, line: &str) -> NoiseVerdict {
        OPENAPI_EXAMPLE.judge(&NoiseContext {
            occurrence: None,
            entity_type: EntityType::Credential,
            value,
            line,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    fn judge_private_key(value: &str, line: &str) -> NoiseVerdict {
        OPENAPI_EXAMPLE.judge(&NoiseContext {
            occurrence: None,
            entity_type: EntityType::PrivateKey,
            value,
            line,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    #[test]
    fn ext_008_openapi_example_marks_example_fields() {
        // REQ: EXT-008
        assert_eq!(
            judge("Passw0rd!2026", "        \"example\": \"Passw0rd!2026\""),
            NoiseVerdict::Example
        );
        assert_eq!(
            judge("tk_9f8e7d6c5b4a", "          x-example: tk_9f8e7d6c5b4a"),
            NoiseVerdict::Example
        );
    }

    #[test]
    fn ext_008_openapi_example_keeps_real_fields() {
        // REQ: EXT-008
        assert_eq!(
            judge("Passw0rd!2026", "password: Passw0rd!2026"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge("Passw0rd!2026", "counterexample = Passw0rd!2026"),
            NoiseVerdict::Keep
        );
    }

    #[test]
    fn ext_008_openapi_example_edge_inputs() {
        // REQ: EXT-008
        for (value, line) in [
            ("", ""),
            ("a", "a"),
            ("口令", "说明：口令"),
            ("", "example: "),
        ] {
            assert_eq!(judge(value, line), NoiseVerdict::Keep, "{line}");
        }
        // 非 ASCII 的值照样按键名判
        assert_eq!(
            judge("示例口令", "example: 示例口令"),
            NoiseVerdict::Example
        );
    }

    #[test]
    fn ext_008_openapi_example_marks_private_key_example_and_keeps_real_key() {
        // REQ: EXT-008
        let value = "-----BEGIN RSA PRIVATE KEY-----\nexample\n-----END RSA PRIVATE KEY-----";
        assert_eq!(
            judge_private_key(value, &format!("example: {value}")),
            NoiseVerdict::Example
        );
        assert_eq!(
            judge_private_key(value, "private_key: <真实资料中的私钥>"),
            NoiseVerdict::Keep
        );
    }
}
