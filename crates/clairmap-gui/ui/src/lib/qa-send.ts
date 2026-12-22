// 问答的发送出口。动作来自调用方，题目与目标由显示它们的组件提供。
import { Channel, invoke } from "@tauri-apps/api/core";
import type { Outcome } from "./ipc";
import type { QaAskParams, QaStreamEvent, QaTerminal, QaTurn } from "./qa";
import { runDisplayedQaRequest } from "./qa-state.svelte";
import { withProject, withStreamNotices } from "./state.svelte";

async function startQuestion(params: QaAskParams, onEvent: (event: QaStreamEvent) => void, token: string) {
  // 事件只回送给发起调用的主窗口，终态以命令结果为准（ADR-0050 第 2 节）。
  const stream = new Channel<QaStreamEvent>();
  stream.onmessage = onEvent;
  return invoke<Outcome<QaTurn | QaTerminal>>("run_command", {
    name: "qa.ask", params: withProject(params), token, stream,
  });
}

export async function sendWithDisplayedTarget(owner: symbol, intent: Parameters<typeof runDisplayedQaRequest>[1]): Promise<boolean> {
  // 此回调只属于当次显示核对，开始发送或退出后都作废。
  let canDispatch = true;
  try {
    return await runDisplayedQaRequest(owner, intent, (params, onEvent, token) => {
      if (!canDispatch) {
        return Promise.resolve({
          ok: false, error: { code: "CONFLICT", message: "这次问答发送已结束，请重新核对去向。" }, notices: [], suggestions: [],
        });
      }
      canDispatch = false;
      const request = startQuestion(params, onEvent, token);
      return withStreamNotices(request);
    });
  } finally {
    canDispatch = false;
  }
}
