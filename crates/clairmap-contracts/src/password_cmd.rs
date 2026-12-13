//! `password` 命令组的契约：`password add`、`password list`、`password remove`（ADR-0036 D63 第 4 点、D68 第 1 点）。
//!
//! 每个项目有一本口令本（核心 `parse` 模块的 `prs_password` 表，在加密的项目库里，本机类 L：不随同步、不随项目导出），
//! 至多 [`PASSWORD_BOOK_CAPACITY`] 条，加密文件的任务带着它们当候选口令去试。口令是用户自己的资料之外的敏感值：
//!
//! - **不经命令行参数、也不经本模块的参数类型**（红线 8、LLM-001）：`PasswordAddParams` 只有 `--stdin` 开关与 `--project`。
//!   适配层把读到的口令（交互终端里无回显读入，或 `--stdin` 读一行）经核心引擎的一次性输入交给 `password add`
//!   （`clairmap_core::Engine::with_password_input`），用后即清；
//! - **不进日志、错误信息、审计细节、尝试记录与临时文件**（红线 1、LOG-004）：审计只有序号与个数；
//! - 携带口令本身的输出类型（[`PasswordEntry`]、[`PasswordList`]）**刻意不实现 `Debug`**；遮挡模式（SEC-012）下核心给出的
//!   `value` 已经是固定的遮挡串，长度不随口令变，所以 JSON 输出与文本输出都不会泄露口令的长度；
//! - `password add` 之后核心把本项目 `blocked` 的任务以新代次入队并接着消费，结果里带可选的 `parse`（触发方式 `password`）。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::parse_cmd::ParseSummary;
use crate::worker::PASSWORD_CANDIDATES_MAX;

/// 口令本的容量：每个项目至多存这么多条候选口令（同 [`PASSWORD_CANDIDATES_MAX`]，每个任务至多带这么多候选）。
pub const CAPACITY: u32 = PASSWORD_CANDIDATES_MAX as u32;

/// 遮挡模式下输出里代替口令的固定字符串（长度不随口令变）。
pub const MASKED_VALUE: &str = "******";

/// `password add` 的参数。
///
/// 没有接收口令的字段：口令由适配层读入后经 `clairmap_core::Engine::with_password_input` 交给引擎（见模块说明）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PasswordAddParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 从标准输入读一行作为口令（去掉行尾的换行与回车；其余空白保留），不在交互终端里无回显读入。
    /// 非交互（标准输入不是终端）时必须加：不加就以 `USAGE` 失败，程序不会等一个用户没打算给的口令。
    /// 空行等于没有口令，以 `USAGE` 失败；超过 256 字节（UTF-8）的以 `USAGE` 失败，错误信息不含口令。
    #[serde(default)]
    pub stdin: bool,
    /// 重新入队之后接着推进流水线跑到哪一段为止（含该段；ADR-0052 D174 第 7 点）：`none` 只登记不消费，缺省 `index`，`all` 再加模型段。
    /// 界面调用时传 `none`，处理交给后台推进。
    #[serde(default)]
    pub until: Option<crate::pipeline::PipelineUntil>,
}

/// `password add` 的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PasswordAddResult {
    /// 这条口令在口令本里的序号（`password list` 的顺序，从 1 起）。
    pub index: u32,
    /// 是否真的加进去了。口令本里已有同一个口令时为 `false`：不重复存，也不重新入队（那些任务已经拿它试过），
    /// 只是把它当作刚用过，列表里排到最前。
    pub added: bool,
    /// 加入之后以新代次重新入队的任务数（原先 `blocked`、在等口令的任务）。`added` 为 `false` 时为 0。
    pub requeued: u64,
    /// 接着消费的结果（触发方式 `password`）。`added` 为 `false`、没有需要重新入队的任务、队列里没有任务可消费，
    /// 或解析因其他错误没有完成时没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parse: Option<ParseSummary>,
    /// 本次命令接续流水线的各段摘要。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<crate::pipeline::PipelineRun>,
}

/// `password list` 的参数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PasswordListParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 仅本次开启遮挡；与 `reveal` 不能同时为真。
    #[serde(default)]
    pub mask: bool,
    /// 仅本次解除遮挡；须提交项目披露审计，与 `mask` 不能同时为真。
    #[serde(default)]
    pub reveal: bool,
}

/// `password list` 的输出。不实现 `Debug`：`value` 是口令（遮挡模式下是遮挡串，但类型上不做区分，LOG-004）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PasswordList {
    /// 口令，按最近一次成功的时间从新到旧；没用过的按加入时间从新到旧，排在用过之后。
    pub entries: Vec<PasswordEntry>,
    /// 遮挡模式（`display.mask_secrets`）是否生效。为真时每一项的 `value` 都是 [`MASKED_VALUE`]，不是口令。
    pub masked: bool,
    /// 口令本的容量（[`CAPACITY`]）。
    pub capacity: u32,
}

/// 口令本里的一条。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PasswordEntry {
    /// 序号，从 1 起，与列表顺序一致；`password remove <序号>` 用它。
    pub index: u32,
    /// 条目的 ID（UUIDv7，加入时生成，不变）；`password remove` 也可以用它，不怕列表顺序变了删错。
    pub id: String,
    /// 口令本身；遮挡模式下是 [`MASKED_VALUE`]。
    pub value: String,
    /// 加入时间（RFC 3339，UTC）。
    pub added_at: String,
    /// 最近一次解开文件的时间（RFC 3339，UTC）；没用过时没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_success_at: Option<String>,
    /// 用它解开过多少个任务（累计成功的尝试数）。
    pub success_count: u64,
}

/// `password remove` 的参数：`target` 与 `all` 必须恰好给一个（都没给或都给是以 `USAGE` 失败）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PasswordRemoveParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 要删的条目：`password list` 的序号（从 1 起的十进制数），或条目 ID（完整 ID 或至少 8 个字符的前缀，含糊时以 `CONFLICT`
    /// 失败并列出候选）。序号按 `password list` 当前的顺序；列表顺序会随成功记录变化，脚本里用 ID 更稳。
    #[serde(default)]
    pub target: Option<String>,
    /// 删除全部条目。
    #[serde(default)]
    pub all: bool,
}

/// `password remove` 的输出。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PasswordRemoveResult {
    /// 删掉的条数（`--all` 时是全部；按序号或 ID 时是 1）。
    pub removed: u64,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::cli::ENVELOPE_VERSION;
    use crate::contract;
    vec![
        contract::<PasswordAddParams>("cli.password-add-params", ENVELOPE_VERSION),
        contract::<PasswordAddResult>("cli.password-add-result", ENVELOPE_VERSION),
        contract::<PasswordListParams>("cli.password-list-params", ENVELOPE_VERSION),
        contract::<PasswordList>("cli.password-list", ENVELOPE_VERSION),
        contract::<PasswordRemoveParams>("cli.password-remove-params", ENVELOPE_VERSION),
        contract::<PasswordRemoveResult>("cli.password-remove-result", ENVELOPE_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    // REQ: ING-009（口令本，ADR-0036 D63 第 4 点）
    #[test]
    fn ing_009_password_params_never_carry_the_secret_and_outputs_round_trip() {
        // 参数里没有任何口令字段，拼错的键也被拒绝。
        for bad in [
            json!({ "password": "x" }),
            json!({ "value": "x" }),
            json!({ "secret": "x" }),
            json!({ "stdin": "yes" }),
        ] {
            assert!(
                serde_json::from_value::<PasswordAddParams>(bad.clone()).is_err(),
                "{bad}"
            );
        }
        let params: PasswordAddParams = serde_json::from_value(json!({})).expect("全部可省略");
        assert_eq!(params, PasswordAddParams::default());
        let params: PasswordAddParams =
            serde_json::from_value(json!({ "stdin": true, "project": "p1" })).expect("解析");
        assert!(params.stdin && params.project.as_deref() == Some("p1"));
        let schema = crate::find_contract("cli.password-add-params")
            .expect("已登记")
            .schema();
        assert_eq!(schema["additionalProperties"], false);
        let names: Vec<&str> = schema["properties"]
            .as_object()
            .expect("属性")
            .keys()
            .map(String::as_str)
            .collect();
        // 没有接收口令的字段；`until` 是 ADR-0052 的流水线参数。
        assert_eq!(names, ["project", "stdin", "until"]);

        // 输出往返；空的可选字段不输出。
        let result = PasswordAddResult {
            index: 1,
            added: true,
            requeued: 4,
            parse: None,
            pipeline: None,
        };
        let value = serde_json::to_value(&result).expect("序列化");
        assert!(value.get("parse").is_none());
        assert_eq!(
            serde_json::from_value::<PasswordAddResult>(value).expect("反序列化"),
            result
        );
        let list = PasswordList {
            entries: vec![
                PasswordEntry {
                    index: 1,
                    id: "01900000-0000-7000-8000-00000000000a".into(),
                    value: "口令甲".into(),
                    added_at: "2026-12-04T08:00:00.000Z".into(),
                    last_success_at: Some("2026-12-04T09:00:00.000Z".into()),
                    success_count: 3,
                },
                PasswordEntry {
                    index: 2,
                    id: "01900000-0000-7000-8000-00000000000b".into(),
                    value: "口令乙".into(),
                    added_at: "2026-12-04T08:05:00.000Z".into(),
                    last_success_at: None,
                    success_count: 0,
                },
            ],
            masked: false,
            capacity: CAPACITY,
        };
        let value = serde_json::to_value(&list).expect("序列化");
        assert_eq!(value["entries"][0]["value"], "口令甲");
        assert!(value["entries"][1].get("last_success_at").is_none());
        assert_eq!(value["capacity"], 32);
        // 输出不实现 Debug：用 `==` 比较。
        assert!(
            serde_json::from_value::<PasswordList>(value.clone()).expect("反序列化") == list,
            "往返一致"
        );
        let masked = PasswordList {
            entries: vec![PasswordEntry {
                index: 1,
                id: "01900000-0000-7000-8000-00000000000a".into(),
                value: MASKED_VALUE.into(),
                added_at: "2026-12-04T08:00:00.000Z".into(),
                last_success_at: None,
                success_count: 0,
            }],
            masked: true,
            capacity: CAPACITY,
        };
        let masked_value = serde_json::to_value(&masked).expect("序列化");
        assert_eq!(masked_value["entries"][0]["value"], "******");
        assert_eq!(masked_value["masked"], true);
        assert_eq!(MASKED_VALUE.len(), 6);
        assert_eq!(CAPACITY, 32);

        // remove：序号或 ID 与 --all 二选一由核心检查；契约只要求可省略与拒绝未知字段。
        let params: PasswordRemoveParams = serde_json::from_value(json!({})).expect("全部可省略");
        assert_eq!(params, PasswordRemoveParams::default());
        let params: PasswordRemoveParams =
            serde_json::from_value(json!({ "target": "2" })).expect("解析");
        assert_eq!(params.target.as_deref(), Some("2"));
        let params: PasswordRemoveParams =
            serde_json::from_value(json!({ "all": true })).expect("解析");
        assert!(params.all && params.target.is_none());
        assert!(
            serde_json::from_value::<PasswordRemoveParams>(json!({ "index": 2 })).is_err(),
            "拒绝未知字段"
        );
        let removed = serde_json::to_value(PasswordRemoveResult { removed: 2 }).expect("序列化");
        assert_eq!(removed, json!({ "removed": 2 }));
    }
}
