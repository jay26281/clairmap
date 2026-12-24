// 状态正在取的时候又要一次：取完马上再取，页面不必等下一轮定时才看到做完。
// REQ: PLT-019
import { expect, it, vi } from "vitest";
import { pipeline, refreshPipeline } from "./pipeline-state.svelte";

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

it("plt_019 正在取状态时又要一次：取完马上再取一次，只补一次", async () => {
  const settle = async (): Promise<void> => {
    for (let turn = 0; turn < 20; turn += 1) {
      await Promise.resolve();
    }
  };
  void refreshPipeline();
  await settle();
  expect(waiting).toHaveLength(1);
  expect(await refreshPipeline()).toBeNull();
  expect(await refreshPipeline()).toBeNull();
  waiting[0]!({ ok: true, data: { caught_up: false, segments: [] } });
  await settle();
  expect(waiting).toHaveLength(2);
  waiting[1]!({ ok: true, data: { caught_up: true, segments: [] } });
  await settle();
  expect(pipeline.status?.caught_up).toBe(true);
  expect(waiting).toHaveLength(2);
});
