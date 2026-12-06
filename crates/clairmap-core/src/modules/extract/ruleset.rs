//! 规则集的装配：内置包 + 导入的包 + 停用清单（ADR-0039 D93 第 6 点、D96；由 s8-a1 实现，8b 起词典与注册表的装配归 s8-b2）。
//!
//! 每次抽取运行装配一次规则集并登记进 `ext_ruleset`；签名验证用审计模块的 JCS 与 `ed25519-dalek`（规则 crate 不碰密码学）。
//!
//! 步骤 0 的骨架：[`active_ruleset`] 返回没有任何规则、没有任何问题的空规则集。

use clairmap_rules::engine::{Ruleset, RulesetInput, compile};
use clairmap_rules::pack::{LoadLimits, LoadReport};

use crate::infra::db::{Query, SqlError};

/// 装配当前生效的规则集：`global` 是全局库（导入的包、启停、全局词典），`project` 是项目库（项目级词典）；
/// 没有项目库时 `project` 为 `None`。
///
/// 步骤 0 的骨架：不读库，返回空规则集与空报告。TODO(s8-a1)：内置 + 导入 + 停用；TODO(s8-b2)：词典与注册表。
#[allow(dead_code, reason = "切片 8 的接口冻结；s8-a1 实现并接入")]
pub(crate) fn active_ruleset(
    _global: &Query<'_>,
    _project: Option<&Query<'_>>,
) -> Result<(Ruleset, LoadReport), SqlError> {
    let vocabulary = clairmap_contracts::dictionary::Vocabulary {
        format_version: clairmap_contracts::dictionary::VOCABULARY_VERSION,
        version: "0.0.0".to_string(),
        attributes: Vec::new(),
        tags: Vec::new(),
    };
    let disabled = std::collections::BTreeSet::new();
    Ok(compile(RulesetInput {
        packs: Vec::new(),
        disabled: &disabled,
        dictionaries: Vec::new(),
        registry: None,
        vocabulary: &vocabulary,
        limits_user: LoadLimits::USER,
    }))
}
