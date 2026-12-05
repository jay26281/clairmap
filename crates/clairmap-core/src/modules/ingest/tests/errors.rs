//! 错误类型不含路径（LOG-004、SEC-006）：`IngestError`、`NoteError`、`VaultError` 等错误类型的定义里不出现
//! `PathBuf`、`OsString`、`OsStr`、`Path`——资料里的路径、文件名与内容不能进错误信息。
//!
//! 做法：读源码，找出 `ingest`、`note`、`infra/vault` 目录里全部名称以 `Error` 结尾的 `enum` 与 `struct`，检查它们的定义；
//! `ingest/error.rs` 与 `note` 目录里的非测试源码（没有任何理由出现路径类型）则整个文件检查。读源码的测试代码不受
//! xtask R11（`modules/ingest` 与 `modules/note` 的非测试代码不得访问文件系统）约束。

use std::fs;
use std::path::{Path, PathBuf};

/// 错误类型里不得出现的类型名。
const FORBIDDEN: [&str; 4] = ["PathBuf", "OsString", "OsStr", "Path"];

fn src(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join(relative)
}

/// 目录下全部非测试的 `.rs` 文件（文本）：跳过 `tests` 目录、`tests.rs` 与 `*_tests.rs`。
fn rust_sources(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).expect("读目录") {
        let path = entry.expect("项").path();
        let name = path
            .file_name()
            .expect("名称")
            .to_string_lossy()
            .into_owned();
        if path.is_dir() {
            if name != "tests" {
                found.extend(rust_sources(&path));
            }
        } else if name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs") {
            found.push((path.clone(), fs::read_to_string(&path).expect("读源码")));
        }
    }
    found
}

/// 去掉 `//` 注释（含文档注释）：注释里可以谈论路径。
fn strip_comments(source: &str) -> String {
    source
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 文本里是否有作为完整单词出现的 `word`。
fn has_word(text: &str, word: &str) -> bool {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|token| token == word)
}

/// 找出源码里名称以 `Error` 结尾的 `enum` 与 `struct` 的定义：（名称，定义文本）。
fn error_definitions(source: &str) -> Vec<(String, String)> {
    let text = strip_comments(source);
    let mut found = Vec::new();
    let mut from = 0;
    while from < text.len() {
        let rest = &text[from..];
        let Some(at) = ["enum ", "struct "]
            .iter()
            .filter_map(|keyword| rest.find(keyword).map(|index| (index, keyword.len())))
            .min()
        else {
            break;
        };
        let start = from + at.0 + at.1;
        let name: String = text[start..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        from = start + name.len().max(1);
        if !name.ends_with("Error") {
            continue;
        }
        // 定义到第一个配平的 `}` 为止；元组结构体与单元结构体到 `;`。
        let body = &text[from..];
        let end = match (body.find('{'), body.find(';')) {
            (Some(open), semi) if semi.is_none_or(|semi| open < semi) => {
                let mut depth = 0usize;
                let mut close = body.len();
                for (index, c) in body.char_indices() {
                    match c {
                        '{' => depth += 1,
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                close = index + 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                close
            }
            (_, Some(semi)) => semi + 1,
            _ => body.len(),
        };
        found.push((name, body[..end].to_string()));
        from += end;
    }
    found
}

#[test]
fn log_004_the_scanner_finds_forbidden_types_in_error_definitions() {
    // 扫描器自己要有牙：造一个带路径的错误类型，必须被发现；注释里的路径与别的类型不受影响。
    let bad = "// 注释里的 PathBuf 不算\npub(crate) enum BadError { Io { path: PathBuf }, Other }\n\
               pub(crate) struct Holder { path: PathBuf }";
    let defs = error_definitions(bad);
    assert_eq!(defs.len(), 1, "{defs:?}");
    assert_eq!(defs[0].0, "BadError");
    assert!(FORBIDDEN.iter().any(|word| has_word(&defs[0].1, word)));
    let good = "pub(crate) enum FineError { A(String), B { kind: ErrorKind } }";
    let defs = error_definitions(good);
    assert_eq!(defs.len(), 1);
    assert!(!FORBIDDEN.iter().any(|word| has_word(&defs[0].1, word)));
    // `Path` 只按完整单词匹配：`PathBuf` 不会被 `Path` 误伤，`Pathology` 也不算。
    assert!(has_word("a: Path,", "Path") && !has_word("Pathology", "Path"));
}

#[test]
fn log_004_error_types_hold_no_paths() {
    let mut checked: Vec<String> = Vec::new();
    for dir in ["modules/ingest", "modules/note", "infra/vault"] {
        for (path, source) in rust_sources(&src(dir)) {
            for (name, definition) in error_definitions(&source) {
                for word in FORBIDDEN {
                    assert!(
                        !has_word(&definition, word),
                        "{} 的错误类型 {name} 含 {word}：错误类型不得持有路径（LOG-004）",
                        path.display()
                    );
                }
                checked.push(name);
            }
        }
    }
    // 不能空转：至少检查到了导入与对象存储的错误类型。
    for expected in ["IngestError", "VaultError"] {
        assert!(
            checked.iter().any(|name| name == expected),
            "没有扫描到 {expected}：{checked:?}"
        );
    }

    // 导入的错误源码整个文件、随手记的非测试源码整个文件都不出现路径类型（注释除外）。
    let mut whole_files = vec![(src("modules/ingest/error.rs"), None)];
    whole_files.extend(
        rust_sources(&src("modules/note"))
            .into_iter()
            .map(|(path, source)| (path, Some(source))),
    );
    for (path, source) in whole_files {
        let text =
            strip_comments(&source.unwrap_or_else(|| fs::read_to_string(&path).expect("读源码")));
        for word in FORBIDDEN {
            assert!(
                !has_word(&text, word),
                "{} 里出现了 {word}：这个文件的代码不应接触路径",
                path.display()
            );
        }
    }
}

#[test]
fn log_004_ingest_error_messages_never_carry_a_name_or_a_path() {
    // 每个变体的 Display 都只含写死的文字或调用方传入的 &'static str；带 ID 的变体只含 ID。
    use crate::infra::vault::VaultError;
    use crate::modules::ingest::IngestError;
    let samples = [
        IngestError::Usage {
            reason: "参数写死的原因",
        },
        IngestError::NotFound { what: "批次" },
        IngestError::Conflict {
            reason: "同一批次正在另一个进程里运行",
        },
        IngestError::Denied {
            error_class: "own_data",
        },
        IngestError::Integrity {
            reason: "写死的说明",
        },
        IngestError::Ambiguous {
            ids: vec!["0190aaaa-0000-7000-8000-0000000000b1".to_string()],
            total: 1,
        },
        IngestError::Vault(VaultError::StorageFull),
        IngestError::Vault(VaultError::ProjectGone),
    ];
    for sample in samples {
        let text = sample.to_string();
        assert!(!text.contains('\\') && !text.contains(":/"), "{text}");
        assert!(!sample.class().is_empty());
        assert!(
            sample
                .class()
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'_'),
            "{}",
            sample.class()
        );
    }
}
