//! 随程序内嵌的内置规则包、词典、平台注册表与属性词表（ADR-0039 D96 第 6 点、D97 第 2 点）。
//!
//! 全部用 `include_str!` 内嵌进程序，随程序版本发布；之后数据轨道只改自己的数据文件内容，不改本文件。
//! 内置包不需要签名；`clairmap.` 前缀的包 ID 留给官方。
//!
//! 步骤 0 的状态：13 个规则包都是零条规则的合法包，词典、注册表与词表是空表（s8-a2 填词表，s8-b2 填注册表与词典，
//! s8-a5 / s8-b1 / s8-b3 填规则包）。

/// 内置规则包：（文件名，TOML 文本）。包 ID 是文件名去掉 `.rules.toml`。
pub fn packs() -> &'static [(&'static str, &'static str)] {
    &[
        (
            "clairmap.network.rules.toml",
            include_str!("../packs/clairmap.network.rules.toml"),
        ),
        (
            "clairmap.identity.rules.toml",
            include_str!("../packs/clairmap.identity.rules.toml"),
        ),
        (
            "clairmap.finance.rules.toml",
            include_str!("../packs/clairmap.finance.rules.toml"),
        ),
        (
            "clairmap.credential.rules.toml",
            include_str!("../packs/clairmap.credential.rules.toml"),
        ),
        (
            "clairmap.org.rules.toml",
            include_str!("../packs/clairmap.org.rules.toml"),
        ),
        (
            "clairmap.web.rules.toml",
            include_str!("../packs/clairmap.web.rules.toml"),
        ),
        (
            "clairmap.mobile.rules.toml",
            include_str!("../packs/clairmap.mobile.rules.toml"),
        ),
        (
            "clairmap.system.rules.toml",
            include_str!("../packs/clairmap.system.rules.toml"),
        ),
        (
            "clairmap.cloud.rules.toml",
            include_str!("../packs/clairmap.cloud.rules.toml"),
        ),
        (
            "clairmap.device.rules.toml",
            include_str!("../packs/clairmap.device.rules.toml"),
        ),
        (
            "clairmap.config.rules.toml",
            include_str!("../packs/clairmap.config.rules.toml"),
        ),
        (
            "clairmap.examples.rules.toml",
            include_str!("../packs/clairmap.examples.rules.toml"),
        ),
        (
            "clairmap.preview.rules.toml",
            include_str!("../packs/clairmap.preview.rules.toml"),
        ),
    ]
}

/// 内置词典：（文件名，TOML 文本）。词典 ID 是文件名去掉 `.dict.toml`。
pub fn dictionaries() -> &'static [(&'static str, &'static str)] {
    &[
        (
            "clairmap.exclusion.dict.toml",
            include_str!("../data/dict/clairmap.exclusion.dict.toml"),
        ),
        (
            "clairmap.public-suffix.dict.toml",
            include_str!("../data/dict/clairmap.public-suffix.dict.toml"),
        ),
        (
            "clairmap.weak-password.dict.toml",
            include_str!("../data/dict/clairmap.weak-password.dict.toml"),
        ),
        (
            "clairmap.platform-owned.dict.toml",
            include_str!("../data/dict/clairmap.platform-owned.dict.toml"),
        ),
        (
            "clairmap.region.dict.toml",
            include_str!("../data/dict/clairmap.region.dict.toml"),
        ),
        (
            "clairmap.product-alias.dict.toml",
            include_str!("../data/dict/clairmap.product-alias.dict.toml"),
        ),
        (
            "clairmap.sensitive-path.dict.toml",
            include_str!("../data/dict/clairmap.sensitive-path.dict.toml"),
        ),
        (
            "clairmap.internal-suffix.dict.toml",
            include_str!("../data/dict/clairmap.internal-suffix.dict.toml"),
        ),
        (
            "clairmap.threat.dict.toml",
            include_str!("../data/dict/clairmap.threat.dict.toml"),
        ),
    ]
}

/// 平台注册表（`registry.toml`）。
pub fn registry() -> &'static str {
    include_str!("../data/registry.toml")
}

/// 属性词表（`vocab.toml`）。
pub fn vocabulary() -> &'static str {
    include_str!("../data/vocab.toml")
}

/// 随发行版内置的状态摘要所用的装配版本和材料。
pub fn status_input_digest() -> [u8; 32] {
    use crate::engine::fingerprint::{
        ARBITRATION_SUPPORT_REV, CONTEXTUAL_PASSWORDS_DOMAIN, RELAX_DOMAIN, STRUCT_DIGEST_REV,
    };
    use clairmap_contracts::ontology::{CANON_VERSION, ONTOLOGY_REVISION};
    use sha2::{Digest, Sha256};

    let mut hash = Sha256::new();
    for revision in [
        crate::ENGINE_VERSION,
        crate::ENGINE_REVISION,
        CANON_VERSION,
        ONTOLOGY_REVISION,
    ] {
        hash.update(revision.to_be_bytes());
    }
    let mut feed = |text: &str| {
        hash.update((text.len() as u64).to_be_bytes());
        hash.update(text.as_bytes());
    };
    for marker in [
        ARBITRATION_SUPPORT_REV,
        STRUCT_DIGEST_REV,
        RELAX_DOMAIN,
        CONTEXTUAL_PASSWORDS_DOMAIN,
    ] {
        feed(marker);
    }
    for (name, text) in packs().iter().chain(dictionaries()) {
        feed(name);
        feed(text);
    }
    feed(registry());
    feed(vocabulary());
    hash.finalize().into()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use clairmap_contracts::dictionary::{Dictionary, PlatformRegistry, Vocabulary};
    use clairmap_contracts::rulepack::{RULE_PACK_VERSION, RulePack};

    use super::*;
    use crate::pack::{LoadLimits, parse_pack, sibling_relation};

    /// 内置的每个文件都能按契约解析；包 ID 与文件名一致；ID 都以 `clairmap.` 开头且互不重复。
    #[test]
    fn ext_005_builtin_files_parse() {
        let mut ids = BTreeSet::new();
        assert_eq!(packs().len(), 13, "ADR-0039 D96 第 6 点的 13 个内置包");
        for (file, text) in packs() {
            let pack: RulePack = toml::from_str(text)
                .unwrap_or_else(|error| panic!("{file} 不能按契约解析：{error}"));
            let expected_id = file
                .strip_suffix(".rules.toml")
                .unwrap_or_else(|| panic!("{file} 的文件名应以 .rules.toml 结尾"));
            assert_eq!(pack.id, expected_id, "{file} 的包 ID 与文件名不一致");
            assert!(pack.id.starts_with("clairmap."), "{}", pack.id);
            assert!(ids.insert(pack.id.clone()), "包 ID 重复：{}", pack.id);
            assert_eq!(pack.format_version, RULE_PACK_VERSION, "{file}");
            let version = match pack.id.as_str() {
                "clairmap.credential" => "1.0.1",
                "clairmap.mobile" => "1.1.0",
                _ => "1.0.0",
            };
            assert_eq!(pack.version, version, "{file}");
            assert!(pack.signature.is_none(), "内置包不需要签名：{file}");
            // 加载入口（s8-a2 扩展）同样能解析它，且不超内置限额。
            let again = parse_pack(text, &LoadLimits::BUILTIN)
                .unwrap_or_else(|issue| panic!("{file} 加载失败：{issue:?}"));
            assert!(again == pack, "{file} 两次解析应一致");
        }

        let mut dict_ids = BTreeSet::new();
        for (file, text) in dictionaries() {
            let dict: Dictionary = toml::from_str(text)
                .unwrap_or_else(|error| panic!("{file} 不能按契约解析：{error}"));
            let expected_id = file
                .strip_suffix(".dict.toml")
                .unwrap_or_else(|| panic!("{file} 的文件名应以 .dict.toml 结尾"));
            assert_eq!(dict.id, expected_id, "{file} 的词典 ID 与文件名不一致");
            assert!(dict.id.starts_with("clairmap."), "{}", dict.id);
            assert!(
                dict_ids.insert(dict.id.clone()),
                "词典 ID 重复：{}",
                dict.id
            );
            assert_eq!(
                dict.format_version,
                clairmap_contracts::dictionary::DICTIONARY_VERSION
            );
            assert!(dict.signature.is_none(), "内置词典不需要签名：{file}");
        }
        // 每个内置词典的用途与文件名对应。
        let kinds: Vec<(String, String)> = dictionaries()
            .iter()
            .map(|(file, text)| {
                let dict: Dictionary = toml::from_str(text).expect("词典");
                (
                    file.trim_start_matches("clairmap.")
                        .trim_end_matches(".dict.toml")
                        .replace('-', "_"),
                    serde_json::to_value(dict.kind)
                        .expect("序列化")
                        .as_str()
                        .expect("文本")
                        .to_string(),
                )
            })
            .collect();
        for (from_name, kind) in &kinds {
            assert_eq!(from_name, kind, "文件名与 kind 对应");
        }

        let registry: PlatformRegistry =
            toml::from_str(registry()).expect("平台注册表能按契约解析");
        assert_eq!(
            registry.format_version,
            clairmap_contracts::dictionary::PLATFORM_REGISTRY_VERSION
        );
        let vocabulary: Vocabulary = toml::from_str(vocabulary()).expect("词表能按契约解析");
        assert_eq!(
            vocabulary.format_version,
            clairmap_contracts::dictionary::VOCABULARY_VERSION
        );
    }

    #[test]
    fn ext_012_builtin_sibling_bindings_have_ontology_endpoints() {
        for (file, text) in packs() {
            let pack: RulePack = toml::from_str(text).expect("内置包可以解析");
            for (rule_index, rule) in pack.rules.iter().enumerate() {
                for (binding_index, binding) in rule.bind_siblings.iter().enumerate() {
                    let parent = rule.produces.expect("同级绑定规则必须声明父类型");
                    assert!(
                        sibling_relation(parent, binding.entity_type, binding.relation).is_some(),
                        "{file} rules[{rule_index}].bind_siblings[{binding_index}] 的端点不在本体表"
                    );
                }
            }
        }
    }
}
