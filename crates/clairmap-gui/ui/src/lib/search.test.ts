import { describe, expect, it } from "vitest";

import { excerptParts } from "./search";

// REQ: SCH-001
describe("检索片段", () => {
  it("按字节偏移切出命中（中文三字节、片段不从字段开头起）", () => {
    // 字段是“配置：口令=abc”，片段从“口令”起（字段里的第 9 字节），命中“abc”。
    const field = "配置：口令=abc";
    const excerptStart = new TextEncoder().encode("配置：").length;
    const matchStart = new TextEncoder().encode("配置：口令=").length;
    const parts = excerptParts({
      excerpt: { text: "口令=abc", start: excerptStart, end: new TextEncoder().encode(field).length, cut_before: true, cut_after: false },
      match: { start: matchStart, end: matchStart + 3 },
    });
    expect(parts).toEqual({ before: "口令=", match: "abc", after: "" });
  });

  it("遮挡时没有片段；没有命中偏移时整段照原样", () => {
    expect(excerptParts({ excerpt: null, match: null })).toBeNull();
    expect(
      excerptParts({ excerpt: { text: "原文", start: 0, end: 6, cut_before: false, cut_after: false }, match: null }),
    ).toEqual({ before: "原文", match: "", after: "" });
  });
});
