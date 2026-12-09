//! `relation` 命令组（预留，M1 切片 9）：关系的列表与详情
//! （GRF-001；需求清单附录 A 的 `relation list | show`）。
//!
//! 还没有命令组与命令，随切片 9 的设计加入。模块先登记在命令模块表里（`commands/mod.rs` 的 `MODULES`），
//! 位置已经定好：加命令时只改本文件，不用再动公共的登记位置。

use super::{CommandSpec, Group};

/// 本模块声明的命令组；还没有。
pub(super) const GROUPS: &[Group] = &[];

/// 本模块登记的命令；还没有。
pub(super) fn specs() -> Vec<CommandSpec> {
    Vec::new()
}
