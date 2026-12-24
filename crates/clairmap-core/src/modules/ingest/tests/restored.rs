//! 注销过的资料重新登记时的标记与份数：续导、同批两次、上传、压缩包里的文件、旧版留下的批次。

use std::fs;

use clairmap_contracts::config::ImportConfig;
use clairmap_contracts::ingest::{BatchCounts, DuplicatePolicy, ImportParams, ImportReport};

use super::fixture::{Tree, params};
use super::pipeline::{import, try_import};
use super::read_as::delete;
use super::support::{TestProject, vault_of, write_tx};
use crate::modules::ingest::{self, Effect, Fault, FaultPlan, ImportRequest, run_upload, store};
use crate::modules::project::ProjectSession;

const POLICIES: [DuplicatePolicy; 2] = [DuplicatePolicy::Append, DuplicatePolicy::Remind];

fn request(tree: &Tree, policy: DuplicatePolicy) -> ImportRequest {
    ImportRequest::new(
        ImportParams {
            recursive: true,
            on_duplicate: Some(policy),
            ..params(&[tree.plain()])
        },
        ImportConfig::default(),
    )
}

/// 导入一份内容再注销，返回文档 ID。
fn deleted(session: &ProjectSession, body: &[u8]) -> String {
    let tree = Tree::new();
    tree.write("earlier.txt", body);
    let report = import(session, &request(&tree, DuplicatePolicy::Append)).report;
    let document = report.items[0].document_id.clone().expect("文档");
    delete(session, &document);
    document
}

/// 每组一条，提交第一组后崩溃。
fn crash_after_first(session: &ProjectSession, tree: &Tree, policy: DuplicatePolicy) {
    let mut crashing = request(tree, policy);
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

/// 对象文件丢了（掉电之类），续导复核时要重做。
fn lose_object(session: &ProjectSession, document: &str) {
    let object = session
        .db
        .read(|view| store::find_document(view, document))
        .expect("读")
        .expect("文档")
        .object_id;
    let id = super::super::check::object_id_from_hex(&object).expect("十六进制");
    fs::remove_file(vault_of(session).object_path_for_tests(&id)).expect("删对象");
}

fn split(counts: &BatchCounts) -> (u64, u64, u64, bool) {
    (
        counts.imported,
        counts.duplicate,
        counts.restored,
        counts.restored_unknown,
    )
}

/// 各条的标记，按遍历序（注销过的资料，条目的路径可能隐去，不能按路径认）。
fn marks(session: &ProjectSession, report: &ImportReport) -> Vec<Option<bool>> {
    session
        .db
        .read(|view| store::list_items(view, &report.batch.batch_id, None, 10, 0))
        .expect("条目")
        .into_iter()
        .map(|item| item.restored)
        .collect()
}

// REQ: ING-012、ING-004
#[test]
fn ing_012_resuming_keeps_the_items_registered_again_before_the_interruption() {
    for policy in POLICIES {
        let project = TestProject::new();
        let session = &project.session;
        deleted(session, b"gone");
        let tree = Tree::new();
        tree.write("a.txt", b"gone");
        tree.write("b.txt", b"gone");
        crash_after_first(session, &tree, policy);

        let report = import(session, &request(&tree, policy)).report;
        assert!(report.resumed);
        assert_eq!(report.items.iter().filter(|item| item.restored).count(), 1);
        assert_eq!(split(&report.counts), (0, 2, 1, false), "{policy:?}");
        assert_eq!(
            marks(session, &report),
            [Some(true), Some(false)],
            "{policy:?}"
        );
    }
}

// REQ: ING-012、ING-004（重做的条目出处早已写过，标记沿用上次的）
#[test]
fn ing_012_an_item_redone_for_a_lost_object_keeps_its_mark() {
    for policy in POLICIES {
        let project = TestProject::new();
        let session = &project.session;
        let document = deleted(session, b"gone");
        let tree = Tree::new();
        tree.write("a.txt", b"gone");
        tree.write("b.txt", b"other");
        crash_after_first(session, &tree, policy);
        lose_object(session, &document);

        let report = import(session, &request(&tree, policy)).report;
        assert!(report.resumed && report.repaired_objects == 1, "{policy:?}");
        assert_eq!(split(&report.counts), (1, 1, 1, false), "{policy:?}");
        assert_eq!(marks(session, &report), [Some(true), None], "{policy:?}");
    }
}

// REQ: ING-012、ING-004（中断之后才注销，由续导的后一条恢复）
#[test]
fn ing_012_a_document_deleted_during_the_interruption_is_marked_when_it_returns() {
    for policy in POLICIES {
        let project = TestProject::new();
        let session = &project.session;
        let tree = Tree::new();
        tree.write("a.txt", b"body");
        tree.write("b.txt", b"body");
        crash_after_first(session, &tree, policy);
        let document = super::read_as::only_document(session);
        delete(session, &document);

        let report = import(session, &request(&tree, policy)).report;
        assert_eq!(split(&report.counts), (1, 1, 1, false), "{policy:?}");
        assert_eq!(marks(session, &report), [None, Some(true)], "{policy:?}");
    }
}

// REQ: ING-012、ING-004（`remind` 的重复项没写过出处：中断期间只剩历史版本、对象又丢了，重做时才重新登记）
#[test]
fn ing_012_a_reminded_duplicate_redone_after_its_document_retired_is_marked() {
    let project = TestProject::new();
    let session = &project.session;
    let kept = Tree::new();
    kept.write("kept.txt", b"kept");
    import(session, &request(&kept, DuplicatePolicy::Append));
    let document = super::read_as::only_document(session);
    let tree = Tree::new();
    tree.write("a.txt", b"kept");
    tree.write("b.txt", b"other");
    crash_after_first(session, &tree, DuplicatePolicy::Remind);
    write_tx(session, |tx| {
        ingest::visibility_fixture(tx, &document, ingest::DocumentVisibility::History)
    });
    lose_object(session, &document);

    let report = import(session, &request(&tree, DuplicatePolicy::Remind)).report;
    assert!(report.resumed && report.repaired_objects == 1);
    assert_eq!(split(&report.counts), (1, 1, 1, false));
    assert_eq!(marks(session, &report), [Some(true), None]);
    assert!(
        session
            .db
            .read(|view| ingest::search_document(view, &document))
            .expect("读")
    );
}

// REQ: ING-004、ING-012（升级时没有收尾的 `remind` 批次：条目补了标记、份数留空，续完按条目算准）
#[test]
fn ing_004_resuming_an_upgraded_remind_batch_counts_from_the_items() {
    let project = TestProject::new();
    let session = &project.session;
    deleted(session, b"gone");
    let tree = Tree::new();
    tree.write("a.txt", b"gone");
    tree.write("b.txt", b"gone");
    crash_after_first(session, &tree, DuplicatePolicy::Remind);
    write_tx(session, |tx| {
        tx.execute(
            "UPDATE ing_batch_run SET restored = NULL WHERE state = 'running'",
            &[],
        )
    });
    let report = import(session, &request(&tree, DuplicatePolicy::Remind)).report;
    assert_eq!(split(&report.counts), (0, 2, 1, false));
}

// REQ: ING-004、ING-012（旧版开始、新版续完：旧版记下的重复项没有标记，整批写不知道，不写 0）
#[test]
fn ing_004_a_batch_with_unmarked_duplicates_says_unknown_not_zero() {
    let project = TestProject::new();
    let session = &project.session;
    let kept = Tree::new();
    kept.write("kept.txt", b"kept");
    import(session, &request(&kept, DuplicatePolicy::Append));
    deleted(session, b"gone");
    let tree = Tree::new();
    tree.write("a.txt", b"kept");
    tree.write("b.txt", b"gone");
    crash_after_first(session, &tree, DuplicatePolicy::Append);
    write_tx(session, |tx| {
        tx.execute("UPDATE ing_item SET restored = NULL", &[])?;
        tx.execute(
            "UPDATE ing_batch_run SET restored = NULL WHERE state = 'running'",
            &[],
        )
    });

    let report = import(session, &request(&tree, DuplicatePolicy::Append)).report;
    assert!(report.resumed);
    assert_eq!(split(&report.counts), (0, 2, 0, true));
    assert_eq!(
        marks(session, &report),
        [None, Some(true)],
        "这次记下的仍有标记"
    );
}

// REQ: ING-004、ING-005
#[test]
fn ing_005_an_upload_marks_a_document_registered_again() {
    for policy in POLICIES {
        let project = TestProject::new();
        let session = &project.session;
        deleted(session, b"gone");
        let upload = || run_upload(session, "a.txt", b"gone", None, policy, None).expect("上传");
        let first = upload();
        assert_eq!(split(&first.counts), (0, 1, 1, false), "{policy:?}");
        assert_eq!(marks(session, &first), [Some(true)], "{policy:?}");
        let second = upload();
        assert_eq!(split(&second.counts), (0, 1, 0, false), "{policy:?}");
        assert_eq!(marks(session, &second), [Some(false)], "{policy:?}");
        assert!(
            session
                .db
                .read(|view| ingest::search_document_ids(view, "", 10))
                .expect("读")
                .len()
                == 1
        );
    }
}
