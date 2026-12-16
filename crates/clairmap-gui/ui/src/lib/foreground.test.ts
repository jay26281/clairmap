// 前台写命令与后台推进的让行（gui.md 第 6.16 节“后台推进”，BUG-11）：本窗口有写命令在跑时，后台循环不发调用，
// 写命令结束时唤醒它。与 Rust 一侧的通道换成桩：命令清单由测试给出，命令调用挂起到测试放行。

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { ManifestEntry } from "./ipc";

let manifest: ManifestEntry[] = [];
const pending = new Map<string, () => void>();
/** 挂起的命令放行时给的结果（缺省成功、无数据）。 */
const replies = new Map<string, unknown>();
/** 挂起到测试放行的命令；启动时取项目、统计等其余调用立即返回。 */
const HELD = new Set(["finding.run", "import", "doc.delete", "pipeline.run", "doc.list"]);

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  commandManifest: () => Promise.resolve(manifest),
  displayRules: () => Promise.resolve({ names: [[0, 31]], content: [[0, 8]] }),
}));

vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string) =>
    !HELD.has(name)
      ? Promise.resolve({ ok: true, data: name === "project.list" ? { projects: [], current_id: null } : null, notices: [], suggestions: [] })
      : new Promise((resolve) => pending.set(name, () => resolve(replies.get(name) ?? { ok: true, data: null, notices: [], suggestions: [] }))),
  runWithPassword: () => Promise.resolve({ ok: true, notices: [], suggestions: [] }),
}));

const state = await import("./state.svelte");

function entry(name: string, effect: ManifestEntry["effect"]): ManifestEntry {
  return { name, effect, scope: "project", password_input: false };
}

async function settle(name: string): Promise<void> {
  const release = pending.get(name);
  expect(release, `${name} 应当在等待`).toBeDefined();
  pending.delete(name);
  release!();
  await Promise.resolve();
}

describe("前台写命令期间后台推进让行", () => {
  beforeEach(async () => {
    pending.clear();
    replies.clear();
    manifest = [
      entry("project.list", "read_only"),
      entry("doc.list", "read_only"),
      entry("pipeline.run", "write"),
      entry("finding.run", "write"),
      entry("import", "write"),
      entry("doc.delete", "destructive"),
    ];
    await state.start();
  });

  it("plt_019 风险分析、导入、删除在跑时算前台写命令，结束时唤醒后台（BUG-11）", async () => {
    const woke: string[] = [];
    const off = state.onWriteDone(() => woke.push("wake"));
    expect(state.foregroundBusy()).toBe(false);
    for (const name of ["finding.run", "import", "doc.delete"] as const) {
      const call = state.call(name, {});
      expect(state.foregroundBusy(), name).toBe(true);
      await settle(name);
      await call;
      expect(state.foregroundBusy(), name).toBe(false);
    }
    expect(woke).toEqual(["wake", "wake", "wake"]);
    off();
  });

  it("plt_019 后台推进本身与只读命令不算前台写命令", async () => {
    for (const name of ["pipeline.run", "doc.list"] as const) {
      const call = state.call(name, {});
      expect(state.foregroundBusy(), name).toBe(false);
      await settle(name);
      await call;
    }
  });

  it("plt_019 两条写命令叠在一起时，两条都结束才不算忙", async () => {
    const first = state.call("finding.run", {});
    const second = state.call("import", {});
    await settle("finding.run");
    await first;
    expect(state.foregroundBusy()).toBe(true);
    await settle("import");
    await second;
    expect(state.foregroundBusy()).toBe(false);
  });
});

describe("风险分析是前台长任务（BUG-11）", () => {
  beforeEach(async () => {
    pending.clear();
    replies.clear();
    manifest = [entry("project.list", "read_only"), entry("finding.run", "write"), entry("import", "write")];
    await state.start();
    state.app.activity = [];
    state.app.findingRun = null;
  });

  const result = { documents: 9, findings_new: 8, findings_changed: 0, findings_gone: 0, pending: 0, failed: 0, caught_up: true, interrupted: false };

  it("plt_019 在跑时登记成前台任务，带进度标记，任务面板与发现页都看得到", async () => {
    replies.set("finding.run", { ok: true, data: result, notices: [], suggestions: [] });
    const run = state.startFindingRun({ all: true });
    expect(state.app.job?.kind).toBe("finding");
    expect(state.app.job?.token).toBeTruthy();
    expect(state.findingRunning()).toBe(true);
    // 同一时间只有一个长操作：再点不会再发
    expect(await state.startFindingRun({ all: true })).toBeNull();
    await settle("finding.run");
    await run;
    expect(state.app.job).toBeNull();
    expect(state.findingRunning()).toBe(false);
    expect(state.app.activity[0]?.kind).toBe("finding");
    expect(state.app.activity[0]?.ok).toBe(true);
    expect(state.app.activity[0]?.route).toEqual({ page: "findings", filters: {} });
  });

  it("plt_019 结果留在应用状态里（离开发现页再回来仍在）：跑完、失败、停止各有说明", async () => {
    replies.set("finding.run", { ok: true, data: result, notices: [], suggestions: [] });
    let run = state.startFindingRun({ all: true });
    await settle("finding.run");
    await run;
    const done = state.app.findingRun;
    expect(done?.ok).toBe(true);
    expect(done?.text).toContain("9");

    replies.set("finding.run", { ok: false, error: { code: "BUSY", message: "项目正忙" }, notices: [], suggestions: [] });
    run = state.startFindingRun({ stale: true });
    // 新的一次开始时清掉上一次的结果
    expect(state.app.findingRun).toBeNull();
    await settle("finding.run");
    await run;
    expect(state.app.findingRun?.ok).toBe(false);
    expect(state.app.findingRun?.text).toBe("项目正忙");
    expect(state.app.findingRun!.stamp).toBeGreaterThan(done!.stamp);

    replies.set("finding.run", { ok: true, data: { ...result, caught_up: false, interrupted: true }, notices: [], suggestions: [] });
    run = state.startFindingRun({ all: true });
    await settle("finding.run");
    await run;
    expect(state.app.findingRun?.ok).toBe(true);
    expect(state.app.findingRun?.text).toContain("停止");
  });

  it("plt_019 另有长操作在跑时不开始风险分析", async () => {
    state.app.job = { kind: "import", token: "job-x", progress: null, projectId: null, startedAt: 0 };
    expect(await state.startFindingRun({ all: true })).toBeNull();
    expect(pending.has("finding.run")).toBe(false);
    state.app.job = null;
  });
});
