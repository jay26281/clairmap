// 实体与关系（G4）的小工具：证据怎么换成阅读器的定位。

import type { EntityStats, GraphEvidence, LocateWindow } from "./commands";
import type { ExcerptParts } from "./search";
import { excerptParts } from "./search";
import type { DocTarget } from "./state.svelte";

/**
 * 证据在阅读器里的定位：主区间在前、附加区间按原顺序在后。原证据不可核对或没有位置时没有入口（返回 null）。
 * `step` 每次点击递增：同一条证据再点一次也重新定位、重新钉住（与引用一样，gui.md 第 13.23 节）。
 */
export function evidenceTarget(item: GraphEvidence, step?: number): DocTarget | null {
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
    ...(step !== undefined ? { step } : {}),
  };
}

/** 数实体总数一页这么多个：正在翻的一页不能中断，别的读取都等它，所以取得小。 */
export const STATS_PAGE = 250;

/** 实体计数沿游标链最多翻这么多页（合 20 万个实体）；超过了按不完整处理。 */
export const STATS_MAX_PAGES = 800;

/** 翻过这么多才先写出来（“1,000+”）；后台还在往下做时，第一页就取这么多，取完就停。 */
export const STATS_ENOUGH = 1000;

export interface EntityTotals {
  total: number;
  /** 按实体类型的计数。 */
  byType: Map<string, number>;
  /** 还在往下数，这是目前数到的；数完那次不带。 */
  counting?: true;
  /** 走完了游标链，并且每一页的图谱投影都是最新的：只有这时才是完整总数。 */
  complete: boolean;
}

/**
 * 从首页沿同一游标链逐页求和 `entity stats`（核心只给本页计数，空页也可能有下一页）。
 * 某一页取不到时：一页都没取到返回 null；已取到的照样返回，但不算完整。
 * `enough`：翻完一页、后面还有时，拿目前数到的问一次，为真就到此为止，也不算完整。
 */
export async function sumEntityStats(
  fetchPage: (cursor?: string) => Promise<EntityStats | null>,
  maxPages = STATS_MAX_PAGES,
  enough: (soFar: EntityTotals) => boolean = () => false,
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
    if (enough(totals)) {
      totals.complete = false;
      return totals;
    }
    cursor = stats.next_cursor;
  }
}

/** 不是准数时说明为什么：还在数，或图谱还在更新。 */
export function partialHint(totals: EntityTotals): "graph.count.counting" | "graph.count.partial" | null {
  return totals.counting ? "graph.count.counting" : totals.complete ? null : "graph.count.partial";
}

/** 计数怎么写：不完整时写成“至少”（N+），不把它当总数。 */
export function countText(count: number, complete: boolean): string {
  return complete ? count.toLocaleString() : `${count.toLocaleString()}+`;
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

/**
 * 证据取原文片段时 `doc locate` 的参数，照契约 `DocLocateParams::from_evidence`：按提及定位，
 * 并带上证据当时的解析代、主块与提及载荷修订，核心据此判断原文是不是还是那一版（不拿新内容冒充）。
 * 证据已退役、不可核对、没有区间或缺修订的写入方时没有片段（返回 null）。
 */
export function locateParams(evidence: GraphEvidence, project: string | null): Record<string, unknown> | null {
  if (evidence.unavailable || evidence.retired || !evidence.span || evidence.span.start >= evidence.span.end) {
    return null;
  }
  if (!evidence.block_id || !evidence.payload_revision_by) {
    return null;
  }
  return {
    ...(project ? { project } : {}),
    document: evidence.document_id,
    mention: evidence.mention_id,
    expect_generation: evidence.evidence_generation,
    expect_block: evidence.block_id,
    expect_mention_hlc: `${evidence.payload_revision.wall_ms}:${evidence.payload_revision.counter}`,
    expect_mention_by: evidence.payload_revision_by,
    limit: 1,
  };
}

/** 一段原文窗口切成命中前、命中、命中后；区间超出片段的部分截到片段里，与片段不相交时整段不标。 */
export function windowParts(window: LocateWindow): ExcerptParts | null {
  const excerpt = window.excerpt;
  const range = window.ranges[0];
  const match =
    range && range.end > excerpt.start && range.start < excerpt.end
      ? { start: Math.max(range.start, excerpt.start), end: Math.min(range.end, excerpt.end) }
      : null;
  return excerptParts({ excerpt, match });
}
