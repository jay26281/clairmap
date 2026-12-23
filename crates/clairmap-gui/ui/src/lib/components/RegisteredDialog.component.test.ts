import { mount, tick, unmount } from "svelte";
import { beforeEach, expect, test, vi } from "vitest";
import RegisteredDialog from "./RegisteredDialog.svelte";

const mocks = vi.hoisted(() => ({
  call: vi.fn(),
  closeOverlay: vi.fn(),
  startParse: vi.fn(),
  registeredView: { projectId: "project", loss: null as unknown, seen: false },
}));
vi.mock("../state.svelte", () => ({
  app: { currentId: "project", job: null },
  call: mocks.call,
  closeOverlay: mocks.closeOverlay,
  currentRules: () => ({ names: [], content: [] }),
  projectArchived: () => false,
  pushNotice: vi.fn(),
  refreshStats: vi.fn(),
  registerOnly: () => ({}),
  registeredView: mocks.registeredView,
  startParse: mocks.startParse,
  withProject: (params: Record<string, unknown>) => ({ ...params, project: "project" }),
}));

const held = (documents: string[]) => ({
  total: 0,
  entities: [],
  held: {
    reason: "registered_entities",
    documents: documents.length,
    entities: documents.length,
    confirmation: "0123456789abcdef",
    items: documents.map((id, at) => ({
      document_id: id,
      name: `${id}.txt`,
      entities: [{ entity_id: `ent_${at}`, name: "林知遥", state: "confirmed", impact: at === 0 ? "retired" : "partial", documents: [id] }],
    })),
  },
});

function buttons(root: Node, text: string): HTMLElement[] {
  return Array.from(root.childNodes).flatMap((child) => [
    ...(child.nodeName === "BUTTON" && child.textContent?.includes(text) ? [child as HTMLElement] : []),
    ...buttons(child, text),
  ]);
}

beforeEach(() => vi.clearAllMocks());

// REQ: EXT-010, NTE-003
test("重新解析前列出会失效的实体；取消什么都不做，确认时带回名单代号", async () => {
  mocks.registeredView.loss = held(["doc_1"]);
  mocks.call.mockResolvedValue({ ok: true, notices: [], suggestions: [] });
  const target = document.createElement("div");
  const component = mount(RegisteredDialog, { target });
  await tick();
  expect(target.textContent).toContain("林知遥");
  expect(target.textContent).toContain("会整个失效");
  buttons(target, "先不做")[0]!.click();
  expect(mocks.closeOverlay).toHaveBeenCalledOnce();
  expect(mocks.call).not.toHaveBeenCalled();
  buttons(target, "仍要重新解析这一份")[0]!.click();
  await tick();
  expect(mocks.call).toHaveBeenCalledWith("doc.reparse", { document: "doc_1", registered_confirmation: "0123456789abcdef", project: "project" });
  await unmount(component);
});

// REQ: PRS-008
test("改读法留下的资料写明要改成什么，确认时把读法带回去", async () => {
  for (const [readAs, text] of [["table", "改成按表格读"], ["auto", "改回原来的读法"]] as const) {
    const loss = held(["doc_1"]);
    mocks.registeredView.loss = { ...loss, held: { ...loss.held, items: [{ ...loss.held.items[0]!, read_as: readAs }] } };
    mocks.call.mockResolvedValue({ ok: true, notices: [], suggestions: [] });
    const target = document.createElement("div");
    const component = mount(RegisteredDialog, { target });
    await tick();
    expect(target.textContent).toContain(text);
    buttons(target, "仍要重新解析这一份")[0]!.click();
    await tick();
    expect(mocks.call).toHaveBeenLastCalledWith("doc.reparse", { document: "doc_1", read_as: readAs, registered_confirmation: "0123456789abcdef", project: "project" });
    await unmount(component);
  }
});

// REQ: PRS-009
test("整批照做要先看到一共影响几个，带名单代号；逐份只对那一份", async () => {
  mocks.registeredView.loss = held(["doc_1", "doc_2"]);
  mocks.startParse.mockResolvedValue({ ok: true });
  const target = document.createElement("div");
  const component = mount(RegisteredDialog, { target });
  await tick();
  expect(target.textContent).toContain("少掉这份资料的证据");
  const [all] = buttons(target, "全部重新解析");
  expect(all!.textContent).toContain("影响 2 个实体");
  all!.click();
  expect(mocks.startParse).toHaveBeenCalledWith({ ocr_pending: true, invalidate_registered: true, registered_confirmation: "0123456789abcdef" });
  await unmount(component);
});
