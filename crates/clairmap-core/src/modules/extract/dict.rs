//! 词典的导入、删除与列出（ADR-0039 D97 第 2、3 点；EXT-001、EXT-013）：全局词典存全局库 `ext_dictionary`，
//! 项目级词典存项目库 `ext_project_dict`（都在加密库里，不落明文文件）。
//!
//! - [`import_dict`]：加载检查通过后写入目标库（同 ID 覆盖、墓碑行复活），同一个事务里记 `rule_change` 审计；
//! - [`remove_dict`]：打墓碑；本来就没有时也照常成功并记审计（事件记录“有人执行过这次删除”）；
//! - [`list`]：内置 + 全局 + 项目两层，同一 ID 只列生效的那一版（版本高者，相同时项目层生效）。
//!
//! 加载检查：规则 crate 的 `parse_dictionary`（文件 ≤ 8 MiB、语法、Schema、ID 形态）与引擎的词条级检查
//! （限额、写法、重复词条、词表；EXT-013 的拼写错误只告警）。有错误的词典不导入；`clairmap.` 前缀而没有
//! 有效官方签名的拒绝（D96 第 3 点同样适用于词典，V7）。
//!
//! 红线（LOG-004、SEC-006）：词典原文与词条只经内存与加密库处理，**不进日志、错误信息与审计 detail**；
//! 问题只有代码与位置。本模块的错误只有类别（[`DictAdminError`]）。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::dictionary::{
    DICTIONARY_VERSION, DictEntry, Dictionary, DictionaryKind, PlatformRegistry, Vocabulary,
};
use clairmap_contracts::llm_cmd::{
    LlmModelDictionaryList, LlmModelDictionaryTerm, LlmModelDictionaryUnknownSources,
    MODEL_DICTIONARY_EVIDENCE_INCOMPLETE,
};
use clairmap_contracts::ontology::EntityType;
use clairmap_contracts::rule_cmd::{
    DictImportResult, DictList, DictRemoveResult, DictRow, DictScope, PackIssue, PackIssueCode,
};
use clairmap_rules::dict::{DictLimits, parse_dictionary, select_dictionaries};
use clairmap_rules::engine::{RulesetInput, compile};
use clairmap_rules::pack::{LoadLimits, text_digest};

use super::ruleset::{SignatureState, dictionary_signature_state};
use super::store::{self, DictTable, StoredDictRow};
use crate::infra::db::{
    AuditDetail, Db, DbError, OpSpec, Query, SqlError, Tx, WriteError, enum_text, has_migration,
    hex_lower, is_safe_token, meta_get, meta_set,
};
use crate::modules::{ingest, llm, parse};

/// 官方保留的词典 ID 前缀（与规则包相同）。
const OFFICIAL_PREFIX: &str = "clairmap.";

/// 运行时保留的项目词典命名空间（D118）。即使有官方签名，也不接受手工导入。
const MODEL_DICTIONARY_PREFIX: &str = "clairmap.model-dictionary.";
const MODEL_REVOKED_ID: &str = "clairmap.model-dictionary.revoked";
const MODEL_DICTIONARY_VERSION: &str = "1.0.0";
pub(super) const MODEL_DICTIONARY_SOURCE_VERSION: u32 = 3;
/// 本地回灌限额，比用户词典更严。每类最多 128 项，能走关键词字面量门控。
const MODEL_TERM_LIMIT: usize = 128;
pub(crate) const MODEL_DICTIONARY_STOP_LIMIT: usize = MODEL_DICTIONARIES.len() * MODEL_TERM_LIMIT;
const MODEL_TERM_MAX_BYTES: usize = 192;

const MODEL_DICTIONARIES: [(EntityType, &str, &str); 3] = [
    (
        EntityType::Person,
        "clairmap.model-dictionary.person",
        "模型收集的项目词典：姓名",
    ),
    (
        EntityType::Department,
        "clairmap.model-dictionary.department",
        "模型收集的项目词典：部门",
    ),
    (
        EntityType::BusinessSystem,
        "clairmap.model-dictionary.business-system",
        "模型收集的项目词典：系统",
    ),
];

/// 普通词典读写路径都跳过该命名空间；只在启用了模型的项目上装配这一层。
pub(crate) fn is_model_dictionary_id(id: &str) -> bool {
    id.starts_with(MODEL_DICTIONARY_PREFIX)
}

/// 词典命令的失败。只有类别与问题清单（问题不带词条内容），**不带词典原文**（LOG-004）。
#[derive(Debug)]
pub(crate) enum DictAdminError {
    /// 词典在当前引擎下加载失败（词典级或词条级有错误）。
    InvalidDict(Vec<PackIssue>),
    /// 用了官方保留前缀而没有有效的官方签名（D96 第 3 点、V7）。
    ReservedNamespace,
    /// 数据库或审计的错误。
    Store(DbError),
}

impl std::fmt::Display for DictAdminError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::InvalidDict(_) => "词典加载失败",
            Self::ReservedNamespace => "官方保留的词典 ID 需要有效的官方签名",
            Self::Store(_) => "词典操作失败",
        })
    }
}

impl std::error::Error for DictAdminError {}

impl From<DbError> for DictAdminError {
    fn from(error: DbError) -> Self {
        Self::Store(error)
    }
}

impl From<SqlError> for DictAdminError {
    fn from(error: SqlError) -> Self {
        Self::Store(DbError::Sql(error))
    }
}

impl From<WriteError<SqlError>> for DictAdminError {
    fn from(error: WriteError<SqlError>) -> Self {
        match error {
            WriteError::Op(error) => Self::Store(DbError::Sql(error)),
            WriteError::OpAndAudit { op, .. } => Self::Store(DbError::Sql(op)),
            WriteError::Audit(error) => Self::Store(DbError::Audit(error)),
            WriteError::Db(error) => Self::Store(error),
        }
    }
}

/// 词典加载检查里除错误之外的结论。
#[derive(Debug, Default)]
pub(crate) struct DictCheck {
    /// 是否带有效的官方签名。
    pub(crate) signed: bool,
    /// 告警（词表之外的属性名与取值、重复词条、非 keywords 词典的 `produces` 等；只提醒）。
    pub warnings: Vec<PackIssue>,
}

/// 检查一份词典文本（只读；不读库）：解析、签名状态、保留前缀，再与内置词典一起过一遍引擎的词条级检查
/// （关键词词典合成的规则 `dict/<词典 ID>` 的限额也在这一步查）。错误只收词典自身的问题
/// （内置词典的问题是程序缺陷，由规则 crate 的测试保证，不混进来）。
pub(crate) fn check_dictionary_text(text: &str) -> Result<(Dictionary, DictCheck), DictAdminError> {
    let dictionary = parse_dictionary(text, &DictLimits::USER)
        .map_err(|issue| DictAdminError::InvalidDict(vec![issue]))?;
    if is_model_dictionary_id(&dictionary.id) {
        return Err(DictAdminError::ReservedNamespace);
    }
    let signature = dictionary_signature_state(&dictionary);
    let mut errors: Vec<PackIssue> = Vec::new();
    if dictionary.id.starts_with(OFFICIAL_PREFIX) && signature != SignatureState::Valid {
        errors.push(issue(
            PackIssueCode::ReservedNamespace,
            &dictionary.id,
            "id",
        ));
    }
    let report = compile_dictionary(&dictionary);
    let own = own_issues(report, &dictionary.id);
    errors.extend(own.errors);
    if errors
        .iter()
        .any(|issue| issue.code == PackIssueCode::ReservedNamespace)
    {
        return Err(DictAdminError::ReservedNamespace);
    }
    if !errors.is_empty() {
        return Err(DictAdminError::InvalidDict(errors));
    }
    Ok((
        dictionary,
        DictCheck {
            signed: signature == SignatureState::Valid,
            warnings: own.warnings,
        },
    ))
}

/// 一次编译里属于某个词典的问题（词典级问题的 `rule` 是词典 ID，关键词词典合成规则的是 `dict/<词典 ID>`）。
fn own_issues(
    report: clairmap_rules::pack::LoadReport,
    dict_id: &str,
) -> clairmap_rules::pack::LoadReport {
    let synthesized = format!("dict/{dict_id}");
    let belongs = |issue: &PackIssue| matches!(issue.rule.as_deref(), Some(id) if id == dict_id || id == synthesized);
    clairmap_rules::pack::LoadReport {
        errors: report.errors.into_iter().filter(belongs).collect(),
        warnings: report.warnings.into_iter().filter(belongs).collect(),
        ungated_rules: Vec::new(),
    }
}

/// 与内置词典一起编译一个词典（没有规则包；注册表与词表用内置的）。
fn compile_dictionary(dictionary: &Dictionary) -> clairmap_rules::pack::LoadReport {
    let vocabulary: Vocabulary =
        toml::from_str(clairmap_rules::builtin::vocabulary()).expect("内置词表可以解析");
    let registry: PlatformRegistry =
        toml::from_str(clairmap_rules::builtin::registry()).expect("内置注册表可以解析");
    let mut dictionaries: Vec<Dictionary> = clairmap_rules::builtin::dictionaries()
        .iter()
        .map(|(_, text)| toml::from_str(text).expect("内置词典可以解析"))
        .collect();
    dictionaries.push(dictionary.clone());
    let disabled = BTreeSet::new();
    compile(RulesetInput {
        packs: Vec::new(),
        disabled: &disabled,
        dictionaries,
        registry: Some(registry),
        vocabulary: &vocabulary,
        limits_user: LoadLimits::USER,
    })
    .1
}

/// 导入一份词典文本（命令层已按大小上限读过文件）。`db` 是目标库：全局层是全局库，项目层（`to_project`）
/// 是项目库。检查不通过的词典不写入；同一个事务里写词典与 `rule_change` 审计（detail 只有词典 ID、版本、
/// 用途、词条数、层级与是否签名，不含条目）。
pub(crate) fn import_dict(
    db: &Db,
    via: Via,
    text: &str,
    to_project: bool,
) -> Result<DictImportResult, DictAdminError> {
    let (dictionary, check) = check_dictionary_text(text)?;
    let signed = check.signed;
    let entries = u32::try_from(dictionary.entries.len()).unwrap_or(u32::MAX);
    let row = StoredDictRow {
        dict_id: dictionary.id.clone(),
        version: dictionary.version.clone(),
        kind: kind_text(dictionary.kind).to_string(),
        digest: hex_lower(&text_digest(text)),
        source: text.to_string(),
        signed,
        enabled: true,
    };
    let table = if to_project {
        DictTable::Project
    } else {
        DictTable::Global
    };
    let scope = if to_project {
        DictScope::Project
    } else {
        DictScope::Global
    };
    let dict_id = dictionary.id.clone();
    let version = dictionary.version.clone();
    let kind = dictionary.kind;
    let name = dictionary.name.clone();
    let warnings = check.warnings;
    let result = db.write(
        OpSpec::new(AuditAction::RuleChange, via),
        |tx| -> Result<DictImportResult, SqlError> {
            let old = {
                let view = tx.query_view();
                store::stored_dict(&view, table, &dict_id)?
            };
            let replaced = old.map(|old| old.version);
            let client = tx.client_id().to_string();
            let hlc = tx.hlc_packed();
            store::upsert_dict(tx, table, &row, &client, hlc)?;
            let mut detail = AuditDetail::new()
                .id("dict", &dict_id)
                .count("entries", u64::from(entries))
                .label("kind", kind_text(kind))
                .label("scope", scope_text(scope))
                .flag("signed", signed)
                .flag("replaced", replaced.is_some());
            if is_safe_token(&version) {
                detail = detail.id("version", &version);
            }
            tx.set_detail(detail);
            Ok(DictImportResult {
                dict: DictRow {
                    id: dict_id.clone(),
                    name,
                    kind,
                    version: version.clone(),
                    scope,
                    entries,
                    enabled: true,
                    signed,
                },
                replaced,
                warnings,
            })
        },
    )?;
    Ok(result)
}

/// 删除一个词典（墓碑）。`db` 是目标库（`from_project` 时是项目库）；本来就没有或已删除时 `removed` 为假，
/// 仍记一条 `rule_change` 审计。
pub(crate) fn remove_dict(
    db: &Db,
    via: Via,
    dict_id: &str,
    from_project: bool,
) -> Result<DictRemoveResult, DictAdminError> {
    let table = if from_project {
        DictTable::Project
    } else {
        DictTable::Global
    };
    let scope = if from_project {
        DictScope::Project
    } else {
        DictScope::Global
    };
    let audit_id = dict_id.to_string();
    let result = db.write(
        OpSpec::new(AuditAction::RuleChange, via),
        |tx| -> Result<DictRemoveResult, SqlError> {
            if is_model_dictionary_id(&audit_id) {
                return Err(SqlError::invalid_input(
                    "模型收集的项目词典不能单删，请按整层撤销",
                ));
            }
            let old = {
                let view = tx.query_view();
                store::stored_dict(&view, table, &audit_id)?
            };
            let client = tx.client_id().to_string();
            let hlc = tx.hlc_packed();
            let removed = store::dict_tombstone(tx, table, &audit_id, &client, hlc)? > 0;
            let mut detail = AuditDetail::new()
                .id("dict", &audit_id)
                .label("scope", scope_text(scope))
                .flag("removed", removed);
            if let Some(old) = &old {
                detail = detail.label("kind", kind_label_of(&old.kind));
                if is_safe_token(&old.version) {
                    detail = detail.id("version", &old.version);
                }
            }
            tx.set_detail(detail);
            Ok(DictRemoveResult {
                id: audit_id.clone(),
                removed,
            })
        },
    )?;
    Ok(result)
}

/// 按同一个审计写事务收集经调用方核对过的 IR 原文（D118）。不接受词典 ID、属性或规范值；仅接受固定的三类。
/// 整层撤销后不再接受自动发布。本函数不设置 `detail`，不覆盖发布者已有的审计细节。
/// 返回新增的有效词条数（更换同一词的原文写法也算一次）；按类型合并、去重并按固定顺序截到上限。
pub(crate) fn collect_model_dictionary<'a>(
    tx: &mut Tx<'_>,
    document: &str,
    terms: impl IntoIterator<Item = (EntityType, &'a str)>,
) -> Result<usize, SqlError> {
    require_project(tx)?;
    if model_dictionary_revoked(&tx.query_view())? {
        return Ok(0);
    }

    let mut by_kind = MODEL_DICTIONARIES.map(|_| BTreeMap::new());
    for (kind, raw) in terms {
        if let Some(index) = MODEL_DICTIONARIES.iter().position(|spec| spec.0 == kind)
            && let Some(key) = model_term_key(raw.trim())
        {
            insert_model_term(&mut by_kind[index], key, raw.trim());
        }
    }

    let mut added = 0;
    for (spec, mut incoming) in MODEL_DICTIONARIES.into_iter().zip(by_kind) {
        if incoming.is_empty() {
            continue;
        }
        let (kind, id, name) = spec;
        let sources = incoming.clone();
        let old = read_model_dictionary(&tx.query_view(), spec)?;
        let old_terms = old
            .as_ref()
            .map(|(dict, _)| dict.entries.as_slice())
            .unwrap_or_default();
        let mut previous = BTreeSet::new();
        for entry in old_terms {
            // 专用读路径已检查过词条；重新使用相同的匹配键合并。
            if let Some(key) = model_term_key(&entry.key) {
                insert_model_term(&mut incoming, key, &entry.key);
                previous.insert(entry.key.as_str());
            }
        }
        for (key, text) in sources {
            if incoming.contains_key(&key) {
                store::upsert_model_source(tx, id, &key, &text, document, false)?;
            }
        }
        for entry in old_terms {
            if let Some(key) = model_term_key(&entry.key)
                && !incoming.contains_key(&key)
            {
                store::discard_model_sources(tx, Some(id), Some(&key))?;
            }
        }
        let changed = incoming
            .values()
            .filter(|raw| !previous.contains(raw.as_str()))
            .count();
        if changed == 0 {
            continue;
        }
        let entries = incoming
            .into_values()
            .map(|key| DictEntry {
                key,
                value: None,
                attributes: Vec::new(),
            })
            .collect();
        write_model_dictionary(tx, &model_dictionary(id, name, Some(kind), entries))?;
        added += changed;
    }
    Ok(added)
}

struct LegacyModelTerm {
    text: String,
    // 一次可证明的收录与其他尚不能排除的来源分别记录。
    has_collection_evidence: bool,
    has_unknown_source: bool,
    // 同词的模型发布记录无法证明进入这代词典时，修订为空。
    publications: BTreeMap<String, Option<i64>>,
}

const MODEL_DICTIONARY_EVIDENCE_KEY: &str = "ext.model_dictionary_missing_evidence";

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct MissingLegacyEvidence {
    parse_summary: u64,
    parse_task: u64,
    classification: u64,
    collection: u64,
}

impl MissingLegacyEvidence {
    fn complete(&self) -> bool {
        self.parse_summary == 0
            && self.parse_task == 0
            && self.classification == 0
            && self.collection == 0
    }

    fn message(&self) -> String {
        format!(
            "{MODEL_DICTIONARY_EVIDENCE_INCOMPLETE}。缺解析摘要 {} 份、解析任务 {} 份、分类结果 {} 份、收词任务 {} 份。",
            self.parse_summary, self.parse_task, self.classification, self.collection
        )
    }
}

/// 项目级闸：当前资料可能还有残缺的收词历史。已退出当前状态的资料只在仍有历史
/// 模型发布、候选或收词任务作证时纳入。每份资料在每类缺证中最多计一次。
fn legacy_evidence_gate(view: &Query<'_>) -> Result<MissingLegacyEvidence, SqlError> {
    let collected: BTreeSet<_> = llm::legacy_dictionary_jobs(view, 0)?
        .into_iter()
        .map(|job| job.document)
        .collect();
    let mut missing = MissingLegacyEvidence::default();
    let mut after = String::new();
    const PAGE: u32 = 256;
    loop {
        let mut documents: BTreeSet<_> = ingest::search_document_ids(view, &after, PAGE)?
            .into_iter()
            .collect();
        documents.extend(llm::legacy_dictionary_candidate_documents_after(
            view, &after, PAGE,
        )?);
        documents.extend(store::legacy_model_publication_documents(
            view, &after, PAGE,
        )?);
        documents.extend(
            collected
                .range::<String, _>((
                    std::ops::Bound::Excluded(&after),
                    std::ops::Bound::Unbounded,
                ))
                .take(PAGE as usize)
                .cloned(),
        );
        let page: Vec<_> = documents.into_iter().take(PAGE as usize).collect();
        let Some(last) = page.last() else { break };
        after.clone_from(last);
        for document in page {
            let (summary, task) = parse::legacy_dictionary_parse_evidence(view, &document)?;
            missing.parse_summary += u64::from(!summary);
            missing.parse_task += u64::from(!task);
            missing.classification += u64::from(!llm::legacy_dictionary_classification_exists(
                view, &document,
            )?);
            missing.collection += u64::from(!collected.contains(&document));
        }
    }
    Ok(missing)
}

/// ext@3 的初始化函数。词典改写、来源和迁移记录由同一个升级事务提交。
pub(super) fn backfill_model_dictionary_sources(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    if model_dictionary_revoked(&tx.query_view())? {
        return Ok(());
    }
    let mut dictionaries = Vec::new();
    for spec in MODEL_DICTIONARIES {
        if let Some((dictionary, _)) = read_model_dictionary(&tx.query_view(), spec)?
            && !dictionary.entries.is_empty()
        {
            dictionaries.push((spec, dictionary));
        }
    }
    if dictionaries.is_empty() {
        return Ok(());
    }
    let missing = legacy_evidence_gate(&tx.query_view())?;
    let complete = missing.complete();
    let mut detail = AuditDetail::new().label(
        "model_dictionary_evidence",
        if complete { "complete" } else { "incomplete" },
    );
    if !complete {
        let value = serde_json::to_string(&missing).map_err(|_| SqlError::row_shape(0))?;
        meta_set(tx, MODEL_DICTIONARY_EVIDENCE_KEY, &value)?;
        detail = detail
            .model_dictionary_evidence_incomplete()
            .count("missing_parse_summary", missing.parse_summary)
            .count("missing_parse_task", missing.parse_task)
            .count("missing_classification", missing.classification)
            .count("missing_collection", missing.collection);
    }
    tx.merge_detail(detail);
    for (spec, mut dictionary) in dictionaries {
        let terms = legacy_model_terms(&tx.query_view(), &dictionary, spec.0, complete)?;
        let mut stopped = BTreeSet::new();
        for (key, term) in terms {
            if backfill_model_term(tx, spec.1, &key, term)? {
                stopped.insert(key);
            }
            #[cfg(test)]
            crate::infra::db::pause_at(crate::infra::db::PausePoint::ModelSourcesBackfilled);
        }
        if !stopped.is_empty() {
            dictionary.entries.retain(|entry| {
                !model_term_key(&entry.key).is_some_and(|key| stopped.contains(&key))
            });
            save_effective_model_dictionary(tx, &dictionary)?;
            #[cfg(test)]
            crate::infra::db::pause_at(crate::infra::db::PausePoint::ModelDictionaryStopped);
        }
    }
    Ok(())
}

fn legacy_model_terms(
    view: &Query<'_>,
    dictionary: &Dictionary,
    kind: EntityType,
    complete: bool,
) -> Result<BTreeMap<String, LegacyModelTerm>, SqlError> {
    let mut terms: BTreeMap<_, _> = dictionary
        .entries
        .iter()
        .filter_map(|entry| {
            Some((
                model_term_key(&entry.key)?,
                LegacyModelTerm {
                    text: entry.key.clone(),
                    has_collection_evidence: false,
                    has_unknown_source: !complete,
                    publications: BTreeMap::new(),
                },
            ))
        })
        .collect();
    let revision = store::legacy_dictionary_revision(view, &dictionary.id)?
        .ok_or_else(|| SqlError::row_shape(0))?;
    let (reset, reset_client) =
        store::legacy_dictionary_reset(view, MODEL_REVOKED_ID)?.unwrap_or_default();
    // 复活保留原创建修订。由同一客户端恢复并写入时，恢复后的发布属于本代；
    // 跨客户端不能靠这个下界证明同代，只信末次写入及精确对应的发布。
    let earliest =
        if revision.created_hlc <= reset && reset_client.as_deref() == Some(&revision.written_by) {
            reset.saturating_add(1)
        } else if revision.created_hlc > reset && revision.created_by == revision.written_by {
            revision.created_hlc
        } else {
            revision.written_hlc
        };
    let jobs = llm::legacy_dictionary_jobs(view, reset)?;
    let header_publications: BTreeSet<_> = jobs
        .iter()
        .filter(|job| job.header)
        .map(|job| (job.document.as_str(), job.completed_hlc))
        .collect();
    let kind = enum_text(&kind).ok_or_else(|| SqlError::row_shape(0))?;
    let mut after = String::new();
    loop {
        let page = store::legacy_model_publications(view, &kind, &after)?;
        let Some(last) = page.last() else {
            break;
        };
        after.clone_from(&last.id);
        for publication in page {
            // 墓碑是在重置前打的，这一行此后未复活。活行即使没更新，也可能在
            // 重置后由相同结果再次发布；重置后的墓碑同样不能排除此前的复活。
            if publication.deleted
                && publication.created_hlc <= reset
                && publication.updated_hlc.is_some_and(|stamp| stamp <= reset)
                && publication.created_by == revision.written_by
                && publication.updated_by.as_deref() == Some(revision.written_by.as_str())
            {
                continue;
            }
            let raw = publication.raw.trim();
            let Some(key) = model_term_key(raw) else {
                continue;
            };
            let Some(term) = terms.get_mut(&key) else {
                continue;
            };
            // inventory 等其他发布也可能贡献词条。早期实现没记是否收录，只保留
            // 这种可能性，防止把另一个资料的来源当成不存在。
            let mut stamp = None;
            let mut collected = false;
            if publication.from_header {
                let created = Some((publication.created_hlc, publication.created_by.as_str()));
                // 对模型表头提及，活行的更新来自表头发布；墓碑的更新只证明退役。
                let live_update = publication
                    .updated_hlc
                    .zip(publication.updated_by.as_deref())
                    .filter(|_| !publication.deleted);
                for (hlc, client) in created.into_iter().chain(live_update) {
                    if client == revision.written_by
                        && hlc >= earliest
                        && header_publications.contains(&(publication.document.as_str(), hlc))
                    {
                        stamp = stamp.max(Some(hlc));
                        collected |= hlc <= revision.written_hlc;
                    }
                }
            }
            let previous = term.publications.entry(publication.document).or_default();
            if raw == term.text {
                *previous = (*previous).max(stamp);
                term.has_collection_evidence |= collected;
            }
        }
    }
    if complete {
        mark_missing_legacy_sources(
            view,
            &mut terms,
            &jobs,
            (reset, reset_client.as_deref()),
            &kind,
        )?;
    }
    Ok(terms)
}

/// 逐词检查其他潜在活来源。解析记录独立于模型提及和完成任务，
/// 两种模型记录同时缺失时，仍核对该资料的可发布输入。
fn mark_missing_legacy_sources(
    view: &Query<'_>,
    terms: &mut BTreeMap<String, LegacyModelTerm>,
    jobs: &[llm::LegacyDictionaryJob],
    reset: (i64, Option<&str>),
    label: &str,
) -> Result<(), SqlError> {
    let mut by_document = BTreeMap::<_, Vec<_>>::new();
    for job in jobs {
        by_document
            .entry(job.document.as_str())
            .or_default()
            .push(job);
    }
    let mut after = String::new();
    const PAGE: u32 = 256;
    while terms
        .values()
        .any(|term| term.has_collection_evidence && !term.has_unknown_source)
    {
        let mut page: BTreeMap<_, _> = parse::legacy_model_inputs_after(view, &after, reset, PAGE)?
            .into_iter()
            .collect();
        for document in llm::legacy_dictionary_candidate_documents_after(view, &after, PAGE)? {
            page.entry(document).or_insert(true);
        }
        let page: Vec<_> = page.into_iter().take(PAGE as usize).collect();
        let Some((last, _)) = page.last() else {
            break;
        };
        after.clone_from(last);
        for (document, incomplete) in page {
            let jobs = by_document.remove(document.as_str()).unwrap_or_default();
            check_legacy_source_input(view, terms, &document, &jobs, incomplete, label)?;
        }
    }
    // 也检查已完成任务找不到已解析资料的情形。
    for (document, jobs) in by_document {
        check_legacy_source_input(view, terms, document, &jobs, false, label)?;
    }
    Ok(())
}

fn check_legacy_source_input(
    view: &Query<'_>,
    terms: &mut BTreeMap<String, LegacyModelTerm>,
    document: &str,
    jobs: &[&llm::LegacyDictionaryJob],
    incomplete: bool,
    label: &str,
) -> Result<(), SqlError> {
    if ingest::document_visibility(view, document)?
        .is_some_and(|visibility| visibility != ingest::DocumentVisibility::Current)
    {
        return Ok(());
    }
    let mut pending: BTreeMap<_, _> = terms
        .iter_mut()
        .filter(|(_, term)| {
            term.has_collection_evidence
                && !term.has_unknown_source
                && !term.publications.contains_key(document)
        })
        .map(|(key, term)| (key.as_str(), term))
        .collect();
    if pending.is_empty() {
        return Ok(());
    }
    let accepted_body = llm::legacy_dictionary_body_candidates(view, document, label)?;
    let has_accepted_body = !accepted_body.is_empty();
    for value in accepted_body.into_iter().flatten() {
        if let Some(key) = model_term_key(value.trim())
            && let Some(term) = pending.remove(key.as_str())
        {
            term.has_unknown_source = true;
        }
    }
    if pending.is_empty() {
        return Ok(());
    }
    let generations = parse::legacy_model_current_generations(view, document)?;
    if !incomplete
        && !generations.is_empty()
        && jobs.iter().all(|job| {
            generations
                .iter()
                .any(|(generation, _)| job.generation == Some(*generation))
        })
    {
        let body = has_accepted_body
            || jobs.iter().any(|job| !job.header)
            || llm::legacy_inventory_classification(view, document)?;
        for (generation, count) in generations {
            let blocks = parse::text_blocks_at(
                view,
                document,
                generation,
                llm::template_mapping::BLOCK_LIMIT,
            )?;
            if count > 0
                && blocks.len() as u64 == count
                && blocks
                    .iter()
                    .enumerate()
                    .all(|(index, block)| block.seq as usize == index)
            {
                let mentions = llm::run::replay_dictionary_headers(&blocks, label);
                for value in super::source::replay_dictionary_values(
                    view, document, generation, &blocks, &mentions,
                )? {
                    if let Some(key) = model_term_key(value.trim())
                        && let Some(term) = pending.remove(key.as_str())
                    {
                        term.has_unknown_source = true;
                    }
                }
                // 正文缺少当时的模型选择，只能查找潜在原文。
                if body {
                    for block in blocks
                        .iter()
                        .filter_map(super::source::possible_body_source_text)
                    {
                        let text = fold_model_term(block);
                        pending.retain(|key, term| {
                            if text.contains(*key) {
                                term.has_unknown_source = true;
                                false
                            } else {
                                true
                            }
                        });
                    }
                }
                if pending.is_empty() {
                    return Ok(());
                }
            } else {
                for term in pending.into_values() {
                    term.has_unknown_source = true;
                }
                return Ok(());
            }
        }
    } else {
        for term in pending.into_values() {
            term.has_unknown_source = true;
        }
    }
    Ok(())
}

/// 逐项补登已经证明的来源。其他资料存在缺证时，额外登记未知来源。
fn backfill_model_term(
    tx: &mut Tx<'_>,
    dictionary: &str,
    key: &str,
    term: LegacyModelTerm,
) -> Result<bool, SqlError> {
    let mut unknown = term.has_unknown_source || !term.has_collection_evidence;
    let mut live = false;
    if term.has_collection_evidence {
        for (document, stamp) in term.publications {
            let Some(stamp) = stamp else {
                unknown = true;
                continue;
            };
            let view = tx.query_view();
            let retired = if let Some(epoch) = ingest::location_document(&view, &document)? {
                // 当前生命周期晚于能证明的发布，相同结果可能没有改写提及。
                if epoch.hlc.pack().map_err(|_| SqlError::row_shape(0))? > stamp {
                    unknown = true;
                    continue;
                }
                false
            } else if ingest::document_visibility(&view, &document)?.is_some() {
                true
            } else {
                unknown = true;
                continue;
            };
            store::upsert_model_source(tx, dictionary, key, &term.text, &document, retired)?;
            live |= !retired;
        }
    }
    if unknown {
        store::upsert_model_source(tx, dictionary, key, &term.text, "", false)?;
    }
    Ok(!live && !unknown)
}

/// 跟随资料注销计划冻结词表变更。在同一写事务中复核并应用。
pub(crate) struct ModelDictionaryDeletion {
    documents: String,
    terms: Vec<store::ModelTermRemoval>,
    pub(crate) unknown: u64,
}

impl ModelDictionaryDeletion {
    pub(crate) fn stopped(&self) -> u64 {
        self.stopping().count() as u64
    }

    pub(crate) fn stopping(&self) -> impl Iterator<Item = (&str, &str)> {
        self.terms
            .iter()
            .filter(|term| !term.has_other_source)
            .map(|term| (term.dictionary.as_str(), term.key.as_str()))
    }

    pub(crate) fn apply(&self, tx: &mut Tx<'_>) -> Result<(), SqlError> {
        if self.terms.is_empty() {
            return Ok(());
        }
        store::retire_model_sources(tx, &self.documents)?;
        for spec in MODEL_DICTIONARIES {
            let removed: BTreeSet<_> = self
                .terms
                .iter()
                .filter(|term| term.dictionary == spec.1 && !term.has_other_source)
                .map(|term| term.key.as_str())
                .collect();
            if removed.is_empty() {
                continue;
            }
            let Some((mut dictionary, _)) = read_model_dictionary(&tx.query_view(), spec)? else {
                continue;
            };
            dictionary.entries.retain(|entry| {
                !model_term_key(&entry.key).is_some_and(|key| removed.contains(key.as_str()))
            });
            save_effective_model_dictionary(tx, &dictionary)?;
        }
        Ok(())
    }
}

pub(crate) fn plan_model_dictionary_deletion<'a>(
    view: &Query<'_>,
    documents: impl Iterator<Item = &'a str>,
) -> Result<ModelDictionaryDeletion, SqlError> {
    let documents = serde_json::to_string(&documents.collect::<Vec<_>>())
        .map_err(|_| SqlError::row_shape(0))?;
    Ok(ModelDictionaryDeletion {
        terms: store::model_term_removals(view, &documents)?,
        unknown: store::unknown_model_term_count(view)?,
        documents,
    })
}

pub(crate) fn model_dictionary_list(
    view: &Query<'_>,
    project_id: &str,
) -> Result<LlmModelDictionaryList, SqlError> {
    if !has_migration(view, "ext", 1)? {
        return Ok(LlmModelDictionaryList {
            revoked: false,
            items: Vec::new(),
            unknown_sources: None,
        });
    }
    let revoked = model_dictionary_revoked(view)?;
    let mut items = Vec::new();
    if revoked {
        return Ok(LlmModelDictionaryList {
            revoked,
            items,
            unknown_sources: None,
        });
    }
    let has_sources = has_migration(view, "ext", MODEL_DICTIONARY_SOURCE_VERSION)?;
    for spec in MODEL_DICTIONARIES {
        let effective = read_model_dictionary(view, spec)?;
        if has_sources {
            let mut enabled: BTreeMap<_, _> = effective
                .into_iter()
                .flat_map(|(dictionary, _)| dictionary.entries)
                .filter_map(|entry| Some((model_term_key(&entry.key)?, entry.key)))
                .collect();
            for (key, text, unknown) in store::model_term_statuses(view, spec.1)? {
                let current = enabled.remove(&key);
                let reason = if current.is_none() {
                    Some("来源资料已注销".to_owned())
                } else {
                    unknown.then(|| "来源未知".to_owned())
                };
                items.push(LlmModelDictionaryTerm {
                    kind: spec.0,
                    enabled: current.is_some(),
                    text: current.unwrap_or(text),
                    reason,
                });
            }
        } else if let Some((dictionary, _)) = effective {
            // 旧归档库可只读打开，尚未进入升级流程。
            items.extend(
                dictionary
                    .entries
                    .into_iter()
                    .map(|entry| LlmModelDictionaryTerm {
                        kind: spec.0,
                        text: entry.key,
                        enabled: true,
                        reason: Some("来源未知".to_owned()),
                    }),
            );
        }
    }
    let unknown_sources = model_dictionary_unknown_sources(view, project_id)?;
    Ok(LlmModelDictionaryList {
        revoked,
        items,
        unknown_sources,
    })
}

/// 只在已有来源表的项目库里计数，供只读自检使用。
pub(crate) fn model_dictionary_unknown_sources(
    view: &Query<'_>,
    project_id: &str,
) -> Result<Option<LlmModelDictionaryUnknownSources>, SqlError> {
    if !has_migration(view, "ext", MODEL_DICTIONARY_SOURCE_VERSION)? {
        return Ok(None);
    }
    let Some(mut notice) = LlmModelDictionaryUnknownSources::from_count(
        store::unknown_model_term_count(view)?,
        project_id,
    ) else {
        return Ok(None);
    };
    if let Some(value) = meta_get(view, MODEL_DICTIONARY_EVIDENCE_KEY)? {
        let missing: MissingLegacyEvidence =
            serde_json::from_str(&value).map_err(|_| SqlError::row_shape(0))?;
        notice.message.push_str(&missing.message());
    }
    Ok(Some(notice))
}

/// 当前项目是否显式撤销过且未恢复。哨兵是独立的未墓碑行，不参与规则加载。
pub(crate) fn model_dictionary_revoked(project: &Query<'_>) -> Result<bool, SqlError> {
    Ok(store::stored_dict(project, DictTable::Project, MODEL_REVOKED_ID)?.is_some())
}

/// 整层撤销：词典行打墓碑，同时保留一个禁用的哨兵，即使项目尚无词条也拦住后续自动发布。
/// 调用方以 `rule_change` 开启审计写事务，设置不含词条的审计细节。返回状态是否有变化。
pub(crate) fn revoke_model_dictionary(tx: &mut Tx<'_>) -> Result<bool, SqlError> {
    require_project(tx)?;
    if model_dictionary_revoked(&tx.query_view())? {
        return Ok(false);
    }
    tombstone_model_dictionaries(tx)?;
    store::discard_model_sources(tx, None, None)?;
    write_model_dictionary(
        tx,
        &model_dictionary(MODEL_REVOKED_ID, "模型词典已撤销", None, Vec::new()),
    )?;
    Ok(true)
}

/// 有效词表的实际停用集合，供确认和写事务共用。
pub(crate) struct UnknownModelRevoke {
    updates: Vec<(Dictionary, Vec<String>)>,
    pub(crate) discarded: u64,
}

impl UnknownModelRevoke {
    pub(crate) fn stopping(&self) -> impl Iterator<Item = (&str, &str)> {
        self.updates.iter().flat_map(|(dictionary, keys)| {
            keys.iter()
                .map(|key| (dictionary.id.as_str(), key.as_str()))
        })
    }

    pub(crate) fn apply(self, tx: &mut Tx<'_>) -> Result<(u64, u64), SqlError> {
        require_project(tx)?;
        let stopped = self.stopping().count() as u64;
        for (dictionary, _) in self.updates {
            save_effective_model_dictionary(tx, &dictionary)?;
        }
        let discarded = store::discard_unknown_model_sources(tx)?;
        Ok((stopped, discarded))
    }
}

pub(crate) fn unknown_model_revoke_plan(view: &Query<'_>) -> Result<UnknownModelRevoke, SqlError> {
    let mut updates = Vec::new();
    for spec in MODEL_DICTIONARIES {
        let keys: BTreeSet<_> = store::unknown_model_terms_to_stop(view, spec.1)?
            .into_iter()
            .collect();
        if !keys.is_empty()
            && let Some((mut dictionary, _)) = read_model_dictionary(view, spec)?
        {
            let mut stopping = Vec::new();
            dictionary.entries.retain(|entry| {
                if let Some(key) = model_term_key(&entry.key)
                    && keys.contains(&key)
                {
                    stopping.push(key);
                    return false;
                }
                true
            });
            if !stopping.is_empty() {
                updates.push((dictionary, stopping));
            }
        }
    }
    Ok(UnknownModelRevoke {
        updates,
        discarded: store::unknown_model_term_count(view)?,
    })
}

/// 显式恢复从后续发布收集；只清除撤销状态、不复活任何旧词条。模型配置的启停不改变这一状态。
/// 调用方以 `rule_change` 开启审计写事务。返回状态是否有变化。
pub(crate) fn resume_model_dictionary(tx: &mut Tx<'_>) -> Result<bool, SqlError> {
    require_project(tx)?;
    if !model_dictionary_revoked(&tx.query_view())? {
        return Ok(false);
    }
    tombstone_model_dictionaries(tx)?;
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    store::dict_tombstone(tx, DictTable::Project, MODEL_REVOKED_ID, &client, hlc)?;
    Ok(true)
}

/// 只在有启用的模型配置时加载（调用方按与路由一致的本地配置判定，不探查网关）。
/// 普通词典装配应先跳过所有保留 ID；这一入口只能从项目层取固定的三类，并将摘要供组成清单登记。
/// 引擎用 `dict/<词典 ID>` 标明回灌命中的来源；不能让导入规则显式引用这些 ID、替换该来源。
pub(crate) fn load_model_dictionaries(
    project: &Query<'_>,
    models_enabled: bool,
) -> Result<Vec<(Dictionary, String)>, SqlError> {
    if !models_enabled || model_dictionary_revoked(project)? {
        return Ok(Vec::new());
    }
    let mut loaded = Vec::new();
    for spec in MODEL_DICTIONARIES {
        if let Some(dictionary) = read_model_dictionary(project, spec)? {
            loaded.push(dictionary);
        }
    }
    loaded.sort_by(|a, b| a.0.id.cmp(&b.0.id));
    Ok(loaded)
}

fn require_project(tx: &Tx<'_>) -> Result<(), SqlError> {
    if tx.project_id().is_some() {
        Ok(())
    } else {
        Err(SqlError::invalid_input("模型词典只能写入项目库"))
    }
}

fn tombstone_model_dictionaries(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    for (_, id, _) in MODEL_DICTIONARIES {
        store::dict_tombstone(tx, DictTable::Project, id, &client, hlc)?;
    }
    Ok(())
}

fn model_dictionary(
    id: &str,
    name: &str,
    produces: Option<EntityType>,
    entries: Vec<DictEntry>,
) -> Dictionary {
    Dictionary {
        format_version: DICTIONARY_VERSION,
        id: id.into(),
        name: name.into(),
        version: MODEL_DICTIONARY_VERSION.into(),
        kind: DictionaryKind::Keywords,
        description: None,
        produces,
        category: None,
        case_insensitive: true,
        whole_word: true,
        entries,
        signature: None,
    }
}

fn write_model_dictionary(tx: &mut Tx<'_>, dictionary: &Dictionary) -> Result<(), SqlError> {
    let source = toml::to_string(dictionary)
        .map_err(|_| SqlError::invalid_input("内部项目词典无法序列化"))?;
    let row = StoredDictRow {
        dict_id: dictionary.id.clone(),
        version: dictionary.version.clone(),
        kind: kind_text(dictionary.kind).into(),
        digest: hex_lower(&text_digest(&source)),
        source,
        signed: false,
        enabled: dictionary.produces.is_some(),
    };
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    store::upsert_dict(tx, DictTable::Project, &row, &client, hlc)
}

fn save_effective_model_dictionary(
    tx: &mut Tx<'_>,
    dictionary: &Dictionary,
) -> Result<(), SqlError> {
    if dictionary.entries.is_empty() {
        let client = tx.client_id().to_string();
        let hlc = tx.hlc_packed();
        store::dict_tombstone(tx, DictTable::Project, &dictionary.id, &client, hlc)?;
        Ok(())
    } else {
        write_model_dictionary(tx, dictionary)
    }
}

/// 已启用且符合内部写入形态的词典。坏行不参与扫描，不把原文放进错误消息。
fn read_model_dictionary(
    project: &Query<'_>,
    (kind, id, name): (EntityType, &str, &str),
) -> Result<Option<(Dictionary, String)>, SqlError> {
    let Some(row) = store::stored_dict(project, DictTable::Project, id)? else {
        return Ok(None);
    };
    if !row.enabled
        || row.signed
        || row.version != MODEL_DICTIONARY_VERSION
        || row.kind != "keywords"
    {
        return Ok(None);
    }
    let Ok(dictionary) = parse_dictionary(&row.source, &DictLimits::USER) else {
        return Ok(None);
    };
    if dictionary.id != id
        || dictionary.name != name
        || dictionary.version != row.version
        || dictionary.kind != DictionaryKind::Keywords
        || dictionary.produces != Some(kind)
        || dictionary.category.is_some()
        || dictionary.description.is_some()
        || dictionary.signature.is_some()
        || !dictionary.case_insensitive
        || !dictionary.whole_word
        || dictionary.entries.is_empty()
        || dictionary.entries.len() > MODEL_TERM_LIMIT
        || row.digest != hex_lower(&text_digest(&row.source))
    {
        return Ok(None);
    }
    let mut previous = None;
    for entry in &dictionary.entries {
        let Some(key) = model_term_key(&entry.key) else {
            return Ok(None);
        };
        if entry.value.is_some()
            || !entry.attributes.is_empty()
            || previous.is_some_and(|prior| prior >= key)
        {
            return Ok(None);
        }
        previous = Some(key);
    }
    Ok(Some((dictionary, row.digest)))
}

/// 按引擎的全半角与 ASCII 大小写匹配口径去重，保留稳定的原文写法。按键升序截断，结果与批次顺序无关。
fn insert_model_term(terms: &mut BTreeMap<String, String>, key: String, raw: &str) {
    match terms.entry(key) {
        std::collections::btree_map::Entry::Occupied(mut existing) => {
            if raw < existing.get().as_str() {
                existing.insert(raw.into());
            }
        }
        std::collections::btree_map::Entry::Vacant(next) => {
            next.insert(raw.into());
        }
    }
    if terms.len() > MODEL_TERM_LIMIT {
        terms.pop_last();
    }
}

fn fold_model_term(raw: &str) -> String {
    raw.chars()
        .map(|ch| match ch {
            '\u{3000}' => ' ',
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(u32::from(ch) - 0xfee0).unwrap_or(ch),
            _ => ch,
        })
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

fn model_term_key(raw: &str) -> Option<String> {
    if raw.len() > MODEL_TERM_MAX_BYTES || raw.trim() != raw {
        return None;
    }
    let folded = fold_model_term(raw);
    let mut alphanumeric = 0;
    let mut alphabetic = false;
    for ch in folded.chars() {
        if ch.is_alphanumeric() {
            alphanumeric += 1;
            alphabetic |= ch.is_alphabetic();
        } else if !" ·・()&.'’-_".contains(ch) {
            return None;
        }
    }
    if !alphabetic || alphanumeric < if folded.is_ascii() { 3 } else { 2 } {
        return None;
    }
    // 不把通用列名、职位、系统类别与占位值当词条；只排整个值，不排包含这些词的专名。
    if matches!(
        folded.as_str(),
        "姓名"
            | "名字"
            | "部门"
            | "组织"
            | "公司"
            | "集团"
            | "中心"
            | "办公室"
            | "业务"
            | "项目"
            | "技术"
            | "研发"
            | "运维"
            | "安全"
            | "采购"
            | "财务"
            | "人事"
            | "系统"
            | "平台"
            | "软件"
            | "应用"
            | "系统名称"
            | "部门名称"
            | "管理"
            | "管理系统"
            | "业务系统"
            | "信息系统"
            | "测试"
            | "生产"
            | "默认"
            | "其他"
            | "未知"
            | "空白"
            | "暂无"
            | "无数据"
            | "未填写"
            | "不适用"
            | "管理员"
            | "员工"
            | "联系人"
            | "负责人"
            | "用户"
            | "test"
            | "testing"
            | "sample"
            | "example"
            | "demo"
            | "default"
            | "other"
            | "none"
            | "null"
            | "nil"
            | "nan"
            | "unknown"
            | "todo"
            | "true"
            | "false"
            | "tbd"
            | "name"
            | "full name"
            | "person"
            | "contact"
            | "employee"
            | "user"
            | "admin"
            | "root"
            | "department"
            | "division"
            | "office"
            | "company"
            | "organization"
            | "system"
            | "business system"
            | "information system"
            | "platform"
            | "application"
            | "software"
            | "erp"
            | "crm"
            | "oa"
    ) {
        return None;
    }
    Some(folded)
}

/// `dict list`：内置词典 + 全局层 + 项目层，同一 ID 只列生效的那一版（版本高者，相同时靠后的层级生效）。
/// 加载不了的行（导入后被改过、引擎升级后不再接受）照列，词条数记 0、不参与合并。
pub(crate) fn list(global: &Query<'_>, project: Option<&Query<'_>>) -> Result<DictList, SqlError> {
    let overrides = store::overrides(global)?;
    let mut rows: Vec<(Dictionary, DictRow)> = Vec::new();
    let mut broken: Vec<DictRow> = Vec::new();
    for (_, text) in clairmap_rules::builtin::dictionaries() {
        let dictionary: Dictionary =
            toml::from_str(text).map_err(|_| SqlError::invalid_input("内置词典无法解析"))?;
        rows.push((
            dictionary.clone(),
            dict_row(
                &dictionary,
                DictScope::Builtin,
                dictionary.entries.len(),
                true,
                true,
                &overrides,
            ),
        ));
    }
    let mut stored: Vec<(StoredDictRow, DictScope)> =
        store::stored_dicts(global, DictTable::Global)?
            .into_iter()
            .map(|row| (row, DictScope::Global))
            .collect();
    if let Some(project) = project {
        stored.extend(
            store::stored_dicts(project, DictTable::Project)?
                .into_iter()
                .map(|row| (row, DictScope::Project)),
        );
    }
    for (row, scope) in stored {
        if is_model_dictionary_id(&row.dict_id) {
            continue;
        }
        match parse_dictionary(&row.source, &DictLimits::USER) {
            Ok(dictionary) if dictionary.id == row.dict_id => {
                let signed = dictionary_signature_state(&dictionary) == SignatureState::Valid;
                let entries = dictionary.entries.len();
                rows.push((
                    dictionary.clone(),
                    dict_row(&dictionary, scope, entries, row.enabled, signed, &overrides),
                ));
            }
            _ => broken.push(DictRow {
                id: row.dict_id.clone(),
                name: row.dict_id.clone(),
                kind: kind_of(&row.kind).unwrap_or(DictionaryKind::Keywords),
                version: row.version,
                scope,
                entries: 0,
                enabled: row.enabled,
                signed: row.signed,
            }),
        }
    }
    // 生效的那一版：与引擎同一规则（版本高者，相同时靠后的赢）。
    let effective = select_dictionaries(
        &rows
            .iter()
            .map(|(dictionary, _)| dictionary.clone())
            .collect::<Vec<_>>(),
    );
    let mut items: Vec<DictRow> = Vec::new();
    for (id, dictionary) in &effective {
        // 同版本的多行里取靠后的那一行（内置 → 全局 → 项目，与合并规则一致）。
        if let Some((_, row)) = rows
            .iter()
            .rfind(|(_, row)| row.id == *id && row.version == dictionary.version)
        {
            items.push(row.clone());
        }
    }
    for row in broken {
        if !items.iter().any(|item| item.id == row.id) {
            items.push(row);
        }
    }
    items.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(DictList { items })
}

/// 词典的一行。`enabled`：行本身启用，且合成的关键词规则 `dict/<词典 ID>` 没有被启停覆盖停用。
fn dict_row(
    dictionary: &Dictionary,
    scope: DictScope,
    entries: usize,
    enabled: bool,
    signed: bool,
    overrides: &BTreeMap<String, bool>,
) -> DictRow {
    DictRow {
        id: dictionary.id.clone(),
        name: dictionary.name.clone(),
        kind: dictionary.kind,
        version: dictionary.version.clone(),
        scope,
        entries: u32::try_from(entries).unwrap_or(u32::MAX),
        enabled: enabled && overrides.get(&format!("dict/{}", dictionary.id)) != Some(&false),
        signed,
    }
}

/// 用途的序列化文本（与契约一致）。
fn kind_text(kind: DictionaryKind) -> &'static str {
    match kind {
        DictionaryKind::Keywords => "keywords",
        DictionaryKind::ProductAlias => "product_alias",
        DictionaryKind::WeakPassword => "weak_password",
        DictionaryKind::SensitivePath => "sensitive_path",
        DictionaryKind::Region => "region",
        DictionaryKind::PublicSuffix => "public_suffix",
        DictionaryKind::InternalSuffix => "internal_suffix",
        DictionaryKind::PlatformOwned => "platform_owned",
        DictionaryKind::Threat => "threat",
        DictionaryKind::Exclusion => "exclusion",
    }
}

/// 库里存的用途文本 → 枚举（写库时由本模块按契约序列化，读不出来时为 `None`）。
fn kind_of(text: &str) -> Option<DictionaryKind> {
    serde_json::from_value(serde_json::Value::String(text.to_string())).ok()
}

/// 审计里的用途标签（只能是写死的小写词；读不出来时记 `unknown`）。
fn kind_label_of(text: &str) -> &'static str {
    kind_of(text).map(kind_text).unwrap_or("unknown")
}

fn scope_text(scope: DictScope) -> &'static str {
    match scope {
        DictScope::Builtin => "builtin",
        DictScope::Global => "global",
        DictScope::Project => "project",
    }
}

/// 测试用：把导入词典的原文改成另一段文本（模拟导入之后被改坏或引擎升级后不再接受：装配时整条跳过，
/// `dict list` 里词条数记 0，doctor 报 `RULE_PACK_INVALID`）。
#[cfg(test)]
pub(crate) fn set_dict_source_for_test(
    db: &Db,
    dict_id: &str,
    from_project: bool,
    source: &str,
) -> Result<(), DictAdminError> {
    let table = if from_project {
        DictTable::Project
    } else {
        DictTable::Global
    };
    db.write(OpSpec::new(AuditAction::RuleChange, Via::Cli), |tx| {
        store::set_dict_source_for_test(tx, table, dict_id, source)
    })?;
    Ok(())
}

/// 只有代码与位置的问题。
fn issue(code: PackIssueCode, rule: &str, field: &str) -> PackIssue {
    PackIssue {
        code,
        rule: Some(rule.to_string()),
        field: Some(field.to_string()),
        line: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ingest::test_support::{TestProject, write_tx};

    #[test]
    fn llm_006_model_dictionary_filters_and_bounds_terms() {
        for noise in [
            "",
            "赵",
            "A1",
            "Ａ１",
            "部门",
            "研发",
            "ＤＥＦＡＵＬＴ",
            "12345",
            "名称\n词条",
            "alice@example.invalid",
            "https://example.invalid",
        ] {
            assert!(model_term_key(noise).is_none());
        }
        assert!(model_term_key(&"词".repeat(MODEL_TERM_MAX_BYTES)).is_none());
        assert_eq!(model_term_key("林沐").as_deref(), Some("林沐"));
        assert_eq!(
            model_term_key("ＡＣＭＥ-财务台").as_deref(),
            Some("acme-财务台")
        );

        let mut forward = BTreeMap::new();
        let mut reverse = BTreeMap::new();
        let terms: Vec<_> = (0..(MODEL_TERM_LIMIT + 8))
            .map(|n| format!("app-{n:03}"))
            .chain(["APP-001".to_string(), "ＡＰＰ-002".to_string()])
            .collect();
        for term in &terms {
            insert_model_term(&mut forward, model_term_key(term).expect("有效词条"), term);
        }
        for term in terms.iter().rev() {
            insert_model_term(&mut reverse, model_term_key(term).expect("有效词条"), term);
        }
        assert_eq!(forward.len(), MODEL_TERM_LIMIT);
        assert!(forward == reverse);
        assert_eq!(forward.get("app-001").map(String::as_str), Some("APP-001"));
        assert_eq!(forward.get("app-002").map(String::as_str), Some("app-002"));
        assert!(!forward.contains_key("app-128"));
    }

    #[test]
    fn llm_006_rework_evicted_term_drops_all_old_sources() {
        let project = TestProject::new();
        let session = &project.session;
        let last = "zzz-fixture";
        let words: Vec<_> = (0..MODEL_TERM_LIMIT)
            .map(|i| format!("aaa-{i:03}"))
            .collect();
        let publish = |document, terms: &[String]| {
            write_tx(session, |tx| {
                collect_model_dictionary(
                    tx,
                    document,
                    terms.iter().map(|word| (EntityType::Person, word.as_str())),
                )
            })
        };
        let retire = |document| {
            write_tx(session, |tx| {
                let plan =
                    plan_model_dictionary_deletion(&tx.query_view(), std::iter::once(document))?;
                plan.apply(tx)?;
                Ok::<_, SqlError>(plan.stopped())
            })
        };
        let one = [last.to_owned()];
        assert_eq!(publish("fixture-old", &one), 1);
        assert_eq!(publish("fixture-full", &words), MODEL_TERM_LIMIT);
        assert_eq!(publish("fixture-uncapped", &one), 0);
        assert_eq!(retire("fixture-full"), MODEL_TERM_LIMIT as u64);
        assert_eq!(publish("fixture-reanalysed", &one), 1);
        assert_eq!(retire("fixture-reanalysed"), 1);
        let list = session
            .db
            .read(|view| model_dictionary_list(view, &session.id))
            .unwrap();
        assert!(
            list.items
                .iter()
                .any(|term| term.text == last && !term.enabled)
        );
    }

    #[test]
    fn llm_006_model_dictionary_is_project_local_and_revocation_is_sticky() {
        let project = TestProject::new();
        let session = &project.session;
        let db = &session.db;
        let publish = || {
            write_tx(session, |tx| {
                collect_model_dictionary(
                    tx,
                    "fixture-document",
                    [
                        (EntityType::Person, " 林沐 "),
                        (EntityType::Person, "林沐"),
                        (EntityType::Person, "姓名"),
                        (EntityType::Department, "星河服务部"),
                        (EntityType::BusinessSystem, "Beacon-82"),
                        (EntityType::Credential, "outside-the-allowed-types"),
                    ],
                )
            })
        };
        let load = |enabled| {
            db.read(|view| load_model_dictionaries(view, enabled))
                .expect("读项目词典")
        };
        let revoked = || db.read(model_dictionary_revoked).expect("读撤销状态");
        let control = |operation: fn(&mut Tx<'_>) -> Result<bool, SqlError>| {
            db.write(OpSpec::new(AuditAction::RuleChange, Via::Cli), operation)
                .expect("变更模型词典状态")
        };

        assert!(!revoked());
        // 空层也可撤销；后续发布不能复活。显式恢复后才接受新发布。
        assert!(control(revoke_model_dictionary));
        assert!(revoked());
        assert!(!control(revoke_model_dictionary));
        assert_eq!(publish(), 0);
        assert!(load(true).is_empty());
        assert!(control(resume_model_dictionary));
        assert!(!control(resume_model_dictionary));
        assert!(!revoked());
        assert_eq!(publish(), 3);
        assert_eq!(publish(), 0);
        assert!(load(false).is_empty());

        let active = load(true);
        assert_eq!(active.len(), 3);
        assert_eq!(active[0].0.produces, Some(EntityType::BusinessSystem));
        assert_eq!(active[1].0.produces, Some(EntityType::Department));
        assert_eq!(active[2].0.produces, Some(EntityType::Person));
        assert!(active.iter().all(|(dict, digest)| {
            is_model_dictionary_id(&dict.id) && dict.entries.len() == 1 && digest.len() == 64
        }));
        let (ruleset, report) = compile(RulesetInput {
            packs: Vec::new(),
            disabled: &BTreeSet::new(),
            dictionaries: active.iter().map(|(dict, _)| dict.clone()).collect(),
            registry: None,
            vocabulary: &toml::from_str(clairmap_rules::builtin::vocabulary()).expect("内置词表"),
            limits_user: LoadLimits::USER,
        });
        assert!(report.errors.is_empty());
        let person = &active[2].0;
        let reference = format!("dict/{}", person.id);
        let hits = ruleset.test_text(&reference, "联络人：林沐。");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].entity_type, Some(EntityType::Person));
        assert_eq!(hits[0].rule, reference);
        let reserved_source = toml::to_string(person).expect("序列化测试词典");
        assert!(matches!(
            import_dict(db, Via::Cli, &reserved_source, true),
            Err(DictAdminError::ReservedNamespace)
        ));
        let removal = remove_dict(db, Via::Cli, &person.id, true);
        assert!(matches!(
            removal,
            Err(DictAdminError::Store(DbError::Sql(error)))
                if error.message().is_some_and(|reason| reason.contains("整层撤销"))
        ));
        assert_eq!(load(true).len(), 3);

        // 整层操作不影响普通词典，过去的词条也不会随显式恢复立刻装配。
        let regular = reserved_source.replace(&person.id, "example.project-people");
        import_dict(db, Via::Cli, &regular, true).expect("导入普通项目词典");
        assert!(control(revoke_model_dictionary));
        assert!(load(true).is_empty());
        assert_eq!(publish(), 0);
        assert!(control(resume_model_dictionary));
        assert!(load(true).is_empty());
        assert!(
            remove_dict(db, Via::Cli, "example.project-people", true)
                .expect("删除普通词典")
                .removed
        );
        assert_eq!(publish(), 3);
        assert_eq!(load(true).len(), 3);
        assert!(
            project
                .runtime
                .global
                .write(
                    OpSpec::new(AuditAction::RuleChange, Via::Cli),
                    revoke_model_dictionary
                )
                .is_err()
        );
    }
}
