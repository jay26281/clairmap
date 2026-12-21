// 核心发来的提示条（UI-BATCH-2）：同一句话同时只留一条；切页后收掉。界面自己发的提示（操作结果等）不受影响。
// REQ: PLT-004
import { beforeEach, describe, expect, it, vi } from "vitest";

const NOTICE = "部分内容无法核对敏感值覆盖，已整体遮挡相应的块或区间";

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  cancelCommand: () => Promise.resolve(true),
}));

vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: () => Promise.resolve({ ok: true, data: null, notices: [NOTICE], suggestions: [] }),
}));

const state = await import("./state.svelte");

const coreCount = (): number => state.app.notices.filter((notice) => notice.text === NOTICE).length;

describe("核心发来的提示条", () => {
  beforeEach(() => {
    state.app.notices = [];
  });

  it("plt_004 同一句话同时只留一条", async () => {
    await state.call("doc.show", { document: "d1" });
    await state.call("doc.show", { document: "d1" });
    await state.call("mention.list", { doc: "d1" });
    expect(coreCount()).toBe(1);
  });

  it("plt_004 切页后收掉核心的提示条，界面自己发的提示还在", async () => {
    state.navigate({ page: "docs", filters: {}, doc: "d1" });
    await state.call("doc.show", { document: "d1" });
    state.pushNotice("遮挡模式已关闭。", { sticky: false });
    expect(coreCount()).toBe(1);
    state.navigate({ page: "search" });
    expect(coreCount()).toBe(0);
    expect(state.app.notices.map((notice) => notice.text)).toContain("遮挡模式已关闭。");
  });
});
