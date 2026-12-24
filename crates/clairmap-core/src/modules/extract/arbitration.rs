//! 对已提交的当前候选重算仲裁，不读取人工决定的存储，不修改提及。

#![allow(dead_code, reason = "9b 的内部读接缝，本步不提前接图谱")]

use std::collections::{BTreeMap, HashMap};

use clairmap_contracts::ontology::{EntityType, IdScheme, MentionPart, RelationType};
use clairmap_rules::engine::arbitration::{
    self, Candidate, Dependency, DocumentInput, Evidence, Flags, Hints, Identity, Location,
    ManualSelections, OverlapFamily, SiblingBinding, SupportKey,
};
use clairmap_rules::engine::support;

use super::{projection::parts, store};
use crate::infra::db::{Query, SqlError, parse_enum};
use crate::infra::ids::HmacIds;
use crate::infra::jobs::{self, JobKind, TaskState};
use crate::modules::parse;

/// 一份资料发布进图谱最多这么多内容块（表格一格算一块）。放不下的提示与拆表的行数也从这里算。
pub(crate) const MAX_BLOCKS: u64 = 20_000;
/// 一份资料发布进图谱最多这么多提及，图谱、实体与提示都用这一个数。
pub(crate) const MAX_MENTIONS: u32 = 20_000;
const MAX_BLOCK_BYTES: usize = 16 * 1024 * 1024;

/// 当前有多少条提及，与仲裁读的是同一批。
pub(crate) fn mention_count(view: &Query<'_>, document: &str) -> Result<u64, SqlError> {
    view.query_i64(
        "SELECT count(*) FROM ext_mention WHERE document_id=?1 AND deleted=0",
        &[document.into()],
    )
    .map(i64::unsigned_abs)
}

/// 找含有常见值的资料：同类型的同一个值在全项目出现超过 `limit` 处。各份资料共用一个，同一个值只数一次。
pub(crate) struct FrequentValues {
    limit: u32,
    seen: std::collections::HashMap<(String, String), bool>,
}

impl FrequentValues {
    pub(crate) fn new(limit: u32) -> Self {
        Self {
            limit,
            seen: Default::default(),
        }
    }

    pub(crate) fn any_in(&mut self, view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
        let values = view.query_all(
            "SELECT DISTINCT entity_type,normalized FROM ext_mention \
             WHERE document_id=?1 AND deleted=0 AND normalized IS NOT NULL",
            &[document.into()],
            |row| Ok((row.get_text(0)?, row.get_text(1)?)),
        )?;
        for value in values {
            if let Some(&frequent) = self.seen.get(&value) {
                if frequent {
                    return Ok(true);
                }
                continue;
            }
            let count = view.query_i64(
                "SELECT count(*) FROM (SELECT 1 FROM ext_mention \
                 WHERE entity_type=?1 AND normalized=?2 AND deleted=0 LIMIT ?3)",
                &[
                    value.0.as_str().into(),
                    value.1.as_str().into(),
                    (i64::from(self.limit) + 1).into(),
                ],
            )?;
            let frequent = count > i64::from(self.limit);
            self.seen.insert(value, frequent);
            if frequent {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// 已提交且与当前代次对应的派生结论；不是一份新的事实表。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArbitrationSnapshot {
    pub(crate) revision: u32,
    pub(crate) ruleset: [u8; 32],
    pub(crate) parse_generation: u32,
    pub(crate) winners: Vec<String>,
    pub(crate) relations: Vec<(RelationType, String, String)>,
    pub(crate) pending: usize,
    pub(crate) diagnostics: arbitration::Diagnostics,
}

/// 从一个快照同时重验提及与 IR；尚未发布、错代、截断或超预算没有完整结论。
/// 调用方传入本文件的已验证人工选择；清除或不存在时传空映射。
pub(crate) fn arbitrate_document(
    view: &Query<'_>,
    document: &str,
    ids: &HmacIds,
    manual: &ManualSelections<'_>,
) -> Result<Option<ArbitrationSnapshot>, SqlError> {
    let Some(state) = store::state_of(view, document)?.filter(|s| !s.truncated) else {
        return Ok(None);
    };
    if !jobs::latest_task_of(view, JobKind::Extract, document)?
        .is_some_and(|task| task.state == TaskState::Done && task.task_id == state.task_id)
    {
        return Ok(None);
    }
    let Some(head) = parse::current_ir(view, document)?
        .filter(|head| head.generation == state.parse_generation && head.blocks <= MAX_BLOCKS)
    else {
        return Ok(None);
    };
    let rows = store::active_for_document(view, document, MAX_MENTIONS + 1)?;
    if rows.len() > MAX_MENTIONS as usize {
        return Ok(None);
    }
    let mut texts = BTreeMap::new();
    let mut after = None;
    let mut bytes = 0;
    loop {
        let page = parse::ir_blocks_after(view, document, head.generation, after, 16)?;
        if page.is_empty() {
            break;
        }
        for block in page {
            bytes += block.text.len();
            if bytes > MAX_BLOCK_BYTES {
                return Ok(None);
            }
            texts.insert(block.block_id, block.text);
            after = Some(block.seq);
        }
    }
    if texts.len() as u64 != head.blocks {
        return Ok(None);
    }
    let blocks = texts
        .iter()
        .map(|(id, text)| (id.as_str(), text.len() as u32))
        .collect();
    let generation = u64::from(head.generation);
    let fingerprint =
        decode_fingerprint(&state.ruleset_fp).ok_or_else(|| SqlError::row_shape(0))?;
    let attributes: Vec<Vec<clairmap_contracts::ontology::AttributePair>> = rows
        .iter()
        .map(|row| serde_json::from_str(&row.attributes).map_err(|_| SqlError::row_shape(15)))
        .collect::<Result<_, _>>()?;
    let parts = rows.iter().map(parts).collect::<Result<Vec<_>, _>>()?;
    let types: Vec<EntityType> = rows
        .iter()
        .map(|row| parse_enum(&row.entity_type).ok_or_else(|| SqlError::row_shape(6)))
        .collect::<Result<_, _>>()?;
    let tokens: Vec<Option<String>> = rows
        .iter()
        .zip(&types)
        .map(|(row, ty)| {
            row.canon_v
                .zip(row.normalized.as_deref())
                .and_then(|(v, value)| ids.entity_id(*ty, v, value).ok())
        })
        .collect();
    let loc_ok = |block: &str, start: u32, end: u32| {
        texts
            .get(block)
            .is_some_and(|text| start < end && text.get(start as usize..end as usize).is_some())
    };
    let key = |index: usize| SupportKey {
        mention_id: &rows[index].id,
        source: &rows[index].extractor_id,
    };
    let by_id: HashMap<_, _> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| (r.id.as_str(), i))
        .collect();
    let revisions = super::commit::revisions(view, document)?;
    let mut candidates = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let ty = types[index];
        let start = u32::try_from(row.span_start).unwrap_or(u32::MAX);
        let end = u32::try_from(row.span_end).unwrap_or(u32::MAX);
        let covered = super::commit::mention_current(
            &row.extractor_id,
            &attributes[index],
            &revisions,
            head.generation,
        ) && loc_ok(&row.block_id, start, end)
            && parts[index]
                .iter()
                .all(|MentionPart { block_id, span }| loc_ok(block_id, span.start, span.end));
        let identity = match (ty.id_scheme(), tokens[index].as_deref()) {
            (IdScheme::Deterministic, Some(token)) => Identity::Deterministic(token),
            (IdScheme::Random, _) => Identity::Unanchored,
            _ => Identity::Unsupported,
        };
        let mut candidate = Candidate::new(
            key(index),
            Evidence {
                document_id: document,
                ir_revision: generation,
                location: Location {
                    block_id: &row.block_id,
                    start,
                    end,
                },
                parts: &parts[index],
            },
            ty,
            identity,
            row.confidence as f32,
        );
        let hint = support::read(&attributes[index]);
        let attr = |name| {
            attributes[index]
                .iter()
                .find(|a| a.name == name)
                .map(|a| a.value.as_str())
        };
        let ambiguous = hint.is_some_and(|h| h.ambiguous)
            || (hint.is_none() && (row.parent_id.is_some() || attr("bind_group").is_some()));
        candidate.flags = Flags {
            retired: row.deleted,
            partial: row.partial,
            unbound: row.unbound,
            example: row.example,
            unsupported: !covered || hint.is_some_and(|h| h.unsupported),
            ambiguous,
            low_entropy: hint.is_some_and(|h| h.low_entropy),
            worker_pending: attr("canon_pending") == Some("worker"),
        };
        let family = match ty {
            EntityType::MobileDeviceId | EntityType::BankCard => {
                Some(OverlapFamily::MobileIdOrBankCard)
            }
            EntityType::Credential | EntityType::PasswordHash => {
                Some(OverlapFamily::SecretOrPasswordHash)
            }
            EntityType::FilePath | EntityType::WebPath => Some(OverlapFamily::FileOrWebPath),
            _ => None,
        };
        candidate.hints = Hints {
            structure: hint.is_some_and(|h| h.structure),
            context: hint.is_some_and(|h| h.context),
            exclusive_family: family,
            // 同主区间、同完整证据须另由仲裁核验。
            wechat_phone: hint
                .filter(|h| h.wechat_phone)
                .map(|_| row.block_id.as_str()),
        };
        candidate.sibling_binding = if hint.is_some() && !ambiguous {
            attr("bind_group")
                .zip(attr("bind_role"))
                .map(|(group, role)| SiblingBinding { group, role })
        } else {
            None
        };
        if let Some(parent) = row.parent_id.as_deref() {
            if let Some((parent, relation)) = by_id
                .get(parent)
                .zip(attr("nested_rel").and_then(parse_enum))
            {
                candidate.dependency = if candidate.sibling_binding.is_some()
                    && rows[*parent].block_id != row.block_id
                {
                    Dependency::Sibling {
                        parent: key(*parent),
                        relation,
                    }
                } else {
                    Dependency::Nested {
                        parent: key(*parent),
                        relation,
                    }
                };
            } else {
                candidate.flags.ambiguous = true;
            }
        }
        candidates.push(candidate);
    }
    let outcome = arbitration::arbitrate(
        DocumentInput {
            document_id: document,
            ir_revision: generation,
            blocks: &blocks,
            ruleset_fingerprint: fingerprint,
            max_supports: MAX_MENTIONS as usize,
            preview_types: &[],
        },
        &candidates,
        manual,
    )
    .map_err(|_| SqlError::row_shape(0))?;
    Ok(Some(ArbitrationSnapshot {
        revision: outcome.revision,
        ruleset: outcome.ruleset_fingerprint,
        parse_generation: head.generation,
        winners: outcome
            .winners
            .into_iter()
            .map(|winner| winner.representative.key.mention_id.to_owned())
            .collect(),
        relations: outcome
            .relations
            .into_iter()
            .map(|edge| {
                (
                    edge.relation,
                    edge.from.mention_id.to_owned(),
                    edge.to.mention_id.to_owned(),
                )
            })
            .collect(),
        pending: outcome
            .selections
            .values()
            .filter(|state| matches!(state, arbitration::SelectionState::Pending))
            .count(),
        diagnostics: outcome.diagnostics,
    }))
}

fn decode_fingerprint(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 {
        return None;
    }
    let mut result = [0; 32];
    for (slot, pair) in result.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
        let pair = std::str::from_utf8(pair).ok()?;
        *slot = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(result)
}
