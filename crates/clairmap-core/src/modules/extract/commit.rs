//! 抽取事实提交与派生失效共用的事务接缝。这里只报告输入，不决定图谱是否发布。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::retirement::RetirementCommit;
use crate::infra::db::{Query, SqlError, Tx, meta_get, meta_get_each, meta_set};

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

    pub(super) fn owner(self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::Rules => (clairmap_rules::ENGINE_ID, None),
            Self::ModelNote => ("clairmap.llm", Some("note_extract")),
            Self::ModelText => ("clairmap.llm", Some("block_extract")),
            Self::ModelHeader => ("clairmap.llm", Some("header_map")),
            Self::Relaxed => ("clairmap.rules.relaxed", Some("relaxed")),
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

/// 编排层的统一事务通知。退役不具备发布者证明，不能冒充一次空发布。
#[allow(dead_code, reason = "资料生命周期编排接入时消费")]
pub(crate) enum FactChange<'a> {
    Published(FactCommit<'a>),
    Retired(RetirementCommit<'a>),
}

pub(crate) type FactChangeHook<'a> =
    dyn Fn(&mut Tx<'_>, FactChange<'_>) -> Result<(), SqlError> + Send + Sync + 'a;

/// 兼容现有生产者的发布钩子，编排层可用同一个分发闭包处理发布和退役。
#[allow(dead_code, reason = "资料生命周期编排接入时消费")]
pub(crate) fn publication_hook<'a>(
    dispatch: &'a FactChangeHook<'_>,
) -> impl Fn(&mut Tx<'_>, FactCommit<'_>) -> Result<(), SqlError> + Send + Sync + 'a {
    move |tx, change| dispatch(tx, FactChange::Published(change))
}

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

pub(super) fn revisions_for(
    view: &Query<'_>,
    ids: &[String],
) -> Result<BTreeMap<String, BTreeMap<FactProducer, ProducerRevision>>, SqlError> {
    meta_get_each(view, "ext_fact_revisions_v1:", ids)?
        .into_iter()
        .map(|(id, text)| {
            if text.len() > 2048 {
                return Err(SqlError::row_shape(0));
            }
            let stamps = serde_json::from_str(&text).map_err(|_| SqlError::row_shape(0))?;
            Ok((id, stamps))
        })
        .collect()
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

/// 模型在这份资料当前这一代里跑过没有。
pub(crate) fn model_ran(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    let Some(head) = crate::modules::parse::extraction_ir(view, document)? else {
        return Ok(false);
    };
    Ok(revisions(view, document)?.iter().any(|(producer, row)| {
        *producer != FactProducer::Rules && row.generation == head.generation
    }))
}

/// 在调用方的只读快照中按图谱使用的分区规则核对解析代。
pub(crate) fn mention_current_in_generation(
    view: &Query<'_>,
    document: &str,
    extractor: &str,
    attrs: &[clairmap_contracts::ontology::AttributePair],
    generation: u32,
) -> Result<bool, SqlError> {
    Ok(mention_current(
        extractor,
        attrs,
        &revisions(view, document)?,
        generation,
    ))
}

pub(super) fn store_revisions(
    tx: &mut Tx<'_>,
    document: &str,
    stamps: &BTreeMap<FactProducer, ProducerRevision>,
) -> Result<(), SqlError> {
    let encoded = serde_json::to_string(stamps).map_err(|_| SqlError::row_shape(0))?;
    meta_set(tx, &key(document), &encoded)?;
    Ok(())
}

fn yara_key(document: &str) -> String {
    format!("ext_yara_generation_v1:{document}")
}

pub(super) fn yara_generation(view: &Query<'_>, document: &str) -> Result<Option<u32>, SqlError> {
    match meta_get(view, &yara_key(document))?.as_deref() {
        None | Some("") => Ok(None),
        Some(text) => text.parse().map(Some).map_err(|_| SqlError::row_shape(0)),
    }
}

pub(super) fn preserve_yara_generation(tx: &mut Tx<'_>, document: &str) -> Result<(), SqlError> {
    let view = tx.query_view();
    if yara_generation(&view, document)?.is_none()
        && let Some(generation) = super::store::classification_of(&view, document)?
            .filter(|row| row.skipped.is_none())
            .and_then(|row| row.classify_generation)
    {
        set_yara_generation(tx, document, Some(generation))?;
    }
    Ok(())
}

pub(super) fn set_yara_generation(
    tx: &mut Tx<'_>,
    document: &str,
    generation: Option<u32>,
) -> Result<(), SqlError> {
    let key = yara_key(document);
    // 无标签登记的旧库不平白给每份退役文档增加一个元信息键。
    if let Some(generation) = generation {
        meta_set(tx, &key, &generation.to_string())?;
    } else if meta_get(&tx.query_view(), &key)?.is_some() {
        meta_set(tx, &key, "")?;
    }
    Ok(())
}

pub(super) fn refresh_rules(
    tx: &mut Tx<'_>,
    doc: &str,
    generation: u32,
    callback: Option<&ExtractCommit<'_>>,
) -> Result<(), SqlError> {
    let mut stamps = revisions(&tx.query_view(), doc)?;
    let revision = tx.hlc_packed();
    let Some(rules) = stamps.get_mut(&FactProducer::Rules) else {
        return Ok(());
    };
    super::store::refresh_rule_revision(tx, doc, generation)?;
    rules.revision = revision;
    let (storage_dropped, candidates_rejected) = (rules.storage_dropped, rules.candidates_rejected);
    store_revisions(tx, doc, &stamps)?;
    emit(
        tx,
        doc,
        generation,
        FactProducer::Rules,
        revision,
        storage_dropped,
        candidates_rejected,
        callback,
    )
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
    // 各生产分区独立换代；另一分区发布新一代不改变尚未重跑的旧行的归属。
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
    store_revisions(tx, document, &stamps)?;
    emit(
        tx,
        document,
        generation,
        producer,
        revision,
        storage_dropped,
        candidates_rejected,
        callback,
    )
}

#[allow(clippy::too_many_arguments, reason = "发布证明的字段要与本次事务一致")]
fn emit(
    tx: &mut Tx<'_>,
    document: &str,
    generation: u32,
    producer: FactProducer,
    revision: i64,
    storage_dropped: u64,
    candidates_rejected: u64,
    callback: Option<&ExtractCommit<'_>>,
) -> Result<(), SqlError> {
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
