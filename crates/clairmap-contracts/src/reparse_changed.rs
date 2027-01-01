//! 本版读法更新后需要逐份重新解析的资料。
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const REGISTERED_REPARSE_GUIDANCE: &str = "做一份，就照提示补登一份，再做下一份。";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ReparseChangedParams {
    pub project: Option<String>,
    pub limit: Option<u32>,
    /// 从这个完整资料编号之后接着列；该资料可以已离开名单。
    pub after: Option<String>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ReparseReason {
    MarkdownTables,
    LegacyWordTables,
    LockedPdfState,
    RdpCredentialState,
}

impl ReparseReason {
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::MarkdownTables => "Markdown 或随手记的表格读法变了",
            Self::LegacyWordTables => "老版 Word 的表格读法变了，里面有表格的才会有变化",
            Self::LockedPdfState => "加密 PDF 的口令状态读法变了",
            Self::RdpCredentialState => "RDP 保存的凭据状态读法变了",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReparseState {
    Eligible,
    Registered,
    Queued,
    PasswordRequired,
    Held,
    Failed,
    OcrDisabled,
    OcrModelMissing,
    ModelHeader,
    ModelUnavailable,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReparseGroup {
    pub documents: u64,
    /// 一个人涉及多份资料时只数一次。没有对应实体的选择按处数。
    pub people: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReparseChangedSummary {
    /// 正在检查时省略名单数字，由界面显示“正在检查”。
    pub checking: bool,
    /// 附加查询失败时省略数字，已完成的流水线结果照常交回。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unavailable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counts: Option<ReparseChangedCounts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_command: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReparseChangedCounts {
    pub documents: u64,
    pub with_registered: ReparseGroup,
    pub by_reason: BTreeMap<ReparseReason, u64>,
    /// 名单中仅涉及可能自动接回的确认、驳回的资料数。
    pub minor_only: u64,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReparseChangedDocument {
    pub document_id: String,
    #[schemars(extend("x-untrusted" = true))]
    pub name: Option<String>,
    pub reasons: Vec<ReparseReason>,
    pub state: ReparseState,
    pub failure_reason: Option<String>,
    pub next: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub people: Option<u64>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReparseChanged {
    pub project: String,
    pub summary: ReparseChangedCounts,
    pub documents: Vec<ReparseChangedDocument>,
    /// 放在人工决定名单旁，逐份指引用户补登记。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered_guidance: Option<String>,
    /// 还有下一页时，传给下一次请求的 after。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub limit: u32,
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::contract;
    vec![
        contract::<ReparseChangedParams>("cli.doc-reparse-changed-params", 1),
        contract::<ReparseChanged>("cli.doc-reparse-changed", 1),
    ]
}
