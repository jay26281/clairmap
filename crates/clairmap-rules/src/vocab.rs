//! 属性词表（ADR-0039 D96 第 5 点；由 s8-a2 实现）。
//!
//! 规则包与词典里出现的属性名与取值：词表之外只告警、不拒绝；内置包必须零告警。
//!
//! 步骤 0 的骨架：[`Vocab::check_attribute`] 一律返回 `None`。

use clairmap_contracts::dictionary::Vocabulary;
use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rule_cmd::PackIssueCode;

/// 加载好的词表。
#[derive(Debug, Clone, Default)]
pub struct Vocab {
    _private: (),
}

impl Vocab {
    /// 按契约的词表建索引。步骤 0 的骨架不读内容。
    pub fn from_contract(_v: &Vocabulary) -> Self {
        Self { _private: () }
    }

    /// 属性名或取值是否在词表之外：`Some(UnknownAttribute)`、`Some(UnknownAttributeValue)` 或 `Some(UnknownTag)`；
    /// 在词表里或词表为空（自由取值）为 `None`。
    ///
    /// 步骤 0 的骨架一律返回 `None`。TODO(s8-a2)。
    pub fn check_attribute(
        &self,
        _entity_type: Option<EntityType>,
        _name: &str,
        _value: &str,
    ) -> Option<PackIssueCode> {
        None
    }
}
