//! 词典命令：`dict list/import/remove`（ADR-0039 D97、D99）。
//!
//! - 只读命令：`dict list`（内置、全局与项目两层；同一 ID 只列生效的那一版）；
//! - 写命令：`dict import <文件> [--to-project]`、`dict remove <词典 ID> [--from-project]`，在同一个事务里写词典
//!   （或打墓碑）并记 `rule_change` 审计；全局层写全局库，项目层写项目库；
//! - 错误信息只带词典 ID、问题代码与位置（字段、行号），**不带词典原文与词条**（LOG-004、SEC-006）；
//!   词典文件只在内存里。
//!
//! 词典与注册表只产出匹配键与合并建议，不进提及 ID 与规范值（D97 第 4 点）；导入或删除后规则集指纹变化，
//! `extract status` 会提示有文档按旧指纹抽取。

use std::path::Path;

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::rule_cmd::{
    DictImportParams, DictImportResult, DictList, DictListParams, DictRemoveParams,
    DictRemoveResult, PackIssue,
};
use serde_json::{Value, json};

use super::extract::store_failure;
use super::ingest::{read_session, write_session};
use super::{
    ArgSpec, CommandError, CommandSpec, Effect, Example, Group, PROJECT_ARG, Reply, Scope,
};
use crate::Engine;
use crate::modules::extract::{self, DictAdminError};

/// 命令组。
pub(super) const GROUPS: &[Group] = &[Group {
    name: "dict",
    summary: "词典：列出、导入与删除词典（全局与项目两级；只产出匹配键，不进提及 ID）",
}];

/// 词典文件的大小上限（与规则 crate 的 `DictLimits::USER` 一致，D96 第 4 点的词典部分）。
const DICT_MAX_BYTES: u64 = 8 << 20;

const DICT_LIST_ARGS: &[ArgSpec] = &[PROJECT_ARG];

const DICT_IMPORT_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("path", "文件", "词典文件（*.dict.toml，至多 8 MiB）").required(),
    PROJECT_ARG,
    ArgSpec::flag("to_project", "导入到项目层（项目库）；缺省导入到全局层"),
];

const DICT_REMOVE_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("id", "词典 ID", "词典 ID").required(),
    PROJECT_ARG,
    ArgSpec::flag("from_project", "从项目层删除；缺省从全局层删除"),
];

/// 词典命令的定义，顺序即完整帮助中的顺序。
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "dict.list",
            "列出词典（内置、全局与项目两层；同一 ID 只列生效的那一版）",
            |engine, params: DictListParams| dict_list(engine, &params).map(Reply::ok),
        )
        .args(DICT_LIST_ARGS)
        .examples(&[
            Example {
                note: "列出全部生效的词典",
                command: "clairmap dict list",
            },
            Example {
                note: "以 JSON 输出",
                command: "clairmap dict list --json",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state(),
        CommandSpec::engine(
            "dict.import",
            "导入一个词典（同 ID 覆盖；--to-project 导入到项目层）；记 rule_change 审计",
            |engine, params: DictImportParams| dict_import(engine, &params).map(Reply::ok),
        )
        .args(DICT_IMPORT_ARGS)
        .examples(&[
            Example {
                note: "导入一个全局词典",
                command: "clairmap dict import systems.dict.toml",
            },
            Example {
                note: "导入到当前项目的项目层",
                command: "clairmap dict import customer-words.dict.toml --to-project",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::RuleChange])
        .needs_state()
        .sample(sample_import),
        CommandSpec::engine(
            "dict.remove",
            "删除一个词典（打墓碑；--from-project 从项目层删除）；记 rule_change 审计",
            |engine, params: DictRemoveParams| dict_remove(engine, &params).map(Reply::ok),
        )
        .args(DICT_REMOVE_ARGS)
        .examples(&[
            Example {
                note: "删除一个全局词典",
                command: "clairmap dict remove example.systems",
            },
            Example {
                note: "删除当前项目里的项目词典",
                command: "clairmap dict remove example.customer-words --from-project",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::RuleChange])
        .needs_state()
        .sample(|_, _| json!({ "id": "example.command-sample-dict" })),
    ]
}

fn dict_list(engine: &Engine, params: &DictListParams) -> Result<DictList, CommandError> {
    let (runtime, session) = read_session(engine, params.project.as_deref())?;
    // 项目库与全局库各开一次只读快照：里层的结果原样带出，最外层只要求 `SqlError`。
    let nested = session.db.read(|project| {
        Ok(runtime
            .global
            .read(|global| extract::dict_list(global, Some(project))))
    });
    match nested {
        Ok(Ok(list)) => Ok(list),
        Ok(Err(error)) | Err(error) => Err(store_failure(error)),
    }
}

fn dict_import(
    engine: &Engine,
    params: &DictImportParams,
) -> Result<DictImportResult, CommandError> {
    let text = read_dict_file(&params.path)?;
    if params.to_project {
        // 项目层写项目库：取写会话（归档项目被拒绝）。
        let (runtime, session) =
            write_session(engine, params.project.as_deref(), AuditAction::RuleChange)?;
        extract::import_dict(&session.db, runtime.via, &text, true).map_err(admin_failure)
    } else {
        let (runtime, _session) = read_session(engine, params.project.as_deref())?;
        extract::import_dict(&runtime.global, runtime.via, &text, false).map_err(admin_failure)
    }
}

fn dict_remove(
    engine: &Engine,
    params: &DictRemoveParams,
) -> Result<DictRemoveResult, CommandError> {
    // 与导入同一条形态规则（反向域名）：不合规的 ID 在这里就是用法错误，不进写事务、不写审计。
    let id = params.id.trim();
    if id.is_empty() {
        return Err(CommandError::usage("词典 ID 不能为空"));
    }
    if !clairmap_rules::pack::is_pack_id(id) {
        return Err(CommandError::usage("词典 ID 不是反向域名的形态"));
    }
    let id = id.to_string();
    if params.from_project {
        let (runtime, session) =
            write_session(engine, params.project.as_deref(), AuditAction::RuleChange)?;
        extract::remove_dict(&session.db, runtime.via, &id, true).map_err(admin_failure)
    } else {
        let (runtime, _session) = read_session(engine, params.project.as_deref())?;
        extract::remove_dict(&runtime.global, runtime.via, &id, false).map_err(admin_failure)
    }
}

/// 读一个词典文件：至多 8 MiB，必须是 UTF-8。错误只说明是哪一类，不含文件内容。
fn read_dict_file(path: &str) -> Result<String, CommandError> {
    let path = Path::new(path);
    if let Ok(metadata) = std::fs::metadata(path)
        && metadata.len() > DICT_MAX_BYTES
    {
        return Err(CommandError::usage("词典文件超过 8 MiB 的上限"));
    }
    let bytes = std::fs::read(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => CommandError::new(ErrorCode::NotFound, "找不到词典文件"),
        std::io::ErrorKind::PermissionDenied => {
            CommandError::new(ErrorCode::Usage, "没有权限读取词典文件")
        }
        _ => CommandError::new(ErrorCode::Internal, "读取词典文件失败")
            .with_hint("确认文件存在、可读，且不是目录"),
    })?;
    if bytes.len() as u64 > DICT_MAX_BYTES {
        return Err(CommandError::usage("词典文件超过 8 MiB 的上限"));
    }
    String::from_utf8(bytes).map_err(|_| CommandError::usage("词典文件不是 UTF-8 文本"))
}

/// 词典管理错误 → 命令错误。只有固定的中文说明与问题代码、位置，不回显词典原文。
pub(super) fn admin_failure(error: DictAdminError) -> CommandError {
    match error {
        DictAdminError::InvalidDict(issues) => {
            let count = issues.len();
            let mut hint = String::from("问题（代码，词典或规则，字段，行号）：");
            for issue in issues.iter().take(5) {
                hint.push_str(&format!(" {}；", issue_text(issue)));
            }
            if count > 5 {
                hint.push_str(&format!(" 另有 {} 个", count - 5));
            }
            hint.push_str("。修正后重新导入；拼写类的告警不阻止导入");
            CommandError::new(
                ErrorCode::CheckFailed,
                format!("词典加载失败，发现 {count} 个错误"),
            )
            .with_hint(hint)
        }
        DictAdminError::ReservedNamespace => CommandError::new(
            ErrorCode::Denied,
            "词典 ID 的 clairmap. 前缀是官方保留的：没有有效的官方签名，拒绝导入",
        )
        .with_hint("改用其他反向域名形式的词典 ID（如 example.custom），或取得官方的签名"),
        DictAdminError::Store(error) => store_failure(error),
    }
}

/// 问题的一行：代码、词典或规则、字段、行号（都是枚举与位置，不带内容）。
fn issue_text(issue: &PackIssue) -> String {
    use crate::text::safe_display;

    let mut text = serde_json::to_value(issue.code)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| "?".to_string());
    if let Some(rule) = &issue.rule {
        text.push_str(&format!("，{}", safe_display(rule)));
    }
    if let Some(field) = &issue.field {
        text.push_str(&format!("，字段 {}", safe_display(field)));
    }
    if let Some(line) = issue.line {
        text.push_str(&format!("，第 {line} 行"));
    }
    text
}

/// 一致性测试用的示例词典：一个关键词词典，产出 `business_system`。
const SAMPLE_DICT: &str = r#"
format_version = 1
id = "example.command-sample-dict"
name = "示例词典"
version = "1.0.0"
kind = "keywords"
produces = "business_system"
case_insensitive = true
whole_word = true

[[entries]]
key = "ZTA4DICT-SAMPLE-01"
"#;

/// 在临时目录里写一份示例词典，返回路径。
fn sample_dict_file(scratch: &Path) -> String {
    let path = scratch.join("example.command-sample-dict.dict.toml");
    let _ = std::fs::write(&path, SAMPLE_DICT);
    path.display().to_string()
}

fn sample_import(_engine: &Engine, scratch: &Path) -> Value {
    json!({ "path": sample_dict_file(scratch) })
}
