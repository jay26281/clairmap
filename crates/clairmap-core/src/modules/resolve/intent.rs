//! 人工作业的输入和固定错误；输入只引用来源或已有标识，不携带资料值。

use std::fmt;

use clairmap_contracts::cli::ErrorCode;

use super::split_successor::SplitId;
use crate::infra::db::{AuditError, DbError, MigrationError, OpError, SqlError, SqlErrorKind};

pub(crate) enum EntityIntent {
    Create {
        mention: String,
    },
    Merge {
        a: String,
        b: String,
    },
    Split {
        id: String,
        mentions: Vec<String>,
    },
    CannotLink {
        a: String,
        b: String,
    },
    Confirm {
        id: String,
    },
    Reject {
        id: String,
    },
    AliasAdd {
        id: String,
        mention: String,
    },
    AliasRemove {
        id: String,
        alias: String,
    },
    SelectMention {
        mention: String,
        clear: bool,
        operation: Option<String>,
    },
}

/// 一次人工决定最多冻结多少项：每个成员和每处证据各算一项，都要逐条签进决定。
pub(super) const MAX_DECISION_ITEMS: usize = 2048;
/// 一次人工决定最多牵涉多少份资料。
pub(super) const MAX_DECISION_DOCUMENTS: usize = 64;

/// 对象太大，人工决定做不了；带现在的数量。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DecisionLimit {
    Items(usize),
    Documents(usize),
}

/// 全项目人工决定共用的额度。每次发布和每次决定都要把它们全部重放一遍，所以合起来有上限。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProjectQuota {
    /// 各次决定记下的证据，同一处被记两次算两处。
    Places,
    /// 这些证据的定位片段。
    Parts,
    Decisions,
    Bytes,
}

/// 全项目的人工决定攒满了：以前的已用 `used`，这一次还要加 `adds`。与对象大小无关。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProjectFull {
    pub(crate) quota: ProjectQuota,
    pub(crate) used: usize,
    pub(crate) adds: usize,
    pub(crate) most: usize,
}

impl fmt::Display for ProjectFull {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let unit = match self.quota {
            ProjectQuota::Places => "处证据",
            ProjectQuota::Parts => "个证据片段",
            ProjectQuota::Decisions => "次决定",
            ProjectQuota::Bytes => "字节",
        };
        let Self {
            used, adds, most, ..
        } = *self;
        let left = most.saturating_sub(used);
        write!(
            f,
            "全项目的人工决定攒满了，不是这个对象太大：以前的决定合计已记 {used} {unit}，这次还要加 {adds} {unit}，全项目最多 {most}，所以做不了，重试也一样；没有改动任何数据。"
        )?;
        if left > 0 {
            write!(
                f,
                "还剩 {left} {unit}的余量，要记的不超过它的对象仍能处理；"
            )?;
        } else {
            f.write_str("现在哪个对象都不能再做人工决定；")?;
        }
        f.write_str("目前没有办法腾出余量，撤销以前的决定也要再记一次。已做的决定照常有效，新资料照常进图谱、出风险，风险可以用 finding decide 逐条处置")
    }
}

pub(crate) enum EntityDecisionError {
    Usage,
    NotFound,
    Conflict,
    AlreadyMerged,
    AmbiguousSelection,
    /// 要搬走的提及在登记之后才出现，签过名的登记里没有它。
    UnregisteredEvidence,
    /// 要搬走的提及只是跟着同一格里签过名的提及归到这一方，自己没有搬移记录。
    FollowedEvidence,
    SplitId(SplitId),
    Integrity,
    /// 数量不降下来，重试也做不了。
    OverLimit(DecisionLimit),
    ProjectFull(ProjectFull),
    Budget,
    Sql(SqlError),
    Db(DbError),
}

impl EntityDecisionError {
    pub(crate) fn code(&self) -> ErrorCode {
        match self {
            Self::Usage => ErrorCode::Usage,
            Self::NotFound => ErrorCode::NotFound,
            Self::SplitId(_) => ErrorCode::EntityIdSplit,
            Self::Conflict
            | Self::AlreadyMerged
            | Self::AmbiguousSelection
            | Self::UnregisteredEvidence
            | Self::FollowedEvidence
            | Self::OverLimit(_)
            | Self::ProjectFull(_)
            | Self::Budget => ErrorCode::Conflict,
            Self::Integrity => ErrorCode::Integrity,
            Self::Sql(error) | Self::Db(DbError::Sql(error)) => match error.kind() {
                SqlErrorKind::Busy => ErrorCode::Conflict,
                SqlErrorKind::Constraint => ErrorCode::Integrity,
                _ => ErrorCode::Internal,
            },
            Self::Db(DbError::Busy { .. } | DbError::OpConflict) => ErrorCode::Conflict,
            Self::Db(
                DbError::Integrity { .. }
                | DbError::WrongDatabase { .. }
                | DbError::Migration(MigrationError::ChecksumMismatch { .. })
                | DbError::Audit(AuditError::Unavailable(_)),
            ) => ErrorCode::Integrity,
            Self::Db(_) => ErrorCode::Internal,
        }
    }
}

impl fmt::Display for EntityDecisionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::ProjectFull(full) = self {
            return full.fmt(f);
        }
        if let Self::OverLimit(limit) = self {
            let (found, most) = match limit {
                DecisionLimit::Items(count) => (
                    format!("要逐条签入 {count} 项证据（每个成员也算一项）"),
                    format!("{MAX_DECISION_ITEMS} 项"),
                ),
                DecisionLimit::Documents(count) => (
                    format!("牵涉 {count} 份资料"),
                    format!("{MAX_DECISION_DOCUMENTS} 份"),
                ),
            };
            return write!(
                f,
                "这个对象的证据太多：这个操作{found}，一次最多 {most}，所以做不了，重试也一样；没有改动任何数据。出现得这么多的值，目前不能人工确认、驳回、合并或拆分；它的图谱和风险照常更新，涉及它的风险可以用 finding decide 逐条处置"
            );
        }
        f.write_str(match self {
            Self::OverLimit(_) => "这个对象的证据太多，不能做人工决定",
            Self::ProjectFull(_) => "全项目的人工决定攒满了",
            Self::Usage => "参数或所选资料不适用于此实体操作",
            Self::NotFound => "找不到指定的实体、提及、别名或选择操作",
            Self::Conflict => "当前图谱状态或证据不允许此操作；请刷新后检查",
            Self::AlreadyMerged => "两个实体已属同一等价类，无需再次合并",
            Self::SplitId(_) => "这个编号已经拆分",
            Self::AmbiguousSelection => {
                "提及对应多个竞争槽；查询或清除选择时请用 --operation 指定操作 ID"
            }
            Self::UnregisteredEvidence => {
                "同一位置有一条提及是登记之后才出现的，原登记里没有它，目前不能随实体拆分；没有改动任何数据。先让这条提及退役再拆，拆完再恢复：来自表头识别的，用 llm column-revoke 撤销那一列，之后重新分析表头；来自词典的，用 dict remove 移除词典并重抽，之后重新导入再重抽，项目层的词典要加 --from-project；来自内置规则或规则包的，用 rule disable 停用那条规则并重抽，之后用 rule enable 启用再重抽。移除全局词典、停用规则会影响别的项目"
            }
            Self::FollowedEvidence => {
                "同一位置有一条提及是上次拆分之后才归过来的，拆分记录里没有它，暂时不能再拆；没有改动任何数据。先让这条提及退役再拆，拆完再恢复：来自表头识别的，用 llm column-revoke 撤销那一列，之后重新分析表头；来自词典的，用 dict remove 移除词典并重抽，之后重新导入再重抽，项目层的词典要加 --from-project；来自内置规则或规则包的，用 rule disable 停用那条规则并重抽，之后用 rule enable 启用再重抽。移除全局词典、停用规则会影响别的项目"
            }
            Self::Integrity => "图谱数据或决定日志的完整性检查失败",
            Self::Budget => "图谱操作超过单次工作预算",
            Self::Sql(_) | Self::Db(_) => match self.code() {
                ErrorCode::Conflict => "项目库正忙，稍后重试",
                ErrorCode::Integrity => "项目库或图谱的完整性检查失败",
                _ => "无法读取或保存实体决定",
            },
        })
    }
}

impl fmt::Debug for EntityDecisionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for EntityDecisionError {}

impl From<SqlError> for EntityDecisionError {
    fn from(error: SqlError) -> Self {
        Self::Sql(error)
    }
}

impl From<DbError> for EntityDecisionError {
    fn from(error: DbError) -> Self {
        Self::Db(error)
    }
}

impl OpError for EntityDecisionError {
    fn error_class(&self) -> &'static str {
        match self {
            Self::Usage => "invalid_entity_intent",
            Self::NotFound => "entity_target_not_found",
            Self::Conflict => "entity_decision_conflict",
            Self::AlreadyMerged => "entity_already_merged",
            Self::AmbiguousSelection => "ambiguous_candidate_selection",
            Self::UnregisteredEvidence => "entity_evidence_unregistered",
            Self::FollowedEvidence => "entity_evidence_followed",
            Self::SplitId(_) => "entity_id_split",
            Self::Integrity => "entity_decision_integrity",
            Self::OverLimit(_) => "entity_decision_over_limit",
            Self::ProjectFull(_) => "entity_decision_project_full",
            Self::Budget => "entity_decision_budget",
            Self::Sql(error) => error.error_class(),
            Self::Db(error) => error.error_class(),
        }
    }
}
