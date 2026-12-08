//! 平台接口（ADR-0026、ADR-0032）：密钥目录权限、进程加固、位置分析、源文件访问、剪贴板、子进程峰值内存。
//!
//! 这是一个叶子 crate：不依赖 `clairmap-core`、`clairmap-contracts`、`clairmap-cli`（`cargo xtask arch` 检查）。
//! 全部 `unsafe` 只出现在 `win.rs`（Windows，依赖 windows-sys）与 `unix.rs`（Linux / macOS，依赖 libc），
//! 其余模块沿用工作区的 `unsafe_code = "deny"`；`cargo xtask arch` 会扫描其他位置的放开写法。
//!
//! - [`private_dir`]：创建、收紧、检查仅当前用户可访问的目录与文件（SEC-002）；不能限制访问的文件系统上照常建出，
//!   把判定交给调用方提醒（ADR-0033 的补充，2026-12-02）。
//! - [`volume`]：路径所在的文件系统能不能把访问限制到当前用户（FAT、exFAT、FUSE、网络文件系统等不能，SEC-002、SEC-014）。
//! - [`harden`]：进程加固，关闭崩溃转储路径（SEC-008）。
//! - [`location`]：密钥目录与数据目录的位置分析（PLT-007）。
//! - [`finding`]：`doctor` 的发现项与稳定编码（PLT-011）。
//! - [`eval`]：权限与进程状态快照的纯判定函数，全平台可测。
//! - [`source`]：源文件的无链接跟随访问——根路径校验、目录枚举、条目分类、打开后复核、`Zone.Identifier`
//!   原始字节、展示形式与可用空间（ING-002、ING-007、ING-008、ING-010）。
//! - [`clipboard`]：剪贴板文本（NTE-001）。
//! - [`terminal`]：终端上的无回显读取（口令输入，ADR-0036 D63 第 4、5 点）。
//! - [`interrupt`]：Ctrl-C 与终止信号：第一次只置中断标志，第二次立即退出（ADR-0039 D93 第 8 点）。
//! - [`metrics`]：子进程的退出状态与峰值内存（基准用）。
//! - [`hw`]：本机核数、内存与 GPU 的粗略探测（LLM-008，给模型档位建议用）。
//! - [`sandbox`]：沙箱启动与 worker 自施加的安全门面（ADR-0034，切片 3）；进程内子进程创建共用的锁 [`sandbox::spawn_guard`]。
//!   平台实现在 `sandbox_win.rs`、`sandbox_unix.rs`（第 0 步是占位，尚不含 `unsafe`）。
//! - [`seccomp_rules`]：Linux 沙箱的 seccomp 三层过滤器与 Landlock 规则集，纯数据，全平台编译。
//!
//! Windows 开发与发布只支持 MSVC 工具链（windows-sys 在 GNU 工具链下需要完整的 MinGW binutils，见 ADR-0026）。

#[cfg(not(any(windows, unix)))]
compile_error!("clairmap-platform 仅支持 Windows 与 Unix 系平台（Linux、macOS）");

pub mod clipboard;
pub mod error;
pub mod eval;
pub mod finding;
pub mod harden;
pub mod hw;
pub mod interrupt;
pub mod location;
pub mod metrics;
pub mod private_dir;
pub mod sandbox;
pub mod seccomp_rules;
pub mod source;
pub mod terminal;
pub mod volume;

#[cfg(unix)]
mod sandbox_unix;
#[cfg(windows)]
mod sandbox_win;
#[cfg(unix)]
pub mod unix;
#[cfg(windows)]
pub mod win;

pub use error::{PlatformError, Result};
pub use finding::{Finding, Severity, all_errors_repairable, code, has_error};
pub use harden::{HardenReport, check_crash_dump_config, harden_process, verify_process_hardening};
pub use location::{Probes, analyze_locations, analyze_system_locations, system_cloud_sync};
pub use private_dir::{
    CheckReport, PrivateFile, access_restricted, check_private_dir, check_private_dir_skipping,
    create_private_dir, create_private_file, create_private_file_best_effort, ensure_private_dir,
};
pub use volume::{AccessControl, access_control, access_control_at, local_volume_hint};
