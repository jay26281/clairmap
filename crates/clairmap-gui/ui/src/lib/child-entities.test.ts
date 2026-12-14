import { describe, expect, it } from "vitest";

import { addPage, emptySummary } from "./child-entities";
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
