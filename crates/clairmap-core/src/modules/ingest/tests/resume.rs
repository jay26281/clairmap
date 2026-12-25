//! 批次选择、续导与收尾（设计 6.8）：ING-004、ING-012。
//!
//! 故障注入逐点的覆盖在 `fault.rs`；这里是续导的选择规则、进度事件、状态竞争与收尾重算计数。

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::ingest::codes;

use super::fault::assert_invariants;
use super::fixture::Tree;
use super::pipeline::{Snapshot, import, request_for, snapshot, try_import};
use crate::infra::db::OpSpec;
use crate::modules::audit::list_events;
use crate::modules::ingest::pipeline::Completed;
use crate::modules::ingest::resume::recompute;
use crate::modules::ingest::store::{self, StatusTotal};
use crate::modules::ingest::test_support::TestProject;
use crate::modules::ingest::walk::WalkSummary;
use crate::modules::ingest::{Effect, Fault, FaultPlan, IngestError, Phase, run_import};

/// 30 个文件（20 种内容），分在三个子目录里。
fn small_tree() -> Tree {
    let tree = Tree::new();
    for index in 0..30 {
        let content = format!("resume tree content {}", index % 20);
        tree.write(
            &format!("d{}/f{index:02}.txt", index % 3),
            content.as_bytes(),
        );
    }
    tree
}

fn crash_at(target: Fault) -> FaultPlan {
    let fired = AtomicBool::new(false);
    FaultPlan::new(move |point| {
        if point == target && !fired.swap(true, Ordering::SeqCst) {
            Effect::Crash
        } else {
            Effect::Continue
        }
    })
    .with_groups(8, 60_000)
}

fn clean(tree: &Tree) -> Snapshot {
    let project = TestProject::new();
    import(&project.session, &request_for(&[tree.plain()]));
    snapshot(&project.session)
}

fn batch_ids(session: &crate::modules::project::ProjectSession) -> Vec<String> {
    session
        .db
        .read(|view| store::batch_ids(view, None))
        .expect("批次")
}

// ---------- 已完成集合 ----------

// REQ: ING-012
#[test]
fn ing_012_the_completed_set_answers_by_key_and_excludes_the_items_to_redo() {
    let keys = [
        "0123456789abcdef0123456789abcdef",
        "ffffffffffffffffffffffffffffffff",
        "00000000000000000000000000000001",
    ];
    let parsed: Vec<u128> = keys
        .iter()
        .map(|key| Completed::parse_key(key).expect("32 位十六进制"))
        .collect();
    let redo: std::collections::HashSet<String> = [keys[1].to_string()].into_iter().collect();
    let completed = Completed::new(parsed, redo);
    assert!(completed.is_done(keys[0]));
    assert!(!completed.is_done(keys[1]), "要重做的不算已完成");
    assert!(completed.is_redo(keys[1]));
    assert!(completed.is_done(keys[2]));
    assert!(
        !completed.is_done("deadbeefdeadbeefdeadbeefdeadbeef"),
        "不在集合里"
    );
    assert!(!completed.is_done("not-a-key"), "不是键");
    assert_eq!(completed.confirmed(), 2);
    assert!(Completed::parse_key("abc").is_none());
    assert!(Completed::parse_key(&"g".repeat(32)).is_none());
    assert!(!Completed::none().is_done(keys[0]));
}

// ---------- 收尾重算计数 ----------

fn total(entry: &str, status: &str, count: u64, bytes: u64) -> StatusTotal {
    StatusTotal {
        entry: entry.to_string(),
        status: status.to_string(),
        count,
        bytes,
        restored: 0,
        unmarked: 0,
    }
}

// REQ: ING-004
#[test]
fn ing_004_recompute_derives_every_count_from_the_items_and_the_walk_summary() {
    let totals = [
        total(codes::entry::DIR, codes::status::FAILED, 1, 0),
        total(codes::entry::DIR, codes::status::SKIPPED, 3, 0),
        total(codes::entry::FILE, codes::status::DUPLICATE, 4, 400),
        total(codes::entry::FILE, codes::status::FAILED, 2, 0),
        total(codes::entry::FILE, codes::status::IMPORTED, 10, 1000),
        total(codes::entry::FILE, codes::status::SKIPPED, 5, 50),
        total(codes::entry::LINK, codes::status::SKIPPED, 2, 0),
    ];
    let summary = WalkSummary {
        files_seen: 0,
        dirs_skipped: 0,
        omitted_skipped_files: 7,
        omitted_skipped_dirs: 2,
        omitted_not_recursive_dirs: 1,
        too_many_files: false,
    };
    let counts = recompute(&totals, &summary, 6);
    assert_eq!(counts.imported, 10);
    assert_eq!(counts.duplicate, 4);
    assert_eq!(counts.bytes_new, 1000);
    assert_eq!(counts.bytes_dup, 400);
    assert_eq!(counts.failed, 3, "失败的文件加失败的目录");
    assert_eq!(
        counts.skipped,
        5 + 2 + 7,
        "文件与链接，加上超出持久化上限而只计数的"
    );
    assert_eq!(counts.dirs_skipped, 3 + 2);
    assert_eq!(counts.omitted_skipped, 7);
    assert_eq!(counts.files_seen, 10 + 4 + 14 + 3);
    assert_eq!(counts.repaired, 6, "对象重写数不能由条目推出，取已累计的值");
}

// ---------- 进度事件 ----------

// REQ: ING-012
#[test]
fn ing_012_a_resumed_run_announces_how_many_items_were_already_done() {
    let tree = small_tree();
    let project = TestProject::new();
    let first = project.open_session();
    let mut request = request_for(&[tree.plain()]);
    request.fault = Some(crash_at(Fault::AfterGroup { group: 1 }).shared());
    try_import(&first, &request).expect_err("注入的崩溃");
    drop(first);

    let second = project.open_session();
    let events = Mutex::new(Vec::new());
    let outcome = run_import(&second, &request_for(&[tree.plain()]), &|event| {
        events.lock().expect("锁").push(event);
    })
    .expect("续导");
    let events = events.into_inner().expect("锁");
    assert!(outcome.report.resumed);
    let resuming: Vec<_> = events
        .iter()
        .filter_map(|event| match event.phase {
            Phase::Resuming { done } => Some(done),
            _ => None,
        })
        .collect();
    assert_eq!(resuming, vec![16], "两组（每组 8 项）已经完成");
    // 没有重做已完成的条目：最终每个条目都被消化一次。
    assert_eq!(events.last().expect("事件").completed, 30);
    assert_invariants(&second);
}

// ---------- 选批次 ----------

// REQ: ING-012
#[test]
fn ing_012_resume_picks_the_most_recent_interrupted_batch_of_the_same_request() {
    let tree = small_tree();
    let project = TestProject::new();
    // 两个中断的批次：第二个用 --fresh 另起。
    let first = project.open_session();
    let mut request = request_for(&[tree.plain()]);
    request.fault = Some(crash_at(Fault::AfterGroup { group: 0 }).shared());
    try_import(&first, &request).expect_err("注入的崩溃");
    drop(first);
    let second = project.open_session();
    let mut fresh = request_for(&[tree.plain()]);
    fresh.params.fresh = true;
    fresh.fault = Some(crash_at(Fault::AfterGroup { group: 0 }).shared());
    try_import(&second, &fresh).expect_err("注入的崩溃");
    drop(second);

    let session = project.open_session();
    let ids = batch_ids(&session);
    assert_eq!(ids.len(), 2);
    let report = import(&session, &request_for(&[tree.plain()])).report;
    assert!(report.resumed);
    assert_eq!(
        report.batch.batch_id, ids[1],
        "续最近的那个（批次 ID 按时间有序）"
    );
    // 另一个仍是中断的，再跑一次续它。
    let again = import(&session, &request_for(&[tree.plain()])).report;
    assert!(again.resumed);
    assert_eq!(again.batch.batch_id, ids[0]);
    assert_invariants(&session);
}

// REQ: ING-012
#[test]
fn ing_012_a_batch_finished_by_someone_else_between_selection_and_first_write_restarts_the_selection()
 {
    let tree = small_tree();
    let baseline = clean(&tree);
    let project = TestProject::new();
    let first = project.open_session();
    let mut request = request_for(&[tree.plain()]);
    request.fault = Some(crash_at(Fault::AfterGroup { group: 1 }).shared());
    try_import(&first, &request).expect_err("注入的崩溃");
    drop(first);

    let session = project.open_session();
    let interrupted = batch_ids(&session).remove(0);
    // 选定了这个批次、登记长操作之前，另一个进程把它收了尾（置 done）。
    let finisher = project.open_session();
    let done_by_other = AtomicBool::new(false);
    let plan = FaultPlan::new({
        let interrupted = interrupted.clone();
        move |point| {
            if point == Fault::BeforeBegin && !done_by_other.swap(true, Ordering::SeqCst) {
                finisher
                    .db
                    .write(OpSpec::new(AuditAction::Import, Via::Cli), |tx| {
                        let finished =
                            store::finish_run(tx, &interrupted, 1, &store::Counts::default())?;
                        assert!(finished);
                        Ok::<(), IngestError>(())
                    })
                    .expect("别的进程收尾");
            }
            Effect::Continue
        }
    });
    let mut resume = request_for(&[tree.plain()]);
    resume.fault = Some(plan.shared());
    let report = import(&session, &resume).report;
    // 那个批次已经是 done：不续它，放弃这次登记（记 failure(state_changed)），重选之后是个新批次。
    assert!(!report.resumed);
    assert_ne!(report.batch.batch_id, interrupted);
    assert_eq!(report.batch.runs, 1);
    let failures: Vec<_> = list_events(&session.db)
        .expect("事件")
        .into_iter()
        .filter(|event| {
            event.outcome == "failure"
                && event
                    .detail
                    .as_ref()
                    .is_some_and(|detail| detail["error_class"] == "state_changed")
        })
        .collect();
    assert_eq!(failures.len(), 1, "放弃的那次登记按 state_changed 记账");
    assert_eq!(failures[0].target.as_deref(), Some(interrupted.as_str()));
    // 数据：前两组由中断的批次导入，新批次把它们当重复，其余新增。
    assert_eq!(snapshot(&session).documents, baseline.documents);
    assert_invariants(&session);
}

// REQ: ING-012
#[test]
fn ing_012_the_batch_row_keeps_running_until_the_last_step_and_resume_finishes_it() {
    // 全部提交后、置 done 前崩溃：批次是 running 而没有存活的长操作；续导没有新项，收尾为 done。
    let tree = small_tree();
    let project = TestProject::new();
    let first = project.open_session();
    let mut request = request_for(&[tree.plain()]);
    request.fault = Some(crash_at(Fault::BeforeDone).shared());
    try_import(&first, &request).expect_err("注入的崩溃");
    drop(first);
    let session = project.open_session();
    let batch_id = batch_ids(&session).remove(0);
    let run = session
        .db
        .read(|view| store::find_batch(view, &batch_id))
        .expect("读批次")
        .expect("批次")
        .run
        .expect("运行记录");
    assert_eq!(run.state, codes::state::RUNNING);
    assert_eq!(
        run.counts.imported + run.counts.duplicate,
        30,
        "增量计数已经反映全部提交的条目"
    );

    let report = import(&session, &request_for(&[tree.plain()])).report;
    assert!(report.resumed);
    assert_eq!(report.batch.batch_id, batch_id);
    assert_eq!(report.batch.state, codes::state::DONE);
    assert_eq!(report.counts.imported, 20);
    assert_eq!(report.counts.duplicate, 10);
    assert_invariants(&session);
}
