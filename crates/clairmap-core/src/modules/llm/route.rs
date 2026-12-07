//! 档位与路由（LLM-006；ADR-0041 D109）。
//!
//! - 两个维度：去向类别（`kind`）决定出机闸门，档位（`tier`）决定能做哪些任务、分块多大、输出多长；
//! - 路由：在配好的、有档位的、不是在线服务的配置里，选**满足任务最低档位的最低一档**（同档时默认配置优先，再按名字）；
//!   用户可以按任务固定配置（`--config`），固定的配置没测过档位也照用；
//! - 没有可用的配置时跳过并说明“需要 N 档以上的模型”；一个模型都没配时什么也不做、不报错（0 档）。

use clairmap_contracts::llm_cmd::{LlmKind, LlmSkip, LlmTask, TIER_MAX};

use super::store::global::ConfigRow;

/// 一个档位的处理参数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Profile {
    /// 一次调用的资料字符数上限（分块大小）。
    pub(crate) chunk_chars: usize,
    /// 输出 token 上限。
    pub(crate) max_tokens: u32,
    /// 输出列表的项数上限。
    pub(crate) max_items: u32,
    /// 抽取时是否要关系。1 档不要：小模型的关系抽取不够准（用户 2026-12-07 定，ADR-0041），只抽实体。
    pub(crate) relations: bool,
}

/// 档位 → 处理参数。没有档位（固定使用没测过的配置）按 1 档处理。
pub(crate) fn profile(tier: Option<u8>) -> Profile {
    match tier.unwrap_or(1) {
        0 | 1 => Profile {
            chunk_chars: 1500,
            max_tokens: 1024,
            max_items: 24,
            relations: false,
        },
        2 => Profile {
            chunk_chars: 6000,
            max_tokens: 2048,
            max_items: 64,
            relations: true,
        },
        _ => Profile {
            chunk_chars: 16000,
            max_tokens: 4096,
            max_items: 128,
            relations: true,
        },
    }
}

/// 路由不到时的跳过原因。
pub(crate) fn skip(
    task: LlmTask,
    document_id: Option<&str>,
    code: &str,
    needs_tier: Option<u8>,
    message: String,
) -> LlmSkip {
    LlmSkip {
        task,
        document_id: document_id.map(str::to_string),
        code: code.to_string(),
        needs_tier,
        message,
    }
}

/// 为一个任务选配置。`pinned` 是用户固定的配置名。
pub(crate) fn choose<'c>(
    configs: &'c [ConfigRow],
    task: LlmTask,
    pinned: Option<&str>,
    document_id: Option<&str>,
) -> Result<&'c ConfigRow, LlmSkip> {
    let need = task.min_tier();
    if let Some(name) = pinned {
        let Some(config) = configs
            .iter()
            .find(|config| config.name.eq_ignore_ascii_case(name))
        else {
            return Err(skip(
                task,
                document_id,
                "no_config",
                None,
                format!("没有名为 {name} 的模型配置"),
            ));
        };
        if config.kind == LlmKind::Online {
            return Err(skip(
                task,
                document_id,
                "gate",
                None,
                "在线服务在假名化（LLM-011，M4）可用之前不能处理项目数据".into(),
            ));
        }
        return Ok(config);
    }
    if configs.is_empty() {
        return Err(skip(
            task,
            document_id,
            "no_config",
            Some(need),
            "没有配置模型：跳过（不影响其他功能）".into(),
        ));
    }
    let mut usable: Vec<&ConfigRow> = configs
        .iter()
        .filter(|config| config.kind != LlmKind::Online)
        .filter(|config| {
            config
                .tier
                .is_some_and(|tier| tier >= need && tier < TIER_MAX)
        })
        .collect();
    usable.sort_by_key(|config| (config.tier, !config.is_default, config.name.to_lowercase()));
    if let Some(config) = usable.first() {
        return Ok(config);
    }
    let message = if configs.iter().all(|config| config.kind == LlmKind::Online) {
        format!(
            "需要 {need} 档以上的模型：在线服务在假名化（M4）可用之前不能处理项目数据，请配置本地或自托管的模型"
        )
    } else if configs
        .iter()
        .any(|config| config.kind != LlmKind::Online && config.tier.is_none())
    {
        format!("需要 {need} 档以上的模型：现有配置还没有档位，先运行 clairmap llm test 写入档位")
    } else {
        format!("需要 {need} 档以上的模型")
    };
    Err(skip(task, document_id, "needs_tier", Some(need), message))
}

/// 粗估文本的 token 数（中文约 1 字 1 token，ASCII 约 4 字符 1 token）。
pub(crate) fn estimate_tokens(text_chars: usize, ascii_chars: usize) -> u64 {
    let other = text_chars.saturating_sub(ascii_chars);
    (other + ascii_chars.div_ceil(4)) as u64
}

/// 系统提示的大致 token 数（模板固定，按 500 计）。
pub(crate) const SYSTEM_TOKENS: u64 = 500;

/// 剩余时间（秒）：输入按提示词处理速度、输出按生成速度（输出按上限的四分之一估）。配置没有测过速度为 `None`。
pub(crate) fn eta_seconds(config: &ConfigRow, input_tokens: u64, chunks: u64) -> Option<u64> {
    let prompt = config.prompt_mtps.filter(|rate| *rate > 0)? as f64 / 1000.0;
    let generate = config.generate_mtps.filter(|rate| *rate > 0)? as f64 / 1000.0;
    let output = chunks as f64 * f64::from(profile(config.tier).max_tokens) / 4.0;
    let input = input_tokens as f64 + chunks as f64 * SYSTEM_TOKENS as f64;
    Some((input / prompt + output / generate).ceil() as u64)
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::llm_cmd::LlmProtocol;

    use super::*;

    fn config(name: &str, kind: LlmKind, tier: Option<u8>, default: bool) -> ConfigRow {
        ConfigRow {
            config_id: format!("id-{name}"),
            name: name.into(),
            protocol: LlmProtocol::Openai,
            base_url: "http://127.0.0.1:8080/v1".into(),
            model: "m".into(),
            kind,
            kind_declared: false,
            tier,
            tier_source: None,
            structured: None,
            prompt_mtps: Some(40_000),
            generate_mtps: Some(8_000),
            context_tokens: None,
            has_api_key: false,
            is_default: default,
            created_hlc: 1,
            tested_hlc: None,
        }
    }

    #[test]
    fn llm_006_lowest_sufficient_tier_wins() {
        let configs = vec![
            config("big", LlmKind::SelfHosted, Some(3), true),
            config("small", LlmKind::Local, Some(1), false),
            config("cloud", LlmKind::Online, Some(4), false),
        ];
        assert_eq!(
            choose(&configs, LlmTask::NoteExtract, None, None)
                .unwrap()
                .name,
            "small"
        );
        // 固定配置优先。
        assert_eq!(
            choose(&configs, LlmTask::NoteExtract, Some("big"), None)
                .unwrap()
                .name,
            "big"
        );
        // 在线服务不处理项目数据。
        assert_eq!(
            choose(&configs, LlmTask::Classify, Some("cloud"), None)
                .unwrap_err()
                .code,
            "gate"
        );
    }

    #[test]
    fn llm_006_no_model_means_skip_with_tier_message() {
        let skip = choose(&[], LlmTask::Classify, None, None).unwrap_err();
        assert_eq!(skip.code, "no_config");
        let untested = vec![config("x", LlmKind::Local, None, true)];
        let skip = choose(&untested, LlmTask::Classify, None, Some("doc_1")).unwrap_err();
        assert_eq!(skip.code, "needs_tier");
        assert_eq!(skip.needs_tier, Some(1));
        assert!(skip.message.starts_with("需要 1 档以上的模型"));
        let online = vec![config("cloud", LlmKind::Online, Some(4), true)];
        assert_eq!(
            choose(&online, LlmTask::Classify, None, None)
                .unwrap_err()
                .code,
            "needs_tier"
        );
    }

    #[test]
    fn llm_009_eta_uses_measured_speed() {
        let config = config("small", LlmKind::Local, Some(1), true);
        // 输入 1000 + 系统 500 → 1500 / 40 = 37.5 秒；输出按上限的四分之一 256 / 8 = 32 秒。
        assert_eq!(eta_seconds(&config, 1000, 1), Some(70));
        let mut untested = config;
        untested.generate_mtps = None;
        assert_eq!(eta_seconds(&untested, 1000, 1), None);
    }
}
