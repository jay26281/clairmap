import { mount, tick, unmount } from "svelte";
import { expect, test, vi } from "vitest";
import Analysis from "./Analysis.svelte";

const { call, callBackground } = vi.hoisted(() => ({ call: vi.fn(), callBackground: vi.fn() }));
vi.mock("../lib/state.svelte", async (original) => ({
  ...await original<typeof import("../lib/state.svelte")>(),
  app: { currentId: "project", job: null },
  available: (name: string) => name === "llm.dictionary-list",
  call,
  callBackground,
  navigate: vi.fn(),
  projectArchived: () => false,
  pushNotice: vi.fn(),
  resumeAnalysis: vi.fn(),
  withProject: (params: Record<string, unknown>) => ({ ...params, project: "project" }),
}));

// REQ: LLM-006
test("在别的窗口撤销词表后，分析页定时更新来源未知提示", async () => {
  const message = "2 条旧词条来源未知，注销资料不会停用它们。";
  let revoked = false;
  const respond = async (name: string) => {
    if (name === "llm.queue") return { ok: true };
    if (name === "llm.dictionary-list") {
      return { ok: true, data: revoked ? {} : { unknown_sources: { count: 2, message, fix: "撤销词表提示" } } };
    }
    throw new Error(`测试未设置命令 ${name}`);
  };
  call.mockImplementation(respond);
  callBackground.mockImplementation(respond);
  vi.useFakeTimers();
  const root = document.createElement("div");
  document.body.appendChild(root);
  const view = mount(Analysis, { target: root });
  try {
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    expect(root.textContent).toContain(message);
    revoked = true;
    await vi.advanceTimersByTimeAsync(10000);
    await tick();
    expect(root.textContent).not.toContain(message);
    expect(callBackground).toHaveBeenCalledWith("llm.dictionary-list", { project: "project" });
  } finally {
    await unmount(view);
    root.remove();
    vi.useRealTimers();
  }
});
