//! CLI 适配层（PLT-001、PLT-009、PLT-018、ARC-007）：解析参数，调用核心引擎，按 docs/specs/command-api.md 的约定输出。
//!
//! 命令、参数与示例全部来自核心引擎的命令注册表（`clairmap_core::commands`），本层不定义任何命令或参数：
//! [`tree`] 把注册表转成 clap 子命令树，[`help`] 用中文渲染帮助与错误提示，[`render`] 排版命令结果。
//! 本层不直接访问数据库、对象存储、加密实现或平台系统调用。

mod advice;
mod confirm;
mod help;
mod render;
mod render_read_as;
mod stdio;
mod tree;

use std::ffi::OsString;
use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use clairmap_contracts::cli::{CommandAdvice, Envelope, ErrorCode, ErrorInfo};
use clairmap_contracts::system::{HelpParams, HelpText};
use clairmap_core::commands::{self, CommandReply, CommandSpec, Handler};
use clairmap_core::text::{self, ReadLimitedError, Zeroizing};
use clairmap_core::{CommandError, Engine, PathOverrides, ProgressEvent, ProgressPhase};
use clairmap_platform::interrupt::{EXIT_CODE_INTERRUPT, Interrupt};
use clap::{ArgMatches, Command};
use serde_json::{Map, Value};

use crate::confirm::{Console, StdConsole};
use crate::stdio::{Io, Painter, StdIo};

/// 一次命令执行的结果。
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Output {
    code: u8,
    stdout: String,
    stderr: String,
}

impl Output {
    fn text(stdout: String) -> Self {
        Self {
            code: 0,
            stdout,
            stderr: String::new(),
        }
    }
}

fn main() -> ExitCode {
    // 进程加固必须在读取任何密钥之前、main 的第一件事（ADR-0026 第 6 条）；
    // 失败不阻止运行，由 doctor 读回报告。
    clairmap_core::harden_process();
    let output = match args_from(std::env::args_os()) {
        Ok(args) => run(&args),
        Err(output) => output,
    };
    ExitCode::from(emit(
        &output,
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    ))
}

/// 写出一次命令的输出，返回进程退出码。
///
/// 用 `io::Write` 写而不是 `print!`：读端提前关闭（`clairmap doc list | head`、`| less` 退出）时写入返回错误，`print!` 对此
/// panic，进程以 101 退出，退出码表里没有这个码，stderr 里还留下 panic 信息（CLI-04）。管道关闭（Unix 的 `EPIPE`，
/// Windows 的 `ERROR_NO_DATA` 与 `ERROR_BROKEN_PIPE`）是读的人不要了，不是命令失败：静默放弃这一路的输出，保持命令本来的退出码。
/// 其他写入错误（磁盘写满、没有权限）是真的出了问题：在 stderr 说一声（只说错误类别），原本成功的命令改为 `INTERNAL`。
fn emit(output: &Output, stdout: &mut dyn Write, stderr: &mut dyn Write) -> u8 {
    let failed = write_stream(stdout, &output.stdout)
        .into_iter()
        .chain(write_stream(stderr, &output.stderr))
        .next();
    let mut code = output.code;
    if let Some(kind) = failed {
        let _ = writeln!(stderr, "写出命令的输出失败（{kind}）");
        if code == 0 {
            code = ErrorCode::Internal.exit_code();
        }
    }
    code
}

/// 写一路输出并刷新：管道已关闭不算失败（`None`），其他错误返回它的类别。
fn write_stream(stream: &mut dyn Write, text: &str) -> Option<io::ErrorKind> {
    match stream
        .write_all(text.as_bytes())
        .and_then(|()| stream.flush())
    {
        Err(error) if !is_closed_pipe(&error) => Some(error.kind()),
        _ => None,
    }
}

/// 写入错误是不是管道的另一头已经关闭：`BrokenPipe`；Windows 上还有 `ERROR_BROKEN_PIPE`（109）与 `ERROR_NO_DATA`（232，
/// 对已关闭读端的管道写入）。
fn is_closed_pipe(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::BrokenPipe
        || (cfg!(windows) && matches!(error.raw_os_error(), Some(109 | 232)))
}

/// 命令行参数转成文本。不是合法 Unicode 的参数（Linux 上非 UTF-8 的字节、Windows 上孤立的代理项）以 `USAGE` 失败，
/// **不做有损转换**：悄悄把它们换成 U+FFFD，`init` 就会在一个被改写了名字的新目录里创建主密钥与数据，
/// 之后用原来的路径永远对不上（PLT-005、PLT-007）。错误只说明是第几个参数，不回显内容。
pub(crate) fn args_from(
    os_args: impl IntoIterator<Item = OsString>,
) -> Result<Vec<String>, Output> {
    let mut args = Vec::new();
    for (position, arg) in os_args.into_iter().enumerate() {
        match arg.into_string() {
            Ok(text) => args.push(text),
            Err(_) => {
                let json = args.iter().skip(1).any(|arg| arg == "--json");
                return Err(usage_error(
                    &help::Hint {
                        message: format!(
                            "第 {position} 个命令行参数不是合法的 Unicode 文本，无法处理（不会把它改写成别的内容再继续）。"
                        ),
                        guidance: "请改用合法的 UTF-8 路径或文本（例如把目录改个名字，或在 UTF-8 的终端里输入）后重新运行。\n"
                            .to_string(),
                    },
                    json,
                ));
            }
        }
    }
    Ok(args)
}

/// 解析并执行一次命令。`args[0]` 为程序名。破坏性命令在真实的终端里交互确认。
pub(crate) fn run(args: &[String]) -> Output {
    run_with_io(args, &StdConsole, &StdIo)
}

/// 同 [`run`]，但终端由调用方给出：测试用脚本化的终端，不依赖测试进程的 stdin。标准输入与进度走真实的标准流。
#[cfg(test)]
pub(crate) fn run_with(args: &[String], console: &dyn Console) -> Output {
    run_with_io(args, console, &StdIo)
}

/// 同 [`run_with`]，标准输入与进度显示也由调用方给出（[`stdio::Io`]）。
pub(crate) fn run_with_io(args: &[String], console: &dyn Console, io: &dyn Io) -> Output {
    let json = args.iter().skip(1).any(|arg| arg == "--json");
    let mut root = tree::build();
    if let Some((path, full)) = help::requested(&root, args) {
        return help_output(help::render(&root, &path, full), json);
    }
    match root.try_get_matches_from_mut(args.iter().cloned()) {
        Ok(matches) => execute(&root, &matches, json, &Terminal { console, io }),
        Err(error) => {
            let mut hint = help::explain_error(&root, args, &error);
            let path = help::command_path(&root, args);
            if path == ["search", "text"] || path == ["search", "project-text"] {
                hint.message =
                    "检索参数无效（已省略输入）；用法示例：clairmap search text 密码。".into();
            } else if path.first().is_some_and(|group| group == "qa") {
                hint.message = "问答参数无效（已省略输入）。".into();
            } else if path == ["search", "filter"]
                || path == ["search", "query"]
                || path == ["doc", "locate"]
            {
                hint.message = "选择器参数无效（已省略输入）；请查看命令帮助。".into();
            }
            usage_error(&hint, json)
        }
    }
}

/// 命令行与用户之间的全部通道：提问（[`Console`]）、标准输入与进度显示（[`Io`]）。
struct Terminal<'a> {
    console: &'a dyn Console,
    io: &'a dyn Io,
}

fn execute(root: &Command, matches: &ArgMatches, json: bool, terminal: &Terminal<'_>) -> Output {
    let engine = Engine::with_overrides(PathOverrides::from_options(&|name| {
        matches.get_one::<String>(name).cloned()
    }));
    // 本 crate 的进程内测试（`run_with` 一族）不受开发机或 CI 上设置的 `CLAIRMAP_…` 变量影响（ARC-013）。
    // `without_clairmap_env` 只在测试构建里有（开发依赖启用 clairmap-core 的 `test-support` 特性），发布的二进制里没有这个接口。
    #[cfg(test)]
    let engine = engine.without_clairmap_env();
    if matches.get_flag("show_version") {
        return version_flag(&engine, json);
    }
    let (name, leaf) = tree::selected(matches);
    if name.is_empty() {
        return if json {
            usage_error(
                &help::Hint {
                    message: "缺少命令。".to_string(),
                    guidance: "运行 clairmap help --all 查看全部命令。\n".to_string(),
                },
                true,
            )
        } else {
            Output::text(help::overview())
        };
    }
    let Some(spec) = commands::find(&name) else {
        return error_output(
            &CommandError::new(ErrorCode::Internal, format!("命令 {name} 不在注册表中")),
            json,
        );
    };
    let quiet = matches.get_flag("quiet");
    match &spec.handler {
        Handler::Engine(_) => {
            // 长操作在 stderr 是终端且没有 --quiet 时显示进度。
            let long_operation = matches!(
                spec.name,
                "import"
                    | "note.add"
                    | "note.edit"
                    | "parse.run"
                    | "doc.reparse"
                    | "doc.reparse-changed"
                    | "password.add"
                    | "pipeline.run"
                    | "extract.run"
                    | "llm.test"
                    | "llm.run"
                    | "llm.queue-resume"
            );
            let painter = if quiet || !long_operation {
                None
            } else {
                terminal.io.painter()
            };
            let engine = match &painter {
                Some(painter) => {
                    engine.with_progress(progress_sink(Arc::clone(painter), spec.name))
                }
                None => engine,
            };
            // Ctrl-C：只为核心支持中断的命令安装处理（见 INTERRUPTIBLE），把标志经引擎交给核心。
            let interrupt = if INTERRUPTIBLE.contains(&spec.name) {
                terminal.io.interrupt()
            } else {
                None
            };
            let engine = match &interrupt {
                Some(interrupt) => engine.with_interrupt(interrupt.flag()),
                None => engine,
            };
            let context = Context {
                json,
                quiet,
                terminal,
                painter: painter.as_deref(),
                interrupt,
            };
            engine_command(engine, spec, leaf, &context)
        }
        Handler::Adapter => adapter_command(&engine, root, spec, leaf, json),
    }
}

/// 一次命令执行的呈现环境。
struct Context<'a> {
    /// `--json`：输出 JSON 信封。
    json: bool,
    /// `--quiet`：关闭进度、下一步建议与非错误提示（主密钥提示与错误信息照常）。
    quiet: bool,
    /// 提问、标准输入与进度显示。
    terminal: &'a Terminal<'a>,
    /// 本次命令的进度画笔（没有就不显示进度）。
    painter: Option<&'a dyn Painter>,
    /// 本次命令的中断源（只有 [`INTERRUPTIBLE`] 里的命令有）。
    interrupt: Option<Interrupt>,
}

/// 安装 Ctrl-C 处理的命令：第一次 Ctrl-C 只置中断标志（经 `Engine::with_interrupt` 交给核心）。流水线在批间停，
/// 其他命令各按自己的提交边界收尾。结果照常输出，退出码 130（见 [`engine_command`]）。
/// 第二次 Ctrl-C 立即以 130 结束进程（`clairmap_platform::interrupt`）。
///
/// `import`、`note.add`、`parse.run`、`doc.reparse` 的导入与解析
/// 还没有中断机制，给它们装上处理的话第一次 Ctrl-C 什么也停不下、要按两次才退出，反而更糟；所以不装，Ctrl-C 仍直接
/// 结束进程（崩溃路径：导入重跑即续导，解析与抽取的任务由下次启动的恢复放回队列）。
const INTERRUPTIBLE: &[&str] = &[
    "extract.run",
    "search.index-run",
    "llm.test",
    "qa.ask",
    "pipeline.run",
    "finding.run",
];

/// 第一次 Ctrl-C 之后在 stderr 提示一次（信号处理函数里不能打印，由 [`watch_interrupt`] 的轮询线程打印）。
const INTERRUPT_NOTICE: &str =
    "收到中断：正在收尾，进行中的文档不提交，其余任务留在队列里；再按一次 Ctrl-C 立即退出。";
const LLM_TEST_INTERRUPT_NOTICE: &str = "收到中断：正在结束模型测试；再按一次 Ctrl-C 立即退出。";

/// 执行 `run`；有中断源时另起一个线程每 100 毫秒看一次标志，第一次看到置起时提示一次
/// （有进度画笔时经画笔，免得与刷新行混在一起；没有时直接写 stderr）。`--quiet` 也提示：不提示的话程序看起来像是没理会
/// Ctrl-C。`run` 结束后立即叫醒并收回轮询线程。
fn watch_interrupt<T>(context: &Context<'_>, command: &str, run: impl FnOnce() -> T) -> T {
    let Some(interrupt) = &context.interrupt else {
        return run();
    };
    let notice = match command {
        "llm.test" => LLM_TEST_INTERRUPT_NOTICE,
        "pipeline.run" | "finding.run" => "收到中断：当前批结束后停止；再按一次 Ctrl-C 立即退出。",
        "qa.ask" => "收到中断：正在结束本轮问答；再按一次 Ctrl-C 立即退出。",
        _ => INTERRUPT_NOTICE,
    };
    let painter = context.painter;
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let watcher = scope.spawn(|| {
            let mut told = false;
            loop {
                // 先看标志再看是否结束：命令开始前就已置起的中断也提示一次。
                if !told && interrupt.requested() {
                    told = true;
                    match painter {
                        Some(painter) => painter.line(notice),
                        None => {
                            let _ = writeln!(io::stderr(), "{notice}");
                        }
                    }
                }
                if done.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::park_timeout(std::time::Duration::from_millis(100));
            }
        });
        let result = run();
        done.store(true, Ordering::SeqCst);
        watcher.thread().unpark();
        result
    })
}

/// 第一个进度事件到来时提示一次的那句话：`import` 从导入开始（随时可中断，重跑即续导）；其余长操作（`note add`、
/// `parse run`、`doc.reparse`）从解析阶段开始（随时可中断，已完成的保留、其余回到队列）。
fn progress_start_hint(command: &str) -> &'static str {
    match command {
        "import" => render::PROGRESS_START_HINT,
        "extract.run" => render::EXTRACT_START_HINT,
        "pipeline.run" => "流水线已开始。按 Ctrl-C 会在当前批结束后停止，可用同一命令续跑。",
        "llm.test" => "模型测试已开始。可以随时中断（Ctrl-C）。",
        "llm.run" | "llm.queue-resume" => render::LLM_START_HINT,
        _ => render::PARSE_START_HINT,
    }
}

/// 进度回调：把核心的进度事件刷到画笔上。第一个事件到来时提示一次 `start_hint`（“可随时中断”，见
/// [`progress_start_hint`]）；续导事件（`Resuming`）呈现为“继续上次中断的批次”，其余事件刷新同一行。事件只有计数，
/// 没有路径与名称。
fn progress_sink(
    painter: Arc<dyn Painter>,
    command: &str,
) -> impl Fn(ProgressEvent) + Send + Sync + 'static {
    let start_hint = progress_start_hint(command);
    let model_test = command == "llm.test";
    let started = AtomicBool::new(false);
    move |event| {
        if !started.swap(true, Ordering::Relaxed) {
            painter.line(start_hint);
        }
        match event.phase {
            ProgressPhase::Resuming { done } => painter.line(&render::resume_line(done)),
            ProgressPhase::Analyzing { total, .. } if model_test => painter.refresh(&format!(
                "正在测试模型：已完成 {} / {} 项探针",
                event.completed, total
            )),
            _ => painter.refresh(&render::progress_line(&event)),
        }
    }
}

/// 由核心引擎执行的命令：参数转成 JSON，结果按 `--json` 输出信封或渲染文本。
///
/// 破坏性命令先确认（[`confirm::confirm_destructive`]）：带 `--yes` 直接执行；有交互终端时显示将要发生什么并询问；
/// 没有终端又没有 `--yes` 以 `USAGE` 失败，什么都不做。适配层不得代为确认的调用（[`confirm::confirm_by_human`]）
/// 只在交互终端里由人确认，确认后经 `Engine::run_command_confirmed_by_human` 执行。
///
/// 引擎的一次性提示（如新生成了主密钥，提示它的位置与备份建议）只写 stderr，`--json` 时也一样，
/// 不污染 stdout 的 JSON；命令失败时同样要给出，因为初始化可能已经完成。`--quiet` 不关闭它们：
/// 主密钥的位置与备份建议是用户必须看到的。
fn engine_command(
    engine: Engine,
    spec: &CommandSpec,
    leaf: &ArgMatches,
    context: &Context<'_>,
) -> Output {
    let mut params = tree::params_of(spec, leaf);
    // `password add`：口令由适配层读入（交互终端里无回显，或 `--stdin` 读一行），经引擎的一次性输入交给核心；
    // 命令行参数里没有口令（红线 8、LLM-001）。读不到就以 USAGE 失败，命令不执行。
    let engine = if spec.name == "password.add" {
        let from_stdin = params.get("stdin").and_then(Value::as_bool) == Some(true);
        match read_password_input(context, from_stdin) {
            Ok(secret) => engine.with_password_input(secret),
            Err(error) => {
                if let Some(painter) = context.painter {
                    painter.finish();
                }
                return error_output(&error, context.json);
            }
        }
    } else if matches!(spec.name, "search.text" | "search.filter")
        && params.get("stdin").and_then(Value::as_bool) == Some(true)
        && params.get("query").is_none()
    {
        match render::search::read_query(context.terminal.io) {
            Ok(query) => engine.with_password_input(query),
            Err(error) => return error_output(&error, context.json),
        }
    } else if spec.name == "llm.config-add" {
        // `llm config-add`：API Key 只从标准输入（`--api-key-stdin`）或环境变量（`--api-key-env <变量名>`）读，不经命令行
        // 参数（LLM-001）。两者都没给就是没有 Key；两者都给由核心以 USAGE 拒绝。
        let from_stdin = params.get("api_key_stdin").and_then(Value::as_bool) == Some(true);
        let from_env = params
            .get("api_key_env")
            .and_then(Value::as_str)
            .map(str::to_string);
        match read_api_key(context, from_stdin, from_env.as_deref()) {
            Ok(Some(secret)) => engine.with_password_input(secret),
            Ok(None) => engine,
            Err(error) => {
                if let Some(painter) = context.painter {
                    painter.finish();
                }
                return error_output(&error, context.json);
            }
        }
    } else {
        engine
    };
    // 解析的交互钩子（长树确认与结束前的口令提示，ADR-0036 D62 第 3 点、D63 第 5 点）：只在交互终端里、没有 `--json` /
    // `--quiet` 时接上；其余情形不接，核心按配置键 `parse.on_long_tree` 用非交互的实现（不问口令）。
    let engine = if confirm::attach_parse_prompts(
        context.json,
        context.quiet,
        context.terminal.console.interactive(),
    ) {
        engine.with_parse_prompts(std::sync::Arc::new(confirm::TerminalPrompts))
    } else {
        engine
    };
    let engine = &engine;
    // 影响呈现的参数现在取出（只取有没有）：参数随后移交给引擎，笔记正文不再多复制一份。
    let mut invocation = render::Invocation::of(spec.name, &params);
    let search_mask_probe = (!context.json && spec.name == "search.project-text").then(|| {
        serde_json::json!({
            "query": params["query"].as_str().and_then(|query| query.split_whitespace().next()),
            "doc": params["document"],
            "limit": 1,
        })
    });
    let mut hints = Vec::new();
    let console = context.terminal.console;
    let qa_ask = spec.name == "qa.ask";
    let qa_from_stdin = qa_ask && params["stdin"] == true;
    let split_confirmation = qa_ask || spec.name == "finding.export";
    let can_prompt_split =
        split_confirmation && !context.json && !context.quiet && console.interactive();
    let mut preview_error = None;
    let mut preview_closed = false;
    let mut preview_started = false;
    let mut notice_advice = Vec::new();
    let result = match prepare_input(spec, &mut params, context, &mut hints)
        .and_then(|()| confirm::confirm_by_human(engine, spec, &mut params, console))
        .and_then(|human| {
            // 人已亲自确认的调用不再走 `--yes` 的确认关卡（破坏性命令的 yes 已在确认时补上）。
            if !human {
                confirm::confirm_destructive(engine, spec, &mut params, console)?;
            }
            Ok(human)
        }) {
        Ok(true) => watch_interrupt(context, spec.name, || {
            engine.run_command_confirmed_by_human(spec.name, params)
        }),
        Ok(false) => {
            let batch_reparse =
                spec.name == "doc.reparse-changed" && params["include_registered"] == true;
            let mut reparse = ((spec.name == "doc.reparse" || batch_reparse)
                && !context.json
                && !context.quiet
                && console.interactive())
            .then(|| params.clone());
            let retry = (can_prompt_split && params["current"] != true).then(|| params.clone());
            let mut execute = |params| {
                watch_interrupt(context, spec.name, || {
                    if spec.name != "qa.ask" {
                        return engine.run_command(spec.name, params);
                    }
                    engine.run_command_with_qa_stream(spec.name, params, |event| {
                        if let Some(painter) = context.painter
                            && let Some(text) = render::qa::progress(&event)
                        {
                            painter.refresh(&text);
                        }
                        if !context.json
                            && !preview_closed
                            && let Some(text) = render::qa::preview(&event, &mut preview_started)
                            && let Err(error) = context.terminal.io.write_preview(&text)
                        {
                            preview_closed = true;
                            if !is_closed_pipe(&error) {
                                preview_error = Some(error.kind());
                            }
                        }
                    })
                })
            };
            let result = execute(params);
            if let (Err(error), Some(mut params)) = (&result, retry)
                && confirm::confirm_split_current(console, error, &mut params)
            {
                notice_advice.extend(engine.take_advice().into_iter().filter(|item| {
                    item.code == clairmap_contracts::llm_cmd::MODEL_DICTIONARY_UPGRADE_ADVICE
                }));
                engine.take_notices();
                execute(params)
            } else if let Some(params) = &mut reparse {
                let mut result = result;
                loop {
                    let question = result
                        .as_ref()
                        .ok()
                        .filter(|reply| reply.error.is_some())
                        .and_then(|reply| {
                            if batch_reparse {
                                let page: clairmap_contracts::reparse_changed::ReparseChanged = serde_json::from_value(reply.data.clone()).ok()?;
                                let code = page.confirmation.clone()?;
                                let mut text = render::reparse_changed::registered_page(&page);
                                let mut offset = page.offset.saturating_add(page.limit);
                                if page.offset != 0 {
                                    return None;
                                }
                                while u64::from(offset) < page.summary.with_registered.documents {
                                    let reply = engine.run_command("doc.reparse-changed", serde_json::json!({
                                        "preview": true, "project": page.project, "offset": offset, "limit": page.limit
                                    })).ok()?;
                                    let more: clairmap_contracts::reparse_changed::ReparseChanged = serde_json::from_value(reply.data).ok()?;
                                    if more.confirmation.as_ref() != Some(&code) || more.registered.is_empty() {
                                        return None;
                                    }
                                    text.push_str(&render::reparse_changed::registered_page(&more));
                                    offset = offset.saturating_add(page.limit);
                                }
                                Some((text, code))
                            } else {
                                render::registered_question(&reply.data)
                            }
                        });
                    let Some((list, code)) = question else {
                        break result;
                    };
                    if let Err(error) = confirm::confirm_registered(console, &list, &code, params) {
                        break Err(error);
                    }
                    result = execute(params.clone());
                }
            } else {
                result
            }
        }
        Err(error) => Err(error),
    };
    if let Some(painter) = context.painter {
        painter.finish();
    }
    notice_advice.extend(engine.take_advice());
    let notices = engine.take_notices();
    let status = spec.effect == clairmap_core::commands::Effect::ReadOnly
        && (spec.name.ends_with(".status")
            || matches!(
                spec.name,
                "project.stats" | "client.info" | "search.index-status"
            ));
    let mut output = match result {
        Ok(mut reply) => {
            if qa_ask && let Some(error) = &mut reply.error {
                advice::explain_split_retry(error.code, error.advice.as_deref_mut(), qa_from_stdin);
            }
            if let Some(mut probe) = search_mask_probe
                && let Some(project) = render::search::window_limited_project(&reply.data)
            {
                // 项目全文交付原值，覆盖状态里的 masked 恒为 false。用同项目的只读检索确认后续命令的遮挡状态。
                probe["project"] = Value::from(project);
                invocation.project_text_follow_up_mask = engine
                    .run_command("search.text", probe)
                    .ok()
                    .and_then(|reply| render::search::single_project_mask(&reply.data))
                    .unwrap_or(true);
            }
            let qa_cancelled = spec.name == "qa.ask" && reply.data["status"] == "cancelled";
            let project_mask_override = !context.json
                && spec.name == "config.get"
                && reply.error.is_none()
                && reply.data["key"] == "display.mask_secrets"
                && engine.current_project_has_mask_setting();
            let interrupted = reply.error.is_none()
                && (reply.data.get("interrupted").and_then(Value::as_bool) == Some(true)
                    || qa_cancelled);
            let mut output = reply_output(
                spec,
                reply,
                context.json,
                context.quiet,
                invocation,
                &notice_advice,
            );
            if project_mask_override {
                output.stdout.push_str("当前项目设置了 display.mask_secrets。运行 clairmap project show 查看项目层的设置。\n");
            }
            // 被 Ctrl-C 中断、优雅收尾的运行：结果照常输出（`--json` 的信封仍是 ok，`data.interrupted` 为真），退出码按 shell
            // 的约定是 130（128 + SIGINT；Unix 上由 SIGTERM 触发时是 143）。错误码表（command-api.md 第 3 节）里没有中断：
            // 它不是命令失败，而是用户叫停；脚本据退出码就能知道还有任务留在队列里。
            if interrupted
                && let Some(code) = context
                    .interrupt
                    .as_ref()
                    .and_then(Interrupt::exit_code)
                    .or(qa_cancelled.then_some(EXIT_CODE_INTERRUPT))
            {
                output.code = code;
            }
            output
        }
        Err(mut error) => {
            if split_confirmation && !can_prompt_split {
                advice::explain_split_retry(error.code, error.advice.as_deref_mut(), qa_from_stdin);
            }
            error_output_with_advice(&error, context.json, &notice_advice)
        }
    };
    // JSON 保留结构化警告。文本模式下把高吞吐警告集中到状态和交互终端。
    let mut stderr = String::new();
    if !context.json && !context.quiet && (status || context.terminal.io.stderr_is_terminal()) {
        stderr.extend(
            notice_advice
                .iter()
                .filter(|item| {
                    item.code == "HIGH_THROUGHPUT_ENV"
                        || (!status && item.code == "HIGH_THROUGHPUT_ON")
                })
                .map(|item| format!("{}\n", advice::text(item))),
        );
    }
    stderr.extend(notices.iter().map(|notice| format!("{notice}\n")));
    stderr.extend(
        notice_advice
            .iter()
            .filter(|item| match item.code.as_str() {
                "HIGH_THROUGHPUT_ON" | "HIGH_THROUGHPUT_ENV" => false,
                clairmap_contracts::llm_cmd::MODEL_DICTIONARY_UPGRADE_ADVICE => !context.json,
                _ => true,
            })
            .map(|item| format!("{}\n", advice::text(item))),
    );
    if status && !context.json {
        for item in notice_advice
            .iter()
            .filter(|item| item.code == "HIGH_THROUGHPUT_ON")
        {
            output.stdout.push_str(&format!("{}\n", item.message));
        }
    }
    if !context.quiet {
        stderr.extend(hints.iter().map(|hint| format!("{hint}\n")));
    }
    if let Some(kind) = preview_error {
        stderr.push_str(&format!("写出问答预览失败（{kind}）\n"));
        if output.code == 0 {
            output.code = ErrorCode::Internal.exit_code();
        }
    }
    stderr.push_str(&output.stderr);
    output.stderr = stderr;
    output
}

// ---------------------------------------------------------------------------------------------
// 命令的输入（`note add` 的标准输入与逐行输入、`password add` 的口令）
// ---------------------------------------------------------------------------------------------

/// 读入 `password add` 的口令（ADR-0036 D63 第 4 点）：`--stdin` 时从标准输入读一行；否则要求交互终端（标准输入与标准错误
/// 都是终端）并**无回显**读一行，没有终端就以 `USAGE` 失败（不会等一个用户没打算给的口令）。
///
/// 口令只去掉行尾的换行与回车，其余空白保留。空行、超过 256 字节、不是合法 UTF-8 都以 `USAGE` 失败，错误信息不含口令。
/// 返回的口令在 `Zeroizing` 里，经 [`Engine::with_password_input`] 交给核心。
/// `llm config-add` 的 API Key：`--api-key-stdin` 从标准输入读一行，`--api-key-env` 读该环境变量。两个都给时不读，交给
/// 核心按 USAGE 拒绝；都没给返回 `None`。Key 只经引擎的一次性输入交给核心，不进日志、不回显。
fn read_api_key(
    context: &Context<'_>,
    from_stdin: bool,
    from_env: Option<&str>,
) -> Result<Option<Zeroizing<String>>, CommandError> {
    const MAX: usize = 4096;
    let raw: Zeroizing<String> = match (from_stdin, from_env) {
        (true, Some(_)) | (false, None) => return Ok(None),
        (true, None) => match context.terminal.io.read_stdin_line(MAX) {
            Ok(Some(mut line)) => {
                let text = String::from_utf8(std::mem::take(&mut *line)).map_err(|error| {
                    // 不合法的字节也是 Key 的一部分：清零后再丢弃。
                    drop(Zeroizing::new(error.into_bytes()));
                    CommandError::usage("API Key 不是合法的 UTF-8 文本")
                })?;
                Zeroizing::new(text)
            }
            Ok(None) => return Err(CommandError::usage("标准输入里没有读到 API Key")),
            Err(ReadLimitedError::TooLarge { .. }) => {
                return Err(CommandError::usage(format!("API Key 超过 {MAX} 字节")));
            }
            Err(ReadLimitedError::Io { .. }) => {
                return Err(CommandError::new(ErrorCode::Internal, "读取标准输入失败"));
            }
        },
        (false, Some(name)) => match std::env::var(name) {
            Ok(value) => Zeroizing::new(value),
            Err(_) => {
                return Err(CommandError::usage("指定的环境变量不存在或不是合法的文本")
                    .with_hint("先在当前终端里设置该环境变量，再运行这条命令"));
            }
        },
    };
    let key = raw.trim();
    if key.is_empty() {
        return Err(CommandError::usage("API Key 不能为空"));
    }
    if key.len() > MAX {
        return Err(CommandError::usage(format!("API Key 超过 {MAX} 字节")));
    }
    Ok(Some(Zeroizing::new(key.to_string())))
}

fn read_password_input(
    context: &Context<'_>,
    from_stdin: bool,
) -> Result<Zeroizing<String>, CommandError> {
    let max = clairmap_contracts::worker::PASSWORD_MAX_BYTES;
    let mut bytes: Zeroizing<Vec<u8>> = if from_stdin {
        match context.terminal.io.read_stdin_line(max) {
            Ok(Some(line)) => line,
            Ok(None) => {
                return Err(CommandError::usage("标准输入里没有读到口令"));
            }
            Err(ReadLimitedError::TooLarge { .. }) => {
                return Err(CommandError::usage(format!("口令超过 {max} 字节")));
            }
            Err(ReadLimitedError::Io { .. }) => {
                return Err(CommandError::new(ErrorCode::Internal, "读取标准输入失败"));
            }
        }
    } else {
        if !context.terminal.console.interactive() {
            return Err(CommandError::usage(
                "没有交互终端，口令不能无回显地读入；口令也不经命令行参数传入",
            )
            .with_hint("加上 --stdin，从标准输入读一行作为口令"));
        }
        match context.terminal.console.ask_secret("口令（不回显）：") {
            Ok(Some(secret)) => return Ok(secret),
            Ok(None) => return Err(CommandError::usage("没有读到口令（输入结束）")),
            Err(_) => return Err(terminal_read_failed()),
        }
    };
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
    }
    if bytes.is_empty() {
        return Err(CommandError::usage("口令不能为空"));
    }
    if bytes.len() > max {
        return Err(CommandError::usage(format!("口令超过 {max} 字节")));
    }
    String::from_utf8(std::mem::take(&mut *bytes))
        .map(Zeroizing::new)
        .map_err(|_| CommandError::usage("口令不是合法的 UTF-8 文本"))
}

/// 笔记正文的字节上限：与核心的 `NOTE_MAX_BYTES` 一致（测试核对）。
const NOTE_MAX_BYTES: usize = text::NOTE_INPUT_MAX_BYTES;

/// 执行命令之前适配层负责的输入：目前只有 `note add`。`hints` 收集写 stderr 的非错误提示。
fn prepare_input(
    spec: &CommandSpec,
    params: &mut Value,
    context: &Context<'_>,
    hints: &mut Vec<String>,
) -> Result<(), CommandError> {
    if spec.name == "qa.ask" {
        return render::qa::prepare(params, context.terminal);
    }
    if !matches!(spec.name, "note.add" | "note.edit") {
        return Ok(());
    }
    let Some(object) = params.as_object_mut() else {
        return Ok(());
    };
    let text = object.get("text").and_then(Value::as_str);
    let clipboard = object.get("from_clipboard").and_then(Value::as_bool) == Some(true);
    let interactive = context.terminal.console.interactive();
    match (text, clipboard) {
        // 两个输入源：交给核心报“只能给一个”，不读标准输入。
        (Some(_), true) => Ok(()),
        // `--text -`：读标准输入；stdin 与 stderr 都是终端时是逐行输入，不是盲等。
        (Some("-"), false) if interactive => type_note(object, context),
        (Some("-"), false) => read_note_from_stdin(object, context, hints),
        (None, false) if interactive => type_note(object, context),
        // 其余：给了正文，或剪贴板，或什么都没给也没有终端（核心以 USAGE 提示三种输入方式）。
        _ => Ok(()),
    }
}

fn note_too_large() -> CommandError {
    CommandError::usage(format!(
        "笔记超过 {} MiB 的上限",
        NOTE_MAX_BYTES / (1024 * 1024)
    ))
    .with_hint("较大的文本请先存成文件，再用 clairmap import 导入")
}

/// `--text -`：有界读取标准输入，按 BOM 与 UTF-8 解码，失败时回退 GB18030 并在 stderr 提示所用编码。
fn read_note_from_stdin(
    object: &mut Map<String, Value>,
    context: &Context<'_>,
    hints: &mut Vec<String>,
) -> Result<(), CommandError> {
    let bytes = context
        .terminal
        .io
        .read_stdin(NOTE_MAX_BYTES)
        .map_err(|error| match error {
            ReadLimitedError::TooLarge { .. } => note_too_large(),
            ReadLimitedError::Io { .. } => {
                CommandError::new(ErrorCode::Internal, "读取标准输入失败")
            }
        })?;
    let decoded = text::decode_input(&bytes).map_err(|error| {
        CommandError::usage(format!("标准输入：{error}")).with_hint(
            "请用 UTF-8 输入（PowerShell 5.1 先设 $OutputEncoding = [System.Text.UTF8Encoding]::new()）；\
             也可以改用 --from-clipboard，或在终端里直接运行 clairmap note add 逐行输入",
        )
    })?;
    if decoded.encoding.needs_notice() {
        hints.push(format!(
            "标准输入不是 UTF-8，已按 {} 解码；如果显示乱码，请改用 UTF-8 输入后重做（Big5 等编码可能被误判为 GB18030）。",
            decoded.encoding.label()
        ));
    }
    object.insert("text".to_string(), Value::String(decoded.text.to_string()));
    Ok(())
}

/// 终端里逐行输入：直到输入流结束（Ctrl-D，Windows 为 Ctrl-Z 再回车）。输入不经过命令行参数，不进 shell 历史。
/// 一行都没有输入时不填 `text`，由核心以 `USAGE` 报“没有给出笔记内容”。
///
/// 读取失败（Unix 终端里不是 UTF-8 的输入，如 GBK 终端里输入中文；Windows 控制台里不成对的代理项）与输入结束不同：
/// 失败时中止并报 `USAGE`，已读到的行**不保存**（否则笔记会在出错的那一行之前被悄悄截断，命令还报“已记下一条笔记”，CLI-11）。
fn type_note(object: &mut Map<String, Value>, context: &Context<'_>) -> Result<(), CommandError> {
    const FIRST: &str =
        "请输入笔记内容，每行以回车结束；输入完毕按 Ctrl-D（Windows 按 Ctrl-Z 再回车）：\n> ";
    let mut body = Zeroizing::new(String::new());
    let mut prompt = FIRST;
    loop {
        match context.terminal.console.ask(prompt) {
            Ok(Some(line)) => {
                let line = Zeroizing::new(line);
                if body.len() + line.len() > NOTE_MAX_BYTES {
                    return Err(note_too_large());
                }
                body.push_str(&line);
                prompt = "> ";
            }
            Ok(None) => break,
            // 只说错误类别，不带系统消息；`body` 离开作用域时清零。
            Err(_) => return Err(terminal_read_failed()),
        }
    }
    if !body.is_empty() {
        object.insert("text".to_string(), Value::String(body.to_string()));
    }
    Ok(())
}

fn terminal_read_failed() -> CommandError {
    CommandError::usage(
        "读取终端里输入的笔记失败（输入可能不是合法的 UTF-8，例如终端用了 GBK 编码）：已输入的内容没有保存",
    )
    .with_hint(
        "改用 --text - 从标准输入读取：它能识别 UTF-8、带 BOM 的 UTF-16 与 GB18030，并提示所用的编码（如 PowerShell：先设 $OutputEncoding = [System.Text.UTF8Encoding]::new()，再 '内容' | clairmap note add --text -）",
    )
}

/// CLI 自己执行的命令：命令名 → 执行函数。注册表里的适配层命令都必须在这里实现（测试检查）。
type AdapterFn = fn(&Engine, &Command, &CommandSpec, &ArgMatches, bool) -> Output;
const ADAPTER_COMMANDS: &[(&str, AdapterFn)] = &[("help", help_command), ("mcp", mcp_command)];

fn adapter_command(
    engine: &Engine,
    root: &Command,
    spec: &CommandSpec,
    leaf: &ArgMatches,
    json: bool,
) -> Output {
    match ADAPTER_COMMANDS.iter().find(|(name, _)| *name == spec.name) {
        Some((_, run)) => run(engine, root, spec, leaf, json),
        None => error_output(
            &CommandError::new(
                ErrorCode::Internal,
                format!("命令 {} 由适配层执行，但 CLI 没有实现它", spec.name),
            ),
            json,
        ),
    }
}

fn help_command(
    _engine: &Engine,
    root: &Command,
    spec: &CommandSpec,
    leaf: &ArgMatches,
    json: bool,
) -> Output {
    let params: HelpParams =
        serde_json::from_value(tree::params_of(spec, leaf)).unwrap_or_default();
    help_output(help::render(root, &params.topic, params.all), json)
}

fn mcp_command(
    engine: &Engine,
    _root: &Command,
    _spec: &CommandSpec,
    leaf: &ArgMatches,
    json: bool,
) -> Output {
    if leaf.get_flag("status") {
        if leaf.get_one::<String>("client").is_some() {
            return error_output(&CommandError::usage("--status 与 --client 不能同用"), json);
        }
        return match clairmap_core::mcp::plaintext_status(engine) {
            Ok(status) if json => Output::text(envelope_line(&Envelope::success(
                serde_json::to_value(status).expect("MCP 状态可序列化"),
            ))),
            Ok(status) => Output::text(if status.plaintext_confirmed {
                "MCP 明文提供已确认。\n".into()
            } else {
                "MCP 明文提供待确认。请在本机终端运行 clairmap config set mcp.plaintext_confirmed true。\n".into()
            }),
            Err(error) => error_output(&error, json),
        };
    }
    match clairmap_core::mcp::serve_stdio(
        engine,
        leaf.get_one::<String>("client").map(String::as_str),
    ) {
        Ok(()) => Output::default(),
        Err(error) if is_closed_pipe(&error) => Output::default(),
        Err(_) => error_output(
            &CommandError::new(ErrorCode::Internal, "MCP 标准流通信失败"),
            false,
        ),
    }
}

/// 帮助文本：`--json` 时包进信封，数据符合 `cli.help-text`。
fn help_output(text: String, json: bool) -> Output {
    if !json {
        return Output::text(text);
    }
    let data = serde_json::to_value(HelpText { text }).expect("帮助文本可以序列化");
    Output::text(envelope_line(&Envelope::success(data)))
}

/// `-V`、`--version`：只显示产品名与版本号。
fn version_flag(engine: &Engine, json: bool) -> Output {
    let info = engine.version_info();
    if json {
        let data = serde_json::to_value(info).expect("版本信息可以序列化");
        return Output::text(envelope_line(&Envelope::success(data)));
    }
    Output::text(render::version(&info, false))
}

/// 命令有结果：成功输出数据；带结果的失败（如 `doctor` 发现错误、`import` 部分失败）仍输出数据，并以对应的退出码结束。
///
/// 下一步建议（PLT-018）由命令定义按结果生成（[`CommandSpec::suggestions`]），写 stderr，`--quiet` 时不显示；
/// 带结果的失败同样给出（导入有失败条目时最需要“怎么查看失败的条目”）。`--json` 时 stdout 仍只有信封，建议在 stderr。
fn reply_output(
    spec: &CommandSpec,
    reply: CommandReply,
    json: bool,
    quiet: bool,
    mut invocation: render::Invocation,
    notice_advice: &[CommandAdvice],
) -> Output {
    let code = reply
        .error
        .as_ref()
        .map_or(0, |error| error.code.exit_code());
    let mut stderr = reply.error.as_ref().map(error_text).unwrap_or_default();
    let suggestions = spec.suggestion_advice(&reply.data);
    if !quiet {
        let mut steps = spec
            .next_steps
            .map_or_else(Vec::new, |steps| steps(&reply.data));
        steps.extend(suggestions.iter().map(advice::text));
        stderr.push_str(&next_steps_text(&steps));
    }
    if json {
        let mut envelope = match (reply.error, reply.projection) {
            (Some(error), _) => Envelope::failure_with_data(error, reply.data),
            (None, Some(projection)) => Envelope::pending_projection(projection),
            (None, None) => Envelope::success(reply.data),
        };
        envelope.advice.extend_from_slice(notice_advice);
        envelope.advice.extend(suggestions);
        return Output {
            code,
            stdout: envelope_line(&envelope),
            stderr,
        };
    }
    invocation.incomplete_mention_mask = notice_advice
        .iter()
        .any(|item| item.code == "mention.mask_coverage_incomplete");
    Output {
        code,
        stdout: reply.projection.map_or_else(
            || render::text_for(spec.name, &reply.data, invocation),
            render::projection_header,
        ),
        stderr,
    }
}

/// 下一步建议在 stderr 的文本：每条一行，命令可以直接复制。没有建议时为空。
fn next_steps_text(steps: &[String]) -> String {
    if steps.is_empty() {
        return String::new();
    }
    let mut text = String::from("下一步：\n");
    for step in steps {
        text.push_str(&format!("  {step}\n"));
    }
    text
}

/// 命令失败，没有结果数据。
fn error_output(error: &CommandError, json: bool) -> Output {
    error_output_with_advice(error, json, &[])
}

fn error_output_with_advice(
    error: &CommandError,
    json: bool,
    notice_advice: &[CommandAdvice],
) -> Output {
    let info = error.info();
    let code = info.code.exit_code();
    if json {
        let mut envelope = Envelope::failure(info);
        envelope.advice.extend_from_slice(notice_advice);
        return Output {
            code,
            stdout: envelope_line(&envelope),
            stderr: String::new(),
        };
    }
    Output {
        code,
        stdout: String::new(),
        stderr: error_text(&info),
    }
}

/// 错误在 stderr 的文本：说明在上，修复建议在下。
fn error_text(error: &ErrorInfo) -> String {
    let Some(item) = &error.advice else {
        return error.hint.as_ref().map_or_else(
            || format!("{}\n", error.message),
            |hint| format!("{}\n{hint}\n", error.message),
        );
    };
    let advice = advice::text(item);
    if error.code == ErrorCode::EntityIdSplit {
        let prefix = "这个编号已经拆分。";
        if let Some(detail) = error.message.strip_prefix(prefix)
            && advice.starts_with(detail)
        {
            return format!("{prefix}{advice}\n");
        }
        // 已迁出旧号的标题直接给出新号。开轮后的重新发起提示由建议完整交付。
        if item.code == "entity.use_split_successor"
            && let Some((title, detail)) = error.message.split_once(" 请")
            && advice.contains(&format!(" 请{detail}"))
        {
            return format!("{title}\n{advice}\n");
        }
    }
    if advice.starts_with(&error.message) {
        // 建议就是原因加一条命令：不把原因印两遍。
        return format!("{advice}\n");
    }
    format!("{}\n{advice}\n", error.message)
}

fn usage_error(hint: &help::Hint, json: bool) -> Output {
    let code = ErrorCode::Usage.exit_code();
    if json {
        let error = ErrorInfo {
            advice: None,
            code: ErrorCode::Usage,
            message: hint.message.clone(),
            hint: hint.guidance.lines().next().map(ToString::to_string),
        };
        return Output {
            code,
            stdout: envelope_line(&Envelope::failure(error)),
            stderr: String::new(),
        };
    }
    Output {
        code,
        stdout: String::new(),
        stderr: hint.render(),
    }
}

fn envelope_line(envelope: &Envelope) -> String {
    let mut line = serde_json::to_string(envelope).expect("输出信封可以序列化");
    line.push('\n');
    line
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    use serde_json::Value;

    use super::*;

    fn run_args(args: &[&str]) -> Output {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        run(&args)
    }

    fn json_of(output: &Output) -> Value {
        serde_json::from_str(&output.stdout).expect("输出 JSON 信封")
    }

    /// `doctor` 的结果里，沙箱以外没有错误级发现，退出码与之相符。
    ///
    /// 测试程序所在的目录不是一份完整的安装：没有 `runtime` 子目录与 worker 可执行文件，`doctor` 如实报
    /// `SANDBOX_*` 的错误级发现并以 `CHECK_FAILED` 退出（规范 sandbox.md 第 15.2 节）。这些测试关心的是状态类发现，
    /// 所以只放过沙箱类的错误；沙箱检查自己的测试在核心（`doctor/sandbox_tests.rs`）。
    #[track_caller]
    fn assert_no_errors_outside_sandbox(output: &Output) -> Value {
        let envelope = json_of(output);
        let data = &envelope["data"];
        let findings = data["findings"].as_array().expect("发现项数组");
        let errors: Vec<&str> = findings
            .iter()
            .filter(|finding| finding["level"] == "error")
            .filter_map(|finding| finding["code"].as_str())
            .collect();
        assert!(
            errors.iter().all(|code| code.starts_with("SANDBOX_")),
            "沙箱以外不该有错误级发现：{errors:?}"
        );
        assert_eq!(data["summary"]["errors"], errors.len(), "{envelope}");
        if errors.is_empty() {
            assert_eq!(output.code, 0, "{envelope}");
            assert_eq!(envelope["ok"], serde_json::json!(true));
        } else {
            assert_eq!(output.code, 11, "{envelope}");
            assert_eq!(envelope["error"]["code"], "CHECK_FAILED");
        }
        envelope
    }

    /// 每个测试一个独立的临时目录，结束时删除。
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "clairmap-cli-{}-{tag}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).expect("创建临时目录");
            Self(path)
        }

        fn arg(&self, name: &str) -> String {
            self.0.join(name).display().to_string()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    // REQ: ARC-007
    #[test]
    fn cli_definition_is_consistent() {
        tree::build().debug_assert();
    }

    /// 命令树里全部可执行的命令的规范名（命令组展开为 `组.动词`）。
    fn tree_command_names() -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        for command in tree::build().get_subcommands() {
            if command.has_subcommands() {
                for sub in command.get_subcommands() {
                    names.insert(format!("{}.{}", command.get_name(), sub.get_name()));
                }
            } else {
                names.insert(command.get_name().to_string());
            }
        }
        names
    }

    #[test]
    fn arc_007_cli_tree_matches_the_registry() {
        let registry: BTreeSet<String> = commands::registry()
            .iter()
            .map(|spec| spec.name.to_string())
            .collect();
        assert_eq!(tree_command_names(), registry, "CLI 子命令树与注册表不一致");

        // 每个命令的参数集合与注册表一致（除全局选项与 clap 自动加的项）。
        let root = tree::build();
        for spec in commands::registry() {
            let mut command = &root;
            for segment in spec.segments() {
                command = command.find_subcommand(segment).expect("命令存在");
            }
            let in_tree: BTreeSet<&str> = command
                .get_arguments()
                .filter(|arg| !arg.is_global_set())
                .map(|arg| arg.get_id().as_str())
                .collect();
            let in_registry: BTreeSet<&str> = spec.args.iter().map(|arg| arg.name).collect();
            assert_eq!(
                in_tree, in_registry,
                "命令 {} 的参数与注册表不一致",
                spec.name
            );
        }
        // 全局选项来自注册表。
        let globals: BTreeSet<&str> = root
            .get_arguments()
            .filter(|arg| arg.is_global_set())
            .map(|arg| arg.get_id().as_str())
            .collect();
        for option in commands::GLOBAL_OPTIONS {
            assert!(
                globals.contains(option.name),
                "缺少全局选项 {}",
                option.name
            );
        }
    }

    #[test]
    fn arc_007_adapter_commands_are_all_implemented_by_the_cli() {
        let registry: BTreeSet<&str> = commands::registry()
            .iter()
            .filter(|spec| !spec.is_engine())
            .map(|spec| spec.name)
            .collect();
        let implemented: BTreeSet<&str> = ADAPTER_COMMANDS.iter().map(|(name, _)| *name).collect();
        assert_eq!(registry, implemented);
    }

    /// 按空白切分命令行：双引号或单引号内的空白保留，引号本身去掉，另一种引号在其中按字面处理；
    /// 示例里没有转义，反斜杠按字面处理。
    fn shell_split(line: &str) -> Vec<String> {
        let mut parts = Vec::new();
        let mut current = String::new();
        let mut quote: Option<char> = None;
        let mut started = false;
        for c in line.chars() {
            match (c, quote) {
                ('"' | '\'', None) => {
                    quote = Some(c);
                    started = true;
                }
                (c, Some(open)) if c == open => quote = None,
                (c, None) if c.is_whitespace() => {
                    if started {
                        parts.push(std::mem::take(&mut current));
                        started = false;
                    }
                }
                (c, _) => {
                    current.push(c);
                    started = true;
                }
            }
        }
        if started {
            parts.push(current);
        }
        parts
    }

    #[test]
    fn arc_007_every_example_parses_against_the_cli() {
        let mut lines: Vec<&str> = commands::registry()
            .iter()
            .flat_map(|spec| spec.examples.iter().map(|example| example.command))
            .collect();
        lines.extend(help::OVERVIEW_EXAMPLES.iter().map(|(_, example)| *example));
        for line in lines {
            let args = shell_split(line);
            assert_eq!(args.first().map(String::as_str), Some("clairmap"), "{line}");
            let parsed = tree::build().try_get_matches_from(args.iter().cloned());
            // `--help` 由 help 模块在解析前接管，这里只检查其余示例。
            if args.iter().any(|arg| arg == "--help" || arg == "-h") {
                continue;
            }
            assert!(parsed.is_ok(), "示例无法解析：{line}：{:?}", parsed.err());
        }
    }

    #[test]
    fn plt_018_every_command_has_examples() {
        for spec in commands::registry() {
            assert!(
                !help::examples_for(&spec.cli_path()).is_empty(),
                "命令 {} 缺少示例",
                spec.name
            );
        }
        // 命令组没有自己的示例，取其下各命令的第一条。
        assert!(!help::examples_for("key").is_empty());
    }

    /// 示例区必须是帮助的最后一节，且最后一行是可复制的命令。
    fn assert_ends_with_examples(text: &str) {
        let lines: Vec<&str> = text.lines().collect();
        let start = lines
            .iter()
            .position(|line| *line == "示例：")
            .expect("帮助中有示例区");
        assert!(
            lines[start + 1..].iter().all(|line| line.starts_with("  ")),
            "示例区之后不应再有其他内容"
        );
        assert!(
            lines
                .last()
                .is_some_and(|line| line.trim_start().starts_with("clairmap ")),
            "最后一行应是可复制的示例命令"
        );
    }

    #[test]
    fn plt_018_long_help_lists_all_commands_and_options() {
        let output = run_args(&["clairmap", "--help"]);
        assert_eq!(output.code, 0);
        for spec in commands::registry() {
            assert!(
                output.stdout.contains(&format!("  {}", spec.cli_path())),
                "完整帮助缺少命令 {}",
                spec.name
            );
        }
        assert!(output.stdout.contains("--json"));
        assert!(output.stdout.contains("--key-dir"));
        assert!(output.stdout.contains("--data-dir"));
        assert!(output.stdout.contains("-V、--version"));
        assert_ends_with_examples(&output.stdout);
        assert_eq!(
            run_args(&["clairmap", "help", "--all"]).stdout,
            output.stdout
        );
        assert_ne!(run_args(&["clairmap", "-h"]).stdout, output.stdout);
    }

    #[test]
    fn plt_018_overview_fits_one_screen_and_ends_with_examples() {
        let output = run_args(&["clairmap"]);
        assert_eq!(output.code, 0);
        assert_ends_with_examples(&output.stdout);
        let lines: Vec<&str> = output.stdout.lines().collect();
        assert!(lines.len() <= 40, "简要帮助有 {} 行", lines.len());
        assert_eq!(run_args(&["clairmap", "-h"]).stdout, output.stdout);
        for spec in commands::registry()
            .iter()
            .filter(|spec| spec.overview.is_some())
        {
            assert!(
                output.stdout.contains(&format!("  {}", spec.cli_path())),
                "简要帮助缺少常用命令 {}",
                spec.name
            );
        }
    }

    #[test]
    fn plt_018_command_help_is_full_for_both_flags() {
        let output = run_args(&["clairmap", "version", "--help"]);
        assert_eq!(output.code, 0);
        assert!(output.stdout.contains("用法：clairmap version"));
        assert_ends_with_examples(&output.stdout);
        assert!(
            output
                .stdout
                .trim_end()
                .ends_with("clairmap version --json")
        );
        assert_eq!(
            run_args(&["clairmap", "version", "-h"]).stdout,
            output.stdout
        );
        assert_eq!(
            run_args(&["clairmap", "help", "version"]).stdout,
            output.stdout
        );
    }

    #[test]
    fn plt_018_grouped_command_help_works_at_every_level() {
        let output = run_args(&["clairmap", "key", "path", "--help"]);
        assert_eq!(output.code, 0);
        assert!(
            output.stdout.contains("用法：clairmap key path"),
            "{}",
            output.stdout
        );
        assert_ends_with_examples(&output.stdout);
        assert_eq!(
            run_args(&["clairmap", "key", "path", "-h"]).stdout,
            output.stdout
        );
        assert_eq!(
            run_args(&["clairmap", "help", "key", "path"]).stdout,
            output.stdout
        );

        let group = run_args(&["clairmap", "key", "--help"]);
        assert_eq!(group.code, 0);
        assert!(
            group.stdout.contains("用法：clairmap key <命令>"),
            "{}",
            group.stdout
        );
        assert!(group.stdout.contains("  key path"), "{}", group.stdout);
        assert_ends_with_examples(&group.stdout);
        assert_eq!(run_args(&["clairmap", "key", "-h"]).stdout, group.stdout);
        assert_eq!(run_args(&["clairmap", "help", "key"]).stdout, group.stdout);
    }

    #[test]
    fn plt_018_unknown_command_suggests_closest() {
        let output = run_args(&["clairmap", "versoin"]);
        assert_eq!(output.code, 2);
        assert!(
            output.stderr.contains("未知命令：versoin"),
            "{}",
            output.stderr
        );
        assert!(
            output.stderr.contains("clairmap version"),
            "{}",
            output.stderr
        );
        // 命令组之下的拼写错误：候选带上组名。
        let nested = run_args(&["clairmap", "key", "pth"]);
        assert_eq!(nested.code, 2);
        assert!(
            nested.stderr.contains("clairmap key path"),
            "{}",
            nested.stderr
        );
    }

    #[test]
    fn plt_018_group_without_subcommand_lists_its_commands() {
        let output = run_args(&["clairmap", "key"]);
        assert_eq!(output.code, 2);
        assert!(output.stderr.contains("缺少子命令"), "{}", output.stderr);
        assert!(
            output.stderr.contains("clairmap key path"),
            "{}",
            output.stderr
        );
    }

    #[test]
    fn plt_018_unknown_argument_shows_command_examples() {
        let output = run_args(&["clairmap", "version", "--bogus"]);
        assert_eq!(output.code, 2);
        assert!(
            output.stderr.contains("未知参数：--bogus"),
            "{}",
            output.stderr
        );
        assert!(
            output.stderr.contains("clairmap version --json"),
            "{}",
            output.stderr
        );
    }

    #[test]
    fn plt_018_help_for_unknown_topic_suggests_closest_in_the_same_group() {
        let output = run_args(&["clairmap", "help", "key", "pth"]);
        assert!(
            output.stdout.contains("clairmap help key path"),
            "{}",
            output.stdout
        );
    }

    #[test]
    fn plt_009_usage_errors_use_json_envelope() {
        let output = run_args(&["clairmap", "versoin", "--json"]);
        assert_eq!(output.code, 2);
        let envelope = json_of(&output);
        assert_eq!(envelope["ok"], serde_json::json!(false));
        assert_eq!(envelope["error"]["code"], "USAGE");
    }

    #[test]
    fn plt_009_help_with_json_is_wrapped_in_the_envelope() {
        for args in [
            vec!["clairmap", "--help", "--json"],
            vec!["clairmap", "help", "--json"],
            vec!["clairmap", "version", "-h", "--json"],
        ] {
            let output = run_args(&args);
            assert_eq!(output.code, 0, "{args:?}");
            let envelope = json_of(&output);
            assert_eq!(envelope["ok"], serde_json::json!(true), "{args:?}");
            assert!(
                envelope["data"]["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("示例：")),
                "{args:?}"
            );
        }
    }

    // REQ: PLT-009
    #[test]
    fn version_outputs_json_envelope() {
        let output = run_args(&["clairmap", "version", "--json"]);
        assert_eq!(output.code, 0);
        let envelope = json_of(&output);
        assert_eq!(envelope["data"]["product"], "clairmap");
        let short = run_args(&["clairmap", "-V"]);
        assert_eq!(short.code, 0);
        assert!(short.stdout.starts_with("clairmap "), "{}", short.stdout);
        assert_eq!(short.stdout.lines().count(), 1);
        let detailed = run_args(&["clairmap", "version"]);
        assert!(detailed.stdout.lines().count() > 1, "{}", detailed.stdout);
    }

    #[test]
    fn plt_007_key_path_reports_the_key_dir_given_on_the_command_line() {
        let temp = TempDir::new("keypath");
        let key_dir = temp.arg("keys");
        let output = run_args(&["clairmap", "key", "path", "--json", "--key-dir", &key_dir]);
        assert_eq!(output.code, 0, "{}", output.stderr);
        let envelope = json_of(&output);
        assert_eq!(envelope["ok"], serde_json::json!(true));
        let data = &envelope["data"];
        assert_eq!(data["key_dir"]["path"], Value::String(key_dir.clone()));
        assert_eq!(data["key_dir"]["source"], "argument");
        assert_eq!(data["key_dir"]["exists"], serde_json::json!(false));
        assert_eq!(
            data["master_key"]["path"],
            Value::String(Path::new(&key_dir).join("master.key").display().to_string())
        );
        assert_eq!(data["master_key"]["exists"], serde_json::json!(false));
        assert!(!Path::new(&key_dir).exists(), "key path 不得创建目录");

        // 全局选项写在命令之前也一样。
        let before = run_args(&["clairmap", "--key-dir", &key_dir, "key", "path", "--json"]);
        assert_eq!(before.stdout, output.stdout);
    }

    #[test]
    fn plt_007_key_path_text_output_is_plain_lines() {
        let temp = TempDir::new("keypath-text");
        let key_dir = temp.arg("keys");
        let output = run_args(&["clairmap", "key", "path", "--key-dir", &key_dir]);
        assert_eq!(output.code, 0);
        assert!(
            output.stdout.contains(&format!("密钥目录：{key_dir}")),
            "{}",
            output.stdout
        );
        assert!(output.stdout.contains("主密钥文件："), "{}", output.stdout);
        assert_eq!(output.stdout.lines().count(), 2);
        assert!(output.stderr.is_empty());
    }

    #[test]
    fn plt_007_empty_key_dir_argument_is_a_usage_error() {
        let output = run_args(&["clairmap", "key", "path", "--key-dir", "", "--json"]);
        assert_eq!(output.code, 2);
        let envelope = json_of(&output);
        assert_eq!(envelope["error"]["code"], "USAGE");
        assert!(
            envelope["error"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("--key-dir")),
            "{envelope}"
        );
    }

    #[test]
    fn plt_011_doctor_on_a_fresh_environment_has_no_state_errors_and_hints_init() {
        // 与 main 一致：先加固，再自检。
        clairmap_core::harden_process();
        let temp = TempDir::new("doctor-fresh");
        let output = run_args(&[
            "clairmap",
            "doctor",
            "--json",
            "--key-dir",
            &temp.arg("keys"),
            "--data-dir",
            &temp.arg("data"),
        ]);
        let envelope = assert_no_errors_outside_sandbox(&output);
        let data = &envelope["data"];
        let findings = data["findings"].as_array().expect("发现项数组");
        let init = findings
            .iter()
            .find(|finding| finding["code"] == "NOT_INITIALIZED")
            .expect("首次运行提示初始化");
        assert_eq!(init["level"], "info");
        assert!(
            init["fix"]
                .as_str()
                .is_some_and(|fix| fix.contains("clairmap init"))
        );
        assert_eq!(data["key_dir"]["source"], "argument");
    }

    #[test]
    fn plt_011_doctor_with_errors_exits_nonzero_but_keeps_the_report() {
        let temp = TempDir::new("doctor-bad");
        // 密钥目录的位置上是一个普通文件：NOT_A_DIRECTORY，错误级。
        let not_a_dir = temp.arg("keys");
        std::fs::write(&not_a_dir, b"x").expect("写入");
        let output = run_args(&[
            "clairmap",
            "doctor",
            "--json",
            "--key-dir",
            &not_a_dir,
            "--data-dir",
            &temp.arg("data"),
        ]);
        assert_eq!(output.code, ErrorCode::CheckFailed.exit_code());
        let envelope = json_of(&output);
        assert_eq!(envelope["ok"], serde_json::json!(false));
        assert_eq!(envelope["error"]["code"], "CHECK_FAILED");
        let findings = envelope["data"]["findings"]
            .as_array()
            .expect("数据里仍有报告");
        assert!(
            findings
                .iter()
                .any(|finding| finding["code"] == "NOT_A_DIRECTORY"
                    && finding["level"] == "error"
                    && finding["fix"].is_string()),
            "{envelope}"
        );
        assert!(
            envelope["data"]["summary"]["errors"]
                .as_u64()
                .is_some_and(|n| n >= 1)
        );

        // 文本模式：报告在 stdout，原因在 stderr，退出码相同。
        let text = run_args(&[
            "clairmap",
            "doctor",
            "--key-dir",
            &not_a_dir,
            "--data-dir",
            &temp.arg("data"),
        ]);
        assert_eq!(text.code, output.code);
        assert!(text.stdout.contains("NOT_A_DIRECTORY"), "{}", text.stdout);
        assert!(text.stdout.contains("修复："), "{}", text.stdout);
        assert!(text.stderr.contains("错误级问题"), "{}", text.stderr);
    }

    #[test]
    fn plt_009_real_commands_run_to_completion_without_reading_stdin() {
        // 这些命令真的执行（含项目与配置命令）：只要没有进入需要确认的路径，就不会去读 stdin，在测试进程里直接返回。
        // 需要确认的破坏性命令由下面的 `plt_009_no_registered_command_...` 对整个注册表检查。
        let temp = TempDir::new("no-prompt");
        for args in [
            vec!["clairmap", "version"],
            vec!["clairmap", "key", "path"],
            vec!["clairmap", "doctor"],
            vec!["clairmap", "init"],
            vec!["clairmap", "client", "info"],
            vec![
                "clairmap",
                "project",
                "create",
                "--company-name",
                "测试有限公司",
                "--short-name",
                "测试",
            ],
            vec!["clairmap", "project", "list"],
            vec!["clairmap", "project", "show", "--project", "测试"],
            vec!["clairmap", "project", "use", "测试"],
            vec!["clairmap", "project", "set", "--remark", "备注"],
            vec!["clairmap", "project", "archive"],
            vec!["clairmap", "project", "unarchive"],
            vec!["clairmap", "config", "list"],
            vec!["clairmap", "config", "get", "ocr.enabled"],
            vec!["clairmap", "config", "set", "sandbox.min_level", "L2"],
            vec!["clairmap", "config", "unset", "sandbox.min_level"],
            vec!["clairmap", "doctor"],
        ] {
            let mut full: Vec<String> = args.iter().map(ToString::to_string).collect();
            full.extend([
                "--key-dir".to_string(),
                temp.arg("keys"),
                "--data-dir".to_string(),
                temp.arg("data"),
            ]);
            let output = run(&full);
            assert!(
                output.code == 0 || output.code == 11,
                "{args:?}：{}",
                output.stderr
            );
        }
    }

    #[test]
    fn slow_ci_plt_009_no_registered_command_prompts_without_a_terminal_and_destructive_ones_demand_yes()
     {
        // 遍历注册表的每一条由引擎执行的命令，用它自己的示例参数过一遍确认关卡（`confirm_destructive`，
        // CLI 里唯一会读 stdin 的地方），所以新增的命令不需要再写测试就被覆盖：
        // - 非破坏性命令：不询问（有终端也不），参数原样放行；
        // - 破坏性命令：没有终端又没有 --yes 以 USAGE 失败，不询问；终端里答 no 以 DENIED 取消、什么都没做；答 yes 才放行，并带上 yes。
        let mut destructive = 0;
        for spec in commands::registry().iter().filter(|spec| spec.is_engine()) {
            let temp = TempDir::new("gate");
            let engine = Engine::with_overrides(PathOverrides {
                key_dir: Some(temp.0.join("keys")),
                data_dir: Some(temp.0.join("data")),
            })
            .without_clairmap_env();
            let scratch = temp.0.join("scratch");
            std::fs::create_dir_all(&scratch).expect("建示例目录");
            let mut params = spec
                .sample
                .map_or_else(|| serde_json::json!({}), |sample| sample(&engine, &scratch));
            if spec.effect != commands::Effect::Destructive {
                for console in [
                    ScriptedConsole::non_interactive(),
                    ScriptedConsole::interactive(&[]),
                ] {
                    let before = params.clone();
                    confirm::confirm_destructive(&engine, spec, &mut params, &console)
                        .unwrap_or_else(|error| panic!("{} 不需要确认：{error}", spec.name));
                    assert_eq!(console.asked(), 0, "{} 不得询问", spec.name);
                    assert_eq!(params, before, "{} 的参数原样放行", spec.name);
                }
                continue;
            }
            destructive += 1;
            // 示例参数里为了能直接执行带了 yes：这里去掉，检验没有确认时的行为。
            params["yes"] = serde_json::json!(false);

            let none = ScriptedConsole::non_interactive();
            let error = confirm::confirm_destructive(&engine, spec, &mut params, &none)
                .expect_err("没有终端又没有 --yes");
            assert_eq!(error.code, ErrorCode::Usage, "{}", spec.name);
            assert!(error.message.contains("--yes"), "{}", error.message);
            assert_eq!(none.asked(), 0, "{} 没有终端时不得询问", spec.name);

            let no = ScriptedConsole::interactive(&["no\n"]);
            let error = confirm::confirm_destructive(&engine, spec, &mut params, &no)
                .expect_err("答 no 就取消");
            assert_eq!(error.code, ErrorCode::Denied, "{}", spec.name);
            assert_eq!(no.asked(), 1);
            assert!(no.prompts.borrow()[0].contains("输入 yes 确认"));
            assert_ne!(params["yes"], serde_json::json!(true), "取消后不得带上 yes");

            let yes = ScriptedConsole::interactive(&["yes\n"]);
            confirm::confirm_destructive(&engine, spec, &mut params, &yes)
                .unwrap_or_else(|error| panic!("{} 答 yes 应放行：{error}", spec.name));
            assert_eq!(yes.asked(), 1);
            assert_eq!(params["yes"], serde_json::json!(true), "{}", spec.name);
        }
        assert!(destructive >= 1, "至少有 project delete 这一条破坏性命令");
    }

    #[test]
    fn plt_005_arguments_that_are_not_valid_unicode_are_a_usage_error_not_a_lossy_rewrite() {
        // 平台无关的部分：合法的参数原样（含中文路径、空格）转成文本。
        let good = args_from([
            OsString::from("clairmap"),
            OsString::from("--key-dir"),
            OsString::from("D:/密钥 目录"),
        ])
        .expect("合法");
        assert_eq!(good, ["clairmap", "--key-dir", "D:/密钥 目录"]);

        // 不合法的参数：Windows 上孤立的代理项，Unix 上非 UTF-8 的字节。
        #[cfg(windows)]
        let bad = {
            use std::os::windows::ffi::OsStringExt;
            OsString::from_wide(&[0x0061, 0xD800, 0x0062])
        };
        #[cfg(unix)]
        let bad = {
            use std::os::unix::ffi::OsStringExt;
            OsString::from_vec(vec![b'a', 0xff, b'b'])
        };
        for json in [false, true] {
            // `--json` 排在非法参数之前才知道要输出 JSON；排在后面无从得知，按文本输出。
            let mut os_args = vec![OsString::from("clairmap"), OsString::from("init")];
            if json {
                os_args.push(OsString::from("--json"));
            }
            os_args.push(OsString::from("--key-dir"));
            let position = os_args.len();
            os_args.push(bad.clone());
            let output = args_from(os_args).expect_err("不得有损转换");
            assert_eq!(output.code, ErrorCode::Usage.exit_code());
            let marker = format!("第 {position} 个");
            if json {
                let envelope = json_of(&output);
                assert_eq!(envelope["ok"], serde_json::json!(false));
                assert_eq!(envelope["error"]["code"], "USAGE");
                assert!(
                    envelope["error"]["message"]
                        .as_str()
                        .is_some_and(|message| message.contains(&marker)),
                    "{envelope}"
                );
            } else {
                assert!(output.stderr.contains(&marker), "{}", output.stderr);
                assert!(output.stderr.contains("Unicode"), "{}", output.stderr);
                assert!(output.stdout.is_empty());
            }
            assert!(
                !output.stderr.contains('\u{FFFD}') && !output.stdout.contains('\u{FFFD}'),
                "不回显被改写的内容"
            );
        }
    }

    /// 带两个目录参数的命令行。
    fn with_dirs(temp: &TempDir, command: &[&str]) -> Vec<String> {
        let mut args: Vec<String> = command.iter().map(ToString::to_string).collect();
        args.extend([
            "--key-dir".to_string(),
            temp.arg("keys"),
            "--data-dir".to_string(),
            temp.arg("data"),
        ]);
        args
    }

    #[test]
    fn plt_005_init_json_keeps_stdout_clean_and_prompts_on_stderr() {
        let temp = TempDir::new("init-json");
        let args = with_dirs(&temp, &["clairmap", "init", "--json"]);
        let first = run(&args);
        assert_eq!(first.code, 0, "{}", first.stderr);

        // stdout 整体就是一个 JSON 信封：提示不会混进去。
        let envelope = json_of(&first);
        assert_eq!(envelope["ok"], serde_json::json!(true));
        let data = &envelope["data"];
        assert_eq!(data["changed"], serde_json::json!(true));
        // 七步：前五步之外加 WER 排除登记与 runtime 子目录的授权（规范 sandbox.md 第 3.3、15.1 节）。
        // 测试程序旁边没有 runtime 子目录与 worker，授权一步记 skipped，不碰任何目录的访问控制。
        assert_eq!(data["steps"].as_array().map(Vec::len), Some(7));
        assert_eq!(
            data["steps"][6],
            serde_json::json!({"step": "runtime_acl", "status": "skipped"})
        );
        assert!(data["client_id"].is_string() && data["default_project_id"].is_string());
        assert_eq!(first.stdout.lines().count(), 1);
        assert!(!first.stdout.contains("备份"));

        // 一次性提示写在 stderr：密钥文件位置与备份建议，不含密钥内容。
        let master = Path::new(&temp.arg("keys")).join("master.key");
        assert!(
            first.stderr.contains(&master.display().to_string()),
            "{}",
            first.stderr
        );
        assert!(first.stderr.contains("备份"), "{}", first.stderr);
        let key_text = std::fs::read_to_string(&master).expect("读 master.key");
        let key_json: Value = serde_json::from_str(&key_text).expect("JSON");
        assert!(
            !first
                .stderr
                .contains(key_json["master_key"].as_str().expect("字段"))
        );

        // 再次运行：已就绪，不再提示，密钥不变，ID 不变。
        let second = run(&args);
        assert_eq!(second.code, 0, "{}", second.stderr);
        assert!(second.stderr.is_empty(), "{}", second.stderr);
        let again = json_of(&second);
        assert_eq!(again["data"]["changed"], serde_json::json!(false));
        assert_eq!(again["data"]["client_id"], data["client_id"]);
        assert_eq!(
            again["data"]["default_project_id"],
            data["default_project_id"]
        );
        assert_eq!(
            std::fs::read_to_string(&master).expect("读 master.key"),
            key_text
        );
    }

    /// 密钥目录在不能限制访问的位置上（ADR-0033 的补充，2026-12-02）：`init --json` 照常成功，stdout 的信封里 `data.warnings`
    /// 恰好一条（只有 `code` 与 `message`），stderr 里同一条提醒恰好一次；之后的命令不再提醒。
    // REQ: SEC-002
    #[test]
    fn sec_002_a_key_dir_without_access_control_is_warned_once_in_json_and_once_on_stderr() {
        let temp = TempDir::new("unrestricted-json");
        let _forced =
            clairmap_core::test_support::force_no_access_control_under(&temp.0.join("keys"));
        let first = run(&with_dirs(&temp, &["clairmap", "init", "--json"]));
        assert_eq!(first.code, 0, "{}", first.stderr);
        assert_eq!(first.stdout.lines().count(), 1, "{}", first.stdout);
        let envelope = json_of(&first);
        assert_eq!(envelope["ok"], serde_json::json!(true));
        let warnings = envelope["data"]["warnings"].as_array().expect("warnings");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        let warning = warnings[0].as_object().expect("对象");
        let keys: Vec<&str> = warning.keys().map(String::as_str).collect();
        assert_eq!(keys, ["code", "message"]);
        assert_eq!(warning["code"], "NO_ACL_SUPPORT");
        let message = warning["message"].as_str().expect("说明");
        assert!(message.contains(&temp.arg("keys")), "{message}");
        assert_eq!(
            first.stderr.matches(message).count(),
            1,
            "stderr 里恰好一次：{}",
            first.stderr
        );
        assert_eq!(first.stderr.matches("风险提醒：").count(), 1);
        assert!(first.stderr.contains("备份"), "主密钥的位置提示照旧");

        for later in [
            &["clairmap", "init", "--json"][..],
            &["clairmap", "client", "info"],
            &["clairmap", "key", "path"],
        ] {
            let output = run(&with_dirs(&temp, later));
            assert_eq!(output.code, 0, "{later:?}：{}", output.stderr);
            assert!(
                !output.stderr.contains("风险提醒") && !output.stdout.contains("NO_ACL_SUPPORT"),
                "{later:?} 不再提醒：{} {}",
                output.stdout,
                output.stderr
            );
        }
    }

    /// 文本输出：`key import` 装到不能限制访问的密钥目录时，提醒只在 stderr 出现一次，stdout 的结果里不重复。
    // REQ: SEC-014
    #[test]
    fn sec_014_a_text_mode_import_into_a_key_dir_without_access_control_warns_once_on_stderr() {
        let source = TempDir::new("unrestricted-source");
        assert_eq!(run(&with_dirs(&source, &["clairmap", "init"])).code, 0);
        let backup = source.arg("master-key.backup");
        let exported = run(&with_dirs(&source, &["clairmap", "key", "export", &backup]));
        assert_eq!(exported.code, 0, "{}", exported.stderr);

        let temp = TempDir::new("unrestricted-import");
        let _forced =
            clairmap_core::test_support::force_no_access_control_under(&temp.0.join("keys"));
        let imported = run(&with_dirs(&temp, &["clairmap", "key", "import", &backup]));
        assert_eq!(imported.code, 0, "{}", imported.stderr);
        assert!(
            imported.stdout.contains("已导入主密钥"),
            "{}",
            imported.stdout
        );
        assert!(
            !imported.stdout.contains("风险") && !imported.stdout.contains("NO_ACL_SUPPORT"),
            "{}",
            imported.stdout
        );
        assert_eq!(
            imported.stderr.matches("风险提醒：").count(),
            1,
            "{}",
            imported.stderr
        );
        assert!(
            imported.stderr.contains(&temp.arg("keys")),
            "{}",
            imported.stderr
        );
    }

    #[test]
    fn plt_005_init_text_output_lists_steps_without_secrets() {
        let temp = TempDir::new("init-text");
        let output = run(&with_dirs(&temp, &["clairmap", "init"]));
        assert_eq!(output.code, 0, "{}", output.stderr);
        assert!(
            output.stdout.starts_with("初始化完成："),
            "{}",
            output.stdout
        );
        for label in [
            "主密钥：新建",
            "数据目录：新建",
            "客户端记录：新建",
            "全局库：新建",
            "默认项目：新建",
        ] {
            assert!(
                output.stdout.contains(label),
                "缺少 {label}：{}",
                output.stdout
            );
        }
        assert!(output.stdout.contains("客户端 ID："), "{}", output.stdout);
        assert!(output.stderr.contains("主密钥文件"), "{}", output.stderr);
        let again = run(&with_dirs(&temp, &["clairmap", "init"]));
        assert!(
            again.stdout.starts_with("已初始化，没有需要补齐的内容"),
            "{}",
            again.stdout
        );
        assert!(again.stderr.is_empty());
    }

    #[test]
    fn plt_006_client_info_json_outputs_the_id_and_fingerprint_and_initializes_first() {
        let temp = TempDir::new("client-info");
        let args = with_dirs(&temp, &["clairmap", "client", "info", "--json"]);
        let first = run(&args);
        assert_eq!(first.code, 0, "{}", first.stderr);
        let envelope = json_of(&first);
        let data = &envelope["data"];
        let id = data["client_id"].as_str().expect("有客户端 ID");
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "7", "UUIDv7");
        assert_eq!(data["fingerprint"].as_str().map(str::len), Some(64));
        assert_eq!(data["suite"], "std-v1");
        assert!(data["signing_public_key"].is_string() && data["agreement_public_key"].is_string());
        assert!(
            data.as_object().is_some_and(|fields| !fields
                .keys()
                .any(|key| key.contains("private") || key.contains("sealed"))),
            "只有公开部分：{data}"
        );
        // 全新环境上的任意需要状态的命令都会自动初始化，并提示一次。
        assert!(first.stderr.contains("master.key"), "{}", first.stderr);
        let second = run(&args);
        assert!(second.stderr.is_empty(), "{}", second.stderr);
        assert_eq!(json_of(&second)["data"], *data, "重复运行得到同一份身份");

        // 另一个全新环境得到不同的 ID（PLT-006）。
        let other = TempDir::new("client-info-other");
        let other_out = run(&with_dirs(
            &other,
            &["clairmap", "client", "info", "--json"],
        ));
        assert_ne!(json_of(&other_out)["data"]["client_id"], data["client_id"]);
        assert_ne!(
            json_of(&other_out)["data"]["fingerprint"],
            data["fingerprint"]
        );
    }

    #[test]
    fn plt_006_client_info_text_output_is_plain_lines() {
        let temp = TempDir::new("client-info-text");
        let output = run(&with_dirs(&temp, &["clairmap", "client", "info"]));
        assert_eq!(output.code, 0, "{}", output.stderr);
        for label in [
            "客户端 ID：",
            "创建时间：",
            "算法套件：std-v1",
            "设备指纹：",
            "签名公钥：",
            "协商公钥：",
        ] {
            assert!(
                output.stdout.contains(label),
                "缺少 {label}：{}",
                output.stdout
            );
        }
        assert_eq!(output.stdout.lines().count(), 6);
    }

    #[test]
    fn plt_005_a_lost_master_key_is_a_not_found_error_with_a_hint_and_nothing_is_recreated() {
        let temp = TempDir::new("lost-key");
        assert_eq!(run(&with_dirs(&temp, &["clairmap", "init"])).code, 0);
        let master = Path::new(&temp.arg("keys")).join("master.key");
        std::fs::remove_file(&master).expect("模拟主密钥丢失");

        let output = run(&with_dirs(&temp, &["clairmap", "client", "info", "--json"]));
        assert_eq!(
            output.code,
            ErrorCode::NotFound.exit_code(),
            "{}",
            output.stdout
        );
        let envelope = json_of(&output);
        assert_eq!(envelope["ok"], serde_json::json!(false));
        assert_eq!(envelope["error"]["code"], "NOT_FOUND");
        assert!(
            envelope["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains("master.key")),
            "{envelope}"
        );
        assert!(envelope["error"]["hint"].is_string());
        assert!(!master.exists(), "已有数据时不得悄悄生成新的主密钥");
        assert!(output.stderr.is_empty(), "--json 时错误只在信封里");

        let text = run(&with_dirs(&temp, &["clairmap", "client", "info"]));
        assert_eq!(text.code, ErrorCode::NotFound.exit_code());
        assert!(text.stdout.is_empty());
        assert!(text.stderr.contains("master.key"), "{}", text.stderr);
        assert!(text.stderr.contains("备份"), "{}", text.stderr);
    }

    #[test]
    fn plt_011_doctor_does_not_initialize_a_fresh_environment() {
        // 与 main 一致：先加固，再自检；否则“进程未加固”这条错误级发现取决于测试的执行顺序（单独运行就会失败）。
        clairmap_core::harden_process();
        let temp = TempDir::new("doctor-no-init");
        let output = run(&with_dirs(&temp, &["clairmap", "doctor", "--json"]));
        assert!(output.code == 0 || output.code == 11, "{}", output.stderr);
        assert!(
            !Path::new(&temp.arg("keys")).exists() && !Path::new(&temp.arg("data")).exists(),
            "doctor 不得创建任何目录或文件"
        );
        // 只读命令没有初始化的一次性提示；有错误级发现时，标准错误里只有那条错误信息与它的处理建议。
        if output.code == 0 {
            assert!(output.stderr.is_empty(), "{}", output.stderr);
        } else {
            assert!(output.stderr.contains("自检发现"), "{}", output.stderr);
            assert!(
                !output.stderr.contains("备份") && !output.stderr.contains("master.key"),
                "只读命令没有初始化提示：{}",
                output.stderr
            );
        }
        let findings = json_of(&output)["data"]["findings"].clone();
        assert!(findings.to_string().contains("NOT_INITIALIZED"));
    }

    #[test]
    fn plt_011_doctor_on_an_initialized_environment_has_no_state_findings() {
        clairmap_core::harden_process();
        let temp = TempDir::new("doctor-state");
        assert_eq!(run(&with_dirs(&temp, &["clairmap", "init"])).code, 0);
        let output = run(&with_dirs(&temp, &["clairmap", "doctor", "--json"]));
        let envelope = assert_no_errors_outside_sandbox(&output);
        let findings = envelope["data"]["findings"].as_array().expect("发现项数组");
        assert!(
            findings.iter().all(|finding| {
                let code = finding["code"].as_str().unwrap_or_default();
                ![
                    "MASTER_KEY",
                    "CLIENT_RECORD",
                    "GLOBAL_DB",
                    "DB_",
                    "PROJECT_",
                    "MIGRATIONS",
                    "INIT_",
                    "NOT_INIT",
                ]
                .iter()
                .any(|prefix| code.starts_with(prefix))
            }),
            "{findings:?}"
        );
    }

    #[test]
    fn plt_005_init_is_the_first_common_command_in_the_overview() {
        let output = run_args(&["clairmap"]);
        assert!(output.stdout.contains("  init"), "{}", output.stdout);
        let init = output.stdout.find("  init").expect("有 init");
        let doctor = output.stdout.find("  doctor").expect("有 doctor");
        assert!(init < doctor, "{}", output.stdout);
        assert!(output.stdout.contains("clairmap init"));
    }

    // -----------------------------------------------------------------------------------------
    // 项目与配置命令（PRJ-001–PRJ-006、SEC-011、ARC-013）
    // -----------------------------------------------------------------------------------------

    use crate::confirm::fake::ScriptedConsole;

    /// 在给定终端上执行一条带两个目录参数的命令。
    fn clairmap(temp: &TempDir, console: &ScriptedConsole, command: &[&str]) -> Output {
        run_with(&with_dirs(temp, command), console)
    }

    /// 非交互执行（脚本、agent 的场景）。
    fn batch(temp: &TempDir, command: &[&str]) -> Output {
        clairmap(temp, &ScriptedConsole::non_interactive(), command)
    }

    /// 新建一个项目并返回它的 ID。
    fn create_project(temp: &TempDir, company: &str, short: &str) -> String {
        let output = batch(
            temp,
            &[
                "clairmap",
                "project",
                "create",
                "--company-name",
                company,
                "--short-name",
                short,
                "--json",
            ],
        );
        assert_eq!(output.code, 0, "{}", output.stderr);
        json_of(&output)["data"]["id"]
            .as_str()
            .expect("项目 ID")
            .to_string()
    }

    fn project_ids(temp: &TempDir) -> Vec<String> {
        let output = batch(temp, &["clairmap", "project", "list", "--json"]);
        json_of(&output)["data"]["projects"]
            .as_array()
            .expect("项目列表")
            .iter()
            .map(|project| project["id"].as_str().expect("ID").to_string())
            .collect()
    }

    #[test]
    fn prj_002_project_create_prints_the_new_project_and_json_has_the_id() {
        let temp = TempDir::new("project-create");
        let output = batch(
            &temp,
            &[
                "clairmap",
                "project",
                "create",
                "--company-name",
                "临澜示例科技有限公司",
                "--short-name",
                "临澜科技",
                "--alias",
                "临澜",
                "--alias",
                "Linlan",
                "--uscc",
                "91350100M000100Y43",
            ],
        );
        assert_eq!(output.code, 0, "{}", output.stderr);
        for expected in [
            "项目 ID：",
            "公司全称：临澜示例科技有限公司",
            "公司简称：临澜科技",
            "项目名称：临澜科技",
            "统一社会信用代码：91350100M000100Y43",
            "别名：Linlan、临澜",
            "状态：可用",
        ] {
            assert!(
                output.stdout.contains(expected),
                "缺少 {expected}：{}",
                output.stdout
            );
        }
        // 首次运行自动初始化：主密钥提示写在 stderr。
        assert!(output.stderr.contains("master.key"), "{}", output.stderr);
        // 缺少必填参数：clap 的用法错误，带用法与示例。
        let missing = batch(
            &temp,
            &["clairmap", "project", "create", "--short-name", "甲"],
        );
        assert_eq!(missing.code, 2);
        assert!(
            missing.stderr.contains("--company-name"),
            "{}",
            missing.stderr
        );
        // 非法的信用代码：用法错误，信封里是 USAGE，退出码 2。
        let bad = batch(
            &temp,
            &[
                "clairmap",
                "project",
                "create",
                "--company-name",
                "乙公司",
                "--short-name",
                "乙",
                "--uscc",
                "91350100M000100Y44",
                "--json",
            ],
        );
        assert_eq!(bad.code, 2);
        assert_eq!(json_of(&bad)["error"]["code"], "USAGE");
        // 重名：CONFLICT，退出码 4，信息里有已有项目的 ID。
        let first = create_project(&temp, "丙公司", "丙");
        let dup = batch(
            &temp,
            &[
                "clairmap",
                "project",
                "create",
                "--company-name",
                "丙公司",
                "--short-name",
                "丙",
                "--json",
            ],
        );
        assert_eq!(dup.code, 4);
        let envelope = json_of(&dup);
        assert_eq!(envelope["error"]["code"], "CONFLICT");
        assert!(
            envelope["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains(&first)),
            "{envelope}"
        );
    }

    #[test]
    fn prj_004_the_project_option_and_project_use_work_from_the_command_line() {
        let temp = TempDir::new("project-use");
        let a = create_project(&temp, "甲公司", "甲");
        let b = create_project(&temp, "乙公司", "乙");

        let used = batch(&temp, &["clairmap", "project", "use", "甲"]);
        assert_eq!(used.code, 0, "{}", used.stderr);
        assert!(used.stdout.contains("当前项目已设为"), "{}", used.stdout);
        assert!(used.stdout.contains(&a), "{}", used.stdout);

        let show = |extra: &[&str]| {
            let mut command = vec!["clairmap", "project", "show", "--json"];
            command.extend_from_slice(extra);
            json_of(&batch(&temp, &command))["data"]["id"]
                .as_str()
                .expect("ID")
                .to_string()
        };
        assert_eq!(show(&[]), a, "没有 --project：当前项目");
        assert_eq!(show(&["--project", &b]), b, "命令级覆盖");
        assert_eq!(show(&["--project", "乙"]), b, "按名称");
        assert_eq!(show(&[]), a, "覆盖不改变上下文");

        let list = batch(&temp, &["clairmap", "project", "list"]);
        assert!(
            list.stdout
                .contains(&format!("当前项目：{a}（project use 设定）")),
            "{}",
            list.stdout
        );
        assert!(list.stdout.contains(&format!("* {a}")), "{}", list.stdout);
        assert!(list.stdout.contains("[默认项目]"), "{}", list.stdout);

        let missing = batch(
            &temp,
            &["clairmap", "project", "use", "不存在的项目", "--json"],
        );
        assert_eq!(missing.code, 3);
        assert_eq!(json_of(&missing)["error"]["code"], "NOT_FOUND");
        let none = batch(&temp, &["clairmap", "project", "use"]);
        assert_eq!(none.code, 2, "project use 必须给出项目");
    }

    #[test]
    fn prj_001_project_set_fills_in_the_default_project_and_promotes_it() {
        let temp = TempDir::new("project-promote");
        let before = batch(&temp, &["clairmap", "project", "show"]);
        assert!(before.stdout.contains("默认项目"), "{}", before.stdout);
        assert!(
            before.stdout.contains("clairmap project set"),
            "{}",
            before.stdout
        );
        let default_id = project_ids(&temp)[0].clone();

        let promoted = batch(
            &temp,
            &[
                "clairmap",
                "project",
                "set",
                "--company-name",
                "临澜示例科技有限公司",
                "--short-name",
                "临澜科技",
            ],
        );
        assert_eq!(promoted.code, 0, "{}", promoted.stderr);
        assert!(
            promoted.stdout.contains("默认项目已转为正式项目"),
            "{}",
            promoted.stdout
        );
        assert!(
            promoted.stdout.contains("已新建一个空的默认项目"),
            "{}",
            promoted.stdout
        );
        assert!(promoted.stdout.contains(&default_id), "{}", promoted.stdout);
        assert_eq!(project_ids(&temp).len(), 2);

        // 清除备注：给空字符串。
        batch(
            &temp,
            &[
                "clairmap",
                "project",
                "set",
                "--project",
                &default_id,
                "--remark",
                "临时备注",
            ],
        );
        let cleared = batch(
            &temp,
            &[
                "clairmap",
                "project",
                "set",
                "--project",
                &default_id,
                "--remark",
                "",
                "--json",
            ],
        );
        assert_eq!(cleared.code, 0, "{}", cleared.stderr);
        assert_eq!(
            json_of(&cleared)["data"]["changed"],
            serde_json::json!(["remark"])
        );
        // 没有给任何属性：用法错误。
        let nothing = batch(
            &temp,
            &["clairmap", "project", "set", "--project", &default_id],
        );
        assert_eq!(nothing.code, 2);
        assert!(
            nothing.stderr.contains("没有给出要修改的属性"),
            "{}",
            nothing.stderr
        );
    }

    #[test]
    fn prj_006_archived_projects_reject_writes_with_exit_code_5() {
        let temp = TempDir::new("project-archive");
        let a = create_project(&temp, "甲公司", "甲");
        let archived = batch(&temp, &["clairmap", "project", "archive", "--project", &a]);
        assert_eq!(archived.code, 0, "{}", archived.stderr);
        assert!(
            archived.stdout.contains("已变为已归档"),
            "{}",
            archived.stdout
        );
        let rejected = batch(
            &temp,
            &[
                "clairmap",
                "project",
                "set",
                "--project",
                &a,
                "--remark",
                "x",
                "--json",
            ],
        );
        assert_eq!(rejected.code, 5);
        assert_eq!(json_of(&rejected)["error"]["code"], "DENIED");
        let list = batch(&temp, &["clairmap", "project", "list"]);
        assert!(list.stdout.contains("[已归档（只读）]"), "{}", list.stdout);
        let restored = batch(
            &temp,
            &["clairmap", "project", "unarchive", "--project", &a],
        );
        assert_eq!(restored.code, 0);
        assert_eq!(
            batch(
                &temp,
                &[
                    "clairmap",
                    "project",
                    "set",
                    "--project",
                    &a,
                    "--remark",
                    "x"
                ]
            )
            .code,
            0
        );
    }

    #[test]
    fn sec_011_delete_without_yes_and_without_a_terminal_is_a_usage_error_and_deletes_nothing() {
        let temp = TempDir::new("delete-no-tty");
        let a = create_project(&temp, "甲公司", "甲");
        let console = ScriptedConsole::non_interactive();
        let output = clairmap(
            &temp,
            &console,
            &["clairmap", "project", "delete", "--project", &a, "--json"],
        );
        assert_eq!(output.code, 2);
        let envelope = json_of(&output);
        assert_eq!(envelope["error"]["code"], "USAGE");
        assert!(
            envelope["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains("--yes")),
            "{envelope}"
        );
        assert_eq!(console.asked(), 0, "没有终端时不出现任何交互提示");
        assert!(project_ids(&temp).contains(&a), "什么都没有删");
        // 文本模式同样。
        let text = clairmap(
            &temp,
            &console,
            &["clairmap", "project", "delete", "--project", &a],
        );
        assert_eq!(text.code, 2);
        assert!(text.stderr.contains("必须加 --yes"), "{}", text.stderr);
        assert!(text.stdout.is_empty());
    }

    /// 把最低沙箱等级设为 L0 只能由人在交互终端里确认（sandbox.md 第 5.5 节）：`--yes` 不能代答，非交互以 `USAGE` 失败，
    /// 答 no 以 `DENIED` 取消；答 yes 才生效，审计记旧值与新值；改回更高等级不需要确认。
    #[test]
    fn sbx_004_setting_the_minimum_level_to_l0_needs_a_human_at_a_terminal() {
        let temp = TempDir::new("min-level-l0");
        let level = |temp: &TempDir| {
            let output = batch(
                temp,
                &["clairmap", "config", "get", "sandbox.min_level", "--json"],
            );
            json_of(&output)["data"]["value"].clone()
        };
        let set_l0 = ["clairmap", "config", "set", "sandbox.min_level", "L0"];

        // --yes 不能代答：config set 没有这个开关，有终端也不例外。
        let console = ScriptedConsole::interactive(&["yes\n"]);
        let with_yes = clairmap(&temp, &console, &[&set_l0[..], &["--yes"]].concat());
        assert_eq!(with_yes.code, 2, "{}", with_yes.stderr);
        assert_eq!(console.asked(), 0);

        // 非交互：USAGE，不询问，什么都没做。
        let console = ScriptedConsole::non_interactive();
        let output = clairmap(&temp, &console, &[&set_l0[..], &["--json"]].concat());
        assert_eq!(output.code, 2, "{}", output.stderr);
        let envelope = json_of(&output);
        assert_eq!(envelope["error"]["code"], "USAGE");
        let message = envelope["error"]["message"].as_str().expect("说明");
        assert!(
            message.contains("交互终端") && message.contains("--yes 不能代答"),
            "{message}"
        );
        assert_eq!(console.asked(), 0);
        assert_eq!(level(&temp), serde_json::json!("L1"));

        // 终端里答 no：DENIED，什么都没做。
        let console = ScriptedConsole::interactive(&["y\n"]);
        let output = clairmap(&temp, &console, &set_l0);
        assert_eq!(output.code, 5, "{}", output.stderr);
        assert_eq!(console.asked(), 1);
        let prompt = console.prompts.borrow()[0].clone();
        assert!(
            prompt.contains("L0") && prompt.contains("读隔离") && prompt.contains("输入 yes"),
            "{prompt}"
        );
        assert_eq!(level(&temp), serde_json::json!("L1"));

        // 终端里答 yes：生效，审计记旧值与新值。
        let console = ScriptedConsole::interactive(&["yes\n"]);
        let output = clairmap(&temp, &console, &set_l0);
        assert_eq!(output.code, 0, "{}", output.stderr);
        assert_eq!(console.asked(), 1);
        assert_eq!(level(&temp), serde_json::json!("L0"));
        let events = batch(
            &temp,
            &[
                "clairmap",
                "log",
                "query",
                "--global",
                "--action",
                "config_change",
                "--json",
            ],
        );
        assert_eq!(events.code, 0, "{}", events.stderr);
        let text = events.stdout.clone();
        assert!(
            text.contains("\"old\"") && text.contains("\"unset\"") && text.contains("\"L0\""),
            "{text}"
        );

        // 改回 L2 不需要确认，非交互也行。
        let console = ScriptedConsole::non_interactive();
        let output = clairmap(
            &temp,
            &console,
            &["clairmap", "config", "set", "sandbox.min_level", "L2"],
        );
        assert_eq!(output.code, 0, "{}", output.stderr);
        assert_eq!(console.asked(), 0);
        assert_eq!(level(&temp), serde_json::json!("L2"));
    }

    #[test]
    fn sec_011_delete_with_yes_runs_without_asking_and_reports_the_destruction() {
        let temp = TempDir::new("delete-yes");
        let a = create_project(&temp, "机密客户示例有限公司", "机密客户");
        let console = ScriptedConsole::interactive(&[]);
        let output = clairmap(
            &temp,
            &console,
            &["clairmap", "project", "delete", "--project", &a, "--yes"],
        );
        assert_eq!(output.code, 0, "{}", output.stderr);
        assert_eq!(console.asked(), 0, "带了 --yes 就不询问");
        assert!(
            output.stdout.contains(&format!("已彻底删除项目 {a}")),
            "{}",
            output.stdout
        );
        assert!(!project_ids(&temp).contains(&a));
        // 销毁记录可以查到，且文本里没有名称。
        let records = batch(&temp, &["clairmap", "project", "list", "--destroyed"]);
        assert!(
            records.stdout.contains("销毁记录（1 条，不含名称）"),
            "{}",
            records.stdout
        );
        assert!(records.stdout.contains(&a));
        assert!(!records.stdout.contains("机密客户"), "{}", records.stdout);
        // 再删一次：NOT_FOUND。
        let again = batch(
            &temp,
            &[
                "clairmap",
                "project",
                "delete",
                "--project",
                &a,
                "--yes",
                "--json",
            ],
        );
        assert_eq!(again.code, 3);
    }

    #[test]
    fn sec_011_an_interactive_terminal_shows_what_will_be_destroyed_and_needs_a_typed_yes() {
        let temp = TempDir::new("delete-interactive");
        let a = create_project(&temp, "机密客户示例有限公司", "机密客户");

        // 回答 yes：执行；提示里有名称、ID、规模与后果。
        let console = ScriptedConsole::interactive(&["  YES \n"]);
        let output = clairmap(
            &temp,
            &console,
            &["clairmap", "project", "delete", "--project", "机密客户"],
        );
        assert_eq!(output.code, 0, "{}", output.stderr);
        assert_eq!(console.asked(), 1);
        let prompt = console.prompts.borrow()[0].clone();
        for part in [
            "机密客户示例有限公司",
            "机密客户",
            &a,
            "不可恢复",
            "输入 yes 确认",
        ] {
            assert!(prompt.contains(part), "提示缺少 {part}：{prompt}");
        }
        assert!(!project_ids(&temp).contains(&a));

        // 其他回答与输入流结束：取消，退出码 5，项目原样保留。
        for answer in [&["no\n"][..], &["y\n"], &["\n"], &["删除\n"], &[]] {
            let b = create_project(&temp, "乙公司", "乙");
            let console = ScriptedConsole::interactive(answer);
            let output = clairmap(
                &temp,
                &console,
                &["clairmap", "project", "delete", "--project", &b, "--json"],
            );
            assert_eq!(output.code, 5, "{answer:?}：{}", output.stdout);
            assert_eq!(json_of(&output)["error"]["code"], "DENIED");
            assert_eq!(console.asked(), 1);
            assert!(
                project_ids(&temp).contains(&b),
                "{answer:?}：取消后项目还在"
            );
            batch(
                &temp,
                &["clairmap", "project", "delete", "--project", &b, "--yes"],
            );
        }
        // “是”也算确认。
        let c = create_project(&temp, "丙公司", "丙");
        let console = ScriptedConsole::interactive(&["是"]);
        assert_eq!(
            clairmap(
                &temp,
                &console,
                &["clairmap", "project", "delete", "--project", &c]
            )
            .code,
            0
        );
    }

    #[test]
    fn prj_001_the_default_project_cannot_be_deleted_even_with_yes_and_is_never_asked_about() {
        let temp = TempDir::new("delete-default");
        batch(&temp, &["clairmap", "init"]);
        let default_id = project_ids(&temp)[0].clone();
        let console = ScriptedConsole::interactive(&["yes\n"]);
        let interactive = clairmap(
            &temp,
            &console,
            &[
                "clairmap",
                "project",
                "delete",
                "--project",
                &default_id,
                "--json",
            ],
        );
        assert_eq!(interactive.code, 5);
        assert_eq!(console.asked(), 0, "一定会被拒绝的操作不必询问");
        let with_yes = batch(
            &temp,
            &[
                "clairmap",
                "project",
                "delete",
                "--project",
                &default_id,
                "--yes",
                "--json",
            ],
        );
        assert_eq!(with_yes.code, 5);
        assert_eq!(json_of(&with_yes)["error"]["code"], "DENIED");
        assert!(project_ids(&temp).contains(&default_id));
    }

    #[test]
    fn sec_011_delete_requires_the_project_to_be_named_explicitly() {
        let temp = TempDir::new("delete-explicit");
        let output = batch(&temp, &["clairmap", "project", "delete", "--yes"]);
        assert_eq!(output.code, 2);
        assert!(output.stderr.contains("--project"), "{}", output.stderr);
        assert!(
            !Path::new(&temp.arg("keys")).exists(),
            "用法错误发生在初始化之前"
        );
    }

    #[test]
    fn arc_013_config_commands_read_and_write_the_global_file() {
        let temp = TempDir::new("config-cli");
        // 读：不触发初始化，不创建任何文件。
        let list = batch(&temp, &["clairmap", "config", "list"]);
        assert_eq!(list.code, 0, "{}", list.stderr);
        assert!(
            list.stdout.contains("不存在，全部取缺省值"),
            "{}",
            list.stdout
        );
        assert!(
            list.stdout.contains("display.mask_secrets = false  [缺省]"),
            "{}",
            list.stdout
        );
        assert!(!Path::new(&temp.arg("keys")).exists() && !Path::new(&temp.arg("data")).exists());
        let get = batch(&temp, &["clairmap", "config", "get", "ocr.enabled"]);
        assert!(
            get.stdout.contains("ocr.enabled = true（缺省值）"),
            "{}",
            get.stdout
        );

        // 写：开启遮挡模式。
        let set = batch(
            &temp,
            &["clairmap", "config", "set", "display.mask_secrets", "true"],
        );
        assert_eq!(set.code, 0, "{}", set.stderr);
        assert!(set.stdout.contains("已写入配置文件"), "{}", set.stdout);
        assert!(
            set.stdout.contains("display.mask_secrets = true（已设置）"),
            "{}",
            set.stdout
        );
        let again = batch(
            &temp,
            &["clairmap", "config", "set", "display.mask_secrets", "true"],
        );
        assert!(again.stdout.contains("没有变化"), "{}", again.stdout);
        let json = batch(
            &temp,
            &[
                "clairmap",
                "config",
                "get",
                "display.mask_secrets",
                "--json",
            ],
        );
        assert_eq!(json_of(&json)["data"]["value"], true);
        assert_eq!(json_of(&json)["data"]["is_set"], true);

        // 校验：未知键与非法值是用法错误，退出码 2。
        let unknown = batch(
            &temp,
            &[
                "clairmap",
                "config",
                "set",
                "display.nonsense",
                "1",
                "--json",
            ],
        );
        assert_eq!(unknown.code, 2);
        assert_eq!(json_of(&unknown)["error"]["code"], "USAGE");
        let bad = batch(
            &temp,
            &["clairmap", "config", "set", "sandbox.min_level", "L9"],
        );
        assert_eq!(bad.code, 2);
        assert!(bad.stderr.contains("L0、L1、L2、L3"), "{}", bad.stderr);
        // 带空格的列表值作为一个参数传入。
        let list_value = batch(
            &temp,
            &[
                "clairmap",
                "config",
                "set",
                "import.exclude",
                "[\"*.tmp\", \"~$*\"]",
            ],
        );
        assert_eq!(list_value.code, 0, "{}", list_value.stderr);
        let unset = batch(&temp, &["clairmap", "config", "unset", "import.exclude"]);
        assert_eq!(unset.code, 0, "{}", unset.stderr);
    }

    #[test]
    fn arc_007_every_destructive_command_declares_the_confirmation_surface_the_cli_relies_on() {
        // 注册表里的破坏性命令都有确认内容函数与 `--yes`：这只是声明层的检查。
        // 没有 --yes 时不执行、终端里要键入 yes 才执行的行为，由
        // `plt_009_no_registered_command_prompts_without_a_terminal_and_destructive_ones_demand_yes`
        // 对整个注册表实际运行，由 `sec_011_*` 对 project delete 端到端验证。
        for spec in commands::registry()
            .iter()
            .filter(|spec| spec.effect == commands::Effect::Destructive)
        {
            assert!(spec.confirm.is_some(), "{}", spec.name);
            assert!(
                spec.args.iter().any(|arg| arg.name == "yes"),
                "{}",
                spec.name
            );
        }
    }

    #[test]
    fn sec_011_the_cli_deletes_the_project_that_was_shown_even_if_names_change_while_the_user_thinks()
     {
        // 提示显示之后、用户回答之前，别的进程把 A 改了名，又新建了一个简称同为“甲”的项目 B：
        // 回头按“甲”再解析会删掉 B；CLI 用确认时固定下来的项目 ID 执行，删的仍是用户看到并同意的 A（RUN-13）。
        let temp = TempDir::new("delete-pinned");
        let a = create_project(&temp, "甲公司", "甲");
        let rename = with_dirs(
            &temp,
            &[
                "clairmap",
                "project",
                "set",
                "--project",
                &a,
                "--short-name",
                "改名后的甲",
                "--project-name",
                "改名后的甲",
            ],
        );
        let create_b = with_dirs(
            &temp,
            &[
                "clairmap",
                "project",
                "create",
                "--company-name",
                "另一家公司",
                "--short-name",
                "甲",
            ],
        );
        let console = ScriptedConsole::interactive(&["yes\n"]).while_thinking(move || {
            for args in [rename, create_b] {
                let output = run(&args);
                assert_eq!(output.code, 0, "{}", output.stderr);
            }
        });
        let output = clairmap(
            &temp,
            &console,
            &["clairmap", "project", "delete", "--project", "甲", "--json"],
        );
        assert_eq!(output.code, 0, "{}", output.stderr);
        assert_eq!(json_of(&output)["data"]["project_id"], serde_json::json!(a));
        assert!(console.prompts.borrow()[0].contains(&a), "提示里是 A 的 ID");
        let remaining = batch(&temp, &["clairmap", "project", "list", "--json"]);
        let names: Vec<String> = json_of(&remaining)["data"]["projects"]
            .as_array()
            .expect("项目列表")
            .iter()
            .filter_map(|project| project["company_name"].as_str().map(ToString::to_string))
            .collect();
        assert!(
            names.contains(&"另一家公司".to_string()),
            "B 完好：{names:?}"
        );
        assert!(
            !names.contains(&"甲公司".to_string()),
            "A 已删除：{names:?}"
        );
    }

    #[test]
    fn plt_018_project_and_config_help_pages_list_examples_last() {
        for args in [
            ["clairmap", "project", "create", "-h"],
            ["clairmap", "project", "delete", "--help"],
            ["clairmap", "config", "set", "-h"],
        ] {
            let output = run_args(&args);
            assert_eq!(output.code, 0, "{args:?}");
            assert_ends_with_examples(&output.stdout);
        }
        let group = run_args(&["clairmap", "project", "--help"]);
        for command in [
            "project create",
            "project list",
            "project use",
            "project delete",
        ] {
            assert!(
                group.stdout.contains(command),
                "{command}：{}",
                group.stdout
            );
        }
        let delete = run_args(&["clairmap", "project", "delete", "-h"]);
        assert!(delete.stdout.contains("--yes"), "{}", delete.stdout);
        assert!(delete.stdout.contains("--project"), "{}", delete.stdout);
    }

    // -----------------------------------------------------------------------------------------
    // 导入、批次、文档与随手记（ING-001/004/005、NTE-001/002、PLT-009/018、PRJ-006、LOG-004）
    // -----------------------------------------------------------------------------------------

    use std::io::Read;
    use std::sync::atomic::AtomicUsize;

    use clairmap_contracts::ingest::{
        BatchCounts, BatchInfo, BatchList, BatchSummary, DocumentDetail, DocumentList,
        DocumentNote, DocumentProvenance, DocumentSummary, DuplicateInfo, ImportItem, ImportReport,
        ObjectInfo, PageInfo, ProvenanceEntry,
    };
    use clairmap_contracts::note::{NoteAddResult, NoteOrigin, NoteVersionState};

    use crate::stdio::fake::{RecordingPainter, ScriptedIo};

    /// 非交互、标准输入为空、没有进度画笔地执行（脚本与 agent 的场景）。
    fn plain(temp: &TempDir, command: &[&str]) -> Output {
        clairmap_io(
            temp,
            &ScriptedConsole::non_interactive(),
            &ScriptedIo::default(),
            command,
        )
    }

    fn clairmap_io(
        temp: &TempDir,
        console: &ScriptedConsole,
        io: &dyn Io,
        command: &[&str],
    ) -> Output {
        run_with_io(&with_dirs(temp, command), console, io)
    }

    fn write_file(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().expect("有父目录")).expect("建目录");
        std::fs::write(path, body).expect("写文件");
    }

    /// 资料目录：三个文件，其中两个内容相同。返回目录路径。
    fn corpus(temp: &TempDir) -> String {
        let root = temp.0.join("资料");
        write_file(&root.join("合同.txt"), "合同正文");
        write_file(&root.join("报价").join("报价单.txt"), "报价单正文");
        write_file(&root.join("报价").join("合同副本.txt"), "合同正文");
        root.display().to_string()
    }

    fn data_of(output: &Output) -> Value {
        json_of(output)["data"].clone()
    }

    #[test]
    fn ing_001_cli_import_prints_a_summary_and_the_json_roundtrips_the_contract() {
        let temp = TempDir::new("import-basic");
        let root = corpus(&temp);
        let text = plain(
            &temp,
            &[
                "clairmap",
                "import",
                &root,
                "--recursive",
                "--source",
                "客户提供",
            ],
        );
        assert_eq!(text.code, 0, "{}", text.stderr);
        assert!(text.stdout.starts_with("批次 "), "{}", text.stdout);
        assert!(
            text.stdout
                .contains("扫描 3 个文件：新增 2、重复 1、跳过 0、失败 0"),
            "{}",
            text.stdout
        );
        assert!(text.stdout.contains("来源：客户提供"), "{}", text.stdout);
        assert!(
            text.stdout.contains("新增（列出 2 项）："),
            "{}",
            text.stdout
        );
        assert!(
            text.stdout.contains("重复（列出 1 项）："),
            "{}",
            text.stdout
        );
        // 重复项一行写明与哪个文档相同、首次导入的时间、原文件名、批次与来源。
        assert!(text.stdout.contains("相同（首次导入 "), "{}", text.stdout);
        assert!(text.stdout.contains("来源 客户提供"), "{}", text.stdout);
        // 首次运行：主密钥提示仍在 stderr；下一步建议在 stderr。
        assert!(text.stderr.contains("master.key"), "{}", text.stderr);
        assert!(text.stderr.contains("下一步："), "{}", text.stderr);
        assert!(
            text.stderr.contains("clairmap doc list --batch "),
            "{}",
            text.stderr
        );

        let json = plain(
            &temp,
            &["clairmap", "import", &root, "--recursive", "--json"],
        );
        assert_eq!(json.code, 0, "{}", json.stderr);
        let envelope = json_of(&json);
        assert_eq!(envelope["ok"], serde_json::json!(true));
        let report: ImportReport = serde_json::from_value(data_of(&json)).expect("输出符合契约");
        assert_eq!((report.counts.imported, report.counts.duplicate), (0, 3));
        assert_eq!(json.stdout.lines().count(), 1, "stdout 只有一个信封");
        assert!(!json.stdout.contains("下一步"), "建议在 stderr，不进 JSON");
        assert!(json.stderr.contains("下一步："), "{}", json.stderr);
    }

    #[test]
    fn ing_004_cli_partial_import_exits_10_with_the_full_report_and_a_batch_show_hint() {
        let temp = TempDir::new("import-partial");
        let root = corpus(&temp);
        let missing = temp.arg("不存在的资料");

        let json = plain(
            &temp,
            &[
                "clairmap",
                "import",
                &root,
                &missing,
                "--recursive",
                "--json",
            ],
        );
        assert_eq!(json.code, 10, "{}", json.stderr);
        let envelope = json_of(&json);
        assert_eq!(envelope["ok"], serde_json::json!(false));
        assert_eq!(envelope["error"]["code"], "PARTIAL");
        let report: ImportReport =
            serde_json::from_value(envelope["data"].clone()).expect("data 完整");
        assert_eq!((report.counts.failed, report.counts.imported), (1, 2));
        let hint = envelope["error"]["hint"].as_str().expect("有建议");
        assert!(
            hint.contains(&format!(
                "clairmap batch show {} --status failed",
                report.batch.batch_id
            )),
            "{hint}"
        );

        let text = plain(
            &temp,
            &["clairmap", "import", &root, &missing, "--recursive"],
        );
        assert_eq!(text.code, 10);
        assert!(
            text.stdout.contains("失败（列出 1 项）："),
            "{}",
            text.stdout
        );
        assert!(
            text.stdout.contains("不存在（not_found）"),
            "{}",
            text.stdout
        );
        assert!(text.stderr.contains("1 个条目失败"), "{}", text.stderr);
        assert!(text.stderr.contains("--status failed"), "{}", text.stderr);

        // 所有根都不存在：NOT_FOUND，没有批次。
        let none = plain(&temp, &["clairmap", "import", &missing, "--json"]);
        assert_eq!(none.code, 3);
        assert_eq!(json_of(&none)["error"]["code"], "NOT_FOUND");
        let batches = plain(
            &temp,
            &["clairmap", "batch", "list", "--kind", "all", "--json"],
        );
        let list: BatchList = serde_json::from_value(data_of(&batches)).expect("契约");
        assert_eq!(list.total, 2, "只有前两次导入建了批次");
    }

    #[test]
    fn ing_004_cli_batch_and_doc_commands_render_text_and_json() {
        let temp = TempDir::new("batch-doc");
        let root = corpus(&temp);
        assert_eq!(
            plain(&temp, &["clairmap", "import", &root, "--recursive"]).code,
            0
        );

        let list = plain(&temp, &["clairmap", "batch", "list"]);
        assert_eq!(list.code, 0, "{}", list.stderr);
        assert!(list.stdout.starts_with("共 1 个批次"), "{}", list.stdout);
        assert!(list.stdout.contains("导入  已完成"), "{}", list.stdout);
        assert!(
            list.stdout.contains("新增 2、重复 1、跳过 0、失败 0"),
            "{}",
            list.stdout
        );

        let shown = plain(
            &temp,
            &[
                "clairmap",
                "batch",
                "show",
                "@last",
                "--status",
                "duplicate",
            ],
        );
        assert_eq!(shown.code, 0, "{}", shown.stderr);
        assert!(
            shown.stdout.contains("重复（列出 1 项）："),
            "{}",
            shown.stdout
        );
        assert!(!shown.stdout.contains("新增（列出"), "{}", shown.stdout);
        let page = plain(
            &temp,
            &[
                "clairmap", "batch", "show", "@last", "--limit", "1", "--json",
            ],
        );
        let report: ImportReport = serde_json::from_value(data_of(&page)).expect("契约");
        assert_eq!(
            (report.items.len(), report.omitted, report.page.total),
            (1, 2, 3)
        );
        let more = plain(
            &temp,
            &["clairmap", "batch", "show", "@last", "--limit", "1"],
        );
        assert!(
            more.stdout
                .contains("另有 2 项没有列出，见 clairmap batch show "),
            "{}",
            more.stdout
        );

        let docs = plain(&temp, &["clairmap", "doc", "list", "--json"]);
        let documents: DocumentList = serde_json::from_value(data_of(&docs)).expect("契约");
        assert_eq!(documents.documents.len(), 2);
        let id = documents.documents[0].document_id.clone();
        let doc_text = plain(&temp, &["clairmap", "doc", "list"]);
        assert!(
            doc_text.stdout.starts_with("共 2 个文档"),
            "{}",
            doc_text.stdout
        );
        assert!(doc_text.stdout.contains(&id), "{}", doc_text.stdout);

        let detail_json = plain(&temp, &["clairmap", "doc", "show", &id, "--json"]);
        let detail: DocumentDetail = serde_json::from_value(data_of(&detail_json)).expect("契约");
        assert_eq!(detail.document.document_id, id);
        let detail_text = plain(&temp, &["clairmap", "doc", "show", &id]);
        for expected in [
            "文档 ID：",
            "SHA-256：",
            "加密对象：密文",
            "首次出处：",
            "文件名：",
        ] {
            assert!(
                detail_text.stdout.contains(expected),
                "缺少 {expected}：{}",
                detail_text.stdout
            );
        }
        let prov_json = plain(&temp, &["clairmap", "doc", "provenance", &id, "--json"]);
        let prov: DocumentProvenance = serde_json::from_value(data_of(&prov_json)).expect("契约");
        assert!(prov.page.total >= 1);
        let prov_text = plain(&temp, &["clairmap", "doc", "provenance", &id]);
        assert!(
            prov_text.stdout.contains("条出处："),
            "{}",
            prov_text.stdout
        );
        assert!(
            prov_text.stdout.contains("来源：无"),
            "没有来源显示“无”：{}",
            prov_text.stdout
        );
    }

    #[test]
    fn plt_009_new_commands_use_the_json_envelope_for_success_and_failure() {
        let temp = TempDir::new("envelope");
        let root = corpus(&temp);
        let stdin = ScriptedIo::with_stdin("信封测试笔记".as_bytes());
        let console = ScriptedConsole::non_interactive();
        let note = clairmap_io(
            &temp,
            &console,
            &stdin,
            &["clairmap", "note", "add", "--text", "-", "--json"],
        );
        assert_eq!(note.code, 0, "{}", note.stderr);
        let result: NoteAddResult = serde_json::from_value(data_of(&note)).expect("契约");
        assert!(result.created_note);
        for args in [
            vec!["clairmap", "import", &root, "--json"],
            vec!["clairmap", "batch", "list", "--json"],
            vec!["clairmap", "batch", "show", "@last", "--json"],
            vec!["clairmap", "doc", "list", "--json"],
        ] {
            let output = plain(&temp, &args);
            assert_eq!(output.code, 0, "{args:?}：{}", output.stderr);
            let envelope = json_of(&output);
            assert_eq!(envelope["ok"], serde_json::json!(true), "{args:?}");
            assert!(envelope["data"].is_object(), "{args:?}");
            assert_eq!(output.stdout.lines().count(), 1, "{args:?}");
        }
        for (args, code, name) in [
            (
                vec![
                    "clairmap",
                    "batch",
                    "show",
                    "01900000-0000-7000-8000-000000000000",
                    "--json",
                ],
                3,
                "NOT_FOUND",
            ),
            (
                vec![
                    "clairmap",
                    "doc",
                    "show",
                    "doc_ffffffffffffffffffffffffffffffff",
                    "--json",
                ],
                3,
                "NOT_FOUND",
            ),
            (
                vec![
                    "clairmap", "batch", "show", "@last", "--limit", "0", "--json",
                ],
                2,
                "USAGE",
            ),
            (vec!["clairmap", "note", "add", "--json"], 2, "USAGE"),
        ] {
            let output = plain(&temp, &args);
            assert_eq!(output.code, code, "{args:?}：{}", output.stdout);
            let envelope = json_of(&output);
            assert_eq!(envelope["ok"], serde_json::json!(false), "{args:?}");
            assert_eq!(envelope["error"]["code"], name, "{args:?}");
        }
    }

    #[test]
    fn plt_018_next_steps_go_to_stderr_and_quiet_removes_them_but_keeps_the_key_notice() {
        let temp = TempDir::new("quiet");
        // 首次运行加 --quiet：建项目的下一步建议没有了，主密钥的位置与备份提示仍然保留。
        let quiet = plain(
            &temp,
            &[
                "clairmap",
                "project",
                "create",
                "--company-name",
                "临澜示例科技有限公司",
                "--short-name",
                "临澜科技",
                "--quiet",
            ],
        );
        assert_eq!(quiet.code, 0, "{}", quiet.stderr);
        assert!(
            quiet.stderr.contains("master.key"),
            "主密钥提示保留：{}",
            quiet.stderr
        );
        assert!(quiet.stderr.contains("备份"), "{}", quiet.stderr);
        assert!(!quiet.stderr.contains("下一步"), "{}", quiet.stderr);

        let loud = plain(
            &temp,
            &[
                "clairmap",
                "project",
                "create",
                "--company-name",
                "另一家示例公司",
                "--short-name",
                "另一家",
            ],
        );
        assert_eq!(loud.code, 0, "{}", loud.stderr);
        assert!(loud.stderr.contains("下一步："), "{}", loud.stderr);
        assert!(
            loud.stderr.contains("clairmap import <路径>"),
            "{}",
            loud.stderr
        );
        assert!(
            loud.stderr.contains("clairmap project use "),
            "{}",
            loud.stderr
        );
        assert!(
            !loud.stderr.contains("另一家"),
            "建议里没有名称：{}",
            loud.stderr
        );

        // --quiet 写在命令之前或之后都一样；错误信息不受影响。这里考的是下一步建议：`--no-parse` 关掉导入之后接着解析的
        // 那一段，它在沙箱不可用时写进引擎提示队列的提示（stderr，`--quiet` 不过滤，sandbox.md 第 5.4 节）由别的用例覆盖。
        let root = corpus(&temp);
        let after = plain(
            &temp,
            &[
                "clairmap",
                "import",
                &root,
                "--recursive",
                "--no-parse",
                "--quiet",
            ],
        );
        let before = plain(
            &temp,
            &[
                "clairmap",
                "--quiet",
                "import",
                &root,
                "--recursive",
                "--no-parse",
            ],
        );
        assert_eq!(after.code, 0);
        assert!(
            after.stderr.is_empty() && before.stderr.is_empty(),
            "{:?}{:?}",
            after.stderr,
            before.stderr
        );
        let missing = temp.arg("缺失");
        let failed = plain(
            &temp,
            &[
                "clairmap",
                "import",
                &root,
                &missing,
                "--recursive",
                "--no-parse",
                "--quiet",
            ],
        );
        assert_eq!(failed.code, 10);
        assert!(
            failed.stderr.contains("1 个条目失败"),
            "错误信息照常：{}",
            failed.stderr
        );
        assert!(!failed.stderr.contains("下一步"), "{}", failed.stderr);
    }

    #[test]
    fn plt_018_progress_is_painted_only_with_a_terminal_and_silenced_by_quiet() {
        let temp = TempDir::new("progress");
        let root = corpus(&temp);
        let console = ScriptedConsole::non_interactive();
        let (io, painter) = ScriptedIo::default().with_painter();
        let output = clairmap_io(
            &temp,
            &console,
            &io,
            &["clairmap", "import", &root, "--recursive"],
        );
        assert_eq!(output.code, 0, "{}", output.stderr);
        let events = painter.events();
        assert_eq!(
            events.first(),
            Some(&("line", render::PROGRESS_START_HINT.to_string())),
            "开始时提示可随时中断、重跑续导：{events:?}"
        );
        assert!(render::PROGRESS_START_HINT.contains("续导"));
        let refreshed = painter.texts("refresh");
        assert!(!refreshed.is_empty(), "{events:?}");
        assert!(
            refreshed
                .iter()
                .any(|line| line.contains("已发现 3 个文件")),
            "{refreshed:?}"
        );
        assert_eq!(
            events.last().map(|(kind, _)| *kind),
            Some("finish"),
            "收尾清掉刷新行"
        );
        // 进度里没有路径与名称。
        let shown = format!("{events:?}");
        for name in ["合同", "报价", "资料"] {
            assert!(!shown.contains(name), "{shown}");
        }

        // --quiet：没有进度；不是 import：没有进度。
        let (io, painter) = ScriptedIo::default().with_painter();
        let quiet = clairmap_io(
            &temp,
            &console,
            &io,
            &["clairmap", "import", &root, "--recursive", "--quiet"],
        );
        assert_eq!(quiet.code, 0);
        assert!(painter.events().is_empty(), "{:?}", painter.events());
        let (io, painter) = ScriptedIo::default().with_painter();
        let _ = clairmap_io(&temp, &console, &io, &["clairmap", "batch", "list"]);
        assert!(painter.events().is_empty());
        // 没有终端（没有画笔）：照常导入，stderr 里没有进度。
        let none = plain(&temp, &["clairmap", "import", &root, "--recursive"]);
        assert_eq!(none.code, 0);
        assert!(!none.stderr.contains("正在"), "{}", none.stderr);
    }

    #[test]
    fn plt_018_progress_advances_monotonically_while_a_larger_import_runs() {
        // 700 个小文件：超过一组提交（256 项），进度至少刷新几次，“已处理”只增不减，最后等于文件数。
        let temp = TempDir::new("progress-larger");
        let root = temp.0.join("很多文件");
        for index in 0..700 {
            write_file(
                &root.join(format!("f{index:03}.txt")),
                &format!("第 {index} 个文件"),
            );
        }
        let root = root.display().to_string();
        let (io, painter) = ScriptedIo::default().with_painter();
        let console = ScriptedConsole::non_interactive();
        let output = clairmap_io(&temp, &console, &io, &["clairmap", "import", &root]);
        assert_eq!(output.code, 0, "{}", output.stderr);
        let processed: Vec<u64> = painter
            .texts("refresh")
            .iter()
            .filter(|line| line.contains("已发现 "))
            .map(|line| {
                let tail = line.split("已处理 ").nth(1).expect("有已处理计数");
                let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
                digits.parse().expect("数字")
            })
            .collect();
        assert!(processed.len() >= 2, "{processed:?}");
        assert!(
            processed.windows(2).all(|pair| pair[0] <= pair[1]),
            "{processed:?}"
        );
        assert_eq!(processed.last(), Some(&700));
        let mut distinct = processed.clone();
        distinct.dedup();
        assert!(distinct.len() >= 2, "进度确实在推进：{processed:?}");
    }

    #[test]
    fn plt_018_resuming_progress_is_presented_as_continuing_the_interrupted_batch() {
        let painter = Arc::new(RecordingPainter::default());
        let sink = progress_sink(Arc::clone(&painter) as Arc<dyn Painter>, "import");
        let event = |phase, completed| ProgressEvent {
            batch_id: "01900000-0000-7000-8000-000000000000".to_string(),
            phase,
            files_seen: 100,
            completed,
            bytes_done: 2048,
            stalled: 0,
        };
        sink(event(ProgressPhase::Scanning, 0));
        sink(event(ProgressPhase::Resuming { done: 42 }, 0));
        sink(ProgressEvent {
            stalled: 2,
            ..event(ProgressPhase::Importing, 50)
        });
        sink(event(ProgressPhase::Finishing, 100));
        let events = painter.events();
        assert_eq!(events[0].0, "line");
        assert_eq!(events[0].1, render::PROGRESS_START_HINT, "只提示一次");
        assert_eq!(events[1].0, "refresh");
        assert_eq!(events[2].0, "line");
        assert!(
            events[2].1.contains("继续上次中断的批次") && events[2].1.contains("42"),
            "{events:?}"
        );
        assert!(events[3].1.contains("超过 60 秒没有读到数据"), "{events:?}");
        assert!(events[3].1.contains("已处理 50"), "{events:?}");
        assert!(events[4].1.starts_with("正在收尾"), "{events:?}");
        assert_eq!(events.len(), 5);
    }

    // REQ: PLT-018（进度：解析类长操作 note add、parse run、doc reparse 的第一句话是解析的提示，不是导入的；只提示一次）
    #[test]
    fn plt_018_parse_long_operations_start_with_the_parse_hint() {
        assert_eq!(progress_start_hint("import"), render::PROGRESS_START_HINT);
        assert!(render::PARSE_START_HINT.contains("解析已开始"));
        assert!(!render::PARSE_START_HINT.contains("续导"));
        assert!(render::PARSE_START_HINT.contains("留在队列里"));
        let painter = Arc::new(RecordingPainter::default());
        let sink = progress_sink(Arc::clone(&painter) as Arc<dyn Painter>, "note.add");
        let event = |completed, remaining_secs| ProgressEvent {
            batch_id: String::new(),
            phase: ProgressPhase::Parsing {
                total: Some(2),
                remaining_secs,
            },
            files_seen: 2,
            completed,
            bytes_done: 0,
            stalled: 0,
        };
        sink(event(1, 90));
        sink(event(2, 0));
        let events = painter.events();
        assert_eq!(
            events[0],
            ("line", render::PARSE_START_HINT.to_string()),
            "{events:?}"
        );
        assert_eq!(events[1].0, "refresh");
        // 已知总数随展开增长（D68 第 6 点）；有估算时给剩余时间，估不出（0）时不给。
        assert!(
            events[1]
                .1
                .contains("正在解析：已处理 1 / 已知 2 个文档，预计还要"),
            "{events:?}"
        );
        assert!(
            events[2].1.contains("正在解析：已处理 2 / 已知 2 个文档")
                && !events[2].1.contains("预计还要"),
            "{events:?}"
        );
        // 两个事件：一句话加两次刷新，提示只有一次。
        assert_eq!(events.len(), 3, "{events:?}");
        assert_eq!(
            events.iter().filter(|(kind, _)| *kind == "line").count(),
            1,
            "{events:?}"
        );
    }

    #[test]
    fn ing_005_cli_duplicate_lines_say_where_the_content_first_came_from() {
        let temp = TempDir::new("duplicates");
        let root = temp.0.join("一份资料");
        write_file(&root.join("口令.txt"), "同一份内容");
        let root = root.display().to_string();
        assert_eq!(
            plain(&temp, &["clairmap", "import", &root, "--source", "第一次"]).code,
            0
        );
        let again = plain(&temp, &["clairmap", "import", &root, "--source", "第二次"]);
        assert_eq!(again.code, 0);
        assert!(again.stdout.contains("与文档 doc_"), "{}", again.stdout);
        assert!(
            again.stdout.contains("原文件名 口令.txt"),
            "{}",
            again.stdout
        );
        assert!(
            again.stdout.contains("来源 第一次"),
            "首次出现时的来源：{}",
            again.stdout
        );
        let remind = plain(
            &temp,
            &["clairmap", "import", &root, "--on-duplicate", "remind"],
        );
        assert!(
            remind.stdout.contains("没有追加出处（remind）"),
            "{}",
            remind.stdout
        );
        assert!(
            remind.stdout.contains("重复策略：只提醒"),
            "{}",
            remind.stdout
        );
    }

    // ---- 随手记的输入 ----

    /// 用标准输入给 `note add --text -` 喂字节，返回输出。
    fn note_from_stdin(temp: &TempDir, bytes: &[u8], extra: &[&str]) -> Output {
        let mut command = vec!["clairmap", "note", "add", "--text", "-", "--json"];
        command.extend_from_slice(extra);
        clairmap_io(
            temp,
            &ScriptedConsole::non_interactive(),
            &ScriptedIo::with_stdin(bytes),
            &command,
        )
    }

    fn note_size(output: &Output) -> u64 {
        assert_eq!(output.code, 0, "{}", output.stderr);
        data_of(output)["size"].as_u64().expect("size")
    }

    #[test]
    fn nte_001_stdin_text_is_decoded_as_utf8_with_bom_or_gb18030_and_the_encoding_is_hinted() {
        let temp = TempDir::new("stdin-decode");
        let expected = "口令：Oa@2026\n";

        let utf8 = note_from_stdin(&temp, expected.as_bytes(), &[]);
        assert_eq!(note_size(&utf8), expected.len() as u64);
        assert!(
            !utf8.stderr.contains("GB18030"),
            "合法 UTF-8 不提示编码：{}",
            utf8.stderr
        );

        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice(expected.as_bytes());
        let bom = note_from_stdin(&temp, &with_bom, &[]);
        assert_eq!(note_size(&bom), expected.len() as u64, "BOM 不进正文");
        assert_eq!(
            data_of(&bom)["document_id"],
            data_of(&utf8)["document_id"],
            "带 BOM 与不带 BOM 是同一份内容"
        );

        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(expected.encode_utf16().flat_map(u16::to_le_bytes));
        let wide = note_from_stdin(&temp, &utf16, &[]);
        assert_eq!(data_of(&wide)["document_id"], data_of(&utf8)["document_id"]);
        assert!(wide.stderr.contains("UTF-16LE"), "{}", wide.stderr);

        // GBK 的“口令：”回退到 GB18030，并在 stderr 提示所用编码；--quiet 关掉这条提示。
        let gbk = [0xBF, 0xDA, 0xC1, 0xEE, 0xA3, 0xBA, b'x', b'\n'];
        let fallback = note_from_stdin(&temp, &gbk, &[]);
        assert_eq!(note_size(&fallback), "口令：x\n".len() as u64);
        assert!(
            fallback.stderr.contains("已按 GB18030 解码"),
            "{}",
            fallback.stderr
        );
        assert!(
            !fallback.stdout.contains("GB18030"),
            "提示不进 stdout 的 JSON"
        );
        let quiet = note_from_stdin(&temp, &gbk, &["--quiet"]);
        assert_eq!(quiet.code, 0);
        assert!(!quiet.stderr.contains("GB18030"), "{}", quiet.stderr);
    }

    #[test]
    fn nte_001_invalid_or_binary_stdin_is_a_usage_error_that_does_not_echo_the_input() {
        let temp = TempDir::new("stdin-invalid");
        for bytes in [
            &[0x81u8, 0x20, b'S', b'E', b'C', b'R', b'E', b'T'][..],
            b"abc\0SECRET",
            &[0xFF, 0xFE, 0x41],
        ] {
            let output = note_from_stdin(&temp, bytes, &[]);
            assert_eq!(output.code, 2, "{bytes:?}：{}", output.stdout);
            let envelope = json_of(&output);
            assert_eq!(envelope["error"]["code"], "USAGE");
            assert!(!output.stdout.contains("SECRET") && !output.stderr.contains("SECRET"));
        }
        // 空输入与只有空白：核心拒绝。
        for bytes in [&b""[..], b"  \r\n\t"] {
            let output = note_from_stdin(&temp, bytes, &[]);
            assert_eq!(output.code, 2, "{bytes:?}");
        }
    }

    #[test]
    fn nte_001_stdin_over_the_limit_is_rejected_without_reading_all_of_it() {
        struct Endless(Arc<AtomicUsize>);
        impl Read for Endless {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                buf.fill(b'y');
                self.0.fetch_add(buf.len(), Ordering::Relaxed);
                Ok(buf.len())
            }
        }
        let temp = TempDir::new("stdin-limit");
        let read = Arc::new(AtomicUsize::new(0));
        let io = ScriptedIo::with_reader(Endless(Arc::clone(&read)));
        let output = clairmap_io(
            &temp,
            &ScriptedConsole::non_interactive(),
            &io,
            &["clairmap", "note", "add", "--text", "-", "--json"],
        );
        assert_eq!(output.code, 2, "{}", output.stdout);
        let envelope = json_of(&output);
        assert_eq!(envelope["error"]["code"], "USAGE");
        assert!(
            envelope["error"]["hint"]
                .as_str()
                .is_some_and(|hint| hint.contains("clairmap import")),
            "超限提示改用 import：{envelope}"
        );
        let limit = text::NOTE_INPUT_MAX_BYTES;
        assert_eq!(
            read.load(Ordering::Relaxed),
            limit + 1,
            "读到上限加一个字节就停"
        );
    }

    #[test]
    fn nte_001_three_input_methods_store_identical_content() {
        let temp = TempDir::new("three-inputs");
        let body = "同一段文字\n第二行\n";
        let by_text = plain(
            &temp,
            &["clairmap", "note", "add", "--text", body, "--json"],
        );
        assert_eq!(by_text.code, 0, "{}", by_text.stderr);
        let by_stdin = note_from_stdin(&temp, body.as_bytes(), &[]);
        let console = ScriptedConsole::interactive(&["同一段文字\n", "第二行\n"]);
        let by_typing = clairmap_io(
            &temp,
            &console,
            &ScriptedIo::default(),
            &["clairmap", "note", "add", "--json"],
        );
        assert_eq!(by_typing.code, 0, "{}", by_typing.stderr);
        let id = data_of(&by_text)["document_id"].clone();
        assert_eq!(data_of(&by_stdin)["document_id"], id);
        assert_eq!(data_of(&by_typing)["document_id"], id);
        assert_eq!(
            data_of(&by_text)["created_document"],
            serde_json::json!(true)
        );
        assert_eq!(
            data_of(&by_stdin)["created_document"],
            serde_json::json!(false)
        );
        // 逐行输入：提示写明怎么结束，输入不经命令行参数。
        assert_eq!(console.asked(), 3, "两行加结束时的一次询问");
        assert!(
            console.prompts.borrow()[0].contains("Ctrl-D"),
            "{:?}",
            console.prompts
        );
        assert!(
            console.prompts.borrow()[0].contains("Ctrl-Z"),
            "{:?}",
            console.prompts
        );
        assert_eq!(console.prompts.borrow()[1], "> ");
        // 重复的提示与建议。
        assert!(
            by_stdin.stderr.contains("clairmap doc provenance doc_"),
            "{}",
            by_stdin.stderr
        );
    }

    #[test]
    fn nte_001_without_any_input_note_add_is_a_usage_error_that_names_the_stdin_option() {
        let temp = TempDir::new("no-input");
        // 没有终端：不盲等输入。
        let none = plain(&temp, &["clairmap", "note", "add"]);
        assert_eq!(none.code, 2);
        assert!(none.stderr.contains("没有给出笔记内容"), "{}", none.stderr);
        assert!(none.stderr.contains("--text -"), "{}", none.stderr);
        assert!(
            !Path::new(&temp.arg("keys")).exists(),
            "用法错误发生在初始化之前"
        );
        // 有终端但一行都没有输入就结束：同样是用法错误。
        let console = ScriptedConsole::interactive(&[]);
        let empty = clairmap_io(
            &temp,
            &console,
            &ScriptedIo::default(),
            &["clairmap", "note", "add"],
        );
        assert_eq!(empty.code, 2);
        assert_eq!(console.asked(), 1);
        // 两个输入源：不读标准输入。
        let io = ScriptedIo::with_stdin(b"x");
        let both = clairmap_io(
            &temp,
            &ScriptedConsole::non_interactive(),
            &io,
            &["clairmap", "note", "add", "--text", "-", "--from-clipboard"],
        );
        assert_eq!(both.code, 2);
        assert!(both.stderr.contains("只能给一个"), "{}", both.stderr);
    }

    #[test]
    fn nte_002_cli_note_add_reports_duplicates_and_remind() {
        let temp = TempDir::new("note-text");
        let first = plain(
            &temp,
            &[
                "clairmap",
                "note",
                "add",
                "--text",
                "提醒测试",
                "--source",
                "现场访谈",
            ],
        );
        assert_eq!(first.code, 0, "{}", first.stderr);
        assert!(
            first.stdout.starts_with("已记下一条笔记。"),
            "{}",
            first.stdout
        );
        assert!(first.stdout.contains("笔记 ID："), "{}", first.stdout);
        let again = plain(&temp, &["clairmap", "note", "add", "--text", "提醒测试"]);
        assert!(again.stdout.contains("之前已经入库过"), "{}", again.stdout);
        assert!(again.stdout.contains("原是随手记"), "{}", again.stdout);
        assert!(again.stdout.contains("来源 现场访谈"), "{}", again.stdout);
        let remind = plain(
            &temp,
            &[
                "clairmap",
                "note",
                "add",
                "--text",
                "提醒测试",
                "--on-duplicate",
                "remind",
            ],
        );
        assert!(
            remind.stdout.starts_with("没有新记一条"),
            "{}",
            remind.stdout
        );
        assert!(
            remind.stdout.contains("已有同样内容的 2 条随手记"),
            "{}",
            remind.stdout
        );
        assert!(
            !remind.stdout.contains("笔记 ID："),
            "没有新建，不写成像是新建的编号：{}",
            remind.stdout
        );
        assert_eq!(
            remind.stdout.matches("，编号 ").count(),
            2,
            "{}",
            remind.stdout
        );
        assert!(
            remind.stderr.contains("clairmap doc provenance "),
            "{}",
            remind.stderr
        );
    }

    #[test]
    fn prj_006_cli_archived_project_rejects_import_and_note_add_with_exit_code_5() {
        let temp = TempDir::new("archived-writes");
        let root = corpus(&temp);
        assert_eq!(plain(&temp, &["clairmap", "import", &root]).code, 0);
        assert_eq!(plain(&temp, &["clairmap", "project", "archive"]).code, 0);
        for args in [
            vec!["clairmap", "import", &root, "--json"],
            vec!["clairmap", "note", "add", "--text", "x", "--json"],
        ] {
            let output = plain(&temp, &args);
            assert_eq!(output.code, 5, "{args:?}：{}", output.stdout);
            assert_eq!(json_of(&output)["error"]["code"], "DENIED");
        }
        assert_eq!(
            plain(&temp, &["clairmap", "batch", "list"]).code,
            0,
            "读命令可用"
        );
        assert_eq!(plain(&temp, &["clairmap", "doc", "list"]).code, 0);
    }

    #[test]
    fn ing_002_cli_importing_the_key_dir_or_data_dir_is_denied_with_exit_code_5() {
        let temp = TempDir::new("own-data");
        assert_eq!(plain(&temp, &["clairmap", "init"]).code, 0);
        for dir in [temp.arg("keys"), temp.arg("data")] {
            let output = plain(
                &temp,
                &["clairmap", "import", &dir, "--recursive", "--json"],
            );
            assert_eq!(output.code, 5, "{dir}：{}", output.stdout);
            let envelope = json_of(&output);
            assert_eq!(envelope["error"]["code"], "DENIED");
            assert!(
                !envelope["error"]["message"]
                    .as_str()
                    .unwrap_or_default()
                    .contains(&dir),
                "不回显路径"
            );
        }
    }

    // ---- LOG-004：终端输出里没有原始控制字节 ----

    const HOSTILE: &str = "a\u{1b}]0;改标题\u{7}b\u{202E}gnp.exe\u{200B}c\u{85}d\n\re\u{2028}";

    /// 去掉换行后，输出里不得再有任何控制字符、双向控制字符或零宽字符。
    fn assert_no_raw_control(text: &str, what: &str) {
        for c in text.chars().filter(|c| *c != '\n') {
            assert!(
                !clairmap_core::text::is_unsafe_char(c),
                "{what} 里有原始控制字符 {:?}：{text}",
                c
            );
        }
    }

    #[test]
    fn log_004_terminal_output_has_no_raw_control_bytes_for_hostile_file_names() {
        let temp = TempDir::new("hostile-names");
        let root = temp.0.join("资料");
        // 每个平台都能建的名字：右到左覆盖符与零宽空格；Unix 上再加 ESC 序列。
        // 不用 .exe 结尾：Windows Defender 会拦截“右到左覆盖符加可执行扩展名”的文件名（正是这类伪装），读取会失败。
        let mut names = vec![
            "报告\u{202E}txt.docx".to_string(),
            "零\u{200B}宽.txt".to_string(),
        ];
        if cfg!(unix) {
            names.push("\u{1b}[31m红色\u{7}.txt".to_string());
        }
        for (index, name) in names.iter().enumerate() {
            write_file(&root.join(name), &format!("内容 {index}"));
        }
        let root = root.display().to_string();
        let outputs = [
            plain(&temp, &["clairmap", "import", &root]),
            plain(&temp, &["clairmap", "import", &root]),
            plain(&temp, &["clairmap", "batch", "show", "@last"]),
            plain(&temp, &["clairmap", "doc", "list"]),
        ];
        for output in &outputs {
            assert_eq!(output.code, 0, "{}", output.stderr);
            assert_no_raw_control(&output.stdout, "stdout");
            assert_no_raw_control(&output.stderr, "stderr");
        }
        assert!(
            outputs[1].stdout.contains("\\u{202E}"),
            "转义后可见：{}",
            outputs[1].stdout
        );
        assert!(
            outputs[1].stdout.contains("\\u{200B}"),
            "{}",
            outputs[1].stdout
        );
        // `--json` 保持原值：消费方自负转义。
        let json = plain(&temp, &["clairmap", "batch", "show", "@last", "--json"]);
        assert!(
            json.stdout.contains("\\u202e") || json.stdout.contains('\u{202E}'),
            "{}",
            json.stdout
        );
        let report: ImportReport = serde_json::from_value(data_of(&json)).expect("契约");
        assert!(
            report
                .items
                .iter()
                .any(|item| item.path.contains('\u{202E}')),
            "JSON 里是原值"
        );
    }

    fn hostile_info() -> DuplicateInfo {
        DuplicateInfo {
            document_id: format!("doc_{}", "ab".repeat(16)),
            first_batch_id: "01900000-0000-7000-8000-000000000000".to_string(),
            first_imported_at: "2026-11-30T00:00:00.000Z".to_string(),
            first_file_name: Some(HOSTILE.to_string()),
            first_source: Some(HOSTILE.to_string()),
            first_source_auto: false,
            first_method: "file".to_string(),
        }
    }

    fn hostile_entry() -> ProvenanceEntry {
        ProvenanceEntry {
            provenance_id: format!("prv_{}", "cd".repeat(16)),
            batch_id: "01900000-0000-7000-8000-000000000000".to_string(),
            method: "folder".to_string(),
            parent_document_id: None,
            relation: None,
            path: Some(HOSTILE.to_string()),
            path_lossy: false,
            path_raw_b64: None,
            rel_path: Some(HOSTILE.to_string()),
            file_name: Some(HOSTILE.to_string()),
            size: Some(10),
            file_modified_at: None,
            file_created_at: None,
            source: Some(HOSTILE.to_string()),
            source_auto: true,
            origin_url: Some(HOSTILE.to_string()),
            referrer_url: Some(HOSTILE.to_string()),
            zone_id: Some(3),
            zone_raw_b64: Some("W1pvbmVUcmFuc2Zlcl0=".to_string()),
            client_id: "01900000-0000-7000-8000-000000000001".to_string(),
            imported_at: "2026-11-30T00:00:00.000Z".to_string(),
            appended_duplicate: true,
        }
    }

    fn hostile_batch() -> BatchInfo {
        BatchInfo {
            batch_id: "01900000-0000-7000-8000-000000000000".to_string(),
            kind: "import".to_string(),
            state: "interrupted".to_string(),
            source: Some(HOSTILE.to_string()),
            on_duplicate: "append".to_string(),
            created_at: "2026-11-30T00:00:00.000Z".to_string(),
            finished_at: None,
            runs: 2,
            client_id: "01900000-0000-7000-8000-000000000001".to_string(),
            roots: vec![HOSTILE.to_string()],
        }
    }

    #[test]
    fn log_004_every_new_renderer_escapes_names_paths_sources_and_urls_from_the_data() {
        let item = |status: &str, reason: Option<&str>| ImportItem {
            restored: false,
            status: status.to_string(),
            entry: "file".to_string(),
            reason: reason.map(ToString::to_string),
            path: HOSTILE.to_string(),
            path_lossy: false,
            path_raw_b64: None,
            size: Some(5),
            document_id: Some(format!("doc_{}", "ab".repeat(16))),
            provenance_id: None,
            duplicate_of: Some(hostile_info()),
            read_as: None,
            kept_category: None,
        };
        let lossy = ImportItem {
            path_lossy: true,
            // “a<ESC>b<0xFF>”的原始字节：转义后显示，不原样输出。
            path_raw_b64: Some("YRti/w==".to_string()),
            ..item("failed", Some("io_error"))
        };
        let report = ImportReport {
            batch: hostile_batch(),
            counts: BatchCounts::default(),
            items: vec![
                item("imported", None),
                item("duplicate", None),
                item("skipped", Some("excluded")),
                lossy,
                item("failed", Some(HOSTILE)),
                item("something_new", None),
            ],
            omitted: 0,
            page: PageInfo {
                offset: 0,
                limit: 100,
                total: 6,
            },
            resumed: false,
            repaired_objects: 0,
            limits_hit: vec![HOSTILE.to_string()],
            parse: None,
            pipeline: None,
            read_as: None,
            registered_loss: None,
            category: None,
        };
        let value = serde_json::to_value(&report).expect("序列化");
        for command in ["import", "batch.show"] {
            let rendered = render::text(command, &value);
            assert_no_raw_control(&rendered, command);
            assert!(rendered.contains("\\x1B"), "{command}：{rendered}");
            assert!(rendered.contains("\\u{202E}"), "{command}：{rendered}");
        }
        let rendered = render::text("import", &value);
        assert!(
            rendered.contains("\\x1B") && rendered.contains("\\xFF"),
            "有损路径显示转义的原始字节：{rendered}"
        );

        let list = BatchList {
            batches: vec![BatchSummary {
                batch: hostile_batch(),
                counts: BatchCounts::default(),
            }],
            total: 1,
        };
        assert_no_raw_control(
            &render::text("batch.list", &serde_json::to_value(&list).expect("序列化")),
            "batch.list",
        );

        let summary = DocumentSummary {
            document_id: format!("doc_{}", "ab".repeat(16)),
            sha256: "00".repeat(32),
            size: 5,
            created_at: "2026-11-30T00:00:00.000Z".to_string(),
            provenance_count: 2,
            first_batch_id: Some("01900000-0000-7000-8000-000000000000".to_string()),
            first_imported_at: None,
            first_file_name: Some(HOSTILE.to_string()),
            first_source: Some(HOSTILE.to_string()),
            first_source_auto: true,
            first_method: Some("file".to_string()),
            parse_status: None,
            category: None,
            sensitivity: None,
            tags: Vec::new(),
            reparse_waiting: None,
        };
        let docs = DocumentList {
            documents: vec![summary.clone()],
            page: PageInfo {
                offset: 0,
                limit: 100,
                total: 1,
            },
        };
        assert_no_raw_control(
            &render::text("doc.list", &serde_json::to_value(&docs).expect("序列化")),
            "doc.list",
        );
        let detail = DocumentDetail {
            document: summary,
            object: Some(ObjectInfo {
                stored_size: 90,
                key_id: "9ba4abdb290a22de".to_string(),
            }),
            first_provenance: Some(hostile_entry()),
            parse: None,
            chain: None,
            content: None,
            location: None,
            hints: None,
            extraction: None,
            notes: None,
            read_as: None,
        };
        let shown = render::text("doc.show", &serde_json::to_value(&detail).expect("序列化"));
        assert_no_raw_control(&shown, "doc.show");
        assert!(
            shown.contains("（自动）"),
            "自动取得的来源标注自动：{shown}"
        );
        assert!(shown.contains("Zone.Identifier：已保存"), "{shown}");
        assert!(
            !shown.contains("W1pvbmVUcmFuc2Zlcl0="),
            "原始数据不进文本输出：{shown}"
        );
        let provenance = DocumentProvenance {
            document_id: format!("doc_{}", "ab".repeat(16)),
            provenance: vec![hostile_entry()],
            page: PageInfo {
                offset: 0,
                limit: 100,
                total: 1,
            },
        };
        assert_no_raw_control(
            &render::text(
                "doc.provenance",
                &serde_json::to_value(&provenance).expect("序列化"),
            ),
            "doc.provenance",
        );
        let note = NoteAddResult {
            restored: false,
            kept_category: None,
            category_not_used: false,
            classify_command: None,
            note_id: None,
            document_id: format!("doc_{}", "ab".repeat(16)),
            batch_id: None,
            provenance_id: None,
            created_note: false,
            existing_notes_total: Some(3),
            existing_notes: vec![DocumentNote {
                note_id: HOSTILE.to_string(),
                version_id: HOSTILE.to_string(),
                state: NoteVersionState::Current,
                origin: Some(NoteOrigin {
                    batch_id: HOSTILE.to_string(),
                    source: Some(HOSTILE.to_string()),
                    source_auto: false,
                    recorded_at: HOSTILE.to_string(),
                    version: 1,
                    versions: 1,
                }),
            }],
            created_document: false,
            size: 5,
            duplicate: Some(hostile_info()),
            parse: None,
        };
        assert_no_raw_control(
            &render::text("note.add", &serde_json::to_value(&note).expect("序列化")),
            "note.add",
        );
    }

    /// `doc.provenance` 的文本输出（一条出处）。
    fn provenance_text(entry: ProvenanceEntry) -> String {
        let value = DocumentProvenance {
            document_id: format!("doc_{}", "ab".repeat(16)),
            provenance: vec![entry],
            page: PageInfo {
                offset: 0,
                limit: 100,
                total: 1,
            },
        };
        render::text(
            "doc.provenance",
            &serde_json::to_value(&value).expect("序列化"),
        )
    }

    // REQ: ING-008
    #[test]
    fn ing_008_provenance_text_shows_the_zone_with_its_meaning_and_the_download_address_as_plain_text()
     {
        const URL: &str = "https://example.test/file.zip?token=SECRET-TOKEN";
        let entry = ProvenanceEntry {
            source: Some(URL.to_string()),
            source_auto: true,
            origin_url: Some(URL.to_string()),
            referrer_url: Some("https://example.test/page".to_string()),
            zone_id: Some(3),
            // "[ZoneTransfer]"：14 字节。
            zone_raw_b64: Some("W1pvbmVUcmFuc2Zlcl0=".to_string()),
            ..hostile_entry()
        };
        let shown = provenance_text(entry.clone());
        assert!(
            shown.contains(&format!("来源：{URL}（自动）")),
            "自动来源标注自动：{shown}"
        );
        assert!(shown.contains(&format!("下载地址：{URL}\n")), "{shown}");
        assert!(
            shown.contains("引用页：https://example.test/page\n"),
            "{shown}"
        );
        assert!(shown.contains("安全区域：3（Internet）\n"), "{shown}");
        assert!(
            shown.contains("Zone.Identifier：已保存 14 字节原始数据"),
            "原始数据只显示字节数：{shown}"
        );
        assert!(!shown.contains("尚未解析"), "不再说尚未解析：{shown}");
        assert!(
            !shown.contains("W1pvbmVUcmFuc2Zlcl0="),
            "原始数据的内容不进文本输出：{shown}"
        );
        // 只是文本：不输出 OSC 8 超链接（ESC ] 8 ;;）或任何别的 ESC。
        assert!(
            !shown.contains('\u{1b}') && !shown.contains("\u{9d}"),
            "{shown}"
        );

        // 用户填了来源：不标自动，下载地址照样显示。
        let given = provenance_text(ProvenanceEntry {
            source: Some("客户邮件".to_string()),
            source_auto: false,
            ..entry.clone()
        });
        assert!(given.contains("来源：客户邮件\n"), "{given}");
        assert!(!given.contains("（自动）"), "{given}");
        assert!(given.contains(&format!("下载地址：{URL}\n")), "{given}");

        // 安全区域：0–4 显示含义，其余只显示数字。
        for (zone, expected) in [
            (0, "安全区域：0（本机）\n"),
            (1, "安全区域：1（本地 Intranet）\n"),
            (2, "安全区域：2（受信任的站点）\n"),
            (3, "安全区域：3（Internet）\n"),
            (4, "安全区域：4（受限制的站点）\n"),
            (5, "安全区域：5\n"),
            (4_294_967_295, "安全区域：4294967295\n"),
        ] {
            let shown = provenance_text(ProvenanceEntry {
                zone_id: Some(zone),
                ..entry.clone()
            });
            assert!(shown.contains(expected), "{zone}：{shown}");
        }

        // 没有解析出来源（格式异常或没有数据流）：没有这几行；只有原始字节时只显示字节数。
        let raw_only = provenance_text(ProvenanceEntry {
            source: None,
            source_auto: false,
            origin_url: None,
            referrer_url: None,
            zone_id: None,
            ..entry
        });
        for label in ["下载地址", "引用页", "安全区域"] {
            assert!(!raw_only.contains(label), "{label}：{raw_only}");
        }
        assert!(raw_only.contains("来源：无\n"), "{raw_only}");
        assert!(
            raw_only.contains("Zone.Identifier：已保存 14 字节"),
            "{raw_only}"
        );
    }

    // REQ: ING-008
    #[test]
    fn ing_008_hostile_download_addresses_are_escaped_and_never_become_hyperlinks() {
        // 地址里夹带 OSC 8 超链接序列、标题改写、双向控制与零宽字符：都转义显示。
        let url = "https://example.test/\u{1b}]8;;https://evil.test/\u{7}click\u{1b}]8;;\u{7}\u{202E}gnp\u{200B}.zip";
        let shown = provenance_text(ProvenanceEntry {
            source: Some(url.to_string()),
            source_auto: true,
            origin_url: Some(url.to_string()),
            referrer_url: Some(url.to_string()),
            zone_id: Some(3),
            ..hostile_entry()
        });
        assert_no_raw_control(&shown, "doc.provenance");
        assert!(
            !shown.contains('\u{1b}'),
            "没有 ESC，也就没有 OSC 8：{shown}"
        );
        assert!(shown.contains("\\x1B]8;;"), "转义后的形式可见：{shown}");
        assert!(
            shown.contains("\\u{202E}") && shown.contains("\\u{200B}"),
            "{shown}"
        );
        assert!(shown.contains("（自动）"), "{shown}");
    }

    #[test]
    fn plt_018_overview_and_help_pages_list_the_new_commands_and_the_quiet_switch() {
        let overview = run_args(&["clairmap"]).stdout;
        for expected in [
            "  init",
            "  project create",
            "  import",
            "  note add",
            "  project list",
            "  doctor",
            "  help",
            "  pipeline status",
            "  pipeline run",
            "  finding list",
            "  finding show",
        ] {
            assert!(
                overview.contains(expected),
                "简要帮助缺少 {expected}：{overview}"
            );
        }
        let common: Vec<&str> = overview
            .lines()
            .skip_while(|line| *line != "常用命令：")
            .skip(1)
            .take_while(|line| line.starts_with("  "))
            .collect();
        assert_eq!(common.len(), 11, "{common:?}");
        assert!(
            !common
                .iter()
                .any(|line| line.contains("key path") || line.contains("version")),
            "{common:?}"
        );
        assert!(overview.lines().count() <= 40);

        let full = run_args(&["clairmap", "--help"]).stdout;
        assert!(full.contains("--quiet"), "{full}");
        assert!(!full.contains("--quiet <"), "开关没有值占位符：{full}");
        for spec in [
            "import",
            "batch list",
            "batch show",
            "doc list",
            "doc show",
            "doc provenance",
            "note add",
        ] {
            assert!(full.contains(&format!("  {spec}")), "完整帮助缺少 {spec}");
        }

        let import = run_args(&["clairmap", "import", "-h"]);
        assert_eq!(import.code, 0);
        for expected in [
            "<路径>...",
            "--exclude <模式>",
            "--depth <层数>",
            "--max-items",
            "--quiet",
        ] {
            assert!(
                import.stdout.contains(expected),
                "缺少 {expected}：{}",
                import.stdout
            );
        }
        assert_ends_with_examples(&import.stdout);
        let note = run_args(&["clairmap", "note", "add", "-h"]);
        assert!(
            note.stdout.contains("shell 历史") && note.stdout.contains("进程列表"),
            "{}",
            note.stdout
        );
        assert_ends_with_examples(&note.stdout);
        for group in ["batch", "doc", "note"] {
            let output = run_args(&["clairmap", group, "--help"]);
            assert_eq!(output.code, 0, "{group}");
            assert_ends_with_examples(&output.stdout);
        }
    }

    #[test]
    fn arc_007_cli_integer_options_reject_non_numbers_as_usage_errors() {
        let temp = TempDir::new("integers");
        let root = corpus(&temp);
        for given in [
            "--depth=三",
            "--max-files=-1",
            "--max-items=1.5",
            "--depth=",
        ] {
            let output = plain(&temp, &["clairmap", "import", &root, given, "--json"]);
            assert_eq!(output.code, 2, "{given}：{}", output.stdout);
            let envelope = json_of(&output);
            assert_eq!(envelope["error"]["code"], "USAGE");
            assert!(
                envelope["error"]["message"]
                    .as_str()
                    .is_some_and(|message| message.contains("取值无效")),
                "{envelope}"
            );
        }
        // 合法的整数照常传到核心：--max-items 1 只列一条。
        let ok = plain(
            &temp,
            &[
                "clairmap",
                "import",
                &root,
                "--recursive",
                "--max-items",
                "1",
                "--depth",
                "5",
                "--json",
            ],
        );
        assert_eq!(ok.code, 0, "{}", ok.stderr);
        let report: ImportReport = serde_json::from_value(data_of(&ok)).expect("契约");
        assert_eq!(report.page.limit, 1);
    }

    // -----------------------------------------------------------------------------------------
    // 用法错误不回显输入（CLI-01）
    // -----------------------------------------------------------------------------------------

    /// 测试里当作“机密”的标记：任何输出里都不得出现。
    const SECRET: &str = "SECRET-NOTE-7f3a91";

    /// 文本与 `--json` 两种形态的输出里都没有标记，也没有原始控制字符。
    fn assert_clean(output: &Output, what: &str) {
        for text in [&output.stdout, &output.stderr] {
            assert!(!text.contains(SECRET), "{what}：回显了输入：{text}");
            assert_no_raw_control(text, what);
        }
    }

    #[test]
    fn log_004_clap_usage_errors_do_not_echo_a_note_body_written_as_a_positional_argument() {
        // 忘写 --text：整段正文被 clap 当作多出来的位置参数。
        let body = format!("OA admin / {SECRET}");
        for json in [false, true] {
            let mut args = vec!["clairmap", "note", "add", body.as_str()];
            if json {
                args.push("--json");
            }
            let output = run_args(&args);
            assert_eq!(output.code, 2, "{}", output.stderr);
            assert_clean(&output, "note add <正文>");
            let message = if json {
                json_of(&output)["error"]["message"]
                    .as_str()
                    .expect("有信息")
                    .to_string()
            } else {
                output.stderr.clone()
            };
            assert!(message.contains("内容已省略"), "{message}");
            assert!(message.contains("--text -"), "提示改用标准输入：{message}");
        }
        // 选项形态的未知参数只回显选项名（限长、转义），不带 `=` 之后的取值。
        let output = run_args(&["clairmap", "version", &format!("--bogus={SECRET}")]);
        assert_eq!(output.code, 2);
        assert_clean(&output, "--bogus=值");
        assert!(
            output.stderr.contains("未知参数：--bogus"),
            "{}",
            output.stderr
        );
    }

    #[test]
    fn log_004_clap_usage_errors_do_not_echo_invalid_option_values() {
        let hostile = format!("{SECRET}\u{1b}]0;PWNED\u{7}red");
        for (option, shows) in [("--depth", "--depth"), ("--on-duplicate", "append")] {
            for json in [false, true] {
                let mut args = vec!["clairmap", "import", "x", option, hostile.as_str()];
                if json {
                    args.push("--json");
                }
                let output = run_args(&args);
                assert_eq!(output.code, 2, "{option}：{}", output.stderr);
                assert_clean(&output, option);
                let all = format!("{}{}", output.stdout, output.stderr);
                assert!(all.contains("取值无效"), "{all}");
                assert!(all.contains(shows), "只给选项名与可选值：{all}");
            }
        }
    }

    #[test]
    fn log_004_unknown_command_names_are_escaped_and_cut_to_a_short_length() {
        let long = format!("\u{1b}]0;x\u{7}{}{SECRET}", "y".repeat(40));
        for json in [false, true] {
            let mut args = vec!["clairmap", long.as_str()];
            if json {
                args.push("--json");
            }
            let output = run_args(&args);
            assert_eq!(output.code, 2, "{}", output.stderr);
            // 名称限长：标记在限长之外，不会出现；开头的控制字符转义后可见。
            assert_clean(&output, "未知命令");
            let all = format!("{}{}", output.stdout, output.stderr);
            assert!(all.contains("未知命令：") && all.contains('…'), "{all}");
            assert!(all.contains("x1B"), "{all}");
        }
        // `clairmap help <名称>` 的未知主题同样转义限长。
        let output = run_args(&["clairmap", "help", &long]);
        assert_clean(&output, "help <名称>");
        assert!(output.stdout.contains("没有名为"), "{}", output.stdout);
    }

    #[test]
    fn plt_018_short_plain_names_are_still_echoed_so_typos_are_easy_to_find() {
        // 不回显的是用户给的取值与多出来的位置参数；写错的命令名与选项名要让人认得出来。
        let output = run_args(&["clairmap", "versoin"]);
        assert!(
            output.stderr.contains("未知命令：versoin"),
            "{}",
            output.stderr
        );
        let output = run_args(&["clairmap", "version", "--jsno"]);
        assert!(
            output.stderr.contains("未知参数：--jsno"),
            "{}",
            output.stderr
        );
        assert!(output.stderr.contains("--json"), "{}", output.stderr);
    }

    // -----------------------------------------------------------------------------------------
    // 全局选项带值写在命令之前（CLI-05）
    // -----------------------------------------------------------------------------------------

    #[test]
    fn plt_018_command_path_skips_global_options_together_with_their_values() {
        let root = tree::build();
        let args =
            |parts: &[&str]| -> Vec<String> { parts.iter().map(ToString::to_string).collect() };
        for (parts, expected) in [
            (
                vec!["clairmap", "--data-dir", "D", "note", "add", "-h"],
                vec!["note", "add"],
            ),
            (
                vec!["clairmap", "--key-dir", "K", "--data-dir", "D", "import"],
                vec!["import"],
            ),
            (
                vec!["clairmap", "--data-dir=D", "key", "path"],
                vec!["key", "path"],
            ),
            // 开关没有值：不吞掉后面的命令名。
            (
                vec!["clairmap", "--quiet", "--json", "doc", "list"],
                vec!["doc", "list"],
            ),
            (
                vec![
                    "clairmap",
                    "--data-dir",
                    "D",
                    "--quiet",
                    "batch",
                    "show",
                    "@last",
                ],
                vec!["batch", "show"],
            ),
            // 命令之后的选项值不是命令名。
            (
                vec!["clairmap", "import", "--source", "note", "-h"],
                vec!["import"],
            ),
            (vec!["clairmap", "-h"], vec![]),
        ] {
            assert_eq!(
                help::command_path(&root, &args(&parts)),
                expected,
                "{parts:?}"
            );
        }
    }

    #[test]
    fn plt_018_help_and_missing_arguments_show_the_command_page_even_with_global_options_first() {
        let temp = TempDir::new("global-first");
        let (data, keys) = (temp.arg("data"), temp.arg("keys"));
        let page = run_args(&["clairmap", "note", "add", "-h"]);
        assert!(page.stdout.starts_with("记一条随手记"), "{}", page.stdout);
        for args in [
            vec!["clairmap", "--data-dir", &data, "note", "add", "-h"],
            vec![
                "clairmap",
                "--key-dir",
                &keys,
                "--data-dir",
                &data,
                "note",
                "add",
                "--help",
            ],
            vec![
                "clairmap",
                "--data-dir",
                &data,
                "--quiet",
                "note",
                "add",
                "-h",
            ],
        ] {
            let output = run_args(&args);
            assert_eq!(output.code, 0, "{args:?}");
            assert_eq!(output.stdout, page.stdout, "{args:?}");
        }
        let group = run_args(&["clairmap", "key", "-h"]);
        assert_eq!(
            run_args(&["clairmap", "--data-dir", &data, "key", "-h"]).stdout,
            group.stdout
        );
        // 缺少必填参数：该命令的用法与示例，而不是“运行 clairmap -h”。
        let plain_missing = run_args(&["clairmap", "import"]);
        let global_missing = run_args(&[
            "clairmap",
            "--data-dir",
            &data,
            "--key-dir",
            &keys,
            "import",
        ]);
        assert_eq!(global_missing.code, 2);
        assert!(
            global_missing.stderr.contains("用法：clairmap import"),
            "{}",
            global_missing.stderr
        );
        assert!(
            global_missing.stderr.contains("示例："),
            "{}",
            global_missing.stderr
        );
        assert_eq!(global_missing.stderr, plain_missing.stderr);
        // JSON 信封里的建议也是该命令的用法。
        let json = run_args(&["clairmap", "--data-dir", &data, "import", "--json"]);
        assert!(
            json_of(&json)["error"]["hint"]
                .as_str()
                .is_some_and(|hint| hint.contains("clairmap import")),
            "{}",
            json.stdout
        );
    }

    // -----------------------------------------------------------------------------------------
    // 输出管道提前关闭（CLI-04）
    // -----------------------------------------------------------------------------------------

    /// 总是失败的写入端。
    struct FailingWriter(fn() -> io::Error);

    impl Write for FailingWriter {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err((self.0)())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err((self.0)())
        }
    }

    fn broken_pipe() -> io::Error {
        io::Error::from(io::ErrorKind::BrokenPipe)
    }

    fn output_with(code: u8) -> Output {
        Output {
            code,
            stdout: "x".repeat(1000),
            stderr: "下一步：\n".to_string(),
        }
    }

    #[test]
    fn plt_009_a_closed_output_pipe_keeps_the_commands_exit_code_and_does_not_panic() {
        for code in [0, 3, 10] {
            // stdout 的读端关闭：放弃 stdout，stderr 照常写，退出码不变，没有多余的错误说明。
            let mut stderr = Vec::new();
            let result = emit(
                &output_with(code),
                &mut FailingWriter(broken_pipe),
                &mut stderr,
            );
            assert_eq!(result, code);
            assert_eq!(String::from_utf8(stderr).expect("文本"), "下一步：\n");
            // 两路都关闭也一样。
            let result = emit(
                &output_with(code),
                &mut FailingWriter(broken_pipe),
                &mut FailingWriter(broken_pipe),
            );
            assert_eq!(result, code);
        }
        // 平台特有的“管道已关闭”错误码。
        #[cfg(windows)]
        for raw in [109, 232] {
            let error = io::Error::from_raw_os_error(raw);
            assert!(is_closed_pipe(&error), "{raw}");
        }
        #[cfg(unix)]
        assert!(is_closed_pipe(&io::Error::from_raw_os_error(32)), "EPIPE");
    }

    #[test]
    fn plt_009_other_write_errors_are_reported_without_detail_and_fail_a_successful_command() {
        fn denied() -> io::Error {
            io::Error::new(io::ErrorKind::PermissionDenied, "C:\\secret\\out.txt")
        }
        assert!(!is_closed_pipe(&denied()));
        let mut stderr = Vec::new();
        let result = emit(&output_with(0), &mut FailingWriter(denied), &mut stderr);
        assert_eq!(result, ErrorCode::Internal.exit_code());
        let text = String::from_utf8(stderr).expect("文本");
        assert!(text.contains("写出命令的输出失败"), "{text}");
        assert!(
            !text.contains("secret"),
            "只说错误类别，不带系统消息：{text}"
        );
        // 命令本来就失败时保持它的退出码。
        let mut stderr = Vec::new();
        assert_eq!(
            emit(&output_with(10), &mut FailingWriter(denied), &mut stderr),
            10
        );
        // 一切正常：原样写出。
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(emit(&output_with(4), &mut out, &mut err), 4);
        assert_eq!(out.len(), 1000);
        assert_eq!(err, "下一步：\n".as_bytes());
    }

    // -----------------------------------------------------------------------------------------
    // 终端逐行输入的读取错误（CLI-11）
    // -----------------------------------------------------------------------------------------

    #[test]
    fn nte_001_a_terminal_read_error_aborts_the_note_instead_of_saving_a_truncated_one() {
        let temp = TempDir::new("typed-read-error");
        // 读到两行之后读取失败（如 GBK 终端里的中文）：中止，什么都不保存。
        let console = ScriptedConsole::interactive(&["第一行\n", "第二行\n"]).then_read_error();
        let failed = clairmap_io(
            &temp,
            &console,
            &ScriptedIo::default(),
            &["clairmap", "note", "add", "--json"],
        );
        assert_eq!(failed.code, 2, "{}", failed.stdout);
        let envelope = json_of(&failed);
        assert_eq!(envelope["error"]["code"], "USAGE");
        assert!(
            envelope["error"]["hint"]
                .as_str()
                .is_some_and(|hint| hint.contains("--text -")),
            "提示改用标准输入：{envelope}"
        );
        assert!(!failed.stdout.contains("第一行"), "不回显已输入的内容");
        assert!(!failed.stderr.contains("已记下"));
        assert_eq!(console.asked(), 3, "两行加失败的那一次询问");
        let notes = plain(
            &temp,
            &["clairmap", "batch", "list", "--kind", "note", "--json"],
        );
        let list: BatchList = serde_json::from_value(data_of(&notes)).expect("契约");
        assert_eq!(list.total, 0, "没有保存任何笔记");

        // 第一行就失败：同样是读取失败，而不是“没有给出笔记内容”。
        let console = ScriptedConsole::interactive(&[]).then_read_error();
        let first = clairmap_io(
            &temp,
            &console,
            &ScriptedIo::default(),
            &["clairmap", "note", "add"],
        );
        assert_eq!(first.code, 2);
        assert!(
            first.stderr.contains("读取终端里输入的笔记失败"),
            "{}",
            first.stderr
        );

        // 正常的输入结束（Ctrl-D）照常保存。
        let console = ScriptedConsole::interactive(&["第一行\n", "第二行\n"]);
        let saved = clairmap_io(
            &temp,
            &console,
            &ScriptedIo::default(),
            &["clairmap", "note", "add", "--json"],
        );
        assert_eq!(saved.code, 0, "{}", saved.stderr);
    }

    #[test]
    fn sec_011_a_terminal_read_error_while_confirming_cancels_the_destructive_command() {
        let temp = TempDir::new("confirm-read-error");
        let a = create_project(&temp, "甲公司", "甲");
        let console = ScriptedConsole::interactive(&[]).then_read_error();
        let output = clairmap(
            &temp,
            &console,
            &["clairmap", "project", "delete", "--project", &a, "--json"],
        );
        assert_eq!(output.code, 5, "{}", output.stdout);
        assert_eq!(json_of(&output)["error"]["code"], "DENIED");
        assert!(project_ids(&temp).contains(&a), "项目原样保留");
    }

    // -----------------------------------------------------------------------------------------
    // 呈现：批次状态未知、首次来源标注自动、空列表的说法（K5、K7、CLI-08）
    // -----------------------------------------------------------------------------------------

    #[test]
    fn ing_004_an_unknown_batch_state_is_shown_as_unknown_in_list_and_report() {
        let batch = BatchInfo {
            state: "unknown".to_string(),
            ..hostile_batch()
        };
        let list = BatchList {
            batches: vec![BatchSummary {
                batch: batch.clone(),
                counts: BatchCounts::default(),
            }],
            total: 1,
        };
        let shown = render::text("batch.list", &serde_json::to_value(&list).expect("序列化"));
        assert!(shown.contains("状态未知（读不了操作锁文件）"), "{shown}");
        assert!(!shown.contains("已中断"), "不能说成已中断：{shown}");
        let report = ImportReport {
            batch,
            counts: BatchCounts::default(),
            items: Vec::new(),
            omitted: 0,
            page: PageInfo {
                offset: 0,
                limit: 100,
                total: 0,
            },
            resumed: false,
            repaired_objects: 0,
            limits_hit: Vec::new(),
            parse: None,
            pipeline: None,
            read_as: None,
            registered_loss: None,
            category: None,
        };
        let shown = render::text(
            "batch.show",
            &serde_json::to_value(&report).expect("序列化"),
        );
        assert!(shown.contains("状态未知（读不了操作锁文件）"), "{shown}");
        assert!(!shown.contains("状态：状态未知"), "不重复写“状态”：{shown}");
        assert!(shown.contains("操作锁文件的权限"), "{shown}");
    }

    #[test]
    fn ing_008_document_list_and_detail_mark_an_automatic_first_source() {
        let summary = |source: Option<&str>, auto: bool| DocumentSummary {
            document_id: format!("doc_{}", "ab".repeat(16)),
            sha256: "00".repeat(32),
            size: 5,
            created_at: "2026-11-30T00:00:00.000Z".to_string(),
            provenance_count: 1,
            first_batch_id: Some("01900000-0000-7000-8000-000000000000".to_string()),
            first_imported_at: None,
            first_file_name: Some("a.zip".to_string()),
            first_source: source.map(ToString::to_string),
            first_source_auto: auto,
            first_method: Some("file".to_string()),
            parse_status: None,
            category: None,
            sensitivity: None,
            tags: Vec::new(),
            reparse_waiting: None,
        };
        let list_text = |summary: DocumentSummary| {
            let list = DocumentList {
                documents: vec![summary],
                page: PageInfo {
                    offset: 0,
                    limit: 100,
                    total: 1,
                },
            };
            render::text("doc.list", &serde_json::to_value(&list).expect("序列化"))
        };
        let detail_text = |summary: DocumentSummary| {
            let detail = DocumentDetail {
                document: summary,
                object: None,
                first_provenance: None,
                parse: None,
                chain: None,
                content: None,
                location: None,
                hints: None,
                extraction: None,
                notes: None,
                read_as: None,
            };
            render::text("doc.show", &serde_json::to_value(&detail).expect("序列化"))
        };
        let url = "https://example.test/a.zip";
        // 自动取得的下载地址标注“自动”；用户填的不标；没有来源就不列这一项。
        assert!(list_text(summary(Some(url), true)).contains(&format!("来源 {url}（自动）")));
        let given = list_text(summary(Some("客户提供"), false));
        assert!(
            given.contains("来源 客户提供\n") && !given.contains("自动"),
            "{given}"
        );
        assert!(!list_text(summary(None, false)).contains("来源"));
        assert!(
            detail_text(summary(Some(url), true)).contains(&format!("首次来源：{url}（自动）"))
        );
        let given = detail_text(summary(Some("客户提供"), false));
        assert!(
            given.contains("首次来源：客户提供\n") && !given.contains("自动"),
            "{given}"
        );
        assert!(!detail_text(summary(None, false)).contains("首次来源"));
        // 来源是不可信文本：转义。
        let hostile = list_text(summary(Some(HOSTILE), true));
        assert_no_raw_control(&hostile, "doc.list 的来源");
    }

    // REQ: ING-008
    #[test]
    fn ing_008_duplicate_text_marks_an_automatic_first_source() {
        let info = |source: Option<&str>, auto: bool| DuplicateInfo {
            document_id: format!("doc_{}", "ab".repeat(16)),
            first_batch_id: "01900000-0000-7000-8000-000000000000".to_string(),
            first_imported_at: "2026-11-30T00:00:00.000Z".to_string(),
            first_file_name: Some("a.zip".to_string()),
            first_source: source.map(ToString::to_string),
            first_source_auto: auto,
            first_method: "file".to_string(),
        };
        // 重复项（import、batch show）与随手记的重复提醒共用同一段文字。
        let import_text = |info: DuplicateInfo| {
            let report = ImportReport {
                batch: hostile_batch(),
                counts: BatchCounts::default(),
                items: vec![ImportItem {
                    restored: false,
                    status: "duplicate".to_string(),
                    entry: "file".to_string(),
                    reason: None,
                    path: "data/a.zip".to_string(),
                    path_lossy: false,
                    path_raw_b64: None,
                    size: Some(5),
                    document_id: Some(format!("doc_{}", "ab".repeat(16))),
                    provenance_id: None,
                    duplicate_of: Some(info),
                    read_as: None,
                    kept_category: None,
                }],
                omitted: 0,
                page: PageInfo {
                    offset: 0,
                    limit: 100,
                    total: 1,
                },
                resumed: false,
                repaired_objects: 0,
                limits_hit: Vec::new(),
                parse: None,
                pipeline: None,
                read_as: None,
                registered_loss: None,
                category: None,
            };
            render::text("import", &serde_json::to_value(&report).expect("序列化"))
        };
        let note_text = |info: DuplicateInfo| {
            let note = NoteAddResult {
                restored: false,
                kept_category: None,
                category_not_used: false,
                classify_command: None,
                note_id: None,
                document_id: format!("doc_{}", "ab".repeat(16)),
                batch_id: None,
                provenance_id: None,
                created_note: false,
                existing_notes: Vec::new(),
                existing_notes_total: None,
                created_document: false,
                size: 5,
                duplicate: Some(info),
                parse: None,
            };
            render::text("note.add", &serde_json::to_value(&note).expect("序列化"))
        };
        let url = "https://example.test/a.zip";
        for (command, text) in [
            ("import", import_text(info(Some(url), true))),
            ("note.add", note_text(info(Some(url), true))),
        ] {
            assert!(
                text.contains(&format!("来源 {url}（自动）")),
                "{command}：自动取得的下载地址标注“自动”：{text}"
            );
        }
        // 用户填的来源不标；没有来源显示“无”。
        for text in [
            import_text(info(Some("客户提供"), false)),
            note_text(info(Some("客户提供"), false)),
        ] {
            assert!(
                text.contains("来源 客户提供）") && !text.contains("自动"),
                "{text}"
            );
        }
        for text in [import_text(info(None, false)), note_text(info(None, false))] {
            assert!(
                text.contains("来源 无）") && !text.contains("自动"),
                "{text}"
            );
        }
    }

    #[test]
    fn ing_004_an_empty_document_list_for_a_batch_says_the_batch_has_no_provenance_records() {
        let temp = TempDir::new("empty-batch-docs");
        let root = corpus(&temp);
        assert_eq!(
            plain(&temp, &["clairmap", "import", &root, "--recursive"]).code,
            0
        );
        // 全是重复、策略 remind：没有追加出处，这个批次没有出处记录。
        let again = plain(
            &temp,
            &[
                "clairmap",
                "import",
                &root,
                "--recursive",
                "--on-duplicate",
                "remind",
                "--json",
            ],
        );
        assert_eq!(again.code, 0, "{}", again.stderr);
        let report: ImportReport = serde_json::from_value(data_of(&again)).expect("契约");
        assert_eq!((report.counts.imported, report.counts.duplicate), (0, 3));
        // 这次导入的下一步建议里没有 `doc list --batch`（它只会得到下面那个空列表）。
        assert!(
            !again.stderr.contains("doc list --batch"),
            "{}",
            again.stderr
        );
        assert!(
            again.stderr.contains("--status duplicate"),
            "{}",
            again.stderr
        );
        let batch = report.batch.batch_id;
        let batch_docs = plain(&temp, &["clairmap", "doc", "list", "--batch", &batch]);
        assert_eq!(batch_docs.code, 0, "{}", batch_docs.stderr);
        assert!(
            batch_docs.stdout.contains("这个批次没有出处记录"),
            "{}",
            batch_docs.stdout
        );
        assert!(
            !batch_docs.stdout.contains("导入资料"),
            "{}",
            batch_docs.stdout
        );
        // 不带 --batch 的空列表仍是“没有文档”。
        let empty = TempDir::new("empty-project-docs");
        let none = plain(&empty, &["clairmap", "doc", "list"]);
        assert!(
            none.stdout.contains("没有文档。用 clairmap import"),
            "{}",
            none.stdout
        );
    }
    // REQ: ING-009（`password add` 从标准输入或终端读入口令，`password list` 列出，`password remove` 删除；
    //       ADR-0036 D63 第 4 点、D68 第 1 点）
    // REQ: LLM-001（口令不经命令行参数传入：`password add` 没有这样的参数，没有终端又没有 `--stdin` 时是用法错误）
    // REQ: SEC-012（遮挡模式下 `password list` 给固定的遮挡串）
    // REQ: LOG-004、SEC-006（口令不进命令的输出、提示与错误信息）
    #[test]
    fn ing_009_password_add_reads_the_secret_from_stdin_or_the_terminal_and_never_prints_it() {
        let temp = TempDir::new("password");
        let secret = "季度归档的口令 Q4-2026";
        // 没有交互终端又没有 --stdin：用法错误（退出码 2），建议加 --stdin。
        let refused = plain(&temp, &["clairmap", "password", "add", "--json"]);
        assert_eq!(refused.code, 2, "{}", refused.stderr);
        assert_eq!(
            json_of(&refused)["error"]["code"],
            serde_json::json!("USAGE")
        );
        assert!(refused.stdout.contains("--stdin"), "{}", refused.stdout);
        let empty = plain(&temp, &["clairmap", "password", "list", "--json"]);
        assert_eq!(data_of(&empty)["entries"], serde_json::json!([]));

        // --stdin：从标准输入读一行（去掉行尾的换行）。命令的输出里没有口令。
        let stdin = ScriptedIo::with_stdin(format!("{secret}\n").as_bytes());
        let added = clairmap_io(
            &temp,
            &ScriptedConsole::non_interactive(),
            &stdin,
            &["clairmap", "password", "add", "--stdin", "--json"],
        );
        assert_eq!(added.code, 0, "{}", added.stderr);
        let data = data_of(&added);
        assert_eq!(
            (data["index"].clone(), data["added"].clone()),
            (serde_json::json!(1), serde_json::json!(true))
        );
        assert!(
            !added.stdout.contains(secret) && !added.stderr.contains(secret),
            "命令的输出里没有口令：{}{}",
            added.stdout,
            added.stderr
        );
        // 列表：默认不遮挡，口令原样给出。
        let listed = plain(&temp, &["clairmap", "password", "list", "--json"]);
        assert_eq!(listed.code, 0, "{}", listed.stderr);
        assert_eq!(
            data_of(&listed)["entries"][0]["value"],
            serde_json::json!(secret)
        );
        let shown = plain(&temp, &["clairmap", "password", "list"]);
        assert_eq!(shown.code, 0, "{}", shown.stderr);
        assert!(shown.stdout.contains(secret), "{}", shown.stdout);
        // 遮挡模式（SEC-012）：固定的遮挡串，整个输出里没有口令。
        let set = plain(
            &temp,
            &["clairmap", "config", "set", "display.mask_secrets", "true"],
        );
        assert_eq!(set.code, 0, "{}", set.stderr);
        let masked = plain(&temp, &["clairmap", "password", "list"]);
        assert_eq!(masked.code, 0, "{}", masked.stderr);
        assert!(
            !masked.stdout.contains(secret) && !masked.stderr.contains(secret),
            "{}{}",
            masked.stdout,
            masked.stderr
        );
        assert!(
            masked
                .stdout
                .contains(clairmap_contracts::password_cmd::MASKED_VALUE),
            "{}",
            masked.stdout
        );
        let masked_json = plain(&temp, &["clairmap", "password", "list", "--json"]);
        assert_eq!(data_of(&masked_json)["masked"], serde_json::json!(true));
        assert!(!masked_json.stdout.contains(secret));
        let unset = plain(
            &temp,
            &["clairmap", "config", "set", "display.mask_secrets", "false"],
        );
        assert_eq!(unset.code, 0, "{}", unset.stderr);

        // 交互终端：无回显读入（提示在 stderr，不进 stdout）。
        let console = ScriptedConsole::interactive(&["typed at the terminal"]);
        let added = clairmap_io(
            &temp,
            &console,
            &ScriptedIo::default(),
            &["clairmap", "password", "add", "--json"],
        );
        assert_eq!(added.code, 0, "{}", added.stderr);
        assert_eq!(console.asked(), 1);
        assert_eq!(console.prompts.borrow()[0], "口令（不回显）：");
        assert!(
            !added.stdout.contains("typed at the terminal")
                && !added.stderr.contains("typed at the terminal"),
            "{}{}",
            added.stdout,
            added.stderr
        );
        let listed = plain(&temp, &["clairmap", "password", "list", "--json"]);
        assert_eq!(
            data_of(&listed)["entries"][0]["value"],
            serde_json::json!("typed at the terminal")
        );

        // 删除：按序号；再按条目 ID 的前缀；都没有了以后再删是 NOT_FOUND。
        let removed = plain(&temp, &["clairmap", "password", "remove", "1", "--json"]);
        assert_eq!(removed.code, 0, "{}", removed.stderr);
        assert_eq!(data_of(&removed)["removed"], serde_json::json!(1));
        let listed = plain(&temp, &["clairmap", "password", "list", "--json"]);
        let id = data_of(&listed)["entries"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let removed = plain(
            &temp,
            &["clairmap", "password", "remove", &id[..8], "--json"],
        );
        assert_eq!(removed.code, 0, "{}", removed.stderr);
        assert_eq!(data_of(&removed)["removed"], serde_json::json!(1));
        let gone = plain(
            &temp,
            &["clairmap", "password", "remove", "--all", "--json"],
        );
        assert_eq!(gone.code, 0, "{}", gone.stderr);
        assert_eq!(data_of(&gone)["removed"], serde_json::json!(0));

        // 空输入、空行、超过 256 字节、不是合法 UTF-8：都是用法错误，错误信息里没有读到的内容。
        let long = "z".repeat(257);
        for (bytes, expected) in [
            (Vec::new(), "没有读到口令"),
            (b"\n".to_vec(), "不能为空"),
            (format!("{long}\n").into_bytes(), "超过 256 字节"),
            (vec![0xFF, 0xFE, b'\n'], "UTF-8"),
        ] {
            let stdin = ScriptedIo::with_stdin(&bytes);
            let output = clairmap_io(
                &temp,
                &ScriptedConsole::non_interactive(),
                &stdin,
                &["clairmap", "password", "add", "--stdin", "--json"],
            );
            assert_eq!(output.code, 2, "{expected}：{}", output.stderr);
            assert!(
                output.stdout.contains(expected),
                "{expected}：{}{}",
                output.stdout,
                output.stderr
            );
            assert!(!output.stdout.contains(&long) && !output.stderr.contains(&long));
        }
        // 帮助里写着口令从终端或标准输入读入，命令没有接收口令的参数（LLM-001）。
        let spec = clairmap_core::commands::find("password.add").expect("已登记");
        assert_eq!(
            spec.args.iter().map(|arg| arg.name).collect::<Vec<_>>(),
            ["until", "project", "stdin"]
        );
        let help = plain(&temp, &["clairmap", "password", "add", "--help"]);
        assert_eq!(help.code, 0, "{}", help.stderr);
        assert!(help.stdout.contains("--stdin"), "{}", help.stdout);
    }

    // -----------------------------------------------------------------------------------------
    // Ctrl-C（ADR-0039 D93 第 8 点；NFR-005、PLT-009）
    // -----------------------------------------------------------------------------------------

    /// 中断标志已置起时 `extract run` 以 `interrupted` 收尾：文本输出写“抽取被中断”，`--json` 的信封仍是 ok、
    /// `data.interrupted` 为真，退出码都是 130；画笔上提示一次“再按一次 Ctrl-C 立即退出”。没有置起时照常成功、退出码 0。
    // REQ: NFR-005
    // REQ: PLT-009
    #[test]
    fn nfr_005_cli_extract_run_with_the_interrupt_flag_set_ends_interrupted_with_exit_code_130() {
        let temp = TempDir::new("extract-interrupt");
        let console = ScriptedConsole::non_interactive();

        let (io, painter) = ScriptedIo::default()
            .with_interrupt_requested()
            .with_painter();
        let text = clairmap_io(&temp, &console, &io, &["clairmap", "extract", "run"]);
        assert_eq!(io.interrupt_installs(), 1, "extract run 安装中断处理");
        assert_eq!(text.code, 130, "{}{}", text.stdout, text.stderr);
        assert!(text.stdout.contains("抽取被中断"), "{}", text.stdout);
        assert!(
            painter
                .texts("line")
                .contains(&INTERRUPT_NOTICE.to_string()),
            "{:?}",
            painter.events()
        );

        let io = ScriptedIo::default().with_interrupt_requested();
        let json = clairmap_io(
            &temp,
            &console,
            &io,
            &["clairmap", "extract", "run", "--json"],
        );
        assert_eq!(json.code, 130, "{}{}", json.stdout, json.stderr);
        let envelope = json_of(&json);
        assert_eq!(envelope["ok"], true, "中断不是失败：{envelope}");
        assert_eq!(envelope["data"]["interrupted"], true, "{envelope}");

        // 没有中断：照常成功，没有 interrupted，也没有中断提示。
        let (io, painter) = ScriptedIo::default().with_painter();
        let normal = clairmap_io(
            &temp,
            &console,
            &io,
            &["clairmap", "extract", "run", "--json"],
        );
        assert_eq!(normal.code, 0, "{}{}", normal.stdout, normal.stderr);
        assert!(json_of(&normal)["data"].get("interrupted").is_none());
        assert!(
            !painter
                .texts("line")
                .contains(&INTERRUPT_NOTICE.to_string()),
            "{:?}",
            painter.events()
        );
    }

    /// 核心不支持中断的命令不安装 Ctrl-C 处理（Ctrl-C 仍直接结束进程），只读命令也不装。
    // REQ: NFR-005
    #[test]
    fn nfr_005_cli_installs_the_interrupt_handler_only_for_interruptible_commands() {
        let temp = TempDir::new("interrupt-scope");
        let console = ScriptedConsole::non_interactive();
        let root = corpus(&temp);
        for command in [
            &["clairmap", "import", &root, "--recursive", "--no-parse"][..],
            &["clairmap", "extract", "status"],
            &["clairmap", "doctor"],
        ] {
            let io = ScriptedIo::default();
            let _ = clairmap_io(&temp, &console, &io, command);
            assert_eq!(io.interrupt_installs(), 0, "{command:?}");
        }
        assert_eq!(
            INTERRUPTIBLE,
            [
                "extract.run",
                "search.index-run",
                "llm.test",
                "qa.ask",
                "pipeline.run",
                "finding.run"
            ]
        );
    }

    // 此后新增的测试按命令组放进各自的文件（`src/tests/<组>.rs`），不往本模块的末尾追加：
    // 末尾是每条开发线都会去追加的同一个位置。文件里 `use super::*;` 就能用到上面的辅助函数。
    // 一行一个文件，按字母顺序。
    mod classify;
    mod config;
    mod doc_locate;
    mod entity;
    mod finding;
    mod graph;
    mod llm;
    mod mention;
    mod note_versions;
    mod pipeline;
    mod qa;
    mod relation;
    mod search;
}
