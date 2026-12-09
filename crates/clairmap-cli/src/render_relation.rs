//! `relation` 命令组的文本呈现（预留，M1 切片 9；GRF-001）。
//!
//! 还没有命令，渲染函数随切片 9 加入：写在本文件里，登记在下面的 [`RENDERERS`]。
//! 表已经接进 `render.rs` 的 `TABLES`，加命令时只改本文件。
//!
//! 关系两端的写法与证据来自资料，是不可信文本：进终端之前一律经 `clairmap_core::text::safe_display` 转义
//! （LOG-004、ADR-0032）；敏感值按显示模式处理（SEC-012）。

/// `relation` 组的渲染表；还没有命令。
pub(super) const RENDERERS: &[(&str, super::Renderer)] = &[];
