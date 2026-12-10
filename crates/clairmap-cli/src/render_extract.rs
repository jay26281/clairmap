//! 独立的放宽候选列表；资料值按普通文本安全呈现。

use clairmap_contracts::extract_cmd::{RelaxedList, RelaxedView};
use clairmap_core::text::safe_display;

pub(super) const RENDERERS: &[(&str, super::Renderer)] = &[("extract.relaxed-list", |value| {
    let list: RelaxedList = serde_json::from_value(value.clone()).ok()?;
    if list.items.is_empty() {
        return Some("没有符合状态的放宽候选。".into());
    }
    let mut lines = Vec::new();
    for item in list.items {
        let state = match item.state {
            RelaxedView::Uncertain => "拿不准（低置信）",
            RelaxedView::False => "判假",
        };
        lines.push(format!(
            "{}  {}{}  L{}  {}  {}",
            safe_display(&item.mention_id),
            state,
            if item.retired { "（已退役）" } else { "" },
            u8::from(item.level),
            safe_display(&item.rule),
            safe_display(&item.raw)
        ));
    }
    if let Some(cursor) = list.next_cursor {
        lines.push(format!("下一页游标：{}", safe_display(&cursor)));
    }
    Some(lines.join("\n"))
})];
