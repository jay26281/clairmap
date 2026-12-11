// 问答的数据来源：核心来源的参数形状（项目作用域、只经 run_command），模拟来源按契约发流事件、能停、能失败、引用会失效。

import { describe, expect, it } from "vitest";

import type { Outcome } from "./ipc";
import { applyEvent, isTurn, liveTurn, type QaStreamEvent, type QaTurn } from "./qa";
import { coreSource, mockSource, QA_COMMANDS } from "./qa-source";

function source() {
  return mockSource({
    project: () => "p1",
    delay: 0,
    sample: async () => ({ document_id: "doc_1", generation: 2, block_id: "blk_1", block_seq: 0, bytes: 6, text: "口令" }),
  });
}

describe("核心来源", () => {
  // REQ: LLM-007
  it("八条 qa.* 命令都带当前项目；提问只把题目放在 params.question，停止与复查各用 qa.cancel、qa.cite", async () => {
    const calls: { name: string; params: object; token?: string }[] = [];
    const call = async <T>(name: string, params: object, token?: string): Promise<Outcome<T>> => {
      calls.push({ name, params, ...(token ? { token } : {}) });
      return { ok: true, notices: [], suggestions: [] };
    };
    const stream = async <T, E>(name: string, params: object, onEvent: (event: E) => void, token?: string): Promise<Outcome<T>> => {
      onEvent({ type: "started" } as E);
      return call<T>(name, params, token);
    };
    const core = coreSource(call, stream, (params) => ({ ...params, project: "p1" }));
    await core.list();
    await core.create("标题");
    await core.show("c1");
    await core.rename("c1", "新标题");
    await core.remove("c1");
    const events: unknown[] = [];
    await core.ask({ conversation_id: "c1", question: "哪些主机？" }, (event) => events.push(event), "tok");
    expect(events).toHaveLength(1);
    await core.cancel("t1");
    await core.cite("t1", "cit");
    expect(calls.map((entry) => entry.name)).toEqual([...QA_COMMANDS]);
    expect(calls.every((entry) => (entry.params as { project?: string }).project === "p1")).toBe(true);
    expect(calls[5]).toEqual({ name: "qa.ask", params: { conversation_id: "c1", question: "哪些主机？", project: "p1" }, token: "tok" });
    expect(calls[6]?.params).toEqual({ turn_id: "t1", project: "p1" });
    expect(calls[7]?.params).toEqual({ turn_id: "t1", citation_id: "cit", project: "p1" });
  });
});

describe("模拟来源", () => {
  it("按契约发事件：started、phase、segment、finished，seq 严格递增；终态回包与预览一致", async () => {
    const mock = source();
    const conversation = (await mock.create()).data!;
    const events: QaStreamEvent[] = [];
    const outcome = await mock.ask({ conversation_id: conversation.conversation_id, question: "哪些账号？" }, (event) => events.push(event), "tok");
    expect(events[0]?.type).toBe("started");
    expect(events.at(-1)?.type).toBe("finished");
    expect(events.map((event) => event.seq)).toEqual(events.map((_, index) => index + 1));
    let live = liveTurn("p1", conversation.conversation_id, "哪些账号？");
    for (const event of events) {
      live = applyEvent(live, event);
    }
    const turn = outcome.data as QaTurn;
    expect(isTurn(turn)).toBe(true);
    expect(turn.status).toBe("completed");
    expect(live.segments.map((segment) => segment.text)).toEqual(turn.answer!.segments.map((segment) => segment.text));
    expect(turn.citations.filter((entry) => entry.state === "exact")).toHaveLength(3);
    const shown = (await mock.show(conversation.conversation_id)).data!;
    expect(shown.turns).toHaveLength(1);
    expect(shown.conversation.turn_count).toBe(1);
  });

  it("停止：qa.cancel 之后这一轮以 cancelled 提交，没有回答", async () => {
    const mock = source();
    const conversation = (await mock.create()).data!;
    let turnId = "";
    const pending = mock.ask(
      { conversation_id: conversation.conversation_id, question: "慢慢答" },
      (event) => {
        if (event.type === "started") {
          turnId = event.turn_id;
          void mock.cancel(turnId);
        }
      },
      "tok",
    );
    const turn = (await pending).data as QaTurn;
    expect(isTurn(turn) && turn.status).toBe("cancelled");
    expect(turn.answer).toBeUndefined();
    expect((await mock.cancel(turnId)).data?.state).toBe("finished");
  });

  it("失败与证据不足都是已提交的终态（失败与核心一样回错误加终态摘要，整轮在历史里）；同一对话不能并行两轮", async () => {
    const mock = source();
    const conversation = (await mock.create()).data!;
    const failed = await mock.ask({ conversation_id: conversation.conversation_id, question: "这次会失败" }, () => {}, "t");
    expect(failed.ok).toBe(false);
    expect(isTurn(failed.data)).toBe(false);
    expect([failed.data?.status, failed.data?.reason]).toEqual(["failed", "model_failed"]);
    expect((await mock.show(conversation.conversation_id)).data!.turns[0]!.status).toBe("failed");
    const thin = (await mock.ask({ conversation_id: conversation.conversation_id, question: "证据不足的问题" }, () => {}, "t")).data as QaTurn;
    expect(thin.answer?.kind).toBe("insufficient");
    const first = mock.ask({ conversation_id: conversation.conversation_id, question: "一" }, () => {}, "t");
    const second = await mock.ask({ conversation_id: conversation.conversation_id, question: "二" }, () => {}, "t");
    expect(second.error?.code).toBe("CONFLICT");
    await first;
  });

  it("复查引用：可用的给原文定位，已失效的照实说“来源已不可用”", async () => {
    const mock = source();
    const conversation = (await mock.create()).data!;
    const turn = (await mock.ask({ conversation_id: conversation.conversation_id, question: "哪些账号？" }, () => {}, "t")).data as QaTurn;
    const [first, , third] = turn.citations;
    const exact = (await mock.cite(turn.turn_id, first!.citation_id)).data!;
    expect(exact.state === "exact" && exact.location.type === "block" && exact.location.range).toEqual({ start: 0, end: 6 });
    expect(exact.state === "exact" && exact.window?.ranges).toEqual([{ start: 0, end: 6 }]);
    const gone = (await mock.cite(turn.turn_id, third!.citation_id)).data!;
    expect(gone).toEqual({ state: "unavailable", citation_id: third!.citation_id, hint: "来源已不可用" });
    expect((await mock.cite(turn.turn_id, "nope")).error?.code).toBe("NOT_FOUND");
  });
});
