//! 项目之间的隔离（PRJ-003）：项目 A 读不到项目 B 的文档、对象与出处，即使两个项目里是同一份内容。

use std::fs;

use clairmap_contracts::ingest::DuplicatePolicy;

use super::support::{TestProject, ids_of, vault_of, write_tx};
use crate::modules::ingest::store;
use crate::modules::ingest::{ContentContext, ProvenanceKind, prepare_bytes, record_content};
use crate::modules::project::ProjectSession;

/// 以随手记的方式把一段文本记进项目（最短的一条记录路径：文档、对象事实、出处、任务）。
fn record_text(session: &ProjectSession, note_id: &str, text: &str) -> String {
    let prepared = prepare_bytes(session, text.as_bytes()).expect("准备");
    let ids = ids_of(session);
    write_tx(session, |tx| {
        record_content(
            tx,
            &prepared,
            &ContentContext {
                on_duplicate: DuplicatePolicy::Append,
                source: None,
                kind: ProvenanceKind::Note { note_id, ids: &ids },
            },
        )
    });
    prepared.document_id
}

#[test]
fn prj_003_a_project_cannot_see_the_documents_objects_or_provenance_of_another() {
    let project = TestProject::new();
    let a = &project.session;
    let other_id = project.create_project("乙公司", "乙");
    let b = project.session_of(&other_id);

    let marker = "只属于项目乙的内容-prj003";
    let doc_in_b = record_text(&b, "0190aaaa-0000-7000-8000-0000000000e1", marker);

    // B 里有，A 里什么都没有。
    assert!(
        b.db.read(|view| store::find_document(view, &doc_in_b))
            .expect("读")
            .is_some()
    );
    assert!(
        a.db.read(|view| store::find_document(view, &doc_in_b))
            .expect("读")
            .is_none(),
        "A 读不到 B 的文档"
    );
    assert_eq!(
        a.db.read(|view| store::count_documents(view, None))
            .expect("计数"),
        0
    );
    assert!(
        a.db.read(|view| store::first_provenance(view, &doc_in_b, None))
            .expect("读")
            .is_none()
    );
    assert_eq!(
        a.db.read(|view| store::count_batches(view, None))
            .expect("计数"),
        0
    );

    // A 的对象存储里也没有 B 的对象；A 的目录里没有 B 的项目 ID，也没有那段明文。
    let prepared_in_b = prepare_bytes(&b, marker.as_bytes()).expect("准备");
    assert!(
        !vault_of(a)
            .object_path_for_tests(&prepared_in_b.object_id)
            .exists()
    );
    for entry in walk_files(&a.dir) {
        let bytes = fs::read(&entry).expect("读");
        for needle in [other_id.as_bytes(), marker.as_bytes()] {
            assert!(
                !bytes.windows(needle.len()).any(|window| window == needle),
                "A 的目录里不应有 B 的数据：{}",
                entry.display()
            );
        }
    }

    // 同一份内容放进 A：得到另一个文档 ID（项目 ID 密钥不同），也是 A 自己的对象与行。
    let doc_in_a = record_text(a, "0190aaaa-0000-7000-8000-0000000000e2", marker);
    assert_ne!(
        doc_in_a, doc_in_b,
        "不同项目的 ID 密钥不同，同一内容的文档 ID 也不同"
    );
    assert!(
        a.db.read(|view| store::find_document(view, &doc_in_a))
            .expect("读")
            .is_some()
    );
    assert!(
        b.db.read(|view| store::find_document(view, &doc_in_a))
            .expect("读")
            .is_none(),
        "B 读不到 A 的文档"
    );
}

fn walk_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).expect("读目录") {
        let path = entry.expect("项").path();
        if path.is_dir() {
            files.extend(walk_files(&path));
        } else {
            files.push(path);
        }
    }
    files
}
