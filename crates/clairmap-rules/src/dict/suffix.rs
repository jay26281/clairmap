//! 公共后缀与内部后缀的匹配（D97 第 4 点；裁决 V6：匹配自写，数据随词典）。
//!
//! 规则写法与 Public Suffix List 相同：每条规则是一个域名（`com`、`co.uk`），`*.` 开头的是通配规则（`*.ck`），
//! `!` 开头的是例外规则（`!www.ck`）；没有规则命中时按隐含规则 `*` 处理。算法照 publicsuffix.org 的说明：
//!
//! 1. 域名（或它的某个后缀）与规则相等，或与通配规则的 `*` 标签对应时算命中；
//! 2. 多条规则命中时，例外规则优先，其次是标签最多的那条；都没有时取隐含规则 `*`；
//! 3. 例外规则的公共后缀是它去掉最左一个标签；
//! 4. 可注册域名是公共后缀再加一个标签；域名本身不长于公共后缀时没有可注册域名。
//!
//! 内部后缀（`local`、`corp` 或机构自己的 `acme.example`）用同一套算法：命中内部规则时得到的是“内部域名”
//! （如 `corp.local`），与公共的可注册域名区分开。两套规则放在一张表里一起比较，标签数相同时内部规则优先。
//!
//! 这里的结论只用作匹配键，不进规范值与提及 ID（D97 第 4 点）。

use core::net::IpAddr;
use std::collections::BTreeMap;

/// 后缀规则的来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SuffixSource {
    /// 公共后缀（`kind = public_suffix`）。
    Public,
    /// 内部后缀（`kind = internal_suffix`）。
    Internal,
}

impl SuffixSource {
    fn bit(self) -> u8 {
        match self {
            Self::Public => 1,
            Self::Internal => 2,
        }
    }
}

/// 命中的结论。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SuffixMatch {
    /// 来源。
    pub(crate) source: SuffixSource,
    /// 公共后缀（或内部后缀）本身，如 `co.uk`、`local`。
    pub(crate) suffix: String,
    /// 后缀加上一个标签：可注册域名，或内部后缀下的“内部域名”。域名不长于后缀时为空。
    pub(crate) registrable: Option<String>,
}

/// 一组后缀规则：精确规则与通配规则各一张表，值是来源的位集（公共 1、内部 2）。
/// 例外规则（只在公共后缀表里有）另用一张表记标签。
#[derive(Debug, Clone, Default)]
pub(crate) struct SuffixRules {
    exact: BTreeMap<Vec<String>, u8>,
    wildcard: BTreeMap<Vec<String>, u8>,
    exceptions: std::collections::BTreeSet<Vec<String>>,
}

impl SuffixRules {
    pub(crate) fn len(&self) -> usize {
        self.exact.len() + self.wildcard.len() + self.exceptions.len()
    }

    /// 把一条规则文本归一后放进表里：去空白、小写、去末尾点、IDN 转 ASCII；`!` 开头是例外规则，`*.` 开头是通配规则。
    /// 写法不合法（空标签、`*` 不在最左、标签超过 63 个字符）时为 `False`。
    pub(crate) fn insert(&mut self, text: &str, source: SuffixSource) -> bool {
        let Some((exception, wildcard, labels)) = parse_rule(text) else {
            return false;
        };
        if exception {
            self.exceptions.insert(labels);
        } else if wildcard {
            *self.wildcard.entry(labels).or_default() |= source.bit();
        } else {
            *self.exact.entry(labels).or_default() |= source.bit();
        }
        true
    }

    /// 找出 `host` 的后缀。主机先归一（小写、去末尾点、IDN 转 ASCII）；不是域名形态（IP、短主机名、空）时为 `None`。
    pub(crate) fn match_host(&self, host: &str) -> Option<SuffixMatch> {
        let normalized = normalize_host(host)?;
        if normalized.parse::<IpAddr>().is_ok() {
            return None;
        }
        let labels: Vec<&str> = normalized.split('.').collect();
        if labels.len() < 2 {
            return None;
        }
        let labels: Vec<String> = labels.iter().map(|label| label.to_string()).collect();
        // 各后缀位置上命中的规则里最好的那条：例外规则优先，其次标签数多，再次内部规则优先。
        let mut best: Option<(bool, usize, SuffixSource)> = None;
        for start in 0..labels.len() {
            let suffix = &labels[start..];
            let hit = if self.exceptions.contains(suffix) {
                Some((true, suffix.len(), SuffixSource::Public))
            } else if let Some(sources) = self.exact.get(suffix) {
                Some((false, suffix.len(), source_of(*sources)))
            } else {
                suffix
                    .get(1..)
                    .and_then(|rest| self.wildcard.get(rest))
                    .map(|sources| (false, suffix.len(), source_of(*sources)))
            };
            if let Some(hit) = hit
                && best.is_none_or(|current| hit > current)
            {
                best = Some(hit);
            }
        }
        // 没有规则命中：隐含规则 `*`（公共）。
        let (exception, count, source) = best.unwrap_or((false, 1, SuffixSource::Public));
        let suffix_labels = if exception { count - 1 } else { count };
        let suffix = labels[labels.len() - suffix_labels..].join(".");
        let registrable = (labels.len() > suffix_labels)
            .then(|| labels[labels.len() - suffix_labels - 1..].join("."));
        Some(SuffixMatch {
            source,
            suffix,
            registrable,
        })
    }
}

fn source_of(sources: u8) -> SuffixSource {
    if sources & SuffixSource::Internal.bit() != 0 {
        SuffixSource::Internal
    } else {
        SuffixSource::Public
    }
}

/// 一条归一后的规则：（是否例外，是否通配，标签；通配规则的 `*` 不算标签，表里记的是它右边的标签）。
type ParsedRule = (bool, bool, Vec<String>);

/// 把一条规则文本归一：去空白、小写、去末尾点、IDN 转 ASCII；`!` 开头是例外规则，`*.` 开头是通配规则。
/// 写法不合法（空标签、`*` 不在最左、既例外又通配、标签超过 63 个字符）时为 `None`。
pub(crate) fn parse_rule(text: &str) -> Option<ParsedRule> {
    let text = text.trim();
    let (exception, rest) = match text.strip_prefix('!') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (wildcard, rest) = match rest.strip_prefix("*.") {
        Some(rest) if !exception => (true, rest),
        _ => (false, rest),
    };
    let normalized = normalize_host(rest)?;
    let labels: Vec<String> = normalized.split('.').map(str::to_string).collect();
    if normalized.contains('*') || labels.len() > 126 {
        return None;
    }
    Some((exception, wildcard, labels))
}

/// 主机归一（只供查表，不是规范值）：去首尾空白与方括号、去末尾点、小写、IDN 转 ASCII；含空白、控制字符、`*`、
/// 空标签或超过 63 个字符的标签时为 `None`。
pub(crate) fn normalize_host(host: &str) -> Option<String> {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.is_empty()
        || host.len() > 253
        || host
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return None;
    }
    let lower = host.to_ascii_lowercase();
    let ascii = if lower.is_ascii() {
        lower
    } else {
        idna::domain_to_ascii(&lower).ok()?
    };
    if ascii.contains('*')
        || ascii.len() > 253
        || ascii
            .split('.')
            .any(|label| label.is_empty() || label.len() > 63)
    {
        return None;
    }
    Some(ascii)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(pairs: &[(&str, SuffixSource)]) -> SuffixRules {
        let mut rules = SuffixRules::default();
        for (text, source) in pairs {
            assert!(rules.insert(text, *source), "规则 {text}");
        }
        rules
    }

    fn find<'a>(rules: &SuffixRules, host: &str) -> (SuffixSource, String, Option<String>) {
        let found = rules
            .match_host(host)
            .unwrap_or_else(|| panic!("{host} 应有结论"));
        (
            found.source,
            found.suffix.clone(),
            found.registrable.clone(),
        )
    }

    #[test]
    fn ext_013_public_suffix_algorithm_examples() {
        let rules = rules(&[
            ("com", SuffixSource::Public),
            ("uk", SuffixSource::Public),
            ("co.uk", SuffixSource::Public),
            ("ck", SuffixSource::Public),
            ("*.ck", SuffixSource::Public),
            ("!www.ck", SuffixSource::Public),
            ("jp", SuffixSource::Public),
            ("kobe.jp", SuffixSource::Public),
            ("*.kobe.jp", SuffixSource::Public),
            ("!city.kobe.jp", SuffixSource::Public),
            ("CN", SuffixSource::Public),
            ("localhost", SuffixSource::Internal),
            ("local", SuffixSource::Internal),
        ]);
        // 官方说明里的例子。
        assert_eq!(
            find(&rules, "a.b.com"),
            (SuffixSource::Public, "com".into(), Some("b.com".into()))
        );
        assert_eq!(
            find(&rules, "a.b.co.uk"),
            (SuffixSource::Public, "co.uk".into(), Some("b.co.uk".into()))
        );
        assert_eq!(
            find(&rules, "test.www.ck"),
            (SuffixSource::Public, "ck".into(), Some("www.ck".into())),
            "例外规则去掉最左标签"
        );
        assert_eq!(
            find(&rules, "test.a.ck"),
            (
                SuffixSource::Public,
                "a.ck".into(),
                Some("test.a.ck".into())
            ),
            "通配规则"
        );
        assert_eq!(
            find(&rules, "b.ck"),
            (SuffixSource::Public, "b.ck".into(), None),
            "通配规则自己就是后缀"
        );
        assert_eq!(
            find(&rules, "test.b.ck"),
            (
                SuffixSource::Public,
                "b.ck".into(),
                Some("test.b.ck".into())
            )
        );
        assert!(rules.match_host("ck").is_none(), "单个标签没有后缀结论");
        assert_eq!(
            find(&rules, "a.b.kobe.jp"),
            (
                SuffixSource::Public,
                "b.kobe.jp".into(),
                Some("a.b.kobe.jp".into())
            )
        );
        assert_eq!(
            find(&rules, "a.city.kobe.jp"),
            (
                SuffixSource::Public,
                "kobe.jp".into(),
                Some("city.kobe.jp".into())
            )
        );
        // 没有规则命中：隐含 `*`。
        assert_eq!(
            find(&rules, "a.barbaz"),
            (
                SuffixSource::Public,
                "barbaz".into(),
                Some("a.barbaz".into())
            )
        );
        // 归一：大小写、末尾点。
        assert_eq!(
            find(&rules, "A.B.COM."),
            (SuffixSource::Public, "com".into(), Some("b.com".into()))
        );
        // 测试用的规则表里只有 `jp`（没有 `xn--r8jz45g.jp`）：按隐含 `*`，可注册域名是三级。
        assert_eq!(
            find(&rules, "www.xn--r8jz45g.jp"),
            (
                SuffixSource::Public,
                "jp".into(),
                Some("xn--r8jz45g.jp".into())
            )
        );
        // 内部后缀。
        assert_eq!(
            find(&rules, "db.corp.local"),
            (
                SuffixSource::Internal,
                "local".into(),
                Some("corp.local".into())
            )
        );
        assert_eq!(
            find(&rules, "x.localhost"),
            (
                SuffixSource::Internal,
                "localhost".into(),
                Some("x.localhost".into())
            )
        );
        // 规则表里只有 `cn`（没有 `com.cn`）：按隐含 `*`，可注册域名是 `com.cn`。
        assert_eq!(
            find(&rules, "a.b.com.cn"),
            (SuffixSource::Public, "cn".into(), Some("com.cn".into()))
        );
        // 不是域名形态。
        assert!(rules.match_host("192.0.2.1").is_none(), "IP 没有后缀");
        assert!(rules.match_host("localhost").is_none(), "单个标签");
        assert!(rules.match_host("").is_none());
        assert!(rules.match_host("a..b").is_none());
    }

    #[test]
    fn ext_013_bad_rules_are_rejected() {
        let mut rules = SuffixRules::default();
        for bad in ["", "*.a.*", "!*.a", "a..b", "a b"] {
            assert!(!rules.insert(bad, SuffixSource::Public), "{bad:?}");
        }
        assert_eq!(rules.len(), 0);
    }
}
