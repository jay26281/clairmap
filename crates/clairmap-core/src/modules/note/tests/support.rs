//! 随手记测试的辅助：添加笔记的快捷调用、对象与审计事件的读取，以及对 ingest 的表的只读核对。
//!
//! 随手记的非测试代码不引用 `ing_` 的表（ARC-005）；这里的测试要核对“两段式接口”在文档、批次、出处与条目里留下了什么，
//! 而 ingest 的 `store` 对本模块不可见、它的公开查询接口又在别的任务里实现，所以只在这个文件里用带说明的 `xtask-allow(R1)`
//! 读取这些表。读取全部是只读查询。

use std::fs;
use std::path::{Path, PathBuf};

use clairmap_contracts::ingest::{DuplicatePolicy, codes};
use sha2::{Digest, Sha256};

use crate::infra::crypto::object::ObjectId;
use crate::infra::db::{Param, hex_lower};
use crate::infra::jobs::{self, JobKind};
use crate::modules::audit::{EventSummary, list_events};
use crate::modules::ingest::test_support::{ids_of, vault_of, write_tx};
use crate::modules::ingest::{
    ContentContext, FileOrigin, ProvenanceKind, Recorded, file_item_ids, prepare_bytes,
    record_content,
};
use crate::modules::note::{NoteAdded, NoteOptions, add_note};
use crate::modules::project::ProjectSession;

/// 以文件方式导入时用的批次（只是个 ID：本测试不经导入流水线，批次行不存在）。
pub(super) const FILE_BATCH: &str = "0190aaaa-0000-7000-8000-0000000000b1";

/// 默认选项（`append`，没有来源）添加一条笔记；失败时测试直接失败。
pub(super) fn add(session: &ProjectSession, text: &str) -> NoteAdded {
    add_note(session, text, &NoteOptions::default()).expect("添加笔记")
}

/// 指定重复策略与来源添加一条笔记；失败时测试直接失败。
pub(super) fn add_with(
    session: &ProjectSession,
    text: &str,
    on_duplicate: DuplicatePolicy,
    source: Option<&str>,
) -> NoteAdded {
    add_note(
        session,
        text,
        &NoteOptions {
            on_duplicate,
            source,
            ..NoteOptions::default()
        },
    )
    .expect("添加笔记")
}

/// 一段文本的对象 ID（独立于被测代码，由 SHA-256 与项目的 ID 密钥算出）。
pub(super) fn object_id_of(session: &ProjectSession, text: &str) -> ObjectId {
    let sha256: [u8; 32] = Sha256::digest(text.as_bytes()).into();
    ids_of(session).object_id(&sha256)
}

/// 一段文本的明文 SHA-256（十六进制）。
pub(super) fn sha256_hex_of(text: &str) -> String {
    hex_lower(&Sha256::digest(text.as_bytes()))
}

/// 一段文本的对象文件路径。
pub(super) fn object_file(session: &ProjectSession, text: &str) -> PathBuf {
    vault_of(session).object_path_for_tests(&object_id_of(session, text))
}

/// 把一段文本的对象解密读回来（`None` 表示读不出：缺失、损坏）。
pub(super) fn stored_bytes(session: &ProjectSession, text: &str) -> Option<Vec<u8>> {
    vault_of(session)
        .read_to_vec(
            &object_id_of(session, text),
            crate::modules::note::NOTE_MAX_BYTES,
        )
        .ok()
        .map(|bytes| bytes.to_vec())
}

/// 项目链上的全部 `note_add` 事件。
pub(super) fn note_events(session: &ProjectSession) -> Vec<EventSummary> {
    list_events(&session.db)
        .expect("读事件")
        .into_iter()
        .filter(|event| event.action == "note_add")
        .collect()
}

/// 解析任务（`job_task`）的个数。
pub(super) fn job_count(session: &ProjectSession) -> i64 {
    session
        .db
        .read(|view| jobs::count(view, JobKind::Parse))
        .expect("任务计数")
}

/// 目录树里的全部文件（递归）。
pub(super) fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return found;
    };
    for entry in entries {
        let path = entry.expect("目录项").path();
        if path.is_dir() {
            found.extend(files_under(&path));
        } else {
            found.push(path);
        }
    }
    found
}

/// 项目对象目录里的文件个数。
pub(super) fn object_file_count(session: &ProjectSession) -> usize {
    files_under(&session.dir.join("objects")).len()
}

/// 把内容当作一个导入的文件记进项目（不经导入流水线：只调用 ingest 的 `record_content`），返回记录结果。
/// 出处是 `method = folder`，原文件名为 `file_name`。
pub(super) fn import_as_file(
    session: &ProjectSession,
    text: &str,
    file_name: &str,
    source: Option<&str>,
) -> Recorded {
    let prepared = prepare_bytes(session, text.as_bytes()).expect("准备");
    let abs = format!(r"D:\资料\{file_name}");
    let item = file_item_ids(&ids_of(session), FILE_BATCH, abs.as_bytes()).expect("ID");
    write_tx(session, |tx| {
        record_content(
            tx,
            &prepared,
            &ContentContext {
                on_duplicate: DuplicatePolicy::Append,
                source,
                kind: ProvenanceKind::File {
                    batch_id: FILE_BATCH,
                    ordinal: 0,
                    origin: FileOrigin {
                        provenance_id: &item.provenance_id,
                        method: codes::method::FOLDER,
                        parent_document_id: None,
                        relation: None,
                        abs_path: &abs,
                        path_raw: None,
                        rel_path: Some(file_name),
                        file_name,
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

// ---------------------------------------------------------------------------------------------
// 对 ingest 的表的只读核对
// ---------------------------------------------------------------------------------------------

/// ingest 某张表的行数（`table` 是不带前缀的表名，如 `document`、`provenance`、`batch`、`item`、`object`）。
pub(super) fn ing_count(session: &ProjectSession, table: &str) -> i64 {
    // xtask-allow(R1): 测试要核对两段式接口在 ingest 的表里留下的行；随手记的非测试代码不引用 ing_ 的表
    let sql = format!("SELECT count(*) FROM ing_{table}");
    session
        .db
        .read(|view| view.query_i64(&sql, &[]))
        .expect("计数")
}

/// `ing_document` 的一行。
#[derive(Debug, PartialEq, Eq)]
pub(super) struct DocumentRow {
    pub(super) object_id: String,
    pub(super) sha256: String,
    pub(super) size: i64,
}

pub(super) fn document(session: &ProjectSession, document_id: &str) -> Option<DocumentRow> {
    session
        .db
        .read(|view| {
            view.query_opt(
                // xtask-allow(R1): 测试核对 ingest 的文档行（见本文件开头）
                "SELECT object_id, sha256, size FROM ing_document WHERE document_id = ?1",
                &[Param::from(document_id)],
                |row| {
                    Ok(DocumentRow {
                        object_id: row.get_text(0)?,
                        sha256: row.get_text(1)?,
                        size: row.get_i64(2)?,
                    })
                },
            )
        })
        .expect("读文档")
}

/// `ing_object` 里一个文档的密文大小。
pub(super) fn stored_size(session: &ProjectSession, document_id: &str) -> Option<i64> {
    session
        .db
        .read(|view| {
            view.query_opt(
                // xtask-allow(R1): 测试核对 ingest 的对象事实行（见本文件开头）
                "SELECT stored_size FROM ing_object WHERE document_id = ?1",
                &[Param::from(document_id)],
                |row| row.get_i64(0),
            )
        })
        .expect("读对象事实")
}

/// `ing_provenance` 的一行（只取随手记关心的列）。
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ProvenanceRow {
    pub(super) batch_id: String,
    pub(super) document_id: String,
    pub(super) method: String,
    pub(super) ordinal: i64,
    pub(super) rel_path: Option<String>,
    pub(super) abs_path: Option<String>,
    pub(super) file_name: Option<String>,
    pub(super) size: Option<i64>,
    pub(super) source: Option<String>,
}

pub(super) fn provenance(session: &ProjectSession, provenance_id: &str) -> ProvenanceRow {
    session
        .db
        .read(|view| {
            view.query_row(
                // xtask-allow(R1): 测试核对 ingest 的出处行（见本文件开头）
                "SELECT batch_id, document_id, method, ordinal, rel_path, abs_path, file_name, size, source \
                 FROM ing_provenance WHERE provenance_id = ?1",
                &[Param::from(provenance_id)],
                |row| {
                    Ok(ProvenanceRow {
                        batch_id: row.get_text(0)?,
                        document_id: row.get_text(1)?,
                        method: row.get_text(2)?,
                        ordinal: row.get_i64(3)?,
                        rel_path: row.get_opt_text(4)?,
                        abs_path: row.get_opt_text(5)?,
                        file_name: row.get_opt_text(6)?,
                        size: row.get_opt_i64(7)?,
                        source: row.get_opt_text(8)?,
                    })
                },
            )
        })
        .expect("读出处")
}

/// 一个批次的身份与本机运行结果。
#[derive(Debug, PartialEq, Eq)]
pub(super) struct BatchRow {
    pub(super) kind: String,
    pub(super) source: Option<String>,
    pub(super) on_duplicate: String,
    pub(super) state: String,
    pub(super) request: Option<String>,
    pub(super) files_seen: i64,
    pub(super) imported: i64,
    pub(super) duplicate: i64,
    pub(super) bytes_new: i64,
    pub(super) bytes_dup: i64,
    pub(super) repaired: i64,
}

pub(super) fn batch(session: &ProjectSession, batch_id: &str) -> BatchRow {
    session
        .db
        .read(|view| {
            view.query_row(
                // xtask-allow(R1): 测试核对 ingest 的批次与运行结果行（见本文件开头）
                "SELECT b.kind, b.source, b.on_duplicate, r.state, r.request, r.files_seen, r.imported, \
                 r.duplicate, r.bytes_new, r.bytes_dup, r.repaired \
                 FROM ing_batch b JOIN ing_batch_run r ON r.batch_id = b.batch_id WHERE b.batch_id = ?1",
                &[Param::from(batch_id)],
                |row| {
                    Ok(BatchRow {
                        kind: row.get_text(0)?,
                        source: row.get_opt_text(1)?,
                        on_duplicate: row.get_text(2)?,
                        state: row.get_text(3)?,
                        request: row.get_opt_text(4)?,
                        files_seen: row.get_i64(5)?,
                        imported: row.get_i64(6)?,
                        duplicate: row.get_i64(7)?,
                        bytes_new: row.get_i64(8)?,
                        bytes_dup: row.get_i64(9)?,
                        repaired: row.get_i64(10)?,
                    })
                },
            )
        })
        .expect("读批次")
}

/// 一个批次的条目：（状态，路径，文档 ID），按遍历序号。
pub(super) fn items(
    session: &ProjectSession,
    batch_id: &str,
) -> Vec<(String, String, Option<String>)> {
    session
        .db
        .read(|view| {
            view.query_all(
                // xtask-allow(R1): 测试核对 ingest 的条目行（见本文件开头）
                "SELECT status, path, document_id FROM ing_item WHERE batch_id = ?1 ORDER BY seq, item_key",
                &[Param::from(batch_id)],
                |row| Ok((row.get_text(0)?, row.get_text(1)?, row.get_opt_text(2)?)),
            )
        })
        .expect("读条目")
}
