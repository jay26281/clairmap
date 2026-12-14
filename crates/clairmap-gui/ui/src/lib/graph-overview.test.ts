// REQ: GRF-005
import { describe, expect, it } from "vitest";

import type { GraphSummary } from "./commands";
import { connect, fullCounts, loadCategory, loadSummary, streamSummary, sumSummary, wantedCounts } from "./graph-overview";
import type { Caller } from "./graph-source";

const projection = { state: "current" } as GraphSummary["projection"];
const scope = <P extends object>(params: P): P => params;

function page(extra: Partial<GraphSummary>): GraphSummary {
  return { by_category: [], by_type: [], by_relation: [], projection, ...extra };
}

describe("graph overview", () => {
  it("sums graph summary pages: nodes first, then edges, possibly split across pages", () => {
    const totals = sumSummary([
      page({ by_category: [{ category: "device", count: 3 }, { category: "network", count: 1 }] }),
      page({
        by_category: [{ category: "device", count: 2 }],
        by_relation: [{ from_category: "device", type: "runs_on", to_category: "network", count: 4 }],
      }),
      page({ by_relation: [{ from_category: "device", type: "runs_on", to_category: "network", count: 1 }] }),
    ]);
    expect(totals.entities).toBe(6);
    expect(totals.categories.get("device")).toBe(5);
    expect(totals.relations).toEqual([{ from_category: "device", type: "runs_on", to_category: "network", count: 5 }]);
  });

  it("follows the cursor and says when it stopped early", async () => {
    let calls = 0;
    const call: Caller = async <T,>() => {
      calls += 1;
      const data = page({ by_category: [{ category: "pii", count: 1 }], next_cursor: "c" });
      return { ok: true, data: data as T, notices: [], suggestions: [] };
    };
    const result = await loadSummary(call, scope, 3);
    expect(calls).toBe(3);
    expect(result.complete).toBe(false);
    expect(result.totals?.entities).toBe(3);
  });

  it("lists a category with the type filter and connects entities in batches of 50", async () => {
    const seen: { name: string; params: Record<string, unknown> }[] = [];
    const call: Caller = async <T,>(name: string, params: object) => {
      seen.push({ name, params: params as Record<string, unknown> });
      if (name === "entity.list") {
        const items = [{ id: "ent_a", type: "host", label: "a", degree: 2 }];
        return { ok: true, data: { items, projection } as T, notices: [], suggestions: [] };
      }
      return { ok: true, data: { nodes: [], edges: [], truncated: false, projection } as T, notices: [], suggestions: [] };
    };
    const listed = await loadCategory(call, scope, "device", ["host", "device_id"], 10);
    expect(listed.entities).toEqual([{ id: "ent_a", type: "host", label: "a", category: "device", degree: 2 }]);
    expect(seen[0]?.params).toMatchObject({ category: "device", type: ["host", "device_id"], limit: 10 });

    seen.length = 0;
    await connect(call, scope, Array.from({ length: 120 }, (_, index) => `ent_${index}`));
    expect(seen.map((entry) => (entry.params.entity as string[]).length)).toEqual([50, 50, 20]);
    expect(seen[0]?.params).toMatchObject({ depth: 1 });
  });

  it("with types selected, a category counts only those types", () => {
    const totals = sumSummary([
      page({
        by_category: [{ category: "credential", count: 67 }, { category: "pii", count: 5 }],
        by_type: [{ type: "password", count: 7 }, { type: "private_key", count: 60 }, { type: "phone", count: 5 }],
      }),
    ]);
    const categoryOf = (type: string): string | undefined => ({ password: "credential", private_key: "credential", phone: "pii" })[type];
    expect([...wantedCounts(totals, [], ["password"], categoryOf)]).toEqual([["credential", 7]]);
    expect([...wantedCounts(totals, ["pii"], [], categoryOf)]).toEqual([["pii", 5]]);
    expect([...wantedCounts(totals, ["pii"], ["password"], categoryOf)]).toEqual([]);
    expect([...wantedCounts(totals, [], [], categoryOf)]).toEqual([["credential", 67], ["pii", 5]]);
  });
});

describe("progressive overview", () => {
  const pages = (n: number): Caller =>
    (async <T,>(_name: string, params: object) => {
      const cursor = (params as { cursor?: string }).cursor;
      const index = cursor ? Number(cursor) : 0;
      const data = page({ by_category: [{ category: "pii", count: 1 }], ...(index + 1 < n ? { next_cursor: String(index + 1) } : {}) });
      return { ok: true, data: data as T, notices: [], suggestions: [] };
    }) as Caller;

  it("reports every page with the running totals and whether more is coming", async () => {
    const seen: [number, number, boolean][] = [];
    const result = await streamSummary(pages(3), scope, (totals, _page, count, more) => {
      seen.push([count, totals.entities, more]);
    }, () => true);
    expect(seen).toEqual([
      [1, 1, true],
      [2, 2, true],
      [3, 3, false],
    ]);
    expect(result.complete).toBe(true);
    expect(result.cancelled).toBe(false);
  });

  it("stops asking for more pages once cancelled", async () => {
    let calls = 0;
    const inner = pages(10);
    const counting: Caller = (async (...args: Parameters<Caller>) => {
      calls += 1;
      return inner(...args);
    }) as Caller;
    let live = true;
    const result = await streamSummary(counting, scope, (_totals, _page, count) => {
      if (count === 2) {
        live = false;
      }
    }, () => live);
    expect(calls).toBe(2);
    expect(result.cancelled).toBe(true);
    expect(result.totals?.entities).toBe(2);
  });

  it("uses the full counts only when the core gives both", () => {
    expect(fullCounts(page({ total_entities: 573, total_relations: 101 }))).toEqual({ entities: 573, relations: 101 });
    expect(fullCounts(page({ total_entities: 573 }))).toBeNull();
    expect(fullCounts(page({}))).toBeNull();
  });
});
