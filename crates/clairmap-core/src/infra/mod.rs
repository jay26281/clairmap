//! 基础设施：只被业务模块使用，适配层不得直接调用（PLT-001）。
//!
//! `crypto`、`db`、`fsutil`、`hlc`、`ids`、`jobs`、`sandbox`、`vault` 对本 crate 的业务模块可见（`pub(crate)`），其余仍是 M0 的占位划分。
//!
//! - `vault`：加密对象存储（暂存、哈希校验、硬链接发布、目录 fsync、孤儿与损坏检测；切片 3 起有按范围读取与子文件暂存）。
//! - `fsutil`：文件系统错误的共享判定（目前是“硬链接不被支持”，密钥文件与对象存储共用）。
//! - `jobs`：任务队列（入队；切片 3 起有认领、提交、尝试记录与启动恢复）。
//! - `sandbox`：沙箱的核心一侧（broker、等级判定、卷自检；切片 3）。

pub(crate) mod crypto;
pub(crate) mod db;
pub(crate) mod fsutil;
pub(crate) mod hlc;
pub(crate) mod ids;
pub(crate) mod jobs;
mod plugin_host;
pub(crate) mod sandbox;
pub(crate) mod vault;
