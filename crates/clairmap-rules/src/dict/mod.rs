//! 词典与平台注册表：加载、限额、索引与匹配键（ADR-0039 D97；EXT-001、EXT-013）。
//!
//! - [`parse_dictionary`]：词典级检查（大小、语法、Schema、格式版本、ID 形态）；[`check_dictionary`] 词条级检查
//!   （限额、写法、重复词条、词表），有问题的词条不进索引；
//! - [`Dictionaries`]：生效的词典按用途建的查找表（[`build`]），加上编译好的平台注册表（[`Registry`]）；
//! - [`match_keys`]：纯函数，给出匹配键，**不改规范值**；词典与注册表都不进提及 ID；
//! - [`exclusion`]：排除表的条目格式（s8-b3 填数据）。
//!
//! 词典只产出匹配键与合并建议（D97 第 4 点）；引擎只在收尾草稿时读注册表加属性
//! （[`Dictionaries::annotate`]），别的环节不读词典。带值的类型刻意不实现 `Debug`（LOG-004：弱口令表的词条是口令）。

mod exclusion;
mod index;
mod load;
mod registry;
mod suffix;

use std::cmp::Ordering;
use std::collections::BTreeMap;

use clairmap_contracts::dictionary::Dictionary;

pub use exclusion::{ExclusionEntry, ExclusionMode, ExclusionVerdict};
pub(crate) use index::build;
pub use index::{DictHit, Dictionaries, MatchKey, kind, match_keys};
pub use load::{DictLimits, parse_dictionary};
pub use registry::{Identifier, PlatformEntry, Registry};

/// 同一 ID 的词典只留版本最高的那一份，按 ID 排序（D97 第 2 点：全局与项目两级合并时用，引擎装配时也用）。
/// 版本相同时**后面的赢**：调用方按内置、全局、项目的顺序给出，层级更具体的那一份生效。
pub fn select_dictionaries(dictionaries: &[Dictionary]) -> BTreeMap<String, Dictionary> {
    let mut selected: BTreeMap<String, Dictionary> = BTreeMap::new();
    for dictionary in dictionaries {
        match selected.get(&dictionary.id) {
            Some(current)
                if version_cmp(&current.version, &dictionary.version) == Ordering::Greater => {}
            _ => {
                selected.insert(dictionary.id.clone(), dictionary.clone());
            }
        }
    }
    selected
}

/// 语义化版本的大致比较：按 `.`、`-`、`+` 分段，数字段按数值比较，其余按文本比较。
pub fn version_cmp(left: &str, right: &str) -> Ordering {
    fn parts(text: &str) -> impl Iterator<Item = (u8, u64, &str)> {
        text.split(['.', '-', '+'])
            .map(|piece| match piece.parse::<u64>() {
                Ok(number) => (0, number, ""),
                Err(_) => (1, 0, piece),
            })
    }
    parts(left).cmp(parts(right))
}

/// 签名载荷：去掉 `signature` 后的 JSON 形态。核心对它做 JCS（RFC 8785）后验 Ed25519 签名
/// （与规则包同一套，ADR-0039 D97 第 3 点；规则 crate 不碰密码学）。
pub fn signing_payload_json(dictionary: &Dictionary) -> serde_json::Value {
    let mut payload = serde_json::to_value(dictionary).unwrap_or(serde_json::Value::Null);
    if let Some(object) = payload.as_object_mut() {
        object.remove("signature");
    }
    payload
}

#[cfg(test)]
pub(crate) mod test_support {
    //! 单元测试用的词典与注册表。

    use std::collections::BTreeMap;

    use super::index::BuildIssues;
    use super::{Dictionaries, build};
    use clairmap_contracts::dictionary::{Dictionary, PlatformRegistry};

    pub(crate) fn dictionary(text: &str) -> Dictionary {
        toml::from_str(text).expect("词典可以解析")
    }

    /// 用内置词表与注册表给一组词典建索引，报告里不能有问题。
    pub(crate) fn dictionaries(list: &[Dictionary]) -> Dictionaries {
        let vocabulary = crate::engine::test_support::vocabulary();
        let mut selected: BTreeMap<String, Dictionary> = BTreeMap::new();
        for dictionary in list {
            selected.insert(dictionary.id.clone(), dictionary.clone());
        }
        let (dicts, issues) = build(
            &selected,
            None,
            &crate::vocab::Vocab::from_contract(&vocabulary),
            &crate::pack::LoadLimits::USER,
        );
        assert!(issues.errors.is_empty(), "{:?}", issues.errors);
        assert!(issues.warnings.is_empty(), "{:?}", issues.warnings);
        dicts
    }

    /// 只编译注册表（没有词典）；问题原样返回，由测试断言。
    pub(crate) fn registry(text: &str) -> (Dictionaries, BuildIssues) {
        let vocabulary = crate::engine::test_support::vocabulary();
        let parsed: PlatformRegistry = toml::from_str(text).expect("注册表可以解析");
        build(
            &BTreeMap::new(),
            Some(&parsed),
            &crate::vocab::Vocab::from_contract(&vocabulary),
            &crate::pack::LoadLimits::BUILTIN,
        )
    }
}
