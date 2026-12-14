// 资料检视器“子件里的实体”的汇总（gui.md 第 13.41 节）：沿 `entity.list --doc --descendants` 的游标逐页相加。
// 核心 #139 起每页带本件与仅子件的计数（`document_count`、`descendants_only_count`）和逐项的 `in_document`；
// 本件与子件都有证据的实体只算本件。旧核心没有这些字段时只有合计，不分本件与子件。

import type { EntityList } from "./commands";

export interface ChildSummary {
  total: number;
  /** 由本件提供证据的实体数；核心没给时为 null。 */
  own: number | null;
  /** 仅在子件里有证据的实体数；核心没给时为 null。 */
  onlyChildren: number | null;
  /** 按类型的计数：能区分时只数仅在子件里的（本件的实体上面已经列出），否则数全部。 */
  byType: Record<string, number>;
  /** 能否区分本件与仅子件。 */
  split: boolean;
}

export function emptySummary(): ChildSummary {
  return { total: 0, own: null, onlyChildren: null, byType: {}, split: false };
}

/**
 * 把一页加进汇总（`first` 为第一页）。一页上有计数字段就用它，没有时按逐项的 `in_document` 数；
 * 两者都没有就只算合计。核心的各页口径一致，中途不会从能区分变成不能。
 */
export function addPage(summary: ChildSummary, page: EntityList, first: boolean): ChildSummary {
  const base = first ? emptySummary() : summary;
  const items = page.items;
  const counted = page.document_count !== undefined && page.descendants_only_count !== undefined;
  const marked = items.length > 0 && items.every((item) => item.in_document !== undefined);
  const split = (first || base.split) && (counted || marked);
  const byType = { ...base.byType };
  for (const item of items) {
    if (!split || item.in_document !== true) {
      byType[item.type] = (byType[item.type] ?? 0) + 1;
    }
  }
  if (!split) {
    return { total: base.total + items.length, own: null, onlyChildren: null, byType, split: false };
  }
  const own = counted ? page.document_count! : items.filter((item) => item.in_document === true).length;
  const only = counted ? page.descendants_only_count! : items.length - own;
  return { total: base.total + items.length, own: (base.own ?? 0) + own, onlyChildren: (base.onlyChildren ?? 0) + only, byType, split: true };
}
