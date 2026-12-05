//! 重复提醒（NTE-002）：同样的文本再添加，`append` 与 `remind` 两种策略；文本已作为文件导入过；并发添加同一段文本。

use clairmap_contracts::ingest::DuplicatePolicy;

use super::support::{
    FILE_BATCH, add, add_with, batch, import_as_file, ing_count, items, job_count,
    object_file_count, object_id_of,
};
use crate::infra::ids::is_uuid_v7;
use crate::modules::ingest::document_id_of;
use crate::modules::ingest::test_support::TestProject;
use crate::modules::note::store::{count_notes, note_exists, note_of_document, versions_of};

fn notes_in_total(session: &crate::modules::project::ProjectSession) -> u64 {
    session.db.read(count_notes).expect("笔记总数")
}

#[test]
fn nte_002_the_same_text_added_twice_reports_the_first_appearance() {
    let project = TestProject::new();
    let session = &project.session;
    let text = "VPN 账号 vpn_admin，口令贴在显示器上";
    let first = add_with(session, text, DuplicatePolicy::Append, Some("现场口述"));
    assert!(first.duplicate.is_none());

    // append：仍新建一条笔记、一个批次与一条出处；文档、对象与任务不增加；结果带首次出现的信息。
    let second = add_with(session, text, DuplicatePolicy::Append, Some("微信群记录"));
    assert!(second.created_note && !second.created_document);
    assert_ne!(second.note_id, first.note_id, "新笔记有新 ID");
    assert_eq!(second.document_id, first.document_id, "同一个文档");
    assert_ne!(second.batch_id, first.batch_id);
    assert_ne!(second.provenance_id, first.provenance_id);
    let duplicate = second.duplicate.clone().expect("带首次出现的信息");
    assert_eq!(duplicate.document_id, first.document_id);
    assert_eq!(Some(&duplicate.first_batch_id), first.batch_id.as_ref());
    assert_eq!(duplicate.first_method, "note");
    assert_eq!(duplicate.first_source.as_deref(), Some("现场口述"));
    assert_eq!(duplicate.first_file_name, None, "笔记没有文件名");
    assert!(
        duplicate.first_imported_at.len() == 24 && duplicate.first_imported_at.ends_with('Z'),
        "RFC 3339（UTC，毫秒）：{}",
        duplicate.first_imported_at
    );

    assert_eq!(ing_count(session, "document"), 1);
    assert_eq!(ing_count(session, "provenance"), 2);
    assert_eq!(ing_count(session, "batch"), 2);
    assert_eq!(object_file_count(session), 1);
    assert_eq!(job_count(session), 1, "重复内容不再入队解析任务");
    assert_eq!(notes_in_total(session), 2);

    // 新笔记的批次把它记为重复，条目状态是 duplicate。
    let run = batch(session, &second.batch_id.clone().expect("批次"));
    assert_eq!(run.source.as_deref(), Some("微信群记录"));
    assert_eq!((run.imported, run.duplicate), (0, 1));
    assert_eq!((run.bytes_new, run.bytes_dup), (0, text.len() as i64));
    let rows = items(session, &second.batch_id.clone().expect("批次"));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "duplicate");
    assert_eq!(rows[0].2.as_deref(), Some(first.document_id.as_str()));

    // 两条笔记各有自己的版本，指向同一个文档、各自的出处；内容“已经是哪条笔记”按最早的那条。
    for added in [&first, &second] {
        let note_id = added.note_id.clone().expect("笔记");
        let versions = session
            .db
            .read(|view| versions_of(view, &note_id))
            .expect("版本");
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].1, first.document_id);
        assert_eq!(Some(&versions[0].2), added.provenance_id.as_ref());
    }
    assert_eq!(
        session
            .db
            .read(|view| note_of_document(view, &first.document_id))
            .expect("读"),
        first.note_id
    );

    // 第三次：首次出现的信息不变，仍指向第一条。
    let third = add(session, text);
    let duplicate = third.duplicate.expect("重复");
    assert_eq!(Some(&duplicate.first_batch_id), first.batch_id.as_ref());
    assert_eq!(duplicate.first_source.as_deref(), Some("现场口述"));
    assert_eq!(notes_in_total(session), 3);
    assert_eq!(ing_count(session, "provenance"), 3);
    assert_eq!(job_count(session), 1);
}

#[test]
fn nte_002_remind_returns_the_existing_note_and_creates_nothing() {
    let project = TestProject::new();
    let session = &project.session;
    let text = "机房门禁卡放在前台抽屉";
    let first = add_with(session, text, DuplicatePolicy::Append, Some("现场口述"));
    let second = add_with(session, text, DuplicatePolicy::Append, None);
    assert!(second.created_note);
    let before = (
        notes_in_total(session),
        ing_count(session, "batch"),
        ing_count(session, "provenance"),
        ing_count(session, "item"),
        ing_count(session, "document"),
        job_count(session),
    );

    let reminded = add_with(session, text, DuplicatePolicy::Remind, Some("再次提醒"));
    assert!(!reminded.created_note && !reminded.created_document);
    assert_eq!(
        reminded.note_id, first.note_id,
        "返回已有的笔记（最早的那一条）"
    );
    assert_eq!(reminded.document_id, first.document_id);
    assert!(reminded.batch_id.is_none() && reminded.provenance_id.is_none());
    assert_eq!(reminded.size, text.len() as u64);
    let duplicate = reminded.duplicate.expect("带首次出现的信息");
    assert_eq!(Some(&duplicate.first_batch_id), first.batch_id.as_ref());
    assert_eq!(duplicate.first_method, "note");
    assert_eq!(duplicate.first_source.as_deref(), Some("现场口述"));

    // 什么也没有新建：笔记、批次、出处、条目、文档、任务、对象都不变。
    assert_eq!(
        before,
        (
            notes_in_total(session),
            ing_count(session, "batch"),
            ing_count(session, "provenance"),
            ing_count(session, "item"),
            ing_count(session, "document"),
            job_count(session),
        )
    );
    assert_eq!(object_file_count(session), 1);
}

#[test]
fn nte_002_remind_on_new_text_creates_the_note_as_usual() {
    let project = TestProject::new();
    let session = &project.session;
    let added = add_with(
        session,
        "第一次出现的文本",
        DuplicatePolicy::Remind,
        Some("口述"),
    );
    assert!(added.created_note && added.created_document);
    assert!(added.duplicate.is_none());
    let batch_id = added.batch_id.clone().expect("批次");
    assert_eq!(batch(session, &batch_id).on_duplicate, "remind");
    assert!(is_uuid_v7(&added.note_id.clone().expect("笔记")));
    assert_eq!(ing_count(session, "provenance"), 1);
    assert_eq!(job_count(session), 1);
}

#[test]
fn nte_002_text_already_imported_as_a_file_is_reported_as_a_duplicate_of_that_file() {
    let project = TestProject::new();
    let session = &project.session;
    let text = "admin / Oa@2026\r\n（原来是个文本文件）";
    let imported = import_as_file(session, text, "口令清单.txt", Some("甲方共享盘"));
    assert!(imported.new_document);
    assert_eq!(job_count(session), 1);

    // append：新建笔记并追加出处，带文件那一边的首次出现信息；不重复存储，不重复入队。
    let added = add_with(session, text, DuplicatePolicy::Append, Some("现场口述"));
    assert!(added.created_note && !added.created_document);
    assert_eq!(
        added.document_id,
        document_id_of(&object_id_of(session, text)),
        "同一份内容同一个文档"
    );
    let duplicate = added.duplicate.clone().expect("报重复");
    assert_eq!(duplicate.first_method, "folder", "首次出现是文件导入");
    assert_eq!(duplicate.first_file_name.as_deref(), Some("口令清单.txt"));
    assert_eq!(duplicate.first_source.as_deref(), Some("甲方共享盘"));
    assert_eq!(duplicate.first_batch_id, FILE_BATCH);
    assert_eq!(ing_count(session, "document"), 1);
    assert_eq!(ing_count(session, "provenance"), 2);
    assert_eq!(job_count(session), 1);
    assert_eq!(object_file_count(session), 1);
    assert_eq!(notes_in_total(session), 1);
    // 内容“已经是哪条笔记”：现在是刚建的这条。
    assert_eq!(
        session
            .db
            .read(|view| note_of_document(view, &added.document_id))
            .expect("读"),
        added.note_id
    );
}

#[test]
fn nte_002_remind_for_text_imported_as_a_file_creates_no_note() {
    let project = TestProject::new();
    let session = &project.session;
    let text = "只作为文件导入过的内容";
    import_as_file(session, text, "说明.txt", None);

    let reminded = add_with(session, text, DuplicatePolicy::Remind, None);
    assert!(reminded.note_id.is_none(), "内容没有对应的笔记");
    assert!(!reminded.created_note && !reminded.created_document);
    assert!(reminded.batch_id.is_none() && reminded.provenance_id.is_none());
    let duplicate = reminded.duplicate.expect("带文件那一边的信息");
    assert_eq!(duplicate.first_method, "folder");
    assert_eq!(duplicate.first_file_name.as_deref(), Some("说明.txt"));
    assert_eq!(duplicate.first_source, None);

    assert_eq!(notes_in_total(session), 0);
    assert_eq!(ing_count(session, "batch"), 0);
    assert_eq!(ing_count(session, "provenance"), 1);
    assert_eq!(job_count(session), 1);
}

#[test]
fn nte_002_texts_that_differ_only_in_whitespace_are_different_content() {
    let project = TestProject::new();
    let session = &project.session;
    let a = add(session, "abc");
    let b = add(session, "abc\n");
    let c = add(session, " abc");
    assert!(a.created_document && b.created_document && c.created_document);
    assert!(a.duplicate.is_none() && b.duplicate.is_none() && c.duplicate.is_none());
    assert_ne!(a.document_id, b.document_id);
    assert_ne!(a.document_id, c.document_id);
    assert_eq!(ing_count(session, "document"), 3);
    assert_eq!(job_count(session), 3);
    assert_eq!(object_file_count(session), 3);
}

#[test]
fn nte_002_two_sessions_adding_the_same_text_at_once_make_one_document() {
    // 另一个进程（另一组连接）同时添加同一段文本：对象发布与文档登记都以“先到先得”裁决，没有错误，也没有重复的文档与任务。
    for round in 0..4 {
        let project = TestProject::new();
        let other = project.open_session();
        let text = format!("并发添加同一段文本，第 {round} 轮");
        let (first, second) = std::thread::scope(|scope| {
            let a = scope.spawn(|| add(&project.session, &text));
            let b = scope.spawn(|| add(&other, &text));
            (a.join().expect("线程 a"), b.join().expect("线程 b"))
        });
        assert_eq!(first.document_id, second.document_id);
        assert_ne!(first.note_id, second.note_id);
        let created: Vec<bool> = vec![first.created_document, second.created_document];
        assert_eq!(
            created.iter().filter(|created| **created).count(),
            1,
            "恰好一个是第一次出现：{created:?}"
        );
        let duplicates = [&first, &second]
            .iter()
            .filter(|added| added.duplicate.is_some())
            .count();
        assert_eq!(duplicates, 1, "另一个带重复信息");
        let session = &project.session;
        assert_eq!(ing_count(session, "document"), 1);
        assert_eq!(ing_count(session, "provenance"), 2);
        assert_eq!(job_count(session), 1);
        assert_eq!(object_file_count(session), 1);
        assert_eq!(notes_in_total(session), 2);
        for added in [&first, &second] {
            let note_id = added.note_id.clone().expect("笔记");
            assert!(
                session
                    .db
                    .read(|view| note_exists(view, &note_id))
                    .expect("读")
            );
        }
    }
}
