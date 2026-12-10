// 实体与关系（G4）的小工具：证据怎么换成阅读器的定位。

import type { EntityStats, GraphEvidence } from "./commands";
import type { DocTarget } from "./state.svelte";

/** 证据在阅读器里的定位：主区间在前、附加区间按原顺序在后。原证据不可核对或没有位置时没有入口（返回 null）。 */
export function evidenceTarget(item: GraphEvidence): DocTarget | null {
  if (item.unavailable || !item.block_id || !item.span) {
    return null;
  }
  return {
    query: "",
    evidence: {
      mention: item.mention_id,
      generation: item.evidence_generation,
      pieces: [{ block_id: item.block_id, span: item.span }, ...(item.parts ?? [])],
    },
  };
}

/** 实体计数沿游标链最多翻这么多页（每页至多 1000 个实体）；超过了按不完整处理。 */
export const STATS_MAX_PAGES = 200;

export interface EntityTotals {
  total: number;
  /** 按实体类型的计数。 */
  byType: Map<string, number>;
  /** 走完了游标链，并且每一页的图谱投影都是最新的：只有这时才是完整总数。 */
  complete: boolean;
}

/**
 * 从首页沿同一游标链逐页求和 `entity stats`（核心只给本页计数，空页也可能有下一页）。
 * 某一页取不到时：一页都没取到返回 null；已取到的照样返回，但不算完整。
 */
export async function sumEntityStats(
  fetchPage: (cursor?: string) => Promise<EntityStats | null>,
  maxPages = STATS_MAX_PAGES,
): Promise<EntityTotals | null> {
  const totals: EntityTotals = { total: 0, byType: new Map(), complete: true };
  let cursor: string | undefined;
  for (let page = 0; ; page += 1) {
    if (page >= maxPages) {
      totals.complete = false;
      return totals;
    }
    const stats = await fetchPage(cursor);
    if (stats === null) {
      if (page === 0) {
        return null;
      }
      totals.complete = false;
      return totals;
    }
    totals.total += stats.page_count;
    for (const entry of stats.by_type) {
      totals.byType.set(entry.type, (totals.byType.get(entry.type) ?? 0) + entry.count);
    }
    if (stats.projection.state !== "current") {
      totals.complete = false;
    }
    if (!stats.next_cursor) {
      return totals;
    }
    cursor = stats.next_cursor;
  }
}

/** 计数怎么写：不完整时写成“至少”（N+），不把它当总数。 */
export function countText(count: number, complete: boolean): string {
  return complete ? String(count) : `${count}+`;
}

/**
 * 聚合关系的证据按所属的基础关系分段（核心先按基础 ID 再按证据键分页，同一基础关系的证据相邻）。
 * 实体证据没有基础关系，整段归在 null 下。
 */
export function evidenceByBase(items: GraphEvidence[]): { base: string | null; items: GraphEvidence[] }[] {
  const groups: { base: string | null; items: GraphEvidence[] }[] = [];
  for (const item of items) {
    const base = item.base_relation_id ?? null;
    const last = groups[groups.length - 1];
    if (last && last.base === base) {
      last.items.push(item);
    } else {
      groups.push({ base, items: [item] });
    }
  }
  return groups;
}

/** 长 ID 的简写（前 8 位 … 后 4 位），完整的放在提示里。 */
export function shortId(id: string): string {
  return id.length > 16 ? `${id.slice(0, 8)}…${id.slice(-4)}` : id;
}
