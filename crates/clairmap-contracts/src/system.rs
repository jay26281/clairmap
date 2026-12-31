//! 系统类命令的参数与输出：`version`、`help`、`doctor`、`key path`、`key export`、`key import`
//! （ARC-007、PLT-009、PLT-011、PLT-007、SEC-014）。
//!
//! 命令注册表（`clairmap-core` 的 `commands` 模块）引用这里的类型作为每个命令的参数类型与输出类型，
//! CLI、MCP、GUI 与本地 API 共用同一份定义。这里的输出不含任何密钥内容：路径、权限、发现项而已。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::keystore::CipherSuite;

/// `version` 命令的参数：无。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VersionParams {}

/// `help` 命令的参数。`help` 只存在于 CLI（帮助是 CLI 的呈现层），参数类型仍登记，保证每个命令都有 Schema。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HelpParams {
    /// 要查看帮助的命令，如 `["key", "path"]`；为空时显示概览。
    #[serde(default)]
    pub topic: Vec<String>,
    /// 显示完整帮助（全部命令与通用选项）。
    #[serde(default)]
    pub all: bool,
}

/// `help` 命令的输出：渲染好的帮助文本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HelpText {
    /// 帮助文本（中文，示例在最后）。
    pub text: String,
}

/// `doctor` 命令的参数：无。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DoctorParams {}

/// `key path` 命令的参数：无。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyPathParams {}

/// 目录位置的来源（PLT-007）。优先级：命令参数 > 环境变量 > 默认位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PathSource {
    /// 平台默认位置。
    Default,
    /// 环境变量（`CLAIRMAP_KEY_DIR`、`CLAIRMAP_DATA_DIR`）。
    Environment,
    /// 命令参数（`--key-dir`、`--data-dir`）。
    Argument,
}

/// 一个目录的位置信息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LocationInfo {
    /// 绝对路径。
    pub path: String,
    /// 位置的来源。
    pub source: PathSource,
    /// 目录当前是否存在。
    pub exists: bool,
}

/// 一个文件的位置信息。只给出路径与是否存在，不读取内容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileInfo {
    /// 绝对路径。
    pub path: String,
    /// 文件当前是否存在。
    pub exists: bool,
}

/// `key path` 命令的输出：密钥目录与主密钥文件的位置，不含密钥内容（SEC-002）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeyPathInfo {
    /// 密钥目录。
    pub key_dir: LocationInfo,
    /// 主密钥文件 `master.key`。
    pub master_key: FileInfo,
}

/// `key export` 命令的参数（SEC-014）。导出只写文件，从不写到标准输出或 `--json`。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyExportParams {
    /// 导出到的文件：必须是还不存在的新文件，不得位于数据目录或密钥目录里。
    pub file: String,
}

/// 导出位置的警告（不阻止导出）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeyExportWarning {
    /// 稳定编码：`NO_ACL_SUPPORT`（目标位置不能限制访问：没有访问控制或无法确认）、`CLOUD_SYNC_CONFIRMED` /
    /// `CLOUD_SYNC_SUSPECTED`（位于云同步目录）、`EXPORT_TEMP_LEFT`（临时文件没能删掉）。
    pub code: String,
    /// 面向用户的说明。
    pub message: String,
}

/// 存放位置的警告（不阻止操作）：`init` 报告与 `key import` 结果用它，条目与 `key export` 结果里的警告同形（`code` 与 `message`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LocationWarning {
    /// 稳定编码。目前只有 `NO_ACL_SUPPORT`：密钥目录所在的位置不能把访问限制到当前用户（没有访问控制，或无法确认），
    /// 主密钥照常存放（SEC-002，ADR-0033 的补充）。
    pub code: String,
    /// 面向用户的说明：是哪个目录、风险是什么、怎么消除。不含密钥内容。
    pub message: String,
}

/// `key export` 命令的输出：导出文件的位置与主密钥的公开标识，不含密钥内容（SEC-014）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeyExportResult {
    /// 导出文件（绝对路径）；格式与 `master.key` 相同（`keystore.key-file`）。
    pub file: String,
    /// 主密钥标识（SHA-256(MK) 的前 16 位十六进制，公开）。
    pub key_id: String,
    /// 导出文件的保护方式；v1 只有 `none`（明文主密钥，D3）。
    pub protection: crate::keystore::Protection,
    /// 位置的警告；为空表示没有发现问题。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<KeyExportWarning>,
}

/// `key import` 命令的参数（SEC-014）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyImportParams {
    /// 要导入的主密钥文件（`key export` 导出的文件，或备份的 `master.key`）。
    pub file: String,
}

/// 导入的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyImportStatus {
    /// 已安装为密钥目录里的 `master.key`。
    Installed,
    /// 密钥目录里已是这把主密钥：什么也没有改。
    AlreadyPresent,
}

/// 导入的审计记到了哪一步（ADR-0033 第 5 节第 5 条）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyImportAudit {
    /// 已在全局审计链记下 `key_import`。
    Recorded,
    /// 还没有可用的全局库：已在密钥目录留下待补记标记，此后第一个非只读命令补记。
    Deferred,
}

/// `key import` 命令的输出：不含密钥内容（SEC-014）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeyImportResult {
    /// 结果。
    pub status: KeyImportStatus,
    /// 主密钥标识（公开）。
    pub key_id: String,
    /// 密钥目录里的主密钥文件。
    pub master_key: FileInfo,
    /// 数据目录里已有数据，且安装之前已确认这把主密钥解得开它。
    pub data_verified: bool,
    /// 审计记到了哪一步；什么也没有改（`already_present`）时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit: Option<KeyImportAudit>,
    /// 存放位置的警告：安装了主密钥、而密钥目录所在的位置不能限制访问时有一条 `NO_ACL_SUPPORT`（同一条也作为一次性提示写到 stderr）。
    /// 为空表示没有需要提醒的；`already_present` 时总是为空。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<LocationWarning>,
}

/// `init` 命令的参数：无。初始化全程无交互，位置由全局选项与环境变量决定（PLT-005、PLT-007）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InitParams {}

/// 初始化的步骤，按执行顺序排列（PLT-005）。数据目录先于主密钥建立：生命周期锁文件放在数据目录里，
/// 两个进程同时首次运行时靠它串行化主密钥与客户端记录的创建。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InitStep {
    /// 数据目录（含生命周期锁文件）。
    DataDir,
    /// 密钥目录与主密钥文件 `master.key`。
    MasterKey,
    /// 客户端记录 `client.json`（客户端 ID 与设备密钥对）。
    ClientRecord,
    /// 全局库 `global.db` 及其迁移。
    GlobalDatabase,
    /// 默认项目（PRJ-001）：注册表、项目目录、`project.key`、`project.db`。
    DefaultProject,
    /// Windows 的 WER 排除登记（规范 sandbox.md 第 15.1 节）：为当前用户登记每个 worker 可执行文件名
    /// （`HKCU` 下 `ExcludedApplications`，不写 `HKLM`）。非 Windows 记 `skipped`；失败记 `failed`，其余步骤照常完成。
    WerExclusion,
    /// Windows 的 `runtime` 子目录授权（规范 sandbox.md 第 3.3、15.1 节）：给程序目录下的 `runtime` 子目录授运行时
    /// capability 与 Users 的读权限，只授在这个子目录上，不改上级目录、不撤销已有条目。非 Windows，或没有 `runtime`
    /// 子目录、里面没有 worker 可执行文件时记 `skipped`（不建目录）；授权失败或读回仍不对记 `failed`，其余步骤照常完成。
    RuntimeAcl,
}

/// 一个初始化步骤的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InitStatus {
    /// 本次新建。
    Created,
    /// 已经就绪，原样保留（绝不覆盖已有的密钥与记录）。
    Existing,
    /// 上次初始化中途中断留下了半成品，本次已补齐或回滚后重建。
    Recovered,
    /// 已有的不符合要求，本次已修好：密钥目录的权限收紧为只有当前用户可访问（只收紧、绝不放宽，SEC-002）；
    /// WER 排除登记补齐了缺的文件名；`runtime` 子目录原有两项读权限之一，本次补上了另一项。
    Repaired,
    /// 本平台没有这一步（如非 Windows 上的 `wer_exclusion`、`runtime_acl`），或没有可处理的对象
    /// （`runtime_acl`：没有 `runtime` 子目录或其中没有 worker 可执行文件）。
    Skipped,
    /// 这一步失败，其余步骤照常完成。只有 `wer_exclusion` 与 `runtime_acl` 会这样：前者之后的解析因 D 缺失按规则处理，
    /// 后者之后的解析以 `SANDBOX_UNAVAILABLE` 拒绝；都提示再跑 `clairmap init`（`runtime_acl` 必要时以管理员身份）。
    Failed,
}

/// 一个初始化步骤及其结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InitStepResult {
    /// 步骤。
    pub step: InitStep,
    /// 结果。
    pub status: InitStatus,
}

/// `init` 命令的输出（PLT-005）。不含任何密钥内容：路径、ID 与各步骤的结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InitReport {
    /// 本次是否新建或补齐了任何一项；全部已就绪时为 `false`。
    pub changed: bool,
    /// 密钥目录。
    pub key_dir: LocationInfo,
    /// 主密钥文件。
    pub master_key: FileInfo,
    /// 数据目录。
    pub data_dir: LocationInfo,
    /// 本机的客户端 ID（UUIDv7）。
    pub client_id: String,
    /// 默认项目的项目 ID（UUIDv7）。
    pub default_project_id: String,
    /// 各步骤的结果，按执行顺序。
    pub steps: Vec<InitStepResult>,
    /// 启动恢复处理的项目个数：回滚中断的创建、做完中断的删除（ADR-0027 第 10 条）。
    pub recovered_projects: u32,
    /// 存放位置的警告：这次初始化新建了主密钥、而密钥目录所在的位置不能限制访问时有一条 `NO_ACL_SUPPORT`
    /// （同一条也作为一次性提示写到 stderr）。为空表示没有需要提醒的；主密钥已经存在时不再提醒（`doctor` 持续显示）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<LocationWarning>,
}

/// `client info` 命令的参数：无。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClientInfoParams {}

/// `client info` 命令的输出（PLT-006）：本机的客户端 ID 与公钥，不含任何私钥。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClientInfo {
    /// 客户端 ID（UUIDv7），随机生成，不采集硬件信息。
    pub client_id: String,
    /// 创建时间（RFC 3339，UTC）。
    pub created_at: String,
    /// 算法套件。
    pub suite: CipherSuite,
    /// 设备指纹：签名公钥的 SHA-256（64 位小写十六进制）。
    pub fingerprint: String,
    /// Ed25519 签名公钥（base64）。
    pub signing_public_key: String,
    /// X25519 密钥协商公钥（base64）。
    pub agreement_public_key: String,
}

/// 发现项的级别。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum FindingLevel {
    /// 提示：不是问题，如尚未初始化。
    Info,
    /// 警告：需要人工判断，不影响退出码。
    Warning,
    /// 错误：保护目标未达成，`doctor` 以 `CHECK_FAILED` 退出。
    Error,
}

/// 一条发现。`code` 是稳定的机器可读编码，新增只能追加，改名等同于破坏性变更。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DoctorFinding {
    /// 稳定编码，如 `MODE_TOO_OPEN`、`KEY_DIR_SAME_AS_DATA_DIR`。
    pub code: String,
    /// 级别。
    pub level: FindingLevel,
    /// 面向用户的说明；不含明文内容或凭据。
    pub message: String,
    /// 修复建议（PLT-011：每个异常项附修复建议）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    /// 发现所指的路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// 发现项的计数。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DoctorSummary {
    /// 错误级发现的数量；大于 0 时退出码非零。
    pub errors: u32,
    /// 警告级发现的数量。
    pub warnings: u32,
    /// 提示级发现的数量。
    pub infos: u32,
}

/// `doctor` 命令的输出（PLT-011）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DoctorReport {
    /// 产品名。
    pub product: String,
    /// 产品版本。
    pub version: String,
    /// 运行平台，如 `windows-x86_64`、`linux-x86_64`。
    pub platform: String,
    /// 密钥目录。
    pub key_dir: LocationInfo,
    /// 主密钥文件。
    pub master_key: FileInfo,
    /// 数据目录。
    pub data_dir: LocationInfo,
    /// 全部发现项，按严重程度从高到低排列。
    pub findings: Vec<DoctorFinding>,
    /// 发现项计数。
    pub summary: DoctorSummary,
    /// 沙箱的探测结果（SBX-004；规范 sandbox.md 第 15.2 节）；没有做沙箱检查时不出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<DoctorSandbox>,
    /// 本地 OCR 的检查结果（PRS-009；ADR-0037 实施要点第 3 条）；没有做沙箱检查时也不做，不出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr: Option<DoctorOcr>,
    /// 当前项目的 OCR 缓存统计（PRS-009；ADR-0038 D89，切片 7 新增），同 `OCR_CACHE` 发现项。没有当前项目，或项目库打不开、
    /// 还没有缓存表时不出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_cache: Option<DoctorOcrCache>,
    /// 旧的反向设置与生效状态，供原有调用方读取。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high_throughput: Option<DoctorHighThroughput>,
    /// 数据库内存保护的设置与本进程实际状态（D202）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database_memory_protection: Option<DoctorDatabaseMemoryProtection>,
}

/// 按老名字的方向报告数据库内存保护。实际状态未知时整个对象省略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DoctorHighThroughput {
    /// 正向设置的反值。未设置时为真，配置读不出时为假。
    pub configured: bool,
    /// 本机文件或缺省。
    pub source: MinLevelSource,
    /// 本进程的数据库内存保护实际已关闭。
    pub active: bool,
}

/// 数据库内存保护的设置与本进程的实际读回。对象存在时四个字段都交付。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(transform = memory_protection_required_fields)]
pub struct DoctorDatabaseMemoryProtection {
    /// 当前配置的有效值，真为开启。文件读不出时为 null。
    pub configured: Option<bool>,
    /// 设置来源。文件读不出时为 null。
    pub source: Option<DoctorMemoryProtectionSource>,
    /// 进程实际读回的状态。没有有效读回时为 null。
    pub active: Option<bool>,
    /// 重启是否会通过新的设置改变实际状态。设置或实际状态未知时为 null。
    pub restart_required: Option<bool>,
}

fn memory_protection_required_fields(schema: &mut schemars::Schema) {
    schema.insert(
        "required".into(),
        serde_json::json!(["configured", "source", "active", "restart_required"]),
    );
}

/// 数据库内存保护只从缺省值或全局文件求值。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DoctorMemoryProtectionSource {
    Default,
    Global,
}

/// 自检与继续使用数据库的命令共用的配置告警编码。
pub const DATABASE_MEMORY_PROTECTION_CONFIG_UNREADABLE: &str =
    "DATABASE_MEMORY_PROTECTION_CONFIG_UNREADABLE";

/// 等级的判定依据（`SANDBOX_LEVEL` 发现项的“判定依据”）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LevelBasis {
    /// 只靠静态探测（试启动失败或做不了）。
    Static,
    /// 试启动的外部读回。
    Trial,
}

/// 生效的最低等级来自哪一层。`sandbox.min_level` 只认全局配置文件，所以只有两种。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MinLevelSource {
    /// 缺省值（L1）。
    Default,
    /// 全局配置文件。
    File,
}

/// 一次等级判定的结果（规范 sandbox.md 第 5.2 节的输出）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LevelAssessment {
    /// 等级。
    pub level: crate::config::SandboxLevel,
    /// 全部缺失项，有序（不只列决定等级的那一项）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<crate::worker::Missing>,
}

/// 产品自己的位置（规范 sandbox.md 第 3.8 节规则 2）。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ProductLocation {
    /// 程序目录（`clairmap` 可执行文件所在的目录）。
    Program,
    /// 运行时目录（含 `runtime` 子目录与 worker 可执行文件）。
    Runtime,
    /// 数据目录。
    Data,
    /// 密钥目录。
    Key,
}

/// 卷自检的一项（Windows；规范 sandbox.md 第 3.8 节）。判定只看 `access`，文件系统名与持久访问控制标志只作辅助信息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VolumeCheck {
    /// 根目录：盘符根、挂载路径、卷 GUID 路径或网络共享的根。
    pub root: String,
    /// 文件系统名，如 `NTFS`、`FAT32`；取不到时不出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_system: Option<String>,
    /// 是否支持持久访问控制（`FILE_PERSISTENT_ACLS`）；取不到时不出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persistent_acls: Option<bool>,
    /// 沙箱里以列目录权限打开根目录的结果；`opened` 即沙箱挡不住这个卷。
    pub access: crate::worker::RootAccess,
    /// 位于这个卷上的产品位置；为空表示这是“另插着的卷”。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<ProductLocation>,
}

/// 两处 `AeDebug` 登记的事后调试器（Windows）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DebuggerState {
    /// 没有登记调试器。
    None,
    /// 登记了调试器，但 `Auto` 不为 1（不自动启动；只在 `SANDBOX_LEVEL` 的依据里说明）。
    Registered,
    /// 登记了自动启动的调试器：D 拿不到。
    AutoStart,
}

/// capability SID 的推导路线（Windows；规范 sandbox.md 第 4.2 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CapabilitySidRoute {
    /// 系统函数 `DeriveCapabilitySidsFromName`。
    System,
    /// 手工推导（如 Server 2016 没有导出该函数），与系统函数逐位一致。
    Manual,
}

/// 进程缓解策略的传法（Windows；规范 sandbox.md 第 4.3 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MitigationForm {
    /// 一个 64 位值（1703 之前，含 Server 2016）；`cet` 按系统不支持处理。
    Single,
    /// 两个 64 位值。
    Dual,
}

/// 一个 worker 可执行文件名的 WER 排除登记（Windows；当前用户）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WerExclusionState {
    /// 可执行文件名，如 `clairmap-worker.exe`。
    pub name: String,
    /// 是否已登记。
    pub registered: bool,
}

/// Windows 的静态探测项（规范 sandbox.md 第 4.11、15.2 节）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WindowsSandboxProbe {
    /// LPAC 是否可用。
    pub lpac: bool,
    /// `NtCreateLowBoxToken` 是否取得到。
    pub lowbox_api: bool,
    /// capability SID 的推导路线；两条都走不通时不出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability_sid_route: Option<CapabilitySidRoute>,
    /// 缓解策略的传法。
    pub mitigation_form: MitigationForm,
    /// 每个 worker 文件名的 WER 排除登记。
    pub wer_exclusions: Vec<WerExclusionState>,
    /// 全局的本地转储（`LocalDumps`）是否开启。
    pub local_dumps_global: bool,
    /// 针对 worker 文件名的本地转储是否开启。
    pub local_dumps_worker: bool,
    /// 64 位 `AeDebug` 的事后调试器。
    pub postmortem_debugger_64: DebuggerState,
    /// 32 位（WOW64）`AeDebug` 的事后调试器。
    pub postmortem_debugger_32: DebuggerState,
    /// 是否存在 WER 的组策略键（只报告，不改变等级）。
    pub wer_policy: bool,
    /// 核心令牌里管理员组是否启用（决定是否降权）。
    pub admin_group_enabled: bool,
}

/// core_pattern 的类型（Linux）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CorePatternKind {
    /// 文件式。
    File,
    /// 管道式（如 apport、systemd-coredump）。
    Pipe,
}

/// Linux 的静态探测项（规范 sandbox.md 第 4.11、15.2 节）。读不到的系统设置不出现。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LinuxSandboxProbe {
    /// seccomp 是否可用。
    pub seccomp: bool,
    /// seccomp 的线程同步安装是否可用。
    pub seccomp_tsync: bool,
    /// “终止进程”动作是否可用；没有时用“陷入”，是退路，不是缺失。
    pub kill_process_action: bool,
    /// Landlock ABI；0 表示没有 Landlock。
    pub landlock_abi: u8,
    /// Landlock 是否支持“作用于全部线程”（ABI 8 起）。
    pub landlock_restrict_all_threads: bool,
    /// Landlock 网络规则是否可用（只记录；可被 MPTCP 绕过，不计入 N）。
    pub landlock_net: bool,
    /// Landlock 作用域限制是否可用（只记录）。
    pub landlock_scope: bool,
    /// 数据段限额是否管 mmap；不管时改用地址空间限额（退路）。
    pub data_rlimit_covers_mmap: bool,
    /// `close_range` 是否可用；没有时循环关闭（退路）。
    pub close_range: bool,
    /// pidfd 是否可用（只记录）。
    pub pidfd: bool,
    /// `/proc/<pid>/status` 是否有 `NoNewPrivs` 字段。
    pub status_no_new_privs: bool,
    /// `/proc/<pid>/status` 是否有 `Seccomp_filters` 字段。
    pub status_seccomp_filters: bool,
    /// 核心自身能否设为不可转储（H）。
    pub core_nondumpable: bool,
    /// cgroup 内存限额是否可用（只记录）。
    pub cgroup: bool,
    /// `fs.suid_dumpable`（只报告）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suid_dumpable: Option<u8>,
    /// core_pattern 的类型（只报告）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core_pattern: Option<CorePatternKind>,
    /// `net.ipv4.ping_group_range` 的两个值（只报告）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ping_group_range: Option<[u32; 2]>,
    /// `kernel.io_uring_disabled`（只报告）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub io_uring_disabled: Option<u8>,
    /// `net.ipv4.tcp_fastopen`（只报告）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tcp_fastopen: Option<u32>,
    /// `net.mptcp.enabled`（只报告）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mptcp_enabled: Option<bool>,
}

/// `doctor` 的沙箱探测结果（规范 sandbox.md 第 15.2 节）。只含枚举、布尔、有界整数与产品自己知道的路径，
/// 不含任何资料内容。发现项（`SANDBOX_*`）另在 `findings` 里。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DoctorSandbox {
    /// 预计等级：用静态探测结果判定。
    pub expected: LevelAssessment,
    /// 试启动等级：用 `selfcheck` 种类试启动后的外部读回判定；试启动失败或做不了时不出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trial: Option<LevelAssessment>,
    /// 报告的等级以哪一个为准。
    pub basis: LevelBasis,
    /// 生效的最低等级。
    pub min_level: crate::config::SandboxLevel,
    /// 最低等级来自哪一层。
    pub min_level_source: MinLevelSource,
    /// N 的依据，来自试启动的 `hello.net_check`；没有试启动时不出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_basis: Option<crate::worker::NetBasis>,
    /// 卷自检的逐项结果（Windows）；Linux 不做卷自检，为空。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volumes: Vec<VolumeCheck>,
    /// 要检查的根目录超过 256 项，超出的部分没有检查。
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub volume_list_truncated: bool,
    /// 在沙箱挡不住的卷上的产品位置（Windows）；不为空时文件解析不可用（`location_unprotected`）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unprotected_locations: Vec<ProductLocation>,
    /// Windows 的静态探测项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows: Option<WindowsSandboxProbe>,
    /// Linux 的静态探测项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linux: Option<LinuxSandboxProbe>,
}

/// `doctor` 的本地 OCR 检查结果（PRS-009；ADR-0037）。只含产品自己的文件名、枚举与布尔，不含任何资料内容。
/// 发现项（`OCR_*`）另在 `findings` 里。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DoctorOcr {
    /// OCR 配置标识（解析结果里的 `ocr_profile` 就是它）。
    pub profile: String,
    /// 全局配置文件里的 `ocr.enabled`（环境变量层 `doctor` 拿不到；文件读不出时按缺省值 `true`）。
    pub enabled: bool,
    /// 综合状态。
    pub status: OcrStatus,
    /// 三份模型逐项的检查结果（检测、方向分类、识别）；找不到运行时目录时为空。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<OcrModelCheck>,
    /// `image` 种类在沙箱里的试启动（预加载模型后锁死、通过 `hello`）。
    pub kind_trial: OcrKindTrial,
}

/// `doctor` 的 OCR 缓存统计（PRS-009；ADR-0038 D89，切片 7 新增）：当前项目的 `prs_ocr_cache` 的项数、行数与字节数。
/// 只有项目 ID 与计数，不含文档、图片与识别出的文字。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DoctorOcrCache {
    /// 统计的项目（当前项目：`project use` 的上下文，没有时为默认项目）的 ID。
    pub project_id: String,
    /// 缓存项数（一项是一份文档里的一张图在某个 OCR 配置下的识别结果）。
    pub entries: u64,
    /// 缓存的文字行数。
    pub lines: u64,
    /// 缓存的大小（字节，按缓存行的 JSON 计，不含库的页开销）。
    pub bytes: u64,
}

/// OCR 的综合状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OcrStatus {
    /// 模型齐全、哈希相符，`image` 种类能在沙箱里启动：图片里的文字会被识别。
    Ready,
    /// 配置关掉了 OCR（`ocr.enabled = false`）：图片只记元数据与二维码。
    Disabled,
    /// 模型缺失或不符：图片照常解析，但不识别文字（`ocr = skipped_unavailable`）。
    ModelsUnavailable,
    /// `image` 种类在沙箱里起不来：图片解析失败（`SANDBOX_*` 已报沙箱整体的问题时不另算）。
    KindUnavailable,
    /// 没有做完检查（找不到运行时目录或 worker、本平台不支持沙箱启动）。
    Unknown,
}

/// 一份模型的检查结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OcrModelCheck {
    /// 用途：`det`、`cls`、`rec`。
    pub role: String,
    /// 文件名（在运行时目录的 `ocr` 子目录里）。
    pub file: String,
    /// 检查结果。
    pub state: OcrModelState,
}

/// 一份模型文件的状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OcrModelState {
    /// 在，SHA-256 相符。
    Ok,
    /// 不在（或不是普通文件）。
    Missing,
    /// 在，但 SHA-256 不符或超过大小上限：worker 会拒绝加载它。
    Mismatch,
    /// 读不出。
    Unreadable,
}

/// `image` 种类试启动的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OcrKindTrial {
    /// 预加载、锁死与 `hello` 都通过。
    Ok,
    /// 没有通过。
    Failed,
    /// 没有做：找不到 worker、沙箱的 `selfcheck` 试启动已经失败（问题由 `SANDBOX_*` 报），或本平台不支持沙箱启动。
    Skipped,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::cli::ENVELOPE_VERSION;
    use crate::contract;
    vec![
        contract::<ClientInfo>("cli.client-info", ENVELOPE_VERSION),
        contract::<ClientInfoParams>("cli.client-info-params", ENVELOPE_VERSION),
        contract::<DoctorParams>("cli.doctor-params", ENVELOPE_VERSION),
        contract::<DoctorReport>("cli.doctor-report", ENVELOPE_VERSION),
        contract::<HelpParams>("cli.help-params", ENVELOPE_VERSION),
        contract::<HelpText>("cli.help-text", ENVELOPE_VERSION),
        contract::<InitParams>("cli.init-params", ENVELOPE_VERSION),
        contract::<InitReport>("cli.init-report", ENVELOPE_VERSION),
        contract::<KeyPathInfo>("cli.key-path-info", ENVELOPE_VERSION),
        contract::<KeyPathParams>("cli.key-path-params", ENVELOPE_VERSION),
        contract::<KeyExportParams>("cli.key-export-params", ENVELOPE_VERSION),
        contract::<KeyExportResult>("cli.key-export-result", ENVELOPE_VERSION),
        contract::<KeyImportParams>("cli.key-import-params", ENVELOPE_VERSION),
        contract::<KeyImportResult>("cli.key-import-result", ENVELOPE_VERSION),
        contract::<VersionParams>("cli.version-params", ENVELOPE_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    // REQ: PLT-011
    #[test]
    fn plt_011_report_serializes_with_stable_lowercase_levels() {
        let finding = DoctorFinding {
            code: "MODE_TOO_OPEN".into(),
            level: FindingLevel::Error,
            message: "同组或其他用户有访问权限".into(),
            fix: Some("chmod 700".into()),
            path: None,
        };
        let value = serde_json::to_value(&finding).expect("序列化");
        assert_eq!(value["level"], "error");
        assert_eq!(value["code"], "MODE_TOO_OPEN");
        assert!(value.get("path").is_none(), "空路径不输出");
        assert!(FindingLevel::Error > FindingLevel::Warning);
        assert!(FindingLevel::Warning > FindingLevel::Info);
    }

    #[test]
    fn plt_007_path_source_uses_snake_case() {
        let value = serde_json::to_value(PathSource::Environment).expect("序列化");
        assert_eq!(value, serde_json::json!("environment"));
    }

    #[test]
    fn plt_005_init_report_uses_snake_case_names_and_rejects_unknown_params() {
        let report = InitReport {
            changed: true,
            key_dir: LocationInfo {
                path: "/k".into(),
                source: PathSource::Default,
                exists: true,
            },
            master_key: FileInfo {
                path: "/k/master.key".into(),
                exists: true,
            },
            data_dir: LocationInfo {
                path: "/d".into(),
                source: PathSource::Argument,
                exists: true,
            },
            client_id: "01900000-0000-7000-8000-000000000000".into(),
            default_project_id: "01900000-0000-7000-8000-000000000001".into(),
            steps: vec![
                InitStepResult {
                    step: InitStep::MasterKey,
                    status: InitStatus::Created,
                },
                InitStepResult {
                    step: InitStep::DefaultProject,
                    status: InitStatus::Recovered,
                },
            ],
            recovered_projects: 1,
            warnings: Vec::new(),
        };
        let value = serde_json::to_value(&report).expect("序列化");
        assert!(value.get("warnings").is_none(), "没有警告时不输出");
        assert_eq!(value["steps"][0]["step"], "master_key");
        assert_eq!(value["steps"][0]["status"], "created");
        assert_eq!(value["steps"][1]["step"], "default_project");
        assert_eq!(value["steps"][1]["status"], "recovered");
        assert_eq!(
            serde_json::from_value::<InitReport>(value).expect("反序列化"),
            report
        );
        assert!(
            serde_json::from_value::<InitParams>(serde_json::json!({ "force": true })).is_err()
        );
    }

    /// `init` 报告与 `key import` 结果新增的 `warnings` 是可选字段（不升主版本）：缺省为空、为空时不输出，旧的输出照旧读得懂；
    /// 条目与 `key export` 的警告同形，只有 `code` 与 `message`。
    // REQ: SEC-002
    #[test]
    fn sec_002_location_warnings_are_optional_and_shaped_like_the_export_warnings() {
        let warning = LocationWarning {
            code: "NO_ACL_SUPPORT".into(),
            message: "密钥目录 F:\\keys 所在的卷不支持访问控制".into(),
        };
        let value = serde_json::to_value(&warning).expect("序列化");
        let keys: Vec<&str> = value
            .as_object()
            .expect("对象")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["code", "message"]);
        assert_eq!(
            value,
            serde_json::to_value(KeyExportWarning {
                code: warning.code.clone(),
                message: warning.message.clone(),
            })
            .expect("序列化"),
            "与导出警告同形"
        );

        let mut result = KeyImportResult {
            status: KeyImportStatus::Installed,
            key_id: "0123456789abcdef".into(),
            master_key: FileInfo {
                path: "F:\\keys\\master.key".into(),
                exists: true,
            },
            data_verified: false,
            audit: Some(KeyImportAudit::Deferred),
            warnings: Vec::new(),
        };
        let quiet = serde_json::to_value(&result).expect("序列化");
        assert!(quiet.get("warnings").is_none());
        assert_eq!(
            serde_json::from_value::<KeyImportResult>(quiet).expect("没有这个字段也读得懂"),
            result
        );
        result.warnings.push(warning);
        let loud = serde_json::to_value(&result).expect("序列化");
        assert_eq!(loud["warnings"][0]["code"], "NO_ACL_SUPPORT");
        assert_eq!(
            serde_json::from_value::<KeyImportResult>(loud).expect("反序列化"),
            result
        );
    }

    #[test]
    fn sec_002_init_status_repaired_has_a_stable_wire_name() {
        let value = serde_json::to_value(InitStatus::Repaired).expect("序列化");
        assert_eq!(value, "repaired");
        assert_eq!(
            serde_json::from_value::<InitStatus>(value).expect("反序列化"),
            InitStatus::Repaired
        );
    }

    // REQ: SBX-002
    #[test]
    fn sbx_002_init_reports_the_wer_exclusion_step_with_stable_names() {
        assert_eq!(
            serde_json::to_value(InitStep::WerExclusion).expect("序列化"),
            "wer_exclusion"
        );
        let statuses: Vec<Value> = [
            InitStatus::Created,
            InitStatus::Existing,
            InitStatus::Repaired,
            InitStatus::Skipped,
            InitStatus::Failed,
        ]
        .into_iter()
        .map(|status| serde_json::to_value(status).expect("序列化"))
        .collect();
        assert_eq!(
            statuses,
            ["created", "existing", "repaired", "skipped", "failed"]
        );
        let step: InitStepResult = serde_json::from_value(serde_json::json!({
            "step": "wer_exclusion", "status": "skipped"
        }))
        .expect("反序列化");
        assert_eq!(step.step, InitStep::WerExclusion);
        assert_eq!(step.status, InitStatus::Skipped);
    }

    // REQ: SBX-001
    #[test]
    fn sbx_001_init_reports_the_runtime_acl_step_with_a_stable_name() {
        assert_eq!(
            serde_json::to_value(InitStep::RuntimeAcl).expect("序列化"),
            "runtime_acl"
        );
        for status in ["created", "existing", "repaired", "skipped", "failed"] {
            let step: InitStepResult = serde_json::from_value(serde_json::json!({
                "step": "runtime_acl", "status": status
            }))
            .expect("反序列化");
            assert_eq!(step.step, InitStep::RuntimeAcl);
            assert_eq!(
                serde_json::to_value(step.status).expect("序列化"),
                status,
                "往返不变"
            );
        }
    }

    fn doctor_report(sandbox: Option<DoctorSandbox>) -> DoctorReport {
        DoctorReport {
            product: "clairmap".into(),
            version: "0.1.0".into(),
            platform: "windows-x86_64".into(),
            key_dir: LocationInfo {
                path: "C:\\k".into(),
                source: PathSource::Default,
                exists: true,
            },
            master_key: FileInfo {
                path: "C:\\k\\master.key".into(),
                exists: true,
            },
            data_dir: LocationInfo {
                path: "C:\\d".into(),
                source: PathSource::Default,
                exists: true,
            },
            findings: Vec::new(),
            summary: DoctorSummary::default(),
            sandbox,
            ocr: None,
            ocr_cache: None,
            high_throughput: None,
            database_memory_protection: None,
        }
    }

    // REQ: SBX-004
    #[test]
    fn sbx_004_doctor_sandbox_section_is_optional_and_uses_stable_names() {
        use crate::config::SandboxLevel;
        use crate::worker::{Missing, NetBasis, RootAccess};

        // 没有沙箱检查时不输出，旧的报告照旧读得懂（新增可选字段不升主版本）。
        let plain = doctor_report(None);
        let value = serde_json::to_value(&plain).expect("序列化");
        assert!(value.get("sandbox").is_none());
        assert_eq!(
            serde_json::from_value::<DoctorReport>(value).expect("反序列化"),
            plain
        );

        let sandbox = DoctorSandbox {
            expected: LevelAssessment {
                level: SandboxLevel::L3,
                missing: Vec::new(),
            },
            trial: Some(LevelAssessment {
                level: SandboxLevel::L2,
                missing: vec![Missing::Win32k],
            }),
            basis: LevelBasis::Trial,
            min_level: SandboxLevel::L1,
            min_level_source: MinLevelSource::Default,
            net_basis: Some(NetBasis::Filter),
            volumes: vec![
                VolumeCheck {
                    root: "C:\\".into(),
                    file_system: Some("NTFS".into()),
                    persistent_acls: Some(true),
                    access: RootAccess::Denied,
                    locations: vec![ProductLocation::Program, ProductLocation::Key],
                },
                VolumeCheck {
                    root: "E:\\".into(),
                    file_system: Some("FAT32".into()),
                    persistent_acls: Some(false),
                    access: RootAccess::Opened,
                    locations: vec![ProductLocation::Data],
                },
            ],
            volume_list_truncated: false,
            unprotected_locations: vec![ProductLocation::Data],
            windows: Some(WindowsSandboxProbe {
                lpac: true,
                lowbox_api: true,
                capability_sid_route: Some(CapabilitySidRoute::Manual),
                mitigation_form: MitigationForm::Single,
                wer_exclusions: vec![WerExclusionState {
                    name: "clairmap-worker.exe".into(),
                    registered: true,
                }],
                local_dumps_global: false,
                local_dumps_worker: false,
                postmortem_debugger_64: DebuggerState::AutoStart,
                postmortem_debugger_32: DebuggerState::None,
                wer_policy: false,
                admin_group_enabled: true,
            }),
            linux: None,
        };
        let report = doctor_report(Some(sandbox));
        let value = serde_json::to_value(&report).expect("序列化");
        let section = &value["sandbox"];
        assert_eq!(section["expected"]["level"], "L3");
        assert!(
            section["expected"].get("missing").is_none(),
            "没有缺失项时不输出"
        );
        assert_eq!(section["trial"]["missing"][0], "win32k");
        assert_eq!(section["basis"], "trial");
        assert_eq!(section["min_level"], "L1");
        assert_eq!(section["min_level_source"], "default");
        assert_eq!(section["net_basis"], "filter");
        assert_eq!(section["volumes"][1]["access"], "opened");
        assert_eq!(section["unprotected_locations"][0], "data");
        assert!(section.get("volume_list_truncated").is_none());
        assert_eq!(section["windows"]["capability_sid_route"], "manual");
        assert_eq!(section["windows"]["mitigation_form"], "single");
        assert_eq!(section["windows"]["postmortem_debugger_64"], "auto_start");
        assert!(section.get("linux").is_none());
        assert_eq!(
            serde_json::from_value::<DoctorReport>(value).expect("反序列化"),
            report
        );

        let linux = LinuxSandboxProbe {
            seccomp: true,
            seccomp_tsync: true,
            kill_process_action: false,
            landlock_abi: 0,
            landlock_restrict_all_threads: false,
            landlock_net: false,
            landlock_scope: false,
            data_rlimit_covers_mmap: false,
            close_range: false,
            pidfd: false,
            status_no_new_privs: true,
            status_seccomp_filters: false,
            core_nondumpable: true,
            cgroup: false,
            suid_dumpable: Some(2),
            core_pattern: Some(CorePatternKind::Pipe),
            ping_group_range: Some([1, 0]),
            io_uring_disabled: None,
            tcp_fastopen: Some(1),
            mptcp_enabled: None,
        };
        let value = serde_json::to_value(&linux).expect("序列化");
        assert_eq!(value["core_pattern"], "pipe");
        assert_eq!(value["ping_group_range"], serde_json::json!([1, 0]));
        assert!(value.get("io_uring_disabled").is_none());
        assert_eq!(
            serde_json::from_value::<LinuxSandboxProbe>(value).expect("反序列化"),
            linux
        );
    }

    #[test]
    fn plt_006_client_info_carries_only_public_material() {
        let info = ClientInfo {
            client_id: "01900000-0000-7000-8000-000000000000".into(),
            created_at: "2026-11-30T00:00:00.000Z".into(),
            suite: CipherSuite::StdV1,
            fingerprint: "ab".repeat(32),
            signing_public_key: "c2lnbg==".into(),
            agreement_public_key: "YWdyZWU=".into(),
        };
        let value = serde_json::to_value(&info).expect("序列化");
        assert_eq!(value["suite"], "std-v1");
        let keys: Vec<&str> = value
            .as_object()
            .expect("对象")
            .keys()
            .map(String::as_str)
            .collect();
        assert!(
            keys.iter()
                .all(|key| !key.contains("private") && !key.contains("sealed")),
            "{keys:?}"
        );
        assert!(serde_json::from_value::<ClientInfoParams>(serde_json::json!({ "x": 1 })).is_err());
    }

    #[test]
    fn arc_007_params_types_reject_unknown_fields() {
        assert!(serde_json::from_value::<DoctorParams>(serde_json::json!({ "x": 1 })).is_err());
        assert!(serde_json::from_value::<KeyPathParams>(serde_json::json!({})).is_ok());
        let help: HelpParams = serde_json::from_value(serde_json::json!({})).expect("全部缺省");
        assert!(help.topic.is_empty() && !help.all);
    }

    // REQ: PRS-009（doctor 报告 OCR 缓存的统计，ADR-0038 D89）
    #[test]
    fn prs_009_doctor_ocr_cache_section_is_optional_and_holds_only_counts() {
        let plain = doctor_report(None);
        let value = serde_json::to_value(&plain).expect("序列化");
        assert!(value.get("ocr_cache").is_none(), "没有统计时不输出");

        let mut report = doctor_report(None);
        report.ocr_cache = Some(DoctorOcrCache {
            project_id: "0190aaaa-0000-7000-8000-000000000001".into(),
            entries: 2,
            lines: 17,
            bytes: 1_024,
        });
        let value = serde_json::to_value(&report).expect("序列化");
        let mut keys: Vec<&str> = value["ocr_cache"]
            .as_object()
            .expect("对象")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["bytes", "entries", "lines", "project_id"]);
        assert_eq!(value["ocr_cache"]["lines"], 17);
        assert_eq!(
            serde_json::from_value::<DoctorReport>(value).expect("反序列化"),
            report
        );
    }
}
