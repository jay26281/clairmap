//! 审计事件（LOG-001、LOG-002，见 docs/specs/log-events.md）。
//!
//! 审计事件只记录 ID、计数、枚举与哈希，不含明文内容或凭据。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::finding::{Disposition, DispositionReason, RiskRunMode};

/// 审计事件格式版本。
pub const AUDIT_EVENT_VERSION: u32 = 1;

/// 一条审计事件。同一条链内按 `seq` 连续编号，并以哈希链相连。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AuditEvent {
    /// 事件格式版本。
    pub schema_version: u32,
    /// 事件 ID（UUIDv7）。
    pub id: String,
    /// 本条链内的序号，从 1 开始，连续不跳号。
    pub seq: u64,
    /// 事件时间（RFC 3339，UTC）。
    pub time: String,
    /// 产生事件的客户端 ID。
    pub client_id: String,
    /// 所属项目；全局事件为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// 入口。
    pub via: Via,
    /// 动作。
    pub action: AuditAction,
    /// 结果。
    pub outcome: Outcome,
    /// 操作对象的 ID；不写名称或内容。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// 补充信息：只能是计数、ID、枚举、哈希等不含明文的值。
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub detail: Value,
    /// 上一条事件的哈希；链上第一条为 64 个 `0`。
    pub prev_hash: String,
    /// 本条事件的哈希：SHA-256(prev_hash ‖ 0x00 ‖ JCS(去掉 hash 字段后的事件))。
    pub hash: String,
}

/// 入口。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// 命令行。
    Cli,
    /// 图形界面。
    Gui,
    /// MCP。
    Mcp,
    /// 监控目录。
    Watch,
    /// 插件。
    Plugin,
    /// 多端同步。
    Sync,
    /// 本地 API。
    Api,
}

/// 审计动作（见 docs/specs/log-events.md 第 3 节）。新增动作只追加，不改已有含义。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AuditAction {
    /// 导入批次。
    Import,
    /// 新增随手记。
    NoteAdd,
    /// 编辑随手记。
    NoteEdit,
    /// 解析。
    Parse,
    /// 抽取。
    Extract,
    /// 模型调用。
    LlmCall,
    /// MCP 工具调用。
    McpCall,
    /// 遮挡模式下查看凭据明文（SEC-012）。
    Reveal,
    /// 导出。
    Export,
    /// 新建项目。
    ProjectCreate,
    /// 项目改名。
    ProjectRename,
    /// 归档项目。
    ProjectArchive,
    /// 彻底删除项目。
    ProjectDelete,
    /// 项目间迁移。
    DocumentMove,
    /// 配置变更。
    ConfigChange,
    /// 规则变更。
    RuleChange,
    /// 插件变更。
    PluginChange,
    /// 导出主密钥。
    KeyExport,
    /// 导入主密钥。
    KeyImport,
    /// 设备配对。
    SyncPair,
    /// 项目成员变更。
    SyncMemberChange,
    /// 同步数据收发。
    SyncTransfer,
    /// 中继转发。
    RelayForward,
    /// 检查点签名。
    Checkpoint,
    /// 开启或关闭遮挡模式（SEC-012）。
    MaskModeChange,
    /// 修改项目属性（PRJ-005）。
    ProjectEdit,
    /// 默认项目转为正式项目（PRJ-001）。
    ProjectPromote,
    /// 导出项目导出包（SEC-013）。
    ProjectExport,
    /// 导入项目导出包（SEC-013）。
    ProjectImport,
    /// 只写成员与完整成员之间的切换（SYN-010）。
    MemberModeChange,
    /// 发起全员销毁请求（SYN-013）。
    DestroyRequest,
    /// 成员确认销毁（SYN-013）。
    DestroyConfirm,
    /// 成员拒绝销毁（SYN-013）。
    DestroyDecline,
    /// 数据库迁移：每个模块的每个迁移步骤一条事件（ADR-0027 第 9 条）。`detail` 含 `module`、`from_version`、`to_version`。
    DbMigrate,
    /// 初始化：生成主密钥、客户端身份并建立全局库（PLT-005）。`detail` 含各步骤是否为本次新建。
    Init,
    /// 切换本机的当前项目（PRJ-004）。`target` 是新的当前项目的 ID。
    ProjectUse,
    /// 往项目的口令本里加一条候选口令（ADR-0036 D63 第 4 点，切片 5）。`target` 是项目的 ID；`detail` 只有 `index`
    /// （口令在口令本里的序号）与 `added`（是否真的加入），**没有口令**。
    PasswordAdd,
    /// 从项目的口令本里删条目（ADR-0036 D63 第 4 点，切片 5）。`target` 是项目的 ID；`detail` 只有 `removed`（删掉的条数），
    /// 按序号删时另有 `index`。
    PasswordRemove,
    /// 清空项目的 OCR 缓存（`parse clear-cache`，ADR-0038 D86 第 4 点，切片 7）。`target` 是项目的 ID；`detail` 只有
    /// `removed`（删掉的缓存项数），没有文档、图片与识别出的文字。
    OcrCacheClear,
    /// 模型配置的变更（`llm config-add`、`config-default`、`config-remove`，以及 `llm test` 写回档位；ADR-0041 D107–D109，
    /// LLM-001）。记在全局链；`detail` 有 `op`（add / default / remove / tier）、`config`（配置名）、`kind`（去向类别），
    /// 写回档位时另有 `tier`。**没有 API Key**，也没有 Base URL。
    LlmConfigChange,
    /// 模型任务队列的变更（入队、暂停、恢复、取消；ADR-0041 D111，LLM-009）。记在项目链；`target` 是项目 ID，`detail` 有
    /// `op` 与涉及的任务数 `jobs`，没有文档内容。
    LlmQueueChange,
    /// 项目检索索引的长操作（ADR-0044 D142）；不含查询或索引文本。
    SearchIndex,
    /// 显式跨项目检索的全局审计，只记范围和计数（PRJ-010）。
    SearchAll,
    /// 有界发布实体、关系及覆盖水位（D155）；只记计数。
    GraphProject,
    /// 单条签名实体决定（D149–D151）；不记录载荷或签名。
    EntityDecision,
    /// 注销随手记及其版本。
    NoteDelete,
    /// 注销文档的文件出处。
    DocumentDelete,
    /// 检查对象回收待办。
    ObjectGc,
    /// 创建、改名或注销问答会话。
    QaConversationChange,
    /// 项目问答轮次的长操作。
    QaTurn,
    /// 请求停止问答轮次。
    QaCancel,
    /// 问答查询的交付或拒绝。
    QaTool,
    /// 模型请求写出前的准入或拒绝。
    QaSend,
    /// 全局链上的模型启动名额或退避更新。
    LlmDispatch,
    /// 风险发现的人工处置，只记录操作与计数（D181）。
    FindingDecision,
    /// 项目风险分析的有界批次，只记录阶段与计数（D184）。
    RiskAnalyze,
    /// 人工设置资料分类，审计只记录分类代码、标签 ID 与计数。
    DocClassify,
}

/// 处置审计的固定操作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindingDecisionOp {
    Set,
    Clear,
}

/// 项目链上的处置明细。操作 ID 与签名处置日志对应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FindingDecisionDetail {
    pub op: FindingDecisionOp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disposition: Option<Disposition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<DispositionReason>,
    #[schemars(range(min = 1, max = 1000))]
    pub count: u32,
    #[schemars(length(min = 1, max = 1000))]
    pub operation_ids: Vec<String>,
}

/// 风险分析成功路径的长操作明细，失败由审计层写固定错误类别。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "phase", rename_all = "snake_case", deny_unknown_fields)]
pub enum RiskAnalyzeDetail {
    Begin {
        op_id: String,
        mode: RiskRunMode,
    },
    Done {
        op_id: String,
        mode: RiskRunMode,
        documents: u64,
        findings_new: u64,
        findings_changed: u64,
        findings_gone: u64,
        pending: u64,
        /// 本次标记失败的待办数（资料和实体）；没有失败时省略。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failed: Option<u64>,
        /// 本次装配风险规则和词典的毫秒数。旧事件省略。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rules_load_ms: Option<u64>,
        /// 从风险分析起表到第一次取得非空待办批的毫秒数。未取得批次时省略。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        first_batch_fetch_ms: Option<u64>,
        /// 风险分析因预算结束本次推进时为真，其他情形及旧事件省略。
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        budget_reached: bool,
    },
}

/// 结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// 成功。
    Success,
    /// 失败。
    Failure,
    /// 被策略拒绝。
    Denied,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::contract;
    vec![
        contract::<AuditEvent>("log.audit-event", AUDIT_EVENT_VERSION),
        contract::<FindingDecisionDetail>("log.finding-decision-detail", 1),
        contract::<RiskAnalyzeDetail>("log.risk-analyze-detail", 1),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grf_007_grf_008_risk_audit_details_are_structured() {
        let disposition = FindingDecisionDetail {
            op: FindingDecisionOp::Set,
            disposition: Some(Disposition::Fixed),
            reason: Some(DispositionReason::Rotated),
            count: 1,
            operation_ids: vec!["fixture-operation".into()],
        };
        let json = serde_json::to_value(disposition).unwrap();
        assert!(json.get("note").is_none());
        assert_eq!(json["op"], "set");
        assert_eq!(json["reason"], "rotated");
        let mut invalid = json;
        invalid["note"] = serde_json::json!("仅用于验证未知字段");
        assert!(serde_json::from_value::<FindingDecisionDetail>(invalid).is_err());

        let detail = RiskAnalyzeDetail::Begin {
            op_id: "fixture-batch".into(),
            mode: RiskRunMode::Incremental,
        };
        let json = serde_json::to_value(&detail).unwrap();
        assert_eq!(json["phase"], "begin");
        assert_eq!(json["mode"], "incremental");
        assert_eq!(
            serde_json::from_value::<RiskAnalyzeDetail>(json).unwrap(),
            detail
        );
        assert_eq!(
            serde_json::to_value(AuditAction::FindingDecision).unwrap(),
            "finding_decision"
        );
        assert_eq!(
            serde_json::to_value(AuditAction::RiskAnalyze).unwrap(),
            "risk_analyze"
        );
    }

    #[test]
    fn log_001_new_action_names_are_snake_case_and_events_roundtrip() {
        assert_eq!(
            serde_json::to_value(AuditAction::DbMigrate).unwrap(),
            serde_json::json!("db_migrate")
        );
        assert_eq!(
            serde_json::to_value(AuditAction::Init).unwrap(),
            serde_json::json!("init")
        );
        assert_eq!(
            serde_json::to_value(AuditAction::ProjectUse).unwrap(),
            serde_json::json!("project_use")
        );
        assert_eq!(
            serde_json::to_value(AuditAction::PasswordAdd).unwrap(),
            serde_json::json!("password_add")
        );
        assert_eq!(
            serde_json::to_value(AuditAction::PasswordRemove).unwrap(),
            serde_json::json!("password_remove")
        );
        assert_eq!(
            serde_json::to_value(AuditAction::OcrCacheClear).unwrap(),
            serde_json::json!("ocr_cache_clear")
        );
        assert_eq!(
            serde_json::to_value(AuditAction::LlmConfigChange).unwrap(),
            serde_json::json!("llm_config_change")
        );
        assert_eq!(
            serde_json::to_value(AuditAction::LlmQueueChange).unwrap(),
            serde_json::json!("llm_queue_change")
        );
        let event = AuditEvent {
            schema_version: AUDIT_EVENT_VERSION,
            id: "0190aaaa-0000-7000-8000-000000000001".to_string(),
            seq: 1,
            time: "2026-11-29T00:00:00.000Z".to_string(),
            client_id: "0190aaaa-0000-7000-8000-0000000000c1".to_string(),
            project_id: None,
            via: Via::Cli,
            action: AuditAction::DbMigrate,
            outcome: Outcome::Success,
            target: None,
            detail: serde_json::json!({ "module": "sys", "from_version": 0, "to_version": 1 }),
            prev_hash: "0".repeat(64),
            hash: "a".repeat(64),
        };
        let json = serde_json::to_value(&event).unwrap();
        // 可选字段为空时不输出：哈希输入据此省略，见 docs/specs/log-events.md 第 4 节
        assert!(json.get("project_id").is_none());
        assert!(json.get("target").is_none());
        assert_eq!(serde_json::from_value::<AuditEvent>(json).unwrap(), event);
    }
}
