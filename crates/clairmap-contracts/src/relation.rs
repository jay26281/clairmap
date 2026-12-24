//! 关系的只读查询契约（ADR-0045）。资料字段不写入日志，不作为 HTML 渲染。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::entity::{GraphEvidence, ProjectionStatus};
use crate::extract_cmd::ConfidenceEvidence;
use crate::graph::TypeFilter;
use crate::ontology::{
    AttributePair, EntityCategory, EntityType, MentionPart, RelationType, Source, Status,
};

/// 筛选基础边的证据来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RelationBasis {
    Local,
    CrossDocument,
}

/// `relation list` 的参数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelationListParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 仅列指定类型的关系。
    #[serde(default, rename = "type")]
    pub relation_type: Option<TypeFilter<RelationType>>,
    /// 关系任一端点属于此大类。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<EntityCategory>,
    /// 匹配任一端点，可用已并入实体的完整 ID。
    #[serde(default)]
    pub entity: Option<String>,
    /// 筛选关系自己的证据，而不是端点的所有文档；可用文档 ID 或前缀。
    #[serde(default)]
    pub doc: Option<String>,
    /// 仅列指定状态；缺省列候选与已确认。
    #[serde(default)]
    pub state: Option<Status>,
    /// 仅列符合指定推导依据的关系。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<RelationBasis>,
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

/// `relation show` 的参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelationShowParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 完整关系 ID；也可查询历史关系。
    pub id: String,
    /// 正整数，缺省 50；超过 1000 按 1000。
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub limit: Option<u32>,
    /// 上一页的证据游标。
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelationList {
    pub items: Vec<RelationSummary>,
    /// 出处太多、这次没核完的实体；连着它们的关系先没给出。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_entity_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub projection: ProjectionStatus,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelationShow {
    pub relation: RelationSummary,
    /// 仅返回该关系允许展示的属性，作为不可信文本处理。
    #[schemars(extend("x-untrusted" = true))]
    pub attributes: Vec<AttributePair>,
    pub evidence: Vec<GraphEvidence>,
    /// 同组各条跨文件基础边的依据。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cross_document_edges: Vec<CrossDocumentEdge>,
    /// 本页可定位证据的描述区间。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub xref_descriptions: Vec<XrefEvidenceLocation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub projection: ProjectionStatus,
}

/// 每条带独立证据的关系保留自己的 ID，规范端点改变不会改发 ID。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelationSummary {
    pub id: String,
    #[serde(rename = "type")]
    pub relation_type: RelationType,
    pub from: RelationEndpoint,
    pub to: RelationEndpoint,
    pub state: Status,
    /// 去重后的证据来源集合。
    pub sources: Vec<Source>,
    #[schemars(range(min = 0.0, max = 1.0))]
    pub confidence: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence_evidence: Option<ConfidenceEvidence>,
    /// 聚合组内分数最高的跨文件基础边的依据。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cross_document: Option<CrossDocument>,
    /// 聚合边包含经核验的各基础边记录，区间由对应块定位。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub records: Vec<RelationRecord>,
    pub evidence_count: u64,
    /// 聚合的有效基础边数；单边或历史详情可省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_edge_count: Option<u64>,
    pub retired: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CrossDocument {
    pub account_document_id: String,
    pub credential_document_id: String,
    pub layer: XrefLayer,
    pub anchor: XrefAnchor,
    pub candidate_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutual_exclusion_group: Option<String>,
    pub scoring_version: String,
    /// 评分版本已变化，已有结论等待用户同意重算。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_rules: Option<bool>,
    pub prior: f32,
    pub signals: Vec<XrefContribution>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum XrefLayer {
    PurposeMatch,
    PurposeAbsent,
    PurposeUnrecorded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum XrefAnchor {
    Service,
    App,
    NameDirect,
    NameBound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum XrefSignal {
    XrefInference,
    XrefAnchorService,
    XrefAnchorNameDirect,
    XrefAnchorNameBound,
    XrefAnchorNameMulti,
    XrefClass,
    XrefClassConflict,
    XrefPurpose,
    XrefPurposeUnrecorded,
    XrefUnique,
    XrefAmbiguous,
    XrefCorroborated,
    XrefUsername,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct XrefContribution {
    pub signal: XrefSignal,
    pub delta: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CrossDocumentEdge {
    pub base_relation_id: String,
    pub cross_document: CrossDocument,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct XrefEvidenceLocation {
    pub base_relation_id: String,
    pub mention_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<MentionPart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<MentionPart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<MentionPart>,
}

/// 一条记录证据，只引用既有文档和块，不复制字段或值。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelationRecord {
    pub group: String,
    pub document_id: String,
    pub from_block_id: String,
    pub to_block_id: String,
    pub basis: RelationRecordBasis,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RelationRecordBasis {
    Structure,
    SiblingKeys,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelationEndpoint {
    /// 端点的规范实体 ID。
    pub id: String,
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    /// 显示标签，可能含明文凭据；仅按不可信文本显示。
    #[schemars(extend("x-untrusted" = true))]
    pub label: String,
    /// 实体的唯一规范值。账号值保留已知系统或待定作用域，仅按不可信文本显示。
    #[schemars(extend("x-untrusted" = true))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalized: Option<String>,
    /// 出处太多，时限内没逐条核完；它的资料都逐份查过仍在。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub evidence_incomplete: bool,
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::{cli::ENVELOPE_VERSION as V, contract};
    vec![
        contract::<RelationListParams>("cli.relation-list-params", V),
        contract::<RelationList>("cli.relation-list", V),
        contract::<RelationShowParams>("cli.relation-show-params", V),
        contract::<RelationShow>("cli.relation-show", V),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn arc_007_relation_query_uses_type_and_has_no_masking_flags() {
        let params: RelationListParams = serde_json::from_value(json!({
            "type": "has_endpoint", "doc": "doc_12", "entity": "ent_1234"
        }))
        .expect("关系列表参数");
        assert_eq!(
            params.relation_type,
            Some(TypeFilter::One(RelationType::HasEndpoint))
        );
        let wire = serde_json::to_value(params).expect("关系列表参数序列化");
        assert_eq!(wire["type"], json!("has_endpoint"));
        assert!(wire.get("relation_type").is_none());
        assert!(serde_json::from_value::<RelationShowParams>(json!({"id": "rel_1"})).is_ok());
        assert!(
            serde_json::from_value::<RelationShowParams>(json!({"id": "rel_1", "reveal": true}))
                .is_err()
        );
    }
}
