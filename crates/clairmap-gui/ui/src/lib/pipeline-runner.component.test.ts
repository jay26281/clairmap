// 后台推进：项目还在升级时不发，放出来以后接上。
// REQ: PRJ-004、PLT-019
import { expect, test, vi } from "vitest";
import { startRunner } from "./pipeline-state.svelte";

const { app, sent, answer } = vi.hoisted(() => {
  const sent: string[] = [];
  const answer = (name: string): Promise<unknown> => {
    sent.push(name);
    const data =
      name === "pipeline.status"
        ? { segments: [{ segment: "parse", state: "queued", total: 3, done: 0, running: 0, pending: 3, failed: 0 }], caught_up: false }
        : { segments: [{ segment: "parse", processed: 0, failed: 0, remaining: 3, state: "queued" }], caught_up: false };
    return Promise.resolve({ ok: true, data, notices: [], suggestions: [] });
  };
  return { app: { currentId: "乙", overlay: null, opening: null as unknown }, sent, answer };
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
