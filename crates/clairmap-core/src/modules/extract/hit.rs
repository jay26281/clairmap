//! D118：供模型选块或分组判断的有限规则事实。只读当前完整抽取，不让模型和过时代次计作规则覆盖。

use std::collections::HashMap;

use clairmap_contracts::ontology::EntityType;

use super::store;
use crate::infra::db::{Query, SqlError, parse_enum};

pub(crate) struct RuleHitSample {
    pub(crate) id: String,
    pub(crate) block_id: String,
    pub(crate) kind: EntityType,
    pub(crate) rule: String,
    /// 命中的原值（ADR-0049，D166：判断任务按原值交给本机与自托管模型）。
    pub(crate) raw: String,
    pub(crate) credential_kind: Option<String>,
    /// 原值在块文本里的 UTF-8 字节区间，用来截上下文窗口。
    pub(crate) span: (u32, u32),
}

fn is_complete(view: &Query<'_>, doc: &str, generation: u32) -> Result<bool, SqlError> {
    Ok(super::graph_read::complete_rule_input(view, doc, generation)?.is_some())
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
            let credential_kind = serde_json::from_str::<
                Vec<clairmap_contracts::ontology::AttributePair>,
            >(&hit.attributes)
            .ok()
            .and_then(|attributes| {
                attributes
                    .into_iter()
                    .find(|attribute| attribute.name == "credential_kind")
                    .map(|attribute| attribute.value)
            });
            Ok(RuleHitSample {
                id: hit.id,
                block_id: hit.block_id,
                kind: parse_enum(&hit.entity_type).ok_or_else(|| SqlError::row_shape(0))?,
                rule: hit.rule.ok_or_else(|| SqlError::row_shape(0))?,
                span: (
                    u32::try_from(hit.span_start).map_err(|_| SqlError::row_shape(0))?,
                    u32::try_from(hit.span_end).map_err(|_| SqlError::row_shape(0))?,
                ),
                raw: hit.raw,
                credential_kind,
            })
        })
        .collect()
}
