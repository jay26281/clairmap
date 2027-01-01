//! 随手记命令：添加、版本列表和原文查看（NTE-001–NTE-003、PLT-018；见 command-api.md 与 ADR-0032、ADR-0048）。
//!
//! 命令层只负责取得正文：`--text <正文>`、`--from-clipboard`（`clairmap_platform::clipboard`），标准输入与终端里逐行输入由适配层
//! 读取并转码后填进 `text`（`clairmap_core::text::read_limited` 与 `decode_input`，CLI 的 `--text -`）。校验、判重、加密存储与审计
//! 在 `modules::note`。
//!
//! # 输入
//!
//! `text`（不是 `-`）与 `from_clipboard` 互斥，且必须给一个；两者都没给时核心以 `USAGE` 失败并提示三种输入方式
//! （CLI 在终端里会先转入逐行输入，没有终端才走到这里）。`text` 的值 `-` 表示标准输入，只有 CLI 能读它，核心收到字面的 `-`
//! 以 `USAGE` 拒绝，免得一个无意义的“-”被悄悄存成笔记。命令行上直接写 `--text <正文>` 会进入 shell 历史与进程列表，
//! 帮助里写明，示例改用标准输入。
//!
//! # 错误码
//!
//! 正文为空或没有任何可见字符（只有空白与零宽、双向控制等格式字符）、超过 16 MiB、来源说明不合规、多个输入源、没有输入、
//! 剪贴板为空或不是文本、剪贴板外部工具失败（非超时）：`USAGE`（Linux 上 `xclip`、`wl-paste` 对空剪贴板的退出码各不相同，
//! 提示改用标准输入）；剪贴板读取超时：`INTERNAL`；项目库被别的进程长时间占用：`CONFLICT`（稍后重试）；
//! 归档项目：`DENIED`（全局链记 `denied`）；其余同导入（完整性问题 `INTEGRITY`，磁盘写满等 `INTERNAL`）。
//! 记下之后接着消费本项目的解析队列（ADR-0035 D55 第 1 点，`--no-parse` 跳过）：结果数据的 `parse`、被沙箱拒绝或冲突时
//! 只提示不改错误码，规则同 `import`（sandbox.md 第 14.3 节；实现在 `super::parse`）。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::note::{
    NoteAddParams, NoteAddResult, NoteEditParams, NoteEditResult, NoteHistory, NoteHistoryParams,
    NoteShowParams, NoteVersion,
};
use clairmap_platform::clipboard::{self, ClipboardError};
use serde_json::{Value, json};

use super::ingest::{ingest_error, mask_duplicate, mask_note_origins, write_config, write_session};
use super::project::command_error as project_command_error;
use super::search::{fixed_error, read_target};
use super::{
    ArgSpec, CommandError, CommandSpec, Effect, Example, Group, PROJECT_ARG, Reply, Scope, YES_ARG,
    id_text,
};
use crate::Engine;
use crate::infra::db::{DbError, ReadOnlyDb};
use crate::infra::ids::{HmacIds, is_uuid_v7};
use crate::modules::note::{self, NoteError, NoteOptions, ReadError};
use crate::modules::project::ProjectError;
use crate::text::Zeroizing;

/// 命令组。
pub(super) const GROUPS: &[Group] = &[Group {
    name: "note",
    summary: "随手记：把一段文字（口述、聊天记录、现场发现）记进项目",
}];

const TEXT_ARG: ArgSpec = ArgSpec::option(
    "text",
    "正文",
    "笔记正文。写 - 表示从标准输入读取（推荐）；直接把正文写在命令行上会进入 shell 历史与进程列表，不要用于口令等敏感内容。\
     不带 --text 与 --from-clipboard 时，在终端里逐行输入（Ctrl-D 结束，Windows 按 Ctrl-Z 再回车）",
);
const CLIPBOARD_ARG: ArgSpec = ArgSpec::flag("from_clipboard", "读取系统剪贴板里的文本作为正文");
const NO_PARSE_ARG: ArgSpec = ArgSpec::flag(
    "no_parse",
    "记下之后不接着解析（缺省接着消费本项目的解析队列，结果里带 parse）",
);

const ADD_ARGS: &[ArgSpec] = &[
    TEXT_ARG,
    CLIPBOARD_ARG,
    ArgSpec::option(
        "source",
        "来源",
        "来源说明，如“客户 IT 口述”“微信群记录”；不填则不记。去首尾空白，最长 200 个字符，不含控制字符与不可见的格式字符",
    ),
    ArgSpec::option(
        "on_duplicate",
        "策略",
        "同样内容已存在时：append 仍新建笔记并追加出处（缺省，可由配置 import.on_duplicate 改），remind 不新建笔记、只提醒；以前注销过的内容两种策略都会记下并重新登记",
    )
    .choices(&["append", "remind"]),
    PROJECT_ARG,
    super::classify::CATEGORY_ARG,
    super::classify::TAG_ARG,
    NO_PARSE_ARG,
];

const NOTE_ARG: ArgSpec = ArgSpec::positional("note", "笔记", "完整的笔记 UUID").required();

const EDIT_ARGS: &[ArgSpec] = &[
    NOTE_ARG,
    PROJECT_ARG,
    ArgSpec::option("base_version", "版本", "开始编辑时的完整版本 UUID").required(),
    TEXT_ARG,
    CLIPBOARD_ARG,
    NO_PARSE_ARG,
];
const DELETE_ARGS: &[ArgSpec] = &[NOTE_ARG, PROJECT_ARG, YES_ARG, super::lifecycle::PLAN_ARG];

const HISTORY_ARGS: &[ArgSpec] = &[
    NOTE_ARG,
    PROJECT_ARG,
    ArgSpec::option("limit", "条数", "最多返回的版本数（1–200，缺省 50）").integer(),
    ArgSpec::option("cursor", "游标", "从上一页接续；过期后从首页开始"),
];

const SHOW_ARGS: &[ArgSpec] = &[
    NOTE_ARG,
    PROJECT_ARG,
    ArgSpec::option("version", "版本", "完整的版本 UUID；缺省查看当前版本"),
    ArgSpec::option("offset", "字节", "从此 UTF-8 字节偏移开始，须在字符边界").integer(),
    ArgSpec::option("limit", "字节", "正文窗口字节数上限（1–16384，缺省 4096）").integer(),
];

/// 随手记命令的定义。
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "note.add",
            "记一条随手记：把一段文字存进项目（与导入的文件共用判重，同样的内容会提醒重复）",
            |engine, params: NoteAddParams| add(engine, params).map(Reply::ok),
        )
        .mcp("add_note")
        .args(ADD_ARGS)
        .examples(&[
            Example {
                note: "从标准输入读取正文（推荐，正文不留在命令行上）；PowerShell 先设 $OutputEncoding = [System.Text.UTF8Encoding]::new()，再 '内容' | clairmap note add --text -",
                command: r#"clairmap note add --text - --source "现场访谈""#,
            },
            Example {
                note: "读取剪贴板里的文本",
                command: r#"clairmap note add --from-clipboard --source "微信群记录""#,
            },
            Example {
                note: "在终端里直接运行：逐行输入，Ctrl-D（Windows 按 Ctrl-Z 再回车）结束",
                command: r#"clairmap note add --source "现场访谈""#,
            },
            Example {
                note: "同样的内容已经记过时只提醒，不再新建笔记",
                command: "clairmap note add --text - --on-duplicate remind",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::NoteAdd])
        .needs_state()
        .sample(sample_add)
        .next_steps(add_next_steps)
        .overview(4),
        CommandSpec::engine("note.edit", "追加笔记的新版本", edit)
            .scope(Scope::Project)
            .effect(Effect::Write)
            .needs_state()
            .args(EDIT_ARGS)
            .audit(&[AuditAction::NoteEdit])
            .sample(sample_edit)
        .next_steps(super::parse::parse_steps_in)
            .examples(&[Example {
                note: "将标准输入保存为笔记的新版本",
                command: "clairmap note edit 01900000-0000-7000-8000-000000000001 --base-version 01900000-0000-7000-8000-000000000002 --text -",
            }]),
        CommandSpec::engine("note.delete", "注销笔记及其全部版本", super::lifecycle::delete_note)
            .scope(Scope::Project)
            .effect(Effect::Destructive)
            .needs_state()
            .args(DELETE_ARGS)
            .audit(&[AuditAction::NoteDelete])
            .confirm(super::lifecycle::confirm_note)
            .sample(|engine, scratch| {
                let mut params = sample_version_read(engine, scratch);
                params["yes"] = Value::Bool(true);
                params
            })
            .examples(&[Example {
                note: "确认后注销一条笔记",
                command: "clairmap note delete 01900000-0000-7000-8000-000000000001",
            }]),
        CommandSpec::engine("note.history", "按新到旧查看笔记版本（不读取正文）", history)
            .scope(Scope::Project)
            .needs_state()
            .args(HISTORY_ARGS)
            .sample(sample_version_read)
            .examples(&[Example {
                note: "列出一条笔记的各个版本",
                command: "clairmap note history 01900000-0000-7000-8000-000000000001",
            }]),
        CommandSpec::engine("note.show", "查看当前或指定笔记版本的原文窗口", show)
            .scope(Scope::Project)
            .needs_state()
            .args(SHOW_ARGS)
            .sample(sample_version_read)
            .examples(&[Example {
                note: "按完整版本 ID 查看历史原文",
                command: "clairmap note show 01900000-0000-7000-8000-000000000001 --version 01900000-0000-7000-8000-000000000002",
            }]),
    ]
}

fn sample_version_read(engine: &Engine, _scratch: &std::path::Path) -> Value {
    let note = engine
        .run_command("note.add", json!({"text":"版本示例", "no_parse":true}))
        .expect("添加示例笔记");
    json!({ "note": note.data["note_id"] })
}

fn sample_edit(engine: &Engine, scratch: &std::path::Path) -> Value {
    let mut params = sample_version_read(engine, scratch);
    let current = engine
        .run_command("note.history", params.clone())
        .expect("读取笔记版本");
    params["base_version"] = current.data["versions"][0]["version_id"].clone();
    params["text"] = json!("编辑后的示例笔记");
    params["no_parse"] = json!(true);
    params
}

fn sample_add(_engine: &Engine, _scratch: &std::path::Path) -> Value {
    json!({ "text": "示例笔记：待确认的联系人与时间", "source": "示例来源" })
}

fn local_note_reader(engine: &Engine, note: &str) -> Result<(), CommandError> {
    // 未来的 MCP 等入口须先实现授权与审计，不能仅凭命令是只读就开放历史资料。
    if !matches!(engine.via, Via::Cli | Via::Gui) {
        return Err(CommandError::new(ErrorCode::Denied, "此入口未开放笔记版本"));
    }
    if note.len() != 36 || !is_uuid_v7(note) {
        return Err(CommandError::usage("须提供完整的笔记 UUID"));
    }
    Ok(())
}

fn read_error(error: ReadError) -> CommandError {
    match error {
        ReadError::Usage(message) => CommandError::usage(message),
        ReadError::NotFound => CommandError::new(ErrorCode::NotFound, "笔记或版本不存在或已删除"),
        ReadError::StaleCursor => {
            CommandError::new(ErrorCode::Conflict, "笔记历史游标已过期，请从首页开始")
        }
        ReadError::Integrity => {
            CommandError::new(ErrorCode::Integrity, "笔记版本、引用或原文的完整性检查失败")
        }
        ReadError::Internal => CommandError::new(ErrorCode::Internal, "无法完成笔记读取"),
        ReadError::ObjectBusy => {
            CommandError::new(ErrorCode::Conflict, "笔记原文对象正在被占用，稍后重试")
        }
        ReadError::Sql(error) => fixed_error(DbError::Sql(error)),
    }
}

fn read_budget<T>(
    db: &mut ReadOnlyDb,
    run: impl FnOnce(&ReadOnlyDb, &Arc<AtomicBool>, Instant) -> Result<T, DbError>,
) -> Result<T, CommandError> {
    // 版本键集限制输出行数；时间预算也限制 SQLite 在特别大的旧库中扫描与排序的成本。
    let exceeded = Arc::new(AtomicBool::new(false));
    let deadline = Instant::now() + Duration::from_secs(5);
    db.deadline(deadline, Arc::clone(&exceeded))
        .map_err(fixed_error)?;
    let result = run(db, &exceeded, deadline);
    db.clear_deadline().map_err(fixed_error)?;
    if exceeded.load(Ordering::Relaxed) {
        return Err(CommandError::new(
            ErrorCode::Conflict,
            "笔记读取超过单次工作预算，稍后重试",
        ));
    }
    result.map_err(fixed_error)
}

fn history(engine: &Engine, params: NoteHistoryParams) -> Result<Reply<NoteHistory>, CommandError> {
    local_note_reader(engine, &params.note)?;
    let limit = params.limit.unwrap_or(note::HISTORY_DEFAULT);
    if !(1..=note::HISTORY_MAX).contains(&limit) {
        return Err(CommandError::usage("版本页条数须在 1–200 之间"));
    }
    let cursor = params.cursor.as_deref();
    if cursor.is_some_and(|text| text.is_empty() || text.len() > note::MAX_CURSOR) {
        return Err(CommandError::usage("笔记历史游标无效"));
    }
    let mut target = read_target(engine, params.project.as_deref())?;
    let mut db = target.open_current(engine, super::search::upgrades_on_read(engine))?;
    target.check_migrations(&db)?;
    let ids = HmacIds::new(target.keys()?.id_key());
    let writing = target.live_operation();
    let project = &target.project;
    let result = read_budget(&mut db, |db, exceeded, deadline| {
        target.registry.deadline(deadline, Arc::clone(exceeded))?;
        let read = target.registry.read(|global| {
            Ok(db.read(|view| {
                Ok(note::history(
                    view,
                    global,
                    &ids,
                    project,
                    &params.note,
                    limit,
                    cursor,
                ))
            }))
        });
        target.registry.clear_deadline()?;
        read?
    })?
    .map_err(read_error)?;
    if (cursor.is_some() || result.next_cursor.is_some()) && (writing || target.live_operation()) {
        return Err(CommandError::new(
            ErrorCode::Conflict,
            "项目或全局有进行中的长操作；收尾后请从首页开始",
        ));
    }
    target.recheck()?;
    Ok(Reply::ok(result))
}

fn show(engine: &Engine, params: NoteShowParams) -> Result<Reply<NoteVersion>, CommandError> {
    local_note_reader(engine, &params.note)?;
    let version = params.version.as_deref();
    if version.is_some_and(|id| id.len() != 36 || !is_uuid_v7(id)) {
        return Err(CommandError::usage("须提供完整的版本 UUID"));
    }
    let limit = params.limit.unwrap_or(note::WINDOW_DEFAULT);
    if !(1..=note::WINDOW_MAX).contains(&limit) {
        return Err(CommandError::usage("正文窗口字节数须在 1–16384 之间"));
    }
    let offset = params.offset.unwrap_or(0);
    if offset as usize > note::NOTE_MAX_BYTES {
        return Err(CommandError::usage("原文字节偏移超出笔记大小上限"));
    }
    let target = read_target(engine, params.project.as_deref())?;
    let mut db = target.open_current(engine, super::search::upgrades_on_read(engine))?;
    target.check_migrations(&db)?;
    let keys = target.keys()?;
    let dir = target.dir();
    let result = read_budget(&mut db, |db, _, _| {
        db.read(|view| {
            Ok(note::show(
                view,
                &keys,
                &params.note,
                version,
                offset,
                limit,
                |input| {
                    crate::infra::vault::Vault::read_existing(
                        &dir,
                        &keys,
                        &input.object_id,
                        input.plain_len as usize,
                    )
                },
            ))
        })
    })?
    .map_err(read_error)?;
    target.recheck()?;
    Ok(Reply::ok(result))
}

/// 内容已经入库过时：查看它的全部出处（PLT-018）；接着解析的结果里有失败或沙箱不可用时另给建议。只插值文档 ID。
fn add_next_steps(data: &Value) -> Vec<String> {
    let duplicate = data.get("duplicate").is_some_and(|value| !value.is_null());
    let mut steps = Vec::new();
    if let (true, Some(document)) = (duplicate, id_text(data, "/document_id")) {
        steps.push(format!(
            "clairmap doc provenance {document}  # 这段内容之前已经入库过：查看它的全部出处"
        ));
    }
    steps.extend(super::parse::parse_steps_in(data));
    steps
}

const STDIN_HINT: &str = "要从标准输入读取，写 --text -（如 PowerShell：先设 $OutputEncoding = [System.Text.UTF8Encoding]::new()，再 '内容' | clairmap note add --text -）；\
                          也可用 --from-clipboard，或在终端里直接运行 clairmap note add 逐行输入；\
                          标准输入或标准错误被重定向（管道、文件、脚本）时不会进入交互输入，请用 --text -";

/// 剪贴板读取失败的映射：没有桌面会话、为空、不是文本、过大，以及外部工具失败（`Failed`：启动失败、被信号终止、
/// 非零退出且有输出）都是 `USAGE`，提示改用标准输入；被占用是 `CONFLICT`（稍后重试）；只有超时是 `INTERNAL`。
///
/// 外部工具失败也算用法问题：Linux 上 `xclip -o`、`wl-paste` 在空剪贴板或没有文本类型时的退出码与输出各版本不尽相同
/// （平台层只把“超时内以非零退出码结束、没有任何输出”归为 `NoText`），用户能做的都是换一种输入方式，不是等程序修复。
fn clipboard_failure(error: ClipboardError) -> CommandError {
    let code = match error {
        ClipboardError::Busy => ErrorCode::Conflict,
        ClipboardError::Timeout => ErrorCode::Internal,
        ClipboardError::Unavailable
        | ClipboardError::NoText
        | ClipboardError::TooLarge
        | ClipboardError::InvalidEncoding
        | ClipboardError::Failed => ErrorCode::Usage,
    };
    CommandError::new(code, format!("无法读取剪贴板：{error}")).with_hint(STDIN_HINT)
}

/// 随手记的错误转为命令错误：输入不合规是 `USAGE`，其余按导入的映射。信息里没有正文与来源。
pub(super) fn note_error(error: NoteError) -> CommandError {
    if error.is_usage() {
        let hint = match &error {
            NoteError::TooLarge => "较大的文本请先存成文件，再用 clairmap import 导入",
            NoteError::InvalidSource { .. } => {
                "来源说明最长 200 个字符，不能含控制字符与不可见的格式字符"
            }
            _ => "笔记正文不能为空，也不能只有空白或零宽、双向控制等看不见的字符",
        };
        return CommandError::usage(error.to_string()).with_hint(hint);
    }
    let busy = || {
        CommandError::new(
            ErrorCode::Conflict,
            "项目库正忙，这条笔记没有保存，请稍后重试。",
        )
        .with_hint("命令行可稍后重跑同一条命令")
    };
    match error {
        NoteError::Db(DbError::Busy { .. })
        | NoteError::Ingest(crate::modules::ingest::IngestError::Db(DbError::Busy { .. })) => {
            busy()
        }
        NoteError::Sql(ref sql)
        | NoteError::Ingest(crate::modules::ingest::IngestError::Sql(ref sql))
            if sql.kind() == crate::infra::db::SqlErrorKind::Busy =>
        {
            busy()
        }
        NoteError::Ingest(error) => ingest_error(error),
        NoteError::Db(db) => project_command_error(ProjectError::Db(db)),
        NoteError::Integrity { .. } => CommandError::new(ErrorCode::Integrity, error.to_string())
            .with_hint("运行 clairmap doctor 查看详情与修复建议"),
        NoteError::Sql(sql) if sql.is_integrity() || sql.environment().is_some() => {
            project_command_error(ProjectError::Sql(sql))
        }
        NoteError::Sql(_) | NoteError::Audit(_) | NoteError::Id(_) => {
            CommandError::new(ErrorCode::Internal, error.to_string())
                .with_hint("运行 clairmap doctor 查看详情与修复建议")
        }
        // 前面的 `is_usage` 已经处理。
        NoteError::Empty | NoteError::TooLarge | NoteError::InvalidSource { .. } => {
            CommandError::new(ErrorCode::Usage, error.to_string())
        }
    }
}

/// 取写会话、配置或锁时，这一次随手记还没有写入。
fn before_note_write(mut error: CommandError) -> CommandError {
    if error.code == ErrorCode::Conflict {
        error.message = format!("这条笔记没有保存。{}", error.message);
    }
    error
}

fn validate_input(text: Option<&str>, from_clipboard: bool) -> Result<(), CommandError> {
    // 先检查输入，再取状态：用法错误不触发初始化，也不读剪贴板。
    match (text, from_clipboard) {
        (Some(_), true) => {
            return Err(CommandError::usage(
                "--text 与 --from-clipboard 只能给一个：笔记正文有且只有一个来源",
            ));
        }
        (Some("-"), false) => {
            return Err(CommandError::usage(
                "text 的值 - 表示从标准输入读取，只有命令行能读标准输入；其他入口请直接给出正文",
            ));
        }
        (None, false) => {
            return Err(CommandError::usage("没有给出笔记内容").with_hint(STDIN_HINT));
        }
        _ => {}
    }
    Ok(())
}

fn edit(engine: &Engine, params: NoteEditParams) -> Result<Reply<NoteEditResult>, CommandError> {
    local_note_reader(engine, &params.note)?;
    if params.base_version.len() != 36 || !is_uuid_v7(&params.base_version) {
        return Err(CommandError::usage("须提供完整的版本 UUID"));
    }
    validate_input(params.text.as_deref(), params.from_clipboard)?;
    let (runtime, session) =
        write_session(engine, params.project.as_deref(), AuditAction::NoteEdit)
            .map_err(before_note_write)?;
    let body = match params.text {
        Some(text) => Zeroizing::new(text),
        None => clipboard::read_text().map_err(clipboard_failure)?,
    };
    let lock = super::lifecycle::mutation_lock(engine, &session, AuditAction::NoteEdit)
        .map_err(before_note_write)?;
    let mut result = note::edit_note(
        &session,
        &params.note,
        &params.base_version,
        &body,
        super::lifecycle::retire_for_edit,
    )
    .map_err(note_error)?;
    drop(lock);
    if !result.unchanged {
        if params.no_parse {
            super::extract::maintain_graph(engine, &session, &runtime, false, None, None);
        }
        result.parse =
            super::pipeline::note_follow(engine, &runtime, &session, params.no_parse, false);
    }
    Ok(Reply::ok(result))
}

fn add(engine: &Engine, params: NoteAddParams) -> Result<NoteAddResult, CommandError> {
    let NoteAddParams {
        text,
        from_clipboard,
        source,
        on_duplicate,
        project,
        no_parse,
        category,
        tag,
    } = params;
    if from_clipboard && engine.mcp_access.is_some() {
        return Err(CommandError::new(
            ErrorCode::Denied,
            "MCP 笔记须在参数中提供正文",
        ));
    }
    validate_input(text.as_deref(), from_clipboard)?;
    let tags = crate::modules::classify::validate(category.as_deref(), &tag)
        .map_err(CommandError::usage)?;
    let (runtime, session) = write_session(engine, project.as_deref(), AuditAction::NoteAdd)
        .map_err(before_note_write)?;
    let config = write_config(engine, &runtime, &session.id).map_err(before_note_write)?;
    // 归档项目已在上一步被拒绝：被拒绝时不读剪贴板。
    let body: Zeroizing<String> = match text {
        Some(text) => Zeroizing::new(text),
        None => clipboard::read_text().map_err(clipboard_failure)?,
    };
    let options = NoteOptions {
        on_duplicate: on_duplicate.unwrap_or(config.import.on_duplicate),
        source: source.as_deref(),
        category: category.as_deref(),
        tags: &tags,
    };
    let mut result = note::add_note(&session, &body, &options)
        .map(NoteAddResult::from)
        .map_err(note_error)?;
    if let (Some(_), Some(category)) = (&result.kept_category, &category) {
        result.classify_command = Some(format!(
            "clairmap doc classify {} --category {category} --project {}",
            result.document_id, session.id
        ));
    }
    // 记下之后接着消费本项目的解析队列（ADR-0035 D55 第 1 点；sandbox.md 第 14.3 节）：没有新入队的任务时也消费队列里
    // 已有的；遇到冲突或被沙箱拒绝只给一条提示，笔记照常保存，任务留在 `queued`（`--no-parse` 跳过）。
    result.parse = super::pipeline::note_follow(
        engine,
        &runtime,
        &session,
        no_parse,
        engine.via == clairmap_contracts::audit::Via::Cli,
    );
    if engine.mcp_access.is_none() && config.display.mask_secrets {
        if let Some(duplicate) = &mut result.duplicate {
            mask_duplicate(duplicate);
        }
        mask_note_origins(&mut result.existing_notes);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    // REQ: NTE-001
    #[test]
    fn nte_001_clipboard_tool_failures_are_usage_errors_that_point_to_stdin_and_only_timeouts_are_internal()
     {
        for (error, code) in [
            (ClipboardError::Unavailable, ErrorCode::Usage),
            (ClipboardError::NoText, ErrorCode::Usage),
            (ClipboardError::TooLarge, ErrorCode::Usage),
            (ClipboardError::InvalidEncoding, ErrorCode::Usage),
            // xclip、wl-paste 在空剪贴板上的退出码各版本不同：外部工具失败也让用户换一种输入方式，不是内部错误。
            (ClipboardError::Failed, ErrorCode::Usage),
            (ClipboardError::Busy, ErrorCode::Conflict),
            (ClipboardError::Timeout, ErrorCode::Internal),
        ] {
            let mapped = clipboard_failure(error);
            assert_eq!(mapped.code, code, "{error:?}");
            assert!(
                mapped
                    .hint
                    .as_deref()
                    .is_some_and(|hint| hint.contains("--text -")),
                "{error:?}：提示改用标准输入：{mapped:?}"
            );
        }
        // 退出码：USAGE 是 2，INTERNAL 是 1。
        assert_eq!(
            clipboard_failure(ClipboardError::Failed).code.exit_code(),
            2
        );
        assert_eq!(
            clipboard_failure(ClipboardError::Timeout).code.exit_code(),
            1
        );
    }

    // REQ: NTE-001
    #[test]
    fn nte_001_a_busy_project_database_is_a_retryable_conflict_and_says_the_note_was_not_saved() {
        let busy = NoteError::Db(DbError::Busy {
            path: PathBuf::from("fixture-private-directory/project.db"),
        });
        let mapped = note_error(busy);
        assert_eq!(mapped.code, ErrorCode::Conflict);
        assert_eq!(mapped.message, "项目库正忙，这条笔记没有保存，请稍后重试。");
        let hint = mapped.hint.expect("有建议");
        assert!(
            hint.contains("重跑同一条命令") && !hint.contains("fixture-private-directory"),
            "{hint}"
        );
        assert!(!hint.contains("doctor"), "占用不是损坏：{hint}");
    }

    #[test]
    fn nte_001_note_add_says_content_was_not_saved_when_opening_the_project_is_busy() {
        use crate::infra::db::{OpSpec, SqlError};
        use crate::modules::ingest::test_support::TestProject;
        use clairmap_contracts::audit::Via;
        use std::sync::mpsc::channel;
        use std::time::Duration;

        let project = TestProject::new();
        let engine = project.env.engine();
        let _ = engine.runtime().unwrap();
        let params = json!({"text":"合成待登记正文","no_parse":true});
        let failed = std::thread::scope(|scope| {
            let (locked, ready) = channel();
            let (release, unlocked) = channel();
            let db = &project.session.db;
            let writer = scope.spawn(move || {
                db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |_| {
                    locked.send(()).unwrap();
                    let _ = unlocked.recv_timeout(Duration::from_secs(20));
                    Ok::<(), SqlError>(())
                })
                .unwrap();
            });
            ready.recv().unwrap();
            let result = engine.run_command("note.add", params.clone());
            release.send(()).unwrap();
            writer.join().unwrap();
            result
        });
        let error = failed.unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict);
        assert!(error.message.contains("这条笔记没有保存"));
        assert!(!error.message.contains("project.db"));
        assert!(!error.message.contains("合成待登记正文"));
        let retry = engine.run_command("note.add", params).unwrap();
        assert!(retry.data["created_note"].as_bool().unwrap());
    }
}
