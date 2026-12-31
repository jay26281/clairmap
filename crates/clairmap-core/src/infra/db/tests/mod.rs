//! 数据库层的集成测试（SEC-005、ARC-005、ARC-009、LOG-001、LOG-003）：打开序列、唯一写入口、迁移执行器、HLC、长操作（含互斥与存活判断）、任务表。
//!
//! 数据库层的每条路径都要经过审计实现才能跑起来，这里用真实的 `SqlAuditor`（`modules::audit`）与
//! 测试用的 `FlakyAuditor`（可以在测试中途让追加失败）。数据库层的测试代码可以把任意 SQL（别的模块的表名、
//! 临时建的测试表）交给 SQL 守卫，所以不受 `cargo xtask arch` 的 R1、R2、R5 约束（见 xtask/src/storage_rules.rs）。
//! 审计链本身的测试（触发器、哈希、校验、篡改定位、REPLACE 加固）在 `modules/audit/tests`。
//! 线程里的并发测试覆盖同一进程内的多个连接；`cross_process.rs` 用真正的子进程（当前测试可执行文件自己）覆盖进程之间的
//! 文件锁、WAL 锁与进程崩溃。

mod busy;
mod cipher;
mod cross_process;
mod exclusive;
mod hlc;
mod job;
mod migrate;
pub(super) mod migration_backup;
mod ops;
mod readonly;
mod upgrade;
mod write_path;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use clairmap_contracts::audit::Outcome;
use serde_json::Value;
use tempfile::TempDir;

use crate::infra::db::{
    Auditor, Db, DbError, DbKind, Migration, ModuleMigrations, OpError, OpSpec, OpenOptions, Param,
    SqlError, TableClass, TableSpec, Tx,
};
use crate::modules::audit::SqlAuditor;
pub(super) use crate::modules::audit::test_support::FlakyAuditor;

/// 测试用的 32 字节 raw key。
pub(super) const KEY: [u8; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 29, 30, 31,
];

/// 与 [`KEY`] 只差最后一个字节。
pub(super) const WRONG_KEY: [u8; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 29, 30, 99,
];

pub(super) const CLIENT: &str = "0190aaaa-0000-7000-8000-0000000000c1";
pub(super) const OTHER_CLIENT: &str = "0190aaaa-0000-7000-8000-0000000000c2";
pub(super) const PROJECT: &str = "0190aaaa-0000-7000-8000-0000000000b1";

pub(super) const NOTE_V1_SQL: &str = "\
-- 测试用的业务模块：一张 S 类表，带五列元数据。
CREATE TABLE tst_note (
  id           TEXT    PRIMARY KEY,
  body         TEXT    NOT NULL,
  created_by   TEXT    NOT NULL,
  created_hlc  INTEGER NOT NULL,
  updated_by   TEXT,
  updated_hlc  INTEGER,
  deleted      INTEGER NOT NULL DEFAULT 0
) STRICT, WITHOUT ROWID;
";

const NOTE_V2_SQL: &str = "ALTER TABLE tst_note ADD COLUMN extra TEXT;\n";

const TABLES: &[TableSpec] = &[TableSpec::table("tst_note", TableClass::S)];

/// 测试模块的第一版。
pub(super) static TST_V1: ModuleMigrations = ModuleMigrations {
    module: "tst",
    tables: TABLES,
    steps: &[Migration {
        version: 1,
        name: "note",
        sql: NOTE_V1_SQL,
    }],
};

/// 测试模块的第二版（程序升级后多了一步）。
pub(super) static TST_V2: ModuleMigrations = ModuleMigrations {
    module: "tst",
    tables: TABLES,
    steps: &[
        Migration {
            version: 1,
            name: "note",
            sql: NOTE_V1_SQL,
        },
        Migration {
            version: 2,
            name: "extra",
            sql: NOTE_V2_SQL,
        },
    ],
};

/// 测试里业务闭包的错误：分成 SQL 错误、业务规则失败、策略拒绝三类。
#[derive(Debug)]
pub(super) enum TestError {
    Sql(SqlError),
    Rule(&'static str),
    Policy(&'static str),
}

impl From<SqlError> for TestError {
    fn from(err: SqlError) -> Self {
        Self::Sql(err)
    }
}

impl std::fmt::Display for TestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sql(err) => write!(f, "{err}"),
            Self::Rule(text) | Self::Policy(text) => f.write_str(text),
        }
    }
}

impl OpError for TestError {
    fn outcome(&self) -> Outcome {
        match self {
            Self::Policy(_) => Outcome::Denied,
            _ => Outcome::Failure,
        }
    }

    fn error_class(&self) -> &'static str {
        match self {
            Self::Sql(_) => "sql_error",
            Self::Rule(_) => "business_rule",
            Self::Policy(_) => "policy",
        }
    }
}

/// 一个临时目录里的测试环境。
pub(super) struct Env {
    pub(super) dir: TempDir,
}

impl Env {
    pub(super) fn new() -> Self {
        let dir = TempDir::new().expect("临时目录");
        // 这里的用例常常先开项目库。照产品入口先从数据目录定值，不落进“不知道设置就开着”的兜底（那条另起进程测）。
        super::prepare_memory_protection(dir.path());
        Self { dir }
    }

    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    pub(super) fn project_kind() -> DbKind {
        DbKind::Project {
            project_id: PROJECT.to_string(),
        }
    }

    /// 打开（或新建）项目库：审计 + 测试模块第一版。
    pub(super) fn open_project(&self) -> Db {
        self.open_with(
            "project.db",
            Self::project_kind(),
            Arc::new(SqlAuditor::new()),
            &[&TST_V1],
        )
        .expect("打开项目库")
    }

    /// 打开（或新建）全局库：审计 + 测试模块第一版。
    pub(super) fn open_global(&self) -> Db {
        self.open_with(
            "global.db",
            DbKind::Global,
            Arc::new(SqlAuditor::new()),
            &[&TST_V1],
        )
        .expect("打开全局库")
    }

    /// 完全指定审计实现与业务模块；审计模块的迁移按库类别自动排在最前。
    pub(super) fn open_with(
        &self,
        name: &str,
        kind: DbKind,
        auditor: Arc<dyn Auditor>,
        modules: &[&ModuleMigrations],
    ) -> Result<Db, DbError> {
        self.open_opts(name, OpenOptions::new(kind, CLIENT), auditor, modules)
    }

    pub(super) fn open_opts(
        &self,
        name: &str,
        opts: OpenOptions,
        auditor: Arc<dyn Auditor>,
        modules: &[&ModuleMigrations],
    ) -> Result<Db, DbError> {
        let mut all: Vec<&ModuleMigrations> = vec![crate::modules::audit::migrations(&opts.kind)];
        all.extend_from_slice(modules);
        Db::open(&self.path(name), &KEY, opts, auditor, &all)
    }
}

/// 一条审计事件的常用列。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Ev {
    pub(super) seq: i64,
    pub(super) action: String,
    pub(super) outcome: String,
    pub(super) via: String,
    pub(super) client_id: String,
    pub(super) project_id: Option<String>,
    pub(super) target: Option<String>,
    pub(super) detail: Option<Value>,
}

/// 按序号读全部事件。
pub(super) fn events(db: &Db) -> Vec<Ev> {
    db.read(|q| {
        q.query_all(
            "SELECT seq, action, outcome, via, client_id, project_id, target, detail \
             FROM aud_event ORDER BY seq",
            &[],
            |row| {
                Ok(Ev {
                    seq: row.get_i64(0)?,
                    action: row.get_text(1)?,
                    outcome: row.get_text(2)?,
                    via: row.get_text(3)?,
                    client_id: row.get_text(4)?,
                    project_id: row.get_opt_text(5)?,
                    target: row.get_opt_text(6)?,
                    detail: row
                        .get_opt_text(7)?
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

/// 表的行数。
pub(super) fn count(db: &Db, table: &str) -> i64 {
    db.read(|q| q.query_i64(&format!("SELECT count(*) FROM {table}"), &[]))
        .expect("计数")
}

/// 插入一条测试笔记，元数据取自事务（`created_by`、`created_hlc`）。
pub(super) fn insert_note(tx: &mut Tx<'_>, id: &str, body: &str) -> Result<(), SqlError> {
    let hlc = tx.hlc_packed();
    let by = tx.client_id().to_string();
    tx.execute(
        "INSERT INTO tst_note (id, body, created_by, created_hlc) VALUES (?1, ?2, ?3, ?4)",
        &[
            Param::from(id),
            Param::from(body),
            Param::from(&by),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

/// 读出笔记的 (id, created_hlc)，按 id 排序。
pub(super) fn note_hlcs(db: &Db) -> Vec<(String, i64)> {
    db.read(|q| {
        q.query_all(
            "SELECT id, created_hlc FROM tst_note ORDER BY id",
            &[],
            |row| Ok((row.get_text(0)?, row.get_i64(1)?)),
        )
    })
    .expect("读笔记")
}

/// 文件里是否含有给定字节序列。
pub(super) fn file_contains(path: &Path, needle: &[u8]) -> bool {
    match fs::read(path) {
        Ok(bytes) => !needle.is_empty() && bytes.windows(needle.len()).any(|w| w == needle),
        Err(_) => false,
    }
}

/// 数据库文件与它的 -wal、-shm。
pub(super) fn db_family(path: &Path) -> Vec<PathBuf> {
    ["", "-wal", "-shm"]
        .iter()
        .map(|suffix| {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            PathBuf::from(name)
        })
        .collect()
}
