import { mount, tick, unmount } from "svelte";
import { beforeEach, expect, test, vi } from "vitest";
import type { ReadingDocument } from "../reading-updates";
import ReadingUpdateDialog from "./ReadingUpdateDialog.svelte";

const mocks = vi.hoisted(() => ({
  call: vi.fn(),
  list: vi.fn(),
  refresh: vi.fn(),
  notice: vi.fn(),
}));

vi.mock("../state.svelte", () => ({
  app: { currentId: "example" },
  available: () => true,
  call: mocks.call,
  callUrgent: mocks.list,
  closeOverlay: vi.fn(),
  currentRules: () => ({ names: [], content: [] }),
  projectArchived: () => false,
  pushNotice: mocks.notice,
  registerOnly: () => ({ until: "none" }),
}));
vi.mock("../pipeline-state.svelte", () => ({
  currentStatus: () => null,
  refreshPipeline: mocks.refresh,
}));

const ordinary: ReadingDocument = { document_id: "doc_1", name: "普通<甲>.md", reasons: ["markdown_tables"], state: "eligible" };
const registered: ReadingDocument = { document_id: "doc_2", name: "已登记.doc", reasons: ["legacy_word_tables"], state: "registered", people: 2 };

function page(documents: ReadingDocument[], total = documents.length, next_cursor?: string) {
  return { ok: true, data: { documents, summary: { documents: total }, next_cursor, limit: 25 } };
}

function buttons(target: Node, text: string): HTMLButtonElement[] {
  return Array.from(target.childNodes).flatMap((node) => [
    ...(node.nodeName === "BUTTON" && node.textContent === text ? [node as HTMLButtonElement] : []),
    ...buttons(node, text),
  ]);
}

beforeEach(() => {
  vi.resetAllMocks();
  mocks.refresh.mockResolvedValue(null);
});

// REQ: ACC-413, EXT-010
test("点两份时分别只登记，前一份进行中仍能点下一份，完成者由名单移除", async () => {
  let firstDone: (value: unknown) => void = () => {};
  let secondDone: (value: unknown) => void = () => {};
  mocks.list.mockResolvedValueOnce(page([ordinary, registered])).mockResolvedValue(page([registered]));
  mocks.call.mockImplementationOnce(() => new Promise((resolve) => { firstDone = resolve; }))
    .mockImplementationOnce(() => new Promise((resolve) => { secondDone = resolve; }));
  const target = document.createElement("div");
  const component = mount(ReadingUpdateDialog, { target });
  await vi.waitFor(() => expect(target.textContent).toContain("普通<甲>.md"));
  expect(target.textContent).toContain("Markdown 或随手记的表格读法变了");
  expect(target.textContent).toContain("做一份，就照提示补登一份，再做下一份。");
  expect(target.textContent).not.toContain("一次做完");
  const reparse = buttons(target, "重新解析");
  reparse[0]!.click();
  await tick();
  expect(Boolean(reparse[1]!.disabled)).toBe(false);
  reparse[1]!.click();
  expect(mocks.call.mock.calls).toEqual([
    ["doc.reparse", { project: "example", document: "doc_1", until: "none" }],
    ["doc.reparse", { project: "example", document: "doc_2", until: "none" }],
  ]);
  firstDone({ ok: true });
  await vi.waitFor(() => expect(target.textContent).not.toContain("普通<甲>.md"));
  expect(target.textContent).toContain("已登记.doc");
  expect(mocks.notice).toHaveBeenCalledWith("已重新加入解析队列。", expect.anything());
  secondDone({ ok: false, data: { registered_loss: { total: 0, held: { items: [{ document_id: "doc_2" }] } } } });
  await tick();
  expect(target.textContent).toContain("已登记.doc");
  await unmount(component);
});

// REQ: ACC-413
test("名单请求未返回时先显示检查状态，之后按页读取", async () => {
  let firstDone: (value: unknown) => void = () => {};
  mocks.list.mockImplementationOnce(() => new Promise((resolve) => { firstDone = resolve; }))
    .mockResolvedValueOnce(page([registered], 25));
  const target = document.createElement("div");
  const component = mount(ReadingUpdateDialog, { target });
  await tick();
  expect(target.textContent).toContain("正在检查本版读法更新");
  expect(mocks.list).toHaveBeenCalledWith("doc.reparse-changed", { project: "example", limit: 25 });
  firstDone(page(Array.from({ length: 25 }, (_, i) => ({ ...ordinary, document_id: `doc_${i}` })), 26, "doc_24"));
  await vi.waitFor(() => expect(buttons(target, "下一页")).toHaveLength(1));
  buttons(target, "下一页")[0]!.click();
  await vi.waitFor(() => expect(target.textContent).toContain("本页 1 份，共 25 份"));
  expect(mocks.list).toHaveBeenLastCalledWith("doc.reparse-changed", { project: "example", after: "doc_24", limit: 25 });
  await unmount(component);
});

// REQ: ACC-413
test("不能补跑的四种资料写原因，点按钮不会请求重新解析", async () => {
  const states = ["ocr_disabled", "ocr_model_missing", "model_header", "model_unavailable"] as const;
  mocks.list.mockResolvedValue(page(states.map((state, index) => ({
    ...ordinary, name: null, document_id: `doc_${index}`, state, next: `原因 ${index}`,
  }))));
  const target = document.createElement("div");
  const component = mount(ReadingUpdateDialog, { target });
  await vi.waitFor(() => expect(buttons(target, "重新解析")).toHaveLength(4));
  buttons(target, "重新解析").forEach((button, index) => {
    expect(button.disabled).toBe(true);
    expect(target.textContent).toContain(`原因 ${index}`);
    expect(target.textContent).toContain(`随手记 · doc_${index}`);
    button.click();
  });
  expect(mocks.call).not.toHaveBeenCalled();
  await unmount(component);
});
