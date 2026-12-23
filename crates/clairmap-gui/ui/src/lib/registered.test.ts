import { expect, test } from "vitest";
import { overall, overallMessage, waitAction, type PipelineStatus } from "./pipeline";
import { lossOf, mergeLoss, nextCommands, type RegisteredImpact, type RegisteredLoss } from "./registered";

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
