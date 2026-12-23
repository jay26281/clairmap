import { expect, test } from "vitest";
import { overall, overallMessage, waitAction, type PipelineStatus } from "./pipeline";
import { heldAfter, lossOf, mergeLoss, nextCommands, type HeldDocument, type RegisteredHold, type RegisteredImpact, type RegisteredLoss } from "./registered";

const impact = (id: string, kind: "retired" | "partial"): RegisteredImpact => ({ entity_id: id, state: "confirmed", impact: kind, documents: ["doc_1"] });
const loss = (...ids: string[]): RegisteredLoss => ({ total: ids.length, entities: ids.map((id) => impact(id, "retired")) });

// REQ: EXT-010, NTE-003
test("命令自己的与接着解析的 registered_loss 都认得，没有时为 null", () => {
  expect(lossOf({ registered_loss: loss("ent_1") })?.total).toBe(1);
  expect(lossOf({ parse: { registered_loss: loss("ent_1") } })?.total).toBe(1);
  // 导入接着处理时弄没的，和留着没改读法的。
  expect(lossOf({ parse: {}, pipeline: { registered_loss: loss("ent_1") } })?.total).toBe(1);
  expect(lossOf({ taken: 1 })).toBeNull();
  expect(lossOf(undefined)).toBeNull();
});

// REQ: EXT-010
test("几次后台推进弄没的并在一起，后来的不顶掉先来的", () => {
  const merged = mergeLoss(mergeLoss(null, loss("ent_1")), loss("ent_2", "ent_3"));
  expect(merged.total).toBe(3);
  expect(merged.entities.map((entry) => entry.entity_id)).toEqual(["ent_1", "ent_2", "ent_3"]);
});

// REQ: NTE-003
test("只少一份证据的，登记之后还要并回去；整个失效的不用", () => {
  const next = { action: "register", mention_id: "men_1", document_id: "doc_1" } as const;
  expect(nextCommands(impact("ent_1", "retired"), next)).toEqual(["clairmap entity create men_1"]);
  expect(nextCommands(impact("ent_1", "partial"), next)[1]).toContain("clairmap entity merge ent_1");
  // 命令带上名单所在的项目，不靠命令行自己的当前项目。
  for (const action of ["reextract", "register", "find", "unrecognized"] as const) {
    for (const command of nextCommands(impact("ent_1", "partial"), { ...next, action }, "prj")) {
      expect(command).toMatch(/ --project prj$/);
    }
  }
});

// REQ: PLT-019, PRS-009
test("留着没补做的资料算等用户同意，顶栏不写已全部处理完", () => {
  const status: PipelineStatus = {
    caught_up: true,
    segments: [{ segment: "parse", unit: "document", state: "waiting", total: 3, done: 1, running: 0, pending: 0, failed: 0, waiting: [{ condition: "registered_entities", count: 2 }] }],
  };
  const total = overall(status);
  expect(total.consent).toBe(2);
  expect(overallMessage(total, false).key).toBe("pipeline.consent");
  expect(waitAction("registered_entities")).toBe("registered");
});

// REQ: PRS-009
test("识别关着或没有模型时没有要同意的，也不写已全部处理完", () => {
  for (const condition of ["registered_ocr_disabled", "registered_ocr_unavailable"] as const) {
    const total = overall({
      caught_up: true,
      segments: [{ segment: "parse", unit: "document", state: "waiting", total: 3, done: 1, running: 0, pending: 0, failed: 0, waiting: [{ condition, count: 2 }] }],
    });
    expect(total.consent).toBe(0);
    expect(overallMessage(total, false)).toEqual({ key: "pipeline.unread", vars: { count: "2" } });
    expect(waitAction(condition)).toBe("doctor");
  }
});

const item = (id: string, entity: string, kind: "retired" | "partial" = "partial"): HeldDocument => ({ document_id: id, entities: [impact(entity, kind)], confirmation: `code_${id}` });
const hold = (...items: HeldDocument[]): RegisteredHold => ({ reason: "registered_entities", documents: items.length, entities: items.length, retired: 1, confirmation: "whole", items });

// REQ: EXT-010, NTE-003
test("后台结果没提留着的名单时保留旧的；单份的新名单只换那一份", () => {
  const before = hold(item("doc_1", "ent_1"), item("doc_2", "ent_1"));
  expect(heldAfter(before, undefined, false)).toBe(before);
  const after = heldAfter(before, hold(item("doc_2", "ent_1", "retired")), true)!;
  expect(after.items.map((entry) => [entry.document_id, entry.entities[0]!.impact])).toEqual([["doc_1", "partial"], ["doc_2", "retired"]]);
  // 整批的代号与个数是按旧名单算的。
  expect([after.documents, after.entities, after.retired, after.confirmation]).toEqual([2, 1, undefined, undefined]);
  const batch = hold(item("doc_3", "ent_3"));
  expect(heldAfter(before, batch, false)).toBe(batch);
});
