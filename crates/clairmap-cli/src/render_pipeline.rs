//! 后台流水线的终端输出。

use std::fmt::Write;

use clairmap_contracts::pipeline::{
    PipelineFailures, PipelineRetryResult, PipelineRun, PipelineSegment, PipelineStatus,
    ReextractHint, RunBlock, SegmentState, UnpublishedHint, WaitCondition, WaitCount,
};
use clairmap_core::text::safe_display;
use serde_json::Value;

pub(super) const RENDERERS: &[(&str, super::Renderer)] = &[
    ("pipeline.status", render_status),
    ("pipeline.run", render_run),
    ("pipeline.failures", render_failures),
    ("pipeline.retry", render_retry),
];

fn stage(segment: PipelineSegment) -> &'static str {
    match segment {
        PipelineSegment::Parse => "解析",
        PipelineSegment::Extract => "抽取",
        PipelineSegment::Graph => "图谱",
        PipelineSegment::Risk => "风险",
        PipelineSegment::Index => "索引",
        PipelineSegment::Llm => "模型",
        _ => segment.as_str(),
    }
}

fn state(state: SegmentState) -> &'static str {
    match state {
        SegmentState::Idle => "已追平",
        SegmentState::Queued => "排队中",
        SegmentState::Running => "进行中",
        SegmentState::WaitingLock => "等待其他进程",
        SegmentState::Waiting => "等待条件",
        SegmentState::Disabled => "未启用",
        _ => "未知",
    }
}

/// 图谱放不下新结果的资料：哪几份、连累几份、怎么改回来。流水线与风险清单共用。
pub(super) fn unpublished(out: &mut String, hint: Option<&UnpublishedHint>) {
    let Some(hint) = hint else {
        return;
    };
    let _ = writeln!(out, "注意：{}", hint.message());
    for item in &hint.documents {
        let name = safe_display(item.file_name.as_deref().unwrap_or(&item.document_id));
        if item.reprocessing {
            let _ = writeln!(out, "  {name}：正在重新处理，处理完才知道结果");
            continue;
        }
        let _ = match &item.command {
            Some(command) => writeln!(
                out,
                "  {name}：改回原来的读法 {}，再运行 clairmap pipeline run",
                safe_display(command)
            ),
            None if item.reason == "budget_exceeded" => writeln!(
                out,
                "  {name}：图谱放不下；不是指定读法造成的，可能是新加的词典或规则让提及变多"
            ),
            None => writeln!(
                out,
                "  {name}：原因见 clairmap pipeline failures --segment graph"
            ),
        };
        if let Some((_, project)) = item
            .command
            .as_deref()
            .and_then(|command| command.rsplit_once(" --project "))
        {
            let _ = writeln!(
                out,
                "    能不能拆、按多少行拆，见 clairmap doc show {} --project {}",
                safe_display(&item.document_id),
                safe_display(project)
            );
        }
    }
    let more = hint.total.saturating_sub(hint.documents.len() as u64);
    if more != 0 {
        let _ = writeln!(out, "  另有 {more} 份没有列出");
    }
}

fn waiting(
    out: &mut String,
    segment: PipelineSegment,
    items: &[WaitCount],
    pending: u64,
    reextract: Option<&ReextractHint>,
) {
    let unreadable = reextract.is_some_and(|hint| hint.dictionary_unreadable);
    for item in items {
        if segment == PipelineSegment::Risk && item.condition == WaitCondition::RulesChanged {
            // 计数为 0：要重算的都在待办里，或只差项目级的。
            super::finding::rules_changed(out, item.count, item.count == 0, pending);
            continue;
        }
        let (description, advice) = match item.condition {
            WaitCondition::AwaitingPassword => ("等待口令", "clairmap password add"),
            WaitCondition::Held => ("长树已暂缓", "clairmap parse run --resume-held"),
            WaitCondition::SandboxUnavailable => ("沙箱不可用", "clairmap doctor"),
            WaitCondition::BackfillRequired if segment == PipelineSegment::Risk => {
                ("等待开始风险分析", "clairmap finding run --all")
            }
            WaitCondition::BackfillRequired => ("等待确认回填", "clairmap extract run --all"),
            WaitCondition::RulesChanged if unreadable => {
                ("规则已变，模型词表读不出来，不能重抽", "clairmap doctor")
            }
            WaitCondition::RulesChanged => {
                ("规则已变，等待确认重抽", "clairmap extract run --stale")
            }
            WaitCondition::UpstreamPublication
                if segment == PipelineSegment::Risk
                    && reextract.is_some_and(|hint| hint.waiting_risk != 0) =>
            {
                let command = if unreadable {
                    "clairmap doctor"
                } else {
                    "clairmap extract run --stale"
                };
                ("等待有关联的旧资料重抽", command)
            }
            WaitCondition::UpstreamPublication => {
                ("等待抽取或图谱重新发布", "clairmap pipeline status")
            }
            WaitCondition::LlmDisabled => ("自动模型分析未开启", ""),
            WaitCondition::LlmUnavailable => ("没有可用的本地模型", ""),
            WaitCondition::LlmPaused => ("模型队列已暂停", "clairmap llm queue-resume"),
            WaitCondition::RegisteredEntities => (
                "还没补做文字识别，上面有人工处理过的实体，等你逐份确认",
                "clairmap parse run --ocr-pending",
            ),
            WaitCondition::RegisteredOcrDisabled => (
                "还没补做文字识别，上面有人工处理过的实体；识别现在关着，打开以后才需要确认",
                "",
            ),
            WaitCondition::RegisteredOcrUnavailable => (
                "还没补做文字识别，上面有人工处理过的实体；没有可用的识别模型，装好以后才需要确认",
                "clairmap doctor",
            ),
            WaitCondition::LlmUntested => ("模型尚未通过测试", "clairmap llm test"),
            _ => ("等待条件", ""),
        };
        let _ = write!(out, "  {description}");
        if item.count != 0 {
            let _ = write!(out, " {} 项", item.count);
        }
        if !advice.is_empty() {
            let _ = write!(out, " · {advice}");
        }
        out.push('\n');
    }
}

fn render_status(data: &Value) -> Option<String> {
    let result: PipelineStatus = serde_json::from_value(data.clone()).ok()?;
    let mut out = String::new();
    for row in result.segments {
        let _ = writeln!(
            out,
            "{} · {} · 总数 {}，完成 {}，进行中 {}，待办 {}，失败 {}",
            stage(row.segment),
            state(row.state),
            row.total,
            row.done,
            row.running,
            row.pending,
            row.failed
        );
        if row.summary_pending == Some(true) {
            let text = match row.segment {
                PipelineSegment::Graph => "正在整理图谱总览",
                _ => "正在补齐资料导航的统计",
            };
            let _ = writeln!(out, "  {text}，运行 clairmap pipeline run 可以做完");
        }
        for reason in row.failed_by_reason {
            let _ = writeln!(out, "  {} × {}", safe_display(&reason.reason), reason.count);
        }
        if let Some(rate) = row.rate_per_min {
            let _ = write!(out, "  每分钟完成 {rate:.1} 项");
            if let Some(seconds) = row.eta_secs {
                let _ = write!(out, "，预计剩余 {seconds} 秒");
            }
            out.push('\n');
        }
        if row.segment == PipelineSegment::Risk && row.failed != 0 {
            super::finding::failures(&mut out, row.failed);
        }
        waiting(
            &mut out,
            row.segment,
            &row.waiting,
            row.pending + row.running,
            result.reextract.as_ref(),
        );
    }
    unpublished(&mut out, result.unpublished.as_ref());
    Some(out)
}

fn render_run(data: &Value) -> Option<String> {
    let run: PipelineRun = serde_json::from_value(data.clone()).ok()?;
    Some(summary(&run))
}

pub(super) fn summary(run: &PipelineRun) -> String {
    let mut out = String::new();
    for row in &run.segments {
        let _ = writeln!(
            out,
            "{} · {} · 本次处理 {}，失败 {}，剩余 {}",
            stage(row.segment),
            state(row.state),
            row.processed,
            row.failed,
            row.remaining
        );
        if row.failed != 0 {
            let _ = writeln!(
                out,
                "  clairmap pipeline failures --segment {}",
                row.segment.as_str()
            );
        }
        waiting(
            &mut out,
            row.segment,
            &row.waiting,
            row.remaining,
            run.reextract.as_ref(),
        );
    }
    unpublished(&mut out, run.unpublished.as_ref());
    for row in &run.segments {
        let text = match row.blocked {
            Some(RunBlock::ProjectNewer) => {
                "这个项目由更新版本的程序写过，这个版本做不了。请先升级程序"
            }
            Some(RunBlock::ClassifyRulesTooLarge) => {
                "启用的文件分类规则合起来太大（上限 4,096 条、约 4 MiB）。用 clairmap rule list 查看，停用一部分再运行"
            }
            _ => continue,
        };
        let _ = writeln!(
            out,
            "{}剩下的 {} 份再运行也做不了：{text}。",
            stage(row.segment),
            row.remaining
        );
    }
    let stopped = run.budget_reached || run.yielded || run.interrupted;
    if let Some(left) = left(run) {
        let _ = writeln!(
            out,
            "还没做完：{left}。{}",
            if stopped {
                ""
            } else {
                "再运行一次 clairmap pipeline run。"
            }
        );
    }
    for (flag, text) in [
        (run.budget_reached, "本次运行预算已到"),
        (run.yielded, "本次运行已让行"),
        (run.interrupted, "本次运行已中断"),
    ] {
        if flag {
            let _ = writeln!(out, "{text}，可用 clairmap pipeline run 继续。");
        }
    }
    out
}

/// 停下时各段还排着的份数。等用户处理的条件与失败项另有说明，不算在内。
fn left(run: &PipelineRun) -> Option<String> {
    let rows: Vec<_> = run
        .segments
        .iter()
        .filter(|row| {
            matches!(
                row.state,
                SegmentState::Queued | SegmentState::Running | SegmentState::WaitingLock
            ) && row.blocked.is_none()
                && (row.remaining != 0 || !run.caught_up)
        })
        .map(|row| match row.remaining {
            // 跨文件关系、总数、个人信息复核这些不按份数算。
            0 => format!("{}还有收尾的活", stage(row.segment)),
            count => format!("{}还有 {count} 份", stage(row.segment)),
        })
        .collect();
    (!rows.is_empty()).then(|| rows.join("，"))
}

fn render_failures(data: &Value) -> Option<String> {
    let result: PipelineFailures = serde_json::from_value(data.clone()).ok()?;
    let mut out = String::new();
    for item in &result.items {
        let id = if item.document_id.is_empty() {
            item.job_id.as_deref().unwrap_or_default()
        } else {
            &item.document_id
        };
        let _ = writeln!(
            out,
            "{} · {}",
            safe_display(item.file_name.as_deref().unwrap_or(id)),
            item.reason_text
        );
    }
    if let Some(cursor) = result.next_cursor {
        let _ = writeln!(out, "下一页游标：{}", safe_display(&cursor));
    }
    if result.items.iter().any(|item| item.retryable) {
        let _ = writeln!(
            out,
            "重排失败项：clairmap pipeline retry --segment {} --all",
            result.segment.as_str()
        );
    }
    if result.items.is_empty() {
        out.push_str("没有匹配的失败项。\n");
    }
    Some(out)
}

fn render_retry(data: &Value) -> Option<String> {
    let result: PipelineRetryResult = serde_json::from_value(data.clone()).ok()?;
    Some(format!(
        "{}：已重排 {} 项。\n",
        stage(result.segment),
        result.requeued
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: PLT-019
    #[test]
    fn plt_019_run_says_what_is_left_and_how_to_go_on() {
        let run = |state: &str, remaining: u64, budget: bool| {
            let mut run = serde_json::json!({
                "segments": [{"segment":"risk","processed":0,"failed":0,"remaining":remaining,"state":state}],
                "caught_up": remaining == 0
            });
            if budget {
                run["budget_reached"] = true.into();
            }
            super::render_run(&run).unwrap()
        };
        let left = "还没做完：风险还有 6 份。";
        let again = "再运行一次 clairmap pipeline run。";
        for state in ["queued", "waiting_lock"] {
            assert!(run(state, 6, false).contains(&format!("{left}{again}")));
        }
        let budget = run("queued", 6, true);
        assert!(budget.contains(left) && !budget.contains(again));
        assert!(budget.contains("可用 clairmap pipeline run 继续"));
        // 做完了，或在等用户处理：不叫人白跑一次。
        for (state, remaining) in [("idle", 0), ("queued", 0), ("waiting", 6), ("disabled", 6)] {
            assert!(!run(state, remaining, false).contains("还没做完"));
        }
        // 再跑也做不了的：写原因，不叫人重跑。
        for (reason, advice) in [
            ("project_newer", "请先升级程序"),
            ("classify_rules_too_large", "clairmap rule list"),
        ] {
            let stuck = serde_json::json!({
                "segments": [{"segment":"extract","processed":0,"failed":0,"remaining":6,"state":"queued","blocked":reason}],
                "caught_up": false
            });
            let stuck = super::render_run(&stuck).unwrap();
            assert!(stuck.contains("抽取剩下的 6 份再运行也做不了") && stuck.contains(advice));
            assert!(!stuck.contains(again));
        }
        // 没追平而份数是 0：剩的是跨文件关系一类，也要说。
        let rest = serde_json::json!({
            "segments": [{"segment":"graph","processed":0,"failed":0,"remaining":0,"state":"queued"}],
            "caught_up": false
        });
        let rest = super::render_run(&rest).unwrap();
        assert!(rest.contains(&format!("还没做完：图谱还有收尾的活。{again}")));
    }

    #[test]
    fn plt_019_risk_wait_says_when_reextraction_is_what_it_waits_for() {
        let render_with = |segment, waiting_risk, dictionary_unreadable| {
            let mut out = String::new();
            let hint = ReextractHint {
                rules_changed: 1,
                waiting_risk,
                dictionary_unreadable,
                ..Default::default()
            };
            let wait = WaitCount {
                condition: WaitCondition::UpstreamPublication,
                count: 1,
            };
            waiting(&mut out, segment, &[wait], 0, Some(&hint));
            out
        };
        let render = |segment, waiting_risk| render_with(segment, waiting_risk, false);
        assert_eq!(
            render_with(PipelineSegment::Risk, 1, true),
            "  等待有关联的旧资料重抽 1 项 · clairmap doctor\n"
        );
        assert_eq!(
            render(PipelineSegment::Risk, 1),
            "  等待有关联的旧资料重抽 1 项 · clairmap extract run --stale\n"
        );
        let generic = "  等待抽取或图谱重新发布 1 项 · clairmap pipeline status\n";
        assert_eq!(render(PipelineSegment::Risk, 0), generic);
        assert_eq!(render(PipelineSegment::Graph, 1), generic);
    }
}
