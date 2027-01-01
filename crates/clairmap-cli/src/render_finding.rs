//! 风险发现的终端输出。资料值、文件名和用户备注经安全显示。

use std::fmt::Write;

use clairmap_contracts::{entity::ProjectionState, finding::*};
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
    let primary = match &item.subject {
        FindingSubject::Document { document_id, .. } => item
            .document_places
            .iter()
            .find(|place| place.document_id == *document_id),
        _ => None,
    };
    let qualifier = if item.places_incomplete {
        "至少"
    } else {
        "共"
    };
    let suffix = primary.map_or_else(String::new, |place| {
        format!("  {qualifier} {} 处", place.place_count)
    });
    let _ = writeln!(
        out,
        "{}  {}  {:?}  {:.2}  {}  {}{suffix}",
        safe_display(&item.id),
        safe_display(&item.title),
        item.severity,
        item.score,
        item.state.as_str(),
        safe_display(value)
    );
    for place in &item.document_places {
        if Some(place) != primary {
            let label = if place.filename.is_empty() {
                &place.document_id
            } else {
                &place.filename
            };
            let _ = writeln!(
                out,
                "  {}  {qualifier} {} 处",
                safe_display(label),
                place.place_count
            );
        }
        let _ = writeln!(out, "  查看导入时的位置：{}", place_command(place));
    }
    if item.places_incomplete {
        let _ = writeln!(out, "  位置没有核全。可在同一项目的搜索页按原值搜索。");
    }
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

fn place_command(place: &FindingDocumentPlaces) -> String {
    format!(
        "clairmap doc show {} --project {} --places",
        safe_display(&place.document_id),
        safe_display(&place.project_id)
    )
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

/// 还有资料没处理完时的那一句：不下结论，沙箱用不了的写明原因。各命令与回执都用它。
pub(super) fn unfinished(count: u64, sandbox: Option<u64>) -> String {
    let mut text = format!("还有 {count} 份资料没处理完，现在还不能下结论");
    if let Some(blocked) = sandbox {
        let _ = write!(text, "；沙箱不可用，其中 {blocked} 份暂不能解析");
    }
    text
}

/// 没处理完的怎么往下做：沙箱用不了时，推进流水线也做不了。
fn unfinished_step(sandbox: Option<u64>) -> &'static str {
    if sandbox.is_some() {
        "查看沙箱怎么了 · clairmap doctor"
    } else {
        "没在跑的话接着做 · clairmap pipeline run"
    }
}

pub(super) const CLEANING: &str = "删掉的资料还在清理，结果可能还会变";
pub(super) const ARCHIVED: &str = "项目已归档，归档时还没处理完，结果不全";
const NOTHING_READ: &str = "一份资料都没读成";
const PARTLY_READ: &str = "有资料没读成、没读全或还不支持，结果不全";
/// 只差读不了的、又一条都没有时，写在上面那句前面。别处不许写。
const READ_NONE: &str = "读到的资料里没有发现；";
/// 清单与导出可能带着筛选，换一种说法，带没带都对。
const READ_NO_MATCH: &str = "读到的资料里没有匹配的风险发现；";

/// 每条缘由的那一句。有哪几条、谁先谁后在 [`FindingCaveat::of`]，这里只管说法。
/// `empty` 为真表示一条发现都没有，`none` 是缘由只有没读全这一条时写在前面的（[`READ_NONE`] 或 [`READ_NO_MATCH`]），不该写的为空。沙箱的原因已经写在没处理完的那一句里，不另起一行。
fn caveat(
    row: FindingCaveat,
    count: u64,
    sandbox: Option<u64>,
    empty: bool,
    none: &str,
) -> Option<String> {
    let text = match row {
        FindingCaveat::Unfinished => return Some(unfinished(count, sandbox)),
        FindingCaveat::Cleaning => return Some(CLEANING.into()),
        FindingCaveat::Archived => return Some(ARCHIVED.into()),
        FindingCaveat::SandboxUnavailable => return None,
        FindingCaveat::Reextract => "抽取规则变过，旧结果还没更新",
        FindingCaveat::RulesChanged => "风险规则变过，旧结果还没更新",
        FindingCaveat::BackfillRequired => "有资料还没做过风险分析",
        FindingCaveat::Blocked => "有资料没处理成功，和它们有关联的风险停着",
        FindingCaveat::Failed => "有的风险分析失败了，等重试",
        FindingCaveat::Behind => "风险分析还没做完",
        FindingCaveat::NothingRead => NOTHING_READ,
        FindingCaveat::PartlyRead => {
            return Some(format!("{none}{PARTLY_READ}"));
        }
    };
    let tail = if empty {
        "说不上有没有发现"
    } else {
        "结果可能不全"
    };
    Some(format!("{text}，{tail}"))
}

/// 没有资料待办，剩下的是账号、口令这类跨资料的发现。
fn shared_pending(out: &mut String) {
    out.push_str("  跨资料的发现还没算完，接着做 · clairmap finding run\n");
}

/// 还排着的、还在清理的，和怎么往下做。`step` 为假时只写几份：要先重抽，命令另给。
fn queued(out: &mut String, item: &FindingCoverage, said: Option<FindingCaveat>, step: bool) {
    let mut line = |text: Option<String>, step: Option<&str>| {
        let parts: Vec<_> = text.iter().map(String::as_str).chain(step).collect();
        if !parts.is_empty() {
            let _ = writeln!(out, "  {}", parts.join("，"));
        }
    };
    let next = unfinished_step(item.unfinished_sandbox);
    if let Some(count) = item.unfinished {
        let text = (said != Some(FindingCaveat::Unfinished))
            .then(|| unfinished(count, item.unfinished_sandbox));
        line(text, step.then_some(next));
    }
    if item.cleaning {
        let text = (said != Some(FindingCaveat::Cleaning)).then(|| CLEANING.into());
        line(text, (step && item.unfinished.is_none()).then_some(next));
    }
}

/// `said` 是上面已经写过的那一条，这里不重复，只给下一步。
fn coverage(out: &mut String, item: &FindingCoverage, said: Option<FindingCaveat>, found: bool) {
    let rows = item.caveats.clone().unwrap_or_else(|| item.caveats());
    let none = if !found && rows.len() == 1 {
        READ_NONE
    } else {
        ""
    };
    // 没读成的那一行：有别的缘由时也写。
    let unread_row = |out: &mut String| {
        for row in [FindingCaveat::NothingRead, FindingCaveat::PartlyRead] {
            if rows.contains(&row)
                && said != Some(row)
                && let Some(text) = caveat(row, 0, None, !found, none)
            {
                let _ = writeln!(out, "  {text}");
            }
        }
    };
    let graph = match item.projection {
        ProjectionState::Current => "最新",
        ProjectionState::BackfillRequired => "待回填",
        ProjectionState::Pending => "待更新",
        ProjectionState::Failed => "有失败项",
    };
    let risk = match item.risk {
        RiskCoverage::Current if rows.is_empty() => "最新",
        // 有没读成的、归档的等：算过的是最新，可不能说整个项目的风险最新。
        RiskCoverage::Current => "只算了读到的",
        RiskCoverage::Pending => "没算完",
        RiskCoverage::BackfillRequired => "有资料没算过",
        RiskCoverage::RulesChanged => "规则已变",
    };
    let _ = write!(
        out,
        "覆盖  图谱{graph}，风险{risk}，待处理 {}，旧规则发现 {}",
        item.unfinished.unwrap_or(item.pending_documents),
        item.stale_findings
    );
    if item.archived {
        // 归档项目不能算也不能重抽，不给做不了的命令。
        out.push('\n');
        if rows.contains(&FindingCaveat::Archived) && said != Some(FindingCaveat::Archived) {
            let _ = writeln!(out, "  {ARCHIVED}");
        }
        unread_row(out);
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
        out.push('\n');
        queued(out, item, said, false);
        let _ = writeln!(out, "  正在重抽，还差 {count} 份");
        unread_row(out);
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
        out.push('\n');
        queued(out, item, said, false);
        let _ = writeln!(out, "  等重抽 {count} 份");
        unread_row(out);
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
    // 排着的都在这个数里，不再分开说等图谱、等算风险；别的步骤（规则变了、上游有失败的）照旧另说。
    queued(out, item, said, true);
    unread_row(out);
    let queued = item.unfinished;
    if let Some(count) = item
        .waiting_upstream
        .filter(|_| queued.is_none() || item.upstream_failed.is_some())
    {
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
    if graph_first {
        if item.waiting_upstream.is_none() && queued.is_none() && !item.cleaning {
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
    } else if queued.is_none()
        && !item.cleaning
        && item.pending_documents != 0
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
    let mut said = None;
    if value.items.is_empty() {
        let item = value.coverage.as_ref();
        let rows = item.map_or_else(Vec::new, |item| {
            item.caveats.clone().unwrap_or_else(|| item.caveats())
        });
        if value.document_processing {
            out.push_str("这份资料还在处理，说不上有没有发现\n");
        } else if value.document_not_read {
            out.push_str("这份资料没有读到内容，说不上有没有发现\n");
        } else if let Some(row) = rows.first() {
            // 最要紧的一条写在最前面，其余的在下面的覆盖里。
            let none = if rows.len() == 1 { READ_NO_MATCH } else { "" };
            let count = item.and_then(|item| item.unfinished).unwrap_or_default();
            let sandbox = item.and_then(|item| item.unfinished_sandbox);
            if let Some(text) = caveat(*row, count, sandbox, true, none) {
                let _ = writeln!(out, "{text}");
            }
            said = Some(*row);
        } else {
            out.push_str("没有匹配的风险发现\n");
        }
    }
    if let Some(item) = &value.coverage {
        // 只问一份资料、那份还在处理或没读到的，上面另说过了，这里也不说读到的里没有。
        coverage(&mut out, item, said, said.is_none());
    }
    if let Some(next) = value.next_cursor {
        let _ = writeln!(out, "下一页 --cursor {}", safe_display(&next));
    }
    Some(out)
}

fn stats(value: &Value) -> Option<String> {
    let value: FindingStats = serde_json::from_value(value.clone()).ok()?;
    let mut out = String::new();
    let found = value.by_severity.iter().any(|item| item.count != 0);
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
    coverage(&mut out, &value.coverage, None, found);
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
    if value.place_check_incomplete {
        let _ = writeln!(
            out,
            "处置已记录。位置没有核全，可在同一项目的搜索页按原值搜索。"
        );
    } else if !value.remaining_places.is_empty() {
        let _ = writeln!(out, "这份内容在导入时有多处位置，请逐处核对。");
    }
    for warning in value.remaining_places {
        let place = &warning.document;
        let (qualifier, lower) = if warning.places_incomplete {
            ("至少", "至少")
        } else {
            ("共", "")
        };
        let _ = writeln!(
            out,
            "  {}  {qualifier} {} 处",
            safe_display(&place.filename),
            place.place_count
        );
        for path in &warning.places {
            let _ = writeln!(out, "    {}", safe_display(path));
        }
        let remaining = place
            .place_count
            .saturating_sub(warning.places.len() as u64);
        if remaining > 0 {
            let _ = writeln!(
                out,
                "    {lower}还有 {remaining} 处。查看：{}",
                place_command(place)
            );
        }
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
    if value.items > 0 {
        out.push_str("路径记录于导入时。\n");
    }
    // 空文件本身看不出是哪一种，在回执里写明。
    let count = value.unfinished.unwrap_or_default();
    match &value.caveats {
        Some(rows) if rows.is_empty() && value.items == 0 => {
            out.push_str("没有匹配的风险发现\n");
        }
        rows => {
            for row in rows.iter().flatten() {
                let only = rows.as_ref().is_some_and(|rows| rows.len() == 1);
                let none = if only && value.items == 0 {
                    READ_NO_MATCH
                } else {
                    ""
                };
                let empty = value.items == 0;
                let text = caveat(*row, count, value.unfinished_sandbox, empty, none);
                if let Some(text) = text {
                    let _ = writeln!(out, "{text}");
                }
            }
        }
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
    // 一份都没做成是因为要先重抽：还有没处理完的、还在清理时，先写那两句，再写这个。
    let why = match (value.reextracting, value.reextract_first) {
        _ if value.documents != 0 => None,
        (Some(count), _) => Some(format!("还有 {count} 份资料正在重抽，做完再算")),
        (None, Some(count)) => Some(format!("{count} 份资料的抽取规则变过，要先重抽")),
        (None, None) => None,
    };
    let held = value.unfinished.is_some() || value.cleaning;
    let mut out = match &why {
        Some(_) if held => "这次没有资料可以分析\n".into(),
        Some(why) => format!("这次没有资料可以分析：{why}\n"),
        None => format!(
            "已分析 {} 份资料，新增 {}，变化 {}，消失 {}，待办 {}，失败 {}\n",
            value.documents,
            value.findings_new,
            value.findings_changed,
            value.findings_gone,
            value.unfinished.unwrap_or(value.pending),
            value.failed
        ),
    };
    let reextract = value.reextract_first.is_some() || value.reextracting.is_some();
    if let Some(count) = value.unfinished {
        let text = unfinished(count, value.unfinished_sandbox);
        let _ = if reextract {
            writeln!(out, "  {text}")
        } else {
            writeln!(
                out,
                "  {text}，{}",
                unfinished_step(value.unfinished_sandbox)
            )
        };
    }
    if value.cleaning {
        let _ = if reextract || value.unfinished.is_some() {
            writeln!(out, "  {CLEANING}")
        } else {
            writeln!(out, "  {CLEANING}，{}", unfinished_step(None))
        };
    }
    // 这里不知道整个项目有没有发现，只说结果不全。
    for row in value.caveats.iter().flatten() {
        if matches!(row, FindingCaveat::NothingRead | FindingCaveat::PartlyRead)
            && let Some(text) = caveat(*row, 0, None, false, "")
        {
            let _ = writeln!(out, "  {text}");
        }
    }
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
    if value.risk_changes_total != 0 {
        if value.interrupted || value.budget_reached || value.yielded {
            let _ = writeln!(
                out,
                "还没算完，到现在为止有 {} 条风险变了，列出 {} 条：",
                value.risk_changes_total,
                value.risk_changes.len()
            );
        } else {
            let _ = writeln!(
                out,
                "本轮有 {} 条风险发生变化，列出 {} 条：",
                value.risk_changes_total,
                value.risk_changes.len()
            );
        }
        for change in &value.risk_changes {
            let _ = writeln!(
                out,
                "  {}  {}  {} → {}",
                safe_display(&change.id),
                safe_display(&change.title),
                safe_display(&change.from),
                safe_display(&change.to)
            );
        }
        if value.risk_changes_total > value.risk_changes.len() as u64 {
            out.push_str("  其余变化请用 clairmap finding list --include-gone 查看\n");
        }
    }
    if let Some(why) = why.filter(|_| held) {
        let _ = writeln!(out, "  {why}");
    }
    // 资料要先重抽时只说这一步，命令写在后面的提示里。
    if reextract {
        super::pipeline::unread(
            &mut out,
            value.unpublished.as_ref(),
            value.ocr_skipped.as_ref(),
            value.partly_read.as_ref(),
            value.not_read.as_ref(),
        );
        return Some(out);
    }
    if let Some(count) = value
        .waiting_upstream
        .filter(|_| value.unfinished.is_none() || value.upstream_failed.is_some())
    {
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

    #[test]
    fn grf_007_mixed_disposition_uses_each_warning_count() {
        let text = decide(&json!({
            "items": [], "place_check_incomplete": true,
            "remaining_places": [
                {"document":{"document_id":"d1","project_id":"p","filename":"partial.ini","place_count":1},"places":["/a"],"places_incomplete":true},
                {"document":{"document_id":"d2","project_id":"p","filename":"exact.ini","place_count":3},"places":["/b","/c","/d"]}
            ],
        })).unwrap();
        assert!(text.contains("位置没有核全，可在同一项目的搜索页按原值搜索"));
        assert!(text.contains("partial.ini  至少 1 处"));
        assert!(text.contains("exact.ini  共 3 处"));
    }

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

    const QUEUED: &str = "还有 8 份资料没处理完，现在还不能下结论";

    /// 照表的六行：说法里认得出这一行的几个字，和核心给的样子。沙箱那一行只会和第一行同时有。
    fn table() -> Vec<(&'static str, Value)> {
        let changed = json!({"recalculating": false, "documents": 3});
        let blocked = json!({"extract": 1, "graph": 0});
        let nothing = json!({"total": 1, "parse_failed": 1, "nothing_read": true, "command": "c"});
        vec![
            (CLEANING, json!({"risk": "pending", "cleaning": true})),
            (
                "等重抽 2 份",
                json!({"risk": "current", "reextract_first": 2}),
            ),
            (
                "finding run --all",
                json!({"risk": "rules_changed", "rules_changed": changed}),
            ),
            ("finding run --all", json!({"risk": "backfill_required"})),
            (
                "failures --segment extract",
                json!({"risk": "pending", "waiting_upstream": 3, "upstream_failed": blocked}),
            ),
            (
                "finding run --retry-failed",
                json!({"risk": "pending", "failed": 1}),
            ),
            (
                NOTHING_READ,
                json!({"risk": "current", "not_read": nothing}),
            ),
            (
                PARTLY_READ,
                json!({"risk": "current", "not_read": {"total": 1, "parse_failed": 1, "command": "c"}}),
            ),
            (
                PARTLY_READ,
                json!({"risk": "current", "not_read": {"total": 0, "unsupported": 1, "command": "c"}}),
            ),
        ]
    }

    /// 只差读不了的那一整句去掉以后，剩下的字里不许再说没有。
    /// `whole` 是该有的那一整句的前半句（不带筛选的与可能带筛选的说法不同），不该有整句的为空。
    fn assert_no_none(text: &str, whole: &str) {
        let mut rest = text.replace("有没有发现", "");
        for none in [READ_NONE, READ_NO_MATCH] {
            let sentence = format!("{none}{PARTLY_READ}");
            let count = text.matches(&sentence).count();
            assert_eq!(count, usize::from(none == whole), "{sentence}：{text}");
            rest = rest.replace(&sentence, "");
        }
        for none in [
            "没有发现",
            "没有匹配",
            "没有符合条件",
            "读到的资料里",
            "风险最新",
        ] {
            assert!(!rest.contains(none), "{none}：{text}");
        }
    }

    fn covered(extra: &Value, more: Value) -> Value {
        let mut value =
            json!({"projection": "current", "pending_documents": 0, "stale_findings": 0});
        let map = value.as_object_mut().unwrap();
        map.extend(extra.as_object().unwrap().clone());
        map.extend(more.as_object().unwrap().clone());
        value
    }

    /// 清单（空的、有内容的）与统计各写出来的样子。
    fn told(coverage: &Value) -> [String; 3] {
        let item = json!({"id": "fnd_1", "type": "password_reuse", "subkind": "same_password",
            "rule": "r", "title": "虚构", "severity": "high", "score": 1.0, "confidence": 0.9,
            "band": "high", "state": "new", "subject": {"kind": "project"}, "evidence_count": 1,
            "document_count": 1, "impact_count": 0,
            "first_seen": {"time": "2026-12-20T00:00:00Z", "hlc": {"wall_ms": 0, "counter": 0}},
            "last_seen": {"time": "2026-12-20T00:00:00Z", "hlc": {"wall_ms": 0, "counter": 0}},
            "model_only": false, "example_only": false, "stale": false});
        let by = json!({"by_type": [], "by_severity": [], "by_band": [], "by_state": [],
            "excluded": [], "coverage": coverage});
        [
            list(&json!({"items": [], "coverage": coverage})).unwrap(),
            list(&json!({"items": [item], "coverage": coverage})).unwrap(),
            stats(&by).unwrap(),
        ]
    }

    // REQ: GRF-008
    #[test]
    fn grf_008_every_row_of_the_table_is_told_and_none_only_when_there_is_no_row() {
        let [empty, ..] = told(&covered(&json!({"risk": "current"}), json!({})));
        assert!(empty.starts_with("没有匹配的风险发现\n"), "{empty}");
        assert!(empty.contains("风险最新"), "{empty}");
        for (said, row) in table() {
            for (place, text) in told(&covered(&row, json!({}))).iter().enumerate() {
                assert!(text.contains(said), "{said}：{text}");
                // 空清单与没有发现的统计写整句，有内容的清单只写后半句。
                let whole = if said == PARTLY_READ {
                    [READ_NO_MATCH, "", READ_NONE][place]
                } else {
                    ""
                };
                assert_no_none(text, whole);
                assert!(!text.contains("没处理完"), "{said}：{text}");
            }
            // 同时还有没处理完的：这一句总在最前面，别的那一行照样写。
            for sandbox in [false, true] {
                let mut more = json!({"unfinished": 8});
                if row["risk"] == "current" {
                    more["risk"] = json!("pending");
                }
                if sandbox {
                    more["unfinished_sandbox"] = json!(8);
                }
                for text in told(&covered(&row, more)) {
                    let place = |part: &str| text.find(part).unwrap_or(usize::MAX);
                    assert!(place(QUEUED) < place(said), "{said}：{text}");
                    assert!(place(said) != usize::MAX, "{said}：{text}");
                    assert_eq!(text.matches("没处理完").count(), 1, "不说两遍：{text}");
                    assert_no_none(&text, "");
                    assert_eq!(text.contains("沙箱不可用"), sandbox, "{text}");
                    if sandbox {
                        assert!(!text.contains("clairmap pipeline run"), "{text}");
                    }
                    let step = row.get("reextract_first").is_none();
                    let next = if sandbox { "doctor" } else { "pipeline run" };
                    assert_eq!(text.contains(next), step, "{next}：{text}");
                }
            }
        }
        // 只问一份资料、那份还没读到的：不能说读到的里没有。
        for flag in ["document_processing", "document_not_read"] {
            let hint = json!({"total": 1, "parse_failed": 1, "command": "c"});
            let mut value = json!({"items": [],
                "coverage": covered(&json!({"risk": "current"}), json!({"not_read": hint}))});
            value[flag] = json!(true);
            let text = list(&value).unwrap();
            assert!(
                text.contains("说不上有没有发现") && text.contains(PARTLY_READ),
                "{text}"
            );
            assert_no_none(&text, "");
        }
        // 没读成的那一行和第 2、4 行同时有：两行都写，只写结果不全那半句。
        for (said, row) in table() {
            if row.get("not_read").is_some() {
                continue;
            }
            for (nothing_read, last) in [(true, NOTHING_READ), (false, PARTLY_READ)] {
                let hint = json!({"total": 1, "parse_failed": 1, "nothing_read": nothing_read, "command": "c"});
                for text in told(&covered(&row, json!({"not_read": hint}))) {
                    assert!(text.contains(said) && text.contains(last), "{said}：{text}");
                    assert_no_none(&text, "");
                }
            }
        }
    }

    // REQ: GRF-008
    #[test]
    fn grf_008_an_archived_project_only_says_it_was_not_finished() {
        let row = covered(&json!({"risk": "pending", "archived": true}), json!({}));
        for text in told(&row) {
            assert_eq!(text.matches(ARCHIVED).count(), 1, "{text}");
            assert!(
                !text.contains("没有匹配") && !text.contains(" · clairmap"),
                "{text}"
            );
        }
        for text in told(&covered(
            &json!({"risk": "current", "archived": true}),
            json!({}),
        )) {
            assert!(!text.contains("归档"), "算完了的不提：{text}");
        }
    }

    // REQ: GRF-008
    #[test]
    fn grf_008_export_and_run_receipts_follow_the_same_table() {
        let exported = |items: u64, mut extra: Value| {
            extra["items"] = json!(items);
            let mut value = json!({"format": "csv", "rows": "finding", "with_values": false,
                "risk": "current"});
            let map = value.as_object_mut().unwrap();
            map.extend(extra.as_object().unwrap().clone());
            export(&value).unwrap()
        };
        assert!(exported(0, json!({"caveats": []})).contains("没有匹配的风险发现"));
        assert!(!exported(3, json!({"caveats": []})).contains("没有匹配"));
        for (row, said) in [
            ("archived", ARCHIVED),
            ("cleaning", CLEANING),
            ("reextract", "抽取规则变过"),
            ("rules_changed", "风险规则变过"),
            ("backfill_required", "还没做过风险分析"),
            ("blocked", "没处理成功"),
            ("failed", "分析失败"),
            ("behind", "还没做完"),
            ("nothing_read", NOTHING_READ),
            ("partly_read", "没读成"),
        ] {
            for items in [0, 3] {
                let text = exported(items, json!({"caveats": [row]}));
                assert!(text.contains(said), "{text}");
                let whole = if row == "partly_read" && items == 0 {
                    READ_NO_MATCH
                } else {
                    ""
                };
                assert_no_none(&text, whole);
                let both = json!({"unfinished": 8, "unfinished_sandbox": 8,
                    "caveats": ["unfinished", "sandbox_unavailable", row]});
                let text = exported(items, both);
                assert!(text.find(QUEUED) < text.find(said), "{text}");
                assert!(text.contains("沙箱不可用"), "{text}");
                assert_no_none(&text, "");
            }
        }
        for (said, row) in table() {
            let mut value = row.clone();
            value.as_object_mut().unwrap().remove("risk");
            if let Some(hint) = row.get("not_read") {
                let last = if hint.get("nothing_read").is_some() {
                    "nothing_read"
                } else {
                    "partly_read"
                };
                value["caveats"] = json!([last]);
            }
            let backfill = row["risk"] == "backfill_required";
            let text = run(&run_result(value.clone())).unwrap();
            // 回执里没有要回填这一样；要重抽的写在第一句。
            let said = if row.get("reextract_first").is_some() {
                "要先重抽"
            } else {
                said
            };
            assert!(backfill || text.contains(said), "{said}：{text}");
            assert_no_none(&text, "");
            value["unfinished"] = json!(8);
            let text = run(&run_result(value.clone())).unwrap();
            assert!(text.contains(QUEUED), "{text}");
            assert!(
                backfill || text.find(QUEUED) < text.find(said),
                "{said}：{text}"
            );
            assert!(text.contains("待办 8") || !text.contains("待办"), "{text}");
            value["unfinished_sandbox"] = json!(8);
            let text = run(&run_result(value)).unwrap();
            assert!(text.contains("沙箱不可用"), "{text}");
            assert!(!text.contains("clairmap pipeline run"), "{text}");
        }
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
