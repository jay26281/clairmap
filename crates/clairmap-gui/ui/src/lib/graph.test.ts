// REQ: GRF-001
import { describe, expect, it } from "vitest";

import type { EntityStats, GraphEvidence } from "./commands";
import { countText, evidenceByBase, evidenceTarget, shortId, sumEntityStats } from "./graph";

const base: GraphEvidence = {
  mention_id: "men_1",
  document_id: "doc_1",
  block_id: "blk_a",
  span: { start: 3, end: 9 },
  parts: [{ block_id: "blk_b", span: { start: 0, end: 4 } }],
  role: "direct",
  source: "rule",
  evidence_generation: 2,
  retired: false,
  unavailable: false,
};

describe("evidenceTarget", () => {
  it("keeps the main span first, then the extra parts, with the evidence generation", () => {
    expect(evidenceTarget(base)).toEqual({
      query: "",
      evidence: {
        mention: "men_1",
        generation: 2,
        pieces: [
          { block_id: "blk_a", span: { start: 3, end: 9 } },
          { block_id: "blk_b", span: { start: 0, end: 4 } },
        ],
      },
    });
  });

  it("gives no entry for evidence that can no longer be checked or has no position", () => {
    expect(evidenceTarget({ ...base, unavailable: true })).toBeNull();
    expect(evidenceTarget({ ...base, block_id: undefined })).toBeNull();
    expect(evidenceTarget({ ...base, span: undefined })).toBeNull();
  });
});

// REQ: ERS-002
describe("sumEntityStats", () => {
  const current = { state: "current" } as const;
  const page = (count: number, types: [string, number][], next?: string, projection: EntityStats["projection"] = current): EntityStats => ({
    page_count: count,
    by_type: types.map(([type, n]) => ({ type, count: n })),
    by_category: [],
    ...(next ? { next_cursor: next } : {}),
    projection,
  });

  it("follows the cursor chain, empty pages included, and sums per type", async () => {
    const pages: Record<string, EntityStats> = {
      "": page(3, [["ip", 2], ["domain", 1]], "c1"),
      c1: page(0, [], "c2"),
      c2: page(2, [["ip", 2]]),
    };
    const seen: (string | undefined)[] = [];
    const totals = await sumEntityStats(async (cursor) => {
      seen.push(cursor);
      return pages[cursor ?? ""] ?? null;
    });
    expect(seen).toEqual([undefined, "c1", "c2"]);
    expect(totals?.total).toBe(5);
    expect(totals?.byType.get("ip")).toBe(4);
    expect(totals?.byType.get("domain")).toBe(1);
    expect(totals?.complete).toBe(true);
  });

  it("is not a complete total while the projection is unfinished, a page fails, or the page cap is hit", async () => {
    const pending = await sumEntityStats(async () => page(1, [["ip", 1]], undefined, { state: "pending", pending: 2 }));
    expect(pending?.complete).toBe(false);

    const failed = await sumEntityStats(async (cursor) => (cursor ? null : page(1, [["ip", 1]], "c1")));
    expect(failed).toMatchObject({ total: 1, complete: false });

    expect(await sumEntityStats(async () => null)).toBeNull();

    const capped = await sumEntityStats(async () => page(1, [["ip", 1]], "again"), 3);
    expect(capped).toMatchObject({ total: 3, complete: false });
  });

  it("writes an incomplete count as a lower bound", () => {
    expect(countText(5, true)).toBe("5");
    expect(countText(5, false)).toBe("5+");
  });
});

describe("evidenceByBase", () => {
  it("keeps adjacent evidence of one base relation together, in order", () => {
    const groups = evidenceByBase([
      { ...base, mention_id: "m1", base_relation_id: "rel_a" },
      { ...base, mention_id: "m2", base_relation_id: "rel_a" },
      { ...base, mention_id: "m3", base_relation_id: "rel_b" },
    ]);
    expect(groups.map((group) => [group.base, group.items.map((item) => item.mention_id)])).toEqual([
      ["rel_a", ["m1", "m2"]],
      ["rel_b", ["m3"]],
    ]);
    expect(evidenceByBase([base]).map((group) => group.base)).toEqual([null]);
  });

  it("shortens long IDs only", () => {
    expect(shortId("rel_5d64f322e387ff550c1e30b3c301e404")).toBe("rel_5d64…e404");
    expect(shortId("rel_1")).toBe("rel_1");
  });
});
