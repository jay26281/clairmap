//! 规则显示的版本化结果（D153）；明文分支沿用原有排版。

use clairmap_contracts::rule_cmd::{
    RuleShowDisplayV1, RuleShowOutput, RuleTestDisplayV1, RuleTestOutput,
};
use clairmap_core::text::safe_display;

use super::{Renderer, matcher_kind_label, pack_origin_label, signed_label};

pub(super) const RENDERERS: &[(&str, Renderer)] = &[
    ("rule.show", |data| {
        let result = serde_json::from_value(data.clone()).ok()?;
        Some(match result {
            RuleShowOutput::Projected(detail) => projected_show(&detail),
            RuleShowOutput::Plain(detail) => super::rule_show(&detail),
        })
    }),
    ("rule.test", |data| {
        let result = serde_json::from_value(data.clone()).ok()?;
        Some(match result {
            RuleTestOutput::Projected(result) => projected_test(&result),
            RuleTestOutput::Plain(result) => super::rule_test(&result),
        })
    }),
];

fn projected_show(detail: &RuleShowDisplayV1) -> String {
    let pack = &detail.pack;
    let mut out = format!(
        "规则包 {}（{}，{}；规则 {} 条，{}）\n",
        safe_display(&pack.id),
        pack_origin_label(pack.origin),
        signed_label(pack.signed, pack.origin),
        pack.rules,
        if pack.invalid {
            "加载失败（已跳过）"
        } else if pack.enabled {
            "启用"
        } else {
            "停用"
        }
    );
    if let Some(rule) = &detail.rule {
        out.push_str(&format!(
            "  规则 {}/{}；产出：{}；匹配器：{}\n",
            safe_display(&pack.id),
            safe_display(&rule.id),
            rule.produces.map_or("—", |kind| kind.name_zh()),
            matcher_kind_label(rule.matcher),
        ));
    }
    out.push_str("（遮挡模式：仅显示结构化元数据，省略作者文本和样例）\n");
    out
}

fn projected_test(result: &RuleTestDisplayV1) -> String {
    if result.hits.is_empty() {
        return "（遮挡模式）\n没有命中。\n".to_owned();
    }
    let mut out = if result.coverage_incomplete {
        "（遮挡模式：目标规则不能验证完整覆盖，已隐藏所有命中值及原文区间）\n".to_owned()
    } else {
        "（遮挡模式）\n".to_owned()
    };
    out.push_str(&format!("命中 {} 条：\n", result.hits.len()));
    for hit in &result.hits {
        let block = hit
            .block_id
            .as_ref()
            .map_or_else(String::new, |id| format!("块 {} · ", safe_display(id)));
        out.push_str(&format!(
            "  {}  {}  {}  {}置信度 {}\n",
            safe_display(&hit.rule),
            hit.entity_type.map_or("标签命中", |kind| kind.name_zh()),
            safe_display(&hit.raw),
            block,
            super::extract::score_text(hit.confidence),
        ));
        if let Some(normalized) = &hit.normalized
            && normalized != &hit.raw
        {
            out.push_str(&format!("    规范值：{}\n", safe_display(normalized)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn sec_012_rule_projection_renders_without_source_coordinates() {
        let render = RENDERERS[1].1;
        let data = json!({
            "projection": "rule_test_display_v1",
            "hits": [{
                "rule": "example.custom/fixture",
                "type": "url",
                "raw": "******",
                "block_id": "block\u{1b}",
                "confidence": 0.5
            }],
            "masked": true,
            "coverage_incomplete": true
        });
        let output = render(&data).expect("渲染投影结果");
        assert!(output.contains("不能验证完整覆盖") && output.contains("******"));
        assert!(output.contains(r"block\x1B") && !output.contains('\u{1b}'));
        assert!(!output.contains("0.."));
    }
}
