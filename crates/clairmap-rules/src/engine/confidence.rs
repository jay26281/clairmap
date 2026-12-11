//! D173 评分。提及已通过规则的校验和降噪，证据只改变置信度。

use clairmap_contracts::extract_cmd::{
    ConfidenceBand, ConfidenceContribution, ConfidenceEvidence, ConfidenceSignal as Signal,
};
use clairmap_contracts::ontology::AttributePair;

use super::util::shannon_entropy;

pub(super) const ATTRIBUTE: &str = "_clairmap_confidence_v1";
const VERSION: u32 = 1;

pub fn is_internal(name: &str) -> bool {
    name == ATTRIBUTE
}

pub fn read(attributes: &[AttributePair]) -> Option<ConfidenceEvidence> {
    let record = attributes.iter().find(|attr| is_internal(&attr.name))?;
    if record.value.len() > 1024 {
        return None;
    }
    serde_json::from_str(&record.value).ok()
}

/// 形态描述与校验结果独立。未知类型和无法判断的值不贡献分量。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Unknown,
    Fits,
    Mismatch,
    StrongMismatch,
}

impl Shape {
    pub(super) fn password(value: &str) -> Self {
        if value.len() > 128 || value.contains(char::is_whitespace) || value.chars().count() < 4 {
            return Self::StrongMismatch;
        }
        let lower = value.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "password"
                | "changeme"
                | "redacted"
                | "masked"
                | "xxxx"
                | "待设置"
                | "待更新"
                | "见备注"
        ) || value.starts_with("${")
            || value.starts_with("{{")
        {
            return Self::StrongMismatch;
        }
        let classes = [
            value.bytes().any(|b| b.is_ascii_lowercase()),
            value.bytes().any(|b| b.is_ascii_uppercase()),
            value.bytes().any(|b| b.is_ascii_digit()),
            value.bytes().any(|b| b.is_ascii_punctuation()),
        ];
        if classes.into_iter().filter(|present| *present).count() >= 2
            && value.len() >= 6
            && shannon_entropy(value) >= 2.0
        {
            Self::Fits
        } else {
            Self::Mismatch
        }
    }

    pub(super) fn account(value: &str) -> Self {
        if value.len() <= 64
            && value.bytes().any(|b| b.is_ascii_alphabetic())
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.@\\-".contains(&b))
            && !matches!(
                value.to_ascii_lowercase().as_str(),
                "true" | "false" | "none" | "null" | "default" | "hidden" | "unknown"
            )
        {
            Self::Fits
        } else {
            Self::StrongMismatch
        }
    }

    pub(super) fn system(value: &str) -> Self {
        let category = value.split(['(', '（']).next().unwrap_or(value).trim_end();
        if value.contains("系统")
            || ["平台", "中心", "网关", "服务", "门户", "引擎", "应用"]
                .iter()
                .any(|suffix| value.ends_with(suffix))
                && !matches!(value, "基础服务" | "应用服务" | "基础平台")
        {
            Self::Fits
        } else if category.contains("终端")
            || category.contains("自助值机")
            || (category.contains("航显") && category.contains("大屏"))
            || category
                .split_ascii_whitespace()
                .any(|word| word.eq_ignore_ascii_case("POS"))
            || matches!(category, "DNS 主" | "DNS 从" | "DNS 备")
            || [
                "交换机",
                "路由器",
                "防火墙",
                "控制器",
                "控制机",
                "服务器",
                "前置机",
                "打印机",
                "工作站",
                "备份席",
                "专用席",
                "设备类别",
                "基础服务",
                "应用服务",
                "基础平台",
            ]
            .iter()
            .any(|suffix| category.ends_with(suffix))
        {
            Self::StrongMismatch
        } else {
            Self::Unknown
        }
    }

    pub(super) fn person(value: &str) -> Self {
        let count = value.chars().count();
        if (2..=6).contains(&count)
            && value
                .chars()
                .all(|c| matches!(c, '\u{3400}'..='\u{9fff}' | '·'))
        {
            if [
                "部门",
                "中心",
                "公司",
                "人员",
                "管理员",
                "负责人",
                "运维组",
                "区室",
            ]
            .iter()
            .any(|suffix| value.ends_with(suffix))
            {
                Self::StrongMismatch
            } else {
                Self::Fits
            }
        } else {
            Self::Unknown
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Signals {
    pub exact: bool,
    pub shape: Shape,
    pub column: f32,
    pub paired: bool,
    pub sheet: bool,
    pub hidden: bool,
}

impl Signals {
    pub(super) fn fuse(
        self,
        prior: f32,
        shape_weighted_by_rule: bool,
        cap: Option<f32>,
        attributes: &mut Vec<AttributePair>,
    ) -> f32 {
        let label = if self.exact {
            (Signal::LabelExact, 0.70)
        } else {
            (Signal::LabelAlias, 0.45)
        };
        let shape = match self.shape {
            Shape::Fits if !shape_weighted_by_rule => 0.75,
            Shape::Fits | Shape::Unknown => 0.0,
            Shape::Mismatch => -1.35,
            Shape::StrongMismatch => -2.10,
        };
        let contributions: Vec<_> = [
            label,
            (Signal::ValueShape, shape),
            (Signal::ColumnConsistency, self.column),
            (Signal::RecordRole, if self.paired { 0.48 } else { 0.0 }),
            (Signal::SheetContext, if self.sheet { 0.18 } else { 0.0 }),
            (Signal::Hidden, if self.hidden { 0.12 } else { 0.0 }),
        ]
        .into_iter()
        .filter(|(_, delta)| *delta != 0.0)
        .map(|(signal, delta)| ConfidenceContribution { signal, delta })
        .collect();
        let p = prior.clamp(0.000_001, 0.999_999);
        let log_odds = (p / (1.0 - p)).ln() + contributions.iter().map(|c| c.delta).sum::<f32>();
        let fused = 1.0 / (1.0 + (-log_odds).exp());
        let score = cap.map_or(fused, |cap| fused.min(cap));
        let band = if score >= 0.80 {
            ConfidenceBand::High
        } else if score >= 0.50 {
            ConfidenceBand::Medium
        } else {
            ConfidenceBand::Low
        };
        let evidence = ConfidenceEvidence {
            version: VERSION,
            prior,
            band,
            contributions,
            example_capped: score < fused,
        };
        if let Ok(value) = serde_json::to_string(&evidence) {
            attributes.push(AttributePair {
                name: ATTRIBUTE.into(),
                value,
            });
        }
        score
    }
}
