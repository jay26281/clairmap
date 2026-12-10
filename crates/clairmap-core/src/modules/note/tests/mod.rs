//! 随手记的测试（NTE-001、NTE-002、LOG-001、LOG-004、SEC-004、SEC-006）。
//!
//! - `basics`：笔记是 UTF-8 文本文档加 note 出处；空与超限被拒；来源说明规则；崩溃点（对象已发布而事务未提交）；
//! - `duplicates`：重复提醒的两种策略，文本已作为文件导入过；
//! - `audit`：审计事件的 detail 与链完整，输入被拒时不记事件；
//! - `secrecy`：正文与来源不落盘为明文，错误信息与 `Debug` 不回显正文与来源；
//! - `support`：辅助。随手记的存储函数与表结构的测试在 `store/tests.rs`。
//!
//! 业务模块的测试代码也受 `cargo xtask arch` 的 R1 约束：只有 `support.rs` 读 ingest 的表，且带说明。

mod audit;
mod basics;
mod duplicates;
mod secrecy;
mod support;
mod versions;
