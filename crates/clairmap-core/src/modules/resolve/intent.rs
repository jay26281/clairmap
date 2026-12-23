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
    /// 这一处已经有实体占着，不能再登记一个。
    AlreadyRegistered(AlreadyRegistered),
    /// 所选实体已经没有任何有效证据，对它做决定不会有效果。
    Retired(RetiredEntity),
    /// 登记要用的提及已经不在了。
    MentionGone {
        document: String,
    },
    /// 资料还在解析、重抽或等图谱更新，证据可能马上要变。
    Unsettled {
        document: String,
        /// 等着人做一步才会继续：`password`（填口令）、`resume`（放回暂缓的）、`retry_extract`（重试失败的抽取）、
        /// `reextract`（按现在的规则重抽）、`incomplete`（资料没有完整读进来或图谱放不下，更新不了）。推进流水线就行的为空。
        needs: Option<&'static str>,
    },
    Integrity,
    Budget,
    Sql(SqlError),
    Db(DbError),
}

pub(crate) struct AlreadyRegistered {
    pub(crate) entity: String,
    /// 占着这一处的是按应用标识认出、现在已经失效的实体；标识恢复时它会回来。
    pub(crate) anchored: bool,
}

pub(crate) struct RetiredEntity {
    pub(crate) entity: String,
    pub(crate) next: Recovery,
}

/// 已经失效的实体怎么接回来。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Recovery {
    /// 内容和解析代次都没变，重抽这份资料就回来。
    Reextract { document: String },
    /// 对这条提及重新登记。`moved` 指编号换过，按同一份资料里同类型、同样文字且只有一处对上的。
    Register {
        document: String,
        mention: String,
        moved: bool,
    },
    /// 原来那处已经不在，到资料的提及清单里找。
    Find { document: String },
    /// 资料没有重新解析过，只是现在认不出那一处了（规则、词典或模型的结果变了）。
    Unrecognized { document: String },
    /// 那处字是文字识别读出来的，而现在这一代没有做识别。
    EnableOcr { document: String },
    /// 自动认出的实体，资料里再出现时自己回来。
    Automatic,
    /// 原来的资料已经删除。
    SourceRemoved,
}

impl Recovery {
    /// 提示参数 `next` 的取值。
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Reextract { .. } => "reextract",
            Self::Register { .. } => "register",
            Self::Find { .. } => "find",
            Self::Unrecognized { .. } => "unrecognized",
            Self::EnableOcr { .. } => "enable_ocr",
            Self::Automatic => "automatic",
            Self::SourceRemoved => "source_removed",
        }
    }

    pub(crate) fn document(&self) -> Option<&str> {
        match self {
            Self::Reextract { document }
            | Self::Register { document, .. }
            | Self::Find { document }
            | Self::Unrecognized { document }
            | Self::EnableOcr { document } => Some(document),
            Self::Automatic | Self::SourceRemoved => None,
        }
    }

    /// 与入口无关的下一步说明，不含命令。
    pub(crate) fn text(&self) -> &'static str {
        match self {
            Self::Reextract { .. } => "原来的证据还在，重抽那份资料就能连同以前的决定一起找回。",
            Self::Register { moved: true, .. } => {
                "它依据的那处换了编号；同一份资料里同样的文字现在只有一处，核对后可以对它重新登记成新的实体，确认、合并、别名要重新做。"
            }
            Self::Register { .. } => {
                "它依据的解析结果或提及换过了；原来那处还在，可以重新登记成新的实体，确认、合并、别名要重新做。"
            }
            Self::Find { .. } => {
                "它依据的提及已经不在了，对不上现在是哪一处；到那份资料的提及清单里找，再重新登记。由模型认出的名字，要等模型重新分析完才会出现在清单里。"
            }
            Self::Unrecognized { .. } => {
                "它依据的那处文字还在，只是现在没有认出来（规则、词典或模型的结果变了）；恢复原来的规则、词典或模型，再重抽那份资料，它会自己回来，以前的决定也还在。"
            }
            Self::EnableOcr { .. } => {
                "它依据的字是文字识别读出来的，而这份资料这次解析没有做识别；先打开文字识别并补做，再重新登记。"
            }
            Self::Automatic => {
                "资料里已经没有它的有效证据；再次认出时它会自己回来，以前的决定也还在。"
            }
            Self::SourceRemoved => "它依据的资料已经不在项目里。",
        }
    }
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
            | Self::AlreadyRegistered(_)
            | Self::Retired(_)
            | Self::MentionGone { .. }
            | Self::Unsettled { .. }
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
        f.write_str(match self {
            Self::AlreadyRegistered(found) if found.anchored => {
                return write!(
                    f,
                    "这一处以前按应用标识认出过实体 {}，标识恢复时它会自己回来，不能另登记一个",
                    found.entity
                );
            }
            Self::AlreadyRegistered(found) => {
                return write!(
                    f,
                    "这一处已经登记为实体 {}，没有再登记一个；直接用它就行",
                    found.entity
                );
            }
            Self::Retired(found) => {
                return write!(
                    f,
                    "这个实体已经失效（{}），没有记录任何决定。{}",
                    found.entity,
                    found.next.text()
                );
            }
            Self::MentionGone { .. } => {
                "这条提及已经不在了：资料重新解析或重抽之后，它换了编号，或原文里已经没有。到这份资料的提及清单里找现在的编号"
            }
            Self::Unsettled {
                needs: Some("incomplete"),
                ..
            } => {
                "这份资料没有完整读进来，或者图谱放不下，图谱更新不了，所以现在不能在上面做决定，没有记录"
            }
            Self::Unsettled {
                needs: Some("retry_extract"),
                ..
            } => {
                "这份资料上次抽取失败了，等是等不到的，所以现在的决定没有记录。先重试失败的抽取，再重做这个决定"
            }
            Self::Unsettled {
                needs: Some("reextract"),
                ..
            } => {
                "规则、词典或模型变过，这份资料还没按现在的重抽，等是等不到的，所以现在的决定没有记录。先重抽这份资料，再重做这个决定"
            }
            Self::Unsettled {
                needs: Some("password"),
                ..
            } => {
                "这份资料的重新解析在等口令，所以现在的决定没有记录。先填口令，等它处理完再重做这个决定"
            }
            Self::Unsettled {
                needs: Some("resume"),
                ..
            } => {
                "这份资料的重新解析被暂缓了，所以现在的决定没有记录。先让它继续处理，做完再重做这个决定"
            }
            Self::Unsettled { .. } => {
                "这份资料还在等重新解析、重抽或更新图谱，现在的决定可能马上失效，所以没有记录。先让它处理完，再重试"
            }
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
            Self::AlreadyRegistered(_) => "entity_already_registered",
            Self::Retired(_) => "entity_retired",
            Self::MentionGone { .. } => "entity_mention_gone",
            Self::Unsettled { .. } => "entity_document_unsettled",
            Self::Integrity => "entity_decision_integrity",
            Self::Budget => "entity_decision_budget",
            Self::Sql(error) => error.error_class(),
            Self::Db(error) => error.error_class(),
        }
    }
}
