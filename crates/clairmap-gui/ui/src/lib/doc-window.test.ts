import { describe, expect, it } from "vitest";

import { appendPage, around, contains, nextPage, pageSize, prependPage, previousPage } from "./doc-window";

const range = (from: number, count: number): number[] => Array.from({ length: count }, (_, index) => from + index);

describe("阅读器的块窗口（PRV-004）", () => {
  it("向后接页：超出上限从头上丢，窗口起点随之后移", () => {
    let window = { start: 0, blocks: range(0, 8) };
    const step = appendPage(window, range(8, 4), 10);
    window = step.window;
    expect(step.dropped).toBe(2);
    expect(window.start).toBe(2);
    expect(window.blocks).toEqual(range(2, 10));
  });

  it("向前接页：紧挨窗口之前，超出上限从尾上丢", () => {
    const window = { start: 20, blocks: range(20, 10) };
    const page = previousPage(window, 4)!;
    expect(page).toEqual({ offset: 16, limit: 4 });
    const step = prependPage(window, range(16, 4), 10);
    expect(step.dropped).toBe(4);
    expect(step.window).toEqual({ start: 16, blocks: range(16, 10) });
    // 靠近开头时上一页不足一页
    expect(previousPage({ start: 3, blocks: range(3, 5) }, 10)).toEqual({ offset: 0, limit: 3 });
    expect(previousPage({ start: 0, blocks: range(0, 5) })).toBeNull();
  });

  it("下一页：读到末尾为止，没有了为 null", () => {
    expect(nextPage({ start: 100, blocks: range(100, 50) }, 1000, 500)).toEqual({ offset: 150, limit: 500 });
    expect(nextPage({ start: 900, blocks: range(900, 50) }, 1000, 500)).toEqual({ offset: 950, limit: 50 });
    expect(nextPage({ start: 950, blocks: range(950, 50) }, 1000, 500)).toBeNull();
  });

  it("跳到某一块：读它前后各约一页，收在文档范围内；块在不在窗口里", () => {
    expect(around(50_000, 400_000, 500)).toEqual({ offset: 49_750, limit: 1000 });
    expect(around(10, 400_000, 500)).toEqual({ offset: 0, limit: 1000 });
    expect(around(399_990, 400_000, 500)).toEqual({ offset: 399_000, limit: 1000 });
    expect(around(3, 7, 500)).toEqual({ offset: 0, limit: 7 });
    const window = { start: 49_750, blocks: range(49_750, 1000) };
    expect(contains(window, 50_000)).toBe(true);
    expect(contains(window, 50_750)).toBe(false);
    expect(contains(window, 49_749)).toBe(false);
  });

  it("一直向后滚，窗口大小不超过上限（内存有界）", () => {
    let window = { start: 0, blocks: range(0, 10) };
    for (let round = 0; round < 50; round += 1) {
      const page = nextPage(window, 10_000, 7)!;
      window = appendPage(window, range(page.offset, page.limit), 30).window;
      expect(window.blocks.length).toBeLessThanOrEqual(30);
      expect(window.blocks[0]).toBe(window.start);
    }
  });

  it("块很大时按字数也限：超了从另一头丢，但新读的一页总留着", () => {
    const size = (block: number): number => (block % 2 === 0 ? 1000 : 10);
    const step = appendPage({ start: 0, blocks: range(0, 10) }, range(10, 4), 100, size, 3000);
    expect(step.window.blocks.slice(-4)).toEqual(range(10, 4));
    expect(step.window.blocks.reduce((sum, block) => sum + size(block), 0)).toBeLessThanOrEqual(3000);
    const back = prependPage({ start: 10, blocks: range(10, 10) }, range(6, 4), 100, size, 3000);
    expect(back.window.blocks.slice(0, 4)).toEqual(range(6, 4));
    expect(back.window.start).toBe(6);
    expect(back.window.blocks.reduce((sum, block) => sum + size(block), 0)).toBeLessThanOrEqual(3000);
  });

  it("一页的块数按平均大小换算，介于 20 与上限之间", () => {
    expect(pageSize([])).toBe(1000);
    expect(pageSize([3400, 3400], 500_000, 1000)).toBe(147);
    expect(pageSize([50, 70], 500_000, 1000)).toBe(1000);
    expect(pageSize([1_000_000], 500_000, 1000)).toBe(20);
  });
});
