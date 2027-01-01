//! 引擎运行时：首次初始化、全局状态的懒加载与启动恢复（PLT-005、PLT-006、SEC-002、PRJ-001、LOG-001；
//! ADR-0027 第 10 条、ADR-0028 第 4 条）。
//!
//! 需要状态的命令（`init`、`client info`，以及以后的项目、导入、检索等）经 [`Engine::runtime`](crate::Engine) 取得 [`Runtime`]：
//! 密钥目录里的主密钥 → 数据目录里的客户端记录 → 全局库（迁移 `sys`、`aud`、`prj`）→ 默认项目。
//! 只读的诊断命令（`doctor`、`key path`、`version`、`help`，以及不需要全局状态的 `config get`、`config list`）不经过这里，
//! 所以不会自动初始化：PLT-005 的验收即如此（见 docs/specs/command-api.md 第 9 节）。
//!
//! # 初始化的步骤
//!
//! 全程无交互，每一步都幂等：中途失败（崩溃、断电、磁盘满）后再次运行会补齐，**绝不覆盖**已有的 `master.key`、`client.json`、`project.key`。
//!
//! 1. 数据目录（建锁文件需要它存在）与[生命周期锁](crate::modules::project::LifecycleLock)：两个进程同时首次运行时只有一个真正去建；
//! 2. 主密钥：已有则读取；没有则创建。**数据目录里已有数据却找不到 `master.key` 时拒绝**（新的主密钥解不开旧数据，
//!    悄悄新建只会把问题藏起来），报 `MASTER_KEY_LOST` 一类的明确错误并提示从备份恢复；
//! 3. 客户端记录 `client.json`：已有则用主密钥解开校验，没有则创建（UUIDv7 的客户端 ID 与两对设备密钥）；
//! 4. 全局库 `global.db`：打开、迁移（`secure_delete` 开启，密钥 = `HKDF(MK, "clairmap/v1/global-db")`）。
//!    **项目注册表丢失时拒绝**：`global.db` 不存在或是空库，而 `projects/` 下已有项目目录，说明注册表被丢掉或替换成了空库
//!    （例如只拷了没带 `-wal` 的备份）。悄悄新建注册表与新的默认项目，旧项目就成了没人认领的孤儿，所以报 `INTEGRITY`
//!    并提示从备份恢复 `global.db`（[`RuntimeError::RegistryLost`]）；
//! 5. 启动恢复：回滚中断的项目创建、做完中断的项目删除（取不到锁说明另一个进程正在处理，跳过）。
//!    **逐个项目处理，一个项目失败不拖垮其余**：它保持待恢复状态，运行时照常加载并给出一次提示，下次运行继续重试；
//! 6. 默认项目（PRJ-001）：没有就按两阶段创建（登记 `creating` → 项目目录、`project.key`、`project.db` → `active`），全局链与项目链各记事件；
//! 7. 审计：本次（或前几次没做完的运行）新建了主密钥、客户端记录或全局库，就在全局链记**一条** `init` 事件。
//! 8. WER 排除登记（Windows，docs/specs/sandbox.md 第 15.1 节）：为当前用户登记 worker 可执行文件名并读回
//!    （[`wer_exclusion_step`]）。走慢路径的运行（首次运行的自动初始化）与显式的 `init` 都做；快路径不做。
//!    这一步失败只记 `failed`，不让初始化失败；它不是项目操作，不进审计链。
//! 9. `runtime` 子目录的授权（Windows，docs/specs/sandbox.md 第 3.3、15.1 节）：读回程序目录下 `runtime` 子目录的授权，
//!    不对时给它授运行时 capability 与 Users 的读权限再读回（[`runtime_acl_step`]）。只动这个子目录，不改上级目录、
//!    不撤销已有条目、不建目录。何时做、失败与审计的处理都与第 8 步相同；核心运行时的其余地方（消费运行、`doctor`）只读回。
//!
//! 全部就绪时（三个文件都在、有可用的默认项目、没有待恢复的项目、没有待办标记）走快路径：不取锁，只读取与校验。
//!
//! # 初始化待办标记（RUN-02）
//!
//! 新建主密钥、客户端记录或全局库后，立刻在数据目录写一个待办标记 `.init-pending`（只含三个“已新建”的布尔值，没有秘密）。
//! 它让两件事不依赖“本次运行是否一路成功”：
//!
//! - **一次性提示**：新建了主密钥，就在初始化**最终成功**的那次运行里提示密钥文件的位置与备份建议，恰好一次——
//!   中途失败的运行不提示（它报错），修好之后重跑才提示，而不是让提示随着失败的那次丢掉。密钥目录在不能限制访问的位置上
//!   （FAT32、exFAT、NFS、SMB 等）时，同一次运行里再给一条风险提醒（[`unrestricted`]），也写进 `init` 报告的 `warnings`
//!   （ADR-0033 的补充，2026-12-02）；之后的命令不再提醒，由 `doctor` 持续显示；
//! - **`init` 审计事件**：在最终成功的那次运行里补记，恰好一条，内容是几次运行累计新建了什么；之后删除标记。
//!   事件提交与删除标记之间崩溃会让下一次运行重复记一条，窗口只有两个系统调用，接受。
//!
//! 提示写入引擎的提示队列（[`Engine::take_notices`](crate::Engine)），由适配层决定怎么呈现
//! （CLI 写 stderr，`--json` 时也只写 stderr，不污染 stdout 的 JSON）。

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::prelude::{BASE64_STANDARD, Engine as _};
use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::cli::{CommandAdvice, ErrorCode};
use clairmap_contracts::keystore::CipherSuite;
use clairmap_contracts::system::{
    ClientInfo, FileInfo, InitReport, InitStatus, InitStep, InitStepResult, LocationInfo,
    LocationWarning,
};
use serde::{Deserialize, Serialize};

use crate::commands::CommandError;
use crate::config::write_atomic;
use crate::infra::crypto::keystore::{
    CLIENT_RECORD_FILE, ClientIdentity, KeyError, MasterKey, create_client, load_client,
};
use crate::infra::db::{
    AuditDetail, Db, DbError, DbKind, MigrationError, OpSpec, OpenOptions, SqlError, SqlErrorKind,
};
use crate::modules::audit::{CheckpointSigner, SqlAuditor};
use crate::modules::project::{
    self, DefaultProject, LifecycleLock, ProjectEnv, ProjectError, RecoveryReport,
};
use crate::paths::{Locations, ResolvedDir};

mod key_dir;
pub(crate) use self::key_dir::KeyDirScope;
mod key_transfer;
pub(crate) mod unrestricted;
#[cfg(test)]
pub(crate) use self::key_transfer::first_open_for_tests as first_key_import_open_for_tests;
#[cfg(test)]
pub(crate) use self::key_transfer::test_hooks as key_transfer_hooks;
pub(crate) use self::key_transfer::{
    WriteCommandScope, export as export_master_key, import as import_master_key,
    settle_for_write_command,
};
// 运行时的测试（`use super::*`）直接用它预置密钥目录。
#[cfg(test)]
use crate::infra::crypto::keystore::create_master_key;

/// 全局库的文件名（数据目录下）。
pub(crate) const GLOBAL_DB_FILE: &str = "global.db";

/// 数据目录里出现任一项，就认为已有数据（crypto.md 第 5 节的布局）。
/// 生命周期锁文件、备份目录等不算数据：它们不含用户内容，也不依赖主密钥。
pub(crate) const DATA_MARKERS: &[&str] =
    &[CLIENT_RECORD_FILE, GLOBAL_DB_FILE, project::PROJECTS_DIR];

/// 初始化待办标记的文件名（数据目录下）：新建了主密钥等之后、初始化最终成功之前一直存在，见模块文档。
pub(crate) const INIT_PENDING_FILE: &str = ".init-pending";

/// 等待另一个进程做完初始化或项目维护的最长时间。
const LOCK_TIMEOUT: Duration = Duration::from_secs(30);

/// 路径是否存在（不跟随符号链接，坏链接也算存在）。
pub(crate) fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// 数据目录里是否已有数据。
pub(crate) fn data_present(data_dir: &Path) -> bool {
    DATA_MARKERS
        .iter()
        .any(|marker| exists(&data_dir.join(marker)))
}

/// 加载或初始化失败。`Display` 只含路径、类别与写死的说明，不含密钥或项目名称。
#[derive(Debug)]
pub(crate) enum RuntimeError {
    /// 密钥文件层的失败。
    Key(KeyError),
    /// 数据库层的失败。
    Db(DbError),
    /// 项目生命周期的失败。
    Project(ProjectError),
    /// 文件或目录操作失败。
    Io { path: PathBuf, source: io::Error },
    /// 数据目录里已有数据，但找不到主密钥文件：拒绝新建。
    MasterKeyLost {
        master_key: PathBuf,
        data_dir: PathBuf,
    },
    /// 数据目录里已有全局库或项目目录，却找不到客户端记录 `client.json`：拒绝自动新建设备身份。
    /// 新身份的签名公钥与旧的不同，已有的审计检查点会被永久判为“签名密钥不是本机设备”（LOG-002）；
    /// 设备换身份要等 `client reidentify`（M4，届时登记历任设备公钥，ADR-0033 第 4 节第 7 条）。
    /// `global_db_missing`：全局库也不在（数据目录里只剩项目目录），项目注册表同样丢了，提示要一并恢复。
    ClientRecordLost {
        client_record: PathBuf,
        data_dir: PathBuf,
        global_db_missing: bool,
    },
    /// 主密钥文件存在但内容不完整（空文件、被截断、格式不符），数据目录里又没有依赖它的数据：
    /// 很可能是上次创建被中断，没有备份可找。
    MasterKeyUnfinished {
        master_key: PathBuf,
        reason: &'static str,
    },
    /// 项目注册表丢失：全局库不存在或是空库，而 `projects/` 下已有项目目录。拒绝新建注册表与默认项目。
    RegistryLost { data_dir: PathBuf, projects: usize },
    /// 默认项目自己停在 `creating`，回滚没能做完（目录被占用等）：没有可用的默认项目，也不能再建第二个。
    DefaultProjectStuck { id: String, reason: String },
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key(err) => write!(f, "{err}"),
            Self::Db(err) => write!(f, "{err}"),
            Self::Project(err) => write!(f, "{err}"),
            Self::Io { path, source } => write!(f, "文件操作失败 {}：{source}", path.display()),
            Self::MasterKeyLost {
                master_key,
                data_dir,
            } => write!(
                f,
                "数据目录 {} 已有数据，但找不到主密钥文件 {}；没有它无法解密任何内容，因此不会自动初始化",
                data_dir.display(),
                master_key.display()
            ),
            Self::ClientRecordLost {
                client_record,
                data_dir,
                global_db_missing: false,
            } => write!(
                f,
                "数据目录 {} 已有数据，但找不到客户端记录 {}：它是本机的设备身份，已有审计检查点的签名都靠它核对；\
                 不会自动新建设备身份，否则已有的检查点再也核对不了",
                data_dir.display(),
                client_record.display()
            ),
            Self::ClientRecordLost {
                client_record,
                data_dir,
                global_db_missing: true,
            } => write!(
                f,
                "数据目录 {} 里已有项目目录，但找不到客户端记录 {}，全局库 global.db 也不在：设备身份与项目注册表都丢了；\
                 不会自动新建设备身份与注册表，否则已有的检查点再也核对不了，这些项目也会成为没人认领的孤儿",
                data_dir.display(),
                client_record.display()
            ),
            Self::MasterKeyUnfinished { master_key, reason } => write!(
                f,
                "主密钥文件 {} 内容不完整（{reason}），数据目录里也没有依赖它的数据：很可能是上次创建主密钥时被中断（崩溃、断电）",
                master_key.display()
            ),
            Self::RegistryLost { data_dir, projects } => write!(
                f,
                "数据目录 {} 的 projects 下有 {projects} 个项目目录，但全局库里没有任何项目登记：项目注册表已丢失或被替换成了空库；\
                 不会自动新建注册表与默认项目，否则这些项目会成为没人认领的孤儿",
                data_dir.display()
            ),
            Self::DefaultProjectStuck { id, reason } => {
                write!(f, "默认项目 {id} 上次的创建被中断，回滚没有做完：{reason}")
            }
        }
    }
}

impl std::error::Error for RuntimeError {}

impl From<KeyError> for RuntimeError {
    fn from(err: KeyError) -> Self {
        Self::Key(err)
    }
}

impl From<DbError> for RuntimeError {
    fn from(err: DbError) -> Self {
        Self::Db(err)
    }
}

impl From<ProjectError> for RuntimeError {
    fn from(err: ProjectError) -> Self {
        Self::Project(err)
    }
}

const DOCTOR_HINT: &str = "运行 clairmap doctor 查看详情与修复建议";

fn key_error_code(error: &KeyError) -> (ErrorCode, &'static str) {
    match error {
        KeyError::NotFound { .. } => (ErrorCode::NotFound, DOCTOR_HINT),
        KeyError::AlreadyExists { .. } => (
            ErrorCode::Conflict,
            "已有的密钥文件不会被覆盖；确需重建时，请先备份并手动移走该文件",
        ),
        KeyError::Permission { .. } => (ErrorCode::Denied, DOCTOR_HINT),
        KeyError::Format { .. }
        | KeyError::Integrity { .. }
        | KeyError::Unsupported { .. }
        | KeyError::WrongMasterKey { .. }
        | KeyError::ProjectMismatch { .. } => (ErrorCode::Integrity, DOCTOR_HINT),
        KeyError::DirNotEmpty { .. } => (
            ErrorCode::Usage,
            "用 --key-dir 或环境变量 CLAIRMAP_KEY_DIR 指定一个新建的空目录作为密钥目录",
        ),
        KeyError::UnrelatedFiles { .. } => (
            ErrorCode::Denied,
            "把 master.key 放进一个专用的目录，用 --key-dir 或环境变量 CLAIRMAP_KEY_DIR 指向它；或运行 clairmap doctor 查看手动修复命令",
        ),
        KeyError::ImportPending { .. } => (
            ErrorCode::Conflict,
            "重新运行 clairmap key import 导入同一个文件完成那次导入；运行 clairmap doctor 查看详情",
        ),
        KeyError::Io { .. } | KeyError::Random => (ErrorCode::Internal, DOCTOR_HINT),
    }
}

fn db_error_code(error: &DbError) -> ErrorCode {
    match error {
        DbError::Integrity { .. }
        | DbError::WrongDatabase { .. }
        | DbError::Migration(
            MigrationError::Incomplete { .. }
            | MigrationError::Empty
            | MigrationError::ChecksumMismatch { .. },
        ) => ErrorCode::Integrity,
        // 打开时不逐页核对，读到坏页才知道。
        DbError::Sql(error) if error.is_integrity() => ErrorCode::Integrity,
        // 库没有坏，是程序旧了。
        DbError::Migration(
            MigrationError::TooNew { .. } | MigrationError::UnknownModule { .. },
        ) => ErrorCode::Conflict,
        // 被别的进程占着：暂时的，稍后重试即可，是冲突而不是内部错误。
        DbError::Busy { .. } | DbError::OpConflict | DbError::UpgradeWait { .. } => {
            ErrorCode::Conflict
        }
        DbError::Migration(MigrationError::StepFailed { source, .. }) => {
            if source.kind() == SqlErrorKind::Busy {
                ErrorCode::Conflict
            } else if source.is_structural_damage() {
                ErrorCode::Integrity
            } else {
                ErrorCode::Internal
            }
        }
        _ => ErrorCode::Internal,
    }
}

/// 打不开一个库时，适配层分得清的几种情形（`cli.command-advice` 的代码）。
pub(crate) const DB_NEWER: &str = "database.newer";
pub(crate) const DB_BEHIND: &str = "database.behind";
pub(crate) const DB_BACKUP_FAILED: &str = "database.backup_failed";
pub(crate) const DB_DAMAGED: &str = "database.damaged";
pub(crate) const DB_UPGRADE_WAIT: &str = "database.upgrade_wait";

/// 库比程序新的说明。`what` 是“全局库”或“项目库”。
pub(crate) fn newer_database(what: &str) -> CommandError {
    CommandError::new(
        ErrorCode::Conflict,
        format!("{what}由更新版本的程序打开过，请升级程序再用；资料没有损坏"),
    )
    .with_advice(CommandAdvice::new(
        DB_NEWER,
        "换成最后打开过它的那个版本，或更新的版本",
    ))
}

const STORAGE_HINT: &str = "检查数据目录所在磁盘的剩余空间、是否只读，以及库文件和旁边 -wal、-shm 文件的读写权限（内存不足时先关掉别的程序），再重试；文件没有被判定为损坏。照做了还不行，就运行 clairmap doctor 检查";

/// 打不开、读写不了：写明原因（写死的文字，不带路径）和怎么办，不说成库坏了。
pub(crate) fn unreadable(what: &str, reason: &str) -> CommandError {
    CommandError::new(ErrorCode::Internal, format!("{what}读写不了：{reason}"))
        .with_hint(STORAGE_HINT)
}

/// 查询途中读到坏页，或读写不了。各命令都用这一句，不能答成“没有”或“内部错误”。别的失败返回 `None`。
pub(crate) fn query_problem(error: &SqlError, what: &str) -> Option<CommandError> {
    // 打开时不逐页核对，用到那一处才知道。
    if error.is_integrity() {
        return Some(
            CommandError::new(
                ErrorCode::Integrity,
                format!("{what}的完整性检查失败，文件里有读不出的页"),
            )
            .with_advice(CommandAdvice::new(DB_DAMAGED, DOCTOR_HINT)),
        );
    }
    error.environment().map(|reason| unreadable(what, reason))
}

/// 库坏了没有。[`db_error_code`] 认得的之外，命令跑到一半才露出来的也算：要的表、索引或那一行不在，读回的记录不合格式。
pub(crate) fn database_damaged(error: &DbError) -> bool {
    db_error_code(error) == ErrorCode::Integrity
        || matches!(error, DbError::Sql(sql) if sql.is_structural_damage())
}

/// 同 [`database_error`]，文字写死、不带库的路径。`damaged` 是真坏了的说法，`other` 是认不出来的。
pub(crate) fn fixed_database_error(error: &DbError, damaged: &str, other: &str) -> CommandError {
    match error {
        // 会顺带升级的命令：比程序新、备份没留成、升级停下了，各有各的说法。
        DbError::Migration(_)
        | DbError::BackupFailed { .. }
        | DbError::UpgradeWait { .. }
        | DbError::UpgradeLockStorage { .. }
        | DbError::InvalidUpgradeLock { .. } => database_error(error, "项目库"),
        DbError::OpenEngine { stage, .. } => unreadable("数据库", stage),
        _ if database_damaged(error) => CommandError::new(ErrorCode::Integrity, damaged),
        _ => match error.environment() {
            Some(reason) => unreadable("数据库", reason),
            None => CommandError::new(ErrorCode::Internal, other).with_hint(DOCTOR_HINT),
        },
    }
}

/// 打开（必要时升级）一个库没成：错误码、原因与下一步。命令行、MCP 与桌面都从这里取说法。`what` 同上。
pub(crate) fn database_error(error: &DbError, what: &str) -> CommandError {
    if let DbError::Sql(sql) = error
        && let Some(problem) = query_problem(sql, what)
    {
        return problem;
    }
    let code = db_error_code(error);
    let plain = |hint: &str| CommandError::new(code, error.to_string()).with_hint(hint);
    match error {
        DbError::Migration(MigrationError::TooNew { .. } | MigrationError::UnknownModule { .. }) => {
            newer_database(what)
        }
        DbError::BackupFailed {
            resuming,
            dir,
            needed,
            source,
        } => CommandError::new(
            code,
            format!("{what}要先升级，升级前的备份没有留成：{source}"),
        )
        .with_advice(CommandAdvice::new(
            DB_BACKUP_FAILED,
            format!(
                "本次没有改动{what}里的内容。备份放在 {}，约需 {} MB。腾出空间，确认目录可以写，{}",
                dir.display(),
                (needed >> 20) + 1,
                if *resuming { "再用新版程序继续升级" } else { "再运行一次" }
            ),
        ).with_param("resuming", *resuming)),
        DbError::InvalidUpgradeLock { .. } => CommandError::new(code, error.to_string()),
        DbError::Migration(MigrationError::StepFailed { source, .. })
            if code == ErrorCode::Internal && source.environment().is_some() =>
        {
            CommandError::new(code, format!("{what}升级到一半停下了：{error}")).with_hint(
                "资料没有损坏。检查磁盘剩余空间与读写权限，再运行一次会接着做；升级前的备份还在库文件旁的 backups 里",
            )
        }
        DbError::Migration(MigrationError::StepFailed { .. }) if code == ErrorCode::Integrity => {
            CommandError::new(code, format!("{what}的完整性检查失败，不能升级：{error}"))
                .with_advice(CommandAdvice::new(
                    DB_DAMAGED,
                    "升级前的备份还在库文件旁的 backups 里，没有删；运行 clairmap doctor 查看详情与修复建议",
                ))
        }
        DbError::Migration(MigrationError::Incomplete { .. } | MigrationError::Empty) => {
            CommandError::new(code, format!("{what}不完整，没有升级，也没有改动它：{error}"))
                .with_advice(CommandAdvice::new(DB_DAMAGED, DOCTOR_HINT))
        }
        _ if code == ErrorCode::Integrity => {
            CommandError::new(code, error.to_string())
                .with_advice(CommandAdvice::new(DB_DAMAGED, DOCTOR_HINT))
        }
        DbError::UpgradeWait { .. } => CommandError::new(code, error.to_string()).with_advice(
            CommandAdvice::new(DB_UPGRADE_WAIT, "本次打开没有改动项目库"),
        ),
        DbError::UpgradeLockStorage { source, .. } => CommandError::new(
            code,
            format!("项目升级锁读写失败：{source}"),
        ).with_hint("检查项目目录和 project.db.upgrade.lock 的读写权限、磁盘剩余空间，以及文件系统是否支持文件锁，再重试"),
        DbError::Busy { .. } => CommandError::new(code, format!("{what}正忙，等待超时，请稍后重试。"))
            .with_hint("等后台写入或占用数据库的其他操作结束，稍后重试"),
        DbError::Migration(MigrationError::StepFailed { .. }) if code == ErrorCode::Conflict => {
            CommandError::new(code, format!("{what}暂时无法完成升级，请稍后重试。"))
        }
        DbError::OpConflict => plain("等检索索引维护结束后重试"),
        DbError::Storage { .. } | DbError::CannotOpen { .. } => plain(STORAGE_HINT),
        _ => plain(DOCTOR_HINT),
    }
}

/// 项目错误对应的错误码（决定退出码）：重名、含糊的选择、状态冲突为 `CONFLICT`；输入不合规为 `USAGE`；
/// 找不到项目为 `NOT_FOUND`；归档项目的写入、默认项目的删除是策略拒绝，为 `DENIED`。
pub(crate) fn project_error_code(error: &ProjectError) -> ErrorCode {
    match error {
        ProjectError::Db(err) => db_error_code(err),
        ProjectError::Key(err) => key_error_code(err).0,
        ProjectError::LockTimeout { .. }
        | ProjectError::StateChanged
        | ProjectError::Duplicate { .. }
        | ProjectError::Ambiguous { .. }
        | ProjectError::Pending { .. }
        | ProjectError::ImportRunning { .. }
        | ProjectError::DeleteIncomplete { .. } => ErrorCode::Conflict,
        ProjectError::InvalidId => ErrorCode::Integrity,
        ProjectError::Invalid { .. } | ProjectError::NothingToChange | ProjectError::Config(_) => {
            ErrorCode::Usage
        }
        ProjectError::NotFound | ProjectError::NoCurrent => ErrorCode::NotFound,
        ProjectError::Archived { .. }
        | ProjectError::DefaultProtected
        | ProjectError::Denied { .. } => ErrorCode::Denied,
        ProjectError::PromotedWithoutDefault { source } => project_error_code(source),
        ProjectError::Sql(error) if error.is_integrity() => ErrorCode::Integrity,
        ProjectError::Sql(_) | ProjectError::Audit(_) | ProjectError::Io { .. } => {
            ErrorCode::Internal
        }
    }
}

impl From<RuntimeError> for CommandError {
    fn from(error: RuntimeError) -> Self {
        let message = error.to_string();
        match &error {
            RuntimeError::Key(key) => {
                let (code, hint) = key_error_code(key);
                CommandError::new(code, message).with_hint(hint)
            }
            RuntimeError::Db(db) => database_error(db, "全局库"),
            RuntimeError::Project(project @ ProjectError::LockTimeout { .. }) => {
                CommandError::new(project_error_code(project), message)
            }
            RuntimeError::Project(project) => {
                CommandError::new(project_error_code(project), message).with_hint(DOCTOR_HINT)
            }
            RuntimeError::Io { .. } => CommandError::new(ErrorCode::Internal, message),
            RuntimeError::MasterKeyLost { .. } => CommandError::new(ErrorCode::NotFound, message)
                .with_hint(
                    "用 clairmap key import 导入备份的主密钥文件（导入前会核对它解得开这里的数据），\
                     或用 --key-dir 或环境变量 CLAIRMAP_KEY_DIR 指向存放 master.key 的密钥目录；\
                     确认这些数据可以丢弃时，先移走数据目录再重新运行",
                ),
            RuntimeError::ClientRecordLost {
                data_dir,
                global_db_missing: false,
                ..
            } => CommandError::new(ErrorCode::NotFound, message).with_hint(format!(
                "从备份恢复 client.json（放回 {}）；没有备份时数据仍能用主密钥读出，但要先备份整个数据目录、再移走它重新初始化，\
                 已有的审计检查点将无法再核对。运行 clairmap doctor 查看详情",
                data_dir.display()
            )),
            RuntimeError::ClientRecordLost {
                data_dir,
                global_db_missing: true,
                ..
            } => CommandError::new(ErrorCode::NotFound, message).with_hint(format!(
                "从同一份备份一并恢复 client.json 与 global.db（放回 {}；备份 global.db 时要连同它旁边的 global.db-wal 一起复制，\
                 或在 clairmap 完全退出后复制）；确认这些项目目录可以丢弃时，先移走 projects 目录再重新运行。运行 clairmap doctor 查看详情",
                data_dir.display()
            )),
            RuntimeError::MasterKeyUnfinished { master_key, .. } => {
                CommandError::new(ErrorCode::Integrity, message).with_hint(format!(
                    "没有数据依赖它：确认这把主密钥没有保护过别处的数据后，删除 {} 再重新运行 clairmap init 即可；\
                     若它保护过别处的数据，请改为把它移走保存，再用 clairmap key import 导入那份数据的主密钥备份",
                    master_key.display()
                ))
            }
            RuntimeError::RegistryLost { data_dir, .. } => CommandError::new(
                ErrorCode::Integrity,
                message,
            )
            .with_hint(format!(
                "从备份恢复 global.db（备份时要连同它旁边的 global.db-wal 一起复制，或在 clairmap 完全退出后复制）；\
                 确认这些项目目录可以丢弃时，先移走 {} 下的 projects 目录再重新运行。运行 clairmap doctor 查看详情",
                data_dir.display()
            )),
            RuntimeError::DefaultProjectStuck { .. } => CommandError::new(ErrorCode::Conflict, message)
                .with_hint(
                    "关闭占用该项目目录的程序（杀毒软件、索引服务、资源管理器）后重新运行，下次运行会自动重试回滚；\
                     运行 clairmap doctor 查看详情",
                ),
        }
    }
}

/// 已加载的全局状态。需要状态的命令共享它（经 `Arc`）。
#[derive(Debug)]
pub(crate) struct Runtime {
    /// 两个目录的位置。
    pub(crate) locations: Locations,
    /// 主密钥：派生全局库密钥，包裹项目密钥与设备私钥。
    pub(crate) master: MasterKey,
    /// 本机的设备身份。共享给项目会话作检查点的签名者（[`Runtime::checkpoint_signer`]），私钥不出 `keystore`。
    pub(crate) client: Arc<ClientIdentity>,
    /// 全局库（已迁移、已做启动恢复）。
    pub(crate) global: Db,
    /// 事件的入口。
    pub(crate) via: Via,
    /// 加载时的默认项目的 ID。默认项目转正（`project set`）后会有新的默认项目，这个字段不更新；
    /// 需要“现在的默认项目”时查注册表（`project::find_default_project`、`project::current`）。
    pub(crate) default_project_id: String,
    pub(crate) project_advice: Mutex<Vec<CommandAdvice>>,
    /// 这次加载做了哪些初始化步骤。
    steps: Vec<InitStepResult>,
    /// 启动恢复处理的项目个数。
    recovered_projects: u32,
    /// 这次加载新建了主密钥、而密钥目录在不能限制访问的位置上时的提醒（`init` 报告的 `warnings`）。
    warnings: Vec<LocationWarning>,
}

impl Runtime {
    /// 项目生命周期操作需要的环境。可写的项目会话由此带上检查点的签名能力（LOG-002）。
    pub(crate) fn project_env(&self) -> ProjectEnv<'_> {
        ProjectEnv {
            global: &self.global,
            master: &self.master,
            client_id: self.client.client_id(),
            data_dir: &self.locations.data_dir.path,
            via: self.via,
            signer: Some(self.checkpoint_signer()),
            advice: Some(&self.project_advice),
        }
    }

    /// 审计检查点的签名能力（LOG-002，ADR-0033 第 4 节）：只能取设备签名公钥的指纹、对消息签名，拿不到私钥。
    pub(crate) fn checkpoint_signer(&self) -> Arc<dyn CheckpointSigner> {
        Arc::clone(&self.client) as Arc<dyn CheckpointSigner>
    }

    /// `init` 命令的输出：这次加载的各步骤结果。
    pub(crate) fn report(&self) -> InitReport {
        let location = |dir: &ResolvedDir| LocationInfo {
            path: dir.path.display().to_string(),
            source: dir.source,
            exists: exists(&dir.path),
        };
        let master_key = self.locations.master_key_path();
        InitReport {
            changed: self.recovered_projects > 0
                || self.steps.iter().any(|result| step_changed(result.status)),
            key_dir: location(&self.locations.key_dir),
            master_key: FileInfo {
                path: master_key.display().to_string(),
                exists: exists(&master_key),
            },
            data_dir: location(&self.locations.data_dir),
            client_id: self.client.client_id().to_string(),
            default_project_id: self.default_project_id.clone(),
            steps: self.steps.clone(),
            recovered_projects: self.recovered_projects,
            warnings: self.warnings.clone(),
        }
    }

    /// `client info` 的输出：客户端 ID 与公钥，不含任何私钥（PLT-006）。
    pub(crate) fn client_info(&self) -> ClientInfo {
        ClientInfo {
            client_id: self.client.client_id().to_string(),
            created_at: self.client.created_at().to_string(),
            suite: CipherSuite::StdV1,
            fingerprint: self.client.fingerprint().to_string(),
            signing_public_key: BASE64_STANDARD.encode(self.client.signing_public_key()),
            agreement_public_key: BASE64_STANDARD.encode(self.client.agreement_public_key()),
        }
    }

    /// 测试：每条审计链（`global` 与每个已登记项目的 ID）上的事件数；任何一条链断裂都 panic。
    /// 删除项目会让它的项目链连同目录一起消失，所以“某个写命令增加了事件”要逐条链比较，不能只看总数。
    #[cfg(test)]
    pub(crate) fn audit_chain_counts(&self) -> Vec<(String, u64)> {
        use crate::modules::audit::{ChainVerdict, verify_chain};
        let count = |db: &Db| match verify_chain(db).expect("校验审计链") {
            ChainVerdict::Intact { events, .. } => events,
            ChainVerdict::Broken(found) => panic!("审计链断裂：{found:?}"),
        };
        let mut counts = vec![("global".to_string(), count(&self.global))];
        let entries = self
            .global
            .read(|view| Ok(project::registry_entries(view)?.unwrap_or_default()))
            .expect("读注册表");
        for entry in entries {
            if matches!(
                entry.state,
                project::ProjectState::Active | project::ProjectState::Archived
            ) {
                let db =
                    project::open_project_db(&self.project_env(), &entry.id).expect("打开项目库");
                counts.push((entry.id, count(&db)));
            }
        }
        counts
    }

    /// 测试：全部审计链（全局链与每个已登记项目的链）上的事件总数；任何一条链断裂都 panic。
    #[cfg(test)]
    pub(crate) fn audit_event_total(&self) -> u64 {
        use crate::modules::audit::{ChainVerdict, verify_chain};
        let count = |db: &Db| match verify_chain(db).expect("校验审计链") {
            ChainVerdict::Intact { events, .. } => events,
            ChainVerdict::Broken(found) => panic!("审计链断裂：{found:?}"),
        };
        let mut total = count(&self.global);
        let entries = self
            .global
            .read(|view| Ok(project::registry_entries(view)?.unwrap_or_default()))
            .expect("读注册表");
        for entry in entries {
            if matches!(
                entry.state,
                project::ProjectState::Active | project::ProjectState::Archived
            ) {
                let db =
                    project::open_project_db(&self.project_env(), &entry.id).expect("打开项目库");
                total += count(&db);
            }
        }
        total
    }
}

/// 打开全局库：密钥由主密钥派生，迁移 `aud`（最前）与 `prj`。
/// 已初始化的位置只读访问注册表，不恢复项目、不应用迁移、不补记事件。
pub(crate) fn open_search_registry(
    locations: &Locations,
) -> Result<(MasterKey, crate::infra::db::ReadOnlyDb), RuntimeError> {
    let master = key_dir::load_master(locations)?;
    let db = crate::infra::db::ReadOnlyDb::open(
        &locations.data_dir.path.join(GLOBAL_DB_FILE),
        &master.global_db_key(),
        DbKind::Global,
    )?;
    Ok((master, db))
}

pub(crate) fn open_global_db(
    data_dir: &Path,
    master: &MasterKey,
    client_id: &str,
    via: Via,
    existing: bool,
) -> Result<Db, DbError> {
    let key = master.global_db_key();
    let modules = project::global_db_modules();
    Db::open(
        &data_dir.join(GLOBAL_DB_FILE),
        &key,
        OpenOptions::new(DbKind::Global, client_id)
            .via(via)
            .existing(existing),
        Arc::new(SqlAuditor::new()),
        &modules,
    )
}

/// 主密钥或客户端记录读不出来时的说法，和加载运行时给的一样。只看文件在不在，不初始化、不碰全局库；
/// 已有全局库的数据目录才用得着。
pub(crate) fn identity_error(locations: &Locations, error: KeyError) -> RuntimeError {
    let data_dir = &locations.data_dir.path;
    let master_key = locations.master_key_path();
    let client_record = data_dir.join(CLIENT_RECORD_FILE);
    if !exists(&master_key) {
        RuntimeError::MasterKeyLost {
            master_key,
            data_dir: data_dir.clone(),
        }
    } else if !exists(&client_record) {
        RuntimeError::ClientRecordLost {
            client_record,
            data_dir: data_dir.clone(),
            global_db_missing: false,
        }
    } else {
        error.into()
    }
}

/// 全局库这次升级了：旧版程序从此打不开整个数据目录，写明退回去要用哪份备份。
fn global_upgrade_advice(global: &Db, via: Via) -> Vec<CommandAdvice> {
    if !global.upgraded() {
        return Vec::new();
    }
    let place = match global.rollback_backup(&project::global_db_modules()) {
        Some(backup) if via != Via::Mcp => backup.display().to_string(),
        _ => "它在数据目录的 backups 文件夹里".to_owned(),
    };
    vec![CommandAdvice::new(
        "data.upgraded",
        format!(
            "全局库已升级，旧版程序以后打不开这个数据目录。旧版窗口还开着的话，请关掉，换新版再打开。要退回旧版，全局库用升级前的这份备份：{place}"
        ),
    )]
}

/// 加载全局状态；缺什么就补什么（见模块文档）。返回运行时与要提示用户的消息。
pub(crate) fn open(
    locations: &Locations,
    via: Via,
) -> Result<(Runtime, Vec<String>), RuntimeError> {
    let data_dir = &locations.data_dir.path;
    // 有待办标记说明上次初始化没有最终成功（或还有一次性的提示、`init` 事件没处理）：走慢路径补完。
    let ready = exists(&locations.master_key_path())
        && exists(&data_dir.join(CLIENT_RECORD_FILE))
        && exists(&data_dir.join(GLOBAL_DB_FILE))
        && !exists(&data_dir.join(INIT_PENDING_FILE));
    // 快路径升级了全局库又转到慢路径的，提示也要带过去。
    let mut upgrades = Vec::new();
    if ready && let Some(runtime) = fast_open(locations, via, &mut upgrades)? {
        return Ok((runtime, Vec::new()));
    }
    slow_open(locations, via, upgrades)
}

fn step(step: InitStep, status: InitStatus) -> InitStepResult {
    InitStepResult { step, status }
}

/// 各 worker 可执行文件的文件名（不含路径；Windows 上带 `.exe`）：WER 排除登记、机器级转储配置的读取都按它（规范第 3.6、15.1 节）。
/// 切片 3 只有一个，由 [`crate::infra::sandbox::worker_file_name`] 给出（与启动时用的文件名同一处来源）。
pub(crate) fn worker_exe_names() -> Vec<String> {
    vec![crate::infra::sandbox::worker_file_name()]
}

/// 当前用户的 WER 排除登记（规范第 15.1 节）。生产代码是 [`SystemWer`]（平台层，只写 `HKCU`）；测试注入假的，
/// 不改动本机注册表。
pub(crate) trait WerRegistry {
    /// 登记（幂等）。非 Windows 返回 `Ok(Skipped)`。
    fn register(&self, names: &[&str]) -> io::Result<clairmap_platform::sandbox::RegisterOutcome>;
    /// 读回：每个文件名一项，登记存在为 `true`。
    fn status(&self, names: &[&str]) -> io::Result<Vec<(String, bool)>>;
    /// 撤销，返回实际撤销的个数（本来就没有的不算错误）。
    fn unregister(&self, names: &[&str]) -> io::Result<usize>;
}

/// 真实的 WER 排除登记：平台层的 `register_wer_exclusion`、`wer_exclusion_status`、`unregister_wer_exclusion`。
#[cfg_attr(
    test,
    allow(
        dead_code,
        reason = "测试构建用线程内的模拟登记表；Windows 上的测试不碰真实注册表"
    )
)]
pub(crate) struct SystemWer;

impl WerRegistry for SystemWer {
    fn register(&self, names: &[&str]) -> io::Result<clairmap_platform::sandbox::RegisterOutcome> {
        clairmap_platform::sandbox::register_wer_exclusion(names)
    }

    fn status(&self, names: &[&str]) -> io::Result<Vec<(String, bool)>> {
        clairmap_platform::sandbox::wer_exclusion_status(names)
    }

    fn unregister(&self, names: &[&str]) -> io::Result<usize> {
        clairmap_platform::sandbox::unregister_wer_exclusion(names)
    }
}

/// 初始化用的 WER 排除登记：生产构建是 [`SystemWer`]；测试构建是线程内的模拟登记表（`test_support::ThreadWer`），
/// 测试不写本机注册表（真实登记的往返由平台层自己的测试覆盖）。
#[cfg(not(test))]
fn wer_registry() -> SystemWer {
    SystemWer
}

#[cfg(test)]
fn wer_registry() -> test_support::ThreadWer {
    test_support::ThreadWer
}

/// `init` 的 `wer_exclusion` 一步（规范第 15.1 节）：为当前用户登记每个 worker 可执行文件名，再读回核对。
///
/// - 全部新写 `created`，原已全部登记 `existing`，补齐了缺的 `repaired`，非 Windows `skipped`；
/// - 登记失败，或读回失败、读回仍有缺失：`failed`。不让 `init` 失败，其余步骤照常；之后的消费运行开始时会再补一次。
pub(crate) fn wer_exclusion_step(registry: &dyn WerRegistry) -> InitStatus {
    use clairmap_platform::sandbox::RegisterOutcome;
    let names = worker_exe_names();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let status = match registry.register(&names) {
        Err(_) => return InitStatus::Failed,
        Ok(RegisterOutcome::Skipped) => return InitStatus::Skipped,
        Ok(RegisterOutcome::Created) => InitStatus::Created,
        Ok(RegisterOutcome::Exists) => InitStatus::Existing,
        Ok(RegisterOutcome::Repaired) => InitStatus::Repaired,
    };
    match registry.status(&names) {
        Ok(found)
            if found.len() == names.len()
                && names
                    .iter()
                    .all(|name| found.iter().any(|(got, present)| got == name && *present)) =>
        {
            status
        }
        _ => InitStatus::Failed,
    }
}

/// 卸载时撤销当前用户的 WER 排除登记（规范第 15.1 节“卸载撤销”）：对每个 worker 文件名撤销，返回实际撤销的个数。
/// 产品里还没有卸载命令（安装包的卸载步骤随 PLT-014），这里先保证撤销可用并有测试。
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "还没有卸载命令：安装包的卸载步骤随 PLT-014 接上")
)]
pub(crate) fn revoke_wer_exclusion(registry: &dyn WerRegistry) -> io::Result<usize> {
    let names = worker_exe_names();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    registry.unregister(&names)
}

/// `runtime` 子目录的授权（规范第 3.3 节）：读回与授予。生产代码是 [`SystemRuntimeAcl`]（平台层）；测试注入假的，
/// 不改动真实的访问控制。
pub(crate) trait RuntimeDirAcl {
    /// 读回 `runtime_dir` 的授权（只读）。
    fn status(&self, runtime_dir: &Path) -> clairmap_platform::sandbox::RuntimeDirStatus;
    /// 给 `runtime_dir` 自己授读权限（不动上级目录，不撤销已有条目）。
    fn grant(&self, runtime_dir: &Path) -> io::Result<()>;
}

/// 真实的 `runtime` 子目录授权：平台层的 `runtime_dir_status` 与 `grant_runtime_dir`，capability 名为
/// [`RUNTIME_CAPABILITY`](crate::infra::sandbox::RUNTIME_CAPABILITY)。
pub(crate) struct SystemRuntimeAcl;

impl RuntimeDirAcl for SystemRuntimeAcl {
    fn status(&self, runtime_dir: &Path) -> clairmap_platform::sandbox::RuntimeDirStatus {
        clairmap_platform::sandbox::runtime_dir_status(
            runtime_dir,
            crate::infra::sandbox::RUNTIME_CAPABILITY,
        )
    }

    fn grant(&self, runtime_dir: &Path) -> io::Result<()> {
        clairmap_platform::sandbox::grant_runtime_dir(
            runtime_dir,
            crate::infra::sandbox::RUNTIME_CAPABILITY,
        )
    }
}

/// 读回是否已经正确：运行时 capability 与限制 SID 之一都读得到（读回为真），且没有授在上级目录上（读回为假）。
/// 读不出来的项一律算不正确。
fn runtime_acl_correct(status: &clairmap_platform::sandbox::RuntimeDirStatus) -> bool {
    status.capability_read.is(&true)
        && status.restricted_read.is(&true)
        && status.granted_on_ancestor.is(&false)
}

/// `init` 的 `runtime_acl` 一步（规范第 3.3、15.1 节）：`windows` 为本平台是否 Windows，`runtime_dir` 为程序目录下的
/// `runtime` 子目录。
///
/// - 非 Windows，或 `runtime_dir` 不存在、不是普通目录（含符号链接、联接点）、里面没有 worker 可执行文件：`skipped`，
///   什么也不动（不建目录；缺 worker 由 `doctor` 的 `SANDBOX_WORKER_MISSING` 报）；
/// - 读回已经正确：`existing`，不调用授权；
/// - 否则只对 `runtime_dir` 自己调用授权，再读回：正确时原来两项读权限都没有记 `created`、原来有一项记 `repaired`；
///   授权失败、读回仍不正确（含授在上级目录这种授权修不了的情形）：`failed`。不让 `init` 失败。
pub(crate) fn runtime_acl_step(
    windows: bool,
    runtime_dir: &Path,
    acl: &dyn RuntimeDirAcl,
) -> InitStatus {
    if !windows {
        return InitStatus::Skipped;
    }
    let is_plain_dir = fs::symlink_metadata(runtime_dir).is_ok_and(|meta| meta.is_dir());
    let has_worker = worker_exe_names()
        .iter()
        .any(|name| fs::metadata(runtime_dir.join(name)).is_ok_and(|meta| meta.is_file()));
    if !(is_plain_dir && has_worker) {
        return InitStatus::Skipped;
    }
    let before = acl.status(runtime_dir);
    if runtime_acl_correct(&before) {
        return InitStatus::Existing;
    }
    if acl.grant(runtime_dir).is_err() {
        return InitStatus::Failed;
    }
    if !runtime_acl_correct(&acl.status(runtime_dir)) {
        return InitStatus::Failed;
    }
    if before.capability_read.is(&true) || before.restricted_read.is(&true) {
        InitStatus::Repaired
    } else {
        InitStatus::Created
    }
}

/// 初始化用的 `runtime_acl` 一步：生产构建按当前可执行文件推出 `runtime` 子目录（取不到记 `skipped`），用
/// [`SystemRuntimeAcl`]；测试构建用线程内的模拟（`test_support::ThreadRuntimeAcl`），不碰真实的访问控制。
fn runtime_acl_init() -> InitStatus {
    let (windows, runtime_dir, acl) = runtime_acl_target();
    match runtime_dir {
        Some(runtime_dir) => runtime_acl_step(windows, &runtime_dir, &acl),
        None => InitStatus::Skipped,
    }
}

#[cfg(not(test))]
fn runtime_acl_target() -> (bool, Option<PathBuf>, SystemRuntimeAcl) {
    let runtime_dir = crate::infra::sandbox::install_dirs()
        .ok()
        .map(|dirs| dirs.runtime_dir);
    (cfg!(windows), runtime_dir, SystemRuntimeAcl)
}

#[cfg(test)]
fn runtime_acl_target() -> (bool, Option<PathBuf>, test_support::ThreadRuntimeAcl) {
    let (windows, runtime_dir) =
        test_support::with_fake_runtime_acl(|fake| (!fake.not_windows, fake.runtime_dir.clone()));
    (windows, runtime_dir, test_support::ThreadRuntimeAcl)
}

/// 初始化报告的 `changed`：有一步新建、恢复或修复过。`existing`、`skipped`、`failed` 都不算改动。
fn step_changed(status: InitStatus) -> bool {
    matches!(
        status,
        InitStatus::Created | InitStatus::Recovered | InitStatus::Repaired
    )
}

fn existing_steps() -> Vec<InitStepResult> {
    [
        InitStep::DataDir,
        InitStep::MasterKey,
        InitStep::ClientRecord,
        InitStep::GlobalDatabase,
        InitStep::DefaultProject,
    ]
    .into_iter()
    .map(|name| step(name, InitStatus::Existing))
    .collect()
}

/// 快路径：三个文件都在，且已有可用的默认项目、没有待恢复的项目时直接加载；否则返回 `None`，由慢路径补齐。
fn fast_open(
    locations: &Locations,
    via: Via,
    upgrades: &mut Vec<CommandAdvice>,
) -> Result<Option<Runtime>, RuntimeError> {
    let data_dir = &locations.data_dir.path;
    let master = key_dir::load_master(locations)?;
    let client = load_client(data_dir, &master)?;
    let global = match open_global_db(data_dir, &master, client.client_id(), via, true) {
        // 慢路径会看项目还在不在，说清是登记表丢了。
        Err(DbError::Migration(MigrationError::Empty)) => return Ok(None),
        opened => opened?,
    };
    *upgrades = global_upgrade_advice(&global, via);
    if project::has_pending(&global)? {
        return Ok(None);
    }
    let Some(default_project_id) = project::find_default_project(&global)? else {
        return Ok(None);
    };
    Ok(Some(Runtime {
        locations: locations.clone(),
        master,
        client: Arc::new(client),
        global,
        via,
        steps: existing_steps(),
        default_project_id,
        recovered_projects: 0,
        warnings: Vec::new(),
        project_advice: Mutex::new(std::mem::take(upgrades)),
    }))
}

/// 初始化的待办标记（`.init-pending`）：几次运行里新建了什么、还没有记 `init` 事件与提示。只含布尔值，没有秘密。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
struct InitPending {
    #[serde(default)]
    master_key_created: bool,
    #[serde(default)]
    client_created: bool,
    #[serde(default)]
    global_db_created: bool,
}

impl InitPending {
    fn is_empty(self) -> bool {
        self == Self::default()
    }

    /// 读标记；没有或读不懂（被改动）都当作没有待办——标记只影响提示与事件，不影响数据。
    fn load(data_dir: &Path) -> Self {
        fs::read(data_dir.join(INIT_PENDING_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// 尽力写盘。写不了（磁盘满等）不让初始化失败：内存里的状态仍会在本次成功时用上（提示与事件照常处理），
    /// 只是这次之后的崩溃就记不住了。
    fn save(self, data_dir: &Path) {
        if let Ok(bytes) = serde_json::to_vec(&self) {
            let _ = write_atomic(&data_dir.join(INIT_PENDING_FILE), &bytes);
        }
    }

    /// 初始化最终成功后删掉标记。
    fn clear(data_dir: &Path) {
        let _ = fs::remove_file(data_dir.join(INIT_PENDING_FILE));
    }
}

#[cfg(test)]
std::thread_local! {
    static FAIL_AFTER_GLOBAL_DB: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 测试：让**下一次**慢路径在全局库打开之后失败（模拟初始化中途崩溃或磁盘故障），只对当前线程生效一次。
/// 此时主密钥、客户端记录与全局库都已建好，默认项目、`init` 事件与一次性提示还没有处理。
#[cfg(test)]
pub(crate) fn fail_next_open_after_global_db() {
    FAIL_AFTER_GLOBAL_DB.with(|flag| flag.set(true));
}

/// 项目注册表丢失的保护（RUN-05）：`projects/` 下已有项目目录，却没有任何项目登记。
fn refuse_if_registry_lost(data_dir: &Path) -> Result<(), RuntimeError> {
    let dirs = project::project_dirs_on_disk(data_dir).map_err(|source| RuntimeError::Io {
        path: data_dir.join(project::PROJECTS_DIR),
        source,
    })?;
    if dirs.is_empty() {
        Ok(())
    } else {
        Err(RuntimeError::RegistryLost {
            data_dir: data_dir.to_path_buf(),
            projects: dirs.len(),
        })
    }
}

/// 启动恢复里没能处理完的项目与未截断的 WAL 给用户的提示。只含项目 ID、路径与原因，不含名称。
fn recovery_notices(recovery: &RecoveryReport) -> Vec<String> {
    let mut notices: Vec<String> = recovery
        .failed
        .iter()
        .map(|failure| {
            // 删除失败的说明自己就带着“删除没有做完”与密钥是否已销毁；创建回滚失败的说明只有文件操作的原因，补上前因。
            let context = if failure.deleting {
                ""
            } else {
                "上次的创建被中断，回滚时："
            };
            format!(
                "项目 {}：{context}{}。该项目暂时不可用，其他项目与命令不受影响；\
                 下次运行需要数据的命令时会自动重试，运行 clairmap doctor 可以查看详情。",
                failure.id, failure.message
            )
        })
        .collect();
    if recovery.wal_not_truncated {
        notices.push(wal_notice());
    }
    notices
}

/// 删除项目之后全局库的 WAL 没能截断的提示（别的进程占着数据库）。
pub(crate) fn wal_notice() -> String {
    "项目已删除，但全局库的预写日志（global.db-wal）暂时没能截断：另一个进程正占用数据库，\
     被删项目的名称等内容可能还留在这个文件的旧页里。占用解除后再运行任意需要数据的命令，关闭数据库时会自动再截断一次。"
        .to_string()
}

/// 慢路径：在生命周期锁内逐步补齐。
fn slow_open(
    locations: &Locations,
    via: Via,
    mut upgrades: Vec<CommandAdvice>,
) -> Result<(Runtime, Vec<String>), RuntimeError> {
    let data_dir = &locations.data_dir.path;
    let master_path = locations.master_key_path();
    let mut notices = Vec::new();
    // 本次新建主密钥时平台层交回的密钥目录判定；主密钥是前几次没做完的运行建的，到提醒时再判一次。
    let mut created_access = None;

    // 1. 数据目录与生命周期锁。
    let data_dir_existed = exists(data_dir);
    fs::create_dir_all(data_dir).map_err(|source| RuntimeError::Io {
        path: data_dir.clone(),
        source,
    })?;
    let lock = LifecycleLock::acquire(data_dir, LOCK_TIMEOUT)?;
    // 前几次没做完的运行留下的待办（提示与 `init` 事件），本次的新建继续往里加。
    let mut pending = InitPending::load(data_dir);

    // 2. 主密钥（锁内重新判断：另一个进程可能刚刚建好）。
    //    两个目录重合或互相包含只警告（PLT-007）：数据目录里程序自己建的条目（刚建的锁文件等）不算密钥目录里的“无关文件”。
    let (master, master_status) = if exists(&master_path) {
        match key_dir::load_master(locations) {
            Ok(master) => (master, InitStatus::Existing),
            // master.key 内容不完整、又没有任何数据依赖它：上次创建被中断，没有备份可找，给专门的提示。
            Err(KeyError::Format { reason, .. }) if !data_present(data_dir) => {
                return Err(RuntimeError::MasterKeyUnfinished {
                    master_key: master_path,
                    reason,
                });
            }
            Err(error) => return Err(error.into()),
        }
    } else if data_present(data_dir) {
        return Err(RuntimeError::MasterKeyLost {
            master_key: master_path,
            data_dir: data_dir.clone(),
        });
    } else {
        match key_dir::create_master(locations) {
            Ok((master, access)) => {
                // 创建之后立刻记下：之后任何一步失败，提示与 init 事件都等到最终成功时补上。
                pending.master_key_created = true;
                pending.save(data_dir);
                created_access = Some(access);
                (master, InitStatus::Created)
            }
            // 另一个进程用同一个密钥目录抢先建好了：读取它，不覆盖。
            Err(KeyError::AlreadyExists { .. }) => {
                (key_dir::load_master(locations)?, InitStatus::Existing)
            }
            Err(error) => return Err(error.into()),
        }
    };

    // 3. 客户端记录。数据目录里已有全局库或项目目录而 client.json 不见了，是设备身份丢了（正常的初始化顺序是先建 client.json、
    //    后建全局库与项目）：拒绝，不悄悄换一个新身份（见 `RuntimeError::ClientRecordLost`）。`projects` 列不出来时同样拒绝
    //    （看不清就不换身份）；`projects` 不是目录或是空目录不算项目数据。
    let client_path = data_dir.join(CLIENT_RECORD_FILE);
    let global_db_exists = exists(&data_dir.join(GLOBAL_DB_FILE));
    let (client, client_status) = if exists(&client_path) {
        (load_client(data_dir, &master)?, InitStatus::Existing)
    } else if global_db_exists
        || project::project_dirs_on_disk(data_dir).map_or(true, |dirs| !dirs.is_empty())
    {
        return Err(RuntimeError::ClientRecordLost {
            client_record: client_path,
            data_dir: data_dir.clone(),
            global_db_missing: !global_db_exists,
        });
    } else {
        match create_client(data_dir, &master) {
            Ok(client) => {
                pending.client_created = true;
                pending.save(data_dir);
                (client, InitStatus::Created)
            }
            Err(KeyError::AlreadyExists { .. }) => {
                (load_client(data_dir, &master)?, InitStatus::Existing)
            }
            Err(error) => return Err(error.into()),
        }
    };

    // 4. 全局库。
    let global_existed = exists(&data_dir.join(GLOBAL_DB_FILE));
    if !global_existed {
        // 全局库不存在，而 projects/ 下已有项目目录：注册表丢了，不新建（建了也认领不回那些项目）。
        refuse_if_registry_lost(data_dir)?;
        // 在打开之前记下“要新建全局库”：创建文件之后、迁移完成之前失败，下次运行看到的就是“已存在”了。
        pending.global_db_created = true;
        pending.save(data_dir);
    }
    // 初始化过的数据目录里总有默认项目：有项目目录而全局库是空的，是登记表丢了。
    let has_projects =
        project::project_dirs_on_disk(data_dir).map_or(true, |dirs| !dirs.is_empty());
    let global = open_global_db(
        data_dir,
        &master,
        client.client_id(),
        via,
        global_existed && has_projects,
    )
    .map_err(|error| match error {
        DbError::Migration(MigrationError::Empty) => refuse_if_registry_lost(data_dir)
            .err()
            .unwrap_or(RuntimeError::Db(error)),
        error => error.into(),
    })?;
    upgrades.extend(global_upgrade_advice(&global, via));
    let global_status = if global_existed {
        InitStatus::Existing
    } else {
        InitStatus::Created
    };
    // 全局库在、却一个项目登记都没有（空库，如只拷了 global.db 而没带 -wal）：同样拒绝。
    if project::registry_is_empty(&global)? {
        refuse_if_registry_lost(data_dir)?;
    }

    #[cfg(test)]
    if FAIL_AFTER_GLOBAL_DB.with(std::cell::Cell::take) {
        return Err(RuntimeError::Io {
            path: data_dir.clone(),
            source: io::Error::other("测试注入的故障"),
        });
    }

    // 5、6. 启动恢复与默认项目。
    let env = ProjectEnv {
        global: &global,
        master: &master,
        client_id: client.client_id(),
        data_dir,
        via,
        // 启动恢复与默认项目不打开可写的项目会话，不需要签名能力
        signer: None,
        advice: None,
    };
    let recovery: RecoveryReport = project::recover_pending(&env, &lock)?;
    notices.extend(recovery_notices(&recovery));
    let default = match project::ensure_default_project(&env, &lock) {
        Ok(default) => default,
        // 默认项目自己没能回滚：把失败的原因带进错误（提示在错误路径上不会被取走）。
        Err(ProjectError::Pending { id, .. }) => {
            let reason = recovery
                .failed
                .iter()
                .find(|failure| failure.id == id)
                .map_or_else(
                    || "另一个进程正在处理它".to_string(),
                    |failure| failure.message.clone(),
                );
            return Err(RuntimeError::DefaultProjectStuck { id, reason });
        }
        Err(error) => return Err(error.into()),
    };
    let default_status = match &default {
        DefaultProject::Existing(_) => InitStatus::Existing,
        DefaultProject::Created(_) if recovery.rolled_back > 0 => InitStatus::Recovered,
        DefaultProject::Created(_) => InitStatus::Created,
    };
    let default_project_id = default.id().to_string();

    // 7. 审计与一次性提示：到这里初始化最终成功了。前几次没做完的运行新建的东西也算在内，事件恰好一条。
    let mut warnings = Vec::new();
    if !pending.is_empty() {
        let detail = AuditDetail::new()
            .flag("master_key_created", pending.master_key_created)
            .flag("client_created", pending.client_created)
            .flag("global_db_created", pending.global_db_created);
        global
            .write(
                OpSpec::new(AuditAction::Init, via)
                    .target(client.client_id())
                    .detail(detail),
                |_tx| Ok::<(), std::convert::Infallible>(()),
            )
            .map_err(DbError::from)?;
        if pending.master_key_created {
            notices.insert(0, master_key_notice(&master_path));
            // 密钥目录在不能限制访问的位置上：紧接着提醒一次，同一条进 init 报告（ADR-0033 的补充，2026-12-02）。
            let key_dir = &locations.key_dir.path;
            let access = created_access.unwrap_or_else(|| unrestricted::access_of(key_dir));
            if let Some(warning) = unrestricted::key_dir_warning(key_dir, access) {
                notices.insert(1, unrestricted::notice(&warning));
                warnings.push(warning);
            }
            notices.extend(key_dir::overlap_notice(locations));
        }
    }
    // 标记在事件提交之后才删：事件没记上就保留标记，下次运行补记。
    if exists(&data_dir.join(INIT_PENDING_FILE)) {
        InitPending::clear(data_dir);
    }
    drop(lock);

    let steps = vec![
        step(
            InitStep::DataDir,
            if data_dir_existed {
                InitStatus::Existing
            } else {
                InitStatus::Created
            },
        ),
        step(InitStep::MasterKey, master_status),
        step(InitStep::ClientRecord, client_status),
        step(InitStep::GlobalDatabase, global_status),
        step(InitStep::DefaultProject, default_status),
        // 8. WER 排除登记：在生命周期锁之外做（与数据无关），失败不影响初始化。
        step(InitStep::WerExclusion, wer_exclusion_step(&wer_registry())),
        // 9. runtime 子目录的授权：同样在锁外做，失败不影响初始化。
        step(InitStep::RuntimeAcl, runtime_acl_init()),
    ];
    let runtime = Runtime {
        locations: locations.clone(),
        master,
        client: Arc::new(client),
        global,
        via,
        default_project_id,
        steps,
        recovered_projects: recovery.total(),
        warnings,
        project_advice: Mutex::new(upgrades),
    };
    Ok((runtime, notices))
}

/// `init` 的入口：与 [`open`] 相同，另外做两件只有 `init` 才做的事（其他命令遇到同样的问题只报错，建议里指向 `clairmap init`）：
///
/// 1. 已有的 `master.key` 所在的密钥目录权限有 `Error` 级问题、且收紧即可修复时（常见于把备份的 `master.key` 移进来，
///    文件带着原来的授权），先**只收紧、绝不放宽**，再重新检查；成功就在报告里把“主密钥”一步记为 `repaired`，并给一次性提示。
///    收紧解决不了的问题（属主不对、符号链接……）原样交给后面的读取去报错；密钥目录在不能限制访问的位置上时
///    检查不看权限，这里什么也不动；
///    目录里有本程序不认识的条目时不动手（收紧会改动它们），报 `UnrelatedFiles`。
/// 2. 密钥目录与数据目录重合或互相包含时，无论是否刚建好主密钥都给一次警告（PLT-007：警告而不是拒绝）。
pub(crate) fn open_for_init(
    locations: &Locations,
    via: Via,
) -> Result<(Runtime, Vec<String>), RuntimeError> {
    let repaired = key_dir::repair(locations)?;
    let (mut runtime, mut notices) = open(locations, via)?;
    if repaired {
        for result in &mut runtime.steps {
            if result.step == InitStep::MasterKey && result.status == InitStatus::Existing {
                result.status = InitStatus::Repaired;
            }
        }
        notices.insert(0, key_dir::repaired_notice(locations));
    }
    // 快路径没有做 WER 排除登记：显式的 `init` 每次都做（规范第 15.1 节）。
    if !runtime
        .steps
        .iter()
        .any(|result| result.step == InitStep::WerExclusion)
    {
        runtime.steps.push(step(
            InitStep::WerExclusion,
            wer_exclusion_step(&wer_registry()),
        ));
    }
    // 同理，快路径也没有做 runtime 子目录的授权（规范第 3.3、15.1 节）：显式的 `init` 每次都做，排在 WER 一步之后。
    if !runtime
        .steps
        .iter()
        .any(|result| result.step == InitStep::RuntimeAcl)
    {
        runtime
            .steps
            .push(step(InitStep::RuntimeAcl, runtime_acl_init()));
    }
    if let Some(notice) = key_dir::overlap_notice(locations)
        && !notices.contains(&notice)
    {
        notices.push(notice);
    }
    Ok((runtime, notices))
}

/// 新建主密钥后的一次性提示：位置与备份建议。不含密钥内容。
fn master_key_notice(master_key: &Path) -> String {
    format!(
        "已生成主密钥文件：{}\n\
         它是解开全部数据的唯一钥匙，只此一份：请立即复制到与数据目录分离的安全位置（如加密的 U 盘）妥善备份。\n\
         丢失后数据无法恢复；泄露则数据可被他人读取。",
        master_key.display()
    )
}

#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;
