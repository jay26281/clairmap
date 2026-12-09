//! 配置命令的参数与输出（ARC-013，见 docs/specs/command-api.md 第 11 节）。
//!
//! 配置文件本身的结构是 [`crate::config::Config`]；这里是 `config get`、`config set`、`config unset`、`config list`
//! 与项目层的 `project config-set`、`project config-unset` 的命令类型。键用点号连接的路径表示，如 `display.mask_secrets`。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 配置值的类型，决定 `config set` 怎样解释命令行上的文本。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConfigValueType {
    /// 布尔：`true` 或 `false`。
    Boolean,
    /// 非负整数。
    Integer,
    /// 文本。
    Text,
    /// 文本列表：写成 TOML 数组，如 `["*.tmp", "~$*"]`。
    TextList,
    /// 枚举：只能取 `choices` 中的值。
    Choice,
}

/// 生效值来自哪一层（ARC-013、ADR-0033 第 6 节）。层的次序是缺省 → 全局文件 → 项目 → 环境变量，后面的层按键整体覆盖前面的层；
/// 命令选项在这之上生效，不是配置的一层。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConfigSource {
    /// 契约里的缺省值（没有缺省值的键为 `null`）。
    #[default]
    Default,
    /// 数据目录里的全局配置文件 `config.toml`。
    Global,
    /// 项目层：存在全局库里、随项目走的设置（只有一部分键允许）。
    Project,
    /// 环境变量 `CLAIRMAP_<键名大写，点换下划线>`。
    Environment,
}

/// 一个配置项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigEntry {
    /// 键，如 `display.mask_secrets`。
    pub key: String,
    /// 生效值（按层求值的结果，见 `source`）；没有缺省值时为 `null`。
    /// `config get` 与 `config list` 只看本机层面（缺省、全局文件、环境变量），不含项目层。
    pub value: Value,
    /// 生效值来自哪一层。
    #[serde(default)]
    pub source: ConfigSource,
    /// 这个键对应的环境变量名（如 `CLAIRMAP_IMPORT_ON_DUPLICATE`）；保留键（`data_dir`、`key_dir`）不走环境变量层，为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_var: Option<String>,
    /// 是否在全局配置文件里显式设置了（与 `source` 无关：文件里设置了也可能被环境变量覆盖）。
    pub is_set: bool,
    /// 值的类型。
    pub value_type: ConfigValueType,
    /// 枚举类型的可选值。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// 说明。
    pub description: String,
}

/// `config get` 的参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfigGetParams {
    /// 键，如 `display.mask_secrets`；`config list` 列出全部键。
    pub key: String,
}

/// `config set` 的参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfigSetParams {
    /// 键，如 `display.mask_secrets`。
    pub key: String,
    /// 值，按键的类型解释：布尔写 `true` 或 `false`，整数写十进制数，枚举写可选值之一，列表写 TOML 数组。
    pub value: String,
}

/// `config unset` 的参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfigUnsetParams {
    /// 键，如 `sandbox.min_level`。
    pub key: String,
}

/// `config list` 的参数：无。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfigListParams {}

/// `config set` 与 `config unset` 的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigChangeResult {
    /// 操作后的配置项。
    pub entry: ConfigEntry,
    /// 配置文件是否发生了变化；值本来就是这样时为 `false`（不写文件、不记审计）。
    pub changed: bool,
}

/// `config list` 的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConfigList {
    /// 全局配置文件的路径（数据目录下的 `config.toml`）。
    pub path: String,
    /// 配置文件是否存在。不存在时，没有被环境变量设置的键取缺省值（各键的来源层见 `entries[].source`）。
    pub exists: bool,
    /// 全部配置项，按键排序。
    pub entries: Vec<ConfigEntry>,
}

/// `project config-set` 的参数（ARC-013 的项目层）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectConfigSetParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 键：只允许 `display.mask_secrets` 与 `import` 下的 `exclude`、`allow_extensions`、`deny_extensions`、`on_duplicate`、
    /// `skip_hidden`、`max_file_size_mb`。
    pub key: String,
    /// 值，写法与 `config set` 相同。
    pub value: String,
}

/// `project config-unset` 的参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectConfigUnsetParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 要删除的项目层设置的键。项目层里已存的行一律可以删除，包括读不回来的行（不认识的键、不允许在项目层设置的键、
    /// 不符合类型的值）：它们只能靠删除清掉。
    pub key: String,
}

/// 项目层设置过的一个键（`project show` 列出）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectConfigItem {
    /// 键，如 `import.on_duplicate`。
    pub key: String,
    /// 项目层的值。
    pub value: Value,
}

/// `project config-set` 与 `project config-unset` 的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectConfigChangeResult {
    /// 项目 ID。
    pub project_id: String,
    /// 操作的键，如 `import.on_duplicate`（删除读不回来的行时是库里存的原文键）。
    pub key: String,
    /// 操作后项目层这个键的值；没有设置（或刚删除）时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_value: Option<Value>,
    /// 这个键在该项目里的生效值与来源层（缺省 → 全局文件 → 项目 → 环境变量）。
    /// `display.mask_secrets` 在项目层只能收紧：项目层设为 `false` 等于没有设置。
    /// `project config-unset` 删除的是本程序不认识的键（项目层里读不回来的行，多半由更新版本的程序写入）时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<ConfigEntry>,
    /// 项目层是否发生了变化；值本来就是这样时为 `false`（不写库、不记审计）。
    pub changed: bool,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::cli::ENVELOPE_VERSION;
    use crate::contract;
    vec![
        contract::<ConfigChangeResult>("cli.config-change-result", ENVELOPE_VERSION),
        contract::<ConfigEntry>("cli.config-entry", ENVELOPE_VERSION),
        contract::<ConfigGetParams>("cli.config-get-params", ENVELOPE_VERSION),
        contract::<ConfigList>("cli.config-list", ENVELOPE_VERSION),
        contract::<ConfigListParams>("cli.config-list-params", ENVELOPE_VERSION),
        contract::<ConfigSetParams>("cli.config-set-params", ENVELOPE_VERSION),
        contract::<ConfigUnsetParams>("cli.config-unset-params", ENVELOPE_VERSION),
        contract::<ProjectConfigChangeResult>("cli.project-config-change-result", ENVELOPE_VERSION),
        contract::<ProjectConfigSetParams>("cli.project-config-set-params", ENVELOPE_VERSION),
        contract::<ProjectConfigUnsetParams>("cli.project-config-unset-params", ENVELOPE_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_013_config_commands_reject_unknown_fields_and_require_keys() {
        assert!(serde_json::from_value::<ConfigGetParams>(serde_json::json!({})).is_err());
        assert!(
            serde_json::from_value::<ConfigSetParams>(serde_json::json!({ "key": "a" })).is_err()
        );
        assert!(
            serde_json::from_value::<ConfigUnsetParams>(
                serde_json::json!({ "key": "a", "value": "b" })
            )
            .is_err()
        );
        assert!(serde_json::from_value::<ConfigListParams>(serde_json::json!({ "x": 1 })).is_err());
    }

    #[test]
    fn arc_013_entry_uses_snake_case_types_and_omits_empty_choices() {
        let entry = ConfigEntry {
            key: "display.mask_secrets".into(),
            value: serde_json::json!(false),
            source: ConfigSource::Default,
            env_var: None,
            is_set: false,
            value_type: ConfigValueType::Boolean,
            choices: Vec::new(),
            description: "遮挡模式".into(),
        };
        let value = serde_json::to_value(&entry).expect("序列化");
        assert_eq!(value["value_type"], "boolean");
        assert!(value.get("choices").is_none());
        assert_eq!(
            serde_json::to_value(ConfigValueType::TextList).expect("序列化"),
            serde_json::json!("text_list")
        );
        assert_eq!(value["source"], "default");
        assert!(value.get("env_var").is_none());
    }

    #[test]
    fn arc_013_sources_use_snake_case_and_old_entries_default_to_the_default_layer() {
        for (source, text) in [
            (ConfigSource::Default, "default"),
            (ConfigSource::Global, "global"),
            (ConfigSource::Project, "project"),
            (ConfigSource::Environment, "environment"),
        ] {
            assert_eq!(serde_json::to_value(source).expect("序列化"), text);
        }
        // 新增的字段可省略：没有 source 的旧输出仍能解析。
        let old: ConfigEntry = serde_json::from_value(serde_json::json!({
            "key": "ocr.enabled", "value": true, "is_set": false,
            "value_type": "boolean", "description": "OCR"
        }))
        .expect("旧形态");
        assert_eq!(old.source, ConfigSource::Default);
    }

    #[test]
    fn arc_013_project_config_params_require_key_and_reject_unknown_fields() {
        assert!(
            serde_json::from_value::<ProjectConfigSetParams>(serde_json::json!({ "key": "a" }))
                .is_err()
        );
        let set: ProjectConfigSetParams =
            serde_json::from_value(serde_json::json!({ "key": "a", "value": "b" })).expect("参数");
        assert!(set.project.is_none());
        assert!(
            serde_json::from_value::<ProjectConfigUnsetParams>(
                serde_json::json!({ "key": "a", "value": "b" })
            )
            .is_err()
        );
    }
}
