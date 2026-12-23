//! 档位与路由（LLM-006；ADR-0041 D109）。
//!
//! - 两个维度：去向类别（`kind`）决定出机闸门，档位（`tier`）决定能做哪些任务、分块多大、输出多长；
//! - 路由：在配好的、有档位的、不是在线服务的配置里，选**满足任务最低档位的最低一档**（同档时默认配置优先，再按名字）；
//!   用户可以按任务固定配置（`--config`），固定的配置没测过档位也照用；
//! - 没有可用的配置时跳过并说明“需要 N 档以上的模型”；一个模型都没配时什么也不做、不报错（0 档）。

use clairmap_contracts::cli::CommandAdvice;
use clairmap_contracts::llm_cmd::{LlmKind, LlmSkip, LlmTask, ResourceLevel, TIER_MAX};

use super::store::global::ConfigRow;

/// D122 第 3 点。未测资源时保守按 A，未定能力档不启动放宽。
pub(super) fn relaxation(
    tier: Option<u8>,
    resource: Option<ResourceLevel>,
) -> Option<(
    clairmap_contracts::rulepack::RelaxLevel,
    crate::modules::extract::RelaxGrouping,
)> {
    use crate::modules::extract::RelaxGrouping::{Grouped, Individual, SecretsIndividual};
    use ResourceLevel::{A, B, C};
    use clairmap_contracts::rulepack::RelaxLevel::{L1, L2};
    match (tier, resource.unwrap_or(A)) {
        (Some(1), A) => Some((L1, Grouped)),
        (Some(1), B) | (Some(2), A) => Some((L1, SecretsIndividual)),
        (Some(1), C) | (Some(2), B) => Some((L2, SecretsIndividual)),
        (Some(2), C) | (Some(3), _) => Some((L2, Individual)),
        _ => None,
    }
}

/// 账号及秘密列只使用通过完整能力探针的本机或自托管配置。
pub(super) fn access_columns_admitted(config: &ConfigRow) -> bool {
    config.kind != LlmKind::Online
        && config.tier.is_some_and(|tier| tier >= 2)
        && config.access_columns_admitted
        && config.structured.is_some()
}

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

/// 给系统提示与输出上限预留空间，剩余按每字符一个 token 保守计算。
pub(crate) fn chunk_limit(profile: Profile, context: u32) -> usize {
    profile.chunk_chars.min(
        context
            .saturating_sub(profile.max_tokens + SYSTEM_TOKENS as u32)
            .max(1) as usize,
    )
}

pub(crate) fn config_profile(config: &ConfigRow) -> Profile {
    let mut selected = profile(config.tier);
    selected.relations = config.relations_admitted.unwrap_or(selected.relations);
    if let Some(context) = config.context_tokens.and_then(|n| u32::try_from(n).ok()) {
        selected.chunk_chars = chunk_limit(selected, context);
    }
    selected
}

/// 以每块典型生成量估算八小时吞吐；资源级与能力档分别保存。
pub(crate) fn resource_level(
    tier: u8,
    context: u32,
    read: f64,
    write: f64,
    lanes: u8,
) -> Option<ResourceLevel> {
    if !(read.is_finite() && read > 0.0 && write.is_finite() && write > 0.0) {
        return None;
    }
    let profile = profile(Some(tier));
    let chars = chunk_limit(profile, context) as f64;
    let input = chars * 0.7 + SYSTEM_TOKENS as f64;
    let output = f64::from(profile.max_tokens) / 5.0;
    let nightly = 28_800.0 * f64::from(lanes) * chars / (input / read + output / write);
    Some(if nightly < 2_000_000.0 {
        ResourceLevel::A
    } else if nightly <= 20_000_000.0 {
        ResourceLevel::B
    } else {
        ResourceLevel::C
    })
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
        advice: None,
    }
}

pub(crate) fn skip_with_advice(
    task: LlmTask,
    document_id: Option<&str>,
    code: &str,
    needs_tier: Option<u8>,
    advice: CommandAdvice,
) -> LlmSkip {
    let mut skipped = skip(task, document_id, code, needs_tier, advice.message.clone());
    skipped.advice = Some(Box::new(advice));
    skipped
}

/// 批量块抽取先过滤资源不足的配置，再选最低能力档。
pub(crate) fn choose_for_scope<'c>(
    configs: &'c [ConfigRow],
    task: LlmTask,
    pinned: Option<&str>,
    document_id: Option<&str>,
    bulk: bool,
) -> Result<&'c ConfigRow, LlmSkip> {
    let need = task.min_tier();
    let allowed = |config: &ConfigRow| {
        if !bulk || task != LlmTask::BlockExtract {
            return true;
        }
        match config.resource_level {
            Some(ResourceLevel::A) => false,
            Some(ResourceLevel::B | ResourceLevel::C) => true,
            // 升级后的旧配置在未重测资源时沿用其已有的能力档行为。
            None => config.tier.is_some_and(|tier| tier >= 2),
        }
    };
    let scope_skip = || {
        let advice = CommandAdvice::new(
            "llm.select_document",
            "批量块抽取需要资源级 B 或 C。未测资源的旧配置需要 2 档，也可单独选择一份文档。",
        );
        skip_with_advice(task, document_id, "needs_tier", Some(2), advice)
    };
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
        return if allowed(config) {
            Ok(config)
        } else {
            Err(scope_skip())
        };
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
        .filter(|config| config.kind != LlmKind::Online && allowed(config))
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
    if bulk
        && task == LlmTask::BlockExtract
        && configs
            .iter()
            .any(|c| c.kind != LlmKind::Online && !allowed(c))
    {
        return Err(scope_skip());
    }
    if let Some(config) = configs
        .iter()
        .filter(|config| config.kind != LlmKind::Online && config.tier.is_none())
        .min_by_key(|config| (!config.is_default, &config.name))
    {
        let advice = CommandAdvice::new(
            "llm.test_needed",
            format!("需要 {need} 档以上的模型。现有配置还没有档位，可先测试。"),
        )
        .with_param("config", config.name.as_str());
        return Err(skip_with_advice(
            task,
            document_id,
            "needs_tier",
            Some(need),
            advice,
        ));
    }
    let message = if configs.iter().all(|config| config.kind == LlmKind::Online) {
        format!(
            "需要 {need} 档以上的模型。在线服务在假名化（M4）可用之前不能处理项目数据，请配置本地或自托管的模型"
        )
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

/// 模型请求的输出 token 上限。
pub(super) fn output_token_limit(tier: Option<u8>, task: LlmTask) -> u32 {
    match task {
        LlmTask::HitJudge => 8,
        _ => profile(tier).max_tokens,
    }
}

/// 剩余时间（秒）：命中判断按完整输出上限估，其他任务按上限的四分之一估。未测速返回 `None`。
pub(crate) fn eta_seconds(
    config: &ConfigRow,
    task: LlmTask,
    input_tokens: u64,
    chunks: u64,
) -> Option<u64> {
    let prompt = config.prompt_mtps.filter(|rate| *rate > 0)? as f64 / 1000.0;
    let generate = config.generate_mtps.filter(|rate| *rate > 0)? as f64 / 1000.0;
    let limit = f64::from(output_token_limit(config.tier, task));
    let output_per_chunk = if task == LlmTask::HitJudge {
        limit
    } else {
        limit / 4.0
    };
    let output = chunks as f64 * output_per_chunk;
    let input = input_tokens as f64 + chunks as f64 * SYSTEM_TOKENS as f64;
    Some((input / prompt + output / generate).ceil() as u64)
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::llm_cmd::LlmProtocol;

    use super::*;

    #[test]
    fn ext_005_llm_006_relaxation_follows_adr_tier_and_resource() {
        use crate::modules::extract::RelaxGrouping::{Grouped, Individual, SecretsIndividual};
        use ResourceLevel::{A, B, C};
        use clairmap_contracts::rulepack::RelaxLevel::{L1, L2};
        for (tier, resource, expect) in [
            (Some(0), Some(C), None),
            (None, Some(C), None),
            (Some(1), None, Some((L1, Grouped))),
            (Some(1), Some(A), Some((L1, Grouped))),
            (Some(1), Some(B), Some((L1, SecretsIndividual))),
            (Some(2), Some(A), Some((L1, SecretsIndividual))),
            (Some(1), Some(C), Some((L2, SecretsIndividual))),
            (Some(2), Some(B), Some((L2, SecretsIndividual))),
            (Some(2), Some(C), Some((L2, Individual))),
            (Some(3), Some(A), Some((L2, Individual))),
        ] {
            assert_eq!(relaxation(tier, resource), expect);
        }
    }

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
            resource_level: None,
            relations_admitted: None,
            access_columns_admitted: false,
            concurrency: None,
            prefix_cache: None,
            thinking: None,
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
            choose_for_scope(&configs, LlmTask::NoteExtract, None, None, false)
                .unwrap()
                .name,
            "small"
        );
        // 固定配置优先。
        assert_eq!(
            choose_for_scope(&configs, LlmTask::NoteExtract, Some("big"), None, false)
                .unwrap()
                .name,
            "big"
        );
        // 在线服务不处理项目数据。
        assert_eq!(
            choose_for_scope(&configs, LlmTask::Classify, Some("cloud"), None, false)
                .unwrap_err()
                .code,
            "gate"
        );
    }

    #[test]
    fn llm_006_bulk_routing_filters_resource_before_ability() {
        let mut a = config("slow", LlmKind::Local, Some(2), true);
        a.resource_level = Some(ResourceLevel::A);
        let mut b = config("parallel-small", LlmKind::Local, Some(1), false);
        b.resource_level = Some(ResourceLevel::B);
        let configs = [a, b];
        let task = LlmTask::BlockExtract;
        assert_eq!(
            choose_for_scope(&configs, task, None, None, true)
                .unwrap()
                .name,
            "parallel-small"
        );
        assert_eq!(
            choose_for_scope(&configs, task, Some("slow"), None, true)
                .unwrap_err()
                .code,
            "needs_tier"
        );
        assert_eq!(
            choose_for_scope(&configs, task, Some("slow"), None, false)
                .unwrap()
                .name,
            "slow"
        );
    }

    #[test]
    fn llm_006_no_model_means_skip_with_tier_message() {
        let skip = choose_for_scope(&[], LlmTask::Classify, None, None, false).unwrap_err();
        assert_eq!(skip.code, "no_config");
        let untested = vec![config("x", LlmKind::Local, None, true)];
        let skip =
            choose_for_scope(&untested, LlmTask::Classify, None, Some("doc_1"), false).unwrap_err();
        assert_eq!(skip.code, "needs_tier");
        assert_eq!(skip.needs_tier, Some(1));
        assert!(skip.message.starts_with("需要 1 档以上的模型"));
        let online = vec![config("cloud", LlmKind::Online, Some(4), true)];
        assert_eq!(
            choose_for_scope(&online, LlmTask::Classify, None, None, false)
                .unwrap_err()
                .code,
            "needs_tier"
        );
    }

    #[test]
    fn llm_009_eta_uses_measured_speed() {
        let config = config("small", LlmKind::Local, Some(1), true);
        // 输入 1000 + 系统 500 → 1500 / 40 = 37.5 秒；输出按上限的四分之一 256 / 8 = 32 秒。
        for task in LlmTask::ALL {
            if task == LlmTask::HitJudge {
                // 相同输入，生成按 8 / 8 = 1 秒。
                assert_eq!(eta_seconds(&config, task, 1000, 1), Some(39));
            } else {
                assert_eq!(eta_seconds(&config, task, 1000, 1), Some(70));
            }
        }
        let mut untested = config;
        untested.generate_mtps = None;
        assert_eq!(eta_seconds(&untested, LlmTask::BlockExtract, 1000, 1), None);
    }
}
