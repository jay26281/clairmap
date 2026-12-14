import { describe, expect, it } from "vitest";

import { byteToIndex, displaySpan, displayValue, groupBy, nthIndex, occurrencesBefore, spanIndices } from "./mention-marks";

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
    expect(displayValue({ raw: "aml_app", normalized: "?doc:doc_5b1b68cd66a5647e4b16053a8404de8b#aml_app" })).toBe("aml_app");
    expect(displayValue({ raw: "postgres", normalized: "postgres@10.12.21.14:5432/tcp" })).toBe("postgres@10.12.21.14:5432/tcp");
    const groups = groupBy(["b", "a", "b", "c", "a", "b"], (item) => item);
    expect(groups.map((group) => [group.key, group.items.length])).toEqual([
      ["b", 3],
      ["a", 2],
      ["c", 1],
    ]);
  });
});

describe("原文区间换到显示位置（跨过行首不显示的标记）", () => {
  // 清单三行：显示文字里没有“- ”，也没有换行（每项一个文本节点，依次拼起来）。
  const raw = "检查前：\n- [ ] 备份配置\n- [ ] 停止服务 lzy-dcsfe01\n- [x] 通知值班\n";
  const shown = "检查前：[ ] 备份配置[ ] 停止服务 lzy-dcsfe01[x] 通知值班";
  const range = (from: string, to: string): [number, number] => [raw.indexOf(from), raw.indexOf(to) + to.length];
  const text = (span: [number, number] | null): string | null => (span ? shown.slice(span[0], span[1]) : null);

  it("单行区间仍整段找", () => {
    const [start, end] = range("停止服务", "lzy-dcsfe01");
    expect(text(displaySpan(raw, start, end, shown))).toBe("停止服务 lzy-dcsfe01");
  });

  it("跨两行：中间的“- ”不显示，区间从第一行起点到第二行终点", () => {
    const [start, end] = range("备份配置", "停止服务");
    expect(text(displaySpan(raw, start, end, shown))).toBe("备份配置[ ] 停止服务");
  });

  it("跨三行", () => {
    const [start, end] = range("备份配置", "通知值班");
    expect(text(displaySpan(raw, start, end, shown))).toBe("备份配置[ ] 停止服务 lzy-dcsfe01[x] 通知值班");
  });

  it("开头落在标记上或标记里：只从标记之后的文字开始", () => {
    const lineStart = raw.indexOf("- [ ] 备份");
    const end = raw.indexOf("停止服务") + "停止服务".length;
    expect(text(displaySpan(raw, lineStart, end, shown))).toBe("[ ] 备份配置[ ] 停止服务");
    expect(text(displaySpan(raw, lineStart + 1, end, shown))).toBe("[ ] 备份配置[ ] 停止服务");
  });

  it("结尾落在下一行的标记上或换行上：那一行不算", () => {
    const start = raw.indexOf("备份配置");
    const markerOfNext = raw.indexOf("- [ ] 停止");
    expect(text(displaySpan(raw, start, markerOfNext + 2, shown))).toBe("备份配置");
    expect(text(displaySpan(raw, start, markerOfNext, shown))).toBe("备份配置");
  });

  it("引用与标题的行首标记同样不算；对不上时为 null", () => {
    const quoted = "# 结论\n> 第一句\n> 第二句";
    expect(displaySpan(quoted, quoted.indexOf("结论"), quoted.length, "结论第一句第二句")).toEqual([0, 8]);
    expect(displaySpan(raw, raw.indexOf("备份"), raw.indexOf("通知") + 2, "完全不同的文字")).toBeNull();
    expect(displaySpan(raw, 5, 5, shown)).toBeNull();
  });

  it("同样的几行出现两次时，按区间之前出现的次数找同一处", () => {
    const twice = "- 甲\n- 乙\n- 甲\n- 乙";
    const shownTwice = "甲乙甲乙";
    const start = twice.lastIndexOf("甲");
    expect(displaySpan(twice, start, twice.length, shownTwice)).toEqual([2, 4]);
  });
});
