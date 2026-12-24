// 实体页的查找、排序与“口令落在哪”（试用评测第 4 节第 5 条）。
//
// 查找、排序、关联都由核心在整个项目里做（`entity.list` 的 `query`、`sort`、`include_related`，核心 #120）：
// 界面只把排序的选项换成核心的取值，把关联摘要整理成显示用的样子。

import type { EntityRelated, RelationEndpoint } from "./commands";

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
  /** 太多，没数完：不写“另 N 个”。 */
  incomplete: boolean;
}

/**
 * 账号是带作用域的实体：同一个用户名挂在不同的主机或系统上就是不同的账号（ontology.md 第 2 节），
 * 所以不按显示值去重，每个账号带上所属的系统一起显示，如 `mro_app @ mro-db01`。
 * 系统取自规范值 `用户名@系统标识` 最后一个 `@` 之后；规范值没带或作用域未定（`?doc:` 开头）时只写用户名，照实列出多条。
 */
export function accountText(end: Pick<RelationEndpoint, "label" | "normalized">): string {
  const normalized = end.normalized ?? "";
  const at = normalized.lastIndexOf("@");
  if (normalized === "" || normalized.startsWith("?doc:") || at <= 0 || at === normalized.length - 1) {
    return end.label;
  }
  return `${end.label} @ ${normalized.slice(at + 1)}`;
}

/** 样例逐个列出（各是不同的实体，不去重）；“另 N 个”按实体数算。 */
export function relatedOf(related: EntityRelated): Related {
  return {
    hosts: related.hosts.map((end) => end.label),
    moreHosts: Math.max(0, related.host_count - related.hosts.length),
    accounts: related.accounts.map(accountText),
    moreAccounts: Math.max(0, related.account_count - related.accounts.length),
    incomplete: related.counts_incomplete === true,
  };
}
