//! MCP stdio 入口。标准流通信与工具分派均在核心。

mod protocol;
mod tools;

use std::{io, sync::Arc};

use clairmap_contracts::audit::Via;
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::mcp::{McpClientConfig, McpConfig, McpStdioStatus};

use crate::{CommandError, Engine};

fn config(engine: &Engine) -> Result<McpConfig, CommandError> {
    let location = engine.locations()?;
    crate::config::load(&location.data_dir.path)
        .map(|file| file.config.mcp)
        .map_err(|_| CommandError::usage("无法读取本机 MCP 设置"))
}

/// 查询本机的明文确认状态。
pub fn plaintext_status(engine: &Engine) -> Result<McpStdioStatus, CommandError> {
    Ok(McpStdioStatus {
        plaintext_confirmed: config(engine)?.plaintext_confirmed,
    })
}

/// 在标准流上提供逐行 JSON-RPC 服务。
pub fn serve_stdio(engine: &Engine, profile: Option<&str>) -> io::Result<()> {
    protocol::serve(engine_for(engine), profile)
}

fn engine_for(engine: &Engine) -> Engine {
    let mut fork = Engine::with_overrides(engine.overrides.clone()).with_via(Via::Mcp);
    fork.env = engine.env().clone();
    if engine.via == Via::Mcp {
        fork.state = std::sync::Mutex::new(engine.loaded_runtime());
    }
    fork
}

/// 测试：经真实的工具分派调用一次 `list_projects`，返回交给客户端的内容。
#[cfg(test)]
pub(crate) fn list_projects_for_tests(engine: &Engine, profile: &str) -> String {
    let mut service = tools::Service::new(engine_for(engine), Some(profile));
    let reply = service.call(
        serde_json::json!({ "name": "list_projects", "arguments": {} }),
        None,
        &std::sync::atomic::AtomicBool::new(false),
        &mut Vec::new(),
    );
    reply.expect("工具调用成功").to_string()
}

fn profile_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

impl Engine {
    /// 已授权的完整 ID 不能在项目删除或改名后匹配到其他项目的名称。
    pub(crate) fn check_mcp_project(
        &self,
        requested: Option<&str>,
        resolved: &str,
    ) -> Result<(), CommandError> {
        if let Some(access) = &self.mcp_access
            && (requested != Some(resolved) || !access.projects.iter().any(|id| id == resolved))
        {
            return Err(CommandError::new(
                ErrorCode::Denied,
                "项目不在客户端授权范围内",
            ));
        }
        Ok(())
    }
}

fn access(engine: &Engine, profile: Option<&str>) -> Result<Arc<McpClientConfig>, CommandError> {
    let config = config(engine)?;
    if !config.plaintext_confirmed {
        return Err(CommandError::new(
            ErrorCode::Denied,
            "MCP 明文提供尚未确认。请在本机终端运行 clairmap config set mcp.plaintext_confirmed true。",
        ));
    }
    profile
        .filter(|name| profile_name(name))
        .and_then(|name| config.clients.get(name))
        .cloned()
        .map(Arc::new)
        .ok_or_else(|| CommandError::new(ErrorCode::Denied, "MCP 客户端没有本机授权配置"))
}
