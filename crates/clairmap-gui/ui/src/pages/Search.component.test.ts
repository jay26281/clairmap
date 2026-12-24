// 点开别的项目的检索命中：等那个项目打开的时候又换走了，就不再跳过去。
// REQ: PRJ-004、SCH-001
import { mount, tick, unmount } from "svelte";
import { beforeEach, expect, test, vi } from "vitest";
import Search from "./Search.svelte";

const { app, call, navigate, switchProject } = vi.hoisted(() => ({
  app: { currentId: "甲", route: { page: "search", query: "虚构" } as { page: string }, projects: [], job: null, overlay: null },
  call: vi.fn(),
  navigate: vi.fn(),
  switchProject: vi.fn(),
}));
vi.mock("../lib/state.svelte", () => ({
  app,
  available: () => true,
  availableAll: () => true,
  call,
  callPage: call,
  currentRules: () => ({ names: [], content: [] }),
  hasArg: () => true,
  navigate,
  projectArchived: () => false,
  projectLabelById: (id: string) => id,
  replaceRoute: vi.fn(),
  setInspectorOpen: vi.fn(),
  switchProject,
  withProject: (params: object) => params,
}));
vi.mock("../lib/pipeline-state.svelte", () => ({ currentStatus: () => null, pipelineSource: () => null }));
vi.mock("../lib/registry", () => ({ DOCUMENT_TYPE: { open: navigate } }));

const hit = { project_id: "乙", document_id: "doc_1", kind: "body", field: "body", masked: false, location: { type: "block", generation: 1, block_seq: 0 } };

function elements(root: Node): HTMLElement[] {
  return Array.from(root.childNodes).flatMap((child) => [...(child instanceof Element ? [child as HTMLElement] : []), ...elements(child)]);
}
async function settle(): Promise<void> {
  for (let turn = 0; turn < 60; turn += 1) {
    await Promise.resolve();
  }
  await tick();
}

async function openHit(landed: string): Promise<void> {
  switchProject.mockImplementation(() => {
    app.currentId = landed;
    return Promise.resolve({ ok: true });
  });
  const root = document.createElement("div");
  document.body.appendChild(root);
  const view = mount(Search, { target: root });
  try {
    await settle();
    const row = elements(root).find((node) => (node.getAttribute("class") ?? "").split(" ").includes("search-hit"));
    expect(row, "应当列出命中").toBeDefined();
    row?.click();
    await settle();
    expect(switchProject).toHaveBeenCalledWith("乙");
  } finally {
    await unmount(view);
    root.remove();
  }
}

beforeEach(() => {
  vi.clearAllMocks();
  app.currentId = "甲";
  call.mockImplementation((name: string) =>
    Promise.resolve(
      name === "search.text"
        ? { ok: true, data: { scope: "all", hits: [hit], projects: [], not_visited_projects: 0, truncated: false }, notices: [], suggestions: [] }
        : { ok: false, notices: [], suggestions: [] },
    ),
  );
});

test("prj_004 换到了命中的项目才跳过去", async () => {
  await openHit("乙");
  expect(navigate).toHaveBeenCalled();
});

test("prj_004 等的时候又换到别的项目：不跳", async () => {
  await openHit("丙");
  expect(navigate).not.toHaveBeenCalled();
});
