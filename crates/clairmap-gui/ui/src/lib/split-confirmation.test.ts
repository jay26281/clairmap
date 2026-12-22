// REQ: ERS-005
// 拒绝后的确认只适用于用户刚刚核对的请求。
import { afterEach, describe, expect, it, vi } from "vitest";

import type { QaAbout } from "./qa";

const splitError = {
  code: "ENTITY_ID_SPLIT",
  message: "编号涉及拆分",
  advice: {
    code: "entity.split_reassigned_id",
    message: "确认当前一方",
    params: { can_confirm_current: true, successor_entity_ids: ["ent_0123456789abcdef0123456789abcdef"],
      current_confirmation: "A".repeat(75), current_confirmation_deadline_ms: 300_000 },
  },
};
const rejected = { ok: false, error: splitError, notices: [], suggestions: [] };
const sent = vi.hoisted(() => vi.fn());
vi.mock("./state.svelte", () => ({
  app: { currentId: "project" },
  available: () => true,
  availableAll: () => true,
  call: async () => ({ ok: true, notices: [], suggestions: [] }),
  hasProjectOutput: () => true,
  projectArchived: () => false,
  withStreamNotices: (request: Promise<unknown>) => request,
  cancelCall: vi.fn(),
  navigate: vi.fn(),
  pushNotice: vi.fn(),
  setInspectorOpen: vi.fn(),
  withProject: (params: object) => ({ ...params, project: "project" }),
}));

vi.mock("@tauri-apps/api/core", () => ({
  Channel: class { onmessage?: (event: unknown) => void },
  invoke: (entry: string, { name, params, stream, token }: {
    name: string; params: object; stream: { onmessage: (event: unknown) => void }; token: string;
  }) => {
    expect(entry).toBe("run_command");
    return sent(name, params, stream.onmessage, token);
  },
}));
const { canRetryCurrent, invalidateCurrentRetry, qa, registerQaDisplay } = await import("./qa-state.svelte");
const { sendWithDisplayedTarget } = await import("./qa-send");

describe("ERS-005 问答确认", () => {
  const about: QaAbout = { type: "entity", id: "X" };
  const owner = Symbol("composer");
  const routing = { expectedModel: { config_id: "external-id", base_url: "https://fixture.invalid", use_default: false }, refreshTarget: async () => {}, clearDraft: () => {} };
  const original = { owner, question: "原题", config: "external", selection: "external-id", about, ...routing };
  let unregister: (() => void) | undefined;
  afterEach(() => unregister?.());
  function display(composer: Omit<typeof original, "about"> & { about?: QaAbout }) {
    unregister?.();
    unregister = registerQaDisplay(owner, () => composer);
  }
  // 这个调用模拟编辑后仍收到的旧按钮点击，验证状态层也会重新核对输入。

  it.each([
    ["只改模型", { ...original, config: "local", selection: "local-id" }],
    ["只改题目", { ...original, question: "新题" }],
    ["只清实体", { owner, question: original.question, config: original.config, selection: original.selection, ...routing }],
  ])("%s后不能确认旧问答", async (_name, edited) => {
    sent.mockReset().mockResolvedValue(rejected);
    qa.project = "project";
    qa.current = "conversation";
    display(original);
    await sendWithDisplayedTarget(owner, { kind: "ask" });
    expect(qa.requestFailure?.retry).toBeDefined();
    expect(canRetryCurrent(edited)).toBe(false);
    display(edited);
    expect(await sendWithDisplayedTarget(owner, { kind: "confirm" })).toBe(false);
    expect(sent).toHaveBeenCalledTimes(1);

    await sendWithDisplayedTarget(owner, { kind: "ask" });
    expect(sent).toHaveBeenLastCalledWith("qa.ask", {
      project: "project", conversation_id: "conversation",
      question: edited.question, config: edited.config, expected_model: routing.expectedModel,
      ...("about" in edited ? { about: edited.about } : {}),
    }, expect.any(Function), expect.any(String));
  });

  it("题目、模型和实体一致时可以显式确认", async () => {
    const freshCredential = "B".repeat(75);
    sent.mockReset().mockResolvedValueOnce(rejected).mockResolvedValueOnce({
      ...rejected,
      error: { ...splitError, advice: {
        ...splitError.advice, params: { ...splitError.advice.params, current_confirmation: freshCredential },
      } },
    });
    qa.project = "project";
    qa.current = "conversation";
    display(original);
    await sendWithDisplayedTarget(owner, { kind: "ask" });
    expect(canRetryCurrent(original)).toBe(true);
    expect(await sendWithDisplayedTarget(owner, { kind: "confirm" })).toBe(true);
    expect(sent).toHaveBeenLastCalledWith("qa.ask", {
      project: "project", conversation_id: "conversation", question: original.question,
      config: original.config, about, expected_model: routing.expectedModel, current: true, current_confirmation: "A".repeat(75),
    }, expect.any(Function), expect.any(String));
    expect(qa.requestFailure?.retry?.credential).toBe(freshCredential);
    expect(qa.requestFailure?.retry?.request).not.toHaveProperty("current_confirmation");
  });

  it("发送意图不能替换标记里的目标，销毁显示后也不能发送", async () => {
    sent.mockReset().mockResolvedValue(rejected);
    qa.project = "project";
    qa.current = "conversation";
    const intent = { kind: "ask" as const, expected_model: { ...routing.expectedModel, config_id: "other" } };
    display(original);
    await sendWithDisplayedTarget(owner, intent);
    expect(sent.mock.lastCall?.[1]?.expected_model).toEqual(routing.expectedModel);
    unregister?.();
    expect(await sendWithDisplayedTarget(owner, intent)).toBe(false);
    expect(sent).toHaveBeenCalledTimes(1);
  });

  it("等待回包期间编辑过时，旧回包不恢复输入或确认", async () => {
    let finish!: (reply: typeof rejected) => void;
    sent.mockReset().mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    display(original);
    const request = sendWithDisplayedTarget(owner, { kind: "ask" });
    invalidateCurrentRetry(owner);
    finish(rejected);
    await request;
    expect(qa.restore).toBeNull();
    expect(qa.requestFailure?.retry).toBeUndefined();
  });
});
