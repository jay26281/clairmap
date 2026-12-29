// 启动直接打开旧项目：外壳一起来后台推进就在跑，也要让升级先做，不和自己抢写锁。
// REQ: PRJ-004、PLT-019
import { expect, test, vi } from "vitest";
import { startRunner } from "./pipeline-state.svelte";
import { app, start } from "./state.svelte";

const { sent, pending, run, commands } = vi.hoisted(() => {
  const commands = ["project.list", "project.stats", "finding.marks", "config.get", "pipeline.status", "pipeline.run", "pipeline.failures", "pipeline.retry"];
  const sent: string[] = [];
  /** 挂起的调用，由测试放行。 */
  const pending = new Map<string, () => void>();
  let old = true;
  const answers: Record<string, () => unknown> = {
    "project.list": () => ({ projects: [{ id: "甲", status: "active", is_default: false, current: true }], current_id: "甲" }),
    "project.stats": () => ({ project_id: "甲", documents: 1 }),
    "config.get": () => ({ value: true }),
    "pipeline.status": () => ({ segments: [{ segment: "parse", state: "queued", total: 3, done: 0, running: 0, pending: 3, failed: 0 }], caught_up: false }),
    "pipeline.run": () => ({ segments: [{ segment: "parse", processed: 0, failed: 0, remaining: 3, state: "queued" }], caught_up: false }),
  };
  const run = async (name: string): Promise<unknown> => {
    sent.push(name);
    // 取遮挡设置、核版本都要一会儿；升级由测试放行。
    if (name === "config.get" || name === "finding.marks") {
      await new Promise((resolve) => setTimeout(resolve, 200));
    }
    if (name === "project.stats" && old) {
      await new Promise<void>((resolve) => pending.set(name, resolve));
      old = false;
    }
    if (name === "finding.marks" && old) {
      return { ok: false, error: { code: "CONFLICT", message: "项目库版本不匹配", hint: "升级项目库再重试", advice: { code: "database.behind", message: "升级项目库再重试", params: {} } }, notices: [], suggestions: [] };
    }
    return { ok: true, data: answers[name]?.() ?? {}, notices: [], suggestions: [] };
  };
  return { sent, pending, run, commands };
});
vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  cancelCommand: () => Promise.resolve(true),
  commandManifest: () => Promise.resolve(commands.map((name) => ({ name, effect: "read_only", scope: "project", password_input: false }))),
  displayRules: () => Promise.resolve({ names: [[0, 31]], content: [[0, 8]] }),
}));
vi.mock("./commands", async (importOriginal) => ({ ...(await importOriginal<typeof import("./commands")>()), run }));

test("prj_004 启动时后台推进等升级做完才发，遮挡设置先取到", async () => {
  vi.useFakeTimers();
  const stop = startRunner();
  try {
    const starting = start();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(app.opening).toMatchObject({ projectId: "甲", phase: "upgrading" });
    expect(app.ready).toBe(true);
    expect(app.mask).toBe(true);
    expect(sent).not.toContain("pipeline.run");
    pending.get("project.stats")!();
    await vi.advanceTimersByTimeAsync(6_000);
    await starting;
    expect(app.opening).toBeNull();
    expect(sent).toContain("pipeline.run");
  } finally {
    stop();
    vi.useRealTimers();
  }
});
