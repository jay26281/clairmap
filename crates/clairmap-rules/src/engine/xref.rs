//! 账号描述的区间、封闭词表与匹配键归一（ADR-0054 D191）。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use clairmap_contracts::common::Span;
use clairmap_contracts::ontology::{AttributePair, EntityType, MentionPart};
use serde::Deserialize;

use super::{CandidateMention, structure::RECORD_GROUP};
use crate::canon::{self, CanonInput, Scope};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountClass {
    AppConnection,
    DbApplication,
    DbAdmin,
    AppAdmin,
    Os,
}

impl AccountClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AppConnection => "app_connection",
            Self::DbApplication => "db_application",
            Self::DbAdmin => "db_admin",
            Self::AppAdmin => "app_admin",
            Self::Os => "os",
        }
    }

    pub(super) fn apply_attributes(self, attributes: &mut Vec<AttributePair>) {
        let kind = match self {
            Self::AppConnection | Self::DbApplication | Self::DbAdmin => "database",
            Self::AppAdmin => "application",
            Self::Os => "os",
        };
        attributes.retain(|attribute| attribute.name != "account_kind");
        attributes.push(AttributePair {
            name: "account_kind".into(),
            value: kind.into(),
        });
        if matches!(self, Self::DbAdmin | Self::AppAdmin) {
            attributes.retain(|attribute| attribute.name != "privileged");
            attributes.push(AttributePair {
                name: "privileged".into(),
                value: "true".into(),
            });
        }
    }
}

/// 描述只随匹配结果在内存中传递。区间指原始 IR，归一与 HMAC 不改变区间。
#[derive(Clone, PartialEq)]
pub struct DescriptionSlot {
    pub part: MentionPart,
    pub text: String,
}

impl DescriptionSlot {
    pub(super) fn new(block_id: &str, text: &str, start: usize, end: usize) -> Option<Self> {
        let raw = text.get(start..end)?;
        let value = raw.trim();
        if value.is_empty() {
            return None;
        }
        let start = start + raw.len() - raw.trim_start().len();
        Some(Self {
            part: MentionPart {
                block_id: block_id.into(),
                span: Span {
                    start: start as u32,
                    end: (start + value.len()) as u32,
                },
            },
            text: value.into(),
        })
    }
}

#[derive(Clone, Default, PartialEq)]
pub struct AccountDescription {
    pub target: Option<DescriptionSlot>,
    pub class: Option<(AccountClass, DescriptionSlot)>,
    pub purpose: Option<DescriptionSlot>,
}

impl AccountDescription {
    pub(super) fn is_empty(&self) -> bool {
        self.target.is_none() && self.class.is_none() && self.purpose.is_none()
    }
}

#[derive(Deserialize)]
struct Vocabulary {
    excluded_names: BTreeSet<String>,
    classes: BTreeMap<AccountClass, Vec<String>>,
}

static VOCABULARY: LazyLock<Vocabulary> = LazyLock::new(|| {
    toml::from_str(include_str!("../../data/xref.toml")).expect("账号描述词表有效")
});

pub(super) fn account_class(raw: &str) -> Option<AccountClass> {
    static CLASSES: LazyLock<BTreeMap<String, AccountClass>> = LazyLock::new(|| {
        VOCABULARY
            .classes
            .iter()
            .flat_map(|(&class, forms)| {
                forms.iter().map(move |form| (normalize_class(form), class))
            })
            .collect()
    });
    CLASSES.get(&normalize_class(raw)).copied()
}

fn normalize_class(raw: &str) -> String {
    super::normalize::normalize_term(raw)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

pub fn is_internal(name: &str) -> bool {
    name.starts_with("_xref_")
}

/// 逐个记录核对去重后的账号提及。候选截断时不能断定记录中只有一个账号。
pub(super) fn finish_accounts(mentions: &mut [CandidateMention], truncated: bool) {
    if !mentions
        .iter()
        .any(|m| m.entity_type == EntityType::Account && m.description.is_some())
    {
        return;
    }
    let mut records = BTreeMap::new();
    for (index, mention) in mentions.iter().enumerate() {
        if mention.entity_type != EntityType::Account {
            continue;
        }
        if let Some(group) = mention
            .attributes
            .iter()
            .find(|attr| attr.name == RECORD_GROUP)
        {
            records
                .entry(group.value.clone())
                .and_modify(|slot| *slot = None)
                .or_insert(Some(index));
        }
    }
    for (index, mention) in mentions.iter_mut().enumerate() {
        if mention.entity_type != EntityType::Account || mention.description.is_none() {
            continue;
        }
        let group = mention
            .attributes
            .iter()
            .find(|attr| attr.name == RECORD_GROUP);
        let unique = !truncated
            && group.is_some_and(|group| records.get(&group.value) == Some(&Some(index)));
        if !unique {
            mention.description = None;
        } else if let Some((class, _)) = mention
            .description
            .as_ref()
            .and_then(|description| description.class.as_ref())
        {
            class.apply_attributes(&mut mention.attributes);
        }
    }
}

pub fn name_allowed(normalized: &str) -> bool {
    !normalized.is_empty()
        && normalized.chars().count() <= 64
        && !normalized.chars().all(char::is_numeric)
        && !VOCABULARY.excluded_names.contains(normalized)
}

pub fn target_service(text: &str) -> Option<String> {
    let (host, port) = text.rsplit_once(':')?;
    if port.bytes().all(|byte| byte == b'0') {
        return None;
    }
    let host = if host.contains(':') {
        host.strip_prefix('[')?.strip_suffix(']')?
    } else {
        host
    };
    canon::canonical(
        EntityType::Service,
        &CanonInput {
            raw: port,
            scope: Scope::Known(host),
            worker_fingerprint: None,
        },
    )
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_001_xref_service_reuses_the_service_canonical_value() {
        assert_eq!(
            target_service("192.0.2.7:5432").as_deref(),
            Some("192.0.2.7:5432/tcp")
        );
        assert!(target_service("db.example.com:65536").is_none());
        assert!(target_service("db.example.com:+443").is_none());
    }

    #[test]
    fn ext_012_xref_account_class_applies_only_the_defined_attributes() {
        for (label, class, kind, privileged) in [
            ("应用连接用户", "app_connection", "database", false),
            ("数据库应用账号", "db_application", "database", false),
            ("ｄｂａ　账号", "db_admin", "database", true),
            ("系统管理员账号", "app_admin", "application", true),
            ("主机账号", "os", "os", false),
        ] {
            let account_class = account_class(label).expect("词表内的账号类型");
            assert_eq!(account_class.as_str(), class);
            let mut attributes = Vec::new();
            account_class.apply_attributes(&mut attributes);
            assert!(
                attributes
                    .iter()
                    .any(|a| a.name == "account_kind" && a.value == kind)
            );
            assert_eq!(
                attributes
                    .iter()
                    .any(|a| a.name == "privileged" && a.value == "true"),
                privileged
            );
        }
        for label in ["只读账号", "应用账号", "运维账号"] {
            assert!(account_class(label).is_none());
        }
    }
}
