// 图谱的数据来源（G5）：画布与视图模型只认这里的接口，取数据的命令可以换。
// 现在用现有的只读命令：起点 `entity show`，邻居 `relation list --entity`（逐页取）。
// 核心补上 `graph neighbors` 后另写一个实现（把它的边换成同样的 RelationSummary），按能力发现选用，画布不用改。

import type { CommandName, EntityShow, ProjectionStatus, RelationEndpoint, RelationList, RelationSummary } from "./commands";
import type { Outcome } from "./ipc";

export type Failure = { code: string; message: string; hint?: string } | null;

export interface Seed {
  endpoint: RelationEndpoint | null;
  error: Failure;
}

export interface Neighborhood {
  /** 与这个节点相连的（聚合）关系，端点带 ID、类型与标签。 */
  relations: RelationSummary[];
  /** 图谱投影的状态；不是 current 时邻居可能不全。 */
  projection: ProjectionStatus | null;
  /** 关系太多，只取了前面的。 */
  truncated: boolean;
  error: Failure;
}

export interface GraphSource {
  seed(id: string): Promise<Seed>;
  neighbors(id: string): Promise<Neighborhood>;
}

export type Caller = <T>(name: CommandName, params: object) => Promise<Outcome<T>>;

/** 一个节点的邻居最多翻这么多页（每页 1000 项）。 */
export const NEIGHBOR_PAGES = 5;

/** 用 `entity show` 与 `relation list --entity` 取数据；`scope` 给参数加上当前项目。 */
export function relationListSource(call: Caller, scope: <P extends object>(params: P) => P, maxPages = NEIGHBOR_PAGES): GraphSource {
  return {
    async seed(id) {
      const shown = await call<EntityShow>("entity.show", scope({ id, limit: 1 }));
      if (!shown.ok || !shown.data) {
        return { endpoint: null, error: shown.error ?? null };
      }
      const entity = shown.data.entity;
      return { endpoint: { id: entity.id, type: entity.type, label: entity.label }, error: null };
    },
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
      return { relations, projection, truncated: cursor !== undefined, error };
    },
  };
}
