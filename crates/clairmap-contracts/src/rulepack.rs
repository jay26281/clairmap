//! 规则包（EXT-005，见 docs/specs/rule-pack.md）。规则包用 TOML 编写，解析后按本结构校验。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::{Severity, Signature};
use crate::ontology::EntityType;

/// 规则包格式版本。
pub const RULE_PACK_VERSION: u32 = 1;

/// 规则包。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RulePack {
    /// 规则包格式版本，当前为 1。
    pub format_version: u32,
    /// 反向域名形式的唯一 ID。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 规则包版本（语义化版本）。
    pub version: String,
    /// 说明。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// 规则；规则 ID 在包内唯一。
    pub rules: Vec<Rule>,
    /// 示例值与文档保留段：登记官方示例值（AWS 官方示例密钥、卡组织公开测试卡号等单个值）
    /// 与标准文档保留段（RFC 5737 文档地址段、`*.example` 保留域名等）。规范值命中时给提及打
    /// `example` 标签并降低置信度，不丢弃（EXT-008）；校验器不因此放宽，测试数据与真实资料
    /// 走同一条校验路径（ontology.md 2.5，ADR-0031）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub example_ranges: Vec<ExampleRange>,
    /// 官方规则包的签名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<Signature>,
}

/// 规则。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// 规则 ID，全局引用写作 `<包 ID>/<规则 ID>`。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 类别。
    pub category: RuleCategory,
    /// 严重度。
    pub severity: Severity,
    /// 产出的实体类型；分类规则可不填。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub produces: Option<EntityType>,
    /// 命中时给文件或块打的标签。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// 匹配器。
    pub matcher: Matcher,
    /// 校验器，全部通过才算命中。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub validators: Vec<Validator>,
    /// 上下文：必需词与加权词。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextBoost>,
    /// 命中的提及上附加的属性：静态值，或取自命名捕获组（如 `credential_kind`、`platform`）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<RuleAttribute>,
    /// 一次命中同时产出的嵌套提及（如连接串里的主机端口、口令）。`produces` 仍是单值，
    /// 主提及的类型由它决定；嵌套提及的类型各自声明。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nested: Vec<NestedMention>,
    /// 同级键路径绑定：在结构化配置里，命中的键与共享同一上级路径的同级键组成一个整体
    /// （如 `spring.datasource.url` 与同级的 `username`、`password`）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bind_siblings: Vec<SiblingBinding>,
    /// 排除模式（正则）：匹配到抽取值时丢弃该命中。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    /// 正样例与负样例。
    #[serde(default)]
    pub examples: Examples,
    /// 是否默认启用。
    #[serde(default = "crate::common::default_true")]
    pub enabled: bool,
}

/// 规则类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuleCategory {
    /// 网络：IP、网段、域名、MAC 等网络标识。
    Network,
    /// 身份：身份证、手机号、邮箱。
    Identity,
    /// 金融：银行卡、金融账户号。
    Finance,
    /// 凭据：口令、私钥、公钥、令牌、访问密钥、连接串、口令哈希、证书、Webhook。
    Credential,
    /// 组织：统一社会信用代码等。
    Organization,
    /// Web：端口服务、网站目录与接口（web_path）、URL。
    Web,
    /// 移动与互联网应用：APP、小程序、公众号、应用与开放平台标识、群聊。
    Mobile,
    /// 系统与软件：产品与版本、数据库、文件共享、文件路径、代码仓库、容器镜像、文件哈希、数据资产、网络区域。
    System,
    /// 云：云账号、云资源标识、对象存储桶、Kubernetes 集群。
    Cloud,
    /// 设备：设备序列号、远程控制设备标识、移动终端与 SIM 标识、机房与场所。
    Device,
    /// 合规与安全事件：漏洞编号、已报告问题、威胁对象、备案与许可编号。
    Compliance,
    /// 隐私：机构内编号、其他证件号、社交账号、车辆标识、地址的规则，以及个人信息（PII）标签规则。
    Privacy,
    /// 分类：文件与内容分类打标签。
    Classification,
    /// 自定义。
    Custom,
}

/// 匹配器。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Matcher {
    /// 多模式关键词匹配（Aho-Corasick）。
    Keywords {
        /// 词表。
        terms: Vec<String>,
        /// 忽略大小写。
        #[serde(default)]
        case_insensitive: bool,
        /// 要求 ASCII 词边界。
        #[serde(default)]
        whole_word: bool,
    },
    /// 正则：Rust `regex` 语法，线性时间，不支持回溯引用与环视（EXT-004）。
    Regex {
        /// 正则表达式。
        pattern: String,
        /// 作为抽取值的命名捕获组；缺省取整个匹配。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value_group: Option<String>,
    },
    /// YARA-X 规则，用于分类，产出标签（EXT-003）。
    Yara {
        /// 规则源码。
        source: String,
    },
}

/// 校验器。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Validator {
    /// 银行卡号 Luhn 校验。
    Luhn,
    /// 居民身份证号校验位（GB 11643）与出生日期。
    IdCard,
    /// 统一社会信用代码校验位（GB 32100）。
    Uscc,
    /// IPv4 地址。
    Ipv4,
    /// IPv6 地址。
    Ipv6,
    /// 域名。
    Domain,
    /// 邮箱。
    Email,
    /// URL。
    Url,
    /// MAC 地址。
    Mac,
    /// 中国大陆手机号段。
    Phone,
}

/// 上下文：命中位置前后 `window` 字节内的关键词，既可以是必需词，也可以是加权词，两者并存。
///
/// `keywords` 与 `required` 至少填一项；填了 `keywords` 时 `weight` 须大于 0。
/// 这两条由规则包加载时校验，不在 Schema 里表达。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContextBoost {
    /// 加权词：窗口内出现任一词时，置信度加 `weight`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    /// 必需词：窗口内至少出现其中一个词才算命中，否则丢弃该命中。
    /// 包名、QQ 号、IMEI、十六进制摘要、远程控制码、web_path 等易误报的规则靠它收窄。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required: Vec<String>,
    /// 窗口大小（字节），对 `keywords` 与 `required` 都适用。
    pub window: u32,
    /// 加权值；只在填了 `keywords` 时使用，缺省为 0。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub weight: f32,
}

/// 供 `skip_serializing_if` 使用。
fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

/// 命中的提及上附加的一条属性。`value` 与 `group` 恰好填一项，由规则包加载时校验。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleAttribute {
    /// 属性名，如 `credential_kind`、`platform`、`line_kind`；名称与取值词表见 ontology.md 2.4。
    pub name: String,
    /// 静态值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// 取值的命名捕获组：属性值是该组在本次命中里匹配到的文本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

/// 嵌套提及：一次命中除主提及外，再产出一个类型不同的提及，并与主提及建立关系。
/// 嵌套提及记下主提及为父提及（遮挡与导出按 span 级处理）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NestedMention {
    /// 嵌套提及的实体类型。
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    /// 嵌套提及取自哪个命名捕获组。
    pub group: String,
    /// 与主提及的关系。
    pub relation: NestedRelation,
    /// 嵌套提及上附加的属性，如 `derived`；写法同规则的 `attributes`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<RuleAttribute>,
}

/// 嵌套提及与主提及的关系；起点与终点的方向见各变体。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NestedRelation {
    /// `part_of`：嵌套提及是主提及的子项（嵌套提及 → 主提及），如 URL 里的令牌、连接串里的口令。
    PartOf,
    /// `points_to`：主提及指向嵌套提及（主提及 → 嵌套提及），如连接串指向的服务与库。
    PointsTo,
    /// `served_by`：主提及由嵌套提及提供（主提及 → 嵌套提及），如 URL 由其主机端口对应的服务提供。
    ServedBy,
}

/// 同级键路径绑定的一项：命中的键所在的上级路径下，名为 `key` 的同级键的值也产出一个提及，
/// 并与主提及建立关系（方向同 [`NestedRelation`]）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SiblingBinding {
    /// 同级键名，不含上级路径：命中 `spring.datasource.url` 时，`username` 指 `spring.datasource.username`。
    pub key: String,
    /// 该键的值产出的实体类型。
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    /// 与主提及的关系。
    pub relation: NestedRelation,
}

/// 示例值与文档保留段的一项：某个实体类型里官方公布的示例值，或标准保留的一段取值。
/// 命中时打 `example` 标签并降低置信度（EXT-008）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExampleRange {
    /// 适用的实体类型。
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    /// 匹配方式。
    pub method: ExampleMethod,
    /// 匹配值，含义随 `method` 而定。
    pub value: String,
    /// 说明：这一项为什么是示例值或保留段，如 `RFC 5737 文档地址段`、`AWS 官方文档示例 AccessKey`。
    pub description: String,
}

/// 示例值与文档保留段的匹配方式；匹配对象是实体的规范值（ontology.md 2.2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExampleMethod {
    /// 前缀：规范值以 `value` 开头。
    Prefix,
    /// 后缀：规范值以 `value` 结尾，如域名的 `.example`。
    Suffix,
    /// 网段：规范值是落在 CIDR `value` 内的 IP，或被它包含的网段；只用于 `ip` 与 `cidr`。
    Cidr,
    /// 正则：Rust `regex` 语法，对规范值整串匹配。
    Regex,
    /// 精确：规范值与 `value` 完全相同，用于单个示例值，如 `AKIAIOSFODNN7EXAMPLE`。
    Exact,
}

/// 样例。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Examples {
    /// 正样例：必须命中。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub positive: Vec<Example>,
    /// 负样例：必须不命中。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub negative: Vec<Example>,
}

/// 一个样例。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Example {
    /// 样例文本。
    pub text: String,
    /// 期望抽取到的值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_005_rule_pack_parses_and_rejects_unknown_fields() {
        let mut pack = serde_json::json!({
            "format_version": 1,
            "id": "clairmap.builtin.credentials",
            "name": "内置凭据规则",
            "version": "1.0.0",
            "rules": [{
                "id": "cred.password-assignment",
                "name": "口令赋值",
                "category": "credential",
                "severity": "high",
                "produces": "credential",
                "matcher": {
                    "type": "regex",
                    "pattern": "(?i)password\\s*=\\s*(?P<value>\\S+)",
                    "value_group": "value"
                },
                "examples": {
                    "positive": [{ "text": "password=Admin@123", "expect": "Admin@123" }],
                    "negative": [{ "text": "password: ${DB_PASSWORD}" }]
                }
            }]
        });
        let parsed: RulePack = serde_json::from_value(pack.clone()).expect("规则包可以解析");
        let rule = &parsed.rules[0];
        assert!(rule.enabled, "规则默认启用");
        assert!(matches!(rule.matcher, Matcher::Regex { .. }));
        assert_eq!(rule.examples.positive.len(), 1);
        pack["rules"][0]["unknown"] = serde_json::json!(1);
        assert!(serde_json::from_value::<RulePack>(pack).is_err());
    }

    /// 带全部新增字段的规则包。
    fn extended_pack() -> serde_json::Value {
        serde_json::json!({
            "format_version": 1,
            "id": "clairmap.builtin.web",
            "name": "内置 Web 与应用规则",
            "version": "1.0.0",
            "rules": [{
                "id": "conn.jdbc-url",
                "name": "JDBC 连接串",
                "category": "credential",
                "severity": "high",
                "produces": "connection_string",
                "matcher": {
                    "type": "regex",
                    "pattern": "jdbc:(?P<driver>[a-z0-9]+)://(?P<hostport>[^/\\s]+)/(?P<db>\\w+)"
                },
                "context": { "required": ["jdbc", "datasource"], "window": 80 },
                "attributes": [
                    { "name": "credential_kind", "value": "password" },
                    { "name": "driver", "group": "driver" }
                ],
                "nested": [
                    {
                        "type": "service",
                        "group": "hostport",
                        "relation": "points_to",
                        "attributes": [{ "name": "derived", "value": "true" }]
                    },
                    { "type": "database", "group": "db", "relation": "points_to" }
                ],
                "bind_siblings": [
                    { "key": "username", "type": "account", "relation": "part_of" },
                    { "key": "password", "type": "credential", "relation": "part_of" }
                ]
            }],
            "example_ranges": [
                {
                    "type": "ip",
                    "method": "cidr",
                    "value": "192.0.2.0/24",
                    "description": "RFC 5737 文档地址段 TEST-NET-1"
                },
                {
                    "type": "domain",
                    "method": "suffix",
                    "value": ".example",
                    "description": "RFC 2606 保留顶级域"
                },
                {
                    "type": "access_key",
                    "method": "exact",
                    "value": "AKIAIOSFODNN7EXAMPLE",
                    "description": "AWS 官方文档示例 AccessKey"
                },
                {
                    "type": "bank_card",
                    "method": "exact",
                    "value": "4111111111111111",
                    "description": "卡组织公开测试卡号"
                }
            ]
        })
    }

    #[test]
    fn ext_005_rule_pack_new_fields_round_trip_and_stay_optional() {
        let pack = extended_pack();
        let parsed: RulePack = serde_json::from_value(pack).expect("新增字段可以解析");
        let again: RulePack =
            serde_json::from_value(serde_json::to_value(&parsed).expect("序列化"))
                .expect("重新解析");
        assert_eq!(again, parsed, "序列化后再解析应与原值相同");

        let rule = &parsed.rules[0];
        let context = rule.context.as_ref().expect("有 context");
        assert!(context.keywords.is_empty() && context.weight == 0.0);
        assert_eq!(context.required, ["jdbc", "datasource"]);
        assert_eq!(rule.attributes[0].value.as_deref(), Some("password"));
        assert_eq!(rule.attributes[1].group.as_deref(), Some("driver"));
        assert_eq!(rule.nested[0].entity_type, EntityType::Service);
        assert_eq!(rule.nested[0].relation, NestedRelation::PointsTo);
        assert_eq!(rule.nested[0].attributes[0].name, "derived");
        assert_eq!(rule.bind_siblings[1].entity_type, EntityType::Credential);
        assert_eq!(parsed.example_ranges[0].method, ExampleMethod::Cidr);
        assert_eq!(parsed.example_ranges[1].entity_type, EntityType::Domain);
        assert_eq!(parsed.example_ranges[2].method, ExampleMethod::Exact);
        assert_eq!(parsed.example_ranges[2].entity_type, EntityType::AccessKey);
        assert_eq!(parsed.example_ranges[2].value, "AKIAIOSFODNN7EXAMPLE");

        // 旧写法不受影响：没有新字段时解析成功，序列化也不写出它们
        let old = serde_json::json!({
            "format_version": 1,
            "id": "clairmap.builtin.network",
            "name": "内置网络规则",
            "version": "1.0.0",
            "rules": [{
                "id": "net.ipv4",
                "name": "IPv4",
                "category": "network",
                "severity": "info",
                "produces": "ip",
                "matcher": { "type": "regex", "pattern": "\\d+(?:\\.\\d+){3}" },
                "context": { "keywords": ["ip", "地址"], "window": 40, "weight": 0.5 }
            }]
        });
        let parsed: RulePack = serde_json::from_value(old).expect("旧规则包可以解析");
        let value = serde_json::to_value(&parsed).expect("序列化");
        assert!(value.get("example_ranges").is_none());
        let rule = value["rules"][0].as_object().expect("对象");
        for key in ["attributes", "nested", "bind_siblings"] {
            assert!(!rule.contains_key(key), "空的 {key} 不应序列化");
        }
        assert_eq!(value["rules"][0]["context"]["weight"], 0.5);
        assert!(value["rules"][0]["context"].get("required").is_none());
    }

    #[test]
    fn ext_005_rule_pack_new_structures_reject_unknown_fields_and_values() {
        for pointer in [
            "/rules/0/nested/0",
            "/rules/0/attributes/0",
            "/rules/0/bind_siblings/0",
            "/rules/0/context",
            "/example_ranges/0",
        ] {
            let mut pack = extended_pack();
            pack.pointer_mut(pointer)
                .expect("指针有效")
                .as_object_mut()
                .expect("对象")
                .insert("unknown".to_string(), serde_json::json!(1));
            assert!(
                serde_json::from_value::<RulePack>(pack).is_err(),
                "{pointer} 应拒绝未知字段"
            );
        }
        let mut pack = extended_pack();
        pack["rules"][0]["nested"][0]["relation"] = serde_json::json!("contains");
        assert!(
            serde_json::from_value::<RulePack>(pack).is_err(),
            "嵌套关系只允许 part_of、points_to、served_by"
        );
        let mut pack = extended_pack();
        pack["example_ranges"][0]["method"] = serde_json::json!("range");
        assert!(
            serde_json::from_value::<RulePack>(pack).is_err(),
            "匹配方式只允许 prefix、suffix、cidr、regex、exact"
        );
        // 旧字段名已改为 example_ranges，规则包不再接受 fictional_ranges（D28）
        let mut pack = extended_pack();
        let ranges = pack["example_ranges"].take();
        pack["fictional_ranges"] = ranges;
        pack.as_object_mut().expect("对象").remove("example_ranges");
        assert!(
            serde_json::from_value::<RulePack>(pack).is_err(),
            "fictional_ranges 已改名为 example_ranges"
        );
        let mut pack = extended_pack();
        pack["rules"][0]["nested"][0]["type"] = serde_json::json!("no_such_type");
        assert!(serde_json::from_value::<RulePack>(pack).is_err());
    }

    #[test]
    fn ext_005_rule_categories_cover_the_new_entity_groups() {
        let expected = [
            "network",
            "identity",
            "finance",
            "credential",
            "organization",
            "web",
            "mobile",
            "system",
            "cloud",
            "device",
            "compliance",
            "privacy",
            "classification",
            "custom",
        ];
        for name in expected {
            let category: RuleCategory =
                serde_json::from_value(serde_json::json!(name)).expect("类别可以解析");
            assert_eq!(serde_json::to_value(category).expect("序列化"), name);
        }
        assert!(serde_json::from_value::<RuleCategory>(serde_json::json!("other")).is_err());
    }

    #[test]
    fn ext_012_nested_relations_use_snake_case_names() {
        for (relation, name) in [
            (NestedRelation::PartOf, "part_of"),
            (NestedRelation::PointsTo, "points_to"),
            (NestedRelation::ServedBy, "served_by"),
        ] {
            assert_eq!(serde_json::to_value(relation).expect("序列化"), name);
        }
    }
}
