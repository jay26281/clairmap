//! 项目管理命令：`project create`、`list`、`show`、`stats`、`use`、`set`、`archive`、`unarchive`、`delete`
//! （PRJ-001–PRJ-006、SEC-011、LOG-008；规则全文见 docs/specs/command-api.md 第 10 节），
//! 与项目层配置的 `project config-set`、`config-unset`（ARC-013，command-api.md 第 11 节）。
//!
//! 命令层只做参数转换与结果呈现：校验、规范化、审计与存储都在 `modules::project`。
//! 项目作用域的命令（`show`、`set`、`archive`、`unarchive`、`delete`）接受 `--project`；没有 `--project` 时作用于
//! 当前项目：`project use` 设定的上下文，没有则是默认项目（PRJ-004）。
//! 会改变项目登记的命令都先取数据目录里的生命周期锁，与其他进程的创建、删除、启动恢复互相串行。

use std::sync::Arc;
use std::time::Duration;

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::common::Hlc;
use clairmap_contracts::config_cmd::{
    ProjectConfigChangeResult, ProjectConfigItem, ProjectConfigSetParams, ProjectConfigUnsetParams,
};
use clairmap_contracts::project::{
    DestroyedProject, ProjectCreateParams, ProjectDeleteParams, ProjectDetail, ProjectList,
    ProjectListParams, ProjectSetParams, ProjectSetResult, ProjectSource, ProjectStateResult,
    ProjectStatus, ProjectSummary, ProjectTargetParams, ProjectUseParams, ProjectUseResult,
};
use serde_json::{Value, json};

use super::config::command_error as config_command_error;
use super::{
    ArgSpec, CommandError, CommandSpec, Confirmation, Effect, Example, Group, PROJECT_ARG, Reply,
    Scope, YES_ARG,
};
use crate::Engine;
use crate::config::{self, KeyInfo, MASK_SECRETS_KEY};
use crate::infra::db::{AuditDetail, rfc3339_utc_ms};
use crate::modules::project::{
    self, CurrentSource, DestroyedRecord, LifecycleLock, NewProject, ProjectError, ProjectPatch,
    ProjectRecord, ProjectState,
};
use crate::runtime::{Runtime, project_error_code};

/// 命令组。
pub(super) const GROUPS: &[Group] = &[Group {
    name: "project",
    summary: "项目：新建、查看、切换当前项目、修改属性、归档与彻底删除",
}];

/// 等待生命周期锁的最长时间：另一个进程正在创建或删除项目时等它做完。配置命令的读-改-写也用同一个时限。
pub(super) const LOCK_TIMEOUT: Duration = Duration::from_secs(30);

const LIST_ARGS: &[ArgSpec] = &[ArgSpec::flag(
    "destroyed",
    "同时列出销毁记录（已彻底删除的项目的 ID、时间与计数，不含名称）",
)];

const TARGET_ARGS: &[ArgSpec] = &[PROJECT_ARG];

const USE_ARGS: &[ArgSpec] = &[ArgSpec::positional(
    "project",
    "项目",
    "要设为当前项目的项目：项目 ID、8 位以上的 ID 前缀，或能唯一确定项目的名称",
)
.required()];

const DELETE_ARGS: &[ArgSpec] = &[
    ArgSpec::option(
        "project",
        "项目",
        "要彻底删除的项目：项目 ID、8 位以上的 ID 前缀，或能唯一确定项目的名称（必须明确指定，不使用当前项目）",
    )
    .required(),
    YES_ARG,
];

const CONFIG_SET_ARGS: &[ArgSpec] = &[
    ArgSpec::positional(
        "key",
        "键",
        "项目层允许的键：display.mask_secrets 与 import 下的 exclude、allow_extensions、deny_extensions、on_duplicate、skip_hidden、max_file_size_mb",
    )
    .required(),
    ArgSpec::positional(
        "value",
        "值",
        "新的值，写法同 config set：布尔写 true 或 false，整数写十进制数，枚举写可选值之一，列表写 TOML 数组",
    )
    .required(),
    PROJECT_ARG,
];

const CONFIG_UNSET_ARGS: &[ArgSpec] = &[
    ArgSpec::positional(
        "key",
        "键",
        "要删除的项目层设置的键，如 import.on_duplicate",
    )
    .required(),
    PROJECT_ARG,
];

const CREATE_ARGS: &[ArgSpec] = &[
    ArgSpec::option(
        "company_name",
        "公司全称",
        "公司全称，如 沃尔玛（中国）投资有限公司",
    )
    .required(),
    ArgSpec::option("short_name", "公司简称", "公司简称，如 沃尔玛").required(),
    ArgSpec::option(
        "project_name",
        "项目名称",
        "项目名称；缺省与公司简称相同（同一公司再建项目时须指定不同的名称）",
    ),
    ArgSpec::option("english_name", "英文名称", "英文名称"),
    ArgSpec::option("alias", "别名", "其他叫法，可重复").many(),
    ArgSpec::option("uscc", "代码", "统一社会信用代码（18 位，校验位校验）"),
    ArgSpec::option("project_type", "类型", "项目类型，自由文本"),
    ArgSpec::option("period_start", "日期", "起始日期，YYYY-MM-DD"),
    ArgSpec::option("period_end", "日期", "结束日期，YYYY-MM-DD"),
    ArgSpec::option("authorization", "依据", "授权依据（编号或说明）"),
    ArgSpec::option("tag", "标签", "标签，可重复").many(),
    ArgSpec::option("remark", "备注", "备注"),
];

const SET_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::option("company_name", "公司全称", "公司全称"),
    ArgSpec::option("short_name", "公司简称", "公司简称"),
    ArgSpec::option("project_name", "项目名称", "项目名称"),
    ArgSpec::option("english_name", "英文名称", "英文名称；给空字符串清除"),
    ArgSpec::option("uscc", "代码", "统一社会信用代码；给空字符串清除"),
    ArgSpec::option("project_type", "类型", "项目类型；给空字符串清除"),
    ArgSpec::option(
        "period_start",
        "日期",
        "起始日期 YYYY-MM-DD；给空字符串清除",
    ),
    ArgSpec::option("period_end", "日期", "结束日期 YYYY-MM-DD；给空字符串清除"),
    ArgSpec::option("authorization", "依据", "授权依据；给空字符串清除"),
    ArgSpec::option("remark", "备注", "备注；给空字符串清除"),
    ArgSpec::option("alias_add", "别名", "新增别名，可重复").many(),
    ArgSpec::option("alias_remove", "别名", "删除别名，可重复").many(),
    ArgSpec::option("tag_add", "标签", "新增标签，可重复").many(),
    ArgSpec::option("tag_remove", "标签", "删除标签，可重复").many(),
];

// ---------------------------------------------------------------------------------------------
// 命令定义
// ---------------------------------------------------------------------------------------------

/// 项目命令的定义，顺序即完整帮助中的顺序。
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "project.create",
            "新建项目：公司全称与公司简称必填，同一公司可建多个不同名的项目",
            |engine, params: ProjectCreateParams| create(engine, params).map(Reply::ok),
        )
        .args(CREATE_ARGS)
        .examples(&[
            Example {
                note: "新建项目（项目名称缺省与公司简称相同）",
                command: r#"clairmap project create --company-name "临澜示例科技有限公司" --short-name 临澜科技"#,
            },
            Example {
                note: "同一公司再建一个项目：用 --project-name 区分；附信用代码、英文名称与别名",
                command: r#"clairmap project create --company-name "临澜示例科技有限公司" --short-name 临澜科技 --project-name "2026 年红队演练" --uscc 91350100M000100Y43 --english-name "Linlan Demo Technology" --alias 临澜"#,
            },
            Example {
                note: "以 JSON 输出，便于脚本与 agent 读取新项目的 ID",
                command: r#"clairmap project create --company-name "临澜示例科技有限公司" --short-name 临澜科技 --json"#,
            },
        ])
        .effect(Effect::Write)
        .audit(&[AuditAction::ProjectCreate])
        .needs_state()
        .sample(sample_create)
        .next_steps(create_next_steps)
        .overview(2),
        CommandSpec::engine(
            "project.list",
            "列出本机的全部项目，标出当前项目",
            |engine, params: ProjectListParams| list(engine, &params).map(Reply::ok),
        )
        .mcp("list_projects")
        .args(LIST_ARGS)
        .examples(&[
            Example {
                note: "列出全部项目",
                command: "clairmap project list",
            },
            Example {
                note: "同时列出销毁记录（不含名称）",
                command: "clairmap project list --destroyed",
            },
            Example {
                note: "以 JSON 输出",
                command: "clairmap project list --json",
            },
        ])
        .effect(Effect::ReadOnly)
        .needs_state()
        .overview(5),
        CommandSpec::engine(
            "project.show",
            "查看一个项目的全部属性（缺省为当前项目）",
            |engine, params: ProjectTargetParams| show(engine, &params).map(Reply::ok),
        )
        .args(TARGET_ARGS)
        .examples(&[
            Example {
                note: "查看当前项目",
                command: "clairmap project show",
            },
            Example {
                note: "按公司简称或 ID 前缀指定项目",
                command: "clairmap project show --project 临澜科技",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state(),
        CommandSpec::engine(
            "project.stats",
            "项目统计：文档、随手记、批次与各解析状态的数量，以及等人处理的事（只读，只有计数）",
            |engine, params: ProjectTargetParams| {
                super::ingest::project_stats(engine, &params).map(Reply::ok)
            },
        )
        .args(TARGET_ARGS)
        .examples(&[
            Example {
                note: "查看当前项目的统计",
                command: "clairmap project stats",
            },
            Example {
                note: "以 JSON 输出",
                command: "clairmap project stats --json",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state(),
        CommandSpec::engine(
            "project.use",
            "设定当前项目：之后的命令默认作用于它（命令级 --project 可临时覆盖）",
            |engine, params: ProjectUseParams| use_project(engine, &params).map(Reply::ok),
        )
        .args(USE_ARGS)
        .examples(&[
            Example {
                note: "按公司简称切换当前项目",
                command: "clairmap project use 临澜科技",
            },
            Example {
                note: "按项目 ID（或 8 位以上的前缀）切换",
                command: "clairmap project use 0192f3c1",
            },
        ])
        .effect(Effect::Write)
        .audit(&[AuditAction::ProjectUse])
        .needs_state()
        .sample(sample_use),
        CommandSpec::engine(
            "project.set",
            "修改项目属性；默认项目补全公司全称与简称后转为正式项目",
            |engine, params: ProjectSetParams| set(engine, params).map(Reply::ok),
        )
        .args(SET_ARGS)
        .examples(&[
            Example {
                note: "默认项目转为正式项目：补全公司全称与简称（ID 与历史不变，随即新建空的默认项目）",
                command: r#"clairmap project set --company-name "临澜示例科技有限公司" --short-name 临澜科技"#,
            },
            Example {
                note: "修改授权依据并增加一个标签",
                command: r#"clairmap project set --authorization "SOW-2026-017" --tag-add 红队"#,
            },
            Example {
                note: "清除备注（给空字符串）",
                command: r#"clairmap project set --project 临澜科技 --remark """#,
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[
            AuditAction::ProjectEdit,
            AuditAction::ProjectRename,
            AuditAction::ProjectPromote,
            AuditAction::ProjectCreate,
        ])
        .needs_state()
        .sample(sample_set),
        CommandSpec::engine(
            "project.archive",
            "归档项目：变为只读，拒绝写入（可用 project unarchive 恢复）",
            |engine, params: ProjectTargetParams| set_archived(engine, &params, true).map(Reply::ok),
        )
        .args(TARGET_ARGS)
        .examples(&[
            Example {
                note: "归档项目",
                command: "clairmap project archive --project 临澜科技",
            },
            Example {
                note: "归档当前项目",
                command: "clairmap project archive",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::ProjectArchive])
        .needs_state()
        .sample(sample_target),
        CommandSpec::engine(
            "project.unarchive",
            "恢复归档的项目，重新允许写入",
            |engine, params: ProjectTargetParams| {
                set_archived(engine, &params, false).map(Reply::ok)
            },
        )
        .args(TARGET_ARGS)
        .examples(&[Example {
            note: "恢复归档的项目",
            command: "clairmap project unarchive --project 临澜科技",
        }])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::ProjectArchive])
        .needs_state()
        .sample(sample_unarchive),
        CommandSpec::engine(
            "project.delete",
            "彻底删除项目：先销毁项目密钥，再删除全部数据，不可恢复",
            |engine, params: ProjectDeleteParams| delete(engine, &params).map(Reply::ok),
        )
        .args(DELETE_ARGS)
        .examples(&[
            Example {
                note: "删除项目：在终端里会先显示将要删除的内容并要求输入 yes 确认",
                command: "clairmap project delete --project 临澜科技",
            },
            Example {
                note: "非交互（脚本、agent）时必须带 --yes",
                command: "clairmap project delete --project 0192f3c1 --yes",
            },
        ])
        .effect(Effect::Destructive)
        .scope(Scope::Project)
        .audit(&[AuditAction::ProjectDelete])
        .needs_state()
        .sample(sample_delete)
        .confirm(delete_confirmation),
        CommandSpec::engine(
            "project.config-set",
            "设置项目层的配置（只允许遮挡模式与导入的筛选、重复处理、大小上限；遮挡在项目层只能打开）",
            |engine, params: ProjectConfigSetParams| config_set(engine, &params).map(Reply::ok),
        )
        .args(CONFIG_SET_ARGS)
        .examples(&[
            Example {
                note: "这个项目里重复的内容只提醒、不追加出处",
                command: "clairmap project config-set import.on_duplicate remind",
            },
            Example {
                note: "给指定项目打开遮挡模式（项目层只能收紧，覆盖范围见 clairmap config set --help）",
                command: "clairmap project config-set display.mask_secrets true --project 临澜科技",
            },
            Example {
                note: "这个项目导入时排除临时文件（TOML 数组）",
                command: r#"clairmap project config-set import.exclude '["*.tmp", "~$*"]'"#,
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::ConfigChange, AuditAction::MaskModeChange])
        .needs_state()
        .sample(sample_config_set),
        CommandSpec::engine(
            "project.config-unset",
            "删除项目层的一个配置，恢复本机的设置",
            |engine, params: ProjectConfigUnsetParams| config_unset(engine, &params).map(Reply::ok),
        )
        .args(CONFIG_UNSET_ARGS)
        .examples(&[Example {
            note: "删除当前项目的重复处理设置",
            command: "clairmap project config-unset import.on_duplicate",
        }])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::ConfigChange, AuditAction::MaskModeChange])
        .needs_state()
        .sample(sample_config_unset),
    ]
}

// ---------------------------------------------------------------------------------------------
// 一致性测试用的示例参数
// ---------------------------------------------------------------------------------------------

fn sample_create(_engine: &Engine, _scratch: &std::path::Path) -> Value {
    json!({ "company_name": "示例科技有限公司", "short_name": "示例科技" })
}

fn sample_use(engine: &Engine, _scratch: &std::path::Path) -> Value {
    let id = engine
        .run_command("project.list", Value::Null)
        .ok()
        .and_then(|reply| reply.data["projects"][0]["id"].as_str().map(str::to_string))
        .unwrap_or_default();
    json!({ "project": id })
}

fn sample_set(_engine: &Engine, _scratch: &std::path::Path) -> Value {
    json!({ "remark": "示例备注" })
}

fn sample_target(_engine: &Engine, _scratch: &std::path::Path) -> Value {
    json!({})
}

/// 先归档当前项目，再返回“恢复归档”的参数。
fn sample_unarchive(engine: &Engine, _scratch: &std::path::Path) -> Value {
    let _ = engine.run_command("project.archive", json!({}));
    json!({})
}

fn sample_config_set(_engine: &Engine, _scratch: &std::path::Path) -> Value {
    json!({ "key": "import.on_duplicate", "value": "remind" })
}

/// 先在项目层设置一个键，再返回“删除它”的参数：删除一个没有设置过的键不改变任何东西，也就没有事件。
fn sample_config_unset(engine: &Engine, _scratch: &std::path::Path) -> Value {
    let _ = engine.run_command(
        "project.config-set",
        json!({ "key": "import.skip_hidden", "value": "true" }),
    );
    json!({ "key": "import.skip_hidden" })
}

/// 先新建一个项目，再返回“删除它”的参数。
fn sample_delete(engine: &Engine, _scratch: &std::path::Path) -> Value {
    let id = engine
        .run_command(
            "project.create",
            json!({ "company_name": "待删除示例有限公司", "short_name": "待删除" }),
        )
        .ok()
        .and_then(|reply| reply.data["id"].as_str().map(str::to_string))
        .unwrap_or_default();
    json!({ "project": id, "yes": true })
}

// ---------------------------------------------------------------------------------------------
// 错误与转换
// ---------------------------------------------------------------------------------------------

const DOCTOR_HINT: &str = "运行 clairmap doctor 查看详情与修复建议";

/// 项目错误转为命令错误：错误码决定退出码，附上下一步该做什么。
pub(super) fn command_error(error: ProjectError) -> CommandError {
    if let ProjectError::Db(error) = &error {
        return crate::runtime::database_error(error, "项目库");
    }
    if let ProjectError::Sql(error) = &error
        && let Some(problem) = crate::runtime::query_problem(error, "项目库")
    {
        return problem;
    }
    let hint = match &error {
        ProjectError::Duplicate { .. } => {
            "同一公司可以建多个项目，请用 --project-name 指定不同的项目名称；已有项目的内容用 clairmap project show --project <ID> 查看"
        }
        ProjectError::Ambiguous { .. } => {
            "用完整的项目 ID 指定；clairmap project list 列出全部项目与 ID"
        }
        ProjectError::NotFound => "运行 clairmap project list 查看已有的项目",
        ProjectError::NoCurrent => {
            "运行 clairmap init 建立默认项目，或用 clairmap project create 新建项目"
        }
        ProjectError::Archived { .. } => {
            "先运行 clairmap project unarchive --project <ID> 恢复项目"
        }
        ProjectError::DefaultProtected => {
            "默认项目不能删除；要正式使用它，运行 clairmap project set 补全公司全称与简称，转为正式项目后即可删除"
        }
        ProjectError::Invalid { .. } | ProjectError::NothingToChange | ProjectError::Config(_) => {
            "运行 clairmap <命令> -h 查看用法与示例"
        }
        ProjectError::LockTimeout { .. } => "等另一个正在创建或删除项目的命令结束后重试",
        ProjectError::ImportRunning { .. } => {
            "等导入结束后重试，或确认导入进程已退出（运行 clairmap batch list 看批次是否仍在运行）"
        }
        ProjectError::Pending { .. } => {
            "上次的创建或删除被中断；关闭占用该项目目录的程序（杀毒软件、索引服务、资源管理器）后，下次运行需要数据的命令会自动重试；clairmap doctor 查看详情"
        }
        ProjectError::DeleteIncomplete { .. } => {
            "关闭占用该项目目录的程序（杀毒软件、索引服务、资源管理器）后，重新运行任意需要数据的命令即可做完清理；clairmap doctor 查看详情"
        }
        _ => DOCTOR_HINT,
    };
    CommandError::new(project_error_code(&error), error.to_string()).with_hint(hint)
}

fn status_of(state: ProjectState) -> ProjectStatus {
    match state {
        ProjectState::Creating => ProjectStatus::Creating,
        ProjectState::Active => ProjectStatus::Active,
        ProjectState::Archived => ProjectStatus::Archived,
        ProjectState::Deleting => ProjectStatus::Deleting,
        ProjectState::Other => ProjectStatus::Unknown,
    }
}

/// 打包的 HLC 对应的时间（RFC 3339，UTC）。
fn time_of(hlc: i64) -> String {
    Hlc::unpack(hlc).map_or_else(|_| String::new(), |hlc| rfc3339_utc_ms(hlc.wall_ms))
}

fn summary_of(record: &ProjectRecord, current: Option<&str>) -> ProjectSummary {
    ProjectSummary {
        id: record.id.clone(),
        status: status_of(record.state),
        is_default: record.is_default,
        current: current == Some(record.id.as_str()),
        company_name: record.attrs.company_name.clone(),
        short_name: record.attrs.short_name.clone(),
        project_name: record.attrs.project_name.clone(),
        uscc: record.attrs.uscc.clone(),
        project_type: record.attrs.project_type.clone(),
    }
}

/// 项目层设置过的键（`project show` 列出）。读不回来的值（更新版本的程序写入的键或写法）按原文显示，不让 `show` 失败：
/// 用户要靠它看到并删除那个设置。
fn config_items(runtime: &Runtime, id: &str) -> Result<Vec<ProjectConfigItem>, CommandError> {
    let stored = project::config_values(&runtime.global, id).map_err(command_error)?;
    Ok(stored
        .into_iter()
        .map(|(key, text)| {
            let value = config::find_key(&key)
                .ok()
                .and_then(|info| config::parse_value(info, &text).ok())
                .and_then(|value| serde_json::to_value(value).ok())
                .unwrap_or(Value::String(text));
            ProjectConfigItem { key, value }
        })
        .collect())
}

fn detail_of(
    record: &ProjectRecord,
    current: Option<&str>,
    config: Vec<ProjectConfigItem>,
) -> ProjectDetail {
    let attrs = &record.attrs;
    ProjectDetail {
        id: record.id.clone(),
        status: status_of(record.state),
        is_default: record.is_default,
        current: current == Some(record.id.as_str()),
        company_name: attrs.company_name.clone(),
        short_name: attrs.short_name.clone(),
        english_name: attrs.english_name.clone(),
        project_name: attrs.project_name.clone(),
        uscc: attrs.uscc.clone(),
        project_type: attrs.project_type.clone(),
        period_start: attrs.period_start.clone(),
        period_end: attrs.period_end.clone(),
        authorization: attrs.authorization.clone(),
        remark: attrs.remark.clone(),
        aliases: record.aliases.clone(),
        tags: record.tags.clone(),
        created_at: time_of(record.created_hlc),
        updated_at: record.updated_hlc.map(time_of),
        config,
    }
}

fn destroyed_of(record: &DestroyedRecord) -> DestroyedProject {
    let count = |value: i64| u64::try_from(value).unwrap_or(0);
    DestroyedProject {
        project_id: record.project_id.clone(),
        destroyed_at: record.destroyed_at.clone(),
        objects: count(record.object_count),
        files: count(record.file_count),
        bytes: count(record.byte_count),
        manifest_digest: record.manifest_digest.clone(),
        name_digest: record.name_digest.clone(),
    }
}

/// 本机当前项目的 ID（没有 `--project` 时命令作用的项目）；没有可用项目时为 `None`。
fn context_id(runtime: &Runtime) -> Option<String> {
    project::current(&runtime.global, None)
        .ok()
        .map(|current| current.record.id)
}

fn acquire_lock(runtime: &Runtime) -> Result<LifecycleLock, CommandError> {
    LifecycleLock::acquire(&runtime.locations.data_dir.path, LOCK_TIMEOUT).map_err(command_error)
}

/// 命令作用的项目（PRJ-004）：`--project` > `project use` 的上下文 > 默认项目。
/// 导入、批次、文档与随手记等项目作用域的命令复用它。
pub(super) fn target(
    engine: &Engine,
    explicit: Option<&str>,
) -> Result<(Arc<Runtime>, project::Current), CommandError> {
    let runtime = engine.runtime()?;
    let current = project::current(&runtime.global, explicit).map_err(command_error)?;
    engine.check_mcp_project(explicit, &current.record.id)?;
    Ok((runtime, current))
}

/// `project create` 之后的下一步建议（PLT-018）：导入资料。新项目不会自动成为当前项目，所以建议带 `--project <项目 ID>`
/// （已经是当前项目时不带）。只插值项目 ID，不插值任何名称。
fn create_next_steps(data: &Value) -> Vec<String> {
    let Some(id) = super::id_text(data, "/id") else {
        return Vec::new();
    };
    if data.pointer("/current").and_then(Value::as_bool) == Some(true) {
        return vec![
            "clairmap import <路径> --recursive  # 导入客户提供的资料到这个项目".to_string(),
        ];
    }
    vec![
        format!(
            "clairmap import <路径> --recursive --project {id}  # 导入客户提供的资料到这个项目"
        ),
        format!("clairmap project use {id}  # 或先把它设为当前项目，之后的命令默认作用于它"),
    ]
}

// ---------------------------------------------------------------------------------------------
// 命令实现
// ---------------------------------------------------------------------------------------------

fn create(engine: &Engine, params: ProjectCreateParams) -> Result<ProjectDetail, CommandError> {
    let runtime = engine.runtime()?;
    let input = NewProject {
        company_name: params.company_name,
        short_name: params.short_name,
        project_name: params.project_name,
        english_name: params.english_name,
        aliases: params.alias,
        uscc: params.uscc,
        project_type: params.project_type,
        period_start: params.period_start,
        period_end: params.period_end,
        authorization: params.authorization,
        tags: params.tag,
        remark: params.remark,
    };
    // 先校验再取锁：输入有误时不必等别的进程。
    input.validate().map_err(command_error)?;
    let lock = acquire_lock(&runtime)?;
    let record = project::create(&runtime.project_env(), &lock, &input).map_err(command_error)?;
    drop(lock);
    Ok(detail_of(
        &record,
        context_id(&runtime).as_deref(),
        Vec::new(),
    ))
}

fn list(engine: &Engine, params: &ProjectListParams) -> Result<ProjectList, CommandError> {
    let runtime = engine.runtime()?;
    let records = project::list_records(&runtime.global).map_err(command_error)?;
    let permitted = |id: &String| {
        engine
            .mcp_access
            .as_ref()
            .is_none_or(|access| access.projects.contains(id))
    };
    let current = project::current(&runtime.global, None)
        .ok()
        .filter(|current| permitted(&current.record.id));
    let current_id = current.as_ref().map(|current| current.record.id.clone());
    let destroyed = if params.destroyed && engine.mcp_access.is_none() {
        project::destroyed_records(&runtime.global)
            .map_err(command_error)?
            .iter()
            .map(destroyed_of)
            .collect()
    } else {
        Vec::new()
    };
    Ok(ProjectList {
        current_id: current_id.clone(),
        current_source: current.map(|current| match current.source {
            CurrentSource::Argument => ProjectSource::Argument,
            CurrentSource::Context => ProjectSource::Context,
            CurrentSource::Default => ProjectSource::Default,
        }),
        projects: records
            .iter()
            .filter(|record| permitted(&record.id))
            .map(|record| summary_of(record, current_id.as_deref()))
            .collect(),
        destroyed,
    })
}

fn show(engine: &Engine, params: &ProjectTargetParams) -> Result<ProjectDetail, CommandError> {
    let (runtime, current) = target(engine, params.project.as_deref())?;
    let config = config_items(&runtime, &current.record.id)?;
    Ok(detail_of(
        &current.record,
        context_id(&runtime).as_deref(),
        config,
    ))
}

fn use_project(
    engine: &Engine,
    params: &ProjectUseParams,
) -> Result<ProjectUseResult, CommandError> {
    let runtime = engine.runtime()?;
    let chosen = project::select(&runtime.global, &params.project).map_err(command_error)?;
    let (record, previous_id) =
        project::use_project(&runtime.project_env(), &chosen.id).map_err(command_error)?;
    Ok(ProjectUseResult {
        project: summary_of(&record, Some(&record.id)),
        previous_id,
    })
}

fn set(engine: &Engine, params: ProjectSetParams) -> Result<ProjectSetResult, CommandError> {
    let (runtime, current) = target(engine, params.project.as_deref())?;
    let patch = ProjectPatch {
        company_name: params.company_name,
        short_name: params.short_name,
        project_name: params.project_name,
        english_name: params.english_name,
        uscc: params.uscc,
        project_type: params.project_type,
        period_start: params.period_start,
        period_end: params.period_end,
        authorization: params.authorization,
        remark: params.remark,
        alias_add: params.alias_add,
        alias_remove: params.alias_remove,
        tag_add: params.tag_add,
        tag_remove: params.tag_remove,
    };
    let lock = acquire_lock(&runtime)?;
    let edited = project::edit(&runtime.project_env(), &lock, &current.record.id, &patch)
        .map_err(command_error)?;
    drop(lock);
    let config = config_items(&runtime, &edited.record.id)?;
    Ok(ProjectSetResult {
        project: detail_of(&edited.record, context_id(&runtime).as_deref(), config),
        changed: edited.changed.iter().map(ToString::to_string).collect(),
        promoted: edited.promoted,
        new_default_id: edited.new_default_id,
    })
}

fn set_archived(
    engine: &Engine,
    params: &ProjectTargetParams,
    archive: bool,
) -> Result<ProjectStateResult, CommandError> {
    let (runtime, current) = target(engine, params.project.as_deref())?;
    let lock = acquire_lock(&runtime)?;
    let (record, changed) =
        project::set_archived(&runtime.project_env(), &current.record.id, archive)
            .map_err(command_error)?;
    drop(lock);
    Ok(ProjectStateResult {
        project: summary_of(&record, context_id(&runtime).as_deref()),
        changed,
    })
}

fn delete(engine: &Engine, params: &ProjectDeleteParams) -> Result<DestroyedProject, CommandError> {
    if !params.yes {
        return Err(CommandError::usage(
            "彻底删除项目不可恢复，必须显式确认：加 --yes（在交互终端里命令行会先询问）",
        ));
    }
    let runtime = engine.runtime()?;
    let chosen = project::select(&runtime.global, &params.project).map_err(command_error)?;
    let lock = acquire_lock(&runtime)?;
    let deleted = project::delete_project(&runtime.project_env(), &chosen.id, &lock)
        .map_err(command_error)?;
    drop(lock);
    if !deleted.wal_truncated {
        // 项目已经删除；只是全局库的 WAL 暂时没能截断（别的进程占着）。提示用户，不算失败。
        engine.push_notices(vec![crate::runtime::wal_notice()]);
    }
    Ok(destroyed_of(&deleted.record))
}

// ---------------------------------------------------------------------------------------------
// 项目层配置（ARC-013、ADR-0033 第 6 节）
// ---------------------------------------------------------------------------------------------

/// 项目层 `display.mask_secrets = false` 的提示：只能收紧，关不掉本机已开启的遮挡。
const MASK_FALSE_NOTICE: &str = "项目层的 display.mask_secrets 只能打开遮挡：设为 false 等于没有设置，不会关闭本机（全局文件或环境变量）已开启的遮挡";

fn config_set(
    engine: &Engine,
    params: &ProjectConfigSetParams,
) -> Result<ProjectConfigChangeResult, CommandError> {
    let info = config::find_key(&params.key).map_err(|error| config_command_error(&error))?;
    config::check_project_key(info).map_err(|error| config_command_error(&error))?;
    let value =
        config::parse_value(info, &params.value).map_err(|error| config_command_error(&error))?;
    let text = config::value_text(&value);
    let (runtime, current) = target(engine, params.project.as_deref())?;
    let result = change_project_config(
        engine,
        &runtime,
        current.record.id,
        &info.path,
        Some(info),
        Some(text),
    )?;
    if info.path == MASK_SECRETS_KEY && engine.via == clairmap_contracts::audit::Via::Cli {
        engine.push_notices(vec![super::config::MASK_SCOPE_NOTICE.to_string()]);
    }
    if info.path == MASK_SECRETS_KEY && value.as_bool() == Some(false) {
        engine.push_notices(vec![MASK_FALSE_NOTICE.to_string()]);
    }
    Ok(result)
}

/// 删除项目层的一个键。键不认识或不允许在项目层设置时，只要该项目的项目层里**确实存着这一行**（更新版本的程序写入的、
/// 或以后移出白名单的键），照样删除：读不回来的行会让该项目的导入、随手记与其余项目层命令以 `USAGE` 失败，
/// 而它们只能靠删除清掉（错误提示与 command-api.md 11.8 给的正是这个办法）。库里没有这一行时，键不合规仍是 `USAGE`。
///
/// 键合规（去掉首尾空白后是允许的键）时按规范键删除；但库里没有规范键、却存着用户给的原文键（如带首尾空白的
/// `" import.skip_hidden"`，只可能由别的版本或直接改库写入，读取时按原文比对、读不回来）时，回落到按原文删除，
/// 否则这类行永远删不掉。
fn config_unset(
    engine: &Engine,
    params: &ProjectConfigUnsetParams,
) -> Result<ProjectConfigChangeResult, CommandError> {
    let refusal = match config::find_key(&params.key)
        .and_then(|info| config::check_project_key(info).map(|()| info))
    {
        Ok(info) => {
            let (runtime, current) = target(engine, params.project.as_deref())?;
            if params.key != info.path {
                let stored = project::config_values(&runtime.global, &current.record.id)
                    .map_err(command_error)?;
                let has = |wanted: &str| stored.iter().any(|(key, _)| key == wanted);
                if !has(&info.path) && has(&params.key) {
                    return change_project_config(
                        engine,
                        &runtime,
                        current.record.id,
                        &params.key,
                        Some(info),
                        None,
                    );
                }
            }
            return change_project_config(
                engine,
                &runtime,
                current.record.id,
                &info.path,
                Some(info),
                None,
            );
        }
        Err(error) => config_command_error(&error),
    };
    // 还没有全局库时不可能存着任何项目层的行：直接报用法错误，不为一个写错的键触发初始化。
    let data_dir = engine.locations()?.data_dir.path;
    if !crate::runtime::exists(&data_dir.join(crate::runtime::GLOBAL_DB_FILE)) {
        return Err(refusal);
    }
    let (runtime, current) = target(engine, params.project.as_deref())?;
    let stored =
        project::config_values(&runtime.global, &current.record.id).map_err(command_error)?;
    let Some(key) = [params.key.as_str(), params.key.trim()]
        .into_iter()
        .find(|wanted| stored.iter().any(|(key, _)| key == wanted))
        .map(str::to_string)
    else {
        return Err(refusal);
    };
    let info = config::find_key(&key).ok().filter(|info| info.path == key);
    change_project_config(engine, &runtime, current.record.id, &key, info, None)
}

/// 设置或删除项目层的一个键（`config-set` 与 `config-unset` 共用）：没有变化时不写库、不记审计。`info` 为 `None` 只出现在
/// 删除本程序不认识的键时。
///
/// 审计写在全局链，`target` 是项目 ID：遮挡模式记 `mask_mode_change`（`detail = {key, enabled}`，`enabled` 是项目层操作后的值，
/// 删除时为 `false`），其他键记 `config_change`（`detail = {key}`，只记键名；删除的原文键不是合法的标识字符时记 `unrecognized`）。
/// 业务写入与事件同事务提交。
fn change_project_config(
    engine: &Engine,
    runtime: &Runtime,
    id: String,
    key: &str,
    info: Option<&KeyInfo>,
    text: Option<String>,
) -> Result<ProjectConfigChangeResult, CommandError> {
    let data_dir = &runtime.locations.data_dir.path;

    // 先确认修改之后各层能合成：不合规时在写入之前以 USAGE 失败，不会出现“已经改了、结果却报错”。
    // - 设置：全局文件、环境变量与该项目其他键都要合规；这个键自己的新值刚校验过，所以把它排除在外。
    //   其他键读不回来时报错，提示先删除那个键（删除总是可行的，见 `config_unset`）；
    // - 删除：只核对全局文件与环境变量，该项目别的读不回来的行不挡删除（否则两条坏行互相挡住，谁也删不掉）。
    let stored = project::config_values(&runtime.global, &id).map_err(command_error)?;
    let others: Vec<(String, String)> = stored
        .iter()
        .filter(|(stored_key, _)| stored_key != key)
        .cloned()
        .collect();
    let others = if text.is_some() {
        others
    } else {
        config::split_project_rows(&others).0
    };
    config::resolve(data_dir, engine.env(), Some(&others))
        .map_err(|error| config_command_error(&error))?;

    let key_detail = |detail: AuditDetail| {
        if crate::infra::db::is_safe_token(key) {
            detail.id("key", key)
        } else {
            detail.label("key", "unrecognized")
        }
    };
    let (action, detail) = if key == MASK_SECRETS_KEY {
        (
            AuditAction::MaskModeChange,
            key_detail(AuditDetail::new()).flag("enabled", text.as_deref() == Some("true")),
        )
    } else {
        (AuditAction::ConfigChange, key_detail(AuditDetail::new()))
    };
    let lock = acquire_lock(runtime)?;
    let changed = project::set_config(
        &runtime.project_env(),
        &lock,
        &id,
        key,
        text.as_deref(),
        action,
        detail,
    )
    .map_err(command_error)?;
    drop(lock);

    // 结果只按读得回来的行合成；还有别的读不回来的行时另给提示（删除之后它们仍会挡住导入与随手记）。
    let stored = project::config_values(&runtime.global, &id).map_err(command_error)?;
    let (readable, unreadable) = config::split_project_rows(&stored);
    let resolved = config::resolve(data_dir, engine.env(), Some(&readable))
        .map_err(|error| config_command_error(&error))?;
    if !unreadable.is_empty() {
        engine.push_notices(vec![format!(
            "项目 {id} 的项目层还有读不回来的设置：{}。它们会让这个项目的导入与随手记以用法错误失败；\
             用 clairmap project config-unset <键> 逐个删除，或升级程序",
            unreadable
                .iter()
                .map(|key| crate::text::safe_display(key))
                .collect::<Vec<_>>()
                .join("、")
        )]);
    }
    Ok(ProjectConfigChangeResult {
        project_id: id,
        key: key.to_string(),
        project_value: info.and_then(|info| resolved.project_value(info)),
        entry: info.map(|info| resolved.entry(info)),
        changed,
    })
}

/// 字节数的人读形式。
fn human_bytes(bytes: u64) -> String {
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

/// `project delete` 的确认内容（SEC-011）：被删除的项目、规模与后果。默认项目与不存在的项目在这里就报错，不再询问。
/// 确认之后要执行的参数把 `project` 固定为解析出的完整项目 ID，确认的对象与执行的对象因此是同一个（RUN-13）。
fn delete_confirmation(engine: &Engine, params: &Value) -> Result<Confirmation, CommandError> {
    let params: ProjectDeleteParams = serde_json::from_value(params.clone())
        .map_err(|_| CommandError::usage("参数无效：不符合 project.delete 的参数 Schema"))?;
    let runtime = engine.runtime()?;
    let record = project::select(&runtime.global, &params.project).map_err(command_error)?;
    if record.is_default {
        return Err(command_error(ProjectError::DefaultProtected));
    }
    let (objects, files, bytes) =
        project::project_size(&runtime.project_env(), &record.id).map_err(command_error)?;
    let attrs = &record.attrs;
    let shown = |value: &Option<String>| value.clone().unwrap_or_else(|| "（未填写）".to_string());
    let text = format!(
        "将彻底删除下面的项目：\n  公司全称：{}\n  公司简称：{}\n  项目名称：{}\n  项目 ID：{}\n  内容：{objects} 个加密对象，项目目录共 {files} 个文件、{}\n\
         删除时先销毁项目密钥，之后无法再解密该项目的任何内容；不设宽限期，不可恢复。\n\
         （全局库只保留一条不含名称的销毁记录。）",
        shown(&attrs.company_name),
        shown(&attrs.short_name),
        shown(&attrs.project_name),
        record.id,
        human_bytes(bytes),
    );
    let pinned = ProjectDeleteParams {
        project: record.id.clone(),
        yes: params.yes,
    };
    Ok(Confirmation {
        text,
        params: serde_json::to_value(pinned)
            .map_err(|_| CommandError::new(ErrorCode::Internal, "确认参数无法序列化"))?,
    })
}
