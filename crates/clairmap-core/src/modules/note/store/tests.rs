//! 随手记的存储函数与表结构（ARC-005、ARC-009、NTE-001、NTE-002）。
//! 业务测试（添加、重复提醒、审计）随随手记的逻辑在 `note/tests` 里。

use clairmap_contracts::audit::{AuditAction, Via};

use super::{count_notes, insert_note, insert_version, note_exists, note_of_document, versions_of};
use crate::infra::db::{Db, META_COLUMNS, OpSpec, SqlError, TableClass, lint_schema};
use crate::modules::note::PROJECT_MIGRATIONS;
use crate::modules::project::open_project_db;
use crate::modules::project_db_modules;
use crate::runtime::test_support::Env;

const NOTE_A: &str = "0190aaaa-0000-7000-8000-0000000000e1";
const NOTE_B: &str = "0190aaaa-0000-7000-8000-0000000000e2";
const VERSION_1: &str = "0190aaaa-0000-7000-8000-0000000000f1";
const VERSION_2: &str = "0190aaaa-0000-7000-8000-0000000000f2";
const DOC_X: &str = "doc_00000000000000000000000000000001";
const DOC_Y: &str = "doc_00000000000000000000000000000002";

/// 默认项目的库，连同运行时与临时目录（字段顺序就是释放顺序：库先于运行时，临时目录最后）。
struct Held {
    db: Db,
    _runtime: crate::runtime::Runtime,
    _env: Env,
}

fn project_db() -> Held {
    let env = Env::new();
    let runtime = env.init();
    let db = open_project_db(&runtime.project_env(), &runtime.default_project_id).expect("项目库");
    Held {
        db,
        _runtime: runtime,
        _env: env,
    }
}

fn write<R>(db: &Db, body: impl FnOnce(&mut crate::infra::db::Tx<'_>) -> Result<R, SqlError>) -> R {
    db.write(OpSpec::new(AuditAction::NoteAdd, Via::Cli), body)
        .expect("写事务")
}

#[test]
fn arc_005_note_tables_are_syncable_facts_that_pass_the_structure_lint() {
    let held = project_db();
    let db = &held.db;
    let classes: Vec<(&str, TableClass)> = PROJECT_MIGRATIONS
        .tables
        .iter()
        .map(|table| (table.name, table.class))
        .collect();
    assert_eq!(
        classes,
        [
            ("nte_note", TableClass::S),
            ("nte_note_version", TableClass::S)
        ]
    );
    let kind = db.kind().clone();
    let modules = project_db_modules(&kind);
    let problems = db
        .read(|view| lint_schema(view, &modules))
        .expect("检查结构");
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn arc_009_note_tables_have_metadata_columns_a_composite_key_and_no_autoincrement() {
    let held = project_db();
    let db = &held.db;
    db.read(|view| {
        for table in ["nte_note", "nte_note_version"] {
            let columns = view.query_all(&format!("PRAGMA table_info({table})"), &[], |row| {
                Ok((row.get_text(1)?, row.get_i64(5)?))
            })?;
            for meta in META_COLUMNS {
                assert!(
                    columns.iter().any(|(name, _)| name == meta),
                    "{table} 缺少 {meta}"
                );
            }
            let keys: Vec<&str> = columns
                .iter()
                .filter(|(_, pk)| *pk > 0)
                .map(|(name, _)| name.as_str())
                .collect();
            match table {
                "nte_note" => assert_eq!(keys, ["note_id"]),
                // 版本的主键是 (note_id, version_id)，不存可变的“当前版本号”。
                _ => assert_eq!(keys.len(), 2, "{keys:?}"),
            }
        }
        assert_eq!(
            view.query_i64(
                "SELECT count(*) FROM sqlite_master WHERE sql LIKE '%AUTOINCREMENT%'",
                &[]
            )?,
            0
        );
        Ok::<(), SqlError>(())
    })
    .expect("读结构");
}

#[test]
fn nte_001_notes_and_their_versions_round_trip_and_duplicates_are_ignored() {
    let held = project_db();
    let db = &held.db;
    write(db, |tx| {
        assert!(insert_note(tx, NOTE_A)?);
        assert!(!insert_note(tx, NOTE_A)?, "同一个笔记 ID 不重复登记");
        assert!(insert_version(tx, NOTE_A, VERSION_1, DOC_X, "prv_a")?);
        assert!(!insert_version(tx, NOTE_A, VERSION_1, DOC_Y, "prv_other")?);
        Ok(())
    });
    db.read(|view| {
        assert!(note_exists(view, NOTE_A)?);
        assert!(!note_exists(view, NOTE_B)?);
        assert_eq!(count_notes(view)?, 1);
        // 第二次的版本没有覆盖第一次。
        assert_eq!(
            versions_of(view, NOTE_A)?,
            [(
                VERSION_1.to_string(),
                DOC_X.to_string(),
                "prv_a".to_string()
            )]
        );
        Ok::<(), SqlError>(())
    })
    .expect("读");

    // 编辑只追加版本：旧版本原样保留，顺序按登记先后。
    write(db, |tx| {
        assert!(insert_version(tx, NOTE_A, VERSION_2, DOC_Y, "prv_b")?);
        Ok(())
    });
    db.read(|view| {
        let versions = versions_of(view, NOTE_A)?;
        let ids: Vec<&str> = versions.iter().map(|(id, _, _)| id.as_str()).collect();
        assert_eq!(ids, [VERSION_1, VERSION_2]);
        Ok::<(), SqlError>(())
    })
    .expect("读");
}

#[test]
fn nte_002_the_note_of_a_document_is_the_earliest_note_holding_it() {
    let held = project_db();
    let db = &held.db;
    // 不同的事务有不同的 HLC：NOTE_A 先，NOTE_B 后，两条笔记的版本指向同一份内容。
    write(db, |tx| {
        insert_note(tx, NOTE_A)?;
        insert_version(tx, NOTE_A, VERSION_1, DOC_X, "prv_a")?;
        Ok(())
    });
    write(db, |tx| {
        insert_note(tx, NOTE_B)?;
        insert_version(tx, NOTE_B, VERSION_2, DOC_X, "prv_b")?;
        Ok(())
    });
    db.read(|view| {
        assert_eq!(note_of_document(view, DOC_X)?.as_deref(), Some(NOTE_A));
        // 内容只作为文件导入过（没有任何笔记版本指向它）：没有笔记。
        assert_eq!(note_of_document(view, DOC_Y)?, None);
        assert_eq!(count_notes(view)?, 2);
        Ok::<(), SqlError>(())
    })
    .expect("读");
}
