//! 工作区 lints 规则（ADR-0026，R9）：每个 crate 都必须继承工作区的 `[lints]`，工作区必须把 `unsafe_code` 设为 deny。
//!
//! 工作区的 `unsafe_code = "deny"` 只对写了 `[lints] workspace = true` 的 crate 生效；
//! 少写一个 crate 的这一段，它就能不经 `cargo xtask arch` 的白名单直接放开 unsafe。
//!
//! 清单用 `toml` 解析（不是逐行匹配），所以 `unsafe_code = { level = "deny", priority = 0 }`、
//! `[workspace.lints]` 下的 `rust.unsafe_code = "deny"`、`lints = { workspace = true }` 这些等价写法都认。
//! 成员取自根清单的 `workspace.members`（支持 `dir/*` 通配）。

use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use toml::{Table, Value};

fn parse(manifest: &str) -> Result<Table, String> {
    manifest.parse::<Table>().map_err(|error| error.to_string())
}

/// 沿着键路径取值。
fn lookup<'a>(table: &'a Table, path: &[&str]) -> Option<&'a Value> {
    let (first, rest) = path.split_first()?;
    let mut value = table.get(*first)?;
    for key in rest {
        value = value.get(*key)?;
    }
    Some(value)
}

/// crate 的清单是否继承了工作区的 lints：`[lints]` 表里 `workspace = true`，
/// 或文件开头的 `lints.workspace = true`、`lints = { workspace = true }`。清单不是合法 TOML 时返回错误说明。
pub(crate) fn inherits_workspace_lints(manifest: &str) -> Result<bool, String> {
    let table = parse(manifest)?;
    Ok(lookup(&table, &["lints", "workspace"]).and_then(Value::as_bool) == Some(true))
}

/// 工作区清单是否把 `unsafe_code` 设为 deny 或 forbid：字符串写法与 `{ level = "deny", priority = 0 }` 都认。
pub(crate) fn workspace_denies_unsafe(manifest: &str) -> Result<bool, String> {
    let table = parse(manifest)?;
    let level = match lookup(&table, &["workspace", "lints", "rust", "unsafe_code"]) {
        Some(Value::String(level)) => Some(level.as_str()),
        Some(Value::Table(spec)) => spec.get("level").and_then(Value::as_str),
        _ => None,
    };
    Ok(matches!(level, Some("deny" | "forbid")))
}

/// 根清单 `workspace.members` 展开成的成员目录（相对根，`/` 分隔）：`dir/*` 取 `dir` 下含 `Cargo.toml` 的子目录，
/// 其余按字面路径。目录不存在或没有清单的不算。
fn member_manifests(root: &Path, members: &[String]) -> Result<Vec<(String, std::path::PathBuf)>> {
    let mut out = Vec::new();
    for member in members {
        let member = member.trim_end_matches('/');
        if let Some(parent) = member.strip_suffix("/*") {
            let dir = root.join(parent);
            if !dir.is_dir() {
                continue;
            }
            let mut entries = fs::read_dir(&dir)?.collect::<std::io::Result<Vec<_>>>()?;
            entries.sort_by_key(std::fs::DirEntry::path);
            for entry in entries {
                let manifest = entry.path().join("Cargo.toml");
                if manifest.is_file() {
                    out.push((
                        format!(
                            "{parent}/{}/Cargo.toml",
                            entry.file_name().to_string_lossy()
                        ),
                        manifest,
                    ));
                }
            }
        } else {
            let manifest = root.join(member).join("Cargo.toml");
            if manifest.is_file() {
                out.push((format!("{member}/Cargo.toml"), manifest));
            }
        }
    }
    Ok(out)
}

/// 检查工作区根清单与每个成员 crate 的清单。
pub(crate) fn check_workspace(root: &Path, errors: &mut Vec<String>) -> Result<()> {
    let root_manifest = root.join("Cargo.toml");
    let mut members: Vec<String> = Vec::new();
    if root_manifest.is_file() {
        let text = fs::read_to_string(&root_manifest).context("读取 Cargo.toml 失败")?;
        match workspace_denies_unsafe(&text) {
            Ok(true) => {}
            Ok(false) => errors.push(
                "Cargo.toml 的 [workspace.lints.rust] 必须把 unsafe_code 设为 \"deny\"（ADR-0026）"
                    .to_string(),
            ),
            Err(error) => errors.push(format!(
                "Cargo.toml 不是合法的 TOML，无法检查 unsafe_code 的设置（ADR-0026）：{error}"
            )),
        }
        if let Ok(table) = parse(&text) {
            members = lookup(&table, &["workspace", "members"])
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
        }
    }
    // 约定的位置总是检查（根清单缺失、没写 members、或把某个 crate 漏出 members 都不会让检查静默失效）
    for default in ["crates/*", "xtask"] {
        if !members.iter().any(|member| member == default) {
            members.push(default.to_string());
        }
    }
    let mut seen = std::collections::HashSet::new();
    for (relative, path) in member_manifests(root, &members)? {
        if !seen.insert(relative.clone()) {
            continue;
        }
        let text = fs::read_to_string(&path).with_context(|| format!("读取 {relative} 失败"))?;
        match inherits_workspace_lints(&text) {
            Ok(true) => {}
            Ok(false) => errors.push(format!(
                "{relative} 缺少 `[lints]` 下的 `workspace = true`：该 crate 不受工作区 unsafe_code = deny 约束（ADR-0026）"
            )),
            Err(error) => errors.push(format!(
                "{relative} 不是合法的 TOML，无法检查是否继承工作区 lints（ADR-0026）：{error}"
            )),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::{check_workspace, inherits_workspace_lints, workspace_denies_unsafe};

    const WITH_LINTS: &str = "[package]\nname = \"x\"\n\n[dependencies]\nanyhow.workspace = true\n\n[lints]\nworkspace = true\n";

    #[test]
    fn lints_manifest_with_workspace_lints_is_accepted() {
        assert_eq!(inherits_workspace_lints(WITH_LINTS), Ok(true));
        assert_eq!(
            inherits_workspace_lints(
                "[package]\nname = \"x\"\n[ lints ]\n workspace  =  true  # 继承\n"
            ),
            Ok(true)
        );
        assert_eq!(
            inherits_workspace_lints("lints.workspace = true\n[package]\nname = \"x\"\n"),
            Ok(true)
        );
        assert_eq!(
            inherits_workspace_lints("lints = { workspace = true }\n[package]\nname = \"x\"\n"),
            Ok(true)
        );
    }

    #[test]
    fn lints_manifest_without_workspace_lints_is_rejected() {
        let rejected = [
            // 完全没有 [lints]
            "[package]\nname = \"x\"\n[dependencies]\n",
            // 写了 [lints] 但没继承
            "[package]\nname = \"x\"\n[lints]\nworkspace = false\n",
            // 自己放开 unsafe，没有继承
            "[package]\nname = \"x\"\n[lints.rust]\nunsafe_code = \"allow\"\n",
            // 别的表里的 workspace = true（依赖继承）不算
            "[package]\nname = \"x\"\nversion.workspace = true\n[dependencies]\nworkspace = true\n",
            // 被注释掉的不算
            "[package]\nname = \"x\"\n# [lints]\n# workspace = true\n",
            // 字符串 "true" 不是布尔值
            "[lints]\nworkspace = \"true\"\n",
        ];
        for manifest in rejected {
            assert_eq!(inherits_workspace_lints(manifest), Ok(false), "{manifest}");
        }
    }

    #[test]
    fn lints_manifest_that_is_not_toml_is_an_error_not_a_pass() {
        assert!(inherits_workspace_lints("[lints\nworkspace = true").is_err());
        assert!(workspace_denies_unsafe("[workspace.lints.rust\nunsafe_code = ").is_err());
    }

    #[test]
    fn lints_workspace_must_deny_unsafe_code_in_every_toml_spelling() {
        let denied = [
            "[workspace.lints.rust]\nunsafe_code = \"deny\"\n",
            "[workspace.lints.rust]\nunsafe_code = 'forbid'\n",
            "[workspace.lints.rust]\nunsafe_code = { level = \"deny\", priority = 0 }\n",
            "[workspace.lints.rust.unsafe_code]\nlevel = \"forbid\"\npriority = -1\n",
            "[workspace.lints]\nrust.unsafe_code = \"deny\"\n",
            "workspace.lints.rust.unsafe_code = \"deny\"\n",
            "[workspace]\nmembers = []\n[workspace.lints.rust]\nunsafe_code=\"deny\" # 注释\n",
        ];
        for manifest in denied {
            assert_eq!(workspace_denies_unsafe(manifest), Ok(true), "{manifest}");
        }
        let not_denied = [
            "[workspace.lints.rust]\nunsafe_code = \"allow\"\n",
            "[workspace.lints.rust]\nunsafe_code = { level = \"warn\", priority = 0 }\n",
            "[workspace.lints.rust]\nunsafe_code = { priority = 0 }\n",
            "[workspace]\nmembers = []\n",
            "[workspace.lints.clippy]\nunsafe_code = \"deny\"\n",
            "[lints.rust]\nunsafe_code = \"deny\"\n",
        ];
        for manifest in not_denied {
            assert_eq!(workspace_denies_unsafe(manifest), Ok(false), "{manifest}");
        }
    }

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    fn temp_root() -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "clairmap-xtask-lints-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    fn write(root: &std::path::Path, relative: &str, text: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("有父目录")).expect("建目录");
        std::fs::write(path, text).expect("写文件");
    }

    const DENY_ROOT: &str = "[workspace]\nmembers = [\"crates/*\", \"xtask\"]\n[workspace.lints.rust]\nunsafe_code = \"deny\"\n";

    #[test]
    fn lints_workspace_scan_checks_every_member_manifest() {
        let root = temp_root();
        write(&root, "Cargo.toml", DENY_ROOT);
        write(&root, "crates/good/Cargo.toml", WITH_LINTS);
        write(
            &root,
            "crates/bad/Cargo.toml",
            "[package]\nname = \"bad\"\n",
        );
        write(&root, "crates/not-a-crate/readme.txt", "没有清单的目录不算");
        write(&root, "xtask/Cargo.toml", "[package]\nname = \"xtask\"\n");

        let mut errors = Vec::new();
        check_workspace(&root, &mut errors).expect("扫描");
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(errors.len(), 2, "{errors:#?}");
        assert!(
            errors
                .iter()
                .any(|e| e.starts_with("crates/bad/Cargo.toml"))
        );
        assert!(errors.iter().any(|e| e.starts_with("xtask/Cargo.toml")));
        assert!(errors.iter().all(|e| e.contains("workspace = true")));
    }

    #[test]
    fn lints_workspace_scan_follows_members_of_the_root_manifest() {
        let root = temp_root();
        write(
            &root,
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\", \"tools/gen\", \"apps/*\"]\n[workspace.lints.rust]\nunsafe_code = { level = \"deny\", priority = 0 }\n",
        );
        write(&root, "crates/good/Cargo.toml", WITH_LINTS);
        write(&root, "tools/gen/Cargo.toml", "[package]\nname = \"gen\"\n");
        write(&root, "apps/gui/Cargo.toml", "[package]\nname = \"gui\"\n");
        write(&root, "apps/cli/Cargo.toml", WITH_LINTS);
        // 不是成员的目录不检查
        write(&root, "other/Cargo.toml", "[package]\nname = \"other\"\n");

        let mut errors = Vec::new();
        check_workspace(&root, &mut errors).expect("扫描");
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(errors.len(), 2, "{errors:#?}");
        assert!(errors.iter().any(|e| e.starts_with("tools/gen/Cargo.toml")));
        assert!(errors.iter().any(|e| e.starts_with("apps/gui/Cargo.toml")));
    }

    #[test]
    fn lints_workspace_scan_reports_a_manifest_that_is_not_toml() {
        let root = temp_root();
        write(&root, "Cargo.toml", DENY_ROOT);
        write(&root, "crates/broken/Cargo.toml", "[package\nname = ");

        let mut errors = Vec::new();
        check_workspace(&root, &mut errors).expect("扫描");
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(errors.len(), 1, "{errors:#?}");
        assert!(errors[0].starts_with("crates/broken/Cargo.toml") && errors[0].contains("TOML"));
    }

    #[test]
    fn lints_workspace_scan_rejects_a_root_that_does_not_deny_unsafe() {
        let root = temp_root();
        write(
            &root,
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\n",
        );
        write(&root, "crates/good/Cargo.toml", WITH_LINTS);

        let mut errors = Vec::new();
        check_workspace(&root, &mut errors).expect("扫描");
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(errors.len(), 1, "{errors:#?}");
        assert!(errors[0].contains("unsafe_code") && errors[0].contains("ADR-0026"));
    }
}
