//! 主密钥的导出与导入：运行时这一层（SEC-014；ADR-0033 第 5 节，决策 D39）。
//!
//! # `key export`
//!
//! - 只写文件：目标必须是还不存在的新文件（已存在是 `CONFLICT`，没有覆盖开关），不得位于数据目录或密钥目录里（`USAGE`）。
//! - 先审计后出效果（做法同 `config set`）：在目标目录写私有的临时文件 → 提交 `key_export` 事件（全局链，`target` 是主密钥的
//!   `key_id`，`detail = {protection}`）→ 发布为目标文件；发布或读回校验失败时补记一条失败事件。
//! - 目标卷不支持访问控制（FAT32、exFAT 的 U 盘）或位于云同步目录时照常导出，结果里给出警告。
//!
//! # `key import`
//!
//! - 不触发自动初始化，绝不覆盖已有的主密钥：已有同一把是“已是这把主密钥”（什么也不改），已有另一把是 `CONFLICT`。
//! - 数据目录里已有数据时，安装之前先确认这把密钥解得开它（`client.json`，没有就看全局库，再没有就看 `project.key`）；
//!   解不开就拒绝，什么也不写。
//! - 审计（用户 2026-12-01 决定：延后补记，不设红线 5 的例外）：安装时先写待补记标记 `key-import.pending`（含执行导入的入口）、
//!   后发布 `master.key`。先以只读方式判断数据目录里的全局库能否立即记：库存在、用这把主密钥打得开、没有待执行的迁移时，
//!   才打开写连接随即记 `key_import`（`deferred: false`）并删除标记，结果的 `audit` 为 `recorded`；
//!   有待迁移项、库比程序新、是空文件、打不开或还没有全局库时一律不打开写连接，标记留着（`audit = deferred`），
//!   由此后第一个非只读命令按正常路径迁移并补记（`deferred: true`）。所以 `key import` 除了立即记的那一条事件，
//!   不改数据目录里的任何东西：不新建全局库，也不迁移它（PLT-005 第三类“只写密钥目录”的原义）。
//!
//! # 补记的挂点（[`WriteCommandScope`]）
//!
//! 命令层对每个非只读命令（命令定义里的副作用不是 `ReadOnly`）开一个作用域；作用域里第一次拿到全局状态时
//! （`Engine::runtime`、`Engine::init`），先补记标记，再执行命令自身的效果。只读命令不补记。补记之前在同一个写事务里查重：
//! 全局链里已有同一 `key_id`、同一 `imported_at` 的 `key_import` 就只删标记（删除失败后的重试不产生重复事件）。
//! 标记的 `key_id` 与当前主密钥不符、或标记读不出，不补记也不删除，由 `doctor` 报警告。
//! 补记的事件以标记里的入口作事件的入口（LOG-001：经 MCP 或 GUI 做的导入，`log query --via` 照样查得到），补记它的命令的入口
//! 放进 `detail.recorded_via`；较早的标记没有入口时取补记它的命令的入口。

use std::cell::Cell;
use std::convert::Infallible;
use std::fs;
use std::path::{Path, PathBuf};

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::keystore::{KeyImportPending, Protection};
use clairmap_contracts::system::{
    FileInfo, KeyExportResult, KeyExportWarning, KeyImportAudit, KeyImportResult, KeyImportStatus,
    LocationWarning,
};
use clairmap_platform::location::{Overlap, overlap};
use serde_json::Value;

use super::key_dir::KeyDirScope;
use super::{GLOBAL_DB_FILE, Runtime, data_present, exists, open_global_db, unrestricted};
use crate::commands::CommandError;
use crate::infra::crypto::keystore::{
    CLIENT_RECORD_FILE, ClientIdentity, KEY_IMPORT_PENDING_FILE, KeyError, MasterKey,
    PROJECT_KEY_FILE, install_master_key, load_client, open_project_keys, read_import_marker,
    read_master_key_file, remove_import_marker, stage_export,
};
use crate::infra::db::{
    Db, DbError, DbKind, OpSpec, ReadOnlyDb, SqlError, WriteError, now_unix_ms, rfc3339_utc_ms,
};
use crate::modules::audit::{details, events_of};
use crate::modules::project;
use crate::paths::Locations;

/// 审计 `detail` 里的保护方式：v1 的导出文件与 `master.key` 一样不另加保护（D3）。
const PROTECTION_NONE: &str = "none";

const DOCTOR_HINT: &str = "运行 clairmap doctor 查看详情";

// ---------------------------------------------------------------------------------------------
// 导出
// ---------------------------------------------------------------------------------------------

/// 命令行给的文件路径：不得为空，不支持写到标准输出（`-`）；相对路径按当前目录解析。
fn resolve_file(file: &str, what: &str) -> Result<PathBuf, CommandError> {
    if file.trim().is_empty() {
        return Err(CommandError::usage(format!("{what}的文件路径不能为空")));
    }
    if file == "-" {
        return Err(CommandError::usage(
            "主密钥只写到文件，不写到标准输出或 --json：请给出一个文件路径",
        ));
    }
    std::path::absolute(Path::new(file))
        .map_err(|_| CommandError::usage(format!("{what}的文件路径无法解析为绝对路径")))
}

/// `key export` 的结果：输出与给用户的一次性提示（妥善保管）。
pub(crate) struct Exported {
    pub(crate) result: KeyExportResult,
    pub(crate) notice: String,
}

/// 导出主密钥（见模块文档）。
pub(crate) fn export(runtime: &Runtime, file: &str) -> Result<Exported, CommandError> {
    let target = resolve_file(file, "导出")?;
    let locations = &runtime.locations;
    for (dir, what) in [
        (&locations.data_dir.path, "数据目录"),
        (&locations.key_dir.path, "密钥目录"),
    ] {
        if matches!(
            overlap(&target, dir),
            Some(Overlap::Same | Overlap::FirstInsideSecond)
        ) {
            return Err(CommandError::usage(format!(
                "导出文件 {} 位于{what} {} 之内：备份必须与{what}分开存放，否则一起丢失、一起泄露",
                target.display(),
                dir.display()
            ))
            .with_hint("换一个位置，如另一块磁盘或加密的 U 盘"));
        }
    }
    if exists(&target) {
        return Err(CommandError::new(
            ErrorCode::Conflict,
            format!("{} 已存在：key export 不覆盖任何文件", target.display()),
        )
        .with_hint("换一个文件名，或先把已有的文件移走"));
    }
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    if !parent.is_dir() {
        return Err(CommandError::new(
            ErrorCode::NotFound,
            format!("导出文件所在的目录 {} 不存在", parent.display()),
        )
        .with_hint("先建好目录，或换一个已存在的目录"));
    }
    // 再按物理位置核对一次：字面比较算不准 Unix 上“符号链接后接 ..”（内核按物理路径解析），也认不出 Windows 上
    // \\localhost\C$\… 这类 UNC 回环与 subst 盘符。父目录已确认存在，逐级比对它（解析后的真实路径）与各级上级目录的文件身份。
    if let Some((what, dir)) = physically_inside(
        parent,
        &[
            (&locations.data_dir.path, "数据目录"),
            (&locations.key_dir.path, "密钥目录"),
        ],
    ) {
        return Err(CommandError::usage(format!(
            "导出文件 {} 实际位于{what} {} 之内：备份必须与{what}分开存放，否则一起丢失、一起泄露",
            target.display(),
            dir.display()
        ))
        .with_hint("换一个位置，如另一块磁盘或加密的 U 盘"));
    }

    let mut warnings = cloud_warnings(&target);
    let staged = stage_export(&runtime.master, &target).map_err(|error| export_error(&error))?;
    if needs_no_access_control_warning(&clairmap_platform::access_restricted(staged.staged_path()))
    {
        warnings.push(no_access_control_warning(parent));
    }

    // 先审计：事件提交之前，目标文件还没有出现；审计失败时临时文件随 `staged` 一起删除。
    let key_id = runtime.master.key_id().to_string();
    let spec = || {
        OpSpec::new(AuditAction::KeyExport, runtime.via)
            .target(&key_id)
            .detail(details::key_transfer(PROTECTION_NONE))
    };
    runtime
        .global
        .write(spec(), |_tx| Ok::<(), Infallible>(()))
        .map_err(|error| {
            CommandError::new(
                ErrorCode::Internal,
                format!("审计事件没能写入（{error}）；没有导出任何文件"),
            )
            .with_hint(DOCTOR_HINT)
        })?;

    // 再出效果：发布为目标文件。临时文件删不掉时它就是留在目标目录里的一份明文主密钥：只给路径，不给内容。
    let published = staged.publish();
    let temp_left = published.temp_left.as_deref().map(|temp| {
        format!(
            "临时文件 {} 没能删除（可能正被杀毒软件或索引服务占用）：它的内容就是明文主密钥，请手动删除它",
            temp.display()
        )
    });
    if let Err(error) = published.result {
        let recorded = record_export_failure(runtime, &key_id, "publish_failed");
        let code = match error {
            KeyError::AlreadyExists { .. } => ErrorCode::Conflict,
            _ => ErrorCode::Internal,
        };
        let left = temp_left
            .map(|text| format!("；{text}"))
            .unwrap_or_default();
        return Err(CommandError::new(
            code,
            format!("导出文件没能写成：{error}{}{left}", failure_note(recorded)),
        )
        .with_hint("检查目标位置的权限与剩余空间，然后重新运行；已存在的文件不会被覆盖"));
    }
    if let Some(message) = temp_left {
        warnings.push(KeyExportWarning {
            code: TEMP_LEFT_WARNING.to_string(),
            message,
        });
    }

    // 读回校验：读出来的必须就是这把主密钥。
    let verified = !readback_forced_to_fail()
        && read_master_key_file(&target).is_ok_and(|read| read.same_key(&runtime.master));
    if !verified {
        let removed = remove_export(&target);
        let recorded = record_export_failure(runtime, &key_id, "verify_failed");
        let what = match removed {
            Ok(()) => "已删除它".to_string(),
            Err(error) => format!(
                "但没能删除它（{error}）：{} 仍在原处，内容可能就是明文主密钥，请手动删除",
                target.display()
            ),
        };
        let left = warnings
            .iter()
            .filter(|warning| warning.code == TEMP_LEFT_WARNING)
            .map(|warning| format!("；{}", warning.message))
            .collect::<String>();
        return Err(CommandError::new(
            ErrorCode::Integrity,
            format!(
                "导出文件写完后读回校验不通过（介质可能有问题），{what}{}{left}",
                failure_note(recorded)
            ),
        )
        .with_hint("换一个位置或另一块介质重新导出"));
    }

    let notice = format!(
        "主密钥已导出到 {}。这个文件就是明文主密钥：拿到它的人能解开全部数据。\
         请把它存放在与数据目录分开的安全位置（如加密的 U 盘），不要放进云盘、不要发给他人；换机时用 clairmap key import 导入。",
        target.display()
    );
    Ok(Exported {
        result: KeyExportResult {
            file: target.display().to_string(),
            key_id,
            protection: Protection::Plain,
            warnings,
        },
        notice,
    })
}

/// `dir`（须已存在）在物理上是否位于 `roots` 中某个目录之内（含就是它）：解析 `dir` 的真实路径（符号链接、联接点、`..`
/// 都按文件系统的实际解析），再逐级比对它与各级上级目录的文件身份（Unix 是设备号与 inode，Windows 是卷序列号与文件 ID），
/// 所以 UNC 回环、subst 盘符、bind mount 指到同一个目录都认得出来。不存在的根目录不参与比对；取不到身份的一级跳过。
fn physically_inside(
    dir: &Path,
    roots: &[(&PathBuf, &'static str)],
) -> Option<(&'static str, PathBuf)> {
    let identity = |path: &Path| {
        fs::canonicalize(path).and_then(|real| clairmap_platform::source::path_identity(&real))
    };
    let known: Vec<_> = roots
        .iter()
        .filter_map(|(root, what)| identity(root).ok().map(|id| (id, *what, (*root).clone())))
        .collect();
    if known.is_empty() {
        return None;
    }
    let real = fs::canonicalize(dir).ok()?;
    real.ancestors().find_map(|ancestor| {
        let id = clairmap_platform::source::path_identity(ancestor).ok()?;
        known
            .iter()
            .find(|(root_id, _, _)| *root_id == id)
            .map(|(_, what, root)| (*what, root.clone()))
    })
}

/// 导出的临时文件没能删掉时的警告代码：临时文件就是一份明文主密钥，结果里给出它的路径（不给内容）。
const TEMP_LEFT_WARNING: &str = "EXPORT_TEMP_LEFT";

/// 测试可以让下一次读回校验“不通过”（模拟介质问题）；生产代码恒为 `false`。
fn readback_forced_to_fail() -> bool {
    #[cfg(test)]
    {
        test_hooks::take_readback_failure()
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// 删除读回校验不通过的导出文件。测试可以让下一次删除“失败”（文件留在原处）。
fn remove_export(target: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if test_hooks::take_target_removal_failure() {
        return Err(std::io::Error::other("测试注入的删除失败"));
    }
    fs::remove_file(target)
}

/// 读回的结论是否要给出 [`no_access_control_warning`]：只有确认能限制（`Ok(true)`）时不给。
/// 读回本身出错同样算无法确认，照样警告（宁可多警告；导出照常进行）。
fn needs_no_access_control_warning<E>(restricted: &Result<bool, E>) -> bool {
    !matches!(restricted, Ok(true))
}

/// 导出目录所在的文件系统不能把访问限制到当前用户时的警告（平台层读回的结论：FAT32、exFAT 等没有访问控制，
/// FUSE 与网络文件系统等无法确认）。
///
/// Windows 上另补一句（docs/specs/sandbox.md 第 3.8 节“提醒”）：这类卷上的文件，本产品的沙箱也挡不住解析进程读写。
/// Linux 不加：Landlock 与 seccomp 按路径授权，与文件系统有没有访问控制无关（同节规则 6）。
fn no_access_control_warning(dir: &Path) -> KeyExportWarning {
    KeyExportWarning {
        code: clairmap_platform::code::NO_ACL_SUPPORT.to_string(),
        message: format!(
            "{} 所在的卷不支持访问控制或无法确认（如 FAT32、exFAT 的 U 盘，FUSE 或网络文件系统）：导出文件不能保证只有当前用户可读，拿到这块介质或能访问这个位置的人可能读到它{}",
            dir.display(),
            if cfg!(windows) {
                NO_ACL_SANDBOX_SENTENCE
            } else {
                ""
            }
        ),
    }
}

/// `NO_ACL_SUPPORT` 警告在 Windows 上补的一句（sandbox.md 第 3.8 节：没有访问控制的卷，沙箱同样挡不住解析进程）。
const NO_ACL_SANDBOX_SENTENCE: &str = "；这类卷上的文件，本产品的沙箱也挡不住：解析文件期间，被恶意文件攻破的解析进程能读写它，\
     备份放好后建议先弹出这块盘再解析";

/// 导出位置位于云同步目录时的警告（同一提供方一条）。
fn cloud_warnings(target: &Path) -> Vec<KeyExportWarning> {
    clairmap_platform::system_cloud_sync(target)
        .into_iter()
        .map(|(provider, confirmed)| KeyExportWarning {
            code: if confirmed {
                clairmap_platform::code::CLOUD_SYNC_CONFIRMED
            } else {
                clairmap_platform::code::CLOUD_SYNC_SUSPECTED
            }
            .to_string(),
            message: format!(
                "导出位置{}位于云同步目录（{provider}）：明文主密钥会被上传到云端",
                if confirmed { "" } else { "疑似" }
            ),
        })
        .collect()
}

/// 发布或读回校验失败后补记的失败事件：与成功事件同一个动作与对象，`error_class` 说明失败在哪一步。记不上时返回 `false`。
fn record_export_failure(runtime: &Runtime, key_id: &str, class: &'static str) -> bool {
    let spec = OpSpec::new(AuditAction::KeyExport, runtime.via)
        .target(key_id)
        .detail(details::key_transfer(PROTECTION_NONE).label("error_class", class));
    runtime
        .global
        .write_recording_failure(spec, |_tx| Ok::<(), Infallible>(()))
        .is_ok()
}

fn failure_note(recorded: bool) -> &'static str {
    if recorded {
        "；审计里已补记这次失败"
    } else {
        "；补记失败事件也没有成功（审计里这次导出的结果不可信）"
    }
}

/// 写临时文件阶段的密钥层错误：目标目录不可写、磁盘满等。
fn export_error(error: &KeyError) -> CommandError {
    let code = match error {
        KeyError::AlreadyExists { .. } => ErrorCode::Conflict,
        KeyError::Permission { .. } => ErrorCode::Denied,
        _ => ErrorCode::Internal,
    };
    CommandError::new(code, format!("没能在目标位置写入导出文件：{error}"))
        .with_hint("检查目标目录的权限与剩余空间")
}

// ---------------------------------------------------------------------------------------------
// 导入
// ---------------------------------------------------------------------------------------------

/// 导入主密钥（见模块文档）。不经过运行时：不自动初始化。
pub(crate) fn import(
    locations: &Locations,
    via: Via,
    file: &str,
) -> Result<KeyImportResult, CommandError> {
    let source = resolve_file(file, "导入")?;
    let candidate = read_master_key_file(&source).map_err(|error| source_error(&error))?;
    let key_dir = &locations.key_dir.path;
    let master_path = locations.master_key_path();
    let master_info = || FileInfo {
        path: master_path.display().to_string(),
        exists: exists(&master_path),
    };

    // 1. 绝不覆盖已有的主密钥。
    if exists(&master_path) {
        return match read_master_key_file(&master_path) {
            Ok(existing) if existing.same_key(&candidate) => Ok(KeyImportResult {
                status: KeyImportStatus::AlreadyPresent,
                key_id: candidate.key_id().to_string(),
                master_key: master_info(),
                data_verified: false,
                audit: None,
                warnings: Vec::new(),
            }),
            Ok(existing) => Err(CommandError::new(
                ErrorCode::Conflict,
                format!(
                    "密钥目录里已有另一把主密钥（{}，ID {}），要导入的是 ID {}：不会覆盖，换掉主密钥会让它保护的数据永久读不出来",
                    master_path.display(),
                    existing.key_id(),
                    candidate.key_id()
                ),
            )
            .with_hint(
                "确认现有的 master.key 不再需要后，先把它移到别处保存（不要删除），再重新导入；或用 --key-dir 指向另一个密钥目录",
            )),
            Err(error) => Err(CommandError::new(
                ErrorCode::Conflict,
                format!(
                    "密钥目录里已有 master.key，但读不出主密钥（{error}）：不会覆盖它"
                ),
            )
            .with_hint("先把现有的 master.key 移到别处保存（不要删除），再重新导入；运行 clairmap doctor 查看详情")),
        };
    }

    // 2. 已有另一把主密钥的待补记标记：那次导入还没记进审计，不能悄悄换成这一把。
    match read_import_marker(key_dir) {
        Ok(Some(marker)) if marker.key_id != candidate.key_id() => {
            return Err(CommandError::new(
                ErrorCode::Conflict,
                format!(
                    "密钥目录里有另一把主密钥（ID {}）的待补记导入记录 {}：那次导入还没有记进审计",
                    marker.key_id,
                    key_dir.join(KEY_IMPORT_PENDING_FILE).display()
                ),
            )
            .with_hint(
                "运行 clairmap doctor 查看；确认放弃那次导入的记录后，把这个标记文件移走再导入",
            ));
        }
        Ok(_) => {}
        Err(error) => {
            return Err(CommandError::new(
                ErrorCode::Conflict,
                format!("密钥目录里的待补记导入记录读不出：{error}"),
            )
            .with_hint(
                "运行 clairmap doctor 查看；确认放弃那次导入的记录后，把这个标记文件移走再导入",
            ));
        }
    }

    // 3. 数据目录里已有数据：安装之前确认这把密钥解得开它。
    let data_verified = verify_against_data(locations, &candidate)?;

    // 4. 安装：先写待补记标记，后发布 master.key。密钥目录在不能限制访问的位置上时照常安装，结果里给出提醒
    //    （命令层同时写一次性提示；ADR-0033 的补充，2026-12-02）。
    let scope = KeyDirScope::new(locations);
    let imported_at = rfc3339_utc_ms(now_unix_ms());
    let (marker, access) = install_master_key(key_dir, &candidate, &imported_at, via, &|entry| {
        scope.is_data_entry(entry)
    })
    .map_err(|error| install_error(&error))?;
    let warnings: Vec<LocationWarning> = unrestricted::key_dir_warning(key_dir, access)
        .into_iter()
        .collect();

    // 5. 审计：有可用的全局库（只读判断）就随即补记，否则留着标记。
    let audit = match record_now(locations, &candidate, &marker, via) {
        ImportAudit::Recorded => KeyImportAudit::Recorded,
        ImportAudit::Deferred => KeyImportAudit::Deferred,
        ImportAudit::Lost => {
            // 标记不见了、链上也没有这次导入：这次导入没能落到审计链上。密钥已经装上，不能假装成功，也不能报“待补记”。
            return Err(CommandError::new(
                ErrorCode::Integrity,
                format!(
                    "主密钥（ID {}）已安装到 {}，但这次导入的待补记标记 {} 不见了，审计链上也没有这次导入的记录：\
                     这次导入没能记进审计",
                    candidate.key_id(),
                    master_path.display(),
                    key_dir.join(KEY_IMPORT_PENDING_FILE).display()
                ),
            )
            .with_hint(
                "确认没有别的程序或人删除密钥目录里的文件；运行 clairmap doctor 查看密钥目录，并把这件事告诉负责审计的人",
            ));
        }
    };
    Ok(KeyImportResult {
        status: KeyImportStatus::Installed,
        key_id: candidate.key_id().to_string(),
        master_key: master_info(),
        data_verified,
        audit: Some(audit),
        warnings,
    })
}

/// 安装之后这次导入的审计状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImportAudit {
    /// 全局链上已有这次导入（本进程刚记的，或并发的另一个进程记的）。
    Recorded,
    /// 标记还在，等此后第一个非只读命令补记。
    Deferred,
    /// 标记不见了，链上也没有这次导入的事件（标记被外部删除）。
    Lost,
}

/// 安装之后随即补记：先以只读方式判断全局库能否立即记（[`usable_global`]），能才打开写连接补记，补记成功时为
/// [`ImportAudit::Recorded`]。做不到时留着标记（此后第一个非只读命令补记），不让已经完成的安装失败。
///
/// - **不迁移、不新建全局库**：全局库有待执行的迁移（旧版本）、比程序新、是空文件、打不开或还不存在时，一律不打开写连接——
///   写连接一打开就会迁移它（先备份、每步记 `db_migrate`），空文件会被建成新库（那就成了自动初始化）。标记留着，
///   由此后第一个写命令走正常的打开路径迁移并补记（ADR-0033 第 7.4 节，PLT-005 第三类“只写密钥目录”）；
/// - 标记不见了不当作“待补记”：全局链上有这次导入的事件（并发的另一个进程或写命令刚补记过，[`recorded_on_chain`]
///   只读打开查）就是已记，否则是 [`ImportAudit::Lost`]。“导入时还没有全局库、读标记时另一方已经初始化并补记”的窗口也照此判断。
fn record_now(
    locations: &Locations,
    master: &MasterKey,
    marker: &KeyImportPending,
    via: Via,
) -> ImportAudit {
    let data_dir = &locations.data_dir.path;
    let key_dir = &locations.key_dir.path;
    let deferred_or_lost = || {
        #[cfg(test)]
        test_hooks::before_deferral();
        let present = matches!(
            read_import_marker(key_dir),
            Ok(Some(found)) if found.key_id == marker.key_id && found.imported_at == marker.imported_at
        );
        if present {
            ImportAudit::Deferred
        } else if recorded_on_chain(data_dir, master, marker) {
            ImportAudit::Recorded
        } else {
            ImportAudit::Lost
        }
    };
    let Some(client) = usable_global(data_dir, master) else {
        return deferred_or_lost();
    };
    // 只读判断与打开写连接之间库被换成旧版本，只可能是有人在这一瞬间手工替换文件，不防。
    let Ok(global) = open_global_db(data_dir, master, client.client_id(), via, true) else {
        return deferred_or_lost();
    };
    let settled = settle(&global, master, key_dir, via, false);
    drop(global);
    match settled {
        Ok(Settled::Recorded | Settled::AlreadyRecorded) => ImportAudit::Recorded,
        Ok(Settled::Nothing | Settled::Skipped) | Err(_) => deferred_or_lost(),
    }
}

/// 只读判断数据目录里的全局库能否立即记下这次导入：`client.json` 在、用这把主密钥解得开；`global.db` 在、不是空文件、
/// 用这把主密钥只读打得开，且迁移状况干净（没有待执行的迁移，不比程序新，没有不认识的模块，已应用的迁移与程序内嵌的一致）。
/// 能时返回客户端身份（打开写连接用），否则 `None`。只读打开不迁移、不恢复、不写任何东西（`ReadOnlyDb`）。
fn usable_global(data_dir: &Path, master: &MasterKey) -> Option<ClientIdentity> {
    let global_path = data_dir.join(GLOBAL_DB_FILE);
    if !exists(&data_dir.join(CLIENT_RECORD_FILE))
        || fs::metadata(&global_path).map_or(true, |metadata| metadata.len() == 0)
    {
        return None;
    }
    let client = load_client(data_dir, master).ok()?;
    let db = ReadOnlyDb::open(&global_path, &master.global_db_key(), DbKind::Global).ok()?;
    let status = db.migration_status(&project::global_db_modules()).ok()?;
    status.is_clean().then_some(client)
}

/// 全局链上是否已有这次导入（同一 `key_id`、同一 `imported_at` 的 `key_import`）：只读打开全局库查，不迁移、不新建。
/// 没有全局库、是空文件、打不开或读不了都按“没有”处理。
fn recorded_on_chain(data_dir: &Path, master: &MasterKey, marker: &KeyImportPending) -> bool {
    let global_path = data_dir.join(GLOBAL_DB_FILE);
    if fs::metadata(&global_path).map_or(true, |metadata| metadata.len() == 0) {
        return false;
    }
    ReadOnlyDb::open(&global_path, &master.global_db_key(), DbKind::Global)
        .and_then(|db| db.read(|view| events_of(view, AuditAction::KeyImport, &marker.key_id)))
        .is_ok_and(|events| {
            events.iter().any(|event| {
                event
                    .detail
                    .as_ref()
                    .and_then(|detail| detail.get("imported_at"))
                    .and_then(Value::as_str)
                    == Some(marker.imported_at.as_str())
            })
        })
}

/// 安装之前核对：这把主密钥解得开数据目录里已有的数据。数据目录里没有数据（或没有可核对的文件）返回 `false`。
fn verify_against_data(locations: &Locations, candidate: &MasterKey) -> Result<bool, CommandError> {
    let data_dir = &locations.data_dir.path;
    if !data_present(data_dir) {
        return Ok(false);
    }
    let mismatch = |what: &str| {
        CommandError::new(
            ErrorCode::Integrity,
            format!(
                "这把主密钥（ID {}）解不开数据目录 {} 里的数据（{what}）：它不是保护这些数据的那一把；没有安装任何东西",
                candidate.key_id(),
                data_dir.display()
            ),
        )
        .with_hint("确认导入的是这个数据目录对应的主密钥备份，或用 --data-dir 指向它保护的数据目录")
    };
    let unverifiable = |what: &str, error: &dyn std::fmt::Display| {
        CommandError::new(
            ErrorCode::Integrity,
            format!("无法用 {what} 核对这把主密钥（{error}）；没有安装任何东西"),
        )
        .with_hint(DOCTOR_HINT)
    };

    if exists(&data_dir.join(CLIENT_RECORD_FILE)) {
        return match load_client(data_dir, candidate) {
            Ok(_) => Ok(true),
            Err(KeyError::Integrity { .. } | KeyError::WrongMasterKey { .. }) => {
                Err(mismatch("client.json"))
            }
            Err(error) => Err(unverifiable("client.json", &error)),
        };
    }
    let global = data_dir.join(GLOBAL_DB_FILE);
    if exists(&global) {
        return match ReadOnlyDb::open(&global, &candidate.global_db_key(), DbKind::Global) {
            Ok(_) => Ok(true),
            Err(DbError::Integrity { .. }) => Err(mismatch("global.db")),
            Err(error) => Err(unverifiable("global.db", &error)),
        };
    }
    // 列不出项目目录与“解不开”同样当作无法核对：数据目录里已有数据，没有核对过就不安装（ADR-0033 第 5 节第 4 条）。
    let projects =
        list_project_dirs(data_dir).map_err(|error| unverifiable(project::PROJECTS_DIR, &error))?;
    for id in projects {
        let dir = project::project_dir(data_dir, &id);
        if !exists(&dir.join(PROJECT_KEY_FILE)) {
            continue;
        }
        return match open_project_keys(candidate, &dir, &id) {
            Ok(_) => Ok(true),
            Err(KeyError::Integrity { .. } | KeyError::WrongMasterKey { .. }) => {
                Err(mismatch("project.key"))
            }
            Err(error) => Err(unverifiable("project.key", &error)),
        };
    }
    Ok(false)
}

/// 测试：主密钥导入里三处直接只读打开全局库的地方，各自当作进程里第一次开库。
#[cfg(test)]
pub(crate) fn first_open_for_tests(locations: &Locations, route: &str) {
    let master = read_master_key_file(&locations.master_key_path()).expect("读主密钥");
    let data_dir = &locations.data_dir.path;
    match route {
        "usable-global" => assert!(usable_global(data_dir, &master).is_some()),
        "recorded-import" => {
            let marker = KeyImportPending {
                version: 1,
                key_id: master.key_id().to_string(),
                imported_at: "2026-01-01T00:00:00.000Z".to_string(),
                via: None,
            };
            assert!(!recorded_on_chain(data_dir, &master, &marker));
        }
        "verify-key" => assert!(verify_against_data(locations, &master).expect("核对")),
        other => panic!("未知入口 {other}"),
    }
}

/// 数据目录里的项目目录。测试可以让下一次列目录失败。
fn list_project_dirs(data_dir: &Path) -> std::io::Result<Vec<String>> {
    #[cfg(test)]
    if test_hooks::take_listing_failure() {
        return Err(std::io::Error::other("测试注入的列目录失败"));
    }
    project::project_dirs_on_disk(data_dir)
}

/// 导入来源读不出：路径不对是 `NOT_FOUND`，内容不是合规的主密钥文件是 `INTEGRITY`，版本或保护方式不支持是 `USAGE`。
fn source_error(error: &KeyError) -> CommandError {
    let (code, hint) = match error {
        KeyError::NotFound { .. } => (ErrorCode::NotFound, "确认文件路径正确"),
        KeyError::Unsupported { .. } => (
            ErrorCode::Usage,
            "这个文件来自不支持的版本或保护方式：升级 clairmap 后再导入",
        ),
        KeyError::Io { .. } => (ErrorCode::Internal, "确认文件可读"),
        _ => (
            ErrorCode::Integrity,
            "确认导入的是 clairmap key export 导出的文件或备份的 master.key，且没有被改动",
        ),
    };
    CommandError::new(code, format!("要导入的文件不是可用的主密钥文件：{error}")).with_hint(hint)
}

/// 安装阶段的错误：密钥目录不是空目录、权限、并发时被别人抢先装上等。
fn install_error(error: &KeyError) -> CommandError {
    let (code, hint) = match error {
        KeyError::AlreadyExists { .. } => (
            ErrorCode::Conflict,
            "另一个进程刚刚在这个密钥目录里放了 master.key：运行 clairmap key path 与 clairmap doctor 查看",
        ),
        KeyError::ImportPending { .. } => (
            ErrorCode::Conflict,
            "运行 clairmap doctor 查看；确认放弃那次导入的记录后，把标记文件移走再导入",
        ),
        KeyError::DirNotEmpty { .. } => (
            ErrorCode::Usage,
            "用 --key-dir 或环境变量 CLAIRMAP_KEY_DIR 指定一个新建的空目录作为密钥目录",
        ),
        KeyError::Permission { .. } => (ErrorCode::Denied, DOCTOR_HINT),
        _ => (ErrorCode::Internal, DOCTOR_HINT),
    };
    CommandError::new(code, format!("没能安装主密钥：{error}")).with_hint(hint)
}

// ---------------------------------------------------------------------------------------------
// 补记
// ---------------------------------------------------------------------------------------------

/// 一次补记的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Settled {
    /// 没有待补记标记。
    Nothing,
    /// 已追加 `key_import` 并删除标记。
    Recorded,
    /// 链上已有同一次导入的事件：只删了标记。
    AlreadyRecorded,
    /// 标记读不出，或属于另一把主密钥：不补记也不删除（`doctor` 报警告）。
    Skipped,
}

/// 补记密钥目录里的待补记标记（见模块文档）。`via` 是调用方（这次导入，或补记它的命令）的入口。
///
/// - 立即记下（`deferred = false`，`key import` 自己记）：事件的入口就是这次导入的入口，`detail = {protection, deferred, imported_at}`；
/// - 延后补记（`deferred = true`）：事件的入口取标记里执行导入的入口（ADR-0033 第 5 节第 5 条；LOG-001 要求事件记录入口，
///   `log query --via mcp` 才查得到经 MCP 做的导入），补记它的命令的入口放进 `detail.recorded_via`；较早的标记没有入口时，
///   事件的入口取补记它的命令的。客户端 ID 恒是补记它的这台设备的（全局库的写连接）。log-events.md 第 3.1 节。
pub(crate) fn settle(
    global: &Db,
    master: &MasterKey,
    key_dir: &Path,
    via: Via,
    deferred: bool,
) -> Result<Settled, WriteError<SqlError>> {
    let marker = match read_import_marker(key_dir) {
        Ok(Some(marker)) => marker,
        Ok(None) => return Ok(Settled::Nothing),
        Err(_) => return Ok(Settled::Skipped),
    };
    if marker.key_id != master.key_id() {
        return Ok(Settled::Skipped);
    }
    #[cfg(test)]
    if test_hooks::take_settle_failure() {
        return Err(WriteError::Db(DbError::Busy {
            path: PathBuf::from(GLOBAL_DB_FILE),
        }));
    }
    let (event_via, recorded_via) = if deferred {
        (marker.via.unwrap_or(via), Some(via))
    } else {
        (via, None)
    };
    let detail = details::key_import(PROTECTION_NONE, &marker.imported_at, recorded_via);
    let spec = OpSpec::new(AuditAction::KeyImport, event_via)
        .target(&marker.key_id)
        .detail(detail);
    let appended = global.append_once(spec, |view| {
        Ok(events_of(view, AuditAction::KeyImport, &marker.key_id)?
            .iter()
            .any(|event| {
                event
                    .detail
                    .as_ref()
                    .and_then(|detail| detail.get("imported_at"))
                    .and_then(Value::as_str)
                    == Some(marker.imported_at.as_str())
            }))
    })?;
    #[cfg(test)]
    if test_hooks::skip_marker_removal() {
        return Ok(Settled::Recorded);
    }
    // 删除失败也不要紧：下次补记先查重，只删标记，不会重复记。
    let _ = remove_import_marker(key_dir);
    Ok(if appended {
        Settled::Recorded
    } else {
        Settled::AlreadyRecorded
    })
}

/// 当前线程所处的命令作用域。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommandScope {
    /// 不在任何命令里（适配层直接调用引擎的方法）。
    Outside,
    /// 在只读命令里：不补记。
    ReadOnly,
    /// 在非只读命令里；`settled` 表示本命令已经补记过（每个命令只做一次）。
    Write { settled: bool },
}

thread_local! {
    static WRITE_SCOPE: Cell<CommandScope> = const { Cell::new(CommandScope::Outside) };
}

/// 命令层为每个命令开的作用域（`commands::run`）：`writes` 为真（命令定义里的副作用不是只读）时，作用域里第一次拿到全局状态，
/// [`settle_for_write_command`] 就补记待补记的导入。离开作用域时恢复外层的状态（示例参数的生成函数会嵌套执行命令）。
pub(crate) struct WriteCommandScope {
    previous: CommandScope,
}

impl WriteCommandScope {
    pub(crate) fn enter(writes: bool) -> Self {
        let scope = if writes {
            CommandScope::Write { settled: false }
        } else {
            CommandScope::ReadOnly
        };
        let previous = WRITE_SCOPE.with(|cell| cell.replace(scope));
        Self { previous }
    }

    /// `Engine::init` 用：init 本身就是写命令。不在任何命令作用域里（被直接调用）时开一个写作用域，让它照样先补记；
    /// 已经在某个命令的作用域里（经 `commands::run` 调用）时什么也不做，沿用那个作用域。
    pub(crate) fn enter_write_if_outside() -> Option<Self> {
        let outside = WRITE_SCOPE.with(|cell| cell.get() == CommandScope::Outside);
        outside.then(|| Self::enter(true))
    }
}

impl Drop for WriteCommandScope {
    fn drop(&mut self) {
        WRITE_SCOPE.with(|cell| cell.set(self.previous));
    }
}

/// 非只读命令拿到全局状态之后、执行自身效果之前调用（`Engine::runtime`、`Engine::init`）：有待补记的导入就先补记。
/// 每个命令只做一次；只读命令里、不在任何命令作用域里什么也不做（`Engine::init` 自己开写作用域，见
/// [`WriteCommandScope::enter_write_if_outside`]）。补记失败时命令不执行，返回可以重试的错误。
pub(crate) fn settle_for_write_command(runtime: &Runtime) -> Result<(), CommandError> {
    let due = WRITE_SCOPE.with(|cell| {
        if cell.get() == (CommandScope::Write { settled: false }) {
            cell.set(CommandScope::Write { settled: true });
            true
        } else {
            false
        }
    });
    let key_dir = &runtime.locations.key_dir.path;
    if !due || !exists(&key_dir.join(KEY_IMPORT_PENDING_FILE)) {
        return Ok(());
    }
    settle(&runtime.global, &runtime.master, key_dir, runtime.via, true)
        .map(|_| ())
        .map_err(|error| {
            let code = match &error {
                WriteError::Db(DbError::Busy { .. }) => ErrorCode::Conflict,
                _ => ErrorCode::Internal,
            };
            CommandError::new(
                code,
                format!(
                    "主密钥导入的审计事件没能补记（{error}）；为保证审计先于本命令的效果，本命令没有执行"
                ),
            )
            .with_hint("稍后重新运行同一条命令；运行 clairmap doctor 查看待补记的导入记录")
        })
}

/// 测试挂钩（每个线程各一个，各生效一次）：模拟“事件已提交、删除标记之前崩溃”、读回校验不通过、
/// 读回不通过的导出文件删不掉、列不出项目目录；在导入判定“不能立即记”之后、读标记之前插入另一方的动作。
#[cfg(test)]
pub(crate) mod test_hooks {
    use std::cell::{Cell, RefCell};

    type Hook = Box<dyn FnOnce()>;

    thread_local! {
        static KEEP_MARKER: Cell<bool> = const { Cell::new(false) };
        static FAIL_READBACK: Cell<bool> = const { Cell::new(false) };
        static KEEP_TARGET: Cell<bool> = const { Cell::new(false) };
        static FAIL_LISTING: Cell<bool> = const { Cell::new(false) };
        static FAIL_SETTLE: Cell<bool> = const { Cell::new(false) };
        static BEFORE_DEFERRAL: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    /// 下一次 `key import` 判定“不能立即记”（还没有可用的全局库，或补记没有记上）之后、读待补记标记之前运行一次：
    /// 测试在这里让另一方完成初始化与补记，确定性地走到“标记已被补记删掉、全局库此刻才出现”的窗口。
    pub(crate) fn on_next_deferral(hook: impl FnOnce() + 'static) {
        BEFORE_DEFERRAL.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    pub(super) fn before_deferral() {
        if let Some(hook) = BEFORE_DEFERRAL.with(|slot| slot.borrow_mut().take()) {
            hook();
        }
    }

    /// 下一次补记在追加事件之前失败（模拟全局库被别的进程占着，`Busy`）。
    pub(crate) fn fail_next_settle() {
        FAIL_SETTLE.with(|flag| flag.set(true));
    }

    pub(super) fn take_settle_failure() -> bool {
        FAIL_SETTLE.with(Cell::take)
    }

    /// 下一次补记提交事件之后不删除标记。
    pub(crate) fn keep_marker_once() {
        KEEP_MARKER.with(|flag| flag.set(true));
    }

    pub(super) fn skip_marker_removal() -> bool {
        KEEP_MARKER.with(Cell::take)
    }

    /// 下一次导出的读回校验不通过。
    pub(crate) fn fail_next_export_readback() {
        FAIL_READBACK.with(|flag| flag.set(true));
    }

    pub(super) fn take_readback_failure() -> bool {
        FAIL_READBACK.with(Cell::take)
    }

    /// 下一次删除读回不通过的导出文件时“失败”，文件留在原处。
    pub(crate) fn keep_next_export_target() {
        KEEP_TARGET.with(|flag| flag.set(true));
    }

    pub(super) fn take_target_removal_failure() -> bool {
        KEEP_TARGET.with(Cell::take)
    }

    /// 下一次导入核对数据时列不出项目目录。
    pub(crate) fn fail_next_project_listing() {
        FAIL_LISTING.with(|flag| flag.set(true));
    }

    pub(super) fn take_listing_failure() -> bool {
        FAIL_LISTING.with(Cell::take)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 只有读回确认能限制时不警告；读回本身出错（判定不了）与“不能限制”一样给出警告。
    // REQ: SEC-014
    #[test]
    fn sec_014_a_failed_read_back_is_warned_about_like_an_unrestricted_volume() {
        assert!(!needs_no_access_control_warning::<()>(&Ok(true)));
        assert!(needs_no_access_control_warning::<()>(&Ok(false)));
        assert!(needs_no_access_control_warning(&Err("statfs 失败")));
    }

    /// 导出目录不能限制访问时的警告：编码是 `NO_ACL_SUPPORT`，说明给出目录，并说清“没有访问控制”与“无法确认”两种情形
    /// （平台层对 FUSE、网络文件系统同样判为不能限制）。
    // REQ: SEC-014
    #[test]
    fn sec_014_the_no_access_control_warning_names_the_directory_and_both_cases() {
        let dir = Path::new("D:/clairmap-export");
        let warning = no_access_control_warning(dir);
        assert_eq!(warning.code, clairmap_platform::code::NO_ACL_SUPPORT);
        assert!(
            warning.message.contains(&dir.display().to_string()),
            "{}",
            warning.message
        );
        for part in [
            "不支持访问控制",
            "无法确认",
            "FAT32",
            "FUSE",
            "网络文件系统",
        ] {
            assert!(
                warning.message.contains(part),
                "{part}：{}",
                warning.message
            );
        }
    }

    /// Windows 上 `NO_ACL_SUPPORT` 补一句：这类卷上的文件，沙箱同样挡不住解析进程（sandbox.md 第 3.8 节）；Linux 不说（规则 6）。
    // REQ: SBX-001
    #[test]
    fn sbx_001_the_no_access_control_warning_says_the_sandbox_cannot_shield_such_volumes_on_windows()
     {
        let warning = no_access_control_warning(Path::new("E:/clairmap-export"));
        assert_eq!(
            warning.message.contains("沙箱也挡不住"),
            cfg!(windows),
            "{}",
            warning.message
        );
        if cfg!(windows) {
            assert!(
                warning.message.contains("解析进程") && warning.message.contains("弹出"),
                "{}",
                warning.message
            );
        }
    }
}
