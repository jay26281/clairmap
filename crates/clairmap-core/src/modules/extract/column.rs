//! 单行表头的程序核对（D117）。列类型来自模型，值只从 IR 或已有规则提及取得。

use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rulepack::Validator;
use clairmap_rules::validate::check;

/// 确定性或秘密类不由表头带出；这些列可以给已有规则命中提供类型线索。
pub(crate) fn soft_type(label: &str) -> Option<EntityType> {
    match label {
        "person" => Some(EntityType::Person),
        "department" => Some(EntityType::Department),
        "organization" => Some(EntityType::Organization),
        "business_system" => Some(EntityType::BusinessSystem),
        "host" => Some(EntityType::Host),
        _ => None,
    }
}

fn loose_name(value: &str) -> bool {
    (2..=80).contains(&value.chars().count())
        && value.chars().any(char::is_alphabetic)
        && value
            .chars()
            .all(|ch| ch.is_alphanumeric() || " ·()（）&.-_".contains(ch))
        && !matches!(
            value.to_ascii_lowercase().as_str(),
            "null"
                | "none"
                | "unknown"
                | "test"
                | "todo"
                | "true"
                | "false"
                | "无"
                | "未知"
                | "默认"
                | "其他"
                | "未填写"
        )
}

fn person(value: &str) -> bool {
    let han = |ch| matches!(ch, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}');
    if (2..=4).contains(&value.chars().count()) && value.chars().all(han) {
        return ![
            "系统",
            "公司",
            "集团",
            "部门",
            "中心",
            "学院",
            "管理",
            "运维",
            "测试",
            "管理员",
            "联系人",
            "负责人",
            "用户",
            "姓名",
        ]
        .iter()
        .any(|word| value.contains(word));
    }
    let parts: Vec<_> = value.split_whitespace().collect();
    (2..=4).contains(&parts.len())
        && parts.iter().all(|part| {
            part.chars().any(char::is_alphabetic)
                && part
                    .chars()
                    .all(|ch| ch.is_alphabetic() || ch == '-' || ch == '\'')
                && part.chars().next().is_some_and(char::is_uppercase)
        })
}

/// 样例全过才自动采用；采用后的每个单元格还独立核对。宁留空，不把列型强加给混合内容。
pub(crate) fn column_value_fits(label: &str, raw: &str) -> bool {
    let value = raw.trim();
    if value.is_empty() || value.len() > 512 {
        return false;
    }
    match label {
        "person" => loose_name(value) && person(value),
        "department" => {
            loose_name(value)
                && (["部", "处", "室", "科", "中心", "组", "局", "办", "队"]
                    .iter()
                    .any(|s| value.ends_with(s))
                    || ["department", "division", "office"]
                        .iter()
                        .any(|s| value.to_ascii_lowercase().contains(s)))
        }
        "organization" => {
            loose_name(value)
                && ([
                    "公司", "集团", "银行", "局", "院", "大学", "医院", "协会", "所", "厂",
                ]
                .iter()
                .any(|s| value.ends_with(s))
                    || ["ltd", "inc", "bank", "corp", "university"]
                        .iter()
                        .any(|s| value.to_ascii_lowercase().contains(s)))
        }
        "business_system" => loose_name(value),
        "host" => {
            loose_name(value)
                && value.is_ascii()
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                && (value.contains('-') || value.bytes().any(|b| b.is_ascii_digit()))
        }
        "phone" => check(&Validator::Phone, value),
        "email" => check(&Validator::Email, value),
        "id_card" => check(&Validator::IdCard, value),
        "bank_card" => check(&Validator::Luhn, value),
        "domain" => check(&Validator::Domain, value),
        "ip" => check(&Validator::Ipv4, value) || check(&Validator::Ipv6, value),
        "url" => check(&Validator::Url, value),
        "mac" => check(&Validator::Mac, value),
        "record_number" => {
            (4..=64).contains(&value.len())
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                && value.bytes().any(|b| b.is_ascii_digit())
        }
        _ => false,
    }
}
