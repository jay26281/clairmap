//! 数据库忙（NFR-005、ING-012；设计 6.5、6.8、6.9）：另一个进程长时间占着项目库的写锁时，导入不放弃。
//!
//! - `retry_busy` 本身：成功、立即返回别的错误、期限到了返回 `db_busy`、等待期间发进度、抖动在范围内；
//! - 错误分类：`DbError::Busy` 在 `IngestError` 与 `NoteError` 里都是 `db_busy`，写通道真正返回的“等不到写锁”也是；
//! - 集成：用另一个连接在写事务里占住写锁（持锁时长超过项目库的 `busy_timeout`），证明组提交、开批次的第一个事务、
//!   收尾的两个事务（重算计数置 `done`、长操作 `done` 事件）都会等到锁释放后成功，等待期间照常发进度；
//!   期限（测试里缩短）到了得到 `db_busy`，批次留在可续状态，重跑同一条命令即续导。
//!
//! 占锁的办法：在 `TestProject` 自己的会话上开一个写事务，闭包里睡 `hold`；导入跑在另一个短 `busy_timeout` 的会话上，
//! 在注入点（故障计划里的钩子）与占锁线程握手，保证导入写库时锁一定被占着，不靠睡眠碰运气。

use std::cell::Cell;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::ingest::codes;

use super::fixture::Tree;
use super::pipeline::{import, request_for};
use crate::infra::db::{DbError, OpSpec, SqlError, WriteError};
use crate::modules::audit::{ChainVerdict, list_events, verify_chain};
use crate::modules::ingest::pipeline::{BusyPolicy, jittered, retry_busy};
use crate::modules::ingest::test_support::TestProject;
use crate::modules::ingest::{Effect, Fault, FaultPlan, ImportOutcome, IngestError, run_import};
use crate::modules::note::NoteError;
use crate::modules::project::open_session_for_write_with_busy_timeout;

fn busy_error() -> IngestError {
    IngestError::Db(DbError::Busy {
        path: "project.db".into(),
    })
}

// ---------------------------------------------------------------------------------------------
// retry_busy 本身
// ---------------------------------------------------------------------------------------------

// REQ: NFR-005
#[test]
fn nfr_005_retry_busy_retries_until_the_attempt_succeeds_and_reports_each_wait() {
    let policy = BusyPolicy {
        deadline: Duration::from_secs(30),
        start_ms: 2,
        cap_ms: 4,
    };
    let (calls, waits) = (Cell::new(0), Cell::new(0));
    let result = retry_busy(
        policy,
        Path::new("project.db"),
        || {
            calls.set(calls.get() + 1);
            if calls.get() < 5 {
                Err(busy_error())
            } else {
                Ok(7)
            }
        },
        || waits.set(waits.get() + 1),
    );
    assert_eq!(result.expect("最终成功"), 7);
    assert_eq!(calls.get(), 5);
    assert_eq!(
        waits.get(),
        4,
        "每次忙之后等待一段（几毫秒的一段只发一次进度）"
    );
}

// REQ: NFR-005
#[test]
fn nfr_005_retry_busy_returns_other_errors_at_once_without_waiting() {
    let policy = BusyPolicy::DEFAULT;
    let (calls, waits) = (Cell::new(0), Cell::new(0));
    let result: Result<(), IngestError> = retry_busy(
        policy,
        Path::new("project.db"),
        || {
            calls.set(calls.get() + 1);
            Err(IngestError::Conflict {
                reason: "不是数据库忙",
            })
        },
        || waits.set(waits.get() + 1),
    );
    assert!(matches!(result, Err(IngestError::Conflict { .. })));
    assert_eq!((calls.get(), waits.get()), (1, 0));
}

// REQ: NFR-005
#[test]
fn nfr_005_retry_busy_gives_up_at_the_deadline_with_db_busy() {
    let policy = BusyPolicy {
        deadline: Duration::from_millis(60),
        start_ms: 5,
        cap_ms: 10,
    };
    let calls = Cell::new(0);
    let started = Instant::now();
    let result: Result<(), IngestError> = retry_busy(
        policy,
        Path::new("project.db"),
        || {
            calls.set(calls.get() + 1);
            Err(busy_error())
        },
        || {},
    );
    let elapsed = started.elapsed();
    let error = result.expect_err("期限到了仍然忙");
    assert_eq!(error.class(), "db_busy");
    assert!(matches!(error, IngestError::Db(DbError::Busy { .. })));
    assert!(calls.get() >= 3, "期限之内持续重试：{} 次", calls.get());
    assert!(
        elapsed >= Duration::from_millis(60) && elapsed < Duration::from_secs(5),
        "{elapsed:?}"
    );
}

// REQ: NFR-005
#[test]
fn nfr_005_retry_busy_emits_progress_while_it_waits_in_slices() {
    // 一次等待比进度间隔（250 毫秒）长时，等待期间不止发一次进度。
    let policy = BusyPolicy {
        deadline: Duration::from_secs(10),
        start_ms: 800,
        cap_ms: 800,
    };
    let (calls, waits) = (Cell::new(0), Cell::new(0));
    let started = Instant::now();
    retry_busy(
        policy,
        Path::new("project.db"),
        || {
            calls.set(calls.get() + 1);
            if calls.get() < 2 {
                Err(busy_error())
            } else {
                Ok(())
            }
        },
        || waits.set(waits.get() + 1),
    )
    .expect("第二次成功");
    // 抖动让等待落在 400–800 毫秒之间：至少两个片（250 毫秒一片）。
    assert!(
        waits.get() >= 2,
        "{} 次进度，耗时 {:?}",
        waits.get(),
        started.elapsed()
    );
}

// REQ: NFR-005
#[test]
fn nfr_005_the_backoff_jitter_stays_within_half_to_full_step() {
    for step in [1u64, 2, 3, 50, 1000] {
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..300 {
            let wait = jittered(step);
            let millis = u64::try_from(wait.as_millis()).expect("毫秒");
            assert!(
                millis >= (step / 2).max(1) && millis <= step,
                "step={step} wait={millis}"
            );
            seen.insert(millis);
            thread::sleep(Duration::from_micros(300));
        }
        if step >= 50 {
            assert!(
                seen.len() > 3,
                "step={step}：抖动应当有变化，只见到 {seen:?}"
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 错误分类：数据库忙在导入与随手记里都是 db_busy
// ---------------------------------------------------------------------------------------------

// REQ: NFR-005
#[test]
fn nfr_005_a_busy_database_is_classified_db_busy_for_imports_and_notes() {
    let busy = || DbError::Busy {
        path: "project.db".into(),
    };
    assert_eq!(IngestError::from(busy()).class(), "db_busy");
    assert_eq!(
        IngestError::from(WriteError::<IngestError>::Db(busy())).class(),
        "db_busy"
    );
    assert_eq!(
        NoteError::from(WriteError::<NoteError>::Db(busy())).class(),
        "db_busy"
    );
    // 同一层里别的数据库错误不是 db_busy。
    assert_eq!(
        IngestError::from(WriteError::<IngestError>::Db(DbError::OpConflict)).class(),
        "op_conflict"
    );
    assert_eq!(
        IngestError::from(DbError::InvalidOptions("x")).class(),
        "db_error"
    );
    // 对象存储自己的读写错误是 storage_io，不再混在 io_error 里。
    let storage = crate::infra::vault::VaultError::Io {
        kind: std::io::ErrorKind::PermissionDenied,
        os_code: Some(5),
    };
    assert_eq!(IngestError::Vault(storage).class(), "storage_io");
}

// ---------------------------------------------------------------------------------------------
// 集成：占住写锁
// ---------------------------------------------------------------------------------------------

/// 项目库的 `busy_timeout`：短，让每次尝试很快返回忙。
const SHORT: Duration = Duration::from_millis(100);

/// 一次占锁实验的结果。
struct Held {
    /// 导入的结果。
    result: Result<ImportOutcome, IngestError>,
    /// 占锁线程取得写锁的时刻。
    locked_at: Instant,
    /// 导入返回的时刻。
    returned_at: Instant,
    /// 占锁时长。
    hold: Duration,
    /// 导入期间收到的进度事件的时刻。
    progress: Vec<Instant>,
}

impl Held {
    /// 导入在写锁被释放之前就返回了。
    fn returned_before_release(&self) -> bool {
        self.returned_at.duration_since(self.locked_at) < self.hold
    }

    /// 占锁期间收到的进度事件数。
    fn progress_while_held(&self) -> usize {
        let release = self.locked_at + self.hold;
        self.progress
            .iter()
            .filter(|at| **at >= self.locked_at && **at < release)
            .count()
    }
}

/// 10 个互不相同的小文件。
fn small_tree() -> Tree {
    let tree = Tree::new();
    for index in 0..10 {
        tree.write(
            &format!("d{}/file-{index:02}.txt", index % 3),
            format!("busy test content {index}").as_bytes(),
        );
    }
    tree
}

/// 在注入点 `point`（一次性）让占锁线程取得项目库的写锁并占 `hold`，导入在锁被占着时继续往下写。
/// 导入跑在 `SHORT` 的会话上，策略用 `policy`。返回导入的结果与时间线；返回前占锁线程已结束，
/// 并把项目留给调用方继续检查（`project`、`tree`）。
fn import_while_locked(
    project: &TestProject,
    tree: &Tree,
    point: Fault,
    hold: Duration,
    policy: (Duration, u64, u64),
) -> Held {
    let session = open_session_for_write_with_busy_timeout(
        &project.runtime.project_env(),
        &project.project_id,
        SHORT,
    )
    .expect("短等待的会话");

    let (take_tx, take_rx) = mpsc::channel::<()>();
    let (locked_tx, locked_rx) = mpsc::channel::<Instant>();
    let take_tx = Mutex::new(take_tx);
    let locked_rx = Mutex::new(locked_rx);
    let fired = AtomicBool::new(false);
    let plan = FaultPlan::new(move |at| {
        if at == point && !fired.swap(true, Ordering::SeqCst) {
            take_tx
                .lock()
                .expect("通道")
                .send(())
                .expect("通知占锁线程");
            // 握手：占锁线程已经取得写锁，导入才继续往下写库。
            let locked = locked_rx
                .lock()
                .expect("通道")
                .recv_timeout(Duration::from_secs(30))
                .expect("占锁线程取得写锁");
            let _ = locked;
        }
        Effect::Continue
    })
    .with_groups(4, 60_000)
    .with_busy(policy.0, policy.1, policy.2);
    let mut request = request_for(&[tree.plain()]);
    request.fault = Some(plan.shared());

    let progress = Mutex::new(Vec::new());
    let db = &project.session.db;
    thread::scope(|scope| {
        let holder = scope.spawn(move || {
            take_rx.recv().expect("要占锁");
            let mut locked_at = None;
            db.write(
                OpSpec::new(AuditAction::NoteAdd, Via::Cli),
                |_tx| -> Result<(), SqlError> {
                    let now = Instant::now();
                    locked_at = Some(now);
                    locked_tx.send(now).expect("通知已取得写锁");
                    thread::sleep(hold);
                    Ok(())
                },
            )
            .expect("占锁的写入");
            locked_at.expect("取得过写锁")
        });
        let result = run_import(&session, &request, &|_| {
            progress.lock().expect("进度").push(Instant::now());
        });
        let returned_at = Instant::now();
        let locked_at = holder.join().expect("占锁线程");
        Held {
            result,
            locked_at,
            returned_at,
            hold,
            progress: progress.into_inner().expect("进度"),
        }
    })
}

/// 导入完成之后的共同检查：10 个文件都新增，审计链完整，每个 begin 恰好一个 done。
fn assert_complete(project: &TestProject, held: &Held) {
    let outcome = held
        .result
        .as_ref()
        .unwrap_or_else(|error| panic!("占锁释放之后应当成功：{error}（类别 {})", error.class()));
    assert_eq!(outcome.report.counts.imported, 10);
    assert_eq!(outcome.report.counts.failed, 0);
    assert_eq!(outcome.report.batch.state, codes::state::DONE);
    assert!(matches!(
        verify_chain(&project.session.db).expect("校验链"),
        ChainVerdict::Intact { .. }
    ));
    let events = list_events(&project.session.db).expect("事件");
    let phase_count = |phase: &str| {
        events
            .iter()
            .filter(|event| event.action == "import")
            .filter(|event| {
                event
                    .detail
                    .as_ref()
                    .is_some_and(|detail| detail["phase"] == phase)
            })
            .count()
    };
    assert_eq!(phase_count("begin"), 1);
    assert_eq!(phase_count("done"), 1, "一个长操作只记一次 done");
    assert_eq!(phase_count("failed"), 0);
}

/// 占锁时长。下面四个用例要求占锁期间至少收到 3 次进度事件（等待期间照常发进度）。余量的算法：导入每轮重试先在
/// SQLite 里等满 `SHORT`（约 100 毫秒）才返回忙，再按 `PATIENT` 退避 5–50 毫秒（每次退避发一次进度），一轮一次进度；
/// 正常情况下 1200 毫秒内有 5 到 8 次，但满负载的开发机上出现过只收到 2 次而失败。占锁 3000 毫秒，门槛仍是 3 次：
/// 按正常速率约 12 到 20 次；出现过的最慢情形约为正常速率的四成，3000 毫秒内仍有 5 次左右。
const HOLD: Duration = Duration::from_millis(3000);
const PATIENT: (Duration, u64, u64) = (Duration::from_secs(60), 10, 50);

// REQ: NFR-005
#[test]
fn nfr_005_a_group_commit_waits_for_the_write_lock_and_keeps_reporting_progress() {
    let project = TestProject::new();
    let tree = small_tree();
    let held = import_while_locked(
        &project,
        &tree,
        Fault::BeforeGroup { group: 0 },
        HOLD,
        PATIENT,
    );
    assert!(
        !held.returned_before_release(),
        "写锁释放之前组提交写不进去，导入不能先返回"
    );
    assert!(
        held.progress_while_held() >= 3,
        "等待期间照常发进度事件：只收到 {} 个",
        held.progress_while_held()
    );
    assert_complete(&project, &held);
}

// REQ: NFR-005
#[test]
fn nfr_005_the_first_batch_transaction_waits_for_the_write_lock() {
    // 开批次：登记长操作的事务（`begin_op`）拿不到写锁，同样重试到锁释放。
    let project = TestProject::new();
    let tree = small_tree();
    let held = import_while_locked(&project, &tree, Fault::BeforeBegin, HOLD, PATIENT);
    assert!(!held.returned_before_release());
    assert!(
        held.progress_while_held() >= 3,
        "{}",
        held.progress_while_held()
    );
    assert_complete(&project, &held);
    let outcome = held.result.as_ref().expect("成功");
    assert_eq!(outcome.report.batch.runs, 1);
    assert!(!outcome.report.resumed);
}

// REQ: NFR-005
#[test]
fn nfr_005_finishing_the_batch_waits_for_the_write_lock() {
    // 收尾：重算计数置 done 的事务拿不到写锁，重试到锁释放。
    let project = TestProject::new();
    let tree = small_tree();
    let held = import_while_locked(&project, &tree, Fault::BeforeDone, HOLD, PATIENT);
    assert!(!held.returned_before_release());
    assert!(
        held.progress_while_held() >= 3,
        "{}",
        held.progress_while_held()
    );
    assert_complete(&project, &held);
}

// REQ: NFR-005
#[test]
fn nfr_005_closing_the_long_operation_waits_for_the_write_lock() {
    // 长操作的 done 事件：批次行已经置 done，`OpHandle::finish` 的事务拿不到写锁，重试到锁释放，且只记一次 done。
    let project = TestProject::new();
    let tree = small_tree();
    let held = import_while_locked(&project, &tree, Fault::AfterDone, HOLD, PATIENT);
    assert!(!held.returned_before_release());
    assert!(
        held.progress_while_held() >= 3,
        "{}",
        held.progress_while_held()
    );
    assert_complete(&project, &held);
}

// REQ: NFR-005
#[test]
fn nfr_005_after_the_deadline_the_import_aborts_with_db_busy_and_resumes_on_rerun() {
    let project = TestProject::new();
    let tree = small_tree();
    // 期限 400 毫秒、占锁 3 秒：导入在锁释放之前就放弃。
    let held = import_while_locked(
        &project,
        &tree,
        Fault::BeforeGroup { group: 0 },
        Duration::from_secs(3),
        (Duration::from_millis(400), 10, 50),
    );
    let error = held.result.as_ref().expect_err("期限到了仍然忙");
    assert_eq!(error.class(), "db_busy");
    assert!(
        matches!(error, IngestError::Db(DbError::Busy { .. })),
        "{error:?}"
    );
    assert!(
        held.returned_before_release(),
        "到期就放弃，不陪占锁的那一方等完"
    );

    // 批次留在可续状态：重新打开项目库（启动恢复补记 interrupted），重跑同一条命令即续导。
    let second = project.open_session();
    let report = import(&second, &request_for(&[tree.plain()])).report;
    assert!(report.resumed, "续导了被放弃的批次");
    assert_eq!(report.counts.imported, 10);
    assert_eq!(report.counts.failed, 0);
    assert_eq!(report.batch.state, codes::state::DONE);
    assert!(matches!(
        verify_chain(&second.db).expect("校验链"),
        ChainVerdict::Intact { .. }
    ));
}

// REQ: NFR-005
#[test]
fn nfr_005_the_write_path_reports_busy_as_db_busy_not_as_a_database_fault() {
    // 写通道真正返回的“等不到写锁”：DbError::Busy，导入与随手记的错误类别都是 db_busy。
    let project = TestProject::new();
    let session = open_session_for_write_with_busy_timeout(
        &project.runtime.project_env(),
        &project.project_id,
        SHORT,
    )
    .expect("短等待的会话");
    let (locked_tx, locked_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let db = &project.session.db;
    let blocked = thread::scope(|scope| {
        let holder = scope.spawn(move || {
            db.write(
                OpSpec::new(AuditAction::NoteAdd, Via::Cli),
                |_tx| -> Result<(), SqlError> {
                    locked_tx.send(()).expect("通知");
                    let _ = release_rx.recv_timeout(Duration::from_secs(30));
                    Ok(())
                },
            )
            .expect("占锁");
        });
        locked_rx.recv().expect("已占锁");
        let blocked = session.db.write(
            OpSpec::new(AuditAction::NoteAdd, Via::Cli),
            |_tx| -> Result<(), IngestError> { Ok(()) },
        );
        release_tx.send(()).expect("放锁");
        holder.join().expect("占锁线程");
        blocked
    });
    let error = blocked.expect_err("写不进去");
    assert!(
        matches!(error, WriteError::Db(DbError::Busy { .. })),
        "{error:?}"
    );
    assert_eq!(IngestError::from(error).class(), "db_busy");
}
