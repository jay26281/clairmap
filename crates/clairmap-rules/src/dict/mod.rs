//! 词典的匹配键（ADR-0039 D97 第 4 点；由 s8-b2 实现）。
//!
//! [`match_keys`] 是纯函数：给出产品别名的规范名、可注册域名、平台代码等匹配键。本切片只提供函数与数据，不落库；
//! 规范值与提及 ID 的计算不读任何词典。合并建议由切片 9 计算。
//!
//! 步骤 0 的骨架：[`match_keys`] 返回空集合。

use clairmap_contracts::ontology::EntityType;

/// 加载好的一组词典（内置 + 全局 + 项目，同一 ID 版本高者生效）。
#[derive(Debug, Clone, Default)]
pub struct Dictionaries {
    _private: (),
}

/// 一个匹配键。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchKey {
    /// 键的种类（如 `product`、`registrable_domain`、`platform`）。
    pub kind: &'static str,
    /// 键的值。
    pub value: String,
}

/// 某类型、某规范值的全部匹配键。步骤 0 的骨架返回空。TODO(s8-b2)。
pub fn match_keys(
    _entity_type: EntityType,
    _normalized: &str,
    _dicts: &Dictionaries,
) -> Vec<MatchKey> {
    Vec::new()
}
