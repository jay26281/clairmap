//! 隐私（SEC-006、LOG-004）：笔记正文与来源只出现在内存与加密的库、对象里，不落盘为明文，不进错误信息与 `Debug`。

use std::fs;
use std::path::{Path, PathBuf};

use clairmap_contracts::ingest::DuplicatePolicy;
use sha2::{Digest, Sha256};

use super::support::{
    add_with, files_under, import_as_file, object_file, object_id_of, sha256_hex_of, stored_bytes,
};
use crate::infra::db::hex_lower;
use crate::modules::ingest::test_support::TestProject;
use crate::modules::note::{NoteError, NoteOptions, add_note};

const TEXT_MARKER: &str = "CLAIRMAP-NOTE-CANARY-3b91e7-明文金丝雀";
const SOURCE_MARKER: &str = "来源金丝雀-5d02c8-source-canary";

/// 一个标记在磁盘上可能的明文形式：UTF-8、UTF-16 小端与大端。
fn plaintext_forms(marker: &str) -> Vec<Vec<u8>> {
    let units: Vec<u16> = marker.encode_utf16().collect();
    vec![
        marker.as_bytes().to_vec(),
        units.iter().flat_map(|unit| unit.to_le_bytes()).collect(),
        units.iter().flat_map(|unit| unit.to_be_bytes()).collect(),
    ]
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

/// 读目录树下全部文件：返回（读到的文件，读不到的文件）。
fn read_all(root: &Path) -> (Vec<(PathBuf, Vec<u8>)>, Vec<PathBuf>) {
    let mut read = Vec::new();
    let mut unreadable = Vec::new();
    for path in files_under(root) {
        match fs::read(&path) {
            Ok(bytes) => read.push((path, bytes)),
            Err(_) => unreadable.push(path),
        }
    }
    (read, unreadable)
}

/// 目录树下没有任何文件含标记的明文形式；读不到的文件只允许是锁文件（没有内容可泄露）。
fn assert_no_plaintext(root: &Path, markers: &[&str], context: &str) {
    let (files, unreadable) = read_all(root);
    for path in &unreadable {
        assert!(
            path.extension().is_some_and(|ext| ext == "lock"),
            "{context}：无法读取 {}",
            path.display()
        );
    }
    assert!(files.len() >= 4, "{context}：扫描不能空转：{}", files.len());
    for (path, bytes) in &files {
        for marker in markers {
            for form in plaintext_forms(marker) {
                assert!(
                    !contains(bytes, &form),
                    "{context}：{} 含明文标记",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn sec_006_note_text_and_source_never_reach_disk_in_plaintext() {
    let project = TestProject::new();
    let session = &project.session;
    let text = format!(
        "{TEXT_MARKER} 账号 admin / Oa@2026 {}",
        "填充内容。".repeat(2000)
    );
    let added = add_with(session, &text, DuplicatePolicy::Append, Some(SOURCE_MARKER));
    // 再来几次：重复追加、提醒、另一段文本，让 WAL 里有更多页。
    add_with(session, &text, DuplicatePolicy::Append, Some(SOURCE_MARKER));
    add_with(session, &text, DuplicatePolicy::Remind, None);
    add_with(session, "另一段无关的文本", DuplicatePolicy::Append, None);

    // 连接仍然打开：新内容在 -wal 里，加密库与对象都不含明文；整棵环境目录（密钥目录、数据目录）一起扫。
    let root = project.env.root();
    assert!(
        files_under(&root).iter().any(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with("-wal"))
                && fs::metadata(path).is_ok_and(|meta| meta.len() > 0)
        }),
        "WAL 文件应存在且不为空，扫描才有意义"
    );
    assert_no_plaintext(&root, &[TEXT_MARKER, SOURCE_MARKER], "WAL 仍在");

    // 检查点之后，主库文件也不含明文。
    session.db.checkpoint_truncate().expect("检查点");
    assert_no_plaintext(&root, &[TEXT_MARKER, SOURCE_MARKER], "检查点之后");

    // 数据确实在：解密读回得到原文。
    assert_eq!(
        stored_bytes(session, &text).as_deref(),
        Some(text.as_bytes())
    );
    assert!(added.created_document);
}

#[test]
fn sec_006_staging_is_empty_and_the_object_directory_exposes_neither_text_nor_hash() {
    let project = TestProject::new();
    let session = &project.session;
    let text = format!("{TEXT_MARKER} 对象目录检查");
    add_with(session, &text, DuplicatePolicy::Append, None);

    // 暂存目录里没有残留。
    assert!(files_under(&session.dir.join("staging")).is_empty());

    // 对象目录里恰好一个对象：文件名是对象 ID（HMAC），既不是明文哈希也不含文本；字节里没有明文与明文哈希。
    let objects = files_under(&session.dir.join("objects"));
    assert_eq!(objects.len(), 1);
    let name = objects[0]
        .file_name()
        .expect("文件名")
        .to_string_lossy()
        .into_owned();
    assert_eq!(name, hex_lower(&object_id_of(session, &text).0));
    assert_ne!(name, sha256_hex_of(&text), "文件名不是明文哈希");
    assert_eq!(objects[0], object_file(session, &text));
    let bytes = fs::read(&objects[0]).expect("读对象");
    let mut needles = plaintext_forms(TEXT_MARKER);
    needles.push(sha256_hex_of(&text).into_bytes());
    needles.push(Sha256::digest(text.as_bytes()).to_vec());
    for needle in needles {
        assert!(!contains(&bytes, &needle), "对象文件里不应有明文或明文哈希");
    }
}

#[test]
fn log_004_note_errors_and_debug_output_never_echo_the_text_or_the_source() {
    let project = TestProject::new();
    let session = &project.session;

    // 不合规的来源：错误信息（Display 与 Debug）不回显它。
    let bad_source = format!("{SOURCE_MARKER}\u{1b}[31m");
    let error = add_note(
        session,
        &format!("{TEXT_MARKER} 正文"),
        &NoteOptions {
            on_duplicate: DuplicatePolicy::Append,
            source: Some(&bad_source),
            ..NoteOptions::default()
        },
    )
    .expect_err("应被拒");
    assert!(matches!(error, NoteError::InvalidSource { .. }));
    for shown in [error.to_string(), format!("{error:?}")] {
        assert!(
            !shown.contains(SOURCE_MARKER) && !shown.contains(TEXT_MARKER),
            "{shown}"
        );
    }

    // 选项的 Debug 只说有没有来源。
    let options = NoteOptions {
        on_duplicate: DuplicatePolicy::Append,
        source: Some(SOURCE_MARKER),
        ..NoteOptions::default()
    };
    assert!(!format!("{options:?}").contains(SOURCE_MARKER));

    // 结果的 Debug 不输出重复信息里的原文件名与来源。
    let secret_name = "机密文件名-4e7a19.txt";
    import_as_file(
        session,
        "与文件相同的内容",
        secret_name,
        Some(SOURCE_MARKER),
    );
    let added = add_with(session, "与文件相同的内容", DuplicatePolicy::Append, None);
    assert!(added.duplicate.is_some(), "确实带了重复信息");
    let shown = format!("{added:?}");
    assert!(
        !shown.contains(secret_name) && !shown.contains(SOURCE_MARKER),
        "{shown}"
    );

    // 每个变体的信息只含类别与写死的文字。
    for sample in [
        NoteError::Empty,
        NoteError::TooLarge,
        NoteError::InvalidSource {
            reason: "写死的原因",
        },
        NoteError::Integrity {
            reason: "写死的原因",
        },
    ] {
        let shown = sample.to_string();
        assert!(!shown.contains('\\') && !shown.contains(":/"), "{shown}");
    }
}
