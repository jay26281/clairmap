//! 在两步迁移的事务之间安排另一个打开者，核对备份与中断续跑（NFR-006）。

use std::cell::RefCell;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::system::{DoctorReport, PathSource};

use super::*;
use crate::doctor::{SystemProbes, diagnose};
use crate::infra::crypto::keystore::{MasterKey, create_master_key};
use crate::infra::db::{Query, ReadOnlyDb};
use crate::paths::{Locations, ResolvedDir};

static TST_V3: ModuleMigrations = ModuleMigrations {
    module: TST_V2.module,
    tables: TST_V2.tables,
    steps: &[
        TST_V2.steps[0],
        TST_V2.steps[1],
        Migration {
            version: 3,
            name: "tag",
            sql: "ALTER TABLE tst_note ADD COLUMN tag TEXT;\n",
        },
    ],
};

const WAIT: Duration = Duration::from_secs(30);
const CHILD_TEST: &str = "infra::db::tests::migration_backup::migration_backup_child_entry";
const ROLE_FILE: &str = "migration-backup-test-child-role";
const READY_FILE: &str = "second-open-read-pending";
const RESUME_FILE: &str = "second-open-may-take-write-lock";
const CRASH_EXIT: i32 = 42;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PausePoint {
    BeforeBackup,
    SearchFenceWaiting,
    SearchFenceAcquired,
    SearchFenceExclusive,
    BeforeInitialOpenWait,
    BeforeProbeRemoval,
    BeforeBackupCleanup,
    /// 备份已经写进临时文件，还没有改成正式名字。
    BackupUnpublished,
    BetweenSteps,
    BeforeCommit,
    ModelSourcesBackfilled,
    ModelDictionaryStopped,
}

struct Pause {
    point: PausePoint,
    wait: Box<dyn FnOnce()>,
}

thread_local! {
    static PAUSE: RefCell<Option<Pause>> = const { RefCell::new(None) };
}

pub(crate) fn pause_at(point: PausePoint) {
    let pause = PAUSE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.as_ref().is_some_and(|pause| pause.point == point) {
            slot.take()
        } else {
            None
        }
    });
    if let Some(pause) = pause {
        (pause.wait)();
    }
}

fn upgrade(dir: &Path, client: &str) -> Db {
    let kind = Env::project_kind();
    let audit = crate::modules::audit::migrations(&kind);
    Db::open(
        &dir.join("project.db"),
        &KEY,
        OpenOptions::new(kind, client).busy_timeout(WAIT),
        Arc::new(SqlAuditor::new()),
        &[audit, &TST_V3],
    )
    .expect("打开并升级项目库")
}

fn upgrade_paused(
    dir: &Path,
    client: &str,
    point: PausePoint,
    wait: impl FnOnce() + 'static,
) -> Db {
    with_migration_pause(point, wait, || upgrade(dir, client))
}

pub(in crate::infra::db) fn with_migration_pause<T>(
    point: PausePoint,
    wait: impl FnOnce() + 'static,
    run: impl FnOnce() -> T,
) -> T {
    let pause = Pause {
        point,
        wait: Box::new(wait),
    };
    PAUSE.with(|slot| assert!(slot.replace(Some(pause)).is_none()));
    let result = run();
    PAUSE.with(|slot| assert!(slot.take().is_none(), "升级经过了指定同步点"));
    result
}

type MigrationRecord = (String, i64, String, String, i64, String, String);

fn migration_records(q: &Query<'_>) -> Result<Vec<MigrationRecord>, SqlError> {
    q.query_all(
        "SELECT module, version, name, checksum, applied_hlc, app_version, applied_by \
         FROM sys_migration ORDER BY module, version",
        &[],
        |row| {
            Ok((
                row.get_text(0)?,
                row.get_i64(1)?,
                row.get_text(2)?,
                row.get_text(3)?,
                row.get_i64(4)?,
                row.get_text(5)?,
                row.get_text(6)?,
            ))
        },
    )
}

fn old_database() -> (Env, Vec<MigrationRecord>) {
    let env = Env::new();
    let db = env.open_project();
    db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        insert_note(tx, "kept", "升级前写入")?;
        Ok::<(), TestError>(())
    })
    .unwrap();
    let frozen = db.read(migration_records).unwrap();
    (env, frozen)
}

fn backup_paths(env: &Env) -> Vec<PathBuf> {
    fs::read_dir(env.path("backups"))
        .expect("存在备份目录")
        .map(|entry| {
            let entry = entry.unwrap();
            assert!(
                entry
                    .file_name()
                    .to_string_lossy()
                    .ends_with(".pre-migrate.bak")
            );
            entry.path()
        })
        .collect()
}

fn backup_records(backup: &Path) -> Vec<MigrationRecord> {
    // 从副本读取，避免在备份目录生成 SQLite 的附属文件。
    let restored = tempfile::tempdir().unwrap();
    let path = restored.path().join("restored.db");
    fs::copy(backup, &path).unwrap();
    ReadOnlyDb::open(&path, &KEY, Env::project_kind())
        .unwrap()
        .read(migration_records)
        .unwrap()
}

fn assert_one_old_backup(env: &Env, frozen: &[MigrationRecord]) {
    let backups = backup_paths(env);
    assert_eq!(backups.len(), 1, "并发升级只留一份备份");
    assert_eq!(backup_records(&backups[0]), frozen, "备份等于旧冻结点");
}

fn assert_two_steps_once(db: &Db, backed_up: bool) {
    let migrations = events_of(db, "db_migrate");
    assert_eq!(migrations.len(), 6);
    for (event, version) in migrations[4..].iter().zip([2, 3]) {
        let detail = event.detail.as_ref().unwrap();
        assert_eq!(detail["module"], "tst");
        assert_eq!(detail["from_version"], version - 1);
        assert_eq!(detail["to_version"], version);
        assert_eq!(detail["backup"], backed_up);
    }
    assert_eq!(count(db, "tst_note"), 1);
}

pub(in crate::infra::db) fn wait_for_signal(path: &Path) {
    wait_for_signal_for(path, WAIT);
}

pub(in crate::infra::db) fn wait_for_signal_for(path: &Path, limit: Duration) {
    let deadline = Instant::now() + limit;
    while !path.try_exists().expect("检查测试信号") {
        assert!(
            Instant::now() < deadline,
            "等待测试同步信号 {} 超时",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn spawn_child(env: &Env, role: &str) -> Child {
    spawn_child_in(env.dir.path(), role)
}

fn spawn_child_in(dir: &Path, role: &str) -> Child {
    fs::write(dir.join(ROLE_FILE), role).unwrap();
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", CHILD_TEST, "--nocapture"])
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .expect("启动迁移测试子进程")
}

#[test]
fn migration_backup_child_entry() {
    let role = match fs::read_to_string(ROLE_FILE) {
        Ok(role) => role,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
        Err(err) => panic!("读取迁移测试子进程角色：{err}"),
    };
    let dir = std::env::current_dir().unwrap();
    match role.as_str() {
        "second" => {
            let control = dir.clone();
            let db = upgrade_paused(&dir, OTHER_CLIENT, PausePoint::BeforeBackup, move || {
                fs::write(control.join(READY_FILE), []).unwrap();
                wait_for_signal(&control.join(RESUME_FILE));
            });
            assert_two_steps_once(&db, true);
        }
        "crash" => {
            upgrade_paused(&dir, CLIENT, PausePoint::BetweenSteps, || {
                std::process::exit(CRASH_EXIT);
            });
            panic!("应在第一步提交后直接退出");
        }
        "crash-before-backup" | "crash-in-backup" | "crash-before-commit" => {
            let point = match role.as_str() {
                "crash-before-backup" => PausePoint::BeforeBackup,
                "crash-in-backup" => PausePoint::BackupUnpublished,
                _ => PausePoint::BeforeCommit,
            };
            upgrade_paused(&dir, CLIENT, point, || std::process::exit(CRASH_EXIT));
            panic!("应在 {role} 处直接退出");
        }
        "late" => drop(upgrade(&dir, OTHER_CLIENT)),
        _ => panic!("未知的迁移测试子进程角色"),
    }
}

#[test]
fn nfr_006_concurrent_migration_processes_keep_one_backup() {
    let (env, frozen) = old_database();
    let mut child = spawn_child(&env, "second");
    wait_for_signal(&env.path(READY_FILE));
    let resume = env.path(RESUME_FILE);
    let db = upgrade_paused(
        env.dir.path(),
        CLIENT,
        PausePoint::BetweenSteps,
        move || {
            fs::write(resume, []).unwrap();
            assert!(child.wait().unwrap().success(), "第二个进程升级成功");
        },
    );
    assert_one_old_backup(&env, &frozen);
    assert_two_steps_once(&db, true);
}

#[test]
fn nfr_006_concurrent_migration_connections_keep_one_backup() {
    let (env, frozen) = old_database();
    let (ready, wait_ready) = mpsc::channel();
    let (resume, wait_resume) = mpsc::channel();
    let (done, wait_done) = mpsc::channel();
    let dir = env.dir.path().to_path_buf();
    let second = thread::spawn(move || {
        let db = upgrade_paused(&dir, OTHER_CLIENT, PausePoint::BeforeBackup, move || {
            ready.send(()).unwrap();
            wait_resume.recv_timeout(WAIT).unwrap();
        });
        assert_two_steps_once(&db, true);
        done.send(()).unwrap();
    });
    wait_ready.recv_timeout(WAIT).unwrap();
    let db = upgrade_paused(
        env.dir.path(),
        CLIENT,
        PausePoint::BetweenSteps,
        move || {
            resume.send(()).unwrap();
            wait_done.recv_timeout(WAIT).unwrap();
        },
    );
    second.join().unwrap();
    assert_one_old_backup(&env, &frozen);
    assert_two_steps_once(&db, true);
}

#[test]
fn nfr_006_persistent_backup_probe_denial_stops_the_upgrade() {
    use super::super::migrate::{BackupAccess, TEST_BACKUP_ACCESS};

    let (env, frozen) = old_database();
    let path = env.path("project.db");
    let before = fs::read(&path).unwrap();
    TEST_BACKUP_ACCESS.set(Some((BackupAccess::RemoveProbe, 6)));
    let kind = Env::project_kind();
    let result = Db::open(
        &path,
        &KEY,
        OpenOptions::new(kind.clone(), CLIENT),
        Arc::new(SqlAuditor::new()),
        &[crate::modules::audit::migrations(&kind), &TST_V3],
    );
    assert!(matches!(result, Err(DbError::BackupFailed { source, .. })
            if source.kind() == std::io::ErrorKind::PermissionDenied));
    assert!(TEST_BACKUP_ACCESS.take().is_none());
    assert_eq!(fs::read(&path).unwrap(), before);
    let upgraded = upgrade(env.dir.path(), CLIENT);
    assert_two_steps_once(&upgraded, true);
    assert_one_old_backup(&env, &frozen);
}

#[test]
fn nfr_006_concurrent_cleanup_can_remove_the_other_openers_backup_probe() {
    let (env, frozen) = old_database();
    let (ready, wait_ready) = mpsc::channel();
    let (resume, wait_resume) = mpsc::channel();
    let dir = env.dir.path().to_path_buf();
    let probing = thread::spawn(move || {
        upgrade_paused(
            &dir,
            OTHER_CLIENT,
            PausePoint::BeforeProbeRemoval,
            move || {
                ready.send(()).unwrap();
                wait_resume.recv_timeout(WAIT).unwrap();
                use super::super::migrate::{BackupAccess, TEST_BACKUP_ACCESS};
                TEST_BACKUP_ACCESS.set(Some((BackupAccess::RemoveProbe, 1)));
            },
        )
    });
    wait_ready.recv_timeout(WAIT).unwrap();
    let files: Vec<_> = fs::read_dir(env.path("backups"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1, "此时只有试写文件");
    let probe = files[0].clone();
    let listed = probe.clone();
    let db = upgrade_paused(
        env.dir.path(),
        CLIENT,
        PausePoint::BeforeBackupCleanup,
        move || assert!(listed.is_file(), "开始清理之前试写文件仍在"),
    );
    assert!(!probe.try_exists().unwrap(), "另一个打开者清掉了试写文件");
    resume.send(()).unwrap();
    assert_two_steps_once(&probing.join().unwrap(), true);
    assert_two_steps_once(&db, true);
    assert_one_old_backup(&env, &frozen);
}

#[test]
fn nfr_006_reopen_after_migration_crash_backs_up_and_resumes() {
    let (env, frozen) = old_database();
    let status = spawn_child(&env, "crash").wait().unwrap();
    assert_eq!(status.code(), Some(CRASH_EXIT));
    assert_one_old_backup(&env, &frozen);

    let partial = ReadOnlyDb::open(&env.path("project.db"), &KEY, Env::project_kind())
        .unwrap()
        .read(migration_records)
        .unwrap();
    assert_eq!(partial.len(), frozen.len() + 1);
    assert_eq!(partial.last().unwrap().0, "tst");
    assert_eq!(partial.last().unwrap().1, 2);

    let db = upgrade(env.dir.path(), OTHER_CLIENT);
    let backups: Vec<_> = backup_paths(&env)
        .iter()
        .map(|path| backup_records(path))
        .collect();
    assert_eq!(backups.len(), 2, "重开仍备份续跑前的状态");
    assert!(backups.contains(&frozen));
    assert!(backups.contains(&partial));
    assert_two_steps_once(&db, true);
}

/// 备份前、备份写到一半、写审计与提交之前被杀：库还是升级前的，半份备份不算备份；再打开接着升完，残留清掉。
#[test]
fn nfr_006_a_kill_before_the_first_commit_leaves_the_old_database_and_no_half_backup() {
    for (role, published) in [
        ("crash-before-backup", 0),
        ("crash-in-backup", 0),
        ("crash-before-commit", 1),
    ] {
        let (env, frozen) = old_database();
        let file = fs::read(env.path("project.db")).unwrap();
        let status = spawn_child(&env, role).wait().unwrap();
        assert_eq!(status.code(), Some(CRASH_EXIT), "{role}");
        let left: Vec<PathBuf> = fs::read_dir(env.path("backups")).map_or_else(
            |_| Vec::new(),
            |entries| entries.map(|entry| entry.unwrap().path()).collect(),
        );
        let is = |path: &PathBuf, suffix: &str| path.to_string_lossy().ends_with(suffix);
        assert_eq!(
            left.iter()
                .filter(|path| is(path, ".pre-migrate.bak"))
                .count(),
            published,
            "{role}：{left:?}"
        );
        if role == "crash-in-backup" {
            let half = left
                .iter()
                .find(|path| is(path, ".pre-migrate.tmp"))
                .expect("写到一半的只有临时名字");
            // 停在更早的地方：只写了一半。
            let file = fs::OpenOptions::new().write(true).open(half).unwrap();
            file.set_len(file.metadata().unwrap().len() / 2).unwrap();
        }
        let old = ReadOnlyDb::open(&env.path("project.db"), &KEY, Env::project_kind())
            .unwrap()
            .read(migration_records)
            .unwrap();
        assert_eq!(old, frozen, "{role}：库还是升级前的");
        // 旧库关好了才升级，没有日志要并；第一步连同它的审计在一个事务里，没提交就都不在主库文件里。
        assert!(fs::read(env.path("project.db")).unwrap() == file, "{role}");

        let db = upgrade(env.dir.path(), OTHER_CLIENT);
        assert_one_old_backup(&env, &frozen);
        assert_two_steps_once(&db, true);
    }
}

#[test]
fn nfr_006_late_open_labels_the_snapshot_after_the_first_commit() {
    let (env, frozen) = old_database();
    assert_late_open_backups(&env, &frozen, true);
}

#[test]
fn nfr_006_late_open_marks_partial_even_with_an_unrecorded_start() {
    let (env, frozen) = old_database();
    env.open_project()
        .tamper_for_tests("DELETE FROM sys_meta WHERE key = 'migration_upgrade'")
        .unwrap();
    assert_late_open_backups(&env, &frozen, false);
}

fn assert_late_open_backups(env: &Env, frozen: &[MigrationRecord], backed_up: bool) {
    let dir = env.dir.path().to_path_buf();
    let db = upgrade_paused(&dir, CLIENT, PausePoint::BetweenSteps, {
        let dir = dir.clone();
        move || {
            let mut second = spawn_child_in(&dir, "late");
            assert!(second.wait().unwrap().success(), "后到的进程升级成功");
        }
    });
    let paths = backup_paths(env);
    assert_eq!(paths.len(), 2);
    let name_has = |path: &&PathBuf, suffix| path.to_str().unwrap().ends_with(suffix);
    let partial = paths
        .iter()
        .find(|path| name_has(path, ".vaud-2_sys-1_tst-2-partial.pre-migrate.bak"))
        .expect("后到者的 v2 备份应标为半成品");
    let first = paths
        .iter()
        .find(|path| name_has(path, ".vaud-2_sys-1_tst-1.pre-migrate.bak"))
        .expect("先行者的 v1 备份不应带半成品标记");
    assert_eq!(backup_records(first), frozen);
    let after_first_step = backup_records(partial);
    assert_eq!(&after_first_step[..frozen.len()], frozen);
    assert_eq!(after_first_step.len(), frozen.len() + 1);
    assert_eq!(
        (
            after_first_step.last().unwrap().0.as_str(),
            after_first_step.last().unwrap().1
        ),
        ("tst", 2)
    );
    assert_two_steps_once(&db, backed_up);
}

fn open_global_llm(env: &Env, master: &MasterKey, version: usize) -> Db {
    let llm = &crate::modules::llm::GLOBAL_MIGRATIONS;
    let truncated = ModuleMigrations {
        module: llm.module,
        tables: llm.tables,
        steps: &llm.steps[..version],
    };
    let modules = crate::modules::project::global_db_modules().map(|module| {
        if module.module == llm.module {
            &truncated
        } else {
            module
        }
    });
    Db::open(
        &env.path("global.db"),
        &master.global_db_key(),
        OpenOptions::new(DbKind::Global, CLIENT),
        Arc::new(SqlAuditor::new()),
        &modules,
    )
    .unwrap()
}

fn doctor(env: &Env) -> DoctorReport {
    diagnose(
        &Locations {
            key_dir: ResolvedDir {
                path: env.path("keys"),
                source: PathSource::Argument,
            },
            data_dir: ResolvedDir {
                path: env.dir.path().to_path_buf(),
                source: PathSource::Argument,
            },
        },
        &SystemProbes {
            locations: &|_, _| Vec::new(),
            process_hardening: &Vec::new,
            crash_dump_config: &Vec::new,
            sandbox: None,
            ocr: None,
            database_pages: true,
        },
    )
}

fn backup_findings(report: &DoctorReport) -> Vec<(&str, &str)> {
    report
        .findings
        .iter()
        .filter_map(|finding| {
            let path = finding.path.as_deref()?;
            path.ends_with(".pre-migrate.bak")
                .then_some((path, &*finding.message))
        })
        .collect()
}

#[test]
fn plt_011_doctor_recommends_the_latest_backup_at_the_upgrade_start() {
    let env = Env::new();
    let master = create_master_key(&env.path("keys")).unwrap();
    drop(open_global_llm(&env, &master, 1));
    drop(open_global_llm(&env, &master, 2));
    drop(open_global_llm(&env, &master, 3));
    let report = doctor(&env);
    let findings = backup_findings(&report);
    assert_eq!(findings.len(), 2, "doctor 应列出两个版本的正式备份");
    let recommended: Vec<_> = findings
        .iter()
        .filter(|(_, message)| message.contains("建议用于本次回滚"))
        .collect();
    assert_eq!(recommended.len(), 1);
    assert!(recommended[0].0.contains("_llm-2_"));

    // UTC 相同时按数字序号取最新。同版本的半成品即使更晚也不参与推荐。
    let current = Path::new(recommended[0].0);
    let name = current.file_name().unwrap().to_str().unwrap();
    let (stamp, version) = name
        .strip_prefix("global.db.")
        .unwrap()
        .split_once('.')
        .unwrap();
    for sequence in [2, 10] {
        let other = current.with_file_name(format!("global.db.{stamp}-{sequence}.{version}"));
        fs::copy(current, other).unwrap();
    }
    let partial = current.with_file_name(format!(
        "global.db.{stamp}-11.{}-partial.pre-migrate.bak",
        version.strip_suffix(".pre-migrate.bak").unwrap(),
    ));
    fs::copy(current, partial).unwrap();
    let report = doctor(&env);
    let findings = backup_findings(&report);
    let recommended: Vec<_> = findings
        .iter()
        .filter(|(_, message)| message.contains("建议用于本次回滚"))
        .collect();
    assert_eq!(recommended.len(), 1);
    assert!(recommended[0].0.contains("-10.v"));
}

#[test]
fn plt_011_doctor_lists_unversioned_backups_and_cleanup_removes_them() {
    let env = Env::new();
    let master = create_master_key(&env.path("keys")).unwrap();
    drop(open_global_llm(&env, &master, 1));
    fs::create_dir_all(env.path("backups")).unwrap();
    for name in [
        "global.db.20261220T010000Z.pre-migrate.bak",
        "global.db.20261220T010000Z-2.pre-migrate.bak",
    ] {
        fs::copy(env.path("global.db"), env.path("backups").join(name)).unwrap();
    }
    let report = doctor(&env);
    let findings = backup_findings(&report);
    assert_eq!(findings.len(), 2, "doctor 应列出两份旧命名备份");
    assert!(
        findings
            .iter()
            .all(|(_, message)| message.contains("版本未知")
                && !message.contains("建议用于本次回滚"))
    );
    drop(open_global_llm(&env, &master, 2));
    assert_eq!(backup_paths(&env).len(), 2, "逐字节相同的旧备份仍参与去重");
    assert_eq!(
        crate::infra::db::remove_migration_backups(&env.path("global.db")).unwrap(),
        2
    );
    assert!(backup_paths(&env).is_empty());
}

#[test]
fn nfr_006_untracked_legacy_resume_cannot_claim_a_rollback_backup() {
    let env = Env::new();
    let master = create_master_key(&env.path("keys")).unwrap();
    drop(open_global_llm(&env, &master, 1));
    let db = open_global_llm(&env, &master, 2);
    db.tamper_for_tests("DELETE FROM sys_meta WHERE key = 'migration_upgrade'")
        .unwrap();
    drop(db);
    let earlier = backup_paths(&env).pop().unwrap();
    fs::copy(
        earlier,
        env.path("backups/global.db.20261220T010000Z.pre-migrate.bak"),
    )
    .unwrap();
    let db = open_global_llm(&env, &master, 3);
    let last = events_of(&db, "db_migrate").pop().unwrap();
    assert_eq!(
        last.detail.unwrap()["backup"],
        false,
        "起点未知时，迁移事件不能声称有回滚备份"
    );
    let report = doctor(&env);
    let findings = backup_findings(&report);
    assert_eq!(findings.len(), 3);
    let (backup, _) = findings
        .iter()
        .find(|(path, _)| path.contains("_llm-2_"))
        .expect("doctor 应列出 llm-2 备份");
    assert!(
        !backup.ends_with("-partial.pre-migrate.bak"),
        "缺少起点记录的 llm-2 备份不应带半成品标记"
    );
    assert!(
        findings
            .iter()
            .all(|(_, message)| !message.contains("建议用于本次回滚"))
    );
    assert!(report.findings.iter().any(|finding| {
        finding.path.as_deref() == Some(backup)
            && finding.fix.as_deref() == Some("起点未记录，按旧版程序的迁移版本核对")
    }));
}
