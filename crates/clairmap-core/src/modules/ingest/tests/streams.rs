//! NTFS 备用数据流的导入（ADR-0036 D67，PRS-004 的隐藏内容）：ING-004、ING-005、ING-008、ING-012。
//!
//! - 所有平台：`--no-streams` 进规范化请求的方式（缺省请求与切片 5 之前相同，中断的旧批次仍能续导）；
//! - 只在 Windows：真实的 NTFS 备用数据流，用 `std::fs::write("文件:流名", …)` 在测试自己的临时目录里造；临时目录所在卷
//!   不支持备用数据流（非 NTFS）时说明原因并跳过。
//!
//! 名字与内容都是虚构的。

use clairmap_contracts::config::ImportConfig;
use clairmap_contracts::ingest::ImportParams;

use super::fixture::{Tree, params};
use crate::modules::ingest::request::ImportSpec;

/// 递归导入的参数，可关掉备用数据流。
fn import_params(tree: &Tree, no_streams: bool) -> ImportParams {
    ImportParams {
        recursive: true,
        no_streams,
        ..params(&[tree.plain()])
    }
}

// REQ: ING-012
#[test]
fn ing_012_no_streams_enters_the_request_key_only_when_given() {
    let tree = Tree::new();
    let config = ImportConfig::default();
    let default = ImportSpec::parse(&import_params(&tree, false), &config).expect("解析");
    let without = ImportSpec::parse(&import_params(&tree, true), &config).expect("解析");
    assert!(default.streams, "缺省收入备用数据流");
    assert!(!without.streams);
    // 缺省请求的规范化 JSON 里没有这一项（与切片 5 之前相同）；给了 --no-streams 才写出，是另一个请求。
    assert!(!default.canonical_json().contains("no_streams"));
    assert!(without.canonical_json().contains("\"no_streams\":true"));
    assert_ne!(default.canonical_json(), without.canonical_json());
}

#[cfg(windows)]
mod ntfs {
    use std::fs;
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};

    use clairmap_contracts::config::ImportConfig;
    use clairmap_contracts::ingest::{
        DocListParams, DocProvenanceParams, ImportItem, ImportParams, ImportReport,
        ProvenanceEntry, codes,
    };

    use super::super::fixture::{Tree, skip};
    use super::super::pipeline::{Snapshot, import, snapshot, try_import};
    use super::import_params;
    use crate::infra::jobs::{self, JobKind};
    use crate::modules::ingest::test_support::TestProject;
    use crate::modules::ingest::{
        Effect, Fault, FaultPlan, ImportRequest, document_list, document_provenance,
    };
    use crate::modules::project::ProjectSession;

    /// 浏览器写入的 `Zone.Identifier`（D31 照旧处理，不成为流文档）。
    const ZONE: &str = "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.test/x.zip\r\n";

    /// `<文件>:<流名>` 的路径。
    fn stream_path(file: &Path, name: &str) -> PathBuf {
        let mut path = file.as_os_str().to_owned();
        path.push(":");
        path.push(name);
        PathBuf::from(path)
    }

    /// 给文件写一条流；卷不支持备用数据流时返回 `false`。
    fn write_stream(file: &Path, name: &str, content: &[u8]) -> bool {
        fs::write(stream_path(file, name), content).is_ok()
    }

    fn request(params: ImportParams) -> ImportRequest {
        ImportRequest::new(params, ImportConfig::default())
    }

    fn default_request(tree: &Tree) -> ImportRequest {
        request(import_params(tree, false))
    }

    /// 报告里路径以 `suffix` 结尾的条目。
    fn item<'a>(report: &'a ImportReport, suffix: &str) -> &'a ImportItem {
        report
            .items
            .iter()
            .find(|item| item.path.ends_with(suffix))
            .unwrap_or_else(|| panic!("报告里没有以 {suffix} 结尾的条目"))
    }

    fn provenance_of(session: &ProjectSession, document_id: &str) -> Vec<ProvenanceEntry> {
        document_provenance(
            session,
            &DocProvenanceParams {
                document: document_id.to_string(),
                project: None,
                limit: None,
                offset: None,
            },
        )
        .expect("出处")
        .provenance
    }

    fn stream_provenance_count(session: &ProjectSession) -> i64 {
        session
            .db
            .read(|view| {
                view.query_i64(
                    "SELECT count(*) FROM ing_provenance WHERE method = 'stream'",
                    &[],
                )
            })
            .expect("计数")
    }

    fn parse_jobs(session: &ProjectSession) -> i64 {
        session
            .db
            .read(|view| jobs::count(view, JobKind::Parse))
            .expect("计数")
    }

    fn assert_counts_add_up(report: &ImportReport) {
        let counts = &report.counts;
        assert_eq!(
            counts.files_seen,
            counts.imported + counts.duplicate + counts.skipped + counts.failed,
            "files_seen 等于各状态之和（流的条目也计入）"
        );
    }

    // REQ: PRS-004、ING-008（两条流成为宿主之下的文档；Zone.Identifier 仍按 D31 解析、不成为流文档）
    #[test]
    fn prs_004_two_streams_on_a_file_become_documents_under_the_host_and_zone_identifier_stays_metadata()
     {
        let project = TestProject::new();
        let tree = Tree::new();
        let host = tree.write("docs/host.txt", b"host body");
        if !write_stream(&host, "Zone.Identifier", ZONE.as_bytes()) {
            return skip("临时目录所在卷不支持备用数据流（非 NTFS）");
        }
        assert!(write_stream(&host, "hidden.txt", b"hidden stream body"));
        assert!(write_stream(&host, "口令", "中文流里的内容".as_bytes()));
        tree.write("docs/plain.txt", b"no streams here");

        let report = import(&project.session, &default_request(&tree)).report;
        assert_eq!(report.counts.imported, 4, "两个文件加两条流");
        assert_eq!(report.counts.failed, 0);
        // 契约的 `streams`：两条流都读到内容并登记（Zone.Identifier 不是流条目）
        assert_eq!(report.counts.streams, 2, "{:?}", report.counts);
        assert_counts_add_up(&report);
        let host_doc = item(&report, "host.txt")
            .document_id
            .clone()
            .expect("宿主文档");
        assert_eq!(
            parse_jobs(&project.session),
            4,
            "流文档与普通文件一样入队解析"
        );

        for (name, content) in [
            ("hidden.txt", b"hidden stream body".as_slice()),
            ("口令", "中文流里的内容".as_bytes()),
        ] {
            let entry = item(&report, &format!("host.txt:{name}"));
            assert_eq!(entry.status, codes::status::IMPORTED);
            assert_eq!(entry.entry, codes::entry::FILE);
            let document = entry.document_id.as_deref().expect("流文档");
            let provenance = provenance_of(&project.session, document);
            assert_eq!(provenance.len(), 1);
            let first = &provenance[0];
            assert_eq!(first.method, codes::method::STREAM);
            assert_eq!(first.relation.as_deref(), Some(codes::relation::STREAM));
            assert_eq!(first.parent_document_id.as_deref(), Some(host_doc.as_str()));
            assert_eq!(
                first.rel_path.as_deref(),
                Some(format!("docs/host.txt:{name}").as_str())
            );
            assert_eq!(
                first.file_name.as_deref(),
                Some(format!("host.txt:{name}").as_str())
            );
            assert!(
                first
                    .path
                    .as_deref()
                    .is_some_and(|path| path.ends_with(&format!("host.txt:{name}")))
            );
            assert_eq!(first.size, Some(content.len() as u64));
            assert_eq!(first.zone_id, None, "下载来源是宿主文件的，不带到流上");
            assert_eq!(first.origin_url, None);
        }

        // 宿主文件的出处仍带 Zone.Identifier 解析出的下载来源（D31）；Zone.Identifier 本身没有成为文档。
        let host_provenance = provenance_of(&project.session, &host_doc);
        assert_eq!(host_provenance[0].zone_id, Some(3));
        assert!(
            report
                .items
                .iter()
                .all(|item| !item.path.contains("Zone.Identifier"))
        );

        // doc list --parent：宿主列出它的两条流。
        let children = document_list(
            &project.session,
            &DocListParams {
                parent: Some(host_doc.clone()),
                ..DocListParams::default()
            },
        )
        .expect("列子文件");
        assert_eq!(children.page.total, 2);
        let mut names: Vec<String> = children
            .documents
            .iter()
            .filter_map(|doc| doc.first_file_name.clone())
            .collect();
        names.sort();
        assert_eq!(names, ["host.txt:hidden.txt", "host.txt:口令"]);
        assert!(
            children
                .documents
                .iter()
                .all(|doc| doc.first_method.as_deref() == Some(codes::method::STREAM))
        );
    }

    // REQ: ING-012（--no-streams 一个都不收）
    #[test]
    fn ing_012_no_streams_imports_only_the_files() {
        let project = TestProject::new();
        let tree = Tree::new();
        let host = tree.write("host.txt", b"host body");
        if !write_stream(&host, "hidden", b"hidden stream body") {
            return skip("临时目录所在卷不支持备用数据流（非 NTFS）");
        }
        let report = import(&project.session, &request(import_params(&tree, true))).report;
        assert_eq!(report.counts.imported, 1);
        assert_eq!(report.counts.files_seen, 1);
        assert_eq!(report.counts.streams, 0, "--no-streams 一个都不收");
        assert_eq!(stream_provenance_count(&project.session), 0);
        assert_eq!(parse_jobs(&project.session), 1);
    }

    // REQ: ING-005（流的内容与已有文档相同：只追加出处，不重复存储、不重复入队）
    #[test]
    fn ing_005_a_stream_with_known_content_only_appends_provenance() {
        let project = TestProject::new();
        let tree = Tree::new();
        tree.write("a.txt", b"shared body");
        let host = tree.write("b.txt", b"host body");
        if !write_stream(&host, "copy", b"shared body") {
            return skip("临时目录所在卷不支持备用数据流（非 NTFS）");
        }
        let report = import(&project.session, &default_request(&tree)).report;
        assert_eq!(report.counts.imported, 2);
        assert_eq!(report.counts.duplicate, 1);
        assert_eq!(
            report.counts.streams, 1,
            "重复的流也算收入：{:?}",
            report.counts
        );
        assert_counts_add_up(&report);
        let stream = item(&report, "b.txt:copy");
        assert_eq!(stream.status, codes::status::DUPLICATE);
        let shared = item(&report, "a.txt").document_id.clone().expect("文档");
        assert_eq!(stream.document_id.as_deref(), Some(shared.as_str()));
        let host_doc = item(&report, "b.txt").document_id.clone().expect("宿主");
        let provenance = provenance_of(&project.session, &shared);
        assert_eq!(provenance.len(), 2, "追加一条流出处");
        let appended = provenance
            .iter()
            .find(|entry| entry.method == codes::method::STREAM)
            .expect("流出处");
        assert_eq!(
            appended.parent_document_id.as_deref(),
            Some(host_doc.as_str())
        );
        assert!(appended.appended_duplicate);
        assert_eq!(parse_jobs(&project.session), 2, "重复内容不入队");
    }

    // REQ: ING-004（流超过大小上限：与普通文件一样记 skipped(too_large)，宿主照常导入）
    #[test]
    fn ing_004_a_stream_over_the_size_limit_is_skipped_like_a_file() {
        let project = TestProject::new();
        let tree = Tree::new();
        let host = tree.write("host.txt", b"small");
        if !write_stream(&host, "big", &[b'x'; 100]) {
            return skip("临时目录所在卷不支持备用数据流（非 NTFS）");
        }
        let params = ImportParams {
            max_size: Some("16".to_string()),
            ..import_params(&tree, false)
        };
        let report = import(&project.session, &request(params)).report;
        assert_eq!(report.counts.imported, 1);
        assert_eq!(report.counts.skipped, 1);
        assert_eq!(report.counts.streams, 0, "跳过的流不算收入");
        assert_counts_add_up(&report);
        let stream = item(&report, "host.txt:big");
        assert_eq!(stream.status, codes::status::SKIPPED);
        assert_eq!(stream.reason.as_deref(), Some(codes::reason::TOO_LARGE));
        assert_eq!(stream.size, Some(100));
        assert_eq!(stream_provenance_count(&project.session), 0);
    }

    // REQ: PRS-004（流名不合格：跳过并记原因，不打开）
    #[test]
    fn prs_004_a_stream_with_an_unusable_name_is_skipped_with_a_reason() {
        let project = TestProject::new();
        let tree = Tree::new();
        let host = tree.write("host.txt", b"host body");
        if !write_stream(&host, "ok", b"fine") {
            return skip("临时目录所在卷不支持备用数据流（非 NTFS）");
        }
        if !write_stream(&host, "bad\u{1}name", b"control character in the name") {
            return skip("NTFS 不允许造出含控制字符的流名，没有不合格的流可测");
        }
        let report = import(&project.session, &default_request(&tree)).report;
        let bad = report
            .items
            .iter()
            .find(|item| item.reason.as_deref() == Some(codes::reason::INVALID_NAME))
            .expect("不合格的流有一条跳过的条目");
        assert_eq!(bad.status, codes::status::SKIPPED);
        assert!(bad.document_id.is_none());
        assert_eq!(item(&report, "host.txt:ok").status, codes::status::IMPORTED);
        assert_eq!(stream_provenance_count(&project.session), 1);
    }

    /// 三个文件各带一条流（内容各不相同）。
    fn streamed_tree() -> Option<Tree> {
        let tree = Tree::new();
        for index in 0..3 {
            let host = tree.write(&format!("f{index}.txt"), format!("file {index}").as_bytes());
            if !write_stream(&host, "s", format!("stream {index}").as_bytes()) {
                return None;
            }
        }
        Some(tree)
    }

    /// 在一组提交之后“被杀”（每组一个文件条目，连同它的流）。
    fn crash_after_group(group: u64) -> FaultPlan {
        let fired = std::sync::atomic::AtomicBool::new(false);
        FaultPlan::new(move |point| {
            if point == (Fault::AfterGroup { group })
                && !fired.swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                Effect::Crash
            } else {
                Effect::Continue
            }
        })
        .with_groups(1, 60_000)
    }

    fn clean_snapshot(tree: &Tree) -> Snapshot {
        let project = TestProject::new();
        import(&project.session, &default_request(tree));
        snapshot(&project.session)
    }

    // REQ: ING-012（同一批次续导：流的条目与出处不重复、不丢失，与一次跑完等价）
    #[test]
    fn ing_012_resuming_the_same_batch_neither_duplicates_nor_loses_streams() {
        let Some(tree) = streamed_tree() else {
            return skip("临时目录所在卷不支持备用数据流（非 NTFS）");
        };
        let baseline = clean_snapshot(&tree);
        assert_eq!(baseline.documents.len(), 6);

        let project = TestProject::new();
        let first = project.open_session();
        let mut crashing = default_request(&tree);
        crashing.fault = Some(crash_after_group(0).shared());
        try_import(&first, &crashing).expect_err("注入的崩溃");
        drop(first);

        let second = project.open_session();
        let outcome = import(&second, &default_request(&tree));
        assert!(outcome.report.resumed, "同一批次续导");
        assert_eq!(outcome.report.counts.imported, 6);
        assert_eq!(
            outcome.report.counts.streams, 3,
            "三条流，续导不重复计：{:?}",
            outcome.report.counts
        );
        assert_counts_add_up(&outcome.report);
        assert_eq!(snapshot(&second), baseline);
        assert_eq!(stream_provenance_count(&second), 3);
        assert_eq!(parse_jobs(&second), 6);
    }

    // REQ: ING-012（宿主已完成而它的流失败了：续导时只重试这条流，宿主不重读）
    #[test]
    fn ing_012_a_failed_stream_is_retried_when_the_batch_resumes() {
        let project = TestProject::new();
        let tree = Tree::new();
        let host = tree.write("a.txt", b"host a");
        if !write_stream(&host, "s", b"locked stream") {
            return skip("临时目录所在卷不支持备用数据流（非 NTFS）");
        }
        tree.write("b.txt", b"host b");

        // 第一次：流被别的程序独占（不共享），记 failed(locked)；第一组提交之后“被杀”。
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(stream_path(&host, "s"))
            .expect("独占打开流");
        let first = project.open_session();
        let mut crashing = default_request(&tree);
        crashing.fault = Some(crash_after_group(0).shared());
        try_import(&first, &crashing).expect_err("注入的崩溃");
        let failed = first
            .db
            .read(|view| {
                view.query_i64(
                    "SELECT count(*) FROM ing_item WHERE status = 'failed' AND reason = 'locked'",
                    &[],
                )
            })
            .expect("计数");
        assert_eq!(failed, 1, "宿主照常导入，被独占的流记 failed(locked)");
        drop(first);
        drop(lock);

        // 续导：宿主已完成（不重读），只重新枚举并重试它的流。
        let second = project.open_session();
        let report = import(&second, &default_request(&tree)).report;
        assert!(report.resumed);
        assert_eq!(
            report.counts.failed, 0,
            "失败的流重试成功：{:?}",
            report.counts
        );
        assert_eq!(report.counts.imported, 3);
        assert_eq!(
            report.counts.streams, 1,
            "重试成功的流计一次：{:?}",
            report.counts
        );
        assert_counts_add_up(&report);
        assert_eq!(stream_provenance_count(&second), 1);
        let rows = second
            .db
            .read(|view| {
                view.query_i64(
                    "SELECT count(*) FROM ing_item WHERE path LIKE '%a.txt:s'",
                    &[],
                )
            })
            .expect("计数");
        assert_eq!(rows, 1, "条目被覆盖，不是新增一行");
    }
}
