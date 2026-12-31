//! 本版读法更新的名单和下一步。
use std::fmt::Write;

use clairmap_contracts::reparse_changed::{
    ReparseChanged, ReparseChangedCounts, ReparseChangedSummary, ReparseState,
};
use clairmap_core::text::safe_display;
use serde_json::Value;

pub(super) fn status(out: &mut String, hint: &ReparseChangedSummary) {
    if hint.unavailable {
        let _ = writeln!(out, "暂时查不到还有几份要重新解析");
        return;
    }
    if hint.checking {
        let _ = writeln!(out, "正在检查本版读法更新。");
    }
    if let Some(counts) = &hint.counts {
        summary(out, counts);
    }
    let command = hint
        .list_command
        .as_deref()
        .unwrap_or("clairmap doc reparse-changed");
    let _ = writeln!(out, "查看准数和名单：{}", safe_display(command));
}

fn summary(out: &mut String, counts: &ReparseChangedCounts) {
    let _ = writeln!(
        out,
        "有 {} 份资料读法更新过，重新解析才认得全。",
        counts.documents
    );
    for (reason, count) in &counts.by_reason {
        let _ = writeln!(out, "  {} · {count} 份", reason.message());
    }
}

pub(super) fn render(data: &Value) -> Option<String> {
    let result: ReparseChanged = serde_json::from_value(data.clone()).ok()?;
    if result.summary.documents == 0 {
        return Some("当前没有需要重新解析的资料。\n".into());
    }
    let mut out = String::new();
    summary(&mut out, &result.summary);
    out.push_str("一份一份做：clairmap doc reparse <资料编号>\n");
    if let Some(guidance) = &result.registered_guidance {
        let _ = writeln!(
            out,
            "其中 {} 份有人工决定。{guidance}",
            result.summary.with_registered.documents
        );
    }
    for row in result.documents {
        let state = match row.state {
            ReparseState::Eligible | ReparseState::Registered => "可重新解析",
            ReparseState::Queued => "排队或正在解析",
            ReparseState::PasswordRequired => "等口令",
            ReparseState::Held => "暂缓",
            ReparseState::Failed => "失败或不支持",
            ReparseState::OcrDisabled => "文字识别关闭",
            ReparseState::OcrModelMissing => "没有可用的文字识别模型",
            ReparseState::ModelHeader => "用模型认过表头",
            ReparseState::ModelUnavailable => "有内容只靠模型认出，当前没有可用的补跑方案",
        };
        let _ = writeln!(
            out,
            "  {} · {} · {state}",
            safe_display(row.name.as_deref().unwrap_or("随手记")),
            safe_display(&row.document_id)
        );
        if let Some(people) = row.people {
            let _ = writeln!(out, "    有人工决定，涉及 {people} 人或处选定");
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
    if let Some(cursor) = result.next_cursor {
        let _ = writeln!(
            out,
            "下一页：clairmap doc reparse-changed --after {} --limit {} --project {}",
            safe_display(&cursor),
            result.limit,
            safe_display(&result.project)
        );
    }
    Some(out)
}
