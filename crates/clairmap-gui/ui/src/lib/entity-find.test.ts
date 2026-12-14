import { describe, expect, it } from "vitest";

import type { RelationSummary } from "./commands";
import { filterByValue, relatedOf, sortEntities } from "./entity-find";

const row = (label: string, evidence_count: number, confidence = 0.5, degree = 0, normalized?: string) => ({ label, evidence_count, confidence, degree, normalized });

describe("实体页的查找与排序", () => {
  it("按值找：显示值或规范值里含有，不分大小写", () => {
    const items = [row("10.12.23.10", 3), row("DBA_HuangYanRan", 2, 0.5, 0, "dba_huangyanran"), row("coredb01", 1)];
    expect(filterByValue(items, "10.12").map((item) => item.label)).toEqual(["10.12.23.10"]);
    expect(filterByValue(items, " huangyan ").map((item) => item.label)).toEqual(["DBA_HuangYanRan"]);
    expect(filterByValue(items, "")).toHaveLength(3);
  });

  it("排序：出现次数、值、置信度、相连关系数", () => {
    const items = [row("b", 2, 0.9, 1), row("a", 5, 0.3, 4), row("c", 2, 0.6, 0)];
    expect(sortEntities(items, "evidence").map((item) => item.label)).toEqual(["a", "b", "c"]);
    expect(sortEntities(items, "value").map((item) => item.label)).toEqual(["a", "b", "c"]);
    expect(sortEntities(items, "confidence").map((item) => item.label)).toEqual(["b", "c", "a"]);
    expect(sortEntities(items, "degree").map((item) => item.label)).toEqual(["a", "b", "c"]);
  });

  it("口令所属的主机与账号：取相连关系的另一端，去重，跳过已退役的", () => {
    const rel = (id: string, from: [string, string, string], to: [string, string, string], retired = false): RelationSummary =>
      ({ id, type: "credential_of", from: { id: from[0], type: from[1], label: from[2] }, to: { id: to[0], type: to[1], label: to[2] }, retired }) as unknown as RelationSummary;
    const relations = [
      rel("r1", ["p1", "credential", "x"], ["h1", "host", "coredb01"]),
      rel("r2", ["a1", "account", "sys"], ["p1", "credential", "x"]),
      rel("r3", ["p1", "credential", "x"], ["h1", "host", "coredb01"]),
      rel("r4", ["p1", "credential", "x"], ["h2", "host", "old01"], true),
      rel("r5", ["p1", "credential", "x"], ["d1", "document", "doc"]),
    ];
    expect(relatedOf(relations, "p1")).toEqual({ hosts: ["coredb01"], accounts: ["sys"] });
    expect(relatedOf([], "p1")).toEqual({ hosts: [], accounts: [] });
  });
});
