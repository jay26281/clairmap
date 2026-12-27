// 后台推进：项目还在升级时不发，放出来以后接上。
// REQ: PRJ-004、PLT-019
import { expect, test, vi } from "vitest";
import { currentStall, pipeline, setAllPaused, setPaused, startRunner, watchPipeline } from "./pipeline-state.svelte";

const { app, sent, answer, core } = vi.hoisted(() => {
  const sent: string[] = [];
  /** 不为 null 时，状态与每一轮的结果照它给。 */
  const core = { status: null as unknown, run: null as unknown };
  const answer = (name: string): Promise<unknown> => {
    sent.push(name);
    const given = name === "pipeline.status" ? core.status : name === "pipeline.run" ? core.run : null;
    if (given) {
      return Promise.resolve({ notices: [], suggestions: [], ...(given as object) });
    }
    const data =
      name === "pipeline.status"
        ? { segments: [{ segment: "parse", state: "queued", total: 3, done: 0, running: 0, pending: 3, failed: 0 }], caught_up: false }
        : { segments: [{ segment: "parse", processed: 0, failed: 0, remaining: 3, state: "queued" }], caught_up: false };
    return Promise.resolve({ ok: true, data, notices: [], suggestions: [] });
  };
  return { app: { currentId: "乙", overlay: null, opening: null as unknown }, sent, answer, core };
});
vi.mock("./state.svelte", () => ({
  app,
  availableAll: () => true,
  call: answer,
  callBackground: answer,
  cancelCall: () => Promise.resolve(true),
  foregroundBusy: () => false,
  onWriteDone: () => () => {},
  withProject: (params: object) => params,
}));

test("prj_004 升级期间不发后台推进，放出来以后接上", async () => {
  vi.useFakeTimers();
  app.opening = { projectId: "乙", phase: "upgrading", error: null };
  const stop = startRunner();
  try {
    await vi.advanceTimersByTimeAsync(20_000);
    expect(sent).not.toContain("pipeline.run");
    app.opening = null;
    await vi.advanceTimersByTimeAsync(6_000);
    expect(sent).toContain("pipeline.run");
  } finally {
    stop();
    vi.useRealTimers();
  }
});

test("prj_004 升级期间定时取状态也不发，放出来以后接上", async () => {
  vi.useFakeTimers();
  sent.length = 0;
  app.opening = { projectId: "乙", phase: "checking", error: null };
  const stop = watchPipeline();
  try {
    await vi.advanceTimersByTimeAsync(20_000);
    app.opening = { projectId: "乙", phase: "upgrading", error: null };
    await vi.advanceTimersByTimeAsync(20_000);
    expect(sent).toEqual([]);
    app.opening = null;
    await vi.advanceTimersByTimeAsync(6_000);
    expect(sent).toContain("pipeline.status");
  } finally {
    stop();
    vi.useRealTimers();
  }
});

test("plt_019 只剩跨资料的风险：后台真的去做；白跑就记下原因、越歇越久，有进展就清掉", async () => {
  vi.useFakeTimers();
  const risk = (state: string) => ({ segment: "risk", state, total: 9, done: 9, running: 0, pending: 0, failed: 0 });
  const ran = (state: string, processed: number) => ({ segment: "risk", processed, failed: 0, remaining: 0, state });
  const runs = (): number => sent.filter((name) => name === "pipeline.run").length;
  sent.length = 0;
  core.status = { ok: true, data: { caught_up: false, segments: [risk("queued")] } };
  core.run = { ok: true, data: { caught_up: false, segments: [ran("queued", 0)] } };
  const stop = startRunner();
  try {
    await vi.advanceTimersByTimeAsync(1_000);
    expect(runs(), "待办是 0 也要发").toBe(1);
    expect(currentStall()?.why).toBe("idle");
    await vi.advanceTimersByTimeAsync(300_000);
    expect(runs(), "5 分钟里不空转").toBeLessThan(10);
    core.run = { ok: true, data: { caught_up: false, segments: [ran("waiting_lock", 0)] } };
    await vi.advanceTimersByTimeAsync(61_000);
    expect(currentStall()?.why).toBe("lock");
    core.run = { ok: false, error: { code: "IO", message: "磁盘满了" } };
    await vi.advanceTimersByTimeAsync(61_000);
    expect(currentStall()).toMatchObject({ why: "error", message: "磁盘满了" });
    app.currentId = "丙";
    expect(currentStall(), "别的项目的不算").toBeNull();
    app.currentId = "乙";
    core.run = { ok: true, data: { caught_up: true, segments: [ran("idle", 1)] } };
    core.status = { ok: true, data: { caught_up: true, segments: [risk("idle")] } };
    pipeline.status = null;
    core.status = { ok: true, data: { caught_up: false, segments: [risk("queued")] } };
    await vi.advanceTimersByTimeAsync(61_000);
    expect(currentStall()).toBeNull();
    // 暂停了任意一段，风险不做
    setPaused("index", true);
    await vi.advanceTimersByTimeAsync(10_000);
    const before = runs();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(runs()).toBe(before);
  } finally {
    setPaused("index", false);
    stop();
    core.status = core.run = null;
    vi.useRealTimers();
  }
});

test("plt_019 全部暂停时登记了的风险一直排着，恢复以后不用再点，后台自己接着做", async () => {
  vi.useFakeTimers();
  const runs = (): number => sent.filter((name) => name === "pipeline.run").length;
  sent.length = 0;
  core.status = { ok: true, data: { caught_up: false, segments: [{ segment: "risk", state: "queued", total: 9, done: 5, running: 0, pending: 4, failed: 0 }] } };
  setAllPaused(true);
  const stop = startRunner();
  try {
    await vi.advanceTimersByTimeAsync(120_000);
    expect(runs()).toBe(0);
    setAllPaused(false);
    await vi.advanceTimersByTimeAsync(6_000);
    expect(runs()).toBeGreaterThan(0);
  } finally {
    setAllPaused(false);
    stop();
    core.status = null;
    vi.useRealTimers();
  }
});
