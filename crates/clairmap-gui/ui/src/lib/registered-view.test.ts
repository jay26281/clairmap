// 留着没重新解析的名单（registeredView）：后台推进的结果只说自己弄没了哪几个，不能把还没确认的几份冲掉。
// REQ: EXT-010, PLT-019
import { beforeEach, expect, test, vi } from "vitest";
import type { RegisteredLoss } from "./registered";

let data: unknown = null;
vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: () => Promise.resolve({ ok: true, data, notices: [], suggestions: [] }),
}));

const state = await import("./state.svelte");

const impact = (id: string) => ({ entity_id: id, state: "confirmed", impact: "retired" as const, documents: ["doc_1"] });
const held = (...documents: string[]) => ({
  reason: "registered_entities" as const,
  documents: documents.length,
  entities: documents.length,
  items: documents.map((id) => ({ document_id: id, confirmation: `code_${id}`, entities: [impact(`ent_${id}`)] })),
});
const reply = (loss: Partial<RegisteredLoss>): void => {
  data = { registered_loss: { total: 0, entities: [], ...loss } };
};
const listed = (): string[] => state.registeredView.loss?.held?.items.map((item) => item.document_id) ?? [];

beforeEach(() => {
  state.registeredView.loss = null;
  state.registeredView.seen = false;
  state.app.overlay = null;
});

test("后台弄没了几个之后，还没确认的几份仍在名单里，看过没看过都一样", async () => {
  for (const seen of [false, true]) {
    reply({ held: held("doc_1", "doc_2") });
    await state.call("parse.run", { ocr_pending: true });
    expect(state.app.overlay).toBe("registered");
    state.registeredView.seen = seen;
    reply({ total: 1, entities: [impact("ent_9")] });
    await state.callBackground("pipeline.run", {});
    expect(listed()).toEqual(["doc_1", "doc_2"]);
    expect(state.registeredView.loss?.total).toBe(1);
  }
});

test("单份被拒只换它自己那一份；只列名单的查询不弹窗也不改名单", async () => {
  reply({ held: held("doc_1", "doc_2") });
  await state.call("parse.run", { ocr_pending: true });
  reply({ held: held("doc_2") });
  await state.call("doc.reparse", { document: "doc_2" });
  expect(listed()).toEqual(["doc_1", "doc_2"]);
  state.closeOverlay();
  reply({ held: held("doc_7") });
  await state.call("doc.reparse", { document: "doc_7", list_registered: true });
  expect(state.app.overlay).toBeNull();
  expect(listed()).toEqual(["doc_1", "doc_2"]);
});

test("两份分别要求确认，随后后台发回回执，两份自己的代号都在", async () => {
  for (const document of ["doc_1", "doc_2"]) {
    reply({ held: held(document) });
    await state.call("doc.reparse", { document, until: "none" });
  }
  reply({ selections: [{ mention_id: "men_3", document_id: "doc_3" }] });
  await state.callBackground("pipeline.run", {});
  expect(state.registeredView.loss?.held?.items.map((item) => [item.document_id, item.confirmation]))
    .toEqual([["doc_1", "code_doc_1"], ["doc_2", "code_doc_2"]]);
  expect(state.registeredView.loss?.held?.confirmation).toBeUndefined();
  expect(state.registeredView.loss?.selections).toHaveLength(1);
});
