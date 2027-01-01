//! 项目模块的错误类型。`Display` 只含路径、类别与写死的说明，不含项目名称、密钥或明文（SEC-006、LOG-004）。

use std::fmt;
use std::io;
use std::path::PathBuf;

use clairmap_contracts::audit::Outcome;

use crate::infra::crypto::keystore::KeyError;
use crate::infra::db::{AuditError, DbError, OpError, SqlError, WriteError};
use crate::infra::ids::IdError;

/// 项目生命周期操作的失败。
#[derive(Debug)]
pub(crate) enum ProjectError {
    /// 数据库层失败（打开、迁移、事务）。
    Db(DbError),
    /// 注册表上的 SQL 失败。
    Sql(SqlError),
    /// 审计写入失败：整个操作视为失败（LOG-003）。
    Audit(AuditError),
    /// 项目密钥文件的创建或读取失败。
    Key(KeyError),
    /// 文件或目录操作失败。
    Io { path: PathBuf, source: io::Error },
    /// 等待生命周期锁超时；这把锁也用于普通写入。
    LockTimeout {
        #[allow(dead_code, reason = "只供内部调试，不显示在超时提示里")]
        path: PathBuf,
    },
    /// 注册表里的项目不在预期的状态（被另一个进程改动、或不存在）。
    StateChanged,
    /// 项目 ID 不是合法的 UUIDv7：拒绝把它拼进路径（防止损坏的注册表行指向数据目录之外）。
    InvalidId,
    /// 输入的某个属性不合规。只含字段名与写死的原因，不回显输入的值（LOG-004）。
    Invalid {
        field: &'static str,
        reason: &'static str,
    },
    /// 没有任何要修改的内容（`project set` 没有给出属性）。
    NothingToChange,
    /// 项目层配置的键或值不合规（不认识的键、不允许在项目层设置的键、不符合类型的值）：写入口 [`set_config`](super::set_config)
    /// 自己校验，不依赖调用方（ARC-013）。`Display` 不含值。
    Config(crate::config::ConfigError),
    /// “公司全称 + 项目名称”与本机已有的项目重复（PRJ-002）：给出已有项目的 ID。
    Duplicate { existing_id: String },
    /// 没有项目匹配给定的选择（ID、ID 前缀或名称）。
    NotFound,
    /// 给定的名称或 ID 前缀匹配了多个项目：列出它们的 ID，请用完整 ID 指定。
    Ambiguous { ids: Vec<String> },
    /// 项目已归档，拒绝写入（PRJ-006）。被策略拒绝，审计里记 `denied`。
    Archived { id: String },
    /// 默认项目不可删除（PRJ-001）。被策略拒绝，审计里记 `denied`。
    DefaultProtected,
    /// 项目里有导入（或别的长操作）正在运行：归档与删除被拒绝（SEC-011、PRJ-006）。命令层映射为 `CONFLICT`。
    /// 信息只说“正在导入”，不含路径与名称。
    ImportRunning { id: String },
    /// 被策略拒绝（审计里记 `denied`，`error_class` 是写死的短标识，如 `own_data`）。归档项目的写入用 [`ProjectError::Archived`]。
    Denied { error_class: &'static str },
    /// 既没有指定项目、也没有 `project use` 的上下文、本机也没有默认项目。
    NoCurrent,
    /// 默认项目已转为正式项目，但随后新建默认项目失败：转正已经生效，新的默认项目会在下次运行需要数据的命令时自动补建。
    PromotedWithoutDefault { source: Box<ProjectError> },
    /// 项目停在 `creating` / `deleting`：上次的创建或删除被中断，清理还没有做完（常见原因：Windows 上文件被杀毒软件、
    /// 索引服务占用）。启动恢复在下次运行时重试；针对它的命令得到这个明确的错误，而不是“找不到”。
    Pending { id: String, deleting: bool },
    /// 删除的第二阶段没能做完：`path` 删不掉。`key_destroyed` 表示项目密钥（`project.key`）是否已经销毁：
    /// 已销毁则数据已无法解密，剩下的只是清理文件；否则密钥也还在。两种情况下登记都留在 `deleting`，下次运行时重试。
    DeleteIncomplete {
        path: PathBuf,
        source: io::Error,
        key_destroyed: bool,
    },
}

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Db(err) => write!(f, "{err}"),
            Self::Sql(err) => write!(f, "项目注册表操作失败：{err}"),
            Self::Audit(err) => write!(f, "{err}；操作未生效"),
            Self::Key(err) => write!(f, "{err}"),
            Self::Io { path, source } => write!(f, "文件操作失败 {}：{source}", path.display()),
            Self::LockTimeout { .. } => {
                f.write_str("项目管理或后台写入仍在进行，等待超时。这次操作没有完成，请稍后重试。")
            }
            Self::StateChanged => {
                f.write_str("项目的状态与预期不符（可能有另一个进程正在处理它），操作未生效")
            }
            Self::InvalidId => f.write_str("项目 ID 不是合法的 UUIDv7，拒绝处理"),
            Self::Invalid { field, reason } => write!(f, "参数 {field} 无效：{reason}"),
            Self::NothingToChange => f.write_str("没有给出要修改的属性"),
            Self::Config(err) => write!(f, "{err}"),
            Self::Duplicate { existing_id } => write!(
                f,
                "本机已有“公司全称 + 项目名称”相同的项目（ID {existing_id}）"
            ),
            Self::NotFound => f.write_str("找不到匹配的项目"),
            Self::Ambiguous { ids } => write!(
                f,
                "有 {} 个项目匹配，无法确定是哪一个（ID：{}）",
                ids.len(),
                ids.join("、")
            ),
            Self::Archived { id } => write!(f, "项目 {id} 已归档，只读，拒绝写入"),
            Self::DefaultProtected => f.write_str("默认项目不可删除"),
            Self::ImportRunning { id } => write!(
                f,
                "项目 {id} 正在导入，不能归档或删除；请等导入结束（或确认它已退出）后重试"
            ),
            Self::Denied { error_class } => write!(f, "操作被策略拒绝（{error_class}）"),
            Self::NoCurrent => f.write_str("没有当前项目：既没有指定项目，本机也没有默认项目"),
            Self::PromotedWithoutDefault { source } => write!(
                f,
                "默认项目已转为正式项目，但新建默认项目失败：{source}；下次运行需要数据的命令（或 clairmap init）会自动补建"
            ),
            Self::Pending { id, deleting } => write!(
                f,
                "项目 {id} 上次的{}被中断，清理还没有做完；下次运行需要数据的命令时会自动重试",
                if *deleting { "删除" } else { "创建" }
            ),
            Self::DeleteIncomplete {
                path,
                source,
                key_destroyed,
            } => write!(
                f,
                "项目的删除没有做完：无法删除 {}：{source}；{}",
                path.display(),
                if *key_destroyed {
                    "项目密钥已经销毁，数据已无法解密，剩余文件会在占用解除后的下次运行时清理"
                } else {
                    "项目密钥还没有销毁，占用解除后的下次运行会继续删除"
                }
            ),
        }
    }
}

impl std::error::Error for ProjectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Db(err) => Some(err),
            Self::Sql(err) => Some(err),
            Self::Audit(err) => Some(err),
            Self::Key(err) => Some(err),
            Self::Io { source, .. } | Self::DeleteIncomplete { source, .. } => Some(source),
            Self::PromotedWithoutDefault { source } => Some(source.as_ref()),
            _ => None,
        }
    }
}

impl OpError for ProjectError {
    fn error_class(&self) -> &'static str {
        match self {
            Self::Db(DbError::OpConflict) => "op_conflict",
            Self::Db(_) => "db_error",
            Self::Sql(err) => err.error_class(),
            Self::Audit(_) => "audit_error",
            Self::Key(_) => "key_error",
            Self::Io { .. } => "io_error",
            Self::LockTimeout { .. } => "lock_timeout",
            Self::StateChanged => "state_changed",
            Self::InvalidId => "invalid_id",
            Self::Invalid { .. } => "invalid_input",
            Self::NothingToChange => "nothing_to_change",
            Self::Config(err) => err.error_class(),
            Self::Duplicate { .. } => "duplicate_project",
            Self::NotFound => "project_not_found",
            Self::Ambiguous { .. } => "ambiguous_project",
            Self::Archived { .. } => "project_archived",
            Self::DefaultProtected => "default_project_protected",
            Self::ImportRunning { .. } => "import_running",
            Self::Denied { error_class } => error_class,
            Self::NoCurrent => "no_current_project",
            Self::PromotedWithoutDefault { .. } => "default_not_created",
            Self::Pending { .. } => "project_pending",
            Self::DeleteIncomplete { .. } => "delete_incomplete",
        }
    }

    /// 被策略拒绝的错误在审计里记 `denied`：归档项目的写入、默认项目的删除。其余记 `failure`。
    fn outcome(&self) -> Outcome {
        match self {
            Self::Archived { .. } | Self::DefaultProtected | Self::Denied { .. } => Outcome::Denied,
            _ => Outcome::Failure,
        }
    }
}

impl From<DbError> for ProjectError {
    fn from(err: DbError) -> Self {
        Self::Db(err)
    }
}

impl From<SqlError> for ProjectError {
    fn from(err: SqlError) -> Self {
        Self::Sql(err)
    }
}

impl From<KeyError> for ProjectError {
    fn from(err: KeyError) -> Self {
        Self::Key(err)
    }
}

impl From<IdError> for ProjectError {
    fn from(err: IdError) -> Self {
        Self::Db(DbError::Id(err))
    }
}

/// 写入口的失败转回项目错误：业务错误原样返回，审计与数据库层失败各归其类。
impl From<WriteError<ProjectError>> for ProjectError {
    fn from(err: WriteError<ProjectError>) -> Self {
        match err {
            WriteError::Op(op) | WriteError::OpAndAudit { op, .. } => op,
            WriteError::Audit(audit) => Self::Audit(audit),
            WriteError::Db(db) => Self::Db(db),
        }
    }
}
