//! 同一投影快照内的邻域与总览。统计只使用核实后的规范实体与聚合关系。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use clairmap_contracts::graph::{GraphNeighbors, GraphNode, GraphRelationCount};
use clairmap_contracts::ontology::{EntityCategory, RelationType, Status};

use super::read::{Adjacent, MAX_GRAPH_BYTES, RelationFilter, adjacency_for, relation_page_with};
use crate::infra::db::SqlError;
use crate::modules::resolve::{
    self, MAX_SCAN, MAX_SUMMARY_SCAN, Page, Position, ReadError, ReadResult, Snapshot,
};

pub(crate) fn neighbors(
    snap: &Snapshot<'_, '_>,
    starts: &[String],
    depth: u32,
    types: &[RelationType],
    state: Option<Status>,
    max_nodes: usize,
) -> ReadResult<Option<GraphNeighbors>> {
    let mut roots = BTreeSet::new();
    for id in starts {
        snap.check_budget()?;
        let Some(item) = resolve::endpoint(snap, id)?
            .filter(|item| !item.retired && item.state != Status::Rejected)
        else {
            return Ok(None);
        };
        roots.insert(item.id);
    }
    if roots.len() > max_nodes {
        return Err(ReadError::Usage);
    }

    let mut selected: HashSet<_> = roots.iter().cloned().collect();
    let mut queue: VecDeque<_> = roots.into_iter().map(|id| (id, 0)).collect();
    let mut nodes = Vec::new();
    let mut edges = BTreeMap::new();
    let mut visible: HashMap<String, HashSet<String>> = HashMap::new();
    // 没数完的节点：已见到的邻居，与先不放出的边（只聚合了一部分）。
    let mut partial: HashMap<String, HashSet<String>> = HashMap::new();
    let mut partial_edges = BTreeMap::new();
    let mut bytes = 0;
    const NODE_BATCH: usize = 64;
    while let Some(&(_, distance)) = queue.front() {
        let len = queue
            .iter()
            .take(NODE_BATCH)
            .take_while(|(_, d)| *d == distance)
            .count();
        let layer: Vec<_> = queue.drain(..len).map(|(id, _)| id).collect();
        let ids: Vec<_> = layer.iter().map(String::as_str).collect();
        let mut adjacent = adjacency_for(snap, &ids, types, state)?;
        for id in layer {
            let (entity, entity_state) = resolve::live_relation_endpoint(snap, &id)?
                .ok_or_else(|| SqlError::row_shape(0))?;
            let Adjacent {
                edges: incident,
                complete,
            } = adjacent.remove(&id).ok_or_else(|| SqlError::row_shape(0))?;
            let degree = incident.len() as u64;
            let mut distinct = HashSet::new();
            for edge in incident {
                let other = if edge.from.id == id {
                    &edge.to
                } else {
                    &edge.from
                };
                distinct.insert(other.id.clone());
                if distance < depth
                    && selected.len() < max_nodes
                    && selected.insert(other.id.clone())
                {
                    queue.push_back((other.id.clone(), distance + 1));
                }
                if !complete {
                    // 同组的边可能还有没读到的。另一端数全时由它给出完整的一条，否则最后补这一条。
                    if selected.contains(&other.id) {
                        partial_edges.entry(edge.id.clone()).or_insert(edge);
                    }
                    continue;
                }
                // 若另一端稍后加入，它被扫描时仍能找到这条边。
                if selected.contains(&other.id) && !edges.contains_key(&edge.id) {
                    visible
                        .entry(id.clone())
                        .or_default()
                        .insert(other.id.clone());
                    visible
                        .entry(other.id.clone())
                        .or_default()
                        .insert(id.clone());
                    charge_output(&mut bytes, &edge)?;
                    edges.insert(edge.id.clone(), edge);
                }
            }
            let node = GraphNode {
                id,
                entity_type: entity.entity_type,
                category: entity.entity_type.category(),
                label: entity.label,
                state: entity_state,
                degree,
                remaining_neighbors: distinct.len() as u64,
                counts_incomplete: !complete,
                evidence_incomplete: entity.evidence_incomplete,
            };
            if !complete {
                partial.insert(node.id.clone(), distinct);
            }
            charge_output(&mut bytes, &node)?;
            nodes.push((node, distance));
        }
    }

    for (id, edge) in partial_edges {
        if let std::collections::btree_map::Entry::Vacant(entry) = edges.entry(id) {
            let (from, to) = (&edge.from.id, &edge.to.id);
            visible.entry(from.clone()).or_default().insert(to.clone());
            visible.entry(to.clone()).or_default().insert(from.clone());
            charge_output(&mut bytes, &edge)?;
            entry.insert(edge);
        }
    }

    let mut truncated = false;
    let nodes = nodes
        .into_iter()
        .map(|(mut node, distance)| {
            if let Some(neighbors) = visible.remove(&node.id) {
                node.remaining_neighbors = match partial.get(&node.id) {
                    // 别的节点可能带出它还没数到的邻居。
                    Some(seen) => seen.difference(&neighbors).count() as u64,
                    None => node.remaining_neighbors - neighbors.len() as u64,
                };
            }
            truncated |= node.counts_incomplete;
            truncated |= distance < depth && node.remaining_neighbors > 0;
            node
        })
        .collect();
    snap.check_budget()?;
    Ok(Some(GraphNeighbors {
        nodes,
        edges: edges.into_values().collect(),
        truncated,
        skipped_entity_ids: snap.skipped_entities(),
        projection: snap.projection(),
    }))
}

fn charge_output(bytes: &mut usize, value: &impl serde::Serialize) -> ReadResult<()> {
    *bytes += serde_json::to_vec(value)
        .map_err(|_| SqlError::row_shape(0))?
        .len()
        + 1;
    if *bytes > MAX_GRAPH_BYTES {
        return Err(ReadError::Budget);
    }
    Ok(())
}

pub(crate) fn relation_counts(
    snap: &Snapshot<'_, '_>,
    filter: &RelationFilter<'_>,
    start: &Position,
    limit: u32,
) -> ReadResult<Page<GraphRelationCount>> {
    let scan = limit.clamp(MAX_SCAN, MAX_SUMMARY_SCAN);
    let page = relation_page_with(snap, filter, start, limit, scan, |relation| {
        (
            relation.from.entity_type.category(),
            relation.relation_type,
            relation.to.entity_type.category(),
        )
    })?;
    let mut counts = HashMap::<(EntityCategory, RelationType, EntityCategory), u64>::new();
    for key in page.items {
        *counts.entry(key).or_default() += 1;
    }
    let mut items: Vec<_> = counts
        .into_iter()
        .map(
            |((from_category, relation_type, to_category), count)| GraphRelationCount {
                from_category,
                relation_type,
                to_category,
                count,
            },
        )
        .collect();
    items.sort_unstable_by_key(|item| {
        let order = RelationType::ALL
            .iter()
            .position(|ty| ty == &item.relation_type);
        (item.from_category, order, item.to_category)
    });
    Ok(Page {
        items,
        next: page.next,
    })
}
