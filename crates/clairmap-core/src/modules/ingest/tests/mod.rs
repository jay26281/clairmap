//! 文件导入模块的测试（ING-*、ARC-005、ARC-009、NFR-001、NFR-005、NFR-006、PRJ-003、SEC-004、SEC-006、LOG-001、LOG-004）。
//!
//! - 数据层：`schema`（表与迁移）、`store`（存储函数）、`content`（内容记录）、`errors`（错误类型不含路径）、`isolation`；
//! - 请求、遍历与单文件：`request`、`walk`、`file`（共用 `fixture`）；`zone`（`Zone.Identifier` 下载来源，ING-008）；
//! - 流水线：`pipeline`（报告计数、重复处理、确定的顺序、进度、审计与明文、缩小规模的冒烟）、`resume`（批次选择与收尾）、
//!   `fault`（崩溃点表 F1–F12 与五条不变量、重做与归档复核）、`report`（批次与文档的只读查询、一致性检查）；
//! - 数据库忙与并发：`busy`（忙时重试到期限、占住写锁的集成测试）、`multiprocess`（4 个进程同时导入同一个项目）；
//! - 只读视图与计数的补充：`views`（未知状态、含糊匹配的总数、`dirs_not_recursive`、首次来源）；
//! - 子文件成为文档（切片 5）：`children`（成员出处、expand 批次、所在位置、doc list --parent）；`streams`（NTFS 备用数据流，D67）；
//! - `read_as`：用户指定的读取方式（D201）。
//!
//! 业务模块的测试代码也受 `cargo xtask arch` 的 R1 约束：这里只引用 `ing_` 的表。

pub(crate) mod support;

mod busy;
mod children;
mod content;
mod errors;
mod fault;
mod file;
mod fixture;
mod isolation;
mod kept_category;
mod locked;
mod multiprocess;
mod pipeline;
mod read_as;
mod read_as_receipt;
mod redaction;
mod report;
mod request;
mod restored;
mod resume;
mod schema;
mod store;
mod streams;
mod views;
mod walk;
mod zone;
