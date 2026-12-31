//! 后台流水线的终端输出。

use std::fmt::Write;

use clairmap_contracts::pipeline::{
    NotReadHint, NotReadKind, OcrSkippedHint, PartlyReadHint, PipelineFailures,
    PipelineRetryResult, PipelineRun, PipelineSegment, PipelineStatus, ReextractHint, RunBlock,
    SegmentState, UnpublishedHint, WaitCondition, WaitCount,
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

/// 抽取或图谱里有失败的：等它们的一直等不到，要先看原因。
fn failed_upstream(rows: impl Iterator<Item = (PipelineSegment, u64)>) -> Option<PipelineSegment> {
    rows.filter(|(_, failed)| *failed != 0)
        .map(|(segment, _)| segment)
        .find(|segment| matches!(segment, PipelineSegment::Extract | PipelineSegment::Graph))
}

fn waiting(
    out: &mut String,
    segment: PipelineSegment,
    items: &[WaitCount],
    pending: u64,
    reextract: Option<&ReextractHint>,
    stuck: Option<PipelineSegment>,
) {
    let unreadable = reextract.is_some_and(|hint| hint.dictionary_unreadable);
    // 旧判断重抽后补不回来的那几份，要在给重抽命令的地方当场提醒。
    let hold = if reextract.is_some_and(|hint| hint.judgements_at_risk) && !unreadable {
        "；先配好模型再重抽，见最后的说明"
    } else {
        ""
    };
    // 资料要先重抽时，风险段只说这一步，说一次：这时先算风险一份也不会做。
    if segment == PipelineSegment::Risk
        && !items.is_empty()
        && let Some(hint) = reextract.filter(|hint| hint.rules_changed + hint.reextracting != 0)
    {
        if hint.reextracting != 0 {
            let _ = writeln!(
                out,
                "  等正在重抽的 {} 份资料做完再算 · clairmap pipeline run",
                hint.reextracting
            );
            return;
        }
        let command = if unreadable {
            "clairmap doctor"
        } else {
            "clairmap extract run --stale"
        };
        let _ = writeln!(
            out,
            "  等 {} 份资料重抽以后再算 · {command}{hold}",
            hint.rules_changed
        );
        return;
    }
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
            WaitCondition::UpstreamPublication => match stuck {
                Some(PipelineSegment::Extract) => (
                    "等待的资料里有抽取失败的，先看原因",
                    "clairmap pipeline failures --segment extract",
                ),
                Some(_) => (
                    "等待的资料里有图谱没处理成功的，先看原因",
                    "clairmap pipeline failures --segment graph",
                ),
                None => ("等待抽取与图谱整理完", "clairmap pipeline run"),
            },
            WaitCondition::LlmDisabled => ("自动模型分析未开启", ""),
            WaitCondition::LlmUnavailable => ("没有可用的本地模型", ""),
            WaitCondition::LlmPaused => ("模型队列已暂停", "clairmap llm queue-resume"),
            WaitCondition::LlmStopped => (
                "模型服务用不了，这一轮已停下，还没做的",
                "clairmap pipeline failures --segment llm",
            ),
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
            if advice == "clairmap extract run --stale" {
                out.push_str(hold);
            }
        }
        out.push('\n');
    }
}

fn render_status(data: &Value) -> Option<String> {
    let result: PipelineStatus = serde_json::from_value(data.clone()).ok()?;
    let mut out = String::new();
    if let Some(hint) = &result.reparse_changed {
        if hint.checking {
            let _ = writeln!(out, "正在检查本版读法更新。");
        }
        if let Some(counts) = &hint.counts {
            super::reparse_changed::counts(&mut out, counts);
            let _ = writeln!(out, "查看名单：clairmap doc reparse-changed --preview");
        }
    }
    let reextract_first = result
        .reextract
        .as_ref()
        .is_some_and(|hint| hint.rules_changed + hint.reextracting != 0);
    let stuck = failed_upstream(result.segments.iter().map(|row| (row.segment, row.failed)));
    if let Some(count) = result.unfinished {
        let _ = writeln!(out, "{}", super::finding::unfinished(count, None));
    }
    if result.cleaning {
        let _ = writeln!(out, "{}", super::finding::CLEANING);
    }
    if result.archived_unfinished {
        let _ = writeln!(out, "{}", super::finding::ARCHIVED);
    }
    for row in result.segments {
        let _ = writeln!(
            out,
            "{} · {} · 总数 {}，完成 {}，进行中 {}，待办 {}，失败 {}",
            stage(row.segment),
            segment_state(
                row.segment,
                if row.segment == PipelineSegment::Parse
                    && row.state == SegmentState::Idle
                    && result.reparse_changed.as_ref().is_some_and(|hint| {
                        hint.checking
                            || hint.counts.as_ref().is_some_and(|counts| {
                                counts.eligible
                                    + counts.with_registered.documents
                                    + counts.failed
                                    + counts.excluded
                                    != 0
                            })
                    })
                {
                    SegmentState::Waiting
                } else {
                    row.state
                },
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
        if row.partial > 0 {
            let _ = writeln!(
                out,
                "  完成里有 {} 项只判好一部分 · clairmap llm queue --all",
                row.partial
            );
        }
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
        if row.segment == PipelineSegment::Risk && row.failed != 0 && !reextract_first {
            super::finding::failures(&mut out, row.failed);
        }
        waiting(
            &mut out,
            row.segment,
            &row.waiting,
            row.pending + row.running,
            result.reextract.as_ref(),
            stuck,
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
    let stuck = failed_upstream(run.segments.iter().map(|row| (row.segment, row.failed)));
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
            // 这里的失败数只是本次新出现的，够指路；以前失败的由 `pipeline status` 说。
            stuck,
        );
        super::finding::count_only(&mut out, &row.count_only);
    }
    unread(
        &mut out,
        run.unpublished.as_ref(),
        run.ocr_skipped.as_ref(),
        run.partly_read.as_ref(),
        run.not_read.as_ref(),
    );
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
    if let Some(seconds) = run.status_secs {
        let _ = writeln!(out, "另有 {seconds} 秒用在查状态上，不算在预算里。");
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

    fn wait(condition: WaitCondition, count: u64) -> WaitCount {
        WaitCount { condition, count }
    }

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
    fn plt_019_risk_says_reextraction_once_and_nothing_else() {
        let render = |segment, rules_changed, dictionary_unreadable| {
            let mut out = String::new();
            let hint = ReextractHint {
                rules_changed,
                dictionary_unreadable,
                ..Default::default()
            };
            let items = [
                wait(WaitCondition::BackfillRequired, 15),
                wait(WaitCondition::RulesChanged, 15),
                wait(WaitCondition::UpstreamPublication, 15),
            ];
            waiting(&mut out, segment, &items, 0, Some(&hint), None);
            out
        };
        assert_eq!(
            render(PipelineSegment::Risk, 15, false),
            "  等 15 份资料重抽以后再算 · clairmap extract run --stale\n"
        );
        assert_eq!(
            render(PipelineSegment::Risk, 15, true),
            "  等 15 份资料重抽以后再算 · clairmap doctor\n"
        );
        // 排进队以后规则变过的份数就归零了，仍要说在重抽，不叫人算风险。
        let hint = ReextractHint {
            reextracting: 7,
            ..Default::default()
        };
        let mut out = String::new();
        let items = [wait(WaitCondition::RulesChanged, 15)];
        waiting(
            &mut out,
            PipelineSegment::Risk,
            &items,
            0,
            Some(&hint),
            None,
        );
        assert_eq!(
            out,
            "  等正在重抽的 7 份资料做完再算 · clairmap pipeline run\n"
        );
        // 有旧判断又没有模型：两段给重抽命令时都提醒先看哪几份。
        let hint = ReextractHint {
            rules_changed: 15,
            judgements_at_risk: true,
            ..Default::default()
        };
        for segment in [PipelineSegment::Extract, PipelineSegment::Risk] {
            let mut out = String::new();
            let items = [wait(WaitCondition::RulesChanged, 15)];
            waiting(&mut out, segment, &items, 0, Some(&hint), None);
            assert!(
                out.contains("extract run --stale；先配好模型再重抽"),
                "{out}"
            );
        }
        // 只是没用上模型词表的不挡风险，照常说风险这一步。
        assert!(render(PipelineSegment::Risk, 0, false).contains("clairmap finding run --all"));
        assert!(!render(PipelineSegment::Graph, 15, false).contains("finding run"));
    }

    // REQ: PLT-019
    #[test]
    fn plt_019_upstream_wait_names_a_step_that_moves_it() {
        let render = |stuck| {
            let mut out = String::new();
            let items = [wait(WaitCondition::UpstreamPublication, 2)];
            waiting(&mut out, PipelineSegment::Risk, &items, 0, None, stuck);
            out
        };
        assert_eq!(
            render(None),
            "  等待抽取与图谱整理完 2 项 · clairmap pipeline run\n"
        );
        assert!(render(Some(PipelineSegment::Graph)).contains("failures --segment graph"));
        assert!(render(Some(PipelineSegment::Extract)).contains("failures --segment extract"));
        let rows = [
            (PipelineSegment::Parse, 1),
            (PipelineSegment::Graph, 2),
            (PipelineSegment::Risk, 3),
        ];
        assert_eq!(
            failed_upstream(rows.into_iter()),
            Some(PipelineSegment::Graph)
        );
        assert_eq!(
            failed_upstream([(PipelineSegment::Risk, 3)].into_iter()),
            None
        );
    }
}
