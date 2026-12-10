// REQ: GRF-005
import { describe, expect, it } from "vitest";

import type { RelationList, RelationSummary } from "./commands";
import { relationListSource, type Caller } from "./graph-source";

const rel = (id: string): RelationSummary => ({
  id,
  type: "runs_on",
  from: { id: "h1", type: "host", label: "h1" },
  to: { id: `x${id}`, type: "ip", label: id },
  state: "confirmed",
  sources: ["rule"],
  confidence: 1,
  evidence_count: 1,
  retired: false,
});

function fake(pages: RelationList[], seen: object[]): Caller {
  return (async (name: string, params: object) => {
    seen.push({ name, ...params });
    if (name === "entity.show") {
      return { ok: true, data: { entity: { id: "h1", type: "host", label: "主机一" } } };
    }
    const index = (params as { cursor?: string }).cursor ? Number((params as { cursor: string }).cursor) : 0;
    return { ok: true, data: pages[index] };
  }) as Caller;
}

describe("relationListSource", () => {
  it("pages relation list for one entity and reports the projection", async () => {
    const seen: object[] = [];
    const source = relationListSource(
      fake([
        { items: [rel("a")], next_cursor: "1", projection: { state: "current" } },
        { items: [rel("b")], projection: { state: "pending", pending: 2 } },
      ], seen),
      (params) => ({ ...params, project: "p1" }),
    );
    const result = await source.neighbors("h1");
    expect(result.relations.map((relation) => relation.id)).toEqual(["a", "b"]);
    expect(result.projection).toEqual({ state: "pending", pending: 2 });
    expect(result.truncated).toBe(false);
    expect(seen).toEqual([
      { name: "relation.list", entity: "h1", limit: 1000, project: "p1" },
      { name: "relation.list", entity: "h1", limit: 1000, cursor: "1", project: "p1" },
    ]);
    expect((await source.seed("h1")).endpoint).toEqual({ id: "h1", type: "host", label: "主机一" });
  });

  it("stops at the page cap and says it was truncated", async () => {
    const source = relationListSource(
      fake([
        { items: [rel("a")], next_cursor: "1", projection: { state: "current" } },
        { items: [rel("b")], next_cursor: "2", projection: { state: "current" } },
      ], []),
      (params) => params,
      1,
    );
    const result = await source.neighbors("h1");
    expect(result.relations).toHaveLength(1);
    expect(result.truncated).toBe(true);
  });
});
