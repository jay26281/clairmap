// 问答的发送出口。动作来自调用方，题目与目标由显示它们的组件提供。
import { streamCommand } from "./ipc";
import type { QaAskParams, QaStreamEvent, QaTerminal, QaTurn } from "./qa";
import { runDisplayedQaRequest } from "./qa-state.svelte";
import { withProject, withStreamNotices } from "./state.svelte";

function dispatch(params: QaAskParams, onEvent: (event: QaStreamEvent) => void, token: string) {
  return withStreamNotices(() => streamCommand<QaTurn | QaTerminal, QaStreamEvent>(
    "qa.ask", withProject(params), onEvent, token,
  ));
}

export function sendWithDisplayedTarget(owner: symbol, intent: Parameters<typeof runDisplayedQaRequest>[1]): Promise<boolean> {
  return runDisplayedQaRequest(owner, intent, dispatch);
}
