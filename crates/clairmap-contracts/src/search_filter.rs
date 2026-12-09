//! 组合检索的只读契约；不改变已发布的字面检索结果。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    entity::ProjectionStatus,
    ingest::{DocKindFilter, DocParseStateFilter},
    location::SourceLocation,
    ontology::{EntityType, Status},
    search::{
        ByteRange, IndexStatus, SearchExcerpt, SearchField, SearchKind, SearchProjectReason,
        SearchProjectState, SearchScope,
    },
};

#[derive(Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SearchFilterParams {
    pub query: Option<String>,
    pub stdin: bool,
    pub project: Option<String>,
    pub all_projects: bool,
    pub doc: Option<String>,
    #[schemars(length(max = 64))]
    pub entity_type: Vec<EntityType>,
    pub entity_state: Option<Status>,
    pub kind: Option<DocKindFilter>,
    /// 预留给 ING-017 的项目内类别 ID，不能用格式或标签代替。
    pub category: Option<String>,
    #[schemars(length(max = 64))]
    pub file_type: Vec<String>,
    #[schemars(extend("x-untrusted" = true))]
    pub source: Option<String>,
    pub imported_from: Option<String>,
    pub imported_until: Option<String>,
    #[schemars(length(max = 7))]
    pub parse_state: Vec<DocParseStateFilter>,
    #[schemars(range(min = 1, max = 200))]
    pub limit: Option<u32>,
    #[schemars(length(max = 1536))]
    pub cursor: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum SearchFilter {
    Text {
        scope: SearchScope,
        hits: Vec<SearchFilterHit>,
        projects: Vec<SearchFilterProject>,
        not_visited_projects: u32,
        truncated: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        more: Option<bool>,
    },
    Documents {
        scope: SearchScope,
        documents: Vec<SearchFilterDocument>,
        projects: Vec<SearchFilterProject>,
        not_visited_projects: u32,
        truncated: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        next_cursor: Option<String>,
    },
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchFilterProject {
    pub project_id: String,
    pub state: SearchProjectState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<IndexStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projection: Option<ProjectionStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<SearchProjectReason>,
    pub budget: bool,
    /// 只在明确指定文档时报告该文档没有生效的正文解析代。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_effective_ir: Option<bool>,
    /// 本库有非成功的解析任务（包括旧代）；不等同于缺正文的文档数，也不表示索引落后。
    /// 仅在全文、未指定单篇且已检查任务概况时返回。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parse_tasks_incomplete: Option<bool>,
    pub category_available: bool,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchFilterHit {
    pub project_id: String,
    pub document_id: String,
    pub kind: SearchKind,
    pub field: SearchField,
    pub location: SourceLocation,
    pub excerpt: SearchExcerpt,
    #[serde(rename = "match")]
    pub matched: ByteRange,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchFilterDocument {
    pub project_id: String,
    pub document_id: String,
    pub kind: DocKindFilter,
    /// 与 `doc list --type` 一致，空串表示无扩展名。
    #[schemars(extend("x-untrusted" = true))]
    pub file_type: String,
    pub parse_state: DocParseStateFilter,
    /// 首个符合来源和导入时间选择器的活出处（未筛时为首个活出处）。
    pub provenance_id: String,
    pub imported_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub source: Option<String>,
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::{cli::ENVELOPE_VERSION as V, contract};
    vec![
        contract::<SearchFilterParams>("cli.search-filter-params", V),
        contract::<SearchFilter>("cli.search-filter", V),
    ]
}
