//! 项目问答的参数、历史与调用专属流（ADR-0050 D167）。
//! 含用户、资料或模型文本的类型不实现 `Debug`，避免误写日志。

use schemars::{JsonSchema, Schema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::common::Hlc;
use crate::llm_cmd::{LlmKind, LlmProtocol, StructuredMode};
use crate::location::{LocateWindow, SourceLocation};

/// 流事件的序列化上限，调用方在发送前按 UTF-8 字节数检查。
pub const STREAM_EVENT_MAX_BYTES: usize = 4 * 1024;
/// 问答开轮时直接交付的解析块选区原文上限。
pub const SELECTION_MAX_BYTES: usize = 1024;
pub const SELECTION_MAX_LOCATIONS: usize = 24;

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaCreateParams {
    pub project: Option<String>,
    /// 去首尾空白后须为单行非空标题，最多 256 UTF-8 字节，缺省为“新对话”。
    #[schemars(length(min = 1, max = 256), extend("x-untrusted" = true))]
    pub title: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaListParams {
    pub project: Option<String>,
    /// 缺省 20 条。
    #[schemars(range(min = 1, max = 100))]
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(transform = show_choices)]
pub struct QaShowParams {
    pub project: Option<String>,
    pub conversation_id: String,
    /// 指定单轮时不能同时分页。
    pub turn: Option<String>,
    /// 缺省 20 条。
    #[schemars(range(min = 1, max = 100))]
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

fn show_choices(schema: &mut Schema) {
    schema.insert(
        "not".into(),
        json!({
            "required": ["turn"],
            "properties": {"turn": {"type": "string"}},
            "anyOf": [
                {"required": ["limit"], "properties": {"limit": {"type": "integer"}}},
                {"required": ["cursor"], "properties": {"cursor": {"type": "string"}}}
            ]
        }),
    );
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaRenameParams {
    pub project: Option<String>,
    pub conversation_id: String,
    /// 与创建会话使用同一标题约束。
    #[schemars(length(min = 1, max = 256), extend("x-untrusted" = true))]
    pub title: String,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaDeleteParams {
    pub project: Option<String>,
    pub conversation_id: String,
    #[serde(default)]
    pub yes: bool,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(transform = ask_choices)]
#[schemars(transform = crate::cli::confirmation_params_schema)]
pub struct QaAskParams {
    /// 明确选择拆分去向存疑时的当前一方。重试也须单独选择。
    #[serde(default)]
    pub current: bool,
    /// 本次拆分拒绝签发的凭据，只确认匹配的请求。
    #[schemars(extend("pattern" = crate::cli::CONFIRMATION_PATTERN))]
    pub current_confirmation: Option<String>,
    pub project: Option<String>,
    pub conversation_id: String,
    #[schemars(extend("x-untrusted" = true))]
    pub config: Option<String>,
    /// 桌面发送前显示的配置。其它适配层可省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_model: Option<QaModelTarget>,
    /// 从 CLI 的安全输入或 GUI 取得，须有可见字符，最多 8 KiB UTF-8。
    #[schemars(length(min = 1, max = 8192), extend("x-untrusted" = true))]
    pub question: Option<String>,
    /// 原轮 ID。与新问题及关于锚点互斥。
    pub retry_of: Option<String>,
    pub about: Option<QaAbout>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaModelTarget {
    /// 配置列表中的标识。同名替换会取得新标识。
    pub config_id: String,
    /// 配置列表中的规范化端点，与配置 ID 一起核对。桌面发送时须提供。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub base_url: Option<String>,
    /// 用户看到的是应用当前默认配置，发送时也须核对默认设置。
    pub use_default: bool,
}

fn ask_choices(schema: &mut Schema) {
    schema.insert(
        "oneOf".into(),
        json!([
            {
                "required": ["question"],
                "properties": {"question": {"type": "string"}, "retry_of": {"type": "null"}}
            },
            {
                "required": ["retry_of"],
                "properties": {
                    "retry_of": {"type": "string"},
                    "question": {"type": "null"},
                    "about": {"type": "null"}
                }
            }
        ]),
    );
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum QaAbout {
    Document {
        id: String,
    },
    Mention {
        id: String,
    },
    Entity {
        id: String,
    },
    Relation {
        id: String,
    },
    /// 块选区使用带资料修订、解析代次、块 ID、字段和非空 UTF-8 字节区间的锚点。
    /// 核心复核后读取至多 1024 字节的选区原文。
    SourceLocation {
        location: Box<SourceLocation>,
    },
    /// 同一项目的块选区（如表格同行的单元格），按传入顺序读取，合计最多 1024 字节。
    SourceLocations {
        #[schemars(length(min = 1, max = 24))]
        locations: Vec<SourceLocation>,
    },
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaCancelParams {
    pub project: Option<String>,
    pub turn_id: String,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaCiteParams {
    pub project: Option<String>,
    pub turn_id: String,
    pub citation_id: QaCitationId,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaConversation {
    pub project_id: String,
    pub conversation_id: String,
    #[schemars(extend("x-untrusted" = true))]
    pub title: String,
    pub created_hlc: Hlc,
    pub updated_hlc: Hlc,
    pub turn_count: u64,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaList {
    pub conversations: Vec<QaConversation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaShow {
    pub conversation: QaConversation,
    pub turns: Vec<QaTurn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaDelete {
    pub conversation_id: String,
    pub deleted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QaCancelState {
    Requested,
    AlreadyRequested,
    Finished,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaCancel {
    pub turn_id: String,
    pub state: QaCancelState,
}

/// 本轮签发的不透明句柄，必须与轮 ID 一起校验。
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct QaCitationId(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QaSourceKind {
    Document,
    Mention,
    Entity,
    Relation,
    SourceLocation,
}

/// 历史和点开引用共用状态。失效时只返回句柄和固定提示。
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum QaCitation {
    Exact {
        citation_id: QaCitationId,
        source_type: QaSourceKind,
        object_id: String,
        location: Box<SourceLocation>,
        /// 打开引用时在活快照取得的原文窗口。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<Box<LocateWindow>>,
        /// 表格行的所有单元格锚点，按原文顺序排列。
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        row_locations: Vec<SourceLocation>,
        /// 打开表格行引用时，在同一活快照核实的一整行窗口。
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        row_windows: Vec<LocateWindow>,
    },
    Unavailable {
        citation_id: QaCitationId,
        hint: QaCitationHint,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum QaCitationHint {
    #[serde(rename = "来源已不可用")]
    SourceUnavailable,
}

/// 陈述中的引用必须来自同一轮，至少有一条。
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaSegment {
    #[schemars(length(min = 1), extend("x-untrusted" = true))]
    pub text: String,
    #[schemars(length(min = 1))]
    pub citation_ids: Vec<QaCitationId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QaAnswerKind {
    /// 已提交事实段。此状态不评定答案是否完整或是否答到题意。
    Answered,
    Insufficient,
    Limited,
}

/// 仅在已有具体缺口时给出用户可见的状态标签。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QaAnswerLabel {
    Insufficient,
    Limited,
}

/// 给人显示的固定缺口类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QaGap {
    InsufficientEvidence,
    IndexIncomplete,
    ResultsTruncated,
    ContextTruncated,
    BudgetExceeded,
    ProjectionIncomplete,
    SourceUnparsed,
    QueryIncomplete,
    ToolUnavailable,
    SourceUnavailable,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaAnswer {
    /// 保留事实段提交状态，界面使用 label 展示已知的局限。
    pub kind: QaAnswerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<QaAnswerLabel>,
    pub segments: Vec<QaSegment>,
    pub gaps: Vec<QaGap>,
}

impl QaAnswer {
    pub fn label(kind: QaAnswerKind, gaps: &[QaGap]) -> Option<QaAnswerLabel> {
        if gaps.is_empty() {
            return None;
        }
        Some(match kind {
            QaAnswerKind::Insufficient => QaAnswerLabel::Insufficient,
            _ => QaAnswerLabel::Limited,
        })
    }
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaQuerySummary {
    pub tool: String,
    #[schemars(extend("x-untrusted" = true))]
    pub conditions: std::collections::BTreeMap<String, Value>,
    pub result_count: u64,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QaTurnStatus {
    Running,
    Completed,
    Cancelled,
    TimedOut,
    Failed,
    Interrupted,
}

/// 已提交的状态。运行中不产生终态事件或错误详情。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QaTerminalStatus {
    Completed,
    Cancelled,
    TimedOut,
    Failed,
    Interrupted,
}

/// 安全的终止原因，适配层按类别选择固定文案。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QaReason {
    Cancelled,
    Interrupted,
    Timeout,
    BudgetExceeded,
    SourceChanged,
    ConfigurationChanged,
    TemplateUnavailable,
    GateOnline,
    ModelUnavailable,
    ModelFailed,
    InvalidOutput,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaCounts {
    pub model_attempts: u32,
    pub tool_attempts: u32,
    /// 本轮工具实际读到的原文字节，同一来源修订下重叠的区间只计一次。
    pub read_bytes: u64,
    /// 准入的工具回包编码字节，含信封与 JSON 转义。
    pub admitted_bytes: u64,
    pub truncated: bool,
    pub citation_count: u32,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaModel {
    pub config_id: String,
    #[schemars(extend("x-untrusted" = true))]
    pub config_name: String,
    pub protocol: LlmProtocol,
    #[schemars(extend("x-untrusted" = true))]
    pub model: String,
    pub destination: LlmKind,
    pub structured: StructuredMode,
    pub template_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval: Option<QaRetrievalVersion>,
    pub parameters: QaModelParameters,
}

/// 本轮实际使用的检索算法、词组表与工具契约版本。
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaRetrievalVersion {
    pub project_text_version: String,
    pub synonym_version: String,
    pub tool_contract_version: String,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaModelParameters {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<i64>,
    pub context_tokens: u32,
    pub max_output_tokens: u32,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(transform = turn_answer)]
pub struct QaTurn {
    pub project_id: String,
    pub conversation_id: String,
    pub turn_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_of: Option<String>,
    #[schemars(extend("x-untrusted" = true))]
    pub question: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<QaAbout>,
    pub status: QaTurnStatus,
    pub model: QaModel,
    pub egress_attempted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<QaReason>,
    pub elapsed_ms: u64,
    pub counts: QaCounts,
    /// 只有已成功提交的轮返回答案。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<QaAnswer>,
    pub citations: Vec<QaCitation>,
    pub queries: Vec<QaQuerySummary>,
}

fn turn_answer(schema: &mut Schema) {
    schema.insert(
        "if".into(),
        json!({"properties": {"status": {"const": "completed"}}}),
    );
    schema.insert(
        "then".into(),
        json!({"required": ["answer"], "properties": {"answer": {"type": "object"}}}),
    );
    schema.insert(
        "else".into(),
        json!({"properties": {"answer": {"type": "null"}}}),
    );
}

/// 已接受并已提交终态的调用可在结果信封中附上此结构。
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaTerminal {
    pub project_id: String,
    pub conversation_id: String,
    pub turn_id: String,
    pub status: QaTerminalStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<QaReason>,
    pub counts: QaCounts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QaPhase {
    Waiting,
    Querying,
    Generating,
}

/// 模型服务还在读提示、没开始作答时的进度。不带任何提示内容。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QaReading {
    /// 读完的百分比；服务只发心跳、没报进度时缺省。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 100))]
    pub percent: Option<u8>,
}

/// `seq` 由核心在单轮流内严格递增。终态提交后才发送 `finished`。
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum QaStreamEvent {
    Started {
        project_id: String,
        conversation_id: String,
        turn_id: String,
        seq: u64,
    },
    Phase {
        project_id: String,
        conversation_id: String,
        turn_id: String,
        seq: u64,
        phase: QaPhase,
        counts: QaCounts,
        /// 有值表示模型还在读资料；缺省表示服务没报过，或已经开始回话。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reading: Option<QaReading>,
    },
    Segment {
        project_id: String,
        conversation_id: String,
        turn_id: String,
        seq: u64,
        segment: QaSegment,
    },
    Finished {
        project_id: String,
        conversation_id: String,
        turn_id: String,
        seq: u64,
        status: QaTerminalStatus,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<QaReason>,
        counts: QaCounts,
    },
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::{cli::ENVELOPE_VERSION as V, contract};
    vec![
        contract::<QaCreateParams>("cli.qa-create-params", V),
        contract::<QaListParams>("cli.qa-list-params", V),
        contract::<QaShowParams>("cli.qa-show-params", V),
        contract::<QaRenameParams>("cli.qa-rename-params", V),
        contract::<QaDeleteParams>("cli.qa-delete-params", V),
        contract::<QaAskParams>("cli.qa-ask-params", V),
        contract::<QaCancelParams>("cli.qa-cancel-params", V),
        contract::<QaCiteParams>("cli.qa-cite-params", V),
        contract::<QaConversation>("cli.qa-conversation", V),
        contract::<QaList>("cli.qa-list", V),
        contract::<QaShow>("cli.qa-show", V),
        contract::<QaDelete>("cli.qa-delete", V),
        contract::<QaTurn>("cli.qa-turn", V),
        contract::<QaCancel>("cli.qa-cancel", V),
        contract::<QaCitation>("cli.qa-citation", V),
        contract::<QaTerminal>("cli.qa-terminal", V),
        contract::<QaStreamEvent>("cli.qa-stream-event", V),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_006_qa_golden_schemas_match_generated_contracts() {
        macro_rules! golden {
            ($name:literal) => {{
                let contract = crate::find_contract($name).expect("契约已登记");
                let actual = contract.schema();
                let mut expected: Value = serde_json::from_str(include_str!(concat!(
                    "../../../schemas/",
                    $name,
                    ".v1.schema.json"
                )))
                .expect("Schema 金样可读");
                assert_eq!(
                    expected.as_object_mut().unwrap().remove("$id").unwrap(),
                    concat!("urn:clairmap:schema:", $name, ":v1")
                );
                assert_eq!(actual, expected, "{}", $name);
                expected
            }};
        }
        let ask = golden!("cli.qa-ask-params");
        let fields = ask["properties"].as_object().unwrap();
        assert!(!fields.contains_key("stdin") && !fields.contains_key("retry"));
        assert_eq!(fields["question"]["x-untrusted"], true);
        assert_eq!(ask["oneOf"][0]["required"], json!(["question"]));
        assert_eq!(ask["oneOf"][1]["required"], json!(["retry_of"]));
        assert_eq!(ask["oneOf"][1]["properties"]["about"]["type"], "null");
        assert_eq!(ask["additionalProperties"], false);

        let stream = golden!("cli.qa-stream-event");
        let variants = stream["oneOf"].as_array().unwrap();
        assert_eq!(variants.len(), 4);
        for (variant, tag) in variants
            .iter()
            .zip(["started", "phase", "segment", "finished"])
        {
            assert_eq!(variant["properties"]["type"]["const"], tag);
            for required in ["project_id", "conversation_id", "turn_id", "seq"] {
                assert!(
                    variant["required"]
                        .as_array()
                        .unwrap()
                        .contains(&json!(required))
                );
            }
            assert_eq!(variant["additionalProperties"], false);
        }
        assert_eq!(
            stream["$defs"]["QaSegment"]["properties"]["text"]["x-untrusted"],
            true
        );
        assert_eq!(
            stream["$defs"]["QaSegment"]["properties"]["citation_ids"]["minItems"],
            1
        );
        assert!(
            !stream["$defs"]["QaTerminalStatus"]["enum"]
                .as_array()
                .unwrap()
                .contains(&json!("running"))
        );

        let cite = golden!("cli.qa-citation");
        assert_eq!(
            cite["oneOf"][0]["properties"]["location"]["$ref"],
            "#/$defs/SourceLocation"
        );
        assert_eq!(
            cite["oneOf"][1]["properties"]["state"]["const"],
            "unavailable"
        );
        assert!(cite["oneOf"][1]["properties"].get("location").is_none());
        assert_eq!(
            golden!("cli.qa-turn")["then"]["required"],
            json!(["answer"])
        );
        assert_eq!(
            golden!("cli.qa-terminal")["properties"]["status"]["$ref"],
            "#/$defs/QaTerminalStatus"
        );
    }

    #[test]
    fn llm_007_qa_stream_and_unavailable_citation_keep_wire_shapes() {
        let event = json!({
            "type": "segment",
            "project_id": "p",
            "conversation_id": "c",
            "turn_id": "t",
            "seq": 3,
            "segment": {"text": "示例陈述", "citation_ids": ["r1"]}
        });
        let round_trip = serde_json::from_value::<QaStreamEvent>(event.clone()).unwrap();
        assert_eq!(serde_json::to_value(round_trip).unwrap(), event);
        let mut extra_field = event.clone();
        extra_field["provider_output"] = json!("示例文本");
        assert!(serde_json::from_value::<QaStreamEvent>(extra_field).is_err());
        let counts = json!({"model_attempts":1,"tool_attempts":0,"read_bytes":0,
            "admitted_bytes":0,"truncated":false,"citation_count":0});
        for reading in [None, Some(json!({})), Some(json!({"percent":40}))] {
            let mut phase = json!({"type":"phase","project_id":"p","conversation_id":"c",
                "turn_id":"t","seq":2,"phase":"waiting","counts":counts});
            if let Some(reading) = reading {
                phase["reading"] = reading;
            }
            let round_trip = serde_json::from_value::<QaStreamEvent>(phase.clone()).unwrap();
            assert_eq!(serde_json::to_value(round_trip).unwrap(), phase);
        }
        let unavailable = serde_json::to_value(QaCitation::Unavailable {
            citation_id: QaCitationId("r1".into()),
            hint: QaCitationHint::SourceUnavailable,
        })
        .unwrap();
        assert_eq!(
            unavailable,
            json!({"state": "unavailable", "citation_id": "r1", "hint": "来源已不可用"})
        );
    }
}
