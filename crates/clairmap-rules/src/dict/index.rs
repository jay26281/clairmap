//! 词典的索引与匹配键（ADR-0039 D97 第 4 点；EXT-013）。
//!
//! [`Dictionaries`] 把生效的词典（内置 + 全局 + 项目，同一 ID 版本高者生效）按用途建成查找表：公共后缀与内部后缀
//! 一张后缀规则表，产品别名、弱口令、地区、威胁对象是排序的多值表（忽略大小写的词典按小写查），敏感路径是
//! 前缀表，平台自有域名是后缀表，排除表保留条目的匹配方式。平台注册表也编在这里：匹配键要给出平台代码。
//!
//! [`match_keys`] 是纯函数：给出某个类型、某个规范值的匹配键（可注册域名、内部域名、平台代码、产品的规范名、
//! 弱口令档位、敏感路径、省份代码、威胁对象的规范名）。它**不改规范值**，规范值与提及 ID 的计算不读任何词典；
//! 合并建议（切片 9）只用这些键。没有规范值的类型（`file_path`）给原文。
//!
//! 刻意不实现 `Debug`：弱口令表的词条是口令（LOG-004，裁决 V8）。

use std::collections::BTreeMap;

use clairmap_contracts::dictionary::{Dictionary, DictionaryKind, PlatformRegistry};
use clairmap_contracts::ontology::{AttributePair, EntityType};
use clairmap_contracts::rule_cmd::PackIssue;

use super::exclusion::{ExclusionEntry, parse_exclusion_entry};
use super::load::{DictLimits, check_dictionary, suffix_source};
use super::registry::{Registry, compile_registry};
use super::suffix::{SuffixRules, normalize_host};
use crate::pack::LoadLimits;
use crate::vocab::Vocab;

/// 匹配键的种类。
pub mod kind {
    /// 公共后缀下的可注册域名（如 `example.com`）。
    pub const REGISTRABLE_DOMAIN: &str = "registrable_domain";
    /// 内部后缀下的域名（如 `corp.local`）。
    pub const INTERNAL_DOMAIN: &str = "internal_domain";
    /// 主机落在平台自有域名下：平台代码。
    pub const PLATFORM_DOMAIN: &str = "platform_domain";
    /// 标识对上注册表的格式：平台代码。
    pub const PLATFORM: &str = "platform";
    /// 标识对上注册表的格式：标识种类。
    pub const ID_KIND: &str = "id_kind";
    /// 产品的规范名（别名词典给的，没有别名时是小写的产品名，不含版本）。
    pub const PRODUCT_KEY: &str = "product_key";
    /// 弱口令：档位（词条的 `value`，没有时是 `weak`）；**不是口令本身**。
    pub const WEAK_PASSWORD: &str = "weak_password";
    /// 敏感路径：命中的路径模式。
    pub const SENSITIVE_PATH: &str = "sensitive_path";
    /// 地区：行政区划代码的前两位（省级）。
    pub const REGION: &str = "region";
    /// 威胁对象：规范名（词条的 `value`，没有时是词条本身）。
    pub const THREAT: &str = "threat";
}

/// 一个匹配键。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchKey {
    /// 键的种类（见 [`kind`]）。
    pub kind: &'static str,
    /// 键的值。
    pub value: String,
}

/// 词条命中：词条的值与附带的属性。
#[derive(Clone, Default, PartialEq, Eq)]
pub struct DictHit {
    /// 词条的 `value`；没有时为空。
    pub value: Option<String>,
    /// 词条附带的属性。
    pub attributes: Vec<AttributePair>,
}

/// 加载好的一组词典与平台注册表。
#[derive(Clone, Default)]
pub struct Dictionaries {
    /// 生效的词典：ID → 版本（按 ID 排序）。
    ids: BTreeMap<String, String>,
    risk_kinds: BTreeMap<String, crate::risk::RiskDictionary>,
    suffixes: SuffixRules,
    /// 平台自有域名（词典）：域名 → 平台代码。
    platform_domains: BTreeMap<String, String>,
    aliases: Multimap,
    weak_passwords: Multimap,
    /// 敏感路径：（比较形态的路径模式，是否目录前缀，词条）。
    sensitive_paths: Vec<(String, bool, DictHit)>,
    regions: Multimap,
    threats: Multimap,
    exclusions: Vec<ExclusionEntry>,
    registry: Registry,
}

/// 建索引时的问题：有问题的词条不进索引，词典本身照常。
#[derive(Debug, Default)]
pub(crate) struct BuildIssues {
    pub(crate) errors: Vec<PackIssue>,
    pub(crate) warnings: Vec<PackIssue>,
}

/// 多值表：按词条排序；大小写敏感的词典与忽略大小写的词典（键已小写）各一张。
#[derive(Clone, Default)]
struct Multimap {
    exact: BTreeMap<String, Vec<DictHit>>,
    folded: BTreeMap<String, Vec<DictHit>>,
}

impl Multimap {
    fn insert(&mut self, key: String, fold: bool, hit: DictHit) {
        let map = if fold {
            &mut self.folded
        } else {
            &mut self.exact
        };
        map.entry(key).or_default().push(hit);
    }

    /// 大小写敏感的表按原文查，忽略大小写的表按小写查；两边都命中时都返回。
    fn get(&self, key: &str) -> Vec<&DictHit> {
        let mut out: Vec<&DictHit> = self
            .exact
            .get(key)
            .map(|hits| hits.iter().collect())
            .unwrap_or_default();
        if let Some(hits) = self.folded.get(&key.to_lowercase()) {
            out.extend(hits);
        }
        out
    }

    fn len(&self) -> usize {
        self.exact.len() + self.folded.len()
    }
}

impl crate::risk::RiskDictionaries for Dictionaries {
    fn weak_tier(&self, value: &str) -> Option<crate::risk::WeakTier> {
        use crate::risk::WeakTier;
        let hits = self.weak_passwords.get(value);
        if hits
            .iter()
            .any(|hit| hit.value.as_deref() == Some("vendor_default"))
        {
            Some(WeakTier::VendorDefault)
        } else {
            (!hits.is_empty()).then_some(WeakTier::Dictionary)
        }
    }

    fn internal_domain(&self, host: &str) -> bool {
        self.suffixes
            .match_host(host)
            .is_some_and(|found| found.source == super::suffix::SuffixSource::Internal)
    }

    fn platform_owned(&self, host: &str) -> bool {
        let Some(host) = normalize_host(host) else {
            return false;
        };
        let mut suffix = host.as_str();
        loop {
            if self.platform_domains.contains_key(suffix) {
                return true;
            }
            match suffix.split_once('.') {
                Some((_, rest)) => suffix = rest,
                None => return self.registry.owned_domain(&host).is_some(),
            }
        }
    }
}

impl Dictionaries {
    /// 空的词典集（没有注册表）。
    pub fn empty() -> Self {
        Self::default()
    }

    /// 风险检测复用抽取的词典索引，无须装配抽取规则。
    pub fn for_risk(
        dictionaries: &BTreeMap<String, Dictionary>,
        registry: &PlatformRegistry,
        vocab: &Vocab,
    ) -> Self {
        build(dictionaries, Some(registry), vocab, &LoadLimits::USER).0
    }

    /// 生效的词典：（ID，版本），按 ID 排序。
    pub fn ids(&self) -> impl Iterator<Item = (&str, &str)> {
        self.ids
            .iter()
            .map(|(id, version)| (id.as_str(), version.as_str()))
    }

    /// 实际生效且影响风险检测的词典种类。
    pub fn risk_kind(&self, id: &str) -> Option<crate::risk::RiskDictionary> {
        self.risk_kinds.get(id).copied()
    }

    /// 各表的条目数（公共后缀与内部后缀、平台自有域名、产品别名、弱口令、敏感路径、地区、威胁对象、排除表）。
    pub fn counts(&self) -> [usize; 8] {
        [
            self.suffixes.len(),
            self.platform_domains.len(),
            self.aliases.len(),
            self.weak_passwords.len(),
            self.sensitive_paths.len(),
            self.regions.len(),
            self.threats.len(),
            self.exclusions.len(),
        ]
    }

    /// 编译好的平台注册表。
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// 排除表的条目（按词典 ID、再按词条顺序）。
    pub fn exclusions(&self) -> &[ExclusionEntry] {
        &self.exclusions
    }

    /// 主机属于哪个平台：词典的平台自有域名与注册表的自有域名（取最长后缀），都没有时看注册表的主机标签词。
    /// 返回平台代码。
    pub fn platform_of_host(&self, host: &str) -> Option<String> {
        if let Some(normalized) = normalize_host(host) {
            let labels: Vec<&str> = normalized.split('.').collect();
            for start in 0..labels.len() {
                let suffix = labels[start..].join(".");
                if let Some(code) = self.platform_domains.get(&suffix) {
                    return Some(code.clone());
                }
            }
        }
        self.registry.platform_of_host(host).map(str::to_string)
    }

    /// 弱口令的档位（词条的 `value`；没有时是 `weak`）；不是弱口令时为空。
    pub fn weak_password_tier(&self, value: &str) -> Option<String> {
        self.weak_passwords
            .get(value)
            .first()
            .map(|hit| hit.value.clone().unwrap_or_else(|| "weak".to_string()))
    }

    /// 敏感路径：命中的路径模式（比较形态：反斜杠当正斜杠）；不是敏感路径时为空。
    /// 目录模式（以斜杠结尾）按前缀比，文件模式按整串比；模式里的 `*` 匹配一整段目录名（`/home/*/.ssh/`）。
    pub fn sensitive_path(&self, path: &str) -> Option<&str> {
        let path = normalize_path_key(path);
        self.sensitive_paths
            .iter()
            .find(|(pattern, directory, _)| path_matches(pattern, *directory, &path))
            .map(|(pattern, _, _)| pattern.as_str())
    }

    /// 地址开头的省份：行政区划代码的前两位（词条的 `value`；没有时是词条本身）。全称与简称都认；
    /// `中国`、`中华人民共和国` 开头时去掉再看。可能有多个（全称与简称各命中一次时取值相同，去重）。
    pub fn region_of(&self, address: &str) -> Vec<String> {
        let mut codes: Vec<String> = Vec::new();
        let trimmed = address.trim();
        let bare = trimmed
            .trim_start_matches("中华人民共和国")
            .trim_start_matches("中国")
            .trim();
        for text in [trimmed, bare] {
            for prefix in province_prefixes(text) {
                for hit in self.regions.get(&prefix) {
                    let code = hit.value.clone().unwrap_or(prefix.clone());
                    if !codes.contains(&code) {
                        codes.push(code);
                    }
                }
            }
        }
        codes
    }

    /// 引擎在收尾草稿时用（D97 第 1、4 点）：对上的注册表格式给 `access_key` / `app_id` 补 `provider` / `id_kind` /
    /// `platform`，落在平台自有域名下的主机类提及（域名、URL、服务、邮箱，以及 FQDN 形态的主机）标
    /// `scope = platform_owned` 与 `platform`。只加属性：规范值与提及 ID 不读词典与注册表。
    pub(crate) fn annotate(
        &self,
        entity_type: EntityType,
        raw: &str,
    ) -> Vec<(&'static str, String)> {
        if matches!(entity_type, EntityType::AccessKey | EntityType::AppId) {
            return self.registry.attributes_for(entity_type, raw);
        }
        let host = match entity_type {
            EntityType::Domain => Some(raw),
            EntityType::Host => fqdn_host(raw),
            EntityType::Url | EntityType::Service => authority_host(raw),
            EntityType::Email => raw.rsplit_once('@').map(|(_, domain)| domain),
            _ => None,
        };
        match host.and_then(|host| self.platform_of_host(host)) {
            Some(code) => vec![("scope", "platform_owned".to_string()), ("platform", code)],
            None => Vec::new(),
        }
    }
}

/// 建索引：逐个词典做词条级检查（有问题的词条不进索引），再编译注册表。`keywords` 词典由引擎合成规则，这里只登记 ID。
pub(crate) fn build(
    dictionaries: &BTreeMap<String, Dictionary>,
    registry: Option<&PlatformRegistry>,
    vocab: &Vocab,
    limits: &LoadLimits,
) -> (Dictionaries, BuildIssues) {
    let mut issues = BuildIssues::default();
    let mut dicts = Dictionaries::default();
    for (id, dictionary) in dictionaries {
        let (bad, found) = check_dictionary(dictionary, vocab, &DictLimits::USER);
        issues.errors.extend(found.errors);
        issues.warnings.extend(found.warnings);
        dicts.ids.insert(id.clone(), dictionary.version.clone());
        let risk_kind = match dictionary.kind {
            DictionaryKind::WeakPassword => Some(crate::risk::RiskDictionary::WeakPassword),
            DictionaryKind::PublicSuffix | DictionaryKind::InternalSuffix => {
                Some(crate::risk::RiskDictionary::InternalSuffix)
            }
            DictionaryKind::PlatformOwned => Some(crate::risk::RiskDictionary::PlatformOwned),
            _ => None,
        };
        if let Some(kind) = risk_kind {
            dicts.risk_kinds.insert(id.clone(), kind);
        }
        if dictionary.kind == DictionaryKind::Keywords {
            continue;
        }
        let fold = dictionary.case_insensitive;
        for (position, entry) in dictionary.entries.iter().enumerate() {
            if bad.contains(&position) {
                continue;
            }
            let hit = DictHit {
                value: entry.value.clone(),
                attributes: entry.attributes.clone(),
            };
            match dictionary.kind {
                DictionaryKind::Keywords => unreachable!("上面已经跳过"),
                DictionaryKind::PublicSuffix | DictionaryKind::InternalSuffix => {
                    if let Some(source) = suffix_source(dictionary.kind) {
                        // 写法在检查时已经判过；归一后与别的词典重复的规则只留一份。
                        let _ = dicts.suffixes.insert(&entry.key, source);
                    }
                }
                DictionaryKind::PlatformOwned => {
                    if let Some(host) = normalize_host(&entry.key) {
                        dicts.platform_domains.insert(
                            host,
                            entry.value.clone().unwrap_or_else(|| entry.key.clone()),
                        );
                    }
                }
                DictionaryKind::ProductAlias => {
                    dicts.aliases.insert(entry.key.to_lowercase(), fold, hit);
                }
                DictionaryKind::WeakPassword => {
                    let key = if fold {
                        entry.key.to_lowercase()
                    } else {
                        entry.key.clone()
                    };
                    dicts.weak_passwords.insert(key, fold, hit);
                }
                DictionaryKind::SensitivePath => {
                    let (pattern, directory) = path_pattern(&entry.key);
                    dicts.sensitive_paths.push((pattern, directory, hit));
                }
                DictionaryKind::Region => {
                    dicts
                        .regions
                        .insert(entry.key.trim().to_string(), fold, hit);
                }
                DictionaryKind::Threat => {
                    dicts.threats.insert(entry.key.to_lowercase(), fold, hit);
                }
                DictionaryKind::Exclusion => {
                    match parse_exclusion_entry(&entry.key, &entry.attributes, vocab) {
                        Ok((exclusion, warnings)) => {
                            for code in warnings {
                                issues.warnings.push(PackIssue {
                                    code,
                                    rule: Some(id.clone()),
                                    field: Some(format!("entries[{position}].attributes")),
                                    line: None,
                                });
                            }
                            dicts.exclusions.push(exclusion);
                        }
                        Err(code) => issues.errors.push(PackIssue {
                            code,
                            rule: Some(id.clone()),
                            field: Some(format!("entries[{position}].attributes")),
                            line: None,
                        }),
                    }
                }
            }
        }
    }
    dicts
        .sensitive_paths
        .sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    dicts
        .sensitive_paths
        .dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    let (registry, registry_issues) = compile_registry(registry, vocab, limits);
    issues.errors.extend(registry_issues.errors);
    issues.warnings.extend(registry_issues.warnings);
    dicts.registry = registry;
    (dicts, issues)
}

/// 地址开头的省份候选：从头起每个前缀（至多 8 个字符），长的在前。
fn province_prefixes(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().take(8).collect();
    (1..=chars.len())
        .rev()
        .map(|len| chars[..len].iter().collect::<String>())
        .collect()
}

/// 产品名的小写形态（不含 `@版本`）。
fn product_name(product: &str) -> Option<String> {
    let name = match product.rsplit_once('@') {
        Some((name, _)) => name,
        None => product,
    };
    let name = name.trim().to_lowercase();
    (!name.is_empty()).then_some(name)
}

/// 敏感路径模式的比较形态：去首尾空白、反斜杠当正斜杠；以斜杠结尾的是目录前缀，去掉末尾的斜杠并标记。
fn path_pattern(pattern: &str) -> (String, bool) {
    let pattern = pattern.trim().replace('\\', "/");
    match pattern.strip_suffix('/') {
        Some(without) => (without.to_string(), true),
        None => (pattern, false),
    }
}

/// 路径模式与路径的比较：不含 `*` 时目录模式按路径段的前缀（`/etc/ssh` 之下才算，`/etc/sshd_config` 不算）、
/// 文件模式按整串；含 `*` 时逐段比（`*` 匹配任意一段），目录模式允许路径在模式之后还有下级，文件模式要求同时比完。
fn path_matches(pattern: &str, directory: bool, path: &str) -> bool {
    if !pattern.contains('*') {
        return if directory {
            // 目录模式已经去掉末尾的斜杠（`path_pattern`）：前缀之后要么路径到此为止，要么紧跟一个斜杠。
            path.starts_with(pattern)
                && path
                    .as_bytes()
                    .get(pattern.len())
                    .is_none_or(|byte| *byte == b'/')
        } else {
            pattern == path
        };
    }
    let mut pattern_parts = pattern.split('/');
    let mut path_parts = path.split('/');
    loop {
        match (pattern_parts.next(), path_parts.next()) {
            (None, None) => return true,
            (None, Some(_)) => return directory,
            (Some(_), None) => return false,
            (Some(expected), Some(found)) => {
                if expected != "*" && expected != found {
                    return false;
                }
            }
        }
    }
}

/// 路径的比较形态（供比对）：去首尾空白、反斜杠当正斜杠、去末尾斜杠。大小写保留。
fn normalize_path_key(path: &str) -> String {
    let path = path.trim().replace('\\', "/");
    path.strip_suffix('/').unwrap_or(&path).to_string()
}

/// FQDN 形态的主机提及（切片 8b 新增的 `host` 类型）：含点、去掉末尾点、不是 IP 地址时给出它，按域名的主机分支处理。
/// 短主机名（`localhost`、`web01`）、IP（含 `::ffff:192.0.2.1` 这种带点的写法）与空串不处理。
fn fqdn_host(raw: &str) -> Option<&str> {
    let host = raw.trim();
    let host = host.strip_suffix('.').unwrap_or(host);
    (host.contains('.') && host.parse::<core::net::IpAddr>().is_err()).then_some(host)
}

/// `host[:port]`、`scheme://host[:port]/…`、`[v6]:port` 里的主机；只有裸端口或空时为 `None`。
fn authority_host(text: &str) -> Option<&str> {
    let after = text.split_once("://").map_or(text, |(_, rest)| rest);
    let authority = after.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    if let Some(rest) = host_port.strip_prefix('[') {
        return rest.split_once(']').map(|(host, _)| host);
    }
    let host = match host_port.rsplit_once(':') {
        Some((host, _)) if !host.contains(':') => host,
        _ => host_port,
    };
    (!host.is_empty() && !host.bytes().all(|byte| byte.is_ascii_digit())).then_some(host)
}

/// 某类型、某规范值的全部匹配键（没有规范值的类型给原文）。按种类与取值排序、去重。
pub fn match_keys(
    entity_type: EntityType,
    normalized: &str,
    dicts: &Dictionaries,
) -> Vec<MatchKey> {
    let text = normalized.trim();
    let mut keys: Vec<MatchKey> = Vec::new();
    if !text.is_empty() {
        match entity_type {
            EntityType::Domain => push_host_keys(&mut keys, text, dicts),
            EntityType::Url | EntityType::Service => {
                if let Some(host) = authority_host(text) {
                    push_host_keys(&mut keys, host, dicts);
                }
            }
            EntityType::Email => {
                if let Some((_, domain)) = text.rsplit_once('@') {
                    push_host_keys(&mut keys, domain, dicts);
                }
            }
            // FQDN 形态的主机（含点、不是 IP）与域名同一套键；短主机名、IP 没有后缀结论。
            EntityType::Host => {
                if let Some(host) = fqdn_host(text) {
                    push_host_keys(&mut keys, host, dicts);
                }
            }
            EntityType::Product => {
                if let Some(name) = product_name(text) {
                    let canonical = dicts
                        .aliases
                        .get(&name)
                        .first()
                        .and_then(|hit| hit.value.clone())
                        .unwrap_or(name);
                    keys.push(MatchKey {
                        kind: kind::PRODUCT_KEY,
                        value: canonical,
                    });
                }
            }
            EntityType::AppId | EntityType::AccessKey => {
                // 规范值可能带命名空间前缀（`wechat:wx…`）：按冒号后面的标识查注册表。
                let id = text.split_once(':').map_or(text, |(_, id)| id);
                if let Some(found) = dicts.registry.identify(entity_type, id) {
                    keys.push(MatchKey {
                        kind: kind::PLATFORM,
                        value: found.platform.clone(),
                    });
                    keys.push(MatchKey {
                        kind: kind::ID_KIND,
                        value: found.id_kind.clone(),
                    });
                }
            }
            EntityType::Credential => {
                if let Some(tier) = dicts.weak_password_tier(text) {
                    keys.push(MatchKey {
                        kind: kind::WEAK_PASSWORD,
                        value: tier,
                    });
                }
            }
            EntityType::FilePath | EntityType::WebPath => {
                if let Some(pattern) = dicts.sensitive_path(text) {
                    keys.push(MatchKey {
                        kind: kind::SENSITIVE_PATH,
                        value: pattern.to_string(),
                    });
                }
            }
            EntityType::Address | EntityType::Facility => {
                keys.extend(dicts.region_of(text).into_iter().map(|code| MatchKey {
                    kind: kind::REGION,
                    value: code,
                }));
            }
            EntityType::ThreatEntity => {
                for hit in dicts.threats.get(text) {
                    keys.push(MatchKey {
                        kind: kind::THREAT,
                        value: hit.value.clone().unwrap_or_else(|| text.to_lowercase()),
                    });
                }
            }
            _ => {}
        }
    }
    keys.sort_by(|a, b| (a.kind, &a.value).cmp(&(b.kind, &b.value)));
    keys.dedup();
    keys
}

/// 主机类的匹配键：后缀规则给出可注册域名或内部域名；平台自有域名给出平台代码。
fn push_host_keys(keys: &mut Vec<MatchKey>, host: &str, dicts: &Dictionaries) {
    if let Some(found) = dicts.suffixes.match_host(host)
        && let Some(registrable) = found.registrable
    {
        keys.push(MatchKey {
            kind: if found.source == super::suffix::SuffixSource::Internal {
                kind::INTERNAL_DOMAIN
            } else {
                kind::REGISTRABLE_DOMAIN
            },
            value: registrable,
        });
    }
    if let Some(code) = dicts.platform_of_host(host) {
        keys.push(MatchKey {
            kind: kind::PLATFORM_DOMAIN,
            value: code,
        });
    }
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::rule_cmd::PackIssueCode;

    use super::*;
    use crate::dict::test_support::{dictionaries, dictionary, registry};
    use crate::engine::test_support::vocabulary;

    /// 换成有序映射以前的建法：逐条插进有序数组。只用来对照查出来的结果。
    #[derive(Default)]
    struct SortedArrays {
        exact: Vec<(String, Vec<DictHit>)>,
        folded: Vec<(String, Vec<DictHit>)>,
    }

    impl SortedArrays {
        fn insert(&mut self, key: String, fold: bool, hit: DictHit) {
            let map = if fold {
                &mut self.folded
            } else {
                &mut self.exact
            };
            match map.binary_search_by(|(known, _)| known.cmp(&key)) {
                Ok(at) => map[at].1.push(hit),
                Err(at) => map.insert(at, (key, vec![hit])),
            }
        }

        fn get(&self, key: &str) -> Vec<&DictHit> {
            let find = |map: &'_ [(String, Vec<DictHit>)], key: &str| {
                map.binary_search_by(|(known, _)| known.as_str().cmp(key))
                    .ok()
            };
            let mut out: Vec<_> = find(&self.exact, key)
                .map(|at| self.exact[at].1.iter().collect())
                .unwrap_or_default();
            if let Some(at) = find(&self.folded, &key.to_lowercase()) {
                out.extend(self.folded[at].1.iter());
            }
            out
        }
    }

    #[test]
    fn ext_013_ordered_maps_find_the_same_entries_as_sorted_arrays() {
        let mut maps = Multimap::default();
        let mut arrays = SortedArrays::default();
        let mut words = Vec::new();
        // 次序打乱，带重复的词、只差大小写的词与中文；大小写敏感与不敏感的词典混着来。
        for n in 0..6_000_u32 {
            let seed = n.wrapping_mul(2_654_435_761) % 4_001;
            let word = match seed % 3 {
                0 => format!("Word{seed:x}"),
                1 => format!("WORD{:x}", seed / 2),
                _ => format!("词{seed}É"),
            };
            let fold = n % 5 < 2;
            let key = if fold {
                word.to_lowercase()
            } else {
                word.clone()
            };
            let hit = DictHit {
                value: Some(n.to_string()),
                attributes: Vec::new(),
            };
            maps.insert(key.clone(), fold, hit.clone());
            arrays.insert(key, fold, hit);
            words.push(word);
        }
        assert_eq!(maps.len(), arrays.exact.len() + arrays.folded.len());
        let mut found = 0;
        for word in &words {
            for asked in [
                word.clone(),
                word.to_lowercase(),
                word.to_uppercase(),
                format!("{word}x"),
            ] {
                let hits = maps.get(&asked);
                assert!(hits == arrays.get(&asked), "{asked}");
                found += hits.len();
            }
        }
        assert!(found > words.len());
    }

    /// 一份带公共后缀、内部后缀、产品别名与平台自有域名的小词典集。
    fn sample_dicts() -> Dictionaries {
        dictionaries(&[
            dictionary(
                "format_version = 1\nid = \"example.suffix\"\nname = \"s\"\nversion = \"1.0.0\"\nkind = \"public_suffix\"\ncase_insensitive = true\n[[entries]]\nkey = \"com\"\n[[entries]]\nkey = \"co.uk\"\n[[entries]]\nkey = \"*.ck\"\n[[entries]]\nkey = \"!www.ck\"\n",
            ),
            dictionary(
                "format_version = 1\nid = \"example.internal\"\nname = \"i\"\nversion = \"1.0.0\"\nkind = \"internal_suffix\"\ncase_insensitive = true\n[[entries]]\nkey = \"local\"\n",
            ),
            dictionary(
                "format_version = 1\nid = \"example.alias\"\nname = \"a\"\nversion = \"1.0.0\"\nkind = \"product_alias\"\ncase_insensitive = true\n[[entries]]\nkey = \"达梦8\"\nvalue = \"达梦数据库\"\n[[entries]]\nkey = \"DM8\"\nvalue = \"达梦数据库\"\n[[entries]]\nkey = \"麒麟\"\nattributes = [{ name = \"product_kind\", value = \"os\" }]\n",
            ),
            dictionary(
                "format_version = 1\nid = \"example.owned\"\nname = \"o\"\nversion = \"1.0.0\"\nkind = \"platform_owned\"\ncase_insensitive = true\n[[entries]]\nkey = \"cdn.example\"\nvalue = \"example_cdn\"\n",
            ),
        ])
    }

    /// （键的种类，键的值）。
    fn keys(
        entity_type: EntityType,
        value: &str,
        dicts: &Dictionaries,
    ) -> Vec<(&'static str, String)> {
        match_keys(entity_type, value, dicts)
            .into_iter()
            .map(|key| (key.kind, key.value))
            .collect()
    }

    /// 可注册域名按公共后缀表算（规则、通配、例外），内网后缀给出内部域名；产品别名词典给出规范名，
    /// 没有别名时是小写的产品名。规范值不被改动（D97 第 4 点）。
    #[test]
    fn ext_013_match_keys_registrable_domain_and_product_alias() {
        let dicts = sample_dicts();
        let registrable = || (kind::REGISTRABLE_DOMAIN, "example.com".to_string());
        assert_eq!(
            keys(EntityType::Domain, "www.example.com", &dicts),
            vec![registrable()]
        );
        assert_eq!(
            keys(EntityType::Domain, "a.b.example.com", &dicts),
            vec![registrable()],
            "多级主机同一个键"
        );
        assert_eq!(
            keys(EntityType::Domain, "test.www.ck", &dicts),
            vec![(kind::REGISTRABLE_DOMAIN, "www.ck".into())],
            "例外规则：www.ck 本身可注册"
        );
        assert!(
            keys(EntityType::Domain, "b.ck", &dicts).is_empty(),
            "通配规则命中的后缀自己就是公共后缀"
        );
        assert_eq!(
            keys(EntityType::Domain, "test.b.ck", &dicts),
            vec![(kind::REGISTRABLE_DOMAIN, "test.b.ck".into())]
        );
        assert_eq!(
            keys(EntityType::Domain, "a.b.co.uk", &dicts),
            vec![(kind::REGISTRABLE_DOMAIN, "b.co.uk".into())]
        );
        // URL、服务、邮箱取主机。
        assert_eq!(
            keys(EntityType::Url, "https://www.example.com/a?b=1", &dicts),
            vec![registrable()]
        );
        assert_eq!(
            keys(EntityType::Service, "www.example.com:443", &dicts),
            vec![registrable()]
        );
        assert_eq!(
            keys(EntityType::Email, "a.b@example.com", &dicts),
            vec![registrable()]
        );
        assert!(
            keys(EntityType::Service, "443", &dicts).is_empty(),
            "裸端口没有主机"
        );
        // 内部后缀。
        assert_eq!(
            keys(EntityType::Domain, "db.corp.local", &dicts),
            vec![(kind::INTERNAL_DOMAIN, "corp.local".into())]
        );
        assert!(
            keys(EntityType::Domain, "192.0.2.1", &dicts).is_empty(),
            "IP 没有后缀结论"
        );
        assert!(
            keys(EntityType::Domain, "localhost", &dicts).is_empty(),
            "单个标签"
        );
        // 平台自有域名：取最长后缀，给出平台代码；同时仍有可注册域名键。
        assert_eq!(
            keys(EntityType::Domain, "img.cdn.example", &dicts),
            vec![
                (kind::PLATFORM_DOMAIN, "example_cdn".to_string()),
                (kind::REGISTRABLE_DOMAIN, "cdn.example".to_string()),
            ]
        );
        // 产品别名。
        assert_eq!(
            keys(EntityType::Product, "达梦8@8.1.3", &dicts),
            vec![(kind::PRODUCT_KEY, "达梦数据库".into())]
        );
        assert_eq!(
            keys(EntityType::Product, "dm8", &dicts),
            vec![(kind::PRODUCT_KEY, "达梦数据库".into())]
        );
        assert_eq!(
            keys(EntityType::Product, "麒麟", &dicts),
            vec![(kind::PRODUCT_KEY, "麒麟".into())],
            "没有别名时是小写的名字"
        );
        assert_eq!(
            keys(EntityType::Product, "未知产品@1.0", &dicts),
            vec![(kind::PRODUCT_KEY, "未知产品".into())]
        );
        // 其他类型：弱口令只给档位、敏感路径给模式、地址给省份代码、威胁对象给规范名。
        let dicts = dictionaries(&[
            dictionary(
                "format_version = 1\nid = \"example.weak\"\nname = \"w\"\nversion = \"1.0.0\"\nkind = \"weak_password\"\n[[entries]]\nkey = \"Fictional-Pw-1\"\nvalue = \"top100\"\n[[entries]]\nkey = \"Fictional-Pw-2\"\n",
            ),
            dictionary(
                "format_version = 1\nid = \"example.paths\"\nname = \"p\"\nversion = \"1.0.0\"\nkind = \"sensitive_path\"\n[[entries]]\nkey = \"/etc/\"\nvalue = \"system_config\"\n[[entries]]\nkey = \"C:/Windows/System32/config/SAM\"\n",
            ),
            dictionary(
                "format_version = 1\nid = \"example.region\"\nname = \"r\"\nversion = \"1.0.0\"\nkind = \"region\"\n[[entries]]\nkey = \"广东\"\nvalue = \"44\"\n[[entries]]\nkey = \"广东省\"\nvalue = \"44\"\n",
            ),
            dictionary(
                "format_version = 1\nid = \"example.threat\"\nname = \"t\"\nversion = \"1.0.0\"\nkind = \"threat\"\ncase_insensitive = true\n[[entries]]\nkey = \"Fictional RAT\"\nvalue = \"fictional_rat\"\n",
            ),
        ]);
        assert_eq!(
            keys(EntityType::Credential, "Fictional-Pw-1", &dicts),
            vec![(kind::WEAK_PASSWORD, "top100".into())]
        );
        assert_eq!(
            keys(EntityType::Credential, "Fictional-Pw-2", &dicts),
            vec![(kind::WEAK_PASSWORD, "weak".into())]
        );
        assert!(
            !format!(
                "{:?}",
                keys(EntityType::Credential, "Fictional-Pw-2", &dicts)
            )
            .contains("Fictional-Pw-2"),
            "匹配键里不出口令本身"
        );
        assert!(keys(EntityType::Credential, "Fictional-Pw-9", &dicts).is_empty());
        assert_eq!(
            keys(EntityType::FilePath, "/etc/nginx/nginx.conf", &dicts),
            vec![(kind::SENSITIVE_PATH, "/etc".into())]
        );
        assert_eq!(
            keys(
                EntityType::FilePath,
                "C:\\Windows\\System32\\config\\SAM",
                &dicts
            ),
            vec![(
                kind::SENSITIVE_PATH,
                "C:/Windows/System32/config/SAM".into()
            )]
        );
        assert_eq!(
            keys(EntityType::Address, "广东省深圳市南山区", &dicts),
            vec![(kind::REGION, "44".into())]
        );
        assert_eq!(
            keys(EntityType::Address, "中国广东深圳", &dicts),
            vec![(kind::REGION, "44".into())]
        );
        assert!(keys(EntityType::Address, "北京市朝阳区", &dicts).is_empty());
        assert_eq!(
            keys(EntityType::ThreatEntity, "fictional rat", &dicts),
            vec![(kind::THREAT, "fictional_rat".into())]
        );
        // 模式里的 `*` 匹配一整段目录名：目录模式按前缀，文件模式按整串。
        let dicts = dictionaries(&[dictionary(
            "format_version = 1\nid = \"example.home\"\nname = \"h\"\nversion = \"1.0.0\"\nkind = \"sensitive_path\"\n[[entries]]\nkey = \"/home/*/.ssh/\"\n[[entries]]\nkey = \"/home/*/.git-credentials\"\n",
        )]);
        assert_eq!(
            keys(EntityType::FilePath, "/home/alice/.ssh/id_ed25519", &dicts),
            vec![(kind::SENSITIVE_PATH, "/home/*/.ssh".into())]
        );
        assert_eq!(
            keys(EntityType::FilePath, "/home/alice/.git-credentials", &dicts),
            vec![(kind::SENSITIVE_PATH, "/home/*/.git-credentials".into())]
        );
        assert!(
            keys(
                EntityType::FilePath,
                "/home/alice/.git-credentials.bak",
                &dicts
            )
            .is_empty(),
            "文件模式按整串比"
        );
        assert!(
            keys(
                EntityType::FilePath,
                "/home/alice/notes/.ssh/config",
                &dicts
            )
            .is_empty(),
            "`*` 只匹配一段"
        );
        assert!(keys(EntityType::FilePath, "/home/.ssh/id_ed25519", &dicts).is_empty());
        assert!(
            keys(EntityType::Ip, "192.0.2.1", &dicts).is_empty(),
            "没有键的类型"
        );
        assert!(keys(EntityType::Domain, "  ", &dicts).is_empty(), "空值");
    }

    /// 目录模式按路径段比：`/etc/ssh` 之下的路径算，`/etc/sshd_config` 不算（只是字符串前缀对得上）。
    #[test]
    fn ext_013_sensitive_path_directory_matches_whole_segments() {
        let dicts = dictionaries(&[dictionary(
            "format_version = 1\nid = \"example.paths\"\nname = \"p\"\nversion = \"1.0.0\"\nkind = \"sensitive_path\"\n[[entries]]\nkey = \"/etc/ssh/\"\n",
        )]);
        assert_eq!(
            dicts.sensitive_path("/etc/ssh/sshd_config"),
            Some("/etc/ssh")
        );
        assert_eq!(dicts.sensitive_path("/etc/ssh"), Some("/etc/ssh"));
        assert_eq!(dicts.sensitive_path("/etc/ssh/"), Some("/etc/ssh"));
        assert_eq!(
            dicts.sensitive_path("/etc/ssh/../sshd_config"),
            Some("/etc/ssh")
        );
        assert_eq!(
            dicts.sensitive_path("/etc/sshd_config"),
            None,
            "前缀之后不是斜杠：不算"
        );
        assert_eq!(dicts.sensitive_path("/etc/ssh_config"), None);
        assert_eq!(dicts.sensitive_path("/usr/share/ssh"), None);
        assert!(keys(EntityType::FilePath, "/etc/sshd_config", &dicts).is_empty());
        assert_eq!(
            keys(EntityType::WebPath, "\\etc\\ssh\\sshd_config", &dicts),
            vec![(kind::SENSITIVE_PATH, "/etc/ssh".to_string())],
            "反斜杠当正斜杠"
        );
    }

    /// FQDN 形态的 `host` 提及按域名的主机分支处理：可注册域名、内部域名与平台代码的匹配键，
    /// 落在平台自有域名下时标 `scope = platform_owned` 与 `platform`。短主机名与 IP 不处理。
    #[test]
    fn ext_013_fqdn_host_takes_the_domain_branch() {
        let dicts = sample_dicts();
        assert_eq!(
            keys(EntityType::Host, "img.cdn.example", &dicts),
            vec![
                (kind::PLATFORM_DOMAIN, "example_cdn".to_string()),
                (kind::REGISTRABLE_DOMAIN, "cdn.example".to_string()),
            ],
            "与同一主机的 domain 提及同一套键"
        );
        assert_eq!(
            keys(EntityType::Domain, "img.cdn.example", &dicts),
            keys(EntityType::Host, "img.cdn.example", &dicts)
        );
        assert_eq!(
            keys(EntityType::Host, "DB.Corp.Local.", &dicts),
            vec![(kind::INTERNAL_DOMAIN, "corp.local".into())],
            "不分大小写、去末尾点"
        );
        assert_eq!(
            dicts.annotate(EntityType::Host, "img.cdn.example"),
            [
                ("scope", "platform_owned".to_string()),
                ("platform", "example_cdn".to_string())
            ]
        );
        assert!(
            dicts
                .annotate(EntityType::Host, "www.example.com")
                .is_empty(),
            "不在平台自有域名下"
        );
        // 不是 FQDN 的主机：短主机名、localhost、IP（含带点的 IPv4 映射写法）。
        for host in [
            "web01",
            "localhost",
            "192.0.2.1",
            "::ffff:192.0.2.1",
            "",
            ".",
        ] {
            assert!(keys(EntityType::Host, host, &dicts).is_empty(), "{host:?}");
            assert!(
                dicts.annotate(EntityType::Host, host).is_empty(),
                "{host:?}"
            );
        }
    }

    /// 1 万词的关键词词典能编译、能命中（裁决 V5 的目标是 10 万词构建 ≤ 3 秒、自动机内存 ≤ 32 MiB；
    /// 吞吐由 `cargo xtask bench-extract --dict-terms` 量）。编译耗时打印出来，断言只设宽松的上限。
    #[test]
    fn ext_001_dictionary_10k_terms_compiles() {
        use crate::engine::{BlockInput, Budget, DocInput};
        use clairmap_contracts::ir::{BlockKind, Locator, TextOrigin};

        let mut text = String::from(
            "format_version = 1\nid = \"example.tenk\"\nname = \"tenk\"\nversion = \"1.0.0\"\nkind = \"keywords\"\nproduces = \"account\"\ncase_insensitive = true\nwhole_word = true\n",
        );
        for index in 0..10_000u32 {
            text.push_str(&format!("[[entries]]\nkey = \"svc-{index:05}-acct\"\n"));
        }
        let started = std::time::Instant::now();
        let dictionary =
            crate::dict::parse_dictionary(&text, &DictLimits::USER).expect("1 万词的词典能加载");
        assert_eq!(dictionary.entries.len(), 10_000);
        let (ruleset, report) = crate::engine::compile(crate::engine::RulesetInput {
            packs: vec![(
                crate::engine::test_support::pack(
                    "format_version = 1\nid = \"example.empty\"\nname = \"empty\"\nversion = \"1.0.0\"\nrules = []\n",
                ),
                crate::pack::PackOrigin::Imported { signed: true },
            )],
            disabled: &Default::default(),
            dictionaries: vec![dictionary],
            registry: None,
            vocabulary: &vocabulary(),
            limits_user: crate::pack::LoadLimits::USER,
        });
        let compile_time = started.elapsed();
        assert!(
            report.errors.is_empty() && report.warnings.is_empty(),
            "{report:?}"
        );
        let mut session = ruleset.begin(
            DocInput {
                document_id: "doc_test".into(),
            },
            Budget {
                deadline: None,
                max_mentions: 100,
            },
        );
        session
            .feed(&BlockInput {
                seq: 0,
                block_id: "blk_0",
                parent_seq: None,
                kind: &BlockKind::Paragraph,
                text: "run as svc-00042-acct then svc-09999-acct, not svc-00042-acctx",
                locator: &Locator::default(),
                hidden: None,
                origin: TextOrigin::Native,
                confidence: None,
            })
            .expect("喂块");
        let extraction = session.finish().expect("结束");
        assert_eq!(extraction.mentions.len(), 2);
        assert!(
            extraction
                .mentions
                .iter()
                .all(|mention| mention.rule == "dict/example.tenk")
        );
        assert!(
            compile_time < std::time::Duration::from_secs(30),
            "1 万词的编译耗时 {compile_time:?}"
        );
        println!("1 万词的关键词词典：加载并编译 {compile_time:?}");
    }

    /// 注册表的标识格式：`app_id` / `access_key` 的匹配键给平台代码与标识种类（规范值带命名空间前缀时按冒号后面的查）。
    #[test]
    fn ext_013_match_keys_platform_identifiers() {
        let (dicts, issues) = registry(
            r#"
format_version = 1
version = "1.0.0"
[[platforms]]
code = "example"
name_zh = "示例平台"
owned_domains = ["example.com"]
fictional_hosts = ["app.example"]
host_labels = ["exampleapp"]
[[platforms.identifiers]]
id_kind = "appid"
pattern = "^wx[0-9a-f]{16}$"
case = "lower"
produces = "app_id"
namespace = "wechat"
"#,
        );
        assert!(
            issues.errors.is_empty() && issues.warnings.is_empty(),
            "{issues:?}"
        );
        assert_eq!(
            keys(EntityType::AppId, "wx0123456789abcdef", &dicts),
            vec![
                (kind::ID_KIND, "appid".into()),
                (kind::PLATFORM, "example".into())
            ]
        );
        assert_eq!(
            keys(EntityType::AppId, "wechat:wx0123456789abcdef", &dicts),
            vec![
                (kind::ID_KIND, "appid".into()),
                (kind::PLATFORM, "example".into())
            ],
            "带命名空间前缀的规范值"
        );
        assert!(
            keys(EntityType::AppId, "wx0123456789abcde", &dicts).is_empty(),
            "格式不对"
        );
        assert!(
            keys(EntityType::AccessKey, "wx0123456789abcdef", &dicts).is_empty(),
            "类型不对"
        );
        assert_eq!(dicts.ids().count(), 0);
        assert_eq!(
            dicts
                .registry()
                .platform("example")
                .map(|platform| platform.name_zh.as_str()),
            Some("示例平台")
        );
    }

    /// 属性取值拼错在加载时只告警（词条上的 `credential_kind`、注册表里的 `id_kind`），词条照常进索引；
    /// 告警只有代码与位置，不带词条内容。
    #[test]
    fn ext_013_credential_kind_typo_warns_on_load() {
        let vocab = Vocab::from_contract(&vocabulary());
        let dictionary = dictionary(
            "format_version = 1\nid = \"example.weak\"\nname = \"w\"\nversion = \"1.0.0\"\nkind = \"weak_password\"\n[[entries]]\nkey = \"Fictional-Pw-1\"\nattributes = [{ name = \"credential_kind\", value = \"passwordd\" }]\n[[entries]]\nkey = \"Fictional-Pw-2\"\nattributes = [{ name = \"credental_kind\", value = \"password\" }]\n[[entries]]\nkey = \"Fictional-Pw-3\"\nattributes = [{ name = \"credential_kind\", value = \"password\" }]\n[[entries]]\nkey = \"Fictional-Pw-4\"\n[[entries]]\nkey = \"Fictional-Pw-4\"\n",
        );
        let (bad, issues) = check_dictionary(&dictionary, &vocab, &DictLimits::USER);
        assert!(bad.is_empty(), "只告警不拒绝：{bad:?}");
        let described: Vec<(PackIssueCode, String)> = issues
            .warnings
            .iter()
            .map(|issue| (issue.code, issue.field.clone().unwrap_or_default()))
            .collect();
        assert_eq!(
            described,
            vec![
                (
                    PackIssueCode::UnknownAttributeValue,
                    "entries[0].attributes[0].value".into()
                ),
                (
                    PackIssueCode::UnknownAttribute,
                    "entries[1].attributes[0].name".into()
                ),
                (PackIssueCode::DuplicateRule, "entries[4].key".into()),
            ]
        );
        assert!(issues.errors.is_empty());
        for issue in &issues.warnings {
            let text = format!("{issue:?}");
            assert!(
                !text.contains("Fictional-Pw") && !text.contains("passwordd"),
                "告警不带词条内容：{text}"
            );
        }
        // 索引照常建起来：有告警的词条也能查到档位（只告警不拒绝）。
        let selected = [(dictionary.id.clone(), dictionary.clone())]
            .into_iter()
            .collect();
        let (dicts, build_issues) = build(&selected, None, &vocab, &crate::pack::LoadLimits::USER);
        assert!(build_issues.errors.is_empty());
        assert_eq!(build_issues.warnings.len(), 3);
        assert_eq!(
            dicts.weak_password_tier("Fictional-Pw-1").as_deref(),
            Some("weak")
        );
        assert_eq!(
            dicts.weak_password_tier("Fictional-Pw-4").as_deref(),
            Some("weak")
        );

        // 注册表里的 id_kind 拼错、namespace 不在冻结表里：只告警，标识照常能匹配。
        let (dicts, issues) = registry(
            r#"
format_version = 1
version = "1.0.0"
[[platforms]]
code = "example"
name_zh = "示例平台"
owned_domains = ["example.com"]
fictional_hosts = ["app.example"]
host_labels = []
[[platforms.identifiers]]
id_kind = "acces_key_id"
pattern = "^ZZ[0-9A-Z]{16}$"
case = "upper"
produces = "access_key"
namespace = "example-cloud"
"#,
        );
        assert!(issues.errors.is_empty(), "{:?}", issues.errors);
        assert_eq!(
            keys(EntityType::AccessKey, "ZZABCDEFGHIJKLMNOP", &dicts),
            vec![
                (kind::ID_KIND, "acces_key_id".into()),
                (kind::PLATFORM, "example".into())
            ]
        );
        assert_eq!(
            issues.warnings.len(),
            2,
            "id_kind 与 namespace 各一条告警：{:?}",
            issues.warnings
        );
        assert!(
            issues
                .warnings
                .iter()
                .any(|issue| issue.code == PackIssueCode::UnknownAttributeValue
                    && issue.field.as_deref() == Some("platforms[0].identifiers[0].id_kind"))
        );
    }

    /// 换词典前后同一文档的提及 ID 与规范值不变（D97 第 4 点）：词典只改属性与匹配键。
    #[test]
    fn ext_013_dictionary_update_keeps_mention_and_entity_ids() {
        use crate::engine::{BlockInput, Budget, DocInput};
        use clairmap_contracts::ir::{BlockKind, Locator, TextOrigin};

        let pack = crate::engine::test_support::pack(
            r#"
format_version = 1
id = "example.shop"
name = "shop"
version = "1.0.0"
[[rules]]
id = "domains"
name = "domains"
category = "network"
severity = "info"
produces = "domain"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)(?:[0-9a-z-]+[.])*(?:cdn[.]example|example[.]com)(?-u:\\b)"
[[rules.examples.positive]]
text = "see www.example.com"
expect = "www.example.com"
[[rules.examples.negative]]
text = "nothing here"
"#,
        );
        let dictionary = |id: &str, version: &str, kind: &str, entries: &str| {
            dictionary(&format!(
                "format_version = 1\nid = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\nkind = \"{kind}\"\ncase_insensitive = true\n{entries}"
            ))
        };
        let owned_v1 = dictionary(
            "example.owned",
            "1.0.0",
            "platform_owned",
            "[[entries]]\nkey = \"other.example\"\nvalue = \"other\"\n",
        );
        let owned_v2 = dictionary(
            "example.owned",
            "2.0.0",
            "platform_owned",
            "[[entries]]\nkey = \"cdn.example\"\nvalue = \"example_cdn\"\n",
        );
        let suffix_v1 = dictionary(
            "example.suffix",
            "1.0.0",
            "public_suffix",
            "[[entries]]\nkey = \"com\"\n",
        );
        let suffix_v2 = dictionary(
            "example.suffix",
            "1.1.0",
            "public_suffix",
            "[[entries]]\nkey = \"com\"\n[[entries]]\nkey = \"example.com\"\n",
        );
        let extract = |dictionaries: Vec<Dictionary>| {
            let (ruleset, report) = crate::engine::compile(crate::engine::RulesetInput {
                packs: vec![(
                    pack.clone(),
                    crate::pack::PackOrigin::Imported { signed: true },
                )],
                disabled: &Default::default(),
                dictionaries,
                registry: None,
                vocabulary: &vocabulary(),
                limits_user: crate::pack::LoadLimits::USER,
            });
            assert!(
                report.errors.is_empty() && report.warnings.is_empty(),
                "{report:?}"
            );
            let mut session = ruleset.begin(
                DocInput {
                    document_id: "doc_test".into(),
                },
                Budget {
                    deadline: None,
                    max_mentions: 100,
                },
            );
            session
                .feed(&BlockInput {
                    seq: 0,
                    block_id: "blk_0",
                    parent_seq: None,
                    kind: &BlockKind::Paragraph,
                    text: "www.example.com and img.cdn.example",
                    locator: &Locator::default(),
                    hidden: None,
                    origin: TextOrigin::Native,
                    confidence: None,
                })
                .expect("喂块");
            let extraction = session.finish().expect("结束");
            (ruleset, extraction)
        };
        let (before, first) = extract(vec![owned_v1, suffix_v1]);
        let (after, second) = extract(vec![owned_v2, suffix_v2]);
        assert_eq!(first.mentions.len(), 2);
        let shape = |extraction: &crate::engine::Extraction| {
            extraction
                .mentions
                .iter()
                .map(|mention| {
                    (
                        mention.id.clone(),
                        mention.normalized.clone(),
                        mention.raw.clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(shape(&first), shape(&second), "提及 ID、规范值与原文不变");
        let before_cdn = first
            .mentions
            .iter()
            .find(|mention| mention.raw == "img.cdn.example")
            .expect("cdn 提及");
        let after_cdn = second
            .mentions
            .iter()
            .find(|mention| mention.raw == "img.cdn.example")
            .expect("cdn 提及");
        assert!(
            before_cdn
                .attributes
                .iter()
                .all(|a| !matches!(a.name.as_str(), "scope" | "platform")),
            "换词典前没有平台属性"
        );
        let scope = after_cdn
            .attributes
            .iter()
            .find(|attribute| attribute.name == "scope")
            .expect("换词典后带 scope");
        assert_eq!(scope.value, "platform_owned");
        assert!(
            after_cdn
                .attributes
                .iter()
                .any(|attribute| attribute.name == "platform" && attribute.value == "example_cdn")
        );
        // 规则集指纹随词典变；匹配键随词典变，规范值不变。
        assert_ne!(before.fingerprint(), after.fingerprint());
        let keys_of = |ruleset: &crate::engine::Ruleset,
                       mention: &crate::engine::CandidateMention| {
            let normalized = mention.normalized.as_deref().unwrap_or(&mention.raw);
            match_keys(mention.entity_type, normalized, ruleset.dictionaries())
        };
        let key_list = |ruleset: &crate::engine::Ruleset,
                        mention: &crate::engine::CandidateMention| {
            keys_of(ruleset, mention)
                .into_iter()
                .map(|key| (key.kind, key.value))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            key_list(&before, before_cdn),
            vec![(kind::REGISTRABLE_DOMAIN, "cdn.example".to_string())],
            "换词典前：没有平台属性，可注册域名是 cdn.example"
        );
        assert_eq!(
            key_list(&after, after_cdn),
            vec![
                (kind::PLATFORM_DOMAIN, "example_cdn".to_string()),
                (kind::REGISTRABLE_DOMAIN, "cdn.example".to_string())
            ],
            "换词典后：平台自有域名给了平台代码；可注册域名不变（example.com 整体成了公共后缀，上面的一级仍是 cdn.example）"
        );
        let host = "www.example.com";
        let before_host = first
            .mentions
            .iter()
            .find(|mention| mention.raw == host)
            .expect("主机提及");
        let after_host = second
            .mentions
            .iter()
            .find(|mention| mention.raw == host)
            .expect("主机提及");
        assert_eq!(
            key_list(&before, before_host),
            vec![(kind::REGISTRABLE_DOMAIN, "example.com".to_string())]
        );
        assert_eq!(
            key_list(&after, after_host),
            vec![(kind::REGISTRABLE_DOMAIN, "www.example.com".to_string())],
            "example.com 自己成了公共后缀"
        );
        assert_eq!(after_host.id, before_host.id);
        assert!(
            after_host
                .attributes
                .iter()
                .all(|a| !matches!(a.name.as_str(), "scope" | "platform")),
            "这个主机不在平台自有域名表里"
        );
    }
}
