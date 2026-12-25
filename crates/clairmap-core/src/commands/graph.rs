//! 图谱可视化的只读入口，沿用实体与关系的快照、游标和入口限制。

use std::sync::LazyLock;

use clairmap_contracts::graph::{
    DEFAULT_MAX_NODES, GraphNeighbors, GraphNeighborsParams, GraphSummary, GraphSummaryParams,
    MAX_NODES, MAX_STARTS,
};
use clairmap_contracts::ontology::{RelationType, Status};
use serde_json::json;

use super::entity::{
    CURSOR, DOC, LIMIT, ReadCommand, STATE, check_id, entity_counts, page_limit, read, read_detail,
    selected_types, type_choices,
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
    read_detail(
        engine,
        request,
        &p.entity,
        |snap, _| {
            let result =
                graph::neighbors(snap, &p.entity, depth, &types, p.state, max_nodes as usize)?;
            Ok(result.map(|data| (data, None)))
        },
        |_, _| {},
    )
}

fn summary(engine: &Engine, p: GraphSummaryParams) -> Result<Reply<GraphSummary>, CommandError> {
    let limit = page_limit(p.limit)?;
    // 首页只核对一小批证据。需要完整计数的调用方可沿游标用所给页长继续。
    let limit = if p.cursor.is_none() {
        limit.min(50)
    } else {
        limit
    };
    // 只有不带筛选的首页给全项目总数。
    let whole = p.cursor.is_none() && p.doc.is_none() && p.state.is_none();
    let request = ReadCommand {
        name: "graph.summary",
        list: true,
        project: p.project.as_deref(),
        cursor: p.cursor.as_deref(),
        scope: json!({"state":p.state}),
    };
    let mut totals = None;
    let read = read(engine, request, p.doc.as_deref(), |snap, docs, start| {
        let evidence = EvidenceFilter {
            documents: docs,
            ..Default::default()
        };
        let mut data = GraphSummary {
            by_type: Vec::new(),
            by_category: Vec::new(),
            by_relation: Vec::new(),
            total_entities: None,
            total_relations: None,
            next_cursor: None,
            projection: snap.projection(),
        };
        if p.state == Some(Status::Rejected) {
            return Ok((Some(data), None));
        }

        // 两条键集都在同一个读快照内向前推进，首页即可同时给节点和边的统计。
        // 空串表示该键集从头开始，短横线表示已读完。
        let (nodes, edges) = match (start.segment, start.key.as_slice()) {
            (0, []) => ("", ""),
            (0, [nodes]) => (nodes.as_str(), ""),
            (1, []) => ("-", ""),
            (1, [edges]) => ("-", edges.as_str()),
            (2 | 3, [nodes, edges]) => (nodes.as_str(), edges.as_str()),
            _ => return Err(ReadError::Usage),
        };
        let position = |id: &str| {
            Position::new(
                0,
                if id.is_empty() {
                    Vec::new()
                } else {
                    vec![id.to_owned()]
                },
            )
        };
        let next_key = |next: Option<Position>| {
            next.map_or_else(
                || "-".to_owned(),
                |p| p.key.into_iter().next().unwrap_or_default(),
            )
        };
        let edges_first = start.segment == 3;
        let mut node_key = nodes.to_owned();
        let mut edge_key = edges.to_owned();
        for relations in [edges_first, !edges_first] {
            if snap.page_yielded() {
                break;
            }
            if relations {
                if edges == "-" {
                    continue;
                }
                let filter = RelationFilter {
                    state: p.state,
                    evidence: EvidenceFilter {
                        documents: docs,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let page = graph::relation_counts(snap, &filter, &position(edges), limit)?;
                data.by_relation = page.items;
                edge_key = next_key(page.next);
            } else if nodes != "-" {
                let page =
                    resolve::entity_stats_page(snap, &position(nodes), limit, &evidence, p.state)?;
                (data.by_type, data.by_category) = entity_counts(page.items);
                node_key = next_key(page.next);
            }
        }
        data.projection = snap.projection();
        if whole {
            let found = graph::totals(snap)?;
            if let graph::Totals::Ready(entities, relations) = found {
                data.total_entities = Some(entities);
                data.total_relations = Some(relations);
            }
            totals = Some(found);
        }
        let next = (node_key != "-" || edge_key != "-")
            .then(|| Position::new(if edges_first { 2 } else { 3 }, vec![node_key, edge_key]));
        Ok((Some(data), next))
    });
    let (mut data, cursor, project) = read?;
    data.next_cursor = cursor;
    let current = data.projection.state == clairmap_contracts::entity::ProjectionState::Current;
    // 界面另从流水线状态里取，不重复弹。
    if engine.via == clairmap_contracts::audit::Via::Cli && current {
        let advice = match totals {
            Some(graph::Totals::Pending) => Some(("graph.totals_pending", "全项目总数还在算。")),
            Some(graph::Totals::Unavailable) => Some((
                "graph.totals_unavailable",
                "这一版图谱数不出全项目总数：有的证据已经失效，或有的条目出处太多。资料或图谱有变动以后会自动再数。",
            )),
            _ => None,
        };
        if let Some((code, message)) = advice {
            engine.push_advice(
                clairmap_contracts::cli::CommandAdvice::new(code, message)
                    .with_param("project", project),
            );
        }
    }
    Ok(Reply::ok(data))
}
