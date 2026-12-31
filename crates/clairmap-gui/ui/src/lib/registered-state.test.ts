// 重新解析的回执按核心真给的形状走一遍：空的字段核心不输出（没有人失效时没有 `entities`）。
// 先“都还在”，再弹名单，再真有人失效，三样都要显示；显示出错时，命令照样算做完，也要说一声。
// REQ: EXT-010、NTE-003、PLT-019
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ProjectSummary } from "./commands";
import { lossOf } from "./registered";

const project: ProjectSummary = {
  id: "p-a",
  short_name: "甲",
  company_name: "甲有限公司",
  project_name: "渗透测试",
  status: "active",
  is_default: false,
  current: true,
};
const manifest = ["doc.reparse", "pipeline.run", "pipeline.status", "project.list"].map((name) => ({
  name,
  effect: name === "doc.reparse" ? "write" : "read_only",
  scope: "project",
  password_input: false,
}));

/** 下一条命令带回的数据。 */
let next: { ok: boolean; data: unknown } = { ok: true, data: null };

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  cancelCommand: () => Promise.resolve(true),
  commandManifest: () => Promise.resolve(manifest),
  displayRules: () => Promise.resolve({ names: [[0, 31]], content: [[0, 8]] }),
}));
vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string) =>
    Promise.resolve({
      notices: [],
      suggestions: [],
      ...(name === "project.list" ? { ok: true, data: { projects: [project], current_id: project.id } } : next),
    }),
}));

const state = await import("./state.svelte");

const kept = { ok: true, data: { registered_loss: { total: 0, kept: 2, project: project.id } } };
const held = {
  ok: false,
  data: {
    registered_loss: {
      total: 0,
      project: project.id,
      held: {
        reason: "registered_entities",
        documents: 1,
        entities: 1,
        possible: 1,
        confirmation: "0123456789abcdef",
        items: [{ document_id: "doc_1", name: "一.txt", confirmation: "0123456789abcdef", entities: [{ entity_id: "ent_1", name: "林知遥", state: "confirmed", impact: "possible", documents: ["doc_1"] }] }],
      },
    },
  },
};
const lost = {
  ok: true,
  data: {
    caught_up: true,
    segments: [],
    registered_loss: {
      total: 3,
      project: project.id,
      entities: ["ent_1", "ent_2", "ent_3"].map((entity_id) => ({ entity_id, name: "沈雨浦", state: "confirmed", impact: "retired", documents: ["doc_2"], next: [{ action: "find", document_id: "doc_2" }] })),
    },
  },
};
const notices = (text: string) => state.app.notices.filter((notice) => notice.text.includes(text));

describe("重新解析的回执", () => {
  beforeEach(async () => {
    next = { ok: true, data: null };
    await state.start();
    state.app.currentId = project.id;
    state.app.notices = [];
    state.app.overlay = null;
    state.registeredView.loss = null;
    state.registeredView.projectId = null;
    state.registeredView.seen = false;
  });

  it("先是都还在，再点一次照样弹名单，按钮不会一直灰着", async () => {
    next = kept;
    await state.call("doc.reparse", { document: "doc_1" });
    expect(notices("名单上的 2 个都还在")).toHaveLength(1);
    next = held;
    await state.call("doc.reparse", { document: "doc_1" });
    expect(state.app.overlay).toBe("registered");
    expect(state.registeredView.loss?.held?.items[0]?.entities[0]?.name).toBe("林知遥");
    expect(state.foregroundBusy()).toBe(false);
  });

  it("从读法更新名单逐份确认后返回原名单和后台任务面板", async () => {
    state.openOverlay("activity");
    state.openOverlay("reading-updates");
    next = held;
    await state.call("doc.reparse", { document: "doc_1", until: "none" });
    expect(state.app.overlay).toBe("registered");
    expect(state.readingUpdatesOpen()).toBe(true);
    state.closeOverlay();
    expect(state.app.overlay).toBe("reading-updates");
    state.closeOverlay();
    expect(state.app.overlay).toBe("activity");
  });

  it("先是都还在，后台推进时另一份真有人失效：要提示，点开列得出是谁", async () => {
    next = kept;
    await state.call("doc.reparse", { document: "doc_1" });
    next = lost;
    await state.callBackground("pipeline.run", {});
    expect(notices("有 3 个人工处理过的实体")).toHaveLength(1);
    expect(state.registeredView.loss?.total).toBe(3);
    expect(state.registeredView.loss?.entities.map((impact) => impact.entity_id)).toEqual(["ent_1", "ent_2", "ent_3"]);
    // 反过来：失效的还没看，又来一次都还在，前面的不丢。
    next = kept;
    await state.callBackground("pipeline.run", {});
    expect(state.registeredView.loss?.entities).toHaveLength(3);
  });

  it("后台连着几轮都还在：提示只留一条，过一会儿自己消失", async () => {
    vi.useFakeTimers();
    try {
      next = kept;
      for (let round = 0; round < 3; round += 1) {
        await state.callBackground("pipeline.run", {});
        await vi.advanceTimersByTimeAsync(1_000);
      }
      expect(notices("名单上的 2 个都还在")).toHaveLength(1);
      await vi.advanceTimersByTimeAsync(10_000);
      expect(notices("名单上的 2 个都还在")).toHaveLength(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("核心提示显示时出错，失效的回执照样显示", async () => {
    next = { ...lost, notices: null } as typeof next;
    await state.callBackground("pipeline.run", {});
    expect(notices("没能显示出来")).toHaveLength(1);
    expect(notices("有 3 个人工处理过的实体")).toHaveLength(1);
    expect(state.registeredView.loss?.entities).toHaveLength(3);
  });

  it("显示结果时出错：命令照样算做完，结果照样交回，并且说一声", async () => {
    const broken = {
      get registered_loss(): never {
        throw new TypeError("坏的回执");
      },
    };
    next = { ok: true, data: broken };
    const outcome = await state.call("doc.reparse", { document: "doc_1" });
    expect(outcome.ok).toBe(true);
    expect(state.foregroundBusy()).toBe(false);
    expect(notices("没能显示出来")).toHaveLength(1);
    // 后台每几秒一次：同样的只留一条。
    await state.callBackground("pipeline.run", {});
    await state.callBackground("pipeline.run", {});
    expect(notices("没能显示出来").length).toBeLessThanOrEqual(2);
  });

  it("只有候选选定失效也通知，两次后台回执合并后仍可点开", async () => {
    for (const mention_id of ["men_1", "men_2"]) {
      next = { ok: true, data: { registered_loss: { total: 0, selections: [{ mention_id, document_id: "doc_1" }] } } };
      await state.callBackground("pipeline.run", {});
    }
    expect(lossOf({ registered_loss: state.registeredView.loss })?.selections?.map((item) => item.mention_id)).toEqual(["men_1", "men_2"]);
    const alert = notices("2 处候选选定失效");
    expect(alert).toHaveLength(1);
    const action = alert[0]?.action;
    if (action && "run" in action) action.run();
    expect(state.app.overlay).toBe("registered");
  });
});
