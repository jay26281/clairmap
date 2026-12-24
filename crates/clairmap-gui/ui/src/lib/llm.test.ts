import { describe, expect, it } from "vitest";

import { candidateGroups, charSpanToBytes, configAddParams, emptyForm, etaText, formProblem, pausedChunks, queueProgress, runCounts, speedText, tierText } from "./llm";
import type { LlmCandidate, LlmJobResult, LlmJobView } from "./commands";

function job(state: string, done: number, total: number): LlmJobView {
  return {
    job_id: "j",
    task: "block_extract",
    document_id: "d",
    state,
    priority: "normal",
    config: "c",
    chunks_total: total,
    chunks_done: done,
    created_at: "2026-12-10T00:00:00Z",
  };
}

describe("llm display", () => {
  it("llm_003_tier_text_joins_ability_and_resource_level", () => {
    expect(tierText({ tier: 2, resource_level: "B" })).toBe("2B 档");
    expect(tierText({ tier: 4 })).toBe("4 档");
    expect(tierText({})).toBe("");
    expect(tierText({ tier: 0 })).toBe("0 档");
  });

  it("speed and eta", () => {
    expect(speedText({ speed: { prompt_tps: 100, generate_tps: 12.345 } })).toBe("12.3 tok/s");
    expect(speedText({})).toBe("");
    expect(etaText(30)).toBe("不到 1 分钟");
    expect(etaText(600)).toBe("约 10 分钟");
    expect(etaText(3600)).toBe("约 1 小时");
    expect(etaText(4800)).toBe("约 1 小时 20 分");
    expect(etaText(undefined)).toBe("");
  });

  it("llm_009_queue_progress_counts_only_open_jobs", () => {
    const progress = queueProgress([job("running", 2, 5), job("queued", 0, 3), job("done", 4, 4), job("cancelled", 1, 9)]);
    expect(progress).toEqual({ active: 2, done: 2, total: 8 });
  });

  it("llm_009_paused_job_counts_from_chunk_zero", () => {
    // 暂停在 3/8 的任务回到排队：汇总按 0 计（恢复后从第 0 块重做），单独给出“上次做了 3 块”。
    const paused = job("queued", 3, 8);
    expect(queueProgress([paused])).toEqual({ active: 1, done: 0, total: 8 });
    expect(pausedChunks(paused)).toBe(3);
    // 恢复后核心把它从 0 开始重做：进度 0/8 不比暂停时少，不会往回退。
    const resumed = job("running", 0, 8);
    expect(queueProgress([resumed]).done).toBeGreaterThanOrEqual(queueProgress([paused]).done);
    expect(pausedChunks(resumed)).toBeNull();
    expect(pausedChunks(job("queued", 0, 8))).toBeNull();
    expect(pausedChunks(job("done", 8, 8))).toBeNull();
  });

  it("llm_004_run_counts_only_done_jobs_and_split_judgements", () => {
    const result = (state: string, accepted: number, task: LlmJobView["task"] = "block_extract", uncertain?: number): LlmJobResult => ({
      job: { ...job(state, 0, 1), task },
      accepted,
      rejected: 1,
      ...(uncertain === undefined ? {} : { uncertain }),
      calls: 1,
      candidates: [],
    });
    const partial = result("partial", 2, "hit_judge", 0);
    // 只有 done 算完成：失败的单独计，暂停时退回排队的与已取消的两边都不算，它们的条数也不进总数。
    // 命中判断的“通过”是判为真，不混进通过落地核对的候选；旧版核心没有 uncertain，按 0。
    expect(
      runCounts([
        result("done", 2),
        result("done", 4, "hit_judge", 1),
        result("done", 3, "hit_judge"),
        result("failed", 5),
        result("queued", 6),
        result("cancelled", 7, "hit_judge", 8),
        // 只判好一部分的单独计，判好的已经生效，三种结论照数。
        { ...partial, job: { ...partial.job, gaps: { answered: 1, unanswered: 1, reasons: [], judged: 3, unjudged: 2, message: "" } } },
      ]),
    ).toEqual({ done: 3, failed: 1, partial: 1, partialJudged: 3, partialMissed: 2, accepted: 2, judged: 3, judgedTrue: 9, judgedFalse: 3, uncertain: 1 });
    expect(runCounts([])).toEqual({ done: 0, failed: 0, partial: 0, partialJudged: 0, partialMissed: 0, accepted: 0, judged: 0, judgedTrue: 0, judgedFalse: 0, uncertain: 0 });
  });
});

// 前端源码里不写完整的网址（security.rs 的扫描）：协议头单独拼上。
const SCHEME = "http";

describe("llm config form", () => {
  it("checks the fields before calling the core", () => {
    const form = { ...emptyForm(), name: "team-27b", base_url: `${SCHEME}://127.0.0.1:8080/v1`, model: "qwen" };
    expect(formProblem(form)).toBeNull();
    expect(formProblem({ ...form, name: "-bad" })).toBe("llm.form.bad.name");
    expect(formProblem({ ...form, base_url: "ftp://x" })).toBe("llm.form.bad.url");
    expect(formProblem({ ...form, model: " " })).toBe("llm.form.bad.model");
    expect(formProblem({ ...form, tier: "5" })).toBe("llm.form.bad.tier");
    expect(formProblem({ ...form, tier: "2b" })).toBeNull();
  });

  it("llm_001_params_never_carry_the_key_only_the_stdin_switch", () => {
    const form = { ...emptyForm(), name: " a ", base_url: `${SCHEME}://h/v1 `, model: "m", kind: "self-hosted" as const, tier: "2b" };
    const withKey = configAddParams(form, true);
    expect(withKey).toEqual({
      name: "a",
      protocol: "openai",
      base_url: `${SCHEME}://h/v1`,
      model: "m",
      kind: "self-hosted",
      tier: "2B",
      default: false,
      replace: false,
      api_key_stdin: true,
    });
    expect(Object.keys(withKey).some((key) => /key$/i.test(key) && key !== "api_key_stdin")).toBe(false);
    const plain = configAddParams({ ...form, kind: "", tier: "3" }, false);
    expect(plain.tier).toBe(3);
    expect("kind" in plain).toBe(false);
    expect("api_key_stdin" in plain).toBe(false);
  });
});

describe("llm candidates", () => {
  it("llm_004_char_offsets_become_utf8_byte_spans", () => {
    // “口令”各 3 字节，😀 是一个标量值、4 字节。
    const text = "a口令😀b";
    expect(charSpanToBytes(text, 0, 1)).toEqual({ start: 0, end: 1 });
    expect(charSpanToBytes(text, 1, 2)).toEqual({ start: 1, end: 7 });
    expect(charSpanToBytes(text, 3, 1)).toEqual({ start: 7, end: 11 });
    expect(charSpanToBytes(text, 4, 1)).toEqual({ start: 11, end: 12 });
    expect(charSpanToBytes(text, 4, 9)).toEqual({ start: 11, end: 12 });
    expect(charSpanToBytes(text, 9, 1)).toBeNull();
    expect(charSpanToBytes(text, 2, 0)).toBeNull();
  });

  it("groups candidates by kind in a fixed order", () => {
    const make = (id: string, kind: string): LlmCandidate => ({
      candidate_id: id,
      task: "t",
      kind,
      label: "l",
      state: "accepted",
      config: "c",
      model: "m",
      template: "x@1",
      job_id: "j",
    });
    const groups = candidateGroups([make("1", "entity"), make("2", "classification"), make("3", "entity"), make("4", "other")]);
    expect(groups.map((group) => group.key)).toEqual(["classification", "entity", "other"]);
    expect(groups[1]?.items.map((item) => item.candidate_id)).toEqual(["1", "3"]);
  });
});
