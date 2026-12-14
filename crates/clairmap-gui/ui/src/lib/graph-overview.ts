// 图谱的全项目总览（G5，gui.md 第 6.8 节）：`graph summary` 沿游标求和得到各大类的实体数与大类之间的关系数；
// 实体不多（不超过阈值）时直接放出全部实体，多了先按大类聚合，点开一个大类再用 `entity list --category` 放它的实体。
// 放出来的实体之间的边用 `graph neighbors`（一跳，起点每批 50 个）取，只连两端都在画布上的。

import type { EntityList, GraphNeighbors, GraphNodeInfo, GraphSummary, ProjectionStatus, RelationEndpoint, RelationSummary } from "./commands";
import type { Caller, Failure } from "./graph-source";

type Scope = <P extends object>(params: P) => P;

/** `graph summary` 求和后的结果。 */
export interface SummaryTotals {
  /** 大类 → 实体数（按 by_category 求和）。 */
  categories: Map<string, number>;
  /** 实体类型 → 实体数（按 by_type 求和；按类型筛选时用它算各大类符合的数）。 */
  types: Map<string, number>;
  /** （起点大类、关系类型、终点大类）→ 聚合关系数。 */
  relations: { from_category: string; type: string; to_category: string; count: number }[];
  /** 实体总数。 */
  entities: number;
  projection: ProjectionStatus | null;
}

/** 把多页 `graph summary` 的计数加起来（一页里可能只有节点或只有边的一部分）。 */
export function sumSummary(pages: readonly GraphSummary[]): SummaryTotals {
  const categories = new Map<string, number>();
  const types = new Map<string, number>();
  const relations = new Map<string, { from_category: string; type: string; to_category: string; count: number }>();
  let projection: ProjectionStatus | null = null;
  for (const page of pages) {
    for (const entry of page.by_category) {
      categories.set(entry.category, (categories.get(entry.category) ?? 0) + entry.count);
    }
    for (const entry of page.by_type) {
      types.set(entry.type, (types.get(entry.type) ?? 0) + entry.count);
    }
    for (const entry of page.by_relation) {
      const key = `${entry.from_category}|${entry.type}|${entry.to_category}`;
      const sum = relations.get(key) ?? { ...entry, count: 0 };
      sum.count += entry.count;
      relations.set(key, sum);
    }
    projection = page.projection;
  }
  let entities = 0;
  for (const count of categories.values()) {
    entities += count;
  }
  return { categories, types, relations: [...relations.values()], entities, projection };
}

/** 一次总览最多翻多少页（每页 1000 项）；再多就按已经数到的显示，并说明不全。 */
export const SUMMARY_PAGES = 200;

export async function loadSummary(call: Caller, scope: Scope, maxPages = SUMMARY_PAGES): Promise<{ totals: SummaryTotals | null; complete: boolean; error: Failure }> {
  const pages: GraphSummary[] = [];
  let cursor: string | undefined;
  do {
    const outcome = await call<GraphSummary>("graph.summary", scope({ limit: 1000, ...(cursor ? { cursor } : {}) }));
    if (!outcome.ok || !outcome.data) {
      return { totals: pages.length > 0 ? sumSummary(pages) : null, complete: false, error: outcome.error ?? null };
    }
    pages.push(outcome.data);
    cursor = outcome.data.next_cursor;
  } while (cursor && pages.length < maxPages);
  return { totals: sumSummary(pages), complete: cursor === undefined, error: null };
}

/** 首页带着的全图计数（核心给了才有，名字见 `GraphSummary`）。 */
export function fullCounts(page: GraphSummary): { entities: number; relations: number } | null {
  return typeof page.total_entities === "number" && typeof page.total_relations === "number"
    ? { entities: page.total_entities, relations: page.total_relations }
    : null;
}

/**
 * 逐页取 `graph summary`，每到一页回调一次（带上到目前为止的合计），让画布边到边补（渐进加载）。
 * `live()` 为假时（用户重新载入、清空、切走页面）不再发后续请求。
 */
export async function streamSummary(
  call: Caller,
  scope: Scope,
  onPage: (totals: SummaryTotals, page: GraphSummary, pages: number, more: boolean) => void | Promise<void>,
  live: () => boolean,
  maxPages = SUMMARY_PAGES,
): Promise<{ totals: SummaryTotals | null; complete: boolean; error: Failure; cancelled: boolean }> {
  const pages: GraphSummary[] = [];
  let cursor: string | undefined;
  do {
    const outcome = await call<GraphSummary>("graph.summary", scope({ limit: 1000, ...(cursor ? { cursor } : {}) }));
    if (!live()) {
      return { totals: pages.length > 0 ? sumSummary(pages) : null, complete: false, error: null, cancelled: true };
    }
    if (!outcome.ok || !outcome.data) {
      return { totals: pages.length > 0 ? sumSummary(pages) : null, complete: false, error: outcome.error ?? null, cancelled: false };
    }
    pages.push(outcome.data);
    cursor = outcome.data.next_cursor;
    await onPage(sumSummary(pages), outcome.data, pages.length, cursor !== undefined && pages.length < maxPages);
    if (!live()) {
      return { totals: sumSummary(pages), complete: false, error: null, cancelled: true };
    }
  } while (cursor && pages.length < maxPages);
  return { totals: sumSummary(pages), complete: cursor === undefined, error: null, cancelled: false };
}

/** 一个大类的实体（可再按类型筛），最多 `limit` 个。 */
export async function loadCategory(
  call: Caller,
  scope: Scope,
  category: string,
  types: readonly string[],
  limit: number,
): Promise<{ entities: (RelationEndpoint & { category: string; degree?: number })[]; more: boolean; error: Failure }> {
  const entities: (RelationEndpoint & { category: string; degree?: number })[] = [];
  let cursor: string | undefined;
  do {
    const page = Math.min(1000, limit - entities.length);
    const outcome = await call<EntityList>(
      "entity.list",
      scope({ category, limit: page, ...(types.length > 0 ? { type: [...types] } : {}), ...(cursor ? { cursor } : {}) }),
    );
    if (!outcome.ok || !outcome.data) {
      return { entities, more: false, error: outcome.error ?? null };
    }
    for (const item of outcome.data.items) {
      entities.push({ id: item.id, type: item.type, label: item.label, category, degree: item.degree });
    }
    cursor = outcome.data.next_cursor;
  } while (cursor && entities.length < limit);
  return { entities, more: cursor !== undefined, error: null };
}

/** 起点每批多少个（`graph neighbors` 的上限是 50）。 */
export const CONNECT_BATCH = 50;

/** 取这些实体一跳内的关系与节点信息，调用方只连两端都在画布上的。 */
export async function connect(
  call: Caller,
  scope: Scope,
  ids: readonly string[],
): Promise<{ relations: RelationSummary[]; nodes: GraphNodeInfo[]; error: Failure }> {
  const relations = new Map<string, RelationSummary>();
  const nodes = new Map<string, GraphNodeInfo>();
  for (let start = 0; start < ids.length; start += CONNECT_BATCH) {
    const batch = ids.slice(start, start + CONNECT_BATCH);
    const outcome = await call<GraphNeighbors>("graph.neighbors", scope({ entity: batch, depth: 1, max_nodes: 5000 }));
    if (!outcome.ok || !outcome.data) {
      return { relations: [...relations.values()], nodes: [...nodes.values()], error: outcome.error ?? null };
    }
    for (const relation of outcome.data.edges) {
      relations.set(relation.id, relation);
    }
    for (const node of outcome.data.nodes) {
      nodes.set(node.id, node);
    }
  }
  return { relations: [...relations.values()], nodes: [...nodes.values()], error: null };
}

/**
 * 总览里每个大类要显示的实体数：没选类型时是整个大类的数；选了类型时只算这些类型（例如“凭据与密钥”只算选中的口令类型）。
 * `categoryOf` 给出实体类型所属大类的标识；只保留 `categories` 里（筛选允许）的大类。
 */
export function wantedCounts(
  totals: Pick<SummaryTotals, "categories" | "types">,
  categories: readonly string[],
  types: readonly string[],
  categoryOf: (type: string) => string | undefined,
): Map<string, number> {
  const allowed = (code: string): boolean => categories.length === 0 || categories.includes(code);
  if (types.length === 0) {
    return new Map([...totals.categories].filter(([code]) => allowed(code)));
  }
  const counts = new Map<string, number>();
  for (const type of types) {
    const code = categoryOf(type);
    const count = totals.types.get(type) ?? 0;
    if (code !== undefined && allowed(code) && count > 0) {
      counts.set(code, (counts.get(code) ?? 0) + count);
    }
  }
  return counts;
}
