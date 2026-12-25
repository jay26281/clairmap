//! 风险发现的终端输出。资料值、文件名和用户备注经安全显示。

use std::fmt::Write;

use clairmap_contracts::{finding::*, pipeline::NotReadHint};
use clairmap_core::text::safe_display;
use serde_json::Value;

pub(super) const RENDERERS: &[(&str, super::Renderer)] = &[
    ("finding.list", list),
    ("finding.stats", stats),
    ("finding.show", show),
    ("finding.marks", marks),
    ("finding.decide", decide),
    ("finding.export", export),
    ("finding.run", run),
];

fn subject(subject: &FindingSubject) -> &str {
    match subject {
        FindingSubject::Entity { label, .. } | FindingSubject::Target { label, .. } => label,
        FindingSubject::Document { filename, .. } => filename,
        FindingSubject::Mention { mention_id, label } => label.as_deref().unwrap_or(mention_id),
        FindingSubject::Project => "项目",
    }
}

fn row(out: &mut String, item: &FindingItem, truncate: bool) {
    let value = subject(&item.subject);
    let mut short;
    let value = if truncate && value.chars().count() > 48 {
        short = value.chars().take(48).collect::<String>();
        short.push('…');
        &short
    } else {
        value
    };
    let _ = writeln!(
        out,
        "{}  {}  {:?}  {:.2}  {}  {}",
        safe_display(&item.id),
        safe_display(&item.title),
        item.severity,
        item.score,
        item.state.as_str(),
        safe_display(value)
    );
    if item.model_only {
        let _ = writeln!(out, "  仅模型证据");
    }
    if item.example_only {
        let _ = writeln!(out, "  示例值");
    }
    if let Some(count) = item.new_evidence_since_decision {
        let _ = writeln!(out, "  处置后新增证据 {count} 处");
    }
    if item.acceptance_expired {
        let _ = writeln!(out, "  接受风险已到期");
    }
}

/// 风险规则变了、旧结果还没重算完时的说明与命令。`documents` 为 0 时不写份数，`pending` 是待办里可推进的份数。
pub(super) fn rules_changed(out: &mut String, documents: u64, recalculating: bool, pending: u64) {
    if !recalculating {
        out.push_str("  风险规则已变，旧结果还要全部重算一次，结果可能不全");
        if documents != 0 {
            let _ = write!(out, "，还差 {documents} 份资料");
        }
        out.push_str(" · clairmap finding run --all\n");
    } else if pending == 0 {
        out.push_str("  风险规则已变，各份资料都已重算，还差汇总整个项目的大量个人信息 · clairmap finding run\n");
    } else {
        out.push_str("  风险规则已变，重算还没做完，接着做 · clairmap finding run --all\n");
    }
}

/// 风险分析失败的资料与规则变化分开写：规则没再变时，再跑全部重算不会重试它们；又变了就随全部重算一起算。
pub(super) fn failures(out: &mut String, count: u64) {
    let _ = write!(
        out,
        "  有 {count} 项风险分析失败，查看原因 · clairmap pipeline failures --segment risk\n  处理后重试 · clairmap finding run --retry-failed\n",
    );
}

fn coverage(out: &mut String, item: &FindingCoverage) {
    let _ = write!(
        out,
        "覆盖  图谱 {:?}，风险 {:?}，待处理 {}，旧规则发现 {}",
        item.projection, item.risk, item.pending_documents, item.stale_findings
    );
    if let Some(count) = item.waiting_upstream {
        let _ = write!(out, "，等上游发布 {count} 份");
    }
    out.push('\n');
    if let Some(change) = &item.rules_changed {
        rules_changed(
            out,
            change.documents,
            change.recalculating,
            item.pending_documents,
        );
    }
    if let Some(count) = item.failed {
        failures(out, count);
    }
    super::pipeline::unread(
        out,
        item.unpublished.as_ref(),
        item.ocr_skipped.as_ref(),
        item.partly_read.as_ref(),
        item.not_read.as_ref(),
    );
}

fn list(value: &Value) -> Option<String> {
    let value: FindingList = serde_json::from_value(value.clone()).ok()?;
    let mut out = String::new();
    for item in &value.items {
        row(&mut out, item, true);
    }
    if value.items.is_empty() {
        let unread = value.coverage.as_ref().is_some_and(|item| {
            item.unpublished.is_some()
                || item.ocr_skipped.is_some()
                || item.partly_read.is_some()
                || item.not_read.as_ref().is_some_and(NotReadHint::incomplete)
        });
        let nothing_read = value
            .coverage
            .as_ref()
            .and_then(|item| item.not_read.as_ref())
            .is_some_and(|hint| hint.nothing_read);
        out.push_str(if value.document_not_read {
            "这份资料没有读到内容，说不上有没有发现\n"
        } else if nothing_read {
            "一份资料都没读成，说不上有没有发现\n"
        } else if unread {
            "读到的资料里没有匹配的风险发现\n"
        } else {
            "没有匹配的风险发现\n"
        });
    }
    if let Some(item) = &value.coverage {
        coverage(&mut out, item);
    }
    if let Some(next) = value.next_cursor {
        let _ = writeln!(out, "下一页 --cursor {}", safe_display(&next));
    }
    Some(out)
}

fn stats(value: &Value) -> Option<String> {
    let value: FindingStats = serde_json::from_value(value.clone()).ok()?;
    let mut out = String::new();
    for item in value.by_type {
        let _ = writeln!(out, "{}  {}", item.code.as_str(), item.count);
    }
    for item in value.by_severity {
        let _ = writeln!(out, "{:?}  {}", item.code, item.count);
    }
    for item in value.by_band {
        let _ = writeln!(out, "{:?}  {}", item.code, item.count);
    }
    for item in value.by_state {
        let _ = writeln!(out, "{}  {}", item.code.as_str(), item.count);
    }
    if value.exclusions_complete == Some(false) {
        let _ = writeln!(out, "排除统计待复核");
    }
    for item in value.excluded {
        let _ = writeln!(out, "排除  {}  {}", item.code.as_str(), item.count);
    }
    coverage(&mut out, &value.coverage);
    Some(out)
}

fn show(value: &Value) -> Option<String> {
    let value: FindingShow = serde_json::from_value(value.clone()).ok()?;
    let mut out = String::new();
    row(&mut out, &value.finding.summary, false);
    let _ = writeln!(
        out,
        "处置建议  {}",
        safe_display(&value.finding.remediation)
    );
    let _ = writeln!(
        out,
        "置信度 {:.2}  严重度权重 {:.2}  重要性 {}（系数 {:.2}）",
        value.finding.confidence_details.score,
        value.finding.score_details.severity_weight,
        value.finding.score_details.importance,
        value.finding.score_details.importance_factor
    );
    for factor in &value.finding.severity_details.factors {
        let _ = writeln!(out, "  {}  {:+}", factor.factor.as_str(), factor.delta);
    }
    for signal in &value.finding.confidence_details.signals {
        let _ = writeln!(out, "  {}  {:+.2}", signal.signal.as_str(), signal.delta);
    }
    for item in value.impact.into_iter().chain(value.non_client_impact) {
        let _ = writeln!(
            out,
            "影响  {}  {}  {}",
            item.reference.role.as_str(),
            safe_display(&item.label),
            if item.reference.client_asset {
                "客户资产"
            } else {
                "非客户资产"
            }
        );
    }
    for evidence in value.evidence {
        match evidence.reference {
            EvidenceRef::Mention {
                document_id,
                block_id,
                span,
                ..
            } => {
                let _ = writeln!(
                    out,
                    "证据  {}  {}  {}..{}{}",
                    safe_display(&document_id),
                    safe_display(&block_id),
                    span.start,
                    span.end,
                    if evidence.unavailable {
                        "  位置不可用"
                    } else {
                        ""
                    }
                );
            }
            EvidenceRef::ExternalReference {
                document_id,
                ref_kind,
                ..
            } => {
                let _ = writeln!(
                    out,
                    "外部引用  {}  {:?}",
                    safe_display(&document_id),
                    ref_kind
                );
            }
            EvidenceRef::Relation { relation_id } => {
                let _ = writeln!(out, "关系证据  {}", safe_display(&relation_id));
            }
            EvidenceRef::Document { document_id } => {
                let _ = writeln!(out, "资料证据  {}", safe_display(&document_id));
            }
        }
    }
    for decision in value.decisions {
        match decision.payload {
            FindingDecisionPayload::ClearDisposition { .. } => {
                let _ = writeln!(out, "{}  清除处置", safe_display(&decision.time.time));
            }
            FindingDecisionPayload::SetDisposition {
                disposition,
                reason,
                note,
                until,
                ..
            } => {
                let _ = write!(
                    out,
                    "{}  {}",
                    safe_display(&decision.time.time),
                    disposition.as_str()
                );
                if let Some(reason) = reason {
                    let _ = write!(out, "  原因 {}", reason.as_str());
                }
                if let Some(until) = until {
                    let _ = write!(out, "  期限 {}", safe_display(&until));
                }
                if let Some(note) = note {
                    let _ = write!(out, "  {}", safe_display(&note));
                }
                out.push('\n');
            }
        }
    }
    for related in value.related {
        row(&mut out, &related, true);
    }
    if let Some(next) = value.next_cursor {
        let _ = writeln!(out, "下一页 --cursor {}", safe_display(&next));
    }
    Some(out)
}

fn marks(value: &Value) -> Option<String> {
    let value: FindingMarks = serde_json::from_value(value.clone()).ok()?;
    let mut out = String::new();
    for item in value.items {
        let _ = write!(out, "{}", safe_display(&item.id));
        for count in item.by_severity {
            let _ = write!(out, "  {:?} {}", count.code, count.count);
        }
        out.push('\n');
    }
    Some(out)
}

fn decide(value: &Value) -> Option<String> {
    let value: FindingDecideResult = serde_json::from_value(value.clone()).ok()?;
    let mut out = String::new();
    for item in value.items {
        let _ = writeln!(
            out,
            "{}  {}  {}",
            safe_display(&item.id),
            item.state.as_str(),
            safe_display(&item.operation_id)
        );
    }
    Some(out)
}

fn export(value: &Value) -> Option<String> {
    let value: FindingExportResult = serde_json::from_value(value.clone()).ok()?;
    let mut out = format!(
        "已导出 {} 行（{:?}），{}原值\n",
        value.items,
        value.format,
        if value.with_values { "含" } else { "省略" }
    );
    super::pipeline::unread(
        &mut out,
        value.unpublished.as_ref(),
        value.ocr_skipped.as_ref(),
        value.partly_read.as_ref(),
        value.not_read.as_ref(),
    );
    Some(out)
}

fn run(value: &Value) -> Option<String> {
    let value: FindingRun = serde_json::from_value(value.clone()).ok()?;
    let mut out = format!(
        "已分析 {} 份资料，新增 {}，变化 {}，消失 {}，待办 {}，失败 {}\n",
        value.documents,
        value.findings_new,
        value.findings_changed,
        value.findings_gone,
        value.pending,
        value.failed
    );
    if value.interrupted {
        out.push_str("风险分析已中断，可续跑\n");
    }
    if value.budget_reached {
        out.push_str("已到时间预算，可续跑\n");
    }
    if value.yielded {
        out.push_str("等待图谱或项目写入完成，可续跑\n");
    }
    if let Some(count) = value.waiting_upstream {
        let _ = writeln!(out, "等上游发布 {count} 份资料");
    }
    if value.failed != 0 {
        failures(&mut out, value.failed);
    }
    if let Some(change) = &value.rules_changed {
        rules_changed(
            &mut out,
            change.documents,
            change.recalculating,
            value.pending,
        );
    }
    super::pipeline::unread(
        &mut out,
        value.unpublished.as_ref(),
        value.ocr_skipped.as_ref(),
        value.partly_read.as_ref(),
        value.not_read.as_ref(),
    );
    Some(out)
}
