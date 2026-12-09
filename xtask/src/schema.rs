//! JSON Schema 生成与一致性检查（ARC-006）。

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde_json::Value;

const DRAFT_2020_12: &str = "https://json-schema.org/draft/2020-12/schema";

/// 生成 schemas/；`check` 为真时只比较、不写入。
pub fn run(root: &Path, check: bool) -> Result<()> {
    let dir = root.join("schemas");
    let expected = render()?;
    if check {
        verify(&dir, &expected)
    } else {
        write(&dir, &expected)
    }
}

/// 按登记表生成全部 Schema：文件名 → 内容。
fn render() -> Result<BTreeMap<String, String>> {
    let mut files = BTreeMap::new();
    for contract in clairmap_contracts::registry() {
        let mut schema = contract.schema();
        let object = schema
            .as_object_mut()
            .with_context(|| format!("{} 的 Schema 不是 JSON 对象", contract.name))?;
        let draft = object
            .get("$schema")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if draft != DRAFT_2020_12 {
            bail!("{} 的 $schema 为 {draft:?}，应为 2020-12", contract.name);
        }
        object.insert(
            "$id".to_string(),
            Value::String(format!(
                "urn:clairmap:schema:{}:v{}",
                contract.name, contract.version
            )),
        );
        // 校验逐字节比较，固定所有对象的键顺序，不受 serde_json 特性统一影响。
        schema.sort_all_objects();
        let mut text = serde_json::to_string_pretty(&schema)?;
        text.push('\n');
        let file = format!("{}.v{}.schema.json", contract.name, contract.version);
        if files.insert(file.clone(), text).is_some() {
            bail!("契约重复登记：{file}");
        }
    }
    Ok(files)
}

fn verify(dir: &Path, expected: &BTreeMap<String, String>) -> Result<()> {
    let mut problems = Vec::new();
    for (file, text) in expected {
        match fs::read_to_string(dir.join(file)) {
            Ok(current) if current.replace("\r\n", "\n") == *text => {}
            Ok(_) => problems.push(format!("{file} 与代码不一致")),
            Err(_) => problems.push(format!("缺少 {file}")),
        }
    }
    for file in existing_schema_files(dir)? {
        if !expected.contains_key(&file) {
            problems.push(format!("{file} 已不在登记表中"));
        }
    }
    if problems.is_empty() {
        println!("Schema 与代码一致（{} 个）", expected.len());
        return Ok(());
    }
    for problem in &problems {
        eprintln!("  - {problem}");
    }
    bail!("Schema 与代码不一致：运行 cargo xtask schema，并提交 schemas/ 的变化")
}

fn write(dir: &Path, expected: &BTreeMap<String, String>) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("创建 {} 失败", dir.display()))?;
    for (file, text) in expected {
        fs::write(dir.join(file), text).with_context(|| format!("写入 {file} 失败"))?;
    }
    for file in existing_schema_files(dir)? {
        if !expected.contains_key(&file) {
            fs::remove_file(dir.join(&file)).with_context(|| format!("删除 {file} 失败"))?;
            println!("已删除不再登记的 {file}");
        }
    }
    println!("已生成 {} 个 Schema：{}", expected.len(), dir.display());
    Ok(())
}

fn existing_schema_files(dir: &Path) -> Result<Vec<String>> {
    let mut files = Vec::new();
    if !dir.is_dir() {
        return Ok(files);
    }
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if name.ends_with(".schema.json") {
            files.push(name);
        }
    }
    files.sort();
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_006_schema_bytes_match_with_unified_features() {
        // 工作区测试可能合并 serde_json 的保序特性，也必须与单独运行 xtask 的产物相同。
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        run(root, true).expect("生成的 Schema 与仓库文件一致");
    }
}
