//! 导入模块的错误类型。
//!
//! 变体不含路径与名称类型（`PathBuf`、`OsString`、`Path`），`Display` 只含类别与写死的说明：资料里的路径、文件名、来源与内容
//! 不进错误信息、日志与审计（SEC-006、LOG-004）。测试 `log_004_error_types_hold_no_paths` 扫描源码守住这一点。
//! 底层错误（数据库、对象存储）原样包着：数据库错误带的是本机数据库文件的路径，不是资料里的路径。

use std::fmt;

use super::codes::reason;
use crate::infra::db::{AuditError, DbError, OpError, SqlError, SqlErrorKind, WriteError};
use crate::infra::ids::IdError;
use crate::infra::vault::VaultError;
use clairmap_contracts::audit::Outcome;

/// 导入、批次与文档查询的失败。
#[derive(Debug)]
pub(crate) enum IngestError {
    /// 项目库层失败（打开、事务、长操作）。
    Db(DbError),
    /// 项目库上的 SQL 失败。
    Sql(SqlError),
    /// 审计写入失败：整个操作视为失败（LOG-003）。
    Audit(AuditError),
    /// 对象存储失败（暂存、发布、读取、完整性）。
    Vault(VaultError),
    /// 生成确定性 ID 失败（随机数不可用，或输入含 0x00）。
    Id(IdError),
    /// 参数不合规（命令层映射为 `USAGE`）。文字写死，不回显输入。
    Usage { reason: &'static str },
    /// 找不到批次、文档或任何可用的导入根（命令层映射为 `NOT_FOUND`）。
    NotFound { what: &'static str },
    /// 与另一个操作冲突（命令层映射为 `CONFLICT`）：同一批次正在另一个进程里运行、批次状态已被改变等。
    Conflict { reason: &'static str },
    /// 批次或文档的选择文本匹配了多个：列出前几个候选 ID（至多 10 个），请用更长的文本指定。`total` 是匹配的总数。
    Ambiguous { ids: Vec<String>, total: usize },
    /// 被策略拒绝（命令层映射为 `DENIED`，并在全局链记 `denied` 事件）。`error_class` 是写死的短标识，例如 `own_data`。
    Denied { error_class: &'static str },
    /// 完整性问题：库里的记录自相矛盾或不符合预期的取值（命令层映射为 `INTEGRITY`）。
    Integrity { reason: &'static str },
}

impl IngestError {
    /// 失败事件与 `OpHandle::abort` 用的错误类别（只含字母、数字与下划线）。取值见设计第 10 节：
    /// `storage_full`、`storage_io`、`db_busy`、`integrity`、`project_gone`、`state_changed` 等。
    ///
    /// - `db_busy`：项目库被另一个进程长时间占着，重试到期限仍等不到写锁（`DbError::Busy`）；暂时的，重跑同一条命令即续导，
    ///   命令层映射为可重试的 `CONFLICT`；
    /// - `storage_io`：对象存储自己的读写连续失败（暂存目录或对象目录的权限、磁盘故障等，`VaultError::Io`）；
    ///   已提交的各组保留，修好数据目录后重跑即续导，命令层映射为 `INTERNAL` 并提示检查数据目录的权限与磁盘。
    pub(crate) fn class(&self) -> &'static str {
        match self {
            Self::Db(DbError::Busy { .. }) => "db_busy",
            Self::Db(DbError::OpConflict) => "op_conflict",
            Self::Db(_) => "db_error",
            Self::Sql(err) if err.kind() == SqlErrorKind::Busy => "db_busy",
            Self::Sql(err) => err.error_class(),
            Self::Audit(_) => "audit_error",
            Self::Vault(VaultError::StorageFull) => "storage_full",
            Self::Vault(VaultError::ProjectGone) => "project_gone",
            Self::Vault(VaultError::Integrity) => "integrity",
            Self::Vault(VaultError::SourceChanged) => reason::SOURCE_CHANGED,
            Self::Vault(VaultError::Io { .. }) => "storage_io",
            Self::Vault(_) => "io_error",
            Self::Id(_) => "id_error",
            Self::Usage { .. } => "invalid_input",
            Self::NotFound { .. } => "not_found",
            Self::Conflict { .. } => "state_changed",
            Self::Ambiguous { .. } => "ambiguous",
            Self::Denied { error_class } => error_class,
            Self::Integrity { .. } => "integrity",
        }
    }
}

impl fmt::Display for IngestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Db(err) => write!(f, "{err}"),
            Self::Sql(err) => write!(f, "项目库操作失败：{err}"),
            Self::Audit(err) => write!(f, "{err}；操作未生效"),
            Self::Vault(err) => write!(f, "{err}"),
            Self::Id(err) => write!(f, "{err}"),
            Self::Usage { reason } => write!(f, "参数无效：{reason}"),
            Self::NotFound { what } => write!(f, "找不到{what}"),
            Self::Conflict { reason } => f.write_str(reason),
            Self::Ambiguous { ids, total } => write!(
                f,
                "有多个候选匹配，无法确定是哪一个：共 {total} 个匹配，列出前 {} 个（ID：{}）",
                ids.len(),
                ids.join("、")
            ),
            Self::Denied { error_class } => write!(f, "操作被策略拒绝（{error_class}）"),
            Self::Integrity { reason } => write!(f, "项目库里的记录不符合预期：{reason}"),
        }
    }
}

impl std::error::Error for IngestError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Db(err) => Some(err),
            Self::Sql(err) => Some(err),
            Self::Audit(err) => Some(err),
            Self::Vault(err) => Some(err),
            Self::Id(err) => Some(err),
            _ => None,
        }
    }
}

impl OpError for IngestError {
    fn error_class(&self) -> &'static str {
        self.class()
    }

    /// 被策略拒绝的错误在审计里记 `denied`；其余记 `failure`。
    fn outcome(&self) -> Outcome {
        match self {
            Self::Denied { .. } => Outcome::Denied,
            _ => Outcome::Failure,
        }
    }
}

impl From<DbError> for IngestError {
    fn from(err: DbError) -> Self {
        Self::Db(err)
    }
}

impl From<SqlError> for IngestError {
    fn from(err: SqlError) -> Self {
        Self::Sql(err)
    }
}

impl From<VaultError> for IngestError {
    fn from(err: VaultError) -> Self {
        Self::Vault(err)
    }
}

impl From<IdError> for IngestError {
    fn from(err: IdError) -> Self {
        Self::Id(err)
    }
}

/// 写入口的失败转回导入错误：业务错误原样返回，审计与数据库层失败各归其类。
impl From<WriteError<IngestError>> for IngestError {
    fn from(err: WriteError<IngestError>) -> Self {
        match err {
            WriteError::Op(op) | WriteError::OpAndAudit { op, .. } => op,
            WriteError::Audit(audit) => Self::Audit(audit),
            WriteError::Db(db) => Self::Db(db),
        }
    }
}
