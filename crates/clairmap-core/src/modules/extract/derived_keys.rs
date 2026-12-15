//! 提交严格提及时用项目 ID 密钥生成匹配键。账号描述的原文不经持久化层。

use std::borrow::Cow;

use unicode_normalization::UnicodeNormalization;

use clairmap_contracts::ontology::{AttributePair, CANON_VERSION, EntityType};
use clairmap_rules::engine::{
    CandidateMention,
    xref::{self, AccountDescription, DescriptionSlot},
};

use crate::infra::{db::hex_lower, ids::HmacIds};

const WIREGUARD_RULE: &str = "clairmap.credential/cred.private-key-wireguard";
const WIREGUARD_FIELD_RULE: &str = "clairmap.credential/cred.config-private-key-wireguard";

pub(super) fn prepare<'a>(
    mut mentions: Cow<'a, [CandidateMention]>,
    ids: &HmacIds,
) -> Cow<'a, [CandidateMention]> {
    if !mentions
        .iter()
        .any(|mention| mention.description.is_some() || wireguard(mention))
    {
        return mentions;
    }
    for mention in mentions.to_mut() {
        if let Some(description) = mention.description.take() {
            encode(&description, &mut mention.attributes, ids);
        }
        if wireguard(mention)
            && let Ok(mac) = ids.labelled("secret", &[b"wireguard", mention.raw.as_bytes()])
        {
            mention.normalized = Some(format!("wireguard:hmac-sha256:{}", hex_lower(&mac)));
            mention.canon_v = Some(CANON_VERSION);
            mention
                .attributes
                .retain(|attribute| attribute.name != "canon_pending");
        }
    }
    mentions
}

fn wireguard(mention: &CandidateMention) -> bool {
    matches!(mention.rule.as_str(), WIREGUARD_RULE | WIREGUARD_FIELD_RULE)
        && mention.entity_type == EntityType::PrivateKey
        && !mention.partial
        && mention.normalized.is_none()
}

fn encode(description: &AccountDescription, attributes: &mut Vec<AttributePair>, ids: &HmacIds) {
    let mut write = |name: &str, value: String| {
        attributes.push(AttributePair {
            name: name.into(),
            value,
        })
    };
    let key = |kind: &'static [u8], value: &str| {
        ids.labelled("xref", &[kind, value.as_bytes()])
            .ok()
            .map(|bytes| hex_lower(&bytes))
    };
    let part = |slot: &DescriptionSlot| serde_json::to_string(&slot.part).expect("区间可以序列化");

    if let Some(target) = &description.target {
        let value = xref_norm(&target.text);
        let service = xref::target_service(&value).and_then(|service| {
            ids.entity_id(EntityType::Service, CANON_VERSION, &service)
                .ok()
        });
        if let Some(id) = service {
            write("_xref_target", format!("service:{id}"));
        } else if xref::name_allowed(&value)
            && let Some(name) = key(b"name", &value)
        {
            write("_xref_target", format!("name:{name}"));
        }
        write("_xref_target_span", part(target));
    }
    if let Some((class, slot)) = &description.class {
        write("_xref_class", class.as_str().into());
        write("_xref_class_span", part(slot));
    }
    if let Some(purpose) = &description.purpose {
        let value = xref_norm(&purpose.text);
        if !value.is_empty()
            && let Some(value) = key(b"purpose", &value)
        {
            write("_xref_purpose", value);
        }
        write("_xref_purpose_span", part(purpose));
    }
}

/// 按默认 Unicode 大小写折叠比较，限定于 NFKC 后的字符。
fn fold(ch: char, output: &mut String) {
    match ch {
        '\u{0131}' | '\u{13a0}'..='\u{13f5}' => output.push(ch),
        '\u{13f8}'..='\u{13fd}' | '\u{ab70}'..='\u{abbf}' => output.extend(ch.to_uppercase()),
        '\u{1e9e}' => output.push_str("ss"),
        _ => output.extend(ch.to_uppercase().flat_map(char::to_lowercase)),
    }
}

/// 全半角等兼容字符归一，成对引号与首尾空白去掉，内部空白折成一格。
fn xref_norm(raw: &str) -> String {
    let mut folded = String::with_capacity(raw.len());
    for ch in raw.nfkc() {
        fold(ch, &mut folded);
    }
    let mut value = folded.trim();
    while let Some(unquoted) = strip_paired_quotes(value) {
        value = unquoted.trim();
    }
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_paired_quotes(text: &str) -> Option<&str> {
    let first = text.chars().next()?;
    let last = match first {
        '"' | '\'' => first,
        '“' => '”',
        '‘' => '’',
        '「' => '」',
        '『' => '』',
        '«' => '»',
        _ => return None,
    };
    text.strip_prefix(first)?.strip_suffix(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_001_xref_keys_use_exact_normalization() {
        assert_eq!(xref_norm(" “ ＡＢＣ　Straße ” "), "abc strasse");
        assert_eq!(xref_norm(" ΙΣ\tⅣ "), "ισ iv");
        assert!(!xref::name_allowed(&xref_norm(" “生产库” ")));
        assert!(!xref::name_allowed(&xref_norm(" １２３ ")));
        assert_ne!(xref_norm("store"), xref_norm("store-test"));
    }
}
