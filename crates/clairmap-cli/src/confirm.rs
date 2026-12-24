//! 破坏性命令的确认（SEC-011、PRJ-006；docs/specs/command-api.md 第 4 节）。
//!
//! 规则：
//!
//! 1. 命令带了 `--yes`：直接执行，不询问；
//! 2. 没有 `--yes` 而且有交互终端：显示引擎给出的确认文本（将要销毁什么、规模、能否恢复），要求输入 `yes` 才执行，
//!    其他任何输入（含直接回车、输入流结束）都取消，退出码 `DENIED`；
//! 3. 没有 `--yes` 又没有交互终端（脚本、agent、管道）：以 `USAGE` 失败，什么都不做，也不出现任何交互提示。
//!
//! 确认之后执行的是引擎给出的[确认参数](clairmap_core::commands::Confirmation::params)——用户给的名称或 ID 前缀已经固定为
//! 确认时解析出的对象，所以用户同意的对象与实际执行的对象是同一个，不会因为这段时间里别的进程改了名称而不同（RUN-13）。
//!
//! 另有“适配层不得代为确认”的调用（命令定义里的标记，见 [`confirm_by_human`]）：`--yes` 不能代答，只能在交互终端里由人确认，
//! 非交互时以 `USAGE` 失败；确认后经 `Engine::run_command_confirmed_by_human` 执行，引擎再检查一遍。
//!
//! “交互终端”要求 stdin 与 stderr 都是终端：提示写在 stderr（stdout 只输出结果），用户看不到提示就不能让他盲答。
//! 终端经 [`Console`] 注入，测试用脚本化的实现，不依赖测试进程的 stdin。

use std::io::{self, BufRead, IsTerminal, Write};

use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::worker::PASSWORD_MAX_BYTES;
use clairmap_core::commands::{CommandSpec, Effect};
use clairmap_core::text::{Zeroizing, safe_display};
use clairmap_core::{CommandError, Engine, LongTreeDecision, LongTreePrompt, ParsePrompts};
use serde_json::Value;

use crate::render::{bytes_text, duration_text};

/// 命令行与用户之间的交互通道。
pub(crate) trait Console {
    /// 是否有交互终端。
    fn interactive(&self) -> bool;

    /// 在 stderr 显示 `prompt`，读一行输入：`Ok(Some(行))` 是读到了一行（含行尾换行），`Ok(None)` 是输入流正常结束
    /// （Ctrl-D、Windows 的 Ctrl-Z 加回车），`Err` 是读取失败（Unix 终端里不是 UTF-8 的输入、Windows 控制台里不成对的代理项等）。
    ///
    /// 两种“读不到”必须分开：输入结束是用户说“输完了”，读取失败不是——把它当作输入结束，记笔记就会在出错的那一行
    /// 悄悄截断后保存（CLI-11）。
    fn ask(&self, prompt: &str) -> io::Result<Option<String>>;

    /// 在 stderr 显示 `prompt`，**无回显**读一行口令（`password add` 与解析结束前的口令提示）：`Ok(Some(行))` 是读到了一行
    /// （已去掉行尾的换行与回车，其余空白保留），`Ok(None)` 是输入流正常结束，`Err` 是读取失败（含输入不是合法 UTF-8）。
    /// 实现不得把口令写进任何输出、日志或临时文件（红线 1、8）。
    fn ask_secret(&self, prompt: &str) -> io::Result<Option<Zeroizing<String>>>;
}

/// 真实的终端：stdin 与 stderr。
pub(crate) struct StdConsole;

impl Console for StdConsole {
    fn interactive(&self) -> bool {
        std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
    }

    fn ask(&self, prompt: &str) -> io::Result<Option<String>> {
        let mut stderr = std::io::stderr();
        let _ = write!(stderr, "{prompt}");
        let _ = stderr.flush();
        // 缓冲放在 `Zeroizing` 里：读取出错时已经读到的部分（可能是笔记正文）不留在堆上；读到一行时把它整个移出。
        let mut line = Zeroizing::new(String::new());
        match std::io::stdin().lock().read_line(&mut line) {
            Ok(0) => Ok(None),
            Ok(_) => Ok(Some(std::mem::take(&mut *line))),
            Err(error) => Err(error),
        }
    }

    fn ask_secret(&self, prompt: &str) -> io::Result<Option<Zeroizing<String>>> {
        // 终端设置（关回显、读完恢复）由平台层处理：标准输入不是终端时它照常读一行，调用方先判断 [`Console::interactive`]。
        clairmap_platform::terminal::read_secret_line(prompt)
    }
}

/// 输入是否表示确认：`yes`（不区分大小写）或“是”。`y` 不够：不可恢复的操作要完整地打出来。
fn is_yes(answer: &str) -> bool {
    let answer = answer.trim();
    answer.eq_ignore_ascii_case("yes") || answer == "是"
}

/// 确认凭据属于发出它的进程。只在当前终端明确同意后把它交回核心。
pub(crate) fn confirm_split_current(
    console: &dyn Console,
    error: &CommandError,
    params: &mut Value,
) -> bool {
    let Some(credential) = error
        .advice
        .as_ref()
        .filter(|_| error.code == ErrorCode::EntityIdSplit)
        .filter(|advice| {
            advice
                .params
                .get("can_confirm_current")
                .and_then(Value::as_bool)
                == Some(true)
        })
        .and_then(|advice| {
            advice
                .params
                .get("current_confirmation")
                .and_then(Value::as_str)
        })
    else {
        return false;
    };
    let prompt = format!(
        "{}\n输入 yes 确认按当前一方重试，输入其他内容取消：",
        safe_display(&error.message)
    );
    if !console.interactive()
        || !matches!(console.ask(&prompt), Ok(Some(answer)) if is_yes(&answer))
    {
        return false;
    }
    params["current"] = Value::Bool(true);
    params["current_confirmation"] = Value::from(credential);
    true
}

/// 单份重新解析会让人工处理过的实体失效：把核心列出的名单给人看，同意后带着名单代号重试。
/// 名单在这期间变过，核心会重新列出来，调用方再问一次。
pub(crate) fn confirm_registered(
    console: &dyn Console,
    list: &str,
    code: &str,
    params: &mut Value,
) -> Result<(), CommandError> {
    let prompt = format!("{list}输入 yes 仍要重新解析，输入其他内容取消：");
    match console.ask(&prompt) {
        Ok(Some(answer)) if is_yes(&answer) => {
            params["registered_confirmation"] = Value::from(code);
            Ok(())
        }
        _ => Err(CommandError::new(
            ErrorCode::Denied,
            "已取消，没有做任何改动。",
        )),
    }
}

/// 适配层不得代为确认的调用（命令定义里的 [`CommandSpec::human_confirm`]，如 `config set sandbox.min_level L0`）的确认：
///
/// - 这次调用不需要人确认：什么都不做，返回 `Ok(false)`；
/// - 需要：**不看 `--yes`**；没有交互终端以 `USAGE` 失败，不询问；有交互终端时显示引擎给出的说明（将失去哪些保护），
///   要求输入 `yes`（或“是”），其他任何输入、输入结束、读取失败都取消（`DENIED`）；确认后把参数换成引擎给出的确认参数
///   （破坏性命令另补上 `yes`），返回 `Ok(true)`，调用方随后必须经 `Engine::run_command_confirmed_by_human` 执行。
pub(crate) fn confirm_by_human(
    engine: &Engine,
    spec: &CommandSpec,
    params: &mut Value,
    console: &dyn Console,
) -> Result<bool, CommandError> {
    if spec.human_confirm.is_none() {
        return Ok(false);
    }
    let Some(confirmation) = engine.human_confirmation(spec.name, params)? else {
        return Ok(false);
    };
    if !console.interactive() {
        return Err(CommandError::usage(format!(
            "{} 的这次操作必须由人在交互终端里亲自确认，--yes 不能代答；没有交互终端，什么都没有做。",
            spec.cli_path()
        ))
        .with_hint("在交互终端里（stdin 与 stderr 都是终端）重新运行这条命令，按提示输入 yes"));
    }
    let prompt = format!(
        "{}\n这项操作必须由你亲自确认。输入 yes 确认执行，输入其他内容取消：",
        confirmation.text
    );
    match console.ask(&prompt) {
        Ok(Some(answer)) if is_yes(&answer) => {
            *params = confirmation.params;
            if spec.effect == Effect::Destructive
                && let Some(object) = params.as_object_mut()
            {
                object.insert("yes".to_string(), Value::Bool(true));
            }
            Ok(true)
        }
        _ => Err(CommandError::new(
            ErrorCode::Denied,
            "已取消，没有做任何改动。",
        )),
    }
}

/// 破坏性命令执行前的确认；非破坏性命令什么都不做。确认通过时把参数里的 `yes` 置为真。
pub(crate) fn confirm_destructive(
    engine: &Engine,
    spec: &CommandSpec,
    params: &mut Value,
    console: &dyn Console,
) -> Result<(), CommandError> {
    if spec.effect != Effect::Destructive {
        return Ok(());
    }
    if params.get("yes").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    if !console.interactive() {
        return Err(CommandError::usage(format!(
            "{} 是破坏性操作，不可恢复；没有交互终端时必须加 --yes 明确确认，什么都没有做。",
            spec.cli_path()
        ))
        .with_hint("确认要执行后，加上 --yes 重新运行"));
    }
    // 先取确认内容：对象不存在、命令一定会被拒绝（如删除默认项目）时在这里就报错，不再询问。
    let confirmation = engine.confirmation(spec.name, params.clone())?;
    let (text, pinned) = match confirmation {
        Some(found) => (found.text, Some(found.params)),
        None => (String::new(), None),
    };
    let prompt = format!("{text}\n输入 yes 确认执行，输入其他内容取消：");
    // 读取失败与输入结束一样不算确认：什么都不做。
    match console.ask(&prompt) {
        Ok(Some(answer)) if is_yes(&answer) => {
            // 用确认时解析出的对象执行，而不是回头再解析一遍用户给的文本。
            if let Some(pinned) = pinned {
                *params = pinned;
            }
            if let Some(object) = params.as_object_mut() {
                object.insert("yes".to_string(), Value::Bool(true));
            }
            Ok(())
        }
        _ => Err(CommandError::new(
            ErrorCode::Denied,
            "已取消，没有做任何改动。",
        )),
    }
}

// ---------------------------------------------------------------------------------------------
// 解析的交互钩子（ADR-0036 D62 第 3 点、D63 第 5 点）
// ---------------------------------------------------------------------------------------------

/// CLI 对解析交互钩子（[`clairmap_core::ParsePrompts`]）的实现：真实的终端（标准输入与标准错误）。
///
/// `main` 只在交互终端里（stdin 与 stderr 都是终端，没有 `--json` / `--quiet`，见 [`attach_parse_prompts`]）经
/// [`Engine::with_parse_prompts`] 接上它；其余情形不接，核心按配置键 `parse.on_long_tree` 用非交互的实现（长树照常处理或
/// 直接暂缓，不问口令）。
///
/// - `confirm_long_tree(&LongTreePrompt)`（[`confirm_long_tree_on`]）：在 stderr 显示
///   “文档 {document_id} 展开后还有 {children} 个文件要处理（共 {bytes}），按本机速度预计还要 {时间}。继续(1) / 暂缓这个压缩包(2) /
///   本次都继续(3)”，读一行：`1`、空行、输入结束或读取失败 → `Continue`（没人回答就是继续：能提醒就不拒绝）；`2` → `Hold`；
///   `3` → `ContinueAll`；其他输入再问一次，仍是其他 → `Continue`。提示里只有文档 ID 与计数，没有成员名与路径。提示经 stderr，
///   不进 stdout 的结果。
/// - `ask_password(waiting)`（[`ask_password_on`]）：显示“{waiting} 个加密文件需要口令，输入口令（直接回车跳过）”，**无回显**读一行。
///
/// `confirm_long_tree` 在核心另开的线程上调用（可以一直阻塞到有人回答），`ask_password` 在消费循环的线程上调用；实现
/// `Send + Sync`：终端句柄每次用时现取，不放在字段里。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct TerminalPrompts;

impl ParsePrompts for TerminalPrompts {
    fn confirm_long_tree(&self, prompt: &LongTreePrompt) -> LongTreeDecision {
        confirm_long_tree_on(&StdConsole, prompt)
    }

    fn ask_password(&self, waiting: u64) -> Option<Zeroizing<String>> {
        ask_password_on(&StdConsole, waiting)
    }
}

/// 这次调用要不要把 [`TerminalPrompts`] 接上引擎：只在交互终端里（stdin 与 stderr 都是终端）且没有 `--json`、`--quiet` 时问
/// （D62 第 3 点“交互终端里提示”、D63 第 5 点）；其余情形不接，核心按 `parse.on_long_tree` 处理、不问口令。
pub(crate) fn attach_parse_prompts(json: bool, quiet: bool, interactive: bool) -> bool {
    interactive && !json && !quiet
}

/// 在 `console` 上问一次长树确认（[`ParsePrompts::confirm_long_tree`] 的实现）：没有交互终端按“继续”（能提醒就不拒绝）。
/// 输入 `1` 或直接回车是继续，`2` 暂缓这个压缩包，`3` 本次都继续；其他输入再问一次，仍是其他、输入结束或读取失败都按继续。
pub(crate) fn confirm_long_tree_on(
    console: &dyn Console,
    prompt: &LongTreePrompt,
) -> LongTreeDecision {
    if !console.interactive() {
        return LongTreeDecision::Continue;
    }
    let mut text = format!(
        "文档 {} 展开后还有 {} 个文件要处理（共 {}），按本机速度预计还要 {}。\n继续(1) / 暂缓这个压缩包(2) / 本次都继续(3)：",
        safe_display(&prompt.document_id),
        prompt.children,
        bytes_text(prompt.bytes),
        duration_text(prompt.estimated_secs)
    );
    for attempt in 0..2 {
        let answer = match console.ask(&text) {
            Ok(Some(answer)) => answer,
            Ok(None) | Err(_) => return LongTreeDecision::Continue,
        };
        match answer.trim() {
            "" | "1" => return LongTreeDecision::Continue,
            "2" => return LongTreeDecision::Hold,
            "3" => return LongTreeDecision::ContinueAll,
            _ if attempt == 0 => {
                text = "请输入 1（继续）、2（暂缓这个压缩包）或 3（本次都继续）：".to_string()
            }
            _ => return LongTreeDecision::Continue,
        }
    }
    LongTreeDecision::Continue
}

/// 在 `console` 上问一次口令（[`ParsePrompts::ask_password`] 的实现）：没有交互终端、直接回车（空行）、输入结束、读取失败
/// 或超过 [`PASSWORD_MAX_BYTES`] 字节都是跳过（`None`）。提示与说明里没有读到的内容。
pub(crate) fn ask_password_on(console: &dyn Console, waiting: u64) -> Option<Zeroizing<String>> {
    if !console.interactive() {
        return None;
    }
    let prompt = format!("{waiting} 个加密文件需要口令，输入口令（直接回车跳过）：");
    match console.ask_secret(&prompt) {
        Ok(Some(secret)) if secret.is_empty() => None,
        Ok(Some(secret)) if secret.len() > PASSWORD_MAX_BYTES => {
            eprintln!("口令超过 {PASSWORD_MAX_BYTES} 字节，已跳过。");
            None
        }
        Ok(Some(secret)) => Some(secret),
        Ok(None) => None,
        Err(_) => {
            eprintln!("读取口令失败，已跳过。");
            None
        }
    }
}

#[cfg(test)]
pub(crate) mod fake {
    //! 测试用的脚本化终端。

    use std::cell::{Cell, RefCell};
    use std::io;

    use clairmap_core::text::Zeroizing;

    use super::Console;

    /// 可配置是否交互、预先给定回答，并记录显示过的提示。
    pub(crate) struct ScriptedConsole {
        interactive: bool,
        answers: RefCell<Vec<String>>,
        /// 显示过的全部提示。
        pub(crate) prompts: RefCell<Vec<String>>,
        asked: Cell<u32>,
        /// 提示显示之后、回答给出之前运行一次：模拟用户思考的这段时间里别的进程改动了数据。
        while_thinking: RefCell<Option<Box<dyn FnOnce()>>>,
        /// 给完预设的回答之后，下一次询问是读取失败而不是输入结束。
        read_error_at_end: Cell<bool>,
    }

    impl ScriptedConsole {
        /// 有终端，依次给出 `answers`。
        pub(crate) fn interactive(answers: &[&str]) -> Self {
            Self {
                interactive: true,
                answers: RefCell::new(answers.iter().rev().map(ToString::to_string).collect()),
                prompts: RefCell::new(Vec::new()),
                asked: Cell::new(0),
                while_thinking: RefCell::new(None),
                read_error_at_end: Cell::new(false),
            }
        }

        /// 预设的回答给完之后，终端读取失败（如输入不是合法的 UTF-8），而不是正常的输入结束。
        pub(crate) fn then_read_error(self) -> Self {
            self.read_error_at_end.set(true);
            self
        }

        /// 提示显示之后、回答给出之前，运行一次 `hook`。
        pub(crate) fn while_thinking(self, hook: impl FnOnce() + 'static) -> Self {
            *self.while_thinking.borrow_mut() = Some(Box::new(hook));
            self
        }

        /// 没有终端：任何询问都是错误。
        pub(crate) fn non_interactive() -> Self {
            Self {
                interactive: false,
                ..Self::interactive(&[])
            }
        }

        /// 被询问的次数。
        pub(crate) fn asked(&self) -> u32 {
            self.asked.get()
        }
    }

    impl Console for ScriptedConsole {
        fn interactive(&self) -> bool {
            self.interactive
        }

        fn ask_secret(&self, prompt: &str) -> io::Result<Option<Zeroizing<String>>> {
            assert!(self.interactive, "没有终端时不得询问");
            self.asked.set(self.asked.get() + 1);
            self.prompts.borrow_mut().push(prompt.to_string());
            match self.answers.borrow_mut().pop() {
                Some(answer) => Ok(Some(Zeroizing::new(answer))),
                None if self.read_error_at_end.get() => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "stream did not contain valid UTF-8",
                )),
                None => Ok(None),
            }
        }

        fn ask(&self, prompt: &str) -> io::Result<Option<String>> {
            assert!(self.interactive, "没有终端时不得询问");
            self.asked.set(self.asked.get() + 1);
            self.prompts.borrow_mut().push(prompt.to_string());
            let hook = self.while_thinking.borrow_mut().take();
            if let Some(hook) = hook {
                hook();
            }
            match self.answers.borrow_mut().pop() {
                Some(answer) => Ok(Some(answer)),
                None if self.read_error_at_end.get() => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "stream did not contain valid UTF-8",
                )),
                None => Ok(None),
            }
        }
    }
}

#[cfg(test)]
mod prompts_tests {
    use super::*;
    use crate::confirm::fake::ScriptedConsole;

    // REQ: ING-009（解析结束前的口令提示：有终端时无回显读入，回车与读不到都算跳过；口令只在 `Zeroizing` 里；
    //       ADR-0036 D63 第 5 点）；REQ: SEC-006（提示文字里没有口令）
    #[test]
    fn ing_009_ask_password_reads_one_secret_line_or_skips() {
        let console = ScriptedConsole::interactive(&["季度归档的口令"]);
        assert_eq!(
            ask_password_on(&console, 2).as_deref().map(String::as_str),
            Some("季度归档的口令")
        );
        assert_eq!(console.asked(), 1);
        assert_eq!(console.prompts.borrow().len(), 1);
        let prompt = console.prompts.borrow()[0].clone();
        assert!(prompt.starts_with("2 个加密文件需要口令"), "{prompt}");
        assert!(prompt.contains("直接回车跳过"), "{prompt}");
        assert!(!prompt.contains("季度归档"), "提示里没有口令：{prompt}");
        // 直接回车、输入结束、读取失败：都是跳过。
        for console in [
            ScriptedConsole::interactive(&[""]),
            ScriptedConsole::interactive(&[]),
            ScriptedConsole::interactive(&[]).then_read_error(),
        ] {
            assert!(ask_password_on(&console, 1).is_none());
            assert_eq!(console.asked(), 1, "有终端就要问一次");
        }
        // 超过 256 字节：跳过。
        let long = "x".repeat(257);
        assert!(ask_password_on(&ScriptedConsole::interactive(&[long.as_str()]), 1).is_none());
        let exactly = "y".repeat(256);
        assert_eq!(
            ask_password_on(&ScriptedConsole::interactive(&[exactly.as_str()]), 1)
                .as_deref()
                .map(String::as_str),
            Some(exactly.as_str())
        );
        // 没有终端：不问，直接跳过。
        let console = ScriptedConsole::non_interactive();
        assert!(ask_password_on(&console, 3).is_none());
        assert_eq!(console.asked(), 0);
    }

    // REQ: ING-009（长树确认：1 或回车继续、2 暂缓、3 本次都继续；其他输入再问一次仍按继续；输入结束、读取失败按继续；
    //       没有终端不问；提示里只有文档 ID 与计数；ADR-0036 D62 第 3 点）
    #[test]
    fn ing_009_confirm_long_tree_reads_the_answer_and_defaults_to_continue() {
        let prompt = LongTreePrompt {
            document_id: "doc_0123456789abcdef0123456789abcdef".to_string(),
            children: 12_345,
            bytes: 3 * 1024 * 1024 + 17,
            estimated_secs: 150,
            confirm_minutes: 30,
            doubled: false,
        };
        for (answer, expected) in [
            ("1", LongTreeDecision::Continue),
            ("", LongTreeDecision::Continue),
            ("  2 \n".trim_end(), LongTreeDecision::Hold),
            ("3", LongTreeDecision::ContinueAll),
        ] {
            let console = ScriptedConsole::interactive(&[answer]);
            assert_eq!(
                confirm_long_tree_on(&console, &prompt),
                expected,
                "{answer:?}"
            );
            assert_eq!(console.asked(), 1);
        }
        // 其他输入再问一次：第二次给 2 是暂缓；仍是其他按继续。
        let console = ScriptedConsole::interactive(&["继续", "2"]);
        assert_eq!(
            confirm_long_tree_on(&console, &prompt),
            LongTreeDecision::Hold
        );
        assert_eq!(console.asked(), 2);
        assert_eq!(
            console.prompts.borrow()[1],
            "请输入 1（继续）、2（暂缓这个压缩包）或 3（本次都继续）："
        );
        let console = ScriptedConsole::interactive(&["y", "yes"]);
        assert_eq!(
            confirm_long_tree_on(&console, &prompt),
            LongTreeDecision::Continue
        );
        // 输入结束、读取失败：继续。
        for console in [
            ScriptedConsole::interactive(&[]),
            ScriptedConsole::interactive(&[]).then_read_error(),
        ] {
            assert_eq!(
                confirm_long_tree_on(&console, &prompt),
                LongTreeDecision::Continue
            );
            assert_eq!(console.asked(), 1);
        }
        // 提示：文档 ID、文件数、字节数与时间；没有成员名（提示对象里本来就没有）。
        let console = ScriptedConsole::interactive(&["2"]);
        let _ = confirm_long_tree_on(&console, &prompt);
        let text = console.prompts.borrow()[0].clone();
        assert!(
            text.starts_with(
                "文档 doc_0123456789abcdef0123456789abcdef 展开后还有 12345 个文件要处理"
            ),
            "{text}"
        );
        assert!(
            text.contains("预计还要")
                && text.contains("继续(1)")
                && text.contains("暂缓这个压缩包(2)")
                && text.contains("本次都继续(3)"),
            "{text}"
        );
        // 没有终端：不问，按继续。
        let console = ScriptedConsole::non_interactive();
        assert_eq!(
            confirm_long_tree_on(&console, &prompt),
            LongTreeDecision::Continue
        );
        assert_eq!(console.asked(), 0);
        // 测试进程没有终端：真实的实现不问。
        assert_eq!(
            TerminalPrompts.confirm_long_tree(&prompt),
            LongTreeDecision::Continue
        );
        assert!(TerminalPrompts.ask_password(2).is_none());
    }

    // REQ: ING-009（接上交互钩子的条件：交互终端且没有 --json / --quiet；D62 第 3 点、D63 第 5 点）
    #[test]
    fn ing_009_parse_prompts_are_attached_only_in_an_interactive_terminal() {
        assert!(attach_parse_prompts(false, false, true));
        assert!(!attach_parse_prompts(true, false, true), "--json");
        assert!(!attach_parse_prompts(false, true, true), "--quiet");
        assert!(!attach_parse_prompts(false, false, false), "没有终端");
    }
}
