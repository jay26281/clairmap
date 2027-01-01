//! 写入模型提及的事务边界（D116、D154）。抽取模块拥有事实，不依赖模型队列或调用。

use std::collections::{BTreeMap, HashMap};

use clairmap_contracts::common::Span;
use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::{AttributePair, EntityType};
use clairmap_rules::canon::{CanonInput, Scope, canonical};
use clairmap_rules::engine::{
    CandidateMention,
    confidence::{ModelColumnSignals, model_column},
};
use clairmap_rules::ids::mention_id_with;
use clairmap_rules::noise::{NoiseContext, NoiseVerdict};

use super::{ColumnHint, ExtractCommit, FactProducer, commit, store};
use crate::infra::db::{Query, SqlError, Tx};
use crate::modules::{note, parse};

const EXTRACTOR: &str = "clairmap.llm";
const VERSION: &str = "1";

/// 按输入物理位置划分所有权，不用模板名、版本或模型名作分区。一个提及只有一个所有者。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModelPartition {
    Note,
    Text,
    Header,
}

impl ModelPartition {
    fn name(self) -> &'static str {
        match self {
            Self::Note => "note_extract",
            Self::Text => "block_extract",
            Self::Header => "header_map",
        }
    }
    fn producer(self) -> FactProducer {
        match self {
            Self::Note => FactProducer::ModelNote,
            Self::Text => FactProducer::ModelText,
            Self::Header => FactProducer::ModelHeader,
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
    pub(crate) column: Option<ColumnSource>,
    pub(crate) template: String,
    pub(crate) template_version: u32,
    pub(crate) model: String,
    pub(crate) tier: String,
}

pub(crate) struct ColumnSource {
    pub(crate) header_id: String,
    pub(crate) label: String,
    pub(crate) signals: ModelColumnSignals,
}

pub(crate) struct SourceReplacement<'a> {
    pub(crate) document_id: &'a str,
    pub(crate) parse_generation: u32,
    pub(crate) partition: ModelPartition,
    pub(crate) mentions: &'a [SourceMention],
    pub(crate) collect_terms: bool,
    pub(crate) column_hints: &'a [ColumnHint],
}

struct SourceBlock<'a> {
    id: &'a str,
    parent: Option<u32>,
    kind: &'a BlockKind,
    text: &'a str,
}

impl<'a> From<&'a parse::IrBlock> for SourceBlock<'a> {
    fn from(block: &'a parse::IrBlock) -> Self {
        Self {
            id: &block.block_id,
            parent: block.parent_seq,
            kind: &block.kind,
            text: &block.text,
        }
    }
}

impl<'a> From<&'a parse::TextBlock> for SourceBlock<'a> {
    fn from(block: &'a parse::TextBlock) -> Self {
        Self {
            id: &block.block_id,
            parent: block.parent_seq,
            kind: &block.kind,
            text: &block.text,
        }
    }
}

fn access_column(partition: ModelPartition, mention: &SourceMention) -> bool {
    partition == ModelPartition::Header
        && mention
            .column
            .as_ref()
            .is_some_and(|column| super::column::access_type(&column.label) == Some(mention.kind))
}

fn body_source_kind(kind: &BlockKind) -> bool {
    !matches!(kind, BlockKind::Table { .. } | BlockKind::TableCell { .. })
}

pub(super) fn possible_body_source_text(block: &parse::TextBlock) -> Option<&str> {
    body_source_kind(&block.kind).then_some(block.text.as_str())
}

type HeaderLookup = BTreeMap<(u32, u32), Option<(String, bool)>>;

/// 从解析库读出列的物理表头，再用发布与升级共用的资格检查核对提及原文。
fn checked_source_value<'a>(
    view: &crate::infra::db::Query<'_>,
    document: &str,
    generation: u32,
    partition: ModelPartition,
    block: SourceBlock<'a>,
    mention: &SourceMention,
    headers: &mut HeaderLookup,
) -> Result<Option<&'a str>, SqlError> {
    let header = if let (Some(_), Some(parent), BlockKind::TableCell { column, .. }) =
        (&mention.column, block.parent, block.kind)
    {
        let key = (parent, *column);
        if let std::collections::btree_map::Entry::Vacant(slot) = headers.entry(key) {
            slot.insert(lookup_header(view, document, generation, parent, *column)?);
        }
        headers[&key].as_ref()
    } else {
        None
    };
    Ok(source_value(partition, block, mention, header))
}

fn source_value<'a>(
    partition: ModelPartition,
    block: SourceBlock<'a>,
    mention: &SourceMention,
    header: Option<&(String, bool)>,
) -> Option<&'a str> {
    let access = access_column(partition, mention);
    if block.id != mention.block_id || !(allows_model_mention(mention.kind) || access) {
        return None;
    }
    let raw = block
        .text
        .get(mention.span.start as usize..mention.span.end as usize)
        .filter(|value| !value.trim().is_empty())?;
    let valid = if let Some(col) = &mention.column {
        partition == ModelPartition::Header
            && matches!(
                block.kind,
                BlockKind::TableCell {
                    row: 1..,
                    row_span: 1,
                    col_span: 1,
                    ..
                }
            )
            && header.is_some_and(|(id, known)| id == &col.header_id && !(access && *known))
            && super::column::candidate_type(&col.label) == Some(mention.kind)
            && super::column::column_value_fits(&col.label, raw)
            && block.text.trim() == raw
    } else {
        partition != ModelPartition::Header && body_source_kind(block.kind)
    };
    valid.then_some(raw)
}

fn dictionary_value(raw: &str) -> Option<&str> {
    (raw.len() <= store::MENTION_RAW_MAX_BYTES).then_some(raw)
}

/// 重放已通过整表和样例核对的候选，仅返回可能交给词表的原文，不发布提及。
pub(super) fn replay_dictionary_values<'a>(
    view: &crate::infra::db::Query<'_>,
    document: &str,
    generation: u32,
    blocks: &'a [parse::TextBlock],
    mentions: &[SourceMention],
) -> Result<Vec<&'a str>, SqlError> {
    let mut headers = HeaderLookup::new();
    let mut values = Vec::new();
    for mention in mentions {
        let index = blocks
            .binary_search_by_key(&mention.block_seq, |block| block.seq)
            .map_err(|_| SqlError::row_shape(0))?;
        if let Some(raw) = checked_source_value(
            view,
            document,
            generation,
            ModelPartition::Header,
            (&blocks[index]).into(),
            mention,
            &mut headers,
        )?
        .and_then(dictionary_value)
        {
            values.push(raw);
        }
    }
    Ok(values)
}

/// 在生产者结束任务的审计事务内替换一个固定分区；调用方须先核对该提交仍是该分区最新的任务版本，
/// 包括空替换。解析代次改变或已无当前 IR 时返回 `false`，不更新、不退役；无效事实让整个事务回滚。
/// 与规则共用同事务派生接缝；无完整规则基线时也登记事实版本。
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
        collect_terms,
        column_hints,
    } = input;
    let view = tx.query_view();
    if !crate::modules::ingest::search_document(&view, document_id)?
        || !parse::extraction_ir(&view, document_id)?
            .is_some_and(|head| head.generation == parse_generation)
    {
        return Ok(false);
    }
    let is_note = note::is_note_document(&view, document_id)?;
    if partition != ModelPartition::Header && is_note != (partition == ModelPartition::Note) {
        return Err(SqlError::row_shape(0));
    }
    let mut headers = HeaderLookup::new();
    let mut ordered: Vec<_> = mentions.iter().collect();
    ordered.sort_by_key(|mention| mention.block_seq);
    let mut candidates = BTreeMap::new();
    let mut exact_matches = HashMap::new();
    let mut table_ids = HashMap::new();
    let strict: std::collections::HashSet<_> = if partition == ModelPartition::Header {
        store::rule_hit_rows(&view, document_id)?
            .into_iter()
            .filter_map(|hit| {
                (hit.parts.is_none() && !hit.unbound).then_some((
                    hit.block_id,
                    hit.span_start,
                    hit.span_end,
                    hit.entity_type,
                ))
            })
            .collect()
    } else {
        Default::default()
    };
    let mut offset = 0;
    while offset < ordered.len() {
        let seq = ordered[offset].block_seq;
        let page =
            parse::ir_blocks_after(&view, document_id, parse_generation, seq.checked_sub(1), 16)?;
        for block in page {
            if offset == ordered.len() || block.seq < ordered[offset].block_seq {
                continue;
            }
            if block.seq != ordered[offset].block_seq {
                return Err(SqlError::row_shape(0));
            }
            while let Some(m) = ordered.get(offset).filter(|m| m.block_seq == block.seq) {
                offset += 1;
                let access_column = access_column(partition, m);
                let raw = checked_source_value(
                    &view,
                    document_id,
                    parse_generation,
                    partition,
                    (&block).into(),
                    m,
                    &mut headers,
                )?
                .ok_or_else(|| SqlError::row_shape(0))?;
                let header = m.column.as_ref().map(|column| column.header_id.as_str());
                if header.is_some()
                    && m.kind == EntityType::Host
                    && strict.contains(&(
                        m.block_id.clone(),
                        u64::from(m.span.start),
                        u64::from(m.span.end),
                        crate::infra::db::enum_text(&m.kind)
                            .ok_or_else(|| SqlError::row_shape(0))?,
                    ))
                {
                    // 同格同值由规则提及承载，列线索仍经 update_scores 写回。
                    continue;
                }
                let id = mention_id_with(EXTRACTOR, VERSION, &m.block_id, m.span, &[], m.kind);
                let attribute = |name: &str, value: &str| AttributePair {
                    name: name.into(),
                    value: value.into(),
                };
                let mut candidate = CandidateMention {
                    description: None,
                    id: id.clone(),
                    block_id: m.block_id.clone(),
                    span: m.span,
                    parts: Vec::new(),
                    entity_type: m.kind,
                    raw: raw.to_string(),
                    normalized: None,
                    canon_v: None,
                    rule: m.template.clone(),
                    pack_version: m.template_version.to_string(),
                    confidence: if header.is_some() { 0.5 } else { 0.4 },
                    attributes: [
                        attribute("model", &m.model),
                        attribute("source_partition", partition.name()),
                        attribute("tier", &m.tier),
                    ]
                    .into_iter()
                    .chain(header.map(|id| attribute("model_column", id)))
                    .collect(),
                    example: false,
                    partial: false,
                    unbound: false,
                    parent: None,
                };
                if let Some(column) = m.column.as_ref().filter(|_| access_column)
                    && !score_access_column(
                        &view,
                        document_id,
                        &block,
                        column.signals,
                        &mut candidate,
                        &mut exact_matches,
                    )?
                {
                    continue;
                }
                if header.is_some()
                    && let (Some(parent), BlockKind::TableCell { row, .. }) =
                        (block.parent_seq, &block.kind)
                    && !candidate.example
                    && (!access_column
                        || clairmap_rules::engine::confidence::model_shape_fits(
                            m.kind,
                            &candidate.raw,
                        ))
                {
                    if let std::collections::hash_map::Entry::Vacant(slot) = table_ids.entry(parent)
                    {
                        let id = parse::ir_blocks_after(
                            &view,
                            document_id,
                            parse_generation,
                            parent.checked_sub(1),
                            1,
                        )?
                        .into_iter()
                        .next()
                        .filter(|table| {
                            table.seq == parent && matches!(table.kind, BlockKind::Table { .. })
                        })
                        .map(|table| table.block_id);
                        slot.insert(id);
                    }
                    if let Some(id) = &table_ids[&parent] {
                        clairmap_rules::engine::support::model_table_record(
                            &mut candidate.attributes,
                            document_id,
                            id,
                            *row,
                            m.kind,
                        );
                    }
                }
                candidates.entry(id).or_insert(candidate);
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
    if collect_terms {
        super::dict::collect_model_dictionary(
            tx,
            document_id,
            candidates
                .iter()
                .filter_map(|m| dictionary_value(&m.raw).map(|raw| (m.entity_type, raw))),
        )?;
    }
    let delta = store::write_mention_partition(
        tx,
        document_id,
        EXTRACTOR,
        VERSION,
        Some(partition.name()),
        &candidates,
    )?;
    let adjusted = if partition == ModelPartition::Header {
        super::column::update_scores(tx, document_id, parse_generation, column_hints, None)?
    } else {
        0
    };
    let first_for_generation = !super::commit::revisions(&tx.query_view(), document_id)?
        .get(&partition.producer())
        .is_some_and(|old| {
            old.generation == parse_generation && old.storage_dropped == delta.dropped
        });
    if delta.inserted > 0
        || delta.updated > 0
        || delta.retired > 0
        || delta.dropped > 0
        || adjusted > 0
        || first_for_generation
    {
        commit::notify(
            tx,
            document_id,
            parse_generation,
            partition.producer(),
            delta.dropped,
            0,
            on_commit,
        )?;
    }
    Ok(true)
}

fn score_access_column(
    view: &crate::infra::db::Query<'_>,
    document_id: &str,
    block: &parse::IrBlock,
    mut signals: ModelColumnSignals,
    candidate: &mut CandidateMention,
    exact_matches: &mut HashMap<String, bool>,
) -> Result<bool, SqlError> {
    let scope = if candidate.entity_type == EntityType::Account {
        Scope::UnknownInDocument(document_id)
    } else {
        Scope::NotScoped
    };
    let Ok(canon) = canonical(
        candidate.entity_type,
        &CanonInput {
            raw: &candidate.raw,
            scope,
            worker_fingerprint: None,
        },
    ) else {
        return Ok(false);
    };
    let noise = NoiseContext {
        occurrence: None,
        entity_type: candidate.entity_type,
        value: &candidate.raw,
        line: &block.text,
        block_kind: &block.kind,
        exclusions: &[],
    };
    for filter in clairmap_rules::noise::filters() {
        match filter.judge(&noise) {
            NoiseVerdict::Suppress => return Ok(false),
            NoiseVerdict::Example => candidate.example = true,
            NoiseVerdict::Annotate { name, value } => candidate.attributes.push(AttributePair {
                name: name.into(),
                value: value.into(),
            }),
            NoiseVerdict::Keep => {}
        }
    }
    signals.sheet = block.locator.sheet.as_deref().is_some_and(|sheet| {
        ["账号", "口令", "密码", "密钥", "令牌"]
            .iter()
            .any(|word| sheet.contains(word))
    });
    signals.hidden = block.hidden.is_some();
    if candidate.entity_type == EntityType::Credential && !candidate.example {
        signals.exact_elsewhere = match exact_matches.get(&canon) {
            Some(&found) => found,
            None => {
                let found = store::independent_credential(view, document_id, &canon)?;
                exact_matches.insert(canon.clone(), found);
                found
            }
        };
    }
    candidate.confidence = model_column(
        candidate.entity_type,
        &candidate.raw,
        signals,
        candidate.example,
        &mut candidate.attributes,
    );
    candidate.normalized = Some(canon);
    candidate.canon_v = Some(clairmap_contracts::ontology::CANON_VERSION);
    Ok(true)
}

fn lookup_header(
    view: &crate::infra::db::Query<'_>,
    doc: &str,
    generation: u32,
    parent: u32,
    column: u32,
) -> Result<Option<(String, bool)>, SqlError> {
    let headers = parse::ir_blocks_after(view, doc, generation, parent.checked_sub(1), 1001)?;
    if !headers
        .first()
        .is_some_and(|block| block.seq == parent && matches!(block.kind, BlockKind::Table { .. }))
    {
        return Ok(None);
    }
    // 已知表头只有在规则确实按它给列定了类型时才不让模型产出；布局推断失败（如首行口令留空的旧版本、
    // 表头词认得但版式不规整）的列仍可由模型补上（D173）。
    let cells: Vec<_> = headers
        .iter()
        .skip(1)
        .take_while(|block| block.parent_seq == Some(parent))
        .filter_map(|block| match block.kind {
            BlockKind::TableCell {
                row,
                column,
                row_span: 1,
                col_span: 1,
            } => Some((row, column, block.text.as_str())),
            _ => None,
        })
        .collect();
    let typed = clairmap_rules::engine::rule_typed_columns(&cells);
    Ok(headers.into_iter().skip(1).take_while(|block| block.parent_seq == Some(parent) && matches!(block.kind, BlockKind::TableCell { row: 0, .. })).find_map(|block| {
        matches!(block.kind, BlockKind::TableCell { column: c, row_span: 1, col_span: 1, .. } if c == column).then(|| (block.block_id, clairmap_rules::engine::known_header(&block.text) && typed.contains(&column)))
    }))
}

/// 新规则第一次占到已存在的模型主机槽时，保留规则 ID 并合并列证据。
pub(super) fn merge_existing_model_hosts(tx: &mut Tx<'_>, doc: &str) -> Result<(), SqlError> {
    for (rule, model, header) in store::duplicate_model_hosts(&tx.query_view(), doc)? {
        super::column::attach_host_support(tx, &rule, &header)?;
        store::retire_duplicate_host(tx, &model)?;
    }
    Ok(())
}

/// 为模板保存读取旧版的退役证据。调用方核对表头块与当前解析代次的归属。
pub(crate) fn retired_model_headers_since(
    view: &Query<'_>,
    document: &str,
    after: i64,
) -> Result<HashMap<String, i64>, SqlError> {
    store::retired_model_headers_since(view, document, EXTRACTOR, VERSION, after)
}

/// 撤销一个表头块拥有的模型提及，并还原同列规则提及的基础置信度；不退役规则提及。
pub(crate) fn revoke_model_column(
    tx: &mut Tx<'_>,
    doc: &str,
    header: &str,
    on_commit: Option<&ExtractCommit<'_>>,
) -> Result<u64, SqlError> {
    if !crate::modules::ingest::search_document(&tx.query_view(), doc)? {
        return Ok(0);
    }
    let Some(head) = parse::extraction_ir(&tx.query_view(), doc)? else {
        return Ok(0);
    };
    let stamps = super::commit::revisions(&tx.query_view(), doc)?;
    let stamp = stamps.get(&FactProducer::ModelHeader);
    let Some(stamp) = stamp.filter(|old| old.generation == head.generation) else {
        return Ok(0); // 单列撤销不能认证无当期整分区证明的旧列。
    };
    let changed = store::retire_model_column(tx, doc, EXTRACTOR, VERSION, header)?;
    let adjusted = super::column::update_scores(tx, doc, head.generation, &[], Some(header))?;
    if changed > 0 || adjusted > 0 {
        // 撤销单列不能补全曾在其他列丢失的提及。
        commit::notify(
            tx,
            doc,
            head.generation,
            FactProducer::ModelHeader,
            stamp.storage_dropped,
            stamp.candidates_rejected,
            on_commit,
        )?;
    }
    Ok(changed)
}

/// 文件和笔记身份切换时撤下旧分区。新分区可以接管同 ID 的墓碑。
pub(crate) fn retire_previous_model_source(
    tx: &mut Tx<'_>,
    document: &str,
    is_note: bool,
) -> Result<bool, SqlError> {
    let old = if is_note {
        FactProducer::ModelText
    } else {
        FactProducer::ModelNote
    };
    let (extractor, partition) = old.owner();
    let mut revisions = commit::revisions(&tx.query_view(), document)?;
    let changed = store::retire_mentions(tx, document, Some(extractor), partition)? != 0;
    let had_proof = revisions.remove(&old).is_some();
    if had_proof {
        commit::store_revisions(tx, document, &revisions)?;
    }
    Ok(changed || had_proof)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ingest::test_support::{TestProject, write_tx};

    #[test]
    fn ext_012_llm_006_reextract_merges_a_legacy_duplicate_host() {
        let project = TestProject::new();
        let raw = "fixture-host-01";
        let make = |extractor: &str, version: &str, confidence, attributes| {
            let block_id = "blk_00000000000000000000000000000000";
            let span = Span {
                start: 0,
                end: raw.len() as u32,
            };
            CandidateMention {
                description: None,
                id: mention_id_with(extractor, version, block_id, span, &[], EntityType::Host),
                block_id: block_id.into(),
                span,
                parts: Vec::new(),
                entity_type: EntityType::Host,
                raw: raw.into(),
                normalized: None,
                canon_v: None,
                rule: "fixture/host".into(),
                pack_version: "1".into(),
                confidence,
                attributes,
                example: false,
                partial: false,
                unbound: false,
                parent: None,
            }
        };
        let rule = make(
            clairmap_rules::ENGINE_ID,
            &clairmap_rules::ENGINE_VERSION.to_string(),
            0.56,
            Vec::new(),
        );
        let old = make(
            EXTRACTOR,
            VERSION,
            0.50,
            vec![
                AttributePair {
                    name: "source_partition".into(),
                    value: ModelPartition::Header.name().into(),
                },
                AttributePair {
                    name: "model_column".into(),
                    value: "blk_fixture".into(),
                },
            ],
        );
        let doc = "doc_00000000000000000000000000000000";
        write_tx(&project.session, |tx| -> Result<(), SqlError> {
            store::write_mention_partition(
                tx,
                doc,
                EXTRACTOR,
                VERSION,
                Some(ModelPartition::Header.name()),
                &[old],
            )?;
            store::write_rule_mentions(tx, doc, std::slice::from_ref(&rule), true)?;
            merge_existing_model_hosts(tx, doc)?;
            let rows = store::active_for_document(&tx.query_view(), doc, 10)?;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].id, rule.id);
            assert!(rows[0].confidence > 0.56);
            let attributes: Vec<AttributePair> = serde_json::from_str(&rows[0].attributes).unwrap();
            let evidence = clairmap_rules::engine::confidence::read(&attributes).unwrap();
            assert!(evidence.contributions.iter().any(
                |c| c.signal == clairmap_contracts::extract_cmd::ConfidenceSignal::ColumnModel
            ));
            Ok(())
        });
    }

    #[test]
    fn llm_006_header_replay_and_publication_share_source_qualification() {
        let project = TestProject::new();
        let session = &project.session;
        let fixture = project.env.root().join("replay.txt");
        std::fs::write(&fixture, "合成来源").unwrap();
        let reply = project
            .env
            .engine()
            .run_command(
                "import",
                serde_json::json!({"paths":[fixture],"no_parse":true}),
            )
            .unwrap();
        assert!(reply.error.is_none());
        let docs = session
            .db
            .read(|view| crate::modules::ingest::search_document_ids(view, "", 1))
            .unwrap();
        let doc = docs.first().expect("合成资料");
        const WORD: &str = "林晓岚";
        write_tx(session, |tx| {
            parse::seed_current_text(
                tx,
                doc,
                &[
                    ("table", Some(r#"{"rows":2,"columns":1}"#), "", None),
                    (
                        "table_cell",
                        Some(r#"{"row":0,"column":0,"row_span":1,"col_span":1}"#),
                        "姓名",
                        Some(0),
                    ),
                    (
                        "table_cell",
                        Some(r#"{"row":1,"column":0,"row_span":1,"col_span":1}"#),
                        WORD,
                        Some(0),
                    ),
                ],
            )
        });
        let (generation, candidates, replayed) = session
            .db
            .read(|view| {
                let generation = parse::extraction_ir(view, doc)?.expect("解析代").generation;
                let blocks = parse::current_text_blocks(view, doc, 16)?.expect("表格");
                let candidates =
                    crate::modules::llm::run::replay_dictionary_headers(&blocks, "person");
                let replayed =
                    replay_dictionary_values(view, doc, generation, &blocks, &candidates)?
                        .into_iter()
                        .map(str::to_owned)
                        .collect::<Vec<_>>();
                Ok((generation, candidates, replayed))
            })
            .unwrap();
        let published = write_tx(session, |tx| -> Result<_, SqlError> {
            let result = replace_source_mentions(
                tx,
                SourceReplacement {
                    document_id: doc,
                    parse_generation: generation,
                    partition: ModelPartition::Header,
                    mentions: &candidates,
                    collect_terms: false,
                    column_hints: &[],
                },
                None,
            );
            let values = store::active_for_document(&tx.query_view(), doc, 16)?
                .into_iter()
                .map(|mention| mention.raw)
                .collect::<Vec<_>>();
            Ok((result.is_ok_and(|applied| applied), values))
        });
        assert_eq!(published.1, replayed, "发布与重放的资格核对结果必须一致");
        assert!(
            published.0 && replayed.len() == 1 && replayed[0] == WORD,
            "合格的数据格应通过同一资格核对"
        );
    }

    #[test]
    fn llm_004_ext_010_external_replacement_rejects_invalid_ir_and_permissions() {
        let project = TestProject::new();
        let session = &project.session;
        let fixture = project.env.root().join("source.txt");
        std::fs::write(&fixture, "合成来源").unwrap();
        let reply = project
            .env
            .engine()
            .run_command(
                "import",
                serde_json::json!({"paths":[fixture],"no_parse":true}),
            )
            .unwrap();
        assert!(reply.error.is_none());
        let docs = session
            .db
            .read(|view| crate::modules::ingest::search_document_ids(view, "", 1))
            .unwrap();
        let doc = docs.first().expect("合成来源 ID").as_str();
        let seed = |tx: &mut Tx<'_>| {
            parse::seed_current_text(tx, doc, &[("paragraph", None, "林老师", None)])
        };
        write_tx(session, seed);
        let (generation, block_id) = session
            .db
            .read(|view| {
                let head = parse::extraction_ir(view, doc)?.expect("IR");
                let blocks = parse::ir_blocks_after(view, doc, head.generation, None, 1)?;
                Ok((head.generation, blocks[0].block_id.clone()))
            })
            .expect("读取块标识");
        let proposal = |kind, start| SourceMention {
            block_seq: 0,
            block_id: block_id.clone(),
            span: Span { start, end: 9 },
            kind,
            column: None,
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
                    collect_terms: false,
                    column_hints: &[],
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
