//! 迁移执行器（ADR-0027 第 9 条）。
//!
//! - 每个模块、每个库文件各自一条版本线，版本从 1 连续；迁移 SQL 用 `include_str!` 嵌入程序。
//! - `sys_migration(module, version, checksum, …)` 记录已应用的迁移与 SHA-256 校验和（换行统一为 LF 后计算）。
//!   已应用迁移的校验和变了、库内版本高于程序、库里有程序不认识的模块，都拒绝打开。
//! - 有待迁移项且库里已有数据时，依次：确认备份留得成（[`ensure_backup_possible`]），核对该有的记录、表与索引都在
//!   （[`check_structure`]），逐页核对校验值（[`check_pages`]）。任何一项不过就停，主库文件与日志原样不动。
//! - 然后把密文库文件复制一份备份（命名见 docs/specs/storage.md）：检查点必须完成（别的连接
//!   暂时占着时重试到 `busy_timeout`）、复制期间持有写锁、先写临时文件再改名，同一状态已有备份时不重复生成
//!   （见 `backup_before_migration`）。另一个打开者在本次读取版本后已经推进迁移时，跳过备份。
//! - 每一步一个写事务，在写锁内复查版本（两个进程同时启动时只有一个真正执行），每步记一条 `db_migrate` 审计事件。
//! - 审计表由审计模块自己的迁移建立。建好之前的步骤（`sys` 的第一版）与建表那一步放在同一个事务里，
//!   事件在建表之后补记，所以一个事件也不会丢；若全部迁移完成后审计链仍不可用（没有提供审计模块的迁移），整个事务回滚、拒绝打开。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use clairmap_contracts::audit::{AuditAction, Outcome};
use sha2::{Digest, Sha256};

use super::audit_api::AuditDraft;
use super::authorizer;
use super::detail::AuditDetail;
use super::engine::{Core, while_holding_write_lock};
use super::error::{
    DbError, MigrationError, SqlError, SqlErrorKind, WriteError, sanitize_for_error,
};
use super::open::checkpoint_truncate_until;
use super::registry::{TableClass, TableSpec};
use super::sql::{Param, Query};
#[cfg(test)]
use super::tests::migration_backup::{PausePoint, pause_at};
use super::time::{compact_utc, now_unix_ms, rfc3339_utc_ms};
use super::tx::Tx;
use crate::infra::ids::uuid_v7;

/// 一个迁移步骤。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Migration {
    /// 版本号，从 1 起连续。
    pub(crate) version: u32,
    /// 简短名称（小写字母、数字、下划线），只用于记录。
    pub(crate) name: &'static str,
    /// 迁移 SQL，`include_str!` 嵌入；一旦发布不得修改。
    pub(crate) sql: &'static str,
}

impl Migration {
    /// 校验和：SHA-256（小写十六进制），先把 CRLF 统一为 LF，避免检出时换行转换改变它。
    pub(crate) fn checksum(&self) -> String {
        let normalized = self.sql.replace("\r\n", "\n");
        super::hex_lower(&Sha256::digest(normalized.as_bytes()))
    }
}

/// 一个模块在某个库文件里的迁移与表登记。
#[derive(Debug)]
pub(crate) struct ModuleMigrations {
    /// 模块键 = 表名前缀（`aud`、`prj`、`ing` ……），小写字母，2 至 8 个。
    pub(crate) module: &'static str,
    /// 本模块在这个库文件里的表及其类别。
    pub(crate) tables: &'static [TableSpec],
    /// 迁移步骤，版本从 1 连续。
    pub(crate) steps: &'static [Migration],
}

/// 基础设施的表与迁移（`sys` 模块）。global.db 与 project.db 共用同一份 SQL，各自一条版本线。
pub(crate) static SYS: ModuleMigrations = ModuleMigrations {
    module: "sys",
    tables: &[
        TableSpec::table("sys_migration", TableClass::I),
        TableSpec::table("sys_meta", TableClass::I),
        TableSpec::table("sys_hlc_state", TableClass::I),
        TableSpec::table("sys_open_op", TableClass::I),
    ],
    steps: &[Migration {
        version: 1,
        name: "init",
        sql: include_str!("migrations/sys_0001_init.sql"),
    }],
};

/// 任务队列的表与迁移（`job` 模块，基础设施）：项目库聚合时排在审计之后、`ing` 之前（`modules::project_db_modules`）。
/// 任务、尝试与待办计数都是 L 类表（本机状态，不同步，不随项目导出）；读写接口在 `infra::jobs`。
///
/// 第 2 步 `attempt`（切片 3，docs/specs/sandbox.md 第 12.2、13 节）：重建 `job_task` 加入 `op_id`、`root_task_id`、`depth`、
/// `tree_children`、`tree_child_bytes`（旧行的 `root_task_id` 回填为自身），新建尝试记录表 `job_attempt`。
///
/// 第 3 步 `slot`（切片 5 修复）：`job_attempt` 加可空列 `slot_ms`（任务占用并发槽位的时间：从认领到结果提交完成），
/// 耗时估算的样本优先用它（`modules::parse::estimate`）。
pub(crate) static JOB: ModuleMigrations = ModuleMigrations {
    module: "job",
    tables: &[
        TableSpec::table("job_task", TableClass::L),
        TableSpec::table("job_attempt", TableClass::L),
        TableSpec::table("job_queue_count", TableClass::L),
    ],
    steps: &[
        Migration {
            version: 1,
            name: "task",
            sql: include_str!("migrations/job_0001_task.sql"),
        },
        Migration {
            version: 2,
            name: "attempt",
            sql: include_str!("migrations/job_0002_attempt.sql"),
        },
        Migration {
            version: 3,
            name: "slot",
            sql: include_str!("migrations/job_0003_slot.sql"),
        },
        Migration {
            version: 4,
            name: "queue",
            sql: include_str!("migrations/job_0004_queue.sql"),
        },
    ],
};

/// 检查迁移定义本身是否合法。
fn validate_definitions(modules: &[&ModuleMigrations]) -> Result<(), MigrationError> {
    let mut seen = Vec::new();
    for module in modules {
        let invalid = |reason: &'static str| MigrationError::InvalidDefinition {
            module: module.module.to_string(),
            reason,
        };
        let key = module.module;
        if !(2..=8).contains(&key.len()) || !key.bytes().all(|b| b.is_ascii_lowercase()) {
            return Err(invalid("模块键必须是 2 至 8 个小写字母"));
        }
        if seen.contains(&key) {
            return Err(invalid("模块键重复"));
        }
        seen.push(key);
        if module
            .tables
            .iter()
            .any(|table| table.initializer.is_some_and(|(version, _)| version == 0))
        {
            return Err(invalid("表初始化的迁移版本必须大于零"));
        }
        for (index, step) in module.steps.iter().enumerate() {
            if usize::try_from(step.version).ok() != Some(index + 1) {
                return Err(invalid("迁移版本必须从 1 起连续递增"));
            }
            if step.name.is_empty()
                || !step
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            {
                return Err(invalid("迁移名称只能含小写字母、数字与下划线"));
            }
            if step.sql.trim().is_empty() {
                return Err(invalid("迁移 SQL 为空"));
            }
        }
    }
    Ok(())
}

/// 库里已应用的迁移：模块 -> (版本 -> 校验和)。
type Applied = BTreeMap<String, BTreeMap<u32, String>>;

fn read_applied(core: &Core) -> Result<Applied, DbError> {
    core.inspect(read_applied_view)
}

fn read_applied_view(view: &Query<'_>) -> Result<Applied, SqlError> {
    let exists = view
        .query_opt(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'sys_migration'",
            &[],
            |row| row.get_i64(0),
        )?
        .is_some();
    let mut applied = Applied::new();
    if exists {
        view.for_each(
            "SELECT module, version, checksum FROM sys_migration ORDER BY module, version",
            &[],
            |row| {
                let module = row.get_text(0)?;
                let version = u32::try_from(row.get_i64(1)?).unwrap_or(u32::MAX);
                applied
                    .entry(module)
                    .or_default()
                    .insert(version, row.get_text(2)?);
                Ok(true)
            },
        )?;
    }
    Ok(applied)
}

fn version_string(versions: impl IntoIterator<Item = (impl AsRef<str>, u32)>) -> String {
    versions
        .into_iter()
        .map(|(module, version)| format!("{}-{version}", module.as_ref()))
        .collect::<Vec<_>>()
        .join("_")
}

fn applied_version(applied: &Applied) -> String {
    version_string(applied.iter().filter_map(|(module, versions)| {
        versions
            .last_key_value()
            .map(|(version, _)| (module, *version))
    }))
}

fn target_version(modules: &[&ModuleMigrations]) -> String {
    let versions: BTreeMap<_, _> = modules
        .iter()
        .filter_map(|module| {
            module
                .steps
                .last()
                .map(|step| (module.module, step.version))
        })
        .collect();
    version_string(versions)
}

fn covers_target(version: &str, target: &str) -> bool {
    version == target
        || target.split('_').all(|step| {
            let Some((module, required)) = step.split_once('-') else {
                return false;
            };
            let Ok(required) = required.parse::<u32>() else {
                return false;
            };
            version
                .split('_')
                .filter_map(|step| step.split_once('-'))
                .any(|(name, current)| {
                    name == module
                        && current
                            .parse::<u32>()
                            .is_ok_and(|version| version >= required)
                })
        })
}

const MIGRATION_UPGRADE_KEY: &str = "migration_upgrade";

struct MigrationUpgrade {
    target: String,
    start: Option<String>,
}

impl MigrationUpgrade {
    fn read(view: &Query<'_>) -> Result<Option<Self>, SqlError> {
        let value = super::meta::meta_get(view, MIGRATION_UPGRADE_KEY)?;
        Ok(value.as_deref().and_then(|value| {
            let (target, start) = value.split_once('/')?;
            super::backups::valid_version(target).then(|| Self {
                target: target.to_owned(),
                start: super::backups::valid_version(start).then(|| start.to_owned()),
            })
        }))
    }

    fn write(&self, tx: &mut Tx<'_>) -> Result<(), SqlError> {
        let value = format!(
            "{}/{}",
            self.target,
            self.start.as_deref().unwrap_or_default()
        );
        super::meta::meta_set(tx, MIGRATION_UPGRADE_KEY, &value)?;
        Ok(())
    }
}

/// 与当前快照一并读取已有的升级记录。调用方持有写锁。
fn upgrade_snapshot(
    view: &Query<'_>,
    modules: &[&ModuleMigrations],
) -> Result<(String, Option<MigrationUpgrade>), DbError> {
    let applied = read_applied_view(view)?;
    check_applied(modules, &applied)?;
    let snapshot = applied_version(&applied);
    let previous = if snapshot.is_empty() {
        None
    } else {
        MigrationUpgrade::read(view)?
    };
    Ok((snapshot, previous))
}

/// 只有已达到并记录过的迁移目标才作为可用于审计和推荐的起点。
fn upgrade_from(
    view: &Query<'_>,
    modules: &[&ModuleMigrations],
    target: &str,
) -> Result<MigrationUpgrade, DbError> {
    let (snapshot, previous) = upgrade_snapshot(view, modules)?;
    Ok(match previous {
        Some(previous) if previous.target == snapshot => MigrationUpgrade {
            target: target.to_owned(),
            start: Some(snapshot),
        },
        // 并发的旧程序只执行较短的目标时，保留已开始的升级目标。
        Some(previous) if covers_target(&previous.target, target) => previous,
        previous => MigrationUpgrade {
            target: target.to_owned(),
            start: previous.and_then(|previous| previous.start),
        },
    })
}

pub(super) fn rollback_version(
    view: &Query<'_>,
    modules: &[&ModuleMigrations],
) -> Result<Option<String>, DbError> {
    let applied = read_applied_view(view)?;
    let all = with_sys(modules);
    if applied.is_empty() {
        return Ok(None);
    }
    check_applied(&all, &applied)?;
    let snapshot = applied_version(&applied);
    let Some(previous) = MigrationUpgrade::read(view)? else {
        return Ok(None);
    };
    if previous.target == snapshot && snapshot != target_version(&all) {
        Ok(Some(snapshot))
    } else {
        Ok(previous.start)
    }
}

/// 校验库里已有的记录与程序内嵌的迁移相符。
fn check_applied(modules: &[&ModuleMigrations], applied: &Applied) -> Result<(), MigrationError> {
    for (module, versions) in applied {
        let Some(known) = modules.iter().find(|candidate| candidate.module == module) else {
            return Err(MigrationError::UnknownModule {
                module: sanitize_for_error(module),
            });
        };
        let known_version = u32::try_from(known.steps.len()).unwrap_or(u32::MAX);
        let db_version = versions.keys().next_back().copied().unwrap_or(0);
        if db_version > known_version {
            return Err(MigrationError::TooNew {
                module: module.clone(),
                db_version,
                known_version,
            });
        }
        for step in known.steps {
            if let Some(recorded) = versions.get(&step.version)
                && *recorded != step.checksum()
            {
                return Err(MigrationError::ChecksumMismatch {
                    module: module.clone(),
                    version: step.version,
                });
            }
        }
    }
    Ok(())
}

/// 库的身份：类别与项目必须与打开参数一致，否则不得对它执行任何迁移。返回库里是不是已经有表。
///
/// 建库的头一步在同一个事务里写下表、版本记录与身份。有表而缺了后两样的是记录丢了，不能当成新库从头建。
fn check_identity(core: &Core) -> Result<bool, DbError> {
    let wrong = || DbError::WrongDatabase {
        path: core.path.clone(),
    };
    let incomplete = |missing: &str| MigrationError::Incomplete {
        missing: missing.to_string(),
    };
    let meta = core.inspect_snapshot(|view| {
        if objects(view)?.is_empty() {
            return Ok(None);
        }
        let recorded = !read_applied_view(view)?.is_empty();
        let exists = view
            .query_opt(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'sys_meta'",
                &[],
                |row| row.get_i64(0),
            )?
            .is_some();
        if !exists {
            return Ok(Some((recorded, None, None)));
        }
        let kind = view.query_opt(
            "SELECT value FROM sys_meta WHERE key = 'kind'",
            &[],
            |row| row.get_text(0),
        )?;
        let project = view.query_opt(
            "SELECT value FROM sys_meta WHERE key = 'project_id'",
            &[],
            |row| row.get_text(0),
        )?;
        Ok(Some((recorded, kind, project)))
    })?;
    let Some((recorded, kind, project)) = meta else {
        return if core.existing {
            Err(MigrationError::Empty.into())
        } else {
            Ok(false) // 新库
        };
    };
    if !recorded {
        return Err(incomplete("版本记录").into());
    }
    let Some(kind) = kind else {
        return Err(incomplete("库的身份记录").into());
    };
    if kind != core.kind.name() || project.as_deref() != core.kind.project_id() {
        return Err(wrong());
    }
    Ok(true)
}

/// 库里的表、索引与触发器：`<种类> <名称>`。SQLite 自己建的不算。
fn objects(view: &Query<'_>) -> Result<BTreeSet<String>, SqlError> {
    Ok(view
        .query_all(OBJECTS, &[], |row| row.get_text(0))?
        .into_iter()
        .collect())
}

const OBJECTS: &str =
    "SELECT type || ' ' || name FROM sqlite_master WHERE name NOT GLOB 'sqlite_*'";

/// 已应用的步骤建出来的表、索引与触发器都要在，还没应用的步骤要建的都不能在。不然就是库坏了，或版本记录掉了几行，
/// 照着记录往上迁移只会坏得更厉害。
fn check_structure(core: &Core, modules: &[&ModuleMigrations]) -> Result<(), DbError> {
    let (applied, actual) =
        core.inspect_snapshot(|view| Ok((read_applied_view(view)?, objects(view)?)))?;
    let expected = expected_objects(modules, &applied).map_err(SqlError::from)?;
    let incomplete = |missing: String| Err(MigrationError::Incomplete { missing }.into());
    if let Some(name) = expected.present.difference(&actual).next() {
        return incomplete(sanitize_object(name));
    }
    if let Some(name) = expected.absent.intersection(&actual).next() {
        return incomplete(format!("{} 的版本记录", sanitize_object(name)));
    }
    Ok(())
}

/// 停在某个版本的库里该有、不该有的表、索引与触发器。
#[derive(Clone)]
struct ExpectedObjects {
    present: BTreeSet<String>,
    absent: BTreeSet<String>,
}

/// 用同样的迁移语句在内存里的空库上重放得出，不另记一份清单。
fn expected_objects(
    modules: &[&ModuleMigrations],
    applied: &Applied,
) -> rusqlite::Result<ExpectedObjects> {
    let (done, pending): (Vec<_>, Vec<_>) = modules
        .iter()
        .flat_map(|module| {
            module
                .steps
                .iter()
                .map(|step| (module.module, step.version, step.sql))
        })
        .partition(|(module, version, _)| {
            applied
                .get(*module)
                .is_some_and(|versions| versions.contains_key(version))
        });
    // 未优化的 SQLite 重放一次要几秒，测试里同一个旧版本要升很多遍。
    #[cfg(test)]
    let key = (done.clone(), pending.clone());
    #[cfg(test)]
    if let Some(known) = tests::KNOWN_OBJECTS.lock().unwrap().get(&key) {
        return Ok(known.clone());
    }

    let replay = rusqlite::Connection::open_in_memory()?;
    let names = || {
        replay
            .prepare(OBJECTS)?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<BTreeSet<String>>>()
    };
    for (_, _, sql) in &done {
        replay.execute_batch(sql)?;
    }
    let present = names()?;
    for (_, _, sql) in &pending {
        // 还没做的步骤自己有毛病，留给真正执行它的时候报。
        if replay.execute_batch(sql).is_err() {
            break;
        }
    }
    let absent = names()?.difference(&present).cloned().collect();
    let expected = ExpectedObjects { present, absent };
    #[cfg(test)]
    tests::KNOWN_OBJECTS
        .lock()
        .unwrap()
        .insert(key, expected.clone());
    Ok(expected)
}

/// 只会是迁移语句里的名字；种类换成中文。
fn sanitize_object(object: &str) -> String {
    let (kind, name) = object.split_once(' ').unwrap_or(("", object));
    let kind = match kind {
        "table" => "表",
        "index" => "索引",
        "trigger" => "触发器",
        _ => "",
    };
    format!("{kind} {}", sanitize_for_error(name))
}

/// 逐页核对密文的校验值：坏页要在留备份、写迁移记录之前查出来，不能升到一半才碰上，也不能把坏库备份了当好的。
///
/// `bad` 查一遍并返回坏页。核对时直接读文件，别的进程恰好在把日志并进主库，会读到写了一半的页，所以查出坏页再核对两遍，
/// 都坏才算。
pub(super) fn check_pages(
    path: &Path,
    bad: impl Fn() -> Result<Vec<String>, DbError>,
) -> Result<(), DbError> {
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        if bad()?.is_empty() {
            return Ok(());
        }
    }
    Err(DbError::Integrity {
        path: path.to_path_buf(),
    })
}

pub(super) const CHECK_PAGES: &str = "PRAGMA cipher_integrity_check";

/// 本库要执行的全部模块：`sys` 在最前，其余按调用方给的顺序。
///
/// 测试构建里调用方可以自己给出排在最前的 `sys`（截取它的前几步），升级测试框架（NFR-006，`tests/upgrade.rs`）
/// 据此重放 `sys` 停在旧版本的库；生产构建里 `sys` 总是本层自己的完整定义。
fn with_sys<'a>(modules: &[&'a ModuleMigrations]) -> Vec<&'a ModuleMigrations> {
    #[cfg(test)]
    if modules
        .first()
        .is_some_and(|module| module.module == SYS.module)
    {
        return modules.to_vec();
    }
    std::iter::once(&SYS)
        .chain(modules.iter().copied())
        .collect()
}

/// 只在从没有检索标脏义务的版本升级时排除已经打开的旧连接。
pub(super) fn needs_search_fence(view: &Query<'_>) -> Result<bool, SqlError> {
    let applied = read_applied_view(view)?;
    Ok(!applied.is_empty() && !applied.contains_key("sch"))
}

/// 本次打开提交的模块键与版本。
pub(super) type AppliedMigration = (&'static str, u32);

/// 这次打开动手之前，库停在哪个版本：已应用的步骤去掉这次提交的。
pub(super) fn version_before(
    view: &Query<'_>,
    applied_here: &[AppliedMigration],
) -> Result<String, SqlError> {
    let mut applied = read_applied_view(view)?;
    for (module, version) in applied_here {
        if let Some(versions) = applied.get_mut(*module) {
            versions.remove(version);
        }
    }
    applied.retain(|_, versions| !versions.is_empty());
    Ok(applied_version(&applied))
}

/// 执行全部待迁移的步骤。`modules` 不含 `sys`（测试构建见 [`with_sys`]）。
pub(super) fn run(
    core: &Core,
    modules: &[&ModuleMigrations],
) -> Result<Vec<AppliedMigration>, DbError> {
    let all = with_sys(modules);
    validate_definitions(&all)?;
    let existing = check_identity(core)?;
    let applied = read_applied(core)?;
    check_applied(&all, &applied)?;

    let pending: Vec<(&ModuleMigrations, &Migration)> = all
        .iter()
        .flat_map(|module| {
            module
                .steps
                .iter()
                .filter(|step| {
                    !applied
                        .get(module.module)
                        .is_some_and(|versions| versions.contains_key(&step.version))
                })
                .map(move |step| (*module, step))
        })
        .collect();
    if pending.is_empty() {
        return Ok(Vec::new());
    }

    let target = target_version(&all);
    let backup = BackupLocation::for_core(core);
    #[cfg(test)]
    pause_at(PausePoint::BeforeBackup);
    if existing {
        ensure_writable(core)?;
        let resuming = core
            .inspect(MigrationUpgrade::read)?
            .is_some_and(|upgrade| upgrade.target != applied_version(&applied));
        ensure_backup_possible(core, &backup, resuming)?;
        check_structure(core, &all)?;
        check_pages(&core.path, || {
            let guard = core.lock_writer();
            super::open::pragma_rows(&guard.conn, CHECK_PAGES)
                .map_err(|err| core.db_error(err.into()))
        })?;
    }
    // 到这里才动主库文件与日志。
    core.keep_files(false)?;
    if existing && backup_before_migration(core, &pending, &all, &backup)? == BackupStatus::UpToDate
    {
        return Ok(Vec::new());
    }

    let mut next = 0;
    let mut applied_here = Vec::new();
    while next < pending.len() {
        let (index, applied) = apply_group(core, &pending, next, &all, &target, &backup)?;
        next = index;
        applied_here.extend(applied);
        #[cfg(test)]
        if next < pending.len() {
            pause_at(PausePoint::BetweenSteps);
        }
    }
    Ok(applied_here)
}

/// 在一个写事务里执行从 `start` 起的步骤，直到审计链可用（或步骤用完）。返回下一个待处理的下标。
fn apply_group(
    core: &Core,
    pending: &[(&ModuleMigrations, &Migration)],
    start: usize,
    modules: &[&ModuleMigrations],
    target: &str,
    backup: &BackupLocation<'_>,
) -> Result<(usize, Vec<AppliedMigration>), DbError> {
    let result = core.run_tx(None, true, |tx| {
        let mut applied_now = Vec::new();
        let mut index = start;
        let mut ready = false;
        let mut upgrade = None;
        while index < pending.len() {
            let (module, step) = pending[index];
            index += 1;
            if already_applied(&tx.query_view(), module, step)? {
                continue;
            }
            if upgrade.is_none() {
                upgrade = Some(upgrade_from(&tx.query_view(), modules, target)?);
            }
            apply_step(core, tx, module, step)?;
            applied_now.push((module, step, tx.take_detail().unwrap_or_default()));
            ready = core.auditor.ready(&tx.query_view())?;
            if ready {
                break;
            }
        }
        let Some(upgrade) = upgrade else {
            return Ok((index, Vec::new()));
        };
        if !ready {
            return Err(MigrationError::AuditNotInitialized.into());
        }
        upgrade.write(tx)?;
        let backed_up = upgrade.start.as_deref().is_some_and(|start| {
            super::backups::has_published_backup(&backup.dir, &backup.file_name, start)
        });
        let mut committed = Vec::with_capacity(applied_now.len());
        for (module, step, detail) in applied_now {
            record_event(core, tx, module, step, backed_up, detail)?;
            committed.push((module.module, step.version));
        }
        #[cfg(test)]
        pause_at(PausePoint::BeforeCommit);
        Ok((index, committed))
    });
    match result {
        Ok(next) => Ok(next),
        Err(WriteError::Op(err)) => Err(err),
        Err(WriteError::Audit(err)) => Err(DbError::Audit(err)),
        Err(WriteError::OpAndAudit { op, .. }) => Err(op),
        Err(WriteError::Db(err)) => Err(err),
    }
}

/// 在写锁内复查：这一步是否已被另一个进程应用；已应用但校验和不同则报错。
fn already_applied(
    view: &Query<'_>,
    module: &ModuleMigrations,
    step: &Migration,
) -> Result<bool, DbError> {
    let table = view.query_opt(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'sys_migration'",
        &[],
        |row| row.get_i64(0),
    )?;
    if table.is_none() {
        return Ok(false);
    }
    let recorded = view.query_opt(
        "SELECT checksum FROM sys_migration WHERE module = ?1 AND version = ?2",
        &[Param::from(module.module), Param::from(step.version)],
        |row| row.get_text(0),
    )?;
    match recorded {
        None => Ok(false),
        Some(checksum) if checksum == step.checksum() => Ok(true),
        Some(_) => Err(MigrationError::ChecksumMismatch {
            module: module.module.to_string(),
            version: step.version,
        }
        .into()),
    }
}

fn apply_step(
    core: &Core,
    tx: &mut Tx<'_>,
    module: &ModuleMigrations,
    step: &Migration,
) -> Result<(), DbError> {
    let failed = |source: SqlError| MigrationError::StepFailed {
        module: module.module.to_string(),
        version: step.version,
        source,
    };
    // 迁移脚本是唯一允许执行 DDL 的地方：在迁移范围里编译，其余语句（事务控制、PRAGMA、ATTACH）仍被授权回调拒绝。
    authorizer::migration(|| tx.conn().execute_batch(step.sql))
        .map_err(|err| failed(err.into()))?;
    for table in module.tables {
        if let Some((version, initialize)) = table.initializer
            && version == step.version
        {
            initialize(tx).map_err(failed)?;
        }
    }
    let checksum = step.checksum();
    let hlc = tx.hlc_packed();
    let client_id = tx.client_id().to_string();
    tx.execute(
        "INSERT INTO sys_migration (module, version, name, checksum, applied_hlc, app_version, applied_by) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        &[
            Param::from(module.module),
            Param::from(step.version),
            Param::from(step.name),
            Param::from(&checksum),
            Param::from(hlc),
            Param::from(env!("CARGO_PKG_VERSION")),
            Param::from(&client_id),
        ],
    )
    .map_err(failed)?;
    if module.module == SYS.module && step.version == 1 {
        insert_meta(core, tx)?;
    }
    Ok(())
}

/// 新库首次建好 `sys_meta` 后写入库的身份。
fn insert_meta(core: &Core, tx: &mut Tx<'_>) -> Result<(), DbError> {
    let db_id = uuid_v7()?;
    let created_at = rfc3339_utc_ms(now_unix_ms());
    let client_id = tx.client_id().to_string();
    let mut rows: Vec<(&str, String)> = vec![
        ("storage_format", "1".to_string()),
        ("kind", core.kind.name().to_string()),
        ("db_id", db_id),
        ("created_by", client_id),
        ("created_at", created_at),
    ];
    if let Some(project_id) = core.kind.project_id() {
        rows.push(("project_id", project_id.to_string()));
    }
    for (key, value) in &rows {
        tx.execute(
            "INSERT INTO sys_meta (key, value) VALUES (?1, ?2)",
            &[Param::from(*key), Param::from(value)],
        )?;
    }
    Ok(())
}

fn record_event(
    core: &Core,
    tx: &mut Tx<'_>,
    module: &ModuleMigrations,
    step: &Migration,
    backed_up: bool,
    initializer_detail: AuditDetail,
) -> Result<(), DbError> {
    let detail = AuditDetail::new()
        .label("module", module.module)
        .count("from_version", u64::from(step.version - 1))
        .count("to_version", u64::from(step.version))
        .flag("backup", backed_up)
        .merge(initializer_detail);
    let client_id = tx.client_id().to_string();
    let project_id = tx.project_id().map(str::to_string);
    let draft = AuditDraft {
        action: AuditAction::DbMigrate,
        via: core.via,
        outcome: Outcome::Success,
        target: None,
        detail: Some(detail),
        client_id: &client_id,
        project_id: project_id.as_deref(),
    };
    core.auditor.append(tx, draft)?;
    Ok(())
}

/// 备份文件名的后缀；`remove_migration_backups` 按它清理。
pub(super) const BACKUP_SUFFIX: &str = ".pre-migrate.bak";
/// 复制中的备份用的后缀：复制完成后才改名为 [`BACKUP_SUFFIX`]，崩溃遗留的临时文件也由 `remove_migration_backups` 清理。
pub(super) const BACKUP_TEMP_SUFFIX: &str = ".pre-migrate.tmp";

/// `<库文件>-wal` 的路径。
fn wal_path(db_path: &Path) -> PathBuf {
    let mut name = db_path.as_os_str().to_owned();
    name.push("-wal");
    PathBuf::from(name)
}

/// WAL 文件的长度；文件不存在算 0。
fn wal_len(db_path: &Path) -> io::Result<u64> {
    match fs::metadata(wal_path(db_path)) {
        Ok(meta) => Ok(meta.len()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(err) => Err(err),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum BackupStatus {
    UpToDate,
    Continue,
}

struct BackupLocation<'a> {
    dir: PathBuf,
    file_name: std::borrow::Cow<'a, str>,
}

impl<'a> BackupLocation<'a> {
    fn for_core(core: &'a Core) -> Self {
        Self {
            dir: core
                .backup_dir
                .clone()
                .unwrap_or_else(|| super::default_backup_dir(&core.path)),
            file_name: core
                .path
                .file_name()
                .map(|name| name.to_string_lossy())
                .unwrap_or("db".into()),
        }
    }
}

/// 备份大约要占多少：日志并进主库以后，最多是两个文件加起来那么大。
fn backup_size(core: &Core) -> io::Result<u64> {
    Ok(fs::metadata(&core.path)?.len() + wal_len(&core.path)?)
}

fn backup_failed(
    core: &Core,
    backup: &BackupLocation<'_>,
    resuming: bool,
) -> impl Fn(io::Error) -> DbError + use<> {
    let dir = backup.dir.clone();
    let needed = backup_size(core).unwrap_or_default();
    move |source| DbError::BackupFailed {
        resuming,
        dir: dir.clone(),
        needed,
        source,
    }
}

/// 库文件只读时，写事务照样开得成，头一条写语句才失败，那时备份已经留下了。所以先问一句。
fn ensure_writable(core: &Core) -> Result<(), DbError> {
    let read_only = core
        .lock_writer()
        .conn
        .is_readonly(rusqlite::MAIN_DB)
        .map_err(SqlError::from)?;
    if read_only {
        return Err(DbError::Storage {
            path: core.path.clone(),
            reason: super::error::READ_ONLY,
        });
    }
    Ok(())
}

/// 备份留不成就不升级，也不碰主库与日志：目录要建得出、写得进，盘上要放得下。
fn ensure_backup_possible(
    core: &Core,
    backup: &BackupLocation<'_>,
    resuming: bool,
) -> Result<(), DbError> {
    let failed = backup_failed(core, backup, resuming);
    fs::create_dir_all(&backup.dir).map_err(&failed)?;
    let stamp = compact_utc(now_unix_ms());
    let (file, path) = create_unique(&backup.dir, &backup.file_name, &stamp, BACKUP_TEMP_SUFFIX)
        .map_err(|(_, source)| failed(source))?;
    drop(file);
    // 同时在升级的另一个进程可能先一步把它当成残留清掉了。
    #[cfg(test)]
    pause_at(PausePoint::BeforeProbeRemoval);
    remove_backup_probe(&path).map_err(&failed)?;

    // 查不出剩余空间的盘不拦，复制时写不下再停。
    let Ok(free) = free_space(&backup.dir) else {
        return Ok(());
    };
    let needed = backup_size(core).map_err(&failed)?;
    // 上次写到一半被杀留下的，复制之前会清掉，占的地方算得回来。
    let leftover: u64 = unfinished_backups(backup)
        .map_err(&failed)?
        .iter()
        .map(|(_, bytes)| bytes)
        .sum();
    if free + leftover >= needed {
        return Ok(());
    }
    // 上次已经留好同样的一份（留完备份后升级失败，又来一次），不用再占一份的地方。
    if wal_len(&core.path).map_err(&failed)? == 0
        && find_identical_backup(&backup.dir, &backup.file_name, &core.path)?.is_some()
    {
        return Ok(());
    }
    Err(failed(io::Error::new(
        io::ErrorKind::StorageFull,
        format!(
            "盘上只剩 {} MB，备份约需 {} MB",
            free >> 20,
            (needed >> 20) + 1
        ),
    )))
}

/// 写到一半就被杀、断电的备份：只有临时名字，从来不算备份。
fn unfinished_backups(backup: &BackupLocation<'_>) -> io::Result<Vec<(PathBuf, u64)>> {
    let prefix = format!("{}.", backup.file_name);
    let mut found = Vec::new();
    for entry in fs::read_dir(&backup.dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with(&prefix) || !name.ends_with(BACKUP_TEMP_SUFFIX) {
            continue;
        }
        // 列目录之后，另一个打开者可能已经清掉了这份临时文件。
        let file_type = match retry_backup_access_denied(|| {
            #[cfg(test)]
            inject_backup_access_error(BackupAccess::FileType)?;
            entry.file_type()
        }) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            result => result?,
        };
        if !file_type.is_file() {
            continue;
        }
        let bytes = match retry_backup_access_denied(|| {
            #[cfg(test)]
            inject_backup_access_error(BackupAccess::Metadata)?;
            entry.metadata()
        }) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            // 无法估计大小时仍保留这个路径供清理，只把可回收空间按零算。
            result => result.map_or(0, |meta| meta.len()),
        };
        found.push((entry.path(), bytes));
    }
    Ok(found)
}

fn remove_backup_probe(path: &Path) -> io::Result<()> {
    let removed = retry_backup_access_denied(|| {
        #[cfg(test)]
        inject_backup_access_error(BackupAccess::RemoveProbe)?;
        fs::remove_file(path)
    });
    match removed {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// Windows 上文件已标记删除、句柄尚未关闭时，访问同名路径可能暂时报拒绝访问。
/// 每隔 10 毫秒重试一次，最多五次。仍被拒绝就返回实际的错误，其余错误当场返回。
fn retry_backup_access_denied<T>(mut operation: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..5 {
        match operation() {
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                std::thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
    operation()
}

fn free_space(dir: &Path) -> io::Result<u64> {
    #[cfg(test)]
    if let Some(free) = TEST_FREE_SPACE.get() {
        return Ok(free);
    }
    clairmap_platform::source::free_space(dir)
}

#[cfg(test)]
thread_local! {
    /// 测试：假装备份所在的盘只剩这么多字节。
    pub(in crate::infra::db) static TEST_FREE_SPACE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// 模拟 Windows 文件待删除时收到拒绝访问。注入点在实际文件操作内。
    pub(in crate::infra::db) static TEST_BACKUP_ACCESS: std::cell::Cell<Option<(BackupAccess, usize)>> = const { std::cell::Cell::new(None) };
    /// 测试：下一次复制备份写到最后才失败。
    pub(in crate::infra::db) static TEST_COPY_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::infra::db) enum BackupAccess {
    Create,
    FileType,
    Metadata,
    RemoveProbe,
}

#[cfg(test)]
fn inject_backup_access_error(at: BackupAccess) -> io::Result<()> {
    if let Some((operation, remaining)) = TEST_BACKUP_ACCESS.get()
        && at == operation
    {
        TEST_BACKUP_ACCESS.set((remaining > 1).then_some((operation, remaining - 1)));
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

/// 迁移前备份：把 WAL 并入主文件后复制密文文件，不产生明文（NFR-006）。
///
/// 备份必须是一份一致的库，所以：
///
/// 1. `PRAGMA wal_checkpoint(TRUNCATE)` 的结果要检查：别的连接占着读快照、没能做完时，主库文件缺少 WAL 里的已提交事务，
///    不是一份完整的库。SQLite 的忙处理器管不到检查点（遇到旧快照的读者立即返回“忙”），所以按 `busy_timeout`
///    自己重试（`checkpoint_truncate_until`）：多个进程同时启动时彼此的读事务与提交都很短，隔几毫秒就能做完；
///    期限到了仍没做完才返回 [`DbError::Busy`]、中止迁移，不留下任何备份；
/// 2. 检查点之后持有写锁（`BEGIN IMMEDIATE`）再复制，并确认 WAL 仍是空的：其他进程拿不到写锁，主库文件不会在复制中途被改动或检查点；
///    锁内先复查最初的待迁移步骤，全部已提交就结束迁移，部分已提交就跳过备份、继续迁移。若尚无步骤提交且 WAL 不空，
///    放开写锁重新检查点，同样以期限为界；
/// 3. 先写临时文件、`sync_all` 后再改名为正式备份名，复制失败（磁盘写满等）时删除临时文件，
///    `.pre-migrate.bak` 都已复制完成，文件名标明快照的迁移状态；
/// 4. 库的内容与某份已有的备份逐字节相同时（迁移反复失败、每次重新打开都会走到这里）不再生成新的，直接沿用。
fn backup_before_migration(
    core: &Core,
    pending: &[(&ModuleMigrations, &Migration)],
    modules: &[&ModuleMigrations],
    backup: &BackupLocation<'_>,
) -> Result<BackupStatus, DbError> {
    enum BackupAttempt {
        Done(BackupStatus),
        RetryCheckpoint,
    }

    let busy = || DbError::Busy {
        path: core.path.clone(),
    };

    let guard = core.lock_writer();
    let deadline = Instant::now() + core.busy_timeout;
    loop {
        let done =
            checkpoint_truncate_until(&guard.conn, deadline).map_err(
                |err| match SqlError::from(err) {
                    sql if sql.kind() == SqlErrorKind::Busy => busy(),
                    sql => DbError::Sql(sql),
                },
            )?;
        if !done.is_complete() {
            return Err(busy());
        }
        let attempt =
            while_holding_write_lock(&guard.conn, || -> Result<BackupAttempt, DbError> {
                let view = Query::on_writer(&guard.conn);
                let mut committed = 0;
                for (module, step) in pending {
                    committed += usize::from(already_applied(&view, module, step)?);
                }
                if committed == pending.len() {
                    return Ok(BackupAttempt::Done(BackupStatus::UpToDate));
                }
                if committed > 0 {
                    return Ok(BackupAttempt::Done(BackupStatus::Continue));
                }
                let wal_bytes = wal_len(&core.path).map_err(|source| DbError::Io {
                    path: wal_path(&core.path),
                    source,
                })?;
                if wal_bytes != 0 {
                    return Ok(BackupAttempt::RetryCheckpoint);
                }
                fs::create_dir_all(&backup.dir).map_err(|source| DbError::Io {
                    path: backup.dir.clone(),
                    source,
                })?;
                // 写锁内没有别的进程在复制。可以清掉旧残留和并发试写的临时文件，清不掉也继续留备份。
                let leftovers = unfinished_backups(backup).unwrap_or_default();
                #[cfg(test)]
                pause_at(PausePoint::BeforeBackupCleanup);
                for (path, _) in leftovers {
                    let _ = fs::remove_file(path);
                }
                let stamp = compact_utc(now_unix_ms());
                // 待办尚未提交且库里没有进行中的升级记录时，直接按快照版本命名。
                let (snapshot, previous) = upgrade_snapshot(&view, modules)?;
                let resuming = previous.is_some_and(|previous| previous.target != snapshot);
                let marker = if resuming { "-partial" } else { "" };
                let version_tag = format!(".v{snapshot}{marker}");
                publish_backup(
                    &backup.dir,
                    &backup.file_name,
                    &stamp,
                    &version_tag,
                    &core.path,
                )
                .map_err(|error| match error {
                    DbError::Io { source, .. } => backup_failed(core, backup, resuming)(source),
                    other => other,
                })?;
                Ok(BackupAttempt::Done(BackupStatus::Continue))
            })
            .map_err(|err| core.db_error(err))??;
        match attempt {
            BackupAttempt::Done(status) => return Ok(status),
            BackupAttempt::RetryCheckpoint => {}
        }
        if Instant::now() >= deadline {
            return Err(busy());
        }
    }
}

/// 把 `source` 的内容备份到 `dir`：已有逐字节相同的备份就沿用，否则复制出一份新的。返回备份路径。
fn publish_backup(
    dir: &Path,
    file_name: &str,
    stamp: &str,
    version_tag: &str,
    source: &Path,
) -> Result<PathBuf, DbError> {
    if let Some(existing) = find_identical_backup(dir, file_name, source)? {
        return Ok(existing);
    }
    publish_with(dir, file_name, stamp, version_tag, |destination| {
        with_database_file(source, |input| io::copy(input, destination))?;
        #[cfg(test)]
        if TEST_COPY_FAILS.take() {
            return Err(io::ErrorKind::StorageFull.into());
        }
        #[cfg(test)]
        pause_at(PausePoint::BackupUnpublished);
        Ok(())
    })
    .map_err(|(path, source)| DbError::Io { path, source })
}

/// 在 `dir` 里按“先写临时文件、再改名”的方式生成一个备份文件；`fill` 往临时文件里写内容。
///
/// 任何一步失败都删除临时文件，不留下半成品；正式名称不会覆盖已有的文件（同一秒内依次加 `-2`、`-3` ……）。
/// 失败时返回出问题的路径与原因。
fn publish_with(
    dir: &Path,
    file_name: &str,
    stamp: &str,
    version_tag: &str,
    fill: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> Result<PathBuf, (PathBuf, io::Error)> {
    let temp_suffix = format!("{version_tag}{BACKUP_TEMP_SUFFIX}");
    let (mut temp_file, temp_path) = create_unique(dir, file_name, stamp, &temp_suffix)?;
    let written = fill(&mut temp_file).and_then(|()| temp_file.sync_all());
    drop(temp_file);
    if let Err(source) = written {
        let _ = fs::remove_file(&temp_path);
        return Err((temp_path, source));
    }
    // 正式名称：不覆盖已有的文件。持有迁移用的写锁，同一个库不会有第二个进程同时走到这里。
    let suffix = format!("{version_tag}{BACKUP_SUFFIX}");
    for attempt in 1u32..10_000 {
        let target = dir.join(backup_name(file_name, stamp, attempt, &suffix));
        if target.exists() {
            continue;
        }
        return match fs::rename(&temp_path, &target) {
            Ok(()) => Ok(target),
            Err(source) => {
                let _ = fs::remove_file(&temp_path);
                Err((target, source))
            }
        };
    }
    let _ = fs::remove_file(&temp_path);
    Err((
        dir.to_path_buf(),
        io::Error::new(io::ErrorKind::AlreadyExists, "备份文件名已用尽"),
    ))
}

/// `<库文件名>.<UTC 时间戳>[-序号]<后缀>`。
fn backup_name(file_name: &str, stamp: &str, attempt: u32, suffix: &str) -> String {
    if attempt == 1 {
        format!("{file_name}.{stamp}{suffix}")
    } else {
        format!("{file_name}.{stamp}-{attempt}{suffix}")
    }
}

/// 新建一个不与已有文件重名的文件（`create_new`，绝不覆盖）。
fn create_unique(
    dir: &Path,
    file_name: &str,
    stamp: &str,
    suffix: &str,
) -> Result<(fs::File, PathBuf), (PathBuf, io::Error)> {
    for attempt in 1u32..10_000 {
        let target = dir.join(backup_name(file_name, stamp, attempt, suffix));
        match retry_backup_access_denied(|| {
            #[cfg(test)]
            inject_backup_access_error(BackupAccess::Create)?;
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
        }) {
            Ok(file) => return Ok((file, target)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(source) => return Err((target, source)),
        }
    }
    Err((
        dir.to_path_buf(),
        io::Error::new(io::ErrorKind::AlreadyExists, "备份文件名已用尽"),
    ))
}

/// 直接读一个 SQLite 可能正开着的库文件。
///
/// Unix 的文件锁按进程算：关掉指向同一个文件的任何一个句柄，SQLite 在这个进程里占着的主库锁就没了。独占升级
/// （[`needs_search_fence`]）全靠这把锁挡住别的进程，锁一掉两边同时写，库就坏了。所以在 Unix 上打开过的留着不关，
/// 同一个文件只留一个，进程退出时才放。
/// Windows 的锁按句柄算，用完就关。
fn with_database_file<R>(
    path: &Path,
    read: impl FnOnce(&mut &fs::File) -> io::Result<R>,
) -> io::Result<R> {
    #[cfg(unix)]
    {
        use std::io::Seek;
        use std::os::unix::fs::MetadataExt;
        use std::sync::{Mutex, PoisonError};
        static OPENED: Mutex<Vec<((u64, u64), &'static fs::File)>> = Mutex::new(Vec::new());

        let meta = fs::metadata(path)?;
        let id = (meta.dev(), meta.ino());
        let mut opened = OPENED.lock().unwrap_or_else(PoisonError::into_inner);
        let mut file = match opened.iter().find(|(known, _)| *known == id) {
            Some((_, file)) => *file,
            None => {
                let file: &'static fs::File = Box::leak(Box::new(fs::File::open(path)?));
                opened.push((id, file));
                file
            }
        };
        file.rewind()?;
        read(&mut file)
    }
    #[cfg(not(unix))]
    read(&mut &fs::File::open(path)?)
}

/// 库文件与一份备份的内容是否逐字节相同。
pub(super) fn same_content(database: &Path, backup: &Path) -> io::Result<bool> {
    with_database_file(database, |left| {
        same_bytes(left, &mut fs::File::open(backup)?)
    })
}

fn same_bytes(left: &mut impl io::Read, right: &mut impl io::Read) -> io::Result<bool> {
    let (mut a, mut b) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    loop {
        let read_a = read_full(left, &mut a)?;
        let read_b = read_full(right, &mut b)?;
        if read_a != read_b || a[..read_a] != b[..read_b] {
            return Ok(false);
        }
        if read_a == 0 {
            return Ok(true);
        }
    }

    fn read_full(reader: &mut impl io::Read, buffer: &mut [u8]) -> io::Result<usize> {
        let mut filled = 0;
        while filled < buffer.len() {
            match reader.read(&mut buffer[filled..])? {
                0 => break,
                n => filled += n,
            }
        }
        Ok(filled)
    }
}

fn matches_backup_name(entry: &fs::DirEntry, prefix: &str) -> bool {
    let name = entry.file_name();
    let name = name.to_string_lossy();
    name.starts_with(prefix) && name.ends_with(BACKUP_SUFFIX)
}

/// `dir` 里是否已有这个库、内容与 `source` 逐字节相同的完整备份。先比长度，相同的才比内容。
fn find_identical_backup(
    dir: &Path,
    file_name: &str,
    source: &Path,
) -> Result<Option<PathBuf>, DbError> {
    let io_error = |path: &Path| {
        let path = path.to_path_buf();
        move |source: io::Error| DbError::Io { path, source }
    };
    let wanted = fs::metadata(source).map_err(io_error(source))?.len();
    let prefix = format!("{file_name}.");
    for entry in fs::read_dir(dir).map_err(io_error(dir))?.flatten() {
        if !matches_backup_name(&entry, &prefix) {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_file()
            && meta.len() == wanted
            && same_content(source, &path).unwrap_or(false)
        {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::Arc;

    use super::*;

    type Steps = Vec<(&'static str, u32, &'static str)>;
    /// 重放过的（已做的步骤，待做的步骤）。
    pub(super) static KNOWN_OBJECTS: std::sync::Mutex<BTreeMap<(Steps, Steps), ExpectedObjects>> =
        std::sync::Mutex::new(BTreeMap::new());

    use crate::infra::db::default_backup_dir;
    use crate::infra::db::tests::{Env, TST_V2};
    use crate::modules::audit::SqlAuditor;

    #[test]
    fn nfr_006_backup_access_retries_only_permission_denied_and_is_bounded() {
        for (kind, expected_attempts) in [
            (io::ErrorKind::PermissionDenied, 6),
            (io::ErrorKind::StorageFull, 1),
        ] {
            let mut attempts = 0;
            let error = retry_backup_access_denied(|| -> io::Result<()> {
                attempts += 1;
                Err(kind.into())
            })
            .unwrap_err();
            assert_eq!(error.kind(), kind);
            assert_eq!(attempts, expected_attempts);
        }
    }

    #[test]
    fn nfr_006_backup_creation_retries_access_denied_on_the_same_name() {
        let dir = tempfile::tempdir().unwrap();
        TEST_BACKUP_ACCESS.set(Some((BackupAccess::Create, 1)));
        let (_, file) =
            create_unique(dir.path(), "project.db", "stamp", BACKUP_TEMP_SUFFIX).unwrap();
        assert_eq!(file, dir.path().join("project.db.stamp.pre-migrate.tmp"));
    }

    #[test]
    fn nfr_006_backup_listing_retries_access_denied_reading_entry_type() {
        check_unfinished_backup(BackupAccess::FileType);
    }

    #[test]
    fn nfr_006_backup_listing_retries_access_denied_reading_entry_size() {
        check_unfinished_backup(BackupAccess::Metadata);
    }

    fn check_unfinished_backup(access: BackupAccess) {
        let dir = tempfile::tempdir().unwrap();
        let backup = BackupLocation {
            dir: dir.path().to_path_buf(),
            file_name: "project.db".into(),
        };
        let file = dir.path().join("project.db.stamp.pre-migrate.tmp");
        fs::write(&file, b"unfinished").unwrap();
        TEST_BACKUP_ACCESS.set(Some((access, 1)));
        assert_eq!(unfinished_backups(&backup).unwrap(), [(file, 10)]);
    }

    #[test]
    fn arc_005_backup_files_never_overwrite_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let stamp = "20261129T120000Z";
        let names: Vec<String> = (0..3)
            .map(|_| {
                let (_, path) =
                    create_unique(dir.path(), "project.db", stamp, BACKUP_SUFFIX).unwrap();
                path.file_name().unwrap().to_string_lossy().into_owned()
            })
            .collect();
        assert_eq!(
            names,
            [
                "project.db.20261129T120000Z.pre-migrate.bak",
                "project.db.20261129T120000Z-2.pre-migrate.bak",
                "project.db.20261129T120000Z-3.pre-migrate.bak",
            ]
        );

        // 用产品迁移定义验证版本串加最长同秒序号后的文件名仍可用于 Windows。
        let project = Env::project_kind();
        for (file_name, modules) in [
            (
                "global.db",
                with_sys(&crate::modules::project::global_db_modules()),
            ),
            (
                "project.db",
                with_sys(&crate::modules::project_db_modules(&project)),
            ),
        ] {
            let suffix = format!(".v{}-partial{BACKUP_SUFFIX}", target_version(&modules));
            let name = backup_name(file_name, stamp, 9_999, &suffix);
            assert!(name.encode_utf16().count() <= 255);
            assert!(
                name.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            );
        }
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn nfr_006_a_backup_is_published_by_renaming_a_finished_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let stamp = "20261129T120000Z";
        let first = publish_with(dir.path(), "project.db", stamp, "", |file| {
            file.write_all(b"first")
        })
        .unwrap();
        // 同一秒内的第二份不覆盖第一份
        let second = publish_with(dir.path(), "project.db", stamp, "", |file| {
            file.write_all(b"second")
        })
        .unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"first");
        assert_eq!(fs::read(&second).unwrap(), b"second");
        assert_eq!(
            entries(dir.path()),
            [
                "project.db.20261129T120000Z-2.pre-migrate.bak",
                "project.db.20261129T120000Z.pre-migrate.bak",
            ],
            "没有临时文件残留"
        );
    }

    #[test]
    fn nfr_006_a_failed_copy_leaves_no_half_written_backup() {
        let dir = tempfile::tempdir().unwrap();
        let stamp = "20261129T120000Z";
        let failure = publish_with(dir.path(), "project.db", stamp, "", |file| {
            file.write_all(b"partial")?;
            Err(io::Error::other("磁盘已满（测试注入）"))
        });
        assert!(failure.is_err());
        assert!(
            entries(dir.path()).is_empty(),
            "复制中途失败：既没有半个 .bak，也没有临时文件：{:?}",
            entries(dir.path())
        );
    }

    #[test]
    fn nfr_006_an_identical_backup_is_reused_instead_of_copied_again() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("project.db");
        let backups = dir.path().join("backups");
        fs::create_dir_all(&backups).unwrap();
        fs::write(&source, vec![7u8; 200_000]).unwrap();

        let first =
            publish_backup(&backups, "project.db", "20261129T120000Z", "", &source).unwrap();
        // 内容没变：沿用，不管时间戳是什么
        let again =
            publish_backup(&backups, "project.db", "20261129T120005Z", "", &source).unwrap();
        assert_eq!(first, again);
        assert_eq!(entries(&backups).len(), 1);

        // 内容变了（长度相同，只改一个字节）：生成新的备份
        let mut changed = vec![7u8; 200_000];
        changed[150_000] = 8;
        fs::write(&source, &changed).unwrap();
        let third =
            publish_backup(&backups, "project.db", "20261129T120010Z", "", &source).unwrap();
        assert_ne!(first, third);
        assert_eq!(entries(&backups).len(), 2);
        assert_eq!(fs::read(&third).unwrap(), changed);
    }

    #[test]
    fn nfr_006_backup_skips_steps_committed_since_the_initial_snapshot() {
        let env = Env::new();
        let old = env.open_project();
        let step = &TST_V2.steps[1];
        assert!(!read_applied(&old.core).unwrap()[TST_V2.module].contains_key(&step.version));

        // 另一连接在初次读版本与取得备份写锁之间完成升级。
        let _upgraded = env
            .open_with(
                "project.db",
                Env::project_kind(),
                Arc::new(SqlAuditor::new()),
                &[&TST_V2],
            )
            .expect("另一连接先完成升级");
        let dir = default_backup_dir(&env.path("project.db"));
        let before = entries(&dir);
        assert_eq!(before.len(), 1);
        let audit = crate::modules::audit::migrations(&Env::project_kind());
        assert_eq!(
            backup_before_migration(
                &old.core,
                &[(&TST_V2, step)],
                &[&SYS, audit, &TST_V2],
                &BackupLocation::for_core(&old.core),
            )
            .expect("锁内复查版本"),
            BackupStatus::UpToDate
        );
        assert_eq!(entries(&dir), before);
    }

    #[test]
    fn arc_005_checksum_ignores_line_ending_style() {
        let lf = Migration {
            version: 1,
            name: "a",
            sql: "CREATE TABLE x_y (a TEXT) STRICT;\nCREATE INDEX x_i ON x_y(a);\n",
        };
        let crlf = Migration {
            sql: "CREATE TABLE x_y (a TEXT) STRICT;\r\nCREATE INDEX x_i ON x_y(a);\r\n",
            ..lf
        };
        assert_eq!(lf.checksum(), crlf.checksum());
        assert_eq!(lf.checksum().len(), 64);
        let changed = Migration {
            sql: "CREATE TABLE x_y (a TEXT NOT NULL) STRICT;\nCREATE INDEX x_i ON x_y(a);\n",
            ..lf
        };
        assert_ne!(lf.checksum(), changed.checksum());
    }

    #[test]
    fn arc_005_definitions_must_be_contiguous_and_well_named() {
        static GOOD_STEPS: [Migration; 2] = [
            Migration {
                version: 1,
                name: "init",
                sql: "SELECT 1;",
            },
            Migration {
                version: 2,
                name: "more",
                sql: "SELECT 2;",
            },
        ];
        let good = ModuleMigrations {
            module: "tst",
            tables: &[],
            steps: &GOOD_STEPS,
        };
        assert!(validate_definitions(&[&SYS, &good]).is_ok());

        static GAP: [Migration; 2] = [
            Migration {
                version: 1,
                name: "init",
                sql: "SELECT 1;",
            },
            Migration {
                version: 3,
                name: "skip",
                sql: "SELECT 2;",
            },
        ];
        let gap = ModuleMigrations {
            module: "tst",
            tables: &[],
            steps: &GAP,
        };
        assert!(matches!(
            validate_definitions(&[&gap]),
            Err(MigrationError::InvalidDefinition { .. })
        ));
        let duplicate = ModuleMigrations {
            module: "sys",
            tables: &[],
            steps: &[],
        };
        assert!(
            validate_definitions(&[&SYS, &duplicate]).is_err(),
            "模块键重复"
        );
        let bad_key = ModuleMigrations {
            module: "Tst1",
            tables: &[],
            steps: &[],
        };
        assert!(validate_definitions(&[&bad_key]).is_err());
    }

    #[test]
    fn arc_005_applied_records_are_checked_against_the_program() {
        static STEPS: [Migration; 1] = [Migration {
            version: 1,
            name: "init",
            sql: "SELECT 1;",
        }];
        let module = ModuleMigrations {
            module: "tst",
            tables: &[],
            steps: &STEPS,
        };
        let modules = [&module];

        let mut applied = Applied::new();
        applied
            .entry("tst".to_string())
            .or_default()
            .insert(1, STEPS[0].checksum());
        assert_eq!(check_applied(&modules, &applied), Ok(()));

        // 版本比程序新
        applied
            .entry("tst".to_string())
            .or_default()
            .insert(2, "0".repeat(64));
        assert!(matches!(
            check_applied(&modules, &applied),
            Err(MigrationError::TooNew {
                db_version: 2,
                known_version: 1,
                ..
            })
        ));

        // 校验和不符
        let mut changed = Applied::new();
        changed
            .entry("tst".to_string())
            .or_default()
            .insert(1, "f".repeat(64));
        assert!(matches!(
            check_applied(&modules, &changed),
            Err(MigrationError::ChecksumMismatch { version: 1, .. })
        ));

        // 不认识的模块；模块名经过净化再进入错误信息
        let mut unknown = Applied::new();
        unknown
            .entry("项目 机密".to_string())
            .or_default()
            .insert(1, "0".repeat(64));
        match check_applied(&modules, &unknown) {
            Err(MigrationError::UnknownModule { module }) => {
                assert!(module.is_ascii(), "{module}");
            }
            other => panic!("期望 UnknownModule，实际 {other:?}"),
        }
    }
}
