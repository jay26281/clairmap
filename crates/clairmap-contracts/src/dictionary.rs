//! 词典、平台注册表与属性词表（ADR-0039 D96 第 5 点、D97；EXT-001、EXT-005、EXT-013）。
//!
//! 三个契约都是 TOML 文件，由 `clairmap-rules` 按严格限额解析：
//!
//! - [`Dictionary`]（`rules.dictionary`，`*.dict.toml`）：关键词、产品别名、弱口令、敏感路径、地区、公共后缀、内部后缀、
//!   平台自有域名、威胁对象、排除表；
//! - [`PlatformRegistry`]（`rules.platform-registry`）：平台代码、中文名、主机标签词、各标识的格式与大小写规则、归属类型、
//!   是否可作秘密、命名空间代码、自有域名、虚构主机映射；
//! - [`Vocabulary`]（`rules.vocabulary`）：属性名与取值词表，规则包里词表之外的属性与取值告警而不拒绝（EXT-005、EXT-013）。
//!
//! 词典只产出匹配键与合并建议，不进提及 ID 与规范值（D97 第 4 点）。
//!
//! [`Dictionary`] 与 [`DictEntry`] 刻意不实现 `Debug`：弱口令表的词条是口令（LOG-004）。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::Signature;
use crate::ontology::{AttributePair, EntityType};
use crate::rulepack::RuleCategory;

/// 词典格式版本。
pub const DICTIONARY_VERSION: u32 = 1;

/// 词典（`*.dict.toml`）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Dictionary {
    /// 格式版本，当前为 1。
    pub format_version: u32,
    /// 唯一 ID（内置的以 `clairmap.` 开头，如 `clairmap.weak-password`）。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 版本（语义化版本）；同一 ID 版本高者生效（D97 第 2 点）。
    pub version: String,
    /// 用途。
    pub kind: DictionaryKind,
    /// 说明。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// `kind = keywords` 的词典产出的实体类型；只打标签的分类词典为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub produces: Option<EntityType>,
    /// `kind = keywords` 的词典所属的规则类别。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<RuleCategory>,
    /// 词条匹配是否忽略大小写。
    #[serde(default)]
    pub case_insensitive: bool,
    /// 词条匹配是否要求 ASCII 词边界。
    #[serde(default)]
    pub whole_word: bool,
    /// 词条。
    #[serde(default)]
    pub entries: Vec<DictEntry>,
    /// 签名（与规则包同一套：Ed25519 覆盖去掉 `signature` 后的 JSON 形态的 JCS）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<Signature>,
}

/// 词典的用途（D97 第 1 点）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DictionaryKind {
    /// 关键词：引擎为每个启用的关键词词典合成一条关键词规则，规则写作 `dict/<词典 ID>`。
    Keywords,
    /// 产品别名：给出产品别名的规范名。
    ProductAlias,
    /// 弱口令。
    WeakPassword,
    /// 敏感路径。
    SensitivePath,
    /// 地区。
    Region,
    /// 公共后缀：可注册域名的后缀。
    PublicSuffix,
    /// 机构内部后缀。
    InternalSuffix,
    /// 平台自有域名。
    PlatformOwned,
    /// 威胁对象。
    Threat,
    /// 排除表：结构性噪声的排除数据。
    Exclusion,
}

/// 词典的一条词条。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DictEntry {
    /// 词条本身（按 `Dictionary::case_insensitive` 与 `whole_word` 匹配）。
    pub key: String,
    /// 词条的值（如产品别名的规范名）；没有时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// 命中时附带的属性。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<AttributePair>,
}

/// 平台注册表格式版本。
pub const PLATFORM_REGISTRY_VERSION: u32 = 1;

/// 平台注册表（`registry.toml`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlatformRegistry {
    /// 格式版本，当前为 1。
    pub format_version: u32,
    /// 版本（语义化版本）；参与规则集指纹。
    pub version: String,
    /// 平台。
    #[serde(default)]
    pub platforms: Vec<Platform>,
}

/// 一个平台（移动与互联网应用、云服务商、远程控制软件等）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Platform {
    /// 平台代码（小写，如 `wechat`、`aws`）；也是命名空间前缀表里的取值。
    pub code: String,
    /// 中文名。
    pub name_zh: String,
    /// 主机标签词：出现在主机名里就算该平台的主机。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub host_labels: Vec<String>,
    /// 平台自有域名：命中时提及带属性 `scope = platform_owned`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owned_domains: Vec<String>,
    /// 虚构主机映射（测试数据与文档里的示例主机）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fictional_hosts: Vec<String>,
    /// 平台标识的格式。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub identifiers: Vec<PlatformIdentifier>,
}

/// 平台标识的格式（D97 第 1 点）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlatformIdentifier {
    /// 标识种类（如 `app_id`、`access_key_id`、`secret_access_key`、`mch_id`）；进属性 `id_kind`。
    pub id_kind: String,
    /// 格式（Rust `regex` 语法，对原文整串匹配）。
    pub pattern: String,
    /// 大小写规则。
    pub case: CaseRule,
    /// 归属的实体类型（`access_key` 或 `app_id`）。
    pub produces: EntityType,
    /// 是否可作秘密（遮挡模式下整值遮挡）。
    #[serde(default)]
    pub secret: bool,
    /// 命名空间代码（进规范值的命名空间前缀）；没有时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
}

/// 标识的大小写规则。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaseRule {
    /// 大小写敏感：原样保留。
    Sensitive,
    /// 规范值取小写。
    Lower,
    /// 规范值取大写。
    Upper,
    /// 规范值取小写（匹配时大小写不敏感）。
    Insensitive,
}

/// 属性词表格式版本。
pub const VOCABULARY_VERSION: u32 = 1;

/// 属性词表（`vocab.toml`）：规则包与词典里出现的属性名与取值（ADR-0039 D96 第 5 点）。
/// 词表之外的属性名或取值只告警、不拒绝；内置包必须零告警。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Vocabulary {
    /// 格式版本，当前为 1。
    pub format_version: u32,
    /// 版本（语义化版本）；参与规则集指纹。
    pub version: String,
    /// 属性。
    #[serde(default)]
    pub attributes: Vec<VocabAttribute>,
    /// 规则与词典里可用的标签。
    #[serde(default)]
    pub tags: Vec<String>,
}

/// 词表里的一项属性。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VocabAttribute {
    /// 适用的实体类型；为空表示对所有类型都适用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_type: Option<EntityType>,
    /// 属性名。
    pub name: String,
    /// 允许的取值；为空表示自由取值。
    #[serde(default)]
    pub values: Vec<String>,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::contract;
    vec![
        contract::<Dictionary>("rules.dictionary", DICTIONARY_VERSION),
        contract::<PlatformRegistry>("rules.platform-registry", PLATFORM_REGISTRY_VERSION),
        contract::<Vocabulary>("rules.vocabulary", VOCABULARY_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dictionary() -> serde_json::Value {
        serde_json::json!({
            "format_version": 1,
            "id": "clairmap.weak-password",
            "name": "弱口令",
            "version": "1.0.0",
            "kind": "weak_password",
            "entries": [{ "key": "change-me", "value": "weak", "attributes": [{ "name": "rank", "value": "1" }] }]
        })
    }

    #[test]
    fn ext_013_dictionary_kinds_and_fields_round_trip() {
        for (kind, name) in [
            (DictionaryKind::Keywords, "keywords"),
            (DictionaryKind::ProductAlias, "product_alias"),
            (DictionaryKind::WeakPassword, "weak_password"),
            (DictionaryKind::SensitivePath, "sensitive_path"),
            (DictionaryKind::Region, "region"),
            (DictionaryKind::PublicSuffix, "public_suffix"),
            (DictionaryKind::InternalSuffix, "internal_suffix"),
            (DictionaryKind::PlatformOwned, "platform_owned"),
            (DictionaryKind::Threat, "threat"),
            (DictionaryKind::Exclusion, "exclusion"),
        ] {
            assert_eq!(
                serde_json::to_value(kind).expect("序列化"),
                serde_json::json!(name)
            );
        }
        let parsed: Dictionary = serde_json::from_value(dictionary()).expect("词典可以解析");
        assert_eq!(parsed.kind, DictionaryKind::WeakPassword);
        assert!(!parsed.case_insensitive && !parsed.whole_word);
        assert_eq!(parsed.entries[0].key, "change-me");
        assert_eq!(parsed.entries[0].value.as_deref(), Some("weak"));
        let again: Dictionary =
            serde_json::from_value(serde_json::to_value(&parsed).expect("序列化"))
                .expect("重新解析");
        assert!(again == parsed, "词典往返一致");
        assert_eq!(DICTIONARY_VERSION, 1);

        // 关键词词典可以声明产出的类型与类别。
        let keywords: Dictionary = serde_json::from_value(serde_json::json!({
            "format_version": 1,
            "id": "example.products",
            "name": "产品",
            "version": "0.1.0",
            "kind": "keywords",
            "produces": "product",
            "category": "system",
            "case_insensitive": true,
            "whole_word": true,
            "entries": []
        }))
        .expect("关键词词典");
        assert_eq!(keywords.produces, Some(EntityType::Product));
        assert_eq!(keywords.category, Some(RuleCategory::System));

        // 未知字段与未知用途都拒绝。
        let mut bad = dictionary();
        bad["unknown"] = serde_json::json!(1);
        assert!(serde_json::from_value::<Dictionary>(bad).is_err());
        let mut bad = dictionary();
        bad["kind"] = serde_json::json!("stopwords");
        assert!(serde_json::from_value::<Dictionary>(bad).is_err());
        let mut bad = dictionary();
        bad["entries"][0]["unknown"] = serde_json::json!(1);
        assert!(serde_json::from_value::<Dictionary>(bad).is_err());
    }

    #[test]
    fn ext_013_platform_registry_round_trips_and_rejects_unknown_fields() {
        let value = serde_json::json!({
            "format_version": 1,
            "version": "1.0.0",
            "platforms": [{
                "code": "wechat",
                "name_zh": "微信",
                "host_labels": ["weixin"],
                "owned_domains": ["wechat.com"],
                "fictional_hosts": ["wechat.example"],
                "identifiers": [{
                    "id_kind": "app_id",
                    "pattern": "^wx[0-9a-f]{16}$",
                    "case": "lower",
                    "produces": "app_id",
                    "secret": false,
                    "namespace": "wechat"
                }]
            }]
        });
        let parsed: PlatformRegistry =
            serde_json::from_value(value.clone()).expect("注册表可以解析");
        assert_eq!(parsed.platforms[0].code, "wechat");
        assert_eq!(parsed.platforms[0].identifiers[0].case, CaseRule::Lower);
        assert_eq!(
            parsed.platforms[0].identifiers[0].produces,
            EntityType::AppId
        );
        assert_eq!(
            serde_json::from_value::<PlatformRegistry>(
                serde_json::to_value(&parsed).expect("序列化")
            )
            .expect("重新解析"),
            parsed
        );
        assert_eq!(PLATFORM_REGISTRY_VERSION, 1);
        for (case, name) in [
            (CaseRule::Sensitive, "sensitive"),
            (CaseRule::Lower, "lower"),
            (CaseRule::Upper, "upper"),
            (CaseRule::Insensitive, "insensitive"),
        ] {
            assert_eq!(
                serde_json::to_value(case).expect("序列化"),
                serde_json::json!(name)
            );
        }
        for pointer in ["/platforms/0", "/platforms/0/identifiers/0"] {
            let mut bad = value.clone();
            bad.pointer_mut(pointer)
                .expect("指针有效")
                .as_object_mut()
                .expect("对象")
                .insert("unknown".to_string(), serde_json::json!(1));
            assert!(
                serde_json::from_value::<PlatformRegistry>(bad).is_err(),
                "{pointer} 应拒绝未知字段"
            );
        }
        // 空注册表合法（步骤 0 的占位内容）。
        let empty: PlatformRegistry =
            serde_json::from_value(serde_json::json!({ "format_version": 1, "version": "1.0.0" }))
                .expect("空注册表");
        assert!(empty.platforms.is_empty());
    }

    #[test]
    fn ext_005_vocabulary_round_trips_and_rejects_unknown_fields() {
        let value = serde_json::json!({
            "format_version": 1,
            "version": "1.0.0",
            "attributes": [
                { "name": "scope", "values": ["special", "platform_owned"] },
                { "entity_type": "credential", "name": "credential_kind", "values": [] }
            ],
            "tags": ["pii"]
        });
        let parsed: Vocabulary = serde_json::from_value(value.clone()).expect("词表可以解析");
        assert_eq!(parsed.attributes[0].entity_type, None);
        assert_eq!(
            parsed.attributes[1].entity_type,
            Some(EntityType::Credential)
        );
        assert!(parsed.attributes[1].values.is_empty(), "空表示自由取值");
        assert_eq!(
            serde_json::from_value::<Vocabulary>(serde_json::to_value(&parsed).expect("序列化"))
                .expect("重新解析"),
            parsed
        );
        assert_eq!(VOCABULARY_VERSION, 1);
        let mut bad = value;
        bad["attributes"][0]["unknown"] = serde_json::json!(1);
        assert!(serde_json::from_value::<Vocabulary>(bad).is_err());
        // 空词表合法（步骤 0 的占位内容）。
        let empty: Vocabulary =
            serde_json::from_value(serde_json::json!({ "format_version": 1, "version": "1.0.0" }))
                .expect("空词表");
        assert!(empty.attributes.is_empty() && empty.tags.is_empty());
    }
}
