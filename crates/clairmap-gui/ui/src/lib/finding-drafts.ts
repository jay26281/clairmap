// 发现页的处置草稿与批量名单（gui.md 第 13.36 节）：单条与批量各用各的草稿，批量名单记下勾选时的样子。
// 这里只放不依赖界面状态的纯函数，页面（pages/Findings.svelte）调用它们，测试直接测它们。
import type { Disposition, DispositionReason, FindingItem, FindingState, Severity } from "./findings";

/**
 * 批量名单里的一条：勾选时记下等级、标题、编号、状态与处置。名单不从当前这一页推出来，
 * 所以翻页、换页、重读之后不在本页的条目照样留在名单里（跨页批量照旧能发）。
 */
export interface PickedEntry {
  id: string;
  severity: Severity;
  title: string;
  state: FindingState;
  disposition?: { disposition: Disposition; reason?: DispositionReason };
}

/** 一条发现在勾选这一刻的样子。 */
export function pickEntry(item: FindingItem): PickedEntry {
  return {
    id: item.id,
    severity: item.severity,
    title: item.title,
    state: item.state,
    ...(item.disposition ? { disposition: { ...item.disposition } } : {}),
  };
}

/** 勾选或取消勾选一条。 */
export function togglePicked(list: readonly PickedEntry[], item: FindingItem): PickedEntry[] {
  return list.some((entry) => entry.id === item.id) ? list.filter((entry) => entry.id !== item.id) : [...list, pickEntry(item)];
}

/** 从名单里移除一条。 */
export function removePicked(list: readonly PickedEntry[], id: string): PickedEntry[] {
  return list.filter((entry) => entry.id !== id);
}

/** 名单里的编号（交给 decideParams）。 */
export function pickedIds(list: readonly PickedEntry[]): string[] {
  return list.map((entry) => entry.id);
}

/** 名单里有几条不在当前这一页。 */
export function offPageCount(list: readonly PickedEntry[], page: readonly FindingItem[] | undefined): number {
  const shown = new Set((page ?? []).map((entry) => entry.id));
  return list.filter((entry) => !shown.has(entry.id)).length;
}
