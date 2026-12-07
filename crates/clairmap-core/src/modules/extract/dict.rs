//! 词典的导入、删除与列出（ADR-0039 D97 第 2、3 点；由 s8-b2 实现）：全局词典存全局库 `ext_dictionary`，
//! 项目级词典存项目库 `ext_project_dict`（都在加密库里，不落明文文件）。导入与删除记 `rule_change` 审计，
//! 并改变规则集指纹。
//!
//! 步骤 0 的骨架：空文件，接口由 s8-b2 定义与实现（`dict list / import / remove` 的契约类型已在
//! `clairmap_contracts::rule_cmd`）。
