//! `doctor` 的状态检查（PLT-011）：主密钥能读且 `key_id` 一致、`client.json` 能解开、`global.db` 能打开、
//! 有无待执行的迁移、处于 `creating` / `deleting` 的项目、注册表里的项目缺少 `project.key` 或 `project.db`；
//! 当前项目的 OCR 缓存统计（ADR-0038 D89：只读打开该项目的库，只取项数、行数与字节数）。
//!
//! 全程只读：不迁移、不做启动恢复、不初始化、不写任何审计事件。主密钥只在内存里用来解开 `client.json` 与派生全局库密钥，
//! 报告里只有路径、编码、级别与不含秘密的说明。库以只读方式打开；WAL 模式的库即使只读打开，SQLite 也可能在库旁
//! 创建 `-wal`、`-shm` 辅助文件，它们不改变库的内容。

use std::path::Path;

use clairmap_contracts::system::{DoctorFinding, DoctorOcrCache, FindingLevel};

use super::codes;
use crate::infra::crypto::keystore::{
    CLIENT_RECORD_FILE, KEY_IMPORT_PENDING_FILE, KeyError, MasterKey, PROJECT_KEY_FILE,
    load_client, load_master_key_scoped, read_import_marker,
};
use crate::infra::db::{DbError, DbKind, MigrationStatus, ModuleVersion, ReadOnlyDb};
use crate::infra::ids::is_uuid_v7;
use crate::modules::project::{
    self, PROJECT_DB_FILE, PROJECTS_DIR, ProjectError, ProjectState, RegistryEntry, project_dir,
};
use crate::paths::Locations;
use crate::runtime::{GLOBAL_DB_FILE, KeyDirScope, data_present, exists};

const ROLLBACK_ADVICE: &str = "回滚时按旧版程序所带的迁移版本匹配，取该版本最新的一份完整备份";
const UNRECORDED_START_ADVICE: &str = "起点未记录，按旧版程序的迁移版本核对";

/// 从磁盘列举备份。只有存在可用于回滚的备份时才读活库中的升级起点。
pub(super) fn check_migration_backups(
    data_dir: &Path,
    master: Option<&MasterKey>,
    out: &mut Vec<DoctorFinding>,
) {
    let global = data_dir.join(GLOBAL_DB_FILE);
    report_migration_backups(
        &global,
        || {
            let db = ReadOnlyDb::open(&global, &master?.global_db_key(), DbKind::Global).ok()?;
            db.migration_rollback_version(&project::global_db_modules())
                .ok()
        },
        out,
    );
    for id in project::project_dirs_on_disk(data_dir).unwrap_or_default() {
        let path = project_dir(data_dir, &id).join(PROJECT_DB_FILE);
        report_migration_backups(
            &path,
            || {
                let db = project::open_project_db_inspect(master?, data_dir, &id).ok()?;
                let kind = DbKind::Project {
                    project_id: id.clone(),
                };
                db.migration_rollback_version(&project::project_db_modules(&kind))
                    .ok()
            },
            out,
        );
    }
}

fn report_migration_backups(
    db_path: &Path,
    rollback_version: impl FnOnce() -> Option<Option<String>>,
    out: &mut Vec<DoctorFinding>,
) {
    // 外层表示能否从活库核对，内层表示是否记录了起点。
    let mut start_unrecorded = false;
    let backups = ReadOnlyDb::migration_backups(db_path, || {
        let version = rollback_version()?;
        start_unrecorded = version.is_none();
        version
    });
    for backup in backups {
        let fix = if start_unrecorded && backup.version.is_some() && !backup.partial {
            UNRECORDED_START_ADVICE
        } else {
            ROLLBACK_ADVICE
        };
        let message = match backup.version {
            Some(version) if backup.partial => format!("迁移备份 v{version}（半成品）"),
            Some(version) if backup.recommended => {
                format!("迁移备份 v{version}（完整旧版，建议用于本次回滚）")
            }
            Some(version) => format!("迁移备份 v{version}"),
            None => "迁移备份（版本未知）".to_string(),
        };
        out.push(finding(
            codes::MIGRATION_BACKUP,
            FindingLevel::Info,
            message,
            fix,
            Some(&backup.path),
        ));
    }
}

fn finding(
    code: &str,
    level: FindingLevel,
    message: String,
    fix: &str,
    path: Option<&Path>,
) -> DoctorFinding {
    DoctorFinding {
        code: code.to_string(),
        level,
        message,
        fix: Some(fix.to_string()),
        path: path.map(|path| path.display().to_string()),
    }
}

/// 检查主密钥之后的全部状态。`master_key_present` 为真（`master.key` 是普通的非空文件）时才调用；
/// `key_dir_has_errors` 表示密钥目录的权限检查已有错误级发现（这时不去读密钥，只加一条说明）。
/// `pages`：逐页核对全局库与各项目库的文件。当前项目的 OCR 缓存统计取得到时写进 `cache`（报告的 `ocr_cache`）。
pub(super) fn check(
    locations: &Locations,
    key_dir_has_errors: bool,
    pages: bool,
    out: &mut Vec<DoctorFinding>,
    cache: &mut Option<DoctorOcrCache>,
) -> Option<MasterKey> {
    let key_dir = &locations.key_dir.path;
    let data_dir = &locations.data_dir.path;

    if key_dir_has_errors {
        out.push(finding(
            codes::DEEP_CHECK_SKIPPED,
            FindingLevel::Info,
            "密钥目录存在错误级问题，未读取主密钥，因此没有检查 client.json 与数据库".to_string(),
            "先按上面的修复建议处理密钥目录，再重新运行 clairmap doctor",
            Some(key_dir),
        ));
        return None;
    }

    // 与数据目录重合时，数据目录里的条目不是密钥，不按密钥的要求检查权限（与 `init` 的读取一致）。
    let scope = KeyDirScope::new(locations);
    let master = match load_master_key_scoped(key_dir, &|entry| scope.is_data_entry(entry)) {
        Ok((master, _)) => master,
        // 缺失已由前面的元数据检查报告。
        Err(KeyError::NotFound { .. }) => return None,
        Err(error) => {
            let master_path = locations.master_key_path();
            // 内容不完整、又没有任何数据依赖它：上次创建被中断，删除后重新初始化即可；否则只能从备份恢复。
            let interrupted = matches!(error, KeyError::Format { .. }) && !data_present(data_dir);
            out.push(finding(
                codes::MASTER_KEY_UNREADABLE,
                FindingLevel::Error,
                format!("无法读取主密钥文件：{error}"),
                &super::unusable_master_key_fix(&master_path, !interrupted),
                Some(&master_path),
            ));
            return None;
        }
    };

    check_import_marker(key_dir, &master, out);

    // client.json
    let client_path = data_dir.join(CLIENT_RECORD_FILE);
    let global_path = data_dir.join(GLOBAL_DB_FILE);
    let client_present = exists(&client_path);
    let global_present = exists(&global_path);
    let projects_present = exists(&data_dir.join(PROJECTS_DIR));
    if client_present {
        if let Err(error) = load_client(data_dir, &master) {
            out.push(finding(
                codes::CLIENT_RECORD_INVALID,
                FindingLevel::Error,
                format!("客户端记录 client.json 无法使用：{error}"),
                "确认 --key-dir 指向创建这份数据时使用的密钥目录；文件损坏时从备份恢复 client.json 与密钥目录",
                Some(&client_path),
            ));
        }
    } else if global_present || projects_present {
        out.push(finding(
            codes::CLIENT_RECORD_MISSING,
            FindingLevel::Error,
            format!(
                "数据目录 {} 已有数据，但找不到客户端记录 client.json；没有它无法确定本机身份",
                data_dir.display()
            ),
            "从备份恢复 client.json；没有备份时数据仍可读，但需要先备份数据目录，再移走它重新初始化",
            Some(&client_path),
        ));
    }

    // global.db
    if !global_present {
        if projects_present {
            out.push(finding(
                codes::GLOBAL_DB_MISSING,
                FindingLevel::Error,
                format!(
                    "找不到全局库 {}，但数据目录里有项目目录：项目注册表已丢失",
                    global_path.display()
                ),
                &format!("从备份恢复 global.db。{ROLLBACK_ADVICE}。恢复之前，需要数据的命令会拒绝继续，不会新建注册表与默认项目"),
                Some(&global_path),
            ));
        } else {
            out.push(finding(
                codes::INIT_INCOMPLETE,
                FindingLevel::Info,
                "初始化尚未完成：主密钥已生成，但客户端记录或全局库还没有建立".to_string(),
                "运行 clairmap init 补齐（已有的主密钥与记录不会被覆盖）",
                Some(data_dir),
            ));
        }
        return Some(master);
    }
    check_global_db(locations, &master, &global_path, pages, out, cache);
    Some(master)
}

/// 主密钥导入的待补记标记（SEC-014，ADR-0033 第 5 节第 5 条）：属于当前主密钥的报告为“有一条待补记的导入记录”；
/// 属于另一把主密钥或读不出的报警告（不会补记，也不会自动删除）。doctor 只读，不补记。
fn check_import_marker(
    key_dir: &Path,
    master: &crate::infra::crypto::keystore::MasterKey,
    out: &mut Vec<DoctorFinding>,
) {
    let path = key_dir.join(KEY_IMPORT_PENDING_FILE);
    match read_import_marker(key_dir) {
        Ok(None) => {}
        Ok(Some(marker)) if marker.key_id == master.key_id() => out.push(finding(
            codes::KEY_IMPORT_PENDING,
            FindingLevel::Info,
            format!(
                "有一条待补记的主密钥导入记录（导入时间 {}）：导入时还没有全局库，审计事件尚未写入",
                marker.imported_at
            ),
            "运行任意写命令（如 clairmap init）即可补记到全局审计链，补记后标记自动删除；doctor 只读，不补记",
            Some(&path),
        )),
        Ok(Some(marker)) => out.push(finding(
            codes::KEY_IMPORT_PENDING_MISMATCH,
            FindingLevel::Warning,
            format!(
                "待补记的主密钥导入记录属于另一把主密钥（记录的主密钥 ID 为 {}，当前为 {}）：不会补记，也不会自动删除",
                marker.key_id,
                master.key_id()
            ),
            "确认那次导入之后是否换过 master.key；确认这条导入记录不再需要补记时，把标记文件移走",
            Some(&path),
        )),
        Err(error) => out.push(finding(
            codes::KEY_IMPORT_PENDING_MISMATCH,
            FindingLevel::Warning,
            format!("主密钥导入的待补记标记读不出：{error}；不会补记，也不会自动删除"),
            "标记可能被改动过；确认这条导入记录不再需要补记时，把标记文件移走",
            Some(&path),
        )),
    }
}

/// 全局库打不开时的发现代码与修复建议。只有完整性失败（密钥不对或文件损坏，SQLCipher 不区分两者）才建议核对密钥目录、
/// 从备份恢复；库被占用、磁盘与权限问题是暂时的或环境的，建议恢复备份只会误导用户（DB-06、PLT-011）。
fn open_failure_advice(error: &DbError) -> (&'static str, &'static str) {
    match error {
        DbError::Integrity { .. } => (
            codes::GLOBAL_DB_INTEGRITY,
            "确认 --key-dir 指向创建这份数据时使用的密钥目录。文件损坏时从 backups 目录的备份恢复 global.db。回滚时按旧版程序所带的迁移版本匹配，取该版本最新的一份完整备份",
        ),
        DbError::Busy { .. } => (
            codes::GLOBAL_DB_UNREADABLE,
            "数据库正被其他进程占用（另一个 clairmap 命令、备份软件或杀毒软件）：稍后重试，或关闭占用它的程序；文件没有被判定为损坏，不需要恢复备份",
        ),
        DbError::Storage { .. } | DbError::CannotOpen { .. } => (
            codes::GLOBAL_DB_UNREADABLE,
            "检查数据目录所在磁盘的剩余空间、读写权限与是否只读，再重试；文件没有被判定为损坏，先不要从备份恢复",
        ),
        _ => (
            codes::GLOBAL_DB_UNREADABLE,
            "确认路径与权限正确。文件损坏时从 backups 目录的备份恢复 global.db。回滚时按旧版程序所带的迁移版本匹配，取该版本最新的一份完整备份",
        ),
    }
}

fn check_global_db(
    locations: &Locations,
    master: &crate::infra::crypto::keystore::MasterKey,
    global_path: &Path,
    pages: bool,
    out: &mut Vec<DoctorFinding>,
    cache: &mut Option<DoctorOcrCache>,
) {
    let data_dir = &locations.data_dir.path;
    let key = master.global_db_key();
    let db = match ReadOnlyDb::open(global_path, &key, DbKind::Global) {
        Ok(db) => db,
        Err(error) => {
            let (code, fix) = open_failure_advice(&error);
            out.push(finding(
                code,
                FindingLevel::Error,
                format!("全局库无法打开：{error}"),
                fix,
                Some(global_path),
            ));
            return;
        }
    };

    if pages && let Err(error @ DbError::Integrity { .. }) = db.check_pages() {
        let (code, fix) = open_failure_advice(&error);
        out.push(finding(
            code,
            FindingLevel::Error,
            "全局库的文件里有读不出的页：用得着那一处的命令会报完整性检查失败".to_owned(),
            fix,
            Some(global_path),
        ));
    }

    // 迁移：库里的版本与程序内嵌的版本对照。
    let modules = project::global_db_modules();
    let status = match db.migration_status(&modules) {
        Ok(status) => status,
        Err(error) => {
            out.push(finding(
                codes::GLOBAL_DB_UNREADABLE,
                FindingLevel::Error,
                format!("无法读取全局库的迁移记录：{error}"),
                "确认文件没有损坏；必要时从备份恢复 global.db",
                Some(global_path),
            ));
            return;
        }
    };
    let registry_ready = report_migrations(&status, global_path, out);

    // 磁盘上的项目目录：用来发现“注册表丢了”（空库、替换成空库的备份）与没人认领的目录。读不了就当没有（只是少一类发现）。
    let on_disk = project::project_dirs_on_disk(data_dir).unwrap_or_default();

    // 项目：只在注册表已建立时检查。
    if !registry_ready {
        // 库是空的（`prj` 还没迁移，如只拷了没带 -wal 的 global.db），而磁盘上有项目目录：注册表丢失。
        let registry_unbuilt = status
            .pending
            .iter()
            .any(|entry| entry.module == project::GLOBAL_MIGRATIONS.module);
        if registry_unbuilt && !on_disk.is_empty() {
            out.push(registry_lost_finding(data_dir, global_path, on_disk.len()));
        }
        return;
    }
    match db.read(project::registry_entries) {
        Ok(Some(entries)) => {
            if entries.is_empty() && !on_disk.is_empty() {
                out.push(registry_lost_finding(data_dir, global_path, on_disk.len()));
            } else {
                check_orphans(data_dir, &entries, &on_disk, out);
            }
            check_projects(master, data_dir, &entries, pages, out);
            if let Some(stats) =
                current_project(&db, &entries).and_then(|id| ocr_cache_stats(master, data_dir, id))
            {
                out.extend(ocr_cache_finding(&stats));
                *cache = Some(stats);
            }
            out.extend(llm_findings(&db));
            let has_default = entries.iter().any(|entry| {
                entry.is_default
                    && matches!(entry.state, ProjectState::Active | ProjectState::Archived)
            });
            let pending = entries.iter().any(|entry| entry.state.is_pending());
            if !has_default && !pending {
                out.push(finding(
                    codes::INIT_INCOMPLETE,
                    FindingLevel::Info,
                    "初始化尚未完成：全局库里还没有默认项目".to_string(),
                    "运行 clairmap init 补齐（已有的主密钥与记录不会被覆盖）",
                    Some(global_path),
                ));
            }
        }
        Ok(None) => {}
        Err(error) => out.push(finding(
            codes::GLOBAL_DB_UNREADABLE,
            FindingLevel::Error,
            format!("无法读取项目注册表：{error}"),
            "确认文件没有损坏；必要时从备份恢复 global.db",
            Some(global_path),
        )),
    }
}

/// 全局库里没有任何项目登记，磁盘上却有项目目录。运行时对这种状态拒绝继续（不新建注册表与默认项目）。
fn registry_lost_finding(data_dir: &Path, global_path: &Path, projects: usize) -> DoctorFinding {
    finding(
        codes::GLOBAL_DB_EMPTY,
        FindingLevel::Error,
        format!(
            "全局库里没有任何项目登记，但数据目录的 projects 下有 {projects} 个项目目录：项目注册表已丢失，或被替换成了空库"
        ),
        &format!(
            "从备份恢复 global.db（备份要连同它旁边的 global.db-wal 一起复制，或在 clairmap 完全退出后复制）；\
             在恢复之前，需要数据的命令会拒绝继续，不会新建注册表与默认项目；\
             确认这些项目目录可以丢弃时，先移走 {} 再运行 clairmap init",
            data_dir.join(PROJECTS_DIR).display()
        ),
        Some(global_path),
    )
}

/// 注册表里没有登记的项目目录（注册表非空时才逐个报告；空注册表由 [`registry_lost_finding`] 一条说明）。
fn check_orphans(
    data_dir: &Path,
    entries: &[RegistryEntry],
    on_disk: &[String],
    out: &mut Vec<DoctorFinding>,
) {
    for id in on_disk {
        if entries.iter().any(|entry| &entry.id == id) {
            continue;
        }
        let dir = project_dir(data_dir, id);
        out.push(finding(
            codes::PROJECT_ORPHAN_DIR,
            FindingLevel::Error,
            format!("项目目录 {id} 在注册表里没有登记：它的名称、别名与状态已经找不到，也不会被列出、选择或清理"),
            "从备份恢复 global.db，让这个项目登记回来；确认它不再需要时，手动移走该目录",
            Some(&dir),
        ));
    }
}

fn versions(list: &[ModuleVersion]) -> String {
    list.iter()
        .map(|entry| {
            format!(
                "{}（库 v{}，程序 v{}）",
                entry.module, entry.db_version, entry.known_version
            )
        })
        .collect::<Vec<_>>()
        .join("、")
}

/// 报告迁移状况；返回项目注册表是否已经可读（`prj` 的迁移已应用且没有更严重的问题）。
fn report_migrations(
    status: &MigrationStatus,
    global_path: &Path,
    out: &mut Vec<DoctorFinding>,
) -> bool {
    if !status.too_new.is_empty() || !status.unknown_modules.is_empty() {
        let mut parts = Vec::new();
        if !status.too_new.is_empty() {
            parts.push(format!("版本高于本程序：{}", versions(&status.too_new)));
        }
        if !status.unknown_modules.is_empty() {
            parts.push(format!(
                "本程序不认识的模块：{}",
                status.unknown_modules.join("、")
            ));
        }
        out.push(finding(
            codes::DB_TOO_NEW,
            FindingLevel::Error,
            format!("全局库由更新版本的程序写入（{}）", parts.join("；")),
            "升级 clairmap 到支持它的版本；不要用旧版本继续写入",
            Some(global_path),
        ));
    }
    if !status.checksum_mismatch.is_empty() {
        let list = status
            .checksum_mismatch
            .iter()
            .map(|(module, version)| format!("{module} v{version}"))
            .collect::<Vec<_>>()
            .join("、");
        out.push(finding(
            codes::DB_MIGRATION_MISMATCH,
            FindingLevel::Error,
            format!("全局库中已应用的迁移与程序内嵌的内容不一致：{list}（已发布的迁移不得修改）"),
            "确认使用的是官方发布的程序；怀疑数据库被改动时从备份恢复 global.db",
            Some(global_path),
        ));
    }
    if status.incomplete {
        out.push(finding(
            codes::DB_MIGRATION_MISMATCH,
            FindingLevel::Error,
            "全局库里有表，却缺了对应的版本记录或库的身份：库不完整，程序不会升级它，也不会当成新库".to_owned(),
            "从备份恢复 global.db",
            Some(global_path),
        ));
    }
    if !status.pending.is_empty() {
        out.push(finding(
            codes::MIGRATIONS_PENDING,
            FindingLevel::Warning,
            format!("全局库有待执行的迁移：{}", versions(&status.pending)),
            "运行任意需要数据的命令（如 clairmap client info）会自动迁移，迁移前先备份库文件；doctor 不会迁移",
            Some(global_path),
        ));
    }
    let prj_pending = status
        .pending
        .iter()
        .any(|entry| entry.module == project::GLOBAL_MIGRATIONS.module);
    status.too_new.is_empty()
        && status.unknown_modules.is_empty()
        && !status.damaged()
        && !prj_pending
}

/// 当前项目（PRJ-004 的规则，去掉命令级覆盖）：`project use` 的上下文所指的项目仍可用（`active` 或 `archived`）时是它，
/// 否则是默认项目。读不到上下文时按没有设定；都没有为 `None`。
fn current_project<'a>(db: &ReadOnlyDb, entries: &'a [RegistryEntry]) -> Option<&'a str> {
    let usable = |entry: &&RegistryEntry| {
        matches!(entry.state, ProjectState::Active | ProjectState::Archived)
            && is_uuid_v7(&entry.id)
    };
    let context = db.read(project::context_project).ok().flatten();
    context
        .and_then(|id| entries.iter().filter(usable).find(|entry| entry.id == id))
        .or_else(|| entries.iter().filter(usable).find(|entry| entry.is_default))
        .map(|entry| entry.id.as_str())
}

/// 当前项目的 OCR 缓存统计（ADR-0038 D89）：只读打开项目库（不迁移、不做启动恢复），只取项数、行数与字节数。
/// 项目密钥或项目库缺失（[`check_projects`] 已报告）、库打不开、还没有缓存表（解析模块的迁移待执行）时静默跳过：
/// 这一项只是提示，原因由别的检查项报告。
fn ocr_cache_stats(
    master: &crate::infra::crypto::keystore::MasterKey,
    data_dir: &Path,
    project_id: &str,
) -> Option<DoctorOcrCache> {
    let dir = project_dir(data_dir, project_id);
    if !exists(&dir.join(PROJECT_KEY_FILE)) || !exists(&dir.join(PROJECT_DB_FILE)) {
        return None;
    }
    let db = project::open_project_db_inspect(master, data_dir, project_id).ok()?;
    let (entries, lines, bytes) = db.read(crate::modules::parse::ocr_cache_stats).ok()?;
    Some(DoctorOcrCache {
        project_id: project_id.to_string(),
        entries,
        lines,
        bytes,
    })
}

/// `OCR_CACHE`（提示）：缓存有内容时报项数、行数与大小；缓存是空的不报（报告的 `ocr_cache` 照常给出计数）。
/// 只有项目 ID 与计数，不含文档、图片与识别出的文字。
fn ocr_cache_finding(stats: &DoctorOcrCache) -> Option<DoctorFinding> {
    (stats.entries > 0).then(|| DoctorFinding {
        code: codes::OCR_CACHE.to_string(),
        level: FindingLevel::Info,
        message: format!(
            "当前项目 {} 的 OCR 缓存有 {} 项、{} 行文字，约 {} 字节：同一份文档重新解析时，识别过的图片直接取用缓存，不再识别",
            stats.project_id, stats.entries, stats.lines, stats.bytes
        ),
        fix: Some(
            "不需要处理；要释放这部分空间或让图片重新识别，运行 clairmap parse clear-cache（只清缓存，不改已有的解析结果）"
                .to_string(),
        ),
        path: None,
    })
}

/// `LLM_CONFIG_NOTICE`（公网地址的提醒是警告，在线服务的说明是提示）：模型配置的出机提醒（LLM-002，ADR-0041 D107），每套配置每条提醒一项；只有配置名与提醒，
/// 没有 Base URL 与地址。读不了（如语义分析模块的迁移还没执行）时不报。
fn llm_findings(db: &ReadOnlyDb) -> Vec<DoctorFinding> {
    db.read(crate::modules::llm::config::doctor_warnings)
        .unwrap_or_default()
        .into_iter()
        .map(|(name, warning)| DoctorFinding {
            code: codes::LLM_CONFIG_NOTICE.to_string(),
            // 在线服务的提醒只是说明现状（提示）；公网地址的两条是警告。
            level: if warning.code == "online_gated" { FindingLevel::Info } else { FindingLevel::Warning },
            message: format!("模型配置 {name}：{}", warning.message),
            fix: Some(match warning.code.as_str() {
                "online_gated" => "不需要处理；在线服务现在只能用 clairmap llm test 做连通测试".to_string(),
                "plain_http_public" => format!(
                    "改用 https:// 的地址：clairmap llm config-add {name} --replace 重新加入（API Key 不给就沿用原来的）"
                ),
                _ => "确认服务器是你自己的；内容不想以明文经过公网时，改用 HTTPS 或放到内网".to_string(),
            }),
            path: None,
        })
        .collect()
}

/// 一个项目库坏在哪；没坏、或只是正被占用、读不了的返回 `None`（那些情形用它的命令自己会说清）。
fn project_db_damage(
    master: &MasterKey,
    data_dir: &Path,
    project_id: &str,
    pages: bool,
) -> Option<String> {
    let db = match project::open_project_db_inspect(master, data_dir, project_id) {
        Ok(db) => db,
        Err(ProjectError::Db(error @ DbError::Integrity { .. })) => {
            return Some(format!("打不开：{error}"));
        }
        Err(_) => return None,
    };
    let modules = crate::modules::project_db_modules(&DbKind::Project {
        project_id: project_id.to_owned(),
    });
    match db.migration_status(&modules) {
        Ok(status) if status.damaged() => {
            return Some("版本记录缺了或被改动，和库里的表对不上，或者库是空的".to_owned());
        }
        Err(DbError::Sql(error)) if error.is_structural_damage() => {
            return Some("版本记录读不出来".to_owned());
        }
        _ => {}
    }
    (pages && matches!(db.check_pages(), Err(DbError::Integrity { .. })))
        .then(|| "文件里有读不出的页，用得着那一处的命令会报完整性检查失败".to_owned())
}

fn check_projects(
    master: &MasterKey,
    data_dir: &Path,
    entries: &[RegistryEntry],
    pages: bool,
    out: &mut Vec<DoctorFinding>,
) {
    for entry in entries {
        if !is_uuid_v7(&entry.id) {
            out.push(finding(
                codes::PROJECT_ID_INVALID,
                FindingLevel::Error,
                "项目注册表里有一行的项目 ID 不是合法的 UUIDv7，已跳过对它的检查".to_string(),
                "注册表可能被改动过；从备份恢复 global.db",
                None,
            ));
            continue;
        }
        let dir = project_dir(data_dir, &entry.id);
        match entry.state {
            ProjectState::Creating => out.push(finding(
                codes::PROJECT_CREATING,
                FindingLevel::Warning,
                format!("项目 {} 的创建没有完成（状态 creating）", entry.id),
                &format!(
                    "下次运行需要数据的命令时，启动恢复会回滚这次创建（doctor 不会恢复）；若另一个终端正在创建项目，等它结束即可。\
                     如果每次运行都提示回滚失败，通常是 {} 里的文件被杀毒软件、索引服务或资源管理器占用：关闭占用后重试，\
                     或手动删除该目录后再运行命令",
                    dir.display()
                ),
                Some(&dir),
            )),
            ProjectState::Deleting => {
                let key_gone = !exists(&dir.join(PROJECT_KEY_FILE));
                out.push(finding(
                    codes::PROJECT_DELETING,
                    FindingLevel::Warning,
                    format!(
                        "项目 {} 的删除没有完成（状态 deleting；项目密钥{}）",
                        entry.id,
                        if key_gone { "已销毁" } else { "还在" }
                    ),
                    &format!(
                        "下次运行需要数据的命令时，启动恢复会把删除做完（doctor 不会恢复）；若另一个终端正在删除项目，等它结束即可。\
                         如果每次运行都提示删除没有做完，通常是 {} 里的文件被杀毒软件、索引服务或资源管理器占用：关闭占用后重试，\
                         或手动删除该目录后再运行命令（销毁记录会照常补写）",
                        dir.display()
                    ),
                    Some(&dir),
                ));
            }
            ProjectState::Other => out.push(finding(
                codes::PROJECT_STATE_UNKNOWN,
                FindingLevel::Warning,
                format!("项目 {} 的状态本程序不认识，可能由更新版本的程序写入", entry.id),
                "升级 clairmap 到支持它的版本",
                Some(&dir),
            )),
            ProjectState::Active | ProjectState::Archived => {
                let key = dir.join(PROJECT_KEY_FILE);
                if !exists(&key) {
                    out.push(finding(
                        codes::PROJECT_KEY_MISSING,
                        FindingLevel::Error,
                        format!(
                            "项目 {} 已登记，但项目密钥文件 project.key 不存在；没有它无法解密该项目的任何内容",
                            entry.id
                        ),
                        "从备份恢复该项目的 project.key；没有备份时该项目的数据无法恢复",
                        Some(&key),
                    ));
                }
                let db = dir.join(PROJECT_DB_FILE);
                if !exists(&db) {
                    out.push(finding(
                        codes::PROJECT_DB_MISSING,
                        FindingLevel::Error,
                        format!("项目 {} 已登记，但项目库 project.db 不存在", entry.id),
                        "从备份恢复该项目的 project.db；没有备份时需要重新导入该项目的资料",
                        Some(&db),
                    ));
                } else if exists(&key)
                    && let Some(damage) = project_db_damage(master, data_dir, &entry.id, pages)
                {
                    out.push(finding(
                        codes::PROJECT_DB_INTEGRITY,
                        FindingLevel::Error,
                        format!("项目 {} 的项目库{damage}", entry.id),
                        "先别删这个项目的文件夹：用自己的备份，或旁边 backups 目录里升级前的备份恢复 project.db；没有备份时需要重新导入该项目的资料",
                        Some(&db),
                    ));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn version(module: &str, db_version: u32, known_version: u32) -> ModuleVersion {
        ModuleVersion {
            module: module.to_string(),
            db_version,
            known_version,
        }
    }

    #[test]
    fn plt_011_only_an_integrity_failure_suggests_restoring_from_a_backup() {
        let path = || std::path::PathBuf::from("global.db");
        let (code, fix) = open_failure_advice(&DbError::Integrity { path: path() });
        assert_eq!(code, codes::GLOBAL_DB_INTEGRITY);
        assert!(fix.contains("备份") && fix.contains("--key-dir"), "{fix}");
        assert!(fix.contains(ROLLBACK_ADVICE));

        for error in [
            DbError::Busy { path: path() },
            DbError::Storage {
                path: path(),
                reason: "磁盘已满",
            },
            DbError::CannotOpen { path: path() },
        ] {
            let (code, fix) = open_failure_advice(&error);
            assert_eq!(code, codes::GLOBAL_DB_UNREADABLE, "{error}");
            assert!(
                fix.contains("不需要恢复备份") || fix.contains("先不要从备份恢复"),
                "{error}：{fix}"
            );
        }
        let (_, busy) = open_failure_advice(&DbError::Busy { path: path() });
        assert!(busy.contains("稍后重试"), "{busy}");
    }

    #[test]
    fn plt_011_a_clean_migration_status_reports_nothing_and_unlocks_the_registry() {
        let mut out = Vec::new();
        let ready = report_migrations(&MigrationStatus::default(), Path::new("g.db"), &mut out);
        assert!(ready);
        assert!(out.is_empty());
    }

    #[test]
    fn plt_011_pending_migrations_are_a_warning_and_the_registry_waits_for_prj() {
        let mut out = Vec::new();
        let status = MigrationStatus {
            pending: vec![version("prj", 0, 1)],
            ..MigrationStatus::default()
        };
        assert!(!report_migrations(&status, Path::new("g.db"), &mut out));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].code, codes::MIGRATIONS_PENDING);
        assert_eq!(out[0].level, FindingLevel::Warning);

        // 待迁移的不是 prj：注册表可读。
        let mut out = Vec::new();
        let status = MigrationStatus {
            pending: vec![version("aud", 0, 2)],
            ..MigrationStatus::default()
        };
        assert!(report_migrations(&status, Path::new("g.db"), &mut out));
    }

    #[test]
    fn plt_011_newer_or_tampered_databases_are_errors_with_an_upgrade_or_restore_fix() {
        let mut out = Vec::new();
        let status = MigrationStatus {
            too_new: vec![version("prj", 3, 1)],
            unknown_modules: vec!["zzz".to_string()],
            checksum_mismatch: vec![("aud".to_string(), 1)],
            incomplete: true,
            ..MigrationStatus::default()
        };
        assert!(!report_migrations(&status, Path::new("g.db"), &mut out));
        let codes_found: Vec<&str> = out.iter().map(|f| f.code.as_str()).collect();
        assert_eq!(
            codes_found,
            [
                codes::DB_TOO_NEW,
                codes::DB_MIGRATION_MISMATCH,
                codes::DB_MIGRATION_MISMATCH
            ]
        );
        assert!(
            out.iter()
                .all(|f| f.level == FindingLevel::Error && f.fix.is_some())
        );
        assert!(
            out[0]
                .fix
                .as_deref()
                .is_some_and(|fix| fix.contains("升级"))
        );
        assert!(out[0].message.contains("prj（库 v3，程序 v1）"));
        assert!(out[0].message.contains("zzz"));
        assert!(out[1].message.contains("aud v1"));
    }
}
