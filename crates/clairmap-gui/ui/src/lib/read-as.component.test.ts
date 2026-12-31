// 用户指定按表格读的两处入口（D201）：导入面板的勾选项、资料页的两个按钮。
// REQ: ING-001
// REQ: PRS-008
import { mount, tick, unmount } from "svelte";
import { beforeEach, expect, test, vi } from "vitest";
import ImportPanel from "./components/ImportPanel.svelte";
import ReadAsActions from "./components/ReadAsActions.svelte";
import ReadAsBatch from "./components/ReadAsBatch.svelte";
import { t } from "./i18n";

const { call, startImport } = vi.hoisted(() => ({ call: vi.fn(), startImport: vi.fn() }));
vi.mock("./state.svelte", () => ({
  app: { staged: ["D:/资料/账号.txt"], job: null, overlay: "import" },
  available: () => true,
  call,
  callBackground: call,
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

async function settle(): Promise<void> {
  await vi.waitFor(() => expect(call).toHaveBeenCalled());
  await new Promise((resolve) => setTimeout(resolve));
  await tick();
}

test("会重新解析、人工处理过的人员可能要重新登记，都写在勾选项和按钮旁边", () => {
  for (const key of ["import.read.table.hint", "docs.reparse.table.hint", "docs.reparse.text.hint"] as const) {
    expect(t(key)).toContain("重新解析");
    expect(t(key)).toContain("人工处理过的人员可能要重新登记");
  }
});

test("资料页写明按用户指定读成表格，只有第一列有内容时提醒改回", async () => {
  call.mockResolvedValue({
    ok: true,
    data: { read_as: { eligible: true, choice: "table", applied: true, table_content: "first_column_only" } },
  });
  const root = document.createElement("div");
  document.body.appendChild(root);
  const view = mount(ReadAsActions, { target: root, props: { doc: "doc_1", disabled: false, onReparse: vi.fn() } });
  await settle();
  expect(root.textContent).toContain(t("docs.read.table"));
  expect(root.textContent).toContain(t("docs.read.first_column"));
  for (const key of ["docs.read.first_column", "docs.read.first_column.partial", "batch.read.first_column"] as const) {
    expect(t(key)).toContain("只有第一列有内容，口令、私钥可能认不出");
  }
  await unmount(view);
});

test.each(["table_has_links", "table_needs_text_context"] as const)("资料页显示整份回退原因 %s", async (fallback) => {
  call.mockResolvedValue({ ok: true, data: { parse: { markdown_tables: { fallback } } } });
  const root = document.createElement("div");
  document.body.appendChild(root);
  const view = mount(ReadAsActions, { target: root, props: { doc: "doc_1", disabled: false, onReparse: vi.fn() } });
  await settle();
  expect(all(root).find((element) => element.getAttribute("role") === "status")?.textContent)
    .toBe(t(`docs.read.${fallback}`));
  await unmount(view);
});

test("表太大时资料页写明后果并提醒改回，会不会连累别的资料分开写", async () => {
  const root = document.createElement("div");
  document.body.appendChild(root);
  for (const [certain, holds_others] of [[true, true], [false, false]] as const) {
    call.mockResolvedValue({
      ok: true,
      data: { read_as: { eligible: true, choice: "table", applied: certain, over_limit: { certain, holds_others, split: certain ? { cells: 19999, columns: 3, rows: 6600 } : { cells: 19999, estimated: true } } } },
    });
    const view = mount(ReadAsActions, { target: root, props: { doc: "doc_1", disabled: false, onReparse: vi.fn() } });
    await settle();
    expect(root.textContent).toContain(t(certain ? "docs.read.over_limit" : "docs.read.over_limit.possible"));
    expect(root.textContent?.includes("写着同一口令的别的资料也会停住")).toBe(holds_others);
    expect(root.textContent).toContain(t("docs.read.over_limit.revert"));
    expect(root.textContent).toContain(certain ? "有 3 列，可以拆成每份大约 6,600 行以内" : "每份不超过 19,999 格");
    await unmount(view);
  }
});

test("批次反馈给出数量、提醒与整批改回的命令；没有读法汇总时什么都不显示", async () => {
  const undo = 'clairmap import "D:/资料" --recursive --read-as auto --project p';
  call.mockResolvedValue({
    ok: true,
    data: {
      read_as: {
        requested: "table", registered: 3, unchanged: 1, pending: 0, parsed_as_table: 2, failed: 1, conflicts: 1,
        inapplicable: 4, existing_other_reading: 0, first_column_only: 1, undo_command: undo,
        over_limit: 2, over_limit_possible: 3, over_limit_holding: 1, registered_entities: 5,
      },
    },
  });
  const root = document.createElement("div");
  document.body.appendChild(root);
  let view = mount(ReadAsBatch, { target: root, props: { batch: "bat_1" } });
  await settle();
  const text = root.textContent ?? "";
  for (const [key, count] of [
    ["batch.read.done", 2], ["batch.read.registered", 3], ["batch.read.unchanged", 1], ["batch.read.failed", 1],
    ["batch.read.inapplicable", 4], ["batch.read.conflicts", 1], ["batch.read.first_column", 1],
    ["batch.read.over_limit", 2], ["batch.read.over_limit.possible", 3], ["batch.read.over_limit.holding", 1],
    ["batch.read.registered_entities", 5],
  ] as const) {
    expect(text).toContain(t(key, { count }));
  }
  expect(text).toContain(undo);
  expect(text).not.toContain(t("batch.read.none"));
  await unmount(view);

  for (const [why, key] of [["path", "batch.read.undo.path"], ["hidden", "batch.read.undo.hidden"]] as const) {
    call.mockClear();
    call.mockResolvedValue({
      ok: true,
      data: {
        read_as: {
          requested: "table", registered: 1, unchanged: 0, pending: 0, parsed_as_table: 1, failed: 0, conflicts: 0,
          inapplicable: 0, existing_other_reading: 0, undo_unavailable: why,
        },
      },
    });
    view = mount(ReadAsBatch, { target: root, props: { batch: "bat_3" } });
    await settle();
    expect(root.textContent).toContain(t(key));
    expect(root.textContent).not.toContain(t("batch.read.undo"));
    await unmount(view);
  }

  call.mockClear();
  call.mockResolvedValue({ ok: true, data: {} });
  view = mount(ReadAsBatch, { target: root, props: { batch: "bat_2" } });
  await settle();
  expect(root.textContent?.trim()).toBe("");
  await unmount(view);
});

test("排队和解析中才定时再取；失败、不起作用的写明原因，不再查", async () => {
  vi.useFakeTimers();
  try {
    for (const [reading, text, polls] of [
      [{ choice: "table", waiting: "queued" }, "docs.read.waiting.table", true],
      [{ choice: "table", waiting: "failed" }, "docs.read.failed", false],
      [{ choice: "table", waiting: "held" }, "docs.read.held", false],
      [{ choice: "table", reason: "table_by_file_name" }, "docs.read.file_name", false],
    ] as const) {
      call.mockReset();
      call.mockResolvedValue({ ok: true, data: { read_as: { eligible: true, ...reading } } });
      const root = document.createElement("div");
      document.body.appendChild(root);
      const view = mount(ReadAsActions, { target: root, props: { doc: "doc_1", disabled: false, onReparse: vi.fn() } });
      await vi.advanceTimersByTimeAsync(1);
      await tick();
      expect(root.textContent).toContain(t(text));
      await vi.advanceTimersByTimeAsync(5001);
      expect(call.mock.calls.length > 1).toBe(polls);
      await unmount(view);
    }
  } finally {
    vi.useRealTimers();
  }
});
