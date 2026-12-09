//! `relation` 命令组的 CLI 测试（预留，M1 切片 9）：参数解析、确认与退出码这类经 `run` 走完整条路的测试。
//!
//! 本文件是 `main.rs` 里 `mod tests` 的子模块，还没有测试。加测试时先写 `use super::*;`，
//! 就能用到那里的辅助函数（`clairmap`、`batch`、`json_of`、`create_project` 等）。
//! 渲染函数的测试写在 `render_<组>.rs` 自己的测试模块里；起真进程的端到端测试在 `tests/` 目录下另开文件。
