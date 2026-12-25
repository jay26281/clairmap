//! `doctor` 的规则包与抽取检查（ADR-0039 D94 第 6 点、D96、D99 第 1 点）：只读打开全局库与当前项目库，不迁移、
//! 不做启动恢复、不写任何事件。
//!
//! - `RULE_PACK_INVALID`：导入的包或词典在当前引擎下加载失败，装配时已跳过（警告；抽取照常进行，坏的包或词典
//!   不拖垮全部；有当前项目时连项目层一起装配，全局与项目层的词典一并报）；
//! - `RULE_PACK_UNSIGNED`：导入的包没有有效的官方签名（提示；能提醒就不拒绝，D96 第 3 点）；
//! - `EXTRACT_STALE`：有文档按旧规则集指纹抽取（警告；建议 `extract run --stale`）；
//! - `EXTRACT_META_NEWER`：项目库的 `canon_v` 或 `ontology_revision` 比程序新，抽取不可用（错误；其余功能照常）；
//! - `MODEL_DICTIONARY_UNKNOWN_SOURCES`：当前项目还有来源未知的旧词条，只给条数和撤销办法（提示）；
//! - `YARA_ENGINE_UNAVAILABLE`：生效的规则集里有 YARA 规则，但 `yara` 种类的 worker 在沙箱里起不来（警告；文档不做 YARA
//!   分类，抽取照常；ADR-0039 D92）。没有启用的 YARA 规则时不报。
//!
//! 主密钥、全局库或项目库读不出来时静默跳过：原因由 [`super::state`] 的检查项报告，这里不重复。

use std::path::Path;

use clairmap_contracts::config::SandboxConfig;
use clairmap_contracts::ontology::{CANON_VERSION, ONTOLOGY_REVISION};
use clairmap_contracts::rule_cmd::PackIssue;
use clairmap_contracts::system::{DoctorFinding, FindingLevel};

use super::codes;
use crate::infra::crypto::keystore::{PROJECT_KEY_FILE, load_master_key_scoped};
use crate::infra::db::{DbError, DbKind, ReadOnlyDb, enum_text};
use crate::infra::ids::is_uuid_v7;
use crate::infra::sandbox::{ProductPaths, TrialError};
use crate::modules::extract::{self, ActiveRuleset, active_ruleset};
use crate::modules::project::{self, PROJECT_DB_FILE, ProjectState, RegistryEntry, project_dir};
use crate::paths::Locations;
use crate::runtime::{GLOBAL_DB_FILE, KeyDirScope, exists};

fn finding(code: &str, level: FindingLevel, message: String, fix: &str) -> DoctorFinding {
    DoctorFinding {
        code: code.to_string(),
        level,
        message,
        fix: Some(fix.to_string()),
        path: None,
    }
}

/// 规则包与抽取检查。`diagnose` 在密钥能读时调用；任何一步读不出来都静默跳过。返回生效的规则集里有没有 YARA 规则
/// （`diagnose` 据此决定要不要试启动 `yara` 种类的 worker，见 [`check_yara`]）。
pub(super) fn check(locations: &Locations, out: &mut Vec<DoctorFinding>) -> bool {
    let key_dir = &locations.key_dir.path;
    let data_dir = &locations.data_dir.path;
    let scope = KeyDirScope::new(locations);
    let Ok((master, _)) = load_master_key_scoped(key_dir, &|entry| scope.is_data_entry(entry))
    else {
        return false;
    };
    let global_path = data_dir.join(GLOBAL_DB_FILE);
    if !exists(&global_path) {
        return false;
    }
    let Ok(global) = ReadOnlyDb::open(&global_path, &master.global_db_key(), DbKind::Global) else {
        return false;
    };
    let project = current_project(&global).and_then(|project_id| {
        let dir = project_dir(data_dir, &project_id);
        if !exists(&dir.join(PROJECT_KEY_FILE)) || !exists(&dir.join(PROJECT_DB_FILE)) {
            return None;
        }
        let db = project::open_project_db_inspect(&master, data_dir, &project_id).ok()?;
        Some((project_id, db))
    });
    if let Some((id, project)) = &project
        && let Ok(Some(notice)) =
            project.read(|view| extract::model_dictionary_unknown_sources(view, id))
    {
        out.push(finding(
            codes::MODEL_DICTIONARY_UNKNOWN_SOURCES,
            FindingLevel::Info,
            notice.message,
            &notice.fix,
        ));
    }
    if let Some((id, project)) = &project
        && let Ok(Some(notice)) =
            project.read(|view| extract::model_dictionary_upgrade_notice(view, id))
    {
        out.push(finding(
            codes::MODEL_DICTIONARY_UPGRADE_STOPPED,
            FindingLevel::Info,
            notice.message,
            &notice.fix,
        ));
    }
    // 装配一次规则集（与抽取用同一个入口：有当前项目时连项目库一起，词典与项目层的启停才看得全）。带项目装配不出
    // （项目库读失败，或装配返回错误）时退回只按全局库装配：导入包的检查照常给出，只是看不到项目层的内容；
    // 项目库的问题由别的检查报。
    let active: Option<ActiveRuleset> = match &project {
        Some((_, project)) => {
            let with_project = project.read(|project_query| {
                Ok(global.read(|global_query| active_ruleset(global_query, Some(project_query))))
            });
            match with_project {
                Ok(Ok(active)) => Some(active),
                Ok(Err(_)) | Err(_) => global.read(|view| active_ruleset(view, None)).ok(),
            }
        }
        None => global.read(|view| active_ruleset(view, None)).ok(),
    };
    let Some(active) = active else {
        return false;
    };
    let has_yara = !active.ruleset.yara_rules().is_empty();
    check_rule_packs(&active, out);
    if let Some((_, project)) = &project {
        check_extraction(&global, project, out);
    }
    has_yara
}

/// 规则包与词典：列出被跳过的导入包与导入词典、没有有效签名的导入包。
fn check_rule_packs(active: &ActiveRuleset, out: &mut Vec<DoctorFinding>) {
    for (pack_id, issue) in &active.skipped {
        let code = enum_text(&issue.code).unwrap_or_default();
        out.push(finding(
            codes::RULE_PACK_INVALID,
            FindingLevel::Warning,
            format!("导入的规则包 {pack_id} 在当前引擎下加载失败（{code}），装配时已跳过；抽取照常进行"),
            "运行 clairmap rule check <文件> 查看问题后修正并重新导入；不需要这个包时运行 clairmap rule list 确认它已被停用",
        ));
    }
    // 导入的词典加载失败时同样整条跳过（s8-b2，D97 第 2 点）。有当前项目时规则集连项目库一起装配，全局层与项目层
    // 被跳过的词典都在这里；同一 ID 在两层都坏时只报一次。
    let mut reported: Vec<&str> = Vec::new();
    for (dict_id, issue) in &active.skipped_dictionaries {
        if !reported.contains(&dict_id.as_str()) {
            reported.push(dict_id);
            out.push(skipped_dict_finding(dict_id, issue));
        }
    }
    for pack in active
        .composition
        .packs
        .iter()
        .filter(|pack| !pack.builtin && !pack.signed)
    {
        out.push(finding(
            codes::RULE_PACK_UNSIGNED,
            FindingLevel::Info,
            format!(
                "导入的规则包 {} 没有有效的官方签名（只提示，不影响使用）",
                pack.id
            ),
            "签名只说明来源；确认包的来源可靠后不需要处理",
        ));
    }
}

/// 一个加载失败、装配时被跳过的导入词典（全局或项目层）：沿用规则包的代号，文字说明是词典。
fn skipped_dict_finding(dict_id: &str, issue: &PackIssue) -> DoctorFinding {
    let code = enum_text(&issue.code).unwrap_or_default();
    finding(
        codes::RULE_PACK_INVALID,
        FindingLevel::Warning,
        format!("导入的词典 {dict_id} 在当前引擎下加载失败（{code}），装配时已跳过；抽取照常进行"),
        "运行 clairmap dict list 查看词典；修正后用 clairmap dict import 重新导入，不需要时用 clairmap dict remove 删除",
    )
}

/// 抽取：按旧规则集指纹抽取的文档数，以及库里的 canon_v / ontology_revision 是否比程序新。
fn check_extraction(global: &ReadOnlyDb, project: &ReadOnlyDb, out: &mut Vec<DoctorFinding>) {
    let broken = project
        .read(extract::check_model_dictionary)
        .is_err_and(|error| {
            matches!(&error, DbError::Sql(error)
                if error.message() == Some(extract::MODEL_DICTIONARY_BROKEN))
        });
    if broken {
        out.push(finding(
            codes::RULE_PACK_INVALID,
            FindingLevel::Warning,
            "模型词表读不出来：可能已损坏，或由更新的程序写入。手动抽取不会开始，已有的结果保留"
                .to_string(),
            "由更新的程序写入时先升级；确认损坏时运行 clairmap llm dictionary-revoke 整层撤销，再重新收集。撤销后重抽会去掉词表认出的结果",
        ));
    }
    let status = global
        .read(|global_query| {
            let read = project.read(|project_query| {
                if broken {
                    // 词表读不出来时过期份数没有意义，只核对库的版本。
                    let options = extract::RulesetOptions::default();
                    extract::status_configured(project_query, global_query, options, false)
                } else {
                    extract::status(project_query, global_query)
                }
            });
            // 项目库读不出来：静默跳过（原因由状态检查报告）。
            read.map_err(|_| crate::infra::db::SqlError::invalid_input("项目库读取失败"))
        })
        .ok();
    let Some(status) = status else {
        return;
    };
    if status.db_canon_v.is_some_and(|value| value > CANON_VERSION)
        || status
            .db_ontology_revision
            .is_some_and(|value| value > ONTOLOGY_REVISION)
    {
        out.push(finding(
            codes::EXTRACT_META_NEWER,
            FindingLevel::Error,
            "项目库由更新的程序写入：库里的规范值版本或本体修订号比本程序新，抽取拒绝运行（其余功能照常）"
                .to_string(),
            "升级 clairmap 到支持它的版本后再抽取；不要用旧版本继续写入",
        ));
        return;
    }
    if status.documents_stale > 0 && !broken {
        let message = match status.stale_reasons {
            Some(reasons) if reasons.missing_model_terms > 0 => format!(
                "有 {} 份文档可以重抽：{} 份的规则或词表在抽取之后变过，{} 份没用上模型词表",
                status.documents_stale, reasons.rules_changed, reasons.missing_model_terms
            ),
            _ => format!(
                "有 {} 份文档按旧规则集指纹抽取：规则包或词典变化后，它们的结果可能已经过时",
                status.documents_stale
            ),
        };
        let hold = status
            .outdated_judgements
            .map_or(0, |outdated| outdated.hold_extract);
        let fix = if hold == 0 {
            "运行 clairmap extract run --stale 重抽取这些文档".to_string()
        } else {
            format!(
                "其中 {hold} 份先别重抽：它们带着旧版模型判断，现在没法重判，重抽后靠它列出的提及会没有。运行 clairmap extract status --outdated-judgements 查看是哪几份"
            )
        };
        out.push(finding(
            codes::EXTRACT_STALE,
            FindingLevel::Warning,
            message,
            &fix,
        ));
    }
}

/// YARA 分类的检查（ADR-0039 D92）：生效的规则集里有 YARA 规则时（`diagnose` 已判定），试启动一个 `yara` 种类的 worker
/// 到 `hello` 为止。沙箱的 `selfcheck` 试启动已经失败时不再试（原因由 `SANDBOX_*` 报了，免得同一个原因报两遍）；
/// 取不到程序目录时同样不试（`SANDBOX_WORKER_MISSING` 已报）。只读。
pub(super) fn check_yara(
    data_dir: &Path,
    key_dir: &Path,
    config: &SandboxConfig,
    sandbox_trial_ok: bool,
    out: &mut Vec<DoctorFinding>,
) {
    if !sandbox_trial_ok {
        return;
    }
    let Ok(dirs) = crate::infra::sandbox::install_dirs() else {
        return;
    };
    let paths: ProductPaths<'_> = dirs.paths(data_dir, key_dir);
    if let Some(found) = yara_finding(crate::infra::sandbox::trial_yara_kind(&paths, config)) {
        out.push(found);
    }
}

/// `yara` 种类的试启动结果 → 发现项：起不来是警告（文档不做 YARA 分类，抽取照常）；平台不支持或找不到 worker
/// 不在这里报（前者沙箱一节已说明，后者 `SANDBOX_WORKER_MISSING` 已报）。
fn yara_finding(trial: Result<(), TrialError>) -> Option<DoctorFinding> {
    match trial {
        Ok(()) => None,
        Err(TrialError::Unsupported | TrialError::WorkerMissing) => None,
        Err(_) => Some(finding(
            codes::YARA_ENGINE_UNAVAILABLE,
            FindingLevel::Warning,
            "启用的规则集里有 YARA 规则，但做 YARA 分类的 worker 种类（yara）在沙箱里没有正常启动：文档不会被分类，抽取照常进行"
                .to_string(),
            "重新安装或解压完整的产品包；仍然失败时把本次 doctor 的输出（--json）附在问题报告里",
        )),
    }
}

/// 当前项目（与 [`super::state`] 的规则一致，那一个是私有的）：`project use` 的上下文仍可用时是它，否则默认项目。
fn current_project(global: &ReadOnlyDb) -> Option<String> {
    let entries = global.read(project::registry_entries).ok().flatten()?;
    let usable = |entry: &&RegistryEntry| {
        matches!(entry.state, ProjectState::Active | ProjectState::Archived)
            && is_uuid_v7(&entry.id)
    };
    let context = global.read(project::context_project).ok().flatten();
    context
        .and_then(|id| entries.iter().filter(usable).find(|entry| entry.id == id))
        .or_else(|| entries.iter().filter(usable).find(|entry| entry.is_default))
        .map(|entry| entry.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `yara` 种类试启动的四种结果：成功、平台不支持、找不到 worker 都不报；其余失败报 `YARA_ENGINE_UNAVAILABLE`（警告）。
    // REQ: EXT-003
    #[test]
    fn ext_003_yara_kind_trial_failure_is_reported_once() {
        assert!(yara_finding(Ok(())).is_none());
        assert!(yara_finding(Err(TrialError::Unsupported)).is_none());
        assert!(yara_finding(Err(TrialError::WorkerMissing)).is_none());
        let found = yara_finding(Err(TrialError::WorkerFailed {
            self_check_code: None,
        }))
        .expect("报发现项");
        assert_eq!(found.code, codes::YARA_ENGINE_UNAVAILABLE);
        assert_eq!(found.level, FindingLevel::Warning);
    }
}
