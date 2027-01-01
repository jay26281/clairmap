//! 规则包管理与规则测试（`rule list/show/test/check/import/enable/disable`；ADR-0039 D96、D99）。
//!
//! - [`check_pack`]：只读地检查一份规则包文本——解析、加载时检查、与内置包一起编译、跑样例、签名状态，以及 YARA 规则的
//!   编译检查（在 worker 里编译，[`super::classify::check_yara_rules`]；ADR-0039 D92 第 2 点）；
//! - [`import_pack`]：检查通过后写入全局库（同 ID 覆盖），并在同一个事务里记 `rule_change` 审计；
//!   只有 YARA 编译错误的包照常导入但停用（同 D96 第 7 点对样例失败的处理）；
//! - [`toggle`]：整包或单条规则的启停；导入的整包改 `ext_rule_pack.enabled`，其余写 `ext_rule_override`；
//!   YARA 规则编译不过的包或规则不能启用；
//! - [`list`]、[`show`]：内置包 + 导入包；
//! - [`test_text`]、[`test_samples`]、[`test_document`]：`rule test` 的三种输入。
//!
//! 红线（LOG-004、SEC-006）：规则包原文、样例文本与匹配到的值只经内存与加密库处理，**不进日志、错误信息与审计 detail**。
//! 本模块的错误只说明是哪一类问题（[`RuleAdminError`]），命令层再把它们映射成固定的中文说明。
//!
//! 规则集装配不在这里：抽取用 [`super::active_ruleset`]；`rule test` 用只含目标包的临时规则集（[`target_ruleset`]），
//! 它只依赖内置词典与平台注册表，不读用户词典（M1 还没有用户词典，D97 的导入由 s8-b2 接入）。

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::dictionary::{Dictionary, PlatformRegistry, Vocabulary};
use clairmap_contracts::rule_cmd::{
    MatcherKind, PackIssue, PackIssueCode, PackOrigin, PackRow, RuleCheckReport, RuleDetail,
    RuleHit, RuleImportResult, RuleList, RuleListParams, RuleRow, RuleTestResult, RuleToggleResult,
};
use clairmap_contracts::rulepack::{Matcher, RelaxLevel, Rule, RulePack};
use clairmap_rules::engine::{
    BlockInput, Budget, DocInput, ExternalRefInput, ExtractError, Extraction, Ruleset,
    RulesetInput, compile_with_level,
};
use clairmap_rules::pack::{LoadLimits, PackOrigin as PackSource, parse_pack, text_digest};

use super::classify::{self, CompileCheck, SandboxEnv};
use super::ruleset::{MAX_IMPORTED_PACKS, SignatureState, signature_state};
use super::store::{
    ImportedPackRow, imported_pack, imported_pack_count, imported_packs, overrides, pack_exists,
    set_pack_enabled, upsert_override, upsert_pack,
};
use crate::infra::db::{
    AuditDetail, Db, DbError, OpSpec, Query, SqlError, WriteError, hex_lower, is_safe_token,
};
use crate::modules::{ingest, parse};

/// 规则管理命令的失败。只有类别：**不带包原文、样例文本与匹配到的值**（LOG-004）。
#[derive(Debug)]
pub(crate) enum RuleAdminError {
    /// 包或规则不存在。
    NotFound,
    /// 目标写法不对（空、含有多个 `/`）。
    InvalidTarget,
    /// 包在当前引擎下加载失败。
    InvalidPack,
    /// 用了官方保留前缀而没有有效的官方签名（D96 第 3 点）。
    ReservedNamespace,
    /// 样例没有全部通过，不能启用（D96 第 7 点）。
    SamplesFailed,
    /// 导入的规则包已达上限（64 个，D96 第 4 点）。
    TooManyPacks,
    /// 包里启用的 YARA 规则在 worker 里编译不过，不能启用（D92 第 2 点）。
    YaraCompileFailed,
    /// 文档没有当前（生效）的解析结果，`rule test --doc` 无从喂入。
    NoIr,
    /// 显式披露无法在临界区的预算内完成；不交付部分结果。
    TrialOverBudget,
    /// 披露准备后文档已不可用或当前解析代次变了。
    DocumentChanged,
    /// 数据库或审计的错误。
    Store(DbError),
}

impl std::fmt::Display for RuleAdminError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotFound => "规则包或规则不存在",
            Self::InvalidTarget => "目标写法不对",
            Self::InvalidPack => "规则包加载失败",
            Self::ReservedNamespace => "官方保留的包 ID 需要有效的官方签名",
            Self::SamplesFailed => "规则包的样例没有全部通过",
            Self::TooManyPacks => "导入的规则包已达上限",
            Self::YaraCompileFailed => "规则包的 YARA 规则编译失败，不能启用",
            Self::NoIr => "文档没有生效的解析结果",
            Self::TrialOverBudget => "试跑超过单次披露的预算",
            Self::DocumentChanged => "文档在准备披露期间发生变化",
            Self::Store(_) => "规则包操作失败",
        })
    }
}

impl std::error::Error for RuleAdminError {}

impl From<DbError> for RuleAdminError {
    fn from(error: DbError) -> Self {
        Self::Store(error)
    }
}

impl From<SqlError> for RuleAdminError {
    fn from(error: SqlError) -> Self {
        Self::Store(DbError::Sql(error))
    }
}

impl From<WriteError<SqlError>> for RuleAdminError {
    fn from(error: WriteError<SqlError>) -> Self {
        match error {
            WriteError::Op(error) => Self::Store(DbError::Sql(error)),
            WriteError::OpAndAudit { op, .. } => Self::Store(DbError::Sql(op)),
            WriteError::Audit(error) => Self::Store(DbError::Audit(error)),
            WriteError::Db(error) => Self::Store(error),
        }
    }
}

/// 检查一份规则包文本（只读；不读库）：解析、加载时检查、与内置包一起编译、跑样例、签名状态，以及 YARA 规则的编译检查。
///
/// `ok` 只看加载与编译是否通过；样例失败与词表告警各自计数（D96 第 5、7 点）。包 ID 与内置包重名、或用了官方
/// 保留前缀而没有有效签名，都是错误（后者是导入时唯一的拒绝，D96 第 3 点）。YARA 规则的编译错误也是错误（`YaraCompile`，
/// 带规则 ID 与行号），但 [`import_pack`] 照常导入这样的包、只是停用它（D92 第 2 点）。
///
/// `sandbox` 给出分类要用的沙箱环境：没有它（命令层取不到产品位置）或 worker 起不来时，编译检查做不成，只给
/// `YaraEngineUnavailable` 告警、不阻止导入与启用（规则只是不生效，doctor 另报）。worker 起来了而编译会话失败（超时、
/// 超内存等）不是引擎不可用：报一条不带规则 ID 的 `YaraCompile` 错误，与编译错误一样可导入、不能启用。
pub(crate) fn check_pack(text: &str, sandbox: Option<&SandboxEnv>) -> RuleCheckReport {
    let mut report = RuleCheckReport::default();
    let pack = match parse_pack(text, &LoadLimits::USER) {
        Ok(pack) => pack,
        Err(issue) => {
            report.errors.push(issue);
            return report;
        }
    };
    report.pack_id = Some(pack.id.clone());
    report.version = Some(pack.version.clone());
    let signature = signature_state(&pack);
    report.signed = signature == SignatureState::Valid;
    if signature == SignatureState::Invalid {
        report.warnings.push(issue(PackIssueCode::BadSignature));
    }
    if pack.id.starts_with("clairmap.") && signature != SignatureState::Valid {
        report.errors.push(PackIssue {
            code: PackIssueCode::ReservedNamespace,
            rule: None,
            field: Some("id".to_string()),
            line: None,
        });
    }
    // 内置包的包 ID 不能被用户的包顶替：编译按包 ID 去重，会静默丢掉其中一个。
    if builtin_ids().contains(pack.id.as_str()) {
        report.errors.push(PackIssue {
            code: PackIssueCode::Schema,
            rule: None,
            field: Some("id".to_string()),
            line: None,
        });
    }
    // 签名与保留前缀已经在这里处理过，编译时不再让引擎重复报一次（否则同一个问题出现两条）。
    // 与内置包一起编译：包 ID 与规则引用的冲突在这里才会出现（内置包随程序内嵌，装配时也在一起）。
    match compile_with_builtins(
        pack.clone(),
        PackSource::Imported { signed: true },
        builtin_dictionaries().unwrap_or_default(),
    ) {
        Ok((ruleset, load)) => {
            report.errors.extend(load.errors);
            report.warnings.extend(load.warnings);
            report.ungated_rules = load.ungated_rules;
            report.samples = ruleset.run_samples(&pack.id);
        }
        // 内置词表、注册表或词典解析失败是程序缺陷；不给自由文本。
        Err(_) => report.errors.push(issue(PackIssueCode::Schema)),
    }
    // YARA 规则（EXT-003、ADR-0039 D92 第 2 点）：包里启用的 YARA 规则在 worker 里编译（`compile_only` 任务），错误带规则 ID
    // 与行号；正则串里不带上界的重复只是告警（裁决 V1：boreal 的超时打断不了正则的内层循环）。包已经有别的错误时不再起 worker。
    if report.errors.is_empty() {
        let yara_rules: Vec<(&str, &str)> = pack
            .rules
            .iter()
            .filter(|rule| rule.enabled)
            .filter_map(|rule| match &rule.matcher {
                Matcher::Yara { source } => Some((rule.id.as_str(), source.as_str())),
                _ => None,
            })
            .collect();
        if !yara_rules.is_empty() {
            let (errors, warnings) = classify::check_yara_rules(&yara_rules, sandbox);
            report.errors.extend(errors);
            report.warnings.extend(warnings);
        }
    }
    report.ok = report.errors.is_empty();
    report
}

/// 检查报告里只有 YARA 编译错误（`YaraCompile`）而没有别的错误：这样的包可以导入、不能启用。
fn only_yara_errors(report: &RuleCheckReport) -> bool {
    report
        .errors
        .iter()
        .all(|issue| issue.code == PackIssueCode::YaraCompile)
}

/// 报告里有 YARA 编译错误。
fn has_yara_errors(report: &RuleCheckReport) -> bool {
    report
        .errors
        .iter()
        .any(|issue| issue.code == PackIssueCode::YaraCompile)
}

/// 导入一份规则包文本（命令层已按大小上限读过文件）。检查不通过的包不写入；样例失败、或只有 YARA 规则编译错误的包
/// 照常导入但停用（D96 第 7 点、D92 第 2 点）。同一个事务里写包与 `rule_change` 审计。
pub(crate) fn import_pack(
    global: &Db,
    via: Via,
    text: &str,
    sandbox: Option<&SandboxEnv>,
) -> Result<RuleImportResult, RuleAdminError> {
    let report = check_pack(text, sandbox);
    if !report.ok && !only_yara_errors(&report) {
        return Err(
            if report
                .errors
                .iter()
                .any(|issue| issue.code == PackIssueCode::ReservedNamespace)
            {
                RuleAdminError::ReservedNamespace
            } else {
                RuleAdminError::InvalidPack
            },
        );
    }
    let pack = parse_pack(text, &LoadLimits::USER).map_err(|_| RuleAdminError::InvalidPack)?;
    let signed = report.signed;
    let key_id = if signed {
        pack.signature
            .as_ref()
            .map(|signature| signature.key_id.clone())
    } else {
        None
    };
    let enabled = report.samples.failed.is_empty() && !has_yara_errors(&report);
    let rules = u32::try_from(pack.rules.len()).unwrap_or(u32::MAX);
    let row = ImportedPackRow {
        pack_id: pack.id.clone(),
        version: pack.version.clone(),
        digest: hex_lower(&text_digest(text)),
        source: text.to_string(),
        signed,
        key_id,
        enabled,
        rules,
    };
    // 上限在事务之外先看一次，给出明确的错误；事务里再核一次，避免并发导入绕过。
    let existing = global.read(|view| pack_exists(view, &pack.id))?;
    if !existing {
        let count = global.read(imported_pack_count)?;
        if count >= MAX_IMPORTED_PACKS as u64 {
            return Err(RuleAdminError::TooManyPacks);
        }
    }
    let pack_id = pack.id.clone();
    let pack_name = pack.name.clone();
    let version = pack.version.clone();
    let warnings = report.warnings.len() as u32;
    let report_for_result = report.clone();
    let result = global.write(
        OpSpec::new(AuditAction::RuleChange, via),
        |tx| -> Result<RuleImportResult, SqlError> {
            let (exists, old, count) = {
                let view = tx.query_view();
                (
                    pack_exists(&view, &pack_id)?,
                    imported_pack(&view, &pack_id)?,
                    imported_pack_count(&view)?,
                )
            };
            if !exists && count >= MAX_IMPORTED_PACKS as u64 {
                return Err(SqlError::invalid_input("导入的规则包已达上限"));
            }
            let replaced = old.map(|row| row.version);
            let client = tx.client_id().to_string();
            let hlc = tx.hlc_packed();
            upsert_pack(tx, &row, &client, hlc)?;
            let mut detail = AuditDetail::new()
                .id("pack", &pack_id)
                .count("rules", u64::from(rules))
                .flag("signed", signed)
                .flag("enabled", enabled)
                .flag("replaced", replaced.is_some());
            if is_safe_token(&version) {
                detail = detail.id("version", &version);
            }
            tx.set_detail(detail);
            Ok(RuleImportResult {
                pack: PackRow {
                    id: pack_id.clone(),
                    name: pack_name.clone(),
                    version: version.clone(),
                    origin: PackOrigin::Imported,
                    signed,
                    enabled,
                    rules,
                    enabled_rules: if enabled { rules } else { 0 },
                    warnings,
                    invalid: false,
                },
                replaced,
                report: report_for_result,
            })
        },
    )?;
    Ok(result)
}

/// 启用或停用一个包或一条规则。导入的整包改 `ext_rule_pack.enabled`，其余写 `ext_rule_override`；
/// 启用样例没有全部通过、或 YARA 规则编译不过的导入包以错误拒绝（D96 第 7 点、D92 第 2 点）；启用单条 YARA 规则时
/// 它的源码要编译得过。记一条 `rule_change` 审计（即使状态没有变化也记，事件本身记录“有人执行过这次启停”）。
pub(crate) fn toggle(
    global: &Db,
    via: Via,
    target: &str,
    enabled: bool,
    sandbox: Option<&SandboxEnv>,
) -> Result<RuleToggleResult, RuleAdminError> {
    let (pack_id, rule_id) = split_target(target)?;
    let (pack, _origin, row) = load_target(global, &pack_id)?;
    if let Some(rule_id) = rule_id.as_deref()
        && !pack.rules.iter().any(|rule| rule.id == rule_id)
    {
        return Err(RuleAdminError::NotFound);
    }
    let overrides = global.read(overrides)?;
    let pack_enabled = match &row {
        Some(row) => row.enabled && overrides.get(&pack_id) != Some(&false),
        None => overrides.get(&pack_id) != Some(&false),
    };
    let reference = match rule_id.as_deref() {
        Some(rule_id) => format!("{pack_id}/{rule_id}"),
        None => pack_id.clone(),
    };
    let current = match rule_id.as_deref() {
        Some(rule_id) => {
            let rule_enabled = pack
                .rules
                .iter()
                .find(|rule| rule.id == rule_id)
                .is_some_and(|rule| rule.enabled);
            pack_enabled && rule_enabled && overrides.get(&reference) != Some(&false)
        }
        None => pack_enabled,
    };
    let changed = current != enabled;
    if enabled && changed {
        // 启用样例失败（或已加载不了）的导入包：拒绝（D96 第 7 点）；只有 YARA 编译错误的是另一类原因。
        if rule_id.is_none()
            && let Some(row) = &row
            && !row.enabled
        {
            let report = check_pack(&row.source, sandbox);
            let other_errors = report
                .errors
                .iter()
                .any(|issue| issue.code != PackIssueCode::YaraCompile);
            if other_errors || !report.samples.failed.is_empty() {
                return Err(RuleAdminError::SamplesFailed);
            }
            if has_yara_errors(&report) {
                return Err(RuleAdminError::YaraCompileFailed);
            }
        }
        // 启用一条 YARA 规则：源码编译不过就拒绝（同一规则集对每份文档都编译不过，启用它会让分类整轮失败）；worker 起来了
        // 而编译会话失败（超时、超内存等）同样拒绝。引擎不可用（worker 没起来）只提醒，不拒绝。
        if let Some(rule) = rule_id
            .as_deref()
            .and_then(|rule_id| pack.rules.iter().find(|rule| rule.id == rule_id))
            && let Matcher::Yara { source } = &rule.matcher
        {
            let check = classify::compile_check(
                sandbox,
                vec![clairmap_contracts::worker::YaraSource {
                    index: 0,
                    source: source.clone(),
                }],
            );
            let refused = match check {
                CompileCheck::Errors(errors) => !errors.is_empty(),
                CompileCheck::SessionFailed | CompileCheck::TooLarge => true,
                CompileCheck::Unavailable => false,
            };
            if refused {
                return Err(RuleAdminError::YaraCompileFailed);
            }
        }
    }
    let imported_whole_pack = rule_id.is_none() && row.is_some();
    let audit_pack = pack_id.clone();
    let audit_rule = rule_id.clone();
    let result = global.write(
        OpSpec::new(AuditAction::RuleChange, via),
        |tx| -> Result<RuleToggleResult, SqlError> {
            if imported_whole_pack {
                let client = tx.client_id().to_string();
                let hlc = tx.hlc_packed();
                set_pack_enabled(tx, &audit_pack, enabled, &client, hlc)?;
            } else {
                let client = tx.client_id().to_string();
                let hlc = tx.hlc_packed();
                upsert_override(tx, &reference, enabled, &client, hlc)?;
            }
            let mut detail = AuditDetail::new()
                .id("pack", &audit_pack)
                .flag("enabled", enabled)
                .flag("changed", changed);
            if let Some(rule) = &audit_rule {
                detail = detail.id("rule", rule);
            }
            tx.set_detail(detail);
            Ok(RuleToggleResult {
                target: target.to_string(),
                enabled,
                changed,
            })
        },
    )?;
    Ok(result)
}

/// `rule list`：内置包 + 导入包（`--pack` 只看一个，`--rules` 逐条列出规则）。
pub(crate) fn list(
    global: &Query<'_>,
    params: &RuleListParams,
) -> Result<RuleList, RuleAdminError> {
    let overrides = overrides(global)?;
    let dictionaries = builtin_dictionaries()?;
    let mut entries: Vec<(RulePack, PackRow, PackSource)> = Vec::new();
    let mut imported_rows = imported_packs(global)?;
    if let Some(wanted) = &params.pack {
        imported_rows.retain(|row| &row.pack_id == wanted);
    }
    for (file, text) in clairmap_rules::builtin::packs() {
        let id = file.trim_end_matches(".rules.toml").to_string();
        if let Some(wanted) = &params.pack
            && *wanted != id
        {
            continue;
        }
        let pack = match parse_pack(text, &LoadLimits::BUILTIN) {
            Ok(pack) => pack,
            Err(_) => {
                // 内置包解析失败是程序缺陷；仍然列出它，标为无效。
                entries.push((
                    RulePack {
                        format_version: 1,
                        id: id.clone(),
                        name: id.clone(),
                        version: String::new(),
                        min_engine: None,
                        description: None,
                        rules: Vec::new(),
                        example_ranges: Vec::new(),
                        signature: None,
                    },
                    PackRow {
                        id: id.clone(),
                        name: id,
                        version: String::new(),
                        origin: PackOrigin::Builtin,
                        signed: true,
                        enabled: false,
                        rules: 0,
                        enabled_rules: 0,
                        warnings: 0,
                        invalid: true,
                    },
                    PackSource::Builtin,
                ));
                continue;
            }
        };
        let report = compile_single(
            pack.clone(),
            PackSource::Builtin,
            referenced_dictionaries(&pack, &dictionaries),
        )
        .map(|(_, load)| load)
        .unwrap_or_default();
        let pack_enabled = overrides.get(&pack.id) != Some(&false);
        let row = pack_row(
            &pack,
            PackOrigin::Builtin,
            true,
            pack_enabled,
            &overrides,
            report.warnings.len(),
            !report.errors.is_empty(),
        );
        entries.push((pack, row, PackSource::Builtin));
    }
    for row in imported_rows {
        match parse_pack(&row.source, &LoadLimits::USER) {
            Ok(pack) if pack.id == row.pack_id => {
                let signature = signature_state(&pack);
                let signed = signature == SignatureState::Valid;
                let report = compile_single(
                    pack.clone(),
                    PackSource::Imported { signed },
                    referenced_dictionaries(&pack, &dictionaries),
                )
                .map(|(_, load)| load)
                .unwrap_or_default();
                let pack_enabled = row.enabled && overrides.get(&row.pack_id) != Some(&false);
                let pack_row = pack_row(
                    &pack,
                    PackOrigin::Imported,
                    signed,
                    pack_enabled,
                    &overrides,
                    report.warnings.len(),
                    !report.errors.is_empty(),
                );
                entries.push((pack, pack_row, PackSource::Imported { signed }));
            }
            _ => {
                // 库里的包加载失败（导入后被改过，或引擎升级后不再接受）：列出元数据，标为无效。
                entries.push((
                    RulePack {
                        format_version: 1,
                        id: row.pack_id.clone(),
                        name: row.pack_id.clone(),
                        version: row.version.clone(),
                        min_engine: None,
                        description: None,
                        rules: Vec::new(),
                        example_ranges: Vec::new(),
                        signature: None,
                    },
                    PackRow {
                        id: row.pack_id.clone(),
                        name: row.pack_id,
                        version: row.version,
                        origin: PackOrigin::Imported,
                        signed: row.signed,
                        enabled: row.enabled,
                        rules: 0,
                        enabled_rules: 0,
                        warnings: 0,
                        invalid: true,
                    },
                    PackSource::Imported { signed: row.signed },
                ));
            }
        }
    }
    if let Some(wanted) = &params.pack
        && !entries.iter().any(|(_, row, _)| &row.id == wanted)
    {
        return Err(RuleAdminError::NotFound);
    }
    entries.sort_by(|a, b| a.1.id.cmp(&b.1.id));
    let mut packs = Vec::with_capacity(entries.len());
    let mut rules = Vec::new();
    for (pack, row, _) in &entries {
        if params.rules {
            rules.extend(pack.rules.iter().map(|rule| {
                RuleRow {
                    reference: format!("{}/{}", pack.id, rule.id),
                    name: rule.name.clone(),
                    category: rule.category,
                    severity: rule.severity,
                    produces: rule.produces,
                    matcher: matcher_kind(&rule.matcher),
                    enabled: row.enabled
                        && rule.enabled
                        && overrides.get(&format!("{}/{}", pack.id, rule.id)) != Some(&false),
                    samples: u32::try_from(
                        rule.examples.positive.len() + rule.examples.negative.len(),
                    )
                    .unwrap_or(u32::MAX),
                }
            }));
        }
        packs.push(row.clone());
    }
    Ok(RuleList { packs, rules })
}

/// `rule show`：包（`rule` 为空）或包里的某条规则（给完整的 `Rule` 定义）。
pub(crate) fn show(global: &Query<'_>, target: &str) -> Result<RuleDetail, RuleAdminError> {
    let (pack_id, rule_id) = split_target(target)?;
    let (pack, origin, row) = load_target_query(global, &pack_id)?;
    let rule: Option<Rule> = match rule_id.as_deref() {
        Some(rule_id) => Some(
            pack.rules
                .iter()
                .find(|rule| rule.id == rule_id)
                .cloned()
                .ok_or(RuleAdminError::NotFound)?,
        ),
        None => None,
    };
    let overrides = overrides(global)?;
    let signed = match &origin {
        PackSource::Builtin => true,
        PackSource::Imported { signed } => *signed,
    };
    let pack_enabled = match &row {
        Some(row) => row.enabled && overrides.get(&pack_id) != Some(&false),
        None => overrides.get(&pack_id) != Some(&false),
    };
    let report = compile_single(
        pack.clone(),
        origin,
        referenced_dictionaries(&pack, &builtin_dictionaries()?),
    )
    .map(|(_, load)| load)
    .unwrap_or_default();
    let pack_row = pack_row(
        &pack,
        match &row {
            Some(_) => PackOrigin::Imported,
            None => PackOrigin::Builtin,
        },
        signed,
        pack_enabled,
        &overrides,
        report.warnings.len(),
        !report.errors.is_empty(),
    );
    Ok(RuleDetail {
        pack: pack_row,
        rule,
    })
}

/// `rule test --text`：对一段文本只跑目标包（或目标规则）。文本只在内存里（D99 第 3 点）。
pub(crate) fn test_text(
    global: &Query<'_>,
    target: &str,
    text: &str,
) -> Result<RuleTestResult, RuleAdminError> {
    let ruleset = target_ruleset(global, target)?;
    Ok(trial_hits(ruleset.test_text(target, text)))
}

/// `rule test` 不给文本与文档：跑目标包（或目标规则）的样例。
pub(crate) fn test_samples(
    global: &Query<'_>,
    target: &str,
    masked: bool,
) -> Result<RuleTestResult, RuleAdminError> {
    let ruleset = target_ruleset(global, target)?;
    Ok(RuleTestResult {
        hits: Vec::new(),
        samples: Some(ruleset.run_samples(target)),
        masked,
    })
}

/// `rule test --doc`：取文档当前（生效）的 IR，与抽取一样逐块喂给目标规则集（D99 第 1 点）。
pub(crate) fn test_document(
    global: &Query<'_>,
    project: &Query<'_>,
    document_id: &str,
    target: &str,
) -> Result<RuleTestResult, RuleAdminError> {
    let rules = document_rules(global, target)?;
    let head = parse::extraction_ir(project, document_id)?.ok_or(RuleAdminError::NoIr)?;
    let refs = parse::ir_external_refs(project, document_id, head.generation)?;
    rules.run(project, document_id, head.generation, &refs, false)
}

// 这些上限只用于显式披露（D153），不改变普通试跑。读取原有外链整页与编译规则都放在临界区外。
const TRIAL_MAX_BLOCKS: u64 = 1_024;
const TRIAL_MAX_BYTES: usize = 1 << 20;
const TRIAL_MAX_BLOCK_BYTES: usize = 64 << 10;
const TRIAL_MAX_REFS: usize = 1_024;
const TRIAL_DURATION: Duration = Duration::from_secs(2);
const REVEAL_MAX_HITS: u32 = 1_024;

/// 生成并保留披露所用的有界准备材料；不试跑项目正文、不对外发送结果。解析代次一经落库不会原地改写。
pub(crate) fn prepare_document_trial(
    global: &Query<'_>,
    project: &Query<'_>,
    document_id: String,
    target: &str,
) -> Result<DocumentTrial, RuleAdminError> {
    let head = parse::extraction_ir(project, &document_id)?.ok_or(RuleAdminError::NoIr)?;
    if head.blocks > TRIAL_MAX_BLOCKS {
        return Err(RuleAdminError::TrialOverBudget);
    }
    let refs = parse::ir_external_refs(project, &document_id, head.generation)?;
    if refs.len() > TRIAL_MAX_REFS
        || refs.iter().map(|r| r.target.len()).sum::<usize>() > TRIAL_MAX_BYTES
    {
        return Err(RuleAdminError::TrialOverBudget);
    }
    let rules = document_rules(global, target)?;
    Ok(DocumentTrial {
        document_id,
        generation: head.generation,
        refs,
        rules,
    })
}

/// 披露准备材料包含外链原文，刻意不实现 `Debug`。
pub(crate) struct DocumentTrial {
    document_id: String,
    generation: u32,
    refs: Vec<parse::IrExternalRef>,
    rules: DocumentRules,
}

impl DocumentTrial {
    /// 在受审计事务的只读快照内重验固定的文档和代次，再生成本次结果。代次变了不沿用原有外链。
    pub(crate) fn run(self, project: &Query<'_>) -> Result<RuleTestResult, RuleAdminError> {
        if ingest::document_origin(project, &self.document_id)?.is_none()
            || parse::extraction_ir(project, &self.document_id)?
                .is_none_or(|head| head.generation != self.generation)
        {
            return Err(RuleAdminError::DocumentChanged);
        }
        self.rules.run(
            project,
            &self.document_id,
            self.generation,
            &self.refs,
            true,
        )
    }
}

struct DocumentRules {
    ruleset: Ruleset,
    tags: BTreeMap<String, Vec<String>>,
}

fn document_rules(global: &Query<'_>, target: &str) -> Result<DocumentRules, RuleAdminError> {
    let (pack, origin) = target_pack(global, target)?;
    let tags = pack
        .rules
        .iter()
        .map(|rule| (format!("{}/{}", pack.id, rule.id), rule.tags.clone()))
        .collect();
    let (ruleset, _) = compile_single(pack, origin, builtin_dictionaries()?)?;
    Ok(DocumentRules { ruleset, tags })
}

impl DocumentRules {
    fn run(
        &self,
        project: &Query<'_>,
        document_id: &str,
        generation: u32,
        refs: &[parse::IrExternalRef],
        disclosure: bool,
    ) -> Result<RuleTestResult, RuleAdminError> {
        let deadline = disclosure.then(|| Instant::now() + TRIAL_DURATION);
        let mut session = self.ruleset.begin(
            DocInput {
                document_id: document_id.to_string(),
            },
            Budget {
                deadline,
                max_mentions: if disclosure {
                    REVEAL_MAX_HITS
                } else {
                    u32::MAX
                },
            },
        );
        let mut after = None;
        let mut remaining_blocks = TRIAL_MAX_BLOCKS;
        let mut remaining_bytes = TRIAL_MAX_BYTES;
        loop {
            let page_size = if disclosure { 8 } else { 1_000 };
            let blocks =
                parse::ir_blocks_after(project, document_id, generation, after, page_size)?;
            if blocks.is_empty() {
                break;
            }
            for block in &blocks {
                if disclosure {
                    let len = block.text.len();
                    if remaining_blocks == 0 || len > TRIAL_MAX_BLOCK_BYTES || len > remaining_bytes
                    {
                        return Err(RuleAdminError::TrialOverBudget);
                    }
                    remaining_blocks -= 1;
                    remaining_bytes -= len;
                }
                session
                    .feed(&BlockInput {
                        seq: block.seq,
                        block_id: &block.block_id,
                        parent_seq: block.parent_seq,
                        kind: &block.kind,
                        text: &block.text,
                        locator: &block.locator,
                        hidden: block.hidden,
                        origin: block.origin,
                        confidence: block.confidence,
                    })
                    .map_err(trial_engine_error)?;
                after = Some(block.seq);
            }
        }
        for reference in refs {
            session
                .feed_external_ref(&ExternalRefInput {
                    kind: reference.kind,
                    target: &reference.target,
                    block_seq: reference.block_seq,
                })
                .map_err(trial_engine_error)?;
        }
        let extraction = session.finish().map_err(trial_engine_error)?;
        if disclosure
            && (extraction.truncated
                || extraction.mentions.len() + extraction.tags.len() > REVEAL_MAX_HITS as usize)
        {
            return Err(RuleAdminError::TrialOverBudget);
        }
        Ok(trial_hits(hits_of(&extraction, &self.tags)))
    }
}

/// 不序列化明文来测量大小；上界计入每个字节的 JSON 转义和每条固定结构的开销。
pub(crate) fn check_trial_output(result: &RuleTestResult) -> Result<(), RuleAdminError> {
    const MAX_OUTPUT_BYTES: usize = 4 << 20;
    let max_hits = REVEAL_MAX_HITS as usize;
    if result.hits.len() > max_hits
        || result
            .samples
            .as_ref()
            .is_some_and(|s| s.failed.len() > max_hits)
    {
        return Err(RuleAdminError::TrialOverBudget);
    }
    let bytes = result.hits.iter().fold(0_usize, |total, hit| {
        let text = [
            Some(&hit.rule),
            Some(&hit.raw),
            hit.normalized.as_ref(),
            hit.block_id.as_ref(),
        ]
        .into_iter()
        .flatten()
        .chain(hit.tags.iter())
        .chain(
            hit.attributes
                .iter()
                .flat_map(|attr| [&attr.name, &attr.value]),
        )
        .fold(0_usize, |sum, value| sum.saturating_add(value.len()));
        total
            .saturating_add(256)
            .saturating_add(text.saturating_mul(6))
            .saturating_add(hit.tags.len().saturating_mul(4))
            .saturating_add(hit.attributes.len().saturating_mul(32))
    });
    let bytes = result.samples.as_ref().map_or(bytes, |samples| {
        samples.failed.iter().fold(bytes, |sum, failure| {
            sum.saturating_add(128)
                .saturating_add(failure.rule.len().saturating_mul(6))
        })
    });
    if bytes > MAX_OUTPUT_BYTES {
        return Err(RuleAdminError::TrialOverBudget);
    }
    Ok(())
}

fn trial_engine_error(error: ExtractError) -> RuleAdminError {
    match error {
        ExtractError::Timeout => RuleAdminError::TrialOverBudget,
        ExtractError::Internal => RuleAdminError::InvalidPack,
    }
}

fn trial_hits(mut hits: Vec<RuleHit>) -> RuleTestResult {
    for hit in &mut hits {
        hit.attributes
            .retain(|attribute| !clairmap_rules::engine::support::is_internal(&attribute.name));
    }
    RuleTestResult {
        hits,
        samples: None,
        masked: false,
    }
}

// ---------------------------------------------------------------------------------------------
// 内部工具
// ---------------------------------------------------------------------------------------------

/// 把一份抽取结果转成 `rule test` 的命中：提及按规则、标签按规则。
fn hits_of(extraction: &Extraction, rules: &BTreeMap<String, Vec<String>>) -> Vec<RuleHit> {
    let mut hits: Vec<RuleHit> = extraction
        .mentions
        .iter()
        .map(|mention| RuleHit {
            rule: mention.rule.clone(),
            entity_type: Some(mention.entity_type),
            raw: mention.raw.clone(),
            normalized: mention.normalized.clone(),
            block_id: Some(mention.block_id.clone()),
            span: mention.span,
            confidence: mention.confidence,
            attributes: mention.attributes.clone(),
            tags: rules.get(&mention.rule).cloned().unwrap_or_default(),
        })
        .collect();
    for tag in &extraction.tags {
        hits.push(RuleHit {
            rule: tag.rule.clone(),
            entity_type: None,
            raw: tag.tag.clone(),
            normalized: None,
            block_id: None,
            span: clairmap_contracts::common::Span { start: 0, end: 0 },
            confidence: 0.0,
            attributes: Vec::new(),
            tags: rules.get(&tag.rule).cloned().unwrap_or_default(),
        });
    }
    hits.sort_by(|a, b| {
        a.block_id
            .cmp(&b.block_id)
            .then_with(|| a.span.start.cmp(&b.span.start))
            .then_with(|| a.rule.cmp(&b.rule))
    });
    hits
}

/// `<包>` 或 `<包>/<规则>` → 两段。空、多余的分隔符都是写法错误。
pub(crate) fn split_target(target: &str) -> Result<(String, Option<String>), RuleAdminError> {
    let (pack, rule) = match target.split_once('/') {
        Some((pack, rule)) => {
            if rule.contains('/') {
                return Err(RuleAdminError::InvalidTarget);
            }
            (pack, Some(rule))
        }
        None => (target, None),
    };
    if pack.is_empty() || rule.is_some_and(str::is_empty) {
        return Err(RuleAdminError::InvalidTarget);
    }
    Ok((pack.to_string(), rule.map(str::to_string)))
}

/// 加载目标包：内置包从程序里取，导入包读全局库。返回（包、来源、导入行的元数据）。
fn load_target(
    global: &Db,
    pack_id: &str,
) -> Result<(RulePack, PackSource, Option<ImportedPackRow>), RuleAdminError> {
    let row = global.read(|view| imported_pack(view, pack_id))?;
    let text = builtin_pack(pack_id);
    let (text, row) = match (text, row) {
        (Some(text), _) => {
            let pack =
                parse_pack(text, &LoadLimits::BUILTIN).map_err(|_| RuleAdminError::InvalidPack)?;
            return Ok((pack, PackSource::Builtin, None));
        }
        (None, Some(row)) => (row.source.clone(), row),
        (None, None) => return Err(RuleAdminError::NotFound),
    };
    let pack = parse_pack(&text, &LoadLimits::USER).map_err(|_| RuleAdminError::InvalidPack)?;
    if pack.id != pack_id {
        return Err(RuleAdminError::InvalidPack);
    }
    let signed = signature_state(&pack) == SignatureState::Valid;
    Ok((pack, PackSource::Imported { signed }, Some(row)))
}

/// 同 [`load_target`]，读的是只读事务里的 `Query`。
fn load_target_query(
    view: &Query<'_>,
    pack_id: &str,
) -> Result<(RulePack, PackSource, Option<ImportedPackRow>), RuleAdminError> {
    if let Some(text) = builtin_pack(pack_id) {
        let pack =
            parse_pack(text, &LoadLimits::BUILTIN).map_err(|_| RuleAdminError::InvalidPack)?;
        return Ok((pack, PackSource::Builtin, None));
    }
    let Some(row) = imported_pack(view, pack_id)? else {
        return Err(RuleAdminError::NotFound);
    };
    let pack =
        parse_pack(&row.source, &LoadLimits::USER).map_err(|_| RuleAdminError::InvalidPack)?;
    if pack.id != pack_id {
        return Err(RuleAdminError::InvalidPack);
    }
    let signed = signature_state(&pack) == SignatureState::Valid;
    Ok((pack, PackSource::Imported { signed }, Some(row)))
}

/// 只含目标包（或目标包里的一条规则）的规则集：`rule test` 与样例用。
fn target_ruleset(global: &Query<'_>, target: &str) -> Result<Ruleset, RuleAdminError> {
    let (pack, origin) = target_pack(global, target)?;
    Ok(compile_single(pack, origin, builtin_dictionaries()?).map(|(ruleset, _)| ruleset)?)
}

/// 目标包（`<包>` 或只留 `<包>/<规则>` 里的那一条）。
fn target_pack(global: &Query<'_>, target: &str) -> Result<(RulePack, PackSource), RuleAdminError> {
    let (pack_id, rule_id) = split_target(target)?;
    let (mut pack, origin, _) = load_target_query(global, &pack_id)?;
    if let Some(rule_id) = rule_id {
        if !pack.rules.iter().any(|rule| rule.id == rule_id) {
            return Err(RuleAdminError::NotFound);
        }
        pack.rules.retain(|rule| rule.id == rule_id);
    }
    Ok((pack, origin))
}

/// 用内置词表、注册表与词典编译一个包。`dictionaries` 由调用方按需给（`rule test` 给全部内置词典；
/// 逐包统计告警时只给包引用到的，免得为每个内置词典合成一条规则、把告警算到包头上）。
fn compile_single(
    pack: RulePack,
    origin: PackSource,
    dictionaries: Vec<Dictionary>,
) -> Result<(Ruleset, clairmap_rules::pack::LoadReport), SqlError> {
    compile_packs(vec![(pack, origin)], dictionaries)
}

/// 同 [`compile_single`]，但把全部内置包也放进规则集（`rule check` 要检查包 ID 与规则引用有没有撞上内置包）。
fn compile_with_builtins(
    pack: RulePack,
    origin: PackSource,
    dictionaries: Vec<Dictionary>,
) -> Result<(Ruleset, clairmap_rules::pack::LoadReport), SqlError> {
    let mut packs: Vec<(RulePack, PackSource)> = Vec::new();
    for (_, text) in clairmap_rules::builtin::packs() {
        if let Ok(builtin) = parse_pack(text, &LoadLimits::BUILTIN) {
            packs.push((builtin, PackSource::Builtin));
        }
    }
    packs.push((pack, origin));
    compile_packs(packs, dictionaries)
}

fn compile_packs(
    packs: Vec<(RulePack, PackSource)>,
    dictionaries: Vec<Dictionary>,
) -> Result<(Ruleset, clairmap_rules::pack::LoadReport), SqlError> {
    let vocabulary: Vocabulary = toml::from_str(clairmap_rules::builtin::vocabulary())
        .map_err(|_| SqlError::invalid_input("内置词表无法解析"))?;
    let registry: PlatformRegistry = toml::from_str(clairmap_rules::builtin::registry())
        .map_err(|_| SqlError::invalid_input("内置平台注册表无法解析"))?;
    let disabled = BTreeSet::new();
    Ok(compile_with_level(
        RulesetInput {
            packs,
            disabled: &disabled,
            dictionaries,
            registry: Some(registry),
            vocabulary: &vocabulary,
            limits_user: LoadLimits::USER,
        },
        RelaxLevel::L2,
    ))
}

/// 内置词典（全部）。
fn builtin_dictionaries() -> Result<Vec<Dictionary>, SqlError> {
    clairmap_rules::builtin::dictionaries()
        .iter()
        .map(|(_, text)| {
            toml::from_str(text).map_err(|_| SqlError::invalid_input("内置词典无法解析"))
        })
        .collect()
}

/// 包引用到的内置词典（关键词匹配器的 `dictionary`）。
fn referenced_dictionaries(pack: &RulePack, all: &[Dictionary]) -> Vec<Dictionary> {
    let referenced: BTreeSet<&str> = pack
        .rules
        .iter()
        .filter_map(|rule| match &rule.matcher {
            Matcher::Keywords {
                dictionary: Some(id),
                ..
            } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    all.iter()
        .filter(|dictionary| referenced.contains(dictionary.id.as_str()))
        .cloned()
        .collect()
}

/// 内置包的 TOML 文本（包 ID 即文件名去掉 `.rules.toml`）。
fn builtin_pack(pack_id: &str) -> Option<&'static str> {
    clairmap_rules::builtin::packs()
        .iter()
        .find(|(file, _)| file.strip_suffix(".rules.toml") == Some(pack_id))
        .map(|(_, text)| *text)
}

/// 内置包的包 ID。
fn builtin_ids() -> BTreeSet<&'static str> {
    clairmap_rules::builtin::packs()
        .iter()
        .filter_map(|(file, _)| file.strip_suffix(".rules.toml"))
        .collect()
}

/// 规则的一行（`rule list --rules`）。
fn matcher_kind(matcher: &Matcher) -> MatcherKind {
    match matcher {
        Matcher::Keywords { .. } => MatcherKind::Keywords,
        Matcher::Regex { .. } => MatcherKind::Regex,
        Matcher::KeyValue { .. } => MatcherKind::KeyValue,
        Matcher::Yara { .. } => MatcherKind::Yara,
    }
}

/// 一个包的 `PackRow`。
fn pack_row(
    pack: &RulePack,
    origin: PackOrigin,
    signed: bool,
    enabled: bool,
    overrides: &BTreeMap<String, bool>,
    warnings: usize,
    invalid: bool,
) -> PackRow {
    let rules = u32::try_from(pack.rules.len()).unwrap_or(u32::MAX);
    let enabled_rules = if enabled {
        pack.rules
            .iter()
            .filter(|rule| {
                rule.enabled && overrides.get(&format!("{}/{}", pack.id, rule.id)) != Some(&false)
            })
            .count() as u32
    } else {
        0
    };
    PackRow {
        id: pack.id.clone(),
        name: pack.name.clone(),
        version: pack.version.clone(),
        origin,
        signed,
        enabled,
        rules,
        enabled_rules,
        warnings: u32::try_from(warnings).unwrap_or(u32::MAX),
        invalid,
    }
}

fn issue(code: PackIssueCode) -> PackIssue {
    PackIssue {
        code,
        rule: None,
        field: None,
        line: None,
    }
}

// ---------------------------------------------------------------------------------------------
// 测试辅助（只在测试构建里编译）
// ---------------------------------------------------------------------------------------------

/// 测试用的一条探针提及。
#[cfg(any(test, feature = "test-support"))]
pub(crate) struct ProbeMention<'a> {
    pub(crate) id: &'a str,
    pub(crate) block_id: &'a str,
    pub(crate) span: clairmap_contracts::common::Span,
    pub(crate) entity_type: clairmap_contracts::ontology::EntityType,
    pub(crate) raw: &'a str,
    pub(crate) normalized: &'a str,
}

/// 在给定事务里写一组探针提及：命令层的遮挡与一致性测试要独立于解析与规则引擎造出提及。
/// 表属于抽取模块自己（ARC-005），命令层经这里调用，不直接写 `ext_mention`。
///
/// 一次写齐：`write_mentions` 会把同一文档里这次没有出现的生效提及退役，分两次写会让前一条变成墓碑。
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn probe_mentions(
    tx: &mut crate::infra::db::Tx<'_>,
    document_id: &str,
    mentions: &[ProbeMention<'_>],
) -> Result<(), SqlError> {
    let candidates: Vec<clairmap_rules::engine::CandidateMention> = mentions
        .iter()
        .map(|mention| clairmap_rules::engine::CandidateMention {
            description: None,
            id: mention.id.to_string(),
            block_id: mention.block_id.to_string(),
            span: mention.span,
            parts: Vec::new(),
            entity_type: mention.entity_type,
            raw: mention.raw.to_string(),
            normalized: Some(mention.normalized.to_string()),
            canon_v: Some(clairmap_contracts::ontology::CANON_VERSION),
            rule: "example.a4-e2e/probe".to_string(),
            pack_version: "1.0.0".to_string(),
            confidence: 0.5,
            attributes: Vec::new(),
            example: false,
            partial: false,
            unbound: false,
            parent: None,
        })
        .collect();
    super::store::write_mentions(tx, document_id, &candidates).map(|_| ())
}

/// 测试用：把导入包的原文改成另一段文本（模拟导入之后被改坏或引擎升级后不再接受，doctor 的 RULE_PACK_INVALID）。
#[cfg(test)]
pub(crate) fn set_pack_source_for_test(
    global: &Db,
    pack_id: &str,
    source: &str,
) -> Result<(), RuleAdminError> {
    global.write(OpSpec::new(AuditAction::RuleChange, Via::Cli), |tx| {
        tx.execute(
            "UPDATE ext_rule_pack SET source = ?2 WHERE pack_id = ?1",
            &[
                crate::infra::db::Param::from(pack_id),
                crate::infra::db::Param::from(source),
            ],
        )?;
        Ok(())
    })?;
    Ok(())
}
