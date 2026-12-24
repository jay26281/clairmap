//! `relation` 命令组的文本呈现。端点标签与属性按明文给出（D156），进终端前安全转义。

use std::fmt::Write;

use clairmap_contracts::relation::{RelationEndpoint, RelationList, RelationShow, RelationSummary};
use clairmap_core::text::safe_display;
use serde_json::Value;

use super::entity::{
    projection_header, retired_label, write_cursor, write_evidence, write_summary_meta,
};

pub(super) const RENDERERS: &[(&str, super::Renderer)] = &[
    ("relation.list", render_list),
    ("relation.show", render_show),
];

fn render_list(data: &Value) -> Option<String> {
    let result: RelationList = serde_json::from_value(data.clone()).ok()?;
    let mut out = projection_header(result.projection);
    let _ = writeln!(out, "本页列出 {} 条关系：", result.items.len());
    for relation in &result.items {
        relation_summary(&mut out, relation);
    }
    super::entity::write_skipped(&mut out, &result.skipped_entity_ids);
    write_cursor(&mut out, result.next_cursor.as_deref());
    Some(out)
}

fn render_show(data: &Value) -> Option<String> {
    let result: RelationShow = serde_json::from_value(data.clone()).ok()?;
    let mut out = projection_header(result.projection);
    relation_summary(&mut out, &result.relation);
    if !result.attributes.is_empty() {
        out.push_str("属性：\n");
        for attribute in &result.attributes {
            let _ = writeln!(
                out,
                "  {}：{}",
                safe_display(&attribute.name),
                safe_display(&attribute.value),
            );
        }
    }
    for edge in &result.cross_document_edges {
        let _ = writeln!(
            out,
            "  跨文件基础边 {}（{}）",
            safe_display(&edge.base_relation_id),
            safe_display(&edge.cross_document.scoring_version),
        );
        for contribution in &edge.cross_document.signals {
            if let Ok(Value::String(signal)) = serde_json::to_value(contribution.signal) {
                let _ = writeln!(out, "    {signal} {:+.2}", contribution.delta);
            }
        }
    }
    write_evidence(&mut out, &result.evidence);
    write_cursor(&mut out, result.next_cursor.as_deref());
    Some(out)
}

pub(super) fn relation_summary(out: &mut String, relation: &RelationSummary) {
    // 使用本体契约的类型代码，可直接用在 `--type` 筛选中。
    let relation_type = serde_json::to_value(relation.relation_type).ok();
    let relation_type = relation_type
        .as_ref()
        .and_then(Value::as_str)
        .unwrap_or("?");
    let _ = writeln!(
        out,
        "关系 {}（{}）{}",
        safe_display(&relation.id),
        relation_type,
        retired_label(relation.retired),
    );
    if let Some(count) = relation.base_edge_count {
        let _ = writeln!(out, "  基础边：{count} 条");
    }
    let arrow = if relation.relation_type.is_symmetric() {
        "↔"
    } else {
        "→"
    };
    let _ = writeln!(
        out,
        "  {} {arrow} {}",
        endpoint(&relation.from),
        endpoint(&relation.to),
    );
    write_summary_meta(
        out,
        relation.state,
        &relation.sources,
        relation.confidence,
        relation.evidence_count,
        false,
    );
    super::extract::write_confidence(out, relation.confidence_evidence.as_ref());
    if let Some(xref) = &relation.cross_document {
        let layer = match xref.layer {
            clairmap_contracts::relation::XrefLayer::PurposeMatch => "用途一致",
            clairmap_contracts::relation::XrefLayer::PurposeAbsent => "没有写用途",
            clairmap_contracts::relation::XrefLayer::PurposeUnrecorded => "台账没有记录用途",
        };
        let anchor = match xref.anchor {
            clairmap_contracts::relation::XrefAnchor::Service => "服务地址",
            clairmap_contracts::relation::XrefAnchor::App => "应用作用域",
            clairmap_contracts::relation::XrefAnchor::NameDirect => "台账名称",
            clairmap_contracts::relation::XrefAnchor::NameBound => "经台账名称绑定",
        };
        let _ = writeln!(
            out,
            "  跨文件推断（{anchor}，{layer}，{} 个候选）{}",
            xref.candidate_count,
            if xref.old_rules == Some(true) {
                "（按旧规则计算）"
            } else {
                ""
            },
        );
        let _ = writeln!(
            out,
            "  账号资料 {}，口令资料 {}",
            safe_display(&xref.account_document_id),
            safe_display(&xref.credential_document_id),
        );
    }
    for record in &relation.records {
        let _ = writeln!(
            out,
            "  记录 {}（文档 {}，块 {} → {}）",
            safe_display(&record.group),
            safe_display(&record.document_id),
            safe_display(&record.from_block_id),
            safe_display(&record.to_block_id),
        );
    }
}

fn endpoint(endpoint: &RelationEndpoint) -> String {
    format!(
        "{}（{}） {}{}",
        safe_display(&endpoint.id),
        endpoint.entity_type.name_zh(),
        safe_display(&endpoint.label),
        if endpoint.evidence_incomplete {
            "（出处太多，没逐条核完）"
        } else {
            ""
        },
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::render::text;

    #[test]
    fn sec_012_log_004_relation_rendering_preserves_plain_values_with_safe_escaping() {
        let relation = json!({
            "id": "rel_1",
            "type": "uses_credential",
            "from": {"id": "ent_1", "type": "account", "label": "示例账号\x1b[2J"},
            "to": {"id": "ent_2", "type": "credential", "label": "示例口令\u{202e}"},
            "state": "rejected",
            "sources": ["rule"],
            "confidence": 0.8,
            "evidence_count": 1,
            "retired": true,
        });
        let list = text(
            "relation.list",
            &json!({
                "items": [relation.clone()],
                "projection": {"state": "pending", "reason": "queued", "pending": 2},
                "next_cursor": "relation-list-2",
            }),
        );
        let show = text(
            "relation.show",
            &json!({
                "relation": relation,
                "attributes": [{"name": "kind\t", "value": "示例属性\r\u{200b}"}],
                "evidence": [{
                    "mention_id": "men_1",
                    "document_id": "doc_1",
                    "role": "from",
                    "source": "rule",
                    "evidence_generation": 2,
                    "payload_revision": {"wall_ms": 100, "counter": 3},
                    "retired": true,
                    "unavailable": true,
                }],
                "next_cursor": "relation-detail-2",
                "projection": {"state": "current"},
            }),
        );
        for out in [&list, &show] {
            assert!(out.contains("关系 rel_1（uses_credential）（已退役）"));
            assert!(out.contains(r"示例账号\x1B[2J → ent_2"));
            assert!(out.contains(r"示例口令\u{202E}"));
            assert!(!out.contains(['\x1b', '\u{202e}', '\r', '\u{200b}', '\t']));
        }
        assert!(list.contains("图谱投影：待更新；原因：已排队；待处理 2"));
        assert!(list.contains("--cursor relation-list-2"));
        assert!(show.contains(r"kind\x09：示例属性\x0D\u{200B}"));
        assert!(show.contains("提及 men_1；文档 doc_1；用途 from（规则）（已退役）（不可核对）"));
        assert!(show.contains("--cursor relation-detail-2"));
    }
}
