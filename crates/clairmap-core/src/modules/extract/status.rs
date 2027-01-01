//! 抽取状态的只读接口（ADR-0039 D99 第 1 点）：`extract status`、`doc show` 的抽取一节、`mention list`、`mention show`。
//!
//! 只读 `ext_` 表与任务表（经 `infra::jobs`）；带值的输出（[`MentionList`]、[`MentionDetail`]）不实现 `Debug`，
//! 原文与规范值是资料里的内容（LOG-004）。遮挡模式（SEC-012）：`masked` 为真时秘密类型的原文与规范值整值替换为
//! 固定的遮挡串，不透露长度；由命令层按生效的 `display.mask_secrets` 传入（项目层只能收紧）。

use clairmap_contracts::common::{Evidence, Span};
use clairmap_contracts::extract_cmd::{
    DocExtraction, ExtractStatus, FlagCounts, MentionDetail, MentionDisplayV1, MentionFlag,
    MentionList, MentionListParams, MentionProjectionVersion, MentionRow, MentionShowOutput,
    OutdatedJudgementBlock, OutdatedJudgementBlockCount, OutdatedJudgementBlocked,
    OutdatedJudgementDocument, OutdatedJudgementLeftover, OutdatedJudgementList,
    OutdatedJudgements, StaleReasons, TagCount, TypeCount,
};
use clairmap_contracts::ontology::{AttributePair, EntityType, Extractor, Mention, MentionPart};
use clairmap_contracts::parse_cmd::{ReasonCount, TaskCount};
use clairmap_contracts::pipeline::ReextractHint;

use super::projection::{SensitiveSpans, document_spans, parts};
use super::rule_summary::{self, RuleSummary};
use super::rule_version::{FingerprintUse, cached_fingerprint};
use super::ruleset::{RulesetOptions, active_ruleset_with_options};
use super::store::{self, PageQuery, StoredMention};
use crate::display;
use crate::infra::db::{Query, SqlError, enum_text, hex_lower, meta_get, parse_enum};
use crate::infra::jobs::{self, JobKind};
use crate::modules::parse;
use std::collections::HashMap;

/// “还没有抽取过任何文档”的规则集指纹：64 个 `0`（[`Ruleset::fingerprint`] 的空值）。
///
/// [`Ruleset::fingerprint`]: clairmap_rules::engine::Ruleset::fingerprint
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) const EMPTY_RULESET_FP: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

/// 遮挡模式下代替秘密类型原文与规范值的固定字符串（长度不随值变）。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) const MENTION_MASK: &str = clairmap_contracts::password_cmd::MASKED_VALUE;

/// `mention list` 一页的缺省行数与上限（参数里的 `limit` 由这里钳制）。
const PAGE_DEFAULT: u32 = 50;
const PAGE_MAX: u32 = 1_000;

/// 抽取与分类两种任务的计数（`extract status`）。
const EXTRACT_KINDS: &[JobKind] = &[JobKind::Extract, JobKind::Classify];

/// `extract status`（只读）：`view` 是项目库，`global` 是全局库（导入的包与启停）。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) fn status(view: &Query<'_>, global: &Query<'_>) -> Result<ExtractStatus, SqlError> {
    // 与用户发起的抽取同一口径：带上模型词表。
    let options = RulesetOptions {
        model_dictionary: true,
        ..RulesetOptions::default()
    };
    status_configured(view, global, options, false)
}

/// 各规则集指纹抽过的文档数。
pub(crate) fn fingerprint_counts(view: &Query<'_>) -> Result<Vec<(String, u64)>, SqlError> {
    store::fingerprint_counts(view)
}

/// 要重抽的资料按原因分开。`counts` 是各指纹抽过的份数，`current` 是用户重抽会用的指纹。
/// 没有生效的词表时只有规则变化这一种原因，返回空。
pub(crate) fn stale_reasons(
    view: &Query<'_>,
    global: &Query<'_>,
    counts: &[(String, u64)],
    current: &str,
) -> Result<Option<StaleReasons>, SqlError> {
    count_stale_reasons(view, global, counts, current, || {
        super::rule_version::rule_input_digest(global, view)?;
        rule_summary::current(global, view, RulesetOptions::default())
            .map(|summary| summary.fingerprint)
    })
}

fn count_stale_reasons(
    view: &Query<'_>,
    global: &Query<'_>,
    counts: &[(String, u64)],
    current: &str,
    plain_fingerprint: impl Fn() -> Result<String, SqlError>,
) -> Result<Option<StaleReasons>, SqlError> {
    let mut reasons = StaleReasons::default();
    if counts.iter().all(|(used, _)| used == current) || !super::has_model_dictionary(view)? {
        return Ok(None);
    }
    for (used, count) in counts.iter().filter(|(used, _)| used != current) {
        // 有证明就不必装配。旧项目没有证明时，按不带词表的选项算一次。
        let plain = super::rule_version::extraction_proof(global, view, used)?.is_some()
            || *used == plain_fingerprint()?;
        if plain {
            reasons.missing_model_terms += count;
        } else {
            reasons.rules_changed += count;
        }
    }
    Ok(Some(reasons))
}

fn assembled_fingerprint(
    view: &Query<'_>,
    global: &Query<'_>,
    options: RulesetOptions,
) -> Result<String, SqlError> {
    cached_fingerprint(global, view, FingerprintUse::Extraction(options), || {
        let active = active_ruleset_with_options(global, Some(view), options)?;
        Ok(hex_lower(&active.ruleset.fingerprint()))
    })
}

pub(crate) fn status_configured(
    view: &Query<'_>,
    global: &Query<'_>,
    options: RulesetOptions,
    archived: bool,
) -> Result<ExtractStatus, SqlError> {
    let summary = rule_summary::current(global, view, options)?;
    status_with_rules(view, global, options, archived, summary, false)
}

#[cfg(test)]
pub(crate) fn status_full_assembly(
    view: &Query<'_>,
    global: &Query<'_>,
    options: RulesetOptions,
    archived: bool,
) -> Result<ExtractStatus, SqlError> {
    let summary = RuleSummary::assemble(global, view, options)?;
    status_with_rules(view, global, options, archived, summary, true)
}

fn status_with_rules(
    view: &Query<'_>,
    global: &Query<'_>,
    options: RulesetOptions,
    archived: bool,
    summary: RuleSummary,
    compare_full: bool,
) -> Result<ExtractStatus, SqlError> {
    let RuleSummary {
        fingerprint,
        yara_rules,
    } = summary;
    let tasks = jobs::state_counts_of(view, EXTRACT_KINDS)?
        .into_iter()
        .map(|(state, count)| TaskCount {
            state: state.as_str().to_string(),
            count,
        })
        .collect();
    let failures = jobs::failure_counts_of(view, EXTRACT_KINDS)?
        .into_iter()
        .map(|(reason, count)| ReasonCount {
            reason: enum_text(&reason).unwrap_or_default(),
            count,
        })
        .collect();
    let (mentions, flags) = if cfg!(test) && compare_full {
        let mentions = type_counts(view, None)?;
        let (example, partial, unbound) = store::flag_counts(view, None)?;
        (
            mentions,
            FlagCounts {
                example,
                partial,
                unbound,
            },
        )
    } else {
        let (counts, flags) = store::project_mention_counts(view)?;
        (mention_type_counts(counts)?, flags)
    };
    let tags = store::tag_counts(view, None)?
        .into_iter()
        .map(|(tag, count)| TagCount { tag, count })
        .collect();
    let outdated_judgements = outdated_judgements(view, global, options, archived, &fingerprint)?;
    Ok(ExtractStatus {
        tasks,
        failures,
        mentions,
        flags,
        tags,
        documents_extracted: store::count_doc_states(view)?,
        documents_stale: store::count_stale_states(view, &fingerprint)?,
        stale_reasons: count_stale_reasons(
            view,
            global,
            &store::fingerprint_counts(view)?,
            &fingerprint,
            || {
                let options = RulesetOptions::default();
                // 旧证明缺失时仍核对登记行可读；装配结果按实际内容复用。
                super::rule_version::rule_input_digest(global, view)?;
                let summary = if cfg!(test) && compare_full {
                    RuleSummary::assemble(global, view, options)?
                } else {
                    rule_summary::current(global, view, options)?
                };
                Ok(summary.fingerprint)
            },
        )?,
        ruleset: fingerprint,
        canon_v: clairmap_contracts::ontology::CANON_VERSION,
        ontology_revision: clairmap_contracts::ontology::ONTOLOGY_REVISION,
        db_canon_v: meta_number(view, "canon_v")?,
        db_ontology_revision: meta_number(view, "ontology_revision")?,
        yara_rules,
        outdated_judgements,
        outdated_judgement_list: None,
    })
}

/// 整个项目现在都不能重判的原因。这时叫用户重抽，只会收回靠旧判断发布的提及，补不回来。
fn judging_unavailable(
    global: &Query<'_>,
    archived: bool,
) -> Result<Option<OutdatedJudgementBlock>, SqlError> {
    if archived {
        return Ok(Some(OutdatedJudgementBlock::ProjectArchived));
    }
    let ready = crate::modules::llm::hit_judge_ready(global)?;
    Ok((!ready).then_some(OutdatedJudgementBlock::NoModel))
}

/// 现在重判不了的资料，重抽会不会丢掉靠旧判断列出的提及、又补不回来。答不出的已经退回未判断，不会再丢；
/// 最近一次抽取失败的，出路正是再抽一次，只要现在有能重判的模型。
fn loses_on_extract(
    reason: OutdatedJudgementBlock,
    unavailable: Option<OutdatedJudgementBlock>,
) -> bool {
    match reason {
        OutdatedJudgementBlock::Unanswered => false,
        OutdatedJudgementBlock::ExtractFailed => unavailable.is_some(),
        _ => true,
    }
}

/// 旧版提示做的模型判断，只看判断缓存与抽取状态。逐份核对见 [`outdated_judgement_list`]。
fn outdated_judgements(
    view: &Query<'_>,
    global: &Query<'_>,
    options: RulesetOptions,
    archived: bool,
    fingerprint: &str,
) -> Result<Option<OutdatedJudgements>, SqlError> {
    let revision = super::rule_version::global_rule_revision(global)?;
    let unavailable = judging_unavailable(global, archived)?;
    let found = super::judgement::legacy_documents(
        view,
        (&revision, options),
        unavailable,
        &crate::modules::llm::unanswered_documents(view, global)?,
        &super::ruleset::required_words(global)?,
    )?;
    if found.open.is_empty() && found.blocked.is_empty() {
        return Ok(None);
    }
    let mut blocked = std::collections::BTreeMap::new();
    for (_, reason) in &found.blocked {
        *blocked.entry(*reason).or_default() += 1;
    }
    let held: Vec<_> = (found.blocked.into_iter())
        .filter(|(_, reason)| loses_on_extract(*reason, unavailable))
        .map(|(doc, _)| doc)
        .collect();
    let hold_extract = store::fingerprints_of(view, &held)?
        .iter()
        .filter(|(used, _)| used != fingerprint)
        .count() as u64;
    let project = meta_get(view, "project_id")?;
    Ok(Some(OutdatedJudgements::new(
        found.open.len() as u64,
        blocked
            .into_iter()
            .map(|(reason, count)| OutdatedJudgementBlockCount { reason, count })
            .collect(),
        hold_extract,
        project.as_deref(),
    )))
}

/// 逐份核对：哪几份要重跑、按什么顺序跑。没有要处理的资料时各项都是空的。
pub(crate) fn outdated_judgement_list(
    view: &Query<'_>,
    global: &Query<'_>,
    options: RulesetOptions,
    archived: bool,
) -> Result<OutdatedJudgementList, SqlError> {
    let revision = super::rule_version::global_rule_revision(global)?;
    let limit = OutdatedJudgementList::LISTED;
    let unavailable = judging_unavailable(global, archived)?;
    let found = super::judgement::outdated(
        view,
        (&revision, options),
        unavailable,
        &crate::modules::llm::unanswered_documents(view, global)?,
        &super::ruleset::required_words(global)?,
        limit,
    )?;
    // 写上项目 ID，切换当前项目之后照抄命令仍指向这个项目。
    let project = meta_get(view, "project_id")?;
    let sum = |field: fn(&super::judgement::Outdated) -> u64| {
        found.items.iter().map(|(_, state)| field(state)).sum()
    };
    let documents = found.items.len() as u64 + found.unchecked;
    Ok(OutdatedJudgementList {
        complete: found.unchecked == 0,
        documents,
        // 整批重抽也会碰到没法重判的资料，收回它靠旧判断发布的提及，再判断补不回来。
        batch_commands: if documents > 1
            && !(found.blocked.iter()).any(|(_, reason)| loses_on_extract(*reason, unavailable))
        {
            OutdatedJudgementList::batch(project.as_deref())
        } else {
            Vec::new()
        },
        hits: sum(|state| state.hits),
        unjudged: sum(|state| state.unjudged),
        unpublished: sum(|state| state.unpublished),
        leftover_documents: found.leftovers.len() as u64,
        blocked_documents: found.blocked.len() as u64,
        blocked: found
            .blocked
            .into_iter()
            .take(limit)
            .map(|(document_id, reason)| OutdatedJudgementBlocked {
                document_id,
                reason,
            })
            .collect(),
        items: found
            .items
            .into_iter()
            .map(|(doc, state)| OutdatedJudgementDocument {
                commands: OutdatedJudgementDocument::commands(
                    &doc,
                    project.as_deref(),
                    state.needs_extract,
                ),
                document_id: doc,
                needs_extract: state.needs_extract,
                hits: state.hits,
                unjudged: state.unjudged,
                unpublished: state.unpublished,
            })
            .collect(),
        leftovers: found
            .leftovers
            .into_iter()
            .take(limit)
            .map(|doc| OutdatedJudgementLeftover {
                command: OutdatedJudgementDocument::extract_command(&doc, project.as_deref()),
                document_id: doc,
            })
            .collect(),
    })
}

/// `doc show` 的抽取一节（只读）：文档从没排过抽取任务、也没有抽取状态时为 `None`。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) fn document_extraction(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<DocExtraction>, SqlError> {
    let task = jobs::latest_task_of(view, JobKind::Extract, document_id)?;
    let state = store::state_of(view, document_id)?;
    if task.is_none() && state.is_none() {
        return Ok(None);
    }
    let mentions = type_counts(view, Some(document_id))?;
    let (example, partial, unbound) = store::flag_counts(view, Some(document_id))?;
    let tags = store::tag_counts(view, Some(document_id))?
        .into_iter()
        .map(|(tag, _)| tag)
        .collect();
    Ok(Some(DocExtraction {
        state: task.map(|task| task.state.as_str().to_string()),
        ruleset: state.as_ref().map(|state| state.ruleset_fp.clone()),
        mentions,
        flags: FlagCounts {
            example,
            partial,
            unbound,
        },
        tags,
        truncated: state.as_ref().is_some_and(|state| state.truncated),
        suppressed: state.as_ref().map_or(0, |state| state.suppressed),
        classified: state.as_ref().is_some_and(|state| state.classified),
    }))
}

/// `mention list` 的一页（只读）。`masked` 为真时秘密类型的原文与规范值整值遮挡。
///
/// 排序键是（文档 ID，块 ID，起始偏移，提及 ID）；`cursor` 是上一页的 `next_cursor`（不透明字符串，十六进制编码的
/// 四个排序键）。`doc` 必须是完整的文档 ID（前缀由命令层解析）。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) fn mention_page(
    view: &Query<'_>,
    filter: &MentionListParams,
    masked: bool,
) -> Result<MentionList, SqlError> {
    mention_page_with_coverage(view, filter, masked).map(|(page, _)| page)
}

/// 返回本页结果及是否有覆盖无法核对、已经用占位替代的内容。
pub(crate) fn mention_page_with_coverage(
    view: &Query<'_>,
    filter: &MentionListParams,
    masked: bool,
) -> Result<(MentionList, bool), SqlError> {
    let limit = filter.limit.unwrap_or(PAGE_DEFAULT).clamp(1, PAGE_MAX);
    let after_id = filter.cursor.as_deref().and_then(display_cursor_id);
    let cursor = filter
        .cursor
        .as_deref()
        .filter(|_| after_id.is_none())
        .map(decode_cursor)
        .transpose()?;
    let entity_type = filter
        .entity_type
        .and_then(|entity_type| enum_text(&entity_type));
    let flag_column = filter.flag.map(|flag| match flag {
        MentionFlag::Example => "example",
        MentionFlag::Partial => "partial",
        MentionFlag::Unbound => "unbound",
    });
    let after = cursor.as_ref().map(|(document, block, start, id)| {
        (document.as_str(), block.as_str(), *start, id.as_str())
    });
    let mut rows = store::mention_page(
        view,
        &PageQuery {
            document_id: filter.doc.as_deref(),
            entity_type: entity_type.as_deref(),
            rule: filter.rule.as_deref(),
            flag_column,
            include_retired: filter.include_retired,
            after,
            after_id,
            // 多取一行判断有没有下一页。
            limit: limit.saturating_add(1),
        },
    )?;
    let next_cursor = if rows.len() > limit as usize {
        rows.truncate(limit as usize);
        rows.last().map(|row| {
            if masked {
                format!("d1:{}", row.id)
            } else {
                encode_cursor(row)
            }
        })
    } else {
        None
    };
    let mut projection = MentionProjection::new(view);
    let items = rows
        .iter()
        .map(|row| {
            if masked {
                projection.project(row)
            } else {
                Ok(row_of(row, false))
            }
        })
        .collect::<Result<_, SqlError>>()?;
    Ok((
        MentionList {
            items,
            next_cursor,
            masked,
        },
        projection.coverage_incomplete,
    ))
}

/// 绑定到同一读快照；只有查实为空的列表才能跳过逐条查询。
pub(in crate::modules) struct MentionDetailPage<'a, 'db> {
    view: &'a Query<'db>,
    rows: HashMap<String, store::MentionDetailRows>,
}

impl<'a, 'db> MentionDetailPage<'a, 'db> {
    pub(in crate::modules) fn new(view: &'a Query<'db>, ids: &[&str]) -> Result<Self, SqlError> {
        let rows = if ids.len() > 1 {
            store::mention_detail_rows(view, ids)?
        } else {
            HashMap::new()
        };
        Ok(Self { view, rows })
    }

    pub(in crate::modules) fn detail(&self, id: &str) -> Result<Option<MentionDetail>, SqlError> {
        mention_detail_with_rows(self.view, id, false, self.rows.get(id).copied())
    }
}

/// `mention show`（只读）：没有这个提及时为 `None`。`masked` 为真时秘密类型的原文与规范值整值遮挡。
#[allow(
    dead_code,
    reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
)]
pub(crate) fn mention_detail(
    view: &Query<'_>,
    id: &str,
    masked: bool,
) -> Result<Option<MentionDetail>, SqlError> {
    mention_detail_with_rows(view, id, masked, None)
}

fn mention_detail_with_rows(
    view: &Query<'_>,
    id: &str,
    masked: bool,
    rows: Option<store::MentionDetailRows>,
) -> Result<Option<MentionDetail>, SqlError> {
    let Some(row) = store::mention_by_id(view, id)? else {
        return Ok(None);
    };
    if !crate::modules::ingest::search_document(view, &row.document_id)? {
        return Ok(None);
    }
    let entity_type = entity_type_of(&row)?;
    let parts: Vec<MentionPart> = match row.parts.as_deref() {
        Some(text) => serde_json::from_str(text).map_err(|_| SqlError::row_shape(5))?,
        None => Vec::new(),
    };
    let mut attributes: Vec<AttributePair> =
        serde_json::from_str(&row.attributes).map_err(|_| SqlError::row_shape(15))?;
    let confidence_evidence = Some(clairmap_rules::engine::confidence::explain(
        &attributes,
        row.confidence as f32,
    ));
    attributes.retain(|a| {
        !clairmap_rules::engine::support::is_internal(&a.name)
            && !clairmap_rules::engine::confidence::is_internal(&a.name)
            && !clairmap_rules::engine::xref::is_internal(&a.name)
    });
    let secret = masked && entity_type.is_secret();
    let value = |text: String| {
        if secret {
            MENTION_MASK.to_string()
        } else {
            text
        }
    };
    let mention = Mention {
        id: row.id.clone(),
        document_id: row.document_id.clone(),
        block_id: row.block_id.clone(),
        span: span_of(row.span_start, row.span_end)?,
        entity_type,
        raw: value(row.raw.clone()),
        normalized: value(row.normalized.clone().unwrap_or_default()),
        extractor: Extractor {
            id: row.extractor_id.clone(),
            version: row.extractor_version.clone(),
            rule: row.rule.clone(),
        },
        confidence: row.confidence as f32,
        attributes,
        parts: parts.clone(),
        parent: row.parent_id.clone(),
        pack_version: row.pack_version.clone(),
        canon_v: row.canon_v,
    };
    let mut evidence = vec![Evidence {
        document_id: row.document_id.clone(),
        block_id: row.block_id.clone(),
        span: Some(span_of(row.span_start, row.span_end)?),
    }];
    for part in &parts {
        evidence.push(Evidence {
            document_id: row.document_id.clone(),
            block_id: part.block_id.clone(),
            span: Some(part.span),
        });
    }
    let candidates = if rows.is_none_or(|rows| rows.candidates) {
        store::same_span_candidates(view, &row)?
    } else {
        Vec::new()
    };
    let children = if rows.is_none_or(|rows| rows.children) {
        store::children_of(view, &row.id)?
    } else {
        Vec::new()
    };
    Ok(Some(MentionDetail {
        mention,
        confidence_evidence,
        evidence,
        candidates: candidates.iter().map(|row| row_of(row, masked)).collect(),
        children: children.iter().map(|row| row_of(row, masked)).collect(),
        retired: row.deleted,
        masked,
    }))
}

/// 展示详情不序列化事实 Mention。遮挡输出不带任何证据原始偏移或未验证属性。
pub(crate) fn mention_show_output(
    view: &Query<'_>,
    id: &str,
    masked: bool,
) -> Result<Option<(MentionShowOutput, bool)>, SqlError> {
    if !masked {
        return mention_detail(view, id, false)
            .map(|value| value.map(|detail| (MentionShowOutput::Plain(detail), false)));
    }
    let Some(row) = store::mention_by_id(view, id)? else {
        return Ok(None);
    };
    if !crate::modules::ingest::search_document(view, &row.document_id)? {
        return Ok(None);
    }
    let mut project = MentionProjection::new(view);
    let mention = project.project(&row)?;
    let evidence = std::iter::once(row.block_id.clone())
        .chain(
            parts(&row)
                .unwrap_or_default()
                .into_iter()
                .map(|part| part.block_id),
        )
        .map(|block_id| Evidence {
            document_id: row.document_id.clone(),
            block_id,
            span: None,
        })
        .collect();
    let candidates = store::same_span_candidates(view, &row)?
        .iter()
        .map(|candidate| project.project(candidate))
        .collect::<Result<_, _>>()?;
    let children = store::children_of(view, id)?
        .iter()
        .map(|child| project.project(child))
        .collect::<Result<_, _>>()?;
    let attributes: Vec<AttributePair> =
        serde_json::from_str(&row.attributes).map_err(|_| SqlError::row_shape(15))?;
    let detail = MentionShowOutput::Projected(MentionDisplayV1 {
        projection: MentionProjectionVersion::MentionDisplayV1,
        mention,
        confidence_evidence: Some(clairmap_rules::engine::confidence::explain(
            &attributes,
            row.confidence as f32,
        )),
        evidence,
        candidates,
        children,
        retired: row.deleted,
        masked,
    });
    Ok(Some((detail, project.coverage_incomplete)))
}

struct MentionProjection<'a, 'db> {
    view: &'a Query<'db>,
    // 每页有限个文档；缓存预算用完后遮掉尚未核实的条目，不误称其安全。
    docs: HashMap<String, Option<ProjectionDoc>>,
    coverage_incomplete: bool,
}

struct ProjectionDoc {
    spans: SensitiveSpans,
    blocks: HashMap<String, String>,
}

impl<'a, 'db> MentionProjection<'a, 'db> {
    fn new(view: &'a Query<'db>) -> Self {
        Self {
            view,
            docs: HashMap::new(),
            coverage_incomplete: false,
        }
    }

    fn project(&mut self, row: &StoredMention) -> Result<MentionRow, SqlError> {
        let mut item = row_of(row, false);
        // 旧代次、跨块拼接和无法从当前 IR 证明原文来源时不应用原始偏移。
        let raw = if display::mask_whole(item.entity_type) {
            None
        } else if row.deleted || row.parts.is_some() {
            self.coverage_incomplete = true;
            None
        } else {
            self.project_raw(row)?
        };
        let (text, unmodified) = raw.unwrap_or_else(|| (display::MASK.to_string(), false));
        item.raw = text;
        // 规范值可能重排、补充作用域或重编码；只在可证明与未变的原文相同才复用。
        item.normalized = item.normalized.map(|value| {
            if unmodified && value == row.raw {
                value
            } else {
                display::MASK.to_string()
            }
        });
        // 遮挡块外的区间也能用于倒推长度；暂不公布掩蔽视图的原坐标。
        item.span = None;
        Ok(item)
    }

    fn project_raw(&mut self, row: &StoredMention) -> Result<Option<(String, bool)>, SqlError> {
        if !self.docs.contains_key(&row.document_id) && self.docs.len() < 8 {
            let coverage = self.coverage(&row.document_id)?;
            self.docs.insert(row.document_id.clone(), coverage);
        }
        let Some((doc, text)) = self
            .docs
            .get(&row.document_id)
            .and_then(Option::as_ref)
            .and_then(|doc| doc.blocks.get(&row.block_id).map(|text| (doc, text)))
        else {
            self.coverage_incomplete = true;
            return Ok(None);
        };
        let span = row.span_start as usize..row.span_end as usize;
        if text.get(span.clone()) != Some(row.raw.as_str()) {
            self.coverage_incomplete = true;
            return Ok(None);
        }
        let plan = doc.spans.plan(&row.block_id, text);
        // 提及列表或详情中的字段可整体遮挡，短值也不必随原文发出。
        if doc.spans.has_unmasked_short(&plan, text, span.clone()) {
            return Ok(None);
        }
        let projected = plan.window(span);
        self.coverage_incomplete |= projected.incomplete;
        Ok(Some((projected.text.into_owned(), !projected.masked)))
    }

    fn coverage(&self, document: &str) -> Result<Option<ProjectionDoc>, SqlError> {
        let Some(head) = parse::extraction_ir(self.view, document)? else {
            return Ok(None);
        };
        let Some(spans) = document_spans(self.view, document, head.generation)? else {
            return Ok(None);
        };
        let mut blocks = HashMap::new();
        let mut bytes = 0;
        let mut after = None;
        while blocks.len() < 256 {
            let page = parse::ir_blocks_after(self.view, document, head.generation, after, 8)?;
            if page.is_empty() {
                break;
            }
            for block in page {
                bytes += block.text.len();
                if bytes > 2 * 1024 * 1024 {
                    return Ok(Some(ProjectionDoc { spans, blocks }));
                }
                after = Some(block.seq);
                blocks.insert(block.block_id, block.text);
            }
        }
        Ok(Some(ProjectionDoc { spans, blocks }))
    }
}

/// 列表里的一行（带值）。
fn row_of(row: &StoredMention, masked: bool) -> MentionRow {
    let entity_type = parse_enum::<EntityType>(&row.entity_type).unwrap_or(EntityType::Ip);
    let secret = masked && entity_type.is_secret();
    let value = |text: &str| {
        if secret {
            MENTION_MASK.to_string()
        } else {
            text.to_string()
        }
    };
    let mut flags = Vec::new();
    if row.example {
        flags.push(MentionFlag::Example);
    }
    if row.partial {
        flags.push(MentionFlag::Partial);
    }
    if row.unbound {
        flags.push(MentionFlag::Unbound);
    }
    MentionRow {
        id: row.id.clone(),
        document_id: row.document_id.clone(),
        block_id: Some(row.block_id.clone()),
        span: (!masked)
            .then(|| span_of(row.span_start, row.span_end).ok())
            .flatten(),
        entity_type,
        raw: value(&row.raw),
        normalized: row.normalized.as_deref().map(value),
        rule: row.rule.clone(),
        confidence: row.confidence as f32,
        flags,
        parent: row.parent_id.clone(),
        retired: row.deleted,
    }
}

fn entity_type_of(row: &StoredMention) -> Result<EntityType, SqlError> {
    parse_enum::<EntityType>(&row.entity_type).ok_or_else(|| SqlError::row_shape(6))
}

fn span_of(start: u64, end: u64) -> Result<Span, SqlError> {
    Ok(Span {
        start: u32::try_from(start).map_err(|_| SqlError::row_shape(3))?,
        end: u32::try_from(end).map_err(|_| SqlError::row_shape(4))?,
    })
}

/// 生效的提及按实体类型的计数（墓碑不算）。
fn type_counts(view: &Query<'_>, document_id: Option<&str>) -> Result<Vec<TypeCount>, SqlError> {
    mention_type_counts(store::count_mentions_by_type(view, document_id)?)
}

fn mention_type_counts(counts: Vec<(String, u64)>) -> Result<Vec<TypeCount>, SqlError> {
    counts
        .into_iter()
        .map(|(text, count)| {
            Ok(TypeCount {
                entity_type: parse_enum::<EntityType>(&text)
                    .ok_or_else(|| SqlError::row_shape(0))?,
                count,
            })
        })
        .collect()
}

/// `sys_meta` 里的版本号；没有这个键或不是数字时为空。
fn meta_number(view: &Query<'_>, key: &str) -> Result<Option<u32>, SqlError> {
    Ok(meta_get(view, key)?.and_then(|text| text.trim().parse::<u32>().ok()))
}

/// 游标的写法是否有效：命令层先查，写错的按用法错误报，不落到库的错误上。
pub(crate) fn mention_cursor_is_valid(text: &str) -> bool {
    display_cursor_id(text).is_some() || decode_cursor(text).is_ok()
}

fn display_cursor_id(text: &str) -> Option<&str> {
    let id = text.strip_prefix("d1:")?;
    let suffix = id.strip_prefix("men_")?;
    (suffix.len() == 32 && suffix.bytes().all(|b| b.is_ascii_hexdigit())).then_some(id)
}

/// 游标：四个排序键（文档 ID，块 ID，起始偏移，提及 ID）以换行连接后的十六进制。
fn encode_cursor(row: &StoredMention) -> String {
    hex_lower(
        format!(
            "{}\n{}\n{}\n{}",
            row.document_id, row.block_id, row.span_start, row.id
        )
        .as_bytes(),
    )
}

fn decode_cursor(text: &str) -> Result<(String, String, i64, String), SqlError> {
    let invalid = || SqlError::invalid_input("提及列表的游标无效");
    if text.len() > 512 || !text.len().is_multiple_of(2) || text.is_empty() {
        return Err(invalid());
    }
    let mut bytes = Vec::with_capacity(text.len() / 2);
    for pair in text.as_bytes().as_chunks::<2>().0 {
        let digit = |byte: u8| match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            _ => None,
        };
        let (Some(high), Some(low)) = (digit(pair[0]), digit(pair[1])) else {
            return Err(invalid());
        };
        bytes.push(high * 16 + low);
    }
    let decoded = String::from_utf8(bytes).map_err(|_| invalid())?;
    let parts: Vec<&str> = decoded.split('\n').collect();
    let [document, block, start, id] = parts.as_slice() else {
        return Err(invalid());
    };
    let start = start.parse::<i64>().map_err(|_| invalid())?;
    Ok((
        (*document).to_string(),
        (*block).to_string(),
        start,
        (*id).to_string(),
    ))
}

/// 各规则指纹抽完、没在排队重抽的资料数。
///
/// 没做完的通常很少，所以先按指纹数全部，再把它们扣掉，不逐份核对任务。
pub(crate) fn completed_extractions(
    view: &Query<'_>,
) -> Result<Vec<(Option<String>, u64)>, SqlError> {
    let mut counts = store::reextract_counts(view)?;
    let unsettled = jobs::pipeline_unsettled_extractions(view)?;
    if unsettled.is_empty() {
        return Ok(counts);
    }
    let mut documents: HashMap<Option<String>, Vec<String>> = HashMap::new();
    for (fingerprint, document) in store::reextract_fingerprints_of(view, &unsettled)? {
        documents.entry(fingerprint).or_default().push(document);
    }
    for (fingerprint, count) in &mut counts {
        if let Some(documents) = documents.get(fingerprint) {
            let settled = jobs::pipeline_completed_extractions(view, documents)?;
            *count = count.saturating_sub((documents.len() as u64).saturating_sub(settled));
        }
    }
    Ok(counts)
}

/// 规则在抽取之后变过的资料数。带不带模型词表的两个指纹都算当前规则，只是没用上词表的不计。
/// `valid` 是已经证明过的全部有效指纹，没有时在这里核对。
pub(crate) fn count_pipeline_rules_changed(
    view: &Query<'_>,
    global: &Query<'_>,
    completed: &[(Option<String>, u64)],
    valid: Option<&[String]>,
) -> Result<u64, SqlError> {
    let mut stale = 0;
    for (fingerprint, count) in completed {
        let current = match (fingerprint, valid) {
            (Some(fp), Some(valid)) => valid.contains(fp),
            (Some(fp), None) => fingerprint_current(view, global, fp)?,
            (None, _) => false,
        };
        if !current {
            stale += count;
        }
    }
    Ok(stale)
}

/// 按旧规则抽过、已经排队或正在重抽的资料数。`valid` 同 [`count_pipeline_rules_changed`]。
pub(crate) fn count_reextracting(
    view: &Query<'_>,
    global: &Query<'_>,
    valid: Option<&[String]>,
) -> Result<u64, SqlError> {
    let moving = jobs::pipeline_moving_extractions(view)?;
    if moving.is_empty() {
        return Ok(0);
    }
    let mut counts = HashMap::<Option<String>, u64>::new();
    for (fingerprint, _) in store::reextract_fingerprints_of(view, &moving)? {
        *counts.entry(fingerprint).or_default() += 1;
    }
    let counts: Vec<_> = counts.into_iter().collect();
    count_pipeline_rules_changed(view, global, &counts, valid)
}

/// 重抽可以改善什么。`valid` 是已证明的有效指纹，用户重抽所用的在最前。没有生效词表的项目只会因规则变过而要重抽。
pub(crate) fn reextract_hint(
    view: &Query<'_>,
    global: &Query<'_>,
    completed: &[(Option<String>, u64)],
    valid: &[String],
) -> Result<Option<ReextractHint>, SqlError> {
    let rules_changed = count_pipeline_rules_changed(view, global, completed, Some(valid))?;
    let parse_generation_changed: u64 = completed
        .iter()
        .filter(|(fp, _)| fp.is_none())
        .map(|(_, count)| count)
        .sum();
    let missing = if super::has_model_dictionary(view)? {
        let automatic = valid.get(1..).unwrap_or_default();
        completed
            .iter()
            .filter(|(fingerprint, _)| {
                fingerprint
                    .as_ref()
                    .is_some_and(|fp| automatic.contains(fp))
            })
            .map(|(_, count)| count)
            .sum()
    } else {
        0
    };
    let reextracting = count_reextracting(view, global, Some(valid))?;
    if rules_changed + missing + reextracting == 0 {
        return Ok(None);
    }
    let changed = if rules_changed == parse_generation_changed {
        Vec::new()
    } else {
        let valid = serde_json::to_string(valid).map_err(|_| SqlError::row_shape(0))?;
        store::oldest_extraction_outside(view, &valid)?.map_or_else(
            || Ok(Vec::new()),
            |hlc| super::dict::changed_since(view, global, hlc),
        )?
    };
    Ok(Some(ReextractHint {
        rules_changed,
        parse_generation_changed,
        missing_model_terms: missing,
        changed,
        waiting_risk: 0,
        dictionary_unreadable: super::check_model_dictionary(view).is_err(),
        // 先看有没有模型：有的话重抽后能重判，不必翻判断缓存。
        reextracting,
        judgements_at_risk: rules_changed + missing != 0
            && judging_unavailable(global, false)?.is_some()
            && super::judgement::has_legacy(view, valid)?,
    }))
}

fn fingerprint_current(
    view: &Query<'_>,
    global: &Query<'_>,
    fingerprint: &str,
) -> Result<bool, SqlError> {
    let proof = super::rule_version::stored_extraction_proof(view, fingerprint)?;
    if let Some(proof) = &proof
        && proof.matches(global, view)?
    {
        return Ok(true);
    }
    // 没有词条时带不带词表是同一套规则，只装配一次。
    // 词表读不出来时带词表的结果核对不了，按规则已变计，状态照常返回。
    let layered = super::has_model_dictionary(view)? && super::check_model_dictionary(view).is_ok();
    let mut options = proof.map_or_else(RulesetOptions::default, |proof| proof.options);
    options.model_dictionary &= layered;
    let mut candidates = vec![options, RulesetOptions::default()];
    if layered {
        candidates.push(RulesetOptions {
            model_dictionary: true,
            ..options
        });
    }
    for (index, options) in candidates.iter().enumerate() {
        if !candidates[..index].contains(options)
            && assembled_fingerprint(view, global, *options)? == fingerprint
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 游标是四个排序键的十六进制：往返一致；不是十六进制、不是四个字段、偏移不是数字的都被拒绝。
    #[test]
    fn ers_002_mention_cursor_round_trips_and_rejects_garbage() {
        let row = StoredMention {
            id: "men_0123456789abcdef0123456789abcdef".into(),
            document_id: "doc_11111111111111111111111111111111".into(),
            block_id: "blk_22222222222222222222222222222222".into(),
            span_start: 12,
            span_end: 20,
            parts: None,
            entity_type: "ip".into(),
            raw: "192.0.2.1".into(),
            normalized: Some("192.0.2.1".into()),
            canon_v: Some(1),
            extractor_id: "clairmap.rules".into(),
            extractor_version: "1".into(),
            rule: Some("clairmap.network/ipv4".into()),
            pack_version: Some("1.0.0".into()),
            confidence: 0.5,
            attributes: "[]".into(),
            example: false,
            partial: false,
            unbound: false,
            parent_id: None,
            deleted: false,
        };
        let cursor = encode_cursor(&row);
        assert!(cursor.bytes().all(|b| b.is_ascii_hexdigit()), "{cursor}");
        assert_eq!(
            decode_cursor(&cursor).expect("解码"),
            (
                row.document_id.clone(),
                row.block_id.clone(),
                12,
                row.id.clone()
            )
        );
        for bad in ["", "zz", "abc", &"00".repeat(8)] {
            assert!(decode_cursor(bad).is_err(), "{bad:?} 应当被拒绝");
        }
        let wrong_fields = hex_lower(b"doc\nblk\n12");
        assert!(decode_cursor(&wrong_fields).is_err());
        let wrong_start = hex_lower(b"doc\nblk\nx\nmen_1");
        assert!(decode_cursor(&wrong_start).is_err());
    }
}
