import { expect, test, vi } from "vitest";
import type { QaAskParams } from "./qa";
import { sendWithDisplayedTarget } from "./qa-send";

const { invoke, runDisplayedQaRequest } = vi.hoisted(() => ({
  invoke: vi.fn(), runDisplayedQaRequest: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: class {} }));
vi.mock("./qa-state.svelte", () => ({ runDisplayedQaRequest }));
vi.mock("./state.svelte", () => ({
  withProject: (params: object) => params,
  withStreamNotices: (execute: () => Promise<unknown>) => execute(),
}));

const request: QaAskParams = {
  conversation_id: "fixture", question: "夹具问题",
  expected_model: { config_id: "fixture", base_url: "https://fixture.invalid", use_default: false },
};

// REQ: LLM-002
test.each([false, true])("一次显示校验结束后不能再使用发送回调（已发送 %s）", async (sent) => {
  invoke.mockReset().mockResolvedValue({ ok: true, notices: [], suggestions: [] });
  runDisplayedQaRequest.mockReset().mockImplementation(async (_owner, _intent, dispatch) => {
    if (sent) await dispatch(request, () => {}, "fixture");
    return sent;
  });
  await expect(sendWithDisplayedTarget(Symbol(), { kind: "ask" })).resolves.toBe(sent);
  const dispatch = runDisplayedQaRequest.mock.lastCall![2];
  await expect(dispatch(request, () => {}, "fixture")).resolves.toMatchObject({
    ok: false, error: { code: "CONFLICT" },
  });
  expect(invoke).toHaveBeenCalledTimes(sent ? 1 : 0);
});
