//! 独立的放宽候选列表；资料值按普通文本安全呈现。

use std::fmt::Write;

use clairmap_contracts::extract_cmd::{
    ConfidenceBand, ConfidenceEvidence, ConfidenceSignal, RelaxedList, RelaxedView,
};
use clairmap_core::text::safe_display;

/// 常规保留三位小数，跨档时增加至能保留原档位的最少位数。
pub(super) fn score_text(score: f32) -> String {
    let band = ConfidenceBand::of(score);
    for precision in 3..=9 {
        let text = format!("{score:.precision$}");
        if text
            .parse()
            .is_ok_and(|shown| ConfidenceBand::of(shown) == band)
        {
            return text;
        }
    }
    score.to_string()
}

#[cfg(test)]
#[test]
fn ext_012_confidence_display_respects_band_boundaries() {
    assert_eq!(score_text(0.7991), "0.799");
    assert_eq!(score_text(0.7999), "0.7999");
    assert_eq!(score_text(0.4999), "0.4999");
    assert_eq!(score_text(0.80), "0.800");
    let below = f32::from_bits(0.80_f32.to_bits() - 1);
    assert_eq!(
        ConfidenceBand::of(score_text(below).parse().unwrap()),
        ConfidenceBand::Medium
    );
}

pub(super) fn write_confidence(out: &mut String, evidence: Option<&ConfidenceEvidence>) {
    let Some(evidence) = evidence else {
        return;
    };
    use ConfidenceSignal as S;
    let band = match evidence.band {
        ConfidenceBand::High => "高",
        ConfidenceBand::Medium => "中",
        ConfidenceBand::Low => "低",
    };
    let _ = writeln!(
        out,
        "  置信度档位：{band}，基础分 {}",
        score_text(evidence.prior)
    );
    for contribution in &evidence.contributions {
        let label = match contribution.signal {
            S::LabelExact => "精确标签",
            S::LabelAlias => "标签别名",
            S::LabelFuzzy => "模糊标签",
            S::Model => "模型判断",
            S::ValueShape => "值形态",
            S::ColumnConsistency => "列一致性",
            S::RecordRole => "同记录互补角色",
            S::SheetContext => "工作表线索",
            S::Hidden => "隐藏状态",
            S::DocumentClassification => "资料分类",
            S::IndependentExactMatch => "跨资料佐证",
            S::ValidatorPassed => "校验通过",
            S::ValidatorNotConfigured => "规则未配置校验器",
            S::ValidatorSkipped => "未运行校验器",
            S::RuleContext => "规则上下文",
            S::OcrConfidence => "OCR 置信度",
            S::StoredScore => "已保存的置信度",
            S::RecordStructure => "同一结构记录",
            S::LegacySiblingBinding => "同级键绑定",
            S::UniqueRecordRoles => "记录角色唯一",
            S::ColumnModel => "同格模型列支持",
        };
        if contribution.delta == 0.0 {
            let _ = writeln!(out, "    {label}");
        } else {
            let _ = writeln!(out, "    {label} {:+.2}", contribution.delta);
        }
    }
    if evidence.example_capped {
        out.push_str("    示例封顶 0.30\n");
    }
}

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
