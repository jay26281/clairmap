//! 提及与文档标签的 SQL（`ext_mention`、`ext_doc_tag`；ADR-0039 D94 第 2–5 点）。
//!
//! 写入按 D94 第 3 点：不存在 → 插入；存在且已墓碑 → 复活并更新可变列；存在且可变列不同 → 更新；
//! 本文档原有的、这次没出现的 → 打墓碑。**身份列（块 ID、区间、附加区间、抽取器、类型）与 `raw` 永不更新**：
//! [`UPDATE_MENTION`] 与 [`TOMBSTONE_MENTION`] 的列清单里没有它们（测试 `ers_002_update_statements_never_touch_identity_columns` 断言）。
//!
//! 提及的原文与规范值是资料里的文本，只存在加密库里：不进日志、错误信息与审计（LOG-004），
//! 所以这里读回的行类型不实现 `Debug`。

use std::collections::{HashMap, HashSet};

use clairmap_rules::engine::{CandidateMention, DocTagHit};

use crate::infra::db::{Param, Query, Row, SqlError, Tx};

/// 单条 `raw` 的字节数上限（迁移里 `ext_mention` 的 CHECK）。引擎按 `max_len` 丢弃超长的候选并计数
/// （`ExtractStats::dropped_oversize`）；这里在写库的边界上再拦一次，超长的候选不写、计入 `dropped`，
/// 免得一条超长值让整个写事务因约束冲突回滚。
pub(crate) const MENTION_RAW_MAX_BYTES: usize = 16 * 1024;

/// 只看同项目的严格命中，按规范值索引查不同资料，并核对当前可读状态。
pub(crate) fn independent_credential(
    view: &Query<'_>,
    doc: &str,
    canonical: &str,
) -> Result<bool, SqlError> {
    let docs = view.query_all(
        "SELECT DISTINCT document_id FROM ext_mention INDEXED BY ext_mention_value
         WHERE entity_type='credential' AND normalized=?1 AND document_id<>?2 AND deleted=0
           AND extractor_id='clairmap.rules' AND example=0 AND partial=0 AND unbound=0
           AND confidence>=0.80 ORDER BY document_id LIMIT 8",
        &[canonical.into(), doc.into()],
        |row| row.get_text(0),
    )?;
    for other in docs {
        if crate::modules::ingest::search_document(view, &other)?
            && let Some(head) = crate::modules::parse::extraction_ir(view, &other)?
            && super::super::graph_read::complete_rule_input(view, &other, head.generation)?
                .is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 提及的列清单（读回时按这个顺序取）。
const MENTION_COLUMNS: &str = "mention_id, document_id, block_id, span_start, span_end, parts, \
     entity_type, raw, normalized, canon_v, extractor_id, extractor_version, rule, pack_version, \
     confidence, attributes, example, partial, unbound, parent_id, deleted";

/// 插入一行提及：身份列与 `raw` 只在这里出现。
const INSERT_MENTION: &str = "INSERT INTO ext_mention (mention_id, document_id, block_id, \
     span_start, span_end, parts, entity_type, raw, normalized, canon_v, extractor_id, \
     extractor_version, rule, pack_version, confidence, attributes, example, partial, unbound, \
     parent_id, created_by, created_hlc) \
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, \
     ?19, ?20, ?21, ?22)";

/// 更新一行提及的**可变列**并复活（`deleted = 0`）：规则、包版本、置信度、属性、保留标记、规范值、父提及。
const UPDATE_MENTION: &str = "UPDATE ext_mention SET normalized = ?2, canon_v = ?3, rule = ?4, \
     pack_version = ?5, confidence = ?6, attributes = ?7, example = ?8, partial = ?9, \
     unbound = ?10, parent_id = ?11, deleted = 0, updated_by = ?12, updated_hlc = ?13 \
     WHERE mention_id = ?1";

/// 给一行提及打墓碑（`deleted = 1`）。
const TOMBSTONE_MENTION: &str = "UPDATE ext_mention SET deleted = 1, updated_by = ?2, \
     updated_hlc = ?3 WHERE mention_id = ?1 AND deleted = 0";

/// 文档标签的来源：只打标签的规则（关键词 / 正则）。
const TAG_SOURCE_RULE: &str = "rule";

/// 文档标签的来源：YARA 分类（切片 8，ADR-0039 D92）。
const TAG_SOURCE_YARA: &str = "yara";

const INSERT_TAG: &str = "INSERT INTO ext_doc_tag (tag_id, document_id, tag, source, rule, \
     pack_version, created_by, created_hlc) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)";

const UPDATE_TAG: &str = "UPDATE ext_doc_tag SET pack_version = ?2, deleted = 0, updated_by = ?3, \
     updated_hlc = ?4 WHERE tag_id = ?1";

const TOMBSTONE_TAG: &str = "UPDATE ext_doc_tag SET deleted = 1, updated_by = ?2, updated_hlc = ?3 \
     WHERE tag_id = ?1 AND deleted = 0";

/// 一份文档的提及写入结果（计数，进 `ExtractSummary` 与审计 detail）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct MentionDelta {
    /// 新插入的提及数。
    pub(crate) inserted: u64,
    /// 更新的提及数（可变列变了，或从墓碑复活）。
    pub(crate) updated: u64,
    /// 退役（打墓碑）的提及数。
    pub(crate) retired: u64,
    /// 从墓碑复活的提及数（计入 `updated`）。
    pub(crate) revived: u64,
    /// 在写库边界上因 `raw` 超长而丢弃的候选数。
    pub(crate) dropped: u64,
    /// 写入之后这份文档生效的提及数（`ext_doc_state.mentions`）。
    pub(crate) live: u64,
}

/// 一份文档的标签写入结果（计数）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TagDelta {
    /// 新插入的标签数。
    pub(crate) inserted: u64,
    /// 更新的标签数（包版本变了，或从墓碑复活）。
    pub(crate) updated: u64,
    /// 退役（打墓碑）的标签数。
    pub(crate) retired: u64,
}

/// 一行提及的可变列（比较“这次与库里是否相同”用）。
#[derive(PartialEq)]
struct Mutable {
    normalized: Option<String>,
    canon_v: Option<i64>,
    rule: Option<String>,
    pack_version: Option<String>,
    confidence: f64,
    attributes: String,
    example: bool,
    partial: bool,
    unbound: bool,
    parent_id: Option<String>,
}

/// 库里已有的一行提及（可变列 + 是否墓碑）。
struct Existing {
    mutable: Mutable,
    deleted: bool,
    raw: Option<String>,
}

/// 置信度写库前的规整：夹在 [0, 1]，NaN 按 0（引擎保证范围；这里只是不让一条坏值让整个写事务回滚）。
fn confidence_of(value: f32) -> f64 {
    if value.is_nan() {
        0.0
    } else {
        f64::from(value.clamp(0.0, 1.0))
    }
}

fn mutable_of(candidate: &CandidateMention) -> Mutable {
    Mutable {
        normalized: candidate.normalized.clone(),
        canon_v: candidate.canon_v.map(i64::from),
        rule: Some(candidate.rule.clone()),
        pack_version: Some(candidate.pack_version.clone()),
        confidence: confidence_of(candidate.confidence),
        attributes: serde_json::to_string(&candidate.attributes).unwrap_or_else(|_| "[]".into()),
        example: candidate.example,
        partial: candidate.partial,
        unbound: candidate.unbound,
        parent_id: candidate.parent.clone(),
    }
}

/// 在 `tx` 里写入一份文档的提及（调用方已核对解析代次并结束尝试）。见模块文档的写入规则。
///
/// `candidates` 是引擎去重后的候选（同一区间同一类型只留一行）；同一 ID 在候选里出现两次时，后一条按“更新”处理。
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn write_mentions(
    tx: &mut Tx<'_>,
    document_id: &str,
    candidates: &[CandidateMention],
) -> Result<MentionDelta, SqlError> {
    write_rule_mentions(tx, document_id, candidates, true)
}

pub(crate) fn write_rule_mentions(
    tx: &mut Tx<'_>,
    document_id: &str,
    candidates: &[CandidateMention],
    keep_column_scores: bool,
) -> Result<MentionDelta, SqlError> {
    replace_partition(
        tx,
        document_id,
        clairmap_rules::ENGINE_ID,
        &clairmap_rules::ENGINE_VERSION.to_string(),
        None,
        candidates,
        keep_column_scores,
    )
}

/// 一次替换只拥有同一抽取器版本及固定任务分区的提及。
pub(crate) fn write_mention_partition(
    tx: &mut Tx<'_>,
    document_id: &str,
    extractor: &str,
    version: &str,
    partition: Option<&str>,
    candidates: &[CandidateMention],
) -> Result<MentionDelta, SqlError> {
    replace_partition(
        tx,
        document_id,
        extractor,
        version,
        partition,
        candidates,
        false,
    )
}

fn replace_partition(
    tx: &mut Tx<'_>,
    document_id: &str,
    extractor: &str,
    version: &str,
    partition: Option<&str>,
    candidates: &[CandidateMention],
    keep_column_scores: bool,
) -> Result<MentionDelta, SqlError> {
    let mut delta = MentionDelta::default();
    let mut existing: HashMap<String, Existing> = tx
        .query_all(
            "SELECT mention_id, normalized, canon_v, rule, pack_version, confidence, \
             attributes, example, partial, unbound, parent_id, deleted, \
             CASE WHEN ?4 IS NOT NULL THEN raw END \
             FROM ext_mention WHERE document_id = ?1 AND extractor_id = ?2 \
             AND (?4 IS NULL OR (extractor_version = ?3 AND EXISTS ( \
               SELECT 1 FROM json_each(ext_mention.attributes) a \
               WHERE json_extract(a.value, '$.name') = 'source_partition' \
                 AND (json_extract(a.value, '$.value') = ?4 OR \
                   (deleted=1 AND extractor_id='clairmap.llm' AND \
                    ((?4='note_extract' AND json_extract(a.value, '$.value')='block_extract') OR \
                     (?4='block_extract' AND json_extract(a.value, '$.value')='note_extract')))))))",
            &[
                Param::from(document_id),
                Param::from(extractor),
                Param::from(version),
                Param::from(partition),
            ],
            |row| {
                Ok((
                    row.get_text(0)?,
                    Existing {
                        mutable: Mutable {
                            normalized: row.get_opt_text(1)?,
                            canon_v: row.get_opt_i64(2)?,
                            rule: row.get_opt_text(3)?,
                            pack_version: row.get_opt_text(4)?,
                            confidence: row.get_f64(5)?,
                            attributes: row.get_text(6)?,
                            example: row.get_i64(7)? != 0,
                            partial: row.get_i64(8)? != 0,
                            unbound: row.get_i64(9)? != 0,
                            parent_id: row.get_opt_text(10)?,
                        },
                        deleted: row.get_i64(11)? != 0,
                        raw: row.get_opt_text(12)?,
                    },
                ))
            },
        )?
        .into_iter()
        .collect();
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    let live_before = existing.values().filter(|row| !row.deleted).count() as u64;
    let mut seen: HashSet<&str> = HashSet::with_capacity(candidates.len());
    for candidate in candidates {
        if candidate.raw.len() > MENTION_RAW_MAX_BYTES {
            delta.dropped += 1;
            continue;
        }
        seen.insert(candidate.id.as_str());
        let mut mutable = mutable_of(candidate);
        if extractor == clairmap_rules::ENGINE_ID {
            let prior = existing
                .get(&candidate.id)
                .map(|row| row.mutable.attributes.as_str());
            let attr = super::super::column::SCORE_ATTRIBUTE;
            if prior.is_some_and(|text| text.contains(attr))
                || candidate.attributes.iter().any(|a| a.name == attr)
            {
                (mutable.confidence, mutable.attributes) = super::super::column::on_rule_replace(
                    candidate.entity_type,
                    keep_column_scores
                        && !candidate.example
                        && !candidate.partial
                        && !candidate.unbound
                        && candidate.parts.is_empty(),
                    mutable.confidence,
                    &candidate.attributes,
                    prior,
                )?;
            }
        }
        match existing.get(&candidate.id) {
            None => {
                let parts = if candidate.parts.is_empty() {
                    None
                } else {
                    Some(
                        serde_json::to_string(&candidate.parts)
                            .map_err(|_| SqlError::row_shape(0))?,
                    )
                };
                tx.execute(
                    INSERT_MENTION,
                    &[
                        Param::from(candidate.id.as_str()),
                        Param::from(document_id),
                        Param::from(candidate.block_id.as_str()),
                        Param::from(i64::from(candidate.span.start)),
                        Param::from(i64::from(candidate.span.end)),
                        Param::from(parts.as_deref()),
                        Param::from(
                            crate::infra::db::enum_text(&candidate.entity_type)
                                .unwrap_or_default()
                                .as_str(),
                        ),
                        Param::from(candidate.raw.as_str()),
                        Param::from(mutable.normalized.as_deref()),
                        Param::from(mutable.canon_v),
                        Param::from(extractor),
                        Param::from(version),
                        Param::from(mutable.rule.as_deref()),
                        Param::from(mutable.pack_version.as_deref()),
                        Param::from(mutable.confidence),
                        Param::from(mutable.attributes.as_str()),
                        Param::from(mutable.example),
                        Param::from(mutable.partial),
                        Param::from(mutable.unbound),
                        Param::from(mutable.parent_id.as_deref()),
                        Param::from(client.as_str()),
                        Param::from(hlc),
                    ],
                )?;
                delta.inserted += 1;
                existing.insert(
                    candidate.id.clone(),
                    Existing {
                        mutable,
                        deleted: false,
                        raw: partition.map(|_| candidate.raw.clone()),
                    },
                );
            }
            // 同一 ID 的原文不可变。拒绝整次替换，不能让新元数据指向旧字节。
            Some(row) if row.raw.as_ref().is_some_and(|raw| raw != &candidate.raw) => {
                return Err(SqlError::row_shape(12));
            }
            Some(row) if row.deleted || row.mutable != mutable => {
                delta.revived += u64::from(row.deleted);
                tx.execute(
                    UPDATE_MENTION,
                    &[
                        Param::from(candidate.id.as_str()),
                        Param::from(mutable.normalized.as_deref()),
                        Param::from(mutable.canon_v),
                        Param::from(mutable.rule.as_deref()),
                        Param::from(mutable.pack_version.as_deref()),
                        Param::from(mutable.confidence),
                        Param::from(mutable.attributes.as_str()),
                        Param::from(mutable.example),
                        Param::from(mutable.partial),
                        Param::from(mutable.unbound),
                        Param::from(mutable.parent_id.as_deref()),
                        Param::from(client.as_str()),
                        Param::from(hlc),
                    ],
                )?;
                delta.updated += 1;
                existing.insert(
                    candidate.id.clone(),
                    Existing {
                        mutable,
                        deleted: false,
                        raw: partition.map(|_| candidate.raw.clone()),
                    },
                );
            }
            Some(_) => {}
        }
    }
    // 本文档原有的、这次没出现的生效提及退役（墓碑，不物理删除）。
    let mut vanished: Vec<&String> = existing
        .iter()
        .filter(|(id, row)| !row.deleted && !seen.contains(id.as_str()))
        .map(|(id, _)| id)
        .collect();
    vanished.sort_unstable();
    for id in vanished {
        tx.execute(
            TOMBSTONE_MENTION,
            &[
                Param::from(id.as_str()),
                Param::from(client.as_str()),
                Param::from(hlc),
            ],
        )?;
        delta.retired += 1;
    }
    delta.live = live_before + delta.inserted + delta.revived - delta.retired;
    Ok(delta)
}

pub(crate) fn retire_model_column(
    tx: &mut Tx<'_>,
    doc: &str,
    extractor: &str,
    version: &str,
    header: &str,
) -> Result<u64, SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    Ok(tx.execute(
        "UPDATE ext_mention SET deleted = 1, updated_by = ?5, updated_hlc = ?6 \
         WHERE document_id = ?1 AND extractor_id = ?2 AND extractor_version = ?3 AND deleted = 0 \
           AND EXISTS (SELECT 1 FROM json_each(ext_mention.attributes) a \
               WHERE json_extract(a.value, '$.name') = 'model_column' \
                 AND json_extract(a.value, '$.value') = ?4)",
        &[
            Param::from(doc),
            Param::from(extractor),
            Param::from(version),
            Param::from(header),
            Param::from(client.as_str()),
            Param::from(hlc),
        ],
    )? as u64)
}

/// 只读较新的退役修订。规则接管可以退役模型提及，同时让该列继续支持活跃的规则提及。
pub(in super::super) fn retired_model_headers_since(
    view: &Query<'_>,
    document: &str,
    extractor: &str,
    version: &str,
    after: i64,
) -> Result<HashMap<String, i64>, SqlError> {
    view.query_all(
        "WITH retired AS ( \
             SELECT json_extract(c.value, '$.value') AS header, max(m.updated_hlc) AS revision \
             FROM ext_mention m JOIN json_each(m.attributes) c \
             WHERE m.document_id = ?1 AND m.extractor_id = ?2 AND m.extractor_version = ?3 \
               AND json_extract(c.value, '$.name') = 'model_column' \
               AND EXISTS (SELECT 1 FROM json_each(m.attributes) p \
                   WHERE json_extract(p.value, '$.name') = 'source_partition' \
                     AND json_extract(p.value, '$.value') = 'header_map') \
             GROUP BY header HAVING min(m.deleted) = 1 AND max(m.updated_hlc) > ?4 \
         ), live_support AS ( \
             SELECT DISTINCT json_extract( \
                 CASE WHEN json_valid(a.value ->> '$.value') THEN a.value ->> '$.value' END, \
                 '$.header') AS header \
             FROM ext_mention r JOIN json_each(r.attributes) a \
             WHERE r.document_id = ?1 AND r.extractor_id = ?5 AND r.deleted = 0 \
               AND a.value ->> '$.name' = ?6 \
         ) \
         SELECT retired.header, retired.revision FROM retired \
         LEFT JOIN live_support USING (header) WHERE live_support.header IS NULL",
        &[
            document.into(),
            extractor.into(),
            version.into(),
            after.into(),
            clairmap_rules::ENGINE_ID.into(),
            super::super::column::SCORE_ATTRIBUTE.into(),
        ],
        |row| Ok((row.get_text(0)?, row.get_i64(1)?)),
    )
    .map(|headers| headers.into_iter().collect())
}

/// 整份资料或一个已有精确归属证明的生产分区。不从块 ID 推算解析代次。
pub(in super::super) fn retire_mentions(
    tx: &mut Tx<'_>,
    document: &str,
    extractor: Option<&str>,
    partition: Option<&str>,
) -> Result<u64, SqlError> {
    let client = tx.client_id().to_owned();
    let revision = tx.hlc_packed();
    Ok(tx.execute(
        "UPDATE ext_mention SET deleted=1, updated_by=?4, updated_hlc=?5 \
         WHERE document_id=?1 AND deleted=0 AND (?2 IS NULL OR extractor_id=?2) \
         AND (?3 IS NULL OR EXISTS (SELECT 1 FROM json_each(ext_mention.attributes) a \
            WHERE json_extract(a.value, '$.name')='source_partition' \
              AND json_extract(a.value, '$.value')=?3))",
        &[
            document.into(),
            extractor.into(),
            partition.into(),
            client.as_str().into(),
            revision.into(),
        ],
    )? as u64)
}

pub(in super::super) fn retire_tags(
    tx: &mut Tx<'_>,
    document: &str,
    source: Option<&str>,
) -> Result<u64, SqlError> {
    let client = tx.client_id().to_owned();
    let revision = tx.hlc_packed();
    Ok(tx.execute(
        "UPDATE ext_doc_tag SET deleted=1, updated_by=?3, updated_hlc=?4 \
         WHERE document_id=?1 AND deleted=0 AND (?2 IS NULL OR source=?2)",
        &[
            document.into(),
            source.into(),
            client.as_str().into(),
            revision.into(),
        ],
    )? as u64)
}

/// 在 `tx` 里写入一份文档的标签：与提及同样的“插入 / 更新 / 复活 / 墓碑”，**只动 `source = 'rule'` 的行**
/// （YARA 的标签由 `classify` 各自更新，D98 第 5 点）。标签的 ID 含来源、规则与标签，所以身份列只有包版本可变。
pub(crate) fn write_doc_tags(
    tx: &mut Tx<'_>,
    document_id: &str,
    tags: &[DocTagHit],
) -> Result<TagDelta, SqlError> {
    write_tags(
        tx,
        document_id,
        TAG_SOURCE_RULE,
        tags.iter().map(|tag| {
            (
                tag.id.as_str(),
                tag.tag.as_str(),
                tag.rule.as_str(),
                tag.pack_version.as_str(),
            )
        }),
    )
}

/// 要写入的一个 YARA 标签：命中的规则（`rule`，`<包 ID>/<规则 ID>`）在规则包里声明的一个 `tag`。
/// `id` 是 `clairmap_rules::ids::doc_tag_id(document_id, "yara", rule, tag)`。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct YaraTag<'a> {
    pub(crate) id: &'a str,
    pub(crate) tag: &'a str,
    pub(crate) rule: &'a str,
    pub(crate) pack_version: &'a str,
}

/// 在 `tx` 里写入一份文档的 YARA 标签（`source = 'yara'`，ADR-0039 D92 第 2 点）：与 [`write_doc_tags`] 同一套
/// “插入 / 更新 / 复活 / 墓碑”，**只动 `source = 'yara'` 的行**；本次没命中的旧 `yara` 标签打墓碑，之后再命中则复活。
pub(crate) fn write_yara_tags(
    tx: &mut Tx<'_>,
    document_id: &str,
    tags: &[YaraTag<'_>],
) -> Result<TagDelta, SqlError> {
    write_tags(
        tx,
        document_id,
        TAG_SOURCE_YARA,
        tags.iter()
            .map(|tag| (tag.id, tag.tag, tag.rule, tag.pack_version)),
    )
}

/// 标签写入的主体（两种来源共用）：每项是（标签 ID，标签，规则引用，包版本）。只动 `source` 等于给定值的行。
fn write_tags<'a>(
    tx: &mut Tx<'_>,
    document_id: &str,
    source: &str,
    tags: impl ExactSizeIterator<Item = (&'a str, &'a str, &'a str, &'a str)>,
) -> Result<TagDelta, SqlError> {
    let mut delta = TagDelta::default();
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    let mut existing: HashMap<String, (String, bool)> = tx
        .query_all(
            "SELECT tag_id, pack_version, deleted FROM ext_doc_tag \
             WHERE document_id = ?1 AND source = ?2",
            &[Param::from(document_id), Param::from(source)],
            |row| Ok((row.get_text(0)?, (row.get_text(1)?, row.get_i64(2)? != 0))),
        )?
        .into_iter()
        .collect();
    let mut seen: HashSet<&str> = HashSet::with_capacity(tags.len());
    for (id, tag, rule, pack_version) in tags {
        seen.insert(id);
        match existing.get(id) {
            None => {
                tx.execute(
                    INSERT_TAG,
                    &[
                        Param::from(id),
                        Param::from(document_id),
                        Param::from(tag),
                        Param::from(source),
                        Param::from(rule),
                        Param::from(pack_version),
                        Param::from(client.as_str()),
                        Param::from(hlc),
                    ],
                )?;
                delta.inserted += 1;
                existing.insert(id.to_string(), (pack_version.to_string(), false));
            }
            Some((version, deleted)) if *deleted || *version != pack_version => {
                tx.execute(
                    UPDATE_TAG,
                    &[
                        Param::from(id),
                        Param::from(pack_version),
                        Param::from(client.as_str()),
                        Param::from(hlc),
                    ],
                )?;
                delta.updated += 1;
                existing.insert(id.to_string(), (pack_version.to_string(), false));
            }
            Some(_) => {}
        }
    }
    let mut vanished: Vec<&String> = existing
        .iter()
        .filter(|(id, (_, deleted))| !*deleted && !seen.contains(id.as_str()))
        .map(|(id, _)| id)
        .collect();
    vanished.sort_unstable();
    for id in vanished {
        tx.execute(
            TOMBSTONE_TAG,
            &[
                Param::from(id.as_str()),
                Param::from(client.as_str()),
                Param::from(hlc),
            ],
        )?;
        delta.retired += 1;
    }
    Ok(delta)
}

// ---------------------------------------------------------------------------------------------
// 读取
// ---------------------------------------------------------------------------------------------

/// 读回的一行提及。刻意不实现 `Debug`（原文与规范值是资料内容）。
#[derive(Clone, PartialEq)]
pub(crate) struct StoredMention {
    pub(crate) id: String,
    pub(crate) document_id: String,
    pub(crate) block_id: String,
    pub(crate) span_start: u64,
    pub(crate) span_end: u64,
    /// 附加区间的 JSON（`Vec<MentionPart>`）；没有时为空。
    pub(crate) parts: Option<String>,
    pub(crate) entity_type: String,
    pub(crate) raw: String,
    pub(crate) normalized: Option<String>,
    pub(crate) canon_v: Option<u32>,
    pub(crate) extractor_id: String,
    pub(crate) extractor_version: String,
    pub(crate) rule: Option<String>,
    pub(crate) pack_version: Option<String>,
    pub(crate) confidence: f64,
    /// 属性的 JSON（`Vec<AttributePair>`）。
    pub(crate) attributes: String,
    pub(crate) example: bool,
    pub(crate) partial: bool,
    pub(crate) unbound: bool,
    pub(crate) parent_id: Option<String>,
    pub(crate) deleted: bool,
}

fn mention_from_row(row: &Row<'_>) -> Result<StoredMention, SqlError> {
    let span = |index: usize| -> Result<u64, SqlError> {
        u64::try_from(row.get_i64(index)?).map_err(|_| SqlError::row_shape(index))
    };
    let flag = |index: usize| -> Result<bool, SqlError> { Ok(row.get_i64(index)? != 0) };
    let canon_v = match row.get_opt_i64(9)? {
        Some(value) => Some(u32::try_from(value).map_err(|_| SqlError::row_shape(9))?),
        None => None,
    };
    Ok(StoredMention {
        id: row.get_text(0)?,
        document_id: row.get_text(1)?,
        block_id: row.get_text(2)?,
        span_start: span(3)?,
        span_end: span(4)?,
        parts: row.get_opt_text(5)?,
        entity_type: row.get_text(6)?,
        raw: row.get_text(7)?,
        normalized: row.get_opt_text(8)?,
        canon_v,
        extractor_id: row.get_text(10)?,
        extractor_version: row.get_text(11)?,
        rule: row.get_opt_text(12)?,
        pack_version: row.get_opt_text(13)?,
        confidence: row.get_f64(14)?,
        attributes: row.get_text(15)?,
        example: flag(16)?,
        partial: flag(17)?,
        unbound: flag(18)?,
        parent_id: row.get_opt_text(19)?,
        deleted: flag(20)?,
    })
}

/// 同一文档的生效提及；投影必须拿齐，不按当前页或赢家过滤。
pub(crate) fn active_for_document(
    view: &Query<'_>,
    document: &str,
    limit: u32,
) -> Result<Vec<StoredMention>, SqlError> {
    view.query_all(
        &format!("SELECT {MENTION_COLUMNS} FROM ext_mention WHERE document_id = ?1 AND deleted = 0 LIMIT ?2"),
        &[Param::from(document), Param::from(limit)],
        mention_from_row,
    )
}

pub(crate) fn rule_hit_counts(
    view: &Query<'_>,
    doc: &str,
) -> Result<HashMap<String, u32>, SqlError> {
    view.query_all(
        "SELECT block_id, count(*) FROM ext_mention WHERE document_id = ?1 AND deleted = 0 AND extractor_id = ?2 AND example = 0 AND partial = 0 GROUP BY block_id",
        &[Param::from(doc), Param::from(clairmap_rules::ENGINE_ID)],
        |row| Ok((row.get_text(0)?, u32::try_from(row.get_i64(1)?).unwrap_or(u32::MAX))),
    ).map(|rows| rows.into_iter().collect())
}

/// [`rule_hit_rows`] 一次至多取的行数。
pub(crate) const RULE_HIT_LIMIT: usize = 20_000;

pub(crate) fn rule_hit_rows(view: &Query<'_>, doc: &str) -> Result<Vec<StoredMention>, SqlError> {
    view.query_all(
        &format!("SELECT {MENTION_COLUMNS} FROM ext_mention WHERE document_id = ?1 AND deleted = 0 AND extractor_id = ?2 AND rule IS NOT NULL AND example = 0 AND partial = 0 ORDER BY rule, block_id, span_start, mention_id LIMIT {RULE_HIT_LIMIT}"),
        &[Param::from(doc), Param::from(clairmap_rules::ENGINE_ID)], mention_from_row,
    )
}

pub(crate) fn duplicate_model_hosts(
    view: &Query<'_>,
    doc: &str,
) -> Result<Vec<(String, String, String)>, SqlError> {
    view.query_all(
        "SELECT r.mention_id, m.mention_id, c.value ->> '$.value' \
         FROM ext_mention m INDEXED BY ext_mention_doc \
         JOIN ext_mention r INDEXED BY ext_mention_block ON r.block_id=m.block_id AND r.document_id=m.document_id \
           AND r.span_start=m.span_start AND r.span_end=m.span_end AND r.raw=m.raw \
         JOIN json_each(m.attributes) p JOIN json_each(m.attributes) c \
         WHERE m.document_id=?1 AND m.extractor_id='clairmap.llm' AND m.entity_type='host' AND m.deleted=0 \
           AND p.value ->> '$.name'='source_partition' AND p.value ->> '$.value'='header_map' \
           AND c.value ->> '$.name'='model_column' AND m.parts IS NULL \
           AND r.extractor_id='clairmap.rules' AND r.entity_type='host' AND r.deleted=0 \
           AND r.parts IS NULL AND r.example=0 AND r.partial=0 AND r.unbound=0",
        &[doc.into()],
        |row| Ok((row.get_text(0)?, row.get_text(1)?, row.get_text(2)?)),
    )
}

pub(crate) fn retire_duplicate_host(tx: &mut Tx<'_>, id: &str) -> Result<(), SqlError> {
    let client = tx.client_id().to_owned();
    tx.execute(
        TOMBSTONE_MENTION,
        &[id.into(), client.as_str().into(), tx.hlc_packed().into()],
    )?;
    Ok(())
}

/// 当前规则提及，或只取需要还原基础置信度的提及。
pub(crate) fn column_score_rows(
    view: &Query<'_>,
    doc: &str,
    all: bool,
) -> Result<Vec<StoredMention>, SqlError> {
    view.query_all(
        &format!("SELECT {MENTION_COLUMNS} FROM ext_mention WHERE document_id = ?1 AND extractor_id = ?2 \
        AND ((?3 AND deleted = 0) OR EXISTS (SELECT 1 FROM json_each(ext_mention.attributes) a WHERE json_extract(a.value, '$.name') = ?4)) ORDER BY mention_id"),
        &[Param::from(doc), Param::from(clairmap_rules::ENGINE_ID), Param::from(all), Param::from(super::super::column::SCORE_ATTRIBUTE)],
        mention_from_row,
    )
}

pub(crate) fn set_column_score(
    tx: &mut Tx<'_>,
    id: &str,
    confidence: f64,
    attrs: &str,
) -> Result<u64, SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    Ok(tx.execute(
        "UPDATE ext_mention SET confidence = ?2, attributes = ?3, updated_by = ?4, updated_hlc = ?5 WHERE mention_id = ?1",
        &[Param::from(id), Param::from(confidence), Param::from(attrs), Param::from(client.as_str()), Param::from(hlc)],
    )? as u64)
}

/// `mention show`：按 ID 取一行（含墓碑）。
pub(crate) fn mention_by_id(view: &Query<'_>, id: &str) -> Result<Option<StoredMention>, SqlError> {
    view.query_opt(
        &format!("SELECT {MENTION_COLUMNS} FROM ext_mention WHERE mention_id = ?1"),
        &[Param::from(id)],
        mention_from_row,
    )
}

/// `mention list` 的一页的筛选与位置（由 `status::mention_page` 从契约参数构造）。
pub(crate) struct PageQuery<'a> {
    /// 只列这一份文档的提及。
    pub(crate) document_id: Option<&'a str>,
    /// 只列这一类型的提及（类型代码）。
    pub(crate) entity_type: Option<&'a str>,
    /// 只列这条规则命中的提及。
    pub(crate) rule: Option<&'a str>,
    /// 只列带这个保留标记的提及：`example`、`partial`、`unbound` 之一（常量列名，不是用户输入）。
    pub(crate) flag_column: Option<&'static str>,
    /// 也列出已退役（墓碑）的提及。
    pub(crate) include_retired: bool,
    /// 键集位置：上一页最后一行的（文档 ID，块 ID，起始偏移，提及 ID）；第一页为空。
    pub(crate) after: Option<(&'a str, &'a str, i64, &'a str)>,
    /// 遮挡模式不交付起始字节偏移；游标由现存提及 ID 还原排序键。
    pub(crate) after_id: Option<&'a str>,
    /// 至多取多少行（调用方已钳制）。
    pub(crate) limit: u32,
}

/// `mention list` 的一页：按（文档 ID，块 ID，起始偏移，提及 ID）升序的键集分页。
pub(crate) fn mention_page(
    view: &Query<'_>,
    query: &PageQuery<'_>,
) -> Result<Vec<StoredMention>, SqlError> {
    // `flag_column` 只取自 [`PageQuery`] 的常量（由枚举映射而来），不是用户输入。
    let flag = query
        .flag_column
        .map_or_else(|| "0".to_string(), |column| format!("{column} = 1"));
    let row = query
        .after_id
        .map(|id| mention_by_id(view, id))
        .transpose()?
        .flatten();
    let after = if let Some(row) = row.as_ref() {
        Some((
            row.document_id.as_str(),
            row.block_id.as_str(),
            row.span_start as i64,
            row.id.as_str(),
        ))
    } else if query.after_id.is_some() {
        return Err(SqlError::invalid_input("提及列表的游标已失效"));
    } else {
        query.after
    };
    let (has_after, document_id, block_id, span_start, mention_id) = match after {
        Some((document, block, start, id)) => (1_i64, document, block, start, id),
        None => (0, "", "", 0, ""),
    };
    let mut rows = Vec::new();
    let mut active_doc = None;
    let mut position = (
        has_after,
        document_id.to_owned(),
        block_id.to_owned(),
        span_start,
        mention_id.to_owned(),
    );
    while rows.len() < query.limit as usize {
        let (has_after, document_id, block_id, span_start, mention_id) = &position;
        let batch = view.query_all(
            &format!(
                "SELECT {MENTION_COLUMNS} FROM ext_mention \
             WHERE (?1 IS NULL OR document_id = ?1) \
               AND (?2 IS NULL OR entity_type = ?2) \
               AND (?3 IS NULL OR rule = ?3) \
               AND (?4 = 0 OR {flag}) \
               AND (?5 = 1 OR deleted = 0) \
               AND (?6 = 0 OR (document_id, block_id, span_start, mention_id) > (?7, ?8, ?9, ?10)) \
             ORDER BY document_id, block_id, span_start, mention_id LIMIT ?11"
            ),
            &[
                Param::from(query.document_id),
                Param::from(query.entity_type),
                Param::from(query.rule),
                Param::from(query.flag_column.is_some()),
                Param::from(query.include_retired),
                Param::from(*has_after),
                Param::from(document_id),
                Param::from(block_id),
                Param::from(*span_start),
                Param::from(mention_id),
                Param::from(query.limit),
            ],
            mention_from_row,
        )?;
        if batch.is_empty() {
            break;
        }
        for row in batch {
            if active_doc
                .as_ref()
                .is_none_or(|(id, _): &(String, bool)| id != &row.document_id)
            {
                active_doc = Some((
                    row.document_id.clone(),
                    crate::modules::ingest::search_document(view, &row.document_id)?,
                ));
            }
            if active_doc.as_ref().is_some_and(|(_, current)| *current) {
                position = (
                    1,
                    row.document_id.clone(),
                    row.block_id.clone(),
                    row.span_start.min(i64::MAX as u64) as i64,
                    row.id.clone(),
                );
                rows.push(row);
                if rows.len() == query.limit as usize {
                    break;
                }
            } else {
                // 整份资料已经退出，键集直接跳到下一份，避免逐页扫描墓碑。
                position = (
                    1,
                    row.document_id,
                    "\u{10ffff}".into(),
                    i64::MAX,
                    String::new(),
                );
            }
        }
    }
    Ok(rows)
}

#[derive(Clone, Copy)]
pub(in crate::modules::extract) struct MentionDetailRows {
    pub(in crate::modules::extract) candidates: bool,
    pub(in crate::modules::extract) children: bool,
}

/// 按页复用两个存在性查询。匹配谓词与下面的逐条读取相同；子提及仍由逐条读取核对文档可见性。
pub(in crate::modules::extract) fn mention_detail_rows(
    view: &Query<'_>,
    ids: &[&str],
) -> Result<HashMap<String, MentionDetailRows>, SqlError> {
    let ids = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    Ok(view
        .query_all(
            "SELECT source.mention_id,
                EXISTS (SELECT 1 FROM ext_mention AS candidate
                        WHERE candidate.document_id = source.document_id
                          AND candidate.block_id = source.block_id
                          AND candidate.span_start = source.span_start
                          AND candidate.span_end = source.span_end
                          AND candidate.mention_id <> source.mention_id
                          AND candidate.deleted = 0),
                EXISTS (SELECT 1 FROM ext_mention AS child
                        WHERE child.parent_id = source.mention_id AND child.deleted = 0)
             FROM json_each(?1) AS ids
             JOIN ext_mention AS source ON source.mention_id = ids.value",
            &[Param::from(ids.as_str())],
            |row| {
                Ok((
                    row.get_text(0)?,
                    MentionDetailRows {
                        candidates: row.get_i64(1)? != 0,
                        children: row.get_i64(2)? != 0,
                    },
                ))
            },
        )?
        .into_iter()
        .collect())
}

/// `mention show` 的同区间其他候选：同一文档、同一块、同一区间上别的提及（生效的），按类型与提及 ID 排序。
pub(crate) fn same_span_candidates(
    view: &Query<'_>,
    mention: &StoredMention,
) -> Result<Vec<StoredMention>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {MENTION_COLUMNS} FROM ext_mention \
             WHERE document_id = ?1 AND block_id = ?2 AND span_start = ?3 AND span_end = ?4 \
               AND mention_id <> ?5 AND deleted = 0 \
             ORDER BY entity_type, mention_id LIMIT 1000"
        ),
        &[
            Param::from(mention.document_id.as_str()),
            Param::from(mention.block_id.as_str()),
            Param::from(mention.span_start.min(i64::MAX as u64) as i64),
            Param::from(mention.span_end.min(i64::MAX as u64) as i64),
            Param::from(mention.id.as_str()),
        ],
        mention_from_row,
    )
}

/// `mention show` 的子提及：以 `parent_id` 为父的生效提及，按块与区间排序。
pub(crate) fn children_of(
    view: &Query<'_>,
    parent_id: &str,
) -> Result<Vec<StoredMention>, SqlError> {
    let mut rows = view.query_all(
        &format!(
            "SELECT {MENTION_COLUMNS} FROM ext_mention \
             WHERE parent_id = ?1 AND deleted = 0 ORDER BY block_id, span_start, mention_id LIMIT 1000"
        ),
        &[Param::from(parent_id)],
        mention_from_row,
    )?;
    let mut visible = Vec::with_capacity(rows.len());
    for row in rows.drain(..) {
        if crate::modules::ingest::search_document(view, &row.document_id)? {
            visible.push(row);
        }
    }
    Ok(visible)
}

// 三条计数各分“全项目”和“一份资料”两条语句。合成一条 `?1 IS NULL OR document_id = ?1` 时
// SQLite 用不上按资料的索引，查一份资料也要扫全项目的行。
const TYPE_COUNTS: &str = "SELECT entity_type, count(*) FROM ext_mention \
     WHERE deleted = 0 GROUP BY entity_type ORDER BY entity_type";
const TYPE_COUNTS_OF_DOCUMENT: &str = "SELECT entity_type, count(*) FROM ext_mention \
     WHERE deleted = 0 AND document_id = ?1 GROUP BY entity_type ORDER BY entity_type";
const PROJECT_MENTION_COUNTS: &str =
    "SELECT entity_type, count(*), sum(example), sum(partial), sum(unbound)
     FROM ext_mention INDEXED BY ext_mention_status_counts WHERE deleted = 0
     GROUP BY entity_type ORDER BY entity_type";
const FLAG_COUNTS: &str = "SELECT coalesce(sum(example), 0), coalesce(sum(partial), 0), coalesce(sum(unbound), 0) \
     FROM ext_mention WHERE deleted = 0";
const FLAG_COUNTS_OF_DOCUMENT: &str = "SELECT coalesce(sum(example), 0), coalesce(sum(partial), 0), coalesce(sum(unbound), 0) \
     FROM ext_mention WHERE deleted = 0 AND document_id = ?1";
const TAG_COUNTS: &str = "SELECT tag, count(DISTINCT document_id) FROM ext_doc_tag \
     WHERE deleted = 0 GROUP BY tag ORDER BY tag";
const TAG_COUNTS_OF_DOCUMENT: &str = "SELECT tag, count(DISTINCT document_id) FROM ext_doc_tag \
     WHERE deleted = 0 AND document_id = ?1 GROUP BY tag ORDER BY tag";

/// 有资料 ID 时用按资料的语句并绑定它，没有时用全项目的语句。
fn scoped<'a>(
    project: &'static str,
    of_document: &'static str,
    document_id: Option<&'a str>,
) -> (&'static str, Vec<Param<'a>>) {
    match document_id {
        Some(id) => (of_document, vec![Param::from(id)]),
        None => (project, Vec::new()),
    }
}

/// 生效的提及按实体类型的计数（墓碑不算）；`document_id` 为 `Some` 时只数那份文档。
pub(crate) fn count_mentions_by_type(
    view: &Query<'_>,
    document_id: Option<&str>,
) -> Result<Vec<(String, u64)>, SqlError> {
    let (sql, params) = scoped(TYPE_COUNTS, TYPE_COUNTS_OF_DOCUMENT, document_id);
    view.query_all(sql, &params, |row| {
        Ok((row.get_text(0)?, count_of(row.get_i64(1)?)))
    })
}

/// 全项目一起数类型与标记，沿覆盖索引的类型顺序分组。
pub(crate) fn project_mention_counts(
    view: &Query<'_>,
) -> Result<
    (
        Vec<(String, u64)>,
        clairmap_contracts::extract_cmd::FlagCounts,
    ),
    SqlError,
> {
    let mut counts = Vec::new();
    let mut flags = clairmap_contracts::extract_cmd::FlagCounts {
        example: 0,
        partial: 0,
        unbound: 0,
    };
    view.for_each(PROJECT_MENTION_COUNTS, &[], |row| {
        counts.push((row.get_text(0)?, count_of(row.get_i64(1)?)));
        flags.example += count_of(row.get_i64(2)?);
        flags.partial += count_of(row.get_i64(3)?);
        flags.unbound += count_of(row.get_i64(4)?);
        Ok(true)
    })?;
    Ok((counts, flags))
}

/// 带保留标记的生效提及数：（示例值，掩码值，裸端口）。
pub(crate) fn flag_counts(
    view: &Query<'_>,
    document_id: Option<&str>,
) -> Result<(u64, u64, u64), SqlError> {
    let (sql, params) = scoped(FLAG_COUNTS, FLAG_COUNTS_OF_DOCUMENT, document_id);
    view.query_row(sql, &params, |row| {
        Ok((
            count_of(row.get_i64(0)?),
            count_of(row.get_i64(1)?),
            count_of(row.get_i64(2)?),
        ))
    })
}

/// 生效的文档标签按标签的计数（墓碑不算；每个标签的文档数）；`document_id` 为 `Some` 时只数那份文档。
pub(crate) fn tag_counts(
    view: &Query<'_>,
    document_id: Option<&str>,
) -> Result<Vec<(String, u64)>, SqlError> {
    let (sql, params) = scoped(TAG_COUNTS, TAG_COUNTS_OF_DOCUMENT, document_id);
    view.query_all(sql, &params, |row| {
        Ok((row.get_text(0)?, count_of(row.get_i64(1)?)))
    })
}

/// INTEGER 列读回 `u64`：负数（约束不允许，实际不可能）按 0。
fn count_of(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

// 保留新增计数索引前按类型与规范值查找规则提及的执行计划。
const CHANGED_READING_MODEL_SOURCES: &str =
    "WITH modeled AS MATERIALIZED (
         SELECT m.*, EXISTS(SELECT 1 FROM json_each(m.attributes) a
           WHERE a.value->>'name'='source_partition' AND a.value->>'value'='header_map') AS header
         FROM json_each(?1) j CROSS JOIN ext_mention m ON m.document_id=j.value
         WHERE m.deleted=0 AND m.extractor_id='clairmap.llm' AND m.example=0
     )
     SELECT m.document_id, max(m.header),
         max(NOT m.header AND NOT EXISTS(
             SELECT 1 FROM ext_mention r INDEXED BY ext_mention_value
             WHERE r.block_id=m.block_id AND r.document_id=m.document_id
               AND r.span_start=m.span_start AND r.span_end=m.span_end
               AND r.entity_type=m.entity_type AND r.normalized IS m.normalized AND r.parts IS m.parts
               AND r.extractor_id='clairmap.rules' AND r.deleted=0 AND r.example=0 AND r.partial=0))
     FROM modeled m GROUP BY m.document_id";

/// 生效的模型表头、没有规则来源替代的模型正文提及。判断只读证据的标识，不返回值。
pub(crate) fn changed_reading_model_sources(
    view: &Query<'_>,
    ids: &[String],
) -> Result<std::collections::BTreeMap<String, (bool, bool)>, SqlError> {
    if ids.is_empty() {
        return Ok(Default::default());
    }
    let keys = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    Ok(view
        .query_all(
            CHANGED_READING_MODEL_SOURCES,
            &[keys.as_str().into()],
            |row| {
                Ok((
                    row.get_text(0)?,
                    (row.get_i64(1)? != 0, row.get_i64(2)? != 0),
                ))
            },
        )?
        .into_iter()
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llm_004_note_and_file_partitions_handoff_the_same_mention_id() {
        use crate::modules::ingest::test_support::{TestProject, write_tx};
        use clairmap_contracts::ontology::{AttributePair, EntityType};
        let p = TestProject::new();
        let doc = "doc_12345678901234567890123456789012";
        let mut candidate = CandidateMention {
            description: None,
            id: "men_00000000000000000000000000000001".into(),
            block_id: "blk_00000000000000000000000000000001".into(),
            span: clairmap_contracts::common::Span { start: 0, end: 3 },
            parts: Vec::new(),
            entity_type: EntityType::Host,
            raw: "abc".into(),
            normalized: Some("abc".into()),
            canon_v: Some(1),
            rule: "fixture/test".into(),
            pack_version: "1".into(),
            confidence: 0.9,
            attributes: vec![AttributePair {
                name: "source_partition".into(),
                value: "block_extract".into(),
            }],
            example: false,
            partial: false,
            unbound: false,
            parent: None,
        };
        let put = |tx: &mut Tx<'_>, partition, candidate: &CandidateMention| {
            write_mention_partition(
                tx,
                doc,
                "clairmap.llm",
                "1",
                Some(partition),
                std::slice::from_ref(candidate),
            )
        };
        write_tx(&p.session, |tx| {
            assert_eq!(put(tx, "block_extract", &candidate)?.inserted, 1);
            assert_eq!(
                retire_mentions(tx, doc, Some("clairmap.llm"), Some("block_extract"))?,
                1
            );
            candidate.attributes[0].value = "note_extract".into();
            let moved = put(tx, "note_extract", &candidate)?;
            assert_eq!((moved.inserted, moved.revived, moved.live), (0, 1, 1));
            assert_eq!(
                retire_mentions(tx, doc, Some("clairmap.llm"), Some("block_extract"))?,
                0
            );
            assert_eq!(
                retire_mentions(tx, doc, Some("clairmap.llm"), Some("note_extract"))?,
                1
            );
            candidate.attributes[0].value = "block_extract".into();
            assert_eq!(put(tx, "block_extract", &candidate)?.revived, 1);
            Ok::<_, SqlError>(())
        });
    }

    /// D94 第 3 点：身份列（块 ID、区间、附加区间、抽取器、类型）与 `raw` 写入后永不更新——
    /// 三条 UPDATE 语句的列清单里都没有它们（`deleted` 与 `updated_*` 之外的列只有可变列）。
    // REQ: ERS-002
    #[test]
    fn ers_002_update_statements_never_touch_identity_columns() {
        for (name, sql) in [
            ("UPDATE_MENTION", UPDATE_MENTION),
            ("TOMBSTONE_MENTION", TOMBSTONE_MENTION),
            ("UPDATE_TAG", UPDATE_TAG),
            ("TOMBSTONE_TAG", TOMBSTONE_TAG),
        ] {
            let assignments = sql
                .split_once(" SET ")
                .unwrap_or_else(|| panic!("{name} 没有 SET"))
                .1
                .split(" WHERE ")
                .next()
                .unwrap_or_else(|| panic!("{name} 没有 WHERE"));
            for column in [
                "block_id",
                "span_start",
                "span_end",
                "parts",
                "extractor_id",
                "extractor_version",
                "entity_type",
                "raw",
                "document_id",
                "created_by",
                "created_hlc",
            ] {
                assert!(
                    !assignments.contains(column),
                    "{name} 不得更新身份列 {column}：{assignments}"
                );
            }
        }
        // 提及的 UPDATE 恰好更新这些可变列（以及复活）。
        let assignments = UPDATE_MENTION
            .split_once(" SET ")
            .expect("SET")
            .1
            .split(" WHERE ")
            .next()
            .expect("WHERE");
        for column in [
            "normalized",
            "canon_v",
            "rule",
            "pack_version",
            "confidence",
            "attributes",
            "example",
            "partial",
            "unbound",
            "parent_id",
            "deleted",
            "updated_by",
            "updated_hlc",
        ] {
            assert!(assignments.contains(column), "缺少 {column}");
        }
        assert!(INSERT_MENTION.contains("raw"), "插入时才写 raw");
    }

    /// 写库边界上的规整：置信度夹在 [0, 1]，NaN 按 0。
    #[test]
    fn ext_001_confidence_is_clamped_before_it_reaches_the_check_constraint() {
        assert_eq!(confidence_of(0.5), 0.5);
        assert_eq!(confidence_of(1.5), 1.0);
        assert_eq!(confidence_of(-0.5), 0.0);
        assert_eq!(confidence_of(f32::NAN), 0.0);
        assert_eq!(MENTION_RAW_MAX_BYTES, 16 * 1024);
    }

    /// 给了资料 ID 的三条计数只按资料索引查，用时不随全项目的提及数涨。
    // REQ: EXT-001
    #[test]
    fn ext_001_document_counts_seek_the_document_index() {
        use crate::modules::ingest::test_support::TestProject;
        let p = TestProject::new();
        for (sql, table, index) in [
            (TYPE_COUNTS_OF_DOCUMENT, "ext_mention", "ext_mention_doc"),
            (FLAG_COUNTS_OF_DOCUMENT, "ext_mention", "ext_mention_doc"),
            (TAG_COUNTS_OF_DOCUMENT, "ext_doc_tag", "ext_doc_tag_doc"),
        ] {
            let plan = p
                .session
                .db
                .read(|view| {
                    view.query_all(
                        &format!("EXPLAIN QUERY PLAN {sql}"),
                        &["doc_12345678901234567890123456789012".into()],
                        |row| row.get_text(3),
                    )
                })
                .unwrap();
            let access: Vec<&String> = plan
                .iter()
                .filter(|line| line.starts_with("SCAN") || line.starts_with("SEARCH"))
                .collect();
            assert_eq!(access.len(), 1, "{plan:?}");
            assert_eq!(
                access[0],
                &format!("SEARCH {table} USING INDEX {index} (document_id=?)"),
                "{plan:?}"
            );
        }
    }

    // REQ: NFR-002
    #[test]
    fn changed_reading_model_sources_use_the_value_index_for_both_distributions() {
        use crate::modules::ingest::test_support::{TestProject, write_tx};
        for (documents, mentions) in [(1, 20_100_i64), (2_031, 74_919_i64)] {
            let p = TestProject::new();
            let ids: Vec<_> = (1..=documents).map(|n| format!("doc_{n:032}")).collect();
            write_tx(&p.session, |tx| {
                // 分散样本的两万条规则提及分布在两千块。集中样本有十个大块，每块两千条规则提及和十条模型提及。
                tx.execute(
                    "WITH RECURSIVE sample(n) AS (
                         VALUES(0) UNION ALL SELECT n+1 FROM sample WHERE n+1<?1
                     ), fixture AS (
                         SELECT n,
                             CASE WHEN ?2 THEN CASE WHEN n<20100 THEN 1+n/2010
                                 ELSE 11+(n-20100)%2021 END ELSE 1 END AS doc,
                             CASE WHEN ?2 THEN n<20100 AND n%2010>=2000 ELSE n>=20000 END AS modeled
                         FROM sample
                     )
                     INSERT INTO ext_mention
                         (mention_id, document_id, block_id, span_start, span_end, entity_type, raw,
                          normalized, extractor_id, extractor_version, confidence, created_by, created_hlc)
                     SELECT printf('men_%032d',n), printf('doc_%032d',doc),
                            printf('blk_%032d',CASE WHEN ?2 THEN doc ELSE n%2000 END),
                            n*4, n*4+3, 'host', 'abc', CASE WHEN NOT modeled THEN 'abc' END,
                            CASE WHEN modeled THEN 'clairmap.llm' ELSE 'clairmap.rules' END,
                            '1', 0.9, 'fixture', 0
                     FROM fixture",
                    &[mentions.into(), (documents > 1).into()],
                )?;
                Ok::<_, SqlError>(())
            });
            p.session
                .db
                .read(|view| {
                    let keys = serde_json::to_string(&ids).unwrap();
                    let plan = view.query_all(
                        &format!("EXPLAIN QUERY PLAN {CHANGED_READING_MODEL_SOURCES}"),
                        &[keys.as_str().into()],
                        |row| row.get_text(3),
                    )?;
                    assert!(
                        plan.iter().any(|line| line
                            == "SEARCH r USING INDEX ext_mention_value (entity_type=? AND normalized=?)"),
                        "{plan:?}"
                    );
                    let expected = if documents == 1 { 1 } else { 10 };
                    assert_eq!(
                        changed_reading_model_sources(view, &ids)?,
                        ids[..expected].iter().cloned().map(|id| (id, (false, true))).collect()
                    );
                    Ok(())
                })
                .unwrap();
        }
    }

    #[test]
    fn nfr_006_extract_status_reports_a_missing_index_in_a_current_project() {
        use clairmap_contracts::cli::ErrorCode;

        let project = crate::modules::ingest::test_support::TestProject::new();
        let engine = project.env.engine();
        let status = || engine.run_command("extract.status", serde_json::json!({}));
        assert!(status().is_ok());
        project
            .session
            .db
            .tamper_for_tests("DROP INDEX ext_mention_status_counts")
            .unwrap();
        let Err(error) = status() else {
            panic!("项目库缺索引应报错");
        };
        assert_eq!(error.code, ErrorCode::Integrity);
        assert_eq!(error.message, "项目库缺了一个索引，请从备份恢复或重新导入");
    }

    // REQ: NFR-002
    #[test]
    fn project_mention_counts_use_the_covering_index_without_sorting() {
        let p = crate::modules::ingest::test_support::TestProject::new();
        let plan = p
            .session
            .db
            .read(|view| {
                let columns =
                    view.query_all("PRAGMA index_info(ext_mention_status_counts)", &[], |row| {
                        row.get_text(2)
                    })?;
                assert_eq!(columns, ["entity_type", "example", "partial", "unbound"]);
                view.query_all(
                    &format!("EXPLAIN QUERY PLAN {PROJECT_MENTION_COUNTS}"),
                    &[],
                    |row| row.get_text(3),
                )
            })
            .unwrap();
        assert_eq!(
            plan,
            ["SCAN ext_mention USING COVERING INDEX ext_mention_status_counts"]
        );
    }

    /// 三条计数分资料与全项目两种口径：墓碑都不算，三种标记分开数，不存在的资料为零。
    // REQ: EXT-001
    #[test]
    fn ext_001_document_counts_match_project_scope_rules() {
        use crate::modules::ingest::test_support::{TestProject, write_tx};
        use clairmap_contracts::ontology::EntityType;
        let p = TestProject::new();
        let (a, b, gone) = (
            "doc_11111111111111111111111111111111",
            "doc_22222222222222222222222222222222",
            "doc_33333333333333333333333333333333",
        );
        let mention = |n: u32, entity_type, example, partial, unbound| CandidateMention {
            description: None,
            id: format!("men_{n:032}"),
            block_id: "blk_00000000000000000000000000000001".into(),
            span: clairmap_contracts::common::Span {
                start: n * 4,
                end: n * 4 + 3,
            },
            parts: Vec::new(),
            entity_type,
            raw: "abc".into(),
            normalized: Some("abc".into()),
            canon_v: Some(1),
            rule: "fixture/test".into(),
            pack_version: "1".into(),
            confidence: 0.9,
            attributes: Vec::new(),
            example,
            partial,
            unbound,
            parent: None,
        };
        let tag = |n: u32, tag: &str| DocTagHit {
            id: format!("dtg_{n:032}"),
            tag: tag.into(),
            rule: "fixture/test".into(),
            pack_version: "1".into(),
        };
        write_tx(&p.session, |tx| {
            write_mentions(
                tx,
                a,
                &[
                    mention(1, EntityType::Host, true, false, false),
                    mention(2, EntityType::Ip, false, true, false),
                    mention(3, EntityType::Ip, false, false, true),
                ],
            )?;
            write_mentions(
                tx,
                b,
                &[
                    mention(4, EntityType::Ip, true, false, false),
                    mention(6, EntityType::Ip, true, true, false),
                ],
            )?;
            write_mentions(tx, gone, &[mention(5, EntityType::Ip, true, true, true)])?;
            write_doc_tags(tx, a, &[tag(1, "x/one"), tag(2, "x/two")])?;
            write_doc_tags(tx, b, &[tag(3, "x/one")])?;
            write_doc_tags(tx, gone, &[tag(4, "x/gone")])?;
            retire_mentions(tx, gone, None, None)?;
            retire_tags(tx, gone, None)?;
            Ok::<_, SqlError>(())
        });
        let pair = |text: &str, count: u64| (text.to_owned(), count);
        p.session
            .db
            .read(|view| {
                assert_eq!(
                    count_mentions_by_type(view, Some(a))?,
                    [pair("host", 1), pair("ip", 2)]
                );
                assert_eq!(
                    count_mentions_by_type(view, None)?,
                    [pair("host", 1), pair("ip", 4)]
                );
                assert_eq!(flag_counts(view, Some(a))?, (1, 1, 1));
                assert_eq!(flag_counts(view, None)?, (3, 2, 1));
                let (counts, flags) = project_mention_counts(view)?;
                assert_eq!(counts, [pair("host", 1), pair("ip", 4)]);
                assert_eq!((flags.example, flags.partial, flags.unbound), (3, 2, 1));
                assert_eq!(
                    tag_counts(view, Some(a))?,
                    [pair("x/one", 1), pair("x/two", 1)]
                );
                assert_eq!(
                    tag_counts(view, None)?,
                    [pair("x/one", 2), pair("x/two", 1)]
                );
                for empty in [gone, "doc_44444444444444444444444444444444", "doc_bad"] {
                    assert!(count_mentions_by_type(view, Some(empty))?.is_empty());
                    assert_eq!(flag_counts(view, Some(empty))?, (0, 0, 0));
                    assert!(tag_counts(view, Some(empty))?.is_empty());
                }
                Ok::<_, SqlError>(())
            })
            .unwrap();
    }

    /// 只数类型的全项目查询可用任一以类型开头的覆盖索引。
    // REQ: EXT-001
    #[test]
    fn ext_001_project_type_counts_read_only_a_covering_index() {
        use crate::modules::ingest::test_support::TestProject;
        let p = TestProject::new();
        let plan = p
            .session
            .db
            .read(|view| {
                view.query_all(&format!("EXPLAIN QUERY PLAN {TYPE_COUNTS}"), &[], |row| {
                    row.get_text(3)
                })
            })
            .unwrap();
        assert!(
            plan == ["SCAN ext_mention USING COVERING INDEX ext_mention_value"]
                || plan == ["SCAN ext_mention USING COVERING INDEX ext_mention_status_counts"],
            "{plan:?}"
        );
    }
}
