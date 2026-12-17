//! 桌面界面适配层（PLT-001、PLT-004）：Tauri 2 的窗口加一个薄的前端，业务全部在 `clairmap-core`。
//!
//! - [`bridge`]：前端唯一的命令入口，转给核心的命令注册表（ARC-007）；确认、一次性提示与进度事件的适配。
//! - [`display`]：显示安全的字符规则（PRV-002），取自核心的 `text` 模块。
//! - [`security`]：WebView 的导航规则，以及对内容安全策略、权限清单与前端源码的静态检查（PRV-002、PLT-015）。
//! - `app`：窗口、系统对话框与事件（只在 Windows 与 macOS 上编译）。
//!
//! 界面只在 Windows 与 macOS 上有（PLT-004、PLT-017）。其他平台上这个程序只说明一句就退出，不依赖 Tauri（ADR-0040）。

// 发布构建不带控制台窗口；调试构建留着，启动失败时能在控制台看到原因。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(any(windows, target_os = "macos"))]
mod app;
// 没有桌面界面的平台上，下面三个模块只有测试在用。
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
mod bridge;
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
mod display;
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
mod pool;
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
mod security;

use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(any(windows, target_os = "macos"))]
    {
        app::run()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        eprintln!("本平台没有桌面界面，请使用命令行 clairmap。");
        ExitCode::from(2)
    }
}
