// 切换项目时同步清掉资料页的记忆（试用反馈 #271、#274）：写当前项目之前先回概览、清空 docsMemory 五项，
// 否则资料页按新项目重挂时，旧的资料路由还在，记忆被记成新项目的，左栏“资料”就把上一个项目的位置与筛选带进来。
// refreshProjects 发现窗口的项目已经不在了（被删），走同一处。
// REQ: PRJ-004
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ProjectSummary } from "./commands";

const project = (id: string, short: string): ProjectSummary => ({
  id,
  short_name: short,
  company_name: `${short}有限公司`,
  project_name: short,
  status: "active",
  is_default: false,
  current: false,
});

/** project.list 的回答：清单与核心的当前项目。 */
let listed: { projects: ProjectSummary[]; current_id: string | null } = { projects: [], current_id: null };
/** project.list 被调用的那一刻，窗口的路由。 */
const routeAtList: string[] = [];

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  cancelCommand: () => Promise.resolve(true),
}));

vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string, params: { project?: string }) => {
    if (name === "project.use" && params.project) {
      listed = { ...listed, current_id: params.project };
    }
    if (name === "project.list") {
      routeAtList.push(state.app.route.page);
      return Promise.resolve({ ok: true, data: JSON.parse(JSON.stringify(listed)), notices: [], suggestions: [] });
    }
    return Promise.resolve({ ok: true, data: null, notices: [], suggestions: [] });
  },
}));

const state = await import("./state.svelte");

const A = project("p-a", "甲");
const B = project("p-b", "乙");

/** 停在某个项目的资料页：打开着一份、带格式筛选，记忆也记成这个项目的。 */
function onDocsPage(id: string): void {
  state.app.currentId = id;
  state.app.route = { page: "docs", filters: { format_group: ["sheet"] }, doc: "d1" };
  state.docsMemory.project = id;
  state.docsMemory.route = { page: "docs", filters: { format_group: ["sheet"] }, doc: "d1" };
  state.docsMemory.key = "k";
  state.docsMemory.offset = 50;
  state.docsMemory.scroll = 300;
}

function expectDocsMemoryCleared(): void {
  expect(state.docsMemory.project).toBeNull();
  expect(state.docsMemory.route).toBeNull();
  expect(state.docsMemory.key).toBe("");
  expect(state.docsMemory.offset).toBe(0);
  expect(state.docsMemory.scroll).toBe(0);
  expect(state.lastDocsRoute()).toEqual({ page: "docs", filters: {} });
}

describe("切换项目不带走资料页的位置（#271、#274）", () => {
  beforeEach(() => {
    listed = { projects: [A, B], current_id: A.id };
    routeAtList.length = 0;
    state.app.projects = [A, B];
  });

  it("prj_004 切到乙：读项目清单之前已回概览，资料页的记忆五项都清空", async () => {
    onDocsPage(A.id);
    await state.switchProject(B.id);
    expect(routeAtList).toEqual(["overview"]);
    expect(state.app.currentId).toBe(B.id);
    expect(state.app.route).toEqual({ page: "overview" });
    expectDocsMemoryCleared();
  });

  it("prj_004 乙切回甲同样不恢复资料页", async () => {
    onDocsPage(B.id);
    listed.current_id = B.id;
    await state.switchProject(A.id);
    expect(routeAtList).toEqual(["overview"]);
    expect(state.app.currentId).toBe(A.id);
    expectDocsMemoryCleared();
  });

  it("prj_004 refreshProjects 发现窗口的项目已被删：走同一处，回概览、清空记忆、换到核心的当前项目", async () => {
    onDocsPage(A.id);
    listed = { projects: [B], current_id: B.id };
    await state.refreshProjects();
    expect(state.app.currentId).toBe(B.id);
    expect(state.app.route).toEqual({ page: "overview" });
    expectDocsMemoryCleared();
  });
});
