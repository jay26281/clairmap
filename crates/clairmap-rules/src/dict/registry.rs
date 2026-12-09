//! 平台注册表的编译与查询（ADR-0039 D97 第 1 点；EXT-013）。
//!
//! 注册表随程序内嵌（`data/registry.toml`），每次编译规则集时编一遍：每个平台的标识格式（Rust `regex`，对原文整串匹配）
//! 编译成正则，自有域名、主机标签词、虚构主机建成查找表。有问题的标识跳过那一条，问题记进报告：
//!
//! - 错误：格式版本不对、平台代码的形态不对或重复、标识的 `produces` 不是 `access_key` / `app_id`、
//!   正则编不出来或超限（`regex_invalid` / `regex_too_big` / `pattern_too_long`）、自有域名不像域名；
//! - 告警：`id_kind` 不在该类型的词表里、`namespace` 不在冻结的命名空间前缀表里（`app_id` 查 `APP_ID_NAMESPACES`，
//!   `access_key` 查云 provider 表 `CLOUD_PROVIDERS`；裁决 V9：规范值里的命名空间由规则的静态属性给出，注册表里的
//!   只是元数据）。
//!
//! 引擎只在收尾草稿时读注册表，给 `access_key` / `app_id` 补 `provider` / `id_kind` / `platform`，给平台自有域名下的
//! 主机类提及标 `scope = platform_owned`；**规范值与提及 ID 不读注册表**（D97 第 4 点）。`CaseRule` 因此只是元数据：
//! 匹配按正则本身的大小写写法进行，不改规范值的大小写。

use std::collections::{BTreeMap, BTreeSet, HashSet};

use clairmap_contracts::dictionary::{CaseRule, PLATFORM_REGISTRY_VERSION, PlatformRegistry};
use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rule_cmd::{PackIssue, PackIssueCode};
use regex::Regex;

use super::suffix::normalize_host;
use crate::canon::frozen::{APP_ID_NAMESPACES, CLOUD_PROVIDERS};
use crate::pack::LoadLimits;
use crate::vocab::Vocab;

/// 平台代码的最大长度。
const CODE_MAX_CHARS: usize = 32;

/// 编译好的一个标识格式。
#[derive(Clone)]
pub struct Identifier {
    /// 标识种类（进属性 `id_kind`）。
    pub id_kind: String,
    /// 大小写规则（元数据，不改规范值）。
    pub case: CaseRule,
    /// 归属的实体类型（`access_key` 或 `app_id`）。
    pub produces: EntityType,
    /// 是否可作秘密（遮挡模式下整值遮挡）。
    pub secret: bool,
    /// 命名空间代码（元数据）。
    pub namespace: Option<String>,
    /// 平台代码。
    pub platform: String,
    regex: Regex,
}

impl Identifier {
    /// 原文是否整串符合这个格式。
    pub fn matches(&self, value: &str) -> bool {
        self.regex.is_match(value)
    }
}

/// 编译好的一个平台。
#[derive(Clone)]
pub struct PlatformEntry {
    /// 平台代码（小写）。
    pub code: String,
    /// 中文名。
    pub name_zh: String,
    /// 标识格式，按注册表里的顺序（编不出来的没有）。
    pub identifiers: Vec<Identifier>,
    /// 自有域名（归一后的小写域名）。
    pub owned_domains: Vec<String>,
    /// 主机标签词（小写）。
    pub host_labels: Vec<String>,
    /// 虚构主机（归一后的小写主机名）。
    pub fictional_hosts: Vec<String>,
}

/// 编译好的注册表。
#[derive(Clone, Default)]
pub struct Registry {
    version: String,
    /// 平台，按代码排序。
    platforms: Vec<PlatformEntry>,
    /// 自有域名 → 平台下标（查主机时取最长后缀；同一个域名登记在多个平台下时取代码小的）。
    owned: BTreeMap<String, usize>,
    /// 主机标签词 → 平台下标（同一个标签词出现在多个平台里时取代码小的）。
    labels: BTreeMap<String, usize>,
    /// 虚构主机。
    fictional: BTreeSet<String>,
}

/// 注册表编译时的问题。
#[derive(Debug, Default)]
pub(crate) struct RegistryIssues {
    pub(crate) errors: Vec<PackIssue>,
    pub(crate) warnings: Vec<PackIssue>,
}

impl RegistryIssues {
    fn error(&mut self, code: PackIssueCode, field: String) {
        self.errors.push(PackIssue {
            code,
            rule: None,
            field: Some(field),
            line: None,
        });
    }

    fn warn(&mut self, code: PackIssueCode, field: String) {
        self.warnings.push(PackIssue {
            code,
            rule: None,
            field: Some(field),
            line: None,
        });
    }
}

/// 编译注册表。`registry` 为空（没有注册表）时得到空表。
pub(crate) fn compile_registry(
    registry: Option<&PlatformRegistry>,
    vocab: &Vocab,
    limits: &LoadLimits,
) -> (Registry, RegistryIssues) {
    let mut issues = RegistryIssues::default();
    let Some(registry) = registry else {
        return (Registry::default(), issues);
    };
    if registry.format_version != PLATFORM_REGISTRY_VERSION {
        issues.error(PackIssueCode::Schema, "format_version".to_string());
        return (Registry::default(), issues);
    }
    let mut platforms: Vec<PlatformEntry> = Vec::new();
    let mut codes: HashSet<&str> = HashSet::new();
    for (index, platform) in registry.platforms.iter().enumerate() {
        if !is_code(&platform.code) {
            issues.error(PackIssueCode::Schema, format!("platforms[{index}].code"));
            continue;
        }
        if !codes.insert(platform.code.as_str()) {
            issues.error(
                PackIssueCode::DuplicateRule,
                format!("platforms[{index}].code"),
            );
            continue;
        }
        let mut identifiers = Vec::new();
        for (at, identifier) in platform.identifiers.iter().enumerate() {
            let field = format!("platforms[{index}].identifiers[{at}]");
            if identifier.id_kind.trim().is_empty() {
                issues.error(PackIssueCode::Schema, format!("{field}.id_kind"));
                continue;
            }
            if !matches!(
                identifier.produces,
                EntityType::AccessKey | EntityType::AppId
            ) {
                issues.error(PackIssueCode::Schema, format!("{field}.produces"));
                continue;
            }
            if identifier.pattern.len() > limits.max_pattern_bytes {
                issues.error(PackIssueCode::PatternTooLong, format!("{field}.pattern"));
                continue;
            }
            // 对原文整串匹配：作者写了 `^` / `$` 也无妨。
            let pattern = format!(r"\A(?:{})\z", identifier.pattern);
            let regex = match regex::RegexBuilder::new(&pattern)
                .size_limit(limits.regex_size_limit)
                .dfa_size_limit(limits.dfa_size_limit)
                .nest_limit(limits.nest_limit)
                .build()
            {
                Ok(regex) => regex,
                Err(regex::Error::CompiledTooBig(_)) => {
                    issues.error(PackIssueCode::RegexTooBig, format!("{field}.pattern"));
                    continue;
                }
                Err(_) => {
                    issues.error(PackIssueCode::RegexInvalid, format!("{field}.pattern"));
                    continue;
                }
            };
            // 只告警：id_kind 不在该类型的词表里（引擎会把它写进属性）、namespace 不在冻结表里
            // （app_id 查 APP_ID_NAMESPACES，access_key 查云 provider 表 CLOUD_PROVIDERS）。
            if let Some(code) =
                vocab.check_attribute(Some(identifier.produces), "id_kind", &identifier.id_kind)
            {
                issues.warn(code, format!("{field}.id_kind"));
            }
            if let Some(namespace) = &identifier.namespace {
                let known = match identifier.produces {
                    EntityType::AppId => APP_ID_NAMESPACES.contains(&namespace.as_str()),
                    EntityType::AccessKey => CLOUD_PROVIDERS.contains(&namespace.as_str()),
                    _ => false,
                };
                if !known {
                    issues.warn(
                        PackIssueCode::UnknownAttributeValue,
                        format!("{field}.namespace"),
                    );
                }
            }
            identifiers.push(Identifier {
                id_kind: identifier.id_kind.clone(),
                case: identifier.case,
                produces: identifier.produces,
                secret: identifier.secret,
                namespace: identifier.namespace.clone(),
                platform: platform.code.clone(),
                regex,
            });
        }
        let owned_domains = host_list(
            &platform.owned_domains,
            index,
            "owned_domains",
            true,
            &mut issues,
        );
        let fictional_hosts = host_list(
            &platform.fictional_hosts,
            index,
            "fictional_hosts",
            false,
            &mut issues,
        );
        let mut host_labels = Vec::new();
        for (at, label) in platform.host_labels.iter().enumerate() {
            let label = label.trim().to_ascii_lowercase();
            if label.is_empty()
                || label.len() > 63
                || !label
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            {
                issues.error(
                    PackIssueCode::Schema,
                    format!("platforms[{index}].host_labels[{at}]"),
                );
            } else {
                host_labels.push(label);
            }
        }
        platforms.push(PlatformEntry {
            code: platform.code.clone(),
            name_zh: platform.name_zh.clone(),
            identifiers,
            owned_domains,
            host_labels,
            fictional_hosts,
        });
    }
    platforms.sort_by(|a, b| a.code.cmp(&b.code));
    let mut compiled = Registry {
        version: registry.version.clone(),
        platforms,
        owned: BTreeMap::new(),
        labels: BTreeMap::new(),
        fictional: BTreeSet::new(),
    };
    for (position, platform) in compiled.platforms.iter().enumerate() {
        for domain in &platform.owned_domains {
            compiled.owned.entry(domain.clone()).or_insert(position);
        }
        for label in &platform.host_labels {
            compiled.labels.entry(label.clone()).or_insert(position);
        }
        compiled
            .fictional
            .extend(platform.fictional_hosts.iter().cloned());
    }
    (compiled, issues)
}

/// 一组主机名（自有域名、虚构主机）：归一后放进来；不像主机名的条目记错误、跳过。
fn host_list(
    hosts: &[String],
    index: usize,
    name: &str,
    need_domain: bool,
    issues: &mut RegistryIssues,
) -> Vec<String> {
    let mut out = Vec::new();
    for (at, host) in hosts.iter().enumerate() {
        match normalize_host(host) {
            Some(host) if !need_domain || host.contains('.') => out.push(host),
            _ => issues.error(
                PackIssueCode::Schema,
                format!("platforms[{index}].{name}[{at}]"),
            ),
        }
    }
    out
}

fn is_code(code: &str) -> bool {
    (2..=CODE_MAX_CHARS).contains(&code.len())
        && code
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase())
        && code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

impl Registry {
    /// 注册表的版本。
    pub fn version(&self) -> &str {
        &self.version
    }

    /// 平台，按代码排序。
    pub fn platforms(&self) -> &[PlatformEntry] {
        &self.platforms
    }

    /// 按代码取平台。
    pub fn platform(&self, code: &str) -> Option<&PlatformEntry> {
        self.platforms.iter().find(|platform| platform.code == code)
    }

    /// 原文对上注册表里哪个标识格式（按 `produces` 过滤；多个命中时取平台代码小的）。
    pub fn identify(&self, entity_type: EntityType, value: &str) -> Option<&Identifier> {
        self.platforms
            .iter()
            .flat_map(|platform| platform.identifiers.iter())
            .find(|identifier| identifier.produces == entity_type && identifier.matches(value))
    }

    /// 原文对上注册表里任何平台的任何标识格式（`validate::check` 的 `platform_id` 可以按它收紧）。
    pub fn is_platform_id(&self, value: &str) -> bool {
        self.platforms
            .iter()
            .flat_map(|platform| platform.identifiers.iter())
            .any(|identifier| identifier.matches(value))
    }

    /// 主机落在哪个平台的自有域名下：取最长的域名后缀；返回（平台代码，域名）。不是域名形态时为 `None`。
    pub fn owned_domain(&self, host: &str) -> Option<(&str, &str)> {
        let host = normalize_host(host)?;
        self.owned_of(&host)
    }

    fn owned_of(&self, host: &str) -> Option<(&str, &str)> {
        let labels: Vec<&str> = host.split('.').collect();
        for start in 0..labels.len() {
            let suffix = labels[start..].join(".");
            if let Some(&position) = self.owned.get(&suffix) {
                let platform = &self.platforms[position];
                return Some((
                    platform.code.as_str(),
                    platform
                        .owned_domains
                        .iter()
                        .find(|domain| **domain == suffix)
                        .map(String::as_str)
                        .unwrap_or_default(),
                ));
            }
        }
        None
    }

    /// 主机属于哪个平台：自有域名优先，其次主机的某个标签等于平台的主机标签词（同一标签词在多个平台里时取代码小的）。返回平台代码。
    pub fn platform_of_host(&self, host: &str) -> Option<&str> {
        let host = normalize_host(host)?;
        if let Some((code, _)) = self.owned_of(&host) {
            return Some(code);
        }
        host.split('.')
            .filter_map(|label| self.labels.get(label))
            .map(|&position| self.platforms[position].code.as_str())
            .min()
    }

    /// 主机是否是注册表登记的虚构主机（测试数据与文档里的示例主机）。
    pub fn is_fictional_host(&self, host: &str) -> bool {
        normalize_host(host).is_some_and(|host| self.fictional.contains(&host))
    }

    /// 引擎在收尾草稿时用（D97 第 1、4 点）：`access_key` / `app_id` 的原文对上标识格式时给出要补的属性
    /// （`access_key`：`provider`、`id_kind`；`app_id`：`platform`、`id_kind`）；其他类型或对不上时为空。
    /// 只加属性：规范值与提及 ID 不读注册表。
    pub(crate) fn attributes_for(
        &self,
        entity_type: EntityType,
        raw: &str,
    ) -> Vec<(&'static str, String)> {
        if !matches!(entity_type, EntityType::AccessKey | EntityType::AppId) {
            return Vec::new();
        }
        let Some(identifier) = self.identify(entity_type, raw) else {
            return Vec::new();
        };
        match entity_type {
            EntityType::AccessKey => vec![
                ("provider", identifier.platform.clone()),
                ("id_kind", identifier.id_kind.clone()),
            ],
            _ => vec![
                ("platform", identifier.platform.clone()),
                ("id_kind", identifier.id_kind.clone()),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(text: &str) -> (Registry, RegistryIssues) {
        let parsed: PlatformRegistry = toml::from_str(text).expect("注册表可以解析");
        compile_registry(Some(&parsed), &empty_vocab(), &LoadLimits::BUILTIN)
    }

    /// 空词表：没有任何属性，一律不告警。
    fn empty_vocab() -> Vocab {
        Vocab::from_contract(
            &toml::from_str("format_version = 1\nversion = \"0.0.0\"\n").expect("空词表"),
        )
    }

    fn codes(errors: &[PackIssue]) -> Vec<PackIssueCode> {
        errors.iter().map(|issue| issue.code).collect()
    }

    const SAMPLE: &str = r#"
format_version = 1
version = "1.0.0"
[[platforms]]
code = "wechat"
name_zh = "微信"
host_labels = ["weixin", "wx"]
owned_domains = ["weixin.qq.com", "wechat.com"]
fictional_hosts = ["wechat.example"]
[[platforms.identifiers]]
id_kind = "appid"
pattern = "^wx[0-9a-f]{16}$"
case = "lower"
produces = "app_id"
[[platforms.identifiers]]
id_kind = "original_id"
pattern = "^gh_[0-9A-Za-z]{12}$"
case = "sensitive"
produces = "app_id"
namespace = "wechat"
[[platforms]]
code = "aws"
name_zh = "AWS"
[[platforms.identifiers]]
id_kind = "access_key_id"
pattern = "^(AKIA|ASIA)[0-9A-Z]{16}$"
case = "upper"
produces = "access_key"
"#;

    #[test]
    fn ext_013_registry_compiles_identifiers_and_hosts() {
        let (registry, issues) = compile(SAMPLE);
        assert!(issues.errors.is_empty(), "{:?}", issues.errors);
        let wechat = registry.platform("wechat").expect("微信");
        assert_eq!(wechat.identifiers.len(), 2);
        let found = registry
            .identify(EntityType::AppId, "wx0123456789abcdef")
            .expect("对上微信 AppID");
        assert_eq!(
            (found.platform.as_str(), found.id_kind.as_str()),
            ("wechat", "appid")
        );
        assert!(found.namespace.is_none(), "AppID 的格式没有 namespace");
        let found = registry
            .identify(EntityType::AppId, "gh_0123456789ab")
            .expect("对上原始 ID");
        assert_eq!(found.id_kind, "original_id");
        assert!(
            registry
                .identify(EntityType::AppId, "wx0123456789ABCDEF")
                .is_none(),
            "大小写按正则本身"
        );
        assert!(
            registry
                .identify(EntityType::AccessKey, "wx0123456789abcdef")
                .is_none(),
            "按类型过滤"
        );
        assert!(
            registry
                .identify(EntityType::AppId, "xwx0123456789abcdef")
                .is_none(),
            "整串匹配"
        );
        let found = registry
            .identify(EntityType::AccessKey, "AKIAIOSFODNN7EXAMPLE")
            .expect("AWS 示例密钥对上格式");
        assert_eq!(
            (found.platform.as_str(), found.id_kind.as_str()),
            ("aws", "access_key_id")
        );
        assert!(registry.is_platform_id("ASIAIOSFODNN7EXAMPLE"));
        assert!(!registry.is_platform_id("not-a-platform-id"));
        // 自有域名取最长后缀。
        assert_eq!(
            registry.owned_domain("api.weixin.qq.com"),
            Some(("wechat", "weixin.qq.com"))
        );
        assert_eq!(
            registry.owned_domain("pay.wechat.com"),
            Some(("wechat", "wechat.com"))
        );
        assert_eq!(
            registry.owned_domain("qq.com"),
            None,
            "只有整个域名落在自有域名下才算"
        );
        assert_eq!(
            registry.platform_of_host("weixin.example-cdn.com"),
            Some("wechat"),
            "主机标签词"
        );
        assert!(registry.is_fictional_host("wechat.example"));
        assert!(!registry.is_fictional_host("weixin.qq.com"));
        // 引擎用的属性。
        let attributes = registry.attributes_for(EntityType::AccessKey, "AKIAIOSFODNN7EXAMPLE");
        assert_eq!(
            attributes
                .iter()
                .map(|(name, value)| (*name, value.as_str()))
                .collect::<Vec<_>>(),
            [("provider", "aws"), ("id_kind", "access_key_id")]
        );
        let attributes = registry.attributes_for(EntityType::AppId, "wx0123456789abcdef");
        assert_eq!(attributes[0].0, "platform");
        assert!(
            registry
                .attributes_for(EntityType::Domain, "AKIAIOSFODNN7EXAMPLE")
                .is_empty()
        );
        assert!(
            registry
                .attributes_for(EntityType::AppId, "其他")
                .is_empty()
        );
    }

    /// 正则编不出来是错误、那条标识不进注册表；其余平台与标识照常；`produces` 不是 access_key / app_id 是错误。
    // REQ: EXT-013
    #[test]
    fn ext_013_registry_pattern_must_compile() {
        let (registry, issues) = compile(
            r#"
format_version = 1
version = "1.0.0"
[[platforms]]
code = "feishu"
name_zh = "飞书"
[[platforms.identifiers]]
id_kind = "client_id"
pattern = "^cli_[a-z0-9]{16}$"
case = "lower"
produces = "app_id"
[[platforms.identifiers]]
id_kind = "app_secret"
pattern = "(?<"
case = "sensitive"
produces = "app_id"
[[platforms.identifiers]]
id_kind = "x"
pattern = "^x$"
case = "sensitive"
produces = "credential"
"#,
        );
        assert_eq!(
            codes(&issues.errors),
            [PackIssueCode::RegexInvalid, PackIssueCode::Schema]
        );
        assert_eq!(
            issues.errors[0].field.as_deref(),
            Some("platforms[0].identifiers[1].pattern")
        );
        assert_eq!(
            issues.errors[1].field.as_deref(),
            Some("platforms[0].identifiers[2].produces")
        );
        let feishu = registry.platform("feishu").expect("平台本身保留");
        assert_eq!(feishu.identifiers.len(), 1, "编不出来的标识被跳过");
        assert!(
            registry
                .identify(EntityType::AppId, "cli_0123456789abcdef")
                .is_some()
        );
        assert!(issues.warnings.is_empty(), "空词表不告警");
    }

    /// 平台代码的形态、重复、格式版本、自有域名与命名空间。
    #[test]
    fn ext_013_registry_rejects_bad_codes_domains_and_versions() {
        let (registry, issues) = compile(
            r#"
format_version = 1
version = "1.0.0"
[[platforms]]
code = "WeChat"
name_zh = "微信"
[[platforms]]
code = "qq"
name_zh = "QQ"
owned_domains = ["not a domain", "qq.com"]
[[platforms.identifiers]]
id_kind = "appid"
pattern = "^10[0-9]{8}$"
case = "sensitive"
produces = "app_id"
namespace = "qq-zone"
[[platforms]]
code = "qq"
name_zh = "重复"
"#,
        );
        assert_eq!(
            codes(&issues.errors),
            [
                PackIssueCode::Schema,
                PackIssueCode::Schema,
                PackIssueCode::DuplicateRule
            ]
        );
        assert_eq!(registry.platforms().len(), 1, "形态不对的平台被跳过");
        let qq = registry.platform("qq").expect("QQ");
        assert_eq!(qq.owned_domains, ["qq.com"], "不像域名的条目被跳过");
        assert_eq!(
            qq.identifiers[0].namespace.as_deref(),
            Some("qq-zone"),
            "命名空间只告警、不拒绝"
        );
        assert_eq!(
            codes(&issues.warnings),
            [PackIssueCode::UnknownAttributeValue]
        );

        let (registry, issues) = compile("format_version = 2\nversion = \"1.0.0\"\n");
        assert_eq!(codes(&issues.errors), [PackIssueCode::Schema]);
        assert!(registry.platforms().is_empty());
        let (registry, issues) = compile_registry(None, &empty_vocab(), &LoadLimits::BUILTIN);
        assert!(
            issues.errors.is_empty() && registry.platforms().is_empty(),
            "没有注册表"
        );
    }

    /// 内置注册表：零错误、零告警（每个标识的 `id_kind` 在词表里、`namespace` 在冻结表里），每个平台都有标识或域名。
    #[test]
    fn ext_005_builtin_registry_loads_without_issues() {
        let parsed: PlatformRegistry =
            toml::from_str(crate::builtin::registry()).expect("内置注册表可以解析");
        let vocab = Vocab::from_contract(
            &toml::from_str(crate::builtin::vocabulary()).expect("内置词表可以解析"),
        );
        let (registry, issues) = compile_registry(Some(&parsed), &vocab, &LoadLimits::BUILTIN);
        assert!(issues.errors.is_empty(), "{:?}", issues.errors);
        assert!(issues.warnings.is_empty(), "{:?}", issues.warnings);
        assert!(
            registry.platforms().len() >= 10,
            "内置注册表的平台数：{}",
            registry.platforms().len()
        );
        for platform in registry.platforms() {
            assert!(!platform.name_zh.is_empty(), "{} 没有中文名", platform.code);
            for identifier in &platform.identifiers {
                assert_eq!(
                    vocab.check_attribute(
                        Some(identifier.produces),
                        "id_kind",
                        &identifier.id_kind
                    ),
                    None,
                    "{}.{} 的 id_kind 不在词表里",
                    platform.code,
                    identifier.id_kind
                );
                if let Some(namespace) = &identifier.namespace {
                    let known = match identifier.produces {
                        EntityType::AppId => APP_ID_NAMESPACES.contains(&namespace.as_str()),
                        EntityType::AccessKey => CLOUD_PROVIDERS.contains(&namespace.as_str()),
                        _ => false,
                    };
                    assert!(
                        known,
                        "{}.{} 的命名空间 {namespace} 不在冻结表里",
                        platform.code, identifier.id_kind
                    );
                }
            }
        }
    }
}
