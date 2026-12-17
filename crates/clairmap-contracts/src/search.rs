//! 项目内检索的命令与结果（ADR-0044）。资料字段不可直接写入日志或渲染成 HTML。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const QUERY_MAX_BYTES: usize = 1024;
pub const QUERY_MAX_SCALARS: usize = 256;

#[derive(Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchTextParams {
    /// 作为位置参数输入的关键词。
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub stdin: bool,
    #[serde(default)]
    pub project: Option<String>,
    /// 只在显式选择时检索所有可读项目。
    #[serde(default)]
    pub all_projects: bool,
    #[serde(default)]
    pub doc: Option<String>,
    #[serde(default)]
    #[schemars(range(min = 1, max = 200))]
    pub limit: Option<u32>,
    #[serde(default)]
    pub mask: bool,
}

/// 单项目活工作集的原值全文查询。
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchProjectTextParams {
    pub project: Option<String>,
    #[schemars(length(min = 1, max = 256), extend("x-untrusted" = true))]
    pub query: String,
    pub document: Option<String>,
    #[schemars(range(min = 1, max = 50))]
    pub limit: Option<u32>,
    #[schemars(length(max = 1536))]
    pub cursor: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchProjectText {
    pub hits: Vec<LocatedTextHit>,
    pub coverage: SearchProject,
    pub truncated: bool,
    /// 本次检测到的截断原因。普通分页不算截断。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub truncation_reasons: Vec<SearchProjectTextTruncation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub more: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchProjectTextTruncation {
    /// 至少一份资料有超过八个已核实窗口。
    PerDocumentWindowLimit,
    /// 达到整次检索的候选、窗口或解码量上限。
    TotalLimit,
    /// 其它截断，例如扫描超时或无法复核来源。
    Other,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LocatedTextHit {
    pub kind: SearchKind,
    pub location: crate::location::SourceLocation,
    pub excerpt: SearchExcerpt,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<SearchContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<crate::ir::HiddenReason>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IndexStatusParams {
    #[serde(default)]
    pub project: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IndexRunParams {
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub retry_failed: bool,
    #[serde(default)]
    pub rebuild: bool,
    #[serde(default)]
    #[schemars(range(min = 1, max = 300))]
    pub budget_secs: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IndexState {
    Unbuilt,
    Building,
    Ready,
    Incompatible,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IndexStatus {
    pub state: IndexState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index_version: Option<u32>,
    pub pending: u64,
    pub failed: u64,
    /// 当前 epoch 的失败目标按固定原因代码计数。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_by_reason: Vec<crate::parse_cmd::ReasonCount>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IndexMode {
    Continue,
    RetryFailed,
    Rebuild,
    Auto,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IndexRun {
    pub op_id: String,
    pub mode: IndexMode,
    pub indexed: u64,
    pub empty: u64,
    pub superseded: u64,
    pub failed: u64,
    pub remaining: u64,
    pub index: IndexStatus,
    pub budget_reached: bool,
    pub interrupted: bool,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchText {
    pub scope: SearchScope,
    pub hits: Vec<SearchHit>,
    pub projects: Vec<SearchProject>,
    pub not_visited_projects: u32,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub more: Option<bool>,
}

#[derive(Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchScope {
    Project,
    AllProjects,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchProject {
    pub project_id: String,
    pub state: SearchProjectState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<IndexStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<SearchProjectReason>,
    pub masked: bool,
    pub budget: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_effective_ir: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchProjectState {
    Searched,
    Unbuilt,
    Building,
    Lagging,
    Incompatible,
    Budget,
    Unavailable,
}

/// 逐库读取失败的固定分类，不包含来源内容或系统错误。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchProjectReason {
    Locked,
    CannotOpen,
    Integrity,
    MaskUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchKind {
    Body,
    FileName,
    Source,
    NoteText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchField {
    Text,
    Key,
    FileName,
    MemberPath,
    Source,
    OriginUrl,
    ReferrerUrl,
    NoteText,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchHit {
    pub project_id: String,
    pub document_id: String,
    pub kind: SearchKind,
    pub field: SearchField,
    pub masked: bool,
    pub location: SearchLocation,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub locator: Option<crate::ir::Locator>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<SearchExcerpt>,
    #[serde(rename = "match", skip_serializing_if = "Option::is_none")]
    pub matched: Option<ByteRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<SearchContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<crate::ir::HiddenReason>,
}

/// 命中之前和之后的相邻块或同行单元格，每侧最多 256 个 UTF-8 字节。
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchContext {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[schemars(length(max = 256), extend("x-untrusted" = true))]
    pub before: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[schemars(length(max = 256), extend("x-untrusted" = true))]
    pub after: String,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum SearchLocation {
    Block {
        generation: u32,
        block_seq: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        page: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        line_start: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        line_end: Option<u32>,
    },
    Provenance {
        provenance_id: String,
    },
    Note {
        note_id: String,
        version_id: String,
    },
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchExcerpt {
    #[schemars(extend("x-untrusted" = true))]
    pub text: String,
    pub start: usize,
    pub end: usize,
    pub cut_before: bool,
    pub cut_after: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ByteRange {
    pub start: usize,
    pub end: usize,
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::{cli::ENVELOPE_VERSION as V, contract};
    vec![
        contract::<SearchTextParams>("cli.search-text-params", V),
        contract::<SearchText>("cli.search-text", V),
        contract::<SearchProjectTextParams>("cli.search-project-text-params", V),
        contract::<SearchProjectText>("cli.search-project-text", V),
        contract::<IndexStatusParams>("cli.search-index-status-params", V),
        contract::<IndexStatus>("cli.search-index-status", V),
        contract::<IndexRunParams>("cli.search-index-run-params", V),
        contract::<IndexRun>("cli.search-index-run", V),
    ]
}
