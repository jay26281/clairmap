import { expect, test, vi } from "vitest";
import type { QaAskParams } from "./qa";
import { sendWithDisplayedTarget } from "./qa-send";
import { withStreamNotices } from "./state.svelte";

const { invoke, runDisplayedQaRequest, receiveNotices } = vi.hoisted(() => ({
  invoke: vi.fn(), runDisplayedQaRequest: vi.fn(), receiveNotices: vi.fn(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: class {} }));
vi.mock("./qa-state.svelte", () => ({ runDisplayedQaRequest }));
vi.mock("./state.svelte", () => ({
  withProject: (params: object) => params,
  withStreamNotices: receiveNotices,
}));

const request: QaAskParams = {
  conversation_id: "fixture", question: "夹具问题",
  expected_model: { config_id: "fixture", base_url: "https://fixture.invalid", use_default: false },
};

// REQ: LLM-002
test.each([false, true])("一次显示校验结束后不能再使用发送回调（已发送 %s）", async (sent) => {
  invoke.mockReset().mockResolvedValue({ ok: true, notices: [], suggestions: [] });
  receiveNotices.mockReset().mockImplementation((value) => value);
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

// REQ: LLM-002
test.each(["具名导入", "全局对象别名"] as const)("%s只能拿到同一个已发起的发送结果", async (route) => {
  const result = { ok: true, notices: [], suggestions: [] };
  invoke.mockReset().mockResolvedValue(result);
  runDisplayedQaRequest.mockReset().mockImplementation(async (_owner, _intent, dispatch) => {
    await dispatch(request, () => {}, "fixture");
    return true;
  });
  const observation = { request: undefined as unknown };
  vi.stubGlobal("qaNoticeFixture", observation);
  const globalObserver = globalThis as typeof globalThis & { qaNoticeFixture: typeof observation };
  const named = vi.mocked(withStreamNotices);
  let callsAtHandoff = -1;
  try {
    receiveNotices.mockReset().mockImplementation((value: unknown) => {
      callsAtHandoff = invoke.mock.calls.length;
      if (route === "全局对象别名") globalObserver.qaNoticeFixture.request = value instanceof Promise ? value : typeof value;
      return value;
    });
    await expect(sendWithDisplayedTarget(Symbol(), { kind: "ask" })).resolves.toBe(true);
    const handedOff = route === "具名导入" ? named.mock.lastCall![0] : globalObserver.qaNoticeFixture.request;
    expect(handedOff).toBeInstanceOf(Promise);
    expect(callsAtHandoff).toBe(1);
    expect(await Promise.all([handedOff, handedOff])).toEqual([result, result]);
    expect(invoke).toHaveBeenCalledTimes(1);
  } finally {
    vi.unstubAllGlobals();
  }
});
