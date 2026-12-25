//! 用户指定的读取方式（D201）：适用范围、选择与解析任务同事务、判重、冲突、续导与注销。

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::config::ImportConfig;
use clairmap_contracts::ingest::{DuplicatePolicy, ImportParams, ReadAs, codes::status};
use clairmap_contracts::worker::{AttemptResult, Reason};

use super::fixture::{Tree, params};
use super::pipeline::{import, try_import};
use super::support::write_tx;
use crate::infra::db::OpSpec;
use crate::infra::jobs::{self, Claimed, LatestTask, TaskState};
use crate::infra::sandbox::AttemptOutcome;
use crate::modules::audit::list_events;
use crate::modules::ingest::read_as::{Reparse, reparse, supports_name};
use crate::modules::ingest::store;
use crate::modules::ingest::test_support::TestProject;
use crate::modules::ingest::{
    self, DocumentVisibility, Effect, Fault, FaultPlan, ImportRequest, run_upload,
};
use crate::modules::parse::SessionInputs;
use crate::modules::project::ProjectSession;

pub(super) const TABLE: &[u8] = b"name\taccount\nalpha\tuser-a\nbeta\tuser-b\n";

pub(super) fn request(tree: &Tree, read_as: Option<ReadAs>) -> ImportRequest {
    ImportRequest::new(
        ImportParams {
            recursive: true,
            read_as,
            ..params(&[tree.plain()])
        },
        ImportConfig::default(),
    )
}

/// 导入一遍，返回批次 ID。
pub(super) fn run(session: &ProjectSession, tree: &Tree, read_as: Option<ReadAs>) -> String {
    let report = import(session, &request(tree, read_as)).report;
    assert_eq!(report.counts.failed, 0);
    report.batch.batch_id
}

/// 批里各条目的（文件名，处置，关联任务），按文件名。
fn dispositions(
    session: &ProjectSession,
    batch: &str,
) -> Vec<(String, Option<String>, Option<String>)> {
    session
        .db
        .read(|view| {
            view.query_all(
                "SELECT path, read_as_outcome, read_as_task_id FROM ing_item \
                 WHERE batch_id = ?1 AND entry = 'file' ORDER BY path",
                &[batch.into()],
                |row| {
                    let path = row.get_text(0)?;
                    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
                    Ok((name.to_string(), row.get_opt_text(1)?, row.get_opt_text(2)?))
                },
            )
        })
        .expect("条目")
}

/// 只有一个条目的批次的处置。
fn single(session: &ProjectSession, batch: &str) -> (Option<String>, Option<String>) {
    let rows = dispositions(session, batch);
    assert_eq!(rows.len(), 1, "{rows:?}");
    (rows[0].1.clone(), rows[0].2.clone())
}

pub(super) fn only_document(session: &ProjectSession) -> String {
    let ids = session
        .db
        .read(|view| ingest::search_document_ids(view, "", 10))
        .expect("文档");
    assert_eq!(ids.len(), 1);
    ids[0].clone()
}

pub(super) fn latest(session: &ProjectSession, document: &str) -> LatestTask {
    session
        .db
        .read(|view| jobs::latest_task(view, document))
        .expect("读")
        .expect("有任务")
}

fn stored(session: &ProjectSession, document: &str) -> Option<String> {
    session
        .db
        .read(|view| {
            view.query_opt(
                "SELECT read_as FROM ing_document WHERE document_id = ?1",
                &[document.into()],
                |row| row.get_opt_text(0),
            )
        })
        .expect("读")
        .expect("有资料")
}

/// 派发时交给解析的（格式提示，声明的扩展名）。
fn spec(session: &ProjectSession, document: &str) -> (Option<String>, Option<String>) {
    let spec = SessionInputs::new(&session.db)
        .spec_of(document)
        .expect("读")
        .expect("有输入");
    (spec.format_hint, spec.declared_extension)
}

pub(super) fn claim(session: &ProjectSession) -> Claimed {
    write_tx(session, |tx| {
        jobs::claim_next(tx, "op-read-as", &BTreeSet::new())
    })
    .expect("有可认领的任务")
}

/// 结束一个已认领的任务（`timeout`，不重试）。
pub(super) fn finish(session: &ProjectSession, claimed: &Claimed) {
    write_tx(session, |tx| {
        jobs::finish(
            tx,
            claimed,
            &AttemptOutcome::bare(AttemptResult::Failed, Some(Reason::Timeout)),
        )
    });
}

fn some(text: &str) -> Option<String> {
    Some(text.to_string())
}

// REQ: ING-001（D201：只对 .txt 与真正没有扩展名的文件生效）
#[test]
fn ing_001_read_as_applies_to_txt_and_names_without_a_dot() {
    for name in ["a.txt", "A.TXT", "账号.导出.txt", "accounts", "目录/名单"] {
        assert!(supports_name(name), "{name}");
    }
    for name in [
        "a.log", "a.conf", "a.csv", "a.tsv", "a.md", ".env", ".txt", "a.", "a.t×t", "",
    ] {
        assert!(!supports_name(name), "{name}");
    }
}

// REQ: ING-001、ING-005、PRS-008（D201：选择、判重与排队）
#[test]
fn ing_005_read_as_follows_the_document_and_requeues_only_on_change() {
    let project = TestProject::new();
    let session = &project.session;
    let tree = Tree::new();
    tree.write("accounts.txt", TABLE);

    // 不指定：什么也不记，读法照旧。
    let batch = run(session, &tree, None);
    let document = only_document(session);
    assert_eq!(single(session, &batch), (None, None));
    assert_eq!(spec(session, &document), (some("txt"), some("txt")));
    let first = latest(session, &document);

    // 还没认领：沿用原任务，不新建一代。
    let batch = run(session, &tree, Some(ReadAs::Table));
    assert_eq!(
        single(session, &batch),
        (some("registered"), Some(first.task_id.clone()))
    );
    assert_eq!(latest(session, &document).generation, 0);
    assert_eq!(spec(session, &document), (some("tsv"), some("txt")));

    // 同样的选择再来一次、省略参数再来一次：都不排任务，也不改选择。
    let batch = run(session, &tree, Some(ReadAs::Table));
    assert_eq!(single(session, &batch), (some("unchanged"), None));
    run(session, &tree, None);
    assert_eq!(stored(session, &document), some("table"));
    assert_eq!(latest(session, &document).generation, 0);

    // 已结束：撤回排新的一代，列写回空值。
    finish(session, &claim(session));
    let batch = run(session, &tree, Some(ReadAs::Auto));
    let task = latest(session, &document);
    assert_eq!((task.generation, task.state), (1, TaskState::Queued));
    assert_eq!(
        single(session, &batch),
        (some("registered"), Some(task.task_id))
    );
    assert_eq!(stored(session, &document), None);
    assert_eq!(spec(session, &document), (some("txt"), some("txt")));

    // 已结束而读法没变：不重解析。
    finish(session, &claim(session));
    let batch = run(session, &tree, Some(ReadAs::Auto));
    assert_eq!(single(session, &batch), (some("unchanged"), None));
    assert_eq!(latest(session, &document).generation, 1);
}

// REQ: PRS-008（D201：运行中的任务可能已取走输入，不改选择）
#[test]
fn prs_008_read_as_conflicts_with_a_running_task_and_other_items_continue() {
    let project = TestProject::new();
    let session = &project.session;
    let tree = Tree::new();
    tree.write("busy.txt", TABLE);
    run(session, &tree, None);
    let document = only_document(session);
    let claimed = claim(session);

    tree.write("other.txt", b"k\tv\na\tb\n");
    let batch = run(session, &tree, Some(ReadAs::Table));
    let rows = dispositions(session, &batch);
    assert_eq!(rows[0], ("busy.txt".into(), some("conflict"), None));
    assert_eq!(rows[1].1, some("registered"));
    assert!(rows[1].2.is_some());
    assert_eq!(stored(session, &document), None);
    assert_eq!(latest(session, &document).generation, 0);
    assert_eq!(spec(session, &document), (some("txt"), some("txt")));

    let refused = write_tx(session, |tx| reparse(tx, &document, Some(ReadAs::Table)));
    assert_eq!(refused, Reparse::Running);
    assert_eq!(stored(session, &document), None);

    // 结束之后原样重来就能登记。
    finish(session, &claimed);
    let batch = run(session, &tree, Some(ReadAs::Table));
    let rows = dispositions(session, &batch);
    assert_eq!(rows[0].1, some("registered"));
    assert_eq!(rows[1].1, some("unchanged"));
    assert_eq!(latest(session, &document).generation, 1);
}

// REQ: ING-005、PRS-008（D201：导入沿用暂缓的任务，doc reparse 总是要求立即重来）
#[test]
fn prs_008_read_as_keeps_a_held_task_on_import_but_reparse_starts_a_new_generation() {
    let project = TestProject::new();
    let session = &project.session;
    let tree = Tree::new();
    tree.write("held.txt", TABLE);
    run(session, &tree, None);
    let document = only_document(session);
    let task = latest(session, &document);
    let root = session
        .db
        .read(|view| jobs::root_task_of(view, &document))
        .expect("读")
        .expect("根任务");
    write_tx(session, |tx| jobs::hold_tree(tx, &root));

    let batch = run(session, &tree, Some(ReadAs::Table));
    assert_eq!(
        single(session, &batch),
        (some("registered"), Some(task.task_id.clone()))
    );
    let now = latest(session, &document);
    assert_eq!((now.task_id, now.state), (task.task_id, TaskState::Held));

    let started = |generation, reused| Reparse::Queued { generation, reused };
    let again = write_tx(session, |tx| reparse(tx, &document, None));
    assert_eq!(again, started(1, false));
    assert_eq!(
        stored(session, &document),
        some("table"),
        "省略沿用已存的选择"
    );
    // 还在排队：沿用并改选择；读法没变的显式指定也照样有任务可消费。
    let again = write_tx(session, |tx| reparse(tx, &document, Some(ReadAs::Auto)));
    assert_eq!(again, started(1, true));
    assert_eq!(stored(session, &document), None);
    finish(session, &claim(session));
    let again = write_tx(session, |tx| reparse(tx, &document, Some(ReadAs::Auto)));
    assert_eq!(again, started(2, false));
}

// REQ: ING-005（D201：同一批里同内容只登记一次；最早出处是 .tsv 的沿用原读法）
#[test]
fn ing_005_read_as_is_registered_once_per_batch_and_never_overrides_a_table_extension() {
    let project = TestProject::new();
    let session = &project.session;
    let tree = Tree::new();
    for name in ["a.txt", "b", "c.log"] {
        tree.write(name, TABLE);
    }
    let batch = run(session, &tree, Some(ReadAs::Table));
    let document = only_document(session);
    let task = latest(session, &document);
    let registered = (some("registered"), Some(task.task_id));
    let rows = dispositions(session, &batch);
    assert_eq!((rows[0].1.clone(), rows[0].2.clone()), registered);
    assert_eq!((rows[1].1.clone(), rows[1].2.clone()), registered);
    assert_eq!((rows[2].1.clone(), rows[2].2.clone()), (None, None));
    assert_eq!(task.generation, 0);

    let project = TestProject::new();
    let session = &project.session;
    let first = Tree::new();
    first.write("a.tsv", TABLE);
    run(session, &first, None);
    let second = Tree::new();
    second.write("a.txt", TABLE);
    let batch = run(session, &second, Some(ReadAs::Table));
    let document = only_document(session);
    assert_eq!(single(session, &batch), (some("unchanged"), None));
    assert_eq!(latest(session, &document).generation, 0);
    assert_eq!(spec(session, &document), (some("tsv"), some("tsv")));
}

// REQ: ING-005（D201：判重时跳过出处的策略不影响读法登记）
#[test]
fn ing_005_read_as_applies_even_when_the_duplicate_adds_no_provenance() {
    let project = TestProject::new();
    let session = &project.session;
    let first = Tree::new();
    first.write("a.txt", TABLE);
    run(session, &first, None);
    let second = Tree::new();
    second.write("b.txt", TABLE);
    let mut skip = request(&second, Some(ReadAs::Table));
    skip.params.on_duplicate = Some(DuplicatePolicy::Remind);
    let report = import(session, &skip).report;
    assert_eq!(report.counts.duplicate, 1);
    let batch = report.batch.batch_id;
    assert_eq!(single(session, &batch).0, some("registered"));
    let document = only_document(session);
    assert_eq!(spec(session, &document), (some("tsv"), some("txt")));
}

// REQ: ING-012、NFR-005（D201：条目、选择与任务同一次提交，续导不重复登记）
#[test]
fn ing_012_read_as_commits_with_the_item_and_survives_a_crash() {
    for point in [
        Fault::BeforeGroup { group: 0 },
        Fault::InGroup { group: 0, index: 0 },
        Fault::AfterGroup { group: 0 },
    ] {
        let project = TestProject::new();
        let session = &project.session;
        let tree = Tree::new();
        tree.write("a.txt", TABLE);
        run(session, &tree, None);
        let document = only_document(session);
        finish(session, &claim(session));

        let fired = AtomicBool::new(false);
        let mut crashing = request(&tree, Some(ReadAs::Table));
        crashing.fault = Some(
            FaultPlan::new(move |at| {
                if at == point && !fired.swap(true, Ordering::SeqCst) {
                    Effect::Crash
                } else {
                    Effect::Continue
                }
            })
            .with_groups(8, 60_000)
            .shared(),
        );
        assert!(try_import(session, &crashing).is_err(), "{point:?}");
        let committed = matches!(point, Fault::AfterGroup { .. });
        assert_eq!(
            stored(session, &document).is_some(),
            committed,
            "{point:?}：选择与条目一起提交或一起回滚"
        );
        assert_eq!(
            latest(session, &document).generation,
            u32::from(committed),
            "{point:?}"
        );

        let resumed = import(session, &request(&tree, Some(ReadAs::Table))).report;
        assert!(resumed.resumed, "{point:?}");
        let task = latest(session, &document);
        assert_eq!((task.generation, task.state), (1, TaskState::Queued));
        assert_eq!(
            single(session, &resumed.batch.batch_id),
            (some("registered"), Some(task.task_id)),
            "{point:?}"
        );
        assert_eq!(stored(session, &document), some("table"));
    }
}

// REQ: ING-012（D201：重做同一份资料的条目保留处置，换了资料就清空）
#[test]
fn ing_012_an_item_keeps_its_read_as_outcome_only_for_the_same_document() {
    let project = TestProject::new();
    let session = &project.session;
    let tree = Tree::new();
    tree.write("a.txt", TABLE);
    let batch = run(session, &tree, Some(ReadAs::Table));
    let item = session
        .db
        .read(|view| store::list_items(view, &batch, Some(status::IMPORTED), 10, 0))
        .expect("条目")
        .remove(0);
    let rewrite = |document: Option<&str>| {
        write_tx(session, |tx| {
            store::upsert_item(
                tx,
                &store::NewItem {
                    batch_id: &batch,
                    item_key: &item.item_key,
                    seq: item.seq,
                    entry: &item.entry,
                    status: &item.status,
                    reason: None,
                    provenance_id: item.provenance_id.as_deref(),
                    document_id: document,
                    path: &item.path,
                    path_raw: None,
                    size: item.size,
                    finished_ms: item.finished_ms,
                },
            )
        });
        single(session, &batch)
    };
    let kept = rewrite(item.document_id.as_deref());
    assert_eq!(kept.0, some("registered"));
    assert!(kept.1.is_some());
    assert_eq!(rewrite(None), (None, None));
}

// REQ: ING-011（D201：注销时清空选择，再次导入按新的请求算）
#[test]
fn ing_011_retiring_a_document_clears_the_choice_and_changing_it_keeps_the_epoch() {
    let project = TestProject::new();
    let session = &project.session;
    let tree = Tree::new();
    tree.write("a.txt", TABLE);
    run(session, &tree, None);
    let document = only_document(session);
    let epoch = || {
        session
            .db
            .read(|view| ingest::lifecycle::current_epoch(view, &document))
            .expect("读")
    };
    let before = epoch();
    assert!(before.is_some());
    run(session, &tree, Some(ReadAs::Table));
    run(session, &tree, Some(ReadAs::Auto));
    run(session, &tree, Some(ReadAs::Table));
    assert!(epoch() == before, "改读法不是退出或恢复，引用的世代不变");

    write_tx(session, |tx| {
        ingest::retire_visibility(tx, &document, DocumentVisibility::Deleted)
    });
    assert_eq!(stored(session, &document), None);
    let again = Tree::new();
    again.write("again.txt", TABLE);
    run(session, &again, None);
    assert_eq!(only_document(session), document);
    assert_eq!(stored(session, &document), None);
}

/// 注销一份资料，与 `doc delete` 撤下的一样：出处、可见状态、解析任务与结果。
fn delete(session: &ProjectSession, document: &str) {
    write_tx(session, |tx| {
        let plan = ingest::file_removal(&tx.query_view(), document)
            .unwrap_or_else(|error| panic!("注销计划：{error:?}"));
        plan.apply(tx, true)?;
        ingest::retire_visibility(tx, document, DocumentVisibility::Deleted)?;
        crate::modules::parse::retire_document(tx, document)
    });
}

/// 导入在第一个条目提交之后被杀。
fn crash_after_first_item(session: &ProjectSession, tree: &Tree, read_as: ReadAs) {
    let mut crashing = request(tree, Some(read_as));
    crashing.fault = Some(
        FaultPlan::new(|at| match at {
            Fault::AfterGroup { group: 0 } => Effect::Crash,
            _ => Effect::Continue,
        })
        .with_groups(1, 60_000)
        .shared(),
    );
    assert!(try_import(session, &crashing).is_err());
}

/// 中断前第一个条目的处置是 `first`；注销后续导，由后面同内容的条目恢复。恢复它的条目可以适用，也可以不适用（后面有没有适用的都一样）。
fn restore_while_resuming(first: &str) {
    for names in [
        &["a.txt", "b.txt"][..],
        &["a.txt", "b.log", "c.txt"],
        &["a.txt", "b.log"],
    ] {
        let project = TestProject::new();
        let session = &project.session;
        if first == "unchanged" {
            let earlier = Tree::new();
            earlier.write("earlier.txt", TABLE);
            run(session, &earlier, Some(ReadAs::Table));
        }
        let tree = Tree::new();
        for name in names {
            tree.write(name, TABLE);
        }
        crash_after_first_item(session, &tree, ReadAs::Table);
        let document = only_document(session);
        let recorded = session.db.read(|view| {
            view.query_opt(
                "SELECT read_as_outcome FROM ing_item WHERE read_as_outcome IS NOT NULL \
                 ORDER BY rowid DESC LIMIT 1",
                &[],
                |row| row.get_text(0),
            )
        });
        assert_eq!(recorded.expect("读").as_deref(), Some(first));
        let before = latest(session, &document).task_id;
        delete(session, &document);
        assert_eq!(stored(session, &document), None);

        let resumed = import(session, &request(&tree, Some(ReadAs::Table))).report;
        assert!(resumed.resumed);
        let task = latest(session, &document);
        assert_eq!(task.state, TaskState::Queued);
        assert_ne!(task.task_id, before);
        assert_eq!(
            stored(session, &document),
            some("table"),
            "{first} {names:?}"
        );
        assert_eq!(spec(session, &document).0, some("tsv"));
        let rows = dispositions(session, &resumed.batch.batch_id);
        let last = rows.iter().rfind(|row| row.1.is_some());
        assert_eq!(
            last.map(|row| (row.1.clone(), row.2.clone())),
            Some((some("registered"), Some(task.task_id))),
            "{first} {names:?}"
        );
        // 同一批里这份资料只有一种处置：注销前的那一次不留着。
        let distinct: BTreeSet<_> = rows
            .into_iter()
            .filter(|row| row.1.is_some())
            .map(|row| (row.1, row.2))
            .collect();
        assert_eq!(distinct.len(), 1, "{first} {names:?}");
    }
}

// REQ: ING-012、ING-011（D201：同一批里登记过、中断期间注销、续导时恢复的资料，按这次的指定重新登记）
#[test]
fn ing_012_a_registered_document_restored_while_resuming_registers_again() {
    restore_while_resuming("registered");
}

// REQ: ING-012、ING-011（D201：同上，中断前的处置是“没有变化”）
#[test]
fn ing_012_an_unchanged_document_restored_while_resuming_registers_again() {
    restore_while_resuming("unchanged");
}

// REQ: ING-001、LOG-001（D201：小文件上传走同一套登记；审计只有选择与份数）
#[test]
fn ing_001_uploads_register_read_as_and_audits_carry_only_counts() {
    let project = TestProject::new();
    let session = &project.session;
    let upload = |name: &str, read_as| {
        run_upload(session, name, TABLE, None, DuplicatePolicy::Append, read_as)
            .expect("上传")
            .batch
            .batch_id
    };
    let batch = upload("accounts.txt", Some(ReadAs::Table));
    let document = only_document(session);
    let task = latest(session, &document);
    assert_eq!(
        single(session, &batch),
        (some("registered"), Some(task.task_id))
    );
    assert_eq!(spec(session, &document), (some("tsv"), some("txt")));
    let batch = upload("accounts.log", Some(ReadAs::Auto));
    assert_eq!(single(session, &batch), (None, None), "不适用的不动选择");
    assert_eq!(stored(session, &document), some("table"));

    let tree = Tree::new();
    tree.write("accounts.txt", TABLE);
    run(session, &tree, Some(ReadAs::Auto));
    run(session, &tree, None);
    let details: Vec<_> = list_events(&session.db)
        .expect("事件")
        .into_iter()
        .filter(|event| event.action == "import")
        .filter_map(|event| event.detail)
        .filter(|detail| detail.get("read_as_registered").is_some())
        .collect();
    assert_eq!(details.len(), 3, "省略参数的不记：{details:?}");
    assert_eq!(details[0]["read_as"], "table");
    assert_eq!(details[0]["read_as_registered"], 1);
    assert_eq!(details[1]["read_as_registered"], 0);
    assert_eq!(details[2]["read_as"], "auto");
    assert_eq!(details[2]["read_as_registered"], 1);
}

// REQ: PRS-008（D201：没有适用出处的资料不能指定读法）
#[test]
fn prs_008_reparse_rejects_read_as_without_an_eligible_file() {
    let project = TestProject::new();
    let session = &project.session;
    let tree = Tree::new();
    tree.write("a.log", TABLE);
    run(session, &tree, None);
    let document = only_document(session);
    let refused = write_tx(session, |tx| reparse(tx, &document, Some(ReadAs::Table)));
    assert_eq!(refused, Reparse::NotEligible);
    assert_eq!(stored(session, &document), None);
    assert_eq!(latest(session, &document).generation, 0);
}

// REQ: PRS-008（D201：认领与改选择由写锁排先后，认领后取到的规格总与库里的选择一致）
#[test]
fn prs_008_read_as_and_claims_racing_never_leave_a_stale_dispatch() {
    for _ in 0..12 {
        let project = TestProject::new();
        let session = &project.session;
        let tree = Tree::new();
        tree.write("a.txt", TABLE);
        run(session, &tree, None);
        let document = only_document(session);
        let other = project.open_session();
        let gate = std::sync::Barrier::new(2);
        let (seen, chosen) = std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                gate.wait();
                claim(&other);
                spec(&other, &document).0
            });
            gate.wait();
            let chosen = session
                .db
                .write(OpSpec::new(AuditAction::Parse, Via::Cli), |tx| {
                    reparse(tx, &document, Some(ReadAs::Table))
                })
                .expect("写");
            (worker.join().expect("线程"), chosen)
        });
        match chosen {
            Reparse::Queued { reused, .. } => {
                assert!(reused);
                assert_eq!(seen, some("tsv"));
            }
            Reparse::Running => {
                assert_eq!(seen, some("txt"));
                assert_eq!(stored(session, &document), None);
            }
            Reparse::NotEligible => panic!("应当适用"),
        }
    }
}

// REQ: ING-001、RSK-005（D201：只有图谱放不下的才劝改回读法；正在重新处理的不说原因；别的失败照实给失败项）
#[test]
fn ing_001_rsk_005_the_unpublished_hint_follows_the_reason() {
    let project = TestProject::new();
    let session = &project.session;
    let tree = Tree::new();
    tree.write("a.txt", TABLE);
    run(session, &tree, Some(ReadAs::Table));
    let document = only_document(session);
    let hint = |reason: &str, published: Option<&str>, task: TaskState| {
        write_tx(session, |tx| {
            crate::modules::graph::set_failure_for_tests(tx, &document, reason, published)?;
            jobs::set_state_for_tests(tx, &document, task)
        });
        session
            .db
            .read(|view| {
                crate::modules::rsk::Unread::read(view, &session.id, false)
                    .map(|unread| unread.unpublished)
            })
            .expect("说明")
    };

    let over = hint("budget_exceeded", None, TaskState::Done).expect("自己选的读法放不下");
    assert_eq!((over.total, over.tables, over.reprocessing), (1, 1, 0));
    assert!(over.documents[0].command.is_some() && over.unsettled());
    assert!(over.message().contains("图谱放不下"), "{}", over.message());

    // 点了改回或重新处理、还在排队：不说是词典造成的，也不再劝一遍。
    let waiting = hint("budget_exceeded", Some("x"), TaskState::Queued).expect("正在重新处理");
    assert_eq!(
        (waiting.total, waiting.tables, waiting.reprocessing),
        (1, 0, 1)
    );
    assert!(waiting.documents[0].reprocessing && waiting.documents[0].command.is_none());
    assert!(waiting.unsettled() && waiting.message().contains("正在重新处理"));

    for reason in ["failed", "partial_parse", "truncated_extraction"] {
        let failed = hint(reason, Some("x"), TaskState::Done).expect("以前发布过，会连累别人");
        assert_eq!(
            (failed.total, failed.tables, failed.reprocessing),
            (1, 0, 0)
        );
        assert!(failed.documents[0].command.is_none() && !failed.unsettled());
        assert!(!failed.message().contains("放不下"), "{}", failed.message());
        // 从没发布过的只影响自己，写成没有算风险，不改变追平。
        let never = hint(reason, None, TaskState::Done).expect("没有算风险");
        assert_eq!((never.total, never.tables, never.not_analyzed), (1, 0, 1));
        assert!(never.documents[0].command.is_none() && !never.unsettled());
        // 正在重新处理的已在段的待办里，不列。
        assert!(hint(reason, None, TaskState::Queued).is_none());
    }

    // 选了表格，生效的却还是文本那一代（表格没解析成）：改回去也放不下，不劝。
    crate::modules::graph::stage_paragraphs(session, &document, 1, false, &["正文"]);
    let text = hint("budget_exceeded", Some("x"), TaskState::Done).expect("以前发布过");
    assert_eq!((text.total, text.tables), (1, 0));
    assert!(text.documents[0].command.is_none() && !text.unsettled());
    let never = hint("budget_exceeded", None, TaskState::Done).expect("没有算风险");
    assert_eq!((never.total, never.tables, never.not_analyzed), (1, 0, 1));
}

// REQ: FND-001（按表格读的抽取失败：不算图谱放不下，不改变追平）
#[test]
fn fnd_001_a_table_whose_extraction_failed_does_not_change_caught_up() {
    let project = TestProject::new();
    let session = &project.session;
    let tree = Tree::new();
    tree.write("a.txt", TABLE);
    run(session, &tree, Some(ReadAs::Table));
    let document = only_document(session);
    write_tx(session, |tx| {
        crate::modules::graph::set_failure_for_tests(tx, &document, "budget_exceeded", None)?;
        jobs::set_state_for_tests(tx, &document, TaskState::Done)?;
        jobs::enqueue_once(tx, jobs::JobKind::Extract, &document, 0)?;
        tx.execute(
            "UPDATE job_task SET state='failed',error_class='timeout' WHERE kind='extract'",
            &[],
        )
    });
    let hint = session
        .db
        .read(|view| crate::modules::rsk::Unread::read(view, &session.id, false))
        .expect("说明")
        .unpublished
        .expect("没有算风险");
    assert_eq!((hint.total, hint.tables, hint.not_analyzed), (1, 0, 1));
    assert_eq!(hint.documents[0].reason, "extract_failed");
    assert!(!hint.unsettled() && hint.documents[0].command.is_none());
}
