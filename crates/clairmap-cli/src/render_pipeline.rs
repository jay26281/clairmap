//! 后台流水线的终端输出。

use std::fmt::Write;

use clairmap_contracts::pipeline::{
    NotReadHint, NotReadKind, OcrSkippedHint, PartlyReadHint, PipelineFailures,
    PipelineRetryResult, PipelineRun, PipelineSegment, PipelineStatus, ReextractHint, SegmentState,
    UnpublishedHint, WaitCondition, WaitCount,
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

/// 段的状态；风险段没有活可做、却有资料没算风险或图片没识别时，不只写“已追平”。
fn segment_state(
    segment: PipelineSegment,
    value: SegmentState,
    unpublished: Option<&UnpublishedHint>,
    ocr: Option<&OcrSkippedHint>,
    not_read: Option<&NotReadHint>,
) -> String {
    let mut out = state(value).to_owned();
    if segment != PipelineSegment::Risk || value != SegmentState::Idle {
        return out;
    }
    if let Some(hint) = unpublished {
        let kept = hint
            .total
            .saturating_sub(hint.not_analyzed)
            .saturating_sub(hint.reprocessing);
        if hint.not_analyzed != 0 {
            let _ = write!(out, "，另有 {} 份没有算风险", hint.not_analyzed);
        }
        if kept != 0 {
            let _ = write!(out, "，另有 {kept} 份停在上一次");
        }
    }
    if let Some(hint) = ocr {
        let _ = write!(out, "，另有 {} 份的图片没有识别", hint.total);
    }
    if let Some(hint) = not_read.filter(|hint| hint.total != 0) {
        let _ = write!(out, "，另有 {} 份没读成", hint.total);
    }
    out
}

/// 至多列出的文件名，接在份数后面；没列全时写“等”。
fn names<'a>(items: impl Iterator<Item = (&'a Option<String>, &'a String)>, total: u64) -> String {
    let names: Vec<_> = items
        .map(|(name, id)| safe_display(name.as_deref().unwrap_or(id)).to_string())
        .collect();
    if names.is_empty() {
        return String::new();
    }
    let more = if total > names.len() as u64 {
        " 等"
    } else {
        ""
    };
    format!("：{}{more}", names.join("、"))
}

/// 没读全、没算风险的资料：图谱没能更新的、图片没识别的、有的部分没读出来的，分开计数。流水线与风险各命令共用。
pub(super) fn unread(
    out: &mut String,
    hint: Option<&UnpublishedHint>,
    ocr: Option<&OcrSkippedHint>,
    partly: Option<&PartlyReadHint>,
    not_read: Option<&NotReadHint>,
) {
    if let Some(message) = not_read.and_then(NotReadHint::message) {
        let _ = writeln!(out, "注意：{message}");
        if let Some(hint) = not_read {
            for (kind, count) in [
                (NotReadKind::ParseFailed, hint.parse_failed),
                (NotReadKind::AwaitingPassword, hint.awaiting_password),
                (NotReadKind::Held, hint.held),
                (NotReadKind::Unreadable, hint.unreadable),
            ] {
                if count != 0 {
                    let names = not_read_names(hint, kind, count);
                    let _ = writeln!(out, "  {}{names}", kind.text());
                }
            }
            not_read_rest(out, hint);
        }
    }
    unpublished(out, hint);
    if let Some(ocr) = ocr {
        let documents = ocr.documents.iter().map(|d| (&d.file_name, &d.document_id));
        let _ = writeln!(out, "注意：{}", ocr.message());
        let _ = writeln!(out, "  {} 份{}", ocr.total, names(documents, ocr.total));
        if let Some(command) = &ocr.retry_command {
            let _ = writeln!(
                out,
                "  其中 {} 份上次补做没有成功，先重试：{}",
                ocr.failed,
                safe_display(command)
            );
        }
        if let Some(command) = &ocr.command {
            let _ = writeln!(
                out,
                "  补做：{}（识别关着时先运行 clairmap config set ocr.enabled true；模型缺不缺看 clairmap doctor）",
                safe_display(command)
            );
        }
    }
    if let Some(partly) = partly {
        let documents = partly
            .documents
            .iter()
            .map(|d| (&d.file_name, &d.document_id));
        let _ = writeln!(out, "注意：{}", partly.message());
        let _ = writeln!(
            out,
            "  {} 份{}",
            partly.total,
            names(documents, partly.total)
        );
    }
    // 不是出错，放在最后、不写“注意”。
    if let Some(message) = not_read.and_then(NotReadHint::unsupported_message) {
        let _ = writeln!(out, "{message}");
        if let Some(hint) = not_read {
            let names = not_read_names(hint, NotReadKind::Unsupported, hint.unsupported);
            let _ = writeln!(out, "  还不支持{names}");
            if hint.total == 0 {
                not_read_rest(out, hint);
            }
        }
    }
}

fn not_read_names(hint: &NotReadHint, kind: NotReadKind, count: u64) -> String {
    let documents = hint.documents.iter().filter(|d| d.kind == kind);
    names(documents.map(|d| (&d.file_name, &d.document_id)), count)
}

/// 还有几份没列、怎么看全部。
fn not_read_rest(out: &mut String, hint: &NotReadHint) {
    if hint.unlisted != 0 {
        let _ = write!(out, "  还有 {} 份没有列出，", hint.unlisted);
    } else {
        out.push_str("  ");
    }
    let _ = writeln!(out, "看全部与原因：{}", safe_display(&hint.command));
}

/// 图谱没能更新的资料：哪几份、连累几份、怎么改回来。
fn unpublished(out: &mut String, hint: Option<&UnpublishedHint>) {
    let Some(hint) = hint else {
        return;
    };
    let _ = writeln!(out, "注意：{}", hint.message());
    for item in &hint.not_analyzed_by_cause {
        let documents = hint
            .documents
            .iter()
            .filter(|d| d.not_analyzed == Some(item.cause))
            .map(|d| (&d.file_name, &d.document_id));
        let _ = writeln!(
            out,
            "  {} 份{}{}",
            item.count,
            item.cause.text(),
            names(documents, item.count)
        );
    }
    if hint.not_analyzed != 0 {
        let _ = writeln!(
            out,
            "  查看全部：clairmap pipeline failures --segment graph；抽取失败的看 clairmap pipeline failures --segment extract"
        );
    }
    for item in &hint.documents {
        // 没有算风险的已按原因列过，这里只补怎么改回来。
        if item.not_analyzed.is_some() && item.command.is_none() {
            continue;
        }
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
            None if item.reason == "extract_failed" => writeln!(
                out,
                "  {name}：抽取失败，原因见 clairmap pipeline failures --segment extract"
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
            segment_state(
                row.segment,
                row.state,
                result.unpublished.as_ref(),
                result.ocr_skipped.as_ref(),
                result.not_read.as_ref(),
            ),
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
    unread(
        &mut out,
        result.unpublished.as_ref(),
        result.ocr_skipped.as_ref(),
        result.partly_read.as_ref(),
        result.not_read.as_ref(),
    );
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
            segment_state(
                row.segment,
                row.state,
                run.unpublished.as_ref(),
                run.ocr_skipped.as_ref(),
                run.not_read.as_ref(),
            ),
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
    unread(
        &mut out,
        run.unpublished.as_ref(),
        run.ocr_skipped.as_ref(),
        run.partly_read.as_ref(),
        run.not_read.as_ref(),
    );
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
        if let Some(step) = &item.next_step {
            let _ = writeln!(out, "  能做的：{}", safe_display(step));
        }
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
