//! 结构性噪声过滤器（ADR-0039 D98 第 2 点；调用点由 s8-a2 放，实现由 s8-b3 做）。
//!
//! Java / Kotlin 的 package 与 import 行、形似 IP 的版本号与 OID、形似端口的时间、形似哈希的 git 提交号与 UUID、
//! 形似域名的文件名、形似 web_path 的文件系统路径与日期——在抽取时直接压掉、不落库，按规则计数。
//! 公共 DNS 地址保留并加属性 `scope = special`；平台自有域名保留并加 `scope = platform_owned`。
//!
//! 步骤 0 的骨架：[`filters`] 返回空切片。

use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::EntityType;

/// 过滤器对一个候选的裁决。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoiseVerdict {
    /// 保留。
    Keep,
    /// 压掉、不落库（按规则计数）。
    Suppress,
    /// 保留并标成示例值（置信度封顶 0.3）。
    Example,
    /// 保留并加属性 `name = value`（如公共 DNS 的 `scope = special`）。
    Annotate {
        /// 属性名。
        name: &'static str,
        /// 属性值。
        value: &'static str,
    },
}

/// 一个噪声过滤器。
pub trait NoiseFilter: Send + Sync {
    /// 过滤器的名字（进统计与评测报告）。
    fn name(&self) -> &'static str;

    /// 裁决一个候选。
    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict;
}

/// 裁决一个候选时看到的上下文。不实现 `Debug`：块类型与候选的值来自资料（LOG-004）。
#[derive(Clone, Copy)]
pub struct NoiseContext<'a> {
    /// 候选的实体类型。
    pub entity_type: EntityType,
    /// 候选的值（原文）。
    pub value: &'a str,
    /// 候选所在的那一行文本。
    pub line: &'a str,
    /// 候选所在的块类型。
    pub block_kind: &'a BlockKind,
}

/// 全部内置过滤器，按裁决顺序。步骤 0 的骨架返回空切片。TODO(s8-b3)。
pub fn filters() -> &'static [&'static dyn NoiseFilter] {
    &[]
}
