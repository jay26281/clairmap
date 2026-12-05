//! 随手记的错误类型。
//!
//! 变体不含路径与名称类型，`Display` 与 `Debug` 只含类别与写死的说明：笔记正文、来源说明与资料里的名称不进错误信息、日志与审计
//! （红线 1、SEC-006、LOG-004）。底层错误（数据库、对象存储）原样包着。测试 `log_004_error_types_hold_no_paths` 扫描源码守住这一点。

use std::fmt;

use super::NOTE_MAX_BYTES;
use crate::infra::db::{AuditError, DbError, OpError, SqlError, WriteError};
use crate::infra::ids::IdError;
use crate::modules::ingest::IngestError;
use clairmap_contracts::audit::Outcome;

/// 添加笔记失败。
///
/// 命令层的错误码：`Empty`、`TooLarge`、`InvalidSource` 是输入不合规，映射 `USAGE`；`Ingest` 里的各类原样按导入模块的映射
/// （对象存储与数据库问题、完整性问题等）；其余是数据库层失败。
#[derive(Debug)]
pub(crate) enum NoteError {
    /// 正文为空，或没有任何可见字符（只有空白、控制字符与零宽、双向控制、BOM 等格式字符）。
    Empty,
    /// 正文超过 [`NOTE_MAX_BYTES`]。
    TooLarge,
    /// 来源说明不合规（超长或含控制字符）。`reason` 是写死的说明，不回显输入。
    InvalidSource { reason: &'static str },
    /// 内容记录失败：对象存储、文档与出处的写入（`modules::ingest`）。
    Ingest(IngestError),
    /// 项目库层失败（打开、事务）。
    Db(DbError),
    /// 项目库上的 SQL 失败。
    Sql(SqlError),
    /// 审计写入失败：整个操作视为失败，笔记没有生效（LOG-003）。
    Audit(AuditError),
    /// 生成 ID 失败（随机数不可用）。
    Id(IdError),
    /// 库里的记录自相矛盾（例如内容记录的返回值不自洽）。`reason` 是写死的说明。
    Integrity { reason: &'static str },
}

impl NoteError {
    /// 失败事件用的错误类别（只含小写字母、数字与下划线）。
    pub(crate) fn class(&self) -> &'static str {
        match self {
            Self::Empty => "empty_note",
            Self::TooLarge => "note_too_large",
            Self::InvalidSource { .. } => "invalid_source",
            Self::Ingest(err) => err.class(),
            Self::Db(DbError::Busy { .. }) => "db_busy",
            Self::Db(_) => "db_error",
            Self::Sql(err) => err.error_class(),
            Self::Audit(_) => "audit_error",
            Self::Id(_) => "id_error",
            Self::Integrity { .. } => "integrity",
        }
    }

    /// 是否是输入不合规（命令层映射为 `USAGE`）：正文为空、超限或来源说明不合规。
    pub(crate) fn is_usage(&self) -> bool {
        matches!(
            self,
            Self::Empty | Self::TooLarge | Self::InvalidSource { .. }
        )
    }
}

impl fmt::Display for NoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("笔记内容为空（没有任何可见字符）"),
            Self::TooLarge => write!(
                f,
                "笔记超过 {} MiB 的上限；较大的文本请先存成文件再用 import 导入",
                NOTE_MAX_BYTES / (1024 * 1024)
            ),
            Self::InvalidSource { reason } => f.write_str(reason),
            Self::Ingest(err) => write!(f, "{err}"),
            Self::Db(err) => write!(f, "{err}"),
            Self::Sql(err) => write!(f, "项目库操作失败：{err}"),
            Self::Audit(err) => write!(f, "{err}；笔记未保存"),
            Self::Id(err) => write!(f, "{err}"),
            Self::Integrity { reason } => write!(f, "项目库里的记录不符合预期：{reason}"),
        }
    }
}

impl std::error::Error for NoteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Ingest(err) => Some(err),
            Self::Db(err) => Some(err),
            Self::Sql(err) => Some(err),
            Self::Audit(err) => Some(err),
            Self::Id(err) => Some(err),
            _ => None,
        }
    }
}

impl OpError for NoteError {
    fn error_class(&self) -> &'static str {
        self.class()
    }

    /// 被拒绝的导入内容记录（策略拒绝）沿用导入模块的结果；其余记 `failure`。
    fn outcome(&self) -> Outcome {
        match self {
            Self::Ingest(err) => err.outcome(),
            _ => Outcome::Failure,
        }
    }
}

impl From<IngestError> for NoteError {
    fn from(err: IngestError) -> Self {
        Self::Ingest(err)
    }
}

impl From<DbError> for NoteError {
    fn from(err: DbError) -> Self {
        Self::Db(err)
    }
}

impl From<SqlError> for NoteError {
    fn from(err: SqlError) -> Self {
        Self::Sql(err)
    }
}

impl From<IdError> for NoteError {
    fn from(err: IdError) -> Self {
        Self::Id(err)
    }
}

/// 写入口的失败转回笔记错误：业务错误原样返回，审计与数据库层失败各归其类。
impl From<WriteError<NoteError>> for NoteError {
    fn from(err: WriteError<NoteError>) -> Self {
        match err {
            WriteError::Op(op) | WriteError::OpAndAudit { op, .. } => op,
            WriteError::Audit(audit) => Self::Audit(audit),
            WriteError::Db(db) => Self::Db(db),
        }
    }
}
