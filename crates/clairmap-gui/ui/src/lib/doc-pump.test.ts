// 阅读器块窗口的续读（PRV-004，gui.md 第 13.26 节“滚动”，BUG-10）：没人滚动时窗口不再自己前后来回读。
// 用一个几何模型代替页面：工作表放在内层滚动框里（`.r-sheet .r-table-wrap` 限高），外层页面几乎不滚，
// 窗口两头的哨兵一直在视口附近。这是试用反馈 23 号复现时量到的样子（内层框 533 高、内容 21324 高；哨兵 81、715，视口 800）。

import { describe, expect, it } from "vitest";

import { appendPage, nextPage, prependPage, previousPage, WINDOW_MAX } from "./doc-window";
import { pump, type Direction, type Extended, type Geometry } from "./doc-pump";

const ROW = 20;
const VIEWPORT = 800;
const INNER = 533;

/** 一份 7075 行的工作表：窗口在内存里，表格在内层框里滚，外层不动。 */
function sheetModel(total = 7075, initial = 1000) {
  let window = { start: 0, blocks: Array.from({ length: initial }, (_, index) => index) };
  let innerTop = 0;
  let reads = 0;
  const measure = (): Geometry => ({
    box: { top: 0, bottom: VIEWPORT },
    topEdge: window.start > 0 ? { top: 81, bottom: 101 } : null,
    bottomEdge: window.start + window.blocks.length < total ? { top: 715, bottom: 735 } : null,
    inner: { scrollTop: innerTop, scrollHeight: window.blocks.length * ROW, clientHeight: INNER },
  });
  const extend = async (direction: Direction): Promise<Extended> => {
    const page = direction === "forward" ? nextPage(window, total, 1000) : previousPage(window, 1000);
    if (!page) {
      return "none";
    }
    reads += 1;
    const got = Array.from({ length: page.limit }, (_, index) => page.offset + index);
    const next = direction === "forward" ? appendPage(window, got, WINDOW_MAX) : prependPage(window, got, WINDOW_MAX);
    // 保持视口里那一行不动（restoreAnchor）
    innerTop += direction === "forward" ? -next.dropped * ROW : got.length * ROW;
    innerTop = Math.max(0, innerTop);
    window = next.window;
    return next.dropped > 0 ? "slid" : "grown";
  };
  return {
    measure,
    extend,
    scrollTo: (row: number) => (innerTop = (row - window.start) * ROW),
    get reads() {
      return reads;
    },
    get window() {
      return window;
    },
  };
}

/** 限住读的次数，免得旧写法死循环把测试挂住。 */
function capped(model: ReturnType<typeof sheetModel>, limit = 50) {
  let left = limit;
  return { measure: model.measure, extend: model.extend, alive: () => (left -= 1) > 0 };
}

describe("块窗口没人滚动时不再自己读（PRV-004，BUG-10）", () => {
  it("prv_004_sheet_in_inner_box_idle_reads_nothing：工作表在内层框里、没人滚动，打开后不再读", async () => {
    const model = sheetModel();
    // 打开之后任何一次触发（如定位、换标签）都不该引出读取：内层框离两头都远
    const reads = await pump(capped(model));
    expect(reads).toBe(0);
    expect(model.window.start).toBe(0);
  });

  it("prv_004_sheet_inner_scroll_reads_one_way：在内层框里滚到底才向后读，读完就停，不回头", async () => {
    const model = sheetModel();
    model.scrollTo(990);
    const reads = await pump(capped(model));
    expect(reads).toBeGreaterThan(0);
    expect(reads).toBeLessThan(5);
    // 再触发一次（读进来的行把视口推离了底部）：不再读
    expect(await pump(capped(model))).toBe(0);
  });

  it("prv_004_full_window_slides_one_page_per_trigger：窗口已满时一次触发至多滑一页", async () => {
    const model = sheetModel(7075, WINDOW_MAX);
    model.scrollTo(WINDOW_MAX - 10);
    expect(await pump(capped(model))).toBe(1);
    expect(model.window.start).toBe(1000);
  });
});
