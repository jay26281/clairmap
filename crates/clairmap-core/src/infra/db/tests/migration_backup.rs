//! 在两步迁移的事务之间安排另一个打开者，核对备份与中断续跑（NFR-006）。

use std::cell::RefCell;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use clairmap_contracts::audit::{AuditAction, Via};

use super::*;
use crate::infra::db::{Query, ReadOnlyDb};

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
const CHILD_TEST: &str = "infra::db::tests::migration_backup::nfr_006_migration_backup_child";
const ROLE_FILE: &str = "migration-backup-test-child-role";
const READY_FILE: &str = "second-open-read-pending";
const RESUME_FILE: &str = "second-open-may-take-write-lock";
const CRASH_EXIT: i32 = 42;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::infra::db) enum PausePoint {
    BeforeBackup,
    BetweenSteps,
}

struct Pause {
    point: PausePoint,
    wait: Box<dyn FnOnce()>,
}

thread_local! {
    static PAUSE: RefCell<Option<Pause>> = const { RefCell::new(None) };
}

pub(in crate::infra::db) fn pause_at(point: PausePoint) {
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
    let pause = Pause {
        point,
        wait: Box::new(wait),
    };
    PAUSE.with(|slot| assert!(slot.replace(Some(pause)).is_none()));
    let db = upgrade(dir, client);
    PAUSE.with(|slot| assert!(slot.take().is_none(), "升级经过了指定同步点"));
    db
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

fn assert_two_steps_once(db: &Db) {
    let migrations = events_of(db, "db_migrate");
    assert_eq!(migrations.len(), 6);
    for (event, version) in migrations[4..].iter().zip([2, 3]) {
        let detail = event.detail.as_ref().unwrap();
        assert_eq!(detail["module"], "tst");
        assert_eq!(detail["from_version"], version - 1);
        assert_eq!(detail["to_version"], version);
        assert_eq!(detail["backup"], true);
    }
    assert_eq!(count(db, "tst_note"), 1);
}

fn wait_for_signal(path: &Path) {
    let deadline = Instant::now() + WAIT;
    while !path.try_exists().expect("检查测试信号") {
        assert!(Instant::now() < deadline, "等待测试同步信号超时");
        thread::sleep(Duration::from_millis(10));
    }
}

fn spawn_child(env: &Env, role: &str) -> Child {
    fs::write(env.path(ROLE_FILE), role).unwrap();
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", CHILD_TEST, "--nocapture"])
        .current_dir(env.dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .expect("启动迁移测试子进程")
}

#[test]
fn nfr_006_migration_backup_child() {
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
            assert_two_steps_once(&db);
        }
        "crash" => {
            upgrade_paused(&dir, CLIENT, PausePoint::BetweenSteps, || {
                std::process::exit(CRASH_EXIT);
            });
            panic!("应在第一步提交后直接退出");
        }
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
    assert_two_steps_once(&db);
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
        assert_two_steps_once(&db);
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
    assert_two_steps_once(&db);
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
    assert_two_steps_once(&db);
}
