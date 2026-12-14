//! 资料分类的终端显示。

use std::fmt::Write;

use clairmap_contracts::classify::{BUILTIN_CATEGORIES, ClassList, ClassSource, Sensitivity};
use clairmap_contracts::ingest::DocumentSummary;
use clairmap_core::text::safe_display;

pub(super) const RENDERERS: &[(&str, super::Renderer)] = &[("class.list", |data| {
    let list: ClassList = serde_json::from_value(data.clone()).ok()?;
    let mut out = String::new();
    for category in list.categories {
        let _ = writeln!(
            out,
            "  {}  {}",
            safe_display(&category.id),
            safe_display(&category.name)
        );
    }
    let _ = writeln!(out, "敏感级别");
    for level in list.sensitivities {
        let code = serde_json::to_value(level.id).ok()?;
        let _ = writeln!(out, "  {}  {}", code.as_str()?, safe_display(&level.name));
    }
    Some(out)
})];

fn source(kind: ClassSource) -> &'static str {
    match kind {
        ClassSource::Human => "人工",
        ClassSource::Rule => "规则",
        ClassSource::Model => "模型",
        _ => "未知",
    }
}

pub(super) fn summary(document: &DocumentSummary) -> String {
    let mut fields = Vec::new();
    if let Some(item) = &document.category {
        let name = BUILTIN_CATEGORIES
            .iter()
            .find(|(id, _)| *id == item.value)
            .map(|(_, name)| (*name).to_owned())
            .unwrap_or_else(|| safe_display(&item.value));
        fields.push(format!("类别 {name}（{}）", source(item.source)));
    }
    if let Some(item) = &document.sensitivity {
        let level = match item.value {
            Sensitivity::Normal => "一般",
            Sensitivity::Important => "重要",
            Sensitivity::Core => "核心",
            _ => "未知",
        };
        fields.push(format!("敏感级别 {level}（{}）", source(item.source)));
    }
    if !document.tags.is_empty() {
        let tags: Vec<_> = document
            .tags
            .iter()
            .map(|item| format!("{}（{}）", safe_display(&item.value), source(item.source)))
            .collect();
        fields.push(format!("标签 {}", tags.join("、")));
    }
    fields.join("，")
}
