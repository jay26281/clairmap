import { mount, tick, unmount } from "svelte";
import { expect, test, vi } from "vitest";
import type { LlmCandidate, LlmTemplatePreviewResult } from "../commands";
import DocAnalysis from "./DocAnalysis.svelte";

const { call } = vi.hoisted(() => ({ call: vi.fn() }));
vi.mock("../state.svelte", () => ({
  app: { currentId: "project", job: null },
  available: (name: string) => [
    "llm.candidates", "llm.template-preview", "llm.column-revoke", "llm.template-save",
  ].includes(name),
  call,
  currentRules: () => ({ names: [], content: [] }),
  entityType: vi.fn(),
  navigate: vi.fn(),
  projectArchived: () => false,
  pushNotice: vi.fn(),
  startAnalysis: vi.fn(),
  withProject: (params: Record<string, unknown>) => ({ ...params, project: "project" }),
}));

function descendants(root: Node): HTMLElement[] {
  return Array.from(root.childNodes).flatMap((child) => [
    ...(child instanceof Element ? [child as HTMLElement] : []),
    ...descendants(child),
  ]);
}

function buttons(root: Node, text: string): HTMLElement[] {
  return descendants(root).filter((element) => element.tagName === "BUTTON" && element.textContent?.trim() === text);
}

function click(root: Node, text: string): void {
  const [button] = buttons(root, text);
  if (!button) throw new Error(`没有按钮：${text}`);
  button.click();
}

// REQ: LLM-006
test("从部门预览后在同页撤销人员列，收起勾选和核对并保存", async () => {
  const candidate = (label: string, index: number): LlmCandidate => ({
    candidate_id: label, kind: "column", label, block_id: label + "-header",
    value: String(index), state: "accepted", template: "header_map@1",
    config: "local", model: "model", task: "header_map", job_id: "job",
  });
  const candidates = [candidate("person", 3), candidate("department", 4)];
  const preview: LlmTemplatePreviewResult = {
    columns: 4,
    included_columns: [
      { column: 2, label: "url" }, { column: 3, label: "domain" },
      { column: 4, label: "person" }, { column: 5, label: "department" },
    ],
    removed_columns: [],
    if_columns: "before-revocation",
  };
  call.mockImplementation(async (name: string) => {
    switch (name) {
      // 撤销后候选仍然存在，刷新列表本身不会关闭预览。
      case "llm.candidates": return { ok: true, data: { document_id: "doc", candidates, rejected_hidden: 0 } };
      case "llm.template-preview": return { ok: true, data: preview };
      case "llm.column-revoke": return { ok: true, data: { retired: 1 } };
      default: throw new Error(`测试未设置命令 ${name}`);
    }
  });

  const root = document.createElement("div");
  document.body.appendChild(root);
  const view = mount(DocAnalysis, { target: root, props: { doc: "doc", onLocate: vi.fn() } });
  const card = (column: number) => descendants(root).find((element) =>
    element.className === "cand" && element.firstChild?.textContent?.includes(`第 ${column} 列`)
  );
  try {
    await vi.waitFor(() => expect(card(5)).toBeDefined());
    click(card(5)!, "保存为本项目模板");
    expect(call).toHaveBeenCalledWith("llm.template-preview", { document: "doc", project: "project", candidate: "department" });
    const checkboxes = () => descendants(root).filter((element): element is HTMLInputElement =>
      element.tagName === "INPUT" && element.getAttribute("type") === "checkbox"
    );
    await vi.waitFor(() => expect(checkboxes().map((input) => input.checked)).toEqual([true, true, true, true]));
    expect(buttons(card(5)!, "核对并保存")).toHaveLength(1);
    click(card(4)!, "撤销这一列");
    expect(call).toHaveBeenCalledWith("llm.column-revoke", { document: "doc", project: "project", header: "person-header" });
    await tick();
    expect({ checkboxes: checkboxes().length, reviewButtons: buttons(root, "核对并保存").length })
      .toEqual({ checkboxes: 0, reviewButtons: 0 });
    expect(buttons(card(5)!, "保存为本项目模板")).toHaveLength(1);
  } finally {
    await unmount(view);
    root.remove();
  }
});
