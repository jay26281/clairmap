//! 规范值黄金样例（ADR-0039 D95 第 5 点、ERS-010）。
//!
//! 规则：`CANON_VERSION` 等于黄金文件头部的 `canon_v` 时，逐行结果必须一致；
//! 升了 `CANON_VERSION` 而没有对应版本的黄金文件时，本测试失败。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use clairmap_contracts::ontology::{CANON_VERSION, EntityType, IdScheme, OntologyPhase};
use clairmap_rules::canon::{CanonError, CanonInput, Scope, canonical, company_key, is_frozen};
use serde_json::Value;

const GOLDEN_DIR: &str = "golden";

fn golden_path(version: u32) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(GOLDEN_DIR)
        .join(format!("canon-v{version}.jsonl"))
}

fn preview_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(GOLDEN_DIR)
        .join("canon-preview.jsonl")
}

/// 读取并校验黄金文件：返回首行与其余各行。
fn load_golden(path: &Path) -> Result<(Value, Vec<Value>), String> {
    let text = fs::read_to_string(path).map_err(|error| {
        format!(
            "缺少黄金文件 {}（{error}）；升了 CANON_VERSION 就要新增对应版本的黄金文件",
            path.display()
        )
    })?;
    let mut lines = text.lines().filter(|line| !line.trim().is_empty());
    let header: Value = serde_json::from_str(lines.next().ok_or("黄金文件为空")?)
        .map_err(|error| format!("黄金文件首行不是 JSON：{error}"))?;
    let rows = lines
        .map(|line| {
            serde_json::from_str(line).map_err(|error| format!("黄金文件某行不是 JSON：{error}"))
        })
        .collect::<Result<Vec<Value>, String>>()?;
    Ok((header, rows))
}

fn error_name(error: CanonError) -> &'static str {
    match error {
        CanonError::NotDeterministic => "not_deterministic",
        CanonError::Invalid => "invalid",
        CanonError::ContainsNul => "contains_nul",
        CanonError::TooLong => "too_long",
        CanonError::NeedsWorker => "needs_worker",
    }
}

/// 一行的实际结果。
fn evaluate(row: &Value) -> Result<String, CanonError> {
    let type_name = row["type"].as_str().expect("type 是字符串");
    let raw = row["raw"].as_str().expect("raw 是字符串");
    if type_name == "company_name" {
        return company_key(raw);
    }
    let entity: EntityType =
        serde_json::from_value(Value::String(type_name.to_string())).expect("type 是实体类型");
    let scope_value = &row["scope"];
    let scope = match scope_value.as_object() {
        None => Scope::NotScoped,
        Some(object) => {
            if let Some(value) = object.get("known").and_then(Value::as_str) {
                Scope::Known(value)
            } else if let Some(value) = object.get("unknown_in_document").and_then(Value::as_str) {
                Scope::UnknownInDocument(value)
            } else {
                panic!("scope 只有 known / unknown_in_document 两种写法");
            }
        }
    };
    let fingerprint = row["worker_fingerprint"].as_str();
    canonical(
        entity,
        &CanonInput {
            raw,
            scope,
            worker_fingerprint: fingerprint,
        },
    )
}

fn row_name(row: &Value) -> String {
    format!(
        "{} {:?}",
        row["type"].as_str().unwrap_or("?"),
        row["raw"].as_str().unwrap_or("?")
    )
}

/// 逐行比较一个黄金文件。
fn check_rows(rows: &[Value], path: &Path) {
    for row in rows {
        let actual = evaluate(row);
        match row["canonical"].as_str() {
            Some(expected) => match &actual {
                Ok(value) => assert_eq!(
                    value,
                    expected,
                    "{} 的规范值不符（{}）",
                    row["type"].as_str().unwrap_or("?"),
                    path.display()
                ),
                Err(error) => panic!(
                    "{} 期望规范值，实际是 {}（{}）",
                    row_name(row),
                    error_name(*error),
                    path.display()
                ),
            },
            None => {
                let expected = row["error"].as_str().expect("每行有 canonical 或 error");
                match actual {
                    Ok(_) => panic!(
                        "{} 期望错误 {expected}，实际得到规范值（{}）",
                        row_name(row),
                        path.display()
                    ),
                    Err(error) => assert_eq!(
                        error_name(error),
                        expected,
                        "{} 的错误种类不符（{}）",
                        row_name(row),
                        path.display()
                    ),
                }
            }
        }
    }
}

fn entity_of(row: &Value) -> Option<EntityType> {
    let type_name = row["type"].as_str()?;
    serde_json::from_value(Value::String(type_name.to_string())).ok()
}

#[test]
fn ers_010_canon_golden_v1() {
    let path = golden_path(CANON_VERSION);
    let (header, rows) = load_golden(&path).expect("读取 canon-v1 黄金文件");
    assert_eq!(
        header["canon_v"].as_u64(),
        Some(u64::from(CANON_VERSION)),
        "黄金文件的 canon_v 必须等于程序的 CANON_VERSION"
    );
    check_rows(&rows, &path);

    // M1 的每个确定性类型至少 8 行。
    let mut counts: BTreeMap<EntityType, usize> = BTreeMap::new();
    for row in &rows {
        if let Some(entity) = entity_of(row) {
            *counts.entry(entity).or_default() += 1;
        }
    }
    for entity in EntityType::ALL {
        if is_frozen(entity) {
            let count = counts.get(&entity).copied().unwrap_or(0);
            assert!(
                count >= 8,
                "M1 类型 {:?} 只有 {count} 行黄金样例（至少 8 行）",
                entity
            );
        }
    }

    // 作用域前缀至少 5 行、IDN 至少 5 行、IPv6 边界至少 5 行。
    let unknown_scope = rows
        .iter()
        .filter(|row| row["scope"].get("unknown_in_document").is_some())
        .count();
    assert!(
        unknown_scope >= 5,
        "作用域不明的样例只有 {unknown_scope} 行"
    );
    let idn = rows
        .iter()
        .filter(|row| {
            let type_name = row["type"].as_str().unwrap_or_default();
            let raw = row["raw"].as_str().unwrap_or_default();
            matches!(type_name, "domain" | "email" | "url")
                && (raw.contains("xn--") || !raw.is_ascii())
        })
        .count();
    assert!(idn >= 5, "IDN 样例只有 {idn} 行");
    let ipv6 = rows
        .iter()
        .filter(|row| {
            row["type"].as_str() == Some("ip")
                && row["raw"].as_str().is_some_and(|raw| raw.contains(':'))
        })
        .count();
    assert!(ipv6 >= 5, "IPv6 边界样例只有 {ipv6} 行");
}

#[test]
fn ers_010_canon_preview_golden() {
    let path = preview_path();
    let (header, rows) = load_golden(&path).expect("读取 canon-preview 黄金文件");
    assert_eq!(header["canon_v"].as_u64(), Some(u64::from(CANON_VERSION)));
    assert_eq!(
        header["frozen"].as_bool(),
        Some(false),
        "预览文件必须标未冻结"
    );
    check_rows(&rows, &path);
    for row in &rows {
        match entity_of(row) {
            Some(entity) => assert!(
                !is_frozen(entity),
                "预览文件里出现了已冻结的类型 {entity:?}"
            ),
            None => assert_eq!(row["type"].as_str(), Some("company_name")),
        }
    }
}

#[test]
fn ers_010_new_canon_v_requires_new_golden_file() {
    // 当前版本有黄金文件。
    assert!(golden_path(CANON_VERSION).exists());
    // 升了版本而没有新增文件时，读取必须失败并提示新增黄金文件（测试因此失败）。
    let next = CANON_VERSION + 1;
    let error = load_golden(&golden_path(next)).expect_err("下一版没有黄金文件");
    assert!(error.contains("缺少黄金文件"), "{error}");
    assert!(error.contains(&format!("canon-v{next}.jsonl")), "{error}");
}

#[test]
fn ers_010_frozen_types_are_m1_deterministic() {
    for entity in EntityType::ALL {
        let expected =
            entity.phase() == OntologyPhase::M1 && entity.id_scheme() == IdScheme::Deterministic;
        assert_eq!(is_frozen(entity), expected, "{entity:?}");
    }
}
