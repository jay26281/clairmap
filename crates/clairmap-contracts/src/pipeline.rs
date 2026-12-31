//! 后台流水线的命令契约（PLT-019，ADR-0052 D174–D176；command-api.md 第 18 节）。
//!
//! 流水线是导入之后对一个项目的派生处理，分解析、抽取、图谱、风险、索引、模型六段。各段的待办与状态仍归原模块所有，
//! 这里只定义统一查询与推进它们的四条命令（`pipeline status / run / failures / retry`）的参数与输出，
//! 以及 `import`、`parse run`、`doc reparse`、`password add` 共用的 `until` 参数。
//!
//! 失败的原因代码是各段稳定的蛇形小写文本：解析、抽取、模型沿用各自已有的原因（`parse_cmd::ReasonCount` 的写法），
//! 图谱沿用 `entity::ProjectionReason`，索引用本文件新增的 [`IndexFailureReason`]。原因说明是核心按代码取自固定文案表的文字，
//! 不拼接资料内容、文件名、路径或底层错误文本（SEC-006、LOG-004）。
//!
//! 枚举都标 `#[non_exhaustive]`：以后加段、加状态、加等待条件只是加值，适配层对认不出的值按原文显示。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::parse_cmd::ReasonCount;

// ---------------------------------------------------------------------------------------------
// 枚举
// ---------------------------------------------------------------------------------------------

/// 流水线的一段（command-api.md 第 18.1 节）。推进顺序见 `ALL`。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PipelineSegment {
    /// 解析：识别、解析、展开容器、OCR。
    Parse,
    /// 抽取：L0 规则抽取与 YARA 分类；ING-017 的规则分类与资料导航摘要随抽取提交维护。
    Extract,
    /// 图谱：从提及投影实体与关系（ADR-0045 D155 的待办）。
    Graph,
    /// 索引：当前 epoch 的全文索引目标，含初扫与格式不兼容时的重建（ADR-0052 D176）。
    Index,
    /// 模型：语义分析队列；只在开启了自动模型分析且模型可用时推进（第 18.4 节）。
    Llm,
    /// 风险：从事实快照推导发现（ADR-0053 D184）。
    Risk,
}

impl PipelineSegment {
    /// 全部段，按推进顺序。
    pub const ALL: [Self; 6] = [
        Self::Parse,
        Self::Extract,
        Self::Graph,
        Self::Risk,
        Self::Index,
        Self::Llm,
    ];

    /// 序列化文本。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Parse => "parse",
            Self::Extract => "extract",
            Self::Graph => "graph",
            Self::Index => "index",
            Self::Llm => "llm",
            Self::Risk => "risk",
        }
    }
}

/// 写命令接着推进流水线时跑到哪一段为止（含该段；ADR-0052 D174 第 7 点）。
///
/// `import`、`parse run`、`doc reparse`、`password add` 的参数；缺省为 [`PipelineUntil::Index`]。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PipelineUntil {
    /// 只做命令本身的登记（入队、改队列），不消费；界面调用这几条命令时用它，处理交给后台推进。
    None,
    /// 跑完解析。
    Parse,
    /// 跑完解析与抽取。
    Extract,
    /// 再加图谱投影。
    Graph,
    /// 再加检索索引（缺省）。
    #[default]
    Index,
    /// 再加模型段（只在开启了自动模型分析且模型可用时；否则同 `index`）。
    All,
    /// 再加风险分析。
    Risk,
}

/// 一段的计数单位。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SegmentUnit {
    /// 资料（解析、抽取、图谱、风险）。
    Document,
    /// 索引目标（一份资料的一个通道：元数据、笔记原文或正文）。
    IndexTarget,
    /// 模型任务。
    LlmJob,
}

/// 一段的当前状态（第 18.3 节）。暂停是界面一侧的会话状态，不在这里。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SegmentState {
    /// 本进程或别的进程正在推进这一段。
    Running,
    /// 这一段的锁被别的进程占着，本进程没在推进。
    WaitingLock,
    /// 只剩等待条件（见 [`WaitCondition`]），没有可做的待办。
    Waiting,
    /// 有可做的待办，当前没有推进者。
    Queued,
    /// 已追平。
    Idle,
    /// 不适用：归档项目的非索引段，或模型段不适用。
    Disabled,
}

/// 等待条件：不算失败，等人或等环境（第 18.3 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum WaitCondition {
    /// 加密文件等口令（解析的 `blocked`）。
    AwaitingPassword,
    /// 暂缓的长树（解析的 `held`）。
    Held,
    /// 沙箱不可用。
    SandboxUnavailable,
    /// 自动模型分析未开启（配置 `pipeline.llm_auto`）。
    LlmDisabled,
    /// 没有可用的缺省模型配置，或其类别为 `online`（LLM-002）。
    LlmUnavailable,
    /// 缺省模型配置还没有通过 `llm test`。
    LlmUntested,
    /// 升级后图谱需要回填（ADR-0045 D155）：由用户启动 `extract run --all`。
    BackfillRequired,
    /// 规则已变，待重抽：由用户启动 `extract run --stale`。
    RulesChanged,
    /// 风险段所需资料等抽取或图谱重新发布。
    UpstreamPublication,
    /// 模型队列已持久暂停。
    LlmPaused,
    /// 模型服务用不了，这一轮已停下，没做的留在队列里；停在的那一份记失败，原因见失败项。
    LlmStopped,
    /// 还没补做文字识别：重新解析会让这些资料上人工处理过的实体失效，等用户逐份确认（`doc reparse`）。
    RegisteredEntities,
    /// 同上，但文字识别关着：现在没有要确认的，打开识别以后才需要。
    RegisteredOcrDisabled,
    /// 同上，但没有可用的识别模型：现在没有要确认的，装好模型以后才需要。
    RegisteredOcrUnavailable,
}

/// 索引目标的失败原因（ADR-0052 D175 第 2 点；索引新补记原因）。数据库忙与锁等待不是失败，项留在待办里。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum IndexFailureReason {
    /// 来源已不可用（出处、笔记版本或解析代已失效，或对象读不出）。
    SourceUnavailable,
    /// IR 不可读或不完整。
    IrUnreadable,
    /// 单个目标超出上限。
    TargetTooLarge,
    /// 完整性问题（密钥、库或权威来源）。
    Integrity,
    /// 内部错误。
    Internal,
}

impl IndexFailureReason {
    /// 序列化文本，即流水线输出里的原因代码。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SourceUnavailable => "source_unavailable",
            Self::IrUnreadable => "ir_unreadable",
            Self::TargetTooLarge => "target_too_large",
            Self::Integrity => "integrity",
            Self::Internal => "internal",
        }
    }
}

// ---------------------------------------------------------------------------------------------
// pipeline status
// ---------------------------------------------------------------------------------------------

/// `pipeline status` 的参数。只读：不写库、不触发补建、迁移或抽取。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PipelineStatusParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
}

/// `pipeline status` 的输出。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PipelineStatus {
    /// 各段都没有可做的待办（等待条件与失败不算待办）。
    pub caught_up: bool,
    /// 各段的状态，按推进顺序。
    pub segments: Vec<SegmentStatus>,
    /// 在排队或正在解析、抽取、整理图谱、算风险的资料数，与发现覆盖里的同名字段是同一个数。没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unfinished: Option<u64>,
    /// 删掉的资料还在清理，剩下的结果可能还会变；它们不算在 `unfinished` 里。没有时省略。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cleaning: bool,
    /// 项目已归档，归档时还没处理完：不给份数，也不能接着做。没有这种情况时省略。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived_unfinished: bool,
    /// 规则或模型词表变过、或没用上词表，重抽可以改善。没有这种资料时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reextract: Option<ReextractHint>,
    /// 本版读法更新的名单摘要；明细由 doc reparse-changed 提供。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reparse_changed: Option<crate::reparse_changed::ReparseChangedSummary>,
    /// 图谱没能更新、所以没有算风险或风险停在上一次的资料；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unpublished: Option<UnpublishedHint>,
    /// 图片没有识别文字的资料：结果不包括图里的内容；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_skipped: Option<OcrSkippedHint>,
    /// 有的部分没读出来、照常算了风险的资料：结果不包括没读到的内容；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partly_read: Option<PartlyReadHint>,
    /// 没读成的资料与还不支持的格式；都没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_read: Option<NotReadHint>,
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde 的 skip_serializing_if 只传引用"
)]
fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// 哪些资料值得重抽、为什么（由用户启动 `extract run --stale`，做完即消失）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReextractHint {
    /// 规则、词表或解析输入已过期，重抽才能发布最新结果的资料数。
    pub rules_changed: u64,
    /// 其中旧程序误用了等口令的解析代的资料数。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub parse_generation_changed: u64,
    /// 规则没变、只是抽取时没用上模型词表的资料数。它们照常发布，重抽后可能认出更多。
    pub missing_model_terms: u64,
    /// 在那些资料抽取之后变过的词典、规则包与规则。程序自带的规则随升级变化时可为空。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<ChangedRuleSource>,
    /// 风险在等旧资料重抽的资料数。
    pub waiting_risk: u64,
    /// 模型词表读不出来，现在重抽一定失败，要先升级程序或整层撤销词表。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dictionary_unreadable: bool,
    /// 按旧规则抽过、已经排队或正在重抽的资料数。它们做完以前仍算重抽这一步。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub reextracting: u64,
    /// 项目里有旧版的模型判断，现在又没有能重判的模型：有几份可能先别重抽，见 `extract status`。
    /// 只看这两样，不逐份核对。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub judgements_at_risk: bool,
}

/// 变过的一份词典、规则包或一条规则。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangedRuleSource {
    /// 词典 ID、规则包 ID 或规则引用。
    pub id: String,
    /// 模型词表的中文名，其余省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl ReextractHint {
    /// 说明里最多列出的名称数，多的只写总数。
    const MAX_NAMES: usize = 3;

    /// 与入口无关的中文说明，不含命令。
    #[must_use]
    pub fn message(&self) -> String {
        let mut out = String::new();
        if self.reextracting != 0 {
            out.push_str(&format!("正在重抽，还差 {} 份资料。", self.reextracting));
        }
        let rules_changed = self
            .rules_changed
            .saturating_sub(self.parse_generation_changed);
        if rules_changed != 0 {
            let sources: Vec<_> = self
                .changed
                .iter()
                .take(Self::MAX_NAMES)
                .map(|source| source.name.as_ref().unwrap_or(&source.id).as_str())
                .collect();
            let mut sources = if sources.is_empty() {
                "规则".to_owned()
            } else {
                sources.join("、")
            };
            if self.changed.len() > Self::MAX_NAMES {
                sources.push_str(&format!("等 {} 项", self.changed.len()));
            }
            out.push_str(&format!("{sources}变过，{} 份资料要重抽", rules_changed));
            if self.waiting_risk != 0 {
                out.push_str(&format!("，{} 份资料的风险在等它们", self.waiting_risk));
            }
            out.push('。');
        }
        if self.parse_generation_changed != 0 {
            out.push_str(&format!(
                "有 {} 份资料要用最后读成功的结果重抽。",
                self.parse_generation_changed
            ));
        }
        if self.dictionary_unreadable {
            out.push_str("模型词表读不出来，现在不能重抽。由更新的程序写入时先升级；确认损坏时整层撤销词表，再重新收集。");
        } else if self.missing_model_terms != 0 {
            out.push_str(&format!(
                "还有 {} 份没用上模型词表，重抽后可能认出更多。",
                self.missing_model_terms
            ));
        }
        if self.judgements_at_risk {
            out.push_str("有旧版的模型判断，现在又没有可用的模型：先配好模型并测过再重抽。不配就重抽，靠旧判断列出的提及会没有，补不回来。");
        }
        out
    }
}

/// 图片没有识别文字的资料（识别关着，或没有可用的模型时解析的）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OcrSkippedHint {
    /// 这样的资料数。
    pub total: u64,
    /// 是哪几份，至多 [`UnpublishedHint::LISTED`] 份。
    pub documents: Vec<UnreadDocument>,
    /// 其中上一次补做没有成功的；补做的命令不会再带上它们，要先重试失败的解析。没有时省略。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub failed: u64,
    /// 补做识别的完整命令；识别要先能用。归档的项目做不了，省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// 重试失败的解析的完整命令；`failed` 为 0 时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_command: Option<String>,
}

/// 没读全的一份资料。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UnreadDocument {
    /// 文档 ID。
    pub document_id: String,
    /// 首次出处的文件名（untrusted）；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub file_name: Option<String>,
}

/// 没有任何读到的内容的资料。以前读成过、这次没读成的不算，它们的结果还是上一次的；正在排队、正在做的也不算。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotReadHint {
    /// 本来该读、没读成的份数，是下面四种之和；还不支持的格式不算在内。
    pub total: u64,
    /// 解析失败的。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub parse_failed: u64,
    /// 等口令的。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub awaiting_password: u64,
    /// 暂缓的。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub held: u64,
    /// 整份加密而本版只识别、不解密的，与分卷压缩包：任务照常做完，但没有读到内容。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unreadable: u64,
    /// `unreadable` 里正文加密、只读到了宏代码的份数；宏里的风险照常算。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub macros_only: u64,
    /// 程序还不支持的格式，包括做完了却没有读到内容、又对不上别的说法的。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unsupported: u64,
    /// 项目里一份都没读成。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nothing_read: bool,
    /// 是哪几份，至多 [`UnpublishedHint::LISTED`] 份，按种类排；每种都列得到。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub documents: Vec<NotReadDocument>,
    /// 还有几份没有列出。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unlisted: u64,
    /// 看全部的完整命令。
    pub command: String,
}

/// 没有读到内容的一份资料。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotReadDocument {
    /// 文档 ID。
    pub document_id: String,
    /// 首次出处的文件名（untrusted）；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub file_name: Option<String>,
    /// 停在哪一步。
    pub kind: NotReadKind,
}

/// 没有读到内容的几种。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum NotReadKind {
    /// 解析失败。
    ParseFailed,
    /// 等口令。
    AwaitingPassword,
    /// 暂缓。
    Held,
    /// 加密或分卷，读不了。
    Unreadable,
    /// 还不支持的格式。
    Unsupported,
}

impl NotReadKind {
    /// 中文名称。
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::ParseFailed => "解析失败",
            Self::AwaitingPassword => "等口令",
            Self::Held => "暂缓",
            Self::Unreadable => "加密或分卷，读不了",
            Self::Unsupported => "还不支持的格式",
        }
    }
}

impl NotReadHint {
    /// 有资料本来该读、没读成；没有时为空。不含命令。
    #[must_use]
    pub fn message(&self) -> Option<String> {
        if self.total == 0 {
            return None;
        }
        let kinds: Vec<_> = [
            (NotReadKind::ParseFailed, self.parse_failed),
            (NotReadKind::AwaitingPassword, self.awaiting_password),
            (NotReadKind::Held, self.held),
            (NotReadKind::Unreadable, self.unreadable),
        ]
        .into_iter()
        .filter(|(_, count)| *count != 0)
        .map(|(kind, count)| format!("{} {count} 份", kind.text()))
        .collect();
        let mut out = format!(
            "有 {} 份资料没读成，没有算风险：{}。",
            self.total,
            kinds.join("、")
        );
        if self.macros_only != 0 {
            out.push_str(&format!("其中 {} 份只读到了宏代码。", self.macros_only));
        }
        if self.unreadable != 0 {
            out.push_str("加密或分卷的，先自己解开或合并，再导入。");
        }
        Some(out)
    }

    /// 还不支持的格式；没有时为空。
    #[must_use]
    pub fn unsupported_message(&self) -> Option<String> {
        (self.unsupported != 0)
            .then(|| format!("另有 {} 份是还不支持的格式，没有读。", self.unsupported))
    }

    /// 没有发现时，能不能就写“没有发现”。
    #[must_use]
    pub fn incomplete(&self) -> bool {
        self.total != 0 || self.nothing_read
    }
}

/// 解析时有的部分失败、其余照常交出来的资料（质量标记 `partial_failure`）。风险照常算，和没有算风险的分开计数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PartlyReadHint {
    /// 这样的资料数。
    pub total: u64,
    /// 是哪几份，至多 [`UnpublishedHint::LISTED`] 份。
    pub documents: Vec<UnreadDocument>,
}

impl PartlyReadHint {
    /// 与入口无关的中文说明，不含文件名。
    #[must_use]
    pub fn message(&self) -> String {
        format!(
            "有 {} 份资料只读了一部分，结果不包括没读到的内容。",
            self.total
        )
    }
}

impl OcrSkippedHint {
    /// 与入口无关的中文说明，不含文件名与命令。
    #[must_use]
    pub fn message(&self) -> String {
        format!(
            "有 {} 份资料的图片没有识别，结果不包括图里的内容。",
            self.total
        )
    }
}

/// 图谱没能更新的资料。以前发布过的，风险停在上一次，写着同一口令等内容的别的资料也跟着停住；从没发布过的，没有算风险。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UnpublishedHint {
    /// 这样的资料数。
    pub total: u64,
    /// 其中用户指定按表格读、图谱放不下的，改回原来的读法就能恢复。
    pub tables: u64,
    /// 其中正在重新处理的（解析或抽取任务还没做完），处理完才知道结果；没有时省略。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub reprocessing: u64,
    /// 其中从没发布过、所以没有算风险的，不含正在重新处理的；剩下的风险停在上一次。没有时省略。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub not_analyzed: u64,
    /// `not_analyzed` 按原因分的份数，加起来相等。没有时省略。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_analyzed_by_cause: Vec<NotAnalyzedCount>,
    /// 写着同一口令等内容、风险也跟着停住的别的资料数。
    pub waiting_risk: u64,
    /// 是哪几份，至多 [`UnpublishedHint::LISTED`] 份，能改回来的在前。
    pub documents: Vec<UnpublishedDocument>,
}

/// 图谱没能更新的一份资料。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UnpublishedDocument {
    /// 文档 ID。
    pub document_id: String,
    /// 首次出处的文件名（untrusted）；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub file_name: Option<String>,
    /// 原因代码，与 `pipeline failures --segment graph` 的相同；抽取失败的写 `extract_failed`，具体原因在抽取段。
    pub reason: String,
    /// 从没发布过、没有算风险的原因；以前发布过的省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_analyzed: Option<NotAnalyzedCause>,
    /// 正在重新处理，上面的原因是上一次的。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reprocessing: bool,
    /// 改回来的完整命令；不是因为指定了读法放不下的没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// 不再给出：算行数要读内容，而状态会被反复查。拆法见 `doc show` 与导入回执的 `over_limit.split`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<crate::read_as::SplitTable>,
}

/// 从没发布过的资料为什么没有算风险。没有专门说法的归到 `other`。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum NotAnalyzedCause {
    /// 解析只读了一部分（输出上限、截断或有省略）。
    PartialParse,
    /// 抽取到了上限。
    TruncatedExtraction,
    /// 抽取失败（例如超时），没有结果。
    ExtractFailed,
    /// 有一个值出现得太多，图谱放不下。
    ValueTooFrequent,
    /// 内容块或提及太多，图谱放不下。
    TooLarge,
    /// 别的原因，见 `pipeline failures`。
    Other,
}

impl NotAnalyzedCause {
    /// 中文说法，接在份数或文件名后面。
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::PartialParse => "只读了一部分",
            Self::TruncatedExtraction => "认出的内容太多，只抽取了一部分",
            Self::ExtractFailed => "抽取失败，没有结果",
            Self::ValueTooFrequent => "里有一个值出现得太多，图谱放不下",
            Self::TooLarge => "太大，图谱放不下",
            Self::Other => "因为别的原因",
        }
    }
}

/// 一种原因的份数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotAnalyzedCount {
    /// 原因。
    pub cause: NotAnalyzedCause,
    /// 份数。
    pub count: u64,
}

impl UnpublishedHint {
    /// 最多列出的资料数。
    pub const LISTED: usize = 20;

    /// 有指定按表格读而放不下的，或正在重新处理的：不算追平。
    #[must_use]
    pub fn unsettled(&self) -> bool {
        self.tables != 0 || self.reprocessing != 0
    }

    /// 与入口无关的中文说明，不含文件名、命令与各原因的份数。
    #[must_use]
    pub fn message(&self) -> String {
        let mut parts = Vec::new();
        if self.not_analyzed != 0 {
            parts.push(format!("有 {} 份资料没有算风险", self.not_analyzed));
        }
        let kept = self
            .total
            .saturating_sub(self.not_analyzed)
            .saturating_sub(self.reprocessing);
        if kept != 0 {
            parts.push(format!("{kept} 份资料没能更新到图谱，它们的风险停在上一次"));
        }
        if self.tables != 0 {
            parts.push(format!("其中 {} 份是按表格读、图谱放不下的", self.tables));
        }
        if self.reprocessing != 0 {
            parts.push(format!("{} 份资料正在重新处理", self.reprocessing));
        }
        if self.waiting_risk != 0 {
            parts.push(format!(
                "写着同一口令等内容的另外 {} 份资料，风险也停住了",
                self.waiting_risk
            ));
        }
        let mut out = parts.join("；");
        out.push('。');
        out
    }
}

/// 一段的进度、失败与等待条件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SegmentStatus {
    /// 段。
    pub segment: PipelineSegment,
    /// 计数单位。
    pub unit: SegmentUnit,
    /// 当前状态。
    pub state: SegmentState,
    /// 本段当前范围内的目标数（已完成、进行中、待办、失败、等待之和）；推进过程中随上游产出只增不减。
    pub total: u64,
    /// 当前代已完成的。
    pub done: u64,
    /// 模型段：`done` 里最近一次命中判断只判好一部分、还有几处没判成的资料数。没有时省略。
    #[serde(default, skip_serializing_if = "crate::ingest::is_zero")]
    pub partial: u64,
    /// 模型段：因模型服务用不了停过（`waiting` 里的 `llm_stopped`），歇够了，可以再推进。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resumable: bool,
    /// 进行中的。
    pub running: u64,
    /// 待办（不含进行中、失败与等待）。
    pub pending: u64,
    /// 当前失败的项数。
    pub failed: u64,
    /// 按原因代码分别计数的失败；原因代码是本段稳定的蛇形小写文本。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_by_reason: Vec<ReasonCount>,
    /// 按条件分别计数的等待项。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<WaitCount>,
    /// 近期速率（每分钟完成的项数），按本进程最近 5 分钟的完成数估算；没有样本时省略，不猜。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0.0))]
    pub rate_per_min: Option<f64>,
    /// 预计剩余秒数（待办 / 速率；模型段可用测速估算）；估不出时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta_secs: Option<u64>,
    /// 导航摘要（抽取段）或项目总览统计（图谱段）等待后台补齐，独立于资料任务计数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_pending: Option<bool>,
    /// 图谱段待处理的跨文件锚点桶。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xref_pending: Option<u64>,
    /// 旧项目的跨文件画像正在后台补建。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xref_backfill: Option<bool>,
    /// 跨文件推断按原因跳过的组数。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub xref_skipped: Vec<ReasonCount>,
}

/// 一种等待条件的项数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WaitCount {
    /// 等待条件。
    pub condition: WaitCondition,
    /// 项数；`backfill_required`、`rules_changed` 这类项目级条件可为 0（只表示条件成立）。
    pub count: u64,
}

// ---------------------------------------------------------------------------------------------
// pipeline run
// ---------------------------------------------------------------------------------------------

/// `pipeline run` 的参数（第 18.5 节）：按预算推进全部待办，可续跑、幂等。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PipelineRunParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 只推进这些段（可重复，取并集）；缺省全部（模型段只在条件满足时）。
    #[serde(default)]
    #[schemars(length(max = 6))]
    pub segment: Vec<PipelineSegment>,
    /// 本次调用的预算（秒），到了在批边界收尾；缺省不限，跑到追平。界面后台每次给约 30 秒。
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub budget_secs: Option<u32>,
}

/// `pipeline run` 的输出；`import`、`parse run` 等推进流水线时的摘要也用这个形状。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PipelineRun {
    /// 各段本次的推进结果，按推进顺序；没有推进的段也列出（处理数为 0）。
    pub segments: Vec<SegmentRun>,
    /// 结束时各段都没有可做的待办。
    pub caught_up: bool,
    /// 同 `pipeline status` 的 `reextract`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reextract: Option<ReextractHint>,
    /// 同 `pipeline status` 的读法更新摘要。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reparse_changed: Option<crate::reparse_changed::ReparseChangedSummary>,
    /// 同 `pipeline status` 的 `unpublished`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unpublished: Option<UnpublishedHint>,
    /// 图片没有识别文字的资料：结果不包括图里的内容；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_skipped: Option<OcrSkippedHint>,
    /// 有的部分没读出来、照常算了风险的资料：结果不包括没读到的内容；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partly_read: Option<PartlyReadHint>,
    /// 没读成的资料与还不支持的格式；都没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_read: Option<NotReadHint>,
    /// 因预算到期在批边界收尾。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub budget_reached: bool,
    /// 开头和结尾算状态用的秒数，不算在预算里。给了预算、又用了 2 秒以上时才给出。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_secs: Option<u64>,
    /// 因调用方的让行信号在批边界收尾（界面前台命令优先）。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub yielded: bool,
    /// 被中断（CLI 第一次 Ctrl+C）后在批边界收尾。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interrupted: bool,
    /// 人工处理过的实体因此失效的、和留下没做等确认的；都没有则省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered_loss: Option<crate::registered::RegisteredLoss>,
}

/// 一段本次的推进结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SegmentRun {
    /// 段。
    pub segment: PipelineSegment,
    /// 本次处理完的项数（成功与失败都算）。
    pub processed: u64,
    /// 本次新出现的失败项数。
    pub failed: u64,
    /// 结束时还剩的待办（不含失败与等待）。
    pub remaining: u64,
    /// 结束时的状态；锁被别的进程占着而跳过时为 `waiting_lock`。
    pub state: SegmentState,
    /// 本段这次所开长操作的 ID（审计里的 `op_id`）；没有待办、没开长操作时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op_id: Option<String>,
    /// 结束时按条件计数的等待项。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<WaitCount>,
    /// 风险段：换版后头一次计算只核了处数、没逐个核的已处置发现，含义同 `finding run`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub count_only: Vec<String>,
    /// 剩下的待办再跑一次也做不了的原因；`state` 照旧报排队，与 `pipeline status` 一致。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<RunBlock>,
}

/// 剩下的待办再跑一次也做不了的原因，处理好以前不必重跑。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RunBlock {
    /// 启用的文件分类规则合起来太大，一次装不下。
    ClassifyRulesTooLarge,
    /// 项目由更新版本的程序写过，要先升级程序。
    ProjectNewer,
}

// ---------------------------------------------------------------------------------------------
// pipeline failures
// ---------------------------------------------------------------------------------------------

/// `pipeline failures` 的参数（第 18.3 节）。只读。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PipelineFailuresParams {
    /// 段（必填）。
    pub segment: PipelineSegment,
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 只列这些原因代码（可重复，取并集）。
    #[serde(default)]
    #[schemars(length(max = 32), inner(pattern(r"^[a-z][a-z0-9_]{0,63}$")))]
    pub reason: Vec<String>,
    /// 每页条数；缺省 50，1–500。
    #[serde(default)]
    #[schemars(range(min = 1, max = 500))]
    pub limit: Option<u32>,
    /// 上一页给的游标（绑定项目与段）。
    #[serde(default)]
    #[schemars(length(max = 1536))]
    pub cursor: Option<String>,
}

/// `pipeline failures` 的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PipelineFailures {
    /// 段。
    pub segment: PipelineSegment,
    /// 失败项，按最近一次尝试从新到旧。
    pub items: Vec<PipelineFailure>,
    /// 下一页的游标；没有下一页时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// 一个失败项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PipelineFailure {
    /// 文档 ID（`doc_` 加 32 位十六进制）。风险段的实体决定待办用空字符串。
    pub document_id: String,
    /// 首次出处的文件名（资料里的文字，不可信）；随手记没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub file_name: Option<String>,
    /// 原因代码：本段稳定的蛇形小写文本。
    #[schemars(pattern(r"^[a-z][a-z0-9_]{0,63}$"))]
    pub reason: String,
    /// 原因说明：核心按代码取自固定文案表的中文，不含资料内容、文件名与路径。
    pub reason_text: String,
    /// 最近一次尝试的时间（RFC 3339 UTC）；旧记录没有时间时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_attempt_at: Option<String>,
    /// 已计入的尝试次数；旧记录没有次数时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempts: Option<u32>,
    /// 能否重试（`pipeline retry`）。
    pub retryable: bool,
    /// 重试没有用时真能做的事，带能照抄的命令；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_step: Option<String>,
    /// 模型段的任务 ID，或风险段待重算的实体 ID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    /// 索引段：通道（`metadata`、`note`、`ir`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("examples" = ["metadata", "note", "ir"]))]
    pub channel: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// pipeline retry
// ---------------------------------------------------------------------------------------------

/// `pipeline retry` 的参数（第 18.6 节）：把某一段的失败项重新排进待办，只登记、不消费。
/// `reason`、`doc` 与 `all` 三者恰好选一种；都不给或同给是用法错误。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PipelineRetryParams {
    /// 段（必填）。归档项目只允许 `index`。
    pub segment: PipelineSegment,
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 只重排这些原因代码的失败项（可重复）。
    #[serde(default)]
    #[schemars(length(max = 32), inner(pattern(r"^[a-z][a-z0-9_]{0,63}$")))]
    pub reason: Vec<String>,
    /// 只重排这些资料的失败项（可重复）：文档 ID 或前缀，规则同 `doc show`。
    #[serde(default)]
    #[schemars(length(max = 1000))]
    pub doc: Vec<String>,
    /// 重排本段的全部失败项。
    #[serde(default)]
    pub all: bool,
}

/// `pipeline retry` 的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PipelineRetryResult {
    /// 段。
    pub segment: PipelineSegment,
    /// 重新入队的项数；没有可重排的为 0。
    pub requeued: u64,
    /// 人工处理过的实体因此失效的、和留下没做等确认的；都没有则省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered_loss: Option<crate::registered::RegisteredLoss>,
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::{cli::ENVELOPE_VERSION as V, contract};
    vec![
        contract::<PipelineStatusParams>("cli.pipeline-status-params", V),
        contract::<PipelineStatus>("cli.pipeline-status", V),
        contract::<PipelineRunParams>("cli.pipeline-run-params", V),
        contract::<PipelineRun>("cli.pipeline-run", V),
        contract::<PipelineFailuresParams>("cli.pipeline-failures-params", V),
        contract::<PipelineFailures>("cli.pipeline-failures", V),
        contract::<PipelineRetryParams>("cli.pipeline-retry-params", V),
        contract::<PipelineRetryResult>("cli.pipeline-retry-result", V),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: PLT-019
    #[test]
    fn arc_006_pipeline_contracts_are_registered_and_strict() {
        let expected = [
            (
                crate::contract_name_of::<PipelineStatusParams>(),
                "cli.pipeline-status-params",
            ),
            (
                crate::contract_name_of::<PipelineStatus>(),
                "cli.pipeline-status",
            ),
            (
                crate::contract_name_of::<PipelineRunParams>(),
                "cli.pipeline-run-params",
            ),
            (crate::contract_name_of::<PipelineRun>(), "cli.pipeline-run"),
            (
                crate::contract_name_of::<PipelineFailuresParams>(),
                "cli.pipeline-failures-params",
            ),
            (
                crate::contract_name_of::<PipelineFailures>(),
                "cli.pipeline-failures",
            ),
            (
                crate::contract_name_of::<PipelineRetryParams>(),
                "cli.pipeline-retry-params",
            ),
            (
                crate::contract_name_of::<PipelineRetryResult>(),
                "cli.pipeline-retry-result",
            ),
        ];
        for (found, name) in expected {
            assert_eq!(found, Some(name));
            let schema = crate::find_contract(name).expect("已登记").schema();
            assert_eq!(schema["additionalProperties"], false, "{name} 拒绝未知字段");
        }
        // 嵌套类型不单独登记。
        assert_eq!(crate::contract_name_of::<SegmentStatus>(), None);
    }

    // REQ: PLT-019
    #[test]
    fn plt_019_enum_texts_are_stable() {
        let texts: Vec<String> = PipelineSegment::ALL
            .iter()
            .map(|segment| {
                serde_json::to_value(segment)
                    .expect("可序列化")
                    .as_str()
                    .expect("文本")
                    .to_string()
            })
            .collect();
        assert_eq!(texts, ["parse", "extract", "graph", "risk", "index", "llm"]);
        for segment in PipelineSegment::ALL {
            assert_eq!(
                serde_json::to_value(segment).expect("可序列化"),
                segment.as_str()
            );
        }
        assert_eq!(PipelineUntil::default(), PipelineUntil::Index);
        assert_eq!(
            serde_json::to_value(PipelineUntil::None).expect("可序列化"),
            "none"
        );
        assert_eq!(
            serde_json::to_value(WaitCondition::AwaitingPassword).expect("可序列化"),
            "awaiting_password"
        );
        for reason in [
            IndexFailureReason::SourceUnavailable,
            IndexFailureReason::IrUnreadable,
            IndexFailureReason::TargetTooLarge,
            IndexFailureReason::Integrity,
            IndexFailureReason::Internal,
        ] {
            assert_eq!(
                serde_json::to_value(reason).expect("可序列化"),
                reason.as_str()
            );
        }
    }

    // REQ: PLT-019、LLM-006
    #[test]
    fn plt_019_llm_006_reextract_hint_names_what_changed_and_who_waits() {
        let hint = ReextractHint {
            rules_changed: 12,
            missing_model_terms: 2,
            changed: vec![
                ChangedRuleSource {
                    id: "clairmap.model-dictionary.person".into(),
                    name: Some("模型词表（姓名）".into()),
                },
                ChangedRuleSource {
                    id: "example.systems".into(),
                    name: None,
                },
            ],
            waiting_risk: 1,
            ..Default::default()
        };
        assert_eq!(
            hint.message(),
            "模型词表（姓名）、example.systems变过，12 份资料要重抽，1 份资料的风险在等它们。还有 2 份没用上模型词表，重抽后可能认出更多。"
        );
        let hold = ReextractHint {
            rules_changed: 2,
            judgements_at_risk: true,
            ..Default::default()
        };
        assert!(
            hold.message().contains("先配好模型并测过再重抽"),
            "{}",
            hold.message()
        );
        let only_missing = ReextractHint {
            missing_model_terms: 3,
            ..Default::default()
        };
        assert_eq!(
            only_missing.message(),
            "还有 3 份没用上模型词表，重抽后可能认出更多。"
        );
        let changed = |count: usize| ReextractHint {
            rules_changed: 1,
            changed: (1..=count)
                .map(|n| ChangedRuleSource {
                    id: format!("example.d{n}"),
                    name: None,
                })
                .collect(),
            ..Default::default()
        };
        assert_eq!(
            changed(3).message(),
            "example.d1、example.d2、example.d3变过，1 份资料要重抽。"
        );
        assert_eq!(
            changed(5).message(),
            "example.d1、example.d2、example.d3等 5 项变过，1 份资料要重抽。"
        );
        let unreadable = ReextractHint {
            missing_model_terms: 3,
            dictionary_unreadable: true,
            ..changed(1)
        };
        assert_eq!(
            unreadable.message(),
            "example.d1变过，1 份资料要重抽。模型词表读不出来，现在不能重抽。由更新的程序写入时先升级；确认损坏时整层撤销词表，再重新收集。"
        );
    }

    // REQ: PLT-019
    #[test]
    fn plt_019_run_output_omits_false_flags_and_empty_lists() {
        let run = PipelineRun {
            segments: vec![SegmentRun {
                segment: PipelineSegment::Index,
                processed: 3,
                failed: 0,
                remaining: 0,
                state: SegmentState::Idle,
                op_id: None,
                waiting: Vec::new(),
                count_only: Vec::new(),
                blocked: None,
            }],
            caught_up: true,
            reextract: None,
            reparse_changed: None,
            unpublished: None,
            ocr_skipped: None,
            partly_read: None,
            not_read: None,
            budget_reached: false,
            status_secs: None,
            yielded: false,
            interrupted: false,
            registered_loss: None,
        };
        let value = serde_json::to_value(&run).expect("可序列化");
        assert!(value.get("budget_reached").is_none());
        assert!(value["segments"][0].get("waiting").is_none());
        let back: PipelineRun = serde_json::from_value(value).expect("可反序列化");
        assert_eq!(back, run);
        // 参数拒绝未知字段。
        assert!(
            serde_json::from_value::<PipelineRunParams>(serde_json::json!({"segments": ["parse"]}))
                .is_err()
        );
    }
}
