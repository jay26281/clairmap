//! 每份文档的抽取状态与用过的规则集的 SQL（`ext_doc_state`、`ext_ruleset`，都是 L 类；ADR-0039 D93 第 6 点、D94 第 1 点）。
//!
//! L 类表没有五列元数据、不同步、不随项目导出。`ext_doc_state` 的抽取列由抽取管线在提交时整行覆盖；
//! 分类（YARA）的四列由 `classify` 各自更新，抽取的写入不碰它们。

use crate::infra::db::{Param, Query, SqlError, Tx};

/// 一份文档最近一次抽取的状态（写进 `ext_doc_state`）。
pub(crate) struct DocState<'a> {
    pub(crate) document_id: &'a str,
    /// 最近一次抽取所读的解析代次。
    pub(crate) parse_generation: u32,
    /// 抽取代次（`job_task.generation`，`kind = extract`）。
    pub(crate) extract_generation: u32,
    /// 最近一次抽取所用规则集的指纹（64 位小写十六进制）。
    pub(crate) ruleset_fp: &'a str,
    /// 规范化版本（`CANON_VERSION`）。
    pub(crate) canon_v: u32,
    /// 引擎版本。
    pub(crate) engine_version: &'a str,
    /// 落库的提及数（生效的）。
    pub(crate) mentions: u64,
    /// 被降噪压掉、不落库的候选数。
    pub(crate) suppressed: u64,
    /// 因超长或无效丢弃的候选数（含写库边界上丢弃的）。
    pub(crate) dropped: u64,
    /// 候选数达到每份文档上限而截断。
    pub(crate) truncated: bool,
    /// 对应的任务 ID。
    pub(crate) task_id: &'a str,
}

/// `u64` 计数写进 INTEGER 列：超过 `i64::MAX` 的（实际不可能）按 `i64::MAX` 记。
fn sql_int(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// 写入一份文档的抽取状态：没有则插入，已有则只覆盖抽取的列（分类的列不动）。
pub(crate) fn upsert_doc_state(tx: &mut Tx<'_>, state: &DocState<'_>) -> Result<(), SqlError> {
    let exists = tx
        .query_view()
        .query_opt(
            "SELECT 1 FROM ext_doc_state WHERE document_id = ?1",
            &[Param::from(state.document_id)],
            |row| row.get_i64(0),
        )?
        .is_some();
    let hlc = tx.hlc_packed();
    if exists {
        tx.execute(
            "UPDATE ext_doc_state SET parse_generation = ?2, extract_generation = ?3, \
                 ruleset_fp = ?4, canon_v = ?5, engine_version = ?6, mentions = ?7, \
                 suppressed = ?8, dropped = ?9, truncated = ?10, task_id = ?11, extracted_hlc = ?12 \
             WHERE document_id = ?1",
            &[
                Param::from(state.document_id),
                Param::from(state.parse_generation),
                Param::from(state.extract_generation),
                Param::from(state.ruleset_fp),
                Param::from(state.canon_v),
                Param::from(state.engine_version),
                Param::from(sql_int(state.mentions)),
                Param::from(sql_int(state.suppressed)),
                Param::from(sql_int(state.dropped)),
                Param::from(state.truncated),
                Param::from(state.task_id),
                Param::from(hlc),
            ],
        )?;
    } else {
        tx.execute(
            "INSERT INTO ext_doc_state (document_id, parse_generation, extract_generation, \
                 ruleset_fp, canon_v, engine_version, mentions, suppressed, dropped, truncated, \
                 task_id, extracted_hlc) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            &[
                Param::from(state.document_id),
                Param::from(state.parse_generation),
                Param::from(state.extract_generation),
                Param::from(state.ruleset_fp),
                Param::from(state.canon_v),
                Param::from(state.engine_version),
                Param::from(sql_int(state.mentions)),
                Param::from(sql_int(state.suppressed)),
                Param::from(sql_int(state.dropped)),
                Param::from(state.truncated),
                Param::from(state.task_id),
                Param::from(hlc),
            ],
        )?;
    }
    Ok(())
}

/// 同一次抽取的评分事实换版，任务、指纹和计数仍来自原抽取。
pub(in super::super) fn refresh_rule_revision(
    tx: &mut Tx<'_>,
    doc: &str,
    generation: u32,
) -> Result<(), SqlError> {
    let changed = tx.execute(
        "UPDATE ext_doc_state SET extracted_hlc=?3 WHERE document_id=?1 AND parse_generation=?2",
        &[doc.into(), generation.into(), tx.hlc_packed().into()],
    )?;
    if changed != 1 {
        return Err(SqlError::row_shape(0));
    }
    Ok(())
}

/// 读回的一份文档的抽取状态（`doc show` 的抽取一节）。
pub(crate) struct StateRow {
    /// 该次抽取依赖的解析代次。
    pub(crate) parse_generation: u32,
    /// 已提交的抽取代次，用于拒绝迟到的旧任务结果。
    pub(crate) extract_generation: u32,
    pub(crate) extracted_hlc: i64,
    /// 此快照的抽取任务（必须仍是该文档最新的成功任务）。
    pub(crate) task_id: String,
    /// 抽取或落库时弃掉的候选数。
    pub(crate) dropped: u64,
    /// 最近一次抽取所用规则集的指纹。
    pub(crate) ruleset_fp: String,
    /// 被降噪压掉的候选数。
    pub(crate) suppressed: u64,
    /// 候选数达到上限而截断。
    pub(crate) truncated: bool,
    /// 是否已做过分类（YARA）。
    pub(crate) classified: bool,
}

/// 两个记录共用一行；若只剩分类，空任务 ID 标记没有规则抽取证明。
pub(in super::super) fn retire_doc_state(
    tx: &mut Tx<'_>,
    document: &str,
    rules: bool,
    classify: bool,
) -> Result<(), SqlError> {
    if classify {
        tx.execute(
            "UPDATE ext_doc_state SET yara_digest=NULL, classify_generation=NULL, \
             classified_hlc=NULL, classify_skipped=NULL WHERE document_id=?1",
            &[document.into()],
        )?;
    }
    if rules {
        tx.execute(
            "UPDATE ext_doc_state SET task_id='', mentions=0, suppressed=0, dropped=0, truncated=0 \
             WHERE document_id=?1",
            &[document.into()],
        )?;
    }
    if rules || classify {
        tx.execute(
            "DELETE FROM ext_doc_state WHERE document_id=?1 AND task_id='' AND classify_generation IS NULL",
            &[document.into()],
        )?;
    }
    Ok(())
}

/// 文档的抽取状态；没有抽取过或已退役时为 `None`。
pub(crate) fn state_of(view: &Query<'_>, document_id: &str) -> Result<Option<StateRow>, SqlError> {
    view.query_opt(
        "SELECT ruleset_fp, mentions, suppressed, truncated, classified_hlc IS NOT NULL, \
                parse_generation, dropped, task_id, extract_generation, extracted_hlc \
         FROM ext_doc_state WHERE document_id = ?1 AND task_id <> ''",
        &[Param::from(document_id)],
        |row| {
            Ok(StateRow {
                parse_generation: u32::try_from(row.get_i64(5)?)
                    .map_err(|_| SqlError::row_shape(5))?,
                extract_generation: u32::try_from(row.get_i64(8)?)
                    .map_err(|_| SqlError::row_shape(8))?,
                extracted_hlc: row.get_i64(9)?,
                task_id: row.get_text(7)?,
                dropped: u64::try_from(row.get_i64(6)?).map_err(|_| SqlError::row_shape(6))?,
                ruleset_fp: row.get_text(0)?,
                suppressed: u64::try_from(row.get_i64(2)?).unwrap_or(0),
                truncated: row.get_i64(3)? != 0,
                classified: row.get_i64(4)? != 0,
            })
        },
    )
}

/// 抽取过的文档，各附“结果有没有截断或丢弃”。一次查完，给要看很多份文档的调用方用。
pub(crate) fn extracted_documents(
    view: &Query<'_>,
) -> Result<std::collections::HashMap<String, bool>, SqlError> {
    let rows = view.query_all(
        "SELECT document_id, truncated <> 0 OR dropped > 0 FROM ext_doc_state WHERE task_id <> ''",
        &[],
        |row| Ok((row.get_text(0)?, row.get_i64(1)? != 0)),
    )?;
    Ok(rows.into_iter().collect())
}

/// 一份文档最近一次分类的结果（写进 `ext_doc_state` 的分类四列；ADR-0039 D92 第 4 点）。
pub(crate) struct Classification<'a> {
    pub(crate) document_id: &'a str,
    /// 本次所用 YARA 规则集的摘要（64 位小写十六进制）；没有分类的（因大小跳过）照抄上一次的值。
    pub(crate) yara_digest: Option<&'a str>,
    /// 分类任务对应的解析代次。
    pub(crate) classify_generation: u32,
    /// 被跳过的原因（`size`：输入超过 `extract.yara_max_mb`）；正常分类为空。
    pub(crate) skipped: Option<&'a str>,
}

/// 把一份文档最近一次分类的结果写进 `ext_doc_state`（只动分类的四列，抽取的列不动）。状态行是抽取提交时建的：
/// 这份文档没有状态行（没抽取过）时不另建行，返回假。
pub(crate) fn upsert_classification(
    tx: &mut Tx<'_>,
    result: &Classification<'_>,
) -> Result<bool, SqlError> {
    let changed = tx.execute(
        "UPDATE ext_doc_state SET yara_digest = coalesce(?2, yara_digest), classify_generation = ?3, \
             classified_hlc = ?4, classify_skipped = ?5 \
         WHERE document_id = ?1",
        &[
            Param::from(result.document_id),
            Param::from(result.yara_digest),
            Param::from(result.classify_generation),
            Param::from(tx.hlc_packed()),
            Param::from(result.skipped),
        ],
    )?;
    Ok(changed > 0)
}

/// 文档上一次分类的状态：所用 YARA 规则集的摘要、对应的解析代次与是否因大小跳过（`classify::after_extract` 据此决定
/// 要不要再排）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassificationRow {
    pub(crate) yara_digest: Option<String>,
    /// 上次分类所对应的解析代次；从没分类过为 `None`。
    pub(crate) classify_generation: Option<u32>,
    /// 上次分类被跳过的原因（`size`）；正常分类或从没分类过为 `None`。
    pub(crate) skipped: Option<String>,
}

/// 文档 `document_id` 上一次分类的状态；没有状态行（没抽取过）为 `None`。
pub(crate) fn classification_of(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<ClassificationRow>, SqlError> {
    view.query_opt(
        "SELECT yara_digest, classify_generation, classify_skipped FROM ext_doc_state WHERE document_id = ?1",
        &[Param::from(document_id)],
        |row| {
            Ok(ClassificationRow {
                yara_digest: row.get_opt_text(0)?,
                classify_generation: row
                    .get_opt_i64(1)?
                    .map(|value| u32::try_from(value).unwrap_or(0)),
                skipped: row.get_opt_text(2)?,
            })
        },
    )
}

/// 至少抽取过一次的文档数（`extract status`）。
pub(crate) fn count_doc_states(view: &Query<'_>) -> Result<u64, SqlError> {
    view.query_i64(
        "SELECT count(*) FROM ext_doc_state WHERE task_id <> ''",
        &[],
    )
    .map(|count| u64::try_from(count).unwrap_or(0))
}

/// 抽取所用的规则或解析输入已过期的资料数。
pub(crate) fn count_stale_states(view: &Query<'_>, current_fp: &str) -> Result<u64, SqlError> {
    Ok(reextract_counts(view)?
        .into_iter()
        .filter(|(fp, _)| fp.as_deref() != Some(current_fp))
        .map(|(_, count)| count)
        .sum())
}

/// 有效规则输入的各指纹份数。
pub(crate) fn fingerprint_counts(view: &Query<'_>) -> Result<Vec<(String, u64)>, SqlError> {
    Ok(reextract_counts(view)?
        .into_iter()
        .filter_map(|(fp, n)| fp.map(|fp| (fp, n)))
        .collect())
}

/// 按最后成功的解析输入计数。`None` 是旧程序误用等口令代抽出的结果。
pub(crate) fn reextract_counts(view: &Query<'_>) -> Result<Vec<(Option<String>, u64)>, SqlError> {
    let mut counts = std::collections::BTreeMap::new();
    visit_reextract_fingerprints(view, None, |fp, _| *counts.entry(fp).or_insert(0) += 1)?;
    Ok(counts.into_iter().collect())
}

pub(crate) fn reextract_fingerprints_of(
    view: &Query<'_>,
    documents: &[String],
) -> Result<Vec<(Option<String>, String)>, SqlError> {
    let mut rows = Vec::new();
    visit_reextract_fingerprints(view, Some(documents), |fp, document| {
        rows.push((fp, document))
    })?;
    Ok(rows)
}

fn visit_reextract_fingerprints(
    view: &Query<'_>,
    documents: Option<&[String]>,
    mut visit: impl FnMut(Option<String>, String),
) -> Result<(), SqlError> {
    let waiting = crate::modules::parse::awaiting_password_generations(view)?;
    let documents = documents
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| SqlError::row_shape(0))?;
    let filter = if documents.is_some() {
        "AND document_id IN (SELECT value FROM json_each(?1))"
    } else {
        ""
    };
    let params = documents
        .as_deref()
        .map_or_else(Vec::new, |ids| vec![ids.into()]);
    view.for_each(
        &format!(
            "SELECT document_id, ruleset_fp, parse_generation FROM ext_doc_state
                  WHERE task_id<>'' {filter}"
        ),
        &params,
        |row| {
            let document = row.get_text(0)?;
            let matches_generation = match waiting.get(&document) {
                Some(None) => return Ok(true),
                Some(Some(generation)) => i64::from(*generation) == row.get_i64(2)?,
                None => true,
            };
            let fp = matches_generation.then(|| row.get_text(1)).transpose()?;
            visit(fp, document);
            Ok(true)
        },
    )
}

/// 这一时刻之后变过的项目词典 ID，停用与删除的也算。
pub(crate) fn project_dicts_changed_since(
    project: &Query<'_>,
    hlc: i64,
) -> Result<Vec<String>, SqlError> {
    project.query_all(
        "SELECT dict_id FROM ext_project_dict
         WHERE coalesce(updated_hlc, created_hlc) > ?1 ORDER BY dict_id",
        &[hlc.into()],
        |row| row.get_text(0),
    )
}

/// 这一时刻之后变过的全局词典、规则包与规则开关，停用与删除的也算。
pub(crate) fn global_rules_changed_since(
    global: &Query<'_>,
    hlc: i64,
) -> Result<Vec<String>, SqlError> {
    global.query_all(
        "SELECT dict_id FROM ext_dictionary WHERE coalesce(updated_hlc, created_hlc) > ?1
         UNION SELECT pack_id FROM ext_rule_pack WHERE coalesce(updated_hlc, created_hlc) > ?1
         UNION SELECT rule_ref FROM ext_rule_override
           WHERE coalesce(updated_hlc, created_hlc) > ?1
         ORDER BY 1",
        &[hlc.into()],
        |row| row.get_text(0),
    )
}

/// 按这些指纹以外的规则抽取的资料里，最早一次抽取的时刻。
pub(crate) fn oldest_extraction_outside(
    view: &Query<'_>,
    fingerprints: &str,
) -> Result<Option<i64>, SqlError> {
    view.query_row(
        "SELECT min(extracted_hlc) FROM ext_doc_state WHERE task_id <> ''
         AND ruleset_fp NOT IN (SELECT value FROM json_each(?1))",
        &[fingerprints.into()],
        |row| row.get_opt_i64(0),
    )
}

/// 这些资料抽取所用的规则指纹，没抽取过的不列。
pub(crate) fn fingerprints_of(
    view: &Query<'_>,
    documents: &[String],
) -> Result<Vec<(String, String)>, SqlError> {
    let documents = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        "SELECT ruleset_fp, document_id FROM ext_doc_state WHERE task_id <> ''
         AND document_id IN (SELECT value FROM json_each(?1))",
        &[documents.as_str().into()],
        |row| Ok((row.get_text(0)?, row.get_text(1)?)),
    )
}

/// 已抽取的文档及提交戳，按 ID 升序做有界扫描。
pub(in super::super) fn rule_states_page(
    view: &Query<'_>,
    after: Option<&str>,
    limit: u32,
) -> Result<Vec<(String, String, i64, u32)>, SqlError> {
    view.query_all(
        "SELECT document_id, ruleset_fp, extracted_hlc, parse_generation FROM ext_doc_state
         WHERE task_id <> '' AND document_id > ?1 ORDER BY document_id LIMIT ?2",
        &[after.unwrap_or_default().into(), limit.into()],
        |row| {
            Ok((
                row.get_text(0)?,
                row.get_text(1)?,
                row.get_i64(2)?,
                u32::try_from(row.get_i64(3)?).map_err(|_| SqlError::row_shape(3))?,
            ))
        },
    )
}

/// 把用过的规则集登记进 `ext_ruleset`（第一次用到时）：已有则不重复写，返回是否新写了行。
pub(crate) fn ensure_ruleset(
    tx: &mut Tx<'_>,
    ruleset_fp: &str,
    engine_version: &str,
    canon_v: u32,
    ontology_revision: u32,
    packs_json: &str,
    dictionaries_json: &str,
) -> Result<bool, SqlError> {
    let exists = tx
        .query_view()
        .query_opt(
            "SELECT 1 FROM ext_ruleset WHERE ruleset_fp = ?1",
            &[Param::from(ruleset_fp)],
            |row| row.get_i64(0),
        )?
        .is_some();
    if exists {
        return Ok(false);
    }
    tx.execute(
        "INSERT INTO ext_ruleset (ruleset_fp, engine_version, canon_v, ontology_revision, packs, \
             dictionaries, first_used_hlc) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        &[
            Param::from(ruleset_fp),
            Param::from(engine_version),
            Param::from(canon_v),
            Param::from(ontology_revision),
            Param::from(packs_json),
            Param::from(dictionaries_json),
            Param::from(tx.hlc_packed()),
        ],
    )?;
    Ok(true)
}
