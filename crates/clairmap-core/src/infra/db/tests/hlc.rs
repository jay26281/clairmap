//! HLC 在写入口里的行为：每个写事务一个 HLC、时钟回拨与重新打开后仍然单调、多连接共享同一条线（ARC-009，ADR-0027 第 2、3 条）。

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::common::Hlc;

use super::*;
use crate::infra::db::OpenOptions;
use crate::modules::audit::{ChainVerdict, verify_chain};

const T0: u64 = 1_800_000_000_000;

/// 可由测试改写的物理时钟：返回时钟函数与控制柄。
fn controllable(start: u64) -> (impl Fn() -> u64 + Send + 'static, Arc<AtomicU64>) {
    let time = Arc::new(AtomicU64::new(start));
    let handle = Arc::clone(&time);
    (move || handle.load(Ordering::SeqCst), time)
}

fn open_with_clock(
    env: &Env,
    name: &str,
    clock: impl Fn() -> u64 + Send + 'static,
    client: &str,
) -> Db {
    let opts = OpenOptions::new(Env::project_kind(), client).wall_clock(clock);
    env.open_opts(name, opts, Arc::new(SqlAuditor::new()), &[&TST_V1])
        .expect("打开")
}

fn add(db: &Db, id: &str) {
    db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        insert_note(tx, id, "x")?;
        Ok::<(), TestError>(())
    })
    .expect("写入");
}

fn persisted(db: &Db) -> i64 {
    db.read(|q| {
        q.query_i64(
            "SELECT last_hlc FROM sys_hlc_state WHERE name = 'main'",
            &[],
        )
    })
    .unwrap()
}

#[test]
fn arc_009_each_write_transaction_gets_one_hlc_shared_by_all_its_rows() {
    let env = Env::new();
    let db = env.open_project();
    let mut seen = Vec::new();
    db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        seen.push(tx.hlc_packed());
        insert_note(tx, "a", "x")?;
        insert_note(tx, "b", "x")?;
        insert_note(tx, "c", "x")?;
        assert_eq!(tx.hlc().pack().unwrap(), tx.hlc_packed());
        Ok::<(), TestError>(())
    })
    .unwrap();
    add(&db, "d");

    let hlcs = note_hlcs(&db);
    assert_eq!(hlcs.len(), 4);
    assert!(
        hlcs[..3].iter().all(|(_, hlc)| *hlc == seen[0]),
        "同一事务的行共用一个 HLC"
    );
    assert!(hlcs[3].1 > seen[0], "下一个事务的 HLC 更大");
    assert_eq!(persisted(&db), hlcs[3].1, "库里持久化的是已发出的最大值");
}

#[test]
fn arc_009_created_by_is_the_client_id_of_the_writing_connection() {
    let env = Env::new();
    {
        let db = env.open_project();
        add(&db, "from-c1");
    }
    let (clock, _) = controllable(T0);
    let other = open_with_clock(&env, "project.db", clock, OTHER_CLIENT);
    add(&other, "from-c2");
    let rows = other
        .read(|q| {
            q.query_all(
                "SELECT id, created_by FROM tst_note ORDER BY id",
                &[],
                |row| Ok((row.get_text(0)?, row.get_text(1)?)),
            )
        })
        .unwrap();
    assert_eq!(
        rows,
        vec![
            ("from-c1".to_string(), CLIENT.to_string()),
            ("from-c2".to_string(), OTHER_CLIENT.to_string())
        ],
        "同一个库可以被多个客户端 ID 写入（ADR-0027 第 4 条）"
    );
}

#[test]
fn arc_009_hlc_stays_monotonic_when_the_system_clock_goes_backwards() {
    let env = Env::new();
    let (clock, time) = controllable(T0);
    let db = open_with_clock(&env, "project.db", clock, CLIENT);
    for i in 0..20 {
        if i == 10 {
            time.fetch_sub(3_600_000, Ordering::SeqCst); // 系统时钟回拨 1 小时
        }
        add(&db, &format!("n{i:02}"));
    }
    let hlcs: Vec<i64> = note_hlcs(&db).into_iter().map(|(_, hlc)| hlc).collect();
    assert_eq!(hlcs.len(), 20);
    for pair in hlcs.windows(2) {
        assert!(pair[0] < pair[1], "回拨后 HLC 仍严格递增：{pair:?}");
    }
    let last = Hlc::unpack(*hlcs.last().unwrap()).unwrap();
    assert!(
        last.wall_ms >= T0,
        "回拨期间沿用已发出的 wall，不后退：{last:?}"
    );
    assert_eq!(persisted(&db), *hlcs.last().unwrap());
    assert!(matches!(
        verify_chain(&db).unwrap(),
        ChainVerdict::Intact { .. }
    ));
}

#[test]
fn arc_009_hlc_stays_monotonic_across_reopening_even_with_a_regressed_clock() {
    let env = Env::new();
    let last_before;
    {
        let (clock, _) = controllable(T0);
        let db = open_with_clock(&env, "project.db", clock, CLIENT);
        for i in 0..5 {
            add(&db, &format!("a{i}"));
        }
        last_before = persisted(&db);
    }
    // 进程重启，系统时钟比上次回拨了一天
    let (clock, _) = controllable(T0 - 86_400_000);
    let db = open_with_clock(&env, "project.db", clock, CLIENT);
    add(&db, "after-restart");
    let hlcs = note_hlcs(&db);
    let after = hlcs.iter().find(|(id, _)| id == "after-restart").unwrap().1;
    assert!(
        after > last_before,
        "重新打开后 HLC 仍然递增：{after} > {last_before}"
    );
    let unpacked = Hlc::unpack(after).unwrap();
    assert!(
        unpacked.wall_ms >= T0,
        "按库里持久化的最大值恢复：{unpacked:?}"
    );
}

#[test]
fn arc_009_two_connections_share_one_hlc_line_even_with_different_clocks() {
    let env = Env::new();
    let (fast, fast_time) = controllable(T0);
    let (slow, slow_time) = controllable(T0 - 600_000); // 另一个进程，时钟慢 10 分钟
    let first = open_with_clock(&env, "project.db", fast, CLIENT);
    let second = open_with_clock(&env, "project.db", slow, OTHER_CLIENT);
    for i in 0..30 {
        if i == 10 {
            fast_time.fetch_sub(3_600_000, Ordering::SeqCst);
            slow_time.fetch_sub(3_600_000, Ordering::SeqCst);
        }
        let db = if i % 2 == 0 { &first } else { &second };
        add(db, &format!("n{i:02}"));
    }
    let hlcs: Vec<i64> = note_hlcs(&first).into_iter().map(|(_, hlc)| hlc).collect();
    assert_eq!(hlcs.len(), 30);
    let mut sorted = hlcs.clone();
    sorted.sort_unstable();
    assert_eq!(hlcs, sorted, "按写入顺序（id 递增）HLC 递增");
    sorted.dedup();
    assert_eq!(sorted.len(), 30, "不同写事务的 HLC 两两不同");
    assert_eq!(persisted(&first), *hlcs.last().unwrap());
    assert!(matches!(
        verify_chain(&first).unwrap(),
        ChainVerdict::Intact { .. }
    ));
}

/// 同一进程里四个线程各开一个连接并发写入（连接之间的写锁与 WAL 与跨进程相同；真正的多进程见 `cross_process.rs`）。
#[test]
fn arc_009_concurrent_writers_keep_the_chain_contiguous_and_hlcs_unique() {
    let env = Env::new();
    drop(env.open_project());
    let path = env.path("project.db");
    std::thread::scope(|scope| {
        for worker in 0..4 {
            let path = path.clone();
            scope.spawn(move || {
                let mut opts = OpenOptions::new(Env::project_kind(), CLIENT);
                opts.busy_timeout = std::time::Duration::from_secs(30);
                let db = Db::open(
                    &path,
                    &KEY,
                    opts,
                    Arc::new(SqlAuditor::new()),
                    &[
                        crate::modules::audit::migrations(&Env::project_kind()),
                        &TST_V1,
                    ],
                )
                .expect("打开");
                for i in 0..15 {
                    add(&db, &format!("w{worker}-{i:02}"));
                }
            });
        }
    });
    let db = env.open_project();
    assert_eq!(count(&db, "tst_note"), 60);
    assert_eq!(events_of(&db, "note_add").len(), 60, "每次写入一条事件");
    let mut hlcs: Vec<i64> = note_hlcs(&db).into_iter().map(|(_, hlc)| hlc).collect();
    hlcs.sort_unstable();
    hlcs.dedup();
    assert_eq!(hlcs.len(), 60, "4 个并发写者共 60 个写事务，HLC 两两不同");
    assert!(matches!(
        verify_chain(&db).unwrap(),
        ChainVerdict::Intact { events: 64, .. }
    ));
}

#[test]
fn arc_009_a_rolled_back_transaction_leaves_no_rows_and_later_hlcs_stay_greater() {
    // 被回滚的业务事务本身不持久化任何东西（连 HLC 也不写回）；失败事件是另一个写事务，它自己取一个新的 HLC
    // 并写回——所以持久化的值只因为失败事件那一个事务前进，之后的写入仍然严格更大
    let env = Env::new();
    let db = env.open_project();
    add(&db, "ok");
    let before = persisted(&db);
    let mut failed_hlc = 0;
    let result = db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
        failed_hlc = tx.hlc_packed();
        insert_note(tx, "bad", "x")?;
        Err::<(), _>(TestError::Rule("失败"))
    });
    assert!(result.is_err());
    assert_eq!(count(&db, "tst_note"), 1, "被回滚的业务事务没有留下行");
    assert!(failed_hlc > before, "失败的事务取到的 HLC 也是递增的");
    let after_failure = persisted(&db);
    assert!(
        after_failure > failed_hlc,
        "失败事件的事务另取一个更大的 HLC：{after_failure} > {failed_hlc}"
    );

    add(&db, "after");
    let hlcs = note_hlcs(&db);
    let after = hlcs.iter().find(|(id, _)| id == "after").unwrap().1;
    assert!(after > after_failure, "之后的写入仍然严格递增");
    assert_eq!(persisted(&db), after);
}
