//! 图谱邻域与总览的文本呈现。

use std::fmt::Write;

use clairmap_contracts::graph::{GraphNeighbors, GraphSummary, GraphTotalsMissing};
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
            "  {} {}：{}（{counts}{}）",
            safe_display(&node.id),
            node.entity_type.name_zh(),
            safe_display(&node.label),
            if node.evidence_incomplete {
                "；出处太多，没逐条核完"
            } else {
                ""
            },
        );
    }
    for relation in result.edges {
        super::relation::relation_summary(&mut out, &relation);
    }
    super::entity::write_skipped(&mut out, &result.skipped_entity_ids);
    Some(out)
}

fn summary(data: &Value) -> Option<String> {
    let result: GraphSummary = serde_json::from_value(data.clone()).ok()?;
    let mut out = projection_header(result.projection);
    if let Some((entities, relations)) = result.total_entities.zip(result.total_relations) {
        let _ = writeln!(out, "全项目共 {entities} 个节点、{relations} 条聚合关系。");
    }
    super::entity::write_skipped(&mut out, &result.skipped_entity_ids);
    if let Some(missing) = result.totals_missing {
        let why = match missing {
            GraphTotalsMissing::Counting => {
                "全项目总数还没算完，运行 clairmap pipeline run 会接着算"
            }
            GraphTotalsMissing::GraphPending => {
                "图谱还没更新完，全项目总数要等它更新完才算，运行 clairmap pipeline run 会接着做"
            }
            GraphTotalsMissing::GraphFailed => {
                "有资料没能进图谱，处理好之前不会算全项目总数，只跑 pipeline run 没有用；\
                 用 clairmap pipeline failures --segment graph 看是哪几份、为什么"
            }
            GraphTotalsMissing::OutdatedRules => {
                "规则换过，全项目总数要等图谱按当前规则更新完才算；先运行 clairmap pipeline run，\
                 仍是这样就用 clairmap extract run --stale 按当前规则重抽"
            }
            GraphTotalsMissing::Unavailable => {
                "这一版图谱的证据还在变动，算不出全项目总数，下次图谱更新后会重算"
            }
        };
        let _ = writeln!(out, "{why}；下面只是这一页现数出来的。");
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
