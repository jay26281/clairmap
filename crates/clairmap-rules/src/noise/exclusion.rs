//! 排除表（`kind = exclusion` 的词典，内置 + 全局 + 项目）→ 按条目压掉、打示例标记或加属性（ADR-0039 D98 第 2 点）。
//!
//! 条目格式见 [`crate::dict::exclusion`]：`type` 是候选的类型，`mode` 是匹配方式（整串 / 前缀 / 后缀 / 通配），
//! `verdict` 是 `suppress`（缺省）或 `example`，其余属性是保留候选时附带的标注。内置排除表登记：
//!
//! - 公共 DNS 服务的地址（`type = ip`、`scope = special`）：保留并标 `scope = special`；
//! - 系统包名（`com.android.*`、`com.google.android.*`、`androidx.*`、`com.apple.*`，`type = app_id`）：压掉——
//!   每台设备上都有的平台自身的包；
//! - 国内通行的示例手机号与教程、模板里的占位词（`verdict = example`）：保留、打示例标记。
//!
//! 官方示例密钥、测试卡号、保留域名这些按段登记的示例值在规则包 `clairmap.examples` 的 `example_ranges` 里。
//!
//! 带标注的条目只保留并加第一条能表达的标注：[`NoiseVerdict::Annotate`] 只带一对静态的属性名与取值，所以标注只支持
//! `scope` 的固定取值（`public` / `private` / `special` / `doc_example` / `platform_owned` / `darknet`），别的属性名与取值不生效。
//!
//! 比较原文：主机类的类型不分大小写（域名、URL、邮箱、服务、应用标识），手机号去掉分隔符与国家码后按数字比，
//! 地址与网段按规范值比（IPv6 的小写与零段压缩写法、带方括号的写法都归一，表里的地址写规范形式），其余类型
//! 区分大小写、整串比。

use crate::canon::{CanonInput, Scope};
use crate::dict::{ExclusionEntry, ExclusionMode, ExclusionVerdict};
use clairmap_contracts::ontology::EntityType;

use super::{NoiseContext, NoiseFilter, NoiseVerdict, suppress};

pub(crate) static EXCLUSION_TABLE: ExclusionTable = ExclusionTable;

pub(crate) const NAME: &str = "exclusion_table";

/// 能通过 [`NoiseVerdict::Annotate`] 表达的标注：`scope` 的取值（词表 2.4）。
const SCOPES: [&str; 6] = [
    "public",
    "private",
    "special",
    "doc_example",
    "platform_owned",
    "darknet",
];

pub(crate) struct ExclusionTable;

impl NoiseFilter for ExclusionTable {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        if ctx.exclusions.is_empty() {
            return NoiseVerdict::Keep;
        }
        let mut example = false;
        for entry in ctx.exclusions {
            if !applies(entry, ctx.entity_type, ctx.value) {
                continue;
            }
            if entry.annotations.is_empty() {
                match entry.verdict {
                    ExclusionVerdict::Suppress => return suppress(NAME),
                    ExclusionVerdict::Example => example = true,
                }
            } else if let Some(annotation) = entry.annotations.first()
                && annotation.name == "scope"
                && let Some(scope) = SCOPES.iter().find(|scope| **scope == annotation.value)
            {
                return NoiseVerdict::Annotate {
                    name: "scope",
                    value: scope,
                };
            }
        }
        if example {
            NoiseVerdict::Example
        } else {
            NoiseVerdict::Keep
        }
    }
}

/// 条目是否适用于这个候选：类型对得上（条目没写类型或写的是别的名字时对任何类型算），原文按匹配方式对得上。
fn applies(entry: &ExclusionEntry, entity_type: EntityType, value: &str) -> bool {
    if entry.entity_type.is_some_and(|known| known != entity_type) {
        return false;
    }
    let folded = matches!(
        entity_type,
        EntityType::Domain
            | EntityType::Url
            | EntityType::Email
            | EntityType::Service
            | EntityType::Webhook
            | EntityType::AppId
            | EntityType::Host
            | EntityType::FileShare
            | EntityType::CodeRepo
            | EntityType::ConnectionString
    );
    if folded {
        return compare_ignore_case(entry, value);
    }
    if entity_type == EntityType::Phone {
        return compare_phone(entry, value);
    }
    if matches!(entity_type, EntityType::Ip | EntityType::Cidr) {
        return compare_address(entry, entity_type, value);
    }
    match entry.mode {
        ExclusionMode::Exact => value == entry.key,
        ExclusionMode::Prefix => value.starts_with(entry.key.as_str()),
        ExclusionMode::Suffix => value.ends_with(entry.key.as_str()),
        ExclusionMode::Glob => entry.matches(value),
    }
}

/// 主机类：ASCII 不分大小写。
fn compare_ignore_case(entry: &ExclusionEntry, value: &str) -> bool {
    let key = entry.key.as_str();
    match entry.mode {
        ExclusionMode::Exact => value.eq_ignore_ascii_case(key),
        ExclusionMode::Prefix => {
            value.len() >= key.len() && value[..key.len()].eq_ignore_ascii_case(key)
        }
        ExclusionMode::Suffix => {
            value.len() >= key.len() && value[value.len() - key.len()..].eq_ignore_ascii_case(key)
        }
        ExclusionMode::Glob => {
            // 通配条目很少，大小写折叠后的副本只在需要时分配
            entry.matches(&value.to_ascii_lowercase()) || entry.matches(&value.to_ascii_uppercase())
        }
    }
}

/// 地址与网段：按规范值比（`2001:4860:4860::8888` 的大写、全展开写法与表里的规范写法是同一个地址）；
/// 定不了规范值（原文不是地址）时比原文。
fn compare_address(entry: &ExclusionEntry, entity_type: EntityType, value: &str) -> bool {
    let canonical = crate::canon::canonical(
        entity_type,
        &CanonInput {
            raw: value,
            scope: Scope::NotScoped,
            worker_fingerprint: None,
        },
    )
    .unwrap_or_else(|_| value.to_string());
    compare_ignore_case(entry, &canonical)
}

/// 手机号：去掉分隔符与国家码（`+86`、`86`）后按数字比。
fn compare_phone(entry: &ExclusionEntry, value: &str) -> bool {
    let digits: String = value.chars().filter(|c| c.is_ascii_digit()).collect();
    let digits = digits
        .strip_prefix("86")
        .filter(|rest| rest.len() == 11)
        .unwrap_or(&digits);
    let key = entry.key.as_str();
    match entry.mode {
        ExclusionMode::Exact => digits == key,
        ExclusionMode::Prefix => digits.starts_with(key),
        ExclusionMode::Suffix => digits.ends_with(key),
        ExclusionMode::Glob => entry.matches(digits),
    }
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;
    use clairmap_contracts::ontology::AttributePair;

    use super::*;

    fn entry(
        key: &str,
        entity_type: EntityType,
        mode: ExclusionMode,
        verdict: ExclusionVerdict,
        scope: Option<&str>,
    ) -> ExclusionEntry {
        ExclusionEntry {
            mode,
            verdict,
            entity_type: Some(entity_type),
            key: key.to_string(),
            annotations: scope
                .map(|scope| AttributePair {
                    name: "scope".to_string(),
                    value: scope.to_string(),
                })
                .into_iter()
                .collect(),
        }
    }

    fn judge(entity_type: EntityType, value: &str, exclusions: &[ExclusionEntry]) -> NoiseVerdict {
        EXCLUSION_TABLE.judge(&NoiseContext {
            entity_type,
            value,
            line: value,
            block_kind: &BlockKind::Paragraph,
            exclusions,
        })
    }

    #[test]
    fn exclusion_table_verdicts() {
        // REQ: EXT-008
        let entries = [
            entry(
                "192.0.2.53",
                EntityType::Ip,
                ExclusionMode::Exact,
                ExclusionVerdict::Suppress,
                Some("special"),
            ),
            entry(
                "com.android.",
                EntityType::AppId,
                ExclusionMode::Prefix,
                ExclusionVerdict::Suppress,
                None,
            ),
            entry(
                "com.example.",
                EntityType::AppId,
                ExclusionMode::Prefix,
                ExclusionVerdict::Example,
                None,
            ),
            entry(
                "13800138000",
                EntityType::Phone,
                ExclusionMode::Exact,
                ExclusionVerdict::Example,
                None,
            ),
            entry(
                "Example.COM",
                EntityType::Domain,
                ExclusionMode::Exact,
                ExclusionVerdict::Suppress,
                None,
            ),
        ];
        assert_eq!(
            judge(EntityType::Ip, "192.0.2.53", &entries),
            NoiseVerdict::Annotate {
                name: "scope",
                value: "special"
            }
        );
        assert_eq!(
            judge(EntityType::Domain, "192.0.2.53", &entries),
            NoiseVerdict::Keep,
            "类型不对不上"
        );
        assert_eq!(
            judge(EntityType::AppId, "com.android.settings", &entries),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(EntityType::AppId, "com.example.app", &entries),
            NoiseVerdict::Example
        );
        assert_eq!(
            judge(EntityType::AppId, "cn.pengyu.app", &entries),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(EntityType::Phone, "+86 138-0013-8000", &entries),
            NoiseVerdict::Example
        );
        assert_eq!(
            judge(EntityType::Domain, "example.com", &entries),
            NoiseVerdict::Suppress,
            "不分大小写"
        );
        assert_eq!(
            judge(EntityType::Credential, "example.com", &entries),
            NoiseVerdict::Keep
        );
    }

    #[test]
    fn exclusion_table_addresses_compare_canonically() {
        // REQ: EXT-008
        let entries = [entry(
            "2001:4860:4860::8888",
            EntityType::Ip,
            ExclusionMode::Exact,
            ExclusionVerdict::Suppress,
            Some("special"),
        )];
        assert_eq!(
            judge(EntityType::Ip, "2001:4860:4860::8888", &entries),
            NoiseVerdict::Annotate {
                name: "scope",
                value: "special"
            }
        );
        assert_eq!(
            judge(EntityType::Ip, "2001:4860:4860:0:0:0:0:8888", &entries),
            NoiseVerdict::Annotate {
                name: "scope",
                value: "special"
            },
            "全展开写法"
        );
        assert_eq!(
            judge(EntityType::Ip, "2001:4860:4860::8889", &entries),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(EntityType::Cidr, "2001:4860:4860::8888", &entries),
            NoiseVerdict::Keep,
            "类型对不上"
        );
    }
}
