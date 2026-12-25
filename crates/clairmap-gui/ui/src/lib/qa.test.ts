// 问答的纯函数（gui.md 第 6.18 节，ADR-0050）：流式预览的累积、引用编号、复制、历史合并。

import { describe, expect, it } from "vitest";

import { zhCN as messages } from "./messages/zh-CN";
import { QA_GAPS, answerText, applyEvent, canCopy, isTurn, shortName, answerLabel, toolName, citationNumbers, conditionsText, liveTurn, mergeTurns, type QaCounts, type QaStreamEvent, type QaTurn } from "./qa";

const COUNTS: QaCounts = { model_attempts: 1, tool_attempts: 1, read_bytes: 10, admitted_bytes: 5, truncated: false, citation_count: 0 };
const BASE = { project_id: "p1", conversation_id: "c1", turn_id: "t1" };

function ev(seq: number, body: Record<string, unknown>, over: Partial<typeof BASE> = {}): QaStreamEvent {
  return { ...BASE, ...over, seq, ...body } as QaStreamEvent;
}

function turn(over: Partial<QaTurn> = {}): QaTurn {
  return {
    ...BASE,
    question: "问题",
    status: "completed",
    model: { config_id: "m", config_name: "本机", protocol: "openai", model: "x", destination: "local", structured: "json_schema", template_version: "1" },
    egress_attempted: false,
    elapsed_ms: 1200,
    counts: COUNTS,
    answer: {
      kind: "answered",
      segments: [
        { text: "甲", citation_ids: ["b", "a"] },
        { text: "乙", citation_ids: ["a"] },
      ],
      gaps: [],
    },
    citations: [],
    queries: [],
    ...over,
  };
}

describe("流式预览", () => {
  // REQ: LLM-007
  it("按 seq 逐段累积，started 定下轮 ID，finished 之后不再变", () => {
    let live = liveTurn("p1", "c1", "问题");
    live = applyEvent(live, ev(1, { type: "started" }));
    expect(live.turn_id).toBe("t1");
    live = applyEvent(live, ev(2, { type: "phase", phase: "querying", counts: COUNTS }));
    expect(live.phase).toBe("querying");
    live = applyEvent(live, ev(3, { type: "segment", segment: { text: "一", citation_ids: ["a"] } }));
    live = applyEvent(live, ev(4, { type: "segment", segment: { text: "二", citation_ids: ["b"] } }));
    expect(live.segments.map((segment) => segment.text)).toEqual(["一", "二"]);
    live = applyEvent(live, ev(5, { type: "finished", status: "completed", counts: COUNTS }));
    expect(live.finished).toEqual({ status: "completed", reason: undefined });
    const after = applyEvent(live, ev(6, { type: "segment", segment: { text: "三", citation_ids: ["c"] } }));
    expect(after).toBe(live);
  });

  // REQ: LLM-007
  it("模型读资料的进度随阶段事件更新，开始回话后清掉", () => {
    let live = applyEvent(liveTurn("p1", "c1", "问题"), ev(1, { type: "started" }));
    live = applyEvent(live, ev(2, { type: "phase", phase: "waiting", counts: COUNTS, reading: { percent: 40 } }));
    expect(live.reading).toEqual({ percent: 40 });
    live = applyEvent(live, ev(3, { type: "phase", phase: "waiting", counts: COUNTS }));
    expect(live.reading).toBeNull();
  });

  it("丢弃重复与乱序的事件、别的项目（切换项目后旧流的残余）、别的对话与别的轮", () => {
    let live = applyEvent(liveTurn("p1", "c1", "问题"), ev(1, { type: "started" }));
    live = applyEvent(live, ev(2, { type: "segment", segment: { text: "一", citation_ids: ["a"] } }));
    const same = live;
    expect(applyEvent(live, ev(2, { type: "segment", segment: { text: "重复", citation_ids: ["a"] } }))).toBe(same);
    expect(applyEvent(live, ev(1, { type: "segment", segment: { text: "旧", citation_ids: ["a"] } }))).toBe(same);
    expect(applyEvent(live, ev(3, { type: "segment", segment: { text: "别的项目", citation_ids: ["a"] } }, { project_id: "p2" }))).toBe(same);
    expect(applyEvent(live, ev(3, { type: "segment", segment: { text: "别的对话", citation_ids: ["a"] } }, { conversation_id: "c2" }))).toBe(same);
    expect(applyEvent(live, ev(3, { type: "segment", segment: { text: "别的轮", citation_ids: ["a"] } }, { turn_id: "t2" }))).toBe(same);
  });
});

describe("引用与复制", () => {
  it("引用按第一次出现的顺序编号，同一引用编号不变", () => {
    const numbers = citationNumbers(turn().answer!.segments);
    expect([...numbers.entries()]).toEqual([
      ["b", 1],
      ["a", 2],
    ]);
  });

  // REQ: LLM-007
  it("QA4：只有已提交且成功完成的轮才能复制；复制的文字带引用编号与“模型生成”的说明", () => {
    expect(canCopy(turn())).toBe(true);
    expect(canCopy(turn({ status: "running", answer: undefined }))).toBe(false);
    expect(canCopy(turn({ status: "cancelled", answer: undefined }))).toBe(false);
    expect(canCopy(turn({ answer: { kind: "insufficient", segments: [], gaps: ["insufficient_evidence"] } }))).toBe(false);
    expect(answerText(turn(), "（模型生成）")).toBe("甲[1][2]\n乙[2]\n\n（模型生成）");
  });

  it("失败类回包是终态摘要，不当整轮合并（摘要里没有题目、模型、查询与引用）", () => {
    expect(isTurn(turn())).toBe(true);
    expect(isTurn({ project_id: "p1", conversation_id: "c1", turn_id: "t1", status: "failed", reason: "model_failed", counts: COUNTS })).toBe(false);
    expect(isTurn(undefined)).toBe(false);
  });

  it("每个范围缺口代码都有中文说明", () => {
    for (const gap of QA_GAPS) {
      expect(`qa.gap.${gap}` in messages, gap).toBe(true);
    }
  });

  // REQ: LLM-007
  it("结论标签只看核心给的 label：没有就不显示；有标签时写出原因，证据不足时原因里不重复“证据不足”", () => {
    expect(answerLabel({ kind: "answered", gaps: [] })).toBeNull();
    expect(answerLabel({ kind: "answered", gaps: ["index_incomplete"] })).toBeNull();
    expect(answerLabel({ kind: "limited", label: "limited", gaps: ["results_truncated", "projection_incomplete"] })).toEqual({
      label: "limited",
      gaps: ["results_truncated", "projection_incomplete"],
    });
    expect(answerLabel({ kind: "insufficient", label: "insufficient", gaps: ["index_incomplete", "insufficient_evidence"] })).toEqual({
      label: "insufficient",
      gaps: ["index_incomplete"],
    });
  });

  it("“关于”的名字合并空白、按字符截断", () => {
    expect(shortName("运维周报_第20周.md")).toBe("运维周报_第20周.md");
    expect(shortName("  多行\n标题  ")).toBe("多行 标题");
    expect(shortName("一二三四五六七八九十", 4)).toBe("一二三四…");
    expect(shortName("😀😀😀", 2)).toBe("😀😀…");
  });

  it("查询工具显示中文名，认不出的照原样", () => {
    expect(toolName("search_project-text")).toBe("检索项目资料");
    expect(toolName("entity.list")).toBe("列出实体");
    expect(toolName("entity_list")).toBe("列出实体");
    expect(toolName("doc_show")).toBe("读资料正文");
    expect(toolName("future_tool")).toBe("future_tool");
  });

  it("查询条件写成一行，键排序", () => {
    expect(conditionsText({ query: "VPN 口令", category: "credential", min: 2 })).toBe("category=credential，min=2，query=VPN 口令");
  });

  it("历史按轮 ID 去重并按正序排列", () => {
    const a = turn({ turn_id: "01a1" });
    const b = turn({ turn_id: "01a2" });
    const c = turn({ turn_id: "01a3" });
    expect(mergeTurns([b], [c, a]).map((entry) => entry.turn_id)).toEqual(["01a1", "01a2", "01a3"]);
    const updated = turn({ turn_id: "01a2", status: "failed", answer: undefined });
    expect(mergeTurns([a, b], [updated])[1]?.status).toBe("failed");
  });
});
