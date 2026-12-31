//! 解析命令与解析结果的契约（ADR-0035 D54、D55；规范见 docs/specs/sandbox.md 第 14.6 节、command-api.md 第 12 节）。
//!
//! - [`ParseSummary`]：一次消费运行的结果数据。`parse run`、`doc reparse` 的输出就是它；`import`、`note add` 的输出里
//!   以可选字段 `parse` 嵌入同一份结构（自动消费，D55 第 1 点）。
//! - [`ParseStatus`]：`parse status` 的输出（各状态的任务数、失败原因分类计数、可选的失败清单），只读。
//! - [`DocDetailParse`]、[`DocDetailChain`]、[`ContentPage`]：`doc show` 的扩展（D55 第 5 点）：解析摘要、处理链（LOG-005）、
//!   按 IR 渲染所需的内容块页。它们作为可选字段挂进 `ingest::DocumentDetail`，类型定义在这里。
//! - [`DocumentSummary::parse_status`](crate::ingest::DocumentSummary::parse_status)：`doc list` 每行的解析状态（D55 第 6 点）。
//! - [`PasswordAddResult`](crate::password_cmd::PasswordAddResult) 等：`password` 命令组的契约在 [`crate::password_cmd`]，
//!   `password add` 之后同样接着消费队列，结果里嵌入 [`ParseSummary`]。
//!
//! # 约定（同 `ingest`）
//!
//! - 输出里的 `state`、`status`、`reason`、`detected`、`parser_id` 等是**字符串**，Schema 的 `examples` 列出已知取值
//!   （常量见 [`codes`]），读取方容忍未知值；输入里的选择项才用枚举。
//! - 携带资料内容的字段（块的文本、键路径、识别出的格式名）说明里标注 `untrusted`，Schema 带 `x-untrusted: true`：
//!   显示前经 `clairmap_core::text::safe_display` 转义，不解释任何标记（PRV-001、PRV-002）。
//! - 只有枚举、有界整数、产品自己的卷路径与资料里的文本；没有名称、路径（卷除外）与对象 ID。
//! - 质量标记（`QualityFlag`）、缺失项（`Missing`）、原因（`Reason`）复用 `worker` / `ir` 模块的枚举：它们本来就只追加。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::Span;
use crate::ir::{BlockKind, HiddenReason, QualityFlag, TextEncoding, TextOrigin};
use crate::system::ProductLocation;
use crate::worker::{AttemptResult, Missing, NetBasis, Reason, WorkerKind};

/// 字符串取值的常量（同 [`crate::ingest::codes`] 的约定；Schema 的 `examples` 与这里一致）。只追加。
pub mod codes {
    /// `prs_result.state`、`DocumentSummary.parse_status` 的取值。
    pub mod result {
        /// 生效中（最新一代成功）。
        pub const CURRENT: &str = "current";
        /// 被新一代取代（只剩摘要行，块已删）。
        pub const SUPERSEDED: &str = "superseded";
        /// 认得出但这一版不能解析（D51 第 5 点；没有块）。
        pub const UNSUPPORTED: &str = "unsupported";
        /// 全部取值。
        pub const ALL: &[&str] = &[CURRENT, SUPERSEDED, UNSUPPORTED];
    }

    /// `doc list` 每行的解析状态（派生，D55 第 6 点）：由最新一代的任务状态与结果行算出。
    pub mod doc_parse {
        /// 还没有解析结果：没有任务，或最新一代的任务在排队 / 运行中（带任务状态）。
        pub const PENDING: &str = "pending";
        /// 最新一代成功，结果生效。
        pub const PARSED: &str = "parsed";
        /// 最新一代失败（不再自动重试）。
        pub const FAILED: &str = "failed";
        /// 认得出但这一版不能解析。
        pub const UNSUPPORTED: &str = "unsupported";
        /// 需要外部条件（如口令）。
        pub const BLOCKED: &str = "blocked";
        /// 最新一代被暂缓（任务状态 `held`，ADR-0036 D62 第 3 点；不是失败，`parse run --resume-held` 接着处理）。切片 5 新增。
        pub const HELD: &str = "held";
        /// 全部取值。
        pub const ALL: &[&str] = &[PENDING, PARSED, FAILED, UNSUPPORTED, BLOCKED, HELD];
    }

    /// `parse status` 列出的任务状态（即 `job_task.state`，sandbox.md 第 12.1 节）。
    pub mod task {
        /// 等待消费。
        pub const QUEUED: &str = "queued";
        /// 已被某次消费运行认领。
        pub const RUNNING: &str = "running";
        /// 成功。
        pub const DONE: &str = "done";
        /// 失败且不再自动重试。
        pub const FAILED: &str = "failed";
        /// 没有可用的解析器。
        pub const UNSUPPORTED: &str = "unsupported";
        /// 需要外部条件。
        pub const BLOCKED: &str = "blocked";
        /// 已暂缓（切片 5 新增，ADR-0036 D62 第 3 点）：不是终态；长树的预计耗时超过阈值、用户选了“暂缓”或非交互下
        /// `parse.on_long_tree = hold` 时，这棵树还排着的任务进 `held`，消费时跳过，`parse run --resume-held` 放回 `queued`。
        pub const HELD: &str = "held";
        /// 全部取值，按列出顺序。
        pub const ALL: &[&str] = &[QUEUED, RUNNING, DONE, FAILED, UNSUPPORTED, BLOCKED, HELD];
    }

    /// 触发方式（审计 `trigger` 同值）。
    pub mod trigger {
        /// `import` 之后自动消费。
        pub const IMPORT: &str = "import";
        /// `note add` 之后自动消费。
        pub const NOTE: &str = "note";
        /// `parse run` 手动。
        pub const MANUAL: &str = "manual";
        /// `doc reparse`。
        pub const REPARSE: &str = "reparse";
        /// `password add` 之后自动消费（本项目 `blocked` 的任务以新代次入队后接着消费；ADR-0036 D63 第 4 点，切片 5 新增）。
        pub const PASSWORD: &str = "password";
        /// `parse run --resume-held`（先放回暂缓的任务再消费；ADR-0036 D62 第 3 点，切片 5 新增）。
        pub const RESUME: &str = "resume";
        /// 全部取值。
        pub const ALL: &[&str] = &[IMPORT, NOTE, MANUAL, REPARSE, PASSWORD, RESUME];
    }
}

// ---------------------------------------------------------------------------------------------
// 一次消费运行的结果数据（sandbox.md 第 14.6 节）
// ---------------------------------------------------------------------------------------------

/// 一次消费运行的结果数据：`parse run` 与 `doc reparse` 的输出，也是 `import` / `note add` / `password add` 输出里可选的
/// `parse` 对象。
///
/// 只有枚举、有界整数与产品自己的卷路径（Windows 的 `exposed_volumes`），没有名称与资料路径。
/// 自动消费被沙箱拒绝（`sandbox_unavailable`、`location_unprotected`）时原命令照常成功：`degraded` 之外另给
/// `parse_unavailable = true` 与 `unprotected_locations`，`taken` 等计数为 0。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ParseSummary {
    /// 本次运行的操作 ID（审计 `op_id`）。
    pub op_id: String,
    /// 触发方式。
    #[schemars(extend("examples" = ["import", "note", "manual", "reparse", "password", "resume"]))]
    pub trigger: String,
    /// 认领过的任务数（去重）。
    pub taken: u64,
    /// 结果为 `done` 的尝试数。
    pub done: u64,
    /// 失败且任务因此进 `failed` 的尝试数（不含回到队列重试的）。
    pub failed: u64,
    /// 结果为 `unsupported` 的尝试数（含“认得出但这一版不能解析”）。
    pub unsupported: u64,
    /// 结果为 `blocked` 的尝试数。
    pub blocked: u64,
    /// 因可重试的原因回到 `queued` 的尝试数。
    pub retried: u64,
    /// 结果为 `redirected` 的尝试数。
    pub redirected: u64,
    /// 内容层被截断（`truncated`）的尝试数。
    pub truncated: u64,
    /// 各失败原因的尝试数（键是 `Reason` 的序列化文本，如 `parse_error`；只列非零的）。
    #[schemars(extend("examples" = [{ "parse_error": 2, "timeout": 1 }]))]
    pub failures: std::collections::BTreeMap<String, u64>,
    /// 各告警类别的合计（键固定：`truncated`、`nul_removed`、`external_refs`、`hidden_content`）。
    pub warnings: ParseWarnings,
    /// 本次最低的实际沙箱等级（`L0`–`L3`）；本次没有任何 worker 结束时取预计等级。
    #[schemars(extend("examples" = ["L0", "L1", "L2", "L3"]))]
    pub sandbox_level: String,
    /// 是否低于本平台在 M1 能达到的最高等级（Windows L3，Linux L2）。为真时命令层给一条提示。
    pub degraded: bool,
    /// 实际的缺失项代号（并集）；没有 worker 时为预计的。
    pub missing: Vec<Missing>,
    /// 本次各 worker 里最弱的 N 的依据；没有 worker 为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_basis: Option<NetBasis>,
    /// Windows：沙箱挡不住、但不是产品位置所在的卷（盘符或挂载路径，只提醒）；Linux 恒为空。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exposed_volumes: Vec<String>,
    /// 因 `parse run --limit` 停止（队列里可能还有任务）。
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub limit_reached: bool,
    /// 解析没有开始：被沙箱拒绝（`sandbox_unavailable` 或 `location_unprotected`），任务留在 `queued`。自动消费（`import` /
    /// `note add`）时原命令照常成功、只给一条提示；`parse run` / `doc reparse` 以 `SANDBOX_UNAVAILABLE` 失败，失败带同一份
    /// 结果数据（退出码 7，sandbox.md 第 14.6 节“带数据的失败”）。
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub parse_unavailable: bool,
    /// `parse_unavailable` 且原因是产品位置在沙箱挡不住的卷上时，命中的位置名。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unprotected_locations: Vec<ProductLocation>,
    /// 解析没有进行：本项目已有存活的消费运行（`parse run`），或 `doc reparse` 要重新入队的文档最新一代仍在排队或运行
    /// （没有新建一代）。自动消费时原命令照常成功、只给一条提示，任务留在 `queued`；`parse run` / `doc reparse` 以 `CONFLICT`
    /// 失败，失败带同一份结果数据（退出码 4）。
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub conflict: bool,
    /// 本次运行里被暂缓（进 `held`）的任务数（ADR-0036 D62 第 3 点，切片 5 新增）：交互终端里用户选了“暂缓这个压缩包”，
    /// 或非交互且 `parse.on_long_tree = hold`。大于 0 时下一步建议 `clairmap parse run --resume-held`。
    #[serde(default)]
    pub held: u64,
    /// 本次运行里展开并发布为文档的子文件数（ADR-0036 D61 第 1 点、D68 第 3 点，切片 5 新增）：新文档与已有文档各算一个，
    /// 按本次运行结束成功的容器任务统计。
    #[serde(default)]
    pub children_published: u64,
    /// 耗时估算（ADR-0036 D62 第 3 点，切片 5 新增）：本次运行里有容器任务提交过子文件、算过预计耗时时才有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate: Option<ParseEstimate>,
    /// 解析阶段之后自动接续的抽取阶段的结果（ADR-0039 D93 第 4 点，切片 8 新增）；没有接续抽取时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract: Option<crate::extract_cmd::ExtractSummary>,
    /// 本次命令接续流水线的各段摘要。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<crate::pipeline::PipelineRun>,
    /// 人工处理过的实体因此失效的、和留下没做等确认的；都没有则省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered_loss: Option<crate::registered::RegisteredLoss>,
    /// `doc reparse` 的读法回执（D201）；其他命令没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_as: Option<crate::read_as::ParseRunReadAs>,
}

/// 一次消费运行的耗时估算（[`ParseSummary::estimate`]，ADR-0036 D62 第 3 点）。只有有界整数与枚举。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParseEstimate {
    /// 运行结束时队列里还排着的任务（含暂缓的）的预计墙钟耗时（秒），已按并发数折算；队列为空时为 0。
    pub remaining_secs: u64,
    /// 提醒阈值（分钟），即配置 `parse.confirm_minutes`；0 表示从不提醒。
    pub confirm_minutes: u32,
    /// 估算依据：`measured`（本项目最近的成功尝试拟合出的每份文档开销与每 MiB 耗时）或 `builtin`（样本不到 20 次，用随包初值）。
    #[schemars(extend("examples" = ["measured", "builtin"]))]
    pub basis: String,
    /// 本次运行里超过阈值的树数（继续了多少棵都算在内，暂缓的另计入 `ParseSummary::held` 对应的任务）。
    pub long_trees: u64,
}

/// 告警分类计数（键同 `worker.done.warnings`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParseWarnings {
    /// 截断。
    pub truncated: u64,
    /// 去掉了 NUL 的字符串数。
    pub nul_removed: u64,
    /// 外部引用。
    pub external_refs: u64,
    /// 隐藏内容。
    pub hidden_content: u64,
}

// ---------------------------------------------------------------------------------------------
// parse run / parse status / doc reparse 的参数与输出
// ---------------------------------------------------------------------------------------------

/// `parse run` 的参数（D55 第 2 点）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParseRunParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 至多处理多少个不同的任务；缺省直到队列空。本次运行里的重试不另算。
    #[serde(default)]
    pub limit: Option<u32>,
    /// 先把 `failed` 的任务重新入队（代次加一），再消费。
    #[serde(default)]
    pub retry_failed: bool,
    /// 先把暂缓（`held`）的任务放回队列（ADR-0036 D62 第 3 点，切片 5 新增）：给了 `document` 时只放回那一棵树（树根的容器，
    /// 或树里任一成员的文档都行），否则放回本项目的全部。代次不变（任务没有失败，只是被搁置）。
    #[serde(default)]
    pub resume_held: bool,
    /// `resume_held` 的范围：文档 ID 或前缀，规则同 `doc show`。只在 `resume_held` 为真时有意义；单独给它是用法错误。
    #[serde(default)]
    pub document: Option<String>,
    /// 本次运行不做 OCR（ADR-0037 D77 第 2 点，切片 6 新增）：图片照常解析（尺寸、元数据、二维码），图片块记
    /// `ocr = skipped_disabled`，文档带 `ocr_skipped`，之后可用 `ocr_pending` 补做。
    #[serde(default)]
    pub no_ocr: bool,
    /// 先把“OCR 被跳过（关闭或不可用）”的文档以新代次重新入队，再消费（ADR-0037 D77 第 2 点，切片 6 新增）。
    /// 与 `no_ocr` 同用是用法错误。
    #[serde(default)]
    pub ocr_pending: bool,
    /// 消费解析队列之后接着推进流水线跑到哪一段为止（含该段，`limit` 只限解析段；ADR-0052 D174 第 7 点）：`none` 只登记不消费，缺省 `index`，`all` 再加模型段。
    /// 界面调用时传 `none`，处理交给后台推进。
    #[serde(default)]
    pub until: Option<crate::pipeline::PipelineUntil>,
    /// 上面有人工处理过的实体的也重新解析。缺省不做：先列出这些实体，等确认。只与 `ocr_pending` 同用，
    /// 并且要带上名单代号
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub invalidate_registered: bool,
    /// 确认时看到的名单代号（`registered_loss.held.confirmation`）。给了就只对那份名单有效，名单变过会重新列出。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered_confirmation: Option<String>,
}

/// `parse status` 的参数（D55 第 3 点）。只读。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParseStatusParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 列出失败的文档与原因（最多 `limit` 条）。
    #[serde(default)]
    pub failed: bool,
    /// 最多列出的失败条数；缺省 100，上限 10000。
    #[serde(default)]
    pub limit: Option<u32>,
    /// 跳过前面的若干条（分页）。
    #[serde(default)]
    pub offset: Option<u32>,
}

/// `doc reparse` 的参数（D55 第 4 点；sandbox.md 第 12.8 节）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocReparseParams {
    /// 文档 ID 或前缀，规则同 `doc show`。
    pub document: String,
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 入队之后接着推进流水线跑到哪一段为止（含该段；ADR-0052 D174 第 7 点）：`none` 只登记不消费，缺省 `index`，`all` 再加模型段。
    /// 界面调用时传 `none`，处理交给后台推进。
    #[serde(default)]
    pub until: Option<crate::pipeline::PipelineUntil>,
    /// 上面有人工处理过的实体的也重新解析。缺省不做：先列出这些实体，等确认。
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub invalidate_registered: bool,
    /// 确认时看到的名单代号（`registered_loss.held.confirmation`）。给了就只对那份名单有效，名单变过会重新列出。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered_confirmation: Option<String>,
    /// 只列出重新解析会影响哪些人工处理过的实体（`registered_loss.held`），什么都不做。界面做完一份之后用它刷新其余几份的名单。
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub list_registered: bool,
    /// 这份资料怎样读（D201）：`table` 按制表符分隔的表格读，`auto` 撤回指定；省略时沿用已存的选择。
    /// 只支持有 `.txt` 或无扩展名出处的资料。
    #[serde(default)]
    pub read_as: Option<crate::ingest::ReadAs>,
}

/// `parse clear-cache` 的参数（ADR-0038 D86 第 4 点，切片 7 新增）：清空本项目的 OCR 缓存。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParseClearCacheParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
}

/// `parse clear-cache` 的输出：只有删掉的项数，没有文档、图片与识别出的文字。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ParseCacheCleared {
    /// 删掉的缓存项数（一项是一份文档里的一张图在某个 OCR 配置下的识别结果）；缓存本来是空的为 0。
    pub removed: u64,
}

/// `parse status` 的输出（只读）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ParseStatus {
    /// 可见文档各状态的任务数，每份文档只计最新一代的有效任务；没列出的状态为 0。
    pub tasks: Vec<TaskCount>,
    /// 最新一代有效 `failed` 任务按最近一次原因计数；没有失败任务为空。
    pub failures: Vec<ReasonCount>,
    /// 是否有存活的消费运行（`parse` 长操作持有锁）。
    pub running: bool,
    /// 等待口令的任务数（`blocked` 且在等口令；ADR-0036 D68 第 4 点，切片 5 新增）：大于 0 时下一步建议 `clairmap password add`。
    #[serde(default)]
    pub awaiting_credentials: u64,
    /// 超出安全上限的任务数（`failed` 且最近一次原因是 `archive_limit`，不再自动重试；D62 第 1 点）。同一个数也在 `failures` 里。
    #[serde(default)]
    pub over_limit: u64,
    /// 已暂缓的任务数（`held`）：大于 0 时下一步建议 `clairmap parse run --resume-held`。
    #[serde(default)]
    pub held: u64,
    /// 失败、暂不支持、被阻塞、已暂缓，与做完了却没有读到内容的文档清单（`--failed` 时才有）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<FailedPage>,
}

/// 一种任务状态的任务数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaskCount {
    /// 任务状态。
    #[schemars(extend("examples" = ["queued", "running", "done", "failed", "unsupported", "blocked", "held"]))]
    pub state: String,
    /// 任务数。
    pub count: u64,
}

/// 一种失败原因的任务数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReasonCount {
    /// 原因（`Reason` 的序列化文本）。
    #[schemars(extend("examples" = ["parse_error", "timeout", "schema_invalid", "crashed"]))]
    pub reason: String,
    /// 任务数。
    pub count: u64,
}

/// 失败文档的一页。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FailedPage {
    /// 失败的文档。
    pub items: Vec<FailedDocument>,
    /// 分页信息（同 `ingest::PageInfo`）。
    pub page: crate::ingest::PageInfo,
}

/// 一个失败（或暂不支持、被阻塞、已暂缓）的文档：文档 ID、最新一代的任务状态与原因。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FailedDocument {
    /// 文档 ID（`doc_` 加 32 位十六进制）。
    pub document_id: String,
    /// 任务状态：`failed`、`unsupported`、`blocked` 或 `held`（切片 5 起）；做完了却没有读到内容的是 `done`。
    #[schemars(extend("examples" = ["failed", "unsupported", "blocked", "held", "done"]))]
    pub state: String,
    /// 最近一次失败的原因；`unsupported`、`blocked` 为空。`done` 的是 `unreadable`（加密或分卷）或
    /// `unparsed_format`（还不支持的格式）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 识别出的魔数族（`unsupported` 且是“认得出但这一版不能解析”时有）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_family: Option<String>,
    /// 代次。
    pub generation: u32,
    /// 已计入的尝试次数。
    pub attempts: u32,
}

// ---------------------------------------------------------------------------------------------
// doc show 的扩展（D55 第 5 点）
// ---------------------------------------------------------------------------------------------

/// `doc show` 的解析摘要：最新一代（或指定代次）的结果行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocDetailParse {
    /// 代次。
    pub generation: u32,
    /// 结果状态：`current`、`superseded`、`unsupported`。
    #[schemars(extend("examples" = ["current", "superseded", "unsupported"]))]
    pub state: String,
    /// 解析器 ID 与版本；`unsupported` 为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parser_id: Option<String>,
    /// 解析器版本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parser_version: Option<String>,
    /// 识别出的格式（untrusted：来自资料的识别结果，如 `text`、`json`、`pdf`、`unknown`；显示前须转义）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub detected: Option<String>,
    /// 文本类文档的编码。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<TextEncoding>,
    /// 声明的扩展名（untrusted）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub declared_extension: Option<String>,
    /// 扩展名与识别结果不符（PRS-002）。
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub extension_mismatch: bool,
    /// 质量标记。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quality: Vec<QualityFlag>,
    /// 落库的块数。
    pub blocks: u64,
    /// 因限额略去的块数与字节数。
    pub omitted_blocks: u64,
    pub omitted_bytes: u64,
    /// 对应的任务 ID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// 最新一代的任务状态（`doc list` 的 `parse_status` 据它算）：结果行是 `current` 时为 `done`。
    #[schemars(extend("examples" = ["queued", "running", "done", "failed", "unsupported", "blocked", "held"]))]
    pub task_state: String,
    /// 最近一次失败的原因（任务状态为 `failed` 时）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<Reason>,
    /// 容器的条目（ADR-0036 D61 第 7 点，切片 5 新增）：只有容器类种类的结果行有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub members: Option<MemberCounts>,
    /// 按格式的统计（ADR-0038 D89 第 1 点，切片 7 新增）：只有 PDF、docx / doc、pptx / ppt 解析器的生效结果行有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<FormatStats>,
    /// Markdown 表没有按结构读的情况。与解析完整性无关。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markdown_tables: Option<MarkdownTableNotice>,
}

/// Markdown 的结构化读法提示。回退的文字仍照常参与抽取。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarkdownTableNotice {
    /// 按原文字读的异常表行总数。
    pub skipped_line_count: u32,
    /// 前十处的原文行号，从 1 起。
    #[schemars(length(max = 10))]
    pub skipped_lines: Vec<u32>,
    /// 需要让整份资料沿用文字读法的原因。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<MarkdownTableFallback>,
}

impl MarkdownTableNotice {
    pub const MAX_LINES: usize = 10;

    pub fn is_empty(&self) -> bool {
        self.skipped_line_count == 0 && self.fallback.is_none()
    }

    pub fn valid(&self) -> bool {
        !self.is_empty()
            && self.skipped_lines.len() == (self.skipped_line_count as usize).min(Self::MAX_LINES)
            && self.skipped_lines.first() != Some(&0)
            && self.skipped_lines.windows(2).all(|pair| pair[0] < pair[1])
    }
}

/// 需要回退成文字的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MarkdownTableFallback {
    BlockLimit,
    ColumnLimit,
    PlanningBudget,
    TableHasLinks,
    TableNeedsTextContext,
}

/// `doc show` 按格式的统计（[`DocDetailParse::stats`]，ADR-0038 D89 第 1 点）：由这一代落库的 IR 数出来。
/// 各项只在对应格式出现：PDF 是 `pages` 至 `attachments`；docx / doc 是 `paragraphs` 至 `hidden_text`（doc 没有修订）；
/// pptx / ppt 是 `slides` 至 `notes`。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FormatStats {
    /// PDF 的页数（解析器的 `page_count` 属性）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<u64>,
    /// PDF 的扫描页数（可见文字少、图片覆盖过半而整页识别的页；乱码页不算）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scanned_pages: Option<u64>,
    /// PDF 的 OCR 行数（来源为 `ocr` 的 `text_line` 块：扫描页、乱码页与页面图片上识别出的行）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_lines: Option<u64>,
    /// PDF 的动作数（URI、Launch、GoToR、JavaScript 等动作记下的外部引用，只识别、不访问）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actions: Option<u64>,
    /// PDF 的附件与嵌入文件数（`member` 块）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<u64>,
    /// 文字处理文档的段落数（`paragraph`、`heading`、`list_item` 块，不含表格单元格）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paragraphs: Option<u64>,
    /// 文字处理文档的表格数（`table` 块）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tables: Option<u64>,
    /// 文字处理文档的批注数（`comment` 块）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comments: Option<u64>,
    /// 修订里插入的块数（`revision`，`change = inserted`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revisions_inserted: Option<u64>,
    /// 修订里删除的块数（`revision`，`change = deleted`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revisions_deleted: Option<u64>,
    /// 隐藏文字的块数（`hidden = text`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_text: Option<u64>,
    /// 演示文稿的幻灯片数（解析器的 `slide_count` 属性；没有时按带块的幻灯片数）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slides: Option<u64>,
    /// 隐藏的幻灯片数（有 `hidden = slide` 块的幻灯片）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_slides: Option<u64>,
    /// 演讲者备注数（`notes` 块）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<u64>,
}

/// 容器文档的条目计数（[`DocDetailParse::members`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemberCounts {
    /// IR 里列出的条目数（`member` 块数）：文件、目录、链接与其他都算，含被跳过与被截断的。
    pub listed: u64,
    /// 已展开成文档的子文件数：以本文档为 `parent_document_id`、关系不是 `stream` 的出处所对应的文档（去重）。
    pub published: u64,
}

/// 处理链（LOG-005）的一项：一次尝试。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocDetailChain {
    /// 导入条目的完成时间（RFC 3339，UTC）；首次出处的 `imported_at`。随手记也有。
    pub imported_at: String,
    /// 各代次的尝试，按时间顺序。
    pub attempts: Vec<ChainAttempt>,
}

/// 处理链里一次尝试所属的阶段（ADR-0039 D93 第 9 点，切片 8 新增）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChainStage {
    /// 解析。
    Parse,
    /// 抽取。
    Extract,
    /// 分类（YARA）。
    Classify,
}

/// 处理链里的一次尝试（来自 `job_attempt`，只有枚举与有界整数）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChainAttempt {
    /// 任务 ID。
    pub task_id: String,
    /// 阶段：解析、抽取或分类（切片 8 新增的可选字段）；缺省视为 `parse`，老数据与老输出兼容。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<ChainStage>,
    /// 代次。
    pub generation: u32,
    /// 第几次尝试（从 1 起）。
    pub ordinal: u32,
    /// 结果。
    pub result: AttemptResult,
    /// 原因。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    /// worker 种类。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_kind: Option<WorkerKind>,
    /// 解析器 ID 与版本（成功时才有）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parser_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parser_version: Option<String>,
    /// 耗时（毫秒）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// 实际沙箱等级。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("examples" = ["L0", "L1", "L2", "L3"]))]
    pub sandbox_level: Option<String>,
    /// 缺失项。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<Missing>,
    /// 开始与结束时间（RFC 3339，UTC）；未结束时没有 `ended_at`。
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
}

/// `doc show --content` 的一页内容块（按 IR，PRV-001）。渲染由适配层做（经 `safe_display`，PRV-002）；
/// 这里给的是渲染所需的最小数据：块类型、文本、定位、隐藏与来源标注。
///
/// 刻意不实现 `Debug`：块文本是资料内容（LOG-004）。`DocumentDetail` 因此也不再实现 `Debug`。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ContentPage {
    /// 代次。
    pub generation: u32,
    /// 块，按到达顺序。
    pub blocks: Vec<ContentBlock>,
    /// 分页信息（按块）。
    pub page: crate::ingest::PageInfo,
}

/// 内容页里的一块。不实现 `Debug`（文本是资料内容）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ContentBlock {
    /// 块 ID。
    pub id: String,
    /// 类型与属性（`key_value` 的 `key`、`code` 的 `language`、表格的行列数等都是 untrusted）。
    pub kind: BlockKind,
    /// 文本（untrusted：资料内容）。
    #[schemars(extend("x-untrusted" = true))]
    pub text: String,
    /// 定位。
    pub locator: LocatorText,
    /// 父块 ID（表格的单元格）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// 隐藏原因。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<HiddenReason>,
    /// 文本来源（`strings` 的块渲染时要标注）。
    pub origin: TextOrigin,
}

/// 定位的文本形态：数字与字符串原样给出，渲染层把它们写成 `L12-18`、`B3:C4`、`第 3 页` 等。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LocatorText {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slide: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_start: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_end: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
    /// 记录号（evtx 的事件记录号；ADR-0036 D66 第 7 点，切片 5 新增），渲染成 `记录 42`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_span: Option<Span>,
    /// 坐标框，取整：`[x, y, 宽, 高]`，单位同 IR 的 `locator.bbox`（图片是像素）。切片 6 新增：二维码块渲染成
    /// `位置 (x, y) 宽×高`；OCR 行也带，但文本渲染里不写（太琐碎）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<[i64; 4]>,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::cli::ENVELOPE_VERSION;
    use crate::contract;
    vec![
        contract::<ParseRunParams>("cli.parse-run-params", ENVELOPE_VERSION),
        contract::<ParseSummary>("cli.parse-run", ENVELOPE_VERSION),
        contract::<ParseStatusParams>("cli.parse-status-params", ENVELOPE_VERSION),
        contract::<ParseStatus>("cli.parse-status", ENVELOPE_VERSION),
        contract::<DocReparseParams>("cli.doc-reparse-params", ENVELOPE_VERSION),
        contract::<ParseClearCacheParams>("cli.parse-clear-cache-params", ENVELOPE_VERSION),
        contract::<ParseCacheCleared>("cli.parse-clear-cache-result", ENVELOPE_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn summary() -> ParseSummary {
        ParseSummary {
            op_id: "01900000-0000-7000-8000-0000000000aa".into(),
            trigger: codes::trigger::MANUAL.into(),
            taken: 3,
            done: 2,
            failed: 0,
            unsupported: 1,
            blocked: 0,
            retried: 0,
            redirected: 0,
            truncated: 1,
            failures: std::collections::BTreeMap::new(),
            warnings: ParseWarnings {
                truncated: 1,
                ..ParseWarnings::default()
            },
            sandbox_level: "L2".into(),
            degraded: false,
            missing: vec![Missing::Cgroup],
            net_basis: Some(NetBasis::Seccomp),
            exposed_volumes: Vec::new(),
            limit_reached: false,
            parse_unavailable: false,
            unprotected_locations: Vec::new(),
            conflict: false,
            held: 0,
            children_published: 0,
            estimate: None,
            extract: None,
            pipeline: None,
            registered_loss: None,
            read_as: None,
        }
    }

    // REQ: SBX-002（结果数据与审计 detail 的计数一致）
    #[test]
    fn sbx_002_parse_summary_round_trips_and_omits_empty_optional_fields() {
        let value = serde_json::to_value(summary()).expect("序列化");
        for absent in [
            "exposed_volumes",
            "limit_reached",
            "parse_unavailable",
            "unprotected_locations",
            "conflict",
            "estimate",
        ] {
            assert!(value.get(absent).is_none(), "{absent} 为空时不输出");
        }
        assert_eq!(value["failures"], json!({}));
        assert_eq!(value["sandbox_level"], "L2");
        assert_eq!(value["missing"], json!(["cgroup"]));
        // 切片 5 的计数恒有值（与其他计数一致），为 0 也输出。
        assert_eq!(value["held"], 0);
        assert_eq!(value["children_published"], 0);
        let back: ParseSummary = serde_json::from_value(value).expect("反序列化");
        assert_eq!(back, summary());
    }

    // REQ: ING-009（耗时估算与暂缓的计数，ADR-0036 D61、D62、D68）
    #[test]
    fn ing_009_estimate_held_and_new_run_params_round_trip() {
        let estimate = ParseEstimate {
            remaining_secs: 4_500,
            confirm_minutes: 30,
            basis: "measured".into(),
            long_trees: 2,
        };
        let mut run = summary();
        run.held = 3;
        run.children_published = 120;
        run.estimate = Some(estimate);
        let value = serde_json::to_value(&run).expect("序列化");
        assert_eq!(value["held"], 3);
        assert_eq!(value["children_published"], 120);
        assert_eq!(value["estimate"]["basis"], "measured");
        assert_eq!(value["estimate"]["remaining_secs"], 4_500);
        assert_eq!(
            serde_json::from_value::<ParseSummary>(value).expect("反序列化"),
            run
        );
        // 切片 4 的结果没有这三项：计数缺省为 0，估算为空。
        let mut old = serde_json::to_value(summary()).expect("序列化");
        let object = old.as_object_mut().expect("对象");
        object.remove("held");
        object.remove("children_published");
        let back: ParseSummary = serde_json::from_value(old).expect("旧输出可读");
        assert_eq!((back.held, back.children_published), (0, 0));
        assert!(back.estimate.is_none());

        // `parse run --resume-held [<文档>]`：两个参数都可省略。
        let params = ParseRunParams::default();
        assert!(!params.resume_held && params.document.is_none());
        let params: ParseRunParams =
            serde_json::from_value(json!({ "resume_held": true, "document": "doc_0192f3c1" }))
                .expect("解析");
        assert!(params.resume_held && params.document.as_deref() == Some("doc_0192f3c1"));
        assert!(
            serde_json::from_value::<ParseRunParams>(json!({ "resume": true })).is_err(),
            "拒绝未知字段"
        );

        // 新的触发方式与任务状态。
        assert_eq!(codes::trigger::PASSWORD, "password");
        assert_eq!(codes::trigger::RESUME, "resume");
        assert_eq!(codes::task::HELD, "held");
        assert_eq!(codes::doc_parse::HELD, "held");

        // `parse status` 的三个新计数恒有值。
        let status = ParseStatus {
            tasks: vec![TaskCount {
                state: codes::task::HELD.into(),
                count: 3,
            }],
            failures: Vec::new(),
            running: false,
            awaiting_credentials: 2,
            over_limit: 1,
            held: 3,
            failed: None,
        };
        let value = serde_json::to_value(&status).expect("序列化");
        assert_eq!(value["awaiting_credentials"], 2);
        assert_eq!(value["over_limit"], 1);
        assert_eq!(value["held"], 3);
        assert_eq!(value["tasks"][0]["state"], "held");
        assert_eq!(
            serde_json::from_value::<ParseStatus>(value).expect("反序列化"),
            status
        );
        let mut old = serde_json::to_value(&status).expect("序列化");
        for absent in ["awaiting_credentials", "over_limit", "held"] {
            old.as_object_mut().expect("对象").remove(absent);
        }
        let back: ParseStatus = serde_json::from_value(old).expect("旧输出可读");
        assert_eq!(
            (back.awaiting_credentials, back.over_limit, back.held),
            (0, 0, 0)
        );

        // doc show：容器的条目计数、容器种类的尝试、定位里的记录号。
        let attempt = ChainAttempt {
            task_id: "01900000-0000-7000-8000-0000000000f1".into(),
            generation: 0,
            ordinal: 1,
            result: AttemptResult::Done,
            reason: None,
            worker_kind: Some(WorkerKind::Container),
            parser_id: Some("clairmap.archive".into()),
            parser_version: Some("1".into()),
            duration_ms: Some(12),
            sandbox_level: Some("L2".into()),
            missing: vec![],
            stage: None,
            started_at: "2026-12-03T08:00:01.000Z".into(),
            ended_at: Some("2026-12-03T08:00:01.012Z".into()),
        };
        let value = serde_json::to_value(&attempt).expect("序列化");
        assert_eq!(value["worker_kind"], "container");
        let parse = DocDetailParse {
            markdown_tables: None,
            generation: 0,
            state: codes::result::CURRENT.into(),
            parser_id: Some("clairmap.archive".into()),
            parser_version: Some("1".into()),
            detected: Some("zip".into()),
            encoding: None,
            declared_extension: Some("zip".into()),
            extension_mismatch: false,
            quality: vec![QualityFlag::Encrypted],
            blocks: 150,
            omitted_blocks: 0,
            omitted_bytes: 0,
            task_id: None,
            task_state: codes::task::DONE.into(),
            failure_reason: None,
            members: Some(MemberCounts {
                listed: 150,
                published: 120,
            }),
            stats: None,
        };
        let value = serde_json::to_value(&parse).expect("序列化");
        assert_eq!(value["members"], json!({ "listed": 150, "published": 120 }));
        assert!(value.get("stats").is_none(), "没有统计时不出现");
        assert_eq!(value["quality"], json!(["encrypted"]));
        assert_eq!(
            serde_json::from_value::<DocDetailParse>(value).expect("反序列化"),
            parse
        );
        let locator = LocatorText {
            record: Some(42),
            ..LocatorText::default()
        };
        let value = serde_json::to_value(&locator).expect("序列化");
        assert_eq!(value, json!({ "record": 42 }));
        assert_eq!(
            serde_json::from_value::<LocatorText>(value).expect("反序列化"),
            locator
        );
    }

    // REQ: LOG-005（处理链的阶段，ADR-0039 D93 第 9 点）
    #[test]
    fn log_005_chain_attempts_carry_an_optional_stage() {
        let attempt = ChainAttempt {
            task_id: "01900000-0000-7000-8000-0000000000f2".into(),
            stage: Some(ChainStage::Extract),
            generation: 0,
            ordinal: 1,
            result: AttemptResult::Done,
            reason: None,
            worker_kind: None,
            parser_id: Some("clairmap.rules".into()),
            parser_version: Some("1".into()),
            duration_ms: Some(7),
            sandbox_level: None,
            missing: vec![],
            started_at: "2026-12-06T08:00:01.000Z".into(),
            ended_at: Some("2026-12-06T08:00:01.007Z".into()),
        };
        let value = serde_json::to_value(&attempt).expect("序列化");
        assert_eq!(value["stage"], "extract");
        assert_eq!(
            serde_json::from_value::<ChainAttempt>(value).expect("反序列化"),
            attempt
        );
        // 老输出没有 stage：读回来是空，视为解析。
        let old = serde_json::json!({
            "task_id": "01900000-0000-7000-8000-0000000000f3",
            "generation": 0,
            "ordinal": 1,
            "result": "done",
            "started_at": "2026-12-03T08:00:01.000Z"
        });
        let back: ChainAttempt = serde_json::from_value(old).expect("老输出可读");
        assert_eq!(back.stage, None);
        for (stage, name) in [
            (ChainStage::Parse, "parse"),
            (ChainStage::Extract, "extract"),
            (ChainStage::Classify, "classify"),
        ] {
            assert_eq!(serde_json::to_value(stage).expect("序列化"), json!(name));
        }
    }

    // REQ: EXT-001（解析之后自动接续抽取，ADR-0039 D93 第 4 点）
    #[test]
    fn ext_001_parse_summary_embeds_an_optional_extract_summary() {
        let mut run = summary();
        assert!(
            serde_json::to_value(&run)
                .expect("序列化")
                .get("extract")
                .is_none(),
            "没有接续抽取时不写出"
        );
        run.extract = Some(crate::extract_cmd::ExtractSummary {
            op_id: "01900000-0000-7000-8000-0000000000bb".into(),
            trigger: crate::extract_cmd::ExtractTrigger::Auto,
            documents: 1,
            done: 1,
            failed: 0,
            timeout: 0,
            truncated: 0,
            mentions_new: 2,
            mentions_updated: 0,
            mentions_retired: 0,
            suppressed: 0,
            judgements_unjudged: 0,
            judgements_unpublished: 0,
            tags_new: 0,
            tags_retired: 0,
            classify: None,
            ruleset: "ab".repeat(32),
            canon_v: 1,
            interrupted: false,
            remaining: 0,
            stale_reasons: None,
            unavailable: None,
            registered_loss: None,
        });
        let value = serde_json::to_value(&run).expect("序列化");
        assert_eq!(value["extract"]["trigger"], "auto");
        assert_eq!(value["extract"]["mentions_new"], 2);
        assert_eq!(
            serde_json::from_value::<ParseSummary>(value).expect("反序列化"),
            run
        );
    }

    // REQ: PRS-009（OCR 缓存的清空，ADR-0038 D86 第 4 点）
    #[test]
    fn prs_009_clear_cache_params_and_result_round_trip() {
        let params: ParseClearCacheParams = serde_json::from_value(json!({})).expect("全部可省略");
        assert_eq!(params, ParseClearCacheParams::default());
        let params: ParseClearCacheParams =
            serde_json::from_value(json!({ "project": "p1" })).expect("解析");
        assert_eq!(params.project.as_deref(), Some("p1"));
        assert!(
            serde_json::from_value::<ParseClearCacheParams>(json!({ "all": true })).is_err(),
            "拒绝未知字段"
        );
        let value = serde_json::to_value(ParseCacheCleared { removed: 3 }).expect("序列化");
        assert_eq!(value, json!({ "removed": 3 }));
        assert_eq!(
            serde_json::from_value::<ParseCacheCleared>(value).expect("反序列化"),
            ParseCacheCleared { removed: 3 }
        );
        let schema = crate::find_contract("cli.parse-clear-cache-params")
            .expect("已登记")
            .schema();
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(
            crate::contract_name_of::<ParseCacheCleared>(),
            Some("cli.parse-clear-cache-result")
        );
    }

    #[test]
    fn arc_006_parse_codes_match_the_schema_examples() {
        let schema = serde_json::to_value(schemars::schema_for!(ParseSummary)).expect("Schema");
        let trigger = schema["properties"]["trigger"]["examples"]
            .as_array()
            .expect("examples")
            .iter()
            .map(|v| v.as_str().expect("str").to_string())
            .collect::<Vec<_>>();
        assert_eq!(trigger, codes::trigger::ALL);
        let schema = serde_json::to_value(schemars::schema_for!(TaskCount)).expect("Schema");
        assert_eq!(
            schema["properties"]["state"]["examples"],
            json!(codes::task::ALL)
        );
        let schema = serde_json::to_value(schemars::schema_for!(FailedDocument)).expect("Schema");
        let states = schema["properties"]["state"]["examples"]
            .as_array()
            .expect("examples")
            .iter()
            .map(|v| v.as_str().expect("str").to_string())
            .collect::<Vec<_>>();
        assert_eq!(states, ["failed", "unsupported", "blocked", "held", "done"]);
        let schema = serde_json::to_value(schemars::schema_for!(ParseSummary)).expect("Schema");
        let trigger = schema["properties"]["trigger"]["examples"]
            .as_array()
            .expect("examples")
            .iter()
            .map(|v| v.as_str().expect("str").to_string())
            .collect::<Vec<_>>();
        assert_eq!(trigger, codes::trigger::ALL);
        let schema = serde_json::to_value(schemars::schema_for!(DocDetailParse)).expect("Schema");
        assert_eq!(
            schema["properties"]["task_state"]["examples"],
            json!(codes::task::ALL)
        );
        let schema = serde_json::to_value(schemars::schema_for!(crate::ingest::DocumentSummary))
            .expect("Schema");
        assert_eq!(
            schema["properties"]["parse_status"]["examples"],
            json!(codes::doc_parse::ALL)
        );
    }

    #[test]
    fn arc_006_parse_params_reject_unknown_fields_and_default_to_optional() {
        assert_eq!(
            serde_json::from_value::<ParseRunParams>(json!({})).expect("全部可省略"),
            ParseRunParams::default()
        );
        assert_eq!(
            serde_json::from_value::<ParseStatusParams>(json!({})).expect("全部可省略"),
            ParseStatusParams::default()
        );
        assert!(
            serde_json::from_value::<ParseRunParams>(json!({ "retry": true })).is_err(),
            "拒绝未知字段"
        );
        assert!(
            serde_json::from_value::<DocReparseParams>(json!({})).is_err(),
            "文档必填"
        );
        assert!(
            serde_json::from_value::<ParseStatusParams>(json!({ "limit": -1 })).is_err(),
            "负数被拒绝"
        );
    }

    // REQ: LOG-005
    #[test]
    fn log_005_chain_and_content_page_round_trip() {
        let chain = DocDetailChain {
            imported_at: "2026-12-03T08:00:00.000Z".into(),
            attempts: vec![ChainAttempt {
                task_id: "01900000-0000-7000-8000-0000000000f1".into(),
                generation: 0,
                ordinal: 1,
                result: AttemptResult::Done,
                reason: None,
                worker_kind: Some(WorkerKind::Text),
                parser_id: Some("clairmap.text".into()),
                parser_version: Some("1".into()),
                duration_ms: Some(12),
                sandbox_level: Some("L2".into()),
                missing: vec![Missing::Cgroup],
                stage: None,
                started_at: "2026-12-03T08:00:01.000Z".into(),
                ended_at: Some("2026-12-03T08:00:01.012Z".into()),
            }],
        };
        let value = serde_json::to_value(&chain).expect("序列化");
        assert_eq!(value["attempts"][0]["result"], "done");
        assert_eq!(value["attempts"][0]["worker_kind"], "text");
        assert!(value["attempts"][0].get("reason").is_none());
        assert_eq!(
            serde_json::from_value::<DocDetailChain>(value).expect("反序列化"),
            chain
        );

        let page = ContentPage {
            generation: 0,
            blocks: vec![ContentBlock {
                id: "blk_00000000000000000000000000000000".into(),
                kind: BlockKind::KeyValue {
                    key: "spring.datasource.password".into(),
                },
                text: "Admin@123".into(),
                locator: LocatorText {
                    line_start: Some(3),
                    line_end: Some(3),
                    source_span: Some(Span { start: 10, end: 42 }),
                    ..LocatorText::default()
                },
                parent: None,
                hidden: None,
                origin: TextOrigin::Native,
            }],
            page: crate::ingest::PageInfo {
                offset: 0,
                limit: 200,
                total: 1,
            },
        };
        let value = serde_json::to_value(&page).expect("序列化");
        assert_eq!(value["blocks"][0]["kind"]["type"], "key_value");
        assert_eq!(value["blocks"][0]["locator"]["source_span"]["start"], 10);
        // 内容页不实现 Debug（块文本是资料内容），所以用 `==` 比较而不是 `assert_eq!`
        assert!(
            serde_json::from_value::<ContentPage>(value).expect("反序列化") == page,
            "内容页往返一致"
        );
    }
}
