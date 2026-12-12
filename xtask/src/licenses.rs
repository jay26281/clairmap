//! 依赖许可证策略（ARC-010、ARC-014、AGENTS.md 安全红线 7）：不引入 AGPL / GPL 等强 copyleft 依赖。
//!
//! 真正的审计由 `cargo deny check`（见 `deny.toml`）完成，它在 CI 的“依赖审计”任务里运行。
//! 这里只守住它的配置不被悄悄放宽：
//!
//! - `deny.toml` 的 `[licenses] allow` 里没有 GPL、AGPL、LGPL、SSPL、EUPL 一类的许可证；
//! - `[[licenses.exceptions]]` 只有已经在 ADR 里说明过理由的那几条（ADR-0029 第 6 条的 `sqlcipher-src`，以及 ADR-0040
//!   第 4 条里桌面界面经 Tauri 带进来的 5 个 MPL-2.0 的包），例外里同样不得有强 copyleft；
//! - `.github/workflows/` 里确实在运行 cargo-deny（配置再严，没人运行也拦不住）。
//!
//! 引入 AGPL 依赖时 CI 失败，靠的是 cargo-deny 加上这里对配置的守护：任何人把 AGPL 加进允许列表，
//! `cargo xtask arch` 先报错。
//!
//! `[bans] deny` 同样被守住（ADR-0032 第 1 条、红线 2）：导入阶段核心不识别任何不可信文件的内容，所以按内容识别文件类型的
//! crate（魔数嗅探）一个都不能进依赖。cargo-deny 的 bans 才是真正的拦截；这里要求 `deny.toml` 里这几项一直在，
//! 有人删掉其中一项（或给它加 `wrappers` 放行某个 crate），`cargo xtask arch` 先报错。唯一记录在案的放行是
//! `infer` 经 `tauri-utils`（[`DOCUMENTED_WRAPPERS`]，ADR-0040 第 4 条）：它只在界面进程里判断程序内嵌的前端资源的类型，
//! 碰不到用户文件。
//!
//! 桌面界面前端的 npm 依赖（`crates/clairmap-gui/ui/package-lock.json`）按同一张允许表检查，见 `gui_ui.rs`。其余的禁止项（解码图片与 XML / JSON、
//! 解析 `.lnk` 与 `.url`、Windows Shell API、`xdg-open`）靠评审，以及 R11（导入与随手记的非测试代码里没有文件系统访问与
//! 子进程）。

use std::fs;
use std::path::Path;

use anyhow::{Context, Result};

/// 许可证标识符里出现这些片段就是强 copyleft（或同类的网络 copyleft），不得放进允许列表。
/// `GPL` 同时覆盖 GPL、AGPL、LGPL。
const COPYLEFT_MARKERS: &[&str] = &["GPL", "SSPL", "EUPL", "OSL-", "CPAL", "RPL-"];

/// 已在 ADR 里说明过理由的许可证例外：(crate, 它被允许使用的许可证)。新增例外要先写 ADR，再改这张表。
///
/// 后五项是桌面界面（Tauri 2）带进来的（ADR-0040 第 4 条）：MPL-2.0 是按文件生效的弱 copyleft，不改它们的源码就没有
/// 额外义务；按 crate 单独放行，而不是把 MPL-2.0 放进全局允许表。
const DOCUMENTED_EXCEPTIONS: &[(&str, &[&str])] = &[
    ("sqlcipher-src", &["blessing", "WTFPL"]),
    ("cssparser", &["MPL-2.0"]),
    ("cssparser-macros", &["MPL-2.0"]),
    ("selectors", &["MPL-2.0"]),
    ("dtoa-short", &["MPL-2.0"]),
    ("option-ext", &["MPL-2.0"]),
];

/// 已在 ADR 里说明过理由的 `wrappers` 放行：(被禁用的 crate, 允许直接依赖它的 crate)。
///
/// `infer` 经 `tauri-utils`（ADR-0040 第 4 条）：Tauri 用它判断**程序内嵌的前端资源**的 MIME 类型，只在界面进程里、
/// 只对编进可执行文件的资源用；界面不开本地文件协议（`asset:`），所以它碰不到用户文件。核心与 worker 的依赖里仍然没有它。
const DOCUMENTED_WRAPPERS: &[(&str, &[&str])] = &[("infer", &["tauri-utils"])];

/// `deny.toml` 的 `[bans] deny` 必须一直包含的 crate：按文件内容识别类型（魔数、MIME 嗅探）的库（ADR-0032 第 1 条）。
/// 类型识别只在沙箱 worker 里做；这类库一旦进入依赖，就等于把魔数嗅探带进了核心进程。
const REQUIRED_BANS: &[&str] = &["infer", "tree_magic_mini", "file-format", "magic"];

/// `deny.toml` 的 `[bans] deny` 必须一直包含的沙箱类 crate（ADR-0034 第 7 节）：`birdcage`（GPL）、`hakoniwa`（LGPL），
/// 以及会链接 LGPL 的 C 库 libseccomp 的四个绑定（cargo-deny 的许可证检查看不到 C 库）。沙箱用 `landlock`、自己生成的
/// seccomp 过滤器与 `windows-sys` 实现，不用它们。
const REQUIRED_SANDBOX_BANS: &[&str] = &[
    "birdcage",
    "hakoniwa",
    "libseccomp",
    "libseccomp-sys",
    "seccomp-sys",
    "syscallz",
];

/// 许可证表达式里是否含强 copyleft 片段。
fn is_copyleft(license: &str) -> bool {
    let upper = license.to_ascii_uppercase();
    COPYLEFT_MARKERS.iter().any(|marker| upper.contains(marker))
}

fn string_list(value: Option<&toml::Value>) -> Vec<String> {
    value
        .and_then(toml::Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// `deny.toml` 的 `[licenses] allow`；文本不合法或没有这一项时为空。
pub(crate) fn allow_list(text: &str) -> Vec<String> {
    text.parse::<toml::Table>()
        .ok()
        .and_then(|table| {
            table
                .get("licenses")
                .and_then(toml::Value::as_table)
                .map(|licenses| string_list(licenses.get("allow")))
        })
        .unwrap_or_default()
}

/// 检查 `deny.toml` 的文本，返回违规说明。
pub(crate) fn deny_config_errors(text: &str) -> Vec<String> {
    let mut errors = Vec::new();
    let table: toml::Table = match text.parse() {
        Ok(table) => table,
        Err(error) => {
            return vec![format!(
                "deny.toml 不是合法的 TOML，许可证策略无法检查：{error}（ARC-010）"
            )];
        }
    };
    let Some(licenses) = table.get("licenses").and_then(toml::Value::as_table) else {
        return vec!["deny.toml 缺少 [licenses]：依赖许可证审计没有配置（ARC-010）".to_string()];
    };
    let allow = string_list(licenses.get("allow"));
    if allow.is_empty() {
        errors.push(
            "deny.toml 的 [licenses] allow 为空：必须明确列出允许的宽松许可证，其余一律拒绝（ARC-010）"
                .to_string(),
        );
    }
    for license in &allow {
        if is_copyleft(license) {
            errors.push(format!(
                "deny.toml 的 [licenses] allow 含强 copyleft 许可证 `{license}`：不引入 AGPL / GPL 等依赖（ARC-010、ARC-014）"
            ));
        }
    }
    let exceptions = licenses
        .get("exceptions")
        .and_then(toml::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for exception in exceptions {
        let name = exception
            .get("crate")
            .and_then(toml::Value::as_str)
            .unwrap_or("?");
        let allowed = string_list(exception.get("allow"));
        for license in allowed.iter().filter(|license| is_copyleft(license)) {
            errors.push(format!(
                "deny.toml 为 `{name}` 例外允许了强 copyleft 许可证 `{license}`（ARC-010、ARC-014）"
            ));
        }
        match DOCUMENTED_EXCEPTIONS
            .iter()
            .find(|(crate_name, _)| *crate_name == name)
        {
            None => errors.push(format!(
                "deny.toml 为 `{name}` 加了许可证例外：新增例外要先在 ADR 里说明理由，再同步 xtask/src/licenses.rs 的 DOCUMENTED_EXCEPTIONS（ARC-010）"
            )),
            Some((_, documented)) => {
                for license in allowed.iter().filter(|license| !documented.contains(&license.as_str())) {
                    errors.push(format!(
                        "deny.toml 为 `{name}` 例外允许的许可证 `{license}` 超出了 ADR 记录的范围（{}）（ARC-010）",
                        documented.join("、")
                    ));
                }
            }
        }
    }
    errors
}

/// `[bans] deny` 的一项指的是哪个 crate：字符串 `"infer"`，或表 `{ crate = "infer@0.15" }`、`{ name = "infer" }`。
fn banned_crate(entry: &toml::Value) -> Option<String> {
    let spec = match entry {
        toml::Value::String(name) => name.as_str(),
        toml::Value::Table(table) => table
            .get("crate")
            .or_else(|| table.get("name"))
            .and_then(toml::Value::as_str)?,
        _ => return None,
    };
    Some(spec.split('@').next().unwrap_or(spec).trim().to_string())
}

/// 检查 `deny.toml` 的 `[bans] deny` 里有 [`REQUIRED_BANS`] 的每一项，且没有被 `wrappers` 放行。
/// 文本不是合法 TOML 时返回空（`deny_config_errors` 已经报了）。
pub(crate) fn deny_bans_errors(text: &str) -> Vec<String> {
    let Ok(table) = text.parse::<toml::Table>() else {
        return Vec::new();
    };
    let Some(bans) = table.get("bans").and_then(toml::Value::as_table) else {
        return vec![
            "deny.toml 缺少 [bans]：按内容识别文件类型的 crate（魔数嗅探）没有禁用，导入阶段核心不得识别不可信文件的内容（ADR-0032、红线 2）"
                .to_string(),
        ];
    };
    let entries = bans
        .get("deny")
        .and_then(toml::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut errors = Vec::new();
    for required in REQUIRED_BANS {
        let entry = entries
            .iter()
            .find(|entry| banned_crate(entry).as_deref() == Some(*required));
        match entry {
            None => errors.push(format!(
                "deny.toml 的 [bans] deny 缺少 `{required}`：按文件内容识别类型的 crate 一个都不能进依赖（ADR-0032 第 1 条、红线 2）；需要调整先改 ADR，再同步 xtask/src/licenses.rs 的 REQUIRED_BANS"
            )),
            Some(entry) => {
                let documented = DOCUMENTED_WRAPPERS
                    .iter()
                    .find(|(name, _)| name == required)
                    .map(|(_, wrappers)| *wrappers)
                    .unwrap_or_default();
                let wrappers: Vec<String> = string_list(entry.get("wrappers"))
                    .into_iter()
                    .filter(|wrapper| !documented.contains(&wrapper.as_str()))
                    .collect();
                if !wrappers.is_empty() {
                    errors.push(format!(
                        "deny.toml 的 [bans] deny 里 `{required}` 带 wrappers（{}）：这等于放行这些 crate 依赖它，魔数嗅探不得进入依赖（ADR-0032 第 1 条、红线 2）；确需放行先写 ADR，再同步 xtask/src/licenses.rs 的 DOCUMENTED_WRAPPERS",
                        wrappers.join("、")
                    ));
                }
            }
        }
    }
    for required in REQUIRED_SANDBOX_BANS {
        let entry = entries
            .iter()
            .find(|entry| banned_crate(entry).as_deref() == Some(*required));
        match entry {
            None => errors.push(format!(
                "deny.toml 的 [bans] deny 缺少 `{required}`：沙箱不用 GPL / LGPL 的沙箱库与链接 libseccomp 的绑定（ADR-0034 第 7 节、ARC-010）；需要调整先改 ADR，再同步 xtask/src/licenses.rs 的 REQUIRED_SANDBOX_BANS"
            )),
            Some(entry) => {
                let wrappers = string_list(entry.get("wrappers"));
                if !wrappers.is_empty() {
                    errors.push(format!(
                        "deny.toml 的 [bans] deny 里 `{required}` 带 wrappers（{}）：这等于放行这些 crate 依赖它（ADR-0034 第 7 节、ARC-010）",
                        wrappers.join("、")
                    ));
                }
            }
        }
    }
    errors
}

/// 工作流文件里有没有运行 cargo-deny（action `cargo-deny-action` 或命令 `cargo deny`）。
pub(crate) fn workflows_run_cargo_deny(workflows: &[String]) -> bool {
    workflows
        .iter()
        .any(|text| text.contains("cargo-deny-action") || text.contains("cargo deny"))
}

/// 检查工作区根目录的 `deny.toml` 与 `.github/workflows/`，违规追加到 `errors`。
pub(crate) fn check_workspace(root: &Path, errors: &mut Vec<String>) -> Result<()> {
    let deny = root.join("deny.toml");
    if deny.is_file() {
        let text = fs::read_to_string(&deny).context("读取 deny.toml 失败")?;
        errors.extend(deny_config_errors(&text));
        errors.extend(deny_bans_errors(&text));
        // 桌面界面前端的 npm 依赖按同一张允许表检查（ADR-0040 第 4 条）
        crate::gui_ui::check_lockfile(root, &allow_list(&text), errors)?;
    } else {
        errors.push("找不到 deny.toml：依赖漏洞、许可证与来源审计没有配置（ARC-010）".to_string());
    }
    let mut workflows = Vec::new();
    let directory = root.join(".github").join("workflows");
    if directory.is_dir() {
        let mut entries = fs::read_dir(&directory)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(std::fs::DirEntry::path);
        for entry in entries {
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|ext| ext == "yml" || ext == "yaml")
            {
                workflows.push(
                    fs::read_to_string(&path)
                        .with_context(|| format!("读取 {} 失败", path.display()))?,
                );
            }
        }
    }
    if !workflows_run_cargo_deny(&workflows) {
        errors.push(
            "`.github/workflows/` 里没有运行 cargo-deny：AGPL 等依赖要靠它在 CI 里拦截（ARC-010）"
                .to_string(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        REQUIRED_BANS, REQUIRED_SANDBOX_BANS, check_workspace, deny_bans_errors,
        deny_config_errors, workflows_run_cargo_deny,
    };

    const PERMISSIVE: &str = r#"
[licenses]
version = 2
allow = ["MIT", "Apache-2.0", "BSD-3-Clause", "Unicode-3.0"]

[[licenses.exceptions]]
crate = "sqlcipher-src"
allow = ["blessing", "WTFPL"]
"#;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask 位于工作区根目录下")
            .to_path_buf()
    }

    #[test]
    fn arc_010_permissive_allow_list_with_the_documented_exception_passes() {
        assert_eq!(deny_config_errors(PERMISSIVE), Vec::<String>::new());
    }

    #[test]
    fn arc_010_copyleft_licenses_in_the_allow_list_fail_the_check() {
        for license in [
            "AGPL-3.0-only",
            "AGPL-3.0-or-later",
            "GPL-3.0-only",
            "GPL-2.0-or-later",
            "LGPL-2.1-or-later",
            "SSPL-1.0",
            "EUPL-1.2",
            "MIT OR GPL-3.0-only",
            "agpl-3.0",
        ] {
            let text = PERMISSIVE.replace("\"MIT\"", &format!("\"MIT\", \"{license}\""));
            let errors = deny_config_errors(&text);
            assert_eq!(errors.len(), 1, "{license}：{errors:?}");
            assert!(
                errors[0].contains(license) && errors[0].contains("ARC-010"),
                "{errors:?}"
            );
        }
    }

    #[test]
    fn arc_010_cargo_deny_rejects_a_fixture_agpl_dependency() {
        use std::fs;
        use std::io::ErrorKind;
        use std::process::Command;

        let tool = "cargo-deny";
        match Command::new(tool).arg("--version").output() {
            Err(error) if error.kind() == ErrorKind::NotFound => {
                eprintln!("跳过：未安装 cargo-deny");
                return;
            }
            result => assert!(result.expect("启动 cargo-deny").status.success()),
        }

        let root = std::env::temp_dir().join(format!("clairmap-xtask-agpl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dependency = root.join("dependency");
        for package in [&root, &dependency] {
            fs::create_dir_all(package.join("src")).expect("创建夹具目录");
            fs::write(package.join("src/lib.rs"), "").expect("写空的夹具源文件");
        }
        fs::write(
            root.join("Cargo.toml"),
            r#"[package]
name = "fixture-root"
version = "0.1.0"
license = "MIT"

[workspace]
exclude = ["dependency"]

[dependencies]
fixture-dependency = { path = "dependency" }
"#,
        )
        .expect("写夹具清单");

        let check = |license| {
            fs::write(
                dependency.join("Cargo.toml"),
                format!("[package]\nname = \"fixture-dependency\"\nversion = \"0.1.0\"\nlicense = \"{license}\"\n"),
            )
            .expect("写虚构依赖的清单");
            Command::new(tool)
                .current_dir(&root)
                .args(["--offline", "--color", "never", "--config"])
                .arg(repo_root().join("deny.toml"))
                .args(["check", "licenses"])
                .output()
        };
        let permissive = check("MIT");
        let copyleft = check("AGPL-3.0-only");
        fs::remove_dir_all(&root).expect("清理夹具");

        assert!(permissive.expect("检查 MIT 对照").status.success());
        let rejected = copyleft.expect("检查 AGPL 夹具");
        assert!(!rejected.status.success());
        let diagnostic = String::from_utf8_lossy(&rejected.stderr);
        assert!(diagnostic.contains("rejected: license is not explicitly allowed"));
        assert!(diagnostic.contains("AGPL-3.0-only"));
        assert!(diagnostic.contains("fixture-dependency"));
    }

    #[test]
    fn arc_010_new_or_widened_license_exceptions_fail_the_check() {
        // 没有记录过的 crate
        let extra = format!(
            "{PERMISSIVE}\n[[licenses.exceptions]]\ncrate = \"some-lib\"\nallow = [\"MPL-2.0\"]\n"
        );
        let errors = deny_config_errors(&extra);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("some-lib") && errors[0].contains("ADR"));
        // 已记录的 crate 扩大了许可证范围
        let wider = PERMISSIVE.replace("\"WTFPL\"", "\"WTFPL\", \"MPL-2.0\"");
        let errors = deny_config_errors(&wider);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("MPL-2.0") && errors[0].contains("sqlcipher-src"));
        // 例外里放进强 copyleft：既超范围，又是强 copyleft
        let copyleft = PERMISSIVE.replace("\"WTFPL\"", "\"WTFPL\", \"AGPL-3.0-only\"");
        let errors = deny_config_errors(&copyleft);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors.iter().all(|error| error.contains("AGPL-3.0-only")));
    }

    #[test]
    fn arc_010_a_missing_or_empty_licenses_section_fails_the_check() {
        assert_eq!(deny_config_errors("[advisories]\nversion = 2\n").len(), 1);
        assert_eq!(deny_config_errors("[licenses]\nallow = []\n").len(), 1);
        assert_eq!(deny_config_errors("[licenses]\nversion = 2\n").len(), 1);
        let broken = deny_config_errors("[licenses\nallow = [");
        assert_eq!(broken.len(), 1);
        assert!(broken[0].contains("TOML"), "{broken:?}");
    }

    const BANS: &str = r#"
[bans]
multiple-versions = "warn"
deny = [
  { crate = "infer", reason = "魔数嗅探" },
  { crate = "tree_magic_mini", reason = "MIME 嗅探" },
  { crate = "file-format", reason = "按内容识别类型" },
  { crate = "magic", reason = "libmagic 绑定" },
  { crate = "birdcage", reason = "GPL 沙箱库" },
  { crate = "hakoniwa", reason = "LGPL 沙箱库" },
  { crate = "libseccomp", reason = "链接 LGPL 的 libseccomp" },
  { crate = "libseccomp-sys", reason = "同上" },
  { crate = "seccomp-sys", reason = "同上" },
  { crate = "syscallz", reason = "同上" },
]
"#;

    /// 沙箱类的六项：拼进只测魔数嗅探四项的样例里，让那些样例只反映四项本身。
    const SANDBOX_ITEMS: &str = r#"{ crate = "birdcage" }, { crate = "hakoniwa" }, { crate = "libseccomp" }, { crate = "libseccomp-sys" }, { crate = "seccomp-sys" }, { crate = "syscallz" }"#;

    #[test]
    fn arc_010_bans_deny_list_must_keep_the_content_sniffing_crates() {
        assert_eq!(deny_bans_errors(BANS), Vec::<String>::new());
        assert_eq!(
            REQUIRED_BANS,
            ["infer", "tree_magic_mini", "file-format", "magic"],
            "ADR-0032 的四项"
        );
        // 删掉任何一项都要报错，并指出是哪一项
        for required in REQUIRED_BANS {
            let kept: Vec<&str> = BANS
                .lines()
                .filter(|line| !line.contains(&format!("crate = \"{required}\"")))
                .collect();
            let errors = deny_bans_errors(&kept.join("\n"));
            assert_eq!(errors.len(), 1, "{required}：{errors:?}");
            assert!(
                errors[0].contains(&format!("`{required}`")) && errors[0].contains("ADR-0032"),
                "{errors:?}"
            );
        }
        // deny 清空、没有 deny、没有 [bans]：全部缺
        assert_eq!(deny_bans_errors("[bans]\ndeny = []\n").len(), 10);
        assert_eq!(
            deny_bans_errors("[bans]\nmultiple-versions = \"warn\"\n").len(),
            10
        );
        let missing = deny_bans_errors("[licenses]\nallow = [\"MIT\"]\n");
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert!(missing[0].contains("[bans]"), "{missing:?}");
        // 别的 crate 在清单里不能顶替；多写别的项没有问题
        let other = format!(
            "[bans]\ndeny = [{{ crate = \"openssl\" }}, {{ crate = \"infer\" }}, {{ crate = \"magic\" }}, {SANDBOX_ITEMS}]\n"
        );
        let errors = deny_bans_errors(&other);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors.iter().any(|e| e.contains("`tree_magic_mini`")));
        assert!(errors.iter().any(|e| e.contains("`file-format`")));
        let extra = BANS.replace("deny = [", "deny = [\n  { crate = \"openssl\" },");
        assert_eq!(deny_bans_errors(&extra), Vec::<String>::new());
        // cargo-deny 认的几种写法：字符串、`crate = "名@版本要求"`、`name = "名"`
        let spellings = r#"
[bans]
deny = ["infer", { crate = "tree_magic_mini@0.3" }, { name = "file-format" }, { crate = "magic" },
  "birdcage", { crate = "hakoniwa@0.4" }, { name = "libseccomp" }, "libseccomp-sys", "seccomp-sys", "syscallz"]
"#;
        assert_eq!(deny_bans_errors(spellings), Vec::<String>::new());
        // 名字要整个相等，前缀或相近的名字不算
        let near = r#"
[bans]
deny = [{ crate = "infer-more" }, { crate = "magic-sys" }, { crate = "file_format" }, { crate = "tree_magic" },
  { crate = "seccomp" }, { crate = "libseccomp-rs" }]
"#;
        assert_eq!(deny_bans_errors(near).len(), 10);
        // wrappers 等于放行某些 crate 依赖它
        let wrapped = BANS.replace(
            "{ crate = \"magic\", reason = \"libmagic 绑定\" }",
            "{ crate = \"magic\", wrappers = [\"some-lib\"] }",
        );
        let errors = deny_bans_errors(&wrapped);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("`magic`")
                && errors[0].contains("wrappers")
                && errors[0].contains("some-lib"),
            "{errors:?}"
        );
        // 记录在案的放行只有 infer 经 tauri-utils（ADR-0040 第 4 条）；多放一个 crate 仍然报错
        let documented = BANS.replace(
            "{ crate = \"infer\", reason = \"魔数嗅探\" }",
            "{ crate = \"infer\", wrappers = [\"tauri-utils\"] }",
        );
        assert_eq!(deny_bans_errors(&documented), Vec::<String>::new());
        let widened = BANS.replace(
            "{ crate = \"infer\", reason = \"魔数嗅探\" }",
            "{ crate = \"infer\", wrappers = [\"tauri-utils\", \"clairmap-core\"] }",
        );
        let errors = deny_bans_errors(&widened);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("clairmap-core") && !errors[0].contains("tauri-utils"),
            "{errors:?}"
        );
        // 空的 wrappers 没有放行任何东西
        let empty_wrappers = BANS.replace(
            "{ crate = \"magic\", reason = \"libmagic 绑定\" }",
            "{ crate = \"magic\", wrappers = [] }",
        );
        assert_eq!(deny_bans_errors(&empty_wrappers), Vec::<String>::new());
        // 不是合法的 TOML：由 deny_config_errors 报，这里不重复
        assert_eq!(deny_bans_errors("[bans\ndeny = ["), Vec::<String>::new());
    }

    #[test]
    fn arc_010_the_workspace_check_reports_a_weakened_bans_list() {
        let root = std::env::temp_dir().join(format!("clairmap-xtask-bans-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".github").join("workflows")).expect("建目录");
        std::fs::write(
            root.join(".github").join("workflows").join("ci.yml"),
            "- uses: EmbarkStudios/cargo-deny-action@v2\n",
        )
        .expect("写工作流");
        // 许可证部分合规，bans 缺了 infer 与 magic
        let text = format!(
            "{PERMISSIVE}\n[bans]\ndeny = [{{ crate = \"tree_magic_mini\" }}, {{ crate = \"file-format\" }}, {SANDBOX_ITEMS}]\n"
        );
        std::fs::write(root.join("deny.toml"), text).expect("写 deny.toml");
        let mut errors = Vec::new();
        check_workspace(&root, &mut errors).expect("扫描");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(errors.len(), 2, "{errors:#?}");
        assert!(errors.iter().any(|error| error.contains("`infer`")));
        assert!(errors.iter().any(|error| error.contains("`magic`")));
    }

    #[test]
    fn arc_010_bans_deny_list_must_keep_the_sandbox_crates() {
        assert_eq!(
            REQUIRED_SANDBOX_BANS,
            [
                "birdcage",
                "hakoniwa",
                "libseccomp",
                "libseccomp-sys",
                "seccomp-sys",
                "syscallz"
            ],
            "ADR-0034 第 7 节的六项"
        );
        // 删掉任何一项都要报错，指出是哪一项与依据
        for required in REQUIRED_SANDBOX_BANS {
            let kept: Vec<&str> = BANS
                .lines()
                .filter(|line| !line.contains(&format!("crate = \"{required}\"")))
                .collect();
            let errors = deny_bans_errors(&kept.join("\n"));
            assert_eq!(errors.len(), 1, "{required}：{errors:?}");
            assert!(
                errors[0].contains(&format!("`{required}`")) && errors[0].contains("ADR-0034"),
                "{errors:?}"
            );
        }
        // wrappers 放行同样报错
        let wrapped = BANS.replace(
            "{ crate = \"syscallz\", reason = \"同上\" }",
            "{ crate = \"syscallz\", wrappers = [\"some-sandbox\"] }",
        );
        let errors = deny_bans_errors(&wrapped);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("`syscallz`") && errors[0].contains("some-sandbox"),
            "{errors:?}"
        );
    }

    #[test]
    fn arc_010_ci_must_run_cargo_deny() {
        let action = "- uses: EmbarkStudios/cargo-deny-action@v2".to_string();
        let command = "run: cargo deny check".to_string();
        assert!(workflows_run_cargo_deny(&[action]));
        assert!(workflows_run_cargo_deny(&[command]));
        assert!(!workflows_run_cargo_deny(&["run: cargo test".to_string()]));
        assert!(!workflows_run_cargo_deny(&[]));
    }

    #[test]
    fn arc_010_the_repository_passes_its_own_license_policy() {
        let mut errors = Vec::new();
        check_workspace(&repo_root(), &mut errors).expect("扫描");
        assert!(errors.is_empty(), "{errors:#?}");
    }

    #[test]
    fn arc_010_workspace_scan_reports_missing_deny_toml_and_workflows() {
        let root =
            std::env::temp_dir().join(format!("clairmap-xtask-licenses-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("建目录");
        let mut errors = Vec::new();
        check_workspace(&root, &mut errors).expect("扫描");
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(errors.len(), 2, "{errors:#?}");
        assert!(errors.iter().any(|error| error.contains("deny.toml")));
        assert!(errors.iter().any(|error| error.contains("cargo-deny")));
    }
}
