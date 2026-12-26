//! 风险发现的终端输出。资料值、文件名和用户备注经安全显示。

use std::fmt::Write;

use clairmap_contracts::{entity::ProjectionState, finding::*, pipeline::NotReadHint};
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

/// 要重抽的已经另说，剩下的在等图谱；上游没有失败的，整理完就会好。
fn waiting_graph(out: &mut String, count: u64, failed: Option<&UpstreamFailed>) {
    if let Some(failed) = failed {
        // 上游失败的不会自己好：说清是哪一段、去哪里看是哪几份。
        for (number, name, segment) in [
            (failed.extract, "抽取失败", "extract"),
            (failed.graph, "图谱没处理成功", "graph"),
        ] {
            if number != 0 {
                let _ = writeln!(
                    out,
                    "  有 {number} 份资料{name}，和它们有关联的风险停着 · clairmap pipeline failures --segment {segment}"
                );
                // 图谱放不下、没读全的重排也一样，要按失败清单里逐份写的做。
                if segment == "extract" {
                    out.push_str(
                        "  处理后重试 · clairmap pipeline retry --segment extract --all\n",
                    );
                }
            }
        }
        let _ = writeln!(out, "  共 {count} 份资料在等");
        return;
    }
    let _ = writeln!(
        out,
        "  {count} 份资料在等图谱整理完再算 · clairmap pipeline run"
    );
}

/// 还有资料没处理完：没有匹配的不等于没有。
fn unfinished(out: &mut String, count: u64) {
    let _ = writeln!(
        out,
        "  还有 {count} 份资料没处理完，现在还不能下结论，没在跑的话接着做 · clairmap pipeline run"
    );
}

/// 一条都没列出来时怎么说：没处理完、处理完了但有没读成的、都读了真没有，分开写。
struct Nothing {
    unfinished: Option<u64>,
    /// 风险没算完、没算过，或还是旧规则的结果。
    behind: bool,
    nothing_read: bool,
    unread: bool,
}

impl Nothing {
    fn text(&self) -> String {
        if let Some(count) = self.unfinished {
            format!("还有 {count} 份资料没处理完，现在还不能下结论\n")
        } else if self.nothing_read {
            "一份资料都没读成，说不上有没有发现\n".into()
        } else if self.behind {
            "风险分析还没做完，说不上有没有发现\n".into()
        } else if self.unread {
            "读到的资料里没有匹配的风险发现\n".into()
        } else {
            "没有匹配的风险发现\n".into()
        }
    }
}

/// 没有资料待办，剩下的是账号、口令这类跨资料的发现。
fn shared_pending(out: &mut String) {
    out.push_str("  跨资料的发现还没算完，接着做 · clairmap finding run\n");
}

fn coverage(out: &mut String, item: &FindingCoverage) {
    let graph = match item.projection {
        ProjectionState::Current => "最新",
        ProjectionState::BackfillRequired => "待回填",
        ProjectionState::Pending => "待更新",
        ProjectionState::Failed => "有失败项",
    };
    let risk = match item.risk {
        RiskCoverage::Current => "最新",
        RiskCoverage::Pending => "没算完",
        RiskCoverage::BackfillRequired => "有资料没算过",
        RiskCoverage::RulesChanged => "规则已变",
    };
    let _ = write!(
        out,
        "覆盖  图谱{graph}，风险{risk}，待处理 {}，旧规则发现 {}",
        item.pending_documents, item.stale_findings
    );
    if item.archived {
        // 归档项目不能算也不能重抽，不给做不了的命令。
        out.push_str(if item.risk == RiskCoverage::Current {
            "\n"
        } else {
            "\n  项目已归档，风险分析没做完，结果可能不全\n"
        });
        count_only(out, &item.count_only);
        super::pipeline::unread(
            out,
            item.unpublished.as_ref(),
            item.ocr_skipped.as_ref(),
            item.partly_read.as_ref(),
            item.not_read.as_ref(),
        );
        return;
    }
    // 资料要先重抽时只说这一步：命令写在后面的提示里，这时算风险一份也不会做。
    if let Some(count) = item.reextracting {
        let _ = writeln!(out, "，正在重抽，还差 {count} 份");
        count_only(out, &item.count_only);
        super::pipeline::unread(
            out,
            item.unpublished.as_ref(),
            item.ocr_skipped.as_ref(),
            item.partly_read.as_ref(),
            item.not_read.as_ref(),
        );
        return;
    }
    if let Some(count) = item.reextract_first {
        let _ = writeln!(out, "，等重抽 {count} 份");
        count_only(out, &item.count_only);
        super::pipeline::unread(
            out,
            item.unpublished.as_ref(),
            item.ocr_skipped.as_ref(),
            item.partly_read.as_ref(),
            item.not_read.as_ref(),
        );
        return;
    }
    out.push('\n');
    count_only(out, &item.count_only);
    // 排着的都在这个数里，不再分开说等图谱、等算风险；上游有失败的不会自己好，照旧另说。
    let queued = item.unfinished.filter(|_| {
        item.risk == RiskCoverage::Pending
            && item.rules_changed.is_none()
            && item.upstream_failed.is_none()
    });
    if let Some(count) = queued {
        unfinished(out, count);
    }
    if let Some(count) = item.waiting_upstream.filter(|_| queued.is_none()) {
        waiting_graph(out, count, item.upstream_failed.as_ref());
    }
    if item.shared_pending {
        shared_pending(out);
    }
    // 图谱还在整理时，没排进来的算风险一份也不会做：先整理完，这一步也会接着算已经排进来的。
    let graph_first = item.projection == ProjectionState::Pending
        && match &item.rules_changed {
            Some(change) => !change.recalculating,
            None => item.risk == RiskCoverage::BackfillRequired,
        };
    if queued.is_some() {
        // 上面那一句已经给了同一条命令。
    } else if graph_first {
        if item.waiting_upstream.is_none() {
            out.push_str("  图谱还没整理完，先整理再算风险 · clairmap pipeline run\n");
        }
    } else if let Some(change) = &item.rules_changed {
        rules_changed(
            out,
            change.documents,
            change.recalculating,
            item.pending_documents,
        );
    } else if item.risk == RiskCoverage::BackfillRequired && item.waiting_upstream.is_none() {
        // 只有份数没补齐、别的都没说到的：也要给下一步。
        out.push_str("  还有资料没做风险分析 · clairmap finding run --all\n");
    } else if item.pending_documents != 0
        && (item.waiting_upstream.is_none() || item.upstream_failed.is_some())
    {
        // 在等图谱的那一句已经给了同一条命令，不重复。
        let _ = writeln!(
            out,
            "  还有 {} 份资料的风险没算完，没在跑的话接着做 · clairmap pipeline run",
            item.pending_documents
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
        let nothing = Nothing {
            unfinished: value.coverage.as_ref().and_then(|item| item.unfinished),
            behind: false,
            nothing_read,
            unread,
        }
        .text();
        out.push_str(if value.document_processing {
            "这份资料还在处理，说不上有没有发现\n"
        } else if value.document_not_read {
            "这份资料没有读到内容，说不上有没有发现\n"
        } else {
            nothing.as_str()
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
    for item in &value.unplaced_evidence {
        let _ = writeln!(
            out,
            "这份资料里新增 {} 处，分不清是哪一处（下面标了“可能是新增”的 {} 处同值）  {}",
            item.new_count,
            item.candidate_count,
            safe_display(&item.document_id)
        );
    }
    for evidence in value.evidence {
        let unplaced = if evidence.unplaced {
            "  可能是新增"
        } else {
            ""
        };
        match evidence.reference {
            EvidenceRef::Mention {
                document_id,
                block_id,
                span,
                ..
            } => {
                let _ = writeln!(
                    out,
                    "证据  {}  {}  {}..{}{}{unplaced}",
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
    if value.items == 0 {
        // 空文件本身看不出是哪一种，在回执里写明。
        let nothing = Nothing {
            unfinished: value.unfinished,
            behind: value.risk.is_some_and(|risk| risk != RiskCoverage::Current),
            nothing_read: value
                .not_read
                .as_ref()
                .is_some_and(|hint| hint.nothing_read),
            unread: value.unpublished.is_some()
                || value.ocr_skipped.is_some()
                || value.partly_read.is_some()
                || value.not_read.as_ref().is_some_and(NotReadHint::incomplete),
        };
        out.push_str(&nothing.text());
    } else if let Some(count) = value.unfinished {
        let _ = writeln!(out, "还有 {count} 份资料没处理完，导出的不包括它们的结果");
    } else if value.risk.is_some_and(|risk| risk != RiskCoverage::Current) {
        out.push_str("风险分析还没做完，导出的可能不全\n");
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

/// 换版后头一次计算的说明，`finding run` 与流水线回执共用。
pub(super) fn count_only(out: &mut String, ids: &[String]) {
    if ids.is_empty() {
        return;
    }
    let _ = writeln!(
        out,
        "有 {} 条只核了处数，没逐个核，可能漏了新增：旧版没有留下计入名单，只有这一次。请用 clairmap finding show 看一眼这几条：",
        ids.len()
    );
    for id in ids {
        let _ = writeln!(out, "  {}", safe_display(id));
    }
}

fn run(value: &Value) -> Option<String> {
    let value: FindingRun = serde_json::from_value(value.clone()).ok()?;
    let mut out = match value.reextract_first {
        _ if value.documents == 0 && value.reextracting.is_some() => {
            let count = value.reextracting.unwrap_or_default();
            format!("这次没有资料可以分析：还有 {count} 份资料正在重抽，做完再算\n")
        }
        Some(count) if value.documents == 0 => {
            format!("这次没有资料可以分析：{count} 份资料的抽取规则变过，要先重抽\n")
        }
        _ => format!(
            "已分析 {} 份资料，新增 {}，变化 {}，消失 {}，待办 {}，失败 {}\n",
            value.documents,
            value.findings_new,
            value.findings_changed,
            value.findings_gone,
            value.pending,
            value.failed
        ),
    };
    if value.interrupted {
        out.push_str("风险分析已中断，可续跑\n");
    }
    if value.budget_reached {
        out.push_str("已到时间预算，可续跑\n");
    }
    if value.yielded {
        out.push_str("等待图谱或项目写入完成，可续跑\n");
    }
    count_only(&mut out, &value.count_only);
    // 资料要先重抽时只说这一步，命令写在后面的提示里。
    if value.reextract_first.is_some() || value.reextracting.is_some() {
        super::pipeline::unread(
            &mut out,
            value.unpublished.as_ref(),
            value.ocr_skipped.as_ref(),
            value.partly_read.as_ref(),
            value.not_read.as_ref(),
        );
        return Some(out);
    }
    let queued = value
        .unfinished
        .filter(|_| value.rules_changed.is_none() && value.upstream_failed.is_none());
    if let Some(count) = queued {
        unfinished(&mut out, count);
    }
    if let Some(count) = value.waiting_upstream.filter(|_| queued.is_none()) {
        waiting_graph(&mut out, count, value.upstream_failed.as_ref());
    }
    if value.shared_pending {
        shared_pending(&mut out);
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run_result(extra: Value) -> Value {
        let mut value = json!({
            "documents": 0, "findings_new": 0, "findings_changed": 0, "findings_gone": 0,
            "pending": 0, "failed": 0, "caught_up": false,
            "interrupted": false, "budget_reached": false, "yielded": false,
        });
        value
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        value
    }

    // REQ: GRF-008、PLT-019
    #[test]
    fn grf_008_only_reextraction_is_named_while_documents_wait_for_it() {
        let changed = json!({"recalculating": false, "documents": 10});
        let text = run(&run_result(json!({
            "reextract_first": 15, "waiting_upstream": 15, "rules_changed": changed, "failed": 1,
        })))
        .unwrap();
        assert_eq!(
            text,
            "这次没有资料可以分析：15 份资料的抽取规则变过，要先重抽\n"
        );
        let text = list(&json!({"items": [], "coverage": {
            "projection": "current", "risk": "backfill_required", "pending_documents": 0,
            "stale_findings": 44, "waiting_upstream": 15, "rules_changed": changed,
            "failed": 1, "reextract_first": 15,
        }}))
        .unwrap();
        assert!(text.contains("等重抽 15 份"), "{text}");
        assert!(!text.contains("finding run"), "{text}");
    }

    // REQ: GRF-008、PLT-019
    #[test]
    fn grf_008_running_reextraction_still_hides_the_risk_step() {
        let changed = json!({"recalculating": false, "documents": 10});
        let text = run(&run_result(
            json!({"reextracting": 7, "rules_changed": changed}),
        ))
        .unwrap();
        assert!(text.contains("还有 7 份资料正在重抽"), "{text}");
        assert!(!text.contains("finding run"), "{text}");
        let text = list(&json!({"items": [], "coverage": {
            "projection": "pending", "risk": "rules_changed", "pending_documents": 0,
            "stale_findings": 44, "rules_changed": changed, "reextracting": 7,
        }}))
        .unwrap();
        assert!(text.contains("正在重抽，还差 7 份"), "{text}");
        assert!(!text.contains("finding run"), "{text}");
    }

    // REQ: GRF-008
    #[test]
    fn grf_008_three_kinds_of_nothing_are_told_apart() {
        let current = |extra: Value| {
            let mut value = json!({"projection": "current", "risk": "current",
                "pending_documents": 0, "stale_findings": 0});
            value
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            value
        };
        let queued = current(json!({"risk": "pending", "unfinished": 8}));
        let text = list(&json!({"items": [], "coverage": queued})).unwrap();
        assert!(
            text.starts_with("还有 8 份资料没处理完，现在还不能下结论\n"),
            "{text}"
        );
        assert!(
            text.contains("风险没算完") && text.contains("clairmap pipeline run"),
            "{text}"
        );
        assert!(
            !text.contains("没有匹配") && !text.contains("风险最新"),
            "{text}"
        );
        let text = list(&json!({"items": [], "coverage": current(json!({}))})).unwrap();
        assert!(text.starts_with("没有匹配的风险发现\n"), "{text}");

        let exported = |extra: Value| {
            let mut value = json!({"items": 0, "format": "csv", "rows": "finding",
                "with_values": false, "risk": "current"});
            value
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            export(&value).unwrap()
        };
        assert!(
            exported(json!({"risk": "pending", "unfinished": 8}))
                .contains("还有 8 份资料没处理完，现在还不能下结论")
        );
        assert!(exported(json!({"risk": "backfill_required"})).contains("说不上有没有发现"));
        assert!(exported(json!({})).contains("没有匹配的风险发现"));
        let some = exported(json!({"items": 3, "risk": "pending", "unfinished": 8}));
        assert!(some.contains("导出的不包括它们的结果"), "{some}");

        let text = run(&run_result(json!({"unfinished": 8}))).unwrap();
        assert!(text.contains("还有 8 份资料没处理完"), "{text}");
        // 等图谱、等算风险的都在这个数里，同一条命令不说两遍。
        let text = run(&run_result(json!({"unfinished": 8, "waiting_upstream": 2}))).unwrap();
        assert_eq!(text.matches("clairmap pipeline run").count(), 1, "{text}");
    }

    // REQ: GRF-008
    #[test]
    fn grf_008_every_wait_is_followed_by_a_step() {
        let text = run(&run_result(json!({"waiting_upstream": 2}))).unwrap();
        assert!(text.contains("2 份资料在等图谱"), "{text}");
        assert!(text.contains("clairmap pipeline run"), "{text}");
        assert!(!text.contains("failures"), "{text}");
        // 抽取失败的不会自己好，也不在图谱的失败清单里。
        let failed = json!({"waiting_upstream": 2, "upstream_failed": {"extract": 1, "graph": 0}});
        let text = run(&run_result(failed)).unwrap();
        assert!(text.contains("1 份资料抽取失败"), "{text}");
        assert!(text.contains("failures --segment extract"), "{text}");
        assert!(
            !text.contains("--segment graph") && !text.contains("在等图谱"),
            "{text}"
        );
        // 图谱放不下的重排也一样：只叫人去看是哪几份、各自能做什么。
        let failed = json!({"extract": 0, "graph": 1});
        for text in [
            run(&run_result(
                json!({"waiting_upstream": 1, "upstream_failed": failed}),
            )),
            list(&json!({"items": [], "coverage": {
                "projection": "current", "risk": "pending", "pending_documents": 0,
                "stale_findings": 0, "waiting_upstream": 1, "upstream_failed": failed,
            }})),
        ] {
            let text = text.unwrap();
            assert!(text.contains("pipeline failures --segment graph"), "{text}");
            assert!(!text.contains("pipeline retry"), "{text}");
        }
        for risk in ["pending", "backfill_required"] {
            let text = list(&json!({"items": [], "coverage": {
                "projection": "current", "risk": risk, "pending_documents": 0,
                "stale_findings": 44, "archived": true,
            }}))
            .unwrap();
            assert!(text.contains("项目已归档"), "{text}");
            assert!(!text.contains("clairmap "), "不给做不了的命令：{text}");
        }
        let text = run(&run_result(json!({"shared_pending": true}))).unwrap();
        assert!(text.contains("跨资料的发现还没算完"), "{text}");
    }

    // REQ: GRF-008、PLT-019
    #[test]
    fn grf_008_coverage_always_ends_with_a_step_that_works() {
        let text = |patch: Value| {
            let mut coverage = json!({
                "projection": "current", "risk": "pending", "pending_documents": 0,
                "stale_findings": 44,
            });
            coverage
                .as_object_mut()
                .unwrap()
                .extend(patch.as_object().unwrap().clone());
            let text = list(&json!({"items": [], "coverage": coverage})).unwrap();
            for name in ["Pending", "Current", "Backfill", "RulesChanged", "Failed"] {
                assert!(!text.contains(name), "状态名写中文：{text}");
            }
            text
        };
        let changed = json!({"recalculating": false, "documents": 10});
        // 重抽做完、图谱还没发布：这时算风险一份也不会做。
        for patch in [
            json!({"projection": "pending", "risk": "backfill_required"}),
            json!({"projection": "pending", "risk": "rules_changed", "rules_changed": changed}),
            json!({"projection": "pending", "waiting_upstream": 3, "rules_changed": changed}),
        ] {
            let text = text(patch);
            assert_eq!(text.matches("clairmap pipeline run").count(), 1, "{text}");
            assert!(!text.contains("finding run"), "{text}");
        }
        // 图谱做完了，才叫人全部重算。
        let text_all = text(json!({"risk": "rules_changed", "rules_changed": changed}));
        assert!(text_all.contains("finding run --all"), "{text_all}");
        let backfill = text(json!({"risk": "backfill_required"}));
        assert!(backfill.contains("finding run --all"), "{backfill}");
        // 算到一半停下。
        let half = text(json!({"pending_documents": 756}));
        assert!(half.contains("还有 756 份资料的风险没算完"), "{half}");
        assert!(half.contains("clairmap pipeline run"), "{half}");
        let resuming = json!({"recalculating": true, "documents": 0});
        let resuming = text(json!({"pending_documents": 756, "rules_changed": resuming}));
        assert_eq!(resuming.matches("clairmap ").count(), 1, "{resuming}");
        let failed = json!({"extract": 1, "graph": 0});
        let failed =
            text(json!({"pending_documents": 5, "waiting_upstream": 2, "upstream_failed": failed}));
        assert!(failed.contains("还有 5 份资料的风险没算完"), "{failed}");
        let done = text(json!({"risk": "current", "stale_findings": 0}));
        assert!(!done.contains("clairmap "), "{done}");
    }
}
