//! 表结构（ARC-005、ARC-009）：结构 lint、同步类别、无自增与元数据列、ID 在共享密钥的两端一致。
//! 从旧版本升级（原“从切片 1b 的模块集合升级”的用例）已并入升级测试框架（NFR-006，`infra/db/tests/upgrade.rs`）。

use super::support::{TestProject, ids_of};
use crate::infra::crypto::keystore::Secret32;
use crate::infra::db::{DbKind, META_COLUMNS, Query, SqlError, TableClass, lint_schema};
use crate::infra::ids::HmacIds;
use crate::modules::ingest::{
    PROJECT_MIGRATIONS, document_id_of, file_item_ids, note_item_ids, request_key,
};
use crate::modules::project_db_modules;

fn kind_of(project_id: &str) -> DbKind {
    DbKind::Project {
        project_id: project_id.to_string(),
    }
}

fn columns_of(view: &Query<'_>, table: &str) -> Vec<String> {
    view.query_all(&format!("PRAGMA table_info({table})"), &[], |row| {
        row.get_text(1)
    })
    .expect("读列")
}

#[test]
fn arc_005_project_database_schema_passes_the_structure_lint_with_every_module() {
    let project = TestProject::new();
    let modules = project_db_modules(&kind_of(&project.project_id));
    let problems = project
        .session
        .db
        .read(|view| lint_schema(view, &modules))
        .expect("检查结构");
    assert!(problems.is_empty(), "{problems:?}");
    // 聚合顺序固定：审计最前（迁移记账需要它），检索索引在权威资料和分析模块之后。
    let keys: Vec<&str> = modules.iter().map(|module| module.module).collect();
    assert_eq!(
        keys,
        [
            "aud", "job", "ing", "nte", "prs", "ext", "llm", "sch", "ers", "grf", "qa", "nav",
            "cls", "rsk"
        ]
    );
}

#[test]
fn arc_005_ingest_tables_have_the_sync_classes_of_the_design() {
    // 文档、批次、出处与子件抑制同步（S）；对象事实、运行结果、条目、生命周期围栏与回收待办在本机（L）。
    let classes: Vec<(&str, TableClass)> = PROJECT_MIGRATIONS
        .tables
        .iter()
        .map(|table| (table.name, table.class))
        .collect();
    assert_eq!(
        classes,
        [
            ("ing_document", TableClass::S),
            ("ing_object", TableClass::L),
            ("ing_batch", TableClass::S),
            ("ing_batch_run", TableClass::L),
            ("ing_provenance", TableClass::S),
            ("ing_item", TableClass::L),
            ("ing_doc_lifecycle", TableClass::L),
            ("ing_gc_pending", TableClass::L),
            ("ing_child_suppression", TableClass::S),
        ]
    );
}

#[test]
fn arc_009_ingest_tables_have_metadata_columns_no_autoincrement_and_no_integer_primary_key() {
    let project = TestProject::new();
    project
        .session
        .db
        .read(|view| {
            for table in PROJECT_MIGRATIONS.tables {
                let columns = columns_of(view, table.name);
                if table.class.needs_meta_columns() {
                    for meta in META_COLUMNS {
                        assert!(
                            columns.iter().any(|column| column == meta),
                            "{} 缺少元数据列 {meta}",
                            table.name
                        );
                    }
                } else {
                    // L 类是本机状态：不带元数据列。
                    for meta in META_COLUMNS {
                        assert!(
                            !columns.iter().any(|column| column == meta),
                            "L 类表 {} 不该有元数据列 {meta}",
                            table.name
                        );
                    }
                }
                // 单列整数主键：只有 pk 列恰为一个且声明为 INTEGER 才算。
                let pk =
                    view.query_all(&format!("PRAGMA table_info({})", table.name), &[], |row| {
                        Ok((row.get_text(2)?, row.get_i64(5)?))
                    })?;
                let keyed: Vec<&(String, i64)> = pk.iter().filter(|(_, pk)| *pk > 0).collect();
                if let [(declared, _)] = keyed.as_slice() {
                    assert!(
                        !declared.eq_ignore_ascii_case("INTEGER"),
                        "{} 用了单列整数主键",
                        table.name
                    );
                }
            }
            let auto = view.query_i64(
                "SELECT count(*) FROM sqlite_master WHERE sql LIKE '%AUTOINCREMENT%'",
                &[],
            )?;
            assert_eq!(auto, 0, "没有 AUTOINCREMENT");
            Ok::<(), SqlError>(())
        })
        .expect("读结构");
}

#[test]
fn arc_009_ids_agree_on_both_ends_sharing_the_project_id_key_and_differ_otherwise() {
    // 两端共享项目 ID 密钥：同一内容、同一批次与路径、同一请求得到同一组 ID（ONTOLOGY 第 3 节）。
    let key = || Secret32::new([0x11; 32]);
    let (left, right) = (HmacIds::new(key()), HmacIds::new(key()));
    let sha: [u8; 32] = [0x5a; 32];
    assert_eq!(
        document_id_of(&left.object_id(&sha)),
        document_id_of(&right.object_id(&sha))
    );
    let batch = "0190aaaa-0000-7000-8000-0000000000b1";
    assert_eq!(
        file_item_ids(&left, batch, b"D:\\data\\a.txt").expect("ID"),
        file_item_ids(&right, batch, b"D:\\data\\a.txt").expect("ID")
    );
    assert_eq!(
        note_item_ids(&left, batch, "0190aaaa-0000-7000-8000-0000000000e1").expect("ID"),
        note_item_ids(&right, batch, "0190aaaa-0000-7000-8000-0000000000e1").expect("ID")
    );
    assert_eq!(
        request_key(&left, b"{}").expect("键"),
        request_key(&right, b"{}").expect("键")
    );
    // 密钥不同：全部不同。
    let other = HmacIds::new(Secret32::new([0x22; 32]));
    assert_ne!(
        document_id_of(&left.object_id(&sha)),
        document_id_of(&other.object_id(&sha))
    );
    assert_ne!(
        file_item_ids(&left, batch, b"D:\\data\\a.txt").expect("ID"),
        file_item_ids(&other, batch, b"D:\\data\\a.txt").expect("ID")
    );
    // 同一批次下路径不同、同一路径下批次不同，出处 ID 都不同；笔记与文件的出处 ID 也不同。
    let a = file_item_ids(&left, batch, b"D:\\data\\a.txt").expect("ID");
    let b = file_item_ids(&left, batch, b"D:\\data\\b.txt").expect("ID");
    let c = file_item_ids(
        &left,
        "0190aaaa-0000-7000-8000-0000000000b2",
        b"D:\\data\\a.txt",
    )
    .expect("ID");
    assert!(a != b && a != c && b != c);
    // 路径里的 0x00 被拒绝，而不是静默拼接。
    assert!(file_item_ids(&left, batch, b"a\0b").is_err());
}

#[test]
fn ing_003_arc_009_derived_ids_match_the_independent_known_answers() {
    // 期望值由独立的 Python 实现（hmac + hashlib）算出，密钥为字节 0..31；
    // 标签 prov 的文件向量与 infra/ids.rs 的已知答案一致。
    let mut key = [0u8; 32];
    for (index, byte) in key.iter_mut().enumerate() {
        *byte = u8::try_from(index).expect("0..32");
    }
    let ids = HmacIds::new(Secret32::new(key));
    let batch = "0190aaaa-0000-7000-8000-0000000000b1";

    let file = file_item_ids(&ids, batch, br"C:\data\report 2026.xlsx").expect("ID");
    assert_eq!(file.item_key, "2d792ee73d10e5335601d71f74ca3c8b");
    assert_eq!(file.provenance_id, "prv_2d792ee73d10e5335601d71f74ca3c8b");

    let note = note_item_ids(&ids, batch, "0190aaaa-0000-7000-8000-0000000000e1").expect("ID");
    assert_eq!(note.item_key, "e6459a9cd12c013b823180a71a90f00f");
    assert_eq!(note.provenance_id, "prv_e6459a9cd12c013b823180a71a90f00f");

    let request = request_key(&ids, br#"{"roots":["D:/data"],"recursive":true}"#).expect("键");
    assert_eq!(request, "3eebf5ce9f1c9c4d06ca53c441dce671");

    // sha256("hello") 的对象 ID 见 infra/ids.rs；文档 ID 是它的前 32 位十六进制。
    let hello: [u8; 32] = {
        use sha2::{Digest, Sha256};
        Sha256::digest(b"hello").into()
    };
    assert_eq!(
        document_id_of(&ids.object_id(&hello)),
        "doc_0db811f3955aa6e9f819c62af14afaa6"
    );
}

#[test]
fn arc_009_the_session_id_calculator_uses_the_project_id_key() {
    let project = TestProject::new();
    let other = project.create_project("乙公司", "乙");
    let a = ids_of(&project.session);
    let b = ids_of(&project.session_of(&other));
    let sha: [u8; 32] = [7; 32];
    assert_eq!(
        document_id_of(&a.object_id(&sha)),
        document_id_of(&ids_of(&project.open_session()).object_id(&sha)),
        "同一项目的两个会话得到同一个 ID"
    );
    assert_ne!(
        document_id_of(&a.object_id(&sha)),
        document_id_of(&b.object_id(&sha)),
        "不同项目的 ID 密钥不同"
    );
}
