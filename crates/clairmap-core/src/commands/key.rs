//! 主密钥的导出与导入命令：`key export`、`key import`（SEC-014；ADR-0033 第 5 节，决策 D39）。
//!
//! 实现与规则在 `runtime/key_transfer.rs`；这里只有命令定义。
//!
//! - `key export` 需要全局状态（首次运行时自动初始化），写一个新文件并记 `key_export`；导出文件就是明文主密钥，
//!   完成后给一次性提示：妥善保管。
//! - `key import` 不自动初始化，但会写入（密钥目录里的 `master.key` 与待补记标记）：PLT-005 的命令分类里单独一类。
//!   结果的 `audit` 说明审计是已记（`recorded`）还是留了待补记标记（`deferred`）。密钥目录在不能限制访问的位置上时
//!   照常安装，结果的 `warnings` 与一次性提示各给一次提醒。

use std::fs;
use std::path::Path;

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::system::{
    KeyExportParams, KeyExportResult, KeyImportParams, KeyImportResult,
};
use serde_json::{Value, json};

use super::{ArgSpec, CommandError, CommandSpec, Effect, Example, Reply};
use crate::Engine;
use crate::infra::crypto::keystore::{MASTER_KEY_FILE, create_master_key};

const EXPORT_ARGS: &[ArgSpec] = &[ArgSpec::positional(
    "file",
    "文件",
    "导出到的新文件：不覆盖已有文件，不得在数据目录或密钥目录里",
)
.required()];

const IMPORT_ARGS: &[ArgSpec] = &[ArgSpec::positional(
    "file",
    "文件",
    "要导入的主密钥文件：clairmap key export 导出的文件，或备份的 master.key",
)
.required()];

/// 主密钥命令的定义，顺序即完整帮助中的顺序（紧跟在 `key path` 之后）。
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "key.export",
            "把主密钥导出到一个新文件，用于备份与换机（文件即明文主密钥，务必妥善保管）",
            |engine, params: KeyExportParams| export(engine, &params).map(Reply::ok),
        )
        .args(EXPORT_ARGS)
        .examples(&[
            Example {
                note: "把主密钥备份到 U 盘（文件已存在时拒绝，不会覆盖）",
                command: r"clairmap key export E:\clairmap-backup\master-key.backup",
            },
            Example {
                note: "以 JSON 输出导出结果（只有路径、主密钥 ID 与警告，不含密钥内容）",
                command: "clairmap key export master-key.backup --json",
            },
        ])
        .effect(Effect::Write)
        .audit(&[AuditAction::KeyExport])
        .needs_state()
        .sample(sample_export),
        CommandSpec::engine(
            "key.import",
            "导入备份的主密钥（换机时先导入再拷入数据；不覆盖已有的主密钥，不自动初始化）",
            |engine, params: KeyImportParams| import(engine, &params).map(Reply::ok),
        )
        .args(IMPORT_ARGS)
        .examples(&[
            Example {
                note: "在新机器上导入备份的主密钥，然后把数据目录拷过来",
                command: r"clairmap key import E:\clairmap-backup\master-key.backup",
            },
            Example {
                note: "导入到 U 盘上的密钥目录（FAT32、exFAT 格式的 U 盘不能限制访问：照常导入，并提醒风险与消除办法）",
                command: r"clairmap key import E:\clairmap-backup\master-key.backup --key-dir F:\clairmap-keys",
            },
        ])
        .effect(Effect::Write)
        .audit(&[AuditAction::KeyImport])
        .sample(sample_import)
        .next_steps(import_next_steps),
    ]
}

fn export(engine: &Engine, params: &KeyExportParams) -> Result<KeyExportResult, CommandError> {
    let runtime = engine.runtime()?;
    let exported = crate::runtime::export_master_key(&runtime, &params.file)?;
    engine.push_notices(vec![exported.notice]);
    Ok(exported.result)
}

/// 导入；密钥目录在不能限制访问的位置上时，结果里的提醒同时写成一次性提示（CLI 写 stderr，ADR-0033 的补充，2026-12-02）。
fn import(engine: &Engine, params: &KeyImportParams) -> Result<KeyImportResult, CommandError> {
    let locations = engine.locations()?;
    let result = crate::runtime::import_master_key(&locations, engine.via, &params.file)?;
    engine.push_notices(
        result
            .warnings
            .iter()
            .map(crate::runtime::unrestricted::notice)
            .collect(),
    );
    Ok(result)
}

/// 导入之后建议运行 `doctor` 检查环境（ADR-0033 第 5 节第 6 条）。
fn import_next_steps(_data: &Value) -> Vec<String> {
    vec!["clairmap doctor  # 检查导入后的密钥目录与数据目录".to_string()]
}

// ---------------------------------------------------------------------------------------------
// 一致性测试用的示例参数
// ---------------------------------------------------------------------------------------------

fn sample_export(_engine: &Engine, scratch: &Path) -> Value {
    json!({ "file": scratch.join("master-key.backup").display().to_string() })
}

/// 只供一致性测试：密钥目录里还没有 `master.key` 时，在示例目录里新建一把主密钥作为“备份”。
///
/// 已有 `master.key` 时，只有 `clairmap-core` 自己的测试构建才把它**移到**示例目录（导入时原样装回，数据核对与审计都走真实路径，
/// 见 [`take_installed_key`]）；其他构建里绝不动真实的密钥目录。示例参数（`CommandSpec::sample`）本身只在测试构建里有
/// （`cfg(test)` 或适配层开发依赖里的 `test-support` 特性），生产代码调不到它；适配层的测试经注册表调用它时同样不移动主密钥，
/// 多一道保险。生成失败时返回一个不存在的路径，命令以 `NOT_FOUND` 失败。
fn sample_import(engine: &Engine, scratch: &Path) -> Value {
    let backup = scratch.join("master-key.backup");
    if let Ok(locations) = engine.locations() {
        let installed = locations.master_key_path();
        if installed.is_file() {
            take_installed_key(&installed, &backup);
        } else {
            let source = scratch.join("source-keys");
            if create_master_key(&source).is_ok() {
                let _ = fs::copy(source.join(MASTER_KEY_FILE), &backup);
            }
        }
    }
    json!({ "file": backup.display().to_string() })
}

/// `clairmap-core` 的测试构建：把已安装的主密钥移到示例目录，一致性测试随后把它导入回去。
#[cfg(test)]
fn take_installed_key(installed: &Path, backup: &Path) {
    let _ = fs::rename(installed, backup);
}

/// 其他构建（含带 `test-support` 特性的适配层测试）：什么也不做，绝不移动真实的主密钥（示例命令随后因为“已有另一把”
/// 或文件不存在而失败，不改变任何东西）。
#[cfg(not(test))]
fn take_installed_key(_installed: &Path, _backup: &Path) {}
