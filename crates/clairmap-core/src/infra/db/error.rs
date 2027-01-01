//! 数据库层的错误类型。
//!
//! 所有错误的 `Display` 与 `Debug` 只含路径、类别、模块键、版本号与 SQLite 的约束名（表名与列名），
//! 不含密钥、明文内容或 SQL 参数值（SEC-006、LOG-004）。

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use clairmap_contracts::audit::Outcome;

use super::detail::DetailError;
use crate::infra::hlc::HlcError;
use crate::infra::ids::IdError;

/// SQL 错误的粗分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SqlErrorKind {
    /// 约束冲突：唯一、非空、检查、外键，以及触发器用 `RAISE` 拒绝的写入。
    Constraint,
    /// 库被另一个连接锁住，等待超时；或几十次都没抢到开事务的锁（`SQLITE_PROTOCOL`）。
    Busy,
    /// 在只读连接上写入。
    ReadOnly,
    /// `query_row` 期望一行却没有结果。
    NoRows,
    /// 语句通过 INDEXED BY 指定的索引不存在。
    MissingIndex,
    /// 被本层拒绝的用法：事务控制、DDL、PRAGMA、多条语句、参数个数不符等。
    Misuse,
    /// 读回的内容不合契约，见 [`SqlError::row_shape`]：错误里的数字是列号，不是 SQLite 结果码。
    Shape,
    /// 其他。
    Other,
}

/// 一次 SQL 执行的失败。
///
/// 只有约束冲突会带上 SQLite 的说明文本（形如 `UNIQUE constraint failed: prj_registry.id`，
/// 只含表名、列名或触发器里写死的文字，不含行内容）；其余错误只给出分类与结果码，
/// 因为 SQLite 对语法错误的说明可能引用 SQL 文本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SqlError {
    kind: SqlErrorKind,
    code: i32,
    message: Option<String>,
}

/// 约束说明的最大长度。
const MESSAGE_LIMIT: usize = 200;

/// 连接上的授权回调拒绝了一条语句（事务控制、ATTACH、PRAGMA、DDL 等，见 `authorizer.rs`）。
const AUTHORIZER_DENIED: &str = "语句被数据库层的授权规则拒绝";

impl SqlError {
    /// 读回的一列不合契约（库被改过或程序有缺陷）：业务模块在读取的映射里报它，只带列号，不带行内容；
    /// 命令层按完整性或内部错误处理。
    pub(crate) fn row_shape(column: usize) -> Self {
        Self {
            kind: SqlErrorKind::Shape,
            code: i32::try_from(column).unwrap_or(i32::MAX),
            message: None,
        }
    }

    /// 查询途中要另读的文件（客户端记录、对象）没读成：按原因说，不是库里的记录对不上。
    pub(crate) fn reading_file(kind: io::ErrorKind) -> Self {
        use rusqlite::ffi;
        let code = match kind {
            io::ErrorKind::ResourceBusy => ffi::SQLITE_BUSY,
            io::ErrorKind::StorageFull => ffi::SQLITE_FULL,
            io::ErrorKind::FileTooLarge => ffi::SQLITE_TOOBIG,
            io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied => ffi::SQLITE_CANTOPEN,
            _ => ffi::SQLITE_IOERR,
        };
        rusqlite::Error::SqliteFailure(ffi::Error::new(code), None).into()
    }

    #[allow(
        dead_code,
        reason = "切片 5 第 0 步冻结的接口，还没有接入；第一波的各轨道接入时去掉"
    )]
    /// 接口已冻结、实现还没有接上（切片 5 第 0 步的占位）：按本层拒绝的用法报，`what` 是写死的文字（说明是哪一项）。
    pub(crate) fn not_implemented(what: &'static str) -> Self {
        Self {
            kind: SqlErrorKind::Misuse,
            code: 0,
            message: Some(what.to_string()),
        }
    }

    /// 调用方自己拒绝的输入（业务模块用，例如游标无法解析）。`reason` 必须是写死的文字，不含被拒绝的值。
    #[allow(
        dead_code,
        reason = "切片 8：s8-a4 登记命令、s8-b4 接入分类前没有模块外的调用方"
    )]
    pub(crate) fn invalid_input(reason: &'static str) -> Self {
        Self {
            kind: SqlErrorKind::Misuse,
            code: 0,
            message: Some(reason.to_string()),
        }
    }

    /// 本层自己拒绝的用法。`reason` 必须是写死的文字。
    pub(super) fn misuse(reason: &'static str) -> Self {
        Self {
            kind: SqlErrorKind::Misuse,
            code: 0,
            message: Some(reason.to_string()),
        }
    }

    /// 测试：语句用错了，没有碰到库里的内容。
    #[cfg(test)]
    pub(crate) fn misused_for_tests() -> Self {
        rusqlite::Error::InvalidQuery.into()
    }

    /// 错误分类。
    pub(crate) fn kind(&self) -> SqlErrorKind {
        self.kind
    }

    /// 是否因 SQLite 数据库或卷空间不足而失败。
    pub(crate) fn is_disk_full(&self) -> bool {
        self.kind == SqlErrorKind::Other && (self.code & 0xff) == rusqlite::ffi::SQLITE_FULL
    }

    /// `conn` 上一条语句没成。
    ///
    /// 解不开一页之后，SQLCipher 把那个连接记成出错，它从此写不了，再写报“只读”或“内存不足”：那是库坏了，
    /// 不是权限或内存的事。连接自己记着，问一句就知道，先前那次坏页报给了谁、有没有被吞掉都一样。
    pub(super) fn on(conn: &rusqlite::Connection, error: rusqlite::Error) -> Self {
        use rusqlite::ffi;
        let error = Self::from(error);
        let refused = matches!(
            error.sqlite_code() & 0xff,
            ffi::SQLITE_READONLY | ffi::SQLITE_NOMEM
        );
        if refused && super::open::met_damaged_page(conn) {
            return Self {
                kind: SqlErrorKind::Other,
                code: ffi::SQLITE_CORRUPT,
                message: None,
            };
        }
        error
    }

    /// SQLite 的结果码；读回的内容不合契约时没有，那个数字是列号，会和结果码撞上。
    fn sqlite_code(&self) -> i32 {
        if self.kind == SqlErrorKind::Shape {
            rusqlite::ffi::SQLITE_OK
        } else {
            self.code
        }
    }

    /// 权限、空间、介质或内存的问题，给出写死的原因；不说明库坏了。
    pub(crate) fn environment(&self) -> Option<&'static str> {
        environment_reason(self.sqlite_code())
    }

    /// 语句要的表、列、索引或那一行不在，读回的内容不合契约，或读到坏页：是库和记录的版本对不上。
    pub(crate) fn is_structural_damage(&self) -> bool {
        matches!(self.kind, SqlErrorKind::Shape | SqlErrorKind::NoRows)
            || self.is_integrity()
            || self.code == rusqlite::ffi::SQLITE_ERROR
    }

    /// 是否超出 SQLite 对单个值或结果行的上限。
    pub(crate) fn is_too_large(&self) -> bool {
        self.sqlite_code() & 0xff == rusqlite::ffi::SQLITE_TOOBIG
    }

    /// 是否为数据库页损坏、验密失败，或文件被截断。
    pub(crate) fn is_integrity(&self) -> bool {
        use rusqlite::ffi;
        let code = self.sqlite_code();
        code == ffi::SQLITE_IOERR_SHORT_READ
            || matches!(code & 0xff, ffi::SQLITE_CORRUPT | ffi::SQLITE_NOTADB)
    }

    /// 是否为约束冲突（含触发器拒绝）。
    // 只有测试使用
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_constraint(&self) -> bool {
        self.kind == SqlErrorKind::Constraint
    }

    /// 约束说明或拒绝原因；其他错误为 `None`。
    pub(crate) fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }
}

impl From<rusqlite::Error> for SqlError {
    fn from(err: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode;
        match err {
            rusqlite::Error::SqliteFailure(failure, _)
            | rusqlite::Error::SqlInputError { error: failure, .. }
                if failure.code == ErrorCode::AuthorizationForStatementDenied =>
            {
                Self {
                    kind: SqlErrorKind::Misuse,
                    code: failure.extended_code,
                    message: Some(AUTHORIZER_DENIED.to_string()),
                }
            }
            // SQLite 用通用的 SQLITE_ERROR 报缺失索引。只识别类别，不保留原始说明或名称。
            rusqlite::Error::SqlInputError { error, msg, .. }
            | rusqlite::Error::SqliteFailure(error, Some(msg))
                if error.extended_code == rusqlite::ffi::SQLITE_ERROR
                    && msg.starts_with("no such index: ") =>
            {
                Self {
                    kind: SqlErrorKind::MissingIndex,
                    code: error.extended_code,
                    message: None,
                }
            }
            rusqlite::Error::SqliteFailure(failure, message) => {
                let kind = match failure.code {
                    ErrorCode::ConstraintViolation => SqlErrorKind::Constraint,
                    ErrorCode::DatabaseBusy
                    | ErrorCode::DatabaseLocked
                    | ErrorCode::FileLockingProtocolFailed => SqlErrorKind::Busy,
                    ErrorCode::ReadOnly => SqlErrorKind::ReadOnly,
                    _ => SqlErrorKind::Other,
                };
                let message = if kind == SqlErrorKind::Constraint {
                    message.map(|text| text.chars().take(MESSAGE_LIMIT).collect())
                } else {
                    None
                };
                Self {
                    kind,
                    code: failure.extended_code,
                    message,
                }
            }
            rusqlite::Error::SqlInputError { error, .. } => Self {
                kind: SqlErrorKind::Other,
                code: error.extended_code,
                message: None,
            },
            rusqlite::Error::QueryReturnedNoRows => Self {
                kind: SqlErrorKind::NoRows,
                code: 0,
                message: None,
            },
            rusqlite::Error::MultipleStatement => Self::misuse("一次只能执行一条语句"),
            rusqlite::Error::InvalidParameterCount(..) => Self::misuse("参数个数与语句不符"),
            rusqlite::Error::ExecuteReturnedResults => Self::misuse("execute 不能用于返回行的语句"),
            // 读回的列类型、编码或数值范围不对。
            rusqlite::Error::FromSqlConversionFailure(..)
            | rusqlite::Error::InvalidColumnType(..)
            | rusqlite::Error::Utf8Error(..)
            | rusqlite::Error::IntegralValueOutOfRange(..) => Self::row_shape(0),
            // 其余是用法不对，和库里的内容无关。
            _ => Self {
                kind: SqlErrorKind::Other,
                code: 0,
                message: None,
            },
        }
    }
}

/// 库文件只读，或没有写它的权限。
pub(super) const READ_ONLY: &str = "没有写入权限，或所在介质是只读的";

/// 结果码属于权限、空间、介质或内存的问题时，给出写死的原因；这些都不说明库坏了。打开时与查询途中都按这一份分。
fn environment_reason(code: i32) -> Option<&'static str> {
    use rusqlite::ffi;
    match code & 0xff {
        // 文件比一页还短：被截断的库，与损坏同类。
        _ if code == ffi::SQLITE_IOERR_SHORT_READ => None,
        ffi::SQLITE_IOERR => Some("磁盘读写出错"),
        ffi::SQLITE_FULL => Some("磁盘已满"),
        ffi::SQLITE_READONLY | ffi::SQLITE_PERM => Some(READ_ONLY),
        ffi::SQLITE_CANTOPEN => Some("无法打开要读写的文件，路径或权限不对"),
        ffi::SQLITE_NOMEM => Some("内存不足"),
        _ => None,
    }
}

impl fmt::Display for SqlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.kind {
            SqlErrorKind::Constraint => "约束冲突",
            SqlErrorKind::Busy => "数据库忙，等待超时",
            SqlErrorKind::ReadOnly => "只读连接不能写入",
            SqlErrorKind::NoRows => "查询没有返回行",
            SqlErrorKind::MissingIndex => "缺少语句要用的索引",
            SqlErrorKind::Misuse => "不允许的用法",
            SqlErrorKind::Shape => "读回的记录不合格式",
            SqlErrorKind::Other if self.is_integrity() => "库文件里有读不出的页",
            SqlErrorKind::Other => self.environment().unwrap_or("数据库操作失败"),
        };
        match &self.message {
            Some(message) => write!(f, "{what}：{message}（代码 {}）", self.code),
            None => write!(f, "{what}（代码 {}）", self.code),
        }
    }
}

impl std::error::Error for SqlError {}

/// 审计写入失败（LOG-003）：出现它就意味着相应操作整体失败。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AuditError {
    /// 审计表的 SQL 失败（含触发器拒绝）。
    Sql(SqlError),
    /// `detail` 或 `target` 不合规（可能含名称或明文）。
    Detail(DetailError),
    /// 事件规范化或哈希失败；文字是写死的原因。
    Encode(&'static str),
    /// 审计链的存储结构不可用（没有建表、链头缺失）；文字是写死的原因。
    Unavailable(&'static str),
    /// 取不到随机数，无法生成事件 ID。
    Id(IdError),
}

impl fmt::Display for AuditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sql(err) => write!(f, "审计事件写入失败：{err}"),
            Self::Detail(err) => write!(f, "审计事件内容不合规：{err}"),
            Self::Encode(reason) => write!(f, "审计事件无法规范化：{reason}"),
            Self::Unavailable(reason) => write!(f, "审计链不可用：{reason}"),
            Self::Id(err) => write!(f, "审计事件无法生成 ID：{err}"),
        }
    }
}

impl std::error::Error for AuditError {}

impl From<SqlError> for AuditError {
    fn from(err: SqlError) -> Self {
        Self::Sql(err)
    }
}

impl From<DetailError> for AuditError {
    fn from(err: DetailError) -> Self {
        Self::Detail(err)
    }
}

impl From<IdError> for AuditError {
    fn from(err: IdError) -> Self {
        Self::Id(err)
    }
}

/// 迁移失败（ADR-0027 第 9 条）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MigrationError {
    /// 库里该模块的版本高于本程序所知，请升级程序。
    TooNew {
        module: String,
        db_version: u32,
        known_version: u32,
    },
    /// 库里有本程序不认识的模块。
    UnknownModule { module: String },
    /// 库里该有的记录、表或索引缺了，和版本记录对不上：不当成新库，也不往上迁移。`missing` 只含程序自己的名字。
    Incomplete { missing: String },
    /// 早就建好的库里什么都没有：文件没了、被清空、截短，或只剩一个空壳。不当成新库从头建。
    Empty,
    /// 已应用的迁移与程序内嵌的内容不一致（已发布的迁移被改动）。
    ChecksumMismatch { module: String, version: u32 },
    /// 迁移步骤执行失败，该步骤已回滚。
    StepFailed {
        module: String,
        version: u32,
        source: SqlError,
    },
    /// 程序内的迁移定义不合法（版本不连续、模块键不合规等）；文字是写死的原因。
    InvalidDefinition {
        module: String,
        reason: &'static str,
    },
    /// 全部迁移执行完后审计链仍不可用：没有提供审计模块的迁移。
    AuditNotInitialized,
}

/// 把库里读出的文本净化后再放进错误信息：只留安全字符，最长 32 个。
pub(super) fn sanitize_for_error(text: &str) -> String {
    text.chars()
        .take(32)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '?'
            }
        })
        .collect()
}

impl fmt::Display for MigrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooNew {
                module,
                db_version,
                known_version,
            } => write!(
                f,
                "数据库中模块 {module} 的版本 {db_version} 高于本程序支持的 {known_version}，请升级程序"
            ),
            Self::UnknownModule { module } => {
                write!(f, "数据库中有本程序不认识的模块 {module}，请升级程序")
            }
            Self::Incomplete { missing } => {
                write!(f, "数据库不完整：缺{missing}，和版本记录对不上")
            }
            Self::Empty => {
                f.write_str("数据库是空的，原来的内容没有了：文件被清空、截短，或没有拷全")
            }
            Self::ChecksumMismatch { module, version } => write!(
                f,
                "模块 {module} 的迁移 v{version} 与数据库中记录的校验和不一致，已发布的迁移不得修改"
            ),
            Self::StepFailed {
                module,
                version,
                source,
            } => write!(f, "模块 {module} 的迁移 v{version} 执行失败：{source}"),
            Self::InvalidDefinition { module, reason } => {
                write!(f, "模块 {module} 的迁移定义不合法：{reason}")
            }
            Self::AuditNotInitialized => {
                f.write_str("迁移完成后审计链仍不可用：缺少审计模块的迁移")
            }
        }
    }
}

impl std::error::Error for MigrationError {}

/// 打开、读取与管理数据库时的错误。
#[derive(Debug)]
pub(crate) enum DbError {
    /// 打不开：密钥不对、文件被破坏、不是本程序创建的加密库，或加密参数不满足要求。
    /// 密钥错与文件坏一律归到这一类，不说明是哪一种（SEC-005）。
    Integrity { path: PathBuf },
    /// 无法打开或创建数据库文件（路径、权限）。
    CannotOpen { path: PathBuf },
    /// 打开序列中的引擎错误，不是库文件损坏或密钥不匹配。`stage` 是写死的步骤说明。
    OpenEngine {
        path: PathBuf,
        stage: &'static str,
        code: Option<i32>,
    },
    /// 数据库被另一个进程或连接占用，等待超时：暂时的，稍后重试或关闭占用它的程序（备份、杀毒软件等）。
    Busy {
        #[allow(dead_code, reason = "保留给调试与测试，不显示在超时提示里")]
        path: PathBuf,
    },
    /// 等待另一个打开者完成独占升级，本次尚未动库。
    UpgradeWait { cancelled: bool },
    /// 升级锁路径不是普通文件。
    InvalidUpgradeLock { path: PathBuf },
    /// 项目升级锁文件的存储错误，保留操作系统原因。
    UpgradeLockStorage { path: PathBuf, source: io::Error },
    /// 存储层失败：磁盘读写错误、磁盘已满、介质只读、无法启用 WAL。`reason` 是写死的文字。
    Storage { path: PathBuf, reason: &'static str },
    /// 长操作的登记已不存在：它已被另一个进程当作崩溃恢复并记了失败事件，本次收尾没有记账。
    OpNotOpen,
    /// 互斥的长操作（[`OpSpec::exclusive`](super::OpSpec::exclusive)）开始失败：同一动作、同一对象上已有存活的长操作
    /// （可能在另一个进程里）。没有登记、没有开始；失败事件的 `error_class` 为 `op_conflict`。
    OpConflict,
    /// 链接的不是 SQLCipher，库不会被加密，拒绝继续。
    CipherUnavailable,
    /// SQLite 版本低于 3.37，不支持 STRICT 表。
    SqliteTooOld { found: String },
    /// 库的类别或项目与打开参数不符（例如用项目库的路径打开了全局库）。
    WrongDatabase { path: PathBuf },
    /// 迁移失败。
    Migration(MigrationError),
    /// 升级前的备份没有留成，升级因此没有开始。`needed` 是备份大约要占的字节数。
    BackupFailed {
        resuming: bool,
        dir: PathBuf,
        needed: u64,
        source: io::Error,
    },
    /// SQL 失败。
    Sql(SqlError),
    /// 审计写入失败。
    Audit(AuditError),
    /// HLC 失败。
    Hlc(HlcError),
    /// 取不到随机数。
    Id(IdError),
    /// 打开参数不合法；文字是写死的原因。
    InvalidOptions(&'static str),
    /// 文件操作失败（备份、操作锁文件）。
    Io { path: PathBuf, source: io::Error },
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Integrity { path } => write!(
                f,
                "无法打开数据库 {}：完整性检查失败（密钥不匹配或文件已损坏）",
                path.display()
            ),
            Self::CannotOpen { path } => {
                write!(f, "无法打开或创建数据库文件 {}", path.display())
            }
            Self::OpenEngine { path, stage, code } => {
                write!(f, "无法打开数据库 {}：{stage}", path.display())?;
                if let Some(code) = code {
                    write!(f, "（SQLite 结果码 {code}）")?;
                }
                Ok(())
            }
            Self::Busy { .. } => f.write_str("数据库正忙，等待超时，请稍后重试。"),
            Self::UpgradeWait { cancelled: true } => f.write_str("已取消等待项目升级"),
            Self::UpgradeWait { cancelled: false } => {
                f.write_str("另一个 clairmap 正在升级这个项目，等它做完再开")
            }
            Self::InvalidUpgradeLock { path } => {
                write!(f, "升级锁文件不对，请删掉 {} 再开", path.display())
            }
            Self::UpgradeLockStorage { path, source } => {
                write!(f, "项目升级锁 {} 读写失败：{source}", path.display())
            }
            Self::Storage { path, reason } => {
                write!(f, "数据库 {} 所在的存储不可用：{reason}", path.display())
            }
            Self::OpNotOpen => f.write_str(
                "长操作的登记已不存在（可能已被另一个进程当作崩溃恢复），本次收尾没有记账",
            ),
            Self::OpConflict => f.write_str(
                "同一对象上已有长操作在运行（可能在另一个进程里）：请等它结束，或确认它已退出后重试",
            ),
            Self::CipherUnavailable => {
                f.write_str("链接的 SQLite 不带 SQLCipher，拒绝创建未加密的数据库")
            }
            Self::SqliteTooOld { found } => {
                write!(f, "SQLite 版本 {found} 低于要求的 3.37（STRICT 表）")
            }
            Self::WrongDatabase { path } => {
                write!(f, "数据库 {} 的类别或项目与打开参数不符", path.display())
            }
            Self::Migration(err) => write!(f, "{err}"),
            Self::BackupFailed { dir, source, .. } => {
                write!(f, "升级前的备份没有留成（{}）：{source}", dir.display())
            }
            Self::Sql(err) => write!(f, "{err}"),
            Self::Audit(err) => write!(f, "{err}"),
            Self::Hlc(err) => write!(f, "{err}"),
            Self::Id(err) => write!(f, "{err}"),
            Self::InvalidOptions(reason) => write!(f, "数据库打开参数不合法：{reason}"),
            Self::Io { path, source } => write!(f, "文件操作失败 {}：{source}", path.display()),
        }
    }
}

impl std::error::Error for DbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Migration(err) => Some(err),
            Self::Sql(err) => Some(err),
            Self::Audit(err) => Some(err),
            Self::Hlc(err) => Some(err),
            Self::Id(err) => Some(err),
            Self::Io { source, .. } | Self::UpgradeLockStorage { source, .. } => Some(source),
            _ => None,
        }
    }
}

impl From<SqlError> for DbError {
    fn from(err: SqlError) -> Self {
        Self::Sql(err)
    }
}

impl From<AuditError> for DbError {
    fn from(err: AuditError) -> Self {
        Self::Audit(err)
    }
}

impl From<MigrationError> for DbError {
    fn from(err: MigrationError) -> Self {
        Self::Migration(err)
    }
}

impl From<HlcError> for DbError {
    fn from(err: HlcError) -> Self {
        Self::Hlc(err)
    }
}

impl From<IdError> for DbError {
    fn from(err: IdError) -> Self {
        Self::Id(err)
    }
}

/// 打开库时遇到、但不影响使用的问题（DB-09）：记下来供调用方报告，不让 `Db::open` 整体失败。
/// 只含路径与写死的类别，不含内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DbWarning {
    /// 问题的类别。
    pub(crate) kind: DbWarningKind,
    /// 相关的文件。
    pub(crate) path: PathBuf,
}

/// [`DbWarning`] 的类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DbWarningKind {
    /// 长操作的锁文件读不了（权限、被占用）：无法判断那个操作是否还在运行，跳过它，下次打开时再试。
    OpLockUnreadable,
    /// 没有对应登记、也没有人持有的孤儿锁文件删不掉。
    OrphanLockNotRemoved,
}

impl fmt::Display for DbWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.kind {
            DbWarningKind::OpLockUnreadable => "无法读取长操作的锁文件，已跳过对应操作的恢复",
            DbWarningKind::OrphanLockNotRemoved => "无法删除遗留的长操作锁文件",
        };
        write!(f, "{what}：{}", self.path.display())
    }
}

impl DbError {
    /// 提取 SQLite 返回的原始结果码；不读取可能含 SQL 或密钥的消息。
    pub(super) fn sqlite_failure(err: &rusqlite::Error) -> Option<rusqlite::ffi::Error> {
        match err {
            rusqlite::Error::SqliteFailure(failure, _)
            | rusqlite::Error::SqlInputError { error: failure, .. } => Some(*failure),
            _ => None,
        }
    }

    /// 把打开库时 SQLite 的失败映射成用户能据以行动的类别（DB-06）。
    ///
    /// SQLCipher 对“密钥错”与“文件坏”共用的结果（`NOTADB`、`CORRUPT`，以及页被截断的短读）归为
    /// [`DbError::Integrity`]，不区分是哪一种；占用、磁盘、权限与授权规则拒绝不归这一类。
    /// 没见过的失败仍保守地归为 `Integrity`。错误只含路径、固定文字与可用的结果码，不含密钥与 SQL。
    pub(super) fn from_open_failure(err: &rusqlite::Error, path: &Path) -> Self {
        use rusqlite::ErrorCode;
        let path = path.to_path_buf();
        let Some(failure) = Self::sqlite_failure(err) else {
            return Self::Integrity { path };
        };
        match failure.code {
            ErrorCode::DatabaseBusy
            | ErrorCode::DatabaseLocked
            | ErrorCode::FileLockingProtocolFailed => Self::Busy { path },
            ErrorCode::CannotOpen => Self::CannotOpen { path },
            ErrorCode::AuthorizationForStatementDenied => Self::OpenEngine {
                path,
                stage: AUTHORIZER_DENIED,
                code: Some(failure.extended_code),
            },
            _ => match environment_reason(failure.extended_code) {
                Some(reason) => Self::Storage { path, reason },
                None => Self::Integrity { path },
            },
        }
    }

    /// 打不开、读写不了，问题在权限、空间、介质或内存：给出写死的原因，不带路径。不说明库坏了。
    pub(crate) fn environment(&self) -> Option<&'static str> {
        match self {
            Self::CannotOpen { .. } => environment_reason(rusqlite::ffi::SQLITE_CANTOPEN),
            Self::Storage { reason, .. } => Some(*reason),
            Self::Sql(error) => error.environment(),
            _ => None,
        }
    }
}

/// 测试：六种环境问题（连同要说出的原因）与真坏（坏页、验密失败、被截断）的 SQLite 结果码，以及由它们造出的失败。
#[cfg(test)]
pub(crate) mod failures_for_tests {
    use rusqlite::ffi;

    use super::{DbError, Path, SqlError};

    pub(crate) const ENVIRONMENT: [(i32, &str); 6] = [
        (ffi::SQLITE_PERM, "没有写入权限"),
        (ffi::SQLITE_READONLY_DIRECTORY, "只读"),
        (ffi::SQLITE_FULL, "磁盘已满"),
        (ffi::SQLITE_CANTOPEN, "无法打开"),
        (ffi::SQLITE_IOERR_WRITE, "磁盘读写出错"),
        (ffi::SQLITE_NOMEM, "内存不足"),
    ];
    pub(crate) const DAMAGE: [i32; 3] = [
        ffi::SQLITE_CORRUPT,
        ffi::SQLITE_NOTADB,
        ffi::SQLITE_IOERR_SHORT_READ,
    ];
    /// 抢锁没抢到：正忙，既不是环境问题，也不是坏了。
    pub(crate) const LOST_LOCK: i32 = ffi::SQLITE_PROTOCOL;

    fn failure(code: i32) -> rusqlite::Error {
        rusqlite::Error::SqliteFailure(ffi::Error::new(code), None)
    }

    /// 查询途中的失败。
    pub(crate) fn query(code: i32) -> SqlError {
        failure(code).into()
    }

    /// 打开时的失败。
    pub(crate) fn open(code: i32) -> DbError {
        DbError::from_open_failure(&failure(code), Path::new("D:/虚构/project.db"))
    }
}

/// 业务闭包的错误要说明它在审计里算哪种结果（LOG-001）。
///
/// 默认是 `failure`；被策略拒绝的错误（默认项目不可删除、权限不足等）覆盖 [`OpError::outcome`] 返回 `denied`。
/// `error_class` 写进失败事件的 `detail.error_class`，必须是写死的短标识，不得含名称或内容。
pub(crate) trait OpError {
    /// 失败事件的结果。
    fn outcome(&self) -> Outcome {
        Outcome::Failure
    }

    /// 失败事件的错误类别，只含字母、数字与下划线。
    fn error_class(&self) -> &'static str;
}

impl OpError for SqlError {
    fn error_class(&self) -> &'static str {
        match self.kind {
            SqlErrorKind::Constraint => "sql_constraint",
            SqlErrorKind::Busy => "sql_busy",
            SqlErrorKind::ReadOnly => "sql_read_only",
            SqlErrorKind::NoRows => "sql_no_rows",
            SqlErrorKind::Misuse => "sql_misuse",
            SqlErrorKind::Other | SqlErrorKind::Shape | SqlErrorKind::MissingIndex => "sql_error",
        }
    }
}

impl OpError for DbError {
    fn error_class(&self) -> &'static str {
        "db_error"
    }
}

impl OpError for AuditError {
    fn error_class(&self) -> &'static str {
        "audit_error"
    }
}

impl OpError for MigrationError {
    fn error_class(&self) -> &'static str {
        "migration_error"
    }
}

impl OpError for std::convert::Infallible {
    fn error_class(&self) -> &'static str {
        match *self {}
    }
}

/// [`Db::write`](super::Db::write) 与长操作写事务的失败。
#[derive(Debug)]
pub(crate) enum WriteError<E> {
    /// 业务闭包返回的错误：业务写入已回滚，失败事件已记账。
    Op(E),
    /// 审计写入失败：整个操作视为失败，业务写入已回滚（LOG-003）。
    Audit(AuditError),
    /// 业务闭包已失败，而记录失败事件时审计写入也失败：两个原因都保留，业务写入已回滚。
    OpAndAudit { op: E, audit: AuditError },
    /// 数据库层失败（开始事务、取 HLC、提交）：业务写入没有生效。
    Db(DbError),
}

impl<E: fmt::Display> fmt::Display for WriteError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Op(err) => write!(f, "{err}"),
            Self::Audit(err) => write!(f, "{err}；操作未生效"),
            Self::OpAndAudit { op, audit } => write!(f, "{op}；同时 {audit}"),
            Self::Db(err) => write!(f, "{err}"),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for WriteError<E> {}

/// 审计之外的失败统一转成 [`DbError`]，供不关心业务错误的调用方（迁移、长操作收尾）使用。
impl From<WriteError<std::convert::Infallible>> for DbError {
    fn from(err: WriteError<std::convert::Infallible>) -> Self {
        match err {
            WriteError::Op(never) | WriteError::OpAndAudit { op: never, .. } => match never {},
            WriteError::Audit(err) => Self::Audit(err),
            WriteError::Db(err) => err,
        }
    }
}

impl From<WriteError<SqlError>> for DbError {
    fn from(err: WriteError<SqlError>) -> Self {
        match err {
            WriteError::Op(op) | WriteError::OpAndAudit { op, .. } => Self::Sql(op),
            WriteError::Audit(err) => Self::Audit(err),
            WriteError::Db(err) => err,
        }
    }
}

impl From<WriteError<DbError>> for DbError {
    fn from(err: WriteError<DbError>) -> Self {
        match err {
            WriteError::Op(op) | WriteError::OpAndAudit { op, .. } => op,
            WriteError::Audit(err) => Self::Audit(err),
            WriteError::Db(err) => err,
        }
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::ffi;

    use super::*;

    fn failure(code: i32) -> rusqlite::Error {
        rusqlite::Error::SqliteFailure(ffi::Error::new(code), None)
    }

    fn classify(code: i32) -> DbError {
        DbError::from_open_failure(&failure(code), Path::new("some.db"))
    }

    #[test]
    fn sec_005_only_key_or_file_damage_is_reported_as_an_integrity_failure() {
        // SQLCipher 对“密钥错”与“文件坏”返回同一个结果码，两者不区分
        for code in [
            ffi::SQLITE_NOTADB,
            ffi::SQLITE_CORRUPT,
            ffi::SQLITE_IOERR_SHORT_READ,
        ] {
            assert!(
                matches!(classify(code), DbError::Integrity { .. }),
                "{code}"
            );
        }
        // 没见过的失败保守地归为完整性错误；不是 SQLite 返回的错误也一样
        assert!(matches!(
            classify(ffi::SQLITE_INTERNAL),
            DbError::Integrity { .. }
        ));
        let other =
            DbError::from_open_failure(&rusqlite::Error::InvalidQuery, Path::new("some.db"));
        assert!(matches!(other, DbError::Integrity { .. }));
    }

    #[test]
    fn sec_005_busy_io_and_permission_problems_are_not_reported_as_integrity_failures() {
        // DB-06：被占用、磁盘与权限问题是暂时的或环境的，不能让用户去换密钥或从备份恢复
        for code in [
            ffi::SQLITE_BUSY,
            ffi::SQLITE_LOCKED,
            ffi::SQLITE_BUSY_RECOVERY,
        ] {
            assert!(matches!(classify(code), DbError::Busy { .. }), "{code}");
        }
        for code in [ffi::SQLITE_CANTOPEN, ffi::SQLITE_CANTOPEN_ISDIR] {
            assert!(
                matches!(classify(code), DbError::CannotOpen { .. }),
                "{code}"
            );
        }
        for (code, reason) in [
            (ffi::SQLITE_IOERR, "磁盘读写出错"),
            (ffi::SQLITE_IOERR_WRITE, "磁盘读写出错"),
            (ffi::SQLITE_FULL, "磁盘已满"),
            (ffi::SQLITE_READONLY, "没有写入权限，或所在介质是只读的"),
            (ffi::SQLITE_PERM, "没有写入权限，或所在介质是只读的"),
            (ffi::SQLITE_NOMEM, "内存不足"),
        ] {
            match classify(code) {
                DbError::Storage { reason: found, .. } => assert_eq!(found, reason, "{code}"),
                other => panic!("{code} 应归为存储问题：{other:?}"),
            }
        }
    }

    #[test]
    fn sec_005_open_authorization_failure_is_not_integrity() {
        let denied = classify(ffi::SQLITE_AUTH);
        assert!(matches!(
            denied,
            DbError::OpenEngine {
                code: Some(ffi::SQLITE_AUTH),
                ..
            }
        ));
        assert_eq!(
            SqlError::from(failure(ffi::SQLITE_AUTH)).kind(),
            SqlErrorKind::Misuse
        );
    }

    #[test]
    fn sec_006_open_failures_carry_only_the_path_and_fixed_text() {
        let path = Path::new("data/global.db");
        for code in [
            ffi::SQLITE_NOTADB,
            ffi::SQLITE_BUSY,
            ffi::SQLITE_CANTOPEN,
            ffi::SQLITE_IOERR,
            ffi::SQLITE_FULL,
            ffi::SQLITE_AUTH,
        ] {
            // SQLite 自己的说明文本（可能含 SQL 或文件内容）不进入错误
            let err = rusqlite::Error::SqliteFailure(
                ffi::Error::new(code),
                Some("PRAGMA key = \"x'00ff'\" 含密钥的说明".to_string()),
            );
            let text = format!("{0} {0:?}", DbError::from_open_failure(&err, path));
            assert!(text.contains("global.db"), "{text}");
            assert!(!text.contains("PRAGMA"), "{text}");
            assert!(!text.contains("00ff"), "{text}");
        }
    }
}
