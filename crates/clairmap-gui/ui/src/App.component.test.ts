// 外壳：项目还没放出来时不挂读项目的页面；项目管理与应用设置照常。
// REQ: PRJ-004
import { mount, tick, unmount } from "svelte";
import { expect, test, vi } from "vitest";
import App from "./App.svelte";
import PipelineSection from "./lib/components/PipelineSection.svelte";
import type { PipelineSource, PipelineStatus } from "./lib/pipeline";
import { pipeline, setAllPaused, setPaused } from "./lib/pipeline-state.svelte";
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

test("plt_019 算风险时顶栏和后台任务面板写同一句，进度条画的也是这两个数；全部暂停、等人同意时都跟着换", async () => {
  const bar = document.createElement("div");
  const panel = document.createElement("div");
  document.body.appendChild(bar);
  document.body.appendChild(panel);
  app.currentId = "乙";
  app.opening = null;
  app.ready = true;
  const views = [mount(App, { target: bar }), mount(PipelineSection, { target: panel, props: { source: {} as PipelineSource } })];
  const row = (segment: string, done: number, more: object = {}) => ({ segment, unit: "document", state: "idle", total: 2000, done, running: 0, pending: 0, failed: 0, ...more });
  const show = async (status: object): Promise<void> => {
    pipeline.projectId = "乙";
    pipeline.status = status as PipelineStatus;
    await tick();
  };
  const all = (root: Node): Element[] => Array.from(root.childNodes).flatMap((child) => [...(child instanceof Element ? [child] : []), ...all(child)]);
  /** 面板顶上那一句。 */
  const said = (root: Node): string => {
    const head = all(root).find((node) => (node.getAttribute("class") ?? "").split(" ").includes("pipe-head"))!;
    return all(head).find((node) => node.tagName === "SPAN")!.textContent!.trim();
  };
  const computing = `正在算风险 ${(1500).toLocaleString()} / ${(2000).toLocaleString()}`;
  try {
    await show({ caught_up: false, segments: [row("extract", 2000), row("graph", 2000, { state: "queued", summary_pending: true }), row("risk", 1500, { state: "queued", pending: 500 })] });
    expect(bar.textContent).toContain(computing);
    expect(panel.textContent).toContain(computing);
    expect(all(bar).some((node) => (node as HTMLElement).style.cssText.includes("75%")), "进度条").toBe(true);
    // 只暂停了一段：风险也跟着停，不写正在算
    setPaused("index", true);
    await tick();
    expect(bar.textContent).not.toContain("正在算风险");
    expect(said(panel)).not.toContain("正在算风险");
    setPaused("index", false);
    await tick();
    expect(bar.textContent).toContain(computing);
    setAllPaused(true);
    await tick();
    expect(bar.textContent).toContain("已暂停");
    expect(bar.textContent).not.toContain("正在算风险");
    expect(said(panel), "面板和顶上一样").toMatch(/^已暂停 /);
    const consent = { caught_up: false, segments: [row("extract", 0, { state: "waiting", waiting: [{ condition: "rules_changed", count: 2000 }] })] };
    await show(consent);
    expect(bar.textContent).toContain("已暂停");
    expect(said(panel)).toMatch(/^已暂停 /);
    setAllPaused(false);
    await tick();
    expect(bar.textContent).toContain("份等你同意");
    expect(bar.textContent).not.toContain("处理中");
    expect(said(panel)).toBe(`${(2000).toLocaleString()} 份等你同意`);
    // 同时还有别的要处理的：口令、没更新的风险，单独有一样或都有，两处都写出来
    const password = row("parse", 1999, { state: "waiting", waiting: [{ condition: "awaiting_password", count: 1 }] });
    const unpublished = { total: 1, tables: 1, waiting_risk: 0, documents: [] };
    for (const [name, more] of [["口令", { segments: [password, ...consent.segments] }], ["没更新", { unpublished }], ["都有", { segments: [password, ...consent.segments], unpublished }]] as const) {
      await show({ ...consent, ...more });
      const both = `${(2000).toLocaleString()} 份等你同意，另有别的在等处理`;
      expect(bar.textContent, name).toContain(both);
      expect(said(panel), name).toBe(both);
    }
  } finally {
    setAllPaused(false);
    pipeline.status = null;
    for (const view of views) {
      await unmount(view);
    }
    bar.remove();
    panel.remove();
  }
});
