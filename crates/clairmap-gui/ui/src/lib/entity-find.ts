// 实体页的查找、排序与“口令落在哪”（试用评测第 4 节第 5 条）。
//
// - 按值找、排序：核心的 entity.list 接受 `query`、`sort` 时交给核心（整个项目）；不接受时只在已列出的这一页里找、排，界面写明。
// - 口令一类的秘密值：列表里直接给出它所属的主机与账号（相连关系的另一端），没有关系就标“未关联”，
//   这样“找出所有明文口令及其主机”在列表上一步可达。

import type { EntitySummary, RelationSummary } from "./commands";

export type EntitySort = "evidence" | "value" | "confidence" | "degree";
export const ENTITY_SORTS: readonly EntitySort[] = ["evidence", "value", "confidence", "degree"];

/** 查找用的规整：去首尾空白、小写、空白合并。 */
function fold(text: string): string {
  return text.trim().toLowerCase().replace(/\s+/g, " ");
}

/** 按值找（显示值或规范值里含有这段文字）。空查询原样返回。 */
export function filterByValue<T extends Pick<EntitySummary, "label" | "normalized">>(items: readonly T[], query: string): T[] {
  const wanted = fold(query);
  if (wanted === "") {
    return [...items];
  }
  return items.filter((item) => fold(item.label).includes(wanted) || (item.normalized != null && fold(item.normalized).includes(wanted)));
}

/** 排序：出现次数、值、置信度、相连关系数，都从多到少（值按字典序）；同值按显示值稳定排。 */
export function sortEntities<T extends Pick<EntitySummary, "label" | "evidence_count" | "confidence" | "degree">>(items: readonly T[], key: EntitySort): T[] {
  const byLabel = (a: T, b: T): number => a.label.localeCompare(b.label, "zh-CN");
  const sorted = [...items];
  switch (key) {
    case "value":
      return sorted.sort(byLabel);
    case "confidence":
      return sorted.sort((a, b) => b.confidence - a.confidence || byLabel(a, b));
    case "degree":
      return sorted.sort((a, b) => (b.degree ?? 0) - (a.degree ?? 0) || byLabel(a, b));
    default:
      return sorted.sort((a, b) => b.evidence_count - a.evidence_count || byLabel(a, b));
  }
}

/** 口令所属的主机与账号：相连关系另一端里的主机类（主机、IP、业务系统、服务）与账号。 */
export const HOST_TYPES: readonly string[] = ["host", "ip", "business_system", "service"];
export const ACCOUNT_TYPES: readonly string[] = ["account"];

export interface Related {
  hosts: string[];
  accounts: string[];
}

export function relatedOf(relations: readonly RelationSummary[], entity: string): Related {
  const hosts: string[] = [];
  const accounts: string[] = [];
  for (const relation of relations) {
    if (relation.retired) {
      continue;
    }
    const other = relation.from.id === entity ? relation.to : relation.to.id === entity ? relation.from : null;
    if (!other) {
      continue;
    }
    if (HOST_TYPES.includes(other.type) && !hosts.includes(other.label)) {
      hosts.push(other.label);
    } else if (ACCOUNT_TYPES.includes(other.type) && !accounts.includes(other.label)) {
      accounts.push(other.label);
    }
  }
  return { hosts, accounts };
}
