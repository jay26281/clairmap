//! 数据库忙：写锁被别的连接占着、等待超过 `busy_timeout` 时，写通道返回 [`DbError::Busy`]（而不是 `Sql(Busy)`），
//! 调用方据此重试或映射为可重试的冲突（NFR-005；设计 6.5、6.9）。
//!
//! 占住写锁的办法：在另一个连接上开一个写事务，事务闭包里等一个信号（`hold_write_lock`）。持锁期间 SQLite 的忙处理器等满
//! `busy_timeout` 就返回忙，所以这些测试都用很短的 `busy_timeout`。

use std::sync::mpsc;
use std::time::Duration;

use clairmap_contracts::audit::{AuditAction, Via};

use super::*;
use crate::infra::db::WriteError;
use crate::modules::audit::details;

const SHORT: Duration = Duration::from_millis(100);

fn open_short(env: &Env) -> Db {
    env.open_opts(
        "project.db",
        OpenOptions::new(Env::project_kind(), CLIENT).busy_timeout(SHORT),
        Arc::new(SqlAuditor::new()),
        &[&TST_V1],
    )
    .expect("打开第二个连接")
}

/// 在 `holder` 上占住写锁，直到 `body` 返回：`body` 运行时写锁一定被占着。
fn hold_write_lock<R>(holder: &Db, body: impl FnOnce() -> R) -> R {
    let (locked_tx, locked_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    std::thread::scope(|scope| {
        let handle = scope.spawn(move || {
            holder
                .write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
                    insert_note(tx, "held", "x")?;
                    locked_tx.send(()).expect("通知已持锁");
                    // 最多占 30 秒：测试出错时不至于永远挂着
                    let _ = release_rx.recv_timeout(Duration::from_secs(30));
                    Ok::<(), TestError>(())
                })
                .expect("占锁的写入");
        });
        locked_rx.recv().expect("等持锁");
        let result = body();
        release_tx.send(()).expect("放锁");
        handle.join().expect("占锁线程");
        result
    })
}

#[test]
fn nfr_005_a_write_blocked_by_another_connection_reports_busy_not_a_sql_error() {
    let env = Env::new();
    let holder = env.open_project();
    let other = open_short(&env);
    let before = events(&other).len();

    let blocked = hold_write_lock(&holder, || {
        other.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
            insert_note(tx, "blocked", "x")?;
            Ok::<(), TestError>(())
        })
    });
    match blocked {
        Err(WriteError::Db(DbError::Busy { path })) => assert!(path.ends_with("project.db")),
        other => panic!("持锁期间写入应得到 Busy：{other:?}"),
    }
    // 等待超时没有留下任何东西，放锁之后恢复正常。
    assert_eq!(events(&other).len(), before + 1, "只有占锁那条的事件");
    other
        .write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
            insert_note(tx, "after", "x")?;
            Ok::<(), TestError>(())
        })
        .expect("放锁后可写");
    assert_eq!(count(&other, "tst_note"), 2);
}

#[test]
fn nfr_005_busy_display_tells_the_user_to_retry_later() {
    let err = DbError::Busy {
        path: "project.db".into(),
    };
    let text = err.to_string();
    assert!(text.contains("请稍后重试"), "{text}");
}

#[test]
fn nfr_005_begin_op_blocked_by_another_connection_reports_busy_and_leaves_nothing_behind() {
    let env = Env::new();
    let holder = env.open_project();
    let other = open_short(&env);

    let blocked = hold_write_lock(&holder, || {
        other.begin_op(OpSpec::new(AuditAction::Import, Via::Cli).target("batch-busy"))
    });
    assert!(
        matches!(blocked, Err(DbError::Busy { .. })),
        "登记事务等不到写锁：{:?}",
        blocked.err()
    );
    assert_eq!(count(&other, "sys_open_op"), 0, "没有登记");
    let locks = std::fs::read_dir(env.dir.path())
        .expect("目录")
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains(".op-"))
        .count();
    assert_eq!(locks, 0, "失败的开始不留下锁文件");
    // 放锁后同一个请求可以再来
    let handle = other
        .begin_op(OpSpec::new(AuditAction::Import, Via::Cli).target("batch-busy"))
        .expect("放锁后可以开始");
    handle.finish(details::batch_counts(0, 0, 0)).expect("收尾");
}

#[test]
fn nfr_005_finishing_an_operation_blocked_by_another_connection_can_be_retried_by_reference() {
    let env = Env::new();
    let holder = env.open_project();
    let other = open_short(&env);
    let mut handle = other
        .begin_op(OpSpec::new(AuditAction::Import, Via::Cli).target("batch-fin"))
        .expect("开始");

    let blocked = hold_write_lock(&holder, || {
        handle.finish_by_ref(details::batch_counts(1, 0, 0))
    });
    assert!(
        matches!(blocked, Err(DbError::Busy { .. })),
        "收尾等不到写锁：{blocked:?}"
    );
    assert_eq!(
        count(&other, "sys_open_op"),
        1,
        "没有收尾成功：登记还在，句柄仍然有效"
    );
    // 放锁之后重试，成功，且只记一次 done。
    handle
        .finish_by_ref(details::batch_counts(1, 0, 0))
        .expect("放锁后重试成功");
    assert_eq!(count(&other, "sys_open_op"), 0);
    let done: Vec<Ev> = events_of(&other, "import")
        .into_iter()
        .filter(|event| {
            event
                .detail
                .as_ref()
                .is_some_and(|detail| detail["phase"] == "done")
        })
        .collect();
    assert_eq!(done.len(), 1, "一个操作只记一次账：{done:?}");
}

#[test]
fn nfr_005_the_backup_before_a_migration_reports_busy_when_the_write_lock_is_held() {
    // 迁移前备份在持有写锁期间复制；别的连接占着写锁、等满 busy_timeout 仍拿不到时，是 Busy（暂时的），不是 SQL 错误。
    let env = Env::new();
    let holder = env.open_project();
    let blocked = hold_write_lock(&holder, || {
        env.open_opts(
            "project.db",
            OpenOptions::new(Env::project_kind(), CLIENT).busy_timeout(SHORT),
            Arc::new(SqlAuditor::new()),
            &[&TST_V2],
        )
    });
    assert!(
        matches!(blocked, Err(DbError::Busy { .. })),
        "迁移前备份拿不到写锁：{:?}",
        blocked.err()
    );
}

#[test]
fn nfr_005_lenient_live_targets_mark_an_operation_with_an_unreadable_lock_as_unknown() {
    // 读不了锁文件的操作不让整个只读展示失败：它的 target 记为未知，其余照常判断；严格版本仍然报错、不猜。
    let env = Env::new();
    let db = env.open_project();
    let spec = |target: &str| OpSpec::new(AuditAction::Import, Via::Cli).target(target);
    let alive = db.begin_op(spec("batch-alive")).expect("开始");
    let crashed = db.begin_op(spec("batch-crashed")).expect("开始");
    let unreadable = db.begin_op(spec("batch-unreadable")).expect("开始");
    let finished = db.begin_op(spec("batch-finished")).expect("开始");
    finished
        .finish(details::batch_counts(0, 0, 0))
        .expect("收尾");
    crashed.simulate_crash();
    // 同名目录代替锁文件：以写方式打开任何平台都失败，而且不是“不存在”
    let lock = env.path(&format!("project.db.op-{}.lock", unreadable.id()));
    unreadable.simulate_crash();
    std::fs::remove_file(&lock).expect("删锁文件");
    std::fs::create_dir(&lock).expect("换成同名目录");

    assert!(matches!(
        db.live_op_targets(AuditAction::Import),
        Err(DbError::Io { .. })
    ));
    let lenient = db
        .live_op_targets_lenient(AuditAction::Import)
        .expect("宽松版本不失败");
    assert_eq!(
        lenient.live.iter().map(String::as_str).collect::<Vec<_>>(),
        ["batch-alive"]
    );
    assert_eq!(
        lenient
            .unknown
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["batch-unreadable"]
    );
    alive.finish(details::batch_counts(0, 0, 0)).expect("收尾");
}
