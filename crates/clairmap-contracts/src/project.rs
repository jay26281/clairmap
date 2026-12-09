//! 项目管理命令的参数与输出（PRJ-001–PRJ-006、SEC-011、LOG-008，见 docs/specs/command-api.md 第 10 节）。
//!
//! 命令注册表引用这里的类型作为各 `project` 命令的参数类型与输出类型。输出里的公司名称、项目名称是用户自己的数据，
//! 只出现在命令结果里；审计事件与错误信息不含名称（LOG-004、LOG-008）。
//!
//! 所有 `Option` 与列表字段在参数里都可省略；输出里为空的可选字段不输出。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// 项目的状态（PRJ-006）。`creating` 与 `deleting` 是两阶段操作的中间状态，正常情况下只在崩溃恢复前短暂可见。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectStatus {
    /// 创建中（崩溃残留，下次启动回滚）。
    Creating,
    /// 可用。
    Active,
    /// 已归档：只读，拒绝写入。
    Archived,
    /// 删除中（崩溃残留，下次启动做完）。
    Deleting,
    /// 本程序不认识的状态（较新的程序写入）。
    Unknown,
}

/// 当前项目的来源（PRJ-004）。优先级：命令级 `--project` > `project use` 设定的上下文 > 默认项目。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectSource {
    /// 命令级 `--project`。
    Argument,
    /// `project use` 设定的上下文。
    Context,
    /// 没有指定也没有上下文，回退到默认项目。
    Default,
}

/// 项目的简要信息（`project list`、状态类命令的输出）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectSummary {
    /// 项目 ID（UUIDv7）。
    pub id: String,
    /// 状态。
    pub status: ProjectStatus,
    /// 是否是默认项目。
    pub is_default: bool,
    /// 是否是本机的当前项目（没有 `--project` 时命令作用的项目）。
    pub current: bool,
    /// 公司全称；默认项目尚未填写时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company_name: Option<String>,
    /// 公司简称。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_name: Option<String>,
    /// 项目名称。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    /// 统一社会信用代码。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uscc: Option<String>,
    /// 项目类型。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_type: Option<String>,
}

/// 项目的全部属性（PRJ-005）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectDetail {
    /// 项目 ID（UUIDv7）。
    pub id: String,
    /// 状态。
    pub status: ProjectStatus,
    /// 是否是默认项目。
    pub is_default: bool,
    /// 是否是本机的当前项目。
    pub current: bool,
    /// 公司全称。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company_name: Option<String>,
    /// 公司简称。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_name: Option<String>,
    /// 英文名称。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub english_name: Option<String>,
    /// 项目名称。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    /// 统一社会信用代码（18 位大写）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uscc: Option<String>,
    /// 项目类型。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_type: Option<String>,
    /// 起始日期（`YYYY-MM-DD`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_start: Option<String>,
    /// 结束日期（`YYYY-MM-DD`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_end: Option<String>,
    /// 授权依据（编号或说明）；授权附件随后续版本加入。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization: Option<String>,
    /// 备注。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remark: Option<String>,
    /// 别名（含其他叫法），按字典序。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// 标签，按字典序。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// 创建时间（RFC 3339，UTC）。
    pub created_at: String,
    /// 最后修改时间；从未修改过时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    /// 该项目在项目层设置过的配置键（ARC-013，`project config-set`），按键排序；没有时为空。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub config: Vec<crate::config_cmd::ProjectConfigItem>,
}

/// `project create` 的参数（PRJ-002）。公司全称与公司简称必填。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectCreateParams {
    /// 公司全称，如“沃尔玛（中国）投资有限公司”。
    pub company_name: String,
    /// 公司简称，如“沃尔玛”。
    pub short_name: String,
    /// 项目名称；缺省与公司简称相同。“公司全称 + 项目名称”在本机唯一。
    #[serde(default)]
    pub project_name: Option<String>,
    /// 英文名称。
    #[serde(default)]
    pub english_name: Option<String>,
    /// 其他叫法（别名），可重复。
    #[serde(default)]
    pub alias: Vec<String>,
    /// 统一社会信用代码（18 位，校验位校验）。
    #[serde(default)]
    pub uscc: Option<String>,
    /// 项目类型，自由文本。
    #[serde(default)]
    pub project_type: Option<String>,
    /// 起始日期，`YYYY-MM-DD`。
    #[serde(default)]
    pub period_start: Option<String>,
    /// 结束日期，`YYYY-MM-DD`。
    #[serde(default)]
    pub period_end: Option<String>,
    /// 授权依据（编号或说明）。
    #[serde(default)]
    pub authorization: Option<String>,
    /// 标签，可重复。
    #[serde(default)]
    pub tag: Vec<String>,
    /// 备注。
    #[serde(default)]
    pub remark: Option<String>,
}

/// `project list` 的参数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectListParams {
    /// 同时列出销毁记录（LOG-008）：已彻底删除的项目的 ID、时间与计数，不含名称。
    #[serde(default)]
    pub destroyed: bool,
}

/// 一条销毁记录（LOG-008、SEC-011）：项目被彻底删除后全局库保留的记录，**不含公司名称与项目名称**。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DestroyedProject {
    /// 被销毁的项目 ID。
    pub project_id: String,
    /// 销毁时间（RFC 3339，UTC）。
    pub destroyed_at: String,
    /// `objects/` 下加密对象文件的个数。
    pub objects: u64,
    /// 项目目录内全部文件的个数（含 `project.key`、`project.db` 及其辅助文件）。
    pub files: u64,
    /// 项目目录内全部文件的总字节数。
    pub bytes: u64,
    /// 文件清单摘要（SHA-256，64 位十六进制）：按相对路径排序的“路径与字节数”清单的哈希，见 docs/specs/command-api.md 第 10.7 节。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_digest: Option<String>,
    /// 名称摘要（SHA-256）：规范化后的公司全称与项目名称的哈希，可用来核对“这条记录是不是某个已知名称的项目”；
    /// 默认项目没有名称时为空。名称本身不保存。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_digest: Option<String>,
}

/// `project list` 的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectList {
    /// 当前项目的 ID（没有 `project use` 时为默认项目）；没有任何可用项目时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_id: Option<String>,
    /// 当前项目的来源：`context`（`project use`）或 `default`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_source: Option<ProjectSource>,
    /// 本机登记的全部项目，按创建先后。
    pub projects: Vec<ProjectSummary>,
    /// 销毁记录；只有指定 `destroyed` 时才有。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub destroyed: Vec<DestroyedProject>,
}

/// 只需要指定一个项目的命令（`show`、`archive`、`unarchive`）的参数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectTargetParams {
    /// 命令级项目覆盖（PRJ-004）：项目 ID、8 位以上的 ID 前缀，或能唯一确定项目的名称；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
}

/// `project stats` 的输出（ADR-0043 D136）：当前项目的只读统计，供界面的概览与左栏的待处理计数用。
///
/// 只有计数，不含名称与内容。文档按内容计（同一内容只算一个文档）；解析状态按每份文档最新一代算，口径同 `doc list` 的
/// `parse_status`（`parse status` 的任务数含旧代次，与这里不同）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectStats {
    /// 项目 ID。
    pub project_id: String,
    /// 文档总数（`files + notes`）。
    pub documents: u64,
    /// 文件：首次出处是导入的文件、展开出来的子文件或备用数据流的文档数。
    pub files: u64,
    /// 随手记：首次出处是 `note add` 的文档数。
    pub notes: u64,
    /// 全部文档的明文大小之和（字节）。
    pub total_size: u64,
    /// 导入批次数（文件与文件夹导入，同 `batch list` 的缺省口径）。
    pub batches: u64,
    /// 各解析状态的文档数：`pending`、`parsed`、`failed`、`unsupported`、`blocked`、`held`，以及 `none`（还没有解析任务）；
    /// 按这个顺序列出，数为 0 的也列出。
    pub parse: Vec<StateCount>,
    /// 等人处理的事（界面的“待处理”，D127）：各类的件数，数为 0 的也列出。
    pub attention: AttentionCounts,
}

/// 一种状态的个数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StateCount {
    /// 状态。
    #[schemars(extend("examples" = ["pending", "parsed", "failed", "unsupported", "blocked", "held", "none"]))]
    pub state: String,
    /// 个数。
    pub count: u64,
}

/// 等人处理的事的件数（ADR-0043 D127、D136）。以后的类别（疑似重复、表头映射……）作为可选字段追加。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttentionCounts {
    /// 等待口令的文档数（最新一代被阻塞在口令上；`password add` 之后重新入队）。
    pub awaiting_password: u64,
    /// 解析失败的文档数（最新一代失败；含超出安全上限的）。
    pub parse_failed: u64,
    /// 已暂缓的文档数（等 `parse run --resume-held`）。
    pub held: u64,
}

/// `project use` 的参数（PRJ-004）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectUseParams {
    /// 要设为当前项目的项目：项目 ID、8 位以上的 ID 前缀，或能唯一确定项目的名称。
    pub project: String,
}

/// `project use` 的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectUseResult {
    /// 新的当前项目。
    pub project: ProjectSummary,
    /// 切换前的上下文所指的项目 ID；之前没有设定过（用的是默认项目）时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_id: Option<String>,
}

/// `project set` 的参数（PRJ-005）。没有给出的属性保持不变；可选属性给空字符串表示清除。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectSetParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 公司全称。
    #[serde(default)]
    pub company_name: Option<String>,
    /// 公司简称。
    #[serde(default)]
    pub short_name: Option<String>,
    /// 项目名称。
    #[serde(default)]
    pub project_name: Option<String>,
    /// 英文名称；空字符串清除。
    #[serde(default)]
    pub english_name: Option<String>,
    /// 统一社会信用代码；空字符串清除。
    #[serde(default)]
    pub uscc: Option<String>,
    /// 项目类型；空字符串清除。
    #[serde(default)]
    pub project_type: Option<String>,
    /// 起始日期；空字符串清除。
    #[serde(default)]
    pub period_start: Option<String>,
    /// 结束日期；空字符串清除。
    #[serde(default)]
    pub period_end: Option<String>,
    /// 授权依据；空字符串清除。
    #[serde(default)]
    pub authorization: Option<String>,
    /// 备注；空字符串清除。
    #[serde(default)]
    pub remark: Option<String>,
    /// 新增别名，可重复。
    #[serde(default)]
    pub alias_add: Vec<String>,
    /// 删除别名，可重复。
    #[serde(default)]
    pub alias_remove: Vec<String>,
    /// 新增标签，可重复。
    #[serde(default)]
    pub tag_add: Vec<String>,
    /// 删除标签，可重复。
    #[serde(default)]
    pub tag_remove: Vec<String>,
}

/// `project set` 的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectSetResult {
    /// 修改后的项目。
    pub project: ProjectDetail,
    /// 实际发生变化的属性：`company_name`、`short_name`、`project_name`、`english_name`、`uscc`、`project_type`、
    /// `period_start`、`period_end`、`authorization`、`remark`、`aliases`、`tags`；没有变化时为空（不写库、不记审计）。
    pub changed: Vec<String>,
    /// 本次是否把默认项目转为了正式项目（PRJ-001）：转正后项目的 ID 与历史不变，系统随即新建一个空的默认项目。
    pub promoted: bool,
    /// 转正后新建的默认项目的 ID；没有转正时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_default_id: Option<String>,
}

/// `project archive` 与 `project unarchive` 的输出（PRJ-006）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectStateResult {
    /// 操作后的项目。
    pub project: ProjectSummary,
    /// 状态是否发生了变化；项目本来就在目标状态时为 `false`（不写库、不记审计）。
    pub changed: bool,
}

/// `project delete` 的参数（SEC-011）。破坏性命令：必须显式确认。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectDeleteParams {
    /// 要彻底删除的项目：项目 ID、8 位以上的 ID 前缀，或能唯一确定项目的名称。删除必须明确指定，不使用当前项目。
    pub project: String,
    /// 确认彻底删除，不再询问。非交互（没有终端）时必须带上，否则以 `USAGE` 失败。
    #[serde(default)]
    pub yes: bool,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::cli::ENVELOPE_VERSION;
    use crate::contract;
    vec![
        contract::<DestroyedProject>("cli.destroyed-project", ENVELOPE_VERSION),
        contract::<ProjectCreateParams>("cli.project-create-params", ENVELOPE_VERSION),
        contract::<ProjectDeleteParams>("cli.project-delete-params", ENVELOPE_VERSION),
        contract::<ProjectDetail>("cli.project-detail", ENVELOPE_VERSION),
        contract::<ProjectList>("cli.project-list", ENVELOPE_VERSION),
        contract::<ProjectListParams>("cli.project-list-params", ENVELOPE_VERSION),
        contract::<ProjectSetParams>("cli.project-set-params", ENVELOPE_VERSION),
        contract::<ProjectSetResult>("cli.project-set-result", ENVELOPE_VERSION),
        contract::<ProjectStateResult>("cli.project-state-result", ENVELOPE_VERSION),
        contract::<ProjectStats>("cli.project-stats", ENVELOPE_VERSION),
        contract::<ProjectTargetParams>("cli.project-target-params", ENVELOPE_VERSION),
        contract::<ProjectUseParams>("cli.project-use-params", ENVELOPE_VERSION),
        contract::<ProjectUseResult>("cli.project-use-result", ENVELOPE_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prj_002_create_params_require_company_and_short_name_and_reject_unknown_fields() {
        assert!(serde_json::from_value::<ProjectCreateParams>(serde_json::json!({})).is_err());
        assert!(
            serde_json::from_value::<ProjectCreateParams>(
                serde_json::json!({ "company_name": "甲公司" })
            )
            .is_err(),
            "公司简称必填"
        );
        let params: ProjectCreateParams = serde_json::from_value(
            serde_json::json!({ "company_name": "甲公司", "short_name": "甲" }),
        )
        .expect("只有必填项");
        assert!(params.alias.is_empty() && params.project_name.is_none());
        assert!(
            serde_json::from_value::<ProjectCreateParams>(
                serde_json::json!({ "company_name": "甲公司", "short_name": "甲", "x": 1 })
            )
            .is_err()
        );
    }

    #[test]
    fn prj_005_status_and_source_use_snake_case_and_empty_fields_are_omitted() {
        assert_eq!(
            serde_json::to_value(ProjectStatus::Archived).expect("序列化"),
            serde_json::json!("archived")
        );
        assert_eq!(
            serde_json::to_value(ProjectSource::Context).expect("序列化"),
            serde_json::json!("context")
        );
        let summary = ProjectSummary {
            id: "01900000-0000-7000-8000-000000000001".into(),
            status: ProjectStatus::Active,
            is_default: true,
            current: true,
            company_name: None,
            short_name: None,
            project_name: None,
            uscc: None,
            project_type: None,
        };
        let value = serde_json::to_value(&summary).expect("序列化");
        assert_eq!(value.as_object().map(serde_json::Map::len), Some(4));
        assert_eq!(
            serde_json::from_value::<ProjectSummary>(value).expect("反序列化"),
            summary
        );
    }

    #[test]
    fn sec_011_delete_params_default_to_unconfirmed() {
        let params: ProjectDeleteParams =
            serde_json::from_value(serde_json::json!({ "project": "甲" })).expect("解析");
        assert!(!params.yes, "没有显式确认就是没有确认");
        assert!(
            serde_json::from_value::<ProjectDeleteParams>(serde_json::json!({ "yes": true }))
                .is_err(),
            "删除必须明确指定项目"
        );
    }

    #[test]
    fn log_008_destroyed_record_has_no_name_fields() {
        let record = DestroyedProject {
            project_id: "01900000-0000-7000-8000-000000000001".into(),
            destroyed_at: "2026-11-30T00:00:00.000Z".into(),
            objects: 3,
            files: 5,
            bytes: 4096,
            manifest_digest: Some("ab".repeat(32)),
            name_digest: None,
        };
        let value = serde_json::to_value(&record).expect("序列化");
        let keys: Vec<&str> = value
            .as_object()
            .expect("对象")
            .keys()
            .map(String::as_str)
            .collect();
        assert!(
            keys.iter()
                .all(|key| !key.contains("company") && !key.contains("short") && *key != "name"),
            "{keys:?}"
        );
    }
}
