//! 将核心的结构化提示呈现为可复制的命令行建议。

use clairmap_contracts::cli::CommandAdvice;
use clairmap_core::text::safe_display;
use serde_json::Value;

pub(crate) fn text(advice: &CommandAdvice) -> String {
    let message = safe_display(&advice.message);
    let param = |key| advice.params.get(key).and_then(Value::as_str);
    let config = param("config")
        .filter(|name| {
            name.as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
        .map_or_else(String::new, |name| format!(" {name}"));
    let project = param("project")
        .filter(|id| id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
        .map_or_else(String::new, |id| format!(" --project {id}"));
    match advice.code.as_str() {
        "llm.test_needed" => format!("{message} 运行 clairmap llm test{config}。"),
        "llm.test_quick" => format!("{message} 运行 clairmap llm test{config} --quick。"),
        "llm.list_configs" => format!("{message} 运行 clairmap llm config-list。"),
        "llm.provide_key" => format!("{message} 用 --api-key-stdin 或 --api-key-env <变量名>。"),
        "llm.set_tier" => format!("{message} 运行 clairmap llm test{config} --tier <档位>。"),
        "llm.configure_self_hosted" => {
            format!("{message} 用 clairmap llm config-add --kind self-hosted。")
        }
        "llm.select_document" => format!("{message} 用 --document <文档>。"),
        "llm.rerun_task" => format!("{message} 用 --task 单独指定任务，去掉 --budget。"),
        "graph.backfill" => format!("{message} 运行 clairmap extract run --all{project}。"),
        "graph.republish_stale" => {
            format!("{message} 运行 clairmap extract run{project}，规则换版用 --stale。")
        }
        "graph.retry_projection" => {
            format!("{message} 运行 clairmap extract run{project} 重试，首次回填用 --all。")
        }
        "extract.continue" => format!("clairmap extract run  # {message}"),
        "extract.diagnose" | "extract.upgrade" => format!("clairmap doctor  # {message}"),
        "extract.view_mentions" => format!("clairmap mention list  # {message}"),
        "extract.retry_failed" => format!("clairmap extract run --retry-failed  # {message}"),
        "extract.view_status" => format!("clairmap extract status  # {message}"),
        _ => message,
    }
}
