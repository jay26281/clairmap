// 问答的发送出口。动作来自调用方，题目与目标由显示它们的组件提供。
import { Channel, invoke } from "@tauri-apps/api/core";
import type { Outcome } from "./ipc";
import type { QaAskParams, QaStreamEvent, QaTerminal, QaTurn } from "./qa";
import { runDisplayedQaRequest } from "./qa-state.svelte";
import { withProject, withStreamNotices } from "./state.svelte";

function dispatch(params: QaAskParams, onEvent: (event: QaStreamEvent) => void, token: string) {
  // 事件只回送给发起调用的主窗口，终态以命令结果为准（ADR-0050 第 2 节）。
  const stream = new Channel<QaStreamEvent>();
  stream.onmessage = onEvent;
  return withStreamNotices(() => invoke<Outcome<QaTurn | QaTerminal>>("run_command", {
    name: "qa.ask", params: withProject(params), token, stream,
  }));
}

export function sendWithDisplayedTarget(owner: symbol, intent: Parameters<typeof runDisplayedQaRequest>[1]): Promise<boolean> {
  return runDisplayedQaRequest(owner, intent, dispatch);
}
