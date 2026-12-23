//! 图谱邻域与总览的文本呈现。

use std::fmt::Write;

use clairmap_contracts::graph::{GraphNeighbors, GraphSummary};
use clairmap_core::text::safe_display;
use serde_json::Value;

use super::entity::{projection_header, write_cursor};

pub(super) const RENDERERS: &[(&str, super::Renderer)] =
    &[("graph.neighbors", neighbors), ("graph.summary", summary)];

fn neighbors(data: &Value) -> Option<String> {
    let result: GraphNeighbors = serde_json::from_value(data.clone()).ok()?;
    let mut out = projection_header(result.projection);
    let _ = writeln!(
        out,
        "邻域包含 {} 个节点、{} 条关系。",
        result.nodes.len(),
        result.edges.len()
    );
    if result.nodes.iter().any(|node| node.counts_incomplete) {
        out.push_str("有的节点相连关系太多，没数完，只列出已核对的一部分。\n");
    } else if result.truncated {
        out.push_str("已达到节点上限，仍有可展开的邻居。\n");
    }
    for node in result.nodes {
        let counts = if node.counts_incomplete {
            format!(
                "相连关系太多，没数完（至少 {} 条，未列邻居至少 {} 个）",
                node.degree, node.remaining_neighbors
            )
        } else {
            format!(
                "相连关系 {} 条，未列邻居 {} 个",
                node.degree, node.remaining_neighbors
            )
        };
        let _ = writeln!(
            out,
            "  {} {}：{}（{counts}）",
            safe_display(&node.id),
            node.entity_type.name_zh(),
            safe_display(&node.label),
        );
    }
    for relation in result.edges {
        super::relation::relation_summary(&mut out, &relation);
    }
    Some(out)
}

fn summary(data: &Value) -> Option<String> {
    let result: GraphSummary = serde_json::from_value(data.clone()).ok()?;
    let mut out = projection_header(result.projection);
    if let Some((entities, relations)) = result.total_entities.zip(result.total_relations) {
        let _ = writeln!(out, "全项目共 {entities} 个节点、{relations} 条聚合关系。");
    }
    if result.totals_pending {
        let _ = writeln!(
            out,
            "全项目总数还没更新，运行 clairmap pipeline run 会接着算；下面只是这一页现数出来的。"
        );
    }
    let node_count: u64 = result.by_type.iter().map(|row| row.count).sum();
    let edge_count: u64 = result.by_relation.iter().map(|row| row.count).sum();
    let _ = writeln!(
        out,
        "本页核实 {node_count} 个节点、{edge_count} 条聚合关系。"
    );
    for row in result.by_category {
        let _ = writeln!(out, "  {}：{} 个", row.category.name_zh(), row.count);
    }
    for row in result.by_type {
        let _ = writeln!(out, "  {}：{} 个", row.entity_type.name_zh(), row.count);
    }
    for row in result.by_relation {
        let ty = serde_json::to_value(row.relation_type).ok()?;
        let _ = writeln!(
            out,
            "  {} → {} → {}：{} 条",
            row.from_category.name_zh(),
            ty.as_str()?,
            row.to_category.name_zh(),
            row.count
        );
    }
    write_cursor(&mut out, result.next_cursor.as_deref());
    Some(out)
}
