//! `llm` 命令组的契约：模型配置、连通测试与分档、硬件探测、任务运行与队列（LLM-001 至 LLM-006、LLM-008 至 LLM-010，
//! LOG-006；ADR-0041 D107–D113；规范 docs/specs/llm.md）。
//!
//! # 两条轴
//!
//! - **去向**（[`LlmKind`]）决定出机闸门：`local`（回环地址上的服务）、`self-hosted`（用户自己部署在内网或云服务器上的服务）、
//!   `online`（第三方在线服务）。前两者都是本地处理，不需要授权；`online` 在假名化（LLM-011，M4）可用之前不能发送项目数据，
//!   只能做连通测试。
//! - **档位**（[`LlmConfigView::tier`]，0–4）决定开放哪些任务、分块多大、输出上限多少。档位不绑定模型名：`llm test` 跑内置探针，
//!   按结果建议档位并写回配置；`llm test --tier` 手动指定。`online` 的配置固定为 4 档。
//!
//! # 秘密值
//!
//! API Key 不经命令行参数、也不经本模块的参数类型（红线 8、LLM-001）：`llm config-add` 只有 `--api-key-stdin` 开关与
//! `--api-key-env <变量名>`（只给变量名）。适配层读入后经核心引擎的一次性输入交给命令（`clairmap_core::Engine::with_password_input`），
//! 核心存进全局库（主密钥派生的密钥加密的 SQLCipher 库）。任何输出类型都没有 API Key，只有 [`LlmConfigView::has_api_key`]。
//!
//! # 明文
//!
//! 候选的值与依据句是资料内容（untrusted），所以 [`LlmCandidate`]、[`LlmRunReport`]、[`LlmJobResult`] 刻意不实现 `Debug`。
//! 提示词与模型输出只存在项目库里（LOG-006），不进任何输出类型。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// 推理服务的协议（LLM-001）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LlmProtocol {
    /// OpenAI 兼容接口（Chat Completions，`<Base URL>/chat/completions`；Base URL 通常以 `/v1` 结尾）。
    Openai,
    /// Anthropic 接口（Messages，`<Base URL>/v1/messages`）。
    Anthropic,
}

/// 配置的去向类别（LLM-002、ADR-0041 D108）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LlmKind {
    /// 本机：Base URL 的主机解析到回环地址。
    Local,
    /// 自托管：用户自己部署的模型服务（内网或云服务器上）。明文发送，不需要授权；解析到公网地址时提醒并建议 HTTPS。
    SelfHosted,
    /// 在线服务：第三方 API。假名化（LLM-011）可用之前只能做连通测试，不能发送项目数据。
    Online,
}

/// 出机闸门复核出来的地址类别（审计 `llm_call` 的 `address` 也是它）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AddressClass {
    /// 回环地址（127.0.0.0/8、::1）。
    Loopback,
    /// 私有与本地链路地址（10/8、172.16/12、192.168/16、100.64/10、169.254/16、fc00::/7、fe80::/10）。
    Private,
    /// 其余可路由的地址。
    Public,
}

/// 结构化输出的方式（LLM-003）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StructuredMode {
    /// OpenAI 兼容接口的结构化响应格式（`response_format` 的 `json_schema`，`strict`）。
    JsonSchema,
    /// Anthropic 接口的工具调用 Schema（强制调用唯一的工具，结果是工具的输入）。
    ToolSchema,
    /// 服务不支持约束：只在提示词里给 Schema，严格解析 + 有限重试。
    StrictParse,
}

/// 档位的来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TierSource {
    /// `llm test` 的探针建议。
    Probe,
    /// 用户用 `--tier` 指定。
    Manual,
    /// 去向是 `online`，固定 4 档。
    Online,
}

/// LLM-006 任务集 v1 的任务（ADR-0041 D110）。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LlmTask {
    /// 文档分类与敏感级别（最低 1 档）。
    Classify,
    /// 表头映射辅助（最低 1 档）：给表格的每一列建议一个列类型，供规则使用。
    HeaderMap,
    /// 随手记的实体与关系抽取（最低 1 档），产出候选。
    NoteExtract,
    /// 文档块的实体与关系抽取（最低 1 档；1 档只处理用户指定的文档）。
    BlockExtract,
    /// 对同规则与同键或物理列的命中作三态判断（不生成任何值）。
    HitJudge,
}

impl LlmTask {
    /// 全部任务。
    pub const ALL: [Self; 5] = [
        Self::Classify,
        Self::HeaderMap,
        Self::NoteExtract,
        Self::BlockExtract,
        Self::HitJudge,
    ];

    /// 任务名（与 serde 名相同）。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Classify => "classify",
            Self::HeaderMap => "header_map",
            Self::NoteExtract => "note_extract",
            Self::BlockExtract => "block_extract",
            Self::HitJudge => "hit_judge",
        }
    }

    /// 任务的最低档位（ADR-0041 D110；需求清单附录 C 的分档表）。
    pub const fn min_tier(self) -> u8 {
        match self {
            Self::Classify
            | Self::HeaderMap
            | Self::NoteExtract
            | Self::BlockExtract
            | Self::HitJudge => 1,
        }
    }
}

/// 任务的优先级（LLM-009）。
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LlmPriority {
    /// 低。
    Low,
    /// 普通（缺省）。
    #[default]
    Normal,
    /// 高。
    High,
}

/// 档位的上限（0–4）。
pub const TIER_MAX: u8 = 4;

// ---------------------------------------------------------------------------------------------
// llm config-*
// ---------------------------------------------------------------------------------------------

/// 资源级（ADR-0042 D114）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum ResourceLevel {
    A,
    B,
    C,
}

impl ResourceLevel {
    pub const fn label(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
        }
    }
}

/// 兼容第一包 JSON 中的整数；CLI 与新调用可给 `2B`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TierInput {
    Ability(u8),
    Label(String),
}

/// `llm config-add` 的参数。没有接收 API Key 的字段（见模块说明）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmConfigAddParams {
    /// 配置名：1–32 个字符，只能是字母、数字、`-`、`_`、`.`，以字母或数字开头；不区分大小写地唯一。
    pub name: String,
    /// 协议。
    pub protocol: LlmProtocol,
    /// Base URL：`http://` 或 `https://` 开头，主机可以是域名、IPv4 或方括号里的 IPv6，可带端口与路径；不能带用户名、
    /// 查询串与片段。OpenAI 兼容接口通常以 `/v1` 结尾（请求发到 `<Base URL>/chat/completions`）；Anthropic 接口不带 `/v1`
    /// （请求发到 `<Base URL>/v1/messages`）。
    pub base_url: String,
    /// 模型名（原样放进请求体）：1–128 个可打印字符。
    pub model: String,
    /// 去向类别。缺省时按 Base URL 的主机解析结果推断：回环为 `local`，私有地址为 `self-hosted`；解析到公网地址时必须显式声明，
    /// 否则以 `USAGE` 失败。
    #[serde(default)]
    pub kind: Option<LlmKind>,
    /// 从标准输入读一行作为 API Key（与 `api_key_env` 二选一；都不给时不保存 API Key）。
    #[serde(default)]
    pub api_key_stdin: bool,
    /// 从这个环境变量读 API Key（只给变量名，读入后保存；以后不再读这个变量）。
    #[serde(default)]
    pub api_key_env: Option<String>,
    /// 手动指定档位（0–4），等同于之后运行 `llm test --tier`。`online` 的配置固定 4 档，不能指定。
    #[serde(default)]
    pub tier: Option<TierInput>,
    /// 当前关系模板在主集、留出集上的实测精确率，整数基点；必须成对提供。
    #[serde(default)]
    pub relation_precision_main: Option<u16>,
    #[serde(default)]
    pub relation_precision_holdout: Option<u16>,
    /// 设为缺省配置。本机还没有任何配置时，第一套配置自动成为缺省。
    #[serde(default)]
    pub default: bool,
    /// 已有同名配置时替换它（API Key 不给就沿用原来的）。不加时同名以 `CONFLICT` 失败。
    #[serde(default)]
    pub replace: bool,
}

/// 只指名一套配置的参数（`llm config-show`、`config-default`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmConfigTargetParams {
    /// 配置名（不区分大小写）。
    pub name: String,
}

/// `llm config-remove` 的参数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmConfigRemoveParams {
    /// 配置名（不区分大小写）。
    pub name: String,
    /// 确认彻底删除。
    #[serde(default)]
    pub yes: bool,
    /// 核心在交互确认时固定的配置 ID。
    #[serde(default)]
    pub if_config_id: Option<String>,
}

/// `llm config-list` 的参数（没有参数）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmConfigListParams {}

/// 测出来的速度（`llm test` 写回配置，入队时据此估算耗时）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LlmSpeed {
    /// 提示词处理速度（token / 秒）。服务不报时按耗时与估算的 token 数算。
    pub prompt_tps: f64,
    /// 生成速度（token / 秒）。
    pub generate_tps: f64,
}

/// 一套模型配置（不含 API Key）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LlmConfigView {
    /// 这一版配置的标识。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_id: Option<String>,
    /// 配置名。
    pub name: String,
    /// 协议。
    pub protocol: LlmProtocol,
    /// Base URL（用户自己给的地址，不是资料内容）。
    pub base_url: String,
    /// 模型名。
    pub model: String,
    /// 去向类别。
    pub kind: LlmKind,
    /// 去向是否由用户显式声明（没有声明的配置每次连接时还要满足推断时的条件：回环或私有地址）。
    pub kind_declared: bool,
    /// 档位（0–4）；没有测过、也没有手动指定时为空，路由不会自动选它。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<u8>,
    /// 资源级（没有实测或手动值时为空，运行时按 A 处理）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_level: Option<ResourceLevel>,
    /// 经探针确认的有效并发；缺省为一路。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concurrency: Option<u8>,
    /// 相同前缀能否显著缩短首字时间。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix_cache: Option<bool>,
    /// 关思考的参数方式；`omit` 表示不发扩展参数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    /// 档位的来源。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier_source: Option<TierSource>,
    /// `llm test` 测出的结构化输出方式；没测过为空（运行时先试协议的约束方式）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured: Option<StructuredMode>,
    /// 是否通过关系准入；无评测证据时采用能力档 2 起开放的过渡策略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relations_admitted: Option<bool>,
    /// `llm test` 测出的速度。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<LlmSpeed>,
    /// `llm test` 测出的可用上下文长度（token，探针确认过的最大值）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u32>,
    /// 是否保存了 API Key（只给有无，不给值、长度与前缀）。
    pub has_api_key: bool,
    /// 是否是缺省配置。
    pub is_default: bool,
    /// 加入时间（RFC 3339，UTC）。
    pub created_at: String,
    /// 最近一次 `llm test` 的时间。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tested_at: Option<String>,
}

/// 配置相关的提醒（不是错误：命令照常完成）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmWarning {
    /// 机读代码：`public_address`（自托管配置解析到公网地址）、`plain_http_public`（公网地址上用了 http）、
    /// `online_gated`（在线服务在假名化可用前不能处理项目数据）、`no_tier`（还没有档位，路由不会自动选它）。
    pub code: String,
    /// 给人看的说明。
    pub message: String,
    /// 与入口无关的处理建议。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advice: Option<Box<crate::cli::CommandAdvice>>,
}

/// `llm config-add` 的输出。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LlmConfigAddResult {
    /// 保存后的配置。
    pub config: LlmConfigView,
    /// 是否替换了同名配置。
    pub replaced: bool,
    /// 提醒。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<LlmWarning>,
}

/// `llm config-list` 的输出。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LlmConfigList {
    /// 全部配置，按名称排序。
    pub configs: Vec<LlmConfigView>,
    /// 缺省配置的名称；没有配置时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
}

/// `llm config-show` 的输出。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LlmConfigDetail {
    /// 配置。
    pub config: LlmConfigView,
    /// 现在解析 Base URL 的主机得到的地址类别；解析失败时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<AddressClass>,
    /// 提醒（与 `config-add` 相同的口径，按现在的解析结果给出）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<LlmWarning>,
}

/// `llm config-default` 与 `config-remove` 的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmConfigChangeResult {
    /// 涉及的配置名。
    pub name: String,
    /// 是否有变化（已经是缺省时 `config-default` 为 `false`）。
    pub changed: bool,
    /// 变更后的缺省配置；删掉缺省配置后自动改选名称最小的一套，没有配置时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// llm test
// ---------------------------------------------------------------------------------------------

/// `llm test` 的参数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmTestParams {
    /// 配置名；缺省为缺省配置。
    #[serde(default)]
    pub name: Option<String>,
    /// 手动指定档位（0–4）：仍跑连通探针，但不按探针结果改档位。
    #[serde(default)]
    pub tier: Option<TierInput>,
    /// 成对提供同一配置在主集与留出集的实测关系精确率（基点）。
    #[serde(default)]
    pub relation_precision_main: Option<u16>,
    #[serde(default)]
    pub relation_precision_holdout: Option<u16>,
    /// 只测连通、结构化输出与生成速度，不跑上下文与准确率探针。
    #[serde(default)]
    pub quick: bool,
}

/// 一项探针的结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LlmProbe {
    /// 探针名：`connect`、`structured`、`speed`、`context`、`accuracy`。
    pub name: String,
    /// 是否通过。
    pub passed: bool,
    /// 测出的数值（`speed` 是生成 token/秒，`context` 是 token 数，`accuracy` 是 0–1 的比例）；不适用时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// 说明（失败时是原因分类，不含响应体）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// 耗时（毫秒）。
    pub duration_ms: u64,
}

/// `llm test` 的输出。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LlmTestReport {
    /// 配置。正常收尾时反映写回结果，中断时是测试开始时的配置。
    pub config: LlmConfigView,
    /// 这次连接复核出来的地址类别；没有连上（闸门拒绝或解析失败）时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<AddressClass>,
    /// 服务支持的结构化输出方式（LLM-003）；没有连上或输出不合 Schema 时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured: Option<StructuredMode>,
    /// 按执行顺序列出的已完成探针，含通过与未通过的结果。
    pub probes: Vec<LlmProbe>,
    /// 按探针建议的档位（`quick` 或连通失败时为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_tier: Option<u8>,
    /// 写回配置的档位。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_tier: Option<u8>,
    /// 提醒。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<LlmWarning>,
    /// 中断时为真，配置没有写回。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interrupted: bool,
}

// ---------------------------------------------------------------------------------------------
// llm hw
// ---------------------------------------------------------------------------------------------

/// `llm hw` 的参数（没有参数）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmHwParams {}

/// 一块 GPU。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmGpu {
    /// 厂商：`nvidia`、`amd`、`intel`、`apple`、`other`。
    pub vendor: String,
    /// 显存（MiB）；读不到时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u64>,
    /// 是否与 CPU 共用内存（Apple Silicon 的统一内存、核显）。
    pub unified: bool,
}

/// 一条模型推荐。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmRecommendation {
    /// 档位。
    pub tier: u8,
    /// 模型规模的说明（如“4B 级稠密模型”“30B 级 MoE（激活 3B）”）。
    pub model_class: String,
    /// 建议的量化（如 `Q4_K_M`）。
    pub quantization: String,
    /// 估计占用的内存（MiB）。
    pub memory_mb: u64,
    /// 说明（为什么推荐、速度预期）。
    pub note: String,
}

/// `llm hw` 的输出（LLM-008）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LlmHardware {
    /// 操作系统（`linux`、`windows`、`macos`）。
    pub os: String,
    /// CPU 架构（`x86_64`、`aarch64`）。
    pub arch: String,
    /// 逻辑核数。
    pub logical_cores: u32,
    /// 物理核数；读不到时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical_cores: Option<u32>,
    /// 推理相关的指令集（`avx2`、`avx512f`、`avx_vnni`、`fma`、`f16c`、`neon`、`dotprod` 等）。
    pub isa: Vec<String>,
    /// 物理内存（MiB）；读不到时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_total_mb: Option<u64>,
    /// 可用内存（MiB）；读不到时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_available_mb: Option<u64>,
    /// 探测到的 GPU。没有或探测不到时为空。
    pub gpus: Vec<LlmGpu>,
    /// GPU 是否能探测（Windows 上本版不探测独立显卡，见规范）。
    pub gpu_detection: bool,
    /// 建议的档位（本机跑得动的最高档）。
    pub suggested_tier: u8,
    /// 推荐，从建议档位往下列。
    pub recommendations: Vec<LlmRecommendation>,
    /// 补充说明（MoE 模型的内存与速度特点等）。
    pub notes: Vec<String>,
}

// ---------------------------------------------------------------------------------------------
// llm run / llm queue
// ---------------------------------------------------------------------------------------------

/// `llm run` 的参数：`document`、`notes`、`all` 恰好给一个。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmRunParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 要处理的文档（文档 ID 或前缀，规则同 `doc show`）。这就是“用户指定的文档”（LLM-009）。
    #[serde(default)]
    pub document: Option<String>,
    /// 处理随手记：本项目里不超过短笔记阈值、当前模板版本还没处理过的笔记（NTE-004 的模型一半）。
    #[serde(default)]
    pub notes: bool,
    /// 处理本项目全部已解析的文档：批量块抽取需要资源级 B/C；无资源级的旧配置需要能力档 2。
    #[serde(default)]
    pub all: bool,
    /// 批量消费的时长预算，例如 `30m` 或 `8h`；只与 `all` 一起用。
    #[serde(default)]
    pub budget: Option<String>,
    /// 仅指定文档的评测任务：临时开启关系，不改变配置的准入结论。
    #[serde(default)]
    pub relation_eval: bool,
    /// 仅用于对照评测的紧凑抽取模板。
    #[serde(default)]
    pub compact_eval: bool,
    /// 只跑这些任务（逗号分隔：`classify`、`header_map`、`note_extract`、`block_extract`）；缺省为适用于该文档的全部任务。
    #[serde(default)]
    pub task: Option<String>,
    /// 指定配置（按任务指定：对本次的所有任务生效）；缺省按档位路由。
    #[serde(default)]
    pub config: Option<String>,
    /// 优先级；缺省 `normal`。
    #[serde(default)]
    pub priority: Option<LlmPriority>,
    /// 只入队，不处理（之后用 `llm queue-resume` 处理）。
    #[serde(default)]
    pub enqueue_only: bool,
    /// 短笔记阈值（字符数，缺省 2000）：`--notes` 只选不超过它的笔记，更长的按文件处理（用文档 ID 指定）。
    #[serde(default)]
    pub note_max_chars: Option<u32>,
}

/// 没有入队的任务及原因（0 档行为：退回或跳过，不报错）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmSkip {
    /// 任务。
    pub task: LlmTask,
    /// 文档 ID；与文档无关的原因（没有模型配置）为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    /// 机读代码：`no_config`（没有模型配置）、`needs_tier`（需要更高档位的模型）、`not_applicable`（文档没有表格等）、
    /// `already_done`（同一模板版本已处理过）、`gate`（出机闸门拒绝，如在线服务）、`not_parsed`（文档还没有解析结果）。
    pub code: String,
    /// 需要的最低档位（`needs_tier` 时有）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_tier: Option<u8>,
    /// 给人看的说明（如“需要 1 档以上的模型”）。
    pub message: String,
    /// 与入口无关的跳过说明或处理建议。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advice: Option<Box<crate::cli::CommandAdvice>>,
}

/// 队列里的一项任务。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LlmJobView {
    /// 任务 ID（UUIDv7）。
    pub job_id: String,
    /// 任务。
    pub task: LlmTask,
    /// 文档 ID。
    pub document_id: String,
    /// 状态：`queued`、`running`、`paused`、`done`、`partial`、`failed`、`cancelled`。
    /// `partial` 只用于命中判断：判好的已生效，还有几处没判成，见 `gaps`。
    pub state: String,
    /// 优先级。
    pub priority: LlmPriority,
    /// 使用的配置名。
    pub config: String,
    /// 分块总数与已完成数（暂停恢复后从下一块继续，不重复处理）。
    pub chunks_total: u32,
    /// 已完成的分块数。
    pub chunks_done: u32,
    /// 按 `llm test` 测到的速度估算的剩余耗时（秒）；配置没有测速时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta_seconds: Option<u64>,
    /// 失败的原因分类（`failed` 时）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// 有没答好的块时，坏了几块、为什么、结果生效没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gaps: Option<LlmJobGaps>,
    /// 入队时间。
    pub created_at: String,
}

/// 一项任务里没答好的部分。命令行、桌面与 `--json` 用同一份数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmJobGaps {
    /// 答好的块数（命中判断是组数，下同）。
    pub answered: u32,
    /// 问过、没答好的块数。
    pub unanswered: u32,
    /// 中途停下、没问到的块数。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unasked: u32,
    /// `unanswered` 按原因分开：`invalid_output`（答得不合规）、`timeout`（超时）、`unreachable`（连不上或断开）、
    /// `busy`（请求太多）、`server_error`（服务报错）、`rejected`（服务不收这一块）、`too_long`（这一块太长）、
    /// `bad_response`（响应读不懂）、`auth`（密钥或权限不对）、`not_found`（模型名或地址不对）、
    /// `refused`（其他拒绝，例如证书不对）、`higher_unavailable`（答得不合规，换的更高档模型又用不了）。
    pub reasons: Vec<LlmGapReason>,
    /// 命中判断：判了几处，已经生效；没生效的不计。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judged: Option<u32>,
    /// 命中判断：几处没判成，保持原样。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unjudged: Option<u32>,
    /// 命中判断：没判成的里面，答得不合规最多的已经试过几轮。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tries: Option<u32>,
    /// 命中判断：没判成的都是答得不合规，且都已试过至少两轮，用现有的模型再跑多半还是这样。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exhausted: bool,
    /// 给人看的说明，不含命令。
    pub message: String,
}

/// 一种没答好的原因与块数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmGapReason {
    /// 原因代码，见 [`LlmJobGaps::reasons`]。
    pub reason: String,
    /// 块数。
    pub count: u32,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// 模型服务用不了，队列提前停下；没问完的任务留在队列里。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmStopped {
    /// 原因，取值同 [`LlmJobGaps::reasons`]。
    pub reason: String,
    /// 停下时正在做的那一项；它不在队列里，要单独重跑。
    pub task: LlmTask,
    /// 停下时正在做的那份文档。
    pub document_id: String,
    /// 给人看的说明，不含命令。
    pub message: String,
}

/// 一个候选（LLM-004 落地校验之后；被拒绝的也记录，带原因）。不实现 `Debug`：值与依据句是资料内容。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LlmCandidate {
    /// 候选 ID（UUIDv7）。
    pub candidate_id: String,
    /// 产生它的任务。
    pub task: LlmTask,
    /// 候选种类：`entity`、`relation`、`classification`、`column`、`hit_judgement`。
    pub kind: String,
    /// 类型：实体类型（`ontology.md` 的类型名）、关系类型、分类的 `category/sensitivity`、列类型。
    pub label: String,
    /// 值：实体的原文片段、分类的级别、列的表头文字。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub value: Option<String>,
    /// 原文位置：块 ID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    /// 原文位置：块内的字符偏移（从 0 起，按 Unicode 标量值计）与长度。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u32>,
    /// 原文片段的长度（字符）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<u32>,
    /// 关系的依据句（原文里找得到的句子）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub evidence: Option<String>,
    /// 关系的两端（候选 ID）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// 关系的终点。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// `accepted`（通过落地校验）或 `rejected`。
    pub state: String,
    /// 拒绝的原因代码（`not_in_source`、`forbidden_type`、`unknown_type`、`bad_format`、`bad_endpoint`、`no_evidence`、`out_of_range`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 产生它的配置名、模型与模板版本（LLM-010）。
    pub config: String,
    /// 模型名。
    pub model: String,
    /// 提示词模板的版本（如 `note_extract@1`）。
    pub template: String,
    /// 产生它的任务 ID。
    pub job_id: String,
    /// 判断任务关联的规则提及 ID；其他候选为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention_id: Option<String>,
}

/// 与上一次同任务、同文档的结果对比（LLM-010）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmRunComparison {
    /// 上一次的任务 ID。
    pub previous_job_id: String,
    /// 上一次的模板版本。
    pub previous_template: String,
    /// 两次都有的候选数（按种类、类型与值比较）。
    pub same: u32,
    /// 这次新出现的。
    pub added: u32,
    /// 上次有、这次没有的。
    pub removed: u32,
}

/// 一项任务处理完的结果。不实现 `Debug`（含候选）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LlmJobResult {
    /// 已入队的任务重新选块后没有适用内容时的说明。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advice: Option<Box<crate::cli::CommandAdvice>>,
    /// 任务。
    pub job: LlmJobView,
    /// 通过落地校验、已经生效的候选数；整份没生效时为 0，见 `job.gaps`。命中判断是判为真的条数。
    pub accepted: u32,
    /// 被拒绝的候选数；整份没生效时为 0。命中判断是疑似误报的条数。
    pub rejected: u32,
    /// 结论为拿不准的命中判断数；整份没生效时为 0。
    #[serde(default)]
    pub uncertain: u32,
    /// 模型调用次数（含重试）。
    pub calls: u32,
    /// 所有有响应的调用均提供用量时，给出生成 token 合计。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// 通过校验的候选（被拒绝的只计数，详情在项目库里）；整份没生效时为空。
    pub candidates: Vec<LlmCandidate>,
    /// 与上一次的对比；第一次处理时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comparison: Option<LlmRunComparison>,
}

/// `llm run` 与 `llm queue-resume` 的输出。不实现 `Debug`。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LlmRunReport {
    /// 这次入队的任务数。
    pub enqueued: u32,
    /// 没有入队的任务及原因。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<LlmSkip>,
    /// 这次处理完（或停下）的任务。
    pub results: Vec<LlmJobResult>,
    /// 处理是否因暂停而停下（队列里还有任务）。
    pub paused: bool,
    /// 队列里还剩的任务数（`queued` 与 `paused`）。
    pub remaining: u32,
    /// 剩余任务的预计耗时（秒）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta_seconds: Option<u64>,
    /// 另一个进程正在处理本项目的队列：这次只入队，任务由它接着处理。
    #[serde(default)]
    pub busy: bool,
    /// 有排队任务因时长预算未启动。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub budget_exhausted: bool,
    /// 模型服务用不了，处理提前停下。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<LlmStopped>,
}

/// `llm queue` 的参数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmQueueParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 也列出已结束的任务（`done`、`partial`、`failed`、`cancelled`），按入队时间从新到旧，至多 50 项。
    #[serde(default)]
    pub all: bool,
}

/// `llm queue-pause`、`queue-resume` 的参数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmQueueControlParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
}

/// `llm dictionary-revoke` 的参数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmDictionaryRevokeParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 清除未知来源登记，继续收集。
    #[serde(default)]
    pub unknown_only: bool,
    /// 确认撤销且旧词条不可恢复。
    #[serde(default)]
    pub yes: bool,
    /// 确认时预计停用对象的不透明计划戳。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub if_plan: Option<String>,
}

/// `llm queue-cancel` 的参数：`job` 与 `all` 恰好给一个。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmQueueCancelParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 要取消的任务 ID（完整 ID 或至少 8 个字符的前缀）。
    #[serde(default)]
    pub job: Option<String>,
    /// 取消全部未结束的任务。
    #[serde(default)]
    pub all: bool,
}

/// `llm queue`、`queue-pause`、`queue-cancel` 的输出。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LlmQueueReport {
    /// 队列是否处于暂停状态。
    pub paused: bool,
    /// 任务（未结束的在前，按优先级、入队时间）。
    pub jobs: Vec<LlmJobView>,
    /// 这次操作涉及的任务数（`queue-cancel` 取消的、`queue-pause` 停下的；`llm queue` 为 0）。
    pub changed: u32,
    /// 未结束任务的预计耗时（秒）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta_seconds: Option<u64>,
    /// 模型服务用不了，处理提前停下（只在 `queue-resume` 时有）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<LlmStopped>,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::cli::ENVELOPE_VERSION;
    use crate::contract;
    vec![
        contract::<LlmConfigAddParams>("cli.llm-config-add-params", ENVELOPE_VERSION),
        contract::<LlmConfigAddResult>("cli.llm-config-add-result", ENVELOPE_VERSION),
        contract::<LlmConfigTargetParams>("cli.llm-config-target-params", ENVELOPE_VERSION),
        contract::<LlmConfigRemoveParams>("cli.llm-config-remove-params", ENVELOPE_VERSION),
        contract::<LlmConfigListParams>("cli.llm-config-list-params", ENVELOPE_VERSION),
        contract::<LlmConfigList>("cli.llm-config-list", ENVELOPE_VERSION),
        contract::<LlmConfigDetail>("cli.llm-config-detail", ENVELOPE_VERSION),
        contract::<LlmConfigChangeResult>("cli.llm-config-change-result", ENVELOPE_VERSION),
        contract::<LlmTestParams>("cli.llm-test-params", ENVELOPE_VERSION),
        contract::<LlmTestReport>("cli.llm-test-report", ENVELOPE_VERSION),
        contract::<LlmHwParams>("cli.llm-hw-params", ENVELOPE_VERSION),
        contract::<LlmHardware>("cli.llm-hardware", ENVELOPE_VERSION),
        contract::<LlmRunParams>("cli.llm-run-params", ENVELOPE_VERSION),
        contract::<LlmRunReport>("cli.llm-run-report", ENVELOPE_VERSION),
        contract::<LlmQueueParams>("cli.llm-queue-params", ENVELOPE_VERSION),
        contract::<LlmQueueControlParams>("cli.llm-queue-control-params", ENVELOPE_VERSION),
        contract::<LlmDictionaryRevokeParams>("cli.llm-dictionary-revoke-params", ENVELOPE_VERSION),
        contract::<LlmQueueCancelParams>("cli.llm-queue-cancel-params", ENVELOPE_VERSION),
        contract::<LlmQueueReport>("cli.llm-queue-report", ENVELOPE_VERSION),
        contract::<LlmCandidatesParams>("cli.llm-candidates-params", ENVELOPE_VERSION),
        contract::<LlmCandidateList>("cli.llm-candidate-list", ENVELOPE_VERSION),
        contract::<LlmColumnRevokeParams>("cli.llm-column-revoke-params", ENVELOPE_VERSION),
        contract::<LlmColumnRevokeResult>("cli.llm-column-revoke-result", ENVELOPE_VERSION),
        contract::<LlmTemplatePreviewParams>("cli.llm-template-preview-params", ENVELOPE_VERSION),
        contract::<LlmTemplatePreviewResult>("cli.llm-template-preview-result", ENVELOPE_VERSION),
        contract::<LlmTemplateSaveParams>("cli.llm-template-save-params", ENVELOPE_VERSION),
        contract::<LlmTemplateSaveResult>("cli.llm-template-save-result", ENVELOPE_VERSION),
        contract::<LlmModelDictionaryChange>("cli.llm-model-dictionary-change", ENVELOPE_VERSION),
        contract::<LlmModelDictionaryList>("cli.llm-model-dictionary-list", ENVELOPE_VERSION),
        contract::<LlmDictionaryUndoUpgradeParams>(
            "cli.llm-dictionary-undo-upgrade-params",
            ENVELOPE_VERSION,
        ),
        contract::<LlmDictionaryUndoUpgradeResult>(
            "cli.llm-dictionary-undo-upgrade-result",
            ENVELOPE_VERSION,
        ),
    ]
}

// ---------------------------------------------------------------------------------------------
// llm candidates
// ---------------------------------------------------------------------------------------------

/// `llm candidates` 的参数：一个文档的候选（窄接口，ADR-0041 D112）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmCandidatesParams {
    /// 文档 ID 或前缀（规则同 `doc show`）。
    pub document: String,
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 同时列出被落地校验拒绝的候选（带原因）。
    #[serde(default)]
    pub rejected: bool,
}

/// `llm candidates` 的输出：每个任务只取最近一个完成的任务的候选。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LlmCandidateList {
    /// 文档 ID。
    pub document_id: String,
    /// 候选（按任务、产生的先后）。
    pub candidates: Vec<LlmCandidate>,
    /// 被拒绝、没有列出的候选数（加 `--rejected` 列出）。
    pub rejected_hidden: u32,
}

/// 撤销指定表头块带出的模型提及，不改规则命中。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmColumnRevokeParams {
    /// 文档 ID 或前缀。
    pub document: String,
    /// `llm candidates` 中同列 `column` 候选的完整表头块 ID。
    pub header: String,
    /// 命令级项目覆盖。
    #[serde(default)]
    pub project: Option<String>,
}

/// 撤销结果；没有生效提及时返回 0。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmColumnRevokeResult {
    pub retired: u64,
}

/// 模型收集词典的整层启停结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmModelDictionaryChange {
    /// 已撤销（不加载、不收集）。
    pub revoked: bool,
    /// 这次是否改变状态。
    pub changed: bool,
    /// 仅在处理来源未知旧词条时返回停用数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_unknown: Option<u64>,
    /// 仅在处理来源未知旧词条时返回清除的登记数，包括仍有在用来源的词条。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discarded_unknown: Option<u64>,
}

/// 项目模型词表。原文来自资料，不实现 `Debug`。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmModelDictionaryList {
    pub revoked: bool,
    pub items: Vec<LlmModelDictionaryTerm>,
    /// 已升级项目中仍生效且来源未知的旧词条提示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unknown_sources: Option<LlmModelDictionaryUnknownSources>,
    /// 升级时自动停用的词条数和撤回办法，只含计数和固定提示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade: Option<LlmModelDictionaryUpgrade>,
}

/// 词表列表与自检共用的升级提示。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmModelDictionaryUpgrade {
    pub stopped: u64,
    pub restorable: u64,
    pub message: String,
    pub fix: String,
}

pub const MODEL_DICTIONARY_UPGRADE_ADVICE: &str = "MODEL_DICTIONARY_UPGRADE_STOPPED";
pub const UPGRADE_UNDO_MAY_SHRINK: &str = "执行前若别处已改动词条，实际恢复数可能减少。";
pub const MODEL_DICTIONARY_REANALYSIS: &str = concat!(
    "仍在用的词可通过重新分析原资料收回。请在原资料所属项目单独运行收词任务。",
    "表头用 clairmap llm run --document <资料> --task header_map，",
    "正文文件用 clairmap llm run --document <资料> --task block_extract，",
    "随手记用 clairmap llm run --document <资料> --task note_extract。",
    "在桌面打开资料检视器，在“语义分析”的“任务”中选“表头映射”或“块抽取”，再点“语义分析”。",
    "随手记的“笔记抽取”请用命令行。",
    "资料、模型和模板没变时，不指定任务会以 already_done 跳过。重跑时请取消时间预算。",
);

impl LlmModelDictionaryUpgrade {
    const STALE_HINT: &str = "已有的命中要 extract run --stale 后才退役。";

    fn undo_command(project: &str) -> String {
        format!("clairmap llm dictionary-undo-upgrade --project {project}")
    }

    pub fn first_advice(stopped: u64, project: &str) -> crate::cli::CommandAdvice {
        let undo = Self::undo_command(project);
        crate::cli::CommandAdvice::new(
            MODEL_DICTIONARY_UPGRADE_ADVICE,
            format!(
                "升级停用了 {stopped} 条词条。运行 {undo} 并确认可撤回。{}",
                Self::STALE_HINT
            ),
        )
        .with_param("project", project)
        .with_param("stopped", stopped)
    }

    pub fn new(stopped: u64, remaining: u64, restorable: u64, project: &str) -> Self {
        let mut message = format!("升级停用了 {stopped} 条词条。");
        if remaining > 0 {
            use std::fmt::Write;
            let _ = write!(
                message,
                "其中仍停用 {remaining} 条。这些词条{}",
                Self::STALE_HINT
            );
        }
        if restorable > 0 {
            // 桌面在状态区显示重跑办法，旁边的按钮直接发起撤回。
            message.push_str(MODEL_DICTIONARY_REANALYSIS);
        }
        Self {
            stopped,
            restorable,
            message,
            fix: if restorable > 0 {
                let undo = Self::undo_command(project);
                format!(
                    "运行 {undo} 并确认，预计最多恢复 {restorable} 条为来源未知。{UPGRADE_UNDO_MAY_SHRINK}"
                )
            } else {
                MODEL_DICTIONARY_REANALYSIS.into()
            },
        }
    }
}

/// 撤回一个项目的升级停用，需要确认。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmDictionaryUndoUpgradeParams {
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub yes: bool,
    /// 交互确认固定的恢复计划，不含词条原文。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub if_plan: Option<String>,
}

/// 撤回实际恢复的条数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmDictionaryUndoUpgradeResult {
    pub restored: u64,
}

/// 来源未知的计数与处理办法，供词表列表、自检和注销回执共用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmModelDictionaryUnknownSources {
    pub count: u64,
    pub message: String,
    pub fix: String,
}

/// 升级审计及各适配层共用的固定结论。
pub const MODEL_DICTIONARY_EVIDENCE_INCOMPLETE: &str = "证据不全，按来源未知处理";

/// CLI 和桌面确认、词表提示、MCP 工具共用的处理后果。
pub const MODEL_DICTIONARY_CLEAR_UNKNOWN_EFFECT: &str = "将停用所有没有明确在用来源的未知旧词条，其中可能有仍在用的词。已有明确在用来源的词条继续生效。";

impl LlmModelDictionaryUnknownSources {
    /// 项目参数使用核心解析后的项目 ID，切换当前项目后仍指向同一份词表。
    pub fn from_count(count: u64, project_id: &str) -> Option<Self> {
        (count > 0).then(|| Self {
            count,
            message: format!("{count} 条旧词条来源未知，注销资料不会停用它们。"),
            fix: format!(
                "清除未知来源登记，请运行 clairmap llm dictionary-revoke --project {project_id} --unknown-only 并确认。{MODEL_DICTIONARY_CLEAR_UNKNOWN_EFFECT}{MODEL_DICTIONARY_REANALYSIS}"
            ),
        })
    }
}

/// 单个生效或因来源注销而停用的词条。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmModelDictionaryTerm {
    pub kind: crate::ontology::EntityType,
    #[schemars(extend("x-untrusted" = true))]
    pub text: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// 预览一张表的默认模板范围。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmTemplatePreviewParams {
    /// 文档 ID 或前缀。
    pub document: String,
    /// 当前表的一条通过核对的完整列候选 ID（UUIDv7）。
    pub candidate: String,
    /// 命令级项目覆盖。
    #[serde(default)]
    pub project: Option<String>,
}

/// 模板确认范围内的一列，只有物理列号、已核对的类型与排除标记。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmTemplateColumn {
    /// 从 1 起算的物理列号。
    pub column: u32,
    /// 映射类型。
    pub label: String,
    /// 这次由用户手动排除，且原本会保存。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub user_excluded: bool,
}

impl LlmTemplateColumn {
    /// 列类型的中文显示名称。
    pub fn name_zh(&self) -> &'static str {
        match self.label.as_str() {
            "person" => "人员",
            "phone" => "手机号",
            "email" => "邮箱",
            "id_card" => "身份证号",
            "bank_card" => "银行卡号",
            "account" => "账号",
            "credential" => "口令或密钥",
            "ip" => "IP 地址",
            "host" => "主机名",
            "mac" => "MAC 地址",
            "domain" => "域名",
            "url" => "网址",
            "department" => "部门",
            "organization" => "单位",
            "business_system" => "业务系统",
            "address" => "地址",
            "date" => "日期",
            "record_number" => "编号",
            _ => "其他",
        }
    }

    /// 展示已排除的列时附在类型之后的说明。
    pub fn exclusion_suffix_zh(&self) -> &'static str {
        if self.user_excluded {
            "，手动排除"
        } else {
            "，本表已撤销"
        }
    }
}

/// 只读预览，供用户在确认前选择要保存的列。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmTemplatePreviewResult {
    /// 默认拟保存的列数。
    pub columns: u32,
    /// 默认拟保存的列。
    pub included_columns: Vec<LlmTemplateColumn>,
    /// 默认排除的列。
    pub removed_columns: Vec<LlmTemplateColumn>,
    /// 本次预览的列范围，作为确认保存的 `if_columns` 传回。
    pub if_columns: String,
}

/// 确认保存一张表的映射。只能经交互式 CLI 或 GUI 由用户亲自确认。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LlmTemplateSaveParams {
    /// 文档 ID 或前缀。
    pub document: String,
    /// `llm candidates` 中当前表的一条通过核对的完整列候选 ID（UUIDv7）。
    pub candidate: String,
    /// 要加回的列号，每项为从 1 起算的整数文本。
    #[serde(default)]
    pub keep_column: Vec<String>,
    /// 要手动排除的列号，每项为从 1 起算的整数文本。
    #[serde(default)]
    pub drop_column: Vec<String>,
    /// 预览或确认时固定的范围。未提供时由确认流程填入。
    #[serde(default)]
    pub if_columns: Option<String>,
    /// 命令级项目覆盖。
    #[serde(default)]
    pub project: Option<String>,
}

/// 同指纹的映射已存在且相同时不改写。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LlmTemplateSaveResult {
    /// 模板包含的已核对列数。
    pub columns: u32,
    /// 是否新增或替换了存储内容。
    pub changed: bool,
    /// 本次排除的列。
    #[serde(default)]
    pub removed_columns: Vec<LlmTemplateColumn>,
    /// 本次按用户选择加回的列。
    #[serde(default)]
    pub restored_columns: Vec<LlmTemplateColumn>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llm_001_wire_names() {
        assert_eq!(
            serde_json::to_value(LlmKind::SelfHosted).unwrap(),
            serde_json::json!("self-hosted")
        );
        assert_eq!(
            serde_json::to_value(LlmProtocol::Openai).unwrap(),
            serde_json::json!("openai")
        );
        assert_eq!(
            serde_json::to_value(StructuredMode::ToolSchema).unwrap(),
            serde_json::json!("tool_schema")
        );
        for task in LlmTask::ALL {
            assert_eq!(
                serde_json::to_value(task).unwrap(),
                serde_json::json!(task.as_str())
            );
            assert!(task.min_tier() >= 1 && task.min_tier() <= TIER_MAX);
        }
    }

    #[test]
    fn llm_001_add_params_have_no_secret_field() {
        // API Key 不经参数类型（红线 8）：未知字段一律拒绝。
        let error = serde_json::from_value::<LlmConfigAddParams>(serde_json::json!({
            "name": "a", "protocol": "openai", "base_url": "http://127.0.0.1:1/v1",
            "model": "m", "api_key": "sk-test"
        }));
        assert!(error.is_err());
    }
}
