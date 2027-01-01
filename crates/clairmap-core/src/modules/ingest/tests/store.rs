//! 存储函数（`ing_` 表的 SQL）：写入与读取往返、排序与分页、计数、状态合计、续导用的查询。
//! 这些函数只放 SQL，业务判断在上层；这里逐个验证它们对表的约定（ARC-005、ARC-009、ING-004、ING-012）。

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::ingest::codes;

use super::support::{TestProject, ids_of, write_tx};
use crate::infra::db::{OpSpec, SqlError};
use crate::modules::ingest::store::{
    self, Counts, NewBatch, NewDocument, NewItem, NewProvenance, NewRun,
};
use crate::modules::ingest::{ImportPlaceIndex, IngestError, count_children, member_provenance_id};
use crate::modules::project::ProjectSession;

const BATCH: &str = "0190aaaa-0000-7000-8000-0000000000b1";
const OTHER_BATCH: &str = "0190aaaa-0000-7000-8000-0000000000b2";

fn doc_id(n: u8) -> String {
    format!("doc_{n:032x}")
}

fn object_id(n: u8) -> String {
    format!("{n:064x}")
}

fn new_document(session: &ProjectSession, n: u8, size: u64) -> bool {
    let (doc, object) = (doc_id(n), object_id(n));
    write_tx(session, |tx| {
        let created = store::insert_document(
            tx,
            &NewDocument {
                document_id: &doc,
                object_id: &object,
                sha256: &format!("{n:064x}"),
                size,
            },
        )?;
        store::upsert_object(tx, &object, &doc, "00112233aabbccdd", size + 55, false)?;
        Ok::<bool, IngestError>(created)
    })
}

fn provenance<'a>(id: &'a str, batch: &'a str, doc: &'a str, ordinal: u64) -> NewProvenance<'a> {
    NewProvenance {
        provenance_id: id,
        batch_id: batch,
        document_id: doc,
        method: codes::method::FOLDER,
        ordinal,
        parent_document_id: None,
        relation: None,
        rel_path: Some("a/b.txt"),
        abs_path: Some("D:\\data\\a\\b.txt"),
        path_raw: None,
        file_name: Some("b.txt"),
        size: Some(10),
        file_modified_ms: Some(1_764_000_000_000),
        file_created_ms: None,
        source: Some("来源"),
        origin_url: None,
        referrer_url: None,
        zone_id: None,
        zone_raw: None,
    }
}

#[test]
fn ing_009_import_places_keep_stream_paths_and_ignore_member_self_edges() {
    let project = TestProject::new();
    let session = &project.session;
    new_document(session, 1, 100);
    new_document(session, 2, 100);
    let (host, stream) = (doc_id(1), doc_id(2));
    write_tx(session, |tx| -> Result<(), SqlError> {
        for (id, path) in [("a", "D:/a.txt"), ("b", "D:/b.txt")] {
            store::insert_provenance(
                tx,
                &NewProvenance {
                    abs_path: Some(path),
                    ..provenance(id, BATCH, &host, 0)
                },
            )?;
        }
        for (doc, name, path) in [
            (&stream, "secret", "D:/a.txt:secret"),
            (&host, "self", "D:/a.txt:self"),
        ] {
            store::insert_provenance(
                tx,
                &NewProvenance {
                    method: codes::method::STREAM,
                    relation: Some(codes::relation::STREAM),
                    parent_document_id: Some(&host),
                    abs_path: Some(path),
                    ..provenance(name, BATCH, doc, 1)
                },
            )?;
        }
        store::insert_provenance(
            tx,
            &NewProvenance {
                method: codes::method::MEMBER,
                relation: Some(codes::relation::ARCHIVE_MEMBER),
                parent_document_id: Some(&host),
                abs_path: None,
                ..provenance("member-self", BATCH, &host, 2)
            },
        )?;
        Ok(())
    });
    let places = session
        .db
        .read(|view| ImportPlaceIndex::load(view, [stream.as_str(), host.as_str()], true))
        .unwrap();
    assert_eq!(places.count(&stream), (1, false), "流只在登记的宿主路径上");
    assert_eq!(places.paths(&stream, 0, 10), ["D:/a.txt:secret"]);
    assert_eq!(places.count(&host), (3, false), "两条文件出处和一条流出处");
    assert_eq!(places.paths(&host, 0, 10).len(), 3);
    let reply = project
        .env
        .engine()
        .run_command(
            "doc.show",
            serde_json::json!({"document":host,"places":true}),
        )
        .unwrap();
    assert_eq!(reply.data["import_places"]["place_count"], 3);
}

#[test]
fn ing_009_import_places_follow_long_chains_across_batches() {
    let project = TestProject::new();
    let session = &project.session;
    for n in 1..=21 {
        new_document(session, n, 100);
    }
    write_tx(session, |tx| -> Result<(), SqlError> {
        for n in 1_u8..=21 {
            let doc = doc_id(n);
            let batch = format!("0190aaaa-0000-7000-8000-{n:012x}");
            let path = format!("D:/{n}.zip");
            store::insert_provenance(
                tx,
                &NewProvenance {
                    abs_path: Some(&path),
                    ..provenance(&format!("root-{n}"), &batch, &doc, 0)
                },
            )?;
            if n > 1 {
                store::insert_provenance(
                    tx,
                    &NewProvenance {
                        method: codes::method::MEMBER,
                        parent_document_id: Some(&doc),
                        relation: Some(codes::relation::ARCHIVE_MEMBER),
                        abs_path: None,
                        rel_path: Some("member"),
                        ..provenance(&format!("member-{n}"), &batch, &doc_id(n - 1), 1)
                    },
                )?;
            }
        }
        Ok(())
    });
    let leaf = doc_id(1);
    let reply = project
        .env
        .engine()
        .run_command(
            "doc.show",
            serde_json::json!({"document":leaf,"places":true}),
        )
        .unwrap();
    assert!(reply.error.is_none(), "跨批次的长链可以查看");
    assert_eq!(reply.data["import_places"]["place_count"], 21);
    let last = reply.data["import_places"]["places"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(
        last,
        &serde_json::json!(format!("D:/21.zip{}", " › member".repeat(20)))
    );
}

#[test]
fn ing_009_ers_002_entity_list_splits_root_and_deduplicated_descendants() {
    use serde_json::json;
    let p = TestProject::new();
    let engine = p.env.engine();
    let docs: Vec<_> = (1..=4)
        .map(|n| {
            new_document(&p.session, n, 100);
            let id = doc_id(n);
            let own = format!("地址 192.0.2.{n}");
            let lines = if n == 2 {
                vec![own.as_str(), "地址 192.0.2.1"]
            } else {
                vec![own.as_str()]
            };
            crate::modules::graph::stage_paragraphs(&p.session, &id, 1, false, &lines);
            id
        })
        .collect();
    write_tx(&p.session, |tx| {
        for (from, to, relation, ordinal) in [
            (0, 1, codes::relation::ARCHIVE_MEMBER, 0),
            (1, 2, codes::relation::ATTACHMENT, 1),
            (0, 2, codes::relation::ARCHIVE_MEMBER, 2),
        ] {
            let id = format!("prv_{ordinal:032x}");
            let mut origin = provenance(&id, BATCH, &docs[to], ordinal);
            origin.method = codes::method::MEMBER;
            origin.parent_document_id = Some(&docs[from]);
            origin.relation = Some(relation);
            store::insert_provenance(tx, &origin)?;
        }
        Ok::<_, SqlError>(())
    });
    crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(600), || {
        let reply = engine.run_command("extract.run", json!({})).unwrap();
        assert!(reply.error.is_none());
    });
    let list = |params| {
        let reply = crate::commands::with_test_read_budget(None, || {
            engine.run_command("entity.list", params)
        })
        .unwrap();
        assert!(reply.error.is_none());
        reply.data
    };
    let root = list(json!({"doc":docs[0]}));
    assert_eq!(root["items"].as_array().unwrap().len(), 1);
    assert!(root["document_count"].is_null());
    assert!(root["items"][0]["in_document"].is_null());
    let tree = list(json!({"doc":docs[0],"descendants":true,"sort":"value_asc"}));
    let labels: Vec<_> = tree["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entity| entity["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["192.0.2.1", "192.0.2.2", "192.0.2.3"]);
    assert_eq!(tree["document_count"], 1);
    assert_eq!(tree["descendants_only_count"], 2);
    assert_eq!(tree["items"][0]["in_document"], true);
    assert_eq!(tree["items"][1]["in_document"], false);
    let first = list(json!({"doc":docs[0],"descendants":true,"sort":"value_asc","limit":1}));
    let rest = list(
        json!({"doc":docs[0],"descendants":true,"sort":"value_asc","cursor":first["next_cursor"]}),
    );
    assert_eq!(first["document_count"], 1);
    assert_eq!(first["descendants_only_count"], 0);
    assert_eq!(rest["document_count"], 0);
    assert_eq!(rest["descendants_only_count"], 2);
    assert!(
        engine
            .run_command("entity.list", json!({"descendants":true}))
            .is_err()
    );
}

fn item<'a>(batch: &'a str, key: &'a str, seq: u64, status: &'a str, finished: i64) -> NewItem<'a> {
    NewItem {
        batch_id: batch,
        item_key: key,
        seq,
        entry: codes::entry::FILE,
        status,
        reason: (status == codes::status::FAILED).then_some(codes::reason::LOCKED),
        provenance_id: None,
        document_id: None,
        path: "D:\\data\\x.txt",
        path_raw: None,
        size: Some(100),
        finished_ms: finished,
        restored: (status == codes::status::DUPLICATE).then_some(false),
    }
}

#[test]
fn ing_003_documents_and_objects_round_trip_and_the_database_decides_duplicates() {
    let project = TestProject::new();
    let session = &project.session;
    assert!(new_document(session, 1, 1234), "第一次是新文档");
    assert!(
        !new_document(session, 1, 1234),
        "同一个文档 ID 的第二次是重复"
    );

    let row = session
        .db
        .read(|view| store::find_document(view, &doc_id(1)))
        .expect("读")
        .expect("有文档");
    assert_eq!(row.object_id, object_id(1));
    assert_eq!(row.size, 1234);
    assert_eq!(row.created_by, session.client_id);
    assert!(row.created_hlc > 0);
    let object = session
        .db
        .read(|view| store::find_object(view, &object_id(1)))
        .expect("读")
        .expect("有对象事实");
    assert_eq!(
        (
            object.document_id.as_str(),
            object.key_id.as_str(),
            object.stored_size
        ),
        (doc_id(1).as_str(), "00112233aabbccdd", 1234 + 55)
    );
    assert!(
        session
            .db
            .read(|view| store::find_document(view, &doc_id(2)))
            .expect("读")
            .is_none()
    );

    // 对象事实：不带 replace 时已有行原样保留，带 replace 时覆盖密钥 ID 与大小。
    write_tx(session, |tx| {
        store::upsert_object(tx, &object_id(1), &doc_id(1), "ffffffffffffffff", 1, false)?;
        Ok::<(), SqlError>(())
    });
    let kept = session
        .db
        .read(|view| store::find_object(view, &object_id(1)))
        .expect("读")
        .expect("行");
    assert_eq!(kept.key_id, "00112233aabbccdd");
    write_tx(session, |tx| {
        store::upsert_object(tx, &object_id(1), &doc_id(1), "ffffffffffffffff", 9, true)?;
        Ok::<(), SqlError>(())
    });
    let replaced = session
        .db
        .read(|view| store::find_object(view, &object_id(1)))
        .expect("读")
        .expect("行");
    assert_eq!(
        (replaced.key_id.as_str(), replaced.stored_size),
        ("ffffffffffffffff", 9)
    );
}

#[test]
fn ing_004_document_listing_pages_in_creation_order_and_filters_by_batch() {
    let project = TestProject::new();
    let session = &project.session;
    for n in 1..=5 {
        new_document(session, n, u64::from(n));
    }
    // 文档 2、4 在批次 B 里有出处，文档 1 在批次 O 里。
    write_tx(session, |tx| {
        store::insert_provenance(tx, &provenance("prv_a", BATCH, &doc_id(2), 0))?;
        store::insert_provenance(tx, &provenance("prv_b", BATCH, &doc_id(4), 1))?;
        store::insert_provenance(tx, &provenance("prv_c", OTHER_BATCH, &doc_id(1), 0))?;
        Ok::<(), SqlError>(())
    });
    let ids = |rows: Vec<store::DocumentRow>| -> Vec<String> {
        rows.into_iter().map(|row| row.document_id).collect()
    };
    let all = session
        .db
        .read(|view| store::list_documents(view, None, 10, 0))
        .expect("读");
    assert_eq!(ids(all), (1..=5).map(doc_id).collect::<Vec<_>>());
    let page = session
        .db
        .read(|view| store::list_documents(view, None, 2, 3))
        .expect("读");
    assert_eq!(ids(page), [doc_id(4), doc_id(5)]);
    let in_batch = session
        .db
        .read(|view| store::list_documents(view, Some(BATCH), 10, 0))
        .expect("读");
    assert_eq!(ids(in_batch), [doc_id(2), doc_id(4)]);
    assert_eq!(
        session
            .db
            .read(|view| store::count_documents(view, None))
            .expect("计数"),
        5
    );
    assert_eq!(
        session
            .db
            .read(|view| store::count_documents(view, Some(BATCH)))
            .expect("计数"),
        2
    );

    // 键集分页：每页取 2 个，拼起来是全部，且按文档 ID 升序。
    let mut seen = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let page = session
            .db
            .read(|view| store::documents_after(view, after.as_deref(), 2))
            .expect("读");
        let Some(last) = page.last() else { break };
        after = Some(last.document_id.clone());
        seen.extend(page.into_iter().map(|row| row.document_id));
    }
    assert_eq!(seen, (1..=5).map(doc_id).collect::<Vec<_>>());
}

#[test]
fn ing_005_provenance_round_trips_binary_columns_and_counts() {
    let project = TestProject::new();
    let session = &project.session;
    new_document(session, 1, 10);
    let raw = [0xffu8, 0xfe, 0x00, b'a'];
    let zone = b"[ZoneTransfer]\r\nZoneId=3\r\n".to_vec();
    let doc = doc_id(1);
    write_tx(session, |tx| {
        let mut with_blobs = provenance("prv_blob", BATCH, &doc, 3);
        with_blobs.path_raw = Some(&raw);
        with_blobs.zone_raw = Some(&zone);
        with_blobs.zone_id = Some(3);
        store::insert_provenance(tx, &with_blobs)?;
        // 同一个出处 ID 再写一次：什么也不改。
        let again = store::insert_provenance(tx, &provenance("prv_blob", BATCH, &doc, 99))?;
        assert_eq!(again, (false, false));
        Ok::<(), SqlError>(())
    });
    let row = session
        .db
        .read(|view| store::find_provenance(view, "prv_blob"))
        .expect("读")
        .expect("有出处");
    assert_eq!(row.ordinal, 3, "第二次写没有覆盖");
    assert_eq!(row.path_raw.as_deref(), Some(&raw[..]));
    assert_eq!(row.zone_raw.as_deref(), Some(&zone[..]));
    assert_eq!(row.zone_id, Some(3));
    assert_eq!(row.rel_path.as_deref(), Some("a/b.txt"));
    assert_eq!(row.created_by, session.client_id);

    // 空的二进制列读回 None，不是空数组。
    write_tx(session, |tx| {
        store::insert_provenance(tx, &provenance("prv_plain", BATCH, &doc, 4))?;
        Ok::<(), SqlError>(())
    });
    let plain = session
        .db
        .read(|view| store::find_provenance(view, "prv_plain"))
        .expect("读")
        .expect("有出处");
    assert_eq!((plain.path_raw, plain.zone_raw), (None, None));
    assert_eq!(
        session
            .db
            .read(|view| store::count_provenance(view, &doc_id(1)))
            .expect("计数"),
        2
    );
}

#[test]
fn ing_005_zone_stream_bytes_are_limited_by_the_table() {
    // Zone.Identifier 的原始字节原样保存作为证据，至多 4096（平台层读取时已截断）：表自己再兜底一道。
    let project = TestProject::new();
    let session = &project.session;
    new_document(session, 1, 10);
    let big = vec![b'z'; 4097];
    let doc = doc_id(1);
    let refused = session.db.write(
        OpSpec::new(AuditAction::Import, Via::Cli),
        |tx| -> Result<(), SqlError> {
            let mut over = provenance("prv_over", BATCH, &doc, 0);
            over.zone_raw = Some(&big);
            store::insert_provenance(tx, &over)?;
            Ok(())
        },
    );
    assert!(refused.is_err(), "超过 4096 字节的数据流被表拒绝");
    let exactly = vec![b'z'; 4096];
    write_tx(session, |tx| {
        let mut at_limit = provenance("prv_limit", BATCH, &doc, 0);
        at_limit.zone_raw = Some(&exactly);
        store::insert_provenance(tx, &at_limit)?;
        Ok::<(), SqlError>(())
    });
}

#[test]
fn ing_004_batches_and_runs_round_trip_with_counters_and_derived_listing_order() {
    let project = TestProject::new();
    let session = &project.session;
    write_tx(session, |tx| {
        for (id, kind, source, started) in [
            (BATCH, codes::kind::IMPORT, Some("甲"), 1_000i64),
            (OTHER_BATCH, codes::kind::NOTE, None, 2_000),
        ] {
            store::insert_batch(
                tx,
                &NewBatch {
                    batch_id: id,
                    kind,
                    source,
                    on_duplicate: "append",
                },
            )?;
            store::insert_run(
                tx,
                &NewRun {
                    batch_id: id,
                    state: codes::state::RUNNING,
                    request: (kind == codes::kind::IMPORT).then_some("{\"roots\":[]}"),
                    request_key: (kind == codes::kind::IMPORT).then_some("key-1"),
                    started_ms: started,
                    finished_ms: None,
                    counts: Counts::default(),
                },
            )?;
        }
        Ok::<(), SqlError>(())
    });
    // 增量累加。
    for _ in 0..2 {
        write_tx(session, |tx| {
            let updated = store::add_counts(
                tx,
                BATCH,
                &Counts {
                    files_seen: 3,
                    imported: 2,
                    duplicate: 1,
                    bytes_new: 20,
                    bytes_dup: 5,
                    repaired: 1,
                    dirs_skipped: 2,
                    dirs_not_recursive: 1,
                    streams: 3,
                    ..Counts::default()
                },
            )?;
            assert!(updated);
            Ok::<(), SqlError>(())
        });
    }
    let batch = session
        .db
        .read(|view| store::find_batch(view, BATCH))
        .expect("读")
        .expect("批次");
    let run = batch.run.expect("运行记录");
    assert_eq!(run.state, codes::state::RUNNING);
    assert_eq!(
        (
            run.counts.files_seen,
            run.counts.imported,
            run.counts.duplicate,
            run.counts.repaired
        ),
        (6, 4, 2, 2)
    );
    // 备用数据流的个数（ADR-0036 D67）随增量累加。
    assert_eq!(run.counts.streams, 6);
    assert_eq!((run.counts.bytes_new, run.counts.bytes_dup), (40, 10));
    assert_eq!(
        (run.counts.dirs_skipped, run.counts.dirs_not_recursive),
        (4, 2),
        "增量累加到 dirs_not_recursive"
    );
    assert_eq!(run.request.as_deref(), Some("{\"roots\":[]}"));
    assert_eq!(batch.source.as_deref(), Some("甲"));

    // 续导：runs 加一，只对 running 生效。
    write_tx(session, |tx| {
        assert!(store::bump_runs(tx, BATCH)?);
        Ok::<(), SqlError>(())
    });
    let running = session
        .db
        .read(|view| store::running_by_request(view, "key-1"))
        .expect("读");
    assert_eq!(running.len(), 1);
    assert_eq!((running[0].batch_id.as_str(), running[0].runs), (BATCH, 2));
    // 笔记批次没有请求键，查不到。
    assert!(
        session
            .db
            .read(|view| store::running_by_request(view, "no-such-key"))
            .expect("读")
            .is_empty()
    );

    // 收尾：覆盖全部计数、置 done；再收尾或再续导都不生效。
    write_tx(session, |tx| {
        let totals = Counts {
            files_seen: 5,
            imported: 3,
            duplicate: 2,
            restored: 1,
            restored_unknown: false,
            skipped: 0,
            failed: 0,
            dirs_skipped: 0,
            dirs_not_recursive: 3,
            bytes_new: 30,
            bytes_dup: 8,
            repaired: 1,
            omitted_skipped: 0,
            streams: 6,
        };
        assert!(store::finish_run(tx, BATCH, 5_000, &totals)?);
        assert!(!store::finish_run(tx, BATCH, 6_000, &totals)?);
        assert!(!store::bump_runs(tx, BATCH)?);
        Ok::<(), SqlError>(())
    });
    let done = session
        .db
        .read(|view| store::find_batch(view, BATCH))
        .expect("读")
        .expect("批次")
        .run
        .expect("运行记录");
    assert_eq!(done.state, codes::state::DONE);
    assert_eq!(done.finished_ms, Some(5_000));
    assert_eq!(done.counts.files_seen, 5);
    assert_eq!(
        done.counts.dirs_not_recursive, 3,
        "收尾覆盖 dirs_not_recursive"
    );
    assert_eq!(done.counts.streams, 6, "收尾沿用累计的流的个数");
    assert!(
        session
            .db
            .read(|view| store::running_by_request(view, "key-1"))
            .expect("读")
            .is_empty(),
        "完成的批次不再是续导候选"
    );

    // 列表：最近的在前；按种类过滤；批次 ID 最早的在前。
    let listed = session
        .db
        .read(|view| store::list_batches(view, None, 10, 0))
        .expect("读");
    let ids: Vec<&str> = listed.iter().map(|batch| batch.batch_id.as_str()).collect();
    assert_eq!(ids, [OTHER_BATCH, BATCH]);
    let only_import = session
        .db
        .read(|view| store::list_batches(view, Some(codes::kind::IMPORT), 10, 0))
        .expect("读");
    assert_eq!(only_import.len(), 1);
    assert_eq!(
        session
            .db
            .read(|view| store::count_batches(view, Some(codes::kind::NOTE)))
            .expect("计数"),
        1
    );
    assert_eq!(
        session
            .db
            .read(|view| store::batch_ids(view, None))
            .expect("读"),
        [BATCH, OTHER_BATCH]
    );
}

#[test]
fn ing_012_items_upsert_page_in_sequence_order_and_total_by_status() {
    let project = TestProject::new();
    let session = &project.session;
    write_tx(session, |tx| {
        // 乱序写入：读取按 (seq, item_key) 排序。
        for (key, seq, status, finished) in [
            ("k3", 3u64, codes::status::DUPLICATE, 30i64),
            ("k1", 1, codes::status::IMPORTED, 10),
            ("k2", 2, codes::status::FAILED, 20),
            ("k4", 4, codes::status::SKIPPED, 40),
            ("k5", 5, codes::status::IMPORTED, 50),
        ] {
            store::upsert_item(tx, &item(BATCH, key, seq, status, finished))?;
        }
        store::upsert_item(tx, &item(OTHER_BATCH, "k1", 1, codes::status::IMPORTED, 1))?;
        Ok::<(), SqlError>(())
    });
    let keys = |rows: Vec<store::ItemRow>| -> Vec<String> {
        rows.into_iter().map(|row| row.item_key).collect()
    };
    let all = session
        .db
        .read(|view| store::list_items(view, BATCH, None, 10, 0))
        .expect("读");
    assert_eq!(keys(all), ["k1", "k2", "k3", "k4", "k5"]);
    let page = session
        .db
        .read(|view| store::list_items(view, BATCH, None, 2, 2))
        .expect("读");
    assert_eq!(keys(page), ["k3", "k4"]);
    let imported = session
        .db
        .read(|view| store::list_items(view, BATCH, Some(codes::status::IMPORTED), 10, 0))
        .expect("读");
    assert_eq!(keys(imported), ["k1", "k5"]);
    assert_eq!(
        session
            .db
            .read(|view| store::count_items(view, BATCH, Some(codes::status::FAILED)))
            .expect("计数"),
        1
    );
    assert_eq!(
        session
            .db
            .read(|view| store::count_items(view, BATCH, None))
            .expect("计数"),
        5,
        "别的批次的条目不算"
    );

    // 失败项重试成功后覆盖旧行（续导）：状态变了，原因码清空。
    let failed = session
        .db
        .read(|view| store::find_item(view, BATCH, "k2"))
        .expect("读")
        .expect("条目");
    assert_eq!(failed.reason.as_deref(), Some(codes::reason::LOCKED));
    write_tx(session, |tx| {
        store::upsert_item(tx, &item(BATCH, "k2", 2, codes::status::IMPORTED, 60))?;
        Ok::<(), SqlError>(())
    });
    let retried = session
        .db
        .read(|view| store::find_item(view, BATCH, "k2"))
        .expect("读")
        .expect("条目");
    assert_eq!(retried.status, codes::status::IMPORTED);
    assert_eq!(retried.reason, None);
    assert_eq!(retried.finished_ms, 60);
    assert_eq!(
        session
            .db
            .read(|view| store::count_items(view, BATCH, None))
            .expect("计数"),
        5,
        "覆盖不新增行"
    );

    // 状态合计：收尾时据此重算批次计数。
    let totals = session
        .db
        .read(|view| store::status_totals(view, BATCH))
        .expect("读");
    let summary: Vec<(String, String, u64, u64)> = totals
        .into_iter()
        .map(|row| (row.entry, row.status, row.count, row.bytes))
        .collect();
    assert_eq!(
        summary,
        [
            ("file".to_string(), "duplicate".to_string(), 1, 100),
            ("file".to_string(), "imported".to_string(), 3, 300),
            ("file".to_string(), "skipped".to_string(), 1, 100),
        ]
    );
}

#[test]
fn ing_012_resume_queries_return_completed_keys_and_the_most_recent_items_with_their_objects() {
    let project = TestProject::new();
    let session = &project.session;
    new_document(session, 1, 11);
    new_document(session, 2, 22);
    write_tx(session, |tx| {
        let mut a = item(BATCH, "ka", 1, codes::status::IMPORTED, 100);
        a.document_id = Some("doc_00000000000000000000000000000001");
        let mut b = item(BATCH, "kb", 2, codes::status::DUPLICATE, 200);
        b.document_id = Some("doc_00000000000000000000000000000002");
        store::upsert_item(tx, &a)?;
        store::upsert_item(tx, &b)?;
        // 失败与跳过的条目不是“已完成”。
        store::upsert_item(tx, &item(BATCH, "kc", 3, codes::status::FAILED, 300))?;
        store::upsert_item(tx, &item(BATCH, "kd", 4, codes::status::SKIPPED, 400))?;
        Ok::<(), SqlError>(())
    });
    let mut keys = Vec::new();
    session
        .db
        .read(|view| {
            store::for_each_completed_key(view, BATCH, |key| {
                keys.push(key.to_string());
                true
            })
        })
        .expect("读");
    keys.sort();
    assert_eq!(keys, ["ka", "kb"]);

    // 提前结束：回调返回 false 就不再继续。
    let mut seen = 0;
    session
        .db
        .read(|view| {
            store::for_each_completed_key(view, BATCH, |_| {
                seen += 1;
                false
            })
        })
        .expect("读");
    assert_eq!(seen, 1);

    let recent = session
        .db
        .read(|view| store::recent_completed(view, BATCH, 1))
        .expect("读");
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].item_key, "kb", "finished_ms 最近的优先");
    assert_eq!(recent[0].object_id, object_id(2));
    assert_eq!(recent[0].size, 22);
    let both = session
        .db
        .read(|view| store::recent_completed(view, BATCH, 10))
        .expect("读");
    let order: Vec<&str> = both.iter().map(|row| row.item_key.as_str()).collect();
    assert_eq!(order, ["kb", "ka"]);
}

// ---------------------------------------------------------------------------------------------
// 切片 5 冻结的容器出处查询（ING-009，ADR-0036 D61 第 3、7 点、D67）
// ---------------------------------------------------------------------------------------------

// REQ: ING-009（成员出处与备用数据流出处：所在位置的回溯、另有几处、子文件列表与计数；成员出处 ID 的确定性）
#[test]
fn ing_009_container_provenance_queries_back_the_location_and_the_child_list() {
    let project = TestProject::new();
    let session = &project.session;
    for n in 1..=5_u8 {
        new_document(session, n, 100);
    }
    let (parent, member, stream, other, plain) =
        (doc_id(1), doc_id(2), doc_id(3), doc_id(4), doc_id(5));
    // 由容器产生的出处：成员（method = member，关系 archive_member）与备用数据流（method = stream，关系 stream）。
    fn from_container<'a>(
        parent: &'a str,
        id: &'a str,
        doc: &'a str,
        method: &'a str,
        relation: &'a str,
        ordinal: u64,
    ) -> NewProvenance<'a> {
        NewProvenance {
            provenance_id: id,
            batch_id: BATCH,
            document_id: doc,
            method,
            ordinal,
            parent_document_id: Some(parent),
            relation: Some(relation),
            rel_path: Some("a/b.txt"),
            abs_path: None,
            path_raw: None,
            file_name: Some("b.txt"),
            size: Some(10),
            file_modified_ms: None,
            file_created_ms: None,
            source: None,
            origin_url: None,
            referrer_url: None,
            zone_id: None,
            zone_raw: None,
        }
    }
    let inserted = write_tx(session, |tx| -> Result<Vec<(bool, bool)>, SqlError> {
        Ok(vec![
            // 同一个成员在同一个容器里出现两次（内容重复时追加的出处）：最早一条是 prv_1，另有 1 处
            store::insert_provenance(
                tx,
                &from_container(
                    &parent,
                    "prv_1",
                    &member,
                    codes::method::MEMBER,
                    codes::relation::ARCHIVE_MEMBER,
                    0,
                ),
            )?,
            store::insert_provenance(
                tx,
                &from_container(
                    &parent,
                    "prv_2",
                    &member,
                    codes::method::MEMBER,
                    codes::relation::ARCHIVE_MEMBER,
                    1,
                ),
            )?,
            store::insert_provenance(
                tx,
                &from_container(
                    &parent,
                    "prv_3",
                    &stream,
                    codes::method::STREAM,
                    codes::relation::STREAM,
                    2,
                ),
            )?,
            store::insert_provenance(
                tx,
                &from_container(
                    &parent,
                    "prv_4",
                    &other,
                    codes::method::MEMBER,
                    codes::relation::ATTACHMENT,
                    3,
                ),
            )?,
            // 磁盘上直接导入的出处：不算由容器产生
            store::insert_provenance(tx, &provenance("prv_5", BATCH, &member, 4))?,
            store::insert_provenance(tx, &provenance("prv_6", BATCH, &plain, 5))?,
        ])
    });
    assert_eq!(inserted, [(true, false); 6]);

    // 所在位置：从最早一条成员出处回溯；磁盘上导入的文档没有。
    let earliest = session
        .db
        .read(|view| store::earliest_container_provenance(view, &member))
        .expect("查询")
        .expect("有成员出处");
    assert_eq!(earliest.provenance_id, "prv_1");
    assert_eq!(
        earliest.parent_document_id.as_deref(),
        Some(parent.as_str())
    );
    assert_eq!(
        earliest.relation.as_deref(),
        Some(codes::relation::ARCHIVE_MEMBER)
    );
    assert_eq!(earliest.method, codes::method::MEMBER);
    assert_eq!(
        session
            .db
            .read(|view| store::count_container_provenance(view, &member))
            .expect("查询"),
        2,
        "另有 1 处"
    );
    assert!(
        session
            .db
            .read(|view| store::earliest_container_provenance(view, &plain))
            .expect("查询")
            .is_none()
    );
    assert_eq!(
        session
            .db
            .read(|view| store::count_container_provenance(view, &plain))
            .expect("查询"),
        0
    );

    // 子文件列表：去重、按最早一条这种出处的先后；备用数据流可排除；分页。
    let children = |exclude_streams: bool, limit: u32, offset: u32| {
        session
            .db
            .read(|view| store::child_documents(view, &parent, exclude_streams, limit, offset))
            .expect("查询")
    };
    assert_eq!(
        children(false, 10, 0),
        [member.clone(), stream.clone(), other.clone()]
    );
    assert_eq!(children(true, 10, 0), [member.clone(), other.clone()]);
    assert_eq!(children(false, 1, 1), vec![stream.clone()]);
    assert_eq!(children(true, 1, 1), vec![other.clone()]);
    let counted = |exclude_streams: bool| {
        session
            .db
            .read(|view| store::count_children(view, &parent, exclude_streams))
            .expect("查询")
    };
    assert_eq!((counted(false), counted(true)), (3, 2));
    // 模块层的计数（“已展开数”只数成员，不含备用数据流）。
    assert_eq!(
        session
            .db
            .read(
                |view| count_children(view, &parent, false).map_err(|error| match error {
                    IngestError::Sql(error) => error,
                    other => panic!("{other:?}"),
                })
            )
            .expect("查询"),
        2
    );
    assert_eq!(
        session
            .db
            .read(
                |view| count_children(view, &parent, true).map_err(|error| match error {
                    IngestError::Sql(error) => error,
                    other => panic!("{other:?}"),
                })
            )
            .expect("查询"),
        3
    );
    assert_eq!(
        session
            .db
            .read(
                |view| count_children(view, &plain, false).map_err(|error| match error {
                    IngestError::Sql(error) => error,
                    other => panic!("{other:?}"),
                })
            )
            .expect("查询"),
        0
    );

    // 成员出处 ID：同样的输入得同样的 ID（重新展开不产生重复出处），任何一段不同就不同；含 0x00 的输入被拒。
    let ids = ids_of(session);
    let id = |parent: &str, relation: &str, name: &[u8], ordinal: u32| {
        member_provenance_id(&ids, parent, relation, name, ordinal).expect("ID")
    };
    let first = id(&parent, codes::relation::ARCHIVE_MEMBER, b"a/b.txt", 0);
    assert!(first.starts_with("prv_") && first.len() == 36, "{first}");
    assert_eq!(
        first,
        id(&parent, codes::relation::ARCHIVE_MEMBER, b"a/b.txt", 0)
    );
    for different in [
        id(&other, codes::relation::ARCHIVE_MEMBER, b"a/b.txt", 0),
        id(&parent, codes::relation::ATTACHMENT, b"a/b.txt", 0),
        id(&parent, codes::relation::ARCHIVE_MEMBER, b"a/c.txt", 0),
        id(&parent, codes::relation::ARCHIVE_MEMBER, b"a/b.txt", 1),
    ] {
        assert_ne!(first, different);
    }
    // 名称字节里可以有 0x00（UTF-16 存的成员名；ADR-0036 D61 第 3 点：公式里放的是名称的无损字节），且仍与别的切分不同：
    // 名称之后只有一段（不带前导零的十进制序号），所以输入串的切分是唯一的。
    let utf16 = id(&parent, codes::relation::ARCHIVE_MEMBER, b"a\0b", 0);
    assert_ne!(first, utf16);
    assert_ne!(utf16, id(&parent, codes::relation::ARCHIVE_MEMBER, b"a", 0));
    assert_ne!(
        utf16,
        id(&parent, codes::relation::ARCHIVE_MEMBER, b"a\0b\0", 0)
    );
    assert_ne!(
        utf16,
        id(&parent, codes::relation::ARCHIVE_MEMBER, b"a\0b", 1)
    );
    assert_ne!(
        utf16,
        id(&other, codes::relation::ARCHIVE_MEMBER, b"a\0b", 0)
    );
    assert_ne!(utf16, id(&parent, codes::relation::ATTACHMENT, b"a\0b", 0));
    // 备用数据流出处：宿主路径与流名合成一个键，与宿主文件本身的出处不同。
    let host = "D:\\data\\a.txt".as_bytes();
    let stream_ids = crate::modules::ingest::content::stream_item_ids(&ids, BATCH, host, b"secret")
        .expect("流 ID");
    let host_ids = crate::modules::ingest::file_item_ids(&ids, BATCH, host).expect("宿主 ID");
    assert_ne!(stream_ids.provenance_id, host_ids.provenance_id);
    assert_eq!(stream_ids.item_key.len(), 32);
}
