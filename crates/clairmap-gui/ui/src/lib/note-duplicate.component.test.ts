// 记一条碰到同样的正文：说清有没有新记，把已有的几条都列出来；没有新记时不替用户认定是哪一条。
// REQ: NTE-002
import { mount, tick, unmount } from "svelte";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import NoteDialog from "./components/NoteDialog.svelte";
import { t } from "./i18n";
import { app } from "./state.svelte";

const { call, navigate } = vi.hoisted(() => ({ call: vi.fn(), navigate: vi.fn() }));
vi.mock("./state.svelte", () => ({
  app: { notePrefill: "", overlay: "note" },
  call,
  closeOverlay: vi.fn(),
  currentRules: () => ({ names: [], content: [] }),
  navigate,
  noteRegisterOnly: () => ({}),
  pushActivity: vi.fn(),
  pushNotice: vi.fn(),
  refreshStats: async () => {},
  withProject: (params: object) => params,
}));

const existing = (key: string, source: string, time: string) => ({
  note_id: `note-${key}`, version_id: `version-${key}`, state: "current",
  origin: { batch_id: `batch-${key}`, source, recorded_at: time, version: 1, versions: 1 },
});
const reply = (patch: object) => ({
  ok: true, notices: [], suggestions: [],
  data: {
    document_id: "doc_1", created_document: false, size: 5, duplicate: { first_imported_at: "2026-12-20T00:00:00.000Z" },
    existing_notes: [existing("early", "早班交接", "2026-12-20T00:00:00.000Z"), existing("night", "夜班交接", "2026-12-20T14:00:00.000Z")],
    ...patch,
  },
});

let root: HTMLElement;
let view: ReturnType<typeof mount>;
function all(node: Node): HTMLElement[] {
  return Array.from(node.childNodes).flatMap((child) => [...(child instanceof Element ? [child as HTMLElement] : []), ...all(child)]);
}
async function save(patch: object): Promise<void> {
  call.mockResolvedValue(reply(patch));
  view = mount(NoteDialog, { target: root });
  await tick();
  all(root).find((element) => element.tagName === "BUTTON" && element.textContent?.includes(t("notes.save")))!.click();
  await new Promise((resolve) => setTimeout(resolve));
  await tick();
}
const open = (): void => all(root).find((element) => element.tagName === "BUTTON" && element.textContent?.trim() === t("notes.open"))!.click();

beforeEach(() => {
  navigate.mockReset();
  call.mockReset();
  // 对话框打开时会取走预填的文字，每条都要重新给，不然正文是空的、点不了保存
  app.notePrefill = "同样的交接正文";
  root = document.body.appendChild(document.createElement("div"));
});
afterEach(async () => {
  await unmount(view);
  root.remove();
});

test("只提醒、没有新记：照实说，两条都列出来；打开时不带编号，几条里让用户自己选", async () => {
  await save({ created_note: false, note_id: "note-early" });
  const text = root.textContent ?? "";
  expect(text).toContain(t("notes.duplicate.none", { count: 2 }));
  for (const source of ["早班交接", "夜班交接"]) expect(text).toContain(source);
  open();
  expect(navigate).toHaveBeenCalledWith({ page: "docs", filters: {}, doc: "doc_1" });
});

test("记下了、已有同样的两条：打开的是刚记下的这条", async () => {
  await save({ created_note: true, note_id: "note-new" });
  expect(root.textContent).toContain(t("notes.duplicate.added", { count: 2 }));
  open();
  expect(navigate).toHaveBeenCalledWith({ page: "docs", filters: {}, doc: "doc_1", note: "note-new" });
});

test("同样的有很多条：写总数，说明只列出前几条", async () => {
  await save({ created_note: false, note_id: "note-early", existing_notes_total: 500 });
  expect(root.textContent).toContain(t("notes.duplicate.none", { count: 500 }));
  expect(root.textContent).toContain(t("notes.duplicate.more", { count: 2 }));
});

test("只作为文件入库过：没有随手记可列", async () => {
  await save({ created_note: false, existing_notes: undefined });
  expect(root.textContent).toContain(t("notes.duplicate.file"));
});

test("以前注销过的重新登记：说明重新登记，不说成文件；打开的是刚记下的这条", async () => {
  await save({ created_note: true, note_id: "note-new", restored: true, existing_notes: undefined });
  expect(root.textContent).toContain(t("notes.saved.restored"));
  expect(root.textContent).toContain(t("notes.duplicate"));
  expect(root.textContent).not.toContain(t("notes.duplicate.file.added"));
  open();
  expect(navigate).toHaveBeenCalledWith({ page: "docs", filters: {}, doc: "doc_1", note: "note-new" });
});

test("重新登记又有同样内容的几条：两句都写", async () => {
  await save({ created_note: true, note_id: "note-new", restored: true, duplicate: undefined });
  expect(root.textContent).toContain(t("notes.saved.restored"));
  expect(root.textContent).toContain(t("notes.duplicate.added", { count: 2 }));
});

test("已有几条、重新登记、类别没用上：各说各的，都在，不互相顶掉", async () => {
  // 只提醒：没有新记，几条照列，类别也没用上
  await save({ created_note: false, note_id: "note-early", category_not_used: true });
  for (const said of [t("notes.duplicate.none", { count: 2 }), t("notes.category.unused")]) expect(root.textContent).toContain(said);
  expect(root.textContent).not.toContain(t("notes.category.kept"));
  await unmount(view);
  root.textContent = "";
  app.notePrefill = "同样的交接正文";
  // 记下了：重新登记、已有几条、原来的类别留着
  await save({ created_note: true, note_id: "note-new", restored: true, kept_category: { category: "credentials", source: "manual" } });
  for (const said of [t("notes.saved.restored"), t("notes.duplicate.added", { count: 2 }), t("notes.category.kept")]) expect(root.textContent).toContain(said);
  expect(root.textContent).not.toContain(t("notes.category.unused"));
});

// REQ: NTE-001
test("项目库忙时随手记正文留在框里，再点发送同一份正文", async () => {
  call.mockResolvedValueOnce({
    ok: false, error: { code: "CONFLICT", message: "项目库正忙，这条笔记没有保存，请稍后重试。" },
  }).mockResolvedValueOnce(reply({ created_note: true, note_id: "note-new" }));
  view = mount(NoteDialog, { target: root });
  await tick();
  const button = all(root).find((element) => element.tagName === "BUTTON" && element.textContent?.includes(t("notes.save")))!;
  button.click();
  await vi.waitFor(() => expect(root.textContent).toContain("这条笔记没有保存"));
  const text = all(root).find((element) => element.tagName === "TEXTAREA") as HTMLTextAreaElement;
  expect(text.value).toBe("同样的交接正文");
  button.click();
  await vi.waitFor(() => expect(call).toHaveBeenCalledTimes(2));
  expect(call.mock.calls.map(([, params]) => params.text)).toEqual([text.value, text.value]);
});
