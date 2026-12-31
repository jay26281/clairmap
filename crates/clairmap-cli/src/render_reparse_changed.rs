//! 本版读法更新的名单和下一步。
use std::fmt::Write;

use clairmap_contracts::reparse_changed::{
    REGISTERED_REPARSE_GUIDANCE, ReparseChanged, ReparseChangedCounts, ReparseChangedSummary,
    ReparseState,
};
use clairmap_core::text::safe_display;
use serde_json::Value;

pub(super) fn status(out: &mut String, hint: &ReparseChangedSummary) {
    if hint.checking {
        let _ = writeln!(out, "正在检查本版读法更新。");
    }
    if let Some(counts) = &hint.counts {
        summary(out, counts);
    }
    let preview = hint
        .preview_command
        .as_deref()
        .unwrap_or("clairmap doc reparse-changed --preview");
    let _ = writeln!(out, "查看准数和名单：{}", safe_display(preview));
}

fn summary(out: &mut String, counts: &ReparseChangedCounts) {
    if counts.eligible != 0 {
        let _ = writeln!(
            out,
            "有 {} 份资料这一版读法变了，重新解析才看得到新结果。",
            counts.eligible
        );
    }
    if counts.with_registered.documents != 0 {
        let _ = writeln!(
            out,
            "还有 {} 份没重新解析，因为你登记或确认过里面的人或账号（涉及 {} 人或处选定）。",
            counts.with_registered.documents, counts.with_registered.people
        );
        let _ = writeln!(
            out,
            "这些资料继续使用旧读法，表里的账号口令可能仍认不出来。{REGISTERED_REPARSE_GUIDANCE}"
        );
    }
    if counts.queued != 0 {
        let _ = writeln!(out, "本版读法更新有 {} 份排队。", counts.queued);
    }
    if counts.running != 0 {
        let _ = writeln!(out, "正在重新解析 {} 份。", counts.running);
    }
    if counts.excluded + counts.failed != 0 {
        let _ = writeln!(
            out,
            "此批未做 {} 份，失败 {} 份。",
            counts.excluded, counts.failed
        );
    }
    if counts.model_followup != 0 {
        let _ = writeln!(out, "还有 {} 份要再跑一次模型。", counts.model_followup);
    }
    for (reason, count) in &counts.by_reason {
        let _ = writeln!(out, "  {} · {count} 份", reason.message());
    }
}

pub(super) fn render(data: &Value) -> Option<String> {
    let result: ReparseChanged = serde_json::from_value(data.clone()).ok()?;
    let mut out = String::new();
    summary(&mut out, &result.summary);
    if out.is_empty() && result.reparsed + result.reextracted == 0 {
        out.push_str("当前没有需要重新解析的资料。\n");
    }
    if result.reparsed + result.reextracted != 0 {
        let _ = writeln!(
            out,
            "已重新解析 {} 份，已抽取 {} 份。",
            result.reparsed, result.reextracted
        );
    }
    if result.registered_reextract_pending != 0 {
        let _ = writeln!(
            out,
            "还有 {} 份有人工决定的资料待按新规则重抽。请单独运行 clairmap extract run --stale --project {}。",
            result.registered_reextract_pending,
            safe_display(&result.project)
        );
    }
    for row in result
        .documents
        .iter()
        .chain(&result.registered)
        .chain(&result.completed)
        .chain(&result.model_followup)
    {
        let state = match row.state {
            ReparseState::Eligible => "可重新解析",
            ReparseState::Registered => "有人工登记或决定，逐份重新解析",
            ReparseState::Queued => "排队或正在解析",
            ReparseState::PasswordRequired => "等口令",
            ReparseState::Held => "暂缓",
            ReparseState::Failed => "失败或不支持",
            ReparseState::OcrDisabled => "文字识别关闭",
            ReparseState::OcrModelMissing => "没有可用的文字识别模型",
            ReparseState::ModelHeader => "用模型认过表头",
            ReparseState::ModelUnavailable => "有内容只靠模型认出，暂时不能换代",
            ReparseState::Reparsed => "已重新解析",
        };
        let _ = writeln!(
            out,
            "  {} · {} · {state}",
            safe_display(row.name.as_deref().unwrap_or("随手记")),
            safe_display(&row.document_id)
        );
        if let Some(people) = row.people {
            let _ = writeln!(out, "    涉及 {people} 人或处选定");
        }
        for reason in &row.reasons {
            let _ = writeln!(out, "    {}", reason.message());
        }
        for detail in [row.failure_reason.as_ref(), row.next.as_ref()]
            .into_iter()
            .flatten()
        {
            let _ = writeln!(out, "    {}", safe_display(detail));
        }
    }
    let counts = result.summary;
    if u64::from(result.offset) + u64::from(result.limit)
        < (counts.eligible + counts.queued + counts.running + counts.excluded + counts.failed)
            .max(counts.with_registered.documents)
            .max(counts.model_followup)
            .max(result.reparsed)
    {
        let _ = writeln!(
            out,
            "下一页：clairmap doc reparse-changed --preview --offset {} --limit {} --project {}",
            result.offset.saturating_add(result.limit),
            result.limit,
            safe_display(&result.project)
        );
    }
    Some(out)
}
