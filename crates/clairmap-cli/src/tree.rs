//! 由命令注册表生成 clap 子命令树（ARC-007）。
//!
//! 命令、参数、说明全部来自 `clairmap_core::commands`，这里只做形态转换，不定义任何命令或参数。
//! clap 自带的英文帮助、help 子命令与版本标志都已关闭，由 [`crate::help`] 接管。

use clap::builder::{PossibleValue, PossibleValuesParser};
use clap::{Arg, ArgAction, ArgMatches, Command};
use serde_json::{Map, Value};

use clairmap_core::commands::{self, ArgKind, ArgSpec, CommandSpec, Group};

/// 根命令的 ID 与程序名。
const PROGRAM: &str = "clairmap";

/// 由注册表生成完整的命令树。
pub(crate) fn build() -> Command {
    build_from(commands::registry(), commands::groups())
}

/// 由给定的命令定义生成命令树；测试用它检查参数形态的转换。
pub(crate) fn build_from(specs: &[CommandSpec], groups: &[Group]) -> Command {
    let mut root = Command::new(PROGRAM)
        .about("本地加密资料库与风险分析工具")
        .disable_help_flag(true)
        .disable_help_subcommand(true)
        .disable_version_flag(true)
        .arg(
            Arg::new("json")
                .long("json")
                .global(true)
                .action(ArgAction::SetTrue)
                .help("以 JSON 信封输出（schemas/cli.envelope.v1.schema.json）"),
        )
        .arg(
            Arg::new("show_version")
                .short('V')
                .long("version")
                .action(ArgAction::SetTrue)
                .help("显示版本号"),
        );
    for option in commands::GLOBAL_OPTIONS {
        root = root.arg(arg_of(option).global(true));
    }
    for spec in specs {
        let leaf = leaf_command(spec);
        match spec.segments().as_slice() {
            [_] => root = root.subcommand(leaf),
            [group, _] => {
                if root.find_subcommand(group).is_none() {
                    root = root.subcommand(group_command(group, groups));
                }
                root = root.mut_subcommand(*group, |command| command.subcommand(leaf));
            }
            _ => unreachable!("命令名由注册表校验为一段或两段"),
        }
    }
    root
}

/// 命令组（如 `key`）：只有子命令，必须再跟一个动词。
fn group_command(name: &'static str, groups: &[Group]) -> Command {
    let summary = groups
        .iter()
        .find(|group| group.name == name)
        .map_or("", |group| group.summary);
    Command::new(name)
        .about(summary)
        .disable_help_flag(true)
        .subcommand_required(true)
}

fn leaf_command(spec: &CommandSpec) -> Command {
    let name = spec.segments().last().copied().unwrap_or(spec.name);
    let mut command = Command::new(name)
        .about(spec.summary)
        .disable_help_flag(true);
    for arg in spec.args {
        command = command.arg(arg_of(arg));
    }
    command
}

/// 一个参数的命令行形态：名称是参数类型的字段名，长选项为其把 `_` 换成 `-`。
fn arg_of(spec: &ArgSpec) -> Arg {
    let mut arg = Arg::new(spec.name).help(spec.help);
    match spec.kind {
        ArgKind::Flag => {
            arg = arg.long(spec.long()).action(ArgAction::SetTrue);
        }
        ArgKind::Option => {
            arg = arg.long(spec.long()).value_name(spec.value_name);
        }
        ArgKind::Positional => {
            arg = arg.value_name(spec.value_name);
        }
    }
    if spec.kind != ArgKind::Flag {
        arg = if spec.many && spec.kind == ArgKind::Positional {
            // 位置参数吃掉后面的全部值：`clairmap import D:/a D:/b`。
            arg.action(ArgAction::Append).num_args(1..)
        } else if spec.many {
            // 可重复的选项每次出现只取一个值：`clairmap import --exclude "*.tmp" D:/data` 里的路径是位置参数，
            // 不会被吞成第二个 exclude（要多个值就把选项再写一遍）。
            arg.action(ArgAction::Append).num_args(1)
        } else {
            arg.action(ArgAction::Set)
        };
    }
    if spec.integer {
        // 整数选项：clap 直接按无符号 32 位整数解析，不是数字就是用法错误（USAGE）。
        arg = arg.value_parser(clap::value_parser!(u32));
    }
    if let Some(short) = spec.short {
        arg = arg.short(short);
    }
    if spec.required {
        arg = arg.required(true);
    }
    if !spec.choices.is_empty() {
        let choices = spec.choices.iter().map(|&choice| {
            let mut value = PossibleValue::new(choice);
            for &(alias, canonical) in spec.choice_aliases {
                if canonical == choice {
                    value = value.alias(alias);
                }
            }
            value
        });
        arg = arg.value_parser(PossibleValuesParser::new(choices));
    }
    arg
}

/// 解析结果中被选中的命令：规范名（无命令时为空）与该命令自己的匹配结果。
pub(crate) fn selected(matches: &ArgMatches) -> (String, &ArgMatches) {
    let mut names = Vec::new();
    let mut current = matches;
    while let Some((name, sub)) = current.subcommand() {
        names.push(name);
        current = sub;
    }
    (names.join("."), current)
}

/// 把命令行参数转为命令参数类型的 JSON 形态。开关总是给出；其余只给出用户写了的；整数选项给出 JSON 数字。
pub(crate) fn params_of(spec: &CommandSpec, matches: &ArgMatches) -> Value {
    let mut object = Map::new();
    for arg in spec.args {
        match (arg.kind, arg.many) {
            (ArgKind::Flag, _) => {
                object.insert(
                    arg.name.to_string(),
                    Value::Bool(matches.get_flag(arg.name)),
                );
            }
            (_, true) => {
                if let Some(values) = matches.get_many::<String>(arg.name) {
                    object.insert(
                        arg.name.to_string(),
                        Value::Array(values.map(|value| choice_value(arg, value)).collect()),
                    );
                }
            }
            (_, false) if arg.integer => {
                if let Some(value) = matches.get_one::<u32>(arg.name) {
                    object.insert(arg.name.to_string(), Value::from(*value));
                }
            }
            (_, false) => {
                if let Some(value) = matches.get_one::<String>(arg.name) {
                    object.insert(arg.name.to_string(), choice_value(arg, value));
                }
            }
        }
    }
    Value::Object(object)
}

fn choice_value(arg: &ArgSpec, value: &str) -> Value {
    let canonical = arg
        .choice_aliases
        .iter()
        .find_map(|&(alias, canonical)| (alias == value).then_some(canonical))
        .unwrap_or(value);
    Value::String(canonical.to_owned())
}

#[cfg(test)]
mod tests {
    use clairmap_core::commands::{Effect, Handler, Scope};

    use super::*;

    /// 只用于检查参数形态转换的合成定义（不进入注册表）。
    fn synthetic(args: &'static [ArgSpec]) -> CommandSpec {
        CommandSpec {
            name: "sample.run",
            summary: "合成命令",
            params: None,
            output: None,
            effect: Effect::ReadOnly,
            scope: Scope::Global,
            args,
            audit: &[],
            needs_state: false,
            password_input: false,
            sample: None,
            confirm: None,
            human_confirm: None,
            examples: &[],
            next_steps: None,
            advice: None,
            overview: None,
            mcp_name: None,
            handler: Handler::Adapter,
        }
    }

    const ARGS: &[ArgSpec] = &[
        ArgSpec::positional("files", "文件", "要处理的文件")
            .many()
            .required(),
        ArgSpec::option("format", "格式", "输出格式")
            .short('f')
            .choices(&["csv", "json"]),
        ArgSpec::option("max_size", "大小", "大小上限"),
        ArgSpec::flag("recursive", "递归"),
        ArgSpec::option("depth", "层数", "最大深度").integer(),
        ArgSpec::option("exclude", "模式", "排除的模式，可重复").many(),
    ];

    const GROUPS: &[Group] = &[Group {
        name: "sample",
        summary: "合成命令组",
    }];

    fn parse(args: &[&str]) -> Result<(String, Value), clap::Error> {
        let spec = synthetic(ARGS);
        let root = build_from(std::slice::from_ref(&spec), GROUPS);
        let matches = root.try_get_matches_from(args.iter().copied())?;
        let (name, leaf) = selected(&matches);
        Ok((name, params_of(&spec, leaf)))
    }

    #[test]
    fn arc_007_tree_builds_positionals_options_and_flags_from_specs() {
        let (name, params) = parse(&[
            "clairmap",
            "sample",
            "run",
            "a.txt",
            "b.txt",
            "-f",
            "csv",
            "--max-size",
            "10",
            "--recursive",
            "--depth",
            "3",
            "--exclude",
            "*.tmp",
        ])
        .expect("解析成功");
        assert_eq!(name, "sample.run");
        assert_eq!(
            params,
            serde_json::json!({
                "files": ["a.txt", "b.txt"],
                "format": "csv",
                "max_size": "10",
                "recursive": true,
                "depth": 3,
                "exclude": ["*.tmp"]
            })
        );
    }

    #[test]
    fn arc_007_tree_omits_unset_options_and_defaults_flags_to_false() {
        let (_, params) = parse(&["clairmap", "sample", "run", "a.txt"]).expect("解析成功");
        assert_eq!(
            params,
            serde_json::json!({ "files": ["a.txt"], "recursive": false })
        );
    }

    #[test]
    fn arc_007_tree_enforces_required_and_choices() {
        let missing = parse(&["clairmap", "sample", "run"]).expect_err("缺少必填位置参数");
        assert_eq!(
            missing.kind(),
            clap::error::ErrorKind::MissingRequiredArgument
        );
        let bad =
            parse(&["clairmap", "sample", "run", "a", "-f", "xml"]).expect_err("取值不在可选值内");
        assert_eq!(bad.kind(), clap::error::ErrorKind::InvalidValue);
    }

    #[test]
    fn arc_007_tree_groups_require_a_subcommand() {
        let error = parse(&["clairmap", "sample"]).expect_err("命令组必须再跟动词");
        assert_eq!(error.kind(), clap::error::ErrorKind::MissingSubcommand);
    }

    #[test]
    fn arc_007_global_options_are_accepted_before_and_after_the_command() {
        let spec = synthetic(&[]);
        let root = build_from(std::slice::from_ref(&spec), GROUPS);
        for args in [
            ["clairmap", "--key-dir", "K", "sample", "run"],
            ["clairmap", "sample", "run", "--key-dir", "K"],
        ] {
            let matches = root.clone().try_get_matches_from(args).expect("解析成功");
            assert_eq!(
                matches.get_one::<String>("key_dir").map(String::as_str),
                Some("K"),
                "{args:?}"
            );
        }
    }

    /// 用真实的注册表解析：命令的规范名与参数 JSON。
    fn parse_real(args: &[&str]) -> Result<(String, Value), clap::Error> {
        let root = build();
        let matches = root.try_get_matches_from(args.iter().copied())?;
        let (name, leaf) = selected(&matches);
        let spec = commands::find(&name).expect("命令已登记");
        Ok((name.clone(), params_of(spec, leaf)))
    }

    #[test]
    fn arc_007_import_options_may_come_before_or_after_the_paths() {
        // 可重复的选项每次出现只取一个值：路径不会被吞成第二个 exclude。
        let (name, params) =
            parse_real(&["clairmap", "import", "--exclude", "*.tmp", "D:/data"]).expect("解析成功");
        assert_eq!(name, "import");
        assert_eq!(params["exclude"], serde_json::json!(["*.tmp"]));
        assert_eq!(params["paths"], serde_json::json!(["D:/data"]));

        let (_, after) =
            parse_real(&["clairmap", "import", "D:/data", "--exclude", "*.tmp"]).expect("解析成功");
        assert_eq!(after["exclude"], params["exclude"]);
        assert_eq!(after["paths"], params["paths"]);

        // 多个选项、多个路径，写在前、后或夹在中间都一样。
        let (_, mixed) = parse_real(&[
            "clairmap",
            "import",
            "--exclude",
            "*.tmp",
            "--exclude",
            "~$*",
            "D:/a",
            "D:/b",
            "--include",
            "*.docx",
            "--recursive",
            "--source",
            "客户提供",
        ])
        .expect("解析成功");
        assert_eq!(mixed["exclude"], serde_json::json!(["*.tmp", "~$*"]));
        assert_eq!(mixed["include"], serde_json::json!(["*.docx"]));
        assert_eq!(mixed["paths"], serde_json::json!(["D:/a", "D:/b"]));
        assert_eq!(mixed["recursive"], serde_json::json!(true));
        assert_eq!(mixed["source"], serde_json::json!("客户提供"));
        let (_, between) = parse_real(&["clairmap", "import", "D:/a", "--exclude", "x", "D:/b"])
            .expect("解析成功");
        assert_eq!(between["paths"], serde_json::json!(["D:/a", "D:/b"]));
        assert_eq!(between["exclude"], serde_json::json!(["x"]));
        // 没有给路径：缺少必填参数。
        let missing = parse_real(&["clairmap", "import", "--recursive"]).expect_err("缺少路径");
        assert_eq!(
            missing.kind(),
            clap::error::ErrorKind::MissingRequiredArgument
        );
    }

    #[test]
    fn arc_007_repeatable_options_take_one_value_per_occurrence() {
        let (_, params) = parse_real(&[
            "clairmap",
            "project",
            "create",
            "--company-name",
            "甲公司",
            "--short-name",
            "甲",
            "--alias",
            "a",
            "--alias",
            "b",
            "--tag",
            "红队",
            "--tag",
            "演练",
        ])
        .expect("解析成功");
        assert_eq!(params["alias"], serde_json::json!(["a", "b"]));
        assert_eq!(params["tag"], serde_json::json!(["红队", "演练"]));
        // 一次出现里给两个值：第二个不再属于 --alias，没有位置参数可接，是用法错误。
        let error = parse_real(&[
            "clairmap",
            "project",
            "create",
            "--company-name",
            "甲公司",
            "--short-name",
            "甲",
            "--alias",
            "a",
            "b",
        ])
        .expect_err("--alias a b 不再合法");
        assert_eq!(error.kind(), clap::error::ErrorKind::UnknownArgument);
        // --source-for 同样：每个根一个。
        let (_, params) = parse_real(&[
            "clairmap",
            "import",
            "D:/a",
            "D:/b",
            "--source-for",
            "D:/a=甲",
            "--source-for",
            "D:/b=乙",
        ])
        .expect("解析成功");
        assert_eq!(
            params["source_for"],
            serde_json::json!(["D:/a=甲", "D:/b=乙"])
        );
        assert_eq!(params["paths"], serde_json::json!(["D:/a", "D:/b"]));
    }

    #[test]
    fn arc_007_integer_options_become_json_numbers_and_reject_non_numbers() {
        let (_, params) = parse_real(&[
            "clairmap",
            "import",
            "D:/a",
            "--depth",
            "3",
            "--max-files",
            "1000",
            "--max-items",
            "20",
        ])
        .expect("解析成功");
        assert_eq!(params["depth"], serde_json::json!(3));
        assert_eq!(params["max_files"], serde_json::json!(1000));
        assert_eq!(params["max_items"], serde_json::json!(20));
        let (_, unset) = parse_real(&["clairmap", "import", "D:/a"]).expect("解析成功");
        assert!(unset.get("depth").is_none(), "没写的整数选项不输出");
        let (_, paging) = parse_real(&[
            "clairmap", "batch", "show", "@last", "--limit", "10", "--offset", "20",
        ])
        .expect("解析成功");
        assert_eq!(paging["limit"], serde_json::json!(10));
        assert_eq!(paging["offset"], serde_json::json!(20));
        for bad in [
            "--depth=三",
            "--depth=-1",
            "--depth=1.5",
            "--depth=",
            "--depth=99999999999",
        ] {
            let error = parse_real(&["clairmap", "import", "D:/a", bad]).expect_err(bad);
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::ValueValidation,
                "{bad}"
            );
        }
    }

    #[test]
    fn arc_007_quiet_is_a_global_switch_accepted_anywhere() {
        let root = build();
        for args in [
            vec!["clairmap", "--quiet", "import", "D:/a"],
            vec!["clairmap", "import", "D:/a", "--quiet"],
        ] {
            let matches = root.clone().try_get_matches_from(&args).expect("解析成功");
            assert!(matches.get_flag("quiet"), "{args:?}");
        }
        let matches = root
            .clone()
            .try_get_matches_from(["clairmap", "import", "D:/a"])
            .expect("解析成功");
        assert!(!matches.get_flag("quiet"));
    }
}
