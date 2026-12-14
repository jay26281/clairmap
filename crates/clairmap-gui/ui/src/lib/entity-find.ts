// 实体页的查找、排序与“口令落在哪”（试用评测第 4 节第 5 条）。
//
// 查找、排序、关联都由核心在整个项目里做（`entity.list` 的 `query`、`sort`、`include_related`，核心 #120）：
// 界面只把排序的选项换成核心的取值，把关联摘要整理成显示用的样子。

import type { EntityRelated } from "./commands";

/** 界面上的排序选项。 */
export type EntitySort = "evidence" | "value" | "confidence" | "degree";
export const ENTITY_SORTS: readonly EntitySort[] = ["evidence", "value", "confidence", "degree"];

/** 核心的排序取值：值按字典序升序，其余从多到少。 */
export function coreSortKey(key: EntitySort): string {
  return key === "value" ? "value_asc" : `${key}_desc`;
}

/** 口令所属的主机与账号：至多 3 个的样例，另外还有多少个。 */
export interface Related {
  hosts: string[];
  moreHosts: number;
  accounts: string[];
  moreAccounts: number;
}

/** 样例按显示值去重（几个实体可能同名，如还没合并的同一账号）；“另 N 个”按实体数算。 */
export function relatedOf(related: EntityRelated): Related {
  const labels = (ends: EntityRelated["hosts"]): string[] => [...new Set(ends.map((end) => end.label))];
  return {
    hosts: labels(related.hosts),
    moreHosts: Math.max(0, related.host_count - related.hosts.length),
    accounts: labels(related.accounts),
    moreAccounts: Math.max(0, related.account_count - related.accounts.length),
  };
}
