//! 分层帮助与中文提示（PLT-018，见 docs/specs/command-api.md 第 7 节）。
//!
//! 不使用 clap 自带的英文帮助与错误输出：概览只列常用命令，命令帮助只列常用参数，
//! 示例一律放在最后；输入有误时只给就近的中文提示。

use clairmap_core::commands::{self, ArgKind, CommandSpec};
use clairmap_core::text::safe_display;
use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::{Arg, ArgAction, Command};

/// 简要帮助最后的典型用法。
pub(crate) const OVERVIEW_EXAMPLES: &[(&str, &str)] = &[
    (
        "初始化（首次运行需要数据的命令时也会自动完成）",
        "clairmap init",
    ),
    (
        "新建项目（公司全称与简称必填）",
        r#"clairmap project create --company-name "临澜示例科技有限公司" --short-name 临澜科技"#,
    ),
    (
        "导入客户提供的资料（中断后重跑同一条命令即续导）",
        r#"clairmap import D:\资料\临澜科技 --recursive --source "客户提供""#,
    ),
    (
        "记一条现场访谈得到的信息（正文从标准输入读取，不留在命令行上；在终端里不带 --text 则逐行输入）",
        r#"clairmap note add --text - --source "现场访谈""#,
    ),
    ("列出项目，标出当前项目", "clairmap project list"),
    ("环境自检，以 JSON 输出", "clairmap doctor --json"),
    ("查看某个命令的全部参数与示例", "clairmap import -h"),
    ("查看完整帮助（含全部命令）", "clairmap --help"),
];

/// 输入有误时的提示。
pub(crate) struct Hint {
    /// 出了什么问题。
    pub(crate) message: String,
    /// 怎么改：用法、示例或下一步。
    pub(crate) guidance: String,
}

impl Hint {
    /// 面向终端的完整文本。
    pub(crate) fn render(&self) -> String {
        format!("{}\n{}", self.message, self.guidance)
    }
}

/// 某个命令的示例：命令路径如 `key path`。命令组（如 `key`）取其下各命令的第一条示例。
pub(crate) fn examples_for(path: &str) -> Vec<(&'static str, &'static str)> {
    let name = path.replace(' ', ".");
    if let Some(spec) = commands::find(&name) {
        return spec
            .examples
            .iter()
            .map(|example| (example.note, example.command))
            .collect();
    }
    let prefix = format!("{name}.");
    commands::registry()
        .iter()
        .filter(|spec| spec.name.starts_with(&prefix))
        .filter_map(|spec| spec.examples.first())
        .map(|example| (example.note, example.command))
        .collect()
}

/// 简要帮助中的常用命令，按次序排列。
fn common_commands() -> Vec<&'static CommandSpec> {
    let mut common: Vec<&CommandSpec> = commands::registry()
        .iter()
        .filter(|spec| spec.overview.is_some())
        .collect();
    common.sort_by_key(|spec| spec.overview);
    common
}

/// 一组命令的说明表：命令路径左对齐，说明在右。
fn command_table(specs: &[&CommandSpec]) -> String {
    let width = specs
        .iter()
        .map(|spec| spec.cli_path().len())
        .max()
        .unwrap_or(0)
        + 2;
    specs
        .iter()
        .map(|spec| format!("  {:<width$}{}\n", spec.cli_path(), spec.summary))
        .collect()
}

/// 用户是否请求帮助：顶层 `-h` 为简要帮助、`--help` 为完整帮助；在某个命令后时，两者都显示该命令的完整帮助。
/// 返回命令路径与是否显示完整帮助。在解析之前判断，这样即使缺少必填参数也能看到帮助。
pub(crate) fn requested(root: &Command, args: &[String]) -> Option<(Vec<String>, bool)> {
    let rest = args.get(1..).unwrap_or_default();
    let long = rest.iter().any(|arg| arg == "--help");
    let short = rest.iter().any(|arg| arg == "-h");
    if !long && !short {
        return None;
    }
    let path = command_path(root, args);
    let full = long || !path.is_empty();
    Some((path, full))
}

/// 从参数中找出命令路径，如 `clairmap help version` 得到 `["help"]`。
///
/// 以 `-` 开头的记号跳过；带值的全局选项（`--key-dir`、`--data-dir`，由 `commands::GLOBAL_OPTIONS` 派生）连同后面的值一起跳过：
/// 值（目录）不以 `-` 开头，否则会被当成子命令名去匹配，匹配不到就中断，路径为空，`clairmap --data-dir D note add -h`
/// 显示的就成了总览。`--key-dir=K` 的写法是一个记号，本来就以 `-` 开头。
pub(crate) fn command_path(root: &Command, args: &[String]) -> Vec<String> {
    let mut path = Vec::new();
    let mut current = root;
    let mut tokens = args.iter().skip(1);
    while let Some(token) = tokens.next() {
        if token.starts_with('-') {
            if takes_value(token) {
                tokens.next();
            }
            continue;
        }
        match current.find_subcommand(token) {
            Some(sub) => {
                path.push(token.clone());
                current = sub;
            }
            None => break,
        }
    }
    path
}

/// 记号是不是一个带值的全局选项（值写在下一个记号里）：`--key-dir`、`--data-dir`；开关（`--quiet`）与 `--选项=值` 的写法不是。
fn takes_value(token: &str) -> bool {
    token.strip_prefix("--").is_some_and(|long| {
        commands::GLOBAL_OPTIONS
            .iter()
            .any(|option| option.kind == ArgKind::Option && option.long() == long)
    })
}

/// 渲染帮助：路径为空时按 `full` 显示简要或完整帮助；路径不为空时显示该命令（或命令组）的完整帮助。
pub(crate) fn render(root: &Command, path: &[String], full: bool) -> String {
    if path.is_empty() {
        return if full { full_help() } else { overview() };
    }
    let mut current = root;
    for (index, name) in path.iter().enumerate() {
        match current.find_subcommand(name) {
            Some(sub) => current = sub,
            None => return unknown_topic(current, &path[..index], name),
        }
    }
    if current.has_subcommands() {
        group_help(current, path)
    } else {
        command_help(current, path)
    }
}

/// 简要帮助：常用命令与典型用法，示例放在最后。
pub(crate) fn overview() -> String {
    let mut out = String::from(
        "clairmap —— 本地加密资料库与风险分析工具\n\n用法：clairmap <命令> [参数]\n\n常用命令：\n",
    );
    out.push_str(&command_table(&common_commands()));
    out.push_str("\n完整帮助：clairmap --help    某个命令的帮助：clairmap <命令> -h\n\n");
    push_examples(&mut out, OVERVIEW_EXAMPLES);
    out
}

/// 提示里回显用户输入时的最大字符数：只用来认出是哪一个记号，不把一整段输入抄回屏幕。
const ECHO_MAX_CHARS: usize = 32;

/// 提示里回显一段用户输入：限长（超出的部分用省略号），再经 `safe_display` 转义控制字符与双向控制字符。
/// 只用于“是哪个命令或选项写错了”这类短标识；笔记正文、取值这样可能含敏感内容的输入不回显（见 [`explain_error`]）。
fn echoed(text: &str) -> String {
    let mut shown: String = text.chars().take(ECHO_MAX_CHARS).collect();
    if text.chars().count() > ECHO_MAX_CHARS {
        shown.push('…');
    }
    safe_display(&shown)
}

/// 只由字母、数字、连字符与下划线组成的名字（来自命令定义的选项名、命令名）：可以原样放进提示。
fn is_plain_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// 把 clap 的解析错误翻译成就近的中文提示。
///
/// **不回显用户给的取值**（LOG-004、command-api.md 第 12.5 节）：忘写 `--text` 的 `clairmap note add "<正文>"` 会让 clap 把整段正文当作
/// 多出来的位置参数，`--depth <值>` 的值也可能是任何东西；提示写进 stderr，`--json` 时还写进 stdout 的错误信封，
/// 脚本与 agent 常把它们记进日志。所以：
///
/// - 位置参数形态的 `UnknownArgument` 只说“多出一个位置参数（内容已省略）”；写成选项形态（以 `-` 开头）的只回显选项名，限长并转义；
/// - `InvalidValue` 只给选项名与可选值，不回显 clap 报告的 `given`；
/// - `InvalidSubcommand` 的名称限长并经 `safe_display`。
pub(crate) fn explain_error(root: &Command, args: &[String], error: &clap::Error) -> Hint {
    let path = command_path(root, args);
    let value = |kind| context(error, kind);
    match error.kind() {
        ErrorKind::InvalidSubcommand => {
            let name = value(ContextKind::InvalidSubcommand).unwrap_or_default();
            let mut message = format!("未知命令：{}。", echoed(&name));
            // 候选来自命令定义，不是用户输入；仍只接受规规矩矩的名字。
            if let Some(suggested) =
                value(ContextKind::SuggestedSubcommand).filter(|s| is_plain_name(s))
            {
                // 命令组之下的候选要带上组名，如 clairmap key path。
                let prefix: String = path.iter().map(|part| format!("{part} ")).collect();
                message.push_str(&format!("是不是要输入：clairmap {prefix}{suggested}？"));
            }
            Hint {
                message,
                guidance: "运行 clairmap -h 查看常用命令，clairmap --help 查看全部命令。\n"
                    .to_string(),
            }
        }
        ErrorKind::MissingSubcommand => Hint {
            message: format!("缺少子命令：clairmap {} 后面要跟一个命令。", path.join(" ")),
            guidance: usage_and_examples(root, &path),
        },
        ErrorKind::UnknownArgument => {
            let name = value(ContextKind::InvalidArg).unwrap_or_default();
            let mut message = if name.starts_with('-') {
                format!("未知参数：{}。", echoed(&name))
            } else {
                // 不是选项：多出来的位置参数。内容可能是用户本想记下的笔记正文，不回显。
                let advice = if path == ["note", "add"] {
                    "；笔记正文要用 --text - 从标准输入读取（不会留在命令行上），或用 --from-clipboard"
                } else {
                    ""
                };
                format!("多出一个位置参数（内容已省略）{advice}。")
            };
            if let Some(suggested) = value(ContextKind::SuggestedArg)
                .filter(|s| s.strip_prefix("--").is_some_and(is_plain_name))
            {
                message.push_str(&format!("是不是要输入：{suggested}？"));
            }
            Hint {
                message,
                guidance: usage_and_examples(root, &path),
            }
        }
        ErrorKind::MissingRequiredArgument => {
            let missing = value(ContextKind::InvalidArg).unwrap_or_default();
            Hint {
                message: format!("缺少必填参数：{missing}"),
                guidance: usage_and_examples(root, &path),
            }
        }
        ErrorKind::InvalidValue | ErrorKind::ValueValidation => {
            // 只给选项名与可选值（来自命令定义）；用户给的取值不回显。
            let name = value(ContextKind::InvalidArg).unwrap_or_default();
            let mut message = format!("参数 {} 的取值无效。", echoed(&name));
            if let Some(valid) = value(ContextKind::ValidValue) {
                message.push_str(&format!("可选值：{}。", echoed(&valid)));
            }
            Hint {
                message,
                guidance: usage_and_examples(root, &path),
            }
        }
        ErrorKind::ArgumentConflict => {
            let name = value(ContextKind::InvalidArg).unwrap_or_default();
            let prior = value(ContextKind::PriorArg).unwrap_or_default();
            Hint {
                message: format!(
                    "参数 {} 不能与 {} 同时使用。",
                    echoed(&name),
                    echoed(&prior)
                ),
                guidance: usage_and_examples(root, &path),
            }
        }
        _ => Hint {
            message: "参数有误。".to_string(),
            guidance: usage_and_examples(root, &path),
        },
    }
}

fn context(error: &clap::Error, kind: ContextKind) -> Option<String> {
    let text = match error.get(kind)? {
        ContextValue::String(value) => value.clone(),
        ContextValue::Strings(values) => values.join("、"),
        ContextValue::StyledStr(value) => value.to_string(),
        ContextValue::StyledStrs(values) => values
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("、"),
        ContextValue::Number(value) => value.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// 完整帮助：全部命令与通用选项，最后是每个命令的第一条示例。
fn full_help() -> String {
    let mut out = String::from(
        "clairmap —— 本地加密资料库与风险分析工具\n\n用法：clairmap <命令> [参数]\n\n全部命令：\n",
    );
    let all: Vec<&CommandSpec> = commands::registry().iter().collect();
    out.push_str(&command_table(&all));
    out.push_str("\n通用选项：\n");
    let mut rows = vec![("--json".to_string(), "以 JSON 信封输出".to_string())];
    for option in commands::GLOBAL_OPTIONS {
        // 开关（如 --quiet）没有值占位符。
        let left = if option.kind == commands::ArgKind::Flag {
            format!("--{}", option.long())
        } else {
            format!("--{} <{}>", option.long(), option.value_name)
        };
        rows.push((left, option.help.to_string()));
    }
    rows.extend([
        ("-h".to_string(), "简要帮助：常用命令与典型用法".to_string()),
        (
            "--help".to_string(),
            "完整帮助：全部命令与通用选项".to_string(),
        ),
        ("-V、--version".to_string(), "显示版本号".to_string()),
    ]);
    out.push_str(&aligned(&rows));
    out.push_str("\n某个命令的帮助：clairmap <命令> -h\n\n");
    let examples: Vec<(&str, &str)> = all
        .iter()
        .filter_map(|spec| spec.examples.first())
        .map(|example| (example.note, example.command))
        .collect();
    push_examples(&mut out, &examples);
    out
}

/// 命令组的帮助：列出组内的命令，示例（各命令的第一条）放在最后。
fn group_help(group: &Command, path: &[String]) -> String {
    let full = format!("clairmap {}", path.join(" "));
    let mut out = String::new();
    let summary = about(group);
    if !summary.is_empty() {
        out.push_str(&format!("{summary}\n\n"));
    }
    out.push_str(&format!("用法：{full} <命令> [选项]\n\n命令：\n"));
    let prefix = format!("{}.", path.join("."));
    let members: Vec<&CommandSpec> = commands::registry()
        .iter()
        .filter(|spec| spec.name.starts_with(&prefix))
        .collect();
    out.push_str(&command_table(&members));
    out.push_str(&format!("\n某个命令的帮助：{full} <命令> -h\n\n"));
    push_examples(&mut out, &examples_for(&path.join(" ")));
    out
}

fn command_help(command: &Command, path: &[String]) -> String {
    let full = format!("clairmap {}", path.join(" "));
    let mut out = String::new();
    let summary = about(command);
    if !summary.is_empty() {
        out.push_str(&format!("{summary}\n\n"));
    }
    let name = path.join(".");
    if let Some(spec) = commands::find(&name)
        && masking(spec) == Masking::Original
    {
        out.push_str("这条命令给原值，不受遮挡设置影响。\n\n");
    }
    out.push_str(&format!("用法：{}\n", usage(command, &full)));
    let arguments: Vec<&Arg> = command.get_arguments().filter(|arg| shown(arg)).collect();
    if !arguments.is_empty() {
        out.push_str("\n参数与选项：\n");
        // 按显示宽度对齐：选项名与占位符含中文、又长又短，固定列宽会让长的挤在说明上。
        let rows: Vec<(String, String)> = arguments
            .into_iter()
            .map(|arg| {
                let description = arg.get_help().map(ToString::to_string).unwrap_or_default();
                (display_arg(arg), description)
            })
            .collect();
        out.push_str(&aligned(&rows));
    }
    out.push_str(
        "\n通用选项：--json、--quiet、--key-dir、--data-dir（说明见 clairmap --help）；-h、--help 显示本命令的完整帮助\n\n",
    );
    if name == "config.set" {
        out.push_str(&masking_help());
    }
    if matches!(name.as_str(), "qa.ask" | "finding.export") {
        out.push_str("拆分确认：用原参数在交互终端发起，看到拆分提示后输入 yes，在同一次调用内重试。\n非交互、--json 和 --quiet 调用直接交付拆分错误。凭据限本次调用，实体命令可直接使用 --current。\n");
        if name == "qa.ask" {
            out.push_str("从管道改为交互时，同时去掉 --stdin，在终端里重新输入问题。\n");
        }
        out.push('\n');
    }
    if name == "search.project-text" {
        out.push_str("单份资料超过 8 个窗口时，可用 clairmap search text <词> --doc <文档> --limit 200 查看命中。\n");
    }
    if matches!(name.as_str(), "search.text" | "search.project-text") {
        out.push_str("search text 每次最多 200 处，不提供游标。更多内容可用 clairmap doc show <文档> --content 按块读（开启遮挡时加 --mask），或换更具体的词。\n\n");
    }
    push_examples(&mut out, &examples_for(&path.join(" ")));
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Masking {
    Reveal,
    Mask,
    Original,
    Unaffected,
}

pub(crate) fn masking(spec: &CommandSpec) -> Masking {
    let has = |name| spec.args.iter().any(|arg| arg.name == name);
    if has("reveal") {
        Masking::Reveal
    } else if has("mask")
        || matches!(
            spec.name,
            "import" | "batch.list" | "batch.show" | "note.add" | "rule.show"
        )
    {
        Masking::Mask
    } else if matches!(
        spec.name.split_once('.').map(|(group, _)| group),
        Some("entity" | "relation" | "graph" | "finding")
    ) || matches!(
        spec.name,
        "doc.locate"
            | "doc.reparse"
            | "extract.run"
            | "note.history"
            | "note.show"
            | "parse.run"
            | "password.add"
            | "pipeline.retry"
            | "pipeline.run"
            | "qa.ask"
            | "qa.cite"
            | "qa.show"
            | "search.filter"
            | "search.project-text"
            | "search.query"
    ) {
        Masking::Original
    } else {
        Masking::Unaffected
    }
}

fn masking_help() -> String {
    let mut out = String::from("受 display.mask_secrets 影响的命令\n");
    for (coverage, label) in [
        (Masking::Reveal, "可遮挡，可用 --reveal 查看原值"),
        (Masking::Mask, "只遮挡"),
        (Masking::Original, "按原值交付资料内容的入口"),
    ] {
        let mut names: Vec<_> = commands::registry()
            .iter()
            .filter(|spec| masking(spec) == coverage)
            .map(CommandSpec::cli_path)
            .collect();
        names.sort_unstable();
        let _ =
            std::fmt::Write::write_fmt(&mut out, format_args!("  {label}：{}\n", names.join("、")));
    }
    out.push_str("  遮挡时，rule show 只给结构化元数据，search text 省略命中片段，导入、批次与随手记结果遮挡复制出的来源；导入列出受影响的人工登记实体时，名称按原值给。\n  其余命令的输出也不受此设置影响。\n\n");
    out
}

/// 终端显示宽度的近似：中日韩字符与全角标点占两列，其余一列。
pub(crate) fn display_width(text: &str) -> usize {
    text.chars()
        .map(|c| if u32::from(c) >= 0x2E80 { 2 } else { 1 })
        .sum()
}

/// 两列对齐的说明表：左列补空格到最宽一行再加两格。
fn aligned(rows: &[(String, String)]) -> String {
    let width = rows
        .iter()
        .map(|(left, _)| display_width(left))
        .max()
        .unwrap_or(0)
        + 2;
    rows.iter()
        .map(|(left, right)| {
            let padding = " ".repeat(width.saturating_sub(display_width(left)));
            format!("  {left}{padding}{right}\n")
        })
        .collect()
}

/// 命令帮助中是否列出该参数：隐藏参数与全局参数（在"通用选项"中统一说明）不列。
fn shown(arg: &Arg) -> bool {
    !arg.is_hide_set() && !arg.is_global_set() && arg.get_id().as_str() != "help"
}

fn usage(command: &Command, full: &str) -> String {
    let mut parts = vec![full.to_string()];
    for arg in command.get_positionals() {
        let name = arg
            .get_value_names()
            .and_then(|names| names.first())
            .map(ToString::to_string)
            .unwrap_or_else(|| arg.get_id().to_string());
        let many = if matches!(arg.get_action(), ArgAction::Append) {
            "..."
        } else {
            ""
        };
        parts.push(if arg.is_required_set() {
            format!("<{name}>{many}")
        } else {
            format!("[{name}]{many}")
        });
    }
    if command
        .get_arguments()
        .any(|arg| !arg.is_positional() && shown(arg))
    {
        parts.push("[选项]".to_string());
    }
    parts.join(" ")
}

fn display_arg(arg: &Arg) -> String {
    let value = arg
        .get_value_names()
        .and_then(|names| names.first())
        .map(|name| format!("<{name}>"))
        .unwrap_or_default();
    if arg.is_positional() {
        let many = if matches!(arg.get_action(), ArgAction::Append) {
            "..."
        } else {
            ""
        };
        return format!("{value}{many}");
    }
    let mut flag = String::new();
    if let Some(short) = arg.get_short() {
        flag.push_str(&format!("-{short}、"));
    }
    if let Some(long) = arg.get_long() {
        flag.push_str(&format!("--{long}"));
    }
    if arg.get_action().takes_values() && !value.is_empty() {
        flag.push_str(&format!(" {value}"));
    }
    flag
}

fn about(command: &Command) -> String {
    command
        .get_about()
        .map(ToString::to_string)
        .unwrap_or_default()
}

/// 示例区：说明在上、命令在下，命令可以直接复制修改。总是放在帮助的最后。
fn push_examples(out: &mut String, examples: &[(&str, &str)]) {
    out.push_str("示例：\n");
    for (note, example) in examples {
        out.push_str(&format!("  # {note}\n  {example}\n"));
    }
}

fn usage_and_examples(root: &Command, path: &[String]) -> String {
    if path.is_empty() {
        return "运行 clairmap -h 查看常用命令，clairmap --help 查看全部命令。\n".to_string();
    }
    let mut current = root;
    for name in path {
        match current.find_subcommand(name) {
            Some(sub) => current = sub,
            None => break,
        }
    }
    if current.has_subcommands() {
        return group_help(current, path);
    }
    let full = format!("clairmap {}", path.join(" "));
    let mut out = format!("用法：{}\n", usage(current, &full));
    let examples = examples_for(&path.join(" "));
    if !examples.is_empty() {
        push_examples(&mut out, &examples);
    }
    out
}

/// 帮助的主题不存在：`parent` 是已经解析到的上一级，`parent_path` 是它的路径，`name` 是找不到的那一段。
fn unknown_topic(parent: &Command, parent_path: &[String], name: &str) -> String {
    let mut out = format!("没有名为 {} 的命令。\n", echoed(name));
    if let Some(candidate) = closest(parent, name) {
        let prefix: String = parent_path.iter().map(|part| format!("{part} ")).collect();
        out.push_str(&format!(
            "是不是要查看：clairmap help {prefix}{candidate}？\n"
        ));
    }
    out.push_str("运行 clairmap --help 查看全部命令。\n");
    out
}

/// 与输入最接近的子命令名（编辑距离不超过 2）。
fn closest(parent: &Command, name: &str) -> Option<String> {
    parent
        .get_subcommands()
        .map(|command| (edit_distance(command.get_name(), name), command.get_name()))
        .filter(|(distance, _)| *distance <= 2)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, candidate)| candidate.to_string())
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut current = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            current.push(
                (previous[j] + cost)
                    .min(previous[j + 1] + 1)
                    .min(current[j] + 1),
            );
        }
        previous = current;
    }
    previous[b.len()]
}
