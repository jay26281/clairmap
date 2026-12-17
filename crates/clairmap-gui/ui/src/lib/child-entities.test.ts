import { describe, expect, it } from "vitest";

import { addPage, collectSummary, emptySummary } from "./child-entities";
import type { EntityList, EntitySummary } from "./commands";

function entity(id: string, type: string, in_document?: boolean): EntitySummary {
  return {
    id,
    type,
    identity_kind: "exact",
    label: id,
    state: "candidate",
    sources: [],
    confidence: 0.9,
    evidence_count: 1,
    retired: false,
    ...(in_document === undefined ? {} : { in_document }),
  } as EntitySummary;
}

function page(items: EntitySummary[], extra: Partial<EntityList> = {}): EntityList {
  return { items, projection: { state: "current" }, ...extra } as EntityList;
}

describe("子件里的实体：本件与仅子件", () => {
  it("沿游标把每页的计数相加；按类型只数仅在子件里的", () => {
    let acc = addPage(emptySummary(), page([entity("a", "host", true), entity("b", "account", false)], { document_count: 1, descendants_only_count: 1 }), true);
    acc = addPage(acc, page([entity("c", "account", false), entity("d", "host", true)], { document_count: 1, descendants_only_count: 1 }), false);
    expect(acc).toMatchObject({ total: 4, own: 2, onlyChildren: 2, split: true });
    expect(acc.byType).toEqual({ account: 2 });
  });

  it("页上没有计数字段时按逐项的 in_document 数", () => {
    const acc = addPage(emptySummary(), page([entity("a", "host", true), entity("b", "host", false), entity("c", "url", false)]), true);
    expect(acc).toMatchObject({ total: 3, own: 1, onlyChildren: 2, split: true });
    expect(acc.byType).toEqual({ host: 1, url: 1 });
  });

  it("旧核心没有新字段：只有合计，按类型数全部", () => {
    let acc = addPage(emptySummary(), page([entity("a", "host"), entity("b", "url")], { next_cursor: "c1" }), true);
    acc = addPage(acc, page([entity("c", "host")]), false);
    expect(acc).toEqual({ total: 3, own: null, onlyChildren: null, byType: { host: 2, url: 1 }, split: false });
  });

  it("空的最后一页带零计数也照常相加", () => {
    let acc = addPage(emptySummary(), page([entity("a", "host", false)], { document_count: 0, descendants_only_count: 1 }), true);
    acc = addPage(acc, page([], { document_count: 0, descendants_only_count: 0 }), false);
    expect(acc).toMatchObject({ total: 1, own: 0, onlyChildren: 1, split: true });
  });
});

describe("子件汇总在离开页面后停下（BUG-10）", () => {
  it("prv_004_child_summary_stops_when_left：组件不在了就不再翻下一页", async () => {
    let calls = 0;
    let wanted = true;
    const fetchPage = async (cursor: string | undefined) => {
      calls += 1;
      wanted = false; // 第一页回来之前页面就关了
      return { ok: true, data: page([entity(`e${calls}`, "host")], { next_cursor: `c${calls}` }) } as const;
    };
    const result = await collectSummary(fetchPage, () => wanted);
    expect(calls).toBe(1);
    expect(result).toBe(null);
  });

  it("页面一直在：沿游标翻到没有游标为止", async () => {
    let calls = 0;
    const fetchPage = async () => {
      calls += 1;
      return { ok: true, data: page([entity(`e${calls}`, "host")], calls < 3 ? { next_cursor: `c${calls}` } : {}) } as const;
    };
    const result = await collectSummary(fetchPage, () => true);
    expect(calls).toBe(3);
    expect(result).toMatchObject({ total: 3, capped: false });
  });
});
