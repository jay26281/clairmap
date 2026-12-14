//! 业务模块（ARC-005）。
//!
//! 每个模块拥有自己的表与迁移版本，跨模块只能调用对方的公开接口或订阅事件。
//! 存储实现放在模块内的私有子模块 `store` 中，禁止 `pub mod store`（由 `cargo xtask arch` 检查）。
//! M0 建立模块划分，接口与实现从 M1 起逐个加入。
//!
//! # 项目库的模块集合
//!
//! [`project_db_modules`] 聚合一个项目库（`project.db`）里要迁移的全部模块，按执行顺序：
//! `aud`（审计链，迁移记账需要它，必须最前）、`job`（任务队列，基础设施）、`ing`（文件导入）、`nte`（随手记）、
//! `prs`（解析结果）、`ext`（提及与抽取状态）、`llm`（语义分析）、`sch`（检索）、`ers`（实体）、`grf`（关系与投影）、`qa`（本机问答）、`nav`（资料导航）、`cls`（资料分类）、`rsk`（风险发现）。
//! 每个模块各一条版本线，每一步各记一条 `db_migrate` 事件；新模块只在末尾追加，旧库打开时自动升级
//! （升级前备份密文库文件，NFR-006）。

use crate::infra::db::{DbKind, JOB, ModuleMigrations};

pub mod audit;
pub(crate) mod classify;
pub mod extract;
pub mod graph;
pub mod ingest;
pub mod llm;
pub(crate) mod navigation;
pub mod note;
pub mod parse;
pub mod project;
pub(crate) mod qa;
pub mod report;
pub mod resolve;
pub(crate) mod rsk;
pub mod search;

/// 项目库里要迁移的模块，按上述顺序。
pub(crate) fn project_db_modules(kind: &DbKind) -> [&'static ModuleMigrations; 14] {
    [
        audit::migrations(kind),
        &JOB,
        &ingest::PROJECT_MIGRATIONS,
        &note::PROJECT_MIGRATIONS,
        &parse::PROJECT_MIGRATIONS,
        &extract::PROJECT_MIGRATIONS,
        &llm::PROJECT_MIGRATIONS,
        &search::PROJECT_MIGRATIONS,
        &resolve::PROJECT_MIGRATIONS,
        &graph::PROJECT_MIGRATIONS,
        &qa::PROJECT_MIGRATIONS,
        &navigation::PROJECT_MIGRATIONS,
        &classify::PROJECT_MIGRATIONS,
        &rsk::PROJECT_MIGRATIONS,
    ]
}
