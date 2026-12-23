//! 检索的终端呈现：资料字符串一律安全转义。

use super::doc::hidden_label;
use clairmap_contracts::search::{
    IndexRun, IndexState, IndexStatus, QUERY_MAX_BYTES, SearchContext, SearchField, SearchKind,
    SearchLocation, SearchProjectReason, SearchProjectText, SearchProjectTextTruncation,
    SearchText,
};
use clairmap_core::text::Zeroizing;
use clairmap_core::{commands::CommandError, text::safe_display};
use serde_json::Value;
use std::fmt::Write;

pub(super) const RENDERERS: &[(&str, super::Renderer)] = &[
    ("search.text", render_text),
    ("search.project-text", render_project_text),
    ("search.query", render_query),
    ("search.filter", render_filter),
    ("search.index-status", render_status),
    ("search.index-run", render_run),
];

pub(crate) fn read_query(io: &dyn crate::stdio::Io) -> Result<Zeroizing<String>, CommandError> {
    let invalid = || {
        CommandError::usage(
            "未从标准输入读到合法查询；也可以直接提供关键词，例如 clairmap search text 密码。",
        )
    };
    if io.stdin_is_terminal() {
        return Err(invalid());
    }
    let mut bytes = io
        .read_stdin_line(QUERY_MAX_BYTES + 2)
        .map_err(|_| invalid())?
        .ok_or_else(invalid)?;
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
    }
    if bytes.len() > QUERY_MAX_BYTES {
        return Err(invalid());
    }
    Ok(Zeroizing::new(
        std::str::from_utf8(&bytes)
            .map_err(|_| invalid())?
            .to_owned(),
    ))
}

fn summary(s: &IndexStatus) -> String {
    let label = match s.state {
        IndexState::Unbuilt => "未补建；请运行 clairmap search index-run",
        IndexState::Building => "补建中",
        IndexState::Ready => "初扫完成",
        IndexState::Incompatible => "格式不兼容；请运行 clairmap search index-run --rebuild",
    };
    format!("索引：{label}；待办 {}，失败 {}\n", s.pending, s.failed)
}

fn kind_label(kind: SearchKind) -> &'static str {
    match kind {
        SearchKind::Body => "解析后正文",
        SearchKind::FileName => "文件名",
        SearchKind::Source => "来源信息",
        SearchKind::NoteText => "随手记原文",
    }
}

fn render_project_text(data: &Value) -> Option<String> {
    use clairmap_contracts::location::SourceLocation;
    let result: SearchProjectText = serde_json::from_value(data.clone()).ok()?;
    let mut out = result
        .coverage
        .index
        .as_ref()
        .map_or_else(String::new, summary);
    for hit in result.hits {
        let document = match hit.location {
            SourceLocation::Block { document_id, .. }
            | SourceLocation::Provenance { document_id, .. }
            | SourceLocation::Note { document_id, .. } => document_id,
        };
        let _ = write!(out, "{} {}", safe_display(&document), kind_label(hit.kind));
        if let Some(hidden) = hit.hidden {
            let _ = write!(out, "（{}）", hidden_label(hidden));
        }
        let _ = writeln!(out, "  {}", safe_display(&hit.excerpt.text));
        context_side(&mut out, hit.context.as_ref(), true);
        context_side(&mut out, hit.context.as_ref(), false);
    }
    for reason in &result.truncation_reasons {
        match reason {
            SearchProjectTextTruncation::PerDocumentWindowLimit => {
                out.push_str("每份资料最多 8 个窗口，部分命中未列出。\n")
            }
            SearchProjectTextTruncation::TotalLimit => {
                out.push_str("检索达到总量上限，结果不全。\n")
            }
            SearchProjectTextTruncation::Other => out.push_str("其他原因导致检索结果不全。\n"),
        }
    }
    if result.coverage.budget {
        if result.truncation_reasons.is_empty() {
            out.push_str("预算不足，结果不全。\n");
        }
        if result.next_cursor.is_none() {
            out.push_str("可用 --document 限定资料，或用原条件和原游标重试。\n");
        }
    } else if result.truncated && result.truncation_reasons.is_empty() {
        out.push_str("有未覆盖的内容。\n");
    }
    if result.coverage.no_effective_ir == Some(true) {
        out.push_str("这份资料没有生效的解析结果，正文覆盖不全。\n");
    }
    if let Some(cursor) = result.next_cursor {
        let _ = writeln!(out, "用 --cursor {} 续查。", safe_display(&cursor));
    }
    Some(out)
}

pub(crate) fn window_limited_project(data: &Value) -> Option<&str> {
    data["truncation_reasons"]
        .as_array()?
        .iter()
        .any(|reason| reason == "per_document_window_limit")
        .then(|| data["coverage"]["project_id"].as_str())
        .flatten()
}

pub(crate) fn single_project_mask(data: &Value) -> Option<bool> {
    data.pointer("/projects/0/masked")?.as_bool()
}

pub(super) fn truncation_guidance(
    command: &str,
    data: &Value,
    invocation: super::Invocation,
) -> Option<String> {
    let (prefix, masked) = match command {
        "search.project-text" if window_limited_project(data).is_some() => (
            "用 clairmap search text <词> --doc <文档> --limit 200 查看命中，",
            invocation.project_text_follow_up_mask,
        ),
        "search.text" if invocation.search_document && data["more"] == true => (
            "search text 每次",
            single_project_mask(data).unwrap_or(true),
        ),
        _ => return None,
    };
    let mask = if masked { " --mask" } else { "" };
    Some(format!(
        "{prefix}最多 200 处。更多内容可用 clairmap doc show <文档> --content{mask} 按块读，或换更具体的词。\n"
    ))
}

fn render_status(data: &Value) -> Option<String> {
    Some(summary(&serde_json::from_value(data.clone()).ok()?))
}

fn render_run(data: &Value) -> Option<String> {
    let result: IndexRun = serde_json::from_value(data.clone()).ok()?;
    let mut out = summary(&result.index);
    let _ = writeln!(
        out,
        "发布 {}，空目标 {}，已失效 {}，失败 {}。",
        result.indexed, result.empty, result.superseded, result.failed
    );
    if result.interrupted {
        out.push_str("已中断；可续跑。\n");
    } else if result.budget_reached {
        out.push_str("本轮达到预算；可续跑。\n");
    }
    Some(out)
}

fn render_text(data: &Value) -> Option<String> {
    let result: SearchText = serde_json::from_value(data.clone()).ok()?;
    let mut out = String::new();
    let all = matches!(
        result.scope,
        clairmap_contracts::search::SearchScope::AllProjects
    );
    for project in result.projects {
        let _ = write!(
            out,
            "项目 {}：{}",
            safe_display(&project.project_id),
            if let Some(reason) = project.reason {
                let detail = match reason {
                    SearchProjectReason::Locked => "项目被锁定或正忙",
                    SearchProjectReason::CannotOpen => "无法打开项目库",
                    SearchProjectReason::Integrity => "项目库或索引校验失败",
                    SearchProjectReason::MaskUnavailable => "无法确认遮挡设置",
                };
                format!("未搜索：{detail}。\n")
            } else if let Some(index) = &project.index {
                summary(index)
            } else {
                "未取得索引状态。\n".to_string()
            }
        );
        if project.budget {
            out.push_str("  达到预算，未完整检索。\n");
        }
        if project.no_effective_ir == Some(true) {
            out.push_str("指定文档没有有效解析正文；仍检索名称、来源及随手记。\n");
        }
    }
    if result.not_visited_projects != 0 {
        let _ = writeln!(out, "预算内未访问 {} 个项目。", result.not_visited_projects);
    }
    for hit in result.hits {
        if all {
            let _ = write!(out, "项目 {} / ", safe_display(&hit.project_id));
        }
        let _ = write!(
            out,
            "{} {}",
            safe_display(&hit.document_id),
            kind_label(hit.kind)
        );
        if hit.field != SearchField::NoteText {
            let _ = write!(out, "/{:?}", hit.field);
        }
        match hit.location {
            SearchLocation::Provenance { provenance_id } => {
                let _ = write!(out, " 出处 {}", safe_display(&provenance_id));
            }
            SearchLocation::Note {
                note_id,
                version_id,
            } => {
                let _ = write!(
                    out,
                    " 笔记 {} / {}",
                    safe_display(&note_id),
                    safe_display(&version_id)
                );
            }
            SearchLocation::Block {
                generation,
                block_seq,
                page,
                line_start,
                ..
            } => {
                let _ = write!(out, " 代 {generation} 块 {block_seq}");
                if let Some(page) = page {
                    let _ = write!(out, " 页 {page}");
                }
                if let Some(line) = line_start {
                    let _ = write!(out, " 行 {line}");
                }
            }
        }
        if hit.masked {
            out.push_str("（遮挡）");
        }
        if let Some(hidden) = hit.hidden {
            let _ = write!(out, "（{}）", hidden_label(hidden));
        }
        if let Some(found) = hit.matched {
            let _ = write!(out, " 字节 {}..{}", found.start, found.end);
        }
        out.push('\n');
        context_side(&mut out, hit.context.as_ref(), true);
        if let Some(excerpt) = hit.excerpt {
            let _ = writeln!(
                out,
                "  {}{}{}",
                if excerpt.cut_before { "…" } else { "" },
                safe_display(&excerpt.text),
                if excerpt.cut_after { "…" } else { "" }
            );
        }
        context_side(&mut out, hit.context.as_ref(), false);
    }
    if result.truncated {
        out.push_str("已达检索预算，结果不全。\n");
    }
    if result.more == Some(true) {
        out.push_str("还有其它可见命中。\n");
    }
    Some(out)
}

fn context_side(out: &mut String, context: Option<&SearchContext>, before: bool) {
    let Some(context) = context else { return };
    let (label, text) = if before {
        ("上文", &context.before)
    } else {
        ("下文", &context.after)
    };
    if !text.is_empty() {
        let _ = writeln!(out, "  {label} {}", safe_display(text));
    }
}

fn render_query(data: &Value) -> Option<String> {
    use clairmap_contracts::{entity::ProjectionState, search_query::SearchQuery};
    let result: SearchQuery = serde_json::from_value(data.clone()).ok()?;
    let complete = result.projection.state == ProjectionState::Current && result.gaps.is_empty();
    let mut out = super::entity::projection_header(result.projection);
    for gap in result.gaps {
        out.push_str(match gap {
            clairmap_contracts::search_query::SearchQueryGap::TrustedObservationProviderUnavailable =>
                "当前版本没有可信观测时间生产者；只会匹配已存在的可信观测事实。\n",
            clairmap_contracts::search_query::SearchQueryGap::WorkBudgetExhausted =>
                "达到本页工作预算；可以接续。\n",
        });
    }
    for id in &result.skipped_entity_ids {
        let _ = writeln!(
            out,
            "实体 {0} 的证据太多，这次没核完，已越过；可用 clairmap entity show {0} 单独看。",
            safe_display(id)
        );
    }
    for item in &result.items {
        let _ = writeln!(
            out,
            "实体 {} {}：{}",
            safe_display(&item.id),
            item.entity_type.name_zh(),
            safe_display(&item.label)
        );
        super::entity::write_summary_meta(
            &mut out,
            item.state,
            &item.sources,
            item.confidence,
            item.evidence_count,
            item.evidence_count_incomplete,
        );
        if let Some(normalized) = &item.normalized {
            let _ = writeln!(out, "  规范值：{}", safe_display(normalized));
        }
    }
    if result.items.is_empty() {
        out.push_str(if complete && result.next_cursor.is_none() {
            "没有匹配的实体。\n"
        } else {
            "本页没有已核实的实体。\n"
        });
    }
    super::entity::write_cursor(&mut out, result.next_cursor.as_deref());
    Some(out)
}

fn render_filter(data: &Value) -> Option<String> {
    use clairmap_contracts::{location::SourceLocation, search_filter::SearchFilter};
    let result: SearchFilter = serde_json::from_value(data.clone()).ok()?;
    let mut out = String::new();
    let (projects, not_visited, truncated, empty, finished, has_cursor) = match result {
        SearchFilter::Text {
            hits,
            projects,
            not_visited_projects,
            truncated,
            more,
            ..
        } => {
            let empty = hits.is_empty();
            for hit in hits {
                let _ = write!(
                    out,
                    "项目 {} / {} {:?}/{:?}",
                    safe_display(&hit.project_id),
                    safe_display(&hit.document_id),
                    hit.kind,
                    hit.field
                );
                match hit.location {
                    SourceLocation::Block {
                        generation,
                        block_id,
                        ..
                    } => {
                        let _ = write!(out, " 代 {generation} 块 {}", safe_display(&block_id));
                    }
                    SourceLocation::Provenance { provenance_id, .. } => {
                        let _ = write!(out, " 出处 {}", safe_display(&provenance_id));
                    }
                    SourceLocation::Note {
                        note_id,
                        version_id,
                        ..
                    } => {
                        let _ = write!(
                            out,
                            " 笔记 {} / {}",
                            safe_display(&note_id),
                            safe_display(&version_id)
                        );
                    }
                }
                let _ = writeln!(out, " 字节 {}..{}", hit.matched.start, hit.matched.end);
                let e = hit.excerpt;
                let range = hit.matched.start.checked_sub(e.start)?
                    ..hit.matched.end.checked_sub(e.start)?;
                let value = e.text.get(range.clone())?;
                let _ = writeln!(
                    out,
                    "  {}{}⟦{}⟧{}{}",
                    if e.cut_before { "…" } else { "" },
                    safe_display(e.text.get(..range.start)?),
                    safe_display(value),
                    safe_display(e.text.get(range.end..)?),
                    if e.cut_after { "…" } else { "" }
                );
            }
            if more == Some(true) {
                out.push_str("还有其它可见命中；可增大 --limit 重查。\n");
            }
            (
                projects,
                not_visited_projects,
                truncated,
                empty,
                more == Some(false),
                false,
            )
        }
        SearchFilter::Documents {
            documents,
            projects,
            not_visited_projects,
            truncated,
            next_cursor,
            ..
        } => {
            let empty = documents.is_empty();
            for doc in documents {
                let _ = writeln!(
                    out,
                    "项目 {} / {} {:?} 格式 {} 解析 {:?} 出处 {} 导入毫秒 {}",
                    safe_display(&doc.project_id),
                    safe_display(&doc.document_id),
                    doc.kind,
                    safe_display(if doc.file_type.is_empty() {
                        "-"
                    } else {
                        &doc.file_type
                    }),
                    doc.parse_state,
                    safe_display(&doc.provenance_id),
                    doc.imported_ms
                );
                if let Some(name) = &doc.file_name {
                    let _ = writeln!(out, "  名称：{}", safe_display(name));
                }
                if let Some(source) = &doc.source {
                    let _ = writeln!(out, "  来源：{}", safe_display(source));
                }
            }
            super::entity::write_cursor(&mut out, next_cursor.as_deref());
            (
                projects,
                not_visited_projects,
                truncated,
                empty,
                next_cursor.is_none(),
                next_cursor.is_some(),
            )
        }
    };
    let mut complete = finished && !truncated && not_visited == 0;
    for status in projects {
        use clairmap_contracts::{entity::ProjectionState, search::SearchProjectState};
        complete &= status.state == SearchProjectState::Searched
            && !status.budget
            && status.no_effective_ir != Some(true)
            && status
                .projection
                .as_ref()
                .is_none_or(|p| p.state == ProjectionState::Current);
        let _ = writeln!(
            out,
            "项目 {}：{:?}",
            safe_display(&status.project_id),
            status.state
        );
        if let Some(index) = status.index {
            out.push_str(&summary(&index));
        }
        if let Some(projection) = status.projection {
            out.push_str(&super::entity::projection_header(projection));
        }
        if let Some(reason) = status.reason {
            let _ = writeln!(out, "  未完整读取：{reason:?}");
        }
        if status.no_effective_ir == Some(true) {
            out.push_str("  指定文档没有有效解析正文。\n");
        }
        if status.parse_tasks_incomplete == Some(true) {
            out.push_str("  有非成功的解析任务；这里只检索已发布的正文、名称、来源与随手记。\n");
        }
        if status.budget {
            out.push_str("  预算不足，结果不全。\n");
            out.push_str(if has_cursor {
                "  可用 --cursor 续查，或用 --doc 限定资料。\n"
            } else {
                "  可用 --doc 限定资料后重查。\n"
            });
        }
    }
    if not_visited != 0 {
        let _ = writeln!(out, "预算内未访问 {not_visited} 个项目。");
    }
    if empty {
        out.push_str(if complete {
            "没有匹配。\n"
        } else {
            "本页没有已核实的结果。\n"
        });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sch_001_sch_002_budget_message_explains_how_to_continue() {
        let coverage = serde_json::json!({
            "project_id": "test", "state": "budget", "budget": true, "masked": false,
        });
        let project = render_project_text(&serde_json::json!({
            "hits": [], "coverage": coverage, "truncated": true,
        }))
        .unwrap();
        assert!(project.contains("预算不足，结果不全"));
        assert!(project.contains("--document"));

        let filter = render_filter(&serde_json::json!({
            "mode": "documents", "scope": "project", "documents": [],
            "projects": [{"project_id":"test","state":"budget","budget":true,"category_available":false}],
            "not_visited_projects": 0, "truncated": true, "next_cursor": "test-cursor",
        })).unwrap();
        assert!(filter.contains("预算不足，结果不全"));
        assert!(filter.contains("--cursor"));
        assert!(filter.contains("test-cursor"));
    }
}
