//! 只读视图与计数的补充（ING-002、ING-004、ING-006、ING-008）：
//!
//! - 批次状态 `unknown`：读不了某个批次的操作锁文件时，只有那个批次显示为未知，批次列表、批次报告照常（K7）；
//! - 含糊匹配的报告：候选总数与列出个数（CLI-06）；
//! - `dirs_not_recursive`：因为没有加 `--recursive` 而没有进入的子目录数，不依赖报告里列了哪些条目（CLI-07）；
//! - 文档摘要里的首次来源：用户没填而有下载地址时取下载地址并标记自动（K5）。

use std::fs;
use std::path::PathBuf;

use clairmap_contracts::ingest::{
    BatchListParams, BatchShowParams, DocListParams, DocShowParams, codes,
};

use super::fixture::{Tree, params, plan_for, walk_all};
use super::pipeline::{import, request_for, try_import};
use crate::infra::db::SqlError;
use crate::modules::ingest::content::duplicate_of_row;
use crate::modules::ingest::store::{self, NewBatch, NewDocument, NewProvenance};
use crate::modules::ingest::test_support::{TestProject, write_tx};
use crate::modules::ingest::{
    Effect, Fault, FaultPlan, IngestError, batch_list, batch_report, document_detail, document_list,
};
use crate::modules::project::ProjectSession;

fn show(batch: &str) -> BatchShowParams {
    BatchShowParams {
        batch: batch.to_string(),
        project: None,
        status: None,
        limit: None,
        offset: None,
    }
}

// ---------------------------------------------------------------------------------------------
// K7：读不了操作锁文件的批次显示为 unknown
// ---------------------------------------------------------------------------------------------

/// 项目目录里的操作锁文件（`project.db.op-<操作 ID>.lock`）。
fn lock_files(session: &ProjectSession) -> Vec<PathBuf> {
    fs::read_dir(&session.dir)
        .expect("项目目录")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name().is_some_and(|name| {
                let name = name.to_string_lossy();
                name.contains(".op-") && name.ends_with(".lock")
            })
        })
        .collect()
}

// REQ: ING-004
#[test]
fn ing_004_a_batch_whose_lock_file_is_unreadable_is_shown_as_unknown_and_the_rest_still_list() {
    let project = TestProject::new();
    // 一个已完成的导入。
    let finished = Tree::new();
    finished.write("done-a.txt", b"already imported a");
    finished.write("done-b.txt", b"already imported b");
    let done_report = import(&project.session, &request_for(&[finished.plain()])).report;
    assert_eq!(done_report.batch.state, codes::state::DONE);

    // 另一个导入在第一组提交之后被“杀掉”：登记与锁文件原样留下。
    let crashed_tree = Tree::new();
    for index in 0..16 {
        crashed_tree.write(
            &format!("c{index:02}.txt"),
            format!("crashed import content {index}").as_bytes(),
        );
    }
    let first = project.open_session();
    let plan = FaultPlan::new(|at| {
        if at == (Fault::AfterGroup { group: 0 }) {
            Effect::Crash
        } else {
            Effect::Continue
        }
    })
    .with_groups(4, 60_000);
    let mut request = request_for(&[crashed_tree.plain()]);
    request.fault = Some(plan.shared());
    try_import(&first, &request).expect_err("注入的崩溃");
    drop(first);

    // 读不了的锁文件：同名目录代替（以写方式打开任何平台都失败，而且不是“不存在”）。
    let locks = lock_files(&project.session);
    assert_eq!(locks.len(), 1, "{locks:?}");
    fs::remove_file(&locks[0]).expect("删锁文件");
    fs::create_dir(&locks[0]).expect("换成同名目录");

    // 重新打开：启动恢复读不了这个锁，留作警告，登记原样保留。
    let second = project.open_session();
    assert!(
        !second.db.warnings().is_empty(),
        "读不了的锁文件记成打开时的警告"
    );

    // 批次列表不整条失败：被杀的批次是 unknown，已完成的照常是 done。
    let list = batch_list(&second, &BatchListParams::default()).expect("批次列表照常");
    assert_eq!(list.total, 2);
    let states: Vec<(&str, &str)> = list
        .batches
        .iter()
        .map(|summary| {
            (
                summary.batch.batch_id.as_str(),
                summary.batch.state.as_str(),
            )
        })
        .collect();
    let crashed_state = states
        .iter()
        .find(|(id, _)| *id != done_report.batch.batch_id)
        .expect("被杀的批次")
        .1;
    assert_eq!(crashed_state, codes::state::UNKNOWN, "{states:?}");
    assert!(
        states
            .iter()
            .any(|(id, state)| *id == done_report.batch.batch_id && *state == codes::state::DONE),
        "{states:?}"
    );

    // 批次报告同样照常：@last 是被杀的那个，状态 unknown，计数是已提交的前几组。
    let last = batch_report(&second, &show("@last")).expect("批次报告照常");
    assert_eq!(last.batch.state, codes::state::UNKNOWN);
    assert!(last.counts.imported >= 4, "{:?}", last.counts);
    let done = batch_report(&second, &show(&done_report.batch.batch_id)).expect("已完成的批次");
    assert_eq!(done.batch.state, codes::state::DONE);

    // 严格的存活判断（续导、归档、删除据此做决定）仍然报错、不猜。
    assert!(
        second
            .db
            .live_op_targets(clairmap_contracts::audit::AuditAction::Import)
            .is_err()
    );

    // 问题消除（目录拿走）之后，同一条命令续导被杀的批次。
    fs::remove_dir(&locks[0]).expect("拿掉目录");
    let resumed = import(&second, &request_for(&[crashed_tree.plain()])).report;
    assert!(resumed.resumed);
    assert_eq!(resumed.counts.imported, 16);
    assert_eq!(resumed.batch.state, codes::state::DONE);
}

// ---------------------------------------------------------------------------------------------
// CLI-06：含糊匹配的候选总数
// ---------------------------------------------------------------------------------------------

fn add_batch(session: &ProjectSession, id: &str) {
    write_tx(session, |tx| {
        store::insert_batch(
            tx,
            &NewBatch {
                batch_id: id,
                kind: codes::kind::IMPORT,
                source: None,
                on_duplicate: "append",
            },
        )
    });
}

fn add_document(session: &ProjectSession, n: u32) -> String {
    let doc = format!("doc_{n:032x}");
    write_tx(session, |tx| -> Result<(), SqlError> {
        store::insert_document(
            tx,
            &NewDocument {
                document_id: &doc,
                object_id: &format!("{n:064x}"),
                sha256: &format!("{n:064x}"),
                size: 1,
            },
        )?;
        Ok(())
    });
    doc
}

// REQ: ING-004
#[test]
fn ing_004_an_ambiguous_batch_reports_the_real_total_and_lists_at_most_ten() {
    let project = TestProject::new();
    let session = &project.session;
    for index in 0..12 {
        add_batch(
            session,
            &format!("0190aaaa-0000-7000-8000-0000000000{index:02x}"),
        );
    }
    let error = batch_report(session, &show("0190aaaa")).expect_err("含糊");
    let text = error.to_string();
    match &error {
        IngestError::Ambiguous { ids, total } => {
            assert_eq!(ids.len(), 10, "至多列出 10 个");
            assert_eq!(*total, 12, "总数是真实的匹配数");
        }
        other => panic!("期望 Ambiguous，得到 {other:?}"),
    }
    assert!(
        text.contains("共 12 个匹配") && text.contains("列出前 10 个"),
        "{text}"
    );
    assert_eq!(error.class(), "ambiguous");

    // 恰好 10 个匹配：总数等于列出的个数。
    let fresh = TestProject::new();
    for index in 0..10 {
        add_batch(
            &fresh.session,
            &format!("0190bbbb-0000-7000-8000-0000000000{index:02x}"),
        );
    }
    match batch_report(&fresh.session, &show("0190bbbb")).expect_err("含糊") {
        IngestError::Ambiguous { ids, total } => assert_eq!((ids.len(), total), (10, 10)),
        other => panic!("期望 Ambiguous，得到 {other:?}"),
    }
}

// REQ: ING-004
#[test]
fn ing_004_an_ambiguous_document_prefix_reports_the_real_total_too() {
    let project = TestProject::new();
    let session = &project.session;
    // 12 个以 `doc_0000` 开头且共享更长前缀的文档，外加 3 个只共享 `doc_…0010` 的。
    for n in (1..=12).chain(0x100..=0x102) {
        add_document(session, n);
    }
    let detail = |prefix: &str| {
        document_detail(
            session,
            &DocShowParams {
                document: prefix.to_string(),
                project: None,
                content: false,
                limit: None,
                offset: None,
            },
        )
    };
    // `DocumentDetail` 不实现 `Debug`（`--content` 的块文本是资料内容），所以不能 `expect_err`
    match detail("doc_0000").err().expect("含糊") {
        IngestError::Ambiguous { ids, total } => {
            assert_eq!(ids.len(), 10);
            assert_eq!(total, 15, "超出上限时另数一次，写真实的个数");
            assert!(ids.iter().all(|id| id.starts_with("doc_0000")));
        }
        other => panic!("期望 Ambiguous，得到 {other:?}"),
    }
    // 只匹配 3 个：总数就是 3。
    match detail(&format!("doc_{:031x}", 0x10)).err().expect("含糊") {
        IngestError::Ambiguous { ids, total } => assert_eq!((ids.len(), total), (3, 3)),
        other => panic!("期望 Ambiguous，得到 {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// CLI-07：因为没有加 --recursive 而没有进入的子目录数
// ---------------------------------------------------------------------------------------------

fn tree_with_three_subdirectories() -> Tree {
    let tree = Tree::new();
    tree.write("a.txt", b"top level file a");
    tree.write("b.txt", b"top level file b");
    tree.write("s1/x.txt", b"inside s1");
    tree.write("s2/y.txt", b"inside s2");
    tree.mkdir("s3");
    tree
}

// REQ: ING-002
#[test]
fn ing_002_dirs_not_recursive_counts_subdirectories_that_were_not_entered() {
    let project = TestProject::new();
    let tree = tree_with_three_subdirectories();
    let mut request = request_for(&[tree.plain()]);
    request.params.recursive = false;
    let report = import(&project.session, &request).report;
    assert_eq!(report.counts.imported, 2);
    assert_eq!(report.counts.dirs_skipped, 3);
    assert_eq!(report.counts.dirs_not_recursive, 3);
    let listed = report
        .items
        .iter()
        .filter(|item| item.reason.as_deref() == Some(codes::reason::NOT_RECURSIVE))
        .count();
    assert_eq!(listed, 3);

    // `batch show` 与批次列表读到同样的数。
    let shown = batch_report(&project.session, &show(&report.batch.batch_id)).expect("批次报告");
    assert_eq!(shown.counts.dirs_not_recursive, 3);
    let list = batch_list(&project.session, &BatchListParams::default()).expect("批次列表");
    assert_eq!(list.batches[0].counts.dirs_not_recursive, 3);
}

// REQ: ING-002
#[test]
fn ing_002_dirs_not_recursive_does_not_depend_on_which_items_are_listed() {
    // `--max-items 0` 一条都不列，计数照旧；加上 `--recursive` 就一个也没有。
    let project = TestProject::new();
    let tree = tree_with_three_subdirectories();
    let mut request = request_for(&[tree.plain()]);
    request.params.recursive = false;
    request.params.max_items = Some(0);
    let report = import(&project.session, &request).report;
    assert!(report.items.is_empty(), "一条都不列");
    assert_eq!(report.counts.dirs_not_recursive, 3);

    let recursive = Tree::new();
    recursive.write("only/inside.txt", b"x");
    let again = import(&project.session, &request_for(&[recursive.plain()])).report;
    assert_eq!(again.counts.dirs_skipped, 0);
    assert_eq!(again.counts.dirs_not_recursive, 0);
    let value = serde_json::to_value(&again.counts).expect("序列化");
    assert!(value.get("dirs_not_recursive").is_none(), "为 0 时不输出");
}

// REQ: ING-002
#[test]
fn ing_002_the_walker_counts_not_recursive_directories_beyond_the_persist_cap_too() {
    let tree = Tree::new();
    tree.write("keep.txt", b"k");
    for index in 0..5 {
        tree.mkdir(&format!("sub{index}"));
    }
    let mut plan = plan_for(&params(&[tree.plain()]));
    plan.limits.skipped_items_cap = 2;
    let (items, summary) = walk_all(&plan);
    assert_eq!(summary.dirs_skipped, 5);
    assert_eq!(summary.omitted_skipped_dirs, 3, "留 2 个，其余只计数");
    assert_eq!(
        summary.omitted_not_recursive_dirs, 3,
        "没有逐条记录的也算“没有进入的子目录”"
    );
    assert_eq!(items.len(), 1 + 2);
}

// ---------------------------------------------------------------------------------------------
// K5：文档摘要的首次来源
// ---------------------------------------------------------------------------------------------

fn provenance<'a>(
    id: &'a str,
    doc: &'a str,
    source: Option<&'a str>,
    origin_url: Option<&'a str>,
) -> NewProvenance<'a> {
    NewProvenance {
        provenance_id: id,
        batch_id: "0190aaaa-0000-7000-8000-0000000000b1",
        document_id: doc,
        method: codes::method::FILE,
        ordinal: 0,
        parent_document_id: None,
        relation: None,
        rel_path: None,
        abs_path: Some("D:\\data\\a.txt"),
        path_raw: None,
        file_name: Some("a.txt"),
        size: Some(1),
        file_modified_ms: None,
        file_created_ms: None,
        source,
        origin_url,
        referrer_url: None,
        zone_id: Some(3),
        zone_raw: None,
    }
}

// REQ: ING-008
#[test]
fn ing_008_the_document_summary_takes_the_download_address_as_an_automatic_first_source() {
    let project = TestProject::new();
    let session = &project.session;
    let url = "https://example.invalid/download?token=SECRET";
    let (auto, typed, none) = (
        add_document(session, 1),
        add_document(session, 2),
        add_document(session, 3),
    );
    write_tx(session, |tx| -> Result<(), SqlError> {
        store::insert_provenance(tx, &provenance("prv_auto", &auto, None, Some(url)))?;
        store::insert_provenance(
            tx,
            &provenance("prv_typed", &typed, Some("客户 IT"), Some(url)),
        )?;
        store::insert_provenance(tx, &provenance("prv_none", &none, None, None))?;
        Ok(())
    });

    let list = document_list(session, &DocListParams::default()).expect("文档列表");
    let of = |id: &str| {
        list.documents
            .iter()
            .find(|summary| summary.document_id == id)
            .unwrap_or_else(|| panic!("没有 {id}"))
    };
    // 用户没填来源而有下载地址：取下载地址，标记自动。
    assert_eq!(of(&auto).first_source.as_deref(), Some(url));
    assert!(of(&auto).first_source_auto);
    // 用户填了来源：用用户的，不是自动。
    assert_eq!(of(&typed).first_source.as_deref(), Some("客户 IT"));
    assert!(!of(&typed).first_source_auto);
    // 都没有：没有来源。
    assert_eq!(of(&none).first_source, None);
    assert!(!of(&none).first_source_auto);

    // 序列化：自动时输出标记，否则不输出。
    let value = serde_json::to_value(&list).expect("序列化");
    let json_of = |id: &str| {
        value["documents"]
            .as_array()
            .expect("数组")
            .iter()
            .find(|doc| doc["document_id"] == id)
            .expect("文档")
            .clone()
    };
    assert_eq!(json_of(&auto)["first_source_auto"], true);
    assert!(json_of(&typed).get("first_source_auto").is_none());
    assert!(json_of(&none).get("first_source").is_none());

    // `doc show` 的摘要与它的首次出处同一规则。
    let detail = document_detail(
        session,
        &DocShowParams {
            document: auto.clone(),
            project: None,
            content: false,
            limit: None,
            offset: None,
        },
    )
    .expect("文档详情");
    assert!(detail.document.first_source_auto);
    let first = detail.first_provenance.expect("首次出处");
    assert_eq!(first.source.as_deref(), Some(url));
    assert!(first.source_auto);
}

// REQ: ING-008
#[test]
fn ing_008_duplicate_of_takes_the_download_address_as_an_automatic_first_source() {
    // “与谁重复”（重复项条目、随手记的重复提醒共用）与出处条目、文档摘要同一条规则。
    let project = TestProject::new();
    let session = &project.session;
    let url = "https://example.invalid/download?token=SECRET";
    let (auto, typed, none) = (
        add_document(session, 11),
        add_document(session, 12),
        add_document(session, 13),
    );
    write_tx(session, |tx| -> Result<(), SqlError> {
        store::insert_provenance(tx, &provenance("prv_dup_auto", &auto, None, Some(url)))?;
        store::insert_provenance(
            tx,
            &provenance("prv_dup_typed", &typed, Some("客户 IT"), Some(url)),
        )?;
        store::insert_provenance(tx, &provenance("prv_dup_none", &none, None, None))?;
        Ok(())
    });
    let info_of = |document: &str| {
        let first = session
            .db
            .read(|view| store::first_provenance(view, document, None))
            .expect("首次出处")
            .expect("有首次出处");
        duplicate_of_row(document, &first)
    };

    // 用户没填来源而有下载地址：取下载地址，标记自动。
    let info = info_of(&auto);
    assert_eq!(info.first_source.as_deref(), Some(url));
    assert!(info.first_source_auto);
    // 用户填了来源：用用户的，不是自动。
    let info = info_of(&typed);
    assert_eq!(info.first_source.as_deref(), Some("客户 IT"));
    assert!(!info.first_source_auto);
    // 都没有：没有来源。
    let info = info_of(&none);
    assert_eq!(info.first_source, None);
    assert!(!info.first_source_auto);

    // 序列化：自动时输出标记，否则不输出；与文档摘要一致。
    let json = |document: &str| serde_json::to_value(info_of(document)).expect("序列化");
    assert_eq!(json(&auto)["first_source_auto"], true);
    assert_eq!(json(&auto)["first_source"], url);
    assert!(json(&typed).get("first_source_auto").is_none());
    assert!(json(&none).get("first_source").is_none());
    let list = document_list(session, &DocListParams::default()).expect("文档列表");
    for document in &list.documents {
        if [&auto, &typed, &none].contains(&&document.document_id) {
            let info = info_of(&document.document_id);
            assert_eq!(document.first_source, info.first_source);
            assert_eq!(document.first_source_auto, info.first_source_auto);
        }
    }
}
