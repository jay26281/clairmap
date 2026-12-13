//! 资料导航的命令契约（SCH-004，ADR-0052 D177 第 1 点；command-api.md 第 12.3 节）。
//!
//! `doc list` 的新筛选（格式大类、目录、所含实体、标签、类别、敏感级别）的取值类型，`doc facets` 的参数与输出，
//! 以及格式大类的映射表。映射表在这里只有一份：核心按它把识别出的格式或扩展名归类，规范里的表照它写。
//!
//! 按 D156，新命令不做遮挡；目录名、来源、标签是资料或用户写的文字，Schema 标 `x-untrusted`。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::classify::SensitivityFilter;
use crate::ingest::{DocKindFilter, DocParseStateFilter};
use crate::ontology::{EntityCategory, EntityType};

/// 格式大类（command-api.md 第 12.3 节的表）。随手记不归格式大类，单列为 [`FormatGroup::Note`]。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FormatGroup {
    /// 办公文档（含网页、图示与纯文本文档）。
    Document,
    /// 表格。
    Spreadsheet,
    /// 配置（含运维连接配置、远程工具会话导出、开发工具导出）。
    Config,
    /// 代码。
    Code,
    /// 日志。
    Log,
    /// 图片。
    Image,
    /// 压缩包与移动应用包。
    Archive,
    /// 邮件。
    Email,
    /// 密钥与证书。
    KeyCert,
    /// 其他：未识别格式、数据库文件、没有扩展名且未识别的文件。
    Other,
    /// 随手记（不是格式大类，只在筛选与分面里单列）。
    Note,
}

/// 格式大类与扩展名（不带点、小写）的对应。识别出的格式名与扩展名同名时按同一张表；表里没有的归 [`FormatGroup::Other`]。
/// 名字里没有点的特殊文件（`known_hosts`、`authorized_keys`、`ssh_config`）按整个文件名匹配。
pub const FORMAT_GROUPS: &[(FormatGroup, &[&str])] = &[
    (
        FormatGroup::Document,
        &[
            "doc", "docx", "docm", "wps", "rtf", "odt", "pdf", "ofd", "ppt", "pptx", "pptm", "dps",
            "odp", "html", "htm", "mht", "mhtml", "vsdx", "drawio", "txt", "md", "rst", "adoc",
        ],
    ),
    (
        FormatGroup::Spreadsheet,
        &["xls", "xlsx", "xlsm", "xlsb", "et", "ods", "csv", "tsv"],
    ),
    (
        FormatGroup::Config,
        &[
            "json",
            "yaml",
            "yml",
            "toml",
            "xml",
            "ini",
            "cfg",
            "conf",
            "properties",
            "env",
            "plist",
            "reg",
            "rdp",
            "ovpn",
            "ssh_config",
            "ora",
            "har",
            "xsh",
            "mxtsession",
            "ncx",
        ],
    ),
    (
        FormatGroup::Code,
        &[
            "java", "py", "js", "ts", "go", "c", "cpp", "h", "cs", "php", "rb", "rs", "kt", "vue",
            "jsx", "tsx", "sql", "sh", "ps1", "bat", "cmd", "vbs", "ipynb", "tf", "tfvars",
        ],
    ),
    (FormatGroup::Log, &["log", "evtx"]),
    (
        FormatGroup::Image,
        &["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp"],
    ),
    (
        FormatGroup::Archive,
        &[
            "zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "apk", "aab", "xapk", "ipa",
            "hap", "wxapkg",
        ],
    ),
    (FormatGroup::Email, &["eml", "msg"]),
    (
        FormatGroup::KeyCert,
        &[
            "pem",
            "key",
            "ppk",
            "p8",
            "crt",
            "cer",
            "der",
            "p12",
            "pfx",
            "jks",
            "known_hosts",
            "authorized_keys",
            "kdbx",
            "mobileprovision",
        ],
    ),
];

impl FormatGroup {
    /// 按扩展名（或识别出的格式名）归类：不分大小写、可带前导点；表里没有的归“其他”。
    #[must_use]
    pub fn of_extension(extension: &str) -> Self {
        let name = extension.trim_start_matches('.').to_ascii_lowercase();
        FORMAT_GROUPS
            .iter()
            .find(|(_, names)| names.contains(&name.as_str()))
            .map_or(Self::Other, |(group, _)| *group)
    }
}

/// `doc facets` 的分面。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DocFacetKind {
    /// 格式大类。
    Format,
    /// 原始目录（`dir` 的直接子目录，不给 `dir` 时是导入根）。
    Dir,
    /// 来源。
    Source,
    /// 批次。
    Batch,
    /// 所含实体：按大类给出，带各类型的计数。
    Entity,
    /// 标签（规则、YARA 与人工）。
    Tag,
    /// 解析状态。
    Status,
    /// 类别（ING-017 接通后）。
    Category,
    /// 敏感级别（ING-017 接通后）。
    Sensitivity,
}

/// `doc facets` 的参数：与 `doc list` 相同的筛选（不含 `parent`、排序与分页），加要算的分面。
///
/// 每个分面的计数按“除本分面以外的全部条件”计算，单位是资料（去重）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocFacetsParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 要算的分面（可重复）；缺省为当前可用的全部。
    #[serde(default)]
    #[schemars(length(max = 16))]
    pub facet: Vec<DocFacetKind>,
    /// 目录 ID（上一次 `doc facets` 给的）：既是筛选（只算该目录下的资料），也决定 `dir` 分面展开哪一级。
    #[serde(default)]
    #[schemars(length(max = 256))]
    pub dir: Option<String>,
    /// 只算直接位于 `dir` 的资料（不含子目录）。
    #[serde(default)]
    pub dir_direct: bool,
    /// 同 `doc list`。
    #[serde(default)]
    pub batch: Option<String>,
    /// 同 `doc list`。
    #[serde(default)]
    pub kind: Option<DocKindFilter>,
    /// 同 `doc list`。
    #[serde(default)]
    pub status: Vec<DocParseStateFilter>,
    /// 同 `doc list`。
    #[serde(default)]
    pub r#type: Vec<String>,
    /// 同 `doc list`。
    #[serde(default)]
    pub source: Option<String>,
    /// 同 `doc list`。
    #[serde(default)]
    pub name: Option<String>,
    /// 同 `doc list`。
    #[serde(default)]
    pub format_group: Vec<FormatGroup>,
    /// 同 `doc list`。
    #[serde(default)]
    pub entity_category: Vec<EntityCategory>,
    /// 同 `doc list`。
    #[serde(default)]
    pub entity_type: Vec<EntityType>,
    /// 同 `doc list`。
    #[serde(default)]
    pub tag: Vec<String>,
    /// 同 `doc list`。
    #[serde(default)]
    pub category: Vec<String>,
    /// 同 `doc list`。
    #[serde(default)]
    pub sensitivity: Vec<SensitivityFilter>,
}

/// `doc facets` 的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocFacets {
    /// 满足全部条件的资料数。
    pub total: u64,
    /// 各分面，按请求的顺序（缺省按 [`DocFacetKind`] 的顺序）。
    pub facets: Vec<Facet>,
    /// 旧项目的导航摘要还没补齐：计数只是已统计的部分，界面标“统计中”，不当作完整。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub summary_incomplete: bool,
}

/// 一个分面的取值与计数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Facet {
    /// 分面。
    pub facet: DocFacetKind,
    /// 取值，按计数从多到少（目录按名称）；至多 200 个。
    pub values: Vec<FacetValue>,
    /// 还有更多取值没列出。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
    /// 这个分面现在不可用（如分类能力尚未接通）；为真时 `values` 为空，不代表没有资料。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unavailable: bool,
}

/// 分面的一个取值。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FacetValue {
    /// 筛选用的值：格式大类、大类、解析状态、级别的蛇形文本，目录 ID、批次 ID、类别 ID，或来源与标签的原文。
    #[schemars(extend("x-untrusted" = true))]
    pub value: String,
    /// 显示名：目录名、批次时间、类别名等；与 `value` 相同时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub label: Option<String>,
    /// 满足其他分面条件、取这个值的资料数（去重）。
    pub count: u64,
    /// 目录分面的导入根：完整路径（展示形式）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub path: Option<String>,
    /// 目录分面：下面还有子目录。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_children: Option<bool>,
    /// 实体分面：这个大类下各类型的取值与计数。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub types: Vec<FacetValue>,
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::{cli::ENVELOPE_VERSION as V, contract};
    vec![
        contract::<DocFacetsParams>("cli.doc-facets-params", V),
        contract::<DocFacets>("cli.doc-facets", V),
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    // REQ: SCH-004
    #[test]
    fn sch_004_format_groups_map_each_extension_once() {
        let mut seen = BTreeSet::new();
        for (group, names) in FORMAT_GROUPS {
            assert_ne!(*group, FormatGroup::Other, "“其他”不列扩展名");
            assert_ne!(*group, FormatGroup::Note, "随手记不按扩展名");
            for name in *names {
                assert!(seen.insert(*name), "{name} 归了两个大类");
                assert_eq!(name.to_ascii_lowercase(), *name);
            }
        }
        assert_eq!(FormatGroup::of_extension(".DOCX"), FormatGroup::Document);
        assert_eq!(FormatGroup::of_extension("xlsx"), FormatGroup::Spreadsheet);
        assert_eq!(
            FormatGroup::of_extension("known_hosts"),
            FormatGroup::KeyCert
        );
        assert_eq!(FormatGroup::of_extension("sqlite"), FormatGroup::Other);
        assert_eq!(FormatGroup::of_extension(""), FormatGroup::Other);
        assert_eq!(
            serde_json::to_value(FormatGroup::KeyCert).expect("可序列化"),
            "key_cert"
        );
    }

    #[test]
    fn arc_006_navigation_contracts_are_registered_and_strict() {
        for (found, name) in [
            (
                crate::contract_name_of::<DocFacetsParams>(),
                "cli.doc-facets-params",
            ),
            (crate::contract_name_of::<DocFacets>(), "cli.doc-facets"),
        ] {
            assert_eq!(found, Some(name));
            let schema = crate::find_contract(name).expect("已登记").schema();
            assert_eq!(schema["additionalProperties"], false, "{name} 拒绝未知字段");
        }
    }
}
