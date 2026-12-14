//! 资料分类的命令契约（ING-017，D138；ADR-0052 D177 第 2 点；command-api.md 第 12.3 节）。
//!
//! 三个维度：类别（每份一个，取自分类表；都不适用时为“未分类”）、敏感级别（一般 / 重要 / 核心，没有判断时为“未判断”）、
//! 标签（多个）。每个值记来源，优先级人工 > 规则 > 模型；人工设的值不被重新分类覆盖。
//!
//! 第一步只有内置分类表、人工设置与规则分类；应用层与项目层的自定义类别、模型分类是后续一步，届时只加取值与命令。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// 内置分类表（面向安全服务收到的资料，gui.md 第 6.17 节）：类别 ID 与显示名。ID 一经发布不改。
pub const BUILTIN_CATEGORIES: [(&str, &str); 12] = [
    ("credentials", "账号与凭据"),
    ("network_assets", "网络与资产"),
    ("config_code", "配置与代码"),
    ("logs_records", "日志与记录"),
    ("policies_processes", "制度与流程"),
    ("plans_designs", "方案与设计"),
    ("notices_documents", "通知与公文"),
    ("people_organizations", "人员与组织"),
    ("business_data", "业务数据"),
    ("interviews_notes", "访谈与笔记"),
    ("reports_assessments", "报告与评估"),
    ("contracts_procurement", "合同与采购"),
];

/// 筛选“未分类”用的保留 ID；不是分类表里的类别，不能设给资料。
pub const UNCATEGORIZED: &str = "uncategorized";

/// 敏感级别（对齐 GB/T 43697-2024 的分级）。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Sensitivity {
    /// 一般。
    Normal,
    /// 重要。首版规则只给这一级（含秘密类实体的资料）。
    Important,
    /// 核心。只由人工设。
    Core,
}

/// 按敏感级别筛选：三档之外另有“未判断”。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SensitivityFilter {
    /// 一般。
    Normal,
    /// 重要。
    Important,
    /// 核心。
    Core,
    /// 未判断：人工、规则、模型都没有给出级别。
    Unjudged,
}

/// 分类值的来源（D138：人工 > 规则 > 模型）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ClassSource {
    /// 人工（导入、随手记、检视器、批量等入口）。
    Human,
    /// 规则（规则表版本与规则 ID）。
    Rule,
    /// 模型（模型配置与把握）。
    Model,
}

/// 资料的生效判断及其来源。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Classified<T> {
    /// 当前值。
    #[schemars(extend("x-untrusted" = true))]
    pub value: T,
    /// 产生该值的方式。
    pub source: ClassSource,
    /// 人工入口或规则表版本与规则 ID。
    #[schemars(extend("x-untrusted" = true))]
    pub basis: String,
}

/// 类别出自哪一层分类表。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ClassLayer {
    /// 内置（[`BUILTIN_CATEGORIES`]）。
    Builtin,
    /// 应用层的自定义类别（后续一步）。
    App,
    /// 项目层的自定义类别（后续一步）。
    Project,
}

// ---------------------------------------------------------------------------------------------
// class list
// ---------------------------------------------------------------------------------------------

/// `class list` 的参数。只读。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClassListParams {
    /// 命令级项目覆盖；缺省为当前项目（项目层的自定义类别随它）。
    #[serde(default)]
    pub project: Option<String>,
}

/// `class list` 的输出：分类表与敏感级别。界面的筛选、分组与分类选择都按它生成，不写死。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClassList {
    /// 类别：内置在前，之后是应用层、项目层。
    pub categories: Vec<ClassCategory>,
    /// 敏感级别，从低到高。
    pub sensitivities: Vec<SensitivityLevel>,
}

/// 分类表里的一个类别。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClassCategory {
    /// 类别 ID：蛇形小写文本。
    #[schemars(pattern(r"^[a-z][a-z0-9_]{0,63}$"))]
    pub id: String,
    /// 显示名；自定义类别的名字是用户写的文字。
    #[schemars(extend("x-untrusted" = true))]
    pub name: String,
    /// 说明；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub description: Option<String>,
    /// 出自哪一层。
    pub layer: ClassLayer,
}

/// 一个敏感级别。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SensitivityLevel {
    /// 级别。
    pub id: Sensitivity,
    /// 显示名（一般、重要、核心）。
    pub name: String,
}

// ---------------------------------------------------------------------------------------------
// doc classify
// ---------------------------------------------------------------------------------------------

/// `doc classify` 的参数：人工设或清类别与敏感级别、加或去标签。
///
/// `documents` 与 `batch` 恰好给一种；每次至少改一项；`category` 与 `clear_category`、`sensitivity` 与
/// `clear_sensitivity` 互斥。人工设的值来源记为人工，清除之后回落到规则或模型的值。审计 `doc_classify` 不记标签文字。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocClassifyParams {
    /// 文档 ID 或前缀（可多个），规则同 `doc show`。
    #[serde(default)]
    #[schemars(length(max = 10000))]
    pub documents: Vec<String>,
    /// 整批：批次的写法同 `batch show`，含解析时展开出来的子文件。
    #[serde(default)]
    pub batch: Option<String>,
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 设类别：分类表里的 ID（`class list`）；`uncategorized` 不能设，用 `clear_category`。
    #[serde(default)]
    #[schemars(pattern(r"^[a-z][a-z0-9_]{0,63}$"))]
    pub category: Option<String>,
    /// 清除人工设的类别。
    #[serde(default)]
    pub clear_category: bool,
    /// 设敏感级别。
    #[serde(default)]
    pub sensitivity: Option<Sensitivity>,
    /// 清除人工设的敏感级别。
    #[serde(default)]
    pub clear_sensitivity: bool,
    /// 加标签（可重复）：去首尾空白后 1–64 个字符，不含控制字符与换行。
    #[serde(default)]
    #[schemars(length(max = 32), inner(length(min = 1, max = 64)))]
    pub tag: Vec<String>,
    /// 去掉人工加的标签（可重复）；规则与 YARA 的标签不受影响。
    #[serde(default)]
    #[schemars(length(max = 32), inner(length(min = 1, max = 64)))]
    pub untag: Vec<String>,
}

/// `doc classify` 的输出：各维度实际改动的资料数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocClassifyResult {
    /// 涉及的资料数（去重）。
    pub documents: u64,
    /// 类别有变化的资料数。
    pub category_changed: u64,
    /// 敏感级别有变化的资料数。
    pub sensitivity_changed: u64,
    /// 加上了至少一个标签的资料数。
    pub tags_added: u64,
    /// 去掉了至少一个标签的资料数。
    pub tags_removed: u64,
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::{cli::ENVELOPE_VERSION as V, contract};
    vec![
        contract::<ClassListParams>("cli.class-list-params", V),
        contract::<ClassList>("cli.class-list", V),
        contract::<DocClassifyParams>("cli.doc-classify-params", V),
        contract::<DocClassifyResult>("cli.doc-classify-result", V),
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    // REQ: ING-017
    #[test]
    fn ing_017_builtin_categories_are_twelve_unique_ids() {
        let ids: BTreeSet<&str> = BUILTIN_CATEGORIES.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids.len(), 12);
        assert!(!ids.contains(UNCATEGORIZED));
        for id in ids {
            assert!(
                id.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "{id} 应是蛇形小写"
            );
        }
        assert_eq!(
            serde_json::to_value(Sensitivity::Important).expect("可序列化"),
            "important"
        );
        assert_eq!(
            serde_json::to_value(SensitivityFilter::Unjudged).expect("可序列化"),
            "unjudged"
        );
    }

    #[test]
    fn arc_006_classify_contracts_are_registered_and_strict() {
        for (found, name) in [
            (
                crate::contract_name_of::<ClassListParams>(),
                "cli.class-list-params",
            ),
            (crate::contract_name_of::<ClassList>(), "cli.class-list"),
            (
                crate::contract_name_of::<DocClassifyParams>(),
                "cli.doc-classify-params",
            ),
            (
                crate::contract_name_of::<DocClassifyResult>(),
                "cli.doc-classify-result",
            ),
        ] {
            assert_eq!(found, Some(name));
            let schema = crate::find_contract(name).expect("已登记").schema();
            assert_eq!(schema["additionalProperties"], false, "{name} 拒绝未知字段");
        }
    }
}
