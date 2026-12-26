//! 项目的创建与删除：两阶段、启动恢复（ADR-0027 第 10 条、ADR-0028 第 4 条；PRJ-001）。
//!
//! # 创建（默认项目与正式项目走同一条路径）
//!
//! 1. **第一阶段**（global.db，一个事务）：登记一行 `creating`（正式项目同时写入属性、别名与标签），记一条 `project_create` 事件（`phase = begin`）；
//! 2. 文件：建项目目录 `projects/<ID>/`、`project.key`、`project.db`（打开即迁移），并在**项目链**记一条 `project_create`；
//! 3. **第二阶段**（global.db，一个事务）：`creating → active`，记一条 `project_create` 事件（`phase = done`）。
//!
//! 任何一步失败，或进程在中途崩溃，注册表里就留着一行 `creating`：启动恢复删目录、删行，并在**同一个事务**里记一条
//! `failure` 事件（`phase = failed`，`error_class` 为 `create_failed` 或 `interrupted`）。
//!
//! # 删除（第二阶段）
//!
//! [`delete_project`] 的第一阶段（一个事务）：默认项目拒绝（`denied`），其余把行置为 `deleting` 并记 `begin` 事件，
//! **同时把删除之前测得的规模（对象、文件、字节）与文件清单摘要存进这一行**；
//! 然后 [`finish_delete`] 做完剩下的：先删 `project.key`（DEK 随之失去，密文立即不可解），再删目录，
//! 清理 global.db 的迁移前备份（它含项目名称），最后在一个事务里删注册行、写销毁记录
//! （只含项目 ID、时间、计数、清单摘要与名称摘要，LOG-008）并记 `project_delete` 事件（`phase = done`），
//! 事务提交之后把 global.db 的 WAL 截断（被删项目名称的旧页不留在 `-wal` 里，SEC-011）。
//! 启动恢复对 `deleting` 的项目调用同一个函数，所以删除不会半途而废；重做时销毁记录用第一阶段存下的测量值，
//! 不在已经残缺的目录上重新测量。
//!
//! # 启动恢复不让一个项目拖垮全部命令
//!
//! [`recover_pending`] 逐个项目处理，**一个项目的恢复失败不是整个运行时的失败**：失败的项目留在原来的 `creating` / `deleting`，
//! 记入 [`RecoveryReport::failed`]（路径与原因，不含名称），其余项目与全局命令照常；下次运行继续重试。
//! 针对失败项目的命令得到明确的 [`ProjectError::Pending`]。
//!
//! 全部生命周期操作都要持有 [`LifecycleLock`]：调用方传入锁的引用，证明没有别的进程在同时处理项目，
//! 这也是“`creating` 的项目一定是崩溃留下的”这一判断的依据。

use std::cell::RefCell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::cli::CommandAdvice;
use sha2::{Digest, Sha256};

use super::error::ProjectError;
use super::lock::LifecycleLock;
use super::names::NAME_DIGEST_DOMAIN;
use super::record::{Attrs, ValidNew};
use super::{
    DestroyedRecord, OBJECTS_DIR, PROJECT_DB_FILE, ProjectState, RegistryEntry, project_dir, store,
};
use crate::infra::crypto::keystore::{
    MasterKey, PROJECT_KEY_FILE, ProjectKeys, create_project_keys, open_project_keys,
};
use crate::infra::db::{
    AuditDetail, Db, DbKind, OpSpec, OpenOptions, ReadOnlyDb, hex_lower, now_unix_ms,
    project_has_live_ops, remove_migration_backups, rfc3339_utc_ms,
};
use crate::infra::ids::{is_uuid_v7, uuid_v7};
use crate::modules::audit::{CheckpointSigner, SqlAuditor};
use crate::modules::project_db_modules;

/// 生命周期操作需要的环境：全局库、主密钥、本机身份与数据目录。
pub(crate) struct ProjectEnv<'a> {
    /// 已打开的全局库。
    pub(crate) global: &'a Db,
    /// 主密钥：包裹每个项目的 DEK。
    pub(crate) master: &'a MasterKey,
    /// 本机的客户端 ID。
    pub(crate) client_id: &'a str,
    /// 数据目录。
    pub(crate) data_dir: &'a Path,
    /// 事件的入口。
    pub(crate) via: Via,
    /// 审计检查点的签名能力（LOG-002）：可写的项目会话带上它，会话结束时项目链满阈值就补一个检查点；
    /// 为 `None` 时（启动恢复、测试）不补。只能签名、取公钥指纹，拿不到私钥。
    pub(crate) signer: Option<Arc<dyn CheckpointSigner>>,
    /// 打开项目库实际提交升级时，向命令回执报告一次。
    pub(crate) advice: Option<&'a std::sync::Mutex<Vec<clairmap_contracts::cli::CommandAdvice>>>,
}

/// 默认项目是新建的还是已有的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DefaultProject {
    /// 本次新建。
    Created(String),
    /// 已经存在，原样保留。
    Existing(String),
}

impl DefaultProject {
    /// 项目 ID。
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Created(id) | Self::Existing(id) => id,
        }
    }
}

/// 启动恢复里一个没能处理完的项目。`message` 是错误的 `Display`：只含路径、类别与写死的说明，不含名称。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecoveryFailure {
    /// 项目 ID。
    pub(crate) id: String,
    /// 它停在 `deleting`（否则是 `creating`）。
    pub(crate) deleting: bool,
    /// 失败的原因。
    pub(crate) message: String,
}

/// 启动恢复的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RecoveryReport {
    /// 回滚的 `creating` 项目个数。
    pub(crate) rolled_back: u32,
    /// 做完的 `deleting` 项目个数。
    pub(crate) deleted: u32,
    /// 没能处理完的项目：保持待恢复状态，下次运行重试。
    pub(crate) failed: Vec<RecoveryFailure>,
    /// 做完的删除里，global.db 的 WAL 没能截断（别的连接占着）：被删项目名称的旧页可能还在 `-wal` 里。
    pub(crate) wal_not_truncated: bool,
}

impl RecoveryReport {
    /// 处理完的项目总数（不含失败的）。
    pub(crate) fn total(&self) -> u32 {
        self.rolled_back + self.deleted
    }
}

/// 一次删除做完的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Deleted {
    /// 写入全局库的销毁记录。
    pub(crate) record: DestroyedRecord,
    /// global.db 的 WAL 是否已截断。`false` 表示别的连接占着、等满了超时仍没做完：旧页可能还留在 `-wal` 文件里，
    /// 库关闭时会再尽力截断一次；调用方应提示用户。
    pub(crate) wal_truncated: bool,
}

fn checked_dir(env: &ProjectEnv<'_>, project_id: &str) -> Result<PathBuf, ProjectError> {
    if !is_uuid_v7(project_id) {
        return Err(ProjectError::InvalidId);
    }
    Ok(project_dir(env.data_dir, project_id))
}

fn open_db_with_keys(
    env: &ProjectEnv<'_>,
    dir: &Path,
    keys: &ProjectKeys,
    project_id: &str,
) -> Result<Db, ProjectError> {
    open_db_with_timeout(env, dir, keys, project_id, None)
}

thread_local! {
    static UPGRADE_ADVICE: RefCell<Option<Vec<CommandAdvice>>> = const { RefCell::new(None) };
}

/// MCP 请求和后台导入共用运行时，升级回执随实际执行的请求或任务交付。
pub(crate) fn capture_upgrade_advice<T>(operation: impl FnOnce() -> T) -> (T, Vec<CommandAdvice>) {
    struct Restore(Option<Vec<CommandAdvice>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            UPGRADE_ADVICE.replace(self.0.take());
        }
    }
    let _restore = Restore(UPGRADE_ADVICE.replace(Some(Vec::new())));
    let result = operation();
    (result, UPGRADE_ADVICE.take().unwrap_or_default())
}

fn open_db_with_timeout(
    env: &ProjectEnv<'_>,
    dir: &Path,
    keys: &ProjectKeys,
    project_id: &str,
    busy_timeout: Option<std::time::Duration>,
) -> Result<Db, ProjectError> {
    let kind = DbKind::Project {
        project_id: project_id.to_string(),
    };
    let modules = project_db_modules(&kind);
    let key = keys.db_key();
    let mut options = OpenOptions::new(kind, env.client_id).via(env.via);
    if let Some(timeout) = busy_timeout {
        options = options.busy_timeout(timeout);
    }
    let db = Db::open(
        &dir.join(PROJECT_DB_FILE),
        &key,
        options,
        Arc::new(SqlAuditor::new()),
        &modules,
    )?;
    if let Some(advice) = env.advice
        && db.upgraded()
    {
        deliver(advice, upgrade_receipt(env.via, dir, project_id));
    }
    if let Some(advice) = env.advice
        && db.applied_migration(
            "ext",
            crate::modules::extract::MODEL_DICTIONARY_SOURCE_VERSION,
        )
        && let Ok(Some(receipt)) = db.read(|view| {
            crate::modules::extract::model_dictionary_upgrade_receipt(view, project_id)
        })
    {
        deliver(advice, receipt);
    }
    Ok(db)
}

fn deliver(advice: &std::sync::Mutex<Vec<CommandAdvice>>, receipt: CommandAdvice) {
    UPGRADE_ADVICE.with_borrow_mut(|current| {
        if let Some(current) = current {
            current.push(receipt);
        } else {
            advice
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(receipt);
        }
    });
}

/// 项目库刚升级：旧版程序从此打不开它，写明退回去要用哪份备份。MCP 客户端不给本机路径。
fn upgrade_receipt(via: Via, dir: &Path, project_id: &str) -> CommandAdvice {
    let backup = ReadOnlyDb::migration_backups(&dir.join(PROJECT_DB_FILE), || None)
        .into_iter()
        .find(|backup| !backup.partial);
    let place = match backup {
        _ if via == Via::Mcp => "它在项目目录的 backups 文件夹里".to_owned(),
        Some(backup) => backup.path.display().to_string(),
        None => format!("在 {} 里", dir.join("backups").display()),
    };
    CommandAdvice::new(
        "project.upgraded",
        format!(
            "项目库已升级，旧版程序以后打不开这个项目。要退回旧版，就用升级前的这份备份：{place}"
        ),
    )
    .with_param("project", project_id)
}

/// 打开一个项目的库：读 `project.key`、解出 DEK、派生项目库密钥，打开并（按需）迁移。
/// 项目 ID 必须是合法的 UUIDv7；`project.key` 属于别的项目或别的主密钥时报错（见 [`KeyError`](crate::infra::crypto::keystore::KeyError)）。
/// 密钥在函数返回时清零；要同时拿到密钥（对象存储、确定性 ID）用 [`open_project_parts`]。
// 只有测试使用：生产代码经项目会话（`open_session_for_write_as`、`open_session_for_read`）打开项目库
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn open_project_db(env: &ProjectEnv<'_>, project_id: &str) -> Result<Db, ProjectError> {
    open_project_parts(env, project_id).map(|(_, _, db)| db)
}

/// 同 [`open_project_parts`]，由调用方给出等待写锁的最长时间。
pub(super) fn open_project_parts_with_busy_timeout(
    env: &ProjectEnv<'_>,
    project_id: &str,
    busy_timeout: std::time::Duration,
) -> Result<(PathBuf, ProjectKeys, Db), ProjectError> {
    let dir = checked_dir(env, project_id)?;
    let keys = open_project_keys(env.master, &dir, project_id)?;
    let db = open_db_with_timeout(env, &dir, &keys, project_id, Some(busy_timeout))?;
    Ok((dir, keys, db))
}

/// 只读打开一个项目的库（`log query`、`log verify`，ADR-0033 第 3、4 节）：读 `project.key` 派生项目库密钥，
/// 以只读连接打开并核对库的身份。**不新建、不迁移、不做长操作的启动恢复、不写任何事件**。
/// 项目 ID 必须是合法的 UUIDv7；密钥与库的错误原样返回，由调用方归类。
pub(crate) fn open_project_db_read_only(
    env: &ProjectEnv<'_>,
    project_id: &str,
) -> Result<ReadOnlyDb, ProjectError> {
    open_project_db_inspect(env.master, env.data_dir, project_id)
}

/// 同 [`open_project_db_read_only`]，但只要主密钥与数据目录、不要已打开的全局库（`doctor` 用：它只读打开全局库，
/// 没有运行时）。同样不新建、不迁移、不做启动恢复、不写任何事件。
pub(crate) fn open_project_db_inspect(
    master: &MasterKey,
    data_dir: &Path,
    project_id: &str,
) -> Result<ReadOnlyDb, ProjectError> {
    Ok(open_project_db_inspect_with_keys(master, data_dir, project_id)?.0)
}

pub(crate) fn open_project_db_inspect_with_keys(
    master: &MasterKey,
    data_dir: &Path,
    project_id: &str,
) -> Result<(ReadOnlyDb, ProjectKeys), ProjectError> {
    if !is_uuid_v7(project_id) {
        return Err(ProjectError::InvalidId);
    }
    let dir = project_dir(data_dir, project_id);
    let keys = open_project_keys(master, &dir, project_id)?;
    let key = keys.db_key();
    let db = ReadOnlyDb::open(
        &dir.join(PROJECT_DB_FILE),
        &key,
        DbKind::Project {
            project_id: project_id.to_string(),
        },
    )?;
    Ok((db, keys))
}

/// 专用维护打开：拒绝新建项目库，不恢复非索引作业。
pub(super) fn open_search_parts(
    env: &ProjectEnv<'_>,
    project_id: &str,
) -> Result<(PathBuf, ProjectKeys, Db), ProjectError> {
    let dir = checked_dir(env, project_id)?;
    let keys = open_project_keys(env.master, &dir, project_id)?;
    let kind = DbKind::Project {
        project_id: project_id.to_string(),
    };
    let modules = project_db_modules(&kind);
    let db = Db::open(
        &dir.join(PROJECT_DB_FILE),
        &keys.db_key(),
        OpenOptions::new(kind, env.client_id)
            .via(env.via)
            .for_search_maintenance(),
        Arc::new(SqlAuditor::new()),
        &modules,
    )?;
    Ok((dir, keys, db))
}

/// 同 [`open_project_db`]，同时交出项目目录与项目密钥集合（`ProjectSession` 用）。
pub(super) fn open_project_parts(
    env: &ProjectEnv<'_>,
    project_id: &str,
) -> Result<(PathBuf, ProjectKeys, Db), ProjectError> {
    let dir = checked_dir(env, project_id)?;
    let keys = open_project_keys(env.master, &dir, project_id)?;
    let db = open_db_with_keys(env, &dir, &keys, project_id)?;
    Ok((dir, keys, db))
}

/// 在全局链记一次被拒绝的操作并返回应抛出的错误：`make` 构造错误，业务闭包返回它，所以事件的结果与 `error_class` 取自错误自己
/// （`denied` 或 `failure`），与其他被拒绝的写入同一条路径。记账本身失败时返回记账的错误（审计失败即操作失败）。
pub(super) fn record_refusal(
    env: &ProjectEnv<'_>,
    action: AuditAction,
    id: &str,
    make: impl Fn() -> ProjectError,
) -> ProjectError {
    let rejected = env
        .global
        .write(OpSpec::new(action, env.via).target(id), |_tx| {
            Err::<(), _>(make())
        });
    match rejected {
        Err(crate::infra::db::WriteError::OpAndAudit { audit, .. }) => ProjectError::Audit(audit),
        Err(error) => ProjectError::from(error),
        Ok(()) => make(),
    }
}

/// 项目库旁有存活的长操作（导入正在运行）就拒绝：返回 [`ProjectError::ImportRunning`]，并在全局链为 `action` 记一条失败事件。
///
/// 只枚举项目库旁的操作锁文件并试锁，**不打开加密库**（不需要密钥，也不触发启动恢复）；崩溃遗留的锁文件无人持有，不算。
/// 读不了锁文件时无法判断，按失败处理（[`ProjectError::Db`]），不当作“没有”。调用方须持有生命周期锁。
pub(super) fn ensure_no_live_ops(
    env: &ProjectEnv<'_>,
    action: AuditAction,
    id: &str,
    dir: &Path,
) -> Result<(), ProjectError> {
    match project_has_live_ops(&dir.join(PROJECT_DB_FILE)) {
        Ok(false) => Ok(()),
        Ok(true) => Err(record_refusal(env, action, id, || {
            ProjectError::ImportRunning { id: id.to_string() }
        })),
        Err(error) => Err(ProjectError::Db(error)),
    }
}

/// 确保有一个默认项目（PRJ-001）：已有（含已归档）则原样返回，没有则按两阶段新建。
///
/// 调用前应已做过 [`recover_pending`]，否则上次中断留下的 `creating` 默认项目会被当作“已有”。
/// 这里把 `creating` 视为不存在：它占着唯一的默认项目位置，所以先报状态冲突而不是悄悄新建第二个。
pub(crate) fn ensure_default_project(
    env: &ProjectEnv<'_>,
    lock: &LifecycleLock,
) -> Result<DefaultProject, ProjectError> {
    let existing = env.global.read(|view| {
        Ok(store::all_entries(view)?
            .unwrap_or_default()
            .into_iter()
            .find(|entry| entry.is_default && entry.state != ProjectState::Deleting))
    })?;
    match existing {
        Some(entry) if matches!(entry.state, ProjectState::Active | ProjectState::Archived) => {
            Ok(DefaultProject::Existing(entry.id))
        }
        // 默认项目自己停在 creating（回滚没能做完）：它占着唯一的默认项目位置，不能再建第二个。
        Some(entry) => Err(ProjectError::Pending {
            id: entry.id,
            deleting: entry.state == ProjectState::Deleting,
        }),
        None => create_default_project(env, lock).map(DefaultProject::Created),
    }
}

/// 两阶段新建默认项目，返回项目 ID。
pub(crate) fn create_default_project(
    env: &ProjectEnv<'_>,
    lock: &LifecycleLock,
) -> Result<String, ProjectError> {
    create_project(env, lock, None)
}

/// 两阶段新建项目（PRJ-002）：`valid` 为空是默认项目（属性全空），否则是带属性的正式项目。返回项目 ID。
///
/// 正式项目的“公司全称 + 项目名称”与已有项目重复时返回 [`ProjectError::Duplicate`]，并带上已有项目的 ID；
/// 注册表上的部分唯一索引是最后一道防线（这里先查一次，是为了给出已有项目的 ID）。
pub(crate) fn create_project(
    env: &ProjectEnv<'_>,
    _lock: &LifecycleLock,
    valid: Option<&ValidNew>,
) -> Result<String, ProjectError> {
    let id = uuid_v7()?;
    let dir = checked_dir(env, &id)?;
    let is_default = valid.is_none();
    let empty = Attrs::default();
    let attrs = valid.map_or(&empty, |valid| &valid.attrs);

    if let (Some(company), Some(project)) = (attrs.company_norm(), attrs.project_norm())
        && let Some(existing_id) = env
            .global
            .read(|view| store::find_identity(view, &company, &project, &id))?
    {
        return Err(ProjectError::Duplicate { existing_id });
    }

    // 第一阶段：登记 creating（含属性、别名与标签）并记 begin 事件。
    env.global.write(
        OpSpec::new(AuditAction::ProjectCreate, env.via)
            .target(&id)
            .detail(phase_detail("begin").flag("is_default", is_default)),
        |tx| {
            store::insert_creating(tx, &id, is_default, attrs)?;
            if let Some(valid) = valid {
                for (alias, key) in &valid.aliases {
                    store::upsert_alias(tx, &id, alias, key)?;
                }
                for tag in &valid.tags {
                    store::upsert_tag(tx, &id, tag)?;
                }
            }
            Ok::<(), ProjectError>(())
        },
    )?;

    // 文件：失败就回滚，登记与目录都不留。
    if let Err(error) = build_project_files(env, &dir, &id, is_default) {
        let _ = rollback_creating(env, &id, "create_failed");
        return Err(error);
    }

    // 第二阶段：creating → active，记 done 事件。
    let activated = env.global.write(
        OpSpec::new(AuditAction::ProjectCreate, env.via)
            .target(&id)
            .detail(phase_detail("done").flag("is_default", is_default)),
        |tx| {
            if store::activate(tx, &id)? {
                Ok(())
            } else {
                Err(ProjectError::StateChanged)
            }
        },
    );
    if let Err(error) = activated {
        let _ = rollback_creating(env, &id, "create_failed");
        return Err(error.into());
    }
    Ok(id)
}

/// 建项目目录、`project.key` 与 `project.db`，并在项目链记一条 `project_create`。
fn build_project_files(
    env: &ProjectEnv<'_>,
    dir: &Path,
    project_id: &str,
    is_default: bool,
) -> Result<(), ProjectError> {
    let keys = create_project_keys(env.master, dir, project_id)?;
    let db = open_db_with_keys(env, dir, &keys, project_id)?;
    db.write(
        OpSpec::new(AuditAction::ProjectCreate, env.via)
            .target(project_id)
            .detail(phase_detail("done").flag("is_default", is_default)),
        |tx| {
            crate::modules::search::init(tx)?;
            Ok::<(), ProjectError>(())
        },
    )?;
    Ok(())
}

fn phase_detail(phase: &'static str) -> AuditDetail {
    AuditDetail::new().label("phase", phase)
}

/// 回滚一个 `creating` 的项目：删目录，再在一个事务里删注册行并记 `failure` 事件。
/// 注册行已不存在（或不在 `creating`）时只清理目录，不再记事件。
fn rollback_creating(
    env: &ProjectEnv<'_>,
    project_id: &str,
    error_class: &'static str,
) -> Result<(), ProjectError> {
    let dir = checked_dir(env, project_id)?;
    remove_project_dir(&dir)?;
    // 注册行已不在 creating（例如第一阶段就失败了）：目录已清理，没有什么要回滚的，也不记事件。
    let entry = env
        .global
        .read(|view| store::find_entry(view, project_id))?;
    let Some(entry) = entry.filter(|entry| entry.state == ProjectState::Creating) else {
        return Ok(());
    };
    let spec = OpSpec::new(AuditAction::ProjectCreate, env.via)
        .target(project_id)
        .detail(
            phase_detail("failed")
                .flag("is_default", entry.is_default)
                .label("error_class", error_class),
        );
    env.global.write_recording_failure(spec, |tx| {
        store::delete_project_rows(tx, project_id).map_err(ProjectError::from)
    })?;
    Ok(())
}

/// 彻底删除一个项目（SEC-011）：默认项目拒绝（`denied`，PRJ-001），其余先量项目目录，再把状态置为 `deleting` 并记 `begin` 事件
/// （测量值同事务保存），然后做完 [`finish_delete`]。返回写入全局库的销毁记录（LOG-008）与 WAL 是否已截断。
pub(crate) fn delete_project(
    env: &ProjectEnv<'_>,
    project_id: &str,
    lock: &LifecycleLock,
) -> Result<Deleted, ProjectError> {
    begin_delete(env, project_id, lock)?;
    finish_delete(env, project_id, lock)
}

/// 删除的第一阶段：先确认没有导入在运行（有则 [`ProjectError::ImportRunning`]），再量项目目录，再在一个事务里检查并把状态置为 `deleting`、记 `begin` 事件、存下测量值。
/// 单独成函数，是为了让崩溃恢复的测试能精确停在两个阶段之间。
///
/// 在一个事务里同时检查与迁移状态：默认项目的拒绝因此也会记账（`outcome = denied`）。
pub(crate) fn begin_delete(
    env: &ProjectEnv<'_>,
    project_id: &str,
    _lock: &LifecycleLock,
) -> Result<(), ProjectError> {
    let dir = checked_dir(env, project_id)?;
    if crate::infra::db::IndexReservation::live(&dir.join(PROJECT_DB_FILE))? {
        return Err(record_refusal(
            env,
            AuditAction::ProjectDelete,
            project_id,
            || ProjectError::Db(crate::infra::db::DbError::OpConflict),
        ));
    }
    // 导入正在运行就拒绝（SEC-011）：导入进程的内存里已有密钥，Unix 上删掉 project.key 之后它仍能写库，所以不能靠“删除后写入会失败”。
    // 这是尽力的检查（检查之后才开始的导入由导入自己每组提交前确认项目还在），拒绝记一条失败事件。
    ensure_no_live_ops(env, AuditAction::ProjectDelete, project_id, &dir)?;
    // 先量：第二阶段一开始就删 project.key，之后目录就是残缺的。量目录不在写事务里做（目录大时不占着全局库的写锁）。
    let measured = measure(&dir);
    env.global.write(
        OpSpec::new(AuditAction::ProjectDelete, env.via)
            .target(project_id)
            .detail(phase_detail("begin")),
        |tx| {
            let Some(entry) = store::find_entry(&tx.query_view(), project_id)? else {
                return Err(ProjectError::NotFound);
            };
            if entry.is_default {
                return Err(ProjectError::DefaultProtected);
            }
            if store::begin_delete(tx, project_id, &measured)? {
                Ok(())
            } else {
                Err(ProjectError::StateChanged)
            }
        },
    )?;
    Ok(())
}

/// 做完一个 `deleting` 项目的删除（第二阶段）：删 `project.key` 与目录、清理 global.db 的迁移前备份，
/// 然后在一个事务里删注册行、写销毁记录并记 `project_delete` 事件，提交之后截断 global.db 的 WAL。
/// 可以重复调用：已删除的部分跳过。
///
/// 销毁记录只含项目 ID、时间、对象与文件的个数、字节数、文件清单摘要，以及（项目有名称时）名称摘要；不含任何名称。
/// 清单摘要与名称摘要的算法见 [`manifest_digest`] 与 [`name_digest`]。计数与清单摘要取第一阶段存下的测量值；
/// 没有存下的（旧数据）才在现场测量，并在 `done` 事件里标明 `measured_after_partial`。
///
/// 目录删不掉（文件被占用等）返回 [`ProjectError::DeleteIncomplete`]：登记留在 `deleting`，下次运行重试。
pub(crate) fn finish_delete(
    env: &ProjectEnv<'_>,
    project_id: &str,
    _lock: &LifecycleLock,
) -> Result<Deleted, ProjectError> {
    let dir = checked_dir(env, project_id)?;
    let found = env.global.read(|view| {
        let entry = store::find_entry(view, project_id)?;
        if !entry.is_some_and(|entry| entry.state == ProjectState::Deleting) {
            return Ok(None);
        }
        Ok(Some((
            store::name_norms(view, project_id)?.unwrap_or_default(),
            store::saved_measure(view, project_id)?,
        )))
    })?;
    let Some(((company_norm, project_norm), saved)) = found else {
        return Err(ProjectError::StateChanged);
    };

    // 第一阶段存下了删除之前的测量值就用它；没有（旧数据）才在现场量，这时目录可能已经残缺。
    let (measured, measured_late) = match saved {
        Some(saved) => (saved, false),
        None => (measure(&dir), true),
    };
    // 先删 project.key：DEK 随之失去，剩下的密文立即不可解。
    let key_path = dir.join(PROJECT_KEY_FILE);
    match fs::remove_file(&key_path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(source) => {
            return Err(ProjectError::DeleteIncomplete {
                path: key_path,
                source,
                key_destroyed: false,
            });
        }
    }
    if let Err(error) = remove_project_dir(&dir) {
        return Err(match error {
            ProjectError::Io { path, source } => ProjectError::DeleteIncomplete {
                path,
                source,
                key_destroyed: true,
            },
            other => other,
        });
    }
    // global.db 的迁移前备份含项目名称，销毁项目时一并清理（ADR-0027 第 10 条）。
    remove_migration_backups(env.global.path())?;

    let record = DestroyedRecord {
        project_id: project_id.to_string(),
        destroyed_at: rfc3339_utc_ms(now_unix_ms()),
        object_count: i64::try_from(measured.objects).unwrap_or(i64::MAX),
        file_count: i64::try_from(measured.files).unwrap_or(i64::MAX),
        byte_count: i64::try_from(measured.bytes).unwrap_or(i64::MAX),
        manifest_digest: Some(measured.manifest_digest.clone()),
        name_digest: match (company_norm, project_norm) {
            (Some(company), Some(project)) => Some(name_digest(&company, &project)),
            _ => None,
        },
    };
    let mut done = phase_detail("done")
        .count("objects", measured.objects)
        .count("files", measured.files)
        .count("bytes", measured.bytes);
    if measured_late {
        done = done.flag("measured_after_partial", true);
    }
    env.global.write(
        OpSpec::new(AuditAction::ProjectDelete, env.via)
            .target(project_id)
            .detail(done),
        |tx| {
            let state = store::find_entry(&tx.query_view(), project_id)?.map(|entry| entry.state);
            if state != Some(ProjectState::Deleting) {
                return Err(ProjectError::StateChanged);
            }
            store::delete_project_rows(tx, project_id)?;
            store::insert_destroyed(tx, &record)?;
            Ok(())
        },
    )?;
    // 注册行（含名称）已经删除：把 WAL 并入主库并截断，删除前的旧页才真正从磁盘上消失（SEC-011）。
    // 提交已经成功，截断只是收尾；别的连接占着时不算失败，交给调用方提示。
    let wal_truncated = env.global.checkpoint_truncate().is_ok();
    Ok(Deleted {
        record,
        wal_truncated,
    })
}

/// 启动恢复：回滚中断的创建、做完中断的删除。调用方持有生命周期锁，所以注册表里的 `creating` / `deleting`
/// 一定是没有进程在处理的残留。
///
/// 逐个项目处理：一个项目失败（目录被占用、磁盘错误……）记入 [`RecoveryReport::failed`] 并继续处理其余的，
/// 失败的项目保持原状态，下次运行重试。读不了注册表本身仍是整体的失败。
pub(crate) fn recover_pending(
    env: &ProjectEnv<'_>,
    lock: &LifecycleLock,
) -> Result<RecoveryReport, ProjectError> {
    let pending: Vec<RegistryEntry> = env.global.read(|view| {
        Ok(store::all_entries(view)?
            .unwrap_or_default()
            .into_iter()
            .filter(|entry| entry.state.is_pending())
            .collect())
    })?;
    let mut report = RecoveryReport::default();
    for entry in pending {
        let deleting = entry.state == ProjectState::Deleting;
        let outcome = match entry.state {
            ProjectState::Creating => rollback_creating(env, &entry.id, "interrupted").map(|()| {
                report.rolled_back += 1;
            }),
            ProjectState::Deleting => finish_delete(env, &entry.id, lock).map(|deleted| {
                report.deleted += 1;
                report.wal_not_truncated |= !deleted.wal_truncated;
            }),
            _ => continue,
        };
        if let Err(error) = outcome {
            report.failed.push(RecoveryFailure {
                id: entry.id,
                deleting,
                message: error.to_string(),
            });
        }
    }
    Ok(report)
}

/// 注册表里有没有待恢复的项目（不取锁、不修改，运行时据此决定要不要走慢路径）。
pub(crate) fn has_pending(global: &Db) -> Result<bool, ProjectError> {
    Ok(global.read(|view| {
        Ok(store::all_entries(view)?
            .unwrap_or_default()
            .iter()
            .any(|entry| entry.state.is_pending()))
    })?)
}

/// 注册表里是否已有可用的默认项目（`active` 或 `archived`），返回它的 ID。
pub(crate) fn find_default_project(global: &Db) -> Result<Option<String>, ProjectError> {
    Ok(global.read(|view| {
        Ok(store::all_entries(view)?
            .unwrap_or_default()
            .into_iter()
            .find(|entry| {
                entry.is_default
                    && matches!(entry.state, ProjectState::Active | ProjectState::Archived)
            })
            .map(|entry| entry.id))
    })?)
}

/// 注册表里一个项目都没有登记（含注册表还没建立）。
pub(crate) fn registry_is_empty(global: &Db) -> Result<bool, ProjectError> {
    Ok(global.read(|view| Ok(store::all_entries(view)?.unwrap_or_default().is_empty()))?)
}

/// `<数据目录>/projects/` 下名字是合法项目 ID（UUIDv7）的目录项，按名字排序；`projects` 不存在为空。
/// 运行时与 `doctor` 用它发现“磁盘上有项目目录而注册表里没有登记”（注册表丢失或被替换成空库）。
pub(crate) fn project_dirs_on_disk(data_dir: &Path) -> io::Result<Vec<String>> {
    let projects = data_dir.join(super::PROJECTS_DIR);
    // 不存在，或不是目录（被别的东西占了位置）：没有项目目录可言。
    if !projects.is_dir() {
        return Ok(Vec::new());
    }
    let listing = fs::read_dir(&projects)?;
    let mut ids: Vec<String> = listing
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_uuid_v7(name))
        .collect();
    ids.sort();
    Ok(ids)
}

/// 项目目录的规模：`(加密对象个数, 文件个数, 总字节数)`。删除前的确认文本用它告诉用户将要销毁多少东西。
pub(crate) fn project_size(
    env: &ProjectEnv<'_>,
    project_id: &str,
) -> Result<(u64, u64, u64), ProjectError> {
    let measured = measure(&checked_dir(env, project_id)?);
    Ok((measured.objects, measured.files, measured.bytes))
}

/// 清单摘要的域前缀。
const MANIFEST_DOMAIN: &str = "clairmap/v1/destroy-manifest";

/// 清单摘要：`SHA-256( 域前缀 ‖ 0x00 ‖ 对按相对路径排序的每个文件：相对路径 ‖ 0x00 ‖ 字节数的十进制文本 ‖ 0x0A )`。
/// 相对路径相对项目目录，用 `/` 分隔。只含路径与大小，不读取对象内容（D32：不扩展到内容哈希）：对象文件的路径里有由内容派生的对象 ID
/// （内容的 HMAC 承诺），摘要证明删了哪些对象，不证明内容；删除前把可能达 100 GB 的密文再读一遍代价不可接受，也得不到额外信息。
pub(crate) fn manifest_digest(entries: &[(String, u64)]) -> String {
    let mut sorted: Vec<&(String, u64)> = entries.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut hasher = Sha256::new();
    hasher.update(MANIFEST_DOMAIN.as_bytes());
    hasher.update([0u8]);
    for (path, size) in sorted {
        hasher.update(path.as_bytes());
        hasher.update([0u8]);
        hasher.update(size.to_string().as_bytes());
        hasher.update(b"\n");
    }
    hex_lower(&hasher.finalize())
}

/// 名称摘要：`SHA-256( 域前缀 ‖ 0x00 ‖ 公司全称的比较键 ‖ 0x00 ‖ 项目名称的比较键 )`。
/// 它是普通的哈希，知道候选名称的人（如客户）可以核对“这条销毁记录是不是我们的项目”；名称本身不保存。
/// 摘要只存在于加密的全局库与导出的销毁证明里，不写入审计事件与日志。
pub(crate) fn name_digest(company_norm: &str, project_norm: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(NAME_DIGEST_DOMAIN.as_bytes());
    hasher.update([0u8]);
    hasher.update(company_norm.as_bytes());
    hasher.update([0u8]);
    hasher.update(project_norm.as_bytes());
    hex_lower(&hasher.finalize())
}

/// 项目目录的度量：`objects/` 下的文件个数、全部文件个数与总字节数，以及文件清单摘要。读不到的部分忽略（只用于销毁记录）。
/// 删除的第一阶段把它存进注册表（见 `store::begin_delete`），第二阶段重做时读回。
pub(super) struct Measure {
    pub(super) objects: u64,
    pub(super) files: u64,
    pub(super) bytes: u64,
    pub(super) manifest_digest: String,
}

fn measure(dir: &Path) -> Measure {
    let objects_dir = dir.join(OBJECTS_DIR);
    let (mut objects, mut bytes) = (0u64, 0u64);
    let mut entries: Vec<(String, u64)> = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(listing) = fs::read_dir(&current) else {
            continue;
        };
        for entry in listing.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                bytes += meta.len();
                if path.starts_with(&objects_dir) {
                    objects += 1;
                }
                let relative = path
                    .strip_prefix(dir)
                    .map(|rest| {
                        rest.components()
                            .map(|part| part.as_os_str().to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join("/")
                    })
                    .unwrap_or_default();
                entries.push((relative, meta.len()));
            }
        }
    }
    Measure {
        objects,
        files: u64::try_from(entries.len()).unwrap_or(u64::MAX),
        bytes,
        manifest_digest: manifest_digest(&entries),
    }
}

/// 删除项目目录；不存在算成功（含“路径上的某一级不是目录”这类目录根本不可能存在的情形，各平台的错误码不同）。
fn remove_project_dir(dir: &Path) -> Result<(), ProjectError> {
    match fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) if fs::symlink_metadata(dir).is_err() => Ok(()),
        Err(source) => Err(ProjectError::Io {
            path: dir.to_path_buf(),
            source,
        }),
    }
}

/// 测试：直接改注册表里一个项目的状态，模拟另一个命令做完了第一阶段或进程在两阶段之间崩溃。经写入口，所以记 `project_edit` 事件。
#[cfg(test)]
pub(crate) fn set_state_for_tests(
    db: &Db,
    project_id: &str,
    state: ProjectState,
) -> Result<(), ProjectError> {
    db.write(
        OpSpec::new(AuditAction::ProjectEdit, Via::Cli).target(project_id),
        |tx| store::force_state(tx, project_id, state).map_err(ProjectError::from),
    )?;
    Ok(())
}
