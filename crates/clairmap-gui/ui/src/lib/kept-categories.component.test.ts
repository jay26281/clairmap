// 已有人工类别的重复导入不改：批次里写明几份、现在是什么，两种来源分开改，点两次才改。
// REQ: ING-017
import { mount, tick, unmount } from "svelte";
import { beforeEach, expect, test, vi } from "vitest";
import KeptCategories from "./components/KeptCategories.svelte";
import { t } from "./i18n";

const { call } = vi.hoisted(() => ({ call: vi.fn() }));
vi.mock("./state.svelte", () => ({
  available: () => true,
  call,
  classifyTarget: { documents: [], done: 0 },
  currentRules: () => ({ names: [], content: [] }),
  hasArg: () => true,
  projectArchived: () => false,
  pushNotice: vi.fn(),
  withProject: (params: object) => ({ ...params, project: "p" }),
}));
vi.mock("./pipeline-state.svelte", () => ({ currentStatus: () => null }));
vi.mock("./navigation-state.svelte", () => ({
  classList: () => Promise.resolve({ categories: [{ id: "a", name: "网络与资产" }, { id: "b", name: "业务数据" }] }),
}));

const receipt = {
  requested: "b",
  kept: 3,
  groups: [{ category: "a", source: "manual", count: 1 }, { category: "a", source: "import", count: 2 }],
  documents: [{ document_id: "doc_1", file_name: "甲.txt", category: "a", source: "manual" }],
  commands: [
    { source: "manual", count: 1, command: "clairmap doc classify …" },
    { source: "import", count: 2, command: "clairmap doc classify …" },
  ],
};

async function shown(category: object | undefined): Promise<{ root: HTMLElement; view: ReturnType<typeof mount> }> {
  call.mockImplementation((name: string) =>
    Promise.resolve({ ok: true, data: name === "batch.show" ? { category } : { category_changed: 2 } }),
  );
  const root = document.createElement("div");
  document.body.appendChild(root);
  const view = mount(KeptCategories, { target: root, props: { batch: "b1" } });
  await vi.waitFor(() => expect(call).toHaveBeenCalled());
  await new Promise((resolve) => setTimeout(resolve));
  await tick();
  return { root, view };
}

function buttons(node: Node): HTMLElement[] {
  return Array.from(node.childNodes).flatMap((child) => [
    ...(child instanceof Element && child.tagName === "BUTTON" ? [child as HTMLElement] : []),
    ...buttons(child),
  ]);
}

beforeEach(() => call.mockReset());

test("ing_017 写明份数与现在的类别，点两次才改，只改选中的来源", async () => {
  const { root, view } = await shown(receipt);
  for (const part of ["3 份", "业务数据", "网络与资产", "甲.txt"]) {
    expect(root.textContent).toContain(part);
  }
  const from = t("batch.category.from.import");
  const press = (label: string): void => buttons(root).find((item) => item.textContent?.trim() === label)?.click();
  press(t("batch.category.change", { from, count: 2 }));
  await tick();
  expect(call.mock.calls.filter(([name]) => name === "doc.classify")).toEqual([]);
  press(t("batch.category.confirm", { count: 2 }));
  await vi.waitFor(() => expect(call.mock.calls.some(([name]) => name === "doc.classify")).toBe(true));
  expect(call.mock.calls.find(([name]) => name === "doc.classify")?.[1]).toEqual({
    batch: "b1", category: "b", only_kept: "import", apply: true, project: "p",
  });
  await unmount(view);
});

test("ing_017 没有冲突的不显示", async () => {
  const { root, view } = await shown(undefined);
  expect(root.textContent?.trim()).toBe("");
  await unmount(view);
});
