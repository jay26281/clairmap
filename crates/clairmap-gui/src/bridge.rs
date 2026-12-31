//! 界面与核心之间的桥（PLT-001、ARC-007）：前端只有一个通用入口，把“规范名 + 参数 JSON”交给核心的命令注册表执行。
//!
//! 界面不单独登记命令，也不给命令加参数：能调用什么、参数是什么，全由 `clairmap-core` 的注册表决定。这里只做适配层该做的事：
//!
//! - **确认**（SEC-011、command-api.md 第 4 节）：破坏性命令与“适配层不得代为确认”的调用，由 Rust 一侧经 [`Dialogs`] 弹
//!   系统确认框，展示核心给出的确认文本；前端传来的 `yes` 一律丢掉，所以页面里的脚本代答不了。确认之后用核心给出的确认参数
//!   执行（对象已固定为确认时解析出的那个）。
//! - **一次性提示与下一步建议**：命令之后先取走结构化的提示（[`Engine::take_advice`]，带代码，界面按代码显示中文按钮），
//!   再取普通文字提示（[`Engine::take_notices`]），连同注册表声明的下一步建议（文字与 [`commands::CommandSpec::suggestion_advice`]）
//!   一起交给前端呈现。
//! - **进度**：把核心的进度事件（只有计数，没有路径与名称）转成前端事件的载荷，并限制频率。
//! - **问答流**（ADR-0050 第 2 节）：只有注册表声明了 `cli.qa-stream-event`、允许 GUI 调用的命令接调用专属的通道
//!   （[`execute_streaming`]）；事件经有界队列（[`StreamPump`]）交给另一个线程转发，页面卡住或掉线不阻塞核心，
//!   队列满或单条超过 4 KiB 的事件直接丢掉（只是预览：终态以回包与 `qa.show` 为准）。
//!
//! 这个模块不依赖 Tauri，所有平台都编译、都测试；窗口与系统对话框在 `app.rs`。

use std::sync::Mutex;
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::cli::{CommandAdvice, ErrorCode, ErrorInfo};
use clairmap_contracts::entity::ProjectionStatus;
use clairmap_contracts::qa_cmd::{QaStreamEvent, STREAM_EVENT_MAX_BYTES};
use clairmap_core::commands::{self, Effect, Scope};
use clairmap_core::text::Zeroizing;

use crate::pool::{Dropped, Lane, Origin};
use clairmap_core::{CommandError, Engine, ProgressEvent, ProgressPhase};
use serde::Serialize;
use serde_json::Value;

/// 向用户提问的通道：真实实现是系统确认框（`app.rs`），测试用脚本化的实现。
pub(crate) trait Dialogs {
    /// 展示 `text`（核心给出的确认内容：将要发生什么、规模、能否恢复）并请用户确认；只有明确同意才返回 `true`。
    fn confirm(&self, text: &str) -> bool;
}

/// 一次命令调用的结果：前三个字段与 `cli.envelope` 相同，后两个是适配层自己的呈现信息。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct Outcome {
    /// 是否成功；带结果的失败（`PARTIAL`、`CHECK_FAILED`）为 `false` 而 `data` 仍在。
    pub ok: bool,
    /// 命令的输出（输出类型的 JSON 形态）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    /// 错误；成功时没有。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorInfo>,
    /// 图谱详情或邻域尚待确认时的覆盖状态（与 `cli.envelope` 的同名字段相同）：此时成功而没有结果数据，界面按“投影进行中”显示。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projection: Option<ProjectionStatus>,
    /// 核心的一次性提示（如新生成了主密钥，提示它的位置与备份建议）。
    pub notices: Vec<String>,
    /// 注册表声明的下一步建议（命令行写法）。
    pub suggestions: Vec<String>,
    /// 核心的结构化一次性提示（`cli.command-advice`：代码、中文说明、参数），如图谱投影的结果与下一步。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub advice: Vec<CommandAdvice>,
    /// 注册表按结果给出的结构化下一步建议。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub next_advice: Vec<CommandAdvice>,
}

impl Outcome {
    /// 没有结果数据的失败。
    pub(crate) fn failed(error: &CommandError, notices: Vec<String>) -> Self {
        Self::failed_with_advice(error, notices, Vec::new())
    }

    fn failed_with_advice(
        error: &CommandError,
        notices: Vec<String>,
        advice: Vec<CommandAdvice>,
    ) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(error.info()),
            projection: None,
            notices,
            suggestions: Vec::new(),
            advice,
            next_advice: Vec::new(),
        }
    }

    /// 界面自己的内部错误（如执行线程异常结束）。说明是固定文字，不含任何来自资料的内容。
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    pub(crate) fn internal(message: &str) -> Self {
        Self::failed(&CommandError::new(ErrorCode::Internal, message), Vec::new())
    }
}

/// 用户在确认框里没有同意时的结果：与 CLI 的取消一致（`DENIED`，什么都没有做）。
fn cancelled() -> CommandError {
    CommandError::new(ErrorCode::Denied, "已取消，没有做任何改动。")
}

/// 执行前的确认：返回这次调用是否由人亲自确认过（决定经哪个引擎入口执行），并把参数换成确认之后要执行的参数。
fn confirm(
    engine: &Engine,
    spec: &commands::CommandSpec,
    params: &mut Value,
    dialogs: &dyn Dialogs,
) -> Result<bool, CommandError> {
    // 前端不能代答：它传来的 `yes` 不算数，一律丢掉，下面确认通过后再由这里补上。
    if let Some(object) = params.as_object_mut() {
        object.remove("yes");
    }
    let destructive = spec.effect == Effect::Destructive;
    // 适配层不得代为确认的调用（如把 sandbox.min_level 设为 L0）：只在确认框里由人确认。
    if let Some(confirmation) = engine.human_confirmation(spec.name, params)? {
        if !dialogs.confirm(&confirmation.text) {
            return Err(cancelled());
        }
        *params = confirmation.params;
        if destructive && let Some(object) = params.as_object_mut() {
            object.insert("yes".to_string(), Value::Bool(true));
        }
        return Ok(true);
    }
    if destructive {
        // 先取确认内容：对象不存在、命令一定会被拒绝（如删除默认项目）时在这里就报错，不再询问。
        // 破坏性命令必有确认内容（注册表的校验强制）；万一没有，宁可不执行。
        let Some(confirmation) = engine.confirmation(spec.name, params.clone())? else {
            return Err(CommandError::new(
                ErrorCode::Internal,
                "破坏性命令没有确认内容，没有执行。",
            ));
        };
        if !dialogs.confirm(&confirmation.text) {
            return Err(cancelled());
        }
        // 用确认时解析出的对象执行，而不是回头再解析一遍前端给的文本。
        *params = confirmation.params;
        if let Some(object) = params.as_object_mut() {
            object.insert("yes".to_string(), Value::Bool(true));
        }
    }
    Ok(false)
}

/// 执行一条命令：`name` 是注册表里的规范名，`params` 是该命令参数类型的 JSON 形态。
///
/// 引擎由调用方构造（入口 `gui`、进度回调与解析的交互钩子都在那里接上）：只读的普通调用从引擎池借（[`execute_call`]，BUG-14），
/// 其余每次调用新建一个。
pub(crate) fn execute(
    engine: &Engine,
    name: &str,
    params: Value,
    dialogs: &dyn Dialogs,
) -> Outcome {
    execute_inner(engine, name, params, dialogs, None, None)
}

/// 这次调用在核心里会不会写（BUG-14，独立评审阻断 2）：注册表的副作用不是 `read_only` 的算写；`read_only` 的命令里，
/// 核心还会按实际参数把一部分改成写（`clairmap-core` 的 `commands/mod.rs` 里 `WriteWhen` 那一段：条件命中时
/// `Effect::ReadOnly` 改为 `Effect::Write`，写审计、补记延后的主密钥导入、写检查点）。
///
/// 核心没有公开“按这次参数算副作用”的函数，只公开了每个条件分支写哪种审计（[`commands::CommandSpec::conditional_audit`]）。
/// 这里照核心现有的条件对应到参数：审计动作 `reveal` 的分支在参数 `reveal` 为真时命中（`mention.list`、`mention.show`、
/// `password.list`、`rule.test`），`search_all` 的分支在参数 `all_projects` 为真时命中（`search.text`、`search.filter`）。
/// 参数在但不是 `false` 的也算命中；认不出的审计动作（核心以后新加的条件写）一律当写，宁可不进池。
/// 测试 `sec_006_conditional_writes_match_the_core` 遍历注册表核对这张对应表。认不出的命令也算写。
pub(crate) fn writes(name: &str, params: &Value) -> bool {
    let Some(spec) = commands::find(name) else {
        return true;
    };
    if !matches!(spec.effect, Effect::ReadOnly) {
        return true;
    }
    spec.conditional_audit()
        .iter()
        .any(|actions| match condition_flag(actions) {
            Some(flag) => params
                .get(flag)
                .is_some_and(|value| *value != Value::Bool(false)),
            None => true,
        })
}

/// 核心一个条件写分支对应的参数名；认不出时为 `None`（调用方一律当写）。
fn condition_flag(actions: &[AuditAction]) -> Option<&'static str> {
    match actions {
        [AuditAction::Reveal] => Some("reveal"),
        [AuditAction::SearchAll] => Some("all_projects"),
        _ => None,
    }
}

/// 不进池的调用（写命令、带进度标记或输出流的调用）前后的整池作废：这次调用会写（[`writes`]）就在开始与结束时作废，
/// 写命令之后（换密钥、切项目、删项目、带 `reveal` 的读取等）池里不留按旧状态载入的引擎。`run` 自己新建引擎执行。
/// 用户发起的（`origin` 为 [`Origin::User`]）同时让闲置计时重新开始；后台推进不算。
pub(crate) fn around_unpooled<R>(
    pool: &crate::pool::ReadPool<Engine>,
    origin: Origin,
    name: &str,
    params: &Value,
    run: impl FnOnce() -> R,
) -> R {
    if origin == Origin::User {
        pool.touch();
    }
    let invalidates = writes(name, params);
    if invalidates {
        pool.invalidate();
    }
    // 后台推进在跑期间普通读取多开位子（BUG-29）；守卫在 panic 时也结束。
    let _pushing = (name == BACKGROUND_COMMAND).then(|| pool.pushing());
    let result = run();
    if invalidates {
        pool.invalidate();
    }
    result
}

/// 这次调用是用户发起的还是后台的（引擎池的闲置计时只看用户发起的调用，负责人 2026-12-17 定，口径由验收定）：
/// 前端给界面定时发的查询带上 `background`；后台推进（[`BACKGROUND_COMMAND`]）不看标志，一律算后台；其余都算用户发起。
pub(crate) fn call_origin(name: &str, background: bool) -> Origin {
    if background || name == BACKGROUND_COMMAND {
        Origin::Background
    } else {
        Origin::User
    }
}

/// 界面的一次普通调用（不带进度标记、不带输出流、不带口令）：`make` 新建一个入口为 `gui` 的引擎。
///
/// 这次调用不写（[`writes`]）就从引擎池借引擎（[`crate::pool`]，BUG-14），在后端排队；`urgent` 为真时排到队首
/// （前端标的高优先读取），界面定时发的查询走后台道（BUG-29）。会写的照旧每次新建，不排队，前后整池作废（[`around_unpooled`]）。
/// `origin` 说这次调用是不是用户发起的：前端给定时查询带上后台标志（负责人 2026-12-17 定，闲置计时只看用户发起的调用）。
/// `queue` 是普通读取的队列标签（BUG-29，前端按页面给）：排队时被 [`cancel_queued`] 摘掉就不执行，返回 [`dropped_outcome`]。
/// 只对只读调用有意义：写命令带了一律忽略（它们不排队，本来就摘不到）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_call(
    pool: &crate::pool::ReadPool<Engine>,
    urgent: bool,
    origin: Origin,
    queue: Option<&str>,
    make: impl FnOnce() -> Engine,
    name: &str,
    params: Value,
    dialogs: &dyn Dialogs,
) -> Outcome {
    if !writes(name, &params) {
        let tag = queue.filter(|tag| valid_token(tag));
        return match pool.lease_in(Lane::of(urgent, origin), origin, tag, make) {
            Ok(engine) => execute(&engine, name, params, dialogs),
            Err(Dropped) => dropped_outcome(),
        };
    }
    let checked = params.clone();
    around_unpooled(pool, origin, name, &checked, || {
        execute(&make(), name, params, dialogs)
    })
}

/// 排着的读取被摘掉（离开了页面）：没有执行。前端照“已离开页面”处理，不显示。
pub(crate) fn dropped_outcome() -> Outcome {
    Outcome::failed(
        &CommandError::new(ErrorCode::Conflict, "已离开页面，这条读取没有执行。"),
        Vec::new(),
    )
}

/// 摘掉带这个队列标签、还在排队的普通读取（BUG-29）；已开始的不动。标签不合规时什么也不做。返回摘掉几条。
pub(crate) fn cancel_queued(pool: &crate::pool::ReadPool<Engine>, tag: &str) -> usize {
    if valid_token(tag) {
        pool.cancel_queued(tag)
    } else {
        0
    }
}

/// 界面的一次带口令的调用（PRS-006）：照旧每次新建引擎，不管命令本身是不是只读，开始与结束时都整池作废。
/// 口令只能由用户输入，算用户发起的调用。
pub(crate) fn execute_password_call(
    pool: &crate::pool::ReadPool<Engine>,
    make: impl FnOnce() -> Engine,
    name: &str,
    params: Value,
    password: Zeroizing<String>,
    dialogs: &dyn Dialogs,
) -> Outcome {
    pool.touch();
    pool.invalidate();
    let outcome = execute_with_password(&make(), name, params, password, dialogs);
    pool.invalidate();
    outcome
}

/// 执行一条带问答流的命令（ADR-0050 第 2 节）：事件经 `sink` 交出，只是预览；终态以返回的结果为准。
/// 只有注册表声明了 `cli.qa-stream-event`、允许 GUI 调用的命令接受；别的命令一律拒绝，不执行。
pub(crate) fn execute_streaming(
    engine: &Engine,
    name: &str,
    params: Value,
    dialogs: &dyn Dialogs,
    sink: &mut dyn FnMut(QaStreamEvent),
) -> Outcome {
    execute_inner(engine, name, params, dialogs, None, Some(sink))
}

/// 这条命令能不能接问答流：注册表声明了 `cli.qa-stream-event`，并且允许 GUI 调用。
pub(crate) fn streams(spec: &commands::CommandSpec) -> bool {
    spec.stream_output() == Some("cli.qa-stream-event") && spec.allows_via(Via::Gui)
}

/// 带口令执行一条命令（PRS-006、LLM-001、D136）：口令来自界面的安全输入框，经 Rust 一侧直接交给核心，不进命令参数。
///
/// 只有注册表里标着 `password_input` 的命令接受口令；别的命令一律拒绝，口令随之清零丢弃。
pub(crate) fn execute_with_password(
    engine: &Engine,
    name: &str,
    params: Value,
    password: Zeroizing<String>,
    dialogs: &dyn Dialogs,
) -> Outcome {
    execute_inner(engine, name, params, dialogs, Some(password), None)
}

fn execute_inner(
    engine: &Engine,
    name: &str,
    mut params: Value,
    dialogs: &dyn Dialogs,
    password: Option<Zeroizing<String>>,
    stream: Option<&mut dyn FnMut(QaStreamEvent)>,
) -> Outcome {
    let Some(spec) = commands::find(name) else {
        // 不回显传入的名称：它来自页面。
        return Outcome::failed(&CommandError::usage("未知命令。"), Vec::new());
    };
    if !spec.is_engine() {
        return Outcome::failed(
            &CommandError::usage("这条命令只存在于命令行，界面不能调用。"),
            Vec::new(),
        );
    }
    if password.is_some() && !spec.password_input {
        return Outcome::failed(&CommandError::usage("这条命令不接受口令。"), Vec::new());
    }
    if stream.is_some() && (!streams(spec) || password.is_some()) {
        return Outcome::failed(&CommandError::usage("这条命令没有输出流。"), Vec::new());
    }
    if streams(spec) && stream.is_none() {
        return Outcome::failed(&CommandError::usage("这条命令需要输出流。"), Vec::new());
    }
    let result = confirm(engine, spec, &mut params, dialogs).and_then(|human| {
        if let Some(sink) = stream {
            // 流式命令（qa.ask）不是破坏性的，也不要人确认；万一将来要，宁可不执行。
            if human {
                return Err(CommandError::new(
                    ErrorCode::Internal,
                    "需要人确认的命令不能接输出流，没有执行。",
                ));
            }
            return engine.run_command_with_qa_stream(spec.name, params, sink);
        }
        match password {
            // 口令命令不是破坏性的，也没有“需要人确认”的调用；万一将来有，宁可不执行。
            Some(_) if human => Err(CommandError::new(
                ErrorCode::Internal,
                "需要人确认的命令不能同时带口令，没有执行。",
            )),
            Some(password) => engine.run_command_with_password(spec.name, params, password),
            None if human => engine.run_command_confirmed_by_human(spec.name, params),
            None => engine.run_command(spec.name, params),
        }
    });
    // 命令失败时同样要取：初始化可能已经完成，提示（如主密钥的位置与备份建议）必须让用户看到。
    // 先取带代码的提示，再取普通文字提示：`take_notices` 会把还没取走的结构化提示折成文字，先取就不会重复。
    let advice = engine.take_advice();
    let notices = engine.take_notices();
    match result {
        Ok(reply) => replied(spec, reply, notices, advice),
        Err(error) => Outcome::failed_with_advice(&error, notices, advice),
    }
}

/// 核心的回复转成前端的结果。图谱条目尚待确认时（`projection` 有值）核心不给数据，这里也不给 `data`，
/// 界面据 `projection` 与 `graph.*` 提示显示“投影进行中”，不当成错误。
fn replied(
    spec: &commands::CommandSpec,
    reply: commands::CommandReply,
    notices: Vec<String>,
    advice: Vec<CommandAdvice>,
) -> Outcome {
    let pending = reply.projection.is_some();
    Outcome {
        ok: reply.error.is_none(),
        suggestions: if pending {
            Vec::new()
        } else {
            spec.suggestions(&reply.data)
        },
        next_advice: if pending {
            Vec::new()
        } else {
            spec.suggestion_advice(&reply.data)
        },
        data: (!pending).then_some(reply.data),
        error: reply.error,
        projection: reply.projection,
        notices,
        advice,
    }
}

/// 命令清单的一项（能力发现，D126、gui.md 第 10.1 节）：外壳的元数据，前端据此决定页面与动作是否出现。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ManifestEntry {
    /// 规范名。
    pub name: &'static str,
    /// 副作用：`read_only`、`write`、`destructive`。
    pub effect: &'static str,
    /// 作用域：`global`、`project`。
    pub scope: &'static str,
    /// 参数的契约名。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<&'static str>,
    /// 输出的契约名。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<&'static str>,
    /// 要不要口令（界面用安全输入框收，经 [`execute_with_password`] 交给核心）。
    pub password_input: bool,
    /// 参数的字段名（能力发现细到参数：如 `search.text` 有没有 `all_projects`，G3）。
    pub args: Vec<&'static str>,
}

/// 命令清单：注册表里界面能调用的命令（只存在于命令行的不列）。不给前端执行清单之外命令的能力：执行仍经 [`execute`] 查注册表。
pub(crate) fn manifest() -> Vec<ManifestEntry> {
    commands::registry()
        .iter()
        .filter(|spec| spec.is_engine())
        .map(|spec| ManifestEntry {
            name: spec.name,
            effect: match spec.effect {
                Effect::ReadOnly => "read_only",
                Effect::Write => "write",
                Effect::Destructive => "destructive",
            },
            scope: match spec.scope {
                Scope::Global => "global",
                Scope::Project => "project",
            },
            params: spec.params,
            output: spec.output,
            password_input: spec.password_input,
            args: spec.args.iter().map(|arg| arg.name).collect(),
        })
        .collect()
}

/// 进度事件交给前端的载荷：只有阶段与计数，没有路径、文件名与来源（核心的事件里本来就没有）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ProgressPayload {
    /// 前端发起调用时给的标记，用来把事件对到那一次调用上；只允许字母、数字、连字符与下划线。
    pub token: String,
    /// 阶段：`scanning`、`resuming`、`importing`、`finishing`、`parsing`、`extracting`、`analyzing`。
    pub phase: &'static str,
    /// 批次 ID；解析阶段为空串。
    pub batch_id: String,
    /// 导入：已枚举的文件数。解析：已知总数。
    pub files_seen: u64,
    /// 导入：已提交的条目数。解析：已结束的任务数。
    pub completed: u64,
    /// 已读取处理的字节数（解析阶段为 0）。
    pub bytes_done: u64,
    /// 超过 60 秒没有读到任何字节的在读文件数。
    pub stalled: u32,
    /// 续导：上次已经确认完成的条目数。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resumed: Option<u64>,
    /// 解析与语义分析：估算的剩余时间（秒）；没有估算为 0。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining_secs: Option<u64>,
}

/// 阶段的名称（前端按它选文案）。
fn phase_name(phase: &ProgressPhase) -> &'static str {
    match phase {
        ProgressPhase::Scanning => "scanning",
        ProgressPhase::Resuming { .. } => "resuming",
        ProgressPhase::Importing => "importing",
        ProgressPhase::Finishing => "finishing",
        ProgressPhase::Parsing { .. } => "parsing",
        ProgressPhase::Extracting { .. } => "extracting",
        ProgressPhase::Analyzing { .. } => "analyzing",
        ProgressPhase::Projecting { .. } => "projecting",
        ProgressPhase::AssessingRisk { .. } => "assessing_risk",
        ProgressPhase::Indexing { .. } => "indexing",
    }
}

/// 把核心的进度事件转成前端事件的载荷。
pub(crate) fn progress_payload(token: &str, event: &ProgressEvent) -> ProgressPayload {
    let (resumed, remaining_secs) = match event.phase {
        ProgressPhase::Resuming { done } => (Some(done), None),
        ProgressPhase::Parsing { remaining_secs, .. }
        | ProgressPhase::Analyzing { remaining_secs, .. } => (None, Some(remaining_secs)),
        _ => (None, None),
    };
    ProgressPayload {
        token: token.to_string(),
        phase: phase_name(&event.phase),
        batch_id: event.batch_id.clone(),
        files_seen: event.files_seen,
        completed: event.completed,
        bytes_done: event.bytes_done,
        stalled: event.stalled,
        resumed,
        remaining_secs,
    }
}

/// 进度标记是否合规：前端自己生成的短标识，只含字母、数字、连字符与下划线，不超过 64 个字符。
pub(crate) fn valid_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 64
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// 可取消的调用（gui.md 第 13.10 节）：带进度标记的调用登记一面中断标志，经 [`clairmap_core::Engine::with_interrupt`] 交给核心；
/// 前端用同一个标记请求取消时置起它，支持中断的命令（如 `llm test`）看到后收尾。命令结束时注销。
/// 标记由前端生成、只用来认这次调用，不带任何内容。
#[derive(Debug, Default)]
pub(crate) struct Interrupts {
    flags: Mutex<std::collections::HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>>,
}

impl Interrupts {
    /// 为一次调用登记中断标志；标记不合规时不登记。
    pub(crate) fn register(
        &self,
        token: &str,
    ) -> Option<std::sync::Arc<std::sync::atomic::AtomicBool>> {
        if !valid_token(token) {
            return None;
        }
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.lock().insert(token.to_string(), flag.clone());
        Some(flag)
    }

    /// 调用结束：注销。
    pub(crate) fn finish(&self, token: &str) {
        self.lock().remove(token);
    }

    /// 请求取消：标记对应的调用还在进行时置起它的标志，返回是否找到。
    pub(crate) fn cancel(&self, token: &str) -> bool {
        match self.lock().get(token) {
            Some(flag) => {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    /// 窗口关闭：置起所有进行中的调用的中断标志（发起问答的窗口退出时请求取消，ADR-0050 第 2 节）。
    pub(crate) fn cancel_all(&self) {
        for flag in self.lock().values() {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    fn lock(
        &self,
    ) -> std::sync::MutexGuard<
        '_,
        std::collections::HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>,
    > {
        self.flags
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// 问答流的有界队列（ADR-0050 第 2 节）：核心在调用线程上交出事件，这里只做序列化、量大小、`try_send`，不等待；
/// 另一个线程把事件转给前端的通道。页面卡住或掉线时队列会满，后来的事件直接丢掉，核心照常收尾。
pub(crate) struct StreamPump {
    sender: Option<SyncSender<Value>>,
    worker: Option<JoinHandle<()>>,
    dropped: u64,
}

/// 队列容量：一轮的事件不多（开始、几个阶段、每条陈述一个、终态），64 足够，满了说明页面没在收。
pub(crate) const STREAM_BUFFER: usize = 64;

impl StreamPump {
    /// 启动转发线程：`deliver` 把一条事件交给前端（Tauri 通道）；它失败（窗口已关）不影响命令。
    pub(crate) fn start(mut deliver: impl FnMut(Value) + Send + 'static) -> Self {
        let (sender, receiver) = sync_channel::<Value>(STREAM_BUFFER);
        let worker = std::thread::Builder::new()
            .name("qa-stream".to_string())
            .spawn(move || {
                for event in receiver {
                    deliver(event);
                }
            })
            .ok();
        Self {
            sender: worker.as_ref().map(|_| sender),
            worker,
            dropped: 0,
        }
    }

    /// 交出一条事件：序列化后超过 4 KiB、队列满或转发线程已经没了，都丢掉，不阻塞。
    pub(crate) fn push(&mut self, event: &QaStreamEvent) {
        let Some(sender) = &self.sender else {
            self.dropped += 1;
            return;
        };
        let value = match serde_json::to_value(event) {
            Ok(value) => value,
            Err(_) => {
                self.dropped += 1;
                return;
            }
        };
        if serde_json::to_vec(&value).map_or(true, |bytes| bytes.len() > STREAM_EVENT_MAX_BYTES) {
            self.dropped += 1;
            return;
        }
        match sender.try_send(value) {
            Ok(()) => {}
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => self.dropped += 1,
        }
    }

    /// 丢掉了多少条（测试用；丢掉的只是预览，不必告诉前端）。
    #[cfg(test)]
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped
    }

    /// 命令结束：关上队列，等转发线程把已排队的事件交完（都是小消息，交给通道不等页面处理）。
    pub(crate) fn finish(mut self) {
        self.close();
    }

    fn close(&mut self) {
        self.sender = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for StreamPump {
    fn drop(&mut self) {
        self.close();
    }
}

/// 后台推进用的命令（ADR-0052 D174）：本窗口的后台推进只调它，前台写命令之前让它在批边界收尾。
pub(crate) const BACKGROUND_COMMAND: &str = "pipeline.run";

/// 前台写命令之前等后台让行的上限（gui.md 第 6.16 节）：超过就照常执行前台命令，冲突按原错误报告。
pub(crate) const FOREGROUND_WAIT: Duration = Duration::from_secs(5);

/// 关闭窗口时等后台收尾的上限：还没退出就随进程结束（已提交的批都在，下次打开接着做）。
pub(crate) const CLOSE_WAIT: Duration = Duration::from_secs(2);

/// 后台推进与前台命令的让行（ADR-0052 D174 第 4 点“前台优先”）。
///
/// 后台的 `pipeline.run` 调用登记一面让行标志（经 [`with_background_yield`] 交给核心，核心在批边界收尾、
/// 结果标出 `yielded`）；前台写命令开始前置起所有登记的标志，等它们退出（至多 [`FOREGROUND_WAIT`]），前台命令进行期间
/// 新登记的后台调用一开始就带着让行标志。这里只置标志、不执行任何命令，也不登记新的进程内命令。
#[derive(Debug, Default)]
pub(crate) struct Background {
    inner: Mutex<BackgroundInner>,
    changed: std::sync::Condvar,
}

#[derive(Debug, Default)]
struct BackgroundInner {
    running: std::collections::HashMap<u64, std::sync::Arc<std::sync::atomic::AtomicBool>>,
    next: u64,
    foreground: usize,
}

/// 一次登记的后台调用；放下时注销。
pub(crate) struct BackgroundCall<'a> {
    owner: &'a Background,
    id: u64,
}

impl Drop for BackgroundCall<'_> {
    fn drop(&mut self) {
        let mut inner = self.owner.lock();
        inner.running.remove(&self.id);
        drop(inner);
        self.owner.changed.notify_all();
    }
}

/// 一次前台写命令；放下时前台计数减一（后台随后由前端或线程重新唤醒）。
pub(crate) struct ForegroundCall<'a> {
    owner: &'a Background,
}

impl Drop for ForegroundCall<'_> {
    fn drop(&mut self) {
        let mut inner = self.owner.lock();
        inner.foreground = inner.foreground.saturating_sub(1);
        drop(inner);
        self.owner.changed.notify_all();
    }
}

impl Background {
    /// 登记一次后台调用的中断标志；正有前台命令时立即置起（一开始就让行）。
    pub(crate) fn begin(
        &self,
        flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> BackgroundCall<'_> {
        let mut inner = self.lock();
        if inner.foreground > 0 {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let id = inner.next;
        inner.next += 1;
        inner.running.insert(id, flag);
        BackgroundCall { owner: self, id }
    }

    /// 前台写命令开始：置起所有后台调用的标志，等它们退出，至多 `wait`。返回的值放下时前台结束。
    pub(crate) fn foreground(&self, wait: Duration) -> ForegroundCall<'_> {
        let mut inner = self.lock();
        inner.foreground += 1;
        for flag in inner.running.values() {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let deadline = Instant::now() + wait;
        while !inner.running.is_empty() {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            inner = match self.changed.wait_timeout(inner, deadline - now) {
                Ok((guard, _)) => guard,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
        drop(inner);
        ForegroundCall { owner: self }
    }

    /// 关闭窗口：置起所有后台调用的标志，等它们退出，至多 `wait`；返回是否都已退出。
    pub(crate) fn stop_all(&self, wait: Duration) -> bool {
        let mut inner = self.lock();
        for flag in inner.running.values() {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let deadline = Instant::now() + wait;
        while !inner.running.is_empty() {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            inner = match self.changed.wait_timeout(inner, deadline - now) {
                Ok((guard, _)) => guard,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
        true
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BackgroundInner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// 这条命令要不要让后台先让行：写命令与破坏性命令（后台推进本身除外）。只读命令照常与后台并行。
pub(crate) fn needs_foreground(name: &str) -> bool {
    name != BACKGROUND_COMMAND
        && commands::find(name).is_some_and(|spec| !matches!(spec.effect, Effect::ReadOnly))
}

/// 把后台推进的让行标志接到引擎上（BUG11-D1）：经 [`Engine::with_pipeline_yield`] 交给核心，核心在批边界收尾、
/// 结果标出 `yielded`。让行是等待、不是失败：前端见到 `yielded` 等前台写命令结束再接着推进。取消（切换项目、
/// 关窗口）另走进度标记登记的中断标志，结果标出 `interrupted`，两面标志不共用。
pub(crate) fn with_background_yield(
    engine: Engine,
    flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Engine {
    engine.with_pipeline_yield(flag)
}

/// WebView 用户数据目录在应用本地数据目录下的子目录名：`webview-offline-` 加启动参数的散列（8 位十六进制）；
/// 用环境变量或参数指到别的数据目录时，再加数据目录路径的散列（12 位），让不同数据目录的实例各用各的 WebView 进程与数据，
/// 互不挂到一起。散列是 FNV-1a，跨版本稳定，目录名里不露出路径。
///
/// 带上启动参数（[`crate::security::BROWSER_ARGS`]）是因为 WebView2 不许参数不同的两个程序同时用一个目录，后开的那个
/// 建不出窗口、直接退出：参数一改，名字跟着变，旧版窗口还开着时新版照样打得开。以前的版本用 `webview`。
/// 窗口是无痕模式，旧目录里没有要迁移的东西。
pub(crate) fn webview_subdir(locations: Option<&clairmap_core::Locations>) -> String {
    webview_subdir_for(crate::security::BROWSER_ARGS, locations)
}

fn webview_subdir_for(args: &str, locations: Option<&clairmap_core::Locations>) -> String {
    use clairmap_contracts::system::PathSource;
    let hash = |text: &str| {
        text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
    };
    let base = format!("webview-offline-{:08x}", hash(args) & 0xffff_ffff);
    match locations {
        Some(locations) if locations.data_dir.source != PathSource::Default => {
            let dir = hash(&locations.data_dir.path.to_string_lossy());
            format!("{base}-{:012x}", dir & 0xffff_ffff_ffff)
        }
        _ => base,
    }
}

/// 前端给的通道标识先按普通值校验（ADR-0050 第 2 节）：`__CHANNEL__:` 加十位以内的数字。
pub(crate) fn valid_stream_id(text: &str) -> bool {
    text.strip_prefix("__CHANNEL__:").is_some_and(|id| {
        !id.is_empty() && id.len() <= 10 && id.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// 进度事件的限频：核心的回调在提交线程里调用，必须尽快返回；同一阶段内至多每 [`ProgressThrottle::INTERVAL`] 放行一个，
/// 阶段变化、续导、收尾，以及模型任务做完了的那一个（`analyzing` 阶段 `completed` 到了总数，如模型测试的最后一个探针）总是放行。
/// 被丢掉的只是中间的计数，命令结束时前端拿到的结果是完整的。
#[derive(Debug, Default)]
pub(crate) struct ProgressThrottle {
    last: Mutex<Option<(Instant, &'static str)>>,
}

impl ProgressThrottle {
    /// 同一阶段内两次放行的最小间隔。
    pub(crate) const INTERVAL: Duration = Duration::from_millis(100);

    /// 这个事件要不要交给前端。
    pub(crate) fn pass(&self, event: &ProgressEvent) -> bool {
        self.pass_at(event, Instant::now())
    }

    fn pass_at(&self, event: &ProgressEvent, now: Instant) -> bool {
        let phase = phase_name(&event.phase);
        let always = matches!(
            event.phase,
            ProgressPhase::Resuming { .. } | ProgressPhase::Finishing
        ) || (matches!(event.phase, ProgressPhase::Analyzing { .. })
            && event.files_seen > 0
            && event.completed >= event.files_seen);
        let mut last = self
            .last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let pass = always
            || match *last {
                Some((at, previous)) => {
                    previous != phase || now.duration_since(at) >= Self::INTERVAL
                }
                None => true,
            };
        if pass {
            *last = Some((now, phase));
        }
        pass
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::time::{Duration, Instant};

    use clairmap_contracts::audit::Via;
    use clairmap_contracts::cli::ErrorCode;
    use clairmap_core::test_support::{LoopbackModel, ModelFixtureResponse};
    use clairmap_core::{Engine, PathOverrides, ProgressEvent, ProgressPhase};
    use serde_json::{Value, json};

    use clairmap_core::text::Zeroizing;

    use super::{
        Dialogs, Interrupts, ProgressThrottle, STREAM_BUFFER, StreamPump, execute, execute_call,
        execute_password_call, execute_streaming, execute_with_password, manifest,
        progress_payload, streams, valid_stream_id, valid_token,
    };
    use crate::pool::{Lane, Origin, ReadPool};
    use clairmap_core::commands::Effect;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// 脚本化的确认框：按给定的答案回答，记下问过的文本。
    struct Scripted {
        answer: bool,
        asked: RefCell<Vec<String>>,
    }

    impl Scripted {
        fn new(answer: bool) -> Self {
            Self {
                answer,
                asked: RefCell::new(Vec::new()),
            }
        }
    }

    impl Dialogs for Scripted {
        fn confirm(&self, text: &str) -> bool {
            self.asked.borrow_mut().push(text.to_string());
            self.answer
        }
    }

    /// 临时目录里的一套环境；每次调用新建一个入口为 `gui` 的引擎，与界面的用法相同。
    struct Env {
        dir: tempfile::TempDir,
    }

    impl Env {
        fn new() -> Self {
            Self {
                dir: tempfile::tempdir().expect("临时目录"),
            }
        }

        fn engine(&self) -> Engine {
            Engine::with_overrides(PathOverrides {
                key_dir: Some(self.dir.path().join("key")),
                data_dir: Some(self.dir.path().join("data")),
            })
            .with_via(Via::Gui)
            .without_clairmap_env()
        }

        fn run(&self, name: &str, params: Value, dialogs: &dyn Dialogs) -> super::Outcome {
            execute(&self.engine(), name, params, dialogs)
        }

        /// 建一个正式项目，返回它的 ID。
        fn create_project(&self) -> String {
            let outcome = self.run(
                "project.create",
                json!({ "company_name": "临澜示例科技有限公司", "short_name": "临澜科技" }),
                &Scripted::new(false),
            );
            assert!(outcome.ok, "{outcome:?}");
            let data = outcome.data.expect("项目详情");
            data.pointer("/project/id")
                .or_else(|| data.pointer("/id"))
                .and_then(Value::as_str)
                .expect("项目 ID")
                .to_string()
        }

        fn project_ids(&self) -> Vec<String> {
            let outcome = self.run("project.list", json!({}), &Scripted::new(false));
            assert!(outcome.ok, "{outcome:?}");
            outcome.data.expect("项目列表")["projects"]
                .as_array()
                .expect("projects")
                .iter()
                .map(|project| project["id"].as_str().expect("id").to_string())
                .collect()
        }
    }

    #[test]
    fn arc_007_gui_runs_registry_commands_and_audit_records_via_gui() {
        // REQ: PLT-001
        let env = Env::new();
        let dialogs = Scripted::new(false);
        let id = env.create_project();
        assert!(env.project_ids().contains(&id));
        // 非破坏性命令不弹确认框。
        assert!(dialogs.asked.borrow().is_empty());
        // 审计事件的入口是 gui（LOG-001）。
        let outcome = env.run(
            "log.query",
            json!({ "global": true, "action": ["project_create"] }),
            &dialogs,
        );
        assert!(outcome.ok, "{outcome:?}");
        let data = outcome.data.expect("日志");
        let events = data["events"].as_array().expect("events");
        assert!(
            events
                .iter()
                .any(|event| event["via"] == "gui" && event["target"].as_str().is_some()),
            "{events:?}"
        );
    }

    #[test]
    fn plt_005_gui_first_command_initializes_and_hands_over_the_key_notice() {
        let env = Env::new();
        let outcome = env.run("project.list", json!({}), &Scripted::new(false));
        assert!(outcome.ok, "{outcome:?}");
        // 新生成主密钥的一次性提示经界面交给用户，恰好一次。
        assert!(!outcome.notices.is_empty(), "首次运行应提示主密钥的位置");
        let again = env.run("project.list", json!({}), &Scripted::new(false));
        assert!(again.notices.is_empty(), "{:?}", again.notices);
    }

    #[test]
    fn arc_007_gui_refuses_unknown_and_adapter_only_commands_without_echo() {
        let env = Env::new();
        let dialogs = Scripted::new(true);
        for name in ["help", "no.such-command<script>"] {
            let outcome = env.run(name, json!({}), &dialogs);
            assert!(!outcome.ok);
            let error = outcome.error.expect("错误");
            assert_eq!(error.code, ErrorCode::Usage);
            assert!(!error.message.contains("script"), "{}", error.message);
        }
        assert!(dialogs.asked.borrow().is_empty());
    }

    #[test]
    fn sec_011_gui_destructive_command_is_confirmed_in_a_dialog_and_frontend_yes_is_ignored() {
        let env = Env::new();
        let id = env.create_project();
        // 页面自己带了 yes：不算数，照样弹确认框；用户不同意就什么都不做。
        let refuse = Scripted::new(false);
        let outcome = env.run(
            "project.delete",
            json!({ "project": id, "yes": true }),
            &refuse,
        );
        assert!(!outcome.ok);
        assert_eq!(outcome.error.expect("错误").code, ErrorCode::Denied);
        assert_eq!(refuse.asked.borrow().len(), 1, "应恰好问一次");
        assert!(
            !refuse.asked.borrow()[0].is_empty(),
            "确认框要说明将要销毁什么"
        );
        assert!(env.project_ids().contains(&id), "没有同意，项目应当还在");
        // 用户同意：执行的是确认时固定下来的对象。
        let accept = Scripted::new(true);
        let outcome = env.run("project.delete", json!({ "project": id }), &accept);
        assert!(outcome.ok, "{outcome:?}");
        assert_eq!(accept.asked.borrow().len(), 1);
        assert!(!env.project_ids().contains(&id));
    }

    // REQ: ING-017（界面传来的 `yes` 一律丢掉，确认改过去用的参数要真的到得了核心）
    #[test]
    fn ing_017_gui_changes_the_kept_categories_through_the_bridge() {
        let env = Env::new();
        let project = env.create_project();
        let file = env.dir.path().join("虚构资料.txt");
        std::fs::write(&file, "虚构资料").expect("写样本");
        let dialogs = Scripted::new(false);
        let ok = |name: &str, mut params: Value| {
            params["project"] = json!(project);
            let outcome = env.run(name, params, &dialogs);
            assert!(outcome.ok, "{name}: {outcome:?}");
            outcome.data.expect("结果")
        };
        let import = |category: &str| {
            ok(
                "import",
                json!({"paths": [file.to_str().expect("路径")], "category": category, "no_parse": true}),
            )
        };
        import("credentials");
        let again = import("business_data");
        assert_eq!(again["category"]["kept"], 1, "{again}");
        let params = json!({
            "batch": again["batch"]["batch_id"], "category": "business_data", "only_kept": "import",
        });
        let look = ok("doc.classify", params.clone());
        assert_eq!(
            (&look["category_changed"], look["preview"].is_array()),
            (&json!(0), true)
        );
        let mut apply = params;
        apply["apply"] = json!(true);
        let changed = ok("doc.classify", apply);
        assert_eq!(changed["category_changed"], 1, "{changed}");
        assert!(changed.get("preview").is_none());
        assert_eq!(
            ok("doc.list", json!({}))["documents"][0]["category"]["value"],
            "business_data"
        );
        assert!(dialogs.asked.borrow().is_empty());
    }

    #[test]
    fn sec_011_gui_destructive_command_on_a_missing_object_fails_without_asking() {
        let env = Env::new();
        let dialogs = Scripted::new(true);
        let outcome = env.run(
            "project.delete",
            json!({ "project": "no-such-project" }),
            &dialogs,
        );
        assert!(!outcome.ok);
        assert!(dialogs.asked.borrow().is_empty(), "对象不存在时不应询问");
    }

    #[test]
    fn sbx_004_gui_setting_l0_needs_the_human_to_confirm_in_a_dialog() {
        let env = Env::new();
        let params = json!({ "key": "sandbox.min_level", "value": "L0" });
        let refuse = Scripted::new(false);
        let outcome = env.run("config.set", params.clone(), &refuse);
        assert!(!outcome.ok);
        assert_eq!(outcome.error.expect("错误").code, ErrorCode::Denied);
        assert_eq!(refuse.asked.borrow().len(), 1);
        let level = |env: &Env| {
            let outcome = env.run(
                "config.get",
                json!({ "key": "sandbox.min_level" }),
                &Scripted::new(false),
            );
            outcome.data.expect("配置项")["value"].clone()
        };
        assert_ne!(level(&env), json!("L0"), "没有同意，配置不应改变");
        let accept = Scripted::new(true);
        let outcome = env.run("config.set", params, &accept);
        assert!(outcome.ok, "{outcome:?}");
        assert_eq!(accept.asked.borrow().len(), 1);
        assert_eq!(level(&env), json!("L0"));
    }

    #[test]
    fn sec_007_gui_asks_only_when_turning_database_memory_protection_off() {
        let env = Env::new();
        const KEY: &str = "performance.database_memory_protection";
        let entry = || {
            let outcome = env.run("config.get", json!({ "key": KEY }), &Scripted::new(false));
            outcome.data.expect("配置项")
        };
        let changes = || {
            let outcome = env.run(
                "log.query",
                json!({ "global": true, "action": ["config_change"] }),
                &Scripted::new(false),
            );
            outcome.data.expect("日志")["events"]
                .as_array()
                .expect("events")
                .clone()
        };
        assert_eq!(entry()["value"], json!(false), "没设过是关");

        // 打开不问。
        let silent = Scripted::new(false);
        let outcome = env.run(
            "config.set",
            json!({ "key": KEY, "value": "true" }),
            &silent,
        );
        assert!(outcome.ok, "{outcome:?}");
        assert!(silent.asked.borrow().is_empty(), "打开不弹确认框");
        assert_eq!(entry()["value"], json!(true));
        let file = env.dir.path().join("data").join("config.toml");
        let saved = std::fs::read(&file).expect("配置文件");
        assert_eq!(changes().len(), 1);

        // 关回去要问；前端带来的 yes 不算数；点了取消什么都没变。
        for (command, params) in [
            (
                "config.set",
                json!({ "key": KEY, "value": "false", "yes": true }),
            ),
            ("config.unset", json!({ "key": KEY, "yes": true })),
        ] {
            let refuse = Scripted::new(false);
            let outcome = env.run(command, params, &refuse);
            assert!(!outcome.ok, "{command}");
            assert_eq!(outcome.error.expect("错误").code, ErrorCode::Denied);
            assert_eq!(refuse.asked.borrow().len(), 1, "{command}");
            assert!(
                refuse.asked.borrow()[0].contains("恢复出密钥，就能打开整个数据库"),
                "确认框里是核心给的文字"
            );
            assert_eq!(entry()["value"], json!(true), "{command}");
            assert_eq!(std::fs::read(&file).expect("配置文件"), saved);
            assert_eq!(changes().len(), 1, "取消不记配置变更");
        }

        let accept = Scripted::new(true);
        let outcome = env.run(
            "config.set",
            json!({ "key": KEY, "value": "false" }),
            &accept,
        );
        assert!(outcome.ok, "{outcome:?}");
        assert_eq!(accept.asked.borrow().len(), 1);
        assert_eq!(entry()["value"], json!(false));
        let events = changes();
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|event| event["via"] == "gui"));
    }

    #[test]
    fn sec_012_gui_mask_mode_switch_is_an_audited_config_change() {
        let env = Env::new();
        let dialogs = Scripted::new(false);
        let outcome = env.run(
            "config.set",
            json!({ "key": "display.mask_secrets", "value": "true" }),
            &dialogs,
        );
        assert!(outcome.ok, "{outcome:?}");
        assert!(dialogs.asked.borrow().is_empty(), "切换遮挡模式不需要确认");
        let outcome = env.run(
            "log.query",
            json!({ "global": true, "action": ["mask_mode_change"] }),
            &dialogs,
        );
        let data = outcome.data.expect("日志");
        let events = data["events"].as_array().expect("events");
        assert!(
            events.iter().any(|event| event["via"] == "gui"),
            "{events:?}"
        );
    }

    #[test]
    fn log_004_gui_usage_errors_do_not_echo_parameter_values() {
        let env = Env::new();
        let marker = "MARKER-7f3a-正文不应出现";
        let outcome = env.run(
            "note.add",
            json!({ "text": marker, "no_such_field": marker, "on_duplicate": marker }),
            &Scripted::new(false),
        );
        assert!(!outcome.ok);
        let error = outcome.error.expect("错误");
        let shown = format!("{} {}", error.message, error.hint.unwrap_or_default());
        assert!(!shown.contains("MARKER"), "{shown}");
        assert!(
            outcome
                .notices
                .iter()
                .all(|notice| !notice.contains("MARKER"))
        );
    }

    #[test]
    fn llm_001_gui_removing_a_model_config_asks_in_rust_and_cancel_keeps_it() {
        let env = Env::new();
        let added = env.run(
            "llm.config-add",
            json!({ "name": "local-a", "protocol": "openai", "base_url": "http://127.0.0.1:9/v1", "model": "m" }),
            &Scripted::new(false),
        );
        assert!(added.ok, "{added:?}");
        // 前端传来的 yes 不算数：没有人在确认框里同意，就不删
        let refused = Scripted::new(false);
        let outcome = env.run(
            "llm.config-remove",
            json!({ "name": "local-a", "yes": true }),
            &refused,
        );
        assert!(!outcome.ok);
        assert_eq!(refused.asked.borrow().len(), 1, "确认框应弹出一次");
        assert!(
            refused.asked.borrow()[0].contains("local-a"),
            "{:?}",
            refused.asked.borrow()
        );
        let list = env.run("llm.config-list", json!({}), &Scripted::new(false));
        assert_eq!(
            list.data.expect("列表")["configs"].as_array().map(Vec::len),
            Some(1)
        );
        let agreed = Scripted::new(true);
        let outcome = env.run("llm.config-remove", json!({ "name": "local-a" }), &agreed);
        assert!(outcome.ok, "{outcome:?}");
        let list = env.run("llm.config-list", json!({}), &Scripted::new(false));
        assert_eq!(
            list.data.expect("列表")["configs"].as_array().map(Vec::len),
            Some(0)
        );
    }

    #[test]
    fn grf_005_gui_graph_advice_arrives_with_its_code_and_is_not_repeated_as_text() {
        let env = Env::new();
        env.create_project();
        let note = env.run(
            "note.add",
            json!({ "text": "值班联系人 13800000000" }),
            &Scripted::new(false),
        );
        assert!(note.ok, "{note:?}");
        let outcome = env.run("extract.run", json!({ "all": true }), &Scripted::new(false));
        assert!(outcome.ok, "{outcome:?}");
        assert!(
            outcome
                .advice
                .iter()
                .any(|advice| advice.code.starts_with("graph.")),
            "{:?} {:?}",
            outcome.advice,
            outcome.notices
        );
        assert!(
            outcome
                .notices
                .iter()
                .all(|notice| !notice.contains("图谱投影")),
            "{:?}",
            outcome.notices
        );
    }

    // REQ: GRF-005
    #[test]
    fn grf_005_gui_pending_projection_arrives_without_data_and_is_not_an_error() {
        use clairmap_contracts::cli::CommandAdvice;
        use clairmap_contracts::entity::{ProjectionReason, ProjectionState, ProjectionStatus};
        use clairmap_core::commands;
        let spec = commands::find("entity.show").expect("已登记");
        let projection = ProjectionStatus {
            state: ProjectionState::Pending,
            reason: Some(ProjectionReason::Queued),
            pending: Some(3),
            failed: None,
        };
        let reply = commands::CommandReply {
            data: Value::Null,
            error: None,
            projection: Some(projection),
        };
        let advice = vec![CommandAdvice::new(
            "graph.republish_stale",
            "图谱投影待更新",
        )];
        let outcome = super::replied(spec, reply, Vec::new(), advice);
        assert!(outcome.ok && outcome.error.is_none());
        assert!(outcome.data.is_none(), "尚待确认时没有数据");
        assert_eq!(outcome.projection, Some(projection));
        assert_eq!(outcome.advice[0].code, "graph.republish_stale");
        let json = serde_json::to_value(&outcome).expect("序列化");
        assert_eq!(json["projection"]["state"], "pending");
        assert!(json.get("data").is_none());
    }

    fn started(seq: u64) -> clairmap_contracts::qa_cmd::QaStreamEvent {
        clairmap_contracts::qa_cmd::QaStreamEvent::Started {
            project_id: "p".to_string(),
            conversation_id: "c".to_string(),
            turn_id: "t".to_string(),
            seq,
        }
    }

    // REQ: LLM-007
    #[test]
    fn llm_007_gui_only_the_qa_stream_command_accepts_a_channel() {
        let streaming: Vec<&str> = clairmap_core::commands::registry()
            .iter()
            .filter(|spec| streams(spec))
            .map(|spec| spec.name)
            .collect();
        assert_eq!(streaming, ["qa.ask"]);
        // 别的命令带了通道：固定文案拒绝，不执行，回调不会被调用。
        let env = Env::new();
        let mut events = 0;
        let outcome = execute_streaming(
            &env.engine(),
            "version",
            json!({}),
            &Scripted::new(false),
            &mut |_| events += 1,
        );
        assert!(!outcome.ok);
        let error = outcome.error.expect("错误");
        assert_eq!(error.code, ErrorCode::Usage);
        assert_eq!(error.message, "这条命令没有输出流。");
        assert_eq!(events, 0);
        assert!(outcome.data.is_none());
    }

    fn qa_request(env: &Env, model: &LoopbackModel) -> Value {
        let dialogs = Scripted::new(false);
        let project = env.create_project();
        let base_url = model.base_url();
        let added = env.run(
            "llm.config-add",
            json!({"name":"fixture","protocol":"openai","base_url":base_url,"model":"m"}),
            &dialogs,
        );
        assert!(added.ok);
        let configs = env.run("llm.config-list", json!({}), &dialogs);
        let config_id = configs.data.expect("模型列表")["configs"][0]["config_id"].clone();
        assert!(config_id.is_string());
        let conversation = env.run("qa.create", json!({"project":project}), &dialogs);
        let conversation = conversation.data.expect("对话")["conversation_id"].clone();
        assert!(conversation.is_string());
        json!({
            "project":project,"conversation_id":conversation,"question":"夹具问题",
            "expected_model":{"config_id":config_id,"base_url":base_url,"use_default":true}
        })
    }

    #[test]
    fn llm_007_gui_refuses_qa_through_the_ordinary_bridge_even_with_the_right_target() {
        let env = Env::new();
        let model = LoopbackModel::start(|_, _| ModelFixtureResponse::Raw(Vec::new()));
        let args = qa_request(&env, &model);
        let outcome = env.run("qa.ask", args, &Scripted::new(false));
        assert_eq!(
            outcome.error.expect("应拒绝无输出流的调用").code,
            ErrorCode::Usage
        );
        assert_eq!(model.seen().len(), 0);
    }

    #[test]
    fn llm_002_gui_dynamic_stream_without_displayed_target_sends_nothing() {
        let env = Env::new();
        let model = LoopbackModel::start(|_, _| ModelFixtureResponse::Raw(Vec::new()));
        let mut args = qa_request(&env, &model);
        args.as_object_mut().unwrap().remove("expected_model");
        let name = ["qa", "ask"].join(".");
        let mut events = 0;
        let outcome = execute_streaming(
            &env.engine(),
            &name,
            args,
            &Scripted::new(false),
            &mut |_| events += 1,
        );
        let error = outcome.error.expect("应拒绝没有显示目标的调用");
        assert_eq!(error.code, ErrorCode::Conflict);
        assert_eq!(
            error.advice.expect("目标变化提示").code,
            "qa.model_target_changed"
        );
        assert_eq!(events, 0);
        assert_eq!(model.seen().len(), 0);
    }

    // REQ: LLM-007
    #[test]
    fn llm_007_gui_stream_pump_never_blocks_drops_oversized_events_and_keeps_order() {
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let delivered = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let sink = delivered.clone();
        let mut pump = StreamPump::start(move |event| {
            // 页面卡住：第一条事件之后一直不收，直到测试放行。
            if sink.lock().expect("锁").is_empty() {
                let _ = wait.recv();
            }
            sink.lock().expect("锁").push(event);
        });
        let started_at = std::time::Instant::now();
        for seq in 1..=500 {
            pump.push(&started(seq));
        }
        // 队列满了只丢，不等：500 条在很短时间内交完。
        assert!(started_at.elapsed() < Duration::from_secs(2));
        assert!(
            pump.dropped() >= 500 - STREAM_BUFFER as u64 - 1,
            "{}",
            pump.dropped()
        );
        // 超过 4 KiB 的一条直接丢掉。
        let before = pump.dropped();
        pump.push(&clairmap_contracts::qa_cmd::QaStreamEvent::Segment {
            project_id: "p".to_string(),
            conversation_id: "c".to_string(),
            turn_id: "t".to_string(),
            seq: 501,
            segment: clairmap_contracts::qa_cmd::QaSegment {
                text: "字".repeat(2000),
                citation_ids: vec![clairmap_contracts::qa_cmd::QaCitationId("x".to_string())],
            },
        });
        assert_eq!(pump.dropped(), before + 1);
        release.send(()).expect("放行");
        pump.finish();
        let delivered = delivered.lock().expect("锁");
        let seqs: Vec<u64> = delivered
            .iter()
            .map(|event| event["seq"].as_u64().expect("seq"))
            .collect();
        assert!(!seqs.is_empty());
        assert!(seqs.windows(2).all(|pair| pair[0] < pair[1]), "{seqs:?}");
        assert!(delivered.iter().all(|event| event["type"] == "started"));
    }

    #[test]
    fn plt_019_gui_foreground_writes_make_the_background_yield() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let background = Arc::new(super::Background::default());
        // 一次后台调用：看到让行标志后，像核心那样在“批边界”收尾
        let flag = Arc::new(AtomicBool::new(false));
        let worker = {
            let background = background.clone();
            let flag = flag.clone();
            std::thread::spawn(move || {
                let _call = background.begin(flag.clone());
                while !flag.load(Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            })
        };
        std::thread::sleep(std::time::Duration::from_millis(30));
        let started = std::time::Instant::now();
        {
            let _front = background.foreground(std::time::Duration::from_secs(5));
            assert!(flag.load(Ordering::SeqCst), "前台开始时置起后台的标志");
            assert!(
                started.elapsed() < std::time::Duration::from_secs(2),
                "后台退出后前台立即开始"
            );
            // 前台进行期间新登记的后台调用一开始就让行
            let late = Arc::new(AtomicBool::new(false));
            drop(background.begin(late.clone()));
            assert!(late.load(Ordering::SeqCst));
        }
        worker.join().expect("worker");
        // 前台结束后再登记的不带让行
        let after = Arc::new(AtomicBool::new(false));
        drop(background.begin(after.clone()));
        assert!(!after.load(Ordering::SeqCst));
    }

    #[test]
    fn plt_019_gui_foreground_waits_at_most_the_limit_and_close_reports_leftovers() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;
        let background = super::Background::default();
        // 后台调用不收尾（核心卡住）：前台至多等上限，照常执行
        let stuck = background.begin(Arc::new(AtomicBool::new(false)));
        let started = std::time::Instant::now();
        drop(background.foreground(std::time::Duration::from_millis(200)));
        let waited = started.elapsed();
        assert!(
            waited >= std::time::Duration::from_millis(200)
                && waited < std::time::Duration::from_secs(2),
            "{waited:?}"
        );
        assert!(!background.stop_all(std::time::Duration::from_millis(50)));
        drop(stuck);
        assert!(background.stop_all(std::time::Duration::from_millis(50)));
    }

    #[test]
    fn plt_019_gui_background_yield_is_reported_as_yielded_not_interrupted() {
        // BUG-11：前台写命令让后台让行时，核心要报“让行”（等前台做完再接着推进），不能报“中断”（前端会马上重发）。
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;
        let env = Env::new();
        let id = env.create_project();
        let flag = Arc::new(AtomicBool::new(true));
        let engine = super::with_background_yield(env.engine(), flag);
        let outcome = execute(
            &engine,
            super::BACKGROUND_COMMAND,
            json!({ "project": id, "budget_secs": 30 }),
            &Scripted::new(false),
        );
        assert!(outcome.ok, "{outcome:?}");
        let data = outcome.data.expect("pipeline.run 的结果");
        assert_eq!(data["yielded"], json!(true), "{data}");
        // 为假时结果里不带这个字段
        assert_ne!(data["interrupted"], json!(true), "{data}");
    }

    #[test]
    fn plt_019_gui_only_writes_other_than_the_background_run_need_the_foreground() {
        assert!(!super::needs_foreground(super::BACKGROUND_COMMAND));
        assert!(!super::needs_foreground("doc.list"));
        assert!(super::needs_foreground("note.add"));
        assert!(!super::needs_foreground("没有这条命令"));
    }

    #[test]
    fn plt_015_gui_webview_folder_follows_the_product_data_dir() {
        use clairmap_contracts::system::PathSource;
        use clairmap_core::paths::ResolvedDir;
        let at = |path: &str, source: PathSource| clairmap_core::Locations {
            key_dir: ResolvedDir {
                path: std::path::PathBuf::from("k"),
                source,
            },
            data_dir: ResolvedDir {
                path: std::path::PathBuf::from(path),
                source,
            },
        };
        // 默认数据目录用固定的名字，取不到位置时也一样；不能和以前的版本同名（那时没有这组启动参数）。
        let base = super::webview_subdir(None);
        assert_eq!(
            super::webview_subdir(Some(&at("d1", PathSource::Default))),
            base
        );
        assert!(base.starts_with("webview-offline-"), "{base}");
        // 启动参数一变，目录名就跟着变：参数不同的新旧两版不能同时用一个目录。
        let changed = format!("{} --more", crate::security::BROWSER_ARGS);
        for locations in [None, Some(&at("D:/cases/a", PathSource::Argument))] {
            assert_ne!(
                super::webview_subdir_for(&changed, locations),
                super::webview_subdir(locations)
            );
        }
        // 指到别的数据目录：每个目录各自一份，同一目录每次相同，目录名里没有路径。
        let one = super::webview_subdir(Some(&at("D:/cases/a", PathSource::Environment)));
        let same = super::webview_subdir(Some(&at("D:/cases/a", PathSource::Argument)));
        let other = super::webview_subdir(Some(&at("D:/cases/b", PathSource::Environment)));
        assert_eq!(one, same);
        assert_ne!(one, other);
        assert!(
            one.starts_with(&format!("{base}-")) && one.len() == base.len() + 13,
            "{one}"
        );
        assert!(!one.contains("cases"));
    }

    #[test]
    fn llm_007_gui_stream_id_is_checked_as_a_plain_value() {
        assert!(valid_stream_id("__CHANNEL__:42"));
        assert!(valid_stream_id("__CHANNEL__:4294967295"));
        for bad in [
            "",
            "__CHANNEL__:",
            "__CHANNEL__:-1",
            "__CHANNEL__:12345678901",
            "__CHANNEL__:1a",
            "CHANNEL:1",
            " __CHANNEL__:1",
        ] {
            assert!(!valid_stream_id(bad), "{bad}");
        }
    }

    #[test]
    fn llm_007_gui_closing_the_window_cancels_every_running_call() {
        let interrupts = Interrupts::default();
        let first = interrupts.register("tok-aaaaaaaa").expect("登记");
        let second = interrupts.register("tok-bbbbbbbb").expect("登记");
        interrupts.cancel_all();
        assert!(first.load(std::sync::atomic::Ordering::SeqCst));
        assert!(second.load(std::sync::atomic::Ordering::SeqCst));
    }

    fn event(phase: ProgressPhase, completed: u64) -> ProgressEvent {
        ProgressEvent {
            batch_id: "bat_0123".to_string(),
            phase,
            files_seen: 10,
            completed,
            bytes_done: 2048,
            stalled: 0,
        }
    }

    #[test]
    fn ing_004_gui_progress_payload_carries_phase_and_counts_only() {
        let payload = progress_payload("job-1", &event(ProgressPhase::Importing, 3));
        let value = serde_json::to_value(&payload).expect("序列化");
        assert_eq!(
            value,
            json!({
                "token": "job-1", "phase": "importing", "batch_id": "bat_0123",
                "files_seen": 10, "completed": 3, "bytes_done": 2048, "stalled": 0
            })
        );
        let resuming = progress_payload("job-1", &event(ProgressPhase::Resuming { done: 7 }, 0));
        assert_eq!((resuming.phase, resuming.resumed), ("resuming", Some(7)));
        let parsing = progress_payload(
            "job-1",
            &event(
                ProgressPhase::Parsing {
                    total: Some(10),
                    remaining_secs: 42,
                },
                4,
            ),
        );
        assert_eq!(
            (parsing.phase, parsing.remaining_secs),
            ("parsing", Some(42))
        );
        // 主线后来加的两个阶段（抽取、语义分析）同样只带阶段名与计数
        let extracting =
            progress_payload("job-1", &event(ProgressPhase::Extracting { total: 10 }, 5));
        assert_eq!(
            (
                extracting.phase,
                extracting.completed,
                extracting.remaining_secs
            ),
            ("extracting", 5, None)
        );
        let analyzing = progress_payload(
            "job-1",
            &event(
                ProgressPhase::Analyzing {
                    total: 10,
                    remaining_secs: 9,
                },
                6,
            ),
        );
        assert_eq!(
            (analyzing.phase, analyzing.remaining_secs),
            ("analyzing", Some(9))
        );
    }

    #[test]
    fn ing_004_gui_progress_tokens_are_plain_identifiers() {
        assert!(valid_token("job-1_a"));
        for bad in ["", "a b", "<x>", "路径", &"a".repeat(65)] {
            assert!(!valid_token(bad), "{bad}");
        }
    }

    #[test]
    fn ing_004_gui_progress_is_throttled_within_a_phase_but_phase_changes_pass() {
        let throttle = ProgressThrottle::default();
        let start = Instant::now();
        assert!(throttle.pass_at(&event(ProgressPhase::Scanning, 0), start));
        // 同一阶段、间隔不到：丢掉。
        let soon = start + Duration::from_millis(10);
        assert!(!throttle.pass_at(&event(ProgressPhase::Scanning, 0), soon));
        // 阶段变了：放行。
        assert!(throttle.pass_at(&event(ProgressPhase::Importing, 1), soon));
        assert!(!throttle.pass_at(&event(ProgressPhase::Importing, 2), soon));
        // 间隔够了：放行。
        let later = soon + ProgressThrottle::INTERVAL;
        assert!(throttle.pass_at(&event(ProgressPhase::Importing, 3), later));
        // 收尾与续导总是放行。
        assert!(throttle.pass_at(&event(ProgressPhase::Finishing, 4), later));
        assert!(throttle.pass_at(&event(ProgressPhase::Finishing, 4), later));
        assert!(throttle.pass_at(&event(ProgressPhase::Resuming { done: 1 }, 0), later));
    }

    #[test]
    fn llm_003_gui_last_analyzing_event_always_passes_the_throttle() {
        let throttle = ProgressThrottle::default();
        let start = Instant::now();
        let analyzing = |completed| ProgressEvent {
            batch_id: String::new(),
            phase: ProgressPhase::Analyzing {
                total: 10,
                remaining_secs: 0,
            },
            files_seen: 10,
            completed,
            bytes_done: 0,
            stalled: 0,
        };
        assert!(throttle.pass_at(&analyzing(1), start));
        assert!(!throttle.pass_at(&analyzing(2), start));
        // 做完的那一个即使紧跟着也放行，进度条能走到头。
        assert!(throttle.pass_at(&analyzing(10), start));
        // 导入的计数追上已枚举数是常事，不因此放行。
        assert!(throttle.pass_at(&event(ProgressPhase::Importing, 1), start));
        assert!(!throttle.pass_at(&event(ProgressPhase::Importing, 10), start));
    }

    #[test]
    fn llm_003_gui_cancel_sets_the_interrupt_of_that_call_only() {
        let interrupts = Interrupts::default();
        let first = interrupts.register("t-1").expect("登记");
        let second = interrupts.register("t-2").expect("登记");
        assert!(interrupts.register("不合规").is_none());
        assert!(interrupts.cancel("t-1"));
        assert!(first.load(std::sync::atomic::Ordering::SeqCst));
        assert!(!second.load(std::sync::atomic::Ordering::SeqCst));
        interrupts.finish("t-2");
        assert!(!interrupts.cancel("t-2"));
        assert!(!interrupts.cancel("没有这个"));
    }

    #[test]
    fn arc_007_gui_manifest_lists_engine_commands_with_effect_scope_and_password_flag() {
        let entries = manifest();
        let names: Vec<&str> = entries.iter().map(|entry| entry.name).collect();
        for name in [
            "doc.list",
            "project.stats",
            "password.add",
            "import",
            "log.query",
        ] {
            assert!(names.contains(&name), "{name}");
        }
        // 只存在于命令行的不列：清单里的每一条都能经通用入口执行。
        for entry in &entries {
            let spec = clairmap_core::commands::find(entry.name).expect("在注册表里");
            assert!(spec.is_engine(), "{}", entry.name);
            assert!(["read_only", "write", "destructive"].contains(&entry.effect));
            assert!(["global", "project"].contains(&entry.scope));
        }
        let delete = entries
            .iter()
            .find(|entry| entry.name == "project.delete")
            .expect("project.delete");
        assert_eq!(delete.effect, "destructive");
        let mut with_password: Vec<&str> = entries
            .iter()
            .filter(|entry| entry.password_input)
            .map(|entry| entry.name)
            .collect();
        with_password.sort_unstable();
        // 只有登记了口令通道的命令收口令：口令本的新增，以及模型配置的 API Key。
        assert_eq!(with_password, ["llm.config-add", "password.add"]);
        // 参数名与注册表一致：界面据此决定跨项目开关之类的参数级能力出不出现。
        let search = entries
            .iter()
            .find(|entry| entry.name == "search.text")
            .expect("search.text");
        assert!(search.args.contains(&"query"));
        assert!(search.args.contains(&"limit"));
    }

    #[test]
    fn prs_006_gui_password_goes_to_the_core_through_rust_and_only_to_flagged_commands() {
        let env = Env::new();
        let secret = "界面里输入的口令";
        let outcome = execute_with_password(
            &env.engine(),
            "password.add",
            json!({}),
            Zeroizing::new(secret.to_string()),
            &Scripted::new(false),
        );
        assert!(outcome.ok, "{outcome:?}");
        let text = serde_json::to_string(&outcome).expect("序列化");
        assert!(!text.contains(secret), "结果里没有口令明文");
        let list = env.run("password.list", json!({}), &Scripted::new(false));
        assert_eq!(
            list.data.expect("口令清单")["entries"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );

        // 别的命令不接受口令，也不回显它。
        let refused = execute_with_password(
            &env.engine(),
            "project.list",
            json!({}),
            Zeroizing::new(secret.to_string()),
            &Scripted::new(true),
        );
        assert!(!refused.ok);
        assert_eq!(
            refused.error.as_ref().map(|error| error.code),
            Some(ErrorCode::Usage)
        );
        assert!(
            !serde_json::to_string(&refused)
                .expect("序列化")
                .contains(secret)
        );
        // 没有口令时 password.add 不会去别处找（界面没有终端可读）。
        let without = env.run("password.add", json!({}), &Scripted::new(false));
        assert!(!without.ok, "{without:?}");
    }

    // —— 只读调用的引擎池（BUG-14） ——

    /// 经界面的普通调用入口执行（只读的从池里借引擎）。
    fn call(env: &Env, pool: &ReadPool<Engine>, name: &str, params: Value) -> super::Outcome {
        execute_call(
            pool,
            false,
            Origin::User,
            None,
            || env.engine(),
            name,
            params,
            &Scripted::new(true),
        )
    }

    /// 经界面的普通调用入口执行，并数这次新建了几个引擎。
    fn counted(
        env: &Env,
        pool: &ReadPool<Engine>,
        name: &str,
        params: Value,
    ) -> (super::Outcome, usize) {
        let made = AtomicUsize::new(0);
        let outcome = execute_call(
            pool,
            false,
            Origin::User,
            None,
            || {
                made.fetch_add(1, Ordering::SeqCst);
                env.engine()
            },
            name,
            params,
            &Scripted::new(true),
        );
        (outcome, made.load(Ordering::SeqCst))
    }

    #[test]
    fn plt_001_concurrent_reads_share_one_engine_and_run_one_at_a_time() {
        // REQ: PLT-001
        // BUG-14：桌面后端并发 N 个只读调用不再各建一个引擎、一齐挤进核心（复现时 6 条同时发 3.03 秒，挨个发 1.6 秒）。
        // 同时发 6 条，只建出一个引擎：普通的只读调用一条接一条地借同一个引擎（确定性的断言，不比用时）。
        let env = Env::new();
        let _ = env.create_project();
        let pool = ReadPool::default();
        let made = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..6 {
                scope.spawn(|| {
                    let outcome = execute_call(
                        &pool,
                        false,
                        Origin::User,
                        None,
                        || {
                            made.fetch_add(1, Ordering::SeqCst);
                            env.engine()
                        },
                        "project.stats",
                        json!({}),
                        &Scripted::new(true),
                    );
                    assert!(outcome.ok, "{outcome:?}");
                });
            }
        });
        assert_eq!(
            made.load(Ordering::SeqCst),
            1,
            "6 条同时发的只读调用只建出一个引擎"
        );
        assert_eq!(pool.idle_count(), 1);
    }

    #[test]
    fn plt_001_pooled_engine_does_not_leak_notices_to_the_next_call() {
        // REQ: PLT-001
        // 独立评审建议 8：第一条走池的调用触发初始化，带回一次性提示；第二条借同一个引擎，不再带它。
        let env = Env::new();
        let pool = ReadPool::default();
        let (first, made) = counted(&env, &pool, "project.list", json!({}));
        assert!(first.ok, "{first:?}");
        assert_eq!(made, 1);
        assert!(
            !first.notices.is_empty() || !first.advice.is_empty(),
            "第一条调用做了初始化，带回提示：{first:?}"
        );
        let (second, made) = counted(&env, &pool, "project.list", json!({}));
        assert!(second.ok, "{second:?}");
        assert_eq!(made, 0, "第二条借的是池里同一个引擎");
        assert!(
            second.notices.is_empty() && second.advice.is_empty(),
            "上一条的提示不串到这一条：{second:?}"
        );
    }

    #[test]
    fn sec_006_reveal_and_all_projects_calls_skip_the_pool_and_invalidate_it() {
        // REQ: SEC-006
        // 独立评审阻断 2：核心按参数把带 reveal 的 mention.list、mention.show、password.list、rule.test，
        // 带 all_projects 的 search.* 改成写；它们不进池，前后整池作废（成败都一样）。
        let env = Env::new();
        let id = env.create_project();
        let pool = ReadPool::default();
        let cases = [
            (
                "mention.list",
                json!({ "project": id, "doc": "doc_00000000000000000000000000000000", "reveal": true }),
            ),
            (
                "mention.show",
                json!({ "project": id, "id": "m", "reveal": true }),
            ),
            ("password.list", json!({ "project": id, "reveal": true })),
            (
                "search.text",
                json!({ "query": "临澜", "all_projects": true }),
            ),
        ];
        for (name, params) in cases {
            assert!(super::writes(name, &params), "{name} 带参数时算写");
            let (_, made) = counted(&env, &pool, "project.list", json!({}));
            assert!(made <= 1);
            assert_eq!(pool.idle_count(), 1, "先有一个引擎在池里");
            let (_, made) = counted(&env, &pool, name, params);
            assert_eq!(made, 1, "{name} 带参数时新建引擎，不借池里的");
            assert_eq!(pool.idle_count(), 0, "{name} 带参数时前后整池作废");
        }
        // 不带这些参数（或为 false）时照常走池
        for (name, params) in [
            ("password.list", json!({ "project": id })),
            ("password.list", json!({ "project": id, "reveal": false })),
            (
                "search.text",
                json!({ "query": "临澜", "all_projects": false }),
            ),
        ] {
            assert!(!super::writes(name, &params), "{name} {params} 不写");
            let _ = counted(&env, &pool, name, params);
            assert_eq!(pool.idle_count(), 1, "{name} 不带参数时走池");
        }
    }

    #[test]
    fn sec_006_conditional_writes_match_the_core() {
        // REQ: SEC-006
        // 核心注册表里每一个“只读、但按参数会写”的命令，桥接层都认得它的条件，并且那个参数确实是这条命令的参数；
        // 核心以后加了新的条件写，这里会失败，提醒同步 `writes`。
        let mut seen = Vec::new();
        for spec in clairmap_core::commands::registry() {
            if !matches!(spec.effect, Effect::ReadOnly) || spec.conditional_audit().is_empty() {
                continue;
            }
            for actions in spec.conditional_audit() {
                let flag = super::condition_flag(actions)
                    .unwrap_or_else(|| panic!("{} 有认不出的条件写 {actions:?}", spec.name));
                assert!(
                    spec.args.iter().any(|arg| arg.name == flag),
                    "{} 的条件参数 {flag} 不在它的参数里",
                    spec.name
                );
                seen.push((spec.name, flag));
            }
        }
        for expected in [
            ("mention.list", "reveal"),
            ("mention.show", "reveal"),
            ("password.list", "reveal"),
            ("rule.test", "reveal"),
            ("search.text", "all_projects"),
            ("search.filter", "all_projects"),
        ] {
            assert!(seen.contains(&expected), "{expected:?} 应是条件写");
        }
    }

    #[test]
    fn sec_006_call_origin_background_polls_and_pipeline_run() {
        // REQ: SEC-006
        // 谁算后台：带 background 的算后台；后台推进 pipeline run 不带标志也算后台；其余都算用户发起。
        assert_eq!(
            super::call_origin("pipeline.run", false),
            Origin::Background
        );
        assert_eq!(super::call_origin("pipeline.run", true), Origin::Background);
        assert_eq!(
            super::call_origin("pipeline.status", true),
            Origin::Background
        );
        assert_eq!(super::call_origin("llm.queue", true), Origin::Background);
        assert_eq!(super::call_origin("pipeline.status", false), Origin::User);
        assert_eq!(super::call_origin("doc.show", false), Origin::User);
        assert_eq!(super::call_origin("import", false), Origin::User);
    }

    #[test]
    fn sec_006_unpooled_writes_invalidate_and_reads_do_not() {
        // REQ: SEC-006
        // 带进度标记或输出流的调用不进池；其中会写的（导入、解析等）前后整池作废，只读的不作废。
        let env = Env::new();
        let pool = ReadPool::default();
        let _ = counted(&env, &pool, "project.list", json!({}));
        assert_eq!(pool.idle_count(), 1);
        let ran = super::around_unpooled(&pool, Origin::User, "project.list", &json!({}), || true);
        assert!(ran);
        assert_eq!(pool.idle_count(), 1, "只读的不作废");
        let ran = super::around_unpooled(
            &pool,
            Origin::User,
            "import",
            &json!({ "paths": [] }),
            || {
                // 执行期间就已经作废
                pool.idle_count() == 0
            },
        );
        assert!(ran, "写命令开始前作废");
        assert_eq!(pool.idle_count(), 0, "写命令结束后作废");
        // 后台推进（pipeline run）照甲：判断不出这一轮动没动全局状态，任何写都作废（验收 12-17）
        let _ = counted(&env, &pool, "project.list", json!({}));
        assert_eq!(pool.idle_count(), 1);
        super::around_unpooled(
            &pool,
            Origin::Background,
            "pipeline.run",
            &json!({ "budget_secs": 1 }),
            || (),
        );
        assert_eq!(pool.idle_count(), 0, "后台推进前后作废");
    }

    #[test]
    fn plt_001_read_calls_reuse_a_pooled_engine() {
        // REQ: PLT-001
        let env = Env::new();
        let pool = ReadPool::default();
        for _ in 0..3 {
            assert!(call(&env, &pool, "project.list", json!({})).ok);
        }
        assert_eq!(pool.idle_count(), 1, "依次的只读调用共用一个引擎");
    }

    #[test]
    fn plt_001_background_push_marks_the_pool_busy_only_while_it_runs() {
        // REQ: PLT-001
        // BUG-29：后台推进（pipeline run）跑的期间池处于“推进中”，普通读取多开位子；别的写命令不算推进。
        let pool = ReadPool::<Engine>::default();
        let during = super::around_unpooled(
            &pool,
            Origin::Background,
            "pipeline.run",
            &json!({}),
            || pool.pushing_now(),
        );
        assert_eq!(during, 1);
        assert_eq!(pool.pushing_now(), 0, "推进结束就退出");
        let other = super::around_unpooled(&pool, Origin::User, "import", &json!({}), || {
            pool.pushing_now()
        });
        assert_eq!(other, 0);
        let read = super::around_unpooled(
            &pool,
            Origin::Background,
            "pipeline.status",
            &json!({}),
            || pool.pushing_now(),
        );
        assert_eq!(read, 0);
    }

    #[test]
    fn plt_001_dropped_reads_do_not_run_and_bad_tags_are_ignored() {
        // REQ: PLT-001
        // BUG-29：摘掉的读取返回“已离开页面”，不执行；不合规的标签摘不到排着的读取。
        let outcome = super::dropped_outcome();
        assert!(!outcome.ok);
        let env = Env::new();
        let _ = env.create_project();
        let pool = ReadPool::<Engine>::default();
        let running = pool.lease(false, Origin::User, || env.engine());
        std::thread::scope(|scope| {
            // 一条带不合规标签的读取真的排着（直接进池，绕过 execute_call 对标签的过滤）
            let queued = scope.spawn(|| {
                pool.lease_in(Lane::Normal, Origin::User, Some("../坏标签"), || {
                    env.engine()
                })
                .is_ok()
            });
            let start = std::time::Instant::now();
            while pool.waiting() < 1 {
                assert!(
                    start.elapsed() < std::time::Duration::from_secs(10),
                    "等太久"
                );
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            assert_eq!(
                super::cancel_queued(&pool, "../坏标签"),
                0,
                "不合规的标签摘不到"
            );
            assert_eq!(pool.waiting(), 1, "还排着");
            drop(running);
            assert!(queued.join().expect("线程"), "照常借到");
        });
        assert_eq!(super::cancel_queued(&pool, "page-1"), 0, "没有排着的");
    }

    #[test]
    fn sec_006_write_calls_invalidate_the_pool() {
        // REQ: SEC-006
        // 写命令（含切项目）照旧每次新建引擎，之后池里没有按旧状态载入的引擎。
        let env = Env::new();
        let pool = ReadPool::default();
        assert!(call(&env, &pool, "project.list", json!({})).ok);
        assert_eq!(pool.idle_count(), 1);
        let created = call(
            &env,
            &pool,
            "project.create",
            json!({ "company_name": "临澜示例科技有限公司", "short_name": "临澜科技" }),
        );
        assert!(created.ok, "{created:?}");
        assert_eq!(pool.idle_count(), 0, "写命令之后池空");

        let id = env.project_ids().into_iter().last().expect("项目");
        assert!(call(&env, &pool, "project.list", json!({})).ok);
        let used = call(&env, &pool, "project.use", json!({ "project": id }));
        assert!(used.ok, "{used:?}");
        assert_eq!(pool.idle_count(), 0, "切项目之后池空");
    }

    #[test]
    fn sec_006_key_import_and_password_calls_invalidate_the_pool() {
        // REQ: SEC-006
        let env = Env::new();
        let pool = ReadPool::default();
        // 换密钥、恢复密钥：不管成败（这里文件不存在），之后池里都没有引擎。
        assert!(call(&env, &pool, "project.list", json!({})).ok);
        let missing = env.dir.path().join("没有这个文件.key");
        let _ = call(
            &env,
            &pool,
            "key.import",
            json!({ "file": missing.to_string_lossy() }),
        );
        assert_eq!(pool.idle_count(), 0, "换密钥之后池空");
        // 带口令的命令
        assert!(call(&env, &pool, "project.list", json!({})).ok);
        let added = execute_password_call(
            &pool,
            || env.engine(),
            "password.add",
            json!({}),
            Zeroizing::new("界面里输入的口令".to_string()),
            &Scripted::new(false),
        );
        assert!(added.ok, "{added:?}");
        assert_eq!(pool.idle_count(), 0, "带口令的命令之后池空");
    }

    #[test]
    fn sec_006_project_delete_invalidates_and_next_read_is_unaffected() {
        // REQ: SEC-006
        // 删项目之后池空；在池里引擎上失败的一条（项目已删），不影响下一条（会话、项目锁、权限检查每条命令自己做）。
        let env = Env::new();
        let pool = ReadPool::default();
        let id = env.create_project();
        let created = env.run(
            "project.create",
            json!({ "company_name": "临澜示例科技有限公司", "short_name": "临澜科技", "project_name": "第二期" }),
            &Scripted::new(false),
        );
        assert!(created.ok, "{created:?}");
        let other = env
            .project_ids()
            .into_iter()
            .find(|project| *project != id)
            .expect("第二个项目");
        assert!(call(&env, &pool, "project.show", json!({ "project": id })).ok);
        let deleted = call(&env, &pool, "project.delete", json!({ "project": id }));
        assert!(deleted.ok, "{deleted:?}");
        assert_eq!(pool.idle_count(), 0, "删项目之后池空");

        let gone = call(&env, &pool, "project.stats", json!({ "project": id }));
        assert!(!gone.ok, "已删的项目读不到：{gone:?}");
        assert_eq!(pool.idle_count(), 1, "失败的只读调用把引擎还回池里");
        let next = call(&env, &pool, "project.stats", json!({ "project": other }));
        assert!(next.ok, "{next:?}");
        assert_eq!(pool.idle_count(), 1, "下一条借到的是同一个引擎");
    }
}
