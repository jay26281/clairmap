//! 跨进程：同一个库被多个独立进程同时打开、迁移、崩溃后恢复（ARC-005、LOG-003、NFR-005；DB-04、DB-11）。
//!
//! 线程里的并发测试（`migrate.rs`、`ops.rs`、`hlc.rs`）覆盖同一进程内的多个连接；这里用真正的子进程覆盖进程之间的
//! 文件锁（长操作的锁文件）、SQLite 的 WAL 锁与进程崩溃。子进程就是当前测试可执行文件自己：
//! 父测试用 `--exact` 只运行下面的 [`log_003_cross_process_child_entry`]，并用环境变量告诉它扮演什么角色。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use clairmap_contracts::audit::{AuditAction, Via};

use super::migrate::{FRESH_EVENTS, migration_events};
use super::*;
use crate::modules::audit::{ChainVerdict, verify_chain};

const ROLE: &str = "CLAIRMAP_DB_TEST_ROLE";
const DIR: &str = "CLAIRMAP_DB_TEST_DIR";
const ARG: &str = "CLAIRMAP_DB_TEST_ARG";
const CHILD_TEST: &str = "infra::db::tests::cross_process::log_003_cross_process_child_entry";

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
    .expect("子进程：打开库")
}

/// 子进程入口。普通的测试运行里没有角色环境变量，直接返回；只有父测试启动的子进程会真正做事。
#[test]
fn log_003_cross_process_child_entry() {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    let dir = PathBuf::from(std::env::var(DIR).expect("目录"));
    let arg = std::env::var(ARG).unwrap_or_default();
    match role.as_str() {
        // 打开库（顺带做迁移与启动恢复），写一条笔记后正常退出
        "write_note" => {
            let db = open_in(&dir);
            db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), |tx| {
                insert_note(tx, &arg, "x")?;
                Ok::<(), TestError>(())
            })
            .expect("子进程：写入");
        }
        // 开始一个长操作，写一个文档，然后在没有收尾的情况下直接结束进程（操作系统释放锁，不运行任何析构）
        "crash_in_operation" => {
            let db = open_in(&dir);
            let handle = db
                .begin_op(OpSpec::new(AuditAction::Import, Via::Cli).target("batch-x"))
                .expect("子进程：开始长操作");
            handle
                .write(|tx| {
                    insert_note(tx, &arg, "x")?;
                    Ok::<(), TestError>(())
                })
                .expect("子进程：写入");
            std::process::exit(0);
        }
        other => panic!("未知的子进程角色：{other}"),
    }
}

fn spawn_child(role: &str, dir: &Path, arg: &str) -> Child {
    Command::new(std::env::current_exe().expect("测试可执行文件"))
        .args(["--exact", CHILD_TEST, "--test-threads=1", "--nocapture"])
        .env(ROLE, role)
        .env(DIR, dir)
        .env(ARG, arg)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("启动子进程")
}

fn wait_success(child: Child, what: &str) {
    let output = child.wait_with_output().expect("等待子进程");
    assert!(
        output.status.success(),
        "{what} 失败：{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn lock_files(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".op-") && name.ends_with(".lock"))
        .collect()
}

#[test]
fn arc_005_processes_starting_together_apply_each_step_once() {
    // 三个进程同时第一次打开一个还不存在的库：建库、迁移、写入都只发生一次，没有重复的版本记录与事件
    let env = Env::new();
    let children: Vec<Child> = (0..3)
        .map(|i| spawn_child("write_note", env.dir.path(), &format!("note-{i}")))
        .collect();
    for (i, child) in children.into_iter().enumerate() {
        wait_success(child, &format!("子进程 {i}"));
    }
    let db = env.open_project();
    assert_eq!(count(&db, "tst_note"), 3, "每个进程各写了一条");
    assert_eq!(
        migration_events(&db).len() as u64,
        FRESH_EVENTS,
        "每一步迁移只有一条事件"
    );
    assert_eq!(count(&db, "sys_migration"), 4, "每个 (模块, 版本) 只有一行");
    assert!(matches!(
        verify_chain(&db).unwrap(),
        ChainVerdict::Intact { .. }
    ));
}

#[test]
fn log_003_a_crashed_process_is_recovered_exactly_once_by_processes_opening_together() {
    let env = Env::new();
    drop(env.open_project()); // 先建好库
    wait_success(
        spawn_child("crash_in_operation", env.dir.path(), "d1"),
        "崩溃的子进程",
    );
    assert_eq!(
        lock_files(env.dir.path()).len(),
        1,
        "进程结束时没有收尾：登记与锁文件都留着"
    );

    // 三个进程同时打开：都会做启动恢复，只有一个真正记账
    let children: Vec<Child> = (0..3)
        .map(|i| spawn_child("write_note", env.dir.path(), &format!("after-{i}")))
        .collect();
    for (i, child) in children.into_iter().enumerate() {
        wait_success(child, &format!("子进程 {i}"));
    }

    let db = env.open_project();
    let interrupted: Vec<_> = events_of(&db, "import")
        .into_iter()
        .filter(|event| event.outcome == "failure")
        .collect();
    assert_eq!(interrupted.len(), 1, "恰好补记一条：{interrupted:?}");
    assert_eq!(
        interrupted[0].detail.as_ref().unwrap()["error_class"],
        "interrupted"
    );
    assert_eq!(count(&db, "sys_open_op"), 0);
    assert!(lock_files(env.dir.path()).is_empty(), "锁文件被清理");
    assert_eq!(
        count(&db, "tst_note"),
        4,
        "崩溃前提交的文档保留，之后的写入也都成功"
    );
    assert!(matches!(
        verify_chain(&db).unwrap(),
        ChainVerdict::Intact { .. }
    ));
}

#[test]
fn log_003_an_operation_running_in_this_process_is_not_recovered_by_another_process() {
    let env = Env::new();
    let db = env.open_project();
    let handle = db
        .begin_op(OpSpec::new(AuditAction::Import, Via::Cli).target("batch-y"))
        .expect("开始长操作");
    let before = events(&db).len();

    // 另一个进程打开同一个库（做启动恢复）并写入：必须把本进程仍在运行的操作当作活着
    wait_success(
        spawn_child("write_note", env.dir.path(), "from-child"),
        "另一个进程",
    );
    assert_eq!(count(&db, "sys_open_op"), 1, "操作仍然登记着");
    assert!(
        events_of(&db, "import")
            .iter()
            .all(|event| event.outcome == "success"),
        "没有被误判为崩溃"
    );

    handle
        .write(|tx| {
            insert_note(tx, "late", "x")?;
            Ok::<(), TestError>(())
        })
        .expect("原操作继续写入");
    handle
        .finish(crate::modules::audit::details::batch_counts(1, 0, 0))
        .expect("正常收尾");
    let all = events(&db);
    assert_eq!(
        all.len(),
        before + 2,
        "另一个进程的一次写入，加上本操作的 done"
    );
    assert_eq!(count(&db, "sys_open_op"), 0);
    assert!(lock_files(env.dir.path()).is_empty());
}
