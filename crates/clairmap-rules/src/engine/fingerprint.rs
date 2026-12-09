//! 规则集指纹（ADR-0039 D93 第 6 点）与 YARA 规则集摘要（D92 第 4 点）。
//!
//! 指纹是 SHA-256，覆盖按固定顺序逐行排列的组成清单（每行以 `\n` 结束，字段之间不加分隔符以外的字符）：
//!
//! ```text
//! engine=<ENGINE_VERSION>
//! engine_rev=<ENGINE_REVISION>
//! arbitration_support_rev=1
//! struct_digest_rev=1
//! canon_v=<CANON_VERSION>
//! ontology_revision=<ONTOLOGY_REVISION>
//! pack=<包 ID>@<包版本>#<包的结构摘要>        （启用的包，按包 ID 的字节序）
//! disabled=<停用的包或规则>                    （实际生效的停用项，字节序）
//! dict=<词典 ID>@<词典版本>#<词典的结构摘要>   （按词典 ID 的字节序）
//! registry=<版本>#<结构摘要>                   （没有注册表时是 registry=-）
//! vocab=<版本>#<结构摘要>
//! ```
//!
//! 结构摘要（[`pack::struct_digest`]）对递归排序对象键的紧凑 JSON 求 SHA-256。注释、空白与构建特性不改变指纹。
//! `ENGINE_VERSION` 进入提及 ID，只在区间语义整体变化时才升；引擎的匹配逻辑修正后不改提及 ID、
//! 但旧结果需要重抽，这时升 `ENGINE_REVISION`。

use sha2::{Digest, Sha256};

use crate::engine::YaraRuleRef;
use crate::pack::struct_digest;
use crate::{ENGINE_ID, ENGINE_REVISION, ENGINE_VERSION};

use clairmap_contracts::ontology::{CANON_VERSION, ONTOLOGY_REVISION};

/// 参与指纹的组成。
pub(crate) struct FingerprintInput {
    /// 启用的包：ID、版本、结构摘要。
    pub packs: Vec<(String, String, [u8; 32])>,
    /// 实际生效的停用项。
    pub disabled: Vec<String>,
    /// 词典：ID、版本、结构摘要。
    pub dictionaries: Vec<(String, String, [u8; 32])>,
    /// 平台注册表的版本与结构摘要。
    pub registry: Option<(String, [u8; 32])>,
    /// 词表的版本与结构摘要。
    pub vocabulary: (String, [u8; 32]),
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn fingerprint(input: &FingerprintInput) -> [u8; 32] {
    let mut lines = String::new();
    let mut line = |text: &str| {
        lines.push_str(text);
        lines.push('\n');
    };
    line(&format!("engine={ENGINE_VERSION}"));
    line(&format!("engine_rev={ENGINE_REVISION}"));
    // 需要重抽才会产生受控仲裁提示；不改提及 ID 的引擎版本。
    line("arbitration_support_rev=1");
    // 摘要格式换代：两种旧构建的抽取结果都只需重抽一次，不改变提及 ID。
    line("struct_digest_rev=1");
    line(&format!("canon_v={CANON_VERSION}"));
    line(&format!("ontology_revision={ONTOLOGY_REVISION}"));
    let mut packs = input.packs.clone();
    packs.sort();
    for (id, version, digest) in &packs {
        line(&format!("pack={id}@{version}#{}", hex(digest)));
    }
    let mut disabled = input.disabled.clone();
    disabled.sort();
    for entry in &disabled {
        line(&format!("disabled={entry}"));
    }
    let mut dictionaries = input.dictionaries.clone();
    dictionaries.sort();
    for (id, version, digest) in &dictionaries {
        line(&format!("dict={id}@{version}#{}", hex(digest)));
    }
    match &input.registry {
        Some((version, digest)) => line(&format!("registry={version}#{}", hex(digest))),
        None => line("registry=-"),
    }
    line(&format!(
        "vocab={}#{}",
        input.vocabulary.0,
        hex(&input.vocabulary.1)
    ));
    Sha256::digest(lines.as_bytes()).into()
}

/// 规则集指纹需要的各部分摘要：调用方给数据，这里算摘要。
pub(crate) fn vocabulary_part(
    vocabulary: &clairmap_contracts::dictionary::Vocabulary,
) -> (String, [u8; 32]) {
    (vocabulary.version.clone(), struct_digest(vocabulary))
}

pub(crate) fn registry_part(
    registry: &clairmap_contracts::dictionary::PlatformRegistry,
) -> (String, [u8; 32]) {
    (registry.version.clone(), struct_digest(registry))
}

pub(crate) fn dictionary_part(
    dictionary: &clairmap_contracts::dictionary::Dictionary,
) -> (String, String, [u8; 32]) {
    (
        dictionary.id.clone(),
        dictionary.version.clone(),
        struct_digest(dictionary),
    )
}

/// YARA 规则集的摘要：按引用排序后逐条把引用、包版本、标签、源码长度与源码喂给 SHA-256（长度写成十进制文本，
/// 各字段之间用换行分开，所以拼接不会有歧义）。没有 YARA 规则时是 `None`。
pub(crate) fn yara_digest(rules: &[YaraRuleRef]) -> Option<[u8; 32]> {
    if rules.is_empty() {
        return None;
    }
    let mut hash = Sha256::new();
    hash.update(ENGINE_ID.as_bytes());
    for rule in rules {
        hash.update(b"\nrule=");
        hash.update(rule.reference.as_bytes());
        hash.update(b"\nversion=");
        hash.update(rule.pack_version.as_bytes());
        hash.update(b"\ntags=");
        hash.update(rule.tags.join(",").as_bytes());
        hash.update(b"\nsource_len=");
        hash.update(rule.source.len().to_string().as_bytes());
        hash.update(b"\n");
        hash.update(rule.source.as_bytes());
    }
    Some(hash.finalize().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> FingerprintInput {
        FingerprintInput {
            packs: vec![
                ("example.b".into(), "1.0.0".into(), [2; 32]),
                ("example.a".into(), "2.0.0".into(), [1; 32]),
            ],
            disabled: vec!["example.a/r".into()],
            dictionaries: vec![("example.dict".into(), "1.0.0".into(), [3; 32])],
            registry: None,
            vocabulary: ("1.0.0".into(), [4; 32]),
        }
    }

    // 用独立的 Python 紧凑排序 JSON 和 SHA-256 计算；含嵌套规则对象、非 ASCII、转义及小数。
    #[test]
    fn ext_005_ruleset_fingerprint_matches_golden_bytes() {
        use crate::engine::{RulesetInput, compile};
        use crate::pack::{LoadLimits, PackOrigin, parse_pack};
        use clairmap_contracts::dictionary::Vocabulary;

        let pack = parse_pack(
            r#"
format_version = 1
id = "example.fingerprint"
name = '规则"包'
version = "1.0.0"

[[rules]]
id = "ip"
name = "地址"
category = "network"
severity = "low"
confidence = 0.625
produces = "ip"

[rules.matcher]
type = "regex"
pattern = "192[.]0[.]2[.]1"
"#,
            &LoadLimits::USER,
        )
        .expect("加载金标准包");
        let vocabulary = Vocabulary {
            format_version: 1,
            version: "1.0.0".into(),
            attributes: Vec::new(),
            tags: Vec::new(),
        };
        let (ruleset, report) = compile(RulesetInput {
            packs: vec![(pack, PackOrigin::Imported { signed: false })],
            disabled: &Default::default(),
            dictionaries: Vec::new(),
            registry: None,
            vocabulary: &vocabulary,
            limits_user: LoadLimits::USER,
        });
        assert!(report.errors.is_empty(), "金标准规则必须加载");
        assert_eq!(
            hex(&ruleset.fingerprint()),
            "1ac00e3dfdad9da58c28550985a5cc50c22190bde933b1fe1c6d87dc29bd6fcd"
        );
    }

    #[test]
    fn ext_005_fingerprint_is_order_independent_and_covers_every_part() {
        let base = fingerprint(&input());
        let mut reordered = input();
        reordered.packs.reverse();
        assert_eq!(fingerprint(&reordered), base, "包的顺序不影响指纹");
        let mut changed = input();
        changed.packs[1].1 = "2.0.1".into();
        assert_ne!(fingerprint(&changed), base, "包版本");
        let mut changed = input();
        changed.packs[0].2 = [9; 32];
        assert_ne!(fingerprint(&changed), base, "包内容");
        let mut changed = input();
        changed.disabled.clear();
        assert_ne!(fingerprint(&changed), base, "停用清单");
        let mut changed = input();
        changed.dictionaries.clear();
        assert_ne!(fingerprint(&changed), base, "词典");
        let mut changed = input();
        changed.registry = Some(("1.0.0".into(), [7; 32]));
        assert_ne!(fingerprint(&changed), base, "注册表");
        let mut changed = input();
        changed.vocabulary.0 = "1.0.1".into();
        assert_ne!(fingerprint(&changed), base, "词表");
    }
}
