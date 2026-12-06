//! 提及 ID 与文档标签 ID：纯函数，不带密钥（ADR-0039 D95 第 1 点；由 s8-a2 实现）。
//!
//! 提及 ID = `men_` + hex(SHA-256(块 ID ‖ start ‖ end ‖ 附加区间 ‖ 抽取器 ID@版本 ‖ 实体类型))[0..32]，
//! 字段间 `0x00`，整数为十进制文本，**不含提及的值**（ontology.md 第 3 节）。
//! 文档标签 ID = `dtg_` + hex(SHA-256(文档 ID ‖ 来源 ‖ 规则 ‖ 标签))[0..32]。
//!
//! 步骤 0 的骨架：一律返回空串；公式与黄金样例由 s8-a2 实现。

use clairmap_contracts::common::Span;
use clairmap_contracts::ontology::{EntityType, MentionPart};

use crate::{ENGINE_ID, ENGINE_VERSION};

/// 内置规则引擎的提及 ID（抽取器固定为 `clairmap.rules@<ENGINE_VERSION>`）：
/// 规则包升级不改变提及 ID。
///
/// 步骤 0 的骨架返回空串。TODO(s8-a2)：按 ontology.md 第 3 节的公式实现并写黄金样例。
pub fn mention_id(
    _block_id: &str,
    _span: Span,
    _parts: &[MentionPart],
    _entity_type: EntityType,
) -> String {
    String::new()
}

/// 指定抽取器与版本的提及 ID（插件抽取器与将来的引擎版本用）。
///
/// 步骤 0 的骨架返回空串。TODO(s8-a2)。
pub fn mention_id_with(
    _extractor: &str,
    _version: &str,
    _block_id: &str,
    _span: Span,
    _parts: &[MentionPart],
    _entity_type: EntityType,
) -> String {
    String::new()
}

/// 文档标签 ID：`dtg_` + hex(SHA-256(…))[0..32]；`source` 是 `rule` 或 `yara`。
///
/// 步骤 0 的骨架返回空串。TODO(s8-a2)。
pub fn doc_tag_id(_document_id: &str, _source: &str, _rule: &str, _tag: &str) -> String {
    String::new()
}

/// 抽取器标识 `ID@版本`（提及 ID 的组成部分）。
pub fn engine_extractor() -> String {
    format!("{ENGINE_ID}@{ENGINE_VERSION}")
}
