// 状态正在取的时候刚做完一件事：取完马上再取，页面不必等下一轮定时才看到做完。定时来的撞上就丢，免得一直读下去。
// REQ: PLT-019
import { expect, it, vi } from "vitest";
import { currentOverall, freshPipeline, pipeline, refreshPipeline } from "./pipeline-state.svelte";

const { app, waiting } = vi.hoisted(() => ({ app: { currentId: "甲", overlay: null }, waiting: [] as ((outcome: unknown) => void)[] }));
const answer = vi.hoisted(() => () => new Promise((resolve) => waiting.push(resolve)));
vi.mock("./state.svelte", () => ({
  app,
  availableAll: () => true,
  call: answer,
  callBackground: answer,
  cancelCall: vi.fn(),
  foregroundBusy: () => false,
  onWriteDone: () => () => {},
  withProject: (params: object) => params,
}));

const settle = async (): Promise<void> => {
  for (let turn = 0; turn < 20; turn += 1) {
    await Promise.resolve();
  }
};

it("plt_019 正在取状态时刚做完一件事：取完马上再取一次，只补一次", async () => {
  void refreshPipeline();
  await settle();
  expect(waiting).toHaveLength(1);
  expect(await refreshPipeline(true)).toBeNull();
  expect(await refreshPipeline(true)).toBeNull();
  waiting[0]!({ ok: true, data: { caught_up: false, segments: [] } });
  await settle();
  expect(waiting).toHaveLength(2);
  waiting[1]!({ ok: true, data: { caught_up: true, segments: [] } });
  await settle();
  expect(pipeline.status?.caught_up).toBe(true);
  expect(waiting).toHaveLength(2);
});

it("plt_019 状态读得比间隔还慢：两处定时各来各的，不会首尾相接一直读", async () => {
  waiting.length = 0;
  vi.useFakeTimers();
  try {
    let busy = 0;
    const read = async (after = false): Promise<void> => {
      const before = waiting.length;
      const reading = refreshPipeline(after);
      await settle();
      if (waiting.length > before) {
        busy += 3000;
        const answer = waiting[waiting.length - 1]!;
        setTimeout(() => answer({ ok: true, data: { caught_up: true, segments: [] } }), 3000);
      }
      await reading;
    };
    // 两个定时器各自读完再等 5 秒，错开 1 秒起
    let stop = false;
    const loop = async (start: number): Promise<void> => {
      await new Promise((resolve) => setTimeout(resolve, start));
      while (!stop) {
        await read();
        await new Promise((resolve) => setTimeout(resolve, 5000));
      }
    };
    const loops = [loop(0), loop(1000)];
    await vi.advanceTimersByTimeAsync(600_000);
    const reads = waiting.length;
    stop = true;
    await vi.advanceTimersByTimeAsync(20_000);
    await Promise.all(loops);
    expect(reads * 3000, "600 秒里花在读状态上的").toBeLessThan(600_000 * 0.8);
    expect(busy, "没有不经定时器补出来的读取").toBe(waiting.length * 3000);
  } finally {
    vi.useRealTimers();
  }
});

it("plt_019 要一份从现在开始读的状态：正在取的那次是之前发的，等补的那次回来才算", async () => {
  waiting.length = 0;
  void refreshPipeline();
  await settle();
  let fresh = false;
  const done = freshPipeline().then(() => {
    fresh = true;
  });
  const answer = { ok: true, data: { caught_up: true, segments: [] } };
  waiting[0]!(answer);
  await settle();
  expect(waiting).toHaveLength(2);
  expect(fresh, "之前发的那次回来了还不算").toBe(false);
  waiting[1]!(answer);
  await done;
  expect(fresh).toBe(true);
});

it("plt_019 同一次算风险里份数不倒退；重新算、又导入、又回去抽取、换了项目，照核心报的写", async () => {
  const show = async (done: number, total = 2000, more: object = {}, front: object[] = []): Promise<number | undefined> => {
    waiting.length = 0;
    const read = refreshPipeline();
    await settle();
    waiting[0]!({ ok: true, data: { caught_up: false, segments: [...front, { segment: "risk", unit: "document", state: "queued", total, done, running: 0, pending: total - done, failed: 0, ...more }] } });
    await read;
    return currentOverall()?.risk?.done;
  };
  expect(await show(1515)).toBe(1515);
  expect(await show(1490), "只小了一次，不跟").toBe(1515);
  expect(await show(1520)).toBe(1520);
  expect(await show(20), "规则变了重新算").toBe(1520);
  expect(await show(24), "一直是小的，照核心报的写").toBe(24);
  expect(await show(1500)).toBe(1500);
  expect(await show(1480, 2100), "途中又导入资料，算新的一次").toBe(1480);
  expect(await show(2100, 2100, { state: "idle", pending: 0 })).toBeUndefined();
  expect(await show(20, 2100), "做完再算，从头记").toBe(20);
  const extract = { segment: "extract", unit: "document", state: "running", total: 2100, done: 2000, running: 0, pending: 100, failed: 0 };
  expect(await show(20, 2100, {}, [extract])).toBeUndefined();
  expect(await show(5, 2100)).toBe(5);
  app.currentId = "丙";
  expect(await show(3, 2100), "另一个项目").toBe(3);
  app.currentId = "甲";
});
