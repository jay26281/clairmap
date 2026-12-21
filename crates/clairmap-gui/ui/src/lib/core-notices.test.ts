// 核心发来的提示条（UI-BATCH-2）：同一句话同时只留一条；切页后收掉；切项目后旧项目的提示消失，
// 切换前发出、切换后才回来的请求不往新项目推提示（switchProject 不走 navigate，单独测）。界面自己发的提示不受影响。
// REQ: PLT-004
import { beforeEach, describe, expect, it, vi } from "vitest";

const NOTICE = "部分内容无法核对敏感值覆盖，已整体遮挡相应的块或区间";

/** 为真时下一条 doc.show 挂起，测试放行时才回来（带核心提示）。 */
let held = false;
let release: () => void = () => {};

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  cancelCommand: () => Promise.resolve(true),
}));

vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string) => {
    // 只有读资料的命令带回核心提示；切项目路上的 project.use、project.list 等不带
    const reply = { ok: true, data: null, notices: name === "doc.show" || name === "mention.list" ? [NOTICE] : [], suggestions: [] };
    if (name === "doc.show" && held) {
      held = false;
      return new Promise((resolve) => {
        release = () => resolve(reply);
      });
    }
    return Promise.resolve(reply);
  },
}));

const state = await import("./state.svelte");

const coreCount = (): number => state.app.notices.filter((notice) => notice.text === NOTICE).length;

describe("核心发来的提示条", () => {
  beforeEach(() => {
    state.app.notices = [];
    held = false;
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

  it("plt_004 切项目后旧项目的核心提示消失，界面自己发的提示还在", async () => {
    await state.call("doc.show", { document: "d1" });
    state.pushNotice("已导入 3 份。", { sticky: false });
    expect(coreCount()).toBe(1);
    await state.switchProject("p2");
    expect(coreCount()).toBe(0);
    expect(state.app.notices.map((notice) => notice.text)).toContain("已导入 3 份。");
  });

  it("plt_004 切换前发出、切换后才回来的请求，不往新项目推提示", async () => {
    held = true;
    const late = state.call("doc.show", { document: "d1" });
    await state.switchProject("p2");
    release();
    await late;
    expect(coreCount()).toBe(0);
    // 切换之后发出的照常推
    await state.call("doc.show", { document: "d2" });
    expect(coreCount()).toBe(1);
  });
});
