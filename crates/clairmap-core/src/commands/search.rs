//! 单项目与显式跨项目检索命令。

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::search::*;
use serde_json::Value;

use crate::Engine;
use crate::infra::db::{DbError, SqlErrorKind};
use crate::modules::{ingest, parse, project, search};
use project::{LifecycleLock, ProjectError, ProjectSession, ProjectState};

use super::PROJECT_ARG;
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
const STATUS_ARGS: &[ArgSpec] = &[PROJECT_ARG];
const RUN_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::flag("retry_failed", "重排当前失败目标"),
    ArgSpec::flag("rebuild", "从资料重建索引"),
    ArgSpec::option("budget_secs", "秒数", "本轮协作预算（1–300，缺省 30）").integer(),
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

fn fixed_error(error: DbError) -> CommandError {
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
        _ => CommandError::new(ErrorCode::Integrity, "项目库或索引的完整性检查失败"),
    }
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

struct ReadTarget {
    locations: crate::paths::Locations,
    master: crate::infra::crypto::keystore::MasterKey,
    registry: crate::infra::db::ReadOnlyDb,
    project: String,
    config: Vec<(String, String)>,
}

fn read_target(engine: &Engine, explicit: Option<&str>) -> Result<ReadTarget, CommandError> {
    let locations = engine.locations()?;
    // 全新环境仍遵循 PLT-005；已经存在的库走真只读路径。
    if !crate::runtime::data_present(&locations.data_dir.path) {
        engine.runtime()?;
    }
    let (master, registry) =
        crate::runtime::open_search_registry(&locations).map_err(|error| match error {
            crate::runtime::RuntimeError::Db(error) => fixed_error(error),
            other => other.into(),
        })?;
    let selected = project::search_current(&registry, explicit).map_err(project_error)?;
    Ok(ReadTarget {
        locations,
        master,
        registry,
        project: selected.id,
        config: selected.values,
    })
}

impl ReadTarget {
    fn open(&self) -> Result<crate::infra::db::ReadOnlyDb, CommandError> {
        project::open_project_db_inspect(&self.master, &self.locations.data_dir.path, &self.project)
            .map_err(project_error)
    }
}

fn index_status(
    engine: &Engine,
    params: IndexStatusParams,
) -> Result<Reply<IndexStatus>, CommandError> {
    let target = read_target(engine, params.project.as_deref())?;
    let db = target.open()?;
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
        let mut work = search::WorkBudget::new(Instant::now() + Duration::from_secs(2));
        let (output, partial) = search::search_all(
            &runtime.project_env(),
            engine.env(),
            &query,
            limit,
            params.mask,
            &mut work,
        )
        .map_err(|_| CommandError::new(ErrorCode::Internal, "无法完成跨项目检索或全局审计"))?;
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
    .map_err(|_| CommandError::new(ErrorCode::Integrity, "无法确认项目遮挡设置"))?;
    let masked = params.mask || config.config.display.mask_secrets;
    let mut db = target.open()?;
    // 预算从打开项目库之后才计：初始化、迁移与解锁不占检索的时间。
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut work = search::WorkBudget::new(deadline);
    let budget = Arc::new(AtomicBool::new(false));
    let mut output = None;
    let mut selection_error = None;
    // 同一快照中解析文档前缀、查覆盖、查候选并校验原文。
    db.deadline(deadline, Arc::clone(&budget))
        .map_err(fixed_error)?;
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
    let deadline = Instant::now() + Duration::from_secs(u64::from(budget));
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
        deadline,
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
            Instant::now() + Duration::from_secs(2),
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
