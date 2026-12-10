//! 资料生命周期事务的抽取退役接缝（D162、D163）。只按事实归属退役，不重跑生产者。

use super::commit::{self, FactChange, FactChangeHook, FactProducer};
use super::store;
use crate::infra::db::{SqlError, Tx};
use crate::modules::{ingest, parse};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "资料生命周期编排接入时选择退役范围")]
pub(crate) enum RetirementScope {
    /// 资料不再可读，没有活出处或保留版本。
    Deleted,
    /// 只保留笔记历史，不再有活出处。若同一内容仍有活出处，不调用整份退役。
    History,
    /// 文档仍可用；此解析代已被权威解析状态撤下。
    ParseGeneration(u32),
}

#[allow(dead_code, reason = "资料生命周期编排接入时消费")]
pub(crate) struct RetirementCommit<'a> {
    pub(crate) document: &'a str,
    pub(crate) scope: RetirementScope,
    pub(crate) revision: i64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RetirementCounts {
    pub(crate) mentions: u64,
    pub(crate) candidates: u64,
    pub(crate) tags: u64,
}

/// 同事务撤下指定事实并通知一次，包括没有抽取行但仍可能有下游投影的文档。
/// 编排方须先写入权威可见性或撤下解析代，并原样传播钩子错误，让整个审计事务回滚。
/// 整份退役只接受已退出活资料的文档；删除与仅存历史的区别由编排方根据事实判定。
/// 精确旧代退役不依赖旧 IR 或块 ID；缺少可验证分区版本的旧模型行不能猜测归属。
#[allow(dead_code, reason = "资料生命周期编排接入时调用")]
pub(crate) fn retire_document(
    tx: &mut Tx<'_>,
    document: &str,
    scope: RetirementScope,
    on_change: &FactChangeHook<'_>,
) -> Result<RetirementCounts, SqlError> {
    let view = tx.query_view();
    let generation = match scope {
        RetirementScope::Deleted | RetirementScope::History => {
            if ingest::search_document(&view, document)? {
                return Err(SqlError::invalid_input("不能退役仍有活来源的整份资料"));
            }
            None
        }
        RetirementScope::ParseGeneration(generation) => {
            if parse::is_current_generation(&view, document, generation)? {
                return Err(SqlError::invalid_input("不能退役仍生效的解析代次"));
            }
            Some(generation)
        }
    };
    let mut stamps = commit::revisions(&view, document)?;
    let mut counts = RetirementCounts::default();
    if let Some(generation) = generation {
        let rules = store::state_of(&view, document)?
            .is_some_and(|state| state.parse_generation == generation);
        let classification = store::classification_of(&view, document)?;
        let yara = commit::yara_generation(&view, document)?.or_else(|| {
            // 未登记标签写版本的旧库：仅成功分类（不是跳过）能证明标签归属。
            classification
                .as_ref()
                .filter(|row| row.skipped.is_none())
                .and_then(|row| row.classify_generation)
        }) == Some(generation);
        let classify =
            classification.is_some_and(|row| row.classify_generation == Some(generation));
        for (&producer, stamp) in &stamps {
            if producer != FactProducer::Rules && stamp.generation == generation {
                let (extractor, partition) = producer.owner();
                counts.mentions +=
                    store::retire_mentions(tx, document, Some(extractor), partition)?;
            }
        }
        if rules {
            counts.mentions +=
                store::retire_mentions(tx, document, Some(clairmap_rules::ENGINE_ID), None)?;
            counts.tags += store::retire_tags(tx, document, Some("rule"))?;
        }
        if yara {
            counts.tags += store::retire_tags(tx, document, Some("yara"))?;
            commit::set_yara_generation(tx, document, None)?;
        }
        store::retire_doc_state(tx, document, rules, classify)?;
    } else {
        counts.mentions = store::retire_mentions(tx, document, None, None)?;
        counts.tags = store::retire_tags(tx, document, None)?;
        store::retire_doc_state(tx, document, true, true)?;
        commit::set_yara_generation(tx, document, None)?;
    }
    counts.candidates = store::relaxed::retire(tx, document, generation)?;
    let before = stamps.len();
    stamps.retain(|_, stamp| generation.is_some_and(|g| stamp.generation != g));
    if stamps.len() != before {
        commit::store_revisions(tx, document, &stamps)?;
    }
    let revision = tx.hlc_packed();
    on_change(
        tx,
        FactChange::Retired(RetirementCommit {
            document,
            scope,
            revision,
        }),
    )?;
    Ok(counts)
}
