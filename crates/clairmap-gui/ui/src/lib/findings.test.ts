import { describe, expect, it } from "vitest";

import { decideParams, drain, evidenceLocateParams, exportParams, listParams, REASONS_FOR, reasonRequired, shortValue, subjectText, type FindingEvidence } from "./findings";

describe("finding list params", () => {
  const all = () => true;
  it("maps route filters one to one and leaves defaults out", () => {
    expect(listParams({}, all, 50)).toEqual({ limit: 50 });
    expect(
      listParams({ type: "password_reuse", severity: "high", band: "low", state: "accepted", doc: "doc_1", modelOnly: true, sort: "score" }, all, 50, "c1"),
    ).toEqual({ type: ["password_reuse"], severity: ["high"], band: ["low"], state: ["accepted"], doc: "doc_1", model_only: true, sort: "score", limit: 50, cursor: "c1" });
    expect(listParams({ state: "gone" }, all, 50)).toMatchObject({ state: ["gone"], include_gone: true });
  });

  it("passes the example filter only when not the default and the core takes it (D190)", () => {
    expect(listParams({ examples: "only" }, all, 50)).toMatchObject({ examples: "only" });
    expect(listParams({ examples: "exclude" }, all, 50)).toMatchObject({ examples: "exclude" });
    expect(listParams({ examples: "include" }, all, 50)).not.toHaveProperty("examples");
    expect(listParams({ examples: "only" }, () => false, 50)).not.toHaveProperty("examples");
  });
});

describe("finding decide params", () => {
  it("requires a matching reason for fixed, false positive and accepted", () => {
    expect(reasonRequired("confirmed")).toBe(false);
    expect(decideParams(["f1"], "confirmed", {})).toEqual({ id: ["f1"], as: "confirmed" });
    expect(decideParams(["f1"], "fixed", {})).toBeNull();
    expect(decideParams(["f1"], "fixed", { reason: "rotated" })).toEqual({ id: ["f1"], as: "fixed", reason: "rotated" });
    expect(decideParams(["f1"], "fixed", { reason: "business_need" })).toBeNull();
    expect(decideParams(["f1"], "false_positive", { reason: "example_or_placeholder", note: " 示例 " })).toEqual({
      id: ["f1"],
      as: "false_positive",
      reason: "example_or_placeholder",
      note: "示例",
    });
  });

  it("takes an expiry date only with accepted", () => {
    expect(decideParams(["f1"], "accepted", { reason: "business_need", until: "2027-03-31" })).toMatchObject({ until: "2027-03-31" });
    expect(decideParams(["f1"], "accepted", { reason: "business_need", until: "明年" })).toBeNull();
    expect(decideParams(["f1"], "confirmed", { until: "2027-03-31" })).not.toHaveProperty("until");
  });

  it("reopen sends no reason or note; empty and oversized batches and notes are refused", () => {
    expect(decideParams(["f1", "f2"], "reopen", { reason: "rotated", note: "x" })).toEqual({ id: ["f1", "f2"], as: "reopen" });
    expect(decideParams([], "confirmed", {})).toBeNull();
    expect(decideParams(Array.from({ length: 1001 }, (_, i) => `f${i}`), "confirmed", {})).toBeNull();
    expect(decideParams(["f1"], "confirmed", { note: "字".repeat(342) })).toBeNull();
  });

  it("reason lists match the contract pairing", () => {
    expect(REASONS_FOR.confirmed).toEqual(["other"]);
    expect(REASONS_FOR.accepted).toContain("compensating_control");
    expect(REASONS_FOR.false_positive).not.toContain("rotated");
  });
});

describe("finding evidence and subject", () => {
  const mention: FindingEvidence = {
    role: "subject",
    reference: {
      kind: "mention",
      mention_id: "men_1",
      document_id: "doc_1",
      block_id: "blk_1",
      span: { start: 3, end: 9 },
      revision: { hlc: { wall_ms: 1700, counter: 2 }, client_id: "cli_1" },
    },
  };
  it("locates mention evidence with its revision, nothing else", () => {
    expect(evidenceLocateParams(mention, "prj")).toEqual({
      project: "prj",
      document: "doc_1",
      mention: "men_1",
      expect_mention_hlc: "1700:2",
      expect_mention_by: "cli_1",
      limit: 1,
    });
    expect(evidenceLocateParams({ ...mention, retired: true }, null)).toBeNull();
    expect(evidenceLocateParams({ role: "location", reference: { kind: "document", document_id: "doc_1" } }, null)).toBeNull();
  });

  it("subject text and long values", () => {
    expect(subjectText({ kind: "document", document_id: "d", filename: "a.xlsx" })).toBe("a.xlsx");
    expect(subjectText({ kind: "project" })).toBeNull();
    expect(shortValue("x".repeat(60))).toBe(`${"x".repeat(48)}…`);
    expect(shortValue("😀".repeat(49))).toBe(`${"😀".repeat(48)}…`);
  });
});

describe("finding export params", () => {
  const all = () => true;
  it("keeps the list filters, drops paging and sort, values included by default", () => {
    expect(exportParams({ severity: "high", examples: "exclude", sort: "score" }, all, "D:/out/f.csv", { format: "csv", rows: "finding", withValues: true })).toEqual({
      out: "D:/out/f.csv",
      severity: ["high"],
      examples: "exclude",
    });
  });
  it("evidence rows, json and without values", () => {
    expect(exportParams({}, all, "f.json", { format: "json", rows: "evidence", withValues: false })).toEqual({
      out: "f.json",
      format: "json",
      rows: "evidence",
      without_values: true,
    });
  });
});

describe("证据逐条取数在离开发现页后停下（BUG-10）", () => {
  it("prv_004_evidence_drain_stops_when_left：页面关了就不再取下一条，已发出的照常做完", async () => {
    const started: number[] = [];
    let alive = true;
    const release: (() => void)[] = [];
    const done = drain(
      Array.from({ length: 20 }, (_, index) => index),
      4,
      (item) =>
        new Promise<void>((resolve) => {
          started.push(item);
          release.push(resolve);
        }),
      () => alive,
    );
    await Promise.resolve();
    expect(started).toEqual([0, 1, 2, 3]);
    alive = false;
    while (release.length > 0) {
      release.shift()!();
      await Promise.resolve();
      await Promise.resolve();
    }
    await done;
    expect(started).toEqual([0, 1, 2, 3]);
  });

  it("页面一直在：全部取完", async () => {
    const seen: number[] = [];
    await drain([1, 2, 3, 4, 5], 2, async (item) => void seen.push(item), () => true);
    expect(seen.sort()).toEqual([1, 2, 3, 4, 5]);
  });
});

describe("实体证据的原文片段在离开实体页后停下（BUG-10）", () => {
  it("prv_004_entity_snippets_stop_when_left：实体页用同一个 drain 逐条取 doc.locate，页面关了就不再发", async () => {
    const located: string[] = [];
    let alive = true;
    await drain(["e1", "e2", "e3", "e4", "e5", "e6"], 4, async (key) => {
      located.push(key);
      alive = false;
    }, () => alive);
    // 4 路各取了第一条（同步启动）之后页面关了：一条也不再多取
    expect(located.length).toBeLessThanOrEqual(4);
    expect(located).not.toContain("e5");
  });
});
