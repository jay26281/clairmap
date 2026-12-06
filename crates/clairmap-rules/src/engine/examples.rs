//! 示例值与文档保留段（ADR-0039 D98 第 1 点；规则包的 `example_ranges`）。
//!
//! 全部启用包的 `example_ranges` 合并后按实体类型作用于所有候选：比较规范值，没有规范值时比较原文。
//! 命中只打 `example` 标记并降低置信度，不丢弃。

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};

use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rulepack::{ExampleMethod, ExampleRange};

enum Example {
    Prefix(String),
    Suffix(String),
    Cidr(Cidr),
    Regex(regex::Regex),
    Exact(String),
}

/// 一个 CIDR：网络地址与前缀长度；地址统一成 128 位整数，IPv4 放在低 32 位。
struct Cidr {
    v6: bool,
    network: u128,
    prefix: u8,
}

#[derive(Default)]
pub(crate) struct ExampleRanges {
    by_type: HashMap<EntityType, Vec<Example>>,
}

impl ExampleRanges {
    /// 收集各包的 `example_ranges`（调用方只给启用的包）。正则写错了或 CIDR 解析不了的那一项跳过。
    pub(crate) fn build<'a>(ranges: impl IntoIterator<Item = &'a ExampleRange>) -> Self {
        let mut by_type: HashMap<EntityType, Vec<Example>> = HashMap::new();
        for range in ranges {
            let example = match range.method {
                ExampleMethod::Prefix => Example::Prefix(range.value.clone()),
                ExampleMethod::Suffix => Example::Suffix(range.value.clone()),
                ExampleMethod::Exact => Example::Exact(range.value.clone()),
                ExampleMethod::Cidr => match parse_cidr(&range.value) {
                    Some(cidr) => Example::Cidr(cidr),
                    None => continue,
                },
                ExampleMethod::Regex => {
                    // 对规范值整串匹配。
                    match regex::Regex::new(&format!(r"\A(?:{})\z", range.value)) {
                        Ok(regex) => Example::Regex(regex),
                        Err(_) => continue,
                    }
                }
            };
            by_type.entry(range.entity_type).or_default().push(example);
        }
        Self { by_type }
    }

    /// 这个候选是不是示例值或保留段。`normalized` 是规范值（没有时传 `None`，改比原文）。
    pub(crate) fn is_example(
        &self,
        entity_type: EntityType,
        normalized: Option<&str>,
        raw: &str,
    ) -> bool {
        let Some(examples) = self.by_type.get(&entity_type) else {
            return false;
        };
        let value = normalized.unwrap_or(raw);
        examples.iter().any(|example| match example {
            Example::Prefix(prefix) => value.starts_with(prefix.as_str()),
            Example::Suffix(suffix) => value.ends_with(suffix.as_str()),
            Example::Exact(exact) => value == exact.as_str(),
            Example::Regex(regex) => regex.is_match(value),
            Example::Cidr(cidr) => cidr_matches(cidr, value),
        })
    }
}

/// 解析 `地址/前缀`；IPv4 的前导零不接受（与规范值一致）。
fn parse_cidr(text: &str) -> Option<Cidr> {
    let (address, prefix) = text.split_once('/')?;
    let prefix: u8 = prefix.parse().ok()?;
    parse_address(address).and_then(|(v6, addr)| {
        let bits = if v6 { 128 } else { 32 };
        if prefix > bits {
            return None;
        }
        let shift = u32::from(bits - prefix);
        Some(Cidr {
            v6,
            network: if shift == 128 {
                0
            } else {
                (addr >> shift) << shift
            },
            prefix,
        })
    })
}

/// 解析一个地址：IPv4 放在低 32 位；IPv4 映射的 IPv6 地址按 IPv4 算（与规范值一致）。
fn parse_address(text: &str) -> Option<(bool, u128)> {
    if let Ok(v4) = text.parse::<Ipv4Addr>() {
        return Some((false, u128::from(u32::from(v4))));
    }
    let v6: Ipv6Addr = text.parse().ok()?;
    if let Some(v4) = v6.to_ipv4_mapped() {
        return Some((false, u128::from(u32::from(v4))));
    }
    Some((true, u128::from(v6)))
}

fn address_in(cidr: &Cidr, v6: bool, address: u128) -> bool {
    if v6 != cidr.v6 {
        return false;
    }
    let bits = if cidr.v6 { 128 } else { 32 };
    let shift = u32::from(bits - cidr.prefix);
    if shift == 128 {
        return true;
    }
    (address >> shift) == (cidr.network >> shift)
}

/// `value` 是一个地址，或者一个写成 `地址/前缀` 的网段（网段要整个落在范围里）。
/// 写成 `起始-结束` 的范围不支持：只按起始地址比较不了，返回假。
fn cidr_matches(cidr: &Cidr, value: &str) -> bool {
    match value.split_once('/') {
        None => parse_address(value).is_some_and(|(v6, address)| address_in(cidr, v6, address)),
        Some((address, prefix)) => {
            let Ok(prefix) = prefix.parse::<u8>() else {
                return false;
            };
            parse_address(address).is_some_and(|(v6, address)| {
                if v6 != cidr.v6 || prefix < cidr.prefix {
                    return false;
                }
                let bits = if v6 { 128 } else { 32 };
                let shift = u32::from(bits - prefix);
                let network = if shift == 128 {
                    0
                } else {
                    (address >> shift) << shift
                };
                address_in(cidr, v6, network)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::rulepack::ExampleRange;

    use super::*;

    fn range(entity_type: EntityType, method: ExampleMethod, value: &str) -> ExampleRange {
        ExampleRange {
            entity_type,
            method,
            value: value.to_string(),
            description: String::new(),
        }
    }

    #[test]
    fn ext_008_example_ranges_match_normalized_or_raw_values() {
        let ranges = ExampleRanges::build(&[
            range(
                EntityType::AccessKey,
                ExampleMethod::Exact,
                "AKIAIOSFODNN7EXAMPLE",
            ),
            range(EntityType::Ip, ExampleMethod::Cidr, "192.0.2.0/24"),
            range(EntityType::Cidr, ExampleMethod::Cidr, "10.0.0.0/8"),
            range(EntityType::Domain, ExampleMethod::Suffix, ".example"),
            range(
                EntityType::Email,
                ExampleMethod::Regex,
                "[a-z]+@example\\.(org|test)",
            ),
            range(EntityType::BankCard, ExampleMethod::Prefix, "4111"),
            range(EntityType::Ip, ExampleMethod::Cidr, "2001:db8::/32"),
            range(EntityType::Ip, ExampleMethod::Cidr, "写错的"),
        ]);
        assert!(ranges.is_example(EntityType::AccessKey, None, "AKIAIOSFODNN7EXAMPLE"));
        assert!(!ranges.is_example(EntityType::AccessKey, None, "AKIAIOSFODNN7EXAMPLES"));
        assert!(ranges.is_example(EntityType::Ip, Some("192.0.2.55"), "192.0.2.055"));
        assert!(!ranges.is_example(EntityType::Ip, None, "192.0.3.55"));
        assert!(
            !ranges.is_example(EntityType::Ip, None, "192.0.2.055"),
            "前导零不是地址"
        );
        assert!(
            ranges.is_example(EntityType::Ip, None, "2001:DB8::1"),
            "比较前由调用方给规范值，这里只看位"
        );
        assert!(!ranges.is_example(EntityType::Ip, None, "2001:db9::1"));
        assert!(ranges.is_example(EntityType::Cidr, Some("10.1.2.0/24"), "10.1.2.0/24"));
        assert!(
            !ranges.is_example(EntityType::Cidr, None, ""),
            "没有规范值时比原文，空串不是网段"
        );
        assert!(
            ranges.is_example(EntityType::Cidr, None, "10.1.2.0/24"),
            "原文是网段"
        );
        assert!(!ranges.is_example(EntityType::Cidr, None, "9.1.2.0/24"));
        assert!(ranges.is_example(EntityType::Domain, Some("portal.example"), "PORTAL.EXAMPLE"));
        assert!(!ranges.is_example(EntityType::Domain, Some("portal.example.com"), "x"));
        assert!(ranges.is_example(EntityType::Email, Some("a@example.org"), "A@Example.ORG"));
        assert!(
            !ranges.is_example(EntityType::Email, Some("a@example.com"), "x"),
            "整串匹配"
        );
        assert!(ranges.is_example(EntityType::BankCard, None, "4111111111111111"));
        assert!(!ranges.is_example(EntityType::BankCard, None, "5500005555555559"));
        assert!(
            !ranges.is_example(EntityType::Url, None, "AKIAIOSFODNN7EXAMPLE"),
            "类型不同不适用"
        );
        let empty = ExampleRanges::default();
        assert!(!empty.is_example(EntityType::Ip, None, "192.0.2.1"));
    }
}
