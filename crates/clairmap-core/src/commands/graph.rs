//! 图谱可视化的只读入口，沿用实体与关系的快照、游标和入口限制。

use std::sync::LazyLock;

use clairmap_contracts::graph::{
    DEFAULT_MAX_NODES, GraphNeighbors, GraphNeighborsParams, GraphSummary, GraphSummaryParams,
    MAX_NODES, MAX_STARTS,
};
use clairmap_contracts::ontology::{RelationType, Status};
use serde_json::json;

use super::entity::{
    CURSOR, DOC, LIMIT, ReadCommand, STATE, check_id, entity_counts, mask_label, mask_relation,
    page_limit, read, read_with_display, selected_types, type_choices,
};
use super::{ArgSpec, CommandError, CommandSpec, Example, Group, PROJECT_ARG, Reply, Scope};
use crate::Engine;
use crate::modules::{
    graph::{self, RelationFilter},
    resolve::{self, EvidenceFilter, Position, ReadError},
};

pub(super) const GROUPS: &[Group] = &[Group {
    name: "graph",
    summary: "查看项目图谱的邻域和总览",
}];

static NEIGHBOR_ARGS: LazyLock<Vec<ArgSpec>> = LazyLock::new(|| {
    vec![
        ArgSpec::positional("entity", "实体 ID", "一至 50 个完整实体 ID")
            .required()
            .many(),
        PROJECT_ARG,
        ArgSpec::option("depth", "跳数", "展开一跳或两跳（缺省一跳）").integer(),
        ArgSpec::option("type", "关系类型", "按本体关系类型筛选，可重复")
            .many()
            .choices(type_choices(&RelationType::ALL)),
        STATE,
        ArgSpec::option(
            "max_nodes",
            "节点数",
            "节点上限（含起点，缺省 500，最大 5000）",
        )
        .integer(),
    ]
});

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine("graph.neighbors", "展开一个或多个实体的邻域", neighbors)
            .scope(Scope::Project)
            .needs_state()
            .args(&NEIGHBOR_ARGS)
            .sample(|engine, _| sample_neighbors(engine))
            .examples(&[Example {
                note: "从两个实体展开两跳",
                command: "clairmap graph neighbors ent_0123456789abcdef0123456789abcdef ent_abcdef0123456789abcdef0123456789 --depth 2",
            }]),
        CommandSpec::engine("graph.summary", "按大类和类型统计项目图谱", summary)
            .scope(Scope::Project)
            .needs_state()
            .args(&[PROJECT_ARG, DOC, STATE, LIMIT, CURSOR])
            .sample(|_, _| json!({}))
            .examples(&[Example {
                note: "查看项目图谱总览的首页",
                command: "clairmap graph summary",
            }]),
    ]
}

fn sample_neighbors(_engine: &Engine) -> serde_json::Value {
    #[cfg(any(test, feature = "test-support"))]
    {
        graph::sample_graph_command(_engine, "neighbors")
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        serde_json::Value::Null
    }
}

fn neighbors(
    engine: &Engine,
    p: GraphNeighborsParams,
) -> Result<Reply<GraphNeighbors>, CommandError> {
    if !(1..=MAX_STARTS).contains(&p.entity.len()) {
        return Err(CommandError::usage("请提供一至 50 个起点"));
    }
    for id in &p.entity {
        check_id(id, "ent_")?;
    }
    let depth = p.depth.unwrap_or(1);
    if !(1..=2).contains(&depth) {
        return Err(CommandError::usage("--depth 必须为 1 或 2"));
    }
    let max_nodes = p.max_nodes.unwrap_or(DEFAULT_MAX_NODES);
    if !(1..=MAX_NODES).contains(&max_nodes) {
        return Err(CommandError::usage("--max-nodes 必须在 1 至 5000 之间"));
    }
    let types = selected_types(p.relation_type, &RelationType::ALL);
    let request = ReadCommand {
        name: "graph.neighbors",
        list: true,
        project: p.project.as_deref(),
        cursor: None,
        scope: json!({}),
    };
    read_with_display(engine, request, None, |snap, _, _, masked| {
        let mut result =
            graph::neighbors(snap, &p.entity, depth, &types, p.state, max_nodes as usize)?;
        if let Some(graph) = result.as_mut().filter(|_| masked) {
            for node in &mut graph.nodes {
                mask_label(&mut node.label, node.entity_type);
            }
            for edge in &mut graph.edges {
                mask_relation(edge);
            }
        }
        Ok((result, None))
    })
    .map(|(result, _)| Reply::ok(result))
}

fn summary(engine: &Engine, p: GraphSummaryParams) -> Result<Reply<GraphSummary>, CommandError> {
    let limit = page_limit(p.limit)?;
    let request = ReadCommand {
        name: "graph.summary",
        list: true,
        project: p.project.as_deref(),
        cursor: p.cursor.as_deref(),
        scope: json!({"state":p.state}),
    };
    read(engine, request, p.doc.as_deref(), |snap, docs, start| {
        let evidence = EvidenceFilter {
            documents: docs,
            ..Default::default()
        };
        let mut data = GraphSummary {
            by_type: Vec::new(),
            by_category: Vec::new(),
            by_relation: Vec::new(),
            next_cursor: None,
            projection: snap.projection(),
        };
        if p.state == Some(Status::Rejected) {
            return Ok((Some(data), None));
        }

        let start = match start.segment {
            0 => {
                let page = resolve::entity_stats_page(snap, start, limit, &evidence, p.state)?;
                if !page.items.is_empty() || page.next.is_some() {
                    (data.by_type, data.by_category) = entity_counts(page.items);
                    data.projection = snap.projection();
                    let next = page.next.unwrap_or_else(|| Position::new(1, Vec::new()));
                    return Ok((Some(data), Some(next)));
                }
                Position::default()
            }
            1 => Position::new(0, start.key.clone()),
            _ => return Err(ReadError::Usage),
        };
        let filter = RelationFilter {
            state: p.state,
            evidence,
            ..Default::default()
        };
        let page = graph::relation_counts(snap, &filter, &start, limit)?;
        data.by_relation = page.items;
        data.projection = snap.projection();
        Ok((Some(data), page.next.map(|pos| Position::new(1, pos.key))))
    })
    .map(|(mut data, cursor)| {
        data.next_cursor = cursor;
        Reply::ok(data)
    })
}
