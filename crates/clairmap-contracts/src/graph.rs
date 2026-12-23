//! 图谱总览、邻域与类型筛选的 CLI/API 契约。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::entity::{EntityCategoryCount, EntityTypeCount, ProjectionStatus};
use crate::ontology::{EntityCategory, EntityType, RelationType, Status};
use crate::relation::RelationSummary;

pub const MAX_STARTS: usize = 50;
pub const DEFAULT_MAX_NODES: u32 = 500;
pub const MAX_NODES: u32 = 5000;

/// 既有参数接受单个类型；重复的 CLI 选项与批量调用使用数组。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TypeFilter<T> {
    One(T),
    Many(Vec<T>),
}

impl<T> TypeFilter<T> {
    pub fn into_types(self) -> Vec<T> {
        match self {
            Self::One(value) => vec![value],
            Self::Many(values) => values,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphNeighborsParams {
    #[schemars(length(min = 1, max = MAX_STARTS))]
    pub entity: Vec<String>,
    #[serde(default)]
    pub project: Option<String>,
    /// 缺省为一跳。
    #[serde(default)]
    #[schemars(range(min = 1, max = 2))]
    pub depth: Option<u32>,
    #[serde(default, rename = "type")]
    pub relation_type: Option<TypeFilter<RelationType>>,
    #[serde(default)]
    pub state: Option<Status>,
    /// 含规范化并去重后的起点。
    #[serde(default)]
    #[schemars(range(min = 1, max = MAX_NODES))]
    pub max_nodes: Option<u32>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphNeighbors {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<RelationSummary>,
    /// 节点上限是否挡住了深度范围内仍可达的节点。
    pub truncated: bool,
    pub projection: ProjectionStatus,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphNode {
    pub id: String,
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    pub category: EntityCategory,
    #[schemars(extend("x-untrusted" = true))]
    pub label: String,
    pub state: Status,
    /// 满足本次关系筛选的所有相连聚合边数。
    pub degree: u64,
    /// 满足本次筛选、但未列入节点数组的不同邻居数。
    pub remaining_neighbors: u64,
    /// 相连的边太多，时限内没数完；此时 `degree` 与 `remaining_neighbors` 都是“至少”。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub counts_incomplete: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphSummaryParams {
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub doc: Option<String>,
    #[serde(default)]
    pub state: Option<Status>,
    /// 每页最多计入的实体或聚合关系数。缺省 50，超过 1000 按 1000。
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub limit: Option<u32>,
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphSummary {
    pub by_category: Vec<EntityCategoryCount>,
    pub by_type: Vec<EntityTypeCount>,
    pub by_relation: Vec<GraphRelationCount>,
    /// 无筛选首页上，与当前发布一致的全项目活跃规范实体数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_entities: Option<u64>,
    /// 无筛选首页上，与关系列表同口径的全项目活跃聚合边数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_relations: Option<u64>,
    /// 无筛选首页上，全项目总数还没按当前图谱算完；不给旧数，流水线会接着算。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub totals_pending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub projection: ProjectionStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphRelationCount {
    pub from_category: EntityCategory,
    #[serde(rename = "type")]
    pub relation_type: RelationType,
    pub to_category: EntityCategory,
    #[schemars(range(min = 1))]
    pub count: u64,
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::{cli::ENVELOPE_VERSION as V, contract};
    vec![
        contract::<GraphNeighborsParams>("cli.graph-neighbors-params", V),
        contract::<GraphNeighbors>("cli.graph-neighbors", V),
        contract::<GraphSummaryParams>("cli.graph-summary-params", V),
        contract::<GraphSummary>("cli.graph-summary", V),
    ]
}
