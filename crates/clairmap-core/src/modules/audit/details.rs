//! 按动作分类的 `detail` 构造器（ADR-0028 第 5 条、LOG-004）。
//!
//! 每个函数对应 docs/specs/log-events.md 第 3 节里一类动作需要记录的补充信息，只含计数、ID、枚举、哈希，
//! 不含名称或明文：参数里的文本一律是 ID，枚举值是写死的标识（`&'static str`），数值是 `u64`。
//! 命令层在写入口里用 `Tx::set_detail` 或 `OpSpec::detail` 带上它们。后续动作按同一风格追加。

use clairmap_contracts::audit::Via;

use crate::infra::db::AuditDetail;

// 以下各构造器只有测试使用：对应的命令随各自的切片接入——导出（RPT-002）、MCP（MCP-008）、
// 遮挡模式（SEC-012，切片 9）、项目导出包（SEC-013）；接入时去掉各自的放行（主密钥导出与导入已在切片 2b 接入）。

/// 导出（RPT-002）：范围、格式、是否含明文、条目数。`scope` 与 `format` 是写死的枚举，如 `project` / `report` 与 `json` / `html`。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn export(
    scope: &'static str,
    format: &'static str,
    includes_plaintext: bool,
    items: u64,
) -> AuditDetail {
    AuditDetail::new()
        .label("scope", scope)
        .label("format", format)
        .flag("includes_plaintext", includes_plaintext)
        .count("items", items)
}

/// 模型调用（LOG-006、LLM-002）：配置名（配置名只允许 ASCII 字母、数字与 `._-`，是安全的标识）、去向类别（`local`、
/// `self-hosted`、`online`）、这次连接复核出的地址类别（`loopback`、`private`、`public`；被闸门拦下、没有连接时没有）与
/// 结果状态（`ok`、`invalid_output`、`error`、`cancelled`，探针另有 `probe`）。
pub(crate) fn llm_call(
    config: &str,
    kind: &'static str,
    address_class: Option<&'static str>,
    status: &'static str,
) -> AuditDetail {
    let detail = AuditDetail::new()
        .id("config", config)
        .label("kind", kind)
        .label("status", status);
    match address_class {
        Some(class) => detail.label("address_class", class),
        None => detail,
    }
}

/// MCP 工具调用（MCP-008）：调用方 ID、工具标识、返回的数据量。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn mcp_call(caller_id: &str, tool: &'static str, returned_bytes: u64) -> AuditDetail {
    AuditDetail::new()
        .id("caller_id", caller_id)
        .label("tool", tool)
        .count("returned_bytes", returned_bytes)
}

/// 遮挡模式下查看凭据明文（SEC-012）：查看的条数。对象 ID 放在事件的 `target`。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn reveal(items: u64) -> AuditDetail {
    AuditDetail::new().count("items", items)
}

/// 开启或关闭遮挡模式（SEC-012）。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn mask_mode_change(enabled: bool) -> AuditDetail {
    AuditDetail::new().flag("enabled", enabled)
}

/// 项目导出包的导出与导入（SEC-013）：保护方式（`passphrase`、`master_key` 等）与文档数。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn project_transfer(protection: &'static str, documents: u64) -> AuditDetail {
    AuditDetail::new()
        .label("protection", protection)
        .count("documents", documents)
}

/// 主密钥导出与导入（SEC-014）：保护方式。导入用 [`key_import`]。
pub(crate) fn key_transfer(protection: &'static str) -> AuditDetail {
    AuditDetail::new().label("protection", protection)
}

/// 主密钥导入（SEC-014，log-events.md 第 3.1 节）：保护方式、是否延后补记、导入时间（来自待补记标记）；
/// 延后补记的另带 `recorded_via`：补记它的那个命令的入口（事件自己的入口是执行导入的入口）。
pub(crate) fn key_import(
    protection: &'static str,
    imported_at: &str,
    recorded_via: Option<Via>,
) -> AuditDetail {
    let detail = key_transfer(protection)
        .flag("deferred", recorded_via.is_some())
        .id("imported_at", imported_at);
    match recorded_via {
        Some(via) => detail.label("recorded_via", via_label(via)),
        None => detail,
    }
}

/// 入口在 JSON 里的文本（与契约 `Via` 的序列化一致，测试核对），给 `detail` 里的枚举值用。
pub(crate) fn via_label(via: Via) -> &'static str {
    match via {
        Via::Cli => "cli",
        Via::Gui => "gui",
        Via::Mcp => "mcp",
        Via::Watch => "watch",
        Via::Plugin => "plugin",
        Via::Sync => "sync",
        Via::Api => "api",
    }
}

/// 批次类操作（导入、解析、抽取）收尾时的计数汇总。
// 只有测试使用：导入的收尾自带 `finish_detail`（modules/ingest/resume.rs，按 `finish_by_ref` 重试），
// 解析与抽取的批次类操作（切片 3 起）才用这里的通用汇总
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn batch_counts(succeeded: u64, failed: u64, skipped: u64) -> AuditDetail {
    AuditDetail::new()
        .count("succeeded", succeeded)
        .count("failed", failed)
        .count("skipped", skipped)
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    fn value(detail: AuditDetail) -> Value {
        detail.into_value().expect("合规").expect("非空")
    }

    #[test]
    fn log_004_detail_constructors_produce_only_counts_ids_enums_and_hashes() {
        let samples = [
            value(export("project", "json", false, 12)),
            value(llm_call("qwen3.5-4b", "local", Some("loopback"), "ok")),
            value(mcp_call(
                "0190aaaa-0000-7000-8000-0000000000a2",
                "search",
                2048,
            )),
            value(reveal(3)),
            value(mask_mode_change(true)),
            value(project_transfer("passphrase", 10_000)),
            value(key_transfer("passphrase")),
            value(key_import(
                "none",
                "2026-12-01T08:09:10.123Z",
                Some(Via::Mcp),
            )),
            value(batch_counts(98, 1, 1)),
        ];
        for sample in samples {
            for (key, field) in sample.as_object().expect("对象") {
                match field {
                    Value::Number(number) => assert!(number.is_u64(), "{key}"),
                    Value::Bool(_) => {}
                    Value::String(text) => {
                        assert!(text.is_ascii(), "{key} 含非 ASCII 字符");
                        assert!(!text.contains(' '), "{key} 含空格");
                    }
                    other => panic!("{key} 出现了意外的类型：{other:?}"),
                }
            }
        }
    }

    /// `recorded_via` 的文本与契约 `Via` 的序列化逐个一致（新增入口时这里的对照表必须跟上，否则补记的事件记错入口）；
    /// 立即记的导入没有 `recorded_via`、`deferred` 为假。
    // REQ: LOG-001
    #[test]
    fn log_001_key_import_details_name_the_recording_entry_point_only_when_deferred() {
        for via in [
            Via::Cli,
            Via::Gui,
            Via::Mcp,
            Via::Watch,
            Via::Plugin,
            Via::Sync,
            Via::Api,
        ] {
            assert_eq!(
                Some(via_label(via).to_string()),
                crate::infra::db::enum_text(&via)
            );
            let deferred = value(key_import("none", "2026-12-01T08:09:10.123Z", Some(via)));
            assert_eq!(deferred["deferred"], true);
            assert_eq!(deferred["recorded_via"], via_label(via));
        }
        let immediate = value(key_import("none", "2026-12-01T08:09:10.123Z", None));
        assert_eq!(immediate["deferred"], false);
        assert!(immediate.get("recorded_via").is_none());
        assert_eq!(immediate["imported_at"], "2026-12-01T08:09:10.123Z");
    }

    #[test]
    fn log_004_detail_constructors_reject_names_passed_as_ids() {
        assert!(
            llm_call("公司内部模型", "online", None, "error")
                .into_value()
                .is_err()
        );
        assert!(
            mcp_call("Claude Desktop", "search", 1)
                .into_value()
                .is_err()
        );
    }
}
