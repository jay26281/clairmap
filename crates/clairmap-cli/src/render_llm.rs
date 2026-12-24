//! `llm` 命令组的文本呈现（LLM-001、LLM-006、LLM-008、LLM-009、LLM-010）。
//!
//! 只做排版，不增删信息。配置里没有 API Key（核心只给“有没有”）；候选的写法与证据来自资料，是不可信文本，经
//! `safe_display` 转义后才进终端。配置名、模型名、Base URL 也是用户输入，同样转义。

use clairmap_contracts::llm_cmd::{
    AddressClass, LlmCandidate, LlmCandidateList, LlmColumnRevokeResult, LlmConfigAddResult,
    LlmConfigChangeResult, LlmConfigDetail, LlmConfigList, LlmConfigView,
    LlmDictionaryUndoUpgradeResult, LlmHardware, LlmJobResult, LlmJobView, LlmKind,
    LlmModelDictionaryChange, LlmModelDictionaryList, LlmProtocol, LlmQueueReport, LlmRunReport,
    LlmStopped, LlmTask, LlmTemplateColumn, LlmTemplatePreviewResult, LlmTemplateSaveResult,
    LlmTestReport, LlmWarning, StructuredMode, TierSource,
};
use clairmap_core::text::safe_display;

use super::duration_text;

/// `llm` 组的渲染表：切片 1–8 与 M2 第一包的命令登记在 `render.rs` 的旧表里（渲染函数在本文件），
/// 此后新增的命令登记在这里。
pub(super) const RENDERERS: &[(&str, super::Renderer)] = &[
    ("llm.column-revoke", column_revoke),
    ("llm.template-preview", template_preview),
    ("llm.template-save", template_save),
    ("llm.dictionary-list", model_dictionary_list),
    ("llm.dictionary-revoke", model_dictionary_change),
    ("llm.dictionary-resume", model_dictionary_change),
    ("llm.dictionary-undo-upgrade", model_dictionary_undo_upgrade),
];

fn model_dictionary_list(data: &serde_json::Value) -> Option<String> {
    let list: LlmModelDictionaryList = serde_json::from_value(data.clone()).ok()?;
    let mut text = String::new();
    if let Some(notice) = list.upgrade {
        text.push_str(&format!("{}{}\n", notice.message, notice.fix));
    }
    if list.revoked {
        text.push_str("模型词表已撤销。\n");
        return Some(text);
    }
    if list.items.is_empty() {
        text.push_str("模型词表没有词条。\n");
        return Some(text);
    }
    if let Some(notice) = list.unknown_sources {
        text.push_str(&format!("{}{}\n", notice.message, notice.fix));
    }
    for term in list.items {
        let state = if term.enabled { "启用" } else { "停用" };
        let reason = term.reason.map_or_else(String::new, |reason| {
            format!("（{}）", safe_display(&reason))
        });
        text.push_str(&format!("{}  {state}{reason}\n", safe_display(&term.text)));
    }
    Some(text)
}

fn model_dictionary_undo_upgrade(data: &serde_json::Value) -> Option<String> {
    let result: LlmDictionaryUndoUpgradeResult = serde_json::from_value(data.clone()).ok()?;
    Some(format!("已恢复 {} 条升级时停用的词条。\n", result.restored))
}

fn model_dictionary_change(data: &serde_json::Value) -> Option<String> {
    let result: LlmModelDictionaryChange = serde_json::from_value(data.clone()).ok()?;
    if let (Some(discarded), Some(stopped)) = (result.discarded_unknown, result.stopped_unknown) {
        return Some(format!(
            "已清除 {discarded} 条未知来源登记，实际停用 {stopped} 条旧词条。运行 extract run --stale 退役旧命中。\n"
        ));
    }
    Some(
        if result.revoked {
            "模型词表已撤销；运行 extract run --stale 退役旧命中。\n"
        } else {
            "模型词表已允许从后续分析收集，旧词条不会复活。\n"
        }
        .into(),
    )
}

fn column_revoke(data: &serde_json::Value) -> Option<String> {
    let result: LlmColumnRevokeResult = serde_json::from_value(data.clone()).ok()?;
    Some(format!("已撤销 {} 条表头映射提及\n", result.retired))
}

fn template_columns(
    text: &mut String,
    columns: &[LlmTemplateColumn],
    prefix: &str,
    suffix: impl Fn(&LlmTemplateColumn) -> &'static str,
) {
    use std::fmt::Write;

    for entry in columns {
        let _ = writeln!(
            text,
            "{prefix}：第 {} 列（{}{}）",
            entry.column,
            entry.name_zh(),
            suffix(entry)
        );
    }
}

fn template_preview(data: &serde_json::Value) -> Option<String> {
    let result: LlmTemplatePreviewResult = serde_json::from_value(data.clone()).ok()?;
    let mut text = format!("默认拟保存 {} 列\n", result.columns);
    template_columns(&mut text, &result.included_columns, "拟保存", |_| "");
    template_columns(
        &mut text,
        &result.removed_columns,
        "去掉了",
        LlmTemplateColumn::exclusion_suffix_zh,
    );
    Some(text)
}

fn template_save(data: &serde_json::Value) -> Option<String> {
    let result: LlmTemplateSaveResult = serde_json::from_value(data.clone()).ok()?;
    let mut text = if result.changed {
        format!("已保存项目映射模板（{} 列）\n", result.columns)
    } else {
        format!("项目映射模板没有变化（{} 列）\n", result.columns)
    };
    template_columns(
        &mut text,
        &result.removed_columns,
        "去掉了",
        LlmTemplateColumn::exclusion_suffix_zh,
    );
    template_columns(&mut text, &result.restored_columns, "加回了", |_| "");
    Some(text)
}

fn kind_text(kind: LlmKind) -> &'static str {
    match kind {
        LlmKind::Local => "本机",
        LlmKind::SelfHosted => "自托管",
        LlmKind::Online => "在线服务",
    }
}

fn protocol_text(protocol: LlmProtocol) -> &'static str {
    match protocol {
        LlmProtocol::Openai => "OpenAI 兼容",
        LlmProtocol::Anthropic => "Anthropic",
    }
}

fn address_text(class: AddressClass) -> &'static str {
    match class {
        AddressClass::Loopback => "回环地址",
        AddressClass::Private => "私有地址",
        AddressClass::Public => "公网地址",
    }
}

fn mode_text(mode: StructuredMode) -> &'static str {
    match mode {
        StructuredMode::JsonSchema => "JSON Schema 约束",
        StructuredMode::ToolSchema => "工具调用 Schema 约束",
        StructuredMode::StrictParse => "提示词 + 严格解析",
    }
}

fn tier_text(config: &LlmConfigView) -> String {
    let tier = config.tier.map(|tier| {
        format!(
            "{tier}{}",
            config.resource_level.map_or("", |level| level.label())
        )
    });
    match (tier, config.tier_source) {
        (Some(tier), Some(TierSource::Probe)) => format!("{tier} 档（探测）"),
        (Some(tier), Some(TierSource::Manual)) => format!("{tier} 档（手动）"),
        (Some(tier), Some(TierSource::Online)) => format!("{tier} 档（在线服务）"),
        (Some(tier), None) => format!("{tier} 档"),
        (None, _) => "未分档".to_string(),
    }
}

fn warnings(list: &[LlmWarning]) -> String {
    list.iter()
        .map(|warning| {
            format!(
                "提醒：{}\n",
                warning
                    .advice
                    .as_deref()
                    .map_or_else(|| safe_display(&warning.message), crate::advice::text,)
            )
        })
        .collect()
}

fn config_block(config: &LlmConfigView) -> String {
    let mut text = format!(
        "{}{}\n  协议：{}  地址：{}\n  模型：{}\n  去向：{}{}  档位：{}\n",
        safe_display(&config.name),
        if config.is_default {
            "（缺省）"
        } else {
            ""
        },
        protocol_text(config.protocol),
        safe_display(&config.base_url),
        safe_display(&config.model),
        kind_text(config.kind),
        if config.kind_declared {
            "（声明）"
        } else {
            "（推断）"
        },
        tier_text(config),
    );
    let mut facts = Vec::new();
    if let Some(mode) = config.structured {
        facts.push(format!("结构化输出：{}", mode_text(mode)));
    }
    if let Some(speed) = &config.speed {
        facts.push(format!(
            "速度：提示词 {:.1}、生成 {:.1} token/秒",
            speed.prompt_tps, speed.generate_tps
        ));
    }
    if let Some(lanes) = config.concurrency {
        text.push_str(&format!("  并发：{lanes} 路\n"));
    }
    if let Some(cached) = config.prefix_cache {
        text.push_str(if cached {
            "  前缀缓存：有效\n"
        } else {
            "  前缀缓存：未见明显加速\n"
        });
    }
    if let Some(thinking) = &config.thinking {
        text.push_str(&format!("  关思考：{}\n", safe_display(thinking)));
    }
    if let Some(admitted) = config.relations_admitted {
        facts.push(if admitted {
            "关系：通过准入".into()
        } else {
            "关系：未通过准入".into()
        });
    }
    if let Some(context) = config.context_tokens {
        facts.push(format!("上下文：{context} token"));
    }
    facts.push(if config.has_api_key {
        "有 API Key".to_string()
    } else {
        "没有 API Key".to_string()
    });
    text.push_str(&format!("  {}\n", facts.join("；")));
    match &config.tested_at {
        Some(at) => text.push_str(&format!("  最近测试：{}\n", safe_display(at))),
        None => text.push_str("  还没有测试过（clairmap llm test 探测档位）\n"),
    }
    text
}

pub(super) fn config_add(result: &LlmConfigAddResult) -> String {
    let mut text = format!(
        "{}模型配置：\n",
        if result.replaced {
            "已覆盖"
        } else {
            "已加入"
        }
    );
    text.push_str(&config_block(&result.config));
    text.push_str(&warnings(&result.warnings));
    text
}

pub(super) fn config_list(list: &LlmConfigList) -> String {
    if list.configs.is_empty() {
        return "还没有模型配置：语义分析不会运行，其他功能不受影响。\n\
                加一个：clairmap llm config-add <名称> --protocol openai --base-url <地址> --model <模型>\n"
            .to_string();
    }
    let mut text = format!("模型配置（{} 个）：\n", list.configs.len());
    for config in &list.configs {
        text.push('\n');
        text.push_str(&config_block(config));
    }
    text
}

pub(super) fn config_detail(detail: &LlmConfigDetail) -> String {
    let mut text = config_block(&detail.config);
    match detail.address {
        Some(class) => text.push_str(&format!("  现在解析到：{}\n", address_text(class))),
        None => text.push_str("  现在解析不了 Base URL 的主机\n"),
    }
    text.push_str(&warnings(&detail.warnings));
    text
}

pub(super) fn config_change(result: &LlmConfigChangeResult) -> String {
    let mut text = if result.changed {
        format!("已更新：{}\n", safe_display(&result.name))
    } else {
        format!("没有变化：{}\n", safe_display(&result.name))
    };
    match &result.default {
        Some(name) => text.push_str(&format!("缺省配置：{}\n", safe_display(name))),
        None => text.push_str("现在没有缺省配置。\n"),
    }
    text
}

pub(super) fn test_report(report: &LlmTestReport) -> String {
    let mut text = format!("测试 {}：\n", safe_display(&report.config.name));
    if let Some(class) = report.address {
        text.push_str(&format!("  连接的是{}\n", address_text(class)));
    }
    for probe in &report.probes {
        let name = match probe.name.as_str() {
            "connect" => "连通",
            "structured" => "结构化输出",
            "speed" => "速度",
            "context" => "上下文",
            "accuracy" => "准确率",
            other => other,
        };
        let value = match (probe.name.as_str(), probe.value) {
            ("speed", Some(value)) => format!(" {value:.1} token/秒"),
            ("context", Some(value)) => format!(" {value:.0} token"),
            ("accuracy", Some(value)) => format!(" {:.0}%", value * 100.0),
            _ => String::new(),
        };
        let note = probe
            .note
            .as_deref()
            .map(|note| format!("（{}）", safe_display(note)))
            .unwrap_or_default();
        text.push_str(&format!(
            "  {} {}{}{}\n",
            if probe.passed { "通过" } else { "未过" },
            name,
            value,
            note
        ));
    }
    if let Some(tier) = report.suggested_tier {
        text.push_str(&format!("探针建议：{tier} 档\n"));
    }
    if report.interrupted {
        text.push_str("模型测试已中断，配置未写回。\n");
    } else {
        match report.applied_tier {
            Some(_) => text.push_str(&format!("现在的档位：{}\n", tier_text(&report.config))),
            None => text.push_str("现在没有档位：不会被自动选用\n"),
        }
    }
    text.push_str(&warnings(&report.warnings));
    text
}

pub(super) fn hardware(report: &LlmHardware) -> String {
    let mut text = format!(
        "本机：{} {}，{} 个逻辑核{}\n",
        safe_display(&report.os),
        safe_display(&report.arch),
        report.logical_cores,
        report
            .physical_cores
            .map(|cores| format!("（{cores} 个物理核）"))
            .unwrap_or_default()
    );
    if let Some(total) = report.memory_total_mb {
        text.push_str(&format!(
            "内存：{:.1} GiB{}\n",
            total as f64 / 1024.0,
            report
                .memory_available_mb
                .map(|free| format!("，可用 {:.1} GiB", free as f64 / 1024.0))
                .unwrap_or_default()
        ));
    }
    if !report.isa.is_empty() {
        text.push_str(&format!("指令集：{}\n", report.isa.join("、")));
    }
    if report.gpus.is_empty() {
        text.push_str(if report.gpu_detection {
            "显卡：没有检测到独立显卡\n"
        } else {
            "显卡：本平台不检测\n"
        });
    }
    for gpu in &report.gpus {
        text.push_str(&format!(
            "显卡：{}{}{}\n",
            safe_display(&gpu.vendor),
            gpu.memory_mb
                .map(|memory| format!("，显存 {:.1} GiB", memory as f64 / 1024.0))
                .unwrap_or_default(),
            if gpu.unified {
                "（统一内存）"
            } else {
                ""
            }
        ));
    }
    text.push_str(&format!(
        "建议档位：{}\n",
        if report.suggested_tier == 0 {
            "本机不适合跑模型（可以配置局域网里的自托管服务）".to_string()
        } else {
            format!("{} 档", report.suggested_tier)
        }
    ));
    for item in &report.recommendations {
        text.push_str(&format!(
            "  {} 档：{}，{}，约需 {:.1} GiB 内存。{}\n",
            item.tier,
            safe_display(&item.model_class),
            safe_display(&item.quantization),
            item.memory_mb as f64 / 1024.0,
            safe_display(&item.note)
        ));
    }
    for note in &report.notes {
        text.push_str(&format!("说明：{}\n", safe_display(note)));
    }
    text
}

fn task_text(task: LlmTask) -> &'static str {
    match task {
        LlmTask::Classify => "分类",
        LlmTask::HeaderMap => "表头映射",
        LlmTask::NoteExtract => "笔记抽取",
        LlmTask::BlockExtract => "块抽取",
        LlmTask::HitJudge => "规则命中判断",
    }
}

fn state_text(state: &str) -> &str {
    match state {
        "queued" => "排队",
        "running" => "处理中",
        "done" => "完成",
        "partial" => "部分完成",
        "failed" => "失败",
        "cancelled" => "已取消",
        other => other,
    }
}

fn job_line(job: &LlmJobView) -> String {
    let mut text = format!(
        "  {}  {}  文档 {}  {}  {}/{} 块",
        safe_display(&job.job_id),
        task_text(job.task),
        safe_display(&job.document_id),
        state_text(&job.state),
        job.chunks_done,
        job.chunks_total
    );
    if !job.config.is_empty() {
        text.push_str(&format!("  模型配置 {}", safe_display(&job.config)));
    }
    if let Some(eta) = job.eta_seconds {
        text.push_str(&format!("  约 {}", duration_text(eta)));
    }
    // 有逐块的说明时不再写类别代码。
    if let Some(error) = job.error.as_ref().filter(|_| job.gaps.is_none()) {
        text.push_str(&format!("  原因 {}", safe_display(error)));
    }
    text.push('\n');
    if let Some(gaps) = &job.gaps {
        text.push_str(&format!("    {}\n", safe_display(&gaps.message)));
    }
    text
}

fn candidate_line(candidate: &LlmCandidate) -> String {
    let value = candidate
        .value
        .as_deref()
        .map(safe_display)
        .unwrap_or_default();
    let mut text = match candidate.kind.as_str() {
        "relation" => format!(
            "    关系 {}：{} → {}",
            safe_display(&candidate.label),
            candidate
                .from
                .as_deref()
                .map(safe_display)
                .unwrap_or_default(),
            candidate
                .to
                .as_deref()
                .map(safe_display)
                .unwrap_or_default()
        ),
        "classification" => format!("    {}：{}", safe_display(&candidate.label), value),
        "column" => format!(
            "    列 {}：{}  （候选 {}{}）",
            safe_display(&candidate.label),
            value,
            safe_display(&candidate.candidate_id),
            if candidate.template == "header_template@1" {
                "，项目模板"
            } else {
                ""
            },
        ),
        "hit_judgement" => format!(
            "    {}：{}",
            candidate
                .mention_id
                .as_deref()
                .map(safe_display)
                .unwrap_or_default(),
            match candidate.label.as_str() {
                "true" => "支持命中",
                "false" => "疑似误报（仍保留）",
                _ => "拿不准",
            }
        ),
        _ => format!("    {}：{}", safe_display(&candidate.label), value),
    };
    if let (Some(block), Some(offset)) = (&candidate.block_id, candidate.offset) {
        text.push_str(&format!(
            "  @块 {} 第 {} 字起",
            safe_display(block),
            offset + 1
        ));
    }
    if let Some(reason) = &candidate.reason {
        text.push_str(&format!("  （已拒绝：{}）", safe_display(reason)));
    }
    text.push('\n');
    text
}

fn rerun(document: &str, task: LlmTask) -> String {
    format!(
        "clairmap llm run --document {} --task {}",
        safe_display(document),
        task.as_str()
    )
}

/// 模型服务用不了而停下：为什么，怎么接着跑。
/// `listed` 是停下时正在做的那份上面已经列过、给过重跑的命令。
fn stopped(stop: &LlmStopped, remaining: bool, listed: bool) -> String {
    let mut text = safe_display(&stop.message);
    if remaining {
        text.push_str("确认模型能用后，运行 clairmap llm queue-resume 接着跑。");
    }
    text.push_str("停下时正在做的那份不在队列里，要另外重跑");
    if !listed {
        text.push_str(&format!("：{}", rerun(&stop.document_id, stop.task)));
    }
    text.push_str("。\n");
    text
}

fn job_result(result: &LlmJobResult) -> String {
    let mut text = job_line(&result.job);
    if let Some(advice) = &result.advice {
        text.push_str(&format!("    {}\n", crate::advice::text(advice)));
    }
    if let Some(gaps) = &result.job.gaps
        && gaps.tries.is_none_or(|tries| tries < 2)
    {
        text.push_str(&format!(
            "    重跑：{}\n",
            rerun(&result.job.document_id, result.job.task)
        ));
    }
    if result.job.state == "failed" {
        text.push_str(&format!(
            "    失败，本轮未发布（{} 次调用）\n",
            result.calls
        ));
        return text;
    }
    text.push_str(&format!(
        "    {} 次调用，通过 {} 条，拒绝 {} 条，拿不准 {} 条\n",
        result.calls, result.accepted, result.rejected, result.uncertain
    ));
    text.push_str(if result.job.task == LlmTask::HitJudge {
        "    通过＝判为真，拒绝＝疑似误报。\n"
    } else {
        "    通过指通过落地核对，不等于判为真。\n"
    });
    if let Some(comparison) = &result.comparison {
        text.push_str(&format!(
            "    与上次（{}）相比：相同 {}，新增 {}，消失 {}\n",
            safe_display(&comparison.previous_template),
            comparison.same,
            comparison.added,
            comparison.removed
        ));
    }
    for candidate in result
        .candidates
        .iter()
        .filter(|candidate| candidate.reason.is_none())
        .take(20)
    {
        text.push_str(&candidate_line(candidate));
    }
    let shown = result
        .candidates
        .iter()
        .filter(|candidate| candidate.reason.is_none())
        .count();
    if shown > 20 {
        text.push_str(&format!(
            "    …另有 {} 条，用 clairmap llm candidates 查看\n",
            shown - 20
        ));
    }
    text
}

fn pause_progress(job: &LlmJobView) -> String {
    format!(
        "    上次做了 {}/{} 块，恢复后从第 0 块重做。\n",
        job.chunks_done, job.chunks_total
    )
}

pub(super) fn run_report(report: &LlmRunReport) -> String {
    let mut text = format!("入队 {} 个任务。\n", report.enqueued);
    for skip in &report.skipped {
        text.push_str(&format!(
            "  跳过 {}{}：{}\n",
            task_text(skip.task),
            skip.document_id
                .as_deref()
                .map(|id| format!("（文档 {}）", safe_display(id)))
                .unwrap_or_default(),
            skip.advice
                .as_deref()
                .map_or_else(|| safe_display(&skip.message), crate::advice::text)
        ));
    }
    if !report.results.is_empty() {
        text.push_str("处理结果：\n");
        for result in &report.results {
            text.push_str(&job_result(result));
            if report.paused && result.job.state == "queued" {
                text.push_str(&pause_progress(&result.job));
            }
        }
    }
    if report.busy {
        text.push_str("另一个进程正在处理本项目的语义分析队列，这次只入队。\n");
    }
    if report.budget_exhausted {
        text.push_str("预算不足以启动下一项任务；下次用 llm run --all --budget 继续。\n");
    }
    if let Some(stop) = &report.stopped {
        let listed = report
            .results
            .iter()
            .any(|result| result.job.document_id == stop.document_id && result.job.gaps.is_some());
        text.push_str(&stopped(stop, report.remaining > 0, listed));
    } else if report.remaining > 0 {
        text.push_str(&format!(
            "队列里还有 {} 个任务{}{}。\n",
            report.remaining,
            if report.paused {
                "（已暂停，clairmap llm queue-resume 恢复，未完成的任务从第 0 块重做）"
            } else {
                ""
            },
            report
                .eta_seconds
                .map(|eta| format!("，预计还要 {}", duration_text(eta)))
                .unwrap_or_default()
        ));
    }
    text
}

pub(super) fn queue_report(report: &LlmQueueReport) -> String {
    let mut text = String::new();
    if report.changed > 0 {
        text.push_str(&format!("已改变 {} 项。\n", report.changed));
    }
    text.push_str(if report.paused {
        "队列：已暂停，未完成的任务恢复后从第 0 块重做。\n"
    } else {
        "队列：运行中\n"
    });
    if report.jobs.is_empty() {
        text.push_str("没有任务。\n");
    }
    for job in &report.jobs {
        text.push_str(&job_line(job));
        if report.paused && job.state == "queued" && job.chunks_done > 0 {
            text.push_str(&pause_progress(job));
        }
    }
    if let Some(eta) = report.eta_seconds {
        text.push_str(&format!("预计还要 {}\n", duration_text(eta)));
    }
    if let Some(stop) = &report.stopped {
        text.push_str(&stopped(stop, !report.jobs.is_empty(), false));
    }
    text
}

pub(super) fn candidates(list: &LlmCandidateList) -> String {
    let mut text = format!("文档 {} 的候选：\n", safe_display(&list.document_id));
    if list.candidates.is_empty() {
        text.push_str("  还没有（clairmap llm run --document <文档> 生成）\n");
    }
    for candidate in &list.candidates {
        text.push_str(&candidate_line(candidate));
    }
    if list.rejected_hidden > 0 {
        text.push_str(&format!(
            "另有 {} 条被落地校验拒绝（加 --rejected 查看原因）。\n",
            list.rejected_hidden
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llm_008_compound_tier_and_measured_capacity_are_visible() {
        let config = serde_json::from_value(serde_json::json!({
            "name": "lab", "protocol": "openai", "base_url": "http://127.0.0.1/v1",
            "model": "fixture", "kind": "local", "kind_declared": false, "tier": 2,
            "resource_level": "B", "concurrency": 2, "prefix_cache": true,
            "has_api_key": false, "is_default": true, "created_at": "2026-12-09T00:00:00Z"
        }))
        .expect("配置视图");
        let text = config_block(&config);
        assert!(text.contains("2B 档"));
        assert!(text.contains("并发：2 路"));
        assert!(text.contains("前缀缓存：有效"));
    }
}
