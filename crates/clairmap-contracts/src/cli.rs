//! CLI `--json` 输出（PLT-009，见 docs/specs/command-api.md 第 2、3 节）。

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::entity::ProjectionStatus;

/// 输出信封格式版本。
pub const ENVELOPE_VERSION: u32 = 1;

pub(crate) const CONFIRMATION_PATTERN: &str = "^[A-Za-z0-9_-]{75}$";

pub(crate) fn confirmation_params_schema(schema: &mut schemars::Schema) {
    schema.insert(
        "if".into(),
        serde_json::json!({"required":["current"], "properties":{"current":{"const": true}}}),
    );
    schema.insert(
        "then".into(),
        serde_json::json!({
            "required":["current_confirmation"],
            "properties":{"current_confirmation":{"type":"string","pattern":CONFIRMATION_PATTERN}}
        }),
    );
    schema.insert(
        "else".into(),
        serde_json::json!({"properties":{"current_confirmation":{"type":"null"}}}),
    );
}

/// `--json` 时 stdout 输出的信封。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Envelope {
    /// 是否成功；批量操作部分失败时为 false，错误码为 `PARTIAL`。
    pub ok: bool,
    /// 结果数据，结构由各命令的输出类型决定。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    /// 错误信息。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorInfo>,
    /// 图谱详情或邻域仍待确认时的覆盖状态，`ok` 为真且无 `data`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection: Option<ProjectionStatus>,
    /// 警告。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// 命令的结构化提示与下一步建议。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advice: Vec<CommandAdvice>,
}

impl Envelope {
    /// 成功的信封。
    pub fn success(data: Value) -> Self {
        Self {
            ok: true,
            data: Some(data),
            error: None,
            projection: None,
            warnings: Vec::new(),
            advice: Vec::new(),
        }
    }

    /// 失败的信封。
    pub fn failure(error: ErrorInfo) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(error),
            projection: None,
            warnings: Vec::new(),
            advice: Vec::new(),
        }
    }

    /// 带结果数据的失败信封：批量操作部分失败（`PARTIAL`）与 `doctor` 发现错误级问题（`CHECK_FAILED`）时，
    /// `ok` 为 false，`data` 仍给出完整结果。
    pub fn failure_with_data(error: ErrorInfo, data: Value) -> Self {
        Self {
            ok: false,
            data: Some(data),
            error: Some(error),
            projection: None,
            warnings: Vec::new(),
            advice: Vec::new(),
        }
    }

    /// 成功返回尚待确认的图谱覆盖状态。
    pub fn pending_projection(projection: ProjectionStatus) -> Self {
        Self {
            ok: true,
            data: None,
            error: None,
            projection: Some(projection),
            warnings: Vec::new(),
            advice: Vec::new(),
        }
    }
}

/// 适配层可按代码呈现的提示。文本可直接显示，参数只放动作所需的标识、枚举与计数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CommandAdvice {
    /// 稳定的提示代码，如 `llm.test_needed`。
    pub code: String,
    /// 与入口无关的中文说明。
    pub message: String,
    /// 适配层解释该代码时需要的参数。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, Value>,
}

impl CommandAdvice {
    /// 一条不带参数的提示。
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            params: BTreeMap::new(),
        }
    }

    /// 附动作所需的参数。调用方只给经过校验的标识、枚举与计数。
    pub fn with_param(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.params.insert(key.into(), value.into());
        self
    }
}

fn split_advice_condition() -> Value {
    let renewal_fields =
        ["current_confirmation", "current_confirmation_deadline_ms"].map(|field| {
            serde_json::json!({
                "required": ["confirmation_reason", field],
                "properties": {"confirmation_reason": {"const": "expired"}}
            })
        });
    serde_json::json!({"anyOf": [
        {"properties": {"code": {"const": "ENTITY_ID_SPLIT"}}},
        {"required": ["advice"], "properties": {
            "code": {"const": "CONFLICT"},
            "advice": {"type": "object", "required": ["code", "params"], "properties": {
                "code": {"const": "entity.confirmation_rejected"},
                "params": {"type": "object", "anyOf": renewal_fields}
            }}
        }}
    ]})
}

/// 错误信息。`message` 与 `hint` 不得包含明文内容或凭据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(extend(
    "if" = split_advice_condition(),
    "then" = serde_json::json!({
        "required": ["advice"],
        "properties": {"advice": {
            "type": "object",
            "required": ["params"],
            "properties": {"params": {
                "required": ["successor_entity_ids"],
                "dependentRequired": {"current_confirmation_deadline_ms": ["current_confirmation"]},
                "if": {
                    "required": ["can_confirm_current"],
                    "properties": {"can_confirm_current": {"const": true}}
                },
                "then": {
                    "anyOf": [
                        {"required": ["current_entity_id"]},
                        {"properties": {"successor_entity_ids": {"minItems": 1}}}
                    ]
                },
                "properties": {
                    "successor_entity_ids": {
                        "type": "array",
                        "uniqueItems": true,
                        "items": {"type": "string", "pattern": "^ent_[0-9a-f]{32}$"}
                    },
                    "current_entity_id": {"type": "string", "pattern": "^ent_[0-9a-f]{32}$"},
                    "requested_entity_id": {"type": "string", "pattern": "^ent_[0-9a-f]{32}$"},
                    "can_confirm_current": {"type": "boolean"},
                    "current_confirmation": {"type":"string", "pattern": CONFIRMATION_PATTERN},
                    "current_confirmation_deadline_ms": {
                        "type": "integer", "minimum": 0, "maximum": 9_007_199_254_740_991_u64
                    }
                }
            }}
        }}
    })
))]
pub struct ErrorInfo {
    /// 错误码。
    pub code: ErrorCode,
    /// 面向用户的说明。
    pub message: String,
    /// 修复建议。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// 结构化的修复建议。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advice: Option<Box<CommandAdvice>>,
}

/// 错误码。与退出码一一对应，一经发布不再改变含义。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    /// 内部错误。
    Internal,
    /// 参数或用法错误。
    Usage,
    /// 对象不存在。
    NotFound,
    /// 冲突，如重名项目。
    Conflict,
    /// 被策略拒绝。
    Denied,
    /// 完整性错误：解密失败、哈希链断裂、密钥文件损坏。
    Integrity,
    /// 沙箱等级低于配置的最低等级。
    SandboxUnavailable,
    /// 批量操作部分失败。
    Partial,
    /// 自检发现错误级问题（`doctor`）。
    CheckFailed,
    /// 问答模型调用、工具角色或输出校验失败。
    QaModelFailed,
    /// 问答超出截止时间。
    QaTimeout,
    /// 问答预算或必需输入的容量不足。
    QaLimit,
    /// 旧实体编号的活支持已拆到其他实体。
    EntityIdSplit,
}

impl ErrorCode {
    /// 对应的进程退出码。
    pub const fn exit_code(self) -> u8 {
        match self {
            Self::Internal => 1,
            Self::Usage => 2,
            Self::NotFound => 3,
            Self::Conflict => 4,
            Self::Denied => 5,
            Self::Integrity => 6,
            Self::SandboxUnavailable => 7,
            Self::Partial => 10,
            Self::CheckFailed => 11,
            Self::QaModelFailed => 12,
            Self::QaTimeout => 13,
            Self::QaLimit => 14,
            Self::EntityIdSplit => 15,
        }
    }
}

/// `version` 命令的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VersionInfo {
    /// 产品名。
    pub product: String,
    /// 产品版本。
    pub version: String,
    /// 各契约的主版本。
    pub contracts: Vec<ContractVersion>,
}

/// 一个契约的名称与主版本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContractVersion {
    /// 契约名称。
    pub name: String,
    /// 主版本。
    pub version: u32,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::contract;
    vec![
        contract::<Envelope>("cli.envelope", ENVELOPE_VERSION),
        contract::<CommandAdvice>("cli.command-advice", ENVELOPE_VERSION),
        contract::<VersionInfo>("cli.version-info", ENVELOPE_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_006_envelope_has_documented_shape() {
        let ok =
            serde_json::to_value(Envelope::success(serde_json::json!({ "n": 1 }))).expect("序列化");
        assert_eq!(ok, serde_json::json!({ "ok": true, "data": { "n": 1 } }));

        let failure = Envelope::failure(ErrorInfo {
            advice: None,
            code: ErrorCode::NotFound,
            message: "项目不存在".into(),
            hint: None,
        });
        let failure = serde_json::to_value(failure).expect("序列化");
        assert_eq!(failure["ok"], serde_json::json!(false));
        assert_eq!(failure["error"]["code"], "NOT_FOUND");
        assert_eq!(ErrorCode::NotFound.exit_code(), 3);
    }

    #[test]
    fn plt_009_exit_codes_are_stable_and_unique() {
        // 退出码一经发布不再改变含义，新增只能追加（command-api.md 第 3 节）。
        let table = [
            (ErrorCode::Internal, "INTERNAL", 1),
            (ErrorCode::Usage, "USAGE", 2),
            (ErrorCode::NotFound, "NOT_FOUND", 3),
            (ErrorCode::Conflict, "CONFLICT", 4),
            (ErrorCode::Denied, "DENIED", 5),
            (ErrorCode::Integrity, "INTEGRITY", 6),
            (ErrorCode::SandboxUnavailable, "SANDBOX_UNAVAILABLE", 7),
            (ErrorCode::Partial, "PARTIAL", 10),
            (ErrorCode::CheckFailed, "CHECK_FAILED", 11),
            (ErrorCode::QaModelFailed, "QA_MODEL_FAILED", 12),
            (ErrorCode::QaTimeout, "QA_TIMEOUT", 13),
            (ErrorCode::QaLimit, "QA_LIMIT", 14),
            (ErrorCode::EntityIdSplit, "ENTITY_ID_SPLIT", 15),
        ];
        let mut seen = std::collections::HashSet::new();
        for (code, name, exit) in table {
            assert_eq!(code.exit_code(), exit, "{name} 的退出码");
            assert_eq!(serde_json::to_value(code).expect("序列化"), name);
            assert!(seen.insert(exit), "退出码重复：{exit}");
        }
    }

    #[test]
    fn plt_009_failure_with_data_keeps_both() {
        let envelope = Envelope::failure_with_data(
            ErrorInfo {
                advice: None,
                code: ErrorCode::CheckFailed,
                message: "自检发现 1 个错误".into(),
                hint: None,
            },
            serde_json::json!({ "findings": [] }),
        );
        let value = serde_json::to_value(envelope).expect("序列化");
        assert_eq!(value["ok"], serde_json::json!(false));
        assert_eq!(value["error"]["code"], "CHECK_FAILED");
        assert!(value["data"]["findings"].is_array());
    }
}
