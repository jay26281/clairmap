//! 写入模型提及的事务边界（D116、D154）。抽取模块拥有事实，不依赖模型队列或调用。

use std::collections::BTreeMap;

use clairmap_contracts::common::Span;
use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::{AttributePair, EntityType};
use clairmap_rules::engine::CandidateMention;
use clairmap_rules::ids::mention_id_with;

use super::{ExtractCommit, store};
use crate::infra::db::{SqlError, Tx};
use crate::infra::jobs::{self, JobKind, TaskState};
use crate::modules::{note, parse};

const EXTRACTOR: &str = "clairmap.llm";
const VERSION: &str = "1";

/// 按输入物理位置划分所有权，不用模板名、版本或模型名作分区。一个提及只有一个所有者。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModelPartition {
    Note,
    Text,
}

impl ModelPartition {
    fn name(self) -> &'static str {
        match self {
            Self::Note => "note_extract",
            Self::Text => "block_extract",
        }
    }
}

/// 固定的 12 个类型；以后新增本体类型不会隐式扩张模型的写权限（LLM-004）。
pub(crate) fn allows_model_mention(kind: EntityType) -> bool {
    matches!(
        kind,
        EntityType::NetworkZone
            | EntityType::MobileApp
            | EntityType::MiniProgram
            | EntityType::OfficialAccount
            | EntityType::Host
            | EntityType::BusinessSystem
            | EntityType::Database
            | EntityType::AdDomain
            | EntityType::Person
            | EntityType::Organization
            | EntityType::Department
            | EntityType::ReportedIssue
    )
}

/// 只接收受控的提及事实；原文在事务中从 IR 取，不接受调用方提供的规范值、提及 ID 或置信度。
pub(crate) struct SourceMention {
    pub(crate) block_seq: u32,
    pub(crate) block_id: String,
    pub(crate) span: Span,
    pub(crate) kind: EntityType,
    pub(crate) template: String,
    pub(crate) template_version: u32,
    pub(crate) model: String,
    pub(crate) tier: String,
}

pub(crate) struct SourceReplacement<'a> {
    pub(crate) document_id: &'a str,
    pub(crate) parse_generation: u32,
    pub(crate) partition: ModelPartition,
    pub(crate) mentions: &'a [SourceMention],
}

/// 在生产者结束任务的审计事务内替换一个固定分区；调用方须先核对该提交仍是该分区最新的任务版本，
/// 包括空替换。解析代次改变或已无当前 IR 时返回 `false`，不更新、不退役；无效事实让整个事务回滚。
/// 与规则共用同事务派生接缝；若当前 IR 尚无已发布的完整规则结果，首次规则发布会登记派生工作。
pub(crate) fn replace_source_mentions(
    tx: &mut Tx<'_>,
    input: SourceReplacement<'_>,
    on_commit: Option<&ExtractCommit<'_>>,
) -> Result<bool, SqlError> {
    let SourceReplacement {
        document_id,
        parse_generation,
        partition,
        mentions,
    } = input;
    let view = tx.query_view();
    if !parse::current_ir(&view, document_id)?
        .is_some_and(|head| head.generation == parse_generation)
    {
        return Ok(false);
    }
    let is_note = note::is_note_document(&view, document_id)?;
    if is_note != (partition == ModelPartition::Note) {
        return Err(SqlError::row_shape(0));
    }
    let mut ordered: Vec<_> = mentions.iter().collect();
    ordered.sort_by_key(|mention| mention.block_seq);
    let mut candidates = BTreeMap::new();
    let mut offset = 0;
    while offset < ordered.len() {
        let seq = ordered[offset].block_seq;
        let page =
            parse::ir_blocks_after(&view, document_id, parse_generation, seq.checked_sub(1), 16)?;
        for block in page {
            if offset == ordered.len() || block.seq < ordered[offset].block_seq {
                continue;
            }
            if block.seq != ordered[offset].block_seq
                || matches!(
                    block.kind,
                    BlockKind::Table { .. } | BlockKind::TableCell { .. }
                )
            {
                return Err(SqlError::row_shape(0));
            }
            while let Some(m) = ordered.get(offset).filter(|m| m.block_seq == block.seq) {
                if block.block_id != m.block_id || !allows_model_mention(m.kind) {
                    return Err(SqlError::row_shape(0));
                }
                let raw = block
                    .text
                    .get(m.span.start as usize..m.span.end as usize)
                    .filter(|value| {
                        !value.trim().is_empty() && value.len() <= store::MENTION_RAW_MAX_BYTES
                    })
                    .ok_or_else(|| SqlError::row_shape(0))?;
                let id = mention_id_with(EXTRACTOR, VERSION, &m.block_id, m.span, &[], m.kind);
                let attribute = |name: &str, value: &str| AttributePair {
                    name: name.into(),
                    value: value.into(),
                };
                candidates
                    .entry(id.clone())
                    .or_insert_with(|| CandidateMention {
                        id,
                        block_id: m.block_id.clone(),
                        span: m.span,
                        parts: Vec::new(),
                        entity_type: m.kind,
                        raw: raw.to_string(),
                        normalized: None,
                        canon_v: None,
                        rule: m.template.clone(),
                        pack_version: m.template_version.to_string(),
                        confidence: 0.4,
                        attributes: vec![
                            attribute("model", &m.model),
                            attribute("source_partition", partition.name()),
                            attribute("tier", &m.tier),
                        ],
                        example: false,
                        partial: false,
                        unbound: false,
                        parent: None,
                    });
                offset += 1;
            }
        }
        if ordered
            .get(offset)
            .is_some_and(|next| next.block_seq == seq)
        {
            return Err(SqlError::row_shape(0));
        }
    }
    let candidates: Vec<_> = candidates.into_values().collect();
    let delta = store::write_mention_partition(
        tx,
        document_id,
        EXTRACTOR,
        VERSION,
        Some(partition.name()),
        &candidates,
    )?;
    if (delta.inserted > 0 || delta.updated > 0 || delta.retired > 0)
        && let Some(commit) = on_commit
        && let Some(state) = store::state_of(&tx.query_view(), document_id)?
        && state.parse_generation == parse_generation
        && !state.truncated
        && state.dropped == 0
        && jobs::latest_task_of(&tx.query_view(), JobKind::Extract, document_id)?
            .is_some_and(|task| task.state == TaskState::Done && task.task_id == state.task_id)
    {
        commit(tx, document_id, parse_generation, &state.ruleset_fp)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ingest::test_support::{TestProject, write_tx};

    #[test]
    fn llm_004_ext_010_external_replacement_rejects_invalid_ir_and_permissions() {
        let project = TestProject::new();
        let session = &project.session;
        let doc = "doc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let seed = |tx: &mut Tx<'_>| {
            parse::seed_current_text(tx, doc, &[("paragraph", None, "林老师", None)])
        };
        write_tx(session, seed);
        let (generation, block_id) = session
            .db
            .read(|view| {
                let head = parse::current_ir(view, doc)?.expect("IR");
                let blocks = parse::ir_blocks_after(view, doc, head.generation, None, 1)?;
                Ok((head.generation, blocks[0].block_id.clone()))
            })
            .expect("读取块标识");
        let proposal = |kind, start| SourceMention {
            block_seq: 0,
            block_id: block_id.clone(),
            span: Span { start, end: 9 },
            kind,
            template: "block_extract.entities".into(),
            template_version: 1,
            model: "fake".into(),
            tier: "1A".into(),
        };
        let try_replace = |tx: &mut Tx<'_>, mentions: &[SourceMention]| {
            replace_source_mentions(
                tx,
                SourceReplacement {
                    document_id: doc,
                    parse_generation: generation,
                    partition: ModelPartition::Text,
                    mentions,
                },
                None,
            )
        };
        for invalid in [
            proposal(EntityType::Credential, 0),
            proposal(EntityType::Person, 1),
        ] {
            write_tx(session, |tx| -> Result<(), SqlError> {
                assert!(try_replace(tx, &[invalid]).is_err());
                assert!(store::active_for_document(&tx.query_view(), doc, 10)?.is_empty());
                Ok(())
            });
        }
        assert!(write_tx(session, |tx| try_replace(
            tx,
            &[proposal(EntityType::Person, 0)]
        )));
        write_tx(session, seed);
        assert!(
            !write_tx(session, |tx| try_replace(tx, &[])),
            "错代的空结果不得退役旧证据"
        );
        let active = session
            .db
            .read(|view| store::active_for_document(view, doc, 10))
            .expect("读提及");
        assert_eq!(active.len(), 1);
    }
}
