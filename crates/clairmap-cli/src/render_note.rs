//! 随手记的版本和原文展示：正文只作终端文本，不解释控制字符或标记。

use std::fmt::Write;

use clairmap_contracts::note::{
    NoteDeleteResult, NoteEditResult, NoteHistory, NoteOrigin, NoteVersion, NoteVersionInfo,
    NoteVersionState,
};
use clairmap_core::text::{safe_display, safe_display_content};
use serde_json::Value;

pub(super) const RENDERERS: &[(&str, super::Renderer)] = &[
    ("note.history", render_history),
    ("note.show", render_show),
    ("note.edit", render_edit),
    ("note.delete", |data| {
        let result: NoteDeleteResult = serde_json::from_value(data.clone()).ok()?;
        let mut text = super::doc::render_deletion(result.result);
        if let Some(origin) = &result.origin {
            let _ = writeln!(text, "  {}", origin_line(origin));
        }
        Some(text)
    }),
];

/// 一条笔记是从哪里、什么时候记下的，第几版。
pub(super) fn origin_line(origin: &NoteOrigin) -> String {
    let source = super::origin_text(origin.source.as_deref(), origin.source_auto);
    format!(
        "来源 {source}，记于 {}（UTC），第 {} 版（共 {} 版）",
        safe_display(&origin.recorded_at),
        origin.version,
        origin.versions,
    )
}

fn render_edit(data: &Value) -> Option<String> {
    let result: NoteEditResult = serde_json::from_value(data.clone()).ok()?;
    let status = if result.unchanged {
        "正文无变化"
    } else {
        "已保存新版本"
    };
    let mut text = format!(
        "笔记 {}：{status}。\n  当前版本 {}\n  文档 {}\n  SHA-256 {}\n",
        safe_display(&result.note_id),
        safe_display(&result.current_version_id),
        safe_display(&result.document_id),
        safe_display(&result.content_sha256)
    );
    if let Some(origin) = &result.origin {
        let _ = writeln!(text, "  {}", origin_line(origin));
    }
    if let Some(parse) = result.parse {
        text.push_str(&super::parse_summary(&parse));
    }
    Some(text)
}

pub(super) fn version_state(state: NoteVersionState) -> &'static str {
    match state {
        NoteVersionState::Current => "当前",
        NoteVersionState::Superseded => "已被替代",
    }
}

fn render_version(out: &mut String, version: &NoteVersionInfo) {
    let _ = writeln!(
        out,
        "版本 {}（{}）\n  文档 {}\n  SHA-256 {}\n  创建 HLC {}:{}",
        safe_display(&version.version_id),
        version_state(version.state),
        safe_display(&version.document_id),
        safe_display(&version.content_sha256),
        version.created_hlc.wall_ms,
        version.created_hlc.counter,
    );
}

fn render_history(data: &Value) -> Option<String> {
    let result: NoteHistory = serde_json::from_value(data.clone()).ok()?;
    let mut out = format!(
        "项目 {}　笔记 {}\n",
        safe_display(&result.project_id),
        safe_display(&result.note_id),
    );
    for version in &result.versions {
        render_version(&mut out, version);
    }
    if let Some(cursor) = result.next_cursor {
        let _ = writeln!(out, "下一页游标（--cursor）：{}", safe_display(&cursor));
    }
    Some(out)
}

fn render_show(data: &Value) -> Option<String> {
    let result: NoteVersion = serde_json::from_value(data.clone()).ok()?;
    let mut out = format!(
        "项目 {}　笔记 {}\n",
        safe_display(&result.project_id),
        safe_display(&result.version.note_id),
    );
    render_version(&mut out, &result.version);
    let window = &result.window;
    let _ = writeln!(
        out,
        "原文：字节 {}..{}（共 {} 字节）",
        window.offset, window.end, window.total_bytes,
    );
    for line in safe_display_content(&window.text).split_terminator('\n') {
        let _ = writeln!(out, "  {line}");
    }
    if let Some(offset) = window.next_offset {
        let _ = writeln!(
            out,
            "续读：--version {} --offset {offset}",
            safe_display(&result.version.version_id),
        );
    }
    Some(out)
}
