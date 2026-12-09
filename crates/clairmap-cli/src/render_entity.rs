//! `entity` 命令组的文本呈现。资料字段按明文给出（D156），进终端前安全转义。

use std::fmt::Write;

use clairmap_contracts::entity::{
    EntityAliasValue, EntityIdentityKind, EntityList, EntityShow, EntitySummary, GraphEvidence,
    ProjectionReason, ProjectionState, ProjectionStatus,
};
use clairmap_contracts::ontology::{Source, Status};
use clairmap_core::text::safe_display;
use serde_json::Value;

pub(super) const RENDERERS: &[(&str, super::Renderer)] =
    &[("entity.list", render_list), ("entity.show", render_show)];

fn render_list(data: &Value) -> Option<String> {
    let result: EntityList = serde_json::from_value(data.clone()).ok()?;
    let mut out = projection_header(result.projection);
    let _ = writeln!(out, "本页列出 {} 个实体：", result.items.len());
    for entity in &result.items {
        entity_summary(&mut out, entity);
    }
    write_cursor(&mut out, result.next_cursor.as_deref());
    Some(out)
}

fn render_show(data: &Value) -> Option<String> {
    let result: EntityShow = serde_json::from_value(data.clone()).ok()?;
    let mut out = projection_header(result.projection);
    entity_summary(&mut out, &result.entity);
    if let Some(requested_id) = &result.requested_id {
        let _ = writeln!(out, "  请求的实体 ID：{}", safe_display(requested_id));
    }
    write_evidence(&mut out, &result.evidence);
    if !result.aliases.is_empty() {
        out.push_str("别名：\n");
        for alias in &result.aliases {
            let _ = write!(
                out,
                "  {} 基础实体 {}（{}）{}：",
                safe_display(&alias.id),
                safe_display(&alias.basis_entity_id),
                source_label(alias.source),
                retired_label(alias.retired),
            );
            match &alias.value {
                EntityAliasValue::Name {
                    label,
                    mention_id,
                    provenance_id,
                } => {
                    let _ = write!(
                        out,
                        "{}；提及 {}",
                        safe_display(label),
                        safe_display(mention_id),
                    );
                    if let Some(provenance_id) = provenance_id {
                        let _ = write!(out, "；出处 {}", safe_display(provenance_id));
                    }
                }
                EntityAliasValue::LegacyId { legacy_id } => {
                    let _ = write!(out, "旧实体 ID {}", safe_display(legacy_id));
                }
            }
            out.push('\n');
        }
    }
    if !result.members.is_empty() {
        out.push_str("基础成员：\n");
        for member in &result.members {
            let _ = writeln!(
                out,
                "  {} {}（{}）{}",
                safe_display(&member.id),
                member.entity_type.name_zh(),
                identity_text(member.identity_kind, member.canon_v),
                retired_label(member.retired),
            );
            if let Some(label) = &member.label {
                let _ = writeln!(out, "    标签：{}", safe_display(label));
            }
            if let Some(normalized) = &member.normalized {
                let _ = writeln!(out, "    规范值：{}", safe_display(normalized));
            }
        }
    }
    write_cursor(&mut out, result.next_cursor.as_deref());
    Some(out)
}

fn entity_summary(out: &mut String, entity: &EntitySummary) {
    let _ = writeln!(
        out,
        "实体 {} {}（{}）{}：{}",
        safe_display(&entity.id),
        entity.entity_type.name_zh(),
        identity_text(entity.identity_kind, entity.canon_v),
        retired_label(entity.retired),
        safe_display(&entity.label),
    );
    write_summary_meta(
        out,
        entity.state,
        &entity.sources,
        entity.confidence,
        entity.evidence_count,
    );
    if let Some(normalized) = &entity.normalized {
        let _ = writeln!(out, "  规范值：{}", safe_display(normalized));
    }
}

fn identity_text(kind: EntityIdentityKind, canon_v: Option<u32>) -> String {
    let label = match kind {
        EntityIdentityKind::Deterministic => "确定性身份",
        EntityIdentityKind::AnchoredSoft => "锚定软实体",
        EntityIdentityKind::ManualSoft => "人工软实体",
        EntityIdentityKind::ManualPartition => "人工拆分身份",
    };
    match canon_v {
        Some(version) => format!("{label}，规范化版本 {version}"),
        None => label.to_string(),
    }
}

// `entity` 和 `relation` 共用的图谱字段，保持相同的终端呈现。
pub(super) fn projection_header(projection: ProjectionStatus) -> String {
    let state = match projection.state {
        ProjectionState::Current => "最新",
        ProjectionState::BackfillRequired => "待回填；当前版本只支持浏览已发布的图谱",
        ProjectionState::Pending => "待更新",
    };
    let mut out = format!("图谱投影：{state}");
    if let Some(reason) = projection.reason {
        let reason = match reason {
            ProjectionReason::Queued => "已排队",
            ProjectionReason::StaleInput => "输入已变更",
            ProjectionReason::PartialParse => "解析不完整",
            ProjectionReason::TruncatedExtraction => "抽取结果已截断",
            ProjectionReason::BudgetExceeded => "已达预算",
            ProjectionReason::Busy => "正忙",
            ProjectionReason::Interrupted => "已中断",
            ProjectionReason::Failed => "处理失败",
        };
        let _ = write!(out, "；原因：{reason}");
    }
    if let Some(pending) = projection.pending {
        let _ = write!(out, "；待处理 {pending}");
    }
    out.push('\n');
    out
}

pub(super) fn retired_label(retired: bool) -> &'static str {
    if retired { "（已退役）" } else { "" }
}

fn source_label(source: Source) -> &'static str {
    match source {
        Source::Rule => "规则",
        Source::Plugin => "插件",
        Source::Model => "模型",
        Source::Human => "人工",
    }
}

pub(super) fn write_summary_meta(
    out: &mut String,
    state: Status,
    sources: &[Source],
    confidence: f32,
    evidence_count: u64,
) {
    let state = match state {
        Status::Candidate => "候选",
        Status::Confirmed => "已确认",
        Status::Rejected => "已驳回",
    };
    let sources = if sources.is_empty() {
        "—".to_string()
    } else {
        sources
            .iter()
            .copied()
            .map(source_label)
            .collect::<Vec<_>>()
            .join("、")
    };
    let _ = writeln!(
        out,
        "  状态：{state}；来源：{sources}；置信度 {confidence:.2}；证据 {evidence_count} 条",
    );
}

pub(super) fn write_evidence(out: &mut String, evidence: &[GraphEvidence]) {
    if evidence.is_empty() {
        return;
    }
    out.push_str("证据：\n");
    for item in evidence {
        let _ = write!(
            out,
            "  提及 {}；文档 {}；用途 {}（{}）{}{}",
            safe_display(&item.mention_id),
            safe_display(&item.document_id),
            safe_display(&item.role),
            source_label(item.source),
            retired_label(item.retired),
            if item.unavailable {
                "（不可核对）"
            } else {
                ""
            },
        );
        let _ = write!(
            out,
            "；证据代次 {}，载荷修订 {}/{}",
            item.evidence_generation, item.payload_revision.wall_ms, item.payload_revision.counter,
        );
        if let Some(client) = &item.payload_revision_by {
            let _ = write!(out, "（客户端 {}）", safe_display(client));
        }
        out.push('\n');
        if let Some(block_id) = &item.block_id {
            let _ = write!(out, "    块 {}", safe_display(block_id));
            if let Some(span) = item.span {
                let _ = write!(out, " 字节 {}..{}", span.start, span.end);
            }
            out.push('\n');
        }
        for part in &item.parts {
            let _ = writeln!(
                out,
                "    附加块 {} 字节 {}..{}",
                safe_display(&part.block_id),
                part.span.start,
                part.span.end,
            );
        }
        if let Some(observed_ms) = item.observed_ms {
            let _ = writeln!(out, "    观测时间：{observed_ms}（Unix 毫秒）");
        }
        if let Some(hlc) = item.ingest_hlc {
            let _ = writeln!(out, "    入库 HLC：{}/{}", hlc.wall_ms, hlc.counter);
        }
    }
}

pub(super) fn write_cursor(out: &mut String, cursor: Option<&str>) {
    if let Some(cursor) = cursor {
        let _ = writeln!(
            out,
            "下一页：保持其它查询参数不变，使用 --cursor {}",
            safe_display(cursor),
        );
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::render::text;

    #[test]
    fn sec_012_log_004_entity_rendering_preserves_plain_values_with_safe_escaping() {
        let entity = json!({
            "id": "ent_1",
            "type": "credential",
            "identity_kind": "deterministic",
            "canon_v": 1,
            "label": "示例口令\x1b[2J",
            "normalized": "规范口令\u{202e}",
            "state": "confirmed",
            "sources": ["rule", "human"],
            "confidence": 0.9,
            "evidence_count": 1,
            "retired": false,
        });
        let list = text(
            "entity.list",
            &json!({"items": [entity.clone()], "projection": {"state": "current"}}),
        );
        let show = text(
            "entity.show",
            &json!({
                "entity": entity,
                "requested_id": "ent_2",
                "evidence": [{
                    "mention_id": "men_1",
                    "document_id": "doc_1",
                    "block_id": "blk_1",
                    "span": {"start": 4, "end": 9},
                    "parts": [{"block_id": "blk_2", "span": {"start": 0, "end": 3}}],
                    "role": "label",
                    "source": "rule",
                    "evidence_generation": 2,
                    "payload_revision": {"wall_ms": 100, "counter": 3},
                    "retired": false,
                    "unavailable": false,
                }],
                "aliases": [
                    {
                        "id": "alias_1",
                        "basis_entity_id": "ent_1",
                        "source": "human",
                        "value": {
                            "kind": "name",
                            "label": "原名\r\n\u{200b}",
                            "mention_id": "men_1",
                            "provenance_id": "prv_1",
                        },
                        "retired": false,
                    },
                    {
                        "id": "alias_2",
                        "basis_entity_id": "ent_1",
                        "source": "human",
                        "value": {"kind": "legacy_id", "legacy_id": "ent_2"},
                        "retired": true,
                    },
                ],
                "members": [{
                    "id": "ent_3",
                    "type": "credential",
                    "identity_kind": "deterministic",
                    "canon_v": 1,
                    "label": "成员值\t",
                    "normalized": "成员规范口令",
                    "retired": false,
                }],
                "next_cursor": "entity-page-2\x1b",
                "projection": {"state": "current"},
            }),
        );
        for out in [&list, &show] {
            assert!(out.contains(r"示例口令\x1B[2J"));
            assert!(out.contains(r"规范口令\u{202E}"));
            assert!(!out.contains(['\x1b', '\u{202e}', '\r', '\u{200b}', '\t']));
        }
        for expected in [
            "请求的实体 ID：ent_2",
            "提及 men_1；文档 doc_1",
            "块 blk_1 字节 4..9",
            "附加块 blk_2 字节 0..3",
            r"原名\x0D\x0A\u{200B}；提及 men_1；出处 prv_1",
            "（已退役）：旧实体 ID ent_2",
            "基础成员：\n  ent_3",
            r"成员值\x09",
            "成员规范口令",
            r"--cursor entity-page-2\x1B",
        ] {
            assert!(show.contains(expected), "缺少 {expected}");
        }
    }
}
