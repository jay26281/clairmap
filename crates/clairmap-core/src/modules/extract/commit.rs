//! 抽取事实提交与派生失效共用的事务接缝。这里只报告输入，不决定图谱是否发布。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::infra::db::{Query, SqlError, Tx, meta_get, meta_set};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FactProducer {
    Rules,
    ModelNote,
    ModelText,
    ModelHeader,
    Relaxed,
}

impl FactProducer {
    pub(super) fn of(extractor: &str, partition: Option<&str>) -> Option<Self> {
        match (extractor, partition) {
            (clairmap_rules::ENGINE_ID, _) => Some(Self::Rules),
            ("clairmap.rules.relaxed", Some("relaxed")) => Some(Self::Relaxed),
            ("clairmap.llm", Some("note_extract")) => Some(Self::ModelNote),
            ("clairmap.llm", Some("block_extract")) => Some(Self::ModelText),
            ("clairmap.llm", Some("header_map")) => Some(Self::ModelHeader),
            _ => None,
        }
    }
}

/// 缺规则基线也有事实变化。截断与存储丢弃可以同时发生，计数独立保留。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FactCoverage {
    Complete,
    Truncated,
    StorageDropped,
    MissingRuleInput,
}

pub(crate) struct FactCommit<'a> {
    pub(crate) document: &'a str,
    pub(crate) generation: u32,
    pub(crate) producer: FactProducer,
    pub(crate) coverage: FactCoverage,
    pub(crate) rule_task: Option<&'a str>,
    pub(crate) revision: i64,
    pub(crate) storage_dropped: u64,
    pub(crate) candidates_rejected: u64,
}

/// 钩子必须与提及写入同事务。禁止发送外部通知；错误须让事实与待办一起回滚。
pub(crate) type ExtractCommit<'a> =
    dyn Fn(&mut Tx<'_>, FactCommit<'_>) -> Result<(), SqlError> + Send + Sync + 'a;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProducerRevision {
    pub(crate) generation: u32,
    pub(crate) revision: i64,
    pub(crate) storage_dropped: u64,
    pub(crate) candidates_rejected: u64,
}

fn key(document: &str) -> String {
    format!("ext_fact_revisions_v1:{document}")
}

pub(super) fn revisions(
    view: &Query<'_>,
    document: &str,
) -> Result<BTreeMap<FactProducer, ProducerRevision>, SqlError> {
    let Some(text) = meta_get(view, &key(document))? else {
        return Ok(BTreeMap::new());
    };
    if text.len() > 2048 {
        return Err(SqlError::row_shape(0));
    }
    serde_json::from_str(&text).map_err(|_| SqlError::row_shape(0))
}

pub(super) fn mention_current(
    extractor: &str,
    attrs: &[clairmap_contracts::ontology::AttributePair],
    revisions: &BTreeMap<FactProducer, ProducerRevision>,
    generation: u32,
) -> bool {
    let partition = attrs
        .iter()
        .find(|attr| attr.name == "source_partition")
        .map(|attr| attr.value.as_str());
    match FactProducer::of(extractor, partition) {
        Some(FactProducer::Rules) => true,
        Some(producer) => revisions
            .get(&producer)
            .is_some_and(|row| row.generation == generation),
        None => extractor != "clairmap.llm" && extractor != "clairmap.rules.relaxed",
    }
}

pub(super) fn notify(
    tx: &mut Tx<'_>,
    document: &str,
    generation: u32,
    producer: FactProducer,
    storage_dropped: u64,
    candidates_rejected: u64,
    callback: Option<&ExtractCommit<'_>>,
) -> Result<(), SqlError> {
    let revision = tx.hlc_packed();
    let mut stamps = revisions(&tx.query_view(), document)?;
    stamps.retain(|_, old| old.generation == generation);
    if producer == FactProducer::Rules {
        // 重抽同时收回旧放宽判真，不能继承该分区的完整性状态。
        stamps.remove(&FactProducer::Relaxed);
    }
    stamps.insert(
        producer,
        ProducerRevision {
            generation,
            revision,
            storage_dropped,
            candidates_rejected,
        },
    );
    let encoded = serde_json::to_string(&stamps).map_err(|_| SqlError::row_shape(0))?;
    meta_set(tx, &key(document), &encoded)?;
    let Some(callback) = callback else {
        return Ok(());
    };
    let input = super::graph_input(&tx.query_view(), document, generation)?;
    let coverage = input.coverage();
    callback(
        tx,
        FactCommit {
            document,
            generation,
            producer,
            coverage,
            rule_task: input.rule.as_ref().map(|(task, _)| task.as_str()),
            revision,
            storage_dropped,
            candidates_rejected,
        },
    )
}
