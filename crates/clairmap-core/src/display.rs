//! 共用的遮挡投影（ADR-0045 D153）。只接受已建立覆盖的输入，不取数据、不决定显示模式。
//! 调用方须按同一快照提供所有敏感候选（包括输家）；覆盖不可证时用 [`Projection::closed`]。

use std::{borrow::Cow, ops::Range};

use clairmap_contracts::{ontology::EntityType, password_cmd::MASKED_VALUE};
use clairmap_rules::canon::{CanonInput, Scope, canonical, frozen::SECRET_QUERY_KEYS};

// 单次处理一个 IR 块或一个值。URL 上限与规范化一致；重复和交叠的 URL 另受总扫描预算约束。
pub(crate) const MASK: &str = MASKED_VALUE;

pub(crate) const MAX_SOURCE_BYTES: usize = 1024 * 1024;
const MAX_URL_BYTES: usize = 16 * 1024;
pub(crate) const MAX_RANGES: usize = 65_536;

/// 即使没有单独的秘密子候选，这些类型也一律整值遮挡。
pub(crate) fn mask_whole(entity_type: EntityType) -> bool {
    entity_type.is_secret()
        || matches!(
            entity_type,
            EntityType::Webhook | EntityType::ConnectionString
        )
}

/// 只含可显示的文字和状态，不返回原文偏移或长度。`incomplete` 表示因无法验证而保守遮挡。
pub(crate) struct Projected<'a> {
    pub(crate) text: Cow<'a, str>,
    pub(crate) masked: bool,
    pub(crate) incomplete: bool,
}

impl Projected<'_> {
    fn placeholder(incomplete: bool) -> Self {
        Self {
            text: Cow::Borrowed(MASK),
            masked: true,
            incomplete,
        }
    }
}

struct Mask {
    bytes: Range<usize>,
    incomplete: bool,
}

/// 绑定到单份原文的遮挡计划；区间不向外提供，也不进入 Debug 或序列化。
pub(crate) struct Projection<'a> {
    source: Option<&'a str>,
    masks: Vec<Mask>,
    whole: bool,
}

impl<'a> Projection<'a> {
    /// `sensitive` 与 `urls` 是同一完整原文内的左闭右开 UTF-8 字节区间。
    /// `urls` 必须覆盖完整的 URL，不是分页或窗口截下的前缀；URL 内已知的其他秘密也放进
    /// `sensitive`。空、逆序、越界或未对齐的候选区间会封闭整段。URL 位置有效但无法解析时，只整值遮挡该 URL。
    pub(crate) fn new(text: &'a str, sensitive: &[Range<usize>], urls: &[Range<usize>]) -> Self {
        if !valid_inputs(text, sensitive, urls) {
            return Self::closed();
        }
        let mut masks: Vec<_> = sensitive
            .iter()
            .cloned()
            .map(|bytes| Mask {
                bytes,
                incomplete: false,
            })
            .collect();
        let mut urls = urls.to_vec();
        urls.sort_unstable_by_key(|range| (range.start, range.end));
        urls.dedup();
        let mut url_budget = MAX_SOURCE_BYTES;
        for bytes in urls {
            if bytes.len() <= MAX_URL_BYTES && bytes.len() <= url_budget {
                url_budget -= bytes.len();
                if let Some(ranges) = url_secrets(&text[bytes.clone()]) {
                    masks.extend(ranges.into_iter().map(|range| Mask {
                        bytes: (bytes.start + range.start)..(bytes.start + range.end),
                        incomplete: false,
                    }));
                    continue;
                }
            }
            masks.push(Mask {
                bytes,
                incomplete: true,
            });
        }
        Self {
            source: Some(text),
            masks: merge(masks),
            whole: false,
        }
    }

    /// 投影独立的字段值。`sensitive` 必须对应本字段的字节，不能借用其他字段（如原始值）的区间。
    pub(crate) fn value(
        text: &'a str,
        entity_type: EntityType,
        sensitive: &[Range<usize>],
    ) -> Self {
        if mask_whole(entity_type) {
            if !valid_inputs(text, sensitive, &[]) {
                return Self::closed();
            }
            return Self {
                source: Some(text),
                masks: Vec::new(),
                whole: true,
            };
        }
        if entity_type == EntityType::Url {
            Self::new(text, sensitive, std::slice::from_ref(&(0..text.len())))
        } else {
            Self::new(text, sensitive, &[])
        }
    }

    /// 覆盖未知、错代或不完整：只交付固定占位符，调用方可据状态提示。
    pub(crate) fn closed() -> Self {
        Self {
            source: None,
            masks: Vec::new(),
            whole: false,
        }
    }

    pub(crate) fn full(&self) -> Projected<'a> {
        self.window(0..self.source.map_or(0, str::len))
    }

    /// 判断原文区间是否已有遮挡，无须构造显示文本。
    pub(crate) fn masks_any(&self, range: &Range<usize>) -> bool {
        self.source.is_none() || self.whole || self.overlapping(range).next().is_some()
    }

    /// 按原文的 UTF-8 边界选取窗口；先合并所有掩码，窗口即使切进秘密也只输出固定占位符。
    /// 无效窗口同样封闭；返回的标记不携带窗口的源字节坐标。
    pub(crate) fn window(&self, window: Range<usize>) -> Projected<'a> {
        let Some(source) = self.source else {
            return Projected::placeholder(true);
        };
        let Some(plain) = source.get(window.clone()) else {
            return Projected::placeholder(true);
        };
        if self.whole {
            return Projected::placeholder(false);
        }
        let mut overlaps = self.overlapping(&window).peekable();
        if plain.is_empty() || overlaps.peek().is_none() {
            return Projected {
                text: Cow::Borrowed(plain),
                masked: false,
                incomplete: false,
            };
        }
        let mut text = String::new();
        let mut cursor = window.start;
        let mut incomplete = false;
        for mask in overlaps {
            text.push_str(&source[cursor..mask.bytes.start.max(window.start)]);
            text.push_str(MASKED_VALUE);
            incomplete |= mask.incomplete;
            cursor = mask.bytes.end.min(window.end);
        }
        text.push_str(&source[cursor..window.end]);
        Projected {
            text: Cow::Owned(text),
            masked: true,
            incomplete,
        }
    }

    fn overlapping(&self, range: &Range<usize>) -> impl Iterator<Item = &Mask> {
        let first = self
            .masks
            .partition_point(|mask| mask.bytes.end <= range.start);
        self.masks[first..]
            .iter()
            .take_while(|mask| mask.bytes.start < range.end)
    }
}

fn valid_inputs(text: &str, sensitive: &[Range<usize>], urls: &[Range<usize>]) -> bool {
    text.len() <= MAX_SOURCE_BYTES
        && sensitive.len().saturating_add(urls.len()) <= MAX_RANGES
        && sensitive
            .iter()
            .chain(urls)
            .all(|range| range.start < range.end && text.get(range.clone()).is_some())
}

fn merge(mut masks: Vec<Mask>) -> Vec<Mask> {
    masks.sort_unstable_by_key(|mask| (mask.bytes.start, mask.bytes.end));
    let mut union: Vec<Mask> = Vec::new();
    for mask in masks {
        if let Some(last) = union.last_mut()
            && mask.bytes.start <= last.bytes.end
        {
            last.bytes.end = last.bytes.end.max(mask.bytes.end);
            last.incomplete |= mask.incomplete;
        } else {
            union.push(mask);
        }
    }
    union
}

/// 只用规范化作额外的形态校验；规范值没有原始坐标，不能用来切原 URL。
fn url_secrets(text: &str) -> Option<Vec<Range<usize>>> {
    if text.chars().any(|c| c.is_whitespace() || c.is_control())
        || text.bytes().any(|b| {
            b.is_ascii() && !b.is_ascii_alphanumeric() && !b"-._~:/?#[]@!$&'()*+,;=%".contains(&b)
        })
    {
        return None;
    }
    let (_, rest) = text.split_once("://")?;
    let start = text.len() - rest.len();
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);
    let (path_query, fragment) = tail.split_once('#').unwrap_or((tail, ""));
    if fragment.contains('#') {
        return None;
    }
    let mut ranges = Vec::new();
    if let Some((userinfo, _)) = authority.rsplit_once('@') {
        if userinfo.is_empty() || userinfo.contains(['@', '[', ']']) {
            return None;
        }
        ranges.push(start..start + userinfo.len());
    } else if !tail.starts_with('/') && authority.contains(':') && tail.contains('@') {
        // `?` 或 `#` 误写在 userinfo 内时，数字口令也可能刚好被识别成端口。
        return None;
    }

    // 坏的百分号转义不照抄。键只解码一层；值仍按原字节区间遮挡，包括转义本身。
    let mut bytes = text.as_bytes().iter().copied();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            hex(bytes.next()?)?;
            hex(bytes.next()?)?;
        }
    }
    canonical(
        EntityType::Url,
        &CanonInput {
            raw: text,
            scope: Scope::NotScoped,
            worker_fingerprint: None,
        },
    )
    .ok()?;

    if let Some((path, query)) = path_query.split_once('?') {
        // 有的查询解析器也以 `;` 分段，不能证明哪一侧才是值。
        if query.contains(';') {
            return None;
        }
        let mut pair_start = start + authority_end + path.len() + 1;
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            if secret_query_key(key)? && !value.is_empty() {
                ranges.push((pair_start + key.len() + 1)..(pair_start + pair.len()));
            }
            pair_start += pair.len() + 1;
        }
    }
    Some(ranges)
}

fn secret_query_key(key: &str) -> Option<bool> {
    let decoded = if key.contains('%') {
        let mut output = Vec::with_capacity(key.len());
        let mut bytes = key.bytes();
        while let Some(b) = bytes.next() {
            let b = if b == b'%' {
                (hex(bytes.next()?)? << 4) | hex(bytes.next()?)?
            } else {
                b
            };
            if matches!(b, b'%' | b'&' | b';' | b'=' | b'?' | b'#') || b.is_ascii_control() {
                return None;
            }
            output.push(b);
        }
        Cow::Owned(output)
    } else {
        Cow::Borrowed(key.as_bytes())
    };
    Some(
        SECRET_QUERY_KEYS
            .iter()
            .any(|known| known.as_bytes().eq_ignore_ascii_case(&decoded)),
    )
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(text: &str, part: &str) -> Range<usize> {
        let start = text.find(part).unwrap();
        start..start + part.len()
    }

    #[test]
    fn sec_012_union_overlapping_contained_and_adjacent_utf8_secrets_before_windowing() {
        let text = "开头秘密重叠尾巴终";
        let sensitive = [
            span(text, "尾"),
            span(text, "密重叠"),
            span(text, "秘密"),
            span(text, "密"),
            span(text, "秘密"),
        ];
        let projection = Projection::new(text, &sensitive, &[]);
        assert_eq!(projection.full().text, "开头******巴终");
        assert_eq!(projection.window(span(text, "头秘密重")).text, "头******");
        let inner = projection.window(span(text, "重叠"));
        assert_eq!(inner.text, MASKED_VALUE);
        assert!(inner.masked && !inner.incomplete);
        let outer = projection.window(span(text, "巴终"));
        assert_eq!(outer.text, "巴终");
        assert!(!outer.masked && !outer.incomplete);
    }

    #[test]
    fn sec_012_secret_types_mask_the_whole_value_even_without_candidates() {
        let text = "synthetic-secret";
        for kind in [
            EntityType::Credential,
            EntityType::PasswordHash,
            EntityType::Webhook,
            EntityType::ConnectionString,
        ] {
            let projected = Projection::value(text, kind, &[]).full();
            assert_eq!(projected.text, MASKED_VALUE);
            assert!(projected.masked && !projected.incomplete);
        }
        assert_eq!(
            Projection::value("", EntityType::Credential, &[])
                .full()
                .text,
            MASKED_VALUE
        );
        assert_eq!(
            Projection::value(text, EntityType::Domain, &[]).full().text,
            text
        );
    }

    #[test]
    fn ext_012_url_protects_userinfo_frozen_keys_and_extra_trusted_secrets() {
        let text = "https://u%40name:p%40ss@[2001:db8::1]:8443/路径?normal=ok&%54oK%45n=一%26二&APi%5fKeY=two&TOKEN=three&nonce=recognized-secret#尾";
        let sensitive = [span(text, "recognized-secret"), span(text, "二")];
        let projected = Projection::value(text, EntityType::Url, &sensitive).full();
        assert_eq!(
            projected.text,
            "https://******@[2001:db8::1]:8443/路径?normal=ok&%54oK%45n=******&APi%5fKeY=******&TOKEN=******&nonce=******#尾"
        );
        assert!(projected.masked && !projected.incomplete);
        let unknown = "https://example.test/?nonce=not-classified";
        assert!(
            !Projection::value(unknown, EntityType::Url, &[])
                .full()
                .masked
        );
        let username = "https://named-user@example.test";
        assert_eq!(
            Projection::value(username, EntityType::Url, &[])
                .full()
                .text,
            "https://******@example.test"
        );
    }

    #[test]
    fn sec_012_bad_bounds_close_instead_of_dropping_a_faulty_candidate() {
        let text = "甲secret乙";
        let reversed = Range { start: 8, end: 2 };
        for invalid in [1..4, 3..3, reversed.clone(), 3..usize::MAX] {
            for projection in [
                Projection::new(text, std::slice::from_ref(&invalid), &[]),
                Projection::new(text, &[], std::slice::from_ref(&invalid)),
            ] {
                let result = projection.full();
                assert_eq!(result.text, MASKED_VALUE);
                assert!(result.masked && result.incomplete);
            }
        }
        let projection = Projection::new(text, &[], &[]);
        for invalid in [1..4, reversed, 3..usize::MAX] {
            let result = projection.window(invalid);
            assert_eq!(result.text, MASKED_VALUE);
            assert!(result.masked && result.incomplete);
        }
        let unproven = Projection::closed().window(0..3);
        assert_eq!(unproven.text, MASKED_VALUE);
        assert!(unproven.masked && unproven.incomplete);
    }

    #[test]
    fn sec_012_malformed_or_over_budget_urls_fail_closed_locally() {
        for malformed in [
            "not-a-url?token=secret",
            "https://user:pass@/path",
            "https://user:pass@x:foo/path",
            "https://user:123#part@example.test/path",
            "https://one@two@example.test/path",
            "https://example.test\\@other.test/path",
            "https://example.test/?%7token=secret",
            "https://example.test/?plain=yes;token=secret",
        ] {
            let result = Projection::value(malformed, EntityType::Url, &[]).full();
            assert_eq!(result.text, MASKED_VALUE);
            assert!(result.masked && result.incomplete);
        }
        let url = format!("https://example.test/{}", "a".repeat(MAX_URL_BYTES));
        let text = format!("前 {url} 后");
        let projection = Projection::new(&text, &[], &[span(&text, &url)]);
        assert_eq!(projection.full().text, "前 ****** 后");
        assert!(projection.full().incomplete);
        assert!(!projection.window(span(&text, "后")).incomplete);
    }

    #[test]
    fn rpt_001_export_can_reuse_the_same_plain_fragment_as_json_display() {
        // 只验证公共投影片段，不实现或验收 M2 文件导出。
        let url = "https://user:sample@example.test/?token=abcd&extra=recognizable";
        let text = format!("参考 {url} （完成）");
        let projection =
            Projection::new(&text, &[span(&text, "recognizable")], &[span(&text, url)]);
        let window = projection.window(span(&text, url));
        let json = serde_json::json!({ "evidence": window.text }).to_string();
        let export = Projection::value(url, EntityType::Url, &[span(url, "recognizable")]).full();
        assert_eq!(
            json,
            r#"{"evidence":"https://******@example.test/?token=******&extra=******"}"#
        );
        assert_eq!(
            serde_json::json!({ "evidence": export.text }).to_string(),
            json
        );
    }
}
