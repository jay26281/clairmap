//! MCP stdio 入口的参数与帮助。

use clairmap_contracts::mcp::{McpStdioParams, McpStdioStatus};
use serde_json::json;

use super::{ArgSpec, CommandSpec, Example};

const ARGS: &[ArgSpec] = &[
    ArgSpec::option("client", "客户端", "选择本机配置里的客户端授权"),
    ArgSpec::flag("status", "查看本机是否已确认向 MCP 提供明文"),
];

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::adapter::<McpStdioParams, McpStdioStatus>(
            "mcp",
            "经标准输入和标准输出为本机客户端提供 MCP 工具",
        )
        .args(ARGS)
        .sample(|_, _| json!({"status":true}))
        .examples(&[
            Example {
                note: "由 MCP 客户端启动",
                command: "clairmap mcp --client desktop",
            },
            Example {
                note: "查看明文确认状态",
                command: "clairmap mcp --status",
            },
        ]),
    ]
}
