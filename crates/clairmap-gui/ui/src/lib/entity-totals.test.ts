// 实体总数怎么翻页：实体上万的项目要翻几十页，不许把页面别的读取挤得排不上队。
// 后端换成照 pool.rs 的规矩排队的假队列：急用的排最前、有急用的在排在跑时普通的不开始，各一个位子。
// REQ: NFR-002、GRF-001
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { ManifestEntry } from "./ipc";

const PAGE_MS = 600;
/** 64,007 个实体，一页 250 个。 */
const PAGES = 257;
/** 数到 1,000 个要几页。 */
const ENOUGH = 4;
/** 各条读取自己要做多久。 */
const TOOK: Record<string, number> = { "entity.stats": PAGE_MS, "finding.stats": 400, "project.stats": 100, "extract.status": 2000 };

interface Job {
  name: string;
  urgent: boolean;
  start: () => void;
}
const waiting: Job[] = [];
let running: { urgent: number; normal: number } = { urgent: 0, normal: 0 };
let calls: { name: string; urgent: boolean; cursor?: string; limit?: number; project?: string }[] = [];
let pages = PAGES;
let projection = "current";
/** 从第几页起读不成（图谱变了，游标作废）；为 0 时都读得成。 */
let failFrom = 0;

function pump(): void {
  const urgent = waiting.findIndex((job) => job.urgent);
  if (urgent >= 0 && running.urgent === 0) {
    waiting.splice(urgent, 1)[0]!.start();
  } else if (urgent < 0 && running.urgent === 0 && running.normal === 0 && waiting.length > 0) {
    waiting.shift()!.start();
  }
}

function answer(name: string, params: { cursor?: string; limit?: number }): unknown {
  if (name !== "entity.stats") {
    return {};
  }
  // 游标就是已经数过多少个
  const from = Number(params.cursor ?? 0);
  const all = (pages - 1) * 250 + 7;
  const to = Math.min(from + (params.limit ?? 50), all);
  return { page_count: to - from, by_type: [], projection: { state: projection }, ...(to < all ? { next_cursor: String(to) } : {}) };
}

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  commandManifest: () => Promise.resolve(["project.list", ...Object.keys(TOOK)].map((name): ManifestEntry => ({ name, effect: "read_only", scope: "project", password_input: false }))),
  displayRules: () => Promise.resolve({ names: [[0, 31]], content: [[0, 8]] }),
}));
vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string, params: { cursor?: string; limit?: number; project?: string }, _token: unknown, urgent: boolean) => {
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
            const broken = failFrom > 0 && Number(params.cursor ?? 0) / 250 + 1 >= failFrom;
            resolve(broken ? { ok: false, error: { code: "CONFLICT", message: "图谱或其输入已变化，请从首页开始" }, notices: [], suggestions: [] } : { ok: true, data: answer(name, params), notices: [], suggestions: [] });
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
    failFrom = 0;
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

  it("nfr_002 可指定首读的优先级，续页都走普通通道", async () => {
    pages = 5;
    for (const urgentFirst of [true, false]) {
      calls = [];
      const totals = state.entityTotals({ urgentFirst });
      await pass((PAGE_MS + 500) * pages);
      expect(await totals).toMatchObject({ total: 1007, complete: true });
      expect(calls.map(({ urgent }) => urgent)).toEqual(urgentFirst ? [true, false] : Array(pages).fill(false));
    }
  });

  it("nfr_002 高优先首页一次取 1,000 个，抽取状态未回来也交出数", async () => {
    let extractDone = false;
    void state.call("extract.status", {}).then(() => { extractDone = true; });
    const seen: number[] = [];
    void state.entityTotals({ urgentFirst: true, partial: (soFar) => seen.push(soFar.total) });
    await pass(PAGE_MS + 100);

    expect(extractDone).toBe(false);
    expect(seen).toEqual([1000]);
    expect(calls.filter(({ name }) => name === "entity.stats")).toMatchObject([
      { limit: 1000, urgent: true },
    ]);
  });

  it("nfr_002 项目统计可走高优先，缺省仍走普通通道", async () => {
    const both = [state.refreshStats(), state.refreshStats(true)];
    await pass(1000);
    await Promise.all(both);
    expect(calls.map(({ name, urgent }) => [name, urgent])).toEqual([["project.stats", false], ["project.stats", true]]);
  });

  it("grf_001 后台还在做：第一页就取 1,000 个，取完就停，写成至少；做完以后再要就是准数", async () => {
    let moving = true;
    const first = state.entityTotals({ moving: () => moving });
    await pass(PAGE_MS + 100);
    expect(await first).toMatchObject({ total: 1000, complete: false });
    expect((await first)?.counting).toBeUndefined();
    await pass(20_000);
    expect(totalPages(), "没有接着翻").toBe(1);
    moving = false;
    const half: number[] = [];
    const full = state.entityTotals({ moving: () => moving, partial: (soFar) => half.push(soFar.total) });
    await pass((PAGE_MS + 500) * PAGES);
    expect(await full).toMatchObject({ total: 64_007, complete: true });
    expect(half[0], "不写 250+").toBe(1000);
  });

  it("grf_001 头几页翻到一半图谱变了、后一页读不成：不写不到 1,000 的半截数，一次取够头一批", async () => {
    for (const good of [1, 2, 3]) {
      calls = [];
      failFrom = good + 1;
      const totals = state.entityTotals();
      await pass((PAGE_MS + 500) * 6);
      expect(await totals, `读成 ${good} 页`).toMatchObject({ total: 1000, complete: false });
      expect(calls.at(-1), "从头取").toMatchObject({ limit: 1000 });
      expect(calls.at(-1)?.cursor).toBeUndefined();
    }
    // 过了头一批才读不成：照数到的写
    failFrom = 7;
    const later = state.entityTotals();
    await pass((PAGE_MS + 500) * 10);
    expect(await later).toMatchObject({ total: 1500, complete: false });
  });

  it("grf_001 等的几处里有一处要数全，就数全；刚停下时才来的自己再翻", async () => {
    const early = state.entityTotals({ moving: () => true });
    const late = state.entityTotals();
    await pass((PAGE_MS + 500) * PAGES);
    expect(await early).toMatchObject({ total: 64_007, complete: true });
    expect(await late).toMatchObject({ total: 64_007, complete: true });
    expect(totalPages(), "头一页取了 1,000 个").toBe(PAGES - 3);
    // 决定停下的那一刻才来：等到的是半截的，自己再翻
    calls = [];
    let joined: ReturnType<typeof state.entityTotals> | null = null;
    void state.entityTotals({
      moving: () => {
        // 发第一页以前也问一次，那时还没决定停
        if (calls.length > 0) {
          joined ??= Promise.resolve().then(() => state.entityTotals());
        }
        return true;
      },
    });
    await pass((PAGE_MS + 500) * (PAGES + 2));
    expect(await joined!).toMatchObject({ total: 64_007, complete: true });
    // 图谱没投影完的，翻全了也不完整：不会没完没了地再翻
    calls = [];
    pages = 2;
    projection = "pending";
    const both = [state.entityTotals(), state.entityTotals()];
    await pass((PAGE_MS + 500) * 6);
    for (const totals of await Promise.all(both)) {
      expect(totals).toMatchObject({ total: 257, complete: false });
    }
    expect(totalPages()).toBe(2);
  });

  it("grf_001 数够 1,000 个以后每翻完一页交出数到的，后来的也马上拿到", async () => {
    const seen: number[] = [];
    void state.entityTotals({ partial: (soFar) => seen.push(soFar.total) });
    await pass(PAGE_MS * (ENOUGH + 2) + 400);
    expect(seen).toEqual([1000, 1250, 1500]);
    const joined: unknown[] = [];
    void state.entityTotals({ partial: (soFar) => joined.push(soFar) });
    expect(joined).toMatchObject([{ total: 1500, complete: false, counting: true }]);
  });

  it("nfr_002 要这个数的页面都走了就停；还有一处在就接着翻", async () => {
    let first = true;
    let second = true;
    void state.entityTotals({ alive: () => first });
    void state.entityTotals({ alive: () => second });
    await pass(PAGE_MS * 3);
    first = false;
    const before = totalPages();
    await pass(PAGE_MS * 3);
    expect(totalPages()).toBeGreaterThan(before);
    second = false;
    const left = totalPages();
    await pass(PAGE_MS * 5);
    expect(totalPages(), "至多在途的那一页").toBe(left);
    expect(vi.getTimerCount(), "没有留下定时器").toBe(0);
    // 走的时候正让着路，也一样停，不留定时器
    let here = true;
    void state.entityTotals({ alive: () => here });
    await pass(PAGE_MS + 50);
    here = false;
    await pass(100);
    expect(vi.getTimerCount()).toBe(0);
    expect(totalPages()).toBe(left + 1);
  });

  it("nfr_002 页面的读取一条接一条、中间有小空当：不插进去翻页；没有别的读取时页与页之间不歇", async () => {
    void state.entityTotals();
    await pass(PAGE_MS + 50);
    for (let turn = 0; turn < 10; turn += 1) {
      expect(await ordinary(60_000)).toBeLessThan(TOOK["finding.stats"]! + 150);
      await pass(100);
    }
    expect(totalPages(), "一页也没插进来").toBe(1);
    await pass(300 + PAGE_MS * (PAGES - 1));
    expect(totalPages()).toBe(PAGES);
    expect(waiting).toHaveLength(0);
    expect(running.normal, "都翻完了").toBe(0);
  });

  it("grf_001 小项目一页就完，后台在做也是准数", async () => {
    pages = 1;
    const totals = state.entityTotals({ moving: () => true });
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
    expect(calls.filter((call) => call.project === "a").length, "原来的停了，至多在途的那一页").toBeLessThanOrEqual(3);
  });
});
