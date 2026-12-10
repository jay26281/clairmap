// REQ: GRF-005
import { describe, expect, it } from "vitest";

import type { GraphSummary } from "./commands";
import { connect, loadCategory, loadSummary, sumSummary, wantedCounts } from "./graph-overview";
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
