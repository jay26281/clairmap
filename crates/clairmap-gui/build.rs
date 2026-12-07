//! 构建脚本：桌面目标（Windows、macOS）上生成 Tauri 的上下文与 Windows 资源；其他目标什么都不做（ADR-0040）。

fn main() {
    #[cfg(any(windows, target_os = "macos"))]
    desktop::build();
}

#[cfg(any(windows, target_os = "macos"))]
mod desktop {
    use std::path::Path;

    /// 前端还没有构建时放进产物目录的占位页：`cargo build`、`cargo test`、`cargo clippy` 不因为没装 Node.js 而失败。
    /// 真正的前端由 `cargo xtask gui-ui`（`cargo xtask ci` 的一步）构建后覆盖它。
    const PLACEHOLDER: &str = "<!doctype html>\n<html lang=\"zh-CN\">\n<head><meta charset=\"utf-8\"><title>clairmap</title></head>\n<body><p>界面的前端还没有构建。请先运行 cargo xtask gui-ui，再重新构建 clairmap-gui。</p></body>\n</html>\n";

    pub(super) fn build() {
        println!("cargo:rerun-if-changed=ui/dist");
        println!("cargo:rerun-if-changed=windows-app-manifest.xml");
        let index = Path::new("ui/dist/index.html");
        if !index.exists() {
            // 产物目录在 .gitignore 里；占位页只在它不存在时写。
            if let Some(dir) = index.parent() {
                std::fs::create_dir_all(dir).expect("创建 ui/dist");
            }
            std::fs::write(index, PLACEHOLDER).expect("写占位页");
            println!(
                "cargo:warning=clairmap-gui：前端还没有构建，已放入占位页；运行 cargo xtask gui-ui 构建真正的界面"
            );
        }
        // C 运行库全部静态链接，与 CLI、worker 一样由 `.cargo/config.toml` 的 `+crt-static` 决定（ADR-0026 补充）。
        // tauri-build 缺省会自己改链接参数：只静态链接 vcruntime，UCRT 改成动态的 ucrt.lib，
        // 可执行文件于是导入 api-ms-win-crt-*.dll，`cargo xtask crt-static` 不通过。这里关掉它，不让它插手。
        let windows = tauri_build::WindowsAttributes::new()
            .app_manifest(include_str!("windows-app-manifest.xml"))
            .static_vc_runtime(false);
        let attributes = tauri_build::Attributes::new().windows_attributes(windows);
        tauri_build::try_build(attributes).expect("tauri-build");
    }
}
