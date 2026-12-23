// 注册表与能力发现（gui.md 第 10 节，D126）：页面、动作、待处理类别按核心的命令清单出现或隐藏。
// 与 Rust 一侧的通道换成桩：命令清单由测试给出，命令调用（commands.ts 的 run）返回空结果。

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { ManifestEntry } from "./ipc";

let manifest: ManifestEntry[] = [];

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  commandManifest: () => Promise.resolve(manifest),
  displayRules: () => Promise.resolve({ names: [[0, 31]], content: [[0, 8]] }),
  pickPaths: () => Promise.resolve([]),
}));

vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string) =>
    Promise.resolve(
      name === "project.list"
        ? { ok: true, data: { projects: [], current_id: null }, notices: [], suggestions: [] }
        : name === "llm.column-revoke"
          ? {
              ok: true,
              data: null,
              notices: [],
              suggestions: [],
              advice: [
                {
                  code: "graph.republish_stale",
                  message: "图谱投影：本次发布 0，失败 0，待处理 1。图谱尚未完整，可以继续发布。",
                  params: { project: "prj_1", published: 0, failed: 0, pending: 1 },
                },
              ],
            }
          : { ok: true, data: null, notices: [], suggestions: [] },
    ),
  runWithPassword: () => Promise.resolve({ ok: true, notices: [], suggestions: [] }),
}));

const { COMMANDS } = await import("./commands");
const registry = await import("./registry");
const state = await import("./state.svelte");
const { QA_COMMANDS } = await import("./qa-source");
const qaState = await import("./qa-state.svelte");

function entry(name: string, extra: Partial<ManifestEntry> = {}): ManifestEntry {
  return { name, effect: "read_only", scope: "project", password_input: false, ...extra };
}

function key(init: KeyboardEventInit): KeyboardEvent {
  return init as KeyboardEvent;
}

async function startWith(names: string[]): Promise<void> {
  manifest = names.map((name) => entry(name, name === "password.add" ? { password_input: true } : {}));
  await state.start();
}

describe("注册表", () => {
  beforeEach(() => {
    manifest = [];
  });

  it("arc_007 页面与动作的标识、快捷键不重复，依赖的命令都在前端白名单里", () => {
    const pageIds = registry.PAGES.map((page) => page.id);
    expect(new Set(pageIds).size).toBe(pageIds.length);
    const digits = registry.PAGES.flatMap((page) => (page.digit ? [page.digit] : []));
    expect(new Set(digits).size).toBe(digits.length);
    const actionIds = registry.ACTIONS.map((action) => action.id);
    expect(new Set(actionIds).size).toBe(actionIds.length);
    const shortcuts = registry.ACTIONS.flatMap((action) => (action.shortcut ? [action.shortcut] : []));
    expect(new Set(shortcuts).size).toBe(shortcuts.length);
    const allowed = new Set<string>(COMMANDS);
    for (const def of [...registry.PAGES, ...registry.ACTIONS, ...registry.PENDING]) {
      for (const name of def.requires) {
        expect(allowed.has(name), name).toBe(true);
      }
    }
  });

  it("arc_007 能力发现：命令不在核心的清单里，页面、动作与待处理类别就不出现", async () => {
    await startWith(["project.list", "project.use", "config.get", "doc.list", "doc.show"]);
    const pages = registry.visiblePages().map((page) => page.id);
    expect(pages).toContain("docs");
    expect(pages).not.toContain("pending");
    expect(pages).not.toContain("audit");
    expect(registry.visiblePending()).toEqual([]);
    // 没有 import：Ctrl+O 不对应任何动作；不依赖命令的 Ctrl+K 照常可用。
    expect(registry.actionForKey(key({ key: "o", ctrlKey: true }))).toBeNull();
    expect(registry.actionForKey(key({ key: "k", ctrlKey: true }))?.id).toBe("palette");
    expect(registry.actionForKey(key({ key: "2", ctrlKey: true }))?.id).toBe("go.docs");
  });

  it("arc_007 清单只能在前端白名单之内收窄，不能放宽它", async () => {
    await startWith(["project.list", "project.use", "plugin.install", "doc.list"]);
    expect(state.available("doc.list")).toBe(true);
    // 白名单之外的名字即使在清单里也不算可用（类型上本来就写不出来，这里按字符串检查）。
    expect(state.available("plugin.install" as never)).toBe(false);
  });

  it("prs_006 口令类别只在核心标着 password.add 要口令时出现", async () => {
    await startWith(["project.list", "project.use", "password.add", "doc.list", "parse.run", "parse.status", "project.stats"]);
    expect(registry.visiblePending().map((category) => category.id)).toEqual(["password", "failed", "held"]);
    expect(state.manifestEntry("password.add")?.password_input).toBe(true);
  });
});

describe("历史", () => {
  it("后退与前进按项目各自记录", async () => {
    await startWith(["project.list", "project.use"]);
    state.navigate({ page: "docs", filters: { kind: "note" } });
    state.navigate({ page: "audit" });
    expect(state.canGoBack()).toBe(true);
    state.goBack();
    expect(state.app.route).toEqual({ page: "docs", filters: { kind: "note" } });
    expect(state.canGoForward()).toBe(true);
    state.goForward();
    expect(state.app.route.page).toBe("audit");
    // 新的位置清掉前进历史。
    state.goBack();
    state.navigate({ page: "pending" });
    expect(state.canGoForward()).toBe(false);
  });

  it("核心的同类提示只留一条，命令行的写法换成按钮，过一会儿自己消失", async () => {
    await startWith(["project.list", "project.use", "extract.run", "llm.column-revoke"]);
    state.app.notices = [];
    await state.call("llm.column-revoke", {});
    await state.call("llm.column-revoke", {});
    const graph = state.app.notices.filter((notice) => notice.key === "graph");
    expect(graph).toHaveLength(1);
    expect(graph[0]?.text).not.toContain("clairmap");
    expect(graph[0]?.sticky).toBe(false);
    expect(graph[0]?.action?.label).toBe("重新整理图谱");
  });
});

describe("问答（gui.md 第 6.18 节）", () => {
  // REQ: LLM-007
  it("能力清单里没有 qa.* 时，问答页、顶栏入口与 Ctrl+J 都不出现；八条都在时才出现", async () => {
    await startWith(["project.list", "project.use", "doc.list", "doc.show"]);
    state.app.currentId = "p1";
    expect(qaState.qaReady()).toBe(false);
    expect(registry.visiblePages().map((page) => page.id)).not.toContain("qa");
    expect(registry.actionForKey(key({ key: "j", ctrlKey: true }))).toBeNull();

    await startWith(["project.list", "project.use", ...QA_COMMANDS]);
    state.app.currentId = "p1";
    expect(qaState.qaReady()).toBe(false);

    manifest.push(entry("qa.ask", { effect: "write", output: "cli.qa-turn" }));
    await state.start();
    state.app.currentId = "p1";
    expect(qaState.qaReady()).toBe(true);
    expect(registry.visiblePages().map((page) => page.id)).toContain("qa");
    const action = registry.actionForKey(key({ key: "j", ctrlKey: true }));
    expect(action?.id).toBe("qa.panel");
    void action?.run();
    expect(qaState.qa.panel).toBe(true);
    void action?.run();
    expect(qaState.qa.panel).toBe(false);
  });

  it("引用的原文定位转成资料页的路由：块与区间按证据高亮，没有区间时滚到那一块，笔记带上笔记 ID", () => {
    const block = { type: "block" as const, project_id: "p1", document_id: "doc_1", generation: 3, block_id: "blk_9", block_seq: 4, field: "text" };
    expect(qaState.routeOf({ ...block, range: { start: 2, end: 8 } }, "cit")).toEqual({
      page: "docs",
      filters: {},
      doc: "doc_1",
      at: { query: "", evidence: { mention: "cit", generation: 3, pieces: [{ block_id: "blk_9", span: { start: 2, end: 8 } }] } },
    });
    expect(qaState.routeOf(block, "cit")).toEqual({ page: "docs", filters: {}, doc: "doc_1", at: { query: "", generation: 3, seq: 4 } });
    expect(qaState.routeOf({ type: "note", project_id: "p1", document_id: "doc_2", note_id: "n1", version_id: "v1", field: "note_text" }, "cit")).toEqual({
      page: "docs",
      filters: {},
      doc: "doc_2",
      note: "n1",
    });
  });
});

describe("问答的就地入口（gui.md 第 6.18 节）", () => {
  it("在别的页面打开问答面板并带上“关于”或题目；在问答页上不开面板，题目交给页里的输入框", async () => {
    await startWith(["project.list", "project.use", ...QA_COMMANDS]);
    state.app.currentId = "p1";
    qaState.toggleQaPanel(false);
    state.navigate({ page: "docs", filters: {}, doc: "doc_1" });
    qaState.askWith({ about: { value: { type: "document", id: "doc_1" }, text: "当前资料" } });
    expect(qaState.qa.panel).toBe(true);
    expect(qaState.qa.pendingAbout?.value).toEqual({ type: "document", id: "doc_1" });
    expect(qaState.qa.pendingQuestion).toBeNull();

    qaState.toggleQaPanel(false);
    state.navigate({ page: "qa" });
    qaState.askWith({ question: "哪些主机对外开放？" });
    expect(qaState.qa.panel).toBe(false);
    expect(qaState.qa.pendingQuestion).toBe("哪些主机对外开放？");
    expect(qaState.qa.pendingAbout).toBeNull();
  });
});
