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
        // 同一候选要对同类型的每个条目比一次（公共 DNS 的地址有几十个条目）：规范值与数字形式只算一次。
        let mut canonical: Option<String> = None;
        let mut digits: Option<String> = None;
        let mut example = false;
        // 规范写法的 IPv4（没有前导零）本身就是规范值，不必再算一次：候选多的时候这是最热的一条路径。
        let mut plain = matches!(ctx.entity_type, EntityType::Ip) && is_canonical_ipv4(ctx.value);
        for entry in ctx.exclusions {
            if entry
                .entity_type
                .is_some_and(|known| known != ctx.entity_type)
            {
                continue;
            }
            let matched = match ctx.entity_type {
                EntityType::Ip | EntityType::Cidr => {
                    if !plain && canonical.is_none() {
                        canonical = Some(canonical_address(ctx.entity_type, ctx.value));
                        plain = canonical.as_deref() == Some(ctx.value);
                    }
                    compare_ignore_case(entry, ctx.value)
                        || (!plain
                            && compare_ignore_case(entry, canonical.as_deref().unwrap_or_default()))
                }
                EntityType::Phone => {
                    if digits.is_none() {
                        digits = Some(phone_digits(ctx.value));
                    }
                    compare_digits(entry, digits.as_deref().unwrap_or_default())
                }
                _ => matches_value(entry, ctx.entity_type, ctx.value),
            };
            if !matched {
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

/// 规范写法的点分四段：四段都是 1–3 位数字、没有前导零、不超过 255。
fn is_canonical_ipv4(value: &str) -> bool {
    let mut pieces = 0;
    for piece in value.split('.') {
        let bytes = piece.as_bytes();
        if bytes.is_empty()
            || bytes.len() > 3
            || !bytes.iter().all(|byte| byte.is_ascii_digit())
            || (bytes.len() > 1 && bytes[0] == b'0')
            || bytes
                .iter()
                .fold(0_u32, |acc, byte| acc * 10 + u32::from(byte - b'0'))
                > 255
        {
            return false;
        }
        pieces += 1;
    }
    pieces == 4
}

/// 地址与网段的规范值：IPv6 的大小写与全展开写法归一；定不了规范值时按原文比较。
fn canonical_address(entity_type: EntityType, value: &str) -> String {
    crate::canon::canonical(
        entity_type,
        &CanonInput {
            raw: value,
            scope: Scope::NotScoped,
            worker_fingerprint: None,
        },
    )
    .unwrap_or_else(|_| value.to_string())
}

/// 手机号去掉分隔符与国家码（`+86`、`86`）之后的数字。
fn phone_digits(value: &str) -> String {
    let digits: String = value.chars().filter(|c| c.is_ascii_digit()).collect();
    digits
        .strip_prefix("86")
        .filter(|rest| rest.len() == 11)
        .unwrap_or(&digits)
        .to_string()
}

/// 条目是否适用于这个候选（类型已对上）：原文按匹配方式对得上。
fn matches_value(entry: &ExclusionEntry, entity_type: EntityType, value: &str) -> bool {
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
    match entry.mode {
        ExclusionMode::Exact => value == entry.key,
        ExclusionMode::Prefix => value.starts_with(entry.key.as_str()),
        ExclusionMode::Suffix => value.ends_with(entry.key.as_str()),
        ExclusionMode::Glob => entry.matches(value),
    }
}

/// 主机类与地址类：ASCII 不分大小写。
fn compare_ignore_case(entry: &ExclusionEntry, value: &str) -> bool {
    let key = entry.key.as_bytes();
    let bytes = value.as_bytes();
    match entry.mode {
        ExclusionMode::Exact => bytes.eq_ignore_ascii_case(key),
        ExclusionMode::Prefix => bytes
            .get(..key.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(key)),
        ExclusionMode::Suffix => bytes
            .len()
            .checked_sub(key.len())
            .is_some_and(|at| bytes[at..].eq_ignore_ascii_case(key)),
        ExclusionMode::Glob => entry.matches_glob(value, true),
    }
}

/// 手机号：按数字比。
fn compare_digits(entry: &ExclusionEntry, digits: &str) -> bool {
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
            occurrence: None,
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
            "类型对不上"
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
            "2001:db8:53::1",
            EntityType::Ip,
            ExclusionMode::Exact,
            ExclusionVerdict::Suppress,
            Some("special"),
        )];
        assert_eq!(
            judge(EntityType::Ip, "2001:db8:53::1", &entries),
            NoiseVerdict::Annotate {
                name: "scope",
                value: "special"
            }
        );
        assert_eq!(
            judge(EntityType::Ip, "2001:DB8:53:0:0:0:0:1", &entries),
            NoiseVerdict::Annotate {
                name: "scope",
                value: "special"
            },
            "全展开写法"
        );
        assert_eq!(
            judge(EntityType::Ip, "2001:db8:53::2", &entries),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(EntityType::Cidr, "2001:db8:53::1", &entries),
            NoiseVerdict::Keep,
            "类型对不上"
        );
        // 段里不是数字的地址：不是规范写法，按原文比，对不上；折算数值前先查这一段全是数字。
        assert_eq!(
            judge(EntityType::Ip, "1.2.*.4", &entries),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(EntityType::Ip, "1.2.-.4", &entries),
            NoiseVerdict::Keep
        );
    }
}
