//! D173 评分。提及已通过规则的校验和降噪，证据只改变置信度。

use clairmap_contracts::extract_cmd::{
    ConfidenceBand, ConfidenceContribution, ConfidenceEvidence, ConfidenceSignal as Signal,
};
use clairmap_contracts::ontology::AttributePair;

use super::util::shannon_entropy;

pub(super) const ATTRIBUTE: &str = "_clairmap_confidence_v1";
const VERSION: u32 = 1;
pub const MODEL_CONFIDENCE_VERSION: u32 = 2;
const MODEL_COLUMN_CONFIDENCE_VERSION: u32 = 4;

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

pub fn is_fused(attributes: &[AttributePair]) -> bool {
    read(attributes).is_some_and(|evidence| {
        evidence.contributions.iter().any(|c| {
            matches!(
                c.signal,
                Signal::LabelExact | Signal::LabelAlias | Signal::LabelFuzzy
            )
        })
    })
}

/// 旧提及只保存最终分数。读取时据实标明历史分数，避免推测旧规则的校验结果。
pub fn explain(attributes: &[AttributePair], score: f32) -> ConfidenceEvidence {
    let mut evidence = read(attributes).unwrap_or_else(|| ConfidenceEvidence {
        version: VERSION,
        prior: score,
        band: ConfidenceBand::of(score),
        contributions: vec![ConfidenceContribution {
            signal: Signal::StoredScore,
            delta: 0.0,
        }],
        example_capped: false,
    });
    evidence.band = ConfidenceBand::of(score);
    evidence
}

fn log_odds(p: f32) -> f32 {
    let p = p.clamp(0.000_001, 0.999_999);
    (p / (1.0 - p)).ln()
}

fn write(attributes: &mut Vec<AttributePair>, evidence: &ConfidenceEvidence) {
    if let Ok(value) = serde_json::to_string(evidence) {
        attributes.retain(|a| !is_internal(&a.name));
        attributes.push(AttributePair {
            name: ATTRIBUTE.into(),
            value,
        });
    }
}

/// 记录规则已经做过的计算，分数仍由原有路径决定。
pub(super) fn plain(
    rule: Option<&super::rule::CompiledRule>,
    checked: bool,
    adjusted: f32,
    score: f32,
    attributes: &mut Vec<AttributePair>,
) {
    let mut contributions = Vec::new();
    let prior = if let Some(rule) = rule {
        let base = rule.base_confidence();
        let signal = if rule.validators.is_empty() && rule.min_entropy.is_none() {
            Signal::ValidatorNotConfigured
        } else if checked {
            Signal::ValidatorPassed
        } else {
            Signal::ValidatorSkipped
        };
        contributions.push(ConfidenceContribution {
            signal,
            delta: log_odds(base) - log_odds(rule.confidence),
        });
        if adjusted != base {
            contributions.push(ConfidenceContribution {
                signal: Signal::RuleContext,
                delta: log_odds(adjusted) - log_odds(base),
            });
        }
        rule.confidence
    } else {
        adjusted
    };
    write(
        attributes,
        &ConfidenceEvidence {
            version: VERSION,
            prior,
            band: ConfidenceBand::of(score),
            contributions,
            example_capped: score < adjusted,
        },
    );
}

pub(super) fn after_ocr(attributes: &mut Vec<AttributePair>, before: f32, after: f32) {
    let mut evidence = explain(attributes, after);
    if before != after {
        evidence.contributions.push(ConfidenceContribution {
            signal: Signal::OcrConfidence,
            delta: log_odds(after) - log_odds(before),
        });
    }
    write(attributes, &evidence);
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
        fuse(prior, contributions, cap, VERSION, attributes)
    }
}

fn fuse(
    prior: f32,
    contributions: Vec<ConfidenceContribution>,
    cap: Option<f32>,
    version: u32,
    attributes: &mut Vec<AttributePair>,
) -> f32 {
    let score = log_odds_score(prior, contributions.iter().map(|c| c.delta).sum());
    let capped = cap.map_or(score, |cap| score.min(cap));
    write(
        attributes,
        &ConfidenceEvidence {
            version,
            prior,
            band: ConfidenceBand::of(capped),
            contributions,
            example_capped: capped < score,
        },
    );
    capped
}

pub fn log_odds_score(prior: f32, delta: f32) -> f32 {
    1.0 / (1.0 + (-(log_odds(prior) + delta)).exp())
}

/// 有界、可重跑的列证据，由核心从当前解析代次取值。
#[derive(Default, Clone, Copy)]
pub struct ModelColumnSignals {
    pub consistency: Option<f32>,
    pub paired: bool,
    pub sheet: bool,
    pub hidden: bool,
    pub classified: bool,
    pub exact_elsewhere: bool,
}

fn model_shape(kind: clairmap_contracts::ontology::EntityType, value: &str) -> Shape {
    use clairmap_contracts::ontology::EntityType as E;
    match kind {
        E::Account => Shape::account(value),
        E::Credential => Shape::password(value),
        E::Person => Shape::person(value),
        E::BusinessSystem => Shape::system(value),
        _ => Shape::Unknown,
    }
}

pub fn model_shape_fits(kind: clairmap_contracts::ontology::EntityType, value: &str) -> bool {
    model_shape(kind, value) == Shape::Fits
}

pub fn model_column(
    kind: clairmap_contracts::ontology::EntityType,
    value: &str,
    signals: ModelColumnSignals,
    example: bool,
    attributes: &mut Vec<AttributePair>,
) -> f32 {
    let shape = match model_shape(kind, value) {
        Shape::Fits => 0.90,
        Shape::Mismatch => -1.35,
        Shape::StrongMismatch => -2.80,
        Shape::Unknown => 0.0,
    };
    let consistency = signals.consistency.map_or(0.0, |ratio| {
        if ratio >= 0.8 {
            0.35
        } else if ratio <= 0.4 {
            -0.65
        } else {
            0.0
        }
    });
    let corroborated = shape > 0.0;
    let mut contributions: Vec<_> = [
        (Signal::Model, 0.75),
        (Signal::ValueShape, shape),
        (Signal::ColumnConsistency, consistency),
        (
            Signal::RecordRole,
            if corroborated && signals.paired {
                0.65
            } else {
                0.0
            },
        ),
        (Signal::SheetContext, if signals.sheet { 0.18 } else { 0.0 }),
        (Signal::Hidden, if signals.hidden { 0.12 } else { 0.0 }),
        (
            Signal::DocumentClassification,
            if signals.classified { 0.10 } else { 0.0 },
        ),
        (
            Signal::IndependentExactMatch,
            if signals.exact_elsewhere { 0.45 } else { 0.0 },
        ),
    ]
    .into_iter()
    .filter(|(_, delta)| *delta != 0.0)
    .map(|(signal, delta)| ConfidenceContribution { signal, delta })
    .collect();
    // 准入检查已完成。通过校验只做说明，与值形态信号不重复加权。
    contributions.push(ConfidenceContribution {
        signal: Signal::ValidatorPassed,
        delta: 0.0,
    });
    fuse(
        0.35,
        contributions,
        example.then_some(0.30),
        MODEL_COLUMN_CONFIDENCE_VERSION,
        attributes,
    )
}

/// 宽窗口候选的严格校验已完成。只对规则结果加一次模型判断，重跑不沿用上一轮分量。
pub fn context_judgement(
    base: f32,
    verdict: Option<bool>,
    example: bool,
    attributes: &mut Vec<AttributePair>,
) -> f32 {
    let prior = base.min(0.25);
    let contributions = verdict
        .into_iter()
        .map(|accepted| ConfidenceContribution {
            signal: Signal::Model,
            delta: if accepted { 2.0 } else { -1.5 },
        })
        .collect();
    fuse(
        prior,
        contributions,
        example.then_some(0.30),
        MODEL_CONFIDENCE_VERSION,
        attributes,
    )
}

/// 同格同型的列支持写在已有规则提及上。已有确定性标签时只记录支持，不叠加同一列线索。
pub fn column_corroboration(
    base: f32,
    supported: bool,
    attributes: &mut Vec<AttributePair>,
) -> f32 {
    let mut evidence = explain(attributes, base);
    evidence
        .contributions
        .retain(|c| c.signal != Signal::ColumnModel);
    let delta = if supported && !is_fused(attributes) {
        0.40
    } else {
        0.0
    };
    if supported {
        evidence.contributions.push(ConfidenceContribution {
            signal: Signal::ColumnModel,
            delta,
        });
    }
    let score = if delta == 0.0 {
        base
    } else {
        log_odds_score(base, delta)
    };
    evidence.version = 3;
    evidence.band = ConfidenceBand::of(score);
    write(attributes, &evidence);
    score
}

/// 严格命中的模型复核。保留规则先验和原有贡献，重复判断替换上一轮分量。
pub fn strict_judgement(
    score: f32,
    verdict: Option<bool>,
    attributes: &mut Vec<AttributePair>,
) -> f32 {
    let mut evidence = explain(attributes, score);
    let mut base = score;
    if evidence.version == 3
        && let Some(previous) = evidence
            .contributions
            .iter()
            .find(|c| c.signal == Signal::Model)
    {
        base = log_odds_score(score, -previous.delta);
    }
    evidence.contributions.retain(|c| c.signal != Signal::Model);
    let delta = match verdict {
        Some(true) => 0.55,
        Some(false) => -0.55,
        None => 0.0,
    };
    if verdict.is_some() {
        evidence.contributions.push(ConfidenceContribution {
            signal: Signal::Model,
            delta,
        });
    }
    let next = if verdict.is_some() {
        log_odds_score(base, delta)
    } else {
        base
    };
    evidence.version = 3;
    evidence.band = ConfidenceBand::of(next);
    write(attributes, &evidence);
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use clairmap_contracts::ontology::EntityType as E;

    #[test]
    fn ext_012_model_column_signals_are_bounded_and_counted_once() {
        let mut attrs = Vec::new();
        let value = "Fiction#92";
        let fit = model_column(
            E::Credential,
            value,
            ModelColumnSignals::default(),
            false,
            &mut attrs,
        );
        let strong = ModelColumnSignals {
            consistency: Some(1.0),
            paired: true,
            sheet: true,
            hidden: true,
            classified: true,
            exact_elsewhere: true,
        };
        let high = model_column(E::Credential, value, strong, false, &mut attrs);
        let evidence = read(&attrs).unwrap();
        assert_eq!(evidence.band, ConfidenceBand::High);
        assert!(high > fit && high < 1.0);
        for signal in [
            Signal::Model,
            Signal::ColumnConsistency,
            Signal::RecordRole,
            Signal::SheetContext,
            Signal::Hidden,
            Signal::DocumentClassification,
            Signal::IndependentExactMatch,
        ] {
            assert_eq!(
                evidence
                    .contributions
                    .iter()
                    .filter(|c| c.signal == signal && c.delta > 0.0)
                    .count(),
                1
            );
        }
        let repeated = model_column(E::Credential, value, strong, false, &mut attrs);
        assert_eq!(high, repeated);
        assert_eq!(attrs.len(), 1);
        assert_eq!(
            model_column(E::Credential, value, strong, true, &mut attrs),
            0.30
        );
        assert!(read(&attrs).unwrap().example_capped);
        let low = model_column(E::Credential, "交换机", strong, false, &mut attrs);
        assert!((0.0..0.50).contains(&low));
        let evidence = read(&attrs).unwrap();
        assert!(
            evidence
                .contributions
                .iter()
                .any(|c| c.signal == Signal::ValueShape && c.delta < 0.0)
        );
        assert!(
            evidence
                .contributions
                .iter()
                .all(|c| c.signal != Signal::RecordRole)
        );
        assert!(
            model_column(
                E::Credential,
                value,
                ModelColumnSignals {
                    consistency: Some(0.0),
                    ..Default::default()
                },
                false,
                &mut attrs
            ) < fit
        );
    }

    #[test]
    fn ext_012_strict_model_judgement_replaces_its_contribution() {
        let mut attrs = Vec::new();
        let up = strict_judgement(0.72, Some(true), &mut attrs);
        assert!(up > 0.80);
        assert!((strict_judgement(up, Some(true), &mut attrs) - up).abs() < 0.0001);
        let down = strict_judgement(up, Some(false), &mut attrs);
        assert!(down < 0.72);
        assert!((strict_judgement(down, None, &mut attrs) - 0.72).abs() < 0.0001);
    }

    #[test]
    fn ext_012_context_verdicts_change_band_without_accumulating() {
        let mut attrs = Vec::new();
        let pending = context_judgement(0.45, None, false, &mut attrs);
        let rejected = context_judgement(0.45, Some(false), false, &mut attrs);
        let accepted = context_judgement(0.45, Some(true), false, &mut attrs);
        assert!(rejected < pending && pending < 0.50 && (0.50..0.80).contains(&accepted));
        assert_eq!(
            context_judgement(0.45, Some(true), false, &mut attrs),
            accepted
        );
        assert_eq!(read(&attrs).unwrap().contributions.len(), 1);
        assert_eq!(context_judgement(0.45, Some(true), true, &mut attrs), 0.30);
        for (prior, delta) in [(0.0, -2.8), (1.0, 2.0)] {
            let score = log_odds_score(prior, delta);
            assert!(score.is_finite() && (0.0..=1.0).contains(&score));
        }
    }
}
