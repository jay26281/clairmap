// REQ: ERS-005
// 拒绝后的确认只适用于用户刚刚核对的请求。
import { describe, expect, it, vi } from "vitest";

import type { QaAbout } from "./qa";

const splitError = {
  code: "ENTITY_ID_SPLIT",
  message: "编号涉及拆分",
  advice: {
    code: "entity.split_reassigned_id",
    message: "确认当前一方",
    params: { can_confirm_current: true, successor_entity_ids: ["ent_0123456789abcdef0123456789abcdef"],
      current_confirmation: "A".repeat(75) },
  },
};
const rejected = { ok: false, error: splitError, notices: [], suggestions: [] };
const sent = vi.hoisted(() => vi.fn());
vi.mock("./state.svelte", () => ({
  app: { currentId: "project" },
  available: () => true,
  availableAll: () => true,
  call: async () => ({ ok: true, notices: [], suggestions: [] }),
  callStreaming: (name: string, params: object) => sent(name, params),
  cancelCall: vi.fn(),
  navigate: vi.fn(),
  pushNotice: vi.fn(),
  setInspectorOpen: vi.fn(),
  withProject: (params: object) => ({ ...params, project: "project" }),
}));

const { ask, canRetryCurrent, invalidateCurrentRetry, qa, retryCurrent: confirm } = await import("./qa-state.svelte");

describe("ERS-005 问答确认", () => {
  const about: QaAbout = { type: "entity", id: "X" };
  const owner = Symbol("composer");
  const routing = { expectedModel: { config_id: "external-id", base_url: "https://fixture.invalid", use_default: false }, refreshTarget: async () => {} };
  const original = { owner, question: "原题", config: "external", selection: "external-id", about, ...routing };
  // 这个调用模拟编辑后仍收到的旧按钮点击，验证状态层也会重新核对输入。

  it.each([
    ["只改模型", { ...original, config: "local", selection: "local-id" }],
    ["只改题目", { ...original, question: "新题" }],
    ["只清实体", { owner, question: original.question, config: original.config, selection: original.selection, ...routing }],
  ])("%s后不能确认旧问答", async (_name, edited) => {
    sent.mockReset().mockResolvedValue(rejected);
    qa.project = "project";
    qa.current = "conversation";
    await ask(original.question, original);
    expect(qa.currentRetry).not.toBeNull();
    expect(canRetryCurrent(edited)).toBe(false);
    expect(await confirm(edited)).toBe(false);
    expect(sent).toHaveBeenCalledTimes(1);

    await ask(edited.question, edited);
    expect(sent).toHaveBeenLastCalledWith("qa.ask", {
      project: "project", conversation_id: "conversation",
      question: edited.question, config: edited.config, expected_model: routing.expectedModel,
      ...("about" in edited ? { about: edited.about } : {}),
    });
  });

  it("题目、模型和实体一致时可以显式确认", async () => {
    sent.mockReset().mockResolvedValue(rejected);
    qa.project = "project";
    qa.current = "conversation";
    await ask(original.question, original);
    expect(canRetryCurrent(original)).toBe(true);
    expect(await confirm(original)).toBe(true);
    expect(sent).toHaveBeenLastCalledWith("qa.ask", {
      project: "project", conversation_id: "conversation", question: original.question,
      config: original.config, about, expected_model: routing.expectedModel, current: true, current_confirmation: "A".repeat(75),
    });
  });

  it("等待回包期间编辑过时，旧回包不恢复输入或确认", async () => {
    let finish!: (reply: typeof rejected) => void;
    sent.mockReset().mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    const request = ask(original.question, original);
    invalidateCurrentRetry(owner);
    finish(rejected);
    await request;
    expect(qa.restore).toBeNull();
    expect(qa.currentRetry).toBeNull();
  });
});
