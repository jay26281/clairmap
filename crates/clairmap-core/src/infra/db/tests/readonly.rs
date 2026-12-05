//! `Db::write_recording_failure` 与只读检查 `ReadOnlyDb`（LOG-001、LOG-003、PLT-011；storage.md 第 5 节）。

use clairmap_contracts::audit::{AuditAction, Via};
use serde_json::json;

use super::*;
use crate::infra::db::{AuditDetail, ReadOnlyDb, SqlErrorKind, WriteError};
use crate::modules::audit::{ChainVerdict, migrations, verify_chain};

fn intact(db: &Db) -> u64 {
    match verify_chain(db).expect("校验") {
        ChainVerdict::Intact { events, .. } => events,
        other => panic!("审计链应完整：{other:?}"),
    }
}

#[test]
fn log_001_write_recording_failure_commits_the_write_and_records_a_failure_event() {
    let env = Env::new();
    let db = env.open_project();
    let before = events(&db).len();

    let spec = OpSpec::new(AuditAction::ProjectCreate, Via::Cli)
        .target("note-1")
        .detail(AuditDetail::new().label("phase", "failed"));
    db.write_recording_failure(spec, |tx| insert_note(tx, "note-1", "残局"))
        .expect("业务写入提交");

    assert_eq!(count(&db, "tst_note"), 1, "业务写入照常提交");
    let all = events(&db);
    assert_eq!(all.len(), before + 1, "恰好一条事件，与业务写入同一事务");
    let event = all.last().unwrap();
    assert_eq!(event.action, "project_create");
    assert_eq!(event.outcome, "failure");
    assert_eq!(event.target.as_deref(), Some("note-1"));
    assert_eq!(event.detail, Some(json!({ "phase": "failed" })));
    assert_eq!(intact(&db) as usize, all.len());
}

#[test]
fn log_001_write_recording_failure_rolls_back_when_the_closure_itself_fails() {
    let env = Env::new();
    let db = env.open_project();
    let before = events(&db).len();

    let spec = OpSpec::new(AuditAction::ProjectCreate, Via::Cli).target("note-2");
    let result = db.write_recording_failure(spec, |tx| -> Result<(), TestError> {
        insert_note(tx, "note-2", "不会留下")?;
        Err(TestError::Rule("业务规则不满足"))
    });
    assert!(matches!(result, Err(WriteError::Op(TestError::Rule(_)))));

    assert_eq!(count(&db, "tst_note"), 0, "闭包失败：业务写入回滚");
    let all = events(&db);
    assert_eq!(all.len(), before + 1, "仍然恰好一条事件");
    let event = all.last().unwrap();
    assert_eq!(event.outcome, "failure");
    assert_eq!(
        event.detail,
        Some(json!({ "error_class": "business_rule" }))
    );
}

#[test]
fn log_003_write_recording_failure_is_not_a_way_around_the_audit() {
    let env = Env::new();
    let auditor = FlakyAuditor::new();
    let db = env
        .open_with(
            "project.db",
            Env::project_kind(),
            auditor.clone(),
            &[&TST_V1],
        )
        .expect("打开");
    auditor.start_failing();

    let spec = OpSpec::new(AuditAction::ProjectCreate, Via::Cli).target("note-3");
    let result = db.write_recording_failure(spec, |tx| insert_note(tx, "note-3", "审计故障"));
    assert!(matches!(result, Err(WriteError::Audit(_))), "{result:?}");
    auditor.recover();
    assert_eq!(count(&db, "tst_note"), 0, "审计写不进去：业务写入一并回滚");
}

#[test]
fn plt_011_read_only_open_neither_migrates_nor_creates_and_reports_the_status() {
    let env = Env::new();
    drop(env.open_project());
    let path = env.path("project.db");
    let before = fs::read(&path).expect("读库文件");

    // 程序升级后多了一步迁移：只报告待迁移，库文件逐字节不变。
    let db = ReadOnlyDb::open(&path, &KEY, Env::project_kind()).expect("只读打开");
    let status = db
        .migration_status(&[migrations(&Env::project_kind()), &TST_V2])
        .expect("迁移状况");
    assert_eq!(status.pending.len(), 1);
    assert_eq!(status.pending[0].module, "tst");
    assert_eq!(status.pending[0].db_version, 1);
    assert_eq!(status.pending[0].known_version, 2);
    assert!(status.too_new.is_empty() && status.unknown_modules.is_empty());
    assert!(!status.is_clean());
    let clean = db
        .migration_status(&[migrations(&Env::project_kind()), &TST_V1])
        .expect("迁移状况");
    assert!(clean.is_clean(), "{clean:?}");
    drop(db);
    assert_eq!(fs::read(&path).expect("读库文件"), before);

    // 库里的版本比程序新、有程序不认识的模块。
    let db = ReadOnlyDb::open(&path, &KEY, Env::project_kind()).expect("只读打开");
    let unknown = db
        .migration_status(&[migrations(&Env::project_kind())])
        .expect("迁移状况");
    assert_eq!(unknown.unknown_modules, ["tst"]);
}

#[test]
fn plt_011_read_only_status_reports_a_database_newer_than_the_program_and_tampered_migrations() {
    let env = Env::new();
    drop(
        env.open_with(
            "project.db",
            Env::project_kind(),
            Arc::new(SqlAuditor::new()),
            &[&TST_V2],
        )
        .expect("按新版本建库"),
    );
    let db =
        ReadOnlyDb::open(&env.path("project.db"), &KEY, Env::project_kind()).expect("只读打开");
    let newer = db
        .migration_status(&[migrations(&Env::project_kind()), &TST_V1])
        .expect("迁移状况");
    assert_eq!(newer.too_new.len(), 1);
    assert_eq!(newer.too_new[0].db_version, 2);
    assert_eq!(newer.too_new[0].known_version, 1);

    static TAMPERED: ModuleMigrations = ModuleMigrations {
        module: "tst",
        tables: TABLES,
        steps: &[
            Migration {
                version: 1,
                name: "note",
                sql: "-- 与已发布的内容不同\nCREATE TABLE tst_note (id TEXT PRIMARY KEY) STRICT;\n",
            },
            Migration {
                version: 2,
                name: "extra",
                sql: NOTE_V2_SQL,
            },
        ],
    };
    let tampered = db
        .migration_status(&[migrations(&Env::project_kind()), &TAMPERED])
        .expect("迁移状况");
    assert_eq!(tampered.checksum_mismatch, [("tst".to_string(), 1)]);
}

#[test]
fn plt_011_read_only_open_refuses_missing_files_wrong_keys_and_wrong_kinds() {
    let env = Env::new();
    drop(env.open_project());
    let path = env.path("project.db");

    // 不存在的库不会被创建。
    let missing = env.path("missing.db");
    let error = ReadOnlyDb::open(&missing, &KEY, Env::project_kind()).expect_err("文件不存在");
    assert!(matches!(error, DbError::CannotOpen { .. }), "{error}");
    assert!(!missing.exists(), "只读检查不得创建库文件");

    // 密钥不对与文件损坏同一个错误，不区分原因。
    let error = ReadOnlyDb::open(&path, &WRONG_KEY, Env::project_kind()).expect_err("密钥不对");
    assert!(matches!(error, DbError::Integrity { .. }), "{error}");

    // 库的类别或项目与声明不符。
    let error = ReadOnlyDb::open(&path, &KEY, DbKind::Global).expect_err("类别不符");
    assert!(matches!(error, DbError::WrongDatabase { .. }), "{error}");
    let other = DbKind::Project {
        project_id: "0190aaaa-0000-7000-8000-0000000000b2".to_string(),
    };
    let error = ReadOnlyDb::open(&path, &KEY, other).expect_err("项目不符");
    assert!(matches!(error, DbError::WrongDatabase { .. }), "{error}");
}

#[test]
fn plt_011_read_only_connection_cannot_write() {
    let env = Env::new();
    drop(env.open_project());
    let db =
        ReadOnlyDb::open(&env.path("project.db"), &KEY, Env::project_kind()).expect("只读打开");
    let error = db
        .read(|q| q.query_all("DELETE FROM aud_head", &[], |row| row.get_i64(0)))
        .expect_err("只读连接写不进去");
    let DbError::Sql(sql) = error else {
        panic!("应是 SQL 错误：{error}");
    };
    assert!(
        matches!(sql.kind(), SqlErrorKind::ReadOnly | SqlErrorKind::Misuse),
        "{sql}"
    );
    // 链头原样。
    let head = db
        .read(|q| q.query_i64("SELECT count(*) FROM aud_head", &[]))
        .expect("读链头");
    assert_eq!(head, 1);
}
