// 图谱视图（G5，gui.md 第 6.8 节）的模型：从邻域（`graph neighbors`，或旧的 `relation list --entity`）与总览
// （`graph summary`）的结果拼出画布上的节点与边，不依赖渲染库，便于测试。画布上要显示的节点超过阈值时，
// 新来的邻居按大类收成汇总节点（D135），点开再展开；总览超过阈值时先按大类聚合，点开一个大类再放它的实体。

import type { GraphNodeInfo, GraphState, RelationEndpoint, RelationSummary } from "./commands";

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
  /** 大类的标识（`graph neighbors` 给出；旧的来源没有）。 */
  category?: string;
  /** 相连的聚合边数（`graph neighbors` 或 `entity list` 给出）。 */
  degree?: number;
  /** 最近一次 `graph neighbors` 说它还有几个邻居没列出来。 */
  remaining?: number;
  /** 相连的边太多，没数完：`degree` 与 `remaining` 都是“至少”。 */
  incomplete?: boolean;
}

/** 总览里的一个大类：还没放出它的实体；点开再放。 */
export interface CategoryNode {
  kind: "category";
  id: string;
  category: string;
  /** 这个大类的实体数。 */
  count: number;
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

export type ViewNode = EntityNode | GroupNode | CategoryNode;

export interface ViewEdge {
  /** 聚合关系的 ID（`relation show` 用它）；汇总边是 `grp:` 开头。 */
  id: string;
  source: string;
  target: string;
  /** 关系类型；汇总边与大类之间的边为 null。 */
  type: string | null;
  /** 大类之间的边：包含的关系类型（按条数从多到少）。 */
  types?: string[];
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

/** 记下 `graph neighbors` 给的节点信息（大类、相连的边数）；画布上还没有的节点不加。 */
export function setNodeInfo(
  view: GraphView,
  nodes: readonly (Pick<GraphNodeInfo, "id" | "category" | "degree"> & { remaining_neighbors?: number; counts_incomplete?: boolean })[],
): void {
  for (const info of nodes) {
    const node = view.nodes.get(info.id);
    if (node?.kind === "entity") {
      node.category = info.category;
      node.degree = info.degree;
      node.incomplete = info.counts_incomplete === true;
      if (info.remaining_neighbors !== undefined) {
        node.remaining = info.remaining_neighbors;
      }
    }
  }
}

/**
 * 节点上写“展开 N 个邻居”的 N：展开过的为 0；`graph neighbors` 说过还有几个邻居没列出来就用它（`exact`）；
 * 否则只知道还有几条相连的关系没放上画布（相连边数减去画布上连着它的边）。同一个邻居可能有几种关系，
 * 这个数不等于邻居数，所以 `exact` 为假：界面写“还有 N 条关系”，不写成 N 个邻居。不知道边数时为 null。
 * 相连的边太多、没数完时 `atLeast` 为真，N 是“至少”，为 0 也不代表没有。
 */
export function expandable(view: GraphView, id: string): { count: number; exact: boolean; atLeast?: true } | null {
  const node = view.nodes.get(id);
  if (node?.kind !== "entity") {
    return null;
  }
  if (node.expanded) {
    return { count: 0, exact: true };
  }
  if (node.remaining !== undefined) {
    return node.incomplete ? { count: node.remaining, exact: false, atLeast: true } : { count: node.remaining, exact: true };
  }
  const hidden = hiddenEdges(view, id);
  return hidden === null ? null : { count: hidden, exact: false };
}

/** 一个节点还有几条相连的关系没放到画布上：相连的边数减去画布上连着它的边；不知道边数时为 null。 */
export function hiddenEdges(view: GraphView, id: string): number | null {
  const node = view.nodes.get(id);
  if (node?.kind !== "entity" || node.degree === undefined) {
    return null;
  }
  let shown = 0;
  for (const edge of view.edges.values()) {
    if (edge.type !== null && (edge.source === id || edge.target === id)) {
      shown += 1;
    }
  }
  return Math.max(0, node.degree - shown);
}

/** 放上实体（不连边），已有的只补信息。 */
export function addEntities(view: GraphView, entities: readonly (RelationEndpoint & { category?: string; degree?: number })[]): number {
  let added = 0;
  for (const entity of entities) {
    if (!view.nodes.has(entity.id)) {
      added += 1;
    }
    addEntity(view, entity);
    const node = view.nodes.get(entity.id);
    if (node?.kind === "entity") {
      node.category = entity.category ?? node.category;
      node.degree = entity.degree ?? node.degree;
    }
  }
  return added;
}

/** 只加两端都已在画布上的关系（总览放出实体之后连它们之间的边）。返回加了几条。 */
export function addInduced(view: GraphView, relations: readonly RelationSummary[]): number {
  let added = 0;
  for (const relation of relations) {
    const from = view.nodes.get(relation.from.id);
    const to = view.nodes.get(relation.to.id);
    if (from?.kind === "entity" && to?.kind === "entity") {
      if (!view.edges.has(relation.id)) {
        added += 1;
      }
      addRelation(view, relation);
    }
  }
  return added;
}

/** 总览：每个大类一个节点，大类之间按关系连边（同一对大类的各种关系合成一条，写总数）。会先清空画布。 */
export function setOverview(
  view: GraphView,
  categories: ReadonlyMap<string, number>,
  relations: readonly { from_category: string; type: string; to_category: string; count: number }[],
): void {
  view.nodes.clear();
  view.edges.clear();
  for (const [category, count] of categories) {
    if (count > 0) {
      const id = `cat:${category}`;
      view.nodes.set(id, { kind: "category", id, category, count });
    }
  }
  const pairs = new Map<string, { source: string; target: string; count: number; types: Map<string, number> }>();
  for (const relation of relations) {
    const source = `cat:${relation.from_category}`;
    const target = `cat:${relation.to_category}`;
    // 大类内部的关系不画成自环（太乱），在检视器里说
    if (source === target || !view.nodes.has(source) || !view.nodes.has(target)) {
      continue;
    }
    const key = `${source}>${target}`;
    const pair = pairs.get(key) ?? { source, target, count: 0, types: new Map<string, number>() };
    pair.count += relation.count;
    pair.types.set(relation.type, (pair.types.get(relation.type) ?? 0) + relation.count);
    pairs.set(key, pair);
  }
  for (const [key, pair] of pairs) {
    const id = `catedge:${key}`;
    const types = [...pair.types.entries()].sort((a, b) => b[1] - a[1]).map(([type]) => type);
    view.edges.set(id, { id, source: pair.source, target: pair.target, type: null, types, state: null, count: pair.count });
  }
}

/** 拿掉一个大类节点（它的实体放出来之前）与连着它的大类边。 */
export function removeCategory(view: GraphView, category: string): void {
  removeNode(view, `cat:${category}`);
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
 * 把一个节点的邻域加到画布上（一跳时关系都连着它，两跳时还有邻居之间、邻居与二跳节点之间的关系）。
 * 两端已经在画布上的直接连边；新节点如果会让节点数超过阈值，就只留连着这个节点的关系、按大类收成汇总节点
 * （每个大类一个，连一条汇总边），二跳的部分丢掉（`dropped` 是丢掉的关系数）。
 */
export function addNeighborhood(
  view: GraphView,
  center: string,
  relations: RelationSummary[],
  categoryOf: (type: string) => string,
  threshold = GROUP_THRESHOLD,
): { added: number; grouped: number; dropped: number } {
  const node = view.nodes.get(center);
  if (node?.kind === "entity") {
    node.expanded = true;
  }
  const freshIds = new Set<string>();
  for (const relation of relations) {
    for (const end of [relation.from, relation.to]) {
      if (!view.nodes.has(end.id)) {
        freshIds.add(end.id);
      }
    }
  }
  let added = 0;
  let grouped = 0;
  let dropped = 0;
  if (entityCount(view) + freshIds.size <= threshold) {
    for (const relation of relations) {
      addRelation(view, relation);
    }
    return { added: freshIds.size, grouped, dropped };
  }
  // 超过阈值：连着这个节点、另一端已在画布上的照常连；另一端是新节点的按大类收起；不连着它的（二跳）丢掉
  const fresh = new Map<string, RelationSummary[]>();
  for (const relation of relations) {
    if (relation.from.id !== center && relation.to.id !== center) {
      dropped += 1;
      continue;
    }
    const other = relation.from.id === center ? relation.to : relation.from;
    if (view.nodes.has(other.id)) {
      addRelation(view, relation);
    } else {
      const list = fresh.get(other.id) ?? [];
      list.push(relation);
      fresh.set(other.id, list);
    }
  }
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
  return { added, grouped, dropped };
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
// 大类节点也用它拿掉（连着它的大类边一起去掉）。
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
