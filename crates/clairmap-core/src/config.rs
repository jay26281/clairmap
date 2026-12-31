//! 配置（ARC-013；规则全文见 docs/specs/command-api.md 第 11 节，设计见 ADR-0033 第 6 节）：全局文件 `config.toml`、
//! 环境变量层、项目层的解释，与把各层合成生效值的解析器 [`resolve`]。
//!
//! 文件放在数据目录里，结构是 [`clairmap_contracts::config::Config`]（拒绝未知字段）。本模块只做文件与键值的处理，不碰数据库：
//! 写命令的审计在命令层（`commands/config.rs`、`commands/project.rs`）经 `Db::write` 完成；项目层的值由命令层从全局库读出后交给这里。
//!
//! # 分层
//!
//! - 次序：缺省 → 全局文件 → 项目 → 环境变量，逐键求值，**后面的层按键整体覆盖前面的层**（列表不合并），并给出每个键的来源层；
//! - 命令选项不是配置的一层：它们在解析结果之上生效，`import` 的列表选项与配置取并集、`--skip-hidden` 与配置取“或”（规则在导入模块）；
//! - 环境变量：`CLAIRMAP_` 加键名大写、点换成下划线（[`KeyInfo::env_var`]），值的写法同 `config set`；空值与不合规的值报错，
//!   错误信息写变量名与键、不回显值；保留键与只认全局文件的键（[`GLOBAL_FILE_ONLY_KEYS`]，即 `sandbox.min_level`）不走这一层；
//! - 整数键的范围取自契约 Schema 的 `minimum`、`maximum`（[`Kind::Integer`]），`config set`、环境变量层与读文件都按它校验；
//! - 项目层：只允许 [`PROJECT_KEYS`]；`display.mask_secrets` 在项目层只能收紧：生效值是本机层面（缺省、全局文件、环境变量）
//!   的值与项目层的值取“或”，项目层设为 `false` 等于没有设置（用户 2026-12-01 决定）。
//!
//! # 键与值
//!
//! 键是点号连接的路径（`display.mask_secrets`）。可用的键与它们的类型不手写，而是从 `config` 契约的 JSON Schema 里推出
//! （[`catalog`]）：契约加一个字段，`config get/set/list` 自动认识它，不会出现“契约有、命令不认”的漂移。
//! `config set` 按键的类型解释命令行文本：布尔写 `true` 或 `false`，整数写十进制非负数，枚举写可选值之一，
//! 文本列表写 TOML 数组（如 `["*.tmp", "~$*"]`）。改完的文件整体再按 `Config` 校验一次，不合规不落盘。
//!
//! # 文件的读写
//!
//! - 读取：文件不存在视为空配置（全部取缺省值）；存在则必须是合法的 TOML、且通过 `Config` 的校验（未知键、类型不符都报错），
//!   不静默忽略。文件大小上限 1 MiB。
//! - 写入：先写同目录的临时文件并 `sync`，再改名覆盖，所以读到的要么是旧文件、要么是完整的新文件，不会读到写了一半的文件。
//!   只写显式设置过的键（不把缺省值一并写出），按键排序；**不保留手工写在文件里的注释与排版**。
//! - 保留键：`data_dir` 与 `key_dir` 决定配置文件自己所在的位置，写在数据目录里的 `config.toml` 里没有意义，
//!   `config set` 拒绝它们（用 `--data-dir`、`--key-dir` 或环境变量）。

#[cfg(any(test, feature = "test-support"))]
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use clairmap_contracts::config::Config;
use clairmap_contracts::config_cmd::{ConfigEntry, ConfigSource, ConfigValueType};
use serde_json::Value;

use crate::infra::db::OpError;
use crate::paths::{DATA_DIR_ENV, KEY_DIR_ENV};

/// 配置文件在数据目录里的文件名。
pub(crate) const CONFIG_FILE: &str = "config.toml";

/// 配置文件的大小上限。
const MAX_BYTES: u64 = 1 << 20;

/// 写在文件开头的说明。
const HEADER: &str = "# clairmap 全局配置：用 `clairmap config list` 查看全部键，`clairmap config set <键> <值>` 修改。\n\
                      # 这个文件由程序整体改写，手写的注释不会保留。\n";

/// 保留键：决定配置文件自己位置的键，不能写在配置文件里。
const RESERVED_KEYS: &[&str] = &["data_dir", "key_dir"];

/// 切换遮挡模式的键（SEC-012）：改它记 `mask_mode_change` 事件。
pub(crate) const MASK_SECRETS_KEY: &str = "display.mask_secrets";

/// 配置处理的失败。`Display` 不含配置值（值可能是路径或模式），只含键、路径与写死的原因。
#[derive(Debug)]
pub(crate) enum ConfigError {
    /// 没有这个键。
    UnknownKey {
        key: String,
        suggestion: Option<String>,
    },
    /// 给的是一组配置的名字（如 `display`），不是一个键。
    NotALeaf { key: String, children: Vec<String> },
    /// 保留键：不能写在数据目录里的配置文件里。
    Reserved { key: String },
    /// 值不符合键的类型或取值范围。
    InvalidValue { key: String, reason: String },
    /// 配置文件无法解析或不符合 `Config`。
    BadFile { path: PathBuf, reason: String },
    /// 文件读写失败。
    Io { path: PathBuf, source: io::Error },
    /// 环境变量层的值无效（空、不是 Unicode 文本、不符合键的类型）。`reason` 不含变量的值。
    InvalidEnv {
        var: String,
        key: String,
        reason: String,
    },
    /// 这个键不允许在项目层设置。
    NotProjectKey { key: String, reserved: bool },
    /// 全局库里存的项目层的值读不回来（不认识的键、不允许的键、不符合类型），多半由更新版本的程序写入。
    BadProjectValue { key: String, reason: String },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownKey { key, suggestion } => {
                write!(f, "未知的配置键：{key}")?;
                if let Some(suggestion) = suggestion {
                    write!(f, "。是不是要输入：{suggestion}？")?;
                }
                Ok(())
            }
            Self::NotALeaf { key, children } => write!(
                f,
                "{key} 是一组配置，不是一个键；请指定其中的键：{}",
                children.join("、")
            ),
            Self::Reserved { key } => write!(
                f,
                "{key} 决定配置文件自己所在的位置，不能写在数据目录里的 config.toml 里；请用命令行参数或环境变量指定"
            ),
            Self::InvalidValue { key, reason } => write!(f, "配置键 {key} 的值无效：{reason}"),
            Self::BadFile { path, reason } => {
                write!(f, "配置文件 {} 无效：{reason}", path.display())
            }
            Self::Io { path, source } => {
                write!(f, "配置文件读写失败 {}：{source}", path.display())
            }
            Self::InvalidEnv { var, key, reason } => {
                write!(f, "环境变量 {var}（配置键 {key}）的值无效：{reason}")
            }
            Self::NotProjectKey {
                key,
                reserved: true,
            } => write!(
                f,
                "{key} 不能在项目层设置：它决定数据与密钥放在哪里，只能用命令行参数或环境变量指定"
            ),
            Self::NotProjectKey {
                key,
                reserved: false,
            } if key == HIGH_THROUGHPUT_KEY || GLOBAL_FILE_ONLY_KEYS.contains(&key.as_str()) => {
                write!(
                    f,
                    "{key} 不能在项目层设置：它只能在全局配置文件里设置（clairmap config set {key} <值>），\
                 不走环境变量，也不随项目走"
                )
            }
            Self::NotProjectKey {
                key,
                reserved: false,
            } => write!(
                f,
                "{key} 不能在项目层设置：沙箱、日志、OCR、线程数与文件数上限是本机的安全与资源设置，不随项目走\
                 （项目以后可能共享给别的设备）；项目层只允许 {}",
                PROJECT_KEYS.join("、")
            ),
            Self::BadProjectValue { key, reason } => {
                write!(f, "项目层的配置键 {key} 无效：{reason}")
            }
        }
    }
}

impl std::error::Error for ConfigError {}

impl OpError for ConfigError {
    fn error_class(&self) -> &'static str {
        match self {
            Self::UnknownKey { .. } | Self::NotALeaf { .. } => "config_unknown_key",
            Self::Reserved { .. } => "config_reserved_key",
            Self::InvalidValue { .. } => "config_invalid_value",
            Self::BadFile { .. } => "config_bad_file",
            Self::Io { .. } => "config_io_error",
            Self::InvalidEnv { .. } => "config_invalid_env",
            Self::NotProjectKey { .. } => "config_not_project_key",
            Self::BadProjectValue { .. } => "config_bad_project_value",
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 键目录：从契约 Schema 推出
// ---------------------------------------------------------------------------------------------

/// 一个键的值类型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kind {
    Boolean,
    /// 非负整数，闭区间 `min..=max`：取自契约 Schema 的 `minimum`、`maximum`（没有写时 `min` 为 0），`max` 另不超过
    /// `format` 所示类型的上限（TOML 整数是 64 位有符号数，所以不超过 `i64::MAX`）。
    Integer {
        min: u64,
        max: u64,
    },
    Text,
    TextList,
    Choice(Vec<String>),
}

/// 一个配置键。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyInfo {
    /// 点号连接的路径。
    pub(crate) path: String,
    pub(crate) kind: Kind,
    pub(crate) description: String,
}

impl KeyInfo {
    fn segments(&self) -> impl Iterator<Item = &str> {
        let path = if self.is_database_memory_protection() {
            HIGH_THROUGHPUT_KEY
        } else {
            &self.path
        };
        path.split('.')
    }

    pub(crate) fn is_database_memory_protection(&self) -> bool {
        matches!(
            self.path.as_str(),
            DATABASE_MEMORY_PROTECTION_KEY | HIGH_THROUGHPUT_KEY
        )
    }

    /// 保留键。
    pub(crate) fn is_reserved(&self) -> bool {
        RESERVED_KEYS.contains(&self.path.as_str())
    }

    /// 只认全局配置文件的键（[`GLOBAL_FILE_ONLY_KEYS`]）：不走环境变量层，也不进项目层。
    pub(crate) fn is_global_file_only(&self) -> bool {
        self.is_database_memory_protection() || GLOBAL_FILE_ONLY_KEYS.contains(&self.path.as_str())
    }

    /// 这个键对应的环境变量名：`CLAIRMAP_` 加键名大写、点换成下划线（`import.on_duplicate` → `CLAIRMAP_IMPORT_ON_DUPLICATE`）。
    /// 保留键不走环境变量层，为 `None`（它们的 `CLAIRMAP_KEY_DIR`、`CLAIRMAP_DATA_DIR` 由目录解析处理，见 `paths`）；
    /// 只认全局文件的键（[`GLOBAL_FILE_ONLY_KEYS`]）同样为 `None`。
    pub(crate) fn env_var(&self) -> Option<String> {
        (!self.is_reserved() && !self.is_global_file_only() && self.path != LLM_AUTO_KEY).then(
            || {
                format!(
                    "{ENV_PREFIX}{}",
                    self.path.to_ascii_uppercase().replace('.', "_")
                )
            },
        )
    }

    /// 是否允许在项目层设置（[`PROJECT_KEYS`]）。
    pub(crate) fn project_allowed(&self) -> bool {
        PROJECT_KEYS.contains(&self.path.as_str())
    }
}

/// 环境变量名的前缀。
pub(crate) const ENV_PREFIX: &str = "CLAIRMAP_";

/// 只认全局配置文件的键：不走环境变量层（[`KeyInfo::env_var`] 为 `None`），也不在 [`PROJECT_KEYS`] 里，没有命令参数。
///
/// `sandbox.min_level`（规范 sandbox.md 第 5.5 节，修订 ADR-0033 的 D40）：它决定沙箱等级不够时是否拒绝解析，
/// 不能让一个继承来的环境变量悄悄放宽。环境变量 `CLAIRMAP_SANDBOX_MIN_LEVEL` 因此不生效：发现它时不认它的值、照常按
/// 全局文件执行，并提醒（[`Resolved::min_level_env_notice`]；`doctor` 报 `SANDBOX_MIN_LEVEL_ENV`，判定用
/// [`classify_env_var`]）；设为 L0 要人确认（命令定义的“适配层不得代为确认”标记，见 `commands/config.rs`）。
pub(crate) const GLOBAL_FILE_ONLY_KEYS: &[&str] = &[
    MIN_LEVEL_KEY,
    DATABASE_MEMORY_PROTECTION_KEY,
    MCP_PLAINTEXT_KEY,
];

const LLM_AUTO_KEY: &str = "pipeline.llm_auto";
pub(crate) const MCP_PLAINTEXT_KEY: &str = "mcp.plaintext_confirmed";

pub(crate) const DATABASE_MEMORY_PROTECTION_KEY: &str = "performance.database_memory_protection";
pub(crate) const HIGH_THROUGHPUT_KEY: &str = "performance.high_throughput";
pub(crate) const HIGH_THROUGHPUT_ENV: &str = "CLAIRMAP_PERFORMANCE_HIGH_THROUGHPUT";
const DATABASE_MEMORY_PROTECTION_ENV: &str = "CLAIRMAP_PERFORMANCE_DATABASE_MEMORY_PROTECTION";
const PROTECTION_FILE_HINT: &str =
    "这一项在配置文件里写作 performance.high_throughput，true 是关、false 是开";

/// 最低沙箱等级的键。
pub(crate) const MIN_LEVEL_KEY: &str = "sandbox.min_level";

/// 不生效的最低等级环境变量（按键名推出的名字，规范 sandbox.md 第 5.5 节）。
pub(crate) const MIN_LEVEL_ENV: &str = "CLAIRMAP_SANDBOX_MIN_LEVEL";

/// 发现 [`MIN_LEVEL_ENV`] 时给用户的提醒（命令的一次性提示）。只含变量名与生效的等级，不含变量的值。
/// `{level}` 与 `{from}` 由 [`Resolved::min_level_env_notice`] 填入。
fn min_level_env_text(level: &str, from: &str) -> String {
    format!(
        "提示：环境变量 {MIN_LEVEL_ENV} 不生效，已忽略。最低沙箱等级只能在全局配置文件里设置\
         （clairmap config set sandbox.min_level <等级>）；现在生效的是 {level}（{from}）。不需要就删除这个变量。"
    )
}

/// `doctor` 的 `SANDBOX_MIN_LEVEL_ENV`（warning）的说明：只含变量名，不含变量的值。
// 由 doctor 的沙箱检查接上（轨道 D）；在那之前只有测试使用
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const MIN_LEVEL_ENV_FINDING_MESSAGE: &str = "存在环境变量 CLAIRMAP_SANDBOX_MIN_LEVEL，但它不生效：\
     最低沙箱等级只能在全局配置文件里设置，解析照常按全局配置文件的值（没有设置时为缺省 L1）执行";

/// `doctor` 的 `SANDBOX_MIN_LEVEL_ENV` 的修复建议。
// 同上：轨道 D 接上之前只有测试使用
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const MIN_LEVEL_ENV_FINDING_FIX: &str = "删除环境变量 CLAIRMAP_SANDBOX_MIN_LEVEL；要改最低沙箱等级，\
     用 clairmap config set sandbox.min_level <等级>（设为 L0 要在交互终端里由人确认），clairmap config get sandbox.min_level 查看生效值";

/// 一个 `CLAIRMAP_` 开头的环境变量对本程序意味着什么（`doctor` 据此分别报告）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EnvVarStatus {
    /// 本程序认识、并且确实会生效（目录变量与各配置键的变量）。
    Effective,
    /// `CLAIRMAP_SANDBOX_MIN_LEVEL`：认识，但按规定不生效（报 `SANDBOX_MIN_LEVEL_ENV`，不报 `CONFIG_ENV_UNKNOWN`）。
    MinLevelIgnored,
    MemoryProtectionIgnored,
    /// 不认识（多半是拼错的键，报 `CONFIG_ENV_UNKNOWN`）。
    Unknown,
}

/// 判定一个环境变量名（大小写规则同 [`env_names_equal`]）。
pub(crate) fn classify_env_var(name: &str) -> EnvVarStatus {
    if is_known_env_var(name) {
        EnvVarStatus::Effective
    } else if env_names_equal(MIN_LEVEL_ENV, name) {
        EnvVarStatus::MinLevelIgnored
    } else if env_names_equal(HIGH_THROUGHPUT_ENV, name)
        || env_names_equal(DATABASE_MEMORY_PROTECTION_ENV, name)
    {
        EnvVarStatus::MemoryProtectionIgnored
    } else {
        EnvVarStatus::Unknown
    }
}

pub(crate) fn ignored_memory_protection_env(names: &[String]) -> Option<String> {
    let ignored: Vec<&str> = [HIGH_THROUGHPUT_ENV, DATABASE_MEMORY_PROTECTION_ENV]
        .into_iter()
        .filter(|var| names.iter().any(|name| env_names_equal(var, name)))
        .collect();
    (!ignored.is_empty()).then(|| {
        format!(
            "环境变量 {} 已忽略，数据库内存保护只认本机配置文件",
            ignored.join("、")
        )
    })
}

/// 环境里是否有 [`MIN_LEVEL_ENV`]（大小写规则同 [`env_names_equal`]；不读值）。
pub(crate) fn min_level_env_present(env: &EnvSource) -> bool {
    env.clairmap_names()
        .iter()
        .any(|name| classify_env_var(name) == EnvVarStatus::MinLevelIgnored)
}

/// 允许在项目层设置的键（ADR-0033 第 6 节第 4 条）：遮挡模式与导入的筛选、重复处理、大小上限，加上解析时长树的提醒
/// （`parse.confirm_minutes`、`parse.on_long_tree`，ADR-0036 D62 第 3 点：同一个客户的资料在各台设备上一样大，按项目设阈值合适），
/// 以及抽取的三个键（`extract.*`，切片 8，ADR-0039 D101：每份文档的时限与候选上限、YARA 扫描的大小上限；
/// 它们决定抽取的结果，同一个项目在各台设备上应当一样，ERS-003）。
/// 沙箱、日志、OCR、导入与抽取的线程数（`extract.threads`）、文件数上限与两个目录是本机的事，不进项目层：项目以后会共享给别的设备，
/// 不能让随项目来的配置放宽本机的安全与资源设置。
pub(crate) const PROJECT_KEYS: &[&str] = &[
    MASK_SECRETS_KEY,
    "extract.doc_timeout_secs",
    "extract.max_mentions_per_doc",
    "extract.yara_max_mb",
    "import.allow_extensions",
    "import.deny_extensions",
    "import.exclude",
    "import.max_file_size_mb",
    "import.on_duplicate",
    "import.skip_hidden",
    "parse.confirm_minutes",
    "parse.on_long_tree",
    LLM_AUTO_KEY,
];

/// 顺着 `$ref` 与 `anyOf`（`Option<T>` 的写法）找到字段真正的 Schema。
fn resolve_schema<'a>(root: &'a Value, node: &'a Value) -> &'a Value {
    if let Some(name) = node
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|reference| reference.strip_prefix("#/$defs/"))
        && let Some(definition) = root.get("$defs").and_then(|defs| defs.get(name))
    {
        return resolve_schema(root, definition);
    }
    if let Some(branches) = node.get("anyOf").and_then(Value::as_array)
        && let Some(branch) = branches
            .iter()
            .find(|branch| branch.get("type").and_then(Value::as_str) != Some("null"))
    {
        return resolve_schema(root, branch);
    }
    node
}

/// 从叶子的 Schema 判断值类型；认不出来返回 `None`（目录测试会发现）。
fn classify(leaf: &Value) -> Option<Kind> {
    let constants = |list: &Vec<Value>| -> Option<Vec<String>> {
        list.iter()
            .map(|item| {
                item.get("const")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect()
    };
    if let Some(choices) = leaf
        .get("oneOf")
        .and_then(Value::as_array)
        .and_then(constants)
    {
        return Some(Kind::Choice(choices));
    }
    if let Some(choices) = leaf.get("enum").and_then(Value::as_array) {
        let texts: Option<Vec<String>> = choices
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect();
        return texts.map(Kind::Choice);
    }
    let types: Vec<&str> = match leaf.get("type")? {
        Value::String(kind) => vec![kind.as_str()],
        Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).collect(),
        _ => return None,
    };
    let kind = types.iter().find(|kind| **kind != "null")?;
    match *kind {
        "boolean" => Some(Kind::Boolean),
        "integer" => {
            let cap = match leaf.get("format").and_then(Value::as_str) {
                Some("uint32") => u64::from(u32::MAX),
                _ => u64::MAX >> 1,
            };
            let min = leaf.get("minimum").and_then(Value::as_u64).unwrap_or(0);
            let max = leaf
                .get("maximum")
                .and_then(Value::as_u64)
                .map_or(cap, |maximum| maximum.min(cap));
            Some(Kind::Integer { min, max })
        }
        "string" => Some(Kind::Text),
        "array" => {
            let items = leaf.get("items")?;
            (items.get("type").and_then(Value::as_str) == Some("string")).then_some(Kind::TextList)
        }
        _ => None,
    }
}

fn collect(root: &Value, node: &Value, prefix: &str, out: &mut Vec<KeyInfo>) {
    let Some(properties) = node.get("properties").and_then(Value::as_object) else {
        return;
    };
    for (name, property) in properties {
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}.{name}")
        };
        let resolved = resolve_schema(root, property);
        if resolved.get("properties").is_some() {
            collect(root, resolved, &path, out);
            continue;
        }
        let description = property
            .get("description")
            .or_else(|| resolved.get("description"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if let Some(kind) = classify(resolved) {
            out.push(KeyInfo {
                path,
                kind,
                description,
            });
        }
    }
}

fn config_schema() -> &'static Value {
    static SCHEMA: OnceLock<Value> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        clairmap_contracts::find_contract("config")
            .expect("配置契约已登记")
            .schema()
    })
}

/// 命令显示的配置键，按路径排序。数据库内存保护的文件键仍来自契约。
pub(crate) fn catalog() -> &'static [KeyInfo] {
    static CATALOG: OnceLock<Vec<KeyInfo>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let schema = config_schema();
        let mut keys = Vec::new();
        collect(schema, schema, "", &mut keys);
        let protection = keys
            .iter_mut()
            .find(|key| key.path == HIGH_THROUGHPUT_KEY)
            .expect("配置契约包含数据库内存保护");
        protection.path = DATABASE_MEMORY_PROTECTION_KEY.to_string();
        protection.description = "数据库内存保护。true 开、false 关，下一个进程生效。".to_string();
        keys.sort_by(|a, b| a.path.cmp(&b.path));
        keys
    })
}

/// 莱文斯坦距离，用来给拼错的键提示最接近的候选。
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut current = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let substitute = previous[j] + usize::from(ca != *cb);
            current.push(substitute.min(previous[j + 1] + 1).min(current[j] + 1));
        }
        previous = current;
    }
    previous[b.len()]
}

/// 按键名找键；找不到时区分“是一组配置的名字”与“拼错了”。
pub(crate) fn find_key(key: &str) -> Result<&'static KeyInfo, ConfigError> {
    let key = key.trim();
    if key == HIGH_THROUGHPUT_KEY {
        static LEGACY: OnceLock<KeyInfo> = OnceLock::new();
        return Ok(LEGACY.get_or_init(|| KeyInfo {
            path: HIGH_THROUGHPUT_KEY.to_string(),
            kind: Kind::Boolean,
            description: "数据库内存保护的老名字。true 关、false 开，下一个进程生效。".to_string(),
        }));
    }
    if let Some(info) = catalog().iter().find(|info| info.path == key) {
        return Ok(info);
    }
    let prefix = format!("{key}.");
    let children: Vec<String> = catalog()
        .iter()
        .filter(|info| info.path.starts_with(&prefix))
        .map(|info| info.path.clone())
        .collect();
    if !key.is_empty() && !children.is_empty() {
        return Err(ConfigError::NotALeaf {
            key: key.to_string(),
            children,
        });
    }
    let suggestion = catalog()
        .iter()
        .map(|info| (distance(key, &info.path), &info.path))
        .filter(|(distance, _)| *distance <= 3)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, path)| path.clone());
    Err(ConfigError::UnknownKey {
        key: key.chars().take(80).collect(),
        suggestion,
    })
}

// ---------------------------------------------------------------------------------------------
// 读取、校验
// ---------------------------------------------------------------------------------------------

/// 配置文件的路径。
pub(crate) fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CONFIG_FILE)
}

/// 已读入的配置：原始表（只含显式设置的键）、校验后的结构，与文件原来的字节。
#[derive(Clone)]
pub(crate) struct Loaded {
    pub(crate) path: PathBuf,
    /// 文件原来的内容；文件不存在为 `None`。
    pub(crate) original: Option<Vec<u8>>,
    pub(crate) table: toml::Table,
    pub(crate) config: Config,
}

/// `Debug` 只输出路径与是否存在：配置值（路径、文件模式）不经 `{:?}` 进入日志与 panic 信息（LOG-004）。
impl fmt::Debug for Loaded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Loaded")
            .field("path", &self.path)
            .field("exists", &self.original.is_some())
            .finish_non_exhaustive()
    }
}

impl Loaded {
    /// 文件是否存在。
    pub(crate) fn exists(&self) -> bool {
        self.original.is_some()
    }

    /// 该键是否在文件里显式设置了。
    pub(crate) fn is_set(&self, info: &KeyInfo) -> bool {
        lookup(&self.table, info).is_some()
    }
}

fn lookup<'a>(table: &'a toml::Table, info: &KeyInfo) -> Option<&'a toml::Value> {
    let mut segments = info.segments().peekable();
    let mut current = table;
    while let Some(segment) = segments.next() {
        let value = current.get(segment)?;
        if segments.peek().is_none() {
            return Some(value);
        }
        current = value.as_table()?;
    }
    None
}

/// Serde 也接受以数组表示结构体。配置契约要求对象，先按契约检查表的形状。
fn validate_section(
    root: &Value,
    field: &Value,
    value: &toml::Value,
    section: &str,
) -> Result<(), String> {
    let field = resolve_schema(root, field);
    if field.get("type").and_then(Value::as_str) != Some("object") {
        return Ok(());
    }
    let table = value
        .as_table()
        .ok_or_else(|| format!("配置段 {section} 必须是表"))?;
    if let Some(properties) = field.get("properties").and_then(Value::as_object) {
        for (name, field) in properties {
            if let Some(value) = table.get(name) {
                validate_section(root, field, value, name)?;
            }
        }
    }
    if let Some(entry) = field
        .get("additionalProperties")
        .filter(|field| field.is_object())
    {
        for value in table.values() {
            validate_section(root, entry, value, section)?;
        }
    }
    Ok(())
}

/// 值里（含嵌套的表与数组）有没有 nan、inf。
fn has_non_finite(value: &toml::Value) -> bool {
    match value {
        toml::Value::Float(number) => !number.is_finite(),
        toml::Value::Array(items) => items.iter().any(has_non_finite),
        toml::Value::Table(table) => table.values().any(has_non_finite),
        _ => false,
    }
}

/// 把原始表按 `Config` 校验：未知键、类型不符、取值越界都报错。
pub(crate) fn validate(path: &Path, table: &toml::Table) -> Result<Config, ConfigError> {
    let bad = |reason: String| ConfigError::BadFile {
        path: path.to_path_buf(),
        reason,
    };
    if table
        .get("performance")
        .and_then(toml::Value::as_table)
        .is_some_and(|section| section.contains_key("database_memory_protection"))
    {
        return Err(bad(format!(
            "未知的配置键 {DATABASE_MEMORY_PROTECTION_KEY}。{PROTECTION_FILE_HINT}"
        )));
    }
    let schema = config_schema();
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        for (name, field) in properties {
            if let Some(value) = table.get(name) {
                validate_section(schema, field, value, name).map_err(bad)?;
            }
        }
    }
    // 转 JSON 时 nan、inf 会变成 null，可选的键就成了“没设过”，所以先看原始的 TOML。
    if table
        .get("performance")
        .and_then(|section| section.get("high_throughput"))
        .is_some_and(|value| !value.is_bool())
    {
        return Err(bad(format!(
            "配置键 {HIGH_THROUGHPUT_KEY} 只能是 true 或 false"
        )));
    }
    if table.values().any(has_non_finite) {
        return Err(bad("数字不能是 nan 或 inf".to_string()));
    }
    let json = serde_json::to_value(table).map_err(|_| bad("无法转换配置内容".to_string()))?;
    serde_json::from_value::<Config>(json).map_err(|error| bad(error.to_string()))
}

/// 读取并校验数据目录里的配置文件。文件不存在是空配置。
pub(crate) fn load(data_dir: &Path) -> Result<Loaded, ConfigError> {
    let path = config_path(data_dir);
    let io_error = |source: io::Error| ConfigError::Io {
        path: path.clone(),
        source,
    };
    let original = match fs::File::open(&path) {
        Ok(file) => {
            let length = file.metadata().map_err(io_error)?.len();
            if length > MAX_BYTES {
                return Err(ConfigError::BadFile {
                    path,
                    reason: "文件太大（超过 1 MiB）".to_string(),
                });
            }
            let mut bytes = Vec::new();
            file.take(MAX_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(io_error)?;
            Some(bytes)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            match fs::symlink_metadata(&path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(source) => return Err(io_error(source)),
                Ok(_) => {
                    return Err(ConfigError::BadFile {
                        path,
                        reason: "配置文件目录项存在，但读不到目标".to_string(),
                    });
                }
            }
        }
        Err(source) => return Err(io_error(source)),
    };
    decode_file(path, original)
}

/// 校验实际将要写入的字节，使用与读取配置相同的解码规则。
pub(crate) fn decode_file(path: PathBuf, original: Option<Vec<u8>>) -> Result<Loaded, ConfigError> {
    let table = match &original {
        None => toml::Table::new(),
        Some(bytes) => {
            if bytes.len() as u64 > MAX_BYTES {
                return Err(ConfigError::BadFile {
                    path,
                    reason: "文件太大（超过 1 MiB）".to_string(),
                });
            }
            let text = std::str::from_utf8(bytes).map_err(|_| ConfigError::BadFile {
                path: path.clone(),
                reason: "不是合法的 UTF-8 文本".to_string(),
            })?;
            text.parse::<toml::Table>().map_err(|error| {
                let line = error.span().map(|span| {
                    text[..span.start.min(text.len())]
                        .bytes()
                        .filter(|b| *b == b'\n')
                        .count()
                        + 1
                });
                ConfigError::BadFile {
                    path: path.clone(),
                    reason: match line {
                        Some(line) => format!("TOML 语法错误（第 {line} 行）：{}", error.message()),
                        None => format!("TOML 语法错误：{}", error.message()),
                    },
                }
            })?
        }
    };
    let config = validate(&path, &table)?;
    Ok(Loaded {
        path,
        original,
        table,
        config,
    })
}

/// 一个键的生效值：配置文件里的值，没有设置时是缺省值（没有缺省值为 `null`，列表为 `[]`）。
fn effective(config: &Config, info: &KeyInfo) -> Value {
    if info.is_database_memory_protection() {
        let enabled = config
            .performance
            .database_memory_protection()
            .unwrap_or(false);
        return Value::Bool(if info.path == HIGH_THROUGHPUT_KEY {
            !enabled
        } else {
            enabled
        });
    }
    let mut current = serde_json::to_value(config).unwrap_or(Value::Null);
    for segment in info.segments() {
        match current.get(segment) {
            Some(next) => current = next.clone(),
            None => {
                return match info.kind {
                    Kind::TextList => Value::Array(Vec::new()),
                    _ => Value::Null,
                };
            }
        }
    }
    current
}

// ---------------------------------------------------------------------------------------------
// 环境变量层
// ---------------------------------------------------------------------------------------------

/// 读环境变量的来源：生产代码读进程环境；测试注入固定的一组（不改进程环境，并行的测试互不干扰）。
#[derive(Clone, Default)]
pub(crate) enum EnvSource {
    /// 进程环境。
    #[default]
    System,
    /// 固定的一组变量（测试注入，或 `Engine::without_clairmap_env` 取的快照：进程环境去掉全部 `CLAIRMAP_` 变量）。
    /// 只在测试构建里有（`cfg(test)` 或 `test-support` 特性），生产代码只读进程环境。
    #[cfg(any(test, feature = "test-support"))]
    Fixed(BTreeMap<String, OsString>),
}

/// 名字以 `CLAIRMAP_` 开头（不区分大小写）：像是给本程序的变量（目录变量或配置键的变量，或拼错的它们）。
fn looks_like_clairmap(name: &str) -> bool {
    name.get(..ENV_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(ENV_PREFIX))
}

/// `Debug` 不输出变量的值（可能是路径）。
impl fmt::Debug for EnvSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::System => f.write_str("EnvSource::System"),
            #[cfg(any(test, feature = "test-support"))]
            Self::Fixed(vars) => f
                .debug_struct("EnvSource::Fixed")
                .field("names", &vars.keys().collect::<Vec<_>>())
                .finish(),
        }
    }
}

impl EnvSource {
    /// 固定的一组变量。
    #[cfg(test)]
    pub(crate) fn fixed<'a>(vars: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        Self::Fixed(
            vars.into_iter()
                .map(|(name, value)| (name.to_string(), OsString::from(value)))
                .collect(),
        )
    }

    /// 进程环境去掉全部像是给本程序的变量（`CLAIRMAP_` 开头，不区分大小写）之后的快照：目录变量（`CLAIRMAP_KEY_DIR`、
    /// `CLAIRMAP_DATA_DIR`）与配置的环境变量层都当作没有设置，其余变量（平台默认目录用到的 `LOCALAPPDATA`、`HOME` 等）照常。
    /// `Engine::without_clairmap_env` 用它（只在测试构建里有）。
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn process_without_clairmap() -> Self {
        Self::without_clairmap(std::env::vars_os())
    }

    /// 同 [`EnvSource::process_without_clairmap`]，变量由调用方给出。名字不是 Unicode 的变量丢弃（本程序只按 Unicode 名字查找）。
    #[cfg(any(test, feature = "test-support"))]
    fn without_clairmap(vars: impl IntoIterator<Item = (OsString, OsString)>) -> Self {
        Self::Fixed(
            vars.into_iter()
                .filter_map(|(name, value)| {
                    let name = name.into_string().ok()?;
                    (!looks_like_clairmap(&name)).then_some((name, value))
                })
                .collect(),
        )
    }

    /// 一个变量的值；没有设置为 `None`。变量名的大小写规则与本平台一致：Windows 不区分大小写（`GetEnvironmentVariableW`
    /// 就是这样），其他平台区分（[`env_names_equal`]）；测试注入的固定变量按同一规则查找。
    pub(crate) fn get(&self, name: &str) -> Option<OsString> {
        match self {
            Self::System => std::env::var_os(name),
            #[cfg(any(test, feature = "test-support"))]
            Self::Fixed(vars) => vars
                .get(name)
                .or_else(|| {
                    vars.iter()
                        .find(|(candidate, _)| env_names_equal(candidate, name))
                        .map(|(_, value)| value)
                })
                .cloned(),
        }
    }

    /// 名字像是给本程序的全部变量名（不读值）：以 `CLAIRMAP_` 开头，**不区分大小写**（Unix 上写成小写的
    /// `clairmap_import_skip_hidden` 不会生效，也要让 `doctor` 报出来），按名字排序。名字不是 Unicode 的按有损转换显示。
    pub(crate) fn clairmap_names(&self) -> Vec<String> {
        let mut names: Vec<String> = match self {
            Self::System => std::env::vars_os()
                .map(|(name, _)| name.to_string_lossy().into_owned())
                .collect(),
            #[cfg(any(test, feature = "test-support"))]
            Self::Fixed(vars) => vars.keys().cloned().collect(),
        };
        names.retain(|name| looks_like_clairmap(name));
        names.sort();
        names
    }
}

/// 两个环境变量名是否指同一个变量：Windows 上不区分（ASCII）大小写，其他平台逐字节相同。
pub(crate) fn env_names_equal(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// 本程序认识的全部 `CLAIRMAP_` 环境变量：两个目录变量，加上每个非保留键的变量。
pub(crate) fn known_env_vars() -> Vec<String> {
    let mut names = vec![KEY_DIR_ENV.to_string(), DATA_DIR_ENV.to_string()];
    names.extend(catalog().iter().filter_map(KeyInfo::env_var));
    names
}

/// 这个变量名是不是本程序认识、并且确实会生效的变量（大小写规则见 [`env_names_equal`]）。`doctor` 据此报 `CONFIG_ENV_UNKNOWN`。
pub(crate) fn is_known_env_var(name: &str) -> bool {
    known_env_vars()
        .iter()
        .any(|known| env_names_equal(known, name))
}

/// 环境变量层：每个设置了对应变量的键，按 `config set` 的写法解释。
///
/// 空值（含只有空白）、不是 Unicode 文本、不符合键的类型都报 [`ConfigError::InvalidEnv`]：错误信息写变量名与键，不回显值。
pub(crate) fn env_layer(env: &EnvSource) -> Result<toml::Table, ConfigError> {
    let mut table = toml::Table::new();
    for info in catalog() {
        let Some(var) = info.env_var() else {
            continue;
        };
        let Some(raw) = env.get(&var) else {
            continue;
        };
        let bad = |reason: String| ConfigError::InvalidEnv {
            var: var.clone(),
            key: info.path.clone(),
            reason,
        };
        let Some(text) = raw.to_str() else {
            return Err(bad("不是合法的 Unicode 文本".to_string()));
        };
        if text.trim().is_empty() {
            return Err(bad(
                "为空；不想用环境变量设置这个键时，请删除这个变量".to_string()
            ));
        }
        let value = parse_value(info, text).map_err(|error| match error {
            ConfigError::InvalidValue { reason, .. } => bad(reason),
            other => other,
        })?;
        apply_set(&mut table, info, value);
    }
    Ok(table)
}

// ---------------------------------------------------------------------------------------------
// 项目层
// ---------------------------------------------------------------------------------------------

/// 检查一个键能不能在项目层设置。
pub(crate) fn check_project_key(info: &KeyInfo) -> Result<(), ConfigError> {
    if info.project_allowed() {
        Ok(())
    } else {
        Err(ConfigError::NotProjectKey {
            key: info.path.clone(),
            reserved: info.is_reserved(),
        })
    }
}

/// 项目层的值存进全局库时的文本：与 `config set` 的写法相同（枚举是可选值本身，其余是 TOML 字面量），
/// 读回时用 [`parse_value`] 解释，所以存进去的一定读得回来。
pub(crate) fn value_text(value: &toml::Value) -> String {
    match value {
        toml::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// 项目层的一行（键，值文本）能否读回：键是本程序认识的、写法规范的键，允许在项目层设置，值符合键的类型。
/// 能读回时返回键与解释出的值，否则报 [`ConfigError::BadProjectValue`]（只含键与原因，不含值）。
///
/// 读取（[`project_layer`]）与项目层唯一的写入口（`modules::project::set_config`）用的是这同一套规则，
/// 所以经写入口存进去的一定读得回来，白名单也不只靠命令层把关（ARC-013、ADR-0033 第 6 节第 4 条）。
pub(crate) fn check_project_entry(
    key: &str,
    text: &str,
) -> Result<(&'static KeyInfo, toml::Value), ConfigError> {
    let bad = |reason: String| ConfigError::BadProjectValue {
        key: key.chars().take(80).collect(),
        reason,
    };
    let info = find_key(key)
        .ok()
        .filter(|info| info.path == key)
        .ok_or_else(|| {
            bad("不是本程序认识的配置键（可能由更新版本的程序写入；请升级程序）".to_string())
        })?;
    if !info.project_allowed() {
        return Err(bad("这个键不允许在项目层设置".to_string()));
    }
    let value = parse_value(info, text).map_err(|error| match error {
        ConfigError::InvalidValue { reason, .. } => bad(reason),
        other => other,
    })?;
    Ok((info, value))
}

/// 项目层：全局库里存的（键，值文本），解释成表。不认识的键、不允许的键、读不回来的值报 [`ConfigError::BadProjectValue`]，不静默忽略。
pub(crate) fn project_layer(stored: &[(String, String)]) -> Result<toml::Table, ConfigError> {
    let mut table = toml::Table::new();
    for (key, text) in stored {
        let (info, value) = check_project_entry(key, text)?;
        apply_set(&mut table, info, value);
    }
    Ok(table)
}

/// 把全局库里存的项目层各行分成读得回来的与读不回来的（后者只给键）。
///
/// `project config-unset` 用它：删除一个键之后，结果只按读得回来的行合成，其余读不回来的行另行提示，
/// 不会因为别的坏行让删除本身失败（坏行只能靠逐个删除清掉）。
pub(crate) fn split_project_rows(
    stored: &[(String, String)],
) -> (Vec<(String, String)>, Vec<String>) {
    let mut readable = Vec::new();
    let mut unreadable = Vec::new();
    for (key, text) in stored {
        if check_project_entry(key, text).is_ok() {
            readable.push((key.clone(), text.clone()));
        } else {
            unreadable.push(key.chars().take(80).collect());
        }
    }
    (readable, unreadable)
}

/// 项目层表里一个键的值（JSON 形态），给命令输出用。
pub(crate) fn layer_value(table: &toml::Table, info: &KeyInfo) -> Option<Value> {
    lookup(table, info).and_then(|value| serde_json::to_value(value).ok())
}

// ---------------------------------------------------------------------------------------------
// 分层求值
// ---------------------------------------------------------------------------------------------

/// 各层合成的结果：全局文件、环境变量层、项目层（只有给了项目时才有），与逐键求值后的生效配置。
#[derive(Clone)]
pub(crate) struct Resolved {
    /// 全局文件。
    pub(crate) file: Loaded,
    env: toml::Table,
    project: Option<toml::Table>,
    /// 生效配置。
    pub(crate) config: Config,
    /// `display.mask_secrets` 在本机层面（缺省、全局文件、环境变量）的值与来源。
    local_mask: (bool, ConfigSource),
    /// 环境里有不生效的 [`MIN_LEVEL_ENV`]（只记有没有，不读值）。
    min_level_env: bool,
}

/// `Debug` 不输出配置值。
impl fmt::Debug for Resolved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Resolved")
            .field("file", &self.file)
            .field("env_keys", &self.env.len())
            .field("has_project", &self.project.is_some())
            .finish_non_exhaustive()
    }
}

/// 解析配置：缺省 → 全局文件 → 项目（`project` 为 `Some` 时）→ 环境变量，逐键求值。
///
/// `project` 是全局库里存的项目层（键，值文本），由调用方读出；`config get`、`config list` 不给，得到的是本机层面的生效值。
/// 所有读取配置的地方都经这里。
pub(crate) fn resolve(
    data_dir: &Path,
    env: &EnvSource,
    project: Option<&[(String, String)]>,
) -> Result<Resolved, ConfigError> {
    resolve_file(load(data_dir)?, env, project)
}

pub(crate) fn resolve_file(
    file: Loaded,
    env: &EnvSource,
    project: Option<&[(String, String)]>,
) -> Result<Resolved, ConfigError> {
    let min_level_env = min_level_env_present(env);
    let env = env_layer(env)?;
    let project = project.map(project_layer).transpose()?;
    let mut resolved = Resolved::new(file, env, project)?;
    resolved.min_level_env = min_level_env;
    Ok(resolved)
}

impl Resolved {
    fn new(
        file: Loaded,
        env: toml::Table,
        project: Option<toml::Table>,
    ) -> Result<Self, ConfigError> {
        let mut merged = file.table.clone();
        let mut mask_info = None;
        for info in catalog() {
            if info.path == MASK_SECRETS_KEY {
                mask_info = Some(info);
                continue;
            }
            // 按键整体覆盖：项目层盖过全局文件，环境变量再盖过项目层。
            if let Some(value) = project.as_ref().and_then(|table| lookup(table, info)) {
                apply_set(&mut merged, info, value.clone());
            }
            if let Some(value) = lookup(&env, info) {
                apply_set(&mut merged, info, value.clone());
            }
        }
        // 遮挡模式在项目层只能收紧：本机层面的值与项目层的值取“或”。
        let local_mask = match (
            mask_info.and_then(|info| lookup(&env, info)),
            mask_info.filter(|info| file.is_set(info)),
        ) {
            (Some(value), _) => (value.as_bool() == Some(true), ConfigSource::Environment),
            (None, Some(_)) => (file.config.display.mask_secrets, ConfigSource::Global),
            (None, None) => (false, ConfigSource::Default),
        };
        let project_mask = mask_info
            .and_then(|info| project.as_ref().and_then(|table| lookup(table, info)))
            .and_then(toml::Value::as_bool)
            == Some(true);
        if let Some(info) = mask_info {
            apply_set(
                &mut merged,
                info,
                toml::Value::Boolean(local_mask.0 || project_mask),
            );
        }
        let mut config = validate(&file.path, &merged)?;
        config.pipeline.llm_auto &= file.config.pipeline.llm_auto;
        Ok(Self {
            file,
            env,
            project,
            config,
            local_mask,
            min_level_env: false,
        })
    }

    /// 环境里有不生效的 `CLAIRMAP_SANDBOX_MIN_LEVEL` 时给用户的提醒（规范 sandbox.md 第 5.5 节：不认它的值，照常按全局文件执行，
    /// 并提示）；没有这个变量为 `None`。文字写明它不生效、最低等级只能在全局配置文件里设置、现在生效的等级与来源，**不含变量的值**。
    ///
    /// 由调用方放进引擎的一次性提示队列：`config get/list/set/unset` 涉及这个键时给一次；消费运行（解析）开始时给一次。
    pub(crate) fn min_level_env_notice(&self) -> Option<String> {
        if !self.min_level_env {
            return None;
        }
        let info = find_key(MIN_LEVEL_KEY).ok()?;
        let level = effective(&self.config, info);
        let from = match self.source(info) {
            ConfigSource::Global => "来自全局配置文件",
            _ => "缺省值",
        };
        Some(min_level_env_text(level.as_str().unwrap_or("L1"), from))
    }

    /// 一个键的生效值来自哪一层。
    pub(crate) fn source(&self, info: &KeyInfo) -> ConfigSource {
        let in_project = || {
            self.project
                .as_ref()
                .is_some_and(|table| lookup(table, info).is_some())
        };
        if info.path == MASK_SECRETS_KEY {
            // 两者都为 true 时报告本机那一层；项目层的 false 等于没有设置。
            return if !self.local_mask.0 && self.config.display.mask_secrets {
                ConfigSource::Project
            } else {
                self.local_mask.1
            };
        }
        if info.path == LLM_AUTO_KEY {
            if self.file.config.pipeline.llm_auto && !self.config.pipeline.llm_auto {
                return ConfigSource::Project;
            }
            return if self.file.is_set(info) {
                ConfigSource::Global
            } else {
                ConfigSource::Default
            };
        }
        if lookup(&self.env, info).is_some() {
            ConfigSource::Environment
        } else if in_project() {
            ConfigSource::Project
        } else if self.file.is_set(info) {
            ConfigSource::Global
        } else {
            ConfigSource::Default
        }
    }

    /// 项目层里一个键的值（JSON 形态）；没有项目层或没有设置为 `None`。
    pub(crate) fn project_value(&self, info: &KeyInfo) -> Option<Value> {
        self.project
            .as_ref()
            .and_then(|table| layer_value(table, info))
    }

    /// 一个键的命令输出形态。
    pub(crate) fn entry(&self, info: &KeyInfo) -> ConfigEntry {
        let (value_type, choices) = match &info.kind {
            Kind::Boolean => (ConfigValueType::Boolean, Vec::new()),
            Kind::Integer { .. } => (ConfigValueType::Integer, Vec::new()),
            Kind::Text => (ConfigValueType::Text, Vec::new()),
            Kind::TextList => (ConfigValueType::TextList, Vec::new()),
            Kind::Choice(choices) => (ConfigValueType::Choice, choices.clone()),
        };
        ConfigEntry {
            key: info.path.clone(),
            value: effective(&self.config, info),
            source: self.source(info),
            env_var: info.env_var(),
            is_set: self.file.is_set(info),
            value_type,
            choices,
            description: info.description.clone(),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 修改
// ---------------------------------------------------------------------------------------------

fn invalid(info: &KeyInfo, reason: impl Into<String>) -> ConfigError {
    ConfigError::InvalidValue {
        key: info.path.clone(),
        reason: reason.into(),
    }
}

/// 按键的类型解释命令行文本。
pub(crate) fn parse_value(info: &KeyInfo, text: &str) -> Result<toml::Value, ConfigError> {
    match &info.kind {
        Kind::Boolean => match text.trim() {
            "true" => Ok(toml::Value::Boolean(true)),
            "false" => Ok(toml::Value::Boolean(false)),
            _ => Err(invalid(info, "应为 true 或 false")),
        },
        Kind::Integer { min, max } => {
            let number: u64 = text
                .trim()
                .parse()
                .map_err(|_| invalid(info, "应为非负整数"))?;
            if number < *min || number > *max {
                return Err(invalid(
                    info,
                    if *min == 0 {
                        format!("不能超过 {max}")
                    } else {
                        format!("应在 {min} 到 {max} 之间")
                    },
                ));
            }
            let value = i64::try_from(number).map_err(|_| invalid(info, "数值太大"))?;
            Ok(toml::Value::Integer(value))
        }
        Kind::Text => {
            let value = text.trim();
            if value.is_empty() {
                return Err(invalid(info, "不能为空；要恢复缺省值请用 config unset"));
            }
            Ok(toml::Value::String(value.to_string()))
        }
        Kind::Choice(choices) => {
            let value = text.trim();
            if choices.iter().any(|choice| choice == value) {
                Ok(toml::Value::String(value.to_string()))
            } else {
                Err(invalid(info, format!("可选值：{}", choices.join("、"))))
            }
        }
        Kind::TextList => {
            let parsed = format!("value = {}", text.trim())
                .parse::<toml::Table>()
                .map_err(|_| invalid(info, "应为 TOML 字符串数组，如 [\"*.tmp\", \"~$*\"]"))?;
            match parsed.get("value") {
                Some(value @ toml::Value::Array(items))
                    if items.iter().all(toml::Value::is_str) =>
                {
                    Ok(value.clone())
                }
                _ => Err(invalid(
                    info,
                    "应为 TOML 字符串数组，如 [\"*.tmp\", \"~$*\"]",
                )),
            }
        }
    }
}

/// 在表里设置一个键的值；返回表是否发生了变化。
pub(crate) fn apply_set(table: &mut toml::Table, info: &KeyInfo, value: toml::Value) -> bool {
    let segments: Vec<&str> = info.segments().collect();
    let Some((last, parents)) = segments.split_last() else {
        return false;
    };
    let mut current = table;
    for segment in parents {
        let slot = current
            .entry((*segment).to_string())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        // 校验过的表里这个位置只可能是表；万一不是，用空表替换，由后面的整体校验兜底。
        if !slot.is_table() {
            *slot = toml::Value::Table(toml::Table::new());
        }
        let toml::Value::Table(inner) = slot else {
            return false;
        };
        current = inner;
    }
    if current.get(*last) == Some(&value) {
        return false;
    }
    current.insert((*last).to_string(), value);
    true
}

fn prune(table: &mut toml::Table, segments: &[&str]) -> bool {
    let Some((first, rest)) = segments.split_first() else {
        return false;
    };
    if rest.is_empty() {
        return table.remove(*first).is_some();
    }
    let Some(toml::Value::Table(inner)) = table.get_mut(*first) else {
        return false;
    };
    let removed = prune(inner, rest);
    if inner.is_empty() {
        table.remove(*first);
    }
    removed
}

/// 从表里删除一个键（并清掉因此变空的上级表）；返回表是否发生了变化。
pub(crate) fn apply_unset(table: &mut toml::Table, info: &KeyInfo) -> bool {
    let segments: Vec<&str> = info.segments().collect();
    prune(table, &segments)
}

/// 表序列化成文件内容。
pub(crate) fn render(table: &toml::Table) -> String {
    format!("{HEADER}{table}")
}

/// 已经写好、还没有替换到位的新文件：同目录的临时文件，内容已 `sync`。
///
/// 配置修改“先审计后出效果”（RUN-04）：先在审计事务里准备好新文件（出错就回滚，目标文件原样不动），
/// 事件提交之后才用 [`Staged::commit`] 改名替换。没有走到 `commit` 就离开作用域（含错误与 panic）时，临时文件被删除。
pub(crate) struct Staged {
    temp: PathBuf,
    target: PathBuf,
    done: bool,
}

impl Staged {
    /// 用准备好的内容原子地替换目标文件：改名覆盖，读到的要么是旧文件要么是完整的新文件。
    pub(crate) fn commit(self) -> io::Result<()> {
        #[cfg(test)]
        test_hooks::before_commit()?;
        self.replace()
    }

    fn replace(mut self) -> io::Result<()> {
        let result = fs::rename(&self.temp, &self.target);
        self.done = result.is_ok();
        if self.done {
            crate::infra::crypto::keystore::sync_parent_dir(&self.target);
        }
        result
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if !self.done {
            let _ = fs::remove_file(&self.temp);
        }
    }
}

/// 把内容写进目标文件旁边的临时文件并 `sync`，但**不替换**目标（见 [`Staged`]）。
pub(crate) fn stage(path: &Path, bytes: &[u8]) -> io::Result<Staged> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let name = path.file_name().map_or_else(
        || CONFIG_FILE.to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let temp = dir.join(format!(".{name}.{}.{stamp}.tmp", std::process::id()));
    let written = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(Staged {
        temp,
        target: path.to_path_buf(),
        done: false,
    })
}

/// 原子写入：同目录的临时文件写完并 `sync`，再改名覆盖。
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    stage(path, bytes)?.replace()
}

/// 测试挂钩：在配置文件被替换之前运行一次，可以观察“此刻事件是否已经提交、目标文件是否还是旧的”，或返回错误模拟替换失败。
/// 每个线程各一个，所以并行的测试互不干扰。
#[cfg(test)]
pub(crate) mod test_hooks {
    use std::cell::RefCell;
    use std::io;

    type Hook = Box<dyn FnOnce() -> io::Result<()>>;

    thread_local! {
        static BEFORE_COMMIT: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    /// 安装下一次 [`Staged::commit`](super::Staged::commit) 之前运行的挂钩；返回 `Err` 时那次替换失败。
    pub(crate) fn on_next_commit(hook: impl FnOnce() -> io::Result<()> + 'static) {
        BEFORE_COMMIT.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    pub(super) fn before_commit() -> io::Result<()> {
        match BEFORE_COMMIT.with(|slot| slot.borrow_mut().take()) {
            Some(hook) => hook(),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn key(path: &str) -> &'static KeyInfo {
        find_key(path).expect("键存在")
    }

    /// 在临时目录里写一份全局配置文件（`None` 表示没有文件）。
    fn data_dir_with(text: Option<&str>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("临时目录");
        if let Some(text) = text {
            fs::write(dir.path().join(CONFIG_FILE), text).expect("写配置文件");
        }
        dir
    }

    fn stored(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect()
    }

    #[test]
    fn arc_013_env_var_names_are_unique_and_never_collide_with_the_directory_variables() {
        let names: Vec<String> = catalog().iter().filter_map(KeyInfo::env_var).collect();
        assert_eq!(
            names.len(),
            catalog().len() - RESERVED_KEYS.len() - GLOBAL_FILE_ONLY_KEYS.len() - 1,
            "保留键、只认全局文件的键与自动模型设置没有变量"
        );
        let unique: BTreeSet<&String> = names.iter().collect();
        assert_eq!(unique.len(), names.len(), "各键的变量名互不相同：{names:?}");
        for name in &names {
            assert!(
                name != KEY_DIR_ENV && name != DATA_DIR_ENV,
                "{name} 与目录变量相撞"
            );
            assert!(name.starts_with(ENV_PREFIX), "{name}");
            assert!(
                name.chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'),
                "{name}"
            );
        }
        assert_eq!(
            key("import.on_duplicate").env_var().as_deref(),
            Some("CLAIRMAP_IMPORT_ON_DUPLICATE")
        );
        assert_eq!(
            key("display.mask_secrets").env_var().as_deref(),
            Some("CLAIRMAP_DISPLAY_MASK_SECRETS")
        );
        assert!(key("data_dir").env_var().is_none() && key("key_dir").env_var().is_none());
        assert!(key("sandbox.min_level").env_var().is_none(), "只认全局文件");
        assert!(
            key(LLM_AUTO_KEY).env_var().is_none(),
            "自动模型不由环境变量打开"
        );
        let known = known_env_vars();
        assert!(
            known.contains(&KEY_DIR_ENV.to_string()) && known.contains(&DATA_DIR_ENV.to_string())
        );
        assert_eq!(known.len(), names.len() + 2);
    }

    #[test]
    fn arc_013_the_env_layer_parses_values_like_config_set() {
        let env = EnvSource::fixed([
            ("CLAIRMAP_IMPORT_ON_DUPLICATE", "remind"),
            ("CLAIRMAP_IMPORT_EXCLUDE", r#"["*.tmp", "~$*"]"#),
            ("CLAIRMAP_SANDBOX_WORKERS", " 3 "),
            ("CLAIRMAP_DISPLAY_MASK_SECRETS", "true"),
            // 目录变量与不认识的变量不属于这一层。
            ("CLAIRMAP_DATA_DIR", "D:/elsewhere"),
            ("CLAIRMAP_IMPORT_ON_DUPLICATES", "anything"),
            ("PATH", "x"),
        ]);
        let table = env_layer(&env).expect("合规");
        assert_eq!(
            lookup(&table, key("import.on_duplicate")),
            Some(&toml::Value::String("remind".into()))
        );
        assert_eq!(
            lookup(&table, key("import.exclude")),
            Some(&toml::Value::Array(vec!["*.tmp".into(), "~$*".into()]))
        );
        assert_eq!(
            lookup(&table, key("sandbox.workers")),
            Some(&toml::Value::Integer(3))
        );
        assert!(
            lookup(&table, key("data_dir")).is_none(),
            "保留键不走这一层"
        );
        assert_eq!(
            env.clairmap_names(),
            [
                "CLAIRMAP_DATA_DIR",
                "CLAIRMAP_DISPLAY_MASK_SECRETS",
                "CLAIRMAP_IMPORT_EXCLUDE",
                "CLAIRMAP_IMPORT_ON_DUPLICATE",
                "CLAIRMAP_IMPORT_ON_DUPLICATES",
                "CLAIRMAP_SANDBOX_WORKERS",
            ]
        );
        assert!(env_layer(&EnvSource::fixed([])).expect("空").is_empty());
    }

    /// 适配层测试用的隔离环境（`Engine::without_clairmap_env`）：去掉全部 `CLAIRMAP_` 开头的变量（大小写混写、全小写的也算，
    /// Windows 上它们同样生效），配置的环境变量层因此为空；其余变量（平台默认目录用到的）原样保留。
    #[test]
    fn arc_013_the_isolated_environment_drops_every_clairmap_variable_and_keeps_the_rest() {
        let env = EnvSource::without_clairmap(
            [
                ("CLAIRMAP_IMPORT_ON_DUPLICATE", "remind"),
                ("clairmap_import_skip_hidden", "true"),
                ("Clairmap_Log_Level", "not-a-level"),
                ("CLAIRMAP_KEY_DIR", "/elsewhere/keys"),
                ("CLAIRMAP_DATA_DIR", "/elsewhere/data"),
                ("LOCALAPPDATA", r"C:\Users\u\AppData\Local"),
                ("HOME", "/home/u"),
                ("CLAIRMAPISH", "kept"),
            ]
            .map(|(name, value)| (OsString::from(name), OsString::from(value))),
        );
        assert!(
            env.clairmap_names().is_empty(),
            "{:?}",
            env.clairmap_names()
        );
        for name in [
            "CLAIRMAP_IMPORT_ON_DUPLICATE",
            "CLAIRMAP_IMPORT_SKIP_HIDDEN",
            "clairmap_import_skip_hidden",
            "CLAIRMAP_LOG_LEVEL",
            "CLAIRMAP_KEY_DIR",
            "CLAIRMAP_DATA_DIR",
        ] {
            assert!(env.get(name).is_none(), "{name}");
        }
        assert!(env_layer(&env).expect("没有配置变量").is_empty());
        assert_eq!(
            env.get("LOCALAPPDATA"),
            Some(OsString::from(r"C:\Users\u\AppData\Local"))
        );
        assert_eq!(env.get("HOME"), Some(OsString::from("/home/u")));
        assert_eq!(env.get("CLAIRMAPISH"), Some(OsString::from("kept")));
    }

    #[test]
    fn arc_013_empty_or_invalid_environment_values_are_errors_that_never_echo_the_value() {
        for (var, value, key_path) in [
            ("CLAIRMAP_IMPORT_ON_DUPLICATE", "", "import.on_duplicate"),
            ("CLAIRMAP_IMPORT_ON_DUPLICATE", "   ", "import.on_duplicate"),
            (
                "CLAIRMAP_IMPORT_ON_DUPLICATE",
                "zzleak-skip",
                "import.on_duplicate",
            ),
            ("CLAIRMAP_SANDBOX_WORKERS", "zzleak-many", "sandbox.workers"),
            ("CLAIRMAP_SANDBOX_WORKERS", "99999999999", "sandbox.workers"),
            ("CLAIRMAP_IMPORT_EXCLUDE", "zzleak-*.tmp", "import.exclude"),
            (
                "CLAIRMAP_DISPLAY_MASK_SECRETS",
                "zzleak-yes",
                "display.mask_secrets",
            ),
            (
                "CLAIRMAP_DISPLAY_MASK_SECRETS",
                "TRUE",
                "display.mask_secrets",
            ),
        ] {
            let error = env_layer(&EnvSource::fixed([(var, value)])).expect_err(var);
            assert_eq!(error.error_class(), "config_invalid_env", "{var}");
            let text = error.to_string();
            assert!(text.contains(var) && text.contains(key_path), "{text}");
            assert!(!text.contains("zzleak"), "不回显值：{text}");
            if !value.trim().is_empty() {
                assert!(!text.contains(value.trim()), "不回显值：{text}");
            }
        }
        // 不是 Unicode 的值。
        #[cfg(windows)]
        let raw = {
            use std::os::windows::ffi::OsStringExt;
            OsString::from_wide(&[0xD800])
        };
        #[cfg(unix)]
        let raw = {
            use std::os::unix::ffi::OsStringExt;
            OsString::from_vec(vec![0xff, 0xfe])
        };
        let env = EnvSource::Fixed(BTreeMap::from([("CLAIRMAP_LOG_LEVEL".to_string(), raw)]));
        let error = env_layer(&env).expect_err("不是 Unicode");
        assert!(error.to_string().contains("CLAIRMAP_LOG_LEVEL"), "{error}");
    }

    #[test]
    fn arc_013_layers_override_whole_keys_in_order_default_global_project_environment() {
        let dir = data_dir_with(Some(
            "[import]\nexclude = [\"global\"]\non_duplicate = \"remind\"\n[sandbox]\nworkers = 2\n",
        ));
        let project = stored(&[
            ("import.exclude", r#"["project"]"#),
            ("import.skip_hidden", "true"),
        ]);
        let env = EnvSource::fixed([("CLAIRMAP_IMPORT_EXCLUDE", r#"["env"]"#)]);

        let all = resolve(dir.path(), &env, Some(&project)).expect("合成");
        assert_eq!(
            all.config.import.exclude,
            ["env"],
            "列表按键整体覆盖，不合并"
        );
        assert_eq!(all.source(key("import.exclude")), ConfigSource::Environment);
        assert!(all.config.import.skip_hidden);
        assert_eq!(all.source(key("import.skip_hidden")), ConfigSource::Project);
        assert_eq!(
            all.config.import.on_duplicate,
            clairmap_contracts::ingest::DuplicatePolicy::Remind
        );
        assert_eq!(all.source(key("import.on_duplicate")), ConfigSource::Global);
        assert_eq!(all.config.sandbox.workers, 2);
        assert_eq!(all.source(key("import.max_files")), ConfigSource::Default);
        assert_eq!(
            all.project_value(key("import.exclude")),
            Some(serde_json::json!(["project"]))
        );
        let entry = all.entry(key("import.exclude"));
        assert_eq!(entry.value, serde_json::json!(["env"]));
        assert_eq!(entry.env_var.as_deref(), Some("CLAIRMAP_IMPORT_EXCLUDE"));
        assert!(entry.is_set, "is_set 只说全局文件里有没有");

        let no_env = resolve(dir.path(), &EnvSource::fixed([]), Some(&project)).expect("合成");
        assert_eq!(no_env.config.import.exclude, ["project"]);
        assert_eq!(no_env.source(key("import.exclude")), ConfigSource::Project);

        let local = resolve(dir.path(), &env, None).expect("本机层面");
        assert_eq!(local.config.import.exclude, ["env"]);
        assert!(!local.config.import.skip_hidden, "不给项目就没有项目层");
        assert!(local.project_value(key("import.exclude")).is_none());

        let nothing =
            resolve(&dir.path().join("missing"), &EnvSource::fixed([]), None).expect("没有文件");
        assert_eq!(nothing.config, Config::default());
        assert!(
            catalog()
                .iter()
                .all(|info| nothing.source(info) == ConfigSource::Default)
        );
    }

    #[test]
    fn sec_012_the_project_layer_can_only_tighten_the_mask_mode() {
        // （全局文件，环境变量，项目层）→（生效值，来源层）
        let cases = [
            (None, None, None, false, ConfigSource::Default),
            (None, None, Some("true"), true, ConfigSource::Project),
            (None, None, Some("false"), false, ConfigSource::Default),
            (Some(true), None, Some("false"), true, ConfigSource::Global),
            (Some(true), None, Some("true"), true, ConfigSource::Global),
            (Some(false), None, Some("true"), true, ConfigSource::Project),
            (
                Some(false),
                None,
                Some("false"),
                false,
                ConfigSource::Global,
            ),
            (
                None,
                Some("true"),
                Some("false"),
                true,
                ConfigSource::Environment,
            ),
            (
                Some(true),
                Some("false"),
                Some("true"),
                true,
                ConfigSource::Project,
            ),
            (
                Some(true),
                Some("false"),
                None,
                false,
                ConfigSource::Environment,
            ),
            (
                Some(true),
                Some("false"),
                Some("false"),
                false,
                ConfigSource::Environment,
            ),
        ];
        for (file, env, project, expected, source) in cases {
            let dir = data_dir_with(
                file.map(|on| format!("[display]\nmask_secrets = {on}\n"))
                    .as_deref(),
            );
            let env = EnvSource::fixed(env.map(|value| ("CLAIRMAP_DISPLAY_MASK_SECRETS", value)));
            let project: Vec<(String, String)> = project
                .map(|value| stored(&[("display.mask_secrets", value)]))
                .unwrap_or_default();
            let resolved = resolve(dir.path(), &env, Some(&project)).expect("合成");
            let case = format!("{file:?} {env:?} {project:?}");
            assert_eq!(resolved.config.display.mask_secrets, expected, "{case}");
            assert_eq!(resolved.source(key(MASK_SECRETS_KEY)), source, "{case}");
            let entry = resolved.entry(key(MASK_SECRETS_KEY));
            assert_eq!(entry.value, serde_json::json!(expected), "{case}");
        }
    }

    #[test]
    fn arc_013_only_the_documented_keys_are_allowed_in_the_project_layer() {
        let allowed: Vec<&str> = catalog()
            .iter()
            .filter(|info| info.project_allowed())
            .map(|info| info.path.as_str())
            .collect();
        assert_eq!(
            allowed,
            [
                "display.mask_secrets",
                "extract.doc_timeout_secs",
                "extract.max_mentions_per_doc",
                "extract.yara_max_mb",
                "import.allow_extensions",
                "import.deny_extensions",
                "import.exclude",
                "import.max_file_size_mb",
                "import.on_duplicate",
                "import.skip_hidden",
                "parse.confirm_minutes",
                "parse.on_long_tree",
                LLM_AUTO_KEY,
            ]
        );
        for info in catalog() {
            let checked = check_project_key(info);
            assert_eq!(checked.is_ok(), info.project_allowed(), "{}", info.path);
            if let Err(error) = checked {
                assert_eq!(error.error_class(), "config_not_project_key");
                assert!(error.to_string().contains(&info.path), "{error}");
            }
        }
        assert!(
            check_project_key(key("data_dir"))
                .expect_err("保留键")
                .to_string()
                .contains("命令行参数或环境变量")
        );
        assert!(
            check_project_key(key("sandbox.workers"))
                .expect_err("沙箱")
                .to_string()
                .contains("本机的安全与资源设置")
        );
        assert!(
            check_project_key(key("sandbox.min_level"))
                .expect_err("只认全局文件")
                .to_string()
                .contains("只能在全局配置文件里设置")
        );
    }

    #[test]
    fn arc_013_project_values_round_trip_and_unreadable_ones_are_reported() {
        for (path, text) in [
            ("display.mask_secrets", "true"),
            ("import.on_duplicate", "remind"),
            ("import.exclude", r#"["*.tmp", "a\"b"]"#),
            ("import.max_file_size_mb", "512"),
            ("import.skip_hidden", "false"),
        ] {
            let info = key(path);
            let value = parse_value(info, text).expect(path);
            let saved = value_text(&value);
            assert_eq!(parse_value(info, &saved).expect("读回"), value, "{path}");
            let table = project_layer(&stored(&[(path, &saved)])).expect(path);
            assert_eq!(lookup(&table, info), Some(&value));
        }
        assert_eq!(value_text(&toml::Value::String("remind".into())), "remind");
        for (path, text) in [
            ("sandbox.workers", "2"),
            ("no.such.key", "1"),
            ("import.on_duplicate", "skip"),
        ] {
            let error = project_layer(&stored(&[(path, text)])).expect_err(path);
            assert_eq!(error.error_class(), "config_bad_project_value");
            assert!(error.to_string().contains(path), "{error}");
        }
    }

    #[test]
    fn arc_013_apply_set_and_unset_edit_nested_tables_and_prune_empty_ones() {
        let mut table = toml::Table::new();
        assert!(apply_set(
            &mut table,
            key("display.mask_secrets"),
            toml::Value::Boolean(true)
        ));
        assert!(apply_set(
            &mut table,
            key("sandbox.workers"),
            toml::Value::Integer(2)
        ));
        assert!(
            !apply_set(&mut table, key("sandbox.workers"), toml::Value::Integer(2)),
            "值相同：没有变化"
        );
        assert!(apply_set(
            &mut table,
            key("sandbox.workers"),
            toml::Value::Integer(3)
        ));
        assert_eq!(
            lookup(&table, key("sandbox.workers")),
            Some(&toml::Value::Integer(3))
        );
        // 删除最后一个键时，变空的上级表一并删除。
        assert!(apply_unset(&mut table, key("sandbox.workers")));
        assert!(!table.contains_key("sandbox"));
        assert!(
            !apply_unset(&mut table, key("sandbox.workers")),
            "已经没有了"
        );
        assert!(!apply_unset(&mut table, key("ocr.enabled")), "从没设置过");
        assert!(table.contains_key("display"));
        // 校验过的表之外的残留（某一级不是表）被覆盖成表，由后面的整体校验兜底。
        let mut odd = toml::Table::new();
        odd.insert("display".into(), toml::Value::Boolean(true));
        assert!(apply_set(
            &mut odd,
            key("display.mask_secrets"),
            toml::Value::Boolean(true)
        ));
        assert!(validate(Path::new("config.toml"), &odd).is_ok());
    }

    #[test]
    fn arc_013_render_round_trips_and_validates_back_into_the_contract() {
        let mut table = toml::Table::new();
        apply_set(
            &mut table,
            key("log.level"),
            toml::Value::String("trace".into()),
        );
        apply_set(
            &mut table,
            key("import.exclude"),
            toml::Value::Array(vec![toml::Value::String("a\"b".into())]),
        );
        apply_set(&mut table, key("ocr.enabled"), toml::Value::Boolean(false));
        let text = render(&table);
        assert!(text.starts_with("# clairmap 全局配置"));
        let parsed: toml::Table = text.parse().expect("渲染结果是合法的 TOML");
        assert_eq!(parsed, table);
        let config = validate(Path::new("config.toml"), &parsed).expect("符合 Config");
        assert!(!config.ocr.enabled);
        assert_eq!(config.import.exclude, ["a\"b"]);
        assert_eq!(render(&table), text, "输出是确定的");
    }

    #[test]
    fn arc_013_validate_reports_unknown_fields_and_wrong_types_with_the_file_path() {
        let path = Path::new("D:/data/config.toml");
        let unknown: toml::Table = "[ocr]\nenable = true\n".parse().expect("TOML");
        let error = validate(path, &unknown).expect_err("未知字段");
        let text = error.to_string();
        assert!(
            text.contains("config.toml") && text.contains("enable"),
            "{text}"
        );
        let wrong: toml::Table = "[sandbox]\nworkers = \"many\"\n".parse().expect("TOML");
        assert!(validate(path, &wrong).is_err());
        let level: toml::Table = "[sandbox]\nmin_level = \"L9\"\n".parse().expect("TOML");
        assert!(validate(path, &level).is_err());
    }

    #[test]
    fn arc_013_write_atomic_replaces_the_file_and_leaves_no_temporary_files() {
        let dir = tempfile::tempdir().expect("临时目录");
        let path = dir.path().join(CONFIG_FILE);
        write_atomic(&path, b"first").expect("第一次写");
        write_atomic(&path, b"second, longer").expect("覆盖");
        assert_eq!(fs::read(&path).expect("读"), b"second, longer");
        let names: Vec<String> = fs::read_dir(dir.path())
            .expect("读目录")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, [CONFIG_FILE]);
        // 目标目录不存在：失败，不留临时文件。
        let missing = dir.path().join("nope").join(CONFIG_FILE);
        assert!(write_atomic(&missing, b"x").is_err());
    }

    #[test]
    fn log_003_a_staged_file_changes_nothing_until_it_is_committed() {
        let dir = tempfile::tempdir().expect("临时目录");
        let path = dir.path().join(CONFIG_FILE);
        write_atomic(&path, b"original").expect("写");
        let names = || -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(dir.path())
                .expect("读目录")
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };

        // 准备好了但没有提交：目标原样，旁边有一个临时文件；放弃（离开作用域）后临时文件也没了。
        let staged = stage(&path, b"new").expect("准备");
        assert_eq!(fs::read(&path).expect("读"), b"original");
        assert_eq!(names().len(), 2, "{:?}", names());
        drop(staged);
        assert_eq!(fs::read(&path).expect("读"), b"original");
        assert_eq!(names(), [CONFIG_FILE]);

        // 提交：目标换成新内容，不留临时文件。
        stage(&path, b"new").expect("准备").commit().expect("提交");
        assert_eq!(fs::read(&path).expect("读"), b"new");
        assert_eq!(names(), [CONFIG_FILE]);

        // 提交失败（目标是一个目录，改名覆盖不了）：报错，临时文件被清理，目标不受影响。
        let blocked = dir.path().join("blocked");
        fs::create_dir(&blocked).expect("建目录");
        let staged = stage(&blocked, b"x").expect("准备");
        assert!(staged.commit().is_err());
        assert!(blocked.is_dir());
        assert_eq!(names(), ["blocked", CONFIG_FILE]);
    }

    #[test]
    fn arc_013_find_key_distinguishes_sections_typos_and_unknown_names() {
        assert_eq!(key("ocr.enabled").path, "ocr.enabled");
        assert!(key("data_dir").is_reserved() && key("key_dir").is_reserved());
        assert!(!key("ocr.enabled").is_reserved());
        match find_key("ocr.enable") {
            Err(ConfigError::UnknownKey { suggestion, .. }) => {
                assert_eq!(suggestion.as_deref(), Some("ocr.enabled"));
            }
            other => panic!("应报未知键：{other:?}"),
        }
        match find_key("sandbox") {
            Err(ConfigError::NotALeaf { children, .. }) => {
                assert_eq!(
                    children,
                    [
                        "sandbox.max_output_mb",
                        "sandbox.memory_mb",
                        "sandbox.min_level",
                        "sandbox.timeout_secs",
                        "sandbox.workers",
                    ]
                );
            }
            other => panic!("应报是一组配置：{other:?}"),
        }
        match find_key("completely.unrelated.thing") {
            Err(ConfigError::UnknownKey { suggestion, .. }) => assert!(suggestion.is_none()),
            other => panic!("应报未知键：{other:?}"),
        }
        match find_key("import") {
            Err(ConfigError::NotALeaf { children, .. }) => assert_eq!(
                children,
                [
                    "import.allow_extensions",
                    "import.deny_extensions",
                    "import.exclude",
                    "import.io_threads",
                    "import.max_file_size_mb",
                    "import.max_files",
                    "import.on_duplicate",
                    "import.skip_hidden",
                ]
            ),
            other => panic!("应报是一组配置：{other:?}"),
        }
        match find_key("import.workers") {
            Err(ConfigError::UnknownKey { suggestion, .. }) => {
                assert!(
                    suggestion.as_deref() != Some("sandbox.workers"),
                    "io_threads 不叫 workers，免得与 sandbox.workers 混淆"
                );
            }
            other => panic!("应报未知键：{other:?}"),
        }
        assert!(find_key("").is_err());
        assert_eq!(distance("kitten", "sitting"), 3);
        assert_eq!(distance("", "abc"), 3);
    }

    #[test]
    fn arc_013_parse_value_follows_the_key_type() {
        assert_eq!(
            parse_value(key("sandbox.workers"), "8").expect("整数"),
            toml::Value::Integer(8)
        );
        assert!(parse_value(key("sandbox.workers"), "08x").is_err());
        assert_eq!(
            parse_value(key("sandbox.min_level"), "L1").expect("枚举"),
            toml::Value::String("L1".into())
        );
        assert_eq!(
            parse_value(key("import.exclude"), "[]").expect("空列表"),
            toml::Value::Array(Vec::new())
        );
        assert!(parse_value(key("import.exclude"), "[\"a\",").is_err());
        assert!(parse_value(key("key_dir"), "   ").is_err());
        assert_eq!(
            parse_value(key("key_dir"), " D:/keys ").expect("文本"),
            toml::Value::String("D:/keys".into())
        );
    }

    /// 沙箱的四个数值键（规范 sandbox.md 第 6.1 节）：范围与缺省取自契约常量；越界在 `config set` 的解释与环境变量层都被拒绝，
    /// 错误不回显值；只在本机层面生效（缺省 → 全局文件 → 环境变量），不进项目层。
    #[test]
    fn sbx_005_sandbox_resource_keys_have_contract_ranges_defaults_and_local_layers() {
        use clairmap_contracts::config::{IntRange, SandboxConfig};

        let keys: [(&str, IntRange); 4] = [
            ("sandbox.workers", SandboxConfig::WORKERS),
            ("sandbox.memory_mb", SandboxConfig::MEMORY_MB),
            ("sandbox.timeout_secs", SandboxConfig::TIMEOUT_SECS),
            ("sandbox.max_output_mb", SandboxConfig::MAX_OUTPUT_MB),
        ];
        let defaults = Config::default();
        for (path, range) in keys {
            let info = key(path);
            assert_eq!(
                info.kind,
                Kind::Integer {
                    min: u64::from(range.min),
                    max: u64::from(range.max),
                },
                "{path}"
            );
            assert_eq!(
                effective(&defaults, info),
                serde_json::json!(range.default),
                "{path} 的缺省值"
            );
            for inside in [range.min, range.default, range.max] {
                assert_eq!(
                    parse_value(info, &inside.to_string()).expect(path),
                    toml::Value::Integer(i64::from(inside)),
                    "{path}"
                );
            }
            let mut outside = vec![u64::from(range.max) + 1, 4_294_967_296];
            if range.min > 0 {
                outside.push(u64::from(range.min) - 1);
            }
            for value in outside {
                let error = parse_value(info, &value.to_string()).expect_err(path);
                assert_eq!(error.error_class(), "config_invalid_value", "{path}");
                // 环境变量层同样拒绝，且错误信息不回显值。
                let var = info.env_var().expect("本机层面的键有环境变量");
                let text = value.to_string();
                let error =
                    env_layer(&EnvSource::fixed([(var.as_str(), text.as_str())])).expect_err(path);
                assert_eq!(error.error_class(), "config_invalid_env", "{path}");
                // 错误里写的是范围（如“应在 5 到 14400 之间”）；值恰好是范围文字的一部分时（如 4）无从判断，跳过。
                if !format!("{} {}", range.min, range.max).contains(&text) {
                    assert!(!error.to_string().contains(&text), "{error}");
                }
            }
            assert!(!info.project_allowed(), "{path} 不进项目层");
            assert!(check_project_key(info).is_err(), "{path}");
            let error = project_layer(&stored(&[(path, &range.default.to_string())]))
                .expect_err("项目层的值读不回来");
            assert_eq!(error.error_class(), "config_bad_project_value");
        }

        // 缺省 → 全局文件 → 环境变量：后面的层按键整体覆盖。
        let dir = data_dir_with(Some(
            "[sandbox]\nmemory_mb = 4096\ntimeout_secs = 600\nmax_output_mb = 16\n",
        ));
        let env = EnvSource::fixed([("CLAIRMAP_SANDBOX_MEMORY_MB", "1024")]);
        let resolved = resolve(dir.path(), &env, None).expect("合成");
        assert_eq!(resolved.config.sandbox.memory_mb, 1024);
        assert_eq!(
            resolved.source(key("sandbox.memory_mb")),
            ConfigSource::Environment
        );
        assert_eq!(resolved.config.sandbox.timeout_secs, 600);
        assert_eq!(
            resolved.source(key("sandbox.timeout_secs")),
            ConfigSource::Global
        );
        assert_eq!(resolved.config.sandbox.max_output_mb, 16);
        assert_eq!(
            resolved.config.sandbox.workers,
            SandboxConfig::WORKERS.default
        );
        assert_eq!(
            resolved.source(key("sandbox.workers")),
            ConfigSource::Default
        );

        // 文件里写了越界的值：读取时按契约拒绝。
        let low: toml::Table = "[sandbox]\nmemory_mb = 255\n".parse().expect("TOML");
        assert!(validate(Path::new("config.toml"), &low).is_err());
        let high: toml::Table = "[sandbox]\ntimeout_secs = 14401\n".parse().expect("TOML");
        assert!(validate(Path::new("config.toml"), &high).is_err());
    }

    /// `sandbox.min_level` 只认全局文件（规范 sandbox.md 第 5.5 节）：缺省 L1；没有环境变量层，也不进项目层。
    /// 环境变量 `CLAIRMAP_SANDBOX_MIN_LEVEL` 不生效、不报错（提醒见下一个测试）。
    #[test]
    fn sbx_004_min_level_is_read_only_from_the_global_file() {
        use clairmap_contracts::config::SandboxLevel;

        let info = key("sandbox.min_level");
        assert!(info.is_global_file_only());
        assert!(info.env_var().is_none());
        assert!(!info.project_allowed());
        assert_eq!(
            effective(&Config::default(), info),
            serde_json::json!("L1"),
            "缺省 L1"
        );
        assert!(!is_known_env_var("CLAIRMAP_SANDBOX_MIN_LEVEL"));

        let env = EnvSource::fixed([("CLAIRMAP_SANDBOX_MIN_LEVEL", "L0")]);
        assert!(env_layer(&env).expect("不认它").is_empty());
        let empty = data_dir_with(None);
        let none = resolve(empty.path(), &env, None).expect("合成");
        assert_eq!(none.config.sandbox.min_level, SandboxLevel::L1);
        assert_eq!(none.source(info), ConfigSource::Default);

        let dir = data_dir_with(Some("[sandbox]\nmin_level = \"L2\"\n"));
        let filed = resolve(dir.path(), &env, None).expect("合成");
        assert_eq!(filed.config.sandbox.min_level, SandboxLevel::L2);
        assert_eq!(filed.source(info), ConfigSource::Global);
        assert!(filed.entry(info).env_var.is_none());
        // 环境变量的值不合规也不报错：它根本不被读取。
        let junk = EnvSource::fixed([("CLAIRMAP_SANDBOX_MIN_LEVEL", "zzleak")]);
        assert!(resolve(dir.path(), &junk, None).is_ok());

        assert!(project_layer(&stored(&[("sandbox.min_level", "L0")])).is_err());
        // 项目层的拒绝说明它只能在全局配置文件里设置。
        let refused = check_project_key(info).expect_err("不进项目层").to_string();
        assert!(
            refused.contains("只能在全局配置文件里设置") && refused.contains("config set"),
            "{refused}"
        );
    }

    /// 数据库内存保护的两个环境变量都不生效，也不当成拼错的变量。
    #[test]
    fn sec_007_both_memory_protection_variables_are_known_and_ignored() {
        for name in [HIGH_THROUGHPUT_ENV, DATABASE_MEMORY_PROTECTION_ENV] {
            assert_eq!(
                classify_env_var(name),
                EnvVarStatus::MemoryProtectionIgnored
            );
        }
    }

    /// 发现 `CLAIRMAP_SANDBOX_MIN_LEVEL`：不认它的值，按全局文件（或缺省）执行，并给一条专门的提醒；提醒不含变量的值。
    /// `doctor` 用 [`classify_env_var`] 把它与拼错的变量区分开。
    #[test]
    fn sbx_004_the_min_level_environment_variable_is_ignored_with_a_dedicated_reminder() {
        assert_eq!(
            classify_env_var("CLAIRMAP_SANDBOX_MIN_LEVEL"),
            EnvVarStatus::MinLevelIgnored
        );
        assert_eq!(
            classify_env_var("CLAIRMAP_SANDBOX_WORKERS"),
            EnvVarStatus::Effective
        );
        assert_eq!(
            classify_env_var("CLAIRMAP_DATA_DIR"),
            EnvVarStatus::Effective
        );
        assert_eq!(
            classify_env_var("CLAIRMAP_SANDBOX_MIN_LEVELS"),
            EnvVarStatus::Unknown
        );
        // 大小写规则与读取一致：Windows 上不区分，其他平台区分。
        assert_eq!(
            classify_env_var("Clairmap_Sandbox_Min_Level"),
            if cfg!(windows) {
                EnvVarStatus::MinLevelIgnored
            } else {
                EnvVarStatus::Unknown
            }
        );

        let none = EnvSource::fixed([("CLAIRMAP_SANDBOX_WORKERS", "2")]);
        assert!(!min_level_env_present(&none));
        let empty = data_dir_with(None);
        assert!(
            resolve(empty.path(), &none, None)
                .expect("合成")
                .min_level_env_notice()
                .is_none(),
            "没有这个变量时不提醒"
        );

        for value in ["zzleak-L0", "L0", ""] {
            let env = EnvSource::fixed([("CLAIRMAP_SANDBOX_MIN_LEVEL", value)]);
            assert!(min_level_env_present(&env), "无论取值（含空值）都算存在");
            let resolved = resolve(empty.path(), &env, None).expect("不报错");
            assert_eq!(
                resolved.config.sandbox.min_level,
                clairmap_contracts::config::SandboxLevel::L1
            );
            let notice = resolved.min_level_env_notice().expect("提醒");
            assert!(notice.contains("CLAIRMAP_SANDBOX_MIN_LEVEL"), "{notice}");
            assert!(notice.contains("不生效"), "{notice}");
            assert!(
                notice.contains("最低沙箱等级只能在全局配置文件里设置"),
                "{notice}"
            );
            assert!(notice.contains("L1（缺省值）"), "{notice}");
            assert!(!notice.contains("zzleak"), "提醒不含变量的值：{notice}");
        }
        let filed = data_dir_with(Some("[sandbox]\nmin_level = \"L3\"\n"));
        let env = EnvSource::fixed([("CLAIRMAP_SANDBOX_MIN_LEVEL", "L0")]);
        let notice = resolve(filed.path(), &env, None)
            .expect("合成")
            .min_level_env_notice()
            .expect("提醒");
        assert!(notice.contains("L3（来自全局配置文件）"), "{notice}");
        assert!(!notice.contains("L0"), "不回显变量的值：{notice}");

        // doctor 的说明与修复建议同样只有变量名。
        for text in [MIN_LEVEL_ENV_FINDING_MESSAGE, MIN_LEVEL_ENV_FINDING_FIX] {
            assert!(text.contains(MIN_LEVEL_ENV), "{text}");
        }
    }

    #[test]
    fn ing_011_import_keys_have_types_choices_and_ranges() {
        assert_eq!(
            parse_value(key("import.on_duplicate"), " remind ").expect("枚举"),
            toml::Value::String("remind".into())
        );
        for bad in ["skip", "Append", ""] {
            assert!(
                parse_value(key("import.on_duplicate"), bad).is_err(),
                "{bad}"
            );
        }
        assert_eq!(
            parse_value(key("import.io_threads"), "32").expect("整数"),
            toml::Value::Integer(32),
            "钳制发生在导入时，不在配置里：配置保存用户写的值"
        );
        assert!(parse_value(key("import.io_threads"), "4294967296").is_err());
        assert!(parse_value(key("import.io_threads"), "-1").is_err());
        assert_eq!(
            parse_value(key("import.max_files"), "5000000").expect("整数"),
            toml::Value::Integer(5_000_000)
        );
        assert!(parse_value(key("import.max_files"), "lots").is_err());
        assert_eq!(
            parse_value(key("import.skip_hidden"), "true").expect("布尔"),
            toml::Value::Boolean(true)
        );
        assert!(parse_value(key("import.skip_hidden"), "1").is_err());
        assert_eq!(
            parse_value(key("import.deny_extensions"), r#"["tmp", "bak"]"#).expect("列表"),
            toml::Value::Array(vec!["tmp".into(), "bak".into()])
        );
        // 说明里写明钳制范围，且不叫 workers。
        assert!(key("import.io_threads").description.contains("1 到 32"));
        assert!(
            key("import.io_threads").kind
                == Kind::Integer {
                    min: 0,
                    max: u64::from(u32::MAX)
                }
        );
        assert!(!catalog().iter().any(|info| info.path == "import.workers"));
    }

    #[test]
    fn ing_011_effective_values_show_the_import_defaults() {
        let config = Config::default();
        assert_eq!(
            effective(&config, key("import.max_files")),
            serde_json::json!(5_000_000)
        );
        assert_eq!(
            effective(&config, key("import.on_duplicate")),
            serde_json::json!("append")
        );
        assert_eq!(
            effective(&config, key("import.skip_hidden")),
            serde_json::json!(false)
        );
        assert_eq!(effective(&config, key("import.io_threads")), Value::Null);
        assert_eq!(
            effective(&config, key("import.allow_extensions")),
            serde_json::json!([])
        );
        // 写进文件的值经整体校验后进入 Config。
        let mut table = toml::Table::new();
        apply_set(
            &mut table,
            key("import.on_duplicate"),
            toml::Value::String("remind".into()),
        );
        apply_set(&mut table, key("import.max_files"), toml::Value::Integer(7));
        let config = validate(Path::new("config.toml"), &table).expect("符合 Config");
        assert_eq!(
            effective(&config, key("import.on_duplicate")),
            serde_json::json!("remind")
        );
        assert_eq!(
            effective(&config, key("import.max_files")),
            serde_json::json!(7)
        );
        // 不是 append / remind：整体校验拒绝，不落盘。
        let bad: toml::Table = r#"[import]
on_duplicate = "skip"
"#
        .parse()
        .expect("TOML");
        assert!(validate(Path::new("config.toml"), &bad).is_err());
    }
}
