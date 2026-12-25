// 外壳：项目还没放出来时不挂读项目的页面；项目管理与应用设置照常。
// REQ: PRJ-004
import { mount, tick, unmount } from "svelte";
import { expect, test, vi } from "vitest";
import App from "./App.svelte";
import { app } from "./lib/state.svelte";

const { page, mounted } = vi.hoisted(() => {
  const mounted: string[] = [];
  return { mounted, page: (name: string) => ({ default: () => void mounted.push(name) }) };
});
vi.mock("./pages/Analysis.svelte", () => page("analysis"));
vi.mock("./pages/Audit.svelte", () => page("audit"));
vi.mock("./pages/Docs.svelte", () => page("docs"));
vi.mock("./pages/Entities.svelte", () => page("entities"));
vi.mock("./pages/Findings.svelte", () => page("findings"));
vi.mock("./pages/Graph.svelte", () => page("graph"));
vi.mock("./pages/Overview.svelte", () => page("overview"));
vi.mock("./pages/Pending.svelte", () => page("pending"));
vi.mock("./pages/ProjectSettings.svelte", () => page("project-settings"));
vi.mock("./pages/Projects.svelte", () => page("projects"));
vi.mock("./pages/Qa.svelte", () => page("qa"));
vi.mock("./pages/Search.svelte", () => page("search"));
vi.mock("./pages/Settings.svelte", () => page("settings"));
vi.mock("./lib/pipeline-state.svelte", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./lib/pipeline-state.svelte")>()),
  startRunner: () => () => {},
  watchPipeline: () => () => {},
}));
vi.mock("./lib/ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./lib/ipc")>()),
  onProgress: () => Promise.resolve(() => {}),
  onDragDrop: () => Promise.resolve([]),
  // 启动停在取显示规则，状态由测试直接摆。
  displayRules: () => new Promise(() => {}),
}));

test("prj_004 升级期间不挂读项目的页面，做完才挂；项目管理与设置照常", async () => {
  const root = document.createElement("div");
  document.body.appendChild(root);
  const view = mount(App, { target: root });
  try {
    app.currentId = "乙";
    app.opening = { projectId: "乙", phase: "upgrading", error: null };
    app.ready = true;
    await tick();
    expect(root.textContent).toContain("正在升级项目库");
    for (const name of ["docs", "search", "entities", "graph", "findings", "analysis", "qa", "pending", "audit"] as const) {
      app.route = (name === "docs" || name === "findings" ? { page: name, filters: {} } : { page: name }) as typeof app.route;
      await tick();
    }
    expect(mounted).toEqual([]);
    app.route = { page: "projects" };
    await tick();
    app.route = { page: "settings" };
    await tick();
    expect(mounted).toEqual(["projects", "settings"]);
    app.route = { page: "overview" };
    await tick();
    expect(mounted).toEqual(["projects", "settings"]);
    app.opening = null;
    await tick();
    expect(mounted).toEqual(["projects", "settings", "overview"]);
  } finally {
    await unmount(view);
    root.remove();
  }
});
