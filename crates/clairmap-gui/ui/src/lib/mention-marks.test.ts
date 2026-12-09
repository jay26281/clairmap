import { describe, expect, it } from "vitest";

import { byteToIndex, displayValue, groupBy, nthIndex, occurrencesBefore, spanIndices } from "./mention-marks";

describe("提及叠加层的位置换算", () => {
  it("字节偏移换成 UTF-16 下标（中文三字节、表情四字节两个代码单元）", () => {
    // REQ: PRV-001
    const text = "主机 10.0.0.1 😀 ok";
    const bytes = new TextEncoder().encode(text);
    const start = new TextEncoder().encode("主机 ").length;
    expect(byteToIndex(text, start)).toBe(3);
    expect(byteToIndex(text, bytes.length)).toBe(text.length);
    const emoji = new TextEncoder().encode("主机 10.0.0.1 ").length;
    expect(byteToIndex(text, emoji + 4)).toBe(text.indexOf("😀") + 2);
    // 落在字符中间：取这个字符的开头
    expect(byteToIndex(text, 1)).toBe(0);
    expect(spanIndices(text, { start, end: start + 8 })).toEqual([3, 11]);
    expect(text.slice(3, 11)).toBe("10.0.0.1");
    expect(spanIndices(text, { start: 5, end: 5 })).toBeNull();
  });

  it("同一个值出现多次时按先后对上同一处", () => {
    const text = "a=1.1.1.1 b=1.1.1.1";
    const second = text.lastIndexOf("1.1.1.1");
    const occurrence = occurrencesBefore(text, "1.1.1.1", second);
    expect(occurrence).toBe(1);
    const shown = "a = 1.1.1.1, b = 1.1.1.1";
    expect(nthIndex(shown, "1.1.1.1", occurrence)).toBe(shown.lastIndexOf("1.1.1.1"));
    expect(nthIndex(shown, "1.1.1.1", 5)).toBe(shown.indexOf("1.1.1.1"));
    expect(nthIndex(shown, "9.9.9.9", 0)).toBe(-1);
  });

  it("检视器按值分组，多的在前", () => {
    expect(displayValue({ raw: "Example.COM", normalized: "example.com" })).toBe("example.com");
    expect(displayValue({ raw: "x", normalized: null })).toBe("x");
    const groups = groupBy(["b", "a", "b", "c", "a", "b"], (item) => item);
    expect(groups.map((group) => [group.key, group.items.length])).toEqual([
      ["b", 3],
      ["a", 2],
      ["c", 1],
    ]);
  });
});
