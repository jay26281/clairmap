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
vi.mock("../lib/components/ReadAsBatch.svelte", empty);
vi.mock("../lib/components/RelatedFindings.svelte", empty);

const DOC = "doc_0123456789abcdef0123456789abcdef";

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
const sent = (name: string): Record<string, unknown>[] => call.mock.calls.filter(([command]) => command === name).map(([, params]) => params);

beforeEach(() => {
  notes = [early, night];
  listed = [];
  app.currentId = "project";
  app.inspectorOpen = true;
  root = document.body.appendChild(document.createElement("div"));
  page = null;
  call.mockReset().mockImplementation(async (name: string, params: Record<string, string>) => {
    switch (name) {
      case "doc.list":
        return ok({ documents: listed, page: { offset: 0, limit: 100, total: listed.length } });
      case "doc.show":
        return ok({ document: { document_id: DOC }, notes });
      case "doc.provenance":
        return ok({ document_id: DOC, provenance: [], page: { offset: 0, limit: 20, total: 0 } });
      case "note.history": {
        const key = params.note!.replace("note-", "");
        return ok({ project_id: "project", note_id: params.note, versions: [
          { note_id: params.note, version_id: `version-${key}`, document_id: DOC, content_sha256: "", created_hlc: { wall_ms: 1, counter: 0 }, state: "current" },
        ] });
      }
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
});
