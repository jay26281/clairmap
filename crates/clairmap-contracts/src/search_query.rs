//! 结构化实体检索的命令契约（ADR-0048 D159）。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::entity::{EntitySummary, ProjectionStatus};
use crate::ontology::{EntityType, Source, Status};

#[derive(Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchQueryParams {
    #[serde(default)]
    pub project: Option<String>,
    /// 完整文档 ID 或前缀；只使用当前活跃支持。
    #[serde(default)]
    pub doc: Option<String>,
    #[serde(default)]
    pub entity_type: Option<EntityType>,
    /// 缺省为候选与已确认。
    #[serde(default)]
    pub state: Option<Status>,
    #[serde(default)]
    pub evidence_source: Option<Source>,
    /// 同一条活跃支持上的受控属性等值条件。每项为「名=值」，不得重复同一键。
    #[serde(default)]
    #[schemars(length(max = 8))]
    pub attr: Vec<String>,
    /// 已登记的非秘密类型的完整规范值；目前仅支持 IP。
    #[serde(default)]
    pub normalized: Option<String>,
    /// 可信观测时间的起点（含），RFC 3339 UTC，至多三位小数；必须与终点同用。
    #[serde(default)]
    pub observed_from: Option<String>,
    /// 可信观测时间的终点（不含）。
    #[serde(default)]
    pub observed_until: Option<String>,
    /// 证据入库 HLC 的起点（含），格式为 `wall_ms:counter`；不得与观测时间同用。
    #[serde(default)]
    pub evidence_hlc_from: Option<String>,
    /// 证据入库 HLC 的终点（不含）。
    #[serde(default)]
    pub evidence_hlc_until: Option<String>,
    #[serde(default)]
    #[schemars(range(min = 1, max = 200))]
    pub limit: Option<u32>,
    #[serde(default)]
    #[schemars(length(max = 1536))]
    pub cursor: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchQuery {
    pub items: Vec<EntitySummary>,
    /// 空页仍可能有下一页；不能仅凭当前页无条目断言无匹配。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub projection: ProjectionStatus,
    /// 与图投影覆盖分开报告的能力缺口。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<SearchQueryGap>,
    /// 出处太多、这次查询核不完而越过的实体；下一页从它后面接着查，用 `entity show` 单独看它。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_entity_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchQueryGap {
    /// 当前版本不生产可信观测事实；若已有权威观测事实，仍可按它们筛选。
    TrustedObservationProviderUnavailable,
    /// 本页工作预算用完；下一游标从已核对位置继续。
    WorkBudgetExhausted,
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::{cli::ENVELOPE_VERSION as V, contract};
    vec![
        contract::<SearchQueryParams>("cli.search-query-params", V),
        contract::<SearchQuery>("cli.search-query", V),
    ]
}
