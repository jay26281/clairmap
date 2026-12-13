//! 任务表（`job` 模块，L 类）：结构 lint、迁移记录、入队幂等与 generation（ARC-005、ARC-009、ING-005、ING-012）；
//! 任务状态机、尝试记录、子文件预算与 `parse` 操作的启动恢复（SBX-004、SBX-005、NFR-005；docs/specs/sandbox.md 第 10、12、13 节）。

use std::collections::BTreeSet;
use std::sync::Arc;

use clairmap_contracts::audit::{AuditAction, Via};

use clairmap_contracts::config::SandboxLevel;
use clairmap_contracts::ir::ParserInfo;
use clairmap_contracts::system::LevelAssessment;
use clairmap_contracts::worker::{
    AttemptResult, DoneWarnings, Missing, Reason, TestKind, WorkerKind,
};

use super::migrate::migration_events;
use super::*;
use crate::infra::db::{JOB, OpHandle, SqlErrorKind, lint_schema};
use crate::infra::ids::is_uuid_v7;
use crate::infra::jobs::{self, Claimed, Finished, JobKind, TaskState, TreeBudget};
use crate::infra::sandbox::{AttemptExit, AttemptOutcome, ExitKind};

fn open_with_jobs(env: &Env) -> Db {
    env.open_with(
        "project.db",
        Env::project_kind(),
        Arc::new(SqlAuditor::new()),
        &[&JOB],
    )
    .expect("打开带任务表的项目库")
}

/// 在一个带审计的事务里入队，返回每次调用是否新建了任务。
fn enqueue_in_one_tx(db: &Db, calls: &[(&str, u32)]) -> Vec<bool> {
    db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        let mut created = Vec::new();
        for (subject, generation) in calls {
            created.push(jobs::enqueue_once(
                tx,
                JobKind::Parse,
                subject,
                *generation,
            )?);
        }
        Ok::<_, TestError>(created)
    })
    .expect("入队事务")
}

/// 一张表上的索引名（不含 SQLite 自动建的）。
fn indexes_of(db: &Db, table: &str) -> BTreeSet<String> {
    db.read(|view| {
        view.query_all(
            "SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = ?1",
            &[Param::from(table)],
            |row| row.get_text(0),
        )
    })
    .unwrap()
    .into_iter()
    .filter(|name| !name.starts_with("sqlite_"))
    .collect()
}

/// 一张表的列：（列名，声明类型，非空，缺省值），按列序。
fn columns_of(db: &Db, table: &str) -> Vec<(String, String, bool, Option<String>)> {
    db.read(|view| {
        view.query_all(
            &format!("SELECT name, type, \"notnull\", dflt_value FROM pragma_table_info('{table}') ORDER BY cid"),
            &[],
            |row| {
                Ok((
                    row.get_text(0)?,
                    row.get_text(1)?,
                    row.get_i64(2)? == 1,
                    row.get_opt_text(3)?,
                ))
            },
        )
    })
    .unwrap()
}

fn parse_count(db: &Db) -> i64 {
    db.read(|view| jobs::count(view, JobKind::Parse))
        .expect("计数")
}

#[test]
fn arc_005_job_table_passes_the_schema_lint_and_is_registered_as_a_local_table() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    let modules = [crate::modules::audit::migrations(db.kind()), &JOB];
    let problems = db.read(|view| lint_schema(view, &modules)).unwrap();
    assert!(problems.is_empty(), "{problems:?}");

    assert_eq!(JOB.module, "job");
    assert_eq!(
        JOB.steps.iter().map(|step| step.name).collect::<Vec<_>>(),
        ["task", "attempt", "slot", "queue"]
    );
    assert_eq!(
        JOB.tables
            .iter()
            .map(|table| table.name)
            .collect::<Vec<_>>(),
        ["job_task", "job_attempt", "job_queue_count"]
    );
    assert!(JOB.tables.iter().all(|table| table.class == TableClass::L));
    assert_eq!(
        indexes_of(&db, "job_task"),
        BTreeSet::from(
            [
                "job_task_op",
                "job_task_queue",
                "job_task_queued_kind",
                "job_task_root",
                "job_task_subject"
            ]
            .map(String::from)
        )
    );
    assert_eq!(
        indexes_of(&db, "job_attempt"),
        BTreeSet::from(["job_attempt_op", "job_attempt_task_ordinal"].map(String::from))
    );

    // 每个模块各记一条迁移事件，job 在审计表之后补记
    let migrated = migration_events(&db);
    for step in [
        ("job".to_string(), 0, 1),
        ("job".to_string(), 1, 2),
        ("job".to_string(), 2, 3),
        ("job".to_string(), 3, 4),
    ] {
        assert!(migrated.contains(&step), "{migrated:?}");
    }
    assert_eq!(
        count(&db, "sys_migration"),
        7,
        "sys 一步、aud 两步、job 四步"
    );
    // 重新打开不再迁移，也不再记事件
    let events_before = events(&db).len();
    drop(db);
    let db = open_with_jobs(&env);
    assert_eq!(events(&db).len(), events_before);
}

#[test]
fn ing_005_enqueue_once_creates_one_task_per_kind_subject_and_generation() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    assert_eq!(parse_count(&db), 0);

    // 同一个事务里：同一个 (kind, subject, generation) 第二次不新建
    let first = enqueue_in_one_tx(&db, &[("doc_a", 0), ("doc_a", 0), ("doc_b", 0)]);
    assert_eq!(first, [true, false, true]);
    assert_eq!(parse_count(&db), 2);

    // 另一个事务：已存在的不再新建；新的 generation 追加新任务（以后重解析用）
    let second = enqueue_in_one_tx(
        &db,
        &[("doc_a", 0), ("doc_a", 1), ("doc_a", 1), ("doc_c", 2)],
    );
    assert_eq!(second, [false, true, false, true]);
    assert_eq!(parse_count(&db), 4);
    assert_eq!(db.read(jobs::queued_count).unwrap(), 4);

    // 行内容：缺省值、状态、HLC 与 UUIDv7 的任务 ID
    #[allow(clippy::type_complexity)]
    let rows: Vec<(
        String,
        String,
        String,
        i64,
        String,
        i64,
        i64,
        Option<String>,
        i64,
        i64,
    )> = db
        .read(|view| {
            view.query_all(
                "SELECT task_id, kind, subject_id, generation, state, priority, attempts, \
                        error_class, created_hlc, updated_hlc \
                 FROM job_task ORDER BY subject_id, generation",
                &[],
                |row| {
                    Ok((
                        row.get_text(0)?,
                        row.get_text(1)?,
                        row.get_text(2)?,
                        row.get_i64(3)?,
                        row.get_text(4)?,
                        row.get_i64(5)?,
                        row.get_i64(6)?,
                        row.get_opt_text(7)?,
                        row.get_i64(8)?,
                        row.get_i64(9)?,
                    ))
                },
            )
        })
        .unwrap();
    assert_eq!(rows.len(), 4);
    let subjects: Vec<(&str, i64)> = rows.iter().map(|row| (row.2.as_str(), row.3)).collect();
    assert_eq!(
        subjects,
        [("doc_a", 0), ("doc_a", 1), ("doc_b", 0), ("doc_c", 2)]
    );
    for row in &rows {
        assert!(is_uuid_v7(&row.0), "任务 ID 是 UUIDv7：{}", row.0);
        assert_eq!(row.1, "parse");
        assert_eq!(
            (row.4.as_str(), row.5, row.6, &row.7),
            ("queued", 0, 0, &None)
        );
        assert!(row.8 > 0 && row.8 == row.9, "创建与更新用同一个 HLC");
    }
    let ids: BTreeSet<&str> = rows.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(ids.len(), 4, "任务 ID 互不相同");
}

#[test]
fn ing_005_a_rolled_back_transaction_enqueues_nothing_and_duplicates_never_add_rows() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    // 文档入库与入队在同一个事务里：事务失败则任务也不在
    let failed = db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        assert!(jobs::enqueue_once(tx, JobKind::Parse, "doc_x", 0)?);
        Err::<(), _>(TestError::Rule("入库失败"))
    });
    assert!(failed.is_err());
    assert_eq!(parse_count(&db), 0, "回滚后没有任务");

    // 反复导入同一份内容：任务数不变（ING-005 以 job_task 行数断言）
    for _ in 0..5 {
        enqueue_in_one_tx(&db, &[("doc_x", 0)]);
    }
    assert_eq!(parse_count(&db), 1);
}

#[test]
fn arc_009_job_task_has_no_autoincrement_key_and_enqueue_ids_are_unique_across_many_tasks() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    let subjects: Vec<String> = (0..300).map(|index| format!("doc_{index:04}")).collect();
    let calls: Vec<(&str, u32)> = subjects.iter().map(|s| (s.as_str(), 0)).collect();
    let created = enqueue_in_one_tx(&db, &calls);
    assert!(created.iter().all(|new| *new));
    let distinct: i64 = db
        .read(|view| view.query_i64("SELECT count(DISTINCT task_id) FROM job_task", &[]))
        .unwrap();
    assert_eq!(distinct, 300);
    // 主键是文本任务 ID，不是 rowid 别名
    let key_types: Vec<(String, String)> = db
        .read(|view| {
            view.query_all(
                "SELECT name, type FROM pragma_table_info('job_task') WHERE pk > 0",
                &[],
                |row| Ok((row.get_text(0)?, row.get_text(1)?)),
            )
        })
        .unwrap();
    assert_eq!(key_types, [("task_id".to_string(), "TEXT".to_string())]);
}

/// `job` 模块停在第 1 步（切片 2b 的状态）。
fn job_v1() -> ModuleMigrations {
    ModuleMigrations {
        module: JOB.module,
        tables: &JOB.tables[..1],
        steps: &JOB.steps[..1],
    }
}

/// 一列的（列名，声明类型，非空，缺省值）。
type Column = (String, String, bool, Option<String>);

/// 第 2 步（`attempt`）的列名与约束在切片 3 第 0 步定死（docs/specs/sandbox.md 第 12.2、13 节）：改了要经主会话。
#[test]
fn arc_005_job_step_2_freezes_the_task_columns_and_the_attempt_table() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    let task: Vec<Column> = columns_of(&db, "job_task");
    let names: Vec<&str> = task.iter().map(|column| column.0.as_str()).collect();
    assert_eq!(
        names,
        [
            "task_id",
            "kind",
            "subject_id",
            "generation",
            "state",
            "priority",
            "attempts",
            "error_class",
            "created_hlc",
            "updated_hlc",
            "op_id",
            "root_task_id",
            "depth",
            "tree_children",
            "tree_child_bytes",
        ]
    );
    let find = |columns: &[Column], name: &str| -> Column {
        columns
            .iter()
            .find(|column| column.0 == name)
            .cloned()
            .unwrap_or_else(|| panic!("缺少列 {name}"))
    };
    assert_eq!(
        find(&task, "op_id"),
        ("op_id".into(), "TEXT".into(), false, None)
    );
    assert_eq!(
        find(&task, "root_task_id"),
        ("root_task_id".into(), "TEXT".into(), true, None)
    );
    for counter in ["depth", "tree_children", "tree_child_bytes"] {
        assert_eq!(
            find(&task, counter),
            (counter.into(), "INTEGER".into(), true, Some("0".into()))
        );
    }

    let attempt = columns_of(&db, "job_attempt");
    let names: Vec<&str> = attempt.iter().map(|column| column.0.as_str()).collect();
    assert_eq!(
        names,
        [
            "attempt_id",
            "task_id",
            "op_id",
            "ordinal",
            "started_hlc",
            "ended_hlc",
            "duration_ms",
            "result",
            "reason",
            "sandbox_level",
            "missing",
            "worker_kind",
            "worker_version",
            "parser_id",
            "parser_version",
            "peak_memory",
            "bytes_read",
            "read_charged",
            "output_bytes",
            "children",
            "child_bytes",
            "truncated",
            "omitted_blocks",
            "omitted_children",
            "warnings",
            "stderr_bytes",
            "exit_kind",
            "exit_code",
            // 第 3 步（切片 5 修复）：任务占用并发槽位的时间，可空。
            "slot_ms",
        ]
    );
    assert_eq!(
        find(&attempt, "slot_ms"),
        ("slot_ms".into(), "INTEGER".into(), false, None)
    );
    // 主键是文本尝试 ID，不是 rowid 别名；任务 ID 是同模块的外键
    let key_types: Vec<(String, String)> = db
        .read(|view| {
            view.query_all(
                "SELECT name, type FROM pragma_table_info('job_attempt') WHERE pk > 0",
                &[],
                |row| Ok((row.get_text(0)?, row.get_text(1)?)),
            )
        })
        .unwrap();
    assert_eq!(key_types, [("attempt_id".to_string(), "TEXT".to_string())]);
    let foreign: Vec<(String, String, String)> = db
        .read(|view| {
            view.query_all(
                "SELECT \"table\", \"from\", \"to\" FROM pragma_foreign_key_list('job_attempt')",
                &[],
                |row| Ok((row.get_text(0)?, row.get_text(1)?, row.get_text(2)?)),
            )
        })
        .unwrap();
    assert_eq!(
        foreign,
        [(
            "job_task".to_string(),
            "task_id".to_string(),
            "task_id".to_string()
        )]
    );
}

/// 一行任务（升级测试读回用）。
struct TaskRow {
    task_id: String,
    subject_id: String,
    state: String,
    attempts: i64,
    error_class: Option<String>,
    op_id: Option<String>,
    root_task_id: String,
    counters: (i64, i64, i64),
}

/// 从 `job`@1 升级：已有的任务原样保留，`root_task_id` 回填为自身，新列取缺省值，尝试记录表为空，结构检查通过。
#[test]
fn arc_005_upgrading_from_job_v1_backfills_root_task_id_and_keeps_every_row() {
    let env = Env::new();
    let v1 = job_v1();
    let old = env
        .open_with(
            "project.db",
            Env::project_kind(),
            Arc::new(SqlAuditor::new()),
            &[&v1],
        )
        .expect("按 job@1 建库");
    old.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        let hlc = tx.hlc_packed();
        for (task, subject, state, attempts, error) in [
            (
                "0190aaaa-0000-7000-8000-0000000000f1",
                "doc_a",
                "queued",
                0_i64,
                None,
            ),
            (
                "0190aaaa-0000-7000-8000-0000000000f2",
                "doc_b",
                "failed",
                2,
                Some("crashed"),
            ),
        ] {
            tx.execute(
                "INSERT INTO job_task (task_id, kind, subject_id, generation, state, priority, attempts, \
                 error_class, created_hlc, updated_hlc) VALUES (?1, 'parse', ?2, 0, ?3, 0, ?4, ?5, ?6, ?6)",
                &[
                    Param::from(task),
                    Param::from(subject),
                    Param::from(state),
                    Param::from(attempts),
                    Param::from(error),
                    Param::from(hlc),
                ],
            )?;
        }
        Ok::<_, TestError>(())
    })
    .expect("写入旧版本的任务");
    drop(old);

    let db = open_with_jobs(&env);
    let rows: Vec<TaskRow> = db
        .read(|view| {
            view.query_all(
                "SELECT task_id, subject_id, state, attempts, error_class, op_id, root_task_id, depth, \
                        tree_children, tree_child_bytes FROM job_task ORDER BY task_id",
                &[],
                |row| {
                    Ok(TaskRow {
                        task_id: row.get_text(0)?,
                        subject_id: row.get_text(1)?,
                        state: row.get_text(2)?,
                        attempts: row.get_i64(3)?,
                        error_class: row.get_opt_text(4)?,
                        op_id: row.get_opt_text(5)?,
                        root_task_id: row.get_text(6)?,
                        counters: (row.get_i64(7)?, row.get_i64(8)?, row.get_i64(9)?),
                    })
                },
            )
        })
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (
            rows[0].subject_id.as_str(),
            rows[0].state.as_str(),
            rows[0].attempts,
            rows[0].error_class.as_deref()
        ),
        ("doc_a", "queued", 0, None)
    );
    assert_eq!(
        (
            rows[1].subject_id.as_str(),
            rows[1].state.as_str(),
            rows[1].attempts,
            rows[1].error_class.as_deref()
        ),
        ("doc_b", "failed", 2, Some("crashed"))
    );
    for row in &rows {
        assert_eq!(
            row.root_task_id, row.task_id,
            "旧行的 root_task_id 回填为自身"
        );
        assert_eq!((&row.op_id, row.counters), (&None, (0, 0, 0)));
    }
    assert_eq!(count(&db, "job_attempt"), 0);
    assert!(migration_events(&db).contains(&("job".to_string(), 1, 2)));
    let modules = [crate::modules::audit::migrations(db.kind()), &JOB];
    let problems = db.read(|view| lint_schema(view, &modules)).unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    // 升级之后照常入队：新任务是自己的根
    assert_eq!(enqueue_in_one_tx(&db, &[("doc_c", 0)]), [true]);
    let roots: i64 = db
        .read(|view| {
            view.query_i64(
                "SELECT count(*) FROM job_task WHERE root_task_id = task_id AND depth = 0",
                &[],
            )
        })
        .unwrap();
    assert_eq!(roots, 3);
}

/// 断言一次写入因约束冲突失败。
fn assert_constraint(result: Result<usize, SqlError>, what: &str) {
    let error = result.expect_err(what);
    assert_eq!(error.kind(), SqlErrorKind::Constraint, "{what}：{error}");
}

/// 插入一行尝试记录的 SQL（只给标识列、起止时间与结果）。
const INSERT_ATTEMPT: &str = "INSERT INTO job_attempt \
     (attempt_id, task_id, op_id, ordinal, started_hlc, ended_hlc, result) \
     VALUES (?1, ?2, 'op-1', ?3, ?4, ?5, ?6)";

/// 表级约束：`op_id` 只在 `running` 时有值；每个任务都有根；尝试记录的结束时间与结果同有同无、序号唯一、任务必须存在。
#[test]
fn arc_009_job_tables_enforce_running_op_id_roots_and_attempt_integrity() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    assert_eq!(enqueue_in_one_tx(&db, &[("doc_a", 0)]), [true]);
    let task: String = db
        .read(|view| view.query_opt("SELECT task_id FROM job_task", &[], |row| row.get_text(0)))
        .unwrap()
        .expect("任务");
    db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        let hlc = tx.hlc_packed();
        assert_constraint(
            tx.execute(
                "INSERT INTO job_task (task_id, kind, subject_id, created_hlc, updated_hlc) \
                 VALUES ('t-no-root', 'parse', 'doc_z', ?1, ?1)",
                &[Param::from(hlc)],
            ),
            "没有根",
        );
        assert_constraint(
            tx.execute(
                "UPDATE job_task SET state = 'running' WHERE task_id = ?1",
                &[Param::from(task.as_str())],
            ),
            "running 而没有 op_id",
        );
        assert_constraint(
            tx.execute(
                "UPDATE job_task SET op_id = 'op-1' WHERE task_id = ?1",
                &[Param::from(task.as_str())],
            ),
            "不是 running 却有 op_id",
        );
        assert_eq!(
            tx.execute(
                "UPDATE job_task SET state = 'running', op_id = 'op-1' WHERE task_id = ?1",
                &[Param::from(task.as_str())],
            )?,
            1
        );
        let none_i64: Option<i64> = None;
        let none_text: Option<&str> = None;
        assert_eq!(
            tx.execute(
                INSERT_ATTEMPT,
                &[
                    Param::from("a-1"),
                    Param::from(task.as_str()),
                    Param::from(1_i64),
                    Param::from(hlc),
                    Param::from(none_i64),
                    Param::from(none_text),
                ],
            )?,
            1,
            "未结束的尝试"
        );
        for (attempt, task_id, ordinal, ended, result, what) in [
            (
                "a-2",
                task.as_str(),
                1_i64,
                None,
                None,
                "同一任务的序号重复",
            ),
            ("a-3", task.as_str(), 0, None, None, "序号从 1 起"),
            (
                "a-4",
                task.as_str(),
                2,
                Some(hlc),
                None,
                "有结束时间而没有结果",
            ),
            (
                "a-5",
                task.as_str(),
                2,
                None,
                Some("done"),
                "有结果而没有结束时间",
            ),
            ("a-6", "no-such-task", 1, None, None, "任务必须存在"),
        ] {
            assert_constraint(
                tx.execute(
                    INSERT_ATTEMPT,
                    &[
                        Param::from(attempt),
                        Param::from(task_id),
                        Param::from(ordinal),
                        Param::from(hlc),
                        Param::from(ended),
                        Param::from(result),
                    ],
                ),
                what,
            );
        }
        assert_constraint(
            tx.execute(
                "UPDATE job_attempt SET truncated = 2 WHERE attempt_id = 'a-1'",
                &[],
            ),
            "truncated 只能是 0 或 1",
        );
        assert_constraint(
            tx.execute(
                "UPDATE job_attempt SET exit_code = 0 WHERE attempt_id = 'a-1'",
                &[],
            ),
            "有退出码就要有结束方式",
        );
        assert_eq!(
            tx.execute(
                "UPDATE job_attempt SET ended_hlc = ?1, result = 'done', truncated = 1, \
                 exit_kind = 'exited', exit_code = 0 WHERE attempt_id = 'a-1'",
                &[Param::from(hlc)],
            )?,
            1,
            "结束一次尝试"
        );
        Ok::<_, TestError>(())
    })
    .expect("约束测试的事务");
    assert_eq!(count(&db, "job_attempt"), 1);
}

// ---------------------------------------------------------------------------------------------
// 任务状态机、尝试记录与启动恢复（切片 3 轨道 C；docs/specs/sandbox.md 第 12、13 节）
// ---------------------------------------------------------------------------------------------

const OP: &str = "0190aaaa-0000-7000-8000-0000000000a1";
const OTHER_OP: &str = "0190aaaa-0000-7000-8000-0000000000a2";

/// 在一个带审计的事务里执行任务表的读写。
fn job_tx<R>(db: &Db, body: impl FnOnce(&mut Tx<'_>) -> Result<R, SqlError>) -> R {
    db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        body(tx).map_err(TestError::from)
    })
    .expect("任务表的事务")
}

/// 文档 `subject` 的（generation 0 的）任务 ID。
fn task_of(db: &Db, subject: &str) -> String {
    db.read(|view| {
        view.query_text(
            "SELECT task_id FROM job_task WHERE subject_id = ?1 AND generation = 0",
            &[Param::from(subject)],
        )
    })
    .expect("任务")
}

/// 一行任务的状态列。
#[derive(Debug, PartialEq, Eq)]
struct StateRow {
    state: String,
    op_id: Option<String>,
    attempts: i64,
    error_class: Option<String>,
}

fn task_row(db: &Db, task_id: &str) -> StateRow {
    db.read(|view| {
        view.query_row(
            "SELECT state, op_id, attempts, error_class FROM job_task WHERE task_id = ?1",
            &[Param::from(task_id)],
            |row| {
                Ok(StateRow {
                    state: row.get_text(0)?,
                    op_id: row.get_opt_text(1)?,
                    attempts: row.get_i64(2)?,
                    error_class: row.get_opt_text(3)?,
                })
            },
        )
    })
    .expect("任务行")
}

fn row(state: &str, op_id: Option<&str>, attempts: i64, error_class: Option<&str>) -> StateRow {
    StateRow {
        state: state.into(),
        op_id: op_id.map(str::to_string),
        attempts,
        error_class: error_class.map(str::to_string),
    }
}

/// 一行尝试记录：（序号，结果，原因，是否已结束）。
type AttemptRow = (i64, Option<String>, Option<String>, bool);

fn attempts_of(db: &Db, task_id: &str) -> Vec<AttemptRow> {
    db.read(|view| {
        view.query_all(
            "SELECT ordinal, result, reason, ended_hlc IS NOT NULL FROM job_attempt \
             WHERE task_id = ?1 ORDER BY ordinal",
            &[Param::from(task_id)],
            |row| {
                Ok((
                    row.get_i64(0)?,
                    row.get_opt_text(1)?,
                    row.get_opt_text(2)?,
                    row.get_i64(3)? == 1,
                ))
            },
        )
    })
    .expect("尝试记录")
}

fn attempt(ordinal: i64, result: &str, reason: Option<&str>) -> AttemptRow {
    (
        ordinal,
        Some(result.into()),
        reason.map(str::to_string),
        true,
    )
}

/// 一个 worker 跑完的结果：带等级、种类、退出方式与测量值。
fn measured(result: AttemptResult, reason: Option<Reason>) -> AttemptOutcome {
    AttemptOutcome {
        level: Some(LevelAssessment {
            level: SandboxLevel::L2,
            missing: vec![Missing::Cgroup, Missing::Aslr, Missing::Cgroup],
        }),
        worker_kind: Some(WorkerKind::Test(
            TestKind::new("test_echo").expect("测试种类"),
        )),
        worker_version: Some("0.1.0".into()),
        parser: Some(ParserInfo {
            id: "echo".into(),
            version: "1.0.0".into(),
        }),
        duration_ms: Some(12),
        peak_memory: Some(4096),
        bytes_read: 100,
        read_charged: 65536,
        output_bytes: 300,
        truncated: true,
        omitted_blocks: 2,
        warnings: Some(DoneWarnings {
            truncated: 1,
            nul_removed: 2,
            external_refs: 3,
            hidden_content: 4,
        }),
        stderr_bytes: 7,
        exit: Some(AttemptExit {
            kind: ExitKind::Exited,
            code: Some(0),
        }),
        ..AttemptOutcome::bare(result, reason)
    }
}

/// 入队 `subjects`（各自一个事务，`created_hlc` 递增），返回各自的任务 ID。
fn enqueue_each(db: &Db, subjects: &[&str]) -> Vec<String> {
    subjects
        .iter()
        .map(|subject| {
            assert_eq!(enqueue_in_one_tx(db, &[(subject, 0)]), [true]);
            task_of(db, subject)
        })
        .collect()
}

fn one_task(db: &Db, subject: &str) -> String {
    enqueue_each(db, &[subject]).remove(0)
}

fn claim_one(db: &Db, task_id: &str, op_id: &str) -> Option<Claimed> {
    job_tx(db, |tx| jobs::claim(tx, task_id, op_id))
}

fn finish_one(db: &Db, claimed: &Claimed, outcome: &AttemptOutcome) -> Finished {
    job_tx(db, |tx| jobs::finish(tx, claimed, outcome))
}

#[test]
fn sbx_005_claiming_moves_queued_to_running_and_opens_one_attempt() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    let task = one_task(&db, "doc_a");
    let claimed = claim_one(&db, &task, OP).expect("认领");
    assert_eq!(claimed.task_id, task);
    assert_eq!(claimed.op_id, OP);
    assert!(is_uuid_v7(&claimed.attempt_id));
    assert_eq!(
        (
            claimed.ordinal,
            claimed.attempts,
            claimed.depth,
            claimed.generation
        ),
        (1, 0, 0, 0)
    );
    assert_eq!(claimed.kind, JobKind::Parse);
    assert_eq!(claimed.subject_id, "doc_a");
    assert_eq!(claimed.root_task_id, task);
    assert!(claimed.started_hlc > 0);
    assert_eq!(task_row(&db, &task), row("running", Some(OP), 0, None));
    assert_eq!(attempts_of(&db, &task), [(1, None, None, false)]);
    // 已在 running 的任务不能再被认领（另一个运行、同一个运行都不行）。
    assert_eq!(claim_one(&db, &task, OTHER_OP), None);
    assert_eq!(claim_one(&db, &task, OP), None);
    assert_eq!(count(&db, "job_attempt"), 1);
}

/// 迁移表（规范第 12.3 节）的每条合法边：从 running 出发的各种结果。
#[test]
fn sbx_005_every_legal_transition_from_running_is_applied() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    let cases = [
        (
            "done",
            AttemptResult::Done,
            None,
            row("done", None, 1, None),
            ("done", None),
        ),
        (
            "unsupported",
            AttemptResult::Unsupported,
            None,
            row("unsupported", None, 1, None),
            ("unsupported", None),
        ),
        (
            "blocked",
            AttemptResult::Blocked,
            None,
            row("blocked", None, 1, None),
            ("blocked", None),
        ),
        (
            "retry",
            AttemptResult::Failed,
            Some(Reason::Crashed),
            row("queued", None, 1, Some("crashed")),
            ("failed", Some("crashed")),
        ),
        (
            "fail",
            AttemptResult::Failed,
            Some(Reason::Timeout),
            row("failed", None, 1, Some("timeout")),
            ("failed", Some("timeout")),
        ),
        (
            "interrupt",
            AttemptResult::Interrupted,
            Some(Reason::Interrupted),
            row("queued", None, 0, None),
            ("interrupted", Some("interrupted")),
        ),
        (
            "no_reason",
            AttemptResult::Failed,
            None,
            row("queued", None, 1, Some("internal")),
            ("failed", Some("internal")),
        ),
    ];
    for (subject, result, reason, expected, (attempt_result, attempt_reason)) in cases {
        let task = one_task(&db, subject);
        let claimed = claim_one(&db, &task, OP).expect("认领");
        let finished = finish_one(&db, &claimed, &measured(result, reason));
        assert!(
            matches!(&finished, Finished::Committed { state, .. } if state.as_str() == expected.state),
            "{subject}：{finished:?}"
        );
        assert_eq!(task_row(&db, &task), expected, "{subject}");
        assert_eq!(
            attempts_of(&db, &task),
            [attempt(1, attempt_result, attempt_reason)],
            "{subject}"
        );
    }
    // 运行级原因：不算尝试，未结束的尝试记录删去，任务回 queued。
    for reason in [
        Reason::SandboxUnavailable,
        Reason::LocationUnprotected,
        Reason::WorkerUnavailable,
    ] {
        let task = one_task(&db, jobs::reason_class(reason));
        let claimed = claim_one(&db, &task, OP).expect("认领");
        let finished = finish_one(
            &db,
            &claimed,
            &AttemptOutcome::bare(AttemptResult::Failed, Some(reason)),
        );
        assert_eq!(finished, Finished::Released);
        assert_eq!(task_row(&db, &task), row("queued", None, 0, None));
        assert!(attempts_of(&db, &task).is_empty());
        // 再认领时序号仍从 1 起。
        assert_eq!(claim_one(&db, &task, OP).expect("再认领").ordinal, 1);
    }
}

/// 改派（第 7.5 节）：不改状态、不算尝试；本次尝试记 redirected，同一事务开下一次尝试。
#[test]
fn sbx_005_a_redirect_keeps_the_task_running_and_opens_the_next_attempt() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    let task = one_task(&db, "doc_r");
    let claimed = claim_one(&db, &task, OP).expect("认领");
    let Finished::Redirected { next } =
        finish_one(&db, &claimed, &measured(AttemptResult::Redirected, None))
    else {
        panic!("应为改派");
    };
    assert_eq!(next.ordinal, 2);
    assert_ne!(next.attempt_id, claimed.attempt_id);
    assert_eq!(next.op_id, OP);
    assert_eq!(task_row(&db, &task), row("running", Some(OP), 0, None));
    assert_eq!(
        attempts_of(&db, &task),
        [attempt(1, "redirected", None), (2, None, None, false)]
    );
    // 旧的尝试已经结束：拿它提交是丢失的结果。
    assert_eq!(
        finish_one(&db, &claimed, &measured(AttemptResult::Done, None)),
        Finished::Lost
    );
    assert!(matches!(
        finish_one(&db, &next, &measured(AttemptResult::Done, None)),
        Finished::Committed {
            state: TaskState::Done,
            ..
        }
    ));
    assert_eq!(task_row(&db, &task), row("done", None, 1, None));
}

/// 非法的迁移被拒：终态与 queued 的任务不能提交、终态不能认领、别的运行的任务不能提交；改动行数不为 1 时什么也不改。
#[test]
fn sbx_005_illegal_transitions_are_rejected_and_lost_results_change_nothing() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    let tasks = enqueue_each(&db, &["t_done", "t_failed", "t_unsupported", "t_blocked"]);
    let outcomes = [
        measured(AttemptResult::Done, None),
        measured(AttemptResult::Failed, Some(Reason::ParseError)),
        measured(AttemptResult::Unsupported, None),
        measured(AttemptResult::Blocked, None),
    ];
    for (task, outcome) in tasks.iter().zip(&outcomes) {
        let claimed = claim_one(&db, task, OP).expect("认领");
        assert!(matches!(
            finish_one(&db, &claimed, outcome),
            Finished::Committed { .. }
        ));
        let before = (task_row(&db, task), attempts_of(&db, task));
        // 终态没有出边：不能再认领，同一次尝试不能再提交。
        assert_eq!(claim_one(&db, task, OTHER_OP), None, "{task}");
        for again in &outcomes {
            assert_eq!(finish_one(&db, &claimed, again), Finished::Lost);
        }
        assert_eq!((task_row(&db, task), attempts_of(&db, task)), before);
    }

    // 别的运行的任务：op_id 不符，丢失。
    let mine = one_task(&db, "t_other");
    let claimed = claim_one(&db, &mine, OP).expect("认领");
    let forged = Claimed {
        op_id: OTHER_OP.into(),
        ..claimed.clone()
    };
    assert_eq!(
        finish_one(&db, &forged, &measured(AttemptResult::Done, None)),
        Finished::Lost
    );
    assert_eq!(task_row(&db, &mine), row("running", Some(OP), 0, None));
    // 回到 queued 之后旧的认领也丢失。
    assert!(matches!(
        finish_one(&db, &claimed, &measured(AttemptResult::Interrupted, None)),
        Finished::Committed {
            state: TaskState::Queued,
            ..
        }
    ));
    assert_eq!(
        finish_one(&db, &claimed, &measured(AttemptResult::Done, None)),
        Finished::Lost
    );
    assert_eq!(task_row(&db, &mine), row("queued", None, 0, None));

    // 本程序不认识的种类（更新的程序写入的）不被认领。
    job_tx(&db, |tx| {
        let hlc = tx.hlc_packed();
        tx.execute(
            "INSERT INTO job_task (task_id, kind, subject_id, created_hlc, updated_hlc, root_task_id) \
             VALUES ('t-ocr', 'ocr', 'doc_ocr', ?1, ?1, 't-ocr')",
            &[Param::from(hlc)],
        )
    });
    assert_eq!(claim_one(&db, "t-ocr", OP), None);
    assert_eq!(task_row(&db, "t-ocr").state, "queued");
}

/// 可重试的原因至多重试 1 次（共 2 次尝试）后转为 failed；不可重试的原因不重试（规范第 12.5 节）。
#[test]
fn sbx_005_retryable_reasons_retry_once_and_others_fail_at_once() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    for reason in [
        Reason::Crashed,
        Reason::Internal,
        Reason::Locked,
        Reason::InsufficientSpace,
    ] {
        let class = jobs::reason_class(reason);
        let task = one_task(&db, class);
        let first = claim_one(&db, &task, OP).expect("认领");
        finish_one(&db, &first, &measured(AttemptResult::Failed, Some(reason)));
        assert_eq!(task_row(&db, &task), row("queued", None, 1, Some(class)));
        let second = claim_one(&db, &task, OP).expect("重试");
        assert_eq!((second.ordinal, second.attempts), (2, 1));
        finish_one(&db, &second, &measured(AttemptResult::Failed, Some(reason)));
        assert_eq!(task_row(&db, &task), row("failed", None, 2, Some(class)));
        assert_eq!(claim_one(&db, &task, OP), None, "failed 不自动重试");
    }
    for reason in [
        Reason::Timeout,
        Reason::MemoryLimit,
        Reason::OutputLimit,
        Reason::ProtocolViolation,
        Reason::SchemaInvalid,
        Reason::ArchiveLimit,
        Reason::SandboxViolation,
        Reason::ParseError,
        Reason::Integrity,
    ] {
        let class = jobs::reason_class(reason);
        let task = one_task(&db, class);
        let claimed = claim_one(&db, &task, OP).expect("认领");
        finish_one(
            &db,
            &claimed,
            &measured(AttemptResult::Failed, Some(reason)),
        );
        assert_eq!(
            task_row(&db, &task),
            row("failed", None, 1, Some(class)),
            "{class}"
        );
    }
    // 中断不计入尝试：中断之后的那次失败仍可重试。
    let task = one_task(&db, "interrupted_then_crash");
    let first = claim_one(&db, &task, OP).expect("认领");
    finish_one(
        &db,
        &first,
        &AttemptOutcome::bare(AttemptResult::Interrupted, Some(Reason::Interrupted)),
    );
    let second = claim_one(&db, &task, OP).expect("再认领");
    finish_one(
        &db,
        &second,
        &measured(AttemptResult::Failed, Some(Reason::Crashed)),
    );
    assert_eq!(
        task_row(&db, &task),
        row("queued", None, 1, Some("crashed"))
    );
    // 成功清空 error_class。
    let third = claim_one(&db, &task, OP).expect("重试");
    finish_one(&db, &third, &measured(AttemptResult::Done, None));
    assert_eq!(task_row(&db, &task), row("done", None, 2, None));
}

/// 尝试记录（处理记录）带实际等级、缺失项、种类、退出方式与各项测量（SBX-004、LOG-005；规范第 13 节）。
#[test]
fn sbx_004_attempt_rows_record_level_worker_exit_and_measurements() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    let done_task = one_task(&db, "m_done");
    let failed_task = one_task(&db, "m_fail");
    for (task, result, reason) in [
        (&done_task, AttemptResult::Done, None),
        (&failed_task, AttemptResult::Failed, Some(Reason::Timeout)),
    ] {
        let claimed = claim_one(&db, task, OP).expect("认领");
        let mut outcome = measured(result, reason);
        outcome.exit = Some(AttemptExit {
            kind: ExitKind::Killed,
            code: Some(-1_073_741_819),
        });
        finish_one(&db, &claimed, &outcome);
    }
    for task in [&done_task, &failed_task] {
        let (texts, numbers) = db
            .read(|view| {
                view.query_row(
                    "SELECT sandbox_level, missing, worker_kind, worker_version, parser_id, \
                            parser_version, warnings, exit_kind, op_id, \
                            duration_ms, peak_memory, bytes_read, read_charged, output_bytes, \
                            truncated, omitted_blocks, stderr_bytes, exit_code, \
                            ended_hlc >= started_hlc \
                     FROM job_attempt WHERE task_id = ?1",
                    &[Param::from(task.as_str())],
                    |row| {
                        let mut texts = Vec::new();
                        for index in 0..9 {
                            texts.push(row.get_opt_text(index)?);
                        }
                        let mut numbers = Vec::new();
                        for index in 9..19 {
                            numbers.push(row.get_i64(index)?);
                        }
                        Ok((texts, numbers))
                    },
                )
            })
            .unwrap();
        let done = task == &done_task;
        let expected: Vec<Option<String>> = [
            Some("L2"),
            Some(r#"["aslr","cgroup"]"#),
            Some("test_echo"),
            Some("0.1.0"),
            // 解析器只在成功时记。
            done.then_some("echo"),
            done.then_some("1.0.0"),
            Some(r#"{"truncated":1,"nul_removed":2,"external_refs":3,"hidden_content":4}"#),
            Some("killed"),
            Some(OP),
        ]
        .into_iter()
        .map(|text| text.map(str::to_string))
        .collect();
        assert_eq!(texts, expected);
        assert_eq!(
            numbers,
            [12, 4096, 100, 65536, 300, 1, 2, 7, -1_073_741_819, 1]
        );
    }
}

/// 取任务顺序（规范第 12.6 节）：created_hlc 升序；跳过本次运行待重试的任务，跨页也成立。
#[test]
fn sbx_005_claim_next_follows_the_queue_order_and_skips_pending_retries() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    let subjects: Vec<String> = (0..70).map(|i| format!("q_{i:03}")).collect();
    let refs: Vec<&str> = subjects.iter().map(String::as_str).collect();
    let tasks = enqueue_each(&db, &refs);
    let skip: BTreeSet<String> = tasks[..66].iter().cloned().collect();
    let claimed = job_tx(&db, |tx| jobs::claim_next(tx, OP, &skip)).expect("认领");
    assert_eq!(claimed.task_id, tasks[66], "跳过的跨过一页（64 行）");
    let claimed = job_tx(&db, |tx| jobs::claim_next(tx, OP, &BTreeSet::new())).expect("认领");
    assert_eq!(claimed.task_id, tasks[0]);
    let all: BTreeSet<String> = tasks.iter().cloned().collect();
    assert_eq!(job_tx(&db, |tx| jobs::claim_next(tx, OP, &all)), None);
}

/// 两个消费者（两组连接）并发认领同一批任务：每个任务只有一个成功（条件更新）。
#[test]
fn sbx_005_two_consumers_never_claim_the_same_task() {
    let env = Env::new();
    let first = open_with_jobs(&env);
    let second = open_with_jobs(&env);
    let subjects: Vec<String> = (0..20).map(|i| format!("c_{i:02}")).collect();
    let refs: Vec<&str> = subjects.iter().map(String::as_str).collect();
    enqueue_each(&first, &refs);
    let claimed: Vec<Vec<String>> = std::thread::scope(|scope| {
        let handles: Vec<_> = [(&first, OP), (&second, OTHER_OP)]
            .into_iter()
            .map(|(db, op)| {
                scope.spawn(move || {
                    let mut mine = Vec::new();
                    while let Some(claimed) =
                        job_tx(db, |tx| jobs::claim_next(tx, op, &BTreeSet::new()))
                    {
                        mine.push(claimed.task_id);
                    }
                    mine
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect()
    });
    let total: usize = claimed.iter().map(Vec::len).sum();
    let unique: BTreeSet<&String> = claimed.iter().flatten().collect();
    assert_eq!(total, 20);
    assert_eq!(unique.len(), 20, "没有任务被认领两次");
    // 同一个任务直接对撞：只有一个成功。
    let task = one_task(&first, "c_race");
    let results: Vec<bool> = std::thread::scope(|scope| {
        let handles: Vec<_> = [(&first, OP), (&second, OTHER_OP)]
            .into_iter()
            .map(|(db, op)| {
                let task = task.clone();
                scope.spawn(move || claim_one(db, &task, op).is_some())
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect()
    });
    assert_eq!(results.iter().filter(|won| **won).count(), 1);
    assert_eq!(count(&first, "job_attempt"), 21);
}

/// 子文件：子任务指向根、层数加 1；成功提交时整棵树的累计加到根任务行上，超出预算以 archive_limit 失败（规范第 10 节）。
#[test]
fn sbx_005_children_charge_the_tree_budget_and_overflow_fails_with_archive_limit() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    let root = one_task(&db, "archive");
    let claimed = claim_one(&db, &root, OP).expect("认领");
    let mut outcome = measured(AttemptResult::Done, None);
    outcome.children = 3;
    outcome.child_bytes = 300;
    finish_one(&db, &claimed, &outcome);
    let tree = |db: &Db| -> (i64, i64) {
        db.read(|view| {
            view.query_row(
                "SELECT tree_children, tree_child_bytes FROM job_task WHERE task_id = ?1",
                &[Param::from(root.as_str())],
                |row| Ok((row.get_i64(0)?, row.get_i64(1)?)),
            )
        })
        .unwrap()
    };
    assert_eq!(tree(&db), (3, 300));

    // 子任务：入队幂等，指向根，层数 1。
    let created = job_tx(&db, |tx| {
        Ok(vec![
            jobs::enqueue_child(tx, &claimed, "child_a", 0)?,
            jobs::enqueue_child(tx, &claimed, "child_a", 0)?,
            jobs::enqueue_child(tx, &claimed, "child_b", 0)?,
        ])
    });
    assert_eq!(created, [true, false, true]);
    let child_a = task_of(&db, "child_a");
    let child = claim_one(&db, &child_a, OP).expect("认领子任务");
    assert_eq!(
        (child.root_task_id.as_str(), child.depth),
        (root.as_str(), 1)
    );
    assert_eq!((child.tree_children, child.tree_child_bytes), (3, 300));

    // 超出整棵树的子文件数：结果改记 archive_limit 失败（不可重试），根任务行不变。
    let budget = TreeBudget {
        max_children: 4,
        max_child_bytes: 10_000,
    };
    let mut over = measured(AttemptResult::Done, None);
    over.children = 2;
    over.child_bytes = 20;
    assert_eq!(
        job_tx(&db, |tx| jobs::finish_with_budget(
            tx, &child, &over, budget
        )),
        Finished::Committed {
            state: TaskState::Failed,
            result: AttemptResult::Failed,
            reason: Some(Reason::ArchiveLimit),
        }
    );
    assert_eq!(tree(&db), (3, 300));
    assert_eq!(
        task_row(&db, &child_a),
        row("failed", None, 1, Some("archive_limit"))
    );
    assert_eq!(
        attempts_of(&db, &child_a),
        [attempt(1, "failed", Some("archive_limit"))]
    );

    // 字节超限同样失败。
    let child_b = task_of(&db, "child_b");
    let child = claim_one(&db, &child_b, OP).expect("认领子任务");
    let tight = TreeBudget::for_root_len(1);
    let mut bytes_over = measured(AttemptResult::Done, None);
    bytes_over.children = 1;
    bytes_over.child_bytes = tight.max_child_bytes;
    assert!(matches!(
        job_tx(&db, |tx| jobs::finish_with_budget(
            tx,
            &child,
            &bytes_over,
            tight
        )),
        Finished::Committed {
            reason: Some(Reason::ArchiveLimit),
            ..
        }
    ));
    // 孙任务层数 2；在预算内的结果加到根上。
    assert!(job_tx(&db, |tx| jobs::enqueue_child(
        tx, &child, "child_c", 0
    )));
    let grandchild = claim_one(&db, &task_of(&db, "child_c"), OP).expect("认领孙任务");
    assert_eq!(grandchild.depth, 2);
    assert_eq!(grandchild.root_task_id, root);
    let mut fits = measured(AttemptResult::Done, None);
    fits.children = 1;
    fits.child_bytes = 50;
    assert!(matches!(
        job_tx(&db, |tx| jobs::finish_with_budget(
            tx,
            &grandchild,
            &fits,
            budget
        )),
        Finished::Committed {
            state: TaskState::Done,
            ..
        }
    ));
    assert_eq!(tree(&db), (4, 350));
}

/// 登记一个 `parse` 长操作，在它名下认领 `tasks`，按 `outcomes` 结束其中的前几个（其余留在 running）。
fn parse_op_with<'db>(db: &'db Db, tasks: &[String], outcomes: &[AttemptOutcome]) -> OpHandle<'db> {
    let op = db
        .begin_op(
            OpSpec::new(AuditAction::Parse, Via::Cli)
                .target(PROJECT)
                .exclusive(),
        )
        .expect("登记 parse");
    let op_id = op.id().to_string();
    op.write(|tx| {
        for (index, task) in tasks.iter().enumerate() {
            let claimed = jobs::claim(tx, task, &op_id)?.expect("认领");
            if let Some(outcome) = outcomes.get(index) {
                jobs::finish(tx, &claimed, outcome)?;
            }
        }
        Ok::<_, TestError>(())
    })
    .expect("认领事务");
    op
}

/// 强杀后重开项目：崩溃的 parse 操作名下的 running 任务回到 queued、尝试记 interrupted，补记的失败事件带计数（NFR-005、ING-012）；
/// 别的操作名下的任务不动（不做“凡 running 一律回退”）。
#[test]
fn nfr_005_a_crashed_parse_op_requeues_its_tasks_and_records_counts() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    let tasks = enqueue_each(&db, &["k_done", "k_retry", "k_running", "k_other"]);
    // 别的（没有登记的）操作名下的 running 任务。
    let foreign = claim_one(&db, &tasks[3], OTHER_OP).expect("认领");
    let op = parse_op_with(
        &db,
        &tasks[..3],
        &[
            measured(AttemptResult::Done, None),
            measured(AttemptResult::Failed, Some(Reason::Crashed)),
        ],
    );
    let op_id = op.id().to_string();
    op.simulate_crash();
    drop(db);

    let db = open_with_jobs(&env);
    assert_eq!(task_row(&db, &tasks[0]), row("done", None, 1, None));
    assert_eq!(
        task_row(&db, &tasks[1]),
        row("queued", None, 1, Some("crashed"))
    );
    assert_eq!(task_row(&db, &tasks[2]), row("queued", None, 0, None));
    assert_eq!(
        attempts_of(&db, &tasks[2]),
        [attempt(1, "interrupted", Some("interrupted"))]
    );
    assert_eq!(
        task_row(&db, &tasks[3]),
        row("running", Some(OTHER_OP), 0, None)
    );
    assert_eq!(attempts_of(&db, &foreign.task_id), [(1, None, None, false)]);

    let parse = events_of(&db, "parse");
    assert_eq!(parse.len(), 2, "begin 与补记的 failure：{parse:?}");
    assert_eq!(parse[1].outcome, "failure");
    assert_eq!(parse[1].target.as_deref(), Some(PROJECT));
    let detail = parse[1].detail.as_ref().expect("detail");
    assert_eq!(detail["phase"], "failed");
    assert_eq!(detail["error_class"], "interrupted");
    assert_eq!(detail["op_id"], op_id.as_str());
    for (key, value) in [
        ("taken", 3),
        ("done", 1),
        ("failed", 0),
        ("retried", 1),
        ("reason_crashed", 1),
        ("reason_interrupted", 1),
        ("truncated", 2),
        ("warn_hidden_content", 8),
    ] {
        assert_eq!(detail[key], value, "{key}：{detail}");
    }
    assert_eq!(detail["sandbox_level"], "l2");
    assert_eq!(detail["missing_cgroup"], true);
    assert_eq!(detail["missing_w"], false);
    // 再打开一次不会再记。
    drop(db);
    let db = open_with_jobs(&env);
    assert_eq!(events_of(&db, "parse").len(), 2);
}

/// 存活的消费运行（锁仍被持有）不被另一个会话的启动恢复判为崩溃：它的任务状态不变（规范第 12.7 节）。
/// 操作收尾时，它名下仍在 running 的任务回到队列（运行中途因数据库忙等原因中止，第 12.7 节末条）。
#[test]
fn nfr_005_another_session_does_not_touch_the_tasks_of_a_live_parse_op() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    let tasks = enqueue_each(&db, &["live_a"]);
    let op = parse_op_with(&db, &tasks, &[]);
    let other = open_with_jobs(&env);
    assert_eq!(
        task_row(&other, &tasks[0]),
        row("running", Some(op.id()), 0, None)
    );
    assert_eq!(events_of(&other, "parse").len(), 1, "只有 begin");
    drop(other);
    op.abort("db_busy").expect("收尾");
    assert_eq!(task_row(&db, &tasks[0]), row("queued", None, 0, None));
    assert_eq!(
        attempts_of(&db, &tasks[0]),
        [attempt(1, "interrupted", Some("interrupted"))]
    );
    let parse = events_of(&db, "parse");
    assert_eq!(parse.len(), 2);
    assert_eq!(parse[1].detail.as_ref().unwrap()["error_class"], "db_busy");
}

// ---------------------------------------------------------------------------------------------
// 切片 5 冻结的任务接口：held（暂缓）与 blocked（等口令）的查询（ADR-0036 D62 第 3 点、D63 第 4 点）
// ---------------------------------------------------------------------------------------------

/// `held` 不是终态但消费时跳过：`hold_tree` 只动一棵树里还排着的任务，`resume_held` 按树或全部放回（只放回最新一代
/// 仍是 `held` 的任务），`claim_next` 不会认领 `held`；`root_task_of`、`held_count`、`blocked_count`、`blocked_subjects`
/// 与耗时估算用的 `recent_successful_attempts` 按签名工作。
#[test]
fn ing_009_held_and_blocked_tasks_are_counted_resumed_and_skipped_by_the_queue() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    let root = one_task(&db, "archive");
    let claimed = claim_one(&db, &root, OP).expect("认领");
    let mut expanded = measured(AttemptResult::Done, None);
    expanded.children = 2;
    expanded.child_bytes = 20;
    finish_one(&db, &claimed, &expanded);
    job_tx(&db, |tx| {
        jobs::enqueue_child(tx, &claimed, "child_a", 0)?;
        jobs::enqueue_child(tx, &claimed, "child_b", 0)?;
        Ok(())
    });
    let child_a = task_of(&db, "child_a");
    let child_b = task_of(&db, "child_b");

    // 另一棵树的根在等口令；还有一个任务正在跑。
    let other = one_task(&db, "other");
    let other_claimed = claim_one(&db, &other, OP).expect("认领");
    finish_one(&db, &other_claimed, &measured(AttemptResult::Blocked, None));
    let running = one_task(&db, "running");
    assert!(claim_one(&db, &running, OP).is_some());

    // 暂缓这一棵树：只动还排着的两个子任务（根已 done、别的树与运行中的不动）。
    assert_eq!(
        job_tx(&db, |tx| jobs::hold_tree(tx, &root).map(|docs| docs.len())),
        2
    );
    assert_eq!(task_row(&db, &child_a).state, "held");
    assert_eq!(task_row(&db, &child_b).state, "held");
    assert_eq!(task_row(&db, &root).state, "done");
    assert_eq!(task_row(&db, &other).state, "blocked");
    // 队列里没有可认领的任务：`held` 被跳过。
    assert_eq!(
        job_tx(&db, |tx| jobs::claim_next(tx, OTHER_OP, &BTreeSet::new())),
        None
    );

    // 计数与树根查询。
    assert_eq!(
        db.read(|view| jobs::held_count(view, None)).expect("查询"),
        2
    );
    assert_eq!(
        db.read(|view| jobs::held_count(view, Some(&root)))
            .expect("查询"),
        2
    );
    assert_eq!(
        db.read(|view| jobs::held_count(view, Some(&other)))
            .expect("查询"),
        0
    );
    for subject in ["child_a", "archive"] {
        assert_eq!(
            db.read(|view| jobs::root_task_of(view, subject))
                .expect("查询"),
            Some(root.clone()),
            "{subject}"
        );
    }
    assert!(
        db.read(|view| jobs::root_task_of(view, "missing"))
            .expect("查询")
            .is_none()
    );
    assert_eq!(
        db.read(|view| jobs::blocked_count(view, None))
            .expect("查询"),
        1
    );
    assert_eq!(
        db.read(|view| jobs::blocked_count(view, Some("other")))
            .expect("查询"),
        1
    );
    assert_eq!(
        db.read(|view| jobs::blocked_count(view, Some("archive")))
            .expect("查询"),
        0
    );
    assert_eq!(
        db.read(|view| jobs::blocked_subjects(view, None, 10))
            .expect("查询"),
        vec![("other".to_string(), 0)]
    );
    assert!(
        db.read(|view| jobs::blocked_subjects(view, Some("archive"), 10))
            .expect("查询")
            .is_empty()
    );

    // 放回：按树放回两棵子树里的一棵；全部放回时两个都回到队列，代次与尝试次数不变。
    assert_eq!(
        job_tx(&db, |tx| jobs::resume_held(tx, Some(&other))
            .map(|docs| docs.len())),
        0,
        "别的树没有 held"
    );
    assert_eq!(
        job_tx(&db, |tx| jobs::resume_held(tx, Some(&root))
            .map(|docs| docs.len())),
        2
    );
    assert_eq!(task_row(&db, &child_a), row("queued", None, 0, None));
    assert_eq!(
        db.read(|view| jobs::held_count(view, None)).expect("查询"),
        0
    );
    assert_eq!(
        job_tx(&db, |tx| jobs::hold_tree(tx, &root).map(|docs| docs.len())),
        2
    );
    assert_eq!(
        job_tx(&db, |tx| jobs::resume_held(tx, None).map(|docs| docs.len())),
        2
    );
    assert_eq!(task_row(&db, &child_b), row("queued", None, 0, None));

    // 暂缓期间被重新解析的文档：旧一代的 `held` 行不再放回（它的最新一代已是别的任务）。
    assert_eq!(
        job_tx(&db, |tx| jobs::hold_tree(tx, &root).map(|docs| docs.len())),
        2
    );
    assert!(job_tx(&db, |tx| jobs::requeue(tx, "child_a", 1)));
    assert_eq!(
        job_tx(&db, |tx| jobs::resume_held(tx, None).map(|docs| docs.len())),
        1,
        "只放回 child_b 的那一代"
    );
    assert_eq!(task_row(&db, &child_a).state, "held", "旧一代不放回");
    assert_eq!(task_row(&db, &child_b).state, "queued");
    // 最新一代照常可认领。
    let newer = db
        .read(|view| {
            view.query_text(
                "SELECT task_id FROM job_task WHERE subject_id = 'child_a' AND generation = 1",
                &[],
            )
        })
        .expect("新一代的任务");
    let newer_claimed = claim_one(&db, &newer, OP).expect("认领新一代");
    finish_one(&db, &newer_claimed, &measured(AttemptResult::Done, None));

    // 耗时估算的样本：成功尝试的（文档 ID，取数字节，尝试耗时，槽位时间），按结束时间从新到旧。槽位时间由消费循环在提交时
    // 另写（`record_slot`），这里没有写，为空。
    let sample = |subject: &str| jobs::AttemptSample {
        subject_id: subject.to_string(),
        bytes_read: 100,
        duration_ms: Some(12),
        slot_ms: None,
    };
    assert_eq!(
        db.read(|view| jobs::recent_successful_attempts(view, "test_echo", 10))
            .expect("查询"),
        vec![sample("child_a"), sample("archive")]
    );
    assert!(
        db.read(|view| jobs::recent_successful_attempts(view, "text", 10))
            .expect("查询")
            .is_empty()
    );
}

/// 槽位时间（`job` 第 3 步，切片 5 修复）：`record_slot` 只写已结束的尝试（未结束的不动），`recent_successful_attempts`
/// 把它与尝试耗时一并读回；只有槽位时间、没有尝试耗时的成功尝试也算样本。
#[test]
fn ing_009_record_slot_writes_ended_attempts_and_samples_carry_it() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    let done = one_task(&db, "doc_done");
    let claimed = claim_one(&db, &done, OP).expect("认领");
    // 还没结束：不写。
    assert_eq!(
        job_tx(&db, |tx| jobs::record_slot(tx, &claimed.attempt_id, 7)),
        0
    );
    finish_one(&db, &claimed, &measured(AttemptResult::Done, None));
    assert_eq!(
        job_tx(&db, |tx| jobs::record_slot(tx, &claimed.attempt_id, 345)),
        1
    );
    // 尝试耗时测不到、只有槽位时间的成功尝试。
    let bare = one_task(&db, "doc_bare");
    let bare_claimed = claim_one(&db, &bare, OP).expect("认领");
    let mut no_duration = measured(AttemptResult::Done, None);
    no_duration.duration_ms = None;
    finish_one(&db, &bare_claimed, &no_duration);
    job_tx(&db, |tx| {
        jobs::record_slot(tx, &bare_claimed.attempt_id, 99)
    });
    // 两者都没有的成功尝试不作样本。
    let none = one_task(&db, "doc_none");
    let none_claimed = claim_one(&db, &none, OP).expect("认领");
    finish_one(&db, &none_claimed, &no_duration);

    let samples = db
        .read(|view| jobs::recent_successful_attempts(view, "test_echo", 10))
        .expect("查询");
    let mut by_subject: Vec<(String, Option<u64>, Option<u64>)> = samples
        .into_iter()
        .map(|sample| (sample.subject_id, sample.duration_ms, sample.slot_ms))
        .collect();
    by_subject.sort();
    assert_eq!(
        by_subject,
        [
            ("doc_bare".to_string(), None, Some(99)),
            ("doc_done".to_string(), Some(12), Some(345)),
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// 任务种类与抽取任务的入队（切片 8，ADR-0039 D93 第 1、2、8 点）
// ---------------------------------------------------------------------------------------------

/// 全部任务：（种类，主体，代次），按这三个键排序。
fn all_tasks(db: &Db) -> Vec<(String, String, i64)> {
    db.read(|view| {
        view.query_all(
            "SELECT kind, subject_id, generation FROM job_task ORDER BY kind, subject_id, generation",
            &[],
            |row| Ok((row.get_text(0)?, row.get_text(1)?, row.get_i64(2)?)),
        )
    })
    .expect("任务")
}

fn task(kind: &str, subject: &str, generation: i64) -> (String, String, i64) {
    (kind.into(), subject.into(), generation)
}

/// `enqueue_next`：没有任务时代次 0；已有排队的同种任务时不入队、返回 `None`；`running` 的照样入队（已有的最大代次加 1）；
/// 各任务种类互不影响。
// REQ: EXT-001
#[test]
fn ext_001_enqueue_next_skips_when_queued() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    let next =
        |kind: JobKind, subject: &str| job_tx(&db, |tx| jobs::enqueue_next(tx, kind, subject));

    assert_eq!(next(JobKind::Extract, "doc_a"), Some(0), "第一次：代次 0");
    assert_eq!(
        next(JobKind::Extract, "doc_a"),
        None,
        "排队的还在：不重复入队"
    );
    assert_eq!(all_tasks(&db), [task("extract", "doc_a", 0)]);

    assert_eq!(
        next(JobKind::Parse, "doc_a"),
        Some(0),
        "别的种类不受影响：解析任务照常排"
    );

    // `running` 的照样入队：它可能读的是旧 IR。
    let claimed = job_tx(&db, |tx| {
        jobs::claim_next_excluding(tx, OP, &[JobKind::Extract], &BTreeSet::new(), &[])
    })
    .expect("认领抽取任务");
    assert_eq!((claimed.kind, claimed.generation), (JobKind::Extract, 0));
    assert_eq!(
        next(JobKind::Extract, "doc_a"),
        Some(1),
        "running：代次加 1"
    );
    assert_eq!(next(JobKind::Extract, "doc_a"), None, "代次 1 还在排队");

    // 代次 0 结束（done）之后：代次 1 还在排队，仍不重复入队。
    finish_one(
        &db,
        &claimed,
        &AttemptOutcome::bare(AttemptResult::Done, None),
    );
    assert_eq!(next(JobKind::Extract, "doc_a"), None);
    // 代次 1 也被消费之后：排代次 2。
    let claimed = job_tx(&db, |tx| {
        jobs::claim_next_excluding(tx, OP, &[JobKind::Extract], &BTreeSet::new(), &[])
    })
    .expect("认领代次 1");
    assert_eq!(claimed.generation, 1);
    finish_one(
        &db,
        &claimed,
        &AttemptOutcome::bare(AttemptResult::Done, None),
    );
    assert_eq!(next(JobKind::Extract, "doc_a"), Some(2));
    // 另一个人、另一个种类：各自从 0 起。
    assert_eq!(next(JobKind::Classify, "doc_a"), Some(0));
    assert_eq!(next(JobKind::Extract, "doc_b"), Some(0));

    assert_eq!(
        all_tasks(&db),
        [
            task("classify", "doc_a", 0),
            task("extract", "doc_a", 0),
            task("extract", "doc_a", 1),
            task("extract", "doc_a", 2),
            task("extract", "doc_b", 0),
            task("parse", "doc_a", 0),
        ]
    );
}

/// `claim_next_excluding` 只认领给定种类里的任务：解析的循环只认 `parse`，抽取的循环认 `extract` 与 `classify`；
/// 空的种类列表没有可认领的；按任务 ID 认领（`claim`）认本程序认识的全部种类。
// REQ: EXT-001
#[test]
fn ext_001_claim_next_excluding_only_takes_the_requested_kinds() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    job_tx(&db, |tx| {
        jobs::enqueue_once(tx, JobKind::Parse, "doc_a", 0)?;
        jobs::enqueue_once(tx, JobKind::Extract, "doc_a", 0)?;
        jobs::enqueue_once(tx, JobKind::Classify, "doc_a", 0)?;
        tx.execute(
            "UPDATE job_task SET priority = 2 WHERE kind = 'classify'",
            &[],
        )?;
        Ok::<_, SqlError>(())
    });
    let claim = |kinds: &[JobKind]| {
        job_tx(&db, |tx| {
            jobs::claim_next_excluding(tx, OP, kinds, &BTreeSet::new(), &[])
        })
    };

    // 解析的循环只认 parse：不会把排在前面的抽取或分类任务领走。
    let parse = claim(&[JobKind::Parse]).expect("认领解析");
    assert_eq!(parse.kind, JobKind::Parse);
    // 抽取的循环认 extract 与 classify，两个都取得到，取完即止。
    let first = claim(&[JobKind::Extract, JobKind::Classify]).expect("抽取或分类");
    let second = claim(&[JobKind::Extract, JobKind::Classify]).expect("另一个");
    assert_eq!(
        [first.kind, second.kind],
        [JobKind::Classify, JobKind::Extract]
    );
    assert!(claim(&[JobKind::Extract, JobKind::Classify]).is_none());
    assert_eq!(
        db.read(|v| jobs::queued_count_of(
            v,
            &[JobKind::Parse, JobKind::Extract, JobKind::Classify]
        ))
        .unwrap(),
        0
    );
    // 解析任务仍是本次运行名下的 running。
    assert_eq!(
        task_row(&db, &parse.task_id),
        row("running", Some(OP), 0, None)
    );
    // 空的种类列表：没有可认领的。
    assert!(claim(&[]).is_none());
    // 按任务 ID 认领：排队的抽取任务也能认（种类是本程序认识的）。
    assert!(job_tx(&db, |tx| jobs::enqueue_once(
        tx,
        JobKind::Extract,
        "doc_b",
        0
    )));
    let by_id = job_tx(&db, |tx| {
        jobs::claim_next_excluding(tx, OP, &[JobKind::Extract], &BTreeSet::new(), &[])
    })
    .expect("doc_b 的抽取任务");
    assert_eq!(
        (by_id.kind, by_id.subject_id.as_str()),
        (JobKind::Extract, "doc_b")
    );
    let again = claim_one(&db, &by_id.task_id, OTHER_OP);
    assert!(again.is_none(), "已被认领的任务不能按 ID 再认领");
}

/// 抽取长操作崩溃后重开项目：它名下 `running` 的抽取与分类任务回到 `queued`、尝试记 `interrupted`，补记的失败事件带计数
/// （ADR-0039 D93 第 8 点）；别的操作名下的任务不动（不做“凡 running 一律回退”）。
// REQ: NFR-005
#[test]
fn nfr_005_a_crashed_extract_op_requeues_its_tasks_and_records_counts() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    for (subject, kind) in [
        ("x_done", JobKind::Extract),
        ("x_running", JobKind::Extract),
        ("x_classify", JobKind::Classify),
        ("x_other", JobKind::Extract),
    ] {
        assert!(job_tx(&db, |tx| jobs::enqueue_once(tx, kind, subject, 0)));
    }
    let tasks: Vec<String> = ["x_done", "x_running", "x_classify", "x_other"]
        .iter()
        .map(|subject| task_of(&db, subject))
        .collect();
    let op = db
        .begin_op(
            OpSpec::new(AuditAction::Extract, Via::Cli)
                .target(PROJECT)
                .exclusive(),
        )
        .expect("登记 extract");
    let op_id = op.id().to_string();
    op.write(|tx| {
        for (index, task) in tasks[..3].iter().enumerate() {
            let claimed = jobs::claim(tx, task, &op_id)?.expect("认领");
            if index == 0 {
                jobs::finish(tx, &claimed, &measured(AttemptResult::Done, None))?;
            }
        }
        Ok::<(), TestError>(())
    })
    .expect("认领事务");
    // 别的（没有登记的）操作名下的 running 任务。
    let foreign = claim_one(&db, &tasks[3], OTHER_OP).expect("认领");
    op.simulate_crash();
    drop(db);

    let db = open_with_jobs(&env);
    assert_eq!(task_row(&db, &tasks[0]), row("done", None, 1, None));
    assert_eq!(task_row(&db, &tasks[1]), row("queued", None, 0, None));
    assert_eq!(task_row(&db, &tasks[2]), row("queued", None, 0, None));
    assert_eq!(
        attempts_of(&db, &tasks[1]),
        [attempt(1, "interrupted", Some("interrupted"))]
    );
    assert_eq!(
        attempts_of(&db, &tasks[2]),
        [attempt(1, "interrupted", Some("interrupted"))]
    );
    assert_eq!(
        task_row(&db, &tasks[3]),
        row("running", Some(OTHER_OP), 0, None)
    );
    assert_eq!(attempts_of(&db, &foreign.task_id), [(1, None, None, false)]);

    let extract = events_of(&db, "extract");
    assert_eq!(extract.len(), 2, "begin 与补记的 failure：{extract:?}");
    assert_eq!(extract[1].outcome, "failure");
    assert_eq!(extract[1].target.as_deref(), Some(PROJECT));
    let detail = extract[1].detail.as_ref().expect("detail");
    assert_eq!(detail["phase"], "failed");
    assert_eq!(detail["error_class"], "interrupted");
    assert_eq!(detail["op_id"], op_id.as_str());
    for (key, value) in [("taken", 3), ("done", 1), ("reason_interrupted", 2)] {
        assert_eq!(detail[key], value, "{key}：{detail}");
    }
    // 再打开一次不会再记。
    drop(db);
    let db = open_with_jobs(&env);
    assert_eq!(events_of(&db, "extract").len(), 2);
}

/// 抽取长操作正常收尾时，它名下仍在 `running` 的任务同样回到队列（运行中途因数据库忙等原因中止）。
// REQ: NFR-005
#[test]
fn nfr_005_closing_an_extract_op_requeues_its_running_tasks() {
    let env = Env::new();
    let db = open_with_jobs(&env);
    assert!(job_tx(&db, |tx| jobs::enqueue_once(
        tx,
        JobKind::Extract,
        "x_running",
        0
    )));
    let task = task_of(&db, "x_running");
    let op = db
        .begin_op(OpSpec::new(AuditAction::Extract, Via::Cli).target(PROJECT))
        .expect("登记 extract");
    let op_id = op.id().to_string();
    op.write(|tx| {
        jobs::claim(tx, &task, &op_id)?;
        Ok::<(), TestError>(())
    })
    .expect("认领事务");
    assert_eq!(task_row(&db, &task), row("running", Some(&op_id), 0, None));
    op.finish(crate::infra::db::AuditDetail::new())
        .expect("收尾");
    assert_eq!(task_row(&db, &task), row("queued", None, 0, None));
    assert_eq!(
        attempts_of(&db, &task),
        [attempt(1, "interrupted", Some("interrupted"))]
    );
    assert_eq!(events_of(&db, "extract").len(), 2, "begin 与 done");
}
