import { describe, expect, it } from "vitest";

import { actionLabel, canConfirmCurrent, presentAdvice, presentNotice } from "./notices";

describe("core advice", () => {
  it("升级一次性通知显示停用条数，词表页提供撤回与当前重抽状态", () => {
    // REQ: LLM-006
    const notice = presentAdvice({
      code: "MODEL_DICTIONARY_UPGRADE_STOPPED",
      message: "升级停用了 1 条词条。运行 clairmap llm dictionary-undo-upgrade --project fixture。运行 extract run --stale。",
      params: { project: "fixture", stopped: 1 },
    });
    expect(notice).toMatchObject({ text: "升级停用了 1 条词条。可在模型词表查看详情。", sticky: false });
  });

  it("graph advice becomes one transient notice with a Chinese button, keyed by family", () => {
    const pending = presentAdvice({
      code: "graph.republish_stale",
      message: "图谱投影：本次发布 0，失败 0，待处理 1。图谱尚未完整，可以继续发布。",
      params: { project: "prj_1", published: 0, failed: 0, pending: 1 },
    });
    expect(pending).toMatchObject({ key: "graph", sticky: false, action: { kind: "extract", stale: false } });
    expect(pending.text).not.toContain("clairmap");
    expect(actionLabel(pending.action!)).toBe("notice.extract");
    const done = presentAdvice({ code: "graph.projection_updated", message: "图谱投影：本次发布 3，失败 0，待处理 0。" });
    expect(done).toMatchObject({ key: "graph", sticky: false });
    expect(done.action).toBeUndefined();
    expect(presentAdvice({ code: "graph.backfill", message: "首次发布需要对整个项目重新抽取。" }).action).toEqual({ kind: "backfill" });
  });

  it("graph failures open the failure list instead of teaching the CLI", () => {
    const failed = presentAdvice({
      code: "graph.projection_failed",
      message: "图谱投影：本次发布 0，失败 2，待处理 0。图谱有资料处理失败，可用 pipeline failures --segment graph 查看原因。",
      params: { project: "prj_1", published: 0, failed: 2 },
    });
    expect(failed).toMatchObject({ key: "graph", sticky: true, action: { kind: "graph_failures" } });
    expect(failed.text).toBe("图谱投影：本次发布 0，失败 2，待处理 0。图谱有资料处理失败。");
    expect(actionLabel(failed.action!)).toBe("graph.failed.open");
    const detail = presentAdvice({
      code: "graph.projection_failed",
      message: "图谱有资料处理失败，暂不能确定条目是否存在。可用 pipeline failures --segment graph 查看原因。",
    });
    expect(detail.text).toBe("图谱有资料处理失败，暂不能确定条目是否存在。");
  });

  it("model advice points at the config it names", () => {
    const test = presentAdvice({ code: "llm.test_needed", message: "还没有档位。", params: { config: "team" } });
    expect(test.action).toEqual({ kind: "test", config: "team", quick: false });
    expect(actionLabel(test.action!)).toBe("llm.warn.go.test");
    expect(presentAdvice({ code: "llm.test_quick", message: "先测连通。", params: { config: "team" } }).action).toEqual({
      kind: "test",
      config: "team",
      quick: true,
    });
    expect(presentAdvice({ code: "llm.provide_key", message: "需要 Key。" }).action).toEqual({ kind: "models", config: undefined });
  });

  it("ERS-005 keeps split notices separate by project and requested ID", () => {
    const advice = (project: string, requested_entity_id: string) => ({
      code: "entity.split_reassigned_id",
      message: `${requested_entity_id} 的去向无法确认`,
      params: { project, requested_entity_id },
    });
    const first = presentAdvice(advice("project-1", "X"));
    const second = presentAdvice(advice("project-1", "Y"));
    const third = presentAdvice(advice("project-2", "X"));
    expect(new Set([first.key, second.key, third.key]).size).toBe(3);
    expect(presentAdvice(advice("project-1", "X")).key).toBe(first.key);
  });

  it.each([
    "编号 ent_1 涉及拆分，去向无法确认，请按 entity show 的提示选。",
    "编号 ent_1 涉及拆分，这个编号已经没有有效证据，请到实体清单里按名称找；找不到，用 entity show 看这个编号怎么找回。",
  ])("ERS-005 桌面拆分提示保留具体编号的找回命令", (message) => {
    const notice = presentAdvice({ code: "entity.split_reassigned_id", message, params: { requested_entity_id: "ent_1", project: "prj_1" } });
    expect(notice.text).toContain("在实体清单里按名称查找；找不到的，用命令行 clairmap entity show ent_1 --project prj_1 看");
  });

  it("ERS-005 资料注销后仍给出再拆的命令", () => {
    const message = "留下的支持现在归 ent_2，若和另一方合在了一起，可在那个编号上再拆一次：clairmap entity split ent_2 --mention <提及 ID>（多条就重复 --mention）。再拆后请改用新拆出的编号。";
    expect(presentAdvice({ code: "entity.split_reassigned_id", message, params: { project: "prj_1" } }).text)
      .toContain("clairmap entity split ent_2 --mention <提及 ID> --project prj_1");
  });

  it("ERS-005 旧编号没有恢复途径时只让用户按名称找", () => {
    const message = "编号 ent_1 涉及拆分，这个编号已经没有有效证据，请到实体清单里按名称找。";
    expect(presentAdvice({ code: "entity.split_reassigned_id", message, params: { requested_entity_id: "ent_1" } }).text)
      .toBe("编号 ent_1 涉及拆分，这个编号已经没有有效证据，请在实体清单里按名称查找。");
  });

  it("ERS-005 offers current-side retry only when core allows it", () => {
    const advice = { code: "entity.split_reassigned_id", message: "核对当前一方", params: {} };
    const error = { code: "ENTITY_ID_SPLIT", message: advice.message, advice };
    expect(canConfirmCurrent(error)).toBe(false);
    expect(canConfirmCurrent({ ...error, advice: { ...advice, params: { can_confirm_current: true } } })).toBe(true);
  });

  it("unknown codes show the core's message, and plain notices stay until dismissed", () => {
    expect(presentAdvice({ code: "future.thing", message: "以后的提示。" })).toEqual({ key: "future.thing", text: "以后的提示。", sticky: true });
    expect(presentNotice("主密钥在 X，请备份。")).toEqual({ text: "主密钥在 X，请备份。", sticky: true });
  });
});
