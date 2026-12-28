//! 任务队列（LLM-009、LLM-010、NTE-004 的模型一半；ADR-0041 D111）：入队、消费、暂停、恢复、取消、剩余时间、重跑比对。
//!
//! # 入队
//!
//! `llm run` 按文档与任务入队：`--document` 指定的文档（这就是“用户指定的文档”，块抽取在 1 档只做这些）、`--notes` 选出的短笔记、
//! `--all` 本项目全部已解析的文档（块抽取需要资源级 B/C；旧配置没有资源级时沿用能力档 2 起）。每一项先路由（[`super::route::choose_for_scope`]），
//! 路由不到的跳过并说明原因（没有模型时什么也不做、不报错）；同一文档同一任务已有排队中的任务、或当前模板版本已经做完的，跳过。
//! 入队记一条 `llm_queue_change`（`op=enqueue`、`jobs`）。
//!
//! # 消费
//!
//! 一个项目同时只有一个消费者（互斥的长操作，`llm_queue_change` 的 `op=run`）；拿不到时只入队、不处理。消费者按优先级、价值与入队先后，
//! 按实测并发路数分组运行（缺省一路）。每个任务：选配置 → 读文档的块 → 分块 → 逐块调用：
//!
//! 1. 发出前先在 `llm_call` 登记 `sending`（含发出的用户消息明文：明文只在项目库里）；
//! 2. 调用（出机闸门在每次连接时复核）；
//! 3. 先提交一条审计事件 `llm_call`（配置名、去向、复核的地址类别、状态与 token 数），同一个事务里写调用的终态、候选与进度——
//!    **审计先于数据**：事件写不进去，候选也不落库；
//! 4. 输出不合规的（不是 JSON、不合 Schema、被截断）同一块重试一次，断开、超时、服务报错与太忙的退避后至多再试两次；仍不行的
//!    只算这一块没答好、接着做下一块（[`super::gaps`]）。命中判断里判好的照样生效，其余任务整份不发布。
//!
//! 连着几块模型服务都用不了，或服务拒绝请求，就停下整个队列，没做的任务留着排队；闸门拒绝等让这个任务失败。暂停在块与块之间生效；取消在调用中途也生效（流式读取时
//! 每秒检查一次任务状态）。中断遗留的 `running` 任务在下次消费开始时改回排队、从头再做。
//!
//! # 重跑比对（LLM-010）
//!
//! 每个任务完成时与同一文档同一任务的上一个完成的任务比对通过校验的候选（按种类、类型、规范化的值），给出相同、新增、消失的个数。

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::cli::CommandAdvice;
use clairmap_contracts::common::Span;
use clairmap_contracts::ingest::{DocListParams, DocShowParams};
use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::llm_cmd::{
    LlmCandidate, LlmCandidateList, LlmJobGaps, LlmJobResult, LlmJobView, LlmPriority,
    LlmQueueReport, LlmRunComparison, LlmRunParams, LlmRunReport, LlmSkip, LlmTask, StructuredMode,
};
use clairmap_rules::engine::RequiredWords;
use clairmap_rules::engine::confidence::{ModelColumnSignals, model_shape_fits};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::client::{self, Target};
use super::config::{self, LlmError};
use super::exchange::{self, Answer};
use super::gaps::{self, Fault, Outage, Recovery};
use super::gate::{self, Purpose};
use super::ground::{self, Grounded};
use super::lifecycle::{self, Input};
use super::protocol;
use super::route::{self, Profile};
use super::store::global::ConfigRow;
use super::store::project::{self as store, CandidateRow, JobRow, NewCall};
use super::store::text;
use super::template::{self, Chunk, Template};
use super::template_mapping::{self, BLOCK_LIMIT, Table};
use crate::infra::db::{AuditDetail, Db, DbError, OpHandle, OpSpec, Query, SqlError};
use crate::infra::ids::uuid_v7;
use crate::modules::audit::details;
use crate::modules::extract::arbitration::{
    NearPasswordDecisions, NearPasswordHit, near_password_hits_by_block,
    near_password_is_shadowed_with_decisions,
};
use crate::modules::extract::{
    self, ColumnHint, ColumnSource, ExtractCommit, ModelPartition, RelaxGrouping, RelaxSnapshot,
    RelaxVerdict, SourceMention, SourceReplacement,
};
use crate::modules::ingest::{self, rfc3339_hlc};
use crate::modules::note;
use crate::modules::parse::{self, TextBlock};
use crate::modules::project::ProjectSession;

/// 短笔记阈值的缺省值（字符）。
pub(crate) const NOTE_MAX_CHARS: u32 = 2000;
/// `--notes` 与 `--all` 一次至多选这么多文档。
const SELECT_LIMIT: u32 = 10_000;
/// 解析块超过 `BLOCK_LIMIT` 时的失败类别。
const DOCUMENT_BLOCK_LIMIT: &str = "document_block_limit";
/// 调用输出存进 `llm_call.output` 的上限（字符）。
const OUTPUT_KEEP: usize = 64 * 1024;

fn priority_value(priority: LlmPriority) -> i64 {
    match priority {
        LlmPriority::Low => 0,
        LlmPriority::Normal => 1,
        LlmPriority::High => 2,
    }
}

fn priority_of(value: i64) -> LlmPriority {
    match value {
        0 => LlmPriority::Low,
        2 => LlmPriority::High,
        _ => LlmPriority::Normal,
    }
}

fn db_error(error: DbError) -> LlmError {
    LlmError::Store(error)
}

/// 解析 `--task`。
pub(crate) fn parse_tasks(text: Option<&str>) -> Result<Option<Vec<LlmTask>>, LlmError> {
    let Some(text) = text else { return Ok(None) };
    let mut tasks = Vec::new();
    for name in text
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        let task = LlmTask::ALL
            .into_iter()
            .find(|task| task.as_str() == name)
            .ok_or_else(|| {
                LlmError::Usage(format!(
                    "不认识的任务 {name}：可选 classify、header_map、note_extract、block_extract、hit_judge"
                ))
            })?;
        if !tasks.contains(&task) {
            tasks.push(task);
        }
    }
    if tasks.is_empty() {
        return Err(LlmError::Usage("任务类型不能为空".into()));
    }
    Ok(Some(tasks))
}

// ---------------------------------------------------------------------------------------------
// 文档的内容
// ---------------------------------------------------------------------------------------------

/// 一个文档在本模块里的样子：块、是不是随手记。
struct Document {
    id: String,
    input: Input,
    complete: bool,
    blocks: Vec<TextBlock>,
    is_note: bool,
    rule_hits: HashMap<String, u32>,
    category: Option<String>,
}

impl Document {
    fn chars(&self) -> usize {
        self.blocks
            .iter()
            .map(|block| block.text.chars().count())
            .sum()
    }

    fn has_table(&self) -> bool {
        self.blocks
            .iter()
            .any(|block| matches!(block.kind, BlockKind::Table { .. }))
    }

    /// 抽取与分类用的文本块：除表格容器之外的非空块（单元格作为普通块参与）。
    fn text_blocks(&self) -> Vec<(String, String)> {
        self.blocks
            .iter()
            .filter(|block| !matches!(block.kind, BlockKind::Table { .. }))
            .filter(|block| !block.text.trim().is_empty())
            .map(|block| (block.block_id.clone(), block.text.clone()))
            .collect()
    }

    /// D118：只选择自然语言块；至少三个规则命中且每百字不少于两条才算覆盖密集。
    fn uncovered_text(&self) -> Vec<(String, String)> {
        if matches!(self.category.as_deref(), Some("configuration" | "log")) {
            return Vec::new();
        }
        self.blocks
            .iter()
            .filter(|block| {
                let hits = self
                    .rule_hits
                    .get(&block.block_id)
                    .copied()
                    .unwrap_or_default() as usize;
                let chars = block.text.chars().count();
                natural_text(block) && !(hits >= 3 && hits * 50 >= chars)
            })
            .map(|block| (block.block_id.clone(), block.text.clone()))
            .collect()
    }

    fn exceeds_block_limit(&self, task: LlmTask) -> bool {
        !self.complete && matches!(task, LlmTask::BlockExtract | LlmTask::HeaderMap)
    }

    fn no_table_advice(&self, message: &str) -> CommandAdvice {
        if self.complete {
            CommandAdvice::new("llm.no_table_headers", message)
        } else {
            block_limit_advice("已读取的部分没有可映射的表头")
        }
    }

    fn empty_block_advice(&self) -> CommandAdvice {
        if !self.complete {
            return block_limit_advice("已读取的部分没有可用于模型抽取的文字");
        }
        let (code, message) = if !self.blocks.iter().any(|block| {
            !matches!(block.kind, BlockKind::Table { .. }) && !block.text.trim().is_empty()
        }) {
            (
                "llm.no_text",
                "解析结果没有非空文字。扫描件可先识别文字再分析。",
            )
        } else {
            match self.category.as_deref() {
                Some("configuration") => (
                    "llm.block_configuration",
                    "这份资料已分类为配置，块抽取留给规则处理。",
                ),
                Some("log") => (
                    "llm.block_log",
                    "这份资料已分类为日志，块抽取留给规则处理。",
                ),
                _ if self.blocks.iter().any(natural_text) => (
                    "llm.block_rules_covered",
                    "可用于块抽取的自然语言段落已有密集的规则命中。",
                ),
                _ => (
                    "llm.block_structured_only",
                    "资料只有键值、表格、代码等结构化块。块抽取留给规则处理，表格也可做表头映射。",
                ),
            }
        };
        CommandAdvice::new(code, message)
    }
}

fn block_limit_advice(reason: &str) -> CommandAdvice {
    CommandAdvice::new(
        "llm.block_limit",
        format!("资料的解析块超过 {BLOCK_LIMIT} 块上限，{reason}。"),
    )
}

fn natural_text(block: &TextBlock) -> bool {
    matches!(
        block.kind,
        BlockKind::Paragraph
            | BlockKind::Heading { .. }
            | BlockKind::ListItem { .. }
            | BlockKind::TextLine
            | BlockKind::Comment { .. }
    ) && !block.text.trim().is_empty()
}

fn load_document(view: &Query<'_>, document_id: &str) -> Result<Option<Document>, SqlError> {
    let Some(input) = Input::current(view, document_id)? else {
        return Ok(None);
    };
    let Some(blocks) = parse::current_text_blocks(view, document_id, BLOCK_LIMIT)? else {
        return Ok(None);
    };
    let Some(head) = parse::current_ir(view, document_id)? else {
        return Ok(None);
    };
    Ok(Some(Document {
        id: document_id.to_string(),
        complete: head.blocks == blocks.len() as u64,
        blocks,
        is_note: note::is_note_document(view, document_id)?,
        rule_hits: extract::rule_hit_counts(view, document_id, head.generation)?,
        category: category(view, document_id, &input)?,
        input,
    }))
}

/// 一个任务要做的调用：每项是（用户消息，分块，表头）。
struct Work {
    user: String,
    chunk: Option<Chunk>,
    header: Option<Table>,
    judged: Vec<String>,
    /// 判断的类型本身就是哈希：换用不把哈希列为误报的提示。
    hash: bool,
}

#[allow(
    clippy::too_many_arguments,
    reason = "各任务共用一个入口，规则的必需词只有命中判断用"
)]
fn plan(
    view: &Query<'_>,
    task: LlmTask,
    document: &Document,
    profile: Profile,
    eval: bool,
    config: &ConfigRow,
    automatic: bool,
    words: &Arc<RequiredWords>,
    decisions: &NearPasswordDecisions,
) -> Result<Vec<Work>, SqlError> {
    Ok(match task {
        LlmTask::HitJudge => {
            let revision = extract::judgement_model_revision(&config.config_id, config.tested_hlc);
            let cached = extract::cached_strict_judgements(
                view,
                &document.id,
                document.input.generation,
                &revision,
                words,
            )?;
            hit_judge_works(
                view,
                document,
                profile.chunk_chars,
                &cached,
                words,
                decisions,
            )?
        }
        LlmTask::Classify => {
            // 只看开头一段（一个分块的长度）。
            let chunks = template::chunk_blocks(&document.text_blocks(), profile.chunk_chars);
            chunks
                .into_iter()
                .take(1)
                .map(|chunk| Work {
                    user: chunk.user_message(),
                    chunk: Some(chunk),
                    header: None,
                    judged: Vec::new(),
                    hash: false,
                })
                .collect()
        }
        LlmTask::HeaderMap => template_mapping::tables(&document.blocks)
            .into_iter()
            .map(|mut table| {
                if !eval && document.complete {
                    let revision =
                        extract::judgement_model_revision(&config.config_id, config.tested_hlc);
                    let version = template::template(task, &profile).version();
                    let key = table.cache_key(&revision, &version);
                    table.load_reuse(view, Some(&key))?;
                }
                Ok(Work {
                    user: if table.reused.is_some() {
                        String::new()
                    } else {
                        table.user_message()
                    },
                    chunk: None,
                    header: Some(table),
                    judged: Vec::new(),
                    hash: false,
                })
            })
            .collect::<Result<Vec<_>, SqlError>>()?,
        LlmTask::NoteExtract | LlmTask::BlockExtract => {
            let chunks = match (task, eval) {
                (LlmTask::BlockExtract, false) => {
                    template::full_chunks(&document.uncovered_text(), profile.chunk_chars)
                }
                (LlmTask::NoteExtract, false) if automatic => {
                    template::full_chunks(&document.uncovered_text(), profile.chunk_chars)
                }
                (LlmTask::NoteExtract, false) => {
                    template::full_chunks(&document.text_blocks(), profile.chunk_chars)
                }
                _ => template::chunk_blocks(&document.text_blocks(), profile.chunk_chars),
            };
            chunks
                .into_iter()
                .map(|chunk| Work {
                    user: chunk.user_message(),
                    chunk: Some(chunk),
                    header: None,
                    judged: Vec::new(),
                    hash: false,
                })
                .collect()
        }
    })
}

/// 判断样例里原值至多保留的字符数。
const SAMPLE_VALUE_CHARS: usize = 120;
use super::{HIT_JUDGE_LABEL_CHARS as SAMPLE_LABEL_CHARS, JudgeWindow};

fn clip(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().nth(max).is_some() {
        out.push('…');
    }
    out
}

/// 表格第 0 行的单元格当表头：（表格块序号，列号）→ 表头文字。
fn header_labels(blocks: &[TextBlock]) -> HashMap<(u32, u32), String> {
    blocks
        .iter()
        .filter_map(|block| match (block.parent_seq, &block.kind) {
            (Some(parent), BlockKind::TableCell { row: 0, column, .. }) => {
                let text = block.text.trim();
                (!text.is_empty()).then(|| ((parent, *column), clip(text, SAMPLE_LABEL_CHARS)))
            }
            _ => None,
        })
        .collect()
}

/// 一条判断样例（ADR-0049，D166）：原值，加原值前后一小段块文本。区间不合块文本时只给原值。
fn sample_line(raw: &str, window: Option<&JudgeWindow>) -> String {
    let value = clip(raw, SAMPLE_VALUE_CHARS);
    let Some(window) = window else {
        return format!("值：{value}");
    };
    let lead = if window.cut_before { "…" } else { "" };
    let tail = if window.cut_after { "…" } else { "" };
    let (before, after) = (&window.before, &window.after);
    format!("值：{value}\n上下文：{lead}{before}【{value}】{after}{tail}")
}

/// 一处命中送出去的上下文。
fn sample_window(
    words: &RequiredWords,
    rule: &str,
    block: &TextBlock,
    span: (u32, u32),
    headers: &HashMap<(u32, u32), String>,
) -> Option<JudgeWindow> {
    let name = match &block.kind {
        BlockKind::KeyValue { key } => key.as_str(),
        BlockKind::TableCell { column, .. } => block
            .parent_seq
            .and_then(|parent| headers.get(&(parent, *column)))
            .map_or("", String::as_str),
        _ => "",
    };
    let hit = span.0 as usize..span.1 as usize;
    super::judge_window(words, rule, &block.text, hit, name)
}

/// 分组的标签：键值块的键名，或表格列的表头。
fn group_label(block: &TextBlock, headers: &HashMap<(u32, u32), String>) -> Option<String> {
    match &block.kind {
        BlockKind::KeyValue { key } => Some(format!("键名：{}", clip(key, SAMPLE_LABEL_CHARS))),
        BlockKind::TableCell { column, .. } => block
            .parent_seq
            .and_then(|parent| headers.get(&(parent, *column)))
            .map(|header| format!("列名：{header}")),
        _ => None,
    }
}

/// 在本地按规则、键或物理列分组。每组至多三条样例，送原值、键名或列名与前后一小段原文（ADR-0049，D166）；
/// 只有 `local`、`self-hosted` 的配置会走到这里（在线服务由出机闸门拒绝项目数据）。规则 ID 与提及 ID 不送给服务。
fn hit_judge_works(
    view: &Query<'_>,
    doc: &Document,
    max_chars: usize,
    cached: &HashSet<String>,
    words: &RequiredWords,
    decisions: &NearPasswordDecisions,
) -> Result<Vec<Work>, SqlError> {
    let blocks: HashMap<_, _> = doc
        .blocks
        .iter()
        .map(|block| (block.block_id.as_str(), block))
        .collect();
    let hits = extract::rule_hit_samples(view, &doc.id, doc.input.generation)?;
    let shadow_hits = hits
        .iter()
        .map(|other| NearPasswordHit {
            block_id: &other.block_id,
            kind: other.kind,
            rule: Some(other.rule.as_str()),
            span: (u64::from(other.span.0), u64::from(other.span.1)),
            credential_kind_password: other.credential_kind.as_deref() == Some("password"),
            rejected: decisions.rejected.contains(&(
                other.block_id.clone(),
                u64::from(other.span.0),
                u64::from(other.span.1),
                other.kind,
            )),
        })
        .collect::<Vec<_>>();
    let shadow_hits_by_block = near_password_hits_by_block(&shadow_hits);
    let headers = header_labels(&doc.blocks);
    let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for hit in &hits {
        if cached.contains(&hit.id) {
            continue;
        }
        let candidate = NearPasswordHit {
            block_id: &hit.block_id,
            kind: hit.kind,
            rule: Some(hit.rule.as_str()),
            span: (u64::from(hit.span.0), u64::from(hit.span.1)),
            credential_kind_password: hit.credential_kind.as_deref() == Some("password"),
            rejected: decisions.rejected.contains(&(
                hit.block_id.clone(),
                u64::from(hit.span.0),
                u64::from(hit.span.1),
                hit.kind,
            )),
        };
        if near_password_is_shadowed_with_decisions(
            &candidate,
            shadow_hits_by_block
                .get(hit.block_id.as_str())
                .map(Vec::as_slice)
                .unwrap_or(&[]),
            blocks
                .get(hit.block_id.as_str())
                .map(|block| block.text.as_str()),
            decisions,
        ) {
            continue;
        }
        let Some(block) = blocks.get(hit.block_id.as_str()) else {
            continue;
        };
        let (class, key) = match block.kind {
            BlockKind::TableCell { column, .. } if block.parent_seq.is_some() => (
                "table_column",
                format!("{}:{column}", block.parent_seq.unwrap_or_default()),
            ),
            BlockKind::KeyValue { ref key } => ("structured_key", key.clone()),
            _ => ("single", hit.id.clone()),
        };
        let window = sample_window(words, &hit.rule, block, hit.span, &headers);
        groups
            .entry((
                hit.rule.as_str(),
                template::entity_name(hit.kind),
                class,
                key,
            ))
            .or_default()
            .push((hit, *block, window));
    }
    Ok(groups
        .into_iter()
        .map(|((_, kind, class, _), members)| {
            let hash = template::is_hash(members[0].0.kind);
            let sample_indices = BTreeSet::from([0, members.len() / 2, members.len() - 1]);
            let label = group_label(members[0].1, &headers)
                .map(|label| format!("{label}\n"))
                .unwrap_or_default();
            let samples = sample_indices
                .into_iter()
                .map(|i| sample_line(&members[i].0.raw, members[i].2.as_ref()))
                .collect::<Vec<_>>()
                .join("\n");
            let body = format!("类型：{kind}\n结构：{class}\n{label}样例：\n{samples}");
            Work {
                user: template::wrap_data(&body.chars().take(max_chars).collect::<String>()),
                chunk: None,
                header: None,
                judged: members
                    .into_iter()
                    .map(|(hit, ..)| hit.id.clone())
                    .collect(),
                hash,
            }
        })
        .collect())
}

/// 与保存和发布分开。改变样例格式只改这里，不让判断协议获知任何本地关联 ID。
fn plan_relaxed(
    view: &Query<'_>,
    task: LlmTask,
    document: &Document,
    config: &ConfigRow,
    admitted: bool,
    words: &RequiredWords,
    decisions: &NearPasswordDecisions,
) -> Result<Option<(RelaxSnapshot, Vec<Work>)>, SqlError> {
    if task != LlmTask::HitJudge || !document.complete {
        return Ok(None);
    }
    let Some((max, policy)) = route::relaxation(config.tier, config.resource_level) else {
        return Ok(None);
    };
    let max = if admitted {
        max
    } else {
        clairmap_contracts::rulepack::RelaxLevel::L1
    };
    let Some((snapshot, rows)) =
        extract::relaxed_samples(view, &document.id, document.input.generation, max)?
    else {
        return Ok(None);
    };
    let strict_hits = extract::rule_hit_samples(view, &document.id, document.input.generation)?;
    let mut shadow_hits = strict_hits
        .iter()
        .map(|hit| NearPasswordHit {
            block_id: &hit.block_id,
            kind: hit.kind,
            rule: Some(hit.rule.as_str()),
            span: (u64::from(hit.span.0), u64::from(hit.span.1)),
            credential_kind_password: hit.credential_kind.as_deref() == Some("password"),
            rejected: decisions.rejected.contains(&(
                hit.block_id.clone(),
                u64::from(hit.span.0),
                u64::from(hit.span.1),
                hit.kind,
            )),
        })
        .collect::<Vec<_>>();
    shadow_hits.extend(rows.iter().map(|row| NearPasswordHit {
        block_id: &row.block,
        kind: row.kind,
        rule: Some(row.rule.as_str()),
        span: (u64::from(row.span.0), u64::from(row.span.1)),
        credential_kind_password: row.credential_kind.as_deref() == Some("password"),
        rejected: decisions.rejected.contains(&(
            row.block.clone(),
            u64::from(row.span.0),
            u64::from(row.span.1),
            row.kind,
        )),
    }));
    let shadow_hits_by_block = near_password_hits_by_block(&shadow_hits);
    let blocks: HashMap<_, _> = document
        .blocks
        .iter()
        .map(|block| (block.block_id.as_str(), block))
        .collect();
    let headers = header_labels(&document.blocks);
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for row in &rows {
        let candidate = NearPasswordHit {
            block_id: &row.block,
            kind: row.kind,
            rule: Some(row.rule.as_str()),
            span: (u64::from(row.span.0), u64::from(row.span.1)),
            credential_kind_password: row.credential_kind.as_deref() == Some("password"),
            rejected: decisions.rejected.contains(&(
                row.block.clone(),
                u64::from(row.span.0),
                u64::from(row.span.1),
                row.kind,
            )),
        };
        let shadowed = near_password_is_shadowed_with_decisions(
            &candidate,
            shadow_hits_by_block
                .get(row.block.as_str())
                .map(Vec::as_slice)
                .unwrap_or(&[]),
            blocks
                .get(row.block.as_str())
                .map(|block| block.text.as_str()),
            decisions,
        );
        if shadowed {
            continue;
        }
        let contextual = row.rule == clairmap_rules::engine::CONTEXTUAL_PASSWORD_RULE;
        if !admitted && !contextual {
            continue;
        }
        let Some(block) = blocks.get(row.block.as_str()) else {
            return Err(SqlError::row_shape(1));
        };
        let individual = contextual
            || policy == RelaxGrouping::Individual
            || (policy == RelaxGrouping::SecretsIndividual && row.kind.is_secret());
        let (class, key) = match block.kind {
            BlockKind::TableCell { column, .. } if block.parent_seq.is_some() => (
                "table_column",
                format!("{}:{column}", block.parent_seq.unwrap_or_default()),
            ),
            BlockKind::KeyValue { ref key } => ("structured_key", key.clone()),
            _ => ("single", row.id.clone()),
        };
        let unique = individual.then(|| row.id.clone());
        let window = sample_window(words, &row.rule, block, row.span, &headers);
        groups
            .entry((
                row.rule.clone(),
                template::entity_name(row.kind),
                class,
                key,
                unique,
            ))
            .or_default()
            .push((row.id.clone(), row.raw.clone(), window, *block, row.kind));
    }
    let works = groups
        .into_iter()
        .map(|((_, kind, class, _, _), members)| {
            let hash = template::is_hash(members[0].4);
            let label = group_label(members[0].3, &headers)
                .map(|label| format!("{label}\n"))
                .unwrap_or_default();
            let samples = BTreeSet::from([0, members.len() / 2, members.len() - 1])
                .into_iter()
                .map(|i| sample_line(&members[i].1, members[i].2.as_ref()))
                .collect::<Vec<_>>()
                .join("\n");
            Work {
                user: template::wrap_data(&format!(
                    "类型：{kind}\n结构：{class}\n{label}样例：\n{samples}"
                )),
                chunk: None,
                header: None,
                judged: members.into_iter().map(|(id, ..)| id).collect(),
                hash,
            }
        })
        .collect();
    Ok(Some((snapshot, works)))
}

fn estimate(works: &[Work]) -> u64 {
    works
        .iter()
        .map(|work| {
            let chars = work.user.chars().count();
            let ascii = work.user.chars().filter(char::is_ascii).count();
            route::estimate_tokens(chars, ascii)
        })
        .sum()
}

// ---------------------------------------------------------------------------------------------
// 入队
// ---------------------------------------------------------------------------------------------

/// 一次 `llm run` 的入队结果。
pub(crate) struct Enqueued {
    pub(crate) jobs: Vec<String>,
    pub(crate) skipped: Vec<LlmSkip>,
}

/// 文档 ID 或前缀 → 文档 ID（规则同 `doc show`）。
pub(crate) fn resolve_document(
    session: &ProjectSession,
    document: &str,
) -> Result<String, LlmError> {
    let params = DocShowParams {
        document: document.to_string(),
        project: None,
        content: false,
        limit: None,
        offset: None,
    };
    ingest::document_detail(session, &params)
        .map(|detail| detail.document.document_id)
        .map_err(|error| LlmError::NotFound(error.to_string()))
}

/// 预算用单一单位，避免同一时长有多套解析规则。
fn budget_duration(text: &str) -> Result<Duration, LlmError> {
    let seconds = match text.as_bytes().last() {
        Some(b's') => Some(1u64),
        Some(b'm') => Some(60),
        Some(b'h') => Some(3600),
        _ => None,
    }
    .and_then(|unit| {
        let count = &text[..text.len() - 1];
        if count.is_empty() || !count.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        count.parse::<u64>().ok()?.checked_mul(unit)
    })
    .filter(|seconds| *seconds > 0 && *seconds <= 7 * 24 * 3600);
    seconds.map(Duration::from_secs).ok_or_else(|| {
        LlmError::Usage("时间预算需为正整数加时间单位 s、m 或 h（如 30m，最多 168h）".into())
    })
}

fn category(view: &Query<'_>, doc: &str, input: &Input) -> Result<Option<String>, SqlError> {
    let Some(job) = store::latest_job_for(view, doc, LlmTask::Classify, None, true)? else {
        return Ok(None);
    };
    if !lifecycle::readable(view, &job, input)? {
        return Ok(None); // 旧代次的“配置文件”不能屏蔽当前正文。
    }
    Ok(store::candidates_of_job(view, &job.job_id)?
        .into_iter()
        .find(|row| {
            row.kind == "classification" && row.state == "accepted" && row.label == "category"
        })
        .map(|row| row.value))
}

fn document_value(doc: &Document) -> i64 {
    let rank = match doc.category.as_deref() {
        Some("regulation" | "inventory" | "technical") => 3,
        Some("log" | "configuration") => 0,
        _ => 1,
    };
    let hits = doc
        .rule_hits
        .values()
        .map(|&count| u64::from(count))
        .sum::<u64>();
    let per_thousand = hits.saturating_mul(1000) / doc.chars().max(1) as u64;
    // 同类资料优先送规则覆盖较薄的块；表格、笔记再作平局判断。
    rank * 1000 + 500 - per_thousand.min(500) as i64
        + if doc.has_table() {
            10
        } else if doc.is_note {
            5
        } else {
            0
        }
}

/// 使用现有文档列表分页，不让超过一页的文档永远落在同一个上限之外。实际 IR 仍逐文档核对。
fn bulk_documents(session: &ProjectSession) -> Result<Vec<String>, LlmError> {
    let first = session
        .db
        .read(|view| parse::current_documents(view, SELECT_LIMIT + 1))
        .map_err(db_error)?;
    if first.len() <= SELECT_LIMIT as usize {
        return Ok(first);
    }
    let mut ids: BTreeSet<_> = first.into_iter().collect();
    let mut offset = 0_u32;
    loop {
        let page = ingest::document_list(
            session,
            &DocListParams {
                limit: Some(1000),
                offset: Some(offset),
                ..Default::default()
            },
        )
        .map_err(|_| LlmError::Db("不能列举项目文档".into()))?;
        let count = page.documents.len() as u32;
        ids.extend(page.documents.into_iter().map(|doc| doc.document_id));
        if count == 0 {
            break;
        }
        offset = offset
            .checked_add(count)
            .ok_or_else(|| LlmError::Db("文档数量超出分页上限".into()))?;
        if u64::from(offset) >= page.page.total {
            break;
        }
    }
    Ok(ids.into_iter().collect())
}

/// 这份资料的同一输入是否已因块数超限失败过。
fn block_limit_failed_before(
    view: &Query<'_>,
    document: &Document,
    task: LlmTask,
) -> Result<bool, SqlError> {
    let Some(job) = store::latest_failed_job(view, &document.id, task, DOCUMENT_BLOCK_LIMIT)?
    else {
        return Ok(false);
    };
    Ok(Input::of_job(view, &job)?.as_ref() == Some(&document.input))
}

/// 入队（见模块说明）。
fn enqueue(
    session: &ProjectSession,
    models: &Models<'_>,
    params: &LlmRunParams,
) -> Result<Enqueued, LlmError> {
    let configs = &models.configs;
    let relaxation_admitted = models.relaxation_admitted;
    let selected = [params.document.is_some(), params.notes, params.all]
        .iter()
        .filter(|flag| **flag)
        .count();
    if selected != 1 {
        return Err(LlmError::Usage(
            "请选择处理范围：一份文档、短笔记或本项目全部资料，三者选一".into(),
        ));
    }
    let tasks = parse_tasks(params.task.as_deref())?;
    let rule_scope = models.judgement_rules(
        tasks
            .as_ref()
            .is_some_and(|tasks| tasks.contains(&LlmTask::HitJudge)),
    )?;
    let words = models.required_words(
        tasks
            .as_ref()
            .is_some_and(|tasks| tasks.contains(&LlmTask::HitJudge)),
    )?;
    if (params.relation_eval || params.compact_eval)
        && (params.document.is_none()
            || params.config.is_none()
            || params.enqueue_only
            || !matches!(
                tasks.as_deref(),
                Some([LlmTask::NoteExtract | LlmTask::BlockExtract])
            ))
    {
        return Err(LlmError::Usage(
            "评测模板只用于指定文档、配置与单一抽取任务的同步评测".into(),
        ));
    }
    let explicit_tasks = tasks.is_some();
    let note_max = params.note_max_chars.unwrap_or(NOTE_MAX_CHARS) as usize;
    let mut skipped = Vec::new();
    let documents: Vec<String> = if configs.is_empty() {
        // 0 档：没有模型，什么也不做（不报错），只记一条入队 0 个的事件。
        for task in tasks.clone().unwrap_or_else(|| vec![LlmTask::Classify]) {
            skipped.push(route::skip(
                task,
                None,
                "no_config",
                Some(task.min_tier()),
                "没有配置模型：跳过（不影响其他功能）".into(),
            ));
        }
        Vec::new()
    } else if let Some(document) = &params.document {
        vec![resolve_document(session, document)?]
    } else if params.notes {
        session
            .db
            .read(|view| note::note_documents(view, SELECT_LIMIT))
            .map_err(db_error)?
    } else {
        bulk_documents(session)?
    };
    let open_jobs: BTreeSet<_> = session
        .db
        .read(store::open_jobs)
        .map_err(db_error)?
        .into_iter()
        .map(|job| (job.document_id, job.task.as_str()))
        .collect();
    let priority = priority_value(params.priority.unwrap_or_default());
    // （文档，任务，估算的输入 token，分块数，价值，入队时证明）
    let mut planned = Vec::new();
    for document_id in documents {
        let Some(document) = session
            .db
            .read(|view| load_document(view, &document_id))
            .map_err(db_error)?
        else {
            if params.document.is_some() {
                for task in tasks.clone().unwrap_or_else(|| vec![LlmTask::Classify]) {
                    skipped.push(route::skip(
                        task,
                        Some(&document_id),
                        "not_parsed",
                        None,
                        "文档还没有解析结果".into(),
                    ));
                }
            }
            continue;
        };
        if params.notes && (!document.is_note || document.chars() > note_max) {
            continue;
        }
        let candidates: Vec<LlmTask> = match &tasks {
            Some(tasks) => tasks.clone(),
            None => {
                let mut list = vec![LlmTask::Classify];
                if document.has_table() {
                    list.push(LlmTask::HeaderMap);
                }
                if document.is_note && document.chars() <= note_max {
                    list.push(LlmTask::NoteExtract);
                } else if params.document.is_some() || params.all {
                    list.push(LlmTask::BlockExtract);
                }
                list
            }
        };
        let value = if params.all {
            document_value(&document)
        } else {
            0
        };
        for task in candidates {
            if task == LlmTask::HeaderMap && !document.has_table() {
                skipped.push(route::skip_with_advice(
                    task,
                    Some(&document.id),
                    "not_applicable",
                    None,
                    document.no_table_advice("文档里没有可映射表头的表格。"),
                ));
                continue;
            }
            let config = match route::choose_for_scope(
                configs,
                task,
                params.config.as_deref(),
                Some(&document.id),
                params.all,
            ) {
                Ok(config) => config,
                Err(skip) => {
                    skipped.push(skip);
                    continue;
                }
            };
            let mut profile = route::config_profile(config);
            profile.relations |= params.relation_eval;
            let template = template::task_template(task, &profile, params.compact_eval);
            if open_jobs.contains(&(document.id.clone(), task.as_str())) {
                skipped.push(route::skip(
                    task,
                    Some(&document.id),
                    "queued",
                    None,
                    "已经在队列里".into(),
                ));
                continue;
            }
            let version = template.version();
            if (!explicit_tasks || params.budget.is_some())
                && session
                    .db
                    .read(|view| {
                        let done = store::latest_job_for(view, &document.id, task, None, true)?;
                        // 只判好一部分的还要接着判。
                        let Some(done) = done.filter(|done| done.state == store::DONE) else {
                            return Ok(false);
                        };
                        if done.template.as_deref() != Some(version.as_str())
                            || done.config_name.as_deref() != Some(config.name.as_str())
                            || done.model.as_deref() != Some(config.model.as_str())
                        {
                            return Ok(false);
                        }
                        if task == LlmTask::HitJudge
                            && extract::verified_judgement_rule_task(
                                view,
                                &document.id,
                                document.input.generation,
                                rule_scope.as_ref().map(JudgementRules::scope),
                            )?
                            .is_none()
                        {
                            return Ok(false);
                        }
                        if plan_relaxed(
                            view,
                            task,
                            &document,
                            config,
                            relaxation_admitted,
                            &words,
                            &Default::default(),
                        )?
                        .is_some_and(|(_, works)| !works.is_empty())
                        {
                            return Ok(false);
                        }
                        lifecycle::readable(view, &done, &document.input)
                    })
                    .map_err(db_error)?
            {
                skipped.push(route::skip_with_advice(
                    task,
                    Some(&document.id),
                    "already_done",
                    None,
                    CommandAdvice::new(
                        "llm.rerun_task",
                        "当前解析代次、模型与模板已经处理过。如需重跑，可单独选择此任务并取消时间预算。",
                    ),
                ));
                continue;
            }
            let (works, needs_extraction) = session
                .db
                .read(|view| {
                    if task == LlmTask::HitJudge
                        && document.complete
                        && extract::verified_judgement_rule_task(
                            view,
                            &document.id,
                            document.input.generation,
                            rule_scope.as_ref().map(JudgementRules::scope),
                        )?
                        .is_none()
                    {
                        return Ok((Vec::new(), true));
                    }
                    let mut works = plan(
                        view,
                        task,
                        &document,
                        profile,
                        params.relation_eval || params.compact_eval,
                        config,
                        false,
                        &words,
                        &Default::default(),
                    )?;
                    if let Some((_, relaxed)) = plan_relaxed(
                        view,
                        task,
                        &document,
                        config,
                        relaxation_admitted,
                        &words,
                        &Default::default(),
                    )? {
                        works.extend(relaxed);
                    }
                    Ok((works, false))
                })
                .map_err(db_error)?;
            if works.is_empty() && !needs_extraction {
                let advice = match task {
                    LlmTask::BlockExtract if !(params.relation_eval || params.compact_eval) => {
                        document.empty_block_advice()
                    }
                    LlmTask::HitJudge => {
                        CommandAdvice::new("llm.no_rule_hits", "没有适合模型判断的规则命中。")
                    }
                    LlmTask::HeaderMap => document.no_table_advice("没有可映射的单行表头。"),
                    _ => CommandAdvice::new("llm.no_text", "解析结果没有非空文字。"),
                };
                skipped.push(route::skip_with_advice(
                    task,
                    Some(&document.id),
                    "not_applicable",
                    None,
                    advice,
                ));
                continue;
            }
            let exceeds_limit = document.exceeds_block_limit(task);
            // 同一输入再跑仍会超限，不再添一条失败记录。
            if exceeds_limit
                && !(params.relation_eval || params.compact_eval)
                && session
                    .db
                    .read(|view| block_limit_failed_before(view, &document, task))
                    .map_err(db_error)?
            {
                skipped.push(route::skip_with_advice(
                    task,
                    Some(&document.id),
                    "not_applicable",
                    None,
                    block_limit_advice("同一份解析结果已因此失败过，这次没有再排队"),
                ));
                continue;
            }
            // 超限的任务不会调用模型：估算记 0，由消费阶段写失败回执。
            let (tokens, chunks) = if exceeds_limit {
                (0, 0)
            } else {
                (estimate(&works), works.len() as u64)
            };
            planned.push((
                document.id.clone(),
                task,
                tokens,
                chunks,
                value,
                document.input.clone(),
            ));
        }
    }
    // 每次 `llm run` 记一条入队事件（入队 0 个也记：写命令每次执行都留审计，ADR-0028 第 8 条）。
    let jobs: Vec<String> = planned
        .iter()
        .map(|_| uuid_v7().map_err(|error| LlmError::Db(error.to_string())))
        .collect::<Result<_, _>>()?;
    let jobs = session.db.write(
        OpSpec::new(AuditAction::LlmQueueChange, session.via)
            .target(session.id.clone())
            .detail(
                AuditDetail::new()
                    .label("op", "enqueue")
                    .count("skipped", skipped.len() as u64),
            ),
        |tx| -> Result<Vec<String>, LlmError> {
            let mut actual = Vec::new();
            for ((document_id, task, tokens, chunks, value, input), job_id) in
                planned.iter().zip(&jobs)
            {
                if input.stale_reason(&tx.query_view(), document_id)?.is_some() {
                    skipped.push(route::skip(
                        *task,
                        Some(document_id),
                        "stale_document",
                        None,
                        "资料已退役或解析代次已变，请重新排队".into(),
                    ));
                    continue;
                }
                if store::job_is_open(&tx.query_view(), document_id, *task)? {
                    continue;
                }
                store::insert_job(
                    tx,
                    job_id,
                    *task,
                    document_id,
                    priority,
                    params.config.as_deref(),
                )?;
                input.save(tx, job_id)?;
                store::set_work_value(
                    tx,
                    job_id,
                    *value,
                    params.relation_eval,
                    params.all,
                    params.compact_eval,
                )?;
                store::estimate_job(
                    tx,
                    job_id,
                    i64::try_from(*chunks).unwrap_or(i64::MAX),
                    i64::try_from(*tokens).unwrap_or(i64::MAX),
                )?;
                actual.push(job_id.clone());
            }
            tx.set_detail(
                AuditDetail::new()
                    .label("op", "enqueue")
                    .count("jobs", actual.len() as u64)
                    .count("skipped", skipped.len() as u64),
            );
            Ok(actual)
        },
    )?;
    Ok(Enqueued { jobs, skipped })
}

// ---------------------------------------------------------------------------------------------
// 消费
// ---------------------------------------------------------------------------------------------

/// 消费的外部条件：模型配置、Key 的读取。
pub(crate) struct Models<'a> {
    pub(crate) global: &'a Db,
    pub(crate) configs: Vec<ConfigRow>,
    escalation: std::sync::Mutex<()>,
    outage: Arc<Outage>,
    relaxation_admitted: bool,
    automatic: bool,
    // 9b 接入图谱时只需在命令编排层提供回调。
    pub(crate) on_extract_commit: Option<&'a ExtractCommit<'a>>,
    pub(crate) extraction: Option<ExtractionMaintenance<'a>>,
}

pub(crate) struct ExtractionMaintenance<'a> {
    pub(crate) options: extract::RulesetOptions,
    pub(crate) refresh: &'a (dyn Fn() -> bool + Sync),
}

struct JudgementRules {
    global_revision: String,
    options: extract::RulesetOptions,
}

impl JudgementRules {
    fn scope(&self) -> (&str, extract::RulesetOptions) {
        (&self.global_revision, self.options)
    }
}

/// 抽取成功的事务内恢复最近一次因旧快照跳过的判断，原任务与调用留在审计历史。
pub(crate) fn retry_stale_judgement(
    tx: &mut crate::infra::db::Tx<'_>,
    doc: &str,
    generation: u32,
) -> Result<(), SqlError> {
    let view = tx.query_view();
    let Some(job) =
        store::latest_job_for(&view, doc, LlmTask::HitJudge, None, false)?.filter(|job| {
            job.state == store::FAILED && job.error_class.as_deref() == Some("stale_extract")
        })
    else {
        return Ok(());
    };
    let Some(input) =
        Input::of_job(&view, &job.job_id)?.filter(|input| input.generation == generation)
    else {
        return Ok(());
    };
    if input.stale_reason(&view, doc)?.is_some()
        || extract::judgement_rule_task(&view, doc, generation)?.is_none()
    {
        return Ok(());
    }
    let next = uuid_v7().map_err(|_| SqlError::row_shape(0))?;
    store::insert_job(
        tx,
        &next,
        job.task,
        doc,
        job.priority,
        job.pinned_config.as_deref(),
    )?;
    input.save(tx, &next)?;
    store::set_work_value(
        tx,
        &next,
        0,
        job.relation_eval,
        job.bulk_scope,
        job.compact_eval,
    )?;
    store::estimate_job(tx, &next, job.chunks_total, job.est_tokens)?;
    Ok(())
}

impl<'g> Models<'g> {
    /// 读出现在的全部模型配置。
    pub(crate) fn load(global: &'g Db) -> Result<Self, LlmError> {
        Ok(Self {
            global,
            escalation: std::sync::Mutex::new(()),
            outage: Arc::default(),
            relaxation_admitted: super::RELAXATION_ADMITTED,
            automatic: false,
            extraction: None,
            on_extract_commit: None,
            configs: global.read(super::store::global::list).map_err(db_error)?,
        })
    }

    fn judgement_rules(&self, needed: bool) -> Result<Option<JudgementRules>, LlmError> {
        self.extraction
            .as_ref()
            .filter(|_| needed)
            .map(|maintenance| {
                Ok(JudgementRules {
                    global_revision: self
                        .global
                        .read(extract::global_rule_revision)
                        .map_err(db_error)?,
                    options: maintenance.options,
                })
            })
            .transpose()
    }

    /// 各规则的必需词，取样例上下文、算判断指纹用。
    fn required_words(&self, needed: bool) -> Result<Arc<RequiredWords>, LlmError> {
        if !needed {
            return Ok(Arc::default());
        }
        self.global.read(extract::required_words).map_err(db_error)
    }

    #[cfg(test)]
    pub(super) fn admit_relaxation_for_test(&mut self) {
        self.relaxation_admitted = true;
    }

    pub(crate) fn relaxation_level(
        &self,
    ) -> Option<(clairmap_contracts::rulepack::RelaxLevel, RelaxGrouping)> {
        let config =
            route::choose_for_scope(&self.configs, LlmTask::HitJudge, None, None, false).ok()?;
        route::relaxation(config.tier, config.resource_level)
    }

    fn key(&self, config: &ConfigRow) -> Result<Option<Zeroizing<String>>, LlmError> {
        config::api_key(self.global, config)
    }
}

/// 进度：当前任务完成的块数、总块数与估算的剩余时间。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Progress {
    pub(crate) done: u64,
    pub(crate) total: u64,
    pub(crate) remaining_secs: Option<u64>,
    pub(crate) warming_up: bool,
}

/// 一次消费的结果。
pub(crate) struct Consumed {
    pub(crate) results: Vec<LlmJobResult>,
    /// 另一个进程正在消费本项目的队列（本次没有处理）。
    pub(crate) busy: bool,
    pub(crate) budget_exhausted: bool,
    needs_rule_refresh: bool,
}

/// 在调用批次开始前刷新确有过期输入的判断，保留原队列任务及其授权。
fn refresh_before_judgement(
    session: &ProjectSession,
    op: &OpHandle<'_>,
    models: &Models<'_>,
    jobs: &[&JobRow],
) -> Result<bool, LlmError> {
    let Some(maintenance) = &models.extraction else {
        return Ok(false);
    };
    let active = models.judgement_rules(true)?;
    let (stale, missing) = session
        .db
        .read(|view| {
            let mut stale = false;
            let mut missing = Vec::new();
            for job in jobs {
                let Some(input) = Input::of_job(view, &job.job_id)? else {
                    continue;
                };
                if input.stale_reason(view, &job.document_id)?.is_some() {
                    continue;
                }
                if extract::verified_judgement_rule_task(
                    view,
                    &job.document_id,
                    input.generation,
                    active.as_ref().map(JudgementRules::scope),
                )?
                .is_none()
                {
                    stale = true;
                    if extract::complete_rule_snapshot(view, &job.document_id, input.generation)?
                        .is_none()
                    {
                        missing.push(job.document_id.as_str());
                    }
                }
            }
            Ok((stale, missing))
        })
        .map_err(db_error)?;
    if !missing.is_empty() {
        op.write(|tx| -> Result<(), LlmError> {
            for doc in &missing {
                extract::request_judgement_refresh(tx, doc)?;
            }
            Ok(())
        })?;
    }
    Ok(stale && (maintenance.refresh)())
}

/// 消费队列直到空、暂停或不再有预算启动下一组（`None` 不限）。`progress` 在每块完成时回调。
pub(crate) fn consume(
    session: &ProjectSession,
    models: &Models<'_>,
    budget: Option<Duration>,
    progress: &(dyn Fn(Progress) + Sync),
) -> Result<Consumed, LlmError> {
    let op = match session.db.begin_op(
        OpSpec::new(AuditAction::LlmQueueChange, session.via)
            .target(session.id.clone())
            .detail(AuditDetail::new().label("op", "run"))
            .exclusive(),
    ) {
        Ok(op) => op,
        Err(DbError::OpConflict) => {
            return Ok(Consumed {
                results: Vec::new(),
                busy: true,
                budget_exhausted: false,
                needs_rule_refresh: false,
            });
        }
        Err(error) => return Err(db_error(error)),
    };
    // 拿到了互斥：之前遗留的运行中任务与发送中的调用都是中断的。
    op.write(|tx| -> Result<(), LlmError> {
        store::requeue_running(tx)?;
        store::close_sending(tx)?;
        // 用户自己来跑了，之前停没停都不管。
        if !models.automatic {
            gaps::set_stopped(tx, false)?;
        }
        Ok(())
    })?;
    let mut results = Vec::new();
    let mut calls = 0u64;
    let mut failed = 0u64;
    let mut needs_rule_refresh = false;
    let started = Instant::now();
    let mut budget_exhausted = false;
    let outcome = (|| -> Result<(), LlmError> {
        loop {
            let (paused, queued) = session
                .db
                .read(|view| {
                    let queued = if models.automatic {
                        store::automatic_queued(view, &models.configs[0].name)?
                    } else {
                        store::next_queued(view)?
                    };
                    Ok((store::paused(view)?, queued))
                })
                .map_err(db_error)?;
            if paused || queued.is_empty() {
                return Ok(());
            }
            let first = &queued[0];
            let model_for = |job: &JobRow| {
                route::choose_for_scope(
                    &models.configs,
                    job.task,
                    job.pinned_config.as_deref(),
                    Some(&job.document_id),
                    job.bulk_scope,
                )
                .ok()
            };
            let config = model_for(first);
            let lanes = if models.automatic {
                1
            } else {
                config.and_then(|config| config.concurrency).unwrap_or(1) as usize
            };
            let group: Vec<_> = queued
                .iter()
                .take(lanes)
                .take_while(|job| model_for(job).map(|c| &c.name) == config.map(|c| &c.name))
                // 发布模型实体可能写项目词典；同批判断不能在发布前抢用旧规则输入。
                .take_while(|job| {
                    models.extraction.is_none()
                        || (first.task == LlmTask::HitJudge) == (job.task == LlmTask::HitJudge)
                })
                .take_while(|job| {
                    let Some(budget) = budget else { return true };
                    let remaining = budget.saturating_sub(started.elapsed());
                    let eta = config.and_then(|c| {
                        route::eta_seconds(
                            c,
                            job.task,
                            job.est_tokens.max(0) as u64,
                            job.chunks_total.max(1) as u64,
                        )
                    });
                    let allowed = !remaining.is_zero()
                        && eta.is_none_or(|seconds| Duration::from_secs(seconds) <= remaining);
                    budget_exhausted |= !allowed;
                    allowed
                })
                .collect();
            if group.is_empty() {
                return Ok(());
            }
            if first.task == LlmTask::HitJudge && config.is_some() {
                if refresh_before_judgement(session, &op, models, &group)? {
                    needs_rule_refresh = false;
                }
                if budget.is_some_and(|limit| started.elapsed() >= limit) {
                    budget_exhausted = true;
                    return Ok(());
                }
            }
            models.outage.set_lanes(group.len());
            let batch = std::thread::scope(|scope| {
                let workers: Vec<_> = group
                    .into_iter()
                    .map(|job| {
                        let op = &op;
                        scope.spawn(move || {
                            process(
                                session,
                                op,
                                models,
                                job,
                                progress,
                                budget.map(|limit| started + limit),
                            )
                        })
                    })
                    .collect();
                workers
                    .into_iter()
                    .map(|worker| {
                        worker
                            .join()
                            .map_err(|_| LlmError::Unavailable("队列调用异常中断".into()))?
                    })
                    .collect::<Result<Vec<_>, _>>()
            })?;
            for result in batch {
                calls += u64::from(result.calls);
                needs_rule_refresh |= result.job.error.as_deref() == Some("stale_extract")
                    || (result.job.state == store::DONE
                        && matches!(
                            result.job.task,
                            LlmTask::HeaderMap | LlmTask::BlockExtract | LlmTask::NoteExtract
                        ));
                if result.job.state == store::FAILED {
                    failed += 1;
                }
                results.push(result);
            }
            if models.automatic || models.outage.stopped() {
                break Ok(());
            }
        }
    })();
    let detail = AuditDetail::new()
        .label("op", "run")
        .count("jobs", results.len() as u64)
        .count("calls", calls)
        .count("failed", failed);
    match outcome {
        Ok(()) => {
            let mut op = op;
            op.finish_by_ref(detail).map_err(db_error)?;
        }
        Err(error) => {
            let _ = op.abort(crate::infra::db::OpError::error_class(&error));
            return Err(error);
        }
    }
    session
        .db
        .read(|view| {
            for result in &mut results {
                let Some(job) = store::job(view, &result.job.job_id)? else {
                    return Err(SqlError::row_shape(0));
                };
                let current = Input::current(view, &job.document_id)?;
                let readable = match &current {
                    Some(input) => lifecycle::readable(view, &job, input)?,
                    None => false,
                };
                if !readable {
                    result.candidates.clear();
                    result.accepted = 0;
                    result.rejected = 0;
                    result.uncertain = 0;
                    result.comparison = None;
                }
            }
            Ok(())
        })
        .map_err(db_error)?;
    Ok(Consumed {
        results,
        busy: false,
        budget_exhausted,
        needs_rule_refresh,
    })
}

/// 先处理一轮模型任务，再更新规则事实，最多追加消费一轮恢复任务。
fn consume_with_refresh(
    session: &ProjectSession,
    models: &Models<'_>,
    budget: Option<Duration>,
    progress: &(dyn Fn(Progress) + Sync),
) -> Result<Consumed, LlmError> {
    let started = Instant::now();
    let mut consumed = consume(session, models, budget, progress)?;
    if let Some(maintenance) = &models.extraction
        && consumed.needs_rule_refresh
        && !models.outage.stopped()
        && (maintenance.refresh)()
        && session
            .db
            .read(|view| Ok(!store::paused(view)? && !store::next_queued(view)?.is_empty()))
            .map_err(db_error)?
    {
        let remaining = budget.map(|limit| limit.saturating_sub(started.elapsed()));
        let mut next = consume(session, models, remaining, progress)?;
        consumed.results.append(&mut next.results);
        consumed.busy |= next.busy;
        consumed.budget_exhausted |= next.budget_exhausted;
    }
    Ok(consumed)
}

/// 任务状态有没有被改成取消（每秒至多查一次库）。
struct CancelWatch<'s> {
    db: &'s Db,
    job: &'s JobRow,
    input: &'s Input,
    last: Cell<Instant>,
    cancelled: Cell<bool>,
}

impl CancelWatch<'_> {
    fn check(&self) -> bool {
        self.check_with_interval(Duration::from_secs(1))
    }

    fn check_with_interval(&self, interval: Duration) -> bool {
        if self.cancelled.get() {
            return true;
        }
        if self.last.get().elapsed() < interval {
            return false;
        }
        self.last.set(Instant::now());
        let cancelled = !self
            .db
            .read(|view| {
                let running = store::job(view, &self.job.job_id)?
                    .is_some_and(|job| job.state == store::RUNNING);
                Ok(running
                    && self
                        .input
                        .stale_reason(view, &self.job.document_id)?
                        .is_none())
            })
            .unwrap_or(false);
        self.cancelled.set(cancelled);
        cancelled
    }
}

/// 等着重试时有没有按了暂停（每秒至多查一次库）。
struct PauseWatch<'s> {
    db: &'s Db,
    last: Cell<Instant>,
    paused: Cell<bool>,
}

impl<'s> PauseWatch<'s> {
    fn new(db: &'s Db) -> Self {
        Self {
            db,
            last: Cell::new(Instant::now()),
            paused: Cell::new(false),
        }
    }

    fn check(&self) -> bool {
        if !self.paused.get() && self.last.get().elapsed() >= Duration::from_secs(1) {
            self.last.set(Instant::now());
            self.paused
                .set(self.db.read(store::paused).unwrap_or(false));
        }
        self.paused.get()
    }
}

/// 做一个任务。
fn process(
    session: &ProjectSession,
    op: &OpHandle<'_>,
    models: &Models<'_>,
    job: &JobRow,
    progress: &(dyn Fn(Progress) + Sync),
    deadline: Option<Instant>,
) -> Result<LlmJobResult, LlmError> {
    let fail = |class: &'static str| -> Result<LlmJobResult, LlmError> {
        op.write(|tx| -> Result<(), LlmError> {
            if store::end_job(tx, &job.job_id, store::FAILED, Some(class))?
                && class == "stale_extract"
            {
                extract::request_judgement_refresh(tx, &job.document_id)?;
            }
            Ok(())
        })?;
        job_result(session, &job.job_id, models)
    };
    let config = match route::choose_for_scope(
        &models.configs,
        job.task,
        job.pinned_config.as_deref(),
        Some(&job.document_id),
        job.bulk_scope,
    ) {
        Ok(config) => config.clone(),
        Err(skip) => {
            let class = match skip.code.as_str() {
                "gate" => "gate_online",
                "no_config" => "no_config",
                _ => "needs_tier",
            };
            return fail(class);
        }
    };
    let Some(input) = session
        .db
        .read(|view| Input::of_job(view, &job.job_id))
        .map_err(db_error)?
    else {
        return fail("stale_document");
    };
    // 后台做到一半时不为退避放弃：退回排队要从第 0 块重问。
    let backoff = || -> Result<Duration, LlmError> {
        super::dispatch::Dispatch::new(
            models.global,
            &config.config_id,
            config.concurrency,
            session.via,
        )?
        .backoff()
    };
    let dispatch_deadline = |begun: bool| -> Result<Option<Instant>, LlmError> {
        if !models.automatic {
            return Ok(deadline);
        }
        let wait = if begun {
            backoff()? + Duration::from_secs(3)
        } else {
            Duration::from_secs(1)
        };
        Ok(Some(Instant::now() + wait))
    };
    let judgement_rules = models.judgement_rules(job.task == LlmTask::HitJudge)?;
    let words = models.required_words(job.task == LlmTask::HitJudge)?;
    let Some(planned) = session
        .db
        .read(|view| {
            let Some(document) =
                load_document(view, &job.document_id)?.filter(|doc| doc.input == input)
            else {
                return Ok(None);
            };
            if document.exceeds_block_limit(job.task) {
                return Ok(Some(Err(DOCUMENT_BLOCK_LIMIT)));
            }
            let rule_task = if job.task == LlmTask::HitJudge {
                extract::verified_judgement_rule_task(
                    view,
                    &document.id,
                    document.input.generation,
                    judgement_rules.as_ref().map(JudgementRules::scope),
                )?
            } else {
                None
            };
            if job.task == LlmTask::HitJudge && rule_task.is_none() {
                return Ok(Some(Err("stale_extract")));
            }
            let profile = route::config_profile(&config);
            let mut works = plan(
                view,
                job.task,
                &document,
                profile,
                job.relation_eval || job.compact_eval,
                &config,
                crate::infra::db::meta_get(view, &format!("llm_job_automatic:{}", job.job_id))?
                    .is_some(),
                &words,
                &Default::default(),
            )?;
            let relaxed_start = works.len();
            let relaxed_snapshot = plan_relaxed(
                view,
                job.task,
                &document,
                &config,
                models.relaxation_admitted,
                &words,
                &Default::default(),
            )?
            .map(|(snapshot, relaxed)| {
                works.extend(relaxed);
                snapshot
            });
            Ok(Some(Ok((
                document,
                works,
                relaxed_snapshot,
                relaxed_start,
                rule_task,
            ))))
        })
        .map_err(db_error)?
    else {
        let reason = session
            .db
            .read(|view| input.stale_reason(view, &job.document_id))
            .map_err(db_error)?;
        return fail(reason.unwrap_or("not_parsed"));
    };
    let (document, works, relaxed_snapshot, relaxed_start, rule_task) = match planned {
        Ok(plan) => plan,
        Err(class) => return fail(class),
    };
    if works.is_empty()
        && job.task == LlmTask::BlockExtract
        && document.complete
        && !job.relation_eval
        && !job.compact_eval
    {
        // 入队后分类或规则覆盖可能变化。零块的任务没有产出，不能替换以前发布的提及。
        let mut result = fail("no_eligible_blocks")?;
        if result.job.error.as_deref() == Some("no_eligible_blocks") {
            result.advice = Some(Box::new(document.empty_block_advice()));
        }
        return Ok(result);
    }
    let mut profile = route::config_profile(&config);
    profile.relations |= job.relation_eval;
    let template = template::task_template(job.task, &profile, job.compact_eval);
    let total = works.len() as u64;
    let input_tokens = estimate(&works);
    let started = op.write(|tx| -> Result<bool, LlmError> {
        if let Some(class) = input.stale_reason(&tx.query_view(), &job.document_id)? {
            store::end_job(tx, &job.job_id, store::FAILED, Some(class))?;
            return Ok(false);
        }
        let started = store::start_job(
            tx,
            &job.job_id,
            &config.name,
            &config.model,
            &template.version(),
            i64::try_from(total).unwrap_or(i64::MAX),
            i64::try_from(input_tokens).unwrap_or(i64::MAX),
        )?;
        if started {
            gaps::save(tx, &job.job_id, None)?;
        }
        if started && job.task == LlmTask::HeaderMap {
            store::set_header_generation(tx, &job.job_id, document.input.generation)?;
        }
        Ok(started)
    })?;
    if !started {
        return job_result(session, &job.job_id, models);
    }
    let endpoint = config::endpoint(&config)?;
    let key = models.key(&config)?;
    let target = Target {
        protocol: config.protocol,
        endpoint: &endpoint,
        model: &config.model,
        kind: config.kind,
        kind_declared: config.kind_declared,
        thinking: config.thinking.unwrap_or(protocol::Thinking::Omit),
        api_key: key.as_ref(),
    };
    let mode = config
        .structured
        .unwrap_or_else(|| protocol::preferred_mode(config.protocol));
    let watch = CancelWatch {
        db: &session.db,
        job,
        input: &input,
        last: Cell::new(Instant::now()),
        cancelled: Cell::new(false),
    };
    // 固定配置明确禁止自动把资料发送给其他模型；自动回退也不能突破更高档的实测并发限制。
    // 在线模型不在其中：普通命中与放宽候选都只换本机或自托管的，出机闸门另拦一道。
    let higher = job
        .pinned_config
        .is_none()
        .then(|| {
            models
                .configs
                .iter()
                .filter(|candidate| {
                    candidate.kind != clairmap_contracts::llm_cmd::LlmKind::Online
                        && candidate.tier > config.tier
                })
                .min_by_key(|candidate| (candidate.tier, !candidate.is_default, &candidate.name))
        })
        .flatten();
    let requeue = || {
        op.write(|tx| -> Result<(), LlmError> {
            store::requeue_job(tx, &job.job_id)?;
            Ok(())
        })?;
        job_result(session, &job.job_id, models)
    };
    if job.chunks_done > 0 && total > 0 {
        progress(Progress {
            done: 0,
            total,
            remaining_secs: route::eta_seconds(&config, job.task, input_tokens, total),
            warming_up: false,
        });
    }
    let mut end: Option<(&'static str, Option<&'static str>)> = None;
    // 没答好的块：块号、原因、错误类别。
    let mut misses: Vec<(usize, Fault, &'static str)> = Vec::new();
    // 模型服务用不了，后面的块不问了。
    let mut stopped = false;
    let mut asked = 0;
    // 更高档的模型用不了，这个任务里不再换过去空等。
    let mut higher_down = false;
    let mut mentions = Vec::new();
    let mut columns = Vec::new();
    let mut relaxed_decisions = Vec::new();
    // 放宽候选实际是哪个模型答的：（配置名，模型）。
    let mut relaxed_by = HashMap::new();
    let mut strict_decisions = Vec::new();
    let hash_template = template::hit_judge(true);
    for (index, work) in works.iter().enumerate() {
        asked = index + 1;
        let template = if work.hash { &hash_template } else { &template };
        let relaxed = index >= relaxed_start;
        let mut advanced_in_call = false;
        // 暂停与取消在块与块之间生效。
        let (paused, current) = session
            .db
            .read(|view| Ok((store::paused(view)?, store::job(view, &job.job_id)?)))
            .map_err(db_error)?;
        if current.is_some_and(|job| job.state == store::CANCELLED) {
            end = Some((store::CANCELLED, None));
            break;
        }
        if paused {
            // 暂停时回到排队，恢复后同一任务从头再做。
            return requeue();
        }
        if let Some((table, reused)) = work
            .header
            .as_ref()
            .and_then(|table| table.reused.as_deref().map(|items| (table, items)))
        {
            let Some(mapped) = reuse_header(session, job, index, &input, table, reused, &config)?
            else {
                end = Some((store::CANCELLED, None));
                break;
            };
            columns.extend(mapped);
            advanced_in_call = true;
        } else {
            // 同一批里别的任务刚发现模型服务用不了：退回排队，不接着碰壁。
            if models.outage.stopped() {
                return requeue();
            }
            let mut attempt = 1;
            let mut invalid_count = 0;
            let mut mode = mode;
            let mut delays = client::retry_delays(&config.model).into_iter();
            // 哪一档的模型答的都一样收下。
            let mut keep = |result: ChunkResult, by: &ConfigRow| {
                mentions.extend(result.mentions);
                columns.extend(result.columns);
                if let Some(verdict) = result.judge_verdict {
                    let decisions = if relaxed {
                        relaxed_by.extend(
                            (work.judged.iter().cloned())
                                .map(|id| (id, (by.name.clone(), by.model.clone()))),
                        );
                        &mut relaxed_decisions
                    } else {
                        &mut strict_decisions
                    };
                    decisions.extend(work.judged.iter().cloned().map(|id| (id, verdict)));
                }
            };
            // 这一块最后还是没答好的原因与错误类别。
            let mut miss = None;
            let mut limited = false;
            loop {
                let outcome = call_chunk(
                    session,
                    op,
                    models,
                    &config,
                    &target,
                    mode,
                    template,
                    job,
                    index,
                    attempt,
                    work,
                    &watch,
                    &input,
                    rule_task.as_deref(),
                    relaxed,
                    dispatch_deadline(index > 0 || attempt > 1)?,
                )?;
                match outcome {
                    // 刚被限流又等不到许可：算这一块没答好，不然会一直从头重问。
                    ChunkOutcome::Deferred if limited => {
                        miss = Some((Fault::Busy, "http_status"));
                        break;
                    }
                    ChunkOutcome::Deferred => return requeue(),
                    ChunkOutcome::Done(result) => {
                        keep(result, &config);
                        advanced_in_call = true;
                        break;
                    }
                    ChunkOutcome::RejectedMode => {
                        mode = StructuredMode::StrictParse;
                        attempt += 1;
                    }
                    ChunkOutcome::Invalid if invalid_count == 0 => {
                        invalid_count += 1;
                        attempt += 1;
                    }
                    ChunkOutcome::Failed(Recovery::Retry(fault, wait), class) => {
                        if index == 0 && attempt == 1 {
                            progress(Progress {
                                done: 0,
                                total,
                                remaining_secs: None,
                                warming_up: true,
                            });
                        }
                        let Some(delay) = delays.next() else {
                            miss = Some((fault, class));
                            break;
                        };
                        let mut wait = wait.unwrap_or(delay);
                        if fault == Fault::Busy {
                            limited = true;
                            wait = wait.max(backoff()?);
                        }
                        let pause = PauseWatch::new(&session.db);
                        if !client::wait_retry(wait, &|| pause.check() || watch.check()) {
                            if pause.paused.get() {
                                return requeue();
                            }
                            end = Some((store::CANCELLED, None));
                            break;
                        }
                        attempt += 1;
                    }
                    ChunkOutcome::Failed(Recovery::Skip(fault) | Recovery::Stop(fault), class) => {
                        miss = Some((fault, class));
                        break;
                    }
                    ChunkOutcome::Invalid => {
                        // 放宽候选也交给更高档的，前提是那一档准许判放宽候选。
                        if higher_down {
                            miss = Some((Fault::Higher, "invalid_output"));
                            break;
                        }
                        if let Some(higher) = higher.filter(|config| {
                            !relaxed
                                || route::relaxation(config.tier, config.resource_level).is_some()
                        }) {
                            let guard = models
                                .escalation
                                .lock()
                                .map_err(|_| LlmError::Unavailable("升档调用已中断".into()))?;
                            if watch.check() {
                                end = Some((store::CANCELLED, None));
                                break;
                            }
                            let endpoint = config::endpoint(higher)?;
                            let key = models.key(higher)?;
                            let target = Target {
                                protocol: higher.protocol,
                                endpoint: &endpoint,
                                model: &higher.model,
                                kind: higher.kind,
                                kind_declared: higher.kind_declared,
                                thinking: higher.thinking.unwrap_or(protocol::Thinking::Omit),
                                api_key: key.as_ref(),
                            };
                            let higher_template = if work.hash {
                                template::hit_judge(true)
                            } else {
                                super::template::template(job.task, &route::config_profile(higher))
                            };
                            let mut mode = higher
                                .structured
                                .unwrap_or_else(|| protocol::preferred_mode(higher.protocol));
                            attempt += 1;
                            let mut outcome = call_chunk(
                                session,
                                op,
                                models,
                                higher,
                                &target,
                                mode,
                                &higher_template,
                                job,
                                index,
                                attempt,
                                work,
                                &watch,
                                &input,
                                rule_task.as_deref(),
                                relaxed,
                                dispatch_deadline(true)?,
                            )?;
                            // 不支持结构化输出的，和低档一样退回普通解析再问一次。
                            if matches!(outcome, ChunkOutcome::RejectedMode) {
                                mode = StructuredMode::StrictParse;
                                attempt += 1;
                                outcome = call_chunk(
                                    session,
                                    op,
                                    models,
                                    higher,
                                    &target,
                                    mode,
                                    &higher_template,
                                    job,
                                    index,
                                    attempt,
                                    work,
                                    &watch,
                                    &input,
                                    rule_task.as_deref(),
                                    relaxed,
                                    dispatch_deadline(true)?,
                                )?;
                            }
                            drop(guard);
                            match outcome {
                                ChunkOutcome::Deferred => return requeue(),
                                ChunkOutcome::Done(result) => {
                                    keep(result, higher);
                                    advanced_in_call = true;
                                    break;
                                }
                                ChunkOutcome::Fatal("cancelled") => {
                                    end = Some((store::CANCELLED, None));
                                    break;
                                }
                                ChunkOutcome::Fatal("stale_ir") => {
                                    end = Some((store::FAILED, Some("stale_ir")));
                                    break;
                                }
                                ChunkOutcome::Fatal("stale_extract") => {
                                    end = Some((store::FAILED, Some("stale_extract")));
                                    break;
                                }
                                // 对方没答上来，不是答得不合规。
                                ChunkOutcome::Failed(recovery, _) => {
                                    higher_down =
                                        matches!(recovery, Recovery::Retry(..) | Recovery::Stop(_));
                                    miss = Some((Fault::Higher, "invalid_output"));
                                    break;
                                }
                                _ => {}
                            }
                        }
                        miss = Some((Fault::Invalid, "invalid_output"));
                        break;
                    }
                    ChunkOutcome::Failed(Recovery::Fatal, class) | ChunkOutcome::Fatal(class) => {
                        end = Some((
                            if class == "cancelled" {
                                store::CANCELLED
                            } else {
                                store::FAILED
                            },
                            Some(class),
                        ));
                        break;
                    }
                }
            }
            if end.is_none() {
                let fault = miss.map(|(fault, class)| {
                    misses.push((index, fault, class));
                    fault
                });
                stopped = models.outage.note(job.task, &job.document_id, fault);
            }
        }
        if end.is_some() || stopped {
            break;
        }
        if !advanced_in_call {
            let stale = op.write(|tx| -> Result<_, LlmError> {
                if let Some(class) = chunk_staleness(&tx.query_view(), job, index, &input)? {
                    return Ok(Some(class));
                }
                store::advance_job(
                    tx,
                    &job.job_id,
                    i64::try_from(index + 1).unwrap_or(i64::MAX),
                )?;
                Ok(None)
            })?;
            if let Some(class) = stale {
                end = Some((store::FAILED, Some(class)));
                break;
            }
        }
        let done = index as u64 + 1;
        let remaining = total - done;
        let tokens = estimate(&works[index + 1..]);
        progress(Progress {
            done,
            total,
            remaining_secs: route::eta_seconds(&config, job.task, tokens, remaining),
            warming_up: false,
        });
    }
    let evaluation = job.relation_eval || job.compact_eval;
    let answered = asked - misses.len().min(asked);
    let same_class = misses
        .first()
        .map(|(.., class)| *class)
        .filter(|class| misses.iter().all(|(.., other)| other == class));
    let interrupted = end.is_some();
    let (state, class) = end.unwrap_or(match misses.last() {
        None => (store::DONE, None),
        // 判好的几组照样生效，没判成的保持原样。
        Some(_) if job.task == LlmTask::HitJudge && answered > 0 && !evaluation => {
            (store::PARTIAL, None)
        }
        Some((.., class)) if stopped => (store::FAILED, Some(*class)),
        Some(_) if answered == 0 => (store::FAILED, Some(same_class.unwrap_or("partial_output"))),
        // 评测只容忍模型自己答得不合规；服务的问题会让成绩少几块，不能当完成。
        Some(_) if evaluation && misses.iter().all(|(_, fault, _)| *fault == Fault::Invalid) => {
            (store::DONE, None)
        }
        Some(_) => (store::FAILED, Some("partial_output")),
    });
    let gaps = if misses.is_empty() || interrupted || evaluation {
        None
    } else {
        Some(job_gaps(session, job, &works, &misses, asked, |work| {
            if work.hash { &hash_template } else { &template }
        })?)
    };
    let partition = match job.task {
        LlmTask::HeaderMap => Some(ModelPartition::Header),
        LlmTask::NoteExtract | LlmTask::BlockExtract if document.is_note => {
            Some(ModelPartition::Note)
        }
        LlmTask::BlockExtract => Some(ModelPartition::Text),
        _ => None,
    };
    let publish =
        !evaluation && (state == store::DONE && misses.is_empty() || state == store::PARTIAL);
    let mentions = if !publish {
        Vec::new()
    } else {
        match partition {
            Some(ModelPartition::Header) => {
                column_mentions(&document.blocks, document.category.as_deref(), &columns)
            }
            Some(_) => to_source_mentions(&document, &mentions),
            None => Vec::new(),
        }
    };
    let revision = extract::judgement_model_revision(&config.config_id, config.tested_hlc);
    let column_hints: Vec<_> = columns
        .iter()
        .map(|column| ColumnHint {
            header_id: column.header_id.clone(),
            label: column.label.clone(),
        })
        .collect();
    let judgement_rules = models.judgement_rules(publish && job.task == LlmTask::HitJudge)?;
    let words = models.required_words(publish && job.task == LlmTask::HitJudge)?;
    let finish = |tx: &mut crate::infra::db::Tx<'_>| -> Result<(), LlmError> {
        if let Some(class) = input.stale_reason(&tx.query_view(), &job.document_id)? {
            store::end_job(tx, &job.job_id, store::FAILED, Some(class))?;
            return Ok(());
        }
        if (state == store::DONE || state == store::PARTIAL)
            && !store::job(&tx.query_view(), &job.job_id)?
                .is_some_and(|row| row.state == store::RUNNING)
        {
            return Ok(());
        }
        let planned_state = state;
        let mut state = state;
        let mut class = class;
        if publish
            && job.task == LlmTask::HitJudge
            && extract::verified_judgement_rule_task(
                &tx.query_view(),
                &job.document_id,
                document.input.generation,
                judgement_rules.as_ref().map(JudgementRules::scope),
            )? != rule_task
        {
            state = store::FAILED;
            class = Some("stale_extract");
        }
        // 非完整结果不能退役已有提及。评测、错分区任务与非实体任务仍只保存候选。
        if publish
            && let Some(partition) = partition
            && store::job(&tx.query_view(), &job.job_id)?
                .is_some_and(|current| current.state == store::RUNNING)
            && !store::newer_publication_exists(
                &tx.query_view(),
                job,
                partition == ModelPartition::Note,
            )?
        {
            let applied = extract::replace_source_mentions(
                tx,
                SourceReplacement {
                    document_id: &job.document_id,
                    parse_generation: document.input.generation,
                    partition,
                    mentions: &mentions,
                    column_hints: &column_hints,
                    collect_terms: partition == ModelPartition::Header
                        || document.category.as_deref() == Some("inventory"),
                },
                models.on_extract_commit,
            )?;
            if !applied {
                state = store::FAILED;
                class = Some("stale_ir");
            } else if partition == ModelPartition::Header {
                template_mapping::clear_reapplied_columns(
                    tx,
                    &job.document_id,
                    document.input.generation,
                    &column_hints,
                )?;
            }
        }
        if publish
            && state != store::FAILED
            && !strict_decisions.is_empty()
            && let Some(task) = &rule_task
            && !extract::apply_strict_judgements(
                tx,
                &job.document_id,
                document.input.generation,
                task,
                &revision,
                &job.job_id,
                &strict_decisions,
                &words,
                models.on_extract_commit,
            )?
        {
            state = store::FAILED;
            class = Some("stale_extract");
        }
        if publish
            && state != store::FAILED
            && !relaxed_decisions.is_empty()
            && let Some(snapshot) = relaxed_snapshot.as_ref()
        {
            let running = store::job(&tx.query_view(), &job.job_id)?
                .is_some_and(|job| job.state == store::RUNNING);
            let applied = running
                && extract::apply_relaxed_judgements(
                    tx,
                    &job.document_id,
                    snapshot,
                    &job.job_id,
                    &relaxed_decisions,
                    models.on_extract_commit,
                )?;
            if applied {
                extract::cache_relaxed_judgements(
                    tx,
                    &job.document_id,
                    snapshot,
                    &job.job_id,
                    &revision,
                    &relaxed_decisions,
                    &words,
                )?;
                for (id, verdict) in &relaxed_decisions {
                    let (config_name, model) = relaxed_by.get(id).cloned().unwrap_or_default();
                    let (label, state) = match verdict {
                        RelaxVerdict::True => ("true", "accepted"),
                        RelaxVerdict::False => ("false", "rejected"),
                        RelaxVerdict::Uncertain => ("uncertain", "accepted"),
                    };
                    store::insert_candidate(
                        tx,
                        &CandidateRow {
                            candidate_id: uuid_v7().map_err(|_| SqlError::row_shape(0))?,
                            job_id: job.job_id.clone(),
                            call_id: String::new(),
                            document_id: job.document_id.clone(),
                            task: job.task,
                            kind: "hit_judgement".into(),
                            label: label.into(),
                            value: id.clone(),
                            block_id: None,
                            offset: None,
                            length: None,
                            evidence: None,
                            from_text: None,
                            to_text: None,
                            state: state.into(),
                            reason: None,
                            config_name,
                            model,
                            template: template.version(),
                        },
                    )?;
                }
            }
            let count = |want| {
                relaxed_decisions
                    .iter()
                    .filter(|(_, verdict)| *verdict == want)
                    .count() as u64
            };
            let detail = relaxed_judgement_detail(job)
                .label("state", if applied { "applied" } else { "skipped" });
            tx.set_detail(if applied {
                detail
                    .count("true_count", count(RelaxVerdict::True))
                    .count("false_count", count(RelaxVerdict::False))
                    .count("uncertain_count", count(RelaxVerdict::Uncertain))
            } else {
                detail
            });
            if running && !applied {
                state = store::FAILED;
                class = Some("stale_extract");
            }
        }
        if publish && state == store::DONE && job.task == LlmTask::HeaderMap && document.complete {
            let candidates = store::candidates_of_job(&tx.query_view(), &job.job_id)?;
            // 样例不合格的类型仍是本次模型判断。换表复用时按新样例再核对。
            let labels = candidates
                .iter()
                .filter(|c| {
                    c.kind == "column"
                        && !c.call_id.is_empty()
                        && (c.state == "accepted" || c.reason.as_deref() == Some("sample_mismatch"))
                })
                .filter_map(|c| Some((c.block_id.as_deref()?, c.label.as_str())))
                .collect();
            for table in works.iter().filter_map(|work| work.header.as_ref()) {
                table.cache(tx, &revision, &template.version(), &labels)?;
            }
        }
        if class == Some("stale_extract") {
            tx.set_detail(relaxed_judgement_detail(job).label("state", "skipped"));
        }
        // 写入时才发现资料或抽取变了的，整份作废，不留“判了几处”。
        if let Some(gaps) = gaps.as_ref().filter(|_| state == planned_state) {
            gaps::save(tx, &job.job_id, Some((gaps, &models.configs)))?;
        }
        let ended = store::end_job(
            tx,
            &job.job_id,
            state,
            class.filter(|_| state == store::FAILED),
        )?;
        if ended && class == Some("stale_extract") {
            extract::request_judgement_refresh(tx, &job.document_id)?;
        }
        Ok(())
    };
    if publish && (!strict_decisions.is_empty() || !relaxed_decisions.is_empty()) {
        // 长操作的中间写不追加事件；判真发布因此单独用带审计的写事务。
        session.db.write(
            OpSpec::new(AuditAction::LlmQueueChange, session.via)
                .target(session.id.clone())
                .detail(relaxed_judgement_detail(job)),
            finish,
        )?;
    } else {
        op.write(finish)?;
    }
    job_result(session, &job.job_id, models)
}

/// 没答好的部分。命中判断按处数算，另数出答得不合规的各试过几轮。
fn job_gaps<'t>(
    session: &ProjectSession,
    job: &JobRow,
    works: &[Work],
    misses: &[(usize, Fault, &'static str)],
    asked: usize,
    template: impl Fn(&Work) -> &'t Template,
) -> Result<LlmJobGaps, LlmError> {
    let judging = job.task == LlmTask::HitJudge;
    let missed: HashSet<_> = misses.iter().map(|(index, ..)| *index).collect();
    let mut hits = (0, 0);
    let mut rounds = Vec::new();
    if judging {
        for (index, work) in works.iter().enumerate() {
            if index < asked && !missed.contains(&index) {
                hits.0 += work.judged.len();
            } else {
                hits.1 += work.judged.len();
            }
        }
        for (index, ..) in misses
            .iter()
            .filter(|(_, fault, _)| *fault == Fault::Invalid)
        {
            let work = &works[*index];
            let input = input_digest(template(work), &work.user);
            rounds.push(
                session
                    .db
                    .read(|view| store::invalid_rounds(view, &job.document_id, &input))
                    .map_err(db_error)?,
            );
        }
    }
    Ok(gaps::Tally {
        task: job.task,
        total: works.len(),
        answered: asked - misses.len(),
        faults: &misses
            .iter()
            .map(|(_, fault, _)| *fault)
            .collect::<Vec<_>>(),
        hits: judging.then_some(hits),
        rounds: &rounds,
    }
    .gaps())
}

/// 一次调用的输入（系统提示加用户消息）的摘要。
fn input_digest(template: &Template, user: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(template.system.as_bytes());
    hasher.update([0]);
    hasher.update(user.as_bytes());
    hex(&hasher.finalize())
}

fn relaxed_judgement_detail(job: &JobRow) -> AuditDetail {
    AuditDetail::new()
        .label("op", "relaxed_judgement")
        .id("document_id", &job.document_id)
        .id("job_id", &job.job_id)
}

/// 只从已校验输出收集坐标和实际调用的来源，不保留模型给的值作为提及原文。
struct ChunkMention {
    block_id: String,
    offset: u32,
    length: u32,
    kind: clairmap_contracts::ontology::EntityType,
    template: String,
    template_version: u32,
    model: String,
    tier: String,
}

fn to_source_mentions(document: &Document, mentions: &[ChunkMention]) -> Vec<SourceMention> {
    let blocks: HashMap<_, _> = document
        .blocks
        .iter()
        .map(|b| (b.block_id.as_str(), b))
        .collect();
    mentions
        .iter()
        .filter_map(|m| {
            let block = blocks.get(m.block_id.as_str())?;
            if matches!(block.kind, BlockKind::TableCell { .. }) {
                return None; // 表格单元格由固定的表头分区拥有。
            }
            // 分块的输入先 trim，再按字符截断；候选是字符坐标，IR 提及用原文的 UTF-8 字节坐标。
            let text = block.text.trim_start();
            let prefix = block.text.len() - text.len();
            let mut chars = text.char_indices();
            let (start, _) = chars.nth(m.offset as usize)?;
            let end = chars
                .nth(m.length.checked_sub(1)? as usize)
                .map_or(text.len(), |(at, _)| at);
            Some(SourceMention {
                block_seq: block.seq,
                block_id: m.block_id.clone(),
                span: Span {
                    start: u32::try_from(prefix + start).ok()?,
                    end: u32::try_from(prefix + end).ok()?,
                },
                kind: m.kind,
                column: None,
                template: m.template.clone(),
                template_version: m.template_version,
                model: m.model.clone(),
                tier: m.tier.clone(),
            })
        })
        .collect()
}

struct MappedColumn {
    header_id: String,
    label: String,
    template: &'static str,
    template_version: u32,
    model: String,
    tier: String,
}

/// 缺少旧分析输出时，枚举该词典类型下可通过列核对的映射，并走实际的表头发布路径。
pub(crate) fn replay_dictionary_headers(blocks: &[TextBlock], label: &str) -> Vec<SourceMention> {
    let columns: Vec<_> = template_mapping::tables(blocks)
        .into_iter()
        .flat_map(|table| {
            table
                .header
                .iter()
                .filter(|header| table.check(header, label).is_ok())
                .map(|header| MappedColumn {
                    header_id: header.block_id.clone(),
                    label: label.to_owned(),
                    template: "header_map",
                    template_version: 0,
                    model: String::new(),
                    tier: String::new(),
                })
                .collect::<Vec<_>>()
        })
        .collect();
    column_mentions(blocks, None, &columns)
}

fn column_mentions(
    blocks: &[TextBlock],
    category: Option<&str>,
    columns: &[MappedColumn],
) -> Vec<SourceMention> {
    use clairmap_contracts::ontology::EntityType as E;
    #[derive(Default)]
    struct RowRoles {
        host: u32,
        account: u32,
        credential: u32,
    }
    impl RowRoles {
        fn paired(&self, kind: E) -> bool {
            self.account == 1
                && match kind {
                    E::Account => self.host == 1 || self.credential == 1,
                    E::Credential => self.credential == 1,
                    _ => false,
                }
        }
    }

    let wanted: HashMap<_, _> = columns.iter().map(|c| (c.header_id.as_str(), c)).collect();
    let physical: HashMap<_, _> = blocks
        .iter()
        .filter_map(|b| {
            let BlockKind::TableCell { row: 0, column, .. } = b.kind else {
                return None;
            };
            Some(((b.parent_seq?, column), *wanted.get(b.block_id.as_str())?))
        })
        .collect();
    let role_columns: HashMap<_, _> = blocks
        .iter()
        .filter_map(|b| {
            let BlockKind::TableCell {
                row: 0,
                column,
                row_span: 1,
                col_span: 1,
            } = b.kind
            else {
                return None;
            };
            let slot = (b.parent_seq?, column);
            let role = clairmap_rules::engine::access_header_type(&b.text)
                .or_else(|| extract::column_candidate_type(&physical.get(&slot)?.label))?;
            matches!(role, E::Host | E::Account | E::Credential).then_some((slot, role))
        })
        .collect();
    let mut roles = HashMap::<_, RowRoles>::new();
    let mut samples = HashMap::<_, Vec<(u32, bool)>>::new();
    for b in blocks {
        let BlockKind::TableCell {
            row: row @ 1..,
            column,
            row_span: 1,
            col_span: 1,
        } = b.kind
        else {
            continue;
        };
        let Some(table) = b.parent_seq else { continue };
        let value = b.text.trim();
        if let Some(&role) = role_columns.get(&(table, column)) {
            match role {
                E::Host if extract::column_value_fits("host", value) => {
                    roles.entry((table, row)).or_default().host += 1;
                }
                E::Account if model_shape_fits(role, value) => {
                    roles.entry((table, row)).or_default().account += 1;
                }
                E::Credential if model_shape_fits(role, value) => {
                    roles.entry((table, row)).or_default().credential += 1;
                }
                _ => {}
            }
        }
        if !value.is_empty()
            && let Some(kind) = physical
                .get(&(table, column))
                .and_then(|c| extract::column_access_type(&c.label))
        {
            let sample = samples.entry((table, column)).or_default();
            if sample.len() < 8 {
                sample.push((b.seq, model_shape_fits(kind, value)));
            }
        }
    }
    blocks
        .iter()
        .filter_map(|b| {
            let BlockKind::TableCell {
                row: row @ 1..,
                column,
                row_span: 1,
                col_span: 1,
            } = b.kind
            else {
                return None;
            };
            let table = b.parent_seq?;
            let mapping = physical.get(&(table, column))?;
            let kind = extract::column_candidate_type(&mapping.label)?;
            if !extract::column_value_fits(&mapping.label, &b.text) {
                return None;
            }
            let consistency = samples.get(&(table, column)).and_then(|sample| {
                let (good, total) = sample
                    .iter()
                    .filter(|(seq, _)| *seq != b.seq)
                    .fold((0, 0), |(good, total), (_, fits)| {
                        (good + u32::from(*fits), total + 1)
                    });
                (total >= 2).then_some(good as f32 / total as f32)
            });
            let start = b.text.len() - b.text.trim_start().len();
            Some(SourceMention {
                block_seq: b.seq,
                block_id: b.block_id.clone(),
                span: Span {
                    start: u32::try_from(start).ok()?,
                    end: u32::try_from(b.text.trim_end().len()).ok()?,
                },
                kind,
                column: Some(ColumnSource {
                    header_id: mapping.header_id.clone(),
                    label: mapping.label.clone(),
                    signals: ModelColumnSignals {
                        consistency,
                        paired: roles
                            .get(&(table, row))
                            .is_some_and(|roles| roles.paired(kind)),
                        classified: matches!(category, Some("inventory" | "configuration")),
                        ..ModelColumnSignals::default()
                    },
                }),
                template: mapping.template.into(),
                template_version: mapping.template_version,
                model: mapping.model.clone(),
                tier: mapping.tier.clone(),
            })
        })
        .collect()
}

fn tier_label(config: &ConfigRow) -> String {
    config.tier.map_or_else(
        || "unknown".into(),
        |tier| {
            format!(
                "{tier}{}",
                config.resource_level.map_or("", |level| level.label())
            )
        },
    )
}

/// 本地复用只记队列审计（不伪造网络调用）；候选与进度放在同一事务。
fn reuse_header(
    session: &ProjectSession,
    job: &JobRow,
    index: usize,
    input: &Input,
    table: &Table,
    items: &[Grounded],
    config: &ConfigRow,
) -> Result<Option<Vec<MappedColumn>>, LlmError> {
    let mut columns = Vec::new();
    let mut rows = Vec::new();
    let (name, revision, config_name, model, tier, operation) = if table.reused_model {
        let header = template::template(LlmTask::HeaderMap, &route::config_profile(config));
        (
            "header_map",
            header.revision,
            config.name.as_str(),
            config.model.as_str(),
            tier_label(config),
            "header_cache_reuse",
        )
    } else {
        (
            "header_template",
            1,
            "",
            "",
            String::new(),
            "header_template_reuse",
        )
    };
    let version = format!("{name}@{revision}");
    for item in items {
        let reason = item.reason.or_else(|| {
            (extract::column_access_type(&item.label).is_some()
                && !route::access_columns_admitted(config))
            .then_some("column_capability_not_admitted")
        });
        if reason.is_none()
            && let Ok(h) = table.check_candidate(&item.value, item.block_id.as_deref(), &item.label)
        {
            columns.push(MappedColumn {
                header_id: h.block_id.clone(),
                label: item.label.clone(),
                template: name,
                template_version: revision,
                model: model.into(),
                tier: tier.clone(),
            });
        }
        rows.push(CandidateRow {
            candidate_id: uuid_v7().map_err(|_| LlmError::Db("无法生成列候选 ID".into()))?,
            job_id: job.job_id.clone(),
            call_id: String::new(),
            document_id: job.document_id.clone(),
            task: job.task,
            kind: item.kind.to_string(),
            label: item.label.clone(),
            value: item.value.clone(),
            block_id: item.block_id.clone(),
            offset: item.offset.map(i64::from),
            length: item.length.map(i64::from),
            evidence: item.evidence.clone(),
            from_text: None,
            to_text: None,
            state: if reason.is_none() {
                "accepted"
            } else {
                "rejected"
            }
            .into(),
            reason: reason.map(str::to_string),
            config_name: config_name.into(),
            model: model.into(),
            template: version.clone(),
        });
    }
    let spec = OpSpec::new(AuditAction::LlmQueueChange, session.via)
        .target(session.id.clone())
        .detail(
            AuditDetail::new()
                .label("op", operation)
                .id("job_id", &job.job_id)
                .count("chunk", index as u64)
                .count("accepted", columns.len() as u64)
                .count("rejected", (rows.len() - columns.len()) as u64),
        );
    Ok(session.db.write(spec, |tx| -> Result<_, LlmError> {
        if chunk_staleness(&tx.query_view(), job, index, input)?.is_some() {
            return Ok(None);
        }
        for row in &rows {
            store::insert_candidate(tx, row)?;
        }
        store::advance_job(
            tx,
            &job.job_id,
            i64::try_from(index + 1).unwrap_or(i64::MAX),
        )?;
        Ok(Some(columns))
    })?)
}

#[derive(Default)]
struct ChunkResult {
    mentions: Vec<ChunkMention>,
    columns: Vec<MappedColumn>,
    judge_verdict: Option<RelaxVerdict>,
}

enum ChunkOutcome {
    Deferred,
    Done(ChunkResult),
    Invalid,
    RejectedMode,
    /// 调用失败：怎么办，与错误类别。
    Failed(Recovery, &'static str),
    Fatal(&'static str),
}

/// 写回时在同一快照复核队列位置、资料可见性和 IR 代次；块 ID 不代表资料生命周期。
fn chunk_staleness(
    view: &Query<'_>,
    job: &JobRow,
    index: usize,
    input: &Input,
) -> Result<Option<&'static str>, SqlError> {
    if !store::job(view, &job.job_id)?.is_some_and(|row| {
        row.state == store::RUNNING && usize::try_from(row.chunks_done) == Ok(index)
    }) {
        return Ok(Some("cancelled"));
    }
    input.stale_reason(view, &job.document_id)
}

/// 一块的一次调用（见模块说明的 1–3 步）。
#[allow(clippy::too_many_arguments)]
fn call_chunk(
    session: &ProjectSession,
    op: &OpHandle<'_>,
    models: &Models<'_>,
    config: &ConfigRow,
    target: &Target<'_>,
    mode: StructuredMode,
    template: &Template,
    job: &JobRow,
    index: usize,
    attempt: i64,
    work: &Work,
    watch: &CancelWatch<'_>,
    input: &Input,
    rule_task: Option<&str>,
    relaxed: bool,
    deadline: Option<Instant>,
) -> Result<ChunkOutcome, LlmError> {
    use super::dispatch::{Dispatch, Lane};
    let global = models.global;
    let dispatch = Dispatch::new(global, &config.config_id, config.concurrency, session.via)?;
    let permit = dispatch.acquire(Lane::Background, deadline, &|| watch.check())?;
    let Some(permit) = permit else {
        return Ok(if watch.check_with_interval(Duration::ZERO) {
            ChunkOutcome::Fatal("cancelled")
        } else {
            ChunkOutcome::Deferred
        });
    };
    let current = global
        .read(|view| super::store::global::by_name(view, &config.name))
        .map_err(db_error)?;
    if !current.is_some_and(|row| {
        row.config_id == config.config_id
            && row.tested_hlc == config.tested_hlc
            && (!models.automatic || row.is_default && eligible_model(&row))
    }) {
        return Ok(ChunkOutcome::Fatal("configuration_changed"));
    }
    let call_id = uuid_v7().map_err(|error| LlmError::Db(error.to_string()))?;
    let version = template.version();
    let mut profile = route::config_profile(config);
    profile.max_tokens = route::output_token_limit(config.tier, job.task);
    let params = protocol::params_summary_for_ir(
        mode,
        profile.max_tokens,
        target.thinking,
        input.generation,
    );
    let input_sha256 = input_digest(template, &work.user);
    let protocol_text = config::protocol_text(config);
    let kind_text = text(&config.kind);
    let judgement_rules = models.judgement_rules(rule_task.is_some())?;
    if let Some(class) = op.write(|tx| -> Result<_, LlmError> {
        let view = tx.query_view();
        if let Some(class) = chunk_staleness(&view, job, index, input)? {
            return Ok(Some(class));
        }
        if let Some(expected) = rule_task
            && extract::verified_judgement_rule_task(
                &view,
                &job.document_id,
                input.generation,
                judgement_rules.as_ref().map(JudgementRules::scope),
            )?
            .as_deref()
                != Some(expected)
        {
            return Ok(Some("stale_extract"));
        }
        store::insert_call(
            tx,
            &NewCall {
                call_id: &call_id,
                job_id: &job.job_id,
                chunk: i64::try_from(index).unwrap_or(i64::MAX),
                attempt,
                config_name: &config.name,
                protocol: &protocol_text,
                model: &config.model,
                kind: &kind_text,
                template: &version,
                params: &params,
                input_sha256: &input_sha256,
                request: &work.user,
            },
        )?;
        Ok(None)
    })? {
        return Ok(ChunkOutcome::Fatal(class));
    }
    let started = Instant::now();
    // 连接前及 TLS 握手后各强制查一次，读流才按秒限频。
    let initial_checks = Cell::new(0u8);
    let cancelled = || {
        let calls = initial_checks.get();
        initial_checks.set(calls.saturating_add(1));
        watch.check_with_interval(if calls < 2 {
            Duration::ZERO
        } else {
            Duration::from_secs(1)
        })
    };
    let answer = exchange::ask(
        target,
        Purpose::ProjectData,
        mode,
        template,
        &work.user,
        profile,
        &cancelled,
    );
    if matches!(
        &answer,
        Err(client::CallError::Http {
            error: super::net::http::HttpError::Busy { status: 429, .. },
            ..
        })
    ) {
        dispatch.rate_limited()?;
    }
    drop(permit);
    let duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
    let audit_detail = |status: &'static str,
                        address: Option<&'static str>,
                        tokens: (Option<u64>, Option<u64>)| {
        let mut detail = details::llm_call(
            &config.name,
            config::kind_label(config.kind),
            address,
            status,
        )
        .id("job_id", &job.job_id)
        .count("chunk", index as u64)
        .count("attempt", attempt as u64);
        if let Some(tokens) = tokens.0 {
            detail = detail.count("prompt_tokens", tokens);
        }
        if let Some(tokens) = tokens.1 {
            detail = detail.count("output_tokens", tokens);
        }
        detail
    };
    let spec = |status, address, tokens| {
        OpSpec::new(AuditAction::LlmCall, session.via)
            .target(session.id.clone())
            .detail(audit_detail(status, address, tokens))
    };
    match answer {
        Err(error) => {
            let class = error.class();
            let address = error.address().map(gate::class_label);
            let status = if error.is_cancelled() {
                "cancelled"
            } else {
                "error"
            };
            let stale_class = Cell::new(None);
            let finish = |tx: &mut crate::infra::db::Tx<'_>| -> Result<(), LlmError> {
                let stale = chunk_staleness(&tx.query_view(), job, index, input)?;
                stale_class.set(stale);
                if stale.is_some() {
                    tx.set_detail(audit_detail("cancelled", address, (None, None)));
                }
                store::finish_call(
                    tx,
                    &call_id,
                    &store::CallEnd {
                        status: if stale.is_some() { "cancelled" } else { status },
                        address_class: address,
                        output: None,
                        error_class: stale.or(Some(class)),
                        prompt_tokens: None,
                        output_tokens: None,
                        duration_ms,
                    },
                )?;
                Ok(())
            };
            if let super::client::CallError::Gate(gate_error) = error
                && gate_error.is_denial()
            {
                // 闸门拒绝：审计结果 `denied`（写入口按错误的 outcome 记），调用记录另行收尾。
                let denied = session.db.write(
                    spec(status, address, (None, None)),
                    |_| -> Result<(), LlmError> {
                        Err(LlmError::Denied {
                            class: gate_error.class(),
                            message: gate_error.message(),
                        })
                    },
                );
                if let Err(crate::infra::db::WriteError::Audit(error)) = denied {
                    return Err(LlmError::Db(error.to_string()));
                }
                op.write(finish)?;
            } else {
                session
                    .db
                    .write_recording_failure(spec(status, address, (None, None)), finish)?;
            }
            if let Some(class) = stale_class.get() {
                return Ok(ChunkOutcome::Fatal(class));
            }
            if mode != StructuredMode::StrictParse && exchange::rejected_mode(error) {
                return Ok(ChunkOutcome::RejectedMode);
            }
            Ok(if error.is_cancelled() {
                ChunkOutcome::Fatal("cancelled")
            } else {
                ChunkOutcome::Failed(error.recovery(), class)
            })
        }
        Ok(Answer {
            called,
            mode: _,
            value,
            invalid,
        }) => {
            let address = gate::class_label(called.address);
            let tokens = (
                called.completion.prompt_tokens,
                called.completion.output_tokens,
            );
            let output: String = called.completion.text.chars().take(OUTPUT_KEEP).collect();
            let grounded: Vec<Grounded> = match &value {
                None => Vec::new(),
                Some(value) => match job.task {
                    LlmTask::Classify => ground::classification(value),
                    LlmTask::HitJudge => Vec::new(),
                    LlmTask::HeaderMap => work
                        .header
                        .as_ref()
                        .map(|table| table.ground(value))
                        .unwrap_or_default(),
                    LlmTask::NoteExtract | LlmTask::BlockExtract => {
                        let blocks = work
                            .chunk
                            .as_ref()
                            .map(|chunk| chunk.blocks.as_slice())
                            .unwrap_or_default();
                        ground::extraction(blocks, value)
                    }
                },
            };
            let status = if value.is_some() {
                "ok"
            } else {
                "invalid_output"
            };
            let mut rows = Vec::new();
            let mut result = ChunkResult::default();
            let tier = tier_label(config);
            let template_name = version
                .split_once('@')
                .map_or(version.as_str(), |(name, _)| name);
            for mut item in grounded {
                if item.kind == "column"
                    && item.accepted()
                    && let Some(table) = &work.header
                {
                    let checked = if extract::column_access_type(&item.label).is_some()
                        && !route::access_columns_admitted(config)
                        && !job.compact_eval
                    {
                        Err("column_capability_not_admitted")
                    } else {
                        table.check_candidate(&item.value, item.block_id.as_deref(), &item.label)
                    };
                    match checked {
                        Ok(h) => result.columns.push(MappedColumn {
                            header_id: h.block_id.clone(),
                            label: item.label.clone(),
                            template: "header_map",
                            template_version: template.revision,
                            model: config.model.clone(),
                            tier: tier.clone(),
                        }),
                        Err(reason) if !job.relation_eval && !job.compact_eval => {
                            item.reason = Some(reason);
                        }
                        Err(_) => {}
                    }
                }
                if let (Some(chunk), Some(offset)) = (&work.chunk, &mut item.offset) {
                    *offset = offset.saturating_add(chunk.start);
                }
                if item.kind == "entity"
                    && item.accepted()
                    && let (Some(block_id), Some(offset), Some(length), Some(kind)) = (
                        item.block_id.as_ref(),
                        item.offset,
                        item.length,
                        crate::infra::db::parse_enum(&item.label),
                    )
                {
                    result.mentions.push(ChunkMention {
                        block_id: block_id.clone(),
                        offset,
                        length,
                        kind,
                        template: template_name.to_owned(),
                        template_version: template.revision,
                        model: config.model.clone(),
                        tier: tier.clone(),
                    });
                }
                rows.push(CandidateRow {
                    candidate_id: uuid_v7().map_err(|error| LlmError::Db(error.to_string()))?,
                    job_id: job.job_id.clone(),
                    call_id: call_id.clone(),
                    document_id: job.document_id.clone(),
                    task: job.task,
                    kind: item.kind.to_string(),
                    label: item.label,
                    value: item.value,
                    block_id: item.block_id,
                    offset: item.offset.map(i64::from),
                    length: item.length.map(i64::from),
                    evidence: item.evidence,
                    from_text: item.from,
                    to_text: item.to,
                    state: if item.reason.is_none() {
                        "accepted"
                    } else {
                        "rejected"
                    }
                    .to_string(),
                    reason: item.reason.map(str::to_string),
                    config_name: config.name.clone(),
                    model: config.model.clone(),
                    template: version.clone(),
                });
            }
            if job.task == LlmTask::HitJudge
                && let Some(verdict) = value.as_ref().and_then(|v| v["j"].as_str())
            {
                result.judge_verdict = Some(match verdict {
                    "t" => RelaxVerdict::True,
                    "f" => RelaxVerdict::False,
                    _ => RelaxVerdict::Uncertain,
                });
                let label = match verdict {
                    "t" => "true",
                    "f" => "false",
                    _ => "uncertain",
                };
                // 放宽候选的结果仅在抽取模块的终态事务中发布，不借用 L0 的排序提示表。
                for id in work.judged.iter().filter(|_| !relaxed) {
                    rows.push(CandidateRow {
                        candidate_id: uuid_v7()
                            .map_err(|_| LlmError::Db("无法生成判断记录 ID".into()))?,
                        job_id: job.job_id.clone(),
                        call_id: call_id.clone(),
                        document_id: job.document_id.clone(),
                        task: job.task,
                        kind: "hit_judgement".into(),
                        label: label.into(),
                        value: id.clone(),
                        block_id: None,
                        offset: None,
                        length: None,
                        evidence: None,
                        from_text: None,
                        to_text: None,
                        state: "accepted".into(),
                        reason: None,
                        config_name: config.name.clone(),
                        model: config.model.clone(),
                        template: version.clone(),
                    });
                }
            }
            let spec = spec(status, Some(address), tokens);
            let stale = session.db.write(spec, |tx| -> Result<_, LlmError> {
                if let Some(class) = chunk_staleness(&tx.query_view(), job, index, input)? {
                    tx.set_detail(audit_detail("cancelled", Some(address), (None, None)));
                    store::finish_call(
                        tx,
                        &call_id,
                        &store::CallEnd {
                            status: "cancelled",
                            address_class: Some(address),
                            output: None,
                            error_class: Some(class),
                            prompt_tokens: None,
                            output_tokens: None,
                            duration_ms,
                        },
                    )?;
                    return Ok(Some(class));
                }
                store::finish_call(
                    tx,
                    &call_id,
                    &store::CallEnd {
                        status,
                        address_class: Some(address),
                        output: Some(&output),
                        error_class: invalid,
                        prompt_tokens: tokens.0.and_then(|n| i64::try_from(n).ok()),
                        output_tokens: tokens.1.and_then(|n| i64::try_from(n).ok()),
                        duration_ms,
                    },
                )?;
                for row in &rows {
                    store::insert_candidate(tx, row)?;
                }
                if value.is_some() {
                    store::advance_job(
                        tx,
                        &job.job_id,
                        i64::try_from(index + 1).unwrap_or(i64::MAX),
                    )?;
                }
                Ok(None)
            })?;
            if let Some(class) = stale {
                return Ok(ChunkOutcome::Fatal(class));
            }
            Ok(if value.is_some() {
                ChunkOutcome::Done(result)
            } else {
                ChunkOutcome::Invalid
            })
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

// ---------------------------------------------------------------------------------------------
// 结果与比对
// ---------------------------------------------------------------------------------------------

/// 候选的比对键：种类、类型、规范化的值。
fn candidate_key(row: &CandidateRow) -> (String, String, String) {
    let value: String = row
        .value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    (row.kind.clone(), row.label.clone(), value)
}

pub(crate) fn candidate_view(row: CandidateRow) -> LlmCandidate {
    let (value, mention_id) = if row.kind == "hit_judgement" {
        (None, Some(row.value))
    } else {
        (Some(row.value), None)
    };
    LlmCandidate {
        candidate_id: row.candidate_id,
        task: row.task,
        kind: row.kind,
        label: row.label,
        value,
        mention_id,
        block_id: row.block_id,
        offset: row.offset.and_then(|n| u32::try_from(n).ok()),
        length: row.length.and_then(|n| u32::try_from(n).ok()),
        evidence: row.evidence,
        from: row.from_text,
        to: row.to_text,
        state: row.state,
        reason: row.reason,
        config: row.config_name,
        model: row.model,
        template: row.template,
        job_id: row.job_id,
    }
}

/// 任务的视图（剩余时间按配置测得的速度估）。
pub(crate) fn job_view(
    job: &JobRow,
    configs: &[ConfigRow],
    gaps: Option<LlmJobGaps>,
) -> LlmJobView {
    let config_name = job
        .config_name
        .clone()
        .or_else(|| job.pinned_config.clone())
        .or_else(|| {
            route::choose_for_scope(configs, job.task, None, None, job.bulk_scope)
                .ok()
                .map(|config| config.name.clone())
        })
        .unwrap_or_default();
    let open = job.state == store::QUEUED || job.state == store::RUNNING;
    let eta_seconds = if open {
        configs
            .iter()
            .find(|config| config.name == config_name)
            .and_then(|config| {
                let total = job.chunks_total.max(1) as u64;
                // 排队任务会从头开始，暂停前的进度只供回执与提示使用。
                let remaining = if job.state == store::QUEUED {
                    total
                } else {
                    total.saturating_sub(job.chunks_done.max(0) as u64)
                };
                let tokens = (job.est_tokens.max(0) as u64).saturating_mul(remaining) / total;
                route::eta_seconds(config, job.task, tokens, remaining)
            })
    } else {
        None
    };
    LlmJobView {
        job_id: job.job_id.clone(),
        task: job.task,
        document_id: job.document_id.clone(),
        state: job.state.clone(),
        priority: priority_of(job.priority),
        config: config_name,
        chunks_total: u32::try_from(job.chunks_total).unwrap_or(u32::MAX),
        chunks_done: u32::try_from(job.chunks_done).unwrap_or(u32::MAX),
        eta_seconds,
        error: job.error_class.clone(),
        gaps,
        created_at: rfc3339_hlc(job.created_hlc),
    }
}

fn job_result(
    session: &ProjectSession,
    job_id: &str,
    models: &Models<'_>,
) -> Result<LlmJobResult, LlmError> {
    let (job, gaps, rows, (calls, output_tokens), previous) = session
        .db
        .read(|view| {
            let job = store::job(view, job_id)?.ok_or(crate::infra::db::SqlError::row_shape(0))?;
            let current = Input::current(view, &job.document_id)?;
            let readable = match &current {
                Some(input) => lifecycle::readable(view, &job, input)?,
                None => false,
            };
            // 整份没发布的，答好的几块也没生效：不列、不计数，由 `gaps` 说明。
            let rows = if readable && job.state != store::FAILED {
                store::candidates_of_job(view, job_id)?
            } else {
                Vec::new()
            };
            let calls = store::call_totals(view, job_id)?;
            let previous = if readable && job.state == store::DONE {
                let input = current.as_ref().ok_or_else(|| SqlError::row_shape(0))?;
                match store::latest_job_for(view, &job.document_id, job.task, Some(job_id), true)? {
                    Some(previous)
                        if previous.state == store::DONE
                            && lifecycle::readable(view, &previous, input)? =>
                    {
                        let rows = store::candidates_of_job(view, &previous.job_id)?;
                        Some((previous, rows))
                    }
                    _ => None,
                }
            } else {
                None
            };
            let gaps = gaps::of(view, &job)?;
            Ok((job, gaps, rows, calls, previous))
        })
        .map_err(db_error)?;
    let comparison = previous.map(|(previous, previous_rows)| {
        let now: BTreeSet<_> = rows
            .iter()
            .filter(|row| row.state == "accepted")
            .map(candidate_key)
            .collect();
        let before: BTreeSet<_> = previous_rows
            .iter()
            .filter(|row| row.state == "accepted")
            .map(candidate_key)
            .collect();
        LlmRunComparison {
            previous_job_id: previous.job_id,
            previous_template: previous.template.unwrap_or_default(),
            same: u32::try_from(now.intersection(&before).count()).unwrap_or(u32::MAX),
            added: u32::try_from(now.difference(&before).count()).unwrap_or(u32::MAX),
            removed: u32::try_from(before.difference(&now).count()).unwrap_or(u32::MAX),
        }
    });
    let accepted = rows
        .iter()
        .filter(|row| {
            row.state == "accepted" && (row.kind != "hit_judgement" || row.label == "true")
        })
        .count();
    let rejected = rows
        .iter()
        .filter(|row| {
            if row.kind == "hit_judgement" {
                row.label == "false"
            } else {
                row.state != "accepted"
            }
        })
        .count();
    let uncertain = rows
        .iter()
        .filter(|row| row.kind == "hit_judgement" && row.label == "uncertain")
        .count();
    Ok(LlmJobResult {
        advice: None,
        job: job_view(&job, &models.configs, gaps),
        accepted: u32::try_from(accepted).unwrap_or(u32::MAX),
        rejected: u32::try_from(rejected).unwrap_or(u32::MAX),
        uncertain: u32::try_from(uncertain).unwrap_or(u32::MAX),
        calls: u32::try_from(calls).unwrap_or(u32::MAX),
        output_tokens,
        candidates: rows.into_iter().map(candidate_view).collect(),
        comparison,
    })
}

// ---------------------------------------------------------------------------------------------
// 命令入口
// ---------------------------------------------------------------------------------------------

/// `llm run`：入队，然后（除非 `--enqueue-only` 或队列已暂停）消费到队列空。
pub(crate) fn run(
    session: &ProjectSession,
    models: &Models<'_>,
    params: &LlmRunParams,
    progress: &(dyn Fn(Progress) + Sync),
) -> Result<LlmRunReport, LlmError> {
    let budget = params.budget.as_deref().map(budget_duration).transpose()?;
    if budget.is_some() && (!params.all || params.enqueue_only) {
        return Err(LlmError::Usage(
            "时间预算只用于处理全部资料，且必须同时消费队列".into(),
        ));
    }
    let enqueued = enqueue(session, models, params)?;
    let paused = session.db.read(store::paused).map_err(db_error)?;
    let mut results = Vec::new();
    let mut busy = false;
    let mut budget_exhausted = false;
    if !params.enqueue_only && !paused && !models.configs.is_empty() {
        let consumed = consume_with_refresh(session, models, budget, progress)?;
        results = consumed.results;
        busy = consumed.busy;
        budget_exhausted = consumed.budget_exhausted;
    }
    let report = queue_report(session, models, false, 0)?;
    let remaining = u32::try_from(report.jobs.len()).unwrap_or(u32::MAX);
    Ok(LlmRunReport {
        enqueued: u32::try_from(enqueued.jobs.len()).unwrap_or(u32::MAX),
        skipped: enqueued.skipped,
        results,
        paused: report.paused,
        remaining,
        eta_seconds: report.eta_seconds,
        busy,
        budget_exhausted,
        stopped: models.outage.report(remaining),
    })
}

/// `llm queue`：没结束的任务（`all` 时另带最近 50 个已结束的）。
pub(crate) fn queue_report(
    session: &ProjectSession,
    models: &Models<'_>,
    all: bool,
    changed: u32,
) -> Result<LlmQueueReport, LlmError> {
    let (paused, open, recent) = session
        .db
        .read(|view| {
            let recent = if all {
                store::recent_jobs(view, 50)?
            } else {
                Vec::new()
            };
            let recent = recent
                .into_iter()
                .filter(|job| job.state != store::QUEUED && job.state != store::RUNNING)
                .map(|job| Ok((gaps::of(view, &job)?, job)))
                .collect::<Result<Vec<_>, SqlError>>()?;
            Ok((store::paused(view)?, store::open_jobs(view)?, recent))
        })
        .map_err(db_error)?;
    let mut jobs: Vec<LlmJobView> = open
        .iter()
        .map(|job| job_view(job, &models.configs, None))
        .collect();
    let eta_seconds = if jobs.is_empty() {
        None
    } else {
        jobs.iter()
            .map(|job| job.eta_seconds)
            .try_fold(0u64, |sum, eta| eta.map(|eta| sum + eta))
    };
    for (gaps, job) in recent {
        jobs.push(job_view(&job, &models.configs, gaps));
    }
    Ok(LlmQueueReport {
        paused,
        jobs,
        changed,
        eta_seconds,
        stopped: None,
    })
}

/// `llm queue-pause` / `queue-resume`：改队列开关（审计 `op=pause` / `resume`）。返回是否改变。
pub(crate) fn set_paused(session: &ProjectSession, paused: bool) -> Result<bool, LlmError> {
    let current = session.db.read(store::paused).map_err(db_error)?;
    if current == paused {
        return Ok(false);
    }
    session.db.write(
        OpSpec::new(AuditAction::LlmQueueChange, session.via)
            .target(session.id.clone())
            .detail(AuditDetail::new().label("op", if paused { "pause" } else { "resume" })),
        |tx| -> Result<(), LlmError> {
            store::set_paused(tx, paused)?;
            Ok(())
        },
    )?;
    Ok(true)
}

/// `llm queue-cancel`：取消一个任务（ID 或至少 8 个字符的前缀）或全部没结束的任务。返回取消的个数。
pub(crate) fn cancel(
    session: &ProjectSession,
    job: Option<&str>,
    all: bool,
) -> Result<u32, LlmError> {
    if all == job.is_some() {
        return Err(LlmError::Usage(
            "取消时请选择一个任务或全部任务，二者选一".into(),
        ));
    }
    let target = match job {
        None => None,
        Some(prefix) => {
            if prefix.len() < 8 {
                return Err(LlmError::Usage("任务 ID 至少给 8 个字符".into()));
            }
            let ids = session
                .db
                .read(|view| store::jobs_by_prefix(view, prefix))
                .map_err(db_error)?;
            match ids.as_slice() {
                [] => return Err(LlmError::NotFound(format!("找不到任务 {prefix}"))),
                [id] => Some(id.clone()),
                _ => {
                    return Err(LlmError::Conflict(format!(
                        "有多个任务匹配，请给出完整的 ID（候选：{}）",
                        ids.join("、")
                    )));
                }
            }
        }
    };
    let cancelled = session.db.write(
        OpSpec::new(AuditAction::LlmQueueChange, session.via)
            .target(session.id.clone())
            .detail(AuditDetail::new().label("op", "cancel")),
        |tx| -> Result<u64, LlmError> {
            let count = match &target {
                None => store::cancel_all(tx)?,
                Some(id) => u64::from(store::end_job(tx, id, store::CANCELLED, None)?),
            };
            tx.set_detail(
                AuditDetail::new()
                    .label("op", "cancel")
                    .count("jobs", count),
            );
            Ok(count)
        },
    )?;
    Ok(u32::try_from(cancelled).unwrap_or(u32::MAX))
}

/// `llm queue-resume`：打开队列并消费。
pub(crate) fn resume(
    session: &ProjectSession,
    models: &Models<'_>,
    progress: &(dyn Fn(Progress) + Sync),
) -> Result<LlmQueueReport, LlmError> {
    let changed = set_paused(session, false)?;
    if !models.configs.is_empty() {
        consume_with_refresh(session, models, None, progress)?;
    }
    let mut report = queue_report(session, models, false, u32::from(changed))?;
    let remaining = u32::try_from(report.jobs.len()).unwrap_or(u32::MAX);
    report.stopped = models.outage.report(remaining);
    Ok(report)
}

/// `llm candidates`：一个文档的候选（窄接口 [`super::candidates_of_document`]）。
pub(crate) fn candidates(
    session: &ProjectSession,
    document: &str,
    rejected: bool,
) -> Result<LlmCandidateList, LlmError> {
    let document_id = resolve_document(session, document)?;
    let all = session
        .db
        .read(|view| super::candidates_of_document(view, &document_id))
        .map_err(db_error)?;
    let hidden = if rejected {
        0
    } else {
        all.iter().filter(|item| item.state != "accepted").count()
    };
    let candidates = all
        .into_iter()
        .filter(|item| rejected || item.state == "accepted")
        .collect();
    Ok(LlmCandidateList {
        document_id,
        candidates,
        rejected_hidden: u32::try_from(hidden).unwrap_or(u32::MAX),
    })
}

/// 已读取的自动分析配置，只由本模块打开连接及密钥。
pub(crate) struct PipelineModel(ConfigRow);

impl PipelineModel {
    pub(crate) fn name(&self) -> &str {
        &self.0.name
    }
}

fn eligible_model(config: &ConfigRow) -> bool {
    use clairmap_contracts::llm_cmd::LlmKind;
    matches!(config.kind, LlmKind::Local | LlmKind::SelfHosted)
        && config.tested_hlc.is_some()
        && config.structured.is_some()
        && config.tier.is_some_and(|tier| tier > 0)
}

/// 自动模型只接受已通过测试的缺省配置，不按其他模型的能力自动升档。
pub(crate) fn pipeline_model(
    view: &Query<'_>,
    enabled: bool,
) -> Result<Result<PipelineModel, clairmap_contracts::pipeline::WaitCondition>, SqlError> {
    use clairmap_contracts::{llm_cmd::LlmKind, pipeline::WaitCondition};
    if !enabled {
        return Ok(Err(WaitCondition::LlmDisabled));
    }
    let Some(config) = super::store::global::list(view)?
        .into_iter()
        .find(|row| row.is_default)
    else {
        return Ok(Err(WaitCondition::LlmUnavailable));
    };
    if !matches!(config.kind, LlmKind::Local | LlmKind::SelfHosted) {
        return Ok(Err(WaitCondition::LlmUnavailable));
    }
    if !eligible_model(&config) {
        return Ok(Err(WaitCondition::LlmUntested));
    }
    Ok(Ok(PipelineModel(config)))
}

/// 抽取提交时登记可用任务，和本代解析凭据同事务保存。
pub(crate) fn enqueue_automatic(
    tx: &mut crate::infra::db::Tx<'_>,
    doc: &str,
    config: &PipelineModel,
) -> Result<(), SqlError> {
    let config = &config.0;
    let view = tx.query_view();
    let Some(document) = load_document(&view, doc)? else {
        return Ok(());
    };
    let mut tasks = vec![
        if document.is_note && document.chars() <= NOTE_MAX_CHARS as usize {
            LlmTask::NoteExtract
        } else {
            LlmTask::BlockExtract
        },
    ];
    if document.has_table() {
        tasks.push(LlmTask::HeaderMap);
    }
    for task in tasks {
        if route::choose_for_scope(
            std::slice::from_ref(config),
            task,
            Some(&config.name),
            Some(doc),
            true,
        )
        .is_err()
        {
            continue;
        }
        let view = tx.query_view();
        if let Some(previous) = store::latest_job_for(&view, doc, task, None, false)?
            && (matches!(previous.state.as_str(), store::QUEUED | store::RUNNING)
                || Input::of_job(&view, &previous.job_id)?.as_ref() == Some(&document.input))
        {
            continue;
        }
        let profile = route::config_profile(config);
        let works = plan(
            &view,
            task,
            &document,
            profile,
            false,
            config,
            true,
            &Default::default(),
            &Default::default(),
        )?;
        if works.is_empty() {
            continue;
        }
        let job = uuid_v7().map_err(|_| SqlError::id_unavailable())?;
        store::insert_job(
            tx,
            &job,
            task,
            doc,
            priority_value(LlmPriority::Normal),
            Some(&config.name),
        )?;
        document.input.save(tx, &job)?;
        crate::infra::db::meta_set(tx, &format!("llm_job_automatic:{job}"), "1")?;
        store::set_work_value(tx, &job, document_value(&document), false, true, false)?;
        store::estimate_job(tx, &job, works.len() as i64, estimate(&works) as i64)?;
    }
    Ok(())
}

type PipelineCount = (String, Option<String>, u64);

pub(crate) fn pipeline_status(
    view: &Query<'_>,
    model: Option<&str>,
) -> Result<(bool, Vec<PipelineCount>), SqlError> {
    if !crate::infra::db::has_migration(view, "llm", 1)? {
        return Ok((false, Vec::new()));
    }
    let mut counts = store::pipeline_counts(view, model)?;
    // 注销了的资料补不了，不算在内。
    let mut partial = 0;
    for document in store::partial_documents(view)? {
        partial += u64::from(ingest::search_document(view, &document)?);
    }
    if partial > 0 {
        if let Some((.., done)) = counts.iter_mut().find(|(state, ..)| state == store::DONE) {
            *done = done.saturating_sub(partial);
        }
        counts.push((store::PARTIAL.into(), None, partial));
    }
    Ok((store::paused(view)?, counts))
}

/// 后台因为模型服务用不了而停着时，为真表示歇够了、可以再推进；没有停着的为空。
pub(crate) fn pipeline_stopped(view: &Query<'_>) -> Result<Option<bool>, SqlError> {
    Ok(match gaps::halt(view)? {
        gaps::Halt::No => None,
        gaps::Halt::Resting => Some(false),
        gaps::Halt::Due => Some(true),
    })
}

/// 记下后台处理因为服务用不了而停下，或者又能用了。
fn mark_stopped(session: &ProjectSession, stopped: bool) -> Result<(), LlmError> {
    Ok(session.db.write(
        OpSpec::new(AuditAction::LlmQueueChange, session.via)
            .target(session.id.clone())
            .detail(
                AuditDetail::new()
                    .label("op", "service")
                    .label("state", if stopped { "stopped" } else { "answering" }),
            ),
        |tx| -> Result<(), LlmError> { Ok(gaps::set_stopped(tx, stopped)?) },
    )?)
}

pub(crate) fn pipeline_batch(
    session: &ProjectSession,
    global: &Db,
    config: PipelineModel,
    progress: &(dyn Fn(Progress) + Sync),
    on_commit: &ExtractCommit<'_>,
) -> Result<PipelineBatch, LlmError> {
    let mut models = Models::load(global)?;
    models.outage = automatic_outage(&config.0.config_id);
    if session.db.read(gaps::halt).map_err(db_error)? != gaps::Halt::No {
        // 上次停下了。先用虚构样例测一次，通了才取下一份，服务停一夜也不会一份份记成失败。
        // 本进程刚停下的先歇着；新起的进程是用户又来跑，马上就测。
        if models.outage.paused() {
            return Ok(PipelineBatch::Stopped);
        }
        if !super::probe::reachable(global, session.via, &config.0)? {
            models.outage.pause();
            mark_stopped(session, true)?;
            return Ok(PipelineBatch::Stopped);
        }
        models.outage.reset();
        mark_stopped(session, false)?;
    } else if models.outage.stopped() {
        // 停过以后用户自己跑通了，或者停的是另一个项目：不拿旧账拦新任务。
        models.outage.reset();
    }
    models.configs = vec![config.0];
    models.automatic = true;
    models.on_extract_commit = Some(on_commit);
    let consumed = consume(session, &models, None, progress)?;
    if models.outage.stopped() {
        models.outage.pause();
        mark_stopped(session, true)?;
    }
    let done = consumed
        .results
        .iter()
        .filter(|r| r.job.state != store::QUEUED)
        .count() as u64;
    let failed = consumed
        .results
        .iter()
        .filter(|r| r.job.state == store::FAILED)
        .count() as u64;
    Ok(if consumed.busy {
        PipelineBatch::Busy
    } else {
        PipelineBatch::Done(done, failed)
    })
}

/// 后台处理一批的结果。
pub(crate) enum PipelineBatch {
    /// 处理完的任务数与其中失败的。
    Done(u64, u64),
    /// 另一个进程正在处理队列。
    Busy,
    /// 模型服务用不了，没有取任务。
    Stopped,
}

static AUTOMATIC_OUTAGES: std::sync::Mutex<BTreeMap<String, Arc<Outage>>> =
    std::sync::Mutex::new(BTreeMap::new());

/// 当作换了一个进程：本进程里记的停机情况都没有了。
#[cfg(test)]
pub(super) fn forget_automatic_outage(config: &str) {
    AUTOMATIC_OUTAGES.lock().unwrap().remove(config);
}

/// 后台每批只做一项，连着失败的次数要跨批累计，按模型配置分开记在本进程里。
fn automatic_outage(config: &str) -> Arc<Outage> {
    let mut shared = AUTOMATIC_OUTAGES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Arc::clone(shared.entry(config.to_owned()).or_default())
}

pub(crate) fn pipeline_failures(
    view: &Query<'_>,
) -> Result<Vec<crate::infra::jobs::FailureRow>, SqlError> {
    if !crate::infra::db::has_migration(view, "llm", 1)? {
        return Ok(Vec::new());
    }
    store::pipeline_failures(view)
}

/// 失败的任务里坏了几块、为什么；没有记的为空。
pub(crate) fn failure_gaps(view: &Query<'_>, job: &str) -> Result<Option<LlmJobGaps>, SqlError> {
    store::job(view, job)?.map_or(Ok(None), |job| gaps::of(view, &job))
}

pub(crate) fn retry_pipeline(
    tx: &mut crate::infra::db::Tx<'_>,
    job: &str,
) -> Result<bool, SqlError> {
    store::retry_pipeline(tx, job)
}

#[cfg(test)]
mod sample_tests {
    use super::{
        BlockKind, SAMPLE_VALUE_CHARS, TextBlock, header_labels, sample_line, sample_window,
    };
    use crate::modules::extract::{
        RuleHitSample,
        arbitration::{NearPasswordHit, near_password_hits_by_block, near_password_is_shadowed},
    };
    use clairmap_contracts::ontology::EntityType;

    const NEAR_PASSWORD_RULE: &str = "cred.password-near-cn";

    fn shadowed(hits: &[RuleHitSample], text: Option<&str>) -> bool {
        let converted = hits
            .iter()
            .map(|hit| NearPasswordHit {
                block_id: &hit.block_id,
                kind: hit.kind,
                rule: Some(hit.rule.as_str()),
                span: (u64::from(hit.span.0), u64::from(hit.span.1)),
                credential_kind_password: hit.credential_kind.as_deref() == Some("password"),
                rejected: false,
            })
            .collect::<Vec<_>>();
        near_password_is_shadowed(&converted[0], &converted, text)
    }

    fn line(raw: &str, block: &TextBlock, span: (u32, u32)) -> String {
        let window = sample_window(&Default::default(), "", block, span, &Default::default());
        sample_line(raw, window.as_ref())
    }

    fn block(seq: u32, parent: Option<u32>, kind: BlockKind, text: &str) -> TextBlock {
        TextBlock {
            seq,
            block_id: format!("b{seq}"),
            parent_seq: parent,
            kind,
            text: text.to_string(),
        }
    }

    #[test]
    fn ext_012_near_password_shadowing_covers_wrapped_and_wrapping_values() {
        for kind in [
            EntityType::Account,
            EntityType::Domain,
            EntityType::Host,
            EntityType::Url,
            EntityType::WebPath,
        ] {
            let hits = vec![
                RuleHitSample {
                    id: "near".into(),
                    block_id: "block".into(),
                    kind: EntityType::Credential,
                    rule: NEAR_PASSWORD_RULE.into(),
                    raw: "wrapped-value".into(),
                    credential_kind: None,
                    span: (0, 30),
                },
                RuleHitSample {
                    id: "other".into(),
                    block_id: "block".into(),
                    kind,
                    rule: "other.rule".into(),
                    raw: "inner-value".into(),
                    credential_kind: None,
                    span: (5, 15),
                },
            ];
            assert!(shadowed(&hits, None), "{kind:?}");
        }
    }

    #[test]
    fn ext_012_direct_password_overlap_is_kept() {
        let hits = vec![
            RuleHitSample {
                id: "near".into(),
                block_id: "block".into(),
                kind: EntityType::Credential,
                rule: NEAR_PASSWORD_RULE.into(),
                raw: "admin@example.com".into(),
                credential_kind: Some("password".into()),
                span: (0, 17),
            },
            RuleHitSample {
                id: "direct".into(),
                block_id: "block".into(),
                kind: EntityType::Credential,
                rule: "cred.password-cn-space".into(),
                raw: "admin@example.com".into(),
                credential_kind: Some("password".into()),
                span: (0, 17),
            },
            RuleHitSample {
                id: "account".into(),
                block_id: "block".into(),
                kind: EntityType::Account,
                rule: "sys.account-label".into(),
                raw: "admin@example.com".into(),
                credential_kind: None,
                span: (0, 17),
            },
        ];
        assert!(!shadowed(&hits, None));
    }

    #[test]
    fn ext_012_near_password_grouping_keeps_results_and_ignores_rejected_overlap() {
        let mut converted = vec![
            NearPasswordHit {
                block_id: "one",
                kind: EntityType::Credential,
                rule: Some(NEAR_PASSWORD_RULE),
                span: (0, 5),
                credential_kind_password: false,
                rejected: false,
            },
            NearPasswordHit {
                block_id: "one",
                kind: EntityType::Account,
                rule: Some("sys.account-label"),
                span: (0, 5),
                credential_kind_password: false,
                rejected: false,
            },
            NearPasswordHit {
                block_id: "two",
                kind: EntityType::Account,
                rule: Some("sys.account-label"),
                span: (0, 5),
                credential_kind_password: false,
                rejected: false,
            },
        ];
        let grouped = near_password_hits_by_block(&converted);
        let empty = Vec::new();
        assert!(near_password_is_shadowed(
            &converted[0],
            grouped.get("one").unwrap(),
            None
        ));
        assert!(!near_password_is_shadowed(
            &converted[0],
            grouped.get("two").unwrap_or(&empty),
            None
        ));
        converted[1].rejected = true;
        let grouped = near_password_hits_by_block(&converted);
        assert!(!near_password_is_shadowed(
            &converted[0],
            grouped.get("one").unwrap(),
            None
        ));
    }

    #[test]
    fn ext_012_connection_string_overlap_does_not_count_as_direct_password() {
        let hits = vec![
            RuleHitSample {
                id: "near".into(),
                block_id: "block".into(),
                kind: EntityType::Credential,
                rule: NEAR_PASSWORD_RULE.into(),
                raw: "admin@example.com".into(),
                credential_kind: None,
                span: (0, 17),
            },
            RuleHitSample {
                id: "connection".into(),
                block_id: "block".into(),
                kind: EntityType::Credential,
                rule: "cred.conn-oracle-ezconnect".into(),
                raw: "admin@example.com".into(),
                credential_kind: None,
                span: (0, 17),
            },
            RuleHitSample {
                id: "account".into(),
                block_id: "block".into(),
                kind: EntityType::Account,
                rule: "sys.account-label".into(),
                raw: "admin@example.com".into(),
                credential_kind: None,
                span: (0, 17),
            },
        ];
        assert!(shadowed(&hits, None));
    }

    #[test]
    fn ext_012_password_account_same_statement_table_is_shared_by_strict_and_relaxed_paths() {
        let cases = [
            ("X：口令同账号", true),
            ("X：口令与账号相同", true),
            ("X：账号与口令一致", true),
            ("账号 X，口令 Y 与服务器同步", false),
            ("口令和账号分开发送，账号 X", false),
        ];
        for (text, expected_kept) in cases {
            let hits = vec![
                RuleHitSample {
                    id: "near".into(),
                    block_id: "block".into(),
                    kind: EntityType::Credential,
                    rule: NEAR_PASSWORD_RULE.into(),
                    raw: "X".into(),
                    credential_kind: None,
                    span: (0, 1),
                },
                RuleHitSample {
                    id: "account".into(),
                    block_id: "block".into(),
                    kind: EntityType::Account,
                    rule: "sys.account-label".into(),
                    raw: "X".into(),
                    credential_kind: None,
                    span: (0, 1),
                },
            ];
            assert_eq!(shadowed(&hits, Some(text)), !expected_kept, "{text}");
        }
        let host = vec![
            RuleHitSample {
                id: "near".into(),
                block_id: "block".into(),
                kind: EntityType::Credential,
                rule: NEAR_PASSWORD_RULE.into(),
                raw: "X".into(),
                credential_kind: None,
                span: (0, 1),
            },
            RuleHitSample {
                id: "host".into(),
                block_id: "block".into(),
                kind: EntityType::Host,
                rule: "sys.host-label".into(),
                raw: "X".into(),
                credential_kind: None,
                span: (0, 1),
            },
        ];
        assert!(shadowed(&host, Some("X：口令同账号")));
    }

    // REQ: LLM-007
    #[test]
    fn llm_007_sample_line_keeps_value_and_a_bounded_context_on_char_boundaries() {
        let text = format!(
            "{}密码={}{}",
            "前文".repeat(40),
            "FictionOnly7Z",
            "后文".repeat(40)
        );
        let start = text.find("FictionOnly7Z").unwrap();
        let end = start + "FictionOnly7Z".len();
        let b = block(1, None, BlockKind::Paragraph, &text);
        let line = line("FictionOnly7Z", &b, (start as u32, end as u32));
        assert!(line.starts_with("值：FictionOnly7Z\n上下文：…"));
        assert!(line.contains("【FictionOnly7Z】") && line.ends_with('…'));
        assert!(line.chars().count() < 200, "上下文有界：{line}");
    }

    // REQ: LLM-007
    #[test]
    fn llm_007_sample_line_falls_back_to_the_value_when_the_span_does_not_fit() {
        let b = block(1, None, BlockKind::Paragraph, "短文本");
        assert_eq!(line("值A", &b, (2, 99)), "值：值A");
        assert_eq!(line("值A", &b, (1, 2)), "值：值A", "不在字符边界上");
        let long = "x".repeat(SAMPLE_VALUE_CHARS + 10);
        assert_eq!(
            line(&long, &b, (9, 99)),
            format!("值：{}…", "x".repeat(SAMPLE_VALUE_CHARS))
        );
    }

    // REQ: LLM-007
    #[test]
    fn llm_007_header_labels_take_row_zero_cells_per_table() {
        let cell = |row, column| BlockKind::TableCell {
            row,
            column,
            row_span: 1,
            col_span: 1,
        };
        let blocks = vec![
            block(2, Some(1), cell(0, 0), "账号"),
            block(3, Some(1), cell(0, 1), "口令"),
            block(4, Some(1), cell(1, 1), "Fiction-1"),
        ];
        let labels = header_labels(&blocks);
        assert_eq!(labels.get(&(1, 1)).map(String::as_str), Some("口令"));
        assert_eq!(labels.len(), 2);
    }
}

#[cfg(test)]
#[path = "run_bench_tests.rs"]
mod bench_tests;
