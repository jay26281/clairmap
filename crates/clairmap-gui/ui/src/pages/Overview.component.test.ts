// 概览：哪一块没读到就在那一块写出来，不整块不见。
// REQ: PRJ-004
import { mount, tick, unmount } from "svelte";
import { beforeEach, expect, test, vi } from "vitest";
import Overview from "./Overview.svelte";

const { app, call, callUrgent, entityTotals, refreshStats } = vi.hoisted(() => ({
  app: { currentId: "project", stats: null as unknown, job: null, projects: [] },
  call: vi.fn(),
  callUrgent: vi.fn(),
  entityTotals: vi.fn(),
  refreshStats: vi.fn(),
}));
vi.mock("../lib/state.svelte", () => ({
  app,
  available: () => true,
  availableAll: () => true,
  call,
  callUrgent,
  currentRules: () => ({ names: [], content: [] }),
  entityTotals,
  entityType: (id: string) => ({ id, name: id, category: "", secret: false }),
  hasArg: () => true,
  navigate: vi.fn(),
  openNote: vi.fn(),
  projectArchived: () => false,
  refreshStats,
  stage: vi.fn(),
  startExtract: vi.fn(),
  withProject: (params: object) => ({ ...params, project: "project" }),
}));
vi.mock("../lib/pipeline-state.svelte", async () => {
  const { fromStore, writable } = await import("svelte/store");
  const status = fromStore(writable<unknown>(null));
  return { anyPaused: () => false, currentStatus: () => status.current, freshPipeline: () => Promise.resolve(), isPaused: () => false, pipeline: { riskRuns: 0, running: false }, currentStall: () => null, setStatus: (next: unknown) => (status.current = next) };
});
vi.mock("../lib/ipc", () => ({ pickPaths: vi.fn() }));
vi.mock("../lib/registry", () => ({ BATCH_TYPE: { open: vi.fn() }, visiblePending: () => [{ id: "failed", title: "nav.pending", icon: "inbox", count: () => 1 }] }));

const stats = { project_id: "project", documents: 2, files: 2, notes: 0, total_size: 10, batches: 1, parse: [], attention: {} };
const failure = { ok: false, error: { code: "CONFLICT", message: "项目库版本不匹配" } };
const findings = { by_severity: [{ code: "high", count: 3 }], by_state: [], by_type: [], by_band: [] };
const extracted = (count: number) => ({ ok: true, data: { documents_extracted: count, documents_stale: 0, tasks: [], mentions: [] } });

function elements(root: Node): HTMLElement[] {
  return Array.from(root.childNodes).flatMap((child) => [...(child instanceof Element ? [child as HTMLElement] : []), ...elements(child)]);
}

/** 标题是 `title` 的那一块。 */
function block(root: HTMLElement, title: string): HTMLElement | undefined {
  return elements(root).find((node) => (node.getAttribute("class") ?? "").split(" ").includes("card") && (node.textContent ?? "").trim().startsWith(title));
}

async function show(check: (root: HTMLElement) => Promise<void>): Promise<void> {
  const root = document.createElement("div");
  document.body.appendChild(root);
  const view = mount(Overview, { target: root });
  const settle = async (): Promise<void> => {
    for (let turn = 0; turn < 200; turn += 1) {
      await Promise.resolve();
    }
    await tick();
  };
  await settle();
  try {
    await check(root);
  } finally {
    await unmount(view);
    root.remove();
  }
}

beforeEach(() => {
  vi.clearAllMocks();
  app.stats = stats;
  callUrgent.mockImplementation((name, params) => call(name, params));
});

test("prj_004 各块读失败时仍在原处，写没读到", async () => {
  call.mockResolvedValue(failure);
  entityTotals.mockResolvedValue(null);
  await show(async (root) => {
    for (const title of ["实体", "风险发现", "抽取", "最近导入", "模型"]) {
      expect(block(root, title)?.textContent, title).toContain("没读到");
    }
  });
});

test("prj_004 统计没读到时，数量与解析写没读到，读到的别的块照常显示", async () => {
  app.stats = null;
  call.mockImplementation((name: string) => Promise.resolve(name === "finding.stats" ? { ok: true, data: findings } : failure));
  entityTotals.mockResolvedValue({ total: 7, byType: new Map(), complete: true });
  await show(async (root) => {
    expect(block(root, "文件")?.textContent).toContain("没读到");
    expect(block(root, "解析情况")?.textContent).toContain("没读到");
    expect(block(root, "实体")?.textContent).toContain("7");
    expect(block(root, "风险发现")?.textContent).toContain("3");
  });
});

test("prj_004 没读到的块点重试后补上", async () => {
  call.mockResolvedValue(failure);
  entityTotals.mockResolvedValue(null);
  await show(async (root) => {
    call.mockImplementation((name: string) => Promise.resolve(name === "finding.stats" ? { ok: true, data: findings } : failure));
    const retry = elements(block(root, "风险发现")!).find((node) => node.tagName === "BUTTON" && node.textContent?.trim() === "重新读取");
    expect(retry).toBeDefined();
    retry?.click();
    for (let turn = 0; turn < 30; turn += 1) {
      await Promise.resolve();
    }
    await tick();
    expect(block(root, "风险发现")?.textContent).toContain("3");
    expect(block(root, "风险发现")?.textContent).not.toContain("没读到");
  });
});

test("prj_004 统计没读到时，待处理也写没读到，不当成没有", async () => {
  app.stats = null;
  call.mockResolvedValue(failure);
  entityTotals.mockResolvedValue(null);
  await show(async (root) => {
    expect(root.textContent).toContain("待处理");
    expect(block(root, "待处理")?.textContent).toContain("没读到");
  });
});

test("prj_004 刚切过来、统计还没回来：各块先放框，写统计中", async () => {
  app.stats = null;
  call.mockReturnValue(new Promise(() => {}));
  entityTotals.mockReturnValue(new Promise(() => {}));
  refreshStats.mockReturnValue(new Promise(() => {}));
  await show(async (root) => {
    for (const title of ["文件", "实体", "风险发现", "解析情况", "最近导入", "模型", "抽取"]) {
      expect(block(root, title)?.textContent, title).toContain("统计");
    }
    expect(root.textContent).not.toContain("没读到");
  });
  refreshStats.mockReset();
});

test("grf_008 重抽、重算在后台做完，概览自己换成新结果", async () => {
  const { setStatus } = (await import("../lib/pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
  const risk = (state: string, extra: object = {}) => ({ caught_up: state === "idle", segments: [{ segment: "risk", state, total: 2, done: 2, running: 0, pending: 0, failed: 0 }], ...extra });
  let high = 3;
  call.mockImplementation((name: string) => Promise.resolve(name === "finding.stats" ? { ok: true, data: { ...findings, by_severity: [{ code: "high", count: high }] } } : failure));
  entityTotals.mockResolvedValue({ total: 7, byType: new Map(), complete: true });
  setStatus(risk("waiting", { reextract: { rules_changed: 2, missing_model_terms: 0, waiting_risk: 2 } }));
  await show(async (root) => {
    expect(block(root, "风险发现")?.textContent).toContain("3");
    high = 4;
    setStatus(risk("idle"));
    for (let turn = 0; turn < 10; turn += 1) {
      await tick();
      await Promise.resolve();
    }
    expect(block(root, "风险发现")?.textContent).toContain("4");
    // 重读没读到：留着上一次的数，不退回统计中
    call.mockResolvedValue(failure);
    setStatus(risk("waiting"));
    for (let turn = 0; turn < 10; turn += 1) {
      await tick();
      await Promise.resolve();
    }
    expect(block(root, "风险发现")?.textContent).toContain("4");
    expect(block(root, "风险发现")?.textContent).not.toContain("统计");
  });
  setStatus(null);
});

test("grf_001 总数还在往下数：先写数到的，不空着；手里有数完的不换成半截的；离开以后告诉它不用数了", async () => {
  call.mockResolvedValue(failure);
  let finish: (totals: unknown) => void = () => {};
  entityTotals.mockImplementation(() => new Promise((resolve) => (finish = resolve)));
  const { setStatus } = (await import("../lib/pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
  const graph = (state: string, pending: number) => ({ caught_up: pending === 0, segments: [{ segment: "graph", state, total: 9, done: 9 - pending, running: 0, pending, failed: 0 }] });
  setStatus(graph("running", 3));
  let reader: { moving: () => boolean; alive: () => boolean; partial: (soFar: unknown) => void } | null = null;
  const half = { total: 1000, byType: new Map(), complete: false, counting: true };
  await show(async (root) => {
    reader = entityTotals.mock.calls[0]![0];
    expect(reader!.moving(), "图谱还在做").toBe(true);
    setStatus(graph("idle", 0));
    await tick();
    expect(reader!.moving()).toBe(false);
    expect(reader!.alive()).toBe(true);
    reader!.partial(half);
    await tick();
    expect(block(root, "实体")?.textContent).toContain(`${(1000).toLocaleString()}+`);
    expect(block(root, "实体")?.textContent).toContain("还在往下数");
    finish({ total: 64_007, byType: new Map(), complete: true });
    for (let turn = 0; turn < 10; turn += 1) {
      await tick();
    }
    reader!.partial(half);
    await tick();
    expect(block(root, "实体")?.textContent).toContain((64_007).toLocaleString());
    expect(block(root, "实体")?.textContent).not.toContain("+");
  });
  expect(reader!.alive()).toBe(false);
  setStatus(null);
});

test("nfr_002 后台做完重读时不等实体总数：总数还在数，风险没读到的照样过一会儿自己再读", async () => {
  const { setStatus } = (await import("../lib/pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
  const risk = (state: string, pending = 0) => ({ caught_up: state === "idle", segments: [{ segment: "risk", state, total: 2, done: 2 - pending, running: 0, pending, failed: 0 }] });
  const asked = (): number => call.mock.calls.filter(([name]) => name === "finding.stats").length;
  vi.useFakeTimers();
  try {
    call.mockImplementation((name: string) => Promise.resolve(name === "finding.stats" ? { ok: true, data: findings } : failure));
    entityTotals.mockImplementation(() => new Promise(() => {}));
    setStatus(risk("running", 1));
    await show(async () => {
      call.mockResolvedValue(failure);
      const before = asked();
      setStatus(risk("idle"));
      await vi.advanceTimersByTimeAsync(0);
      await tick();
      expect(asked()).toBe(before + 1);
      await vi.advanceTimersByTimeAsync(6000);
      expect(asked(), "没读到，自己再读一次").toBe(before + 2);
    });
  } finally {
    vi.useRealTimers();
    setStatus(null);
  }
});

test("grf_001 停在概览不动：解析做完、只剩索引，实体总数自己换成准的", async () => {
  const { setStatus } = (await import("../lib/pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
  const row = (segment: string, pending: number) => ({ segment, state: pending > 0 ? "running" : "idle", total: 9, done: 9 - pending, running: 0, pending, failed: 0 });
  call.mockResolvedValue(failure);
  entityTotals.mockResolvedValue({ total: 1000, byType: new Map(), complete: false });
  setStatus({ caught_up: false, segments: [row("parse", 3), row("index", 9)] });
  await show(async (root) => {
    expect(block(root, "实体")?.textContent).toContain("+");
    entityTotals.mockResolvedValue({ total: 1234, byType: new Map(), complete: true });
    setStatus({ caught_up: false, segments: [row("parse", 0), row("index", 5)] });
    for (let turn = 0; turn < 10; turn += 1) {
      await tick();
      await Promise.resolve();
    }
    expect(block(root, "实体")?.textContent).toContain((1234).toLocaleString());
    expect(block(root, "实体")?.textContent).not.toContain("+");
  });
  setStatus(null);
});

test("nfr_002 抽取走普通通道先发，其他块首读走高优先，实体总数等首批读取", async () => {
  const { setStatus } = (await import("../lib/pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
  const open: { name: string; back: (outcome: unknown) => void }[] = [];
  const sent: string[] = [];
  call.mockImplementation((name: string) => {
    sent.push(name);
    return new Promise((resolve) => open.push({ name, back: resolve }));
  });
  entityTotals.mockImplementation(() => new Promise(() => {}));
  setStatus(null);
  await show(async (root) => {
    expect(sent[0]).toBe("extract.status");
    expect(sent).toEqual(expect.arrayContaining(["project.show", "extract.status"]));
    expect(entityTotals).not.toHaveBeenCalled();
    const settle = async (): Promise<void> => {
      for (let turn = 0; turn < 60; turn += 1) {
        await Promise.resolve();
        await tick();
      }
    };
    // 第一次读还没回来，后台状态到了，引起一次重读
    setStatus({ caught_up: false, segments: [{ segment: "risk", state: "running", total: 2, done: 1, running: 0, pending: 1, failed: 0 }] });
    await settle();
    expect(sent.filter((name) => name === "finding.stats")).toHaveLength(2);
    const back = async (name: string): Promise<void> => {
      const at = open.findIndex((each) => each.name === name);
      expect(at, name).toBeGreaterThanOrEqual(0);
      open.splice(at, 1)[0]!.back(name === "finding.stats" ? { ok: true, data: findings } : { ok: true, data: name === "llm.config-list" ? { configs: [{}] } : null });
      await settle();
    };
    for (const name of ["finding.stats", "project.show", "llm.config-list", "batch.list"]) {
      expect(entityTotals, name).not.toHaveBeenCalled();
      await back(name);
    }
    expect(callUrgent.mock.calls.map(([name]) => name)).toEqual(["finding.stats", "project.show", "llm.config-list", "batch.list"]);
    expect(refreshStats).toHaveBeenCalledExactlyOnceWith(true);
    expect(entityTotals, "首批回来了才数总数，只数一次").toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ urgentFirst: true }));
    expect(block(root, "实体")?.textContent, "先占着位子").toContain("统计");
    await back("finding.stats");
    await back("llm.queue");
    expect(open.map((each) => each.name), "在读时合并重读要求").toEqual(["extract.status"]);
    open.shift()!.back(extracted(3));
    await settle();
    expect(open.map((each) => each.name), "读完再补一次").toEqual(["extract.status"]);
    expect(block(root, "抽取")?.textContent).toContain("已抽取 3 份");
    open.shift()!.back(extracted(4));
    await settle();
    expect(block(root, "抽取")?.textContent).toContain("已抽取 4 份");
  });
  setStatus(null);
});

test("nfr_002 实体总数卡住时，抽取卡仍能显示并随后台更新", async () => {
  const { setStatus } = (await import("../lib/pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
  const risk = (pending: number) => ({ caught_up: pending === 0, segments: [{ segment: "risk", state: pending ? "running" : "idle", total: 2, done: 2 - pending, running: 0, pending, failed: 0 }] });
  let count = 3;
  call.mockImplementation((name: string) => Promise.resolve(name === "extract.status" ? extracted(count) : name === "finding.stats" ? { ok: true, data: findings } : failure));
  entityTotals.mockReturnValue(new Promise(() => {}));
  setStatus(risk(1));
  try {
    await show(async (root) => {
      expect(entityTotals).toHaveBeenCalledTimes(1);
      expect(block(root, "实体")?.textContent).toContain("统计");
      expect(block(root, "抽取")?.textContent).toContain("已抽取 3 份");
      count = 4;
      call.mockClear();
      callUrgent.mockClear();
      entityTotals.mockClear();
      setStatus(risk(0));
      await vi.waitFor(() => expect(block(root, "抽取")?.textContent).toContain("已抽取 4 份"));
      expect(call.mock.calls.map(([name]) => name)).toEqual(["finding.stats", "extract.status"]);
      expect(callUrgent).not.toHaveBeenCalled();
      expect(entityTotals).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ urgentFirst: false }));
    });
  } finally {
    setStatus(null);
  }
});

test("nfr_002 离开概览后，在途的抽取状态读完也不再补读", async () => {
  const { setStatus } = (await import("../lib/pipeline-state.svelte")) as unknown as { setStatus: (next: unknown) => void };
  const asked = (command: string) => call.mock.calls.filter(([name]) => name === command).length;
  let finish!: (outcome: unknown) => void;
  call.mockImplementation((name: string) => name === "extract.status"
    ? new Promise((resolve) => { finish = resolve; })
    : Promise.resolve(name === "finding.stats" ? { ok: true, data: findings } : failure));
  entityTotals.mockResolvedValue(null);
  setStatus(null);
  try {
    await show(async () => {
      setStatus({ caught_up: true, segments: [] });
      await vi.waitFor(() => expect(asked("finding.stats")).toBe(2));
      expect(asked("extract.status")).toBe(1);
    });
    finish(extracted(3));
    await tick();
    expect(asked("extract.status")).toBe(1);
  } finally {
    setStatus(null);
  }
});
