//! 内容记录（ING-003、ING-005、SEC-004）：哈希与 ID、对象的复用校验、判重与出处、首次出处的确定性、随手记批次。

use std::fs;
use std::path::Path;

use clairmap_contracts::ingest::{DuplicatePolicy, codes};
use sha2::{Digest, Sha256};

use super::support::{TestProject, ids_of, vault_of, write_tx};
use crate::infra::crypto::object::HEADER_LEN;
use crate::infra::jobs::{self, JobKind};
use crate::infra::vault::Mode;
use crate::modules::ingest::store;
use crate::modules::ingest::{
    ContentContext, FileOrigin, IngestError, ObjectPlan, Prepared, ProvenanceKind, Recorded,
    file_item_ids, note_item_ids, plan_object, prepare_bytes, record_content, sha256_hex,
    stored_len_for,
};
use crate::modules::project::ProjectSession;

const BATCH: &str = "0190aaaa-0000-7000-8000-0000000000b1";

fn object_path(session: &ProjectSession, prepared: &Prepared) -> std::path::PathBuf {
    vault_of(session).object_path_for_tests(&prepared.object_id)
}

fn job_count(session: &ProjectSession) -> i64 {
    session
        .db
        .read(|view| jobs::count(view, JobKind::Parse))
        .expect("计数")
}

fn count(session: &ProjectSession, sql: &str) -> i64 {
    session
        .db
        .read(|view| view.query_i64(sql, &[]))
        .expect("计数")
}

/// 记录一个文件条目（批次 [`BATCH`]，路径 `D:\资料\<名称>`）。
fn record_file(
    session: &ProjectSession,
    prepared: &Prepared,
    name: &str,
    ordinal: u64,
    policy: DuplicatePolicy,
    source: Option<&str>,
) -> Recorded {
    let ids = ids_of(session);
    let abs = format!(r"D:\资料\{name}");
    let item = file_item_ids(&ids, BATCH, abs.as_bytes()).expect("ID");
    write_tx(session, |tx| {
        record_content(
            tx,
            prepared,
            &ContentContext {
                on_duplicate: policy,
                source,
                kind: ProvenanceKind::File {
                    batch_id: BATCH,
                    ordinal,
                    origin: FileOrigin {
                        provenance_id: &item.provenance_id,
                        method: codes::method::FOLDER,
                        parent_document_id: None,
                        relation: None,
                        abs_path: &abs,
                        path_raw: None,
                        rel_path: Some(name),
                        file_name: name,
                        size: Some(prepared.size),
                        modified_ms: Some(1_764_000_000_000),
                        created_ms: None,
                        zone_raw: None,
                        origin_url: None,
                        referrer_url: None,
                        zone_id: None,
                    },
                },
            },
        )
    })
}

/// 目录树里所有文件与目录的名字，以及全部文件的字节（递归）。
fn walk(dir: &Path, names: &mut Vec<String>, bytes: &mut Vec<Vec<u8>>) {
    for entry in fs::read_dir(dir).expect("读目录") {
        let entry = entry.expect("项");
        names.push(entry.file_name().to_string_lossy().into_owned());
        let path = entry.path();
        if path.is_dir() {
            walk(&path, names, bytes);
        } else {
            bytes.push(fs::read(&path).expect("读文件"));
        }
    }
}

#[test]
fn ing_003_the_same_content_gets_the_same_document_whatever_it_is_called_and_the_object_dir_holds_no_plaintext_or_hash()
 {
    let project = TestProject::new();
    let session = &project.session;
    let marker = "只存在于明文里的标记-ing003";
    let first = prepare_bytes(session, marker.as_bytes()).expect("准备");
    let second = prepare_bytes(session, marker.as_bytes()).expect("再准备");
    assert_eq!(first.document_id, second.document_id);
    assert_eq!(first.object_id, second.object_id);
    assert!(first.document_id.starts_with("doc_") && first.document_id.len() == 4 + 32);
    assert_ne!(
        first.document_id,
        prepare_bytes(session, "别的内容".as_bytes())
            .expect("别的")
            .document_id
    );
    // 展示用的 SHA-256 与独立计算的一致。
    let independent: [u8; 32] = Sha256::digest(marker.as_bytes()).into();
    assert_eq!(first.sha256, independent);
    assert_eq!(sha256_hex(&first.sha256).len(), 64);

    // 对象文件在 objects/ab/cd/<64 位十六进制> 下；目录项名字里没有明文 SHA-256、没有明文，文件字节里也没有。
    let path = object_path(session, &first);
    assert!(path.is_file(), "对象文件存在");
    let hex = path
        .file_name()
        .expect("文件名")
        .to_string_lossy()
        .into_owned();
    assert_eq!(hex.len(), 64);
    let mut names = Vec::new();
    let mut contents = Vec::new();
    walk(&session.dir, &mut names, &mut contents);
    let sha_hex = sha256_hex(&first.sha256);
    assert!(
        !names.iter().any(|name| name.contains(&sha_hex)),
        "文件与目录名里没有明文 SHA-256：{names:?}"
    );
    for bytes in &contents {
        assert!(
            !bytes
                .windows(marker.len())
                .any(|window| window == marker.as_bytes()),
            "项目目录里没有明文"
        );
        assert!(
            !bytes
                .windows(sha_hex.len())
                .any(|window| window == sha_hex.as_bytes()),
            "项目目录里没有明文 SHA-256 的文本"
        );
    }
}

#[test]
fn sec_004_stored_length_helper_matches_what_the_vault_writes() {
    let project = TestProject::new();
    let vault = vault_of(&project.session);
    let ids = ids_of(&project.session);
    for size in [0usize, 1, 65_535, 65_536, 65_537, 131_072, 200_000] {
        let bytes: Vec<u8> = (0..size).map(|index| (index % 251) as u8).collect();
        let sha: [u8; 32] = Sha256::digest(&bytes).into();
        let id = ids.object_id(&sha);
        let stored = vault.store_bytes(&id, &bytes, Mode::Normal).expect("写入");
        assert_eq!(stored.stored_len, stored_len_for(size as u64), "{size}");
        let on_disk = fs::metadata(vault.object_path_for_tests(&id))
            .expect("元数据")
            .len();
        assert_eq!(on_disk, stored_len_for(size as u64), "{size}");
    }
}

#[test]
fn sec_004_prepare_reuses_only_objects_that_pass_validation_and_rewrites_the_rest() {
    let project = TestProject::new();
    let session = &project.session;

    // 1. 第一次：写入新对象；记录后库里有行。
    let bytes = "对象复用校验的内容".repeat(300);
    let first = prepare_bytes(session, bytes.as_bytes()).expect("准备");
    assert!(first.object.written && !first.object.repaired);
    let recorded = record_file(session, &first, "a.txt", 0, DuplicatePolicy::Append, None);
    assert!(recorded.new_document);
    let path = object_path(session, &first);
    assert_eq!(
        fs::metadata(&path).expect("元数据").len(),
        first.object.stored_size
    );

    // 2. 库里有行、对象健康：沿用，不写。
    let again = prepare_bytes(session, bytes.as_bytes()).expect("再准备");
    assert!(!again.object.written && !again.object.repaired);
    assert_eq!(again.object.stored_size, first.object.stored_size);
    assert_eq!(again.object.key_id, first.object.key_id);

    // 3. 库里有行、对象文件丢了（掉电或误删）：重写，记为 repaired；之后完整校验通过。
    fs::remove_file(&path).expect("删对象");
    let healed = prepare_bytes(session, bytes.as_bytes()).expect("修复");
    assert!(healed.object.written && healed.object.repaired);
    assert_eq!(
        vault_of(session).verify(&healed.object_id).expect("校验"),
        bytes.len() as u64
    );

    // 4. 库里有行、对象被截断（长度与大小不符）：同样重写。
    let truncated = fs::read(&path).expect("读对象");
    fs::write(&path, &truncated[..truncated.len() - 20]).expect("截断");
    let healed = prepare_bytes(session, bytes.as_bytes()).expect("修复");
    assert!(healed.object.repaired);
    assert_eq!(
        vault_of(session).verify(&healed.object_id).expect("校验"),
        bytes.len() as u64
    );

    // 5. 重写过的对象事实在记录时更新（密文长度与密钥 ID 取自这次写入）。
    let before = session
        .db
        .read(|view| store::find_object(view, &crate::infra::db::hex_lower(&healed.object_id.0)))
        .expect("读")
        .expect("有对象事实");
    assert_eq!(before.stored_size, healed.object.stored_size);
}

#[test]
fn sec_004_an_orphan_object_without_a_row_is_reused_only_after_a_full_verification() {
    let project = TestProject::new();
    let session = &project.session;
    let bytes = "崩溃遗留的孤儿对象".repeat(500);

    // 对象已发布、库里没有行（事务没提交）：完整校验通过就沿用。
    let first = prepare_bytes(session, bytes.as_bytes()).expect("准备");
    assert!(first.object.written);
    assert_eq!(count(session, "SELECT count(*) FROM ing_document"), 0);
    let reused = prepare_bytes(session, bytes.as_bytes()).expect("再准备");
    assert!(
        !reused.object.written && !reused.object.repaired,
        "孤儿通过校验：沿用"
    );

    // 孤儿被改坏（长度不变，只有完整校验发现得了）：重写，记为 repaired。
    let path = object_path(session, &first);
    let mut damaged = fs::read(&path).expect("读对象");
    let at = HEADER_LEN + 7;
    damaged[at] ^= 0x55;
    fs::write(&path, &damaged).expect("改坏");
    assert!(vault_of(session).verify(&first.object_id).is_err());
    let rewritten = prepare_bytes(session, bytes.as_bytes()).expect("重写");
    assert!(rewritten.object.written && rewritten.object.repaired);
    assert_eq!(
        vault_of(session).verify(&first.object_id).expect("校验"),
        bytes.len() as u64
    );
}

#[test]
fn sec_004_plan_object_refuses_a_document_row_whose_size_contradicts_the_content() {
    let project = TestProject::new();
    let session = &project.session;
    let prepared = prepare_bytes(session, b"size mismatch").expect("准备");
    record_file(
        session,
        &prepared,
        "a.txt",
        0,
        DuplicatePolicy::Append,
        None,
    );
    let vault = vault_of(session);
    // 同一个文档 ID 却报另一个大小：库损坏，拒绝而不是动对象。
    let plan = plan_object(
        &session.db,
        &vault,
        &prepared.object_id,
        &prepared.document_id,
        prepared.size + 1,
    );
    assert!(
        matches!(plan, Err(IngestError::Integrity { .. })),
        "{plan:?}"
    );
    // 大小相符：沿用。
    assert!(matches!(
        plan_object(
            &session.db,
            &vault,
            &prepared.object_id,
            &prepared.document_id,
            prepared.size
        ),
        Ok(ObjectPlan::Reuse(_))
    ));
}

#[test]
fn ing_005_duplicate_content_appends_a_provenance_without_a_second_object_or_task() {
    let project = TestProject::new();
    let session = &project.session;
    let bytes = b"same bytes in two files";

    let first_prepared = prepare_bytes(session, bytes).expect("准备");
    let first = record_file(
        session,
        &first_prepared,
        "first.txt",
        0,
        DuplicatePolicy::Append,
        Some("客户邮件"),
    );
    assert!(first.new_document && first.duplicate_of.is_none());
    assert_eq!(first.batch_id.as_deref(), Some(BATCH));
    assert_eq!(job_count(session), 1, "新文档入队一个解析任务");

    let second_prepared = prepare_bytes(session, bytes).expect("再准备");
    assert_eq!(second_prepared.document_id, first_prepared.document_id);
    let second = record_file(
        session,
        &second_prepared,
        "copy of first.txt",
        1,
        DuplicatePolicy::Append,
        None,
    );
    assert!(!second.new_document, "内容已在库里");
    assert!(second.provenance_id.is_some(), "append 追加一条出处");

    // 与谁重复：首次出处的批次、原文件名、来源、方式与导入时间。
    let duplicate = second.duplicate_of.expect("带首次信息");
    assert_eq!(duplicate.document_id, first_prepared.document_id);
    assert_eq!(duplicate.first_batch_id, BATCH);
    assert_eq!(duplicate.first_file_name.as_deref(), Some("first.txt"));
    assert_eq!(duplicate.first_source.as_deref(), Some("客户邮件"));
    assert_eq!(duplicate.first_method, codes::method::FOLDER);
    assert!(
        duplicate.first_imported_at.ends_with('Z') && duplicate.first_imported_at.contains('T'),
        "{}",
        duplicate.first_imported_at
    );

    // 一份文档、一个对象、两条出处、一个任务。
    assert_eq!(count(session, "SELECT count(*) FROM ing_document"), 1);
    assert_eq!(count(session, "SELECT count(*) FROM ing_object"), 1);
    assert_eq!(count(session, "SELECT count(*) FROM ing_provenance"), 2);
    assert_eq!(job_count(session), 1, "重复内容不再入队（ING-005）");
}

#[test]
fn ing_005_remind_policy_writes_no_provenance_for_duplicate_content() {
    let project = TestProject::new();
    let session = &project.session;
    let prepared = prepare_bytes(session, b"remind me").expect("准备");
    let first = record_file(
        session,
        &prepared,
        "a.txt",
        0,
        DuplicatePolicy::Remind,
        None,
    );
    assert!(
        first.new_document && first.provenance_id.is_some(),
        "新内容照常写出处"
    );

    let again = record_file(
        session,
        &prepared,
        "b.txt",
        1,
        DuplicatePolicy::Remind,
        None,
    );
    assert!(!again.new_document);
    assert!(again.provenance_id.is_none(), "remind 不追加出处");
    assert_eq!(
        again
            .duplicate_of
            .expect("仍告知与谁重复")
            .first_file_name
            .as_deref(),
        Some("a.txt")
    );
    assert_eq!(count(session, "SELECT count(*) FROM ing_provenance"), 1);
    assert_eq!(job_count(session), 1);
}

#[test]
fn ing_005_recording_the_same_provenance_again_is_idempotent() {
    // 续导会重做同一个条目：出处 ID 由 (批次, 路径) 确定，重写什么也不改。
    let project = TestProject::new();
    let session = &project.session;
    let prepared = prepare_bytes(session, b"resume me").expect("准备");
    record_file(
        session,
        &prepared,
        "a.txt",
        0,
        DuplicatePolicy::Append,
        None,
    );
    let again = record_file(
        session,
        &prepared,
        "a.txt",
        0,
        DuplicatePolicy::Append,
        None,
    );
    assert!(!again.new_document);
    assert_eq!(count(session, "SELECT count(*) FROM ing_provenance"), 1);
    assert_eq!(count(session, "SELECT count(*) FROM ing_document"), 1);
    assert_eq!(job_count(session), 1);
    // 排除自己之后没有别的出处：不会说“与自己重复”。
    assert!(again.duplicate_of.is_none());
}

#[test]
fn ing_005_the_first_provenance_inside_one_transaction_is_decided_by_the_ordinal() {
    // 同一组事务里的行共用同一个 HLC：“首次出现”由批内序号决定，与写入的先后（线程调度）无关。
    let project = TestProject::new();
    let session = &project.session;
    let prepared = prepare_bytes(session, b"same content, three files").expect("准备");
    let ids = ids_of(session);
    let names = [("late.txt", 9u64), ("first.txt", 2), ("middle.txt", 5)];
    write_tx(session, |tx| {
        for (name, ordinal) in names {
            let abs = format!(r"D:\资料\{name}");
            let item = file_item_ids(&ids, BATCH, abs.as_bytes())?;
            record_content(
                tx,
                &prepared,
                &ContentContext {
                    on_duplicate: DuplicatePolicy::Append,
                    source: None,
                    kind: ProvenanceKind::File {
                        batch_id: BATCH,
                        ordinal,
                        origin: FileOrigin {
                            provenance_id: &item.provenance_id,
                            method: codes::method::FOLDER,
                            parent_document_id: None,
                            relation: None,
                            abs_path: &abs,
                            path_raw: None,
                            rel_path: Some(name),
                            file_name: name,
                            size: Some(prepared.size),
                            modified_ms: None,
                            created_ms: None,
                            zone_raw: None,
                            origin_url: None,
                            referrer_url: None,
                            zone_id: None,
                        },
                    },
                },
            )?;
        }
        Ok::<(), IngestError>(())
    });
    let first = session
        .db
        .read(|view| store::first_provenance(view, &prepared.document_id, None))
        .expect("读")
        .expect("有出处");
    assert_eq!(
        (first.file_name.as_deref(), first.ordinal),
        (Some("first.txt"), 2)
    );
    // 全部出处按同一个顺序列出：2、5、9。
    let listed = session
        .db
        .read(|view| store::list_provenance(view, &prepared.document_id, 10, 0))
        .expect("读");
    let ordinals: Vec<u64> = listed.iter().map(|row| row.ordinal).collect();
    assert_eq!(ordinals, [2, 5, 9]);
    // 排除某一条后，首次出处是剩下的最小者。
    let excluding_first = session
        .db
        .read(|view| {
            store::first_provenance(view, &prepared.document_id, Some(&first.provenance_id))
        })
        .expect("读")
        .expect("有出处");
    assert_eq!(excluding_first.ordinal, 5);
    assert_eq!(job_count(session), 1);
}

#[test]
fn ing_005_note_content_records_a_done_note_batch_with_a_note_provenance() {
    let project = TestProject::new();
    let session = &project.session;
    let ids = ids_of(session);
    let note_id = "0190aaaa-0000-7000-8000-0000000000e1";
    let text = "OA 系统管理员账号在便签里";
    let prepared = prepare_bytes(session, text.as_bytes()).expect("准备");
    let recorded = write_tx(session, |tx| {
        record_content(
            tx,
            &prepared,
            &ContentContext {
                on_duplicate: DuplicatePolicy::Append,
                source: Some("现场口述"),
                kind: ProvenanceKind::Note { note_id, ids: &ids },
            },
        )
    });
    assert!(recorded.new_document);
    let batch_id = recorded.batch_id.clone().expect("笔记有自己的批次");
    let provenance_id = recorded.provenance_id.clone().expect("有出处");
    assert!(crate::infra::ids::is_uuid_v7(&batch_id));
    assert_eq!(
        provenance_id,
        note_item_ids(&ids, &batch_id, note_id)
            .expect("ID")
            .provenance_id
    );

    let batch = session
        .db
        .read(|view| store::find_batch(view, &batch_id))
        .expect("读")
        .expect("批次");
    assert_eq!(batch.kind, codes::kind::NOTE);
    assert_eq!(batch.source.as_deref(), Some("现场口述"));
    assert_eq!(batch.on_duplicate, "append");
    let run = batch.run.expect("运行记录");
    assert_eq!(run.state, codes::state::DONE);
    assert_eq!(run.request, None);
    assert_eq!(
        (
            run.counts.files_seen,
            run.counts.imported,
            run.counts.bytes_new
        ),
        (1, 1, text.len() as u64)
    );

    let provenance = session
        .db
        .read(|view| store::find_provenance(view, &provenance_id))
        .expect("读")
        .expect("出处");
    assert_eq!(provenance.method, codes::method::NOTE);
    assert_eq!(provenance.rel_path, None);
    assert_eq!(provenance.abs_path, None);
    assert_eq!(provenance.source.as_deref(), Some("现场口述"));
    assert_eq!(provenance.size, Some(text.len() as u64));

    let items = session
        .db
        .read(|view| store::list_items(view, &batch_id, None, 10, 0))
        .expect("读");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].status, codes::status::IMPORTED);
    assert_eq!(items[0].path, "");
    assert_eq!(
        items[0].document_id.as_deref(),
        Some(prepared.document_id.as_str())
    );
    assert_eq!(job_count(session), 1);
}

#[test]
fn ing_005_note_duplicates_follow_the_policy() {
    let project = TestProject::new();
    let session = &project.session;
    let ids = ids_of(session);
    let text = b"the same note text";
    let prepared = prepare_bytes(session, text).expect("准备");
    let add = |policy: DuplicatePolicy, note_id: &str| -> Recorded {
        write_tx(session, |tx| {
            record_content(
                tx,
                &prepared,
                &ContentContext {
                    on_duplicate: policy,
                    source: None,
                    kind: ProvenanceKind::Note { note_id, ids: &ids },
                },
            )
        })
    };
    let first = add(
        DuplicatePolicy::Append,
        "0190aaaa-0000-7000-8000-0000000000e1",
    );
    assert!(first.new_document);

    // append：新批次、新出处，带首次信息；文档与任务不增加。
    let second = add(
        DuplicatePolicy::Append,
        "0190aaaa-0000-7000-8000-0000000000e2",
    );
    assert!(!second.new_document && second.batch_id.is_some() && second.provenance_id.is_some());
    let duplicate = second.duplicate_of.expect("带首次信息");
    assert_eq!(
        duplicate.first_batch_id,
        first.batch_id.clone().expect("批次")
    );
    assert_eq!(duplicate.first_method, codes::method::NOTE);
    assert_eq!(count(session, "SELECT count(*) FROM ing_document"), 1);
    assert_eq!(count(session, "SELECT count(*) FROM ing_provenance"), 2);
    assert_eq!(count(session, "SELECT count(*) FROM ing_batch"), 2);
    assert_eq!(job_count(session), 1);
    let batch = session
        .db
        .read(|view| store::find_batch(view, &second.batch_id.clone().expect("批次")))
        .expect("读")
        .expect("批次");
    let run = batch.run.expect("运行记录");
    assert_eq!((run.counts.imported, run.counts.duplicate), (0, 1));
    assert_eq!(run.counts.bytes_dup, text.len() as u64);

    // remind：什么也不建（没有批次、没有出处），只告知与谁重复。
    let third = add(
        DuplicatePolicy::Remind,
        "0190aaaa-0000-7000-8000-0000000000e3",
    );
    assert!(!third.new_document);
    assert!(third.batch_id.is_none() && third.provenance_id.is_none());
    assert!(third.duplicate_of.is_some());
    assert_eq!(count(session, "SELECT count(*) FROM ing_batch"), 2);
    assert_eq!(count(session, "SELECT count(*) FROM ing_provenance"), 2);
}

#[test]
fn ing_005_a_failed_transaction_leaves_no_document_row_for_an_already_written_object() {
    // 对象先于数据库行落盘：事务回滚后只剩孤儿对象，库里没有任何一行（之后重新导入会校验后沿用）。
    let project = TestProject::new();
    let session = &project.session;
    let prepared = prepare_bytes(session, b"rolled back").expect("准备");
    let failed = session.db.write(
        crate::infra::db::OpSpec::new(
            clairmap_contracts::audit::AuditAction::Import,
            clairmap_contracts::audit::Via::Cli,
        ),
        |tx| -> Result<(), IngestError> {
            let ids = ids_of(session);
            let item = file_item_ids(&ids, BATCH, b"x")?;
            record_content(
                tx,
                &prepared,
                &ContentContext {
                    on_duplicate: DuplicatePolicy::Append,
                    source: None,
                    kind: ProvenanceKind::File {
                        batch_id: BATCH,
                        ordinal: 0,
                        origin: FileOrigin {
                            provenance_id: &item.provenance_id,
                            method: codes::method::FILE,
                            parent_document_id: None,
                            relation: None,
                            abs_path: "x",
                            path_raw: None,
                            rel_path: None,
                            file_name: "x",
                            size: Some(prepared.size),
                            modified_ms: None,
                            created_ms: None,
                            zone_raw: None,
                            origin_url: None,
                            referrer_url: None,
                            zone_id: None,
                        },
                    },
                },
            )?;
            Err(IngestError::Conflict {
                reason: "模拟提交前失败",
            })
        },
    );
    assert!(failed.is_err());
    for table in ["ing_document", "ing_object", "ing_provenance"] {
        assert_eq!(count(session, &format!("SELECT count(*) FROM {table}")), 0);
    }
    assert_eq!(job_count(session), 0, "任务入队随事务一起回滚");
    // 对象文件还在（孤儿），重新准备时校验通过并沿用。
    assert!(object_path(session, &prepared).is_file());
    let again = prepare_bytes(session, b"rolled back").expect("再准备");
    assert!(!again.object.written);
}

#[test]
fn ing_003_prepare_bytes_never_writes_outside_the_object_and_staging_directories() {
    let project = TestProject::new();
    let session = &project.session;
    prepare_bytes(session, b"layout check").expect("准备");
    let mut top: Vec<String> = fs::read_dir(&session.dir)
        .expect("读目录")
        .map(|entry| {
            entry
                .expect("项")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    top.sort();
    // 项目目录里：对象、暂存、项目库与密钥（及其 WAL 与锁文件），没有别的。
    for name in &top {
        assert!(
            name == "objects"
                || name == "staging"
                || name == "project.key"
                || name.starts_with("project.db"),
            "意外的项目目录项 {name}"
        );
    }
    // 暂存目录里没有残留。
    assert_eq!(
        fs::read_dir(session.dir.join("staging"))
            .expect("读暂存")
            .count(),
        0
    );
}
