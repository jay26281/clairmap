//! 迁移执行器与表登记（ARC-005、ARC-009，ADR-0027 第 1、7、8、9 条）。

use std::fs;
use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::infra::db::{DbError, MigrationError, SYS, lint_schema};
use crate::modules::audit::{ChainVerdict, GLOBAL_MIGRATIONS, PROJECT_MIGRATIONS, verify_chain};

pub(super) fn migration_events(db: &Db) -> Vec<(String, u64, u64)> {
    events_of(db, "db_migrate")
        .into_iter()
        .map(|event| {
            let detail = event.detail.expect("迁移事件带 detail");
            (
                detail["module"].as_str().unwrap().to_string(),
                detail["from_version"].as_u64().unwrap(),
                detail["to_version"].as_u64().unwrap(),
            )
        })
        .collect()
}

/// 新库的迁移事件：sys 一步、审计模块两步（0002 是链加固）、测试模块一步。
pub(super) const FRESH_MIGRATIONS: [(&str, u64, u64); 4] =
    [("sys", 0, 1), ("aud", 0, 1), ("aud", 1, 2), ("tst", 0, 1)];
pub(super) const FRESH_EVENTS: u64 = FRESH_MIGRATIONS.len() as u64;

fn applied(db: &Db) -> Vec<(String, i64)> {
    db.read(|q| {
        q.query_all(
            "SELECT module, version FROM sys_migration ORDER BY module, version",
            &[],
            |row| Ok((row.get_text(0)?, row.get_i64(1)?)),
        )
    })
    .unwrap()
}

#[test]
fn arc_005_fresh_databases_are_migrated_audited_and_pass_the_schema_lint() {
    for kind in ["global", "project"] {
        let env = Env::new();
        let db = if kind == "global" {
            env.open_global()
        } else {
            env.open_project()
        };
        assert_eq!(
            applied(&db),
            vec![
                ("aud".to_string(), 1),
                ("aud".to_string(), 2),
                ("sys".to_string(), 1),
                ("tst".to_string(), 1)
            ],
            "{kind}"
        );
        // 每一步迁移都有一条审计事件，顺序是 sys、aud（两步）、tst（审计表建好后补记）
        assert_eq!(
            migration_events(&db),
            FRESH_MIGRATIONS.map(|(module, from, to)| (module.to_string(), from, to)),
            "{kind}"
        );
        let first = events(&db).remove(0);
        assert_eq!(first.seq, 1);
        assert_eq!(first.outcome, "success");
        assert_eq!(first.client_id, CLIENT);
        let modules = [crate::modules::audit::migrations(db.kind()), &TST_V1];
        let problems = db.read(|q| lint_schema(q, &modules)).unwrap();
        assert!(problems.is_empty(), "{kind}：{problems:?}");
        assert!(matches!(
            verify_chain(&db).unwrap(),
            ChainVerdict::Intact {
                events: FRESH_EVENTS,
                ..
            }
        ));
        let integrity = db
            .read(|q| q.query_text("PRAGMA integrity_check", &[]))
            .unwrap();
        assert_eq!(integrity, "ok");
    }
}

#[test]
fn arc_009_registered_sdr_tables_have_the_five_metadata_columns() {
    let env = Env::new();
    let db = env.open_project();
    let modules: [&ModuleMigrations; 3] = [&SYS, &PROJECT_MIGRATIONS, &TST_V1];
    let mut checked = 0;
    for module in modules {
        for table in module.tables {
            let columns = db
                .read(|q| {
                    q.query_all(&format!("PRAGMA table_info({})", table.name), &[], |row| {
                        row.get_text(1)
                    })
                })
                .unwrap();
            assert!(!columns.is_empty(), "已登记的表 {} 应存在", table.name);
            if matches!(table.class, TableClass::S | TableClass::D | TableClass::R) {
                for required in crate::infra::db::META_COLUMNS {
                    assert!(
                        columns.iter().any(|c| c == required),
                        "{} 缺少元数据列 {required}",
                        table.name
                    );
                }
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 1, "目前只有测试表 tst_note 是 S 类");
    assert!(GLOBAL_MIGRATIONS.tables.len() == PROJECT_MIGRATIONS.tables.len());
}

#[test]
fn arc_005_reopening_applies_nothing_and_adds_no_events() {
    let env = Env::new();
    drop(env.open_project());
    let db = env.open_project();
    assert_eq!(
        events(&db).len() as u64,
        FRESH_EVENTS,
        "没有待迁移项时不产生新事件"
    );
    assert!(!env.path("backups").exists(), "没有待迁移项时也不备份");
}

#[test]
fn arc_005_a_changed_migration_checksum_is_refused() {
    let env = Env::new();
    {
        let db = env.open_project();
        db.tamper_for_tests("UPDATE sys_migration SET checksum = 'ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff' WHERE module = 'tst'")
            .unwrap();
    }
    let result = env.open_with(
        "project.db",
        Env::project_kind(),
        Arc::new(SqlAuditor::new()),
        &[&TST_V1],
    );
    match result {
        Err(DbError::Migration(MigrationError::ChecksumMismatch { module, version })) => {
            assert_eq!((module.as_str(), version), ("tst", 1));
        }
        other => panic!("应拒绝打开：{other:?}"),
    }
}

#[test]
fn arc_005_a_database_newer_than_the_program_is_refused() {
    let env = Env::new();
    {
        let db = env.open_project();
        db.tamper_for_tests(
            "INSERT INTO sys_migration (module, version, name, checksum, applied_hlc, app_version, applied_by) \
             VALUES ('tst', 2, 'future', '0000000000000000000000000000000000000000000000000000000000000000', 1, '9.9.9', 'x')",
        )
        .unwrap();
    }
    let result = env.open_with(
        "project.db",
        Env::project_kind(),
        Arc::new(SqlAuditor::new()),
        &[&TST_V1],
    );
    match result {
        Err(DbError::Migration(MigrationError::TooNew {
            module,
            db_version,
            known_version,
        })) => {
            assert_eq!((module.as_str(), db_version, known_version), ("tst", 2, 1));
        }
        other => panic!("应提示升级程序：{other:?}"),
    }
    let message = DbError::Migration(MigrationError::TooNew {
        module: "tst".into(),
        db_version: 2,
        known_version: 1,
    })
    .to_string();
    assert!(message.contains("升级"), "{message}");

    // 库里有程序不认识的模块，同样拒绝
    let env = Env::new();
    {
        let db = env.open_project();
        db.tamper_for_tests(
            "INSERT INTO sys_migration (module, version, name, checksum, applied_hlc, app_version, applied_by) \
             VALUES ('zzz', 1, 'x', '0000000000000000000000000000000000000000000000000000000000000000', 1, '9.9.9', 'x')",
        )
        .unwrap();
    }
    let result = env.open_with(
        "project.db",
        Env::project_kind(),
        Arc::new(SqlAuditor::new()),
        &[&TST_V1],
    );
    assert!(matches!(
        result,
        Err(DbError::Migration(MigrationError::UnknownModule { .. }))
    ));
}

#[test]
fn arc_005_pending_steps_back_up_the_ciphertext_first_and_each_step_is_audited() {
    let env = Env::new();
    {
        let db = env.open_project();
        db.write(
            OpSpec::new(
                clairmap_contracts::audit::AuditAction::NoteAdd,
                clairmap_contracts::audit::Via::Cli,
            ),
            |tx| {
                insert_note(tx, "kept", "迁移前的数据")?;
                Ok::<(), TestError>(())
            },
        )
        .unwrap();
        assert!(!env.path("backups").exists(), "新库首次迁移不备份");
    }
    // 程序升级：测试模块多了第 2 步
    let db = env
        .open_with(
            "project.db",
            Env::project_kind(),
            Arc::new(SqlAuditor::new()),
            &[&TST_V2],
        )
        .expect("升级");

    let backups: Vec<_> = fs::read_dir(env.path("backups"))
        .expect("备份目录")
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(backups.len(), 1, "{backups:?}");
    let name = &backups[0];
    assert!(
        name.starts_with("project.db.") && name.ends_with(".pre-migrate.bak"),
        "{name}"
    );
    // 时间戳形如 20261129T120000Z，后跟快照中各模块的迁移版本。
    let stamp = name
        .strip_prefix("project.db.")
        .unwrap()
        .strip_suffix(".vaud-2_sys-1_tst-1.pre-migrate.bak")
        .expect("文件名带完整旧版的迁移版本");
    assert_eq!(stamp.len(), 16, "{name}");
    assert!(
        stamp.as_bytes()[8] == b'T' && stamp.ends_with('Z'),
        "{name}"
    );

    // 备份是密文文件：没有明文，也不是标准 SQLite 头
    let backup_path = env.path("backups").join(name);
    assert!(!file_contains(&backup_path, "迁移前的数据".as_bytes()));
    assert!(!file_contains(&backup_path, b"SQLite format 3"));

    // 备份是迁移前的状态：用同一把密钥打开，测试模块还在第 1 版
    let restored = env.path("restored.db");
    fs::copy(&backup_path, &restored).unwrap();
    let old = env
        .open_with(
            "restored.db",
            Env::project_kind(),
            Arc::new(SqlAuditor::new()),
            &[&TST_V1],
        )
        .expect("备份可以打开");
    assert_eq!(applied(&old).iter().filter(|(m, _)| m == "tst").count(), 1);
    assert_eq!(count(&old, "tst_note"), 1, "备份里有迁移前的数据");

    // 新库升到第 2 版，只多一步、一条事件，事件标明做过备份
    assert_eq!(
        applied(&db).iter().filter(|(m, _)| m == "tst").count(),
        2,
        "tst 升到第 2 版"
    );
    let migrations = migration_events(&db);
    assert_eq!(migrations.last().unwrap(), &("tst".to_string(), 1, 2));
    assert_eq!(migrations.len(), 5, "原来的四步加这一步");
    let last = events_of(&db, "db_migrate").pop().unwrap();
    assert_eq!(last.detail.unwrap()["backup"], json!(true));
    let first = &events_of(&db, "db_migrate")[0];
    assert_eq!(
        first.detail.as_ref().unwrap()["backup"],
        json!(false),
        "新库首次迁移没有备份"
    );
    assert!(matches!(
        verify_chain(&db).unwrap(),
        ChainVerdict::Intact { .. }
    ));
    assert_eq!(count(&db, "tst_note"), 1, "数据保留");
}

#[test]
fn arc_005_each_module_has_its_own_version_line() {
    let env = Env::new();
    let db = env.open_project();
    // 只有 tst 升级：sys 与 aud 不动
    drop(db);
    let db = env
        .open_with(
            "project.db",
            Env::project_kind(),
            Arc::new(SqlAuditor::new()),
            &[&TST_V2],
        )
        .unwrap();
    assert_eq!(
        applied(&db),
        vec![
            ("aud".to_string(), 1),
            ("aud".to_string(), 2),
            ("sys".to_string(), 1),
            ("tst".to_string(), 1),
            ("tst".to_string(), 2),
        ]
    );
    // 第 2 步确实执行了
    let columns = db
        .read(|q| q.query_all("PRAGMA table_info(tst_note)", &[], |row| row.get_text(1)))
        .unwrap();
    assert!(columns.iter().any(|c| c == "extra"));
    // 全局库与项目库各自一条版本线：另一个库不受影响
    let other = env.open_global();
    assert_eq!(
        applied(&other).iter().filter(|(m, _)| m == "tst").count(),
        1
    );
}

#[test]
fn arc_005_a_failed_step_is_rolled_back_completely() {
    static BROKEN: ModuleMigrations = ModuleMigrations {
        module: "tst",
        tables: &[],
        steps: &[
            Migration {
                version: 1,
                name: "note",
                sql: NOTE_V1_SQL,
            },
            Migration {
                version: 2,
                name: "broken",
                sql: "CREATE TABLE tst_half (a TEXT) STRICT;\nCREATE TABLE tst_bad (",
            },
        ],
    };
    let env = Env::new();
    drop(env.open_project());
    let result = env.open_with(
        "project.db",
        Env::project_kind(),
        Arc::new(SqlAuditor::new()),
        &[&BROKEN],
    );
    match result {
        Err(DbError::Migration(MigrationError::StepFailed {
            module, version, ..
        })) => {
            assert_eq!((module.as_str(), version), ("tst", 2));
        }
        other => panic!("应报告迁移失败：{other:?}"),
    }
    // 半个迁移不得残留，库仍可用旧版本打开，版本记录与事件都没有多出来
    let db = env.open_project();
    let tables = db
        .read(|q| {
            q.query_all(
                "SELECT name FROM sqlite_master WHERE name LIKE 'tst_%'",
                &[],
                |row| row.get_text(0),
            )
        })
        .unwrap();
    assert_eq!(tables, vec!["tst_note".to_string()]);
    assert_eq!(applied(&db).iter().filter(|(m, _)| m == "tst").count(), 1);
    assert_eq!(migration_events(&db).len() as u64, FRESH_EVENTS);
    assert!(matches!(
        verify_chain(&db).unwrap(),
        ChainVerdict::Intact { .. }
    ));
}

#[test]
fn arc_005_audit_failure_during_migration_fails_the_open_and_leaves_no_trace() {
    let env = Env::new();
    drop(env.open_project());
    let flaky = FlakyAuditor::new();
    flaky.start_failing();
    let result = env.open_with("project.db", Env::project_kind(), flaky, &[&TST_V2]);
    assert!(matches!(result, Err(DbError::Audit(_))), "{result:?}");
    // 业务 DDL 随审计失败一起回滚
    let db = env.open_project();
    let columns = db
        .read(|q| q.query_all("PRAGMA table_info(tst_note)", &[], |row| row.get_text(1)))
        .unwrap();
    assert!(!columns.iter().any(|c| c == "extra"));
}

#[test]
fn arc_005_opening_without_the_audit_module_is_refused() {
    let env = Env::new();
    let result = Db::open(
        &env.path("project.db"),
        &KEY,
        OpenOptions::new(Env::project_kind(), CLIENT),
        Arc::new(SqlAuditor::new()),
        &[&TST_V1],
    );
    assert!(
        matches!(
            result,
            Err(DbError::Migration(MigrationError::AuditNotInitialized))
        ),
        "{result:?}"
    );
    // 整个迁移事务回滚：随后正常打开仍能从头建起
    let db = env.open_project();
    assert_eq!(migration_events(&db).len() as u64, FRESH_EVENTS);
}

/// 同一进程里两个线程各开一个连接，同时第一次打开同一个库（跨进程的版本见 `cross_process.rs`）。
#[test]
fn arc_005_two_openers_starting_together_apply_each_step_once() {
    let env = Env::new();
    let path = env.path("race.db");
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                barrier.wait();
                let mut opts = OpenOptions::new(Env::project_kind(), CLIENT);
                opts.busy_timeout = std::time::Duration::from_secs(30);
                Db::open(
                    &path,
                    &KEY,
                    opts,
                    Arc::new(SqlAuditor::new()),
                    &[
                        crate::modules::audit::migrations(&Env::project_kind()),
                        &TST_V1,
                    ],
                )
                .expect("并发打开都应成功");
            });
        }
    });
    let db = env
        .open_with(
            "race.db",
            Env::project_kind(),
            Arc::new(SqlAuditor::new()),
            &[&TST_V1],
        )
        .expect("并发打开之后再次打开");
    assert_eq!(applied(&db).len(), 4, "每个 (模块, 版本) 只有一行");
    assert_eq!(
        migration_events(&db).len() as u64,
        FRESH_EVENTS,
        "每步只有一条事件"
    );
    assert!(matches!(
        verify_chain(&db).unwrap(),
        ChainVerdict::Intact {
            events: FRESH_EVENTS,
            ..
        }
    ));
}

#[test]
fn arc_005_schema_lint_flags_bad_tables() {
    // 故意写得不合规的模块：S 类表缺元数据列、非 STRICT 表、AUTOINCREMENT、整数主键、前缀不符的索引、未登记的表
    static BAD: ModuleMigrations = ModuleMigrations {
        module: "bad",
        tables: &[
            TableSpec::table("bad_fact", TableClass::S),
            TableSpec::table("bad_loose", TableClass::L),
            TableSpec::table("bad_auto", TableClass::L),
            TableSpec::table("bad_ref", TableClass::S),
            TableSpec::table("bad_missing", TableClass::L),
        ],
        steps: &[Migration {
            version: 1,
            name: "init",
            sql: "CREATE TABLE bad_fact (id TEXT PRIMARY KEY, created_by TEXT NOT NULL) STRICT;\n\
                  CREATE TABLE bad_loose (id TEXT PRIMARY KEY);\n\
                  CREATE TABLE bad_auto (id INTEGER PRIMARY KEY AUTOINCREMENT, a TEXT) STRICT;\n\
                  CREATE TABLE bad_ref (id TEXT PRIMARY KEY, created_by TEXT, created_hlc INTEGER, updated_by TEXT, updated_hlc INTEGER, deleted INTEGER, fact TEXT REFERENCES bad_fact(id)) STRICT;\n\
                  CREATE INDEX wrong_prefix ON bad_fact(created_by);\n\
                  CREATE TABLE bad_unregistered (a TEXT) STRICT;\n",
        }],
    };
    let env = Env::new();
    let db = env
        .open_with(
            "bad.db",
            Env::project_kind(),
            Arc::new(SqlAuditor::new()),
            &[&BAD],
        )
        .expect("迁移本身可以执行");
    let modules = [crate::modules::audit::migrations(db.kind()), &BAD];
    let problems = db.read(|q| lint_schema(q, &modules)).unwrap().join("\n");
    for expected in [
        "S 类表 bad_fact 缺少元数据列 created_hlc",
        "S 类表 bad_fact 缺少元数据列 deleted",
        "表 bad_loose 不是 STRICT 表",
        "bad_auto 使用了 AUTOINCREMENT",
        "表 bad_auto 的整数主键 id 不在白名单内",
        "S 类表 bad_ref 不得有外键",
        "index wrong_prefix 没有以模块键 bad_ 开头",
        "表 bad_unregistered 没有登记模块与类别",
        "已登记的表 bad_missing 在库里不存在",
    ] {
        assert!(
            problems.contains(expected),
            "缺少“{expected}”：\n{problems}"
        );
    }
}

#[test]
fn arc_005_migration_sql_files_do_not_reference_other_modules() {
    // 每个模块只能引用自己前缀的对象（ADR-0027 第 8 条）；这里检查本切片的两个迁移文件。
    for module in [&SYS, &GLOBAL_MIGRATIONS] {
        let prefix = format!("{}_", module.module);
        for step in module.steps {
            let sql: String = step
                .sql
                .lines()
                .map(|line| line.split("--").next().unwrap_or(""))
                .collect::<Vec<_>>()
                .join("\n");
            for other in [
                "sys_", "aud_", "prj_", "ing_", "prs_", "ext_", "ers_", "grf_", "nte_", "sch_",
                "job_",
            ] {
                if other == prefix {
                    continue;
                }
                assert!(
                    !sql.contains(other),
                    "{} v{} 引用了其他模块的对象 {other}",
                    module.module,
                    step.version
                );
            }
            assert!(!sql.to_ascii_uppercase().contains("AUTOINCREMENT"));
        }
    }
}

// ---- 迁移前备份（DB-07，NFR-006）----

fn backup_files(env: &Env) -> Vec<String> {
    match fs::read_dir(env.path("backups")) {
        Ok(entries) => {
            let mut names: Vec<String> = entries
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
        Err(_) => Vec::new(),
    }
}

#[test]
fn nfr_006_a_checkpoint_blocked_by_a_reader_aborts_the_migration_without_a_backup() {
    // 别的连接占着读快照时 WAL 并不进主库文件：主库文件缺少 WAL 里已提交的内容，复制它得不到一份完整的库。
    // 检查点没做完就中止迁移，不留下任何备份文件
    let env = Env::new();
    let holder = env.open_project();
    holder
        .write(
            OpSpec::new(
                clairmap_contracts::audit::AuditAction::NoteAdd,
                clairmap_contracts::audit::Via::Cli,
            ),
            |tx| {
                insert_note(tx, "kept", "迁移前的数据")?;
                Ok::<(), TestError>(())
            },
        )
        .unwrap();

    let blocked = holder
        .read(|q| {
            q.query_i64("SELECT count(*) FROM tst_note", &[])?; // 读事务开始，快照停在 WAL 里
            Ok(env.open_opts(
                "project.db",
                OpenOptions::new(Env::project_kind(), CLIENT)
                    .busy_timeout(std::time::Duration::from_millis(150)),
                Arc::new(SqlAuditor::new()),
                &[&TST_V2],
            ))
        })
        .expect("读事务");
    assert!(
        matches!(blocked, Err(DbError::Busy { .. })),
        "检查点没做完：{blocked:?}"
    );
    assert!(backup_files(&env).is_empty(), "{:?}", backup_files(&env));
    assert_eq!(
        applied(&holder).iter().filter(|(m, _)| m == "tst").count(),
        1,
        "迁移没有开始"
    );

    // 读者走了之后重试：备份完整，迁移成功
    let db = env
        .open_with(
            "project.db",
            Env::project_kind(),
            Arc::new(SqlAuditor::new()),
            &[&TST_V2],
        )
        .expect("读者走了之后可以迁移");
    let backups = backup_files(&env);
    assert_eq!(backups.len(), 1, "{backups:?}");
    let restored = env.path("restored.db");
    fs::copy(env.path("backups").join(&backups[0]), &restored).unwrap();
    let old = env
        .open_with(
            "restored.db",
            Env::project_kind(),
            Arc::new(SqlAuditor::new()),
            &[&TST_V1],
        )
        .expect("备份是一份可以单独打开的库");
    assert_eq!(count(&old, "tst_note"), 1, "WAL 里已提交的数据都在备份里");
    assert_eq!(count(&db, "tst_note"), 1);
}

#[test]
fn arc_005_a_checkpoint_in_progress_elsewhere_does_not_abort_the_migration_backup() {
    // 多个进程同时启动时，别的进程的检查点（关闭库、迁移前备份）很短：检查点锁被占着时 SQLite 立即返回“忙”
    // （忙处理器管不到这种情形）。迁移前备份要自己重试到 busy_timeout，对方放手之后就应当成功，
    // 而不是 Busy 后让整个启动失败（曾在负载下让 cross_process 的 arc_005 偶发失败）。
    // 构造：第三个连接的检查点在忙处理器里等一个读者放手，期间一直持有检查点锁；迁移的备份此时撞上它
    use std::time::Duration;
    let env = Env::new();
    let holder = env.open_project();
    holder
        .write(
            OpSpec::new(
                clairmap_contracts::audit::AuditAction::NoteAdd,
                clairmap_contracts::audit::Via::Cli,
            ),
            |tx| {
                insert_note(tx, "kept", "迁移前的数据")?;
                Ok::<(), TestError>(())
            },
        )
        .unwrap();
    let checkpointer = env.open_project();
    let hold = Duration::from_millis(600);

    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let db = std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            holder
                .read(|q| {
                    q.query_i64("SELECT count(*) FROM tst_note", &[])?; // 读事务开始，快照停在 WAL 里
                    ready_tx.send(()).expect("通知主线程");
                    std::thread::sleep(hold);
                    Ok(())
                })
                .expect("读事务");
        });
        ready_rx.recv().expect("读事务已开始");
        let blocked = scope.spawn(|| checkpointer.checkpoint_for_tests());
        std::thread::sleep(Duration::from_millis(150));
        let db = env
            .open_opts(
                "project.db",
                OpenOptions::new(Env::project_kind(), CLIENT).busy_timeout(Duration::from_secs(30)),
                Arc::new(SqlAuditor::new()),
                &[&TST_V2],
            )
            .expect("检查点锁被占着时重试：备份与迁移都成功");
        blocked.join().expect("检查点线程");
        reader.join().expect("读线程");
        db
    });
    let backups = backup_files(&env);
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert_eq!(count(&db, "tst_note"), 1);
    assert_eq!(
        applied(&db).iter().filter(|(m, _)| m == "tst").count(),
        2,
        "迁移完成"
    );
}

#[test]
fn nfr_006_repeated_failed_migrations_keep_a_single_backup_and_no_temporary_files() {
    // 迁移步骤持续失败时每次打开都会走到备份：同一状态已有完整备份就不再生成新的
    static FAILING: ModuleMigrations = ModuleMigrations {
        module: "tst",
        tables: &[],
        steps: &[
            Migration {
                version: 1,
                name: "note",
                sql: NOTE_V1_SQL,
            },
            Migration {
                version: 2,
                name: "broken",
                sql: "CREATE TABLE tst_bad (",
            },
        ],
    };
    let env = Env::new();
    drop(env.open_project());
    for _ in 0..3 {
        let result = env.open_with(
            "project.db",
            Env::project_kind(),
            Arc::new(SqlAuditor::new()),
            &[&FAILING],
        );
        assert!(
            matches!(
                result,
                Err(DbError::Migration(MigrationError::StepFailed { .. }))
            ),
            "{result:?}"
        );
    }
    let backups = backup_files(&env);
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert!(
        backups[0].ends_with(".pre-migrate.bak"),
        "没有 .tmp 残留：{backups:?}"
    );
}

#[test]
fn nfr_006_the_write_lock_is_held_while_the_database_file_is_copied() {
    // 备份在持有写锁（BEGIN IMMEDIATE）期间复制：其他连接拿不到写锁，主库文件不会在复制中途被改动或检查点
    use crate::infra::db::{WriteError, engine::while_holding_write_lock};
    let env = Env::new();
    let first = env.open_project();
    let second = env
        .open_opts(
            "project.db",
            OpenOptions::new(Env::project_kind(), CLIENT)
                .busy_timeout(std::time::Duration::from_millis(50)),
            Arc::new(SqlAuditor::new()),
            &[&TST_V1],
        )
        .expect("打开第二个连接");
    let before = events(&second).len();

    let blocked = {
        let guard = first.core.lock_writer();
        while_holding_write_lock(&guard.conn, || {
            second.write(
                OpSpec::new(
                    clairmap_contracts::audit::AuditAction::NoteAdd,
                    clairmap_contracts::audit::Via::Cli,
                ),
                |tx| {
                    insert_note(tx, "blocked", "x")?;
                    Ok::<(), TestError>(())
                },
            )
        })
        .expect("取得写锁")
    };
    match blocked {
        // 写通道把等不到写锁统一成 DbError::Busy（调用方据此重试，见 busy.rs）
        Err(WriteError::Db(DbError::Busy { .. })) => {}
        other => panic!("持锁期间其他连接写不进去：{other:?}"),
    }
    // 写锁放开之后恢复正常，持锁期间没有留下任何东西
    assert_eq!(events(&second).len(), before);
    second
        .write(
            OpSpec::new(
                clairmap_contracts::audit::AuditAction::NoteAdd,
                clairmap_contracts::audit::Via::Cli,
            ),
            |tx| {
                insert_note(tx, "after", "x")?;
                Ok::<(), TestError>(())
            },
        )
        .expect("写锁放开后可写");
    assert_eq!(count(&second, "tst_note"), 1);
}

#[test]
fn arc_005_a_migration_may_create_an_fts5_table_and_business_code_may_use_it() {
    // 检索模块（SCH-001）的全文索引是 FTS5 虚拟表：迁移范围放行它，影子表由 FTS5 自己在建表时创建；
    // 之后业务写入与只读查询照常经授权回调
    static SEARCH: ModuleMigrations = ModuleMigrations {
        module: "tsf",
        tables: &[],
        steps: &[Migration {
            version: 1,
            name: "fts",
            sql: "CREATE VIRTUAL TABLE tsf_fts USING fts5(body, tokenize = 'unicode61');\n",
        }],
    };
    let env = Env::new();
    let db = env
        .open_with(
            "project.db",
            Env::project_kind(),
            Arc::new(SqlAuditor::new()),
            &[&SEARCH],
        )
        .expect("迁移里建 FTS5 表");
    db.write(
        OpSpec::new(
            clairmap_contracts::audit::AuditAction::NoteAdd,
            clairmap_contracts::audit::Via::Cli,
        ),
        |tx| {
            tx.execute(
                "INSERT INTO tsf_fts (body) VALUES (?1)",
                &[Param::from("hello world")],
            )?;
            Ok::<(), TestError>(())
        },
    )
    .expect("业务代码可以写 FTS5 表");
    let hits = db
        .read(|q| {
            q.query_i64(
                "SELECT count(*) FROM tsf_fts WHERE tsf_fts MATCH 'hello'",
                &[],
            )
        })
        .expect("只读查询 FTS5 表");
    assert_eq!(hits, 1);
    // 业务语句不能新建虚拟表
    let denied = db.write(
        OpSpec::new(
            clairmap_contracts::audit::AuditAction::ConfigChange,
            clairmap_contracts::audit::Via::Cli,
        ),
        |tx| {
            tx.execute("CREATE VIRTUAL TABLE tsf_more USING fts5(body)", &[])?;
            Ok::<(), TestError>(())
        },
    );
    assert!(denied.is_err());
}
