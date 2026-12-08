//! 属性词表（ADR-0039 D96 第 5 点）。
//!
//! 规则包与词典里出现的属性名与取值：词表之外只告警、不拒绝；内置包必须零告警。
//! 词表数据在 `data/vocab.toml`（契约 [`Vocabulary`]）：
//!
//! - 带某个实体类型的条目只对该类型生效，并且优先于不带类型的通用条目；
//! - 条目列了取值就是封闭清单，没列是自由取值；
//! - `tags` 是标签词表，空表不检查；
//! - 整个词表没有任何属性时一律不告警（步骤 0 的空词表也能用）。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use clairmap_contracts::dictionary::Vocabulary;
use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rule_cmd::PackIssueCode;

/// 一个属性的取值规则。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Values {
    /// 自由取值。
    Free,
    /// 封闭清单。
    Closed(BTreeSet<String>),
}

/// 加载好的词表。
#[derive(Debug, Clone, Default)]
pub struct Vocab {
    /// 通用属性（对所有类型生效）。
    generic: BTreeMap<String, Values>,
    /// 按类型的属性。
    by_type: HashMap<(EntityType, String), Values>,
    /// 标签。
    tags: BTreeSet<String>,
    /// 词表里没有任何属性：一律不告警。
    empty: bool,
}

impl Vocab {
    /// 按契约的词表建索引。
    pub fn from_contract(v: &Vocabulary) -> Self {
        let mut vocab = Self {
            generic: BTreeMap::new(),
            by_type: HashMap::new(),
            tags: v.tags.iter().cloned().collect(),
            empty: v.attributes.is_empty(),
        };
        for attribute in &v.attributes {
            let values = if attribute.values.is_empty() {
                Values::Free
            } else {
                Values::Closed(attribute.values.iter().cloned().collect())
            };
            match attribute.entity_type {
                None => {
                    vocab.generic.insert(attribute.name.clone(), values);
                }
                Some(entity_type) => {
                    vocab
                        .by_type
                        .insert((entity_type, attribute.name.clone()), values);
                }
            }
        }
        vocab
    }

    /// 属性名或取值是否在词表之外：`Some(UnknownAttribute)`、`Some(UnknownAttributeValue)`；
    /// 在词表里或词表为空（自由取值）为 `None`。`entity_type` 是提及的类型（只打标签的规则没有类型）。
    pub fn check_attribute(
        &self,
        entity_type: Option<EntityType>,
        name: &str,
        value: &str,
    ) -> Option<PackIssueCode> {
        if self.empty {
            return None;
        }
        let Some(values) = entity_type
            .and_then(|t| self.by_type.get(&(t, name.to_string())))
            .or_else(|| self.generic.get(name))
        else {
            return Some(PackIssueCode::UnknownAttribute);
        };
        match values {
            Values::Free => None,
            Values::Closed(allowed) => {
                if allowed.contains(value) {
                    None
                } else {
                    Some(PackIssueCode::UnknownAttributeValue)
                }
            }
        }
    }

    /// 标签是否在词表之外：`Some(UnknownTag)`；在词表里或标签词表为空为 `None`。
    pub fn check_tag(&self, tag: &str) -> Option<PackIssueCode> {
        if self.tags.is_empty() || self.tags.contains(tag) {
            None
        } else {
            Some(PackIssueCode::UnknownTag)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 规范文档在编译测试时读入（本 crate 的源码不得出现文件系统访问，`cargo xtask arch` 检查）。
    const DOC: &str = include_str!("../../../docs/specs/ontology.md");

    fn builtin() -> (Vocabulary, Vocab) {
        let contract: Vocabulary =
            toml::from_str(crate::builtin::vocabulary()).expect("内置词表可以解析");
        let vocab = Vocab::from_contract(&contract);
        (contract, vocab)
    }

    #[test]
    fn ext_005_builtin_vocabulary_checks_names_and_values() {
        let (contract, vocab) = builtin();
        assert!(!vocab.empty, "内置词表不是空表");
        // 按类型的封闭清单。
        assert_eq!(
            vocab.check_attribute(Some(EntityType::Credential), "credential_kind", "password"),
            None
        );
        assert_eq!(
            vocab.check_attribute(
                Some(EntityType::Credential),
                "credential_kind",
                "secret_key"
            ),
            Some(PackIssueCode::UnknownAttributeValue),
            "credential_kind 拼写错误不得静默失效"
        );
        assert_eq!(
            vocab.check_attribute(Some(EntityType::Ip), "scope", "special"),
            None
        );
        assert_eq!(
            vocab.check_attribute(Some(EntityType::Domain), "scope", "private"),
            Some(PackIssueCode::UnknownAttributeValue),
            "按类型的条目优先于通用条目"
        );
        assert_eq!(
            vocab.check_attribute(Some(EntityType::Service), "scope", "platform_owned"),
            None,
            "没有按类型的条目时用通用条目"
        );
        // 自由取值。
        assert_eq!(
            vocab.check_attribute(Some(EntityType::Ip), "zone", "core"),
            None
        );
        assert_eq!(vocab.check_attribute(Some(EntityType::Ip), "geo", ""), None);
        // 词表之外的名字。
        assert_eq!(
            vocab.check_attribute(Some(EntityType::Ip), "credntial_kind", "x"),
            Some(PackIssueCode::UnknownAttribute)
        );
        assert_eq!(
            vocab.check_attribute(Some(EntityType::Ip), "credential_kind", "password"),
            Some(PackIssueCode::UnknownAttribute),
            "别的类型的属性名不通用"
        );
        // 保留属性。
        for (name, value) in [
            ("example", "true"),
            ("partial", "true"),
            ("unbound", "true"),
            ("hidden", "sheet"),
            ("origin", "ocr"),
            ("canon_pending", "worker"),
            ("nested_rel", "part_of"),
            ("bind_group", "0123456789abcdef"),
            ("bind_role", "password"),
            ("ref_kind", "hyperlink"),
            ("scope", "special"),
        ] {
            assert_eq!(
                vocab.check_attribute(Some(EntityType::Url), name, value),
                None,
                "保留属性 {name} 对所有类型可用"
            );
            assert_eq!(
                vocab.check_attribute(None, name, value),
                None,
                "保留属性 {name} 对没有类型的规则也可用"
            );
            let free = matches!(name, "bind_group" | "bind_role");
            assert_eq!(
                vocab.check_attribute(Some(EntityType::Url), name, "绝不是合法取值"),
                if free {
                    None
                } else {
                    Some(PackIssueCode::UnknownAttributeValue)
                },
                "保留属性 {name} 的取值受词表约束（自由取值的除外）"
            );
        }
        assert_eq!(
            vocab.check_attribute(Some(EntityType::Url), "nested_rel", "contains"),
            Some(PackIssueCode::UnknownAttributeValue)
        );
        assert_eq!(
            vocab.check_attribute(None, "zone", "x"),
            Some(PackIssueCode::UnknownAttribute)
        );
        assert_eq!(vocab.check_attribute(None, "scope", "special"), None);
        // 标签词表为空：不检查。
        assert_eq!(vocab.check_tag("anything"), None);
        assert!(contract.tags.is_empty());
    }

    #[test]
    fn ext_005_empty_vocabulary_never_warns() {
        let empty: Vocabulary =
            toml::from_str("format_version = 1\nversion = \"0.0.0\"\n").expect("空词表");
        let vocab = Vocab::from_contract(&empty);
        assert_eq!(
            vocab.check_attribute(Some(EntityType::Ip), "nope", "x"),
            None
        );
        assert_eq!(vocab.check_tag("nope"), None);
        // 只有标签词表时属性照旧不查，标签要查。
        let tags_only: Vocabulary =
            toml::from_str("format_version = 1\nversion = \"0.0.0\"\ntags = [\"pii\"]\n")
                .expect("标签词表");
        let vocab = Vocab::from_contract(&tags_only);
        assert_eq!(
            vocab.check_attribute(Some(EntityType::Ip), "nope", "x"),
            None
        );
        assert_eq!(vocab.check_tag("pii"), None);
        assert_eq!(vocab.check_tag("other"), Some(PackIssueCode::UnknownTag));
    }

    /// 保留属性的取值与契约枚举的序列化名一致。
    #[test]
    fn ext_005_reserved_attribute_values_match_contract_enum_names() {
        use clairmap_contracts::ir::{ExternalRefKind, HiddenReason};

        let (contract, _) = builtin();
        let values = |name: &str| -> Vec<String> {
            contract
                .attributes
                .iter()
                .find(|a| a.entity_type.is_none() && a.name == name)
                .unwrap_or_else(|| panic!("词表里应有 {name}"))
                .values
                .clone()
        };
        let serde_name =
            |value: serde_json::Value| value.as_str().expect("序列化名是文本").to_string();
        for reason in [
            HiddenReason::Sheet,
            HiddenReason::VeryHiddenSheet,
            HiddenReason::Row,
            HiddenReason::Column,
            HiddenReason::Slide,
            HiddenReason::Text,
            HiddenReason::Other,
            HiddenReason::Revision,
        ] {
            assert!(
                values("hidden")
                    .contains(&serde_name(serde_json::to_value(reason).expect("序列化"))),
                "{reason:?}"
            );
        }
        for kind in [
            ExternalRefKind::RemoteTemplate,
            ExternalRefKind::ExternalImage,
            ExternalRefKind::UncPath,
            ExternalRefKind::Hyperlink,
            ExternalRefKind::PdfUri,
            ExternalRefKind::PdfLaunch,
            ExternalRefKind::Other,
        ] {
            assert!(
                values("ref_kind")
                    .contains(&serde_name(serde_json::to_value(kind).expect("序列化"))),
                "{kind:?}"
            );
        }
    }

    /// 文档 2.4 的一行：类型、属性名、封闭清单（没有就是自由取值）。
    #[allow(clippy::type_complexity)]
    fn doc_attributes() -> (
        BTreeMap<(EntityType, String), Option<Vec<String>>>,
        Vec<String>,
    ) {
        let text = DOC;
        let mut lines = text
            .lines()
            .skip_while(|line| !line.starts_with("### 2.4 "));
        let mut attributes = BTreeMap::new();
        let mut credential_kind = Vec::new();
        let kind_after_table = text
            .lines()
            .find(|line| line.starts_with("`credential_kind` 封闭词表"))
            .map(|line| {
                line.split('：')
                    .nth(1)
                    .expect("冒号后是清单")
                    .split('。')
                    .next()
                    .unwrap_or("")
                    .split('、')
                    .filter_map(|item| item.trim().strip_prefix('`'))
                    .filter_map(|item| item.split_once('`'))
                    .map(|(name, _)| name.to_string())
                    .collect::<Vec<String>>()
            })
            .unwrap_or_default();
        let closed = |item: &str| -> (String, Option<Vec<String>>) {
            let start = item.find('`').expect("属性名在反引号里");
            let end = item[start + 1..].find('`').expect("属性名闭合") + start + 1;
            let name = item[start + 1..end].to_string();
            let rest = item[end + 1..].trim_start();
            let values = match (rest.starts_with('（'), rest.find('）')) {
                (true, Some(close)) => {
                    let list = &rest['（'.len_utf8()..close];
                    let parts: Vec<&str> = list.split(" / ").collect();
                    if !list.starts_with('含')
                        && parts.iter().all(|p| {
                            p.chars()
                                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                        })
                    {
                        Some(parts.iter().map(|p| p.to_string()).collect())
                    } else {
                        None
                    }
                }
                _ => None,
            };
            (name, values)
        };
        for line in lines.by_ref() {
            if line.starts_with("### 2.5") {
                break;
            }
            if line.starts_with("| `") {
                let cells: Vec<&str> = line.trim().trim_matches('|').splitn(2, '|').collect();
                let entity = cells[0].trim().trim_matches('`');
                for item in cells[1].split('、') {
                    if !item.contains('`') {
                        continue;
                    }
                    let (name, values) = closed(item);
                    let parsed: EntityType = serde_json::from_value(serde_json::json!(entity))
                        .unwrap_or_else(|_| panic!("文档里的类型 {entity}"));
                    // credential_kind 的封闭词表写在表格后面的一段里。
                    let values = if name == "credential_kind" {
                        Some(kind_after_table.clone())
                    } else {
                        values
                    };
                    attributes.insert((parsed, name), values);
                }
            } else if line.starts_with("`credential_kind` 封闭词表") {
                let list = line.split('：').nth(1).expect("冒号后是清单");
                let list = list.split('。').next().unwrap_or(list);
                credential_kind = list
                    .split('、')
                    .filter_map(|item| item.trim().strip_prefix('`'))
                    .filter_map(|item| item.split_once('`'))
                    .map(|(name, _)| name.to_string())
                    .collect();
            }
        }
        (attributes, credential_kind)
    }

    /// `data/vocab.toml` 与 ontology.md 2.4 逐项一致：文档里每个按类型的属性都在词表里，封闭清单相同；
    /// 词表里多出的只有保留属性与引擎写入的属性。
    #[test]
    fn arc_006_builtin_vocabulary_matches_ontology_spec_section_2_4() {
        let (contract, _) = builtin();
        let (doc, credential_kind) = doc_attributes();
        assert!(doc.len() >= 140, "文档 2.4 的属性数：{}", doc.len());
        assert_eq!(credential_kind.len(), 29, "credential_kind 封闭词表");
        let find = |entity_type: Option<EntityType>,
                    name: &str|
         -> Option<&clairmap_contracts::dictionary::VocabAttribute> {
            contract.attributes.iter().find(|a| {
                a.name == name
                    && match (entity_type, a.entity_type) {
                        (Some(t), Some(a)) => t == a,
                        (None, None) => true,
                        _ => false,
                    }
            })
        };
        for ((entity_type, name), doc_values) in &doc {
            let entry = find(Some(*entity_type), name).unwrap_or_else(|| {
                panic!(
                    "词表缺 {} 的属性 {name}",
                    serde_json::to_value(entity_type).unwrap()
                )
            });
            match doc_values {
                None => assert!(
                    entry.values.is_empty(),
                    "{}.{name} 应是自由取值",
                    entity_type.name_zh()
                ),
                Some(values) => assert!(
                    &entry.values == values,
                    "{}.{name} 的取值清单与文档不一致",
                    entity_type.name_zh()
                ),
            }
        }
        let credential =
            find(Some(EntityType::Credential), "credential_kind").expect("credential_kind");
        assert!(
            credential.values == credential_kind,
            "credential_kind 的封闭词表与文档不一致"
        );
        // 词表里多出来的条目。
        let mut extras = Vec::new();
        for entry in &contract.attributes {
            let key = (entry.entity_type, entry.name.clone());
            let documented = entry
                .entity_type
                .map(|t| doc.contains_key(&(t, entry.name.clone())))
                .unwrap_or(false);
            if !documented {
                extras.push(key);
            }
        }
        extras.sort();
        assert_eq!(
            extras,
            Vec::from([
                (None, String::from("bind_group")),
                (None, String::from("bind_role")),
                (None, String::from("canon_pending")),
                (None, String::from("derived")),
                (None, String::from("example")),
                (None, String::from("hidden")),
                (None, String::from("namespace")),
                (None, String::from("nested_rel")),
                (None, String::from("origin")),
                (None, String::from("partial")),
                (None, String::from("platform")),
                (None, String::from("port_hint")),
                (None, String::from("ref_kind")),
                (None, String::from("scope")),
                (None, String::from("unbound")),
                // 引擎按平台注册表写入（D97 第 1 点）；ontology.md 2.4 的回写见 8b 的报告。
                (Some(EntityType::AccessKey), String::from("id_kind")),
            ]),
            "词表里只应多出保留属性与引擎写入的属性"
        );
    }
}
