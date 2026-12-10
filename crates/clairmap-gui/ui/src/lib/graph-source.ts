// 图谱的数据来源（G5）：画布与视图模型只认这里的接口，取数据的命令可以换。
// 核心有 `graph neighbors`（#61）时用它：一跳或两跳、带每个节点的大类与相连边数；没有时退回旧的实现：
// 起点 `entity show`，邻居 `relation list --entity`（逐页取，只有一跳）。按能力发现选用，画布不用改。

import type {
  CommandName,
  EntityShow,
  GraphNeighbors,
  GraphNodeInfo,
  ProjectionStatus,
  RelationEndpoint,
  RelationList,
  RelationSummary,
} from "./commands";
import type { Outcome } from "./ipc";

export type Failure = { code: string; message: string; hint?: string } | null;

export interface Seed {
  endpoint: RelationEndpoint | null;
  /** 起点相连的聚合边数（`entity show` 给出时）。 */
  degree?: number;
  error: Failure;
  /** 起点尚待确认（投影进行中）时的覆盖状态：没有起点，也不是错误。 */
  projection?: ProjectionStatus | null;
}

export interface Neighborhood {
  /** 邻域里的（聚合）关系，端点带 ID、类型与标签；两跳时也有不连着起点的。 */
  relations: RelationSummary[];
  /** 节点信息（大类、相连边数）；旧的来源没有。 */
  nodes: GraphNodeInfo[];
  /** 图谱投影的状态；不是 current 时邻居可能不全。 */
  projection: ProjectionStatus | null;
  /** 关系太多，只取了前面的。 */
  truncated: boolean;
  error: Failure;
}

export interface GraphSource {
  /** 能不能两跳展开。 */
  readonly twoHop: boolean;
  seed(id: string): Promise<Seed>;
  neighbors(id: string, depth?: 1 | 2): Promise<Neighborhood>;
}

export type Caller = <T>(name: CommandName, params: object) => Promise<Outcome<T>>;

/** 一个节点的邻居最多翻这么多页（每页 1000 项）。 */
export const NEIGHBOR_PAGES = 5;

/** 用 `entity show` 与 `relation list --entity` 取数据；`scope` 给参数加上当前项目。 */
async function seedFromShow(call: Caller, scope: <P extends object>(params: P) => P, id: string): Promise<Seed> {
  const shown = await call<EntityShow>("entity.show", scope({ id, limit: 1 }));
  if (!shown.ok || !shown.data) {
    return { endpoint: null, error: shown.error ?? null, projection: shown.projection ?? null };
  }
  const entity = shown.data.entity;
  return { endpoint: { id: entity.id, type: entity.type, label: entity.label }, degree: entity.degree, error: null };
}

/** 一次邻域最多取多少个节点（含起点；核心缺省 500，上限 5000）。 */
export const NEIGHBOR_NODES = 500;

/** 用 `graph neighbors`：一跳或两跳，节点上限 `maxNodes`。 */
export function graphNeighborsSource(call: Caller, scope: <P extends object>(params: P) => P, maxNodes = NEIGHBOR_NODES): GraphSource {
  return {
    twoHop: true,
    seed: (id) => seedFromShow(call, scope, id),
    async neighbors(id, depth = 1) {
      const outcome = await call<GraphNeighbors>("graph.neighbors", scope({ entity: [id], depth, max_nodes: maxNodes }));
      if (!outcome.ok || !outcome.data) {
        return { relations: [], nodes: [], projection: outcome.projection ?? null, truncated: false, error: outcome.error ?? null };
      }
      const data = outcome.data;
      return { relations: data.edges, nodes: data.nodes, projection: data.projection, truncated: data.truncated, error: null };
    },
  };
}

export function relationListSource(call: Caller, scope: <P extends object>(params: P) => P, maxPages = NEIGHBOR_PAGES): GraphSource {
  return {
    twoHop: false,
    seed: (id) => seedFromShow(call, scope, id),
    async neighbors(id) {
      const relations: RelationSummary[] = [];
      let projection: ProjectionStatus | null = null;
      let cursor: string | undefined;
      let pages = 0;
      let error: Failure = null;
      do {
        const outcome = await call<RelationList>("relation.list", scope({ entity: id, limit: 1000, ...(cursor ? { cursor } : {}) }));
        if (!outcome.ok || !outcome.data) {
          error = outcome.error ?? null;
          cursor = undefined;
          break;
        }
        relations.push(...outcome.data.items);
        projection = outcome.data.projection;
        cursor = outcome.data.next_cursor;
        pages += 1;
      } while (cursor && pages < maxPages);
      return { relations, nodes: [], projection, truncated: cursor !== undefined, error };
    },
  };
}
