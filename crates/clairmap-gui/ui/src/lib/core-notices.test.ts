// 核心发来的提示条（UI-BATCH-2）：同一句话同时只留一条。
// 非 sticky 的（随结果发来、过一会儿自己消失的建议）切页、切项目时收掉，切项目前发出、之后才回来的也不再推；
// sticky 的（要用户自己关的一次性提示，如主密钥位置提醒，可能只在启动时发一次）去重后一直留着，换页、切项目都不收，
// 迟到的请求带回来照样显示（验收 12-20：不能切一次页就把只发一次的重要提醒丢了）。界面自己发的提示不受影响。
// switchProject 不走 navigate，单独测。
// REQ: PLT-004
import { beforeEach, describe, expect, it, vi } from "vitest";

/** 非 sticky 的核心建议：图谱投影已更新（presentAdvice 给 sticky: false，归类键 graph）。 */
const PASSING = "图谱已按新资料更新。";
/** sticky 的核心一次性提示（presentNotice 固定 sticky: true）。 */
const STICKY = "主密钥在 X，请备份。";

/** 坏配置按开着保护运行的提示（D202）：核心给每条用到库的命令都带上。 */
let fallback: string | null = null;

/** 为真时下一条 doc.show 挂起，测试放行时才回来。 */
let held = false;
let release: () => void = () => {};

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  cancelCommand: () => Promise.resolve(true),
}));

vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string) => {
    // doc.show、mention.list 带回非 sticky 的建议；config.get 带回 sticky 的一次性提示；切项目路上的命令什么也不带
    const passing = name === "doc.show" || name === "mention.list";
    const reply = {
      ok: true,
      data: null,
      notices: name === "config.get" || name === "doc.locate" ? [STICKY] : [],
      advice: fallback
        ? [{ code: "DATABASE_MEMORY_PROTECTION_CONFIG_UNREADABLE", message: fallback }]
        : passing ? [{ code: "graph.projection_updated", message: PASSING }] : [],
      suggestions: [],
    };
    if ((name === "doc.show" || name === "doc.locate") && held) {
      held = false;
      return new Promise((resolve) => {
        release = () => resolve(reply);
      });
    }
    return Promise.resolve(reply);
  },
}));

const state = await import("./state.svelte");

const count = (text: string): number => state.app.notices.filter((notice) => notice.text === text).length;

describe("核心发来的提示条", () => {
  beforeEach(() => {
    state.app.notices = [];
    held = false;
  });

  it("plt_004 同一句话同时只留一条（非 sticky、sticky 都是）", async () => {
    await state.call("doc.show", { document: "d1" });
    await state.call("doc.show", { document: "d1" });
    await state.call("mention.list", { doc: "d1" });
    expect(count(PASSING)).toBe(1);
    await state.call("config.get", { key: "x" });
    await state.call("config.get", { key: "x" });
    expect(count(STICKY)).toBe(1);
  });

  it("sec_007 坏配置的提示只提醒一次：换页还在，关掉了后面的命令不再叫它冒出来，说法变了再提醒", async () => {
    fallback = "这次先按打开运行";
    await state.call("project.list", {});
    await state.call("project.list", {});
    state.navigate({ page: "search" });
    expect(count("这次先按打开运行")).toBe(1);
    state.dismissNotice(state.app.notices.find((entry) => entry.text === "这次先按打开运行")!.id);
    await state.call("project.list", {});
    expect(count("这次先按打开运行")).toBe(0);
    fallback = "现在读得出了";
    await state.call("project.list", {});
    expect(count("现在读得出了")).toBe(1);
    fallback = null;
  });

  it("plt_004 切页后收掉非 sticky 的核心提示，界面自己发的提示还在", async () => {
    state.navigate({ page: "docs", filters: {}, doc: "d1" });
    await state.call("doc.show", { document: "d1" });
    state.pushNotice("遮挡模式已关闭。", { sticky: false });
    expect(count(PASSING)).toBe(1);
    state.navigate({ page: "search" });
    expect(count(PASSING)).toBe(0);
    expect(count("遮挡模式已关闭。")).toBe(1);
  });

  it("plt_004 切项目后旧项目的非 sticky 核心提示消失，界面自己发的提示还在", async () => {
    await state.call("doc.show", { document: "d1" });
    state.pushNotice("已导入 3 份。", { sticky: false });
    expect(count(PASSING)).toBe(1);
    await state.switchProject("p2");
    expect(count(PASSING)).toBe(0);
    expect(count("已导入 3 份。")).toBe(1);
  });

  it("plt_004 切换前发出、切换后才回来的请求，不往新项目推非 sticky 的提示", async () => {
    held = true;
    const late = state.call("doc.show", { document: "d1" });
    await state.switchProject("p2");
    release();
    await late;
    expect(count(PASSING)).toBe(0);
    // 切换之后发出的照常推
    await state.call("doc.show", { document: "d2" });
    expect(count(PASSING)).toBe(1);
  });

  it("plt_004 sticky 的核心提示（如只在启动时发一次的主密钥提醒）换页、切项目后都还在，只留一条", async () => {
    await state.call("config.get", { key: "x" });
    expect(count(STICKY)).toBe(1);
    state.navigate({ page: "docs", filters: {}, doc: "d1" });
    state.navigate({ page: "search" });
    expect(count(STICKY)).toBe(1);
    await state.switchProject("p2");
    expect(count(STICKY)).toBe(1);
    // 用户自己关掉才没
    const notice = state.app.notices.find((entry) => entry.text === STICKY)!;
    state.dismissNotice(notice.id);
    expect(count(STICKY)).toBe(0);
  });

  it("plt_004 切项目前发出、之后才回来的请求带回的 sticky 全局提示，切项目后仍能看到", async () => {
    held = true;
    const late = state.call("doc.locate", { document: "d1" });
    await state.switchProject("p2");
    release();
    await late;
    expect(count(STICKY)).toBe(1);
  });

  it("plt_004 非 sticky 的切页收掉、去重，同时 sticky 的留着", async () => {
    await state.call("config.get", { key: "x" });
    await state.call("doc.show", { document: "d1" });
    await state.call("mention.list", { doc: "d1" });
    expect(count(PASSING)).toBe(1);
    state.navigate({ page: "docs", filters: {}, doc: "d3" });
    state.navigate({ page: "entities" } as never);
    expect(count(PASSING)).toBe(0);
    expect(count(STICKY)).toBe(1);
  });
});
