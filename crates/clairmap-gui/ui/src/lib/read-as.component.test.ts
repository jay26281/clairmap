// 用户指定按表格读的两处入口（D201）：导入面板的勾选项、资料页的两个按钮。
// REQ: ING-001
// REQ: PRS-008
import { mount, tick, unmount } from "svelte";
import { beforeEach, expect, test, vi } from "vitest";
import ImportPanel from "./components/ImportPanel.svelte";
import ReadAsActions from "./components/ReadAsActions.svelte";
import { t } from "./i18n";

const { call, startImport } = vi.hoisted(() => ({ call: vi.fn(), startImport: vi.fn() }));
vi.mock("./state.svelte", () => ({
  app: { staged: ["D:/资料/账号.txt"], job: null, overlay: "import" },
  available: () => true,
  call,
  currentRules: () => ({ names: [], content: [] }),
  hasArg: (_: string, arg: string) => arg === "read_as",
  projectArchived: () => false,
  stage: vi.fn(),
  startImport,
  withProject: (params: object) => ({ ...params, project: "project" }),
}));
vi.mock("./navigation-state.svelte", () => ({ classList: vi.fn(), navigationSource: () => null }));
vi.mock("./ipc", () => ({ pickPaths: vi.fn() }));

function all(root: Node): HTMLElement[] {
  return Array.from(root.childNodes).flatMap((child) => [
    ...(child instanceof Element ? [child as HTMLElement] : []),
    ...all(child),
  ]);
}

function button(root: Node, text: string): HTMLElement | undefined {
  return all(root).find((element) => element.tagName === "BUTTON" && element.textContent?.trim() === text);
}

function tableBox(root: Node): HTMLInputElement {
  const row = all(root).find((element) => element.tagName === "LABEL" && element.textContent?.includes(t("import.read.table")));
  const box = row && all(row).find((element) => element.tagName === "INPUT");
  if (!box) throw new Error("没有“按表格读”的勾选项");
  return box as HTMLInputElement;
}

beforeEach(() => {
  call.mockReset();
  startImport.mockReset();
});

test("勾选才要求按表格读，下次打开又是没勾的", async () => {
  const root = document.createElement("div");
  document.body.appendChild(root);
  let view = mount(ImportPanel, { target: root });
  await tick();
  expect(tableBox(root).checked).toBe(false);
  button(root, t("import.start"))?.click();
  expect(startImport.mock.lastCall?.[0].readAsTable).toBe(false);

  const box = tableBox(root);
  box.checked = true;
  box.dispatchEvent(new Event("change", { bubbles: true }));
  await tick();
  button(root, t("import.start"))?.click();
  expect(startImport.mock.lastCall?.[0].readAsTable).toBe(true);
  await unmount(view);

  view = mount(ImportPanel, { target: root });
  await tick();
  expect(tableBox(root).checked).toBe(false);
  await unmount(view);
});

test("核心说能指定才显示两个按钮，分别传 table 与 auto", async () => {
  for (const eligible of [true, false]) {
    call.mockResolvedValue({ ok: true, data: { read_as: { eligible } } });
    const onReparse = vi.fn();
    const root = document.createElement("div");
    document.body.appendChild(root);
    const view = mount(ReadAsActions, { target: root, props: { doc: "doc_1", disabled: false, onReparse } });
    await vi.waitFor(() => expect(call).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve));
    await tick();
    button(root, t("docs.reparse.table"))?.click();
    button(root, t("docs.reparse.text"))?.click();
    expect(onReparse.mock.calls.flat()).toEqual(eligible ? ["table", "auto"] : []);
    await unmount(view);
    call.mockClear();
  }
});
