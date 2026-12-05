//! 互斥的长操作与存活判断（LOG-001、LOG-003、NFR-005；ING-012）：`OpSpec::exclusive`、`Db::live_op_targets`、
//! `project_has_live_ops`。
//!
//! 线程测试覆盖同一进程里的多个连接；两个真正的子进程（当前测试可执行文件自己，沿用 `cross_process.rs` 的入口模式）
//! 覆盖进程之间的锁文件：父测试用 `--exact` 只运行下面的 [`log_001_exclusive_child_entry`]，
//! 并通过 stdin / stdout 的几行握手让两个子进程同时开始、赢家持有操作直到父测试放行。

use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Barrier};
use std::time::Duration;

use clairmap_contracts::audit::{AuditAction, Via};

use super::*;
use crate::infra::db::{OpHandle, project_has_live_ops};
use crate::modules::audit::{ChainVerdict, details, verify_chain};

const ROLE: &str = "CLAIRMAP_DB_EXCL_ROLE";
const DIR: &str = "CLAIRMAP_DB_EXCL_DIR";
const ARG: &str = "CLAIRMAP_DB_EXCL_TARGET";
const CHILD_TEST: &str = "infra::db::tests::exclusive::log_001_exclusive_child_entry";

fn exclusive(target: &str) -> OpSpec {
    OpSpec::new(AuditAction::Import, Via::Cli)
        .target(target)
        .exclusive()
}

fn open_in(dir: &Path) -> Db {
    let mut opts = OpenOptions::new(Env::project_kind(), CLIENT);
    opts.busy_timeout = Duration::from_secs(30);
    Db::open(
        &dir.join("project.db"),
        &KEY,
        opts,
        Arc::new(SqlAuditor::new()),
        &[
            crate::modules::audit::migrations(&Env::project_kind()),
            &TST_V1,
        ],
    )
    .expect("打开库")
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

fn conflict_failures(db: &Db) -> usize {
    events_of(db, "import")
        .iter()
        .filter(|event| {
            event.outcome == "failure"
                && event
                    .detail
                    .as_ref()
                    .is_some_and(|detail| detail["error_class"] == "op_conflict")
        })
        .count()
}

fn lock_file_path(env: &Env, op_id: &str) -> PathBuf {
    env.path(&format!("project.db.op-{op_id}.lock"))
}

// ---- 子进程入口 ----

/// 子进程入口。普通的测试运行里没有角色环境变量，直接返回。
///
/// 握手（握手词以 `@@` 开头，其余输出忽略）：子进程打开库后写 `@@READY`，等父进程的 `GO`；
/// 收到后对 `target` 做互斥的 `begin_op`，写 `@@OK`（成功）或 `@@CONFLICT`（`OpConflict`）或 `@@ERROR`；
/// 成功的一方持有操作，直到收到 `DONE` 才收尾退出；失败的一方等 `DONE` 后退出。
#[test]
fn log_001_exclusive_child_entry() {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    assert_eq!(role, "begin_and_hold", "未知的子进程角色");
    let dir = PathBuf::from(std::env::var(DIR).expect("目录"));
    let target = std::env::var(ARG).expect("目标");
    let say = |token: &str| {
        println!("@@{token}");
        std::io::stdout().flush().expect("刷新标准输出");
    };
    let wait_for = |word: &str| {
        let mut line = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut line)
            .expect("读标准输入");
        assert_eq!(line.trim(), word, "父进程应发来 {word}");
    };

    let db = open_in(&dir);
    say("READY");
    wait_for("GO");
    match db.begin_op(exclusive(&target)) {
        Ok(handle) => {
            say("OK");
            wait_for("DONE");
            handle
                .finish(details::batch_counts(0, 0, 0))
                .expect("子进程：收尾");
        }
        Err(DbError::OpConflict) => {
            say("CONFLICT");
            wait_for("DONE");
        }
        Err(other) => {
            say("ERROR");
            eprintln!("子进程：begin_op 失败：{other}");
            wait_for("DONE");
        }
    }
}

struct Peer {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Peer {
    fn spawn(dir: &Path, target: &str) -> Self {
        let mut child = Command::new(std::env::current_exe().expect("测试可执行文件"))
            .args(["--exact", CHILD_TEST, "--test-threads=1", "--nocapture"])
            .env(ROLE, "begin_and_hold")
            .env(DIR, dir)
            .env(ARG, target)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("启动子进程");
        let stdin = child.stdin.take().expect("标准输入");
        let stdout = BufReader::new(child.stdout.take().expect("标准输出"));
        Self {
            child,
            stdin,
            stdout,
        }
    }

    /// 读到下一个 `@@` 开头的握手行，返回它的内容；子进程提前结束就报错。
    fn token(&mut self) -> String {
        loop {
            let mut line = String::new();
            let read = self.stdout.read_line(&mut line).expect("读子进程输出");
            assert!(read > 0, "子进程在握手完成前结束了");
            // 测试框架在 `--nocapture` 下会在同一行先写测试名，所以握手词不一定在行首
            if let Some((_, token)) = line.trim().split_once("@@") {
                return token.to_string();
            }
        }
    }

    fn send(&mut self, word: &str) {
        writeln!(self.stdin, "{word}").expect("写子进程标准输入");
        self.stdin.flush().expect("刷新");
    }

    /// 关闭子进程的标准输入、等它结束；子进程失败则带上它的 stderr 报错。
    fn finish(self) {
        let Peer {
            mut child, stdin, ..
        } = self;
        drop(stdin);
        let status = child.wait().expect("等待子进程");
        let mut stderr = String::new();
        if let Some(mut pipe) = child.stderr.take() {
            std::io::Read::read_to_string(&mut pipe, &mut stderr).expect("读 stderr");
        }
        assert!(status.success(), "子进程失败：{stderr}");
    }
}

// ---- 同一进程内 ----

#[test]
fn log_001_exclusive_begin_op_refuses_a_second_live_operation_on_the_same_target() {
    let env = Env::new();
    let db = env.open_project();
    let before = events(&db).len();

    let first = db.begin_op(exclusive("batch-a")).expect("第一个成功");
    let second = db.begin_op(exclusive("batch-a"));
    assert!(
        matches!(second, Err(DbError::OpConflict)),
        "同动作同目标已有存活的操作：{}",
        second.err().map(|e| e.to_string()).unwrap_or_default()
    );
    assert_eq!(open_op_count(&db), 1, "失败的一方没有登记");
    assert_eq!(
        lock_files(env.dir.path()).len(),
        1,
        "失败的一方的锁文件已清理"
    );
    // 失败按事件记账：begin 之后多一条 failure，error_class 是 op_conflict，没有登记的 op_id 也不会被恢复
    let all = events(&db);
    assert_eq!(all.len(), before + 2, "begin 与被拒绝的 begin");
    assert_eq!(conflict_failures(&db), 1);
    let refused = all.last().expect("事件");
    assert_eq!(refused.action, "import");
    assert_eq!(refused.outcome, "failure");
    assert_eq!(refused.target.as_deref(), Some("batch-a"));
    assert_eq!(refused.detail.as_ref().expect("detail")["phase"], "failed");

    // 互斥只针对同动作、同目标，且只对声明了 exclusive 的操作
    let other_target = db.begin_op(exclusive("batch-b")).expect("不同目标可以并行");
    let other_action = db
        .begin_op(
            OpSpec::new(AuditAction::NoteAdd, Via::Cli)
                .target("batch-a")
                .exclusive(),
        )
        .expect("不同动作不互斥");
    let not_exclusive = db
        .begin_op(OpSpec::new(AuditAction::Import, Via::Cli).target("batch-a"))
        .expect("没声明 exclusive 的操作不检查（也不被检查）");
    assert_eq!(open_op_count(&db), 4);
    drop((other_target, other_action, not_exclusive));

    // 缺少 target 的互斥操作是用法错误，不取锁、不登记
    let ops_before = open_op_count(&db);
    let no_target = db.begin_op(OpSpec::new(AuditAction::Import, Via::Cli).exclusive());
    assert!(matches!(no_target, Err(DbError::InvalidOptions(_))));
    assert_eq!(open_op_count(&db), ops_before);

    // 第一个收尾之后，同一目标又可以开始
    first.finish(details::batch_counts(0, 0, 0)).expect("收尾");
    let again = db.begin_op(exclusive("batch-a")).expect("收尾后可以再开始");
    again.finish(details::batch_counts(0, 0, 0)).expect("收尾");
    intact(&db);
}

/// 两个线程同时对同一目标互斥地 `begin_op`：恰有一个成功。`dbs` 为一个或两个库句柄。
fn race_for(target: &str, dbs: [&Db; 2]) -> (usize, usize) {
    let barrier = Barrier::new(2);
    let results: Vec<Result<OpHandle<'_>, DbError>> = std::thread::scope(|scope| {
        let handles: Vec<_> = dbs
            .into_iter()
            .map(|db| {
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    db.begin_op(exclusive(target))
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("线程正常结束"))
            .collect()
    });
    let winners = results.iter().filter(|r| r.is_ok()).count();
    let conflicts = results
        .iter()
        .filter(|r| matches!(r, Err(DbError::OpConflict)))
        .count();
    for handle in results.into_iter().flatten() {
        handle
            .finish(details::batch_counts(0, 0, 0))
            .expect("赢家收尾");
    }
    (winners, conflicts)
}

#[test]
fn log_001_two_threads_beginning_the_same_target_exclusively_have_exactly_one_winner() {
    // 两个线程共用一个库句柄（写入串行）
    let env = Env::new();
    let db = env.open_project();
    for round in 0..15 {
        let (winners, conflicts) = race_for(&format!("batch-shared-{round}"), [&db, &db]);
        assert_eq!((winners, conflicts), (1, 1), "第 {round} 轮");
    }
    assert_eq!(open_op_count(&db), 0);
    intact(&db);

    // 两个线程各有自己的库句柄与连接（与两个进程各开一次库相同）
    let (a, b) = (env.open_project(), env.open_project());
    for round in 0..15 {
        let (winners, conflicts) = race_for(&format!("batch-own-{round}"), [&a, &b]);
        assert_eq!((winners, conflicts), (1, 1), "第 {round} 轮");
    }
    assert_eq!(open_op_count(&a), 0);
    assert_eq!(
        conflict_failures(&a),
        30,
        "每个失败的一方记一条 op_conflict"
    );
    assert!(lock_files(env.dir.path()).is_empty());
    intact(&a);
}

#[test]
fn log_001_two_processes_beginning_the_same_target_exclusively_have_exactly_one_winner() {
    let env = Env::new();
    drop(env.open_project()); // 先建好库，子进程只做打开与 begin_op
    let target = "batch-procs";
    let mut peers = [
        Peer::spawn(env.dir.path(), target),
        Peer::spawn(env.dir.path(), target),
    ];
    for peer in &mut peers {
        assert_eq!(peer.token(), "READY");
    }
    // 两个子进程都已打开库；同时放行
    for peer in &mut peers {
        peer.send("GO");
    }
    let mut results: Vec<String> = peers.iter_mut().map(Peer::token).collect();
    results.sort();
    assert_eq!(results, ["CONFLICT", "OK"], "恰有一个进程成功");

    // 赢家仍持有操作：本进程也看得到“存活”，并且同样被挡住
    let db = env.open_project();
    assert_eq!(
        db.live_op_targets(AuditAction::Import).expect("存活集合"),
        BTreeSet::from([target.to_string()])
    );
    assert!(matches!(
        db.begin_op(exclusive(target)),
        Err(DbError::OpConflict)
    ));
    assert!(project_has_live_ops(db.path()).expect("探测"));

    for peer in &mut peers {
        peer.send("DONE");
    }
    for peer in peers {
        peer.finish();
    }
    assert_eq!(open_op_count(&db), 0);
    assert!(lock_files(env.dir.path()).is_empty());
    assert!(
        db.live_op_targets(AuditAction::Import)
            .expect("存活集合")
            .is_empty()
    );
    assert!(!project_has_live_ops(db.path()).expect("探测"));
    // 一个 begin、一个 done；输家与本进程的两次被拒绝各记 op_conflict
    let imports = events_of(&db, "import");
    assert_eq!(
        imports.iter().filter(|e| e.outcome == "success").count(),
        2,
        "赢家的 begin 与 done"
    );
    assert_eq!(conflict_failures(&db), 2);
    intact(&db);
}

#[test]
fn log_001_a_crashed_operation_does_not_block_a_new_exclusive_operation_on_its_target() {
    let env = Env::new();
    let db = env.open_project();
    let crashed = db.begin_op(exclusive("batch-c")).expect("开始");
    crashed.simulate_crash(); // 登记与锁文件留着，锁已释放
    assert_eq!(open_op_count(&db), 1);

    // 登记存在但无人持有：不算存活，新的互斥操作不被它挡住
    let resumed = db
        .begin_op(exclusive("batch-c"))
        .expect("崩溃遗留的登记不挡路");
    assert_eq!(open_op_count(&db), 2, "遗留的登记等重新打开库时补记");
    assert_eq!(
        db.live_op_targets(AuditAction::Import).expect("存活集合"),
        BTreeSet::from(["batch-c".to_string()]),
        "只有新的这个是存活的"
    );
    resumed
        .finish(details::batch_counts(0, 0, 0))
        .expect("收尾");
    drop(db);

    // 重新打开：启动恢复给遗留的登记补记 interrupted，存活集合为空
    let db = env.open_project();
    assert_eq!(open_op_count(&db), 0);
    let interrupted: Vec<_> = events_of(&db, "import")
        .into_iter()
        .filter(|e| {
            e.detail
                .as_ref()
                .is_some_and(|d| d["error_class"] == "interrupted")
        })
        .collect();
    assert_eq!(interrupted.len(), 1);
    assert!(
        db.live_op_targets(AuditAction::Import)
            .expect("存活集合")
            .is_empty()
    );
    intact(&db);
}

#[test]
fn log_001_an_unreadable_peer_lock_fails_the_exclusive_begin_instead_of_guessing() {
    let env = Env::new();
    let db = env.open_project();
    let crashed = db.begin_op(exclusive("batch-u")).expect("开始");
    let lock = lock_file_path(&env, crashed.id());
    crashed.simulate_crash();
    // 同名目录代替锁文件：以写方式打开任何平台都失败，而且不是“不存在”
    fs::remove_file(&lock).expect("删锁文件");
    fs::create_dir(&lock).expect("换成同名目录");

    let result = db.begin_op(exclusive("batch-u"));
    assert!(
        matches!(result, Err(DbError::Io { .. })),
        "无法判断对方是否存活：不开始，也不当作没有冲突"
    );
    assert!(matches!(
        db.live_op_targets(AuditAction::Import),
        Err(DbError::Io { .. })
    ));
    assert_eq!(open_op_count(&db), 1, "没有新的登记");
    let failures: Vec<_> = events_of(&db, "import")
        .into_iter()
        .filter(|e| {
            e.detail
                .as_ref()
                .is_some_and(|d| d["error_class"] == "op_lock_unreadable")
        })
        .collect();
    assert_eq!(failures.len(), 1);

    fs::remove_dir(&lock).expect("拿掉目录");
    let ok = db
        .begin_op(exclusive("batch-u"))
        .expect("问题消除后可以开始");
    ok.finish(details::batch_counts(0, 0, 0)).expect("收尾");
    intact(&db);
}

// ---- 存活判断 ----

#[test]
fn nfr_005_live_op_targets_distinguishes_registered_finished_and_crashed_operations() {
    let env = Env::new();
    let db = env.open_project();
    let live = |db: &Db| db.live_op_targets(AuditAction::Import).expect("存活集合");
    assert!(live(&db).is_empty());

    // 登记中：存活
    let a = db.begin_op(exclusive("batch-1")).expect("开始");
    let b = db
        .begin_op(OpSpec::new(AuditAction::Import, Via::Cli).target("batch-2"))
        .expect("开始");
    let other_action = db
        .begin_op(OpSpec::new(AuditAction::NoteAdd, Via::Cli).target("note-1"))
        .expect("开始");
    let no_target = db
        .begin_op(OpSpec::new(AuditAction::Import, Via::Cli))
        .expect("开始");
    assert_eq!(
        live(&db),
        BTreeSet::from(["batch-1".to_string(), "batch-2".to_string()]),
        "只含同动作、有目标的存活操作"
    );
    assert_eq!(
        db.live_op_targets(AuditAction::NoteAdd).expect("存活集合"),
        BTreeSet::from(["note-1".to_string()])
    );

    // 已收尾：不再存活
    a.finish(details::batch_counts(0, 0, 0)).expect("收尾");
    assert_eq!(live(&db), BTreeSet::from(["batch-2".to_string()]));

    // 崩溃：登记仍在（open_op_count），锁已释放，不算存活
    b.simulate_crash();
    assert_eq!(open_op_count(&db), 3, "崩溃的、另一个动作的、无目标的");
    assert!(live(&db).is_empty());

    // 失败收尾也不再存活
    other_action.abort("x").expect("失败收尾");
    drop(no_target);
    drop(db);

    // 崩溃恢复之后：登记被收尾，仍然没有存活的
    let db = env.open_project();
    assert_eq!(open_op_count(&db), 0);
    assert!(live(&db).is_empty());
    assert!(lock_files(env.dir.path()).is_empty());
    intact(&db);
}

#[test]
fn nfr_005_project_has_live_ops_probes_lock_files_without_opening_the_database() {
    let env = Env::new();
    let db_path = env.path("project.db");
    // 库文件根本不存在：没有锁文件，没有存活的操作；目录不存在也一样
    assert!(!project_has_live_ops(&db_path).expect("探测"));
    assert!(!project_has_live_ops(&env.path("missing").join("project.db")).expect("探测"));

    // 伪造的锁文件：被持有算存活，释放后（文件还在）不算；整个过程没有打开任何库
    let fake = env.path("project.db.op-fake-id.lock");
    let holder = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&fake)
        .expect("建锁文件");
    holder.try_lock().expect("取锁");
    assert!(project_has_live_ops(&db_path).expect("探测"), "有人持有");
    assert!(!db_path.exists(), "探测没有创建库文件");
    // 别的库的锁、名称不合规的文件不算
    let other = env.path("global.db.op-another.lock");
    let other_holder = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&other)
        .expect("建锁文件");
    other_holder.try_lock().expect("取锁");
    drop(holder);
    assert!(
        !project_has_live_ops(&db_path).expect("探测"),
        "锁文件在但没人持有"
    );
    assert!(
        project_has_live_ops(&env.path("global.db")).expect("探测"),
        "按库文件名区分"
    );
    drop(other_holder);
    fs::write(env.path("project.db.op-.lock"), b"x").expect("写");
    fs::write(env.path("project.db.op-x.lock.bak"), b"x").expect("写");
    assert!(!project_has_live_ops(&db_path).expect("探测"));

    // 真实的长操作：开始后存活，收尾后不存活，崩溃遗留的锁文件不存活
    let db = env.open_project();
    let op = db.begin_op(exclusive("batch-p")).expect("开始");
    assert!(project_has_live_ops(db.path()).expect("探测"));
    op.finish(details::batch_counts(0, 0, 0)).expect("收尾");
    assert!(!project_has_live_ops(db.path()).expect("探测"));
    let crashed = db.begin_op(exclusive("batch-q")).expect("开始");
    let crashed_lock = lock_file_path(&env, crashed.id());
    crashed.simulate_crash();
    assert!(crashed_lock.exists(), "遗留的锁文件仍在");
    assert!(
        !project_has_live_ops(db.path()).expect("探测"),
        "崩溃遗留的不算存活"
    );

    // 读不了锁文件（同名目录）：无法判断，报错而不是猜
    let unreadable = env.path("project.db.op-unreadable.lock");
    fs::create_dir(&unreadable).expect("建同名目录");
    assert!(matches!(
        project_has_live_ops(db.path()),
        Err(DbError::Io { .. })
    ));
}
