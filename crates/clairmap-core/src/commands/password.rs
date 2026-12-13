//! `password` 命令组：`password add`、`password list`、`password remove`（ADR-0036 D63 第 4 点、D68 第 1 点；契约在
//! `clairmap_contracts::password_cmd`）。
//!
//! # 口令怎么进来
//!
//! `password add` **没有接收口令的参数**（红线 8、LLM-001）：参数只有 `--stdin` 开关与 `--project`。适配层读入口令（交互终端里
//! 无回显读入，或 `--stdin` 读一行）后经 [`crate::Engine::with_password_input`] 把它交给引擎，命令体用
//! `Engine::take_password_input` 取出（`Zeroizing`，取一次即清），经 `modules::parse::passwords::add_password` 加进口令本。
//! 口令不进命令行、参数 JSON、审计细节（只有序号与个数）、日志、错误信息与临时文件。
//!
//! # 加入之后
//!
//! `password add` 成功后核心把本项目 `blocked` 的任务以新代次重新入队并接着消费（触发方式 `password`，`audit` 另声明
//! [`AuditAction::Parse`]），结果里带可选的 `parse`；下一步建议据此给出。

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::password_cmd::{
    PasswordAddParams, PasswordAddResult, PasswordList, PasswordListParams, PasswordRemoveParams,
    PasswordRemoveResult,
};
use serde_json::{Value, json};

use super::ingest::{read_session, write_session};
use super::parse::{auto_parse, parse_next_steps};
use super::project::{command_error as project_command_error, target};
use super::{
    ArgSpec, CommandError, CommandSpec, Effect, Example, Group, MASK_ARG, PROJECT_ARG,
    ProgressEvent, REVEAL_ARG, Reply, Scope, WriteWhen, validate_display_flags,
};
use crate::Engine;
use crate::infra::db::{AuditDetail, DbError, OpSpec, WriteError};
use crate::infra::ids::HmacIds;
use crate::modules::parse::{self, PasswordAdded, PasswordError, RemoveTarget, Trigger};
use crate::modules::project::{self, ProjectSession};

pub(super) const GROUPS: &[Group] = &[Group {
    name: "password",
    summary: "口令本：为加密的压缩包存候选口令，解析时自动尝试（口令从终端或标准输入读入，不经命令行参数）",
}];

const ADD_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::flag(
        "stdin",
        "从标准输入读一行作为口令（非交互时必须加）；不加时在交互终端里无回显读入",
    ),
];

const LIST_ARGS: &[ArgSpec] = &[PROJECT_ARG, MASK_ARG, REVEAL_ARG];

const REMOVE_ARGS: &[ArgSpec] = &[
    ArgSpec::positional(
        "target",
        "序号",
        "要删的条目：password list 里的序号（从 1 起）或条目 ID；与 --all 二选一",
    ),
    PROJECT_ARG,
    ArgSpec::flag("all", "删除全部条目"),
];

/// `password` 命令的定义，顺序即完整帮助中的顺序。三条都不进简要帮助（D68 第 1 点）。
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "password.add",
            "往本项目的口令本里加一条候选口令（从终端无回显读入，或 --stdin 读一行），并把等待口令的加密文件重新入队解析",
            |engine, params: PasswordAddParams| password_add(engine, params),
        )
        .args(ADD_ARGS)
        // ADR-0052 的契约先行：这些字段待核心线实现后开放。
        .pending_fields(&["until"])
        .examples(&[
            Example {
                note: "在交互终端里加一条口令（按提示输入，不回显）",
                command: "clairmap password add",
            },
            Example {
                note: "从标准输入读入",
                command: "clairmap password add --stdin",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::PasswordAdd, AuditAction::Parse])
        .needs_state()
        .password_input()
        .sample(sample_add)
        .next_steps(parse_next_steps),
        CommandSpec::conditional_read::<PasswordListParams, _>(
            "password.list",
            "列出本项目的口令本（遮挡模式下口令被遮挡）",
            |params: &PasswordListParams| validate_display_flags(params.mask, params.reveal),
            &[WriteWhen {
                matches: |params| params.reveal,
                audit: &[AuditAction::Reveal],
            }],
            password_list,
        )
        .args(LIST_ARGS)
        .examples(&[
            Example {
                note: "列出候选口令",
                command: "clairmap password list",
            },
            Example {
                note: "以 JSON 输出",
                command: "clairmap password list --json",
            },
            Example {
                note: "仅本次解除遮挡，以 JSON 输出并记审计",
                command: "clairmap password list --reveal --json",
            },
        ])
        .scope(Scope::Project)
        .needs_state()
        .sample(|_, _| json!({ "reveal": true })),
        CommandSpec::engine(
            "password.remove",
            "从口令本里删一条（按序号或条目 ID）或全部",
            |engine, params: PasswordRemoveParams| password_remove(engine, params),
        )
        .args(REMOVE_ARGS)
        .examples(&[
            Example {
                note: "删除序号为 2 的口令",
                command: "clairmap password remove 2",
            },
            Example {
                note: "删除全部口令",
                command: "clairmap password remove --all",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::PasswordRemove])
        .needs_state()
        .sample(sample_remove),
    ]
}

// ---------------------------------------------------------------------------------------------
// 一致性测试用的示例参数
// ---------------------------------------------------------------------------------------------

fn sample_add(_engine: &Engine, _scratch: &std::path::Path) -> Value {
    json!({ "stdin": true })
}

fn sample_remove(_engine: &Engine, _scratch: &std::path::Path) -> Value {
    json!({ "all": true })
}

// ---------------------------------------------------------------------------------------------
// 命令体
// ---------------------------------------------------------------------------------------------

/// 口令本操作的失败 → 命令层错误。文字不含口令。
fn password_error(error: PasswordError) -> CommandError {
    match error {
        PasswordError::Usage { reason } => CommandError::usage(format!("参数无效：{reason}")),
        PasswordError::NotFound { what } => {
            CommandError::new(ErrorCode::NotFound, format!("找不到{what}"))
                .with_hint("运行 clairmap password list 查看当前的序号与条目 ID")
        }
        PasswordError::Ambiguous { ids } => CommandError::new(
            ErrorCode::Conflict,
            format!(
                "有多个候选匹配，请给出完整的 ID（候选：{}）",
                ids.join("、")
            ),
        ),
        PasswordError::Full => CommandError::new(
            ErrorCode::Conflict,
            "口令本已满（至多 32 条）：先删除不用的口令",
        )
        .with_hint(
            "运行 clairmap password list 查看全部条目，clairmap password remove <序号> 删除",
        ),
        PasswordError::Sql(error) => {
            CommandError::new(ErrorCode::Internal, format!("项目库操作失败：{error}"))
        }
    }
}

/// 写入口的失败：业务错误按 [`password_error`] 映射；审计与数据库层的失败是 `INTERNAL`。
fn write_error(error: WriteError<PasswordError>) -> CommandError {
    match error {
        WriteError::Op(error) | WriteError::OpAndAudit { op: error, .. } => password_error(error),
        WriteError::Audit(error) => {
            CommandError::new(ErrorCode::Internal, format!("{error}；操作未生效"))
        }
        WriteError::Db(error) => CommandError::new(ErrorCode::Internal, format!("{error}")),
    }
}

/// 只读查询的数据库失败。
fn read_error(error: DbError) -> CommandError {
    CommandError::new(ErrorCode::Internal, format!("项目库操作失败：{error}"))
}

/// 把一条口令加进口令本（`password add` 与解析结束前的口令提示共用）：单事务写，成功时记 `password_add`（细节只有序号与个数，
/// 没有口令，LOG-004）。失败按 [`write_error`]。
pub(super) fn add_to_book(
    session: &ProjectSession,
    secret: &zeroize::Zeroizing<String>,
) -> Result<PasswordAdded, CommandError> {
    let ids = HmacIds::new(session.keys.id_key());
    let added = session
        .db
        .write(
            OpSpec::new(AuditAction::PasswordAdd, session.via).target(session.id.clone()),
            |tx| -> Result<PasswordAdded, PasswordError> {
                let added = parse::add_password(tx, &ids, secret)?;
                tx.set_detail(
                    AuditDetail::new()
                        .count("index", u64::from(added.index))
                        .flag("added", added.added)
                        .count("requeued", added.requeued),
                );
                Ok(added)
            },
        )
        .map_err(write_error)?;
    Ok(added)
}

fn password_add(
    engine: &Engine,
    params: PasswordAddParams,
) -> Result<Reply<PasswordAddResult>, CommandError> {
    // 口令由适配层经 `Engine::with_password_input` 交来（取一次即清）；没有就是用法错误：命令本身不会去读终端或标准输入
    // （适配层没有交来口令时什么都不读，也不会等一个用户没打算给的口令）。
    let secret = engine.take_password_input().ok_or_else(|| {
        CommandError::usage("没有收到口令：口令不经命令行参数传入").with_hint(
            "在交互终端里直接运行 clairmap password add（无回显读入），或加 --stdin 从标准输入读一行",
        )
    })?;
    let (_runtime, session) =
        write_session(engine, params.project.as_deref(), AuditAction::PasswordAdd)?;
    let added = add_to_book(&session, &secret)?;
    drop(secret);
    // 加入之后接着消费（触发方式 `password`）：与 `import` / `note add` 的自动消费同一套入口与错误策略
    // （沙箱不可用、已有存活的消费运行时只给提示，本命令照常成功）。
    let parse = if added.added {
        let progress = |progress: parse::ParseProgress| {
            engine.emit_progress(ProgressEvent::parsing(
                progress.completed,
                Some(progress.total),
                progress.remaining_secs,
            ));
        };
        auto_parse(
            engine,
            &session,
            Trigger::Password,
            false,
            false,
            Some(&progress),
        )?
    } else {
        None
    };
    Ok(Reply::ok(PasswordAddResult {
        index: added.index,
        added: added.added,
        requeued: added.requeued,
        parse,
    }))
}

fn password_list(
    engine: &Engine,
    params: PasswordListParams,
) -> Result<Reply<PasswordList>, CommandError> {
    if params.reveal {
        if !matches!(
            engine.via,
            clairmap_contracts::audit::Via::Cli | clairmap_contracts::audit::Via::Gui
        ) {
            return Err(CommandError::new(
                ErrorCode::Denied,
                "这条披露只允许本机命令行或图形界面发起",
            ));
        }
        let (runtime, current) = target(engine, params.project.as_deref())?;
        let list = project::reveal(
            &runtime.project_env(),
            engine.env(),
            &current.record.id,
            |view, masked| {
                // 口令本有 32 条的容量限制；每条最多解遮一个口令。
                let list = parse::list_passwords(view, false)?;
                let items = if masked { list.entries.len() as u64 } else { 0 };
                Ok((list, items))
            },
        )
        .map_err(project_command_error)?;
        return Ok(Reply::ok(list));
    }
    let (runtime, session) = read_session(engine, params.project.as_deref())?;
    let masked = project::effective_mask(&runtime.project_env(), engine.env(), &session.id)
        .map_err(project_command_error)?
        || params.mask;
    let list = session
        .db
        .read(|view| parse::list_passwords(view, masked))
        .map_err(read_error)?;
    Ok(Reply::ok(list))
}

fn password_remove(
    engine: &Engine,
    params: PasswordRemoveParams,
) -> Result<Reply<PasswordRemoveResult>, CommandError> {
    if params.all == params.target.is_some() {
        return Err(CommandError::usage(
            "password remove 要么给序号或条目 ID，要么加 --all，二者选一",
        ));
    }
    let target = match params.target.as_deref() {
        None => RemoveTarget::All,
        // 序号：从 1 起的十进制数。
        Some(text) if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) => {
            match text.parse::<u32>() {
                Ok(ordinal) if ordinal >= 1 => RemoveTarget::Ordinal(ordinal),
                _ => return Err(CommandError::usage("序号从 1 起")),
            }
        }
        Some(text) => RemoveTarget::Id(text.to_string()),
    };
    let index = match &target {
        RemoveTarget::Ordinal(ordinal) => Some(*ordinal),
        _ => None,
    };
    let (_runtime, session) = write_session(
        engine,
        params.project.as_deref(),
        AuditAction::PasswordRemove,
    )?;
    let removed = session
        .db
        .write(
            OpSpec::new(AuditAction::PasswordRemove, session.via).target(session.id.clone()),
            |tx| -> Result<u64, PasswordError> {
                let removed = parse::remove_password(tx, target)?;
                let mut detail = AuditDetail::new().count("removed", removed);
                if let Some(index) = index {
                    detail = detail.count("index", u64::from(index));
                }
                tx.set_detail(detail);
                Ok(removed)
            },
        )
        .map_err(write_error)?;
    Ok(Reply::ok(PasswordRemoveResult { removed }))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use clairmap_contracts::cli::{ErrorCode, ErrorInfo};
    use clairmap_contracts::ingest::ImportReport;
    use clairmap_contracts::password_cmd::{
        MASKED_VALUE, PasswordAddResult, PasswordList, PasswordRemoveResult,
    };
    use clairmap_contracts::worker::AttemptResult;
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};
    use zeroize::Zeroizing;

    use super::*;
    use crate::infra::db::SqlError;
    use crate::infra::jobs;
    use crate::infra::sandbox::AttemptOutcome;
    use crate::modules::audit::list_events;
    use crate::modules::project::{self, ProjectSession, set_reveal_audit_failure_for_tests};
    use crate::runtime::test_support::Env;

    /// 一条够特别、带空格与中文的口令：出现在任何输出、审计事件、提示或错误信息里都能认出来。
    const SECRET: &str = "季度归档的口令 Q4-2026";
    const OTHER: &str = "another-passphrase-42";

    /// 一次命令调用的全部可见产物。
    struct Seen<T> {
        data: Option<T>,
        error: Option<ErrorInfo>,
        /// 命令失败时的错误（没有数据的失败）。
        failure: Option<CommandError>,
        notices: Vec<String>,
    }

    /// 先把状态加载好并取走“新生成主密钥”的一次性提示，之后数到的提示都是命令自己的。
    fn ready(engine: &Engine) {
        let _ = engine.runtime().expect("状态");
        drop(engine.take_notices());
    }

    /// 运行命令；`secret` 是交给 `password add` 的口令（经引擎的一次性输入，模拟适配层）。
    fn run<T: DeserializeOwned>(
        env: &Env,
        name: &str,
        params: Value,
        secret: Option<&str>,
    ) -> Seen<T> {
        let mut engine = env.engine();
        if let Some(secret) = secret {
            engine = engine.with_password_input(Zeroizing::new(secret.to_string()));
        }
        ready(&engine);
        let (data, error, failure) = match engine.run_command(name, params) {
            Ok(reply) => {
                let data =
                    serde_json::from_value::<T>(reply.data.clone()).unwrap_or_else(|error| {
                        panic!("{name} 的输出不合契约：{error}\n{}", reply.data)
                    });
                (Some(data), reply.error, None)
            }
            Err(error) => (None, None, Some(error)),
        };
        Seen {
            data,
            error,
            failure,
            notices: engine.take_notices(),
        }
    }

    fn ok<T: DeserializeOwned>(env: &Env, name: &str, params: Value) -> T {
        let seen = run::<T>(env, name, params, None);
        assert!(seen.failure.is_none(), "{name}：{:?}", seen.failure);
        assert!(seen.error.is_none(), "{name}：{:?}", seen.error);
        seen.data.expect("有数据")
    }

    /// 用法类失败（`USAGE`）：没有数据。
    fn usage<T: DeserializeOwned>(env: &Env, name: &str, params: Value) -> CommandError {
        let seen = run::<T>(env, name, params, None);
        let error = seen
            .failure
            .or_else(|| {
                seen.error
                    .map(|info| CommandError::new(info.code, info.message))
            })
            .unwrap_or_else(|| panic!("{name} 应失败"));
        assert_eq!(error.code, ErrorCode::Usage, "{name}：{error:?}");
        error
    }

    /// 导入一个文件，返回它的文档 ID（任务留在 `queued`：测试环境里没有 worker）。
    fn import_one(env: &Env, name: &str, body: &str) -> String {
        let root = env.root().join("资料");
        fs::create_dir_all(&root).expect("建目录");
        fs::write(root.join(name), body).expect("写文件");
        let engine = env.engine();
        ready(&engine);
        let reply = engine
            .run_command(
                "import",
                json!({ "paths": [root.display().to_string()], "recursive": true }),
            )
            .expect("导入");
        drop(engine.take_notices());
        let report: ImportReport = serde_json::from_value(reply.data).expect("导入的报告");
        report
            .items
            .iter()
            .find_map(|item| item.document_id.clone())
            .expect("导入的文档")
    }

    /// 默认项目的写会话（直接写任务表用；用完就丢）。
    fn session(env: &Env) -> ProjectSession {
        let runtime = env.engine().runtime().expect("状态");
        project::open_session_for_write(&runtime.project_env(), &runtime.default_project_id)
            .expect("会话")
    }

    /// 不经消费运行，直接把文档的任务记成 `blocked`（等待口令）。
    fn block(env: &Env, document: &str) {
        let session = session(env);
        session
            .db
            .write(
                OpSpec::new(AuditAction::Import, session.via).target(document),
                |tx| -> Result<(), SqlError> {
                    let task = jobs::latest_task(&tx.query_view(), document)?
                        .ok_or_else(|| SqlError::row_shape(0))?;
                    let claimed = jobs::claim(tx, &task.task_id, "test-setup")?
                        .ok_or(SqlError::row_shape(1))?;
                    jobs::finish_with_budget(
                        tx,
                        &claimed,
                        &AttemptOutcome::bare(AttemptResult::Blocked, None),
                        jobs::TreeBudget::ABSOLUTE,
                    )?;
                    Ok(())
                },
            )
            .expect("记 blocked");
    }

    /// 文档最新一代任务的状态与代次。
    fn latest(env: &Env, document: &str) -> (String, u32) {
        let runtime = env.engine().runtime().expect("状态");
        let db = project::open_project_db(&runtime.project_env(), &runtime.default_project_id)
            .expect("项目库");
        let task = db
            .read(|view| jobs::latest_task(view, document))
            .expect("读任务")
            .expect("有任务");
        (task.state.as_str().to_string(), task.generation)
    }

    /// 项目链上某个动作**成功**事件的事件细节（用法错误与找不到的事件也是记录，这里不看）。
    fn details(env: &Env, action: &str) -> Vec<Value> {
        let runtime = env.engine().runtime().expect("状态");
        let db = project::open_project_db(&runtime.project_env(), &runtime.default_project_id)
            .expect("项目库");
        list_events(&db)
            .expect("事件")
            .into_iter()
            .filter(|event| event.action == action && event.outcome == "success")
            .map(|event| event.detail.unwrap_or(Value::Null))
            .collect()
    }

    fn add(env: &Env, secret: Option<&str>) -> Result<PasswordAddResult, CommandError> {
        let seen = run::<PasswordAddResult>(env, "password.add", json!({ "stdin": true }), secret);
        match (seen.data, seen.failure) {
            (Some(data), None) => Ok(data),
            (None, Some(error)) => Err(error),
            _ => panic!("password.add：{:?}", seen.error),
        }
    }

    fn reveal_event(event: &crate::modules::audit::EventSummary, id: &str, items: u64) {
        assert_eq!(event.action, "reveal");
        assert_eq!(event.outcome, "success");
        assert_eq!(event.target.as_deref(), Some(id));
        assert_eq!(event.project_id.as_deref(), Some(id));
        assert_eq!(event.detail, Some(json!({ "items": items })));
    }

    // REQ: SEC-012
    // REQ: LOG-003
    // REQ: ARC-007
    // REQ: LOG-004
    #[test]
    fn sec_012_password_list_only_true_reveal_uses_the_write_path() {
        use clairmap_contracts::keystore::{KEY_IMPORT_PENDING_VERSION, KeyImportPending};

        use crate::infra::crypto::keystore::{
            KEY_IMPORT_PENDING_FILE, read_master_key_file, write_import_marker,
        };
        use crate::modules::audit::checkpoint::set_interval_for_tests;

        let env = Env::new();
        let progress_count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let engine = env.engine().with_progress({
            let count = progress_count.clone();
            move |_| {
                count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        });
        ready(&engine);
        add(&env, Some(SECRET)).expect("加入");
        let runtime = engine.runtime().expect("状态");
        let id = &runtime.default_project_id;
        let db = project::open_project_db(&runtime.project_env(), id).expect("项目库");
        // 临时遮挡只影响本次，不能写配置。
        let list: PasswordList = ok(&env, "password.list", json!({ "mask": true }));
        assert!(list.masked && list.entries[0].value == MASKED_VALUE);
        let list: PasswordList = ok(&env, "password.list", json!({}));
        assert!(!list.masked && list.entries[0].value == SECRET);
        drop(
            engine
                .run_command(
                    "project.config-set",
                    json!({
                        "key": "display.mask_secrets", "value": "true"
                    }),
                )
                .expect("项目层开启遮挡"),
        );
        let global_before = list_events(&runtime.global).expect("全局链");
        let project_before = list_events(&db).expect("项目链");
        let key_id = read_master_key_file(&env.master_key_path())
            .expect("主密钥")
            .key_id()
            .to_string();
        write_import_marker(
            &env.key_dir(),
            &KeyImportPending {
                version: KEY_IMPORT_PENDING_VERSION,
                key_id,
                imported_at: "2026-12-01T00:00:00.000Z".to_string(),
                via: None,
            },
        )
        .expect("写待补记标记");
        let marker = env.key_dir().join(KEY_IMPORT_PENDING_FILE);
        let _interval = set_interval_for_tests(1);
        for params in [
            json!({}),
            json!({ "reveal": false, "mask": false }),
            json!({ "reveal": false, "mask": true }),
        ] {
            let reply = engine.run_command("password.list", params).expect("普通读");
            assert!(
                reply.data["masked"] == true && reply.data["entries"][0]["value"] == MASKED_VALUE
            );
        }
        for params in [
            json!({ "reveal": true, "mask": true }),
            json!({ "reveal": SECRET }),
            json!({ "reveal": true, "project": 1 }),
            json!({ "reveal": true, "unknown": SECRET }),
            json!([null, false, true]),
        ] {
            let error = engine
                .run_command("password.list", params)
                .expect_err("无效参数");
            assert_eq!(error.code, ErrorCode::Usage);
            assert!(!format!("{error:?} {error}").contains(SECRET));
        }
        assert!(marker.exists(), "普通读与非法参数均不走写前置");
        assert_eq!(list_events(&runtime.global).expect("全局链"), global_before);
        assert_eq!(list_events(&db).expect("项目链"), project_before);
        assert!(
            engine
                .confirmation("password.list", json!({ "reveal": true }))
                .expect("查确认")
                .is_none()
        );
        let reply = engine
            .run_command("password.list", json!({ "reveal": true, "mask": false }))
            .expect("披露");
        assert!(reply.data["masked"] == false && reply.data["entries"][0]["value"] == SECRET);
        assert!(
            !format!("{reply:?}").contains(SECRET),
            "命令结果的 Debug 不得显示 data"
        );
        assert!(!marker.exists(), "披露写分支先补记待补记事件");
        let global = list_events(&runtime.global).expect("全局链");
        let project = list_events(&db).expect("项目链");
        assert_eq!(
            global[global_before.len()..]
                .iter()
                .map(|e| e.action.as_str())
                .collect::<Vec<_>>(),
            ["key_import", "checkpoint"]
        );
        assert_eq!(project.len(), project_before.len() + 2);
        reveal_event(&project[project_before.len()], id, 1);
        assert_eq!(project.last().expect("检查点").action, "checkpoint");
        assert!(!format!("{global:?} {project:?} {:?}", engine.take_notices()).contains(SECRET));
        assert_eq!(progress_count.load(std::sync::atomic::Ordering::Relaxed), 0);
    }

    // REQ: LOG-003
    // REQ: SEC-012
    // REQ: LOG-004
    #[test]
    fn log_003_password_reveal_returns_no_data_if_append_fails() {
        let env = Env::new();
        add(&env, Some(SECRET)).expect("加入");
        let engine = env.engine();
        let runtime = engine.runtime().expect("状态");
        let id = &runtime.default_project_id;
        let db = project::open_project_db(&runtime.project_env(), id).expect("项目库");
        let before = list_events(&db).expect("项目链");
        set_reveal_audit_failure_for_tests(&db, true);
        let error = engine
            .run_command("password.list", json!({ "reveal": true }))
            .expect_err("审计失败不能带数据");
        assert_eq!(error.code, ErrorCode::Internal);
        assert!(error.message.contains("审计事件写入失败"));
        assert!(!format!("{error:?} {error}").contains(SECRET));
        assert_eq!(list_events(&db).expect("项目链"), before);
        set_reveal_audit_failure_for_tests(&db, false);
        let reply = engine
            .run_command("password.list", json!({ "reveal": true }))
            .expect("披露");
        assert!(reply.data["entries"][0]["value"] == SECRET);
        let after = list_events(&db).expect("项目链");
        assert_eq!(after.len(), before.len() + 1);
        // 原本就是明文；显式请求仍记账，但没有实际解遮的条目。
        reveal_event(after.last().expect("披露事件"), id, 0);
    }

    // REQ: SEC-012
    // REQ: PRJ-006
    // REQ: LOG-003
    #[test]
    fn sec_012_archived_password_book_allows_reveal_but_not_content_writes() {
        let env = Env::new();
        let engine = env.engine();
        let created: Value = ok(
            &env,
            "project.create",
            json!({ "company_name": "样例公司", "short_name": "样例" }),
        );
        let id = created["id"].as_str().expect("项目 ID");
        let _: Value = ok(
            &env,
            "project.config-set",
            json!({ "project": id, "key": "display.mask_secrets", "value": "true" }),
        );
        let runtime = engine.runtime().expect("状态");
        let db = project::open_project_db(&runtime.project_env(), id).expect("项目库");
        let empty = engine
            .run_command("password.list", json!({ "project": id, "reveal": true }))
            .expect("空口令本也记披露");
        assert_eq!(empty.data["entries"], json!([]));
        reveal_event(
            list_events(&db).expect("项目链").last().expect("披露事件"),
            id,
            0,
        );
        engine
            .run_command_with_password(
                "password.add",
                json!({ "project": id }),
                Zeroizing::new(SECRET.to_string()),
            )
            .expect("归档前加口令");
        let _: Value = ok(&env, "project.archive", json!({ "project": id }));
        let normal: PasswordList = ok(&env, "password.list", json!({ "project": id }));
        assert!(normal.masked && normal.entries[0].value == MASKED_VALUE);
        let disclosed: PasswordList = ok(
            &env,
            "password.list",
            json!({ "project": id, "reveal": true }),
        );
        assert!(!disclosed.masked && disclosed.entries[0].value == SECRET);
        let before = list_events(&db).expect("项目链");
        reveal_event(before.last().expect("披露事件"), id, 1);
        let error = engine
            .run_command("password.remove", json!({ "project": id, "all": true }))
            .expect_err("归档项目不能写内容");
        assert_eq!(error.code, ErrorCode::Denied);
        let denied = list_events(&runtime.global)
            .expect("全局链")
            .pop()
            .expect("拒绝事件");
        assert_eq!(
            (
                denied.action.as_str(),
                denied.outcome.as_str(),
                denied.target.as_deref()
            ),
            ("password_remove", "denied", Some(id))
        );
        assert_eq!(list_events(&db).expect("项目链"), before);
        let normal: PasswordList = ok(&env, "password.list", json!({ "project": id }));
        assert!(normal.masked && normal.entries[0].value == MASKED_VALUE);
    }

    // REQ: ING-009（`password add` 把等待口令的任务以新代次重新入队并接着消费；`password list` 按显示模式给出口令；
    //       `password remove` 按序号、ID 或全部删除；ADR-0036 D63 第 4 点、D68 第 1 点）
    // REQ: SEC-012（遮挡模式下口令被遮挡）
    // REQ: LOG-004、SEC-006（口令不进审计细节、提示与错误信息）
    #[test]
    fn ing_009_password_commands_add_list_and_remove_without_exposing_the_secret() {
        let env = Env::new();
        let document = import_one(&env, "加密的归档.zip", "an encrypted archive");
        block(&env, &document);
        assert_eq!(latest(&env, &document), ("blocked".to_string(), 0));

        // 没有交来口令（适配层没有读入口令）：用法错误，口令本不变。
        let error = add(&env, None).expect_err("没有口令");
        assert_eq!(error.code, ErrorCode::Usage);
        let empty: PasswordList = ok(&env, "password.list", json!({}));
        assert!(empty.entries.is_empty() && !empty.masked);

        // 加入：序号 1，等待口令的任务以新代次重新入队并接着消费（没有 worker：只给提示）。
        let added = add(&env, Some(SECRET)).expect("加入");
        assert_eq!((added.index, added.added, added.requeued), (1, true, 1));
        let parse = added.parse.as_ref().expect("接着解析：结果里有 parse");
        assert!(parse.parse_unavailable, "{parse:?}");
        assert_eq!(latest(&env, &document), ("queued".to_string(), 1));
        assert_eq!(
            details(&env, "password_add"),
            vec![json!({ "index": 1, "added": true, "requeued": 1 })]
        );

        // 列表：默认不遮挡，口令原样给出；最晚加入的在最前。
        let list: PasswordList = ok(&env, "password.list", json!({}));
        assert!(!list.masked);
        assert_eq!(list.entries.len(), 1);
        assert_eq!(
            (list.entries[0].index, list.entries[0].value.as_str()),
            (1, SECRET)
        );
        assert_eq!(list.entries[0].success_count, 0);
        assert!(list.entries[0].last_success_at.is_none());
        let id = list.entries[0].id.clone();
        let added = add(&env, Some(OTHER)).expect("加入");
        assert_eq!(
            (added.index, added.added, added.requeued),
            (1, true, 0),
            "没有新的 blocked：不重排"
        );
        let list: PasswordList = ok(&env, "password.list", json!({}));
        assert_eq!(
            list.entries
                .iter()
                .map(|entry| (entry.index, entry.value.as_str()))
                .collect::<Vec<_>>(),
            [(1, OTHER), (2, SECRET)]
        );
        let other_id = list.entries[0].id.clone();
        assert_ne!(other_id, id, "每个条目有自己的 ID");
        // 已有的口令再交一次：判重，不重复存、不重排；当作刚用过，排到最前（序号 1）。
        let again = add(&env, Some(SECRET)).expect("判重");
        assert_eq!((again.index, again.added, again.requeued), (1, false, 0));
        let list: PasswordList = ok(&env, "password.list", json!({}));
        assert_eq!(
            list.entries
                .iter()
                .map(|entry| entry.value.as_str())
                .collect::<Vec<_>>(),
            [SECRET, OTHER]
        );

        // 遮挡模式（SEC-012）：每一项都是固定的遮挡串，整个输出里没有口令。
        let _: Value = ok(
            &env,
            "config.set",
            json!({ "key": "display.mask_secrets", "value": "true" }),
        );
        let masked: PasswordList = ok(&env, "password.list", json!({}));
        assert!(masked.masked);
        assert!(
            masked
                .entries
                .iter()
                .all(|entry| entry.value == MASKED_VALUE)
        );
        assert_eq!(masked.entries.len(), 2);
        let raw = serde_json::to_string(&masked).expect("序列化");
        assert!(!raw.contains(SECRET) && !raw.contains(OTHER), "{raw}");
        let _: Value = ok(
            &env,
            "config.set",
            json!({ "key": "display.mask_secrets", "value": "false" }),
        );
        let shown: PasswordList = ok(&env, "password.list", json!({}));
        assert!(shown.entries.iter().any(|entry| entry.value == SECRET));

        // 删除：序号与 --all 二选一；序号从 1 起；不存在的序号是 NOT_FOUND；ID 太短是用法错误。
        usage::<PasswordRemoveResult>(&env, "password.remove", json!({}));
        usage::<PasswordRemoveResult>(
            &env,
            "password.remove",
            json!({ "target": "1", "all": true }),
        );
        usage::<PasswordRemoveResult>(&env, "password.remove", json!({ "target": "0" }));
        usage::<PasswordRemoveResult>(&env, "password.remove", json!({ "target": "abc" }));
        let seen =
            run::<PasswordRemoveResult>(&env, "password.remove", json!({ "target": "3" }), None);
        let error = seen
            .failure
            .or(seen
                .error
                .map(|info| CommandError::new(info.code, info.message)))
            .expect("越界的序号");
        assert_eq!(error.code, ErrorCode::NotFound);
        let removed: PasswordRemoveResult = ok(&env, "password.remove", json!({ "target": "1" }));
        assert_eq!(removed.removed, 1);
        assert_eq!(
            details(&env, "password_remove"),
            vec![json!({ "removed": 1, "index": 1 })]
        );
        let list: PasswordList = ok(&env, "password.list", json!({}));
        assert_eq!(
            list.entries
                .iter()
                .map(|entry| entry.value.as_str())
                .collect::<Vec<_>>(),
            [OTHER]
        );
        assert_eq!(list.entries[0].id, other_id, "删的是序号 1（最前的那条）");
        // 按条目 ID 的前缀删（至少 8 个字符）；再 `--all`。
        let prefix: String = other_id.chars().take(8).collect();
        let removed: PasswordRemoveResult =
            ok(&env, "password.remove", json!({ "target": prefix }));
        assert_eq!(removed.removed, 1);
        assert_eq!(details(&env, "password_remove")[1], json!({ "removed": 1 }));
        add(&env, Some(OTHER)).expect("加入");
        let removed: PasswordRemoveResult = ok(&env, "password.remove", json!({ "all": true }));
        assert_eq!(removed.removed, 1);
        assert_eq!(details(&env, "password_remove")[2], json!({ "removed": 1 }));
        let list: PasswordList = ok(&env, "password.list", json!({}));
        assert!(list.entries.is_empty());

        // 口令不进任何可见产物：审计事件（项目链与全局链）与提示里都没有它。
        let runtime = env.engine().runtime().expect("状态");
        let mut text = format!("{:?}", list_events(&runtime.global).expect("全局链"));
        let project_db =
            project::open_project_db(&runtime.project_env(), &runtime.default_project_id)
                .expect("项目库");
        text.push_str(&format!("{:?}", list_events(&project_db).expect("项目链")));
        assert!(
            !text.contains(SECRET) && !text.contains(OTHER),
            "审计事件里出现了口令"
        );
    }

    // REQ: LOG-004（`password add` 之后的自动消费不可用时只给提示；提示里没有口令）
    #[test]
    fn log_004_password_add_notices_never_carry_the_secret() {
        let env = Env::new();
        let document = import_one(&env, "加密的归档.zip", "an encrypted archive");
        block(&env, &document);
        let seen =
            run::<PasswordAddResult>(&env, "password.add", json!({ "stdin": true }), Some(SECRET));
        assert!(
            seen.failure.is_none() && seen.error.is_none(),
            "{:?}",
            seen.error
        );
        assert_eq!(seen.notices.len(), 1, "一条提示：{:?}", seen.notices);
        assert!(!seen.notices[0].contains(SECRET), "{}", seen.notices[0]);
        assert!(
            seen.notices[0].contains("没有接着解析"),
            "{}",
            seen.notices[0]
        );
    }

    // REQ: PRS-006（界面的安全输入框经 Rust 一侧把口令交给核心：长期持有的引擎上逐次带口令执行，用完即清；ADR-0043 D136）
    // REQ: LLM-001（口令不经命令参数）
    #[test]
    fn prs_006_password_reaches_the_core_through_a_long_lived_engine_and_does_not_linger() {
        let env = Env::new();
        let engine = env.engine();
        ready(&engine);
        let spec = crate::commands::registry()
            .iter()
            .find(|spec| spec.name == "password.add")
            .expect("password.add");
        assert!(
            spec.password_input,
            "命令定义里标着要口令，适配层据此弹安全输入框"
        );
        assert!(
            crate::commands::registry()
                .iter()
                .filter(|spec| spec.password_input)
                .all(|spec| matches!(spec.name, "password.add" | "llm.config-add")),
            "只有口令本与模型配置的新增命令接受口令"
        );

        // 同一个引擎（不消耗）先后加两条口令。
        for secret in ["第一条口令", "第二条口令"] {
            let reply = engine
                .run_command_with_password(
                    "password.add",
                    json!({}),
                    Zeroizing::new(secret.to_string()),
                )
                .expect("加口令");
            assert!(reply.error.is_none(), "{:?}", reply.error);
            assert!(
                !reply.data.to_string().contains(secret),
                "结果里没有口令明文"
            );
        }
        let list: PasswordList = serde_json::from_value(
            engine
                .run_command("password.list", json!({}))
                .expect("列出")
                .data,
        )
        .expect("契约");
        assert_eq!(list.entries.len(), 2);

        // 用完即清：之后不带口令的 password add 拿不到上一次的口令。
        let error = engine
            .run_command("password.add", json!({}))
            .expect_err("没有口令");
        assert_eq!(error.code, ErrorCode::Usage);

        // 不要口令的命令不接受口令，也不执行。
        let error = engine
            .run_command_with_password(
                "doc.list",
                json!({}),
                Zeroizing::new("不该交出去的口令".to_string()),
            )
            .expect_err("拒绝");
        assert_eq!(error.code, ErrorCode::Usage);
        assert!(!error.message.contains("不该交出去的口令"));
        // 命令失败时（参数不对）口令同样清掉。
        let _ = engine.run_command_with_password(
            "password.add",
            json!({ "no_such_field": true }),
            Zeroizing::new("失败时的口令".to_string()),
        );
        assert_eq!(
            engine
                .run_command("password.add", json!({}))
                .expect_err("没有口令")
                .code,
            ErrorCode::Usage
        );
    }
}
