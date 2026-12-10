//! 系统类命令的定义：`init`、`client info`、`doctor`、`key path`、`version`、`help`
//! （PLT-005、PLT-006、PLT-009、PLT-011、PLT-007、PLT-018）。
//!
//! 新增命令时在 [`specs`] 里加一条定义；参数类型与输出类型须先在 `clairmap-contracts` 登记。
//! 写命令必须声明审计动作与一致性测试用的示例参数（`CommandSpec::audit`、`CommandSpec::sample`）；
//! 需要全局状态的命令声明 `needs_state`，首次运行时自动初始化（PLT-005）。

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::cli::{ErrorCode, ErrorInfo, VersionInfo};
use clairmap_contracts::system::{
    ClientInfo, ClientInfoParams, DoctorParams, DoctorReport, HelpParams, HelpText, InitParams,
    InitReport, KeyPathInfo, KeyPathParams, VersionParams,
};
use serde_json::{Map, Value};

use super::{ArgSpec, CommandSpec, Effect, Example, Group, Reply};
use crate::Engine;

/// 命令组。
pub(super) const GROUPS: &[Group] = &[
    Group {
        name: "client",
        summary: "客户端身份：本机的客户端 ID 与设备公钥",
    },
    Group {
        name: "key",
        summary: "主密钥：查看位置、导出备份与导入",
    },
];

/// 没有参数的命令的示例参数。
pub(super) fn no_params(_engine: &Engine, _scratch: &std::path::Path) -> Value {
    Value::Object(Map::new())
}

const HELP_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("topic", "命令", "要查看帮助的命令，如 key path").many(),
    ArgSpec::flag("all", "显示完整帮助（全部命令与通用选项）"),
];

/// 全部命令，顺序即完整帮助中的顺序。
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "init",
            "初始化：生成主密钥与客户端身份，建立全局库与默认项目（可重复运行）",
            |engine, _: InitParams| {
                let report: InitReport = engine.init()?;
                Ok(Reply::ok(report))
            },
        )
        .examples(&[
            Example {
                note: "初始化（首次运行任何需要数据的命令时也会自动完成，全程无需输入）",
                command: "clairmap init",
            },
            Example {
                note: "以 JSON 输出各步骤的结果；密钥文件位置的提示写在 stderr，不影响 stdout 的 JSON",
                command: "clairmap init --json",
            },
            Example {
                note: "把密钥放在 U 盘上的目录里初始化（FAT32、exFAT 格式的 U 盘不能限制访问：照常初始化，并提醒风险与消除办法）",
                command: r"clairmap init --key-dir E:\clairmap-keys",
            },
        ])
        .effect(Effect::Write)
        .audit(&[AuditAction::Init, AuditAction::ProjectCreate])
        .needs_state()
        .sample(no_params)
        .overview(1),
        CommandSpec::engine(
            "client.info",
            "显示本机的客户端 ID 与设备公钥指纹",
            |engine, _: ClientInfoParams| {
                let info: ClientInfo = engine.client_info()?;
                Ok(Reply::ok(info))
            },
        )
        .examples(&[
            Example {
                note: "查看本机的客户端 ID 与公钥指纹",
                command: "clairmap client info",
            },
            Example {
                note: "以 JSON 输出，便于脚本与 agent 读取",
                command: "clairmap client info --json",
            },
        ])
        .effect(Effect::ReadOnly)
        .needs_state(),
        CommandSpec::engine(
            "doctor",
            "环境自检：密钥目录、数据目录与进程加固",
            |engine, _: DoctorParams| {
                let report = engine.doctor()?;
                Ok(doctor_reply(report))
            },
        )
        .examples(&[
            Example {
                note: "检查密钥目录、数据目录与进程加固等环境状态",
                command: "clairmap doctor",
            },
            Example {
                note: "以 JSON 输出，便于脚本与 agent 读取；有错误级发现时退出码非零",
                command: "clairmap doctor --json",
            },
            Example {
                note: "检查放在 U 盘上的密钥目录",
                command: r"clairmap doctor --key-dir E:\clairmap-keys",
            },
        ])
        .effect(Effect::ReadOnly)
        .overview(6),
        CommandSpec::engine(
            "key.path",
            "显示密钥目录与主密钥文件的位置（不读取密钥内容）",
            |engine, _: KeyPathParams| {
                let info: KeyPathInfo = engine.key_path_info()?;
                Ok(Reply::ok(info))
            },
        )
        .examples(&[
            Example {
                note: "查看密钥目录与主密钥文件的位置",
                command: "clairmap key path",
            },
            Example {
                note: "以 JSON 输出",
                command: "clairmap key path --json",
            },
            Example {
                note: "查看指定密钥目录下主密钥文件的位置",
                command: r"clairmap key path --key-dir E:\clairmap-keys",
            },
        ])
        .effect(Effect::ReadOnly),
        CommandSpec::engine(
            "version",
            "显示产品版本与各契约的主版本",
            |engine, _: VersionParams| {
                let info: VersionInfo = engine.version_info();
                Ok(Reply::ok(info))
            },
        )
        .examples(&[
            Example {
                note: "查看产品版本与各契约的主版本",
                command: "clairmap version",
            },
            Example {
                note: "以 JSON 输出，便于脚本与 agent 读取",
                command: "clairmap version --json",
            },
        ])
        .effect(Effect::ReadOnly),
        CommandSpec::adapter::<HelpParams, HelpText>("help", "查看帮助：不带参数时列出常用命令")
            .args(HELP_ARGS)
            .examples(&[
                Example {
                    note: "查看常用命令",
                    command: "clairmap help",
                },
                Example {
                    note: "列出全部命令",
                    command: "clairmap help --all",
                },
                Example {
                    note: "查看某个命令的帮助",
                    command: "clairmap help key path",
                },
            ])
            .effect(Effect::ReadOnly)
            .overview(7),
    ]
}

/// `doctor` 有错误级发现时，信封 `ok` 为 false、错误码 `CHECK_FAILED`，`data` 仍是完整报告。
pub(crate) fn doctor_reply(report: DoctorReport) -> Reply<DoctorReport> {
    let errors = report.summary.errors;
    if errors == 0 {
        return Reply::ok(report);
    }
    let error = ErrorInfo {
        advice: None,
        code: ErrorCode::CheckFailed,
        message: format!("自检发现 {errors} 个错误级问题"),
        hint: Some("按各项的修复建议处理后重新运行 clairmap doctor".to_string()),
    };
    Reply::failed(report, error)
}
