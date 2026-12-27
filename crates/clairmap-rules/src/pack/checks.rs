//! 不依赖正则编译的规则级检查（ADR-0039 D96 第 5 点）：字段之间的配合、取值范围、校验器与嵌套类型的相容。
//!
//! 这些都是契约文档里写明、Schema 却表达不了的约束。有问题的规则不加载，问题记进
//! [`LoadReport`](crate::pack::LoadReport) 的 `errors`，字段路径写到出错的字段。

use clairmap_contracts::ontology::{EntityType, RelationType};
use clairmap_contracts::rule_cmd::{PackIssue, PackIssueCode};
use clairmap_contracts::rulepack::{Matcher, NestedRelation, Rule, Validator};

/// `Rule::max_len` 的契约上限。
pub(crate) const MAX_LEN_LIMIT: u32 = 65_536;

fn schema_issue(rule: &str, field: String) -> PackIssue {
    PackIssue {
        code: PackIssueCode::Schema,
        rule: Some(rule.to_string()),
        field: Some(field),
        line: None,
    }
}

/// 规则里字段之间的配合与取值范围：
///
/// - `attributes`（含 `nested` 里的）每项的 `value` 与 `group` 恰好填一个；
/// - `context` 的 `keywords` 与 `required` 至少填一项，填了 `keywords` 时 `weight` 大于 0；
/// - `KeyValue` 匹配器的 `keys` 与 `key_pattern` 至少填一项；
/// - `confidence` 在 [0, 1]，`max_len` 在 [1, 65536]，`min_entropy` 在 [0, 8]。
pub(crate) fn static_rule_issues(rule: &Rule, index: usize) -> Vec<PackIssue> {
    let mut issues = Vec::new();
    if let Some(confidence) = rule.confidence
        && (!confidence.is_finite() || !(0.0..=1.0).contains(&confidence))
    {
        issues.push(schema_issue(&rule.id, format!("rules[{index}].confidence")));
    }
    if let Some(max_len) = rule.max_len
        && (max_len == 0 || max_len > MAX_LEN_LIMIT)
    {
        issues.push(schema_issue(&rule.id, format!("rules[{index}].max_len")));
    }
    if let Some(min_entropy) = rule.min_entropy
        && (!min_entropy.is_finite() || !(0.0..=8.0).contains(&min_entropy))
    {
        issues.push(schema_issue(
            &rule.id,
            format!("rules[{index}].min_entropy"),
        ));
    }
    let mut check_attributes = |attributes: &[clairmap_contracts::rulepack::RuleAttribute],
                                path: String| {
        for (position, attribute) in attributes.iter().enumerate() {
            if attribute.value.is_some() == attribute.group.is_some() {
                issues.push(schema_issue(&rule.id, format!("{path}[{position}]")));
            }
        }
    };
    check_attributes(&rule.attributes, format!("rules[{index}].attributes"));
    for (nested_index, nested) in rule.nested.iter().enumerate() {
        check_attributes(
            &nested.attributes,
            format!("rules[{index}].nested[{nested_index}].attributes"),
        );
    }
    if let Some(context) = &rule.context {
        if context.keywords.is_empty() && context.required.is_empty() {
            issues.push(schema_issue(&rule.id, format!("rules[{index}].context")));
        }
        if !context.keywords.is_empty() && (!context.weight.is_finite() || context.weight <= 0.0) {
            issues.push(schema_issue(
                &rule.id,
                format!("rules[{index}].context.weight"),
            ));
        }
    }
    if let Matcher::KeyValue {
        keys, key_pattern, ..
    } = &rule.matcher
        && keys.is_empty()
        && key_pattern.is_none()
    {
        issues.push(schema_issue(&rule.id, format!("rules[{index}].matcher")));
    }
    for (binding_index, binding) in rule.bind_siblings.iter().enumerate() {
        if rule
            .produces
            .and_then(|parent| sibling_relation(parent, binding.entity_type, binding.relation))
            .is_none()
        {
            issues.push(schema_issue(
                &rule.id,
                format!("rules[{index}].bind_siblings[{binding_index}]"),
            ));
        }
    }
    issues
}

/// 校验器与 `produces` 的类型是否相容。只打标签的规则（没有 `produces`）可以带任何校验器；
/// 通用校验器（编码、UUID 之类）对任何类型都相容；其余校验器只对它校验的那种取值的类型相容。
pub(crate) fn validator_compatible(produces: Option<EntityType>, validator: &Validator) -> bool {
    let Some(produces) = produces else {
        return true;
    };
    match validator_types(validator) {
        None => true,
        Some(types) => types.contains(&produces),
    }
}

/// 嵌套提及的类型与主提及是否相容：这一对端点必须落在该关系的端点表里（ontology.md 第 4 节）。
/// 方向随关系而定：`part_of` 是“嵌套提及 → 主提及”（URL 里的令牌），`points_to` 与 `served_by` 是
/// “主提及 → 嵌套提及”（连接串指向的服务、URL 由其主机端口对应的 service 提供）。
pub(crate) fn nested_compatible(
    main: EntityType,
    nested: EntityType,
    relation: NestedRelation,
) -> bool {
    nested_relation(main, nested, relation).is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RelationMapping {
    pub relation: RelationType,
    /// `true` means the edge goes from the main/parent candidate to the sibling/child candidate.
    pub main_to_nested: bool,
}

impl RelationMapping {
    pub(crate) fn endpoints(
        self,
        main: EntityType,
        nested: EntityType,
    ) -> (EntityType, EntityType) {
        if self.main_to_nested {
            (main, nested)
        } else {
            (nested, main)
        }
    }

    fn allows(self, main: EntityType, nested: EntityType) -> bool {
        let (from, to) = self.endpoints(main, nested);
        self.relation.allows(from, to)
    }
}

fn relation_mapping(relation: NestedRelation) -> RelationMapping {
    match relation {
        NestedRelation::PartOf => RelationMapping {
            relation: RelationType::PartOf,
            main_to_nested: false,
        },
        NestedRelation::PointsTo => RelationMapping {
            relation: RelationType::PointsTo,
            main_to_nested: true,
        },
        NestedRelation::ServedBy => RelationMapping {
            relation: RelationType::ServedBy,
            main_to_nested: true,
        },
    }
}

pub(crate) fn nested_relation(
    main: EntityType,
    nested: EntityType,
    declared: NestedRelation,
) -> Option<RelationMapping> {
    let mapping = relation_mapping(declared);
    mapping.allows(main, nested).then_some(mapping)
}

/// 同级键的声明沿用 `NestedRelation` 字段，但账号和云密钥的秘密半边不是复合值子项。
/// 只有本体已有的配对关系才能作为同级父子关系发布。
pub(crate) fn sibling_relation(
    parent: EntityType,
    sibling: EntityType,
    declared: NestedRelation,
) -> Option<RelationMapping> {
    let mapping = match (parent, sibling, declared) {
        (EntityType::Credential, EntityType::Account, NestedRelation::PartOf) => RelationMapping {
            relation: RelationType::UsesCredential,
            main_to_nested: false,
        },
        (EntityType::AccessKey, EntityType::Credential, NestedRelation::PartOf) => {
            RelationMapping {
                relation: RelationType::PairsWith,
                main_to_nested: true,
            }
        }
        _ => relation_mapping(declared),
    };
    mapping.allows(parent, sibling).then_some(mapping)
}

/// 每个校验器相容的类型；`None` 表示对任何类型都相容。
fn validator_types(validator: &Validator) -> Option<&'static [EntityType]> {
    use EntityType as E;
    use Validator as V;
    Some(match validator {
        V::Luhn => &[E::BankCard],
        V::IdCard => &[E::IdCard],
        V::Uscc => &[E::Uscc],
        V::Ipv4 | V::Ipv6 => &[E::Ip, E::Cidr],
        V::Domain => &[
            E::Domain,
            E::Email,
            E::Url,
            E::Webhook,
            E::Service,
            E::ConnectionString,
            E::FileShare,
            E::CodeRepo,
            E::Certificate,
        ],
        V::Email => &[E::Email],
        V::Url => &[E::Url, E::Webhook],
        V::Mac => &[E::Mac],
        V::Phone => &[E::Phone],
        V::Port => &[E::Service],
        V::WebPath => &[E::WebPath, E::Url],
        V::Imei | V::Imsi | V::Iccid => &[E::MobileDeviceId],
        V::Mrz => &[E::IdDocument],
        V::Plate | V::Vin => &[E::VehicleId],
        V::Iban | V::Base58check | V::Bech32 | V::Eip55 => &[E::FinancialAccount],
        V::Bip39 | V::Bitlocker => &[E::Credential],
        V::Cve => &[E::Vulnerability],
        V::IcpProvince => &[E::FilingNumber],
        V::Purl => &[E::Product],
        V::SshPubkey => &[E::PublicKey],
        V::Spki => &[E::PublicKey, E::PrivateKey, E::Certificate],
        V::Jwt => &[E::Credential],
        V::AdminDivision => &[E::Address, E::Facility],
        V::PlatformId => &[E::AppId, E::AccessKey],
        // 通用形态的校验：对任何类型都相容。
        V::Uuid | V::Base32 | V::Base64 => return None,
    })
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::rulepack::ContextBoost;

    use super::*;

    fn rule() -> Rule {
        serde_json::from_value(serde_json::json!({
            "id": "r",
            "name": "n",
            "category": "custom",
            "severity": "info",
            "produces": "ip",
            "matcher": { "type": "regex", "pattern": "[0-9]+" }
        }))
        .expect("规则")
    }

    #[test]
    fn ext_005_static_rule_checks_cover_field_pairing_and_ranges() {
        assert!(static_rule_issues(&rule(), 0).is_empty());
        let mut bad = rule();
        bad.attributes = serde_json::from_value(
            serde_json::json!([{ "name": "zone" }, { "name": "zone", "value": "a", "group": "g" }]),
        )
        .expect("属性");
        bad.nested = serde_json::from_value(serde_json::json!([{ "type": "domain", "group": "g", "relation": "part_of", "attributes": [{ "name": "derived" }] }]))
            .expect("嵌套");
        bad.context = Some(ContextBoost {
            keywords: Vec::new(),
            required: Vec::new(),
            window: 10,
            weight: 0.0,
        });
        bad.confidence = Some(1.5);
        bad.max_len = Some(0);
        bad.min_entropy = Some(9.0);
        let fields: Vec<String> = static_rule_issues(&bad, 3)
            .into_iter()
            .filter_map(|issue| issue.field)
            .collect();
        assert_eq!(
            fields,
            [
                "rules[3].confidence",
                "rules[3].max_len",
                "rules[3].min_entropy",
                "rules[3].attributes[0]",
                "rules[3].attributes[1]",
                "rules[3].nested[0].attributes[0]",
                "rules[3].context",
            ]
        );
        assert!(
            static_rule_issues(&bad, 3)
                .iter()
                .all(|issue| issue.code == PackIssueCode::Schema
                    && issue.rule.as_deref() == Some("r"))
        );

        // 熵值下限：NaN、无穷与负数都拒；端点 0 与 8 可以
        for bad_entropy in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.5] {
            let mut entropy = rule();
            entropy.min_entropy = Some(bad_entropy);
            assert_eq!(
                static_rule_issues(&entropy, 0)
                    .into_iter()
                    .filter_map(|issue| issue.field)
                    .collect::<Vec<_>>(),
                ["rules[0].min_entropy"],
                "{bad_entropy}"
            );
        }
        for good_entropy in [0.0, 8.0, 3.5] {
            let mut entropy = rule();
            entropy.min_entropy = Some(good_entropy);
            assert!(static_rule_issues(&entropy, 0).is_empty(), "{good_entropy}");
        }

        let mut weight = rule();
        weight.context = Some(ContextBoost {
            keywords: vec!["k".into()],
            required: Vec::new(),
            window: 10,
            weight: 0.0,
        });
        assert_eq!(
            static_rule_issues(&weight, 0)[0].field.as_deref(),
            Some("rules[0].context.weight")
        );
        weight.context.as_mut().expect("context").weight = 0.2;
        assert!(static_rule_issues(&weight, 0).is_empty());

        let mut key_value = rule();
        key_value.matcher =
            serde_json::from_value(serde_json::json!({ "type": "key_value" })).expect("键值匹配器");
        assert_eq!(
            static_rule_issues(&key_value, 0)[0].field.as_deref(),
            Some("rules[0].matcher")
        );
        key_value.matcher = serde_json::from_value(
            serde_json::json!({ "type": "key_value", "keys": ["password"] }),
        )
        .expect("键值匹配器");
        assert!(static_rule_issues(&key_value, 0).is_empty());

        let mut bad_sibling = rule();
        bad_sibling.produces = Some(EntityType::Credential);
        bad_sibling.bind_siblings = serde_json::from_value(serde_json::json!([
            { "key": "host", "type": "url", "relation": "part_of" }
        ]))
        .expect("同级绑定");
        assert_eq!(
            static_rule_issues(&bad_sibling, 0)
                .into_iter()
                .filter_map(|issue| issue.field)
                .collect::<Vec<_>>(),
            ["rules[0].bind_siblings[0]"]
        );
    }

    #[test]
    fn ext_002_validator_and_nested_compatibility_tables() {
        use EntityType as E;
        use Validator as V;
        for (produces, validator, compatible) in [
            (E::BankCard, V::Luhn, true),
            (E::Ip, V::Luhn, false),
            (E::IdCard, V::IdCard, true),
            (E::Ip, V::Ipv4, true),
            (E::Cidr, V::Ipv6, true),
            (E::Domain, V::Ipv6, false),
            (E::Domain, V::Domain, true),
            (E::Email, V::Domain, true),
            (E::Email, V::Email, true),
            (E::Url, V::Url, true),
            (E::Webhook, V::Url, true),
            (E::ConnectionString, V::Url, false),
            (E::Service, V::Port, true),
            (E::Credential, V::Jwt, true),
            (E::Credential, V::Bip39, true),
            (E::PublicKey, V::SshPubkey, true),
            (E::PrivateKey, V::Spki, true),
            (E::FilingNumber, V::IcpProvince, true),
            (E::Product, V::Purl, true),
            (E::Credential, V::Base64, true),
            (E::Ip, V::Uuid, true),
        ] {
            assert_eq!(
                validator_compatible(Some(produces), &validator),
                compatible,
                "{produces:?} {validator:?}"
            );
        }
        // 只打标签的规则可以带任何校验器；没有 produces 的类型表之外也不限制通用校验器以外的组合。
        for validator in [V::Luhn, V::Uuid, V::Port] {
            assert!(validator_compatible(None, &validator));
        }
        // part_of 的方向是“嵌套提及 → 主提及”，points_to 与 served_by 是“主提及 → 嵌套提及”。
        assert!(nested_compatible(
            E::Url,
            E::Credential,
            NestedRelation::PartOf
        ));
        assert!(nested_compatible(E::Url, E::Domain, NestedRelation::PartOf));
        assert!(nested_compatible(
            E::Url,
            E::Service,
            NestedRelation::ServedBy
        ));
        assert!(nested_compatible(
            E::ConnectionString,
            E::Service,
            NestedRelation::PointsTo
        ));
        assert!(nested_compatible(
            E::ConnectionString,
            E::Database,
            NestedRelation::PointsTo
        ));
        assert!(nested_compatible(
            E::ConnectionString,
            E::Credential,
            NestedRelation::PartOf
        ));
        assert!(!nested_compatible(
            E::Url,
            E::Service,
            NestedRelation::PartOf
        ));
        assert!(!nested_compatible(E::Url, E::Url, NestedRelation::PartOf));
        assert!(!nested_compatible(
            E::Credential,
            E::Url,
            NestedRelation::PartOf
        ));
        assert!(!nested_compatible(
            E::Url,
            E::Domain,
            NestedRelation::ServedBy
        ));
        assert!(!nested_compatible(
            E::Url,
            E::Credential,
            NestedRelation::ServedBy
        ));
        assert_eq!(
            sibling_relation(E::Credential, E::Account, NestedRelation::PartOf)
                .map(|mapping| mapping.relation),
            Some(RelationType::UsesCredential)
        );
        assert_eq!(
            sibling_relation(E::AccessKey, E::Credential, NestedRelation::PartOf)
                .map(|mapping| mapping.relation),
            Some(RelationType::PairsWith)
        );
        assert_eq!(
            sibling_relation(E::Credential, E::Url, NestedRelation::PartOf),
            None
        );
    }
}
