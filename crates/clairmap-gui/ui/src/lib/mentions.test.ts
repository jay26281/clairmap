// 离开阅读器时停掉提及定位（gui.md 第 6.5 节，BUG-10）：叠加层逐条调 mention.show，离开资料页后不再发下一条。
// 与核心的通道换成桩：mention.list 立即给出一批提及，mention.show 挂起到测试放行。

import { beforeEach, describe, expect, it, vi } from "vitest";

const held: (() => void)[] = [];
let shows = 0;
let lists = 0;

vi.mock("./state.svelte", () => ({
  available: () => true,
  withProject: (params: object) => params,
  callPage: (name: string) => {
    if (name === "mention.list") {
      lists += 1;
      const items = Array.from({ length: 60 }, (_, index) => ({ id: `m${index}`, type: "person", retired: false }));
      return Promise.resolve({ ok: true, data: { items, masked: false }, notices: [], suggestions: [] });
    }
    shows += 1;
    return new Promise((resolve) => held.push(() => resolve({ ok: true, data: null, notices: [], suggestions: [] })));
  },
}));

const { cancelMentions, loadMentions, mentions } = await import("./mentions.svelte");
const { PREVIEW, readOrder } = await import("./read-order");

async function flush(): Promise<void> {
  for (let index = 0; index < 5; index += 1) {
    await Promise.resolve();
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
}

describe("离开阅读器时停掉提及定位（BUG-10）", () => {
  beforeEach(() => {
    held.length = 0;
    shows = 0;
  });

  it("prv_004_cancel_mentions_stops_locating：取消之后不再发 mention.show", async () => {
    const loading = loadMentions("doc-1");
    await flush();
    const before = shows;
    expect(before).toBeGreaterThan(0);
    expect(before).toBeLessThan(60);
    cancelMentions();
    while (held.length > 0) {
      held.shift()!();
      await flush();
    }
    await loading;
    expect(shows).toBe(before);
    expect(mentions.locating).toBe(false);
    expect(mentions.doc).toBe(null);
  });
});

describe("打开资料时预览先读（BUG-14）", () => {
  beforeEach(() => {
    held.length = 0;
    shows = 0;
    lists = 0;
  });

  it("plt_004_mentions_wait_for_preview：阅读器的首屏正文还没回来时，不发 mention.list", async () => {
    let release: () => void = () => {};
    const preview = readOrder.run(PREVIEW, () => true, () => new Promise<void>((resolve) => (release = resolve)));
    const loading = loadMentions("doc-2");
    await flush();
    expect(lists).toBe(0);
    release();
    await preview;
    await flush();
    expect(lists).toBe(1);
    cancelMentions();
    while (held.length > 0) {
      held.shift()!();
      await flush();
    }
    await loading;
  });
});
