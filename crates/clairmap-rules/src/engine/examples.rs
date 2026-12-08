//! 示例值与文档保留段（ADR-0039 D98 第 1 点；规则包的 `example_ranges`）。
//!
//! 全部启用包的 `example_ranges` 合并后按实体类型作用于所有候选：比较规范值，没有规范值时比较原文。
//! 命中只打 `example` 标记并降低置信度，不丢弃。

use std::collections::HashMap;

use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rulepack::{ExampleMethod, ExampleRange};

use super::rule::{Regex, build_like_regex_new};

enum Example {
    Prefix(String),
    Suffix(String),
    Cidr(Cidr),
    Regex(Regex),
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
    /// 收集示例值（调用方只给启用的包）。`ranges` 是 `example_ranges` 里不是正则的项与内置包的项（内置包的正则在这里编，
    /// 编译选项与 `regex::Regex::new` 一致）；`built` 是用户包里已经按用户包的限额与预算编好的正则（`super::compile`）。
    /// 正则写错了或 CIDR 解析不了的那一项跳过。
    pub(crate) fn build<'a>(
        ranges: impl IntoIterator<Item = &'a ExampleRange>,
        built: impl IntoIterator<Item = (EntityType, Regex)>,
    ) -> Self {
        let mut by_type: HashMap<EntityType, Vec<Example>> = HashMap::new();
        for (entity_type, regex) in built {
            by_type
                .entry(entity_type)
                .or_default()
                .push(Example::Regex(regex));
        }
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
                    match build_like_regex_new(&format!(r"\A(?:{})\z", range.value)) {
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

/// 解析一个地址：IPv4 放在低 32 位；IPv4 映射的 IPv6 地址（`::ffff:a.b.c.d`）按 IPv4 算（与规范值一致）。
fn parse_address(text: &str) -> Option<(bool, u128)> {
    if let Some(v4) = parse_ipv4(text) {
        return Some((false, v4));
    }
    let v6 = parse_ipv6(text)?;
    let mapped = v6 >> 32 == 0xffff;
    Some((!mapped, if mapped { v6 & 0xffff_ffff } else { v6 }))
}

/// IPv4 点分写法：四段十进制，每段 0–255，前导零不接受（与规范值一致）。地址放在低 32 位。
fn parse_ipv4(text: &str) -> Option<u128> {
    let mut value: u128 = 0;
    let mut count = 0;
    for piece in text.split('.') {
        count += 1;
        if piece.is_empty()
            || piece.len() > 3
            || (piece.len() > 1 && piece.starts_with('0'))
            || !piece.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let octet: u32 = piece.parse().ok()?;
        if octet > 255 {
            return None;
        }
        value = (value << 8) | u128::from(octet);
    }
    (count == 4).then_some(value)
}

/// IPv6 写法：至多 8 组 1–4 位十六进制，`::` 至多一个，结尾可以是 IPv4 点分写法（占两组）。
/// 不接受方括号与区域标识（`%`）。128 位按大端放进整数。
fn parse_ipv6(text: &str) -> Option<u128> {
    fn side(text: &str, groups: &mut Vec<u16>) -> Option<()> {
        if text.is_empty() {
            return Some(());
        }
        let mut pieces: Vec<&str> = text.split(':').collect();
        let tail_v4 = match pieces.last().filter(|piece| piece.contains('.')) {
            Some(last) => {
                let v4 = parse_ipv4(last)?;
                pieces.pop();
                Some(v4)
            }
            None => None,
        };
        for piece in pieces {
            if piece.is_empty()
                || piece.len() > 4
                || !piece.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return None;
            }
            groups.push(u16::from_str_radix(piece, 16).ok()?);
        }
        if let Some(v4) = tail_v4 {
            groups.push((v4 >> 16) as u16);
            groups.push((v4 & 0xffff) as u16);
        }
        Some(())
    }
    let (before, after, compressed) = match text.split_once("::") {
        Some((before, after)) => (before, Some(after), true),
        None => (text, None, false),
    };
    let mut head = Vec::new();
    side(before, &mut head)?;
    let mut tail = Vec::new();
    if let Some(after) = after {
        side(after, &mut tail)?;
        if after.contains("::") {
            return None;
        }
    }
    let total = head.len() + tail.len();
    if compressed {
        // `::` 至少代表一组。
        if total > 7 {
            return None;
        }
        let mut groups = head;
        groups.extend(std::iter::repeat_n(0, 8 - total));
        groups.extend(tail);
        Some(
            groups
                .iter()
                .fold(0u128, |value, group| (value << 16) | u128::from(*group)),
        )
    } else {
        (total == 8).then(|| {
            head.iter()
                .fold(0u128, |value, group| (value << 16) | u128::from(*group))
        })
    }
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
        let ranges = ExampleRanges::build(
            &[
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
            ],
            [],
        );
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
        // 没有 std::net：自己解析地址，边界要核对。
        assert_eq!(parse_ipv4("192.0.2.1"), Some(0xc000_0201));
        assert_eq!(parse_ipv4("0.0.0.0"), Some(0));
        for bad in [
            "192.0.2",
            "192.0.2.256",
            "192.0.2.01",
            "1.2.3.4.5",
            "",
            "1..2.3",
        ] {
            assert_eq!(parse_ipv4(bad), None, "{bad}");
        }
        assert_eq!(parse_ipv6("2001:db8::1"), Some(0x2001_0db8_u128 << 96 | 1));
        assert_eq!(parse_ipv6("::"), Some(0));
        assert_eq!(parse_ipv6("::1"), Some(1));
        assert_eq!(
            parse_ipv6("1:2:3:4:5:6:7:8"),
            Some(0x0001_0002_0003_0004_0005_0006_0007_0008)
        );
        assert_eq!(parse_ipv6("1:2:3:4:5:6:7:8:9"), None);
        assert_eq!(parse_ipv6("1::2::3"), None);
        assert_eq!(parse_ipv6(":::"), None);
        assert_eq!(parse_ipv6("12345::"), None);
        assert_eq!(parse_ipv6("fe80::1%eth0"), None);
        assert_eq!(
            parse_ipv6("::ffff:192.0.2.1"),
            Some(0xffff_u128 << 32 | 0xc000_0201)
        );
        assert_eq!(parse_ipv6("::192.0.2.1"), Some(0xc000_0201));
        assert_eq!(
            parse_ipv6("1:2:3:4:5:6:192.0.2.1"),
            Some(0x0001_0002_0003_0004_0005_0006_u128 << 32 | 0xc000_0201)
        );
        assert_eq!(
            parse_address("::ffff:192.0.2.1"),
            Some((false, 0xc000_0201))
        );
        assert_eq!(parse_address("::ffff:c000:201"), Some((false, 0xc000_0201)));
        assert_eq!(
            parse_address("::192.0.2.1"),
            Some((true, 0xc000_0201)),
            "v4 兼容地址仍是 IPv6"
        );
        assert_eq!(
            parse_address("2001:DB8::1"),
            Some((true, 0x2001_0db8_u128 << 96 | 1))
        );
        assert!(
            ranges.is_example(EntityType::Ip, Some("::ffff:192.0.2.9"), "x"),
            "映射地址按 IPv4 算"
        );
    }
}
