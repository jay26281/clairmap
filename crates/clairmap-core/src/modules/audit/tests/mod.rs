//! 审计链的集成测试（LOG-001、LOG-002）：触发器、哈希、校验、篡改定位、检查点、两条链互相独立。
//!
//! 只用审计模块自己的表（`aud_`）。数据库层的测试（打开序列、写入口、迁移、HLC、长操作）在
//! `infra/db/tests`，那里可以使用业务测试表。测试用的审计实现在 `test_support.rs`。

mod chain;
mod checkpoint;
mod hardening;

use std::sync::Arc;

use tempfile::TempDir;

use super::{SqlAuditor, migrations};
use crate::infra::db::{Db, DbKind, OpenOptions};

/// 测试用的 32 字节 raw key。
pub(super) const KEY: [u8; 32] = [7; 32];
pub(super) const CLIENT: &str = "0190aaaa-0000-7000-8000-0000000000c1";
pub(super) const PROJECT: &str = "0190aaaa-0000-7000-8000-0000000000b1";

/// 一个临时目录里的测试环境。
pub(super) struct Env {
    dir: TempDir,
}

impl Env {
    pub(super) fn new() -> Self {
        Self {
            dir: TempDir::new().expect("临时目录"),
        }
    }

    fn open(&self, name: &str, kind: DbKind) -> Db {
        let all = [migrations(&kind)];
        Db::open(
            &self.dir.path().join(name),
            &KEY,
            OpenOptions::new(kind, CLIENT),
            Arc::new(SqlAuditor::new()),
            &all,
        )
        .expect("打开库")
    }

    /// 打开（或新建）项目库：只有基础设施与审计模块。
    pub(super) fn open_project(&self) -> Db {
        self.open(
            "project.db",
            DbKind::Project {
                project_id: PROJECT.to_string(),
            },
        )
    }

    /// 打开（或新建）全局库。
    pub(super) fn open_global(&self) -> Db {
        self.open("global.db", DbKind::Global)
    }
}

/// 一条审计事件的常用列。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Ev {
    pub(super) seq: i64,
    pub(super) action: String,
    pub(super) outcome: String,
    pub(super) project_id: Option<String>,
    pub(super) target: Option<String>,
    pub(super) detail: Option<serde_json::Value>,
}

/// 按序号读全部事件。
pub(super) fn events(db: &Db) -> Vec<Ev> {
    db.read(|q| {
        q.query_all(
            "SELECT seq, action, outcome, project_id, target, detail FROM aud_event ORDER BY seq",
            &[],
            |row| {
                Ok(Ev {
                    seq: row.get_i64(0)?,
                    action: row.get_text(1)?,
                    outcome: row.get_text(2)?,
                    project_id: row.get_opt_text(3)?,
                    target: row.get_opt_text(4)?,
                    detail: row
                        .get_opt_text(5)?
                        .map(|text| serde_json::from_str(&text).expect("detail 是合法 JSON")),
                })
            },
        )
    })
    .expect("读事件")
}

/// 动作为 `action` 的事件。
pub(super) fn events_of(db: &Db, action: &str) -> Vec<Ev> {
    events(db)
        .into_iter()
        .filter(|event| event.action == action)
        .collect()
}
