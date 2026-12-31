//! 升级后重新解析资料的名单和进度。
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const REGISTERED_REPARSE_GUIDANCE: &str = "做一份，就照提示补登一份，再做下一份。";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ReparseChangedParams {
    pub project: Option<String>,
    pub preview: bool,
    pub limit: Option<u32>,
    pub offset: Option<u32>,
    /// 登记后交给后台消费。
    pub enqueue_only: bool,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ReparseReason {
    MarkdownTables,
    LegacyWordTables,
    PdfPasswordState,
    RdpPasswordState,
}

impl ReparseReason {
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::MarkdownTables => "Markdown 或随手记的表格读法变了",
            Self::LegacyWordTables => "老版 Word 的表格读法变了，里面有表格的才会有变化",
            Self::PdfPasswordState => "加密 PDF 的口令状态读法变了",
            Self::RdpPasswordState => "RDP 保存的凭据状态读法变了",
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
    Reparsed,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counts: Option<ReparseChangedCounts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_command: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReparseChangedCounts {
    pub eligible: u64,
    pub without_registered: ReparseGroup,
    pub with_registered: ReparseGroup,
    pub queued: u64,
    pub excluded: u64,
    pub failed: u64,
    pub by_reason: BTreeMap<ReparseReason, u64>,
    pub model_followup: u64,
    /// 名单中仅涉及可能自动接回的确认、驳回的资料数。
    pub minor_only: u64,
    pub running: u64,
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
    pub registered: Vec<ReparseChangedDocument>,
    /// 放在人工决定名单旁，逐份指引用户补登记。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered_guidance: Option<String>,
    pub completed: Vec<ReparseChangedDocument>,
    pub model_followup: Vec<ReparseChangedDocument>,
    pub offset: u32,
    pub limit: u32,
    pub reparsed: u64,
    pub reextracted: u64,
    /// 有人工决定、需要由用户单独发起规则重抽的资料数。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub registered_reextract_pending: u64,
    /// 同次推进流水线期间，已确认的操作造成的人工决定失效。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered_loss: Option<crate::registered::RegisteredLoss>,
}

fn is_zero(count: &u64) -> bool {
    *count == 0
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::contract;
    vec![
        contract::<ReparseChangedParams>("cli.doc-reparse-changed-params", 1),
        contract::<ReparseChanged>("cli.doc-reparse-changed", 1),
    ]
}
