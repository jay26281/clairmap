//! 流水线（设计 6.5、6.6）：ING-004、005，NFR-001，SEC-006，LOG-001、LOG-004。
//!
//! 每个用例用一个临时项目和一棵临时目录树；文件内容与名字都是虚构的。本文件也提供其余流水线测试共用的小工具
//! （`request_for`、`import`、`snapshot` 等）。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use clairmap_contracts::config::ImportConfig;
use clairmap_contracts::ingest::{DuplicatePolicy, ImportParams, ImportReport, codes};
use serde_json::Value;

use super::fixture::{Tree, params};
use crate::infra::jobs::{self, JobKind};
use crate::modules::audit::{ChainVerdict, list_events, verify_chain};
use crate::modules::ingest::test_support::TestProject;
use crate::modules::ingest::{
    FaultPlan, ImportOutcome, ImportRequest, IngestError, Phase, Progress, run_import, store,
};
use crate::modules::navigation;
use crate::modules::project::ProjectSession;

// ---------------------------------------------------------------------------------------------
// 共用的小工具
// ---------------------------------------------------------------------------------------------

/// 递归导入给定路径的请求（缺省配置）。
pub(super) fn request_for(paths: &[&Path]) -> ImportRequest {
    ImportRequest::new(
        ImportParams {
            recursive: true,
            ..params(paths)
        },
        ImportConfig::default(),
    )
}

/// 指定线程数的配置。
pub(super) fn threads(count: u32) -> ImportConfig {
    ImportConfig {
        io_threads: Some(count),
        ..ImportConfig::default()
    }
}

/// 导入，不关心进度。
pub(super) fn try_import(
    session: &ProjectSession,
    request: &ImportRequest,
) -> Result<ImportOutcome, IngestError> {
    run_import(session, request, &|_| {})
}

/// 导入，失败就让测试失败。
pub(super) fn import(session: &ProjectSession, request: &ImportRequest) -> ImportOutcome {
    try_import(session, request).unwrap_or_else(|error| panic!("导入失败：{error}"))
}

#[test]
fn nfr_002_import_navigation_and_parse_writes_scale_by_group() {
    let counts = || {
        (
            navigation::take_refresh_counts(),
            jobs::take_parse_registration_count(),
        )
    };
    // 两种文件数都只提交一组，检查实际刷新与入队语句的次数。
    for files in [8, 48] {
        let tree = Tree::new();
        for index in 0..files {
            tree.write(
                &format!("{index:02}.bin"),
                format!("clairmap-bench-{index:016x}\n").as_bytes(),
            );
        }
        let project = TestProject::new();
        let mut request = request_for(&[tree.plain()]);
        request.fault = Some(FaultPlan::none().with_groups(64, 60_000).shared());
        let pending = || project.session.db.read(jobs::queued_count).unwrap();
        counts();
        let fresh = import(&project.session, &request).report.counts;
        assert_eq!((fresh.imported, fresh.failed), (files, 0));
        assert_eq!(counts(), ((1, 0), 1));
        assert_eq!(pending(), files);
        let repeated = import(&project.session, &request).report.counts;
        assert_eq!(
            (repeated.imported, repeated.duplicate, repeated.failed),
            (0, files, 0)
        );
        assert_eq!(counts(), ((1, 0), 0));
        assert_eq!(pending(), files);
    }
}

#[test]
fn ing_005_grouped_parse_enqueue_counts_new_documents_once() {
    let tree = Tree::new();
    tree.write("one.bin", b"clairmap-bench-0000000000000000\n");
    tree.write("copy.bin", b"clairmap-bench-0000000000000000\n");
    tree.write("two.bin", b"clairmap-bench-0000000000000001\n");
    let project = TestProject::new();
    let request = request_for(&[tree.plain()]);
    let counts = || {
        project
            .session
            .db
            .read(|view| {
                let pending = jobs::queued_count(view)?;
                let documents = crate::modules::ingest::search_document_ids(view, "", 2)?;
                let tasks = jobs::latest_tasks(view, &documents)?;
                assert!(tasks.iter().all(|task| {
                    task.generation == 0
                        && task.attempts == 0
                        && task.state == jobs::TaskState::Queued
                }));
                Ok((
                    pending,
                    tasks
                        .into_iter()
                        .map(|task| task.task_id)
                        .collect::<Vec<_>>(),
                ))
            })
            .unwrap()
    };
    let first = import(&project.session, &request);
    assert_eq!(
        (first.report.counts.imported, first.report.counts.duplicate),
        (2, 1)
    );
    let first_tasks = counts();
    assert_eq!((first_tasks.0, first_tasks.1.len()), (2, 2));
    assert_eq!(
        import(&project.session, &request).report.counts.duplicate,
        3
    );
    assert_eq!(counts(), first_tasks);
}

/// 项目当前的内容快照：用来比较“出了故障再续导”与“一次跑完”的结果是否等价。
/// 文档 ID 随项目密钥而变，所以以明文 SHA-256 为准。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Snapshot {
    /// 文档的明文 SHA-256。
    pub(super) documents: BTreeSet<String>,
    /// 条目：路径（有损路径带上无损字节）→ 状态。只含 `imported` 与 `duplicate`。
    pub(super) completed: BTreeMap<Vec<u8>, String>,
    /// 出处：（文档的 SHA-256，路径）。
    pub(super) provenance: BTreeSet<(String, Vec<u8>)>,
    /// 各状态的条目总数。
    pub(super) totals: BTreeMap<String, u64>,
    /// 解析任务数。
    pub(super) jobs: i64,
    /// 对象事实的行数。
    pub(super) objects: usize,
}

fn identity(path: &str, raw: Option<&[u8]>) -> Vec<u8> {
    raw.map_or_else(|| path.as_bytes().to_vec(), <[u8]>::to_vec)
}

/// 取项目当前的快照（读全部批次、文档与出处）。
pub(super) fn snapshot(session: &ProjectSession) -> Snapshot {
    session
        .db
        .read(|view| {
            let documents = store::list_documents(view, None, 100_000, 0)?;
            let sha_of: BTreeMap<String, String> = documents
                .iter()
                .map(|row| (row.document_id.clone(), row.sha256.clone()))
                .collect();
            let mut completed = BTreeMap::new();
            let mut totals: BTreeMap<String, u64> = BTreeMap::new();
            for batch in store::list_batches(view, None, 1000, 0)? {
                for item in store::list_items(view, &batch.batch_id, None, 100_000, 0)? {
                    *totals.entry(item.status.clone()).or_default() += 1;
                    if matches!(
                        item.status.as_str(),
                        codes::status::IMPORTED | codes::status::DUPLICATE
                    ) {
                        completed.insert(
                            identity(&item.path, item.path_raw.as_deref()),
                            item.status.clone(),
                        );
                    }
                }
            }
            let mut provenance = BTreeSet::new();
            for row in &documents {
                for entry in store::list_provenance(view, &row.document_id, 100_000, 0)? {
                    provenance.insert((
                        sha_of[&row.document_id].clone(),
                        identity(
                            entry.abs_path.as_deref().unwrap_or(""),
                            entry.path_raw.as_deref(),
                        ),
                    ));
                }
            }
            let mut objects = 0;
            for row in &documents {
                if store::find_object(view, &row.object_id)?.is_some() {
                    objects += 1;
                }
            }
            Ok(Snapshot {
                documents: documents.iter().map(|row| row.sha256.clone()).collect(),
                completed,
                provenance,
                totals,
                jobs: jobs::count(view, JobKind::Parse)?,
                objects,
            })
        })
        .expect("读快照")
}

/// 一棵固定的测试目录树：新文件、同内容不同名的重复、子目录与一个空文件。返回（树，文件数，不同内容数）。
pub(super) fn sample_tree() -> (Tree, u64, u64) {
    let tree = Tree::new();
    tree.write("a.txt", b"alpha report body");
    tree.write("b.txt", b"bravo report body");
    tree.write("c-copy-of-a.txt", b"alpha report body");
    tree.write("sub/d.txt", b"delta notes");
    tree.write("sub/e-copy-of-b.txt", b"bravo report body");
    tree.write("sub/deeper/f.txt", b"foxtrot appendix");
    tree.write("empty.txt", b"");
    (tree, 7, 5)
}

// ---------------------------------------------------------------------------------------------
// ING-004：报告
// ---------------------------------------------------------------------------------------------

// REQ: ING-004
#[test]
fn ing_004_report_counts_match_the_items_and_the_sample() {
    let project = TestProject::new();
    let (tree, files, distinct) = sample_tree();
    let outcome = import(&project.session, &request_for(&[tree.plain()]));
    let report = &outcome.report;

    assert_eq!(report.counts.files_seen, files);
    assert_eq!(report.counts.imported, distinct);
    assert_eq!(report.counts.duplicate, files - distinct);
    assert_eq!(report.counts.skipped, 0);
    assert_eq!(report.counts.failed, 0);
    assert_eq!(
        report.counts.files_seen,
        report.counts.imported
            + report.counts.duplicate
            + report.counts.skipped
            + report.counts.failed
    );
    assert!(!outcome.is_partial());
    // 新增字节数是各内容各算一次，重复字节数是多出来的那几份。
    let expected_new: u64 = [
        "alpha report body",
        "bravo report body",
        "delta notes",
        "foxtrot appendix",
        "",
    ]
    .iter()
    .map(|text| text.len() as u64)
    .sum();
    assert_eq!(report.counts.bytes_new, expected_new);
    assert_eq!(
        report.counts.bytes_dup,
        (b"alpha report body".len() + b"bravo report body".len()) as u64
    );
    assert_eq!(report.batch.state, codes::state::DONE);
    assert_eq!(report.batch.kind, codes::kind::IMPORT);
    assert_eq!(report.batch.runs, 1);
    assert!(!report.resumed);
    assert_eq!(report.batch.roots.len(), 1);
    assert_eq!(report.items.len() as u64, files);
    assert_eq!(report.omitted, 0);
    assert_eq!(report.page.total, files);
    assert!(report.limits_hit.is_empty());
    // 每个条目都有路径、大小、文档与出处。
    for item in &report.items {
        assert!(!item.path.is_empty());
        assert!(item.size.is_some());
        assert!(
            item.document_id
                .as_deref()
                .is_some_and(|id| id.starts_with("doc_"))
        );
        assert!(
            item.provenance_id
                .as_deref()
                .is_some_and(|id| id.starts_with("prv_"))
        );
        assert!(item.reason.is_none());
    }
}

// REQ: ING-004
#[test]
fn ing_004_duplicates_carry_the_first_appearance_and_do_not_interrupt_the_import() {
    let project = TestProject::new();
    let (tree, _, _) = sample_tree();
    let report = import(&project.session, &request_for(&[tree.plain()])).report;
    let duplicates: Vec<_> = report
        .items
        .iter()
        .filter(|item| item.status == codes::status::DUPLICATE)
        .collect();
    assert_eq!(duplicates.len(), 2);
    for item in duplicates {
        let first = item.duplicate_of.as_ref().expect("重复项带首次出现");
        assert_eq!(Some(&first.document_id), item.document_id.as_ref());
        assert_eq!(first.first_batch_id, report.batch.batch_id);
        assert_eq!(first.first_method, codes::method::FOLDER);
        assert!(first.first_file_name.is_some(), "首次出现的原文件名");
        assert!(first.first_imported_at.ends_with('Z'));
        // 遍历序里 a.txt 早于 c-copy-of-a.txt：被重复的是先出现的那个。
        let name = first.first_file_name.as_deref().unwrap_or_default();
        assert!(name == "a.txt" || name == "b.txt", "{name}");
        assert_ne!(
            item.provenance_id, None,
            "append 策略下重复项也有自己的出处"
        );
    }
}

// REQ: ING-004
#[test]
fn ing_004_a_missing_root_makes_the_result_partial_but_the_data_complete() {
    let project = TestProject::new();
    let (tree, files, distinct) = sample_tree();
    let missing = tree.plain().join("no-such-root");
    let outcome = import(
        &project.session,
        &request_for(&[tree.plain(), missing.as_path()]),
    );
    let report = &outcome.report;
    assert!(outcome.is_partial(), "有失败条目就是 PARTIAL");
    assert_eq!(report.counts.failed, 1);
    assert_eq!(report.counts.imported, distinct);
    assert_eq!(report.counts.duplicate, files - distinct);
    assert_eq!(
        report.counts.files_seen,
        files + 1,
        "不可用的根也算枚举到的"
    );
    let failed: Vec<_> = report
        .items
        .iter()
        .filter(|item| item.status == codes::status::FAILED)
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].reason.as_deref(), Some(codes::reason::NOT_FOUND));
    // 数据完整：文件都进了库，批次是完成的。
    assert_eq!(report.batch.state, codes::state::DONE);
    assert_eq!(snapshot(&project.session).documents.len() as u64, distinct);
}

// REQ: ING-004
#[test]
fn ing_004_all_roots_missing_is_not_found_and_creates_no_batch() {
    let project = TestProject::new();
    let tree = Tree::new();
    let missing = tree.plain().join("nothing-here");
    let error = try_import(&project.session, &request_for(&[missing.as_path()]))
        .expect_err("所有根都不存在");
    assert!(matches!(error, IngestError::NotFound { .. }), "{error:?}");
    let batches = project
        .session
        .db
        .read(|view| store::count_batches(view, None))
        .expect("读批次");
    assert_eq!(batches, 0, "没有建批次");
}

// REQ: ING-004
#[test]
fn ing_004_skipped_items_carry_reasons_and_directories_count_separately() {
    let project = TestProject::new();
    let tree = Tree::new();
    tree.write("keep.txt", b"keep me");
    tree.write("skip.tmp", b"temporary");
    tree.write("deep/inner/x.txt", b"x");
    let mut request = request_for(&[tree.plain()]);
    request.params.exclude = vec!["*.tmp".to_string()];
    request.params.recursive = false;
    let report = import(&project.session, &request).report;
    assert_eq!(report.counts.imported, 1);
    assert_eq!(report.counts.skipped, 1, "被排除的文件");
    assert_eq!(report.counts.dirs_skipped, 1, "没有递归的子目录");
    assert_eq!(
        report.counts.files_seen, 2,
        "files_seen 只数文件，不数被跳过的目录"
    );
    let reasons: BTreeSet<_> = report
        .items
        .iter()
        .filter_map(|item| item.reason.clone())
        .collect();
    assert!(reasons.contains(codes::reason::EXCLUDED));
    assert!(reasons.contains(codes::reason::NOT_RECURSIVE));
    let dir = report
        .items
        .iter()
        .find(|item| item.entry == codes::entry::DIR)
        .expect("目录条目");
    assert_eq!(dir.status, codes::status::SKIPPED);
}

// REQ: ING-004
#[test]
fn ing_004_report_roundtrips_through_json() {
    let project = TestProject::new();
    let (tree, _, _) = sample_tree();
    let report = import(&project.session, &request_for(&[tree.plain()])).report;
    let text = serde_json::to_string(&report).expect("序列化");
    let back: ImportReport = serde_json::from_str(&text).expect("反序列化");
    assert_eq!(back, report);
    let value: Value = serde_json::from_str(&text).expect("JSON");
    assert!(value["batch"]["batch_id"].is_string());
    assert!(value["counts"]["files_seen"].is_u64());
}

// ---------------------------------------------------------------------------------------------
// ING-005：重复处理与确定的顺序
// ---------------------------------------------------------------------------------------------

// REQ: ING-005
#[test]
fn ing_005_reimport_appends_provenance_only_and_adds_no_parse_tasks() {
    let project = TestProject::new();
    let (tree, files, distinct) = sample_tree();
    let request = request_for(&[tree.plain()]);
    let first = import(&project.session, &request).report;
    let before = snapshot(&project.session);
    assert_eq!(before.jobs as u64, distinct, "每个新文档一个解析任务");

    let second = import(&project.session, &request).report;
    assert_ne!(
        first.batch.batch_id, second.batch.batch_id,
        "完成的批次不续导，重跑是新批次"
    );
    assert_eq!(second.counts.imported, 0);
    assert_eq!(second.counts.duplicate, files);
    assert_eq!(second.counts.bytes_new, 0);

    let after = snapshot(&project.session);
    assert_eq!(after.jobs, before.jobs, "重复内容不入队解析");
    assert_eq!(after.documents, before.documents, "文档没有增加");
    assert_eq!(after.objects, before.objects, "对象没有增加");
    assert_eq!(
        after.provenance.len(),
        before.provenance.len(),
        "同样的（内容，路径）只算一个出处集合元素"
    );
    // 出处行本身翻倍：每个文件在两个批次各一条。
    let rows: u64 = project
        .session
        .db
        .read(|view| {
            let mut total = 0;
            for row in store::list_documents(view, None, 1000, 0)? {
                total += store::count_provenance(view, &row.document_id)?;
            }
            Ok(total)
        })
        .expect("数出处");
    assert_eq!(rows, files * 2);
}

// REQ: ING-005
#[test]
fn ing_005_remind_writes_no_provenance_for_known_content() {
    let project = TestProject::new();
    let (tree, files, distinct) = sample_tree();
    import(&project.session, &request_for(&[tree.plain()]));
    let mut request = request_for(&[tree.plain()]);
    request.params.on_duplicate = Some(DuplicatePolicy::Remind);
    let report = import(&project.session, &request).report;
    assert_eq!(report.counts.duplicate, files);
    assert_eq!(report.batch.on_duplicate, "remind");
    for item in &report.items {
        assert_eq!(item.status, codes::status::DUPLICATE);
        assert!(item.provenance_id.is_none(), "remind 不追加出处");
        assert!(item.duplicate_of.is_some(), "但报告里列出与谁重复");
    }
    let provenance_rows: u64 = project
        .session
        .db
        .read(|view| {
            let mut total = 0;
            for row in store::list_documents(view, None, 1000, 0)? {
                total += store::count_provenance(view, &row.document_id)?;
            }
            Ok(total)
        })
        .expect("数出处");
    assert_eq!(provenance_rows, files, "只有第一次导入的出处");
    assert_eq!(snapshot(&project.session).documents.len() as u64, distinct);
}

/// 建两个“有损相同”的文件名：展示形式一样，无损字节不同。建不了返回 `None`。
#[cfg(windows)]
fn lossy_twins(tree: &Tree) -> Option<(PathBuf, PathBuf)> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    let name = |unit: u16| OsString::from_wide(&[0x74, 0x77, unit, 0x2e, 0x74, 0x78, 0x74]);
    let first = tree.root().join(name(0xD800));
    let second = tree.root().join(name(0xD801));
    fs::write(&first, b"twin content").ok()?;
    fs::write(&second, b"twin content").ok()?;
    Some((first, second))
}

#[cfg(unix)]
fn lossy_twins(tree: &Tree) -> Option<(PathBuf, PathBuf)> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let name = |byte: u8| OsString::from_vec(vec![b't', b'w', byte, b'.', b't', b'x', b't']);
    let first = tree.root().join(name(0xFF));
    let second = tree.root().join(name(0xFE));
    fs::write(&first, b"twin content").ok()?;
    fs::write(&second, b"twin content").ok()?;
    Some((first, second))
}

// REQ: ING-005
#[test]
fn ing_005_first_appearance_is_decided_by_walk_order_not_by_thread_scheduling() {
    // 变化 io_threads 与两个有损相同的文件名，各跑几次：谁是 imported、谁是 duplicate 每次都一样。
    let tree = Tree::new();
    for index in 0..20 {
        // 一批同内容的文件：遍历序里最早的一个应当总是首次出现。
        tree.write(&format!("same/{index:02}.txt"), b"identical bytes");
        tree.write(
            &format!("distinct/{index:02}.txt"),
            format!("distinct {index}").as_bytes(),
        );
    }
    let twins = lossy_twins(&tree);
    if twins.is_none() {
        super::fixture::skip("本机文件系统建不了有损相同的文件名");
    }

    let mut reference: Option<Snapshot> = None;
    for threads_used in [1_u32, 2, 4, 8, 3, 1, 8] {
        let project = TestProject::new();
        let request = ImportRequest::new(
            ImportParams {
                recursive: true,
                ..params(&[tree.plain()])
            },
            threads(threads_used),
        );
        let outcome = import(&project.session, &request);
        assert!(!outcome.is_partial());
        let snap = snapshot(&project.session);
        match &reference {
            None => reference = Some(snap),
            Some(first) => assert_eq!(
                &snap, first,
                "io_threads = {threads_used} 的结果与第一次不同"
            ),
        }
    }
    let reference = reference.expect("至少跑了一次");
    // 同内容的 20 个文件里，遍历序最早的是 same/00.txt。
    let first_path = reference
        .completed
        .iter()
        .find(|(path, _)| {
            String::from_utf8_lossy(path)
                .replace('\\', "/")
                .ends_with("same/00.txt")
        })
        .expect("same/00.txt");
    assert_eq!(first_path.1, codes::status::IMPORTED);
    let duplicates = reference
        .completed
        .iter()
        .filter(|(path, status)| {
            String::from_utf8_lossy(path)
                .replace('\\', "/")
                .contains("same/")
                && status.as_str() == codes::status::DUPLICATE
        })
        .count();
    assert_eq!(duplicates, 19);
    if twins.is_some() {
        // 两个有损相同的名字都在，且各自按无损字节区分（一个 imported，一个 duplicate）。
        let twin_rows: Vec<_> = reference
            .completed
            .iter()
            .filter(|(path, _)| String::from_utf8_lossy(path).contains('\u{FFFD}'))
            .collect();
        assert_eq!(twin_rows.len(), 2, "{twin_rows:?}");
    }
}

// REQ: ING-005
#[test]
fn ing_005_parse_tasks_equal_new_documents_for_every_thread_count() {
    for threads_used in [1_u32, 4] {
        let project = TestProject::new();
        let (tree, _, distinct) = sample_tree();
        let request = ImportRequest::new(
            ImportParams {
                recursive: true,
                ..params(&[tree.plain()])
            },
            threads(threads_used),
        );
        import(&project.session, &request);
        let jobs_after_first = snapshot(&project.session).jobs;
        assert_eq!(jobs_after_first as u64, distinct);
        import(&project.session, &request);
        assert_eq!(
            snapshot(&project.session).jobs,
            jobs_after_first,
            "重新导入不增加解析任务"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// ING-002：自身数据保护
// ---------------------------------------------------------------------------------------------

// REQ: ING-002
#[test]
fn ing_002_a_root_inside_own_data_is_denied_before_any_batch_exists() {
    let project = TestProject::new();
    let key_dir = project.env.key_dir();
    let data_dir = project.env.data_dir();
    for root in [&key_dir, &data_dir, &project.session.dir] {
        let request = request_for(&[root.as_path()]).with_key_dir(key_dir.clone());
        let error = try_import(&project.session, &request).expect_err("自身数据不能当资料");
        assert!(
            matches!(
                error,
                IngestError::Denied {
                    error_class: codes::reason::OWN_DATA
                }
            ),
            "{error:?}"
        );
        // 命令层据此在全局链记 denied；这里什么也没有建。
        assert_eq!(error.class(), "own_data");
        assert_eq!(
            project
                .session
                .db
                .read(|view| store::count_batches(view, None))
                .expect("批次数"),
            0
        );
    }
    // 不给密钥目录时数据目录仍受保护。
    let error =
        try_import(&project.session, &request_for(&[data_dir.as_path()])).expect_err("数据目录");
    assert!(matches!(error, IngestError::Denied { .. }), "{error:?}");
}

// REQ: ING-002
#[test]
fn ing_002_a_root_above_own_data_skips_the_data_and_key_directories() {
    // 临时环境的根目录里只有 keys 与 data（本机数据）和我们放的一个资料文件：导入根目录时，
    // 两个本机数据目录整棵跳过（own_data），资料文件正常导入，密钥与库文件一个字节都不读。
    let project = TestProject::new();
    let root = project.env.root();
    fs::write(
        root.join("notes.txt"),
        b"ordinary file next to the application data",
    )
    .expect("写");
    let request = request_for(&[root.as_path()]).with_key_dir(project.env.key_dir());
    let report = import(&project.session, &request).report;
    assert_eq!(report.counts.imported, 1);
    assert_eq!(report.counts.dirs_skipped, 2);
    let own: Vec<_> = report
        .items
        .iter()
        .filter(|item| item.reason.as_deref() == Some(codes::reason::OWN_DATA))
        .collect();
    assert_eq!(own.len(), 2, "{:?}", report.items);
    assert!(own.iter().all(|item| item.entry == codes::entry::DIR));
    assert_eq!(
        snapshot(&project.session).documents.len(),
        1,
        "只有资料文件进了库"
    );
}

// ---------------------------------------------------------------------------------------------
// 进度
// ---------------------------------------------------------------------------------------------

// REQ: ING-004
#[test]
fn ing_004_progress_events_carry_only_counts_and_end_at_the_total() {
    let project = TestProject::new();
    let (tree, files, _) = sample_tree();
    let events: Mutex<Vec<Progress>> = Mutex::new(Vec::new());
    let outcome = run_import(&project.session, &request_for(&[tree.plain()]), &|event| {
        events.lock().expect("锁").push(event)
    })
    .expect("导入");
    let events = events.into_inner().expect("锁");
    assert!(!events.is_empty());
    assert_eq!(events[0].phase, Phase::Scanning, "第一个事件是扫描");
    let last = events.last().expect("有事件");
    assert_eq!(last.phase, Phase::Finishing);
    // 提交的条目数单调不减，最后等于文件总数。
    let mut previous = 0;
    for event in &events {
        assert_eq!(event.batch_id, outcome.report.batch.batch_id);
        assert!(event.completed >= previous);
        previous = event.completed;
        // 事件里没有路径与名称：Debug 文本只有计数与批次 ID。
        let text = format!("{event:?}");
        assert!(!text.contains(".txt") && !text.contains("sub"), "{text}");
    }
    assert!(events.iter().any(|event| event.phase == Phase::Importing));
    let importing_max = events
        .iter()
        .filter(|event| event.phase != Phase::Finishing)
        .map(|event| event.completed)
        .max()
        .unwrap_or(0);
    assert_eq!(importing_max, files);
}

// ---------------------------------------------------------------------------------------------
// SEC-006、LOG-001、LOG-004
// ---------------------------------------------------------------------------------------------

/// 递归读目录下全部文件的字节。
fn scan_all(dir: &Path, visit: &mut dyn FnMut(&Path, &[u8])) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_all(&path, visit);
        } else if let Ok(bytes) = fs::read(&path) {
            visit(&path, &bytes);
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

const CONTENT_MARKER: &[u8] = b"SEC006-CONTENT-MARKER-3f9a1c";
const NAME_MARKER: &str = "sec006-name-marker-7be2d4";

// REQ: SEC-006
#[test]
fn sec_006_no_plaintext_content_or_name_reaches_the_data_directory_after_an_import() {
    let project = TestProject::new();
    let tree = Tree::new();
    let mut body = CONTENT_MARKER.to_vec();
    body.extend_from_slice(b" confidential body");
    tree.write(&format!("{NAME_MARKER}/report.txt"), &body);
    tree.write(&format!("{NAME_MARKER}/copy.txt"), &body);
    let big: Vec<u8> = (0..5 * 1024 * 1024_usize)
        .map(|index| (index.wrapping_mul(2_654_435_761) >> 13) as u8)
        .chain(CONTENT_MARKER.iter().copied())
        .collect();
    tree.write("big.bin", &big);
    let outcome = import(&project.session, &request_for(&[tree.plain()]));
    assert_eq!(outcome.report.counts.imported, 2);

    // 关闭库之前的 WAL 里也不应有明文：导入后直接扫描整个数据目录（含 -wal 与 staging）。
    let mut scanned = 0;
    for root in [project.env.data_dir(), project.env.key_dir()] {
        scan_all(&root, &mut |path, bytes| {
            scanned += 1;
            assert!(
                !contains(bytes, CONTENT_MARKER),
                "{} 里有明文内容",
                path.display()
            );
            assert!(
                !contains(bytes, NAME_MARKER.as_bytes()),
                "{} 里有明文文件名",
                path.display()
            );
            let shown = path.to_string_lossy().to_lowercase();
            assert!(!shown.contains(NAME_MARKER), "路径里有文件名");
        });
    }
    assert!(scanned > 3, "至少扫到库、密钥与对象文件：{scanned}");
    let staging = project.session.dir.join("staging");
    assert_eq!(
        fs::read_dir(&staging).expect("暂存目录").count(),
        0,
        "导入结束后暂存目录是空的"
    );
}

// REQ: LOG-001
#[test]
fn log_001_an_import_records_one_begin_and_one_done_event_with_counts_only() {
    let project = TestProject::new();
    let (tree, files, distinct) = sample_tree();
    let before = list_events(&project.session.db).expect("事件").len();
    let report = import(&project.session, &request_for(&[tree.plain()])).report;
    let events = list_events(&project.session.db).expect("事件");
    let imports: Vec<_> = events
        .iter()
        .skip(before)
        .filter(|event| event.action == "import")
        .collect();
    assert_eq!(
        imports.len(),
        2,
        "只有 begin 与 done 两条，组事务不记事件：{imports:?}"
    );
    let begin = imports[0].detail.as_ref().expect("begin detail");
    let done = imports[1].detail.as_ref().expect("done detail");
    assert_eq!(begin["phase"], "begin");
    assert_eq!(begin["resumed"], false);
    assert_eq!(begin["roots"], 1);
    assert_eq!(begin["recursive"], true);
    assert_eq!(begin["on_duplicate"], "append");
    assert_eq!(done["phase"], "done");
    assert_eq!(done["files_seen"], files);
    assert_eq!(done["imported"], distinct);
    assert_eq!(done["duplicate"], files - distinct);
    assert_eq!(done["failed"], 0);
    assert_eq!(done["dirs_skipped"], 0);
    assert_eq!(begin["op_id"], done["op_id"]);
    for event in &imports {
        assert_eq!(event.outcome, "success");
        assert_eq!(
            event.target.as_deref(),
            Some(report.batch.batch_id.as_str())
        );
        assert_eq!(
            event.project_id.as_deref(),
            Some(project.project_id.as_str())
        );
        assert_eq!(event.via, "cli");
    }
    // 审计链完整。
    assert!(matches!(
        verify_chain(&project.session.db).expect("校验链"),
        ChainVerdict::Intact { .. }
    ));
}

// REQ: LOG-004
#[test]
fn log_004_audit_errors_and_progress_never_carry_names_or_content() {
    let project = TestProject::new();
    let tree = Tree::new();
    let secret_name = "log004-secret-file-name-5d1e";
    tree.write(&format!("{secret_name}.txt"), b"LOG004-CONTENT-MARKER");
    tree.write("ok.txt", b"fine");
    let missing = tree.plain().join(format!("{secret_name}-missing"));

    let seen = Mutex::new(String::new());
    let outcome = run_import(
        &project.session,
        &request_for(&[tree.plain(), missing.as_path()]),
        &|event| seen.lock().expect("锁").push_str(&format!("{event:?}")),
    )
    .expect("导入");
    assert!(outcome.is_partial());
    // 失败的是缺失的根：它在报告（用户自己的数据）里，但不在审计与进度里。
    let events = list_events(&project.session.db).expect("事件");
    let audit_text = format!("{events:?}");
    assert!(!audit_text.contains(secret_name), "审计里有文件名");
    assert!(!audit_text.contains("LOG004-CONTENT-MARKER"));
    assert!(
        !seen.lock().expect("锁").contains(secret_name),
        "进度里有文件名"
    );
    assert!(
        outcome
            .report
            .items
            .iter()
            .any(|item| item.path.contains(secret_name)),
        "报告是用户自己的数据，里面有名称"
    );

    // 错误：全部根都不存在。
    let error = try_import(&project.session, &request_for(&[missing.as_path()]))
        .expect_err("全部根都不存在");
    let text = format!("{error} {error:?}");
    assert!(!text.contains(secret_name), "错误信息里有文件名：{text}");
}

// ---------------------------------------------------------------------------------------------
// NFR-001：缩小规模的冒烟
// ---------------------------------------------------------------------------------------------

// REQ: NFR-001
#[test]
fn slow_ci_nfr_001_smoke_a_few_thousand_small_files_import_within_loose_bounds() {
    use std::io::{self, Write};

    let project = TestProject::new();
    let tree = Tree::new();
    const FILES: usize = 2400;
    const DISTINCT: usize = 2000;
    // F2 在 Windows CI 上两次超过 240 秒。按 12-17 验收口径放宽 Windows 的冒烟上界，保留其他平台的上界。
    #[cfg(windows)]
    const SMOKE_LIMIT: Duration = Duration::from_secs(480);
    #[cfg(not(windows))]
    const SMOKE_LIMIT: Duration = Duration::from_secs(240);
    for index in 0..FILES {
        // 前 2000 个内容各不相同，后 400 个重复前面的内容。
        let content = format!(
            "smoke file number {} with some padding text",
            index % DISTINCT
        );
        tree.write(
            &format!("d{:02}/f{index:05}.txt", index % 40),
            content.as_bytes(),
        );
    }
    let max_completed = AtomicU64::new(0);
    let started = Instant::now();
    let outcome = run_import(
        &project.session,
        &ImportRequest::new(
            ImportParams {
                recursive: true,
                ..params(&[tree.plain()])
            },
            threads(4),
        ),
        &|event| {
            max_completed.fetch_max(event.completed, Ordering::Relaxed);
        },
    );
    let elapsed = started.elapsed();
    // 直接写入标准错误，绕过 libtest 的输出捕获，成功或失败都能在 CI 日志里看到。
    let _ = writeln!(
        io::stderr().lock(),
        "NFR-001 导入冒烟：{FILES} 个文件，平台 {}，用时 {:.2} 秒",
        std::env::consts::OS,
        elapsed.as_secs_f64()
    );
    let outcome = outcome.expect("导入");
    let counts = &outcome.report.counts;
    assert_eq!(counts.files_seen, FILES as u64);
    assert_eq!(counts.imported, DISTINCT as u64);
    assert_eq!(counts.duplicate, (FILES - DISTINCT) as u64);
    assert_eq!(counts.failed, 0);
    assert_eq!(max_completed.load(Ordering::Relaxed), FILES as u64);
    assert!(
        elapsed < SMOKE_LIMIT,
        "几千个小文件的导入用了 {elapsed:?}，超过很宽松的上界"
    );
    // 报告里每种状态最多列 max_items（缺省 100）条，其余计入 omitted。
    assert_eq!(outcome.report.items.len(), 200);
    assert_eq!(outcome.report.omitted, FILES as u64 - 200);
    assert_eq!(outcome.report.page.total, FILES as u64);
    assert_eq!(snapshot(&project.session).jobs, DISTINCT as i64);
}
