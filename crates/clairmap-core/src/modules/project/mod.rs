//! 项目管理：项目注册表、默认项目、新建、属性、当前项目、归档、彻底删除，以及创建与删除的两阶段与启动恢复
//! （PRJ-001–PRJ-006、SEC-011、LOG-008；ADR-0023、ADR-0027 第 10 条、ADR-0028 第 4 条）。
//!
//! - 表（global.db，前缀 `prj_`）：`prj_registry`（项目身份、属性、状态、默认标记）、`prj_alias`、`prj_tag`、`prj_destroyed`、
//!   `prj_config`（项目层配置，ARC-013）（R 类）与 `prj_context`（L 类，当前项目）。项目属性只存在这里，`project.db` 不存项目属性。
//! - 状态：`creating → active`（创建的两阶段）、`active ↔ archived`、`deleting → 物理删除并写销毁记录`（删除的两阶段）。
//! - 文件：`<数据目录>/projects/<项目 ID>/` 下的 `project.key`、`project.db`、`objects/`。
//! - 并发与崩溃：创建、修改、归档、删除都持有数据目录里的 [`LifecycleLock`]；拿得到锁时仍留在 `creating` / `deleting` 的项目就是崩溃的残留，
//!   由 [`recover_pending`] 回滚创建、做完删除。
//!
//! # 子模块
//!
//! - `names`：名称规范化、统一社会信用代码与日期的校验；
//! - `record`：属性的数据类型、新建输入的校验、修改的规划（纯函数）；
//! - `manage`：命令层调用的管理操作（选择、当前项目、新建、修改、归档、打开项目库）；
//! - `lifecycle`：创建与删除的两阶段、销毁记录、启动恢复；
//! - `lock`：生命周期锁；`store`（私有）：全部 `prj_` 表的 SQL。

mod error;
mod lifecycle;
mod lock;
mod manage;
mod names;
mod record;
mod reveal;
mod store;

#[cfg(test)]
mod manage_tests;
#[cfg(test)]
mod names_tests;
#[cfg(test)]
mod recovery_tests;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use crate::infra::db::{
    DbKind, Migration, ModuleMigrations, Query, SqlError, TableClass, TableSpec,
};
use crate::modules::audit;

#[allow(unused_imports)]
pub(crate) use self::error::ProjectError;
#[cfg(test)]
pub(crate) use self::lifecycle::set_state_for_tests;
#[allow(unused_imports)]
pub(crate) use self::lifecycle::{
    DefaultProject, Deleted, ProjectEnv, RecoveryFailure, RecoveryReport, begin_delete,
    capture_upgrade_advice, create_default_project, delete_project, ensure_default_project,
    find_default_project, finish_delete, has_pending, manifest_digest, name_digest,
    open_project_db, project_dirs_on_disk, project_size, recover_pending, registry_is_empty,
};
#[allow(unused_imports)]
pub(crate) use self::lifecycle::{
    open_project_db_inspect, open_project_db_inspect_with_keys, open_project_db_read_only,
};
#[allow(unused_imports)]
pub(crate) use self::lock::{LIFECYCLE_LOCK_FILE, LifecycleLock};
#[cfg(test)]
pub(crate) use self::manage::open_session_for_write_with_busy_timeout;
#[allow(unused_imports)]
pub(crate) use self::manage::{
    Current, CurrentSource, Edited, PROJECT_ARCHIVED_CLASS, ProjectSession, archived_in,
    config_values, create, current, destroyed_records, edit, get_record, list_records,
    open_project_for_read, open_project_for_write, open_session_for_pipeline,
    open_session_for_read, open_session_for_write, open_session_for_write_as, record_denied,
    registry_state, select, set_archived, set_config, use_project,
};
#[cfg(test)]
pub(crate) use self::manage::{config_rows_with_tombstones, store_config_row_for_tests};
pub(crate) use self::manage::{
    maintain_search_index, readable_current, reserve_search_index, search_current, search_readable,
    search_readable_in, try_reserve_pipeline_index,
};
#[allow(unused_imports)]
pub(crate) use self::names::NORM_VERSION;
#[allow(unused_imports)]
pub(crate) use self::record::{Attrs, NewProject, ProjectPatch, ProjectRecord};
#[cfg(test)]
pub(crate) use self::reveal::set_reveal_audit_failure_for_tests;
pub(crate) use self::reveal::{effective_mask, reveal};

/// 项目目录所在的子目录名：`<数据目录>/projects/<项目 ID>/`。
pub(crate) const PROJECTS_DIR: &str = "projects";

/// 项目库的文件名。
pub(crate) const PROJECT_DB_FILE: &str = "project.db";

/// 项目目录里加密对象所在的子目录名。
pub(crate) const OBJECTS_DIR: &str = "objects";

/// 本模块在 global.db 里的表。
const GLOBAL_TABLES: &[TableSpec] = &[
    TableSpec::table("prj_registry", TableClass::R),
    TableSpec::table("prj_alias", TableClass::R),
    TableSpec::table("prj_tag", TableClass::R),
    TableSpec::table("prj_context", TableClass::L),
    TableSpec::table("prj_destroyed", TableClass::R),
    TableSpec::table("prj_config", TableClass::R),
];

/// global.db 里的项目模块迁移。
pub(crate) static GLOBAL_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "prj",
    tables: GLOBAL_TABLES,
    steps: &[
        Migration {
            version: 1,
            name: "registry",
            sql: include_str!("migrations/0001_registry.sql"),
        },
        Migration {
            version: 2,
            name: "destroyed_file_count",
            sql: include_str!("migrations/0002_destroyed_file_count.sql"),
        },
        Migration {
            version: 3,
            name: "delete_measure",
            sql: include_str!("migrations/0003_delete_measure.sql"),
        },
        Migration {
            version: 4,
            name: "project_config",
            sql: include_str!("migrations/0004_project_config.sql"),
        },
    ],
};

/// global.db 里要迁移的模块，按执行顺序：审计模块排在最前（迁移记账需要它），然后是项目注册表、抽取模块
/// （导入的规则包、启停与全局词典，切片 8，ADR-0039 D96、D97）与语义分析模块（本机的模型配置，ADR-0041 D112）。
pub(crate) fn global_db_modules() -> [&'static ModuleMigrations; 4] {
    [
        audit::migrations(&DbKind::Global),
        &GLOBAL_MIGRATIONS,
        &crate::modules::extract::GLOBAL_MIGRATIONS,
        &crate::modules::llm::GLOBAL_MIGRATIONS,
    ]
}

/// 项目库里要迁移的模块集合由 `modules::project_db_modules` 聚合（审计、任务队列、文件导入、随手记、解析结果）；
/// 这里再导出，创建项目与打开项目库都调用它。
#[allow(unused_imports)]
pub(crate) use crate::modules::project_db_modules;

/// 固定本次跨项目查询的授权范围。只读取受预算约束的 ID 前缀，不加载项目名称或属性。
pub(crate) fn search_scope(view: &Query<'_>, limit: u32) -> Result<(Vec<String>, u32), SqlError> {
    let count = view.query_i64(
        "SELECT count(*) FROM prj_registry WHERE state IN ('active', 'archived')",
        &[],
    )?;
    let ids = view.query_all(
        "SELECT id FROM prj_registry WHERE state IN ('active', 'archived') ORDER BY id LIMIT ?1",
        &[limit.into()],
        |row| {
            let id = row.get_text(0)?;
            if !crate::infra::ids::is_uuid_v7(&id) {
                return Err(SqlError::row_shape(0));
            }
            Ok(id)
        },
    )?;
    Ok((
        ids,
        u32::try_from(count).map_err(|_| SqlError::row_shape(0))?,
    ))
}

/// 项目目录：`<数据目录>/projects/<项目 ID>`。调用方须先确认项目 ID 是合法的 UUIDv7（它来自注册表或刚生成）。
pub(crate) fn project_dir(data_dir: &Path, project_id: &str) -> PathBuf {
    data_dir.join(PROJECTS_DIR).join(project_id)
}

/// 项目在注册表里的状态（迁移里的 CHECK 约束了取值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProjectState {
    /// 创建的第一阶段已提交，文件与第二阶段尚未完成。
    Creating,
    /// 可用。
    Active,
    /// 已归档。
    Archived,
    /// 删除的第一阶段已提交，文件与记录尚未清理。
    Deleting,
    /// 本程序不认识的状态（较新的程序写入）：不处理，只在 `doctor` 里提示。
    Other,
}

impl ProjectState {
    /// 存进数据库的文本。
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Creating => "creating",
            Self::Active => "active",
            Self::Archived => "archived",
            Self::Deleting => "deleting",
            Self::Other => "other",
        }
    }

    /// 从数据库文本还原；不认识的取值归为 [`ProjectState::Other`]。
    pub(crate) fn parse(text: &str) -> Self {
        match text {
            "creating" => Self::Creating,
            "active" => Self::Active,
            "archived" => Self::Archived,
            "deleting" => Self::Deleting,
            _ => Self::Other,
        }
    }

    /// 是两阶段操作的中间状态，需要启动恢复收尾。
    pub(crate) fn is_pending(self) -> bool {
        matches!(self, Self::Creating | Self::Deleting)
    }
}

/// 注册表里的一行（只含身份与状态；完整记录见 [`ProjectRecord`]）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RegistryEntry {
    /// 项目 ID（UUIDv7）。
    pub(crate) id: String,
    /// 状态。
    pub(crate) state: ProjectState,
    /// 是否是默认项目。
    pub(crate) is_default: bool,
}

/// 全部登记的项目；注册表尚未建立（global.db 还没迁移到本模块的第一版）时为 `None`。
/// 只读：`doctor` 用只读连接调用它。
pub(crate) fn registry_entries(view: &Query<'_>) -> Result<Option<Vec<RegistryEntry>>, SqlError> {
    store::all_entries(view)
}

/// `project use` 设定的当前项目（上下文）的 ID；没有设定过为 `None`。只读：`doctor` 用只读连接调用它。
pub(crate) fn context_project(view: &Query<'_>) -> Result<Option<String>, SqlError> {
    store::current_context(view)
}

/// 销毁记录的条数。
// 只有测试使用；doctor 的销毁记录统计接入时使用（切片 11）
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn destroyed_count(view: &Query<'_>) -> Result<i64, SqlError> {
    store::destroyed_count(view)
}

/// 一条销毁记录（LOG-008、SEC-011）：项目被彻底删除后全局库保留的记录。不含公司名称与项目名称。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DestroyedRecord {
    /// 被销毁的项目 ID。
    pub(crate) project_id: String,
    /// 销毁时间（RFC 3339，UTC）。
    pub(crate) destroyed_at: String,
    /// `objects/` 下的加密对象文件个数。
    pub(crate) object_count: i64,
    /// 项目目录内全部文件的个数。
    pub(crate) file_count: i64,
    /// 项目目录内全部文件的总字节数。
    pub(crate) byte_count: i64,
    /// 文件清单摘要（见 [`manifest_digest`]）。
    pub(crate) manifest_digest: Option<String>,
    /// 名称摘要（见 [`name_digest`]）；默认项目没有名称时为空。
    pub(crate) name_digest: Option<String>,
}
