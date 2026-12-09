//! `project` 命令组此后新增的命令的文本呈现：`project stats`（ADR-0043 D136）。
//!
//! 只做排版，不增删信息。统计只有计数与项目 ID，没有来自资料的文本。

use clairmap_contracts::project::ProjectStats;

/// `project` 组的渲染表：切片 1–8 的命令登记在 `render.rs` 的旧表里，此后新增的命令登记在这里。
pub(super) const RENDERERS: &[(&str, super::Renderer)] = &[("project.stats", |data| {
    serde_json::from_value(data.clone())
        .map(|stats: ProjectStats| project_stats(&stats))
        .ok()
})];

/// 解析状态的中文名；不认识的原样给出（更新的核心可能多出状态）。
fn state_text(state: &str) -> &str {
    match state {
        "pending" => "等待解析",
        "parsed" => "已解析",
        "failed" => "失败",
        "unsupported" => "暂不支持",
        "blocked" => "等待口令",
        "held" => "已暂缓",
        "none" => "未排解析",
        other => other,
    }
}

/// 字节数写成带单位的文字（1024 进制，保留一位小数）。
fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub(super) fn project_stats(stats: &ProjectStats) -> String {
    let mut text = format!("项目 {}\n", stats.project_id);
    text.push_str(&format!(
        "文档 {} 个：文件 {}，随手记 {}；共 {}；导入批次 {} 个\n",
        stats.documents,
        stats.files,
        stats.notes,
        size_text(stats.total_size),
        stats.batches
    ));
    let parse: Vec<String> = stats
        .parse
        .iter()
        .filter(|entry| entry.count > 0)
        .map(|entry| format!("{} {}", state_text(&entry.state), entry.count))
        .collect();
    if parse.is_empty() {
        text.push_str("解析：没有文档\n");
    } else {
        text.push_str(&format!("解析：{}\n", parse.join("，")));
    }
    let attention = &stats.attention;
    let mut todo = Vec::new();
    if attention.awaiting_password > 0 {
        todo.push(format!(
            "等待口令 {}（clairmap password add）",
            attention.awaiting_password
        ));
    }
    if attention.parse_failed > 0 {
        todo.push(format!(
            "解析失败 {}（clairmap parse status --failed）",
            attention.parse_failed
        ));
    }
    if attention.held > 0 {
        todo.push(format!(
            "已暂缓 {}（clairmap parse run --resume-held）",
            attention.held
        ));
    }
    if todo.is_empty() {
        text.push_str("待处理：无\n");
    } else {
        text.push_str(&format!("待处理：{}\n", todo.join("；")));
    }
    text
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::project::{AttentionCounts, StateCount};

    use super::*;

    #[test]
    fn arc_007_project_stats_text_lists_counts_and_todo() {
        let stats = ProjectStats {
            project_id: "0192f3c1-7a2e-7b10-8c3d-5e4f60718293".to_string(),
            documents: 12,
            files: 10,
            notes: 2,
            total_size: 3 * 1024 * 1024,
            batches: 3,
            parse: vec![
                StateCount {
                    state: "parsed".to_string(),
                    count: 9,
                },
                StateCount {
                    state: "blocked".to_string(),
                    count: 1,
                },
                StateCount {
                    state: "failed".to_string(),
                    count: 0,
                },
                StateCount {
                    state: "none".to_string(),
                    count: 2,
                },
            ],
            attention: AttentionCounts {
                awaiting_password: 1,
                parse_failed: 0,
                held: 0,
            },
        };
        let text = project_stats(&stats);
        assert!(text.contains("文档 12 个：文件 10，随手记 2；共 3.0 MB；导入批次 3 个"));
        assert!(text.contains("解析：已解析 9，等待口令 1，未排解析 2"));
        assert!(!text.contains("失败 0"), "数为 0 的状态不列");
        assert!(text.contains("待处理：等待口令 1（clairmap password add）"));

        let empty = project_stats(&ProjectStats::default());
        assert!(empty.contains("解析：没有文档"));
        assert!(empty.contains("待处理：无"));
    }
}
