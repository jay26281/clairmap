// 实体总数怎么翻页：实体上万的项目要翻几十页，不许把页面别的读取挤得排不上队。
// 后端换成照 pool.rs 的规矩排队的假队列：急用的排最前、有急用的在排在跑时普通的不开始，各一个位子。
// REQ: NFR-002、GRF-001
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { ManifestEntry } from "./ipc";

const PAGE_MS = 2700;
const PAGES = 65;
/** 各条读取自己要做多久。 */
const TOOK: Record<string, number> = { "entity.stats": PAGE_MS, "finding.stats": 400 };

interface Job {
  name: string;
  urgent: boolean;
  start: () => void;
}
const waiting: Job[] = [];
let running: { urgent: number; normal: number } = { urgent: 0, normal: 0 };
let calls: { name: string; urgent: boolean; cursor?: string; project?: string }[] = [];
let pages = PAGES;
let projection = "current";

function pump(): void {
  const urgent = waiting.findIndex((job) => job.urgent);
  if (urgent >= 0 && running.urgent === 0) {
    waiting.splice(urgent, 1)[0]!.start();
  } else if (urgent < 0 && running.urgent === 0 && running.normal === 0 && waiting.length > 0) {
    waiting.shift()!.start();
  }
}

function answer(name: string, params: { cursor?: string }): unknown {
  if (name !== "entity.stats") {
    return {};
  }
  const page = params.cursor ? Number(params.cursor) : 1;
  return { page_count: page < pages ? 1000 : 7, by_type: [], projection: { state: projection }, ...(page < pages ? { next_cursor: String(page + 1) } : {}) };
}

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  commandManifest: () => Promise.resolve(["project.list", "entity.stats", "finding.stats"].map((name): ManifestEntry => ({ name, effect: "read_only", scope: "project", password_input: false }))),
  displayRules: () => Promise.resolve({ names: [[0, 31]], content: [[0, 8]] }),
}));
vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string, params: { cursor?: string; project?: string }, _token: unknown, urgent: boolean) => {
    if (!(name in TOOK)) {
      return Promise.resolve({ ok: true, data: name === "project.list" ? { projects: [], current_id: null } : null, notices: [], suggestions: [] });
    }
    calls.push({ name, urgent, ...params });
    return new Promise((resolve) => {
      const lane = urgent ? "urgent" : "normal";
      waiting.push({
        name,
        urgent,
        start() {
          running[lane] += 1;
          setTimeout(() => {
            running[lane] -= 1;
            resolve({ ok: true, data: answer(name, params), notices: [], suggestions: [] });
            pump();
          }, TOOK[name]);
          pump();
        },
      });
      pump();
    });
  },
}));

const state = await import("./state.svelte");

const pass = (ms: number): Promise<unknown> => vi.advanceTimersByTimeAsync(ms);
/** 发一条普通读取，返回它从发出到回来等了多久。 */
async function ordinary(limit: number): Promise<number> {
  const from = Date.now();
  let back: number | null = null;
  void state.call("finding.stats", {}).then(() => (back = Date.now()));
  while (back === null && Date.now() - from < limit) {
    await pass(100);
  }
  return back === null ? Infinity : back - from;
}
const totalPages = (): number => calls.filter((call) => call.name === "entity.stats").length;

describe("实体总数翻页", () => {
  beforeEach(async () => {
    waiting.length = 0;
    running = { urgent: 0, normal: 0 };
    calls = [];
    pages = PAGES;
    projection = "current";
    await state.start();
    state.app.currentId = "a";
    vi.useFakeTimers();
  });
  afterEach(async () => {
    // 让还在翻的那条停下，不留到下一条测试
    state.app.currentId = null;
    await pass(PAGE_MS * 4);
    vi.useRealTimers();
  });

  it("nfr_002 概览与实体页同时在翻：别的读取至多被挡一页，一条接一条的读也一样", async () => {
    void state.entityTotals();
    void state.entityTotals();
    await pass(1000);
    for (let turn = 0; turn < 12; turn += 1) {
      // 后台每做完一批，页面又要一次
      void state.entityTotals();
      expect(await ordinary(60_000), `第 ${turn + 1} 条`).toBeLessThan(PAGE_MS + 1000);
      await pass(turn % 3 === 0 ? 0 : 1500);
    }
    expect(calls.filter((call) => call.name === "entity.stats" && call.urgent), "只有第一页算急用").toHaveLength(1);
  });

  it("grf_001 同一个项目同时只翻一条，都拿到同一个准数", async () => {
    const both = [state.entityTotals(), state.entityTotals()];
    await pass((PAGE_MS + 500) * PAGES);
    for (const totals of await Promise.all(both)) {
      expect(totals).toMatchObject({ total: 64_007, complete: true });
    }
    expect(totalPages()).toBe(PAGES);
  });

  it("grf_001 后台还在做：翻到第一页就停，写成至少；做完以后再要就是准数", async () => {
    let moving = true;
    const first = state.entityTotals(() => moving);
    await pass(PAGE_MS + 100);
    expect(await first).toMatchObject({ total: 1000, complete: false });
    await pass(20_000);
    expect(totalPages(), "没有接着翻").toBe(1);
    moving = false;
    const full = state.entityTotals(() => moving);
    await pass((PAGE_MS + 500) * PAGES);
    expect(await full).toMatchObject({ total: 64_007, complete: true });
  });

  it("grf_001 等的那条开始时后台还没做完、停在第一页：做完以后来要的自己翻全，只补一次", async () => {
    const early = state.entityTotals(() => true);
    const late = state.entityTotals(() => false);
    await pass((PAGE_MS + 500) * (PAGES + 2));
    expect(await early).toMatchObject({ complete: false });
    expect(await late).toMatchObject({ total: 64_007, complete: true });
    // 图谱没投影完的，翻全了也不完整：等的那条不会没完没了地再翻
    calls = [];
    pages = 2;
    projection = "pending";
    const both = [state.entityTotals(), state.entityTotals()];
    await pass((PAGE_MS + 500) * 6);
    for (const totals of await Promise.all(both)) {
      expect(totals).toMatchObject({ total: 1007, complete: false });
    }
    expect(totalPages()).toBe(4);
  });

  it("grf_001 小项目一页就完，后台在做也是准数", async () => {
    pages = 1;
    const totals = state.entityTotals(() => true);
    await pass(PAGE_MS + 100);
    expect(await totals).toMatchObject({ total: 7, complete: true });
  });

  it("grf_001 换了项目：不接着翻原来的，也不拿原来的游标问新项目", async () => {
    void state.entityTotals();
    await pass(PAGE_MS * 3);
    state.app.currentId = "b";
    const next = state.entityTotals();
    await pass((PAGE_MS + 500) * (PAGES + 2));
    expect(await next).toMatchObject({ total: 64_007, complete: true });
    const other = calls.filter((call) => call.project === "b" && call.name === "entity.stats");
    expect(other[0]?.cursor, "从第一页开始").toBeUndefined();
    expect(other).toHaveLength(PAGES);
  });
});
