//! D118：供模型选块或分组判断的有限规则事实。只读当前完整抽取，不让模型和过时代次计作规则覆盖。

use std::collections::HashMap;

use clairmap_contracts::ontology::EntityType;

use super::store;
use crate::infra::db::{Query, SqlError, parse_enum};
use crate::infra::jobs::{self, JobKind, TaskState};

pub(crate) struct RuleHitSample {
    pub(crate) id: String,
    pub(crate) block_id: String,
    pub(crate) kind: EntityType,
    pub(crate) rule: String,
    pub(crate) shape: String,
}

fn is_complete(view: &Query<'_>, doc: &str, generation: u32) -> Result<bool, SqlError> {
    let Some(state) = store::state_of(view, doc)? else {
        return Ok(false);
    };
    Ok(state.parse_generation == generation
        && !state.truncated
        && state.dropped == 0
        && jobs::latest_task_of(view, JobKind::Extract, doc)?
            .is_some_and(|task| task.state == TaskState::Done && task.task_id == state.task_id))
}

pub(crate) fn rule_hit_counts(
    view: &Query<'_>,
    doc: &str,
    generation: u32,
) -> Result<HashMap<String, u32>, SqlError> {
    if !is_complete(view, doc, generation)? {
        return Ok(HashMap::new());
    }
    store::rule_hit_counts(view, doc)
}

pub(crate) fn rule_hit_samples(
    view: &Query<'_>,
    doc: &str,
    generation: u32,
) -> Result<Vec<RuleHitSample>, SqlError> {
    if !is_complete(view, doc, generation)? {
        return Ok(Vec::new());
    }
    store::rule_hit_rows(view, doc)?
        .into_iter()
        .map(|hit| {
            Ok(RuleHitSample {
                id: hit.id,
                block_id: hit.block_id,
                kind: parse_enum(&hit.entity_type).ok_or_else(|| SqlError::row_shape(0))?,
                rule: hit.rule.ok_or_else(|| SqlError::row_shape(0))?,
                shape: sample_shape(&hit.raw),
            })
        })
        .collect()
}

/// 只给模型粗粒度字符类别特征，不送值、上下文、原键名或资料标识符。
pub(super) fn sample_shape(raw: &str) -> String {
    let length = match raw.chars().take(81).count() {
        0..=4 => "short",
        5..=16 => "medium",
        17..=80 => "long",
        _ => "very_long",
    };
    format!(
        "length={length} letters={} digits={} spaces={} punctuation={} non_ascii={}",
        raw.chars().any(|c| c.is_ascii_alphabetic()),
        raw.chars().any(|c| c.is_ascii_digit()),
        raw.chars().any(char::is_whitespace),
        raw.chars().any(|c| c.is_ascii_punctuation()),
        !raw.is_ascii()
    )
}
