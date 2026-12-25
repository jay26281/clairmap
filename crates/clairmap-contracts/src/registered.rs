//! 重新解析、重抽对人工处理过的实体造成的影响：事前留下来等确认的，与事后真的失效的（EXT-010、NTE-003）。
//!
//! 名称来自资料，不可信也不可写日志，所以 `Debug` 只给标识。

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ontology::Status;

/// 人工处理过的实体受到的影响。两部分分开给：已经发生的，和留下来没做、等用户确认的。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegisteredLoss {
    /// 本次已经失效、或少了证据的实体数。
    pub total: u64,
    /// 其中的前若干个，按实体 ID 升序。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entities: Vec<RegisteredImpact>,
    /// 没有列出的实体数。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted: u64,
    /// 证据所在的资料换了一代、人工登记的一处没少、都还在的实体数：事前名单上写过，这次没有失效。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub kept: u64,
    /// 所在项目的 ID：接回与确认的命令都带上它，不靠“当前项目”。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// 不管用了的候选选择，那处文字没有对应的实体；要的话重新选。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selections: Vec<SelectedText>,
    /// 没有重新解析、等用户确认的资料；没有则省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<RegisteredHold>,
}

/// 因为会让人工处理过的实体失效而没有重新解析的资料。它们的旧结果照常可用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegisteredHold {
    /// 留下的原因；不是解析失败。
    pub reason: HoldReason,
    /// 留下的资料份数。
    pub documents: u64,
    /// 这些资料一共会影响的实体数（跨资料的同一个只算一次）。
    pub entities: u64,
    /// 这些资料一起做，会整个失效的实体数。各份名单里的影响按只做那一份算，两样可以不同。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub retired: u64,
    /// 这些资料一起做，可能失效的实体数；不含一定失效的。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub possible: u64,
    /// 其中的前若干份。
    pub items: Vec<HeldDocument>,
    /// 没有列出的资料数。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted: u64,
    /// 整张名单一起做的代号。带着它确认只对这份名单有效：之后有人新登记、名单或影响程度有变，要改成的读法不同，
    /// 或识别从能用变成不能用，会重新列出来再问。
    /// 只能逐份做的（多于一份，又没有一条命令正好做这几份）与不能代人确认的入口不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(pattern(r"^[0-9a-f]{16}$"))]
    pub confirmation: Option<String>,
    /// 代号只管其中这么多份：其余的不是这条命令轮到的，要逐份确认。管全部时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmation_documents: Option<u64>,
}

/// 留下没有重新解析的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum HoldReason {
    /// 会让人工处理过的实体失效。
    RegisteredEntities,
    /// 会让人工处理过的实体失效，而要补做的文字识别没有可用的模型：做了也认不出字，不给确认。
    OcrUnavailable,
}

/// 一份留下的资料，以及它一旦重新解析会影响的实体。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HeldDocument {
    /// 文档 ID。
    pub document_id: String,
    /// 首次出现时的文件名（untrusted）；随手记没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub name: Option<String>,
    /// 要改成的读法（D201）；确认时照样带上（`doc reparse --read-as`）。没有改读法则省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_as: Option<crate::ingest::ReadAs>,
    /// 会受影响的实体，前若干个。
    pub entities: Vec<RegisteredImpact>,
    /// 选定过候选、但没有对应实体的文字；换了读法就不管用了。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selections: Vec<SelectedText>,
    /// 只做这一份的代号（`doc reparse --registered-confirmation`）。做完别的一份、影响程度变了，它就作废。
    /// 现在不能确认的与不能代人确认的入口不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(pattern(r"^[0-9a-f]{16}$"))]
    pub confirmation: Option<String>,
    /// 没有列出的实体数。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted: u64,
}

/// 一个受影响的人工处理过的实体。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegisteredImpact {
    /// 实体 ID（合并过的给规范 ID）。
    pub entity_id: String,
    /// 显示名（untrusted：资料内容，显示前须转义）；不交付资料内容的入口省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub name: Option<String>,
    /// 人工状态。
    pub state: Status,
    /// 会失效、可能失效，还是只少了这几份资料的证据。事前的名单里按只做这一份算。
    pub impact: ImpactKind,
    /// 和名单里其余资料一起做时的影响；与只做这一份相同则省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub together: Option<ImpactKind>,
    /// 失去证据的资料。
    pub documents: Vec<String>,
    /// 证据是文字识别读出来的，而识别现在关着或没有模型：重新解析后那处字会不在。
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub needs_ocr: bool,
    /// 可能失效的：再认出来要等模型重跑完，那以前先是失效的。
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub needs_model: bool,
    /// 现在就没显示（停用了规则等），恢复以后重抽能连同决定找回；重新解析以后就找不回来了。
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub dormant: bool,
    /// 事前的名单里归第二段：编号按值固定（IP、手机号、写明主机的账号等）、只确认或驳回过的，多半会自动接上；
    /// 看不出还有哪个决定管用的，多半不受影响。只管怎么显示。
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub returns: bool,
    /// 做完以后还在，但这些决定没了。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lost: Vec<LostDecision>,
    /// 怎么接回来，每处登记一条；事前的名单里为空。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub next: Vec<RegisteredNext>,
}

/// 重新解析以后人还在、却没了的决定。登记的那一处没了写在 `next` 里。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LostDecision {
    /// 确认或驳回。
    State,
    /// 合并：原来合在一起的有一方不在了。
    Merge,
    /// 加上的别名。
    AliasAdded,
    /// 撤掉的别名又出现了。
    AliasRemoved,
    /// 选定的候选。
    Selection,
}

/// 选定过候选的一处文字，没有对应的实体。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SelectedText {
    /// 提及 ID。
    pub mention_id: String,
    /// 所在的资料。
    pub document_id: String,
    /// 原文（untrusted：资料内容，显示前须转义）；不交付资料内容的入口省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub text: Option<String>,
}

/// 影响的程度。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImpactKind {
    /// 整个失效：确认、合并、别名不会跟到重新登记的实体上。
    Retired,
    /// 只靠自动认出的证据留着：重做以后重新认出来就还在，认不出来就整个失效。只在事前的名单里有。
    Possible,
    /// 还在，但少了这几份资料的证据。
    Partial,
}

/// 接回一处登记的下一步。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegisteredNext {
    /// 做什么。
    pub action: RecoveryAction,
    /// 涉及的资料。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    /// 要登记的提及，现在就有效。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention_id: Option<String>,
    /// 提及换了编号：按同一份资料里同类型、同样文字且只有一处对上的，登记前请核对。
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub moved: bool,
}

/// 接回失效实体的办法。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RecoveryAction {
    /// 重抽这份资料就能连同以前的决定一起找回。
    Reextract,
    /// 对给出的提及重新登记。
    Register,
    /// 对不上现在是哪一处，到资料的提及清单里找。
    Find,
    /// 那处的字还在，只是现在没有认出来；恢复原来的规则、词典或模型再重抽，自己回来。
    Unrecognized,
    /// 先打开文字识别并补做，再重新登记。
    EnableOcr,
    /// 自动认出的实体，再次认出时自己回来。
    Automatic,
    /// 原来的资料已经不在项目里。
    SourceRemoved,
}

impl fmt::Debug for HeldDocument {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeldDocument")
            .field("document_id", &self.document_id)
            .field("entities", &self.entities)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for SelectedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SelectedText")
            .field("mention_id", &self.mention_id)
            .field("document_id", &self.document_id)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for RegisteredImpact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegisteredImpact")
            .field("entity_id", &self.entity_id)
            .field("impact", &self.impact)
            .field("documents", &self.documents)
            .field("next", &self.next)
            .finish_non_exhaustive()
    }
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde 的签名要求引用")]
fn is_zero(value: &u64) -> bool {
    *value == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: EXT-010
    #[test]
    fn ext_010_registered_impact_debug_hides_the_name() {
        let impact = RegisteredImpact {
            entity_id: "ent_00000000000000000000000000000001".into(),
            name: Some("林知遥".into()),
            state: Status::Confirmed,
            impact: ImpactKind::Retired,
            together: None,
            documents: Vec::new(),
            needs_ocr: false,
            dormant: false,
            returns: false,
            lost: Vec::new(),
            needs_model: false,
            next: Vec::new(),
        };
        let held = HeldDocument {
            document_id: "doc_00000000000000000000000000000001".into(),
            name: Some("值班表".into()),
            read_as: None,
            entities: vec![impact],
            selections: vec![SelectedText {
                mention_id: "men_00000000000000000000000000000001".into(),
                document_id: "doc_00000000000000000000000000000001".into(),
                text: Some("林知遥".into()),
            }],
            confirmation: None,
            omitted: 0,
        };
        let text = format!("{held:?}");
        assert!(text.contains("ent_") && text.contains("doc_"));
        assert!(!text.contains("林知遥") && !text.contains("值班表"));
    }
}
