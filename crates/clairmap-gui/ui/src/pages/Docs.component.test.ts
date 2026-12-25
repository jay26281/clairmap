// 正文一字不差的几条随手记是同一份资料（试用反馈 #356、#365、#369）：编辑、删除、版本历史都要跟着用户要的那一条。
// 渲染整个资料页，阅读器与别的分页换成空组件；命令的回执由测试给。
// REQ: NTE-003
import { mount, tick, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import Docs from "./Docs.svelte";
import { timeText } from "../lib/format";
import { t, type MessageKey } from "../lib/i18n";
import { app, replaceRoute, type Route } from "../lib/state.svelte";

const { call } = vi.hoisted(() => ({ call: vi.fn() }));
const empty = vi.hoisted(() => () => ({ default: () => {} }));

vi.mock("../lib/state.svelte", async (original) => ({
  ...(await original<typeof import("../lib/state.svelte")>()),
  available: () => true,
  call,
  callUrgent: call,
  hasArg: () => true,
  projectArchived: () => false,
  refreshStats: async () => {},
}));
vi.mock("../lib/navigation-state.svelte", () => ({ classList: vi.fn(), navigationSource: () => null }));
vi.mock("../lib/mentions.svelte", () => ({ cancelMentions: vi.fn(), loadMentions: async () => {} }));
vi.mock("./DocView.svelte", empty);
vi.mock("../lib/components/DocAnalysis.svelte", empty);
vi.mock("../lib/components/ChildEntities.svelte", empty);
vi.mock("../lib/components/DocEntities.svelte", empty);
vi.mock("../lib/components/DocNav.svelte", empty);
vi.mock("../lib/components/DocClassification.svelte", empty);
vi.mock("../lib/components/ReadAsActions.svelte", empty);
vi.mock("../lib/components/KeptCategories.svelte", empty);
vi.mock("../lib/components/ReadAsBatch.svelte", empty);
vi.mock("../lib/components/RelatedFindings.svelte", empty);

const DOC = "doc_0123456789abcdef0123456789abcdef";
/** 夜班那条编辑以后的新资料；另一份不相干的资料。 */
const MOVED = "doc_11111111111111111111111111111111";
const OTHER = "doc_22222222222222222222222222222222";

/** 一条笔记：`key` 同时用作笔记、版本与批次编号的一部分。 */
function note(key: string, source: string, time: string, version = 1) {
  return {
    note_id: `note-${key}`,
    version_id: `version-${key}`,
    state: "current" as const,
    origin: { batch_id: `batch-${key}`, source, recorded_at: time, version, versions: version },
  };
}
const early = note("early", "早班交接", "2026-12-20T00:00:00.000Z");
const night = note("night", "夜班交接", "2026-12-20T14:00:00.000Z", 2);
const third = note("third", "夜班补记", "2026-12-20T15:00:00.000Z");

let notes: ReturnType<typeof note>[];
let listed: object[];
/** 为真时 `note.edit` 成功，否则报 `refusal`。 */
let saving: boolean;
let refusal: { code: string; message: string };
/** 挂起的命令：测试放行后才回。 */
let gates: Map<string, Promise<void>>;
let root: HTMLElement;
let page: ReturnType<typeof mount> | null;

const ok = (data: unknown) => ({ ok: true, notices: [], suggestions: [], data });

async function settle(): Promise<void> {
  for (let i = 0; i < 6; i += 1) {
    await new Promise((resolve) => setTimeout(resolve));
    await tick();
  }
}

function elements(node: Node): HTMLElement[] {
  return Array.from(node.childNodes).flatMap((child) => [...(child instanceof Element ? [child as HTMLElement] : []), ...elements(child)]);
}
const inspector = (): Node => elements(root).find((element) => element.tagName === "ASIDE") ?? root;
function button(text: string): HTMLButtonElement | undefined {
  return elements(inspector()).find((element) => element.tagName === "BUTTON" && element.textContent?.trim() === text) as HTMLButtonElement | undefined;
}
async function press(key: MessageKey): Promise<void> {
  const found = button(t(key));
  if (!found) throw new Error(`没有按钮：${t(key)}`);
  found.click();
  await settle();
}
/** 列出来的几条笔记（每条一个可点的按钮）。 */
const choices = (): HTMLElement[] => elements(inspector()).filter((element) => (element.getAttribute("class") ?? "").split(/\s+/).includes("note-choice"));
const chosen = (): string[] => choices().filter((element) => element.getAttribute("aria-pressed") === "true").map((element) => element.textContent ?? "");

async function enter(route: Partial<Extract<Route, { page: "docs" }>>): Promise<void> {
  replaceRoute({ page: "docs", filters: {}, doc: DOC, ...route });
  page = mount(Docs, { target: root });
  await settle();
  await press("inspector.tab.note");
}
/** 从现在起这条命令先不回，放行后才回。 */
function hold(name: string): { open: () => void } {
  let open = (): void => {};
  gates.set(name, new Promise<void>((resolve) => (open = resolve)));
  return { open: () => { gates.delete(name); open(); } };
}
async function editNight(text: string): Promise<void> {
  await press("note.edit");
  const box = elements(inspector()).find((element) => element.tagName === "TEXTAREA") as HTMLTextAreaElement;
  box.value = text;
  box.dispatchEvent(new Event("input", { bubbles: true }));
  await settle();
  saving = true;
}
const sent = (name: string): Record<string, unknown>[] => call.mock.calls.filter(([command]) => command === name).map(([, params]) => params);

beforeEach(() => {
  notes = [early, night];
  listed = [];
  saving = false;
  refusal = { code: "CONFLICT", message: "测试不放行" };
  gates = new Map();
  app.currentId = "project";
  app.inspectorOpen = true;
  root = document.body.appendChild(document.createElement("div"));
  page = null;
  call.mockReset().mockImplementation(async (name: string, params: Record<string, string>) => {
    await gates.get(name);
    switch (name) {
      case "doc.list":
        return ok({ documents: listed, page: { offset: 0, limit: 100, total: listed.length } });
      case "doc.show":
        return ok({ document: { document_id: params.document }, notes: params.document === OTHER ? [] : notes });
      case "doc.provenance":
        return ok({ document_id: DOC, provenance: [], page: { offset: 0, limit: 20, total: 0 } });
      case "note.history": {
        const key = params.note!.replace("note-", "");
        return ok({ project_id: "project", note_id: params.note, versions: [
          { note_id: params.note, version_id: `version-${key}`, document_id: DOC, content_sha256: "", created_hlc: { wall_ms: 1, counter: 0 }, state: "current" },
        ] });
      }
      case "note.edit":
        return saving
          ? ok({ note_id: params.note, previous_version_id: "", current_version_id: "", document_id: MOVED, content_sha256: "", unchanged: false })
          : { ok: false, notices: [], suggestions: [], error: refusal };
      case "note.show":
        return ok({ project_id: "project", version: {}, window: { text: "同样的正文", offset: 0, end: 15, total_bytes: 15 } });
      default:
        return { ok: false, notices: [], suggestions: [], error: { code: "CONFLICT", message: "测试不放行" } };
    }
  });
});
afterEach(async () => {
  if (page) await unmount(page);
  root.remove();
});

describe("同一段正文有几条随手记", () => {
  test.each([
    { from: "批次", filters: { batch: "batch-night" } },
    { from: "来源", filters: { source: "夜班" } },
  ])("从夜班的 $from 进来：历史、编辑、删除都是夜班那条", async ({ filters }) => {
    await enter({ filters });
    expect(sent("note.history").map((params) => params.note)).toEqual(["note-night"]);
    await press("note.edit");
    const box = elements(inspector()).find((element) => element.tagName === "TEXTAREA") as HTMLTextAreaElement;
    box.value = "夜班改过的正文";
    box.dispatchEvent(new Event("input", { bubbles: true }));
    await settle();
    await press("note.edit.save");
    expect(sent("note.edit")).toEqual([expect.objectContaining({ note: "note-night", base_version: "version-night" })]);
    await press("note.edit.cancel");
    await press("note.delete");
    expect(sent("note.delete")).toEqual([expect.objectContaining({ note: "note-night" })]);
  });

  test("先后倒过来（夜班的编号排在前）也一样跟着批次", async () => {
    notes = [night, early];
    await enter({ filters: { batch: "batch-early" } });
    await press("note.delete");
    expect(sent("note.delete")).toEqual([expect.objectContaining({ note: "note-early" })]);
  });

  test("全部列出来：来源、时间、几版，选中的标出来", async () => {
    notes = [early, night, third];
    await enter({ filters: { batch: "batch-night" } });
    expect(choices()).toHaveLength(3);
    for (const [index, source] of ["早班交接", "夜班交接", "夜班补记"].entries()) {
      expect(choices()[index]?.textContent).toContain(source);
      expect(choices()[index]?.textContent).toMatch(/2026/);
    }
    expect(choices()[1]?.textContent).toContain(t("note.origin.versions", { count: 2 }));
    expect(chosen()).toHaveLength(1);
    expect(chosen()[0]).toContain("夜班交接");
  });

  test.each([
    { why: "没有批次与来源（从实体进来）", filters: {} },
    { why: "来源对得上两条", filters: { source: "夜班" } },
    { why: "一条也对不上", filters: { batch: "batch-other" } },
  ])("$why：不替用户选，没选之前没有编辑与删除；点了才跟着那条", async ({ filters }) => {
    notes = [early, night, third];
    await enter({ filters });
    expect(chosen()).toEqual([]);
    expect(inspector().textContent).toContain(t("note.choose.first", { count: 3 }));
    expect(button(t("note.edit"))).toBeUndefined();
    expect(button(t("note.delete"))).toBeUndefined();
    expect(sent("note.history")).toEqual([]);
    choices()[2]!.click();
    await settle();
    await press("note.delete");
    expect(sent("note.delete")).toEqual([expect.objectContaining({ note: "note-third" })]);
  });

  test("从检索进来（路由带着笔记编号）：是那一条，仍列出全部", async () => {
    await enter({ note: "note-night" });
    expect(choices()).toHaveLength(2);
    expect(chosen()[0]).toContain("夜班交接");
    await press("note.delete");
    expect(sent("note.delete")).toEqual([expect.objectContaining({ note: "note-night" })]);
  });

  test("编辑框写明是哪一条、还有几条同样正文的不受影响", async () => {
    notes = [early, night, third];
    await enter({ filters: { batch: "batch-night" } });
    await press("note.edit");
    const text = elements(inspector()).find((element) => (element.getAttribute("class") ?? "").includes("note-which"))?.textContent ?? "";
    expect(text).toContain("夜班交接");
    expect(text).toMatch(/2026/);
    expect(text).toContain(t("note.origin.version", { version: 2 }));
    expect(text).toContain(t("note.origin.others", { count: 2 }));
  });

  test("其中一条已删（核心不再给出）只剩一条：界面同只有一条时，不列、不用选", async () => {
    notes = [night];
    await enter({});
    expect(choices()).toEqual([]);
    await press("note.delete");
    expect(sent("note.delete")).toEqual([expect.objectContaining({ note: "note-night" })]);
  });

  test("资料行的时间与来源取同一条出处：早班那条删了以后不再写早班的时间（#369）", async () => {
    const created = "2026-12-20T00:00:00.000Z";
    const later = "2026-12-21T14:00:00.000Z";
    // 早班那条已删，核心只给出夜班这条；分页里不会再有早班的时间，找得到就是资料行写错了
    notes = [night];
    listed = [{ document_id: DOC, sha256: "", size: 5, created_at: created, provenance_count: 1, first_method: "note", first_source: "夜班交接", first_imported_at: later }];
    await enter({});
    expect(root.textContent).toContain(timeText(later));
    expect(root.textContent).not.toContain(timeText(created));
  });

  test("保存还在收尾时：几条笔记点不动；收完切到这一条的新资料，带着它自己的编号", async () => {
    await enter({ filters: { batch: "batch-night" } });
    await editNight("夜班改过的正文");
    const history = hold("note.history");
    await press("note.edit.save");
    expect(choices().every((element) => (element as HTMLButtonElement).disabled)).toBe(true);
    choices()[0]!.click();
    await settle();
    history.open();
    await settle();
    expect(app.route).toMatchObject({ page: "docs", doc: MOVED, note: "note-night" });
    expect(inspector().textContent).not.toContain(t("note.origin.mismatch"));
  });

  test("保存还在收尾时已经切到别的资料：不被拉回来", async () => {
    await enter({ filters: { batch: "batch-night" } });
    await editNight("夜班改过的正文");
    const history = hold("note.history");
    await press("note.edit.save");
    replaceRoute({ page: "docs", filters: {}, doc: OTHER });
    await settle();
    history.open();
    await settle();
    expect(app.route).toMatchObject({ page: "docs", doc: OTHER });
    expect(app.route).not.toHaveProperty("note");
  });

  test("点删除时别处改了：重读列表；那条已经没了就说明并请重新选，不落到剩下的那条上", async () => {
    await enter({ filters: { batch: "batch-night" } });
    notes = [early];
    await press("note.delete");
    expect(inspector().textContent).toContain(t("note.choose.lost"));
    expect(choices()).toHaveLength(1);
    expect(chosen()).toEqual([]);
    expect(button(t("note.delete"))).toBeUndefined();
    choices()[0]!.click();
    await settle();
    expect(sent("note.delete")).toHaveLength(1);
    await press("note.delete");
    expect(sent("note.delete").at(-1)).toEqual(expect.objectContaining({ note: "note-early" }));
  });

  test("点删除时又多了一条同正文的：列表跟着多一条，选着的那条不换", async () => {
    await enter({ filters: { batch: "batch-night" } });
    notes = [early, night, third];
    await press("note.delete");
    expect(choices()).toHaveLength(3);
    expect(chosen()[0]).toContain("夜班交接");
  });

  test("从夜班批次进来，夜班那条却已经没了：写明剩下这一条是哪里来的", async () => {
    notes = [early];
    await enter({ filters: { batch: "batch-night" } });
    const text = inspector().textContent ?? "";
    expect(text).toContain(t("note.origin.mismatch"));
    expect(text).toContain("早班交接");
    expect(text).toMatch(/2026/);
  });

  test("路由带着已经删掉的编号：剩下的列得出来，点了才能编辑、删除", async () => {
    notes = [early];
    await enter({ note: "note-gone" });
    expect(choices()).toHaveLength(1);
    expect(button(t("note.delete"))).toBeUndefined();
    choices()[0]!.click();
    await settle();
    await press("note.delete");
    expect(sent("note.delete")).toEqual([expect.objectContaining({ note: "note-early" })]);
  });

  test("编辑到一半点了另一条：改动没保存，给一句提示", async () => {
    await enter({ filters: { batch: "batch-night" } });
    await editNight("还没保存的");
    const before = app.notices.length;
    choices()[0]!.click();
    await settle();
    expect(app.notices.slice(before).map((notice) => notice.text)).toEqual([t("note.edit.dropped")]);
  });

  /** 从现在起新出的提示。 */
  function newNotices(): () => string[] {
    const before = new Set(app.notices.map((notice) => notice.id));
    return () => app.notices.filter((notice) => !before.has(notice.id)).map((notice) => notice.text);
  }

  test("保存还没回来就切到别的分页：不说“没有保存”；存上了照实说，并切到新资料", async () => {
    await enter({ filters: { batch: "batch-night" } });
    await editNight("夜班改过的正文");
    const texts = newNotices();
    const edit = hold("note.edit");
    await press("note.edit.save");
    await press("inspector.tab.provenance");
    expect(texts()).toEqual([]);
    edit.open();
    await settle();
    expect(texts()).toEqual([t("note.edit.saved")]);
    expect(app.route).toMatchObject({ page: "docs", doc: MOVED, note: "note-night" });
  });

  test("保存还没回来就换了资料，结果没存上：写明原因，不拉回来", async () => {
    await enter({ filters: { batch: "batch-night" } });
    await editNight("夜班改过的正文");
    saving = false;
    refusal = { code: "INTERNAL", message: "磁盘写满" };
    const texts = newNotices();
    const edit = hold("note.edit");
    await press("note.edit.save");
    replaceRoute({ page: "docs", filters: {}, doc: OTHER });
    await settle();
    expect(texts()).toEqual([]);
    edit.open();
    await settle();
    expect(texts()).toEqual([t("note.edit.failed", { message: "磁盘写满" })]);
    expect(app.route).toMatchObject({ page: "docs", doc: OTHER });
  });

  test("保存收尾时只切了分页：阅读器照样切到新资料", async () => {
    await enter({ filters: { batch: "batch-night" } });
    await editNight("夜班改过的正文");
    const history = hold("note.history");
    await press("note.edit.save");
    await press("inspector.tab.provenance");
    history.open();
    await settle();
    expect(app.route).toMatchObject({ page: "docs", doc: MOVED, note: "note-night" });
  });

  test("保存收尾时已经离开资料页：不拉回来", async () => {
    await enter({ filters: { batch: "batch-night" } });
    await editNight("夜班改过的正文");
    const history = hold("note.history");
    await press("note.edit.save");
    replaceRoute({ page: "overview" });
    await unmount(page!);
    page = null;
    history.open();
    await settle();
    expect(app.route).toEqual({ page: "overview" });
  });

  test("保存时那条刚被别处删掉：写的内容与报错都留着，放弃编辑后才请重新选", async () => {
    await enter({ filters: { batch: "batch-night" } });
    await editNight("还没存上的正文");
    saving = false;
    refusal = { code: "NOT_FOUND", message: "找不到笔记" };
    notes = [early];
    const texts = newNotices();
    await press("note.edit.save");
    const box = elements(inspector()).find((element) => element.tagName === "TEXTAREA") as HTMLTextAreaElement;
    expect(box.value).toBe("还没存上的正文");
    expect(inspector().textContent).toContain("找不到笔记");
    expect(choices()).toHaveLength(1);
    expect(chosen()).toEqual([]);
    expect(texts()).toEqual([]);
    await press("note.edit.cancel");
    expect(choices()).toHaveLength(1);
    expect(inspector().textContent).toContain(t("note.choose.lost"));
    expect(button(t("note.delete"))).toBeUndefined();
  });

  test("那条没了、改动没存上时改选剩下那条：换得过去，说一句没有保存，之后动的是剩下那条", async () => {
    await enter({ filters: { batch: "batch-night" } });
    await editNight("还没存上的正文");
    saving = false;
    refusal = { code: "NOT_FOUND", message: "找不到笔记" };
    notes = [early];
    await press("note.edit.save");
    const texts = newNotices();
    choices()[0]!.click();
    await settle();
    expect(texts()).toEqual([t("note.edit.dropped")]);
    expect(app.route).toMatchObject({ page: "docs", doc: DOC, note: "note-early" });
    expect(elements(inspector()).filter((element) => element.tagName === "TEXTAREA")).toEqual([]);
    await press("note.delete");
    expect(sent("note.delete")).toEqual([expect.objectContaining({ note: "note-early" })]);
  });
});
