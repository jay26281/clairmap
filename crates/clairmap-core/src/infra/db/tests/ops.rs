//! 长操作：begin / done、失败收尾、崩溃后的启动恢复（LOG-001、LOG-003，ADR-0028 第 3 条）。

use std::fs;
use std::path::Path;

use clairmap_contracts::audit::{AuditAction, Via};
use serde_json::json;

use super::*;
use crate::infra::db::ops::Recovered;
use crate::infra::db::{AuditDetail, WriteError};
use crate::modules::audit::{ChainVerdict, details, verify_chain};

fn import_spec(target: &str) -> OpSpec {
    OpSpec::new(AuditAction::Import, Via::Cli).target(target)
}

fn add_note(
    handle: &crate::infra::db::OpHandle<'_>,
    id: &str,
) -> Result<(), WriteError<TestError>> {
    handle.write(|tx| {
        insert_note(tx, id, "x")?;
        Ok(())
    })
}

fn open_op_count(db: &Db) -> i64 {
    count(db, "sys_open_op")
}

fn lock_files(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".op-") && name.ends_with(".lock"))
        .collect()
}

fn intact(db: &Db) {
    assert!(
        matches!(verify_chain(db).unwrap(), ChainVerdict::Intact { .. }),
        "审计链应完整"
    );
}

#[test]
fn log_003_long_operation_records_begin_and_done_only() {
    let env = Env::new();
    let db = env.open_project();
    let before = events(&db).len();

    let handle = db
        .begin_op(import_spec("batch-1").detail(AuditDetail::new().label("mode", "folder")))
        .expect("开始长操作");
    let op_id = handle.id().to_string();
    assert_eq!(open_op_count(&db), 1, "已登记为未收尾的操作");
    assert_eq!(lock_files(env.dir.path()).len(), 1, "持有操作锁文件");
    for i in 0..50 {
        add_note(&handle, &format!("doc-{i:02}")).expect("文档级事务");
    }
    handle
        .finish(details::batch_counts(50, 0, 0))
        .expect("收尾");

    let all = events(&db);
    let fresh: Vec<_> = all.iter().skip(before).collect();
    assert_eq!(fresh.len(), 2, "50 个事务只产生开始与结束两条事件");
    assert_eq!(fresh[0].action, "import");
    assert_eq!(fresh[0].outcome, "success");
    assert_eq!(fresh[0].target.as_deref(), Some("batch-1"));
    assert_eq!(
        fresh[0].detail,
        Some(json!({ "mode": "folder", "phase": "begin", "op_id": op_id }))
    );
    assert_eq!(fresh[1].outcome, "success");
    assert_eq!(fresh[1].target.as_deref(), Some("batch-1"));
    assert_eq!(
        fresh[1].detail,
        Some(json!({
            "phase": "done", "op_id": op_id, "succeeded": 50, "failed": 0, "skipped": 0
        }))
    );
    assert_eq!(count(&db, "tst_note"), 50);
    let hlcs: std::collections::BTreeSet<i64> =
        note_hlcs(&db).into_iter().map(|(_, hlc)| hlc).collect();
    assert_eq!(hlcs.len(), 50, "每个事务各取一个 HLC");
    assert_eq!(open_op_count(&db), 0, "收尾后不再是未收尾的操作");
    assert!(lock_files(env.dir.path()).is_empty(), "锁文件已清理");
    intact(&db);
}

#[test]
fn log_003_failed_transaction_inside_an_operation_rolls_back_only_itself() {
    let env = Env::new();
    let db = env.open_project();
    let before = events(&db).len();

    let handle = db.begin_op(import_spec("batch-2")).expect("开始");
    add_note(&handle, "d1").expect("第一个文档");
    let duplicate = add_note(&handle, "d1");
    assert!(
        matches!(duplicate, Err(WriteError::Op(TestError::Sql(_)))),
        "主键冲突只回滚这一个事务：{duplicate:?}"
    );
    add_note(&handle, "d2").expect("之后的事务不受影响");
    assert_eq!(
        events(&db).len(),
        before + 1,
        "操作内部的事务失败不逐个记事件，只有 begin"
    );
    handle.abort("partial_failure").expect("失败收尾");

    let all = events(&db);
    let fresh: Vec<_> = all.iter().skip(before).collect();
    assert_eq!(fresh.len(), 2);
    assert_eq!(fresh[1].outcome, "failure");
    let detail = fresh[1].detail.as_ref().unwrap();
    assert_eq!(detail["phase"], "failed");
    assert_eq!(detail["error_class"], "partial_failure");
    assert_eq!(detail["op_id"], fresh[0].detail.as_ref().unwrap()["op_id"]);
    assert_eq!(count(&db, "tst_note"), 2, "已提交的文档保留");
    assert_eq!(open_op_count(&db), 0);
    intact(&db);
}

#[test]
fn log_003_interrupted_operation_is_closed_with_a_failure_event_on_reopen() {
    let env = Env::new();
    let op_id;
    let before;
    {
        let db = env.open_project();
        before = events(&db).len();
        let handle = db.begin_op(import_spec("batch-3")).expect("开始");
        op_id = handle.id().to_string();
        add_note(&handle, "d1").unwrap();
        // 进程在这里崩溃：没有 done，也没有 failure
        handle.simulate_crash();
        let only_begin = events(&db);
        assert_eq!(only_begin.len(), before + 1, "崩溃前只有 begin");
        assert_eq!(open_op_count(&db), 1);
    }
    assert_eq!(
        lock_files(env.dir.path()).len(),
        1,
        "崩溃留下了没有人持有的锁文件"
    );

    let db = env.open_project();
    let all = events(&db);
    assert_eq!(all.len(), before + 2, "启动恢复补记了一条事件");
    let recovered = all.last().unwrap();
    assert_eq!(recovered.action, "import");
    assert_eq!(recovered.outcome, "failure");
    assert_eq!(recovered.target.as_deref(), Some("batch-3"));
    assert_eq!(
        recovered.detail,
        Some(json!({ "phase": "failed", "op_id": op_id, "error_class": "interrupted" }))
    );
    assert_eq!(open_op_count(&db), 0);
    assert!(lock_files(env.dir.path()).is_empty(), "过期的锁文件被清理");
    assert_eq!(count(&db, "tst_note"), 1, "崩溃前已提交的文档保留");
    intact(&db);

    // 再次打开不会重复补记
    drop(db);
    let db = env.open_project();
    assert_eq!(events(&db).len(), before + 2);
}

#[test]
fn log_003_an_operation_still_running_in_another_connection_is_not_recovered() {
    let env = Env::new();
    let first = env.open_project();
    let before = events(&first).len();
    let handle = first.begin_op(import_spec("batch-4")).expect("开始");

    // 另一个连接（另一个进程里的命令）打开同一个库：启动恢复必须跳过仍然活着的操作
    let second = env.open_project();
    assert_eq!(open_op_count(&second), 1, "操作仍然登记着");
    assert_eq!(events(&second).len(), before + 1, "没有被误判为崩溃");

    add_note(&handle, "late").expect("原操作继续写入");
    handle
        .finish(details::batch_counts(1, 0, 0))
        .expect("正常收尾");
    let all = events(&second);
    assert_eq!(all.len(), before + 2);
    assert_eq!(all.last().unwrap().outcome, "success");
    assert_eq!(open_op_count(&second), 0);
    intact(&second);
}

#[test]
fn log_003_dropping_an_operation_handle_records_a_failure() {
    let env = Env::new();
    let db = env.open_project();
    let before = events(&db).len();
    {
        let handle = db.begin_op(import_spec("batch-5")).expect("开始");
        add_note(&handle, "d1").unwrap();
        // 没有 finish 也没有 abort 就离开作用域（例如调用方提前 return）
    }
    let all = events(&db);
    assert_eq!(all.len(), before + 2);
    let last = all.last().unwrap();
    assert_eq!(last.outcome, "failure");
    assert_eq!(last.detail.as_ref().unwrap()["error_class"], "dropped");
    assert_eq!(open_op_count(&db), 0);
    assert!(lock_files(env.dir.path()).is_empty());
}

#[test]
fn log_003_begin_failure_leaves_no_open_operation_and_no_lock_file() {
    let env = Env::new();
    let flaky = FlakyAuditor::new();
    let db = env
        .open_with("project.db", Env::project_kind(), flaky.clone(), &[&TST_V1])
        .expect("打开");
    let before = events(&db).len();
    flaky.start_failing();
    let result = db.begin_op(import_spec("batch-6"));
    assert!(
        matches!(result, Err(DbError::Audit(_))),
        "审计失败则操作无法开始"
    );
    assert_eq!(open_op_count(&db), 0, "登记随事务一起回滚");
    assert!(lock_files(env.dir.path()).is_empty());
    assert_eq!(events(&db).len(), before);
}

#[test]
fn log_003_finish_failure_keeps_the_operation_recoverable() {
    let env = Env::new();
    let flaky = FlakyAuditor::new();
    let before;
    {
        let db = env
            .open_with("project.db", Env::project_kind(), flaky.clone(), &[&TST_V1])
            .expect("打开");
        before = events(&db).len();
        let handle = db.begin_op(import_spec("batch-7")).expect("开始");
        add_note(&handle, "d1").unwrap();
        flaky.start_failing();
        let result = handle.finish(details::batch_counts(1, 0, 0));
        assert!(
            matches!(result, Err(DbError::Audit(_))),
            "收尾事件写不进去：{result:?}"
        );
        assert_eq!(open_op_count(&db), 1, "登记仍在");
        assert_eq!(count(&db, "tst_note"), 1, "已提交的文档不受影响");
    }
    // 审计恢复正常后重新打开：启动恢复补记 failure
    let db = env.open_project();
    let all = events(&db);
    assert_eq!(all.len(), before + 2);
    assert_eq!(all.last().unwrap().outcome, "failure");
    assert_eq!(
        all.last().unwrap().detail.as_ref().unwrap()["error_class"],
        "interrupted"
    );
    assert_eq!(open_op_count(&db), 0);
    intact(&db);
}

#[test]
fn log_003_operation_events_carry_only_ids_counts_and_enums() {
    let env = Env::new();
    let db = env.open_project();
    let handle = db.begin_op(import_spec("batch-8")).unwrap();
    add_note(&handle, "d1").unwrap();
    handle.finish(details::batch_counts(1, 0, 0)).unwrap();
    for event in events_of(&db, "import") {
        for (key, value) in event.detail.unwrap().as_object().unwrap() {
            assert!(
                value.is_u64()
                    || value.is_boolean()
                    || value.as_str().is_some_and(|s| s.is_ascii()),
                "{key}: {value}"
            );
        }
    }
}

// ---- 一个操作只记一次账（DB-04）----

use crate::infra::db::{DbWarning, DbWarningKind};

/// 开始一个长操作并模拟进程崩溃：登记与锁文件留在原处，锁已释放。返回仍开着的库（它已经跑完启动恢复，不会再自己恢复）与操作 ID。
fn crashed_operation(env: &Env, target: &str) -> (Db, String) {
    let db = env.open_project();
    let handle = db.begin_op(import_spec(target)).expect("开始");
    let op_id = handle.id().to_string();
    add_note(&handle, "d1").unwrap();
    handle.simulate_crash();
    (db, op_id)
}

fn interrupted_events(db: &Db) -> usize {
    events_of(db, "import")
        .iter()
        .filter(|event| {
            event.outcome == "failure"
                && event
                    .detail
                    .as_ref()
                    .is_some_and(|detail| detail["error_class"] == "interrupted")
        })
        .count()
}

#[test]
fn log_003_recovering_the_same_crashed_operation_twice_records_one_failure() {
    let env = Env::new();
    let (first, op_id) = crashed_operation(&env, "batch-r1");
    let before = events(&first).len();
    // 两个进程同时恢复：都读到了同一行
    let snapshot_a = first.open_ops().expect("快照");
    let snapshot_b = first.open_ops().expect("快照");
    assert_eq!(snapshot_a.len(), 1);
    assert_eq!(snapshot_a[0].op_id, op_id);

    let second = env.open_project(); // 打开时恢复了一次
    assert_eq!(open_op_count(&second), 0);
    assert_eq!(interrupted_events(&second), 1);

    // 后到者拿着过期的快照再恢复：行已经不在，什么也不记
    assert_eq!(
        first.recover_one(&snapshot_a[0]).unwrap(),
        Recovered::Skipped
    );
    assert_eq!(
        second.recover_one(&snapshot_b[0]).unwrap(),
        Recovered::Skipped
    );
    assert_eq!(interrupted_events(&second), 1, "没有重复记账");
    assert_eq!(events(&second).len(), before + 1);
    intact(&second);
}

#[test]
fn log_003_an_operation_finished_after_the_recovery_snapshot_is_not_marked_interrupted() {
    let env = Env::new();
    let first = env.open_project();
    let before = events(&first).len();
    let handle = first.begin_op(import_spec("batch-r2")).expect("开始");
    // 另一个进程的恢复先读到了这一行……
    let stale = first.open_ops().expect("快照");
    assert_eq!(stale.len(), 1);
    // ……操作在它检查锁之前正常收尾（提交 done、删登记、删锁文件）
    add_note(&handle, "d1").unwrap();
    handle.finish(details::batch_counts(1, 0, 0)).expect("收尾");
    assert!(lock_files(env.dir.path()).is_empty());

    // 恢复者现在才检查锁：文件不存在，看上去“无人持有”，但行已不在，什么也不记
    let second = env.open_project();
    assert_eq!(second.recover_one(&stale[0]).unwrap(), Recovered::Skipped);
    let all = events(&second);
    assert_eq!(all.len(), before + 2, "只有 begin 与 done");
    assert_eq!(all.last().unwrap().outcome, "success");
    assert_eq!(interrupted_events(&second), 0);
    intact(&second);
}

#[test]
fn log_003_finishing_an_operation_that_was_already_recovered_records_nothing() {
    let env = Env::new();
    let db = env.open_project();
    let before = events(&db).len();
    let handle = db.begin_op(import_spec("batch-r3")).expect("开始");
    // 另一个进程已把它当作崩溃恢复：登记被删（并已记了 failure，这里只模拟登记消失）
    db.tamper_for_tests("DELETE FROM sys_open_op").unwrap();
    let result = handle.finish(details::batch_counts(0, 0, 0));
    assert!(
        matches!(result, Err(DbError::OpNotOpen)),
        "登记已不在：不再记 done，并告诉调用方：{result:?}"
    );
    assert_eq!(events(&db).len(), before + 1, "没有多记一条 done");
    assert!(lock_files(env.dir.path()).is_empty(), "锁文件仍被清理");

    // abort 同样
    let handle = db.begin_op(import_spec("batch-r4")).expect("开始");
    db.tamper_for_tests("DELETE FROM sys_open_op").unwrap();
    assert!(matches!(handle.abort("x"), Err(DbError::OpNotOpen)));
    assert_eq!(events(&db).len(), before + 2, "只多了第二个操作的 begin");
    intact(&db);
}

#[test]
fn log_003_concurrent_openers_record_a_crashed_operation_exactly_once() {
    for round in 0..6 {
        let env = Env::new();
        let (db, _) = crashed_operation(&env, "batch-r5");
        drop(db);
        let path = env.path("project.db");
        let barrier = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    barrier.wait();
                    let mut opts = OpenOptions::new(Env::project_kind(), CLIENT);
                    opts.busy_timeout = std::time::Duration::from_secs(30);
                    let db = Db::open(
                        &path,
                        &KEY,
                        opts,
                        std::sync::Arc::new(SqlAuditor::new()),
                        &[
                            crate::modules::audit::migrations(&Env::project_kind()),
                            &TST_V1,
                        ],
                    )
                    .expect("并发打开都应成功");
                    assert!(db.warnings().is_empty(), "{:?}", db.warnings());
                });
            }
        });
        let db = env.open_project();
        assert_eq!(interrupted_events(&db), 1, "第 {round} 轮：恰好补记一条");
        assert_eq!(open_op_count(&db), 0);
        assert!(lock_files(env.dir.path()).is_empty());
        intact(&db);
    }
}

// ---- 锁文件的清理与读不了锁文件（DB-09）----

fn lock_file_path(env: &Env, op_id: &str) -> std::path::PathBuf {
    env.path(&format!("project.db.op-{op_id}.lock"))
}

fn make_lock_file(path: &Path, age: std::time::Duration) {
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .expect("建锁文件");
    file.set_modified(std::time::SystemTime::now() - age)
        .expect("设置修改时间");
}

#[test]
fn log_003_orphan_lock_files_are_removed_but_registered_young_and_foreign_ones_are_kept() {
    // REQ: PLT-019
    // begin_op 先锁文件后登记、close 先提交后删锁：两个窗口里崩溃会留下没有登记的锁文件
    let env = Env::new();
    let first = env.open_project();
    let live = first.begin_op(import_spec("batch-l1")).expect("开始");
    let live_lock = lock_file_path(&env, live.id());

    let hour = std::time::Duration::from_secs(3600);
    let old_orphan = lock_file_path(&env, "0190aaaa-0000-7000-8000-00000000dead");
    let young_orphan = lock_file_path(&env, "0190aaaa-0000-7000-8000-00000000beef");
    let other_database = env.path("global.db.op-0190aaaa-0000-7000-8000-00000000f00d.lock");
    let graph_reservation = lock_file_path(&env, "graph-projection-reservation");
    make_lock_file(&old_orphan, hour);
    make_lock_file(&young_orphan, std::time::Duration::ZERO);
    make_lock_file(&other_database, hour);
    make_lock_file(&graph_reservation, hour);

    let second = env.open_project(); // 打开时顺带清理
    assert!(second.warnings().is_empty(), "{:?}", second.warnings());
    assert!(!old_orphan.exists(), "没有登记、没人持有、放了很久：清理");
    assert!(
        young_orphan.exists(),
        "刚建的锁文件可能正处在 begin_op 的两步之间，不动"
    );
    assert!(live_lock.exists(), "仍在运行的操作的锁文件不动");
    assert!(other_database.exists(), "别的库的锁文件不动");
    assert!(graph_reservation.exists(), "保留锁在批次间复用");
    assert_eq!(open_op_count(&second), 1, "仍在运行的操作没有被误判");

    live.finish(details::batch_counts(0, 0, 0)).expect("收尾");
    assert!(!live_lock.exists());
    intact(&second);
}

#[test]
fn log_003_an_unreadable_lock_file_is_a_warning_not_a_failed_open() {
    // 锁文件读不了（权限、被占用）只说明无法判断那个操作是否还在运行：跳过它、留作下次，Db::open 不失败。
    // 用同名目录代替锁文件：任何平台上以写方式打开目录都失败，而且不是“不存在”
    let env = Env::new();
    let before;
    let (lock, op_id) = {
        let (db, op_id) = crashed_operation(&env, "batch-l2");
        before = events(&db).len();
        (lock_file_path(&env, &op_id), op_id)
    };
    fs::remove_file(&lock).expect("删掉崩溃留下的锁文件");
    fs::create_dir(&lock).expect("换成同名目录");

    let db = env.open_project();
    assert_eq!(
        db.warnings(),
        [DbWarning {
            kind: DbWarningKind::OpLockUnreadable,
            path: lock.clone()
        }]
    );
    assert!(db.warnings()[0].to_string().contains(&op_id));
    assert_eq!(open_op_count(&db), 1, "跳过：登记留着，下次再试");
    assert_eq!(events(&db).len(), before, "没有补记，也没有别的变化");
    drop(db);

    // 问题消除后，下次打开就恢复了
    fs::remove_dir(&lock).expect("拿掉目录");
    let db = env.open_project();
    assert!(db.warnings().is_empty(), "{:?}", db.warnings());
    assert_eq!(open_op_count(&db), 0);
    assert_eq!(interrupted_events(&db), 1);
    intact(&db);
}
