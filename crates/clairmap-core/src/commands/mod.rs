//! 命令注册表（ARC-007，见 docs/specs/command-api.md 第 1 节）。
//!
//! 每个命令只在这里定义一次：规范名（`名词.动词`）、参数类型与输出类型（`clairmap-contracts` 中登记过 Schema 的类型）、
//! 副作用、作用域、参数的命令行形态与示例。CLI 据此生成子命令树与帮助，MCP、GUI、本地 API 据此派生工具名、
//! 路径与输入输出 Schema；适配层不得单独增加命令或参数。
//!
//! 命令的执行统一经 [`Engine::run_command`]：参数以 JSON 传入，按注册的参数类型反序列化，
//! 结果以 JSON 返回，形态与 `--json` 信封中的 `data` 一致。

mod config;
mod dict;
mod entity;
#[cfg(test)]
pub(crate) use entity::with_test_read_budget;
mod classify;
mod extract;
mod finding;
mod graph;
mod ingest;
pub(crate) use ingest::mcp_upload;
pub(crate) use log::checkpoint_global_chain;
mod key;
mod lifecycle;
mod llm;
mod log;
mod mcp;
mod mention;
mod navigation;
mod note;
mod parse;
#[cfg(test)]
pub(crate) use parse::set_test_ocr;
mod password;
pub(crate) mod pipeline;
mod project;
mod prompts;
mod qa;
pub(crate) mod qa_tools;
mod registered;
mod relation;
mod reparse_changed;
mod rule;
mod runtime_log;
mod search;
mod split_confirmation;
#[cfg(test)]
pub(crate) use split_confirmation::expire_next_confirmation_for_test;
mod system;

#[cfg(test)]
pub(crate) use prompts::fake::ScriptedPrompts;
pub use prompts::{LongTreeDecision, LongTreePrompt, NonInteractivePrompts, ParsePrompts};

#[cfg(test)]
mod config_tests;
#[cfg(test)]
mod database_error_tests;
#[cfg(test)]
mod dict_tests;
#[cfg(test)]
mod extract_tests;
#[cfg(test)]
mod ingest_tests;
#[cfg(test)]
mod key_tests;
#[cfg(test)]
mod log_tests;
#[cfg(test)]
mod project_tests;
#[cfg(test)]
mod rule_tests;

#[cfg(test)]
pub(crate) use system::doctor_reply;

use std::fmt;
use std::path::Path;
use std::sync::OnceLock;

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::cli::{CommandAdvice, ErrorCode, ErrorInfo};
use clairmap_contracts::entity::ProjectionStatus;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::Engine;
use crate::paths::PathError;

/// 命令的副作用。破坏性命令须确认（command-api.md 第 4 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// 只读：不改变任何数据。
    ReadOnly,
    /// 写入：新增或修改数据，可恢复。
    Write,
    /// 破坏性：删除或不可恢复的修改，非交互时必须带 `--yes`。
    Destructive,
}

/// 命令的作用域。项目作用域的命令接受 `--project`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// 全局：不属于任何项目。
    Global,
    /// 项目：作用于一个项目。
    Project,
}

/// 一条示例：说明在上、命令在下，命令可以直接复制修改（PLT-018）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Example {
    /// 这条示例做什么。
    pub note: &'static str,
    /// 完整的命令行，以 `clairmap ` 开头。
    pub command: &'static str,
}

/// 参数在命令行中的形态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgKind {
    /// 开关，如 `--all`；对应参数类型中的 `bool` 字段。
    Flag,
    /// 带值的选项，如 `--key-dir <目录>`。
    Option,
    /// 位置参数。
    Positional,
}

/// 一个参数的命令行形态。`name` 必须是参数类型的字段名；一致性测试比对它与参数类型的 Schema。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArgSpec {
    /// 参数类型的字段名（snake_case）；长选项名为其把 `_` 换成 `-`。
    pub name: &'static str,
    /// 形态。
    pub kind: ArgKind,
    /// 帮助里的值占位符（中文），如 `目录`。
    pub value_name: &'static str,
    /// 短选项。
    pub short: Option<char>,
    /// 是否必填。
    pub required: bool,
    /// 是否可重复（对应参数类型中的数组字段）。
    pub many: bool,
    /// 可选值；为空表示不限。
    pub choices: &'static [&'static str],
    /// 仅命令行拼写的别名，第二项是 Schema 的规范枚举值。
    pub choice_aliases: &'static [(&'static str, &'static str)],
    /// 取值是整数（参数类型里对应 `integer` 字段，如 `u32`）：命令行解析为数字、`params_of` 输出 JSON 数字，
    /// 不是数字的输入以 `USAGE` 失败。只用于取单个值的选项。
    pub integer: bool,
    /// 帮助说明。
    pub help: &'static str,
}

impl ArgSpec {
    /// 开关。
    pub const fn flag(name: &'static str, help: &'static str) -> Self {
        Self {
            name,
            kind: ArgKind::Flag,
            value_name: "",
            short: None,
            required: false,
            many: false,
            choices: &[],
            choice_aliases: &[],
            integer: false,
            help,
        }
    }

    /// 带值的选项。
    pub const fn option(name: &'static str, value_name: &'static str, help: &'static str) -> Self {
        Self {
            kind: ArgKind::Option,
            value_name,
            ..Self::flag(name, help)
        }
    }

    /// 位置参数。
    pub const fn positional(
        name: &'static str,
        value_name: &'static str,
        help: &'static str,
    ) -> Self {
        Self {
            kind: ArgKind::Positional,
            value_name,
            ..Self::flag(name, help)
        }
    }

    /// 设置短选项。
    pub const fn short(mut self, short: char) -> Self {
        self.short = Some(short);
        self
    }

    /// 标为必填。
    pub const fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// 标为可重复。
    pub const fn many(mut self) -> Self {
        self.many = true;
        self
    }

    /// 限定可选值。
    pub const fn choices(mut self, choices: &'static [&'static str]) -> Self {
        self.choices = choices;
        self
    }

    /// 为 CLI 增加指定拼写并转回契约值。
    pub const fn choice_aliases(
        mut self,
        aliases: &'static [(&'static str, &'static str)],
    ) -> Self {
        self.choice_aliases = aliases;
        self
    }

    /// 标为整数选项：命令行按无符号 32 位整数解析，参数类型里对应 `integer` 字段（`check_args` 据此比对 Schema）。
    pub const fn integer(mut self) -> Self {
        self.integer = true;
        self
    }

    /// 长选项名：字段名把 `_` 换成 `-`。
    pub fn long(&self) -> String {
        self.name.replace('_', "-")
    }
}

/// 全局选项：所有命令都接受，影响运行环境或呈现，而不是某个命令的参数（见 [`PathOverrides`](crate::PathOverrides)）。
/// `--json` 是输出格式，只属于 CLI 的呈现层，不在此列；`--quiet` 是开关（没有值），由适配层自己处理。
pub const GLOBAL_OPTIONS: &[ArgSpec] = &[
    ArgSpec::option(
        "key_dir",
        "目录",
        "密钥目录，缺省为主目录下的 .clairmap（环境变量 CLAIRMAP_KEY_DIR）",
    ),
    ArgSpec::option(
        "data_dir",
        "目录",
        "数据目录，缺省为平台默认位置（环境变量 CLAIRMAP_DATA_DIR）",
    ),
    ArgSpec::flag(
        "quiet",
        "安静：关闭进度、下一步建议与非错误提示（主密钥位置与备份的提示、错误信息照常给出）",
    ),
];

/// 项目作用域命令的 `--project`（PRJ-004）：命令级项目覆盖。参数类型里对应字段 `project: Option<String>`。
/// 优先级：`--project` > `project use` 设定的上下文 > 默认项目。
pub(crate) const PROJECT_ARG: ArgSpec = ArgSpec::option(
    "project",
    "项目",
    "指定项目：项目 ID、8 位以上的 ID 前缀，或能唯一确定项目的名称；缺省为当前项目",
);

/// 破坏性命令的 `--yes`：确认执行，不再询问。参数类型里对应字段 `yes: bool`。
/// 没有交互终端时必须带上，否则以 `USAGE` 失败（command-api.md 第 4 节）。
pub(crate) const YES_ARG: ArgSpec =
    ArgSpec::flag("yes", "确认执行，不再询问（没有交互终端时必须带上）");

/// 支持临时遮挡的读命令共用的参数声明与组合校验（D153）。
pub(super) const MASK_ARG: ArgSpec = ArgSpec::flag("mask", "仅本次开启遮挡（与 --reveal 互斥）");
pub(super) const REVEAL_ARG: ArgSpec =
    ArgSpec::flag("reveal", "仅本次解除遮挡，记项目披露审计（与 --mask 互斥）");

pub(super) fn validate_display_flags(mask: bool, reveal: bool) -> Result<(), CommandError> {
    if mask && reveal {
        return Err(CommandError::usage("--mask 与 --reveal 不能同时开启"));
    }
    Ok(())
}

/// 命令组：`名词.动词` 命令的名词部分，CLI 里是一级子命令（如 `clairmap key`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Group {
    /// 名词，如 `key`。
    pub name: &'static str,
    /// 一句话说明。
    pub summary: &'static str,
}

/// 命令由谁执行。
pub enum Handler {
    /// 由核心引擎执行，具体入口由命令定义约束。
    Engine(EngineFn),
    /// 由适配层自己执行，只存在于该适配层（如 CLI 的 `help`）；不派生 MCP 工具与 API 路径。
    Adapter,
}

impl fmt::Debug for Handler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Engine(_) => f.write_str("Handler::Engine"),
            Self::Adapter => f.write_str("Handler::Adapter"),
        }
    }
}

/// 示例参数的生成函数：给定引擎与一个空的临时目录，返回该命令参数类型的 JSON 形态。
/// 需要先有某些状态才能执行的命令（如删除一个非默认项目）在这里用 `engine.run_command` 准备好状态再返回参数；
/// 只读的诊断命令（`needs_state` 为假）不得创建任何状态。
pub type SampleFn = fn(&Engine, &Path) -> Value;

/// 破坏性命令执行前要用户确认的内容。
#[derive(Debug, Clone, PartialEq)]
pub struct Confirmation {
    /// “将要发生什么”的说明（中文，含被影响对象的名称与规模）。
    pub text: String,
    /// **确认之后要执行的参数**：把用户给的选择文本（如项目名称、ID 前缀）固定为确认时解析出的对象（如完整的项目 ID）。
    /// 适配层确认后必须用它（再补上 `yes`）去执行，而不是回头用用户原来的参数：用户思考的这段时间里，
    /// 别的进程可能改了名称或新建了同名项目，再解析一次得到的就可能不是用户看到并同意的那个对象（RUN-13）。
    pub params: Value,
}

/// 破坏性命令的确认内容生成函数：给定参数，返回 [`Confirmation`]（说明文本，与确认之后要执行的参数）。
/// 适配层在执行前把说明展示给用户并请求确认（CLI 交互确认、GUI 对话框）；参数不合规或对象不存在时返回错误，不再询问。
pub type ConfirmFn = fn(&Engine, &Value) -> Result<Confirmation, CommandError>;

/// “适配层不得代为确认”的标记（command-api.md 第 4 节、sandbox.md 第 5.5 节）：给定参数，判断**这一次调用**是否必须由人亲自确认；
/// 需要时返回 [`Confirmation`]（给人看的说明，与确认之后要执行的参数），不需要时返回 `None`。
///
/// 引擎（[`run`]）据此检查，不靠某个适配层自觉：
///
/// - 需要人确认的调用，只能经 [`Engine::run_command_confirmed_by_human`] 执行，而且入口必须是 CLI 或 GUI：
///   CLI 只在交互终端里询问后调用它（`--yes` 不能代答，非交互以 `USAGE` 失败），GUI 只在确认框里确认后调用它；
/// - 经 [`Engine::run_command`]（没有人的确认）执行：入口是 CLI 或 GUI 时以 `USAGE` 失败；
/// - 入口是 MCP、本地 API 或其他非交互入口时一律 `DENIED`，即使调用的是 `run_command_confirmed_by_human`。
///
/// 首个使用者：`config set sandbox.min_level L0`。判断函数只看参数，不看当前状态，所以“确认时需要”与“执行时需要”一致。
pub type HumanConfirmFn = fn(&Engine, &Value) -> Result<Option<Confirmation>, CommandError>;

/// 一次命令执行带着的确认来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Consent {
    /// 没有人的确认（破坏性命令的 `yes` 参数不算人的确认）。
    None,
    /// 适配层在交互终端或确认框里取得了人的确认。
    Human,
}

/// 下一步建议的生成函数（PLT-018）：给定命令输出的 JSON（`CommandReply::data`，带结果的失败也有），返回建议清单，
/// 每条是一个可以复制的完整命令（以 `clairmap ` 开头），可在后面用 `  # ` 加一句说明。
///
/// **建议里只能插值批次 ID、文档 ID、项目 ID 这类由系统生成的标识，不得插值任何来自资料的名称**（路径、文件名、来源、
/// 公司与项目名称）：名称是不可信文本，会被原样抄进用户的命令行（设计第 9 节）。用 [`id_text`] 取标识：它拒绝含有任何
/// 标识以外字符的值。建议由各适配层共同呈现（CLI 写 stderr，`--quiet` 时不显示）。
pub type NextStepsFn = fn(&Value) -> Vec<String>;

/// 按结果生成与入口无关的下一步建议。
pub type AdviceFn = fn(&Value) -> Vec<CommandAdvice>;

/// 一条独立的写入条件：只看校验后的参数。多条条件命中时均可记各自声明的动作，不互斥。
pub(super) struct WriteWhen<P> {
    pub(super) matches: fn(&P) -> bool,
    pub(super) audit: &'static [AuditAction],
}

type QaSink<'a> = &'a mut dyn FnMut(clairmap_contracts::qa_cmd::QaStreamEvent);
type DispatchFn = dyn Fn(&CommandSpec, &Engine, Value, Consent, QaSink<'_>) -> Result<CommandReply, CommandError>
    + Send
    + Sync;

/// 核心引擎执行命令的类型擦除形态；只经注册表调用，不能绕过写前置与确认检查。
pub struct EngineFn {
    dispatch: Box<DispatchFn>,
    /// 每条条件写分支的审计声明，与构造器传入的条件同序。
    conditional_audit: Vec<&'static [AuditAction]>,
    available: bool,
    local_only: bool,
    mcp_derived: bool,
    stream_output: Option<&'static str>,
    cli_schema: Option<fn(&mut Value)>,
    qa_view: Option<qa_tools::ReadView>,
    /// 契约里已有、命令还没开放的参数字段（契约先行，如 ADR-0052 的 `until`）：命令行没有对应的参数，
    /// 一致性检查不要求它们；调用时给了非缺省值以 `USAGE` 拒绝，不悄悄忽略。
    pending_fields: &'static [&'static str],
}

/// 一条命令的完整定义。
#[derive(Debug)]
pub struct CommandSpec {
    /// 规范名：`名词.动词`，或单个词（如 `doctor`、`version`）。
    pub name: &'static str,
    /// 一句话说明（中文）。
    pub summary: &'static str,
    /// 参数类型登记的契约名；`None` 表示参数类型没有登记（一致性测试会拒绝）。
    pub params: Option<&'static str>,
    /// 输出类型登记的契约名。
    pub output: Option<&'static str>,
    /// 静态副作用：有条件的读命令在没有命中任何写入条件时为 `ReadOnly`。
    pub effect: Effect,
    /// 作用域。
    pub scope: Scope,
    /// 参数的命令行形态。
    pub args: &'static [ArgSpec],
    /// 审计声明（ADR-0028 第 8 条）：这条命令会记录的审计动作。写命令与破坏性命令必须非空；
    /// 一致性测试在临时目录里执行每条写命令，断言审计事件数增加。
    pub audit: &'static [AuditAction],
    /// 是否需要全局状态（主密钥、客户端记录、全局库）：为真时首次运行会自动初始化（PLT-005）。
    /// 只读的诊断命令（`doctor`、`key path`、`version`、`help`）为假，它们不创建、不修改任何文件。
    pub needs_state: bool,
    /// 一致性测试用的示例参数：给定引擎与一个空的临时目录，返回该命令参数类型的 JSON 形态
    /// （可以先在目录里准备好要处理的文件，或经引擎准备好要处理的状态）。
    /// 写命令与有必填参数的命令必须提供，这样测试才能真的执行它。
    ///
    /// **只在测试构建里有**（本 crate 的 `cfg(test)`，或适配层在开发依赖里启用的 `test-support` 特性）：生成示例会经引擎执行
    /// 别的命令来准备状态，只能对测试用的临时目录调用；非测试构建里没有这个字段，生产代码无从调用。
    /// 会动到真实数据的准备步骤（如 `key import` 的示例要把已安装的主密钥移走）更进一步，只在 `clairmap-core` 自己的测试构建里生效。
    #[cfg(any(test, feature = "test-support"))]
    pub sample: Option<SampleFn>,
    /// 破坏性命令的确认文本（见 [`ConfirmFn`]）：副作用为 [`Effect::Destructive`] 的命令必须提供。
    pub confirm: Option<ConfirmFn>,
    /// “适配层不得代为确认”的标记（见 [`HumanConfirmFn`]）：`Some` 表示这条命令的某些调用必须由人亲自确认。
    /// 所有适配层（CLI、MCP、GUI、本地 API）都从这里读，不在某个适配层里按命令名特判（ARC-007）。
    pub human_confirm: Option<HumanConfirmFn>,
    /// 示例，至少一条（测试强制，PLT-018）。
    pub examples: &'static [Example],
    /// 命令完成后的下一步建议（PLT-018，见 [`NextStepsFn`]）；`None` 表示没有。
    pub next_steps: Option<NextStepsFn>,
    /// 与入口无关的下一步建议。
    pub advice: Option<AdviceFn>,
    /// 在简要帮助的“常用命令”中的次序（从 1 起）；`None` 表示不列入。
    pub overview: Option<u8>,
    /// 显式指定的 MCP 工具名（MCP-002）；缺省按规则派生。
    pub mcp_name: Option<&'static str>,
    /// 命令体要一个口令（ADR-0043 D136）：口令不进参数（红线 8、LLM-001），由适配层用自己的安全输入读到后经
    /// [`Engine::run_command_with_password`](crate::Engine::run_command_with_password) 交给核心（CLI 是终端无回显或
    /// `--stdin`，界面是安全输入框）。适配层据此决定要不要先问口令，不按命令名特判。
    pub password_input: bool,
    /// 执行者。
    pub handler: Handler,
}

impl CommandSpec {
    /// 由核心引擎执行的命令。参数类型 `P` 与输出类型 `O` 必须是 `clairmap-contracts` 中登记过的类型。
    fn engine<P, O>(
        name: &'static str,
        summary: &'static str,
        run: impl Fn(&Engine, P) -> Result<Reply<O>, CommandError> + Send + Sync + 'static,
    ) -> Self
    where
        P: DeserializeOwned + 'static,
        O: Serialize + 'static,
    {
        Self::engine_checked(name, summary, |_| Ok(()), &[], run)
    }

    /// 按已校验参数决定读命令的有效副作用（D153）：任一条件成立即为 `Write`，否则为 `ReadOnly`。
    /// `validate` 在判定条件、进入写前置及运行命令前检查跨字段约束；两者都不访问运行状态。
    pub(super) fn conditional_read<P, O>(
        name: &'static str,
        summary: &'static str,
        validate: fn(&P) -> Result<(), CommandError>,
        conditions: &'static [WriteWhen<P>],
        run: impl Fn(&Engine, P) -> Result<Reply<O>, CommandError> + Send + Sync + 'static,
    ) -> Self
    where
        P: DeserializeOwned + 'static,
        O: Serialize + 'static,
    {
        Self::engine_checked(name, summary, validate, conditions, run)
    }

    fn engine_checked<P, O>(
        name: &'static str,
        summary: &'static str,
        validate: fn(&P) -> Result<(), CommandError>,
        conditions: &'static [WriteWhen<P>],
        run: impl Fn(&Engine, P) -> Result<Reply<O>, CommandError> + Send + Sync + 'static,
    ) -> Self
    where
        P: DeserializeOwned + 'static,
        O: Serialize + 'static,
    {
        Self::engine_with_stream(
            name,
            summary,
            validate,
            conditions,
            move |engine, params, _| run(engine, params),
        )
    }

    fn engine_with_stream<P, O>(
        name: &'static str,
        summary: &'static str,
        validate: fn(&P) -> Result<(), CommandError>,
        conditions: &'static [WriteWhen<P>],
        run: impl Fn(&Engine, P, QaSink<'_>) -> Result<Reply<O>, CommandError> + Send + Sync + 'static,
    ) -> Self
    where
        P: DeserializeOwned + 'static,
        O: Serialize + 'static,
    {
        Self::engine_with_context(
            name,
            summary,
            validate,
            conditions,
            move |engine, params, _, sink| run(engine, params, sink),
        )
    }

    /// 配置写入在持锁后还须核对本次实际取得的人工确认。
    fn engine_with_consent<P, O>(
        name: &'static str,
        summary: &'static str,
        run: impl Fn(&Engine, P, Consent) -> Result<Reply<O>, CommandError> + Send + Sync + 'static,
    ) -> Self
    where
        P: DeserializeOwned + 'static,
        O: Serialize + 'static,
    {
        Self::engine_with_context(
            name,
            summary,
            |_| Ok(()),
            &[],
            move |engine, params, consent, _| run(engine, params, consent),
        )
    }

    fn engine_with_context<P, O>(
        name: &'static str,
        summary: &'static str,
        validate: fn(&P) -> Result<(), CommandError>,
        conditions: &'static [WriteWhen<P>],
        run: impl Fn(&Engine, P, Consent, QaSink<'_>) -> Result<Reply<O>, CommandError>
        + Send
        + Sync
        + 'static,
    ) -> Self
    where
        P: DeserializeOwned + 'static,
        O: Serialize + 'static,
    {
        let handler =
            move |spec: &CommandSpec, engine: &Engine, params: Value, consent, sink: QaSink<'_>| {
                let params = match params {
                    // MCP 与本地 API 对无参命令可能不传参数。
                    Value::Null => Value::Object(Map::new()),
                    object @ Value::Object(_) => object,
                    _ => return Err(CommandError::usage("参数无效：参数须为 JSON 对象")),
                };
                if let Handler::Engine(handler) = &spec.handler {
                    reject_pending_fields(&params, handler.pending_fields)?;
                }
                let typed = P::deserialize(&params).map_err(|error| {
                    // 不展开 serde 的原始信息：类型不符时它会带出传入的值，参数里将来可能有敏感内容。
                    CommandError::usage(format!(
                        "参数无效：不符合 {name} 的参数 Schema（{}）",
                        match error.classify() {
                            serde_json::error::Category::Data => "字段缺失、多余或类型不符",
                            serde_json::error::Category::Syntax => "JSON 语法错误",
                            serde_json::error::Category::Eof => "JSON 意外结束",
                            serde_json::error::Category::Io => "读取失败",
                        }
                    ))
                })?;
                validate(&typed)?;
                let effect = match spec.effect {
                    Effect::ReadOnly
                        if conditions.iter().any(|branch| (branch.matches)(&typed)) =>
                    {
                        Effect::Write
                    }
                    effect => effect,
                };
                run_prepared(engine, spec, &params, consent, effect, || {
                    let reply = run(engine, typed, consent, sink)?;
                    let data = match reply.qa_terminal {
                        Some(terminal) => Ok(terminal),
                        None => serde_json::to_value(reply.data),
                    }
                    .map_err(|_| CommandError::new(ErrorCode::Internal, "命令输出无法序列化"))?;
                    Ok(CommandReply {
                        data,
                        error: reply.error,
                        projection: reply.projection,
                    })
                })
            };
        Self::new::<P, O>(
            name,
            summary,
            Handler::Engine(EngineFn {
                dispatch: Box::new(handler),
                conditional_audit: conditions.iter().map(|branch| branch.audit).collect(),
                available: true,
                local_only: false,
                mcp_derived: false,
                stream_output: None,
                cli_schema: None,
                qa_view: None,
                pending_fields: &[],
            }),
        )
    }

    /// 由适配层自己执行的命令：只登记定义，不派生 MCP 工具与 API 路径。
    fn adapter<P: 'static, O: 'static>(name: &'static str, summary: &'static str) -> Self {
        Self::new::<P, O>(name, summary, Handler::Adapter)
    }

    fn new<P: 'static, O: 'static>(
        name: &'static str,
        summary: &'static str,
        handler: Handler,
    ) -> Self {
        Self {
            name,
            summary,
            params: clairmap_contracts::contract_name_of::<P>(),
            output: clairmap_contracts::contract_name_of::<O>(),
            effect: Effect::ReadOnly,
            scope: Scope::Global,
            args: &[],
            audit: &[],
            needs_state: false,
            #[cfg(any(test, feature = "test-support"))]
            sample: None,
            confirm: None,
            human_confirm: None,
            examples: &[],
            next_steps: None,
            advice: None,
            overview: None,
            mcp_name: None,
            password_input: false,
            handler,
        }
    }

    fn effect(mut self, effect: Effect) -> Self {
        self.effect = effect;
        self
    }

    fn mcp(mut self, name: &'static str) -> Self {
        self.mcp_name = Some(name);
        self
    }

    fn mcp_derived(mut self) -> Self {
        if let Handler::Engine(handler) = &mut self.handler {
            handler.mcp_derived = true;
        }
        self
    }

    fn publishes_mcp_tool(&self) -> bool {
        self.mcp_name.is_some()
            || matches!(&self.handler, Handler::Engine(handler) if handler.mcp_derived)
    }

    pub(crate) fn published_mcp_tool(&self) -> Option<String> {
        self.publishes_mcp_tool().then(|| self.mcp_tool()).flatten()
    }

    /// 作用域：项目作用域的命令接受 `--project`（命令级项目覆盖，PRJ-004）。
    fn scope(mut self, scope: Scope) -> Self {
        self.scope = scope;
        self
    }

    /// 破坏性命令的确认文本。
    fn confirm(mut self, confirm: ConfirmFn) -> Self {
        self.confirm = Some(confirm);
        self
    }

    /// 标为“适配层不得代为确认”（见 [`HumanConfirmFn`]）。
    fn human_confirm(mut self, check: HumanConfirmFn) -> Self {
        self.human_confirm = Some(check);
        self
    }

    fn args(mut self, args: &'static [ArgSpec]) -> Self {
        self.args = args;
        self
    }

    fn examples(mut self, examples: &'static [Example]) -> Self {
        self.examples = examples;
        self
    }

    /// 声明这条命令会记录的审计动作。
    fn audit(mut self, actions: &'static [AuditAction]) -> Self {
        self.audit = actions;
        self
    }

    /// 声明这条命令需要全局状态（首次运行时自动初始化）。
    fn needs_state(mut self) -> Self {
        self.needs_state = true;
        self
    }

    /// 提供一致性测试用的示例参数。非测试构建里丢弃（命令定义里没有这个字段，见字段 `CommandSpec::sample` 的说明）。
    #[cfg(any(test, feature = "test-support"))]
    fn sample(mut self, sample: SampleFn) -> Self {
        self.sample = Some(sample);
        self
    }

    /// 非测试构建：命令定义里没有示例参数，丢弃它（各命令的定义写法不必按构建区分）。
    #[cfg(not(any(test, feature = "test-support")))]
    fn sample(self, _sample: SampleFn) -> Self {
        self
    }

    fn overview(mut self, rank: u8) -> Self {
        self.overview = Some(rank);
        self
    }

    /// 标为要一个口令（见字段 [`CommandSpec::password_input`]）。
    fn password_input(mut self) -> Self {
        self.password_input = true;
        self
    }

    /// 声明命令完成后的下一步建议。
    fn next_steps(mut self, next_steps: NextStepsFn) -> Self {
        self.next_steps = Some(next_steps);
        self
    }

    /// 登记契约里已有、命令还没开放的参数字段（见 [`EngineFn`] 的 `pending_fields`）。
    #[allow(dead_code, reason = "先登记契约的后续切片继续使用")]
    pub(crate) fn pending_fields(mut self, fields: &'static [&'static str]) -> Self {
        if let Handler::Engine(handler) = &mut self.handler {
            handler.pending_fields = fields;
        }
        self
    }

    fn local_only(mut self) -> Self {
        if let Handler::Engine(handler) = &mut self.handler {
            handler.local_only = true;
        }
        self
    }

    fn qa_view(mut self, view: qa_tools::ReadView) -> Self {
        if let Handler::Engine(handler) = &mut self.handler {
            handler.qa_view = Some(view);
        }
        self
    }

    fn qa_read_view(&self) -> Option<qa_tools::ReadView> {
        if !self.is_available()
            || !self.allows_via(Via::Gui)
            || self.scope != Scope::Project
            || self.effect != Effect::ReadOnly
            || !self.conditional_audit().is_empty()
            || self.confirm.is_some()
            || self.human_confirm.is_some()
            || self.password_input
        {
            return None;
        }
        match &self.handler {
            Handler::Engine(handler) => handler.qa_view,
            Handler::Adapter => None,
        }
    }

    /// 是否已开放。未开放的定义仍可按规范名查找和校验。
    pub fn is_available(&self) -> bool {
        match &self.handler {
            Handler::Engine(handler) => handler.available,
            Handler::Adapter => true,
        }
    }

    /// 命令开放后引擎允许的入口。适配层自有命令由适配层决定。
    pub fn allows_via(&self, via: Via) -> bool {
        match &self.handler {
            Handler::Engine(handler) => {
                !handler.local_only
                    || human_entry(via)
                    || (via == Via::Mcp && self.mcp_name.is_some())
            }
            Handler::Adapter => false,
        }
    }

    /// 声明为长操作并有调用专属事件流时，返回事件的契约名。
    pub fn stream_output(&self) -> Option<&'static str> {
        match &self.handler {
            Handler::Engine(handler) => handler.stream_output,
            Handler::Adapter => None,
        }
    }

    /// 当前登记的流式命令都跨越多个事务，由长操作执行。
    pub fn is_long_operation(&self) -> bool {
        self.stream_output().is_some()
    }

    fn check_entry(&self, via: Via) -> Result<(), CommandError> {
        if !self.is_available() {
            return Err(CommandError::new(ErrorCode::Denied, "该命令尚未开放。"));
        }
        if self.is_engine() && !self.allows_via(via) {
            return Err(CommandError::new(
                ErrorCode::Denied,
                "此入口不能执行该命令。",
            ));
        }
        Ok(())
    }

    fn with_advice(mut self, advice: AdviceFn) -> Self {
        self.advice = Some(advice);
        self
    }

    /// 条件写分支的静态审计声明；适配层不据此解析本次副作用。
    pub fn conditional_audit(&self) -> &[&'static [AuditAction]] {
        match &self.handler {
            Handler::Engine(handler) => &handler.conditional_audit,
            Handler::Adapter => &[],
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    fn can_write(&self) -> bool {
        self.effect != Effect::ReadOnly || !self.conditional_audit().is_empty()
    }

    /// 这条命令对一个结果的下一步建议（没有声明时为空）。`data` 是 [`CommandReply::data`]。
    pub fn suggestions(&self, data: &Value) -> Vec<String> {
        let mut steps = self.next_steps.map_or_else(Vec::new, |steps| steps(data));
        steps.extend(
            self.suggestion_advice(data)
                .into_iter()
                .map(|advice| advice.message),
        );
        steps
    }

    /// 机读的下一步建议。兼容的文字回退由 [`Self::suggestions`] 提供。
    pub fn suggestion_advice(&self, data: &Value) -> Vec<CommandAdvice> {
        self.advice.map_or_else(Vec::new, |advice| advice(data))
    }

    /// 命令名的各段：`key.path` 得到 `["key", "path"]`，`doctor` 得到 `["doctor"]`。
    pub fn segments(&self) -> Vec<&'static str> {
        self.name.split('.').collect()
    }

    /// CLI 里的命令路径，如 `key path`。
    pub fn cli_path(&self) -> String {
        self.name.replace('.', " ")
    }

    /// 是否由核心引擎执行。
    pub fn is_engine(&self) -> bool {
        matches!(self.handler, Handler::Engine(_))
    }

    /// MCP 工具名：仅对已开放且允许 MCP 的命令派生。
    pub fn mcp_tool(&self) -> Option<String> {
        (self.is_available() && self.allows_via(Via::Mcp)).then(|| self.derived_mcp_name())
    }

    fn derived_mcp_name(&self) -> String {
        self.mcp_name
            .map_or_else(|| self.name.replace('.', "_"), ToString::to_string)
    }

    /// 本地 API 路径：仅对已开放且允许本地 API 的命令派生。
    pub fn api_path(&self) -> Option<String> {
        (self.is_available() && self.allows_via(Via::Api))
            .then(|| format!("/v1/{}", self.name.replace('.', "/")))
    }
}

/// 命令执行的结果：数据与可选的错误。`error` 不为空时 `ok` 为 false，但 `data` 仍是完整结果
/// （批量部分失败 `PARTIAL`、自检发现错误 `CHECK_FAILED`，见 command-api.md 第 2 节）。
#[derive(Clone, PartialEq)]
pub struct CommandReply {
    /// 结果数据，结构由命令的输出类型决定。
    pub data: Value,
    /// 错误；成功时为空。
    pub error: Option<ErrorInfo>,
    /// 图谱详情或邻域尚不能确认时的覆盖状态，结果数据此时为空。
    pub projection: Option<ProjectionStatus>,
}

// 数据可能是获准给用户显示的明文；Debug 不属于显示面（LOG-004）。
impl fmt::Debug for CommandReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommandReply")
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

/// 类型化的命令结果，由 [`CommandSpec::engine`] 的执行函数返回。
#[derive(Debug, Clone, PartialEq)]
pub struct Reply<O> {
    /// 输出。
    pub data: Option<O>,
    /// 错误；成功时为空。
    pub error: Option<ErrorInfo>,
    projection: Option<ProjectionStatus>,
    qa_terminal: Option<Value>,
}

impl<O> Reply<O> {
    /// 成功。
    pub fn ok(data: O) -> Self {
        Self {
            data: Some(data),
            error: None,
            projection: None,
            qa_terminal: None,
        }
    }

    /// 带结果的失败。
    pub fn failed(data: O, error: ErrorInfo) -> Self {
        Self {
            data: Some(data),
            error: Some(error),
            projection: None,
            qa_terminal: None,
        }
    }

    /// 未完成的投影还不能确认详情，交付覆盖状态供调用者重试。
    fn pending(projection: ProjectionStatus) -> Self {
        Self {
            data: None,
            error: None,
            projection: Some(projection),
            qa_terminal: None,
        }
    }

    fn qa_failed(
        terminal: clairmap_contracts::qa_cmd::QaTerminal,
        error: ErrorInfo,
    ) -> Result<Self, CommandError> {
        let terminal = serde_json::to_value(terminal)
            .map_err(|_| CommandError::new(ErrorCode::Internal, "问答终态无法序列化"))?;
        Ok(Self {
            data: None,
            error: Some(error),
            projection: None,
            qa_terminal: Some(terminal),
        })
    }
}

/// 长操作进行到哪个阶段（[`ProgressEvent::phase`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressPhase {
    /// 正在枚举文件（第一个事件，`completed` 为 0；第一组提交之前也是它）。
    Scanning,
    /// 续导：正在跳过上次已经确认完成的条目（`done` 是已确认的个数，不含对象没通过复核而要重做的）。
    Resuming {
        /// 已确认完成的条目数。
        done: u64,
    },
    /// 正在读取、加密、写入。
    Importing,
    /// 正在收尾：重算计数、置完成。事件里带最终的计数。
    Finishing,
    /// 解析（ADR-0035 D55 第 7 点；切片 4 新增的变体，现有字段的含义不变）：消费运行处理队列。`completed` 是已结束的任务数，
    /// `files_seen` 是已知总数（`total`）：开始时是队列里的任务数，运行期间新入队的子文件累计上去、只增不减
    /// （ADR-0036 D68 第 6 点）；`remaining_secs` 是按本机速度估算的剩余时间（秒；估算不可用时为 0）。
    Parsing {
        /// 已知总数；取不到为 `None`。
        total: Option<u64>,
        /// 按本机速度估算的剩余时间（秒）；没有估算为 0。
        remaining_secs: u64,
    },
    /// 抽取（ADR-0039 D93 第 4 点；切片 8 新增的变体）：消费抽取队列。`completed` 是已结束的文档数，
    /// `total` 是已知总数（开始时队列里的抽取任务数）。
    Extracting {
        /// 已知总数。
        total: u64,
    },
    /// 语义分析（ADR-0041 D111；M2 新增的变体，现有字段的含义不变）：`completed` 是当前任务已处理的块数，`files_seen` 是它的
    /// 块数（`total`）；`remaining_secs` 是按配置测得的速度估算的该任务剩余时间（秒；没测过速度时为 0）。
    Analyzing {
        /// 当前任务的块数。
        total: u64,
        /// 估算的剩余时间（秒）；没有估算为 0。
        remaining_secs: u64,
    },
    /// 图谱投影（ADR-0052 D175 第 5 点；后台流水线新增的变体，现有字段的含义不变）：`completed` 是已投影的资料数，
    /// `files_seen` 是已知总数（`total`）。
    Projecting {
        /// 已知总数。
        total: u64,
    },
    /// 风险分析（ADR-0053 D184）。以资料为单位报告本次推进进度。
    AssessingRisk {
        /// 已知总数。
        total: u64,
    },
    /// 检索索引（ADR-0052 D175 第 5 点；后台流水线新增的变体）：`completed` 是已发布的索引目标数，`files_seen` 是已知总数。
    Indexing {
        /// 已知总数。
        total: u64,
    },
}

/// 长操作的进度事件（[`Engine::with_progress`](crate::Engine::with_progress)）：只有计数，**不含路径、文件名与来源**。
///
/// 切片 4 起从“只适用于导入”扩成通用的（ADR-0034 第 9 节第 7 条）：**新增可选的解析阶段**（[`ProgressPhase::Parsing`]），
/// 已有字段的含义不变。解析阶段的事件由 [`ProgressEvent::parsing`] 构造：`batch_id` 为空串（解析没有批次），
/// `completed` 为已结束的任务数，`files_seen` 为开始时的队列长度，`bytes_done` 与 `stalled` 为 0。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgressEvent {
    /// 批次 ID；解析阶段为空串。
    pub batch_id: String,
    /// 阶段。
    pub phase: ProgressPhase,
    /// 导入：已枚举的文件数。解析：已知总数（`total`）。
    pub files_seen: u64,
    /// 导入：已提交的条目数。解析：已结束的任务数。
    pub completed: u64,
    /// 已读取处理的字节数（解析阶段为 0）。
    pub bytes_done: u64,
    /// 超过 60 秒没有读到任何字节的在读文件数（网络盘或设备卡住时提示，只给计数；解析阶段为 0）。
    pub stalled: u32,
}

impl ProgressEvent {
    /// 解析阶段的进度事件（D55 第 7 点、D68 第 6 点）：`completed` 是已结束的任务数，`total` 是已知总数，
    /// `remaining_secs` 是按本机速度估算的剩余时间（秒）。
    pub(crate) fn parsing(completed: u64, total: Option<u64>, remaining_secs: u64) -> Self {
        Self {
            batch_id: String::new(),
            phase: ProgressPhase::Parsing {
                total,
                remaining_secs,
            },
            files_seen: total.unwrap_or(0),
            completed,
            bytes_done: 0,
            stalled: 0,
        }
    }

    /// 抽取阶段的进度事件（ADR-0039 D93 第 4 点）：`completed` 是已结束的文档数，`total` 是已知总数。
    pub(crate) fn extracting(completed: u64, total: u64) -> Self {
        Self {
            batch_id: String::new(),
            phase: ProgressPhase::Extracting { total },
            files_seen: total,
            completed,
            bytes_done: 0,
            stalled: 0,
        }
    }
}

impl ProgressEvent {
    /// 语义分析阶段的进度事件：`completed` 是当前任务已处理的块数，`total` 是它的块数。
    pub(crate) fn analyzing(completed: u64, total: u64, remaining_secs: u64) -> Self {
        Self {
            batch_id: String::new(),
            phase: ProgressPhase::Analyzing {
                total,
                remaining_secs,
            },
            files_seen: total,
            completed,
            bytes_done: 0,
            stalled: 0,
        }
    }
}

/// 命令执行失败，没有可用的结果数据。`message` 与 `hint` 不得包含明文内容或凭据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandError {
    /// 错误码，决定退出码。
    pub code: ErrorCode,
    /// 面向用户的说明。
    pub message: String,
    /// 修复建议。
    pub hint: Option<String>,
    /// 机读的修复建议。
    pub advice: Option<Box<CommandAdvice>>,
}

impl CommandError {
    /// 新错误。
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            hint: None,
            advice: None,
        }
    }

    /// 参数或用法错误。
    pub fn usage(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Usage, message)
    }

    /// 附修复建议。
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// 附修复建议，并保留兼容接口使用的文字。
    pub fn with_advice(mut self, advice: CommandAdvice) -> Self {
        self.hint = Some(advice.message.clone());
        self.advice = Some(Box::new(advice));
        self
    }

    /// 转为信封中的错误信息。
    pub fn info(&self) -> ErrorInfo {
        ErrorInfo {
            code: self.code,
            message: self.message.clone(),
            hint: self.hint.clone(),
            advice: self.advice.clone(),
        }
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CommandError {}

impl From<PathError> for CommandError {
    fn from(error: PathError) -> Self {
        Self::usage(error.to_string())
    }
}

/// 下一步建议里可以插值的标识：只含字母、数字、连字符与下划线，且不超过 64 个字符；不满足（含空白、控制字符、引号、
/// 分号等任何标识以外的字符）返回 `None`，建议函数据此整条丢掉，不输出。输出 JSON 里的 ID 是系统生成的，
/// 这里是纵深防御：即使数据被篡改，也不会把名称或命令注入抄进用户的命令行（PLT-018）。
pub(crate) fn id_text(value: &Value, pointer: &str) -> Option<String> {
    let text = value.pointer(pointer)?.as_str()?;
    is_plain_id(text).then(|| text.to_string())
}

/// 文本是否只由标识字符组成（见 [`id_text`]）。
pub(crate) fn is_plain_id(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// 一个命令模块：它声明的命令组与登记的命令。
struct Module {
    /// 模块声明的命令组（说明文字在这里；先后由命令在注册表里出现的先后决定，见 [`groups`]）。
    groups: &'static [Group],
    /// 模块登记的命令，按在完整帮助里出现的先后。
    specs: fn() -> Vec<CommandSpec>,
}

impl Module {
    /// 写成函数调用而不是结构体字面量：格式化之后表里一个模块恰好占一行。
    const fn new(groups: &'static [Group], specs: fn() -> Vec<CommandSpec>) -> Self {
        Self { groups, specs }
    }
}

/// 命令模块表：一个模块一行，按在完整帮助里出现的先后。
///
/// 加一个命令模块，公共的位置只改这里（再加上文件开头的 `mod`）：命令的先后与命令组的先后都从这张表里来，
/// 别处没有要跟着改的清单。一行一项，两条开发线各加一个模块时落在不同的行上。
///
/// `system` 与 `key` 不在表里：`system` 的命令包在最外面（初始化与客户端在前，自检、密钥位置与版本在后），
/// 表里各模块的命令插在 `doctor` 之前；`key` 的导出与导入紧跟在 `key path` 之后。见 [`registry`]。
///
/// `entity`、`relation`、`search` 是给 M1 切片 9、10 预留的空模块（还没有命令组与命令）：位置先定下来，
/// 这两个切片并行开发时就不用再动这张表。
const MODULES: &[Module] = &[
    Module::new(project::GROUPS, project::specs),
    Module::new(ingest::GROUPS, ingest::specs),
    Module::new(classify::GROUPS, classify::specs),
    Module::new(navigation::GROUPS, navigation::specs),
    Module::new(note::GROUPS, note::specs),
    Module::new(parse::GROUPS, parse::specs),
    Module::new(extract::GROUPS, extract::specs),
    Module::new(mention::GROUPS, mention::specs),
    Module::new(entity::GROUPS, entity::specs),
    Module::new(relation::GROUPS, relation::specs),
    Module::new(graph::GROUPS, graph::specs),
    Module::new(finding::GROUPS, finding::specs),
    Module::new(search::GROUPS, search::specs),
    Module::new(pipeline::GROUPS, pipeline::specs),
    Module::new(rule::GROUPS, rule::specs),
    Module::new(dict::GROUPS, dict::specs),
    Module::new(password::GROUPS, password::specs),
    Module::new(llm::GROUPS, llm::specs),
    Module::new(qa::GROUPS, qa::specs),
    Module::new(config::GROUPS, config::specs),
    Module::new(&[], mcp::specs),
    Module::new(log::GROUPS, log::specs),
];

/// 已开放的命令，按完整帮助的顺序排列。适配层从这里发现可用能力。
pub fn registry() -> &'static [CommandSpec] {
    let specs = definitions();
    &specs[..specs.partition_point(CommandSpec::is_available)]
}

fn definitions() -> &'static [CommandSpec] {
    static REGISTRY: OnceLock<Vec<CommandSpec>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut specs = system::specs();
        let at = specs
            .iter()
            .position(|spec| spec.name == "doctor")
            .unwrap_or(specs.len());
        let more: Vec<CommandSpec> = MODULES.iter().flat_map(|module| (module.specs)()).collect();
        specs.splice(at..at, more);
        // 主密钥的导出与导入紧跟在 `key path` 之后。
        let at = specs
            .iter()
            .position(|spec| spec.name == "key.path")
            .map_or(specs.len(), |index| index + 1);
        specs.splice(at..at, key::specs());
        // 稳定分组，保留已开放命令原有的帮助顺序。
        specs.sort_by_key(|spec| !spec.is_available());
        specs
    })
}

/// 命令组，按在完整帮助中出现的顺序排列：各组第一条命令在注册表里出现的先后。
///
/// 没有另外一份写死的组名清单：命令模块在 [`MODULES`] 里排在哪，它的命令组就排在哪。
pub fn groups() -> &'static [Group] {
    static GROUPS: OnceLock<Vec<Group>> = OnceLock::new();
    GROUPS.get_or_init(|| {
        let declared: Vec<Group> = system::GROUPS
            .iter()
            .chain(MODULES.iter().flat_map(|module| module.groups))
            .copied()
            .collect();
        let available = registry();
        let pending = &definitions()[available.len()..];
        let belongs = |spec: &CommandSpec, group: &Group| {
            spec.name
                .split_once('.')
                .is_some_and(|(noun, _)| noun == group.name)
        };
        let mut groups = order_groups(&declared, available);
        groups.retain(|group| {
            !pending.iter().any(|spec| belongs(spec, group))
                || available.iter().any(|spec| belongs(spec, group))
        });
        groups
    })
}

/// 把声明的命令组按“各组第一条命令在 `specs` 里出现的先后”排好。
///
/// 同名的组声明了两次时都留下，交给 [`validate`] 报出来；声明了却没有命令的组排在最后（`validate` 同样会报）。
fn order_groups(declared: &[Group], specs: &[CommandSpec]) -> Vec<Group> {
    let mut nouns: Vec<&str> = Vec::new();
    for spec in specs {
        let segments = spec.segments();
        if segments.len() == 2 && !nouns.contains(&segments[0]) {
            nouns.push(segments[0]);
        }
    }
    let rank = |group: &Group| {
        nouns
            .iter()
            .position(|noun| *noun == group.name)
            .unwrap_or(nouns.len())
    };
    let mut ordered = declared.to_vec();
    // 稳定排序：同名的、没有命令的，保持声明时的先后
    ordered.sort_by_key(rank);
    ordered
}

/// 按规范名查找命令。
pub fn find(name: &str) -> Option<&'static CommandSpec> {
    definitions().iter().find(|spec| spec.name == name)
}

/// 命令组的说明。
pub fn group_summary(name: &str) -> Option<&'static str> {
    groups()
        .iter()
        .find(|group| group.name == name)
        .map(|group| group.summary)
}

/// 经注册表执行一个由核心引擎负责的命令。
pub(crate) fn run(
    engine: &Engine,
    name: &str,
    params: Value,
) -> Result<CommandReply, CommandError> {
    run_with(engine, name, params, Consent::None)
}

/// 能代表“人亲自确认”的入口：只有 CLI（交互终端）与 GUI（确认框）。MCP、本地 API、监控目录、插件、同步都不能。
fn human_entry(via: Via) -> bool {
    matches!(via, Via::Cli | Via::Gui)
}

/// “适配层不得代为确认”的检查（见 [`HumanConfirmFn`]）：这次调用不需要人确认，或已经由能代表人的入口确认过时放行。
fn check_human_consent(
    engine: &Engine,
    spec: &CommandSpec,
    params: &Value,
    consent: Consent,
) -> Result<(), CommandError> {
    let Some(check) = spec.human_confirm else {
        return Ok(());
    };
    if check(engine, params)?.is_none() {
        return Ok(());
    }
    let via = engine.via;
    if !human_entry(via) {
        return Err(CommandError::new(
            ErrorCode::Denied,
            format!(
                "{} 的这次操作必须由人亲自确认，适配层不得代为确认；经 {} 不能执行，什么都没有做",
                spec.name,
                via_label(via)
            ),
        )
        .with_hint("请用户在交互终端里运行 clairmap 命令（或在图形界面的确认框里）亲自确认"));
    }
    if consent == Consent::Human {
        return Ok(());
    }
    Err(CommandError::usage(format!(
        "{} 的这次操作必须由人在交互终端里亲自确认，--yes 不能代答；没有取得确认，什么都没有做",
        spec.cli_path()
    ))
    .with_hint("在交互终端里（stdin 与 stderr 都是终端）重新运行这条命令，按提示输入 yes"))
}

/// 入口的名称（错误信息用）。
fn via_label(via: Via) -> &'static str {
    match via {
        Via::Cli => "命令行",
        Via::Gui => "图形界面",
        Via::Mcp => "MCP",
        Via::Api => "本地 API",
        Via::Watch => "监控目录",
        Via::Plugin => "插件",
        Via::Sync => "同步",
    }
}

/// 经注册表执行一个由核心引擎负责的命令，带着确认来源（[`Consent`]）。
pub(crate) fn run_with(
    engine: &Engine,
    name: &str,
    params: Value,
    consent: Consent,
) -> Result<CommandReply, CommandError> {
    run_stream(engine, name, params, consent, &mut |_| {})
}

fn run_stream(
    engine: &Engine,
    name: &str,
    params: Value,
    consent: Consent,
    sink: QaSink<'_>,
) -> Result<CommandReply, CommandError> {
    let Some(spec) = find(name) else {
        return Err(CommandError::usage(format!("未知命令：{name}")));
    };
    if engine.via == Via::Mcp && spec.publishes_mcp_tool() && engine.mcp_access.is_none() {
        return Err(CommandError::new(ErrorCode::Denied, "MCP 工具须经授权分派"));
    }
    spec.check_entry(engine.via)?;
    match &spec.handler {
        Handler::Engine(handler) => {
            let _open_wait = crate::infra::db::OpenWaitScope::command(engine.interrupt());
            let started = std::time::Instant::now();
            let log = runtime_log::for_command(engine, spec);
            if let Some(log) = &log {
                log.begin(engine, spec);
            }
            let (result, used_db) = crate::infra::db::capture_database_access(|| {
                (handler.dispatch)(spec, engine, params, consent, sink)
            });
            if name != "doctor" {
                if used_db && result.as_ref().is_ok_and(|reply| reply.error.is_none()) {
                    engine.remind_memory_protection_fallback();
                }
                if let Some(message) =
                    crate::config::ignored_memory_protection_env(&engine.env().clairmap_names())
                {
                    engine.push_advice(CommandAdvice::new("HIGH_THROUGHPUT_ENV", message));
                }
            }
            if let Some(log) = log.or_else(|| runtime_log::for_command(engine, spec)) {
                log.finish(engine, spec, started.elapsed(), &result);
            }
            result
        }
        Handler::Adapter => Err(CommandError::usage(format!(
            "命令 {name} 由适配层自己处理，不能经核心引擎调用"
        ))),
    }
}

fn run_prepared(
    engine: &Engine,
    spec: &CommandSpec,
    params: &Value,
    consent: Consent,
    effect: Effect,
    run: impl FnOnce() -> Result<CommandReply, CommandError>,
) -> Result<CommandReply, CommandError> {
    // 适配层不得代为确认的调用：先于破坏性命令的 `yes` 检查，`yes` 代替不了人的确认。
    check_human_consent(engine, spec, params, consent)?;
    if effect == Effect::Destructive && params.get("yes").and_then(Value::as_bool) != Some(true) {
        let name = spec.name;
        return Err(CommandError::usage(format!(
            "{name} 是破坏性操作，不可恢复，必须显式确认：参数 yes 须为 true（命令行加 --yes，在交互终端里会先询问）"
        ))
        .with_hint("确认要执行后，加上 --yes 重新运行"));
    }
    let writes = effect != Effect::ReadOnly;
    let result = {
        // 非只读命令：作用域里第一次拿到全局状态时先补记延后的主密钥导入（SEC-014）。
        let _scope = crate::runtime::WriteCommandScope::enter(writes);
        run()
    };
    // 写命令收尾（LOG-002，ADR-0033 第 4 节）：只用已加载的运行时，不触发初始化；检查点失败不影响命令结果。
    if writes {
        log::checkpoint_global_chain(engine);
    }
    result
}

/// 破坏性命令的确认内容（见 [`ConfirmFn`]）：没有确认内容的命令（非破坏性命令）返回 `None`。
pub(crate) fn confirmation(
    engine: &Engine,
    name: &str,
    params: &Value,
) -> Result<Option<Confirmation>, CommandError> {
    let Some(spec) = find(name) else {
        return Err(CommandError::usage(format!("未知命令：{name}")));
    };
    spec.check_entry(engine.via)?;
    spec.confirm
        .map(|confirm| confirm(engine, params))
        .transpose()
}

/// 这次调用是否必须由人亲自确认（见 [`HumanConfirmFn`]）：需要时返回给人看的确认内容，否则 `None`。
pub(crate) fn human_confirmation(
    engine: &Engine,
    name: &str,
    params: &Value,
) -> Result<Option<Confirmation>, CommandError> {
    let Some(spec) = find(name) else {
        return Err(CommandError::usage(format!("未知命令：{name}")));
    };
    spec.check_entry(engine.via)?;
    match spec.human_confirm {
        Some(check) => check(engine, params),
        None => Ok(None),
    }
}

/// 适配层不得代为确认的调用（[`HumanConfirmFn`]）在引擎上的两个入口。写在这里而不是 `lib.rs`：规则与注册表在一处。
impl Engine {
    /// 经普通注册表执行一次声明了 `cli.qa-stream-event` 的命令。
    /// 回调只属于这次调用，在调用线程按 `seq` 递增收到事件。开始和终态分别在
    /// 开轮和收尾事务提交后送达。陈述是预览，最终信封确定是否提交。
    /// 单条事件至多 4 KiB。没有持有数据库事务时调用回调，适配层应尽快返回。
    /// 丢弃回调输出不影响收尾。用 `qa.cancel` 或现有中断标志停止。
    pub fn run_command_with_qa_stream(
        &self,
        name: &str,
        params: Value,
        mut sink: impl FnMut(clairmap_contracts::qa_cmd::QaStreamEvent),
    ) -> Result<CommandReply, CommandError> {
        if find(name).and_then(CommandSpec::stream_output) != Some("cli.qa-stream-event") {
            return Err(CommandError::usage("此命令未声明问答输出流"));
        }
        run_stream(self, name, params, Consent::None, &mut sink)
    }

    /// 这次调用是否必须由人亲自确认：需要时返回要展示给人的确认内容（[`Confirmation::text`]，说明将失去哪些保护）
    /// 与确认之后要执行的参数（[`Confirmation::params`]），不需要时返回 `None`。
    ///
    /// 适配层在执行**每一条**命令之前问一次（命令定义里有没有标记见 [`CommandSpec::human_confirm`]）：
    /// CLI 只在交互终端里询问，`--yes` 不能代答，非交互时以 `USAGE` 失败；GUI 只在确认框里询问；
    /// MCP 与本地 API 不询问，直接执行会被引擎以 `DENIED` 拒绝。
    pub fn human_confirmation(
        &self,
        name: &str,
        params: &Value,
    ) -> Result<Option<Confirmation>, CommandError> {
        human_confirmation(self, name, params)
    }

    /// 人已经在交互终端（CLI）或确认框（GUI）里亲自确认之后执行命令；`params` 用 [`Engine::human_confirmation`] 给出的参数。
    ///
    /// 只有入口为 CLI 或 GUI 的引擎能借此执行需要人确认的调用；其他入口（MCP、本地 API 等）调用它同样被以 `DENIED` 拒绝。
    /// 不需要人确认的调用经这里与经 [`Engine::run_command`] 没有区别。破坏性命令照常还要 `yes`。
    pub fn run_command_confirmed_by_human(
        &self,
        name: &str,
        params: Value,
    ) -> Result<CommandReply, CommandError> {
        run_with(self, name, params, Consent::Human)
    }
}

/// 检查一组命令定义是否自洽，返回发现的问题（空表示通过）。
///
/// 检查命名、示例、派生名称冲突、参数类型与输出类型的登记，以及命令行参数与参数类型 Schema 的一致性。
/// 注册表本身与测试里构造的反例都用它。
/// 拒绝还没开放的参数字段：缺省值（`null`、`false`、空数组、空串）等于没给；其余以 `USAGE` 失败，只报字段名、不回显值。
fn reject_pending_fields(params: &Value, fields: &[&str]) -> Result<(), CommandError> {
    for field in fields {
        let given = match params.get(*field) {
            None | Some(Value::Null | Value::Bool(false)) => false,
            Some(Value::Array(items)) => !items.is_empty(),
            Some(Value::String(text)) => !text.is_empty(),
            Some(_) => true,
        };
        if given {
            return Err(CommandError::usage(format!(
                "参数 {field} 尚未开放（契约已定，命令待实现）"
            )));
        }
    }
    Ok(())
}

pub fn validate(specs: &[CommandSpec], groups: &[Group]) -> Vec<String> {
    let mut problems = Vec::new();
    for spec in specs {
        check_name(spec, &mut problems);
        check_examples(spec, &mut problems);
        check_types(spec, &mut problems);
        check_args(spec, &mut problems);
        check_audit(spec, &mut problems);
        check_scope_and_effect(spec, &mut problems);
    }
    check_conflicts(specs, groups, &mut problems);
    qa_tools::validate_registry(specs, &mut problems);
    problems
}

fn is_segment(segment: &str) -> bool {
    let mut chars = segment.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && segment
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !segment.ends_with('-')
}

fn check_name(spec: &CommandSpec, problems: &mut Vec<String>) {
    let segments = spec.segments();
    if segments.len() > 2 || !segments.iter().all(|segment| is_segment(segment)) {
        problems.push(format!(
            "命令名 {:?} 不合规：只能是 `词` 或 `名词.动词`，词由小写字母、数字与连字符组成",
            spec.name
        ));
    }
    if spec.summary.trim().is_empty() {
        problems.push(format!("命令 {} 缺少说明", spec.name));
    }
    // 显式指定与派生出的 MCP 工具名都要合规：1 至 64 个字母、数字、下划线或连字符。
    if let Some(tool) = spec.mcp_tool() {
        let valid = (1..=64).contains(&tool.len())
            && tool
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !valid {
            problems.push(format!(
                "命令 {} 的 MCP 工具名 {tool:?} 不合规：1 至 64 个字母、数字、下划线或连字符",
                spec.name
            ));
        }
    }
}

fn check_examples(spec: &CommandSpec, problems: &mut Vec<String>) {
    if spec.examples.is_empty() {
        problems.push(format!("命令 {} 缺少示例", spec.name));
    }
    let prefix = format!("clairmap {}", spec.cli_path());
    for example in spec.examples {
        let on_this_command =
            example.command == prefix || example.command.starts_with(&format!("{prefix} "));
        if !on_this_command {
            problems.push(format!(
                "命令 {} 的示例 {:?} 应以 {prefix:?} 开头",
                spec.name, example.command
            ));
        }
        if example.note.trim().is_empty() {
            problems.push(format!(
                "命令 {} 的示例 {:?} 缺少说明",
                spec.name, example.command
            ));
        }
    }
}

fn check_types(spec: &CommandSpec, problems: &mut Vec<String>) {
    let mut contracts = vec![("参数类型", spec.params), ("输出类型", spec.output)];
    if let Some(stream) = spec.stream_output() {
        contracts.push(("流事件类型", Some(stream)));
    }
    for (what, contract) in contracts {
        match contract {
            None => problems.push(format!(
                "命令 {} 的{what}没有在 clairmap_contracts::registry() 登记",
                spec.name
            )),
            Some(name) if clairmap_contracts::find_contract(name).is_none() => problems.push(
                format!("命令 {} 的{what}引用了不存在的契约 {name}", spec.name),
            ),
            Some(_) => {}
        }
    }
}

/// 审计声明与示例参数：由核心引擎执行的写命令必须声明审计动作（ADR-0028 第 8 条），
/// 写命令与有必填参数的命令必须提供示例参数，一致性测试才能真的执行它（示例参数只在测试构建里有，这一项也只在测试构建里查）。
fn check_audit(spec: &CommandSpec, problems: &mut Vec<String>) {
    if !spec.is_engine() {
        return;
    }
    if spec.effect != Effect::ReadOnly && spec.audit.is_empty() {
        problems.push(format!(
            "写命令 {} 没有声明审计动作（CommandSpec::audit）：每条写命令都必须声明（ADR-0028 第 8 条）",
            spec.name
        ));
    }
    if !spec.conditional_audit().is_empty()
        && (spec.effect != Effect::ReadOnly || !spec.audit.is_empty())
    {
        problems.push(format!(
            "命令 {} 的条件写入须以无审计声明的只读分支为基线",
            spec.name
        ));
    }
    if spec
        .conditional_audit()
        .iter()
        .any(|actions| actions.is_empty())
    {
        problems.push(format!("命令 {} 有条件写分支没有声明审计动作", spec.name));
    }
    #[cfg(any(test, feature = "test-support"))]
    {
        let needs_arguments = spec.args.iter().any(|arg| arg.required);
        if spec.is_available() && (spec.can_write() || needs_arguments) && spec.sample.is_none() {
            problems.push(format!(
                "命令 {} 是写命令或有必填参数，必须提供一致性测试用的示例参数（CommandSpec::sample）",
                spec.name
            ));
        }
    }
}

/// 作用域与副作用的约定（command-api.md 第 1、4 节）：
///
/// - 项目作用域的命令必须有 `--project`（取单个值的选项，PRJ-004）；全局命令不得有名为 `project` 的选项（位置参数不算）；
/// - 破坏性命令必须有 `--yes` 开关（非交互时的显式确认）与确认文本（`confirm`）；其他命令不得有 `--yes` 与确认文本。
fn check_scope_and_effect(spec: &CommandSpec, problems: &mut Vec<String>) {
    if !spec.is_engine() {
        return;
    }
    let project = spec.args.iter().find(|arg| arg.name == "project");
    match (spec.scope, project) {
        (Scope::Project, None) => problems.push(format!(
            "项目作用域的命令 {} 缺少 --project（commands::PROJECT_ARG，PRJ-004）",
            spec.name
        )),
        (Scope::Project, Some(arg)) if arg.kind != ArgKind::Option || arg.many => {
            problems.push(format!(
                "命令 {} 的 --project 必须是取单个值的选项",
                spec.name
            ));
        }
        (Scope::Global, Some(arg)) if arg.kind == ArgKind::Option => problems.push(format!(
            "全局命令 {} 不应有 --project 选项：作用域应为 Scope::Project",
            spec.name
        )),
        _ => {}
    }
    let yes = spec.args.iter().find(|arg| arg.name == "yes");
    match (spec.effect, yes) {
        (Effect::Destructive, None) => problems.push(format!(
            "破坏性命令 {} 缺少 --yes（commands::YES_ARG，command-api.md 第 4 节）",
            spec.name
        )),
        (Effect::Destructive, Some(arg)) if arg.kind != ArgKind::Flag => {
            problems.push(format!("命令 {} 的 --yes 必须是开关", spec.name));
        }
        (Effect::Write | Effect::ReadOnly, Some(_)) => {
            problems.push(format!("命令 {} 不是破坏性命令，不应有 --yes", spec.name))
        }
        _ => {}
    }
    if spec.effect == Effect::Destructive && spec.confirm.is_none() {
        problems.push(format!(
            "破坏性命令 {} 缺少确认文本（CommandSpec::confirm）",
            spec.name
        ));
    }
    if spec.effect != Effect::Destructive && spec.confirm.is_some() {
        problems.push(format!("命令 {} 不是破坏性命令，不应有确认文本", spec.name));
    }
    if spec.effect == Effect::ReadOnly && spec.human_confirm.is_some() {
        problems.push(format!(
            "只读命令 {} 不应标为“适配层不得代为确认”（CommandSpec::human_confirm）",
            spec.name
        ));
    }
}

/// 命令行参数与参数类型的 Schema 一致：字段集合相同、必填相同、形态与字段类型相容。
fn check_args(spec: &CommandSpec, problems: &mut Vec<String>) {
    let Some(contract) = spec.params.and_then(clairmap_contracts::find_contract) else {
        return;
    };
    let mut schema = contract.schema();
    if let Handler::Engine(handler) = &spec.handler
        && let Some(project_cli) = handler.cli_schema
    {
        project_cli(&mut schema);
    }
    if let Handler::Engine(handler) = &spec.handler
        && let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut)
    {
        for field in handler.pending_fields {
            properties.remove(*field);
        }
    }
    let empty = Map::new();
    let properties = schema
        .get("properties")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();

    let mut seen = Vec::new();
    for arg in spec.args {
        if seen.contains(&arg.name) {
            problems.push(format!("命令 {} 的参数 {} 重复", spec.name, arg.name));
        }
        seen.push(arg.name);
        let Some(property) = properties.get(arg.name) else {
            problems.push(format!(
                "命令 {} 的参数 {} 不在参数类型 {} 的 Schema 中",
                spec.name, arg.name, contract.name
            ));
            continue;
        };
        if arg.required != required.contains(&arg.name) {
            problems.push(format!(
                "命令 {} 的参数 {} 的必填与 Schema 不一致",
                spec.name, arg.name
            ));
        }
        if arg.kind != ArgKind::Flag && arg.value_name.is_empty() {
            problems.push(format!(
                "命令 {} 的参数 {} 缺少值占位符",
                spec.name, arg.name
            ));
        }
        if arg.help.trim().is_empty() {
            problems.push(format!("命令 {} 的参数 {} 缺少说明", spec.name, arg.name));
        }
        if arg.integer && (arg.kind != ArgKind::Option || arg.many || !arg.choices.is_empty()) {
            problems.push(format!(
                "命令 {} 的参数 {} 标为整数，但整数只能用于取单个值、不限定可选值的选项",
                spec.name, arg.name
            ));
        }
        let expected = match (arg.kind, arg.many) {
            (ArgKind::Flag, _) => "boolean",
            (_, true) => "array",
            _ if arg.integer => "integer",
            _ => "string",
        };
        if let Some(types) = schema_types(property)
            && !types.iter().any(|kind| kind == expected)
        {
            problems.push(format!(
                "命令 {} 的参数 {} 在命令行是 {expected}，Schema 中是 {}",
                spec.name,
                arg.name,
                types.join("|")
            ));
        }
        // 可选值同样只有一份定义：Schema 里是枚举的字段，命令行的可选值必须恰好是它的取值（契约给枚举加了值，
        // CLI 却还拒绝它，这里就会失败；ARC-007）。
        if let Some(mut allowed) = schema_choices(&schema, property) {
            let mut listed: Vec<String> = arg.choices.iter().map(ToString::to_string).collect();
            allowed.sort();
            listed.sort();
            if listed != allowed {
                problems.push(format!(
                    "命令 {} 的参数 {} 的可选值 [{}] 与 Schema 的枚举 [{}] 不一致",
                    spec.name,
                    arg.name,
                    listed.join(", "),
                    allowed.join(", ")
                ));
            }
        }
    }
    for property in properties.keys() {
        if !seen.contains(&property.as_str()) {
            problems.push(format!(
                "命令 {} 的参数类型 {} 有字段 {property}，但命令行没有对应的参数",
                spec.name, contract.name
            ));
        }
    }
}

/// 字段（或数组字段的元素）是字符串枚举时的全部取值：顺着 `$ref`、`anyOf`（`Option<T>` 的写法）与 `items` 找到定义，
/// 认 `oneOf` 的 `const` 与 `enum` 两种写法。不是枚举时为 `None`。
fn schema_choices(root: &Value, property: &Value) -> Option<Vec<String>> {
    let mut node = property;
    for _ in 0..8 {
        if let Some(name) = node
            .get("$ref")
            .and_then(Value::as_str)
            .and_then(|reference| reference.strip_prefix("#/$defs/"))
        {
            node = root.get("$defs")?.get(name)?;
        } else if let Some(branch) =
            node.get("anyOf")
                .and_then(Value::as_array)
                .and_then(|branches| {
                    branches
                        .iter()
                        .find(|branch| branch.get("type").and_then(Value::as_str) != Some("null"))
                })
        {
            node = branch;
        } else if let Some(items) = node.get("items") {
            node = items;
        } else {
            break;
        }
    }
    if let Some(variants) = node.get("oneOf").and_then(Value::as_array) {
        return variants
            .iter()
            .map(|variant| {
                variant
                    .get("const")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect();
    }
    node.get("enum")
        .and_then(Value::as_array)
        .and_then(|values| {
            values
                .iter()
                .map(|value| value.as_str().map(str::to_string))
                .collect()
        })
}

/// 字段的 JSON 类型；用 `$ref` 或 `oneOf` 表示的字段（枚举等）没有 `type`，不检查。
fn schema_types(property: &Value) -> Option<Vec<String>> {
    match property.get("type")? {
        Value::String(kind) => Some(vec![kind.clone()]),
        Value::Array(kinds) => Some(
            kinds
                .iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect(),
        ),
        _ => None,
    }
}

/// 命令名之间与派生名称的冲突：重复、组与命令同名、MCP 工具名重复、API 路径重复、组重复声明、组缺少说明。
fn check_conflicts(specs: &[CommandSpec], groups: &[Group], problems: &mut Vec<String>) {
    let mut names: Vec<&str> = Vec::new();
    let mut tools: Vec<(String, &str)> = Vec::new();
    let mut paths: Vec<(String, &str)> = Vec::new();
    for spec in specs {
        if names.contains(&spec.name) {
            problems.push(format!("命令名重复：{}", spec.name));
        }
        names.push(spec.name);
        if let Some(tool) = spec.mcp_tool() {
            if let Some((_, other)) = tools.iter().find(|(existing, _)| *existing == tool) {
                problems.push(format!("MCP 工具名 {tool} 冲突：{} 与 {other}", spec.name));
            }
            tools.push((tool, spec.name));
        }
        if let Some(path) = spec.api_path() {
            if let Some((_, other)) = paths.iter().find(|(existing, _)| *existing == path) {
                problems.push(format!(
                    "本地 API 路径 {path} 冲突：{} 与 {other}",
                    spec.name
                ));
            }
            paths.push((path, spec.name));
        }
    }
    // 单个词的命令不能与命令组同名，否则 `clairmap key` 既是命令又是命令组。
    for spec in specs {
        let segments = spec.segments();
        if segments.len() == 1
            && specs
                .iter()
                .any(|other| other.segments().len() == 2 && other.segments()[0] == segments[0])
        {
            problems.push(format!(
                "命令 {} 与命令组 {} 同名：既是命令又有子命令",
                spec.name, segments[0]
            ));
        }
    }
    let used: Vec<&str> = specs
        .iter()
        .filter(|spec| spec.segments().len() == 2)
        .map(|spec| spec.segments()[0])
        .collect();
    for noun in &used {
        if !groups.iter().any(|group| group.name == *noun) {
            problems.push(format!("命令组 {noun} 缺少说明（commands::groups）"));
        }
    }
    for (index, group) in groups.iter().enumerate() {
        if groups[..index]
            .iter()
            .any(|earlier| earlier.name == group.name)
        {
            problems.push(format!("命令组 {} 声明了两次", group.name));
        }
        if !used.contains(&group.name) {
            problems.push(format!("命令组 {} 下没有任何命令", group.name));
        }
        if group.summary.trim().is_empty() {
            problems.push(format!("命令组 {} 缺少说明", group.name));
        }
    }
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::system::{DoctorParams, DoctorReport, HelpParams, HelpText};

    use super::*;
    use crate::runtime::test_support::Env;

    /// 命令行的可选值与契约枚举同源（ARC-007）：`log query --via` 少列一个 `Via` 的取值（以后给 `Via` 加了值而 CLI 没跟上），
    /// 或多列一个契约里没有的值，注册表的检查都报出来；整个注册表的一致性由 `arc_007_registry_is_consistent` 守着。
    #[test]
    fn arc_007_validate_flags_choices_that_drift_from_the_schema_enum() {
        for drifted_choices in [
            &["cli", "gui", "mcp", "watch", "plugin", "sync"][..],
            &[
                "cli", "gui", "mcp", "watch", "plugin", "sync", "api", "telnet",
            ][..],
        ] {
            let mut spec = log::specs()
                .into_iter()
                .find(|spec| spec.name == "log.query")
                .expect("log.query");
            let args: Vec<ArgSpec> = spec
                .args
                .iter()
                .map(|arg| {
                    if arg.name == "via" {
                        ArgSpec {
                            choices: drifted_choices,
                            ..*arg
                        }
                    } else {
                        *arg
                    }
                })
                .collect();
            spec.args = Box::leak(args.into_boxed_slice());
            let problems = validate(std::slice::from_ref(&spec), log::GROUPS);
            assert!(
                problems
                    .iter()
                    .any(|problem| problem.contains("log.query 的参数 via 的可选值")),
                "{problems:?}"
            );
            assert!(
                !problems
                    .iter()
                    .any(|problem| problem.contains("参数 outcome")),
                "{problems:?}"
            );
        }
        // 当前的定义与契约一致。
        let current = log::specs();
        assert!(validate(&current, log::GROUPS).is_empty());
    }

    #[test]
    fn arc_007_pending_fields_reject_given_values_but_allow_defaults() {
        let fields = &["until", "tag"];
        for absent in [
            serde_json::json!({}),
            serde_json::json!({"until": null, "tag": []}),
            serde_json::json!({"until": false, "tag": ""}),
        ] {
            assert!(reject_pending_fields(&absent, fields).is_ok(), "{absent}");
        }
        for given in [
            serde_json::json!({"until": "none"}),
            serde_json::json!({"tag": ["含口令"]}),
        ] {
            let error = reject_pending_fields(&given, fields).expect_err("尚未开放");
            assert_eq!(error.code, ErrorCode::Usage);
            assert!(!error.message.contains("含口令"), "不回显值");
        }
    }

    #[test]
    fn arc_007_registry_is_consistent() {
        let problems = validate(registry(), groups());
        assert!(
            problems.is_empty(),
            "注册表有问题：\n{}",
            problems.join("\n")
        );
    }

    #[test]
    fn arc_007_every_command_has_examples_and_registered_types() {
        assert!(!registry().is_empty());
        for spec in registry() {
            assert!(!spec.examples.is_empty(), "命令 {} 缺少示例", spec.name);
            for what in [spec.params, spec.output] {
                let name = what.unwrap_or_else(|| panic!("命令 {} 有类型未登记", spec.name));
                assert!(
                    clairmap_contracts::registry()
                        .iter()
                        .any(|contract| contract.name == name),
                    "命令 {} 引用了未登记的契约 {name}",
                    spec.name
                );
            }
        }
    }

    #[test]
    fn arc_007_core_commands_are_registered_with_expected_shape() {
        let doctor = find("doctor").expect("doctor 已登记");
        assert_eq!(doctor.effect, Effect::ReadOnly);
        assert_eq!(doctor.scope, Scope::Global);
        assert_eq!(doctor.params, Some("cli.doctor-params"));
        assert_eq!(doctor.output, Some("cli.doctor-report"));
        assert_eq!(doctor.mcp_tool().as_deref(), Some("doctor"));
        assert_eq!(doctor.api_path().as_deref(), Some("/v1/doctor"));

        let key_path = find("key.path").expect("key.path 已登记");
        assert_eq!(key_path.cli_path(), "key path");
        assert_eq!(key_path.mcp_tool().as_deref(), Some("key_path"));
        assert_eq!(key_path.api_path().as_deref(), Some("/v1/key/path"));
        assert!(group_summary("key").is_some());

        let help = find("help").expect("help 已登记");
        assert!(!help.is_engine(), "help 只存在于 CLI");
        assert_eq!(help.mcp_tool(), None);
        assert_eq!(help.api_path(), None);
    }

    #[test]
    fn arc_007_overview_commands_fit_one_screen() {
        let mut ranks: Vec<u8> = registry().iter().filter_map(|spec| spec.overview).collect();
        let count = ranks.len();
        assert!(
            (1..=11).contains(&count),
            "常用命令 {count} 个，应为 1 至 11 个"
        );
        ranks.sort_unstable();
        ranks.dedup();
        assert_eq!(ranks.len(), count, "常用命令的次序不应重复");
    }

    /// 反例用的最小命令定义。
    fn sample(name: &'static str) -> CommandSpec {
        CommandSpec::engine(name, "示例命令", |_: &Engine, _: DoctorParams| {
            Ok(Reply::ok(HelpText {
                text: String::new(),
            }))
        })
        .examples(&[Example {
            note: "示例",
            command: "clairmap sample",
        }])
    }

    #[test]
    fn arc_007_validate_flags_conflicting_derived_names() {
        // 显式指定的 MCP 工具名与另一个命令派生出的名称相同。
        let mut clash = sample("other.thing");
        clash.mcp_name = Some("key_path");
        let key_path = sample("key.path");
        let problems = validate(
            &[key_path, clash],
            &[
                Group {
                    name: "key",
                    summary: "密钥",
                },
                Group {
                    name: "other",
                    summary: "其他",
                },
            ],
        );
        assert!(
            problems
                .iter()
                .any(|problem| problem.contains("MCP 工具名 key_path 冲突")),
            "{problems:?}"
        );
    }

    #[test]
    fn arc_007_validate_flags_duplicate_names_and_group_clashes() {
        let problems = validate(
            &[sample("key"), sample("key.path"), sample("key.path")],
            &[Group {
                name: "key",
                summary: "密钥",
            }],
        );
        let text = problems.join("\n");
        assert!(text.contains("命令名重复：key.path"), "{text}");
        assert!(text.contains("本地 API 路径 /v1/key/path 冲突"), "{text}");
        assert!(text.contains("与命令组 key 同名"), "{text}");
    }

    #[test]
    fn arc_007_validate_flags_a_group_declared_twice() {
        // 两个命令模块各声明了一个同名的组：完整帮助里会出现两次
        let group = Group {
            name: "key",
            summary: "密钥",
        };
        let problems = validate(&[sample("key.path")], &[group, group]);
        assert!(
            problems
                .iter()
                .any(|problem| problem.contains("命令组 key 声明了两次")),
            "{problems:?}"
        );
        let problems = validate(&[sample("key.path")], &[group]);
        assert!(
            problems
                .iter()
                .all(|problem| !problem.contains("声明了两次")),
            "{problems:?}"
        );
    }

    #[test]
    fn arc_007_groups_follow_the_order_of_their_first_command() {
        let group = |name: &'static str| Group {
            name,
            summary: "说明",
        };
        // 声明的先后与命令的先后不同时以命令为准；单个词的命令不算组；
        // 同名的组都留下（交给 validate 报）；声明了却没有命令的组排在最后
        let declared = [group("orphan"), group("b"), group("a"), group("b")];
        let specs = [sample("init"), sample("a.x"), sample("b.x"), sample("a.y")];
        let names: Vec<&str> = order_groups(&declared, &specs)
            .iter()
            .map(|group| group.name)
            .collect();
        assert_eq!(names, ["a", "b", "b", "orphan"]);
    }

    /// 已发布的命令组在完整帮助里的相对先后不变。
    ///
    /// 只查相对先后：新的组插在哪里都不用改这张表，所以它不是并行开发时的冲突点；
    /// 各命令模块在自己的测试里断言自己与相邻命令的先后。
    #[test]
    fn arc_007_published_groups_keep_their_relative_order() {
        const PUBLISHED: [&str; 15] = [
            "client", "project", "batch", "doc", "note", "parse", "extract", "mention", "rule",
            "dict", "password", "llm", "config", "log", "key",
        ];
        let names: Vec<&str> = groups().iter().map(|group| group.name).collect();
        let mut wanted = PUBLISHED.iter();
        let mut next = wanted.next();
        for name in &names {
            if next == Some(name) {
                next = wanted.next();
            }
        }
        assert_eq!(
            next, None,
            "已发布的命令组少了一个，或者先后变了：{names:?}"
        );
    }

    #[test]
    fn arc_007_validate_flags_bad_names_missing_examples_and_unknown_groups() {
        let mut no_example = sample("a.b");
        no_example.examples = &[];
        let bad = sample("Bad_Name");
        let problems = validate(&[no_example, bad], &[]);
        let text = problems.join("\n");
        assert!(text.contains("缺少示例"), "{text}");
        assert!(text.contains("不合规"), "{text}");
        assert!(text.contains("命令组 a 缺少说明"), "{text}");
    }

    #[test]
    fn arc_007_validate_flags_args_that_disagree_with_the_schema() {
        // DoctorParams 没有任何字段：多出的参数、位置参数类型不符都应被发现。
        let mut spec = sample("doctor");
        spec.examples = &[Example {
            note: "自检",
            command: "clairmap doctor",
        }];
        const BOGUS: &[ArgSpec] = &[ArgSpec::flag("bogus", "不存在的字段")];
        spec.args = BOGUS;
        let text = validate(&[spec], &[]).join("\n");
        assert!(text.contains("参数 bogus 不在参数类型"), "{text}");

        // HelpParams：topic 是数组、all 是布尔。把 topic 写成非 many 的字符串、all 写成必填选项，应被发现。
        let mut help = CommandSpec::adapter::<HelpParams, HelpText>("help", "帮助");
        help.examples = &[Example {
            note: "帮助",
            command: "clairmap help",
        }];
        const WRONG: &[ArgSpec] = &[
            ArgSpec::positional("topic", "命令", "要查看帮助的命令"),
            ArgSpec::option("all", "值", "完整帮助").required(),
        ];
        help.args = WRONG;
        let text = validate(&[help], &[]).join("\n");
        assert!(
            text.contains("参数 topic 在命令行是 string，Schema 中是 array"),
            "{text}"
        );
        assert!(
            text.contains("参数 all 在命令行是 string，Schema 中是 boolean"),
            "{text}"
        );
        assert!(text.contains("参数 all 的必填与 Schema 不一致"), "{text}");
    }

    #[test]
    fn arc_007_validate_flags_unregistered_types() {
        struct Unregistered;
        let spec = CommandSpec::new::<Unregistered, DoctorReport>(
            "doctor",
            "未登记参数类型",
            Handler::Adapter,
        )
        .examples(&[Example {
            note: "自检",
            command: "clairmap doctor",
        }]);
        let text = validate(&[spec], &[]).join("\n");
        assert!(
            text.contains("参数类型没有在 clairmap_contracts::registry() 登记"),
            "{text}"
        );
    }

    #[test]
    fn arc_007_run_command_rejects_bad_params_without_echoing_values() {
        let engine = Engine::new();
        let error = engine
            .run_command(
                "doctor",
                serde_json::json!({ "password": "hunter2-secret" }),
            )
            .expect_err("多余字段被拒绝");
        assert_eq!(error.code, ErrorCode::Usage);
        assert!(
            !error.message.contains("hunter2-secret"),
            "错误信息不得带出传入的值：{}",
            error.message
        );
    }

    #[test]
    fn arc_007_run_command_unknown_and_adapter_commands_are_usage_errors() {
        let engine = Engine::new();
        let unknown = engine
            .run_command("no.such", Value::Null)
            .expect_err("未知命令");
        assert_eq!(unknown.code, ErrorCode::Usage);
        let adapter = engine
            .run_command("help", Value::Null)
            .expect_err("适配层命令");
        assert_eq!(adapter.code, ErrorCode::Usage);
    }

    #[test]
    fn arc_007_run_command_accepts_null_params_for_commands_without_params() {
        let reply = Engine::new()
            .run_command("version", Value::Null)
            .expect("无参命令接受 null");
        assert_eq!(reply.data["product"], "clairmap");
        assert!(reply.error.is_none());
    }

    #[test]
    fn arc_007_validate_flags_write_commands_without_audit_declaration_or_sample() {
        let groups = [Group {
            name: "other",
            summary: "其他",
        }];
        let undeclared = sample("other.write").effect(Effect::Write);
        let text = validate(&[undeclared], &groups).join("\n");
        assert!(text.contains("没有声明审计动作"), "{text}");
        assert!(text.contains("必须提供一致性测试用的示例参数"), "{text}");

        let declared = sample("other.write")
            .effect(Effect::Write)
            .audit(&[AuditAction::Import])
            .sample(|_, _| Value::Null);
        let text = validate(&[declared], &groups).join("\n");
        assert!(!text.contains("没有声明审计动作"), "{text}");
        assert!(!text.contains("必须提供一致性测试用的示例参数"), "{text}");

        let conditional = CommandSpec::conditional_read::<DoctorParams, _>(
            "other.read",
            "条件写入的命令",
            |_| Ok(()),
            &[WriteWhen {
                matches: |_| true,
                audit: &[],
            }],
            |_, _| {
                Ok(Reply::ok(HelpText {
                    text: String::new(),
                }))
            },
        );
        let text = validate(&[conditional], &groups).join("\n");
        assert!(text.contains("条件写分支没有声明审计动作"), "{text}");
        assert!(text.contains("必须提供一致性测试用的示例参数"), "{text}");

        // 只读命令不要求声明；但有必填参数的命令必须能被测试执行。
        const REQUIRED: &[ArgSpec] = &[ArgSpec::option("bogus", "值", "必填").required()];
        let mut needs_args = sample("other.read");
        needs_args.args = REQUIRED;
        let text = validate(&[needs_args], &groups).join("\n");
        assert!(text.contains("必须提供一致性测试用的示例参数"), "{text}");
        assert!(!text.contains("没有声明审计动作"), "{text}");
    }

    #[test]
    fn arc_007_conditional_write_branches_are_independent() {
        use crate::modules::audit::{checkpoint::set_interval_for_tests, list_events};

        #[derive(serde::Deserialize)]
        #[serde(default, deny_unknown_fields)]
        #[derive(Default)]
        struct Params {
            reveal: bool,
            all_projects: bool,
        }
        let spec = CommandSpec::conditional_read::<Params, _>(
            "test.conditional",
            "可叠加的条件写入",
            |_| Ok(()),
            &[
                WriteWhen {
                    matches: |p| p.reveal,
                    audit: &[AuditAction::Reveal],
                },
                WriteWhen {
                    matches: |p| p.all_projects,
                    audit: &[AuditAction::ConfigChange],
                },
            ],
            |_, p| Ok(Reply::ok([p.reveal, p.all_projects])),
        );
        assert_eq!(
            spec.conditional_audit(),
            [&[AuditAction::Reveal][..], &[AuditAction::ConfigChange][..]]
        );
        let Handler::Engine(handler) = &spec.handler else {
            panic!("核心命令")
        };
        for (reveal, all_projects) in [(false, false), (false, true), (true, false), (true, true)] {
            let env = Env::new();
            let engine = env.engine();
            let runtime = engine.runtime().expect("建立有待补事件的全局链");
            let before = list_events(&runtime.global).expect("全局链").len();
            let _interval = set_interval_for_tests(1);
            let reply = (handler.dispatch)(
                &spec,
                &engine,
                serde_json::json!({
                    "reveal": reveal, "all_projects": all_projects
                }),
                Consent::None,
                &mut |_| {},
            )
            .expect("执行条件命令");
            assert_eq!(reply.data, serde_json::json!([reveal, all_projects]));
            let events = list_events(&runtime.global).expect("全局链");
            assert_eq!(events.len(), before + usize::from(reveal || all_projects));
            if reveal || all_projects {
                assert_eq!(events.last().expect("检查点").action, "checkpoint");
            }
        }
    }

    #[test]
    fn arc_007_validate_flags_scope_and_destructive_command_violations() {
        let groups = [Group {
            name: "other",
            summary: "其他",
        }];
        const WITH_PROJECT: &[ArgSpec] = &[ArgSpec::option("project", "项目", "项目覆盖")];
        const WITH_YES: &[ArgSpec] = &[ArgSpec::flag("yes", "确认")];

        // 项目作用域的命令必须有 --project。
        let no_project = sample("other.thing").scope(Scope::Project);
        let text = validate(&[no_project], &groups).join("\n");
        assert!(text.contains("缺少 --project"), "{text}");
        // 全局命令不应有 --project 选项。
        let mut global_with_project = sample("other.thing");
        global_with_project.args = WITH_PROJECT;
        let text = validate(&[global_with_project], &groups).join("\n");
        assert!(text.contains("不应有 --project 选项"), "{text}");
        // 位置参数 project（如 project use）不算。
        const POSITIONAL: &[ArgSpec] = &[ArgSpec::positional("project", "项目", "项目")];
        let mut positional = sample("other.thing");
        positional.args = POSITIONAL;
        let text = validate(&[positional], &groups).join("\n");
        assert!(!text.contains("--project"), "{text}");

        // 破坏性命令必须有 --yes 与确认文本；其他命令不得有。
        let destructive = sample("other.thing").effect(Effect::Destructive);
        let text = validate(&[destructive], &groups).join("\n");
        assert!(text.contains("缺少 --yes"), "{text}");
        assert!(text.contains("缺少确认文本"), "{text}");
        let mut plain_with_yes = sample("other.thing");
        plain_with_yes.args = WITH_YES;
        let text = validate(&[plain_with_yes], &groups).join("\n");
        assert!(text.contains("不应有 --yes"), "{text}");
        let confirm_on_write = sample("other.thing")
            .effect(Effect::Write)
            .confirm(|_, params| {
                Ok(Confirmation {
                    text: String::new(),
                    params: params.clone(),
                })
            });
        let text = validate(&[confirm_on_write], &groups).join("\n");
        assert!(text.contains("不应有确认文本"), "{text}");
    }

    #[test]
    fn arc_007_the_registry_has_project_and_config_groups_in_the_documented_order() {
        let names: Vec<&str> = registry().iter().map(|spec| spec.name).collect();
        let at = |name: &str| names.iter().position(|candidate| *candidate == name);
        assert!(at("init") < at("project.create"));
        assert!(at("project.delete") < at("config.get"));
        assert!(at("config.list") < at("doctor"));
        assert!(at("doctor") < at("help"));
        assert_eq!(
            registry()
                .iter()
                .filter(|spec| spec.name.starts_with("project."))
                .count(),
            11
        );
        assert_eq!(
            registry()
                .iter()
                .filter(|spec| spec.name.starts_with("config."))
                .count(),
            4
        );
    }

    #[test]
    fn arc_007_every_registered_write_command_declares_audit_actions_and_a_sample() {
        let writes: Vec<&CommandSpec> = registry()
            .iter()
            .filter(|spec| spec.is_engine() && spec.can_write())
            .collect();
        assert!(writes.iter().any(|spec| spec.name == "init"));
        for spec in writes {
            assert!(
                if spec.effect == Effect::ReadOnly {
                    spec.conditional_audit()
                        .iter()
                        .all(|branch| !branch.is_empty())
                } else {
                    !spec.audit.is_empty()
                },
                "写命令 {} 没有声明审计动作",
                spec.name
            );
            assert!(spec.sample.is_some(), "写命令 {} 没有示例参数", spec.name);
        }
    }

    /// 依赖沙箱的写命令（解析的消费运行）：测试二进制旁没有 worker 可执行文件时，命令以 `SANDBOX_UNAVAILABLE` 结束，
    /// 但沙箱拒绝之前已经记了一对 `parse` begin / failed 事件（规范第 14.2 节），审计链照样增加。清单写死：新增这类命令时同时改这里。
    const SANDBOX_DEPENDENT_WRITES: &[&str] = &["parse.run", "doc.reparse"];
    /// 它们在那种环境里允许的结果：沙箱不可用；`doc.reparse` 另允许“最新一代仍在排队”的冲突。
    const SANDBOX_DEPENDENT_CODES: &[ErrorCode] =
        &[ErrorCode::SandboxUnavailable, ErrorCode::Conflict];

    /// 切片 5 第 0 步冻结了定义、命令体还是占位的写命令：参数、输出与审计声明都已定下，命令体返回带空结果的 `INTERNAL`
    /// （“还没有实现”），占位自己先取项目的写会话并经写入口记一条 `failure` 事件。清单写死：接入实现后从这里删掉。
    /// 轨道 P 已接入 `password.add` / `password.remove`，清单现在是空的。
    const NOT_IMPLEMENTED_WRITES: &[&str] = &[];

    /// 要连模型服务的写命令（LLM-006）：测试环境里没有模型服务，示例配置指向回环的 discard 端口，`llm test` 以
    /// `CHECK_FAILED`（连不上）结束；连通探针的那次调用照样记 `llm_call` 审计事件，所以审计链仍然增长。
    const NETWORK_DEPENDENT_WRITES: &[&str] = &["llm.test", "qa.ask"];

    /// `password add` 的口令不经命令行参数（红线 8、LLM-001）：命令体只从引擎的一次性输入里取，所以一致性测试里
    /// 测试示例中的适配层：提交口令或模拟交互确认，走对应的生产入口。
    fn run_sample(
        spec: &CommandSpec,
        env: &Env,
        engine: &crate::Engine,
        params: Value,
    ) -> Result<CommandReply, CommandError> {
        if spec.name == "password.add" {
            env.engine()
                .with_password_input(zeroize::Zeroizing::new("示例口令".to_string()))
                .run_command(spec.name, params)
        } else if let Some(confirmation) = engine.human_confirmation(spec.name, &params)? {
            engine.run_command_confirmed_by_human(spec.name, confirmation.params)
        } else {
            engine.run_command(spec.name, params)
        }
    }

    /// ADR-0028 第 8 条的命令层保证：注册表里每条写命令，在临时目录里执行一次，审计事件都增加。
    /// 新增的写命令只要在定义里声明 `audit` 与 `sample`，就自动被这条测试覆盖。
    #[test]
    fn slow_ci_log_001_every_write_command_adds_audit_events() {
        for spec in registry()
            .iter()
            .filter(|spec| spec.is_engine() && spec.can_write())
        {
            let env = Env::new();
            let engine = env.engine();
            let scratch = env.root().join("scratch");
            std::fs::create_dir_all(&scratch).expect("建示例目录");
            let sample = spec.sample.expect("写命令有示例参数");

            // `init` 自己建立状态：执行前还没有任何审计链。其他写命令先初始化，再生成示例参数
            // （它可能经引擎准备好要处理的状态，如先建一个项目再删除它），最后比较事件数。
            let (before, params) = if spec.name == "init" {
                (Vec::new(), sample(&engine, &scratch))
            } else {
                engine.run_command("init", Value::Null).expect("先初始化");
                let params = sample(&engine, &scratch);
                (engine.runtime().expect("状态").audit_chain_counts(), params)
            };
            let sandbox_dependent = SANDBOX_DEPENDENT_WRITES.contains(&spec.name);
            let allowed_codes: &[ErrorCode] = if spec.name == "doc.reparse" {
                SANDBOX_DEPENDENT_CODES
            } else {
                &SANDBOX_DEPENDENT_CODES[..1]
            };
            let reply = run_sample(spec, &env, &engine, params)
                .unwrap_or_else(|error| panic!("写命令 {} 执行失败：{error}", spec.name));
            let placeholder = NOT_IMPLEMENTED_WRITES.contains(&spec.name);
            assert!(
                reply.error.is_none()
                    || (sandbox_dependent
                        && reply
                            .error
                            .as_ref()
                            .is_some_and(|error| allowed_codes.contains(&error.code)))
                    || (NETWORK_DEPENDENT_WRITES.contains(&spec.name)
                        && reply.error.as_ref().is_some_and(|error| matches!(
                            error.code,
                            ErrorCode::CheckFailed | ErrorCode::QaModelFailed
                        )))
                    || (placeholder
                        && reply
                            .error
                            .as_ref()
                            .is_some_and(|error| error.code == ErrorCode::Internal)),
                "{}：{:?}",
                spec.name,
                reply.error
            );
            let after = engine.runtime().expect("状态").audit_chain_counts();
            // 逐条链比较：至少有一条链的事件数增加了。删除项目会让它的项目链消失，所以不能只比总数。
            let grew = after.iter().any(|(scope, count)| {
                before
                    .iter()
                    .find(|(earlier, _)| earlier == scope)
                    .map_or(*count > 0, |(_, earlier)| count > earlier)
            });
            assert!(
                grew,
                "写命令 {} 执行后没有任何审计链增加事件（{before:?} → {after:?}），声明的动作：{:?}，条件动作：{:?}",
                spec.name,
                spec.audit,
                spec.conditional_audit()
            );
        }
    }

    /// PLT-005 的验收：需要状态的命令（含 `init`）在全新环境里首次运行即自动完成初始化，全程无需输入；
    /// 只读的诊断命令不创建、不修改任何文件，只报告 `NOT_INITIALIZED`。哪些命令算诊断命令是**写死的清单**
    /// （`doctor`、`key.path`、`version`，以及不需要全局状态的 `config.get`、`config.list`），
    /// 新增的命令若想不自动初始化，必须同时改这份清单与需求文档里的说明，不能悄悄漏过。
    #[test]
    fn slow_ci_plt_005_only_commands_declaring_needs_state_create_state() {
        let documented_diagnostics = [
            "doctor",
            "key.path",
            "version",
            "config.get",
            "config.list",
            "pipeline.status",
            "pipeline.failures",
        ];
        let mut declared: Vec<&str> = registry()
            .iter()
            .filter(|spec| spec.is_engine() && !spec.needs_state && spec.effect == Effect::ReadOnly)
            .map(|spec| spec.name)
            .collect();
        declared.sort_unstable();
        let mut documented = documented_diagnostics.to_vec();
        documented.sort_unstable();
        assert_eq!(
            declared, documented,
            "不自动初始化的只读命令必须恰是文档里列出的诊断命令"
        );
        // 第三类：不自动初始化、但会写入（ADR-0033 第 5 节第 6 条）。它们只写自己的对象（`key import` 只写密钥目录），
        // 不建立数据目录与全局状态；清单同样写死，新增时必须同时改需求与规范里的说明。
        let documented_writers_without_init = ["key.import"];
        let mut writers: Vec<&str> = registry()
            .iter()
            .filter(|spec| spec.is_engine() && !spec.needs_state && spec.effect != Effect::ReadOnly)
            .map(|spec| spec.name)
            .collect();
        writers.sort_unstable();
        assert_eq!(
            writers, documented_writers_without_init,
            "不自动初始化、但会写入的命令必须恰是文档里列出的那些"
        );
        let mut writers_run = 0;
        let mut diagnostics = 0;
        for spec in registry().iter().filter(|spec| spec.is_engine()) {
            let env = Env::new();
            let engine = env.engine();
            let scratch = env.root().join("scratch");
            std::fs::create_dir_all(&scratch).expect("建示例目录");
            let params = spec
                .sample
                .map_or(Value::Null, |sample| sample(&engine, &scratch));
            let result = run_sample(spec, &env, &engine, params);
            if spec.needs_state {
                // 依赖沙箱的命令在没有 worker 的测试环境里是带结果数据的失败（error 为 SANDBOX_UNAVAILABLE；
                // `doc.reparse` 在队列没被消费时是 CONFLICT：最新一代还在排队，不新建一代）；它照样加载了状态、完成了初始化。
                // 切片 5 第 0 步的占位命令带空结果、以 INTERNAL 失败，同样先加载了状态。
                match result {
                    Ok(reply)
                        if SANDBOX_DEPENDENT_WRITES.contains(&spec.name)
                            || NOT_IMPLEMENTED_WRITES.contains(&spec.name)
                            || spec.name == "password.list" =>
                    {
                        assert!(
                            reply.error.is_none()
                                || reply.error.as_ref().is_some_and(|error| {
                                    SANDBOX_DEPENDENT_CODES.contains(&error.code)
                                        || error.code == ErrorCode::Internal
                                }),
                            "{}：{:?}",
                            spec.name,
                            reply.error
                        )
                    }
                    // 刚初始化的是空图；详情使用合法但不存在的示例 ID。
                    Err(error)
                        if matches!(spec.name, "entity.show" | "relation.show" | "qa.cite") =>
                    {
                        assert_eq!(error.code, ErrorCode::NotFound, "{}：{error}", spec.name);
                    }
                    Ok(_) => {}
                    Err(error) => panic!("{} 应成功：{error}", spec.name),
                }
                assert!(
                    env.master_key_path().is_file()
                        && env.data_dir().join("client.json").is_file()
                        && env.data_dir().join("global.db").is_file(),
                    "{} 声明需要状态，首次运行后应已初始化",
                    spec.name
                );
            } else if spec.effect != Effect::ReadOnly {
                writers_run += 1;
                result.unwrap_or_else(|error| panic!("{} 应成功：{error}", spec.name));
                assert!(
                    !env.data_dir().exists(),
                    "{} 不自动初始化：不得建立数据目录（PLT-005）",
                    spec.name
                );
                assert!(
                    env.master_key_path().is_file(),
                    "{} 只写密钥目录里自己的对象",
                    spec.name
                );
            } else {
                diagnostics += 1;
                if matches!(spec.name, "pipeline.status" | "pipeline.failures") {
                    assert!(result.is_err(), "{} 须报告项目尚未初始化", spec.name);
                } else {
                    assert!(result.is_ok(), "{} 应有结果", spec.name);
                }
                assert!(
                    !env.key_dir().exists() && !env.data_dir().exists(),
                    "只读的诊断命令 {} 不得创建任何目录或文件（PLT-005）",
                    spec.name
                );
                assert!(engine.take_notices().is_empty());
            }
        }
        assert_eq!(
            diagnostics,
            documented_diagnostics.len(),
            "每个诊断命令都在全新环境里执行过"
        );
        assert_eq!(writers_run, documented_writers_without_init.len());
    }

    #[test]
    fn plt_005_diagnostics_and_state_commands_are_declared_as_documented() {
        for name in ["doctor", "key.path", "version", "config.get", "config.list"] {
            let spec = find(name).expect("已登记");
            assert!(!spec.needs_state, "{name} 是只读的诊断命令，不自动初始化");
            assert_eq!(spec.effect, Effect::ReadOnly);
        }
        let init = find("init").expect("已登记");
        assert!(init.needs_state);
        assert_eq!(init.effect, Effect::Write);
        assert_eq!(init.params, Some("cli.init-params"));
        assert_eq!(init.output, Some("cli.init-report"));
        // SEC-014：导出需要状态（自动初始化）；导入不自动初始化，但会写入。
        let export = find("key.export").expect("已登记");
        assert!(export.needs_state);
        assert_eq!(export.effect, Effect::Write);
        let import = find("key.import").expect("已登记");
        assert!(!import.needs_state);
        assert_eq!(import.effect, Effect::Write);
        assert_eq!(import.audit, [AuditAction::KeyImport]);
        let client_info = find("client.info").expect("已登记");
        assert!(client_info.needs_state);
        assert_eq!(client_info.effect, Effect::ReadOnly);
        assert_eq!(client_info.output, Some("cli.client-info"));
        assert_eq!(client_info.mcp_tool().as_deref(), Some("client_info"));
        assert_eq!(client_info.api_path().as_deref(), Some("/v1/client/info"));
        assert!(group_summary("client").is_some());
    }
}
