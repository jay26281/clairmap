// 换新版后头一次打开旧项目：只读命令在项目库升级完成之前会报冲突，各页不会自己重取。
// 先核一次版本，旧的等升级做完再放出页面；不用升级的不等统计。
// REQ: PRJ-004
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { ProjectSummary } from "./commands";
import type { ManifestEntry } from "./ipc";

const project = (id: string): ProjectSummary => ({
  id,
  short_name: id,
  company_name: `虚构${id}有限公司`,
  project_name: id,
  status: "active",
  is_default: false,
  current: false,
});

const ok = (data: unknown): unknown => ({ ok: true, data, notices: [], suggestions: [] });
const fail = (code: string, message: string, advice?: string, hint?: string): unknown => ({
  ok: false,
  error: { code, message, hint, advice: advice && { code: advice, message: hint ?? "", params: {} } },
  notices: [],
  suggestions: [],
});
const BUSY = "数据库忙，等待超时";

let listed: { projects: ProjectSummary[]; current_id: string | null } = { projects: [], current_id: null };
/** 项目库还是旧版的项目：`project.stats` 成功后就升级了。 */
const old = new Set<string>();
/** 挂起的 `project.stats`，按项目放行。 */
const held = new Map<string, (outcome?: unknown) => void>();
let holdStats = false;
const calls: string[] = [];
/** 核版本时另给的结果（按项目）；没有就按 `old`。 */
const marks = new Map<string, unknown>();
/** 后端的只读队列：普通的与高优先的各只有一个位子，按先后（crates/clairmap-gui/src/pool.rs）。 */
const lanes = { normal: Promise.resolve() as Promise<unknown>, urgent: Promise.resolve() as Promise<unknown> };
function queued(lane: keyof typeof lanes, work: () => Promise<unknown>): Promise<unknown> {
  const turn = lanes[lane].then(work);
  lanes[lane] = turn;
  return turn;
}
let manifest: ManifestEntry[] = [];

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  cancelCommand: () => Promise.resolve(true),
  commandManifest: () => Promise.resolve(manifest),
  displayRules: () => Promise.resolve({ names: [[0, 31]], content: [[0, 8]] }),
}));

vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string, params: { project?: string }, token?: string, urgent = false) => {
    const id = params.project ?? "";
    const work = (): Promise<unknown> => {
      calls.push(`${name} ${id}`.trim());
      switch (name) {
        case "project.use":
          listed = { ...listed, current_id: id };
          return Promise.resolve(ok(null));
        case "project.list":
          return Promise.resolve(ok(JSON.parse(JSON.stringify(listed))));
        case "config.get":
          return Promise.resolve(ok({ value: true }));
        case "finding.marks":
          return Promise.resolve(
            marks.get(id) ?? (old.has(id) ? fail("CONFLICT", "项目库版本不匹配，请先升级项目库", "database.behind", "运行 clairmap project stats 升级项目库，再重试。") : ok({ items: [] })),
          );
        case "project.stats": {
          const done = (): unknown => {
            old.delete(id);
            return ok({ project_id: id, documents: 1 });
          };
          // 同一个库正在升级时再升级一次，等不到写锁。
          if (old.has(id) && held.has(id)) {
            return Promise.resolve(fail("CONFLICT", BUSY));
          }
          return holdStats
            ? new Promise((resolve) =>
                held.set(id, (outcome) => {
                  held.delete(id);
                  resolve(outcome ?? done());
                }),
              )
            : Promise.resolve(done());
        }
        default:
          return Promise.resolve(ok(null));
      }
    };
    // 写命令与带进度标记的调用不排队。
    return name === "project.use" || token !== undefined ? work() : queued(urgent ? "urgent" : "normal", work);
  },
}));

const state = await import("./state.svelte");

/** 让已经能走的都走完。 */
async function settle(): Promise<void> {
  for (let turn = 0; turn < 80; turn += 1) {
    await Promise.resolve();
  }
}

function release(id: string, outcome?: unknown): void {
  const go = held.get(id);
  expect(go, `${id} 的统计应当在等`).toBeDefined();
  go!(outcome);
}

const entry = (name: string): ManifestEntry => ({ name, effect: "read_only", scope: "project", password_input: false });

beforeEach(async () => {
  manifest = ["project.list", "project.use", "project.stats", "finding.marks", "config.get"].map(entry);
  listed = { projects: [project("甲"), project("乙"), project("丙")], current_id: "甲" };
  old.clear();
  held.clear();
  marks.clear();
  lanes.normal = Promise.resolve();
  lanes.urgent = Promise.resolve();
  holdStats = false;
  state.app.currentId = null;
  await state.start();
  calls.length = 0;
});

describe("先升级项目库再放出页面", () => {
  it("prj_004 切到旧项目：升级期间标明正在升级，做完才放行，统计是新项目的", async () => {
    old.add("乙");
    holdStats = true;
    const switching = state.switchProject("乙");
    await settle();
    expect(state.app.currentId).toBe("乙");
    expect(state.app.opening).toMatchObject({ projectId: "乙", phase: "upgrading" });
    expect(state.app.stats, "不留上一个项目的数字").toBeNull();
    holdStats = false;
    release("乙");
    await switching;
    expect(state.app.opening).toBeNull();
    expect(state.app.stats).toMatchObject({ project_id: "乙" });
  });

  it("prj_004 不用升级：核过版本就放行，不等统计算完", async () => {
    holdStats = true;
    const switching = state.switchProject("乙");
    await settle();
    expect(calls).toContain("finding.marks 乙");
    expect(state.app.opening, "统计还没回来，页面已经放行").toBeNull();
    holdStats = false;
    release("乙");
    await switching;
  });

  it("prj_004 升级失败：留住原因，能重试，也能换到别的项目", async () => {
    old.add("乙");
    holdStats = true;
    const switching = state.switchProject("乙");
    await settle();
    release("乙", fail("INTERNAL", "磁盘空间不足"));
    await switching;
    expect(state.app.opening).toMatchObject({ projectId: "乙", phase: "failed", error: { message: "磁盘空间不足" } });

    holdStats = false;
    await state.retryOpening();
    expect(state.app.opening).toBeNull();
    expect(state.app.stats).toMatchObject({ project_id: "乙" });

    old.add("丙");
    holdStats = true;
    const again = state.switchProject("丙");
    await settle();
    release("丙", fail("INTERNAL", "磁盘空间不足"));
    await again;
    holdStats = false;
    await state.switchProject("甲");
    expect(state.app.currentId).toBe("甲");
    expect(state.app.opening).toBeNull();
  });

  it("prj_004 等的时候又换到第三个项目：迟到的结果不盖过去", async () => {
    old.add("乙");
    holdStats = true;
    const first = state.switchProject("乙");
    await settle();
    const second = state.switchProject("丙");
    await settle();
    expect(state.app.currentId).toBe("丙");
    expect(state.app.opening).toBeNull();
    holdStats = false;
    release("丙");
    await settle();
    expect(state.app.stats).toMatchObject({ project_id: "丙" });
    release("乙", fail("INTERNAL", "迟到的失败"));
    await settle();
    expect(state.app.opening).toBeNull();
    expect(state.app.stats).toMatchObject({ project_id: "丙" });
    await Promise.all([first, second]);
    expect(state.app.stats).toMatchObject({ project_id: "丙" });
  });

  it("prj_004 平时切换时迟到的统计也不盖到第三个项目上", async () => {
    holdStats = true;
    const first = state.switchProject("乙");
    await settle();
    const second = state.switchProject("丙");
    await settle();
    expect(state.app.opening, "上一个项目的统计还在读，不耽误放出页面").toBeNull();
    release("乙");
    await settle();
    expect(state.app.stats, "乙的数字不写到丙上").toBeNull();
    holdStats = false;
    release("丙");
    await Promise.all([first, second]);
    expect(state.app.stats).toMatchObject({ project_id: "丙" });
  });

  it("prj_004 当前项目被删、自动换到旧项目：同样先升级", async () => {
    old.add("乙");
    holdStats = true;
    listed = { projects: [project("乙")], current_id: "乙" };
    await state.refreshProjects();
    const stats = state.refreshStats();
    await settle();
    expect(state.app.opening).toMatchObject({ projectId: "乙", phase: "upgrading" });
    expect(calls.filter((name) => name === "project.stats 乙"), "升级期间不再发第二条").toHaveLength(1);
    holdStats = false;
    release("乙");
    await stats;
    expect(state.app.opening).toBeNull();
    expect(state.app.stats).toMatchObject({ project_id: "乙" });
  });

  it("prj_004 启动时直接打开旧项目：界面先出来，写正在升级", async () => {
    old.add("甲");
    holdStats = true;
    state.app.ready = false;
    state.app.currentId = null;
    const starting = state.start();
    await settle();
    expect(state.app.ready).toBe(true);
    expect(state.app.opening).toMatchObject({ projectId: "甲", phase: "upgrading" });
    holdStats = false;
    release("甲");
    await starting;
    expect(state.app.opening).toBeNull();
  });

  it("prj_004 乙升级到一半换到不用升级的丙：丙的页面与读取都不等乙", async () => {
    old.add("乙");
    holdStats = true;
    const first = state.switchProject("乙");
    await settle();
    holdStats = false;
    await state.switchProject("丙");
    expect(state.app.opening).toBeNull();
    expect(state.app.stats).toMatchObject({ project_id: "丙" });
    expect(held.has("乙"), "乙还没升级完").toBe(true);
    release("乙");
    await first;
    expect(state.app.stats).toMatchObject({ project_id: "丙" });
  });

  it("prj_004 升级到一半切走再切回：接着等同一次，不再发第二次", async () => {
    old.add("乙");
    holdStats = true;
    const first = state.switchProject("乙");
    await settle();
    holdStats = false;
    await state.switchProject("丙");
    calls.length = 0;
    const back = state.switchProject("乙");
    await settle();
    expect(state.app.opening).toMatchObject({ projectId: "乙", phase: "upgrading" });
    expect(calls).not.toContain("project.stats 乙");
    release("乙");
    await Promise.all([first, back]);
    expect(state.app.opening).toBeNull();
    expect(state.app.stats).toMatchObject({ project_id: "乙" });
  });

  it("prj_004 别的程序正在升级同一个库：写在等，自动再试，用完就接上", async () => {
    vi.useFakeTimers();
    try {
      old.add("乙");
      holdStats = true;
      const switching = state.switchProject("乙");
      await settle();
      release("乙", fail("CONFLICT", BUSY));
      await settle();
      expect(state.app.opening).toMatchObject({ projectId: "乙", phase: "waiting" });
      holdStats = false;
      await vi.advanceTimersByTimeAsync(3000);
      await switching;
      expect(state.app.opening).toBeNull();
      expect(state.app.stats).toMatchObject({ project_id: "乙" });
    } finally {
      vi.useRealTimers();
    }
  });

  it("prj_004 被占很久：一直隔一会儿再试，用完就接上；换走以后不再试", async () => {
    vi.useFakeTimers();
    try {
      old.add("乙");
      // 别的程序占着乙的写锁
      held.set("乙", () => {});
      const switching = state.switchProject("乙");
      await vi.advanceTimersByTimeAsync(10 * 60_000);
      expect(state.app.opening).toMatchObject({ projectId: "乙", phase: "waiting" });
      const tries = calls.filter((name) => name === "project.stats 乙").length;
      expect(tries, "半分钟左右一次，不空转").toBeGreaterThan(15);
      expect(tries).toBeLessThan(40);
      held.delete("乙");
      await vi.advanceTimersByTimeAsync(31_000);
      await switching;
      expect(state.app.opening).toBeNull();
      expect(state.app.stats).toMatchObject({ project_id: "乙" });

      old.add("丙");
      held.set("丙", () => {});
      const second = state.switchProject("丙");
      await vi.advanceTimersByTimeAsync(3_000);
      const third = state.switchProject("甲");
      await vi.advanceTimersByTimeAsync(100);
      expect(state.app.opening).toBeNull();
      calls.length = 0;
      await vi.advanceTimersByTimeAsync(5 * 60_000);
      await Promise.all([second, third]);
      expect(calls).not.toContain("project.stats 丙");
    } finally {
      vi.useRealTimers();
    }
  });

  it("prj_004 别的程序放手、轮到自己升级：写回正在升级", async () => {
    vi.useFakeTimers();
    try {
      old.add("乙");
      holdStats = true;
      const switching = state.switchProject("乙");
      await settle();
      release("乙", fail("CONFLICT", BUSY));
      await vi.advanceTimersByTimeAsync(3_000);
      expect(held.has("乙"), "又试了一次").toBe(true);
      expect(state.app.opening).toMatchObject({ phase: "waiting" });
      // 等不到写锁的 5 秒就报忙；还没回来就是拿到了，正在升级。
      await vi.advanceTimersByTimeAsync(8_000);
      expect(state.app.opening).toMatchObject({ projectId: "乙", phase: "upgrading" });
      holdStats = false;
      release("乙");
      await switching;
      expect(state.app.opening).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("prj_004 项目在别处被删：不说被别的程序占着", async () => {
    for (const rest of [[project("甲")], [project("甲"), { ...project("乙"), status: "deleting" as const }]]) {
      listed = { projects: [project("甲"), project("乙")], current_id: "甲" };
      old.add("乙");
      holdStats = true;
      const switching = state.switchProject("乙");
      await settle();
      listed = { projects: rest, current_id: "乙" };
      release("乙", fail("CONFLICT", "项目的状态与预期不符"));
      await settle();
      expect(state.app.opening).toMatchObject({ projectId: "乙", phase: "failed", reason: "gone" });
      await switching;
      holdStats = false;
      await state.switchProject("甲");
    }
  });

  it("prj_004 项目库比程序还新、坏了：核版本时就照实说，不去升级，两种分得清", async () => {
    for (const [code, advice, reason] of [
      ["CONFLICT", "database.newer", "newer"],
      ["INTEGRITY", "database.damaged", "damaged"],
    ] as const) {
      marks.set("乙", fail(code, "核心的说明", advice, "核心的建议"));
      calls.length = 0;
      await state.switchProject("乙");
      expect(state.app.opening).toMatchObject({ projectId: "乙", phase: "failed", reason, error: { message: "核心的说明", hint: "核心的建议" } });
      expect(calls).not.toContain("project.stats 乙");
      await state.switchProject("甲");
      expect(state.app.opening).toBeNull();
    }
  });

  it("prj_004 升级时才发现的三种原因：各有各的说法，留住备份目录", async () => {
    for (const [code, advice, reason] of [
      ["INTERNAL", "database.backup_failed", "backup"],
      ["INTEGRITY", "database.damaged", "damaged"],
      ["CONFLICT", "database.newer", "newer"],
    ] as const) {
      old.add("乙");
      holdStats = true;
      const switching = state.switchProject("乙");
      await settle();
      expect(state.app.opening?.phase).toBe("upgrading");
      release("乙", fail(code, "核心的说明", advice, "备份放在 D:/虚构/backups"));
      await switching;
      expect(state.app.opening).toMatchObject({ projectId: "乙", phase: "failed", reason, error: { hint: "备份放在 D:/虚构/backups" } });
      holdStats = false;
      await state.switchProject("甲");
    }
  });

  it("prj_004 核版本遇到别的错误：放出页面，由各块自己写没读到", async () => {
    marks.set("乙", fail("INTERNAL", "无法完成风险发现操作"));
    await state.switchProject("乙");
    expect(state.app.opening).toBeNull();
    expect(state.app.currentId).toBe("乙");
  });

  it("prj_004 启动时先取遮挡设置，再升级", async () => {
    old.add("甲");
    holdStats = true;
    state.app.currentId = null;
    state.app.mask = null;
    const starting = state.start();
    await settle();
    expect(state.app.opening).toMatchObject({ phase: "upgrading" });
    expect(state.app.mask).toBe(true);
    holdStats = false;
    release("甲");
    await starting;
  });

  it("prj_004 升级期间不打开导入、记一条、检索，说明原因；切换项目照常", async () => {
    old.add("乙");
    holdStats = true;
    const switching = state.switchProject("乙");
    await settle();
    state.app.notices = [];
    state.openOverlay("palette");
    state.openNote("粘贴的文字");
    state.stage(["D:/虚构/资料.txt"]);
    expect(state.app.overlay).toBeNull();
    expect(state.app.staged).toHaveLength(0);
    expect(state.app.notices, "同一句只留一条").toHaveLength(1);
    state.openOverlay("switcher");
    expect(state.app.overlay).toBe("switcher");
    holdStats = false;
    release("乙");
    await switching;
    state.openOverlay("palette");
    expect(state.app.overlay).toBe("palette");
    state.closeOverlay();
  });
});
