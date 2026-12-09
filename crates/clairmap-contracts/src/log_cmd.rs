//! 日志命令的参数与输出：`log query`（LOG-007）与 `log verify`（LOG-002），见 docs/specs/command-api.md 第 13 节、
//! docs/specs/log-events.md 第 4.5、4.6 节与 ADR-0033 第 3、4 节。
//!
//! 输出里只有作用域、序号、时间、ID、枚举与计数：审计事件本来就不含明文（log-events.md 第 5 节），
//! `log query` 也不输出哈希（那是 `log verify` 的事）。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::audit::{Outcome, Via};

/// `log query` 的参数。
///
/// 范围三选一：缺省（或 `project`）查一个项目的链，`global` 查全局链，`all` 查全局链加全部可读项目的链；
/// 同时给出两种以上是 `USAGE`。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogQueryParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 改查全局链（项目增删、配置、初始化等全局事件）。
    #[serde(default)]
    pub global: bool,
    /// 查全局链加全部可读项目的链（显式选择才跨项目，PRJ-003）。
    #[serde(default)]
    pub all: bool,
    /// 只列这些动作（审计动作名，如 `import`、`project_create`），可重复，取“或”；不认识的动作名是 `USAGE`。
    #[serde(default)]
    pub action: Vec<String>,
    /// 只列这个入口的事件。
    #[serde(default)]
    pub via: Option<Via>,
    /// 只列这种结果的事件。
    #[serde(default)]
    pub outcome: Option<Outcome>,
    /// 起点（含）：RFC 3339（`Z` 或数字时区偏移）、日期 `YYYY-MM-DD`（当天 UTC 零点），或相对写法 `<n>d`、`<n>h`、`<n>m`（多久之前）。
    #[serde(default)]
    pub since: Option<String>,
    /// 终点（不含），写法同 `since`。
    #[serde(default)]
    pub until: Option<String>,
    /// 最早的在前；缺省最新的在前。
    #[serde(default)]
    pub oldest_first: bool,
    /// 最多列出的事件数；缺省 50，上限 1000。
    #[serde(default)]
    pub limit: Option<u32>,
    /// 跳过前面的若干条（分页）；缺省 0。
    #[serde(default)]
    pub offset: Option<u32>,
}

/// `log query` 查询了哪些链。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LogRange {
    /// 一个项目的链（缺省为当前项目）。
    Project,
    /// 全局链。
    Global,
    /// 全局链加全部可读项目的链。
    All,
}

/// 一条审计事件（`log query` 的输出行）。不含事件 ID 与哈希。
///
/// `via`、`action`、`outcome` 保持为文本：较新的程序写入的新取值也能列出。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LogEntry {
    /// 链的作用域：`global` 或 `project:<项目 ID>`。
    pub scope: String,
    /// 链内序号。
    pub seq: u64,
    /// 事件时间（RFC 3339，UTC，三位毫秒）。
    pub time: String,
    /// 产生事件的客户端 ID。
    pub client_id: String,
    /// 所属项目；全局事件省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// 入口。
    pub via: String,
    /// 动作。
    pub action: String,
    /// 结果：`success`、`failure`、`denied`。
    pub outcome: String,
    /// 操作对象的 ID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// 补充信息：只有计数、ID、枚举与哈希（log-events.md 第 5 节）；没有时省略。
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub detail: Value,
}

/// 打不开一条链的原因类别。只是类别，不含路径以外的任何内容。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChainIssue {
    /// 项目密钥文件缺失、格式不对，或由另一把主密钥包裹。
    KeyUnavailable,
    /// 库打不开：密钥不对或文件已损坏（不区分），或库的身份不符。
    Integrity,
    /// 库被其他进程长时间占用。
    Busy,
    /// 库文件不存在或无法打开（路径、权限、磁盘）。
    CannotOpen,
    /// 其他原因。
    Other,
}

/// `--all` 时没能读取的一条链。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SkippedChain {
    /// 链的作用域：`project:<项目 ID>`。
    pub scope: String,
    /// 原因类别。
    pub reason: ChainIssue,
}

/// `log query` 的输出。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LogQueryResult {
    /// 查询的范围。
    pub range: LogRange,
    /// 范围为 `project` 时是哪个项目。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// 符合条件的事件总数（不受 `limit`、`offset` 影响）。
    pub total: u64,
    /// 本页从第几条开始（0 起）。
    pub offset: u32,
    /// 本页最多几条。
    pub limit: u32,
    /// 是否最早的在前。
    pub oldest_first: bool,
    /// 本页的事件。跨链时按（时间，作用域，序号）排序，方向随 `oldest_first`。
    pub events: Vec<LogEntry>,
    /// `--all` 时没能读取的链（作用域与原因类别）；为空时省略。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedChain>,
}

/// `log verify` 的参数：无。它总是校验本机全部审计链（全局链加全部正常或已归档的项目），不提供范围选项。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogVerifyParams {}

/// 一条链的结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChainStatus {
    /// 完整：哈希链从头到尾对得上，全部检查点有效。
    Intact,
    /// 有断点（见 `first_break`）。
    Broken,
    /// 打不开，没能校验（见 `issue`）。
    Unreadable,
}

/// 断点的原因（log-events.md 第 4.6 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BreakReason {
    /// 序号不连续：有事件被删除或插入。序号是应该出现而没出现的那个。
    SeqGap,
    /// `prev_hash` 与上一条事件的 `hash` 不一致。
    PrevHashMismatch,
    /// 按内容重算的哈希与存储的不一致：内容被改动。
    HashMismatch,
    /// 这一行无法还原为事件（列类型不对、`detail` 不是合法 JSON、含浮点数等）。
    MalformedRow,
    /// 链头与最后一条事件不一致：尾部被截断，或链头被改动。序号是第一个缺失的序号。
    HeadMismatch,
    /// 链头记录的最后检查点序号与事件不一致。
    HeadCheckpointMismatch,
    /// 检查点的 `detail` 不合规：字段缺失或多余、类型不对、`key_id` 不是 64 位小写十六进制、签名不是 64 字节的 base64。
    CheckpointMalformed,
    /// 检查点的覆盖范围不对：`upto_seq` 不等于检查点自己的序号减一。
    CheckpointRange,
    /// 签名密钥不是本机设备：`key_id` 不等于本机设备签名公钥的指纹。
    CheckpointForeignKey,
    /// 签名无效（严格验证不通过）。
    CheckpointBadSignature,
}

/// 第一处断点。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChainBreakInfo {
    /// 断点所在的序号。
    pub seq: u64,
    /// 原因。
    pub reason: BreakReason,
}

/// 一条链的校验结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChainVerification {
    /// 链的作用域：`global` 或 `project:<项目 ID>`。
    pub scope: String,
    /// 结论。
    pub status: ChainStatus,
    /// 链上的事件数（打不开时为 0）。
    pub events: u64,
    /// 有效的检查点个数（结果为 `success` 的检查点事件；打不开时为 0）。为 0 表示这条链还没有检查点，不算失败。
    pub checkpoints: u64,
    /// 最后一个检查点之后的事件数：这些事件只受哈希链保护，还没有签名覆盖（没有检查点时等于事件数）。
    pub events_after_checkpoint: u64,
    /// 第一处断点；完整或打不开时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_break: Option<ChainBreakInfo>,
    /// 打不开的原因类别；只在 `status` 为 `unreadable` 时出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<ChainIssue>,
}

/// `log verify` 的计数汇总。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LogVerifySummary {
    /// 校验的链数。
    pub chains: u32,
    /// 完整的链数。
    pub intact: u32,
    /// 有断点的链数。
    pub broken: u32,
    /// 打不开的链数。
    pub unreadable: u32,
    /// 完整但还没有检查点的链数（不算失败）。
    pub without_checkpoint: u32,
}

/// `log verify` 的输出。任何一条链不完整或打不开时命令以 `INTEGRITY` 失败，但这份结果照常给全。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LogVerifyReport {
    /// 本机设备签名公钥的指纹（SHA-256，64 个小写十六进制字符）：检查点的 `key_id` 应当等于它。
    pub device_key_id: String,
    /// 每条链的结果：全局链在前，项目链按项目 ID 排序。
    pub chains: Vec<ChainVerification>,
    /// 计数汇总。
    pub summary: LogVerifySummary,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::cli::ENVELOPE_VERSION;
    use crate::contract;
    vec![
        contract::<LogQueryParams>("cli.log-query-params", ENVELOPE_VERSION),
        contract::<LogQueryResult>("cli.log-query-result", ENVELOPE_VERSION),
        contract::<LogVerifyParams>("cli.log-verify-params", ENVELOPE_VERSION),
        contract::<LogVerifyReport>("cli.log-verify-report", ENVELOPE_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: LOG-007
    #[test]
    fn log_007_query_params_reject_unknown_fields_and_accept_an_empty_object() {
        let empty: LogQueryParams = serde_json::from_value(serde_json::json!({})).expect("空对象");
        assert_eq!(empty, LogQueryParams::default());
        assert!(
            serde_json::from_value::<LogQueryParams>(serde_json::json!({ "type": ["import"] }))
                .is_err(),
            "需求附录 A 草案里的 --type 已改名为 --action"
        );
        let typed: LogQueryParams = serde_json::from_value(serde_json::json!({
            "action": ["import", "note_add"], "via": "mcp", "outcome": "denied", "limit": 10
        }))
        .expect("合规参数");
        assert_eq!(typed.via, Some(Via::Mcp));
        assert_eq!(typed.outcome, Some(Outcome::Denied));
        assert!(
            serde_json::from_value::<LogVerifyParams>(serde_json::json!({ "all": true })).is_err()
        );
    }

    // REQ: LOG-002
    #[test]
    fn log_002_break_reasons_and_statuses_are_snake_case() {
        for (reason, text) in [
            (
                BreakReason::HeadCheckpointMismatch,
                "head_checkpoint_mismatch",
            ),
            (BreakReason::CheckpointMalformed, "checkpoint_malformed"),
            (BreakReason::CheckpointRange, "checkpoint_range"),
            (BreakReason::CheckpointForeignKey, "checkpoint_foreign_key"),
            (
                BreakReason::CheckpointBadSignature,
                "checkpoint_bad_signature",
            ),
        ] {
            assert_eq!(serde_json::to_value(reason).expect("序列化"), text);
        }
        assert_eq!(
            serde_json::to_value(ChainStatus::Unreadable).expect("序列化"),
            "unreadable"
        );
        let report = ChainVerification {
            scope: "global".into(),
            status: ChainStatus::Intact,
            events: 3,
            checkpoints: 0,
            events_after_checkpoint: 3,
            first_break: None,
            issue: None,
        };
        let value = serde_json::to_value(&report).expect("序列化");
        assert!(value.get("first_break").is_none() && value.get("issue").is_none());
    }
}
