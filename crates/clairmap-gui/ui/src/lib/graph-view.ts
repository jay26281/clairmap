// 图谱视图（G5，gui.md 第 6.8 节）的模型：从 `relation list --entity` 的结果拼出画布上的节点与边，
// 不依赖渲染库，便于测试。画布上要显示的节点超过阈值时，新来的邻居按大类收成汇总节点（D135），点开再展开。

import type { GraphState, RelationEndpoint, RelationSummary } from "./commands";

/** 画布上同时显示的节点上限，超过就先按大类聚合（gui.md 第 6.8 节）。 */
export const GROUP_THRESHOLD = 2000;

export interface EntityNode {
  kind: "entity";
  id: string;
  type: string;
  label: string;
  /** 已经取过它的邻居。 */
  expanded: boolean;
  /** 起点（从实体页进来的那个）。 */
  seed: boolean;
}

/** 按大类收起的一组邻居：属于某个已展开的节点，点开再把成员放到画布上。 */
export interface GroupNode {
  kind: "group";
  id: string;
  owner: string;
  category: string;
  /** 收起的关系，展开时用它们把成员与边加回来。 */
  members: RelationSummary[];
}

export type ViewNode = EntityNode | GroupNode;

export interface ViewEdge {
  /** 聚合关系的 ID（`relation show` 用它）；汇总边是 `grp:` 开头。 */
  id: string;
  source: string;
  target: string;
  /** 关系类型；汇总边为 null。 */
  type: string | null;
  state: GraphState | null;
  /** 聚合的基础关系数，或汇总边收起的关系数。 */
  count: number;
}

export interface GraphView {
  nodes: Map<string, ViewNode>;
  edges: Map<string, ViewEdge>;
}

export function emptyView(): GraphView {
  return { nodes: new Map(), edges: new Map() };
}

export function entityCount(view: GraphView): number {
  let count = 0;
  for (const node of view.nodes.values()) {
    if (node.kind === "entity") {
      count += 1;
    }
  }
  return count;
}

function addEntity(view: GraphView, endpoint: RelationEndpoint): void {
  if (!view.nodes.has(endpoint.id)) {
    view.nodes.set(endpoint.id, { kind: "entity", id: endpoint.id, type: endpoint.type, label: endpoint.label, expanded: false, seed: false });
  }
}

function addRelation(view: GraphView, relation: RelationSummary): void {
  addEntity(view, relation.from);
  addEntity(view, relation.to);
  view.edges.set(relation.id, {
    id: relation.id,
    source: relation.from.id,
    target: relation.to.id,
    type: relation.type,
    state: relation.state,
    count: relation.base_edge_count ?? 1,
  });
}

/** 放上起点（还没取邻居）。 */
export function addSeed(view: GraphView, endpoint: RelationEndpoint): void {
  addEntity(view, endpoint);
  const node = view.nodes.get(endpoint.id);
  if (node?.kind === "entity") {
    node.seed = true;
  }
}

/**
 * 把一个节点的邻居（它的关系）加到画布上。已经在画布上的邻居直接连边；新邻居如果会让节点数超过阈值，
 * 就按大类收成汇总节点（每个大类一个，连一条汇总边）。返回新加的实体数与收起的关系数。
 */
export function addNeighborhood(
  view: GraphView,
  center: string,
  relations: RelationSummary[],
  categoryOf: (type: string) => string,
  threshold = GROUP_THRESHOLD,
): { added: number; grouped: number } {
  const node = view.nodes.get(center);
  if (node?.kind === "entity") {
    node.expanded = true;
  }
  const known: RelationSummary[] = [];
  const fresh = new Map<string, RelationSummary[]>();
  for (const relation of relations) {
    const other = relation.from.id === center ? relation.to : relation.from;
    if (view.nodes.has(other.id)) {
      known.push(relation);
    } else {
      const list = fresh.get(other.id) ?? [];
      list.push(relation);
      fresh.set(other.id, list);
    }
  }
  for (const relation of known) {
    addRelation(view, relation);
  }
  let added = 0;
  let grouped = 0;
  if (entityCount(view) + fresh.size <= threshold) {
    for (const list of fresh.values()) {
      for (const relation of list) {
        addRelation(view, relation);
      }
      added += 1;
    }
    return { added, grouped };
  }
  // 超过阈值：新邻居按大类收起
  const groups = new Map<string, RelationSummary[]>();
  for (const [other, list] of fresh) {
    const first = list[0];
    if (!first) {
      continue;
    }
    const endpoint = first.from.id === other ? first.from : first.to;
    const category = categoryOf(endpoint.type) || "—";
    const members = groups.get(category) ?? [];
    members.push(...list);
    groups.set(category, members);
  }
  for (const [category, members] of groups) {
    const id = `grp:${center}:${category}`;
    const existing = view.nodes.get(id);
    const all = existing?.kind === "group" ? [...existing.members, ...members] : members;
    view.nodes.set(id, { kind: "group", id, owner: center, category, members: all });
    view.edges.set(id, { id, source: center, target: id, type: null, state: null, count: all.length });
    grouped += members.length;
  }
  return { added, grouped };
}

/** 一个汇总节点里有几个不同的实体。 */
export function groupSize(group: GroupNode): number {
  const ids = new Set<string>();
  for (const relation of group.members) {
    ids.add(relation.from.id === group.owner ? relation.to.id : relation.from.id);
  }
  return ids.size;
}

/** 展开汇总节点：成员能放下就全部放回画布并去掉汇总；放不下返回 false，画布不变。 */
export function expandGroup(view: GraphView, groupId: string, threshold = GROUP_THRESHOLD): boolean {
  const group = view.nodes.get(groupId);
  if (group?.kind !== "group") {
    return false;
  }
  if (entityCount(view) + groupSize(group) > threshold) {
    return false;
  }
  view.nodes.delete(groupId);
  view.edges.delete(groupId);
  for (const relation of group.members) {
    addRelation(view, relation);
  }
  return true;
}

/** 从画布上拿掉一个节点及与它相连的边，以及它名下的汇总节点。 */
export function removeNode(view: GraphView, id: string): void {
  view.nodes.delete(id);
  for (const [edgeId, edge] of view.edges) {
    if (edge.source === id || edge.target === id) {
      view.edges.delete(edgeId);
      const target = view.nodes.get(edge.target);
      if (target?.kind === "group" && target.owner === id) {
        view.nodes.delete(target.id);
      }
    }
  }
}
