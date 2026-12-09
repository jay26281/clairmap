//! `entity` 命令组的文本呈现（预留，M1 切片 9；ERS-002、ERS-004 至 ERS-006、ERS-010）。
//!
//! 还没有命令，渲染函数随切片 9 加入：写在本文件里，登记在下面的 [`RENDERERS`]。
//! 表已经接进 `render.rs` 的 `TABLES`，加命令时只改本文件。
//!
//! 实体的写法、别名与证据来自资料，是不可信文本：进终端之前一律经 `clairmap_core::text::safe_display` 转义
//! （LOG-004、ADR-0032）；敏感值按显示模式处理（SEC-012）。

/// `entity` 组的渲染表；还没有命令。
pub(super) const RENDERERS: &[(&str, super::Renderer)] = &[];
