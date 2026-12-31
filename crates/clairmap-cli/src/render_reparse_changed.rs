//! 读法更新名单、确认和补登回执。
use std::fmt::Write;

use clairmap_contracts::registered::RecoveryAction;
use clairmap_contracts::reparse_changed::{ReparseChanged, ReparseChangedCounts, ReparseState};
use clairmap_core::text::safe_display;
use serde_json::Value;

pub(super) fn counts(out: &mut String, counts: &ReparseChangedCounts) {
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
            "还有 {} 份，因为登记过人，没有重新解析（涉及 {} 人或处选定）。",
            counts.with_registered.documents, counts.with_registered.people
        );
    }
    if counts.queued != 0 {
        let _ = writeln!(out, "本版读法更新还有 {} 份排队或正在解析。", counts.queued);
    }
    if counts.excluded + counts.failed != 0 {
        let _ = writeln!(
            out,
            "此批未做 {} 份，失败 {} 份。",
            counts.excluded, counts.failed
        );
    }
    if counts.lost_registrations != 0 {
        let _ = writeln!(out, "有 {} 处人工登记待补登。", counts.lost_registrations);
    }
    if counts.model_followup != 0 {
        let _ = writeln!(out, "还有 {} 份需在新代补跑模型。", counts.model_followup);
    }
    for (reason, count) in &counts.by_reason {
        let _ = writeln!(out, "  {} · {count} 份", reason.message());
    }
}

pub(super) fn render(data: &Value) -> Option<String> {
    let result: ReparseChanged = serde_json::from_value(data.clone()).ok()?;
    let mut out = String::new();
    counts(&mut out, &result.summary);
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
    for row in result
        .documents
        .iter()
        .chain(result.completed.iter().filter(|row| {
            !result
                .model_followup
                .iter()
                .any(|pending| pending.document_id == row.document_id)
        }))
        .chain(&result.model_followup)
    {
        let state = match row.state {
            ReparseState::Eligible => "可重新解析",
            ReparseState::Registered => "等确认人工登记",
            ReparseState::Queued => "排队或正在解析",
            ReparseState::PasswordRequired => "等口令",
            ReparseState::Held => "暂缓",
            ReparseState::Failed => "失败或不支持",
            ReparseState::OcrDisabled => "文字识别关闭",
            ReparseState::OcrModelMissing => "没有可用的文字识别模型",
            ReparseState::ModelHeader => "用模型认过表头",
            ReparseState::ModelUnavailable => "有内容只靠模型认出，目前没有可用模型",
            ReparseState::Reparsed => "已重新解析",
        };
        let _ = writeln!(
            out,
            "  {} · {} · {state}",
            safe_display(row.name.as_deref().unwrap_or("随手记")),
            safe_display(&row.document_id),
        );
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
    out.push_str(&registered_page(&result));
    let project = safe_display(&result.project);
    if let Some(code) = result.confirmation {
        let _ = writeln!(
            out,
            "同意重新解析登记过人的一组：clairmap doc reparse-changed --include-registered --registered-confirmation {} --project {project}",
            safe_display(&code)
        );
    }
    for row in result.lost_registrations {
        let _ = writeln!(
            out,
            "待补登：{} · {} · {}",
            safe_display(row.name.as_deref().unwrap_or(&row.registration_id)),
            safe_display(&row.registration_id),
            safe_display(&row.document_id)
        );
        if let (RecoveryAction::Register, Some(mention)) = (row.next.action, &row.next.mention_id) {
            let _ = writeln!(
                out,
                "  clairmap entity create {} --project {project}",
                safe_display(mention)
            );
        } else {
            let _ = writeln!(out, "  在这份资料的提及清单里核对证据后重新登记。");
        }
        let _ = writeln!(
            out,
            "  划掉：clairmap doc reparse-changed --dismiss-registration {} --project {project}",
            safe_display(&row.receipt_id)
        );
    }
    if u64::from(result.offset) + u64::from(result.limit)
        < (result.summary.eligible
            + result.summary.queued
            + result.summary.excluded
            + result.summary.failed)
            .max(result.summary.with_registered.documents)
            .max(result.summary.lost_registrations)
            .max(result.summary.model_followup)
    {
        let _ = writeln!(
            out,
            "下一页：clairmap doc reparse-changed --preview --offset {} --limit {} --project {project}",
            result.offset.saturating_add(result.limit),
            result.limit
        );
    }
    Some(out)
}

pub(crate) fn registered_page(result: &ReparseChanged) -> String {
    let mut out = String::new();
    if !result.registered.is_empty() {
        let _ = writeln!(
            out,
            "人工登记组 · 要另外确认，换代可能影响下面的登记、决定或选定。"
        );
    }
    for row in &result.registered {
        let _ = writeln!(
            out,
            "  {} · {}",
            safe_display(row.name.as_deref().unwrap_or("随手记")),
            safe_display(&row.document_id)
        );
        for entity in &row.entities {
            let _ = writeln!(
                out,
                "    {} · {}",
                safe_display(entity.name.as_deref().unwrap_or(&entity.entity_id)),
                safe_display(&entity.entity_id)
            );
        }
        for selection in &row.selections {
            let _ = writeln!(
                out,
                "    选定 {} · {}",
                safe_display(selection.text.as_deref().unwrap_or("")),
                safe_display(&selection.mention_id)
            );
        }
    }
    out
}
