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
use clairmap_contracts::dictionary::{Dictionary, DictionaryKind, PlatformRegistry, Vocabulary};
use clairmap_contracts::rule_cmd::{
    DictImportResult, DictList, DictRemoveResult, DictRow, DictScope, PackIssue, PackIssueCode,
};
use clairmap_rules::dict::{DictLimits, parse_dictionary, select_dictionaries};
use clairmap_rules::engine::{RulesetInput, compile};
use clairmap_rules::pack::{LoadLimits, text_digest};

use super::ruleset::{SignatureState, dictionary_signature_state};
use super::store::{self, DictTable, StoredDictRow};
use crate::infra::db::{
    AuditDetail, Db, DbError, OpSpec, Query, SqlError, WriteError, hex_lower, is_safe_token,
};

/// 官方保留的词典 ID 前缀（与规则包相同）。
const OFFICIAL_PREFIX: &str = "clairmap.";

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
