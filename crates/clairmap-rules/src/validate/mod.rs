//! 校验器（ADR-0039 D96 第 1 点；由 s8-a3 实现）。
//!
//! 规则的 `validators` 全部通过才算命中；没有校验器的规则置信度减 0.1。
//!
//! 步骤 0 的骨架：[`check`] 一律返回 `true`，让 s8-a2 在 a3 之前也能出结果。

use clairmap_contracts::rulepack::Validator;

/// 校验器是否通过。步骤 0 的骨架一律返回 `true`。TODO(s8-a3)：实现全部校验器。
pub fn check(_validator: &Validator, _value: &str) -> bool {
    true
}
