import { mount, tick, unmount } from "svelte";
import { expect, test, vi } from "vitest";
import Analysis from "./Analysis.svelte";

const { call, callBackground, pushNotice } = vi.hoisted(() => ({ call: vi.fn(), callBackground: vi.fn(), pushNotice: vi.fn() }));
vi.mock("../lib/state.svelte", async (original) => ({
  ...await original<typeof import("../lib/state.svelte")>(),
  app: { currentId: "project", job: null },
  available: (name: string) => ["llm.dictionary-list", "llm.dictionary-resume", "llm.dictionary-revoke", "llm.dictionary-undo-upgrade"].includes(name),
  call,
  callBackground,
  navigate: vi.fn(),
  projectArchived: () => false,
  pushNotice,
  resumeAnalysis: vi.fn(),
  withProject: (params: Record<string, unknown>) => ({ ...params, project: "project" }),
}));

const message = "2 条旧词条来源未知，注销资料不会停用它们。";
const collecting = "模型词表照常收集。";
const beforeRevoke = { ok: true, data: { revoked: false, unknown_sources: { count: 2, message, fix: "撤销词表提示" } } };
const afterRevoke = { ok: true, data: { revoked: true } };

// REQ: LLM-006, SEC-011
test("桌面提示升级停用与重抽，并通过确认命令撤回", async () => {
  const history = "升级停用了 1 条词条。";
  const stale = "已有的命中要 extract run --stale 后才退役。";
  const reanalyze = "在桌面打开资料检视器，在“语义分析”的“任务”中选“表头映射”或“块抽取”，再点“语义分析”。随手记的“笔记抽取”请用命令行。";
  let restored = false;
  let read = false;
  const respond = async (name: string, params: Record<string, unknown>) => {
    if (name === "llm.queue") return { ok: true };
    if (name === "llm.dictionary-list") {
      const upgrade = read ? {
        stopped: 1,
        restorable: restored ? 0 : 1,
        message: restored ? history : `${history}${stale}${reanalyze}`,
        fix: restored ? reanalyze : "运行 clairmap llm dictionary-undo-upgrade --project project 并确认。",
      } : undefined;
      read = true;
      return { ok: true, data: { revoked: false, upgrade } };
    }
    expect(name).toBe("llm.dictionary-undo-upgrade");
    expect(params).toEqual({ project: "project" });
    restored = true;
    return { ok: true, data: { restored: 1 } };
  };
  call.mockImplementation(respond);
  callBackground.mockImplementation(respond);
  await withPage(async (root) => {
    const label = "撤回升级停用";
    expect(findButton(root, label)).toBeUndefined();
    await vi.advanceTimersByTimeAsync(10000);
    await tick();
    expect(root.textContent).toContain(history);
    expect(root.textContent).toContain(stale);
    expect(root.textContent).toContain(reanalyze);
    expect(root.textContent).not.toContain("--project project");
    const button = findButton(root, label);
    expect(button).toBeDefined();
    button?.click();
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    expect(pushNotice).toHaveBeenCalledWith("已恢复 1 条升级时停用的词条。", { sticky: false });
    expect(findButton(root, label)).toBeUndefined();
    expect(root.textContent).toContain(reanalyze);
    expect(root.textContent).toContain(history);
    expect(root.textContent).not.toContain(stale);
  });
});

async function withPage(check: (root: HTMLElement) => Promise<void>): Promise<void> {
  vi.useFakeTimers();
  const root = document.createElement("div");
  document.body.appendChild(root);
  const view = mount(Analysis, { target: root });
  try {
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    await check(root);
  } finally {
    await unmount(view);
    root.remove();
    vi.useRealTimers();
  }
}

function findButton(root: Node, label: string): HTMLButtonElement | undefined {
  if (root instanceof Element && root.tagName === "BUTTON" && root.textContent?.trim() === label) {
    return root as HTMLButtonElement;
  }
  for (const child of Array.from(root.childNodes)) {
    const found = findButton(child, label);
    if (found) return found;
  }
}

// REQ: LLM-006
test("在别的窗口撤销词表后，分析页定时更新来源未知提示", async () => {
  let revoked = false;
  const respond = async (name: string) => {
    if (name === "llm.queue") return { ok: true };
    if (name === "llm.dictionary-list") {
      return revoked ? afterRevoke : beforeRevoke;
    }
    throw new Error(`测试未设置命令 ${name}`);
  };
  call.mockImplementation(respond);
  callBackground.mockImplementation(respond);
  await withPage(async (root) => {
    expect(root.textContent).toContain(message);
    revoked = true;
    await vi.advanceTimersByTimeAsync(10000);
    await tick();
    expect(root.textContent).not.toContain(message);
    expect(callBackground).toHaveBeenCalledWith("llm.dictionary-list", { project: "project" });
  });
});

// REQ: LLM-006
test("本页恢复收集后，另一窗口撤销会刷新词表状态", async () => {
  let revoked = false;
  const respond = async (name: string) => {
    if (name === "llm.queue") return { ok: true };
    if (name === "llm.dictionary-resume") return { ok: true, data: { revoked: false, changed: true } };
    if (name === "llm.dictionary-list") return revoked ? afterRevoke : beforeRevoke;
    throw new Error(`测试未设置命令 ${name}`);
  };
  call.mockImplementation(respond);
  callBackground.mockImplementation(respond);
  await withPage(async (root) => {
    const resume = findButton(root, "恢复收集");
    expect(resume).toBeDefined();
    resume?.click();
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    expect(root.textContent).toContain(collecting);
    revoked = true;
    await vi.advanceTimersByTimeAsync(10000);
    await tick();
    expect(root.textContent).not.toContain(message);
    expect(root.textContent).not.toContain(collecting);
  });
});

// REQ: LLM-006
test("词表查询比轮询间隔慢时，已返回的撤销结果仍会更新计数", async () => {
  call.mockImplementation(async (name: string) => name === "llm.queue" ? { ok: true } : beforeRevoke);
  callBackground.mockImplementation((name: string) => name === "llm.queue"
    ? Promise.resolve({ ok: true })
    : new Promise((resolve) => setTimeout(() => resolve(afterRevoke), 11000)));
  await withPage(async (root) => {
    expect(root.textContent).toContain(message);
    await vi.advanceTimersByTimeAsync(21000);
    await tick();
    expect(root.textContent).not.toContain(message);
  });
});

// REQ: LLM-006
test("迟到的旧词表结果不会覆盖已采用的撤销结果", async () => {
  call.mockImplementation(async (name: string) => name === "llm.queue" ? { ok: true } : beforeRevoke);
  let reads = 0;
  callBackground.mockImplementation((name: string) => {
    if (name === "llm.queue") return Promise.resolve({ ok: true });
    return ++reads === 1
      ? new Promise((resolve) => setTimeout(() => resolve(beforeRevoke), 11000))
      : Promise.resolve(afterRevoke);
  });
  await withPage(async (root) => {
    expect(root.textContent).toContain(message);
    await vi.advanceTimersByTimeAsync(20000);
    expect(root.textContent).not.toContain(message);
    await vi.advanceTimersByTimeAsync(1000);
    await tick();
    expect(root.textContent).not.toContain(message);
  });
});

// REQ: LLM-006
test("本页撤销成功后，较早的轮询返回且后续刷新失败也不会恢复旧提示", async () => {
  let revoked = false;
  let replyToPoll!: (value: unknown) => void;
  let pollStarted = false;
  let failedReads = 0;
  const delayed = new Promise(resolve => {
    replyToPoll = resolve;
  });
  call.mockImplementation(async (name: string, params: Record<string, string>) => {
    expect(params.project).toBe("project");
    if (name === "llm.queue") return { ok: true };
    if (name === "llm.dictionary-list") {
      if (!revoked) return beforeRevoke;
      failedReads += 1;
      return { ok: false };
    }
    if (name === "llm.dictionary-revoke") {
      revoked = true;
      return { ok: true, data: { revoked: true, changed: true } };
    }
    throw new Error(name);
  });
  callBackground.mockImplementation((name: string) => {
    if (name === "llm.queue") return Promise.resolve({ ok: true });
    expect(name).toBe("llm.dictionary-list");
    pollStarted = true;
    return delayed;
  });
  await withPage(async (root) => {
    expect(root.textContent).toContain(message);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(pollStarted).toBe(true);
    const revoke = findButton(root, "撤销模型词表");
    expect(revoke).toBeDefined();
    revoke?.click();
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    expect(revoked).toBe(true);
    expect(failedReads).toBe(1);
    expect(root.textContent).not.toContain(message);
    expect(root.textContent).toContain("模型词表已撤销，不再收集。");
    replyToPoll(beforeRevoke);
    await vi.advanceTimersByTimeAsync(1);
    await tick();
    expect(root.textContent).not.toContain(message);
    expect(root.textContent).not.toContain(collecting);
    expect(root.textContent).toContain("模型词表已撤销，不再收集。");
  });
});

// REQ: LLM-006, SEC-011
test("只停用来源未知旧词条并保持收集", async () => {
  let stopped = false;
  const respond = async (name: string, params: Record<string, unknown>) => {
    if (name === "llm.queue") return { ok: true };
    if (name === "llm.dictionary-list") {
      return stopped ? { ok: true, data: { revoked: false } } : beforeRevoke;
    }
    expect(name).toBe("llm.dictionary-revoke");
    expect(params).toEqual({ project: "project", unknown_only: true });
    stopped = true;
    return { ok: true, data: { revoked: false, changed: true, stopped_unknown: 1, discarded_unknown: 2 } };
  };
  call.mockImplementation(respond);
  callBackground.mockImplementation(respond);
  await withPage(async (root) => {
    const label = "清除未知来源登记";
    const button = findButton(root, label);
    expect(button).toBeDefined();
    button?.click();
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    expect(stopped).toBe(true);
    expect(pushNotice).toHaveBeenCalledWith(expect.stringContaining("清除 2 条未知来源登记，实际停用 1 条旧词条"), { sticky: false });
    expect(root.textContent).toContain(collecting);
    expect(root.textContent).not.toContain(message);
    expect(findButton(root, label)).toBeUndefined();
  });
});
