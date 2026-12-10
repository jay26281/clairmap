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
