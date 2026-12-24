//! 实体查询、共用图谱证据和人工决定的契约（ADR-0045）。
//!
//! 查询结果中的标签、规范值等可能含凭据或不可信资料，不实现 `Debug`，不可写入日志或作为 HTML 渲染。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::{Hlc, Span};
use crate::extract_cmd::ConfidenceBand;
use crate::graph::TypeFilter;
use crate::ontology::{EntityCategory, EntityType, MentionPart, Source, Status};
use crate::relation::RelationEndpoint;
use crate::rulepack::NestedRelation;

/// `entity list` 的参数。
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityListParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 仅列指定类型的实体。
    #[serde(default, rename = "type")]
    pub entity_type: Option<TypeFilter<EntityType>>,
    /// 按实体的大类筛选。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<EntityCategory>,
    /// 仅列在指定文档有证据的实体；可用文档 ID 或前缀。
    #[serde(default)]
    pub doc: Option<String>,
    /// 与 doc 一起用，纳入指定文档及其全部当前子件。
    #[serde(default, skip_serializing_if = "is_false")]
    pub descendants: bool,
    /// 按显示值或唯一规范值做包含匹配，折叠大小写和全角 ASCII。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 1024), extend("x-untrusted" = true))]
    pub query: Option<String>,
    /// 显式排序，同分时按实体 ID 升序。缺省按实体 ID 升序。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<EntitySort>,
    /// 为凭据类实体附上有关系证据的主机和账号摘要。
    #[serde(default, skip_serializing_if = "is_false")]
    pub include_related: bool,
    /// 仅列指定状态；缺省列候选与已确认。
    #[serde(default)]
    pub state: Option<Status>,
    /// 按最终实体置信度所在档位筛选。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band: Option<ConfidenceBand>,
    /// 将退役项纳入查询。
    #[serde(default)]
    pub include_retired: bool,
    /// 正整数，缺省 50；超过 1000 按 1000。
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub limit: Option<u32>,
    /// 上一页的游标；缺省从头开始。
    #[serde(default)]
    pub cursor: Option<String>,
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntitySort {
    EvidenceAsc,
    EvidenceDesc,
    ValueAsc,
    ValueDesc,
    ConfidenceAsc,
    ConfidenceDesc,
    DegreeAsc,
    DegreeDesc,
}

impl EntitySort {
    pub const ALL: [Self; 8] = [
        Self::EvidenceAsc,
        Self::EvidenceDesc,
        Self::ValueAsc,
        Self::ValueDesc,
        Self::ConfidenceAsc,
        Self::ConfidenceDesc,
        Self::DegreeAsc,
        Self::DegreeDesc,
    ];
}

/// `entity stats` 的参数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityStatsParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 本页最多计入的实体数，缺省 50，超过 1000 按 1000；受扫描与工作预算限制。
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub limit: Option<u32>,
    /// 上一页的认证游标；缺省从头开始。
    #[serde(default)]
    pub cursor: Option<String>,
}

/// `entity show` 的参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityShowParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 完整实体 ID，可为已并入或退役的 ID。
    pub id: String,
    /// 正整数，缺省 50；超过 1000 按 1000。
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub limit: Option<u32>,
    /// 上一页的分段详情游标。
    #[serde(default)]
    pub cursor: Option<String>,
}

/// `entity create` 的参数，只接收来源提及。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityCreateParams {
    #[serde(default)]
    pub project: Option<String>,
    #[schemars(pattern(r"^men_[0-9a-f]{32}$"))]
    pub mention: String,
}

/// `entity merge` 与 `entity cannot-link` 的参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityPairParams {
    /// 明确选择拆分去向存疑时的当前一方。
    #[serde(default)]
    pub current: bool,
    #[serde(default)]
    pub project: Option<String>,
    #[schemars(pattern(r"^ent_[0-9a-f]{32}$"))]
    pub a: String,
    #[schemars(pattern(r"^ent_[0-9a-f]{32}$"))]
    pub b: String,
}

/// `entity split` 的参数；重复的 `--mention` 组成数组。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntitySplitParams {
    /// 明确选择拆分去向存疑时的当前一方。
    #[serde(default)]
    pub current: bool,
    #[serde(default)]
    pub project: Option<String>,
    #[schemars(pattern(r"^ent_[0-9a-f]{32}$"))]
    pub id: String,
    #[schemars(length(min = 1), inner(pattern(r"^men_[0-9a-f]{32}$")))]
    pub mention: Vec<String>,
}

/// `entity confirm` 和 `entity reject` 的参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityTargetParams {
    /// 明确选择拆分去向存疑时的当前一方。
    #[serde(default)]
    pub current: bool,
    #[serde(default)]
    pub project: Option<String>,
    #[schemars(pattern(r"^ent_[0-9a-f]{32}$"))]
    pub id: String,
}

/// `entity alias-add` 的参数，只接收名称的来源提及，不接收名称文本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityAliasAddParams {
    /// 明确选择拆分去向存疑时的当前一方。
    #[serde(default)]
    pub current: bool,
    #[serde(default)]
    pub project: Option<String>,
    #[schemars(pattern(r"^ent_[0-9a-f]{32}$"))]
    pub id: String,
    #[schemars(pattern(r"^men_[0-9a-f]{32}$"))]
    pub mention: String,
}

/// `entity alias-remove` 的参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityAliasRemoveParams {
    /// 明确选择拆分去向存疑时的当前一方。
    #[serde(default)]
    pub current: bool,
    #[serde(default)]
    pub project: Option<String>,
    #[schemars(pattern(r"^ent_[0-9a-f]{32}$"))]
    pub id: String,
    #[schemars(pattern(r"^als_[0-9a-f]{32}$"))]
    pub alias: String,
}

/// `entity select-mention` 的参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntitySelectMentionParams {
    #[serde(default)]
    pub project: Option<String>,
    #[schemars(pattern(r"^men_[0-9a-f]{32}$"))]
    pub mention: String,
    /// 清除选择而非新作选择；可用已退役提及定位。
    #[serde(default)]
    pub clear: bool,
    /// 仅可与 `clear` 一起使用，精确定位已有选择。
    #[serde(default)]
    #[schemars(pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$"))]
    pub operation: Option<String>,
}

/// `entity selection` 的参数；可用已退役提及定位。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntitySelectionParams {
    #[serde(default)]
    pub project: Option<String>,
    #[schemars(pattern(r"^men_[0-9a-f]{32}$"))]
    pub mention: String,
    /// 同一提及关联多个选择时，用操作 ID 区分。
    #[serde(default)]
    #[schemars(pattern(r"^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$"))]
    pub operation: Option<String>,
}

/// 人工决定的回执；只包含标识、状态和固定提示。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityDecisionResult {
    pub operation_id: String,
    pub operation: EntityDecisionOperation,
    /// 受影响的基础实体 ID，例如拆分所创建的新基础 ID。
    pub basis_entity_ids: Vec<String>,
    /// 本次决定后的规范实体 ID。
    pub canonical_entity_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection_state: Option<EntitySelectionState>,
    pub warnings: Vec<EntityDecisionWarning>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntityDecisionOperation {
    CreateSoft,
    Merge,
    Split,
    CannotLink,
    Confirm,
    Reject,
    AliasAdd,
    AliasRemove,
    SelectCandidate,
    ClearCandidateSelection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntityDecisionWarning {
    /// 已存在阻止自动合并的决定，但人工合并仍然成功。
    CannotLink,
}

/// 提及竞争位置的选择状态，不携带原文、值或区间。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntitySelection {
    pub mention_id: String,
    pub state: EntitySelectionState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_type: Option<EntityType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_mention_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    /// 保留的选择为什么不再参与仲裁；只在状态为 `pending` 时可能有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inactive_reason: Option<SelectionInactiveReason>,
}

/// 位置选择失效的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SelectionInactiveReason {
    /// 资料改过读法，选择所依据的提及属于改之前的读法。
    ReadAsChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntitySelectionState {
    /// 无人工选择，由正常仲裁决定解释。
    Automatic,
    /// 当前存在与人工选择匹配的解释。
    Selected,
    /// 保留人工选择，但当前没有与之匹配的解释。
    Pending,
}

/// 本页已核实的活跃规范实体，不包含驳回项或资料原值。
/// 全项目计数须从首页沿同一游标链逐页求和；投影未完成时，即使没有下一页也不代表完整覆盖。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityStats {
    /// 本页计入的规范实体数；空页也可能有下一页。
    pub page_count: u64,
    /// 按实体类型的本页计数，依本体行序，只列非零项。
    pub by_type: Vec<EntityTypeCount>,
    /// 按实体大类的本页计数，依本体小节顺序，只列非零项。
    pub by_category: Vec<EntityCategoryCount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub projection: ProjectionStatus,
}

/// 本页某一类型的规范实体计数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityTypeCount {
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    #[schemars(range(min = 1))]
    pub count: u64,
}

/// 本页某一大类的规范实体计数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityCategoryCount {
    pub category: EntityCategory,
    #[schemars(range(min = 1))]
    pub count: u64,
}

/// 每个规范实体最多一行的有界列表。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityList {
    pub items: Vec<EntitySummary>,
    /// 按相连关系数排序时，关系太多、来不及逐个数，先后是按估数排的；每行的 `degree` 仍是现数的。
    #[serde(default, skip_serializing_if = "is_false")]
    pub order_estimated: bool,
    /// 出处太多、这次没核完而没给出的实体。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_entity_ids: Vec<String>,
    /// `--descendants` 时，本页中由根资料提供证据的实体数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_count: Option<u64>,
    /// `--descendants` 时，本页中仅在子件有证据的实体数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub descendants_only_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub projection: ProjectionStatus,
}

/// 实体详情；同一游标按证据、别名、基础成员的顺序分页。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityShow {
    pub entity: EntitySummary,
    /// 由旧 ID 或并入的 ID 跳转时，保留调用者提供的实体 ID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_id: Option<String>,
    pub evidence: Vec<GraphEvidence>,
    pub aliases: Vec<EntityAlias>,
    pub members: Vec<EntityMember>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub projection: ProjectionStatus,
}

/// 聚合后的规范实体摘要；规范 ID 不决定显示标签或规范值。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntitySummary {
    pub id: String,
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    pub identity_kind: EntityIdentityKind,
    /// 随实际返回的规范值或该版身份给出。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub canon_v: Option<u32>,
    /// 显示标签，可能含明文凭据；仅按不可信文本显示。
    #[schemars(extend("x-untrusted" = true))]
    pub label: String,
    /// 仅在存在唯一规范值时返回；仅按不可信文本显示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub normalized: Option<String>,
    pub state: Status,
    /// 去重后的证据来源集合。
    pub sources: Vec<Source>,
    #[schemars(range(min = 0.0, max = 1.0))]
    pub confidence: f32,
    pub evidence_count: u64,
    /// 出处太多，时限内没逐条核完；此时 `evidence_count` 是图谱发布时登记的处数。
    #[serde(default, skip_serializing_if = "is_false")]
    pub evidence_count_incomplete: bool,
    /// `--descendants` 时，本条实体是否由根资料提供证据。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_document: Option<bool>,
    pub retired: bool,
    /// 活跃候选与确认的相连聚合边数；太多、没数完时不给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub degree: Option<u64>,
    /// 相连的边太多，时限内没数完；此时不给 `degree`，不能当作 0。
    #[serde(default, skip_serializing_if = "is_false")]
    pub degree_incomplete: bool,
    /// 凭据类实体的关联主机和账号，按规范实体 ID 去重。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related: Option<EntityRelated>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityRelated {
    #[schemars(length(max = 3))]
    pub hosts: Vec<RelationEndpoint>,
    pub host_count: u64,
    #[schemars(length(max = 3))]
    pub accounts: Vec<RelationEndpoint>,
    pub account_count: u64,
    /// 相连的边太多，时限内没数完；此时两个总数都是“至少”。
    #[serde(default, skip_serializing_if = "is_false")]
    pub counts_incomplete: bool,
}

/// 基础实体 ID 的生成方式，不是实体状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntityIdentityKind {
    /// 项目密钥、类型、规范化版本和规范值确定的身份。
    Deterministic,
    /// 以经验证的强锚点确定的软实体身份。
    AnchoredSoft,
    /// 人工登记无强锚点的有证软实体，使用 UUIDv7。
    ManualSoft,
    /// 人工拆分创建的分区，使用 UUIDv7，不冒充确定性身份。
    ManualPartition,
    /// 仅在已验证记录中代表显式主机名或人名字段的证据范围身份。
    RecordScoped,
}

/// 等价类的一项基础成员；保留成员各自的身份与规范值。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityMember {
    pub id: String,
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    pub identity_kind: EntityIdentityKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub canon_v: Option<u32>,
    /// 仅按不可信文本显示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub label: Option<String>,
    /// 归属于这个成员的规范值；仅按不可信文本显示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub normalized: Option<String>,
    pub retired: bool,
}

/// 别名以原所有者和独立出处区分，同字不同出处不合并。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityAlias {
    pub id: String,
    pub basis_entity_id: String,
    pub source: Source,
    pub value: EntityAliasValue,
    pub retired: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum EntityAliasValue {
    Name {
        /// 名称值；仅按不可信文本显示，不得写入日志。
        #[schemars(extend("x-untrusted" = true))]
        label: String,
        /// 名称的来源提及。
        mention_id: String,
        /// 可用的导入出处。缺省时仍可由提及定位来源文档。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provenance_id: Option<String>,
    },
    /// 规范化迁移保留的旧实体 ID，不是文本别名。
    LegacyId { legacy_id: String },
}

/// 实体与关系共用的证据定位，不包含提及原文或证据窗口。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphEvidence {
    /// 关系详情中本证据所属的基础边；实体证据不带此字段。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_relation_id: Option<String>,
    pub mention_id: String,
    pub document_id: String,
    /// 原有主区间所在的块；没有可验证的位置时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    /// 主区间为原块中的 UTF-8 字节区间。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<Span>,
    /// 主区间之后按原顺序排列的附加区间，均属于同一文档。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<MentionPart>,
    /// 投影验证过的证据用途，不是从资料复制的自由文本。
    pub role: String,
    pub source: Source,
    /// 支撑本结论时证据所属的代次。
    pub evidence_generation: u64,
    /// 支撑本结论时的提及载荷修订；不得用新修订来冒充。
    pub payload_revision: Hlc,
    /// 写入该修订的客户端；与 HLC 一起区分载荷修订。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload_revision_by: Option<String>,
    /// 有可信观测事实时才给出 Unix 毫秒，不用入库时间代替。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_ms: Option<i64>,
    /// 证据入库的 HLC，不是业务观测时间。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ingest_hlc: Option<Hlc>,
    pub retired: bool,
    /// 原证据不可核对；不使用当前块作为替代证据。
    pub unavailable: bool,
}

/// 图谱投影覆盖情况；未完成的空页不代表不存在匹配结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectionStatus {
    pub state: ProjectionState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ProjectionReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<u64>,
    /// 已登记的失败资料数。原因与重试见 `pipeline failures` 和 `pipeline retry` 的图谱段。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionState {
    Current,
    BackfillRequired,
    Pending,
    /// 没有可消费的图谱待办，仍有失败资料。结果覆盖不完整。
    Failed,
}

/// 未发布的固定原因，不携带原始错误或资料文本。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionReason {
    Queued,
    StaleInput,
    PartialParse,
    TruncatedExtraction,
    BudgetExceeded,
    Busy,
    Interrupted,
    Failed,
}

/// 主版本仅在决定信封有不兼容变更时递增，与本体主版本、修订号独立。
pub const DECISION_ENVELOPE_VERSION: u32 = 1;

/// 已知版本的决定信封（D151）。旧 `ontology.decision-op` 仍独立保留。
///
/// 签名输入为去掉 `signature` 字段的 JCS。存储及同步保留原始签名字节，未知信封或本体版本不参与投影；
/// 本类型不进行签名、引用或版本校验。写入及重放须由核心校验项目作用域、引用、版本及安全整数范围。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DecisionEnvelope {
    #[schemars(extend("const" = DECISION_ENVELOPE_VERSION))]
    pub schema_version: u32,
    /// 操作 UUIDv7。
    pub id: String,
    pub project_id: String,
    #[schemars(range(min = 1))]
    pub ontology_version: u32,
    #[schemars(range(min = 1))]
    pub ontology_revision: u32,
    pub client_id: String,
    /// 项目内该客户端从 1 起连续分配的序号，限于 JCS 的安全整数范围。
    #[schemars(range(min = 1, max = 9_007_199_254_740_991u64))]
    pub seq: u64,
    pub hlc: Hlc,
    pub source: Source,
    pub payload: DecisionPayload,
    /// 设备 Ed25519 签名字节的 Base64 编码。
    pub signature: String,
}

/// 决定载荷只冻结已验证的身份、证据、位置和操作引用，不签入提及原文、规范值、别名词值或备注。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecisionPayload {
    CreateSoft {
        /// 新分配的有证软实体身份及其初始支持。
        entity: DecisionIdentity,
    },
    Merge {
        /// 两侧分别冻结写入时的基础成员；不能只保留合并后的集合。
        left: Vec<DecisionIdentity>,
        right: Vec<DecisionIdentity>,
    },
    Split {
        /// 写入时原等价类的基础成员。
        original: Vec<DecisionIdentity>,
        /// 原侧当时有效的分隔对端；重放时不从当前投影重新推断。
        separated_from: Vec<DecisionIdentity>,
        /// 本次新分配的手工分区身份。
        new_entity: DecisionIdentity,
        moves: Vec<DecisionSupportMove>,
    },
    CannotLink {
        left: DecisionIdentity,
        right: DecisionIdentity,
    },
    Confirm {
        target: DecisionTarget,
    },
    Reject {
        target: DecisionTarget,
    },
    AliasAdd {
        owner: DecisionIdentity,
        alias_id: String,
        basis: DecisionAliasBasis,
    },
    AliasRemove {
        /// 保持原所有者与出处，不随当前规范 ID 改写。
        owner: DecisionIdentity,
        alias_id: String,
        basis: DecisionAliasBasis,
    },
    SelectCandidate {
        key: CandidateSelectionKey,
        interpretation: CandidateInterpretation,
    },
    ClearCandidateSelection {
        key: CandidateSelectionKey,
        /// 写入时定位到的选择操作，可用来区分同提及上的多个锁。
        selection_id: String,
    },
}

/// 状态决定作用于写入时确定的成员；边的状态决定引用原边 ID，不改写为端点对。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecisionTarget {
    Entity { members: Vec<DecisionIdentity> },
    Relation { relation_id: String },
}

/// 载荷修订使用 HLC 分量和提交客户端，不将 SQLite 打包整数用于 JCS。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DecisionRevision {
    pub hlc: Hlc,
    pub client_id: String,
}

/// 提交时验证过的历史提及支持；不能以当前提及载荷代替。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DecisionEvidenceRef {
    pub mention_id: String,
    pub document_id: String,
    /// 发布证据时的解析代次，不用行号或时间戳充当代次。
    pub generation: u32,
    pub revision: DecisionRevision,
}

/// 已验证的支持角色，与资料内容中的任意标签无关。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecisionSupportRole {
    // 空结构变体也严格拒绝额外字段；Serde 的单位变体会忽略它们。
    Direct {},
    Anchor {},
    /// 结构化支持的项目内带密钥标记，用于区分确实独立的角色。
    Verified {
        #[schemars(pattern(r"^[0-9a-f]{64}$"))]
        token: String,
    },
}

/// 冻结的基础身份见证，允许在当前版本不再产生该身份时核对引用。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DecisionIdentity {
    pub id: String,
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    pub identity_kind: EntityIdentityKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub canon_v: Option<u32>,
    pub supports: Vec<DecisionIdentitySupport>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DecisionIdentitySupport {
    pub role: DecisionSupportRole,
    pub evidence: DecisionEvidenceRef,
}

/// 初始的支持槽为 `(basis_entity_id, evidence.mention_id, role)`；修订仅是见证，不另开归属寄存器。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DecisionSupportMove {
    pub basis_entity_id: String,
    pub role: DecisionSupportRole,
    pub evidence: DecisionEvidenceRef,
    /// 本次移动前的分区基础 ID；初次移动为原基础 ID。
    pub from_entity_id: String,
    /// 上一次分配这个支持槽的拆分操作；无前序时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_operation_id: Option<String>,
}

/// 只冻结别名出处或旧身份，不将词值签入决定。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecisionAliasBasis {
    Name {
        evidence: DecisionEvidenceRef,
        /// 可选出处，不参与重放依赖。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provenance_id: Option<String>,
    },
    LegacyId {
        legacy: DecisionIdentity,
    },
}

/// 竞争主键及验证过的槽；附加区间只属于解释，不可另开一个锁（D149）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CandidateSelectionKey {
    pub document_id: String,
    pub block_id: String,
    pub span: Span,
    pub slot: CandidateSelectionSlot,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CandidateSelectionSlot {
    Default {},
    Verified {
        /// 经验证的项目内带密钥槽标记，不能是键名或值原文。
        #[schemars(pattern(r"^[0-9a-f]{64}$"))]
        token: String,
    },
}

/// 重新验证同一解释的依据，不以同一个提及 ID 或同一类型代替校验。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CandidateIdentityBasis {
    Deterministic { entity_id: String },
    Anchored { entity_id: String },
    Unanchored {},
}

/// 签名载荷的附加区间，拒绝把未知字段藏在区间里。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DecisionEvidencePart {
    pub block_id: String,
    pub span: Span,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CandidateInterpretation {
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    pub role: DecisionSupportRole,
    pub identity: CandidateIdentityBasis,
    /// 附加区间按原顺序保存；主区间由选择键冻结。
    pub parts: Vec<DecisionEvidencePart>,
    pub evidence: DecisionEvidenceRef,
    /// 经验证的同级绑定的项目内带密钥标记；没有绑定时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(pattern(r"^[0-9a-f]{64}$"))]
    pub binding_token: Option<String>,
    /// 已验证的解释依赖，从直接父项到根；独立支持没有依赖。
    pub parents: Vec<CandidateParentBasis>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CandidateParentBasis {
    pub key: CandidateSelectionKey,
    pub parts: Vec<DecisionEvidencePart>,
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    pub role: DecisionSupportRole,
    pub identity: CandidateIdentityBasis,
    pub relation: NestedRelation,
    /// 关系来自跨字段同级绑定，而不是子区间包含。
    pub sibling: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(pattern(r"^[0-9a-f]{64}$"))]
    pub binding_token: Option<String>,
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::{cli::ENVELOPE_VERSION as V, contract};
    vec![
        contract::<EntityListParams>("cli.entity-list-params", V),
        contract::<EntityList>("cli.entity-list", V),
        contract::<EntityStatsParams>("cli.entity-stats-params", V),
        contract::<EntityStats>("cli.entity-stats", V),
        contract::<EntityShowParams>("cli.entity-show-params", V),
        contract::<EntityShow>("cli.entity-show", V),
        contract::<EntityCreateParams>("cli.entity-create-params", V),
        contract::<EntityPairParams>("cli.entity-pair-params", V),
        contract::<EntitySplitParams>("cli.entity-split-params", V),
        contract::<EntityTargetParams>("cli.entity-target-params", V),
        contract::<EntityAliasAddParams>("cli.entity-alias-add-params", V),
        contract::<EntityAliasRemoveParams>("cli.entity-alias-remove-params", V),
        contract::<EntitySelectMentionParams>("cli.entity-select-mention-params", V),
        contract::<EntitySelectionParams>("cli.entity-selection-params", V),
        contract::<EntitySelection>("cli.entity-selection", V),
        contract::<EntityDecisionResult>("cli.entity-decision-result", V),
        contract::<DecisionEnvelope>("ers.decision-envelope", DECISION_ENVELOPE_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn arc_007_entity_query_uses_type_and_has_no_masking_flags() {
        let params: EntityListParams = serde_json::from_value(json!({
            "type": "ip", "limit": 1001, "include_retired": true
        }))
        .expect("实体列表参数");
        assert_eq!(params.entity_type, Some(TypeFilter::One(EntityType::Ip)));
        assert_eq!(params.limit, Some(1001)); // 超过上限由命令层截到 1000。
        let wire = serde_json::to_value(params).expect("实体列表参数序列化");
        assert_eq!(wire["type"], json!("ip"));
        assert!(wire.get("entity_type").is_none());
        for flag in ["mask", "reveal"] {
            let mut obsolete = wire.clone();
            obsolete[flag] = json!(true);
            assert!(serde_json::from_value::<EntityListParams>(obsolete).is_err());
        }
        assert!(serde_json::from_value::<EntityShowParams>(json!({})).is_err());
    }

    #[test]
    fn arc_006_ers_005_entity_decisions_do_not_accept_raw_values_or_confirmation_flags() {
        let mention = "men_0123456789abcdef0123456789abcdef";
        let id = "ent_0123456789abcdef0123456789abcdef";
        let split: EntitySplitParams =
            serde_json::from_value(json!({"id": id, "mention": [mention]})).expect("拆分参数");
        assert_eq!(split.mention, [mention]);
        assert!(serde_json::from_value::<EntitySplitParams>(json!({"id": id})).is_err());
        for extra in ["text", "label", "value", "yes", "mask", "reveal"] {
            let mut params = json!({"id": id, "mention": mention});
            params[extra] = json!(true);
            assert!(serde_json::from_value::<EntityAliasAddParams>(params).is_err());
        }
        let selection = json!({"mention_id": mention, "state": "automatic"});
        let result: EntitySelection = serde_json::from_value(selection.clone()).expect("选择状态");
        assert_eq!(serde_json::to_value(result).unwrap(), selection);
        for prohibited in ["raw", "normalized", "span"] {
            let mut value = selection.clone();
            value[prohibited] = json!("不应出现在选择状态");
            assert!(serde_json::from_value::<EntitySelection>(value).is_err());
        }
    }

    #[test]
    fn grf_001_evidence_keeps_order_and_serializes_hlc_components() {
        let value = json!({
            "mention_id": "men_example", "document_id": "doc_example",
            "block_id": "blk_main", "span": {"start": 1, "end": 3},
            "parts": [
                {"block_id": "blk_second", "span": {"start": 5, "end": 8}},
                {"block_id": "blk_first", "span": {"start": 4, "end": 6}}
            ],
            "role": "direct", "source": "rule", "evidence_generation": 1,
            "payload_revision": {"wall_ms": 1764000000000u64, "counter": 1},
            "retired": false, "unavailable": false
        });
        let evidence: GraphEvidence = serde_json::from_value(value.clone()).expect("图谱证据");
        assert_eq!(evidence.parts[0].block_id, "blk_second");
        assert_eq!(
            serde_json::to_value(evidence).expect("证据应可序列化"),
            value
        );
    }

    #[test]
    fn arc_006_decision_envelope_does_not_accept_legacy_or_value_fields() {
        let revision = json!({
            "hlc": {"wall_ms": 1764000000000u64, "counter": 1},
            "client_id": "019ab632-4600-7000-8000-000000000001"
        });
        let evidence = json!({
            "mention_id": "men_0123456789abcdef0123456789abcdef",
            "document_id": "doc_0123456789abcdef0123456789abcdef",
            "generation": 1, "revision": revision
        });
        let value = json!({
            "schema_version": 1, "id": "019ab632-4600-7000-8000-000000000002",
            "project_id": "019ab632-4600-7000-8000-000000000003",
            "ontology_version": 1, "ontology_revision": 1,
            "client_id": "019ab632-4600-7000-8000-000000000001", "seq": 1,
            "hlc": {"wall_ms": 1764000000000u64, "counter": 2}, "source": "human",
            "payload": {
                "kind": "create_soft", "entity": {
                    "id": "ent_019ab632460070008000000000000004", "type": "mobile_app",
                    "identity_kind": "manual_soft",
                    "supports": [{"role": {"kind": "direct"}, "evidence": evidence}]
                }
            },
            "signature": "仅校验数据形状，不验签"
        });
        let decoded: DecisionEnvelope = serde_json::from_value(value.clone()).expect("决定信封");
        assert_eq!(
            serde_json::to_value(decoded).expect("信封应可序列化"),
            value
        );
        let mut with_value = value.clone();
        with_value["payload"]["entity"]["normalized"] = json!("不应进入信封");
        assert!(serde_json::from_value::<DecisionEnvelope>(with_value).is_err());
        let mut with_role_value = value.clone();
        with_role_value["payload"]["entity"]["supports"][0]["role"]["raw"] = json!("不应进入信封");
        assert!(serde_json::from_value::<DecisionEnvelope>(with_role_value).is_err());
        let mut old_split = value;
        old_split["payload"] = json!({"kind": "split", "entity": "ent_old", "mentions": []});
        assert!(serde_json::from_value::<DecisionEnvelope>(old_split).is_err());
        assert_eq!(
            crate::find_contract("ers.decision-envelope")
                .expect("决定信封已登记")
                .version,
            DECISION_ENVELOPE_VERSION
        );
    }
}
