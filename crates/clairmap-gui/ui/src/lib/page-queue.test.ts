// 离开页面时丢掉这一页排着、还没开始的读取（BUG-29）：页面自己的读取带上页面的队列标签，
// 换页（或换打开的资料、切换项目）时用 cancel_command 摘掉上一页的标签；全局的读取不带标签，不会被摘。
// REQ: PLT-001
import { beforeEach, describe, expect, it, vi } from "vitest";

const cancelled: string[] = [];
const sent: { name: string; queue: string | undefined }[] = [];
/** 为真时下一条调用挂起，测试放行时返回后端摘掉读取的结果。 */
let held = false;
let release: () => void = () => {};

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  cancelCommand: (token: string) => {
    cancelled.push(token);
    return Promise.resolve(true);
  },
}));

vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string, _params: unknown, _token?: string, _urgent?: boolean, _background?: boolean, queue?: string) => {
    sent.push({ name, queue });
    if (held) {
      return new Promise((resolve) => {
        release = () =>
          resolve({ ok: false, error: { code: "CONFLICT", message: "已离开页面，这条读取没有执行。" }, notices: [], suggestions: [] });
      });
    }
    return Promise.resolve({ ok: true, data: null, notices: [], suggestions: [] });
  },
}));

const state = await import("./state.svelte");

describe("离开页面时丢掉排着的读取（BUG-29）", () => {
  beforeEach(() => {
    cancelled.length = 0;
    sent.length = 0;
  });

  it("plt_001 页面的读取带当前页面的标签，全局读取不带", async () => {
    await state.callPage("mention.show", { id: "m1" });
    await state.call("project.stats", {});
    expect(sent[0]).toEqual({ name: "mention.show", queue: state.currentPageQueue() });
    expect(sent[1]).toEqual({ name: "project.stats", queue: undefined });
  });

  it("plt_001 换页时摘掉上一页的标签，之后的读取换新标签；同一页里换筛选不摘", () => {
    state.navigate({ page: "docs", filters: {}, doc: "d1" });
    const reading = state.currentPageQueue();
    cancelled.length = 0;
    // 同一份资料、只改筛选：不摘
    state.replaceRoute({ page: "docs", filters: { tag: "x" }, doc: "d1" } as never);
    expect(cancelled).toEqual([]);
    expect(state.currentPageQueue()).toBe(reading);
    // 换了打开的资料：摘掉上一份的
    state.replaceRoute({ page: "docs", filters: {}, doc: "d2" });
    expect(cancelled).toEqual([reading]);
    const second = state.currentPageQueue();
    expect(second).not.toBe(reading);
    // 离开资料页：摘掉
    state.navigate({ page: "search" });
    expect(cancelled).toEqual([reading, second]);
    // 后退回来也是换页
    state.goBack();
    expect(cancelled).toHaveLength(3);
  });

  it("plt_001 换页摘掉的读取整条吞掉：没有错误（不出报错框）、不进提示条", async () => {
    state.navigate({ page: "docs", filters: {}, doc: "d9" });
    const notices = state.app.notices.length;
    held = true;
    const pending = state.callPage("mention.show", { id: "m9" });
    held = false;
    // 还没开始就换页：后端把它摘掉，回“已离开页面”
    state.navigate({ page: "entities" } as never);
    release();
    const outcome = await pending;
    expect(outcome.ok).toBe(false);
    expect(outcome.dropped).toBe(true);
    expect(outcome.error).toBeUndefined();
    expect(state.app.notices.length).toBe(notices);
  });

  it("plt_001 没换页时的失败照常带错误（不误吞）", async () => {
    held = true;
    const pending = state.callPage("mention.show", { id: "m10" });
    held = false;
    release();
    const outcome = await pending;
    expect(outcome.dropped).toBeUndefined();
    expect(outcome.error?.code).toBe("CONFLICT");
  });
});

describe("页内能整轮摘掉的读取", () => {
  beforeEach(() => {
    cancelled.length = 0;
    sent.length = 0;
    held = false;
  });

  it("plt_001 每轮各带自己的标签；没有在等的读取时不发摘除", async () => {
    const [first, second] = [state.readRound(), state.readRound()];
    await first.call("doc.show", { document: "d1" });
    await second.call("doc.show", { document: "d2" });
    expect(new Set(sent.map((entry) => entry.queue)).size).toBe(2);
    expect(sent.every((entry) => entry.queue !== undefined && entry.queue !== state.currentPageQueue())).toBe(true);
    first.drop();
    expect(cancelled).toEqual([]);
  });

  it("plt_001 摘掉一轮：排着的回“已摘掉”、不带错误；之后再用这一轮的不发；别的轮不受影响", async () => {
    const round = state.readRound();
    held = true;
    const waiting = round.call("doc.show", { document: "d1" });
    await Promise.resolve();
    round.drop();
    round.drop();
    expect(cancelled).toEqual([sent[0]?.queue]);
    release();
    held = false;
    expect(await waiting).toEqual({ ok: false, dropped: true, notices: [], suggestions: [] });
    expect((await round.call("doc.show", { document: "d2" })).dropped).toBe(true);
    expect(sent).toHaveLength(1);
    expect((await state.readRound().call("doc.show", { document: "d2" })).ok).toBe(true);
  });

  it("plt_001 没摘掉的轮遇到冲突照旧报错", async () => {
    held = true;
    const waiting = state.readRound().call("doc.show", { document: "d1" });
    await Promise.resolve();
    release();
    held = false;
    expect((await waiting).error?.code).toBe("CONFLICT");
  });
});
