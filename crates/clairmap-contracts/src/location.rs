//! 文档原文定位（ADR-0048 D161）。坐标是原 UTF-8 字节，不是显示字符、搜索排序键或原始文件偏移。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::Hlc;
use crate::entity::{GraphEvidence, ProjectionStatus};
use crate::ir::Locator;
use crate::ontology::{Source, Status};
use crate::search::{ByteRange, SearchExcerpt, SearchField};

/// HLC 分量与提交客户端共同标识事实的修订。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceRevision {
    pub hlc: Hlc,
    pub client_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LocationField {
    Text,
    KeyValueKey,
    MemberPath,
    FileName,
    Source,
    OriginUrl,
    ReferrerUrl,
    NoteText,
}

impl From<SearchField> for LocationField {
    fn from(value: SearchField) -> Self {
        match value {
            SearchField::Text => Self::Text,
            SearchField::Key => Self::KeyValueKey,
            SearchField::MemberPath => Self::MemberPath,
            SearchField::FileName => Self::FileName,
            SearchField::Source => Self::Source,
            SearchField::OriginUrl => Self::OriginUrl,
            SearchField::ReferrerUrl => Self::ReferrerUrl,
            SearchField::NoteText => Self::NoteText,
        }
    }
}

/// 原文的权威锚点。辅助定位只用于显示，不能作为权限、内容版本或身份的证明。
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum SourceLocation {
    Block {
        project_id: String,
        document_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        doc_epoch: Option<EvidenceRevision>,
        generation: u32,
        block_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        block_seq: Option<u32>,
        field: LocationField,
        #[serde(skip_serializing_if = "Option::is_none")]
        range: Option<ByteRange>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[schemars(extend("x-untrusted" = true))]
        locator: Option<Locator>,
    },
    Provenance {
        project_id: String,
        document_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        doc_epoch: Option<EvidenceRevision>,
        provenance_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        provenance_revision: Option<EvidenceRevision>,
        field: LocationField,
        #[serde(skip_serializing_if = "Option::is_none")]
        range: Option<ByteRange>,
    },
    Note {
        project_id: String,
        document_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        doc_epoch: Option<EvidenceRevision>,
        note_id: String,
        version_id: String,
        field: LocationField,
        #[serde(skip_serializing_if = "Option::is_none")]
        range: Option<ByteRange>,
    },
}

/// `expect_epoch` 的格式是 `wall_ms:counter:客户端 UUIDv7`。
#[derive(Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocLocateParams {
    pub project: Option<String>,
    pub document: String,
    pub mention: Option<String>,
    pub generation: Option<u32>,
    pub block: Option<String>,
    pub provenance: Option<String>,
    pub note: Option<String>,
    pub version: Option<String>,
    pub field: Option<LocationField>,
    pub start: Option<usize>,
    pub end: Option<usize>,
    pub expect_epoch: Option<String>,
    pub expect_mention_hlc: Option<String>,
    pub expect_mention_by: Option<String>,
    /// 已缓存的 9b 证据原有效代和主块必须成对给出；仅用于提及选择器。
    pub expect_generation: Option<u32>,
    pub expect_block: Option<String>,
    pub expect_provenance_hlc: Option<String>,
    pub expect_provenance_by: Option<String>,
    /// 反查每页至多核对 8 条提及；未命中的候选也占页。
    #[schemars(range(min = 1, max = 8))]
    pub limit: Option<u32>,
    #[schemars(length(max = 1536))]
    pub cursor: Option<String>,
}

impl DocLocateParams {
    /// 保留原项目、文档、字段、块/版本及修订，不以块序或当前代表出处替代旧锚点。
    pub fn from_location(location: &SourceLocation) -> Option<Self> {
        let (project, document, epoch, range, mut params) = match location {
            SourceLocation::Block {
                project_id,
                document_id,
                doc_epoch,
                generation,
                block_id,
                field,
                range,
                ..
            } => (
                project_id,
                document_id,
                doc_epoch,
                range,
                Self {
                    generation: Some(*generation),
                    block: Some(block_id.clone()),
                    field: Some(*field),
                    ..Self::default()
                },
            ),
            SourceLocation::Provenance {
                project_id,
                document_id,
                doc_epoch,
                provenance_id,
                provenance_revision,
                field,
                range,
            } => {
                let revision = provenance_revision.as_ref()?;
                (
                    project_id,
                    document_id,
                    doc_epoch,
                    range,
                    Self {
                        provenance: Some(provenance_id.clone()),
                        field: Some(*field),
                        expect_provenance_hlc: Some(hlc_text(revision.hlc)),
                        expect_provenance_by: Some(revision.client_id.clone()),
                        ..Self::default()
                    },
                )
            }
            SourceLocation::Note {
                project_id,
                document_id,
                doc_epoch,
                note_id,
                version_id,
                range,
                ..
            } => (
                project_id,
                document_id,
                doc_epoch,
                range,
                Self {
                    note: Some(note_id.clone()),
                    version: Some(version_id.clone()),
                    ..Self::default()
                },
            ),
        };
        let epoch = epoch.as_ref()?;
        params.project = Some(project.clone());
        params.document.clone_from(document);
        params.expect_epoch = Some(format!("{}:{}", hlc_text(epoch.hlc), epoch.client_id));
        if let Some(range) = range {
            if range.start >= range.end {
                return None;
            }
            params.start = Some(range.start);
            params.end = Some(range.end);
        }
        Some(params)
    }

    /// 9b 证据必须带原有效代、主块及完整载荷修订；拒绝改用无戳的当前提及查询。
    /// 项目不是旧证据的一部分，调用方须传原项目 ID。
    pub fn from_evidence(project: String, evidence: &GraphEvidence) -> Option<Self> {
        if evidence.unavailable || evidence.retired {
            return None;
        }
        evidence.span.filter(|span| span.start < span.end)?;
        Some(Self {
            project: Some(project),
            document: evidence.document_id.clone(),
            mention: Some(evidence.mention_id.clone()),
            expect_generation: Some(u32::try_from(evidence.evidence_generation).ok()?),
            expect_block: Some(evidence.block_id.clone()?),
            expect_mention_hlc: Some(hlc_text(evidence.payload_revision)),
            expect_mention_by: Some(evidence.payload_revision_by.clone()?),
            ..Self::default()
        })
    }
}

fn hlc_text(hlc: Hlc) -> String {
    format!("{}:{}", hlc.wall_ms, hlc.counter)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LocateState {
    Exact,
    Superseded,
    Unavailable,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LocateWindow {
    pub location: SourceLocation,
    pub excerpt: SearchExcerpt,
    /// 使用原字段坐标；即使命中超过窗口，仍返回完整区间。
    pub ranges: Vec<ByteRange>,
    pub range_truncated: bool,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LocatedMention {
    pub mention_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub rule: Option<String>,
    pub payload_revision: EvidenceRevision,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LocatedSupport {
    pub mention_id: String,
    pub source: Source,
    pub role: String,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LocatedGraphItem {
    pub id: String,
    pub state: Status,
    pub supports: Vec<LocatedSupport>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocLocate {
    pub state: LocateState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<SourceLocation>,
    /// 主区间排第一；每个 `parts` 区间按权威事实的顺序保留其自己的块和偏移。
    pub windows: Vec<LocateWindow>,
    pub mentions: Vec<LocatedMention>,
    pub entities: Vec<LocatedGraphItem>,
    pub relations: Vec<LocatedGraphItem>,
    /// 出处太多、这次没核完而没给出的实体。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_entity_ids: Vec<String>,
    pub projection: ProjectionStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::{cli::ENVELOPE_VERSION as V, contract};
    vec![
        contract::<SourceLocation>("source-location", V),
        contract::<DocLocateParams>("cli.doc-locate-params", V),
        contract::<DocLocate>("cli.doc-locate", V),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prv_003_location_translation_preserves_versions_and_never_falls_back() {
        let make = |rev| SourceLocation::Provenance {
            project_id: "project".into(),
            document_id: "doc".into(),
            doc_epoch: Some(EvidenceRevision {
                hlc: Hlc {
                    wall_ms: 100,
                    counter: 2,
                },
                client_id: "epoch-writer".into(),
            }),
            provenance_id: "first-source".into(),
            provenance_revision: rev,
            field: LocationField::OriginUrl,
            range: Some(ByteRange { start: 3, end: 9 }),
        };
        assert!(DocLocateParams::from_location(&make(None)).is_none());
        let params = DocLocateParams::from_location(&make(Some(EvidenceRevision {
            hlc: Hlc {
                wall_ms: 100,
                counter: 3,
            },
            client_id: "provenance-writer".into(),
        })))
        .unwrap();
        assert_eq!(params.project.as_deref(), Some("project"));
        assert_eq!(params.document, "doc");
        assert_eq!(params.provenance.as_deref(), Some("first-source"));
        assert_eq!(params.field, Some(LocationField::OriginUrl));
        assert_eq!((params.start, params.end), (Some(3), Some(9)));
        assert_eq!(params.expect_epoch.as_deref(), Some("100:2:epoch-writer"));
        assert_eq!(params.expect_provenance_hlc.as_deref(), Some("100:3"));
        assert_eq!(
            params.expect_provenance_by.as_deref(),
            Some("provenance-writer")
        );
    }
}
