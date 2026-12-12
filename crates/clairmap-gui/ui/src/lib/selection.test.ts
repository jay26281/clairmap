// 选中文字问模型：选区换成原字段的 UTF-8 字节区间（command-api.md 第 17 节）。

import { describe, expect, it } from "vitest";

import { countOccurrences, SELECTION_MAX_BYTES, selectionAnchor, selectionPreview, utf8Length } from "./selection";

describe("选区锚点", () => {
  // REQ: LLM-007
  it("按 UTF-8 字节计偏移，半开区间", () => {
    const raw = "割接窗口 9 月 14 日开始";
    const anchor = selectionAnchor(raw, "割接窗口 ", "9 月");
    expect(anchor).toEqual({ ok: true, start: utf8Length("割接窗口 "), end: utf8Length("割接窗口 9 月"), bytes: utf8Length("9 月") });
  });

  it("同一段文字出现多次时，按选区之前出现的次数找原文里的同一处", () => {
    const raw = "口令 A；口令 B；口令 C";
    const second = selectionAnchor(raw, "口令 A；", "口令");
    expect(second.ok && second.start).toBe(utf8Length("口令 A；"));
    const third = selectionAnchor(raw, "口令 A；口令 B；", "口令");
    expect(third.ok && third.start).toBe(utf8Length("口令 A；口令 B；"));
  });

  it("显示文字与原文不完全一样（Markdown 标记）时仍能找到；跨过标记的选区不提交", () => {
    const raw = "# 标题\n**加粗**的说明，正文";
    expect(selectionAnchor(raw, "标题加粗的说明，", "正文").ok).toBe(true);
    expect(selectionAnchor(raw, "标题", "加粗的说明")).toEqual({ ok: false, reason: "not_found" });
  });

  it("多行选区跨过列表标记时按行依次找，区间从第一行起点到最后一行终点", () => {
    const raw = "## 检查项\n- [ ] 柜台打印测试登机牌\n- [ ] 自助值机全流程\n- [ ] 行李牌识读";
    const selected = "柜台打印测试登机牌\n 自助值机全流程\n 行李牌识读";
    const anchor = selectionAnchor(raw, "检查项", selected);
    const start = utf8Length("## 检查项\n- [ ] ");
    expect(anchor).toEqual({ ok: true, start, end: utf8Length(raw), bytes: utf8Length(raw) - start });
    expect(selectionAnchor(raw, "", "柜台打印\n不存在的一行")).toEqual({ ok: false, reason: "not_found" });
  });

  it("去掉首尾空白再找；空选区不提交", () => {
    const anchor = selectionAnchor("前置机 lzy-dcsfe01", "前置机", " lzy-dcsfe01\n");
    expect(anchor.ok && anchor.start).toBe(utf8Length("前置机 "));
    expect(selectionAnchor("abc", "", "  \n")).toEqual({ ok: false, reason: "empty" });
  });

  it("超过 1024 字节时不提交，给出字节数", () => {
    const long = "字".repeat(400);
    const anchor = selectionAnchor(long, "", long);
    expect(anchor).toEqual({ ok: false, reason: "too_long", bytes: 1200 });
    expect(SELECTION_MAX_BYTES).toBe(1024);
    const edge = "a".repeat(1024);
    expect(selectionAnchor(edge, "", edge).ok).toBe(true);
  });

  it("计数与预览", () => {
    expect(countOccurrences("aaaa", "aa")).toBe(2);
    expect(countOccurrences("abc", "")).toBe(0);
    expect(selectionPreview("  多行\n选区  ")).toBe("多行 选区");
    expect(selectionPreview("一二三四五六七八九十一二三四五六七", 4)).toBe("一二三四…");
  });
});
