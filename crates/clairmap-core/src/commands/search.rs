//! 单项目与显式跨项目检索命令。

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::cli::{CommandAdvice, ErrorCode};
use clairmap_contracts::search::*;
use clairmap_contracts::search_filter::{SearchFilter, SearchFilterParams};
use clairmap_contracts::search_query::{SearchQuery, SearchQueryParams};
use serde_json::Value;

use crate::Engine;
use crate::infra::crypto::keystore::{MasterKey, ProjectKeys, open_project_keys};
use crate::infra::db::{
    DbError, DbKind, MigrationError, MigrationStatus, ReadOnlyDb, SqlErrorKind,
};
use crate::infra::ids::HmacIds;
use crate::modules::search::{
    filter, project_text,
    structured::{self, QueryError},
};
use crate::modules::{ingest, parse, project, search};
use crate::runtime::RuntimeError;
use project::{LifecycleLock, ProjectError, ProjectSession, ProjectState};

use super::PROJECT_ARG;
use super::mention::ENTITY_TYPES;
use super::project::target;
use super::{ArgSpec, CommandError, CommandSpec, Effect, Example, Group, Reply, Scope, WriteWhen};

pub(super) const GROUPS: &[Group] = &[Group {
    name: "search",
    summary: "在项目内检索资料原文、名称与来源",
}];

const TEXT_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("query", "关键词", "要检索的关键词"),
    ArgSpec::flag("stdin", "脚本用：从非终端标准输入读一行 UTF-8"),
    PROJECT_ARG,
    ArgSpec::flag("all_projects", "检索所有可读项目（含归档）"),
    ArgSpec::option("doc", "文档 ID", "只搜指定的文档"),
    ArgSpec::option("limit", "条数", "最多返回的命中数（1–200，缺省 50）").integer(),
    ArgSpec::flag("mask", "只显示安全身份与数字坐标"),
];
const PROJECT_TEXT_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::positional(
        "query",
        "关键词",
        "多个词用空白分隔，同一份资料须命中全部查询组",
    )
    .required(),
    ArgSpec::option("document", "文档 ID", "只搜指定文档"),
    ArgSpec::option("limit", "条数", "每页命中数（1–50，缺省 20）").integer(),
    super::entity::CURSOR,
];
const STATUS_ARGS: &[ArgSpec] = &[PROJECT_ARG];
const RUN_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::flag("retry_failed", "重排当前失败目标"),
    ArgSpec::flag("rebuild", "从资料重建索引"),
    ArgSpec::option("budget_secs", "秒数", "本轮协作预算（1–300，缺省 30）").integer(),
];
const QUERY_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    super::entity::DOC,
    ArgSpec::option("entity_type", "类型", "实体类型，如 ip、credential").choices(ENTITY_TYPES),
    super::entity::STATE,
    ArgSpec::option("evidence_source", "证据来源", "证据生产来源，不是资料出处")
        .choices(&["rule", "plugin", "model", "human"]),
    ArgSpec::option(
        "attr",
        "键=值",
        "等值证据属性（目前支持 credential_kind），可重复",
    )
    .many(),
    ArgSpec::option(
        "normalized",
        "规范值",
        "非秘密实体的完整规范值（目前支持 ip）",
    ),
    ArgSpec::option(
        "observed_from",
        "时间",
        "可信观测下界（UTC，含；当前没有生产者）",
    ),
    ArgSpec::option("observed_until", "时间", "可信观测上界（UTC，不含）"),
    ArgSpec::option("evidence_hlc_from", "毫秒:计数", "证据入库 HLC 下界（含）"),
    ArgSpec::option(
        "evidence_hlc_until",
        "毫秒:计数",
        "证据入库 HLC 上界（不含）",
    ),
    ArgSpec::option("limit", "条数", "条数上限（1–200，缺省 50）").integer(),
    super::entity::CURSOR,
];
const FILTER_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("query", "关键词", "字面关键词；省略时列举符合条件的资料"),
    ArgSpec::flag("stdin", "脚本用：从非终端标准输入读一行 UTF-8"),
    PROJECT_ARG,
    super::entity::DOC,
    ArgSpec::flag("all_projects", "有关键词时检索所有可读项目（含归档）"),
    ArgSpec::option("entity_type", "类型", "须有活证据支持的实体类型，可重复")
        .choices(ENTITY_TYPES)
        .many(),
    ArgSpec::option("entity_state", "实体状态", "按活实体的审阅状态筛选").choices(&[
        "candidate",
        "confirmed",
        "rejected",
    ]),
    ArgSpec::option("kind", "种类", "按首个活出处区分文件和随手记").choices(&["file", "note"]),
    ArgSpec::option(
        "category",
        "类别 ID",
        "按生效类别筛选，类别见 class list，未分类用 uncategorized",
    ),
    ArgSpec::option("file_type", "格式", "文件扩展名，可重复；无扩展名用 -").many(),
    ArgSpec::option(
        "source",
        "资料来源",
        "某个活出处的有效来源等于此值（ASCII 不分大小写）",
    ),
    ArgSpec::option("imported_from", "时间", "该出处导入时间下界（UTC，含）"),
    ArgSpec::option("imported_until", "时间", "该出处导入时间上界（UTC，不含）"),
    ArgSpec::option("parse_state", "解析状态", "最新解析状态，可重复")
        .choices(&[
            "pending",
            "parsed",
            "failed",
            "unsupported",
            "blocked",
            "held",
            "none",
        ])
        .many(),
    ArgSpec::option("limit", "条数", "最多返回的结果数（1–200，缺省 50）").integer(),
    ArgSpec::option("cursor", "游标", "仅无关键词时，从上一页接续"),
];

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::conditional_read(
            "search.text",
            "搜索连续的字面文字",
            validate_text,
            &[WriteWhen {
                matches: |p| p.all_projects,
                audit: &[AuditAction::SearchAll],
            }],
            text,
        )
        .scope(Scope::Project)
        .needs_state()
        .args(TEXT_ARGS)
        .sample(|_, _| serde_json::json!({"query": "示例", "all_projects": true}))
        .examples(&[
            Example {
                note: "在当前项目搜索两字词",
                command: "clairmap search text 密码",
            },
            Example {
                note: "检索全部可读项目（含归档）",
                command: "clairmap search text 密码 --all-projects",
            },
            Example {
                note: "从标准输入传关键词",
                command: "clairmap search text --stdin",
            },
        ])
        .next_steps(search_steps),
        CommandSpec::engine(
            "search.project-text",
            "在当前项目检索活资料，空白分隔的多个词按组查询。口令同义词自动扩展，同一份资料须命中全部组，返回各词的原值窗口及来源",
            project_text_command,
        )
        .mcp("search")
        .scope(Scope::Project)
        .needs_state()
        .args(PROJECT_TEXT_ARGS)
        .local_only()
        .sample(|_, _| serde_json::json!({"query":"示例"}))
        .qa_view(super::qa_tools::PROJECT_TEXT)
        .examples(&[Example {
            note: "搜索当前项目的活资料",
            command: "clairmap search project-text 示例",
        }]),
        CommandSpec::engine("search.query", "按同一条有效证据查询实体", structured_query)
            .scope(Scope::Project)
            .needs_state()
            .args(QUERY_ARGS)
            .qa_view(super::qa_tools::SEARCH_QUERY)
            .examples(&[Example {
                note: "查询完整 IP 规范值",
                command: "clairmap search query --entity-type ip --normalized 192.0.2.17",
            }]),
        CommandSpec::conditional_read(
            "search.filter",
            "组合资料、图证据与全文条件",
            validate_filter,
            &[WriteWhen {
                matches: |p| p.all_projects,
                audit: &[AuditAction::SearchAll],
            }],
            filter_search,
        )
        .scope(Scope::Project)
        .needs_state()
        .args(FILTER_ARGS)
        .sample(|_, _| serde_json::json!({"query":"示例", "all_projects":true, "kind":"file"}))
        .examples(&[
            Example {
                note: "只找 CSV 文件的全文命中",
                command: "clairmap search filter 示例 --file-type csv",
            },
            Example {
                note: "分页列举排队或尚无解析结果的文件",
                command: "clairmap search filter --kind file --parse-state pending",
            },
        ])
        .next_steps(search_steps),
        CommandSpec::engine(
            "search.index-status",
            "查看索引的覆盖状态，不启动补建",
            index_status,
        )
        .scope(Scope::Project)
        .needs_state()
        .args(STATUS_ARGS)
        .examples(&[Example {
            note: "查看当前项目的索引",
            command: "clairmap search index-status",
        }]),
        CommandSpec::engine(
            "search.index-run",
            "补建或续跑项目索引，也可用于归档项目",
            index_run,
        )
        .effect(Effect::Write)
        .audit(&[AuditAction::SearchIndex])
        .scope(Scope::Project)
        .needs_state()
        .args(RUN_ARGS)
        .sample(|_, _| serde_json::json!({}))
        .examples(&[Example {
            note: "补建或续跑 30 秒",
            command: "clairmap search index-run",
        }]),
    ]
}

pub(super) fn fixed_error(error: DbError) -> CommandError {
    match error {
        DbError::Busy { .. } | DbError::OpConflict => {
            CommandError::new(ErrorCode::Conflict, "项目库或索引维护正忙，结束后重试")
        }
        DbError::Sql(error) if error.kind() == SqlErrorKind::Busy => {
            CommandError::new(ErrorCode::Conflict, "项目库正忙，稍后重试")
        }
        DbError::InvalidOptions("索引格式不兼容") => incompatible(),
        DbError::InvalidOptions("索引空间不足") => index_space_error(),
        DbError::Sql(error) if error.is_disk_full() => index_space_error(),
        DbError::Io { .. } | DbError::Audit(_) => {
            CommandError::new(ErrorCode::Internal, "索引或审计操作未完成")
        }
        error => crate::runtime::fixed_database_error(
            &error,
            "项目库或索引的完整性检查失败",
            "项目库操作没有完成",
        ),
    }
}

/// 跨项目检索要在全局库记账，记不成就不给结果。
fn all_projects_error(error: &DbError) -> CommandError {
    crate::runtime::fixed_database_error(
        error,
        "全局库的完整性检查失败",
        "无法完成跨项目检索或全局审计",
    )
}

/// 别的进程占着项目库，等不到锁。
fn upgrade_blocked(error: &ProjectError) -> bool {
    match error {
        ProjectError::Db(DbError::Busy { .. } | DbError::OpConflict) => true,
        ProjectError::Db(DbError::Migration(MigrationError::StepFailed { source, .. })) => {
            source.kind() == SqlErrorKind::Busy
        }
        _ => false,
    }
}

/// 只读打开后版本对不上的说明：记录坏了的、比程序新的、还没升级的。桌面按提示代码区分。`what` 是“全局库”或“项目库”。
pub(super) fn version_problem(
    status: &MigrationStatus,
    what: &str,
    upgrade: impl FnOnce() -> String,
) -> Option<CommandError> {
    if status.is_clean() {
        None
    } else if status.damaged() {
        Some(
            CommandError::new(
                ErrorCode::Integrity,
                format!("{what}的版本记录缺了或被改动，和库里的表对不上"),
            )
            .with_advice(CommandAdvice::new(
                crate::runtime::DB_DAMAGED,
                "运行 clairmap doctor 查看详情与修复建议",
            )),
        )
    } else if status.only_behind() {
        Some(
            CommandError::new(
                ErrorCode::Conflict,
                format!("{what}版本不匹配，请先升级{what}"),
            )
            .with_advice(CommandAdvice::new(crate::runtime::DB_BEHIND, upgrade())),
        )
    } else {
        Some(crate::runtime::newer_database(what))
    }
}

/// 同 [`version_problem`]，项目库的。
pub(super) fn project_version_problem(
    status: &MigrationStatus,
    project: &str,
) -> Option<CommandError> {
    version_problem(status, "项目库", || {
        format!("运行 clairmap project stats --project {project} 升级项目库，再重试。")
    })
}

fn index_space_error() -> CommandError {
    CommandError::new(
        ErrorCode::Internal,
        "空间不足，索引待办已保留，腾出空间后重试",
    )
}

fn project_error(error: ProjectError) -> CommandError {
    match error {
        ProjectError::Db(error) => fixed_error(error),
        _ => super::project::command_error(error),
    }
}

fn incompatible() -> CommandError {
    CommandError::new(
        ErrorCode::Conflict,
        "索引格式不兼容；运行 search index-run --rebuild 重建",
    )
}

pub(super) struct ReadTarget {
    pub(super) locations: crate::paths::Locations,
    master: MasterKey,
    pub(super) registry: ReadOnlyDb,
    pub(super) project: String,
    pub(super) config: Vec<(String, String)>,
    pub(super) state: Option<ProjectState>,
}

pub(super) fn read_target(
    engine: &Engine,
    explicit: Option<&str>,
) -> Result<ReadTarget, CommandError> {
    read_target_with_init(engine, explicit, true)
}

pub(super) fn read_target_with_init(
    engine: &Engine,
    explicit: Option<&str>,
    init: bool,
) -> Result<ReadTarget, CommandError> {
    let locations = engine.locations()?;
    // 全新环境仍遵循 PLT-005；已经存在的库走真只读路径。
    if init && !crate::runtime::data_present(&locations.data_dir.path) {
        engine.runtime()?;
    }
    let (master, registry) = open_registry(engine, &locations, registry_error)?;
    let selected = project::search_current(&registry, explicit).map_err(project_error)?;
    engine.check_mcp_project(explicit, &selected.id)?;
    Ok(ReadTarget {
        locations,
        master,
        registry,
        project: selected.id,
        config: selected.values,
        state: Some(selected.state),
    })
}

/// 只读打开全局库，读项目登记与项目层配置。它们也按这一版的表结构读，旧库先照正常打开升级；
/// 直接读会缺表，和真的坏了分不清。
pub(super) fn open_registry(
    engine: &Engine,
    locations: &crate::paths::Locations,
    failed: impl Fn(RuntimeError) -> CommandError,
) -> Result<(MasterKey, ReadOnlyDb), CommandError> {
    let open = || crate::runtime::open_search_registry(locations).map_err(&failed);
    let opened = wait_while_busy(engine, open)?;
    let status = opened
        .1
        .migration_status(&project::global_db_modules())
        .map_err(|error| failed(error.into()))?;
    if status.is_clean() {
        return Ok(opened);
    }
    if !status.only_behind() {
        // 不认识的库上不接着干。
        return version_problem(&status, "全局库", String::new).map_or(Ok(opened), Err);
    }
    drop(opened);
    wait_while_busy(engine, || engine.runtime())?;
    wait_while_busy(engine, open)
}

pub(super) fn registry_error(error: RuntimeError) -> CommandError {
    match error {
        RuntimeError::Db(error) => fixed_error(error),
        other => other.into(),
    }
}

pub(super) fn fixed_read_target(
    locations: &crate::paths::Locations,
    id: &str,
) -> Result<ReadTarget, CommandError> {
    if !crate::infra::ids::is_uuid_v7(id) {
        return Err(CommandError::usage("须固定一个完整项目 ID"));
    }
    let (master, registry) =
        crate::runtime::open_search_registry(locations).map_err(registry_error)?;
    let status = registry
        .migration_status(&project::global_db_modules())
        .map_err(fixed_error)?;
    if let Some(problem) = version_problem(&status, "全局库", || {
        "重新运行一次，全局库会先升级".to_owned()
    }) {
        return Err(problem);
    }
    Ok(ReadTarget {
        locations: locations.clone(),
        master,
        registry,
        project: id.to_owned(),
        config: Vec::new(),
        state: None,
    })
}

/// 只读命令遇到旧程序留下的项目库，要不要自己先升级。桌面打开项目时有单独的升级一步，会写明进度，
/// 靠这些命令报版本冲突来触发，所以桌面上不升级。
pub(super) fn upgrades_on_read(engine: &Engine) -> bool {
    engine.via != Via::Gui
}

/// 项目库被占着、版本又一直没动时，最多等这么久。打开一次自己会等 5 秒，这里不另外睡。
const UPGRADE_WAIT: Duration = Duration::from_secs(30);

fn interrupted(engine: &Engine) -> bool {
    engine
        .interrupt()
        .is_some_and(|flag| flag.load(Ordering::Relaxed))
}

/// 别的命令正在升级时独占那个库，这一刻只读也打不开：等它放开。
fn wait_while_busy<T>(
    engine: &Engine,
    open: impl Fn() -> Result<T, CommandError>,
) -> Result<T, CommandError> {
    wait_while_busy_until(engine, Instant::now() + UPGRADE_WAIT, open)
}

fn wait_while_busy_until<T>(
    engine: &Engine,
    deadline: Instant,
    open: impl Fn() -> Result<T, CommandError>,
) -> Result<T, CommandError> {
    loop {
        match open() {
            Err(error)
                // 带提示代码的结果已说明原因，例如等待升级已超时。
                if error.code == ErrorCode::Conflict
                    && error.advice.is_none()
                    && Instant::now() < deadline
                    && !interrupted(engine) =>
            {
                std::thread::sleep(
                    Duration::from_millis(100).min(deadline.saturating_duration_since(Instant::now())),
                );
            }
            opened => return opened,
        }
    }
}

/// 只读打开项目库。`upgrade` 为真而库只差升级时，先照正常打开升级一次（留备份、记审计），再重新只读打开。
/// 库坏了、比程序新的不在这里处理，原样交给调用方核对。
pub(super) fn open_upgraded<T>(
    engine: &Engine,
    project: &str,
    upgrade: bool,
    open: impl Fn() -> Result<T, CommandError>,
    db: impl Fn(&T) -> &ReadOnlyDb,
) -> Result<T, CommandError> {
    if !upgrade {
        return open();
    }
    let deadline = Instant::now() + UPGRADE_WAIT;
    let _wait = crate::infra::db::OpenWaitScope::until(deadline);
    let open_when_free = || wait_while_busy_until(engine, deadline, &open);
    let opened = open_when_free()?;
    let modules = crate::modules::project_db_modules(&DbKind::Project {
        project_id: project.to_owned(),
    });
    let before = db(&opened)
        .migration_status(&modules)
        .map_err(fixed_error)?;
    if !before.only_behind() {
        return Ok(opened);
    }
    // 升级可能要独占项目库，自己的只读连接先关掉。
    drop(opened);
    let runtime = engine.runtime()?;
    while let Err(error) = project::open_session_for_read(&runtime.project_env(), project) {
        if !upgrade_blocked(&error) {
            return Err(super::project::command_error(error));
        }
        let read = match open() {
            Ok(again) => db(&again).migration_status(&modules).ok(),
            Err(error) if error.code == ErrorCode::Conflict && error.advice.is_none() => None,
            Err(error) => return Err(error),
        };
        if read.as_ref().is_some_and(MigrationStatus::is_clean) {
            break;
        }
        if Instant::now() < deadline && !interrupted(engine) {
            std::thread::sleep(
                Duration::from_millis(100).min(deadline.saturating_duration_since(Instant::now())),
            );
            continue;
        }
        let state = if read.as_ref() == Some(&before) {
            "项目库没有改动，"
        } else {
            "升级还没有做完，"
        };
        return Err(CommandError::new(
            ErrorCode::Conflict,
            "这个项目要先升级，没有升级成：别的程序正在写项目库",
        )
        .with_hint(format!(
            "{state}资料没有损坏。等它做完，或关掉占着项目库的程序（另一个 clairmap、备份或杀毒软件），再运行一次。"
        )));
    }
    open_when_free()
}

impl ReadTarget {
    /// 旧库先升级再打开，见 [`open_upgraded`]。库坏了、比程序新的，这里就停；不升级（桌面）的旧库照样打开，要新表结构的调用方
    /// 自己再核一次（[`Self::check_migrations`]）。
    pub(super) fn open_current(
        &self,
        engine: &Engine,
        upgrade: bool,
    ) -> Result<ReadOnlyDb, CommandError> {
        let db = open_upgraded(engine, &self.project, upgrade, || self.open(), |db| db)?;
        let status = self.migration_status(&db)?;
        if !upgrade && status.only_behind() {
            return Ok(db);
        }
        project_version_problem(&status, &self.project).map_or(Ok(db), Err)
    }

    fn migration_status(&self, db: &ReadOnlyDb) -> Result<MigrationStatus, CommandError> {
        let modules = crate::modules::project_db_modules(&DbKind::Project {
            project_id: self.project.clone(),
        });
        db.migration_status(&modules).map_err(fixed_error)
    }

    pub(super) fn open(&self) -> Result<ReadOnlyDb, CommandError> {
        project::open_project_db_inspect(&self.master, &self.locations.data_dir.path, &self.project)
            .map_err(project_error)
    }

    pub(super) fn dir(&self) -> std::path::PathBuf {
        project::project_dir(&self.locations.data_dir.path, &self.project)
    }

    pub(super) fn split_signer(
        &self,
    ) -> crate::modules::resolve::ReadResult<crate::infra::crypto::keystore::ClientIdentity> {
        super::entity::read_split_signer(&self.locations, &self.master)
    }

    pub(super) fn keys(&self) -> Result<ProjectKeys, CommandError> {
        open_project_keys(&self.master, &self.dir(), &self.project)
            .map_err(|error| project_error(error.into()))
    }

    pub(super) fn check_migrations(&self, db: &ReadOnlyDb) -> Result<(), CommandError> {
        project_version_problem(&self.migration_status(db)?, &self.project).map_or(Ok(()), Err)
    }

    pub(super) fn live_operation(&self) -> bool {
        structured::live_operation(
            &self.dir().join(project::PROJECT_DB_FILE),
            &self
                .locations
                .data_dir
                .path
                .join(crate::runtime::GLOBAL_DB_FILE),
        )
    }

    pub(super) fn recheck(&self) -> Result<(), CommandError> {
        if !project::search_readable(&self.registry, &self.project).map_err(project_error)? {
            return Err(CommandError::new(ErrorCode::Conflict, "项目状态已变化"));
        }
        Ok(())
    }

    fn check_paging(&self, writing: bool, has_cursor: bool) -> Result<(), CommandError> {
        if has_cursor && (writing || self.live_operation()) {
            return Err(CommandError::new(
                ErrorCode::Conflict,
                "项目或全局有进行中的长操作；收尾后请从首页开始",
            ));
        }
        Ok(())
    }
}

fn index_status(
    engine: &Engine,
    params: IndexStatusParams,
) -> Result<Reply<IndexStatus>, CommandError> {
    let target = read_target(engine, params.project.as_deref())?;
    let db = target.open_current(engine, upgrades_on_read(engine))?;
    Ok(Reply::ok(db.read(search::status).map_err(fixed_error)?))
}

fn validate_text(params: &SearchTextParams) -> Result<(), CommandError> {
    if params.all_projects && (params.project.is_some() || params.doc.is_some()) {
        return Err(CommandError::usage(
            "--all-projects 不能与 --project 或 --doc 同用",
        ));
    }
    if params.stdin == params.query.is_some()
        || params
            .query
            .as_deref()
            .is_some_and(|query| !search::valid_query(query))
    {
        return Err(query_usage());
    }
    if !matches!(params.limit.unwrap_or(50), 1..=200) {
        return Err(CommandError::usage("--limit 必须在 1–200 之间"));
    }
    Ok(())
}

fn text(engine: &Engine, params: SearchTextParams) -> Result<Reply<SearchText>, CommandError> {
    if !matches!(
        engine.via,
        clairmap_contracts::audit::Via::Cli | clairmap_contracts::audit::Via::Gui
    ) {
        return Err(CommandError::new(ErrorCode::Denied, "此入口未开放原文检索"));
    }
    let query = match (params.query, params.stdin) {
        (Some(query), false) => zeroize::Zeroizing::new(query),
        (None, true) => engine.take_password_input().ok_or_else(query_usage)?,
        _ => return Err(query_usage()),
    };
    if !search::valid_query(&query) {
        return Err(query_usage());
    }
    let limit = params.limit.unwrap_or(50) as usize;
    if params.all_projects {
        // 跨项目检索：本机 CLI（M1）与界面（M3）可用，其余入口拒绝（PRJ-010）。
        if !matches!(
            engine.via,
            clairmap_contracts::audit::Via::Cli | clairmap_contracts::audit::Via::Gui
        ) {
            return Err(CommandError::new(
                ErrorCode::Denied,
                "此入口未开放跨项目检索",
            ));
        }
        let runtime = engine.runtime()?;
        // 预算从打开运行时之后才计：首次运行的初始化与迁移不占检索的时间。
        let mut work = search::WorkBudget::cross_project();
        let (output, partial) = search::search_all(
            &runtime.project_env(),
            engine.env(),
            &query,
            limit,
            params.mask,
            &mut work,
        )
        .map_err(|error| all_projects_error(&error))?;
        if partial {
            return Ok(Reply::failed(
                output,
                CommandError::new(ErrorCode::Partial, "部分项目未能完整检索；参见各项目状态")
                    .info(),
            ));
        }
        return Ok(Reply::ok(output));
    }
    let target = read_target(engine, params.project.as_deref())?;
    let project_id = &target.project;
    let config = crate::config::resolve(
        &target.locations.data_dir.path,
        engine.env(),
        Some(&target.config),
    )
    .map_err(|error| super::config::command_error(&error))?;
    let masked = params.mask || config.config.display.mask_secrets;
    let mut db = target.open_current(engine, upgrades_on_read(engine))?;
    // 预算从打开项目库之后才计：初始化、迁移与解锁不占检索的时间。
    let deadline = search::WorkBudget::index_deadline();
    let mut work = search::WorkBudget::new(deadline);
    let budget = Arc::new(AtomicBool::new(false));
    let mut output = None;
    let mut selection_error = None;
    // 同一快照中解析文档前缀、查覆盖、查候选并校验原文。
    if let Some(deadline) = deadline {
        db.deadline(deadline, Arc::clone(&budget))
            .map_err(fixed_error)?;
    }
    let read = db.read(|view| {
        let doc = match params
            .doc
            .as_deref()
            .map(|doc| ingest::search_resolve_document(view, doc))
            .transpose()
        {
            Ok(doc) => doc,
            Err(error) => {
                selection_error = Some(error);
                return Ok(());
            }
        };
        let request = search::Request {
            project: project_id,
            doc: doc.as_deref(),
            query: &query,
            limit,
            masked,
            include_context: true,
            probe_more: true,
        };
        let index = search::status(view)?;
        let no_ir = doc
            .as_deref()
            .map(|doc| parse::search_generation(view, doc).map(|g| g.is_none()))
            .transpose()?;
        let page = output.insert(search::ResultPage::new(&request, index, no_ir));
        search::search_snapshot(view, &request, page, &mut work)
    });
    db.clear_deadline().map_err(fixed_error)?;
    if budget.load(Ordering::Relaxed) {
        if let Some(page) = output.as_mut() {
            page.truncate();
        } else {
            return Err(CommandError::new(
                ErrorCode::Conflict,
                "读取项目索引状态超出工作预算，稍后重试",
            ));
        }
    } else {
        read.map_err(fixed_error)?;
        if let Some(error) = selection_error {
            return Err(super::ingest::ingest_error(error));
        }
    }
    let output = output
        .ok_or_else(|| CommandError::new(ErrorCode::Internal, "未取得索引状态"))?
        .data;
    if output.projects[0].state == SearchProjectState::Incompatible {
        return Err(incompatible());
    }
    if !project::search_readable(&target.registry, project_id).map_err(project_error)? {
        return Err(CommandError::new(ErrorCode::Conflict, "项目状态已变化"));
    }
    Ok(Reply::ok(output))
}

fn project_text_command(
    engine: &Engine,
    params: SearchProjectTextParams,
) -> Result<Reply<SearchProjectText>, CommandError> {
    if !matches!(engine.via, Via::Cli | Via::Gui) && engine.mcp_access.is_none() {
        return Err(CommandError::new(
            ErrorCode::Denied,
            "此入口未开放项目资料原值",
        ));
    }
    project_text::validate(&params).map_err(structured_error)?;
    let target = read_target(engine, params.project.as_deref())?;
    let mut db = target.open_current(engine, upgrades_on_read(engine))?;
    target.check_migrations(&db)?;
    let ids = HmacIds::new(target.keys()?.id_key());
    let result = target.registry.read(|global| {
        if !project::search_readable_in(global, &target.project)? {
            return Ok(Err(CommandError::new(ErrorCode::NotFound, "项目不可读")));
        }
        Ok(db
            .read_with_scan_deadline(|view, deadline| {
                Ok(project_text::page(
                    view,
                    global,
                    &ids,
                    &target.project,
                    &params,
                    project_text::ReadLimit::Command(deadline),
                ))
            })
            .map_err(fixed_error)
            .and_then(|page| page.map_err(structured_error)))
    });
    target.recheck()?;
    result.map_err(fixed_error)?.map(Reply::ok)
}

pub(super) fn structured_error(error: QueryError) -> CommandError {
    match error {
        QueryError::Usage(reason) => CommandError::usage(reason),
        QueryError::StaleCursor => CommandError::new(
            ErrorCode::Conflict,
            "资料、图谱或选择条件的版本已变化，请从首页开始",
        ),
        QueryError::Budget => CommandError::new(
            ErrorCode::Conflict,
            "本次工作预算内无法推进查询；请缩小范围或稍后重试",
        ),
        QueryError::Sql(error) => fixed_error(DbError::Sql(error)),
        QueryError::Document(error) => super::ingest::ingest_error(error),
        QueryError::Internal => CommandError::new(ErrorCode::Internal, "无法完成结构化检索"),
    }
}

fn local_reader(engine: &Engine) -> Result<(), CommandError> {
    if !matches!(engine.via, Via::Cli | Via::Gui) {
        return Err(CommandError::new(
            ErrorCode::Denied,
            "此入口未开放结构化资料原值",
        ));
    }
    Ok(())
}

fn structured_query(
    engine: &Engine,
    params: SearchQueryParams,
) -> Result<Reply<SearchQuery>, CommandError> {
    local_reader(engine)?;
    let selectors = structured::validate_query(&params).map_err(structured_error)?;
    let mut target = read_target(engine, params.project.as_deref())?;
    let mut db = target.open_current(engine, upgrades_on_read(engine))?;
    target.check_migrations(&db)?;
    let ids = HmacIds::new(target.keys()?.id_key());
    let writing = target.live_operation();
    let deadline = Instant::now() + Duration::from_secs(15);
    let cancelled = Arc::new(AtomicBool::new(false));
    db.deadline(deadline, Arc::clone(&cancelled))
        .map_err(fixed_error)?;
    target
        .registry
        .deadline(deadline, Arc::clone(&cancelled))
        .map_err(fixed_error)?;
    let read = target.registry.read(|global| {
        Ok(db.read(|view| {
            Ok(structured::run_query(
                view,
                global,
                &ids,
                &target.project,
                &params,
                &selectors,
            ))
        }))
    });
    target.registry.clear_deadline().map_err(fixed_error)?;
    db.clear_deadline().map_err(fixed_error)?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(structured_error(QueryError::Budget));
    }
    let output = read
        .map_err(fixed_error)?
        .map_err(fixed_error)?
        .map_err(structured_error)?;
    target.check_paging(
        writing,
        params.cursor.is_some() || output.next_cursor.is_some(),
    )?;
    target.recheck()?;
    Ok(Reply::ok(output))
}

fn validate_filter(params: &SearchFilterParams) -> Result<(), CommandError> {
    filter::validate(params)
        .map(|_| ())
        .map_err(structured_error)
}

fn filter_search(
    engine: &Engine,
    mut params: SearchFilterParams,
) -> Result<Reply<SearchFilter>, CommandError> {
    local_reader(engine)?;
    let selectors = filter::validate(&params).map_err(structured_error)?;
    let query = match params.query.take() {
        Some(query) => Some(zeroize::Zeroizing::new(query)),
        None if params.stdin => Some(engine.take_password_input().ok_or_else(query_usage)?),
        None => None,
    };
    if query.as_ref().is_some_and(|q| !search::valid_query(q)) {
        return Err(query_usage());
    }
    let limit = params.limit.unwrap_or(50) as usize;
    if params.all_projects {
        let runtime = engine.runtime()?;
        let mut work = search::WorkBudget::cross_project();
        let (output, partial) = search::filter_all(
            &runtime.project_env(),
            query.as_ref().ok_or_else(query_usage)?,
            limit,
            &selectors,
            &mut work,
        )
        .map_err(|error| all_projects_error(&error))?;
        return Ok(if partial {
            Reply::failed(
                output,
                CommandError::new(ErrorCode::Partial, "部分项目未能完整检索；参见各项目状态")
                    .info(),
            )
        } else {
            Reply::ok(output)
        });
    }
    let mut target = read_target(engine, params.project.as_deref())?;
    let current = query.is_none()
        || !params.entity_type.is_empty()
        || params.entity_state.is_some()
        || params.category.is_some()
        || !params.parse_state.is_empty();
    let mut db = target.open_current(engine, upgrades_on_read(engine))?;
    if current {
        target.check_migrations(&db)?;
    }
    if query.is_none() {
        let ids = HmacIds::new(target.keys()?.id_key());
        let output = target
            .registry
            .read(|global| {
                Ok(db.read_with_scan_deadline(|view, timing| {
                    Ok(filter::documents(
                        view,
                        global,
                        &ids,
                        &target.project,
                        params.doc.as_deref(),
                        &selectors,
                        timing,
                    ))
                }))
            })
            .map_err(fixed_error)?
            .map_err(fixed_error)?
            .map_err(structured_error)?;
        // 仅以读快照的修订和图谱代次约束续页。运行锁本身不证明有写入。
        target.recheck()?;
        return Ok(Reply::ok(output));
    }
    let query = query.as_deref().ok_or_else(query_usage)?;
    let deadline = search::WorkBudget::index_deadline();
    let mut work = search::WorkBudget::new(deadline);
    let cancelled = Arc::new(AtomicBool::new(false));
    if let Some(deadline) = deadline {
        db.deadline(deadline, Arc::clone(&cancelled))
            .map_err(fixed_error)?;
        target
            .registry
            .deadline(deadline, Arc::clone(&cancelled))
            .map_err(fixed_error)?;
    }
    let mut text_result = None;
    let read = target.registry.read(|global| {
        Ok(db.read(|view| {
            let doc = match params
                .doc
                .as_deref()
                .map(|doc| ingest::search_resolve_document(view, doc))
                .transpose()
            {
                Ok(doc) => doc,
                Err(error) => return Ok(Err(QueryError::Document(error))),
            };
            let request = search::Request {
                project: &target.project,
                doc: doc.as_deref(),
                query,
                limit,
                masked: false,
                include_context: false,
                probe_more: true,
            };
            filter::text(
                view,
                global,
                &request,
                &selectors,
                &mut work,
                &mut text_result,
            )?;
            Ok(Ok(()))
        }))
    });
    target.registry.clear_deadline().map_err(fixed_error)?;
    db.clear_deadline().map_err(fixed_error)?;
    if cancelled.load(Ordering::Relaxed) {
        filter::truncated(&mut text_result, &target.project);
    } else {
        read.map_err(fixed_error)?
            .map_err(fixed_error)?
            .map_err(structured_error)?;
    }
    let output = text_result.ok_or_else(|| structured_error(QueryError::Internal))?;
    if matches!(&output, SearchFilter::Text {projects, ..}
        if projects[0].state == SearchProjectState::Incompatible)
    {
        return Err(incompatible());
    }
    target.recheck()?;
    Ok(Reply::ok(output))
}

fn query_usage() -> CommandError {
    CommandError::usage(
        "请提供关键词，例如 clairmap search text 密码（非空 UTF-8，至多 1024 字节、256 个字符，不含 CR、LF 或 NUL）",
    )
}

fn index_run(engine: &Engine, params: IndexRunParams) -> Result<Reply<IndexRun>, CommandError> {
    let mode = match (params.rebuild, params.retry_failed) {
        (true, true) => return Err(CommandError::usage("--rebuild 和 --retry-failed 互斥")),
        (true, false) => IndexMode::Rebuild,
        (false, true) => IndexMode::RetryFailed,
        (false, false) => IndexMode::Continue,
    };
    let budget = params.budget_secs.unwrap_or(30);
    if !(1..=300).contains(&budget) {
        return Err(CommandError::usage("--budget-secs 必须在 1–300 之间"));
    }
    let budget = Duration::from_secs(u64::from(budget));
    let (runtime, current) = target(engine, params.project.as_deref())?;
    let lock = LifecycleLock::acquire(
        &runtime.locations.data_dir.path,
        super::project::LOCK_TIMEOUT,
    )
    .map_err(project_error)?;
    let result = project::maintain_search_index(
        &runtime.project_env(),
        &current.record.id,
        lock,
        mode,
        budget,
        engine.interrupt().as_deref(),
    )
    .map_err(project_error)?;
    if result.failed != 0 {
        return Ok(Reply::failed(
            result,
            CommandError::new(
                ErrorCode::Partial,
                "部分索引目标未完成；可用 --retry-failed 重试",
            )
            .info(),
        ));
    }
    Ok(Reply::ok(result))
}

pub(super) fn auto(engine: &Engine, session: &ProjectSession) {
    let due = session
        .db
        .read(search::status)
        .is_ok_and(|s| s.state == IndexState::Ready && s.pending > 0);
    if !due {
        return;
    }
    let run = || {
        let runtime = engine.runtime()?;
        let lock = LifecycleLock::try_acquire(&runtime.locations.data_dir.path)
            .map_err(project_error)?
            .ok_or_else(|| CommandError::new(ErrorCode::Conflict, "项目正忙"))?;
        let (state, _reservation) =
            project::reserve_search_index(&runtime.project_env(), &session.id, &lock)
                .map_err(project_error)?;
        drop(lock);
        if state != ProjectState::Active {
            return Ok(false);
        }
        let result = search::index_run(
            session,
            IndexMode::Auto,
            false,
            Duration::from_secs(2),
            engine.interrupt().as_deref(),
        )
        .map_err(fixed_error)?;
        Ok::<_, CommandError>(result.remaining == 0 && result.failed == 0)
    };
    if !matches!(run(), Ok(true)) {
        engine.push_notices(vec![
            "索引未追平；可运行 clairmap search index-run 续跑。".into(),
        ]);
    }
}

fn search_steps(data: &Value) -> Vec<String> {
    data.get("projects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|project| {
            matches!(
                project.get("state").and_then(Value::as_str),
                Some("unbuilt" | "building" | "lagging" | "incompatible")
            )
        })
        .filter_map(|project| {
            let id = super::id_text(project, "/project_id")?;
            let rebuild = if project["state"] == "incompatible" {
                " --rebuild"
            } else {
                ""
            };
            Some(format!(
                "clairmap search index-run --project {id}{rebuild}  # 补建或续跑索引"
            ))
        })
        .take(3)
        .collect()
}
