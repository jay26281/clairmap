//! 命令结果的文本呈现（PLT-009：不带 `--json` 时面向人阅读；`--json` 时直接输出信封，不经过这里）。
//!
//! 每个由核心引擎执行的命令在 [`RENDERERS`] 登记一个渲染函数；没有登记的命令回退为缩进的 JSON，
//! 测试保证注册表里的命令都已登记。渲染函数只做排版，不增删信息；输出里没有密钥内容。
//!
//! **来自资料的文本**（路径、文件名、来源、URL、导入根）是不可信文本：一律经 `clairmap_core::text::safe_display` 转义后才进终端，
//! 控制字符、双向控制字符与零宽字符显示成 `\x1B`、`\u{202E}` 这样的可见转义，不会移动光标、改写终端标题或把后面的文字倒过来
//! （LOG-004、ADR-0032）。`--json` 不经过这里，保持原值，由消费方自负转义。
//!
//! `doc show` 的解析摘要、处理链与内容页，以及 `doc list` 的解析状态列（PRV-001、PRV-002、LOG-005；ADR-0035 D55）在
//! 子模块 [`doc`]（`render_doc.rs`）里。

use clairmap_contracts::cli::VersionInfo;
use clairmap_contracts::config_cmd::{
    ConfigChangeResult, ConfigEntry, ConfigList, ConfigSource, ConfigValueType,
    ProjectConfigChangeResult,
};
use clairmap_contracts::ingest::{
    BatchCounts, BatchInfo, BatchList, DocumentDetail, DocumentList, DocumentLocation,
    DocumentProvenance, DuplicateInfo, ImportItem, ImportReport, ProvenanceEntry, codes,
};
use clairmap_contracts::log_cmd::{
    BreakReason as LogBreakReason, ChainIssue, ChainStatus, LogQueryResult, LogRange,
    LogVerifyReport,
};
use clairmap_contracts::note::NoteAddResult;
use clairmap_contracts::parse_cmd::{ParseCacheCleared, ParseStatus, ParseSummary};
use clairmap_contracts::password_cmd::{PasswordAddResult, PasswordList, PasswordRemoveResult};
use clairmap_contracts::project::{
    DestroyedProject, ProjectDetail, ProjectList, ProjectSetResult, ProjectSource,
    ProjectStateResult, ProjectStatus, ProjectSummary, ProjectUseResult,
};
use clairmap_contracts::system::{
    ClientInfo, DoctorFinding, DoctorReport, FileInfo, FindingLevel, InitReport, InitStatus,
    InitStep, KeyPathInfo, LocationInfo, PathSource, ProductLocation,
};
use clairmap_contracts::system::{
    KeyExportResult, KeyImportAudit, KeyImportResult, KeyImportStatus,
};
use clairmap_core::text::{safe_display, safe_display_raw_b64};
use clairmap_core::{ProgressEvent, ProgressPhase};
use serde_json::Value;

#[path = "render_doc.rs"]
mod doc;

#[path = "render_llm.rs"]
mod llm;

/// 渲染函数：数据不符合预期结构时返回 `None`，由调用方回退为 JSON。
type Renderer = fn(&Value) -> Option<String>;

/// 命令名 → 渲染函数。
pub(crate) const RENDERERS: &[(&str, Renderer)] = &[
    ("init", |data| {
        serde_json::from_value(data.clone())
            .map(|report: InitReport| init(&report))
            .ok()
    }),
    ("client.info", |data| {
        serde_json::from_value(data.clone())
            .map(|info: ClientInfo| client_info(&info))
            .ok()
    }),
    ("version", |data| {
        serde_json::from_value(data.clone())
            .map(|info: VersionInfo| version(&info, true))
            .ok()
    }),
    ("project.create", |data| {
        serde_json::from_value(data.clone())
            .map(|value: ProjectDetail| project_detail(&value))
            .ok()
    }),
    ("project.list", |data| {
        serde_json::from_value(data.clone())
            .map(|value: ProjectList| project_list(&value))
            .ok()
    }),
    ("project.show", |data| {
        serde_json::from_value(data.clone())
            .map(|value: ProjectDetail| project_detail(&value))
            .ok()
    }),
    ("project.use", |data| {
        serde_json::from_value(data.clone())
            .map(|value: ProjectUseResult| project_use(&value))
            .ok()
    }),
    ("project.set", |data| {
        serde_json::from_value(data.clone())
            .map(|value: ProjectSetResult| project_set(&value))
            .ok()
    }),
    ("project.archive", |data| {
        serde_json::from_value(data.clone())
            .map(|value: ProjectStateResult| project_state(&value))
            .ok()
    }),
    ("project.unarchive", |data| {
        serde_json::from_value(data.clone())
            .map(|value: ProjectStateResult| project_state(&value))
            .ok()
    }),
    ("project.delete", |data| {
        serde_json::from_value(data.clone())
            .map(|value: DestroyedProject| project_delete(&value))
            .ok()
    }),
    ("project.config-set", |data| {
        serde_json::from_value(data.clone())
            .map(|value: ProjectConfigChangeResult| project_config_change(&value))
            .ok()
    }),
    ("project.config-unset", |data| {
        serde_json::from_value(data.clone())
            .map(|value: ProjectConfigChangeResult| project_config_change(&value))
            .ok()
    }),
    ("import", |data| {
        serde_json::from_value(data.clone())
            .map(|report: ImportReport| import_report(&report))
            .ok()
    }),
    ("batch.list", |data| {
        serde_json::from_value(data.clone())
            .map(|list: BatchList| batch_list(&list))
            .ok()
    }),
    ("batch.show", |data| {
        serde_json::from_value(data.clone())
            .map(|report: ImportReport| import_report(&report))
            .ok()
    }),
    ("doc.list", |data| {
        serde_json::from_value(data.clone())
            .map(|list: DocumentList| doc_list(&list, false))
            .ok()
    }),
    ("doc.show", |data| {
        serde_json::from_value(data.clone())
            .map(|detail: DocumentDetail| doc_show(&detail, false))
            .ok()
    }),
    ("doc.provenance", |data| {
        serde_json::from_value(data.clone())
            .map(|value: DocumentProvenance| doc_provenance(&value))
            .ok()
    }),
    ("note.add", |data| {
        serde_json::from_value(data.clone())
            .map(|result: NoteAddResult| note_add(&result))
            .ok()
    }),
    ("parse.run", |data| {
        serde_json::from_value(data.clone())
            .map(|summary: ParseSummary| parse_summary(&summary))
            .ok()
    }),
    ("parse.status", |data| {
        serde_json::from_value(data.clone())
            .map(|status: ParseStatus| parse_status(&status))
            .ok()
    }),
    ("parse.clear-cache", |data| {
        serde_json::from_value(data.clone())
            .map(|result: ParseCacheCleared| parse_clear_cache(&result))
            .ok()
    }),
    ("password.add", |data| {
        serde_json::from_value(data.clone())
            .map(|result: PasswordAddResult| password_add(&result))
            .ok()
    }),
    ("password.list", |data| {
        serde_json::from_value(data.clone())
            .map(|list: PasswordList| password_list(&list))
            .ok()
    }),
    ("password.remove", |data| {
        serde_json::from_value(data.clone())
            .map(|result: PasswordRemoveResult| password_remove(&result))
            .ok()
    }),
    ("doc.reparse", |data| {
        serde_json::from_value(data.clone())
            .map(|summary: ParseSummary| parse_summary(&summary))
            .ok()
    }),
    ("config.get", |data| {
        serde_json::from_value(data.clone())
            .map(|value: ConfigEntry| config_entry(&value))
            .ok()
    }),
    ("config.set", |data| {
        serde_json::from_value(data.clone())
            .map(|value: ConfigChangeResult| config_change(&value))
            .ok()
    }),
    ("config.unset", |data| {
        serde_json::from_value(data.clone())
            .map(|value: ConfigChangeResult| config_change(&value))
            .ok()
    }),
    ("config.list", |data| {
        serde_json::from_value(data.clone())
            .map(|value: ConfigList| config_list(&value))
            .ok()
    }),
    ("doctor", |data| {
        serde_json::from_value(data.clone())
            .map(|report: DoctorReport| doctor(&report))
            .ok()
    }),
    ("key.path", |data| {
        serde_json::from_value(data.clone())
            .map(|info: KeyPathInfo| key_path(&info))
            .ok()
    }),
    ("key.export", |data| {
        serde_json::from_value(data.clone())
            .map(|result: KeyExportResult| key_export(&result))
            .ok()
    }),
    ("key.import", |data| {
        serde_json::from_value(data.clone())
            .map(|result: KeyImportResult| key_import(&result))
            .ok()
    }),
    ("log.query", |data| {
        serde_json::from_value(data.clone())
            .map(|result: LogQueryResult| log_query(&result))
            .ok()
    }),
    ("log.verify", |data| {
        serde_json::from_value(data.clone())
            .map(|report: LogVerifyReport| log_verify(&report))
            .ok()
    }),
    ("llm.config-add", |data| {
        serde_json::from_value(data.clone())
            .map(|value: clairmap_contracts::llm_cmd::LlmConfigAddResult| llm::config_add(&value))
            .ok()
    }),
    ("llm.config-list", |data| {
        serde_json::from_value(data.clone())
            .map(|value: clairmap_contracts::llm_cmd::LlmConfigList| llm::config_list(&value))
            .ok()
    }),
    ("llm.config-show", |data| {
        serde_json::from_value(data.clone())
            .map(|value: clairmap_contracts::llm_cmd::LlmConfigDetail| llm::config_detail(&value))
            .ok()
    }),
    ("llm.config-default", |data| {
        serde_json::from_value(data.clone())
            .map(
                |value: clairmap_contracts::llm_cmd::LlmConfigChangeResult| {
                    llm::config_change(&value)
                },
            )
            .ok()
    }),
    ("llm.config-remove", |data| {
        serde_json::from_value(data.clone())
            .map(
                |value: clairmap_contracts::llm_cmd::LlmConfigChangeResult| {
                    llm::config_change(&value)
                },
            )
            .ok()
    }),
    ("llm.test", |data| {
        serde_json::from_value(data.clone())
            .map(|value: clairmap_contracts::llm_cmd::LlmTestReport| llm::test_report(&value))
            .ok()
    }),
    ("llm.hw", |data| {
        serde_json::from_value(data.clone())
            .map(|value: clairmap_contracts::llm_cmd::LlmHardware| llm::hardware(&value))
            .ok()
    }),
    ("llm.run", |data| {
        serde_json::from_value(data.clone())
            .map(|value: clairmap_contracts::llm_cmd::LlmRunReport| llm::run_report(&value))
            .ok()
    }),
    ("llm.queue", |data| {
        serde_json::from_value(data.clone())
            .map(|value: clairmap_contracts::llm_cmd::LlmQueueReport| llm::queue_report(&value))
            .ok()
    }),
    ("llm.queue-pause", |data| {
        serde_json::from_value(data.clone())
            .map(|value: clairmap_contracts::llm_cmd::LlmQueueReport| llm::queue_report(&value))
            .ok()
    }),
    ("llm.queue-resume", |data| {
        serde_json::from_value(data.clone())
            .map(|value: clairmap_contracts::llm_cmd::LlmQueueReport| llm::queue_report(&value))
            .ok()
    }),
    ("llm.queue-cancel", |data| {
        serde_json::from_value(data.clone())
            .map(|value: clairmap_contracts::llm_cmd::LlmQueueReport| llm::queue_report(&value))
            .ok()
    }),
    ("llm.candidates", |data| {
        serde_json::from_value(data.clone())
            .map(|value: clairmap_contracts::llm_cmd::LlmCandidateList| llm::candidates(&value))
            .ok()
    }),
];

/// 命令行上影响呈现的参数：渲染函数只看结果数据，看不到参数，而个别提示要看用户是怎么调用的。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Invocation {
    /// `doc list` 带了 `--batch`：列表为空时说的是“这个批次没有出处记录”，而不是“项目里没有文档”。
    batch_filter: bool,
    /// `doc show` 带了 `--content`：输出里没有内容页时说明原因（暂不支持、失败、还没解析），否则只给一句怎么取内容。
    content: bool,
}

impl Invocation {
    /// 从命令名与命令的参数（JSON 形态）取出影响呈现的部分。只取有没有，不取值（值可能是用户写的选择文本）。
    pub(crate) fn of(command: &str, params: &Value) -> Self {
        Self {
            batch_filter: command == "doc.list"
                && params
                    .get("batch")
                    .and_then(Value::as_str)
                    .is_some_and(|batch| !batch.trim().is_empty()),
            content: command == "doc.show"
                && params
                    .get("content")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
        }
    }
}

/// 渲染命令的结果数据（调用方式不影响呈现时；主程序用 [`text_for`]，这里给测试用）。
#[cfg(test)]
pub(crate) fn text(command: &str, data: &Value) -> String {
    text_for(command, data, Invocation::default())
}

/// 同 [`text`]，调用方式也影响呈现时用这个（见 [`Invocation`]）。
pub(crate) fn text_for(command: &str, data: &Value, invocation: Invocation) -> String {
    if command == "doc.list"
        && invocation.batch_filter
        && let Ok(list) = serde_json::from_value::<DocumentList>(data.clone())
    {
        return doc_list(&list, true);
    }
    if command == "doc.show"
        && invocation.content
        && let Ok(detail) = serde_json::from_value::<DocumentDetail>(data.clone())
    {
        return doc_show(&detail, true);
    }
    RENDERERS
        .iter()
        .find(|(name, _)| *name == command)
        .and_then(|(_, render)| render(data))
        .unwrap_or_else(|| {
            let mut json = serde_json::to_string_pretty(data).unwrap_or_default();
            json.push('\n');
            json
        })
}

/// 版本：`detailed` 时附各契约的主版本。
pub(crate) fn version(info: &VersionInfo, detailed: bool) -> String {
    let mut text = format!("{} {}\n", info.product, info.version);
    if detailed {
        for contract in &info.contracts {
            text.push_str(&format!("  {} v{}\n", contract.name, contract.version));
        }
    }
    text
}

fn source_label(source: PathSource) -> &'static str {
    match source {
        PathSource::Default => "默认位置",
        PathSource::Environment => "环境变量",
        PathSource::Argument => "命令参数",
    }
}

fn directory_line(label: &str, location: &LocationInfo) -> String {
    format!(
        "{label}：{}（{}；{}）\n",
        location.path,
        source_label(location.source),
        if location.exists {
            "已存在"
        } else {
            "尚不存在"
        }
    )
}

fn file_line(label: &str, file: &FileInfo) -> String {
    format!(
        "{label}：{}（{}）\n",
        file.path,
        if file.exists {
            "已存在"
        } else {
            "不存在"
        }
    )
}

fn key_path(info: &KeyPathInfo) -> String {
    let mut text = directory_line("密钥目录", &info.key_dir);
    text.push_str(&file_line("主密钥文件", &info.master_key));
    text
}

/// `key export`：导出文件的位置与主密钥 ID；位置的警告逐条列出。妥善保管的提示走 stderr 的一次性提示，不在这里重复。
fn key_export(result: &KeyExportResult) -> String {
    let mut text = format!(
        "已导出主密钥（ID {}）到：{}\n",
        result.key_id,
        safe_display(&result.file)
    );
    for warning in &result.warnings {
        text.push_str(&format!(
            "警告（{}）：{}\n",
            warning.code,
            safe_display(&warning.message)
        ));
    }
    text
}

/// `key import`：结果、安装位置、是否核对了已有数据、审计记到了哪一步。
/// 存放位置的提醒（`warnings`）由核心同时写成 stderr 的一次性提示，这里不重复。
fn key_import(result: &KeyImportResult) -> String {
    let mut text = match result.status {
        KeyImportStatus::Installed => format!("已导入主密钥（ID {}）\n", result.key_id),
        KeyImportStatus::AlreadyPresent => format!(
            "密钥目录里已是这把主密钥（ID {}），什么也没有改\n",
            result.key_id
        ),
    };
    text.push_str(&file_line("主密钥文件", &result.master_key));
    if result.data_verified {
        text.push_str("已确认这把主密钥解得开数据目录里已有的数据\n");
    }
    match result.audit {
        Some(KeyImportAudit::Recorded) => text.push_str("审计：已记入全局审计链\n"),
        Some(KeyImportAudit::Deferred) => text.push_str(
            "审计：暂时没有可用的全局库（多半是还没有拷入数据或初始化），已留下待补记标记；之后第一个写命令（如 clairmap init）会把这次导入补记到全局审计链\n",
        ),
        None => {}
    }
    text
}

fn step_label(step: InitStep) -> &'static str {
    match step {
        InitStep::MasterKey => "主密钥",
        InitStep::DataDir => "数据目录",
        InitStep::ClientRecord => "客户端记录",
        InitStep::GlobalDatabase => "全局库",
        InitStep::DefaultProject => "默认项目",
        InitStep::WerExclusion => "崩溃报告排除登记（WER）",
        InitStep::RuntimeAcl => "运行时目录的沙箱授权",
    }
}

fn status_label(step: InitStep, status: InitStatus) -> &'static str {
    match (step, status) {
        (InitStep::RuntimeAcl, InitStatus::Created) => {
            "已给 runtime 子目录授予沙箱读权限（只授在这个子目录上）"
        }
        (InitStep::RuntimeAcl, InitStatus::Existing) => "授权已正确，保持原样",
        (InitStep::RuntimeAcl, InitStatus::Repaired) => {
            "补齐了缺少的读权限（只授在 runtime 子目录上，没有撤销或放宽其他权限）"
        }
        (InitStep::RuntimeAcl, InitStatus::Skipped) => {
            "本平台没有这一步，或程序目录下没有 runtime 子目录与 worker，已跳过"
        }
        (InitStep::RuntimeAcl, InitStatus::Failed) => {
            "失败（其余步骤照常完成；授权不对时解析会被拒绝）：以管理员身份运行一次 clairmap init，\
             或把程序放在当前用户能修改的目录里；clairmap doctor 可查看详情"
        }
        (_, InitStatus::Created) => "新建",
        (_, InitStatus::Existing) => "已存在，保持原样",
        (_, InitStatus::Recovered) => "上次中断留下了半成品，已补齐",
        (InitStep::WerExclusion, InitStatus::Repaired) => "补齐了缺少的登记",
        (_, InitStatus::Repaired) => {
            "访问权限不符合要求，已收紧为只有当前用户可访问（没有放宽任何权限）"
        }
        (_, InitStatus::Skipped) => "本平台没有这一步，已跳过",
        (_, InitStatus::Failed) => {
            "失败（其余步骤照常完成；下次解析开始时会自动再补一次，也可以重新运行 clairmap init）"
        }
    }
}

/// `init`：各步骤的结果、两个目录与 ID。存放位置的提醒（`warnings`）由核心同时写成 stderr 的一次性提示，这里不重复。
fn init(report: &InitReport) -> String {
    let mut text = String::from(if report.changed {
        "初始化完成：\n"
    } else {
        "已初始化，没有需要补齐的内容：\n"
    });
    for result in &report.steps {
        text.push_str(&format!(
            "  {}：{}\n",
            step_label(result.step),
            status_label(result.step, result.status)
        ));
    }
    if report.recovered_projects > 0 {
        text.push_str(&format!(
            "  启动恢复：处理了 {} 个中断的项目创建或删除\n",
            report.recovered_projects
        ));
    }
    text.push('\n');
    text.push_str(&directory_line("密钥目录", &report.key_dir));
    text.push_str(&file_line("主密钥文件", &report.master_key));
    text.push_str(&directory_line("数据目录", &report.data_dir));
    text.push_str(&format!("客户端 ID：{}\n", report.client_id));
    text.push_str(&format!("默认项目 ID：{}\n", report.default_project_id));
    text
}

fn client_info(info: &ClientInfo) -> String {
    format!(
        "客户端 ID：{}\n创建时间：{}\n算法套件：{}\n设备指纹：{}\n签名公钥：{}\n协商公钥：{}\n",
        info.client_id,
        info.created_at,
        serde_json::to_value(info.suite)
            .ok()
            .and_then(|value| value.as_str().map(ToString::to_string))
            .unwrap_or_default(),
        info.fingerprint,
        info.signing_public_key,
        info.agreement_public_key
    )
}

fn level_label(level: FindingLevel) -> &'static str {
    match level {
        FindingLevel::Error => "错误",
        FindingLevel::Warning => "警告",
        FindingLevel::Info => "提示",
    }
}

fn finding_lines(finding: &DoctorFinding) -> String {
    let mut text = format!(
        "  [{}] {}：{}\n",
        level_label(finding.level),
        finding.code,
        finding.message
    );
    if let Some(path) = &finding.path {
        text.push_str(&format!("        路径：{path}\n"));
    }
    if let Some(fix) = &finding.fix {
        text.push_str(&format!("        修复：{fix}\n"));
    }
    text
}

fn doctor(report: &DoctorReport) -> String {
    let mut text = format!(
        "{} {}（{}）环境自检\n\n",
        report.product, report.version, report.platform
    );
    text.push_str(&directory_line("密钥目录", &report.key_dir));
    text.push_str(&file_line("主密钥文件", &report.master_key));
    text.push_str(&directory_line("数据目录", &report.data_dir));
    text.push('\n');
    if report.findings.is_empty() {
        text.push_str("未发现问题。\n");
        return text;
    }
    text.push_str(&format!(
        "发现 {} 个错误、{} 个警告、{} 条提示：\n",
        report.summary.errors, report.summary.warnings, report.summary.infos
    ));
    for finding in &report.findings {
        text.push_str(&finding_lines(finding));
    }
    text
}

// ---------------------------------------------------------------------------------------------
// 项目命令
// ---------------------------------------------------------------------------------------------

fn status_text(status: ProjectStatus) -> &'static str {
    match status {
        ProjectStatus::Creating => "创建中（崩溃残留，下次启动回滚）",
        ProjectStatus::Active => "可用",
        ProjectStatus::Archived => "已归档（只读）",
        ProjectStatus::Deleting => "删除中（崩溃残留，下次启动做完）",
        ProjectStatus::Unknown => "未知",
    }
}

/// 一行里标识一个项目的文字：`项目名称 · 公司全称`；默认项目尚未填写时说明它是默认项目。
fn project_label(
    is_default: bool,
    company: Option<&str>,
    project_name: Option<&str>,
    short: Option<&str>,
) -> String {
    match (project_name.or(short), company) {
        (Some(name), Some(company)) => format!("{name} · {company}"),
        (Some(name), None) => name.to_string(),
        (None, Some(company)) => company.to_string(),
        (None, None) if is_default => "默认项目（尚未填写公司信息）".to_string(),
        (None, None) => "（未填写）".to_string(),
    }
}

fn summary_line(project: &ProjectSummary) -> String {
    let marker = if project.current { "*" } else { " " };
    let label = project_label(
        project.is_default,
        project.company_name.as_deref(),
        project.project_name.as_deref(),
        project.short_name.as_deref(),
    );
    let default = if project.is_default && project.company_name.is_some() {
        "  [默认]"
    } else if project.is_default {
        "  [默认项目]"
    } else {
        ""
    };
    let status = match project.status {
        ProjectStatus::Active => String::new(),
        other => format!("  [{}]", status_text(other)),
    };
    format!("  {marker} {}  {label}{status}{default}\n", project.id)
}

fn project_detail(detail: &ProjectDetail) -> String {
    let mut text = format!("项目 ID：{}\n", detail.id);
    let mut tags = vec![status_text(detail.status).to_string()];
    if detail.is_default {
        tags.push("默认项目".to_string());
    }
    if detail.current {
        tags.push("当前项目".to_string());
    }
    text.push_str(&format!("状态：{}\n", tags.join("；")));
    let mut line = |label: &str, value: &Option<String>| {
        if let Some(value) = value {
            text.push_str(&format!("{label}：{value}\n"));
        }
    };
    line("公司全称", &detail.company_name);
    line("公司简称", &detail.short_name);
    line("项目名称", &detail.project_name);
    line("英文名称", &detail.english_name);
    line("统一社会信用代码", &detail.uscc);
    line("项目类型", &detail.project_type);
    line("起始日期", &detail.period_start);
    line("结束日期", &detail.period_end);
    line("授权依据", &detail.authorization);
    if !detail.aliases.is_empty() {
        text.push_str(&format!("别名：{}\n", detail.aliases.join("、")));
    }
    if !detail.tags.is_empty() {
        text.push_str(&format!("标签：{}\n", detail.tags.join("、")));
    }
    if let Some(remark) = &detail.remark {
        text.push_str(&format!("备注：{remark}\n"));
    }
    if !detail.config.is_empty() {
        text.push_str("项目层配置：\n");
        for item in &detail.config {
            text.push_str(&format!(
                "  {} = {}\n",
                safe_display(&item.key),
                safe_display(&value_text(&item.value))
            ));
        }
    }
    text.push_str(&format!("创建时间：{}\n", detail.created_at));
    if let Some(updated) = &detail.updated_at {
        text.push_str(&format!("修改时间：{updated}\n"));
    }
    if detail.is_default && detail.company_name.is_none() {
        text.push_str(
            "提示：这是默认项目；补全公司全称与简称即可转为正式项目（clairmap project set）。\n",
        );
    }
    text
}

fn source_text(source: ProjectSource) -> &'static str {
    match source {
        ProjectSource::Argument => "命令参数 --project",
        ProjectSource::Context => "project use 设定",
        ProjectSource::Default => "没有设定，使用默认项目",
    }
}

fn project_list(list: &ProjectList) -> String {
    let mut text = String::new();
    match (&list.current_id, list.current_source) {
        (Some(id), Some(source)) => {
            text.push_str(&format!("当前项目：{id}（{}）\n", source_text(source)));
        }
        _ => text.push_str("当前没有可用的项目。\n"),
    }
    text.push_str(&format!(
        "共 {} 个项目（* 为当前项目）：\n",
        list.projects.len()
    ));
    for project in &list.projects {
        text.push_str(&summary_line(project));
    }
    if !list.destroyed.is_empty() {
        text.push_str(&format!(
            "\n销毁记录（{} 条，不含名称）：\n",
            list.destroyed.len()
        ));
        for record in &list.destroyed {
            text.push_str(&format!(
                "  {}  {}  {} 个对象、{} 个文件、{} 字节",
                record.project_id, record.destroyed_at, record.objects, record.files, record.bytes
            ));
            if let Some(digest) = &record.manifest_digest {
                text.push_str(&format!(
                    "  清单摘要 {}",
                    digest.get(..16).unwrap_or(digest)
                ));
            }
            text.push('\n');
        }
    }
    text
}

fn project_use(result: &ProjectUseResult) -> String {
    let mut text = format!("当前项目已设为：\n{}", summary_line(&result.project));
    if let Some(previous) = &result.previous_id {
        text.push_str(&format!("之前的当前项目：{previous}\n"));
    }
    text
}

fn field_text(name: &str) -> &str {
    match name {
        "company_name" => "公司全称",
        "short_name" => "公司简称",
        "project_name" => "项目名称",
        "english_name" => "英文名称",
        "uscc" => "统一社会信用代码",
        "project_type" => "项目类型",
        "period_start" => "起始日期",
        "period_end" => "结束日期",
        "authorization" => "授权依据",
        "remark" => "备注",
        "aliases" => "别名",
        "tags" => "标签",
        other => other,
    }
}

fn project_set(result: &ProjectSetResult) -> String {
    let mut text = String::new();
    if result.changed.is_empty() {
        text.push_str("没有变化：给出的值与现有的相同。\n\n");
    } else {
        let names: Vec<&str> = result.changed.iter().map(|name| field_text(name)).collect();
        text.push_str(&format!("已修改：{}\n", names.join("、")));
        if result.promoted {
            text.push_str("默认项目已转为正式项目（项目 ID 与全部资料、历史保持不变）。\n");
            if let Some(id) = &result.new_default_id {
                text.push_str(&format!("已新建一个空的默认项目：{id}\n"));
            }
        }
        text.push('\n');
    }
    text.push_str(&project_detail(&result.project));
    text
}

fn project_state(result: &ProjectStateResult) -> String {
    let archived = result.project.status == ProjectStatus::Archived;
    let verb = if archived {
        "已归档"
    } else {
        "可用（未归档）"
    };
    let head = if result.changed {
        format!("项目已变为{verb}：\n")
    } else {
        format!("项目本来就是{verb}，没有变化：\n")
    };
    format!("{head}{}", summary_line(&result.project))
}

fn project_delete(record: &DestroyedProject) -> String {
    format!(
        "已彻底删除项目 {}：项目密钥已销毁，{} 个加密对象、共 {} 个文件（{} 字节）已删除。\n\
         全局库保留了一条销毁记录（不含名称）：销毁时间 {}。\n",
        record.project_id, record.objects, record.files, record.bytes, record.destroyed_at
    )
}

// ---------------------------------------------------------------------------------------------
// 配置命令
// ---------------------------------------------------------------------------------------------

fn value_text(value: &Value) -> String {
    match value {
        Value::Null => "（未设置）".to_string(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn type_text(entry: &ConfigEntry) -> String {
    match entry.value_type {
        ConfigValueType::Boolean => "布尔（true 或 false）".to_string(),
        ConfigValueType::Integer => "非负整数".to_string(),
        ConfigValueType::Text => "文本".to_string(),
        ConfigValueType::TextList => "文本列表（TOML 数组）".to_string(),
        ConfigValueType::Choice => format!("枚举（{}）", entry.choices.join("、")),
    }
}

/// 来源层的说法（ARC-013）：缺省值与全局文件沿用原来的“缺省值”“已设置”。
fn config_source_label(entry: &ConfigEntry) -> String {
    match entry.source {
        ConfigSource::Default => "缺省值".to_string(),
        ConfigSource::Global => "已设置".to_string(),
        ConfigSource::Project => "来自项目层".to_string(),
        ConfigSource::Environment => match &entry.env_var {
            Some(name) => format!("来自环境变量 {name}"),
            None => "来自环境变量".to_string(),
        },
    }
}

fn config_entry(entry: &ConfigEntry) -> String {
    let mut text = format!(
        "{} = {}（{}）\n类型：{}\n说明：{}\n",
        entry.key,
        safe_display(&value_text(&entry.value)),
        config_source_label(entry),
        type_text(entry),
        entry.description
    );
    if let Some(name) = &entry.env_var {
        text.push_str(&format!("环境变量：{name}\n"));
    }
    text
}

fn config_change(result: &ConfigChangeResult) -> String {
    let head = if result.changed {
        "已写入配置文件：\n"
    } else {
        "没有变化：\n"
    };
    format!("{head}{}", config_entry(&result.entry))
}

fn config_list(list: &ConfigList) -> String {
    // 文件不存在不等于全部是缺省值：环境变量层照样生效（ARC-013），抬头只说文件，不与下面各键的来源层矛盾。
    let from_env = list
        .entries
        .iter()
        .any(|entry| entry.source == ConfigSource::Environment);
    let mut text = format!(
        "配置文件：{}（{}）\n",
        list.path,
        match (list.exists, from_env) {
            (true, _) => "已存在",
            (false, false) => "不存在，全部取缺省值",
            (false, true) => "不存在；没有被环境变量设置的键取缺省值",
        }
    );
    for entry in &list.entries {
        let source = match entry.source {
            ConfigSource::Default => "缺省",
            ConfigSource::Global => "已设置",
            ConfigSource::Project => "项目层",
            ConfigSource::Environment => "环境变量",
        };
        text.push_str(&format!(
            "  {} = {}  [{source}]\n",
            entry.key,
            safe_display(&value_text(&entry.value)),
        ));
    }
    text
}

fn project_config_change(result: &ProjectConfigChangeResult) -> String {
    let head = if result.changed {
        format!("已修改项目 {} 的项目层配置：\n", result.project_id)
    } else {
        format!("项目 {} 的项目层配置没有变化：\n", result.project_id)
    };
    let key = safe_display(&result.key);
    let layer = match &result.project_value {
        Some(value) => format!("项目层：{key} = {}\n", safe_display(&value_text(value))),
        None => format!("项目层：{key} 没有设置\n"),
    };
    match &result.entry {
        Some(entry) => format!("{head}{layer}在这个项目里生效：{}", config_entry(entry)),
        // 删除的是本程序不认识的键（更新版本的程序写入的行）：没有生效值可说。
        None => format!("{head}{layer}（{key} 不是本程序认识的配置键）\n"),
    }
}

// ---------------------------------------------------------------------------------------------
// 导入、批次、文档与随手记（ING-004、NTE-002；来自资料的文本一律经 safe_display）
// ---------------------------------------------------------------------------------------------

/// 字节数的人读形式。
pub(crate) fn bytes_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} 字节");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// 字节数的人读形式，不足 1 KiB 时不重复写精确值。
fn bytes_exact(bytes: u64) -> String {
    if bytes < 1024 {
        bytes_text(bytes)
    } else {
        format!("{}（{bytes} 字节）", bytes_text(bytes))
    }
}

/// 来源的展示：没有填写显示“无”；自动取得的（`source_auto`）标注“自动”。
fn origin_text(source: Option<&str>, auto: bool) -> String {
    match source {
        None => "无".to_string(),
        Some(text) if auto => format!("{}（自动）", safe_display(text)),
        Some(text) => safe_display(text),
    }
}

/// Windows 安全区域（`Zone.Identifier` 的 `ZoneId`）的展示：数字加含义；已知的是 0 本机、1 本地 Intranet、
/// 2 受信任的站点、3 Internet、4 受限制的站点，其余只显示数字（含义不明，不猜）。
fn zone_text(zone: u32) -> String {
    let meaning = match zone {
        0 => "本机",
        1 => "本地 Intranet",
        2 => "受信任的站点",
        3 => "Internet",
        4 => "受限制的站点",
        _ => return zone.to_string(),
    };
    format!("{zone}（{meaning}）")
}

/// 路径的展示：合法 Unicode 的路径转义后显示；不是合法 Unicode 的（`path_lossy`）显示无损字节的转义形式，
/// 取不到无损字节时显示有损形式并说明。
fn path_text(path: &str, lossy: bool, raw_b64: Option<&str>) -> String {
    if lossy {
        if let Some(raw) = raw_b64.and_then(safe_display_raw_b64) {
            return format!("{raw}（路径不是合法 Unicode，非法字节已转义）");
        }
        return format!("{}（路径不是合法 Unicode，已有损转换）", safe_display(path));
    }
    safe_display(path)
}

fn state_label(state: &str) -> String {
    match state {
        codes::state::DONE => "已完成".to_string(),
        codes::state::RUNNING => "进行中".to_string(),
        codes::state::INTERRUPTED => "已中断（重跑同一条导入命令即从中断处续导）".to_string(),
        // 批次是 running，而读不了它的操作锁文件（权限、被占用），无法判断是否还在运行（其余批次照常显示）。
        codes::state::UNKNOWN => "状态未知（读不了操作锁文件）".to_string(),
        other => safe_display(other),
    }
}

/// 批次详情里的“状态”一栏：已经写着“状态未知”的标签不再加“状态：”前缀。
fn state_field(state: &str) -> String {
    if state == codes::state::UNKNOWN {
        state_label(state)
    } else {
        format!("状态：{}", state_label(state))
    }
}

fn kind_label(kind: &str) -> String {
    match kind {
        codes::kind::IMPORT => "导入".to_string(),
        codes::kind::NOTE => "随手记".to_string(),
        other => safe_display(other),
    }
}

fn method_label(method: &str) -> String {
    match method {
        codes::method::FILE => "文件".to_string(),
        codes::method::FOLDER => "文件夹".to_string(),
        codes::method::NOTE => "随手记".to_string(),
        codes::method::MEMBER => "容器成员".to_string(),
        // 备用数据流是 PRS-004 的隐藏内容（ADR-0036 D67）：文件管理器里看不到，标出来。
        codes::method::STREAM => "备用数据流（隐藏内容）".to_string(),
        other => safe_display(other),
    }
}

/// 出处与容器之间关系的中文（契约 `relation` 的取值）；不认识的值（较新的版本追加的）照抄，经转义。
fn relation_label(relation: &str) -> String {
    match relation {
        codes::relation::ARCHIVE_MEMBER => "压缩包成员".to_string(),
        codes::relation::ATTACHMENT => "邮件附件".to_string(),
        codes::relation::EMBEDDED_OBJECT => "嵌入对象".to_string(),
        codes::relation::EMBEDDED_IMAGE => "嵌入图片".to_string(),
        codes::relation::STREAM => "备用数据流（隐藏内容）".to_string(),
        other => safe_display(other),
    }
}

/// `doc show` 的“所在位置”：`外层.zip › a/内层.rar › b/c.txt`。名称来自资料（untrusted），经转义；另有几处出现时附在后面。
fn location_text(location: &DocumentLocation) -> String {
    let mut parts: Vec<String> = location
        .containers
        .iter()
        .map(|step| safe_display(&step.name))
        .collect();
    parts.push(safe_display(&location.member_name));
    let mut text = parts.join(" › ");
    if location.other_occurrences > 0 {
        text.push_str(&format!("（另有 {} 处出现）", location.other_occurrences));
    }
    text
}

/// 原因码的中文说明；不认识的原因码（较新的版本追加的）原样显示。
fn reason_label(reason: &str) -> String {
    let text = match reason {
        codes::reason::OWN_DATA => "位于 clairmap 自己的数据目录或密钥目录之内",
        codes::reason::SYSTEM_FOLDER => "系统文件夹",
        codes::reason::SYMLINK => "符号链接或联接点，不跟随",
        codes::reason::CLOUD_PLACEHOLDER => "云盘占位文件，读取会触发联网下载",
        codes::reason::REPARSE_POINT => "不认识的重解析点",
        codes::reason::SPECIAL_FILE => "特殊文件（管道、套接字、设备）",
        codes::reason::OTHER_FILESYSTEM => "在另一个文件系统上（加 --cross-mounts 才进入）",
        codes::reason::PSEUDO_FILESYSTEM => "伪文件系统",
        codes::reason::LOOP => "目录环",
        codes::reason::HIDDEN => "隐藏项（--skip-hidden）",
        codes::reason::NOT_RECURSIVE => "没有加 --recursive，子目录没有进入",
        codes::reason::TOO_DEEP => "超过递归深度上限",
        codes::reason::EXCLUDED => "匹配排除模式",
        codes::reason::NOT_INCLUDED => "不匹配包含模式",
        codes::reason::EXTENSION_DENIED => "扩展名在拒绝名单里",
        codes::reason::EXTENSION_NOT_ALLOWED => "扩展名不在允许名单里",
        codes::reason::TOO_LARGE => "超过单文件大小上限",
        codes::reason::DIR_TOO_LARGE => "目录里的条目太多，整个目录跳过",
        codes::reason::PATH_TOO_LONG => "路径太长，无法记录",
        codes::reason::NOT_FOUND => "不存在",
        codes::reason::PERMISSION_DENIED => "没有读取权限",
        codes::reason::LOCKED => "被其他程序占用",
        codes::reason::SOURCE_CHANGED => "导入期间源文件被改动",
        codes::reason::PATH_CHANGED => "路径在检查之后被替换（可能被换成了链接）",
        codes::reason::INSUFFICIENT_SPACE => "磁盘空间不足；腾出空间后重跑同一条命令即续导",
        codes::reason::IO_ERROR => "读写错误",
        codes::reason::INVALID_NAME => "名称无法处理",
        other => return format!("未知原因（{}）", safe_display(other)),
    };
    format!("{text}（{reason}）")
}

fn limit_label(limit: &str) -> String {
    match limit {
        codes::limit::TOO_MANY_FILES => {
            "文件数超过上限，枚举在此停止（提高 --max-files，或配置 import.max_files）".to_string()
        }
        other => format!("未知限额（{}）", safe_display(other)),
    }
}

fn counts_line(counts: &BatchCounts) -> String {
    format!(
        "新增 {}、重复 {}、跳过 {}、失败 {}",
        counts.imported, counts.duplicate, counts.skipped, counts.failed
    )
}

/// “与文档 … 相同（首次导入 …，原文件名 …，批次 …，来源 …）”：重复项与随手记的重复提醒共用。
fn duplicate_text(info: &DuplicateInfo) -> String {
    let first = match (info.first_method.as_str(), &info.first_file_name) {
        (codes::method::NOTE, _) => "原是随手记".to_string(),
        (_, Some(name)) => format!("原文件名 {}", safe_display(name)),
        (_, None) => "原文件名未记录".to_string(),
    };
    format!(
        "与文档 {} 相同（首次导入 {}，{first}，批次 {}，来源 {}）",
        info.document_id,
        info.first_imported_at,
        info.first_batch_id,
        origin_text(info.first_source.as_deref(), info.first_source_auto)
    )
}

fn item_line(item: &ImportItem) -> String {
    let path = path_text(&item.path, item.path_lossy, item.path_raw_b64.as_deref());
    let kind = match item.entry.as_str() {
        codes::entry::DIR => "[目录] ",
        codes::entry::LINK => "[链接] ",
        _ => "",
    };
    let detail = match item.status.as_str() {
        codes::status::IMPORTED => {
            let mut parts = Vec::new();
            if let Some(size) = item.size {
                parts.push(bytes_text(size));
            }
            if let Some(document) = &item.document_id {
                parts.push(format!("文档 {document}"));
            }
            parts.join("  ")
        }
        codes::status::DUPLICATE => {
            let mut text = match (&item.duplicate_of, &item.document_id) {
                (Some(info), _) => duplicate_text(info),
                (None, Some(document)) => format!("与文档 {document} 相同"),
                (None, None) => String::new(),
            };
            if item.provenance_id.is_none() {
                text.push_str("；没有追加出处（remind）");
            }
            text
        }
        _ => item.reason.as_deref().map(reason_label).unwrap_or_default(),
    };
    if detail.is_empty() {
        format!("  {kind}{path}\n")
    } else {
        format!("  {kind}{path}  {detail}\n")
    }
}

fn batch_head(batch: &BatchInfo) -> String {
    let mut text = format!(
        "{}；种类：{}；创建时间：{}",
        state_field(&batch.state),
        kind_label(&batch.kind),
        batch.created_at
    );
    if let Some(finished) = &batch.finished_at {
        text.push_str(&format!("；最近一次结束：{finished}"));
    }
    if batch.runs > 1 {
        text.push_str(&format!("；共运行 {} 次（续导）", batch.runs));
    }
    text.push('\n');
    if batch.state == codes::state::UNKNOWN {
        text.push_str(
            "无法判断它是否还在运行：检查数据目录里该批次的操作锁文件的权限，修好后重跑同一条导入命令即可续导；其余批次不受影响\n",
        );
    }
    let policy = match batch.on_duplicate.as_str() {
        "append" => "追加出处".to_string(),
        "remind" => "只提醒".to_string(),
        other => safe_display(other),
    };
    text.push_str(&format!(
        "来源：{}；重复策略：{policy}\n",
        origin_text(batch.source.as_deref(), false)
    ));
    if !batch.roots.is_empty() {
        const SHOWN: usize = 5;
        let roots: Vec<String> = batch
            .roots
            .iter()
            .take(SHOWN)
            .map(|root| safe_display(root))
            .collect();
        let mut line = format!("导入根：{}", roots.join("；"));
        if batch.roots.len() > SHOWN {
            line.push_str(&format!("（另有 {} 个）", batch.roots.len() - SHOWN));
        }
        text.push_str(&line);
        text.push('\n');
    }
    text
}

/// `import` 与 `batch show` 的导入报告：先一行摘要，再分段列条目。
fn import_report(report: &ImportReport) -> String {
    let counts = &report.counts;
    let mut text = format!(
        "批次 {}，扫描 {} 个文件：{}；新增数据 {}\n",
        report.batch.batch_id,
        counts.files_seen,
        counts_line(counts),
        bytes_text(counts.bytes_new)
    );
    text.push_str(&batch_head(&report.batch));
    if report.resumed {
        text.push_str("本次续接了上次中断的批次（已完成的条目没有重读）\n");
    }
    if report.repaired_objects > 0 {
        text.push_str(&format!(
            "本次重写了 {} 个缺失或损坏的对象（自愈）\n",
            report.repaired_objects
        ));
    } else if counts.repaired > 0 {
        text.push_str(&format!(
            "累计重写了 {} 个缺失或损坏的对象（自愈）\n",
            counts.repaired
        ));
    }
    if counts.duplicate > 0 {
        text.push_str(&format!(
            "重复内容 {}，没有重复存储\n",
            bytes_text(counts.bytes_dup)
        ));
    }
    if counts.streams > 0 {
        // 备用数据流是 PRS-004 的隐藏内容（ADR-0036 D67）：单独报出这个批次收入了多少条。
        text.push_str(&format!(
            "其中备用数据流（隐藏内容）{} 个\n",
            counts.streams
        ));
    }
    if counts.dirs_skipped > 0 {
        text.push_str(&format!("整棵跳过的目录 {} 个\n", counts.dirs_skipped));
    }
    if counts.omitted_skipped > 0 {
        text.push_str(&format!(
            "另有 {} 个被跳过的文件只计数、没有逐条记录\n",
            counts.omitted_skipped
        ));
    }
    for limit in &report.limits_hit {
        text.push_str(&format!("命中限额：{}\n", limit_label(limit)));
    }
    let sections = [
        (codes::status::IMPORTED, "新增"),
        (codes::status::DUPLICATE, "重复"),
        (codes::status::SKIPPED, "跳过"),
        (codes::status::FAILED, "失败"),
    ];
    for (status, title) in sections {
        let members: Vec<&ImportItem> = report
            .items
            .iter()
            .filter(|item| item.status == status)
            .collect();
        if !members.is_empty() {
            let lines: String = members.iter().map(|item| item_line(item)).collect();
            text.push_str(&format!(
                "\n{title}（列出 {} 项）：\n{lines}",
                members.len()
            ));
        }
    }
    // 不认识的状态（较新的版本追加的）也要列出来，不悄悄丢掉。
    let others: String = report
        .items
        .iter()
        .filter(|item| !sections.iter().any(|(status, _)| item.status == *status))
        .map(|item| {
            format!(
                "  [{}] {}",
                safe_display(&item.status),
                item_line(item).trim_start()
            )
        })
        .collect();
    if !others.is_empty() {
        text.push_str(&format!("\n其他状态：\n{others}"));
    }
    if report.omitted > 0 {
        text.push_str(&format!(
            "\n另有 {} 项没有列出，见 clairmap batch show {}（--status 过滤，--limit 与 --offset 分页）\n",
            report.omitted, report.batch.batch_id
        ));
    }
    // 接着解析的结果（ADR-0035 D55 第 1 点）：只有 `import` 的结果有（`--no-parse` 或没有东西可消费时没有）。
    if let Some(parse) = &report.parse {
        text.push('\n');
        text.push_str(&parse_summary(parse));
    }
    text
}

fn batch_list(list: &BatchList) -> String {
    if list.batches.is_empty() {
        return "还没有批次。用 clairmap import <路径> 导入资料。\n".to_string();
    }
    let mut text = format!(
        "共 {} 个批次（显示最近 {} 个）：\n",
        list.total,
        list.batches.len()
    );
    for summary in &list.batches {
        let batch = &summary.batch;
        text.push_str(&format!(
            "  {}  {}  {}  {}  {}；来源 {}\n",
            batch.batch_id,
            kind_label(&batch.kind),
            state_label(&batch.state),
            batch.created_at,
            counts_line(&summary.counts),
            origin_text(batch.source.as_deref(), false)
        ));
    }
    text
}

fn doc_list(list: &DocumentList, batch_filter: bool) -> String {
    if list.documents.is_empty() {
        return if list.page.total == 0 && batch_filter {
            // 带 --batch：文档按“出处在这个批次里出现过”选出。内容重复而没有追加出处（remind）的批次、只有跳过与失败项的批次
            // 没有出处记录，它们不是“项目里没有文档”，不要让用户去导入。
            "这个批次没有出处记录（没有新增内容，重复的内容也没有追加出处）；clairmap batch show <批次> 查看它的逐项报告。\n"
                .to_string()
        } else if list.page.total == 0 {
            "没有文档。用 clairmap import <路径> 导入资料。\n".to_string()
        } else {
            format!(
                "这一页没有文档（共 {} 个，偏移 {}）。\n",
                list.page.total, list.page.offset
            )
        };
    }
    let first = u64::from(list.page.offset) + 1;
    let last = u64::from(list.page.offset) + list.documents.len() as u64;
    let mut text = format!(
        "共 {} 个文档（第 {first} 至 {last} 个）：\n",
        list.page.total
    );
    for document in &list.documents {
        let name = match (&document.first_file_name, document.first_method.as_deref()) {
            (Some(name), _) => safe_display(name),
            (None, Some(codes::method::NOTE)) => "随手记".to_string(),
            (None, _) => "（无文件名）".to_string(),
        };
        // 首次来源：用户填的，或（没填而有下载地址时）自动取得的下载地址，后者标注“自动”。
        let source = document
            .first_source
            .as_deref()
            .map_or(String::new(), |source| {
                format!(
                    "；来源 {}",
                    origin_text(Some(source), document.first_source_auto)
                )
            });
        // 解析状态（D55 第 6 点）：由最新一代的任务状态与结果行算出；没有任务时说明没入过队。
        text.push_str(&format!(
            "  {}  {}  出处 {}  解析 {}  首次：{name}{source}\n",
            document.document_id,
            bytes_text(document.size),
            document.provenance_count,
            doc::parse_status_label(document.parse_status.as_deref())
        ));
    }
    if last < list.page.total {
        text.push_str(&format!(
            "还有 {} 个没有列出：--limit 与 --offset 分页\n",
            list.page.total - last
        ));
    }
    text
}

fn provenance_lines(entry: &ProvenanceEntry, indent: &str) -> String {
    let mut text = String::new();
    let mut line = |label: &str, value: String| {
        text.push_str(&format!("{indent}{label}：{value}\n"));
    };
    line(
        "批次",
        format!(
            "{}；方式：{}；时间：{}",
            entry.batch_id,
            method_label(&entry.method),
            entry.imported_at
        ),
    );
    if let Some(path) = &entry.path {
        line(
            "路径",
            path_text(path, entry.path_lossy, entry.path_raw_b64.as_deref()),
        );
    }
    if let Some(rel) = &entry.rel_path {
        line("相对路径", safe_display(rel));
    }
    if let Some(name) = &entry.file_name {
        line("文件名", safe_display(name));
    }
    // 从容器里展开出来的子文件（切片 5）：所在的容器文档与关系；备用数据流（D67）的“容器”是宿主文件。
    if let Some(parent) = &entry.parent_document_id {
        let relation = entry
            .relation
            .as_deref()
            .map(|relation| format!("；关系：{}", relation_label(relation)))
            .unwrap_or_default();
        let label = if entry.relation.as_deref() == Some(codes::relation::STREAM) {
            "宿主文件"
        } else {
            "所在容器"
        };
        line(label, format!("文档 {}{relation}", safe_display(parent)));
    }
    let mut facts = Vec::new();
    if let Some(size) = entry.size {
        facts.push(format!("大小 {}", bytes_text(size)));
    }
    if let Some(modified) = &entry.file_modified_at {
        facts.push(format!("修改时间 {modified}"));
    }
    if let Some(created) = &entry.file_created_at {
        facts.push(format!("创建时间 {created}"));
    }
    if !facts.is_empty() {
        line("源文件", facts.join("；"));
    }
    line(
        "来源",
        origin_text(entry.source.as_deref(), entry.source_auto),
    );
    // 下载地址与引用页来自 Zone.Identifier（任何程序都能写），可能带签名参数：只当文本显示，经 `safe_display`
    // 转义，不生成可点击的链接（不输出 OSC 8 超链接）。
    if let Some(url) = &entry.origin_url {
        line("下载地址", safe_display(url));
    }
    if let Some(url) = &entry.referrer_url {
        line("引用页", safe_display(url));
    }
    if let Some(zone) = entry.zone_id {
        line("安全区域", zone_text(zone));
    }
    if let Some(raw) = &entry.zone_raw_b64 {
        // 原始数据按证据保存，可能含带令牌的 URL，文本输出里只说有多少字节；内容在 --json 的 zone_raw_b64 里。
        let padding = raw.bytes().rev().take_while(|byte| *byte == b'=').count();
        let bytes = (raw.len() / 4 * 3).saturating_sub(padding);
        line(
            "Zone.Identifier",
            format!("已保存 {bytes} 字节原始数据（可能含带令牌的地址；用 --json 查看）"),
        );
    }
    line("客户端", entry.client_id.clone());
    if entry.appended_duplicate {
        line(
            "说明",
            "内容重复时追加的出处（不是该文档的首次出现）".to_string(),
        );
    }
    text
}

fn doc_show(detail: &DocumentDetail, content_requested: bool) -> String {
    let document = &detail.document;
    let mut text = format!(
        "文档 ID：{}\nSHA-256：{}\n大小：{}\n首次入库：{}\n出处条数：{}\n",
        document.document_id,
        document.sha256,
        bytes_exact(document.size),
        document.created_at,
        document.provenance_count
    );
    if let Some(source) = &document.first_source {
        text.push_str(&format!(
            "首次来源：{}\n",
            origin_text(Some(source), document.first_source_auto)
        ));
    }
    match &detail.object {
        Some(object) => text.push_str(&format!(
            "加密对象：密文 {}，密钥 ID {}\n",
            bytes_exact(object.stored_size),
            object.key_id
        )),
        None => text.push_str("加密对象：本机没有对象记录\n"),
    }
    if let Some(first) = &detail.first_provenance {
        text.push_str("首次出处：\n");
        text.push_str(&provenance_lines(first, "  "));
    }
    // 所在位置（D61 第 7 点）：从容器里展开出来的子文件才有。
    if let Some(location) = &detail.location {
        text.push_str(&format!("所在位置：{}\n", location_text(location)));
    }
    text.push_str(&format!(
        "全部出处：clairmap doc provenance {}\n",
        document.document_id
    ));
    // 解析摘要与处理链（D55 第 5 点）：从没入过队时两样都没有。
    match (&detail.parse, &detail.chain) {
        (None, None) => {
            text.push_str(
                // 不写“自动”：这里的文本里“（自动）”专指自动取得的来源（ING-008）。
                "解析：还没有入队（导入或随手记之后会接着解析；也可运行 clairmap parse run）\n",
            );
        }
        (parse, chain) => {
            match parse {
                Some(parse) => text.push_str(&doc::parse_summary(parse)),
                None => text.push_str("解析：已入队，尚无解析结果\n"),
            }
            if let Some(chain) = chain {
                text.push_str(&doc::chain(chain));
            }
        }
    }
    // 提示（D62 第 3 点、D63 第 5 点）：等待口令、已暂缓。
    if let Some(hints) = &detail.hints {
        if let Some(waiting) = hints.awaiting_credentials {
            text.push_str(&format!(
                "提示：{waiting} 个任务在等待口令（clairmap password add 加入口令后接着解析）\n"
            ));
        }
        if let Some(held) = hints.held_tasks {
            text.push_str(&format!(
                "提示：{held} 个任务已暂缓（clairmap parse run --resume-held 接着处理）\n"
            ));
        }
    }
    match (&detail.content, parse_is_current(detail)) {
        (Some(page), _) => text.push_str(&doc::content(page, &document.document_id)),
        (None, _) if content_requested => text.push_str(&doc::content_missing(
            detail.parse.as_ref(),
            detail.chain.as_ref(),
            &document.document_id,
        )),
        (None, true) => text.push_str(&format!(
            "内容：clairmap doc show {} --content 按解析结果渲染（--limit / --offset 按块翻页）\n",
            document.document_id
        )),
        (None, false) => {}
    }
    text
}

/// 最新一代有生效的解析结果（这时 `--content` 才会有内容）。
fn parse_is_current(detail: &DocumentDetail) -> bool {
    detail
        .parse
        .as_ref()
        .is_some_and(|parse| parse.state == clairmap_contracts::parse_cmd::codes::result::CURRENT)
}

fn doc_provenance(value: &DocumentProvenance) -> String {
    let mut text = format!(
        "文档 {}，共 {} 条出处：\n",
        value.document_id, value.page.total
    );
    for (index, entry) in value.provenance.iter().enumerate() {
        let number = u64::from(value.page.offset) + index as u64 + 1;
        text.push_str(&format!("\n{number}.\n"));
        text.push_str(&provenance_lines(entry, "   "));
    }
    let shown = u64::from(value.page.offset) + value.provenance.len() as u64;
    if shown < value.page.total {
        text.push_str(&format!(
            "\n还有 {} 条没有列出：--limit 与 --offset 分页\n",
            value.page.total - shown
        ));
    }
    text
}

/// 秒数的人话（不足一分钟按秒，其余向上取整到分钟，一小时以上写成小时加分钟）。
pub(crate) fn duration_text(secs: u64) -> String {
    if secs < 60 {
        return format!("{secs} 秒");
    }
    let minutes = secs.div_ceil(60);
    if minutes < 60 {
        return format!("{minutes} 分钟");
    }
    let hours = minutes / 60;
    let rest = minutes % 60;
    if rest == 0 {
        format!("{hours} 小时")
    } else {
        format!("{hours} 小时 {rest} 分钟")
    }
}

/// `password add` 的文本输出。口令本身不出现（遮挡模式与否都不出现：命令的输出里没有它）。
fn password_add(result: &PasswordAddResult) -> String {
    let mut text = if result.added {
        format!(
            "已把口令加入口令本（序号 {}），{} 个等待口令的任务重新入队。\n",
            result.index, result.requeued
        )
    } else {
        format!(
            "口令本里已经有这条口令（序号 {}），没有重复加入。\n",
            result.index
        )
    };
    if let Some(parse) = &result.parse {
        text.push('\n');
        text.push_str(&parse_summary(parse));
    }
    text
}

/// `password list` 的文本输出。遮挡模式下每一项都是固定的遮挡串（SEC-012）；没有遮挡时口令经转义显示。
fn password_list(list: &PasswordList) -> String {
    if list.entries.is_empty() {
        return "口令本是空的（clairmap password add 加一条）。\n".to_string();
    }
    let mut text = format!(
        "口令本（{} / {}{}）：\n",
        list.entries.len(),
        list.capacity,
        if list.masked { "，已遮挡" } else { "" }
    );
    for entry in &list.entries {
        let mut facts = vec![format!("加入 {}", safe_display(&entry.added_at))];
        if let Some(at) = &entry.last_success_at {
            facts.push(format!("最近解开文件 {at}"));
        }
        facts.push(format!("解开过 {} 次", entry.success_count));
        text.push_str(&format!(
            "  {}. {}  {}  ID {}\n",
            entry.index,
            safe_display(&entry.value),
            facts.join("；"),
            safe_display(&entry.id)
        ));
    }
    text
}

/// `parse clear-cache` 的文本输出：一行固定文字，只有删掉的项数。
fn parse_clear_cache(result: &ParseCacheCleared) -> String {
    format!("已清空本项目的 OCR 缓存，删除 {} 项。\n", result.removed)
}

/// `password remove` 的文本输出。
fn password_remove(result: &PasswordRemoveResult) -> String {
    if result.removed == 0 {
        "没有删除任何条目。\n".to_string()
    } else {
        format!("已从口令本删除 {} 条。\n", result.removed)
    }
}

fn note_add(result: &NoteAddResult) -> String {
    let mut text = String::new();
    if result.created_note {
        text.push_str(if result.duplicate.is_some() {
            "已记下一条笔记（这段内容之前已经入库过，没有重复存储，已追加一条出处）。\n"
        } else {
            "已记下一条笔记。\n"
        });
    } else {
        text.push_str("这段内容已经入库过，按 remind 策略没有新建笔记。\n");
    }
    if let Some(note) = &result.note_id {
        text.push_str(&format!("笔记 ID：{note}\n"));
    }
    text.push_str(&format!(
        "文档 ID：{}\n大小：{}\n",
        result.document_id,
        bytes_text(result.size)
    ));
    if let Some(batch) = &result.batch_id {
        text.push_str(&format!("批次 ID：{batch}\n"));
    }
    if let Some(info) = &result.duplicate {
        text.push_str(&format!("提醒：{}\n", duplicate_text(info)));
    }
    // 接着解析的结果（ADR-0035 D55 第 1 点）：`--no-parse` 或没有东西可消费时没有。
    if let Some(parse) = &result.parse {
        text.push('\n');
        text.push_str(&parse_summary(parse));
    }
    text
}

// ---------------------------------------------------------------------------------------------
// 解析的结果（ADR-0035 D55；sandbox.md 第 14.3、14.6 节）：`parse run` / `doc reparse` 的输出，也是 `import` / `note add`
// 输出末尾的一段。只有计数、枚举、位置名与操作 ID，没有名称与路径；原因与修复建议在 stderr（自动消费是一次性提示，
// `parse run` / `doc reparse` 是错误说明与下一步建议），这里只有结果数据里有的东西。
// ---------------------------------------------------------------------------------------------

/// 触发方式的中文（契约 `trigger` 的取值）；不认识的值（较新版本追加的）照抄，经转义。
fn trigger_label(trigger: &str) -> String {
    match trigger {
        "import" => "导入之后".to_string(),
        "note" => "随手记之后".to_string(),
        "manual" => "手动".to_string(),
        "reparse" => "重新解析".to_string(),
        "password" => "加入口令之后".to_string(),
        "resume" => "继续暂缓的任务".to_string(),
        other => safe_display(other),
    }
}

/// 产品位置的中文（`unprotected_locations` 的取值）。
fn product_location_label(location: ProductLocation) -> &'static str {
    match location {
        ProductLocation::Program => "程序目录",
        ProductLocation::Runtime => "运行时目录",
        ProductLocation::Data => "数据目录",
        ProductLocation::Key => "密钥目录",
    }
}

/// 一次消费运行的结果数据 → 文本。
///
/// - 没有开始（自动消费被沙箱拒绝，或已有存活的消费运行）：写明没有开始、任务仍在队列里，**不写“解析完成”**；
///   被拒的原因是产品位置在沙箱挡不住的卷上时列出位置名。原因与修复建议在 stderr，这里不重复；
/// - 其余：一行计数（处理、成功、失败、暂不支持、等待条件，有截断时加上）、沙箱等级（降级时标注）与操作 ID；
///   有失败时一行失败原因的计数；因 `--limit` 停下且队列不空时提醒再运行一次。
fn parse_summary(summary: &ParseSummary) -> String {
    let mut out = String::new();
    if summary.parse_unavailable {
        out.push_str(&format!(
            "解析没有开始（{}）：沙箱不可用，任务留在队列里（运行 clairmap doctor 查看原因与修复建议）\n",
            trigger_label(&summary.trigger)
        ));
        if !summary.unprotected_locations.is_empty() {
            let locations: Vec<&str> = summary
                .unprotected_locations
                .iter()
                .map(|location| product_location_label(*location))
                .collect();
            out.push_str(&format!(
                "  产品自己的位置在沙箱挡不住的卷上：{}\n",
                locations.join("、")
            ));
        }
        return out;
    }
    if summary.conflict {
        out.push_str(&format!(
            "解析没有开始（{}）：本项目已有解析运行在进行，任务留在队列里，由它或之后的解析处理（clairmap parse status 查看队列）\n",
            trigger_label(&summary.trigger)
        ));
        return out;
    }
    out.push_str(&format!(
        "解析完成（{}）：处理 {} 个任务，成功 {}，失败 {}，暂不支持 {}，等待条件 {}",
        trigger_label(&summary.trigger),
        summary.taken,
        summary.done,
        summary.failed,
        summary.unsupported,
        summary.blocked
    ));
    if summary.truncated > 0 {
        out.push_str(&format!("，截断 {}", summary.truncated));
    }
    // 切片 5：暂缓的任务与已展开的子文件（为 0 时不写）。
    if summary.held > 0 {
        out.push_str(&format!("，暂缓 {}", summary.held));
    }
    if summary.children_published > 0 {
        out.push_str(&format!("，展开子文件 {}", summary.children_published));
    }
    out.push_str(&format!(
        "；沙箱等级 {}{}",
        summary.sandbox_level,
        if summary.degraded { "（降级）" } else { "" }
    ));
    out.push_str(&format!("；操作 {}", summary.op_id));
    out.push('\n');
    // 耗时估算（D62 第 3 点）：队列里还有任务或有树超过了提醒阈值时给一行。
    if let Some(estimate) = &summary.estimate
        && (estimate.remaining_secs > 0 || estimate.long_trees > 0)
    {
        let basis = match estimate.basis.as_str() {
            "measured" => "按本机速度".to_string(),
            "builtin" => "按随包初值".to_string(),
            other => safe_display(other),
        };
        out.push_str(&format!(
            "  预计还要 {}（{basis}）",
            duration_text(estimate.remaining_secs)
        ));
        if estimate.long_trees > 0 {
            out.push_str(&format!(
                "；本次有 {} 棵树超过了提醒阈值",
                estimate.long_trees
            ));
        }
        out.push('\n');
    }
    if !summary.failures.is_empty() {
        let mut reasons: Vec<(&String, &u64)> = summary.failures.iter().collect();
        reasons.sort();
        out.push_str(&format!(
            "  失败原因：{}\n",
            reasons
                .iter()
                .map(|(reason, count)| format!("{} {count}", safe_display(reason)))
                .collect::<Vec<_>>()
                .join("，")
        ));
    }
    if summary.limit_reached {
        out.push_str("  达到 --limit 的数量，队列里还有任务；再运行一次继续。\n");
    }
    out
}

/// `parse status` 的文本输出。
fn parse_status(status: &ParseStatus) -> String {
    let mut out = String::new();
    if status.tasks.is_empty() {
        out.push_str("队列为空：没有解析任务。\n");
    } else {
        let labels: &[(&str, &str)] = &[
            ("queued", "排队"),
            ("running", "进行中"),
            ("done", "成功"),
            ("failed", "失败"),
            ("unsupported", "暂不支持"),
            ("blocked", "等待条件"),
            ("held", "暂缓"),
        ];
        let parts: Vec<String> = labels
            .iter()
            .filter_map(|(state, label)| {
                status
                    .tasks
                    .iter()
                    .find(|task| task.state == *state)
                    .map(|task| format!("{label} {}", task.count))
            })
            .collect();
        out.push_str(&format!("解析队列：{}\n", parts.join("，")));
    }
    // 切片 5 的三个计数（D62 第 1、3 点，D63 第 5 点）：为 0 时不写。
    if status.awaiting_credentials > 0 {
        out.push_str(&format!(
            "等待口令的任务：{} 个（clairmap password add 加入口令后接着解析）\n",
            status.awaiting_credentials
        ));
    }
    if status.over_limit > 0 {
        out.push_str(&format!(
            "超出安全上限的任务：{} 个（不会再自动重试）\n",
            status.over_limit
        ));
    }
    if status.held > 0 {
        out.push_str(&format!(
            "已暂缓的任务：{} 个（clairmap parse run --resume-held 接着处理）\n",
            status.held
        ));
    }
    if !status.failures.is_empty() {
        out.push_str(&format!(
            "失败原因：{}\n",
            status
                .failures
                .iter()
                .map(|item| format!("{} {}", safe_display(&item.reason), item.count))
                .collect::<Vec<_>>()
                .join("，")
        ));
    }
    if status.running {
        out.push_str("有一个解析运行正在进行。\n");
    }
    if let Some(failed) = &status.failed {
        if failed.items.is_empty() {
            out.push_str("没有失败的文档。\n");
        }
        for item in &failed.items {
            out.push_str(&format!(
                "{}  {}  代次 {}  尝试 {}{}\n",
                safe_display(&item.document_id),
                match item.state.as_str() {
                    "failed" => "失败",
                    "unsupported" => "暂不支持",
                    "blocked" => "等待条件",
                    "held" => "已暂缓",
                    other => other,
                },
                item.generation,
                item.attempts,
                item.reason
                    .as_deref()
                    .map(|reason| format!("  原因 {}", safe_display(reason)))
                    .unwrap_or_default()
            ));
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// 进度（PLT-018：stderr 为终端且没有 --quiet 时单行刷新）
// ---------------------------------------------------------------------------------------------

/// 导入开始时提示一次：随时可以中断，重跑同一条命令即续导。
pub(crate) const PROGRESS_START_HINT: &str =
    "导入已开始。可以随时中断（Ctrl-C），重跑同一条命令即可从中断处续导。";
/// 解析阶段开始时提示一次（`parse run`、`doc reparse`，以及导入、随手记之后接着解析的那一段）：随时可以中断，已完成的
/// 结果保留，其余任务留在队列里（sandbox.md 第 14.4 节：M1 没有取消机制，中断等于进程被杀，任务由启动恢复回到队列）。
pub(crate) const PARSE_START_HINT: &str = "解析已开始。可以随时中断（Ctrl-C）：已完成的解析结果保留，其余任务留在队列里，之后导入、随手记或运行 parse run 时接着解析。";

/// 语义分析开始时提示一次（`llm run`、`llm queue-resume`）：随时可以中断，已完成的块保留，未完成的任务留在队列里
/// （LLM-009；ADR-0041 D111）。
pub(crate) const LLM_START_HINT: &str = "语义分析已开始。可以随时中断（Ctrl-C）：已完成的块的结果保留，未完成的任务留在队列里，运行 llm queue-resume 接着处理。";

/// 进度的单行文本：只有计数，没有路径与名称。
pub(crate) fn progress_line(event: &ProgressEvent) -> String {
    // 语义分析（ADR-0041 D111）：当前任务的块数与按测得速度估算的剩余时间。
    if let ProgressPhase::Analyzing {
        total,
        remaining_secs,
    } = event.phase
    {
        let mut text = format!("正在语义分析：已处理 {} / {} 块", event.completed, total);
        if remaining_secs > 0 {
            text.push_str(&format!("，预计还要 {}", duration_text(remaining_secs)));
        }
        return text;
    }
    // 解析阶段（ADR-0035 D55 第 7 点、D68 第 6 点）：任务数（已知总数随展开增长）与估算的剩余时间，没有字节数与卡住的文件。
    if let ProgressPhase::Parsing {
        total,
        remaining_secs,
    } = event.phase
    {
        let mut text = match total {
            Some(total) => format!(
                "正在解析：已处理 {} / 已知 {} 个文档",
                event.completed, total
            ),
            None => format!("正在解析：已处理 {} 个文档", event.completed),
        };
        if remaining_secs > 0 {
            text.push_str(&format!("，预计还要 {}", duration_text(remaining_secs)));
        }
        return text;
    }
    let action = match event.phase {
        ProgressPhase::Scanning => "正在扫描与读取",
        ProgressPhase::Resuming { .. } => "续导中",
        ProgressPhase::Importing => "正在导入",
        ProgressPhase::Finishing => "正在收尾",
        ProgressPhase::Parsing { .. } | ProgressPhase::Analyzing { .. } => {
            unreachable!("上面已处理")
        }
    };
    let mut text = format!(
        "{action}：已发现 {} 个文件，已处理 {}，已读取 {}",
        event.files_seen,
        event.completed,
        bytes_text(event.bytes_done)
    );
    if event.stalled > 0 {
        text.push_str(&format!(
            "；有 {} 个文件超过 60 秒没有读到数据（网络盘或设备可能卡住了）",
            event.stalled
        ));
    }
    text
}

/// 续导的提示行：从上次中断的批次继续。
pub(crate) fn resume_line(done: u64) -> String {
    format!("继续上次中断的批次：已确认完成 {done} 项，这些不会重读。")
}

// ---------------------------------------------------------------------------------------------
// 日志命令（LOG-007、LOG-002）：事件里只有 ID、枚举与计数，仍一律经 safe_display（库被改过时也不让控制字符进终端）
// ---------------------------------------------------------------------------------------------

fn outcome_text(outcome: &str) -> String {
    match outcome {
        "success" => "成功".to_string(),
        "failure" => "失败".to_string(),
        "denied" => "被拒绝".to_string(),
        other => safe_display(other),
    }
}

fn chain_issue_text(issue: ChainIssue) -> &'static str {
    match issue {
        ChainIssue::KeyUnavailable => "项目密钥文件不可用",
        ChainIssue::Integrity => "库打不开：密钥不对或文件已损坏",
        ChainIssue::Busy => "库被其他进程占用",
        ChainIssue::CannotOpen => "库文件不存在或无法打开",
        ChainIssue::Other => "其他原因",
    }
}

fn break_reason_text(reason: LogBreakReason) -> &'static str {
    match reason {
        LogBreakReason::SeqGap => "序号不连续（有事件被删除或插入）",
        LogBreakReason::PrevHashMismatch => "prev_hash 与上一条不一致",
        LogBreakReason::HashMismatch => "哈希不符（内容被改动）",
        LogBreakReason::MalformedRow => "这一行无法还原为事件",
        LogBreakReason::HeadMismatch => "链头与最后一条不一致（尾部被截断或链头被改动）",
        LogBreakReason::HeadCheckpointMismatch => "链头记录的检查点序号不符",
        LogBreakReason::CheckpointMalformed => "检查点内容不合规",
        LogBreakReason::CheckpointRange => "检查点的覆盖范围不对",
        LogBreakReason::CheckpointForeignKey => "检查点的签名密钥不是本机设备",
        LogBreakReason::CheckpointBadSignature => "检查点签名无效",
    }
}

fn log_query(result: &LogQueryResult) -> String {
    let mut text = match (result.range, &result.project_id) {
        (LogRange::Project, Some(id)) => format!("范围：项目 {}\n", safe_display(id)),
        (LogRange::Project, None) => "范围：当前项目\n".to_string(),
        (LogRange::Global, _) => "范围：全局链\n".to_string(),
        (LogRange::All, _) => "范围：全局链与全部可读项目的链\n".to_string(),
    };
    let order = if result.oldest_first {
        "最早的在前"
    } else {
        "最新的在前"
    };
    if result.events.is_empty() {
        text.push_str(&format!(
            "共 {} 条符合条件；本页（从第 {} 条起）没有事件。\n",
            result.total,
            u64::from(result.offset) + 1
        ));
    } else {
        let first = u64::from(result.offset) + 1;
        let last = u64::from(result.offset) + result.events.len() as u64;
        text.push_str(&format!(
            "共 {} 条符合条件，显示第 {first}–{last} 条（{order}）：\n",
            result.total
        ));
    }
    for event in &result.events {
        let mut line = format!(
            "  {}  {} #{}  {}  {}  {}",
            safe_display(&event.time),
            safe_display(&event.scope),
            event.seq,
            safe_display(&event.action),
            outcome_text(&event.outcome),
            safe_display(&event.via)
        );
        if let Some(target) = &event.target {
            line.push_str(&format!("  对象 {}", safe_display(target)));
        }
        if !event.detail.is_null() {
            line.push_str(&format!("  {}", safe_display(&event.detail.to_string())));
        }
        line.push('\n');
        text.push_str(&line);
    }
    let shown = u64::from(result.offset) + result.events.len() as u64;
    if shown < result.total {
        text.push_str(&format!(
            "还有 {} 条：加 --offset {shown} 查看下一页。\n",
            result.total - shown
        ));
    }
    if !result.skipped.is_empty() {
        text.push_str("没能读取的链：\n");
        for chain in &result.skipped {
            text.push_str(&format!(
                "  {}：{}\n",
                safe_display(&chain.scope),
                chain_issue_text(chain.reason)
            ));
        }
    }
    text
}

fn log_verify(report: &LogVerifyReport) -> String {
    let mut text = format!("本机设备指纹：{}\n", safe_display(&report.device_key_id));
    for chain in &report.chains {
        let scope = safe_display(&chain.scope);
        let line = match chain.status {
            ChainStatus::Unreadable => format!(
                "{scope}：打不开（{}）",
                chain.issue.map_or("其他原因", chain_issue_text)
            ),
            status => {
                let head = match (status, chain.first_break) {
                    (ChainStatus::Broken, Some(found)) => format!(
                        "有断点，第 {} 条：{}",
                        found.seq,
                        break_reason_text(found.reason)
                    ),
                    (ChainStatus::Broken, None) => "有断点".to_string(),
                    _ => "完整".to_string(),
                };
                let checkpoints = if chain.checkpoints == 0 {
                    "还没有检查点，事件只受哈希链保护".to_string()
                } else {
                    format!(
                        "检查点 {} 个，最后一个检查点之后 {} 条",
                        chain.checkpoints, chain.events_after_checkpoint
                    )
                };
                format!("{scope}：{head}；事件 {} 条，{checkpoints}", chain.events)
            }
        };
        text.push_str(&line);
        text.push('\n');
    }
    let summary = &report.summary;
    text.push_str(&format!(
        "汇总：校验 {} 条链，完整 {}，有断点 {}，打不开 {}",
        summary.chains, summary.intact, summary.broken, summary.unreadable
    ));
    if summary.without_checkpoint > 0 {
        text.push_str(&format!(
            "；其中 {} 条完整的链还没有检查点（不算失败）",
            summary.without_checkpoint
        ));
    }
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::system::DoctorSummary;

    use super::*;

    fn location(path: &str, source: PathSource, exists: bool) -> LocationInfo {
        LocationInfo {
            path: path.to_string(),
            source,
            exists,
        }
    }

    fn report(findings: Vec<DoctorFinding>) -> DoctorReport {
        let count = |level| findings.iter().filter(|f| f.level == level).count() as u32;
        DoctorReport {
            product: "clairmap".into(),
            version: "0.0.0".into(),
            platform: "linux-x86_64".into(),
            key_dir: location("/home/lin/.clairmap", PathSource::Default, false),
            master_key: FileInfo {
                path: "/home/lin/.clairmap/master.key".into(),
                exists: false,
            },
            data_dir: location("/srv/clairmap", PathSource::Environment, true),
            summary: DoctorSummary {
                errors: count(FindingLevel::Error),
                warnings: count(FindingLevel::Warning),
                infos: count(FindingLevel::Info),
            },
            findings,
            sandbox: None,
            ocr: None,
            ocr_cache: None,
        }
    }

    #[test]
    fn plt_011_doctor_text_lists_locations_findings_and_fixes() {
        let text = doctor(&report(vec![
            DoctorFinding {
                code: "MASTER_KEY_LOST".into(),
                level: FindingLevel::Error,
                message: "找不到主密钥文件".into(),
                fix: Some("导入备份".into()),
                path: Some("/home/lin/.clairmap/master.key".into()),
            },
            DoctorFinding {
                code: "NOT_INITIALIZED".into(),
                level: FindingLevel::Info,
                message: "尚未初始化".into(),
                fix: None,
                path: None,
            },
        ]));
        assert!(
            text.contains("密钥目录：/home/lin/.clairmap（默认位置；尚不存在）"),
            "{text}"
        );
        assert!(
            text.contains("数据目录：/srv/clairmap（环境变量；已存在）"),
            "{text}"
        );
        assert!(text.contains("发现 1 个错误、0 个警告、1 条提示"), "{text}");
        assert!(
            text.contains("[错误] MASTER_KEY_LOST：找不到主密钥文件"),
            "{text}"
        );
        assert!(text.contains("修复：导入备份"), "{text}");
        assert!(text.contains("[提示] NOT_INITIALIZED"), "{text}");
    }

    #[test]
    fn plt_011_doctor_text_says_so_when_nothing_is_wrong() {
        let text = doctor(&report(Vec::new()));
        assert!(text.contains("未发现问题"), "{text}");
    }

    #[test]
    fn plt_007_key_path_text_shows_both_paths() {
        let text = key_path(&KeyPathInfo {
            key_dir: location("D:\\keys", PathSource::Argument, true),
            master_key: FileInfo {
                path: "D:\\keys\\master.key".into(),
                exists: true,
            },
        });
        assert_eq!(
            text,
            "密钥目录：D:\\keys（命令参数；已存在）\n主密钥文件：D:\\keys\\master.key（已存在）\n"
        );
    }

    /// `init` 的 WER 排除登记一步（sandbox.md 第 15.1 节）：步骤名与各结果都有说法；“补齐”不误说成收紧权限。
    #[test]
    fn sbx_002_init_text_names_the_wer_exclusion_step_and_every_status() {
        assert_eq!(
            step_label(InitStep::WerExclusion),
            "崩溃报告排除登记（WER）"
        );
        for status in [
            InitStatus::Created,
            InitStatus::Existing,
            InitStatus::Recovered,
            InitStatus::Repaired,
            InitStatus::Skipped,
            InitStatus::Failed,
        ] {
            assert!(!status_label(InitStep::WerExclusion, status).is_empty());
        }
        assert_eq!(
            status_label(InitStep::WerExclusion, InitStatus::Repaired),
            "补齐了缺少的登记"
        );
        assert!(status_label(InitStep::MasterKey, InitStatus::Repaired).contains("收紧"));
        assert!(status_label(InitStep::WerExclusion, InitStatus::Failed).contains("clairmap init"));
    }

    /// `init` 的 `runtime_acl` 一步（sandbox.md 第 3.3、15.1 节）：步骤名与各结果都有说法；“补齐”不误说成收紧权限；
    /// 失败时指向以管理员身份运行 `clairmap init`。
    // REQ: SBX-001
    #[test]
    fn sbx_001_init_text_names_the_runtime_acl_step_and_every_status() {
        assert_eq!(step_label(InitStep::RuntimeAcl), "运行时目录的沙箱授权");
        for status in [
            InitStatus::Created,
            InitStatus::Existing,
            InitStatus::Recovered,
            InitStatus::Repaired,
            InitStatus::Skipped,
            InitStatus::Failed,
        ] {
            assert!(!status_label(InitStep::RuntimeAcl, status).is_empty());
        }
        assert!(!status_label(InitStep::RuntimeAcl, InitStatus::Repaired).contains("收紧"));
        let failed = status_label(InitStep::RuntimeAcl, InitStatus::Failed);
        assert!(
            failed.contains("clairmap init") && failed.contains("管理员"),
            "{failed}"
        );
        assert!(failed.contains("当前用户能修改的目录"), "{failed}");
    }

    #[test]
    fn plt_005_init_text_lists_each_step_and_the_ids() {
        let report = InitReport {
            changed: true,
            key_dir: location("D:\\keys", PathSource::Argument, true),
            master_key: FileInfo {
                path: "D:\\keys\\master.key".into(),
                exists: true,
            },
            data_dir: location("D:\\data", PathSource::Default, true),
            client_id: "01900000-0000-7000-8000-000000000000".into(),
            default_project_id: "01900000-0000-7000-8000-000000000001".into(),
            steps: vec![
                clairmap_contracts::system::InitStepResult {
                    step: InitStep::MasterKey,
                    status: InitStatus::Created,
                },
                clairmap_contracts::system::InitStepResult {
                    step: InitStep::DefaultProject,
                    status: InitStatus::Recovered,
                },
            ],
            recovered_projects: 1,
            warnings: vec![clairmap_contracts::system::LocationWarning {
                code: "NO_ACL_SUPPORT".into(),
                message: "密钥目录 D:\\keys 所在的卷不支持访问控制".into(),
            }],
        };
        let text = init(&report);
        assert!(text.starts_with("初始化完成：\n"), "{text}");
        assert!(
            !text.contains("NO_ACL_SUPPORT") && !text.contains("不支持访问控制"),
            "存放位置的提醒走 stderr 的一次性提示，文本输出里不重复：{text}"
        );
        assert!(text.contains("  主密钥：新建"), "{text}");
        assert!(
            text.contains("  默认项目：上次中断留下了半成品，已补齐"),
            "{text}"
        );
        assert!(text.contains("启动恢复：处理了 1 个"), "{text}");
        assert!(
            text.contains("客户端 ID：01900000-0000-7000-8000-000000000000"),
            "{text}"
        );
        assert!(
            text.contains("默认项目 ID：01900000-0000-7000-8000-000000000001"),
            "{text}"
        );
        assert!(
            text.contains("主密钥文件：D:\\keys\\master.key（已存在）"),
            "{text}"
        );

        let idle = init(&InitReport {
            changed: false,
            steps: Vec::new(),
            recovered_projects: 0,
            ..report
        });
        assert!(idle.starts_with("已初始化，没有需要补齐的内容"), "{idle}");
        assert!(!idle.contains("启动恢复"));
    }

    #[test]
    fn sec_002_init_text_says_when_the_key_dir_permissions_were_tightened() {
        let report = InitReport {
            changed: true,
            key_dir: location("D:\\keys", PathSource::Argument, true),
            master_key: FileInfo {
                path: "D:\\keys\\master.key".into(),
                exists: true,
            },
            data_dir: location("D:\\data", PathSource::Default, true),
            client_id: "01900000-0000-7000-8000-000000000000".into(),
            default_project_id: "01900000-0000-7000-8000-000000000001".into(),
            steps: vec![clairmap_contracts::system::InitStepResult {
                step: InitStep::MasterKey,
                status: InitStatus::Repaired,
            }],
            recovered_projects: 0,
            warnings: Vec::new(),
        };
        let text = init(&report);
        assert!(
            text.contains(
                "  主密钥：访问权限不符合要求，已收紧为只有当前用户可访问（没有放宽任何权限）"
            ),
            "{text}"
        );
    }

    #[test]
    fn plt_006_client_info_text_shows_id_fingerprint_and_public_keys_only() {
        let text = client_info(&ClientInfo {
            client_id: "01900000-0000-7000-8000-000000000000".into(),
            created_at: "2026-11-30T00:00:00.000Z".into(),
            suite: clairmap_contracts::keystore::CipherSuite::StdV1,
            fingerprint: "ab".repeat(32),
            signing_public_key: "c2lnbg==".into(),
            agreement_public_key: "YWdyZWU=".into(),
        });
        assert!(
            text.contains("客户端 ID：01900000-0000-7000-8000-000000000000"),
            "{text}"
        );
        assert!(text.contains("算法套件：std-v1"), "{text}");
        assert!(
            text.contains(&format!("设备指纹：{}", "ab".repeat(32))),
            "{text}"
        );
        assert!(text.contains("签名公钥：c2lnbg=="), "{text}");
        assert_eq!(text.lines().count(), 6);
    }

    #[test]
    fn arc_007_every_engine_command_has_a_text_renderer() {
        for spec in clairmap_core::commands::registry() {
            if spec.is_engine() {
                assert!(
                    RENDERERS.iter().any(|(name, _)| *name == spec.name),
                    "命令 {} 没有文本渲染函数（render::RENDERERS）",
                    spec.name
                );
            }
        }
    }

    #[test]
    fn arc_007_unknown_or_malformed_data_falls_back_to_json() {
        let data = serde_json::json!({ "x": 1 });
        assert!(text("no.such", &data).contains("\"x\": 1"));
        assert!(text("doctor", &data).contains("\"x\": 1"));
    }

    fn summary(
        id: &str,
        current: bool,
        is_default: bool,
        names: Option<(&str, &str)>,
    ) -> ProjectSummary {
        ProjectSummary {
            id: id.to_string(),
            status: ProjectStatus::Active,
            is_default,
            current,
            company_name: names.map(|(company, _)| company.to_string()),
            short_name: names.map(|(_, short)| short.to_string()),
            project_name: names.map(|(_, short)| short.to_string()),
            uscc: None,
            project_type: None,
        }
    }

    #[test]
    fn prj_004_project_list_text_marks_the_current_project_its_source_and_the_default() {
        let list = ProjectList {
            current_id: Some("01900000-0000-7000-8000-000000000002".into()),
            current_source: Some(ProjectSource::Context),
            projects: vec![
                summary("01900000-0000-7000-8000-000000000001", false, true, None),
                summary(
                    "01900000-0000-7000-8000-000000000002",
                    true,
                    false,
                    Some(("临澜示例科技有限公司", "临澜科技")),
                ),
                ProjectSummary {
                    status: ProjectStatus::Archived,
                    ..summary(
                        "01900000-0000-7000-8000-000000000003",
                        false,
                        false,
                        Some(("甲公司", "甲")),
                    )
                },
            ],
            destroyed: vec![DestroyedProject {
                project_id: "01900000-0000-7000-8000-000000000009".into(),
                destroyed_at: "2026-11-30T00:00:00.000Z".into(),
                objects: 2,
                files: 5,
                bytes: 4096,
                manifest_digest: Some("ab".repeat(32)),
                name_digest: Some("cd".repeat(32)),
            }],
        };
        let text = project_list(&list);
        assert!(
            text.starts_with(
                "当前项目：01900000-0000-7000-8000-000000000002（project use 设定）\n"
            ),
            "{text}"
        );
        assert!(text.contains("共 3 个项目（* 为当前项目）"), "{text}");
        assert!(
            text.contains(
                "  * 01900000-0000-7000-8000-000000000002  临澜科技 · 临澜示例科技有限公司"
            ),
            "{text}"
        );
        assert!(
            text.contains(
                "    01900000-0000-7000-8000-000000000001  默认项目（尚未填写公司信息）  [默认项目]"
            ),
            "{text}"
        );
        assert!(text.contains("[已归档（只读）]"), "{text}");
        // 销毁记录：只有 ID、时间、计数与清单摘要的前 16 位，没有名称摘要。
        assert!(text.contains("销毁记录（1 条，不含名称）"), "{text}");
        assert!(text.contains("2 个对象、5 个文件、4096 字节"), "{text}");
        assert!(
            text.contains(&format!("清单摘要 {}", "ab".repeat(8))),
            "{text}"
        );
        assert!(!text.contains(&"cd".repeat(8)), "{text}");
    }

    #[test]
    fn prj_005_project_detail_text_lists_filled_attributes_only() {
        let detail = ProjectDetail {
            id: "01900000-0000-7000-8000-000000000001".into(),
            status: ProjectStatus::Active,
            is_default: false,
            current: true,
            company_name: Some("临澜示例科技有限公司".into()),
            short_name: Some("临澜科技".into()),
            english_name: None,
            project_name: Some("临澜科技".into()),
            uscc: Some("91350100M000100Y43".into()),
            project_type: None,
            period_start: Some("2026-03-01".into()),
            period_end: None,
            authorization: None,
            remark: Some("第一行\n第二行".into()),
            aliases: vec!["临澜".into(), "Linlan".into()],
            tags: vec!["红队".into()],
            created_at: "2026-11-30T00:00:00.000Z".into(),
            updated_at: None,
            config: Vec::new(),
        };
        let text = project_detail(&detail);
        for expected in [
            "项目 ID：01900000-0000-7000-8000-000000000001",
            "状态：可用；当前项目",
            "公司全称：临澜示例科技有限公司",
            "统一社会信用代码：91350100M000100Y43",
            "起始日期：2026-03-01",
            "别名：临澜、Linlan",
            "标签：红队",
            "备注：第一行\n第二行",
            "创建时间：2026-11-30T00:00:00.000Z",
        ] {
            assert!(text.contains(expected), "缺少 {expected:?}：{text}");
        }
        for absent in [
            "英文名称",
            "项目类型",
            "结束日期",
            "授权依据",
            "修改时间",
            "默认项目",
        ] {
            assert!(!text.contains(absent), "不应出现 {absent}：{text}");
        }
    }

    #[test]
    fn sec_011_delete_text_reports_counts_and_no_names() {
        let text = project_delete(&DestroyedProject {
            project_id: "01900000-0000-7000-8000-000000000001".into(),
            destroyed_at: "2026-11-30T00:00:00.000Z".into(),
            objects: 2,
            files: 5,
            bytes: 4096,
            manifest_digest: None,
            name_digest: None,
        });
        assert!(
            text.starts_with(
                "已彻底删除项目 01900000-0000-7000-8000-000000000001：项目密钥已销毁，2 个加密对象"
            ),
            "{text}"
        );
        assert!(text.contains("不含名称"), "{text}");
    }

    #[test]
    fn arc_013_config_text_shows_value_source_type_and_choices() {
        // `sandbox.min_level` 只认全局文件：没有环境变量，缺省 L1（规范 sandbox.md 第 5.5 节）。
        let entry = ConfigEntry {
            key: "sandbox.min_level".into(),
            value: serde_json::json!("L2"),
            source: ConfigSource::Global,
            env_var: None,
            is_set: true,
            value_type: ConfigValueType::Choice,
            choices: vec!["L0".into(), "L1".into(), "L2".into(), "L3".into()],
            description: "最低沙箱等级".into(),
        };
        let text = config_entry(&entry);
        assert!(
            text.starts_with("sandbox.min_level = L2（已设置）\n"),
            "{text}"
        );
        assert!(text.contains("类型：枚举（L0、L1、L2、L3）"), "{text}");
        assert!(!text.contains("环境变量："), "{text}");
        let unset = ConfigEntry {
            value: serde_json::json!("L1"),
            source: ConfigSource::Default,
            is_set: false,
            ..entry.clone()
        };
        assert!(config_entry(&unset).starts_with("sandbox.min_level = L1（缺省值）\n"));
        // 有环境变量的键列出变量名；没有缺省值的键显示“未设置”。
        let memory = ConfigEntry {
            key: "sandbox.memory_mb".into(),
            value: serde_json::json!(2048),
            source: ConfigSource::Default,
            env_var: Some("CLAIRMAP_SANDBOX_MEMORY_MB".into()),
            is_set: false,
            value_type: ConfigValueType::Integer,
            choices: Vec::new(),
            description: "单个 worker 的提交内存上限".into(),
        };
        let text = config_entry(&memory);
        assert!(
            text.starts_with("sandbox.memory_mb = 2048（缺省值）\n"),
            "{text}"
        );
        assert!(
            text.contains("环境变量：CLAIRMAP_SANDBOX_MEMORY_MB"),
            "{text}"
        );
        let threads = ConfigEntry {
            key: "import.io_threads".into(),
            value: Value::Null,
            env_var: Some("CLAIRMAP_IMPORT_IO_THREADS".into()),
            ..memory.clone()
        };
        assert!(config_entry(&threads).starts_with("import.io_threads = （未设置）（缺省值）\n"));
        let list = config_list(&ConfigList {
            path: "D:\\data\\config.toml".into(),
            exists: false,
            entries: vec![entry, unset, threads],
        });
        assert!(
            list.starts_with("配置文件：D:\\data\\config.toml（不存在，全部取缺省值）\n"),
            "{list}"
        );
        assert!(
            list.contains("  sandbox.min_level = L2  [已设置]"),
            "{list}"
        );
        assert!(list.contains("  sandbox.min_level = L1  [缺省]"), "{list}");
        assert!(
            list.contains("  import.io_threads = （未设置）  [缺省]"),
            "{list}"
        );
        let changed = config_change(&ConfigChangeResult {
            entry: ConfigEntry {
                key: "ocr.enabled".into(),
                value: serde_json::json!(false),
                source: ConfigSource::Global,
                env_var: None,
                is_set: true,
                value_type: ConfigValueType::Boolean,
                choices: Vec::new(),
                description: "OCR".into(),
            },
            changed: false,
        });
        assert!(
            changed.starts_with("没有变化：\nocr.enabled = false（已设置）\n"),
            "{changed}"
        );
    }

    // REQ: LOG-007
    #[test]
    fn log_007_query_text_lists_events_with_paging_hints_and_escapes_tampered_values() {
        use clairmap_contracts::log_cmd::{LogEntry, SkippedChain};
        let event = |seq: u64, target: &str| LogEntry {
            scope: "global".into(),
            seq,
            time: "2026-12-01T08:00:00.000Z".into(),
            client_id: "0190aaaa-0000-7000-8000-0000000000c1".into(),
            project_id: None,
            via: "cli".into(),
            action: "config_change".into(),
            outcome: "success".into(),
            target: Some(target.into()),
            detail: serde_json::json!({ "key": "import.on_duplicate" }),
        };
        let text = log_query(&LogQueryResult {
            range: LogRange::All,
            project_id: None,
            total: 5,
            offset: 0,
            limit: 2,
            oldest_first: false,
            events: vec![event(2, "a"), event(1, "evil\u{1b}[2J")],
            skipped: vec![SkippedChain {
                scope: "project:0190aaaa-0000-7000-8000-0000000000b1".into(),
                reason: ChainIssue::KeyUnavailable,
            }],
        });
        assert!(
            text.contains("共 5 条符合条件，显示第 1–2 条（最新的在前）"),
            "{text}"
        );
        assert!(
            text.contains("global #2  config_change  成功  cli  对象 a"),
            "{text}"
        );
        assert!(text.contains("加 --offset 2 查看下一页"), "{text}");
        assert!(text.contains("项目密钥文件不可用"), "{text}");
        assert!(!text.contains('\u{1b}'), "控制字符被转义：{text:?}");
    }

    // REQ: LOG-002
    #[test]
    fn log_002_verify_text_names_the_break_and_marks_chains_without_checkpoints() {
        use clairmap_contracts::log_cmd::{
            BreakReason, ChainBreakInfo, ChainVerification, LogVerifySummary,
        };
        let text = log_verify(&LogVerifyReport {
            device_key_id: "a".repeat(64),
            chains: vec![
                ChainVerification {
                    scope: "global".into(),
                    status: ChainStatus::Intact,
                    events: 10,
                    checkpoints: 0,
                    events_after_checkpoint: 10,
                    first_break: None,
                    issue: None,
                },
                ChainVerification {
                    scope: "project:p1".into(),
                    status: ChainStatus::Broken,
                    events: 2000,
                    checkpoints: 2,
                    events_after_checkpoint: 3,
                    first_break: Some(ChainBreakInfo {
                        seq: 1001,
                        reason: BreakReason::CheckpointBadSignature,
                    }),
                    issue: None,
                },
            ],
            summary: LogVerifySummary {
                chains: 2,
                intact: 1,
                broken: 1,
                unreadable: 0,
                without_checkpoint: 1,
            },
        });
        assert!(
            text.contains("global：完整；事件 10 条，还没有检查点"),
            "{text}"
        );
        assert!(
            text.contains(
                "project:p1：有断点，第 1001 条：检查点签名无效；事件 2000 条，检查点 2 个，最后一个检查点之后 3 条"
            ),
            "{text}"
        );
        assert!(
            text.contains("其中 1 条完整的链还没有检查点（不算失败）"),
            "{text}"
        );
    }

    #[test]
    fn arc_013_config_text_names_the_environment_and_project_layers() {
        let entry = ConfigEntry {
            key: "import.on_duplicate".into(),
            value: serde_json::json!("remind"),
            source: ConfigSource::Environment,
            env_var: Some("CLAIRMAP_IMPORT_ON_DUPLICATE".into()),
            is_set: true,
            value_type: ConfigValueType::Choice,
            choices: vec!["append".into(), "remind".into()],
            description: "重复处理".into(),
        };
        assert!(
            config_entry(&entry).starts_with(
                "import.on_duplicate = remind（来自环境变量 CLAIRMAP_IMPORT_ON_DUPLICATE）\n"
            ),
            "{}",
            config_entry(&entry)
        );
        let project = ConfigEntry {
            source: ConfigSource::Project,
            ..entry.clone()
        };
        let list = config_list(&ConfigList {
            path: "config.toml".into(),
            exists: true,
            entries: vec![entry.clone(), project.clone()],
        });
        assert!(
            list.contains("  import.on_duplicate = remind  [环境变量]"),
            "{list}"
        );
        assert!(
            list.contains("  import.on_duplicate = remind  [项目层]"),
            "{list}"
        );
        let changed = project_config_change(&ProjectConfigChangeResult {
            project_id: "01900000-0000-7000-8000-000000000001".into(),
            key: "import.on_duplicate".into(),
            project_value: Some(serde_json::json!("remind")),
            entry: Some(project.clone()),
            changed: true,
        });
        assert!(
            changed.starts_with(
                "已修改项目 01900000-0000-7000-8000-000000000001 的项目层配置：\n项目层：import.on_duplicate = remind\n在这个项目里生效：import.on_duplicate = remind（来自项目层）\n"
            ),
            "{changed}"
        );
        let removed = project_config_change(&ProjectConfigChangeResult {
            project_id: "01900000-0000-7000-8000-000000000001".into(),
            key: "import.on_duplicate".into(),
            project_value: None,
            entry: Some(project),
            changed: false,
        });
        assert!(
            removed.contains("没有变化")
                && removed.contains("项目层：import.on_duplicate 没有设置"),
            "{removed}"
        );
        // 删除的是本程序不认识的键（更新版本写入的行）：没有生效值，照样说清楚删的是哪个键。
        let unknown = project_config_change(&ProjectConfigChangeResult {
            project_id: "01900000-0000-7000-8000-000000000001".into(),
            key: "import.future_key".into(),
            project_value: None,
            entry: None,
            changed: true,
        });
        assert!(
            unknown.contains("项目层：import.future_key 没有设置")
                && unknown.contains("不是本程序认识的配置键"),
            "{unknown}"
        );

        // 配置文件不存在、但有键来自环境变量：抬头不说“全部取缺省值”，不与下面的来源层矛盾。
        let missing = config_list(&ConfigList {
            path: "config.toml".into(),
            exists: false,
            entries: vec![entry.clone()],
        });
        assert!(
            missing
                .starts_with("配置文件：config.toml（不存在；没有被环境变量设置的键取缺省值）\n"),
            "{missing}"
        );
        assert!(!missing.contains("全部取缺省值"), "{missing}");
        let defaults = config_list(&ConfigList {
            path: "config.toml".into(),
            exists: false,
            entries: vec![ConfigEntry {
                source: ConfigSource::Default,
                ..entry
            }],
        });
        assert!(
            defaults.starts_with("配置文件：config.toml（不存在，全部取缺省值）\n"),
            "{defaults}"
        );
    }

    #[test]
    fn arc_013_project_detail_lists_project_layer_config_with_escaped_values() {
        let detail = ProjectDetail {
            id: "01900000-0000-7000-8000-000000000001".into(),
            status: ProjectStatus::Active,
            is_default: true,
            current: true,
            company_name: None,
            short_name: None,
            english_name: None,
            project_name: None,
            uscc: None,
            project_type: None,
            period_start: None,
            period_end: None,
            authorization: None,
            remark: None,
            aliases: Vec::new(),
            tags: Vec::new(),
            created_at: "2026-11-30T00:00:00.000Z".into(),
            updated_at: None,
            config: vec![
                clairmap_contracts::config_cmd::ProjectConfigItem {
                    key: "display.mask_secrets".into(),
                    value: serde_json::json!(true),
                },
                clairmap_contracts::config_cmd::ProjectConfigItem {
                    key: "import.exclude".into(),
                    value: serde_json::json!(["a\u{1b}[2J"]),
                },
            ],
        };
        let text = project_detail(&detail);
        assert!(
            text.contains("项目层配置：\n  display.mask_secrets = true\n"),
            "{text}"
        );
        assert!(!text.contains('\u{1b}'), "控制字符经转义：{text}");
    }

    // REQ: PRV-001（doc show 的文本：解析摘要、处理链、内容页依次排在元数据之后；不带 --content 只给取内容的提示）
    // REQ: LOG-005
    #[test]
    fn prv_001_doc_show_text_joins_summary_chain_and_content() {
        let doc = "doc_0192f3c17a2e7b108c3d5e4f60718293";
        let mut data = serde_json::json!({
            "document": {
                "document_id": doc,
                "sha256": "00".repeat(32),
                "size": 120,
                "created_at": "2026-12-03T08:00:00.000Z",
                "provenance_count": 1
            },
            "parse": {
                "generation": 0,
                "state": "current",
                "parser_id": "clairmap.text",
                "parser_version": "1",
                "detected": "text",
                "encoding": "utf-8",
                "declared_extension": "txt",
                "blocks": 2,
                "omitted_blocks": 0,
                "omitted_bytes": 0,
                "task_id": "0190aaaa-0000-7000-8000-0000000000f3",
                "task_state": "done"
            },
            "chain": {
                "imported_at": "2026-12-03T08:00:00.000Z",
                "attempts": [{
                    "task_id": "0190aaaa-0000-7000-8000-0000000000f3",
                    "generation": 0,
                    "ordinal": 1,
                    "result": "done",
                    "worker_kind": "text",
                    "parser_id": "clairmap.text",
                    "parser_version": "1",
                    "duration_ms": 12,
                    "sandbox_level": "L2",
                    "started_at": "2026-12-03T08:00:01.000Z",
                    "ended_at": "2026-12-03T08:00:01.012Z"
                }]
            },
            "content": {
                "generation": 0,
                "blocks": [{
                    "id": "blk_00000000000000000000000000000000",
                    "kind": { "type": "paragraph" },
                    "text": "第一段",
                    "locator": { "line_start": 1, "line_end": 1 },
                    "origin": "native"
                }],
                "page": { "offset": 0, "limit": 200, "total": 1 }
            }
        });
        let text = text_for(
            "doc.show",
            &data,
            Invocation::of("doc.show", &serde_json::json!({ "content": true })),
        );
        let summary = text.find("解析：第 0 代，生效\n").expect("解析摘要");
        let chain = text.find("处理链：\n").expect("处理链");
        let content = text
            .find("内容（第 1–1 块，共 1 块，第 0 代）：\n")
            .expect("内容页");
        assert!(summary < chain && chain < content, "{text}");
        assert!(text.contains("  [L1] 段落\n      第一段\n"), "{text}");
        assert!(text.ends_with("  已全部列出。\n"), "{text}");
        // 不带 --content（输出里没有内容页）：只给取内容的提示，不渲染块。
        let mut metadata_only = data.clone();
        metadata_only.as_object_mut().unwrap().remove("content");
        let text = text_for(
            "doc.show",
            &metadata_only,
            Invocation::of("doc.show", &serde_json::json!({})),
        );
        assert!(
            text.contains(&format!(
                "内容：clairmap doc show {doc} --content 按解析结果渲染"
            )),
            "{text}"
        );
        assert!(!text.contains("[L1]"), "{text}");
        // --content 而 `unsupported`：没有内容页，说明原因；摘要写“识别为 X，当前版本还不能解析”。
        data["parse"] = serde_json::json!({
            "generation": 1,
            "state": "unsupported",
            "detected": "pdf",
            "declared_extension": "txt",
            "extension_mismatch": true,
            "blocks": 0,
            "omitted_blocks": 0,
            "omitted_bytes": 0,
            "task_id": "0190aaaa-0000-7000-8000-0000000000f4",
            "task_state": "unsupported"
        });
        data.as_object_mut().unwrap().remove("content");
        let text = text_for(
            "doc.show",
            &data,
            Invocation::of("doc.show", &serde_json::json!({ "content": true })),
        );
        assert!(
            text.contains(
                "解析：识别为 pdf，当前版本还不能解析（第 1 代；声明扩展名 txt，与识别结果不符）\n"
            ) && text.contains("内容：识别为 pdf，当前版本还不能解析，没有可显示的内容。\n"),
            "{text}"
        );
        // 从没入过队：两样都没有。
        data.as_object_mut().unwrap().remove("parse");
        data.as_object_mut().unwrap().remove("chain");
        let text = text_for("doc.show", &data, Invocation::default());
        assert!(
            text.contains("解析：还没有入队") && !text.contains("内容："),
            "{text}"
        );
        // 入过队但没有尝试记录：处理链只有导入时间。
        data["chain"] =
            serde_json::json!({ "imported_at": "2026-12-03T08:00:00.000Z", "attempts": [] });
        let text = text_for("doc.show", &data, Invocation::default());
        assert!(
            text.contains("解析：已入队，尚无解析结果\n处理链：\n  导入完成 2026-12-03T08:00:00.000Z\n  已入队，尚无尝试记录")
                && !text.contains("内容："),
            "{text}"
        );
    }

    // REQ: ING-005（doc list 每行的解析状态列，D55 第 6 点）
    #[test]
    fn ing_005_doc_list_text_has_the_parse_status_column() {
        let data = serde_json::json!({
            "documents": [
                { "document_id": "doc_00000000000000000000000000000001", "sha256": "01".repeat(32), "size": 1,
                  "created_at": "2026-12-03T08:00:00.000Z", "provenance_count": 1, "first_file_name": "甲.txt",
                  "parse_status": "pending" },
                { "document_id": "doc_00000000000000000000000000000002", "sha256": "02".repeat(32), "size": 1,
                  "created_at": "2026-12-03T08:00:01.000Z", "provenance_count": 1, "first_file_name": "乙.pdf",
                  "parse_status": "unsupported" },
                { "document_id": "doc_00000000000000000000000000000003", "sha256": "03".repeat(32), "size": 1,
                  "created_at": "2026-12-03T08:00:02.000Z", "provenance_count": 1, "first_file_name": "丙.txt" }
            ],
            "page": { "offset": 0, "limit": 100, "total": 3 }
        });
        let text = text("doc.list", &data);
        assert!(
            text.contains(
                "doc_00000000000000000000000000000001  1 字节  出处 1  解析 待解析  首次：甲.txt\n"
            ) && text.contains("出处 1  解析 暂不支持  首次：乙.pdf\n")
                && text.contains("出处 1  解析 未入队  首次：丙.txt\n"),
            "{text}"
        );
    }

    // REQ: ING-004、PRS-004（import 的文本报告单独报出这个批次收入的备用数据流个数；为 0 时没有这一行）
    #[test]
    fn ing_004_import_text_reports_the_alternate_stream_count_when_present() {
        let mut data = import_report(None);
        data["counts"]["streams"] = serde_json::json!(3);
        let with = text("import", &data);
        assert!(with.contains("其中备用数据流（隐藏内容）3 个\n"), "{with}");
        let without = text("import", &import_report(None));
        assert!(!without.contains("备用数据流"), "{without}");
    }

    /// `import` 报告的最小数据（没有条目）；`parse` 由各用例给。
    fn import_report(parse: Option<Value>) -> Value {
        let mut data = serde_json::json!({
            "batch": {
                "batch_id": "0192f3c1-7a2e-7b10-8c3d-5e4f60718293",
                "kind": "import",
                "state": "done",
                "on_duplicate": "append",
                "created_at": "2026-12-03T08:00:00.000Z",
                "runs": 1,
                "client_id": "cli_0192f3c17a2e7b108c3d5e4f60718293",
                "roots": ["/资料/示例"]
            },
            "counts": {
                "files_seen": 1, "imported": 1, "duplicate": 0, "skipped": 0, "failed": 0,
                "dirs_skipped": 0, "bytes_new": 120, "bytes_dup": 0, "repaired": 0
            },
            "items": [],
            "page": { "offset": 0, "limit": 100, "total": 0 }
        });
        if let Some(parse) = parse {
            data["parse"] = parse;
        }
        data
    }

    /// 一次消费运行的结果数据（处理 3 个：成功 2、暂不支持 1；L2）。
    fn parse_summary(trigger: &str) -> Value {
        serde_json::json!({
            "op_id": "0192f3c1-7a2e-7b10-8c3d-5e4f60718294",
            "trigger": trigger,
            "taken": 3, "done": 2, "failed": 0, "unsupported": 1, "blocked": 0,
            "retried": 0, "redirected": 0, "truncated": 0,
            "failures": {},
            "warnings": { "truncated": 0, "nul_removed": 0, "external_refs": 0, "hidden_content": 0 },
            "sandbox_level": "L2", "degraded": false, "missing": [], "exposed_volumes": []
        })
    }

    // REQ: ING-005（import 的文本输出带接着解析的结果，D55 第 1 点；没有解析时没有这一段）
    #[test]
    fn ing_005_import_text_ends_with_the_parse_result() {
        let done = "\n解析完成（导入之后）：处理 3 个任务，成功 2，失败 0，暂不支持 1，等待条件 0；沙箱等级 L2；操作 \
                    0192f3c1-7a2e-7b10-8c3d-5e4f60718294\n";
        let shown = text("import", &import_report(Some(parse_summary("import"))));
        assert!(shown.ends_with(done), "{shown}");
        // --no-parse 或没有东西可消费：没有 parse 对象，也没有这一段。
        let shown = text("import", &import_report(None));
        assert!(!shown.contains("解析"), "{shown}");
        // batch show 共用渲染函数，它的报告从不带 parse。
        assert!(!text("batch.show", &import_report(None)).contains("解析"));
    }

    // REQ: NTE-001（随手记走统一流水线：note add 的文本输出带接着解析的结果；没有开始时不写“解析完成”）
    #[test]
    fn nte_001_note_add_text_ends_with_the_parse_result_and_a_refusal_is_not_done() {
        let mut data = serde_json::json!({
            "note_id": "note_0192f3c17a2e7b108c3d5e4f60718293",
            "document_id": "doc_0192f3c17a2e7b108c3d5e4f60718293",
            "batch_id": "0192f3c1-7a2e-7b10-8c3d-5e4f60718295",
            "provenance_id": "prov_0192f3c17a2e7b108c3d5e4f60718296",
            "created_note": true,
            "created_document": true,
            "size": 36
        });
        let shown = text("note.add", &data);
        assert!(
            shown.ends_with("批次 ID：0192f3c1-7a2e-7b10-8c3d-5e4f60718295\n")
                && !shown.contains("解析"),
            "{shown}"
        );
        data["parse"] = parse_summary("note");
        let shown = text("note.add", &data);
        assert!(
            shown.ends_with("\n解析完成（随手记之后）：处理 3 个任务，成功 2，失败 0，暂不支持 1，等待条件 0；沙箱等级 L2；操作 \
                            0192f3c1-7a2e-7b10-8c3d-5e4f60718294\n"),
            "{shown}"
        );
        // 自动消费被沙箱拒绝：原命令照常成功，文本说明没有开始与任务仍在队列里，并列出命中的位置；不写“解析完成”。
        let mut refused = parse_summary("note");
        refused["taken"] = serde_json::json!(0);
        refused["sandbox_level"] = serde_json::json!("L0");
        refused["parse_unavailable"] = serde_json::json!(true);
        refused["unprotected_locations"] = serde_json::json!(["data", "key"]);
        data["parse"] = refused;
        let shown = text("note.add", &data);
        assert!(
            shown.ends_with(
                "\n解析没有开始（随手记之后）：沙箱不可用，任务留在队列里（运行 clairmap doctor 查看原因与修复建议）\n  产品自己的位置在沙箱挡不住的卷上：数据目录、密钥目录\n"
            ) && !shown.contains("解析完成"),
            "{shown}"
        );
        // 已有存活的消费运行：同样只是说明。
        let mut conflict = parse_summary("note");
        conflict["conflict"] = serde_json::json!(true);
        data["parse"] = conflict;
        let shown = text("note.add", &data);
        assert!(
            shown.ends_with(
                "\n解析没有开始（随手记之后）：本项目已有解析运行在进行，任务留在队列里，由它或之后的解析处理（clairmap parse status 查看队列）\n"
            ) && !shown.contains("解析完成"),
            "{shown}"
        );
    }

    // REQ: PRS-003（parse run 的文本：计数、等级与操作 ID；没有开始的运行不写“解析完成”）
    #[test]
    fn prs_003_parse_run_text_reports_counts_and_never_says_done_when_nothing_ran() {
        let mut data = parse_summary("manual");
        data["failures"] = serde_json::json!({ "timeout": 1, "parse_error": 2 });
        data["failed"] = serde_json::json!(3);
        data["done"] = serde_json::json!(0);
        data["truncated"] = serde_json::json!(1);
        data["sandbox_level"] = serde_json::json!("L1");
        data["degraded"] = serde_json::json!(true);
        data["limit_reached"] = serde_json::json!(true);
        let shown = text("parse.run", &data);
        assert_eq!(
            shown,
            "解析完成（手动）：处理 3 个任务，成功 0，失败 3，暂不支持 1，等待条件 0，截断 1；沙箱等级 L1（降级）；操作 \
             0192f3c1-7a2e-7b10-8c3d-5e4f60718294\n  失败原因：parse_error 2，timeout 1\n  达到 --limit 的数量，队列里还有任务；再运行一次继续。\n"
        );
        // 不认识的触发方式（较新版本追加的）照抄并转义，不丢信息。
        data["trigger"] = serde_json::json!("ne\u{1B}[2Jw");
        assert!(
            text("parse.run", &data).starts_with("解析完成（ne\\x1B[2Jw）："),
            "{}",
            text("parse.run", &data)
        );
        // 沙箱拒绝：带结果数据的失败，文本只说没有开始；`doc reparse` 同一渲染函数。
        let mut refused = parse_summary("reparse");
        refused["parse_unavailable"] = serde_json::json!(true);
        assert_eq!(
            text("doc.reparse", &refused),
            "解析没有开始（重新解析）：沙箱不可用，任务留在队列里（运行 clairmap doctor 查看原因与修复建议）\n"
        );
        let mut conflict = parse_summary("manual");
        conflict["conflict"] = serde_json::json!(true);
        assert!(
            text("parse.run", &conflict)
                .starts_with("解析没有开始（手动）：本项目已有解析运行在进行"),
            "{}",
            text("parse.run", &conflict)
        );
    }

    // REQ: ING-009（password 命令的文本输出：遮挡模式下只有固定的遮挡串；加入之后带接着解析的结果）
    #[test]
    fn ing_009_password_commands_render_without_ever_echoing_more_than_the_mask() {
        let mut list = serde_json::json!({
            "entries": [
                { "index": 1, "id": "0192f3c1-7a2e-7b10-8c3d-5e4f60718294", "value": "op\u{1B}[2Jen",
                  "added_at": "2026-12-04T00:00:00Z", "last_success_at": "2026-12-04T01:00:00Z", "success_count": 3 },
                { "index": 2, "id": "0192f3c1-7a2e-7b10-8c3d-5e4f60718295", "value": "second",
                  "added_at": "2026-12-04T02:00:00Z", "success_count": 0 }
            ],
            "masked": false,
            "capacity": 32
        });
        let shown = text("password.list", &list);
        assert!(shown.starts_with("口令本（2 / 32）：\n"), "{shown}");
        assert!(
            shown.contains(
                "  1. op\\x1B[2Jen  加入 2026-12-04T00:00:00Z；最近解开文件 2026-12-04T01:00:00Z；解开过 3 次  \
                 ID 0192f3c1-7a2e-7b10-8c3d-5e4f60718294\n"
            ) && shown.contains(
                "  2. second  加入 2026-12-04T02:00:00Z；解开过 0 次  ID 0192f3c1-7a2e-7b10-8c3d-5e4f60718295\n"
            ),
            "{shown}"
        );
        // 遮挡模式（SEC-012）：核心给的都是固定的遮挡串，长度不随口令变。
        for entry in list["entries"].as_array_mut().expect("数组") {
            entry["value"] = serde_json::json!(clairmap_contracts::password_cmd::MASKED_VALUE);
        }
        list["masked"] = serde_json::json!(true);
        let masked = text("password.list", &list);
        assert!(
            masked.starts_with("口令本（2 / 32，已遮挡）：\n"),
            "{masked}"
        );
        assert!(
            !masked.contains("second") && !masked.contains("open"),
            "{masked}"
        );
        assert_eq!(masked.matches("******").count(), 2, "{masked}");
        // 空口令本、加入、删除。
        let empty = serde_json::json!({ "entries": [], "masked": false, "capacity": 32 });
        assert!(text("password.list", &empty).contains("口令本是空的"));
        let mut added = serde_json::json!({ "index": 3, "added": true, "requeued": 4 });
        assert_eq!(
            text("password.add", &added),
            "已把口令加入口令本（序号 3），4 个等待口令的任务重新入队。\n"
        );
        added["parse"] = parse_summary("password");
        let added_shown = text("password.add", &added);
        assert!(
            added_shown.contains("\n\n解析完成（加入口令之后）：处理 3 个任务"),
            "{added_shown}"
        );
        added["added"] = serde_json::json!(false);
        assert!(
            text("password.add", &added).starts_with(
                "口令本里已经有这条口令（序号 3），没有重复加入。\n\n解析完成（加入口令之后）"
            ),
            "{}",
            text("password.add", &added)
        );
        assert_eq!(
            text("password.remove", &serde_json::json!({ "removed": 2 })),
            "已从口令本删除 2 条。\n"
        );
        assert_eq!(
            text("password.remove", &serde_json::json!({ "removed": 0 })),
            "没有删除任何条目。\n"
        );
    }

    // REQ: ING-009（暂缓的任务、已展开的子文件与耗时估算，ADR-0036 D62 第 3 点）
    // REQ: PRS-009（OCR 缓存的清空：文本输出只有项数）
    #[test]
    fn prs_009_parse_clear_cache_text_is_one_line_with_the_count() {
        let rendered = text("parse.clear-cache", &serde_json::json!({ "removed": 12 }));
        assert_eq!(rendered, "已清空本项目的 OCR 缓存，删除 12 项。\n");
        let rendered = text("parse.clear-cache", &serde_json::json!({ "removed": 0 }));
        assert_eq!(rendered, "已清空本项目的 OCR 缓存，删除 0 项。\n");
    }

    #[test]
    fn ing_009_parse_summary_lists_held_children_and_the_estimate() {
        let mut data = parse_summary("resume");
        data["held"] = serde_json::json!(2);
        data["children_published"] = serde_json::json!(17);
        data["estimate"] = serde_json::json!({
            "remaining_secs": 5400, "confirm_minutes": 30, "basis": "measured", "long_trees": 1
        });
        let shown = text("parse.run", &data);
        assert!(
            shown.starts_with(
                "解析完成（继续暂缓的任务）：处理 3 个任务，成功 2，失败 0，暂不支持 1，等待条件 0，暂缓 2，展开子文件 17；\
                 沙箱等级 L2；操作 "
            ) && shown.contains("\n  预计还要 1 小时 30 分钟（按本机速度）；本次有 1 棵树超过了提醒阈值\n"),
            "{shown}"
        );
        data["estimate"] = serde_json::json!({
            "remaining_secs": 45, "confirm_minutes": 30, "basis": "builtin", "long_trees": 0
        });
        let builtin = text("parse.run", &data);
        assert!(
            builtin.contains("  预计还要 45 秒（按随包初值）\n"),
            "{builtin}"
        );
        // 队列空、没有长树：不出这一行。
        data["estimate"] = serde_json::json!({
            "remaining_secs": 0, "confirm_minutes": 0, "basis": "builtin", "long_trees": 0
        });
        let quiet = text("parse.run", &data);
        assert!(!quiet.contains("预计"), "{quiet}");
    }

    // REQ: PRS-006（parse status 的等待口令计数；另有超出安全上限与已暂缓的计数）
    #[test]
    fn prs_006_parse_status_counts_waiting_over_limit_and_held_tasks() {
        let quiet = serde_json::json!({
            "tasks": [{ "state": "queued", "count": 2 }],
            "failures": [],
            "running": false
        });
        let shown = text("parse.status", &quiet);
        assert_eq!(shown, "解析队列：排队 2\n", "{shown}");
        let data = serde_json::json!({
            "tasks": [
                { "state": "queued", "count": 2 },
                { "state": "held", "count": 5 },
                { "state": "blocked", "count": 1 }
            ],
            "failures": [{ "reason": "archive_limit", "count": 1 }],
            "running": false,
            "awaiting_credentials": 1,
            "over_limit": 1,
            "held": 5,
            "failed": {
                "items": [
                    { "document_id": "doc_0192f3c17a2e7b108c3d5e4f60718294", "state": "held",
                      "reason": null, "generation": 2, "attempts": 1 }
                ],
                "page": { "offset": 0, "limit": 100, "total": 1 }
            }
        });
        let shown = text("parse.status", &data);
        assert_eq!(
            shown,
            "解析队列：排队 2，等待条件 1，暂缓 5\n\
             等待口令的任务：1 个（clairmap password add 加入口令后接着解析）\n\
             超出安全上限的任务：1 个（不会再自动重试）\n\
             已暂缓的任务：5 个（clairmap parse run --resume-held 接着处理）\n\
             失败原因：archive_limit 1\n\
             doc_0192f3c17a2e7b108c3d5e4f60718294  已暂缓  代次 2  尝试 1\n"
        );
    }

    // REQ: ING-009（doc show 的所在位置、成员计数与出处里的所在容器，D61 第 7 点；提示，D62 第 3 点、D63 第 5 点）
    // REQ: PRV-002（名称来自资料，经转义）
    #[test]
    fn ing_009_doc_show_text_renders_location_members_and_hints() {
        let parent = "doc_0192f3c17a2e7b108c3d5e4f60718201";
        let doc = "doc_0192f3c17a2e7b108c3d5e4f60718294";
        let mut data = serde_json::json!({
            "document": {
                "document_id": doc,
                "sha256": "00".repeat(32),
                "size": 120,
                "created_at": "2026-12-04T08:00:00.000Z",
                "provenance_count": 2
            },
            "first_provenance": {
                "provenance_id": "prov_1",
                "batch_id": "0192bbbb-0000-7000-8000-000000000001",
                "method": "member",
                "parent_document_id": parent,
                "relation": "archive_member",
                "file_name": "c.txt",
                "client_id": "cli_0192f3c17a2e7b108c3d5e4f60718293",
                "imported_at": "2026-12-04T08:00:00.000Z"
            },
            "location": {
                "containers": [
                    { "document_id": "doc_0192f3c17a2e7b108c3d5e4f60718200", "name": "外层.zip", "method": "file" },
                    { "document_id": parent, "name": "a/内层.rar", "method": "member", "relation": "archive_member" }
                ],
                "member_name": "b/c\u{1B}[2J.txt",
                "other_occurrences": 2
            },
            "hints": { "awaiting_credentials": 1, "held_tasks": 3 }
        });
        let shown = text("doc.show", &data);
        assert!(
            shown.contains(&format!("  所在容器：文档 {parent}；关系：压缩包成员\n")),
            "{shown}"
        );
        assert!(
            shown.contains(
                "所在位置：外层.zip › a/内层.rar › b/c\\x1B[2J.txt（另有 2 处出现）\n全部出处："
            ),
            "{shown}"
        );
        assert!(!shown.contains('\u{1b}'), "控制字符经转义：{shown}");
        assert!(
            shown
                .contains("提示：1 个任务在等待口令（clairmap password add 加入口令后接着解析）\n")
                && shown.contains(
                    "提示：3 个任务已暂缓（clairmap parse run --resume-held 接着处理）\n"
                ),
            "{shown}"
        );
        // 成员计数挂在解析摘要上（容器文档自己）。
        data["parse"] = serde_json::json!({
            "generation": 1,
            "state": "current",
            "parser_id": "clairmap.archive",
            "parser_version": "1",
            "detected": "zip",
            "blocks": 4,
            "omitted_blocks": 0,
            "omitted_bytes": 0,
            "members": { "listed": 12, "published": 9 },
            "task_state": "done"
        });
        assert!(
            text("doc.show", &data).contains("  成员：已列出 12，已展开 9\n"),
            "{}",
            text("doc.show", &data)
        );
    }

    // REQ: PRS-004（备用数据流的文档在 doc show 与 doc provenance 里标“隐藏内容”，宿主文件单独一行，ADR-0036 D67）
    #[test]
    fn prs_004_stream_provenance_is_marked_as_hidden_content_with_its_host_file() {
        let host = "doc_0192f3c17a2e7b108c3d5e4f60718201";
        let doc = "doc_0192f3c17a2e7b108c3d5e4f60718294";
        let entry = serde_json::json!({
            "provenance_id": "prv_1",
            "batch_id": "0192bbbb-0000-7000-8000-000000000001",
            "method": "stream",
            "parent_document_id": host,
            "relation": "stream",
            "path": "D:\\资料\\host.txt:口令",
            "rel_path": "资料/host.txt:口令",
            "file_name": "host.txt:口令",
            "size": 12,
            "client_id": "cli_0192f3c17a2e7b108c3d5e4f60718293",
            "imported_at": "2026-12-04T08:00:00.000Z"
        });
        let data = serde_json::json!({
            "document": {
                "document_id": doc,
                "sha256": "00".repeat(32),
                "size": 12,
                "created_at": "2026-12-04T08:00:00.000Z",
                "provenance_count": 1
            },
            "first_provenance": entry,
            "location": {
                "containers": [
                    { "document_id": host, "name": "host.txt", "method": "folder" }
                ],
                "member_name": "资料/host.txt:口令",
                "other_occurrences": 0
            }
        });
        let shown = text("doc.show", &data);
        assert!(shown.contains("方式：备用数据流（隐藏内容）"), "{shown}");
        assert!(
            shown.contains(&format!(
                "  宿主文件：文档 {host}；关系：备用数据流（隐藏内容）\n"
            )),
            "{shown}"
        );
        assert!(!shown.contains("所在容器"), "{shown}");
        assert!(
            shown.contains("所在位置：host.txt › 资料/host.txt:口令\n"),
            "{shown}"
        );
        let listed = text(
            "doc.provenance",
            &serde_json::json!({
                "document_id": doc,
                "provenance": [entry],
                "page": { "offset": 0, "limit": 100, "total": 1 }
            }),
        );
        assert!(listed.contains("方式：备用数据流（隐藏内容）"), "{listed}");
        assert!(listed.contains("宿主文件：文档"), "{listed}");
    }
}
