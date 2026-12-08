//! `doctor` 的规则包与抽取检查（ADR-0039 D94 第 6 点、D96、D99 第 1 点）：只读打开全局库与当前项目库，不迁移、
//! 不做启动恢复、不写任何事件。
//!
//! - `RULE_PACK_INVALID`：导入的包或词典在当前引擎下加载失败，装配时已跳过（警告；抽取照常进行，坏的包或词典
//!   不拖垮全部；词典的全局层在规则包那一步查，当前项目的项目层在抽取那一步查）；
//! - `RULE_PACK_UNSIGNED`：导入的包没有有效的官方签名（提示；能提醒就不拒绝，D96 第 3 点）；
//! - `EXTRACT_STALE`：有文档按旧规则集指纹抽取（警告；建议 `extract run --stale`）；
//! - `EXTRACT_META_NEWER`：项目库的 `canon_v` 或 `ontology_revision` 比程序新，抽取不可用（错误；其余功能照常）。
//!
//! 主密钥、全局库或项目库读不出来时静默跳过：原因由 [`super::state`] 的检查项报告，这里不重复。

use clairmap_contracts::ontology::{CANON_VERSION, ONTOLOGY_REVISION};
use clairmap_contracts::rule_cmd::PackIssue;
use clairmap_contracts::system::{DoctorFinding, FindingLevel};

use super::codes;
use crate::infra::crypto::keystore::{PROJECT_KEY_FILE, load_master_key_scoped};
use crate::infra::db::{DbKind, ReadOnlyDb, enum_text};
use crate::infra::ids::is_uuid_v7;
use crate::modules::extract::{self, active_ruleset};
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

/// 规则包与抽取检查。`diagnose` 在密钥能读时调用；任何一步读不出来都静默跳过。
pub(super) fn check(locations: &Locations, out: &mut Vec<DoctorFinding>) {
    let key_dir = &locations.key_dir.path;
    let data_dir = &locations.data_dir.path;
    let scope = KeyDirScope::new(locations);
    let Ok((master, _)) = load_master_key_scoped(key_dir, &|entry| scope.is_data_entry(entry))
    else {
        return;
    };
    let global_path = data_dir.join(GLOBAL_DB_FILE);
    if !exists(&global_path) {
        return;
    }
    let Ok(global) = ReadOnlyDb::open(&global_path, &master.global_db_key(), DbKind::Global) else {
        return;
    };
    let Some(skipped_global_dicts) = check_rule_packs(&global, out) else {
        return;
    };
    let Some(project_id) = current_project(&global) else {
        return;
    };
    let dir = project_dir(data_dir, &project_id);
    if !exists(&dir.join(PROJECT_KEY_FILE)) || !exists(&dir.join(PROJECT_DB_FILE)) {
        return;
    }
    let Ok(project) = project::open_project_db_inspect(&master, data_dir, &project_id) else {
        return;
    };
    check_extraction(&global, &project, &skipped_global_dicts, out);
}

/// 规则包与全局词典：装配一次规则集（与抽取用同一个入口，只带全局库），列出被跳过的导入包、没有有效签名的
/// 导入包与加载失败的全局词典。返回加载失败的全局词典的 ID（[`check_extraction`] 报项目词典时据此去重）；
/// 全局库读不出来时为 `None`（往下的抽取检查也做不了）。
fn check_rule_packs(global: &ReadOnlyDb, out: &mut Vec<DoctorFinding>) -> Option<Vec<String>> {
    let Ok(active) = global.read(|view| active_ruleset(view, None)) else {
        return None;
    };
    for (pack_id, issue) in &active.skipped {
        let code = enum_text(&issue.code).unwrap_or_default();
        out.push(finding(
            codes::RULE_PACK_INVALID,
            FindingLevel::Warning,
            format!("导入的规则包 {pack_id} 在当前引擎下加载失败（{code}），装配时已跳过；抽取照常进行"),
            "运行 clairmap rule check <文件> 查看问题后修正并重新导入；不需要这个包时运行 clairmap rule list 确认它已被停用",
        ));
    }
    // 导入的词典加载失败时同样整条跳过（s8-b2，D97 第 2 点）；这里只有全局层的，项目层的在 `check_extraction`。
    for (dict_id, issue) in &active.skipped_dictionaries {
        out.push(skipped_dict_finding(dict_id, issue));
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
    Some(
        active
            .skipped_dictionaries
            .iter()
            .map(|(dict_id, _)| dict_id.clone())
            .collect(),
    )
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

/// 抽取：项目词典里加载失败被跳过的、按旧规则集指纹抽取的文档数，以及库里的 canon_v / ontology_revision 是否比程序新。
/// `skipped_global_dicts` 是 [`check_rule_packs`] 已经报过的全局词典，这里只报项目层的。
fn check_extraction(
    global: &ReadOnlyDb,
    project: &ReadOnlyDb,
    skipped_global_dicts: &[String],
    out: &mut Vec<DoctorFinding>,
) {
    // 规则包那一步只装配了全局库：带上当前项目再装配一次，项目词典加载失败而被跳过的才有人报
    // （否则抽取时悄悄跳过，`extract status` 里也看不出来）。装配失败时静默跳过（原因由下面的状态检查报告）。
    if let Ok(active) = project.read(|project_query| {
        match global.read(|global_query| active_ruleset(global_query, Some(project_query))) {
            Ok(active) => Ok(active),
            // 全局库读不出来：静默跳过（原因由状态检查报告）。
            Err(_) => Err(crate::infra::db::SqlError::invalid_input("全局库读取失败")),
        }
    }) {
        for (dict_id, issue) in &active.skipped_dictionaries {
            if !skipped_global_dicts.contains(dict_id) {
                out.push(skipped_dict_finding(dict_id, issue));
            }
        }
    }
    let status = global
        .read(|global_query| {
            match project.read(|project_query| extract::status(project_query, global_query)) {
                Ok(result) => Ok(result),
                // 项目库读不出来：静默跳过（原因由状态检查报告）。
                Err(_) => Err(crate::infra::db::SqlError::invalid_input("项目库读取失败")),
            }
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
    if status.documents_stale > 0 {
        out.push(finding(
            codes::EXTRACT_STALE,
            FindingLevel::Warning,
            format!(
                "有 {} 份文档按旧规则集指纹抽取：规则包或词典变化后，它们的结果可能已经过时",
                status.documents_stale
            ),
            "运行 clairmap extract run --stale 重抽取这些文档",
        ));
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
