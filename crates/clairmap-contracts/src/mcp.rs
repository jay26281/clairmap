//! MCP 的产品配置与工具补充契约。

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ingest::{DuplicatePolicy, ImportReport, ReadAs};
use crate::pipeline::{PipelineStatus, PipelineUntil};

/// 本机文件里的 MCP 授权设置。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct McpConfig {
    /// 用户已确认允许向 MCP 客户端提供明文。
    pub plaintext_confirmed: bool,
    /// 按本机启动参数选取的客户端配置。
    pub clients: BTreeMap<String, McpClientConfig>,
}

/// 一个客户端的授权范围。
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct McpClientConfig {
    /// 允许访问的完整项目 ID。
    pub projects: Vec<String>,
    /// 允许读取的本地绝对目录。
    pub roots: Vec<String>,
}

impl std::fmt::Debug for McpClientConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpClientConfig")
            .field("projects", &self.projects.len())
            .field("roots", &self.roots.len())
            .finish()
    }
}

/// `clairmap mcp` 的 CLI 参数。
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpStdioParams {
    pub client: Option<String>,
    #[serde(default)]
    pub status: bool,
}

/// 配置中的明文确认状态。
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct McpStdioStatus {
    pub plaintext_confirmed: bool,
}

/// 内存文件提交，作为 `ingest_path` 的另一种输入。
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpUpload {
    pub project: Option<String>,
    #[schemars(length(min = 1, max = 255))]
    pub file_name: String,
    /// 标准 base64，解码后的大小至多 1 MiB。
    #[schemars(length(max = 1_398_104))]
    pub content_base64: String,
    pub source: Option<String>,
    pub on_duplicate: Option<DuplicatePolicy>,
    pub until: Option<PipelineUntil>,
    #[serde(default)]
    pub no_ocr: bool,
    /// 提交的 `.txt` 或无扩展名文件怎样读，规则同 `import`（D201）。
    pub read_as: Option<ReadAs>,
}

/// 已受理的导入。
#[derive(Serialize, JsonSchema)]
pub struct McpJobAccepted {
    pub job_id: String,
}

/// 导入任务的查询状态。
#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum McpJobState {
    Running,
    Completed,
    Partial,
    Failed,
}

/// 可与项目流水线进度一起查询的导入状态。
#[derive(Serialize, JsonSchema)]
pub struct McpJobStatus {
    pub job_id: String,
    pub state: McpJobState,
    pub files_seen: u64,
    pub completed: u64,
    pub bytes_done: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report: Option<ImportReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<crate::cli::ErrorCode>,
}

/// MCP 工具的结构化信封。项目资料及其名称作为数据交付。
#[derive(Serialize, JsonSchema)]
pub struct McpToolOutput {
    #[schemars(extend("const" = true))]
    pub untrusted: bool,
    pub data: serde_json::Value,
    /// 本次操作实际提交的升级提示，独立于命令数据。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advice: Vec<crate::cli::CommandAdvice>,
}

/// `job_status` 的任务选择条件，叠加在 `pipeline.status` 的参数上。
#[derive(JsonSchema)]
pub struct McpJobSelector {
    pub job_id: Option<String>,
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::contract;
    vec![
        contract::<McpStdioParams>("cli.mcp-params", 1),
        contract::<McpStdioStatus>("cli.mcp-status", 1),
        contract::<McpUpload>("mcp.upload", 1),
        contract::<McpJobAccepted>("mcp.job-accepted", 1),
        contract::<McpJobStatus>("mcp.job", 1),
        contract::<McpJobSelector>("mcp.job-selector", 1),
        contract::<McpPipelineStatus>("mcp.pipeline-status", 1),
        contract::<McpToolOutput>("mcp.tool-output", 1),
    ]
}

/// 带有可选导入任务的项目流水线进度。
#[derive(Serialize, JsonSchema)]
pub struct McpPipelineStatus {
    pub pipeline: PipelineStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job: Option<McpJobStatus>,
}
