//! 桌面界面的前端（`crates/clairmap-gui/ui`，ADR-0040）：构建步骤，以及对 npm 锁文件的许可证与来源检查。
//!
//! 两件事分开：
//!
//! - **锁文件检查**（[`check_lockfile`]）只读 `package-lock.json`，是纯文本检查，所有平台都跑，并入 `cargo xtask arch`：
//!   - 随程序分发的包（锁文件里没有 `dev` 标记的，即 `dependencies` 的闭包）的许可证必须落在 `deny.toml` 的
//!     `[licenses] allow` 里，与 Rust 依赖用同一张表（ARC-010、ARC-014）；
//!   - 只在构建时用的包（`dev`）不进产物，许可证不必在允许表里，但同样不得是 GPL、AGPL 一类的强 copyleft（红线 7）；
//!   - 每个包都来自 npm 官方源，并带完整性哈希。
//! - **构建**（[`run`]，`cargo xtask gui-ui`）：`npm ci`、类型检查、单元测试、打包，产物在 `ui/dist`，由 `clairmap-gui` 的
//!   `build.rs` 经 Tauri 编进可执行文件。`cargo xtask ci` 在 Windows 与 macOS 上先跑这一步；Linux 上没有桌面界面
//!   （`clairmap-gui` 是空壳），不需要 Node.js。
//!
//! npm 的位置：环境变量 [`NPM_ENV`]（指向 `npm` 可执行文件，Windows 上是 `npm.cmd`）；没设时用 PATH 上的。

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde_json::Value;

/// 指向 npm 可执行文件的环境变量。
pub(crate) const NPM_ENV: &str = "CLAIRMAP_NPM";

/// 前端目录（相对工作区根）。
pub(crate) const UI_DIR: &str = "crates/clairmap-gui/ui";

/// npm 官方源：锁文件里每个包的下载地址都必须以它开头。
const NPM_REGISTRY: &str = "https://registry.npmjs.org/";

/// 许可证表达式里出现这些片段就是强 copyleft（与 `licenses.rs` 的同名表一致）。
const COPYLEFT_MARKERS: &[&str] = &["GPL", "SSPL", "EUPL", "OSL-", "CPAL", "RPL-"];

/// `cargo xtask ci` 在本平台上要不要构建前端：只有 Windows 与 macOS 上有桌面界面。
pub(crate) fn required_on_this_platform() -> bool {
    cfg!(any(windows, target_os = "macos"))
}

/// SPDX 表达式是否被允许：`A OR B` 有一项被允许即可，`A AND B` 要每一项都被允许；括号按整体去掉（锁文件里的
/// 表达式都是一层）。`allowed` 判断单个许可证标识。
fn expression_allowed(expression: &str, allowed: &dyn Fn(&str) -> bool) -> bool {
    let text = expression
        .trim()
        .trim_start_matches('(')
        .trim_end_matches(')');
    if text.is_empty() {
        return false;
    }
    text.split(" OR ").any(|alternative| {
        alternative
            .split(" AND ")
            .all(|license| allowed(license.trim().trim_matches(|c| c == '(' || c == ')')))
    })
}

fn is_copyleft(license: &str) -> bool {
    let upper = license.to_ascii_uppercase();
    COPYLEFT_MARKERS.iter().any(|marker| upper.contains(marker))
}

/// 检查锁文件的文本，返回违规说明。`allow` 是 `deny.toml` 的 `[licenses] allow`。
pub(crate) fn lockfile_errors(text: &str, allow: &[String]) -> Vec<String> {
    let lock: Value = match serde_json::from_str(text) {
        Ok(lock) => lock,
        Err(error) => {
            return vec![format!(
                "{UI_DIR}/package-lock.json 不是合法的 JSON：{error}（ARC-010）"
            )];
        }
    };
    if lock["lockfileVersion"].as_u64() != Some(3) {
        return vec![format!(
            "{UI_DIR}/package-lock.json 的 lockfileVersion 应为 3（每个包带 license、resolved 与 integrity）（ARC-010）"
        )];
    }
    let Some(packages) = lock["packages"].as_object() else {
        return vec![format!(
            "{UI_DIR}/package-lock.json 缺少 packages（ARC-010）"
        )];
    };
    let allow: BTreeSet<&str> = allow.iter().map(String::as_str).collect();
    let mut errors = Vec::new();
    let mut shipped = 0usize;
    for (path, package) in packages {
        if path.is_empty() {
            // 根条目是前端自己，不是依赖。
            continue;
        }
        let dev = package["dev"].as_bool().unwrap_or(false)
            || package["devOptional"].as_bool().unwrap_or(false);
        if package["link"].as_bool().unwrap_or(false) {
            errors.push(format!(
                "npm 包 {path} 是本地链接：前端依赖只能来自 npm 官方源（ARC-010）"
            ));
            continue;
        }
        match package["resolved"].as_str() {
            Some(resolved) if resolved.starts_with(NPM_REGISTRY) => {}
            _ => errors.push(format!(
                "npm 包 {path} 不是从 npm 官方源（{NPM_REGISTRY}）取的（ARC-010）"
            )),
        }
        if !package["integrity"]
            .as_str()
            .is_some_and(|integrity| integrity.starts_with("sha512-"))
        {
            errors.push(format!("npm 包 {path} 没有 sha512 完整性哈希（ARC-010）"));
        }
        let Some(license) = package["license"].as_str() else {
            errors.push(format!(
                "npm 包 {path} 在锁文件里没有许可证：无法审计（ARC-010、ARC-014）"
            ));
            continue;
        };
        if dev {
            // 只在构建时用，不进产物：要求每个可选项里都没有强 copyleft 才算（`MIT OR GPL-3.0` 可以按 MIT 用）。
            if !expression_allowed(license, &|item| !is_copyleft(item)) {
                errors.push(format!(
                    "npm 构建工具 {path} 的许可证 `{license}` 是强 copyleft：不引入 AGPL / GPL 等依赖（ARC-010、ARC-014）"
                ));
            }
        } else {
            shipped += 1;
            if !expression_allowed(license, &|item| allow.contains(item)) {
                errors.push(format!(
                    "随界面分发的 npm 包 {path} 的许可证 `{license}` 不在 deny.toml 的 [licenses] allow 里（ARC-010、ARC-014）"
                ));
            }
        }
    }
    if shipped == 0 {
        errors.push(format!(
            "{UI_DIR}/package-lock.json 里没有随界面分发的包：锁文件不完整（ARC-010）"
        ));
    }
    errors
}

/// 检查工作区里的前端锁文件；前端目录不存在（还没有界面）时什么也不报。
pub(crate) fn check_lockfile(
    root: &Path,
    allow: &[String],
    errors: &mut Vec<String>,
) -> Result<()> {
    let ui = root.join(UI_DIR);
    if !ui.join("package.json").is_file() {
        return Ok(());
    }
    let lock = ui.join("package-lock.json");
    if !lock.is_file() {
        errors.push(format!(
            "{UI_DIR} 没有 package-lock.json：前端依赖必须锁定版本并入库（ARC-010）"
        ));
        return Ok(());
    }
    let text =
        fs::read_to_string(&lock).with_context(|| format!("读取 {} 失败", lock.display()))?;
    errors.extend(lockfile_errors(&text, allow));
    // 安装时不运行依赖自带的脚本：供应链上少一条执行路径。
    let npmrc = fs::read_to_string(ui.join(".npmrc")).unwrap_or_default();
    if !npmrc
        .lines()
        .any(|line| line.trim() == "ignore-scripts=true")
    {
        errors.push(format!(
            "{UI_DIR}/.npmrc 应有 ignore-scripts=true：安装前端依赖时不运行它们的安装脚本（ARC-010）"
        ));
    }
    Ok(())
}

/// PATH 上的 npm：Windows 上是 `npm.cmd`（`CreateProcess` 不会自己补 `.cmd`）。
fn npm_on_path() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["npm.cmd"]
    } else {
        &["npm"]
    };
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

/// 找 npm：先看 [`NPM_ENV`]，再看 PATH。
fn locate_npm() -> Result<PathBuf> {
    if let Some(value) = std::env::var_os(NPM_ENV).filter(|value| !value.is_empty()) {
        let path = PathBuf::from(value);
        if !path.is_file() {
            bail!(
                "环境变量 {NPM_ENV} 指向的 {} 不是文件：它应指向 npm 可执行文件（Windows 上是 npm.cmd）",
                path.display()
            );
        }
        return Ok(path);
    }
    npm_on_path().with_context(|| {
        format!(
            "找不到 npm：构建桌面界面的前端需要 Node.js（22 或更新的 LTS）。装好后把它放进 PATH，\
             或把环境变量 {NPM_ENV} 指向 npm 可执行文件（Windows 上是 npm.cmd）（ADR-0040）"
        )
    })
}

/// 子进程的 PATH：把 npm 所在目录放在最前面（那里同时有 `node`；npm 的脚本要用它）。
fn path_with(npm: &Path) -> Option<OsString> {
    let dir = npm.parent()?;
    let current = std::env::var_os("PATH").unwrap_or_default();
    std::env::join_paths(std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(&current)))
        .ok()
}

/// 构建步骤：依次是 npm 的参数。`npm ci` 严格按锁文件安装（锁文件与 package.json 对不上即失败）。
pub(crate) const STEPS: &[&[&str]] = &[
    &["ci", "--prefer-offline"],
    &["run", "check"],
    &["test"],
    &["run", "build"],
];

/// `cargo xtask gui-ui`：安装前端依赖、类型检查、单元测试、打包。
pub(crate) fn run(root: &Path) -> Result<()> {
    let ui = root.join(UI_DIR);
    if !ui.join("package.json").is_file() {
        bail!("找不到 {UI_DIR}/package.json");
    }
    let npm = locate_npm()?;
    let path = path_with(&npm);
    for step in STEPS {
        println!("> npm {}（{UI_DIR}）", step.join(" "));
        let mut command = Command::new(&npm);
        command.args(*step).current_dir(&ui);
        if let Some(path) = &path {
            command.env("PATH", path);
        }
        let status = command
            .status()
            .with_context(|| format!("启动 {} 失败", npm.display()))?;
        if !status.success() {
            bail!("npm {} 失败", step.join(" "));
        }
    }
    if !ui.join("dist").join("index.html").is_file() {
        bail!("前端打包后没有产物 {UI_DIR}/dist/index.html");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{STEPS, check_lockfile, expression_allowed, lockfile_errors};

    fn allow() -> Vec<String> {
        ["MIT", "Apache-2.0", "ISC", "BSD-3-Clause", "0BSD"]
            .iter()
            .map(|license| (*license).to_string())
            .collect()
    }

    fn lock(packages: &str) -> String {
        format!(
            r#"{{ "name": "ui", "lockfileVersion": 3, "packages": {{ "": {{ "name": "ui" }}, {packages} }} }}"#
        )
    }

    fn package(name: &str, license: &str, dev: bool) -> String {
        format!(
            r#""node_modules/{name}": {{ "version": "1.0.0", "resolved": "https://registry.npmjs.org/{name}/-/{name}-1.0.0.tgz", "integrity": "sha512-AAAA", "license": "{license}"{} }}"#,
            if dev { r#", "dev": true"# } else { "" }
        )
    }

    #[test]
    fn arc_010_npm_shipped_packages_must_use_licenses_from_the_allow_table() {
        let good = lock(
            &[
                package("svelte", "MIT", false),
                package("vite", "MIT", true),
            ]
            .join(", "),
        );
        assert_eq!(lockfile_errors(&good, &allow()), Vec::<String>::new());
        // 随界面分发的包：MPL-2.0 不在允许表里
        let bad = lock(&package("some-lib", "MPL-2.0", false));
        let errors = lockfile_errors(&bad, &allow());
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].contains("some-lib")
                && errors[0].contains("MPL-2.0")
                && errors[0].contains("ARC-010"),
            "{errors:?}"
        );
        // 双许可：有一项在允许表里即可；AND 要每一项都在
        let dual = lock(&package("dual", "(MPL-2.0 OR Apache-2.0)", false));
        assert_eq!(lockfile_errors(&dual, &allow()), Vec::<String>::new());
        let both = lock(&package("both", "MIT AND MPL-2.0", false));
        assert_eq!(lockfile_errors(&both, &allow()).len(), 1);
    }

    #[test]
    fn arc_014_npm_copyleft_is_refused_even_for_build_tools() {
        // 构建工具不进产物：MPL-2.0 可以，GPL 与 AGPL 不行
        let weak = lock(
            &[
                package("svelte", "MIT", false),
                package("lightningcss", "MPL-2.0", true),
            ]
            .join(", "),
        );
        assert_eq!(lockfile_errors(&weak, &allow()), Vec::<String>::new());
        for license in [
            "GPL-3.0-only",
            "AGPL-3.0-or-later",
            "LGPL-2.1-or-later",
            "MIT AND GPL-2.0-only",
        ] {
            let text = lock(
                &[
                    package("svelte", "MIT", false),
                    package("tool", license, true),
                ]
                .join(", "),
            );
            let errors = lockfile_errors(&text, &allow());
            assert_eq!(errors.len(), 1, "{license}：{errors:?}");
            assert!(
                errors[0].contains("tool") && errors[0].contains("copyleft"),
                "{errors:?}"
            );
        }
        // 可以按宽松的那一项用
        let choice = lock(
            &[
                package("svelte", "MIT", false),
                package("tool", "MIT OR GPL-3.0-only", true),
            ]
            .join(", "),
        );
        assert_eq!(lockfile_errors(&choice, &allow()), Vec::<String>::new());
    }

    #[test]
    fn arc_010_npm_packages_need_a_license_the_official_registry_and_an_integrity_hash() {
        let no_license = lock(
            r#""node_modules/a": { "version": "1.0.0", "resolved": "https://registry.npmjs.org/a/-/a-1.0.0.tgz", "integrity": "sha512-AAAA" }"#,
        );
        let errors = lockfile_errors(&no_license, &allow());
        assert!(
            errors.iter().any(|error| error.contains("没有许可证")),
            "{errors:?}"
        );
        let elsewhere = lock(
            r#""node_modules/a": { "version": "1.0.0", "resolved": "https://example.invalid/a-1.0.0.tgz", "integrity": "sha512-AAAA", "license": "MIT" }"#,
        );
        let errors = lockfile_errors(&elsewhere, &allow());
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("官方源"), "{errors:?}");
        let no_hash = lock(
            r#""node_modules/a": { "version": "1.0.0", "resolved": "https://registry.npmjs.org/a/-/a-1.0.0.tgz", "license": "MIT" }"#,
        );
        let errors = lockfile_errors(&no_hash, &allow());
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("完整性"), "{errors:?}");
        let linked = lock(r#""node_modules/a": { "resolved": "../a", "link": true }"#);
        assert!(
            lockfile_errors(&linked, &allow())
                .iter()
                .any(|error| error.contains("本地链接")),
            "本地链接不行"
        );
        // 坏的 JSON、旧版本的锁文件、空的锁文件各报一条
        assert_eq!(lockfile_errors("{", &allow()).len(), 1);
        assert_eq!(
            lockfile_errors(r#"{ "lockfileVersion": 1, "dependencies": {} }"#, &allow()).len(),
            1
        );
        assert_eq!(
            lockfile_errors(&lock(r#""x": { "link": true }"#), &allow()).len(),
            2
        );
    }

    #[test]
    fn arc_010_license_expressions_are_read_as_or_of_ands() {
        let mit = |license: &str| license == "MIT";
        assert!(expression_allowed("MIT", &mit));
        assert!(expression_allowed("(MIT OR GPL-3.0-only)", &mit));
        assert!(!expression_allowed("MIT AND GPL-3.0-only", &mit));
        assert!(!expression_allowed("", &mit));
        assert!(!expression_allowed("SEE LICENSE IN LICENSE", &mit));
    }

    #[test]
    fn arc_010_the_repository_frontend_lockfile_passes() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask 位于工作区根目录下");
        let deny = std::fs::read_to_string(root.join("deny.toml")).expect("读 deny.toml");
        let allow = crate::licenses::allow_list(&deny);
        assert!(allow.iter().any(|license| license == "MIT"));
        let mut errors = Vec::new();
        check_lockfile(root, &allow, &mut errors).expect("检查");
        assert!(errors.is_empty(), "{errors:#?}");
    }

    #[test]
    fn arc_010_frontend_build_installs_strictly_from_the_lockfile() {
        // `npm ci` 严格按锁文件装；用 `npm install` 会悄悄改锁文件
        assert_eq!(STEPS[0][0], "ci");
        assert!(
            STEPS
                .iter()
                .all(|step| step[0] != "install" && step[0] != "i")
        );
        assert_eq!(STEPS.last().expect("有步骤"), &["run", "build"]);
    }
}
