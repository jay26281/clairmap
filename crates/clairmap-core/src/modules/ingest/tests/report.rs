//! 批次与文档的只读查询、对象存储与库的一致性检查：ING-004、005、006、007、008，NFR-005。
//!
//! 批次 ID 的指定方式（完整、前缀、随机后缀、`@last`）、`batch show` 的分页与状态过滤（排序键 `(seq, item_key)`）、
//! 批次状态的派生（`interrupted`）、文档列表与详情、出处、`consistency` 的缺失、损坏与孤儿。

use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};

use clairmap_contracts::ingest::{
    BatchKindFilter, BatchListParams, BatchShowParams, DocListParams, DocProvenanceParams,
    DocShowParams, ItemStatusFilter, codes,
};

use super::fixture::Tree;
use super::pipeline::{import, request_for, sample_tree, try_import};
use crate::modules::ingest::test_support::{TestProject, vault_of};
use crate::modules::ingest::{
    Depth, Effect, Fault, FaultPlan, IngestError, batch_list, batch_report, consistency,
    document_detail, document_list, document_provenance, prepare_bytes, store,
};

fn show(batch: &str) -> BatchShowParams {
    BatchShowParams {
        batch: batch.to_string(),
        project: None,
        status: None,
        limit: None,
        offset: None,
    }
}

fn doc_show(document: &str) -> DocShowParams {
    DocShowParams {
        document: document.to_string(),
        project: None,
        content: false,
        limit: None,
        offset: None,
    }
}

// ---------- batch show：分页与过滤 ----------

// REQ: ING-004
#[test]
fn ing_004_batch_show_paginates_in_walk_order_and_filters_by_status() {
    let project = TestProject::new();
    let (tree, files, distinct) = sample_tree();
    let report = import(&project.session, &request_for(&[tree.plain()])).report;
    let batch = report.batch.batch_id.clone();

    // 全部条目按遍历序；分页拼起来等于全部。
    let all = batch_report(&project.session, &show(&batch)).expect("批次报告");
    assert_eq!(all.items.len() as u64, files);
    assert_eq!(all.page.total, files);
    assert_eq!(all.omitted, 0);
    assert_eq!(all.counts, report.counts);
    assert!(
        !all.resumed && all.limits_hit.is_empty(),
        "只有 import 的结果有这两项"
    );
    let mut paged = Vec::new();
    for offset in (0..files as u32).step_by(3) {
        let page = batch_report(
            &project.session,
            &BatchShowParams {
                limit: Some(3),
                offset: Some(offset),
                ..show(&batch)
            },
        )
        .expect("分页");
        assert_eq!(page.page.offset, offset);
        assert_eq!(page.page.limit, 3);
        assert_eq!(page.page.total, files);
        paged.extend(page.items);
    }
    assert_eq!(paged, all.items, "分页拼起来等于全部，顺序不变");
    // 条目按遍历序：目录里的名字按字节序，子目录在它的名字所在的位置深度优先地展开。
    let names: Vec<&str> = all
        .items
        .iter()
        .map(|item| item.path.rsplit([char::from(92), '/']).next().unwrap_or(""))
        .collect();
    assert_eq!(
        names,
        [
            "a.txt",
            "b.txt",
            "c-copy-of-a.txt",
            "empty.txt",
            "d.txt",
            "f.txt",
            "e-copy-of-b.txt"
        ]
    );

    // 按状态过滤，total 是满足条件的总数，omitted 是没有列出的数量。
    let duplicates = batch_report(
        &project.session,
        &BatchShowParams {
            status: Some(ItemStatusFilter::Duplicate),
            limit: Some(1),
            ..show(&batch)
        },
    )
    .expect("按状态");
    assert_eq!(duplicates.items.len(), 1);
    assert_eq!(duplicates.page.total, files - distinct);
    assert_eq!(duplicates.omitted, files - distinct - 1);
    assert_eq!(duplicates.items[0].status, codes::status::DUPLICATE);
    assert!(duplicates.items[0].duplicate_of.is_some());
    let imported = batch_report(
        &project.session,
        &BatchShowParams {
            status: Some(ItemStatusFilter::Imported),
            ..show(&batch)
        },
    )
    .expect("按状态");
    assert_eq!(imported.page.total, distinct);
    let failed = batch_report(
        &project.session,
        &BatchShowParams {
            status: Some(ItemStatusFilter::Failed),
            ..show(&batch)
        },
    )
    .expect("按状态");
    assert!(failed.items.is_empty() && failed.page.total == 0);
}

// REQ: ING-004
#[test]
fn ing_004_batch_show_rejects_a_zero_or_oversized_limit() {
    let project = TestProject::new();
    let (tree, _, _) = sample_tree();
    let batch = import(&project.session, &request_for(&[tree.plain()]))
        .report
        .batch
        .batch_id;
    for limit in [0_u32, 10_001] {
        let error = batch_report(
            &project.session,
            &BatchShowParams {
                limit: Some(limit),
                ..show(&batch)
            },
        )
        .expect_err("条数不合规");
        assert!(matches!(error, IngestError::Usage { .. }), "{error:?}");
    }
}

// REQ: ING-004
#[test]
fn ing_004_max_items_caps_each_status_and_counts_the_rest_as_omitted() {
    let project = TestProject::new();
    let (tree, files, distinct) = sample_tree();
    let mut request = request_for(&[tree.plain()]);
    request.params.max_items = Some(2);
    let report = import(&project.session, &request).report;
    assert_eq!(report.page.limit, 2);
    assert_eq!(report.page.total, files);
    // imported 5 条里列 2，duplicate 2 条全列。
    let listed = report.items.len() as u64;
    assert_eq!(listed, 2 + (files - distinct).min(2));
    assert_eq!(report.omitted, files - listed);
    assert_eq!(
        report
            .items
            .iter()
            .filter(|item| item.status == codes::status::IMPORTED)
            .count(),
        2
    );
}

// ---------- 批次 ID 的指定方式 ----------

// REQ: ING-004
#[test]
fn ing_004_batch_ids_resolve_by_full_id_prefix_random_suffix_and_last() {
    let project = TestProject::new();
    let (tree, _, _) = sample_tree();
    let first = import(&project.session, &request_for(&[tree.plain()]))
        .report
        .batch
        .batch_id;
    let second = import(&project.session, &request_for(&[tree.plain()]))
        .report
        .batch
        .batch_id;
    assert_ne!(first, second);

    for text in [
        second.clone(),
        second.to_uppercase(),
        format!("  {second}  "),
        second[second.len() - 8..].to_string(),
        second[second.len() - 12..].to_string(),
        "@last".to_string(),
    ] {
        let report = batch_report(&project.session, &show(&text))
            .unwrap_or_else(|error| panic!("{text:?}：{error}"));
        assert_eq!(report.batch.batch_id, second, "{text:?}");
    }
    assert_eq!(
        batch_report(&project.session, &show(&first))
            .expect("完整 ID")
            .batch
            .batch_id,
        first
    );
    // 前缀：UUIDv7 的开头是时间，两个批次相隔很近时共享长前缀；取到足以区分的长度即可唯一。
    let common = first
        .chars()
        .zip(second.chars())
        .take_while(|(a, b)| a == b)
        .count();
    assert!(common < first.len());
    let unique_prefix = &first[..=common];
    assert_eq!(
        batch_report(&project.session, &show(unique_prefix))
            .expect("前缀")
            .batch
            .batch_id,
        first
    );
    if common > 0 {
        // 共同前缀匹配两个批次：含糊，列出候选。
        let error = batch_report(&project.session, &show(&first[..common])).expect_err("含糊");
        match error {
            IngestError::Ambiguous { ids, total } => {
                assert_eq!(total, 2);
                assert_eq!(ids.len(), 2);
                assert!(ids.contains(&first) && ids.contains(&second));
            }
            other => panic!("期望 Ambiguous，得到 {other:?}"),
        }
    }
    // 不存在与空文本。
    assert!(matches!(
        batch_report(&project.session, &show("ffffffff-ffff-ffff")),
        Err(IngestError::NotFound { .. })
    ));
    assert!(matches!(
        batch_report(&project.session, &show("   ")),
        Err(IngestError::Usage { .. })
    ));
    // 短于 8 个字符的“后缀”不当后缀用（只当前缀）。
    assert!(matches!(
        batch_report(&project.session, &show(&second[second.len() - 6..])),
        Err(IngestError::NotFound { .. })
    ));
}

// REQ: ING-004
#[test]
fn ing_004_last_without_any_import_is_not_found() {
    let project = TestProject::new();
    assert!(matches!(
        batch_report(&project.session, &show("@last")),
        Err(IngestError::NotFound { .. })
    ));
    let list = batch_list(&project.session, &BatchListParams::default()).expect("列表");
    assert_eq!((list.total, list.batches.len()), (0, 0));
}

// ---------- batch list ----------

// REQ: ING-004
#[test]
fn ing_004_batch_list_shows_newest_first_and_derives_interrupted() {
    let project = TestProject::new();
    let (tree, files, _) = sample_tree();
    let done = import(&project.session, &request_for(&[tree.plain()])).report;

    // 再来一个被“杀掉”的批次：running 而没有存活的长操作。
    let crashed_tree = Tree::new();
    crashed_tree.write("x.txt", b"crashed batch file");
    let fired = AtomicBool::new(false);
    let plan = FaultPlan::new(move |point| {
        if point == Fault::BeforeDone && !fired.swap(true, Ordering::SeqCst) {
            Effect::Crash
        } else {
            Effect::Continue
        }
    });
    let mut request = request_for(&[crashed_tree.plain()]);
    request.fault = Some(plan.shared());
    try_import(&project.session, &request).expect_err("注入的崩溃");

    let list = batch_list(&project.session, &BatchListParams::default()).expect("列表");
    assert_eq!(list.total, 2);
    assert_eq!(
        list.batches[1].batch.batch_id, done.batch.batch_id,
        "最近的在前"
    );
    assert_eq!(list.batches[1].batch.state, codes::state::DONE);
    assert_eq!(list.batches[1].counts.files_seen, files);
    assert_eq!(list.batches[0].batch.state, codes::state::INTERRUPTED);
    assert_eq!(list.batches[0].counts.imported, 1, "运行中的批次是实时进度");
    assert_eq!(list.batches[0].batch.roots.len(), 1, "导入根取自请求");

    // 限制条数；种类过滤：没有随手记，note 与 all 的结果不同。
    let one = batch_list(
        &project.session,
        &BatchListParams {
            limit: Some(1),
            ..BatchListParams::default()
        },
    )
    .expect("限制条数");
    assert_eq!((one.batches.len(), one.total), (1, 2));
    let notes = batch_list(
        &project.session,
        &BatchListParams {
            kind: Some(BatchKindFilter::Note),
            ..BatchListParams::default()
        },
    )
    .expect("note");
    assert_eq!(notes.total, 0);
    assert_eq!(
        batch_list(
            &project.session,
            &BatchListParams {
                kind: Some(BatchKindFilter::All),
                ..BatchListParams::default()
            }
        )
        .expect("all")
        .total,
        2
    );
}

// ---------- 文档 ----------

// REQ: ING-005
#[test]
fn ing_005_doc_list_show_and_provenance_report_every_appearance_with_the_first_first() {
    let project = TestProject::new();
    let (tree, files, distinct) = sample_tree();
    let first = import(&project.session, &request_for(&[tree.plain()])).report;
    let second = import(&project.session, &request_for(&[tree.plain()])).report;

    let list = document_list(&project.session, &DocListParams::default()).expect("文档列表");
    assert_eq!(list.page.total, distinct);
    assert_eq!(list.documents.len() as u64, distinct);
    // 重新导入追加出处：每个文档的出处条数等于它在两次导入里出现的次数。
    let total_provenance: u64 = list.documents.iter().map(|doc| doc.provenance_count).sum();
    assert_eq!(total_provenance, files * 2);
    for doc in &list.documents {
        assert_eq!(
            doc.first_batch_id.as_deref(),
            Some(first.batch.batch_id.as_str())
        );
        assert_eq!(doc.first_method.as_deref(), Some(codes::method::FOLDER));
        assert!(doc.first_file_name.is_some());
        assert_eq!(doc.sha256.len(), 64);
    }
    // 只列某个批次出现过的文档；用 @last 指定。
    let last = document_list(
        &project.session,
        &DocListParams {
            batch: Some("@last".to_string()),
            ..DocListParams::default()
        },
    )
    .expect("按批次");
    assert_eq!(last.page.total, distinct);
    let paged = document_list(
        &project.session,
        &DocListParams {
            limit: Some(2),
            offset: Some(1),
            ..DocListParams::default()
        },
    )
    .expect("分页");
    assert_eq!(paged.documents, list.documents[1..3]);

    // 详情：摘要、对象信息与首次出处。
    let doc = &list.documents[0];
    let detail = document_detail(&project.session, &doc_show(&doc.document_id)).expect("详情");
    assert_eq!(&detail.document, doc);
    let object = detail.object.expect("本机有对象记录");
    assert!(object.stored_size > 0);
    assert_eq!(object.key_id.len(), 16);
    let first_entry = detail.first_provenance.expect("首次出处");
    assert_eq!(first_entry.batch_id, first.batch.batch_id);
    assert!(!first_entry.appended_duplicate);
    assert!(first_entry.path.is_some() && first_entry.rel_path.is_some());
    assert!(first_entry.imported_at.ends_with('Z'));

    // 文档 ID 前缀（含 doc_ 至少 8 个字符）。
    let prefix = &doc.document_id[..12];
    let by_prefix = document_detail(&project.session, &doc_show(prefix)).expect("前缀");
    assert_eq!(by_prefix.document.document_id, doc.document_id);
    assert!(matches!(
        document_detail(&project.session, &doc_show("doc_")),
        Err(IngestError::Usage { .. })
    ));
    assert!(matches!(
        document_detail(&project.session, &doc_show("doc_00000000")),
        Err(IngestError::NotFound { .. })
    ));

    // 出处：全部出现，首次在前；之后的是追加的重复。
    let provenance = document_provenance(
        &project.session,
        &DocProvenanceParams {
            document: doc.document_id.clone(),
            project: None,
            limit: None,
            offset: None,
        },
    )
    .expect("出处");
    assert_eq!(provenance.document_id, doc.document_id);
    assert_eq!(provenance.page.total, doc.provenance_count);
    assert!(provenance.provenance.len() >= 2);
    assert_eq!(provenance.provenance[0].batch_id, first.batch.batch_id);
    assert!(!provenance.provenance[0].appended_duplicate);
    assert!(
        provenance.provenance[1..]
            .iter()
            .all(|entry| entry.appended_duplicate)
    );
    assert!(
        provenance
            .provenance
            .iter()
            .any(|entry| entry.batch_id == second.batch.batch_id)
    );
    let page = document_provenance(
        &project.session,
        &DocProvenanceParams {
            document: doc.document_id.clone(),
            project: None,
            limit: Some(1),
            offset: Some(1),
        },
    )
    .expect("出处分页");
    assert_eq!(page.provenance.len(), 1);
    assert!(
        page.provenance[0].appended_duplicate,
        "偏移之后的都是追加的"
    );
}

// REQ: ING-006
#[test]
fn ing_006_batch_source_and_per_root_overrides_are_recorded_in_the_provenance() {
    let project = TestProject::new();
    let tree = Tree::new();
    tree.write("a/one.txt", b"first source content");
    tree.write("b/two.txt", b"second source content");
    tree.write("c/three.txt", b"third has no override");
    let plain_a = tree.plain().join("a");
    let plain_b = tree.plain().join("b");
    let plain_c = tree.plain().join("c");
    let mut request = request_for(&[plain_a.as_path(), plain_b.as_path(), plain_c.as_path()]);
    request.params.source = Some("客户 IT 邮件".to_string());
    request.params.source_for = vec![format!("{}=甲方共享盘", plain_b.display())];
    let report = import(&project.session, &request).report;
    assert_eq!(report.batch.source.as_deref(), Some("客户 IT 邮件"));
    assert_eq!(report.batch.roots.len(), 3);
    let sources: Vec<(String, Option<String>)> = {
        let list = document_list(&project.session, &DocListParams::default()).expect("文档");
        let mut out = Vec::new();
        for doc in &list.documents {
            let provenance = document_provenance(
                &project.session,
                &DocProvenanceParams {
                    document: doc.document_id.clone(),
                    project: None,
                    limit: None,
                    offset: None,
                },
            )
            .expect("出处");
            for entry in provenance.provenance {
                out.push((entry.file_name.unwrap_or_default(), entry.source));
            }
        }
        out.sort();
        out
    };
    assert_eq!(
        sources,
        vec![
            ("one.txt".to_string(), Some("客户 IT 邮件".to_string())),
            ("three.txt".to_string(), Some("客户 IT 邮件".to_string())),
            ("two.txt".to_string(), Some("甲方共享盘".to_string())),
        ]
    );
}

// REQ: ING-007
#[test]
fn ing_007_provenance_matches_the_source_file_and_the_source_is_left_untouched() {
    let project = TestProject::new();
    let tree = Tree::new();
    let path = tree.write("sub/original-name.txt", b"original bytes");
    let before = fs::metadata(&path).expect("元数据");
    let modified_before = before.modified().expect("修改时间");
    let content_before = fs::read(&path).expect("内容");

    let report = import(&project.session, &request_for(&[tree.plain()])).report;
    let doc_id = report.items[0].document_id.clone().expect("文档");
    let provenance = document_provenance(
        &project.session,
        &DocProvenanceParams {
            document: doc_id,
            project: None,
            limit: None,
            offset: None,
        },
    )
    .expect("出处")
    .provenance;
    let entry = &provenance[0];
    assert_eq!(entry.file_name.as_deref(), Some("original-name.txt"));
    assert_eq!(entry.rel_path.as_deref(), Some("sub/original-name.txt"));
    assert_eq!(entry.size, Some(14));
    assert_eq!(entry.method, codes::method::FOLDER);
    assert!(
        entry.source.is_none() && !entry.source_auto,
        "没填来源存 NULL"
    );
    assert!(!entry.path_lossy && entry.path_raw_b64.is_none());
    let shown = entry.path.as_deref().expect("绝对路径");
    assert!(
        shown.ends_with("original-name.txt") && !shown.starts_with(r"\\?\"),
        "{shown}"
    );
    // 修改时间与文件一致（毫秒精度）。
    let modified_ms = modified_before
        .duration_since(std::time::UNIX_EPOCH)
        .expect("时间")
        .as_millis() as i64;
    let expected = crate::infra::db::rfc3339_utc_ms(modified_ms as u64);
    assert_eq!(entry.file_modified_at.as_deref(), Some(expected.as_str()));
    assert!(entry.zone_id.is_none() && entry.origin_url.is_none() && entry.referrer_url.is_none());
    // 源文件不变：内容、长度与修改时间。
    assert_eq!(fs::read(&path).expect("内容"), content_before);
    let after = fs::metadata(&path).expect("元数据");
    assert_eq!(after.len(), before.len());
    assert_eq!(after.modified().expect("修改时间"), modified_before);
}

// ---------- 一致性检查 ----------

// REQ: NFR-005
#[test]
fn nfr_005_consistency_reports_missing_damaged_and_orphan_objects() {
    let project = TestProject::new();
    let (tree, _, distinct) = sample_tree();
    import(&project.session, &request_for(&[tree.plain()]));
    for depth in [Depth::Quick, Depth::Deep] {
        let clean = consistency(&project.session, depth).expect("检查");
        assert_eq!(clean.documents, distinct);
        assert_eq!(clean.orphans, 0);
        assert!(
            clean.missing.is_empty() && clean.damaged.is_empty(),
            "{clean:?}"
        );
    }

    let list = document_list(&project.session, &DocListParams::default()).expect("文档");
    let ids: Vec<String> = list
        .documents
        .iter()
        .map(|doc| doc.document_id.clone())
        .collect();
    let vault = vault_of(&project.session);
    let object_of = |document_id: &str| {
        let object_id = project
            .session
            .db
            .read(|view| {
                Ok(store::find_document(view, document_id)?
                    .expect("文档")
                    .object_id)
            })
            .expect("对象 ID");
        super::super::check::object_id_from_hex(&object_id).expect("十六进制")
    };

    // 1. 删掉一个对象（缺失）。
    let missing_path = vault.object_path_for_tests(&object_of(&ids[0]));
    fs::remove_file(&missing_path).expect("删对象");
    // 2. 截断一个对象（长度不符，便宜的检查就能发现）。
    let truncated_path = vault.object_path_for_tests(&object_of(&ids[1]));
    let len = fs::metadata(&truncated_path).expect("元数据").len();
    let file = fs::OpenOptions::new()
        .write(true)
        .open(&truncated_path)
        .expect("打开");
    file.set_len(len - 3).expect("截断");
    drop(file);
    // 3. 翻转一个对象中间的一个字节（长度不变，只有深度检查能发现）。
    let flipped_path = vault.object_path_for_tests(&object_of(&ids[2]));
    let mut bytes = fs::read(&flipped_path).expect("读对象");
    let middle = bytes.len() - 20;
    bytes[middle] ^= 0xFF;
    fs::write(&flipped_path, &bytes).expect("写回");
    // 4. 一个孤儿对象。
    prepare_bytes(&project.session, b"an object nobody has a row for").expect("孤儿");

    let quick = consistency(&project.session, Depth::Quick).expect("便宜的检查");
    assert_eq!(quick.missing, vec![ids[0].clone()]);
    assert_eq!(
        quick.damaged,
        vec![ids[1].clone()],
        "便宜的检查发现不了长度不变的篡改"
    );
    assert_eq!(quick.orphans, 1);

    let deep = consistency(&project.session, Depth::Deep).expect("深度检查");
    assert_eq!(deep.missing, vec![ids[0].clone()]);
    let mut damaged = deep.damaged.clone();
    damaged.sort();
    let mut expected = vec![ids[1].clone(), ids[2].clone()];
    expected.sort();
    assert_eq!(damaged, expected, "深度检查还发现了翻转的字节");
    assert_eq!(deep.orphans, 1);
    assert_eq!(deep.documents, distinct);
}
