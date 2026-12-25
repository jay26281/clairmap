//! 版本所有权、显式历史、游标失效与认证对象（NTE-003、PRJ-006）。

use clairmap_contracts::audit::Via;
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::ingest::DuplicatePolicy;
use serde_json::{Value, json};

use super::support::{add, job_count, object_file, sha256_hex_of};
use crate::Engine;
use crate::infra::db::SqlError;
use crate::infra::ids::uuid_v7;
use crate::modules::ingest::test_support::{TestProject, ids_of, write_tx};
use crate::modules::ingest::{self, ContentContext, DocumentVisibility, ProvenanceKind};
use crate::modules::note::store;
use crate::modules::project::ProjectSession;

fn ok(engine: &Engine, command: &str, params: Value) -> Value {
    let reply = engine.run_command(command, params).expect("命令成功");
    assert!(reply.error.is_none());
    reply.data
}

fn fails(engine: &Engine, command: &str, params: Value, expected: ErrorCode) {
    let error = engine
        .run_command(command, params)
        .expect_err("命令应被拒绝");
    assert_eq!(error.code, expected);
}

#[test]
fn nte_003_doc_show_omits_a_version_with_another_notes_provenance() {
    let project = TestProject::new();
    let session = &project.session;
    let first = add(session, "核对共享文档的笔记出处");
    let other = add(session, "核对共享文档的笔记出处");
    let first_id = first.note_id.as_deref().expect("笔记 ID");
    let other_id = other.note_id.as_deref().expect("另一笔记 ID");
    let other_version = session
        .db
        .read(|view| store::current_version(view, other_id))
        .expect("查询版本")
        .expect("另一笔记的版本");

    // 让第一条笔记指向第二条笔记的真实出处。该出处仍为活笔记出处，但归属不对。
    write_tx(session, |tx| {
        tx.execute(
            "UPDATE nte_note_version SET provenance_id = ?2 WHERE note_id = ?1",
            &[first_id.into(), (&other_version.provenance_id).into()],
        )?;
        Ok::<_, SqlError>(())
    });

    let engine = project.env.engine();
    let mut shown = ok(
        &engine,
        "doc.show",
        json!({ "document": first.document_id }),
    );
    // 来源与时间取自它自己的出处；其余字段逐字核对。
    let origin = shown["notes"][0]
        .as_object_mut()
        .and_then(|note| note.remove("origin"))
        .expect("当前版本带来源");
    assert_eq!(
        Some(&origin["batch_id"]),
        other.batch_id.as_deref().map(Value::from).as_ref()
    );
    assert_eq!(
        shown["notes"],
        json!([{ "note_id": other_id, "version_id": other_version.version_id, "state": "current" }]),
    );
    fails(
        &engine,
        "note.history",
        json!({ "note": first_id }),
        ErrorCode::Integrity,
    );
}

/// 仅造数据夹具：没有笔记编辑命令；实际写入走 ingest 的内容事实接口，不跨模块改表。
fn seed_version(session: &ProjectSession, note: &str, old_doc: &str, body: &str) -> String {
    let prepared = ingest::prepare_bytes(session, body.as_bytes()).expect("准备笔记正文");
    let version = uuid_v7().expect("版本 ID");
    let ids = ids_of(session);
    write_tx(session, |tx| {
        let recorded = ingest::record_content(
            tx,
            &prepared,
            &ContentContext {
                on_duplicate: DuplicatePolicy::Append,
                source: None,
                kind: ProvenanceKind::Note {
                    note_id: note,
                    ids: &ids,
                },
            },
        )?;
        assert!(store::insert_version(
            tx,
            note,
            &version,
            &prepared.document_id,
            &recorded.provenance_id.expect("笔记出处")
        )?);
        ingest::visibility_fixture(tx, old_doc, DocumentVisibility::History)?;
        Ok::<_, ingest::IngestError>(())
    });
    version
}

#[test]
fn nte_003_note_history_uses_exact_version_and_snapshot_bound_pagination() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let note = add(&project.session, "初版原文");
    let id = note.note_id.as_deref().expect("笔记 ID");
    let v1 = project
        .session
        .db
        .read(|view| store::current_version(view, id))
        .expect("初版版本")
        .expect("有版本")
        .version_id;
    let v2 = seed_version(&project.session, id, &note.document_id, "第二版原文");
    // 同一文档可能有多条笔记；不能按共享文档替换选定笔记或版本。
    let other = add(&project.session, "第二版原文");
    let other_id = other.note_id.as_deref().expect("另一条笔记");
    let other_v = project
        .session
        .db
        .read(|view| store::current_version(view, other_id))
        .expect("版本")
        .expect("有版本")
        .version_id;
    let before_chain = project.runtime.audit_chain_counts();
    let before_jobs = job_count(&project.session);

    let first = ok(&engine, "note.history", json!({ "note": id, "limit": 1 }));
    let cursor = first["next_cursor"].as_str().expect("游标");
    assert_eq!(first["versions"][0]["version_id"], v2);
    assert_eq!(first["versions"][0]["state"], "current");
    let second = ok(
        &engine,
        "note.history",
        json!({ "note": id, "limit": 1, "cursor": cursor }),
    );
    assert!(second.get("next_cursor").is_none());
    let old = &second["versions"][0];
    assert_eq!(old["state"], "superseded");
    assert_eq!(old["version_id"], v1);
    assert_eq!(old["document_id"], note.document_id);
    assert_eq!(old["content_sha256"], sha256_hex_of("初版原文"));
    let shown = ok(&engine, "note.show", json!({ "note": id, "version": v1 }));
    assert_eq!(&shown["version"], old);
    assert_eq!(shown["window"]["text"], "初版原文");
    let current = ok(&engine, "note.show", json!({ "note": id }));
    assert_eq!(current["version"]["version_id"], v2);
    fails(
        &engine,
        "note.show",
        json!({ "note": id, "version": other_v }),
        ErrorCode::NotFound,
    );
    fails(
        &engine,
        "note.history",
        json!({ "note": other_id, "cursor": cursor }),
        ErrorCode::Usage,
    );
    let tampered = format!(
        "{}{rest}",
        if cursor.starts_with('A') { 'B' } else { 'A' },
        rest = &cursor[1..]
    );
    fails(
        &engine,
        "note.history",
        json!({ "note": id, "cursor": tampered }),
        ErrorCode::Usage,
    );
    fails(
        &engine,
        "doc.show",
        json!({ "document": note.document_id }),
        ErrorCode::NotFound,
    );
    assert_eq!(project.runtime.audit_chain_counts(), before_chain);
    assert_eq!(job_count(&project.session), before_jobs);

    let different_project = project.create_project("历史隔离测试", "历史隔离");
    fails(
        &engine,
        "note.history",
        json!({ "note": id, "project": different_project, "cursor": cursor }),
        ErrorCode::Usage,
    );
    fails(
        &engine,
        "note.history",
        json!({ "note": id, "cursor": cursor }),
        ErrorCode::Conflict,
    );
    let page = ok(&engine, "note.history", json!({ "note": id, "limit": 1 }));
    let cursor = page["next_cursor"].as_str().expect("新游标");
    write_tx(&project.session, |tx| {
        tx.execute(
            "UPDATE nte_note_version SET deleted = 1 WHERE note_id = ?1 AND version_id = ?2",
            &[id.into(), (&v1).into()],
        )?;
        Ok::<_, SqlError>(())
    });
    fails(
        &engine,
        "note.history",
        json!({ "note": id, "cursor": cursor }),
        ErrorCode::Conflict,
    );
    fails(
        &engine,
        "note.show",
        json!({ "note": id, "version": v1 }),
        ErrorCode::NotFound,
    );
    write_tx(&project.session, |tx| {
        tx.execute(
            "UPDATE nte_note SET deleted = 1 WHERE note_id = ?1",
            &[id.into()],
        )?;
        Ok::<_, SqlError>(())
    });
    fails(
        &engine,
        "note.show",
        json!({ "note": id }),
        ErrorCode::NotFound,
    );
    fails(
        &engine,
        "note.history",
        json!({ "note": id }),
        ErrorCode::NotFound,
    );
}

#[test]
fn nte_003_prj_006_note_reads_archived_without_write_or_model_access() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let archived = project.create_project("笔记归档测试", "笔记归档");
    let session = project.session_of(&archived);
    let note = add(&session, "归档笔记");
    let id = note.note_id.as_deref().expect("笔记 ID");
    drop(session);
    ok(&engine, "project.archive", json!({ "project": archived }));
    let before = project.runtime.audit_chain_counts();
    let params = json!({ "project": archived, "note": id });
    for command in ["note.history", "note.show"] {
        ok(&engine, command, params.clone());
        fails(
            &project.env.engine().with_via(Via::Mcp),
            command,
            params.clone(),
            ErrorCode::Denied,
        );
    }
    assert_eq!(project.runtime.audit_chain_counts(), before);
}

#[test]
fn nte_003_sec_004_bad_object_never_returns_even_an_untampered_prefix() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let body = "原文".repeat(20_000);
    let note = add(&project.session, &body);
    let id = note.note_id.as_deref().expect("笔记 ID");
    let path = object_file(&project.session, &body);
    let mut cipher = std::fs::read(&path).expect("读密文");
    *cipher.last_mut().expect("有认证数据") ^= 1;
    std::fs::write(&path, &cipher).expect("损坏末块");
    let before = project.runtime.audit_chain_counts();
    ok(&engine, "note.history", json!({ "note": id }));
    fails(
        &engine,
        "note.show",
        json!({ "note": id, "limit": 8 }),
        ErrorCode::Integrity,
    );
    assert_eq!(std::fs::read(&path).expect("没有修复密文"), cipher);
    assert_eq!(project.runtime.audit_chain_counts(), before);
}

#[test]
fn nte_003_note_bad_utf8_offsets_and_too_small_windows_fail_but_eof_is_valid() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let note = add(&project.session, "😀甲");
    let id = note.note_id.as_deref().expect("笔记 ID");
    for params in [
        json!({ "note": id, "offset": 1 }),
        json!({ "note": id, "offset": 8 }),
        json!({ "note": id, "limit": 3 }),
    ] {
        fails(&engine, "note.show", params, ErrorCode::Usage);
    }
    let eof = ok(&engine, "note.show", json!({ "note": id, "offset": 7 }));
    assert_eq!(eof["window"]["text"], "");
    assert!(eof["window"].get("next_offset").is_none());
}
