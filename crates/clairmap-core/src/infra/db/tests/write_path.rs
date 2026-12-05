//! 唯一写入口：同事务记账、业务失败记 failure / denied、审计失败即操作失败（LOG-001、LOG-003，ADR-0028 第 1–2 条）。

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use clairmap_contracts::audit::{AuditAction, Via};
use serde_json::json;

use super::*;
use crate::infra::db::{AuditDetail, SqlErrorKind, WriteError};
use crate::infra::ids::is_uuid_v7;
use crate::modules::audit::{ChainVerdict, details, verify_chain};

fn intact(db: &Db) -> u64 {
    match verify_chain(db).expect("校验") {
        ChainVerdict::Intact { events, .. } => events,
        other => panic!("审计链应完整：{other:?}"),
    }
}

#[test]
fn log_001_success_event_is_written_in_the_same_transaction() {
    let env = Env::new();
    let db = env.open_project();
    let before = events(&db).len();

    let spec = OpSpec::new(AuditAction::NoteAdd, Via::Gui).target("note-1");
    let result: Result<(), WriteError<TestError>> = db.write(spec, |tx| {
        insert_note(tx, "note-1", "第一条")?;
        tx.set_detail(details::batch_counts(1, 0, 0));
        Ok(())
    });
    result.expect("写入成功");

    let all = events(&db);
    assert_eq!(all.len(), before + 1, "恰好多一条事件");
    let event = all.last().unwrap();
    assert_eq!(event.action, "note_add");
    assert_eq!(event.outcome, "success");
    assert_eq!(event.via, "gui");
    assert_eq!(event.client_id, CLIENT);
    assert_eq!(event.project_id.as_deref(), Some(PROJECT));
    assert_eq!(event.target.as_deref(), Some("note-1"));
    assert_eq!(
        event.detail,
        Some(json!({ "succeeded": 1, "failed": 0, "skipped": 0 }))
    );
    assert_eq!(count(&db, "tst_note"), 1);
    assert_eq!(intact(&db) as usize, all.len());
}

#[test]
fn log_001_event_fields_follow_the_contract() {
    let env = Env::new();
    let db = env.open_global();
    db.write(OpSpec::new(AuditAction::ConfigChange, Via::Cli), |_tx| {
        Ok::<(), TestError>(())
    })
    .expect("写入");
    let (id, time, schema_version, project_id) = db
        .read(|q| {
            q.query_row(
                "SELECT id, time, schema_version, project_id FROM aud_event ORDER BY seq DESC LIMIT 1",
                &[],
                |row| {
                    Ok((
                        row.get_text(0)?,
                        row.get_text(1)?,
                        row.get_i64(2)?,
                        row.get_opt_text(3)?,
                    ))
                },
            )
        })
        .expect("读事件");
    assert!(is_uuid_v7(&id), "事件 ID 是 UUIDv7：{id}");
    assert_eq!(schema_version, 1);
    assert_eq!(project_id, None, "全局事件没有项目 ID");
    // RFC 3339 UTC，毫秒三位，以 Z 结尾
    assert_eq!(time.len(), 24, "{time}");
    assert!(time.ends_with('Z') && time.as_bytes()[10] == b'T', "{time}");
}

#[test]
fn log_001_spec_detail_is_used_unless_the_closure_sets_one() {
    let env = Env::new();
    let db = env.open_project();

    let with_spec = OpSpec::new(AuditAction::Export, Via::Cli)
        .detail(details::export("project", "json", false, 2));
    db.write(with_spec, |_tx| Ok::<(), TestError>(()))
        .expect("写入");
    let overridden = OpSpec::new(AuditAction::Export, Via::Cli)
        .detail(details::export("project", "json", false, 2));
    db.write(overridden, |tx| {
        tx.set_detail(details::export("project", "html", true, 9));
        Ok::<(), TestError>(())
    })
    .expect("写入");

    let exports = events_of(&db, "export");
    assert_eq!(exports.len(), 2);
    assert_eq!(exports[0].detail.as_ref().unwrap()["items"], 2);
    assert_eq!(exports[0].detail.as_ref().unwrap()["format"], "json");
    assert_eq!(exports[1].detail.as_ref().unwrap()["items"], 9);
    assert_eq!(
        exports[1].detail.as_ref().unwrap()["includes_plaintext"],
        true
    );
}

#[test]
fn log_003_business_failure_rolls_back_and_records_a_failure_event() {
    let env = Env::new();
    let db = env.open_project();
    let before = events(&db).len();

    let result = db.write(
        OpSpec::new(AuditAction::NoteAdd, Via::Cli).target("note-9"),
        |tx| {
            insert_note(tx, "note-9", "不会留下")?;
            Err::<(), _>(TestError::Rule("业务规则不满足"))
        },
    );
    match result {
        Err(WriteError::Op(TestError::Rule(text))) => assert_eq!(text, "业务规则不满足"),
        other => panic!("应返回业务错误：{other:?}"),
    }

    assert_eq!(count(&db, "tst_note"), 0, "业务写入已回滚");
    let all = events(&db);
    assert_eq!(all.len(), before + 1, "只多一条失败事件");
    let event = all.last().unwrap();
    assert_eq!(event.action, "note_add");
    assert_eq!(event.outcome, "failure");
    assert_eq!(event.target.as_deref(), Some("note-9"));
    assert_eq!(
        event.detail,
        Some(json!({ "error_class": "business_rule" }))
    );
    intact(&db);
}

#[test]
fn log_003_policy_rejection_is_recorded_as_denied() {
    let env = Env::new();
    let db = env.open_project();
    let result = db.write(
        OpSpec::new(AuditAction::ProjectDelete, Via::Cli).target("p-1"),
        |_tx| Err::<(), _>(TestError::Policy("默认项目不可删除")),
    );
    assert!(matches!(result, Err(WriteError::Op(TestError::Policy(_)))));
    let last = events(&db).pop().unwrap();
    assert_eq!(last.action, "project_delete");
    assert_eq!(last.outcome, "denied");
    assert_eq!(last.detail, Some(json!({ "error_class": "policy" })));
}

#[test]
fn log_003_sql_error_in_the_closure_is_a_failure_with_its_class() {
    let env = Env::new();
    let db = env.open_project();
    db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        insert_note(tx, "dup", "a")?;
        Ok::<(), TestError>(())
    })
    .expect("第一次");
    let result = db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        insert_note(tx, "dup", "b")?;
        Ok::<(), TestError>(())
    });
    let Err(WriteError::Op(TestError::Sql(err))) = result else {
        panic!("主键冲突应是 SQL 错误");
    };
    assert_eq!(err.kind(), SqlErrorKind::Constraint);
    assert!(
        err.message().is_some_and(|m| m.contains("tst_note.id")),
        "约束说明只含表名与列名：{err}"
    );
    let last = events(&db).pop().unwrap();
    assert_eq!(last.outcome, "failure");
    assert_eq!(last.detail, Some(json!({ "error_class": "sql_error" })));
    assert_eq!(count(&db, "tst_note"), 1);
}

#[test]
fn log_003_audit_failure_fails_the_operation_and_rolls_everything_back() {
    let env = Env::new();
    let flaky = FlakyAuditor::new();
    let db = env
        .open_with("project.db", Env::project_kind(), flaky.clone(), &[&TST_V1])
        .expect("打开");
    let before = events(&db).len();
    let hlc_before = persisted_hlc(&db);

    flaky.start_failing();
    let result = db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        insert_note(tx, "lost", "审计写不进去时必须一起回滚")?;
        Ok::<(), TestError>(())
    });
    match result {
        Err(WriteError::Audit(err)) => {
            let text = err.to_string();
            assert!(!text.contains("审计写不进去时必须一起回滚"), "{text}");
        }
        other => panic!("应返回审计错误：{other:?}"),
    }
    assert_eq!(
        count(&db, "tst_note"),
        0,
        "业务写入随审计失败一起回滚（LOG-003）"
    );
    assert_eq!(events(&db).len(), before, "没有留下半条事件");
    assert_eq!(
        persisted_hlc(&db),
        hlc_before,
        "回滚的事务不推进持久化的 HLC"
    );

    // 审计恢复后，同一个 Db 继续正常工作
    flaky.recover();
    db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        insert_note(tx, "ok", "x")?;
        Ok::<(), TestError>(())
    })
    .expect("恢复后可写");
    assert_eq!(count(&db, "tst_note"), 1);
    assert_eq!(intact(&db) as usize, events(&db).len());
}

fn persisted_hlc(db: &Db) -> i64 {
    db.read(|q| {
        q.query_i64(
            "SELECT last_hlc FROM sys_hlc_state WHERE name = 'main'",
            &[],
        )
    })
    .expect("读 HLC 状态")
}

#[test]
fn log_003_audit_failure_while_recording_a_failure_keeps_both_errors() {
    let env = Env::new();
    let flaky = FlakyAuditor::new();
    let db = env
        .open_with("project.db", Env::project_kind(), flaky.clone(), &[&TST_V1])
        .expect("打开");
    let before = events(&db).len();
    flaky.start_failing();
    let result = db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |_tx| {
        Err::<(), _>(TestError::Rule("业务失败"))
    });
    match result {
        Err(WriteError::OpAndAudit { op, audit }) => {
            assert!(matches!(op, TestError::Rule("业务失败")));
            assert!(audit.to_string().contains("审计"));
        }
        other => panic!("应同时保留两个错误：{other:?}"),
    }
    assert_eq!(events(&db).len(), before);
}

#[test]
fn log_003_invalid_target_or_detail_fails_the_operation() {
    let env = Env::new();
    let db = env.open_project();
    let before = events(&db).len();

    // target 是名称而不是 ID
    let named = db.write(
        OpSpec::new(AuditAction::ProjectRename, Via::Cli).target("临澜示例科技有限公司"),
        |tx| {
            insert_note(tx, "n1", "x")?;
            Ok::<(), TestError>(())
        },
    );
    assert!(matches!(named, Err(WriteError::Audit(_))), "{named:?}");

    // detail 里混入了名称
    let leaking = db.write(OpSpec::new(AuditAction::Export, Via::Cli), |tx| {
        insert_note(tx, "n2", "x")?;
        tx.set_detail(AuditDetail::new().id("company", "临澜示例科技有限公司"));
        Ok::<(), TestError>(())
    });
    assert!(matches!(leaking, Err(WriteError::Audit(_))), "{leaking:?}");

    assert_eq!(count(&db, "tst_note"), 0, "两次都整体回滚");
    assert_eq!(events(&db).len(), before);
}

#[test]
fn log_003_read_connection_cannot_write() {
    let env = Env::new();
    let db = env.open_project();
    assert_eq!(db.reader_pragma_for_tests("query_only"), "1");

    // 经只读查询接口尝试写入（INSERT … RETURNING 会被当作查询执行）：连接上的授权回调在编译时就拒绝
    let returning = "INSERT INTO tst_note (id, body, created_by, created_hlc) VALUES ('r', 'r', 'c', 1) RETURNING id";
    let err = db
        .read(|q| q.query_all(returning, &[], |row| row.get_text(0)))
        .expect_err("只读连接不能写");
    let DbError::Sql(err) = err else {
        panic!("应是 SQL 错误");
    };
    assert_eq!(err.kind(), SqlErrorKind::Misuse);

    // 授权回调之外，连接自己也拒绝：以只读方式打开（READ_ONLY）加 query_only。绕过授权回调直接执行，得到引擎自己的拒绝
    let plain =
        "INSERT INTO tst_note (id, body, created_by, created_hlc) VALUES ('r', 'r', 'c', 1)";
    let err = db
        .reader_raw_execute_for_tests(plain)
        .expect_err("引擎也拒绝");
    assert_eq!(err.kind(), SqlErrorKind::ReadOnly);

    // 即使先关掉 query_only（授权回调会拒绝这条 PRAGMA，这里绕过它直接关），只读打开的连接仍然写不进去
    db.reader_raw_execute_for_tests("PRAGMA query_only = OFF")
        .expect("绕过授权回调可以关掉 query_only");
    assert_eq!(db.reader_pragma_for_tests("query_only"), "0");
    let again = db
        .reader_raw_execute_for_tests(plain)
        .expect_err("关掉 query_only 后仍然不能写");
    assert_eq!(again.kind(), SqlErrorKind::ReadOnly);
    assert_eq!(count(&db, "tst_note"), 0);
}

#[test]
fn arc_005_write_transaction_rejects_control_statements_pragma_and_ddl() {
    let env = Env::new();
    let db = env.open_project();
    for sql in [
        "COMMIT",
        "ROLLBACK",
        "BEGIN",
        "SAVEPOINT x",
        "PRAGMA query_only = ON",
        "PRAGMA writable_schema = ON",
        "CREATE TABLE tst_extra (a TEXT) STRICT",
        "DROP TRIGGER aud_event_no_update",
        "ATTACH DATABASE 'x.db' AS x",
        "VACUUM",
    ] {
        let result = db.write(OpSpec::new(AuditAction::ConfigChange, Via::Cli), |tx| {
            tx.execute(sql, &[])?;
            Ok::<(), TestError>(())
        });
        let Err(WriteError::Op(TestError::Sql(err))) = result else {
            panic!("{sql} 应被拒绝");
        };
        assert_eq!(err.kind(), SqlErrorKind::Misuse, "{sql}");
        let last = events(&db).pop().unwrap();
        assert_eq!(last.outcome, "failure", "{sql} 被拒绝也要留下失败事件");
    }
    // 触发器仍在
    assert_eq!(
        db.read(|q| q.query_i64(
            "SELECT count(*) FROM sqlite_master WHERE type = 'trigger' AND name = 'aud_event_no_update'",
            &[]
        ))
        .unwrap(),
        1
    );
}

/// 数据库层不允许业务 SQL 改动的连接设置：被拒绝的语句不得留下任何效果（DB-02）。
const GUARDED_SETTINGS: [&str; 6] = [
    "writable_schema",
    "foreign_keys",
    "recursive_triggers",
    "temp_store",
    "synchronous",
    "journal_mode",
];

fn writer_settings(db: &Db) -> Vec<String> {
    GUARDED_SETTINGS
        .iter()
        .map(|name| db.writer_pragma_for_tests(name))
        .collect()
}

fn reader_settings(db: &Db) -> Vec<String> {
    GUARDED_SETTINGS
        .iter()
        .chain(&["query_only"])
        .map(|name| db.reader_pragma_for_tests(name))
        .collect()
}

fn schema_objects(db: &Db) -> Vec<String> {
    db.read(|q| {
        q.query_all(
            "SELECT type || ':' || name FROM sqlite_master ORDER BY type, name",
            &[],
            |row| row.get_text(0),
        )
    })
    .expect("读结构")
}

/// 审查列出的绕过写法：前导分号、注释、多语句、被拒绝语句后面带的 PRAGMA。
const WRITE_BYPASSES: &[&str] = &[
    "; COMMIT",
    ";BEGIN",
    ";;ROLLBACK",
    "; END",
    "; SAVEPOINT a",
    "/*x*/ ; ATTACH DATABASE 'x.db' AS x",
    "-- c\n;\n PRAGMA writable_schema = ON",
    ";PRAGMA writable_schema = ON",
    "; ; PRAGMA writable_schema=1",
    "; DROP TRIGGER aud_event_no_update",
    "; CREATE TABLE tst_extra (a TEXT) STRICT",
    "; ALTER TABLE tst_note ADD COLUMN extra TEXT",
    "; VACUUM",
    "SELECT 1; PRAGMA writable_schema = ON",
    "SELECT 1; PRAGMA recursive_triggers = OFF",
    "SELECT 1; PRAGMA foreign_keys = OFF",
    "SELECT 1; PRAGMA temp_store = FILE",
    "SELECT 1; COMMIT",
    "SELECT 1; /* 注释 */ DROP TRIGGER aud_event_no_update",
    "DELETE FROM tst_note; DROP TRIGGER aud_event_no_update",
    "SELECT 'a;b'; PRAGMA writable_schema = ON",
    "SELECT 1\0; PRAGMA writable_schema = ON",
];

#[test]
fn arc_005_write_guard_cannot_be_bypassed_by_leading_semicolons_comments_or_extra_statements() {
    let env = Env::new();
    let db = env.open_project();
    let settings = writer_settings(&db);
    let objects = schema_objects(&db);
    assert_eq!(settings[0], "0", "writable_schema 默认关闭");

    for sql in WRITE_BYPASSES {
        let result = db.write(OpSpec::new(AuditAction::ConfigChange, Via::Cli), |tx| {
            tx.execute(sql, &[])?;
            Ok::<(), TestError>(())
        });
        let Err(WriteError::Op(TestError::Sql(err))) = result else {
            panic!("{sql:?} 应被拒绝：{result:?}");
        };
        assert_eq!(err.kind(), SqlErrorKind::Misuse, "{sql:?}");
        // 被拒绝的语句没有在编译期改动连接设置，也没有碰过结构与触发器
        assert_eq!(writer_settings(&db), settings, "{sql:?} 之后连接设置变了");
        assert_eq!(schema_objects(&db), objects, "{sql:?} 之后结构变了");
        // 查询接口（同一个守卫）同样拒绝
        let queried = db.write(OpSpec::new(AuditAction::ConfigChange, Via::Cli), |tx| {
            tx.query_all(sql, &[], |row| row.get_text(0))?;
            Ok::<(), TestError>(())
        });
        assert!(
            matches!(&queried, Err(WriteError::Op(TestError::Sql(e))) if e.kind() == SqlErrorKind::Misuse),
            "{sql:?}：{queried:?}"
        );
    }
    // 之后写入口仍然可用，触发器仍在起作用
    db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        insert_note(tx, "after-bypass-attempts", "x")?;
        Ok::<(), TestError>(())
    })
    .expect("仍可写入");
    intact(&db);
}

#[test]
fn arc_005_the_authorizer_alone_rejects_statements_the_text_guard_could_miss() {
    // 绕过文本守卫、只经连接上的授权回调：SQLite 在编译时按解析后的动作授权，与文本怎么写无关
    let env = Env::new();
    let db = env.open_project();
    let settings = writer_settings(&db);
    let objects = schema_objects(&db);

    let mut denied: Vec<&str> = WRITE_BYPASSES
        .iter()
        .copied()
        // VACUUM 没有授权动作，只由文本守卫与“事务内不能 VACUUM”拦截；
        // 内嵌 NUL 的文本 SQLite 读到 NUL 就当作结束，后面的语句根本不会被编译（下面单独验证没有效果）
        .filter(|sql| !sql.contains("VACUUM") && !sql.contains('\0'))
        .collect();
    denied.extend([
        "BEGIN",
        "COMMIT",
        "ROLLBACK",
        "SAVEPOINT s",
        "RELEASE s",
        "ATTACH DATABASE ':memory:' AS zz",
        "DETACH DATABASE zz",
        "PRAGMA writable_schema = ON",
        "PRAGMA query_only = OFF",
        "PRAGMA temp_store = FILE",
        "PRAGMA table_info(tst_note)",
        "CREATE TABLE tst_extra (a TEXT) STRICT",
        "CREATE TEMP TABLE tst_tmp (a TEXT)",
        "CREATE INDEX tst_note_extra ON tst_note(body)",
        "CREATE VIEW tst_view AS SELECT 1",
        "CREATE TRIGGER tst_trg AFTER INSERT ON tst_note BEGIN SELECT 1; END",
        "DROP TABLE tst_note",
        "DROP TRIGGER aud_event_no_update",
        "DROP TRIGGER aud_head_step_only",
        "ALTER TABLE tst_note ADD COLUMN extra TEXT",
        "REINDEX",
        "ANALYZE",
        "UPDATE sqlite_master SET sql = ''",
        "DELETE FROM sqlite_master",
        "SELECT load_extension('x')",
    ]);
    for sql in denied {
        let err = db
            .writer_authorized_for_tests(sql)
            .expect_err(&format!("{sql:?} 应被授权回调拒绝"));
        if sql.contains("sqlite_master") || sql.contains("load_extension") {
            // SQLite 自己就不允许改 sqlite_master、也没有启用扩展加载（先于授权回调报错）：两层都挡得住
            assert!(
                matches!(err.kind(), SqlErrorKind::Misuse | SqlErrorKind::Other),
                "{sql:?}：{err}"
            );
        } else {
            assert_eq!(err.kind(), SqlErrorKind::Misuse, "{sql:?}：{err}");
        }
        assert_eq!(writer_settings(&db), settings, "{sql:?} 之后连接设置变了");
        assert_eq!(schema_objects(&db), objects, "{sql:?} 之后结构变了");
    }
    let _ = db.writer_authorized_for_tests("SELECT 1\0; PRAGMA writable_schema = ON");
    assert_eq!(writer_settings(&db), settings, "NUL 之后的语句没有效果");
    // 业务写入仍然放行（授权回调只拒绝不该有的动作）
    let ok = "INSERT INTO tst_note (id, body, created_by, created_hlc) VALUES ('a', 'x', 'c', 1); \
              UPDATE tst_note SET body = 'y' WHERE id = 'a'; DELETE FROM tst_note WHERE id = 'a'";
    db.writer_authorized_for_tests(ok).expect("增删改放行");
}

#[test]
fn arc_005_read_connection_only_runs_read_only_pragmas() {
    // DB-05：读连接的 PRAGMA 只放行白名单里的读取形式，赋值一律拒绝（temp_store、query_only、进程级的 cipher 设置等）
    let env = Env::new();
    let db = env.open_project();
    let settings = reader_settings(&db);
    assert_eq!(db.reader_pragma_for_tests("temp_store"), "2");
    assert_eq!(db.reader_pragma_for_tests("query_only"), "1");

    // 注意不在测试里碰 cipher_memory_security：它是进程级设置，授权回调的单元测试覆盖它
    for sql in [
        "PRAGMA temp_store = FILE",
        "PRAGMA temp_store = 1",
        "PRAGMA temp_store(1)",
        "PRAGMA query_only = OFF",
        "PRAGMA query_only(0)",
        "PRAGMA journal_mode = DELETE",
        "PRAGMA foreign_keys = OFF",
        "PRAGMA recursive_triggers = OFF",
        "PRAGMA user_version = 7",
        "PRAGMA writable_schema = ON",
        "PRAGMA wal_checkpoint(TRUNCATE)",
        "PRAGMA incremental_vacuum",
        "; PRAGMA temp_store = FILE",
        "SELECT 1; PRAGMA temp_store = FILE",
    ] {
        let err = db
            .read(|q| q.query_all(sql, &[], |row| row.get_text(0)))
            .expect_err(&format!("{sql:?} 应被拒绝"));
        let DbError::Sql(err) = err else {
            panic!("{sql:?}：应是 SQL 错误");
        };
        assert_eq!(err.kind(), SqlErrorKind::Misuse, "{sql:?}");
        // 绕过文本守卫、只经授权回调：同样拒绝
        let authorized = db
            .reader_authorized_for_tests(sql)
            .expect_err(&format!("{sql:?} 应被授权回调拒绝"));
        assert_eq!(authorized.kind(), SqlErrorKind::Misuse, "{sql:?}");
        assert_eq!(
            reader_settings(&db),
            settings,
            "{sql:?} 之后读连接的设置变了"
        );
    }

    // 白名单里的读取形式照常可用
    let columns = db
        .read(|q| q.query_all("PRAGMA table_info(tst_note)", &[], |row| row.get_text(1)))
        .expect("table_info");
    assert!(columns.iter().any(|c| c == "body"));
    let tables = db
        .read(|q| q.query_all("PRAGMA table_list", &[], |row| row.get_text(1)))
        .expect("table_list");
    assert!(tables.iter().any(|t| t == "tst_note"));
    assert_eq!(
        db.read(|q| q.query_text("PRAGMA integrity_check", &[]))
            .expect("integrity_check"),
        "ok"
    );
    assert!(
        db.read(|q| q.query_all("PRAGMA cipher_integrity_check", &[], |row| row.get_text(0)))
            .expect("cipher_integrity_check")
            .is_empty()
    );
    assert_eq!(
        db.read(|q| q.query_text("PRAGMA journal_mode", &[]))
            .expect("journal_mode"),
        "wal"
    );
    assert_eq!(
        db.read(|q| q.query_i64("PRAGMA temp_store", &[]))
            .expect("temp_store"),
        2
    );
}

#[test]
fn arc_005_connections_keep_the_engine_level_protections_on() {
    // 授权回调之外的另一层：DEFENSIVE 使 writable_schema 与影子表写入失效，递归触发器让 REPLACE 也触发 DELETE 触发器
    let env = Env::new();
    let db = env.open_project();
    assert_eq!(db.writer_pragma_for_tests("recursive_triggers"), "1");
    assert_eq!(db.reader_pragma_for_tests("recursive_triggers"), "1");
    // 在特权范围里打开 writable_schema，DEFENSIVE 仍使对 sqlite_master 的直接写入失败
    db.tamper_for_tests("PRAGMA writable_schema = ON")
        .expect("特权范围里可以设置");
    let objects = schema_objects(&db);
    let err = db
        .tamper_for_tests("UPDATE sqlite_master SET sql = sql WHERE name = 'aud_event_no_update'")
        .expect_err("DEFENSIVE 挡住直接改 sqlite_master");
    assert!(
        matches!(
            err.kind(),
            SqlErrorKind::Other | SqlErrorKind::Constraint | SqlErrorKind::Misuse
        ),
        "{err}"
    );
    db.tamper_for_tests("PRAGMA writable_schema = OFF").unwrap();
    assert_eq!(schema_objects(&db), objects);
}

#[test]
fn log_003_panic_in_the_closure_rolls_back_and_leaves_the_db_usable() {
    let env = Env::new();
    let db = env.open_project();
    let before = events(&db).len();

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let _ = db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
            insert_note(tx, "panic", "x")?;
            if tx.hlc_packed() > 0 {
                panic!("测试：业务代码 panic");
            }
            Ok::<(), TestError>(())
        });
    }));
    assert!(outcome.is_err(), "panic 应向外传播");

    assert_eq!(count(&db, "tst_note"), 0, "展开时回滚");
    db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        insert_note(tx, "after", "x")?;
        Ok::<(), TestError>(())
    })
    .expect("panic 之后仍可写");
    assert_eq!(count(&db, "tst_note"), 1);
    assert_eq!(events(&db).len(), before + 1, "panic 的那次没有留下事件");
    intact(&db);
}

#[test]
fn log_003_events_never_contain_business_names() {
    let env = Env::new();
    let db = env.open_project();
    let secret = "临澜示例科技有限公司-管理员密码-Passw0rd!";
    db.write(
        OpSpec::new(AuditAction::NoteAdd, Via::Cli).target("note-7"),
        |tx| {
            insert_note(tx, "note-7", secret)?;
            tx.set_detail(details::batch_counts(1, 0, 0));
            Ok::<(), TestError>(())
        },
    )
    .expect("写入");
    let failed = db.write(OpSpec::new(AuditAction::NoteEdit, Via::Cli), |tx| {
        insert_note(tx, "note-7", secret)?;
        Ok::<(), TestError>(())
    });
    assert!(failed.is_err());

    // 事件表的全部列拼起来，不得出现业务内容
    let dump = db
        .read(|q| {
            q.query_all(
                "SELECT id || time || client_id || ifnull(project_id,'') || via || action || outcome \
                 || ifnull(target,'') || ifnull(detail,'') || prev_hash || hash FROM aud_event",
                &[],
                |row| row.get_text(0),
            )
        })
        .expect("导出事件");
    assert!(!dump.is_empty());
    for line in dump {
        assert!(!line.contains("临澜"), "{line}");
        assert!(!line.contains("Passw0rd"), "{line}");
    }
}

#[test]
fn log_003_db_can_be_shared_between_threads() {
    let env = Env::new();
    let db = Arc::new(env.open_project());
    std::thread::scope(|scope| {
        for worker in 0..4 {
            let db = Arc::clone(&db);
            scope.spawn(move || {
                for i in 0..10 {
                    db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
                        insert_note(tx, &format!("w{worker}-{i:02}"), "x")?;
                        Ok::<(), TestError>(())
                    })
                    .expect("写入");
                }
            });
        }
    });
    assert_eq!(count(&db, "tst_note"), 40);
    assert_eq!(events_of(&db, "note_add").len(), 40);
    intact(&db);
}

#[test]
fn log_003_append_once_records_the_event_exactly_once_and_never_skips_it() {
    // 幂等补记（SEC-014 的延后补记用它）：链上没有就追加，已有就什么也不写；查重与追加在同一个写事务里。
    let env = Env::new();
    let db = env.open_global();
    let spec = || {
        OpSpec::new(AuditAction::KeyImport, Via::Cli)
            .target("0123456789abcdef")
            .detail(details::key_transfer("none"))
    };
    fn recorded(view: &crate::infra::db::Query<'_>) -> Result<bool, SqlError> {
        crate::modules::audit::events_of(view, AuditAction::KeyImport, "0123456789abcdef")
            .map(|found| !found.is_empty())
    }
    let before = events(&db).len();
    assert!(db.append_once(spec(), recorded).expect("第一次追加"));
    assert!(!db.append_once(spec(), recorded).expect("第二次不追加"));
    let all = events(&db);
    assert_eq!(all.len(), before + 1, "恰好一条");
    let event = all.last().expect("事件");
    assert_eq!(event.action, "key_import");
    assert_eq!(event.outcome, "success");
    assert_eq!(event.detail, Some(json!({ "protection": "none" })));
    assert_eq!(intact(&db), u64::try_from(before + 1).expect("计数"));

    // 查重出错：什么也不写，错误原样返回。
    let failed = db.append_once(spec(), |_view| Err(SqlError::misuse("测试注入的查重失败")));
    assert!(matches!(failed, Err(WriteError::Op(_))), "{failed:?}");
    assert_eq!(events(&db).len(), before + 1);
}
