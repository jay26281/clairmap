// REQ: GRF-001
import { describe, expect, it } from "vitest";

import type { EntityStats, GraphEvidence } from "./commands";
import { countText, evidenceByBase, evidenceTarget, locateParams, shortId, sumEntityStats, windowParts } from "./graph";

const base: GraphEvidence = {
  mention_id: "men_1",
  document_id: "doc_1",
  block_id: "blk_a",
  span: { start: 3, end: 9 },
  parts: [{ block_id: "blk_b", span: { start: 0, end: 4 } }],
  role: "direct",
  source: "rule",
  evidence_generation: 2,
  payload_revision: { wall_ms: 1764000000000, counter: 3 },
  payload_revision_by: "0190a000-0000-7000-8000-000000000001",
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

  it("carries the click step so the same evidence clicked again is a different target and lands again", () => {
    const first = evidenceTarget(base, 1);
    const again = evidenceTarget(base, 2);
    expect(first?.step).toBe(1);
    expect(again?.step).toBe(2);
    expect(again?.evidence).toEqual(first?.evidence);
    // 阅读器按整个目标的 JSON 判断是否已经定位过：步数不同就不相同
    expect(JSON.stringify(again)).not.toBe(JSON.stringify(first));
    expect(evidenceTarget(base)).not.toHaveProperty("step");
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
    expect(countText(64_007, true)).toBe((64_007).toLocaleString());
    expect(countText(1000, false)).toBe(`${(1000).toLocaleString()}+`);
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

describe("locateParams", () => {
  it("locates by mention and pins the evidence generation, main block and payload revision", () => {
    expect(locateParams(base, "prj_1")).toEqual({
      project: "prj_1",
      document: "doc_1",
      mention: "men_1",
      expect_generation: 2,
      expect_block: "blk_a",
      expect_mention_hlc: "1764000000000:3",
      expect_mention_by: "0190a000-0000-7000-8000-000000000001",
      limit: 1,
    });
    expect(locateParams(base, null)).not.toHaveProperty("project");
  });

  it("gives no snippet for retired, unverifiable or unpinned evidence", () => {
    expect(locateParams({ ...base, retired: true }, null)).toBeNull();
    expect(locateParams({ ...base, unavailable: true }, null)).toBeNull();
    expect(locateParams({ ...base, span: { start: 4, end: 4 } }, null)).toBeNull();
    expect(locateParams({ ...base, payload_revision_by: undefined }, null)).toBeNull();
  });
});

describe("windowParts", () => {
  const excerpt = { text: "口令是 abc123 。", start: 10, end: 30, cut_before: true, cut_after: false };

  it("marks the range inside the excerpt, by UTF-8 byte offsets", () => {
    // “口令是 ”是 10 个字节：区间 [20, 26) 是 abc123
    expect(windowParts({ excerpt, ranges: [{ start: 20, end: 26 }], range_truncated: false })).toEqual({
      before: "口令是 ",
      match: "abc123",
      after: " 。",
    });
  });

  it("clips a range running past the excerpt and leaves a disjoint one unmarked", () => {
    expect(windowParts({ excerpt, ranges: [{ start: 20, end: 99 }], range_truncated: true })?.match).toBe("abc123 。");
    expect(windowParts({ excerpt, ranges: [{ start: 0, end: 5 }], range_truncated: false })).toEqual({
      before: "口令是 abc123 。",
      match: "",
      after: "",
    });
  });
});
