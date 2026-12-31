//! 配置文件 `config.toml`（ARC-013）。
//!
//! 各层配置（缺省 → 全局文件 → 项目 → 环境变量）按键整体覆盖，结构相同，解析时拒绝未知字段，避免拼写错误被静默忽略；
//! 命令选项在解析结果之上生效（`import` 的列表取并集、`skip_hidden` 取“或”）。项目层只允许一部分键，
//! `display.mask_secrets` 在项目层只能收紧（ADR-0033 第 6 节）。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ingest::DuplicatePolicy;

/// 配置格式版本。
pub const CONFIG_VERSION: u32 = 1;

/// 配置。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// 数据目录；缺省为平台默认位置（PLT-007）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_dir: Option<String>,
    /// 密钥目录；缺省为用户主目录下的 `.clairmap`（PLT-007）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_dir: Option<String>,
    /// 沙箱。
    #[serde(default)]
    pub sandbox: SandboxConfig,
    /// 导入。
    #[serde(default)]
    pub import: ImportConfig,
    /// OCR。
    #[serde(default)]
    pub ocr: OcrConfig,
    /// 日志。
    #[serde(default)]
    pub log: LogConfig,
    /// 敏感值显示（SEC-012）。
    #[serde(default)]
    pub display: DisplayConfig,
    /// 解析（切片 5：长树展开的提醒，ADR-0036 D62 第 3 点）。
    #[serde(default)]
    pub parse: ParseConfig,
    /// 抽取（切片 8：匹配线程、每份文档的时限与候选上限、YARA 扫描的大小上限，ADR-0039 D101）。
    #[serde(default)]
    pub extract: ExtractConfig,
    /// 本机性能设置（D178）。
    #[serde(default)]
    pub performance: PerformanceConfig,
    /// 后台流水线（D174）。
    #[serde(default)]
    pub pipeline: PipelineConfig,
    /// 本机 MCP stdio 设置。
    #[serde(default)]
    pub mcp: crate::mcp::McpConfig,
}

/// 后台流水线设置。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PipelineConfig {
    /// 允许已测试的本机或自托管模型自动分析资料。项目层只能关。
    #[serde(default)]
    pub llm_auto: bool,
}

/// 只从本机配置文件读取的性能设置。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PerformanceConfig {
    /// 文件沿用老键：显式为假时开启数据库内存保护，为真或未设置时关闭（D202）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high_throughput: Option<bool>,
}

impl PerformanceConfig {
    /// 用正向值表示显式设置，未设置与显式关闭分别保留。
    pub fn database_memory_protection(&self) -> Option<bool> {
        self.high_throughput.map(|disabled| !disabled)
    }
}

/// 敏感值显示配置（SEC-012、D17）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DisplayConfig {
    /// 遮挡模式默认关闭，只覆盖已接入遮挡的 CLI 命令，清单见 ADR-0046 与 command-api.md 第 15.5 节。
    /// 界面与导出按明文输出；运行日志不受此设置影响，始终不含明文。
    #[serde(default)]
    pub mask_secrets: bool,
}

/// 一个整数配置键的取值范围与缺省值（闭区间）。范围同时写在类型（反序列化时校验）与 Schema（`minimum`、`maximum`）里，
/// `config set` 与读取配置文件都按它校验（规范 sandbox.md 第 6.1 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntRange {
    /// 下限（含）。
    pub min: u32,
    /// 上限（含）。
    pub max: u32,
    /// 缺省值。
    pub default: u32,
}

impl IntRange {
    /// 是否在范围内。
    pub const fn contains(&self, value: u32) -> bool {
        value >= self.min && value <= self.max
    }
}

/// 沙箱配置（SBX-004、SBX-005、SBX-007；规范 sandbox.md 第 6.1 节）。
///
/// `min_level` 只认全局配置文件（不走环境变量层，不进项目层，没有命令参数）；其余四个键只在本机层面生效
/// （缺省 → 全局文件 → 环境变量），不进项目层。缺省值与范围见各字段；代码里用 `SandboxConfig::WORKERS` 等常量。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SandboxConfig {
    /// 最低沙箱等级，缺省 L1：实际等级低于它时拒绝解析（错误码 `SANDBOX_UNAVAILABLE`）。它不会让沙箱变弱：
    /// 实际施加的总是本机拿得到的最高等级。只认全局配置文件；设为 L0 要人在交互终端或确认框里确认。
    #[serde(default = "default_min_level")]
    pub min_level: SandboxLevel,
    /// worker 并发数，0–64，缺省 0 表示自动（逻辑核数的一半、4、可用物理内存除以 `memory_mb` × 1.5 三者取小，至少 1）。
    /// 忙与空闲的 worker 合计不超过它。
    #[serde(default, deserialize_with = "workers_in_range")]
    #[schemars(range(min = 0, max = 64))]
    pub workers: u32,
    /// 单个 worker 的提交内存上限（MiB），256–65536，缺省 2048。
    #[serde(default = "default_memory_mb", deserialize_with = "memory_mb_in_range")]
    #[schemars(range(min = 256, max = 65536))]
    pub memory_mb: u32,
    /// 单个任务墙钟时限的基础值（秒），5–14400，缺省 300；实际时限另按输入大小加长，总上限 4 小时。
    #[serde(
        default = "default_timeout_secs",
        deserialize_with = "timeout_secs_in_range"
    )]
    #[schemars(range(min = 5, max = 14400))]
    pub timeout_secs: u32,
    /// 单个任务的累计输出上限（MiB），1–65536，缺省 256；不含子文件字节。
    #[serde(
        default = "default_max_output_mb",
        deserialize_with = "max_output_mb_in_range"
    )]
    #[schemars(range(min = 1, max = 65536))]
    pub max_output_mb: u32,
}

impl SandboxConfig {
    /// `min_level` 的缺省值。
    pub const DEFAULT_MIN_LEVEL: SandboxLevel = SandboxLevel::L1;
    /// `workers` 的范围；0 为自动。
    pub const WORKERS: IntRange = IntRange {
        min: 0,
        max: 64,
        default: 0,
    };
    /// `memory_mb` 的范围。
    pub const MEMORY_MB: IntRange = IntRange {
        min: 256,
        max: 65536,
        default: 2048,
    };
    /// `timeout_secs` 的范围。
    pub const TIMEOUT_SECS: IntRange = IntRange {
        min: 5,
        max: 14400,
        default: 300,
    };
    /// `max_output_mb` 的范围。
    pub const MAX_OUTPUT_MB: IntRange = IntRange {
        min: 1,
        max: 65536,
        default: 256,
    };
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            min_level: Self::DEFAULT_MIN_LEVEL,
            workers: Self::WORKERS.default,
            memory_mb: Self::MEMORY_MB.default,
            timeout_secs: Self::TIMEOUT_SECS.default,
            max_output_mb: Self::MAX_OUTPUT_MB.default,
        }
    }
}

fn default_min_level() -> SandboxLevel {
    SandboxConfig::DEFAULT_MIN_LEVEL
}

fn default_memory_mb() -> u32 {
    SandboxConfig::MEMORY_MB.default
}

fn default_timeout_secs() -> u32 {
    SandboxConfig::TIMEOUT_SECS.default
}

fn default_max_output_mb() -> u32 {
    SandboxConfig::MAX_OUTPUT_MB.default
}

/// 反序列化一个 `u32` 并按范围校验；越界时报“期望的范围”，只含数值，不含其他内容。
fn in_range<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
    range: IntRange,
    expected: &'static str,
) -> Result<u32, D::Error> {
    let value = u32::deserialize(deserializer)?;
    if range.contains(value) {
        Ok(value)
    } else {
        Err(serde::de::Error::invalid_value(
            serde::de::Unexpected::Unsigned(u64::from(value)),
            &expected,
        ))
    }
}

fn workers_in_range<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    in_range(
        deserializer,
        SandboxConfig::WORKERS,
        "0 到 64 之间的整数（0 为自动）",
    )
}

fn memory_mb_in_range<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    in_range(
        deserializer,
        SandboxConfig::MEMORY_MB,
        "256 到 65536 之间的整数",
    )
}

fn timeout_secs_in_range<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u32, D::Error> {
    in_range(
        deserializer,
        SandboxConfig::TIMEOUT_SECS,
        "5 到 14400 之间的整数",
    )
}

fn max_output_mb_in_range<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u32, D::Error> {
    in_range(
        deserializer,
        SandboxConfig::MAX_OUTPUT_MB,
        "1 到 65536 之间的整数",
    )
}

/// 沙箱等级（SBX-003、SBX-004；ADR-0034 第 3.2 节）：按能力定义，不按机制或系统版本。
///
/// 能力：W 写、N 网络、P 进程、K 回收、D 转储、H 启动卫生、S 无共享可写状态、R 资源是必备能力；
/// F 读分“严格”“宽”“仅锁死”“无”四档。实际施加的总是本机拿得到的最高等级。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum SandboxLevel {
    /// 任一必备能力拿不到，或 F 无。设为最低等级要人确认。
    L0,
    /// 必备能力齐全，F 仅锁死：没有路径级访问控制，锁死后拒绝一切按路径的调用；只限可锁死的 worker 种类
    /// （M1 只在没有 Landlock 的 Linux 上出现）。
    L1,
    /// 必备能力齐全，F 严格或宽；或缺部分加固项（逐项记在缺失项里）。
    L2,
    /// 必备能力齐全，F 严格，平台加固项齐全。
    L3,
}

/// 一个批次最多枚举的文件数的缺省值（`import.max_files`）。
pub const DEFAULT_IMPORT_MAX_FILES: u64 = 5_000_000;

/// 导入配置（ING-002、ING-005、ING-011）。命令行上的同名选项优先于这里的值；
/// 列表类的值（`exclude`）与命令行的并集生效，开关类的 `skip_hidden` 与命令行取“或”。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportConfig {
    /// 单文件大小上限（MiB）；缺省不设上限（磁盘镜像、抓包文件等都是合法资料，空间不足由导入前的预检处理）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_file_size_mb: Option<u64>,
    /// 排除的文件模式（glob），与 `import --exclude` 合并。不含 `/` 的模式匹配任意深度的文件名，
    /// 含 `/` 的匹配相对导入根的路径，`**` 跨目录。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    /// 内容已在库里时的缺省处理：`append` 追加一条出处，`remind` 只提醒；`import --on-duplicate` 与 `note add --on-duplicate` 优先。
    #[serde(default)]
    pub on_duplicate: DuplicatePolicy,
    /// 导入时并行读取与加密的线程数，会被限制在 1 到 32；未设置时自动选择（不超过 4 个，不超过 CPU 核数）。
    /// 机械硬盘与网络盘上线程过多反而更慢。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub io_threads: Option<u32>,
    /// 跳过隐藏文件与隐藏目录（Windows 的 HIDDEN 属性、Unix 的点文件）；缺省导入它们，因为口令与配置常放在 `.env` 一类的隐藏文件里。
    /// 与 `import --skip-hidden` 取“或”：这里为 `true` 时，单次运行关不掉。
    #[serde(default)]
    pub skip_hidden: bool,
    /// 只导入这些扩展名（不含点，不区分大小写，如 `["docx", "xlsx"]`）；空表示不限。只是按名称筛选的便利，
    /// 改个扩展名就能绕过，不是安全控制。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow_extensions: Vec<String>,
    /// 不导入这些扩展名（规则同 `allow_extensions`）；同时设置时先看这个名单。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deny_extensions: Vec<String>,
    /// 一个批次最多枚举的文件数，超出后停止枚举并在报告里标出；缺省 5000000。
    #[serde(default = "default_import_max_files")]
    pub max_files: u64,
}

impl Default for ImportConfig {
    fn default() -> Self {
        Self {
            max_file_size_mb: None,
            exclude: Vec::new(),
            on_duplicate: DuplicatePolicy::Append,
            io_threads: None,
            skip_hidden: false,
            allow_extensions: Vec::new(),
            deny_extensions: Vec::new(),
            max_files: DEFAULT_IMPORT_MAX_FILES,
        }
    }
}

fn default_import_max_files() -> u64 {
    DEFAULT_IMPORT_MAX_FILES
}

/// 解析配置（ADR-0036 D62 第 3 点，切片 5 新增）：展开容器后按本机速度估算这棵树还要处理多久，超过阈值时提醒。
/// 两个键都可以在本机层面（缺省 → 全局文件 → 环境变量）与项目层设置；都没有命令参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParseConfig {
    /// 长树的提醒阈值（分钟），0–525600，缺省 30。0 表示从不提醒，照常处理。
    #[serde(
        default = "default_confirm_minutes",
        deserialize_with = "confirm_minutes_in_range"
    )]
    #[schemars(range(min = 0, max = 525_600))]
    pub confirm_minutes: u32,
    /// 非交互（没有终端，或带 `--json` / `--quiet`）时遇到超过阈值的树怎么办：`continue` 照常处理，结果里给出预计耗时（缺省）；
    /// `hold` 直接暂缓这棵树还排着的任务，结果里列出，`parse run --resume-held` 接着处理。交互终端里总是询问。
    #[serde(default)]
    pub on_long_tree: LongTreePolicy,
}

impl ParseConfig {
    /// `confirm_minutes` 的范围；0 为从不提醒。
    pub const CONFIRM_MINUTES: IntRange = IntRange {
        min: 0,
        max: 525_600,
        default: 30,
    };
}

impl Default for ParseConfig {
    fn default() -> Self {
        Self {
            confirm_minutes: Self::CONFIRM_MINUTES.default,
            on_long_tree: LongTreePolicy::default(),
        }
    }
}

fn default_confirm_minutes() -> u32 {
    ParseConfig::CONFIRM_MINUTES.default
}

fn confirm_minutes_in_range<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u32, D::Error> {
    in_range(
        deserializer,
        ParseConfig::CONFIRM_MINUTES,
        "0 到 525600 之间的整数（0 为从不提醒）",
    )
}

/// 抽取配置（ADR-0039 D101，切片 8 新增）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExtractConfig {
    /// 匹配线程数，0–16，缺省 0 表示自动（可用核数与 4 的较小者）。每个线程一条只读连接，一个写线程按文档批量提交。
    #[serde(default, deserialize_with = "extract_threads_in_range")]
    #[schemars(range(min = 0, max = 16))]
    pub threads: u32,
    /// 每份文档的时限（秒），30–3600，缺省 300；块与块之间检查，超时整份不提交、记 `timeout`。
    #[serde(
        default = "default_extract_doc_timeout_secs",
        deserialize_with = "extract_doc_timeout_secs_in_range"
    )]
    #[schemars(range(min = 30, max = 3600))]
    pub doc_timeout_secs: u32,
    /// 每份文档的候选提及数上限，1000–5000000，缺省 200000；到了就停、标截断、照常提交（按数量截断是确定性的）。
    #[serde(
        default = "default_extract_max_mentions_per_doc",
        deserialize_with = "extract_max_mentions_per_doc_in_range"
    )]
    #[schemars(range(min = 1000, max = 5_000_000))]
    pub max_mentions_per_doc: u32,
    /// 做 YARA 分类的文档大小上限（MiB），1–4096，缺省 256；超过的文档不扫描，记 `skipped_size`。
    #[serde(
        default = "default_extract_yara_max_mb",
        deserialize_with = "extract_yara_max_mb_in_range"
    )]
    #[schemars(range(min = 1, max = 4096))]
    pub yara_max_mb: u32,
}

impl ExtractConfig {
    /// `threads` 的范围；0 为自动。
    pub const THREADS: IntRange = IntRange {
        min: 0,
        max: 16,
        default: 0,
    };
    /// `doc_timeout_secs` 的范围。
    pub const DOC_TIMEOUT_SECS: IntRange = IntRange {
        min: 30,
        max: 3600,
        default: 300,
    };
    /// `max_mentions_per_doc` 的范围。
    pub const MAX_MENTIONS_PER_DOC: IntRange = IntRange {
        min: 1000,
        max: 5_000_000,
        default: 200_000,
    };
    /// `yara_max_mb` 的范围。
    pub const YARA_MAX_MB: IntRange = IntRange {
        min: 1,
        max: 4096,
        default: 256,
    };
    /// `threads` 自动取值的上限。
    pub const AUTO_THREADS_CAP: u32 = 4;
}

impl Default for ExtractConfig {
    fn default() -> Self {
        Self {
            threads: Self::THREADS.default,
            doc_timeout_secs: Self::DOC_TIMEOUT_SECS.default,
            max_mentions_per_doc: Self::MAX_MENTIONS_PER_DOC.default,
            yara_max_mb: Self::YARA_MAX_MB.default,
        }
    }
}

fn default_extract_doc_timeout_secs() -> u32 {
    ExtractConfig::DOC_TIMEOUT_SECS.default
}

fn default_extract_max_mentions_per_doc() -> u32 {
    ExtractConfig::MAX_MENTIONS_PER_DOC.default
}

fn default_extract_yara_max_mb() -> u32 {
    ExtractConfig::YARA_MAX_MB.default
}

fn extract_threads_in_range<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u32, D::Error> {
    in_range(
        deserializer,
        ExtractConfig::THREADS,
        "0 到 16 之间的整数（0 为自动）",
    )
}

fn extract_doc_timeout_secs_in_range<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u32, D::Error> {
    in_range(
        deserializer,
        ExtractConfig::DOC_TIMEOUT_SECS,
        "30 到 3600 之间的整数",
    )
}

fn extract_max_mentions_per_doc_in_range<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u32, D::Error> {
    in_range(
        deserializer,
        ExtractConfig::MAX_MENTIONS_PER_DOC,
        "1000 到 5000000 之间的整数",
    )
}

fn extract_yara_max_mb_in_range<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u32, D::Error> {
    in_range(
        deserializer,
        ExtractConfig::YARA_MAX_MB,
        "1 到 4096 之间的整数",
    )
}

/// 超过提醒阈值的长树在非交互时的处理（`parse.on_long_tree`，ADR-0036 D62 第 3 点）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LongTreePolicy {
    /// 照常处理（缺省，“能提醒就不拒绝”），结果里给出预计耗时与提示。
    #[default]
    Continue,
    /// 暂缓这棵树还排着的任务（进 `held`），结果里列出，下一步 `clairmap parse run --resume-held`。
    Hold,
}

/// OCR 配置（PRS-009）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OcrConfig {
    /// 是否启用 OCR，默认启用。关闭时图片照常解析（尺寸、元数据、二维码），只是不识别文字；之后可用
    /// `clairmap parse run --ocr-pending` 补做（ADR-0037 D77 第 2 点）。
    #[serde(default = "crate::common::default_true")]
    pub enabled: bool,
    /// 每个图片 worker 的 OCR 推理线程数，0–16，缺省 0 表示自动（逻辑核数 ÷ worker 并发数，至少 1、至多 4；
    /// ADR-0037 D74 第 2 点、D79 第 2 点）。
    #[serde(default, deserialize_with = "ocr_threads_in_range")]
    #[schemars(range(min = 0, max = 16))]
    pub threads: u32,
}

impl OcrConfig {
    /// `threads` 的范围；0 为自动。
    pub const THREADS: IntRange = IntRange {
        min: 0,
        max: 16,
        default: 0,
    };
    /// `threads` 自动取值的上限。
    pub const AUTO_THREADS_CAP: u32 = 4;

    /// 生效的推理线程数：`threads` 不为 0 时取它；为 0 时按 `max(1, 逻辑核数 ÷ worker 并发数)`，至多
    /// [`Self::AUTO_THREADS_CAP`]（ADR-0037 D74 第 2 点）。`workers` 为 0 时按 1 算。
    pub fn effective_threads(&self, logical_cores: u32, workers: u32) -> u32 {
        if self.threads != 0 {
            return self.threads.min(Self::THREADS.max);
        }
        (logical_cores / workers.max(1)).clamp(1, Self::AUTO_THREADS_CAP)
    }
}

impl Default for OcrConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            threads: Self::THREADS.default,
        }
    }
}

fn ocr_threads_in_range<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u32, D::Error> {
    in_range(
        deserializer,
        OcrConfig::THREADS,
        "0 到 16 之间的整数（0 为自动）",
    )
}

/// 日志配置（LOG-004）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogConfig {
    /// 运行日志级别。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<LogLevel>,
    /// 运行日志中的文件名以哈希显示。
    #[serde(default)]
    pub hash_file_names: bool,
}

/// 运行日志级别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    /// 错误。
    Error,
    /// 警告。
    Warn,
    /// 信息。
    Info,
    /// 调试。
    Debug,
    /// 跟踪。
    Trace,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::contract;
    vec![contract::<Config>("config", CONFIG_VERSION)]
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: ARC-013
    #[test]
    fn config_missing_sections_use_defaults() {
        let config: Config = serde_json::from_str("{}").expect("空配置可以解析");
        assert!(config.ocr.enabled);
        assert!(!config.display.mask_secrets, "D17：默认不遮挡");
        assert_eq!(config, Config::default());
        assert!(serde_json::from_str::<Config>(r#"{ "ocr": { "enable": false } }"#).is_err());
    }

    // REQ: ING-009（长树的提醒阈值与缺省行为，ADR-0036 D62 第 3 点）
    #[test]
    fn ing_009_parse_config_defaults_ranges_and_the_old_files() {
        let config: Config = serde_json::from_str("{}").expect("空配置");
        assert_eq!(config.parse, ParseConfig::default());
        assert_eq!(config.parse.confirm_minutes, 30, "缺省 30 分钟");
        assert_eq!(
            config.parse.on_long_tree,
            LongTreePolicy::Continue,
            "缺省继续"
        );
        assert_eq!(
            config.parse.confirm_minutes,
            ParseConfig::CONFIRM_MINUTES.default
        );
        // 切片 5 之前的配置文件没有 parse 一节：照常读，新键取缺省值。
        let old: Config =
            serde_json::from_str(r#"{ "display": { "mask_secrets": true } }"#).expect("旧配置可读");
        assert_eq!(old.parse, ParseConfig::default());
        let config: Config = serde_json::from_str(
            r#"{ "parse": { "confirm_minutes": 0, "on_long_tree": "hold" } }"#,
        )
        .expect("全部键");
        assert_eq!(config.parse.confirm_minutes, 0, "0 表示从不提醒");
        assert_eq!(config.parse.on_long_tree, LongTreePolicy::Hold);
        assert_eq!(
            serde_json::to_value(LongTreePolicy::Continue).expect("序列化"),
            serde_json::json!("continue")
        );
        assert_eq!(
            serde_json::to_value(LongTreePolicy::Hold).expect("序列化"),
            serde_json::json!("hold")
        );
        // 范围的两端可用，越界、拼错的键、不认识的取值都拒绝；错误信息只说范围。
        let parse = |value: i64| {
            serde_json::from_str::<Config>(&format!(
                r#"{{ "parse": {{ "confirm_minutes": {value} }} }}"#
            ))
        };
        assert_eq!(parse(0).expect("0").parse.confirm_minutes, 0);
        assert_eq!(parse(525_600).expect("上限").parse.confirm_minutes, 525_600);
        assert!(parse(-1).is_err());
        assert!(parse(525_601).is_err());
        assert!(parse(above_u32()).is_err(), "超出 u32");
        assert!(
            parse(525_601)
                .expect_err("越界")
                .to_string()
                .contains("525600")
        );
        for bad in [
            r#"{ "parse": { "on_long_tree": "ask" } }"#,
            r#"{ "parse": { "confirm": 30 } }"#,
            r#"{ "parse": { "confirm_minutes": "30" } }"#,
        ] {
            assert!(serde_json::from_str::<Config>(bad).is_err(), "{bad}");
        }
        // Schema 里写着同样的范围与缺省值（核心的配置键目录从 Schema 取键）。
        let schema = crate::find_contract("config").expect("已登记").schema();
        let properties = &schema["$defs"]["ParseConfig"]["properties"];
        assert_eq!(properties["confirm_minutes"]["minimum"], 0);
        assert_eq!(properties["confirm_minutes"]["maximum"], 525_600);
        assert_eq!(properties["confirm_minutes"]["default"], 30);
        assert_eq!(properties["on_long_tree"]["default"], "continue");
    }

    fn above_u32() -> i64 {
        i64::from(u32::MAX) + 1
    }

    // REQ: SBX-004
    #[test]
    fn sbx_004_sandbox_defaults_and_old_files_without_the_new_keys() {
        let config: Config = serde_json::from_str("{}").expect("空配置");
        assert_eq!(config.sandbox, SandboxConfig::default());
        assert_eq!(
            config.sandbox.min_level,
            SandboxLevel::L1,
            "缺省最低等级 L1"
        );
        assert_eq!(config.sandbox.workers, 0, "0 为自动");
        assert_eq!(config.sandbox.memory_mb, 2048);
        assert_eq!(config.sandbox.timeout_secs, 300);
        assert_eq!(config.sandbox.max_output_mb, 256);

        // 切片 3 之前的配置文件只有 min_level 与 workers：照常读，新键取缺省值。
        let old: Config =
            serde_json::from_str(r#"{ "sandbox": { "min_level": "L2", "workers": 4 } }"#)
                .expect("旧配置可读");
        assert_eq!(old.sandbox.min_level, SandboxLevel::L2);
        assert_eq!(old.sandbox.workers, 4);
        assert_eq!(old.sandbox.memory_mb, SandboxConfig::MEMORY_MB.default);
        assert_eq!(
            old.sandbox.timeout_secs,
            SandboxConfig::TIMEOUT_SECS.default
        );
        assert_eq!(
            old.sandbox.max_output_mb,
            SandboxConfig::MAX_OUTPUT_MB.default
        );
        let only_level: Config = serde_json::from_str(r#"{ "sandbox": { "min_level": "L0" } }"#)
            .expect("只有 min_level");
        assert_eq!(only_level.sandbox.min_level, SandboxLevel::L0);
        assert_eq!(only_level.sandbox.workers, 0);

        // 拼错的键、不认识的等级照旧拒绝。
        for bad in [
            r#"{ "sandbox": { "memory": 2048 } }"#,
            r#"{ "sandbox": { "min_level": "L4" } }"#,
            r#"{ "sandbox": { "min_level": "l2" } }"#,
        ] {
            assert!(serde_json::from_str::<Config>(bad).is_err(), "{bad}");
        }
        // 等级按能力从低到高排列。
        assert!(SandboxLevel::L0 < SandboxLevel::L1 && SandboxLevel::L2 < SandboxLevel::L3);
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_ocr_threads_accepts_zero_to_sixteen() {
        let parse = |value: i64| {
            serde_json::from_str::<Config>(&format!(r#"{{ "ocr": {{ "threads": {value} }} }}"#))
        };
        assert_eq!(Config::default().ocr.threads, 0, "缺省自动");
        assert_eq!(parse(0).expect("0").ocr.threads, 0);
        assert_eq!(parse(16).expect("16").ocr.threads, 16);
        assert!(parse(17).is_err());
        assert!(parse(-1).is_err());
        let schema = crate::find_contract("config").expect("已登记").schema();
        let threads = &schema["$defs"]["OcrConfig"]["properties"]["threads"];
        assert_eq!(threads["minimum"], 0);
        assert_eq!(threads["maximum"], 16);
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_sandbox_limits_enforce_their_ranges_at_both_bounds() {
        let cases = [
            ("workers", SandboxConfig::WORKERS),
            ("memory_mb", SandboxConfig::MEMORY_MB),
            ("timeout_secs", SandboxConfig::TIMEOUT_SECS),
            ("max_output_mb", SandboxConfig::MAX_OUTPUT_MB),
        ];
        let schema = crate::find_contract("config").expect("已登记").schema();
        let properties = &schema["$defs"]["SandboxConfig"]["properties"];
        for (key, range) in cases {
            let parse = |value: i64| {
                serde_json::from_str::<Config>(&format!(
                    r#"{{ "sandbox": {{ "{key}": {value} }} }}"#
                ))
            };
            let read = |config: Config| match key {
                "workers" => config.sandbox.workers,
                "memory_mb" => config.sandbox.memory_mb,
                "timeout_secs" => config.sandbox.timeout_secs,
                _ => config.sandbox.max_output_mb,
            };
            assert_eq!(read(Config::default()), range.default, "{key} 的缺省值");
            assert!(range.contains(range.default));
            for inside in [range.min, range.max] {
                let value = i64::from(inside);
                assert_eq!(read(parse(value).expect(key)), inside, "{key}={inside}");
            }
            let below = i64::from(range.min) - 1;
            assert!(parse(below).is_err(), "{key}={below}");
            let above = i64::from(range.max) + 1;
            assert!(parse(above).is_err(), "{key}={above}");
            assert!(parse(i64::from(u32::MAX) + 1).is_err(), "{key} 超出 u32");
            // 错误信息只说范围，不回显别的内容。
            let message = parse(above).expect_err(key).to_string();
            assert!(message.contains(&range.max.to_string()), "{message}");

            // Schema 里写着同样的范围与缺省值（clairmap-core 的配置键目录从 Schema 取键）。
            assert_eq!(properties[key]["minimum"], range.min, "{key}");
            assert_eq!(properties[key]["maximum"], range.max, "{key}");
            assert_eq!(properties[key]["default"], range.default, "{key}");
        }
        assert_eq!(properties["min_level"]["default"], "L1");
    }

    // REQ: EXT-001（抽取的线程、时限与上限，ADR-0039 D101）
    #[test]
    fn ext_001_extract_config_defaults_ranges_and_old_files() {
        let config: Config = serde_json::from_str("{}").expect("空配置");
        assert_eq!(config.extract, ExtractConfig::default());
        assert_eq!(config.extract.threads, 0, "缺省自动");
        assert_eq!(config.extract.doc_timeout_secs, 300);
        assert_eq!(config.extract.max_mentions_per_doc, 200_000);
        assert_eq!(config.extract.yara_max_mb, 256);
        // 切片 8 之前的配置文件没有 extract 一节：照常读，新键取缺省值。
        let old: Config =
            serde_json::from_str(r#"{ "ocr": { "threads": 2 } }"#).expect("旧配置可读");
        assert_eq!(old.extract, ExtractConfig::default());

        let schema = crate::find_contract("config").expect("已登记").schema();
        let properties = &schema["$defs"]["ExtractConfig"]["properties"];
        let cases = [
            ("threads", ExtractConfig::THREADS),
            ("doc_timeout_secs", ExtractConfig::DOC_TIMEOUT_SECS),
            ("max_mentions_per_doc", ExtractConfig::MAX_MENTIONS_PER_DOC),
            ("yara_max_mb", ExtractConfig::YARA_MAX_MB),
        ];
        for (key, range) in cases {
            let parse = |value: i64| {
                serde_json::from_str::<Config>(&format!(
                    r#"{{ "extract": {{ "{key}": {value} }} }}"#
                ))
            };
            let read = |config: Config| match key {
                "threads" => config.extract.threads,
                "doc_timeout_secs" => config.extract.doc_timeout_secs,
                "max_mentions_per_doc" => config.extract.max_mentions_per_doc,
                _ => config.extract.yara_max_mb,
            };
            assert_eq!(read(Config::default()), range.default, "{key} 的缺省值");
            assert!(range.contains(range.default));
            for inside in [range.min, range.max] {
                let value = i64::from(inside);
                assert_eq!(read(parse(value).expect(key)), inside, "{key}={inside}");
            }
            let below = i64::from(range.min) - 1;
            assert!(parse(below).is_err(), "{key}={below}");
            let above = i64::from(range.max) + 1;
            assert!(parse(above).is_err(), "{key}={above}");
            assert!(parse(i64::from(u32::MAX) + 1).is_err(), "{key} 超出 u32");
            // 错误信息只说范围。
            let message = parse(above).expect_err(key).to_string();
            assert!(message.contains(&range.max.to_string()), "{message}");
            // Schema 里写着同样的范围与缺省值（核心的配置键目录从 Schema 取键）。
            assert_eq!(properties[key]["minimum"], range.min, "{key}");
            assert_eq!(properties[key]["maximum"], range.max, "{key}");
            assert_eq!(properties[key]["default"], range.default, "{key}");
        }
        for bad in [
            r#"{ "extract": { "thread": 2 } }"#,
            r#"{ "extract": { "threads": "two" } }"#,
            r#"{ "extract": { "yara_max_mb": 0 } }"#,
        ] {
            assert!(serde_json::from_str::<Config>(bad).is_err(), "{bad}");
        }
    }

    // REQ: ING-011
    #[test]
    fn ing_011_import_config_defaults_and_unknown_keys() {
        let config: Config =
            serde_json::from_str(r#"{ "import": {} }"#).expect("空的 import 可以解析");
        assert_eq!(config.import, ImportConfig::default());
        assert_eq!(config.import.max_files, 5_000_000, "缺省的批次文件数上限");
        assert_eq!(config.import.on_duplicate, DuplicatePolicy::Append);
        assert!(!config.import.skip_hidden, "缺省导入隐藏文件（D30）");
        assert!(config.import.io_threads.is_none(), "未设置 = 自动");
        assert!(
            config.import.max_file_size_mb.is_none(),
            "缺省不设大小上限（D34）"
        );
        assert!(
            config.import.allow_extensions.is_empty() && config.import.deny_extensions.is_empty()
        );

        // 缺省值也会被序列化出来（max_files、on_duplicate、skip_hidden 恒有值），为空的可选项不出现。
        let value = serde_json::to_value(&config).expect("序列化");
        assert_eq!(value["import"]["max_files"], 5_000_000);
        assert_eq!(value["import"]["on_duplicate"], "append");
        assert_eq!(value["import"]["skip_hidden"], false);
        for absent in [
            "io_threads",
            "max_file_size_mb",
            "exclude",
            "allow_extensions",
            "deny_extensions",
        ] {
            assert!(value["import"].get(absent).is_none(), "{absent}");
        }

        let config: Config = serde_json::from_str(
            r#"{ "import": { "on_duplicate": "remind", "io_threads": 8, "skip_hidden": true,
                 "allow_extensions": ["docx"], "deny_extensions": ["tmp"], "max_files": 10 } }"#,
        )
        .expect("全部键");
        assert_eq!(config.import.on_duplicate, DuplicatePolicy::Remind);
        assert_eq!(config.import.io_threads, Some(8));
        assert!(config.import.skip_hidden);
        assert_eq!(config.import.max_files, 10);
        assert_eq!(config.import.allow_extensions, ["docx"]);

        // 不是 `append` 或 `remind`、不是非负整数、拼错的键：全部拒绝。
        for bad in [
            r#"{ "import": { "on_duplicate": "skip" } }"#,
            r#"{ "import": { "max_files": -1 } }"#,
            r#"{ "import": { "io_threads": "four" } }"#,
            r#"{ "import": { "workers": 2 } }"#,
        ] {
            assert!(serde_json::from_str::<Config>(bad).is_err(), "{bad}");
        }
    }
}
