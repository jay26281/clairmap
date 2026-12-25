// 语义分析的完成提示：暂停时退回排队的、已取消的不算完成，失败的另说；命中判断的结论单独一句。
// REQ: LLM-004, LLM-009
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { LlmJobResult, LlmRunReport } from "./commands";

let report: LlmRunReport;

vi.mock("./ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./ipc")>()),
  cancelCommand: () => Promise.resolve(true),
}));

vi.mock("./commands", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./commands")>()),
  run: (name: string) => Promise.resolve({ ok: true, data: name === "llm.run" ? report : null, notices: [], suggestions: [] }),
}));

const state = await import("./state.svelte");

function result(jobState: string, task: string, accepted: number, rejected = 0, uncertain = 0): LlmJobResult {
  return {
    job: { job_id: "j", task, document_id: "d", state: jobState, priority: "normal", config: "c", chunks_total: 3, chunks_done: 1, created_at: "2026-01-01T00:00:00Z" },
    accepted,
    rejected,
    uncertain,
    calls: 1,
    candidates: [],
  };
}

async function shown(partial: Partial<LlmRunReport>): Promise<string> {
  report = { enqueued: 0, results: [], remaining: 0, paused: false, ...partial } as LlmRunReport;
  await state.startAnalysis({ all: true });
  return state.app.activity[0]?.text ?? "";
}

describe("语义分析的完成提示", () => {
  beforeEach(() => {
    state.app.job = null;
    state.app.activity = [];
  });

  it("llm_009_paused_receipt_counts_only_finished_jobs", async () => {
    const text = await shown({
      paused: true,
      remaining: 1,
      results: [result("done", "classify", 1), result("queued", "block_extract", 2), result("cancelled", "block_extract", 0), result("failed", "header_map", 0)],
    });
    expect(text).toContain("完成 1 个任务，还剩 1 个");
    expect(text).toContain("另有 1 个任务失败");
  });

  it("llm_004_done_receipt_separates_judgements_from_grounded_candidates", async () => {
    const text = await shown({ results: [result("done", "block_extract", 4), result("done", "hit_judge", 2, 1, 3)] });
    expect(text).toContain("完成 2 个任务，通过落地核对的候选 4 条");
    expect(text).toContain("命中判断：判为真 2 条，疑似误报 1 条，拿不准 3 条");
    expect(await shown({ results: [result("done", "classify", 1)] })).not.toContain("命中判断");
  });

  it("llm_009_partial_and_stopped_receipts_say_what_took_effect_and_how_to_go_on", async () => {
    const partial = result("partial", "hit_judge", 1);
    partial.job.gaps = { answered: 1, unanswered: 1, reasons: [], judged: 1, unjudged: 1, message: "" };
    let text = await shown({ results: [partial] });
    expect(text).toContain("完成 0 个任务");
    expect(text).toContain("判了 1 处，1 处没判成，保持原样。再跑只补没判成的");
    expect(text).not.toContain("失败");
    const stopped = { reason: "timeout", task: "hit_judge", document_id: "d", message: "模型一直没回话，可能太慢或停了，已停下。还有 2 份在排队。" };
    text = await shown({ results: [partial], remaining: 2, stopped });
    expect(text).toContain(stopped.message);
    expect(text).toContain("处理队列");
    expect(state.app.activity[0]?.ok).toBe(false);
  });
});
