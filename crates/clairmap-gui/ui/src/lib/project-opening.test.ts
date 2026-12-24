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
const fail = (code: string, message: string): unknown => ({ ok: false, error: { code, message }, notices: [], suggestions: [] });

let listed: { projects: ProjectSummary[]; current_id: string | null } = { projects: [], current_id: null };
/** 项目库还是旧版的项目：`project.stats` 成功后就升级了。 */
const old = new Set<string>();
/** 挂起的 `project.stats`，按项目放行。 */
const held = new Map<string, (outcome?: unknown) => void>();
let holdStats = false;
const calls: string[] = [];
let manifest: ManifestEntry[] = [];

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  cancelCommand: () => Promise.resolve(true),
  commandManifest: () => Promise.resolve(manifest),
  displayRules: () => Promise.resolve({ names: [[0, 31]], content: [[0, 8]] }),
}));

vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string, params: { project?: string }) => {
    const id = params.project ?? "";
    calls.push(`${name} ${id}`.trim());
    switch (name) {
      case "project.use":
        listed = { ...listed, current_id: id };
        return Promise.resolve(ok(null));
      case "project.list":
        return Promise.resolve(ok(JSON.parse(JSON.stringify(listed))));
      case "finding.marks":
        return Promise.resolve(old.has(id) ? fail("CONFLICT", "项目库版本不匹配，请先升级项目库") : ok({ items: [] }));
      case "project.stats": {
        const done = (): unknown => {
          old.delete(id);
          return ok({ project_id: id, documents: 1 });
        };
        return holdStats ? new Promise((resolve) => held.set(id, (outcome) => resolve(outcome ?? done()))) : Promise.resolve(done());
      }
      default:
        return Promise.resolve(ok(null));
    }
  },
}));

const state = await import("./state.svelte");

/** 让已经能走的都走完。 */
async function settle(): Promise<void> {
  for (let turn = 0; turn < 30; turn += 1) {
    await Promise.resolve();
  }
}

function release(id: string, outcome?: unknown): void {
  const go = held.get(id);
  expect(go, `${id} 的统计应当在等`).toBeDefined();
  held.delete(id);
  go!(outcome);
}

const entry = (name: string): ManifestEntry => ({ name, effect: "read_only", scope: "project", password_input: false });

beforeEach(async () => {
  manifest = ["project.list", "project.use", "project.stats", "finding.marks"].map(entry);
  listed = { projects: [project("甲"), project("乙"), project("丙")], current_id: "甲" };
  old.clear();
  held.clear();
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
    release("丙");
    await settle();
    expect(state.app.stats).toMatchObject({ project_id: "丙" });
    release("乙", fail("INTERNAL", "迟到的失败"));
    await settle();
    expect(state.app.opening).toBeNull();
    expect(state.app.stats).toMatchObject({ project_id: "丙" });
    holdStats = false;
    for (const go of held.values()) {
      go();
    }
    await Promise.all([first, second]);
    expect(state.app.stats).toMatchObject({ project_id: "丙" });
  });

  it("prj_004 平时切换时迟到的统计也不盖到第三个项目上", async () => {
    holdStats = true;
    const first = state.switchProject("乙");
    await settle();
    const late = held.get("乙")!;
    held.delete("乙");
    const second = state.switchProject("丙");
    await settle();
    release("丙");
    await second;
    late();
    await first;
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
});
