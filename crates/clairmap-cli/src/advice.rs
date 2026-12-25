//! 将核心的结构化提示呈现为可复制的命令行建议。

use clairmap_contracts::cli::{CommandAdvice, ErrorCode};
use clairmap_core::text::safe_display;
use serde_json::Value;

pub(crate) fn explain_split_retry(
    code: ErrorCode,
    advice: Option<&mut CommandAdvice>,
    qa_from_stdin: bool,
) {
    let Some(advice) = advice.filter(|_| code == ErrorCode::EntityIdSplit) else {
        return;
    };
    // 没有当前一方也没有后继时，重跑或查看旧编号都没有用，核心的说明已写出路。
    if advice.params.get("successor_entity_ids") == Some(&Value::Array(Vec::new())) {
        return;
    }
    let old = advice
        .params
        .get("requested_entity_id")
        .and_then(entity_show);
    let successors: Vec<_> = advice
        .params
        .get("successor_entity_ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(entity_show)
        .filter(|command| Some(command) != old.as_ref())
        .collect();
    if advice
        .params
        .get("can_confirm_current")
        .and_then(Value::as_bool)
        == Some(true)
    {
        advice
            .message
            .push_str(" 请在交互终端里重跑这条命令（去掉 --json 和 --quiet），并按提示确认。");
    } else {
        advice.message.push_str(" 核对编号后，在交互终端里重跑这条命令（去掉 --json 和 --quiet），如有确认提示请按提示确认。");
    }
    if qa_from_stdin {
        advice
            .message
            .push_str(" 同时去掉 --stdin，在终端里重新输入问题。");
    }
    if let Some(old) = old {
        advice
            .message
            .push_str(&format!(" 在同一项目中运行 {old} 查看旧编号。"));
    }
    if !successors.is_empty() {
        advice.message.push_str(&format!(
            " 分别运行 {} 查看已核实的后继。",
            successors.join("、")
        ));
    }
}

fn entity_show(value: &Value) -> Option<String> {
    let id = value.as_str()?;
    let hex = id.strip_prefix("ent_")?;
    (hex.len() == 32 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("clairmap entity show {id}"))
}

/// 决定被拒时，原因后面补一条能照抄的命令。
fn decision_step(advice: &CommandAdvice, message: &str, project: &str) -> String {
    let id = |key: &str, prefix: &str| {
        advice.params.get(key).and_then(Value::as_str).filter(|id| {
            id.strip_prefix(prefix)
                .is_some_and(|hex| hex.len() == 32 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        })
    };
    let document = id("document_id", "doc_");
    let command = match advice.code.as_str() {
        "entity.already_registered" => {
            id("entity_id", "ent_").map(|id| format!("clairmap entity show {id}"))
        }
        // 等口令、暂缓的，推进流水线轮不到它。
        "entity.document_unsettled" => {
            match (advice.params.get("needs").and_then(Value::as_str), document) {
                (Some("password"), _) => Some("clairmap password add".to_owned()),
                (Some("resume"), _) => Some("clairmap parse run --resume-held".to_owned()),
                (Some("retry_extract"), _) => Some("clairmap extract run --retry-failed".to_owned()),
                (Some("reextract"), Some(id)) => Some(format!("clairmap extract run --doc {id}")),
                (Some("incomplete"), Some(id)) => Some(format!("clairmap doc show {id}")),
                _ => Some("clairmap pipeline run".to_owned()),
            }
        }
        "entity.mention_gone" => document.map(|id| format!("clairmap mention list --doc {id}")),
        _ => match advice.params.get("next").and_then(Value::as_str) {
            Some("reextract" | "unrecognized") => document.map(|id| format!("clairmap extract run --doc {id}")),
            Some("register") => {
                id("mention_id", "men_").map(|id| format!("clairmap entity create {id}"))
            }
            Some("enable_ocr") => document.map(|id| {
                format!(
                    "clairmap config set ocr.enabled true，再依次运行 clairmap parse run --ocr-pending、clairmap mention list --doc {id}"
                )
            }),
            Some("find") => document.map(|id| format!("clairmap mention list --doc {id}")),
            _ => None,
        },
    };
    match command {
        Some(command) => format!("{message} 运行 {command}{project}。"),
        None => message.to_owned(),
    }
}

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
        "entity.retired"
        | "entity.mention_gone"
        | "entity.document_unsettled"
        | "entity.already_registered" => decision_step(advice, &message, &project),
        "graph.totals_pending" => {
            format!("{message} 运行 clairmap pipeline run{project} 可以算完。")
        }
        "extract.continue" => format!("clairmap extract run  # {message}"),
        "extract.diagnose" | "extract.upgrade" => format!("clairmap doctor  # {message}"),
        "extract.model_dictionary_broken" => {
            format!("{message} 撤销用 clairmap llm dictionary-revoke{project}。")
        }
        "extract.reextract" => {
            let steps = format!(
                "先运行 clairmap extract run --stale{project}，再运行 clairmap pipeline run{project}。"
            );
            if advice.params.get("judgements_at_risk") == Some(&Value::Bool(true)) {
                // 整批重抽没有排除几份的办法，所以先配模型；真要避开只能逐份抽。
                format!(
                    "{message} 模型配置见 clairmap llm config-list，测试用 clairmap llm test。配好以后，{steps} 不想配模型的，用 clairmap extract status --outdated-judgements{project} 看是哪几份，其余的逐份运行 clairmap extract run --doc <资料编号>{project}。"
                )
            } else {
                format!("{message} {steps}")
            }
        }
        "extract.reextracting" => {
            format!("{message} 没在跑的话，运行 clairmap pipeline run{project} 接着做。")
        }
        "extract.view_mentions" => format!("clairmap mention list  # {message}"),
        "extract.retry_failed" => format!("clairmap extract run --retry-failed  # {message}"),
        "extract.view_status" => format!("clairmap extract status  # {message}"),
        _ => message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: PLT-019、LLM-006
    #[test]
    fn plt_019_llm_006_reextract_advice_is_a_command_for_that_project() {
        let advice = CommandAdvice::new("extract.reextract", "还有 2 份没用上模型词表。")
            .with_param("project", "01a2a206-3c61-7788-b2a2-97acc78883cd");
        assert_eq!(
            text(&advice),
            "还有 2 份没用上模型词表。 先运行 clairmap extract run --stale \
             --project 01a2a206-3c61-7788-b2a2-97acc78883cd，再运行 clairmap pipeline run \
             --project 01a2a206-3c61-7788-b2a2-97acc78883cd。"
        );
        // 整批重抽会连旧判断补不回来的几份一起抽：先叫人配模型，要避开就逐份，不能说“其余的先整批跑”。
        let hold = text(&advice.with_param("judgements_at_risk", true));
        let at = |part: &str| {
            hold.find(part)
                .unwrap_or_else(|| panic!("没有 {part}：{hold}"))
        };
        assert!(
            at("clairmap llm test") < at("extract run --stale"),
            "{hold}"
        );
        assert!(
            at("extract status --outdated-judgements") < at("extract run --doc"),
            "{hold}"
        );
        assert!(!hold.contains("其余的先"), "{hold}");
    }

    // REQ: PLT-019
    #[test]
    fn plt_019_running_reextraction_is_continued_not_restarted() {
        let advice = CommandAdvice::new("extract.reextracting", "正在重抽，还差 3 份资料。");
        let shown = text(&advice);
        assert!(shown.contains("clairmap pipeline run"), "{shown}");
        assert!(
            !shown.contains("--stale") && !shown.contains("finding run"),
            "{shown}"
        );
    }

    // REQ: GRF-005
    #[test]
    fn grf_005_totals_advice_only_suggests_a_command_that_helps() {
        let shown = |code| {
            text(
                &CommandAdvice::new(code, "说明。")
                    .with_param("project", "01a2a206-3c61-7788-b2a2-97acc78883cd"),
            )
        };
        assert_eq!(
            shown("graph.totals_pending"),
            "说明。 运行 clairmap pipeline run --project 01a2a206-3c61-7788-b2a2-97acc78883cd 可以算完。"
        );
        assert_eq!(shown("graph.totals_unavailable"), "说明。");
    }
}
