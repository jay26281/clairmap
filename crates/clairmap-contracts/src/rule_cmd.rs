//! 规则包与词典命令的契约（ADR-0039 D96、D99；规范回写见 docs/specs/rule-pack.md、command-api.md）。
//!
//! - [`RuleList`]、[`RuleShowOutput`]：`rule list`、`rule show` 的输出；
//! - [`RuleTestOutput`]：`rule test` 的输出，明文分支带匹配到的值，刻意不实现 `Debug`；
//! - [`RuleCheckReport`]、[`RuleImportResult`]、[`RuleToggleResult`]：`rule check`、`rule import`、`rule enable / disable`；
//! - [`DictList`]、[`DictImportResult`]、[`DictRemoveResult`]：`dict list`、`dict import`、`dict remove`（8b）。
//!
//! # 约定
//!
//! - 加载与检查的问题用 [`PackIssue`] 表示：只有代码与位置（规则 ID、字段、行号），**不带自由文本**，
//!   更不带样例文本与匹配到的值（LOG-004）；
//! - 带值的类型（[`RuleHit`]、[`RuleTestResult`]、[`RuleTestParams`]、[`RuleDetail`]）不实现 `Debug`；
//! - 参数拒绝未知字段。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::{Severity, Span};
use crate::dictionary::DictionaryKind;
use crate::ontology::{AttributePair, EntityType};
use crate::rulepack::{Rule, RuleCategory};

/// 规则包的来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PackOrigin {
    /// 随程序内嵌的内置包（不需要签名）。
    Builtin,
    /// 用户导入的包。
    Imported,
}

/// 匹配器的种类（规则列表里的一列）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MatcherKind {
    /// 多模式关键词。
    Keywords,
    /// 正则。
    Regex,
    /// 键值。
    KeyValue,
    /// YARA。
    Yara,
}

/// `rule list` 的参数。只读。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleListParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 只列这一个包（包 ID）。
    #[serde(default)]
    pub pack: Option<String>,
    /// 也逐条列出规则（缺省只列包）。
    #[serde(default)]
    pub rules: bool,
}

/// `rule list` 的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RuleList {
    /// 规则包。
    pub packs: Vec<PackRow>,
    /// 规则（`rules` 为真时有）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<RuleRow>,
}

/// 规则包的一行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PackRow {
    /// 包 ID。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 版本。
    pub version: String,
    /// 来源。
    pub origin: PackOrigin,
    /// 是否带有效签名（内置包恒为真；导入的包没有签名时为假，只提醒）。
    pub signed: bool,
    /// 是否启用（整包被 `rule disable` 停用时为假）。
    pub enabled: bool,
    /// 规则数。
    pub rules: u32,
    /// 启用的规则数。
    pub enabled_rules: u32,
    /// 加载时的告警数（词表之外的属性与取值、缺样例等）。
    pub warnings: u32,
    /// 在当前引擎下加载失败（已自动停用）。
    pub invalid: bool,
}

/// 规则的一行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RuleRow {
    /// 全局引用：`<包 ID>/<规则 ID>`。
    pub reference: String,
    /// 名称。
    pub name: String,
    /// 类别。
    pub category: RuleCategory,
    /// 严重度。
    pub severity: Severity,
    /// 产出的实体类型；只打标签的规则为空。
    pub produces: Option<EntityType>,
    /// 匹配器的种类。
    pub matcher: MatcherKind,
    /// 是否启用。
    pub enabled: bool,
    /// 样例数（正样例与负样例合计）。
    pub samples: u32,
}

/// `rule show` 的参数。只读。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleShowParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 包 ID 或 `<包 ID>/<规则 ID>`。
    pub target: String,
}

/// `rule show` 的输出：包的一行，加指定规则的定义（给了规则 ID 时）。
///
/// 刻意不实现 `Debug`：规则里有样例文本（LOG-004）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleDetail {
    /// 规则包。
    pub pack: PackRow,
    /// 规则；目标只是包 ID 时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub rule: Option<Rule>,
}

/// `rule show` 的输出。遮挡时只给经过允许的结构化元数据，不把作者材料当作可显示证据。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum RuleShowOutput {
    Projected(RuleShowDisplayV1),
    Plain(Box<RuleDetail>),
}

/// `rule show` 遮挡展示版 v1；不包含包名、版本字符串、规则定义或样例里的自由文本。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleShowDisplayV1 {
    pub projection: RuleShowProjectionVersion,
    pub pack: RulePackDisplayRow,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<RuleDefinitionDisplayRow>,
}

/// 区分展示版与规则包原始契约。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuleShowProjectionVersion {
    RuleShowDisplayV1,
}

/// 包的可展示元数据。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RulePackDisplayRow {
    #[schemars(extend("x-untrusted" = true))]
    pub id: String,
    pub origin: PackOrigin,
    pub signed: bool,
    pub enabled: bool,
    pub rules: u32,
    pub enabled_rules: u32,
    pub warnings: u32,
    pub invalid: bool,
}

/// 单条规则的可展示元数据。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleDefinitionDisplayRow {
    #[schemars(extend("x-untrusted" = true))]
    pub id: String,
    pub category: RuleCategory,
    pub severity: Severity,
    pub produces: Option<EntityType>,
    pub matcher: MatcherKind,
}

/// `rule test` 的参数。缺省只读，`reveal` 为真时记项目披露审计。
///
/// 刻意不实现 `Debug`：`text` 是用户给的样例文本（LOG-004）。
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleTestParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 包 ID 或 `<包 ID>/<规则 ID>`。
    pub target: String,
    /// 用这段文本试规则；与 `doc` 都不给时跑该包的样例。
    #[serde(default)]
    pub text: Option<String>,
    /// 用这份文档的 IR 试规则（文档 ID 或前缀）。
    #[serde(default)]
    pub doc: Option<String>,
    /// 仅本次开启遮挡；与 `reveal` 互斥。
    #[serde(default)]
    pub mask: bool,
    /// 仅本次解除遮挡；与 `mask` 互斥，需提交项目审计。
    #[serde(default)]
    pub reveal: bool,
}

/// `rule test` 的原始输出契约，保留用于明文结果与无值的样例汇总。
///
/// 刻意不实现 `Debug`：命中带匹配到的值（LOG-004）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleTestResult {
    /// 命中。
    pub hits: Vec<RuleHit>,
    /// 样例执行的结果（没给文本与文档时才有）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub samples: Option<SampleReport>,
    /// 本次是否启用遮挡模式。遮挡的命中另用 `RuleTestDisplayV1`。
    pub masked: bool,
}

/// `rule test` 的版本化输出；明文与无值样例的 JSON 形态不变。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum RuleTestOutput {
    Projected(RuleTestDisplayV1),
    Plain(RuleTestResult),
}

/// 目标规则只覆盖部分内容：命中值保守遮挡，不给可还原原文区间的长度和偏移。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleTestDisplayV1 {
    pub projection: RuleTestProjectionVersion,
    pub hits: Vec<RuleHitDisplay>,
    pub masked: bool,
    /// 有命中且未建立完整覆盖，采用了整值遮挡和省略。
    pub coverage_incomplete: bool,
}

/// 区分新的命中展示契约与含有源区间的旧契约。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuleTestProjectionVersion {
    RuleTestDisplayV1,
}

/// 一条遮挡命中；块 ID 可导航，不表示原始区间。自由文本属性和标签不复制。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleHitDisplay {
    #[schemars(extend("x-untrusted" = true))]
    pub rule: String,
    #[serde(rename = "type")]
    pub entity_type: Option<EntityType>,
    #[schemars(extend("x-untrusted" = true))]
    pub raw: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub normalized: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub block_id: Option<String>,
    pub confidence: f32,
}

/// 一次命中。
///
/// 刻意不实现 `Debug`（LOG-004）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RuleHit {
    /// 命中的规则（`<包 ID>/<规则 ID>`）。
    pub rule: String,
    /// 产出的实体类型；只打标签的规则为空。
    #[serde(rename = "type")]
    pub entity_type: Option<EntityType>,
    /// 原始值（untrusted：资料内容，显示前须转义）。
    #[schemars(extend("x-untrusted" = true))]
    pub raw: String,
    /// 规范值；没有时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub normalized: Option<String>,
    /// 所在的块 ID（按文档试规则时才有）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    /// 块文本内的区间。
    pub span: Span,
    /// 置信度，0–1。
    pub confidence: f32,
    /// 附带的属性。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<AttributePair>,
    /// 命中的标签。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

/// 样例执行的结果：只有计数与失败的位置，不含样例文本。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SampleReport {
    /// 通过的样例数。
    pub passed: u32,
    /// 失败的样例。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<SampleFailure>,
}

/// 一个失败的样例：规则、第几个样例、是正样例还是负样例、怎么失败。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SampleFailure {
    /// 规则（`<包 ID>/<规则 ID>`）。
    pub rule: String,
    /// 样例在正 / 负样例列表里的下标（从 0 起）。
    pub index: u32,
    /// 是正样例（应当命中）还是负样例（不应命中）。
    pub positive: bool,
    /// 失败的方式。
    pub kind: SampleFailureKind,
}

/// 样例失败的方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SampleFailureKind {
    /// 正样例没有命中。
    Missed,
    /// 负样例命中了。
    Unexpected,
    /// 命中的类型与 `expect_type` 不符。
    WrongType,
    /// 规范值与 `expect_normalized` 不符。
    WrongNormalized,
    /// 属性与 `expect_attributes` 不符。
    WrongAttributes,
    /// `example` 标记与 `expect_example` 不符。
    WrongExample,
    /// 嵌套提及与 `expect_nested` 不符。
    WrongNested,
}

/// `rule check` 的参数。只读。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleCheckParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 规则包文件。
    pub path: String,
}

/// `rule check` 的报告：加载、编译、样例、词表告警。`ok` 为假时不能启用。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RuleCheckReport {
    /// 包 ID（能解析出来时）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_id: Option<String>,
    /// 包版本（能解析出来时）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// 加载与编译是否通过（样例失败、词表告警不影响它；它们各自有计数）。
    pub ok: bool,
    /// 是否带有效签名。
    pub signed: bool,
    /// 错误。
    pub errors: Vec<PackIssue>,
    /// 告警。
    pub warnings: Vec<PackIssue>,
    /// 没有门控的规则（规则 ID）：抽不出必需字面量，每个块都要跑，规则多了会拖慢抽取（只是提示）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ungated_rules: Vec<String>,
    /// 样例执行的结果。
    pub samples: SampleReport,
}

/// 加载或检查规则包时的一个问题：只有代码与位置，不带自由文本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PackIssue {
    /// 问题代码。
    pub code: PackIssueCode,
    /// 规则 ID（与某条规则有关时）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// 字段路径（如 `rules[3].matcher.pattern`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// 在源文件里的行号（从 1 起；解析不出位置时为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

/// 加载或检查规则包时的问题代码（ADR-0039 D96 第 4–7 点）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PackIssueCode {
    /// 文件超过大小上限。
    TooLarge,
    /// TOML 语法错误。
    Syntax,
    /// 不符合契约 Schema（未知字段、类型不符、取值越界）。
    Schema,
    /// 规则 ID 在包内重复。
    DuplicateRule,
    /// 规则数超过上限。
    TooManyRules,
    /// 单个正则超过长度上限。
    PatternTooLong,
    /// 正则语法错误（含回溯引用、环视等不支持的构造）。
    RegexInvalid,
    /// 单条正则的 NFA 在构建时超过 `size_limit`。
    RegexTooBig,
    /// 用户包的正则编译内存记账合计超过预算（8b，s8-b7）：整包不加载；不带规则 ID，`field` 指向触发超额的正则。
    PackOverBudget,
    /// 正则里有 Unicode 语义的 `\b` / `\B`（在中文里既慢又漏；该规则不加载，写成 `(?-u:\b)` 或前后字符类的显式排除）。
    RegexUnicodeBoundary,
    /// 正则里有 Unicode 语义的 `\d`、`\w`、`\s`（用户包告警，内置包错误；写成 `[0-9]`、`[0-9A-Za-z_]`、`(?-u:\s)`，
    /// 需要中文时显式写 `\p{Han}` 这类具体的类）。
    RegexUnicodeClass,
    /// 正则里有不带上界的 `.*` / `.+`（用户包告警，内置包错误）。
    RegexUnboundedRepeat,
    /// 关键词数超过上限。
    TooManyTerms,
    /// 单个关键词超过长度上限。
    TermTooLong,
    /// YARA 源码超过单条或合计的大小上限。
    YaraTooLarge,
    /// 引用了不存在的命名捕获组（`value_group`、`nested.group`、`attributes.group`）。
    ValueGroupMissing,
    /// 校验器与 `produces` 的类型不相容。
    IncompatibleValidator,
    /// 嵌套提及的类型与主提及不相容。
    IncompatibleNested,
    /// 规则缺正样例或负样例（告警）。
    MissingSamples,
    /// 样例执行失败。
    SampleFailed,
    /// 属性名不在词表里（告警）。
    UnknownAttribute,
    /// 属性取值不在词表里（告警）。
    UnknownAttributeValue,
    /// 标签不在词表里（告警）。
    UnknownTag,
    /// 引用了不存在的词典。
    UnknownDictionary,
    /// `min_engine` 高于当前引擎版本。
    EngineTooOld,
    /// 导入的包用了保留的 `clairmap.` 前缀而没有有效的官方签名（拒绝导入）。
    ReservedNamespace,
    /// 签名无效。
    BadSignature,
    /// YARA 源码在 worker 里编译失败（8b，s8-b4）。
    YaraCompile,
    /// YARA 引擎缺位（8b，s8-b4）。
    YaraEngineUnavailable,
}

/// `rule import` 的参数。写，审计 `rule_change`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleImportParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 规则包文件。
    pub path: String,
}

/// `rule import` 的结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RuleImportResult {
    /// 导入后的包。
    pub pack: PackRow,
    /// 被替换的旧版本的摘要（之前没有这个包时为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced: Option<String>,
    /// 导入时的检查报告（样例失败的包可以导入、不能启用）。
    pub report: RuleCheckReport,
}

/// `rule enable <包或规则>` / `rule disable <包或规则>` 的参数。写，审计 `rule_change`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleToggleParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 包 ID 或 `<包 ID>/<规则 ID>`。
    pub target: String,
}

/// `rule enable` / `rule disable` 的结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RuleToggleResult {
    /// 目标。
    pub target: String,
    /// 现在的状态。
    pub enabled: bool,
    /// 状态是否真的变了（本来就是这个状态时为假）。
    pub changed: bool,
}

/// 词典的层级（D97 第 2 点）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DictScope {
    /// 随程序内嵌。
    Builtin,
    /// 全局库里的用户词典。
    Global,
    /// 项目库里的项目级词典。
    Project,
}

/// `dict list` 的参数。只读。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DictListParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
}

/// `dict list` 的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DictList {
    /// 词典（同一 ID 只列生效的那一版）。
    pub items: Vec<DictRow>,
}

/// 词典的一行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DictRow {
    /// 词典 ID。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 用途。
    pub kind: DictionaryKind,
    /// 版本。
    pub version: String,
    /// 层级。
    pub scope: DictScope,
    /// 词条数。
    pub entries: u32,
    /// 是否启用。
    pub enabled: bool,
    /// 是否带有效签名（内置词典恒为真）。
    pub signed: bool,
}

/// `dict import` 的参数。写，审计 `rule_change`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DictImportParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 词典文件。
    pub path: String,
    /// 导入到项目层（项目库）；为假时导入到全局层（全局库）。
    #[serde(default)]
    pub to_project: bool,
}

/// `dict import` 的结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DictImportResult {
    /// 导入后的词典。
    pub dict: DictRow,
    /// 被替换的旧版本号（之前没有这个词典时为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced: Option<String>,
    /// 导入时的告警。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<PackIssue>,
}

/// `dict remove` 的参数。写，审计 `rule_change`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DictRemoveParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 词典 ID。
    pub id: String,
    /// 从项目层删除（项目库）；为假时从全局层删除（全局库）。
    #[serde(default)]
    pub from_project: bool,
}

/// `dict remove` 的结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DictRemoveResult {
    /// 词典 ID。
    pub id: String,
    /// 是否删掉了（本来就没有时为假）。
    pub removed: bool,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::cli::ENVELOPE_VERSION;
    use crate::contract;
    vec![
        contract::<RuleListParams>("cli.rule-list-params", ENVELOPE_VERSION),
        contract::<RuleList>("cli.rule-list", ENVELOPE_VERSION),
        contract::<RuleShowParams>("cli.rule-show-params", ENVELOPE_VERSION),
        contract::<RuleDetail>("cli.rule-show", ENVELOPE_VERSION),
        contract::<RuleShowOutput>("cli.rule-show-output", ENVELOPE_VERSION),
        contract::<RuleShowDisplayV1>("cli.rule-show-display", ENVELOPE_VERSION),
        contract::<RuleTestParams>("cli.rule-test-params", ENVELOPE_VERSION),
        contract::<RuleTestResult>("cli.rule-test", ENVELOPE_VERSION),
        contract::<RuleTestOutput>("cli.rule-test-output", ENVELOPE_VERSION),
        contract::<RuleTestDisplayV1>("cli.rule-test-display", ENVELOPE_VERSION),
        contract::<RuleCheckParams>("cli.rule-check-params", ENVELOPE_VERSION),
        contract::<RuleCheckReport>("cli.rule-check", ENVELOPE_VERSION),
        contract::<RuleImportParams>("cli.rule-import-params", ENVELOPE_VERSION),
        contract::<RuleImportResult>("cli.rule-import", ENVELOPE_VERSION),
        contract::<RuleToggleParams>("cli.rule-toggle-params", ENVELOPE_VERSION),
        contract::<RuleToggleResult>("cli.rule-toggle", ENVELOPE_VERSION),
        contract::<DictListParams>("cli.dict-list-params", ENVELOPE_VERSION),
        contract::<DictList>("cli.dict-list", ENVELOPE_VERSION),
        contract::<DictImportParams>("cli.dict-import-params", ENVELOPE_VERSION),
        contract::<DictImportResult>("cli.dict-import", ENVELOPE_VERSION),
        contract::<DictRemoveParams>("cli.dict-remove-params", ENVELOPE_VERSION),
        contract::<DictRemoveResult>("cli.dict-remove", ENVELOPE_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn pack_row() -> PackRow {
        PackRow {
            id: "example.custom".into(),
            name: "自定义规则".into(),
            version: "1.0.0".into(),
            origin: PackOrigin::Imported,
            signed: false,
            enabled: true,
            rules: 1,
            enabled_rules: 1,
            warnings: 0,
            invalid: false,
        }
    }

    #[test]
    fn ext_005_rule_list_and_show_round_trip() {
        let list = RuleList {
            packs: vec![pack_row()],
            rules: vec![RuleRow {
                reference: "example.custom/email".into(),
                name: "邮箱".into(),
                category: RuleCategory::Identity,
                severity: Severity::Low,
                produces: Some(EntityType::Email),
                matcher: MatcherKind::Regex,
                enabled: true,
                samples: 2,
            }],
        };
        let value = serde_json::to_value(&list).expect("序列化");
        assert_eq!(value["packs"][0]["origin"], "imported");
        assert_eq!(value["rules"][0]["matcher"], "regex");
        assert_eq!(value["rules"][0]["category"], "identity");
        assert_eq!(
            serde_json::from_value::<RuleList>(value).expect("反序列化"),
            list
        );
        // 不给 rules 时不写出空的规则列表。
        let packs_only = RuleList {
            packs: vec![pack_row()],
            rules: Vec::new(),
        };
        let value = serde_json::to_value(&packs_only).expect("序列化");
        assert!(value.get("rules").is_none());

        let detail = RuleDetail {
            pack: pack_row(),
            rule: Some(
                serde_json::from_value(json!({
                    "id": "email",
                    "name": "邮箱",
                    "category": "identity",
                    "severity": "low",
                    "produces": "email",
                    "matcher": { "type": "regex", "pattern": "[a-z]+@example\\\\.com" },
                    "examples": { "positive": [{ "text": "a@example.com" }] }
                }))
                .expect("规则"),
            ),
        };
        let value = serde_json::to_value(&detail).expect("序列化");
        assert_eq!(value["rule"]["id"], "email");
        assert!(
            serde_json::from_value::<RuleDetail>(value).expect("反序列化") == detail,
            "详情往返一致"
        );
        let pack_only = RuleDetail {
            pack: pack_row(),
            rule: None,
        };
        assert!(
            serde_json::to_value(&pack_only)
                .expect("序列化")
                .get("rule")
                .is_none()
        );

        for (origin, name) in [
            (PackOrigin::Builtin, "builtin"),
            (PackOrigin::Imported, "imported"),
        ] {
            assert_eq!(serde_json::to_value(origin).expect("序列化"), json!(name));
        }
        for (kind, name) in [
            (MatcherKind::Keywords, "keywords"),
            (MatcherKind::Regex, "regex"),
            (MatcherKind::KeyValue, "key_value"),
            (MatcherKind::Yara, "yara"),
        ] {
            assert_eq!(serde_json::to_value(kind).expect("序列化"), json!(name));
        }
        assert_eq!(
            serde_json::from_value::<RuleListParams>(json!({})).expect("全部可省略"),
            RuleListParams::default()
        );
        assert!(serde_json::from_value::<RuleListParams>(json!({ "rule": true })).is_err());
        assert!(
            serde_json::from_value::<RuleShowParams>(json!({})).is_err(),
            "目标必填"
        );
        assert!(
            serde_json::from_value::<RuleCheckParams>(json!({})).is_err(),
            "文件必填"
        );
        assert!(
            serde_json::from_value::<RuleImportParams>(json!({})).is_err(),
            "文件必填"
        );
        assert!(
            serde_json::from_value::<RuleToggleParams>(json!({})).is_err(),
            "目标必填"
        );
    }

    #[test]
    fn ext_005_rule_test_results_round_trip_without_debug() {
        let params: RuleTestParams = serde_json::from_value(json!({
            "target": "example.custom/email",
            "text": "a@example.com"
        }))
        .expect("解析");
        assert_eq!(params.text.as_deref(), Some("a@example.com"));
        assert!(
            serde_json::from_value::<RuleTestParams>(json!({})).is_err(),
            "目标必填"
        );
        assert!(
            serde_json::from_value::<RuleTestParams>(json!({ "target": "x", "file": "y" }))
                .is_err()
        );

        let result = RuleTestResult {
            hits: vec![RuleHit {
                rule: "example.custom/email".into(),
                entity_type: Some(EntityType::Email),
                raw: "a@example.com".into(),
                normalized: Some("a@example.com".into()),
                block_id: None,
                span: Span { start: 0, end: 13 },
                confidence: 0.6,
                attributes: vec![AttributePair {
                    name: "scope".into(),
                    value: "special".into(),
                }],
                tags: vec!["pii".into()],
            }],
            samples: None,
            masked: false,
        };
        let value = serde_json::to_value(&result).expect("序列化");
        assert!(value.get("samples").is_none());
        assert!(value["hits"][0].get("block_id").is_none());
        assert_eq!(value["hits"][0]["type"], "email");
        assert!(
            serde_json::from_value::<RuleTestResult>(value).expect("反序列化") == result,
            "试规则的结果往返一致"
        );
    }

    #[test]
    fn sec_012_rule_projection_has_distinct_schema_and_rejects_source_coordinates() {
        let mut value = json!({
            "projection": "rule_test_display_v1",
            "masked": true,
            "coverage_incomplete": true,
            "hits": [{
                "rule": "example.custom/email",
                "type": "email",
                "raw": "******",
                "block_id": "blk_example",
                "confidence": 0.6
            }]
        });
        assert!(matches!(
            serde_json::from_value::<RuleTestOutput>(value.clone()),
            Ok(RuleTestOutput::Projected(_))
        ));
        for field in ["span", "attributes"] {
            let hit = value["hits"][0].as_object_mut().expect("命中");
            hit.insert(field.to_string(), json!({"start": 4, "end": 17}));
            assert!(serde_json::from_value::<RuleTestOutput>(value.clone()).is_err());
            value["hits"][0]
                .as_object_mut()
                .expect("命中")
                .remove(field);
        }
        assert_eq!(
            crate::contract_name_of::<RuleTestDisplayV1>(),
            Some("cli.rule-test-display")
        );
        assert!(matches!(
            serde_json::from_value::<RuleTestOutput>(json!({ "masked": false, "hits": [] })),
            Ok(RuleTestOutput::Plain(_))
        ));
    }

    #[test]
    fn ext_005_pack_issues_carry_only_codes_and_positions() {
        let expected = [
            (PackIssueCode::TooLarge, "too_large"),
            (PackIssueCode::Syntax, "syntax"),
            (PackIssueCode::Schema, "schema"),
            (PackIssueCode::DuplicateRule, "duplicate_rule"),
            (PackIssueCode::TooManyRules, "too_many_rules"),
            (PackIssueCode::PatternTooLong, "pattern_too_long"),
            (PackIssueCode::RegexInvalid, "regex_invalid"),
            (PackIssueCode::RegexTooBig, "regex_too_big"),
            (PackIssueCode::PackOverBudget, "pack_over_budget"),
            (
                PackIssueCode::RegexUnicodeBoundary,
                "regex_unicode_boundary",
            ),
            (PackIssueCode::RegexUnicodeClass, "regex_unicode_class"),
            (
                PackIssueCode::RegexUnboundedRepeat,
                "regex_unbounded_repeat",
            ),
            (PackIssueCode::TooManyTerms, "too_many_terms"),
            (PackIssueCode::TermTooLong, "term_too_long"),
            (PackIssueCode::YaraTooLarge, "yara_too_large"),
            (PackIssueCode::ValueGroupMissing, "value_group_missing"),
            (
                PackIssueCode::IncompatibleValidator,
                "incompatible_validator",
            ),
            (PackIssueCode::IncompatibleNested, "incompatible_nested"),
            (PackIssueCode::MissingSamples, "missing_samples"),
            (PackIssueCode::SampleFailed, "sample_failed"),
            (PackIssueCode::UnknownAttribute, "unknown_attribute"),
            (
                PackIssueCode::UnknownAttributeValue,
                "unknown_attribute_value",
            ),
            (PackIssueCode::UnknownTag, "unknown_tag"),
            (PackIssueCode::UnknownDictionary, "unknown_dictionary"),
            (PackIssueCode::EngineTooOld, "engine_too_old"),
            (PackIssueCode::ReservedNamespace, "reserved_namespace"),
            (PackIssueCode::BadSignature, "bad_signature"),
            (PackIssueCode::YaraCompile, "yara_compile"),
            (
                PackIssueCode::YaraEngineUnavailable,
                "yara_engine_unavailable",
            ),
        ];
        assert_eq!(expected.len(), 29, "每个问题代码都在这张表里");
        for (code, name) in expected {
            assert_eq!(serde_json::to_value(code).expect("序列化"), json!(name));
            let back: PackIssueCode = serde_json::from_value(json!(name)).expect("可以解析");
            assert_eq!(back, code);
        }

        let report = RuleCheckReport {
            pack_id: Some("example.custom".into()),
            version: Some("1.0.0".into()),
            ok: false,
            signed: false,
            ungated_rules: Vec::new(),
            errors: vec![PackIssue {
                code: PackIssueCode::RegexInvalid,
                rule: Some("email".into()),
                field: Some("rules[0].matcher.pattern".into()),
                line: Some(12),
            }],
            warnings: vec![PackIssue {
                code: PackIssueCode::MissingSamples,
                rule: Some("email".into()),
                field: None,
                line: None,
            }],
            samples: SampleReport {
                passed: 3,
                failed: vec![SampleFailure {
                    rule: "example.custom/email".into(),
                    index: 1,
                    positive: true,
                    kind: SampleFailureKind::WrongNormalized,
                }],
            },
        };
        let value = serde_json::to_value(&report).expect("序列化");
        // 序列化的形态里只有代码与位置，没有自由文本。
        assert_eq!(
            value["errors"][0],
            json!({
                "code": "regex_invalid",
                "rule": "email",
                "field": "rules[0].matcher.pattern",
                "line": 12
            })
        );
        assert_eq!(
            value["warnings"][0],
            json!({ "code": "missing_samples", "rule": "email" })
        );
        assert_eq!(value["samples"]["failed"][0]["kind"], "wrong_normalized");
        assert_eq!(
            serde_json::from_value::<RuleCheckReport>(value).expect("反序列化"),
            report
        );
        let mut bad = serde_json::to_value(&report).expect("序列化");
        bad["errors"][0]["message"] = json!("样例文本");
        assert!(
            serde_json::from_value::<RuleCheckReport>(bad).is_err(),
            "拒绝自由文本"
        );
        for (kind, name) in [
            (SampleFailureKind::Missed, "missed"),
            (SampleFailureKind::Unexpected, "unexpected"),
            (SampleFailureKind::WrongType, "wrong_type"),
            (SampleFailureKind::WrongNormalized, "wrong_normalized"),
            (SampleFailureKind::WrongAttributes, "wrong_attributes"),
            (SampleFailureKind::WrongExample, "wrong_example"),
            (SampleFailureKind::WrongNested, "wrong_nested"),
        ] {
            assert_eq!(serde_json::to_value(kind).expect("序列化"), json!(name));
        }

        let imported = RuleImportResult {
            pack: pack_row(),
            replaced: Some("0.9.0".into()),
            report,
        };
        assert_eq!(
            serde_json::from_value::<RuleImportResult>(
                serde_json::to_value(&imported).expect("序列化")
            )
            .expect("反序列化"),
            imported
        );
        assert_eq!(
            serde_json::to_value(RuleToggleResult {
                target: "example.custom".into(),
                enabled: false,
                changed: true
            })
            .expect("序列化"),
            json!({ "target": "example.custom", "enabled": false, "changed": true })
        );
    }

    #[test]
    fn ext_013_dict_contracts_round_trip() {
        let row = DictRow {
            id: "example.products".into(),
            name: "产品".into(),
            kind: DictionaryKind::ProductAlias,
            version: "0.1.0".into(),
            scope: DictScope::Project,
            entries: 12,
            enabled: true,
            signed: false,
        };
        let list = DictList {
            items: vec![row.clone()],
        };
        assert_eq!(
            serde_json::from_value::<DictList>(serde_json::to_value(&list).expect("序列化"))
                .expect("反序列化"),
            list
        );
        for (scope, name) in [
            (DictScope::Builtin, "builtin"),
            (DictScope::Global, "global"),
            (DictScope::Project, "project"),
        ] {
            assert_eq!(serde_json::to_value(scope).expect("序列化"), json!(name));
        }
        let imported = DictImportResult {
            dict: row,
            replaced: None,
            warnings: vec![PackIssue {
                code: PackIssueCode::UnknownAttribute,
                rule: None,
                field: Some("entries[0].attributes[0].name".into()),
                line: Some(4),
            }],
        };
        let value = serde_json::to_value(&imported).expect("序列化");
        assert!(value.get("replaced").is_none());
        assert_eq!(
            serde_json::from_value::<DictImportResult>(value).expect("反序列化"),
            imported
        );
        assert_eq!(
            serde_json::to_value(DictRemoveResult {
                id: "example.products".into(),
                removed: true
            })
            .expect("序列化"),
            json!({ "id": "example.products", "removed": true })
        );
        assert_eq!(
            serde_json::from_value::<DictListParams>(json!({})).expect("全部可省略"),
            DictListParams::default()
        );
        assert!(serde_json::from_value::<DictListParams>(json!({ "scope": "project" })).is_err());
        assert!(
            serde_json::from_value::<DictImportParams>(json!({})).is_err(),
            "文件必填"
        );
        assert!(
            serde_json::from_value::<DictRemoveParams>(json!({})).is_err(),
            "ID 必填"
        );
        let params: DictImportParams =
            serde_json::from_value(json!({ "path": "p.toml", "to_project": true })).expect("解析");
        assert!(params.to_project);
    }
}
