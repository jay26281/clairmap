//! 检索的终端呈现：资料字符串一律安全转义。

use clairmap_contracts::search::{
    IndexRun, IndexState, IndexStatus, QUERY_MAX_BYTES, SearchLocation, SearchProjectReason,
    SearchText,
};
use clairmap_core::text::Zeroizing;
use clairmap_core::{commands::CommandError, text::safe_display};
use serde_json::Value;
use std::fmt::Write;

pub(super) const RENDERERS: &[(&str, super::Renderer)] = &[
    ("search.text", render_text),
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
            "{} {:?}/{:?}",
            safe_display(&hit.document_id),
            hit.kind,
            hit.field
        );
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
        if let Some(found) = hit.matched {
            let _ = write!(out, " 字节 {}..{}", found.start, found.end);
        }
        out.push('\n');
        if let Some(excerpt) = hit.excerpt {
            let _ = writeln!(
                out,
                "  {}{}{}",
                if excerpt.cut_before { "…" } else { "" },
                safe_display(&excerpt.text),
                if excerpt.cut_after { "…" } else { "" }
            );
        }
    }
    if result.truncated {
        out.push_str("已达检索预算，结果不全。\n");
    }
    if result.more == Some(true) {
        out.push_str("还有其它可见命中。\n");
    }
    Some(out)
}
