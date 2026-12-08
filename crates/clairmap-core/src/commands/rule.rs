//! 规则命令：`rule list/show/test/check/import/enable/disable`（ADR-0039 D96、D99）。
//!
//! - 只读命令：`rule list`、`rule show`、`rule test`（文本、文档 IR 或样例）、`rule check`（检查一个规则包文件）；
//! - 写命令：`rule import`、`rule enable`、`rule disable`，在同一个事务里写包 / 启停并记 `rule_change` 审计；
//! - 错误信息只带规则 ID、计数与枚举，**不带规则包原文、样例文本与匹配到的值**（LOG-004、SEC-006）；
//!   `rule check` 的文本与 `rule test --text` 的文本只在内存里；
//! - 遮挡模式（SEC-012）：`rule test` 输出里秘密类型的原文与规范值整值遮挡。

use std::path::Path;

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::cli::{ErrorCode, ErrorInfo};
use clairmap_contracts::rule_cmd::{
    RuleCheckParams, RuleCheckReport, RuleDetail, RuleImportParams, RuleImportResult, RuleList,
    RuleListParams, RuleShowParams, RuleTestParams, RuleTestResult, RuleToggleParams,
    RuleToggleResult,
};
use serde_json::{Value, json};

use super::extract::{mask_secrets, store_failure};
use super::ingest::read_session;
use super::parse::resolve_document;
use super::{
    ArgSpec, CommandError, CommandSpec, Effect, Example, Group, PROJECT_ARG, Reply, Scope,
};
use crate::Engine;
use crate::modules::extract::{self, RuleAdminError};

/// 命令组。
pub(super) const GROUPS: &[Group] = &[Group {
    name: "rule",
    summary: "规则：列出与查看规则包、试规则、检查与导入规则包、启用或停用",
}];

/// 规则包文件的大小上限（与 `LoadLimits::USER` 的文件上限一致，D96 第 4 点）。
const RULE_PACK_MAX_BYTES: u64 = 4 << 20;
/// `rule test --text` 的文本上限（D99 第 1 点）。
const RULE_TEST_TEXT_MAX_BYTES: usize = 64 << 10;

const RULE_LIST_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::option("pack", "包", "只列这一个规则包（完整包 ID）"),
    ArgSpec::flag("rules", "也逐条列出规则"),
];

const RULE_SHOW_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("target", "包或规则", "包 ID 或 <包 ID>/<规则 ID>").required(),
    PROJECT_ARG,
];

const RULE_TEST_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("target", "包或规则", "包 ID 或 <包 ID>/<规则 ID>").required(),
    PROJECT_ARG,
    ArgSpec::option(
        "text",
        "文本",
        "用这段文本试规则（至多 64 KiB；与 --doc 互斥）",
    ),
    ArgSpec::option(
        "doc",
        "文档",
        "用这份文档当前生效的解析结果试规则（文档 ID 或前缀；与 --text 互斥）",
    ),
];

const RULE_CHECK_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("path", "文件", "规则包文件（TOML，至多 4 MiB）").required(),
    PROJECT_ARG,
];

const RULE_IMPORT_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("path", "文件", "规则包文件（TOML，至多 4 MiB）").required(),
    PROJECT_ARG,
];

const RULE_TOGGLE_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("target", "包或规则", "包 ID 或 <包 ID>/<规则 ID>").required(),
    PROJECT_ARG,
];

/// 规则命令的定义，顺序即完整帮助中的顺序。
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "rule.list",
            "列出规则包（内置与导入）与它们的启停、签名状态；--rules 逐条列出规则",
            |engine, params: RuleListParams| rule_list(engine, &params).map(Reply::ok),
        )
        .args(RULE_LIST_ARGS)
        .examples(&[
            Example {
                note: "列出全部规则包",
                command: "clairmap rule list",
            },
            Example {
                note: "连规则一起列出",
                command: "clairmap rule list --rules",
            },
            Example {
                note: "只看一个包，以 JSON 输出",
                command: "clairmap rule list --pack clairmap.network --json",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state()
        .next_steps(first_pack_step),
        CommandSpec::engine(
            "rule.show",
            "查看一个规则包（-- 包 ID）或其中一条规则的完整定义（<包 ID>/<规则 ID>）",
            |engine, params: RuleShowParams| rule_show(engine, &params).map(Reply::ok),
        )
        .args(RULE_SHOW_ARGS)
        .examples(&[
            Example {
                note: "查看一个规则包",
                command: "clairmap rule show clairmap.network",
            },
            Example {
                note: "查看一条规则的完整定义（以 JSON 输出）",
                command: "clairmap rule show clairmap.network/ipv4 --json",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state()
        .sample(|_, _| json!({ "target": "clairmap.network" })),
        CommandSpec::engine(
            "rule.test",
            "试规则：对一段文本、一份文档的解析结果或该包自带的样例跑规则，列出命中",
            |engine, params: RuleTestParams| rule_test(engine, &params).map(Reply::ok),
        )
        .args(RULE_TEST_ARGS)
        .examples(&[
            Example {
                note: "不给文本与文档时跑该包的样例",
                command: "clairmap rule test clairmap.network",
            },
            Example {
                note: "对一段文本试一条规则",
                command: r#"clairmap rule test clairmap.network/ipv4 --text "地址 192.0.2.1""#,
            },
            Example {
                note: "用一份文档当前的解析结果试规则",
                command: "clairmap rule test clairmap.network --doc doc_0192f3c1",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state()
        .sample(|_, _| json!({ "target": "clairmap.network" })),
        CommandSpec::engine(
            "rule.check",
            "检查一个规则包文件：加载、编译、样例与词表告警（只读，不导入）",
            |engine, params: RuleCheckParams| rule_check(engine, &params),
        )
        .args(RULE_CHECK_ARGS)
        .examples(&[
            Example {
                note: "检查一个规则包文件",
                command: "clairmap rule check rules.toml",
            },
            Example {
                note: "以 JSON 输出检查报告",
                command: "clairmap rule check rules.toml --json",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state()
        .sample(sample_check),
        CommandSpec::engine(
            "rule.import",
            "导入一个规则包（同 ID 覆盖；样例失败的包照常导入但停用）；记 rule_change 审计",
            |engine, params: RuleImportParams| rule_import(engine, &params).map(Reply::ok),
        )
        .args(RULE_IMPORT_ARGS)
        .examples(&[
            Example {
                note: "导入一个规则包",
                command: "clairmap rule import rules.toml",
            },
            Example {
                note: "导入并以 JSON 输出结果",
                command: "clairmap rule import rules.toml --json",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::RuleChange])
        .needs_state()
        .sample(sample_import)
        .next_steps(first_pack_step),
        CommandSpec::engine(
            "rule.enable",
            "启用一个包或一条规则（导入包改它的启用状态，其余写启停覆盖）；记 rule_change 审计",
            |engine, params: RuleToggleParams| rule_toggle(engine, &params, true).map(Reply::ok),
        )
        .args(RULE_TOGGLE_ARGS)
        .examples(&[
            Example {
                note: "启用一个内置包",
                command: "clairmap rule enable clairmap.network",
            },
            Example {
                note: "启用一条规则",
                command: "clairmap rule enable clairmap.preview/upcoming-rule",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::RuleChange])
        .needs_state()
        .sample(|_, _| json!({ "target": "clairmap.network" })),
        CommandSpec::engine(
            "rule.disable",
            "停用一个包或一条规则（内置包也可以停用）；记 rule_change 审计",
            |engine, params: RuleToggleParams| rule_toggle(engine, &params, false).map(Reply::ok),
        )
        .args(RULE_TOGGLE_ARGS)
        .examples(&[
            Example {
                note: "停用一个内置包",
                command: "clairmap rule disable clairmap.network",
            },
            Example {
                note: "只停用一条规则",
                command: "clairmap rule disable clairmap.network/ipv4",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::RuleChange])
        .needs_state()
        .sample(|_, _| json!({ "target": "clairmap.network" })),
    ]
}

fn rule_list(engine: &Engine, params: &RuleListParams) -> Result<RuleList, CommandError> {
    let (runtime, _session) = read_session(engine, params.project.as_deref())?;
    let nested = runtime
        .global
        .read(|global| Ok(extract::rule_list(global, params)));
    match nested {
        Ok(Ok(list)) => Ok(list),
        Ok(Err(error)) => Err(admin_failure(error)),
        Err(error) => Err(store_failure(error)),
    }
}

fn rule_show(engine: &Engine, params: &RuleShowParams) -> Result<RuleDetail, CommandError> {
    let (runtime, _session) = read_session(engine, params.project.as_deref())?;
    let nested = runtime
        .global
        .read(|global| Ok(extract::rule_show(global, &params.target)));
    match nested {
        Ok(Ok(detail)) => Ok(detail),
        Ok(Err(error)) => Err(admin_failure(error)),
        Err(error) => Err(store_failure(error)),
    }
}

fn rule_test(engine: &Engine, params: &RuleTestParams) -> Result<RuleTestResult, CommandError> {
    if params.text.is_some() && params.doc.is_some() {
        return Err(CommandError::usage(
            "--text 与 --doc 至多给一个：它们选的是不同的输入",
        ));
    }
    if let Some(text) = &params.text
        && text.len() > RULE_TEST_TEXT_MAX_BYTES
    {
        return Err(CommandError::usage("--text 至多 64 KiB"));
    }
    let (runtime, session) = read_session(engine, params.project.as_deref())?;
    let masked = mask_secrets(engine, &runtime, &session)?;
    match (&params.text, &params.doc) {
        (Some(text), None) => {
            let nested = runtime.global.read(|global| {
                Ok(extract::rule_test_text(
                    global,
                    &params.target,
                    text,
                    masked,
                ))
            });
            match nested {
                Ok(Ok(result)) => Ok(result),
                Ok(Err(error)) => Err(admin_failure(error)),
                Err(error) => Err(store_failure(error)),
            }
        }
        (None, Some(document)) => {
            let document = resolve_document(&session, document)?;
            let nested = session.db.read(|project| {
                Ok(runtime.global.read(|global| {
                    Ok(extract::rule_test_document(
                        global,
                        project,
                        &document,
                        &params.target,
                        masked,
                    ))
                }))
            });
            match nested {
                Ok(Ok(Ok(result))) => Ok(result),
                Ok(Ok(Err(error))) => Err(admin_failure(error)),
                Ok(Err(error)) | Err(error) => Err(store_failure(error)),
            }
        }
        (None, None) => {
            let nested = runtime
                .global
                .read(|global| Ok(extract::rule_test_samples(global, &params.target, masked)));
            match nested {
                Ok(Ok(result)) => Ok(result),
                Ok(Err(error)) => Err(admin_failure(error)),
                Err(error) => Err(store_failure(error)),
            }
        }
        (Some(_), Some(_)) => unreachable!("上面已经拒绝"),
    }
}

fn rule_check(
    engine: &Engine,
    params: &RuleCheckParams,
) -> Result<Reply<RuleCheckReport>, CommandError> {
    // 只读命令也要取会话（needs_state：首次运行自动初始化）；检查本身不读库。
    let (runtime, _session) = read_session(engine, params.project.as_deref())?;
    let text = read_pack_file(&params.path)?;
    let sandbox = super::parse::sandbox_env(engine, &runtime);
    let report = extract::check_pack(&text, sandbox.as_ref());
    if report.ok {
        return Ok(Reply::ok(report));
    }
    let errors = report.errors.len();
    Ok(Reply::failed(
        report,
        ErrorInfo {
            code: ErrorCode::CheckFailed,
            message: format!("规则包检查发现 {errors} 个错误"),
            hint: Some(
                "按报告里的问题代码与位置修正规则包；位置只有规则 ID、字段与行号".to_string(),
            ),
        },
    ))
}

fn rule_import(
    engine: &Engine,
    params: &RuleImportParams,
) -> Result<RuleImportResult, CommandError> {
    let text = read_pack_file(&params.path)?;
    let (runtime, _session) = read_session(engine, params.project.as_deref())?;
    let sandbox = super::parse::sandbox_env(engine, &runtime);
    extract::import_pack(&runtime.global, runtime.via, &text, sandbox.as_ref())
        .map_err(admin_failure)
}

fn rule_toggle(
    engine: &Engine,
    params: &RuleToggleParams,
    enabled: bool,
) -> Result<RuleToggleResult, CommandError> {
    let (runtime, _session) = read_session(engine, params.project.as_deref())?;
    let sandbox = super::parse::sandbox_env(engine, &runtime);
    extract::rule_toggle(
        &runtime.global,
        runtime.via,
        &params.target,
        enabled,
        sandbox.as_ref(),
    )
    .map_err(admin_failure)
}

/// 读一个规则包文件：至多 4 MiB，必须是 UTF-8。错误只说明是哪一类，不含文件内容。
fn read_pack_file(path: &str) -> Result<String, CommandError> {
    let path = Path::new(path);
    if let Ok(metadata) = std::fs::metadata(path)
        && metadata.len() > RULE_PACK_MAX_BYTES
    {
        return Err(CommandError::usage("规则包文件超过 4 MiB 的上限"));
    }
    let bytes = std::fs::read(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => CommandError::new(ErrorCode::NotFound, "找不到规则包文件"),
        std::io::ErrorKind::PermissionDenied => {
            CommandError::new(ErrorCode::Usage, "没有权限读取规则包文件")
        }
        _ => CommandError::new(ErrorCode::Internal, "读取规则包文件失败")
            .with_hint("确认文件存在、可读，且不是目录"),
    })?;
    if bytes.len() as u64 > RULE_PACK_MAX_BYTES {
        return Err(CommandError::usage("规则包文件超过 4 MiB 的上限"));
    }
    String::from_utf8(bytes).map_err(|_| CommandError::usage("规则包文件不是 UTF-8 文本"))
}

/// 规则管理错误 → 命令错误。只有固定的中文说明，不回显目标、包原文或样例文本。
pub(super) fn admin_failure(error: RuleAdminError) -> CommandError {
    match error {
        RuleAdminError::NotFound => CommandError::new(ErrorCode::NotFound, "规则包或规则不存在")
            .with_hint("运行 clairmap rule list 查看本机已有的规则包与规则"),
        RuleAdminError::InvalidTarget => CommandError::usage(
            "目标要写作 <包 ID> 或 <包 ID>/<规则 ID>，不能为空，也不能有多个斜杠",
        ),
        RuleAdminError::InvalidPack => {
            CommandError::new(ErrorCode::CheckFailed, "规则包在当前引擎下加载失败")
                .with_hint("运行 clairmap rule check <文件> 查看问题代码、规则 ID、字段与行号")
        }
        RuleAdminError::ReservedNamespace => CommandError::new(
            ErrorCode::Denied,
            "包 ID 的 clairmap. 前缀是官方保留的：没有有效的官方签名，拒绝导入",
        )
        .with_hint("改用其他反向域名形式的包 ID（如 example.自定义），或取得官方的签名"),
        RuleAdminError::SamplesFailed => {
            CommandError::new(ErrorCode::CheckFailed, "规则包的样例没有全部通过，不能启用")
                .with_hint("运行 clairmap rule check <文件> 查看哪些样例失败，修正后重新导入")
        }
        RuleAdminError::TooManyPacks => {
            CommandError::usage("导入的规则包已达上限（64 个）：先删掉不再使用的包，再导入")
        }
        RuleAdminError::YaraCompileFailed => CommandError::new(
            ErrorCode::CheckFailed,
            "规则包的 YARA 规则编译失败，不能启用",
        )
        .with_hint("运行 clairmap rule check <文件> 查看哪条规则的第几行有错，修正后重新导入"),
        RuleAdminError::NoIr => CommandError::new(
            ErrorCode::Conflict,
            "这份文档没有生效的解析结果，没有可试规则的 IR",
        )
        .with_hint("运行 clairmap parse run 解析后再试，或用 --text 对一段文本试规则"),
        RuleAdminError::Store(error) => store_failure(error),
    }
}

/// `rule list` / `rule import` 的下一步建议：列出第一行包的 ID（来自规则包本身，是不可信文本，
/// 经 [`id_text`] 只接受标识字符，否则整条丢掉）。
fn first_pack_step(data: &Value) -> Vec<String> {
    if let Some(id) = data
        .pointer("/packs/0/id")
        .or_else(|| data.pointer("/pack/id"))
        .and_then(|value| value.as_str())
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 64
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        })
    {
        return vec![format!("clairmap rule show {id}  # 查看这个包")];
    }
    vec!["clairmap rule list --rules  # 查看规则包与规则".to_string()]
}

/// 一致性测试用的示例规则包：一条正则规则，正负样例都给齐。
const SAMPLE_PACK: &str = r#"
format_version = 1
id = "example.command-sample"
name = "示例规则包"
version = "1.0.0"

[[rules]]
id = "ipv4"
name = "IPv4 地址"
category = "network"
severity = "info"
produces = "ip"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)(?:[0-9]{1,3}[.]){3}[0-9]{1,3}(?-u:\\b)"
[[rules.examples.positive]]
text = "地址 192.0.2.1"
expect = "192.0.2.1"
[[rules.examples.negative]]
text = "没有地址"
"#;

/// 在临时目录里写一份示例规则包，返回路径。
fn sample_pack_file(scratch: &Path) -> String {
    let path = scratch.join("example.command-sample.rules.toml");
    let _ = std::fs::write(&path, SAMPLE_PACK);
    path.display().to_string()
}

fn sample_check(_engine: &Engine, scratch: &Path) -> Value {
    json!({ "path": sample_pack_file(scratch) })
}

fn sample_import(_engine: &Engine, scratch: &Path) -> Value {
    json!({ "path": sample_pack_file(scratch) })
}
