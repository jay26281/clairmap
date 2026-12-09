//! 插件清单与协议消息（PLG-001，见 docs/specs/plugin.md）。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::common::Signature;

/// 插件接口主版本。
pub const PLUGIN_API_VERSION: u32 = 1;

/// 插件类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginKind {
    /// 解析器：文件字节 → IR 文档。
    Parser,
    /// 抽取器：块 → 提及与候选关系。
    Extractor,
    /// 富化器：实体 → 属性与候选关系。
    Enricher,
    /// 导出器：查询结果 → 文件字节。
    Exporter,
    /// 风险规则：实体与关系图 → 发现。
    RiskRule,
}

/// 插件可申请的权限。v1 只定义一项，其余能力一律不授予。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    /// 经核心代为调用模型（M2），插件本身仍无网络。
    LlmRequest,
}

/// 插件清单 `plugin.toml`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginManifest {
    /// 清单格式版本，当前为 1。
    pub manifest_version: u32,
    /// 全局唯一 ID，反向域名形式，如 `clairmap.asset-inventory`。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 插件版本（语义化版本）。
    pub version: String,
    /// 说明。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// 插件类型，可多个。
    pub kinds: Vec<PluginKind>,
    /// 兼容的插件接口主版本。
    pub api_version: u32,
    /// 入口。
    pub entry: PluginEntry,
    /// 解析器：支持的格式；抽取器：适用的块类型或表格特征。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepts: Vec<String>,
    /// 申请的权限。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<Permission>,
    /// 入口文件的 SHA-256，加载前校验。
    pub sha256: String,
    /// 官方插件的签名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<Signature>,
    /// 申请的资源上限，不得超过全局上限。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<ResourceLimits>,
}

/// 插件入口。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginEntry {
    /// 入口命令，相对插件目录的路径。
    pub command: String,
    /// 命令参数。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
}

/// 资源上限。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResourceLimits {
    /// 内存上限（MiB）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u32>,
    /// 单个任务的超时（秒）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u32>,
    /// 单条输出的大小上限（MiB）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_mb: Option<u32>,
}

/// `initialize` 方法的参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InitializeParams {
    /// 核心实现的插件接口主版本。
    pub api_version: u32,
    /// 核心版本。
    pub host_version: String,
    /// 本次运行生效的资源上限。
    pub limits: ResourceLimits,
}

/// `process` 方法的参数。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProcessParams {
    /// 任务 ID。
    pub task_id: String,
    /// 按哪种插件类型处理。
    pub kind: PluginKind,
    /// 输入，结构按插件类型而定（见 docs/specs/plugin.md 第 1 节）。
    pub input: Value,
}

/// `process` 方法的结果。核心按插件类型对 `output` 做严格校验。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProcessResult {
    /// 输出，结构按插件类型而定。
    pub output: Value,
    /// 警告。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::contract;
    vec![
        contract::<InitializeParams>("plugin.initialize-params", PLUGIN_API_VERSION),
        contract::<PluginManifest>("plugin.manifest", PLUGIN_API_VERSION),
        contract::<ProcessParams>("plugin.process-params", PLUGIN_API_VERSION),
        contract::<ProcessResult>("plugin.process-result", PLUGIN_API_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plg_001_manifest_parses_and_rejects_unknown_fields() {
        let mut manifest = serde_json::json!({
            "manifest_version": 1,
            "id": "clairmap.asset-inventory",
            "name": "资产清单解析",
            "version": "0.1.0",
            "kinds": ["extractor"],
            "api_version": 1,
            "entry": { "command": "bin/asset-inventory" },
            "sha256": "0".repeat(64)
        });
        let parsed: PluginManifest =
            serde_json::from_value(manifest.clone()).expect("清单可以解析");
        assert_eq!(parsed.kinds, [PluginKind::Extractor]);
        assert!(parsed.permissions.is_empty());
        manifest["network"] = serde_json::json!(true);
        assert!(serde_json::from_value::<PluginManifest>(manifest).is_err());
    }

    /// 插件协议的三种消息同样拒绝未知字段：插件的输出按 Schema 严格校验，多出来的字段不是被忽略，而是整条消息不合格。
    #[test]
    fn sbx_006_plugin_messages_reject_unknown_fields() {
        let initialize = serde_json::json!({
            "api_version": 1,
            "host_version": "0.0.0",
            "limits": { "timeout_secs": 30 }
        });
        let process = serde_json::json!({
            "task_id": "t1",
            "kind": "extractor",
            "input": { "text": "任意结构" }
        });
        let result = serde_json::json!({
            "output": { "entities": [] },
            "warnings": ["w"]
        });
        assert!(serde_json::from_value::<InitializeParams>(initialize.clone()).is_ok());
        assert!(serde_json::from_value::<ProcessParams>(process.clone()).is_ok());
        assert!(serde_json::from_value::<ProcessResult>(result.clone()).is_ok());
        for (mut message, kind) in [
            (initialize, "initialize"),
            (process, "process"),
            (result, "result"),
        ] {
            message["extra"] = serde_json::json!(true);
            let rejected = match kind {
                "initialize" => serde_json::from_value::<InitializeParams>(message).is_err(),
                "process" => serde_json::from_value::<ProcessParams>(message).is_err(),
                _ => serde_json::from_value::<ProcessResult>(message).is_err(),
            };
            assert!(rejected, "{kind} 应拒绝未知字段");
        }
        // input 与 output 本身是任意 JSON：里面的字段不受影响，由核心按插件类型另行校验
        let nested = serde_json::json!({ "output": { "anything": 1, "extra": 2 } });
        assert!(serde_json::from_value::<ProcessResult>(nested).is_ok());
    }
}
